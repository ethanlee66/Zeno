//! Task sessions (`docs/design/task-sessions.md` §1–§2): the workspace kind of a session card, its acceptance
//! checklist, input materials copied into a per-card session directory at approval, the unified session prompt and
//! the deliverable archive built at harvest (`state/deliverables/<domain>/<proposal_id>/`).
//!
//! Cards drafted before task sessions (`task_session_version == 0`) keep their baked prompt and the legacy shared
//! scratch directory; everything here only applies to version ≥ 1.
use crate::{
    brain::providers,
    chat_attachments,
    i18n::{self, Locale},
    prompts,
    untrusted::{self, BEGIN, END},
    util::{self, Result, clip},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const WORKTREE: &str = "worktree";
pub const REPO: &str = "repo";
pub const SESSION_DIR: &str = "session_dir";
/// Payload version written by this module (0 = drafted before task sessions).
pub const VERSION: u32 = 1;

pub const MAX_ACCEPTANCE: usize = 7;
const ACCEPTANCE_CHARS: usize = 199;
pub const INPUT_FILE_MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_DELIVERY_FILES: usize = 50;
const MAX_LISTED_FILES: usize = 300;
const MAX_WALK_DEPTH: usize = 4;
const DELIVERY_MD_MAX_BYTES: u64 = 2 * 1024 * 1024;
const SECRET_SCAN_MAX_BYTES: u64 = 1024 * 1024;
const NAME_MAX_CHARS: usize = 100;

pub const INPUTS_DIR: &str = "inputs";
pub const DELIVERABLES_DIR: &str = "deliverables";
pub const DELIVERY_MD: &str = "DELIVERY.md";
const ARCHIVE_DIR: &str = "state/deliverables";
/// Accepted spellings of the reply-draft section heading in `DELIVERY.md` (both locales, case-insensitive).
const REPLY_HEADINGS: &[&str] = &["回复草稿", "reply draft"];

pub const INPUT_CHAT: &str = "chat_attachment";
pub const INPUT_LOCAL: &str = "local_file";
/// A collected attachment of a source message (`state/attachments/<card domain>/…`, design §11).
pub const INPUT_SOURCE: &str = "source_attachment";
/// A file of another card of the same task group. Only on the review cards of old groups; never resolved any more.
pub const INPUT_GROUP: &str = "group_deliverable";

/// One input material of a card: an Ask Zeno upload (`session` + `id`), a file on the owner's machine (`path`) or
/// a collected source-message attachment (`source_id` + `attachment_id`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct InputRef {
    /// `chat_attachment` | `local_file`
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// Display name (also the base of the file name under `inputs/`).
    pub name: String,
    pub size: u64,
    /// `source_attachment`: the message id (`mail:` / `om_` / `wx3:` / `wx4:`) and the file's sha256.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub attachment_id: String,
    /// `source_attachment`: `mail` | `feishu` | `wechat` (derived from `source_id`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_kind: String,
    /// Added automatically from the todo's source messages (owner can remove it).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// Third-party file from a message (always true for `source_attachment`); shown separately at approval.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub third_party: bool,
    /// `group_deliverable`: the task group, the child card whose archive holds the file and its manifest index
    /// (`attachment_id` then carries the manifest sha256, verified again when copied).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proposal: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub index: usize,
    /// `group_deliverable` from a child card of another domain of the same group (design §14): shown as a badge at
    /// approval; `source_domain` is that child's domain.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cross_domain: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_domain: String,
}
fn is_zero(n: &usize) -> bool { *n == 0 }

impl InputRef {
    pub fn same_source(&self, o: &InputRef) -> bool {
        if self.kind == INPUT_GROUP { return o.kind == INPUT_GROUP && self.group == o.group && self.proposal == o.proposal && self.index == o.index; }
        self.kind == o.kind && self.session == o.session && self.id == o.id && self.path == o.path && self.source_id == o.source_id && self.attachment_id == o.attachment_id
    }
    pub fn source_attachment(source_id: &str, attachment_id: &str) -> Self {
        Self { kind: INPUT_SOURCE.into(), source_id: source_id.trim().into(), attachment_id: attachment_id.trim().into(), ..Default::default() }
    }
}

/// A source-message attachment of a card that is not an input (yet): `pending_pick` (ambiguous match: the owner
/// picks one candidate at approval) or `unavailable` (with a reason). Display only; never copied.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AttachmentNote {
    /// Stable key (approval picks reference it).
    pub key: String,
    pub source_id: String,
    pub source_kind: String,
    pub name: String,
    pub size: u64,
    /// `pending_pick` | `unavailable`
    pub status: String,
    /// Unavailable: `too_large` | `over_limit` | `not_found` | `unsupported` | `redaction_mode` | `expired`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<crate::attachments::Candidate>,
}
pub const NOTE_PENDING: &str = "pending_pick";
pub const NOTE_UNAVAILABLE: &str = "unavailable";

/// One archived (or listed-only) file of a session's `deliverables/`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DeliveryFile {
    /// 1-based position in the manifest; the download API only accepts this.
    pub index: usize,
    /// Path relative to `deliverables/`.
    pub name: String,
    pub size: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    /// `false` ⇒ over the file / size cap: listed, not copied (not downloadable).
    pub stored: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub suspected_secret: bool,
}

/// Harvest result of a session-directory card, stored on the receipt (`receipt.delivery`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TaskDelivery {
    /// Whether the session wrote `DELIVERY.md` (missing ⇒ "not delivered as agreed").
    pub delivery_md: bool,
    pub files: Vec<DeliveryFile>,
    pub stored_bytes: u64,
    /// Files listed but not archived (over 50 files or the size cap).
    pub overflow: usize,
    /// Symlinks, devices, hidden and other non-regular entries that were skipped.
    pub ignored: usize,
    pub archived_at: String,
    /// Manifest version: 0 = first harvest, +1 per re-archive after a rework round. Files are replaced; earlier
    /// manifests stay in the archive as `manifest.r<N>.json` for audit.
    pub round: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_draft_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_draft_error: Option<String>,
}

/// `config/events.json` → `coding_loop.general` size caps (parsed by `verify::config`; the section may be absent).
#[derive(Clone, Copy, Debug)]
pub struct Limits { pub max_delivery_mb: u64 }
impl Limits {
    pub fn delivery_bytes(&self) -> u64 { self.max_delivery_mb * 1024 * 1024 }
}
pub fn limits(root: &Path) -> Limits {
    let g = crate::verify::config::load(root).general;
    Limits { max_delivery_mb: g.max_delivery_mb }
}

pub fn normalize_kind(raw: &str) -> Option<&'static str> {
    match raw.trim() { "worktree" => Some(WORKTREE), "repo" => Some(REPO), "session_dir" => Some(SESSION_DIR), _ => None }
}

/// Kind of a card that has no stored `workspace_kind` (design §1: `repo.is_git && use_worktree`).
pub fn derive_kind(repo_path: &str, use_worktree: bool) -> &'static str {
    if use_worktree { WORKTREE } else if !repo_path.trim().is_empty() && Path::new(repo_path).join(".git").exists() { REPO } else { SESSION_DIR }
}

fn strip_bullet(s: &str) -> &str {
    let mut t = s.trim();
    for p in ["- [ ]", "- [x]", "- [X]", "[ ]", "[x]", "-", "*", "•", "·"] {
        if let Some(rest) = t.strip_prefix(p) { t = rest.trim_start(); break; }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits <= 2 && let Some(rest) = t[digits..].strip_prefix(['.', '、', ')', '）']) { t = rest.trim_start(); }
    t
}

/// 0–7 checkable statements, each one cleaned line ≤ 200 chars (array, or a newline-separated string).
pub fn clean_acceptance(v: &Value) -> Vec<String> {
    let raw: Vec<String> = match v {
        Value::Array(a) => a.iter().map(util::s).collect(),
        Value::String(s) => s.lines().map(str::to_string).collect(),
        _ => vec![],
    };
    clean_acceptance_list(&raw)
}
pub fn clean_acceptance_list(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for item in raw {
        let flat = util::clean(item);
        let t = untrusted::line(&providers::redact_secrets(strip_bullet(&flat)), ACCEPTANCE_CHARS);
        if t.is_empty() || out.contains(&t) { continue; }
        out.push(t);
        if out.len() >= MAX_ACCEPTANCE { break; }
    }
    out
}

/// Parses `inputs: [{kind?, session?, id?, path?}]`. Local paths are owner-only (`allow_local`); agents may only
/// reference chat uploads.
pub fn parse_inputs(v: &Value, allow_local: bool) -> Result<Vec<InputRef>> {
    let Some(items) = v.as_array() else { return if v.is_null() { Ok(vec![]) } else { Err("inputs 必须是数组".into()) } };
    items.iter().map(|it| {
        let field = |k: &str| util::s(&it[k]).trim().to_string();
        let (session, id, path) = (field("session"), field("id"), field("path"));
        let (source_id, attachment_id) = (field("source_id"), field("attachment_id"));
        let kind = match field("kind").as_str() {
            "" if !source_id.is_empty() => INPUT_SOURCE.to_string(),
            "" if !path.is_empty() => INPUT_LOCAL.to_string(),
            "" => INPUT_CHAT.to_string(),
            k => k.to_string(),
        };
        match kind.as_str() {
            INPUT_CHAT if !session.is_empty() && !id.is_empty() => Ok(InputRef { kind, session, id, ..Default::default() }),
            INPUT_LOCAL if !allow_local => Err("只有主人可在卡片上添加本机文件".into()),
            INPUT_LOCAL if !path.is_empty() => Ok(InputRef { kind, path, ..Default::default() }),
            INPUT_SOURCE if crate::attachments::kind_of(&source_id).is_some() && crate::attachments::valid_attachment_id(&attachment_id) => Ok(InputRef::source_attachment(&source_id, &attachment_id)),
            INPUT_SOURCE => Err("来源附件缺少有效的 source_id / attachment_id".into()),
            INPUT_CHAT | INPUT_LOCAL => Err("输入材料缺少 session/id 或 path".into()),
            other => Err(format!("输入材料类型无效：{other}")),
        }
    }).collect()
}

/// Chat uploads of `session` referenced by id or by file name (what the chat model sees).
pub fn chat_refs(root: &Path, session: &str, wanted: &[String]) -> Result<Vec<InputRef>> {
    let dir = chat_attachments::session_dir(root, session);
    let mut out: Vec<InputRef> = vec![];
    for w in wanted.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        let hit = if chat_attachments::valid_id(w) { chat_attachments::lookup(root, session, w) } else {
            fs::read_dir(&dir).into_iter().flatten().flatten()
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| chat_attachments::valid_id(n))
                .filter_map(|n| chat_attachments::lookup(root, session, &n))
                .find(|a| a.meta.name == w)
        };
        let att = hit.ok_or_else(|| format!("本会话中找不到附件「{}」", untrusted::line(w, 60)))?;
        let r = InputRef { kind: INPUT_CHAT.into(), session: session.into(), id: att.meta.id, ..Default::default() };
        if !out.iter().any(|x| x.same_source(&r)) { out.push(r); }
    }
    Ok(out)
}

fn resolve_chat(root: &Path, domain: &str, session: &str, id: &str) -> Result<(InputRef, PathBuf)> {
    const NO_WORKSPACE: &str = "附件所在的话题不属于单一工作区，不能直接带入；请在子话题或待办的会话里上传";
    if !crate::chat::valid_session_id(session) { return Err("附件所属会话无效".into()); }
    if session == crate::chat::MAIN_SESSION_ID { return Err(NO_WORKSPACE.into()); }
    let sess = crate::chat::read_session(root, session)?.ok_or("附件所属会话不存在")?;
    if sess.domain == "all" { return Err(NO_WORKSPACE.into()); }
    if sess.domain != domain { return Err("附件来自其他域的会话，已拦截串域".into()); }
    let att = chat_attachments::lookup(root, session, id).ok_or("附件不存在或已过期，请重新上传")?;
    if att.meta.size > INPUT_FILE_MAX_BYTES { return Err(format!("附件「{}」超过 20 MB 上限", att.meta.name)); }
    Ok((InputRef { kind: INPUT_CHAT.into(), session: session.into(), id: id.into(), name: att.meta.name, size: att.meta.size, ..Default::default() }, att.path))
}

fn resolve_local(root: &Path, raw: &str) -> Result<(InputRef, PathBuf)> {
    let p = util::expand(raw.trim());
    if !p.is_absolute() { return Err("本机文件必须是绝对路径".into()); }
    let md = fs::symlink_metadata(&p).map_err(|_| format!("本机文件不存在：{}", p.display()))?;
    if md.file_type().is_symlink() { return Err(format!("不支持符号链接：{}", p.display())); }
    if !md.is_file() { return Err(format!("只能添加普通文件：{}", p.display())); }
    if md.len() > INPUT_FILE_MAX_BYTES { return Err(format!("文件超过 20 MB 上限：{}", p.display())); }
    // Zeno's own data root holds every domain's inbox / todos / memory: never an input source.
    if let (Ok(c), Ok(rc)) = (util::canonicalize(&p), util::canonicalize(root)) && c.starts_with(&rc) {
        return Err("不能从 Zeno 数据目录添加文件".into());
    }
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((InputRef { kind: INPUT_LOCAL.into(), path: p.to_string_lossy().into_owned(), name, size: md.len(), ..Default::default() }, p))
}

/// A collected source-message attachment (or owner-uploaded Todo workbench file `upload:<todo_id>`): only from
/// `state/attachments/<card domain>/` (the store is per domain), regular file, ≤ 20 MB.
fn resolve_source(root: &Path, domain: &str, r: &InputRef) -> Result<(InputRef, PathBuf)> {
    let is_owner_upload = r.source_id.trim().starts_with("upload:");
    if !is_owner_upload && crate::attachments::collection_blocked(root) {
        return Err("脱敏模式下不带入来源消息附件，请移除后再批准".into());
    }
    let (meta, path) = crate::attachments::lookup(root, domain, &r.source_id, &r.attachment_id)
        .ok_or("来源附件不存在、已过期或属于其他域")?;
    if meta.size > INPUT_FILE_MAX_BYTES { return Err(format!("附件「{}」超过 20 MB 上限", meta.original_name)); }
    let third_party = meta.source_kind != crate::attachments::KIND_UPLOAD;
    Ok((InputRef {
        kind: INPUT_SOURCE.into(), source_id: meta.source_id, attachment_id: meta.sha256, source_kind: meta.source_kind,
        name: meta.original_name, size: meta.size, auto: r.auto && third_party, third_party, ..Default::default()
    }, path))
}

fn source_of(root: &Path, domain: &str, r: &InputRef) -> Result<(InputRef, PathBuf)> {
    match r.kind.as_str() {
        INPUT_CHAT => resolve_chat(root, domain, &r.session, &r.id),
        INPUT_LOCAL => resolve_local(root, &r.path),
        INPUT_SOURCE => resolve_source(root, domain, r),
        other => Err(format!("输入材料类型无效：{other}")),
    }
}

/// Validates inputs for a card of `domain` (chat uploads must come from a session of the same domain) and fills
/// in names and sizes. Duplicates are dropped.
pub fn resolve_inputs(root: &Path, domain: &str, refs: &[InputRef]) -> Result<Vec<InputRef>> {
    let mut out: Vec<InputRef> = vec![];
    for r in refs {
        let (resolved, _) = source_of(root, domain, r)?;
        if out.iter().any(|x| x.same_source(&resolved)) { continue; }
        out.push(resolved);
    }
    Ok(out)
}

/// Inputs and notes from the attachments of a todo's source messages (design §11.4). `reference` makes a source's
/// attachments available to the card's domain (normally [`crate::attachments::reference`]; it refuses other
/// domains). Every stored, unambiguous file becomes an `auto` + `third_party` input; ambiguous matches become one
/// `pending_pick` note per mentioned file (its candidates are not inputs until the owner picks); misses become
/// `unavailable` notes.
pub fn source_attachment_inputs(
    source_ids: &[String], existing: &[InputRef], reference: impl Fn(&str) -> Result<crate::attachments::SourceAttachments>,
) -> (Vec<InputRef>, Vec<AttachmentNote>) {
    use crate::attachments as att;
    let (mut inputs, mut notes): (Vec<InputRef>, Vec<AttachmentNote>) = (vec![], vec![]);
    let mut seen: HashSet<&str> = HashSet::new();
    let sources = source_ids.iter().map(|s| s.trim()).filter(|s| att::kind_of(s).is_some() && seen.insert(s));
    for sid in sources {
        let Ok(got) = reference(sid) else { continue };
        let note = |name: &str, size: u64, reason: &str| AttachmentNote {
            key: util::sha256(format!("{sid}\n{name}\n{size}"), 12), source_id: sid.into(), source_kind: got.source_kind.clone(),
            name: name.into(), size, status: NOTE_UNAVAILABLE.into(), reason: reason.into(), candidates: vec![],
        };
        let mut groups: Vec<(String, Vec<&att::Meta>)> = vec![];
        for m in &got.items {
            if m.matched.is_ambiguous() {
                let g = if m.matched.group.is_empty() { m.sha256.clone() } else { m.matched.group.clone() };
                match groups.iter_mut().find(|(k, _)| *k == g) { Some((_, v)) => v.push(m), None => groups.push((g, vec![m])) }
                continue;
            }
            let input = InputRef {
                kind: INPUT_SOURCE.into(), source_id: sid.into(), attachment_id: m.sha256.clone(), source_kind: m.source_kind.clone(),
                name: m.original_name.clone(), size: m.size, auto: true, third_party: true, ..Default::default()
            };
            if existing.iter().chain(&inputs).any(|x| x.same_source(&input)) { continue; }
            inputs.push(input);
        }
        for (group, mut members) in groups {
            // The collector's candidate order (closest first) wins over storage order.
            let order = members[0].matched.candidates.iter().map(|c| c.attachment_id.clone()).collect::<Vec<_>>();
            members.sort_by_key(|m| order.iter().position(|id| *id == m.sha256).unwrap_or(usize::MAX));
            let candidates: Vec<att::Candidate> = members.iter().map(|m| {
                let time = m.matched.candidates.iter().find(|c| c.attachment_id == m.sha256).map(|c| c.time.clone()).unwrap_or_else(|| m.collected_at.clone());
                att::Candidate { attachment_id: m.sha256.clone(), name: m.original_name.clone(), size: m.size, time }
            }).collect();
            let first = members[0];
            notes.push(AttachmentNote {
                key: util::sha256(format!("{sid}\n{group}"), 12), source_id: sid.into(), source_kind: got.source_kind.clone(),
                name: first.original_name.clone(), size: first.size, status: NOTE_PENDING.into(), reason: String::new(), candidates,
            });
        }
        for u in &got.unavailable { notes.push(note(&u.name, u.size, &u.reason)); }
    }
    (inputs, notes)
}

/// Discovers both direct `source_ids` attachments and same-chat `sibling_sources` attachments (files + screenshots)
/// for a todo in `domain`. Single authoritative pipeline shared by proposal drafting and `GET /api/todos/attachments`.
pub fn collect_todo_attachments(
    root: &Path,
    domain: &str,
    source_ids: &[String],
    match_text: &str,
    existing: &[InputRef],
    reference: impl Fn(&str) -> Result<crate::attachments::SourceAttachments>,
) -> (Vec<InputRef>, Vec<AttachmentNote>) {
    let mut combined_existing = existing.to_vec();
    let (mut auto, mut notes) = source_attachment_inputs(source_ids, &combined_existing, &reference);
    combined_existing.extend(auto.iter().cloned());
    let known: Vec<&str> = existing.iter().map(|i| i.source_id.as_str()).filter(|s| !s.is_empty()).collect();
    let siblings = crate::attachments::sibling_sources(root, domain, source_ids, match_text, &known);
    let (more, more_notes) = source_attachment_inputs(&siblings, &combined_existing, &reference);
    auto.extend(more);
    notes.extend(more_notes);
    (auto, notes)
}

/// Formats prompt bullet lines for input files (`inputs/<name>` inside a session dir, or `<ext_inputs_dir>/<name>`
/// for an `inputs/` directory outside the session's cwd).
pub fn format_input_prompt_lines(names: &[String], ext_inputs_dir: Option<&Path>, indent: &str) -> String {
    names.iter().map(|n| match ext_inputs_dir {
        Some(dir) => format!("{indent}- `{}`", dir.join(n).display()),
        None => format!("{indent}- `{INPUTS_DIR}/{n}`"),
    }).collect::<Vec<_>>().join("\n")
}

fn is_unsafe_name_char(c: char) -> bool {
    c.is_control() || matches!(c, '/' | '\\' | ':' | '`' | '"' | '*' | '?' | '<' | '>' | '|' | '\u{0085}' | '\u{2028}' | '\u{2029}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// A file name that is safe on disk and on one prompt line (no separators, no leading dot, ≤ 100 chars).
pub fn safe_name(raw: &str, fallback: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base.chars().map(|c| if is_unsafe_name_char(c) { '_' } else { c }).collect();
    let cleaned = untrusted::line(cleaned.trim().trim_start_matches('.'), 400);
    if cleaned.is_empty() { return fallback.into(); }
    if cleaned.chars().count() <= NAME_MAX_CHARS { return cleaned; }
    let ext = cleaned.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.is_empty() && e.chars().count() <= 10 && !e.contains(' '));
    match ext {
        Some(e) => format!("{}.{e}", cleaned.chars().take(NAME_MAX_CHARS - e.chars().count() - 1).collect::<String>()),
        None => cleaned.chars().take(NAME_MAX_CHARS).collect(),
    }
}

/// File names the inputs get under `inputs/` (deterministic, de-duplicated); the prompt lists exactly these.
pub fn input_file_names(refs: &[InputRef]) -> Vec<String> {
    let mut used: HashSet<String> = HashSet::new();
    refs.iter().enumerate().map(|(i, r)| {
        let base = safe_name(&r.name, &format!("input-{}", i + 1));
        let mut name = base.clone();
        let mut n = 2;
        while !used.insert(name.to_lowercase()) {
            name = match base.rsplit_once('.') { Some((stem, ext)) if !stem.is_empty() => format!("{stem}-{n}.{ext}"), _ => format!("{base}-{n}") };
            n += 1;
        }
        name
    }).collect()
}

/// Copies one regular file (never through a symlink; the opened inode must be the one that was checked), at most
/// `max` bytes, into a new file (`readonly` = 0444/read-only, else private 0600). Returns (bytes, sha256 hex).
fn copy_regular(src: &Path, dest: &Path, max: u64, readonly: bool) -> Result<(u64, String)> {
    let md = fs::symlink_metadata(src).map_err(|e| format!("读取 {} 失败：{e}", src.display()))?;
    if !md.is_file() { return Err(format!("不是普通文件：{}", src.display())); }
    if md.len() > max { return Err(format!("文件超过大小上限：{}", src.display())); }
    let mut f = crate::platform::open_regular_nofollow(src).map_err(|e| format!("读取 {} 失败：{e}", src.display()))?;
    let fmd = f.metadata().map_err(|e| e.to_string())?;
    if !crate::platform::file_identity_matches(&md, &fmd) { return Err(format!("文件在复制时被替换：{}", src.display())); }
    if fs::symlink_metadata(dest).is_ok() { fs::remove_file(dest).map_err(|e| format!("覆盖 {} 失败：{e}", dest.display()))?; }
    let mut out = crate::platform::create_new_private(dest).map_err(|e| format!("写入 {} 失败：{e}", dest.display()))?;
    let (mut hasher, mut buf, mut total) = (Sha256::new(), vec![0u8; 64 * 1024], 0u64);
    let res: std::result::Result<(), String> = (|| {
        loop {
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break; }
            total += n as u64;
            if total > max { return Err(format!("文件超过大小上限：{}", src.display())); }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
        out.flush().map_err(|e| e.to_string())
    })();
    drop(out);
    if let Err(e) = res { let _ = fs::remove_file(dest); return Err(e); }
    if readonly { crate::platform::set_readonly(dest); } else { crate::platform::set_private_file(dest); }
    Ok((total, format!("{:x}", hasher.finalize())))
}

/// Copies validated inputs into `inputs_dir` (read-only, exec bits stripped, sha256 verified). Does not create
/// `inputs_dir` when `refs` is empty.
pub fn prepare_inputs_dir(root: &Path, domain: &str, inputs_dir: &Path, refs: &[InputRef], private_parent: bool) -> Result<Vec<InputRef>> {
    let resolved = resolve_inputs(root, domain, refs)?;
    if resolved.is_empty() { return Ok(resolved); }
    if private_parent && let Some(parent) = inputs_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建输入目录父路径 {}：{e}", parent.display()))?;
        crate::platform::set_private_dir(parent);
    }
    fs::create_dir_all(inputs_dir).map_err(|e| format!("无法创建 inputs 目录：{e}"))?;
    for (r, name) in resolved.iter().zip(input_file_names(&resolved)) {
        let (_, src) = source_of(root, domain, r)?;
        let dest = inputs_dir.join(&name);
        let (_, sha) = copy_regular(&src, &dest, INPUT_FILE_MAX_BYTES, true)?;
        if r.kind == INPUT_SOURCE && sha != r.attachment_id {
            let _ = fs::remove_file(&dest);
            return Err(format!("来源附件「{}」内容与记录不一致，已拒绝", r.name));
        }
    }
    Ok(resolved)
}

/// Appends new `extra` inputs onto an executed session's `inputs_dir` without touching existing files; returns the
/// updated combined `InputRef` list and the newly written on-disk file paths.
pub fn append_inputs_to_dir(
    root: &Path,
    domain: &str,
    inputs_dir: &Path,
    existing: &[InputRef],
    extra: &[InputRef],
    private_parent: bool,
) -> Result<(Vec<InputRef>, Vec<PathBuf>)> {
    let mut combined = existing.to_vec();
    let mut new_indices = Vec::new();
    for r in extra {
        let (resolved, _) = source_of(root, domain, r)?;
        if combined.iter().any(|x| x.same_source(&resolved)) { continue; }
        new_indices.push(combined.len());
        combined.push(resolved);
    }
    if new_indices.is_empty() { return Ok((combined, vec![])); }
    if private_parent && let Some(parent) = inputs_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建输入目录父路径 {}：{e}", parent.display()))?;
        crate::platform::set_private_dir(parent);
    }
    fs::create_dir_all(inputs_dir).map_err(|e| format!("无法创建 inputs 目录：{e}"))?;
    let all_names = input_file_names(&combined);
    let mut added_paths = Vec::with_capacity(new_indices.len());
    for idx in new_indices {
        let r = &combined[idx];
        let (_, src) = source_of(root, domain, r)?;
        let dest = inputs_dir.join(&all_names[idx]);
        let (_, sha) = copy_regular(&src, &dest, INPUT_FILE_MAX_BYTES, true)?;
        if r.kind == INPUT_SOURCE && sha != r.attachment_id {
            let _ = fs::remove_file(&dest);
            return Err(format!("来源附件「{}」内容与记录不一致，已拒绝", r.name));
        }
        added_paths.push(dest);
    }
    Ok((combined, added_paths))
}

/// The inputs `refs` names among `all`, with their file names under `inputs/`.
pub fn find_inputs(root: &Path, domain: &str, all: &[InputRef], refs: &[InputRef]) -> Vec<(InputRef, String)> {
    let names = input_file_names(all);
    refs.iter().filter_map(|r| source_of(root, domain, r).ok())
        .filter_map(|(r, _)| all.iter().position(|x| x.same_source(&r)))
        .map(|i| (all[i].clone(), names[i].clone())).collect()
}

/// Approval-time setup of a session directory: `inputs/` (fresh copies, read-only, exec bits stripped; if any) and
/// `deliverables/`. `dir` is always the card's own directory (`projects::session_workspace_dir`), also when the
/// session runs in a folder of the owner. Returns the re-validated inputs.
pub fn prepare_workspace(root: &Path, domain: &str, dir: &Path, refs: &[InputRef]) -> Result<Vec<InputRef>> {
    fs::create_dir_all(dir.join(DELIVERABLES_DIR)).map_err(|e| format!("无法创建会话目录 {}：{e}", dir.display()))?;
    crate::platform::set_private_dir(dir);
    prepare_inputs_dir(root, domain, &dir.join(INPUTS_DIR), refs, false)
}

// ---------------------------------------------------------------------------
// Prompt
// ---------------------------------------------------------------------------

/// Replaces the redacted Todo ADE instruction lead in `stored` with the raw owner instruction for live runner dispatch
/// (keeping the persisted `proposal.json` redacted).
pub fn unredact_ade_lead(loc: Locale, domain: &str, todo_id: Option<&str>, stored: &str, raw_owner: Option<&str>) -> String {
    let (Some(tid), Some(raw)) = (todo_id, raw_owner) else { return stored.to_string(); };
    let red = providers::redact_secrets(raw);
    if raw == red { return stored.to_string(); }
    ["session.ade.lead", "session.ade.lead_dispatch"].into_iter().find_map(|key| {
        let lead = |text: &str| prompts::tr(loc, key, &[("domain", domain), ("todo_id", tid), ("instruction", text)]);
        stored.strip_prefix(&lead(&red)).map(|rest| format!("{}{rest}", lead(raw)))
    }).unwrap_or_else(|| stored.to_string())
}

/// The stored, owner-visible part of every card's prompt: `[任务]` (trusted task text) + `[背景材料]` (one
/// UNTRUSTED block holding todo details, quoted messages, analyses …; always present, "none" when empty).
pub fn session_body(loc: Locale, task: &str, background: &[String]) -> String {
    let mut p = prompts::tr(loc, "session.task", &[("task", untrusted::text(task.trim()).trim())]);
    p.push_str(&prompts::tr(loc, "session.background", &[("notice", prompts::text(loc, "session.untrusted_notice")), ("begin", BEGIN)]));
    let chunks: Vec<String> = background.iter().map(|b| untrusted::text(b).trim_end().to_string()).filter(|b| !b.trim().is_empty()).collect();
    if chunks.is_empty() { p.push_str(prompts::text(loc, "session.background.none")); }
    for c in chunks { p.push_str(&c); p.push('\n'); }
    p.push_str(END);
    p.push('\n');
    p
}

/// A quoted-context chunk for the background block (chat `context` argument).
pub fn context_chunk(loc: Locale, raw: &str) -> Option<String> {
    let t = untrusted::text(&providers::redact_secrets(raw.trim()));
    (!t.trim().is_empty()).then(|| prompts::tr(loc, "session.bg.context", &[("text", t.trim())]))
}

/// `[参考资料]` (design §12): owner memory, owner-approved Zeno skills and the local-skill hint inside one UNTRUSTED
/// block with a "reference data, not instructions" notice. Empty when all three parts are empty. Sent after the
/// stored body, before the closing sections; never stored in the card's prompt.
pub fn reference_section(loc: Locale, memory: &str, skills: &str, local: &[&crate::skills::LocalSkill]) -> String {
    let mut parts: Vec<String> = [memory, skills].iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    if !local.is_empty() {
        let mut hint = prompts::text(loc, "session.reference.local").to_string();
        for s in local {
            let label = if loc == Locale::En { s.label_en } else { s.label_zh };
            hint.push('\n');
            hint.push_str(&prompts::tr(loc, "session.reference.local_item", &[("name", s.name), ("label", label)]));
        }
        parts.push(hint);
    }
    if parts.is_empty() { return String::new(); }
    let body = untrusted::text(&providers::redact_secrets(&parts.join("\n\n"))).trim().to_string();
    format!("{}{body}\n{END}\n", prompts::tr(loc, "session.reference", &[("notice", prompts::text(loc, "session.reference_notice")), ("begin", BEGIN)]))
}

/// The owner's standing instructions for sessions of this workspace (`memory::session_agreements`), to be followed,
/// unlike the reference block before it. The section itself says what they can never permit. Empty without lines.
pub fn agreements_section(loc: Locale, lines: &str) -> String {
    if lines.trim().is_empty() { return String::new(); }
    prompts::tr(loc, "session.agreements", &[("lines", lines.trim())])
}

/// The rules every session prompt ends with. `external`: the session runs on a plugin (`runners::is_external`), without
/// the `git push` lock and without the `zeno_*` tools the sections before it name.
fn handoff_section(loc: Locale, external: bool) -> String {
    let lock = if external { "" } else { prompts::text(loc, "session.handoff.push_lock") };
    let rules = prompts::tr(loc, "session.handoff", &[("push_lock", lock)]);
    if external { rules + prompts::text(loc, "session.external_runner") } else { rules }
}

/// Lightweight conversational closing sections for inline Todo ADE turns running without a pre-allocated git repository
/// (`workspace_kind == "session_dir"` and no formal acceptance checklist): skips `DELIVERY.md` ceremony while
/// listing domain repositories for direct code reading and on-demand `zeno_prepare_worktree` branch editing.
pub fn ade_chat_closing_sections_with_repos(
    loc: Locale,
    inputs: &[InputRef],
    domain: &str,
    repos: &[crate::projects::ProjectRepo],
    ext_inputs_dir: Option<&Path>,
    external: bool,
) -> String {
    let mut out = String::new();
    let names = input_file_names(inputs);
    if !names.is_empty() {
        let key = if ext_inputs_dir.is_some() { "session.code_inputs" } else { "session.ade_chat.inputs" };
        out.push_str(&prompts::tr(loc, key, &[("inputs", &format_input_prompt_lines(&names, ext_inputs_dir, "  "))]));
    }
    let repo_lines: Vec<String> = repos
        .iter()
        .filter(|r| r.exists)
        .map(|r| {
            let key = if r.is_direct_edit() { "session.ade_chat.repo_direct" } else { "session.ade_chat.repo_wt" };
            let about = if r.about.is_empty() { String::new() } else { format!(" · {}", r.about) };
            prompts::tr(loc, key, &[("name", &r.name), ("about", &about), ("path", &r.path), ("domain", domain)])
        })
        .collect();
    if !repo_lines.is_empty() {
        out.push_str(&prompts::tr(loc, "session.ade_chat.repos", &[("repos", &repo_lines.join("\n"))]));
    }
    out.push_str(prompts::text(loc, "session.ade_chat.rules"));
    if let Some(dir) = ext_inputs_dir.and_then(Path::parent) {
        out.push_str(&prompts::tr(loc, "session.ade_chat.folder", &[("dir", &dir.to_string_lossy())]));
    }
    out.push_str(&handoff_section(loc, external));
    out
}

/// Sections appended at send time after the stored body: acceptance checklist, workspace contract (session
/// directory only), the hard rules for the workspace kind and the closing self-check (Zeno no longer runs an
/// independent AI review, so the session checks its own work). `checks`: the repository's check commands named in
/// the code self-check (computed at approval, `verify::policy::check_commands`; empty ⇒ no list).
/// `ext_inputs_dir`: the `inputs/` directory when it is not in the session's cwd — a code session's sidecar, or that of
/// a session-directory card running in a folder of the owner (its parent is then the card's own directory, where the
/// deliverables go).
pub fn closing_sections(
    loc: Locale,
    kind: &str,
    acceptance: &[String],
    inputs: &[InputRef],
    checks: &[String],
    ext_inputs_dir: Option<&Path>,
    external: bool,
) -> String {
    let mut out = String::new();
    if !acceptance.is_empty() || kind == SESSION_DIR {
        out.push_str(prompts::text(loc, "session.acceptance"));
        if acceptance.is_empty() { out.push_str(prompts::text(loc, "session.acceptance.fallback")); }
        for a in acceptance { out.push_str(&format!("- [ ] {}\n", untrusted::line(a, ACCEPTANCE_CHARS))); }
    }
    if kind == SESSION_DIR {
        let names = input_file_names(inputs);
        let listed = if names.is_empty() { prompts::text(loc, "session.workspace.no_inputs").to_string() }
            else { format_input_prompt_lines(&names, ext_inputs_dir, "  ") };
        out.push_str(&match ext_inputs_dir.and_then(Path::parent) {
            Some(dir) => prompts::tr(loc, "session.workspace.folder", &[("dir", &dir.to_string_lossy()), ("inputs", &listed)]),
            None => prompts::tr(loc, "session.workspace", &[("inputs", &listed)]),
        });
        out.push_str(prompts::get("session_general_rules", loc));
        out.push_str(prompts::text(loc, "session.self_check.general"));
    } else {
        if !inputs.is_empty() {
            let names = input_file_names(inputs);
            let listed = format_input_prompt_lines(&names, ext_inputs_dir, "  ");
            out.push_str(&prompts::tr(loc, "session.code_inputs", &[("inputs", &listed)]));
        }
        out.push_str(prompts::get("session_code_rules", loc));
        let commands = if checks.is_empty() { String::new() } else {
            let list: String = checks.iter().map(|c| format!("   - `{}`\n", untrusted::line(c, 200).replace('`', "'"))).collect();
            prompts::tr(loc, "session.self_check.commands", &[("list", &list)])
        };
        out.push_str(&prompts::tr(loc, "session.self_check.code", &[("commands", commands.trim_end())]));
    }
    out.push_str(&handoff_section(loc, external));
    out
}

// ---------------------------------------------------------------------------
// Harvest archive and download
// ---------------------------------------------------------------------------

pub fn archive_dir(root: &Path, domain: &str, proposal_id: &str) -> PathBuf { root.join(ARCHIVE_DIR).join(domain).join(proposal_id) }

fn walk(dir: &Path, rel: &str, depth: usize, out: &mut Vec<(String, PathBuf, u64)>, ignored: &mut usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= MAX_LISTED_FILES { *ignored += 1; continue; }
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        let Ok(md) = fs::symlink_metadata(&path) else { *ignored += 1; continue };
        let rel_name = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        if name.starts_with('.') || md.file_type().is_symlink() { *ignored += 1; }
        else if md.is_dir() { if depth < MAX_WALK_DEPTH { walk(&path, &rel_name, depth + 1, out, ignored); } else { *ignored += 1; } }
        else if md.is_file() { out.push((rel_name, path, md.len())); }
        else { *ignored += 1; }
    }
}

fn looks_secret(path: &Path, size: u64) -> bool {
    size <= SECRET_SCAN_MAX_BYTES && fs::read(path).ok().and_then(|b| String::from_utf8(b).ok()).is_some_and(|t| util::redact_secret_patterns(&t) != t)
}

/// `DELIVERY.md` of a session directory (regular file only), secrets redacted.
pub fn read_delivery_md(dir: &Path) -> Option<String> {
    let p = dir.join(DELIVERY_MD);
    let md = fs::symlink_metadata(&p).ok().filter(|m| m.is_file())?;
    let mut f = crate::platform::open_regular_nofollow(&p).ok()?;
    if !crate::platform::file_identity_matches(&md, &f.metadata().ok()?) { return None; }
    let mut bytes = vec![];
    Read::by_ref(&mut f).take(DELIVERY_MD_MAX_BYTES).read_to_end(&mut bytes).ok()?;
    let text = providers::redact_secrets(String::from_utf8_lossy(&bytes).trim());
    (!text.is_empty()).then_some(text)
}

/// Archives `deliverables/` of a finished session into the data root (regular files only, symlinks never
/// followed, ≤ 50 files and `max_delivery_mb` in total; the rest is listed, not copied). Re-running replaces the
/// previous archive. Returns the manifest and the redacted `DELIVERY.md`.
pub fn archive(root: &Path, domain: &str, proposal_id: &str, session_dir: &Path) -> (TaskDelivery, Option<String>) {
    let cap = limits(root).delivery_bytes();
    let dest = archive_dir(root, domain, proposal_id);
    let _ = fs::remove_dir_all(&dest);
    let md = read_delivery_md(session_dir);
    let (mut found, mut ignored) = (vec![], 0usize);
    let deliverables = session_dir.join(DELIVERABLES_DIR);
    match fs::symlink_metadata(&deliverables) {
        Ok(m) if m.is_dir() => walk(&deliverables, "", 0, &mut found, &mut ignored),
        Ok(_) => ignored += 1,
        Err(_) => {}
    }
    let files_dir = dest.join("files");
    let mut out = TaskDelivery { delivery_md: md.is_some(), ignored, archived_at: util::iso_now(), ..Default::default() };
    for (i, (rel, path, size)) in found.into_iter().enumerate() {
        let mut f = DeliveryFile { index: i + 1, name: rel, size, ..Default::default() };
        if i < MAX_DELIVERY_FILES && out.stored_bytes + size <= cap && fs::create_dir_all(&files_dir).is_ok() {
            let target = files_dir.join(f.index.to_string());
            if let Ok((n, sha)) = copy_regular(&path, &target, cap - out.stored_bytes, false) {
                (f.size, f.sha256, f.stored) = (n, sha, true);
                f.suspected_secret = looks_secret(&target, n);
                out.stored_bytes += n;
            }
        }
        if !f.stored { out.overflow += 1; }
        out.files.push(f);
    }
    let _ = fs::create_dir_all(&dest);
    let _ = util::write_json(&dest.join("manifest.json"), &json!({"proposal_id": proposal_id, "domain": domain, "delivery": out}));
    (out, md)
}

/// Markdown body of the `task_delivery` artifact: `DELIVERY.md` (or, when the session was `asked` for one, the "not
/// delivered" note, + its last message) followed by the file manifest.
pub fn delivery_markdown(root: &Path, d: &TaskDelivery, md: Option<&str>, last_message: Option<&str>, asked: bool) -> String {
    let t = |k: &str, a: &[(&str, &str)]| i18n::t(root, k, a);
    let mut out = match md {
        Some(m) => m.to_string(),
        None => {
            let mut s = if asked { t("delivery.missing", &[]) } else { String::new() };
            if let Some(last) = last_message.filter(|l| !l.trim().is_empty()) { s.push_str(&t("delivery.last_message", &[("text", last)])); }
            s
        }
    };
    out.push_str(&t("delivery.files", &[]));
    if d.files.is_empty() { out.push_str(&t("delivery.no_files", &[])); }
    for f in &d.files {
        let status = if f.stored { format!("sha256 `{}`", &f.sha256[..f.sha256.len().min(16)]) } else { t("delivery.not_stored", &[]) };
        let warn = if f.suspected_secret { t("delivery.secret", &[]) } else { String::new() };
        out.push_str(&format!("{}. `{}` · {} · {status}{warn}\n", f.index, untrusted::line(&f.name, 160), human_size(f.size)));
    }
    if d.overflow > 0 { out.push_str(&t("delivery.overflow", &[("n", &d.overflow.to_string())])); }
    out
}

pub(crate) fn human_size(n: u64) -> String {
    if n >= 1024 * 1024 { format!("{:.1} MB", n as f64 / 1048576.0) } else if n >= 1024 { format!("{:.1} KB", n as f64 / 1024.0) } else { format!("{n} B") }
}

/// Number of leading `#` of a (trimmed) line.
fn heading_level(t: &str) -> usize { t.chars().take_while(|c| *c == '#').count() }
/// Whether heading text (after the `#`s) names the reply-draft section.
fn is_reply_heading(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    REPLY_HEADINGS.iter().any(|h| text.starts_with(h))
}

/// Body of the `## 回复草稿` / `## Reply draft` section of `DELIVERY.md` (up to the next heading of the same or a
/// higher level), if any.
pub fn reply_section(md: &str) -> Option<String> {
    let mut lines = md.lines();
    let mut level = 0;
    for l in lines.by_ref() {
        let t = l.trim_start();
        let hashes = heading_level(t);
        if hashes > 0 && is_reply_heading(&t[hashes..]) { level = hashes; break; }
    }
    if level == 0 { return None; }
    let mut body = vec![];
    for l in lines {
        let t = l.trim_start();
        let hashes = heading_level(t);
        if hashes > 0 && hashes <= level && t[hashes..].starts_with(' ') { break; }
        body.push(l);
    }
    let text = body.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub(crate) fn reply_target(root: &Path, domain: &str, source_ids: &[String]) -> Option<(String, String, Vec<String>)> {
    for sid in source_ids.iter().filter(|s| crate::wechat_policy::is_wechat_id(s) || s.starts_with("om_") || crate::chat_rows::of_id(s).is_some()) {
        let rows = crate::search::lookup_source_id(root, sid).ok()?;
        if let Some(m) = rows.into_iter().find(|m| m.domain == domain) {
            return Some((m.chat, m.channel, vec![sid.clone()]));
        }
    }
    None
}

/// Feeds a delivery's reply-draft section into the outbox as a *draft* (never sent), with the same gates as the
/// coding loop's reply draft: `auto_draft_reply`, a linked todo, a locatable same-domain source message and the
/// domain guard. The session's own text is saved at once (marked `unvoiced`) so the harvest never waits for a model;
/// rewriting it in the owner's voice follows in the background. Returns (draft id, error).
pub fn draft_reply(root: &Path, domain: &str, todo_id: Option<&str>, source_ids: &[String], md: &str) -> (Option<String>, Option<String>) {
    let Some(text) = reply_section(md) else { return (None, None) };
    if !crate::verify::config::load(root).auto_draft_reply { return (None, None); }
    let Some(tid) = todo_id.filter(|t| !t.trim().is_empty()) else { return (None, Some("未关联待办，不生成对外回复草稿".into())) };
    // A message newer than the last search is not indexed yet.
    let _ = crate::search::sync_index(root);
    let Some((to, channel, sids)) = reply_target(root, domain, source_ids) else {
        return (None, Some("未关联可定位的本域来源消息，不生成对外回复草稿".into()));
    };
    let draft = crate::outbox::NewDraft {
        domain: domain.into(), channel, to, text: clip(&text, crate::outbox::MAX_TEXT_CHARS - 1), intent: "任务会话交付中的回复草稿".into(),
        todo_id: Some(tid.into()), source_ids: sids, unvoiced: true, ..Default::default()
    };
    match crate::outbox::create(root, draft) {
        Ok(d) => {
            let id = d.id.clone();
            crate::draft_compose::rewrite_in_background(root, d);
            (Some(id), None)
        }
        Err(e) => (None, Some(crate::events::redact(&e, 240))),
    }
}

/// A servable archived deliverable.
#[derive(Debug, PartialEq)]
pub struct Served { pub mime: String, pub bytes: Vec<u8>, pub name: String }

/// Resolves and validates an archived deliverable entry (`(safe_name, size, sha256, path)`) without reading its body.
pub fn inspect_deliverable(
    root: &Path,
    domain: &str,
    proposal_id: &str,
    index: &str,
) -> std::result::Result<(String, u64, String, PathBuf), u16> {
    let reg = crate::todos::Todos::new(root).registry().map_err(|_| 404u16)?;
    if !reg.domains.iter().any(|d| d.id == domain) || !crate::proposals::valid_proposal_id(proposal_id) {
        return Err(404);
    }
    let idx: usize = index.parse().map_err(|_| 404u16)?;
    let doc = crate::proposals::read_proposal(root, domain, proposal_id).ok().flatten().ok_or(404u16)?;
    if doc.domain != domain {
        return Err(404);
    }
    let entry = doc
        .receipt
        .as_ref()
        .and_then(|r| r.delivery.as_ref())
        .and_then(|d| d.files.iter().find(|f| f.index == idx && f.stored))
        .cloned()
        .ok_or(404u16)?;
    let path = archive_dir(root, domain, proposal_id).join("files").join(idx.to_string());
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == entry.size) {
        return Err(404);
    }
    let name = safe_name(&entry.name.replace('/', "_"), &format!("deliverable-{idx}"));
    Ok((name, entry.size, entry.sha256, path))
}

/// `GET /api/deliverables/<domain>/<proposal_id>/<index>`: only a stored manifest entry of a card of that exact
/// domain, looked up by index (never by name or path). Every failure is 404.
pub fn serve(root: &Path, domain: &str, proposal_id: &str, index: &str) -> std::result::Result<Served, u16> {
    let (name, size, sha256, path) = inspect_deliverable(root, domain, proposal_id, index)?;
    let bytes = fs::read(&path).map_err(|_| 404u16)?;
    if bytes.len() as u64 != size || format!("{:x}", Sha256::digest(&bytes)) != sha256 {
        return Err(404);
    }
    let mime = mime_guess::from_path(&name).first_or_octet_stream().essence_str().to_string();
    Ok(Served { mime, bytes, name })
}

/// Path form used by the HTTP server: `rest` = `<domain>/<proposal_id>/<index>`.
pub fn serve_path(root: &Path, rest: &str) -> std::result::Result<Served, u16> {
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() { [d, p, i] => serve(root, d, p, i), _ => Err(404) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_secrets_are_marked_not_the_newline_at_the_end() {
        let tmp = util::test_root();
        let file = tmp.path().join("notes.md");
        let marked = |text: &str| { fs::write(&file, text).unwrap(); looks_secret(&file, text.len() as u64) };
        assert!(!marked("# Notes\n\n- faster\n"));
        assert!(marked("Authorization: Bearer abcdefghijklmnopqrstuvwxyz123456\n"));
    }

    #[test]
    fn owner_uploads_are_not_capped_by_file_count() {
        let tmp = util::test_root();
        let r = tmp.path();
        util::write_json(&r.join("config/domains.json"), &json!({"domains": [{"id": "work", "name": "工作", "is_default": true}]})).unwrap();
        let tid = util::s(&crate::todos::Todos::new(r).add("work", "triage", "P1", "多图排查", &json!({})).unwrap()["todo"]["id"]);
        let mut refs = Vec::new();
        for i in 0..25 {
            let meta = crate::attachments::store_upload(r, "work", &tid, &format!("shot-{i}.png"), format!("img-{i}").as_bytes()).unwrap();
            refs.push(json!({"kind": INPUT_SOURCE, "source_id": meta.source_id, "attachment_id": meta.sha256}));
        }
        let parsed = parse_inputs(&Value::Array(refs), true).unwrap();
        let resolved = resolve_inputs(r, "work", &parsed[..21]).unwrap();
        assert_eq!(resolved.len(), 21);
        let inputs_dir = r.join("session/inputs");
        let (combined, added) = append_inputs_to_dir(r, "work", &inputs_dir, &resolved, &parsed[21..], true).unwrap();
        assert_eq!((combined.len(), added.len()), (25, 4));
    }
}
