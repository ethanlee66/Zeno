//! What follows a finished task session, the same for the periodic harvest and for one session.
use crate::{events::{array, log_error}, util::{redact, s}};
use serde_json::Value;
use std::path::Path;

/// Harvests finished task sessions, then starts what waits for a free slot.
pub(crate) fn harvest_and_enqueue(root: &Path, dry: bool) -> Option<Value> {
    let out = harvest_and_enqueue_inner(root, dry);
    if !dry { crate::dispatch::pump(root); }
    out
}

fn harvest_and_enqueue_inner(root: &Path, dry: bool) -> Option<Value> {
    let h = match super::harvest_finished_sessions(root, dry) {
        Ok(h) => h,
        Err(e) => { log_error(root, &format!("Session harvest failed: {}", redact(&e, 160))); return None; }
    };
    if !dry { after_harvest(root, array(&h["harvested"])); }
    Some(h)
}

/// One session's harvest with every post-harvest hook, the same path as the periodic harvest: probe its runner,
/// persist the result when the session finished, run [`after_harvest`]. The caller reports it and starts what waits for a slot. Returns the harvest row, or `None` (still running, unreachable, not a harvest target, or another process
/// harvested it first: `persist_harvest` is idempotent under the card lock, whoever writes `harvested_at` first runs
/// the hooks). `snap`: a snapshot the caller already polled.
pub fn harvest_one_with_hooks(root: &Path, domain: &str, id: &str, snap: Option<crate::records::runner::SessionSnapshot>) -> Option<Value> {
    let p = super::read_proposal(root, domain, id).ok().flatten()?;
    let snap = match snap { Some(s) => s, None => super::probe_session(root, &p)? };
    let row = super::harvest_probed(root, &p, &snap, false)?;
    after_harvest(root, std::slice::from_ref(&row));
    Some(row)
}

/// Post-harvest hooks for harvest rows (`harvest_probed`): a plan that is ready gets its git check.
pub(crate) fn after_harvest(root: &Path, rows: &[Value]) {
    for row in rows.iter().filter(|r| r["design_ready"] == true) {
        crate::verify::design::on_design_ready(root, &s(&row["domain"]), &s(&row["proposal_id"]));
    }
}
