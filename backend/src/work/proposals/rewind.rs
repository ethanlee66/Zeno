//! Editing a sent message of a task session: which messages allow it, and what the record forgets with the removed turns.
use super::{ActionProposal, CREATED_BY_TODO_ADE, read_proposal};
use crate::{
    base::util::Result,
    data::{
        next_input::{VIA_CARD, VIA_OWNER, VIA_SUGGESTED}, records::{runner::SessionMessage, scope::Scope},
        session_store::runner as store,
    },
};
use std::path::Path;

/// The session can go back: Zeno runs its turns itself, its workspace is there, and it is the one the next message
/// continues.
fn can_rewind(root: &Path, p: &ActionProposal) -> bool {
    p.status == "executed" && p.replaced_by.is_none()
        && p.receipt.as_ref().is_some_and(|r| r.workspace_reclaimed_at.is_none() && store::meta(root, &r.session_id).is_ok_and(|m| m.is_some()))
        && Scope::of(p).current_session(root).is_ok_and(|cur| cur.is_some_and(|cur| cur.id == p.id))
}

/// The owner wrote it. The first message only where a new session can take its place.
fn is_editable(p: &ActionProposal, m: &SessionMessage) -> bool {
    m.role == "user" && !m.steer && matches!(m.via.as_deref(), None | Some(VIA_CARD | VIA_OWNER | VIA_SUGGESTED))
        && m.turn.is_some_and(|t| t > 1 || t == 1 && p.todo_id.is_some() && p.created_by == CREATED_BY_TODO_ADE)
}

/// Marks the messages of a session view that the owner may change and send again.
pub fn mark_editable(root: &Path, domain: &str, id: &str, messages: &mut [SessionMessage]) {
    let Ok(Some(p)) = read_proposal(root, domain, id) else { return };
    if !can_rewind(root, &p) { return; }
    for m in messages { m.editable = is_editable(&p, m); }
}

/// Why the message of `turn` cannot be replaced (an error code); `None` when it can.
pub(crate) fn rewind_refusal(root: &Path, p: &ActionProposal, turn: u32) -> Result<Option<&'static str>> {
    if !can_rewind(root, p) { return Ok(Some("rewind_unsupported")); }
    let messages = removed_messages(root, p, turn)?;
    Ok(match messages.iter().find(|m| m.role == "user" && m.turn == Some(turn)) {
        None => Some("rewind_conflict"),
        Some(m) => (!is_editable(p, m)).then_some("rewind_unsupported"),
    })
}

fn removed_messages(root: &Path, p: &ActionProposal, from: u32) -> Result<Vec<SessionMessage>> {
    let sid = p.receipt.as_ref().map(|r| r.session_id.clone()).unwrap_or_default();
    Ok(store::messages(root, &sid, None)?.into_iter().filter(|m| m.turn.is_some_and(|t| t >= from)).collect())
}

/// Whether the turns from `from` on include the owner's go for the plan: without them there is only the plan again.
pub(super) fn takes_back_approval(root: &Path, p: &ActionProposal, from: u32) -> Result<bool> {
    Ok(removed_messages(root, p, from)?.iter().any(super::design::is_approval))
}

/// The saved result belongs to a removed turn. Links the session opened outside (`external_refs`) still exist and stay.
pub(super) fn forget_result(root: &Path, p: &mut ActionProposal) {
    crate::data::card_store::write_session_summary(root, &p.domain, &p.id, None);
    if let Some(r) = p.receipt.as_mut() { (r.result_summary, r.delivery, r.design_warning) = (None, None, None); }
}
