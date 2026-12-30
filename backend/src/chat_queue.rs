//! Server-side, durable per-session queue of owner messages written while a reply was still running, plus the
//! dispatcher that sends them one at a time (FIFO) once the session's run ends.
//!
//! Human-in-the-loop: a queued turn only ever talks to the model. It is held (queue paused) whenever the finished
//! turn stopped, failed, or is waiting on the owner (task card, draft, tool approval, zeno-choice, or any unresolved
//! card / draft of this session from the last 24h); the engine also sees the queued text framed as written before
//! the previous reply finished, never as consent to it.
use crate::{
    http::Http,
    chat,
    chat_attachments,
    chat_runlog::{Outcome, RunLog},
    events,
    records::chat::{ChatAttachment, ChatRecord, FOLLOWUP_CHANNEL, valid_session_id}, session_store::chat as store_chat,
    todos::Todos,
    util::{self, Result, iso_now, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

pub const MAX_ITEMS: usize = 10;
const MAX_TEXT_CHARS: usize = 20_000;
const PENDING_WINDOW_HOURS: i64 = 24;
const DISPATCH_GIVE_UP: Duration = Duration::from_secs(15 * 60);

const PAUSE_STOPPED: &str = "stopped";
const PAUSE_NEEDS_OWNER: &str = "needs_owner";
const PAUSE_ERROR: &str = "error";
const PAUSE_RESTART: &str = "restart";
/// Cancel reason of a run stopped so that a queued message goes out now.
pub(crate) const SEND_NOW: &str = "send_now";

static QUEUE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<ChatAttachment>,
    pub domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    #[serde(default)]
    pub items: Vec<QueueItem>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<String>,
}

fn dir(root: &Path) -> PathBuf { root.join("state/chat_queue") }
fn path(root: &Path, sid: &str) -> PathBuf { dir(root).join(format!("{sid}.json")) }
fn valid_item_id(id: &str) -> bool { util::is_match(r"^q_[0-9a-f]{16}$", id) }
fn new_item_id() -> String {
    let hex = crate::mcp_binding::new_run_token().unwrap_or_else(|_| util::sha256(format!("{:?}{}", Instant::now(), std::process::id()), 32));
    format!("q_{}", &hex[..16])
}
fn lock() -> std::sync::MutexGuard<'static, ()> { QUEUE_LOCK.lock().unwrap_or_else(|e| e.into_inner()) }

pub fn load(root: &Path, sid: &str) -> Queue {
    if !valid_session_id(sid) { return Queue::default(); }
    util::read_typed(&path(root, sid)).ok().flatten().unwrap_or_default()
}

/// An empty queue is never paused and has no file.
fn save(root: &Path, sid: &str, q: &mut Queue) -> Result<()> {
    if q.items.is_empty() {
        (q.paused, q.pause_reason) = (false, None);
        let p = path(root, sid);
        if p.exists() { fs::remove_file(&p).map_err(|e| e.to_string())?; }
        return Ok(());
    }
    util::write_typed(&path(root, sid), q)
}

/// Load → mutate → save under the queue lock. The chat run coordinator may be taken inside it, never the reverse.
fn with_queue<T>(root: &Path, sid: &str, f: impl FnOnce(&mut Queue) -> T) -> Result<(T, Queue)> {
    let _g = lock();
    let mut q = load(root, sid);
    let before = q.clone();
    let out = f(&mut q);
    if q != before { save(root, sid, &mut q)?; }
    Ok((out, q))
}

pub fn has_items(root: &Path, sid: &str) -> bool { path(root, sid).is_file() && !load(root, sid).items.is_empty() }

/// Attachment ids still waiting in the queue (kept by the attachment sweeps).
pub fn queued_attachment_ids(root: &Path, sid: &str) -> HashSet<String> {
    load(root, sid).items.into_iter().flat_map(|i| i.attachment_ids).collect()
}

pub fn delete(root: &Path, sid: &str) {
    if valid_session_id(sid) {
        let _g = lock();
        let _ = fs::remove_file(path(root, sid));
    }
}

fn session_arg(raw: &Value) -> Option<String> { Some(s(raw).trim().to_string()).filter(|sid| valid_session_id(sid)) }

/// `GET /api/chat/queue?session_id=`
pub fn get_api(root: &Path, sid: &str) -> Result<Http> {
    let Some(sid) = session_arg(&json!(sid)) else { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])) };
    Ok((200, json!({"ok": true, "queue": load(root, &sid)})))
}

/// A message's text and attachments, which are only ever looked up in this session's own dir.
fn content_arg(root: &Path, sid: &str, body: &Value) -> std::result::Result<(String, Vec<String>, Vec<ChatAttachment>), Http> {
    let bad = |e: String| crate::http::error_code(400, "invalid_attachment", e);
    let text = s(&body["text"]).trim().to_string();
    let ids = chat_attachments::parse_ids(body).map_err(bad)?;
    if text.is_empty() && ids.is_empty() { return Err(crate::http::error(400, "text 不能为空")); }
    if text.chars().count() > MAX_TEXT_CHARS { return Err(crate::http::error(400, format!("排队消息不能超过 {MAX_TEXT_CHARS} 字"))); }
    let atts = chat_attachments::resolve(root, sid, &ids).map_err(bad)?;
    Ok((text, ids, atts.into_iter().map(|a| a.meta).collect()))
}

/// `POST /api/chat/queue {session_id, text, attachment_ids?, domain, todo_id?}`
pub fn enqueue_api(root: &Path, body: &Value) -> Result<Http> {
    let Some(sid) = session_arg(&body["session_id"]) else { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])) };
    let store = Todos::new(root);
    let raw_domain = s(&body["domain"]).trim().to_string();
    let domain = if raw_domain.is_empty() || raw_domain == "all" { "all".to_string() } else {
        match store.lookup(&raw_domain)? { Some(d) => d, None => return Ok(crate::http::error(400, format!("unknown domain: {raw_domain}"))) }
    };
    let domain = chat::topic_domain(root, &sid)?.unwrap_or(domain);
    let todo_id = util::first_str(body, &["todo_id"]).map(str::to_string);
    if let Some(tid) = todo_id.as_deref() {
        if domain == "all" { return Ok(crate::http::error(400, "传入 todo_id 时必须指定明确的单域")); }
        if store.get(&domain, tid)?.is_none() { return Ok(crate::http::error(400, format!("todo_id {tid} 不属于域 {domain}"))); }
    }
    let (text, attachment_ids, attachments) = match content_arg(root, &sid, body) { Ok(content) => content, Err(e) => return Ok(e) };
    let item = QueueItem {
        id: new_item_id(), text, attachment_ids, attachments, domain, todo_id, created_at: iso_now(),
    };
    let (added, q) = with_queue(root, &sid, |q| {
        if q.items.len() >= MAX_ITEMS { return false; }
        q.items.push(item);
        true
    })?;
    if !added { return Ok((409, json!({"ok": false, "code": "queue_full", "error": format!("排队消息最多 {MAX_ITEMS} 条"), "queue": q}))); }
    // Enqueued just after the run ended (e.g. a deferred steer): the run-end check already passed, so check now.
    if !q.paused && !chat::session_running(&sid) { idle_check(root, &sid); }
    Ok((200, json!({"ok": true, "queue": load(root, &sid)})))
}

/// `POST /api/chat/queue/remove {session_id, id}`
pub fn remove_api(root: &Path, body: &Value) -> Result<Http> {
    let (sid, id) = match item_arg(root, body) { Ok(arg) => arg, Err(e) => return Ok(e) };
    let (found, q) = with_queue(root, &sid, |q| {
        let n = q.items.len();
        q.items.retain(|i| i.id != id);
        q.items.len() != n
    })?;
    if !found { return not_found(q); }
    Ok((200, json!({"ok": true, "queue": q})))
}

fn not_found(q: Queue) -> Result<Http> { Ok((404, json!({"ok": false, "code": "not_found", "error": "排队消息不存在或已发送", "queue": q}))) }

/// The session and item a request names, or the refusal.
fn item_arg(root: &Path, body: &Value) -> std::result::Result<(String, String), Http> {
    let Some(sid) = session_arg(&body["session_id"]) else { return Err(crate::http::error_tr(root, 400, "invalid_session_id", &[])) };
    let id = s(&body["id"]).trim().to_string();
    if !valid_item_id(&id) { return Err(crate::http::error(400, "id 格式无效")); }
    Ok((sid, id))
}

/// `POST /api/chat/queue/update {session_id, id, text, attachment_ids}`: changes a waiting message in its place.
pub fn update_api(root: &Path, body: &Value) -> Result<Http> {
    let (sid, id) = match item_arg(root, body) { Ok(arg) => arg, Err(e) => return Ok(e) };
    let (text, ids, attachments) = match content_arg(root, &sid, body) { Ok(content) => content, Err(e) => return Ok(e) };
    let (found, q) = with_queue(root, &sid, |q| {
        let Some(item) = q.items.iter_mut().find(|i| i.id == id) else { return false };
        (item.text, item.attachment_ids, item.attachments) = (text, ids, attachments);
        true
    })?;
    if !found { return not_found(q); }
    Ok((200, json!({"ok": true, "queue": q})))
}

/// `POST /api/chat/queue/move {session_id, id, to}`: `to` is the new index, clamped.
pub fn move_api(root: &Path, body: &Value) -> Result<Http> {
    let (sid, id) = match item_arg(root, body) { Ok(arg) => arg, Err(e) => return Ok(e) };
    let Some(to) = body["to"].as_i64() else { return Ok(crate::http::error(400, "to 格式无效")) };
    let (found, q) = with_queue(root, &sid, |q| {
        let Some(at) = q.items.iter().position(|i| i.id == id) else { return false };
        util::move_item(&mut q.items, at, to);
        true
    })?;
    if !found { return not_found(q); }
    Ok((200, json!({"ok": true, "queue": q})))
}

enum SendNow { Missing, NeedsOwner, Steered(Value), First }

/// `POST /api/chat/queue/send_now {session_id, id}` → `{ok, queue, mode, steer_id?}`: into the running reply when the
/// engine takes it (`steered`), else that reply is stopped and the message is sent next (`interrupted`); right away
/// when nothing runs (`started`). The item leaves the queue only once the reply or its own turn has it.
pub fn send_now_api(root: &Path, body: &Value) -> Result<Http> {
    let (sid, id) = match item_arg(root, body) { Ok(arg) => arg, Err(e) => return Ok(e) };
    let (next, q) = with_queue(root, &sid, |q| -> Result<SendNow> {
        let Some(at) = q.items.iter().position(|i| i.id == id) else { return Ok(SendNow::Missing) };
        if chat::session_running(&sid) {
            if chat::run_needs_owner(root, &sid) { return Ok(SendNow::NeedsOwner); }
            let (code, doc) = chat::steer_queued(root, &sid, &q.items[at])?;
            if code == 200 {
                q.items.remove(at);
                return Ok(SendNow::Steered(doc["steer_id"].clone()));
            }
            if matches!(doc["code"].as_str(), Some("pending_permission" | "has_pending_approval")) { return Ok(SendNow::NeedsOwner); }
        }
        util::move_item(&mut q.items, at, 0);
        (q.paused, q.pause_reason) = (false, None);
        Ok(SendNow::First)
    })?;
    match next? {
        SendNow::Missing => not_found(q),
        SendNow::NeedsOwner => Ok(crate::http::error_tr(root, 409, "needs_owner", &[])),
        SendNow::Steered(steer_id) => Ok((200, json!({"ok": true, "queue": q, "mode": "steered", "steer_id": steer_id}))),
        SendNow::First if chat::interrupt_for_queue(&sid) => Ok((200, json!({"ok": true, "queue": q, "mode": "interrupted"}))),
        SendNow::First => {
            // A run that just ended may have paused the queue meanwhile.
            let (_, q) = with_queue(root, &sid, |q| { (q.paused, q.pause_reason) = (false, None); })?;
            spawn_dispatch(root.to_path_buf(), sid);
            Ok((200, json!({"ok": true, "queue": q, "mode": "started"})))
        }
    }
}

/// Puts back what `untaken` answers (asked under the queue lock, so that no steer is missed). The owner
/// wanted these sent at once, so they come first, in the order they were sent.
pub(crate) fn restore_steers(root: &Path, sid: &str, untaken: impl FnOnce() -> Vec<QueueItem>) {
    let restored = with_queue(root, sid, |q| {
        q.items.splice(0..0, untaken());
    });
    if let Err(e) = restored { events::log_error(root, &format!("Ask Zeno queue: {}", events::redact(&e, 160))); }
}

/// `POST /api/chat/queue/resume {session_id}`: the owner's explicit go; dispatches the next item now when idle.
pub fn resume_api(root: &Path, body: &Value) -> Result<Http> {
    let Some(sid) = session_arg(&body["session_id"]) else { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])) };
    let (_, q) = with_queue(root, &sid, |q| { (q.paused, q.pause_reason) = (false, None); })?;
    if !q.items.is_empty() && !chat::session_running(&sid) { spawn_dispatch(root.to_path_buf(), sid.clone()); }
    Ok((200, json!({"ok": true, "queue": q})))
}

/// Server start: whatever was queued before is held until the owner resumes it.
pub fn pause_all_on_startup(root: &Path) -> usize {
    let mut n = 0;
    for entry in fs::read_dir(dir(root)).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(sid) = name.strip_suffix(".json").filter(|sid| valid_session_id(sid)) else { continue };
        let paused = with_queue(root, sid, |q| {
            let hold = !q.items.is_empty() && !q.paused;
            if hold { (q.paused, q.pause_reason) = (true, Some(PAUSE_RESTART.into())); }
            hold
        });
        if matches!(paused, Ok((true, _))) { n += 1; }
    }
    n
}

#[derive(Debug, PartialEq)]
pub(crate) enum AfterRun { Dispatch, Pause(&'static str), Hold }

/// What the queue does when a run of its session ends.
pub(crate) fn decide(o: &Outcome, cancel_reason: Option<&str>, session_pending: impl FnOnce() -> bool) -> AfterRun {
    let replace = cancel_reason == Some("replace");
    let stopped = o.cancelled || o.terminal.as_deref() != Some("done");
    match o.terminal.as_deref() {
        // The client restarts the turn (steer fallback) or the run handed off to a task session: no pause, no dispatch.
        _ if replace && stopped => AfterRun::Hold,
        // Stopped by the owner to send the queue's first message now.
        _ if cancel_reason == Some(SEND_NOW) && stopped => AfterRun::Dispatch,
        Some("done") if o.cancelled => AfterRun::Pause(PAUSE_STOPPED),
        Some("done") if o.needs_owner() || session_pending() => AfterRun::Pause(PAUSE_NEEDS_OWNER),
        Some("done") => AfterRun::Dispatch,
        _ => AfterRun::Pause(PAUSE_ERROR),
    }
}

/// Called once a run (any origin) has ended and released the session.
pub(crate) fn after_run(root: &Path, log: &RunLog) {
    if crate::runtime::cancelled() || !path(root, &log.session_id).is_file() { return; }
    let (sid, outcome, reason) = (&log.session_id, log.outcome(), log.cancel_reason());
    // A sub-agent follow-up turn is not the owner's: however it ended (failed, cancelled), the queue
    // goes on as before it ran.
    if log.origin == FOLLOWUP_CHANNEL { return apply(root, sid, AfterRun::Dispatch); }
    apply(root, sid, decide(&outcome, reason.as_deref(), || session_pending(root, sid)));
}

fn apply(root: &Path, sid: &str, action: AfterRun) {
    match action {
        AfterRun::Hold => {}
        AfterRun::Pause(reason) => {
            let _ = with_queue(root, sid, |q| if !q.items.is_empty() && !q.paused { (q.paused, q.pause_reason) = (true, Some(reason.into())); });
        }
        AfterRun::Dispatch => {
            // A sub-agent follow-up waiting for this session goes first; it re-checks the queue when it is done.
            if crate::chat_followup::pending_for(root, sid) { return; }
            let q = load(root, sid);
            if !q.items.is_empty() && !q.paused { spawn_dispatch(root.to_path_buf(), sid.to_string()); }
        }
    }
}

/// Dispatches the next item when the queue is unpaused and the session idle (after sub-agent follow-ups ran).
pub(crate) fn kick(root: &Path, sid: &str) {
    if crate::runtime::cancelled() || !path(root, sid).is_file() || chat::session_running(sid) { return; }
    apply(root, sid, AfterRun::Dispatch);
}

/// Same decision for an item queued while nothing runs, from the session's last stored reply (an unreadable one holds
/// the queue).
fn idle_check(root: &Path, sid: &str) {
    let Ok(sess) = store_chat::load(root, sid) else { return apply(root, sid, AfterRun::Pause(PAUSE_ERROR)) };
    let last = sess.and_then(|sess| sess.messages.into_iter().rev().find(|m| m.role == "assistant"));
    let outcome = last.as_ref().map_or_else(|| Outcome { terminal: Some("done".into()), ..Default::default() }, outcome_of_record);
    apply(root, sid, decide(&outcome, None, || session_pending(root, sid)));
}

fn outcome_of_record(rec: &ChatRecord) -> Outcome {
    Outcome {
        terminal: Some(if rec.error.is_some() { "error" } else { "done" }.into()),
        cancelled: rec.cancelled, draft: !rec.drafts.is_empty(),
        choice: rec.content.contains("```zeno-choice"), ..Default::default()
    }
}

/// A reply draft this session produced in the last 24h that the owner has not handled yet. An unreadable session counts as waiting.
pub(crate) fn session_pending(root: &Path, sid: &str) -> bool {
    let cutoff = chrono::Utc::now() - chrono::Duration::hours(PENDING_WINDOW_HOURS);
    let recent = |at: &str| chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|t| t > cutoff);
    let sess = match store_chat::load(root, sid) { Ok(Some(sess)) => sess, Ok(None) => return false, Err(_) => return true };
    let ids: HashSet<String> = sess.messages.iter().filter(|m| m.role == "assistant")
        .flat_map(|m| m.drafts.iter()).filter(|d| recent(&d.created_at)).map(|d| d.id.clone()).collect();
    !ids.is_empty() && crate::outbox::list(root, None, Some("draft")).unwrap_or_default().iter().any(|d| ids.contains(&d.id))
}

/// Peek: the next item, unless the queue is paused.
pub(crate) fn next_ready(root: &Path, sid: &str) -> bool { let q = load(root, sid); !q.paused && !q.items.is_empty() }

/// Takes the first item off an unpaused queue.
pub(crate) fn pop_next(root: &Path, sid: &str) -> Option<QueueItem> {
    with_queue(root, sid, |q| if q.paused || q.items.is_empty() { None } else { Some(q.items.remove(0)) }).ok().and_then(|(item, _)| item)
}

/// A dispatched item that never started (validation failed before its run): back to the front, queue paused.
pub(crate) fn requeue_failed(root: &Path, sid: &str, item: QueueItem) {
    let _ = with_queue(root, sid, |q| {
        q.items.insert(0, item);
        q.items.truncate(MAX_ITEMS);
        (q.paused, q.pause_reason) = (true, Some(PAUSE_ERROR.into()));
    });
}

/// Dispatches the session's next item on a background thread, retrying with backoff while every chat slot is busy.
pub(crate) fn spawn_dispatch(root: PathBuf, sid: String) {
    std::thread::spawn(move || {
        let (start, mut delay) = (Instant::now(), Duration::from_millis(250));
        loop {
            match chat::dispatch_next_queued(&root, &sid) {
                chat::Dispatch::NoPermit if start.elapsed() < DISPATCH_GIVE_UP => {
                    std::thread::sleep(delay);
                    delay = (delay * 2).min(Duration::from_secs(30));
                }
                chat::Dispatch::NoPermit => {
                    events::log_warn(&root, "Ask Zeno queue: no free chat slot for 15 minutes; queued messages stay until the next run ends or the owner resumes");
                    break;
                }
                _ => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(f: impl FnOnce(&mut Outcome)) -> Outcome { let mut o = Outcome { terminal: Some("done".into()), ..Default::default() }; f(&mut o); o }

    #[test]
    fn dispatch_decision_follows_the_run_outcome() {
        let no = || false;
        assert_eq!(decide(&done(|_| {}), None, no), AfterRun::Dispatch);
        assert_eq!(decide(&done(|o| o.cancelled = true), None, no), AfterRun::Pause(PAUSE_STOPPED));
        assert_eq!(decide(&done(|o| o.cancelled = true), Some("replace"), no), AfterRun::Hold);
        for f in [|o: &mut Outcome| o.draft = true, |o: &mut Outcome| o.permission = true, |o: &mut Outcome| o.choice = true] {
            assert_eq!(decide(&done(f), None, no), AfterRun::Pause(PAUSE_NEEDS_OWNER));
        }
        assert_eq!(decide(&done(|_| {}), None, || true), AfterRun::Pause(PAUSE_NEEDS_OWNER), "pending card in the session");
        let err = Outcome { terminal: Some("error".into()), ..Default::default() };
        assert_eq!(decide(&err, None, no), AfterRun::Pause(PAUSE_ERROR));
        assert_eq!(decide(&err, Some(SEND_NOW), no), AfterRun::Dispatch);
        assert_eq!(decide(&done(|o| o.cancelled = true), Some(SEND_NOW), no), AfterRun::Dispatch);
        assert_eq!(decide(&done(|o| o.draft = true), Some(SEND_NOW), no), AfterRun::Pause(PAUSE_NEEDS_OWNER), "it ended by itself, with a draft");
        assert_eq!(decide(&Outcome::default(), None, no), AfterRun::Pause(PAUSE_ERROR));
    }

    #[test]
    fn queue_crud_caps_and_id_validation() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work", "label": "Work"}, {"id": "personal", "label": "Personal", "is_default": true}]));
        let r = root.path();
        // A run is "active" for the session so enqueue never dispatches here.
        let _busy = chat::test_claim("s_queue01");
        let post = |body: Value| enqueue_api(r, &body).unwrap();
        assert_eq!(post(json!({"session_id": "../x", "text": "a", "domain": "personal"})).0, 400);
        assert_eq!(post(json!({"session_id": "s_queue01", "text": "  ", "domain": "personal"})).0, 400);
        assert_eq!(post(json!({"session_id": "s_queue01", "text": "a", "domain": "nope"})).0, 400);
        assert_eq!(post(json!({"session_id": "s_queue01", "text": "a", "domain": "all", "todo_id": "t_00000001"})).0, 400);
        let (code, doc) = post(json!({"session_id": "s_queue01", "text": "a", "domain": "personal", "attachment_ids": ["0123456789abcdef.png"]}));
        assert!(code == 400 && doc["code"] == "invalid_attachment", "ids must exist in that session: {doc}");
        let (code, doc) = post(json!({"session_id": "s_queue01", "text": "a", "domain": "personal", "attachment_ids": (0..7).map(|i| format!("{i:016x}.png")).collect::<Vec<_>>()}));
        assert!(code == 400 && doc["code"] == "invalid_attachment", "{doc}");

        // A real uploaded attachment is accepted and its meta stored with the item.
        let png = b"\x89PNG\r\n\x1a\n0000IHDR";
        let up = chat_attachments::upload(r, "s_queue01", "a.png", png).unwrap();
        let (code, doc) = post(json!({"session_id": "s_queue01", "text": "第一条", "domain": "personal", "attachment_ids": [up.meta.id]}));
        assert_eq!(code, 200, "{doc}");
        let item = &doc["queue"]["items"][0];
        assert!(valid_item_id(&s(&item["id"])) && item["attachments"][0]["name"] == "a.png" && item["domain"] == "personal" && doc["queue"]["paused"] == false, "{doc}");
        for i in 1..MAX_ITEMS { assert_eq!(post(json!({"session_id": "s_queue01", "text": format!("m{i}"), "domain": "personal"})).0, 200); }
        let (code, doc) = post(json!({"session_id": "s_queue01", "text": "overflow", "domain": "personal"}));
        assert!(code == 409 && doc["code"] == "queue_full", "{doc}");
        assert_eq!(get_api(r, "s_queue01").unwrap().1["queue"]["items"].as_array().unwrap().len(), MAX_ITEMS);
        assert!(queued_attachment_ids(r, "s_queue01").contains(&up.meta.id));

        // Remove: id validated, unknown ids 404, removal keeps FIFO order.
        assert_eq!(remove_api(r, &json!({"session_id": "s_queue01", "id": "../x"})).unwrap().0, 400);
        assert_eq!(remove_api(r, &json!({"session_id": "s_queue01", "id": "q_0000000000000000"})).unwrap().0, 404);
        let first = load(r, "s_queue01").items[0].id.clone();
        let (code, doc) = remove_api(r, &json!({"session_id": "s_queue01", "id": first})).unwrap();
        assert!(code == 200 && doc["queue"]["items"][0]["text"] == "m1", "{doc}");

        // A queued message belongs to its topic's workspace, whatever the client sends.
        chat::write_test_session(r, "s_queue02", "work");
        let _busy2 = chat::test_claim("s_queue02");
        let (code, doc) = post(json!({"session_id": "s_queue02", "text": "x", "domain": "personal"}));
        assert!(code == 200 && doc["queue"]["items"][0]["domain"] == "work", "{doc}");
        // Its to-do is looked up there as well.
        let tid = Todos::new(r).add("personal", "active", "P2", "Water the plants", &json!({})).unwrap()["todo"]["id"].clone();
        let (code, doc) = post(json!({"session_id": "s_queue02", "text": "x", "domain": "personal", "todo_id": tid}));
        assert!(tid.is_string() && code == 400, "{tid} {doc}");

        // Restart pauses non-empty queues; resume clears the pause; empty queues leave no file.
        assert_eq!(pause_all_on_startup(r), 2);
        let q = load(r, "s_queue01");
        assert!(q.paused && q.pause_reason.as_deref() == Some(PAUSE_RESTART));
        assert_eq!(resume_api(r, &json!({"session_id": "s_queue01"})).unwrap().1["queue"]["paused"], false);
        let only = load(r, "s_queue02").items[0].id.clone();
        remove_api(r, &json!({"session_id": "s_queue02", "id": only})).unwrap();
        assert!(!path(r, "s_queue02").exists());
        delete(r, "s_queue01");
        assert!(!has_items(r, "s_queue01"));
    }
}
