//! Where the sessions of a scope worked, read from their records.
use super::super::Scope;
use crate::{
    base::util,
    data::{
        card_store, git_tools::{is_hex_oid, resolve_worktree_path},
        records::{card::{ActionProposal, KIND_TASK_SESSION, SessionExecutionReceipt}, task},
    },
    work::worktrees::canonical,
};
use std::{collections::HashSet, path::{Path, PathBuf}};

/// What a record says about where a branch came from.
#[derive(Clone, Debug, Default)]
pub struct Origin { pub branch: Option<String>, pub base_ref: Option<String>, pub base_sha: Option<String> }

pub enum Work {
    /// In a worktree of its own.
    Worktree { dir: PathBuf, origin: Origin },
    /// In a worktree that no longer exists.
    Removed { origin: Origin, head_sha: Option<String> },
    /// In the repository itself, where the owner works as well. `ended_at`: when the last turn was collected.
    InPlace { base_sha: Option<String>, ended_at: Option<String> },
}

pub struct Place { pub id: String, pub repo: PathBuf, pub work: Work }
impl Place {
    /// `dir`: the recorded worktree, also when it is gone by now.
    fn worktree(repo: PathBuf, dir: Option<PathBuf>, origin: Origin, head_sha: Option<String>) -> Self {
        let id = match &dir {
            Some(d) => id_of(d),
            None => util::sha256(format!("{}\n{}", repo.display(), origin.branch.as_deref().unwrap_or("")), 16),
        };
        let work = match dir.filter(|d| d.join(".git").exists()) {
            Some(dir) => Work::Worktree { dir, origin },
            None => Work::Removed { origin, head_sha },
        };
        Self { id, repo, work }
    }
    /// The directory with the code, while there is one.
    pub fn dir(&self) -> Option<&Path> {
        match &self.work { Work::Worktree { dir, .. } => Some(dir), Work::InPlace { .. } => Some(&self.repo), Work::Removed { .. } => None }
    }
}
fn id_of(dir: &Path) -> String { util::sha256(dir.to_string_lossy().as_bytes(), 16) }
fn clean(v: Option<&str>) -> Option<String> { v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string) }
fn dir_of(raw: &str) -> PathBuf { canonical(&util::expand_home(raw.trim())) }

fn of_receipt(root: &Path, p: &ActionProposal, r: &SessionExecutionReceipt, out: &mut Vec<Place>) {
    if !r.repo_path.trim().is_empty() {
        let (repo, branch, kind) = (dir_of(&r.repo_path), clean(r.branch.as_deref()), p.payload.kind());
        let oid = |v: &Option<String>| clean(v.as_deref()).filter(|v| is_hex_oid(v));
        let recorded = clean(r.worktree_path.as_deref()).map(|w| dir_of(&w));
        if kind == task::WORKTREE || recorded.as_ref().is_some_and(|w| *w != repo) {
            let dir = recorded.or_else(|| resolve_worktree_path(root, &repo, branch.as_deref()?).ok().filter(|w| *w != repo));
            out.push(Place::worktree(repo, dir, Origin { branch, base_ref: clean(r.worktree.as_deref()), base_sha: oid(&r.base_sha) }, oid(&r.head_sha)));
        } else if kind == task::REPO && repo.join(".git").exists() {
            out.push(Place { id: id_of(&repo), repo, work: Work::InPlace { base_sha: oid(&r.base_sha), ended_at: clean(r.harvested_at.as_deref()) } });
        }
    }
    for a in r.attached_worktrees.iter().rev().filter(|a| !a.repo_path.trim().is_empty() && !a.worktree_path.trim().is_empty()) {
        let (repo, dir) = (dir_of(&a.repo_path), dir_of(&a.worktree_path));
        if repo == dir { continue; }
        out.push(Place::worktree(repo, Some(dir), Origin { branch: clean(a.branch.as_deref()), base_ref: clean(a.base_ref.as_deref()), base_sha: None }, None));
    }
}

/// Every directory of the scope's sessions once, with the data of the newest record that names it.
pub fn of_scope(root: &Path, scope: &Scope) -> Vec<Place> {
    let mut docs: Vec<ActionProposal> = card_store::read_domain_proposals(root, scope.domain()).into_iter()
        .filter(|p| p.kind == KIND_TASK_SESSION && match scope {
            Scope::Todo { todo_id, .. } => p.todo_id.as_deref().map(str::trim) == Some(todo_id.as_str()),
            Scope::Session { proposal_id, .. } => p.id == *proposal_id,
        }).collect();
    docs.sort_by_key(|p| std::cmp::Reverse(p.receipt.as_ref().map(|r| r.executed_at.clone()).unwrap_or_default()));
    let mut all = vec![];
    for p in &docs { if let Some(r) = &p.receipt { of_receipt(root, p, r, &mut all); } }
    let (mut ids, mut branches) = (HashSet::new(), HashSet::new());
    all.retain(|p| {
        // A removed worktree says nothing new about a branch that is already listed.
        let stale = match &p.work {
            Work::Worktree { origin, .. } => { branches.insert((p.repo.clone(), origin.branch.clone())); false }
            Work::Removed { origin, .. } => origin.branch.is_some() && !branches.insert((p.repo.clone(), origin.branch.clone())),
            Work::InPlace { .. } => false,
        };
        ids.insert(p.id.clone()) && !stale
    });
    all
}
