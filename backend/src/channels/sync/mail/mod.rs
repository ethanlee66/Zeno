//! Read-only email collector. One logical collector per configured account (`domains.<id>.mail.accounts[]`),
//! writing `<inbox>/mail/<account>/latest.json` (0600) with normalized records only — never raw messages.
//!
//! Providers implement [`MailProvider`]; IMAP and EWS (on-premises Exchange) are available today, Microsoft Graph /
//! local Mail.app slot in behind [`ProviderKind`] later. Cursors are opaque per-folder JSON returned in the sync result (`cursor`) and
//! persisted by the sync runner under `state/sync_status.json` `cursors[source_key]`.
pub mod ews;
pub mod fetch;
pub mod http;
pub mod imap;
pub mod normalize;
pub mod ntlm;

use super::{cfg_bool, cfg_i64, git, merge_obj, obj, retained_set};
use crate::base::{sources::Collector, util::{self, Result, arr, s}};
use chrono::{DateTime, Duration, Local};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

pub const RETENTION_DAYS: i64 = 30;
const MAX_RECORDS: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// Name as the server knows it (IMAP: modified UTF-7), used in commands and cursor keys.
    pub raw: String,
    /// Human-readable (decoded) name, stored on records.
    pub name: String,
    pub is_sent: bool,
}

#[derive(Clone, Debug)]
pub struct RawMessage {
    pub uid: u32,
    /// Provider-stable identity within the folder (IMAP: `uidvalidity:uid`).
    pub key: String,
    pub internal_date: Option<String>,
    pub size: u64,
    pub raw: Vec<u8>,
    /// Only a prefix was fetched (oversized message) or the MIME was synthesized from item properties.
    pub partial: bool,
    /// Provider-side fields merged over the normalized record (e.g. EWS attachment sizes or meeting times the MIME
    /// lacks). `Null` for none.
    pub extra: Value,
    /// Attachments fetched part by part for a `partial` message (IMAP `BODY.PEEK[<part>]`, EWS `GetAttachment`),
    /// only when attachment collection is on. Complete messages carry theirs in `raw`.
    pub attachments: Vec<crate::data::attachment_store::Part>,
    /// Provider-native item id for fast on-demand attachment refetch (EWS `ItemId`; IMAP uses `key`).
    pub item_id: Option<String>,
}

pub struct FolderBatch {
    pub messages: Vec<RawMessage>, pub cursor: Value, pub truncated: usize, pub reset: bool,
    /// Non-fatal notes for this folder (e.g. throttling); reported in the snapshot's `warnings`.
    pub warnings: Vec<String>,
}

/// A read-only mailbox backend.
pub trait MailProvider {
    fn folders(&mut self) -> Result<Vec<Folder>>;
    /// Messages newer than `cursor` (or since `since` without a usable cursor), at most the newest `max`.
    fn fetch_new(&mut self, folder: &Folder, cursor: &Value, since: chrono::NaiveDate, max: usize) -> Result<FolderBatch>;
    fn close(&mut self);
    /// Fetch the attachments of oversized messages part by part (read-only); off unless collection is on.
    fn set_attachment_fetch(&mut self, _on: bool) {}
    /// On-demand read-only fetch of one message's attachments (e.g. when cache expired or was skipped earlier).
    fn fetch_message_attachments(&mut self, _rec: &Value) -> Result<Vec<crate::data::attachment_store::Part>> {
        Err("this mail provider does not support on-demand attachment fetch".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKind { Imap, Ews }

impl ProviderKind {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "imap" => Ok(Self::Imap),
            "ews" => Ok(Self::Ews),
            p @ ("graph" | "local") => Err(format!("mail provider `{p}` is not supported yet")),
            p => Err(format!("unknown mail provider `{p}`")),
        }
    }
    pub fn connect(self, cfg: &Value, secret: &str) -> Result<Box<dyn MailProvider>> {
        match self {
            Self::Imap => Ok(Box::new(imap::ImapProvider { sess: imap::connect(cfg, secret)? })),
            Self::Ews => Ok(Box::new(ews::connect(cfg, secret)?)),
        }
    }
}

/// Owner addresses for direction / `is_direct`: the login (when it is an address) plus `self_aliases`.
pub fn self_addrs(cfg: &Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for a in std::iter::once(s(&cfg["username"])).chain(arr(&cfg["self_aliases"]).iter().map(s)) {
        let a = a.trim().to_ascii_lowercase();
        if a.contains('@') && !out.contains(&a) { out.push(a); }
    }
    out
}

/// Per-account sync status from the snapshot header (no message records): used by the overview and the console.
pub fn status_summary(root: &Path, col: &Collector) -> Value {
    let doc = util::read_json(&root.join(col.out_rel()).join("latest.json"));
    let mut summary = json!({"label": col.display(), "source_key": col.source_key, "enabled": col.enabled()});
    for k in ["synced_at", "api_status", "last_ok_at", "stale", "messages_count", "bulk_count", "new_count", "folders", "errors", "warnings"] { summary[k] = doc[k].clone(); }
    summary
}

pub fn seen_key(col: &Collector) -> String { format!("mail:{}:{}", col.domain, col.account.as_deref().unwrap_or("")) }

fn record_time(r: &Value) -> Option<DateTime<chrono::FixedOffset>> { DateTime::parse_from_rfc3339(&s(&r["date"])).ok() }

/// Only mail from the last few days is offered to prescreen / triage; older snapshot records are context for tools.
pub const TRIAGE_HOURS: i64 = 72;
pub fn is_recent(r: &Value, hours: i64) -> bool { record_time(r).is_some_and(|d| d >= Local::now().fixed_offset() - Duration::hours(hours)) }

/// Previous + fresh records → deduped by id then `message_id_hash` (first wins), within retention, newest first.
fn merge_records(previous: Vec<Value>, fresh: Vec<Value>) -> (Vec<Value>, HashSet<String>) {
    let cutoff = Local::now().fixed_offset() - Duration::days(RETENTION_DAYS);
    let prev_ids: HashSet<String> = previous.iter().map(|r| s(&r["id"])).collect();
    let (mut by_id, mut hashes) = (IndexMap::<String, Value>::new(), HashSet::new());
    for r in previous.into_iter().chain(fresh) {
        let (id, h) = (s(&r["id"]), s(&r["message_id_hash"]));
        if id.is_empty() || by_id.contains_key(&id) || (!h.is_empty() && !hashes.insert(h)) { continue; }
        if record_time(&r).is_some_and(|t| t < cutoff) { continue; }
        by_id.insert(id, r);
    }
    let mut out: Vec<Value> = by_id.into_values().collect();
    out.sort_by_key(|r| std::cmp::Reverse(record_time(r).map(|t| t.timestamp()).unwrap_or(0)));
    out.truncate(MAX_RECORDS);
    let added = out.iter().map(|r| s(&r["id"])).filter(|id| !prev_ids.contains(id)).collect();
    (out, added)
}

/// Writes the snapshot privately and returns the sync result. On failure the previous records are kept and the
/// snapshot is marked stale.
#[allow(clippy::too_many_arguments)]
fn finish(out: &Path, col: &Collector, previous: &Value, messages: Vec<Value>, folders: &[Folder], mut result: Value, errors: Vec<String>, warnings: Vec<String>, failed: bool) -> Result<Value> {
    let now = util::iso_now();
    let api_status = match (failed, s(&result["api_status"])) {
        (true, a) if !a.is_empty() => a,
        (true, _) => "error".into(),
        (false, _) => if errors.is_empty() { "ok".into() } else { "partial".into() },
    };
    let last_ok = if failed { previous["last_ok_at"].clone() } else { json!(now) };
    let stale_since = match failed {
        true if util::present(&previous["stale_since"]) => previous["stale_since"].clone(),
        true => json!(now),
        false => Value::Null,
    };
    let bulk = messages.iter().filter(|m| m["is_bulk"] == true).count();
    let folder_view: Vec<Value> = if folders.is_empty() { arr(&previous["folders"]) } else { folders.iter().map(|f| json!({"name": f.name, "is_sent": f.is_sent})).collect() };
    util::write_private_json(&out.join("latest.json"), &json!({
        "synced_at": now, "domain": col.domain, "account": col.account, "label": s(&col.config["label"]),
        "provider": Some(s(&col.config["provider"])).filter(|p| !p.is_empty()).unwrap_or_else(|| "imap".into()),
        "api_status": api_status, "last_ok_at": last_ok, "stale": failed, "stale_since": stale_since,
        "folders": folder_view, "messages_count": messages.len(), "bulk_count": bulk, "new_count": result["new_count"].as_u64().unwrap_or(0),
        "messages": messages, "errors": errors, "warnings": warnings,
    }))?;
    let status = if failed { "error" } else if errors.is_empty() { "ok" } else { "partial" };
    if result.get("status").is_none() { result["status"] = json!(status); }
    merge_obj(&mut result, json!({"api_status": api_status, "errors": errors, "warnings": warnings, "last_ok_at": last_ok, "stale": failed, "folders_count": folder_view.len()}));
    Ok(result)
}

/// Syncs one account. Missing credentials / connection failures keep the previous snapshot (marked stale).
pub fn sync(root: &Path, col: &Collector, seen: &mut Value, cursor: &Value) -> Result<Value> {
    if !col.enabled() { return Ok(json!({"status": "disabled"})); }
    let out = root.join(col.out_rel());
    let previous = util::read_json(&out.join("latest.json"));
    let keep = arr(&previous["messages"]);
    let kind = ProviderKind::parse(&s(&col.config["provider"]))?;
    let Some(secret) = git::token(root, &col.config) else {
        let res = json!({"status": "partial", "api_status": "credential_missing", "new_count": 0, "messages_count": keep.len()});
        return finish(&out, col, &previous, keep, &[], res, vec!["credential_missing".into()], vec![], true);
    };
    match kind.connect(&col.config, &secret) {
        Ok(mut provider) => sync_with(&out, col, seen, cursor, provider.as_mut(), Some(root)),
        Err(e) => {
            let api = if e.contains("authentication failed") || e.contains("LOGIN NO") { "auth_failed" } else { "error" };
            let res = json!({"api_status": api, "new_count": 0, "messages_count": keep.len()});
            finish(&out, col, &previous, keep, &[], res, vec![util::clip(&e, 200)], vec![], true)
        }
    }
}

/// Provider-agnostic body of [`sync`]; tests drive it with a fake provider. With `att_root` (the data root) the
/// attachments of new non-bulk messages go to the attachment cache (`crate::data::attachment_store::cache_mail`) unless
/// collection is blocked by redaction mode.
pub fn sync_with(out: &Path, col: &Collector, seen: &mut Value, cursor: &Value, provider: &mut dyn MailProvider, att_root: Option<&Path>) -> Result<Value> {
    let cfg = &col.config;
    let att_root = att_root.filter(|r| !crate::data::attachment_store::collection_blocked(r));
    provider.set_attachment_fetch(att_root.is_some());
    let mut cached = 0usize;
    let account = col.account.clone().unwrap_or_default();
    let previous = util::read_json(&out.join("latest.json"));
    let (mut errors, mut warnings) = (vec![], vec![]);
    let all = match provider.folders() {
        Ok(f) => f,
        Err(e) => {
            provider.close();
            let keep = arr(&previous["messages"]);
            let res = json!({"api_status": "error", "new_count": 0, "messages_count": keep.len()});
            return finish(out, col, &previous, keep, &[], res, vec![format!("list: {}", util::clip(&e, 200))], vec![], true);
        }
    };
    let configured: Vec<String> = arr(&cfg["folders"]).iter().map(s).collect();
    let folders = if configured.iter().any(|f| !f.trim().is_empty()) { imap::configured_folders(&all, &configured) }
        else { imap::default_folders(&all, cfg_bool(cfg, "include_sent", true)) };
    if cfg_bool(cfg, "include_sent", true) && configured.is_empty() && !folders.iter().any(|f| f.is_sent) {
        warnings.push("sent folder not found; only INBOX collected".into());
    }
    let since = Local::now().date_naive() - Duration::days(cfg_i64(cfg, "lookback_days_initial", 14).clamp(1, 90));
    let max = cfg_i64(cfg, "max_messages_per_sync", 100).clamp(1, 1000) as usize;
    let me = self_addrs(cfg);
    let mut cursors = obj(&cursor["folders"]);
    let (mut fresh, mut ok_folders) = (vec![], 0usize);
    for f in &folders {
        match provider.fetch_new(f, &cursors[&f.raw], since, max) {
            Ok(batch) => {
                ok_folders += 1;
                if batch.reset { warnings.push(format!("{}: UIDVALIDITY changed; resynced the last {} days", f.name, cfg_i64(cfg, "lookback_days_initial", 14))); }
                if batch.truncated > 0 { warnings.push(format!("{}: {} older new messages skipped (max_messages_per_sync={max})", f.name, batch.truncated)); }
                warnings.extend(batch.warnings.iter().map(|w| format!("{}: {w}", f.name)));
                let ctx = normalize::Ctx { account: &account, folder: &f.name, folder_is_sent: f.is_sent, self_addrs: &me };
                for m in &batch.messages {
                    match normalize::normalize(&m.raw, &m.key, m.internal_date.as_deref(), m.partial, &ctx) {
                        Some(mut r) => {
                            merge_obj(&mut r, m.extra.clone());
                            let mut pref = json!({"folder_raw": f.raw, "key": m.key});
                            if let Some(iid) = m.item_id.as_deref().filter(|id| !id.is_empty()) {
                                pref["item_id"] = json!(iid);
                            }
                            r["provider_ref"] = pref;
                            // Part-by-part fetches see every attachment; the partial MIME prefix may not.
                            if m.partial && !m.attachments.is_empty() {
                                r["attachments"] = json!(m.attachments.iter().take(normalize::MAX_ATTACHMENTS).map(|p| json!({"name": util::clip(&p.name, 120), "size": p.size})).collect::<Vec<_>>());
                            }
                            if let Some(root) = att_root.filter(|_| r["is_bulk"] != true) {
                                let parts = if m.partial { m.attachments.clone() } else { normalize::attachment_parts(&m.raw) };
                                match crate::data::attachment_store::cache_mail(root, &col.source_key, &col.domain, &s(&r["id"]), parts) {
                                    Ok(n) => cached += n,
                                    Err(e) => warnings.push(format!("{}: attachments not cached: {}", f.name, util::clip(&e, 120))),
                                }
                            }
                            fresh.push(r)
                        }
                        None => warnings.push(format!("{}: message {} could not be parsed", f.name, m.uid)),
                    }
                }
                cursors[&f.raw] = batch.cursor;
            }
            Err(e) => errors.push(format!("{}: {}", f.name, util::clip(&e, 200))),
        }
    }
    provider.close();
    let failed = ok_folders == 0 && !folders.is_empty();
    let (messages, added) = merge_records(arr(&previous["messages"]), fresh);
    let ns = seen_key(col);
    let mut seen_set: IndexSet<String> = arr(&seen[&ns]).iter().map(s).collect();
    let new: Vec<&Value> = messages.iter().filter(|m| added.contains(&s(&m["id"])) && !seen_set.contains(&s(&m["id"]))).collect();
    let (new_count, new_bulk) = (new.len(), new.iter().filter(|m| m["is_bulk"] == true).count());
    seen_set.extend(new.iter().map(|m| s(&m["id"])));
    seen[&ns] = retained_set(&seen_set, 5000);
    let sent = folders.iter().find(|f| f.is_sent).map(|f| f.name.clone());
    let res = json!({
        "account": account, "new_count": new_count, "new_bulk_count": new_bulk, "messages_count": messages.len(),
        "sent_folder": sent, "cursor": {"folders": cursors}, "attachments_cached": cached,
    });
    finish(out, col, &previous, messages, &folders, res, errors, warnings, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake { folders: Vec<Folder>, batches: std::collections::HashMap<String, Vec<(String, Vec<u8>)>>, seen_cursors: Vec<Value>, fail: bool }
    impl MailProvider for Fake {
        fn folders(&mut self) -> Result<Vec<Folder>> { if self.fail { Err("boom".into()) } else { Ok(self.folders.clone()) } }
        fn fetch_new(&mut self, f: &Folder, cursor: &Value, _since: chrono::NaiveDate, _max: usize) -> Result<FolderBatch> {
            self.seen_cursors.push(cursor.clone());
            let msgs = self.batches.remove(&f.raw).unwrap_or_default();
            let last = msgs.len() as u64;
            Ok(FolderBatch {
                messages: msgs.into_iter().enumerate().map(|(i, (k, raw))| RawMessage { uid: i as u32 + 1, key: k, internal_date: None, size: raw.len() as u64, raw, partial: false, extra: Value::Null, attachments: vec![], item_id: None }).collect(),
                cursor: json!({"uidvalidity": 1, "last_uid": last}), truncated: 0, reset: false, warnings: vec![],
            })
        }
        fn close(&mut self) {}
    }

    fn col() -> Collector {
        Collector { domain: "work".into(), kind: "mail".into(), config: json!({"enabled": true, "username": "you@example.com", "label": "Work"}),
            source_key: "work_mail_main".into(), inbox: "inbox/work".into(), inbox_key: "work".into(), account: Some("main".into()), connection: "work-mail".into(), primary: true, label: String::new() }
    }
    fn mail(mid: &str, from: &str, extra: &str) -> Vec<u8> {
        let date = Local::now().to_rfc2822();
        format!("From: {from}\r\nTo: you@example.com\r\nSubject: s {mid}\r\nDate: {date}\r\nMessage-ID: <{mid}@example.org>\r\n{extra}\r\nbody {mid}\r\n").into_bytes()
    }

    #[test]
    fn sync_writes_private_snapshot_dedupes_across_folders_and_tracks_seen() {
        let tmp = util::test_root();
        let out = tmp.path().join("inbox/work/mail/main");
        let inbox = Folder { raw: "INBOX".into(), name: "INBOX".into(), is_sent: false };
        let sent = Folder { raw: "&XfJT0ZAB-".into(), name: "已发送".into(), is_sent: true };
        let mut fake = Fake { folders: vec![inbox.clone(), sent.clone()], seen_cursors: vec![], fail: false, batches: [
            ("INBOX".to_string(), vec![("1:1".to_string(), mail("a", "alice@example.org", "")), ("1:2".into(), mail("n", "news@example.org", "List-Id: <l.example.org>\r\n")), ("1:3".into(), mail("dup", "you@example.com", ""))]),
            ("&XfJT0ZAB-".to_string(), vec![("1:9".to_string(), mail("dup", "you@example.com", ""))]),
        ].into_iter().collect() };
        let mut seen = json!({});
        let res = sync_with(&out, &col(), &mut seen, &json!({}), &mut fake, None).unwrap();
        assert_eq!((res["status"].as_str(), res["new_count"].as_u64(), res["new_bulk_count"].as_u64(), res["messages_count"].as_u64()), (Some("ok"), Some(3), Some(1), Some(3)), "{res}");
        assert_eq!(res["cursor"]["folders"]["&XfJT0ZAB-"], json!({"uidvalidity": 1, "last_uid": 1}));
        let path = out.join("latest.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let doc = util::read_json(&path);
        assert_eq!(doc["folders"], json!([{"name": "INBOX", "is_sent": false}, {"name": "已发送", "is_sent": true}]));
        assert!(doc["messages"].as_array().unwrap().iter().all(|m| m["id"].as_str().unwrap().starts_with("mail:") && m.get("raw").is_none()));
        assert_eq!(seen["mail:work:main"].as_array().unwrap().len(), 3);

        // Second run: cursor is passed back per folder, nothing new, previous records retained.
        let cursor = res["cursor"].clone();
        let res2 = sync_with(&out, &col(), &mut seen, &cursor, &mut fake, None).unwrap();
        assert_eq!((res2["new_count"].as_u64(), res2["messages_count"].as_u64()), (Some(0), Some(3)));
        assert_eq!(fake.seen_cursors[2], json!({"uidvalidity": 1, "last_uid": 3}));

        // Listing failure keeps the old data and marks it stale.
        fake.fail = true;
        let res3 = sync_with(&out, &col(), &mut seen, &cursor, &mut fake, None).unwrap();
        assert_eq!((res3["status"].as_str(), res3["stale"].as_bool()), (Some("error"), Some(true)));
        let doc = util::read_json(&path);
        assert_eq!((doc["messages"].as_array().unwrap().len(), doc["stale"].as_bool()), (3, Some(true)));
    }

    #[test]
    fn new_messages_cache_attachments_unless_bulk_or_redaction_mode() {
        let tmp = crate::base::testkit::root_with_domains(json!([{"id": "work", "label": "Work", "inbox_dir": "inbox/work"}]));
        let root = tmp.path();
        let out = root.join("inbox/work/mail/main");
        let with_att = |mid: &str, extra: &str| {
            let date = Local::now().to_rfc2822();
            format!("From: alice@example.org\r\nTo: you@example.com\r\nSubject: s {mid}\r\nDate: {date}\r\nMessage-ID: <{mid}@example.org>\r\n{extra}MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"m\"\r\n\r\n--m\r\nContent-Type: text/plain\r\n\r\nsee attached\r\n--m\r\nContent-Type: application/pdf; name=\"plan.pdf\"\r\nContent-Disposition: attachment; filename=\"plan.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--m--\r\n").into_bytes()
        };
        let inbox = Folder { raw: "INBOX".into(), name: "INBOX".into(), is_sent: false };
        let mut fake = Fake { folders: vec![inbox], seen_cursors: vec![], fail: false, batches: [
            ("INBOX".to_string(), vec![("1:1".to_string(), with_att("a", "")), ("1:2".into(), with_att("n", "List-Id: <l.example.org>\r\n"))]),
        ].into_iter().collect() };
        let res = sync_with(&out, &col(), &mut json!({}), &json!({}), &mut fake, Some(root)).unwrap();
        assert_eq!(res["attachments_cached"], 1, "{res}");
        let (id, bulk_id) = (normalize::record_id("main", "INBOX", "1:1"), normalize::record_id("main", "INBOX", "1:2"));
        let dir = root.join("state/attachments/_cache").join(util::sha256("work_mail_main", 12)).join(crate::data::attachment_store::source_digest(&id));
        let man = util::read_json(&dir.join("manifest.json"));
        assert_eq!((man["source_id"].as_str(), man["domain"].as_str()), (Some(id.as_str()), Some("work")));
        assert!(!root.join("state/attachments/_cache").join(util::sha256("work_mail_main", 12)).join(crate::data::attachment_store::source_digest(&bulk_id)).exists());
        // The snapshot still holds names and sizes only.
        assert!(!util::read_text(&out.join("latest.json")).unwrap().contains("JVBERi0x"));

        util::write_json(&root.join("config/wechat_policy.json"), &json!({"redaction_mode": "strict"})).unwrap();
        let mut fake2 = Fake { folders: vec![Folder { raw: "INBOX".into(), name: "INBOX".into(), is_sent: false }], seen_cursors: vec![], fail: false,
            batches: [("INBOX".to_string(), vec![("1:3".to_string(), with_att("b", ""))])].into_iter().collect() };
        let res = sync_with(&out, &col(), &mut json!({}), &json!({}), &mut fake2, Some(root)).unwrap();
        assert_eq!(res["attachments_cached"], 0);
    }

    #[test]
    fn retention_drops_old_records_and_missing_credentials_keep_data() {
        let old = json!({"id": "mail:000000000001", "message_id_hash": "h1", "date": (Local::now() - Duration::days(40)).to_rfc3339()});
        let recent = json!({"id": "mail:000000000002", "message_id_hash": "h2", "date": Local::now().to_rfc3339()});
        let (kept, added) = merge_records(vec![old, recent.clone()], vec![recent.clone()]);
        assert_eq!((kept.len(), added.len()), (1, 0));
        let tmp = util::test_root();
        let c = col();
        let res = sync(tmp.path(), &c, &mut json!({}), &Value::Null).unwrap();
        assert_eq!(res["api_status"], "credential_missing");
        assert!(tmp.path().join("inbox/work/mail/main/latest.json").is_file());
        assert!(ProviderKind::parse("graph").unwrap_err().contains("not supported"));
        assert_eq!(ProviderKind::parse("EWS").unwrap(), ProviderKind::Ews);
        assert_eq!(ProviderKind::parse("").unwrap(), ProviderKind::Imap);
        assert_eq!(self_addrs(&json!({"username": "You@Example.com", "self_aliases": ["alias@example.com", "nope"]})), ["you@example.com", "alias@example.com"]);
    }
}
