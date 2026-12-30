//! Whether the owner has answered in the original chat. Rules decide, no model (docs/design/todo-card.md §5).
use super::{Workspace, micros, row_time, tidy_text};
use crate::{
    base::{chat_rows, events::{self, array}, util::{self, s}},
    data::{evidence, todo_card::{Entry, Replied}, todos::Todo},
    channels::inbox_rows,
};
use chrono::Local;
use serde_json::Value;

/// How far back every pass looks for the owner's replies. A new card also looks at everything since its message.
const REPLY_HOURS: i64 = 72;
const REPLIED_CHARS: usize = 200;

pub(super) fn chat_of(row: &Value) -> String { util::first_str(row, &["chat_id", "chat_username", "wx_chat_hash"]).unwrap_or("").into() }

/// The owner's answer among `rows` (their own messages) to what they were asked last: a quote or thread reply to one of
/// the to-do's messages, or a message of the same chat that triage noted on the to-do. The earliest counts.
pub(super) fn find_reply(e: &Entry, todo: &Todo, rows: &[Value]) -> Option<Replied> {
    let asked = micros(&e.asked).unwrap_or(i64::MAX);
    rows.iter().filter(|r| {
        let id = s(&r["id"]);
        if id.is_empty() || micros(row_time(r)).is_none_or(|at| at < asked) { return false; }
        if ["reply_to", "thread_id"].iter().any(|k| r[*k].as_str().is_some_and(|q| q != id && todo.source_ids.iter().any(|i| i == q))) { return true; }
        !e.chat.is_empty() && chat_of(r) == e.chat && todo.source_ids.contains(&id)
    }).min_by_key(|r| micros(row_time(r)).unwrap_or(i64::MAX))
        .map(|r| Replied { text: tidy_text(&s(&r["content"]), REPLIED_CHARS), message_id: s(&r["id"]), at: row_time(r).into() })
}

impl Workspace<'_> {
    pub(super) fn mine(&self, row: &Value) -> bool { self.signals.is_self(row) }

    /// The owner's messages of the last [`REPLY_HOURS`] in this workspace.
    pub(super) fn own_messages(&self) -> Vec<Value> {
        let mut rows = array(&inbox_rows::feishu(self.root, self.inbox, (REPLY_HOURS / 24) as usize)["window_messages"]).to_vec();
        rows.extend(inbox_rows::wechat_rows(self.root, REPLY_HOURS, 1000).into_iter().filter(|r| events::message_domain(self.reg, &r["domain"]).as_deref() == Some(self.id)));
        rows.extend(chat_rows::recent(self.root, self.inbox, REPLY_HOURS).into_iter().map(|(_, r)| r));
        rows.retain(|r| self.mine(r));
        rows
    }

    /// The owner's messages in the chat of `id` since it was sent.
    pub(super) fn own_since(&self, id: &str, time: &str) -> Vec<Value> {
        let Some(at) = micros(time) else { return vec![] };
        let window = (Local::now().timestamp() - at.div_euclid(1_000_000)).max(0) + 60;
        evidence::chat_neighbours(self.root, id, window).filter(|n| n.domain == self.id)
            .map(|n| n.rows.into_iter().map(|(_, r)| r).filter(|r| self.mine(r)).collect()).unwrap_or_default()
    }
}
