//! Read-only inventory of the git worktrees left behind by task sessions Zeno launched
//! (`GET /api/worktrees`). Never deletes, prunes or edits anything in a repository: it only runs
//! `worktree list`, `status`, `rev-parse`, `merge-base --is-ancestor` and `merge-tree --write-tree` — the
//! latter with its object writes redirected into a throwaway directory. Directory sizes (`du -sk`) are
//! computed off the request path by one background job and cached in `state/worktree_sizes.json`.
//! Reclaim flags (`reclaimable` / `reclaim_blockers`), session directories, strays and prunable records come
//! from [`blockers`]; `crate::work::reclaim` owns every destructive step (design §10).
use crate::{
    base::{http::Http, runtime, util::{self, Result, iso_now}},
    data::{
        card_store, git_tools::{self, git_env, git_out, is_hex_oid, parse_status_z}, merge_watch,
        records::card::KIND_TASK_SESSION, todos::Todos,
    },
    work::crews,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, atomic::{AtomicBool, Ordering}},
};

pub(crate) mod blockers;

const SIZES_FILE: &str = "state/worktree_sizes.json";
const SIZE_TTL_SECS: i64 = 6 * 3600;
const LIST_SECS: f64 = 15.0;
const STATUS_SECS: f64 = 10.0;
const MERGE_SECS: f64 = 15.0;
const DU_SECS: f64 = 120.0;

static SIZE_JOB: AtomicBool = AtomicBool::new(false);
static SIZE_CACHE_LOCK: Mutex<()> = Mutex::new(());

/// `(repo, commit, target commit)` → whether the commit is merged. Commits never change, so an answer stays right.
type MergedMap = HashMap<(PathBuf, String, String), bool>;
static MERGED_CACHE: LazyLock<Mutex<MergedMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const MAX_MERGED: usize = 4096;

/// Managed worktree roots across Zeno's built-in worktree manager and any registered external runners.
pub fn default_worktree_roots(root: &Path) -> Vec<PathBuf> { crate::engines::runners::all_worktree_roots(root) }

/// Live-session probe: `Some(true)` running, `Some(false)` idle, `None` when it could not be determined.
pub type LiveFn = fn(&Path, Option<&str>, &str) -> Option<bool>;

pub struct Options { pub worktree_roots: Vec<PathBuf>, pub refresh: bool, pub spawn_sizes: bool, pub live: LiveFn }

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Linked { pub domain: String, pub proposal_id: String, pub todo_id: Option<String>, pub title: String, pub executed_at: String }

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Dirty { pub modified: usize, pub untracked: usize }

#[derive(Clone, Debug, Serialize)]
pub struct Worktree {
    pub repo_path: String,
    pub repo: String,
    pub path: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub detached: bool,
    pub locked: bool,
    /// Registered in the repo but its directory is gone (`git worktree list` marks it prunable).
    pub prunable: bool,
    /// `branch` (receipt branch checked out here), `path` (receipt's resolved worktree path),
    /// `dir_prefix` (directory name derived from the receipt branch; a guess) or `None` when unlinked.
    #[serde(rename = "match")]
    pub match_kind: Option<&'static str>,
    pub linked: Option<Linked>,
    pub merged: Option<bool>,
    pub target: Option<String>,
    pub dirty: Option<Dirty>,
    pub size_bytes: Option<u64>,
    /// Every §10.1 condition holds: the owner can select it without an extra confirmation.
    pub reclaimable: bool,
    /// Only soft blockers (`guessed_match` / `unlinked`): reclaimable after an explicit per-item confirmation.
    pub confirmable: bool,
    pub reclaim_blockers: Vec<&'static str>,
    #[serde(skip)]
    receipt: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Missing { #[serde(flatten)] pub linked: Linked, pub repo_path: String, pub repo: String, pub branch: Option<String>, pub repo_exists: bool }

#[derive(Clone, Debug, Default, Serialize)]
pub struct Totals {
    pub count: usize, pub total_size_bytes: u64, pub merged: usize, pub dirty: usize, pub linked: usize, pub unlinked: usize,
    /// Reclaimable worktrees + session directories (no confirmation needed) and their known sizes.
    pub reclaimable: usize, pub reclaimable_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct RepoError { pub repo_path: String, pub error: String }

#[derive(Clone, Debug, Serialize)]
pub struct Inventory {
    pub scope: String,
    pub worktrees: Vec<Worktree>,
    pub missing: Vec<Missing>,
    pub errors: Vec<RepoError>,
    pub session_dirs: Vec<blockers::SessionDir>,
    /// Directories under the managed worktree roots no known repository has registered (all-domain scope only; never deleted).
    pub strays: Vec<blockers::Stray>,
    /// Repositories with stale worktree records (`git worktree prune` candidates).
    pub prunable: Vec<blockers::PrunableRepo>,
    pub totals: Totals,
    pub sizes_pending: bool,
    pub generated_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SizeEntry { pub kb: u64, pub computed_at: String, pub head: Option<String> }

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Entry { pub path: PathBuf, pub head: Option<String>, pub branch: Option<String>, pub detached: bool, pub locked: bool, pub prunable: bool, pub bare: bool }

pub(crate) struct Receipt {
    pub linked: Linked, pub repo: PathBuf, pub branch: Option<String>, pub worktree_path: Option<PathBuf>,
    pub runner_id: String, pub session_id: String, pub harvested: bool, pub pending_nonce: bool,
}

pub(crate) fn parse_porcelain(text: &str) -> Vec<Entry> {
    text.split("\n\n").filter_map(|block| {
        let mut e = Entry::default();
        for line in block.lines() {
            let (key, val) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "worktree" => e.path = PathBuf::from(val.trim()),
                "HEAD" => e.head = Some(val.trim().to_string()).filter(|h| is_hex_oid(h)),
                "branch" => e.branch = Some(val.trim().trim_start_matches("refs/heads/").to_string()).filter(|b| !b.is_empty()),
                "detached" => e.detached = true,
                "locked" => e.locked = true,
                "prunable" => e.prunable = true,
                "bare" => e.bare = true,
                _ => {}
            }
        }
        (!e.path.as_os_str().is_empty()).then_some(e)
    }).collect()
}

pub(crate) fn canonical(p: &Path) -> PathBuf { crate::base::util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) }
pub(crate) fn repo_name(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

/// Runners name a worktree directory `<slug>-<hex>`, where slug is the branch with `/` → `-`, possibly truncated.
fn dir_prefix_matches(dir_name: &str, branch: &str) -> bool {
    let slug = branch.trim().replace('/', "-");
    let Some((prefix, hex)) = dir_name.rsplit_once('-') else { return false };
    if slug.is_empty() || hex.len() < 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return false; }
    // Long slugs may be truncated; a truncated prefix must still be long enough not to be a guess on a stub.
    prefix == slug || (prefix.chars().count() >= 16 && slug.starts_with(prefix))
}

/// Worktrees the cards and Ask Zeno chats of `domains` use. Fails when the sessions cannot be read: a worktree whose user
/// is unknown would be offered for deletion as nobody's.
pub(crate) fn receipts(root: &Path, domains: &[String]) -> Result<Vec<Receipt>> {
    let mut out = vec![];
    for d in domains {
        for p in card_store::read_domain_proposals(root, d) {
            if p.kind != KIND_TASK_SESSION || p.status != "executed" { continue; }
            let Some(r) = p.receipt.as_ref() else { continue };
            if r.workspace_reclaimed_at.is_some() { continue; } // reclaimed by Zeno: neither linked nor "missing"
            let title = Some(p.payload.title.trim()).filter(|t| !t.is_empty()).unwrap_or(r.title.trim()).to_string();
            let mut emitted_wts: Vec<PathBuf> = Vec::new();
            for aw in &r.attached_worktrees {
                if aw.repo_path.trim().is_empty() || aw.worktree_path.trim().is_empty() { continue; }
                let wt_canon = canonical(&util::expand_home(aw.worktree_path.trim()));
                if emitted_wts.contains(&wt_canon) { continue; }
                emitted_wts.push(wt_canon.clone());
                out.push(Receipt {
                    linked: Linked { domain: d.clone(), proposal_id: p.id.clone(), todo_id: p.todo_id.clone(), title: title.clone(), executed_at: r.executed_at.clone() },
                    repo: canonical(&util::expand_home(aw.repo_path.trim())),
                    branch: aw.branch.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(str::to_string),
                    worktree_path: Some(wt_canon),
                    runner_id: r.runner_id.trim().to_string(),
                    session_id: r.session_id.trim().to_string(),
                    harvested: r.harvested_at.is_some(),
                    pending_nonce: r.pending_nonce.is_some(),
                });
            }
            if !r.repo_path.trim().is_empty() {
                let branch = r.branch.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
                let worktree_path = r.worktree_path.as_deref().map(str::trim).filter(|w| !w.is_empty()).map(|w| canonical(&util::expand_home(w)));
                if (branch.is_some() || worktree_path.is_some())
                    && worktree_path.as_ref().is_none_or(|wt| !emitted_wts.contains(wt))
                {
                    out.push(Receipt {
                        linked: Linked { domain: d.clone(), proposal_id: p.id.clone(), todo_id: p.todo_id.clone(), title, executed_at: r.executed_at.clone() },
                        repo: canonical(&util::expand_home(r.repo_path.trim())),
                        branch,
                        worktree_path,
                        runner_id: r.runner_id.trim().to_string(),
                        session_id: r.session_id.trim().to_string(),
                        harvested: r.harvested_at.is_some(),
                        pending_nonce: r.pending_nonce.is_some(),
                    });
                }
            }
        }
    }
    let mut domain_repo_lookup: Option<Vec<(String, Vec<PathBuf>)>> = None;
    for meta in crate::data::session_store::runner::metas(root)? {
        if !crate::data::records::runner::valid_session_id(&meta.session_id) || !meta.is_chat() || meta.proposal_id.is_some() { continue; }
        let attached = meta.all_attached_worktrees();
        if attached.is_empty() { continue; }
        let chat_sid = meta.resolved_chat_session_id().unwrap_or(&meta.session_id);
        let idle = !crate::data::chat_runs::session_running(chat_sid) && meta.state.is_terminal();
        let title = if meta.title.trim().is_empty() {
            format!("问 Zeno ({chat_sid})")
        } else {
            meta.title.clone()
        };
        let explicit_dom = meta
            .domain
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty() && *d != "all")
            .map(str::to_string);
        for aw in attached {
            let repo_canon = canonical(&util::expand_home(aw.repo_path.trim()));
            let wt_canon = canonical(&util::expand_home(aw.worktree_path.trim()));
            let branch = aw.branch.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
            let dom = explicit_dom
                .clone()
                .or_else(|| {
                    let table = domain_repo_lookup.get_or_insert_with(|| {
                        crate::data::projects::list_by_domain(root)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|(d, rs)| (d, rs.into_iter().map(|r| canonical(Path::new(&r.path))).collect()))
                            .collect()
                    });
                    table.iter().find_map(|(d, paths)| paths.contains(&repo_canon).then(|| d.clone()))
                })
                .unwrap_or_else(|| "all".into());
            if dom != "all" && !domains.contains(&dom) { continue; }
            out.push(Receipt {
                linked: Linked {
                    domain: dom,
                    proposal_id: meta.session_id.clone(),
                    todo_id: meta.todo_id.clone(),
                    title: title.clone(),
                    executed_at: meta.updated_at.clone(),
                },
                repo: repo_canon,
                branch,
                worktree_path: Some(wt_canon),
                runner_id: meta.runner_id.clone(),
                session_id: meta.session_id.clone(),
                harvested: idle,
                pending_nonce: false,
            });
        }
    }
    // Newest first, so a worktree reused by several sessions links to the latest one.
    out.sort_by(|a, b| b.linked.executed_at.cmp(&a.linked.executed_at));
    Ok(out)
}

/// Merge target for the inventory: `merge_watch`'s remote target, else a local `main` / `master` (no remote).
pub(crate) fn target(root: &Path, repo: &Path) -> Option<String> {
    merge_watch::target_branch(root, repo).or_else(|| {
        ["main", "master"].into_iter().find(|b| git_tools::rev_parse(root, repo, &format!("refs/heads/{b}")).is_some()).map(str::to_string)
    })
}

/// `Some(true)` when `sha` is in `target` (ancestor, or squash-merged: merging it changes nothing),
/// `Some(false)` when it is not, `None` when git could not tell.
pub(crate) fn merged_state(root: &Path, repo: &Path, sha: &str, target: &str) -> Option<bool> {
    match git_out(root, repo, &["--no-optional-locks", "merge-base", "--is-ancestor", sha, target], MERGE_SECS).code {
        0 => return Some(true),
        1 => {}
        _ => return None,
    }
    let common = git_out(root, repo, &["rev-parse", "--path-format=absolute", "--git-common-dir"], MERGE_SECS);
    let objects = PathBuf::from(common.stdout.trim()).join("objects");
    if common.code != 0 || !objects.is_dir() { return None; }
    // `merge-tree --write-tree` writes objects: send them to a temp object dir so the repo stays untouched.
    let scratch = tempfile::tempdir().ok()?;
    let mut env = git_env();
    env.insert("GIT_OBJECT_DIRECTORY".into(), scratch.path().to_string_lossy().into_owned());
    env.insert("GIT_ALTERNATE_OBJECT_DIRECTORIES".into(), objects.to_string_lossy().into_owned());
    let args: Vec<String> = ["git", "-C", &repo.to_string_lossy(), "merge-tree", "--write-tree", target, sha].iter().map(|s| s.to_string()).collect();
    let out = runtime::run_with_env(root, &args, MERGE_SECS, None, None, &env, &[]);
    let tree = out.stdout.lines().next().unwrap_or("").trim().to_string();
    match out.code {
        1 => return Some(false), // conflicts: the branch still carries changes the target lacks
        0 if is_hex_oid(&tree) => {}
        _ => return None,
    }
    let target_tree = git_out(root, repo, &["rev-parse", &format!("{target}^{{tree}}")], MERGE_SECS);
    if target_tree.code != 0 { return None; }
    Some(tree == target_tree.stdout.trim())
}

/// [`merged_state`] against the target's commit, remembered per pair of commits: used only by the inventory; reclaim
/// always asks git. "Could not tell" is not remembered.
fn cached_merged_state(root: &Path, repo: &Path, sha: &str, target_commit: &str) -> Option<bool> {
    let key = (repo.to_path_buf(), sha.to_string(), target_commit.to_string());
    if let Some(hit) = MERGED_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) { return Some(*hit); }
    let merged = merged_state(root, repo, sha, target_commit)?;
    let mut cache = MERGED_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= MAX_MERGED { cache.clear(); }
    cache.insert(key, merged);
    Some(merged)
}

pub(crate) fn dirty(root: &Path, path: &Path) -> Option<Dirty> {
    if !path.is_dir() { return None; }
    let out = git_out(root, path, &["--no-optional-locks", "status", "--porcelain=v1", "-z", "-uall", "--no-renames"], STATUS_SECS);
    if out.code != 0 { return None; }
    let files = parse_status_z(&out.stdout);
    let untracked = files.iter().filter(|f| f.code == "??").count();
    Some(Dirty { modified: files.len() - untracked, untracked })
}

// ---- size cache ----

pub(crate) fn read_sizes(root: &Path) -> BTreeMap<String, SizeEntry> { util::read_typed(&root.join(SIZES_FILE)).ok().flatten().unwrap_or_default() }
fn fresh(e: &SizeEntry, head: Option<&str>, now: DateTime<Utc>) -> bool {
    e.head.as_deref() == head
        && DateTime::parse_from_rfc3339(&e.computed_at).is_ok_and(|t| (now - t.with_timezone(&Utc)).num_seconds() < SIZE_TTL_SECS)
}

/// Computes directory size in KiB for each `(path, head)` and records it in the size cache; prunes entries whose directory is gone.
pub fn compute_sizes(root: &Path, items: &[(String, Option<String>)]) {
    for (path, head) in items {
        let p = Path::new(path);
        if !p.is_dir() { continue; }
        let kb = dir_size_kb(root, p);
        let Some(kb) = kb else { continue };
        let _g = SIZE_CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut cache = read_sizes(root);
        cache.insert(path.clone(), SizeEntry { kb, computed_at: iso_now(), head: head.clone() });
        let _ = util::write_typed(&root.join(SIZES_FILE), &cache);
    }
    let _g = SIZE_CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut cache = read_sizes(root);
    let before = cache.len();
    cache.retain(|p, _| Path::new(p).is_dir());
    if cache.len() != before { let _ = util::write_typed(&root.join(SIZES_FILE), &cache); }
}

fn dir_size_kb(root: &Path, path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let out = runtime::run(root, &runtime::strings(&["du", "-sk", &path.to_string_lossy()]), DU_SECS, None, None);
        // `du` exits non-zero on unreadable subdirectories but still prints a total.
        if let Some(kb) = out.stdout.split_whitespace().next().and_then(|k| k.parse::<u64>().ok()) {
            return Some(kb);
        }
    }
    #[cfg(not(unix))]
    let _ = root;
    crate::base::platform::dir_size_bytes(path, 50_000, std::time::Duration::from_secs_f64(DU_SECS))
        .map(|bytes| bytes.div_ceil(1024))
}

/// Drops cache entries for directories that were just removed (reclaim).
pub(crate) fn forget_sizes(root: &Path, paths: &[String]) {
    let _g = SIZE_CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut cache = read_sizes(root);
    let before = cache.len();
    for p in paths { cache.remove(p); }
    if cache.len() != before { let _ = util::write_typed(&root.join(SIZES_FILE), &cache); }
}

struct JobGuard;
impl Drop for JobGuard { fn drop(&mut self) { SIZE_JOB.store(false, Ordering::SeqCst); } }

/// Starts the background size job unless one is already running; returns whether a job is running now.
fn spawn_sizes(root: &Path, items: Vec<(String, Option<String>)>) -> bool {
    if items.is_empty() { return SIZE_JOB.load(Ordering::SeqCst); }
    if SIZE_JOB.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() { return true; }
    let root = root.to_path_buf();
    let spawned = std::thread::Builder::new().name("worktree-sizes".into()).spawn(move || {
        let _guard = JobGuard;
        compute_sizes(&root, &items);
    });
    if spawned.is_err() { SIZE_JOB.store(false, Ordering::SeqCst); return false; }
    true
}

// ---- inventory ----

/// `git worktree list --porcelain` for `repo` (bounded); the first entry is the main worktree.
pub(crate) fn list_entries(root: &Path, repo: &Path) -> std::result::Result<Vec<Entry>, String> {
    let out = git_out(root, repo, &["--no-optional-locks", "worktree", "list", "--porcelain"], LIST_SECS);
    if out.code != 0 {
        return Err(if out.code == 124 { "timeout".to_string() } else { crate::base::events::redact(out.stderr.trim(), 200) });
    }
    Ok(parse_porcelain(&out.stdout))
}

/// Links the (non-main) `entries` of `repo` to receipts: `(receipt index, match kind)` per entry. Receipts that
/// found a worktree are added to `matched`.
pub(crate) fn link_entries(receipts: &[Receipt], repo: &Path, entries: &[Entry], paths: &[PathBuf], matched: &mut BTreeSet<usize>) -> Vec<Option<(usize, &'static str)>> {
    let mut link: Vec<Option<(usize, &'static str)>> = vec![None; entries.len()];
    let in_repo: Vec<usize> = (0..receipts.len()).filter(|&i| receipts[i].repo == repo).collect();
    // 1) exact: receipt branch checked out, or the coding loop's resolved worktree path.
    for &i in &in_repo {
        let r = &receipts[i];
        let hit = entries.iter().enumerate().find_map(|(k, e)| {
            if r.branch.is_some() && e.branch == r.branch { Some((k, "branch")) }
            else if r.worktree_path.as_ref() == Some(&paths[k]) { Some((k, "path")) }
            else { None }
        });
        if let Some((k, how)) = hit {
            matched.insert(i);
            if link[k].is_none() { link[k] = Some((i, how)); }
        }
    }
    // 2) guess: directory name derived from the receipt branch (runner renamed the branch or detached HEAD).
    for &i in &in_repo {
        if matched.contains(&i) { continue; }
        let Some(branch) = receipts[i].branch.as_deref() else { continue };
        let hit = (0..entries.len()).find(|&k| link[k].is_none()
            && paths[k].file_name().is_some_and(|n| dir_prefix_matches(&n.to_string_lossy(), branch)));
        if let Some(k) = hit { matched.insert(i); link[k] = Some((i, "dir_prefix")); }
    }
    link
}

/// Every receipt of the worktree `path`: the linked one first, then the others that worked in the same directory.
pub(crate) fn users<'a>(receipts: &'a [Receipt], linked: Option<usize>, repo: &Path, path: &Path) -> Vec<&'a Receipt> {
    let others = receipts.iter().enumerate().filter(|(i, r)| Some(*i) != linked && r.repo == repo && r.worktree_path.as_deref() == Some(path)).map(|(_, r)| r);
    linked.map(|i| &receipts[i]).into_iter().chain(others).collect()
}
/// Why one of the sessions of a worktree still needs it.
pub(crate) fn user_blockers(root: &Path, users: &[&Receipt], live: LiveFn) -> Vec<&'static str> {
    // Between two steps of a crew's job no session runs, but the next one goes on in the same place.
    if users.iter().any(|r| crews::job_open(root, &r.linked.proposal_id)) { return vec!["live_session"]; }
    users.iter().map(|r| blockers::session_blockers(root, &blockers::SessionRef::of(r), live)).find(|b| !b.is_empty()).unwrap_or_default()
}

/// What git says about one repository.
struct RepoState { listed: std::result::Result<Vec<Entry>, String>, target: Option<String>, target_commit: Option<String> }

/// Reads every repository at the same time; `None` for one whose directory is gone.
fn read_repos<'a>(root: &Path, repos: &'a BTreeSet<PathBuf>) -> Vec<(&'a PathBuf, Option<RepoState>)> {
    let read = |repo: &Path| {
        if !repo.is_dir() { return None; }
        let listed = list_entries(root, repo);
        let target = if listed.is_ok() { target(root, repo) } else { None };
        let target_commit = target.as_deref().and_then(|t| git_tools::rev_parse(root, repo, t));
        Some(RepoState { listed, target, target_commit })
    };
    std::thread::scope(|s| {
        let handles: Vec<_> = repos.iter().map(|repo| (repo, s.spawn(|| read(repo)))).collect();
        handles.into_iter().map(|(repo, h)| (repo, h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))).collect()
    })
}

/// Inventory for one domain (`Some(id)`, already resolved) or every domain (`None`).
pub fn inventory(root: &Path, domain: Option<&str>, opts: &Options) -> Result<Inventory> {
    let reg = Todos::new(root).registry()?;
    let domains: Vec<String> = match domain {
        Some(d) => vec![d.to_string()],
        None => reg.domains.iter().map(|d| d.id.clone()).collect(),
    };
    let all_scope = domain.is_none();
    let wt_roots: Vec<PathBuf> = opts.worktree_roots.iter().map(|r| canonical(r)).collect();
    let under_managed = |p: &Path| wt_roots.iter().any(|r| p.starts_with(r) && p != r.as_path());
    let receipts = receipts(root, &domains)?;
    let repos: BTreeSet<PathBuf> = receipts.iter().map(|r| r.repo.clone()).collect();

    let mut worktrees = vec![];
    let mut errors = vec![];
    let mut prunable = vec![];
    let mut registered: BTreeSet<PathBuf> = BTreeSet::new();
    let mut matched: BTreeSet<usize> = BTreeSet::new();
    let mut missing_repo: BTreeSet<PathBuf> = BTreeSet::new();
    let mut target_commits: BTreeMap<String, String> = BTreeMap::new();
    for (repo, state) in read_repos(root, &repos) {
        let Some(RepoState { listed, target, target_commit }) = state else { missing_repo.insert(repo.clone()); continue; };
        if let Some(c) = target_commit { target_commits.insert(repo.to_string_lossy().into_owned(), c); }
        let listed = match listed {
            Ok(l) => l,
            Err(why) => {
                errors.push(RepoError { repo_path: repo.to_string_lossy().into_owned(), error: why });
                for (i, r) in receipts.iter().enumerate() { if &r.repo == repo { matched.insert(i); } } // unknown, not missing
                continue;
            }
        };
        registered.extend(listed.iter().map(|e| canonical(&e.path)));
        // The first entry is always the main worktree: never listed.
        let entries: Vec<Entry> = listed.into_iter().skip(1).filter(|e| !e.bare).collect();
        let paths: Vec<PathBuf> = entries.iter().map(|e| canonical(&e.path)).collect();
        let link = link_entries(&receipts, repo, &entries, &paths, &mut matched);
        if let Some(p) = blockers::prunable_repo(repo, &entries, &paths, &link, all_scope) { prunable.push(p); }
        for (k, e) in entries.into_iter().enumerate() {
            let path = &paths[k];
            if link[k].is_none() && !(all_scope && under_managed(path)) { continue; }
            worktrees.push(Worktree {
                repo_path: repo.to_string_lossy().into_owned(), repo: repo_name(repo),
                path: path.to_string_lossy().into_owned(),
                branch: e.branch.clone(), head: e.head.clone(),
                detached: e.detached || e.branch.is_none(), locked: e.locked, prunable: e.prunable,
                match_kind: link[k].map(|(_, how)| how),
                linked: link[k].map(|(i, _)| receipts[i].linked.clone()),
                merged: None, target: target.clone(), dirty: None, size_bytes: None,
                reclaimable: false, confirmable: false, reclaim_blockers: vec![], receipt: link[k].map(|(i, _)| i),
            });
        }
    }

    // git checks per worktree in parallel (each call is bounded by its own timeout); the live-session probe only
    // runs for worktrees that pass every other check.
    std::thread::scope(|s| {
        for w in worktrees.iter_mut() {
            let (receipts, wt_roots, target_commits) = (&receipts, &wt_roots, &target_commits);
            s.spawn(move || {
                let (repo, path) = (PathBuf::from(&w.repo_path), PathBuf::from(&w.path));
                w.merged = match (w.head.as_deref(), target_commits.get(&w.repo_path)) {
                    (Some(h), Some(t)) => cached_merged_state(root, &repo, h, t),
                    _ => None,
                };
                w.dirty = dirty(root, &path);
                let in_root = wt_roots.iter().any(|r| path.starts_with(r) && path != r.as_path());
                let mut b = blockers::worktree_static_blockers(w, in_root);
                if b.iter().all(|c| blockers::SOFT.contains(c)) {
                    b.extend(user_blockers(root, &users(receipts, w.receipt, &repo, &path), opts.live));
                }
                w.reclaimable = b.is_empty();
                w.confirmable = !b.is_empty() && b.iter().all(|c| blockers::SOFT.contains(c));
                w.reclaim_blockers = b;
            });
        }
    });
    let mut session_dirs = blockers::session_dirs(root, &domains, opts.live);
    let mut strays = if all_scope { blockers::strays(&wt_roots, &registered) } else { vec![] };

    let now = Utc::now();
    let cache = read_sizes(root);
    let mut stale = vec![];
    let mut want = |path: &str, head: Option<&String>| -> Option<u64> {
        let hit = cache.get(path);
        if (opts.refresh || !hit.is_some_and(|e| fresh(e, head.map(String::as_str), now))) && Path::new(path).is_dir() {
            stale.push((path.to_string(), head.cloned()));
        }
        hit.map(|e| e.kb * 1024)
    };
    for w in worktrees.iter_mut() { w.size_bytes = want(&w.path, w.head.as_ref()); }
    for d in session_dirs.iter_mut() { d.size_bytes = want(&d.path, None); }
    for st in strays.iter_mut() { st.size_bytes = want(&st.path, None); }
    let sizes_pending = if opts.spawn_sizes { spawn_sizes(root, stale) } else { false };
    worktrees.sort_by(|a, b| b.size_bytes.unwrap_or(0).cmp(&a.size_bytes.unwrap_or(0)).then_with(|| a.path.cmp(&b.path)));

    let missing: Vec<Missing> = receipts.iter().enumerate().filter(|(i, _)| !matched.contains(i)).map(|(_, r)| Missing {
        linked: r.linked.clone(), repo_path: r.repo.to_string_lossy().into_owned(), repo: repo_name(&r.repo),
        branch: r.branch.clone(), repo_exists: !missing_repo.contains(&r.repo),
    }).collect();
    let reclaimable_dirs = session_dirs.iter().filter(|d| d.reclaimable);
    let totals = Totals {
        count: worktrees.len(),
        total_size_bytes: worktrees.iter().filter_map(|w| w.size_bytes).sum(),
        merged: worktrees.iter().filter(|w| w.merged == Some(true)).count(),
        dirty: worktrees.iter().filter(|w| w.dirty.as_ref().is_some_and(|d| d.modified + d.untracked > 0)).count(),
        linked: worktrees.iter().filter(|w| w.linked.is_some()).count(),
        unlinked: worktrees.iter().filter(|w| w.linked.is_none()).count(),
        reclaimable: worktrees.iter().filter(|w| w.reclaimable).count() + reclaimable_dirs.clone().count(),
        reclaimable_bytes: worktrees.iter().filter(|w| w.reclaimable).filter_map(|w| w.size_bytes).sum::<u64>()
            + reclaimable_dirs.filter_map(|d| d.size_bytes).sum::<u64>(),
    };
    Ok(Inventory {
        scope: domain.unwrap_or("all").to_string(), worktrees, missing, errors, session_dirs, strays, prunable, totals, sizes_pending,
        generated_at: iso_now(),
    })
}

/// `GET /api/worktrees?domain=&refresh=1`
pub fn api(root: &Path, domain: &str, refresh: bool) -> Result<Http> {
    let domain = match domain.trim() {
        "" | "all" => None,
        raw => match Todos::new(root).lookup(raw)? {
            Some(d) => Some(d),
            None => return Ok(crate::base::http::error(400, format!("unknown domain: {raw}"))),
        },
    };
    let opts = Options { worktree_roots: default_worktree_roots(root), refresh, spawn_sizes: true, live: blockers::cached_live };
    let inv = inventory(root, domain.as_deref(), &opts)?;
    let mut v = serde_json::to_value(inv).map_err(|e| e.to_string())?;
    v["ok"] = json!(true);
    Ok((200, v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").arg("-C").arg(dir).args(args)
            .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
    fn commit(dir: &Path, file: &str, body: &str, msg: &str) {
        fs::write(dir.join(file), body).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", msg]);
    }

    struct Fixture { root: tempfile::TempDir, base: tempfile::TempDir, repo: PathBuf, wt_root: PathBuf }
    impl Fixture {
        fn new() -> Self {
            let root = util::test_root();
            util::write_json(&root.path().join("config/domains.json"), &json!({"version":1,"domains":[
                {"id":"personal","label":"Personal","is_default":true,"color":"#d97706"},
                {"id":"work","label":"Work","color":"#2563eb"}]})).unwrap();
            let base = tempfile::tempdir().unwrap();
            let repo = canonical(base.path()).join("app");
            fs::create_dir_all(&repo).unwrap();
            git(&repo, &["init", "-q", "-b", "main"]);
            commit(&repo, "a.txt", "a\n", "init");
            let wt_root = canonical(base.path()).join("managed-wt/app");
            fs::create_dir_all(&wt_root).unwrap();
            Fixture { root, base, repo, wt_root }
        }
        fn add_worktree(&self, dir: &str, branch: &str) -> PathBuf {
            let p = self.wt_root.join(dir);
            git(&self.repo, &["worktree", "add", "-q", "-b", branch, &p.to_string_lossy(), "main"]);
            p
        }
        fn receipt(&self, domain: &str, id: &str, branch: &str, at: &str) {
            util::write_json(&self.root.path().join(format!("state/proposals/{domain}/{id}.json")), &json!({
                "id": id, "kind": KIND_TASK_SESSION, "domain": domain, "todo_id": format!("todo-{id}"), "status": "executed",
                "payload": {"title": format!("Card {id}"), "repo_path": self.repo},
                "receipt": {"session_id": "sess-1", "repo_path": self.repo, "worktree": "main", "branch": branch, "executed_at": at},
            })).unwrap();
        }
        fn run(&self, domain: Option<&str>) -> Inventory {
            let opts = Options { worktree_roots: vec![self.base.path().join("managed-wt")], refresh: false, spawn_sizes: false, live: |_, _, _| Some(false) };
            inventory(self.root.path(), domain, &opts).unwrap()
        }
    }
    fn find<'a>(inv: &'a Inventory, dir: &str) -> Option<&'a Worktree> { inv.worktrees.iter().find(|w| w.path.ends_with(dir)) }

    #[test]
    fn porcelain_and_dir_prefix_parsing() {
        let text = "worktree /r\nHEAD aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\nbranch refs/heads/main\n\n\
                    worktree /w\nHEAD bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\ndetached\nlocked reason\nprunable gitdir file points to non-existent location\n";
        let e = parse_porcelain(text);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].branch.as_deref(), Some("main"));
        assert!(e[1].detached && e[1].locked && e[1].prunable && e[1].branch.is_none());
        assert!(dir_prefix_matches("zeno-15-30-b03040-90eecbfb0fb2732c", "zeno/15-30-b03040"));
        assert!(dir_prefix_matches("zeno-fable5-2-antigravi-80166ff5ec8e0890", "zeno/fable5-2-antigravity-998396"));
        assert!(!dir_prefix_matches("zeno-fable5-2-antigravi-80166ff5ec8e0890", "zeno/fable5-2-other"));
        assert!(!dir_prefix_matches("zeno-a-90eecbfb0fb2732c", "zeno/abc"));
        assert!(!dir_prefix_matches("zeno-15-30-b03040", "zeno/15-30-b03040"));
    }

    #[test]
    fn inventory_links_scopes_and_flags() {
        let f = Fixture::new();
        // A: exact branch match, then merged into main (fast-forward) → merged, clean.
        let a = f.add_worktree("feat-a-0123456789abcdef", "feat/a");
        commit(&a, "b.txt", "b\n", "feat a");
        git(&f.repo, &["merge", "-q", "--ff-only", "feat/a"]);
        f.receipt("personal", "pa01", "feat/a", "2026-12-01T10:00:00+08:00");
        // B: runner renamed the branch after start → only the directory name links it; unmerged and dirty.
        let b = f.add_worktree("zeno-long-task-name-abc-fedcba9876543210", "session/renamed");
        commit(&b, "c.txt", "c\n", "feat b");
        fs::write(b.join("a.txt"), "changed\n").unwrap();
        fs::write(b.join("new1.txt"), "n\n").unwrap();
        fs::write(b.join("new2.txt"), "n\n").unwrap();
        f.receipt("personal", "pb01", "zeno/long-task-name-abcdef12", "2026-12-02T10:00:00+08:00");
        // C: receipt in domain `work` whose worktree was removed → missing.
        f.receipt("work", "wc01", "zeno/gone", "2026-12-03T10:00:00+08:00");
        // D: worktree of domain `work`.
        f.add_worktree("work-d-0123456789abcdef", "work/d");
        f.receipt("work", "wd01", "work/d", "2026-12-04T10:00:00+08:00");
        // E: unlinked worktree under the managed root; F: unlinked worktree elsewhere.
        f.add_worktree("sess-51219ba5-28da221cdd5db5e7", "session/other");
        let elsewhere = canonical(f.base.path()).join("codex-wt");
        git(&f.repo, &["worktree", "add", "-q", "-b", "codex/x", &elsewhere.to_string_lossy(), "main"]);
        // Squash-merge check: G's change is applied to main as a separate commit.
        let g = f.add_worktree("squash-g-0123456789abcdef", "feat/g");
        commit(&g, "g.txt", "g\n", "feat g");
        f.receipt("personal", "pg01", "feat/g", "2026-12-05T10:00:00+08:00");
        commit(&f.repo, "g.txt", "g\n", "squash g");

        // Read-only: the inventory leaves no new objects behind (merge-tree writes go to a scratch dir).
        let objects = || git(&f.repo, &["count-objects"]);
        let before = objects();
        let all = f.run(None);
        assert_eq!(objects(), before);
        let repo = f.repo.to_string_lossy().into_owned();
        assert!(all.worktrees.iter().all(|w| w.path != repo), "main worktree must be excluded");
        let wa = find(&all, "feat-a-0123456789abcdef").unwrap();
        assert_eq!((wa.match_kind, wa.merged, wa.dirty.clone()), (Some("branch"), Some(true), Some(Dirty { modified: 0, untracked: 0 })));
        let la = wa.linked.as_ref().unwrap();
        assert_eq!((la.domain.as_str(), la.proposal_id.as_str(), la.todo_id.as_deref(), la.title.as_str()), ("personal", "pa01", Some("todo-pa01"), "Card pa01"));
        let wb = find(&all, "zeno-long-task-name-abc-fedcba9876543210").unwrap();
        assert_eq!((wb.match_kind, wb.merged), (Some("dir_prefix"), Some(false)));
        assert_eq!(wb.dirty, Some(Dirty { modified: 1, untracked: 2 }));
        assert_eq!(wb.linked.as_ref().unwrap().proposal_id, "pb01");
        let wg = find(&all, "squash-g-0123456789abcdef").unwrap();
        assert_eq!(wg.merged, Some(true), "squash-merged branch counts as merged");
        let we = find(&all, "sess-51219ba5-28da221cdd5db5e7").unwrap();
        assert!(we.linked.is_none() && we.match_kind.is_none());
        assert!(find(&all, "codex-wt").is_none(), "unlinked worktrees outside the managed root are not listed");
        assert_eq!(all.missing.iter().map(|m| m.linked.proposal_id.as_str()).collect::<Vec<_>>(), vec!["wc01"]);
        assert_eq!(all.missing[0].branch.as_deref(), Some("zeno/gone"));
        assert_eq!((all.totals.count, all.totals.linked, all.totals.unlinked, all.totals.merged, all.totals.dirty), (5, 4, 1, 4, 1));

        // Domain scoping: `personal` sees its own three, no unlinked, no `work` items.
        let personal = f.run(Some("personal"));
        let mut ids: Vec<&str> = personal.worktrees.iter().map(|w| w.linked.as_ref().unwrap().proposal_id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["pa01", "pb01", "pg01"]);
        assert!(personal.missing.is_empty());
        let work = f.run(Some("work"));
        assert_eq!(work.worktrees.len(), 1);
        assert_eq!(work.worktrees[0].linked.as_ref().unwrap().proposal_id, "wd01");
        assert!(find(&work, "feat-a-0123456789abcdef").is_none());
        assert_eq!(work.missing.len(), 1);
    }

    #[test]
    fn a_remembered_merge_answer_follows_both_branches() {
        let f = Fixture::new();
        let a = f.add_worktree("feat-a-0123456789abcdef", "feat/a");
        commit(&a, "b.txt", "b\n", "feat a");
        f.receipt("personal", "pa01", "feat/a", "2026-12-01T10:00:00+08:00");
        let merged = || f.run(None).worktrees[0].merged;
        assert_eq!((merged(), merged()), (Some(false), Some(false)));
        git(&f.repo, &["merge", "-q", "--ff-only", "feat/a"]);
        assert_eq!((merged(), merged()), (Some(true), Some(true)), "the target moved");
        commit(&a, "c.txt", "c\n", "more work");
        assert_eq!(merged(), Some(false), "the branch moved");
    }

    #[test]
    fn a_chat_session_holds_its_worktree_and_unreadable_sessions_fail_the_scan() {
        let f = Fixture::new();
        let r = f.root.path();
        let wt = f.add_worktree("chat-wt-0123456789abcdef", "feat/chat");
        let attached = json!([{"repo_path": f.repo, "worktree_path": wt, "branch": "feat/chat"}]);
        for (sid, title) in [("chat-s_1", "聊天"), ("rs-agy-1", "任务")] {
            crate::data::session_store::seed_runner(r, sid, json!({"state": "completed", "title": title, "domain": "work", "attached_worktrees": attached}), vec![], vec![]);
        }
        let inv = f.run(None);
        assert_eq!(find(&inv, "chat-wt-0123456789abcdef").unwrap().linked.as_ref().unwrap().proposal_id, "chat-s_1");
        assert_eq!(blockers::default_live(r, None, "chat-s_1"), Some(false));

        // `state` is no session state: the row cannot be read, so nobody may conclude that the worktree is free.
        crate::data::session_store::seed_runner(r, "chat-s_2", json!({"state": 7}), vec![], vec![]);
        let opts = Options { worktree_roots: vec![f.base.path().join("managed-wt")], refresh: false, spawn_sizes: false, live: blockers::default_live };
        assert!(inventory(r, None, &opts).is_err() && receipts(r, &["work".into()]).is_err());
        assert_eq!(blockers::default_live(r, None, "chat-s_2"), Some(true));
        crate::engines::runners::managed_cli::delete_chat_runner_session_if_clean(r, "s_2");
        crate::engines::runners::managed_cli::delete_chat_runner_session_if_clean(r, "s_1");
        assert_eq!(crate::data::session_store::read(r, crate::data::session_store::runner_ids).unwrap(), ["chat-s_1", "chat-s_2", "rs-agy-1"]);
    }

    #[test]
    fn sizes_come_from_cache_only() {
        let f = Fixture::new();
        let a = f.add_worktree("feat-a-0123456789abcdef", "feat/a");
        f.receipt("personal", "pa01", "feat/a", "2026-12-01T10:00:00+08:00");
        let inv = f.run(None);
        assert_eq!(inv.worktrees[0].size_bytes, None);
        assert!(!inv.sizes_pending);
        let path = canonical(&a).to_string_lossy().into_owned();
        compute_sizes(f.root.path(), &[(path.clone(), inv.worktrees[0].head.clone())]);
        let cache = read_sizes(f.root.path());
        assert!(cache.get(&path).is_some_and(|e| e.kb > 0 && fresh(e, inv.worktrees[0].head.as_deref(), Utc::now())));
        let inv = f.run(None);
        assert!(inv.worktrees[0].size_bytes.is_some_and(|b| b > 0));
        assert_eq!(inv.totals.total_size_bytes, inv.worktrees[0].size_bytes.unwrap());
    }
}
