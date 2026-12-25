//! Unified mode-less `AgentSession` runtime facade (`docs/design/unified-agent-sessions.md`).
//!
//! Bridges Todo Workbench sessions onto pluggable `TaskRunner` adapters (`agy`, `codex`, `claude`,
//! `opencode`, `fast`, `external:*`) with:
//! - per-todo serialized dispatch locking (`queue::dispatch_lock`);
//! - persistent server-side FIFO turn queuing (`Enter` queues while running; `interrupt: true` / `⌘+Enter`
//!   stops the active turn and sends immediately);
//! - zero-overhead automatic continuation when a managed CLI worker or external runner finishes a turn.
pub mod queue;

use crate::{
    api::Http,
    artifacts,
    proposals::{self, ActionProposal},
    runners::managed_cli::ManagedSessionMeta,
    todos::Todos,
    util::{Result, s},
};
use serde_json::{Value, json};
use std::path::Path;

/// Hook invoked at the end of `managed_cli::run_worker` so finished turns settle their proposal summary
/// immediately and drain any queued follow-up turn without waiting for a browser SSE connection.
pub fn on_managed_turn_finished(root: &Path, meta: &ManagedSessionMeta) {
    let Some(dom) = meta.domain.as_deref().map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all")) else {
        return;
    };
    let mut harvested = false;
    if let Some(pid) = meta.proposal_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Ok(snap) = crate::runners::managed_cli::poll_status(root, &meta.session_id, 200)
    {
        harvested = proposals::harvest_stream_completion(root, dom, pid, &snap);
    }
    if !harvested
        && let Some(tid) = meta.todo_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        queue::on_todo_turn_settled(root, dom, tid, meta.state.as_str());
    }
}

/// Hook invoked by `proposals::persist_harvest` so both managed CLI and external runners (`external:*`)
/// drain queued turns on completion (or pause non-empty queues on failure/cancellation).
pub fn on_proposal_harvested(root: &Path, prop: &ActionProposal, normalized_status: &str) {
    if let Some(tid) = prop.todo_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        queue::on_todo_turn_settled(root, &prop.domain, tid, normalized_status);
    }
}

/// `POST /api/sessions/send`:
/// - Serialized per `(domain, todo_id)` via `queue::dispatch_lock` so concurrent sends or settle hooks
///   never double-pop or spawn duplicate sessions.
/// - When no turn is running (and queue has no paused backlog): starts or resumes the session immediately (`mode: "started" | "followup"`).
/// - When a turn is running and `interrupt != true` (default `Enter`): enqueues into the persistent FIFO turn queue (`mode: "queued"`).
/// - When `interrupt == true` (`⌘/Ctrl + Enter` or Interrupt button): stops the active turn, unpauses any queue, and sends immediately.
pub fn send_todo_api(root: &Path, body: &Value) -> Result<Http> {
    let store = Todos::new(root);
    let Some(domain) = store.lookup(s(&body["domain"]).trim())? else {
        return Ok(crate::api::error(400, "domain 必须为单一明确域"));
    };
    let todo_id = s(&body["todo_id"]).trim().to_string();
    if !artifacts::valid_todo_id(&todo_id) {
        return Ok(crate::api::error(400, "todo_id 格式无效"));
    }
    if store.get(&domain, &todo_id)?.is_none() {
        return Ok(crate::api::error(404, format!("todo_id {todo_id} 不属于域 {domain}")));
    }

    let _dispatch_guard = queue::dispatch_lock(root, &domain, &todo_id)?;
    let body = &proposals::with_default_model(root, &domain, &todo_id, body)?;
    let interrupt = body["interrupt"] == true;
    let active = proposals::active_session_for_todo(root, &domain, &todo_id);

    if interrupt {
        if let Some((active_pid, _, _)) = active {
            let _ = proposals::stop_session_api(root, &json!({"domain": domain, "id": active_pid}));
        }
        queue::unpause_if_present(root, &domain, &todo_id);
        let (code, mut resp) = proposals::todo_ade_send_direct(root, body)?;
        if let Some(obj) = resp.as_object_mut() {
            obj.insert("queue".into(), json!(queue::load_todo_queue(root, &domain, &todo_id)));
        }
        return Ok((code, resp));
    }

    let cur_queue = queue::load_todo_queue(root, &domain, &todo_id);
    if active.is_some() || (cur_queue.paused && !cur_queue.items.is_empty()) {
        match queue::enqueue_todo(root, &domain, &todo_id, body)? {
            Ok(q_view) => {
                // Re-check under `dispatch_lock`: if the active turn finished right as we enqueued, drain immediately!
                if !q_view.paused && proposals::active_session_for_todo(root, &domain, &todo_id).is_none() {
                    if let Some(mut dispatched) = queue::drain_next_under_dispatch_lock(root, &domain, &todo_id)? {
                        if let Some(obj) = dispatched.as_object_mut() {
                            obj.insert("queue".into(), json!(queue::load_todo_queue(root, &domain, &todo_id)));
                        }
                        return Ok((200, dispatched));
                    }
                }
                let active_prop = active
                    .and_then(|(pid, _, _)| proposals::read_proposal(root, &domain, &pid).ok().flatten())
                    .map(|p| {
                        let mut v = json!(p);
                        v["session_active"] = json!(true);
                        v
                    });
                return Ok((
                    200,
                    json!({
                        "ok": true,
                        "mode": "queued",
                        "queue": q_view,
                        "proposal": active_prop,
                    }),
                ));
            }
            Err(http) => return Ok(http),
        }
    }

    let (code, mut resp) = proposals::todo_ade_send_direct(root, body)?;
    if let Some(obj) = resp.as_object_mut() {
        obj.insert("queue".into(), json!(queue::load_todo_queue(root, &domain, &todo_id)));
    }
    Ok((code, resp))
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
        let turn2_reply = sse(&[
            json!({"model": "fast-mock-1", "choices": [{"delta": {"content": "好的，已记下周四复盘安排。"}}]}),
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

        let (c1, o1) = send_todo_api(r, &json!({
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
        let (c2, o2) = send_todo_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "runner_id": "fast",
            "message": "再补充下周四复盘",
        })).unwrap();
        assert_eq!((c2, o2["mode"].as_str()), (200, Some("followup")), "{o2}");
        let w2 = crate::runners::run_worker(r, &sid).unwrap();
        assert_eq!(w2["ok"], true, "{w2}");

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
        let (c1, o1) = send_todo_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "message": "第一轮：查对账异常原因",
        })).unwrap();
        assert_eq!((c1, o1["mode"].as_str()), (200, Some("started")), "{o1}");
        let sid = s(&o1["proposal"]["receipt"]["session_id"]);

        // 2. While Turn 1 is Running, default send (`interrupt` omitted/false) enqueues FIFO instead of killing Turn 1!
        let (cq1, oq1) = send_todo_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "message": "第二轮：顺便输出修复排期",
        })).unwrap();
        assert_eq!((cq1, oq1["mode"].as_str()), (200, Some("queued")), "{oq1}");
        assert_eq!(oq1["queue"]["items"].as_array().unwrap().len(), 1);

        let (cq2, oq2) = send_todo_api(r, &json!({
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
        let q_after_drain = queue::load_todo_queue(r, "work", &tid);
        assert!(q_after_drain.items.is_empty(), "queued item auto-popped on Turn 1 completion");
        let meta_turn2 = crate::runners::managed_cli::read_meta(r, &sid).unwrap().unwrap();
        assert_eq!(meta_turn2.turn_count, 2);
        assert_eq!(meta_turn2.state.as_str(), "running");

        // 4. Enqueue Turn 3 while Turn 2 is Running, then manually stop Turn 2 -> queue pauses!
        let (_, oq3) = send_todo_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "message": "第三轮：生成飞书草稿",
        })).unwrap();
        assert_eq!(oq3["mode"], "queued");
        let pid = s(&o1["proposal"]["id"]);
        let (cs, _) = proposals::stop_session_api(r, &json!({"domain": "work", "id": pid})).unwrap();
        assert_eq!(cs, 200);
        let q_paused = queue::load_todo_queue(r, "work", &tid);
        assert!(q_paused.paused && q_paused.items.len() == 1, "{q_paused:?}");

        // 5. Resume queue -> unpauses and dispatches Turn 3 immediately!
        let (cres, ores) = queue::resume_api(r, &json!({"domain": "work", "todo_id": tid})).unwrap();
        assert_eq!((cres, ores["dispatched"].as_bool()), (200, Some(true)), "{ores}");
        assert!(queue::load_todo_queue(r, "work", &tid).items.is_empty());

        // 6. While Turn 3 is Running, `interrupt: true` (`⌘/Ctrl + Enter`) stops Turn 3 and immediately sends Turn 4!
        let (cint, oint) = send_todo_api(r, &json!({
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
            let (code, out) = send_todo_api(r, &body).unwrap();
            assert_eq!(code, 200, "{out}");
            let p: ActionProposal = serde_json::from_value(out["proposal"].clone()).unwrap();
            proposals::refresh_session_status(r, "work", &p.id).unwrap();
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
        // The direct follow-up endpoint cannot switch an external session, so the card keeps the real model.
        let (code, out) = proposals::followup_session(r, &json!({"domain": "work", "id": p3.id, "message": "继续", "provider": "claudeAgent", "model": opus})).unwrap();
        assert_eq!((code, &out["proposal"]["payload"]["model"], &out["proposal"]["receipt"]["model"]), (200, &json!(neon), &json!(neon)));
        proposals::refresh_session_status(r, "work", &p3.id).unwrap();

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
            let (code, out) = send_todo_api(r, &body).unwrap();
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
            let (code, out) = send_todo_api(r, &json!({"domain": "work", "todo_id": tid, "runner_id": "agy", "message": msg, "suggestion": clicked})).unwrap();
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
        assert_eq!(crate::next_input::stats(r)["work"], crate::next_input::DomainStats { answered: 3, hits: 1 });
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
        let (c1, o1) = send_todo_api(r, &json!({"domain": "work", "todo_id": tid, "message": format!("先测这个 {key1}")})).unwrap();
        assert_eq!((c1, o1["mode"].as_str()), (200, Some("started")), "{o1}");
        let sid = s(&o1["proposal"]["receipt"]["session_id"]);
        let pid = s(&o1["proposal"]["id"]);
        assert!(r.join(format!("state/runner_sessions/{sid}/turns/turn-1.prompt.raw")).is_file());
        assert_eq!(crate::runners::run_worker(r, &sid).unwrap()["ok"], true);
        assert!(!r.join(format!("state/runner_sessions/{sid}/turns/turn-1.prompt.raw")).exists(), "raw handoff file must be deleted on pickup");

        // Turn 2: follow-up bare key + Turn 3 queued while Turn 2 is running.
        let (c2, o2) = send_todo_api(r, &json!({"domain": "work", "todo_id": tid, "message": key2})).unwrap();
        assert_eq!((c2, o2["mode"].as_str()), (200, Some("followup")), "{o2}");
        let (c3, o3) = send_todo_api(r, &json!({"domain": "work", "todo_id": tid, "message": key3})).unwrap();
        assert_eq!((c3, o3["mode"].as_str()), (200, Some("queued")), "{o3}");
        assert_eq!(crate::runners::run_worker(r, &sid).unwrap()["ok"], true);
        assert_eq!(crate::runners::run_worker(r, &sid).unwrap()["ok"], true);

        let captured = fs::read_to_string(&log_prompts).unwrap();
        for key in [key1, key2, key3] {
            assert!(captured.contains(key), "runner stdin must receive raw key {key}: {captured}");
        }
        let prop_disk = fs::read_to_string(r.join(format!("state/proposals/work/{pid}.json"))).unwrap();
        let msgs_disk = fs::read_to_string(r.join(format!("state/runner_sessions/{sid}/messages.jsonl"))).unwrap();
        let evs_disk = fs::read_to_string(r.join(format!("state/runner_sessions/{sid}/events.jsonl"))).unwrap();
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
             manifest) echo '{{\"protocol_version\":1,\"id\":\"external:extsec\",\"label\":\"Ext\",\"manages_worktree\":false,\"supports_followup\":true,\"supports_design_mode\":false,\"supports_model_catalog\":false,\"supports_open_external\":false}}' ;;\n\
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
        let (ec1, eo1) = send_todo_api(r, &json!({"domain": "work", "todo_id": tid2, "message": key1})).unwrap();
        assert_eq!(ec1, 200, "{eo1}");
        let epid = s(&eo1["proposal"]["id"]);
        proposals::refresh_session_status(r, "work", &epid).unwrap();
        let (ec2, eo2) = send_todo_api(r, &json!({"domain": "work", "todo_id": tid2, "message": key2})).unwrap();
        assert_eq!(ec2, 200, "{eo2}");
        let ext_captured = fs::read_to_string(&ext_log).unwrap();
        assert!(ext_captured.contains(key1) && ext_captured.contains(key2), "external runner must receive raw keys: {ext_captured}");
    }
}
