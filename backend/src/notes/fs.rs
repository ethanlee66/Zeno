//! Safe Obsidian vault filesystem operations: frontmatter parsing/generation, directory traversal,
//! symlink-safe reads, non-overwriting inbox writes, unified diffs and backup-protected approved edits.
use super::config::{self, ALWAYS_EXCLUDED, DomainNotesConfig, MEMORY_VIEW_DIR};
use crate::{domain_guard, todos::Todos, util::{self, Lock, Result}};
use chrono::{DateTime, Local};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const MAX_NOTE_BYTES: u64 = 512 * 1024;
pub const MAX_VAULT_FILES: usize = 5000;
const MAX_WALK_DEPTH: usize = 8;
pub const DEFAULT_READ_CHARS: usize = 12_000;
pub const MAX_READ_CHARS: usize = 32_000;

const URI_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontmatterMeta {
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub date: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NoteEntry {
    pub domain: String,
    pub rel_path: String,
    pub abs_path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub size: u64,
    pub modified_at: String,
    pub modified_sec: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obsidian_uri: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NoteDocument {
    pub domain: String,
    pub path: String,
    pub abs_path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub content: String,
    pub truncated: bool,
    pub size: u64,
    pub modified_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obsidian_uri: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SaveNoteRequest {
    pub domain: String,
    pub title: String,
    pub content: String,
    /// Relative folder inside the vault; for AI writes, enforced to stay within `inbox_subdir`.
    pub subdir: Option<String>,
    pub tags: Vec<String>,
    /// `ask_zeno` | `task_session` | `artifact` | `chat_tool` | `manual`
    pub source_kind: String,
    pub todo_id: Option<String>,
    pub source_ids: Vec<String>,
    /// `owner` (console UI) vs `ai` (MCP / chat tool). AI writes are hard-blocked by `domain_guard`
    /// and restricted to `inbox_subdir` when `allow_ai_write` is true.
    pub actor: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SaveNoteResult {
    pub domain: String,
    pub path: String,
    pub abs_path: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obsidian_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NoteEditPayload {
    pub path: String,
    pub mode: String, // "append" | "replace"
    pub base_hash: String,
    pub content: String,
    pub diff: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obsidian_uri: Option<String>,
}

/// Write lock keyed by the canonical vault root, not the domain: normal spaces may share one vault (and its
/// `Inbox/Zeno/`), so the collision-free filename pick and hash-checked edits must serialize across them.
fn vault_lock(root: &Path, canon_root: &Path) -> Result<Lock> {
    Lock::acquire(root, &format!("notes-vault-{}.lock", util::sha256(canon_root.to_string_lossy().as_bytes(), 16)))
}

/// Builds `obsidian://open?vault=<name>&file=<rel_without_md>`; `rel_path` is relative to `root_dir` and `file=` is
/// relative to the vault base (they differ when `root_dir` is a subfolder of a vault).
pub fn obsidian_uri(cfg: &DomainNotesConfig, rel_path: &str) -> Option<String> {
    let vault = cfg.effective_vault_name()?;
    let rel = rel_path.trim().replace('\\', "/");
    let prefix = cfg.expanded_root().zip(cfg.vault_base())
        .and_then(|(root, base)| root.strip_prefix(&base).ok().map(|p| p.to_string_lossy().replace('\\', "/")))
        .filter(|p| !p.is_empty());
    let no_ext = rel.strip_suffix(".md").unwrap_or(&rel);
    if no_ext.is_empty() { return None; }
    let no_ext = match prefix { Some(p) => format!("{p}/{}", no_ext.trim_start_matches('/')), None => no_ext.to_string() };
    let v = utf8_percent_encode(&vault, URI_ENCODE_SET);
    let f = utf8_percent_encode(&no_ext, URI_ENCODE_SET);
    Some(format!("obsidian://open?vault={v}&file={f}"))
}

fn unquote_yaml(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\''))) {
        t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        t.to_string()
    }
}

fn parse_yaml_list_inline(raw: &str) -> Vec<String> {
    let t = raw.trim();
    let inner = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(t);
    inner.split(',')
        .map(unquote_yaml)
        .map(|s| s.trim_start_matches('#').trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Parses optional YAML frontmatter (`---\n...\n---\n`) and returns `(meta, body_without_frontmatter)`.
pub fn parse_frontmatter(raw: &str) -> (FrontmatterMeta, &str) {
    let normalized_start = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let rest = if let Some(r) = normalized_start.strip_prefix("---\n") { r }
        else if let Some(r) = normalized_start.strip_prefix("---\r\n") { r }
        else { return (FrontmatterMeta::default(), raw); };

    let mut end_offset = None;
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            end_offset = Some((offset, offset + line.len()));
            break;
        }
        offset += line.len();
    }
    let Some((fm_end, body_start)) = end_offset else {
        return (FrontmatterMeta::default(), raw);
    };
    let fm = &rest[..fm_end];
    let body = &rest[body_start..];
    let mut meta = FrontmatterMeta::default();
    let mut list_key: Option<&str> = None;

    for line in fm.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') { continue; }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(k) = list_key {
                let val = unquote_yaml(item).trim_start_matches('#').trim().to_string();
                if !val.is_empty() {
                    match k {
                        "tags" | "tag" => if !meta.tags.contains(&val) { meta.tags.push(val); },
                        "aliases" | "alias" => if !meta.aliases.contains(&val) { meta.aliases.push(val); },
                        _ => {}
                    }
                }
            }
            continue;
        }
        list_key = None;
        let Some((k_raw, v_raw)) = trimmed.split_once(':') else { continue; };
        let k = k_raw.trim().to_ascii_lowercase();
        let v = v_raw.trim();
        match k.as_str() {
            "title" => {
                let u = unquote_yaml(v);
                if !u.is_empty() { meta.title = Some(u); }
            }
            "date" | "created" | "updated" | "created_at" | "updated_at" => {
                let u = unquote_yaml(v);
                if meta.date.is_none() || k.starts_with("updated") {
                    if let Some(m) = util::first(r"(\d{4}-\d{2}-\d{2})", &u) {
                        meta.date = Some(m.groups[1].clone());
                    }
                }
            }
            "tags" | "tag" => {
                if v.is_empty() { list_key = Some("tags"); }
                else {
                    for t in parse_yaml_list_inline(v) {
                        if !meta.tags.contains(&t) { meta.tags.push(t); }
                    }
                }
            }
            "aliases" | "alias" => {
                if v.is_empty() { list_key = Some("aliases"); }
                else {
                    for a in parse_yaml_list_inline(v) {
                        if !meta.aliases.contains(&a) { meta.aliases.push(a); }
                    }
                }
            }
            _ => {}
        }
    }
    (meta, body)
}

/// Validates a vault-relative `.md` path (no `..`, no absolute prefix, no hidden segments).
pub fn validate_rel_path(raw: &str, allow_memory_view: bool) -> Result<String> {
    let cleaned = raw.trim().replace('\\', "/");
    let trimmed = cleaned.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err("笔记路径无效".into());
    }
    let p = Path::new(trimmed);
    if p.is_absolute() { return Err("笔记路径必须是 Vault 内的相对路径".into()); }
    let mut parts = vec![];
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or("笔记路径包含非 UTF-8 字符")?;
                if s.is_empty() || s == "." || s == ".." || s.starts_with('.') {
                    return Err(format!("笔记路径包含非法或隐藏段：{s}"));
                }
                parts.push(s);
            }
            _ => return Err("笔记路径不能包含相对跳转（..）".into()),
        }
    }
    if !allow_memory_view && parts.first().is_some_and(|s| s.eq_ignore_ascii_case(MEMORY_VIEW_DIR)) {
        return Err(format!("禁止修改只读记忆视图目录 {MEMORY_VIEW_DIR}"));
    }
    let mut rel = parts.join("/");
    if !rel.to_ascii_lowercase().ends_with(".md") { rel.push_str(".md"); }
    Ok(rel)
}

fn validate_rel_dir(raw: &str) -> Result<String> {
    let cleaned = raw.trim().replace('\\', "/");
    let trimmed = cleaned.trim_matches('/');
    if trimmed.is_empty() { return Ok(String::new()); }
    if trimmed.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err("子目录包含非法字符".into());
    }
    let p = Path::new(trimmed);
    if p.is_absolute() { return Err("子目录必须是相对路径".into()); }
    let mut parts = vec![];
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or("子目录包含非 UTF-8 字符")?;
                if s.is_empty() || s == "." || s == ".." || s.starts_with('.') {
                    return Err(format!("子目录包含非法或隐藏段：{s}"));
                }
                parts.push(s);
            }
            _ => return Err("子目录不能包含相对跳转（..）".into()),
        }
    }
    if parts.first().is_some_and(|s| s.eq_ignore_ascii_case(MEMORY_VIEW_DIR)) {
        return Err(format!("禁止写入只读记忆视图目录 {MEMORY_VIEW_DIR}"));
    }
    Ok(parts.join("/"))
}

fn require_existing_vault_root(cfg: &DomainNotesConfig, domain: &str) -> Result<PathBuf> {
    let Some(expanded) = cfg.expanded_root() else {
        return Err(format!("域「{domain}」未配置 Obsidian Vault 目录"));
    };
    let meta = fs::symlink_metadata(&expanded)
        .map_err(|_| format!("域「{domain}」的 Vault 目录不存在：{}", expanded.display()))?;
    if !meta.is_dir() && !expanded.is_dir() {
        return Err(format!("域「{domain}」的 Vault 路径不是目录：{}", expanded.display()));
    }
    crate::util::canonicalize(&expanded).map_err(|e| format!("无法访问 Vault 目录：{e}"))
}

fn resolve_existing_note(canon_root: &Path, rel: &str) -> Result<PathBuf> {
    let candidate = canon_root.join(rel);
    let sm = fs::symlink_metadata(&candidate).map_err(|_| format!("笔记不存在：{rel}"))?;
    if sm.file_type().is_symlink() || !sm.is_file() {
        return Err(format!("目标不是普通 Markdown 文件：{rel}"));
    }
    let canon = crate::util::canonicalize(&candidate).map_err(|_| format!("无法读取笔记：{rel}"))?;
    if !canon.starts_with(canon_root) {
        return Err("笔记路径越界（拒绝符号链接逃逸）".into());
    }
    Ok(canon)
}

fn ensure_dir_inside_vault(canon_root: &Path, rel_dir: &str) -> Result<PathBuf> {
    if rel_dir.is_empty() { return Ok(canon_root.to_path_buf()); }
    let mut cur = canon_root.to_path_buf();
    for seg in rel_dir.split('/').filter(|s| !s.is_empty()) {
        cur.push(seg);
        if let Ok(sm) = fs::symlink_metadata(&cur) {
            if sm.file_type().is_symlink() || !sm.is_dir() {
                return Err(format!("目录段不是普通目录：{rel_dir}"));
            }
        } else {
            fs::create_dir(&cur).map_err(|e| format!("创建目录失败（{rel_dir}）：{e}"))?;
        }
        let canon = crate::util::canonicalize(&cur).map_err(|e| format!("校验目录失败：{e}"))?;
        if !canon.starts_with(canon_root) {
            return Err("目标目录超出 Vault 范围".into());
        }
    }
    Ok(cur)
}

fn should_skip_dir(rel_dir: &str, name: &str, exclude_dirs: &[String]) -> bool {
    if name.starts_with('.') { return true; }
    if ALWAYS_EXCLUDED.iter().any(|ex| name.eq_ignore_ascii_case(ex)) { return true; }
    let rel_l = rel_dir.to_ascii_lowercase();
    let name_l = name.to_ascii_lowercase();
    exclude_dirs.iter().any(|ex| {
        let ex_l = ex.trim().trim_matches('/').to_ascii_lowercase();
        !ex_l.is_empty() && (rel_l == ex_l || name_l == ex_l || rel_l.starts_with(&format!("{ex_l}/")))
    })
}

fn format_mtime(mtime_sec: i64) -> String {
    DateTime::from_timestamp(mtime_sec, 0)
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// Walks a domain's vault safely and returns `(abs_path, rel_path, mtime_sec, size)` for up to `MAX_VAULT_FILES`.
pub fn walk_vault_md(canon_root: &Path, exclude_dirs: &[String]) -> Vec<(PathBuf, String, i64, u64)> {
    let mut out = vec![];
    fn walk(
        dir: &Path, rel_prefix: &str, depth: usize,
        exclude_dirs: &[String], out: &mut Vec<(PathBuf, String, i64, u64)>,
    ) {
        if depth > MAX_WALK_DEPTH || out.len() >= MAX_VAULT_FILES { return; }
        let Ok(rd) = fs::read_dir(dir) else { return; };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if out.len() >= MAX_VAULT_FILES { break; }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else { continue; };
            if meta.file_type().is_symlink() { continue; }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue; };
            let rel = if rel_prefix.is_empty() { name.clone() } else { format!("{rel_prefix}/{name}") };
            if meta.is_dir() {
                if !should_skip_dir(&rel, &name, exclude_dirs) {
                    walk(&path, &rel, depth + 1, exclude_dirs, out);
                }
            } else if meta.is_file() && !name.starts_with('.') && name.to_ascii_lowercase().ends_with(".md") && meta.len() <= MAX_NOTE_BYTES {
                let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
                out.push((path, rel, mtime, meta.len()));
            }
        }
    }
    walk(canon_root, "", 0, exclude_dirs, &mut out);
    out
}

/// Lists markdown notes in one domain's vault, newest first, optionally filtered by substring query.
pub fn list_notes(root: &Path, domain: &str, query: Option<&str>, limit: usize) -> Result<Vec<NoteEntry>> {
    let Some((dom, cfg)) = config::for_domain(root, domain)? else { return Ok(vec![]); };
    let Ok(canon_root) = require_existing_vault_root(&cfg, &dom) else { return Ok(vec![]); };
    let mut raw = walk_vault_md(&canon_root, &cfg.exclude_dirs);
    raw.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    let needle = query.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
    let cap = limit.clamp(1, 200);
    let mut out = vec![];
    for (abs, rel, mtime, size) in raw {
        let stem = abs.file_stem().and_then(|s| s.to_str()).unwrap_or(&rel).to_string();
        // Fast path: peek first 2KB for frontmatter title/tags without reading huge files.
        let head = read_head(&abs, 2048);
        let (fm, _) = parse_frontmatter(&head);
        let title = fm.title.unwrap_or(stem);
        if let Some(ref q) = needle {
            let hay = format!("{} {} {}", rel, title, fm.tags.join(" ")).to_lowercase();
            if !hay.contains(q) { continue; }
        }
        out.push(NoteEntry {
            domain: dom.clone(),
            obsidian_uri: obsidian_uri(&cfg, &rel),
            rel_path: rel,
            abs_path: abs.to_string_lossy().into_owned(),
            title,
            tags: fm.tags,
            size,
            modified_at: format_mtime(mtime),
            modified_sec: mtime,
        });
        if out.len() >= cap { break; }
    }
    Ok(out)
}

fn read_head(path: &Path, max_bytes: usize) -> String {
    use std::io::Read;
    let Ok(mut f) = fs::File::open(path) else { return String::new(); };
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Reads a single note safely within a domain's vault, redacting secrets and clipping to `max_chars`.
pub fn read_note(root: &Path, domain: &str, rel_path: &str, max_chars: usize) -> Result<NoteDocument> {
    let Some((dom, cfg)) = config::for_domain(root, domain)? else {
        return Err(format!("域「{domain}」未启用 Obsidian 笔记"));
    };
    let canon_root = require_existing_vault_root(&cfg, &dom)?;
    let rel = validate_rel_path(rel_path, true)?;
    let abs = resolve_existing_note(&canon_root, &rel)?;
    let meta = fs::metadata(&abs).map_err(|e| format!("读取笔记失败：{e}"))?;
    if meta.len() > MAX_NOTE_BYTES {
        return Err(format!("笔记过大（{} KB，上限 {} KB）", meta.len() / 1024, MAX_NOTE_BYTES / 1024));
    }
    let raw = util::read_text(&abs)?;
    let (fm, _) = parse_frontmatter(&raw);
    let stem = abs.file_stem().and_then(|s| s.to_str()).unwrap_or(&rel).to_string();
    let title = fm.title.unwrap_or(stem);
    let redacted = util::redact_secret_patterns(&raw);
    let budget = max_chars.clamp(500, MAX_READ_CHARS);
    let truncated = redacted.chars().count() > budget;
    let content = if truncated { util::clip(&redacted, budget) } else { redacted };
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    Ok(NoteDocument {
        domain: dom,
        obsidian_uri: obsidian_uri(&cfg, &rel),
        path: rel,
        abs_path: abs.to_string_lossy().into_owned(),
        title,
        tags: fm.tags,
        content,
        truncated,
        size: meta.len(),
        modified_at: format_mtime(mtime),
    })
}

/// Safe filename stem keeping CJK & ASCII letters/digits, stripping path/control chars, prefixed with today's date.
pub fn note_filename_stem(title: &str) -> String {
    let clean = util::clean(title);
    let mut slug = String::new();
    let mut prev_dash = false;
    for c in clean.chars() {
        let bad = matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']') || c.is_control();
        if bad || c.is_whitespace() {
            if !prev_dash && !slug.is_empty() { slug.push('-'); prev_dash = true; }
        } else {
            slug.push(c);
            prev_dash = false;
        }
        if slug.chars().count() >= 56 { break; }
    }
    let stem = slug.trim_matches(|c| c == '-' || c == '.').to_string();
    let stem = if stem.is_empty() { "note".to_string() } else { stem };
    if util::is_match(r"^\d{4}-\d{2}-\d{2}(?:[-_ ]|$)", &stem) {
        stem
    } else {
        format!("{}-{stem}", Local::now().format("%Y-%m-%d"))
    }
}

fn yaml_quote(raw: &str) -> String {
    let flat: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let escaped = flat.trim().replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn build_note_markdown(req: &SaveNoteRequest, domain: &str, title: &str, body: &str) -> String {
    let trimmed_body = body.trim();
    // If body already begins with YAML frontmatter, preserve it as-is.
    if trimmed_body.starts_with("---\n") || trimmed_body.starts_with("---\r\n") {
        return format!("{trimmed_body}\n");
    }
    let now = util::iso_now();
    let mut tags: BTreeSet<String> = req.tags.iter()
        .map(|t| t.trim().trim_start_matches('#').to_string())
        .filter(|t| !t.is_empty() && t.len() <= 48 && !t.bytes().any(|b| b.is_ascii_control()))
        .collect();
    if tags.is_empty() { tags.insert("zeno/draft".into()); }

    let mut fm = vec![
        "---".to_string(),
        format!("title: {}", yaml_quote(title)),
        format!("domain: {domain}"),
        format!("created: {now}"),
        "created_by: zeno".to_string(),
    ];
    if !req.source_kind.trim().is_empty() {
        fm.push(format!("source_kind: {}", req.source_kind.trim()));
    }
    if let Some(tid) = req.todo_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        fm.push(format!("todo_id: {}", yaml_quote(tid)));
    }
    let sids: Vec<String> = req.source_ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).take(10).map(yaml_quote).collect();
    if !sids.is_empty() {
        fm.push(format!("source_ids: [{}]", sids.join(", ")));
    }
    let tag_list: Vec<String> = tags.into_iter().map(|t| yaml_quote(&t)).collect();
    fm.push(format!("tags: [{}]", tag_list.join(", ")));
    fm.push("---".to_string());
    format!("{}\n\n# {title}\n\n{trimmed_body}\n", fm.join("\n"))
}

/// Domain-guard hits on owner text become warnings; a guard that cannot run refuses the save (fail closed).
fn guard_warnings(root: &Path, domain: &str, texts: &[&str]) -> Result<Vec<String>> {
    let hits = domain_guard::check(root, domain, texts)?;
    let reg = Todos::new(root).registry().ok();
    Ok(hits.iter().map(|h| {
        let label = reg.as_ref()
            .and_then(|r| r.domains.iter().find(|d| d.id == h.domain))
            .map_or(h.domain.as_str(), |d| d.label.as_str());
        format!("内容含「{label}」域的标识「{}」，已按主人保存写入；请确认没有串域", h.term)
    }).collect())
}

/// Saves a **new** Markdown note into the domain's vault. Never overwrites an existing file
/// (appends `-2`, `-3`, ... on collision). AI calls are hard-gated by `allow_ai_write`,
/// `inbox_subdir` confinement, and `domain_guard::enforce`.
pub fn save_new_note(root: &Path, req: SaveNoteRequest) -> Result<SaveNoteResult> {
    let Some((dom, cfg)) = config::for_domain(root, &req.domain)? else {
        return Err(format!("域「{}」未启用 Obsidian 笔记，请先在「设置 → 数据源 → Obsidian 笔记库」中配置 Vault 目录", req.domain));
    };
    let is_ai = req.actor != "owner";
    if is_ai && !cfg.allow_ai_write {
        return Err(format!("域「{dom}」已关闭 AI 自动写笔记草稿"));
    }
    let title = util::clean(&util::redact_secret_patterns(&req.title));
    if title.is_empty() { return Err("笔记标题不能为空".into()); }
    let body = util::redact_secret_patterns(&req.content);
    if body.trim().is_empty() { return Err("笔记正文不能为空".into()); }

    let warnings = if is_ai {
        domain_guard::enforce(root, "notes_save", &dom, &[&title, &body])?;
        vec![]
    } else {
        guard_warnings(root, &dom, &[&title, &body])?
    };

    let inbox = cfg.clean_inbox_subdir();
    let target_dir_rel = match req.subdir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => inbox.clone(),
        Some(sub) => {
            let clean = validate_rel_dir(sub)?;
            if is_ai {
                // AI new notes always stay under `inbox_subdir`.
                if clean == inbox || clean.starts_with(&format!("{inbox}/")) { clean }
                else if clean.is_empty() { inbox.clone() }
                else { format!("{inbox}/{clean}") }
            } else if clean.is_empty() {
                inbox.clone()
            } else {
                clean
            }
        }
    };

    let canon_root = require_existing_vault_root(&cfg, &dom)?;
    let _lock = vault_lock(root, &canon_root)?;
    let dir_abs = ensure_dir_inside_vault(&canon_root, &target_dir_rel)?;

    let stem = note_filename_stem(&title);
    let mut chosen_name = format!("{stem}.md");
    for n in 2..=999 {
        if !dir_abs.join(&chosen_name).exists() { break; }
        chosen_name = format!("{stem}-{n}.md");
    }
    let file_abs = dir_abs.join(&chosen_name);
    if file_abs.exists() {
        return Err("同名笔记过多，请换一个标题".into());
    }
    let rel_path = if target_dir_rel.is_empty() { chosen_name } else { format!("{target_dir_rel}/{chosen_name}") };
    let markdown = build_note_markdown(&req, &dom, &title, &body);
    util::atomic_write(&file_abs, markdown.as_bytes())?;

    Ok(SaveNoteResult {
        obsidian_uri: obsidian_uri(&cfg, &rel_path),
        domain: dom,
        path: rel_path,
        abs_path: file_abs.to_string_lossy().into_owned(),
        title,
        warnings,
    })
}

/// Computes a compact unified diff between `before` and `after` (with 3 lines of context) for human review.
pub fn compute_unified_diff(path: &str, before: &str, after: &str) -> String {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    // Bounded LCS for normal note sizes; fall back to full replace preview for very large files.
    let ops: Vec<(char, &str)> = if a.len().saturating_mul(b.len()) <= 400_000 {
        let (m, n) = (a.len(), b.len());
        let mut dp = vec![vec![0u32; n + 1]; m + 1];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
            }
        }
        let (mut i, mut j, mut out) = (0, 0, vec![]);
        while i < m && j < n {
            if a[i] == b[j] { out.push((' ', a[i])); i += 1; j += 1; }
            else if dp[i + 1][j] >= dp[i][j + 1] { out.push(('-', a[i])); i += 1; }
            else { out.push(('+', b[j])); j += 1; }
        }
        while i < m { out.push(('-', a[i])); i += 1; }
        while j < n { out.push(('+', b[j])); j += 1; }
        out
    } else {
        a.iter().map(|l| ('-', *l)).chain(b.iter().map(|l| ('+', *l))).collect()
    };

    let changed: Vec<usize> = ops.iter().enumerate().filter(|(_, (k, _))| *k != ' ').map(|(i, _)| i).collect();
    if changed.is_empty() { return format!("--- a/{path}\n+++ b/{path}\n（无实质变更）"); }

    const CTX: usize = 3;
    let mut keep = vec![false; ops.len()];
    for idx in changed {
        let start = idx.saturating_sub(CTX);
        let end = (idx + CTX + 1).min(ops.len());
        for slot in &mut keep[start..end] { *slot = true; }
    }

    let mut lines = vec![format!("--- a/{path}"), format!("+++ b/{path}")];
    let mut in_hunk = false;
    let mut shown = 0usize;
    for (idx, (tag, text)) in ops.into_iter().enumerate() {
        if !keep[idx] {
            if in_hunk { lines.push("@@ ... @@".into()); in_hunk = false; }
            continue;
        }
        in_hunk = true;
        lines.push(format!("{tag}{text}"));
        shown += 1;
        if shown >= 160 {
            lines.push("…（diff 过长已截断）".into());
            break;
        }
    }
    lines.join("\n")
}

/// Validates and prepares an edit proposal (`append` or `replace`) against an existing note in a domain vault.
pub fn prepare_edit_payload(root: &Path, domain: &str, rel_path: &str, mode: &str, content: &str) -> Result<(String, NoteEditPayload)> {
    let Some((dom, cfg)) = config::for_domain(root, domain)? else {
        return Err(format!("域「{domain}」未启用 Obsidian 笔记"));
    };
    if !cfg.allow_ai_write {
        return Err(format!("域「{dom}」已关闭 AI 写笔记"));
    }
    let mode_norm = match mode.trim().to_ascii_lowercase().as_str() {
        "append" => "append",
        "replace" => "replace",
        other => return Err(format!("不支持的编辑模式：{other}（可选 append / replace）")),
    };
    let clean_content = util::redact_secret_patterns(content);
    if clean_content.trim().is_empty() { return Err("修改内容不能为空".into()); }
    domain_guard::enforce(root, "notes_edit_propose", &dom, &[&clean_content])?;

    let canon_root = require_existing_vault_root(&cfg, &dom)?;
    let rel = validate_rel_path(rel_path, false)?;
    let abs = resolve_existing_note(&canon_root, &rel)?;
    let before = util::read_text(&abs)?;
    let base_hash = util::sha256(before.as_bytes(), 24);
    let after = apply_edit_text(&before, mode_norm, &clean_content);
    if after == before { return Err("修改后内容与原笔记完全一致，无需提议".into()); }
    let diff = compute_unified_diff(&rel, &before, &after);
    Ok((dom, NoteEditPayload {
        obsidian_uri: obsidian_uri(&cfg, &rel),
        path: rel,
        mode: mode_norm.into(),
        base_hash,
        content: clean_content,
        diff,
    }))
}

fn apply_edit_text(before: &str, mode: &str, content: &str) -> String {
    if mode == "append" {
        if before.trim().is_empty() {
            format!("{}\n", content.trim())
        } else {
            format!("{}\n\n{}\n", before.trim_end(), content.trim())
        }
    } else {
        format!("{}\n", content.trim_end())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteEditError {
    Stale(String),
    Other(String),
}
impl From<String> for NoteEditError {
    fn from(s: String) -> Self { Self::Other(s) }
}

/// Applies an owner-approved `KIND_NOTE_EDIT` proposal payload: checks `base_hash`, backs up original, writes atomically.
pub fn apply_approved_edit(root: &Path, domain: &str, payload: &Value) -> std::result::Result<String, NoteEditError> {
    let edit: NoteEditPayload = serde_json::from_value(payload.clone())
        .map_err(|e| NoteEditError::Other(format!("笔记修改载荷无效：{e}")))?;
    let Some((dom, cfg)) = config::for_domain(root, domain)? else {
        return Err(NoteEditError::Other(format!("域「{domain}」未启用 Obsidian 笔记")));
    };
    let clean_content = util::redact_secret_patterns(&edit.content);
    domain_guard::enforce(root, "notes_edit_apply", &dom, &[&clean_content])?;
    let canon_root = require_existing_vault_root(&cfg, &dom)?;
    let rel = validate_rel_path(&edit.path, false)?;

    let _lock = vault_lock(root, &canon_root)?;
    let abs = resolve_existing_note(&canon_root, &rel)?;
    let current = util::read_text(&abs)?;
    let cur_hash = util::sha256(current.as_bytes(), 24);
    if cur_hash != edit.base_hash {
        return Err(NoteEditError::Stale(format!("笔记「{rel}」自提案创建后已被修改，为避免覆盖你的改动已取消写入，请重新生成提案")));
    }
    let backup_label: String = format!("note-edit-{dom}-{rel}")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') { c } else { '-' })
        .collect();
    util::backup(root, &backup_label, current.as_bytes())?;

    let after = apply_edit_text(&current, &edit.mode, &clean_content);
    util::atomic_write(&abs, after.as_bytes())?;
    Ok(rel)
}

/// Helper for exporting a task session's `DELIVERY.md` (+ optional markdown deliverables) into the domain's Obsidian vault.
pub fn export_task_delivery(
    root: &Path, domain: &str, proposal_id: &str, subdir: Option<String>, tags: Vec<String>, include_files: bool,
) -> Result<Value> {
    let Some((dom, _)) = config::for_domain(root, domain)? else {
        return Err(format!("域「{domain}」未启用 Obsidian 笔记"));
    };
    let Some(prop) = crate::proposals::read_proposal(root, &dom, proposal_id)? else {
        return Err("任务会话卡片不存在".into());
    };
    let title = prop.payload.title.clone();
    let todo_id = prop.todo_id.clone().unwrap_or_default();
    let source_ids: Vec<String> = prop.source_ids.iter().filter(|s| !s.trim().is_empty()).cloned().collect();

    // Prefer archived DELIVERY.md, falling back to the todo's latest task_delivery artifact.
    let delivery_md_path = root.join("state/deliverables").join(&dom).join(proposal_id).join("DELIVERY.md");
    let mut main_body = if delivery_md_path.is_file() {
        util::read_text(&delivery_md_path).unwrap_or_default()
    } else {
        String::new()
    };
    if main_body.trim().is_empty() && !todo_id.is_empty() {
        if let Ok(Some(art)) = crate::artifacts::get(root, &dom, &todo_id) {
            if let Some(run) = art.runs.iter().rev().find(|r| r.kind == "task_delivery") {
                main_body = run.markdown.clone();
            }
        }
    }
    if main_body.trim().is_empty() {
        return Err("该任务尚未产出可导出的交付说明（DELIVERY.md）".into());
    }

    let mut extra_saved = vec![];
    let mut warnings = vec![];
    let mut main_tags = tags.clone();
    if main_tags.is_empty() { main_tags.push("zeno/delivery".into()); }

    if include_files {
        let files = prop.receipt.as_ref()
            .and_then(|r| r.delivery.as_ref())
            .map(|d| d.files.clone())
            .unwrap_or_default();
        let mut links = vec![];
        for f in files {
            if !f.stored || !f.name.to_ascii_lowercase().ends_with(".md") || f.index == 0 { continue; }
            if let Ok(served) = crate::task_session::serve_path(root, &format!("{dom}/{proposal_id}/{}", f.index)) {
                let text = String::from_utf8_lossy(&served.bytes).into_owned();
                let stem = Path::new(&f.name).file_stem().and_then(|s| s.to_str()).unwrap_or(&f.name);
                let res = save_new_note(root, SaveNoteRequest {
                    domain: dom.clone(),
                    title: format!("{title} · {stem}"),
                    content: text,
                    subdir: subdir.clone(),
                    tags: main_tags.clone(),
                    source_kind: "task_session".into(),
                    todo_id: (!todo_id.is_empty()).then(|| todo_id.clone()),
                    source_ids: source_ids.clone(),
                    actor: "owner".into(),
                })?;
                let wikilink = res.path.strip_suffix(".md").unwrap_or(&res.path);
                links.push(format!("- [[{wikilink}]] (`{}`)", f.name));
                warnings.extend(res.warnings);
                extra_saved.push(json!({"path": res.path, "obsidian_uri": res.obsidian_uri}));
            }
        }
        if !links.is_empty() {
            main_body = format!("{}\n\n## 已导出的交付文档\n\n{}\n", main_body.trim_end(), links.join("\n"));
        }
    }

    let saved = save_new_note(root, SaveNoteRequest {
        domain: dom,
        title: if title.trim().is_empty() { format!("任务交付-{proposal_id}") } else { title },
        content: main_body,
        subdir,
        tags: main_tags,
        source_kind: "task_session".into(),
        todo_id: (!todo_id.is_empty()).then_some(todo_id),
        source_ids,
        actor: "owner".into(),
    })?;
    warnings.extend(saved.warnings);

    Ok(json!({
        "ok": true,
        "domain": saved.domain,
        "path": saved.path,
        "abs_path": saved.abs_path,
        "title": saved.title,
        "obsidian_uri": saved.obsidian_uri,
        "extra_saved": extra_saved,
        "warnings": warnings,
    }))
}
