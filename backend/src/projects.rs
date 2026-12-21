//! Single-domain local repository registry (`config/projects.yaml` + `sources.json` git roots).
//! `resolve_allowed_repo` enforces the per-domain whitelist (merge watch); task session cards use
//! `resolve_any_repo` (any local directory, owner approval is the gate) or `scratch_workspace`.
use crate::{config::Domains, sources, sync::git, todos::Todos, util::{self, Result, expand}};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawProjectEntry {
    name: String, path: String, cnb_repo: Option<String>, keywords: Vec<String>,
    edit_mode: Option<String>,
    /// Optional repo-level coding-loop policy (`verify:` block); host config outranks anything in the repo.
    verify: Option<Value>,
    #[serde(skip)] verify_lines: Vec<(usize, String)>,
}

fn normalize_edit_mode(raw: &str) -> Option<String> {
    let m = raw.trim().to_ascii_lowercase();
    matches!(m.as_str(), "direct" | "worktree").then_some(m)
}

/// One deterministic gate command (argv form, never a shell string).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VerifyGate { pub name: String, pub cmd: Vec<String>, pub timeout_secs: Option<u64> }

/// `verify:` block of a `config/projects.yaml` project (design §3.2).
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

fn yaml_scalar(raw: &str) -> Value {
    let t = raw.trim();
    if t.starts_with('[') { return Value::Array(parse_inline_list(t).into_iter().map(Value::String).collect()); }
    if t.starts_with('{') && let Ok(v) = serde_json::from_str::<Value>(t) { return v; }
    match t { "true" => return Value::Bool(true), "false" => return Value::Bool(false), "null" | "~" => return Value::Null, _ => {} }
    if let Ok(n) = t.parse::<i64>() { return Value::from(n); }
    Value::String(unquote(t))
}
fn yaml_key(line: &str) -> Option<(&str, &str)> {
    if line.starts_with('"') || line.starts_with('\'') || line.starts_with('[') { return None; }
    if let Some(k) = line.strip_suffix(':') { return Some((k.trim(), "")); }
    line.find(": ").map(|i| (line[..i].trim(), line[i + 2..].trim()))
}
/// Tiny YAML subset for the `verify:` block: maps, scalars, inline lists, block lists of scalars or maps.
fn yaml_block(lines: &[(usize, String)]) -> Value {
    let Some((base, first)) = lines.first() else { return Value::Null };
    let base = *base;
    let mut i = 0;
    if first.starts_with("- ") || first == "-" {
        let mut items = vec![];
        while i < lines.len() {
            let (ind, line) = (&lines[i].0, lines[i].1.as_str());
            i += 1;
            if *ind != base || !(line.starts_with("- ") || line == "-") { continue; }
            let rest = line.trim_start_matches('-').trim();
            let mut child: Vec<(usize, String)> = vec![];
            if !rest.is_empty() { child.push((base + 2, rest.to_string())); }
            while i < lines.len() && lines[i].0 > base { child.push(lines[i].clone()); i += 1; }
            items.push(if child.len() == 1 && yaml_key(&child[0].1).is_none() { yaml_scalar(&child[0].1) } else { yaml_block(&child) });
        }
        return Value::Array(items);
    }
    let mut map = serde_json::Map::new();
    while i < lines.len() {
        let (ind, line) = (lines[i].0, lines[i].1.clone());
        i += 1;
        let Some((k, v)) = yaml_key(&line).filter(|_| ind <= base) else { continue };
        let mut child = vec![];
        while i < lines.len() && lines[i].0 > ind { child.push(lines[i].clone()); i += 1; }
        map.insert(unquote(k), if v.is_empty() { yaml_block(&child) } else { yaml_scalar(v) });
    }
    Value::Object(map)
}

fn unquote(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\''))) {
        if t.starts_with('"') && let Ok(s) = serde_json::from_str::<String>(t) { return s; }
        return t[1..t.len() - 1].into();
    }
    t.into()
}

fn split_unquoted(s: &str, sep: char) -> Vec<&str> {
    let (mut out, mut start, mut q, mut esc) = (vec![], 0, None, false);
    for (i, c) in s.char_indices() {
        if esc { esc = false; continue; }
        if q == Some('"') && c == '\\' { esc = true; continue; }
        if q.is_none() && (c == '"' || c == '\'') { q = Some(c); }
        else if q == Some(c) { q = None; }
        else if q.is_none() && c == sep { out.push(&s[start..i]); start = i + c.len_utf8(); }
    }
    out.push(&s[start..]);
    out
}

fn parse_inline_list(raw: &str) -> Vec<String> {
    let t = raw.trim();
    if t.is_empty() { return vec![]; }
    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(t) {
        return arr.into_iter().filter_map(|v| v.as_str().map(|s| s.trim().into())).filter(|s: &String| !s.is_empty()).collect();
    }
    let inner = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(t);
    split_unquoted(inner, ',').into_iter().map(unquote).filter(|v| !v.is_empty()).collect()
}

/// Entries per domain key (as written) of a projects.yaml text, as the loader reads it (used to verify rewrites).
pub(crate) fn entry_counts(text: &str) -> HashMap<String, usize> { parse_projects_yaml(text).into_iter().map(|(k, v)| (k, v.len())).collect() }

fn parse_projects_yaml(text: &str) -> HashMap<String, Vec<RawProjectEntry>> {
    #[derive(Deserialize, Default)] struct YamlDom { #[serde(default)] active_projects: Vec<RawProjectEntry> }
    #[derive(Deserialize, Default)] struct YamlDoc { #[serde(default)] domains: HashMap<String, YamlDom> }
    if let Ok(doc) = serde_json::from_str::<YamlDoc>(text) {
        return doc.domains.into_iter().filter_map(|(k, d)| {
            let entries: Vec<_> = d.active_projects.into_iter().filter_map(|mut e| {
                (e.name, e.path) = (e.name.trim().into(), e.path.trim().into());
                e.cnb_repo = e.cnb_repo.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                e.edit_mode = e.edit_mode.as_deref().and_then(normalize_edit_mode);
                e.keywords = e.keywords.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                (!e.path.is_empty()).then_some(e)
            }).collect();
            (!entries.is_empty()).then_some((k, entries))
        }).collect();
    }
    let mut by_domain: HashMap<String, Vec<RawProjectEntry>> = HashMap::new();
    let (mut doms_i, mut cur_dom, mut dom_i, mut act_i, mut kw_i, mut verify_i) = (None, None::<String>, 0, None, None, None::<usize>);
    let mut cur: Option<RawProjectEntry> = None;
    let mut flush = |dom: &Option<String>, entry: &mut Option<RawProjectEntry>| {
        if let (Some(d), Some(mut e)) = (dom, entry.take()) && (!e.path.is_empty() || !e.name.is_empty()) {
            if !e.verify_lines.is_empty() { e.verify = Some(yaml_block(&std::mem::take(&mut e.verify_lines))); }
            by_domain.entry(d.clone()).or_default().push(e);
        }
    };
    for raw_line in text.lines() {
        let stripped = split_unquoted(raw_line, '#')[0];
        let trimmed = stripped.trim();
        if trimmed.is_empty() { continue; }
        let indent = stripped.len() - stripped.trim_start_matches([' ', '\t']).len();
        if let Some(vi) = verify_i {
            if indent > vi { if let Some(e) = cur.as_mut() { e.verify_lines.push((indent, trimmed.to_string())); } continue; }
            verify_i = None;
        }
        let Some(di) = doms_i else { if trimmed == "domains:" { doms_i = Some(indent); } continue; };
        if indent <= di && !trimmed.starts_with('-') { flush(&cur_dom, &mut cur); doms_i = None; continue; }
        if let Some(ki) = kw_i {
            if indent > ki && let Some(rest) = trimmed.strip_prefix("- ") {
                if let Some(e) = cur.as_mut() { let kw = unquote(rest); if !kw.is_empty() { e.keywords.push(kw); } }
                continue;
            }
            if indent <= ki { kw_i = None; }
        }
        if (cur_dom.is_none() || (indent <= dom_i && !trimmed.starts_with('-'))) && let Some(dk) = trimmed.strip_suffix(':') {
            flush(&cur_dom, &mut cur);
            let clean = unquote(dk);
            if !clean.is_empty() { (cur_dom, dom_i, act_i) = (Some(clean), indent, None); }
            continue;
        }
        let Some(ai) = act_i else { if cur_dom.is_some() && trimmed == "active_projects:" { act_i = Some(indent); } continue; };
        if indent <= ai && !trimmed.starts_with('-') {
            flush(&cur_dom, &mut cur);
            act_i = None;
            if indent <= dom_i && let Some(clean) = trimmed.strip_suffix(':').map(unquote).filter(|s| !s.is_empty()) {
                (cur_dom, dom_i) = (Some(clean), indent);
            }
            continue;
        }
        let field = if let Some(rest) = trimmed.strip_prefix("- ") { flush(&cur_dom, &mut cur); cur = Some(Default::default()); rest.trim() }
            else if trimmed == "-" { flush(&cur_dom, &mut cur); cur = Some(Default::default()); continue; }
            else { trimmed };
        if let Some((k, v)) = field.split_once(':') {
            let (key, val, e) = (k.trim(), v.trim(), cur.get_or_insert_with(Default::default));
            match key {
                "name" => e.name = unquote(val),
                "path" => e.path = unquote(val),
                "cnb_repo" | "repo" | "remote_repo" => { let s = unquote(val); if !s.is_empty() { e.cnb_repo = Some(s); } }
                "edit_mode" => e.edit_mode = normalize_edit_mode(&unquote(val)),
                "keywords" if val.is_empty() => kw_i = Some(indent),
                "verify" if val.is_empty() => verify_i = Some(indent),
                "verify" => e.verify = Some(yaml_scalar(val)),
                "keywords" => e.keywords = parse_inline_list(val),
                _ => {}
            }
        }
    }
    flush(&cur_dom, &mut cur);
    by_domain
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

fn load_yaml_for_domains(root: &Path, reg: &Domains) -> HashMap<String, Vec<RawProjectEntry>> {
    let Ok(text) = util::read_text(&root.join("config/projects.yaml")) else { return HashMap::new(); };
    if text.trim().is_empty() { return HashMap::new(); }
    let mut resolved: HashMap<String, Vec<RawProjectEntry>> = HashMap::new();
    for (raw_dom, entries) in parse_projects_yaml(&text) {
        if let Some(dom_id) = reg.resolve(&raw_dom) { resolved.entry(dom_id).or_default().extend(entries); }
    }
    resolved
}

fn list_in(yaml_map: &HashMap<String, Vec<RawProjectEntry>>, cols: Option<&[sources::Collector]>, dom_id: &str) -> Vec<ProjectRepo> {
    let (mut repos, mut by_path): (Vec<ProjectRepo>, HashMap<String, usize>) = (vec![], HashMap::new());
    for e in yaml_map.get(dom_id).into_iter().flatten().filter(|e| !e.path.trim().is_empty()) {
        let mut repo = build_repo_entry(e.name.clone(), &e.path, e.keywords.clone(), e.cnb_repo.clone(), "projects_yaml");
        repo.edit_mode = e.edit_mode.clone();
        if let Some(&idx) = by_path.get(&repo.path) {
            let ex = &mut repos[idx];
            for kw in repo.keywords { if !ex.keywords.iter().any(|k| k.eq_ignore_ascii_case(&kw)) { ex.keywords.push(kw); } }
            if ex.cnb_repo.is_none() { ex.cnb_repo = repo.cnb_repo; }
            if ex.edit_mode.is_none() { ex.edit_mode = repo.edit_mode; }
        } else { by_path.insert(repo.path.clone(), repos.len()); repos.push(repo); }
    }
    let roots: Vec<_> = cols.into_iter().flatten().filter(|c| c.domain == dom_id && c.enabled()).flat_map(|c| git::roots(&c.config)).collect();
    for dir in scan_git_roots(&roots) {
        let repo = build_repo_entry(String::new(), &dir.to_string_lossy(), vec![], None, "sources_scan");
        if let Some(&idx) = by_path.get(&repo.path) {
            if repos[idx].source == "projects_yaml" { repos[idx].source = "both".into(); }
        } else { by_path.insert(repo.path.clone(), repos.len()); repos.push(repo); }
    }
    repos
}

pub fn list_for_domain(root: &Path, domain: &str) -> Result<Vec<ProjectRepo>> {
    let reg = Todos::new(root).registry()?;
    let dom_id = reg.resolve(domain.trim()).ok_or_else(|| format!("unknown domain: {domain}"))?;
    Ok(list_in(&load_yaml_for_domains(root, &reg), sources::load(root, &reg).ok().map(|(_, c)| c).as_deref(), &dom_id))
}

pub fn list_by_domain(root: &Path) -> Result<Vec<(String, Vec<ProjectRepo>)>> {
    let reg = Todos::new(root).registry()?;
    let (yaml_map, cols) = (load_yaml_for_domains(root, &reg), sources::load(root, &reg).ok().map(|(_, c)| c));
    Ok(reg.domains.iter().map(|d| (d.id.clone(), list_in(&yaml_map, cols.as_deref(), &d.id))).collect())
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
    if repos.is_empty() { return Err(format!("域 `{domain}` 尚未配置任何代码仓库（请在 config/projects.yaml 或数据源 local_repo_roots 中添加）")); }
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
/// registry order when several register it. `None` for unregistered directories.
pub fn registered_repo_domain(root: &Path, hint: &str) -> Option<String> {
    let hint = hint.trim();
    if hint.is_empty() { return None; }
    list_by_domain(root).ok()?.into_iter().find_map(|(d, repos)| find_repo(&repos, hint).map(|_| d))
}

/// Every domain that registers the repository `hint` names (same matching as [`registered_repo_domain`]), in
/// registry order.
pub fn registered_repo_domains(root: &Path, hint: &str) -> Vec<String> {
    let hint = hint.trim();
    if hint.is_empty() { return vec![]; }
    list_by_domain(root).unwrap_or_default().into_iter().filter(|(_, repos)| find_repo(repos, hint).is_some()).map(|(d, _)| d).collect()
}

/// Whether `path` (compared canonically, never by name) is a repository registered to domain `domain` itself
/// (full-auto target rule, design §15.1 #5).
pub fn registered_in_domain(root: &Path, domain: &str, path: &str) -> bool {
    let canon = |raw: &str| { let p = expand(raw.trim()); util::canonicalize(&p).unwrap_or(p) };
    let want = canon(path);
    !path.trim().is_empty() && list_by_domain(root).ok().into_iter().flatten()
        .any(|(d, repos)| d == domain && repos.iter().any(|r| canon(&r.path) == want))
}

/// Strict workspace that owns `path` (design lightweight-workspaces §3.1 / §3.3 出口二): canonical, component-wise
/// prefix match against every repository registered to an `isolation: strict` domain (`projects.yaml` entries,
/// scanned repos) and against those domains' `local_repo_roots` scan directories themselves, so a path at or inside a
/// strict repo / scan root counts. Normal domains never own a path (strict wins). `None` for unregistered or
/// normal-only paths; `Err` when two different strict domains claim it or `config/sources.json` cannot be read (fail
/// closed). Paths come from [`strict_owned_paths`].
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
/// hard denies of `brain::scope_paths`: its `projects.yaml` repositories (existing or not), the `local_repo_roots` scan
/// directories of every one of its connections — enabled or not, ownership is not about whether sync runs — and the
/// git repositories found under them. Paths as configured (`~` expanded, not canonicalized: callers compare both
/// spellings). `Err` when `config/sources.json` cannot be read, so callers fail closed instead of owning nothing.
pub fn strict_owned_paths(root: &Path, reg: &Domains) -> Result<Vec<(String, Vec<PathBuf>)>> {
    let strict: Vec<&str> = reg.domains.iter().filter(|d| d.isolation == crate::config::Isolation::Strict).map(|d| d.id.as_str()).collect();
    if strict.is_empty() { return Ok(vec![]); }
    let yaml_map = load_yaml_for_domains(root, reg);
    let (_, cols) = sources::load(root, reg).map_err(|e| format!("无法读取数据源配置，不能判定隔离工作区的仓库归属：{e}"))?;
    Ok(strict.into_iter().map(|dom| {
        let mut paths: Vec<PathBuf> = yaml_map.get(dom).into_iter().flatten().map(|e| expand(e.path.trim())).collect();
        let roots: Vec<String> = cols.iter().filter(|c| c.domain == dom).flat_map(|c| git::roots(&c.config)).collect();
        paths.extend(roots.iter().map(|r| expand(r)));
        paths.extend(scan_git_roots(&roots));
        paths.retain(|p| !p.as_os_str().is_empty());
        (dom.to_string(), paths)
    }).collect())
}

/// Host-side (`config/projects.yaml`, any domain) verify policy for a repository path; `None` when unregistered.
pub fn verify_config_for(root: &Path, repo_path: &str) -> Option<RepoVerifyConfig> {
    let text = util::read_text(&root.join("config/projects.yaml")).ok()?;
    let canon = |raw: &str| { let p = expand(raw.trim()); util::canonicalize(&p).unwrap_or(p) };
    let want = canon(repo_path);
    parse_projects_yaml(&text).into_values().flatten()
        .find(|e| e.verify.is_some() && canon(&e.path) == want)
        .and_then(|e| serde_json::from_value(e.verify?).ok())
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
    use crate::testkit::root_with_domains;
    use serde_json::json;

    #[test]
    fn parses_projects_yaml_and_enforces_domain_whitelist() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
        let (root, repo_a, repo_b) = (tmp.path(), tmp.path().join("repos/work-api"), tmp.path().join("repos/side-web"));
        fs::create_dir_all(repo_a.join(".git/refs/remotes/origin")).unwrap();
        fs::write(repo_a.join(".git/refs/remotes/origin/HEAD"), "ref: refs/remotes/origin/main\n").unwrap();
        fs::create_dir_all(repo_b.join(".git")).unwrap();
        fs::write(repo_b.join(".git/HEAD"), "ref: refs/heads/develop\n").unwrap();
        let yaml = format!("# comment\ndomains:\n  work:\n    active_projects:\n      - name: \"work-api\"\n        path: \"{}\"\n        keywords: [\"work-api\", \"计费\", \"gateway\"]\n  side:\n    active_projects:\n      - name: \"side-web\"\n        path: \"{}\"\n        cnb_repo: \"org/group/side-web\"\n        keywords: [\"side-web\", \"官网\"]\n",
            repo_a.display(), repo_b.display());
        fs::write(root.join("config/projects.yaml"), yaml).unwrap();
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
        fs::write(root.join("config/projects.yaml"), format!("domains:\n  side:\n    active_projects:\n      - name: \"side-web\"\n        path: \"{}\"\n        cnb_repo: \"org/side-web\"\n", repo_b.display())).unwrap();
        let cross = resolve_any_repo(root, "work", "side-web").unwrap();
        assert!(cross.is_git && cross.source == "projects_yaml" && resolve_any_repo(root, "work", "org/side-web").unwrap().path == cross.path);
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
        fs::write(root.join("config/projects.yaml"), format!(
            "domains:\n  work:\n    active_projects:\n      - name: work-api\n        path: \"{}\"\n  personal:\n    active_projects:\n      - name: blog\n        path: \"{}\"\n      - name: shared\n        path: \"{}\"\n",
            work_api.display(), blog.display(), work_api.display())).unwrap();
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
        fs::write(root.join("config/projects.yaml"), format!("domains:\n  work:\n    active_projects:\n      - name: a\n        path: \"{0}\"\n  side:\n    active_projects:\n      - name: b\n        path: \"{0}\"\n", work_api.display())).unwrap();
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
    fn parses_optional_verify_block_without_breaking_entries() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
        let (root, a, b) = (tmp.path(), tmp.path().join("repos/svc-a"), tmp.path().join("repos/svc-b"));
        for d in [&a, &b] { fs::create_dir_all(d.join(".git")).unwrap(); }
        let yaml = format!(concat!(
            "domains:\n  work:\n    active_projects:\n      - name: \"svc-a\"\n        path: \"{}\"\n        keywords: [\"svc-a\", \"auth\"]\n",
            "        verify:\n          min_tier: \"T2\"  # comment\n          require_design_first: false\n          sensitive_paths: [\"src/auth/**\", \"db/migrations/**\"]\n",
            "          gates:\n            - name: \"check\"\n              cmd: [\"./scripts/check.sh\", \"--fast\"]\n              timeout_secs: 240\n            - name: unit\n              cmd: [\"cargo\", \"test\"]\n",
            "          e2e_hint: \"如需界面验证，可在本地起 dev 服务\"\n      - name: \"svc-b\"\n        path: \"{}\"\n        keywords:\n          - svc-b\n"),
            a.display(), b.display());
        fs::write(root.join("config/projects.yaml"), yaml).unwrap();
        let repos = list_for_domain(root, "work").unwrap();
        assert_eq!(repos.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["svc-a", "svc-b"]);
        assert_eq!(repos[1].keywords, ["svc-b"]);
        let v = verify_config_for(root, &a.to_string_lossy()).unwrap();
        assert_eq!((v.min_tier.as_deref(), v.require_design_first, v.sensitive_paths.len()), (Some("T2"), false, 2));
        assert_eq!(v.gates, vec![
            VerifyGate { name: "check".into(), cmd: vec!["./scripts/check.sh".into(), "--fast".into()], timeout_secs: Some(240) },
            VerifyGate { name: "unit".into(), cmd: vec!["cargo".into(), "test".into()], timeout_secs: None },
        ]);
        assert!(v.e2e_hint.unwrap().contains("dev") && verify_config_for(root, &b.to_string_lossy()).is_none());
        fs::write(root.join("config/projects.yaml"), format!("{{\"domains\":{{\"work\":{{\"active_projects\":[{{\"name\":\"svc-a\",\"path\":\"{}\",\"verify\":{{\"min_tier\":\"T3\"}}}}]}}}}}}", a.display())).unwrap();
        assert_eq!(verify_config_for(root, &a.to_string_lossy()).unwrap().min_tier.as_deref(), Some("T3"));
    }
}
