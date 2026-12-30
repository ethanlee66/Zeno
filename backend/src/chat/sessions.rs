//! Chat sessions in the store: writing turns and events, listing, renaming, deleting, and sweeping attachments.
use super::{
    ChatRecord, ChatSession, EnginePref, MAIN_SESSION_ID, MainEventInput, chat_max_concurrent,
    compaction::{MAIN_MAX_RECORDS, MAIN_WINDOW_TRIGGER, compact_main_window, dialogue_count, main_split}, old_cards,
    records::NativeHandle, rewind, runs::{active_run, active_run_logs, with_coord}, session_running, text::one_line, valid_session_id,
};
use crate::{
    brain::providers, chat_attachments::{self, reply_images}, chat_permissions, chat_queue, chat_runlog::RunLog, events::{self, redact},
    http::Http, i18n::Locale, session_store::{self, chat as store_chat}, todos::Todos,
    util::{self, Lock, Result, iso_now, s},
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, sync::atomic::Ordering, time::Duration};

const MAIN_HISTORY_MAX: i64 = 100;
const TITLE_MAX_CHARS: usize = 60;
const ORPHAN_ATTACHMENT_MIN_AGE: Duration = Duration::from_secs(6 * 3600);
const MAIN_ATTACHMENT_RETENTION: Duration = Duration::from_secs(30 * 86_400);

pub(super) fn new_main_session(now_iso: &str) -> ChatSession {
    ChatSession { id: MAIN_SESSION_ID.into(), domain: "all".into(), title: "Zeno 主会话".into(), created_at: now_iso.into(), updated_at: now_iso.into(), ..Default::default() }
}

/// Appends a finished turn to the main session: whether its window is due for a compaction, and the `seq` of the first
/// record (`None`: nothing was stored).
pub(super) fn persist_main_turn(
    root: &Path,
    records: &[ChatRecord],
    engine_pref: Option<&EnginePref>,
    native_handle: Option<&NativeHandle>,
    ts: &str,
    deleted: impl Fn() -> bool,
) -> Result<(bool, Option<i64>)> {
    let loc = crate::runtime::locale(root);
    session_store::write(root, |c| {
        if with_coord(|_| deleted()) { return Ok((false, None)); }
        let mut latest = store_chat::load_on(c, MAIN_SESSION_ID)?.unwrap_or_else(|| new_main_session(ts));
        latest.updated_at = ts.into();
        latest.engine_pref = engine_pref.cloned();
        if let Some(nh) = native_handle { nh.store_in(&mut latest); }
        latest.messages.extend(records.iter().cloned());
        if dialogue_count(&latest.messages) > MAIN_WINDOW_TRIGGER * 2 || latest.messages.len() > MAIN_MAX_RECORDS {
            compact_main_window(loc, &mut latest);
        }
        store_chat::save_on(c, &latest, records)?;
        Ok((main_split(&latest.messages) > 0, Some(first_seq(c, MAIN_SESSION_ID, records)?)))
    }).map_err(|e| format!("主会话保存失败，本轮未写入：{}", redact(&e, 160)))
}

/// `seq` of the first of the records just appended.
fn first_seq(c: &rusqlite::Connection, id: &str, records: &[ChatRecord]) -> Result<i64> { Ok(store_chat::last_seq_on(c, id)? - records.len() as i64 + 1) }

/// Appends a finished turn to any other session and answers the `seq` of its first record. The turn owns the header until then: it holds the session's lock, and
/// a rename is refused meanwhile. `Ok(None)`: the session was deleted during the turn and stays deleted. The flag
/// covers this process; a row that is gone although the turn began from it, everything else.
pub(super) fn persist_turn(root: &Path, sess: &ChatSession, records: &[ChatRecord], deleted: impl Fn() -> bool) -> Result<Option<i64>> {
    session_store::write(root, |c| {
        if with_coord(|_| deleted()) || (!sess.messages.is_empty() && store_chat::header_on(c, &sess.id)?.is_none()) { return Ok(None); }
        store_chat::save_on(c, sess, records)?;
        first_seq(c, &sess.id, records).map(Some)
    })
}

/// The session with its live messages. `Err` when the store is unavailable: never the same as a missing session.
pub(crate) fn read_session(root: &Path, id: &str) -> Result<Option<ChatSession>> { store_chat::load(root, id) }

/// Workspace of a stored topic. A topic keeps it whatever the client sends; `None` for the main and a new conversation.
pub(crate) fn topic_domain(root: &Path, id: &str) -> Result<Option<String>> {
    if id == MAIN_SESSION_ID { return Ok(None); }
    Ok(read_session(root, id)?.map(|s| s.domain))
}

pub fn ensure_main_session(root: &Path) -> Result<ChatSession> {
    if let Some(sess) = read_session(root, MAIN_SESSION_ID)? { return Ok(sess); }
    session_store::write(root, |c| {
        if let Some(sess) = store_chat::load_on(c, MAIN_SESSION_ID)? { return Ok(sess); }
        let sess = new_main_session(&iso_now());
        store_chat::save_on(c, &sess, &[])?;
        Ok(sess)
    })
}

pub fn get_main_session(root: &Path) -> Result<Http> {
    ensure_main_session(root)?;
    get_session(root, MAIN_SESSION_ID)
}

pub fn append_main_event(root: &Path, input: MainEventInput) -> Result<bool> {
    let (loc, now_iso) = (crate::runtime::locale(root), iso_now());
    let Some(rec) = main_event_record(root, MAIN_SESSION_ID, input, &now_iso) else { return Ok(false) };
    let added = session_store::write(root, |c| {
        let mut sess = store_chat::load_on(c, MAIN_SESSION_ID)?.unwrap_or_else(|| new_main_session(&now_iso));
        if repeats_event(&sess, &rec) { return Ok(false); }
        write_main_events(c, loc, &mut sess, std::slice::from_ref(&rec), &now_iso)?;
        Ok(true)
    })?;
    if !added { log_repeated_event(root, &rec); }
    Ok(added)
}

/// A `system_event` for one chat session (deduplicated by kind + `ref_id` like the main session). The main session
/// goes through [`append_main_event`]; any other session is written under its turn lock, so an event never races a
/// running turn's save: `Ok(false)` while a turn holds the session (callers retry later). A session that no longer
/// exists (see [`session_exists`]), or a duplicate, counts as delivered (`Ok(true)`).
pub fn append_session_event(root: &Path, session_id: &str, input: MainEventInput) -> Result<bool> {
    if session_id == MAIN_SESSION_ID { return append_main_event(root, input).map(|_| true); }
    if !valid_session_id(session_id) { return Ok(true); }
    let Some(_turn_lock) = Lock::wait(&root.join("state/locks").join(format!("chat-{session_id}.lock")), 1.0)? else { return Ok(false) };
    if active_run(session_id).is_some() { return Ok(false); }
    let now_iso = iso_now();
    let Some(rec) = main_event_record(root, session_id, input, &now_iso) else { return Ok(true) };
    let repeated = session_store::write(root, |c| {
        let Some(mut sess) = store_chat::load_on(c, session_id)? else { return Ok(false) };
        if repeats_event(&sess, &rec) { return Ok(true); }
        sess.updated_at = now_iso;
        store_chat::save_on(c, &sess, std::slice::from_ref(&rec))?;
        Ok(false)
    })?;
    if repeated { log_repeated_event(root, &rec); }
    Ok(true)
}

/// Whether the session is still there (stored, or its first turn is running); yes while the store cannot tell.
pub(crate) fn session_exists(root: &Path, session_id: &str) -> bool {
    valid_session_id(session_id) && (session_running(session_id) || !matches!(store_chat::exists(root, session_id), Ok(false)))
}

/// Where the chat notice of finished work goes: back to where the work was started, and to the main session only when
/// it was started nowhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResultRoute<'a> { Nowhere, Main, Session(&'a str) }

/// `session` / `todo`: the originating chat session and the linked todo (which shows its own results).
pub(crate) fn result_route<'a>(session: Option<&'a str>, todo: Option<&str>) -> ResultRoute<'a> {
    let set = |v: &&str| !v.trim().is_empty();
    match session.filter(set).map(str::trim) {
        Some(MAIN_SESSION_ID) => ResultRoute::Main,
        Some(sid) => ResultRoute::Session(sid),
        None if todo.filter(set).is_some() => ResultRoute::Nowhere,
        None => ResultRoute::Main,
    }
}

fn main_event_record(root: &Path, session_id: &str, input: MainEventInput, now_iso: &str) -> Option<ChatRecord> {
    let (title, body) = (input.title.trim(), input.body.trim());
    if title.is_empty() && body.is_empty() {
        events::log(root, "main session event skipped (empty title and body)");
        return None;
    }
    let kind = input.kind.trim().to_string();
    let ref_id = input.ref_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let content = match (title.is_empty(), body.is_empty()) {
        (false, false) => format!("**{title}**\n{body}"),
        (false, true) => title.into(),
        _ => body.into(),
    };
    let content = providers::redact_secrets(&content);
    Some(ChatRecord {
        role: "system_event".into(), images: reply_images::capture(root, session_id, &content), content, at: now_iso.into(),
        proposal_ids: input.proposal_ids, channel: Some("system".into()),
        event_kind: (!kind.is_empty()).then_some(kind),
        event_domain: input.domain.filter(|d| !d.trim().is_empty()),
        event_ref: ref_id, ..Default::default()
    })
}

/// One of the last 40 messages is the same event (kind + ref).
fn repeats_event(sess: &ChatSession, rec: &ChatRecord) -> bool {
    rec.event_kind.is_some() && rec.event_ref.is_some() && sess.messages.iter().rev().take(40)
        .any(|m| m.role == "system_event" && m.event_kind == rec.event_kind && m.event_ref == rec.event_ref)
}

fn log_repeated_event(root: &Path, rec: &ChatRecord) {
    events::log(root, &format!("main session event skipped (duplicate): kind={}", rec.event_kind.as_deref().unwrap_or("")));
}

fn write_main_events(c: &rusqlite::Connection, loc: Locale, sess: &mut ChatSession, recs: &[ChatRecord], now_iso: &str) -> Result<()> {
    sess.messages.extend(recs.iter().cloned());
    sess.updated_at = now_iso.into();
    compact_main_window(loc, sess);
    store_chat::save_on(c, sess, recs)
}

/// Sessions are kept until the owner deletes them; this only sweeps attachments no session (chat or task) or queue still owns
/// (nothing while the store cannot tell which sessions exist).
pub(super) fn sweep_session_attachments(root: &Path) {
    let ids = |c: &rusqlite::Connection| Ok([session_store::chat_ids(c)?, session_store::runner_ids(c)?].concat());
    let Ok(stored) = session_store::read(root, ids) else { return };
    let stored: HashSet<String> = stored.into_iter().collect();
    chat_attachments::sweep_orphans(root, |sid| stored.contains(sid) || chat_queue::has_items(root, sid), ORPHAN_ATTACHMENT_MIN_AGE);
    sweep_main_attachments(root);
}

/// Main-session images are kept for its history, but only those the live window (or the queue) still references survive
/// past 30 days.
pub(super) fn sweep_main_attachments(root: &Path) {
    let Ok(Some(main)) = read_session(root, MAIN_SESSION_ID) else { return };
    let mut referenced: HashSet<String> = main.messages.iter()
        .flat_map(|m| m.attachments.iter().map(|a| &a.id).chain(m.images.iter().filter_map(|i| i.id.as_ref())).cloned()).collect();
    // Queued (not yet sent) messages keep their attachments.
    referenced.extend(chat_queue::queued_attachment_ids(root, MAIN_SESSION_ID));
    chat_attachments::sweep_unreferenced(root, MAIN_SESSION_ID, &referenced, MAIN_ATTACHMENT_RETENTION);
}

fn live_session_title(log: &RunLog) -> String {
    if log.session_id == MAIN_SESSION_ID { return "Zeno 主会话".into(); }
    let raw = s(&log.user["text"]);
    if !raw.trim().is_empty() { return one_line(&providers::redact_secrets(&raw), 40); }
    if let Some(name) = log.user["attachments"].as_array().and_then(|a| a.first()).map(|v| s(&v["name"])).filter(|n| !n.trim().is_empty()) {
        return one_line(&name, 40);
    }
    String::new()
}

fn session_queue_count(root: &Path, sid: &str) -> usize {
    if !root.join("state/chat_queue").join(format!("{sid}.json")).is_file() { return 0; }
    chat_queue::load(root, sid).items.len()
}

pub fn list_sessions(root: &Path, domain: Option<&str>) -> Result<Value> {
    let filter_dom = domain.map(str::trim).filter(|s| !s.is_empty())
        .map(|raw| if raw == "all" { Ok("all".into()) } else { Todos::new(root).lookup(raw)?.ok_or_else(|| format!("unknown domain: {raw}")) })
        .transpose()?;
    let (mut main_item, mut items, mut seen) = (None, vec![], HashSet::new());
    let (asking, pinned) = (store_chat::open_questions(root)?, store_chat::pinned(root)?);
    let live = active_run_logs();
    for (sess, message_count) in store_chat::headers(root)? {
        let is_main = sess.id == MAIN_SESSION_ID;
        seen.insert(sess.id.clone());
        if !is_main && filter_dom.as_ref().is_some_and(|d| &sess.domain != d) { continue; }
        // `updated_at` moves when the reply is stored; a chat the owner takes up again counts from the start of the turn.
        let started = live.iter().find(|l| l.session_id == sess.id).map(|l| &l.started_at);
        let row = json!({
            "id": sess.id, "domain": sess.domain, "todo_id": sess.todo_id, "title": sess.title,
            "created_at": sess.created_at, "updated_at": sess.updated_at, "active_at": started.map_or(&sess.updated_at, |at| at.max(&sess.updated_at)), "message_count": message_count,
            "is_main": is_main, "archived_count": sess.archived_count, "has_summary": sess.rolling_summary.as_deref().is_some_and(|t| !t.trim().is_empty()),
            "last_compacted_at": sess.last_compacted_at, "running": session_running(&sess.id),
            "pending_permission": chat_permissions::broker().has_pending(&sess.id), "pending_question": asking.contains(&sess.id), "queue_count": session_queue_count(root, &sess.id),
            "pinned": pinned.contains(&sess.id),
        });
        if is_main { main_item = Some(row); } else { items.push(row); }
    }
    // Include brand-new sessions whose first turn is still running (not yet stored).
    for log in live {
        if !seen.insert(log.session_id.clone()) { continue; }
        let is_main = log.session_id == MAIN_SESSION_ID;
        if !is_main && filter_dom.as_ref().is_some_and(|d| &log.domain != d) { continue; }
        let row = json!({
            "id": log.session_id, "domain": log.domain, "todo_id": log.todo_id, "title": live_session_title(&log),
            "created_at": log.started_at, "updated_at": log.started_at, "active_at": log.started_at, "message_count": 0,
            "is_main": is_main, "archived_count": 0, "has_summary": false, "last_compacted_at": Value::Null,
            "running": true, "pending_permission": chat_permissions::broker().has_pending(&log.session_id),
            "queue_count": session_queue_count(root, &log.session_id),
        });
        if is_main { main_item = Some(row); } else { items.push(row); }
    }
    items.sort_by(|a, b| s(&b["active_at"]).cmp(&s(&a["active_at"])));
    if let Some(m) = main_item { items.insert(0, m); }
    let mut out = json!({"ok": true, "sessions": items, "max_concurrent": chat_max_concurrent()});
    crate::dispatch::api::add_children(root, &mut out);
    Ok(out)
}

pub fn get_session(root: &Path, id: &str) -> Result<Http> {
    let id = id.trim();
    if !valid_session_id(id) { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])); }
    let Some(sess) = read_session(root, id)? else {
        if let Some(log) = active_run_logs().into_iter().find(|l| l.session_id == id) {
            let transient = ChatSession {
                id: log.session_id.clone(), domain: log.domain.clone(), todo_id: log.todo_id.clone(),
                title: live_session_title(&log), created_at: log.started_at.clone(), updated_at: log.started_at.clone(),
                ..Default::default()
            };
            return Ok((200, json!({"ok": true, "session": transient})));
        }
        return Ok((404, json!({"ok": false, "code": "not_found", "error": "会话不存在"})));
    };
    let mut doc = serde_json::to_value(&sess).map_err(|e| e.to_string())?;
    if let Some(msgs) = doc["messages"].as_array_mut() {
        old_cards::hydrate(root, &sess.domain, msgs, &sess.messages);
        rewind::annotate(msgs, &sess.messages, sess.archived_count as i64 + 1, true);
    }
    Ok((200, json!({"ok": true, "session": doc})))
}

/// `GET /api/chat/main/history?before=&limit=` → `{ok, messages, next_before}`: main-session records older than the
/// live window (no cursor) or than `before`, the `seq` of the oldest record already there; oldest first and shaped like
/// [`get_session`]'s.
pub fn main_history(root: &Path, before: Option<&str>, limit: i64) -> Result<Http> {
    let cursor = match before {
        Some(raw) if !util::is_match(r"^[1-9][0-9]{0,17}$", raw) => return Ok(crate::http::error_code(400, "invalid_cursor", "before 格式无效")),
        raw => raw.and_then(|c| c.parse::<i64>().ok()),
    };
    let (page, more) = store_chat::main_history(root, cursor, limit.clamp(1, MAIN_HISTORY_MAX) as usize)?;
    let next = page.first().filter(|_| more).map(|(seq, _)| seq.to_string());
    let first = page.first().map_or(1, |(seq, _)| *seq);
    let recs: Vec<ChatRecord> = page.into_iter().map(|(_, m)| m).collect();
    let mut msgs = recs.iter().map(serde_json::to_value).collect::<std::result::Result<Vec<Value>, _>>().map_err(|e| e.to_string())?;
    old_cards::hydrate(root, "all", &mut msgs, &recs);
    rewind::annotate(&mut msgs, &recs, first, false);
    Ok((200, json!({"ok": true, "messages": msgs, "next_before": next})))
}

/// `POST /api/chat/session/rename {id, title}` → `{ok, title}`. `updated_at` stays: a rename is not news. A turn
/// stores its session's title when it ends, so a running one is refused (409 `busy`).
pub fn rename_session(root: &Path, body: &Value) -> Result<Http> {
    let id = s(&body["id"]).trim().to_string();
    if !valid_session_id(&id) { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])); }
    if id == MAIN_SESSION_ID { return Ok(crate::http::error(400, "长期主会话不可重命名")); }
    let title = util::clean(body["title"].as_str().unwrap_or(""));
    if title.is_empty() { return Ok(crate::http::error(400, "标题不能为空")); }
    if title.chars().count() > TITLE_MAX_CHARS { return Ok(crate::http::error(400, format!("标题最多 {TITLE_MAX_CHARS} 个字"))); }
    let busy = || Ok(crate::http::error_code(409, "busy", "该对话正在回复，请等本轮结束后再重命名"));
    if session_running(&id) { return busy(); }
    let Some(_turn_lock) = Lock::wait(&root.join("state/locks").join(format!("chat-{id}.lock")), 1.0)? else { return busy() };
    if session_running(&id) { return busy(); }
    let found = session_store::write(root, |c| {
        let Some(mut sess) = store_chat::header_on(c, &id)? else { return Ok(false) };
        sess.title = title.clone();
        store_chat::save_on(c, &sess, &[])?;
        Ok(true)
    })?;
    if !found { return Ok(crate::http::error_code(404, "not_found", "会话不存在")); }
    Ok((200, json!({"ok": true, "title": title})))
}

/// `POST /api/chat/session/pin {id, pinned}` → `{ok, pinned}`. Works while a reply runs and leaves `updated_at` alone.
pub fn pin_session(root: &Path, body: &Value) -> Result<Http> {
    let id = s(&body["id"]).trim().to_string();
    if !valid_session_id(&id) { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])); }
    if id == MAIN_SESSION_ID { return Ok(crate::http::error(400, "长期主会话始终在最上面，不需要置顶")); }
    let Some(pinned) = body["pinned"].as_bool() else { return Ok(crate::http::error(400, "pinned 必须是 true 或 false")) };
    if !session_store::write(root, |c| store_chat::set_pinned_on(c, &id, pinned))? { return Ok(crate::http::error_code(404, "not_found", "会话不存在")); }
    Ok((200, json!({"ok": true, "pinned": pinned})))
}

pub fn delete_session(root: &Path, body: &Value) -> Result<Http> {
    let id = s(&body["id"]).trim().to_string();
    if !valid_session_id(&id) { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])); }
    if id == MAIN_SESSION_ID { return Ok(crate::http::error(400, "长期主会话不可删除")); }
    // Transaction first, coordinator inside it, like the final save of a turn: whichever comes second sees the other.
    session_store::write(root, |c| {
        store_chat::delete_on(c, &id)?;
        with_coord(|co| if let Some(flags) = co.active.get(&id) {
            flags.deleted.store(true, Ordering::Relaxed);
            flags.cancel.store(true, Ordering::Relaxed);
        });
        Ok(())
    })?;
    chat_attachments::delete_session(root, &id);
    chat_queue::delete(root, &id);
    crate::runners::managed_cli::delete_chat_runner_session_if_clean(root, &id);
    crate::dispatch::on_topic_deleted(root, &id);
    Ok((200, json!({"ok": true, "id": id})))
}
