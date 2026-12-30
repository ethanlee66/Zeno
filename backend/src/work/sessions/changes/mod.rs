//! What a scope's sessions changed in code (`docs/design/code-changes.md`). Git is only read, and nothing of a diff is
//! logged. [`places`]: which directories, from the session records. [`compare`]: compared with what. [`files`]: the
//! changed files and one file's diff. Here: the answer for each directory, and the endpoints.
mod compare;
mod files;
mod places;

use super::Scope;
use crate::{
    base::{http::{Http, error_tr}, util::{Result, s}},
    data::git_tools::{git_out, is_hex_oid, rev_parse},
    work::{open_in, worktrees::repo_name},
};
use compare::Range;
use files::{FileChange, FileDiff};
use places::{Origin, Place, Work};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

const GIT_SECS: f64 = 20.0;

/// Output of a read-only git command; `None` when it fails.
fn git(root: &Path, dir: &Path, args: &[&str]) -> Option<String> {
    // `core.fsmonitor` may name a program of the repository's choice; git would run it.
    let mut full = vec!["-c", "core.fsmonitor=false", "-c", "diff.suppressBlankEmpty=false", "--literal-pathspecs"];
    full.extend(args);
    let out = git_out(root, dir, &full, GIT_SECS);
    (out.code == 0).then_some(out.stdout)
}

#[derive(Debug, Default, Serialize)]
struct RepoChanges {
    id: String,
    name: String,
    path: String,
    branch: Option<String>,
    target: Option<String>,
    isolated: bool,
    merged: bool,
    removed: bool,
    /// The compared range; the client hands it back to read a file's diff.
    base: Option<String>,
    end: Option<String>,
    uncommitted: usize,
    additions: u64,
    deletions: u64,
    total_files: usize,
    files: Vec<FileChange>,
    error: Option<&'static str>,
}
impl RepoChanges {
    fn failed(self, error: &'static str) -> Option<Self> { Some(Self { error: Some(error), ..self }) }
    fn with(self, range: Range, mut files: Vec<FileChange>) -> Self {
        let sum = |of: fn(&FileChange) -> Option<u64>| files.iter().filter_map(of).sum();
        let (uncommitted, additions, deletions, total_files) = (files.iter().filter(|f| f.uncommitted).count(), sum(|f| f.additions), sum(|f| f.deletions), files.len());
        files.truncate(files::MAX_FILES);
        Self { base: Some(range.base), end: range.end, uncommitted, additions, deletions, total_files, files, ..self }
    }
}

/// `None`: nothing to show for this place.
fn examine(root: &Path, p: &Place) -> Option<RepoChanges> {
    let out = RepoChanges {
        id: p.id.clone(), name: repo_name(&p.repo), path: p.dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        isolated: !matches!(p.work, Work::InPlace { .. }), ..Default::default()
    };
    match &p.work {
        Work::Removed { origin, head_sha } => removed(root, &p.repo, origin, head_sha.as_deref(), out),
        Work::Worktree { dir, origin } => worktree(root, dir, origin, out),
        Work::InPlace { base_sha, ended_at } => {
            let Some(head) = compare::head(root, &p.repo) else { return out.failed("git_failed") };
            let range = compare::in_place(root, &p.repo, base_sha.as_deref(), ended_at.as_deref(), &head.sha)?;
            let out = RepoChanges { branch: head.branch, ..out };
            let Some(changed) = files::list(root, &p.repo, &range) else { return out.failed("git_failed") };
            (!changed.files.is_empty()).then(|| out.with(range, changed.files))
        }
    }
}

fn worktree(root: &Path, dir: &Path, origin: &Origin, out: RepoChanges) -> Option<RepoChanges> {
    let Some(head) = compare::head(root, dir) else { return out.failed("git_failed") };
    let out = RepoChanges { branch: head.branch.clone(), ..out };
    let started = || compare::started_at(root, dir, origin, head.branch.as_deref(), &head.sha);
    let targets = compare::targets(root, dir, origin.base_ref.as_deref(), head.branch.as_deref());
    let (base, target) = match compare::nearest(root, dir, targets, &head.sha) {
        Some((base, t)) => (base, Some(t.name)),
        None => match started() { Some(base) => (base, None), None => return out.failed("no_base") },
    };
    let out = RepoChanges { target, ..out };
    let range = Range { base, end: None };
    let Some(changed) = files::list(root, dir, &range) else { return out.failed("git_failed") };
    if !changed.files.is_empty() { return Some(out.with(range, changed.files)); }
    let merged = !changed.dirty && out.target.is_some() && started().is_some_and(|b| b != head.sha);
    merged.then_some(RepoChanges { merged, ..out })
}

/// The files are gone, so only work that is known to be merged is worth a line.
fn removed(root: &Path, repo: &Path, origin: &Origin, head_sha: Option<&str>, out: RepoChanges) -> Option<RepoChanges> {
    let branch = origin.branch.as_deref();
    let tip = branch.and_then(|b| rev_parse(root, repo, &format!("refs/heads/{b}"))).or_else(|| rev_parse(root, repo, head_sha?))?;
    let target = compare::targets(root, repo, origin.base_ref.as_deref(), branch).into_iter().find(|t| compare::is_ancestor(root, repo, &tip, &t.sha))?;
    compare::started_at(root, repo, origin, branch, &tip).filter(|b| *b != tip)?;
    Some(RepoChanges { branch: origin.branch.clone(), target: Some(target.name), merged: true, removed: true, ..out })
}

/// `(repository, changed files)` for each place where the scope's sessions left work that is not merged.
pub fn changed_files(root: &Path, scope: &Scope) -> Vec<(String, Vec<String>)> {
    places::of_scope(root, scope).iter().filter_map(|p| examine(root, p)).filter(|r| !r.files.is_empty())
        .map(|r| (r.name, r.files.into_iter().map(|f| f.path).collect())).collect()
}

// ---- endpoints ----

/// `GET /api/sessions/changes`.
pub fn get_api(root: &Path, domain: &str, todo_id: &str, proposal_id: &str) -> Result<Http> {
    let scope = match Scope::resolve(root, domain, todo_id, proposal_id)? { Ok(scope) => scope, Err(http) => return Ok(http) };
    let repos: Vec<RepoChanges> = places::of_scope(root, &scope).iter().filter_map(|p| examine(root, p)).collect();
    Ok((200, json!({"ok": true, "running": scope.active(root).is_some(), "repos": repos, "apps": open_in::installed()})))
}

/// What `GET /api/sessions/changes/file` asks for, as the list gave it.
pub struct FileQuery<'a> { pub repo: &'a str, pub base: &'a str, pub end: &'a str, pub path: &'a str, pub old_path: &'a str }

/// `GET /api/sessions/changes/file`: the hunks of one changed file.
pub fn file_api(root: &Path, domain: &str, todo_id: &str, proposal_id: &str, q: &FileQuery) -> Result<Http> {
    let scope = match Scope::resolve(root, domain, todo_id, proposal_id)? { Ok(scope) => scope, Err(http) => return Ok(http) };
    let given = |v: &str| (!v.is_empty()).then(|| v.to_string());
    let (range, old_path) = (Range { base: q.base.into(), end: given(q.end) }, given(q.old_path));
    if !is_hex_oid(&range.base) || range.end.as_deref().is_some_and(|e| !is_hex_oid(e)) { return Ok(error_tr(root, 400, "changes_range", &[])); }
    let places = places::of_scope(root, &scope);
    let Some(dir) = places.iter().find(|p| p.id == q.repo).and_then(Place::dir) else { return Ok(error_tr(root, 404, "changes_repo_not_found", &[])) };
    Ok(match files::diff(root, dir, &range, q.path, old_path.as_deref()) {
        FileDiff::Hunks(hunks) => (200, json!({"ok": true, "hunks": hunks})),
        FileDiff::NotText => error_tr(root, 409, "changes_not_text", &[]),
        FileDiff::NotChanged => error_tr(root, 404, "changes_file_not_found", &[]),
        FileDiff::GitFailed => error_tr(root, 500, "changes_git_failed", &[]),
    })
}

/// `POST /api/sessions/changes/open {domain, todo_id | proposal_id, repo, app}`.
pub fn open_api(root: &Path, body: &Value) -> Result<Http> {
    let scope = match Scope::from_body(root, body)? { Ok(scope) => scope, Err(http) => return Ok(http) };
    let (repo, app) = (s(&body["repo"]), s(&body["app"]));
    let places = places::of_scope(root, &scope);
    let Some(dir) = places.iter().find(|p| p.id == repo).and_then(Place::dir) else { return Ok(error_tr(root, 404, "changes_repo_not_found", &[])) };
    let Some(app) = open_in::installed().into_iter().find(|a| a.id == app) else { return Ok(error_tr(root, 400, "changes_app_unknown", &[])) };
    Ok(if open_in::open(&app, dir) { (200, json!({"ok": true})) } else { error_tr(root, 500, "changes_open_failed", &[("app", app.name)]) })
}

#[cfg(test)]
mod tests;
