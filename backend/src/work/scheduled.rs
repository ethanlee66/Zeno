//! What the owner does with scheduled tasks (`crate::data::scheduled_tasks`): the console's endpoints, and the chat tool
//! `zeno_schedule` for both paths (`zeno-mcp` and Fast Brain). Only an owner's chat turn may use the tool, and a
//! scheduled run only to look: no run can plant another. `crate::ask::scheduled` carries the tasks out.
use crate::{
    base::{http::{Http, error, error_code, error_tr}, i18n::{self, Locale}, prompts, tz, util::{self, Result, clip, redact_secrets, s}},
    data::{
        chat_log, chat_turns, mcp_binding,
        records::chat::{EnginePref, SCHEDULE_CHANNEL},
        scheduled_tasks::{self as store, Repeat, RunState, ScheduledTask, next_after},
        todos::Todos,
    },
    work::dispatch::tools::Tool,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
};

pub const SCHEDULE: &str = "zeno_schedule";
pub const TITLE_MAX_CHARS: usize = 60;
pub const PROMPT_MAX_CHARS: usize = 20_000;
/// How much of a prompt the chat tool shows.
const TOOL_PROMPT_CHARS: usize = 1_000;

type Done<T> = std::result::Result<T, Http>;
fn refused<T>(root: &Path, status: u16, code: &str, args: &[(&str, &str)]) -> Done<T> { Err(error_tr(root, status, code, args)) }
fn broken(e: String) -> Http { error(500, e) }
fn missing(root: &Path) -> Http { error_code(404, "not_found", i18n::t(root, "schedule.not_found", &[])) }
fn id_of(body: &Value) -> String { s(&body["id"]).trim().to_string() }

fn in_flight() -> MutexGuard<'static, HashSet<(PathBuf, String)>> {
    static IDS: LazyLock<Mutex<HashSet<(PathBuf, String)>>> = LazyLock::new(Default::default);
    IDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A task is being run by this process: taken before its turn starts, gone however that ends.
pub(crate) struct InFlight((PathBuf, String));
impl InFlight {
    pub(crate) fn claim(root: &Path, id: &str) -> Option<Self> {
        let key = (root.to_path_buf(), id.to_string());
        let free = in_flight().insert(key.clone());
        // Made only when it is ours: dropping one takes the mark away.
        free.then(|| Self(key))
    }
}
impl Drop for InFlight { fn drop(&mut self) { in_flight().remove(&self.0); } }

fn running(root: &Path, t: &ScheduledTask) -> bool {
    t.last_run.as_ref().is_some_and(|r| r.state == RunState::Running) || in_flight().contains(&(root.to_path_buf(), t.id.clone()))
}

fn view(root: &Path, t: &ScheduledTask) -> Value {
    let mut doc = json!(t);
    (doc["has_topic"], doc["running"]) = (json!(chat_log::session_exists(root, &t.session_id)), json!(running(root, t)));
    doc
}
pub(crate) fn answer(root: &Path, t: &ScheduledTask) -> Http { (200, json!({"ok": true, "task": view(root, t)})) }

/// Enabled ones by their next run, then the others, the last changed first.
fn sorted(root: &Path) -> Result<Vec<ScheduledTask>> {
    let mut tasks = store::list(root)?;
    tasks.sort_by(|a, b| b.enabled.cmp(&a.enabled).then_with(|| if a.enabled { a.next_at.cmp(&b.next_at) } else { b.updated_at.cmp(&a.updated_at) }));
    Ok(tasks)
}

pub(crate) fn find(root: &Path, body: &Value) -> Done<ScheduledTask> {
    let id = id_of(body);
    store::list(root).map_err(broken)?.into_iter().find(|t| t.id == id).ok_or_else(|| missing(root))
}

/// The time of the next run of a task that is switched on now.
fn plan(root: &Path, repeat: &Repeat, now: DateTime<Utc>) -> Done<DateTime<chrono::FixedOffset>> {
    next_after(root, repeat, now, now).map_or_else(|| refused(root, 400, "schedule_past", &[("now", &tz::home_clock(root, now))]), Ok)
}

fn domain_of(root: &Path, raw: &str) -> Done<String> {
    if matches!(raw, "" | "all") { return Ok("all".into()); }
    let todos = Todos::new(root);
    if let Some(id) = todos.lookup(raw).map_err(broken)? { return Ok(id); }
    let ids: Vec<String> = std::iter::once("all".into()).chain(todos.registry().map_err(broken)?.domains.iter().map(|d| d.id.clone())).collect();
    refused(root, 400, "invalid_domain", &[("choices", &ids.join(" / "))])
}

fn engine_of(root: &Path, raw: &Value) -> Done<Option<EnginePref>> {
    if raw.is_null() { return Ok(None); }
    match serde_json::from_value::<EnginePref>(raw.clone()) {
        Ok(p) if matches!(p.engine.as_str(), "local_cli" | "fast_brain") => Ok(Some(p)),
        _ => refused(root, 400, "schedule_engine", &[]),
    }
}

/// Creates a task, or changes the one of `body["id"]`: a field that is missing stays as it is.
fn save(root: &Path, body: &Value, now: DateTime<Utc>) -> Done<ScheduledTask> {
    let id = id_of(body);
    store::update(root, |tasks| -> Done<ScheduledTask> {
        let at = tasks.iter().position(|t| t.id == id);
        let old = at.map(|i| tasks[i].clone());
        if old.is_none() && !id.is_empty() { return Err(missing(root)); }
        let given = |key: &str| body.get(key).filter(|v| !v.is_null());

        let prompt = match (given("prompt"), &old) { (None, Some(t)) => t.prompt.clone(), (v, _) => redact_secrets(&v.map(s).unwrap_or_default()) };
        if prompt.is_empty() || prompt.chars().count() > PROMPT_MAX_CHARS { return refused(root, 400, "schedule_prompt", &[("max", &PROMPT_MAX_CHARS.to_string())]); }
        let mut title = match (given("title"), &old) { (None, Some(t)) => t.title.clone(), (v, _) => redact_secrets(&util::clean(&v.map(s).unwrap_or_default())) };
        if title.is_empty() { title = clip(&util::clean(prompt.lines().next().unwrap_or_default()), TITLE_MAX_CHARS - 1); }
        if title.chars().count() > TITLE_MAX_CHARS { return refused(root, 400, "schedule_title", &[("max", &TITLE_MAX_CHARS.to_string())]); }
        let domain = match (given("domain"), &old) { (None, Some(t)) => t.domain.clone(), (v, _) => domain_of(root, v.map(s).unwrap_or_default().trim())? };
        // A topic keeps the workspace it was started in; the first run stores it only at its end.
        if old.as_ref().is_some_and(|t| t.domain != domain && (running(root, t) || chat_log::session_exists(root, &t.session_id))) { return refused(root, 400, "schedule_domain_fixed", &[]); }
        let repeat = match (given("repeat"), &old) {
            (None, Some(t)) => t.repeat.clone(),
            (v, _) => match v.and_then(|v| serde_json::from_value::<Repeat>(v.clone()).ok()).filter(Repeat::valid) {
                Some(r) => r,
                None => return refused(root, 400, "schedule_repeat", &[]),
            },
        };
        let engine = match (body.get("engine"), &old) { (None, Some(t)) => t.engine.clone(), (v, _) => engine_of(root, v.unwrap_or(&Value::Null))? };
        let enabled = body["enabled"].as_bool().unwrap_or_else(|| old.as_ref().is_none_or(|t| t.enabled));
        let next_at = match &old {
            Some(t) if t.repeat == repeat && t.enabled == enabled => t.next_at,
            _ if enabled => Some(plan(root, &repeat, now)?),
            _ => None,
        };

        let stamp = util::iso_now();
        let task = match old {
            Some(t) => ScheduledTask { title, prompt, domain, repeat, engine, enabled, next_at, updated_at: stamp, ..t },
            None => {
                let token = mcp_binding::new_run_token().map_err(broken)?;
                ScheduledTask {
                    id: format!("st_{}", &token[..12]), session_id: format!("s_{}", &token[12..24]), title, prompt, domain, repeat, engine, enabled,
                    next_at, last_run: None, created_at: stamp.clone(), updated_at: stamp,
                }
            }
        };
        match at { Some(i) => tasks[i] = task.clone(), None => tasks.push(task.clone()) }
        Ok(task)
    }).map_err(broken)?
}

/// The topic stays: it is the owner's conversation.
fn delete(root: &Path, body: &Value) -> Done<ScheduledTask> {
    let id = id_of(body);
    store::update(root, |tasks| tasks.iter().position(|t| t.id == id).map(|i| tasks.remove(i))).map_err(broken)?.ok_or_else(|| missing(root))
}

/// `GET /api/scheduled-tasks` → `{ok, tasks}`.
pub fn list_api(root: &Path) -> Result<Http> {
    Ok((200, json!({"ok": true, "tasks": sorted(root)?.iter().map(|t| view(root, t)).collect::<Vec<_>>()})))
}

/// `POST /api/scheduled-tasks/save {id?, title?, prompt, domain?, repeat, engine?, enabled?}` → `{ok, task}`.
pub fn save_api(root: &Path, body: &Value) -> Result<Http> { Ok(save(root, body, Utc::now()).map_or_else(|e| e, |t| answer(root, &t))) }

/// `POST /api/scheduled-tasks/enable {id, enabled}` → `{ok, task}`.
pub fn enable_api(root: &Path, body: &Value) -> Result<Http> {
    if id_of(body).is_empty() { return Ok(missing(root)); }
    save_api(root, &json!({"id": body["id"], "enabled": body["enabled"] == true}))
}

/// `POST /api/scheduled-tasks/delete {id}` → `{ok}`.
pub fn delete_api(root: &Path, body: &Value) -> Result<Http> { Ok(delete(root, body).map_or_else(|e| e, |_| (200, json!({"ok": true})))) }

// ---------------------------------------------------------------------------
// Chat tool
// ---------------------------------------------------------------------------

/// `zeno_schedule`, offered only to turns registered in [`crate::data::chat_turns`], like `zeno_dispatch`.
pub fn tool(loc: Locale) -> Tool {
    let d = |key: &str| prompts::text(loc, &format!("ctool.zeno_schedule.{key}"));
    let text = |key: &str| json!({"type": "string", "description": d(key)});
    Tool { name: SCHEDULE, description: prompts::text(loc, "ctool.zeno_schedule"), parameters: json!({
        "type": "object", "additionalProperties": false, "required": ["action"], "properties": {
            "action": {"type": "string", "enum": ["list", "create", "update", "delete"], "description": d("action")},
            "id": text("id"), "title": {"type": "string", "maxLength": TITLE_MAX_CHARS, "description": d("title")},
            "prompt": {"type": "string", "maxLength": PROMPT_MAX_CHARS, "description": d("prompt")}, "domain": text("domain"),
            "repeat": {"type": "object", "additionalProperties": false, "required": ["kind"], "description": d("repeat"), "properties": {
                "kind": {"type": "string", "enum": ["once", "weekly", "monthly", "interval"]},
                "at": text("at"), "time": text("time"),
                "days": {"type": "array", "items": {"type": "integer", "minimum": 1, "maximum": 7}, "description": d("days")},
                "day": {"type": "integer", "minimum": 1, "maximum": 31, "description": d("day")},
                "minutes": {"type": "integer", "minimum": store::INTERVAL_MINUTES.start(), "maximum": store::INTERVAL_MINUTES.end(), "description": d("minutes")},
            }},
            "enabled": {"type": "boolean", "description": d("enabled")},
        },
    }) }
}

fn row(t: &ScheduledTask) -> Value {
    let mut doc = json!(t);
    if let Some(o) = doc.as_object_mut() { o.retain(|k, _| matches!(k.as_str(), "id" | "title" | "domain" | "repeat" | "next_at" | "enabled" | "last_run")); }
    doc["prompt"] = json!(clip(&t.prompt, TOOL_PROMPT_CHARS));
    doc
}

fn refusal((_, doc): Http) -> Value { doc }
/// The answer for a turn that may not use the tool.
pub fn unknown_run(root: &Path) -> Value { refusal(error_code(400, "unknown_run", i18n::t(root, "schedule.unknown_run", &[]))) }

/// The whole answer of `zeno_schedule` for the registered turn `nonce`: `{ok, now, task | tasks}` or `{ok: false, code, error}`.
pub fn run_tool(root: &Path, nonce: &str, args: &Value) -> Value {
    let Some(turn) = chat_turns::binding(nonce) else { return unknown_run(root) };
    if turn.crew.as_ref().is_some_and(|c| c.auto) { return unknown_run(root); }
    let action = s(&args["action"]);
    let now = tz::home_clock(root, Utc::now());
    if action == "list" {
        return match sorted(root) {
            Ok(tasks) => json!({"ok": true, "now": now, "tasks": tasks.iter().map(row).collect::<Vec<_>>()}),
            Err(e) => refusal(broken(e)),
        };
    }
    if turn.origin == SCHEDULE_CHANNEL { return refusal(error_code(400, "list_only", i18n::t(root, "schedule.list_only", &[]))); }
    let mut body = args.clone();
    let done = match action.as_str() {
        "create" => {
            body["id"] = Value::Null;
            if s(&args["domain"]).trim().is_empty() { body["domain"] = json!(turn.domain); }
            save(root, &body, Utc::now())
        }
        "update" if !id_of(args).is_empty() => save(root, &body, Utc::now()),
        "update" => Err(missing(root)),
        "delete" => delete(root, args),
        _ => Err(error_code(400, "invalid_action", i18n::t(root, "schedule.action", &[]))),
    };
    match done {
        Ok(t) => {
            chat_log::record_chat_action(root, &turn.session_id, &t.domain, &t.id, &t.title, &format!("schedule_{action}"), SCHEDULE);
            json!({"ok": true, "now": now, "task": row(&t)})
        }
        Err(e) => refusal(e),
    }
}

/// `POST /api/chat/schedule {nonce, …arguments}` (loopback only, from the turn's `zeno-mcp`).
pub fn tool_api(root: &Path, body: &Value) -> Result<Http> {
    let mut args = body.clone();
    let nonce = args.as_object_mut().and_then(|o| o.remove("nonce")).map(|v| s(&v)).unwrap_or_default();
    let out = run_tool(root, nonce.trim(), &args);
    Ok((if out["ok"] == true { 200 } else { 400 }, out))
}

#[cfg(test)]
mod tests;
