//! Source-message attachments (`docs/design/task-sessions.md` §11): files and images of the messages a todo came
//! from, collected so a task-session card can take them as input materials. This is the fetching and the clearing up;
//! types, limits and files on disk are in [`crate::data::attachment_store`], reachable from here too.
//!
//! Sources: mail (sync-time cache, [`cache_mail`]), Feishu (`<file key=… name=…/>` / `<image key=…/>` downloaded
//! on reference with the read-only `lark-cli im +messages-resources-download`) and WeChat (a collector
//! plugin that declares `fetch`: [`collect_wechat`]).
use crate::{
    base::util::{self, Lock, Result, s},
    data::{
        attachment_store::{CACHE, LOCK, Located, MANIFEST, StoreLimits, TMP, base, blob_path, cache_dirs_for, clean_name, domain_ok, ensure_private_dir, ext_of, publish_staged, read_manifest, read_metas, read_regular, stage_bytes, stage_dir, stage_verified_copy, store_in, upsert_manifest, valid_dir_name, write_manifest},
        evidence, records::task::Candidate, todos::Todos,
    },
    channels::sync::plugin::{self, Fetched},
};
use chrono::{DateTime, Duration, FixedOffset, Local};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub use crate::data::attachment_store::{
    DIR, KIND_FEISHU, KIND_MAIL, KIND_UPLOAD, KIND_WECHAT, MATCH_AMBIGUOUS, MATCH_EXACT, MATCH_SIZE_TIME,
    MAX_FILE_BYTES, MAX_PER_MESSAGE, Manifest, Match, Meta, Part, REASON_EXPIRED, REASON_NOT_FOUND,
    REASON_OVER_LIMIT, REASON_REDACTION, REASON_TOO_LARGE, REASON_UNSUPPORTED, SourceAttachments, Unavailable,
    cache_mail, collected, collection_blocked, domain_source_dir, existing_source_digests, has_stored_items,
    kind_of, list, lookup, mark_triaged, record_unavailable, remove_upload, source_digest, store_bytes, store_file,
    store_upload, valid_attachment_id,
};

/// Mail cache lifetime after the message was triaged.
pub const CACHE_TTL_HOURS: i64 = 24;
/// Mail cache hard cap for messages that are never triaged.
pub const UNTRIAGED_MAX_DAYS: i64 = 7;
/// Domain copies are deleted this long after the last open todo / active card referencing them went away.
pub const RETENTION_DAYS: i64 = 7;
/// Non-mail references (downloads) the periodic sweep starts per tick.
const SWEEP_DOWNLOADS_PER_TICK: usize = 5;
const DOWNLOAD_TIMEOUT_SECS: f64 = 120.0;
/// A Feishu download that failed is not tried again before this, so a start right after a failed one does not wait for it.
const RETRY_MINUTES: i64 = 5;

fn now() -> DateTime<FixedOffset> { Local::now().fixed_offset() }
fn parse_at(v: &str) -> Option<DateTime<FixedOffset>> { DateTime::parse_from_rfc3339(v.trim()).ok() }

// ---------------------------------------------------------------------------
// Reference (copy / download into the domain directory)
// ---------------------------------------------------------------------------

/// Runs `lark-cli <args>` with the given working directory (tests pass a stub).
pub type Runner<'a> = &'a dyn Fn(&[String], &Path) -> Result<()>;

/// Makes the attachments of `source_id` available to `domain` (todo created / card drafted): the message must
/// resolve to exactly that domain (`evidence`), then mail attachments are copied from the cache (or refetched on
/// demand via IMAP/EWS when expired/missing), Feishu files are downloaded once, WeChat goes through
/// [`collect_wechat`]. Returns what the domain now has for the source.
pub fn reference(root: &Path, source_id: &str, domain: &str) -> Result<SourceAttachments> {
    reference_with_mode(root, source_id, domain, &default_lark_runner(root), false)
}

/// Like [`reference`], but bypasses retry cooldowns and propagates live mail refetch errors (used by explicit
/// owner refresh and `zeno_fetch_message_attachments`).
pub fn reference_force(root: &Path, source_id: &str, domain: &str) -> Result<SourceAttachments> {
    reference_with_mode(root, source_id, domain, &default_lark_runner(root), true)
}

fn default_lark_runner(root: &Path) -> impl Fn(&[String], &Path) -> Result<()> + '_ {
    move |args: &[String], cwd: &Path| -> Result<()> {
        let mut cmd = vec!["lark-cli".to_string()];
        cmd.extend_from_slice(args);
        let out = crate::base::runtime::run(root, &cmd, DOWNLOAD_TIMEOUT_SECS, Some(cwd), None);
        // Only the exit code: lark-cli output may echo message data.
        if out.code == 0 { Ok(()) } else { Err(format!("lark-cli rc={}", out.code)) }
    }
}

pub fn reference_with(root: &Path, source_id: &str, domain: &str, run: Runner) -> Result<SourceAttachments> {
    reference_with_mode(root, source_id, domain, run, false)
}

fn reference_with_mode(root: &Path, source_id: &str, domain: &str, run: Runner, force: bool) -> Result<SourceAttachments> {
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
    if row_domain != domain { return Err("附件的来源消息不在这个工作区".into()); }
    if collection_blocked(root) { return Ok(blocked_view(sid, kind, &row)); }
    match kind {
        KIND_MAIL => reference_mail(root, domain, sid, &row, &dir, if force { MailFetchMode::ForceRemote } else { MailFetchMode::AutoRemote })?,
        KIND_FEISHU => reference_feishu(root, domain, sid, &row, &dir, run, force)?,
        _ => collect_wechat(root, domain, sid, &row)?,
    }
    Ok(list(root, domain, sid))
}

/// Fast local-only attachment lookup for passive UI previews (`GET /api/todos/attachments` without `refresh=1`):
/// copies cached mail attachments and inspects local WeChat / already-collected Feishu directories, but never spawns
/// external `lark-cli` or IMAP/EWS network downloads on list navigation.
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
    if row_domain != domain { return Err("附件的来源消息不在这个工作区".into()); }
    if collection_blocked(root) { return Ok(blocked_view(sid, kind, &row)); }
    match kind {
        KIND_MAIL => reference_mail(root, domain, sid, &row, &dir, MailFetchMode::LocalOnly)?,
        KIND_WECHAT => {
            // Uncollected message of a collector plugin: preview without starting the program.
            if read_manifest(&dir).is_none() && !plugin::can_fetch(root, &row) {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum MailFetchMode { LocalOnly, AutoRemote, ForceRemote }

fn mail_retry_due(m: &Manifest) -> bool {
    // Old `too_large` / `expired` entries can now be fetched without a size cap; `not_found` waits a few minutes.
    if m.unavailable.iter().any(|u| matches!(u.reason.as_str(), REASON_EXPIRED | REASON_TOO_LARGE)) {
        return true;
    }
    m.unavailable.iter().any(|u| u.reason == REASON_NOT_FOUND)
        && parse_at(&m.collected_at).is_none_or(|t| now() - t >= Duration::minutes(RETRY_MINUTES))
}

fn mail_listed_unavailable(row: &Value, reason: &str) -> Vec<Unavailable> {
    row["attachments"].as_array().into_iter().flatten()
        .map(|a| Unavailable { name: clean_name(&s(&a["name"])), size: a["size"].as_u64().unwrap_or(0), reason: reason.into() })
        .collect()
}

fn store_fetched_mail_parts(root: &Path, domain: &str, sid: &str, dir: &Path, parts: Vec<Part>) -> Result<()> {
    // Hash and write fetched payloads into a private temp dir outside `attachments.lock`.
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
    let _lock = Lock::acquire(root, LOCK)?;
    ensure_private_dir(dir)?;
    for sb in &staged {
        if let Err(r) = publish_staged(dir, sid, KIND_MAIL, sb, StoreLimits::SOURCE) {
            missing.push(Unavailable { name: sb.name.clone(), size: sb.size, reason: r.into() });
        }
    }
    let mut man = read_manifest(dir).unwrap_or_else(|| Manifest {
        source_id: sid.trim().into(), source_kind: KIND_MAIL.into(), domain: domain.into(), collected_at: util::iso_now(), ..Default::default()
    });
    man.collected_at = util::iso_now();
    man.unavailable = missing;
    write_manifest(dir, &man)
}

fn reference_mail(root: &Path, domain: &str, sid: &str, row: &Value, dir: &Path, mode: MailFetchMode) -> Result<()> {
    let has_listed = row["attachments"].as_array().is_some_and(|a| !a.is_empty());
    // Step 1 (brief lock): snapshot cache entries that need copying into `dir`.
    let (to_copy, cache_missing, has_caches): (Vec<(PathBuf, Meta)>, Vec<Unavailable>, bool) = {
        let _lock = Lock::acquire(root, LOCK)?;
        let caches: Vec<(PathBuf, Manifest)> = cache_dirs_for(root, sid).into_iter()
            .filter_map(|d| read_manifest(&d).filter(|m| m.source_id == sid && m.domain == domain).map(|m| (d, m))).collect();
        let existing_shas: HashSet<String> = read_metas(dir).into_iter().map(|m| m.sha256).collect();
        let (mut to_copy, mut missing) = (vec![], vec![]);
        for (cdir, man) in &caches {
            for m in read_metas(cdir).into_iter().filter(|m| m.source_id == sid) {
                if !existing_shas.contains(&m.sha256) {
                    to_copy.push((blob_path(cdir, &m), m));
                }
            }
            missing.extend(man.unavailable.clone());
        }
        (to_copy, missing, !caches.is_empty())
    };
    // Step 2 (outside `attachments.lock`): read, hash-verify, and stage large cached blobs into a private temp dir.
    let mut staged = vec![];
    let mut missing = cache_missing;
    let _stage_tmp = if !to_copy.is_empty() {
        let tmp = stage_dir(root).map_err(|r| format!("无法创建附件暂存目录：{r}"))?;
        for (i, (src_blob, m)) in to_copy.into_iter().enumerate() {
            match stage_verified_copy(&src_blob, tmp.path(), &m, i) {
                Ok(sb) => staged.push(sb),
                Err(r) => missing.push(Unavailable { name: m.original_name, size: m.size, reason: r.into() }),
            }
        }
        Some(tmp)
    } else {
        None
    };
    // Step 3 (brief lock): atomically publish staged blobs & manifest, then check if remote refetch is needed.
    let needs_remote = {
        let _lock = Lock::acquire(root, LOCK)?;
        if has_caches {
            for sb in &staged {
                if let Err(r) = publish_staged(dir, sid, KIND_MAIL, sb, StoreLimits::SOURCE) {
                    missing.push(Unavailable { name: sb.name.clone(), size: sb.size, reason: r.into() });
                }
            }
            upsert_manifest(dir, sid, KIND_MAIL, domain, missing)?;
        }
        let man = read_manifest(dir);
        let items = read_metas(dir);
        let complete = man.as_ref().is_some_and(|m| m.unavailable.is_empty()) && (!items.is_empty() || !has_listed);
        if complete || (!has_listed && mode != MailFetchMode::ForceRemote) {
            false
        } else {
            match mode {
                MailFetchMode::LocalOnly => {
                    if man.is_none() && has_listed {
                        upsert_manifest(dir, sid, KIND_MAIL, domain, mail_listed_unavailable(row, REASON_EXPIRED))?;
                    }
                    false
                }
                MailFetchMode::AutoRemote => {
                    let due = man.as_ref().is_none_or(mail_retry_due);
                    if due && crate::channels::sync::mail::fetch::has_collector(root, domain, row) {
                        true
                    } else {
                        if man.is_none() && has_listed {
                            upsert_manifest(dir, sid, KIND_MAIL, domain, mail_listed_unavailable(row, REASON_EXPIRED))?;
                        }
                        false
                    }
                }
                MailFetchMode::ForceRemote => has_listed || items.is_empty(),
            }
        }
    };
    if !needs_remote { return Ok(()); }

    // Network I/O runs strictly outside `attachments.lock`.
    match crate::channels::sync::mail::fetch::fetch_record_attachments(root, domain, row) {
        Ok(parts) => store_fetched_mail_parts(root, domain, sid, dir, parts),
        Err(err) => {
            let _lock = Lock::acquire(root, LOCK)?;
            let mut man = read_manifest(dir).unwrap_or_else(|| Manifest {
                source_id: sid.trim().into(), source_kind: KIND_MAIL.into(), domain: domain.into(), collected_at: util::iso_now(), ..Default::default()
            });
            man.collected_at = util::iso_now();
            if man.unavailable.is_empty() && read_metas(dir).is_empty() && has_listed {
                man.unavailable = mail_listed_unavailable(row, REASON_NOT_FOUND);
            }
            let _ = ensure_private_dir(dir).and_then(|_| write_manifest(dir, &man));
            if mode == MailFetchMode::ForceRemote {
                Err(err)
            } else {
                crate::base::events::log_warn(root, &format!("mail attachment refetch skipped ({sid}): {}", crate::base::events::redact(&err, 160)));
                Ok(())
            }
        }
    }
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
    let Ok((_, cols)) = crate::base::sources::load(root, &reg) else { return String::new() };
    cols.iter().filter(|c| c.domain == domain && c.kind == "feishu").max_by_key(|c| c.enabled()).map(|c| s(&c.config["profile"]).trim().to_string()).unwrap_or_default()
}

/// A private, empty working directory for a program that writes the files it was asked for; deleted when dropped.
fn download_dir(root: &Path) -> std::result::Result<tempfile::TempDir, &'static str> { stage_dir(root) }

/// Downloads one resource into a private temp dir (lark-cli writes into its working directory) and reads the file.
fn download_feishu(root: &Path, run: Runner, profile: &str, message_id: &str, r: &FeishuResource) -> std::result::Result<(String, Vec<u8>), &'static str> {
    let tmp = download_dir(root)?;
    let mut args = crate::channels::sync::feishu::profile_args(profile);
    args.extend(crate::base::runtime::strings(&["im", "+messages-resources-download", "--message-id", message_id, "--file-key", &r.key, "--type", if r.image { "image" } else { "file" }, "--as", "user"]));
    run(&args, tmp.path()).map_err(|_| REASON_NOT_FOUND)?;
    let mut files: Vec<(String, PathBuf)> = fs::read_dir(tmp.path()).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
    files.sort();
    let (fname, path) = files.into_iter().next().ok_or(REASON_NOT_FOUND)?;
    let bytes = read_regular(&path, None)?;
    // Images carry no name in the message: keep the downloaded file's extension.
    let name = if r.image && !r.name.contains('.') { format!("{}.{}", r.name, ext_of(&fname)) } else { r.name.clone() };
    Ok((name, bytes))
}

/// Something could not be downloaded, and the last attempt was a while ago.
fn feishu_retry_due(m: &Manifest) -> bool {
    m.unavailable.iter().any(|u| u.reason == REASON_NOT_FOUND)
        && parse_at(&m.collected_at).is_none_or(|t| now() - t >= Duration::minutes(RETRY_MINUTES))
}

fn reference_feishu(root: &Path, domain: &str, sid: &str, row: &Value, dir: &Path, run: Runner, force: bool) -> Result<()> {
    let earlier = read_manifest(dir);
    if !force && earlier.as_ref().is_some_and(|m| !feishu_retry_due(m)) { return Ok(()); }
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
    if let Some(mut m) = earlier {
        m.collected_at = util::iso_now();
        // Nothing more than before: what was recorded stays true.
        if fetched.len() <= read_metas(dir).len() { return write_manifest(dir, &m); }
        m.unavailable.clear();
        write_manifest(dir, &m)?;
    }
    for (name, bytes) in fetched {
        if let Err(r) = store_in(dir, sid, KIND_FEISHU, &name, &bytes, Match::exact(), StoreLimits::SOURCE) {
            missing.push(Unavailable { name: clean_name(&name), size: bytes.len() as u64, reason: r.into() });
        }
    }
    upsert_manifest(dir, sid, KIND_FEISHU, domain, missing)?;
    Ok(())
}

/// `[文件] 标题` lines and `[图片]` markers of a WeChat message (collected messages spell them this way).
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
/// - Other emails in the same mail thread (`thread_key` + `account`) and domain that carry attachments.
///
/// Source ids already in `source_ids` or `known` (their files are there, so they take no place) are never returned.
pub fn sibling_sources(root: &Path, domain: &str, source_ids: &[String], text: &str, known: &[&str]) -> Vec<String> {
    let mut cands: Vec<SiblingFile> = vec![];
    let mut img_cands: Vec<(u64, bool, String)> = vec![];
    let mut mail_cands: Vec<String> = vec![];
    let mut stored_cache: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let mut is_stored = |rid: &str| -> bool {
        *stored_cache.entry(rid.to_string()).or_insert_with(|| !list(root, domain, rid).items.is_empty())
    };
    let wants_images = has_image_word(text);
    let own: HashSet<&str> = source_ids.iter().map(|s| s.trim()).chain(known.iter().copied()).collect();
    for sid in source_ids.iter().map(|s| s.trim()).filter(|s| kind_of(s) == Some(KIND_MAIL)) {
        let Some((sib_domain, rows)) = evidence::mail_thread_siblings(root, sid) else { continue };
        if sib_domain != domain { continue; }
        for row in rows {
            let rid = s(&row["id"]).trim().to_string();
            if rid.is_empty() || own.contains(rid.as_str()) || mail_cands.contains(&rid) { continue; }
            let has_att = row["attachments"].as_array().is_some_and(|a| !a.is_empty())
                || is_stored(&rid)
                || !cache_dirs_for(root, &rid).is_empty();
            if has_att {
                mail_cands.push(rid);
                if mail_cands.len() >= MAX_PER_MESSAGE { break; }
            }
        }
    }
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
    for rid in mail_cands {
        if !out.contains(&rid) { out.push(rid); }
    }
    out
}

/// Only `not_found` misses (WeChat had not downloaded the file yet) are worth another look.
fn retryable_miss(m: &Manifest) -> bool { !m.unavailable.is_empty() && m.unavailable.iter().all(|u| u.reason == REASON_NOT_FOUND) }

/// Writes an empty manifest so a source counts as attempted without listing anything (a chat the WeChat privacy
/// policy denies: neither files nor their names are recorded).
pub(crate) fn mark_attempted(root: &Path, domain: &str, source_id: &str, kind: &str) -> Result<()> {
    if !domain_ok(root, domain) { return Err(format!("unknown domain: {domain}")); }
    let _lock = Lock::acquire(root, LOCK)?;
    upsert_manifest(&domain_source_dir(root, domain, source_id), source_id, kind, domain, vec![]).map(|_| ())
}

/// Drops the record of a miss, so that it does not stay next to what is found now.
fn forget_miss(root: &Path, dir: &Path) -> Result<()> {
    let _lock = Lock::acquire(root, LOCK)?;
    let _ = fs::remove_file(dir.join(MANIFEST));
    Ok(())
}

/// Store refusals are reason codes already recorded on the manifest; anything else is an error.
pub(crate) fn settle(r: Result<Meta>) -> Result<()> {
    match r {
        Ok(_) => Ok(()),
        Err(e) if [REASON_TOO_LARGE, REASON_OVER_LIMIT, REASON_NOT_FOUND, REASON_REDACTION].contains(&e.as_str()) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Stores every candidate of one mentioned WeChat file (`label`) as one ambiguous group, best guess first: the owner picks.
pub(crate) fn store_candidates(root: &Path, domain: &str, sid: &str, label: &str, files: Vec<Located>) -> Result<()> {
    let (mut listed, mut too_large): (Vec<(Located, Candidate)>, u64) = (vec![], 0);
    for f in files {
        let bytes = match read_regular(&f.path, Some(MAX_FILE_BYTES)) {
            Ok(b) => b,
            Err(REASON_TOO_LARGE) => { too_large = too_large.max(fs::symlink_metadata(&f.path).map_or(0, |m| m.len())); continue; }
            Err(_) => continue,
        };
        let sha = util::sha256(&bytes, 64);
        if listed.iter().any(|(_, x)| x.attachment_id == sha) { continue; }
        let cand = Candidate { attachment_id: sha, name: clean_name(&f.name), size: bytes.len() as u64, time: util::unix_iso(f.modified) };
        listed.push((f, cand));
    }
    if listed.is_empty() { return record_unavailable(root, domain, sid, KIND_WECHAT, label, too_large, if too_large > 0 { REASON_TOO_LARGE } else { REASON_NOT_FOUND }); }
    let matched = Match {
        kind: MATCH_AMBIGUOUS.into(), confidence: 1.0 / listed.len() as f64,
        candidates: listed.iter().map(|(_, x)| x.clone()).collect(), group: util::sha256(format!("{sid}\n{label}"), 12),
    };
    for (f, _) in &listed { settle(store_file(root, domain, sid, KIND_WECHAT, &f.name, &f.path, matched.clone()))?; }
    Ok(())
}

/// Asks the collector plugin for the file of `row`. The lock is only taken to store: the program may take a while. An
/// earlier miss stays recorded until there is an answer.
fn collect_from_plugin(root: &Path, domain: &str, sid: &str, row: &Value, dir: &Path) -> Result<()> {
    let mentions = wechat_mentions(&s(&row["content"]));
    if mentions.is_empty() && !row["attachment"].is_object() { return Ok(()); }
    if !plugin::may_fetch(root, row) {
        forget_miss(root, dir)?;
        return mark_attempted(root, domain, sid, KIND_WECHAT);
    }
    let label = mentions.into_iter().find(|m| !m.is_empty()).unwrap_or_else(|| "[文件]".into());
    let tmp = download_dir(root);
    let found = match &tmp { Ok(tmp) => plugin::fetch(root, row, sid, tmp.path()), Err(reason) => Fetched::Missing(reason, 0) };
    let named = |f: Located| if clean_name(&f.name).is_empty() { Located { name: label.clone(), ..f } } else { f };
    forget_miss(root, dir)?;
    match found {
        Fetched::Missing(reason, size) => record_unavailable(root, domain, sid, KIND_WECHAT, &label, size, reason),
        Fetched::One(file, matched) => { let f = named(file); settle(store_file(root, domain, sid, KIND_WECHAT, &f.name, &f.path, matched)) }
        Fetched::Several(files) => store_candidates(root, domain, sid, &label, files.into_iter().map(named).collect()),
    }
}

/// WeChat collection (design §11.3, attempted once per source and domain). A collector plugin that declares `fetch` is
/// asked for the file of its own messages and of any row with an `attachment`. What it finds is stored with a [`Match`]
/// (`exact` / `size_time`, or `ambiguous` with one stored file per candidate), a miss is recorded; denied chats are never
/// collected. Without such a plugin, and for older rows without an `attachment`, every mention is listed as `unsupported`.
pub fn collect_wechat(root: &Path, domain: &str, source_id: &str, row: &Value) -> Result<()> {
    let (dir, sid) = (domain_source_dir(root, domain, source_id), source_id.trim());
    let fetch = plugin::can_fetch(root, row);
    if let Some(m) = read_manifest(&dir) {
        // WeChat downloads files lazily: a source that only recorded `not_found` (nothing stored) is retried when it is
        // referenced again (card drafted), so a file the owner opened later is picked up. The tick never gets here for
        // collected sources.
        if !fetch || !retryable_miss(&m) || !list(root, domain, source_id).items.is_empty() { return Ok(()); }
    }
    if fetch { return collect_from_plugin(root, domain, sid, row, &dir); }
    let mentions = wechat_mentions(&s(&row["content"]));
    if mentions.is_empty() { return Ok(()); }
    let _lock = Lock::acquire(root, LOCK)?;
    upsert_manifest(&dir, source_id, KIND_WECHAT, domain, mentions.into_iter().map(|name| Unavailable { name, size: 0, reason: REASON_UNSUPPORTED.into() }).collect())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Periodic sweep + retention
// ---------------------------------------------------------------------------

fn is_active_card(p: &crate::data::records::card::ActionProposal) -> bool {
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
    for p in crate::data::card_store::read_domain_proposals(root, domain).into_iter().filter(is_active_card) {
        out.extend(p.payload.inputs.iter().filter(|i| i.kind == crate::data::records::task::INPUT_SOURCE).map(|i| i.source_id.clone()));
        // Sibling file messages (§11.9) a card is still waiting for or offers a pick from.
        out.extend(p.payload.source_attachments.iter().map(|n| n.source_id.clone()));
        out.extend(p.source_ids);
        out.insert(format!("upload:{}", p.id));
    }
    Some(out)
}

/// Files near the messages of the open to-dos ([`sibling_sources`]): fetched ahead for a session that has not begun.
fn siblings_of_open(root: &Path, domain: &str) -> HashSet<String> {
    let todos = Todos::new(root).list(domain, true).unwrap_or_default();
    todos.iter().filter(|t| !t.done && !t.rejected).flat_map(|t| sibling_sources(root, domain, &t.source_ids, &t.full_text(), &[])).collect()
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
        // Read only when something is about to go.
        let siblings = std::cell::LazyCell::new(|| siblings_of_open(root, &domain));
        for d in dirs(&ddir) {
            let Some(mut m) = read_manifest(&d) else { continue };
            if refs.contains(&m.source_id) {
                if m.unreferenced_since.take().is_some() { let _ = write_manifest(&d, &m); }
                continue;
            }
            match m.unreferenced_since.as_deref().and_then(parse_at) {
                Some(since) if since + Duration::days(RETENTION_DAYS) <= at => {
                    if siblings.contains(&m.source_id) { m.unreferenced_since = None; let _ = write_manifest(&d, &m); continue; }
                    if fs::remove_dir_all(&d).is_ok() { domain_removed += 1; }
                }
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
        for t in todos.iter().filter(|t| !t.done && !t.rejected) {
            let mail_sibs: Vec<String> = if t.source_ids.iter().any(|s| kind_of(s) == Some(KIND_MAIL)) {
                sibling_sources(root, &d.id, &t.source_ids, "", &[])
                    .into_iter()
                    .filter(|s| kind_of(s) == Some(KIND_MAIL))
                    .collect()
            } else {
                vec![]
            };
            for sid in t.source_ids.iter().chain(mail_sibs.iter()) {
                if !seen.insert(sid.clone()) || collected(root, &d.id, sid) { continue; }
                let go = match kind_of(sid) {
                    Some(KIND_MAIL) => !cache_dirs_for(root, sid).is_empty(),
                    Some(_) if downloads < SWEEP_DOWNLOADS_PER_TICK => { downloads += 1; true }
                    _ => false,
                };
                if go && reference(root, sid, &d.id).is_ok() { done += 1; }
            }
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
mod tests;
