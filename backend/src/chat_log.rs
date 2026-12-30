//! The chat sessions as a notice board: notices for the main session and the record of what chats changed. Stores only;
//! never starts or looks at a run.
pub(crate) mod text;
pub(crate) mod window;

use crate::{
    chat_attachments::reply_images, events, i18n::Locale,
    records::chat::{ChatRecord, ChatSession, MAIN_SESSION_ID}, session_store::{self, chat as store_chat},
    util::{self, Result, iso_now},
};
use serde_json::json;
use std::path::Path;
use window::compact_main_window;

pub const CHAT_ACTIONS_LOG: &str = "state/chat_actions.log";

#[derive(Clone, Debug, Default)]
pub struct MainEventInput {
    pub kind: String,
    pub domain: Option<String>,
    pub ref_id: Option<String>,
    pub title: String,
    pub body: String,
    pub proposal_ids: Vec<String>,
}

pub(crate) fn new_main_session(now_iso: &str) -> ChatSession {
    ChatSession { id: MAIN_SESSION_ID.into(), domain: "all".into(), title: "Zeno 主会话".into(), created_at: now_iso.into(), updated_at: now_iso.into(), ..Default::default() }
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

pub(crate) fn main_event_record(root: &Path, session_id: &str, input: MainEventInput, now_iso: &str) -> Option<ChatRecord> {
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
    let content = util::redact_secrets(&content);
    Some(ChatRecord {
        role: "system_event".into(), images: reply_images::capture(root, session_id, &content), content, at: now_iso.into(),
        proposal_ids: input.proposal_ids, channel: Some("system".into()),
        event_kind: (!kind.is_empty()).then_some(kind),
        event_domain: input.domain.filter(|d| !d.trim().is_empty()),
        event_ref: ref_id, ..Default::default()
    })
}

/// One of the last 40 messages is the same event (kind + ref).
pub(crate) fn repeats_event(sess: &ChatSession, rec: &ChatRecord) -> bool {
    rec.event_kind.is_some() && rec.event_ref.is_some() && sess.messages.iter().rev().take(40)
        .any(|m| m.role == "system_event" && m.event_kind == rec.event_kind && m.event_ref == rec.event_ref)
}

pub(crate) fn log_repeated_event(root: &Path, rec: &ChatRecord) {
    events::log(root, &format!("main session event skipped (duplicate): kind={}", rec.event_kind.as_deref().unwrap_or("")));
}

fn write_main_events(c: &rusqlite::Connection, loc: Locale, sess: &mut ChatSession, recs: &[ChatRecord], now_iso: &str) -> Result<()> {
    sess.messages.extend(recs.iter().cloned());
    sess.updated_at = now_iso.into();
    compact_main_window(loc, sess);
    store_chat::save_on(c, sess, recs)
}

pub fn record_chat_action(root: &Path, session: &str, domain: &str, todo_id: &str, title: &str, action: &str, via: &str) {
    let row = json!({"at": iso_now(), "session": session, "domain": domain, "todo_id": todo_id, "title": title.chars().take(160).collect::<String>(), "action": action, "via": via});
    let _ = util::append_jsonl(&root.join(CHAT_ACTIONS_LOG), &[row]);
}
