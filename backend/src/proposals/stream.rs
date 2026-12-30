//! The event stream of a session, and the active session of a to-do.
use super::{
    ActionProposal, KIND_TASK_SESSION, harvest::run_post_harvest_hooks, harvest_probed, harvest_target,
    read_domain_proposals, read_proposal, read_session_summary,
    records::{non_empty_str, not_found, resolve_proposal_target, runner_opt},
};
use crate::{card_store::by_time, http::Http, runners, util::Result};
use serde_json::json;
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
    let Some(receipt) = doc.receipt.as_ref() else { return Ok(Err(crate::http::error(400, "该提案尚未创建任务会话"))); };
    let managed = runners::is_managed_cli_runner(&receipt.runner_id)
        || crate::session_store::runner::meta(root, &receipt.session_id)?.is_some();
    Ok(Ok(SessionStreamTarget {
        domain,
        id,
        session_id: receipt.session_id.clone(),
        runner_id: receipt.runner_id.clone(),
        managed,
        proposal: doc,
    }))
}

/// Returns structured execution events + live snapshot for a task session (`GET /api/proposals/session/events`).
pub fn session_events_api(root: &Path, domain: &str, id: &str, after_seq: u64, limit: usize) -> Result<Http> {
    let target = match resolve_session_stream_target(root, domain, id)? {
        Ok(t) => t,
        Err(resp) => return Ok(resp),
    };
    let cap = limit.clamp(1, 1000);
    if target.managed {
        let meta = runners::managed_cli::read_meta(root, &target.session_id)?;
        let turn_count = meta.as_ref().map_or(1, |m| m.turn_count);
        let mut snap = runners::managed_cli::poll_status(root, &target.session_id, 200)?;
        super::mark_editable(root, &target.domain, &target.id, &mut snap.messages);
        let events = crate::session_store::runner::last_events(root, &target.session_id, after_seq, cap)?;
        let mut proposal = target.proposal;
        if !runners::is_active(&snap) && harvest_target(&proposal).is_some()
            && let Some(row) = harvest_probed(root, &proposal, &snap, false)
        {
            run_post_harvest_hooks(root, &mut proposal, &row);
        }
        let summary = read_session_summary(root, &proposal);
        return Ok((200, json!({
            "ok": true,
            "session_id": target.session_id,
            "runner_id": target.runner_id,
            "supports_events": true,
            "turn_count": turn_count,
            "snapshot": snap,
            "events": events,
            "proposal": proposal,
            "summary": summary,
        })));
    }
    match runners::poll_status(root, runner_opt(&target.runner_id), &target.session_id, 200, 15.0) {
        Ok(snap) => {
            let mut proposal = target.proposal;
            if !runners::is_active(&snap) && harvest_target(&proposal).is_some()
                && let Some(row) = harvest_probed(root, &proposal, &snap, false)
            {
                run_post_harvest_hooks(root, &mut proposal, &row);
            }
            let summary = read_session_summary(root, &proposal);
            Ok((200, json!({
                "ok": true,
                "session_id": target.session_id,
                "runner_id": target.runner_id,
                "supports_events": false,
                "turn_count": (snap.messages.iter().filter(|m| m.role == "user").count()).max(1),
                "snapshot": snap,
                "events": [],
                "proposal": proposal,
                "summary": summary,
            })))
        }
        Err(e) => Ok((502, json!({"ok": false, "error": e, "proposal": target.proposal}))),
    }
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
