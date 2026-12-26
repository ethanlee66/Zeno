//! Keeps the list of local repositories (`config/repos.json`) current without asking the owner, in the nightly memory
//! run: [`register`] adds repositories the owner really works in, [`describe`] writes one line on what each one is
//! (`about`), which is what a model reads to pick a repository. The owner's word always wins: an `about` they changed
//! or cleared is never written again, and a repository they removed is never added again (`state/repo_learning.json`
//! remembers both).
//!
//! Being listed under a `strict` workspace closes a repository to every other one, so its workspace is never a guess:
//! it is where its remote or its neighbours already belong, and only without either the one workspace it was used in
//! (more than once when it has no remote: one task in a local folder may have been an experiment or a copy).
use crate::{
    brain::providers::redact_secrets,
    config::{Domains, Isolation},
    events::log,
    merge_watch::git_out,
    projects::{self, RepoEntry},
    prompts, proposals, runners, task_session,
    todos::Todos,
    untrusted,
    util::{self, Lock, Result, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet, HashSet}, path::{Path, PathBuf}};

const STATE: &str = "state/repo_learning.json";
const GIT_SECS: f64 = 5.0;
/// The owner's own commits this recent make a neighbouring repository theirs to list.
const ACTIVE_SINCE: &str = "--since=30.days";
/// Registered repositories next to it before their workspace counts as the folder's.
const MIN_NEIGHBOURS: usize = 2;
pub const ABOUT_MAX_CHARS: usize = 60;
/// New tasks in a repository before its line is written again.
const REWRITE_AFTER: usize = 5;
const PER_CALL: usize = 12;
const README_CHARS: usize = 1500;
const MAX_TASKS: usize = 15;
const READMES: [&str; 6] = ["README.md", "README.zh-CN.md", "README_CN.md", "readme.md", "AGENTS.md", "CLAUDE.md"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Learned {
    /// Every folder seen in the list, whoever added it: one that is gone from it was removed by the owner.
    listed: BTreeSet<String>,
    about: BTreeMap<String, Written>,
}

/// The line written last for a folder, and how many tasks there were then.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Written { text: String, tasks: usize }

fn load(root: &Path) -> Result<Learned> { Ok(util::read_typed(&root.join(STATE))?.unwrap_or_default()) }

/// Work done in a repository.
struct Use { domain: String, path: PathBuf, title: String, at: String }

/// Newest first. A to-do counts once, with the repository it ended up in: the owner may have corrected the first one.
fn uses(root: &Path, reg: &Domains) -> Vec<Use> {
    let mut cards: Vec<_> = reg.domains.iter().flat_map(|d| proposals::read_domain_proposals(root, &d.id))
        .filter(|p| p.receipt.as_ref().is_some_and(|r| !r.session_id.is_empty())).collect();
    cards.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let mut todos = HashSet::new();
    cards.retain(|p| p.todo_id.as_ref().is_none_or(|t| todos.insert((p.domain.clone(), t.clone()))));
    let mut out = vec![];
    for p in cards {
        let main = (p.payload.kind() != task_session::SESSION_DIR).then(|| p.payload.repo_path.clone());
        let attached = p.receipt.iter().flat_map(|r| &r.attached_worktrees).map(|w| w.repo_path.clone());
        let paths: BTreeSet<PathBuf> = main.into_iter().chain(attached).filter(|x| !x.trim().is_empty()).map(|x| projects::canonical_path(&x)).collect();
        out.extend(paths.into_iter().map(|path| Use { domain: p.domain.clone(), path, title: p.payload.title.clone(), at: p.created_at.clone() }));
    }
    out
}

fn git(root: &Path, repo: &Path, args: &[&str]) -> String {
    let out = git_out(root, repo, args, GIT_SECS);
    if out.code == 0 { out.stdout.trim().to_string() } else { String::new() }
}
fn remote(root: &Path, repo: &Path) -> String { git(root, repo, &["remote", "get-url", "origin"]) }

/// `host/owner` of a remote (`https://`, `ssh://` or `git@host:`), lower case; `None` without an owner part.
fn owner_of(remote: &str) -> Option<String> {
    let rest = remote.trim().split_once("://").map_or_else(|| remote.trim().replacen(':', "/", 1), |(_, r)| r.to_string());
    let rest = rest.split_once('@').map_or(rest.as_str(), |(_, r)| r).to_lowercase();
    let (owner, _) = rest.trim_matches('/').rsplit_once('/')?;
    owner.contains('/').then(|| owner.to_string())
}

fn only(set: Option<&BTreeSet<String>>) -> Option<String> { set.filter(|s| s.len() == 1)?.first().cloned() }

/// What the registered repositories say about where others belong.
#[derive(Default)]
struct Map { owners: BTreeMap<String, BTreeSet<String>>, folders: BTreeMap<PathBuf, Vec<String>> }

impl Map {
    fn of(root: &Path, entries: &[RepoEntry]) -> Self {
        let mut map = Self::default();
        for e in entries {
            let path = projects::canonical_path(&e.path);
            if !path.is_dir() { continue; }
            if let Some(o) = owner_of(&remote(root, &path)) { map.owners.entry(o).or_default().insert(e.workspace.clone()); }
            if let Some(dir) = path.parent() { map.folders.entry(dir.into()).or_default().push(e.workspace.clone()); }
        }
        map
    }

    /// The workspace of the repository's remote owner; `None` when no or several workspaces work with that owner.
    fn by_owner(&self, root: &Path, path: &Path) -> Option<String> { only(self.owners.get(&owner_of(&remote(root, path))?)) }

    /// The strict workspace all its neighbours belong to.
    fn by_folder(&self, reg: &Domains, path: &Path) -> Option<String> {
        let near = self.folders.get(path.parent()?)?;
        let ws = near.first()?;
        let strict = reg.domains.iter().any(|d| d.id == *ws && d.isolation == Isolation::Strict);
        (strict && near.len() >= MIN_NEIGHBOURS && near.iter().all(|w| w == ws)).then(|| ws.clone())
    }
}

/// A main checkout that could be listed: neither listed, nor inside a listed one, nor a folder of Zeno itself.
fn candidate(path: &Path, listed: &[PathBuf], own: &[PathBuf]) -> bool {
    path.join(".git").is_dir() && !listed.iter().chain(own).any(|p| path.starts_with(p))
}

/// Repositories next to registered ones, of a remote owner exactly one workspace works with, with recent commits of
/// the owner's own.
fn neighbours(root: &Path, map: &Map, known: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out = vec![];
    for dir in map.folders.keys() {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| util::canonicalize(e.path()).unwrap_or(e.path())) {
            if known(&path) || map.by_owner(root, &path).is_none() { continue; }
            let me = git(root, &path, &["config", "user.email"]);
            if me.is_empty() { continue; }
            let mine = git(root, &path, &["log", "--branches", "-1", ACTIVE_SINCE, "--fixed-strings", &format!("--author=<{me}>"), "--format=%H"]);
            if !mine.is_empty() { out.push(path); }
        }
    }
    out
}

/// Adds the repositories the owner works in to `config/repos.json`. Returns how many.
pub fn register(root: &Path) -> Result<usize> {
    let reg = Todos::new(root).registry()?;
    let entries = projects::load_repos(root, &reg)?;
    let learned = load(root)?;
    let map = Map::of(root, &entries);
    let listed: Vec<PathBuf> = entries.iter().map(|e| projects::canonical_path(&e.path)).collect();
    let own: Vec<PathBuf> = runners::all_worktree_roots(root).into_iter().chain([root.to_path_buf()]).map(|p| util::canonicalize(&p).unwrap_or(p)).collect();
    let known = |p: &Path| !candidate(p, &listed, &own) || learned.listed.contains(&*p.to_string_lossy());

    let mut used: BTreeMap<PathBuf, (usize, BTreeSet<String>)> = BTreeMap::new();
    for u in uses(root, &reg) {
        if known(&u.path) { continue; }
        let (tasks, domains) = used.entry(u.path).or_default();
        *tasks += 1;
        domains.insert(u.domain);
    }
    for path in neighbours(root, &map, &known) { used.entry(path).or_default(); }
    let mut found: BTreeMap<PathBuf, String> = BTreeMap::new();
    for (path, (tasks, domains)) in used {
        let ws = match projects::strict_owner_of(root, &path.to_string_lossy()) {
            Ok(Some(owner)) => Some(owner),
            Ok(None) => map.by_owner(root, &path).or_else(|| map.by_folder(&reg, &path)).or_else(|| only(Some(&domains)).filter(|_| tasks > 1 || !remote(root, &path).is_empty())),
            // Claimed by two strict workspaces: the owner's to settle.
            Err(_) => None,
        };
        if let Some(ws) = ws { found.insert(path, ws); }
    }
    let unseen = listed.iter().any(|p| !learned.listed.contains(&*p.to_string_lossy()));
    if found.is_empty() && !unseen { return Ok(0); }

    let _lock = Lock::acquire(root, "config.lock")?;
    let doc = projects::read_repos(root)?.unwrap_or_else(|| json!({}));
    let mut list = if doc["repos"].is_null() { vec![] } else { projects::parse_repos(&doc, &reg)? };
    let mut learned = load(root)?;
    learned.listed.extend(listed.iter().map(|p| p.to_string_lossy().into_owned()));
    let mut added = 0;
    for (path, workspace) in found {
        // Saved in the console meanwhile.
        if list.iter().any(|e| projects::canonical_path(&e.path) == path) { continue; }
        let path = path.to_string_lossy().into_owned();
        log(root, &format!("Repository registered in '{workspace}': {}", projects::repo_name("", &path)));
        learned.listed.insert(path.clone());
        list.push(RepoEntry { name: projects::repo_name("", &path), workspace, path, ..Default::default() });
        added += 1;
    }
    if added > 0 { util::write_json(&root.join(projects::REPOS_FILE), &projects::repos_doc(&list, &doc))?; }
    util::write_typed(&root.join(STATE), &learned)?;
    Ok(added)
}

fn readme(repo: &Path) -> String {
    READMES.iter().map(|n| repo.join(n)).filter(|p| util::canonicalize(p).is_ok_and(|c| c.starts_with(repo) && c.is_file()))
        .find_map(|p| util::read_text(&p).ok().filter(|t| !t.trim().is_empty()))
        .map(|t| redact_secrets(&untrusted::text(&util::clip(t.trim(), README_CHARS)))).unwrap_or_default()
}

/// The line is Zeno's to write: none yet, or its own one with enough new tasks since.
fn due(about: &str, written: Option<&Written>, tasks: usize) -> bool {
    written.map_or(about.is_empty(), |w| about == w.text && tasks >= w.tasks + REWRITE_AFTER)
}

/// Writes the missing and outdated lines of `domain`'s repositories, from their README and the work done there in this
/// workspace only. Returns how many were written.
pub fn describe(root: &Path, domain: &str, llm: &mut dyn FnMut(&str) -> Result<String>) -> Result<usize> {
    let reg = Todos::new(root).registry()?;
    let (learned, all) = (load(root)?, uses(root, &reg));
    let mut asked: Vec<(PathBuf, String, usize, Value)> = vec![];
    for e in projects::load_repos(root, &reg)?.into_iter().filter(|e| e.workspace == domain) {
        let path = projects::canonical_path(&e.path);
        let mut mine: Vec<&Use> = all.iter().filter(|u| u.domain == domain && u.path == path).collect();
        if !path.is_dir() || !due(&e.about, learned.about.get(&*path.to_string_lossy()), mine.len()) { continue; }
        let (count, text) = (mine.len(), readme(&path));
        if count == 0 && text.is_empty() { continue; }
        mine.sort_by(|a, b| b.at.cmp(&a.at));
        let tasks: Vec<String> = mine.iter().take(MAX_TASKS).map(|u| redact_secrets(&untrusted::line(&u.title, 120))).collect();
        let remote = owner_of(&remote(root, &path)).unwrap_or_default();
        let row = json!({"id": format!("r{}", asked.len() + 1), "name": projects::repo_name(&e.name, &e.path), "remote": remote, "keywords": e.keywords, "about": e.about, "readme": text, "tasks": tasks});
        asked.push((path, e.about, count, row));
    }
    let (loc, label) = (crate::runtime::locale(root), reg.domains.iter().find(|d| d.id == domain).map_or(domain, |d| d.label.as_str()));
    let mut written = 0;
    for batch in asked.chunks(PER_CALL) {
        let rows = batch.iter().map(|(.., row)| row.to_string()).collect::<Vec<_>>().join("\n");
        let reply = llm(&prompts::render("repo_about_prompt", loc, &[("label", label), ("max", &ABOUT_MAX_CHARS.to_string()), ("repos", &rows)]))?;
        let doc = util::extract_json_object(&reply).filter(|d| d["repos"].is_array()).ok_or("invalid_json")?;
        written += save(root, &reg, domain, batch, &doc)?;
    }
    Ok(written)
}

/// A line the list can carry: short, one line, no links.
fn valid_about(raw: &Value) -> Option<String> {
    let text = redact_secrets(untrusted::line_full(&s(raw)).trim());
    (!text.is_empty() && text.chars().count() <= ABOUT_MAX_CHARS && !text.contains("://")).then_some(text)
}

fn save(root: &Path, reg: &Domains, domain: &str, batch: &[(PathBuf, String, usize, Value)], reply: &Value) -> Result<usize> {
    let _lock = Lock::acquire(root, "config.lock")?;
    let Some(doc) = projects::read_repos(root)? else { return Ok(0) };
    let mut list = projects::parse_repos(&doc, reg)?;
    let mut learned = load(root)?;
    let mut written = 0;
    for (path, before, tasks, row) in batch {
        let new = reply["repos"].as_array().into_iter().flatten().find(|r| r["id"] == row["id"]).and_then(|r| valid_about(&r["about"]));
        // Gone, or edited in the console while the model was answering.
        let Some(e) = list.iter_mut().find(|e| e.workspace == domain && e.about == *before && projects::canonical_path(&e.path) == *path) else { continue };
        if let Some(text) = new.filter(|t| t != before) { e.about = text; written += 1; }
        // Also without an answer: asked again once there is more to go by.
        learned.about.insert(path.to_string_lossy().into_owned(), Written { text: e.about.clone(), tasks: *tasks });
    }
    if written > 0 { util::write_json(&root.join(projects::REPOS_FILE), &projects::repos_doc(&list, &doc))?; }
    util::write_typed(&root.join(STATE), &learned)?;
    Ok(written)
}

#[cfg(test)]
mod tests;
