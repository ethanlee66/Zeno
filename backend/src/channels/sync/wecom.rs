//! Enterprise WeChat (WeCom) collector via official `wecom-cli` (@wecom/cli) + AI Bot realtime events.
//!
//! Supports per-domain profile isolation via `WECOM_CLI_CONFIG_DIR`, parallel read-only sync of todos, calendar
//! schedules, meetings, AI Bot sessions, optional approvals, and tail-bounded ingestion of realtime events written
//! by `wecom-stream`.
use super::{CollectorState, cfg_bool, cfg_i64, first_present};
use crate::base::{runtime, util::{self, Result, arr, s}};
use chrono::{Duration, Local};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

type CliResult = std::result::Result<Value, (&'static str, String)>;

#[derive(Clone, Debug, Default)]
pub struct AuthInfo {
    pub installed: bool,
    pub authenticated: bool,
    pub bot_id: String,
    pub status: String,
}

pub fn profile_name(cfg: &Value) -> String {
    let p = s(&cfg["profile"]).trim().to_string();
    if p.is_empty() { "default".into() } else { p }
}

/// Resolves `WECOM_CLI_CONFIG_DIR` for a collector config.
/// `config_dir` wins; otherwise non-default `profile` maps to its own `~/.config/wecom-profiles/<profile>`,
/// while `"default"` / empty lets `wecom-cli` use its default `~/.config/wecom`.
pub fn resolve_config_dir(cfg: &Value) -> Option<PathBuf> {
    let explicit = s(&cfg["config_dir"]).trim().to_string();
    if !explicit.is_empty() {
        return Some(util::expand(&explicit));
    }
    let profile = profile_name(cfg);
    if profile == "default" {
        None
    } else {
        let safe: String = profile.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).collect();
        let slug = if safe.is_empty() { "default".into() } else { safe };
        Some(util::home_dir().join(".config").join("wecom-profiles").join(slug))
    }
}

pub fn cli_extra_env(cfg: &Value) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    if let Some(dir) = resolve_config_dir(cfg) {
        env.insert("WECOM_CLI_CONFIG_DIR".into(), dir.to_string_lossy().into_owned());
    }
    env
}

fn strip_ansi(text: &str) -> String {
    if !text.contains('\x1b') { return text.to_string(); }
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if nc.is_ascii_alphabetic() { break; }
            }
            continue;
        }
        clean.push(c);
    }
    clean
}

/// Runs `wecom-cli` with profile isolation and parses JSON output (supports `{ok, data}`, `{errcode, ...}`, or raw JSON).
pub fn call(root: &Path, cfg: &Value, args: &[String], timeout: u64) -> Result<Value> {
    call_with_kind(root, cfg, args, timeout).map_err(|(_, e)| e)
}

pub fn call_with_kind(root: &Path, cfg: &Value, args: &[String], timeout: u64) -> CliResult {
    let mut cmd = runtime::strings(&["wecom-cli"]);
    cmd.extend_from_slice(args);
    let extra = cli_extra_env(cfg);
    let out = runtime::run_with_env(root, &cmd, timeout as f64, None, None, &extra, &[]);
    if out.code == 127 {
        return Err(("cli_missing", "未检测到 wecom-cli（请先运行 npm install -g @wecom/cli）".into()));
    }
    let stdout = strip_ansi(&out.stdout);
    let stderr = strip_ansi(&out.stderr);
    let combined_lower = format!("{stderr}\n{stdout}").to_lowercase();
    for text in [stdout.trim(), stderr.trim()] {
        if text.is_empty() { continue; }
        let Ok(v) = serde_json::from_str::<Value>(text) else { continue };
        if v["ok"] == true {
            return Ok(if v.get("data").is_some() { v["data"].clone() } else { v });
        }
        if v["ok"] == false {
            let msg = first_str(&[&v["error"]["message"], &v["message"], &v["errmsg"]]);
            let msg = if msg.is_empty() { format!("wecom-cli failed (rc={})", out.code) } else { msg };
            return Err((classify_err(&msg, v.get("errcode").and_then(Value::as_i64)), msg));
        }
        if let Some(code) = v.get("errcode").and_then(Value::as_i64) {
            if code == 0 { return Ok(v); }
            let errmsg = first_str(&[&v["errmsg"], &v["message"]]);
            let msg = if errmsg.is_empty() { format!("wecom-cli errcode={code}") } else { format!("{errmsg} (errcode={code})") };
            return Err((classify_err(&msg, Some(code)), msg));
        }
        if out.code == 0 {
            return Ok(v);
        }
    }
    if out.code == 0 {
        return Ok(json!({"raw": stdout.trim()}));
    }
    let msg = match (stderr.trim(), stdout.trim()) {
        ("", "") => format!("wecom-cli rc={}", out.code),
        ("", o) => util::clip(o, 220),
        (e, _) => util::clip(e, 220),
    };
    Err((classify_err(&combined_lower, None), msg))
}

fn classify_err(text: &str, errcode: Option<i64>) -> &'static str {
    let low = text.to_lowercase();
    if errcode.is_some_and(|c| matches!(c, 40001 | 40014 | 41001 | 42001 | 48002))
        || ["unauthorized", "not authorized", "unauthenticated", "auth init", "invalid credential", "token expired", "未授权", "请先授权", "未登录"]
            .iter().any(|k| low.contains(k))
    {
        "auth"
    } else if ["timed out", "timeout", "econnrefused", "enotfound", "network", "dns", "connection reset", "socket"]
        .iter().any(|k| low.contains(k))
    {
        "network"
    } else {
        "other"
    }
}

fn is_unsupported_subcommand(err: &str) -> bool {
    let low = err.to_lowercase();
    ["unknown command", "unknown service", "not found", "unrecognized", "invalid command", "不支持", "未知命令"]
        .iter().any(|k| low.contains(k))
}

/// Checks `wecom-cli auth show` in a single subprocess (extracting both auth status and bot_id, and detecting
/// `rc == 127` for missing CLI). Falls back to `auth show --status` only when the text output is ambiguous.
pub fn auth_status(root: &Path, cfg: &Value) -> AuthInfo {
    let extra = cli_extra_env(cfg);
    let show = runtime::run_with_env(root, &runtime::strings(&["wecom-cli", "auth", "show"]), 6.0, None, None, &extra, &[]);
    if show.code == 127 {
        return AuthInfo { installed: false, authenticated: false, bot_id: String::new(), status: "cli_missing".into() };
    }
    let show_stdout = strip_ansi(&show.stdout);
    let show_stderr = strip_ansi(&show.stderr);
    let mut bot_id = String::new();
    let mut decided: Option<bool> = None;
    if let Ok(doc) = serde_json::from_str::<Value>(show_stdout.trim()) {
        bot_id = first_str(&[&doc["bot_id"], &doc["botId"], &doc["data"]["bot_id"], &doc["data"]["botId"]]);
        let st_v = first_str(&[&doc["status"], &doc["data"]["status"]]).to_lowercase();
        if st_v == "authorized" || doc["authorized"] == true {
            decided = Some(true);
        } else if !st_v.is_empty() || doc["authorized"] == false {
            decided = Some(false);
        }
    } else {
        let combined = format!("{show_stdout}\n{show_stderr}");
        for line in combined.lines() {
            let trimmed = line.trim();
            let low = trimmed.to_lowercase();
            if low.contains("unauthorized") || low.contains("not authorized") || trimmed.contains("未授权") {
                decided = Some(false);
            } else if low.contains("authorized") || trimmed.contains("已授权") {
                decided = Some(true);
            }
            if bot_id.is_empty() && (low.starts_with("bot id") || low.starts_with("bot_id") || low.starts_with("botid")) {
                if let Some((_, val)) = trimmed.split_once(':').or_else(|| trimmed.split_once('=')) {
                    let v = val.trim().trim_matches('"');
                    if !v.is_empty() && v != "-" && v.to_lowercase() != "none" { bot_id = v.into(); }
                }
            }
        }
    }
    let (authenticated, status) = match decided {
        Some(true) => (true, "authorized".into()),
        Some(false) => (false, "unauthorized".into()),
        None => {
            let st = runtime::run_with_env(root, &runtime::strings(&["wecom-cli", "auth", "show", "--status"]), 6.0, None, None, &extra, &[]);
            let st_out = strip_ansi(&st.stdout);
            let word = st_out.trim().lines().last().unwrap_or("").trim().to_lowercase();
            let ok = st.code == 0 && word == "authorized";
            (ok, if ok { "authorized".into() } else if !word.is_empty() { word } else { "unauthorized".into() })
        }
    };
    AuthInfo { installed: true, authenticated, bot_id, status }
}

/// Discovers configured `wecom-cli` profiles (`default` under `~/.config/wecom` + named profiles under
/// `~/.config/wecom-profiles/*`). Probes multiple profiles concurrently so Settings opens quickly.
pub fn discover_profiles(root: &Path, installed: bool) -> Vec<Value> {
    let mut names = Vec::<String>::new();
    let default_dir = util::home_dir().join(".config").join("wecom");
    if default_dir.join("credentials.enc").exists() || default_dir.join("bot.enc").exists() {
        names.push("default".into());
    }
    let profiles_dir = util::home_dir().join(".config").join("wecom-profiles");
    if let Ok(entries) = fs::read_dir(&profiles_dir) {
        let mut extra: Vec<String> = entries.flatten().filter_map(|e| {
            let p = e.path();
            if p.is_dir() && (p.join("credentials.enc").exists() || p.join("bot.enc").exists()) {
                e.file_name().to_str().map(str::to_string)
            } else { None }
        }).collect();
        extra.sort();
        for name in extra {
            if !names.contains(&name) { names.push(name); }
        }
    }
    if names.is_empty() {
        if !installed { return vec![]; }
        let info = auth_status(root, &json!({"profile": "default"}));
        return if info.authenticated || !info.bot_id.is_empty() {
            vec![json!({"name": "default", "authenticated": info.authenticated, "bot_id": info.bot_id, "status": info.status})]
        } else {
            vec![]
        };
    }
    if !installed {
        return names.into_iter().map(|name| json!({"name": name, "authenticated": false, "bot_id": "", "status": ""})).collect();
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = names.into_iter().map(|name| {
            scope.spawn(move || {
                let info = auth_status(root, &json!({"profile": name}));
                json!({"name": name, "authenticated": info.authenticated, "bot_id": info.bot_id, "status": info.status})
            })
        }).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

fn first_str(vals: &[&Value]) -> String {
    vals.iter().map(|v| s(v).trim().to_string()).find(|v| !v.is_empty()).unwrap_or_default()
}

fn extract_list(doc: &Value, keys: &[&str]) -> Vec<Value> {
    if let Some(a) = doc.as_array() { return a.clone(); }
    for k in keys {
        if let Some(a) = doc.get(*k).and_then(Value::as_array) { return a.clone(); }
        if let Some(a) = doc["data"].get(*k).and_then(Value::as_array) { return a.clone(); }
    }
    vec![]
}

fn normalize_todos(doc: &Value, cap: usize) -> Vec<Value> {
    extract_list(doc, &["todos", "todo_list", "items", "list"]).into_iter().take(cap).filter_map(|t| {
        let id = first_str(&[&t["todo_id"], &t["id"], &t["task_id"]]);
        let title = first_str(&[&t["title"], &t["content"], &t["summary"], &t["subject"]]);
        if id.is_empty() && title.is_empty() { return None; }
        let status_num = t.get("status").and_then(Value::as_i64);
        let is_done = t["is_done"] == true || t["completed"] == true || status_num == Some(1)
            || matches!(s(&t["status"]).to_lowercase().as_str(), "done" | "completed" | "finished");
        Some(json!({
            "id": id,
            "title": util::clip(&title, 300),
            "due_time": first_present(&[&t["due_time"], &t["deadline"], &t["end_time"]]),
            "created_time": first_present(&[&t["create_time"], &t["created_time"], &t["created_at"]]),
            "is_done": is_done,
            "creator": first_str(&[&t["creator"], &t["creator_userid"], &t["from"]]),
            "url": first_str(&[&t["url"], &t["jump_url"]]),
        }))
    }).collect()
}

fn normalize_schedules(doc: &Value, cap: usize) -> Vec<Value> {
    extract_list(doc, &["schedule_list", "schedules", "items", "list"]).into_iter().take(cap).filter_map(|sc| {
        let id = first_str(&[&sc["schedule_id"], &sc["id"]]);
        let title = first_str(&[&sc["summary"], &sc["title"], &sc["subject"]]);
        if id.is_empty() && title.is_empty() { return None; }
        let attendees = sc["attendees"].as_array().map(Vec::len).unwrap_or(0);
        Some(json!({
            "id": id,
            "title": util::clip(&title, 300),
            "start_time": first_present(&[&sc["start_time"], &sc["begin_time"]]),
            "end_time": first_present(&[&sc["end_time"]]),
            "location": first_str(&[&sc["location"], &sc["place"]]),
            "organizer": first_str(&[&sc["organizer"], &sc["creator"]]),
            "attendees_count": attendees,
            "description": util::clip(&first_str(&[&sc["description"], &sc["remark"]]), 300),
        }))
    }).collect()
}

fn normalize_meetings(doc: &Value, cap: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let buckets = [
        ("created", extract_list(doc, &["created_meetings"])),
        ("attended", extract_list(doc, &["attended_meetings"])),
        ("member", extract_list(doc, &["meetings", "meeting_list", "items", "list"])),
    ];
    for (role, items) in buckets {
        for m in items {
            if out.len() >= cap { break; }
            let id = first_str(&[&m["meeting_id"], &m["meetingid"], &m["id"]]);
            let title = first_str(&[&m["title"], &m["subject"], &m["meeting_title"]]);
            if id.is_empty() && title.is_empty() { continue; }
            if !id.is_empty() && !seen.insert(id.clone()) { continue; }
            out.push(json!({
                "id": id,
                "title": util::clip(&title, 300),
                "start_time": first_present(&[&m["start_time"], &m["meeting_start"], &m["begin_time"]]),
                "end_time": first_present(&[&m["end_time"], &m["meeting_end"]]),
                "role": role,
                "meeting_code": first_str(&[&m["meeting_code"], &m["code"]]),
                "join_url": first_str(&[&m["meeting_link"], &m["join_url"], &m["url"]]),
                "status": first_str(&[&m["status"]]),
            }));
        }
    }
    out
}

fn normalize_sessions(doc: &Value, cap: usize) -> Vec<Value> {
    extract_list(doc, &["sessions", "session_list", "chats", "items", "list"]).into_iter().take(cap).filter_map(|c| {
        let id = first_str(&[&c["chat_id"], &c["chatid"], &c["session_id"], &c["id"]]);
        let name = first_str(&[&c["name"], &c["chat_name"], &c["title"], &c["peer_name"]]);
        if id.is_empty() && name.is_empty() { return None; }
        Some(json!({
            "id": id,
            "name": util::clip(if name.is_empty() { &id } else { &name }, 200),
            "chat_type": first_str(&[&c["chat_type"], &c["chattype"], &c["type"]]),
            "last_message_time": first_present(&[&c["last_message_time"], &c["updated_at"], &c["update_time"]]),
            "unread_count": c.get("unread_count").and_then(Value::as_u64).unwrap_or(0),
        }))
    }).collect()
}

fn normalize_approvals(doc: &Value, cap: usize) -> Vec<Value> {
    extract_list(doc, &["sp_no_list", "approvals", "records", "items", "list"]).into_iter().take(cap).filter_map(|a| {
        if let Some(sp_no) = a.as_str() {
            let id = sp_no.trim();
            return (!id.is_empty()).then(|| json!({"id": id, "title": format!("审批 {id}"), "status": "unknown", "is_done": false}));
        }
        let id = first_str(&[&a["sp_no"], &a["approval_id"], &a["id"]]);
        let title = first_str(&[&a["sp_name"], &a["title"], &a["template_name"], &a["summary"]]);
        if id.is_empty() && title.is_empty() { return None; }
        let sp_status = a.get("sp_status").and_then(Value::as_i64);
        let st_str = first_str(&[&a["status"], &a["sp_status"]]).to_lowercase();
        let is_done = matches!(sp_status, Some(2 | 3 | 4 | 6 | 7))
            || matches!(st_str.as_str(), "approved" | "rejected" | "cancelled" | "revoked" | "done" | "passed");
        Some(json!({
            "id": id,
            "title": util::clip(if title.is_empty() { &id } else { &title }, 300),
            "status": if !st_str.is_empty() { st_str } else { sp_status.map(|n| n.to_string()).unwrap_or_else(|| "pending".into()) },
            "is_done": is_done,
            "applicant": first_str(&[&a["applyer"]["userid"], &a["applicant"], &a["creator"]]),
            "apply_time": first_present(&[&a["apply_time"], &a["created_time"], &a["create_time"]]),
        }))
    }).collect()
}

/// Reads the most recent realtime events written by `wecom-stream` (`events-YYYY-MM-DD.jsonl`) for today and
/// yesterday using `util::tail` (bounded to the trailing 256 KiB per file; O(limit) JSON parses).
pub fn recent_live_events(out: &Path, limit: usize) -> Vec<Value> {
    let now = Local::now();
    let mut rows = Vec::with_capacity(limit);
    for offset in [0, 1] {
        let day = (now - Duration::days(offset)).format("%Y-%m-%d").to_string();
        let file = out.join(format!("events-{day}.jsonl"));
        let need = limit.saturating_sub(rows.len());
        if need == 0 { break; }
        for line in util::tail(&file, need).into_iter().rev() {
            if let Ok(v) = serde_json::from_str::<Value>(&line) && v.is_object() {
                rows.push(v);
                if rows.len() >= limit { return rows; }
            }
        }
    }
    rows
}

struct PartSpec {
    key: &'static str,
    args: Vec<String>,
    fallbacks: Vec<Vec<String>>,
    allow_unsupported: bool,
    parse: fn(&Value, usize) -> Vec<Value>,
}

fn run_part(spec: &PartSpec, timeout: u64, runner: &(impl Fn(&[String], u64) -> CliResult + Sync)) -> CliResult {
    let first = runner(&spec.args, timeout);
    // Only a plain failure may come from arguments this CLI version does not know; the first error is the one reported.
    match &first {
        Err((kind, err)) if *kind == "other" && !is_unsupported_subcommand(err) => spec.fallbacks.iter().find_map(|alt| runner(alt, timeout).ok()).map_or(first, Ok),
        _ => first,
    }
}

pub fn sync(root: &Path, cfg: &Value, out: &Path) -> Result<Value> {
    sync_with(root, cfg, out, &|args, timeout| call_with_kind(root, cfg, args, timeout))
}

pub fn sync_with(
    _root: &Path,
    cfg: &Value,
    out: &Path,
    runner: &(impl Fn(&[String], u64) -> CliResult + Sync),
) -> Result<Value> {
    if cfg["enabled"] != true {
        return Ok(json!({"status": "disabled"}));
    }
    let mut cs = CollectorState::load(out.join("wecom_api.json"));
    let cap = cfg_i64(cfg, "max_items_per_sync", 50).clamp(1, 200) as usize;
    let timeout = cfg_i64(cfg, "timeout_seconds", 30).clamp(5, 120) as u64;
    let lookback_days = cfg_i64(cfg, "schedule_lookback_days", 1).clamp(0, 30);
    let lookahead_days = cfg_i64(cfg, "schedule_lookahead_days", 14).clamp(1, 60);
    let now = Local::now();
    let begin_time = (now - Duration::days(lookback_days)).format("%Y-%m-%d 00:00:00").to_string();
    let end_time = (now + Duration::days(lookahead_days)).format("%Y-%m-%d 23:59:59").to_string();
    let range_json = json!({"begin_time": begin_time, "end_time": end_time}).to_string();

    let mut specs = Vec::<PartSpec>::new();
    if cfg_bool(cfg, "collect_todos", true) {
        // Omit `status_filter` by default: `@wecom/cli` defaults to open (`proceed`) todos and avoids
        // type mismatches across CLI versions (`status: 0` vs `status_filter: ["proceed"]`).
        specs.push(PartSpec {
            key: "todos",
            args: runtime::strings(&["todo", "list"]),
            fallbacks: vec![
                runtime::strings(&["todo", "list", "--json", r#"{"status_filter":["proceed"]}"#]),
                runtime::strings(&["todo", "list", "--json", r#"{"status":0}"#]),
            ],
            allow_unsupported: false,
            parse: normalize_todos,
        });
    }
    if cfg_bool(cfg, "collect_schedules", true) {
        specs.push(PartSpec { key: "schedules", args: vec!["calendar".into(), "schedules".into(), "list".into(), "--json".into(), range_json.clone()], fallbacks: vec![], allow_unsupported: false, parse: normalize_schedules });
    }
    if cfg_bool(cfg, "collect_meetings", true) {
        specs.push(PartSpec { key: "meetings", args: vec!["meeting".into(), "list".into(), "--json".into(), range_json.clone()], fallbacks: vec![], allow_unsupported: false, parse: normalize_meetings });
    }
    if cfg_bool(cfg, "collect_sessions", true) {
        specs.push(PartSpec { key: "sessions", args: runtime::strings(&["message", "aibot", "sessions", "list"]), fallbacks: vec![], allow_unsupported: true, parse: normalize_sessions });
    }
    if cfg_bool(cfg, "collect_approvals", false) {
        specs.push(PartSpec { key: "approvals", args: vec!["approval".into(), "list".into(), "--json".into(), range_json], fallbacks: vec![], allow_unsupported: true, parse: normalize_approvals });
    }

    // Run independent CLI subcommands concurrently so Node.js startup & network latency overlap instead of stacking.
    let outcomes: Vec<(&PartSpec, CliResult)> = std::thread::scope(|scope| {
        let handles: Vec<_> = specs.iter().map(|sp| scope.spawn(move || (sp, run_part(sp, timeout, runner)))).collect();
        handles.into_iter().map(|h| h.join().expect("wecom part worker panicked")).collect()
    });

    let mut collected: BTreeMap<&'static str, Vec<Value>> = BTreeMap::new();
    let mut warnings: Vec<String> = vec![];
    let mut hard_kind: Option<&'static str> = None;
    let mut succeeded_cli = 0usize;
    let attempted_cli = outcomes.len();

    for (sp, res) in outcomes {
        match res {
            Ok(data) => {
                succeeded_cli += 1;
                collected.insert(sp.key, (sp.parse)(&data, cap));
            }
            Err((kind, err)) => {
                if sp.allow_unsupported && is_unsupported_subcommand(&err) {
                    warnings.push(format!("{}: 当前 wecom-cli 版本暂不支持该子命令，已跳过", sp.key));
                    collected.insert(sp.key, vec![]);
                    continue;
                }
                if hard_kind.is_none() && matches!(kind, "cli_missing" | "auth" | "network") {
                    hard_kind = Some(kind);
                }
                cs.fail(sp.key, &err, true);
                collected.insert(sp.key, arr(&cs.previous[sp.key]));
            }
        }
    }

    let todos = collected.remove("todos").unwrap_or_default();
    let schedules = collected.remove("schedules").unwrap_or_default();
    let meetings = collected.remove("meetings").unwrap_or_default();
    let sessions = collected.remove("sessions").unwrap_or_default();
    let approvals = collected.remove("approvals").unwrap_or_default();
    let events = recent_live_events(out, 50);
    let stream_enabled = cfg_bool(cfg, "stream_enabled", false);

    // If every attempted CLI call failed with a structured auth / network / cli_missing error, report a hard error
    // with deduplicated error messages so health alerts surface cleanly on the first run.
    // Exception: when AI Bot WebSocket streaming is enabled without `wecom-cli` installed, degrade to `stream_only`
    // so stream-only users still ingest realtime events without perpetual `cli_missing` health alerts.
    if attempted_cli > 0 && succeeded_cli == 0 {
        if stream_enabled && hard_kind == Some("cli_missing") {
            let mut stream_warnings = warnings;
            stream_warnings.push("未检测到 wecom-cli，当前仅同步智能机器人实时事件流".into());
            let mut saved = super::obj(&cs.previous);
            let now = util::iso_now();
            super::merge_obj(&mut saved, json!({
                "synced_at": now,
                "last_ok_at": now,
                "api_status": "stream_only",
                "stale": false,
                "errors": [],
                "warnings": stream_warnings,
                "profile": profile_name(cfg),
                "stream_enabled": true,
                "events": events,
                "events_count": events.len(),
            }));
            util::write_json(&cs.path, &saved)?;
            return Ok(json!({
                "status": "ok",
                "api_status": "stream_only",
                "stream_enabled": true,
                "events_count": events.len(),
                "warnings": stream_warnings,
            }));
        }
        if let Some(kind) = hard_kind {
            let api_status = match kind {
                "auth" => "auth_failed",
                "cli_missing" => "cli_missing",
                _ => "error",
            };
            let mut deduped = Vec::<String>::new();
            for e in &cs.errors {
                let core = e.split_once(": ").map_or(e.as_str(), |(_, rest)| rest);
                if !deduped.iter().any(|d| d.ends_with(core)) { deduped.push(e.clone()); }
            }
            let mut ret = json!({
                "status": "error",
                "api_status": api_status,
                "errors": deduped,
                "events_count": events.len(),
            });
            if matches!(kind, "auth" | "network") {
                ret["error_kind"] = json!(kind);
            }
            let mut saved = super::obj(&cs.previous);
            super::merge_obj(&mut saved, json!({
                "synced_at": util::iso_now(),
                "api_status": api_status,
                "errors": deduped,
                "warnings": warnings,
                "stream_enabled": stream_enabled,
                "events": events,
                "events_count": events.len(),
            }));
            util::write_json(&cs.path, &saved)?;
            return Ok(ret);
        }
    }

    let (tc, sc, mc, ssc, ac, ec) = (todos.len(), schedules.len(), meetings.len(), sessions.len(), approvals.len(), events.len());
    cs.finalize(
        json!({
            "profile": profile_name(cfg),
            "stream_enabled": stream_enabled,
            "todos_count": tc, "schedules_count": sc, "meetings_count": mc,
            "sessions_count": ssc, "approvals_count": ac, "events_count": ec,
            "todos": todos, "schedules": schedules, "meetings": meetings,
            "sessions": sessions, "approvals": approvals, "events": events,
            "warnings": warnings,
        }),
        json!({
            "stream_enabled": stream_enabled,
            "todos_count": tc, "schedules_count": sc, "meetings_count": mc,
            "sessions_count": ssc, "approvals_count": ac, "events_count": ec,
            "warnings": warnings,
        }),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_config_dir_isolates_named_profiles() {
        assert!(resolve_config_dir(&json!({})).is_none());
        assert!(resolve_config_dir(&json!({"profile": "default"})).is_none());
        let p = resolve_config_dir(&json!({"profile": "work"})).unwrap();
        assert!(p.ends_with(".config/wecom-profiles/work"), "{p:?}");
        let explicit = resolve_config_dir(&json!({"profile": "work", "config_dir": "/tmp/custom-wecom"})).unwrap();
        assert_eq!(explicit, PathBuf::from("/tmp/custom-wecom"));
    }

    #[test]
    fn sync_collects_oa_items_events_and_degrades_unsupported_approvals() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("wecom");
        let today = Local::now().format("%Y-%m-%d").to_string();
        util::append_jsonl(&out.join(format!("events-{today}.jsonl")), &[json!({
            "id": "wecom:m1", "chat_id": "wr_1", "chat_type": "group", "source_tag": "at_me",
            "at_me": true, "sender": "alice", "content": "@Bot 检查线上告警"
        })]).unwrap();

        let cfg = json!({"enabled": true, "profile": "work", "collect_approvals": true, "stream_enabled": true});
        let res = sync_with(tmp.path(), &cfg, &out, &|args, _| {
            let cmd = args.first().map(String::as_str).unwrap_or("");
            match cmd {
                "todo" => Ok(json!({"todos": [{"todo_id": "td_1", "title": "提交周报", "status": 0}]})),
                "calendar" => Ok(json!({"schedules": [{"schedule_id": "sc_1", "summary": "架构评审", "start_time": "2026-12-17 10:00:00", "end_time": "2026-12-17 11:00:00"}]})),
                "meeting" => Ok(json!({
                    "created_meetings": [{"meeting_id": "mt_1", "title": "周会", "meeting_code": "123456"}],
                    "attended_meetings": [{"meeting_id": "mt_2", "title": "项目同步"}]
                })),
                "message" => Ok(json!({"sessions": [{"chat_id": "wr_1", "name": "研发群", "chat_type": "group"}]})),
                "approval" => Err(("other", "unknown command: approval".into())),
                _ => Ok(json!({})),
            }
        }).unwrap();

        assert_eq!((&res["status"], &res["todos_count"], &res["schedules_count"], &res["meetings_count"], &res["sessions_count"], &res["events_count"]),
            (&json!("ok"), &json!(1), &json!(1), &json!(2), &json!(1), &json!(1)));
        assert_eq!(res["warnings"].as_array().unwrap().len(), 1);
        let saved = util::read_json(&out.join("wecom_api.json"));
        assert_eq!(saved["todos"][0]["id"], "td_1");
        assert_eq!(saved["meetings"][0]["role"], "created");
        assert_eq!(saved["meetings"][1]["role"], "attended");
        assert_eq!(saved["events"][0]["id"], "wecom:m1");
    }

    #[test]
    fn sync_reports_deduped_structured_auth_error_when_cli_unauthorized() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("wecom");
        let cfg = json!({"enabled": true, "collect_todos": true, "collect_schedules": true, "collect_meetings": false, "collect_sessions": false});
        let res = sync_with(tmp.path(), &cfg, &out, &|_, _| Err(("auth", "not authorized, run wecom-cli auth init".into()))).unwrap();
        assert_eq!((&res["status"], &res["api_status"], &res["error_kind"]), (&json!("error"), &json!("auth_failed"), &json!("auth")));
        assert_eq!(res["errors"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn sync_todos_omits_status_filter_first_and_falls_back_on_param_error() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("wecom");
        let cfg = json!({"enabled": true, "collect_todos": true, "collect_schedules": false, "collect_meetings": false, "collect_sessions": false});
        let seen = std::sync::Mutex::new(Vec::<Vec<String>>::new());
        let res = sync_with(tmp.path(), &cfg, &out, &|args, _| {
            seen.lock().unwrap().push(args.to_vec());
            if args.len() == 2 {
                Err(("other", "missing required --json".into()))
            } else if args.last().is_some_and(|a| a.contains("status_filter")) {
                Ok(json!({"todos": [{"todo_id": "td_new", "title": "跟进发布", "status": "proceed"}]}))
            } else {
                Err(("other", "unexpected fallback".into()))
            }
        }).unwrap();
        assert_eq!((&res["status"], &res["todos_count"]), (&json!("ok"), &json!(1)));
        let calls = seen.into_inner().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], vec!["todo", "list"]);
        assert!(calls[1].last().unwrap().contains(r#""status_filter":["proceed"]"#));
    }

    #[test]
    fn stream_only_wecom_without_cli_degrades_gracefully_instead_of_hard_error() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("wecom");
        let today = Local::now().format("%Y-%m-%d").to_string();
        util::append_jsonl(&out.join(format!("events-{today}.jsonl")), &[json!({
            "id": "wecom:m_stream", "chat_id": "wr_2", "chat_type": "group", "source_tag": "at_me",
            "at_me": true, "sender": "bob", "content": "@Bot 检查发版"
        })]).unwrap();
        let cfg = json!({"enabled": true, "stream_enabled": true, "bot_id": "bot_1"});
        let res = sync_with(tmp.path(), &cfg, &out, &|_, _| Err(("cli_missing", "未检测到 wecom-cli".into()))).unwrap();
        assert_eq!((&res["status"], &res["api_status"], &res["events_count"]), (&json!("ok"), &json!("stream_only"), &json!(1)));
        let saved = util::read_json(&out.join("wecom_api.json"));
        assert_eq!((&saved["api_status"], &saved["events_count"]), (&json!("stream_only"), &json!(1)));

        // Also ensure Windows backslash tilde paths expand cleanly via `util::expand`.
        let win_cfg = resolve_config_dir(&json!({"config_dir": r"~\.config\wecom-custom"})).unwrap();
        assert!(win_cfg.starts_with(util::home_dir()), "{win_cfg:?}");
        assert_eq!(strip_ansi("\x1b[32mauthorized\x1b[0m"), "authorized");
        assert_eq!(strip_ansi("\x1b[36m{\"ok\":true}\x1b[0m"), "{\"ok\":true}");
    }
}
