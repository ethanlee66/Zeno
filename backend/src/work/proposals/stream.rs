//! Which session a page watches, and the active session of a to-do.
use super::{
    ActionProposal, KIND_TASK_SESSION, read_domain_proposals, read_proposal,
    records::{non_empty_str, not_found, resolve_proposal_target, runner_opt},
};
use crate::{base::{http::Http, util::Result}, data::card_store::by_time, engines::runners};
use std::path::Path;

pub struct SessionStreamTarget {
    pub domain: String,
    pub id: String,
    pub session_id: String,
    pub runner_id: String,
    pub managed: bool,
    pub proposal: ActionProposal,
}

pub fn resolve_session_stream_target(root: &Path, domain: &str, id: &str) -> Result<std::result::Result<SessionStreamTarget, Http>> {
    let (domain, id) = match resolve_proposal_target(root, domain, id)? { Ok(t) => t, Err(resp) => return Ok(Err(resp)) };
    let Some(doc) = read_proposal(root, &domain, &id)? else { return Ok(Err(not_found())); };
    let Some(receipt) = doc.receipt.as_ref() else { return Ok(Err(crate::base::http::error(400, "该提案尚未创建任务会话"))); };
    let managed = runners::is_managed_cli_runner(&receipt.runner_id)
        || crate::data::session_store::runner::meta(root, &receipt.session_id)?.is_some();
    Ok(Ok(SessionStreamTarget {
        domain,
        id,
        session_id: receipt.session_id.clone(),
        runner_id: receipt.runner_id.clone(),
        managed,
        proposal: doc,
    }))
}

/// `(id, "executing" | "running", session id)` while a turn of `p` runs.
fn active_turn(root: &Path, p: ActionProposal) -> Option<(String, String, String)> {
    if p.kind != KIND_TASK_SESSION { return None; }
    if p.status == "executing" { return Some((p.id, "executing".into(), String::new())); }
    let r = p.receipt.as_ref().filter(|r| p.status == "executed" && r.harvested_at.is_none())?;
    (runners::probe_idle(root, runner_opt(&r.runner_id), &r.session_id).ok() == Some(false)).then(|| (p.id.clone(), "running".into(), r.session_id.clone()))
}

/// Checks whether a todo currently has a running task session (`executing` or live active session).
pub fn active_session_for_todo(root: &Path, domain: &str, todo_id: &str) -> Option<(String, String, String)> {
    let tid = non_empty_str(Some(todo_id))?;
    let mut matching: Vec<_> = read_domain_proposals(root, domain).into_iter()
        .filter(|p| p.kind == KIND_TASK_SESSION && p.todo_id.as_deref() == Some(tid)).collect();
    matching.sort_by(|a, b| by_time(b, a));
    matching.into_iter().find_map(|p| active_turn(root, p))
}

/// [`active_session_for_todo`] for one session.
pub fn active_session(root: &Path, domain: &str, id: &str) -> Option<(String, String, String)> {
    active_turn(root, read_proposal(root, domain, id).ok().flatten()?)
}
