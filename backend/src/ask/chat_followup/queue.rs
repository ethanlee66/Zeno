//! Sending what waits in a chat's queue (`crate::data::chat_queue`): by itself when a reply has ended, or because the owner
//! asks for it.
use crate::{
    base::{events, http::Http, util::{self, Result, iso_now, s}},
    data::{
        chat_queue::{AfterRun, MAX_ITEMS, PAUSE_ERROR, content_arg, decide, has_file, item_arg, load, new_item_id, not_found, outcome_of_record, session_arg, session_pending, with_queue},
        chat_runlog::{Outcome, RunLog}, chat_runs, records::chat::{FOLLOWUP_CHANNEL, QueueItem},
        session_store::chat as store_chat, todos::Todos,
    },
    ask::chat,
};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::{Duration, Instant}};

const DISPATCH_GIVE_UP: Duration = Duration::from_secs(15 * 60);

/// `POST /api/chat/queue {session_id, text, attachment_ids?, domain, todo_id?}`
pub fn enqueue_api(root: &Path, body: &Value) -> Result<Http> {
    let Some(sid) = session_arg(&body["session_id"]) else { return Ok(crate::base::http::error_tr(root, 400, "invalid_session_id", &[])) };
    let store = Todos::new(root);
    let raw_domain = s(&body["domain"]).trim().to_string();
    let domain = if raw_domain.is_empty() || raw_domain == "all" { "all".to_string() } else {
        match store.lookup(&raw_domain)? { Some(d) => d, None => return Ok(crate::base::http::error(400, format!("unknown domain: {raw_domain}"))) }
    };
    let domain = chat::topic_domain(root, &sid)?.unwrap_or(domain);
    let todo_id = util::first_str(body, &["todo_id"]).map(str::to_string);
    if let Some(tid) = todo_id.as_deref() {
        if domain == "all" { return Ok(crate::base::http::error(400, "传入 todo_id 时必须指定明确的单域")); }
        if store.get(&domain, tid)?.is_none() { return Ok(crate::base::http::error(400, format!("todo_id {tid} 不属于域 {domain}"))); }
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
    if !q.paused && !chat_runs::session_running(&sid) { idle_check(root, &sid); }
    Ok((200, json!({"ok": true, "queue": load(root, &sid)})))
}

enum SendNow { Missing, NeedsOwner, Steered(Value), First }

/// `POST /api/chat/queue/send_now {session_id, id}` → `{ok, queue, mode, steer_id?}`: into the running reply when the
/// engine takes it (`steered`), else that reply is stopped and the message is sent next (`interrupted`); right away
/// when nothing runs (`started`). The item leaves the queue only once the reply or its own turn has it.
pub fn send_now_api(root: &Path, body: &Value) -> Result<Http> {
    let (sid, id) = match item_arg(root, body) { Ok(arg) => arg, Err(e) => return Ok(e) };
    let (next, q) = with_queue(root, &sid, |q| -> Result<SendNow> {
        let Some(at) = q.items.iter().position(|i| i.id == id) else { return Ok(SendNow::Missing) };
        if chat_runs::session_running(&sid) {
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
        SendNow::NeedsOwner => Ok(crate::base::http::error_tr(root, 409, "needs_owner", &[])),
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

/// `POST /api/chat/queue/resume {session_id}`: the owner's explicit go; dispatches the next item now when idle.
pub fn resume_api(root: &Path, body: &Value) -> Result<Http> {
    let Some(sid) = session_arg(&body["session_id"]) else { return Ok(crate::base::http::error_tr(root, 400, "invalid_session_id", &[])) };
    let (_, q) = with_queue(root, &sid, |q| { (q.paused, q.pause_reason) = (false, None); })?;
    if !q.items.is_empty() && !chat_runs::session_running(&sid) { spawn_dispatch(root.to_path_buf(), sid.clone()); }
    Ok((200, json!({"ok": true, "queue": q})))
}

/// Called once a run (any origin) has ended and released the session.
pub(crate) fn after_run(root: &Path, log: &RunLog) {
    if crate::base::runtime::cancelled() || !has_file(root, &log.session_id) { return; }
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
            if super::pending_for(root, sid) { return; }
            let q = load(root, sid);
            if !q.items.is_empty() && !q.paused { spawn_dispatch(root.to_path_buf(), sid.to_string()); }
        }
    }
}

/// Dispatches the next item when the queue is unpaused and the session idle (after sub-agent follow-ups ran).
pub(crate) fn kick(root: &Path, sid: &str) {
    if crate::base::runtime::cancelled() || !has_file(root, sid) || chat_runs::session_running(sid) { return; }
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

/// Dispatches the session's next item on a background thread, retrying with backoff while every chat slot is busy.
pub(crate) fn spawn_dispatch(root: PathBuf, sid: String) {
    std::thread::spawn(move || {
        let (start, mut delay) = (Instant::now(), Duration::from_millis(250));
        loop {
            match chat::dispatch_next_queued(&root, &sid) {
                chat::QueuedRun::NoPermit if start.elapsed() < DISPATCH_GIVE_UP => {
                    std::thread::sleep(delay);
                    delay = (delay * 2).min(Duration::from_secs(30));
                }
                chat::QueuedRun::NoPermit => {
                    events::log_warn(&root, "Ask Zeno queue: no free chat slot for 15 minutes; queued messages stay until the next run ends or the owner resumes");
                    break;
                }
                chat::QueuedRun::Ran(Some(log)) => {
                    super::turn_ended(&root, &log);
                    break;
                }
                _ => break,
            }
        }
    });
}
