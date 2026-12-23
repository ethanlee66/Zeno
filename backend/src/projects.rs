//! Single-domain local repository registry (`config/repos.json` + `sources.json` git roots).
//! `resolve_allowed_repo` enforces the per-domain whitelist (merge watch); task session cards use
//! `resolve_any_repo` (any local directory, owner approval is the gate) or `scratch_workspace`.
use crate::{config::Domains, sources, sync::git, todos::Todos, util::{self, Result, expand}};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, path::{Path, PathBuf}};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRepo {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub is_git: bool,
    #[serde(default)] pub default_branch: Option<String>,
    #[serde(default)] pub keywords: Vec<String>,
    #[serde(default)] pub cnb_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub edit_mode: Option<String>,
    pub source: String,
}

impl ProjectRepo {
    /// True when the repository is configured for in-place direct editing (`edit_mode: direct`) or is a non-git folder.
    pub fn is_direct_edit(&self) -> bool {
        self.edit_mode.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("direct"))
            || (!self.is_git && self.exists)
    }
}

pub const EDIT_MODES: [&str; 2] = ["direct", "worktree"];

/// One deterministic gate command (argv form, never a shell string).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VerifyGate { pub name: String, pub cmd: Vec<String>, pub timeout_secs: Option<u64> }

/// `verify` object of a `config/repos.json` entry (design §3.2); host config outranks anything in the repo.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RepoVerifyConfig {
    pub min_tier: Option<String>,
    pub require_design_first: bool,
    pub sensitive_paths: Vec<String>,
    pub gates: Vec<VerifyGate>,
    pub allow_auto_detect: Option<bool>,
    pub e2e_hint: Option<String>,
    /// `active` opens automatic bounded rework for this repo (M3); anything else stays advisory.
    pub mode: Option<String>,
}

/// Owner-edited registry of local repositories: `{"version": 1, "repos": [{workspace, name, path, …}]}`.
pub const REPOS_FILE: &str = "config/repos.json";
/// Its predecessor. No reader interprets it; one that was never migrated is an error ([`read_repos`]), so strict
/// repository ownership is never silently lost.
pub(crate) const LEGACY_FILE: &str = "config/projects.yaml";

/// One registered repository, validated (`workspace` is a canonical domain id, `path` as written).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepoEntry {
    pub workspace: String,
    /// `""` when unset: the directory name is shown ([`repo_name`]).
    pub name: String,
    pub path: String,
    pub keywords: Vec<String>,
    pub cnb_repo: Option<String>,
    pub edit_mode: Option<String>,
    /// Coding-loop policy as written (deserializes to [`RepoVerifyConfig`]).
    pub verify: Option<Value>,
    /// Unknown keys, kept by every rewrite.
    pub extra: Map<String, Value>,
}

/// Canonical directory of a path as written (`~` expanded; not canonicalized while it does not exist).
pub fn canonical_path(raw: &str) -> PathBuf { let p = expand(raw.trim()); util::canonicalize(&p).unwrap_or(p) }

/// Display name of a repository: `name`, else its directory name.
pub fn repo_name(name: &str, path: &str) -> String {
    match name.trim() {
        "" => { let p = canonical_path(path); p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned()) }
        n => n.into(),
    }
}

/// The `repos[]` object for `e`: `workspace` always explicit (a later default change never moves it), unset fields omitted.
pub fn entry_json(e: &RepoEntry) -> Value {
    let mut o = Map::new();
    o.insert("workspace".into(), json!(e.workspace));
    if !e.name.is_empty() { o.insert("name".into(), json!(e.name)); }
    o.insert("path".into(), json!(e.path));
    if !e.keywords.is_empty() { o.insert("keywords".into(), json!(e.keywords)); }
    for (k, v) in [("cnb_repo", &e.cnb_repo), ("edit_mode", &e.edit_mode)] { if let Some(v) = v { o.insert(k.into(), json!(v)); } }
    if let Some(v) = &e.verify { o.insert("verify".into(), v.clone()); }
    for (k, v) in &e.extra { o.insert(k.clone(), v.clone()); }
    Value::Object(o)
}

/// A complete repos.json document (`old`'s other top-level keys kept).
pub fn repos_doc(list: &[RepoEntry], old: &Value) -> Value {
    let mut doc = Map::new();
    doc.insert("version".into(), json!(1));
    for (k, v) in old.as_object().into_iter().flatten() { if !matches!(k.as_str(), "version" | "repos") { doc.insert(k.clone(), v.clone()); } }
    doc.insert("repos".into(), json!(list.iter().map(entry_json).collect::<Vec<_>>()));
    Value::Object(doc)
}

/// Adds the keywords of `more` missing in `into` (case-insensitive).
pub fn union_keywords(into: &mut Vec<String>, more: Vec<String>) {
    for kw in more { if !into.iter().any(|k| k.eq_ignore_ascii_case(&kw)) { into.push(kw); } }
}

/// One entry per `(workspace, canonical path)`: a repeated path joins the first one (keywords united, unset fields filled).
pub(crate) fn fold(list: Vec<RepoEntry>) -> Vec<RepoEntry> {
    let (mut out, mut at): (Vec<RepoEntry>, HashMap<(String, PathBuf), usize>) = (vec![], HashMap::new());
    for e in list {
        let key = (e.workspace.clone(), canonical_path(&e.path));
        let Some(&i) = at.get(&key) else { at.insert(key, out.len()); out.push(e); continue };
        let first = &mut out[i];
        union_keywords(&mut first.keywords, e.keywords);
        first.cnb_repo = first.cnb_repo.take().or(e.cnb_repo);
        first.edit_mode = first.edit_mode.take().or(e.edit_mode);
        first.verify = first.verify.take().or(e.verify);
        for (k, v) in e.extra { first.extra.entry(k).or_insert(v); }
    }
    out
}

/// The one strict parser of a repos.json document (entries in file order, [`fold`]ed). An omitted `workspace` is the
/// default space; an unknown one, a path that is not absolute (or `~/…`) and any mistyped field are errors.
pub fn parse_repos(doc: &Value, reg: &Domains) -> Result<Vec<RepoEntry>> {
    let top = doc.as_object().ok_or_else(|| format!("{REPOS_FILE}: top level must be an object"))?;
    if top.get("version").is_some_and(|v| v != 1) { return Err(format!("{REPOS_FILE}: `version` must be 1")); }
    let list = doc["repos"].as_array().ok_or_else(|| format!("{REPOS_FILE}: `repos` must be an array"))?;
    let mut out = vec![];
    for (i, r) in list.iter().enumerate() {
        let at = format!("{REPOS_FILE}: repos[{i}]");
        let o = r.as_object().ok_or_else(|| format!("{at} must be an object"))?;
        let text = |k: &str| match &r[k] { Value::Null => Ok(String::new()), Value::String(v) => Ok(v.trim().to_string()), _ => Err(format!("{at}.{k} must be a string")) };
        let workspace = match text("workspace")? {
            w if w.is_empty() => reg.default_domain().id.clone(),
            w => reg.resolve(&w).ok_or_else(|| format!("{at}.workspace: unknown workspace '{w}'; valid: {} (or an alias)", reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>().join(", ")))?,
        };
        let path = text("path")?;
        if !expand(&path).has_root() { return Err(format!("{at}.path must be an absolute path or start with ~/")); }
        let keywords = match &r["keywords"] {
            Value::Null => vec![],
            Value::Array(a) if a.iter().all(Value::is_string) => a.iter().filter_map(|k| k.as_str()).map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect(),
            _ => return Err(format!("{at}.keywords must be an array of strings")),
        };
        let edit_mode = Some(text("edit_mode")?).filter(|m| !m.is_empty());
        if edit_mode.as_deref().is_some_and(|m| !EDIT_MODES.contains(&m)) { return Err(format!("{at}.edit_mode must be one of: {}", EDIT_MODES.join(", "))); }
        let verify = Some(r["verify"].clone()).filter(|v| !v.is_null());
        if let Some(v) = &verify {
            if !v.is_object() { return Err(format!("{at}.verify must be an object")); }
            serde_json::from_value::<RepoVerifyConfig>(v.clone()).map_err(|e| format!("{at}.verify: {e}"))?;
        }
        let known = ["workspace", "name", "path", "keywords", "cnb_repo", "edit_mode", "verify"];
        out.push(RepoEntry {
            workspace, name: text("name")?, path, keywords, cnb_repo: Some(text("cnb_repo")?).filter(|c| !c.is_empty()), edit_mode, verify,
            extra: o.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
        });
    }
    Ok(fold(out))
}

/// `config/repos.json` as JSON, `None` when absent. Unreadable, not JSON, or absent while a non-empty
/// `config/projects.yaml` still waits for its migration = `Err` (in the root's language).
pub fn read_repos(root: &Path) -> Result<Option<Value>> {
    match fs::read(root.join(REPOS_FILE)) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{REPOS_FILE}: cannot read JSON ({e})")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if util::read(&root.join(LEGACY_FILE))?.iter().all(u8::is_ascii_whitespace) { return Ok(None); }
            Err(crate::prompts::text(crate::runtime::locale(root), "repos.err.legacy").into())
        }
        Err(e) => Err(format!("{REPOS_FILE}: {e}")),
    }
}

/// Every registered repository (no file = none). An invalid file is an `Err` for every loader below, never "no repos".
pub fn load_repos(root: &Path, reg: &Domains) -> Result<Vec<RepoEntry>> {
    read_repos(root)?.map_or_else(|| Ok(vec![]), |doc| parse_repos(&doc, reg))
}

fn read_git_dir(repo_path: &Path) -> Option<PathBuf> {
    let dot_git = repo_path.join(".git");
    if dot_git.is_dir() { return Some(dot_git); }
    let rest = dot_git.is_file().then(|| fs::read_to_string(&dot_git).ok()).flatten()?;
    let target = PathBuf::from(rest.trim().strip_prefix("gitdir:")?.trim());
    Some(if target.is_absolute() { target } else { repo_path.join(target) })
}

pub fn detect_default_branch(repo_path: &Path) -> Option<String> {
    let git_dir = read_git_dir(repo_path)?;
    let common = fs::read_to_string(git_dir.join("commondir")).ok()
        .map(|raw| { let p = PathBuf::from(raw.trim()); if p.is_absolute() { p } else { git_dir.join(p) } })
        .unwrap_or_else(|| git_dir.clone());
    let read_ref = |path: PathBuf, prefix: &str| {
        fs::read_to_string(path).ok()?.trim().strip_prefix(prefix).map(|r| r.trim().to_string()).filter(|s| !s.is_empty())
    };
    if let Some(b) = read_ref(common.join("refs/remotes/origin/HEAD"), "ref: refs/remotes/") { return Some(b); }
    let packed = fs::read_to_string(common.join("packed-refs")).ok().unwrap_or_default();
    for cand in ["refs/remotes/origin/main", "refs/remotes/origin/master"] {
        if packed.lines().any(|l| l.ends_with(cand)) || common.join(cand).is_file() {
            return Some(cand.trim_start_matches("refs/remotes/").into());
        }
    }
    read_ref(git_dir.join("HEAD"), "ref: refs/heads/")
}

fn build_repo_entry(name: String, raw_path: &str, keywords: Vec<String>, cnb_repo: Option<String>, source: &str) -> ProjectRepo {
    let expanded = expand(raw_path.trim());
    let exists = expanded.is_dir();
    let canonical = if exists { util::canonicalize(&expanded).unwrap_or(expanded) } else { expanded };
    let is_git = exists && canonical.join(".git").exists();
    let display_name = match name.trim() {
        "" => canonical.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| canonical.to_string_lossy().into_owned()),
        n => n.into(),
    };
        ProjectRepo {
            name: display_name, path: canonical.to_string_lossy().into_owned(), exists, is_git,
            default_branch: is_git.then(|| detect_default_branch(&canonical)).flatten(),
            keywords, cnb_repo, edit_mode: None, source: source.into(),
        }
}

fn scan_git_roots(roots: &[String]) -> Vec<PathBuf> {
    let mut out = vec![];
    for base in roots.iter().map(|r| expand(r)).filter(|b| b.is_dir()) {
        if base.join(".git").exists() { out.push(base); continue; }
        let mut sub: Vec<_> = fs::read_dir(&base).into_iter().flatten().flatten()
            .map(|e| e.path()).filter(|p| p.is_dir() && p.join(".git").exists()).collect();
        sub.sort();
        out.extend(sub);
    }
    out
}

fn list_in(entries: &[RepoEntry], cols: Option<&[sources::Collector]>, dom_id: &str) -> Vec<ProjectRepo> {
    let (mut repos, mut by_path): (Vec<ProjectRepo>, HashMap<String, usize>) = (vec![], HashMap::new());
    for e in entries.iter().filter(|e| e.workspace == dom_id) {
        let mut repo = build_repo_entry(e.name.clone(), &e.path, e.keywords.clone(), e.cnb_repo.clone(), "registered");
        repo.edit_mode = e.edit_mode.clone();
        by_path.insert(repo.path.clone(), repos.len());
        repos.push(repo);
    }
    let roots: Vec<_> = cols.into_iter().flatten().filter(|c| c.domain == dom_id && c.enabled()).flat_map(|c| git::roots(&c.config)).collect();
    for dir in scan_git_roots(&roots) {
        let repo = build_repo_entry(String::new(), &dir.to_string_lossy(), vec![], None, "sources_scan");
        if let Some(&idx) = by_path.get(&repo.path) {
            if repos[idx].source == "registered" { repos[idx].source = "both".into(); }
        } else { by_path.insert(repo.path.clone(), repos.len()); repos.push(repo); }
    }
    repos
}

pub fn list_for_domain(root: &Path, domain: &str) -> Result<Vec<ProjectRepo>> {
    let reg = Todos::new(root).registry()?;
    let dom_id = reg.resolve(domain.trim()).ok_or_else(|| format!("unknown domain: {domain}"))?;
    Ok(list_in(&load_repos(root, &reg)?, sources::load(root, &reg).ok().map(|(_, c)| c).as_deref(), &dom_id))
}

pub fn list_by_domain(root: &Path) -> Result<Vec<(String, Vec<ProjectRepo>)>> {
    let reg = Todos::new(root).registry()?;
    let (entries, cols) = (load_repos(root, &reg)?, sources::load(root, &reg).ok().map(|(_, c)| c));
    Ok(reg.domains.iter().map(|d| (d.id.clone(), list_in(&entries, cols.as_deref(), &d.id))).collect())
}

pub fn list_all_by_domain(root: &Path) -> Result<HashMap<String, Vec<ProjectRepo>>> {
    Ok(list_by_domain(root)?.into_iter().collect())
}

pub fn compact_repo_line(loc: crate::i18n::Locale, r: &ProjectRepo) -> String {
    use crate::prompts::{text, tr};
    let mut desc = vec![];
    if let Some(c) = r.cnb_repo.as_deref().filter(|c| !c.is_empty()) { desc.push(c.to_string()); }
    if !r.keywords.is_empty() { desc.push(tr(loc, "repo.keywords", &[("keywords", &r.keywords.iter().take(6).cloned().collect::<Vec<_>>().join(" / "))])); }
    if desc.is_empty() { format!("`{}`", r.name) } else { tr(loc, "repo.line", &[("name", &r.name), ("desc", &desc.join(text(loc, "repo.sep")))]) }
}

fn find_repo<'a>(repos: &'a [ProjectRepo], hint: &str) -> Option<&'a ProjectRepo> {
    let expanded = expand(hint);
    let (canonical, lower) = (util::canonicalize(&expanded).unwrap_or(expanded).to_string_lossy().into_owned(), hint.to_lowercase());
    repos.iter().find(|r| r.path == canonical || r.path == hint)
        .or_else(|| repos.iter().find(|r| r.name.to_lowercase() == lower))
        .or_else(|| repos.iter().find(|r| r.cnb_repo.as_deref().is_some_and(|c| c.to_lowercase() == lower)))
        .or_else(|| {
            let m: Vec<_> = repos.iter().filter(|r| Path::new(&r.path).file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == lower)).collect();
            (m.len() == 1).then(|| m[0])
        })
}

pub fn resolve_allowed_repo(root: &Path, domain: &str, hint: &str) -> Result<ProjectRepo> {
    let hint = hint.trim();
    if hint.is_empty() { return Err("目标代码仓库不能为空".into()); }
    let repos = list_for_domain(root, domain)?;
    if repos.is_empty() { return Err(format!("域 `{domain}` 尚未配置任何代码仓库（请在控制台「设置 → 数据源」或 config/repos.json 中登记，或在数据源 local_repo_roots 中添加）")); }
    let found = find_repo(&repos, hint).ok_or_else(|| format!("仓库 `{hint}` 不在域 `{domain}` 的白名单范围内，已拦截跨域/非法路径"))?;
    if !found.exists { return Err(format!("仓库 `{}` 的本地路径不存在：{}", found.name, found.path)); }
    Ok(found.clone())
}

/// Lives outside the data root on purpose: a session there must not discover the Zeno repo via
/// git or inherit its CLAUDE.md / sit next to every domain's inbox and todos.
fn workspace_dir(root: &Path, dom_id: &str) -> PathBuf { workspace_root(root).join(dom_id) }

/// `<Zeno state dir>/session-workspaces` (under `root` in tests): parent of every domain's session directories.
pub fn workspace_root(root: &Path) -> PathBuf {
    if cfg!(test) { root.join("session-workspaces") } else { crate::mcp::binding::state_dir().join("session-workspaces") }
}

/// Legacy non-git shared scratch directory (`<Zeno state dir>/session-workspaces/<domain>/`): only cards drafted before
/// task sessions still point at it; new cards without a repository get [`session_workspace_dir`].
pub fn scratch_workspace(root: &Path, domain: &str) -> Result<ProjectRepo> {
    let reg = Todos::new(root).registry()?;
    let dom_id = reg.resolve(domain.trim()).ok_or_else(|| format!("unknown domain: {domain}"))?;
    let dir = workspace_dir(root, &dom_id);
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建临时工作区 {}：{e}", dir.display()))?;
    let mut repo = build_repo_entry(format!("zeno-workspace-{dom_id}"), &dir.to_string_lossy(), vec![], None, "workspace");
    repo.is_git = false;
    repo.default_branch = None;
    Ok(repo)
}

/// Per-card task-session directory `<Zeno state dir>/session-workspaces/<domain>/<proposal_id>/` (created at approval).
pub fn session_workspace_dir(root: &Path, dom_id: &str, proposal_id: &str) -> PathBuf { workspace_dir(root, dom_id).join(proposal_id) }

/// Whether `dir` is Zeno's own session directory of that card, not a folder of the owner the card runs in.
pub fn is_session_workspace(root: &Path, dom_id: &str, proposal_id: &str, dir: &Path) -> bool {
    let own = session_workspace_dir(root, dom_id, proposal_id);
    dir == own || util::canonicalize(dir).is_ok_and(|d| util::canonicalize(&own).is_ok_and(|o| o == d))
}

/// Whether `hint` names the legacy per-domain shared scratch workspace (new cards get their own directory instead).
pub fn is_legacy_scratch(root: &Path, dom_id: &str, hint: &str) -> bool {
    let hint = hint.trim();
    if hint.is_empty() { return false; }
    let (expanded, ws) = (expand(hint), workspace_dir(root, dom_id));
    expanded == ws || (expanded.is_dir() && util::canonicalize(&expanded).ok() == util::canonicalize(&ws).ok())
}

/// Target entry of a task-session card's own directory (non-git; it may not exist before approval).
pub fn session_repo(root: &Path, dom_id: &str, proposal_id: &str, label: &str) -> ProjectRepo {
    let dir = session_workspace_dir(root, dom_id, proposal_id);
    ProjectRepo {
        name: label.into(), path: dir.to_string_lossy().into_owned(), exists: dir.is_dir(), is_git: false,
        default_branch: None, keywords: vec![], cnb_repo: None, edit_mode: None, source: "session".into(),
    }
}

/// Task-session cards: any local directory is allowed (owner approval is the gate). Registered repos are
/// preferred for metadata (own domain first, then other domains); otherwise `hint` must be an
/// absolute (or `~/`) path to an existing directory.
pub fn resolve_any_repo(root: &Path, domain: &str, hint: &str) -> Result<ProjectRepo> {
    let hint = hint.trim();
    if hint.is_empty() { return Err("目标代码仓库不能为空".into()); }
    let reg = Todos::new(root).registry()?;
    let dom_id = reg.resolve(domain.trim()).ok_or_else(|| format!("unknown domain: {domain}"))?;
    let expanded = expand(hint);
    let ws = workspace_dir(root, &dom_id);
    if expanded == ws || (expanded.is_dir() && util::canonicalize(&expanded).ok() == util::canonicalize(&ws).ok()) {
        return scratch_workspace(root, &dom_id);
    }
    let mut all = list_by_domain(root)?;
    all.sort_by_key(|(d, _)| *d != dom_id);
    if let Some(found) = all.iter().find_map(|(_, repos)| find_repo(repos, hint).filter(|r| r.exists)) { return Ok(found.clone()); }
    if expanded.is_absolute() && expanded.is_dir() { return Ok(build_repo_entry(String::new(), hint, vec![], None, "custom")); }
    Err(format!("未找到仓库或目录 `{hint}`：请填写已登记的仓库名，或本机已存在目录的绝对路径"))
}

/// Inspects an owner-picked local directory (`~/` or absolute path) and returns its [`ProjectRepo`] metadata
/// (`name`, canonical `path`, `is_git`, `default_branch`).
pub fn inspect_local_dir(raw_path: &str) -> Result<ProjectRepo> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("目录路径不能为空".into());
    }
    let expanded = expand(trimmed);
    if !expanded.is_absolute() || !expanded.is_dir() {
        return Err(format!("所选目录不存在或不是有效本地文件夹：{trimmed}"));
    }
    Ok(build_repo_entry(String::new(), trimmed, vec![], None, "custom"))
}

pub fn inspect_dir_api(raw_path: &str) -> crate::api::Http {
    match inspect_local_dir(raw_path) {
        Ok(repo) => (200, serde_json::json!({"ok": true, "repo": repo})),
        Err(msg) => crate::api::error(400, msg),
    }
}

/// Domain of the registered repository `hint` names (path, name, remote or unique directory name), first domain in
/// registry order when several register it. `None` for unregistered directories; `Err` when the registry is unreadable.
pub fn registered_repo_domain(root: &Path, hint: &str) -> Result<Option<String>> { Ok(registered_repo_domains(root, hint)?.into_iter().next()) }

/// Every domain that registers the repository `hint` names (same matching as [`registered_repo_domain`]), in
/// registry order.
pub fn registered_repo_domains(root: &Path, hint: &str) -> Result<Vec<String>> {
    let hint = hint.trim();
    if hint.is_empty() { return Ok(vec![]); }
    Ok(list_by_domain(root)?.into_iter().filter(|(_, repos)| find_repo(repos, hint).is_some()).map(|(d, _)| d).collect())
}

/// Whether `path` (compared canonically, never by name) is a repository registered to domain `domain` itself
/// (full-auto target rule, design §15.1 #5).
pub fn registered_in_domain(root: &Path, domain: &str, path: &str) -> bool {
    let want = canonical_path(path);
    !path.trim().is_empty() && list_by_domain(root).ok().into_iter().flatten()
        .any(|(d, repos)| d == domain && repos.iter().any(|r| canonical_path(&r.path) == want))
}

/// Strict workspace that owns `path` (design lightweight-workspaces §3.1 / §3.3 出口二): canonical, component-wise
/// prefix match against every repository registered to an `isolation: strict` domain (`repos.json` entries,
/// scanned repos) and against those domains' `local_repo_roots` scan directories themselves, so a path at or inside a
/// strict repo / scan root counts. Normal domains never own a path (strict wins). `None` for unregistered or
/// normal-only paths; `Err` when two different strict domains claim it or `config/repos.json` / `config/sources.json` cannot
/// be read (fail closed). Paths come from [`strict_owned_paths`].
pub fn strict_owner_of(root: &Path, path: &str) -> Result<Option<String>> {
    if path.trim().is_empty() { return Ok(None); }
    let canon = |p: &Path| util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let want = canon(&expand(path.trim()));
    let reg = Todos::new(root).registry()?;
    let mut owners: Vec<String> = vec![];
    for (dom, paths) in strict_owned_paths(root, &reg)? {
        if paths.iter().any(|p| !p.as_os_str().is_empty() && want.starts_with(canon(p))) { owners.push(dom); }
    }
    match owners.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        many => Err(format!("路径 `{}` 同时登记在多个隔离工作区（{}）名下，无法判定归属，已拒绝", want.display(), many.join(" / "))),
    }
}

/// Paths each `isolation: strict` domain owns (registry order), the one definition behind [`strict_owner_of`] and the
/// hard denies of `brain::scope_paths`: its `repos.json` repositories (existing or not), the `local_repo_roots` scan
/// directories of every one of its connections — enabled or not, ownership is not about whether sync runs — and the
/// git repositories found under them. Paths as configured (`~` expanded, not canonicalized: callers compare both
/// spellings). `Err` when either file cannot be read, so callers fail closed instead of owning nothing.
pub fn strict_owned_paths(root: &Path, reg: &Domains) -> Result<Vec<(String, Vec<PathBuf>)>> {
    let strict: Vec<&str> = reg.domains.iter().filter(|d| d.isolation == crate::config::Isolation::Strict).map(|d| d.id.as_str()).collect();
    if strict.is_empty() { return Ok(vec![]); }
    let entries = load_repos(root, reg).map_err(|e| format!("无法读取本地仓库登记，不能判定隔离工作区的仓库归属：{e}"))?;
    let (_, cols) = sources::load(root, reg).map_err(|e| format!("无法读取数据源配置，不能判定隔离工作区的仓库归属：{e}"))?;
    Ok(strict.into_iter().map(|dom| {
        let mut paths: Vec<PathBuf> = entries.iter().filter(|e| e.workspace == dom).map(|e| expand(&e.path)).collect();
        let roots: Vec<String> = cols.iter().filter(|c| c.domain == dom).flat_map(|c| git::roots(&c.config)).collect();
        paths.extend(roots.iter().map(|r| expand(r)));
        paths.extend(scan_git_roots(&roots));
        paths.retain(|p| !p.as_os_str().is_empty());
        (dom.to_string(), paths)
    }).collect())
}

/// Host-side (`config/repos.json`, any domain) verify policy for a repository path; `None` when it has none. `Err` when
/// the file is unreadable: callers must not fall back to a laxer policy.
pub fn verify_config_for(root: &Path, repo_path: &str) -> Result<Option<RepoVerifyConfig>> {
    let want = canonical_path(repo_path);
    let entries = load_repos(root, &Todos::new(root).registry()?)?;
    entries.into_iter().find(|e| e.verify.is_some() && canonical_path(&e.path) == want).and_then(|e| e.verify)
        .map(|v| serde_json::from_value(v).map_err(|e| e.to_string())).transpose()
}

pub fn match_best_repo(repos: &[ProjectRepo], text: &str) -> Option<(ProjectRepo, Vec<String>)> {
    let hay = text.to_lowercase();
    let mut best: Option<(usize, ProjectRepo, Vec<String>)> = None;
    for repo in repos.iter().filter(|r| r.exists) {
        let (mut score, mut hits): (usize, Vec<String>) = (0, vec![]);
        let mut add = |term: &str, pts: usize, unique_only: bool| {
            let dup = hits.iter().any(|h| h.eq_ignore_ascii_case(term));
            if unique_only && dup { return; }
            score += pts;
            if !dup { hits.push(term.into()); }
        };
        let name_l = repo.name.to_lowercase();
        if name_l.len() >= 2 && hay.contains(&name_l) { add(&repo.name, 10 + name_l.len().min(12), false); }
        if let Some(cnb) = repo.cnb_repo.as_deref() {
            let cnb_l = cnb.to_lowercase();
            if !cnb_l.is_empty() && hay.contains(&cnb_l) { add(cnb, 15, false); }
            else if let Some(tail) = cnb_l.rsplit('/').next().filter(|t| t.len() >= 3 && hay.contains(*t)) { add(tail, 8, true); }
        }
        if let Some(base) = Path::new(&repo.path).file_name().map(|n| n.to_string_lossy().into_owned()) {
            if base.len() >= 3 && hay.contains(&base.to_lowercase()) { add(&base, 8, true); }
        }
        for kw in &repo.keywords {
            let kw_l = kw.trim().to_lowercase();
            if kw_l.len() >= 2 && hay.contains(&kw_l) { add(kw, 4 + kw_l.chars().count().min(6), false); }
        }
        if score > 0 && best.as_ref().is_none_or(|(b, _, _)| score > *b) { best = Some((score, repo.clone(), hits)); }
    }
    best.map(|(_, r, h)| (r, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{root_with_domains, write_repos};
    use serde_json::json;

    #[test]
    fn registered_repositories_enforce_the_domain_whitelist() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
        let (root, repo_a, repo_b) = (tmp.path(), tmp.path().join("repos/work-api"), tmp.path().join("repos/side-web"));
        fs::create_dir_all(repo_a.join(".git/refs/remotes/origin")).unwrap();
        fs::write(repo_a.join(".git/refs/remotes/origin/HEAD"), "ref: refs/remotes/origin/main\n").unwrap();
        fs::create_dir_all(repo_b.join(".git")).unwrap();
        fs::write(repo_b.join(".git/HEAD"), "ref: refs/heads/develop\n").unwrap();
        write_repos(root, json!([
            {"workspace": "work", "name": "work-api", "path": repo_a.to_string_lossy(), "keywords": ["work-api", "计费", "gateway"]},
            {"workspace": "side", "name": "side-web", "path": repo_b.to_string_lossy(), "cnb_repo": "org/group/side-web", "keywords": ["side-web", "官网"]},
        ]));
        let work_repos = list_for_domain(root, "work").unwrap();
        assert!(work_repos.len() == 1 && work_repos[0].name == "work-api" && work_repos[0].exists && work_repos[0].is_git);
        assert_eq!(work_repos[0].default_branch.as_deref(), Some("origin/main"));
        assert_eq!(resolve_allowed_repo(root, "work", "work-api").unwrap().name, "work-api");
        assert!(resolve_allowed_repo(root, "work", &repo_b.to_string_lossy()).is_err() && resolve_allowed_repo(root, "work", "side-web").is_err());
        let (matched, hits) = match_best_repo(&work_repos, "排查 gateway 计费接口超时问题").unwrap();
        assert!(matched.name == "work-api" && hits.iter().any(|h| h == "gateway"));
    }

    #[test]
    fn resolve_any_repo_accepts_cross_domain_and_arbitrary_dirs() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
        let (root, repo_b, plain) = (tmp.path(), tmp.path().join("repos/side-web"), tmp.path().join("misc/notes"));
        fs::create_dir_all(repo_b.join(".git")).unwrap();
        fs::create_dir_all(&plain).unwrap();
        write_repos(root, json!([{"workspace": "side", "name": "side-web", "path": repo_b.to_string_lossy(), "cnb_repo": "org/side-web"}]));
        let cross = resolve_any_repo(root, "work", "side-web").unwrap();
        assert!(cross.is_git && cross.source == "registered" && resolve_any_repo(root, "work", "org/side-web").unwrap().path == cross.path);
        let custom = resolve_any_repo(root, "work", &plain.to_string_lossy()).unwrap();
        assert!(custom.exists && !custom.is_git && custom.source == "custom" && custom.name == "notes");
        let inspected_git = inspect_local_dir(&repo_b.to_string_lossy()).unwrap();
        assert!(inspected_git.exists && inspected_git.is_git && inspected_git.name == "side-web");
        let inspected_plain = inspect_local_dir(&plain.to_string_lossy()).unwrap();
        assert!(inspected_plain.exists && !inspected_plain.is_git && inspected_plain.name == "notes");
        assert!(inspect_local_dir(&root.join("missing").to_string_lossy()).is_err() && inspect_local_dir("relative/dir").is_err());
        assert!(resolve_any_repo(root, "work", &root.join("missing").to_string_lossy()).is_err() && resolve_any_repo(root, "work", "notes").is_err() && resolve_any_repo(root, "work", " ").is_err());
        let ws = scratch_workspace(root, "work").unwrap();
        assert!(ws.exists && !ws.is_git && ws.source == "workspace" && ws.name == "zeno-workspace-work" && Path::new(&ws.path).ends_with("session-workspaces/work"));
        assert_eq!(resolve_any_repo(root, "work", &ws.path).unwrap(), ws);
    }

    #[test]
    fn strict_owner_of_matches_strict_repos_and_scan_roots_canonically() {
        let tmp = root_with_domains(json!([
            {"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "isolation": "strict"},
            {"id": "personal", "label": "Personal", "is_default": true}
        ]));
        let root = tmp.path();
        let (work_api, side_web, blog, scan, loose) = (root.join("repos/work-api"), root.join("repos/side-web"), root.join("repos/blog"), root.join("side-scan"), root.join("misc/loose"));
        for d in [&work_api, &side_web, &blog, &scan.join("side-app")] { fs::create_dir_all(d.join(".git")).unwrap(); }
        fs::create_dir_all(work_api.join("src")).unwrap();
        fs::create_dir_all(&loose).unwrap();
        write_repos(root, json!([
            {"workspace": "work", "name": "work-api", "path": work_api.to_string_lossy()},
            {"workspace": "personal", "name": "blog", "path": blog.to_string_lossy()}, {"workspace": "personal", "name": "shared", "path": work_api.to_string_lossy()},
        ]));
        util::write_json(&root.join("config/sources.json"), &json!({"version": 2, "connections": [{"id": "side-github", "kind": "github", "workspace": "side", "enabled": true, "config": {"local_repo_roots": [scan.to_string_lossy()]}}]})).unwrap();
        let owner = |p: &Path| strict_owner_of(root, &p.to_string_lossy());
        // Registered to strict `work` (and also to normal `personal`): strict wins; a subdirectory counts too.
        assert_eq!(owner(&work_api).unwrap().as_deref(), Some("work"));
        assert_eq!(owner(&work_api.join("src")).unwrap().as_deref(), Some("work"));
        // Non-canonical spelling of the same path still matches.
        assert_eq!(owner(&root.join("repos/../repos/work-api")).unwrap().as_deref(), Some("work"));
        // Scan root of strict `side`: the root itself and repos found under it.
        assert_eq!(owner(&scan).unwrap().as_deref(), Some("side"));
        assert_eq!(owner(&scan.join("side-app")).unwrap().as_deref(), Some("side"));
        // Normal-only, unregistered, sibling-with-common-prefix and empty paths have no strict owner.
        for p in [&blog, &loose, &side_web, &root.join("repos/work-api-old")] { assert_eq!(owner(p).unwrap(), None, "{}", p.display()); }
        assert_eq!(strict_owner_of(root, " ").unwrap(), None);
        // Two different strict owners: refused.
        write_repos(root, json!([{"workspace": "work", "name": "a", "path": work_api.to_string_lossy()}, {"workspace": "side", "name": "b", "path": work_api.to_string_lossy()}]));
        assert!(owner(&work_api).unwrap_err().contains("多个隔离工作区"));
    }

    #[test]
    fn strict_owner_of_fails_closed_and_counts_disabled_connections() {
        let tmp = root_with_domains(json!([{"id": "lab", "label": "Lab", "isolation": "strict"}, {"id": "pool", "label": "Pool", "is_default": true}]));
        let root = tmp.path();
        let (scan, inside) = (root.join("lab-scan"), root.join("lab-scan/lab-app"));
        fs::create_dir_all(inside.join(".git")).unwrap();
        let owner = |p: &Path| strict_owner_of(root, &p.to_string_lossy());
        // No sources.json at all: nothing configured, not an error.
        assert_eq!(owner(&inside).unwrap(), None);
        // A disabled connection still owns its scan roots (ownership is not about whether sync runs).
        util::write_json(&root.join("config/sources.json"), &json!({"version": 2, "connections": [{"id": "lab-github", "kind": "github", "workspace": "lab", "enabled": false, "config": {"local_repo_roots": [scan.to_string_lossy()]}}]})).unwrap();
        assert_eq!(owner(&scan).unwrap().as_deref(), Some("lab"));
        assert_eq!(owner(&inside).unwrap().as_deref(), Some("lab"));
        // An unreadable sources.json is an error, never "no owner".
        fs::write(root.join("config/sources.json"), "{ not json").unwrap();
        assert!(owner(&inside).is_err());
    }

    #[test]
    fn verify_config_is_read_from_its_own_repository_only() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
        let (root, a, b) = (tmp.path(), tmp.path().join("repos/svc-a"), tmp.path().join("repos/svc-b"));
        for d in [&a, &b] { fs::create_dir_all(d.join(".git")).unwrap(); }
        write_repos(root, json!([
            {"workspace": "work", "path": a.to_string_lossy(), "keywords": ["svc-a", " "], "verify": {
                "min_tier": "T2", "sensitive_paths": ["src/auth/**", "db/migrations/**"],
                "gates": [{"name": "check", "cmd": ["./scripts/check.sh", "--fast"], "timeout_secs": 240}, {"name": "unit", "cmd": ["cargo", "test"]}]}},
            {"workspace": "work", "name": "b", "path": b.to_string_lossy(), "edit_mode": "direct"},
        ]));
        let repos = list_for_domain(root, "work").unwrap();
        assert_eq!(repos.iter().map(|r| (r.name.as_str(), r.source.as_str(), r.is_direct_edit())).collect::<Vec<_>>(), [("svc-a", "registered", false), ("b", "registered", true)]);
        assert_eq!(repos[0].keywords, ["svc-a"]);
        let v = verify_config_for(root, &a.to_string_lossy()).unwrap().unwrap();
        assert_eq!((v.min_tier.as_deref(), v.require_design_first, v.sensitive_paths.len()), (Some("T2"), false, 2));
        assert_eq!(v.gates, vec![
            VerifyGate { name: "check".into(), cmd: vec!["./scripts/check.sh".into(), "--fast".into()], timeout_secs: Some(240) },
            VerifyGate { name: "unit".into(), cmd: vec!["cargo".into(), "test".into()], timeout_secs: None },
        ]);
        assert!(verify_config_for(root, &b.to_string_lossy()).unwrap().is_none());
    }

    #[test]
    fn repos_json_is_parsed_strictly() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "aliases": ["acme"], "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
        let reg = Todos::new(tmp.path()).registry().unwrap();
        let parse = |repos: Value| parse_repos(&json!({"version": 1, "repos": repos}), &reg);
        // Omitted workspace = the default space, aliases resolve, a repeated path folds, unknown keys survive a rewrite.
        let list = parse(json!([{"path": "/a", "mine": 1}, {"workspace": "acme", "path": "~/b", "keywords": ["x"]}, {"workspace": "work", "path": "~/b", "keywords": ["X", "y"], "cnb_repo": "o/r"}])).unwrap();
        assert_eq!(list.iter().map(|e| (e.workspace.as_str(), e.path.as_str())).collect::<Vec<_>>(), [("side", "/a"), ("work", "~/b")]);
        assert_eq!((list[1].keywords.clone(), list[1].cnb_repo.as_deref()), (vec!["x".to_string(), "y".into()], Some("o/r")));
        assert_eq!(repos_doc(&list, &json!({"note": "n"})), json!({"version": 1, "note": "n", "repos": [
            {"workspace": "side", "path": "/a", "mine": 1}, {"workspace": "work", "path": "~/b", "keywords": ["x", "y"], "cnb_repo": "o/r"}]}));
        for (bad, at) in [
            (json!([1]), "repos[0]"), (json!([{"path": "/a", "workspace": "nope"}]), "repos[0].workspace"), (json!([{"workspace": "work"}]), "repos[0].path"),
            (json!([{"path": "/a"}, {"path": "b/c"}]), "repos[1].path"), (json!([{"path": "/a", "keywords": "x"}]), "repos[0].keywords"),
            (json!([{"path": "/a", "edit_mode": "Direct"}]), "repos[0].edit_mode"), (json!([{"path": "/a", "name": 3}]), "repos[0].name"),
            (json!([{"path": "/a", "verify": {"gates": "make"}}]), "repos[0].verify"), (json!({}), "`repos`"),
        ] { let e = parse(bad).unwrap_err(); assert!(e.contains(at), "{at}: {e}"); }
        assert!(parse_repos(&json!({"version": 2, "repos": []}), &reg).is_err() && parse_repos(&json!([]), &reg).is_err());
    }

    #[test]
    fn an_invalid_or_unmigrated_registry_is_an_error_for_every_loader() {
        let tmp = root_with_domains(json!([{"id": "lab", "label": "Lab", "isolation": "strict"}, {"id": "pool", "label": "Pool", "is_default": true}]));
        let root = tmp.path();
        let all = |want: bool| {
            let reg = Todos::new(root).registry().unwrap();
            let got = [load_repos(root, &reg).is_ok(), list_for_domain(root, "pool").is_ok(), list_by_domain(root).is_ok(), registered_repo_domain(root, "x").is_ok(),
                verify_config_for(root, "/x").is_ok(), strict_owned_paths(root, &reg).is_ok(), strict_owner_of(root, "/x").is_ok()];
            assert_eq!(got, [want; 7]);
        };
        // Neither file, or an empty old one: no repositories.
        all(true);
        fs::write(root.join(LEGACY_FILE), "\n").unwrap();
        all(true);
        // An old list nobody migrated: the error names the command, and nothing is owned by nobody.
        fs::write(root.join(LEGACY_FILE), "lab:\n").unwrap();
        all(false);
        assert!(strict_owner_of(root, "/x").unwrap_err().contains("zeno-runtime migrate-bindings"));
        write_repos(root, json!([]));
        all(true);
        for bad in ["{oops", "[]", r#"{"repos":[{"path":"/a","workspace":"gone"}]}"#] { fs::write(root.join(REPOS_FILE), bad).unwrap(); all(false); }
    }

    #[test]
    fn the_shipped_example_is_valid() {
        let reg = Domains::parse(&serde_json::from_str(include_str!("../../config/domains.example.json")).unwrap()).unwrap();
        let list = parse_repos(&serde_json::from_str(include_str!("../../config/repos.example.json")).unwrap(), &reg).unwrap();
        assert!(list.len() >= 2 && list.iter().any(|e| e.verify.is_some()));
    }
}
