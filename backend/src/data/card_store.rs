//! The record files of task sessions (`state/proposals/<domain>/<id>.json`): paths, locks, reading and writing. Parsed
//! files of a domain are read again only when one changes.
use crate::{
    base::{perf_cache::{FileStamp, load_json_dir_cached}, util::{self, Lock, Result, s}},
    data::{records::card::{ActionProposal, valid_proposal_id}, session_store::{self as db, dispatch as rows}},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

const MAX_PROPOSALS_PER_DOMAIN: usize = 80;

static PROPOSALS_CACHE: LazyLock<Mutex<HashMap<PathBuf, (FileStamp, ActionProposal)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn load_domain_proposals_cached(dir: &Path) -> Vec<ActionProposal> {
    load_json_dir_cached::<ActionProposal, ActionProposal>(dir, &PROPOSALS_CACHE, |mut p| {
        p.payload.normalize();
        Some(p)
    })
}

pub(crate) fn domain_dir(root: &Path, domain: &str) -> PathBuf { root.join("state/proposals").join(domain) }

pub(crate) fn proposal_path(root: &Path, domain: &str, id: &str) -> PathBuf { domain_dir(root, domain).join(format!("{id}.json")) }

pub(crate) fn proposal_lock(root: &Path, domain: &str, id: &str) -> Result<Lock> { Lock::acquire(root, &format!("proposal-{domain}-{id}.lock")) }

pub(crate) fn read_domain_proposals(root: &Path, domain: &str) -> Vec<ActionProposal> { load_domain_proposals_cached(&domain_dir(root, domain)) }

/// The order of sessions by their last change. A session often ends in the same second as the one that takes over begins:
/// then the newer one is the later.
pub(crate) fn by_time(a: &ActionProposal, b: &ActionProposal) -> std::cmp::Ordering { (&a.updated_at, &a.created_at).cmp(&(&b.updated_at, &b.created_at)) }

pub fn read_proposal(root: &Path, domain: &str, id: &str) -> Result<Option<ActionProposal>> {
    if !valid_proposal_id(id) { return Ok(None); }
    Ok(util::read_typed::<ActionProposal>(&proposal_path(root, domain, id))?.map(|mut p| { p.payload.normalize(); p }))
}

pub(crate) fn save_proposal(root: &Path, doc: &ActionProposal) -> Result<()> {
    util::write_typed(&proposal_path(root, &doc.domain, &doc.id), doc)?;
    prune_domain_proposals(root, &doc.domain);
    Ok(())
}

/// Locked read-modify-write of one proposal (`f` returns whether to save).
pub(crate) fn update_proposal(root: &Path, domain: &str, id: &str, f: impl FnOnce(&mut ActionProposal) -> bool) -> Option<ActionProposal> {
    with_locked_proposal(root, domain, id, false, f)
}

pub(crate) fn with_locked_proposal(root: &Path, domain: &str, id: &str, non_blocking: bool, f: impl FnOnce(&mut ActionProposal) -> bool) -> Option<ActionProposal> {
    let name = format!("proposal-{domain}-{id}.lock");
    let _lock = if non_blocking { Lock::try_acquire(root, &name)? } else { Lock::acquire(root, &name).ok()? };
    let mut fresh = read_proposal(root, domain, id).ok()??;
    if f(&mut fresh) { let _ = save_proposal(root, &fresh); }
    Some(fresh)
}

fn prune_domain_proposals(root: &Path, domain: &str) {
    let paths: Vec<PathBuf> = fs::read_dir(domain_dir(root, domain)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json") && p.is_file()).collect();
    if paths.len() <= MAX_PROPOSALS_PER_DOMAIN { return; }
    // Sessions listed under a chat topic stay readable for as long as the topic lists them, and take no place here.
    let Ok(listed) = listed_targets(root, domain) else { return };
    let mut entries: Vec<(bool, String, PathBuf)> = paths.into_iter().map(|p| (util::read_json(&p), p))
        .filter(|(d, _)| !listed.contains(&s(&d["id"])) && !listed.contains(&s(&d["todo_id"])))
        .map(|(d, p)| (d["status"] == "pending_approval" || d["status"] == "executing", s(&d["updated_at"]), p)).collect();
    if entries.len() <= MAX_PROPOSALS_PER_DOMAIN { return; }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, _, path) in entries.iter().take(entries.len() - MAX_PROPOSALS_PER_DOMAIN) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("design.md"));
    }
}

/// Ids (to-do or session) of `domain` that some topic lists: their sessions are exempt from the per-workspace cap.
fn listed_targets(root: &Path, domain: &str) -> Result<HashSet<String>> {
    Ok(db::read(root, rows::children_on)?.into_iter().filter(|c| c.hidden_at.is_none() && c.target.domain == domain)
        .filter_map(|c| c.target.todo_id.or(c.target.proposal_id)).collect())
}

/// `state/proposals/<domain>/<id>.summary.md`: the session's last assistant message (redacted), refreshed on
/// every harvest (not `*.json`, so listings never load it).
fn session_summary_path(root: &Path, domain: &str, id: &str) -> PathBuf { domain_dir(root, domain).join(format!("{id}.summary.md")) }
pub(crate) fn write_session_summary(root: &Path, domain: &str, id: &str, text: Option<&str>) {
    let body = text.map(|t| util::redact_secrets(t).trim().to_string()).unwrap_or_default();
    let _ = util::atomic_write(&session_summary_path(root, domain, id), body.as_bytes());
}
/// Full final message of the card's session (falls back to the short `result_summary` for cards harvested before
/// the summary file existed).
pub fn read_session_summary(root: &Path, doc: &ActionProposal) -> Option<String> {
    let full = valid_proposal_id(&doc.id).then(|| util::read_text(&session_summary_path(root, &doc.domain, &doc.id)).ok()).flatten();
    full.filter(|t| !t.trim().is_empty())
        .or_else(|| doc.receipt.as_ref().and_then(|r| r.result_summary.clone()).filter(|t| !t.trim().is_empty()))
}

/// `state/proposals/<domain>/<id>.design.md` (not `*.json`, so listings never load it).
pub(crate) fn design_plan_path(root: &Path, domain: &str, id: &str) -> PathBuf { domain_dir(root, domain).join(format!("{id}.design.md")) }
pub fn read_design_plan(root: &Path, domain: &str, id: &str) -> Option<String> {
    valid_proposal_id(id).then(|| util::read_text(&design_plan_path(root, domain, id)).ok()).flatten().filter(|t| !t.trim().is_empty())
}
