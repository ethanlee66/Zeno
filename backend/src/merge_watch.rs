//! Local "code merged → suggest closing" hints for open 🟡 进行中 todos (`state/merge_hints.json`).
//! Read-only towards todos: never closes or edits a todo; the owner closes it from the console.
//! The only git write is `git fetch` of the default branch's remote-tracking ref. Candidate commits
//! come strictly from the todo's own domain repositories (`projects::list_for_domain`).
use crate::{
    events::{self, redact},
    projects::{self, ProjectRepo},
    proposals::{self, ActionProposal, KIND_TASK_SESSION, SessionExecutionReceipt},
    runtime,
    todos::{Todo, Todos},
    util::{self, Lock, Result, iso_now},
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

const STATE_FILE: &str = "state/merge_hints.json";
const LOCK_NAME: &str = "merge-watch.lock";
const SCAN_EVERY_SECS: i64 = 600;
const FETCH_EVERY_SECS: i64 = 900;
const FETCH_BACKOFF_CAP_SECS: i64 = 7200;
const FETCH_TIMEOUT_SECS: f64 = 20.0;
const GIT_TIMEOUT_SECS: f64 = 15.0;
const SESSION_MAX_COMMITS: usize = 50;
const SESSION_WALK_LIMIT: &str = "500";
const SHORT_SHA: usize = 7;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HintCommit {
    pub repo: String,
    pub sha: String,
    pub subject: String,
    pub merged: bool,
    /// `ref` (a `commit:` external ref on the todo) or `session` (an executed task-session branch).
    pub via: String,
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")] pub merged_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub merge_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub merge_subject: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")] pub squash: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MergeHint {
    pub todo_id: String,
    pub title: String,
    pub merged_count: usize,
    pub total_count: usize,
    pub all_merged: bool,
    pub target: String,
    pub repos: Vec<String>,
    pub commits: Vec<HintCommit>,
    pub checked_at: String,
    /// Linked commits / sessions that could not be verified locally (unknown sha, deleted branch, no origin
    /// target). They count as not merged, so a hint is never `all_merged` on partial evidence.
    #[serde(skip_serializing_if = "is_zero")] pub unresolved: usize,
}
fn is_zero(n: &usize) -> bool { *n == 0 }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct RepoState { fetched_at: Option<String>, fail_count: u32, next_fetch_after: Option<String> }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct MergedInfo { target: String, merged_at: Option<String>, merge_sha: Option<String>, merge_subject: Option<String>, squash: bool }

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct StickyCommit { sha: String, subject: String }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SessionSet { repo: String, commits: Vec<StickyCommit> }

/// Results that must not vanish when a branch / worktree is deleted or a ref moves.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Sticky {
    /// `<domain>/<proposal_id>` → resolved task-session commit set.
    sessions: BTreeMap<String, SessionSet>,
    /// `<repo_path>@<full_sha>` → merge evidence (merged is final).
    merged: BTreeMap<String, MergedInfo>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    generated_at: Option<String>,
    repos: BTreeMap<String, RepoState>,
    sticky: Sticky,
    domains: BTreeMap<String, BTreeMap<String, MergeHint>>,
}

struct Cand { repo: ProjectRepo, sha: String, subject: String, via: &'static str }

// ---- git plumbing (bounded, non-interactive) ----

/// `GIT_NO_LAZY_FETCH`: partial clones must not reach the network for missing blobs during local checks.
pub(crate) fn git_env() -> BTreeMap<String, String> {
    [("GIT_TERMINAL_PROMPT", "0"), ("GIT_SSH_COMMAND", "ssh -oBatchMode=yes"), ("GIT_OPTIONAL_LOCKS", "0"), ("GCM_INTERACTIVE", "never"), ("GIT_NO_LAZY_FETCH", "1")]
        .into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
pub(crate) fn git_out(root: &Path, repo: &Path, args: &[&str], secs: f64) -> runtime::Output {
    let mut full = vec!["git".to_string(), "-C".into(), repo.to_string_lossy().into_owned()];
    full.extend(args.iter().map(|a| a.to_string()));
    runtime::run_with_env(root, &full, secs, None, None, &git_env(), &[])
}
fn git(root: &Path, repo: &Path, args: &[&str]) -> Option<String> {
    let out = git_out(root, repo, args, GIT_TIMEOUT_SECS);
    (out.code == 0).then_some(out.stdout)
}
fn safe_rev(rev: &str) -> bool {
    let t = rev.trim();
    !t.is_empty() && !t.starts_with('-') && !t.contains("..") && t.len() <= 255 && !t.chars().any(|c| c.is_whitespace() || c.is_control())
}
pub(crate) fn is_hex_oid(s: &str) -> bool { matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()) }

/// Full commit id for a revision in `repo`, or `None` when it does not resolve to a commit.
pub fn rev_parse(root: &Path, repo: &Path, rev: &str) -> Option<String> {
    if !safe_rev(rev) || !repo.is_dir() { return None; }
    let out = git(root, repo, &["rev-parse", "--verify", "--quiet", &format!("{}^{{commit}}", rev.trim())])?;
    Some(out.trim().to_string()).filter(|s| is_hex_oid(s))
}
/// Fork point of `head` from `base` (used to pin a task session's base when only the base ref is known).
pub fn merge_base(root: &Path, repo: &Path, base: &str, head: &str) -> Option<String> {
    if !safe_rev(base) || !safe_rev(head) || !repo.is_dir() { return None; }
    Some(git(root, repo, &["merge-base", base.trim(), head.trim()])?.trim().to_string()).filter(|s| is_hex_oid(s))
}
/// Commit a session branch was created at: the oldest reflog entry of `refs/heads/<branch>` (worktrees share the
/// main repository's `logs/refs`), accepted only while it is still an ancestor of the branch tip. Falls back to
/// `merge-base(base_ref, branch)`; `None` when neither resolves. Runner-independent: it does not matter which
/// checkout the runner forked the worktree from.
pub fn branch_fork_point(root: &Path, repo: &Path, branch: &str, base_ref: Option<&str>) -> Option<String> {
    let b = branch.trim();
    if !crate::runners::valid_git_ref(b) || !repo.is_dir() { return None; }
    let full = format!("refs/heads/{b}");
    let tip = rev_parse(root, repo, &full)?;
    let created = git(root, repo, &["reflog", "show", "--format=%H", &full])
        .and_then(|out| out.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_string))
        .filter(|sha| is_hex_oid(sha))
        .filter(|sha| git_out(root, repo, &["merge-base", "--is-ancestor", sha, &tip], GIT_TIMEOUT_SECS).code == 0);
    created.or_else(|| base_ref.and_then(|base| merge_base(root, repo, base, &tip)))
}
fn commit_subject(root: &Path, repo: &Path, sha: &str) -> Option<String> {
    git(root, repo, &["show", "-s", "--format=%s", sha]).map(|s| s.trim().to_string())
}
fn short(sha: &str) -> String { sha.chars().take(SHORT_SHA).collect() }

/// Merge target: `origin/main` / `origin/master` when present, else the detected default branch if it
/// is a remote-tracking ref (its last fallback is local HEAD, which may be a feature branch).
pub(crate) fn target_branch(root: &Path, repo: &Path) -> Option<String> {
    for cand in ["origin/main", "origin/master"] {
        if rev_parse(root, repo, &format!("refs/remotes/{cand}")).is_some() { return Some(cand.into()); }
    }
    projects::detect_default_branch(repo).filter(|b| b.starts_with("origin/") && b.len() > "origin/".len() && safe_rev(b))
}

pub(crate) fn parse_ts(raw: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw?.trim()).ok().map(|t| t.with_timezone(&Utc))
}

// ---- candidates ----

fn open_active(t: &Todo) -> bool { t.section_key == Some("active") && !t.done && !t.rejected }

fn canonical(raw: &str) -> String {
    let p = util::expand_home(raw.trim());
    crate::util::canonicalize(&p).unwrap_or(p).to_string_lossy().into_owned()
}

/// Commits made by a task session: `base..head` (non-merge, newest first) committed at/after the session
/// started. `None` when the head can no longer be resolved (caller falls back to the sticky cache).
fn session_commits(root: &Path, repo: &Path, r: &SessionExecutionReceipt) -> Option<Vec<StickyCommit>> {
    let branch = r.branch.as_deref().map(str::trim).filter(|b| safe_rev(b))?;
    let head = r.head_sha.as_deref().and_then(|h| rev_parse(root, repo, h))
        .or_else(|| rev_parse(root, repo, &format!("refs/heads/{branch}")))?;
    let since = parse_ts(Some(&r.executed_at)).map(|t| t.timestamp());
    let base = r.base_sha.as_deref().and_then(|b| rev_parse(root, repo, b))
        .or_else(|| r.worktree.as_deref().and_then(|w| rev_parse(root, repo, w)));
    let walk = |range: &str| -> Vec<StickyCommit> {
        let out = git(root, repo, &["log", "--first-parent", "--no-merges", "-n", SESSION_WALK_LIMIT, "--format=%H%x09%ct%x09%s", range]).unwrap_or_default();
        out.lines().filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            let (sha, ct, subject) = (it.next()?.trim(), it.next()?.trim().parse::<i64>().ok()?, it.next().unwrap_or("").trim());
            (is_hex_oid(sha) && since.is_none_or(|s| ct >= s)).then(|| StickyCommit { sha: sha.into(), subject: subject.into() })
        }).take(SESSION_MAX_COMMITS).collect()
    };
    let mut set = base.map(|b| walk(&format!("{b}..{head}"))).unwrap_or_default();
    // Base unknown, or it already contains the branch (fast-forward merged / branch reset onto a newer base):
    // the session's own commits are the ones on head committed after it started.
    if set.is_empty() && since.is_some() { set = walk(&head); }
    Some(set)
}

fn candidates(root: &Path, domain: &str, repos: &[ProjectRepo], todo: &Todo, props: &[ActionProposal], sticky: &mut Sticky, seen_sessions: &mut BTreeSet<String>) -> (Vec<Cand>, usize) {
    let (mut out, mut unresolved): (Vec<Cand>, usize) = (vec![], 0);
    let push = |out: &mut Vec<Cand>, repo: &ProjectRepo, sha: String, subject: String, via: &'static str| {
        if !out.iter().any(|c| c.repo.path == repo.path && c.sha == sha) { out.push(Cand { repo: repo.clone(), sha, subject, via }); }
    };
    for r in todo.external_refs.iter().filter_map(|r| r.strip_prefix("commit:")) {
        let (hint, sha) = match r.rsplit_once('@') { Some((h, s)) => (Some(h), s), None => (None, r) };
        let found = match hint {
            Some(h) => projects::resolve_registered_repo(root, domain, h).ok().map(|(_, repo)| repo).filter(|repo| repo.is_git)
                .and_then(|repo| rev_parse(root, Path::new(&repo.path), sha).map(|full| (repo, full))),
            None => repos.iter().find_map(|repo| rev_parse(root, Path::new(&repo.path), sha).map(|full| (repo.clone(), full))),
        };
        if let Some((repo, full)) = found {
            let subject = commit_subject(root, Path::new(&repo.path), &full).unwrap_or_default();
            push(&mut out, &repo, full, subject, "ref");
        } else { unresolved += 1; }
    }
    for p in props.iter().filter(|p| p.kind == KIND_TASK_SESSION && p.status == "executed" && p.todo_id.as_deref() == Some(todo.id.as_str())) {
        let Some(r) = p.receipt.as_ref().filter(|r| r.branch.as_deref().is_some_and(|b| !b.trim().is_empty()) && !r.repo_path.trim().is_empty()) else { continue };
        let path = canonical(&r.repo_path);
        // The session may have worked in a repository another workspace lists.
        let Some(repo) = &repos.iter().find(|x| x.path == path).cloned().or_else(|| projects::resolve_registered_repo(root, domain, &path).ok().map(|(_, repo)| repo)) else { continue };
        let key = format!("{domain}/{}", p.id);
        seen_sessions.insert(key.clone());
        let set = match session_commits(root, Path::new(&repo.path), r) {
            Some(v) => {
                if v.is_empty() { sticky.sessions.remove(&key); } else { sticky.sessions.insert(key, SessionSet { repo: repo.path.clone(), commits: v.clone() }); }
                v
            }
            None => match sticky.sessions.get(&key).filter(|s| s.repo == repo.path) {
                Some(s) => s.commits.clone(),
                None => { unresolved += 1; vec![] } // branch gone before its commits were pinned
            },
        };
        for c in set { push(&mut out, repo, c.sha, c.subject, "session"); }
    }
    (out, unresolved)
}

// ---- merge checks ----

fn check_merged(root: &Path, repo: &Path, sha: &str, target: &str) -> Option<MergedInfo> {
    let code = git_out(root, repo, &["merge-base", "--is-ancestor", sha, target], GIT_TIMEOUT_SECS).code;
    if code == 0 {
        // The merge that brought `sha` in: oldest merge on the target's first-parent chain that descends from it.
        // (`--first-parent --ancestry-path` together misses commits that are not a merge's direct parent.)
        let range = format!("{sha}..{target}");
        let mainline: BTreeSet<String> = git(root, repo, &["rev-list", "--first-parent", &range]).unwrap_or_default()
            .lines().map(|l| l.trim().to_string()).collect();
        let log = git(root, repo, &["log", "--ancestry-path", "--merges", "--format=%H%x09%cI%x09%s", &range]).unwrap_or_default();
        let merge = log.lines().rev().filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            Some((it.next()?.trim().to_string(), it.next()?.trim().to_string(), it.next().unwrap_or("").trim().to_string()))
        }).find(|(m, _, _)| mainline.contains(m));
        let info = match merge {
            Some((m_sha, at, subject)) if is_hex_oid(&m_sha) => MergedInfo { target: target.into(), merged_at: Some(at), merge_sha: Some(short(&m_sha)), merge_subject: Some(subject), squash: false },
            // Fast-forward / direct push: no merge commit on the first-parent chain.
            _ => MergedInfo { target: target.into(), merged_at: git(root, repo, &["show", "-s", "--format=%cI", sha]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()), ..Default::default() },
        };
        return Some(info);
    }
    if code != 1 { return None; }
    // Squash-merge fallback: merging the commit into the target changes nothing (requires git ≥ 2.38).
    let out = git_out(root, repo, &["merge-tree", "--write-tree", target, sha], GIT_TIMEOUT_SECS);
    let tree = out.stdout.lines().next().unwrap_or("").trim().to_string();
    if out.code != 0 || !is_hex_oid(&tree) { return None; }
    let target_tree = git(root, repo, &["rev-parse", &format!("{target}^{{tree}}")])?.trim().to_string();
    (tree == target_tree).then(|| MergedInfo { target: target.into(), squash: true, ..Default::default() })
}

fn maybe_fetch(root: &Path, repo: &ProjectRepo, target: &str, st: &mut RepoState, now: DateTime<Utc>) {
    if parse_ts(st.next_fetch_after.as_deref()).is_some_and(|t| now < t) { return; }
    let Some(branch) = target.strip_prefix("origin/").filter(|b| safe_rev(b)) else { return };
    let refspec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
    let out = git_out(root, Path::new(&repo.path), &["fetch", "--quiet", "--no-tags", "origin", &refspec], FETCH_TIMEOUT_SECS);
    let at = |secs: i64| events::iso((now + Duration::seconds(secs)).with_timezone(&chrono::Local).fixed_offset());
    if out.code == 0 {
        *st = RepoState { fetched_at: Some(iso_now()), fail_count: 0, next_fetch_after: Some(at(FETCH_EVERY_SECS)) };
    } else {
        st.fail_count = st.fail_count.saturating_add(1);
        let delay = (FETCH_EVERY_SECS << (st.fail_count - 1).min(8)).min(FETCH_BACKOFF_CAP_SECS);
        st.next_fetch_after = Some(at(delay));
        // stderr may echo remote URLs (possibly with credentials): log only the exit code.
        let why = if out.code == 124 { "timeout".to_string() } else { format!("exit {}", out.code) };
        events::log_warn(root, &format!("Merge watch: git fetch failed (repo={}, {why}, retry in {}m); using local refs", redact(&repo.name, 60), delay / 60));
    }
}

// ---- scan ----

/// Re-evaluates merge hints for every open 进行中 todo (throttled to every 10 min unless `force`).
pub fn scan(root: &Path, force: bool) -> Result<Value> {
    let Some(_lock) = Lock::try_acquire(root, LOCK_NAME) else { return Ok(json!({"ok": true, "busy": true})) };
    let path = root.join(STATE_FILE);
    let prev: State = util::read_typed(&path).ok().flatten().unwrap_or_default();
    let now = Utc::now();
    if !force && parse_ts(prev.generated_at.as_deref()).is_some_and(|t| (now - t).num_seconds() < SCAN_EVERY_SECS) {
        return Ok(json!({"ok": true, "skipped": "throttled"}));
    }
    let store = Todos::new(root);
    let reg = store.registry()?;
    let mut sticky = prev.sticky.clone();
    let mut seen_sessions = BTreeSet::new();
    let mut work: Vec<(String, Todo, Vec<Cand>, usize)> = vec![];
    for d in &reg.domains {
        let todos: Vec<Todo> = store.list(&d.id, false).unwrap_or_default().into_iter().filter(open_active).collect();
        if todos.is_empty() { continue; }
        let repos: Vec<ProjectRepo> = projects::list_for_domain(root, &d.id).unwrap_or_default().into_iter().filter(|r| r.exists && r.is_git).collect();
        if repos.is_empty() { continue; }
        let props = proposals::read_domain_proposals(root, &d.id);
        for todo in todos {
            let (cands, unresolved) = candidates(root, &d.id, &repos, &todo, &props, &mut sticky, &mut seen_sessions);
            if !cands.is_empty() { work.push((d.id.clone(), todo, cands, unresolved)); }
        }
    }

    let mut targets: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut repo_states: BTreeMap<String, RepoState> = BTreeMap::new();
    let mut fetched = BTreeSet::new();
    for (_, _, cands, _) in &work {
        for c in cands {
            let target = targets.entry(c.repo.path.clone()).or_insert_with(|| target_branch(root, Path::new(&c.repo.path))).clone();
            let st = repo_states.entry(c.repo.path.clone()).or_insert_with(|| prev.repos.get(&c.repo.path).cloned().unwrap_or_default());
            let Some(target) = target else { continue };
            // Freshness only matters while something is still unmerged.
            if !sticky.merged.contains_key(&format!("{}@{}", c.repo.path, c.sha)) && fetched.insert(c.repo.path.clone()) {
                maybe_fetch(root, &c.repo, &target, st, now);
            }
        }
    }

    let checked_at = iso_now();
    let mut domains: BTreeMap<String, BTreeMap<String, MergeHint>> = BTreeMap::new();
    let mut seen_merged = BTreeSet::new();
    let mut newly_merged = vec![];
    for (domain, todo, cands, mut unresolved) in work {
        let mut evaluated: Vec<(Cand, String, Option<MergedInfo>)> = vec![];
        for c in cands {
            let Some(target) = targets.get(&c.repo.path).cloned().flatten() else { unresolved += 1; continue };
            let info = match sticky.merged.get(&format!("{}@{}", c.repo.path, c.sha)) {
                Some(i) => Some(i.clone()),
                None => check_merged(root, Path::new(&c.repo.path), &c.sha, &target),
            };
            evaluated.push((c, target, info));
        }
        // A squash-merged commit carries its branch ancestors' changes: intermediate commits that a later
        // commit reworked conflict on their own, so mark ancestors of a squash-merged candidate as merged too.
        let squashed: Vec<(String, String, MergedInfo)> = evaluated.iter()
            .filter_map(|(c, _, i)| i.as_ref().filter(|i| i.squash).map(|i| (c.repo.path.clone(), c.sha.clone(), i.clone()))).collect();
        for (c, _, info) in evaluated.iter_mut().filter(|(_, _, i)| i.is_none()) {
            *info = squashed.iter().find(|(repo, sha, _)| *repo == c.repo.path && *sha != c.sha
                && git_out(root, Path::new(repo), &["merge-base", "--is-ancestor", &c.sha, sha], GIT_TIMEOUT_SECS).code == 0)
                .map(|(_, _, i)| i.clone());
        }
        let mut commits = vec![];
        let mut repos = vec![];
        for (c, target, info) in evaluated {
            let key = format!("{}@{}", c.repo.path, c.sha);
            if let Some(i) = &info { sticky.merged.insert(key.clone(), i.clone()); seen_merged.insert(key); }
            if !repos.contains(&c.repo.name) { repos.push(c.repo.name.clone()); }
            commits.push(HintCommit {
                repo: c.repo.name.clone(), sha: short(&c.sha), subject: c.subject, merged: info.is_some(), via: c.via.into(),
                target: info.as_ref().map(|i| i.target.clone()).unwrap_or(target),
                merged_at: info.as_ref().and_then(|i| i.merged_at.clone()), merge_sha: info.as_ref().and_then(|i| i.merge_sha.clone()),
                merge_subject: info.as_ref().and_then(|i| i.merge_subject.clone()), squash: info.as_ref().is_some_and(|i| i.squash),
            });
        }
        if commits.is_empty() { continue; }
        let merged_count = commits.iter().filter(|c| c.merged).count();
        let hint = MergeHint {
            todo_id: todo.id.clone(), title: todo.text.clone(), merged_count, total_count: commits.len() + unresolved,
            all_merged: unresolved == 0 && merged_count == commits.len(), target: commits[0].target.clone(), repos, commits,
            checked_at: checked_at.clone(), unresolved,
        };
        let was = prev.domains.get(&domain).and_then(|m| m.get(&todo.id)).is_some_and(|h| h.all_merged);
        if hint.all_merged && !was { newly_merged.push((domain.clone(), todo.id.clone(), hint.total_count, hint.target.clone())); }
        domains.entry(domain).or_default().insert(todo.id, hint);
    }
    // Keep sticky entries only while their todo is still being watched (bounded state file).
    sticky.sessions.retain(|k, _| seen_sessions.contains(k));
    sticky.merged.retain(|k, _| seen_merged.contains(k));
    let total: usize = domains.values().map(|m| m.len()).sum();
    let state = State { generated_at: Some(iso_now()), repos: repo_states, sticky, domains };
    util::write_typed(&path, &state)?;
    for (domain, todo_id, n, target) in &newly_merged {
        events::log(root, &format!("Merge watch: code merged into {target}, suggest closing (domain={domain}, todo_id={todo_id}, commits={n})"));
    }
    Ok(json!({"ok": true, "hints": total, "newly_merged": newly_merged.len()}))
}

/// `domain → todo_id → hint` from the last scan, limited to todos that are still open and 进行中
/// in the live lists (`todos` is overview's `domain → [todo json]`).
pub fn public_hints(root: &Path, todos: &Value) -> Value {
    let Ok(Some(state)) = util::read_typed::<State>(&root.join(STATE_FILE)) else { return json!({}) };
    let mut out = serde_json::Map::new();
    for (domain, hints) in state.domains {
        let live = todos.get(&domain).and_then(Value::as_array).cloned().unwrap_or_default();
        let mut m = serde_json::Map::new();
        for (tid, hint) in hints {
            let open = live.iter().any(|t| t["id"] == json!(tid) && t["section_key"] == "active" && t["done"] != true && t["rejected"] != true);
            if open { m.insert(tid, json!(hint)); }
        }
        if !m.is_empty() { out.insert(domain, Value::Object(m)); }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;
    use std::{fs, process::Command};

    const OLD: &str = "2026-01-01T00:00:00+00:00";
    const EXEC_AT: &str = "2026-02-01T00:00:00+00:00";

    fn g(dir: &Path, args: &[&str], date: &str) -> String {
        let out = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@e", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"]).args(args)
            .current_dir(dir).env("GIT_AUTHOR_DATE", date).env("GIT_COMMITTER_DATE", date).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
    fn commit(dir: &Path, file: &str, body: &str, msg: &str, date: &str) -> String {
        fs::write(dir.join(file), body).unwrap();
        g(dir, &["add", "-A"], date);
        g(dir, &["commit", "-q", "-m", msg], date);
        g(dir, &["rev-parse", "HEAD"], date)
    }
    fn init_repo(base: &Path, name: &str) -> std::path::PathBuf {
        let (bare, repo) = (base.join(format!("{name}.git")), base.join(name));
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&repo).unwrap();
        g(&bare, &["init", "-q", "--bare"], OLD);
        g(&repo, &["init", "-q"], OLD);
        commit(&repo, "README", "base\n", "init", OLD);
        g(&repo, &["remote", "add", "origin", &bare.to_string_lossy()], OLD);
        g(&repo, &["push", "-q", "origin", "main"], OLD);
        g(&repo, &["fetch", "-q", "origin"], OLD);
        repo
    }
    fn seed_session(root: &Path, id: &str, todo_id: &str, repo: &Path, branch: &str) {
        util::write_json(&root.join(format!("state/proposals/work/{id}.json")), &json!({
            "id": id, "kind": KIND_TASK_SESSION, "domain": "work", "todo_id": todo_id, "status": "executed",
            "receipt": {"session_id": "sess-1", "repo_path": repo.to_string_lossy(), "worktree": "origin/main", "branch": branch, "executed_at": EXEC_AT},
        })).unwrap();
    }
    fn tid(root: &Path, dom: &str, needle: &str) -> String {
        Todos::new(root).list(dom, true).unwrap().into_iter().find(|t| t.text.contains(needle)).unwrap().id
    }
    fn hints(root: &Path) -> Value { util::read_json(&root.join(STATE_FILE))["domains"].clone() }

    #[test]
    fn merge_watch_detects_merged_squashed_and_session_commits_in_any_repository() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work"}, {"id": "side", "label": "Side"}, {"id": "personal", "label": "P", "is_default": true}]));
        let root = tmp.path();
        let code = root.join("code");
        let repo = init_repo(&code, "work-api");
        let side = init_repo(&code, "side-web");
        crate::testkit::write_repos(root, serde_json::json!([
            {"workspace": "work", "name": "work-api", "path": repo.to_string_lossy()},
            {"workspace": "side", "name": "side-web", "path": side.to_string_lossy()},
        ]));
        let d = "2026-01-05T00:00:00+00:00";
        // A: unmerged feature commit.
        g(&repo, &["checkout", "-q", "-b", "feat-a", "main"], d);
        let a = commit(&repo, "a.txt", "a\n", "feat: a", d);
        // B: merged via a merge commit.
        g(&repo, &["checkout", "-q", "-b", "feat-b", "main"], d);
        let b = commit(&repo, "b.txt", "b\n", "feat: b", d);
        g(&repo, &["checkout", "-q", "main"], d);
        g(&repo, &["merge", "-q", "--no-ff", "feat-b", "-m", "Merge branch 'feat-b' into 'main'"], "2026-01-06T00:00:00+00:00");
        // C: squash merged.
        g(&repo, &["checkout", "-q", "-b", "feat-c", "main"], d);
        let c1 = commit(&repo, "c.txt", "c1\n", "feat: c draft", d);
        let c = commit(&repo, "c.txt", "c\n", "feat: c", d);
        g(&repo, &["checkout", "-q", "main"], d);
        g(&repo, &["merge", "-q", "--squash", "feat-c"], d);
        g(&repo, &["commit", "-q", "-m", "feat: c (squash)"], "2026-01-07T00:00:00+00:00");
        // Task session: base is main before the session; fix then a follow-up tip, both merged later.
        g(&repo, &["checkout", "-q", "-b", "zeno/empty", "main"], d);
        g(&repo, &["checkout", "-q", "-b", "zeno/fix", "main"], d);
        let fix = commit(&repo, "fix.txt", "fix\n", "fix: slow bot", "2026-02-02T00:00:00+00:00");
        let tip = commit(&repo, "tip.txt", "tip\n", "feat: follow-up", "2026-02-03T00:00:00+00:00");
        g(&repo, &["checkout", "-q", "main"], d);
        g(&repo, &["merge", "-q", "--no-ff", "zeno/fix", "-m", "Merge branch 'zeno/fix' into 'main'"], "2026-02-04T00:00:00+00:00");
        g(&repo, &["push", "-q", "origin", "main"], d);
        g(&repo, &["fetch", "-q", "origin"], d);
        let s = commit(&side, "s.txt", "s\n", "side: secret", d);

        let todos = format!("# Work\n\n## 🔴 待确认\n- [ ] **triage item** `commit:work-api@{b}`\n\n## 🟡 进行中 / 今日重点\n\
            - [ ] **unmerged item** `commit:work-api@{a}`\n- [ ] **merged item**\n  - 关联：`commit:{b}`\n- [ ] **squash item** `commit:work-api@{c}` `commit:work-api@{c1}`\n\
            - [ ] **session item**\n- [ ] **empty session item**\n- [ ] **cross item** `commit:side-web@{s}` `commit:{s}`\n- [ ] **partial item** `commit:work-api@{b}` `commit:work-api@deadbee`\n- [x] **done item** `commit:work-api@{b}`\n\
            - [ ] **rejected item** `commit:work-api@{b}` `status:rejected`\n\n## 🟢 后续排期\n\n## ✅ 近期已完成\n");
        fs::create_dir_all(root.join("todos")).unwrap();
        fs::write(root.join("todos/work.md"), todos).unwrap();
        let (t_sess, t_empty, t_cross) = (tid(root, "work", "**session item**"), tid(root, "work", "empty session item"), tid(root, "work", "cross item"));
        seed_session(root, "p_fix", &t_sess, &repo, "zeno/fix");
        seed_session(root, "p_empty", &t_empty, &repo, "zeno/empty");
        seed_session(root, "p_cross", &t_cross, &side, "main");

        let res = scan(root, true).unwrap();
        assert_eq!(res["hints"], 6, "{res}");
        let h = hints(root)["work"].clone();
        let un = &h[tid(root, "work", "unmerged item")];
        assert!(un["total_count"] == 1 && un["merged_count"] == 0 && un["all_merged"] == false && un["commits"][0]["sha"] == short(&a));
        let m = &h[tid(root, "work", "**merged item**")];
        assert!(m["all_merged"] == true && m["target"] == "origin/main" && m["commits"][0]["via"] == "ref" && m["commits"][0]["subject"] == "feat: b", "{m}");
        assert!(m["commits"][0]["merge_subject"] == "Merge branch 'feat-b' into 'main'" && s_(&m["commits"][0]["merged_at"]).starts_with("2026-01-06") && m["commits"][0].get("squash").is_none());
        let pa = &h[tid(root, "work", "partial item")];
        assert!(pa["all_merged"] == false && pa["merged_count"] == 1 && pa["total_count"] == 2 && pa["unresolved"] == 1, "{pa}");
        let sq = &h[tid(root, "work", "squash item")];
        assert!(sq["all_merged"] == true && sq["total_count"] == 2 && sq["commits"][0]["squash"] == true && sq["commits"][1]["squash"] == true, "{sq}");
        let sh = &h[&t_sess];
        let shas: Vec<_> = sh["commits"].as_array().unwrap().iter().map(|c| s_(&c["sha"])).collect();
        assert_eq!(shas, vec![short(&tip), short(&fix)]);
        assert!(sh["all_merged"] == true && sh["commits"][0]["via"] == "session" && sh["commits"][1]["merge_subject"] == "Merge branch 'zeno/fix' into 'main'", "{sh}");
        for gone in [t_empty.clone(), tid(root, "work", "triage item"), tid(root, "work", "done item"), tid(root, "work", "rejected item")] {
            assert!(h.get(&gone).is_none(), "unexpected hint for {gone}");
        }
        assert!(h[&t_cross]["all_merged"] == false && h[&t_cross]["commits"][0]["sha"] == short(&s), "a repository of another workspace is followed too: {}", h[&t_cross]);
        assert!(hints(root).get("side").is_none());
        let log = fs::read_to_string(root.join("state/events.log")).unwrap();
        assert_eq!(log.matches("Merge watch: code merged").count(), 3);

        assert_eq!(scan(root, false).unwrap()["skipped"], "throttled");
        g(&repo, &["branch", "-q", "-D", "zeno/fix"], d);
        scan(root, true).unwrap();
        let sh = &hints(root)["work"][&t_sess];
        assert!(sh["total_count"] == 2 && sh["all_merged"] == true, "{sh}");
        assert_eq!(fs::read_to_string(root.join("state/events.log")).unwrap().matches("Merge watch: code merged").count(), 3);

        let live = json!({"work": [{"id": t_sess, "section_key": "active", "done": false, "rejected": false}, {"id": tid(root, "work", "**merged item**"), "section_key": "active", "done": true}]});
        let pubh = public_hints(root, &live);
        assert_eq!(pubh["work"].as_object().unwrap().keys().collect::<Vec<_>>(), vec![&t_sess]);
    }

    fn s_(v: &Value) -> String { util::s(v) }

    #[test]
    fn harvest_records_base_and_head_sha_helpers() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "is_default": true}]));
        let repo = init_repo(&tmp.path().join("code"), "r");
        g(&repo, &["checkout", "-q", "-b", "zeno/x"], OLD);
        let head = commit(&repo, "x", "x\n", "x", OLD);
        let base = rev_parse(tmp.path(), &repo, "origin/main").unwrap();
        assert_eq!(rev_parse(tmp.path(), &repo, "refs/heads/zeno/x"), Some(head.clone()));
        assert_eq!(merge_base(tmp.path(), &repo, "origin/main", &head), Some(base));
        assert!(rev_parse(tmp.path(), &repo, "--help").is_none() && rev_parse(tmp.path(), Path::new("/nonexistent/x"), "HEAD").is_none());
    }

    /// Real-root dry check: `ZENO_ROOT=/path cargo test merge_watch_real_root -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn merge_watch_real_root() {
        let root = std::path::PathBuf::from(std::env::var("ZENO_ROOT").expect("ZENO_ROOT"));
        println!("{}", scan(&root, true).unwrap());
        println!("{}", serde_json::to_string_pretty(&util::read_json(&root.join(STATE_FILE))["domains"]).unwrap());
    }
}
