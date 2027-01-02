//! Native business endpoints shared by HTTP, MCP and command-line clients.
use crate::{
    base::{http::{Http, error, error_tr}, sources, util::{self, Result, s}},
    data::api_context::Api,
    setup::config_api,
};
use serde_json::{Value, json};

fn ok_or_400(res: Result<Value>) -> Result<Http> { Ok(res.map_or_else(|e| error(400, e), |v| (200, v))) }
fn ok_status(v: Value) -> Result<Http> { Ok((if v["ok"] == true { 200 } else { 400 }, v)) }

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

impl Api {
    fn invalid_domain_nocode(&self) -> Result<Value> {
        let (_, mut e) = self.invalid_domain()?;
        e.as_object_mut().unwrap().remove("code");
        Ok(e)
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
    pub fn get(&mut self, path: &str, query: &[(String, String)]) -> Result<Http> {
        let q = Query(query);
        match path {
            "/api/overview" => crate::setup::overview::build(self, crate::setup::overview::Part::Todos).map(|v| (200, v)),
            "/api/overview/status" => crate::setup::overview::build(self, crate::setup::overview::Part::Status).map(|v| (200, v)),
            "/api/rules" => crate::channels::wechat_api::get_rules(&self.root),
            "/api/wechat/chats" => crate::channels::wechat_api::list_chats(&self.root),
            "/api/wechat/plugin" => crate::channels::sync::plugin::status_api(&self.root),
            "/api/domains" => self.todos.registry().map(|reg| (200, sources::public_domains(&self.root, &reg))),
            "/api/domains/repos" => {
                let d = q.get("domain").trim();
                ok_or_400(crate::data::projects::list_for_domain(&self.root, d).map(|r| json!({"ok": true, "domain": d, "repos": r})))
            }
            "/api/proposals" => {
                ok_or_400(crate::work::proposals::list(&self.root, q.opt("domain"), q.opt("todo_id"), q.opt("session_id")).map(|mut v| {
                    if let Some(items) = v["proposals"].as_array_mut() {
                        if let Some(id) = q.opt("id") { items.retain(|p| p["id"] == id); }
                        // The background text sent along with the task: long, and no client shows it.
                        for receipt in items.iter_mut().filter_map(|p| p["receipt"].as_object_mut()) { receipt.remove("reference_block"); }
                    }
                    if q.get("session_live") == "1" { crate::work::proposals::annotate_session_live(&self.root, &mut v); }
                    v
                }))
            }
            "/api/proposals/session/events" => {
                let after_seq = q.get("after_seq").trim().parse::<u64>().unwrap_or(0);
                let limit = q.get("limit").trim().parse::<usize>().unwrap_or(600);
                crate::work::sessions::settle::session_events_api(&self.root, q.get("domain"), q.get("id"), after_seq, limit)
            }
            "/api/runners" => crate::engines::runners::registry::get_api(&self.root),
            "/api/html_view" => crate::data::html_views::find_api(&self.root, q.get("session"), q.get("title"), q.get("at"), q.get("duration_ms").trim().parse().ok()),
            "/api/runners/models" => crate::engines::task_models::models_api(&self.root, q.opt("runner")),
            "/api/projects/inspect" => Ok(crate::data::projects::inspect_dir_api(q.get("path"))),
            "/api/sessions/next_stats" => crate::data::next_input::stats_api(&self.root),
            "/api/sessions/queue" => crate::work::sessions::queue::get_api(&self.root, q.get("domain"), q.get("todo_id"), q.get("proposal_id")),
            "/api/sessions/changes" => crate::work::sessions::changes::get_api(&self.root, q.get("domain"), q.get("todo_id"), q.get("proposal_id")),
            "/api/sessions/changes/file" => crate::work::sessions::changes::file_api(&self.root, q.get("domain"), q.get("todo_id"), q.get("proposal_id"),
                &crate::work::sessions::changes::FileQuery { repo: q.get("repo"), base: q.get("base"), end: q.get("end"), path: q.get("path"), old_path: q.get("old_path") }),
            "/api/worktrees" => crate::work::worktrees::api(&self.root, q.get("domain"), q.flag("refresh")),
            "/api/reclaim/log" => match q.int("limit", 50) {
                Ok(limit) => crate::work::reclaim::log_api(&self.root, q.get("domain"), limit),
                Err(h) => Ok(h),
            },
            "/api/coding-loop/config" => crate::setup::task_settings::get_api(&self.root),
            "/api/config" => {
                let mut v = config_api::get(&self.root)?;
                v["locale"] = json!(crate::base::runtime::locale(&self.root).as_str());
                // first_run = onboarding (engine choice) not finished yet; a root without domains.json is fully usable.
                (v["demo"], v["first_run"]) = (json!(crate::knowledge::demo::is_demo(&self.root)), json!(crate::knowledge::demo::is_first_run(&self.root)));
                Ok((200, v))
            }
            "/api/settings/locale" => Ok((200, crate::setup::settings::locale_json(&self.root))),
            "/api/settings/appearance" => Ok((200, crate::setup::settings::appearance_json(&self.root))),
            "/api/settings/runtime" => Ok((200, crate::setup::settings::runtime_settings_json(&self.root))),
            "/api/settings/info" => Ok((200, crate::setup::settings::settings_info_json(&self.root))),
            "/api/settings/export" => Ok((200, crate::setup::settings::settings_export_json(&self.root)?)),
            "/api/logs/sources" => Ok((200, crate::setup::logs::sources_api(&self.root))),
            "/api/logs/read" => {
                let limit = q.get("limit").trim().parse().unwrap_or(crate::setup::logs::DEFAULT_LIMIT);
                Ok(crate::setup::logs::read_api(&self.root, q.get("source"), limit, q.get("level"), q.get("q")))
            }
            "/api/logs/bundle" => Ok((200, crate::setup::logs::bundle_api(&self.root))),
            "/api/sources/discover" => crate::setup::sources_api::discover(&self.root, q.get("services")),
            "/api/sources/keychain" => crate::setup::sources_api::keychain_status(&self.root, q.get("service")),
            "/api/sources/mail/status" => crate::setup::sources_api::mail_status(&self.root, q.get("domain")),
            "/api/sources/feishu/init-status" => crate::setup::sources_api::feishu_init_status(q.get("session_id")),
            "/api/sources/wecom/init-status" => crate::setup::sources_api::wecom_init_status(q.get("session_id")),
            "/api/brain" => crate::setup::brain_api::get(&self.root),
            "/api/brain/connect" => crate::setup::brain_api::connect::status_api(&self.root),
            "/api/usage" => Ok((200, crate::base::usage::summary(&self.root, q.get("days").parse::<u32>().unwrap_or(7).clamp(1, 90)))),
            "/api/usage/breakdown" => Ok((200, crate::base::usage::breakdown(&self.root, q.get("range")))),
            "/api/todos/artifacts" => ok_or_400(crate::data::artifacts::list(&self.root, q.opt("domain"), q.opt("todo_id"))),
            "/api/todos/attachments" => crate::work::proposals::todo_attachments_api(&self.root, q.get("domain"), q.get("todo_id"), q.flag("refresh")),
            "/api/todos/card" => crate::intake::triage::todo_cards::card_api(&self.root, q.get("domain"), q.get("todo_id")),
            "/api/files/preview" => crate::work::file_preview::preview_api(&self.root, q.0),
            "/api/outbox" => {
                crate::data::outbox::list_api_filtered(&self.root, q.get("domain"), q.get("status"), q.get("todo_id"))
            }
            "/api/calendar/status" => Ok((200, crate::data::calendar::status(&self.root))),
            "/api/schedules" => {
                let ev = util::read_json(&self.root.join("config/events.json"));
                Ok((200, json!({"ok": true, "schedules": crate::base::events::schedules::schedules(&ev), "event_state": util::read_json(&self.root.join("state/event_state.json"))})))
            }
            "/api/chat/sessions" => ok_or_400(crate::ask::chat::list_sessions(&self.root, q.opt("domain"))),
            "/api/chat/session" => crate::ask::chat::get_session(&self.root, q.get("id")),
            "/api/chat/main/history" => match q.int("limit", crate::ask::chat::MAIN_HISTORY_DEFAULT) {
                Ok(limit) => crate::ask::chat::main_history(&self.root, q.opt("before"), limit),
                Err(h) => Ok(h),
            },
            "/api/chat/engines" => crate::ask::chat::engines(&self.root),
            "/api/chat/active" => crate::ask::chat::active_api(q.get("session_id")),
            "/api/chat/permission/pending" => Ok((200, json!({"ok": true, "permissions": crate::data::chat_permissions::broker().list_pending(&self.root)}))),
            "/api/chat/queue" => crate::data::chat_queue::get_api(&self.root, q.get("session_id")),
            "/api/scheduled-tasks" => crate::work::scheduled::list_api(&self.root),
            "/api/chat/child" => crate::work::dispatch::api::child_api(&self.root, q.get("id")),
            "/api/crews/talk" => crate::ask::crew_talk::read_api(&self.root, q.get("id"), q.get("member")),
            "/api/crews/notes" => crate::work::crews::api::notes_api(&self.root, q.get("id"), q.get("member")),
            "/api/crews/handover" => crate::work::crews::api::handover_api(&self.root, q.get("id")),
            "/api/crews" => crate::work::crews::api::list_api(&self.root),
            "/api/chat/spawns" => crate::ask::chat_followup::spawns_api(&self.root, q.get("session_id"), q.get("run_id")),
            "/api/voice/status" => Ok(crate::engines::voice::status(&self.root)),
            "/api/bot" => crate::channels::bot::get_config_api(&self.root),
            "/api/evolution/proposals" => crate::learning::evolution::list_api(&self.root, q.opt("status")),
            "/api/memory/facts" => crate::knowledge::memory::facts_api(&self.root, q.get("domain"), q.flag("include_archived")),
            "/api/memory/checkup" => crate::knowledge::memory::checkup_api(&self.root),
            "/api/memory/dreams" => Ok(crate::knowledge::memory::dream::dreams_api(&self.root, q.get("limit").parse::<usize>().unwrap_or(30))),
            "/api/memory/habits" => crate::knowledge::memory::habits::list_api(&self.root),
            "/api/memory/config" => crate::knowledge::memory::config_api(&self.root),
            "/api/memory/eval" => crate::intake::triage::memory_eval::eval_api(&self.root),
            "/api/notes/config" => crate::learning::notes::config_get_api(&self.root),
            "/api/skills" => crate::base::skills::skills_api(&self.root),
            "/api/hooks" => crate::server::hooks::get_config_api(&self.root),
            "/api/remote" => crate::server::remote::status_api(&self.root),
            "/api/remote/tailscale" => crate::server::remote::tailscale::status_api(&self.root),
            "/api/personas" => crate::data::personas::get_config_api(&self.root),
            "/api/search/history" => crate::knowledge::search::search_api(&self.root, q.get("domain"), q.get("q"), q.opt("channel"), q.opt("since"), q.get("limit").parse::<usize>().unwrap_or(20)),
            p => crate::work::proposals::design::route(&self.root, "GET", p, &Value::Null).unwrap_or_else(|| Ok(error(404, "not found"))),
        }
    }
    pub fn post(&mut self, path: &str, body: &Value) -> Result<Http> {
        match path {
            "/api/sync" | "/api/triage/run" | "/api/catchup" | "/api/rhythm/run" | "/api/daemons/restart" | "/api/files/open" | "/api/files/pick-dir" => crate::work::actions::post(self, path, body),
            "/api/rules/classify" => crate::channels::wechat_api::classify(&self.root, body),
            "/api/wechat/plugin/test" => crate::channels::sync::plugin::test_api(&self.root, body),
            "/api/wechat/plugin/uninstall" => crate::channels::sync::plugin::uninstall_api(&self.root),
            "/api/wechat/routing/suggest" => crate::intake::wechat_suggest::suggest_api(&self.root, body),
            "/api/wechat/routing/suggest/cancel" => crate::intake::wechat_suggest::cancel_api(&self.root, body),
            "/api/config" => {
                let res = config_api::save(&self.root, body)?;
                if res.0 == 200 {
                    let _ = crate::engines::health::update(&self.root, &util::read_json(&self.root.join("config/events.json")), None, None, None, false);
                }
                Ok(res)
            }
            "/api/health/dismiss" => {
                let key = s(&body["key"]);
                match crate::engines::health::dismiss(&self.root, &key) {
                    Ok(health) => Ok((200, json!({"ok": true, "dismissed": key.trim(), "alerts": health["alerts"]}))),
                    Err(e) => Ok(error(400, e)),
                }
            }
            "/api/config/merge" => config_api::merge(&self.root, body),
            "/api/settings/locale" | "/api/settings/runtime" => self.put(path, body),
            "/api/sources/keychain" => crate::setup::sources_api::save_keychain(&self.root, body),
            "/api/sources/test" => crate::setup::sources_api::test_collector(&self.root, body),
            "/api/sources/feishu/chats" => crate::setup::sources_api::feishu_chats(&self.root, body),
            "/api/sources/feishu/auth-start" => crate::setup::sources_api::feishu_auth_start(&self.root, body),
            "/api/sources/feishu/auth-complete" => crate::setup::sources_api::feishu_auth_complete(&self.root, body),
            "/api/sources/feishu/init-start" => crate::setup::sources_api::feishu_init_start(&self.root, body),
            "/api/sources/wecom/init-start" => crate::setup::sources_api::wecom_init_start(&self.root, body),
            "/api/sources/git/import-credential" => crate::setup::sources_api::git_import_credential(&self.root, body),
            "/api/sources/github/import-gh" => crate::setup::sources_api::github_import_gh(&self.root, body),
            "/api/sources/github/device-start" => crate::setup::sources_api::github_device_start(&self.root, body),
            "/api/sources/github/device-poll" => crate::setup::sources_api::github_device_poll(&self.root, body),
            "/api/brain" => crate::setup::brain_api::save(&self.root, body),
            "/api/brain/connect" => crate::setup::brain_api::connect::connect_api(&self.root, body),
            "/api/brain/test" => crate::setup::brain_api::test(&self.root, body),
            "/api/brain/fast-key" => crate::setup::brain_api::save_fast_key(&self.root, body),
            "/api/brain/fast/test" => crate::setup::brain_api::test_fast(&self.root, body),
            "/api/schedules" => crate::base::events::schedules::save_schedules(&self.root, body),
            "/api/coding-loop/config" => crate::setup::task_settings::save_api(&self.root, body),
            "/api/runners" => self.put(path, body),
            "/api/runners/plugin/uninstall" => crate::engines::runners::package::uninstall_api(&self.root, body),
            "/api/bot" => crate::channels::bot::save_config_api(&self.root, body),
            "/api/bot/test" => crate::channels::bot::test_push_api(&self.root),
            "/api/evolution/approve" => crate::learning::evolution::approve_api(&self.root, body),
            "/api/evolution/reject" => crate::learning::evolution::reject_api(&self.root, body),
            "/api/memory/edit" => {
                let res = crate::knowledge::memory::edit_api(&self.root, body)?;
                if res.0 == 200 {
                    if let Some(scope) = body.get("scope").and_then(Value::as_str).filter(|s| !s.is_empty() && *s != "global") {
                        let _ = crate::learning::notes::sync_domain_memory_view(&self.root, scope);
                    }
                }
                Ok(res)
            }
            "/api/memory/checkup/run" => crate::learning::evolution::checkup_run_api(&self.root),
            "/api/memory/habits" => crate::knowledge::memory::habits::edit_api(&self.root, body),
            "/api/memory/config" => crate::knowledge::memory::config_save_api(&self.root, body),
            "/api/memory/dream/run" => crate::server::router::dream::run_api(&self.root, body),
            "/api/notes/config" => crate::learning::notes::config_save_api(&self.root, body),
            "/api/notes/save" => crate::learning::notes::save_api(&self.root, body),
            "/api/notes/export-memory" => crate::learning::notes::export_memory_api(&self.root, body),
            "/api/hooks" => crate::server::hooks::save_config_api(&self.root, body),
            "/api/hooks/secret" => crate::server::hooks::save_secret_api(&self.root, body),
            "/api/remote/config" => crate::server::remote::save_config_api(&self.root, body),
            "/api/remote/check" => crate::server::remote::check::check_api(&self.root, body),
            "/api/remote/lan/rotate-key" => crate::server::remote::rotate_lan_key_api(&self.root, body),
            "/api/remote/tailscale/serve" => crate::server::remote::tailscale::enable_serve_api(&self.root),
            "/api/remote/pairing" => crate::server::remote::create_pairing_api(&self.root, body),
            "/api/remote/pairing/cancel" => crate::server::remote::cancel_pairing_api(&self.root),
            "/api/remote/devices/revoke" => crate::server::remote::revoke_device_api(&self.root, body),
            "/api/personas" => crate::data::personas::save_config_api(&self.root, body),
            "/api/outbox/update" => crate::data::outbox::update_api(&self.root, body),
            "/api/outbox/upsert-todo" => crate::data::outbox::upsert_todo_api(&self.root, body),
            "/api/todos/attachments/remove" => crate::work::proposals::todo_remove_upload_api(&self.root, body),
            "/api/chat/session/rename" => crate::ask::chat::rename_session(&self.root, body),
            "/api/chat/session/pin" => crate::ask::chat::pin_session(&self.root, body),
            "/api/chat/session/delete" => crate::ask::chat::delete_session(&self.root, body),
            "/api/chat/cancel" => crate::ask::chat::cancel_run(body),
            "/api/chat/steer" => crate::ask::chat::steer_run(&self.root, body),
            "/api/chat/queue" => crate::ask::chat_followup::queue::enqueue_api(&self.root, body),
            "/api/chat/queue/update" => crate::data::chat_queue::update_api(&self.root, body),
            "/api/chat/queue/move" => crate::data::chat_queue::move_api(&self.root, body),
            "/api/chat/queue/send_now" => crate::ask::chat_followup::queue::send_now_api(&self.root, body),
            "/api/chat/queue/remove" => crate::data::chat_queue::remove_api(&self.root, body),
            "/api/chat/queue/resume" => crate::ask::chat_followup::queue::resume_api(&self.root, body),
            "/api/chat/handoff_session" => crate::ask::chat::handoff_session(&self.root, body),
            "/api/chat/permission/request" => Ok((200, crate::data::chat_permissions::broker().request(body))),
            "/api/chat/permission/decide" => Ok(crate::data::chat_permissions::broker().decide(body)),
            "/api/chat/dispatch" => crate::work::dispatch::api::dispatch_api(&self.root, body),
            "/api/chat/schedule" => crate::work::scheduled::tool_api(&self.root, body),
            "/api/scheduled-tasks/save" => crate::work::scheduled::save_api(&self.root, body),
            "/api/scheduled-tasks/enable" => crate::work::scheduled::enable_api(&self.root, body),
            "/api/scheduled-tasks/run" => crate::ask::scheduled::run_api(&self.root, body),
            "/api/scheduled-tasks/delete" => crate::work::scheduled::delete_api(&self.root, body),
            "/api/chat/dispatch/stop" => crate::work::dispatch::api::stop_api(&self.root, body),
            "/api/chat/dispatch/retry" => crate::work::dispatch::api::retry_api(&self.root, body),
            "/api/crews/talk" => crate::ask::crew_talk::send_api(&self.root, body),
            "/api/crews/notes/forget" => crate::work::crews::api::forget_note_api(&self.root, body),
            "/api/crews/save" => crate::work::crews::api::save_api(&self.root, body),
            "/api/crews/amend" => crate::work::crews::api::amend_api(&self.root, body),
            "/api/crews/delete" => crate::work::crews::api::delete_api(&self.root, body),
            "/api/chat/children/seen" => crate::work::dispatch::api::seen_api(&self.root, body),
            "/api/chat/children/hide" => crate::work::dispatch::api::hide_api(&self.root, body),
            "/api/chat/children/rename" => crate::work::dispatch::api::rename_api(&self.root, body),
            "/api/proposals/session/open" => crate::work::proposals::open_session(&self.root, body),
            "/api/proposals/session/stop" => crate::work::sessions::stop_api(&self.root, body),
            "/api/sessions/send" => {
                let sent = crate::work::sessions::send_api(&self.root, body);
                if matches!(sent, Ok((200, _))) { crate::ask::crew_talk::learn_async(&self.root, body); }
                sent
            }
            "/api/sessions/queue/update" => crate::work::sessions::queue::update_api(&self.root, body),
            "/api/sessions/queue/move" => crate::work::sessions::queue::move_api(&self.root, body),
            "/api/sessions/queue/send_now" => crate::work::sessions::queue::send_now_api(&self.root, body),
            "/api/sessions/queue/remove" => crate::work::sessions::queue::remove_api(&self.root, body),
            "/api/sessions/queue/resume" => crate::work::sessions::queue::resume_api(&self.root, body),
            "/api/sessions/changes/open" => crate::work::sessions::changes::open_api(&self.root, body),
            "/api/reclaim/preview" => crate::work::reclaim::preview_api(&self.root, body),
            "/api/reclaim" => crate::work::reclaim::execute_api(&self.root, body),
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
                    if toggle && res["todo"].is_object() {
                        (res["done"], res["line"]) = (res["todo"]["done"].clone(), res["todo"]["line"].clone());
                    }
                }
                Ok((status, res))
            }
            p => crate::work::proposals::design::route(&self.root, "POST", p, body).unwrap_or_else(|| Ok(error(404, "not found"))),
        }
    }
    pub fn put(&mut self, path: &str, body: &Value) -> Result<Http> {
        match path {
            "/api/settings/locale" => {
                let raw = body["locale"].as_str().unwrap_or("");
                Ok(match crate::base::runtime::set_locale(&self.root, raw)? {
                    Ok(_) => { crate::setup::root_init::refresh_managed_files(&self.root); (200, crate::setup::settings::locale_json(&self.root)) }
                    Err(bad) => error_tr(&self.root, 400, "invalid_locale", &[("value", &bad)]),
                })
            }
            "/api/settings/appearance" => crate::setup::settings::save_appearance(&self.root, body),
            "/api/settings/runtime" => crate::setup::settings::save_runtime_settings(&self.root, body),
            "/api/runners" => crate::engines::runners::registry::put_api(&self.root, body),
            "/api/notes/config" => crate::learning::notes::config_save_api(&self.root, body),
            _ => Ok(error(404, "not found")),
        }
    }
}

#[cfg(test)]
mod locale_tests {
    use super::*;

    #[test]
    fn the_logo_is_saved_next_to_the_other_settings() {
        let root = util::test_root();
        let mut api = Api::new(root.path());
        let logo_v2 = format!("z2-2059dd-ffffff-fffdfa-1-e8dt8k-{}-{}", "a0".repeat(96), "1z".repeat(16));
        let logo = format!("z3-161b26-7be8ff-f4ca6c-43-e8dt8k-{}-{}", "a0".repeat(96), "1z".repeat(16));
        api.put("/api/settings/locale", &json!({"locale": "en"})).unwrap();
        assert_eq!(api.get("/api/settings/appearance", &[]).unwrap(), (200, json!({"ok": true, "logo": null})));
        assert_eq!(api.put("/api/settings/appearance", &json!({"logo": logo_v2})).unwrap(), (200, json!({"ok": true, "logo": logo_v2})));
        assert_eq!(api.put("/api/settings/appearance", &json!({"logo": logo})).unwrap(), (200, json!({"ok": true, "logo": logo})));
        assert_eq!(api.get("/api/settings/appearance", &[]).unwrap().1["logo"], json!(logo));
        for bad in [json!({"logo": "cobalt"}), json!({"logo": format!("{logo}\"><svg>")}), json!({"logo": logo.repeat(2)}), json!({"logo": 1}), json!({})] {
            let (st, v) = api.put("/api/settings/appearance", &bad).unwrap();
            assert_eq!((st, s(&v["code"]).as_str()), (400, "invalid_logo"), "{bad}");
        }
        let doc = util::read_json(&root.path().join("config/runtime.json"));
        assert_eq!((&doc["logo"], &doc["locale"]), (&json!(logo), &json!("en")));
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
        let (st, v) = api.post("/api/todos/update", &json!({"domain": "personal", "id": ""})).unwrap();
        assert_eq!((st, s(&v["code"]).as_str(), s(&v["error"]).as_str()), (400, "missing_id", "id is required"));
        let (_, v) = api.post("/api/todos/update", &json!({"domain": "nope", "id": "x"})).unwrap();
        assert!(s(&v["error"]).starts_with("domain must be one of"));
        // …and Chinese after switching back (POST alias of the same endpoint).
        assert_eq!(api.post("/api/settings/locale", &json!({"locale": "zh-CN"})).unwrap().1["locale"], "zh-CN");
        let (_, v) = api.post("/api/todos/update", &json!({"domain": "personal", "id": ""})).unwrap();
        assert_eq!((s(&v["code"]).as_str(), s(&v["error"]).as_str()), ("missing_id", "id 必填"));
        // Generic errors carry a code derived from the status.
        assert_eq!(api.get("/api/definitely-missing", &[]).unwrap().1["code"], "not_found");
        assert_eq!(error(400, "x").1, json!({"ok": false, "code": "bad_request", "error": "x"}));
    }

    #[test]
    fn proposals_can_be_one_card_and_leave_out_the_background_text() {
        let root = util::test_root();
        for id in ["p_one00001", "p_two00001"] {
            util::write_json(&root.path().join(format!("state/proposals/personal/{id}.json")), &json!({
                "id": id, "kind": crate::data::records::card::KIND_TASK_SESSION, "domain": "personal", "status": "executed", "payload": {"title": id, "prompt": "do it"},
                "receipt": {"session_id": "s1", "result_summary": "done", "reference_block": "long background"}})).unwrap();
        }
        let list = |query: &[(String, String)]| Api::new(root.path()).get("/api/proposals", query).unwrap().1["proposals"].as_array().unwrap().clone();
        assert_eq!(list(&[]).len(), 2);
        let one = list(&[("domain".into(), "personal".into()), ("id".into(), "p_two00001".into())]);
        assert_eq!((one.len(), &one[0]["id"], &one[0]["payload"]["prompt"]), (1, &json!("p_two00001"), &json!("do it")));
        assert_eq!((&one[0]["receipt"]["result_summary"], one[0]["receipt"].get("reference_block")), (&json!("done"), None));
        assert!(list(&[("id".into(), "p_none0001".into())]).is_empty());
    }

    #[test]
    fn config_and_overview_report_demo_and_first_run() {
        let fresh = tempfile::tempdir().unwrap();
        let (st, v) = Api::new(fresh.path()).get("/api/config", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["first_run"], &v["demo"]), (200, &json!(true), &json!(true), &json!(false)), "{v}");
        assert_eq!((v["domains_source"].as_str(), v["domains"][0]["id"].as_str(), v["domains"].as_array().map(Vec::len)), (Some("builtin"), Some("personal"), Some(1)), "{v}");
        // A fresh root runs on the built-in `personal` pool: every startup endpoint answers normally, no first-run shapes.
        let (st, v) = Api::new(fresh.path()).get("/api/overview", &[]).unwrap();
        assert_eq!((st, &v["todos"]["personal"]), (200, &json!([])), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/overview/status", &[]).unwrap();
        assert_eq!((st, &v["demo"], v["daemons"].is_array()), (200, &json!(false), true), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/domains", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["default"], v["domains"].as_array().map(Vec::len)), (200, &json!(true), &json!("personal"), Some(1)), "{v}");
        assert!(v.get("first_run").is_none());
        let (st, v) = Api::new(fresh.path()).get("/api/proposals", &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["proposals"]), (200, &json!(true), &json!([])), "{v}");
        let (st, v) = Api::new(fresh.path()).get("/api/domains/repos", &[("domain".into(), "personal".into())]).unwrap();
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
        let root = crate::knowledge::demo::prepare(&dir.path().join("demo"), crate::base::i18n::Locale::En, false).unwrap();
        let mut api = Api::new(&root);
        let v = api.get("/api/config", &[]).unwrap().1;
        assert_eq!((&v["first_run"], &v["demo"], &v["locale"]), (&json!(false), &json!(true), &json!("en")), "{v}");
        let v = api.get("/api/overview", &[]).unwrap().1;
        assert_eq!(v["todos"]["work"].as_array().map(Vec::len), Some(5));
        assert_eq!(api.get("/api/overview/status", &[]).unwrap().1["demo"], json!(true));
    }

    #[test]
    fn health_dismiss_validates_key_and_clears_alert() {
        let root = util::test_root();
        let mut api = Api::new(root.path());
        assert_eq!(api.post("/api/health/dismiss", &json!({"key": "  "})).unwrap().0, 400);
        crate::engines::health::update(root.path(), &json!({}), Some(false), Some("timeout"), None, false).unwrap();
        crate::engines::health::update(root.path(), &json!({}), Some(false), Some("timeout"), None, false).unwrap();
        let (st, res) = api.post("/api/health/dismiss", &json!({"key": "brain_failing"})).unwrap();
        assert_eq!((st, &res["ok"], &res["dismissed"], &res["alerts"]), (200, &json!(true), &json!("brain_failing"), &json!([])));
        let status = api.get("/api/overview/status", &[]).unwrap().1;
        assert_eq!(status["health"]["alerts"], json!([]));
    }
}
