//! Unified mode-less `AgentSession` runtime facade (`docs/design/unified-agent-sessions.md`).
//!
//! Bridges Todo Workbench sessions onto pluggable `TaskRunner` adapters (`agy`, `codex`, `claude`,
//! `opencode`, `fast`, `external:*`) with:
//! - per-todo serialized dispatch locking (`queue::dispatch_lock`);
//! - persistent server-side FIFO turn queuing (`Enter` queues while running; `interrupt: true` / `⌘+Enter`
//!   stops the active turn and sends immediately);
//! - zero-overhead automatic continuation when a managed CLI worker or external runner finishes a turn.
pub mod changes;
pub mod queue;
mod rewind;
pub mod steer;

use crate::{
    http::Http,
    artifacts, dispatch, next_input,
    projects,
    proposals::{self, ActionProposal, Speaker},
    runners::managed_cli::ManagedSessionMeta,
    todo_card,
    todos::Todos,
    util::{self, Result, s},
};
use serde_json::{Value, json};
use std::path::Path;

/// What messages are serialized and queued by: a to-do (whichever session runs it now), or a session without a to-do.
/// A session linked to a to-do always resolves to the to-do, so both ways in share one queue.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Todo { domain: String, todo_id: String },
    Session { domain: String, proposal_id: String },
}

/// Who sends a message. The HTTP API only ever sends as the owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin<'a> {
    Owner,
    /// The dispatch record (`crate::dispatch`) whose message this is. It never interrupts a running turn.
    Dispatch(&'a str),
}

impl Scope {
    pub fn todo(domain: &str, todo_id: &str) -> Self { Self::Todo { domain: domain.into(), todo_id: todo_id.into() } }
    pub fn session(domain: &str, proposal_id: &str) -> Self { Self::Session { domain: domain.into(), proposal_id: proposal_id.into() } }

    /// The scope of an existing session.
    pub fn of(p: &ActionProposal) -> Self {
        match p.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(tid) => Self::todo(&p.domain, tid),
            None => Self::session(&p.domain, &p.id),
        }
    }

    pub fn domain(&self) -> &str { match self { Self::Todo { domain, .. } | Self::Session { domain, .. } => domain } }
    pub fn todo_id(&self) -> Option<&str> { match self { Self::Todo { todo_id, .. } => Some(todo_id), _ => None } }
    pub fn proposal_id(&self) -> Option<&str> { match self { Self::Session { proposal_id, .. } => Some(proposal_id), _ => None } }

    /// File name of the scope's queue and locks; `None` for ids that do not belong in a path.
    pub(crate) fn stem(&self) -> Option<String> {
        if !util::valid_store_id(self.domain()) { return None; }
        match self {
            Self::Todo { domain, todo_id } => artifacts::valid_todo_id(todo_id).then(|| format!("todo__{domain}__{todo_id}")),
            Self::Session { domain, proposal_id } => proposals::valid_proposal_id(proposal_id).then(|| format!("session__{domain}__{proposal_id}")),
        }
    }

    /// `(kind, domain, id)` of a [`Scope::stem`], also when more follows (a file extension).
    pub(crate) fn split_stem(name: &str) -> Option<(&str, &str, &str)> {
        let (kind, rest) = name.split_once("__").filter(|(k, _)| matches!(*k, "todo" | "session"))?;
        rest.split_once("__").map(|(domain, id)| (kind, domain, id))
    }

    /// The scope a request names. `todo_id` wins: the console also sends the session it shows.
    pub fn resolve(root: &Path, domain: &str, todo_id: &str, proposal_id: &str) -> Result<std::result::Result<Self, Http>> {
        let store = Todos::new(root);
        let Some(domain) = store.lookup(domain.trim())? else {
            return Ok(Err(crate::http::error(400, "domain 必须为单一明确域")));
        };
        let (todo_id, proposal_id) = (todo_id.trim(), proposal_id.trim());
        if todo_id.is_empty() && !proposal_id.is_empty() {
            if !proposals::valid_proposal_id(proposal_id) { return Ok(Err(crate::http::error(400, "proposal_id 格式无效"))); }
            return Ok(match proposals::read_proposal(root, &domain, proposal_id)? {
                Some(p) if p.kind == proposals::KIND_TASK_SESSION => Ok(Self::of(&p)),
                _ => Err(crate::http::error(404, format!("proposal_id {proposal_id} 不属于域 {domain}"))),
            });
        }
        if !artifacts::valid_todo_id(todo_id) {
            return Ok(Err(crate::http::error(400, "todo_id 格式无效")));
        }
        if store.get(&domain, todo_id)?.is_none() {
            return Ok(Err(crate::http::error(404, format!("todo_id {todo_id} 不属于域 {domain}"))));
        }
        Ok(Ok(Self::todo(&domain, todo_id)))
    }
    pub(crate) fn from_body(root: &Path, body: &Value) -> Result<std::result::Result<Self, Http>> {
        Self::resolve(root, &s(&body["domain"]), &s(&body["todo_id"]), &s(&body["proposal_id"]))
    }

    /// `(proposal id, status, session id)` of the running turn.
    pub(crate) fn active(&self, root: &Path) -> Option<(String, String, String)> {
        match self {
            Self::Todo { domain, todo_id } => proposals::active_session_for_todo(root, domain, todo_id),
            Self::Session { domain, proposal_id } => proposals::active_session(root, domain, proposal_id),
        }
    }

    /// The session the next message continues (`None`: a to-do that starts a new one).
    pub(crate) fn current_session(&self, root: &Path) -> Result<Option<ActionProposal>> {
        match self {
            Self::Todo { domain, todo_id } => proposals::reusable_session(root, domain, todo_id, None),
            Self::Session { domain, proposal_id } => proposals::read_proposal(root, domain, proposal_id),
        }
    }
}

fn non_empty(v: &Option<String>) -> Option<&str> { v.as_deref().map(str::trim).filter(|s| !s.is_empty()) }
fn meta_domain(meta: &ManagedSessionMeta) -> Option<&str> { non_empty(&meta.domain).filter(|d| !d.eq_ignore_ascii_case("all")) }

/// Whose messages a stored session gets; `None` for one that belongs to no task.
fn meta_scope(meta: &ManagedSessionMeta) -> Option<Scope> {
    let domain = meta_domain(meta)?;
    non_empty(&meta.todo_id).map(|id| Scope::todo(domain, id)).or_else(|| non_empty(&meta.proposal_id).map(|id| Scope::session(domain, id)))
}

/// Hook invoked at the end of `managed_cli::run_worker` so finished turns settle their proposal summary
/// immediately and drain any queued follow-up turn without waiting for a browser SSE connection.
pub fn on_managed_turn_finished(root: &Path, meta: &ManagedSessionMeta) {
    let Some(dom) = meta_domain(meta) else { return };
    let harvested = non_empty(&meta.proposal_id).is_some_and(|pid| crate::runners::managed_cli::poll_status(root, &meta.session_id, 200)
        .is_ok_and(|snap| proposals::harvest_stream_completion(root, dom, pid, &snap)));
    if harvested { return; }
    if let Some(scope) = meta_scope(meta) { queue::on_turn_settled(root, &scope, meta.state.as_str()); }
}

/// Hook invoked by `proposals::persist_harvest` so both managed CLI and external runners (`external:*`)
/// drain queued turns on completion (or pause non-empty queues on failure/cancellation). The dispatch record of the
/// finished turn is settled first: the next queued turn overwrites the session's saved result.
pub fn on_proposal_harvested(root: &Path, prop: &ActionProposal, normalized_status: &str, text: Option<&str>) {
    dispatch::on_harvested(root, prop, text);
    queue::on_turn_settled(root, &Scope::of(prop), normalized_status);
}

/// Request keys only [`send_as`]'s own callers may set.
const INTERNAL_KEYS: &[&str] = &["origin", "dispatch_id", "via", "plan_only", "context"];

/// `POST /api/sessions/send` `{domain, todo_id | proposal_id, message, …}`: [`send_as`] the owner. With `card_action`
/// instead of a message, the text is the instruction of that action of the to-do's card ([`send_card_action`]).
pub fn send_api(root: &Path, body: &Value) -> Result<Http> {
    let scope = match Scope::from_body(root, body)? {
        Ok(scope) => scope,
        Err(http) => return Ok(http),
    };
    let mut body = body.clone();
    if let Some(o) = body.as_object_mut() { o.retain(|k, _| !INTERNAL_KEYS.contains(&k.as_str())); }
    match s(&body["card_action"]).trim() {
        "" => send_as(root, &scope, &body, Origin::Owner),
        id => send_card_action(root, &scope, id, &body),
    }
}

/// Sends an action of the to-do's card. The client only names it, and may add the files in its message box. One about code works in its repository, also when the
/// to-do's session was somewhere else.
fn send_card_action(root: &Path, scope: &Scope, id: &str, body: &Value) -> Result<Http> {
    let Scope::Todo { domain, todo_id } = scope else { return Ok(crate::http::error(400, "card_action 需要 todo_id")) };
    let action = match todo_card::claim_action(root, domain, todo_id, id)? {
        Ok(action) => action,
        Err(http) => return Ok(http),
    };
    let mut body = body.clone();
    if let Some(o) = body.as_object_mut() { for k in ["interrupt", "steer", "suggestion"] { o.remove(k); } }
    let repo = action.repo.and_then(|name| projects::list_for_domain(root, domain).ok()?.into_iter().find(|r| r.exists && r.name == name));
    if let (Some(repo), Some(o)) = (repo, body.as_object_mut()) {
        o.remove("workspace_kind");
        if o.insert("repo".into(), json!(repo.path)).is_none_or(|old| old != repo.path.as_str()) { o.remove("use_worktree"); }
    }
    body["message"] = json!(action.prompt);
    let sent = send_as(root, scope, &body, Origin::Owner);
    if !matches!(sent, Ok((200, _))) { let _ = todo_card::release_action(root, domain, todo_id, id); }
    sent
}

/// Who worded a message of the owner's side. The text decides, so an action stays Zeno's words when it is queued, retried
/// or sent again, and becomes the owner's once they change it. With unreadable cards it counts as Zeno's: that unlocks
/// nothing.
fn speaker_of(root: &Path, scope: &Scope, body: &Value) -> Speaker<'static> {
    let Scope::Todo { domain, todo_id } = scope else { return Speaker::Owner };
    let message = s(&body["message"]);
    let from_card = todo_card::worded(root, domain, todo_id).map_or(true, |all| all.iter().any(|t| next_input::same_text(t, &message)));
    if from_card { Speaker::Card } else { Speaker::Owner }
}

/// Sends one message into `scope`:
/// - Serialized per scope via `queue::dispatch_lock` so concurrent sends or settle hooks never double-pop or spawn
///   duplicate sessions.
/// - When no turn is running (and queue has no paused backlog): starts or resumes the session immediately (`mode: "started" | "followup"`).
/// - When a turn is running and `interrupt != true` (default `Enter`): enqueues into the persistent FIFO turn queue (`mode: "queued"`).
/// - With `steer: true` (the owner only) and a turn that can take it: hands the message to that turn (`mode: "steered"`),
///   see [`steer`]. Otherwise it is queued and `steer_refused` says why.
/// - With `rewind_turn` (the owner only): replaces a message already sent, see [`rewind`].
/// - When `interrupt == true` (`⌘/Ctrl + Enter` or Interrupt button): stops the active turn, sends immediately, and
///   unpauses any queue. The owner only: a dispatch waits for the running turn.
pub fn send_as(root: &Path, scope: &Scope, body: &Value, origin: Origin) -> Result<Http> {
    settle_finished_turn(root, scope);
    let _dispatch_guard = queue::dispatch_lock(root, scope)?;
    let mut body = with_default_model(root, scope, body)?;
    if let Origin::Dispatch(id) = origin { body["dispatch_id"] = json!(id); }
    let body = &body;
    let active = scope.active(root);
    let with_queue = |(code, mut resp): Http| {
        if let Some(obj) = resp.as_object_mut() { obj.insert("queue".into(), json!(queue::load_queue(root, scope))); }
        (code, resp)
    };

    if origin == Origin::Owner && !body["rewind_turn"].is_null() { return rewind::send(root, scope, body); }
    if origin == Origin::Owner && body["interrupt"] == true {
        stop_active_turn(root, scope);
        let sent = send_now(root, scope, body, speaker_of(root, scope, body))?;
        if sent.0 == 200 { queue::unpause_if_present(root, scope); }
        return Ok(with_queue(sent));
    }

    let cur_queue = queue::load_queue(root, scope);
    // A dispatch also waits behind messages that are already queued: it must not overtake the owner's.
    let behind = if origin == Origin::Owner { cur_queue.paused && !cur_queue.items.is_empty() } else { !cur_queue.items.is_empty() };
    if active.is_some() || behind {
        let steer = (origin == Origin::Owner && active.is_some() && body["steer"] == true).then(|| steer::target(root, scope, body));
        let (mark, refused) = match steer { Some(Ok(key)) => (Some(key), None), Some(Err(code)) => (None, Some(code)), None => (None, None) };
        let mode = if mark.is_some() { "steered" } else { "queued" };
        let q_view = match queue::enqueue(root, scope, body, mark)? {
            Ok(q_view) => q_view,
            Err(http) => return Ok(http),
        };
        if let Origin::Dispatch(id) = origin { dispatch::on_queued(root, id, &q_view); }
        // Re-check under `dispatch_lock`: if the active turn finished right as we enqueued, drain immediately!
        if !q_view.paused && scope.active(root).is_none()
            && let Some(dispatched) = queue::drain_next_under_dispatch_lock(root, scope)?
        {
            return Ok(with_queue((200, dispatched)));
        }
        let active_prop = active
            .and_then(|(pid, _, _)| proposals::read_proposal(root, scope.domain(), &pid).ok().flatten())
            .map(|p| {
                let mut v = json!(p);
                v["session_active"] = json!(true);
                v
            });
        return Ok((200, json!({"ok": true, "mode": mode, "steer_refused": refused, "queue": q_view, "proposal": active_prop})));
    }
    match origin {
        Origin::Owner => send_now(root, scope, body, speaker_of(root, scope, body)),
        Origin::Dispatch(id) => dispatch::send_queued(root, scope, id, body),
    }.map(with_queue)
}

/// Stops the turn that runs in `scope` for a message the owner wants sent now; `false` when none runs.
fn stop_active_turn(root: &Path, scope: &Scope) -> bool {
    let Some((active_pid, _, _)) = scope.active(root) else { return false };
    // Before the stop, which would otherwise record a dispatched turn as stopped by the owner.
    dispatch::on_interrupted(root, scope.domain(), &active_pid);
    let _ = proposals::stop_session_api(root, &json!({"domain": scope.domain(), "id": active_pid}));
    true
}

/// Starts or continues the scope's session with `body`; the caller holds the scope's dispatch lock.
pub(crate) fn send_now(root: &Path, scope: &Scope, body: &Value, speaker: Speaker) -> Result<Http> {
    match scope {
        Scope::Todo { .. } => proposals::todo_ade_send_as(root, body, speaker),
        Scope::Session { domain, proposal_id } => {
            let mut follow = body.clone();
            if let Some(o) = follow.as_object_mut() {
                o.insert("domain".into(), json!(domain));
                o.insert("id".into(), json!(proposal_id));
            }
            proposals::followup_session_as(root, &follow, speaker)
        }
    }
}

/// A turn that ended without having been read yet is settled first: the next message resets the session's result, and
/// with it what a dispatched turn still has to report. Runs before the dispatch lock, which the settle hook takes.
fn settle_finished_turn(root: &Path, scope: &Scope) {
    let Ok(Some(p)) = scope.current_session(root) else { return };
    if let Some(snap) = proposals::probe_session(root, &p) && !crate::runners::is_active(&snap) {
        proposals::harvest_stream_completion(root, &p.domain, &p.id, &snap);
    }
}

/// `follow_default` resolved for the scope (`proposals::with_default_model`). A session without a to-do cannot change
/// its runner, so it only follows a default that the active runner shares with it.
fn with_default_model(root: &Path, scope: &Scope, body: &Value) -> Result<Value> {
    let (domain, pid) = match scope {
        Scope::Todo { domain, todo_id } => return proposals::with_default_model(root, domain, todo_id, body),
        Scope::Session { domain, proposal_id } => (domain, proposal_id),
    };
    let mut out = body.clone();
    let Some(obj) = out.as_object_mut() else { return Ok(out) };
    obj.remove("model_source");
    if obj.remove("follow_default") != Some(json!(true)) { return Ok(out); }
    for k in ["runner_id", "provider", "model", "model_options"] { obj.remove(k); }
    let doc = proposals::read_proposal(root, domain, pid)?;
    let runner = doc.as_ref().and_then(|d| d.receipt.as_ref()).map(|r| r.runner_id.clone()).unwrap_or_default();
    if let Some(d) = doc.filter(|_| runner == crate::runners::active_runner_id(root)) {
        let (sel, source) = crate::task_models::resolve(root, d.payload.kind(), None);
        let (provider, model, options) = crate::task_models::parts(sel);
        for (k, v) in [("provider", json!(provider)), ("model", json!(model)), ("model_options", json!(options)), ("model_source", json!(source))] { obj.insert(k.into(), v); }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::fast::test_support::{canned_server, sse};
    use crate::testkit::{fake_runner_models, root_with_domains, set_runner_models, write_exec_script, write_repos};
    use crate::util;
    use std::fs;

    fn setup_domains() -> tempfile::TempDir {
        root_with_domains(json!([
            {"id": "work", "label": "Work", "isolation": "strict"},
            {"id": "personal", "label": "Personal", "is_default": true}
        ]))
    }

    #[test]
    fn fast_runner_executes_bound_mcp_tools_streams_events_and_preserves_multiturn_history() {
        let tmp = setup_domains();
        let r = tmp.path();
        let tid = s(&Todos::new(r).add("work", "triage", "P1", "回复架构评审结论", &json!({})).unwrap()["todo"]["id"]);

        let round1 = sse(&[
            json!({
                "model": "fast-mock-1",
                "choices": [{
                    "delta": {
                        "tool_calls": [{
                            "index": 0,
                            "id": "call_draft_1",
                            "function": {
                                "name": "zeno_save_todo_draft",
                                "arguments": format!("{{\"domain\":\"work\",\"todo_id\":\"{tid}\",\"channel\":\"feishu\",\"to\":\"架构组\",\"text\":\"评审通过，周三上线\"}}")
                            }
                        }]
                    }
                }]
            }),
        ]) + "data: [DONE]\n\n";
        let round2 = sse(&[
            json!({"model": "fast-mock-1", "choices": [{"delta": {"content": "已为你准备好致架构组的飞书回复草稿。"}}]}),
        ]) + "data: [DONE]\n\n";
        let shot = r.join("shot.png").to_string_lossy().into_owned();
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\n0000").unwrap();
        let turn2_reply = sse(&[
            json!({"model": "fast-mock-1", "choices": [{"delta": {"content": format!("好的，已记下周四复盘安排。\n\n![安排]({shot})")}}]}),
        ]) + "data: [DONE]\n\n";

        let (base, srv) = canned_server(vec![(200, round1), (200, round2), (200, turn2_reply)]);
        util::write_json(&r.join("config/brain.json"), &json!({
            "mode": "local_cli",
            "provider": "claude",
            // No engine to rewrite the draft: the agent's text is kept, flagged.
            "binary": r.join("missing/claude").to_string_lossy(),
            "fast_brain": {
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("{base}/v1"),
                "model": "fast-mock-1"
            }
        })).unwrap();

        let (_, models_doc) = crate::runners::models_api(r, None).unwrap();
        let all_provs = models_doc["all_providers"].as_array().unwrap();
        assert!(all_provs.iter().any(|p| p["runner_id"] == "fast" && p["driver"] == "fast"), "{all_provs:?}");

        let (c1, o1) = send_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "runner_id": "fast",
            "message": "帮我拟一条评审通过的草稿给架构组",
        })).unwrap();
        assert_eq!((c1, o1["mode"].as_str()), (200, Some("started")), "{o1}");
        let sid = s(&o1["proposal"]["receipt"]["session_id"]);

        let w1 = crate::runners::run_worker(r, &sid).unwrap();
        assert_eq!(w1["ok"], true, "{w1}");

        let drafts = crate::outbox::list_filtered(r, Some("work"), Some("draft"), Some(&tid)).unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!((drafts[0].text.as_str(), drafts[0].unvoiced), ("评审通过，周三上线", true));

        let events = crate::runners::events::read_events(r, &sid, 0, 100);
        assert!(events.iter().any(|e| e.kind == "tool_done" && e.name.as_deref() == Some("zeno_save_todo_draft")));
        assert!(events.iter().any(|e| e.kind == "text"));

        // Turn 2 follow-up on `fast` runner carries Turn 1 messages into the API request.
        let (c2, o2) = send_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "runner_id": "fast",
            "message": "再补充下周四复盘",
        })).unwrap();
        assert_eq!((c2, o2["mode"].as_str()), (200, Some("followup")), "{o2}");
        let w2 = crate::runners::run_worker(r, &sid).unwrap();
        assert_eq!(w2["ok"], true, "{w2}");
        // The picture the reply shows is stored with it.
        let reply = crate::runners::managed_cli::read_messages(r, &sid, 1).remove(0);
        assert_eq!((reply.images.len(), &reply.images[0].src), (1, &shot));
        assert!(crate::chat_attachments::lookup(r, &sid, reply.images[0].id.as_deref().unwrap()).is_some());

        let captured_requests = srv.join().unwrap();
        assert_eq!(captured_requests.len(), 3);
        assert!(captured_requests[2].contains("已为你准备好致架构组的飞书回复草稿"), "Turn 2 request must carry Turn 1 assistant reply: {}", captured_requests[2]);
        assert!(captured_requests[2].contains("回复架构评审结论") && captured_requests[2].contains(&tid), "Turn 2 request must retain Turn 1 Todo context & todo_id: {}", captured_requests[2]);
    }

    #[test]
    fn todo_session_queues_while_running_auto_drains_pauses_on_stop_and_supports_interrupt() {
        let tmp = setup_domains();
        let r = tmp.path();
        let bin_dir = r.join("fake-q-bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let log_prompts = r.join("prompts.log");
        let claude_bin = write_exec_script(&bin_dir, "claude", &format!(
            "#!/bin/sh\ncat >> \"{}\"\nprintf '\\n---TURN---\\n' >> \"{}\"\necho '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-q-1\"}}'\necho '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"claude-q-1\",\"result\":\"Turn done\"}}'\n",
            log_prompts.display(),
            log_prompts.display(),
        ));
        util::write_json(&r.join("config/runtime.json"), &json!({
            "task_runner": {
                "active": "claude",
                "runners": { "claude": { "binary": claude_bin } }
            }
        })).unwrap();

        let tid = s(&Todos::new(r).add("work", "triage", "P1", "梳理支付对账链路", &json!({})).unwrap()["todo"]["id"]);

        // 1. Start Turn 1 (remains Running in `cfg!(test)` until `run_worker` is invoked).
        let (c1, o1) = send_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "message": "第一轮：查对账异常原因",
        })).unwrap();
        assert_eq!((c1, o1["mode"].as_str()), (200, Some("started")), "{o1}");
        let sid = s(&o1["proposal"]["receipt"]["session_id"]);

        // 2. While Turn 1 is Running, default send (`interrupt` omitted/false) enqueues FIFO instead of killing Turn 1!
        let (cq1, oq1) = send_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "message": "第二轮：顺便输出修复排期",
        })).unwrap();
        assert_eq!((cq1, oq1["mode"].as_str()), (200, Some("queued")), "{oq1}");
        assert_eq!(oq1["queue"]["items"].as_array().unwrap().len(), 1);

        let (cq2, oq2) = send_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "message": "误发的一条排队消息",
        })).unwrap();
        assert_eq!((cq2, oq2["mode"].as_str()), (200, Some("queued")));
        let rm_id = s(&oq2["queue"]["items"][1]["id"]);

        // Remove the second queued item (returns its text for recall/edit).
        let (crm, orm) = queue::remove_api(r, &json!({"domain": "work", "todo_id": tid, "id": rm_id})).unwrap();
        assert_eq!(crm, 200, "{orm}");
        assert_eq!(orm["removed"]["text"], "误发的一条排队消息");
        assert_eq!(orm["queue"]["items"].as_array().unwrap().len(), 1);

        // 3. Finish Turn 1 -> `on_managed_turn_finished` automatically harvests Turn 1 AND pops Turn 2 into Running!
        let w1 = crate::runners::run_worker(r, &sid).unwrap();
        assert_eq!(w1["ok"], true, "{w1}");
        let q_after_drain = queue::load_queue(r, &Scope::todo("work", &tid));
        assert!(q_after_drain.items.is_empty(), "queued item auto-popped on Turn 1 completion");
        let meta_turn2 = crate::runners::managed_cli::read_meta(r, &sid).unwrap().unwrap();
        assert_eq!(meta_turn2.turn_count, 2);
        assert_eq!(meta_turn2.state.as_str(), "running");

        // 4. Enqueue Turn 3 while Turn 2 is Running, then manually stop Turn 2 -> queue pauses!
        let (_, oq3) = send_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "message": "第三轮：生成飞书草稿",
        })).unwrap();
        assert_eq!(oq3["mode"], "queued");
        let pid = s(&o1["proposal"]["id"]);
        let (cs, _) = proposals::stop_session_api(r, &json!({"domain": "work", "id": pid})).unwrap();
        assert_eq!(cs, 200);
        let q_paused = queue::load_queue(r, &Scope::todo("work", &tid));
        assert!(q_paused.paused && q_paused.items.len() == 1, "{q_paused:?}");

        // 5. Resume queue -> unpauses and dispatches Turn 3 immediately!
        let (cres, ores) = queue::resume_api(r, &json!({"domain": "work", "todo_id": tid})).unwrap();
        assert_eq!((cres, ores["dispatched"].as_bool()), (200, Some(true)), "{ores}");
        assert!(queue::load_queue(r, &Scope::todo("work", &tid)).items.is_empty());

        // 6. While Turn 3 is Running, `interrupt: true` (`⌘/Ctrl + Enter`) stops Turn 3 and immediately sends Turn 4!
        let (cint, oint) = send_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "interrupt": true,
            "message": "第四轮（紧急插队改口）：改为明早发",
        })).unwrap();
        assert_eq!((cint, oint["mode"].as_str()), (200, Some("followup")), "{oint}");
        let meta_turn4 = crate::runners::managed_cli::read_meta(r, &sid).unwrap().unwrap();
        assert_eq!(meta_turn4.turn_count, 4);
        assert_eq!(proposals::active_session_for_todo(r, "work", &tid).map(|x| x.0), Some(pid));
    }

    #[test]
    fn follow_default_and_model_changes_on_an_external_session() {
        let tmp = setup_domains();
        let r = &util::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(r.join("code/svc/.git")).unwrap();
        fs::write(r.join("code/svc/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        write_repos(r, json!([{"workspace": "work", "name": "svc", "path": r.join("code/svc").to_string_lossy()}]));
        fake_runner_models(r);
        let (opus, sonnet, neon) = ("claude-opus-5-5", "claude-sonnet-5-5", "gemini-4-neon");
        set_runner_models(r, "external:mock", json!({
            "code": {"provider": "claudeAgent", "model": opus},
            "general": {"provider": "claudeAgent", "model": sonnet, "options": {"effort": "high"}},
        }));
        let tid = s(&Todos::new(r).add("work", "triage", "P1", "整理供应商资料", &json!({})).unwrap()["todo"]["id"]);
        let send = |extra: Value| {
            let mut body = json!({"domain": "work", "todo_id": tid, "message": "继续"});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let (code, out) = send_api(r, &body).unwrap();
            assert_eq!(code, 200, "{out}");
            let p: ActionProposal = serde_json::from_value(out["proposal"].clone()).unwrap();
            settle_finished_turn(r, &Scope::session("work", &p.id));
            (s(&out["mode"]), p)
        };
        let of = |p: &ActionProposal| (p.payload.model.clone().unwrap_or_default(), p.payload.model_options.get("effort").cloned().unwrap_or_default(), p.payload.model_source.clone());
        let row = |m: &str, e: &str, src: &str| (m.to_string(), e.to_string(), src.to_string());
        let last_start = || util::jsonl(&r.join("runner-start.jsonl")).pop().unwrap();

        let (mode, p1) = send(json!({"follow_default": true}));
        assert_eq!((mode.as_str(), of(&p1), p1.receipt.as_ref().unwrap().runner_id.as_str()), ("started", row(sonnet, "high", "type_default"), "external:mock"));
        // What the console sends back for an untouched picker, and following the same default again: plain follow-ups.
        for same in [json!({"proposal_id": p1.id, "runner_id": "external:mock", "provider": "claudeAgent", "model": sonnet, "model_options": {"effort": "high"}}), json!({}), json!({"follow_default": true})] {
            let (mode, p) = send(same);
            assert_eq!((mode.as_str(), &p.id, of(&p)), ("followup", &p1.id, row(sonnet, "high", "type_default")));
        }
        // Another effort or model: a new session on the same runner instead of a card that lies about the old one.
        let (mode, p2) = send(json!({"proposal_id": p1.id, "model_options": {"effort": "low"}}));
        assert_eq!((mode.as_str(), of(&p2), last_start()["provider"].as_str(), last_start()["model"].as_str()), ("started", row(sonnet, "low", "explicit"), Some("claudeAgent"), Some(sonnet)));
        assert_ne!(p2.id, p1.id);
        let (mode, p3) = send(json!({"proposal_id": p2.id, "provider": "antigravity", "model": neon}));
        assert_eq!((mode.as_str(), of(&p3), last_start()["provider"].as_str()), ("started", row(neon, "", "explicit"), Some("antigravity")));
        // A direct follow-up cannot switch an external session, so the card keeps the real model.
        let (code, out) = proposals::followup_session(r, &json!({"domain": "work", "id": p3.id, "message": "继续", "provider": "claudeAgent", "model": opus})).unwrap();
        assert_eq!((code, &out["proposal"]["payload"]["model"], &out["proposal"]["receipt"]["model"]), (200, &json!(neon), &json!(neon)));
        settle_finished_turn(r, &Scope::session("work", &p3.id));

        // The target workspace picks the row; a git repo is a code task.
        let (mode, p4) = send(json!({"proposal_id": p3.id, "follow_default": true, "repo": "svc", "use_worktree": true}));
        assert_eq!((mode.as_str(), of(&p4), p4.payload.kind()), ("started", row(opus, "", "type_default"), crate::task_session::WORKTREE));
        let (mode, p) = send(json!({"proposal_id": p4.id, "follow_default": true}));
        assert_eq!((mode.as_str(), &p.id, of(&p)), ("followup", &p4.id, row(opus, "", "type_default")), "an existing code session keeps its kind");
        set_runner_models(r, "external:mock", json!({"default": {"provider": "antigravity", "model": neon}, "general": "runner_default"}));
        assert_eq!(of(&send(json!({"proposal_id": p4.id, "follow_default": true})).1), row(neon, "", "global_default"));
        let (mode, p5) = send(json!({"proposal_id": p4.id, "follow_default": true, "workspace_kind": "session_dir"}));
        assert_eq!((mode.as_str(), of(&p5), last_start().get("model")), ("started", row("", "", "runner_default"), None));
        let (mode, p) = send(json!({"proposal_id": p5.id, "follow_default": true}));
        assert_eq!((mode.as_str(), p.id), ("followup", p5.id));
    }

    #[test]
    fn queued_follow_default_keeps_the_values_resolved_when_it_was_sent() {
        let tmp = setup_domains();
        let r = tmp.path();
        let claude_bin = write_exec_script(r, "claude", "#!/bin/sh\ncat >/dev/null\necho '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"c-1\",\"result\":\"ok\"}'\n");
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "claude", "runners": {"claude": {"binary": claude_bin}}}})).unwrap();
        let general = |model: &str| set_runner_models(r, "claude", json!({"general": {"provider": "claude", "model": model, "options": {"effort": "low"}}}));
        general("opus");
        let tid = s(&Todos::new(r).add("work", "triage", "P1", "梳理链路", &json!({})).unwrap()["todo"]["id"]);
        let send = |extra: Value| {
            let mut body = json!({"domain": "work", "todo_id": tid, "message": "继续"});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let (code, out) = send_api(r, &body).unwrap();
            assert_eq!(code, 200, "{out}");
            out
        };
        let started = send(json!({"runner_id": "claude", "provider": "claude", "model": "haiku"}));
        let (sid, pid) = (s(&started["proposal"]["receipt"]["session_id"]), s(&started["proposal"]["id"]));
        assert_eq!(started["proposal"]["payload"]["model_source"], "explicit");
        let queued = send(json!({"follow_default": true}));
        assert_eq!((&queued["mode"], &queued["queue"]["items"][0]["runner_id"], &queued["queue"]["items"][0]["model"]), (&json!("queued"), &json!("claude"), &json!("opus")));
        let stored = util::read_json(&r.join(format!("state/sessions/queues/todo__work__{tid}.json")))["items"][0]["payload"].clone();
        assert_eq!((&stored["provider"], &stored["model_options"], stored.get("follow_default")), (&json!("claude"), &json!({"effort": "low"}), None));
        general("sonnet");
        crate::runners::run_worker(r, &sid).unwrap();
        let state = || (crate::runners::managed_cli::read_meta(r, &sid).unwrap().unwrap(), proposals::read_proposal(r, "work", &pid).unwrap().unwrap());
        let (meta, card) = state();
        assert_eq!((meta.turn_count, meta.model.as_deref(), card.payload.model.as_deref(), card.payload.model_source.as_str()), (2, Some("opus"), Some("opus"), "type_default"));
        // An owner pick on a follow-up is explicit; repeating the current values keeps the source.
        crate::runners::run_worker(r, &sid).unwrap();
        assert_eq!(send(json!({"provider": "claude", "model": "opus", "model_options": {"effort": "low"}}))["proposal"]["payload"]["model_source"], "type_default");
        crate::runners::run_worker(r, &sid).unwrap();
        assert_eq!(send(json!({"provider": "claude", "model": "haiku", "model_options": {}, "model_source": "type_default"}))["proposal"]["payload"]["model_source"], "explicit", "a client cannot claim a source");
        assert_eq!(state().0.model.as_deref(), Some("haiku"));
    }

    /// Acceptance of the release boundary: agreement never unlocks `git push`, naming it does, and only for that turn.
    #[test]
    fn agreement_keeps_the_push_lock_and_naming_the_push_opens_it() {
        let tmp = setup_domains();
        let r = tmp.path();
        let tid = s(&Todos::new(r).add("work", "triage", "P1", "取单接口去重", &json!({})).unwrap()["todo"]["id"]);
        let log = r.join("turns.log");
        let script = r##"#!/bin/sh
if [ "$1" = "models" ]; then echo 'gemini-4-neon'; exit 0; fi
{ echo "TURN locked=${GIT_CONFIG_COUNT:-0}"; printf '%s\n' "$*"; cat; } >> 'LOG'
cat <<'JSON'
{"event":"init","init":{"conversation_id":"conv-1"}}
{"event":"result","result":{"status":"SUCCESS","response":"建议加上去重，还没合并。\n\n```zeno-next\n{\"kind\":\"accept\",\"text\":\"可以，那你加上\"}\n```"}}
JSON
"##;
        let fake = write_exec_script(r, "fake-agy.sh", &script.replace("LOG", &log.to_string_lossy()));
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "agy", "runners": {"agy": {"binary": fake}}}})).unwrap();
        let send = |msg: &str, clicked: bool| {
            let _ = fs::remove_file(&log);
            let (code, out) = send_api(r, &json!({"domain": "work", "todo_id": tid, "runner_id": "agy", "message": msg, "suggestion": clicked})).unwrap();
            assert_eq!(code, 200, "{out}");
            let sid = s(&out["proposal"]["receipt"]["session_id"]);
            let w = crate::runners::run_worker(r, &sid).unwrap();
            assert_eq!(w["ok"], true, "{w}");
            (sid, fs::read_to_string(&log).unwrap())
        };
        let locked = |log: &str| !log.contains("TURN locked=0");

        let (sid, first) = send("排查一下重复取单", false);
        assert!(locked(&first) && first.contains("## 交接约定"), "{first}");
        let (_, agreed) = send("可以，那你加上", true);
        assert!(locked(&agreed) && agreed.contains("没有点名合并、推送或发布"), "{agreed}");
        let (_, named) = send("帮我合到 main 推送", false);
        assert!(!locked(&named) && named.contains("只做他说的那几项"), "{named}");
        let (_, next) = send("继续", true);
        assert!(locked(&next), "one authorization is good for one turn");

        let msgs = crate::runners::managed_cli::read_messages(r, &sid, 50);
        let owner: Vec<_> = msgs.iter().filter(|m| m.role == "user").map(|m| (m.text.as_str(), m.via.as_deref().unwrap())).collect();
        // "继续" was not the predicted line, so the claimed click counts as typed text.
        assert_eq!(owner, [("排查一下重复取单", "owner"), ("可以，那你加上", "suggested"), ("帮我合到 main 推送", "owner"), ("继续", "owner")]);
        let agent = msgs.iter().rfind(|m| m.role == "assistant").unwrap();
        assert_eq!((agent.text.as_str(), agent.next.as_ref().unwrap().text.as_str()), ("建议加上去重，还没合并。", "可以，那你加上"));
        assert_eq!(crate::next_input::stats(r).unwrap()["work"], crate::next_input::DomainStats { answered: 3, hits: 1 });
    }

    #[test]
    fn a_card_action_about_code_works_in_its_repository() {
        let tmp = setup_domains();
        let r = tmp.path();
        let tid = s(&Todos::new(r).add("work", "triage", "P1", "取单接口去重", &json!({})).unwrap()["todo"]["id"]);
        let code = r.join("code/svc");
        fs::create_dir_all(&code).unwrap();
        for args in [&["init", "-q"][..], &["commit", "-q", "--allow-empty", "-m", "x"]] { crate::verify::git_snap::tests::g(&code, args); }
        write_repos(r, json!([{"workspace": "work", "name": "svc", "path": code}]));
        let fake = write_exec_script(r, "fake-agy.sh", "#!/bin/sh\nif [ \"$1\" = \"models\" ]; then echo 'gemini-4-neon'; exit 0; fi\ncat > /dev/null\ncat <<'JSON'\n{\"event\":\"init\",\"init\":{\"conversation_id\":\"conv-1\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"好了。\"}}\nJSON\n");
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "agy", "runners": {"agy": {"binary": fake}}}})).unwrap();
        todo_card::update(r, "work", |doc| {
            let actions = [None, Some("svc"), Some("svc"), Some("gone"), Some("svc")].iter().enumerate()
                .map(|(i, repo)| todo_card::Action { id: format!("a{i}"), prompt: format!("第 {i} 步"), repo: repo.map(Into::into), ..Default::default() }).collect();
            doc.cards.insert(tid.clone(), todo_card::Entry { card: Some(todo_card::Card { todo_id: tid.clone(), actions, ..Default::default() }), ..Default::default() });
        }).unwrap();
        // What the console sends for a to-do without a repository.
        let click = |id: &str| {
            let (code, out) = send_api(r, &json!({"domain": "work", "todo_id": tid, "runner_id": "agy", "card_action": id, "workspace_kind": "session_dir"})).unwrap();
            assert_eq!(code, 200, "{out}");
            crate::runners::run_worker(r, &s(&out["proposal"]["receipt"]["session_id"])).unwrap();
            let p = &out["proposal"];
            (s(&p["id"]), s(&p["payload"]["workspace_kind"]), s(&p["payload"]["repo_name"]))
        };
        assert_eq!(click("a0").1, "session_dir");
        let moved = click("a1");
        assert_eq!((moved.1.as_str(), moved.2.as_str()), ("worktree", "svc"));
        assert_eq!(click("a2"), moved, "the next one goes on in the same session");
        assert_eq!(click("a3").1, "session_dir", "a repository that is gone is not needed to start");
        assert_eq!(click("a4"), moved, "back where the work of this repository is");
        let again = crate::runners::worktree_mgr::create_worktree(r, &code, None, Some(&format!("zeno/todo-{tid}")), "x").unwrap();
        assert!(again.1.starts_with(&format!("zeno/todo-{tid}-")), "{}", again.1);
    }

    /// A click brings the files in the message box and the pictures that came since, never one the owner took out.
    #[test]
    fn a_card_action_brings_the_pictures_its_session_does_not_have() {
        use crate::attachments::{self as att, KIND_FEISHU, Match};
        let tmp = setup_domains();
        let r = tmp.path();
        let code = r.join("code/svc");
        fs::create_dir_all(&code).unwrap();
        for args in [&["init", "-q"][..], &["commit", "-q", "--allow-empty", "-m", "x"]] { crate::verify::git_snap::tests::g(&code, args); }
        write_repos(r, json!([{"workspace": "work", "name": "svc", "path": code}]));
        let log = r.join("turns.log");
        let fake = write_exec_script(r, "fake-agy.sh", &format!("#!/bin/sh\nif [ \"$1\" = \"models\" ]; then echo 'gemini-4-neon'; exit 0; fi\ncat > '{}'\ncat <<'JSON'\n{{\"event\":\"init\",\"init\":{{\"conversation_id\":\"conv-1\"}}}}\n{{\"event\":\"result\",\"result\":{{\"status\":\"SUCCESS\",\"response\":\"好了。\"}}}}\nJSON\n", log.display()));
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "agy", "runners": {"agy": {"binary": fake}}}})).unwrap();
        let day = crate::events::date();
        let arrive = |id: &str, at: &str, files: &[&str]| {
            let row = json!({"id": id, "chat_id": "oc_team1", "chat_name": "群一", "chat_type": "group", "sender": "甲", "create_time": format!("{day} {at}"), "content": "看下这个"});
            util::append_jsonl(&r.join("inbox/work/feishu").join(format!("{day}.jsonl")), &[row]).unwrap();
            files.iter().map(|f| att::store_bytes(r, "work", id, KIND_FEISHU, f, f.as_bytes(), Match::exact()).unwrap()).collect::<Vec<_>>()
        };
        let as_input = |m: &att::Meta| json!({"kind": "source_attachment", "source_id": m.source_id, "attachment_id": m.sha256});
        let first = arrive("om_first00001", "09:00:00", &["one.png", "private.png"]);
        let tid = s(&Todos::new(r).add("work", "triage", "P1", "取单接口去重 `om_first00001`", &json!({})).unwrap()["todo"]["id"]);
        let note = |id: &str| {
            let (path, line) = (r.join("todos/work.md"), "取单接口去重 `om_first00001`");
            let text = fs::read_to_string(&path).unwrap();
            let end = text.find(line).map(|at| at + text[at..].find('\n').unwrap_or(text.len() - at)).unwrap();
            fs::write(&path, format!("{}\n  - 进展：又发来一张 `{id}`{}", &text[..end], &text[end..])).unwrap();
        };
        todo_card::update(r, "work", |doc| {
            let actions = (0..5).map(|i| todo_card::Action { id: format!("a{i}"), prompt: format!("第 {i} 步"), repo: (i == 4).then(|| "svc".into()), ..Default::default() }).collect();
            doc.cards.insert(tid.clone(), todo_card::Entry { card: Some(todo_card::Card { todo_id: tid.clone(), actions, ..Default::default() }), ..Default::default() });
        }).unwrap();
        let send = |id: &str, inputs: &[Value]| {
            let mut body = json!({"domain": "work", "todo_id": tid, "runner_id": "agy", "card_action": id});
            if !inputs.is_empty() { body["inputs"] = json!(inputs); }
            send_api(r, &body).unwrap().1
        };
        let files = |p: &Value| p["payload"]["inputs"].as_array().unwrap().iter().map(|i| s(&i["name"])).collect::<Vec<_>>();
        let run = |out: &Value| {
            crate::runners::run_worker(r, &s(&out["proposal"]["receipt"]["session_id"])).unwrap();
            fs::read_to_string(&log).unwrap()
        };

        // The owner took one picture out in the message box.
        let out = send("a0", &[as_input(&first[0])]);
        assert_eq!(files(&out["proposal"]), ["one.png"], "{out}");
        run(&out);
        arrive("om_second0001", "11:00:00", &["two.png"]);
        note("om_second0001");
        let pasted = att::store_upload(r, "work", &tid, "pasted.png", b"pasted").unwrap();
        let out = send("a1", &[as_input(&pasted)]);
        assert_eq!((s(&out["mode"]).as_str(), files(&out["proposal"])), ("followup", vec!["one.png".into(), "pasted.png".into(), "two.png".into()]), "{out}");
        // This one waits for the running turn and is given what has come until it starts.
        assert_eq!(send("a2", &[])["mode"], "queued");
        arrive("om_third00001", "12:00:00", &["three.png"]);
        note("om_third00001");
        let sent = run(&out);
        assert!(sent.contains("pasted.png") && sent.contains("two.png") && !sent.contains("one.png"), "{sent}");
        let sent = run(&out);
        assert!(sent.contains("第 2 步") && sent.contains("three.png") && !sent.contains("two.png"), "{sent}");
        assert!(!{ send("a3", &[]); run(&out) }.contains(".png"), "nothing new");
        // Another place gets all of them.
        let moved = send("a4", &[]);
        assert_eq!((s(&moved["mode"]).as_str(), files(&moved["proposal"])), ("started", ["one.png", "pasted.png", "two.png", "three.png"].map(String::from).to_vec()), "{moved}");
        assert_eq!(moved["proposal"]["payload"]["removed_inputs"][0]["name"], "private.png");
    }

    /// A click on a card's action sends the stored instruction once, as Zeno's words: no release permission and no habit evidence.
    #[test]
    fn a_card_action_sends_its_stored_text_once_and_unlocks_nothing() {
        let tmp = setup_domains();
        let r = tmp.path();
        let tid = s(&Todos::new(r).add("work", "triage", "P1", "取单接口去重", &json!({})).unwrap()["todo"]["id"]);
        let log = r.join("turns.log");
        let script = r##"#!/bin/sh
if [ "$1" = "models" ]; then echo 'gemini-4-neon'; exit 0; fi
{ echo "TURN locked=${GIT_CONFIG_COUNT:-0}"; printf '%s\n' "$*"; cat; } >> 'LOG'
cat <<'JSON'
{"event":"init","init":{"conversation_id":"conv-1"}}
{"event":"result","result":{"status":"SUCCESS","response":"好了。"}}
JSON
"##;
        let fake = write_exec_script(r, "fake-agy.sh", &script.replace("LOG", &log.to_string_lossy()));
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "agy", "runners": {"agy": {"binary": fake}}}})).unwrap();
        // The writer never keeps such texts; should one be stored anyway, a click still opens nothing.
        let texts = ["对比两种去重方案", "帮我合到 main 推送", "合并到 main 并推送", "整理测试用例"];
        todo_card::update(r, "work", |doc| {
            let actions = texts.iter().enumerate().map(|(i, t)| todo_card::Action { id: format!("a{}", i + 1), text: format!("按钮{i}"), prompt: (*t).into(), ..Default::default() }).collect();
            doc.cards.insert(tid.clone(), todo_card::Entry { card: Some(todo_card::Card { todo_id: tid.clone(), actions, ..Default::default() }), ..Default::default() });
        }).unwrap();
        let click = |id: &str| send_api(r, &json!({"domain": "work", "todo_id": tid, "runner_id": "agy", "card_action": id, "message": "帮我推送到 main", "suggestion": true})).unwrap();
        let used = || todo_card::load(r, "work").unwrap().cards[&tid].card.clone().unwrap().actions.iter().map(|a| a.used_at.is_some()).collect::<Vec<_>>();
        assert_eq!((click("a9").0, send_api(r, &json!({"domain": "work", "message": "x", "card_action": "a1"})).unwrap().0), (404, 400));

        let (code, out) = click("a1");
        assert_eq!((code, used()), (200, vec![true, false, false, false]), "{out}");
        assert_eq!(click("a1").0, 409, "a double click starts one turn");
        // While that turn runs, clicks and typed text wait in the queue.
        assert_eq!(click("a2").1["mode"], "queued");
        let queued = click("a4").1;
        let recalled = s(&queued["queue"]["items"][1]["id"]);
        assert_eq!(queue::remove_api(r, &json!({"domain": "work", "todo_id": tid, "id": recalled})).unwrap().0, 200);
        assert_eq!(used(), [true, true, false, false], "a recalled click can be used again");
        let sid = s(&out["proposal"]["receipt"]["session_id"]);
        for _ in 0..2 { crate::runners::run_worker(r, &sid).unwrap(); }
        assert_eq!(click("a3").0, 200);
        // The same text sent again without a click (a retry) stays Zeno's; once changed it is the owner's.
        assert_eq!(click("a4").1["mode"], "queued");
        let waiting = queue::load_queue(r, &Scope::todo("work", &tid)).items[0].id.clone();
        let as_queued = |text: &str| {
            let out = queue::update_api(r, &json!({"domain": "work", "todo_id": tid, "id": waiting, "message": text})).unwrap();
            assert_eq!(out.0, 200, "{out:?}");
            matches!(speaker_of(r, &Scope::todo("work", &tid), &json!({"message": out.1["queue"]["items"][0]["text"]})), Speaker::Card)
        };
        assert_eq!((as_queued(texts[3]), as_queued("只整理登录的用例")), (true, false));
        assert_eq!(queue::remove_api(r, &json!({"domain": "work", "todo_id": tid, "id": waiting})).unwrap().0, 200);
        crate::runners::run_worker(r, &sid).unwrap();
        assert_eq!(send_api(r, &json!({"domain": "work", "todo_id": tid, "message": "以后先列方案再动手"})).unwrap().0, 200);
        crate::runners::run_worker(r, &sid).unwrap();

        let turns = fs::read_to_string(&log).unwrap();
        assert_eq!(turns.matches("TURN locked=").count(), 4, "{turns}");
        assert!(!turns.contains("TURN locked=0") && !turns.contains("帮我推送到 main"), "{turns}");
        let msgs = crate::runners::managed_cli::read_messages(r, &sid, 50);
        let owner: Vec<_> = msgs.iter().filter(|m| m.role == "user").map(|m| (m.text.as_str(), m.via.as_deref().unwrap())).collect();
        assert_eq!(owner, [(texts[0], "card"), (texts[1], "card"), (texts[2], "card"), ("以后先列方案再动手", "owner")]);
        let evidence = crate::evidence::session_turns(r, "work");
        let said: String = evidence.iter().map(|t| t.evidence.text.as_str()).collect::<Vec<_>>().join("\n");
        assert!(said.contains("以后先列方案再动手") && texts.iter().all(|t| !said.contains(t)), "{said}");
    }

    #[test]
    fn todo_session_passes_raw_secrets_to_runner_while_redacting_persisted_records() {
        let tmp = setup_domains();
        let r = tmp.path();
        let bin_dir = r.join("fake-secret-bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let log_prompts = r.join("captured-prompts.log");
        let claude_bin = write_exec_script(&bin_dir, "claude", &format!(
            "#!/bin/sh\ncat >> \"{}\"\nprintf '\\n---TURN---\\n' >> \"{}\"\necho '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-sec-1\"}}'\necho '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"claude-sec-1\",\"result\":\"ok\"}}'\n",
            log_prompts.display(),
            log_prompts.display(),
        ));
        util::write_json(&r.join("config/runtime.json"), &json!({
            "task_runner": {
                "active": "claude",
                "runners": { "claude": { "binary": claude_bin } }
            }
        })).unwrap();

        let tid = s(&Todos::new(r).add("work", "triage", "P1", "验证新接口令牌", &json!({})).unwrap()["todo"]["id"]);
        let key1 = "sk-testturn1aaaaaaaaaaaaaaaaaaaa1111111111111111";
        let key2 = "sk-testturn2bbbbbbbbbbbbbbbbbbbb2222222222222222";
        let key3 = "sk-testturn3cccccccccccccccccccc3333333333333333";

        // Turn 1: initial send carries secret directly to runner while persisted proposal/turn files stay redacted.
        let (c1, o1) = send_api(r, &json!({"domain": "work", "todo_id": tid, "message": format!("先测这个 {key1}")})).unwrap();
        assert_eq!((c1, o1["mode"].as_str()), (200, Some("started")), "{o1}");
        let sid = s(&o1["proposal"]["receipt"]["session_id"]);
        let pid = s(&o1["proposal"]["id"]);
        assert!(r.join(format!("state/runner_sessions/{sid}/turns/turn-1.prompt.raw")).is_file());
        assert_eq!(crate::runners::run_worker(r, &sid).unwrap()["ok"], true);
        assert!(!r.join(format!("state/runner_sessions/{sid}/turns/turn-1.prompt.raw")).exists(), "raw handoff file must be deleted on pickup");

        // Turn 2: follow-up bare key + Turn 3 queued while Turn 2 is running.
        let (c2, o2) = send_api(r, &json!({"domain": "work", "todo_id": tid, "message": key2})).unwrap();
        assert_eq!((c2, o2["mode"].as_str()), (200, Some("followup")), "{o2}");
        let (c3, o3) = send_api(r, &json!({"domain": "work", "todo_id": tid, "message": key3})).unwrap();
        assert_eq!((c3, o3["mode"].as_str()), (200, Some("queued")), "{o3}");
        assert_eq!(crate::runners::run_worker(r, &sid).unwrap()["ok"], true);
        assert_eq!(crate::runners::run_worker(r, &sid).unwrap()["ok"], true);

        let captured = fs::read_to_string(&log_prompts).unwrap();
        for key in [key1, key2, key3] {
            assert!(captured.contains(key), "runner stdin must receive raw key {key}: {captured}");
        }
        let prop_disk = fs::read_to_string(r.join(format!("state/proposals/work/{pid}.json"))).unwrap();
        let stored = crate::session_store::read(r, |c| crate::session_store::get_runner(c, &sid)).unwrap().unwrap();
        assert!(!stored.messages.is_empty() && !stored.events.is_empty());
        let (msgs_disk, evs_disk) = (json!(stored.messages).to_string(), json!([stored.events, stored.meta]).to_string());
        for t in 1..=3 {
            let p_disk = fs::read_to_string(r.join(format!("state/runner_sessions/{sid}/turns/turn-{t}.prompt"))).unwrap();
            let d_disk = fs::read_to_string(r.join(format!("state/runner_sessions/{sid}/turns/turn-{t}.display"))).unwrap();
            assert!(!r.join(format!("state/runner_sessions/{sid}/turns/turn-{t}.prompt.raw")).exists());
            for key in [key1, key2, key3] {
                assert!(!p_disk.contains(key) && !d_disk.contains(key), "persisted turn-{t} files must stay redacted");
            }
        }
        for key in [key1, key2, key3] {
            assert!(!prop_disk.contains(key) && !msgs_disk.contains(key) && !evs_disk.contains(key), "persisted logs/proposals/messages must stay redacted");
        }

        // External runner: both `start` and `send` receive raw secrets directly over stdin.
        let ext_log = r.join("ext-stdin.log");
        let ext_script = write_exec_script(&bin_dir, "fake-ext.sh", &format!(
            "#!/bin/sh\ncmd=\"$1\"; shift\ncase \"$cmd\" in\n\
             manifest) echo '{{\"protocol_version\":1,\"id\":\"external:extsec\",\"label\":\"Ext\",\"manages_worktree\":false,\"supports_followup\":true,\"supports_model_catalog\":false,\"supports_open_external\":false}}' ;;\n\
             start) cat >> '{}'; printf '\\n' >> '{}'; echo '{{\"session_id\":\"ext-s1\",\"title\":\"t\"}}' ;;\n\
             status) echo '{{\"state\":\"completed\",\"messages\":[{{\"role\":\"assistant\",\"text\":\"ok\"}}]}}' ;;\n\
             send) cat >> '{}'; printf '\\n' >> '{}'; echo '{{\"ok\":true}}' ;;\n\
             esac\n",
            ext_log.display(), ext_log.display(), ext_log.display(), ext_log.display(),
        ));
        util::write_json(&r.join("config/runtime.json"), &json!({
            "task_runner": {
                "active": "external:extsec",
                "external": { "extsec": { "command": ext_script, "label": "Ext" } }
            }
        })).unwrap();
        let tid2 = s(&Todos::new(r).add("work", "triage", "P1", "外部执行器测试", &json!({})).unwrap()["todo"]["id"]);
        let (ec1, eo1) = send_api(r, &json!({"domain": "work", "todo_id": tid2, "message": key1})).unwrap();
        assert_eq!(ec1, 200, "{eo1}");
        let epid = s(&eo1["proposal"]["id"]);
        settle_finished_turn(r, &Scope::session("work", &epid));
        let (ec2, eo2) = send_api(r, &json!({"domain": "work", "todo_id": tid2, "message": key2})).unwrap();
        assert_eq!(ec2, 200, "{eo2}");
        let ext_captured = fs::read_to_string(&ext_log).unwrap();
        assert!(ext_captured.contains(key1) && ext_captured.contains(key2), "external runner must receive raw keys: {ext_captured}");
    }
}
