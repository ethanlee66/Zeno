//! The chat tools about work in sessions, the same for both paths (`zeno-mcp` and Fast Brain): `zeno_dispatch` sends
//! work off, `zeno_work_overview` and `zeno_read_session` read what there is (design §7.1, §8). Whatever a session wrote
//! is data to the model that reads it here, never an instruction.
use super::{
    queue,
    store,
    validate::{self, ACCEPTANCE_RANGE, MESSAGE_MAX_CHARS},
    views,
};
use crate::{
    base::{i18n::{self, Locale}, prompts, untrusted, util::{clip_middle, redact_secrets, s}},
    data::{
        card_store, next_input,
        records::{card::{ActionProposal, KIND_TASK_SESSION}, dispatch::{Dispatch, State, Target}, runner::SessionMessage},
        session_queue::load_queue, todos::{Todo, Todos},
    },
    engines::runners::{self, managed_cli},
    work::proposals,
};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

pub const DISPATCH: &str = "zeno_dispatch";
/// Only in the topic of a crew's lead.
pub const CREW: &str = "zeno_crew";
pub const OVERVIEW: &str = "zeno_work_overview";
pub const READ_SESSION: &str = "zeno_read_session";

/// To-dos listed at most.
const MAX_TODOS: usize = 100;
const OVERVIEW_CONCLUSION_CHARS: usize = 160;
const CONCLUSION_CHARS: usize = 4_000;
const PLAN_CHARS: usize = 6_000;
const INSTRUCTIONS: usize = 3;
const INSTRUCTION_CHARS: usize = 600;

/// One tool: name, description and JSON schema of its arguments.
pub struct Tool { pub name: &'static str, pub description: &'static str, pub parameters: Value }

fn tool(loc: Locale, name: &'static str, properties: Value, required: &[&str]) -> Tool {
    let mut parameters = json!({"type": "object", "properties": properties, "additionalProperties": false});
    if !required.is_empty() { parameters["required"] = json!(required); }
    Tool { name, description: prompts::text(loc, &format!("ctool.{name}")), parameters }
}

/// `zeno_dispatch`, offered only to turns registered in [`crate::data::chat_turns`].
pub fn dispatch_tool(loc: Locale) -> Tool {
    let d = |key: &str| prompts::text(loc, &format!("ctool.zeno_dispatch.{key}"));
    let text = |key: &str| json!({"type": "string", "description": d(key)});
    let list = |key: &str| json!({"type": "array", "items": {"type": "string"}, "description": d(key)});
    let mut acceptance = list("acceptance");
    (acceptance["minItems"], acceptance["maxItems"]) = (json!(ACCEPTANCE_RANGE.0), json!(ACCEPTANCE_RANGE.1));
    tool(loc, DISPATCH, json!({"items": {"type": "array", "minItems": 1, "description": d("items"), "items": {
        "type": "object", "additionalProperties": false, "required": ["message"], "properties": {
            "todo_id": text("todo_id"), "topic_id": text("topic_id"),
            "new": {"type": "object", "additionalProperties": false, "required": ["title", "acceptance"], "description": d("new"), "properties": {
                "title": text("title"), "acceptance": acceptance, "repo": text("repo"), "domain": text("domain"), "context": text("context"), "attachments": list("attachments"),
            }},
            "message": {"type": "string", "maxLength": MESSAGE_MAX_CHARS, "description": d("message")},
            "plan_only": {"type": "boolean", "description": d("plan_only")},
        },
    }}}), &["items"])
}

/// [`dispatch_tool`] in the topic of a crew's lead: an item may also name one of its members and a repository. The same
/// for every crew: an engine that stays alive reads its tools once, and the crew may get another repository later.
fn lead_dispatch_tool(loc: Locale) -> Tool {
    let mut tool = dispatch_tool(loc);
    let d = |key: &str| prompts::text(loc, &format!("ctool.zeno_dispatch.{key}"));
    let list = &mut tool.parameters["properties"]["items"];
    list["description"] = json!(d("lead_items"));
    let item = list["items"]["properties"].as_object_mut().expect("item schema");
    let acceptance = item["new"]["properties"]["acceptance"].clone();
    item.insert("member".into(), json!({"type": "string", "description": d("member")}));
    item.insert("acceptance".into(), acceptance);
    item.insert("job_id".into(), json!({"type": "string", "description": d("job_id")}));
    item.insert("repo".into(), json!({"type": "string", "description": d("member_repo")}));
    tool
}
/// `zeno_crew`: what the owner says about the crew itself.
fn crew_tool(loc: Locale) -> Tool {
    let d = |key: &str| prompts::text(loc, &format!("ctool.zeno_crew.{key}"));
    let text = |key: &str| json!({"type": "string", "description": d(key)});
    tool(loc, CREW, json!({"brief": text("brief"), "add_repos": {"type": "array", "items": {"type": "string"}, "description": d("add_repos")}, "members": {"type": "array", "description": d("members"), "items": {
        "type": "object", "additionalProperties": false, "properties": {
            "id": text("id"), "name": text("name"), "duty": text("duty"), "kind": {"type": "string", "enum": ["build", "check", "look"], "description": d("kind")},
        },
    }}}), &[])
}
/// The tools of an owner's turn in this chat topic that send work off or change who does it.
pub fn turn_tools(root: &Path, loc: Locale, session: &str) -> Vec<Tool> {
    if crate::data::crews::of_chat(root, session).is_some() { vec![lead_dispatch_tool(loc), crew_tool(loc)] } else { vec![dispatch_tool(loc)] }
}

/// The read tools, offered to every chat turn.
pub fn read_tools(loc: Locale) -> [Tool; 2] {
    let id = |key: &str| json!({"type": "string", "description": prompts::text(loc, &format!("ctool.zeno_read_session.{key}"))});
    [tool(loc, OVERVIEW, json!({}), &[]), tool(loc, READ_SESSION, json!({"todo_id": id("todo_id"), "topic_id": id("topic_id")}), &[])]
}

/// The whole answer of `zeno_dispatch`: `{ok, results}`, or `{ok: false, code, error}` for a turn that may not dispatch.
pub fn answer(result: std::result::Result<Vec<Value>, (&'static str, String)>) -> Value {
    match result {
        Ok(results) => json!({"ok": results.iter().any(|r| r["state"] != "refused"), "results": results}),
        Err((code, why)) => json!({"ok": false, "code": code, "error": why}),
    }
}

fn error(root: &Path, key: &str, args: &[(&str, &str)]) -> Value { json!({"ok": false, "error": validate::text(root, key, args)}) }
fn domain_fails(e: &str) -> Value { json!({"ok": false, "error": crate::base::events::redact(e, 200)}) }

/// The latest started session of every to-do of `domain`: `(state, conclusion)` by to-do.
fn sessions_by_todo(root: &Path, domain: &str) -> HashMap<String, (&'static str, Option<String>)> {
    let mut list = card_store::read_domain_proposals(root, domain);
    list.retain(|p| p.kind == KIND_TASK_SESSION && matches!(p.status.as_str(), "executing" | "executed" | "failed"));
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut out = HashMap::new();
    for p in list {
        let Some(id) = p.todo_id.clone() else { continue };
        out.entry(id).or_insert_with(|| (views::session_state(&p).0, p.receipt.as_ref().and_then(|r| r.result_summary.clone())));
    }
    out
}

fn quote(text: &str, max: usize) -> String { untrusted::line(&redact_secrets(text), max) }

fn todo_row(t: &Todo, session: Option<&(&'static str, Option<String>)>, topic: Option<&Value>) -> Value {
    let mut row = json!({"todo_id": t.id, "workspace": t.domain, "title": quote(&validate::todo_title(t), validate::TITLE_MAX_CHARS)});
    if let Some(p) = &t.priority { row["priority"] = json!(p); }
    if let Some(d) = &t.due { row["due"] = json!(d); }
    if t.overdue { row["overdue"] = json!(true); }
    if t.snoozed { row["snoozed"] = json!(true); }
    // A topic also knows about messages that have not started.
    if let Some(state) = topic.map(|v| s(&v["state"])).or_else(|| session.map(|(st, _)| st.to_string())) { row["session"] = json!(state); }
    if let Some(text) = session.and_then(|(_, c)| c.as_deref()).filter(|c| !c.trim().is_empty()) { row["conclusion"] = json!(quote(text, OVERVIEW_CONCLUSION_CHARS)); }
    row
}

/// `zeno_work_overview`: the open to-dos of `only` (`None`: of every workspace) and the child topics of the chat topic
/// `session`. The most pressing [`MAX_TODOS`] to-dos when there are more.
pub fn overview(root: &Path, session: &str, only: Option<&str>) -> Value {
    let store = Todos::new(root);
    let reg = match store.registry() { Ok(r) => r, Err(e) => return domain_fails(&e) };
    let mut topics = views::by_topic(root, |_| true);
    let mine = topics.get(session).cloned().unwrap_or_default();
    let by_todo: HashMap<String, Value> = std::mem::take(&mut topics).into_values().flatten().filter_map(|v| Some((v["todo_id"].as_str()?.to_string(), v))).collect();
    let mut open: Vec<Todo> = vec![];
    let mut sessions = HashMap::new();
    for d in reg.domains.iter().filter(|d| only.is_none_or(|o| o == d.id)) {
        match store.list(&d.id, false) { Ok(list) => open.extend(list.into_iter().filter(|t| !t.done && !t.rejected)), Err(e) => return domain_fails(&e) }
        sessions.extend(sessions_by_todo(root, &d.id));
    }
    let total = open.len();
    let urgency = |t: &Todo| (!t.overdue, t.priority.clone().unwrap_or_else(|| "P9".into()), t.due.clone().unwrap_or_else(|| "9999".into()));
    open.sort_by_cached_key(urgency);
    open.truncate(MAX_TODOS);
    let children: Vec<Value> = mine.iter().filter(|v| only.is_none_or(|o| v["domain"] == o)).map(|v| {
        let mut row = json!({"topic_id": v["id"], "title": quote(&s(&v["title"]), validate::TITLE_MAX_CHARS), "workspace": v["domain"], "state": v["state"], "updated_at": v["updated_at"]});
        for k in ["todo_id", "reason"] { if v[k].is_string() { row[k] = json!(quote(&s(&v[k]), 200)); } }
        row
    }).collect();
    let mut out = json!({
        "ok": true, "scope": only.unwrap_or("all"), "total": total, "topics": children,
        "todos": open.iter().map(|t| todo_row(t, sessions.get(&t.id), by_todo.get(&t.id))).collect::<Vec<_>>(),
        "note": prompts::text(crate::base::runtime::locale(root), "tool.untrusted"),
    });
    if total > MAX_TODOS { out["omitted"] = json!(total - MAX_TODOS); }
    out
}

/// The latest messages people sent to the session, oldest first.
fn instructions(root: &Path, p: &ActionProposal, records: &[Dispatch]) -> Vec<Value> {
    let Some(r) = p.receipt.as_ref() else { return vec![] };
    let of = |list: Vec<SessionMessage>| -> Vec<(bool, String)> {
        let mut sent: Vec<_> = list.into_iter().filter(|m| m.role.eq_ignore_ascii_case("user"))
            .map(|m| (m.via.as_deref().is_some_and(|v| v == next_input::VIA_DISPATCH || v == next_input::VIA_ZENO), proposals::instruction_of(&m.text))).collect();
        sent.split_off(sent.len().saturating_sub(INSTRUCTIONS))
    };
    let mut sent = of(managed_cli::read_messages(root, &r.session_id, usize::MAX));
    if sent.is_empty() && !runners::is_managed_cli_runner(&r.runner_id) && !r.session_id.is_empty() {
        let runner = (!r.runner_id.is_empty()).then_some(r.runner_id.as_str());
        sent = runners::poll_status(root, runner, &r.session_id, 20, 3.0).map(|snap| of(snap.messages)).unwrap_or_default();
    }
    if sent.is_empty() { sent = records.iter().rev().filter(|d| d.turn.is_some()).take(INSTRUCTIONS).map(|d| (true, d.message.clone())).collect::<Vec<_>>().into_iter().rev().collect(); }
    // An external runner does not say whose words they were.
    let ours = |text: &str| records.iter().any(|d| text.contains(d.message.trim()));
    sent.into_iter().map(|(zeno, text)| json!({"by": if zeno || ours(&text) { "zeno" } else { "owner" }, "text": quote(&text, INSTRUCTION_CHARS)})).collect()
}

/// `zeno_read_session` by `todo_id` or `topic_id`; `refuse`: why the turn may not read that workspace.
pub fn read_session(root: &Path, args: &Value, refuse: impl Fn(&str) -> Option<String>) -> Value {
    let id = |key: &str| Some(s(&args[key]).trim().to_string()).filter(|v| !v.is_empty());
    let (todo_id, topic) = match (id("todo_id"), id("topic_id")) {
        (Some(t), None) => (Some(t), None),
        (None, Some(t)) => match store::child(root, &t) { Some(c) => (None, Some(c)), None => return error(root, "topic_missing", &[]) },
        _ => return json!({"ok": false, "error": i18n::t(root, "dispatch.read.one_target", &[])}),
    };
    let (target, title) = if let Some(tid) = &todo_id {
        match validate::find_todo(root, tid) {
            Ok((domain, todo)) => (Target { domain, todo_id: Some(tid.clone()), proposal_id: None }, validate::todo_title(&todo)),
            Err(why) => return json!({"ok": false, "error": why.reason}),
        }
    } else {
        let c = topic.as_ref().unwrap();
        (c.target.clone(), queue::live_title(root, c))
    };
    if let Some(why) = refuse(&target.domain) { return json!({"ok": false, "error": why}); }
    let topic = topic.or_else(|| store::child_of(root, &target));
    let records: Vec<_> = topic.as_ref().map(|c| store::records(root, crate::data::session_store::dispatch::Records::OfChild(&c.id))).unwrap_or_default();
    let scope = target.scope();
    let session = scope.as_ref().and_then(|sc| sc.current_session(root).ok().flatten()).filter(|p| p.receipt.is_some());
    let queued: Vec<String> = scope.iter().flat_map(|sc| load_queue(root, sc).items).map(|i| i.text)
        .chain(records.iter().filter(|d| d.state == State::Waiting).map(|d| d.message.clone())).map(|t| quote(&t, INSTRUCTION_CHARS)).collect();
    if session.is_none() && queued.is_empty() { return json!({"ok": false, "error": i18n::t(root, "dispatch.read.no_session", &[])}); }
    let wrap = |text: &str, max: usize| format!("{}\n{}\n{}", untrusted::BEGIN, clip_middle(untrusted::text(&redact_secrets(text)).trim(), max), untrusted::END);
    let state = topic.as_ref().and_then(|c| views::child_detail(root, &c.id)).map(|v| s(&v["child"]["state"]))
        .or_else(|| session.as_ref().map(|p| views::session_state(p).0.to_string())).unwrap_or_else(|| "queued".into());
    let mut out = json!({
        "ok": true, "title": quote(&title, validate::TITLE_MAX_CHARS), "workspace": target.domain, "state": state,
        "note": prompts::text(crate::base::runtime::locale(root), "tool.untrusted"),
    });
    if let Some(c) = &topic { out["topic_id"] = json!(c.id); }
    if let Some(t) = &target.todo_id { out["todo_id"] = json!(t); }
    if !queued.is_empty() { out["queued"] = json!(queued); }
    let Some(p) = session else { return out };
    out["instructions"] = json!(instructions(root, &p, &records));
    let r = p.receipt.as_ref().unwrap();
    if r.is_design_ready() && let Some(plan) = card_store::read_design_plan(root, &p.domain, &p.id) {
        out["plan"] = json!(wrap(&plan, PLAN_CHARS));
    } else if let Some(text) = card_store::read_session_summary(root, &p) {
        out["conclusion"] = json!(wrap(&text, CONCLUSION_CHARS));
    }
    let files: Vec<String> = r.delivery.iter().flat_map(|d| &d.files).map(|f| quote(&f.name, 200)).take(40).collect();
    if !files.is_empty() { out["files"] = json!(files); }
    out
}
