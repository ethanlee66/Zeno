//! M5 reclaim (docs/design/task-sessions.md §10): owner-confirmed removal of merged task-session worktrees and archived
//! task-session directories, plus `git worktree prune` for stale records. Nothing here runs on a timer.
//!
//! Every execution re-validates the item (HEAD unchanged, merged recomputed, clean, unlocked, registered, under a
//! managed worktree root, not the main worktree, no live session) and then only uses non-forcing git commands: an archive ref is
//! written first, `git worktree remove` runs without `--force`, and a failure stops the item (never `rm -rf`).
//! Session directories are removed only when their canonical path is exactly
//! `<workspace root>/<domain>/<proposal_id>`; archived deliverables in the data root are untouched.
use crate::{
    base::{http::Http, util::{self, Lock, Result, iso_now, real_dir}},
    data::{
        card_store, git_tools::{self, git_out, is_hex_oid}, projects,
        records::card::{KIND_TASK_SESSION, valid_proposal_id}, todos::Todos,
    },
    work::worktrees::{self, Entry, LiveFn, Receipt, blockers::{SOFT, SessionRef, WtFacts, card_title, default_live, dir_static_blockers, prunable_idx, session_blockers, session_path, wt_blockers}, canonical},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub const LOG_FILE: &str = "state/reclaim_log.jsonl";
const LOCK_NAME: &str = "reclaim.lock";
const IGNORED_LIST_MAX: usize = 50;
const MAX_ITEMS: usize = 100;
const WALK_MAX_ENTRIES: usize = 300_000;
const REF_SECS: f64 = 15.0;
const REMOVE_SECS: f64 = 120.0;
const PRUNE_SECS: f64 = 30.0;
const STATUS_SECS: f64 = 30.0;
const DU_SECS: f64 = 120.0;

// ---- requests ----

pub struct Ctx { pub worktree_roots: Vec<PathBuf>, pub live: LiveFn }
impl Ctx {
    fn real(root: &Path) -> Self { Ctx { worktree_roots: worktrees::default_worktree_roots(root), live: default_live } }
}

struct Scope { domain: Option<String>, domains: Vec<String>, all_domains: Vec<String> }

fn scope(root: &Path, raw: &str) -> Result<std::result::Result<Scope, Http>> {
    let all_domains: Vec<String> = Todos::new(root).registry()?.domains.iter().map(|d| d.id.clone()).collect();
    Ok(match raw.trim() {
        "" | "all" => Ok(Scope { domain: None, domains: all_domains.clone(), all_domains }),
        raw => match Todos::new(root).lookup(raw)? {
            Some(d) => Ok(Scope { domain: Some(d.clone()), domains: vec![d], all_domains }),
            None => Err(crate::base::http::error(400, format!("unknown domain: {raw}"))),
        },
    })
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Item {
    Worktree { repo_path: String, path: String, head: String, #[serde(default)] confirm_guess: bool },
    SessionDir { domain: String, proposal_id: String },
    Prune { repo_path: String },
}

#[derive(Debug)]
struct Skip { code: &'static str, detail: Option<String> }
fn skip(code: &'static str) -> Skip { Skip { code, detail: None } }
fn skip_with(code: &'static str, detail: impl Into<String>) -> Skip { Skip { code, detail: Some(crate::base::events::redact(detail.into().trim(), 300)) } }

/// One item's identity, shared by preview rows, results and log lines.
#[derive(Clone, Debug, Default, Serialize)]
struct Head {
    kind: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    repo_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    head: Option<String>,
}

impl Head {
    fn set_worktree(&mut self, p: &WtPlan) {
        self.path = p.path.to_string_lossy().into_owned();
        self.repo_path = Some(p.repo.to_string_lossy().into_owned());
        self.branch = p.branch.clone();
        if let Some((d, pid, title)) = p.linked.clone() { (self.domain, self.proposal_id, self.title) = (Some(d), Some(pid), Some(title)); }
    }
    fn set_dir(&mut self, p: &DirPlan) {
        self.path = p.path.to_string_lossy().into_owned();
        (self.domain, self.proposal_id, self.title) = (Some(p.domain.clone()), Some(p.proposal_id.clone()), Some(p.title.clone()));
    }
    fn set_repo(&mut self, repo: &Path) {
        self.path = repo.to_string_lossy().into_owned();
        self.repo_path = Some(self.path.clone());
    }
}

fn head_of(item: &Item) -> Head {
    match item {
        Item::Worktree { repo_path, path, head, .. } => Head { kind: "worktree", path: path.clone(), repo_path: Some(repo_path.clone()), head: Some(head.clone()), ..Default::default() },
        Item::SessionDir { domain, proposal_id } => Head { kind: "session_dir", domain: Some(domain.clone()), proposal_id: Some(proposal_id.clone()), ..Default::default() },
        Item::Prune { repo_path } => Head { kind: "prune", path: repo_path.clone(), repo_path: Some(repo_path.clone()), ..Default::default() },
    }
}

// ---- worktree plan ----

struct WtPlan {
    repo: PathBuf, path: PathBuf, branch: Option<String>, head: String, needs_confirm: bool,
    linked: Option<(String, String, String)>,
    /// `(domain, id)` of every session that worked there.
    users: Vec<(String, String)>,
    delete_branch: bool, archive_ref: String,
}

/// `refs/zeno/archive/<branch slug or detached-<sha8>>-<path hash8>` (only `[A-Za-z0-9_-]` in the slug).
fn archive_ref_name(branch: Option<&str>, head: &str, path: &Path) -> String {
    let base = match branch {
        Some(b) => {
            let mut slug = String::new();
            for c in b.chars() {
                let c = if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' };
                if !(c == '-' && slug.ends_with('-')) { slug.push(c); }
            }
            let slug: String = slug.trim_matches('-').chars().take(60).collect();
            if slug.is_empty() { "branch".to_string() } else { slug.trim_end_matches('-').to_string() }
        }
        None => format!("detached-{}", &head[..8]),
    };
    format!("refs/zeno/archive/{base}-{}", util::sha256(path.to_string_lossy().as_bytes(), 8))
}

/// Never delete the merge target or the usual default branches, even when a worktree has them checked out.
fn protected_branch(branch: &str, target: Option<&str>) -> bool {
    matches!(branch, "main" | "master") || target.is_some_and(|t| t == branch || t.split_once('/').is_some_and(|(_, rest)| rest == branch))
}

/// The canonical repository of an item and every receipt, when a receipt in scope points at it.
fn scoped_repo(root: &Path, sc: &Scope, repo_path: &str) -> std::result::Result<(PathBuf, Vec<Receipt>), Skip> {
    let repo = canonical(&util::expand_home(repo_path.trim()));
    let all = worktrees::receipts(root, &sc.all_domains).map_err(|e| skip_with("session_unknown", e))?;
    if !all.iter().any(|r| r.repo == repo && sc.domains.contains(&r.linked.domain)) { return Err(skip("out_of_scope")); }
    if !repo.is_dir() { return Err(skip("not_registered")); }
    Ok((repo, all))
}

fn plan_worktree(root: &Path, ctx: &Ctx, sc: &Scope, repo_path: &str, path: &str, head: &str) -> std::result::Result<WtPlan, Skip> {
    let head = head.trim();
    if !is_hex_oid(head) || repo_path.trim().is_empty() || path.trim().is_empty() { return Err(skip("invalid_item")); }
    let (repo, all) = scoped_repo(root, sc, repo_path)?;
    let listed = worktrees::list_entries(root, &repo).map_err(|e| skip_with("git_error", e))?;
    let Some(main) = listed.first().cloned() else { return Err(skip("git_error")) };
    let want = canonical(&util::expand_home(path.trim()));
    if want == canonical(&main.path) || want == repo { return Err(skip("main")); }
    let entries: Vec<Entry> = listed.into_iter().skip(1).filter(|e| !e.bare).collect();
    let paths: Vec<PathBuf> = entries.iter().map(|e| canonical(&e.path)).collect();
    let Some(k) = paths.iter().position(|p| p == &want) else { return Err(skip("not_registered")) };
    let e = &entries[k];
    let under_managed_root = ctx.worktree_roots.iter().map(|r| canonical(r)).any(|r| want.starts_with(&r) && want != r);
    if !under_managed_root { return Err(skip("outside_worktree_root")); }
    if e.prunable { return Err(skip("prunable")); }
    if !real_dir(&want) { return Err(skip("missing")); }
    if e.head.as_deref() != Some(head) || git_tools::rev_parse(root, &want, "HEAD").as_deref() != Some(head) { return Err(skip("head_changed")); }
    let mut matched = BTreeSet::new();
    let link = worktrees::link_entries(&all, &repo, &entries, &paths, &mut matched)[k];
    let receipt = link.map(|(i, _)| &all[i]);
    match receipt {
        Some(r) if !sc.domains.contains(&r.linked.domain) => return Err(skip("out_of_scope")),
        None if sc.domain.is_some() => return Err(skip("out_of_scope")),
        _ => {}
    }
    let target = worktrees::target(root, &repo);
    let merged = target.as_deref().and_then(|t| worktrees::merged_state(root, &repo, head, t));
    let dirty = worktrees::dirty(root, &want);
    let facts = WtFacts {
        prunable: false, locked: e.locked, under_managed_root, head_known: true, merged, dirty: dirty.as_ref(), match_kind: link.map(|(_, how)| how),
    };
    let blockers = wt_blockers(&facts);
    if let Some(code) = blockers.iter().find(|c| !SOFT.contains(c)) { return Err(skip(code)); }
    let users = worktrees::users(&all, link.map(|(i, _)| i), &repo, &want);
    if sc.domain.is_some() && users.iter().any(|r| !sc.domains.contains(&r.linked.domain)) { return Err(skip("out_of_scope")); }
    if let Some(code) = worktrees::user_blockers(root, &users, ctx.live).first() { return Err(skip(code)); }
    let users = users.into_iter().map(|r| (r.linked.domain.clone(), r.linked.proposal_id.clone())).collect();
    let branch = e.branch.clone();
    let delete_branch = branch.as_deref().is_some_and(|b| {
        !protected_branch(b, target.as_deref()) && main.branch.as_deref() != Some(b)
            && !entries.iter().enumerate().any(|(j, o)| j != k && o.branch.as_deref() == Some(b))
    });
    Ok(WtPlan {
        archive_ref: archive_ref_name(branch.as_deref(), head, &want),
        repo, path: want, branch, head: head.to_string(), needs_confirm: !blockers.is_empty(),
        linked: receipt.map(|r| (r.linked.domain.clone(), r.linked.proposal_id.clone(), r.linked.title.clone())),
        users, delete_branch,
    })
}

// ---- session directory / prune plans ----

struct DirPlan { domain: String, proposal_id: String, title: String, path: PathBuf }

fn plan_session_dir(root: &Path, ctx: &Ctx, sc: &Scope, domain: &str, id: &str) -> std::result::Result<DirPlan, Skip> {
    let Ok(Some(dom)) = Todos::new(root).lookup(domain) else { return Err(skip("invalid_item")) };
    if !sc.domains.contains(&dom) { return Err(skip("out_of_scope")); }
    let id = id.trim();
    if !valid_proposal_id(id) { return Err(skip("invalid_item")); }
    let Ok(Some(p)) = card_store::read_proposal(root, &dom, id) else { return Err(skip("not_found")) };
    let Some(r) = p.receipt.as_ref().filter(|_| p.kind == KIND_TASK_SESSION && p.status == "executed") else { return Err(skip("not_executed")) };
    if r.workspace_reclaimed_at.is_some() { return Err(skip("already_reclaimed")); }
    let Some(recorded) = r.session_dir.as_deref().filter(|s| !s.trim().is_empty()) else { return Err(skip("not_session_dir")) };
    let path = session_path(root, &dom, id, recorded).map_err(skip)?;
    if let Some(code) = dir_static_blockers(r, Utc::now()).first() { return Err(skip(code)); }
    if let Some(code) = session_blockers(root, &SessionRef::of_receipt(r), ctx.live).first() { return Err(skip(code)); }
    Ok(DirPlan { domain: dom, proposal_id: id.to_string(), title: card_title(&p, r), path })
}

fn plan_prune(root: &Path, sc: &Scope, repo_path: &str) -> std::result::Result<(PathBuf, Vec<String>), Skip> {
    if repo_path.trim().is_empty() { return Err(skip("invalid_item")); }
    let (repo, all) = scoped_repo(root, sc, repo_path)?;
    let entries: Vec<Entry> = worktrees::list_entries(root, &repo).map_err(|e| skip_with("git_error", e))?.into_iter().skip(1).filter(|e| !e.bare).collect();
    let paths: Vec<PathBuf> = entries.iter().map(|e| canonical(&e.path)).collect();
    let link = worktrees::link_entries(&all, &repo, &entries, &paths, &mut BTreeSet::new());
    let idx = prunable_idx(&entries);
    if idx.is_empty() { return Err(skip("nothing_to_prune")); }
    if sc.domain.is_some() && idx.iter().any(|&k| link[k].is_none_or(|(i, _)| !sc.domains.contains(&all[i].linked.domain))) {
        return Err(skip("out_of_scope"));
    }
    Ok((repo, idx.iter().map(|&k| paths[k].to_string_lossy().into_owned()).collect()))
}

// ---- sizes and ignored files ----

/// Bytes under `p` without following symlinks (bounded walk).
fn tree_bytes(p: &Path) -> u64 {
    let (mut total, mut seen, mut stack) = (0u64, 0usize, vec![p.to_path_buf()]);
    while let Some(cur) = stack.pop() {
        seen += 1;
        if seen > WALK_MAX_ENTRIES { break; }
        let Ok(m) = fs::symlink_metadata(&cur) else { continue };
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(&cur) { stack.extend(rd.flatten().map(|e| e.path())); }
        } else {
            total += m.len();
        }
    }
    total
}

/// Size estimate: the inventory's cached `du`, else a bounded synchronous `du -sk` (or timed pure-Rust walk on Windows).
fn estimate_bytes(root: &Path, path: &Path) -> Option<u64> {
    let key = path.to_string_lossy().into_owned();
    if let Some(e) = worktrees::read_sizes(root).get(&key) { return Some(e.kb * 1024); }
    if !path.is_dir() { return None; }
    #[cfg(unix)]
    {
        let out = crate::base::runtime::run(root, &crate::base::runtime::strings(&["du", "-sk", &key]), DU_SECS, None, None);
        if let Some(bytes) = out.stdout.split_whitespace().next().and_then(|k| k.parse::<u64>().ok()).map(|kb| kb * 1024) {
            return Some(bytes);
        }
    }
    crate::base::platform::dir_size_bytes(path, WALK_MAX_ENTRIES, std::time::Duration::from_secs_f64(DU_SECS))
}

#[derive(Clone, Debug, Serialize)]
struct IgnoredEntry { path: String, bytes: u64, dir: bool }

#[derive(Clone, Debug, Serialize)]
struct Ignored { count: usize, total_bytes: u64, entries: Vec<IgnoredEntry>, truncated: bool }

/// Ignored files `git worktree remove` deletes along with the worktree (`!!` entries; directories collapsed).
fn ignored_files(root: &Path, wt: &Path) -> Option<Ignored> {
    let out = git_out(root, wt, &["--no-optional-locks", "status", "--ignored", "--porcelain=v1", "-z"], STATUS_SECS);
    if out.code != 0 { return None; }
    let mut entries: Vec<IgnoredEntry> = crate::data::git_tools::parse_status_z(&out.stdout).into_iter().filter(|f| f.code == "!!").map(|f| {
        let dir = f.path.ends_with('/');
        let rel = f.path.trim_end_matches('/');
        let bytes = if rel.split('/').any(|s| s == "..") { 0 } else { tree_bytes(&wt.join(rel)) };
        IgnoredEntry { path: f.path, bytes, dir }
    }).collect();
    entries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    let (count, total_bytes) = (entries.len(), entries.iter().map(|e| e.bytes).sum());
    let truncated = entries.len() > IGNORED_LIST_MAX;
    entries.truncate(IGNORED_LIST_MAX);
    Some(Ignored { count, total_bytes, entries, truncated })
}

// ---- preview ----

#[derive(Debug, Default, Serialize)]
struct PreviewRow {
    #[serde(flatten)]
    head: Head,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped_reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    needs_confirm: bool,
    steps: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ignored: Option<Ignored>,
    bytes: Option<u64>,
}

fn parse_items(body: &Value) -> std::result::Result<Vec<std::result::Result<Item, Value>>, Http> {
    let Some(raw) = body["items"].as_array().filter(|a| !a.is_empty()) else { return Err(crate::base::http::error(400, "items must be a non-empty array")) };
    if raw.len() > MAX_ITEMS { return Err(crate::base::http::error(400, format!("at most {MAX_ITEMS} items per request"))); }
    Ok(raw.iter().map(|v| serde_json::from_value::<Item>(v.clone()).map_err(|_| v.clone())).collect())
}
fn invalid_row(v: &Value) -> Head {
    Head { kind: match v["kind"].as_str() { Some("worktree") => "worktree", Some("session_dir") => "session_dir", Some("prune") => "prune", _ => "unknown" }, ..Default::default() }
}

fn preview_item(root: &Path, ctx: &Ctx, sc: &Scope, item: &Item) -> PreviewRow {
    let mut row = PreviewRow { head: head_of(item), ..Default::default() };
    let res: std::result::Result<(), Skip> = (|| {
        match item {
            Item::Worktree { repo_path, path, head, .. } => {
                let p = plan_worktree(root, ctx, sc, repo_path, path, head)?;
                row.head.set_worktree(&p);
                row.needs_confirm = p.needs_confirm;
                row.steps.push(json!({"op": "archive_ref", "ref": p.archive_ref, "head": p.head}));
                row.steps.push(json!({"op": "worktree_remove", "path": row.head.path}));
                if let Some(b) = p.branch.as_deref() { row.steps.push(json!({"op": if p.delete_branch { "branch_delete" } else { "branch_keep" }, "branch": b})); }
                row.archive_ref = Some(p.archive_ref.clone());
                row.ignored = ignored_files(root, &p.path);
                row.bytes = estimate_bytes(root, &p.path);
            }
            Item::SessionDir { domain, proposal_id } => {
                let p = plan_session_dir(root, ctx, sc, domain, proposal_id)?;
                row.head.set_dir(&p);
                row.steps.push(json!({"op": "remove_dir", "path": row.head.path}));
                row.steps.push(json!({"op": "keep_deliverables"}));
                row.bytes = estimate_bytes(root, &p.path);
            }
            Item::Prune { repo_path } => {
                let (repo, paths) = plan_prune(root, sc, repo_path)?;
                row.head.set_repo(&repo);
                row.steps.push(json!({"op": "worktree_prune", "count": paths.len(), "paths": paths}));
                row.bytes = Some(0);
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => row.ok = true,
        Err(s) => { (row.skipped_reason, row.detail) = (Some(s.code), s.detail); row.steps.clear(); }
    }
    row
}

pub fn preview(root: &Path, body: &Value, ctx: &Ctx) -> Result<Http> {
    let sc = match scope(root, &util::s(&body["domain"]))? { Ok(s) => s, Err(h) => return Ok(h) };
    let items = match parse_items(body) { Ok(i) => i, Err(h) => return Ok(h) };
    let rows: Vec<PreviewRow> = items.iter().map(|it| match it {
        Ok(item) => preview_item(root, ctx, &sc, item),
        Err(v) => PreviewRow { head: invalid_row(v), skipped_reason: Some("invalid_item"), ..Default::default() },
    }).collect();
    Ok((200, json!({"ok": true, "items": rows})))
}

// ---- execution ----

#[derive(Debug, Default, Serialize)]
struct Outcome {
    at: String,
    #[serde(flatten)]
    head: Head,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped_reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    freed_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    restore_hint: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    branch_deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pruned: Option<usize>,
}

fn sh_quote(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }

fn mark_reclaimed(root: &Path, domain: &str, id: &str) {
    let now = iso_now();
    card_store::update_proposal(root, domain, id, |doc| match doc.receipt.as_mut() {
        Some(r) if r.workspace_reclaimed_at.is_none() => { r.workspace_reclaimed_at = Some(now); true }
        _ => false,
    });
}

/// `(repo_path, path, head)` of a worktree item.
type WtTarget<'a> = (&'a str, &'a str, &'a str);

fn exec_worktree(root: &Path, ctx: &Ctx, sc: &Scope, out: &mut Outcome, (repo_path, path, head): WtTarget, confirm: bool) -> std::result::Result<(), Skip> {
    let p = plan_worktree(root, ctx, sc, repo_path, path, head)?;
    out.head.set_worktree(&p);
    if p.needs_confirm && !confirm { return Err(skip("needs_confirm")); }
    let freed = estimate_bytes(root, &p.path).unwrap_or(0);
    // 1) Archive ref (kept forever; the commit stays reachable after the branch is deleted).
    let mut name = p.archive_ref.clone();
    let existing = |n: &str| git_tools::rev_parse(root, &p.repo, n);
    match existing(&name) {
        Some(v) if v == p.head => {}
        Some(_) => {
            name = format!("{name}-{}", &p.head[..8]);
            if existing(&name).is_some_and(|v| v != p.head) { return Err(skip("archive_ref_conflict")); }
        }
        None => {}
    }
    if existing(&name).is_none() {
        let r = git_out(root, &p.repo, &["update-ref", "-m", "zeno reclaim", &name, &p.head, ""], REF_SECS);
        if r.code != 0 { return Err(skip_with("archive_failed", r.stderr)); }
    }
    if existing(&name).as_deref() != Some(p.head.as_str()) { return Err(skip("archive_failed")); }
    out.archive_ref = Some(name.clone());
    // 2) Remove the worktree without --force: git refuses on modified / untracked files or a lock.
    let path_s = p.path.to_string_lossy().into_owned();
    let r = git_out(root, &p.repo, &["worktree", "remove", &path_s], REMOVE_SECS);
    if r.code != 0 { return Err(skip_with("remove_failed", if r.code == 124 { "timeout".to_string() } else { r.stderr })); }
    if fs::symlink_metadata(&p.path).is_ok() { return Err(skip_with("remove_failed", "directory still present")); }
    out.freed_bytes = freed;
    // 3) Branch, only when no other worktree has it checked out (re-read after the removal).
    if let Some(b) = p.branch.as_deref().filter(|_| p.delete_branch) {
        let busy = worktrees::list_entries(root, &p.repo).map(|l| l.iter().any(|e| e.branch.as_deref() == Some(b))).unwrap_or(true);
        if !busy {
            let r = git_out(root, &p.repo, &["branch", "-D", b], REF_SECS);
            out.branch_deleted = r.code == 0;
            if r.code != 0 { out.detail = Some(crate::base::events::redact(r.stderr.trim(), 200)); }
        }
    }
    let repo_q = sh_quote(&out.head.repo_path.clone().unwrap_or_default());
    out.restore_hint = Some(match p.branch.as_deref().filter(|_| out.branch_deleted) {
        Some(b) => format!("git -C {repo_q} worktree add -b {} {} {name}", sh_quote(b), sh_quote(&path_s)),
        None => format!("git -C {repo_q} worktree add {} {name}", sh_quote(&path_s)),
    });
    worktrees::forget_sizes(root, &[path_s]);
    for (d, pid) in &p.users {
        let meta = crate::data::session_store::runner::meta(root, pid);
        if pid.starts_with("chat-") || matches!(&meta, Ok(Some(m)) if m.is_chat()) {
            crate::engines::runners::managed_cli::clear_chat_session_worktree(root, pid, Some(&p.path));
        } else {
            let sidecar = projects::session_workspace_dir(root, d, pid);
            // Kept when the store could not say whether `pid` is a chat.
            if meta.is_ok() && fs::symlink_metadata(&sidecar).is_ok_and(|m| m.is_dir()) {
                let _ = fs::remove_dir_all(&sidecar);
            }
            mark_reclaimed(root, d, pid);
        }
    }
    Ok(())
}

fn exec_session_dir(root: &Path, ctx: &Ctx, sc: &Scope, out: &mut Outcome, domain: &str, id: &str) -> std::result::Result<(), Skip> {
    let p = plan_session_dir(root, ctx, sc, domain, id)?;
    out.head.set_dir(&p);
    let freed = estimate_bytes(root, &p.path).unwrap_or(0);
    // `remove_dir_all` removes symlinks inside the tree without following them.
    fs::remove_dir_all(&p.path).map_err(|e| skip_with("remove_failed", e.to_string()))?;
    out.freed_bytes = freed;
    worktrees::forget_sizes(root, std::slice::from_ref(&out.head.path));
    mark_reclaimed(root, &p.domain, &p.proposal_id);
    Ok(())
}

fn exec_prune(root: &Path, sc: &Scope, out: &mut Outcome, repo_path: &str) -> std::result::Result<(), Skip> {
    let (repo, before) = plan_prune(root, sc, repo_path)?;
    out.head.set_repo(&repo);
    let r = git_out(root, &repo, &["worktree", "prune"], PRUNE_SECS);
    if r.code != 0 { return Err(skip_with("prune_failed", r.stderr)); }
    let left = worktrees::list_entries(root, &repo).map(|l| l.iter().filter(|e| e.prunable && !e.locked).count()).unwrap_or(0);
    out.pruned = Some(before.len().saturating_sub(left));
    Ok(())
}

pub fn execute(root: &Path, body: &Value, ctx: &Ctx) -> Result<Http> {
    let sc = match scope(root, &util::s(&body["domain"]))? { Ok(s) => s, Err(h) => return Ok(h) };
    let items = match parse_items(body) { Ok(i) => i, Err(h) => return Ok(h) };
    let Some(_lock) = Lock::try_acquire(root, LOCK_NAME) else {
        return Ok(crate::base::http::error_code(409, "reclaim_busy", "another reclaim is running"));
    };
    let mut results = vec![];
    for it in &items {
        let mut out = Outcome { at: iso_now(), ..Default::default() };
        let res = match it {
            Err(v) => { out.head = invalid_row(v); Err(skip("invalid_item")) }
            Ok(item) => {
                out.head = head_of(item);
                match item {
                    Item::Worktree { repo_path, path, head, confirm_guess } => exec_worktree(root, ctx, &sc, &mut out, (repo_path, path, head), *confirm_guess),
                    Item::SessionDir { domain, proposal_id } => exec_session_dir(root, ctx, &sc, &mut out, domain, proposal_id),
                    Item::Prune { repo_path } => exec_prune(root, &sc, &mut out, repo_path),
                }
            }
        };
        match res {
            Ok(()) => out.ok = true,
            Err(s) => { out.skipped_reason = Some(s.code); out.detail = s.detail.or(out.detail.take()); }
        }
        results.push(out);
    }
    let rows: Vec<Value> = results.iter().filter_map(|o| serde_json::to_value(o).ok()).collect();
    if let Err(e) = util::append_jsonl(&root.join(LOG_FILE), &rows) { eprintln!("[reclaim] log write failed: {e}"); }
    let freed: u64 = results.iter().map(|o| o.freed_bytes).sum();
    Ok((200, json!({"ok": true, "results": rows, "freed_bytes": freed})))
}

/// Recent log entries, newest first; a single-domain scope sees only entries of that domain.
pub fn log(root: &Path, domain: &str, limit: usize) -> Result<Http> {
    let sc = match scope(root, domain)? { Ok(s) => s, Err(h) => return Ok(h) };
    let limit = limit.clamp(1, 500);
    let entries: Vec<Value> = util::jsonl(&root.join(LOG_FILE)).into_iter().rev()
        .filter(|e| sc.domain.as_deref().is_none_or(|d| e["domain"].as_str() == Some(d)))
        .take(limit).collect();
    Ok((200, json!({"ok": true, "entries": entries})))
}

/// `POST /api/reclaim/preview`
pub fn preview_api(root: &Path, body: &Value) -> Result<Http> { preview(root, body, &Ctx::real(root)) }
/// `POST /api/reclaim`
pub fn execute_api(root: &Path, body: &Value) -> Result<Http> { execute(root, body, &Ctx::real(root)) }
/// `GET /api/reclaim/log?domain=&limit=`
pub fn log_api(root: &Path, domain: &str, limit: i64) -> Result<Http> { log(root, domain, usize::try_from(limit).unwrap_or(50)) }

#[cfg(test)]
mod tests;
