//! Per-domain Obsidian vault configuration (`config/notes.json`), strict isolation validation and safe path checks.
use crate::{config::{Domains, Isolation}, todos::Todos, util::{self, Result}};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

pub const CONFIG_FILE: &str = "config/notes.json";
pub const MEMORY_VIEW_DIR: &str = "_ZenoMemory";
pub const DEFAULT_INBOX_SUBDIR: &str = "Inbox/Zeno";
pub const ALWAYS_EXCLUDED: &[&str] = &[".obsidian", ".trash", ".git", MEMORY_VIEW_DIR];

const DEFAULT_EXCLUDES: &[&str] = &[".obsidian", ".trash", "Templates", "Attachments"];
const FORBIDDEN_HOME_SUBDIRS: &[&str] = &[".ssh", ".aws", ".gnupg", ".config", ".kube", ".docker"];

fn default_version() -> u32 { 1 }
fn default_inbox() -> String { DEFAULT_INBOX_SUBDIR.into() }
fn default_excludes() -> Vec<String> { DEFAULT_EXCLUDES.iter().map(|s| (*s).into()).collect() }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DomainNotesConfig {
    pub enabled: bool,
    pub root_dir: String,
    pub vault_name: String,
    #[serde(default = "default_inbox")]
    pub inbox_subdir: String,
    #[serde(default = "default_excludes")]
    pub exclude_dirs: Vec<String>,
    #[serde(default = "util::default_true")]
    pub index_for_search: bool,
    #[serde(default = "util::default_true")]
    pub allow_ai_write: bool,
    #[serde(default)]
    pub export_memory_view: bool,
}

impl Default for DomainNotesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            root_dir: String::new(),
            vault_name: String::new(),
            inbox_subdir: default_inbox(),
            exclude_dirs: default_excludes(),
            index_for_search: true,
            allow_ai_write: true,
            export_memory_view: false,
        }
    }
}

impl DomainNotesConfig {
    /// Expanded local path (with `~/` resolved) without requiring the directory to exist yet.
    pub fn expanded_root(&self) -> Option<PathBuf> {
        let raw = self.root_dir.trim();
        if raw.is_empty() { return None; }
        let p = util::expand_home(raw);
        p.is_absolute().then_some(p)
    }

    /// Canonicalized root directory if it exists, else lexically normalized absolute path.
    pub fn normalized_root(&self) -> Option<PathBuf> {
        let p = self.expanded_root()?;
        Some(canonical_or_normalize(&p))
    }

    /// The Obsidian vault holding `root_dir`: the nearest ancestor (including `root_dir` itself) with a `.obsidian`
    /// dir, so a space bound to a subfolder of a shared vault still links into that vault. Falls back to `root_dir`.
    pub fn vault_base(&self) -> Option<PathBuf> {
        let root = self.expanded_root()?;
        Some(root.ancestors().find(|a| a.join(".obsidian").is_dir()).unwrap_or(&root).to_path_buf())
    }

    /// Vault name for `obsidian://open?vault=...`: explicit `vault_name`, else basename of `vault_base()`.
    pub fn effective_vault_name(&self) -> Option<String> {
        let explicit = self.vault_name.trim();
        if !explicit.is_empty() { return Some(explicit.to_string()); }
        self.vault_base()?
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn clean_inbox_subdir(&self) -> String {
        let t = self.inbox_subdir.trim().trim_matches('/');
        if t.is_empty() { DEFAULT_INBOX_SUBDIR.into() } else { t.to_string() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotesConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub domains: BTreeMap<String, DomainNotesConfig>,
}

impl Default for NotesConfig {
    fn default() -> Self {
        Self { version: 1, domains: BTreeMap::new() }
    }
}

/// Lexically normalizes `.` and `..` without hitting the disk; if the path (or an existing ancestor)
/// exists on disk, canonicalizes that existing prefix so symlinks like `/var` → `/private/var` match.
pub(crate) fn canonical_or_normalize(path: &Path) -> PathBuf {
    if let Ok(c) = crate::util::canonicalize(path) { return c; }
    let mut tail = vec![];
    let mut cur = path;
    while !cur.exists() {
        let Some(name) = cur.file_name() else { break; };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else { break; };
        cur = parent;
    }
    let mut base = crate::util::canonicalize(cur).unwrap_or_else(|_| cur.to_path_buf());
    for seg in tail.into_iter().rev() { base.push(seg); }
    base
}

fn has_bad_chars(s: &str) -> bool {
    s.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n')
}

fn validate_rel_subdir(raw: &str, field: &str, forbid_memory_view: bool) -> Result<String> {
    if has_bad_chars(raw) { return Err(format!("{field} 包含非法字符")); }
    let cleaned = raw.trim().replace('\\', "/");
    let trimmed = cleaned.trim_matches('/');
    if trimmed.is_empty() { return Ok(String::new()); }
    let p = Path::new(trimmed);
    if p.is_absolute() { return Err(format!("{field} 必须是相对路径")); }
    let mut parts = vec![];
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| format!("{field} 包含非 UTF-8 路径"))?;
                if s.is_empty() || s == "." || s == ".." {
                    return Err(format!("{field} 不能包含相对跳转路径"));
                }
                if forbid_memory_view && s.starts_with('.') {
                    return Err(format!("{field} 不能指向隐藏目录（{s}）"));
                }
                parts.push(s);
            }
            _ => return Err(format!("{field} 只能包含普通相对路径段")),
        }
    }
    if forbid_memory_view && parts.first().is_some_and(|p| p.eq_ignore_ascii_case(MEMORY_VIEW_DIR)) {
        return Err(format!("{field} 不能指向只读记忆视图目录 {MEMORY_VIEW_DIR}"));
    }
    Ok(parts.join("/"))
}

fn validate_root_dir(zeno_root: &Path, domain: &str, raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return Err(format!("域「{domain}」启用 Obsidian 时必须填写 Vault 目录路径")); }
    if has_bad_chars(trimmed) { return Err(format!("域「{domain}」Vault 路径包含非法字符")); }
    let expanded = util::expand_home(trimmed);
    if !expanded.is_absolute() {
        return Err(format!("域「{domain}」Vault 路径必须是绝对路径或以 ~/ 开头"));
    }
    if expanded.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("域「{domain}」Vault 路径不能包含 .."));
    }
    let norm = canonical_or_normalize(&expanded);
    if norm.parent().is_none() {
        return Err(format!("域「{domain}」Vault 路径不能是文件系统根目录"));
    }
    let home = util::home_dir();
    if !home.as_os_str().is_empty() {
        let norm_home = canonical_or_normalize(&home);
        if norm == norm_home {
            return Err(format!("域「{domain}」Vault 路径不能直接指向主目录 ~，请指定独立的 Vault 子目录"));
        }
        for secret in FORBIDDEN_HOME_SUBDIRS {
            let sdir = norm_home.join(secret);
            if norm == sdir || norm.starts_with(&sdir) {
                return Err(format!("域「{domain}」Vault 路径不能指向敏感系统目录 {secret}"));
            }
        }
    }
    let norm_root = canonical_or_normalize(zeno_root);
    if norm == norm_root || norm.starts_with(&norm_root) || norm_root.starts_with(&norm) {
        return Err(format!("域「{domain}」Vault 目录不能与 Zeno 数据目录重合或嵌套，请使用独立目录"));
    }
    Ok(norm)
}

/// Adds `dom`'s enabled vault root to `seen`, refusing an overlap with a strict space. Normal spaces may share (or
/// nest) one vault; a strict space needs a root of its own (a separate vault or a sibling subfolder of a shared one),
/// never equal to or nested with any other space.
fn push_checked_root(reg: &Domains, seen: &mut Vec<(String, PathBuf, bool)>, dom: &str, norm: PathBuf) -> Result<()> {
    let strict = reg.domains.iter().any(|d| d.id == dom && d.isolation == Isolation::Strict);
    for (other_dom, other_root, other_strict) in seen.iter() {
        if !(strict || *other_strict) { continue; }
        if norm == *other_root || norm.starts_with(other_root) || other_root.starts_with(&norm) {
            let fenced = if strict { dom } else { other_dom.as_str() };
            return Err(format!(
                "域「{dom}」与域「{other_dom}」的 Obsidian 目录重合或嵌套（严格隔离的域「{fenced}」必须使用独立 Vault 或互不嵌套的独立子目录）"
            ));
        }
    }
    seen.push((dom.to_string(), norm, strict));
    Ok(())
}

/// The strict-vault separation rule of [`save`] for the stored `cfg` against registry `reg` (e.g. the registry a
/// domains save is about to write, when a space becomes strict). Only the overlap rule runs; keys `reg` does not
/// resolve are skipped.
pub fn check_strict_vaults(reg: &Domains, cfg: &NotesConfig) -> Result<()> {
    let mut seen = vec![];
    let mut done: Vec<String> = vec![];
    for (raw_dom, c) in &cfg.domains {
        let Some(dom) = reg.resolve(raw_dom) else { continue };
        if !c.enabled || c.root_dir.trim().is_empty() || done.contains(&dom) { continue; }
        done.push(dom.clone());
        push_checked_root(reg, &mut seen, &dom, canonical_or_normalize(&util::expand_home(c.root_dir.trim())))?;
    }
    Ok(())
}

/// Loads `config/notes.json`. Missing file returns an empty default config (feature off until configured).
pub fn load(root: &Path) -> NotesConfig {
    let path = root.join(CONFIG_FILE);
    util::read_typed::<NotesConfig>(&path).ok().flatten().unwrap_or_default()
}

/// Validates and saves `config/notes.json` (canonicalizing domain keys and verifying strict cross-domain separation).
pub fn save(root: &Path, input: &NotesConfig) -> Result<NotesConfig> {
    let reg = Todos::new(root).registry()?;
    let mut cleaned = NotesConfig { version: 1, domains: BTreeMap::new() };
    let mut roots_by_domain: Vec<(String, PathBuf, bool)> = vec![];

    for (raw_dom, cfg) in &input.domains {
        let Some(dom) = reg.resolve(raw_dom) else {
            return Err(format!("未知域：{raw_dom}"));
        };
        if cleaned.domains.contains_key(&dom) {
            return Err(format!("域「{dom}」的 Obsidian 配置重复"));
        }
        let mut next = cfg.clone();
        next.root_dir = next.root_dir.trim().to_string();
        next.vault_name = next.vault_name.trim().to_string();
        if has_bad_chars(&next.vault_name) {
            return Err(format!("域「{dom}」Vault 名称包含非法字符"));
        }
        let inbox = validate_rel_subdir(&next.inbox_subdir, &format!("{dom}.inbox_subdir"), true)?;
        next.inbox_subdir = if inbox.is_empty() { DEFAULT_INBOX_SUBDIR.into() } else { inbox };

        let mut clean_ex = vec![];
        for ex in &next.exclude_dirs {
            let item = validate_rel_subdir(ex, &format!("{dom}.exclude_dirs"), false)?;
            if !item.is_empty() && !clean_ex.contains(&item) { clean_ex.push(item); }
        }
        next.exclude_dirs = clean_ex;

        if next.enabled || !next.root_dir.is_empty() {
            let norm = validate_root_dir(root, &dom, &next.root_dir)?;
            if next.enabled { push_checked_root(&reg, &mut roots_by_domain, &dom, norm)?; }
        }
        cleaned.domains.insert(dom, next);
    }

    let _lock = util::Lock::acquire(root, "notes-config.lock")?;
    let path = root.join(CONFIG_FILE);
    if path.is_file() && let Ok(b) = util::read(&path) { let _ = util::backup(root, "notes-config", &b); }
    util::write_typed(&path, &cleaned)?;
    Ok(cleaned)
}

/// Enabled vault config for a single canonical domain (resolving aliases).
pub fn for_domain(root: &Path, raw_domain: &str) -> Result<Option<(String, DomainNotesConfig)>> {
    let Some(dom) = Todos::new(root).lookup(raw_domain)? else {
        return Err(format!("unknown domain: {raw_domain}"));
    };
    let cfg = load(root);
    let found = cfg.domains.get(&dom).filter(|c| c.enabled && !c.root_dir.trim().is_empty()).cloned();
    Ok(found.map(|c| (dom, c)))
}

/// Every enabled domain vault `(canonical_domain_id, config)`.
pub fn enabled_domains(root: &Path) -> Vec<(String, DomainNotesConfig)> {
    let cfg = load(root);
    let Ok(reg) = Todos::new(root).registry() else { return vec![]; };
    reg.domains.iter().filter_map(|d| {
        cfg.domains.get(&d.id)
            .filter(|c| c.enabled && !c.root_dir.trim().is_empty())
            .cloned()
            .map(|c| (d.id.clone(), c))
    }).collect()
}

/// Enabled vault root directory for `scope_paths.rs` (only returns existing directories so symlinks / allow_read are valid).
pub fn scoped_root_for_domain(root: &Path, domain: &str) -> Option<PathBuf> {
    let cfg = load(root);
    cfg.domains.get(domain)
        .filter(|c| c.enabled && !c.root_dir.trim().is_empty())
        .and_then(DomainNotesConfig::normalized_root)
}

#[derive(Clone, Debug, Serialize)]
pub struct DiscoveredVault {
    pub name: String,
    pub path: String,
}

/// Obsidian's vault registry: `%APPDATA%\obsidian\obsidian.json` on Windows (else `~/AppData/Roaming`).
fn obsidian_registry(home: &Path, appdata: Option<&str>, macos: bool, windows: bool) -> PathBuf {
    if macos { return home.join("Library/Application Support/obsidian/obsidian.json"); }
    if !windows { return home.join(".config/obsidian/obsidian.json"); }
    appdata.map(str::trim).filter(|a| !a.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Roaming")).join("obsidian").join("obsidian.json")
}

/// Best-effort read-only discovery of existing Obsidian vaults from Obsidian's own local registry
/// (`~/Library/Application Support/obsidian/obsidian.json` on macOS, `~/.config/obsidian/obsidian.json` on Linux,
/// see [`obsidian_registry`] for Windows).
pub fn discover_obsidian_vaults(zeno_root: &Path) -> Vec<DiscoveredVault> {
    let home = util::home_dir();
    if home.as_os_str().is_empty() { return vec![]; }
    let appdata = std::env::var("APPDATA").ok();
    let registry = obsidian_registry(&home, appdata.as_deref(), cfg!(target_os = "macos"), cfg!(windows));
    let doc = util::read_json(&registry);
    let Some(vaults) = doc.get("vaults").and_then(serde_json::Value::as_object) else { return vec![]; };
    let norm_root = canonical_or_normalize(zeno_root);
    let mut rows: Vec<(bool, i64, DiscoveredVault)> = vec![];
    let mut seen = std::collections::HashSet::new();
    for entry in vaults.values() {
        let Some(raw) = entry.get("path").and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else { continue; };
        let p = util::expand_home(raw);
        if !p.is_dir() { continue; }
        let canon = canonical_or_normalize(&p);
        if canon == norm_root || canon.starts_with(&norm_root) || norm_root.starts_with(&canon) { continue; }
        let path_str = p.to_string_lossy().into_owned();
        if !seen.insert(canon) { continue; }
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or(&path_str).to_string();
        let open = entry.get("open").and_then(serde_json::Value::as_bool).unwrap_or(false);
        let ts = entry.get("ts").and_then(serde_json::Value::as_i64).unwrap_or(0);
        rows.push((open, ts, DiscoveredVault { name, path: path_str }));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.name.cmp(&b.2.name)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obsidian_registry_per_platform() {
        let home = Path::new("/h");
        assert_eq!(obsidian_registry(home, None, true, false), home.join("Library/Application Support/obsidian/obsidian.json"));
        assert_eq!(obsidian_registry(home, Some("/ad"), false, false), home.join(".config/obsidian/obsidian.json"));
        assert_eq!(obsidian_registry(home, Some("/ad"), false, true), Path::new("/ad").join("obsidian").join("obsidian.json"));
        assert_eq!(obsidian_registry(home, Some(" "), false, true), home.join("AppData").join("Roaming").join("obsidian").join("obsidian.json"));
        assert_eq!(obsidian_registry(home, None, false, true), home.join("AppData").join("Roaming").join("obsidian").join("obsidian.json"));
    }
}
