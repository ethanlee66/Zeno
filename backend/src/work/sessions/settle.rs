//! What follows a finished turn, however its end was noticed (its worker, a page that watches it, the periodic harvest):
//! the result is stored, then the session's queue goes on, then zeno-server is woken to report it and to start what waits.
use super::{Scope, queue};
use crate::{
    base::{background, events::{array, log_error}, http::Http, util::{Result, redact, s}},
    data::{
        card_store::{read_domain_proposals, read_proposal, read_session_summary},
        records::{card::ActionProposal, runner::{ManagedSessionMeta, SessionSnapshot}}, todos::Todos,
    },
    engines::runners,
    work::proposals::{self, SESSION_LIVE_WINDOW_DAYS, harvest_target, design::runner_opt, is_recent, probe_session, resolve_session_stream_target},
};
use serde_json::{Value, json};
use std::path::Path;

/// Stores the result of a session whose turn has ended ([`proposals::harvest_probed`]); its queue then goes on (or is
/// paused, when the turn failed or was stopped).
fn harvest(root: &Path, p: &ActionProposal, snap: &SessionSnapshot, dry: bool) -> Option<Value> {
    let done = proposals::harvest_probed(root, p, snap, dry)?;
    if let Some(card) = &done.card { queue::on_turn_settled(root, &Scope::of(card), &s(&done.row["session_status"])); }
    Some(done.row)
}

/// The end of a turn Zeno ran itself: settled at once, without waiting for a page that watches it.
pub fn on_managed_turn_finished(root: &Path, meta: &ManagedSessionMeta) {
    let Some(dom) = meta.own_domain() else { return };
    let harvested = meta.own_proposal().is_some_and(|pid| runners::managed_cli::poll_status(root, &meta.session_id, 200)
        .is_ok_and(|snap| harvest_stream_completion(root, dom, pid, &snap)));
    if harvested { return; }
    if let Some(scope) = Scope::of_meta(meta) { queue::on_turn_settled(root, &scope, meta.state.as_str()); }
}

/// Harvests finished task sessions, with every post-harvest hook.
pub(crate) fn harvest_all(root: &Path, dry: bool) -> Option<Value> {
    let h = match harvest_finished_sessions(root, dry) {
        Ok(h) => h,
        Err(e) => { log_error(root, &format!("Session harvest failed: {}", redact(&e, 160))); return None; }
    };
    if !dry { after_harvest(root, array(&h["harvested"])); }
    Some(h)
}

/// One session's harvest with every post-harvest hook, the same path as the periodic harvest: probe its runner,
/// persist the result when the session finished, run [`after_harvest`]. The caller reports it and starts what waits for a
/// slot. Returns the harvest row, or `None` (still running, unreachable, not a harvest target, or another process
/// harvested it first: `persist_harvest` is idempotent under the card lock, whoever writes `harvested_at` first runs
/// the hooks). `snap`: a snapshot the caller already polled.
pub fn harvest_one_with_hooks(root: &Path, domain: &str, id: &str, snap: Option<SessionSnapshot>) -> Option<Value> {
    let p = read_proposal(root, domain, id).ok().flatten()?;
    let snap = match snap { Some(s) => s, None => probe_session(root, &p)? };
    let row = harvest(root, &p, &snap, false)?;
    after_harvest(root, std::slice::from_ref(&row));
    Some(row)
}

/// Post-harvest hooks for harvest rows (`harvest_probed`): a plan that is ready gets its git check.
pub(crate) fn after_harvest(root: &Path, rows: &[Value]) {
    for row in rows.iter().filter(|r| r["design_ready"] == true) {
        proposals::design::on_design_ready(root, &s(&row["domain"]), &s(&row["proposal_id"]));
    }
}

/// Polls recently executed, unharvested task sessions across all domains and persists completion metadata.
pub fn harvest_finished_sessions(root: &Path, dry: bool) -> Result<Value> {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(SESSION_LIVE_WINDOW_DAYS);
    let mut targets = vec![];
    for d in &Todos::new(root).registry()?.domains {
        for p in read_domain_proposals(root, &d.id) {
            if harvest_target(&p).is_some_and(|r| is_recent(&r.executed_at, &p.updated_at, cutoff)) { targets.push(p); }
        }
    }
    if targets.is_empty() { return Ok(json!({"ok": true, "checked": 0, "harvested": []})); }

    let probed: Vec<(usize, SessionSnapshot)> = std::thread::scope(|scope| {
        let handles: Vec<_> = targets.iter().enumerate()
            .map(|(idx, p)| scope.spawn(move || probe_session(root, p).map(|d| (idx, d))))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    let mut harvested = vec![];
    for (idx, snap) in probed {
        if let Some(row) = harvest(root, &targets[idx], &snap, dry) { harvested.push(row); }
    }
    Ok(json!({"ok": true, "checked": targets.len(), "harvested": harvested}))
}

fn run_post_harvest_hooks(root: &Path, doc: &mut ActionProposal, row: &Value) {
    after_harvest(root, std::slice::from_ref(row));
    if let Ok(Some(fresh)) = read_proposal(root, &doc.domain, &doc.id) {
        *doc = fresh;
    }
    background::wake(root);
}

/// Immediately harvests an executed task-session proposal when an SSE stream (`stream_session_events`) observes a
/// terminal/idle snapshot, settling `receipt.harvested_at`, `todos/<domain>.md` conclusion notes, `summary.md`, and
/// delivery manifests before the client receives `done`.
pub fn harvest_stream_completion(root: &Path, domain: &str, id: &str, snap: &SessionSnapshot) -> bool {
    let Ok(Some(mut doc)) = read_proposal(root, domain, id) else { return false };
    if harvest_target(&doc).is_none() { return false; }
    if let Some(row) = harvest(root, &doc, snap, false) {
        run_post_harvest_hooks(root, &mut doc, &row);
        return true;
    }
    false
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
        proposals::mark_editable(root, &target.domain, &target.id, &mut snap.messages);
        let events = crate::data::session_store::runner::last_events(root, &target.session_id, after_seq, cap)?;
        let mut proposal = target.proposal;
        if !runners::is_active(&snap) && harvest_target(&proposal).is_some()
            && let Some(row) = harvest(root, &proposal, &snap, false)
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
                && let Some(row) = harvest(root, &proposal, &snap, false)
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
