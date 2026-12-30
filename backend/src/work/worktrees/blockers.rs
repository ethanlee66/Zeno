//! What the inventory reports about reclaiming (design §10.1): why a worktree or a session directory may not be removed,
//! which directories no repository registers and which stale records could be pruned. Only judges, never deletes;
//! [`crate::work::reclaim`] does that and checks the same conditions again.
use super::{Dirty, Entry, LiveFn, Receipt, Worktree, canonical, repo_name};
use crate::{
    base::util::{self, real_dir},
    data::{
        card_store, git_tools::parse_ts, projects,
        records::{card::{ActionProposal, KIND_TASK_SESSION, SessionExecutionReceipt, valid_proposal_id}, runner},
    },
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

/// Session directories become reclaimable this long after the last harvest / archive.
const MIN_AGE_DAYS: i64 = 3;
const STRAYS_MAX: usize = 200;
const LIVE_TTL: Duration = Duration::from_secs(60);

/// Blockers the owner may override per item with an explicit confirmation.
pub const SOFT: &[&str] = &["guessed_match", "unlinked"];

type LiveCache = HashMap<String, (Instant, Option<bool>)>;
static LIVE_CACHE: Mutex<Option<LiveCache>> = Mutex::new(None);

// ---- live-session probes ----

/// Fresh probe through the session's runner (fail-closed parse; `None` when the runner cannot answer).
pub fn default_live(root: &Path, runner_id: Option<&str>, session_id: &str) -> Option<bool> {
    // A session that cannot be read counts as running. `None` would not do: for a harvested card it means "finished".
    let Ok(managed) = crate::data::session_store::runner::meta(root, session_id) else { return Some(true) };
    if let Some(meta) = &managed
        && meta.is_chat()
        && let Some(chat_sid) = meta.resolved_chat_session_id()
        && crate::data::chat_runs::session_running(chat_sid)
    {
        return Some(true);
    }
    if let Some(chat_sid) = session_id.strip_prefix("chat-").filter(|s| !s.trim().is_empty())
        && crate::data::chat_runs::session_running(chat_sid)
    {
        return Some(true);
    }
    match crate::engines::runners::probe_idle(root, runner_id, session_id) {
        Ok(idle) => Some(!idle),
        Err(_) => managed.is_some().then_some(true),
    }
}

/// [`default_live`] with a one-minute cache: used only by the inventory; executions always probe fresh.
pub fn cached_live(root: &Path, runner_id: Option<&str>, session_id: &str) -> Option<bool> {
    let key = format!("{}:{session_id}", runner_id.unwrap_or(""));
    let now = Instant::now();
    if let Some(hit) = LIVE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(&key)
        && now.duration_since(hit.0) < LIVE_TTL
    {
        return hit.1;
    }
    let v = default_live(root, runner_id, session_id);
    LIVE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(key, (now, v));
    v
}

/// The card behind a worktree or session directory, for the live-session check.
pub(crate) struct SessionRef<'a> { pub runner_id: Option<&'a str>, pub session_id: &'a str, pub harvested: bool, pub pending_nonce: bool }
impl<'a> SessionRef<'a> {
    pub(crate) fn of(r: &'a Receipt) -> Self {
        let rid = (!r.runner_id.is_empty()).then_some(r.runner_id.as_str());
        SessionRef { runner_id: rid, session_id: &r.session_id, harvested: r.harvested, pending_nonce: r.pending_nonce }
    }
    pub(crate) fn of_receipt(r: &'a SessionExecutionReceipt) -> Self {
        let rid = (!r.runner_id.trim().is_empty()).then_some(r.runner_id.trim());
        SessionRef { runner_id: rid, session_id: r.session_id.trim(), harvested: r.harvested_at.is_some(), pending_nonce: r.pending_nonce.is_some() }
    }
}

/// `live_session` (running or awaiting a follow-up reply) or `session_unknown` (runner cannot tell and Zeno never
/// harvested the session).
pub(crate) fn session_blockers(root: &Path, s: &SessionRef, live: LiveFn) -> Vec<&'static str> {
    if s.pending_nonce { return vec!["live_session"]; }
    let probed = runner::valid_session_id(s.session_id).then(|| live(root, s.runner_id, s.session_id)).flatten();
    match probed {
        Some(true) => vec!["live_session"],
        Some(false) => vec![],
        // Runner cannot answer (session deleted, CLI missing…): a session Zeno already harvested has finished.
        None if s.harvested => vec![],
        None => vec!["session_unknown"],
    }
}

// ---- worktree conditions ----

pub(crate) struct WtFacts<'a> {
    pub prunable: bool, pub locked: bool, pub under_managed_root: bool, pub head_known: bool,
    pub merged: Option<bool>, pub dirty: Option<&'a Dirty>, pub match_kind: Option<&'static str>,
}

/// §10.1 checks that need no runner call, in a stable order (soft blockers last).
pub(crate) fn wt_blockers(f: &WtFacts) -> Vec<&'static str> {
    if f.prunable { return vec!["prunable"]; }
    let mut b = vec![];
    if !f.under_managed_root { b.push("outside_worktree_root"); }
    if f.locked { b.push("locked"); }
    if !f.head_known { b.push("unknown_head"); }
    match f.merged { None => b.push("unknown_merge"), Some(false) => b.push("not_merged"), Some(true) => {} }
    match f.dirty { None => b.push("unknown_status"), Some(d) if d.modified + d.untracked > 0 => b.push("dirty"), Some(_) => {} }
    match f.match_kind { None => b.push("unlinked"), Some("dir_prefix") => b.push("guessed_match"), Some(_) => {} }
    b
}

pub(crate) fn worktree_static_blockers(w: &Worktree, under_managed_root: bool) -> Vec<&'static str> {
    wt_blockers(&WtFacts {
        prunable: w.prunable, locked: w.locked, under_managed_root, head_known: w.head.is_some(),
        merged: w.merged, dirty: w.dirty.as_ref(), match_kind: w.match_kind,
    })
}

// ---- inventory additions ----

#[derive(Clone, Debug, Serialize)]
pub struct SessionDir {
    pub domain: String,
    pub proposal_id: String,
    pub todo_id: Option<String>,
    pub title: String,
    pub path: String,
    pub size_bytes: Option<u64>,
    pub harvested_at: Option<String>,
    pub archived_at: Option<String>,
    pub reclaimable: bool,
    pub reclaim_blockers: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Stray { pub path: String, pub repo: String, pub size_bytes: Option<u64> }

#[derive(Clone, Debug, Serialize)]
pub struct PrunableRepo { pub repo_path: String, pub repo: String, pub paths: Vec<String> }

/// The card's own directory, canonical, or why it must not be touched: `missing`, `symlink`, `outside_workspace`
/// (does not resolve to `<workspace root>/<domain>/<id>`) or `not_session_workspace` (the receipt points elsewhere,
/// e.g. an owner directory used as a session directory).
pub(crate) fn session_path(root: &Path, domain: &str, id: &str, recorded: &str) -> std::result::Result<PathBuf, &'static str> {
    if !valid_proposal_id(id) || !util::valid_store_id(domain) { return Err("invalid_item"); }
    let expected = projects::session_workspace_dir(root, domain, id);
    let meta = fs::symlink_metadata(&expected).map_err(|_| "missing")?;
    if meta.file_type().is_symlink() { return Err("symlink"); }
    if !meta.is_dir() { return Err("missing"); }
    let canon = util::canonicalize(&expected).map_err(|_| "missing")?;
    let base = util::canonicalize(projects::workspace_root(root)).map_err(|_| "missing")?;
    if canon != base.join(domain).join(id) { return Err("outside_workspace"); }
    if util::canonicalize(util::expand_home(recorded.trim())).ok().as_ref() != Some(&canon) { return Err("not_session_workspace"); }
    Ok(canon)
}

/// The card's own title, else the one recorded on the receipt.
pub(crate) fn card_title(p: &ActionProposal, r: &SessionExecutionReceipt) -> String {
    Some(p.payload.title.trim()).filter(|t| !t.is_empty()).unwrap_or(r.title.trim()).to_string()
}

/// Harvest / archive conditions of a session-directory card (§10.1), without the runner probe.
pub(crate) fn dir_static_blockers(r: &SessionExecutionReceipt, now: DateTime<Utc>) -> Vec<&'static str> {
    let mut b = vec![];
    if r.harvested_at.is_none() { b.push("not_harvested"); }
    if r.delivery.is_none() { b.push("not_archived"); }
    let last = [parse_ts(r.harvested_at.as_deref()), parse_ts(r.delivery.as_ref().map(|d| d.archived_at.as_str()))].into_iter().flatten().max();
    if !b.is_empty() { return b; }
    if last.is_none_or(|t| now - t < chrono::Duration::days(MIN_AGE_DAYS)) { b.push("too_recent"); }
    b
}

/// Session directories of executed cards in `domains` that still exist where Zeno created them.
pub(crate) fn session_dirs(root: &Path, domains: &[String], live: LiveFn) -> Vec<SessionDir> {
    let now = Utc::now();
    let mut out = vec![];
    let mut threads = vec![];
    for d in domains {
        for p in card_store::read_domain_proposals(root, d) {
            if p.kind != KIND_TASK_SESSION || p.status != "executed" { continue; }
            let Some(r) = p.receipt.as_ref().filter(|r| r.workspace_reclaimed_at.is_none()) else { continue };
            let Some(recorded) = r.session_dir.as_deref().filter(|s| !s.trim().is_empty()) else { continue };
            let (path, blockers) = match session_path(root, d, &p.id, recorded) {
                Ok(c) => (c, dir_static_blockers(r, now)),
                Err("missing" | "not_session_workspace" | "invalid_item") => continue,
                Err(code) => (projects::session_workspace_dir(root, d, &p.id), vec![code]),
            };
            if blockers.is_empty() { threads.push((out.len(), r.clone())); }
            out.push(SessionDir {
                domain: d.clone(), proposal_id: p.id.clone(), todo_id: p.todo_id.clone(), title: card_title(&p, r),
                path: path.to_string_lossy().into_owned(), size_bytes: None,
                harvested_at: r.harvested_at.clone(), archived_at: r.delivery.as_ref().map(|d| d.archived_at.clone()).filter(|a| !a.is_empty()),
                reclaimable: false, reclaim_blockers: blockers,
            });
        }
    }
    // Live probes in parallel (each bounded by the runner call's own timeout).
    let found: Vec<(usize, Vec<&'static str>)> = std::thread::scope(|s| {
        let handles: Vec<_> = threads.iter().map(|(i, r)| {
            s.spawn(move || (*i, session_blockers(root, &SessionRef::of_receipt(r), live)))
        }).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for (i, b) in found { out[i].reclaim_blockers.extend(b); }
    for d in out.iter_mut() { d.reclaimable = d.reclaim_blockers.is_empty(); }
    out.sort_by(|a, b| a.domain.cmp(&b.domain).then_with(|| b.harvested_at.cmp(&a.harvested_at)));
    out
}

/// `<dir>/.git` is a gitdir pointer whose target still exists (registered in some repository Zeno does not know).
fn linked_elsewhere(dir: &Path) -> bool {
    let Ok(text) = fs::read_to_string(dir.join(".git")) else { return false };
    text.lines().next().and_then(|l| l.strip_prefix("gitdir:")).is_some_and(|g| {
        let g = Path::new(g.trim());
        let g = if g.is_absolute() { g.to_path_buf() } else { dir.join(g) };
        g.is_dir()
    })
}

/// Directories `<managed worktree root>/<repo>/<dir>` that no known repository registers (read-only; never deleted).
pub(crate) fn strays(wt_roots: &[PathBuf], registered: &BTreeSet<PathBuf>) -> Vec<Stray> {
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    for wt_root in wt_roots {
        let Ok(repos) = fs::read_dir(wt_root) else { continue };
        for repo in repos.flatten() {
            let rp = repo.path();
            if !real_dir(&rp) { continue; }
            let Ok(children) = fs::read_dir(&rp) else { continue };
            for c in children.flatten() {
                let cp = c.path();
                if !real_dir(&cp) { continue; }
                let canon = canonical(&cp);
                if !seen.insert(canon.clone()) || registered.contains(&canon) || linked_elsewhere(&cp) { continue; }
                out.push(Stray { path: canon.to_string_lossy().into_owned(), repo: repo_name(&rp), size_bytes: None });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.truncate(STRAYS_MAX);
    out
}

/// Indexes of the stale records `git worktree prune` would drop (locked ones are kept by git).
pub(crate) fn prunable_idx(entries: &[Entry]) -> Vec<usize> { (0..entries.len()).filter(|&k| entries[k].prunable && !entries[k].locked).collect() }

/// Stale records `git worktree prune` would drop. In a single-domain scope every such record must be linked to that
/// domain, so pruning never touches another domain's records.
pub(crate) fn prunable_repo(repo: &Path, entries: &[Entry], paths: &[PathBuf], link: &[Option<(usize, &'static str)>], all_scope: bool) -> Option<PrunableRepo> {
    let idx = prunable_idx(entries);
    if idx.is_empty() || (!all_scope && idx.iter().any(|&k| link[k].is_none())) { return None; }
    Some(PrunableRepo {
        repo_path: repo.to_string_lossy().into_owned(), repo: repo_name(repo),
        paths: idx.iter().map(|&k| paths[k].to_string_lossy().into_owned()).collect(),
    })
}
