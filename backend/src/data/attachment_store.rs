//! Where source-message attachments are kept (`docs/design/task-sessions.md` §11): their types and limits, the files of
//! each domain and the cache of mail attachments. Nothing is fetched here; [`crate::channels::attachments`] does that.
//!
//! Layout (data root, private 0700 / 0600):
//! - `state/attachments/<domain>/<source digest>/` — long-term, per domain: `<sha256>.<ext>` + `<sha256>.meta.json`
//!   per file and `manifest.json` (source id / kind, collection time, files that could not be collected with a
//!   reason, `unreferenced_since`). Files are named by content hash; the original name is only metadata.
//! - `state/attachments/_cache/<account digest>/<source digest>/` — mail attachments saved during sync. Kept 24 h
//!   after the message was triaged ([`mark_triaged`]), at most 7 days when it never is; `attachments::reference`
//!   *copies* what a todo / card needs into the domain directory, so an expired cache entry is simply deleted.
//!
//! Every write is a regular file created here (never through a symlink); every read checks the file is regular and
//! its size / hash match the sidecar. Contents are third-party data: never logged, never put into prompts.
//! Collection is off while the WeChat privacy policy is in `strict` redaction mode ([`collection_blocked`]).
use crate::{base::util::{self, Lock, Result, s}, data::{evidence, records::task::Candidate, todos::Todos}};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const DIR: &str = "state/attachments";
pub(crate) const CACHE: &str = "_cache";
pub(crate) const TMP: &str = "_tmp";
pub(crate) const MANIFEST: &str = "manifest.json";
const META_SUFFIX: &str = ".meta.json";
pub(crate) const LOCK: &str = "attachments.lock";

/// Per-file cap (same as a task-session input).
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Files kept per message; the rest is recorded by name and size only (`over_limit`).
pub const MAX_PER_MESSAGE: usize = 10;
const NAME_MAX_CHARS: usize = 200;

pub const KIND_MAIL: &str = "mail";
pub const KIND_FEISHU: &str = "feishu";
pub const KIND_WECHAT: &str = "wechat";
pub use crate::data::records::task::KIND_UPLOAD;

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

/// A file that may be the attachment of a WeChat message; `modified` in Unix seconds, 0 = unknown.
pub(crate) struct Located { pub name: String, pub path: PathBuf, pub modified: i64 }

// ---------------------------------------------------------------------------
// Paths and validation
// ---------------------------------------------------------------------------

pub(crate) fn base(root: &Path) -> PathBuf { root.join(DIR) }
pub fn source_digest(source_id: &str) -> String { util::sha256(source_id.trim(), 16) }
fn account_digest(account_key: &str) -> String { util::sha256(account_key.trim(), 12) }
/// Domain directory names are registry ids; `_cache` / `_tmp` can never be a domain directory.
pub(crate) fn valid_dir_name(d: &str) -> bool { util::valid_store_id(d) && !d.starts_with('_') }
pub(crate) fn domain_ok(root: &Path, domain: &str) -> bool {
    valid_dir_name(domain) && Todos::new(root).registry().is_ok_and(|r| r.domains.iter().any(|d| d.id == domain))
}
pub fn domain_source_dir(root: &Path, domain: &str, source_id: &str) -> PathBuf { base(root).join(domain).join(source_digest(source_id)) }
pub(crate) fn cache_dir(root: &Path, account_key: &str, source_id: &str) -> PathBuf { base(root).join(CACHE).join(account_digest(account_key)).join(source_digest(source_id)) }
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

pub(crate) fn ext_of(name: &str) -> String {
    let e = name.rsplit_once('.').map(|(_, e)| e.trim().to_ascii_lowercase()).unwrap_or_default();
    if valid_ext(&e) { e } else { "bin".into() }
}
pub(crate) fn clean_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let t: String = base.chars().filter(|c| !c.is_control()).collect();
    util::clip(t.trim(), NAME_MAX_CHARS)
}

/// Strict redaction mode of the WeChat privacy policy turns collection off for every source; an unreadable policy
/// counts as strict (fail closed).
pub fn collection_blocked(root: &Path) -> bool {
    match crate::base::wechat_policy::Policy::of_root(root) {
        Ok(p) => s(&p.raw["redaction_mode"]) == "strict",
        Err(_) => true,
    }
}

// ---------------------------------------------------------------------------
// Low-level file I/O (regular files only, never through a symlink)
// ---------------------------------------------------------------------------

pub(crate) fn ensure_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).map_err(|e| format!("无法创建附件目录：{e}"))?;
    if fs::symlink_metadata(dir).map_err(|e| e.to_string())?.file_type().is_symlink() { return Err("附件目录是符号链接，已拒绝".into()); }
    crate::base::platform::set_private_dir(dir);
    Ok(())
}

/// Reads a regular file (optionally capped at `max` bytes) without following symlinks (the opened inode must be the checked one).
pub(crate) fn read_regular(path: &Path, max: Option<u64>) -> std::result::Result<Vec<u8>, &'static str> {
    let md = fs::symlink_metadata(path).map_err(|_| REASON_NOT_FOUND)?;
    if !md.is_file() { return Err(REASON_NOT_FOUND); }
    if let Some(limit) = max && md.len() > limit { return Err(REASON_TOO_LARGE); }
    let mut f = crate::base::platform::open_regular_nofollow(path).map_err(|_| REASON_NOT_FOUND)?;
    let fmd = f.metadata().map_err(|_| REASON_NOT_FOUND)?;
    if !crate::base::platform::file_identity_matches(&md, &fmd) { return Err(REASON_NOT_FOUND); }
    let mut out = vec![];
    match max {
        Some(limit) => {
            Read::by_ref(&mut f).take(limit.saturating_add(1)).read_to_end(&mut out).map_err(|_| REASON_NOT_FOUND)?;
            if out.len() as u64 > limit { return Err(REASON_TOO_LARGE); }
        }
        None => {
            f.read_to_end(&mut out).map_err(|_| REASON_NOT_FOUND)?;
        }
    }
    Ok(out)
}

pub(crate) fn read_manifest(dir: &Path) -> Option<Manifest> {
    let p = dir.join(MANIFEST);
    if !fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) { return None; }
    util::read_typed::<Manifest>(&p).ok().flatten()
}
pub(crate) fn write_manifest(dir: &Path, m: &Manifest) -> Result<()> {
    util::write_private_json(&dir.join(MANIFEST), &serde_json::to_value(m).map_err(|e| e.to_string())?)
}

pub(crate) fn blob_path(dir: &Path, m: &Meta) -> PathBuf { dir.join(format!("{}.{}", m.sha256, m.ext)) }

/// Valid sidecars of a source directory whose file exists as a regular file of the recorded size.
pub(crate) fn read_metas(dir: &Path) -> Vec<Meta> {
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

#[derive(Clone, Copy, Debug)]
pub(crate) struct StoreLimits {
    pub max_bytes: Option<u64>,
    pub max_files: Option<usize>,
}
impl StoreLimits {
    pub const SOURCE: Self = Self { max_bytes: None, max_files: Some(MAX_PER_MESSAGE) };
    pub const UPLOAD: Self = Self { max_bytes: Some(MAX_FILE_BYTES), max_files: None };
}

/// A blob already hashed and written privately outside `attachments.lock`, ready for O(1) rename on publish.
pub(crate) struct StagedBlob {
    pub name: String,
    pub sha256: String,
    pub ext: String,
    pub size: u64,
    pub matched: Match,
    pub staged_path: PathBuf,
}

/// Private temp directory under `state/attachments/_tmp` (same filesystem as cache/domain dirs for atomic rename).
pub(crate) fn stage_dir(root: &Path) -> std::result::Result<tempfile::TempDir, &'static str> {
    let tmp_base = base(root).join(TMP);
    ensure_private_dir(&tmp_base).map_err(|_| REASON_NOT_FOUND)?;
    tempfile::Builder::new().prefix("dl-").tempdir_in(&tmp_base).map_err(|_| REASON_NOT_FOUND)
}

/// Streams a regular file (never through a symlink) into `stage_dir` in 64 KB chunks while computing SHA-256 once,
/// verifying it matches `expected_sha` (called outside `attachments.lock`).
pub(crate) fn stage_verified_copy(
    src: &Path,
    stage_dir: &Path,
    meta: &Meta,
    idx: usize,
) -> std::result::Result<StagedBlob, &'static str> {
    use sha2::{Digest, Sha256};
    let md = fs::symlink_metadata(src).map_err(|_| REASON_NOT_FOUND)?;
    if !md.is_file() || md.len() != meta.size { return Err(REASON_NOT_FOUND); }
    let mut f = crate::base::platform::open_regular_nofollow(src).map_err(|_| REASON_NOT_FOUND)?;
    let fmd = f.metadata().map_err(|_| REASON_NOT_FOUND)?;
    if !crate::base::platform::file_identity_matches(&md, &fmd) { return Err(REASON_NOT_FOUND); }
    let name = clean_name(&meta.original_name);
    let ext = ext_of(&name);
    let staged_path = stage_dir.join(format!("blob-{idx}.{ext}"));
    let mut out = crate::base::platform::create_new_private(&staged_path).map_err(|_| REASON_NOT_FOUND)?;
    let (mut hasher, mut buf, mut total) = (Sha256::new(), vec![0u8; 64 * 1024], 0u64);
    loop {
        let n = f.read(&mut buf).map_err(|_| REASON_NOT_FOUND)?;
        if n == 0 { break; }
        total += n as u64;
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|_| REASON_NOT_FOUND)?;
    }
    out.flush().map_err(|_| REASON_NOT_FOUND)?;
    let sha256 = format!("{:x}", hasher.finalize());
    if total != meta.size || sha256 != meta.sha256 {
        let _ = fs::remove_file(&staged_path);
        return Err(REASON_NOT_FOUND);
    }
    Ok(StagedBlob { name, sha256, ext, size: total, matched: meta.matched.clone(), staged_path })
}

/// Hashes and writes `bytes` privately into `stage_dir` (called outside `attachments.lock`).
pub(crate) fn stage_bytes(stage_dir: &Path, name: &str, bytes: &[u8], matched: Match, idx: usize) -> std::result::Result<StagedBlob, &'static str> {
    let name = clean_name(name);
    let ext = ext_of(&name);
    let sha256 = util::sha256(bytes, 64);
    let staged_path = stage_dir.join(format!("blob-{idx}.{ext}"));
    util::write_private(&staged_path, bytes).map_err(|_| REASON_NOT_FOUND)?;
    Ok(StagedBlob { name, sha256, ext, size: bytes.len() as u64, matched, staged_path })
}

/// Publishes a pre-staged blob into `dir` under `attachments.lock`: O(1) rename + sidecar write, no bulk I/O.
pub(crate) fn publish_staged(
    dir: &Path,
    source_id: &str,
    kind: &str,
    staged: &StagedBlob,
    limits: StoreLimits,
) -> std::result::Result<Meta, &'static str> {
    if let Some(limit) = limits.max_bytes && staged.size > limit { return Err(REASON_TOO_LARGE); }
    ensure_private_dir(dir).map_err(|_| REASON_NOT_FOUND)?;
    let existing = read_metas(dir);
    let prev = existing.iter().find(|m| m.sha256 == staged.sha256);
    if prev.is_none() && limits.max_files.is_some_and(|cap| existing.len() >= cap) { return Err(REASON_OVER_LIMIT); }
    let meta = Meta {
        source_id: source_id.trim().into(), source_kind: kind.into(),
        ext: prev.map(|p| p.ext.clone()).unwrap_or_else(|| staged.ext.clone()),
        original_name: staged.name.clone(), size: staged.size, sha256: staged.sha256.clone(),
        collected_at: prev.map(|p| p.collected_at.clone()).unwrap_or_else(util::iso_now),
        matched: staged.matched.clone(),
    };
    let blob = blob_path(dir, &meta);
    if !fs::symlink_metadata(&blob).is_ok_and(|m| m.is_file() && m.len() == meta.size) {
        if fs::rename(&staged.staged_path, &blob).is_err() {
            fs::copy(&staged.staged_path, &blob).map_err(|_| REASON_NOT_FOUND)?;
        }
        crate::base::platform::set_private_file(&blob);
    }
    let side = serde_json::to_vec_pretty(&meta).map_err(|_| REASON_NOT_FOUND)?;
    util::write_private(&dir.join(format!("{}{META_SUFFIX}", meta.sha256)), &side).map_err(|_| REASON_NOT_FOUND)?;
    Ok(meta)
}

/// Content-addressed write of one file into `dir` (created private). Returns the reason code on refusal.
pub(crate) fn store_in(
    dir: &Path,
    source_id: &str,
    kind: &str,
    name: &str,
    bytes: &[u8],
    matched: Match,
    limits: StoreLimits,
) -> std::result::Result<Meta, &'static str> {
    if let Some(limit) = limits.max_bytes && bytes.len() as u64 > limit { return Err(REASON_TOO_LARGE); }
    ensure_private_dir(dir).map_err(|_| REASON_NOT_FOUND)?;
    let sha = util::sha256(bytes, 64);
    let existing = read_metas(dir);
    let prev = existing.iter().find(|m| m.sha256 == sha);
    if prev.is_none() && limits.max_files.is_some_and(|cap| existing.len() >= cap) { return Err(REASON_OVER_LIMIT); }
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

pub(crate) fn upsert_manifest(dir: &Path, source_id: &str, kind: &str, domain: &str, unavailable: Vec<Unavailable>) -> Result<Manifest> {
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
    match store_in(&dir, source_id, kind, original_name, bytes, matched, StoreLimits::SOURCE) {
        Ok(m) => { upsert_manifest(&dir, source_id, kind, domain, vec![])?; Ok(m) }
        Err(r) => refused(r),
    }
}

/// Stores a file or pasted screenshot the owner adds to a message; `owner` is the to-do, or the session without one.
pub fn store_upload(root: &Path, domain: &str, owner: &str, original_name: &str, bytes: &[u8]) -> Result<Meta> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let id = owner.trim();
    let exists = crate::data::artifacts::valid_todo_id(id) && Todos::new(root).get(domain, id)?.is_some()
        || crate::data::card_store::read_proposal(root, domain, id)?.is_some_and(|p| p.todo_id.is_none());
    if !exists { return Err(format!("{id} 不属于域 {domain} 或不存在")); }
    if bytes.is_empty() { return Err("上传文件不能为空".into()); }
    let sid = format!("upload:{id}");
    let dir = domain_source_dir(root, domain, &sid);
    let _lock = Lock::acquire(root, LOCK)?;
    match store_in(&dir, &sid, KIND_UPLOAD, original_name, bytes, Match::exact(), StoreLimits::UPLOAD) {
        Ok(m) => { upsert_manifest(&dir, &sid, KIND_UPLOAD, domain, vec![])?; Ok(m) }
        Err(REASON_TOO_LARGE) => Err("上传文件超过 20 MB 上限".into()),
        Err(r) => Err(format!("保存上传文件失败：{r}")),
    }
}
/// Deletes one owner-uploaded blob + sidecar metadata from `upload:<owner>` in `domain` (see [`store_upload`]).
pub fn remove_upload(root: &Path, domain: &str, owner: &str, attachment_id: &str) -> Result<bool> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let aid = attachment_id.trim();
    if !valid_attachment_id(aid) { return Err("attachment_id 格式无效".into()); }
    let sid = format!("upload:{}", owner.trim());
    let dir = domain_source_dir(root, domain, &sid);
    let _lock = Lock::acquire(root, LOCK)?;
    let Some(meta) = read_metas(&dir).into_iter().find(|m| m.source_id == sid && m.sha256 == aid) else {
        return Ok(false);
    };
    let _ = fs::remove_file(blob_path(&dir, &meta));
    let _ = fs::remove_file(dir.join(format!("{aid}{META_SUFFIX}")));
    Ok(true)
}

/// [`store_bytes`] from a file on disk: regular files only, never through a symlink, ≤ 20 MB (collector plugin cap).
pub fn store_file(root: &Path, domain: &str, source_id: &str, kind: &str, original_name: &str, src: &Path, matched: Match) -> Result<Meta> {
    match read_regular(src, Some(MAX_FILE_BYTES)) {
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
/// Bulk hashing and file writes happen in a private temp dir outside `attachments.lock`.
pub fn cache_mail(root: &Path, account_key: &str, domain: &str, record_id: &str, parts: Vec<Part>) -> Result<usize> {
    if parts.is_empty() || !record_id.starts_with("mail:") { return Ok(0); }
    if collection_blocked(root) { return Ok(0); }
    let tmp = stage_dir(root).map_err(|r| format!("无法创建附件暂存目录：{r}"))?;
    let (mut staged, mut missing) = (vec![], vec![]);
    for (i, p) in parts.into_iter().enumerate() {
        match p.bytes {
            Some(b) => match stage_bytes(tmp.path(), &p.name, &b, Match::exact(), i) {
                Ok(sb) => staged.push(sb),
                Err(r) => missing.push(Unavailable { name: clean_name(&p.name), size: p.size, reason: r.into() }),
            },
            None => missing.push(Unavailable { name: clean_name(&p.name), size: p.size, reason: p.reason.unwrap_or_else(|| REASON_NOT_FOUND.into()) }),
        }
    }
    let dir = cache_dir(root, account_key, record_id);
    let _lock = Lock::acquire(root, LOCK)?;
    ensure_private_dir(&base(root))?;
    let mut stored = 0usize;
    for sb in &staged {
        match publish_staged(&dir, record_id, KIND_MAIL, sb, StoreLimits::SOURCE) {
            Ok(_) => stored += 1,
            Err(r) => missing.push(Unavailable { name: sb.name.clone(), size: sb.size, reason: r.into() }),
        }
    }
    upsert_manifest(&dir, record_id, KIND_MAIL, domain, missing)?;
    Ok(stored)
}

pub(crate) fn cache_dirs_for(root: &Path, source_id: &str) -> Vec<PathBuf> {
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
