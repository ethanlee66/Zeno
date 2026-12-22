//! Source-message attachments (`docs/design/task-sessions.md` §11): files and images of the messages a todo came
//! from, collected so a task-session card can take them as input materials.
//!
//! Layout (data root, private 0700 / 0600):
//! - `state/attachments/<domain>/<source digest>/` — long-term, per domain: `<sha256>.<ext>` + `<sha256>.meta.json`
//!   per file and `manifest.json` (source id / kind, collection time, files that could not be collected with a
//!   reason, `unreferenced_since`). Files are named by content hash; the original name is only metadata.
//! - `state/attachments/_cache/<account digest>/<source digest>/` — mail attachments saved during sync. Kept 24 h
//!   after the message was triaged ([`mark_triaged`]), at most 7 days when it never is; [`reference`] *copies*
//!   what a todo / card needs into the domain directory, so an expired cache entry is simply deleted.
//!
//! Every write is a regular file created here (never through a symlink); every read checks the file is regular and
//! its size / hash match the sidecar. Contents are third-party data: never logged, never put into prompts.
//! Collection is off while the WeChat privacy policy is in `strict` redaction mode ([`collection_blocked`]).
//!
//! Sources: mail (sync-time cache, [`cache_mail`]), Feishu (`<file key=… name=…/>` / `<image key=…/>` downloaded
//! on reference with the read-only `lark-cli im +messages-resources-download`) and WeChat (private `wechat-vault`
//! build only: it plugs into [`collect_wechat`] and stores files with [`store_file`] / [`store_bytes`]).
use crate::{evidence, todos::Todos, util::{self, Lock, Result, s}};
use chrono::{DateTime, Duration, FixedOffset, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub const DIR: &str = "state/attachments";
const CACHE: &str = "_cache";
const TMP: &str = "_tmp";
const MANIFEST: &str = "manifest.json";
const META_SUFFIX: &str = ".meta.json";
const LOCK: &str = "attachments.lock";

/// Per-file cap (same as a task-session input).
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Files kept per message; the rest is recorded by name and size only (`over_limit`).
pub const MAX_PER_MESSAGE: usize = 10;
/// Mail cache lifetime after the message was triaged.
pub const CACHE_TTL_HOURS: i64 = 24;
/// Mail cache hard cap for messages that are never triaged.
pub const UNTRIAGED_MAX_DAYS: i64 = 7;
/// Domain copies are deleted this long after the last open todo / active card referencing them went away.
pub const RETENTION_DAYS: i64 = 7;
/// Non-mail references (downloads) the periodic sweep starts per tick.
const SWEEP_DOWNLOADS_PER_TICK: usize = 5;
const DOWNLOAD_TIMEOUT_SECS: f64 = 120.0;
const NAME_MAX_CHARS: usize = 200;

pub const KIND_MAIL: &str = "mail";
pub const KIND_FEISHU: &str = "feishu";
pub const KIND_WECHAT: &str = "wechat";
pub const KIND_UPLOAD: &str = "upload";

/// Match kinds: `exact` (the message names the file: mail part, Feishu file key), `size_time` (WeChat: exactly
/// one file of the announced size, closest in time) and `ambiguous` (several candidates: the owner picks on the card).
pub const MATCH_EXACT: &str = "exact";
pub const MATCH_SIZE_TIME: &str = "size_time";
pub const MATCH_AMBIGUOUS: &str = "ambiguous";

/// Reasons a mentioned attachment is not available.
pub const REASON_TOO_LARGE: &str = "too_large";
pub const REASON_OVER_LIMIT: &str = "over_limit";
pub const REASON_NOT_FOUND: &str = "not_found";
pub const REASON_UNSUPPORTED: &str = "unsupported";
pub const REASON_REDACTION: &str = "redaction_mode";
pub const REASON_EXPIRED: &str = "expired";

/// One candidate of an ambiguous match (all candidates are stored; only the picked one is copied into a session).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Candidate { pub attachment_id: String, pub name: String, pub size: u64, pub time: String }

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Match {
    /// [`MATCH_EXACT`] | [`MATCH_SIZE_TIME`] | [`MATCH_AMBIGUOUS`]
    pub kind: String,
    /// 0.0–1.0
    pub confidence: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<Candidate>,
    /// Ambiguous matches: candidates of the same mentioned file share a group key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
}
impl Match {
    pub fn exact() -> Self { Self { kind: MATCH_EXACT.into(), confidence: 1.0, ..Default::default() } }
    pub fn is_ambiguous(&self) -> bool { self.kind == MATCH_AMBIGUOUS }
}

/// `<sha256>.meta.json`
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Meta {
    pub source_id: String,
    /// [`KIND_MAIL`] | [`KIND_FEISHU`] | [`KIND_WECHAT`]
    pub source_kind: String,
    /// Untrusted display name (sanitized, ≤ 200 chars); never used as a path.
    pub original_name: String,
    pub size: u64,
    pub sha256: String,
    pub ext: String,
    pub collected_at: String,
    #[serde(rename = "match")]
    pub matched: Match,
}

/// A mentioned attachment that could not be collected.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Unavailable { pub name: String, pub size: u64, pub reason: String }

/// `manifest.json` of one source directory (domain or cache).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Manifest {
    pub source_id: String,
    pub source_kind: String,
    /// Cache: the collector's domain; domain dirs: the directory's domain.
    pub domain: String,
    pub collected_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triaged_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreferenced_since: Option<String>,
    pub unavailable: Vec<Unavailable>,
}

/// What a source message offers in one domain.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct SourceAttachments { pub source_id: String, pub source_kind: String, pub items: Vec<Meta>, pub unavailable: Vec<Unavailable> }

/// One mail attachment handed over by the sync: bytes, or the reason they were not fetched.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part { pub name: String, pub size: u64, pub bytes: Option<Vec<u8>>, pub reason: Option<String> }
impl Part {
    pub fn fetched(name: &str, bytes: Vec<u8>) -> Self { Self { name: name.into(), size: bytes.len() as u64, bytes: Some(bytes), reason: None } }
    pub fn missing(name: &str, size: u64, reason: &str) -> Self { Self { name: name.into(), size, bytes: None, reason: Some(reason.into()) } }
}

// ---------------------------------------------------------------------------
// Paths and validation
// ---------------------------------------------------------------------------

fn base(root: &Path) -> PathBuf { root.join(DIR) }
pub fn source_digest(source_id: &str) -> String { util::sha256(source_id.trim(), 16) }
fn account_digest(account_key: &str) -> String { util::sha256(account_key.trim(), 12) }
/// Domain directory names are registry ids; `_cache` / `_tmp` can never be a domain directory.
fn valid_dir_name(d: &str) -> bool { util::valid_store_id(d) && !d.starts_with('_') }
fn domain_ok(root: &Path, domain: &str) -> bool {
    valid_dir_name(domain) && Todos::new(root).registry().is_ok_and(|r| r.domains.iter().any(|d| d.id == domain))
}
pub fn domain_source_dir(root: &Path, domain: &str, source_id: &str) -> PathBuf { base(root).join(domain).join(source_digest(source_id)) }
fn cache_dir(root: &Path, account_key: &str, source_id: &str) -> PathBuf { base(root).join(CACHE).join(account_digest(account_key)).join(source_digest(source_id)) }
pub fn valid_attachment_id(id: &str) -> bool { id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }
fn valid_ext(e: &str) -> bool { (1..=10).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) }
/// Attachment-capable source kind of a source id.
pub fn kind_of(source_id: &str) -> Option<&'static str> {
    if source_id.trim().starts_with("upload:") { return Some(KIND_UPLOAD); }
    match evidence::Source::of(source_id)? {
        evidence::Source::Mail => Some(KIND_MAIL), evidence::Source::Feishu => Some(KIND_FEISHU), evidence::Source::Wechat => Some(KIND_WECHAT),
        _ => None,
    }
}

fn ext_of(name: &str) -> String {
    let e = name.rsplit_once('.').map(|(_, e)| e.trim().to_ascii_lowercase()).unwrap_or_default();
    if valid_ext(&e) { e } else { "bin".into() }
}
fn clean_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let t: String = base.chars().filter(|c| !c.is_control()).collect();
    util::clip(t.trim(), NAME_MAX_CHARS)
}
fn now() -> DateTime<FixedOffset> { Local::now().fixed_offset() }
fn parse_at(v: &str) -> Option<DateTime<FixedOffset>> { DateTime::parse_from_rfc3339(v.trim()).ok() }

/// Strict redaction mode of the WeChat privacy policy turns collection off for every source; an unreadable policy
/// counts as strict (fail closed).
pub fn collection_blocked(root: &Path) -> bool {
    match crate::wechat_policy::Policy::load(&crate::wechat_policy::policy_path(root)) {
        Ok(p) => s(&p.raw["redaction_mode"]) == "strict",
        Err(_) => true,
    }
}

// ---------------------------------------------------------------------------
// Low-level file I/O (regular files only, never through a symlink)
// ---------------------------------------------------------------------------

fn ensure_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).map_err(|e| format!("无法创建附件目录：{e}"))?;
    if fs::symlink_metadata(dir).map_err(|e| e.to_string())?.file_type().is_symlink() { return Err("附件目录是符号链接，已拒绝".into()); }
    crate::platform::set_private_dir(dir);
    Ok(())
}

/// Reads a regular file of at most `max` bytes without following symlinks (the opened inode must be the checked one).
pub(crate) fn read_regular(path: &Path, max: u64) -> std::result::Result<Vec<u8>, &'static str> {
    let md = fs::symlink_metadata(path).map_err(|_| REASON_NOT_FOUND)?;
    if !md.is_file() { return Err(REASON_NOT_FOUND); }
    if md.len() > max { return Err(REASON_TOO_LARGE); }
    let mut f = crate::platform::open_regular_nofollow(path).map_err(|_| REASON_NOT_FOUND)?;
    let fmd = f.metadata().map_err(|_| REASON_NOT_FOUND)?;
    if !crate::platform::file_identity_matches(&md, &fmd) { return Err(REASON_NOT_FOUND); }
    let mut out = vec![];
    Read::by_ref(&mut f).take(max + 1).read_to_end(&mut out).map_err(|_| REASON_NOT_FOUND)?;
    if out.len() as u64 > max { return Err(REASON_TOO_LARGE); }
    Ok(out)
}

fn read_manifest(dir: &Path) -> Option<Manifest> {
    let p = dir.join(MANIFEST);
    if !fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) { return None; }
    util::read_typed::<Manifest>(&p).ok().flatten()
}
fn write_manifest(dir: &Path, m: &Manifest) -> Result<()> {
    util::write_private_json(&dir.join(MANIFEST), &serde_json::to_value(m).map_err(|e| e.to_string())?)
}

fn blob_path(dir: &Path, m: &Meta) -> PathBuf { dir.join(format!("{}.{}", m.sha256, m.ext)) }

/// Valid sidecars of a source directory whose file exists as a regular file of the recorded size.
fn read_metas(dir: &Path) -> Vec<Meta> {
    let mut out: Vec<Meta> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().to_str()?.to_string();
        let sha = name.strip_suffix(META_SUFFIX).filter(|s| valid_attachment_id(s))?;
        let path = e.path();
        if !fs::symlink_metadata(&path).ok()?.is_file() { return None; }
        let m = util::read_typed::<Meta>(&path).ok().flatten()?;
        if m.sha256 != sha || !valid_ext(&m.ext) { return None; }
        fs::symlink_metadata(blob_path(dir, &m)).ok().filter(|md| md.is_file() && md.len() == m.size).map(|_| m)
    }).collect();
    out.sort_by(|a, b| a.collected_at.cmp(&b.collected_at).then_with(|| a.original_name.cmp(&b.original_name)));
    out
}

fn merge_unavailable(into: &mut Vec<Unavailable>, more: impl IntoIterator<Item = Unavailable>) {
    for u in more {
        if let Some(x) = into.iter_mut().find(|x| x.name == u.name && x.size == u.size) { x.reason = u.reason; } else { into.push(u); }
    }
}

/// Content-addressed write of one file into `dir` (created private). Returns the reason code on refusal.
fn store_in(dir: &Path, source_id: &str, kind: &str, name: &str, bytes: &[u8], matched: Match) -> std::result::Result<Meta, &'static str> {
    if bytes.len() as u64 > MAX_FILE_BYTES { return Err(REASON_TOO_LARGE); }
    ensure_private_dir(dir).map_err(|_| REASON_NOT_FOUND)?;
    let sha = util::sha256(bytes, 64);
    let existing = read_metas(dir);
    let prev = existing.iter().find(|m| m.sha256 == sha);
    if prev.is_none() && existing.len() >= MAX_PER_MESSAGE { return Err(REASON_OVER_LIMIT); }
    let name = clean_name(name);
    let meta = Meta {
        source_id: source_id.trim().into(), source_kind: kind.into(), ext: prev.map(|p| p.ext.clone()).unwrap_or_else(|| ext_of(&name)),
        original_name: name, size: bytes.len() as u64, sha256: sha,
        collected_at: prev.map(|p| p.collected_at.clone()).unwrap_or_else(util::iso_now), matched,
    };
    let blob = blob_path(dir, &meta);
    if !fs::symlink_metadata(&blob).is_ok_and(|m| m.is_file() && m.len() == meta.size) { util::write_private(&blob, bytes).map_err(|_| REASON_NOT_FOUND)?; }
    let side = serde_json::to_vec_pretty(&meta).map_err(|_| REASON_NOT_FOUND)?;
    util::write_private(&dir.join(format!("{}{META_SUFFIX}", meta.sha256)), &side).map_err(|_| REASON_NOT_FOUND)?;
    Ok(meta)
}

fn upsert_manifest(dir: &Path, source_id: &str, kind: &str, domain: &str, unavailable: Vec<Unavailable>) -> Result<Manifest> {
    ensure_private_dir(dir)?;
    let mut m = read_manifest(dir).unwrap_or_else(|| Manifest {
        source_id: source_id.trim().into(), source_kind: kind.into(), domain: domain.into(), collected_at: util::iso_now(), ..Default::default()
    });
    merge_unavailable(&mut m.unavailable, unavailable);
    write_manifest(dir, &m)?;
    Ok(m)
}

// ---------------------------------------------------------------------------
// Store API (domain directories)
// ---------------------------------------------------------------------------

/// Stores one collected file for `source_id` in `domain` (content-addressed; the original name is metadata only).
/// Errors are reason codes ([`REASON_TOO_LARGE`], [`REASON_OVER_LIMIT`], [`REASON_REDACTION`], …) or a message
/// for an unknown domain. A refusal is recorded as unavailable on the source's manifest.
pub fn store_bytes(root: &Path, domain: &str, source_id: &str, kind: &str, original_name: &str, bytes: &[u8], matched: Match) -> Result<Meta> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let dir = domain_source_dir(root, domain, source_id);
    let _lock = Lock::acquire(root, LOCK)?;
    let refused = |reason: &str| {
        let _ = upsert_manifest(&dir, source_id, kind, domain, vec![Unavailable { name: clean_name(original_name), size: bytes.len() as u64, reason: reason.into() }]);
        Err(reason.to_string())
    };
    if collection_blocked(root) { return refused(REASON_REDACTION); }
    match store_in(&dir, source_id, kind, original_name, bytes, matched) {
        Ok(m) => { upsert_manifest(&dir, source_id, kind, domain, vec![])?; Ok(m) }
        Err(r) => refused(r),
    }
}

/// Stores an owner-uploaded file or pasted screenshot for `(domain, todo_id)` in the Todo workbench.
pub fn store_upload(root: &Path, domain: &str, todo_id: &str, original_name: &str, bytes: &[u8]) -> Result<Meta> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let tid = todo_id.trim();
    if !crate::artifacts::valid_todo_id(tid) { return Err("todo_id 格式无效".into()); }
    if Todos::new(root).get(domain, tid)?.is_none() { return Err(format!("todo_id {tid} 不属于域 {domain} 或不存在")); }
    if bytes.is_empty() { return Err("上传文件不能为空".into()); }
    let sid = format!("upload:{tid}");
    let dir = domain_source_dir(root, domain, &sid);
    let _lock = Lock::acquire(root, LOCK)?;
    match store_in(&dir, &sid, KIND_UPLOAD, original_name, bytes, Match::exact()) {
        Ok(m) => { upsert_manifest(&dir, &sid, KIND_UPLOAD, domain, vec![])?; Ok(m) }
        Err(REASON_TOO_LARGE) => Err("上传文件超过 20 MB 上限".into()),
        Err(REASON_OVER_LIMIT) => Err(format!("单条待办最多上传 {MAX_PER_MESSAGE} 个文件")),
        Err(r) => Err(format!("保存上传文件失败：{r}")),
    }
}
/// Deletes one owner-uploaded blob + sidecar metadata from `upload:<todo_id>` in `domain`.
pub fn remove_upload(root: &Path, domain: &str, todo_id: &str, attachment_id: &str) -> Result<bool> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let tid = todo_id.trim();
    if !crate::artifacts::valid_todo_id(tid) { return Err("todo_id 格式无效".into()); }
    let aid = attachment_id.trim();
    if !valid_attachment_id(aid) { return Err("attachment_id 格式无效".into()); }
    let sid = format!("upload:{tid}");
    let dir = domain_source_dir(root, domain, &sid);
    let _lock = Lock::acquire(root, LOCK)?;
    let Some(meta) = read_metas(&dir).into_iter().find(|m| m.source_id == sid && m.sha256 == aid) else {
        return Ok(false);
    };
    let _ = fs::remove_file(blob_path(&dir, &meta));
    let _ = fs::remove_file(dir.join(format!("{aid}{META_SUFFIX}")));
    Ok(true)
}

/// Fast local-only attachment lookup for passive UI previews (`GET /api/todos/attachments` without `refresh=1`):
/// copies cached mail attachments and inspects local WeChat / already-collected Feishu directories, but never spawns
/// external `lark-cli` network downloads on list navigation.
pub fn inspect_local(root: &Path, source_id: &str, domain: &str) -> Result<SourceAttachments> {
    let sid = source_id.trim();
    let kind = kind_of(sid).ok_or("该来源类型不支持附件")?;
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let dir = domain_source_dir(root, domain, sid);
    if sid.starts_with("upload:") { return Ok(list(root, domain, sid)); }
    let (row_domain, row) = match evidence::source_row(root, sid) {
        Some(r) => r,
        None if read_manifest(&dir).is_some() => return Ok(list(root, domain, sid)),
        None => return Err("找不到附件的来源消息".into()),
    };
    if row_domain != domain { return Err("附件来源消息属于其他域，已拦截串域".into()); }
    if collection_blocked(root) { return Ok(blocked_view(sid, kind, &row)); }
    match kind {
        KIND_MAIL => reference_mail(root, domain, sid, &row, &dir)?,
        KIND_WECHAT => {
            if read_manifest(&dir).is_none() {
                collect_wechat(root, domain, sid, &row)?;
            }
        }
        KIND_FEISHU => {
            if read_manifest(&dir).is_none() {
                // Uncollected Feishu message: preview without blocking on `lark-cli`.
                return Ok(list(root, domain, sid));
            }
        }
        _ => {}
    }
    Ok(list(root, domain, sid))
}

/// [`store_bytes`] from a file on disk: regular files only, never through a symlink, ≤ 20 MB.
pub fn store_file(root: &Path, domain: &str, source_id: &str, kind: &str, original_name: &str, src: &Path, matched: Match) -> Result<Meta> {
    match read_regular(src, MAX_FILE_BYTES) {
        Ok(bytes) => store_bytes(root, domain, source_id, kind, original_name, &bytes, matched),
        Err(reason) => {
            let size = fs::symlink_metadata(src).map(|m| m.len()).unwrap_or(0);
            record_unavailable(root, domain, source_id, kind, original_name, size, reason)?;
            Err(reason.into())
        }
    }
}

/// Records a mentioned attachment that could not be collected (shown on cards with its reason).
pub fn record_unavailable(root: &Path, domain: &str, source_id: &str, kind: &str, name: &str, size: u64, reason: &str) -> Result<()> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let _lock = Lock::acquire(root, LOCK)?;
    upsert_manifest(&domain_source_dir(root, domain, source_id), source_id, kind, domain, vec![Unavailable { name: clean_name(name), size, reason: reason.into() }]).map(|_| ())
}

/// Whether `source_id` was already collected (or attempted) for `domain`.
pub fn collected(root: &Path, domain: &str, source_id: &str) -> bool {
    valid_dir_name(domain) && read_manifest(&domain_source_dir(root, domain, source_id)).is_some()
}

/// Stored files and unavailable entries of `source_id` in `domain`.
pub fn list(root: &Path, domain: &str, source_id: &str) -> SourceAttachments {
    let sid = source_id.trim();
    let mut out = SourceAttachments { source_id: sid.into(), source_kind: kind_of(sid).unwrap_or("").into(), ..Default::default() };
    if !valid_dir_name(domain) { return out; }
    let dir = domain_source_dir(root, domain, sid);
    out.items = read_metas(&dir).into_iter().filter(|m| m.source_id == sid).collect();
    if let Some(m) = read_manifest(&dir).filter(|m| m.source_id == sid) { out.unavailable = m.unavailable; }
    out
}

/// Directory names (`source_digest(source_id)`) present under `state/attachments/<domain>/`, allowing callers such as
/// `/api/overview` to skip non-existent source directories with a single `read_dir` per domain.
pub fn existing_source_digests(root: &Path, domain: &str) -> std::collections::HashSet<String> {
    if !valid_dir_name(domain) { return std::collections::HashSet::new(); }
    fs::read_dir(base(root).join(domain))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect()
}

/// Fast existence check for at least one valid stored attachment of `source_id` in `domain` (short-circuits on the
/// first valid `.meta.json` sidecar without reading remaining metadata files or `manifest.json`).
pub fn has_stored_items(root: &Path, domain: &str, source_id: &str) -> bool {
    let sid = source_id.trim();
    if sid.is_empty() || !valid_dir_name(domain) { return false; }
    let dir = domain_source_dir(root, domain, sid);
    fs::read_dir(&dir).into_iter().flatten().flatten().any(|e| {
        let Some(name) = e.file_name().to_str().map(str::to_string) else { return false };
        let Some(sha) = name.strip_suffix(META_SUFFIX).filter(|s| valid_attachment_id(s)) else { return false };
        let path = e.path();
        if !fs::symlink_metadata(&path).is_ok_and(|md| md.is_file()) { return false; }
        let Some(m) = util::read_typed::<Meta>(&path).ok().flatten() else { return false };
        m.source_id == sid
            && m.sha256 == sha
            && valid_ext(&m.ext)
            && fs::symlink_metadata(blob_path(&dir, &m)).is_ok_and(|md| md.is_file() && md.len() == m.size)
    })
}

/// One stored file of `source_id` in `domain` by content hash: only from `state/attachments/<domain>/`, regular
/// file, recorded size. The caller re-checks the hash when copying.
pub fn lookup(root: &Path, domain: &str, source_id: &str, attachment_id: &str) -> Option<(Meta, PathBuf)> {
    if !valid_dir_name(domain) || !valid_attachment_id(attachment_id) { return None; }
    let sid = source_id.trim();
    let dir = domain_source_dir(root, domain, sid);
    let meta = read_metas(&dir).into_iter().find(|m| m.sha256 == attachment_id && m.source_id == sid)?;
    let path = blob_path(&dir, &meta);
    let (canon, allowed) = (util::canonicalize(&path).ok()?, util::canonicalize(base(root).join(domain)).ok()?);
    canon.starts_with(&allowed).then_some((meta, path))
}

// ---------------------------------------------------------------------------
// Mail cache
// ---------------------------------------------------------------------------

/// Saves the attachments of one synced mail record into the cache (`account_key` = the collector's source key).
/// Returns the number of files stored. Re-syncing the same record is idempotent and keeps `triaged_at`.
pub fn cache_mail(root: &Path, account_key: &str, domain: &str, record_id: &str, parts: Vec<Part>) -> Result<usize> {
    if parts.is_empty() || !record_id.starts_with("mail:") { return Ok(0); }
    if collection_blocked(root) { return Ok(0); }
    let dir = cache_dir(root, account_key, record_id);
    let _lock = Lock::acquire(root, LOCK)?;
    ensure_private_dir(&base(root))?;
    let (mut stored, mut missing) = (0usize, vec![]);
    for p in parts {
        match p.bytes {
            Some(b) => match store_in(&dir, record_id, KIND_MAIL, &p.name, &b, Match::exact()) {
                Ok(_) => stored += 1,
                Err(r) => missing.push(Unavailable { name: clean_name(&p.name), size: p.size, reason: r.into() }),
            },
            None => missing.push(Unavailable { name: clean_name(&p.name), size: p.size, reason: p.reason.unwrap_or_else(|| REASON_NOT_FOUND.into()) }),
        }
    }
    upsert_manifest(&dir, record_id, KIND_MAIL, domain, missing)?;
    Ok(stored)
}

fn cache_dirs_for(root: &Path, source_id: &str) -> Vec<PathBuf> {
    let digest = source_digest(source_id);
    fs::read_dir(base(root).join(CACHE)).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path().join(&digest))
        .filter(|p| util::real_dir(p))
        .collect()
}

/// Starts the 24-hour cache clock of mail records that triage has just processed (called when the triage ledger
/// commits). Other ids are ignored; an existing stamp is kept.
pub fn mark_triaged(root: &Path, ids: &[String]) {
    let mail: Vec<&String> = ids.iter().filter(|i| i.starts_with("mail:")).collect();
    if mail.is_empty() || !base(root).join(CACHE).is_dir() { return; }
    let Ok(_lock) = Lock::acquire(root, LOCK) else { return };
    let stamp = util::iso_now();
    for id in mail {
        for dir in cache_dirs_for(root, id) {
            if let Some(mut m) = read_manifest(&dir).filter(|m| m.source_id == *id && m.triaged_at.is_none()) {
                m.triaged_at = Some(stamp.clone());
                let _ = write_manifest(&dir, &m);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Reference (copy / download into the domain directory)
// ---------------------------------------------------------------------------

/// Runs `lark-cli <args>` with the given working directory (tests pass a stub).
pub type Runner<'a> = &'a dyn Fn(&[String], &Path) -> Result<()>;

/// Makes the attachments of `source_id` available to `domain` (todo created / card drafted): the message must
/// resolve to exactly that domain (`evidence`), then mail attachments are copied from the cache, Feishu files are
/// downloaded once, WeChat goes through [`collect_wechat`]. Returns what the domain now has for the source.
pub fn reference(root: &Path, source_id: &str, domain: &str) -> Result<SourceAttachments> {
    let run = |args: &[String], cwd: &Path| -> Result<()> {
        let mut cmd = vec!["lark-cli".to_string()];
        cmd.extend_from_slice(args);
        let out = crate::runtime::run(root, &cmd, DOWNLOAD_TIMEOUT_SECS, Some(cwd), None);
        // Only the exit code: lark-cli output may echo message data.
        if out.code == 0 { Ok(()) } else { Err(format!("lark-cli rc={}", out.code)) }
    };
    reference_with(root, source_id, domain, &run)
}

pub fn reference_with(root: &Path, source_id: &str, domain: &str, run: Runner) -> Result<SourceAttachments> {
    let sid = source_id.trim();
    let kind = kind_of(sid).ok_or("该来源类型不支持附件")?;
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let dir = domain_source_dir(root, domain, sid);
    if sid.starts_with("upload:") { return Ok(list(root, domain, sid)); }
    let (row_domain, row) = match evidence::source_row(root, sid) {
        Some(r) => r,
        // The message aged out of the inbox after collection: what was collected stays usable.
        None if read_manifest(&dir).is_some() => return Ok(list(root, domain, sid)),
        None => return Err("找不到附件的来源消息".into()),
    };
    if row_domain != domain { return Err("附件来源消息属于其他域，已拦截串域".into()); }
    if collection_blocked(root) { return Ok(blocked_view(sid, kind, &row)); }
    match kind {
        KIND_MAIL => reference_mail(root, domain, sid, &row, &dir)?,
        KIND_FEISHU => reference_feishu(root, domain, sid, &row, &dir, run)?,
        _ => collect_wechat(root, domain, sid, &row)?,
    }
    Ok(list(root, domain, sid))
}

/// Redaction mode: nothing is offered; mentioned files are listed as `redaction_mode`.
fn blocked_view(sid: &str, kind: &str, row: &Value) -> SourceAttachments {
    let names: Vec<(String, u64)> = match kind {
        KIND_MAIL => row["attachments"].as_array().into_iter().flatten().map(|a| (s(&a["name"]), a["size"].as_u64().unwrap_or(0))).collect(),
        KIND_FEISHU => feishu_resources(&s(&row["content"])).into_iter().map(|r| (r.name, 0)).collect(),
        _ => wechat_mentions(&s(&row["content"])).into_iter().map(|n| (n, 0)).collect(),
    };
    SourceAttachments {
        source_id: sid.into(), source_kind: kind.into(), items: vec![],
        unavailable: names.into_iter().map(|(name, size)| Unavailable { name: clean_name(&name), size, reason: REASON_REDACTION.into() }).collect(),
    }
}

fn reference_mail(root: &Path, domain: &str, sid: &str, row: &Value, dir: &Path) -> Result<()> {
    let _lock = Lock::acquire(root, LOCK)?;
    let caches: Vec<(PathBuf, Manifest)> = cache_dirs_for(root, sid).into_iter()
        .filter_map(|d| read_manifest(&d).filter(|m| m.source_id == sid && m.domain == domain).map(|m| (d, m))).collect();
    if caches.is_empty() {
        if read_manifest(dir).is_none() {
            let listed: Vec<Unavailable> = row["attachments"].as_array().into_iter().flatten()
                .map(|a| Unavailable { name: clean_name(&s(&a["name"])), size: a["size"].as_u64().unwrap_or(0), reason: REASON_EXPIRED.into() }).collect();
            if !listed.is_empty() { upsert_manifest(dir, sid, KIND_MAIL, domain, listed)?; }
        }
        return Ok(());
    }
    let mut missing = vec![];
    for (cdir, man) in caches {
        for m in read_metas(&cdir).into_iter().filter(|m| m.source_id == sid) {
            let copied = read_regular(&blob_path(&cdir, &m), MAX_FILE_BYTES)
                .and_then(|b| if util::sha256(&b, 64) == m.sha256 { Ok(b) } else { Err(REASON_NOT_FOUND) })
                .and_then(|b| store_in(dir, sid, KIND_MAIL, &m.original_name, &b, m.matched.clone()));
            if let Err(r) = copied { missing.push(Unavailable { name: m.original_name.clone(), size: m.size, reason: r.into() }); }
        }
        missing.extend(man.unavailable);
    }
    upsert_manifest(dir, sid, KIND_MAIL, domain, missing)?;
    Ok(())
}

/// A downloadable resource named in a Feishu message.
#[derive(Clone, Debug, PartialEq)]
pub struct FeishuResource { pub key: String, pub name: String, pub image: bool }

/// `<file key="…" name="…"/>` / `<image key="…"/>` tags and rich-text Markdown images `![…](img_v3_…)` of a Feishu
/// message (`lark-cli`'s flattened content).
pub fn feishu_resources(content: &str) -> Vec<FeishuResource> {
    let mut out: Vec<FeishuResource> = vec![];
    for tag in util::matches(r"<(file|image)\b([^<>]*?)/?>", content) {
        let attrs = &tag.groups[2];
        let attr = |name: &str| util::matches(r#"([A-Za-z_]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'/>]+))"#, attrs).into_iter()
            .find(|a| a.groups[1].eq_ignore_ascii_case(name))
            .map(|a| [&a.groups[2], &a.groups[3], &a.groups[4]].into_iter().find(|v| !v.is_empty()).cloned().unwrap_or_default());
        let Some(key) = attr("key").filter(|k| (1..=200).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))) else { continue };
        if out.iter().any(|r| r.key == key) { continue; }
        let image = tag.groups[1] == "image";
        let name = attr("name").map(|n| clean_name(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| if image { "image".into() } else { "file".into() });
        out.push(FeishuResource { key, name, image });
    }
    for md in util::matches(r"!\[([^\]]*)\]\(((?:img_v\d+_|image_)[A-Za-z0-9_\-]{1,194})\)", content) {
        let key = md.groups[2].clone();
        if out.iter().any(|r| r.key == key) { continue; }
        let alt = clean_name(&md.groups[1]);
        let name = if !alt.is_empty() && alt != "图片" && !alt.eq_ignore_ascii_case("image") { alt } else { "image".into() };
        out.push(FeishuResource { key, name, image: true });
    }
    out
}

fn feishu_profile(root: &Path, domain: &str) -> String {
    let Ok(reg) = Todos::new(root).registry() else { return String::new() };
    let Ok((_, cols)) = crate::sources::load(root, &reg) else { return String::new() };
    cols.iter().filter(|c| c.domain == domain && c.kind == "feishu").max_by_key(|c| c.enabled()).map(|c| s(&c.config["profile"]).trim().to_string()).unwrap_or_default()
}

/// Downloads one resource into a private temp dir (lark-cli writes into its working directory) and reads the file.
fn download_feishu(root: &Path, run: Runner, profile: &str, message_id: &str, r: &FeishuResource) -> std::result::Result<(String, Vec<u8>), &'static str> {
    let tmp_base = base(root).join(TMP);
    ensure_private_dir(&tmp_base).map_err(|_| REASON_NOT_FOUND)?;
    let tmp = tempfile::Builder::new().prefix("dl-").tempdir_in(&tmp_base).map_err(|_| REASON_NOT_FOUND)?;
    let mut args: Vec<String> = vec![];
    if !profile.is_empty() && profile != "default" { args.extend(["--profile".into(), profile.into()]); }
    args.extend(crate::runtime::strings(&["im", "+messages-resources-download", "--message-id", message_id, "--file-key", &r.key, "--type", if r.image { "image" } else { "file" }, "--as", "user"]));
    run(&args, tmp.path()).map_err(|_| REASON_NOT_FOUND)?;
    let mut files: Vec<(String, PathBuf)> = fs::read_dir(tmp.path()).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
    files.sort();
    let (fname, path) = files.into_iter().next().ok_or(REASON_NOT_FOUND)?;
    let bytes = read_regular(&path, MAX_FILE_BYTES)?;
    // Images carry no name in the message: keep the downloaded file's extension.
    let name = if r.image && !r.name.contains('.') { format!("{}.{}", r.name, ext_of(&fname)) } else { r.name.clone() };
    Ok((name, bytes))
}

fn reference_feishu(root: &Path, domain: &str, sid: &str, row: &Value, dir: &Path, run: Runner) -> Result<()> {
    if read_manifest(dir).is_some() { return Ok(()); }
    let message_id = s(&row["id"]);
    if !message_id.starts_with("om_") || message_id.len() > 128 || !message_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
        return Err("飞书消息 id 无效".into());
    }
    let resources = feishu_resources(&s(&row["content"]));
    let profile = feishu_profile(root, domain);
    let (mut fetched, mut missing) = (vec![], vec![]);
    for (i, r) in resources.iter().enumerate() {
        if i >= MAX_PER_MESSAGE { missing.push(Unavailable { name: r.name.clone(), size: 0, reason: REASON_OVER_LIMIT.into() }); continue; }
        match download_feishu(root, run, &profile, &message_id, r) {
            Ok(f) => fetched.push(f),
            Err(reason) => missing.push(Unavailable { name: r.name.clone(), size: 0, reason: reason.into() }),
        }
    }
    let _lock = Lock::acquire(root, LOCK)?;
    for (name, bytes) in fetched {
        if let Err(r) = store_in(dir, sid, KIND_FEISHU, &name, &bytes, Match::exact()) {
            missing.push(Unavailable { name: clean_name(&name), size: bytes.len() as u64, reason: r.into() });
        }
    }
    upsert_manifest(dir, sid, KIND_FEISHU, domain, missing)?;
    Ok(())
}

/// `[文件] 标题` lines and `[图片]` markers of a WeChat message (what the vault parser writes).
pub fn wechat_mentions(content: &str) -> Vec<String> {
    let mut out = vec![];
    for line in content.lines() {
        let t = line.trim();
        if let Some(title) = t.strip_prefix("[文件]") { out.push(clean_name(title)); } else if t.contains("[图片]") { out.push("[图片]".into()); }
    }
    out
}

// ---------------------------------------------------------------------------
// Sibling file messages (design task-sessions.md §11.9)
// ---------------------------------------------------------------------------

/// A todo's source text often only talks about files ("看下两个需求文档") or screenshots that were sent as separate
/// messages of the same chat. Window around each source message in which such file/image messages are looked for.
pub const SIBLING_WINDOW_SECS: i64 = 24 * 3600;
/// Tight burst window within which an image sent alongside the cited message by the same speaker is auto-attached
/// even when the text only says "看下这里 / 这个怎么处理" without explicitly naming "截图".
pub const SIBLING_IMAGE_BURST_SECS: u64 = 10 * 60;
/// Sibling file messages a card takes (their own budget, apart from the todo's own source messages).
pub const MAX_SIBLING_FILES: usize = 5;
/// Sibling image messages (screenshots) a card takes (separate budget so screenshots never crowd out documents).
pub const MAX_SIBLING_IMAGES: usize = 4;
/// Generic words that make a text "talk about files" (lower case; ASCII ones match whole words, plural `s` allowed).
const FILE_WORDS: &[&str] = &["文档", "文件", "附件", "表格", "资料", "file", "attachment", "doc", "document", "spreadsheet"];
/// Words that make a text "talk about screenshots / images" across the ±24 h chat window.
const IMAGE_WORDS: &[&str] = &["截图", "图片", "配图", "照片", "看图", "如图", "报错图", "screenshot", "photo", "picture", "pic"];

/// One file of a message in a source message's chat (a Feishu message with several files gives several).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiblingFile {
    pub source_id: String,
    /// Cleaned file name as the message announces it.
    pub name: String,
    /// Seconds between this message and the source message it was found for.
    pub distance: u64,
    /// Something is already stored for this message in the card's domain.
    pub stored: bool,
}

fn has_file_word(text: &str) -> bool {
    has_keyword(text, FILE_WORDS)
}

pub fn has_image_word(text: &str) -> bool {
    has_keyword(text, IMAGE_WORDS)
}

fn has_keyword(text: &str, dict: &[&str]) -> bool {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    dict.iter().any(|k| if k.is_ascii() { words.iter().any(|w| w == k || w.strip_suffix('s') == Some(k)) } else { lower.contains(k) })
}

/// `text` names the file: its full name, or its stem when that is at least 3 characters long (case-insensitive).
fn names_file(text_lower: &str, name: &str) -> bool {
    let n = name.trim().to_lowercase();
    if n.is_empty() { return false; }
    let stem = n.rsplit_once('.').map(|(s, _)| s.trim()).filter(|s| !s.is_empty()).unwrap_or(&n);
    text_lower.contains(&n) || (stem.chars().count() >= 3 && text_lower.contains(stem))
}

/// Picks the sibling file messages a card takes: the files whose name `text` mentions, else — when `text` talks about
/// files generically ([`FILE_WORDS`]) — every file of the window. One message per file name (a copy already stored
/// wins, then the one closest in time to its source message), closest first, at most `cap`. Returns source ids.
pub fn select_sibling_files(cands: &[SiblingFile], text: &str, cap: usize) -> Vec<String> {
    let lower = text.to_lowercase();
    let named: Vec<&SiblingFile> = cands.iter().filter(|c| names_file(&lower, &c.name)).collect();
    let pool = if !named.is_empty() { named } else if has_file_word(text) { cands.iter().collect() } else { vec![] };
    let mut best: Vec<&SiblingFile> = vec![];
    for c in pool {
        let key = c.name.trim().to_lowercase();
        match best.iter_mut().find(|b| b.name.trim().to_lowercase() == key) {
            Some(b) => {
                let better = (!c.stored, c.distance, &c.source_id) < (!b.stored, b.distance, &b.source_id);
                if better { *b = c; }
            }
            None => best.push(c),
        }
    }
    best.sort_by(|a, b| a.distance.cmp(&b.distance).then_with(|| a.source_id.cmp(&b.source_id)));
    let mut out: Vec<String> = vec![];
    for c in best { if out.len() < cap && !out.contains(&c.source_id) { out.push(c.source_id.clone()); } }
    out
}

/// File names a chat row announces: WeChat `[文件] 标题` (file messages only, no images), Feishu `<file …/>` tags.
fn row_file_names(sid: &str, row: &Value) -> Vec<String> {
    match kind_of(sid) {
        Some(KIND_WECHAT) if row["msg_type"].as_i64().is_none_or(|t| t == 49) => wechat_mentions(&s(&row["content"])).into_iter().filter(|n| n != "[图片]" && !n.is_empty()).take(1).collect(),
        Some(KIND_FEISHU) => feishu_resources(&s(&row["content"])).into_iter().filter(|r| !r.image).map(|r| r.name).collect(),
        _ => vec![],
    }
}

/// Whether a chat row carries at least one collectable image (WeChat `msg_type == 3` or `[图片]`, Feishu `<image …/>`
/// or inline Markdown `![](img_v3_…)`).
fn row_has_image(sid: &str, row: &Value) -> bool {
    match kind_of(sid) {
        Some(KIND_WECHAT) => row["msg_type"].as_i64() == Some(3) || wechat_mentions(&s(&row["content"])).iter().any(|n| n == "[图片]"),
        Some(KIND_FEISHU) => feishu_resources(&s(&row["content"])).iter().any(|r| r.image),
        _ => false,
    }
}

fn same_row_speaker(a: &Value, b: &Value) -> bool {
    let (da, db) = (s(&a["direction"]), s(&b["direction"]));
    if !da.is_empty() && !db.is_empty() && da != db { return false; }
    if da == "out" && db == "out" { return true; }
    let (sa, sb) = (s(&a["sender_id"]).trim().to_string(), s(&b["sender_id"]).trim().to_string());
    if !sa.is_empty() && !sb.is_empty() { return sa == sb; }
    let (na, nb) = (s(&a["sender"]).trim().to_string(), s(&b["sender"]).trim().to_string());
    if !na.is_empty() && !nb.is_empty() { return na == nb; }
    true
}

/// Sibling file and screenshot messages for a card of `domain` drafted from a todo (design §11.9):
/// - File messages of the same chat and domain within ±24 h of each WeChat / Feishu source, selected by
///   [`select_sibling_files`] against `text`.
/// - Image / screenshot messages of the same chat and domain: picked when sent in a tight ±10 min burst by the same
///   speaker as the source message, or within ±24 h when `text` mentions screenshots / images ([`has_image_word`]).
///
/// Source ids already in `source_ids` are never returned.
pub fn sibling_sources(root: &Path, domain: &str, source_ids: &[String], text: &str) -> Vec<String> {
    let mut cands: Vec<SiblingFile> = vec![];
    let mut img_cands: Vec<(u64, bool, String)> = vec![];
    let mut stored_cache: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let mut is_stored = |rid: &str| -> bool {
        *stored_cache.entry(rid.to_string()).or_insert_with(|| !list(root, domain, rid).items.is_empty())
    };
    let wants_images = has_image_word(text);
    let own: HashSet<&str> = source_ids.iter().map(|s| s.trim()).collect();
    for sid in source_ids.iter().map(|s| s.trim()).filter(|s| matches!(kind_of(s), Some(KIND_WECHAT | KIND_FEISHU))) {
        let Some(n) = evidence::chat_neighbours(root, sid, SIBLING_WINDOW_SECS) else { continue };
        if n.domain != domain { continue; }
        for (at, row) in &n.rows {
            let rid = s(&row["id"]).trim().to_string();
            if rid.is_empty() || own.contains(rid.as_str()) || kind_of(&rid) != kind_of(sid) { continue; }
            let distance = (at - n.at).unsigned_abs();
            for name in row_file_names(&rid, row) {
                match cands.iter_mut().find(|c| c.source_id == rid && c.name == name) {
                    Some(c) => c.distance = c.distance.min(distance),
                    None => {
                        let stored = is_stored(&rid);
                        cands.push(SiblingFile { stored, source_id: rid.clone(), name, distance });
                    }
                }
            }
            if row_has_image(&rid, row) {
                let same_speaker = same_row_speaker(&n.source_row, row);
                if wants_images || (distance <= SIBLING_IMAGE_BURST_SECS && same_speaker) {
                    let stored = is_stored(&rid);
                    match img_cands.iter_mut().find(|(_, _, id)| *id == rid) {
                        Some((d, st, _)) => { *d = (*d).min(distance); *st |= stored; }
                        None => img_cands.push((distance, stored, rid)),
                    }
                }
            }
        }
    }
    let mut out = select_sibling_files(&cands, text, MAX_SIBLING_FILES);
    img_cands.sort_by(|a, b| (!a.1, a.0, &a.2).cmp(&(!b.1, b.0, &b.2)));
    for (_, _, rid) in img_cands.into_iter().take(MAX_SIBLING_IMAGES) {
        if !out.contains(&rid) { out.push(rid); }
    }
    out
}

/// Only `not_found` misses (WeChat had not downloaded the file yet) are worth another look.
fn retryable_miss(m: &Manifest) -> bool { !m.unavailable.is_empty() && m.unavailable.iter().all(|u| u.reason == REASON_NOT_FOUND) }

/// Writes an empty manifest so a source counts as attempted without listing anything (a chat the WeChat privacy
/// policy denies: neither files nor their names are recorded).
#[cfg_attr(not(feature = "wechat-vault"), allow(dead_code))]
pub(crate) fn mark_attempted(root: &Path, domain: &str, source_id: &str, kind: &str) -> Result<()> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let _lock = Lock::acquire(root, LOCK)?;
    upsert_manifest(&domain_source_dir(root, domain, source_id), source_id, kind, domain, vec![]).map(|_| ())
}

/// WeChat collection (design §11.3, attempted once per source and domain). The private `wechat-vault` build matches
/// the row's file / image in the WeChat container (`vault::attach`: size must equal `totallen`; several equal sizes
/// → closest time; none → owner picks among candidates) and stores them with [`store_file`] using a [`Match`]
/// (`exact` / `size_time`, or `ambiguous` + `candidates` + `group`, one stored file per candidate), recording misses
/// with [`record_unavailable`]; denied chats are never collected. The public build cannot read the WeChat
/// container, so every mention is listed as `unsupported`; so are those of collector plugin messages (`wx4:`) in any
/// build.
pub fn collect_wechat(root: &Path, domain: &str, source_id: &str, row: &Value) -> Result<()> {
    let dir = domain_source_dir(root, domain, source_id);
    if let Some(m) = read_manifest(&dir) {
        // WeChat downloads files lazily: a source that only recorded `not_found` (nothing stored) is retried when it is
        // referenced again (card drafted), so a file the owner opened later is picked up. The tick never gets here for
        // collected sources.
        if !cfg!(feature = "wechat-vault") || !retryable_miss(&m) || !list(root, domain, source_id).items.is_empty() { return Ok(()); }
        let _lock = Lock::acquire(root, LOCK)?;
        let _ = fs::remove_file(dir.join(MANIFEST));
    }
    #[cfg(feature = "wechat-vault")]
    if !crate::wechat_policy::is_plugin_id(source_id.trim()) { return crate::vault::attach::collect(root, domain, source_id.trim(), row); }
    let mentions = wechat_mentions(&s(&row["content"]));
    if mentions.is_empty() { return Ok(()); }
    let _lock = Lock::acquire(root, LOCK)?;
    upsert_manifest(&dir, source_id, KIND_WECHAT, domain, mentions.into_iter().map(|name| Unavailable { name, size: 0, reason: REASON_UNSUPPORTED.into() }).collect())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Periodic sweep + retention
// ---------------------------------------------------------------------------

fn is_active_card(p: &crate::proposals::ActionProposal) -> bool {
    matches!(p.status.as_str(), "pending_approval" | "executing")
        || (p.status == "executed" && p.receipt.as_ref().is_none_or(|r| r.workspace_reclaimed_at.is_none()))
}

/// Source ids still referenced in `domain` by an open todo or an active card (pending, running, or executed and
/// not yet reclaimed). `None` when the todos cannot be read (retention then keeps everything).
fn referenced_sources(root: &Path, domain: &str) -> Option<HashSet<String>> {
    let mut out: HashSet<String> = HashSet::new();
    for t in Todos::new(root).list(domain, true).ok()? {
        if !t.done && !t.rejected {
            out.insert(format!("upload:{}", t.id));
            out.extend(t.source_ids);
        }
    }
    for p in crate::proposals::read_domain_proposals(root, domain).into_iter().filter(is_active_card) {
        out.extend(p.payload.inputs.iter().filter(|i| i.kind == crate::task_session::INPUT_SOURCE).map(|i| i.source_id.clone()));
        // Sibling file messages (§11.9) a card is still waiting for or offers a pick from.
        out.extend(p.payload.source_attachments.iter().map(|n| n.source_id.clone()));
        out.extend(p.source_ids);
    }
    Some(out)
}

/// Deletes expired cache entries (24 h after triage, 7 days untriaged), domain copies unreferenced for 7 days and
/// stale download temp dirs. Returns counts.
pub fn gc(root: &Path, at: DateTime<FixedOffset>) -> Value {
    let b = base(root);
    if !b.is_dir() { return json!({"cache_removed": 0, "domain_removed": 0}); }
    let Ok(_lock) = Lock::acquire(root, LOCK) else { return json!({"error": "lock"}) };
    let (mut cache_removed, mut domain_removed) = (0usize, 0usize);
    let dirs = |p: &Path| -> Vec<PathBuf> {
        fs::read_dir(p).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
    };
    let mtime = |p: &Path| fs::symlink_metadata(p).ok().and_then(|m| m.modified().ok()).map(|t| DateTime::<Local>::from(t).fixed_offset());
    for acct in dirs(&b.join(CACHE)) {
        for d in dirs(&acct) {
            let m = read_manifest(&d);
            let expires = match m.as_ref() {
                Some(m) => match m.triaged_at.as_deref().and_then(parse_at) {
                    Some(t) => Some(t + Duration::hours(CACHE_TTL_HOURS)),
                    None => parse_at(&m.collected_at).map(|c| c + Duration::days(UNTRIAGED_MAX_DAYS)),
                },
                None => mtime(&d).map(|t| t + Duration::days(UNTRIAGED_MAX_DAYS)),
            };
            if expires.is_some_and(|e| e <= at) && fs::remove_dir_all(&d).is_ok() { cache_removed += 1; }
        }
        let _ = fs::remove_dir(&acct);
    }
    for ddir in dirs(&b) {
        let Some(domain) = ddir.file_name().and_then(|n| n.to_str()).filter(|n| valid_dir_name(n)).map(str::to_string) else { continue };
        let Some(refs) = referenced_sources(root, &domain) else { continue };
        for d in dirs(&ddir) {
            let Some(mut m) = read_manifest(&d) else { continue };
            if refs.contains(&m.source_id) {
                if m.unreferenced_since.take().is_some() { let _ = write_manifest(&d, &m); }
                continue;
            }
            match m.unreferenced_since.as_deref().and_then(parse_at) {
                Some(since) if since + Duration::days(RETENTION_DAYS) <= at => { if fs::remove_dir_all(&d).is_ok() { domain_removed += 1; } }
                Some(_) => {}
                None => { m.unreferenced_since = Some(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)); let _ = write_manifest(&d, &m); }
            }
        }
    }
    for d in dirs(&b.join(TMP)) {
        if mtime(&d).is_some_and(|t| t + Duration::hours(1) <= at) { let _ = fs::remove_dir_all(&d); }
    }
    json!({"cache_removed": cache_removed, "domain_removed": domain_removed})
}

/// Copies / downloads attachments for open todos that have not been collected yet (mail: when a cache entry
/// exists; Feishu / WeChat: at most a few downloads per tick).
fn sweep_references(root: &Path) -> usize {
    if collection_blocked(root) { return 0; }
    let Ok(reg) = Todos::new(root).registry() else { return 0 };
    let (mut done, mut downloads) = (0usize, 0usize);
    for d in &reg.domains {
        let Ok(todos) = Todos::new(root).list(&d.id, false) else { continue };
        let mut seen: HashSet<String> = HashSet::new();
        for sid in todos.iter().filter(|t| !t.done && !t.rejected).flat_map(|t| t.source_ids.iter()) {
            if !seen.insert(sid.clone()) || collected(root, &d.id, sid) { continue; }
            let go = match kind_of(sid) {
                Some(KIND_MAIL) => !cache_dirs_for(root, sid).is_empty(),
                Some(_) if downloads < SWEEP_DOWNLOADS_PER_TICK => { downloads += 1; true }
                _ => false,
            };
            if go && reference(root, sid, &d.id).is_ok() { done += 1; }
        }
    }
    done
}

/// Reminders-tick housekeeping: reference sweep for open todos, then retention.
pub fn tick(root: &Path, dry: bool) -> Value {
    if dry { return json!({"dry_run": true}); }
    let referenced = sweep_references(root);
    let mut out = gc(root, now());
    out["referenced"] = json!(referenced);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn root() -> tempfile::TempDir {
        root_with_domains(json!([
            {"id": "work", "label": "Work", "inbox_dir": "inbox/work"},
            {"id": "side", "label": "Side", "inbox_dir": "inbox/side", "is_default": true},
        ]))
    }
    fn mail_snapshot(r: &Path, inbox: &str, records: Value) {
        util::write_json(&r.join(inbox).join("mail/main/latest.json"), &json!({"messages": records})).unwrap();
    }
    fn feishu_rows(r: &Path, inbox: &str, rows: &[Value]) {
        util::append_jsonl(&r.join(inbox).join("feishu").join(format!("{}.jsonl", Local::now().format("%Y-%m-%d"))), rows).unwrap();
    }
    fn no_run(_: &[String], _: &Path) -> Result<()> { panic!("no download expected") }

    #[test]
    fn mail_cache_reference_copies_into_the_domain_and_refuses_other_domains() {
        let tmp = root();
        let r = tmp.path();
        let id = "mail:aaaaaaaaaaaa";
        mail_snapshot(r, "inbox/work", json!([{"id": id, "subject": "s", "attachments": [{"name": "plan.pdf", "size": 9}, {"name": "big.zip", "size": 30_000_000}]}]));
        let parts = vec![Part::fetched("../../evil/plan.pdf", b"%PDF-plan".to_vec()), Part::missing("big.zip", 30_000_000, REASON_TOO_LARGE)];
        assert_eq!(cache_mail(r, "work_mail_main", "work", id, parts).unwrap(), 1);
        let cdir = cache_dir(r, "work_mail_main", id);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&cdir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // Names never reach the disk: content hash + sanitized extension only.
        let files: Vec<String> = fs::read_dir(&cdir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(files.iter().all(|f| !f.contains("evil") && !f.contains("plan")), "{files:?}");

        let err = reference_with(r, id, "side", &no_run).unwrap_err();
        assert!(err.contains("其他域"), "{err}");
        let got = reference_with(r, id, "work", &no_run).unwrap();
        assert_eq!(got.items.len(), 1);
        let m = &got.items[0];
        assert_eq!((m.original_name.as_str(), m.ext.as_str(), m.size, m.source_kind.as_str(), m.matched.kind.as_str()), ("plan.pdf", "pdf", 9, "mail", "exact"));
        assert_eq!(got.unavailable, vec![Unavailable { name: "big.zip".into(), size: 30_000_000, reason: "too_large".into() }]);
        let (meta, path) = lookup(r, "work", id, &m.sha256).unwrap();
        assert_eq!((fs::read(&path).unwrap(), meta.sha256.len()), (b"%PDF-plan".to_vec(), 64));
        assert!(path.starts_with(r.join("state/attachments/work")));
        assert!(lookup(r, "side", id, &m.sha256).is_none() && lookup(r, "work", id, "../x").is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }

        // Cache expiry deletes the cache only; the domain copy stays while referenced.
        mark_triaged(r, &[id.to_string(), "wx3:1".into()]);
        assert!(read_manifest(&cdir).unwrap().triaged_at.is_some());
        let later = now() + Duration::hours(CACHE_TTL_HOURS + 1);
        assert_eq!(gc(r, later)["cache_removed"], 1);
        assert!(!cdir.exists() && lookup(r, "work", id, &m.sha256).is_some());
    }

    #[test]
    fn untriaged_cache_is_held_up_to_seven_days_and_missing_cache_lists_expired() {
        let tmp = root();
        let r = tmp.path();
        let id = "mail:bbbbbbbbbbbb";
        cache_mail(r, "acct", "work", id, vec![Part::fetched("a.txt", b"hello".to_vec())]).unwrap();
        assert_eq!(gc(r, now() + Duration::days(3))["cache_removed"], 0);
        assert_eq!(gc(r, now() + Duration::days(UNTRIAGED_MAX_DAYS) + Duration::minutes(1))["cache_removed"], 1);
        mail_snapshot(r, "inbox/work", json!([{"id": id, "attachments": [{"name": "a.txt", "size": 5}]}]));
        let got = reference_with(r, id, "work", &no_run).unwrap();
        assert!(got.items.is_empty() && got.unavailable[0].reason == REASON_EXPIRED);
        // Triage finishing with the message (ledger commit) starts the 24-hour clock.
        let id2 = "mail:dddddddddddd";
        cache_mail(r, "acct", "work", id2, vec![Part::fetched("b.txt", b"b".to_vec())]).unwrap();
        crate::triage_ledger::commit_direct(r, "evt-att", "work", &[id2.to_string()]).unwrap();
        assert!(read_manifest(&cache_dir(r, "acct", id2)).unwrap().triaged_at.is_some());
        assert_eq!(gc(r, now() + Duration::hours(CACHE_TTL_HOURS) + Duration::minutes(1))["cache_removed"], 1);
    }

    #[test]
    fn caps_symlinks_and_redaction_mode() {
        let tmp = root();
        let r = tmp.path();
        let sid = "om_cap1";
        feishu_rows(r, "inbox/work", &[json!({"id": sid, "content": "x"})]);
        for i in 0..MAX_PER_MESSAGE { store_bytes(r, "work", sid, KIND_FEISHU, &format!("f{i}.txt"), format!("{i}").as_bytes(), Match::exact()).unwrap(); }
        assert_eq!(store_bytes(r, "work", sid, KIND_FEISHU, "eleven.txt", b"11", Match::exact()).unwrap_err(), REASON_OVER_LIMIT);
        let l = list(r, "work", sid);
        assert_eq!((l.items.len(), l.unavailable[0].name.as_str(), l.unavailable[0].reason.as_str()), (MAX_PER_MESSAGE, "eleven.txt", "over_limit"));
        assert!(store_bytes(r, "nope", sid, KIND_FEISHU, "x", b"x", Match::exact()).is_err());

        #[cfg(unix)]
        {
            let outside = r.join("outside.txt");
            fs::write(&outside, b"secret").unwrap();
            let link = r.join("link.txt");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert_eq!(store_file(r, "work", "om_cap2", KIND_FEISHU, "link.txt", &link, Match::exact()).unwrap_err(), REASON_NOT_FOUND);
        }

        util::write_json(&r.join("config/wxvault3.json"), &json!({"redaction_mode": "strict"})).unwrap();
        assert!(collection_blocked(r));
        assert_eq!(store_bytes(r, "work", "om_cap3", KIND_FEISHU, "a.txt", b"a", Match::exact()).unwrap_err(), REASON_REDACTION);
        assert_eq!(cache_mail(r, "acct", "work", "mail:cccccccccccc", vec![Part::fetched("a", b"a".to_vec())]).unwrap(), 0);
        feishu_rows(r, "inbox/work", &[json!({"id": "om_cap4", "content": "<file key=\"file_v3_k\" name=\"q.xlsx\"/>"})]);
        let v = reference_with(r, "om_cap4", "work", &no_run).unwrap();
        assert!(v.items.is_empty() && v.unavailable[0].reason == REASON_REDACTION && v.unavailable[0].name == "q.xlsx");
        util::write_json(&r.join("config/wxvault3.json"), &json!({"redaction_mode": "standard"})).unwrap();
        assert!(!collection_blocked(r));
    }

    #[test]
    fn feishu_files_download_once_through_lark_cli_into_a_temp_dir() {
        let tmp = root();
        let r = tmp.path();
        let sid = "om_feishu01";
        feishu_rows(r, "inbox/work", &[json!({"id": sid, "content": "见附件 <file key=\"file_v3_abc-1\" name=\"报价单.xlsx\"/> 和 <image key='img_v3_9'/> <file key=\"bad key\"/>"})]);
        assert_eq!(feishu_resources("<file key=\"file_v3_abc-1\" name=\"报价单.xlsx\"/><image key='img_v3_9'/><file name=\"x\" key=k2>"),
            vec![FeishuResource { key: "file_v3_abc-1".into(), name: "报价单.xlsx".into(), image: false }, FeishuResource { key: "img_v3_9".into(), name: "image".into(), image: true }, FeishuResource { key: "k2".into(), name: "x".into(), image: false }]);
        let calls = std::cell::RefCell::new(vec![]);
        let run = |args: &[String], cwd: &Path| -> Result<()> {
            calls.borrow_mut().push(args.join(" "));
            assert!(cwd.starts_with(r.join("state/attachments/_tmp")));
            let key = args[args.iter().position(|a| a == "--file-key").unwrap() + 1].clone();
            if key == "img_v3_9" { fs::write(cwd.join("img_v3_9.png"), b"\x89PNG").unwrap(); } else { fs::write(cwd.join("downloaded"), b"xlsx-bytes").unwrap(); }
            Ok(())
        };
        let got = reference_with(r, sid, "work", &run).unwrap();
        let names: Vec<&str> = got.items.iter().map(|m| m.original_name.as_str()).collect();
        assert!(names.contains(&"报价单.xlsx") && names.contains(&"image.png"), "{names:?}");
        let c = calls.borrow().clone();
        assert_eq!(c.len(), 2);
        assert!(c[0].starts_with("im +messages-resources-download --message-id om_feishu01 --file-key file_v3_abc-1 --type file --as user"), "{c:?}");
        assert!(c[1].contains("--type image"));
        // Attempted once: a second reference does not download again; other domains are refused.
        reference_with(r, sid, "work", &no_run).unwrap();
        assert!(reference_with(r, sid, "side", &no_run).is_err());
        // Download failure is recorded as not_found.
        feishu_rows(r, "inbox/work", &[json!({"id": "om_feishu02", "content": "<file key=\"k\" name=\"a.pdf\"/>"})]);
        let fail = |_: &[String], _: &Path| -> Result<()> { Err("rc=1".into()) };
        let got = reference_with(r, "om_feishu02", "work", &fail).unwrap();
        assert_eq!(got.unavailable, vec![Unavailable { name: "a.pdf".into(), size: 0, reason: "not_found".into() }]);
        assert!(fs::read_dir(r.join("state/attachments/_tmp")).unwrap().next().is_none(), "temp dirs are removed");
    }

    #[test]
    fn wechat_mentions_are_unsupported_in_the_public_build() {
        let tmp = root();
        let r = tmp.path();
        // Private builds read the vault policy: keep its data / container dirs inside the temp root.
        util::write_json(&r.join("config/wxvault3.json"), &json!({"data_dir": r.join("vault"), "wechat_base_dir": r.join("wechat")})).unwrap();
        // A row without the `wx_*` locators or a chat username is unsupported in both builds.
        util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", Local::now().format("%Y-%m-%d"))), &[json!({"id": "wx3:77", "domain": "work", "content": "[文件] 合同.pdf"})]).unwrap();
        let got = reference_with(r, "wx3:77", "work", &no_run).unwrap();
        assert_eq!(got.unavailable, vec![Unavailable { name: "合同.pdf".into(), size: 0, reason: "unsupported".into() }]);
        assert_eq!(got.source_kind, "wechat");
    }

    fn sib(id: &str, name: &str, distance: u64, stored: bool) -> SiblingFile { SiblingFile { source_id: id.into(), name: name.into(), distance, stored } }

    #[test]
    fn sibling_selection_prefers_named_files_then_generic_mentions_one_copy_per_name() {
        let cands = vec![
            sib("wx3:old-xls", "小词文档格式.xls", 42_000, false), sib("wx3:new-xls", "小词文档格式.xls", 120, false),
            sib("wx3:old-docx", "新建 DOCX 文档.docx", 41_900, true), sib("wx3:new-docx", "新建 DOCX 文档.docx", 100, false),
            sib("wx3:other", "旅行计划.pdf", 50, false),
        ];
        // Named (stem, case-insensitive): only that file; the closer copy wins.
        assert_eq!(select_sibling_files(&cands, "按 小词文档格式 整理", 5), ["wx3:new-xls"]);
        assert_eq!(select_sibling_files(&cands, "see 新建 docx 文档.DOCX", 5), ["wx3:old-docx"], "a stored copy wins over a closer one");
        // Generic mention: every file of the window, one per name, closest first.
        assert_eq!(select_sibling_files(&cands, "查看两个需求文档", 5), ["wx3:other", "wx3:new-xls", "wx3:old-docx"]);
        assert_eq!(select_sibling_files(&cands, "Check the attached spreadsheets", 2), ["wx3:other", "wx3:new-xls"], "capped");
        assert!(select_sibling_files(&cands, "需要做一个采集的工具", 5).is_empty(), "no file talk: nothing");
        assert!(select_sibling_files(&cands, "update the profile docker image", 5).is_empty(), "whole words only");
        assert!(has_file_word("Files attached") && has_file_word("见附件") && !has_file_word("documentary"));
    }

    #[test]
    fn sibling_sources_stay_in_the_same_chat_domain_and_window() {
        let tmp = root();
        let r = tmp.path();
        let now = Local::now().fixed_offset();
        let at = |h: i64| (now - Duration::hours(h)).to_rfc3339();
        let wx = |id: &str, chat: &str, domain: &str, h: i64, content: &str| json!({"id": id, "domain": domain, "chat_username": chat, "timestamp": at(h), "msg_type": if content.starts_with("[文件]") { 49 } else { 1 }, "content": content});
        util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", now.format("%Y-%m-%d"))), &[
            wx("wx3:src", "chat_a", "work", 1, "需要做一个采集的工具，看下两个需求文档"),
            wx("wx3:f1", "chat_a", "work", 12, "[文件] 小词文档格式.xls"),
            wx("wx3:f2", "chat_a", "work", 2, "[文件] 小词文档格式.xls"),
            wx("wx3:f3", "chat_a", "work", 2, "[文件] 新建 DOCX 文档.docx"),
            wx("wx3:img", "chat_a", "work", 2, "[图片]"),
            wx("wx3:other-chat", "chat_b", "work", 2, "[文件] 别的群.pdf"),
            wx("wx3:other-domain", "chat_a", "side", 2, "[文件] 私事.pdf"),
            wx("wx3:too-old", "chat_a", "work", 30, "[文件] 很早.pdf"),
        ]).unwrap();
        let sids = vec!["wx3:src".to_string()];
        let got = sibling_sources(r, "work", &sids, "看下两个需求文档");
        assert_eq!(got, ["wx3:f2", "wx3:f3"], "same chat + domain + window, one copy per name (nearest)");
        assert!(sibling_sources(r, "side", &sids, "需求文档").is_empty(), "the source belongs to another domain");
        assert!(sibling_sources(r, "work", &sids, "需要做一个采集的工具").is_empty());
        // Already stored copy wins; source ids of the todo itself are never siblings.
        store_bytes(r, "work", "wx3:f1", KIND_WECHAT, "小词文档格式.xls", b"xls", Match::exact()).unwrap();
        assert_eq!(sibling_sources(r, "work", &sids, "小词文档格式"), ["wx3:f1"]);
        assert_eq!(sibling_sources(r, "work", &["wx3:src".into(), "wx3:f1".into()], "小词文档格式"), ["wx3:f2"]);
        // Feishu: same chat_id of the source domain's inbox only.
        let ct = |h: i64| (now - Duration::hours(h)).format("%Y-%m-%d %H:%M:%S").to_string();
        feishu_rows(r, "inbox/work", &[
            json!({"id": "om_src", "chat_id": "oc_1", "create_time": ct(1), "content": "附件是报价"}),
            json!({"id": "om_file", "chat_id": "oc_1", "create_time": ct(3), "content": "<file key=\"k1\" name=\"报价.xlsx\"/>"}),
            json!({"id": "om_img", "chat_id": "oc_1", "create_time": ct(3), "content": "<image key=\"k2\"/>"}),
            json!({"id": "om_far", "chat_id": "oc_2", "create_time": ct(3), "content": "<file key=\"k3\" name=\"别的.xlsx\"/>"}),
        ]);
        feishu_rows(r, "inbox/side", &[json!({"id": "om_side", "chat_id": "oc_1", "create_time": ct(3), "content": "<file key=\"k4\" name=\"私.xlsx\"/>"})]);
        assert_eq!(sibling_sources(r, "work", &["om_src".into()], "附件是报价"), ["om_file"]);
    }

    #[test]
    fn a_card_drafted_from_a_todo_takes_the_chat_s_file_messages() {
        let tmp = root();
        let r = tmp.path();
        // Private builds read the vault policy: keep its data / container dirs inside the temp root.
        util::write_json(&r.join("config/wxvault3.json"), &json!({"data_dir": r.join("vault"), "wechat_base_dir": r.join("wechat")})).unwrap();
        let now = Local::now().fixed_offset();
        let row = |id: &str, h: i64, content: &str| json!({"id": id, "domain": "work", "chat_username": "wxid_peer", "timestamp": (now - Duration::hours(h)).to_rfc3339(), "msg_type": if content.starts_with("[文件]") { 49 } else { 1 }, "content": content});
        util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", now.format("%Y-%m-%d"))), &[
            row("wx3:901", 1, "需要做一个采集的工具"), row("wx3:902", 2, "[文件] 小词文档格式.xls"), row("wx3:903", 2, "[文件] 新建 DOCX 文档.docx"),
        ]).unwrap();
        let store = Todos::new(r);
        let tid = s(&store.add("work", "triage", "P2", "查看两个需求文档，做采集工具 `wx3:901`", &json!({})).unwrap()["todo"]["id"]);
        let card = crate::proposals::create_session_proposal(r, crate::proposals::CreateSessionProposalInput {
            domain: "work".into(), todo_id: Some(tid), created_by: "auto_triage".into(), title: "采集工具".into(), prompt: "按需求文档做采集工具".into(),
            workspace_kind: Some("session_dir".into()), ..Default::default()
        }).unwrap();
        let mut sids: Vec<&str> = card.payload.source_attachments.iter().map(|n| n.source_id.as_str()).collect();
        sids.sort();
        // Not downloaded / not collectable in this build: listed on the card by name, never silently dropped.
        assert_eq!(sids, ["wx3:902", "wx3:903"], "{:?}", card.payload.source_attachments);
        assert!(card.payload.source_attachments.iter().any(|n| n.name == "小词文档格式.xls"));
    }

    #[test]
    fn domain_copies_are_kept_while_referenced_and_removed_seven_days_after() {
        let tmp = root();
        let r = tmp.path();
        let sid = "om_keep01";
        feishu_rows(r, "inbox/work", &[json!({"id": sid, "content": "x"})]);
        store_bytes(r, "work", sid, KIND_FEISHU, "a.txt", b"a", Match::exact()).unwrap();
        let store = Todos::new(r);
        let res = store.add("work", "triage", "P2", &format!("跟进报价 `{sid}`"), &json!({})).unwrap();
        assert_eq!(res["ok"], true, "{res}");
        let dir = domain_source_dir(r, "work", sid);
        gc(r, now());
        assert!(read_manifest(&dir).unwrap().unreferenced_since.is_none());
        let tid = s(&res["todo"]["id"]);
        store.update("work", &tid, &json!({"done": true})).unwrap();
        gc(r, now());
        assert!(read_manifest(&dir).unwrap().unreferenced_since.is_some());
        assert_eq!(gc(r, now() + Duration::days(3))["domain_removed"], 0);
        assert_eq!(gc(r, now() + Duration::days(RETENTION_DAYS) + Duration::minutes(1))["domain_removed"], 1);
        assert!(!dir.exists());
    }

    #[test]
    fn feishu_markdown_inline_images_sibling_screenshots_and_todo_uploads_work() {
        let tmp = root();
        let r = tmp.path();
        // 1. Feishu rich-text Markdown inline images (`![...](img_v3_...)` / `![...](image_...)`) + XML tags.
        let res = feishu_resources("报错如图 ![截图A](img_v3_02ab_cd-ef12) 以及 ![](image_legacy99) 和 <image key=\"img_v3_xml01\"/>");
        let keys: Vec<&str> = res.iter().map(|it| { assert!(it.image); it.key.as_str() }).collect();
        assert_eq!(keys, ["img_v3_xml01", "img_v3_02ab_cd-ef12", "image_legacy99"]);

        // 2. Sibling screenshot collection: same-speaker burst (≤10 min) OR explicit image keyword within 24 h.
        let t0 = Local::now().fixed_offset();
        let iso = |mins: i64| (t0 - Duration::minutes(mins)).to_rfc3339();
        util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", t0.format("%Y-%m-%d"))), &[
            json!({"id": "wx3:burst_src", "domain": "work", "chat_username": "chat_img", "sender": "alice", "timestamp": iso(10), "msg_type": 1, "content": "线上登录报错了，帮看下"}),
            json!({"id": "wx3:burst_shot", "domain": "work", "chat_username": "chat_img", "sender": "alice", "timestamp": iso(8), "msg_type": 3, "content": "[图片]"}),
            json!({"id": "wx3:other_speaker_shot", "domain": "work", "chat_username": "chat_img", "sender": "bob", "timestamp": iso(9), "msg_type": 3, "content": "[图片]"}),
            json!({"id": "wx3:old_shot", "domain": "work", "chat_username": "chat_img", "sender": "alice", "timestamp": iso(120), "msg_type": 3, "content": "[图片]"}),
        ]).unwrap();
        let sids = vec!["wx3:burst_src".to_string()];
        // Without image keyword: only same-speaker burst screenshot within 10 min is collected.
        assert_eq!(sibling_sources(r, "work", &sids, "线上登录报错了，帮看下"), ["wx3:burst_shot"]);
        // With image keyword ("报错截图"): screenshots within 24 h in the same chat are also collected (nearest first).
        assert_eq!(
            sibling_sources(r, "work", &sids, "请结合报错截图排查"),
            ["wx3:other_speaker_shot", "wx3:burst_shot", "wx3:old_shot"],
        );

        // 3. Owner workbench upload (`upload:<todo_id>`) is domain-isolated and retained while the todo is open.
        let store = Todos::new(r);
        let tid = s(&store.add("work", "triage", "P1", "排查报错截图", &json!({})).unwrap()["todo"]["id"]);
        assert!(store_upload(r, "side", &tid, "shot.png", b"png-bytes").is_err(), "cross-domain upload must fail");
        let meta = store_upload(r, "work", &tid, "shot.png", b"png-bytes").unwrap();
        assert_eq!((meta.source_id.as_str(), meta.source_kind.as_str()), (format!("upload:{tid}").as_str(), KIND_UPLOAD));
        assert!(lookup(r, "work", &format!("upload:{tid}"), &meta.sha256).is_some());
        gc(r, now() + Duration::days(10));
        assert!(lookup(r, "work", &format!("upload:{tid}"), &meta.sha256).is_some(), "open todo keeps uploaded file");
    }
}
