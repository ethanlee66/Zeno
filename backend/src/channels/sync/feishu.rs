use super::{cfg_bool, cfg_i64, first_present, retained_set};
use crate::{
    base::{
        feishu_ids::{P2P_PEER_CACHE, SELF_CACHE, cached_p2p_peers, is_human_peer_name, is_raw_chat_id, known_self_open_ids},
        runtime, sources::Collector, timestamps, util::{self, Result, arr, s},
    },
    data::todos::Todos,
};
use chrono::{DateTime, Duration, FixedOffset, Local, SecondsFormat, Utc};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::Path, time::{Duration as Wait, Instant}};

pub(crate) mod history;

/// `--profile` arguments for `lark-cli`. Empty and `default` pass nothing, so the CLI uses its current profile:
/// `default` is only Zeno's name for that, and an app set up without a name is not called `default` in the CLI.
pub fn profile_args(profile: &str) -> Vec<String> {
    match profile.trim() { "" | "default" => vec![], p => vec!["--profile".into(), p.into()] }
}

/// Run `lark-cli` and return `data`. Success JSON goes to stdout; error JSON (`error.message`) to stderr.
pub fn call(root: &Path, profile: &str, args: &[String], timeout: u64) -> Result<Value> {
    let mut cmd = runtime::strings(&["lark-cli"]);
    cmd.extend(profile_args(profile));
    cmd.extend_from_slice(args);
    let out = runtime::run(root, &cmd, timeout as f64, None, None);
    for text in [out.stdout.trim(), out.stderr.trim()] {
        let Ok(v) = serde_json::from_str::<Value>(text) else { continue };
        if v["ok"] == true { return Ok(v["data"].clone()); }
        let err = s(&v["error"]["message"]);
        if !err.is_empty() { return Err(err); }
    }
    Err(match (out.stderr.trim(), out.stdout.trim()) {
        ("", "") => format!("lark-cli rc={}", out.code),
        ("", o) => o.chars().take(200).collect(),
        (e, _) => e.chars().take(200).collect(),
    })
}

/// The whole `zeno-sync` process is stopped after 120 s, which would lose everything it fetched. Reply lookups are
/// repeated by the next sync, so they get only the time left over, counted from the start of this connection's sync.
const THREADS_BUDGET: (Wait, Wait) = (Wait::from_secs(30), Wait::from_secs(75));
const HISTORY_BUDGET: (Wait, Wait) = (Wait::from_secs(20), Wait::from_secs(95));

/// Runs `fetch` with at most `cap` seconds, and not at all after `deadline`.
fn before(deadline: Instant, cap: u64, fetch: impl FnOnce(u64) -> Result<Value>) -> Result<Value> {
    match deadline.saturating_duration_since(Instant::now()).as_secs() {
        0 => Err("out of time, continued by the next sync".into()),
        left => fetch(left.min(cap)),
    }
}

const SELF_REFRESH_SECS: i64 = 86_400;
const SELF_RETRY_SECS: i64 = 3_600;

fn save_p2p_peers(root: &Path, peers: &HashMap<String, String>) {
    let mut obj = serde_json::Map::new();
    let mut entries: Vec<_> = peers.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in entries {
        obj.insert(k.clone(), json!(v));
    }
    let _ = util::write_json(&root.join(P2P_PEER_CACHE), &Value::Object(obj));
}

pub fn backfill_p2p_chat_names(rows: &mut [Value], peers: &HashMap<String, String>) {
    for row in rows {
        let (cid, cname) = (s(&row["chat_id"]), s(&row["chat_name"]));
        if cname.is_empty() || (!cid.is_empty() && cname == cid) || is_raw_chat_id(&cname) {
            if let Some(peer) = peers.get(&cid) {
                row["chat_name"] = json!(peer);
            }
        }
    }
}

/// Resolve `oc_... -> peer display name` for 1:1 Feishu chats, reading `state/feishu_p2p_peers.json` first and
/// lazily scanning `inbox/<domain>/feishu/` JSONL snapshots only when a requested chat id is missing from cache.
pub fn resolve_p2p_peers_for_ids(root: &Path, inbox: &str, needed: &HashSet<String>) -> HashMap<String, String> {
    let mut peers = cached_p2p_peers(root);
    if needed.is_empty() || needed.iter().all(|id| peers.contains_key(id)) {
        return peers;
    }
    let out = root.join(inbox).join("feishu");
    let mut self_ids = known_self_open_ids(root);
    let latest = util::read_json(&out.join("latest.json"));
    let mut files: Vec<_> = fs::read_dir(&out).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_file() && p.file_name().is_some_and(|n| util::is_match(r"^....-..-..\.jsonl$", &n.to_string_lossy())))
        .collect();
    files.sort_by(|a, b| b.cmp(a));

    let mut dirty = false;
    let mut harvest = |rows: &[Value], self_ids: &mut HashSet<String>, peers: &mut HashMap<String, String>| {
        for r in rows {
            if r["direction"] == "out" {
                let sid = s(&r["sender_id"]).trim().to_string();
                if !sid.is_empty() { self_ids.insert(sid); }
            }
        }
        for r in rows {
            if !s(&r["chat_type"]).eq_ignore_ascii_case("p2p") || r["direction"] != "in" { continue; }
            let sid = s(&r["sender_id"]).trim().to_string();
            if !sid.is_empty() && self_ids.contains(&sid) { continue; }
            let (cid, snd) = (s(&r["chat_id"]).trim().to_string(), s(&r["sender"]).trim().to_string());
            if !cid.is_empty() && is_human_peer_name(&snd) && !peers.contains_key(&cid) {
                peers.insert(cid, snd);
                dirty = true;
            }
        }
    };
    let latest_rows = arr(&latest["window_messages"]);
    harvest(&latest_rows, &mut self_ids, &mut peers);
    for file in files {
        if needed.iter().all(|id| peers.contains_key(id)) { break; }
        let rows = util::jsonl(&file);
        harvest(&rows, &mut self_ids, &mut peers);
    }
    if dirty {
        save_p2p_peers(root, &peers);
    }
    peers
}

/// Owner openId from `lark-cli whoami` JSON (`onBehalfOf.openId`, also accepted under `data`). Only this field is
/// read; token status and every other field are ignored and never logged.
fn whoami_open_id(doc: &Value) -> Option<String> {
    [&doc["onBehalfOf"]["openId"], &doc["data"]["onBehalfOf"]["openId"]].into_iter()
        .map(|v| s(v).trim().to_string()).find(|v| !v.is_empty())
}

fn whoami(root: &Path, profile: &str) -> Option<String> {
    let mut cmd = runtime::strings(&["lark-cli"]);
    cmd.extend(profile_args(profile));
    cmd.push("whoami".into());
    let out = runtime::run(root, &cmd, 15.0, None, None);
    serde_json::from_str::<Value>(out.stdout.trim()).ok().as_ref().and_then(whoami_open_id)
}

/// The owner's openId for a profile (each profile has its own), cached in `state/feishu_self.json` as
/// `{profile: {open_id, fetched_at}}`. Refreshed at most daily; a failed lookup is retried after an hour and keeps the
/// last known id. Never resolved → `None`, so every message stays inbound.
pub fn self_open_id(root: &Path, profile: &str, now: DateTime<FixedOffset>, fetch: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let key = match profile.trim() { "" => "default", p => p };
    let path = root.join(SELF_CACHE);
    let _lock = util::Lock::acquire(root, "feishu-self.lock").ok();
    let mut doc = util::read_json(&path);
    if !doc.is_object() { doc = json!({}); }
    let entry = &doc[key];
    let cached = Some(s(&entry["open_id"]).trim().to_string()).filter(|v| !v.is_empty());
    let age = |k: &str| DateTime::parse_from_rfc3339(&s(&entry[k])).ok().map(|t| (now - t).num_seconds());
    let fresh = cached.is_some() && age("fetched_at").is_some_and(|a| (0..SELF_REFRESH_SECS).contains(&a));
    let backing_off = age("failed_at").is_some_and(|a| (0..SELF_RETRY_SECS).contains(&a));
    if fresh || backing_off { return cached; }
    let stamp = now.to_rfc3339_opts(SecondsFormat::Secs, false);
    let got = fetch(profile);
    match &got {
        Some(id) => doc[key] = json!({"open_id": id, "fetched_at": stamp}),
        None => doc[key]["failed_at"] = json!(stamp),
    }
    let _ = util::write_json(&path, &doc);
    got.or(cached)
}

/// Search supplies chat metadata. Chat history can omit it, especially on expanded replies.
fn normalize_message(m: &Value, tag: &str, chat_name: &str, chat_type: &str, self_id: Option<&str>) -> Value {
    let or = |v: &Value, fallback: &str| v.as_str().filter(|v| !v.is_empty()).unwrap_or(fallback).to_owned();
    let chat_id = tag.strip_prefix("watch:").or_else(|| tag.strip_prefix("todo_followup:")).unwrap_or("");
    let cid = or(&m["chat_id"], chat_id);
    let sender_id = s(&m["sender"]["id"]);
    let direction = if self_id == Some(sender_id.as_str()) { "out" } else { "in" };
    let mut row = json!({
        "id": s(&m["message_id"]), "source_tag": tag,
        "chat_name": or(&m["chat_name"], if chat_name.is_empty() { &cid } else { chat_name }),
        "chat_id": cid, "chat_type": or(&m["chat_type"], chat_type),
        "sender": or(&m["sender"]["name"], &sender_id),
        "sender_type": s(&m["sender"]["sender_type"]), "create_time": m["create_time"],
        "content": s(&m["content"]), "sender_id": sender_id, "direction": direction,
    });
    if util::present(&m["reply_to"]) { row["reply_to"] = m["reply_to"].clone(); }
    row
}

/// The CLI lists thread roots only, attaching replies to each root. Every reply has
/// its own id, sender and timestamp and must survive even when its root was already seen.
fn replies(items: &Value, root: &Value, self_id: Option<&str>) -> Vec<Value> {
    let mut rows = Vec::new();
    let tag = s(&root["source_tag"]);
    let reply_tag = if tag == "at_me" { "thread" } else { &tag };
    let (name, kind) = (s(&root["chat_name"]), s(&root["chat_type"]));
    for reply in items.as_array().into_iter().flatten() {
        if !util::present(&reply["message_id"]) || reply["message_id"] == root["id"] { continue; }
        if util::present(&reply["chat_id"]) && util::present(&root["chat_id"]) && reply["chat_id"] != root["chat_id"] { continue; }
        let mut row = normalize_message(reply, reply_tag, &name, &kind, self_id);
        if !util::present(&row["chat_id"]) { row["chat_id"] = root["chat_id"].clone(); }
        if !util::present(&row["reply_to"]) { row["reply_to"] = root["id"].clone(); }
        rows.push(row);
    }
    rows
}

pub fn normalize(data: &Value, tag: &str, chat_name: &str, chat_type: &str, self_id: Option<&str>) -> Vec<Value> {
    let mut rows = Vec::new();
    for host in data["messages"].as_array().into_iter().flatten().filter(|m| util::present(&m["message_id"])) {
        let root = normalize_message(host, tag, chat_name, chat_type, self_id);
        rows.extend(replies(&host["thread_replies"], &root, self_id));
        rows.push(root);
    }
    rows
}

fn insert_message(messages: &mut IndexMap<String, Value>, msg: Value) {
    // A search hit can also occur inside a thread. Keep the search tag and add the missing link.
    messages.entry(s(&msg["id"])).and_modify(|prev| {
        if !util::present(&prev["reply_to"]) && util::present(&msg["reply_to"]) {
            prev["reply_to"] = msg["reply_to"].clone();
        }
    }).or_insert(msg);
}

/// Feishu rejects a whole batch over a single unknown ID, but names all of them ("Invalid ids: [om_x, om_y]").
/// Leave those out, so that a mistyped source cannot hide the replies to the others.
fn fetch_by_id(mut ids: Vec<&str>, fetch: &mut impl FnMut(Vec<String>) -> Result<Value>) -> Result<Vec<Value>> {
    while !ids.is_empty() {
        let e = match fetch(runtime::strings(&["im", "+messages-mget", "--message-ids", &ids.join(",")])) {
            Ok(data) => return Ok(arr(&data["messages"])),
            Err(e) => e,
        };
        let (asked, invalid) = (ids.len(), e.split_once("Invalid ids:").map_or("", |(_, named)| named));
        ids.retain(|id| !invalid.contains(id));
        if ids.len() == asked { return Err(e); }
    }
    Ok(vec![])
}

/// The replies that came after `host`, which can itself be a reply inside the thread. Times have minute precision, so
/// the position in the thread decides within the same minute.
fn later_replies(items: &Value, host: &Value, root: &Value, self_id: Option<&str>) -> Vec<Value> {
    let position = |m: &Value| s(&m["thread_message_position"]).parse::<i64>().ok();
    let (asked, place) = (time(&host["create_time"]), position(host));
    let later = arr(items).into_iter().filter(|m| time(&m["create_time"]).is_some_and(|at| asked.is_none_or(|asked| {
        at > asked || (at == asked && position(m).zip(place).is_none_or(|(m, host)| m > host))
    })));
    replies(&later.collect(), root, self_id)
}

fn incomplete_thread(host: &Value) -> bool {
    host["thread_replies_error"] == true || host["thread_has_more"] == true
        || (util::present(&host["thread_id"]) && !host["thread_replies"].is_array())
}

fn time(raw: &Value) -> Option<DateTime<FixedOffset>> {
    let ts = timestamps::parse(raw)?;
    DateTime::parse_from_rfc3339(&ts.iso).ok()
        .or_else(|| DateTime::<Utc>::from_timestamp_micros(ts.micros).map(|t| t.with_timezone(&Local).fixed_offset()))
}

struct Followup { name: String, kind: String, earliest: Option<DateTime<FixedOffset>>, open_sources: Vec<String> }

fn discover(root: &Path, domain: &str, out: &Path, watched: &HashSet<String>, max: usize, completed_days: i64) -> Result<IndexMap<String, Followup>> {
    if max == 0 { return Ok(IndexMap::new()); }
    let (mut open_ids, mut dated_ids, mut undated_ids) = (HashSet::new(), HashSet::new(), HashSet::new());
    let (cutoff_date, cutoff_dt) = (Local::now().date_naive() - Duration::days(completed_days), Local::now().fixed_offset() - Duration::days(completed_days));
    for t in Todos::new(root).list(domain, true)?.into_iter().filter(|t| !t.rejected) {
        let om_ids = t.source_ids.iter().filter(|id| id.starts_with("om_")).cloned();
        if !t.done { open_ids.extend(om_ids); }
        else if completed_days > 0 {
            match crate::data::todos::latest_date_in_todo(&t) {
                Some(d) if d >= cutoff_date => dated_ids.extend(om_ids),
                None => undated_ids.extend(om_ids),
                Some(_) => {}
            }
        }
    }
    for oid in &open_ids { dated_ids.remove(oid); undated_ids.remove(oid); }
    let ids: HashSet<String> = open_ids.iter().chain(&dated_ids).chain(&undated_ids).cloned().collect();
    if ids.is_empty() { return Ok(IndexMap::new()); }
    let matched = source_info(out, &ids);
    let mut chats: IndexMap<String, Followup> = IndexMap::new();
    for (msg_id, info) in &matched {
        let is_open = open_ids.contains(msg_id);
        if !is_open && undated_ids.contains(msg_id) && time(&info["time"]).is_none_or(|t| t < cutoff_dt) { continue; }
        let (cid, kind) = (s(&info["chat_id"]), s(&info["chat_type"]));
        if kind.eq_ignore_ascii_case("p2p") { continue; }
        let stamp = time(&info["time"]);
        let entry = chats.entry(cid).or_insert_with(|| Followup {
            name: s(&info["chat_name"]), kind: if kind.is_empty() { "group".into() } else { kind }, earliest: stamp, open_sources: vec![],
        });
        if is_open { entry.open_sources.push(msg_id.clone()); }
        if entry.name.is_empty() { entry.name = s(&info["chat_name"]); }
        if stamp.is_some() && (entry.earliest.is_none() || stamp < entry.earliest) { entry.earliest = stamp; }
    }
    // Watched chats are already fetched independently of the follow-up limit.
    let limit = max.saturating_add(chats.keys().filter(|id| watched.contains(*id)).count());
    if chats.len() > limit {
        chats.sort_by(|a, aa, b, bb| (watched.contains(b), !bb.open_sources.is_empty(), bb.earliest, b)
            .cmp(&(watched.contains(a), !aa.open_sources.is_empty(), aa.earliest, a)));
        chats.truncate(limit);
    }
    Ok(chats)
}

fn source_info(out: &Path, ids: &HashSet<String>) -> IndexMap<String, Value> {
    let mut matched: IndexMap<String, Value> = IndexMap::new();
    if ids.is_empty() { return matched; }
    let consume = |row: &Value, matched: &mut IndexMap<String, Value>| {
        let id = s(&first_present(&[&row["id"], &row["message_id"], &row["item_id"]]));
        if ids.contains(&id) && !matched.contains_key(&id) && util::present(&row["chat_id"]) {
            matched.insert(id, json!({"chat_id": row["chat_id"], "chat_name": row["chat_name"], "chat_type": row["chat_type"], "time": row["create_time"]}));
        }
    };
    let latest = util::read_json(&out.join("latest.json"));
    for key in ["window_messages", "new_messages", "flags"] {
        for row in arr(&latest[key]) { consume(&row, &mut matched); }
    }
    if matched.len() < ids.len() {
        let mut files: Vec<_> = fs::read_dir(out).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.is_file() && p.file_name().is_some_and(|n| util::is_match(r"^....-..-..\.jsonl$", &n.to_string_lossy())))
            .collect();
        files.sort_by(|a, b| b.cmp(a));
        for file in files.iter().take(60) {
            for row in util::jsonl(file) { consume(&row, &mut matched); }
            if matched.len() >= ids.len() { break; }
        }
    }
    matched
}

#[derive(Default)]
struct LateReplies {
    /// Replies by the message ID of the question, oldest question first; the replies of each in order.
    rows: IndexMap<String, Vec<Value>>,
    /// Questions whose replies could not be read, with the reason.
    failed: Vec<(String, String)>,
}

/// History is filtered by root creation time. Recheck open questions missing
/// from that window without replaying the questions or unrelated history.
fn late_replies(
    chats: &IndexMap<String, Followup>, watched: &HashSet<String>, listed: &HashSet<String>,
    self_id: Option<&str>,
    paging: &[String], mut fetch: impl FnMut(Vec<String>) -> Result<Value>,
) -> LateReplies {
    let mut missing = IndexMap::new();
    for (cid, info) in chats {
        for mid in &info.open_sources {
            if !listed.contains(mid) { missing.insert(mid.as_str(), (cid, info)); }
        }
    }
    let (mut found, mut failed) = (vec![], vec![]);
    let ids: Vec<_> = missing.keys().copied().collect();
    for batch in ids.chunks(50) {
        let hosts = match fetch_by_id(batch.to_vec(), &mut fetch) {
            Ok(hosts) => hosts,
            Err(e) => { failed.extend(batch.iter().map(|id| (id.to_string(), e.clone()))); continue }
        };
        for host in &hosts {
            let mid = s(&host["message_id"]);
            let Some(&(cid, info)) = missing.get(mid.as_str()) else { continue };
            if util::present(&host["chat_id"]) && host["chat_id"] != *cid { continue; }
            let tag = if watched.contains(cid) { format!("watch:{cid}") } else { format!("todo_followup:{cid}") };
            let root = normalize_message(host, &tag, &info.name, &info.kind, self_id);
            let mut rows = later_replies(&host["thread_replies"], host, &root, self_id);
            // Auto-expansion starts with the oldest replies. Get the newest page(s) if truncated.
            if incomplete_thread(host) {
                let thread_id = host["thread_id"].as_str().filter(|id| !id.is_empty()).unwrap_or(&mid);
                let mut args = runtime::strings(&["im", "+threads-messages-list", "--thread", thread_id, "--order", "desc"]);
                args.extend_from_slice(paging);
                match fetch(args) {
                    Ok(thread) => rows.extend(later_replies(&thread["messages"], host, &root, self_id).into_iter().rev()),
                    Err(e) => { failed.push((mid, e)); continue }
                }
            }
            rows.sort_by_key(|row| time(&row["create_time"]));
            let place = s(&host["thread_message_position"]).parse::<i64>().ok();
            found.push(((time(&host["create_time"]), place), mid, rows));
        }
    }
    found.sort_by_key(|(asked, ..)| *asked);
    LateReplies { rows: found.into_iter().map(|(_, mid, rows)| (mid, rows)).collect(), failed }
}

pub fn sync(root: &Path, col: &Collector, seen: &mut Value, cursor: &Value) -> Result<Value> {
    let me = if col.enabled() { self_open_id(root, &s(&col.config["profile"]), Local::now().fixed_offset(), &|p| whoami(root, p)) } else { None };
    sync_with(root, col, seen, cursor, &|p, a, t| call(root, p, a, t), me.as_deref())
}

pub fn sync_with(
    root: &Path, col: &Collector, seen: &mut Value, cursor: &Value, call: &impl Fn(&str, &[String], u64) -> Result<Value>, self_id: Option<&str>,
) -> Result<Value> {
    let cfg = &col.config;
    if !col.enabled() { return Ok(json!({"status": "disabled", "new_count": 0})); }
    let (out, profile, now) = (root.join(&col.inbox).join("feishu"), s(&cfg["profile"]), Local::now().fixed_offset());
    let started = Instant::now();
    let deadline = |(own, total): (Wait, Wait)| (Instant::now() + own).min(started + total);
    let (mut warnings, mut errors) = (vec![], vec![]);
    let max_hours = cfg_i64(cfg, "max_lookback_hours", 48);
    let floor = now - Duration::hours(max_hours);
    let mut since = time(cursor).map(|d| d - Duration::minutes(10)).unwrap_or(now - Duration::hours(cfg_i64(cfg, "lookback_hours_initial", 48)));
    if since < floor { warnings.push(format!("cursor older than {max_hours}h; window capped")); since = floor; }
    let iso = |t: DateTime<FixedOffset>| t.to_rfc3339_opts(SecondsFormat::Secs, false);
    let (start, end) = (iso(since), iso(now));
    let page_size = cfg_i64(cfg, "max_messages_per_sync", 50).clamp(1, 50).to_string();
    let page_limit = cfg_i64(cfg, "page_limit", 5).max(1).to_string();
    let chat_page_limit = cfg_i64(cfg, "chat_page_limit", cfg_i64(cfg, "page_limit", 5)).max(1).to_string();
    let (timeout, chat_timeout) = (cfg_i64(cfg, "paged_timeout_seconds", 90).max(1) as u64, cfg_i64(cfg, "chat_timeout_seconds", 45).max(1) as u64);
    let (mut window_incomplete, mut snapshot_incomplete) = (false, false);
    let seen_key = format!("feishu:{profile}");
    let mut seen_set: IndexSet<String> = arr(&seen[&seen_key]).into_iter().map(|v| s(&v)).collect();
    let mut messages: IndexMap<String, Value> = IndexMap::new();
    let (mut flags, mut tasks, mut shortcuts, mut mail, mut tracked) = (vec![], vec![], vec![], json!({}), vec![]);
    let previous_follow: HashSet<String> = arr(&util::read_json(&out.join("latest.json"))["followup_chat_ids"]).into_iter().map(|v| s(&v)).collect();
    let older = " (older results not fetched)";

    let mut fetch_paged = |tag: &str, args: &[String], to: u64, limit: &str, suffix: &str, warn_err: bool, incomplete: &mut bool| -> Option<(Value, bool)> {
        match call(&profile, args, to) {
            Ok(data) => {
                let more = data["has_more"] == true;
                if more { warnings.push(format!("{tag}: has_more after {limit} pages{suffix}")); *incomplete = true; }
                Some((data, more))
            }
            Err(e) => {
                if warn_err { warnings.push(format!("{tag}: {e}")); *incomplete = true; } else { errors.push(format!("{tag}: {e}")); }
                None
            }
        }
    };
    let mut listed_roots = HashSet::new();
    let mut ingest = |data: &Value, tag: &str, name: &str, kind: &str| {
        if tag.starts_with("watch:") || tag.starts_with("todo_followup:") {
            for host in data["messages"].as_array().into_iter().flatten() {
                if !incomplete_thread(host) {
                    listed_roots.insert(s(&host["message_id"]));
                }
            }
        }
        for msg in normalize(data, tag, name, kind, self_id) { insert_message(&mut messages, msg); }
    };

    if cfg_bool(cfg, "collect_recent_messages", true) {
        for (tag, sel) in [("at_me", &["--is-at-me"][..]), ("p2p", &["--chat-type", "p2p", "--exclude-sender-type", "bot"])] {
            let mut args = runtime::strings(&["im", "+messages-search"]);
            args.extend(runtime::strings(sel));
            args.extend(runtime::strings(&["--start", &start, "--end", &end, "--page-size", &page_size, "--page-all", "--page-limit", &page_limit, "--no-reactions", "--format", "json"]));
            if let Some((data, _)) = fetch_paged(tag, &args, timeout, &page_limit, older, false, &mut window_incomplete) { ingest(&data, tag, "", ""); }
        }
    }
    let chat_args = |id: &str, s: &str| runtime::strings(&["im", "+chat-messages-list", "--chat-id", id, "--start", s, "--end", &end, "--page-size", &page_size, "--page-all", "--page-limit", &chat_page_limit, "--no-reactions", "--format", "json"]);
    let watch_ids: Vec<String> = arr(&cfg["watch_chat_ids"]).into_iter().filter(util::present).map(|v| s(&v)).collect();
    for id in &watch_ids {
        let tag = format!("watch:{id}");
        if let Some((data, _)) = fetch_paged(&tag, &chat_args(id, &start), chat_timeout, &chat_page_limit, older, false, &mut window_incomplete) { ingest(&data, &tag, "", ""); }
    }
    let mut completed_tracked = 0usize;
    let mut late = LateReplies::default();
    if cfg_bool(cfg, "follow_open_todo_chats", true) {
        let watch_set: HashSet<String> = watch_ids.into_iter().collect();
        let chats = discover(root, &col.domain, &out, &watch_set, cfg_i64(cfg, "max_followup_chats", 10).max(0) as usize, cfg_i64(cfg, "followup_completed_days", 7).max(0))?;
        for (id, info) in &chats {
            if watch_set.contains(id) { continue; }
            let cs = if !previous_follow.contains(id) { info.earliest.map(|t| since.min((t - Duration::minutes(1)).max(floor))).unwrap_or(since) } else { since };
            let tag = format!("todo_followup:{id}");
            if let Some((data, more)) = fetch_paged(&tag, &chat_args(id, &iso(cs)), chat_timeout, &chat_page_limit, older, true, &mut window_incomplete) {
                if !more { tracked.push(id.clone()); if info.open_sources.is_empty() { completed_tracked += 1; } }
                ingest(&data, &tag, &info.name, &info.kind);
            }
        }

        let paging = runtime::strings(&["--page-size", &page_size, "--page-all", "--page-limit", &chat_page_limit]);
        let until = deadline(THREADS_BUDGET);
        late = late_replies(&chats, &watch_set, &listed_roots, self_id, &paging, |mut args| {
            args.extend(runtime::strings(&["--no-reactions", "--format", "json"]));
            before(until, chat_timeout, |secs| call(&profile, &args, secs))
        });
        // Replies in a thread do not say what they answer, and the listing above linked them to the thread's first
        // message. Link each to the latest open question before it.
        for row in late.rows.values().flatten() {
            if time(&row["create_time"]).is_some_and(|t| (floor..=now).contains(&t)) {
                messages.entry(s(&row["id"])).and_modify(|prev| prev["reply_to"] = row["reply_to"].clone()).or_insert_with(|| row.clone());
            }
        }
    }
    if cfg_bool(cfg, "collect_flags", true) {
        let limit = cfg_i64(cfg, "flags_page_limit", 20).max(1).to_string();
        let args = runtime::strings(&["im", "+flag-list", "--page-all", "--page-limit", &limit, "--format", "json"]);
        if let Some((data, _)) = fetch_paged("flags", &args, timeout, &limit, "", false, &mut snapshot_incomplete).filter(|(d, _)| d.is_object()) {
            let msgs = arr(&data["messages"]);
            for item in arr(&data["flag_items"]) {
                let mut row = if item["message"].is_object() { item["message"].clone() }
                    else { msgs.iter().find(|m| m["message_id"] == item["item_id"]).cloned().unwrap_or(json!({})) };
                for (k, v) in item.as_object().into_iter().flatten().filter(|(k, _)| k.as_str() != "message") { row[k] = v.clone(); }
                flags.push(row);
            }
        }
    }
    if cfg_bool(cfg, "collect_tasks", false) {
        let args = runtime::strings(&["task", "+get-my-tasks", "--complete=false", "--page-all", "--page-limit", &page_limit, "--format", "json"]);
        if let Some((data, _)) = fetch_paged("tasks", &args, timeout, &page_limit, older, false, &mut snapshot_incomplete).filter(|(d, _)| d.is_object()) {
            tasks = arr(&data["items"]);
        }
    }
    if cfg_bool(cfg, "collect_shortcuts", false) {
        match call(&profile, &runtime::strings(&["im", "+feed-shortcut-list", "--no-detail", "--format", "json"]), 35) {
            Ok(data) => shortcuts = arr(&data["shortcuts"]),
            Err(e) => errors.push(format!("shortcuts: {e}")),
        }
    }
    if cfg_bool(cfg, "collect_mail", false) {
        match call(&profile, &runtime::strings(&["mail", "user_mailbox.messages", "list", "--user-mailbox-id", "me", "--page-size", "10", "--format", "json"]), 25) {
            Ok(data) if data.is_object() => {
                let items = arr(&data["items"]);
                mail = json!({"recent_count": items.len(), "message_ids": items.into_iter().take(10).collect::<Vec<_>>()});
            }
            Err(e) => mail = json!({"status": "skipped", "reason": e.chars().take(120).collect::<String>()}),
            _ => {}
        }
    }

    // Both lookups are repeated until they work and say nothing about flags or tasks, so a failure is no more than a
    // warning: `incomplete` would keep the catch-up from noticing finished tasks.
    let reasons: IndexSet<&String> = late.failed.iter().map(|(_, e)| e).collect();
    warnings.extend(reasons.into_iter().map(|e| format!("todo_threads: {e}")));
    let until = deadline(HISTORY_BUDGET);
    if let Some(me) = self_id.filter(|s| !s.is_empty()) && until > Instant::now() + Wait::from_secs(5) {
        let scan = history::Scan { root, col, me, now, healthy: errors.is_empty(), threads: &late.rows, live: &messages };
        if let Err(e) = scan.step(|mut args| {
            args.extend(runtime::strings(&["--no-reactions", "--format", "json"]));
            before(until, chat_timeout, |secs| call(&profile, &args, secs))
        }) {
            warnings.push(format!("todo_reply_backfill: {e}"));
        }
    }
    let mut messages: Vec<_> = messages.into_values().collect();
    let mut peers = cached_p2p_peers(root);
    let mut peers_dirty = false;
    if let Some(me) = self_id {
        for m in &messages {
            if s(&m["chat_type"]).eq_ignore_ascii_case("p2p") && m["direction"] == "in" && s(&m["sender_id"]) != me {
                let (cid, snd) = (s(&m["chat_id"]).trim().to_string(), s(&m["sender"]).trim().to_string());
                if !cid.is_empty() && is_human_peer_name(&snd) && peers.get(&cid) != Some(&snd) {
                    peers.insert(cid, snd);
                    peers_dirty = true;
                }
            }
        }
        if peers_dirty { save_p2p_peers(root, &peers); }
    }
    backfill_p2p_chat_names(&mut messages, &peers);
    let new: Vec<_> = messages.iter().filter(|m| !seen_set.contains(&s(&m["id"]))).cloned().collect();
    seen_set.extend(new.iter().map(|m| s(&m["id"])));
    seen[&seen_key] = retained_set(&seen_set, 5000);
    let cursor_ok = errors.is_empty() && !window_incomplete;
    let incomplete = !cursor_ok || snapshot_incomplete;
    let status = if cursor_ok { "ok" } else if !messages.is_empty() || !tasks.is_empty() || !flags.is_empty() || errors.is_empty() { "partial" } else { "error" };
    util::write_json(&out.join("latest.json"), &json!({
        "synced_at": end, "domain": col.inbox_key, "profile": profile, "window_start": start, "window_end": end,
        "new_messages_count": new.len(), "total_window_messages": messages.len(), "new_messages": new,
        "window_messages": messages, "flags": flags, "tasks": tasks, "shortcuts_count": shortcuts.len(),
        "followup_chat_ids": tracked, "mail": mail, "incomplete": incomplete, "cursor_ok": cursor_ok, "errors": errors, "warnings": warnings,
    }))?;
    util::append_jsonl(&out.join(format!("{}.jsonl", now.format("%Y-%m-%d"))), &new)?;
    Ok(json!({
        "status": status, "profile": profile, "new_count": new.len(), "window_count": messages.len(),
        "flags_count": flags.len(), "tasks_count": tasks.len(), "followup_chats_count": tracked.len(),
        "followup_completed_chats_count": completed_tracked, "incomplete": incomplete, "cursor_ok": cursor_ok, "errors": errors, "warnings": warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn col(config: Value) -> Collector {
        Collector { domain: "personal".into(), kind: "feishu".into(), config, source_key: "feishu".into(), inbox: "inbox/personal".into(), inbox_key: "personal".into(), account: None, connection: "personal-feishu".into(), primary: true, label: String::new() }
    }

    #[test]
    fn collectors_dedupe_and_preserve_partial_failure_cursor_contract() {
        let root = util::test_root();
        let (c, mut seen) = (col(json!({"enabled": true, "profile": "synthetic"})), json!({}));
        let fetch = |_: &str, args: &[String], _: u64| {
            if args.iter().any(|a| a == "+flag-list") { Err("fixture flag failure".into()) }
            else { Ok(json!({"messages": [{"message_id": "om_fixture", "chat_id": "c", "content": "Message", "sender": {"name": "Tester"}}]})) }
        };
        let first = sync_with(root.path(), &c, &mut seen, &Value::Null, &fetch, None).unwrap();
        let second = sync_with(root.path(), &c, &mut seen, &Value::Null, &fetch, None).unwrap();
        assert_eq!((&first["status"], &first["new_count"], &second["new_count"], &second["cursor_ok"]), (&json!("partial"), &json!(1), &json!(0), &json!(false)));
        assert_eq!(util::read_json(&root.path().join("inbox/personal/feishu/latest.json"))["window_messages"][0]["source_tag"], "at_me");
    }

    #[test]
    fn messages_carry_sender_id_and_code_decided_direction() {
        let root = util::test_root();
        let c = col(json!({"enabled": true, "profile": "synthetic", "collect_flags": false}));
        let fetch = |_: &str, args: &[String], _: u64| Ok(if args.iter().any(|a| a == "--is-at-me") {
            json!({"messages": [
                {"message_id": "om_fixture_out", "chat_id": "c", "content": "mine", "sender": {"name": "Owner", "id": "ou_self"}},
                {"message_id": "om_fixture_in", "chat_id": "c", "content": "theirs", "sender": {"name": "Peer", "id": "ou_peer"}},
                {"message_id": "om_fixture_noid", "chat_id": "c", "content": "?", "sender": {"name": "Bot"}},
            ]})
        } else { json!({"messages": []}) });
        let dirs = |path: &Path| -> Vec<(String, String, String)> {
            arr(&util::read_json(path)["window_messages"]).iter().map(|m| (s(&m["id"]), s(&m["sender_id"]), s(&m["direction"]))).collect()
        };
        let latest = root.path().join("inbox/personal/feishu/latest.json");
        sync_with(root.path(), &c, &mut json!({}), &Value::Null, &fetch, Some("ou_self")).unwrap();
        assert_eq!(dirs(&latest), vec![
            ("om_fixture_out".into(), "ou_self".into(), "out".into()), ("om_fixture_in".into(), "ou_peer".into(), "in".into()), ("om_fixture_noid".into(), "".into(), "in".into()),
        ]);
        let snap = util::read_json(&latest);
        assert_eq!((s(&snap["window_messages"][0]["sender"]), s(&snap["window_messages"][0]["source_tag"])), ("Owner".into(), "at_me".into()));
        let jsonl = util::jsonl(&root.path().join(format!("inbox/personal/feishu/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        assert_eq!(s(&jsonl[0]["direction"]), "out");
        sync_with(root.path(), &c, &mut json!({}), &Value::Null, &fetch, None).unwrap();
        assert!(dirs(&latest).iter().all(|(_, _, d)| d == "in"), "unknown self must default to inbound");
    }

    #[test]
    fn late_thread_replies_are_scoped_to_open_sources_and_deduplicated() {
        let root = util::test_root();
        let r = root.path();
        let c = col(json!({"enabled":true,"profile":"p","collect_flags":false,"watch_chat_ids":["oc_watched"],"max_followup_chats":1}));
        util::atomic_write(&r.join("todos/personal.md"), b"- [ ] One `om_a`\n- [ ] Two `om_b`\n- [x] Done `om_c`\n").unwrap();
        let now = Local::now().fixed_offset();
        let old = (now - Duration::days(5)).to_rfc3339();
        let recent = (now - Duration::minutes(1)).to_rfc3339();
        let dir = r.join("inbox/personal/feishu");
        util::append_jsonl(&dir.join("2026-01-01.jsonl"), &[
            json!({"id":"om_a","chat_id":"oc_one","chat_name":"One","chat_type":"group","create_time":old}),
            json!({"id":"om_b","chat_id":"oc_watched","chat_name":"Two","chat_type":"group","create_time":old}),
            json!({"id":"om_c","chat_id":"oc_one","chat_type":"group","create_time":old}),
        ]).unwrap();
        let answer = json!({"message_id":"om_answer","sender":{"id":"ou_me"},"content":"已办结","create_time":recent});
        let fetch = |_: &str, args: &[String], _: u64| Ok(match args[1].as_str() {
            "+messages-mget" => {
                assert_eq!(args[3], "om_a,om_b");
                json!({"messages":[
                    {"message_id":"om_a","thread_id":"omt_a","thread_has_more":true,"thread_replies":[{"message_id":"om_expired","create_time":old}]},
                    {"message_id":"om_b","thread_replies":[{"message_id":"om_ok","create_time":recent,"content":"已解决"}]},
                    {"message_id":"om_c","thread_replies":[{"message_id":"om_ignore","create_time":recent}]}
                ]})
            }
            "+threads-messages-list" => {
                assert_eq!(args[3], "omt_a");
                assert!(args.contains(&"desc".into()));
                json!({"messages":[answer,answer]})
            }
            _ => json!({"messages":[]}),
        });
        let mut seen = json!({});
        let run = |seen: &mut Value| sync_with(r, &c, seen, &json!(recent), &fetch, Some("ou_me")).unwrap();
        assert_eq!(run(&mut seen)["new_count"], 2);
        let latest = util::read_json(&dir.join("latest.json"));
        let rows = &latest["new_messages"];
        assert_eq!((&rows[0]["id"], &rows[0]["reply_to"], &rows[0]["direction"]), (&json!("om_answer"), &json!("om_a"), &json!("out")));
        assert_eq!((&rows[1]["id"], &rows[1]["source_tag"]), (&json!("om_ok"), &json!("watch:oc_watched")));
        assert_eq!(run(&mut seen)["new_count"], 0);
    }

    #[test]
    fn unknown_ids_leave_the_batch_and_other_errors_are_reported() {
        let mut asked = vec![];
        let mut fetch = |args: Vec<String>| {
            asked.push(args[3].clone());
            if args[3].contains("om_x") { Err("Not a valid id, example om_a. Invalid ids: [om_x, om_y] . See docs".into()) } else { Ok(json!({"messages":[{"message_id":"om_a"}]})) }
        };
        assert_eq!(fetch_by_id(vec!["om_x", "om_a", "om_y"], &mut fetch).unwrap().len(), 1);
        assert_eq!(asked, ["om_x,om_a,om_y", "om_a"]);
        assert!(fetch_by_id(vec!["om_x"], &mut |_| Err("Invalid ids: [om_x]".into())).unwrap().is_empty());
        assert_eq!(fetch_by_id(vec!["om_a"], &mut |_| Err("timeout reading om_a".into())).unwrap_err(), "timeout reading om_a");
    }

    #[test]
    fn reply_lookups_stop_at_their_deadline() {
        let now = Instant::now();
        assert!(before(now, 45, |_| panic!("no time left")).is_err());
        for (left, cap, exp) in [(30, 45, 29..=30), (30, 5, 5..=5)] {
            before(now + Wait::from_secs(left), cap, |secs| { assert!(exp.contains(&secs), "{secs}"); Ok(Value::Null) }).unwrap();
        }
    }

    #[test]
    fn self_open_id_is_cached_refreshed_daily_and_tolerates_failure() {
        let root = util::test_root();
        let r = root.path();
        let t0 = Local::now().fixed_offset();
        let calls = RefCell::new(0);
        let ok = |id: &'static str| { let calls = &calls; move |_: &str| { *calls.borrow_mut() += 1; Some(id.to_string()) } };
        let fail = |_: &str| -> Option<String> { *calls.borrow_mut() += 1; None };

        assert_eq!(self_open_id(r, "p1", t0, &fail), None, "no cache + failure = unknown");
        assert_eq!((self_open_id(r, "p1", t0 + Duration::minutes(10), &ok("ou_a")), *calls.borrow()), (None, 1), "failure backs off for an hour");
        assert_eq!(self_open_id(r, "p1", t0 + Duration::hours(2), &ok("ou_a")).as_deref(), Some("ou_a"));
        assert_eq!(self_open_id(r, "p1", t0 + Duration::hours(20), &ok("ou_b")).as_deref(), Some("ou_a"), "cached within a day");
        assert_eq!(*calls.borrow(), 2);
        assert_eq!(self_open_id(r, "p1", t0 + Duration::hours(27), &fail).as_deref(), Some("ou_a"), "stale id kept on failure");
        assert_eq!(self_open_id(r, "p1", t0 + Duration::hours(29), &ok("ou_b")).as_deref(), Some("ou_b"), "daily refresh");
        assert_eq!(self_open_id(r, "p2", t0, &ok("ou_p2")).as_deref(), Some("ou_p2"), "profiles are cached separately");
        let cache = util::read_json(&r.join("state/feishu_self.json"));
        assert_eq!((s(&cache["p1"]["open_id"]), s(&cache["p2"]["open_id"])), ("ou_b".into(), "ou_p2".into()));
        assert!(!s(&cache["p1"]["fetched_at"]).is_empty());
    }

    #[test]
    fn whoami_parse_reads_only_the_open_id() {
        let doc = json!({"profile": "p", "appId": "cli_x", "identity": "user", "tokenStatus": "valid-token-secret", "onBehalfOf": {"userName": "Owner", "openId": "ou_me"}});
        assert_eq!(whoami_open_id(&doc).as_deref(), Some("ou_me"));
        assert_eq!(whoami_open_id(&json!({"data": {"onBehalfOf": {"openId": " ou_w "}}})).as_deref(), Some("ou_w"));
        for bad in [json!({"tokenStatus": "x"}), json!({"onBehalfOf": {"openId": ""}}), json!(null)] { assert_eq!(whoami_open_id(&bad), None); }
    }

    #[test]
    fn incomplete_pagination_or_followup_failure_holds_cursor_while_stale_cursor_recovers() {
        let root = util::test_root();
        let (r, c) = (root.path(), col(json!({"enabled": true, "profile": "synthetic", "collect_flags": false})));
        let res = sync_with(r, &c, &mut json!({}), &Value::Null, &|_, a, _| Ok(json!({"has_more": a.iter().any(|x| x == "--is-at-me"), "messages": []})), None).unwrap();
        let snap = util::read_json(&r.join("inbox/personal/feishu/latest.json"));
        assert_eq!((&res["status"], &res["cursor_ok"], &res["incomplete"], &snap["incomplete"], &snap["cursor_ok"]), (&json!("partial"), &json!(false), &json!(true), &json!(true), &json!(false)));

        let stale = json!((Local::now().fixed_offset() - Duration::hours(72)).to_rfc3339());
        let ok = sync_with(r, &c, &mut json!({}), &stale, &|_, _, _| Ok(json!({"messages": []})), None).unwrap();
        assert_eq!((&ok["status"], &ok["cursor_ok"], &ok["incomplete"]), (&json!("ok"), &json!(true), &json!(false)));
        assert!(ok["warnings"].as_array().unwrap().iter().any(|w| s(w).contains("window capped")));

        util::atomic_write(&r.join("todos/personal.md"), b"- [ ] Follow up `om_grp1`\n").unwrap();
        let seed = || util::write_json(&r.join("inbox/personal/feishu/latest.json"), &json!({"window_messages": [{"id": "om_grp1", "chat_id": "oc_grp1", "chat_name": "Group 1", "chat_type": "group", "create_time": Local::now().fixed_offset().to_rfc3339()}]})).unwrap();
        seed();
        let captured = RefCell::new(Vec::<Vec<String>>::new());
        let ferr = sync_with(r, &c, &mut json!({}), &Value::Null, &|_, a, _| {
            if a.iter().any(|x| x == "+chat-messages-list") { captured.borrow_mut().push(a.to_vec()); Err("chat fetch timeout".into()) } else { Ok(json!({"messages": []})) }
        }, None).unwrap();
        assert_eq!((&ferr["status"], &ferr["cursor_ok"], &ferr["incomplete"], captured.borrow().len()), (&json!("partial"), &json!(false), &json!(true), 1));
        assert!(captured.borrow()[0].contains(&"--page-all".into()) && captured.borrow()[0].contains(&"--page-limit".into()));
        seed();
        let fmore = sync_with(r, &c, &mut json!({}), &Value::Null, &|_, a, _| Ok(json!({"has_more": a.iter().any(|x| x == "+chat-messages-list"), "messages": []})), None).unwrap();
        assert_eq!((&fmore["status"], &fmore["cursor_ok"], &fmore["incomplete"], &fmore["followup_chats_count"]), (&json!("partial"), &json!(false), &json!(true), &json!(0)));
    }

    #[test]
    fn follows_recently_completed_todo_groups_with_open_priority_and_cutoff() {
        let root = util::test_root();
        let r = root.path();
        let (today, old_day) = (Local::now().date_naive().format("%Y-%m-%d").to_string(), (Local::now().date_naive() - Duration::days(15)).format("%Y-%m-%d").to_string());
        let (now_ts, stale_ts) = (Local::now().fixed_offset().to_rfc3339(), (Local::now().fixed_offset() - Duration::days(20)).to_rfc3339());
        util::atomic_write(&r.join("todos/personal.md"), format!(
            "# Personal\n\n## 🔴 待确认\n\n## ✅ 近期已完成\n\
            - [x] **最近完成待观察客户群** `om_recent1`\n  - 闭环（{today}）：已修复（`om_recent1`）\n\
            - [x] **两周前已完成群** `om_old1`\n  - 闭环（{old_day}）：已修复（`om_old1`）\n\
            - [x] **无日期但近期群** `om_undated1`\n- [x] **无日期超期群** `om_undated2`\n\
            - [x] **已拒绝忽略群** `om_rejected1` `status:rejected`\n  - 说明（{today}）\n"
        ).as_bytes()).unwrap();
        let seed = || util::write_json(&r.join("inbox/personal/feishu/latest.json"), &json!({"window_messages": [
            {"id": "om_recent1", "chat_id": "oc_recent", "chat_name": "Recent Closed", "chat_type": "group", "create_time": now_ts},
            {"id": "om_old1", "chat_id": "oc_old", "chat_name": "Old Closed", "chat_type": "group", "create_time": stale_ts},
            {"id": "om_undated1", "chat_id": "oc_undated_recent", "chat_name": "Undated Recent", "chat_type": "group", "create_time": now_ts},
            {"id": "om_undated2", "chat_id": "oc_undated_old", "chat_name": "Undated Old", "chat_type": "group", "create_time": stale_ts},
            {"id": "om_rejected1", "chat_id": "oc_rejected", "chat_name": "Rejected", "chat_type": "group", "create_time": now_ts},
            {"id": "om_open1", "chat_id": "oc_open", "chat_name": "Open Older", "chat_type": "group", "create_time": stale_ts},
        ]})).unwrap();
        let run_cap = |cfg: Value| -> (Value, Vec<String>) {
            seed();
            let chats = RefCell::new(vec![]);
            let res = sync_with(r, &col(cfg), &mut json!({}), &Value::Null, &|_, a, _| {
                if let Some(p) = a.iter().position(|x| x == "--chat-id") { chats.borrow_mut().push(a[p + 1].clone()); }
                Ok(json!({"messages": []}))
            }, None).unwrap();
            (res, chats.into_inner())
        };
        let (res, chats) = run_cap(json!({"enabled": true, "profile": "synthetic", "collect_flags": false}));
        assert_eq!((&res["status"], &res["followup_chats_count"], &res["followup_completed_chats_count"]), (&json!("ok"), &json!(2), &json!(2)));
        assert!(chats.contains(&"oc_recent".into()) && chats.contains(&"oc_undated_recent".into()) && !["oc_old", "oc_undated_old", "oc_rejected"].iter().any(|c| chats.contains(&(*c).into())));
        let (off, _) = run_cap(json!({"enabled": true, "profile": "synthetic", "collect_flags": false, "followup_completed_days": 0}));
        assert_eq!((&off["followup_chats_count"], &off["followup_completed_chats_count"]), (&json!(0), &json!(0)));
        util::atomic_write(&r.join("todos/personal.md"), format!("# Personal\n\n## 🔴 待确认\n- [ ] **未闭环问题** `om_open1`\n\n## ✅ 近期已完成\n- [x] **最近完成待观察客户群** `om_recent1`\n  - 闭环（{today}）：已修复（`om_recent1`）\n").as_bytes()).unwrap();
        let (cap, cap_chats) = run_cap(json!({"enabled": true, "profile": "synthetic", "collect_flags": false, "max_followup_chats": 1}));
        assert_eq!((&cap["followup_chats_count"], &cap["followup_completed_chats_count"], cap_chats), (&json!(1), &json!(0), vec!["oc_open".into()]));
    }
}
