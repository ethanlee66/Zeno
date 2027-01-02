//! Editing a sent message: the turn that sends it again first removes it and everything after it. The engine then
//! starts a new conversation from the history that is left.
use super::{ChatRecord, ChatSession, turn::TurnError};
use crate::{
    base::{i18n, util::Result},
    data::{records::chat::NativeHandle, session_store::{self, chat as store_chat}},
};
use serde_json::{Value, json};
use std::path::Path;

/// History limits of a turn whose engine knows nothing of the conversation (any more): after a rewind, and when a CLI
/// cannot resume its session (`super::cli::history_limits`).
pub(super) const HISTORY_RECORDS: usize = 60;
pub(super) const HISTORY_CHARS: usize = 60_000;
pub(super) const HISTORY_MSG_CHARS: usize = 8000;

/// The message to replace; `at` tells whether the client saw the same one.
pub(super) struct Rewind { seq: i64, at: String }

pub(super) fn refusal(root: &Path, code: &str) -> TurnError { TurnError::coded(code, i18n::t(root, &format!("err.{code}"), &[])) }

/// A live message the owner wrote as a turn of its own.
pub(super) fn editable(m: &ChatRecord) -> bool { m.role == "user" && !m.steer && m.channel.as_deref().is_none_or(|c| c == "desktop") }

/// Numbers the messages of a session view (`first`: seq of the first one) and marks the live ones that can be edited.
pub(super) fn annotate(msgs: &mut [Value], recs: &[ChatRecord], first: i64, live: bool) {
    for (i, (doc, rec)) in msgs.iter_mut().zip(recs).enumerate() {
        doc["seq"] = json!(first + i as i64);
        if live && editable(rec) { doc["editable"] = json!(true); }
    }
}

impl Rewind {
    pub(super) fn parse(root: &Path, body: &Value) -> std::result::Result<Option<Self>, TurnError> {
        let raw = &body["rewind"];
        if raw.is_null() { return Ok(None); }
        match (raw["seq"].as_i64(), raw["created_at"].as_str()) {
            (Some(seq), Some(at)) if seq > 0 => Ok(Some(Self { seq, at: at.into() })),
            _ => Err(refusal(root, "rewind_conflict")),
        }
    }

    /// Checks the message and shortens the loaded session; the store is not touched yet.
    pub(super) fn shorten(&self, root: &Path, sess: &mut ChatSession) -> std::result::Result<(), TurnError> {
        if self.seq <= sess.archived_count as i64 { return Err(refusal(root, "rewind_unsupported")); }
        let at = usize::try_from(self.seq).unwrap_or(usize::MAX) - sess.archived_count - 1;
        let Some(rec) = sess.messages.get(at).filter(|m| m.at == self.at) else { return Err(refusal(root, "rewind_conflict")) };
        if !editable(rec) { return Err(refusal(root, "rewind_unsupported")); }
        sess.messages.truncate(at);
        NativeHandle::default().store_in(sess);
        Ok(())
    }

    /// Removes the messages; `false` when they are no longer the ones checked.
    pub(super) fn commit(&self, root: &Path, id: &str) -> Result<bool> {
        session_store::write(root, |c| {
            let Some(mut sess) = store_chat::header_on(c, id)? else { return Ok(false) };
            let same = store_chat::messages_after_on(c, id, self.seq - 1, self.seq)?.first().is_some_and(|(_, m)| m.at == self.at && editable(m));
            if !same || self.seq <= sess.archived_count as i64 { return Ok(false); }
            store_chat::cut_on(c, id, self.seq)?;
            NativeHandle::default().store_in(&mut sess);
            store_chat::save_on(c, &sess, &[])?;
            Ok(true)
        })
    }
}
