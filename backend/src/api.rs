//! Native business endpoints shared by HTTP, MCP and command-line clients.
use crate::{
    config_api, context,
    signals::Signals,
    sources,
    store::{Operation, Request, Store},
    timestamps,
    todos::Todos,
    util::{self, Lock, Result, s},
};
use chrono::{DateTime, Duration, FixedOffset, Local};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::{Arc, Mutex}};

pub type Http = (u16, Value);

/// Case-insensitive enum argument: empty means `default`, anything else must be listed.
pub fn choice(raw: &str, key: &str, allowed: &[&'static str], default: &'static str) -> Result<&'static str> {
    let raw = raw.trim();
    if raw.is_empty() { return Ok(default); }
    allowed.iter().find(|a| a.eq_ignore_ascii_case(raw)).copied()
        .ok_or_else(|| format!("{key} 无效：{raw}（可选 {}）", allowed.join(" / ")))
}
/// Generic machine code for an HTTP error status, used when the caller gives no specific `code`.
pub fn status_code(status: u16) -> &'static str {
    match status {
        400 => "bad_request", 401 => "unauthorized", 403 => "forbidden", 404 => "not_found", 405 => "method_not_allowed",
        408 => "timeout", 409 => "state_conflict", 413 => "payload_too_large", 415 => "unsupported_media_type",
        429 => "rate_limited", 501 => "not_implemented", 502 => "upstream_failed", 503 => "unavailable",
        500..=599 => "internal_error", _ => "error",
    }
}
/// `{"ok": false, "code": <generic by status>, "error": message}`; prefer [`error_code`] / [`error_tr`] for new code.
pub fn error(status: u16, message: impl Into<String>) -> Http { code_err(status, status_code(status), message.into()) }
pub fn error_code(status: u16, code: &str, msg: impl Into<Value>) -> Http { code_err(status, code, msg) }
/// Localized error: `code` is the stable machine code and also the catalog key (`err.<code>`).
pub fn error_tr(root: &std::path::Path, status: u16, code: &str, args: &[(&str, &str)]) -> Http {
    code_err(status, code, crate::i18n::t(root, &format!("err.{code}"), args))
}
fn code_err(status: u16, code: &str, msg: impl Into<Value>) -> Http { (status, json!({"ok": false, "code": code, "error": msg.into()})) }
fn ok_or_400(res: Result<Value>) -> Result<Http> { Ok(res.map_or_else(|e| error(400, e), |v| (200, v))) }
fn ok_status(v: Value) -> Result<Http> { Ok((if v["ok"] == true { 200 } else { 400 }, v)) }
fn opt_str(v: &Value, key: &str) -> Option<String> { let t = s(&v[key]); (!t.trim().is_empty()).then_some(t) }
fn time(row: &Value) -> Option<i64> { timestamps::parse(&row["_dt"]).map(|d| d.micros) }

struct Query<'a>(&'a [(String, String)]);
impl<'a> Query<'a> {
    fn get(&self, key: &str) -> &'a str {
        self.0.iter().find(|(k, v)| k == key && !v.is_empty()).map(|(_, v)| v.as_str()).unwrap_or("")
    }
    fn opt(&self, key: &str) -> Option<&'a str> { let v = self.get(key); (!v.is_empty()).then_some(v) }
    fn flag(&self, key: &str) -> bool { ["1", "true", "yes"].contains(&self.get(key)) }
    fn int(&self, key: &str, default: i64) -> std::result::Result<i64, Http> {
        let raw = self.get(key).trim();
        if raw.is_empty() { return Ok(default); }
        raw.parse::<i64>().map_err(|_| error(400, format!("query param '{key}' must be an integer")))
    }
}

#[derive(Clone)]
pub struct Api {
    pub root: PathBuf,
    pub todos: Todos,
    pub store: Arc<Mutex<Store>>,
    pub mcp_binding: crate::mcp::binding::McpBinding,
    pub mcp_actor: crate::mcp::McpActor,
}

pub fn chat_key(row: &Value) -> String {
    let channel = s(&row["_channel"]);
    let chat = s(&row[if channel == "feishu" { "chat_id" } else { "chat_username" }]);
    format!("{channel}:{}", if chat.is_empty() { s(&row["chat_name"]) } else { chat })
}

impl Api {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            todos: Todos::new(&root), store: Arc::new(Mutex::new(Store::new(&root))),
            mcp_binding: Default::default(), mcp_actor: Default::default(), root,
        }
    }
    pub fn invalid_domain(&self) -> Result<Http> {
        Ok(error_tr(&self.root, 400, "invalid_domain", &[("choices", &sources::choices(&self.todos.registry()?))]))
    }
    fn invalid_domain_nocode(&self) -> Result<Value> {
        let (_, mut e) = self.invalid_domain()?;
        e.as_object_mut().unwrap().remove("code");
        Ok(e)
    }
    pub fn query(&mut self, days: usize, operation: Operation, now: DateTime<FixedOffset>) -> Result<Value> {
        let res = self.store.lock().unwrap_or_else(|e| e.into_inner())
            .handle(Request { day: now.format("%Y-%m-%d").to_string(), days, operation });
        if !["ok", "not_found", "domain_mismatch"].contains(&s(&res["status"]).as_str()) {
            return Err(format!("message engine: {}", s(&res["status"])));
        }
        Ok(res)
    }
    pub fn list_todos(&self, domain: &str) -> Result<Vec<Value>> {
        let version = self.todos.version(domain)?;
        Ok(self.todos.list(domain, true)?.iter().map(|item| { let mut v = json!(item); v["version"] = json!(version); v }).collect())
    }
    fn todo_result(&self, domain: &str, mut result: Value) -> Result<Http> {
        if result["ok"] == true { return Ok((200, result)); }
        let status = match s(&result["code"]).as_str() {
            "conflict" => { result["version"] = json!(self.todos.version(domain)?); result["todos"] = json!(self.list_todos(domain)?); 409 }
            "not_found" => 404,
            _ => 400,
        };
        Ok((status, result))
    }
    fn expire_done_proposals(&self, domain: &str, id: &str, todo: &Value) {
        if todo["done"] == true {
            let _ = crate::proposals::expire_pending_auto_proposals_for_todo(&self.root, domain, id, "关联待办已完成，自动起草卡片已自动关闭");
        }
    }
    pub fn from_message(&self, payload: &Value) -> Result<Value> {
        let Some(domain) = self.todos.lookup(&s(&payload["domain"]))? else { return self.invalid_domain_nocode(); };
        let label = match s(&payload["source"]).trim().to_lowercase().as_str() {
            "feishu" => "飞书",
            "wecom" => "企业微信",
            _ => "微信",
        };
        let chat_s = s(&payload["chat_name"]);
        let chat = if chat_s.trim().is_empty() { "未知会话" } else { chat_s.trim() };
        let mid = s(&payload["message_id"]).trim().to_string();
        let priority = match choice(&s(&payload["priority"]), "priority", &["P0", "P1", "P2"], "P1") {
            Ok(p) => p, Err(e) => return Ok(json!({"ok": false, "error": e})),
        };
        let (title_s, content_s) = (s(&payload["title"]), s(&payload["content"]));
        let raw_text = if title_s.trim().is_empty() { content_s.trim() } else { title_s.trim() };
        if raw_text.is_empty() { return Ok(error_tr(&self.root, 400, "empty_message", &[]).1); }
        let mut text = util::clean(raw_text);
        if text.chars().count() > 120 { text = format!("{}…", text.chars().take(118).collect::<String>()); }
        let mut meta = vec![format!("{label} `{chat}`")];
        if let Some(snd) = opt_str(payload, "sender") { meta.push(snd.trim().into()); }
        if let Some(st) = opt_str(payload, "timestamp") { meta.push(st.trim().chars().take(16).collect::<String>().replace('T', " ")); }
        if !mid.is_empty() { meta.push(format!("`{mid}`")); }
        let res = self.todos.add(&domain, "triage", priority, &format!("**{chat}**：{text}"),
            &json!({"children": [format!("{}{}", crate::i18n::child_prefix(crate::runtime::locale(&self.root), crate::i18n::SOURCE_PREFIXES), meta.join(" · "))], "dedupe_id": mid}))?;
        if res["ok"] != true { return Ok(res); }
        let mut out = json!({"ok": true, "already_exists": res["already_exists"], "domain": domain, "message_id": mid, "version": res["version"]});
        if let Some(line) = res.get("line") { out["line"] = line.clone(); }
        if res["todo"].is_object() { out["id"] = res["todo"]["id"].clone(); }
        Ok(out)
    }
    pub fn feedback_records(&self, domain: &str) -> Result<HashMap<String, Value>> {
        Ok(util::jsonl(&self.root.join("state/filter_feedback.jsonl")).into_iter().filter_map(|row| {
            let id = s(&row["id"]);
            (!id.is_empty() && row["domain"] == domain && matches!(s(&row["verdict"]).as_str(), "important" | "irrelevant")).then_some((id, row))
        }).collect())
    }
    pub fn review(&mut self, domain: &str, hours: i64, now: DateTime<FixedOffset>) -> Result<Http> {
        let Some(domain) = self.todos.lookup(domain)? else { return self.invalid_domain(); };
        let hours = hours.clamp(1, 72);
        let cutoff = (now - Duration::hours(hours)).timestamp_micros();
        let cfg = Signals::load(&self.root);
        let rows = self.query((hours / 24 + 2) as usize, Operation::Domain { domain: domain.clone() }, now)?;
        let window: Vec<_> = rows["rows"].as_array().unwrap().iter().filter(|r| time(r).is_some_and(|t| t >= cutoff)).collect();
        let linked: HashSet<String> = self.todos.list(&domain, true)?.into_iter().flat_map(|t| t.source_ids).collect();
        let mut linked_upto: HashMap<String, i64> = HashMap::new();
        for row in &window {
            if linked.contains(&s(&row["id"])) {
                let t = time(row).unwrap();
                linked_upto.entry(chat_key(row)).and_modify(|old| *old = (*old).max(t)).or_insert(t);
            }
        }
        let feedback = self.feedback_records(&domain)?;
        type GroupRow<'a> = (String, Vec<(&'a Value, &'a str)>);
        let (mut groups, mut unflagged): (Vec<GroupRow<'_>>, usize) = (vec![], 0);
        for row in window {
            let Some(signal) = cfg.classify(row, &s(&row["_channel"])) else { unflagged += 1; continue; };
            let (id, key) = (s(&row["id"]), chat_key(row));
            if linked.contains(&id) || feedback.contains_key(&id) || linked_upto.get(&key).is_some_and(|t| time(row).unwrap() <= *t) { continue; }
            if let Some((_, items)) = groups.iter_mut().find(|(k, _)| k == &key) { items.push((row, signal)); }
            else { groups.push((key, vec![(row, signal)])); }
        }
        let (mut out, mut total): (Vec<(bool, i64, Value)>, usize) = (vec![], 0);
        for (key, mut items) in groups {
            let first = items[0].0;
            items.sort_by_key(|(r, _)| std::cmp::Reverse((time(r).unwrap(), s(&r["id"]))));
            total += items.len();
            let mut signal_types: Vec<_> = items.iter().map(|(_, sig)| *sig).collect();
            signal_types.sort();
            signal_types.dedup();
            let priority = signal_types.iter().any(|s| ["wechat_at_me", "feishu_at_me", "wecom_at_me"].contains(s));
            let messages: Vec<Value> = items.iter().take(5).map(|(row, sig)| {
                let p = context::public_message(row);
                json!({"signal": sig, "id": p["id"], "timestamp": p["timestamp"], "sender": p["sender"],
                    "direction": p["direction"], "content": s(&p["content"]).chars().take(300).collect::<String>()})
            }).collect();
            let latest = context::public_message(items[0].0)["timestamp"].clone();
            out.push((priority, time(items[0].0).unwrap(), json!({
                "chat_key": key, "chat_name": s(&first["chat_name"]), "chat_type": s(&first["chat_type"]),
                "channel": first["_channel"], "signal_types": signal_types, "count": items.len(), "latest_at": latest, "messages": messages,
            })));
        }
        out.sort_by_key(|(p, t, _)| (std::cmp::Reverse(*p), std::cmp::Reverse(*t)));
        Ok((200, json!({
            "ok": true, "domain": domain, "window_hours": hours,
            "groups": out.into_iter().map(|(_, _, g)| g).collect::<Vec<_>>(),
            "total_messages": total, "unflagged_count": unflagged,
        })))
    }
    pub fn feedback(&mut self, payload: &Value) -> Result<Http> {
        let Some(domain) = self.todos.lookup(&s(&payload["domain"]))? else { return self.invalid_domain(); };
        let id = s(&payload["id"]).trim().to_string();
        if id.is_empty() { return Ok(error_tr(&self.root, 400, "invalid_id", &[])); }
        let verdict = s(&payload["verdict"]).trim().to_lowercase();
        if !matches!(verdict.as_str(), "important" | "irrelevant") {
            return Ok(error_tr(&self.root, 400, "invalid_verdict", &[]));
        }
        let now = Local::now().fixed_offset();
        let resp = self.query(7, Operation::Lookup { domain: domain.clone(), id: id.clone() }, now)?;
        if resp["status"] == "not_found" { return Ok(code_err(404, "not_found", crate::i18n::t(&self.root, "err.message_not_found", &[]))); }
        let msg = &resp["message"];
        if resp["status"] != "ok" || msg["_resolved_domain"] != domain { return Ok(error_tr(&self.root, 403, "domain_mismatch", &[])); }
        let mut out = json!({"ok": true, "verdict": verdict, "domain": domain, "id": id});
        if verdict == "important" {
            let p = context::public_message(msg);
            let res = self.from_message(&json!({
                "domain": domain, "source": p["channel"], "chat_name": p["chat_name"], "sender": p["sender"],
                "timestamp": p["timestamp"], "message_id": id, "content": p["content"], "priority": "P1",
            }))?;
            if res["ok"] != true { return Ok(code_err(500, "todo_failed", res["error"].clone())); }
            out["already_exists"] = res["already_exists"].clone();
            out["todo"] = json!(self.todos.find_sources(&domain, std::slice::from_ref(&id))?);
        }
        let record = json!({
            "at": now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false), "domain": domain, "id": id,
            "chat_name": s(&msg["chat_name"]), "signal": Signals::load(&self.root).classify(msg, &s(&msg["_channel"])),
            "verdict": verdict, "note": s(&payload["note"]).trim().chars().take(500).collect::<String>(),
        });
        let _lock = Lock::acquire(&self.root, "feedback.lock")?;
        util::append_jsonl(&self.root.join("state/filter_feedback.jsonl"), &[record])?;
        Ok((200, out))
    }
    pub fn get(&mut self, path: &str, query: &[(String, String)]) -> Result<Http> {
        let q = Query(query);
        match path {
            "/api/overview" => crate::overview::build(self).map(|v| (200, v)),
            "/api/rules" => crate::wechat_api::get_rules(&self.root),
            "/api/wechat/chats" => crate::wechat_api::list_chats(&self.root),
            "/api/wechat/plugin" => crate::sync::plugin::status_api(&self.root),
            "/api/domains" => self.todos.registry().map(|reg| (200, sources::public_domains(&self.root, &reg))),
            "/api/domains/repos" => match q.get("domain").trim() {
                "" | "all" => ok_or_400(crate::projects::list_all_by_domain(&self.root).map(|m| json!({"ok": true, "by_domain": m}))),
                d => ok_or_400(crate::projects::list_for_domain(&self.root, d).map(|r| json!({"ok": true, "domain": d, "repos": r}))),
            },
            "/api/proposals" => {
                ok_or_400(crate::proposals::list(&self.root, q.opt("domain"), q.opt("todo_id"), q.opt("session_id")).map(|mut v| {
                    if q.get("session_live") == "1" { crate::proposals::annotate_session_live(&self.root, &mut v); }
                    v
                }))
            }
            "/api/proposals/session/status" => crate::proposals::refresh_session_status(&self.root, q.get("domain"), q.get("id")),
            "/api/proposals/session/events" => {
                let after_seq = q.get("after_seq").trim().parse::<u64>().unwrap_or(0);
                let limit = q.get("limit").trim().parse::<usize>().unwrap_or(600);
                crate::proposals::session_events_api(&self.root, q.get("domain"), q.get("id"), after_seq, limit)
            }
            "/api/runners" => crate::runners::registry::get_api(&self.root),
            "/api/html_view" => crate::html_views::find_api(&self.root, q.get("session"), q.get("title"), q.get("at"), q.get("duration_ms").trim().parse().ok()),
            "/api/runners/models" => crate::runners::models_api(&self.root, q.opt("runner")),
            "/api/projects/inspect" => Ok(crate::projects::inspect_dir_api(q.get("path"))),
            "/api/sessions/next_stats" => crate::next_input::stats_api(&self.root),
            "/api/sessions/queue" => crate::sessions::queue::get_api(&self.root, q.get("domain"), q.get("todo_id")),
            "/api/worktrees" => crate::worktrees::api(&self.root, q.get("domain"), q.flag("refresh")),
            "/api/reclaim/log" => match q.int("limit", 50) {
                Ok(limit) => crate::reclaim::log_api(&self.root, q.get("domain"), limit),
                Err(h) => Ok(h),
            },
            "/api/coding-loop/config" => crate::verify::settings::get_api(&self.root, q.get("domain")),
            "/api/config" => {
                let mut v = config_api::get(&self.root)?;
                v["locale"] = json!(crate::runtime::locale(&self.root).as_str());
                // first_run = onboarding (engine choice) not finished yet; a root without domains.json is fully usable.
                (v["demo"], v["first_run"]) = (json!(crate::demo::is_demo(&self.root)), json!(crate::demo::is_first_run(&self.root)));
                Ok((200, v))
            }
            "/api/settings/locale" => Ok((200, crate::runtime::locale_json(&self.root))),
            "/api/settings/appearance" => Ok((200, crate::runtime::appearance_json(&self.root))),
            "/api/settings/runtime" => Ok((200, crate::runtime::runtime_settings_json(&self.root))),
            "/api/settings/info" => Ok((200, crate::runtime::settings_info_json(&self.root))),
            "/api/settings/export" => Ok((200, crate::runtime::settings_export_json(&self.root)?)),
            "/api/logs/sources" => Ok((200, crate::logs::sources_api(&self.root))),
            "/api/logs/read" => {
                let limit = q.get("limit").trim().parse().unwrap_or(crate::logs::DEFAULT_LIMIT);
                Ok(crate::logs::read_api(&self.root, q.get("source"), limit, q.get("level"), q.get("q")))
            }
            "/api/logs/bundle" => Ok((200, crate::logs::bundle_api(&self.root))),
            "/api/sources/discover" => crate::sources_api::discover(&self.root, q.get("services")),
            "/api/sources/keychain" => crate::sources_api::keychain_status(&self.root, q.get("service")),
            "/api/sources/mail/status" => crate::sources_api::mail_status(&self.root, q.get("domain")),
            "/api/sources/feishu/init-status" => crate::sources_api::feishu_init_status(q.get("session_id")),
            "/api/sources/wecom/init-status" => crate::sources_api::wecom_init_status(q.get("session_id")),
            "/api/brain" => crate::brain::api::get(&self.root),
            "/api/usage" => Ok((200, crate::usage::summary(&self.root, q.get("days").parse::<u32>().unwrap_or(7).clamp(1, 90)))),
            "/api/usage/breakdown" => Ok((200, crate::usage::breakdown(&self.root, q.get("range")))),
            "/api/todos/artifacts" => ok_or_400(crate::artifacts::list(&self.root, q.opt("domain"), q.opt("todo_id"))),
            "/api/todos/attachments" => crate::proposals::todo_attachments_api(&self.root, q.get("domain"), q.get("todo_id"), q.flag("refresh")),
            "/api/files/preview" => crate::file_preview::preview_api(&self.root, q.0),
            "/api/outbox" => {
                crate::outbox::list_api_filtered(&self.root, q.get("domain"), q.get("status"), q.get("todo_id"))
            }
            "/api/calendar/status" => Ok((200, crate::calendar::status(&self.root))),
            "/api/schedules" => {
                let ev = util::read_json(&self.root.join("config/events.json"));
                Ok((200, json!({"ok": true, "schedules": crate::events::schedules::schedules(&ev), "event_state": util::read_json(&self.root.join("state/event_state.json"))})))
            }
            "/api/task_groups" => crate::task_groups::get_api(&self.root, q.get("domain"), q.get("gid")),
            "/api/auto_mode/status" => crate::auto_mode::status_api(&self.root),
            "/api/chat/sessions" => ok_or_400(crate::chat::list_sessions(&self.root, q.opt("domain"))),
            "/api/chat/session" => crate::chat::get_session(&self.root, q.get("id")),
            "/api/chat/main" => crate::chat::get_main_session(&self.root),
            "/api/chat/main/history" => match q.int("limit", crate::chat::MAIN_HISTORY_DEFAULT) {
                Ok(limit) => crate::chat::main_history(&self.root, q.opt("before"), limit),
                Err(h) => Ok(h),
            },
            "/api/chat/engines" => crate::chat::engines(&self.root),
            "/api/chat/active" => crate::chat::active_api(q.get("session_id")),
            "/api/chat/permission/pending" => Ok((200, json!({"ok": true, "permissions": crate::chat_permissions::broker().list_pending(&self.root)}))),
            "/api/chat/queue" => crate::chat_queue::get_api(&self.root, q.get("session_id")),
            "/api/chat/spawns" => crate::chat_followup::spawns_api(&self.root, q.get("session_id"), q.get("run_id")),
            "/api/bot" => crate::bot::get_config_api(&self.root),
            "/api/evolution/proposals" => crate::evolution::list_api(&self.root, q.opt("status")),
            "/api/memory/facts" => crate::memory::facts_api(&self.root, q.get("domain"), q.flag("include_archived")),
            "/api/memory/checkup" => crate::memory::checkup_api(&self.root),
            "/api/memory/dreams" => Ok(crate::memory::dream::dreams_api(&self.root, q.get("limit").parse::<usize>().unwrap_or(30))),
            "/api/memory/habits" => crate::memory::habits::list_api(&self.root),
            "/api/memory/config" => crate::memory::config_api(&self.root),
            "/api/memory/eval" => crate::brain::memory_eval::eval_api(&self.root),
            "/api/notes/config" => crate::notes::config_get_api(&self.root),
            "/api/notes/list" => crate::notes::list_api(&self.root, q.get("domain"), q.opt("q"), q.get("limit").parse::<usize>().unwrap_or(50)),
            "/api/notes/search" => crate::notes::search_api(&self.root, q.get("domain"), q.get("q"), q.opt("tag"), q.get("limit").parse::<usize>().unwrap_or(20)),
            "/api/notes/read" => crate::notes::read_api(&self.root, q.get("domain"), q.get("path"), q.get("max_chars").parse::<usize>().unwrap_or(crate::notes::DEFAULT_READ_CHARS)),
            "/api/skills" => crate::skills::skills_api(&self.root),
            "/api/hooks" => crate::hooks::get_config_api(&self.root),
            "/api/remote" => crate::remote::status_api(&self.root),
            "/api/remote/tailscale" => crate::remote::tailscale::status_api(&self.root),
            "/api/personas" => crate::personas::get_config_api(&self.root),
            "/api/search/history" => crate::search::search_api(&self.root, q.get("domain"), q.get("q"), q.opt("channel"), q.opt("since"), q.get("limit").parse::<usize>().unwrap_or(20)),
            "/api/review/suspects" => match q.int("hours", 24) {
                Ok(h) => self.review(q.get("domain"), h, Local::now().fixed_offset()),
                Err(resp) => Ok(resp),
            },
            p => crate::verify::route(&self.root, "GET", p, &Value::Null).unwrap_or_else(|| Ok(error(404, "not found"))),
        }
    }
    pub fn post(&mut self, path: &str, body: &Value) -> Result<Http> {
        match path {
            "/api/sync" | "/api/triage/run" | "/api/catchup" | "/api/rhythm/run" | "/api/daemons/restart" | "/api/files/open" | "/api/files/pick-dir" | "/api/wechat/vault/sync" => crate::actions::post(self, path, body),
            "/api/rules/classify" => crate::wechat_api::classify(&self.root, body),
            "/api/wechat/plugin/test" => crate::sync::plugin::test_api(&self.root, body),
            "/api/wechat/plugin/uninstall" => crate::sync::plugin::uninstall_api(&self.root),
            "/api/wechat/routing/suggest" => crate::wechat_suggest::suggest_api(&self.root, body),
            "/api/wechat/routing/suggest/cancel" => crate::wechat_suggest::cancel_api(&self.root, body),
            "/api/config" => config_api::save(&self.root, body),
            "/api/config/merge" => config_api::merge(&self.root, body),
            "/api/settings/locale" | "/api/settings/runtime" => self.put(path, body),
            "/api/sources/keychain" => crate::sources_api::save_keychain(&self.root, body),
            "/api/sources/test" => crate::sources_api::test_collector(&self.root, body),
            "/api/sources/feishu/chats" => crate::sources_api::feishu_chats(&self.root, body),
            "/api/sources/feishu/auth-start" => crate::sources_api::feishu_auth_start(&self.root, body),
            "/api/sources/feishu/auth-complete" => crate::sources_api::feishu_auth_complete(&self.root, body),
            "/api/sources/feishu/init-start" => crate::sources_api::feishu_init_start(&self.root, body),
            "/api/sources/wecom/init-start" => crate::sources_api::wecom_init_start(&self.root, body),
            "/api/sources/git/import-credential" => crate::sources_api::git_import_credential(&self.root, body),
            "/api/sources/github/import-gh" => crate::sources_api::github_import_gh(&self.root, body),
            "/api/sources/github/device-start" => crate::sources_api::github_device_start(body),
            "/api/sources/github/device-poll" => crate::sources_api::github_device_poll(&self.root, body),
            "/api/brain" => crate::brain::api::save(&self.root, body),
            "/api/brain/test" => crate::brain::api::test(&self.root, body),
            "/api/brain/fast-key" => crate::brain::api::save_fast_key(&self.root, body),
            "/api/brain/fast/test" => crate::brain::api::test_fast(&self.root, body),
            "/api/schedules" => crate::events::schedules::save_schedules(&self.root, body),
            "/api/coding-loop/config" => crate::verify::settings::save_api(&self.root, body),
            "/api/runners" => self.put(path, body),
            "/api/runners/plugin/uninstall" => crate::runners::package::uninstall_api(&self.root, body),
            "/api/bot" => crate::bot::save_config_api(&self.root, body),
            "/api/bot/test" => crate::bot::test_push_api(&self.root),
            "/api/evolution/approve" => crate::evolution::approve_api(&self.root, body),
            "/api/evolution/reject" => crate::evolution::reject_api(&self.root, body),
            "/api/memory/edit" => {
                let res = crate::memory::edit_api(&self.root, body)?;
                if res.0 == 200 {
                    if let Some(scope) = body.get("scope").and_then(Value::as_str).filter(|s| !s.is_empty() && *s != "global") {
                        let _ = crate::notes::sync_domain_memory_view(&self.root, scope);
                    }
                }
                Ok(res)
            }
            "/api/memory/checkup/run" => crate::evolution::checkup_run_api(&self.root),
            "/api/memory/habits" => crate::memory::habits::edit_api(&self.root, body),
            "/api/memory/config" => crate::memory::config_save_api(&self.root, body),
            "/api/memory/dream/run" => crate::events::dream::run_api(&self.root, body),
            "/api/notes/config" => crate::notes::config_save_api(&self.root, body),
            "/api/notes/save" => crate::notes::save_api(&self.root, body),
            "/api/notes/export-memory" => crate::notes::export_memory_api(&self.root, body),
            "/api/hooks" => crate::hooks::save_config_api(&self.root, body),
            "/api/hooks/secret" => crate::hooks::save_secret_api(&self.root, body),
            "/api/remote/config" => crate::remote::save_config_api(&self.root, body),
            "/api/remote/pairing" => crate::remote::create_pairing_api(&self.root, body),
            "/api/remote/pairing/cancel" => crate::remote::cancel_pairing_api(&self.root),
            "/api/remote/devices/revoke" => crate::remote::revoke_device_api(&self.root, body),
            "/api/personas" => crate::personas::save_config_api(&self.root, body),
            "/api/outbox/update" => crate::outbox::update_api(&self.root, body),
            "/api/outbox/upsert-todo" => crate::outbox::upsert_todo_api(&self.root, body),
            "/api/todos/attachments/remove" => crate::proposals::todo_remove_upload_api(&self.root, body),
            "/api/chat/session/rename" => crate::chat::rename_session(&self.root, body),
            "/api/chat/session/delete" => crate::chat::delete_session(&self.root, body),
            "/api/chat/cancel" => crate::chat::cancel_run(body),
            "/api/chat/steer" => crate::chat::steer_run(&self.root, body),
            "/api/chat/queue" => crate::chat_queue::enqueue_api(&self.root, body),
            "/api/chat/queue/remove" => crate::chat_queue::remove_api(&self.root, body),
            "/api/chat/queue/resume" => crate::chat_queue::resume_api(&self.root, body),
            "/api/chat/handoff_session" => crate::chat::handoff_session(&self.root, body),
            "/api/chat/permission/request" => Ok((200, crate::chat_permissions::broker().request(body))),
            "/api/chat/permission/decide" => Ok(crate::chat_permissions::broker().decide(body)),
            "/api/chat/spawn" => crate::chat_spawns::spawn_api(&self.root, body),
            "/api/proposals/session/draft" => crate::proposals::draft_for_todo(&self.root, body),
            "/api/proposals/session/approve" => crate::proposals::approve_session(&self.root, body),
            "/api/proposals/session/clone-failed" => crate::proposals::clone_failed_session(&self.root, body),
            "/api/proposals/session/reject" => crate::proposals::reject(&self.root, body),
            "/api/proposals/session/open" => crate::proposals::open_session(&self.root, body),
            "/api/proposals/session/stop" => crate::proposals::stop_session_api(&self.root, body),
            "/api/proposals/session/followup" => crate::proposals::followup_session(&self.root, body),
            "/api/sessions/send" => crate::sessions::send_todo_api(&self.root, body),
            "/api/sessions/queue/remove" => crate::sessions::queue::remove_api(&self.root, body),
            "/api/sessions/queue/resume" => crate::sessions::queue::resume_api(&self.root, body),
            "/api/task_groups/approve" => crate::task_groups::approve_api(&self.root, body),
            "/api/task_groups/reject" => crate::task_groups::reject_api(&self.root, body),
            "/api/auto_mode/stop" => crate::auto_mode::stop_api(&self.root, body),
            "/api/auto_mode/send_back" => crate::auto_mode::send_back_api(&self.root, body),
            "/api/reclaim/preview" => crate::reclaim::preview_api(&self.root, body),
            "/api/reclaim" => crate::reclaim::execute_api(&self.root, body),
            "/api/review/feedback" => self.feedback(body),
            "/api/todos/add" => {
                let sec = s(&body["section"]);
                ok_status(self.todos.add(&s(&body["domain"]), if sec.is_empty() { "triage" } else { &sec }, &s(&body["priority"]), &s(&body["text"]), &json!({"due": body["due"]}))?)
            }
            "/api/todos/update" | "/api/todos/toggle" => {
                let toggle = path.ends_with("/toggle");
                let id = s(&body["id"]).trim().to_string();
                let domain = match self.todos.lookup(&s(&body["domain"]))? {
                    Some(d) => d,
                    None if toggle && id.is_empty() => return Ok(error_tr(&self.root, 400, "missing_id", &[])),
                    None if toggle => return Ok(error(400, "invalid todo domain")),
                    None => return Ok((400, self.invalid_domain_nocode()?)),
                };
                if id.is_empty() { return Ok(error_tr(&self.root, 400, "missing_id", &[])); }
                let mut changes = json!({"version": s(&body["version"]).trim()});
                if toggle {
                    changes["toggle"] = json!(true);
                } else {
                    for key in ["done", "rejected"] { if let Some(v) = body.get(key) { changes[key] = json!(*v == true); } }
                    for key in ["due", "snooze"] { if let Some(v) = body.get(key) { changes[key] = if v.is_null() { Value::Null } else { json!(s(v)) }; } }
                    if let Some(sec) = body.get("move_to_section").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        changes["move_to_section"] = json!(sec);
                    }
                }
                let (status, mut res) = self.todo_result(&domain, self.todos.update(&domain, &id, &changes)?)?;
                if res["ok"] == true {
                    self.expire_done_proposals(&domain, &id, &res["todo"]);
                    if toggle && res["todo"].is_object() {
                        (res["done"], res["line"]) = (res["todo"]["done"].clone(), res["todo"]["line"].clone());
                    }
                }
                Ok((status, res))
            }
            p => crate::verify::route(&self.root, "POST", p, body).unwrap_or_else(|| Ok(error(404, "not found"))),
        }
    }
    pub fn put(&mut self, path: &str, body: &Value) -> Result<Http> {
        match path {
            "/api/settings/locale" => {
                let raw = body["locale"].as_str().unwrap_or("");
                Ok(match crate::runtime::set_locale(&self.root, raw)? {
                    Ok(_) => { crate::root_init::refresh_managed_files(&self.root); (200, crate::runtime::locale_json(&self.root)) }
                    Err(bad) => error_tr(&self.root, 400, "invalid_locale", &[("value", &bad)]),
                })
            }
            "/api/settings/appearance" => crate::runtime::save_appearance(&self.root, body),
            "/api/settings/runtime" => crate::runtime::save_runtime_settings(&self.root, body),
            "/api/runners" => crate::runners::registry::put_api(&self.root, body),
            "/api/notes/config" => crate::notes::config_save_api(&self.root, body),
            _ => Ok(error(404, "not found")),
        }
    }
}

#[cfg(test)]
mod locale_tests {
    use super::*;

    #[test]
    fn the_accent_is_saved_next_to_the_other_settings() {
        let root = util::test_root();
        let mut api = Api::new(root.path());
        api.put("/api/settings/locale", &json!({"locale": "en"})).unwrap();
        assert_eq!(api.get("/api/settings/appearance", &[]).unwrap(), (200, json!({"ok": true, "accent": null})));
        assert_eq!(api.put("/api/settings/appearance", &json!({"accent": "cobalt"})).unwrap(), (200, json!({"ok": true, "accent": "cobalt"})));
        assert_eq!(api.get("/api/settings/appearance", &[]).unwrap().1["accent"], "cobalt");
        for bad in [json!({"accent": "pink"}), json!({"accent": 1}), json!({})] {
            let (st, v) = api.put("/api/settings/appearance", &bad).unwrap();
            assert_eq!((st, s(&v["code"]).as_str()), (400, "invalid_accent"), "{bad}");
        }
        let doc = util::read_json(&root.path().join("config/runtime.json"));
        assert_eq!((&doc["accent"], &doc["locale"]), (&json!("cobalt"), &json!("en")));
    }

    #[test]
    fn locale_endpoint_get_put_and_localized_error_codes() {
        let root = util::test_root();
        let mut api = Api::new(root.path());
        let (st, v) = api.get("/api/settings/locale", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["locale"], &v["source"]), (200, &json!(true), &json!("zh-CN"), &json!("system")));
        let (st, v) = api.put("/api/settings/locale", &json!({"locale": "en"})).unwrap();
        assert_eq!((st, v), (200, json!({"ok": true, "locale": "en", "source": "config"})));
        assert_eq!(api.get("/api/config", &[]).unwrap().1["locale"], "en");
        let (st, v) = api.put("/api/settings/locale", &json!({"locale": "de"})).unwrap();
        assert_eq!((st, s(&v["code"]).as_str(), s(&v["error"]).as_str()), (400, "invalid_locale", "Invalid locale: de (expected zh-CN or en)"));
        assert_eq!(api.put("/api/nope", &json!({})).unwrap().0, 404);
        // Localized error with a stable code, in English now…
        let (st, v) = api.post("/api/review/feedback", &json!({"domain": "personal", "id": ""})).unwrap();
        assert_eq!((st, s(&v["code"]).as_str(), s(&v["error"]).as_str()), (400, "invalid_id", "id is required"));
        let (_, v) = api.post("/api/review/feedback", &json!({"domain": "nope", "id": "x"})).unwrap();
        assert_eq!(v["code"], "invalid_domain");
        assert!(s(&v["error"]).starts_with("domain must be one of"));
        // …and Chinese after switching back (POST alias of the same endpoint).
        assert_eq!(api.post("/api/settings/locale", &json!({"locale": "zh-CN"})).unwrap().1["locale"], "zh-CN");
        let (_, v) = api.post("/api/review/feedback", &json!({"domain": "personal", "id": ""})).unwrap();
        assert_eq!((s(&v["code"]).as_str(), s(&v["error"]).as_str()), ("invalid_id", "id 不能为空"));
        // Generic errors carry a code derived from the status.
        assert_eq!(api.get("/api/definitely-missing", &[]).unwrap().1["code"], "not_found");
        assert_eq!(error(400, "x").1, json!({"ok": false, "code": "bad_request", "error": "x"}));
    }

    #[test]
    fn config_and_overview_report_demo_and_first_run() {
        let fresh = tempfile::tempdir().unwrap();
        let (st, v) = Api::new(fresh.path()).get("/api/config", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["first_run"], &v["demo"]), (200, &json!(true), &json!(true), &json!(false)), "{v}");
        assert_eq!((v["domains_source"].as_str(), v["domains"][0]["id"].as_str(), v["domains"].as_array().map(Vec::len)), (Some("builtin"), Some("personal"), Some(1)), "{v}");
        // A fresh root runs on the built-in `personal` pool: every startup endpoint answers normally, no first-run shapes.
        let (st, v) = Api::new(fresh.path()).get("/api/overview", &[]).unwrap();
        assert_eq!((st, &v["first_run"], &v["demo"], &v["todos"]["personal"]), (200, &json!(false), &json!(false), &json!([])), "{v}");
        assert!(v.get("config_error").is_none() && v.get("brief").is_none() && v["daemons"].is_array(), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/domains", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["default"], v["domains"].as_array().map(Vec::len)), (200, &json!(true), &json!("personal"), Some(1)), "{v}");
        assert!(v.get("first_run").is_none());
        let (st, v) = Api::new(fresh.path()).get("/api/proposals", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["proposals"]), (200, &json!(true), &json!([])), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/domains/repos", &[("domain".into(), "all".into())]).unwrap();
        assert_eq!((st, &v["ok"]), (200, &json!(true)), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/outbox", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["items"]), (200, &json!(true), &json!([])), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/rules", &[]).unwrap();
        assert!(st == 200 && v["ok"] == true && v["recent_chats"].is_array(), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/notes/config", &[]).unwrap();
        assert_eq!((st, &v["ok"]), (200, &json!(true)), "{v}");
        assert!(!fresh.path().join("config/domains.json").exists(), "reads never materialise domains.json");
        // first_run = onboarding not finished: saving an engine (config/brain.json) ends it, domains.json or not.
        util::write_json(&fresh.path().join("config/brain.json"), &json!({"mode": "disabled"})).unwrap();
        let (_, v) = Api::new(fresh.path()).get("/api/config", &[]).unwrap();
        assert_eq!((&v["first_run"], &v["domains_source"]), (&json!(false), &json!("builtin")), "{v}");
        let dir = tempfile::tempdir().unwrap();
        let root = crate::demo::prepare(&dir.path().join("demo"), crate::i18n::Locale::En, false).unwrap();
        let mut api = Api::new(&root);
        let v = api.get("/api/config", &[]).unwrap().1;
        assert_eq!((&v["first_run"], &v["demo"], &v["locale"]), (&json!(false), &json!(true), &json!("en")), "{v}");
        let v = api.get("/api/overview", &[]).unwrap().1;
        assert_eq!((&v["demo"], &v["first_run"], v["todos"]["work"].as_array().map(Vec::len)), (&json!(true), &json!(false), Some(5)));
        assert!(v.get("brief").is_none());
    }
}
