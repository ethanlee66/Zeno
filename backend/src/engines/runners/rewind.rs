//! Taking back the last turns of a managed session: their messages, events and files go, their numbers are never used
//! again, and the agent starts a new conversation from what is left.
use super::{managed_cli::session_dir};
use crate::{
    base::util::{Result, iso_now},
    data::{records::runner::SessionEvent, session_store::runner::{self as store, SessionTx}},
};
use std::{fs, path::Path};

/// Removes the turns from `from` on, inside the transaction that starts the next one. The `rewind` event tells readers
/// that follow the events by `seq`.
pub(super) fn cut(s: &mut SessionTx<'_>, from: u32) -> Result<()> {
    s.cut(SessionEvent { kind: "rewind".into(), turn: from, from_turn: Some(from), ts: iso_now(), ..Default::default() })?;
    // Fast Brain has no conversation of its own: it reads the stored messages on every turn.
    if s.meta.runner_id != "fast" { s.meta.native_session_id = None; }
    Ok(())
}

/// The files of the turns `from..=to`: the next prompt is rebuilt from what is left there.
pub(super) fn remove_turn_files(root: &Path, session_id: &str, from: u32, to: u32) {
    for entry in fs::read_dir(session_dir(root, session_id).join("turns")).into_iter().flatten().flatten() {
        let turn = entry.file_name().to_str().and_then(|n| n.strip_prefix("turn-")?.split('.').next()?.parse::<u32>().ok());
        if turn.is_some_and(|t| (from..=to).contains(&t)) { let _ = fs::remove_file(entry.path()); }
    }
}

/// [`cut`] without a next turn: the conversation goes on in another session.
pub(crate) fn cut_session(root: &Path, session_id: &str, from: u32) -> Result<()> {
    let last = store::update(root, session_id, None, |s| { cut(s, from)?; Ok(s.meta.turn_count) })?;
    if let Some(last) = last { remove_turn_files(root, session_id, from, last); }
    Ok(())
}
