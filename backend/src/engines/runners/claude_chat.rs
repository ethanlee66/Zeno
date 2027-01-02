//! Ask Zeno chat adapter over the resident `claude_pool`:
//! skips the ~4 s cold start on follow-ups, hot-switches model/effort via `control_request`, and routes `Review`-mode
//! approvals directly over `--permission-prompt-tool stdio` (`can_use_tool` -> `chat_permissions::broker()`).
use super::{
    claude_pool::{self, ClaudeTurnRequest, HotControls, PermissionCancelHandler, PermissionHandler},
    resident::{self, Steers},
};
use crate::{
    base::{events, platform, runtime, util::{self, Result, trim_opt}},
    data::{
        chat_permissions,
        chat_runs::ClaudeSteerPipe,
        chat_turns,
        git_tools,
        mcp_binding,
        records::{chat::ChatPermissionMode, runner::valid_session_id},
    },
    engines::brain::{
        BrainConfig,
        providers::{
            self, ChatChannels, ChatImages, ChatStreamEvent, ClaudePermissionTransport, CliRunResult,
            STRIPPED_ENV, StreamLineDecoder,
        },
    },
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

struct ChatPipeSteers(Option<Arc<ClaudeSteerPipe>>);

impl Steers for ChatPipeSteers {
    fn waiting(&mut self) -> Vec<(String, String)> {
        self.0.as_ref().map(|p| p.take_queued()).unwrap_or_default()
    }
    fn delivered(&mut self, id: &str, _answered: Option<&str>) {
        if let Some(p) = &self.0 { p.mark_acked(id); }
    }
    fn refused(&mut self, _id: &str) {}
}

/// Deterministic private MCP config path per chat session so `claude_protected_rules(root, mcp)` keeps a stable
/// `--settings` / `--disallowedTools` fingerprint across warm turns of the same session.
fn stable_chat_mcp_path(session_id: &str) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("zeno-claude-chat-mcp-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| format!("创建 claude MCP 临时目录失败：{e}"))?;
    platform::set_private_dir(&dir);
    let key = util::sha256(session_id.trim(), 24);
    Ok(dir.join(format!("{key}.json")))
}

fn build_chat_mcp_doc(root: &Path, session_id: &str, channels: &ChatChannels) -> Value {
    let mut mcp_args = vec![
        "--root".into(), root.to_string_lossy().into_owned(),
        "--actor".into(), "chat".into(),
    ];
    if !session_id.trim().is_empty() {
        mcp_args.extend(["--chat-session".into(), session_id.trim().into()]);
    }
    if let Some(bsid) = channels.bind_session_id.as_deref().filter(|s| valid_session_id(s)) {
        mcp_args.extend(["--bind-session-id".into(), bsid.into()]);
    }
    let mut server = json!({"command": providers::mcp_binary_path().to_string_lossy(), "args": mcp_args});
    // Stable topic nonce across turns (matching `agy_acp::chat`): `Review` approvals go via `--permission-prompt-tool stdio`,
    // so no per-turn permission nonce needs to live in the MCP server's environment.
    if let Some(url) = chat_turns::url() {
        server["env"] = json!({
            mcp_binding::ENV_NONCE: chat_turns::nonce_of(session_id),
            mcp_binding::ENV_URL: url,
        });
    }
    json!({"mcpServers": {"zeno": server}})
}

fn build_stdio_permission_handlers(
    cfg: &BrainConfig,
    session_id: &str,
    channels: &ChatChannels,
) -> (Option<PermissionHandler>, Option<PermissionCancelHandler>) {
    if cfg.chat_permission_mode != ChatPermissionMode::Review {
        return (None, None);
    }
    let nonce = channels.permission.as_ref().map(|p| p.nonce.clone()).unwrap_or_default();
    let sid = session_id.to_string();
    let req_nonce = nonce.clone();
    let on_request: PermissionHandler = Arc::new(move |tool_name: &str, input: &Value, tool_use_id: &str| {
        if req_nonce.is_empty() {
            return json!({"behavior": "deny", "message": chat_permissions::NON_INTERACTIVE_MESSAGE});
        }
        chat_permissions::broker().request(&json!({
            "nonce": req_nonce,
            "session": sid,
            "tool_name": tool_name,
            "input": input,
            "tool_use_id": tool_use_id,
        }))
    });
    let on_cancel: PermissionCancelHandler = Arc::new(move |tool_use_id: &str| {
        chat_permissions::broker().cancel_tool_use(&nonce, tool_use_id);
    });
    (Some(on_request), Some(on_cancel))
}

fn chat_hot_controls(cfg: &BrainConfig) -> HotControls {
    HotControls {
        model: trim_opt(Some(&cfg.model)).map(str::to_string),
        effort: trim_opt(Some(&cfg.effort)).map(str::to_string),
    }
}

/// Runs an Ask Zeno `claude` turn over the resident `claude_pool` when resident mode is active and the session is
/// persistent (`channels.session_resume.is_some()`). Returns `None` to fall back to one-shot `execute_chat`.
#[allow(clippy::too_many_arguments)]
pub fn try_execute_chat_claude(
    root: &Path,
    cfg: &BrainConfig,
    prompt: &str,
    images: &ChatImages,
    session_id: &str,
    channels: &ChatChannels,
    cancel: Option<&(dyn Fn() -> bool + Sync)>,
    steer: Option<Arc<ClaudeSteerPipe>>,
    on_event: &mut dyn FnMut(ChatStreamEvent),
) -> Option<Result<CliRunResult>> {
    if !resident::enabled() || channels.session_resume.is_none() || session_id.trim().is_empty() {
        return None;
    }
    execute_chat_pooled(root, cfg, prompt, images, session_id, channels, cancel, steer, on_event)
}

/// Core pooled chat execution (exposed for unit tests without requiring global `resident::enable`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_chat_pooled(
    root: &Path,
    cfg: &BrainConfig,
    prompt: &str,
    images: &ChatImages,
    session_id: &str,
    channels: &ChatChannels,
    cancel: Option<&(dyn Fn() -> bool + Sync)>,
    steer: Option<Arc<ClaudeSteerPipe>>,
    on_event: &mut dyn FnMut(ChatStreamEvent),
) -> Option<Result<CliRunResult>> {
    let binary = match providers::chat_binary(root, cfg, "claude") {
        Some(b) => b,
        None => return Some(Err("未找到 CLI 可执行文件：claude（请确认已安装并在 PATH / 自定义路径中可用）".into())),
    };
    let mut access = match providers::chat_turn_access_with_extra(root, session_id, images, &channels.extra_read_dirs) {
        Ok(a) => a,
        Err(e) => return Some(Err(e)),
    };
    let wt_slot = channels
        .bind_session_id
        .as_deref()
        .filter(|sid| valid_session_id(sid) && matches!(cfg.chat_permission_mode, ChatPermissionMode::Sandbox | ChatPermissionMode::FullAccess))
        .map(|sid| git_tools::session_worktree_slot(root, sid));
    if let Some(slot) = &wt_slot {
        let _ = fs::create_dir_all(slot);
        if !access.read_dirs.contains(slot) { access.read_dirs.push(slot.clone()); }
        if !access.writable_dirs.contains(slot) { access.writable_dirs.push(slot.clone()); }
        if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(slot) {
            sc.allow_read.push(slot.clone());
        }
        for gd in &access.writable_dirs {
            if !access.read_dirs.contains(gd) { access.read_dirs.push(gd.clone()); }
            if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(gd) {
                sc.allow_read.push(gd.clone());
            }
        }
    }
    let mcp_path = match stable_chat_mcp_path(session_id) {
        Ok(p) => p,
        Err(e) => return Some(Err(e)),
    };
    let mcp_doc = build_chat_mcp_doc(root, session_id, channels);
    let mcp_json = serde_json::to_string_pretty(&mcp_doc).unwrap_or_else(|_| mcp_doc.to_string());

    let resume_ref = channels.session_resume.as_ref().map(|opt| opt.as_deref());
    let inv = match providers::build_claude_chat_invocation_with_transport(
        root,
        cfg,
        &binary,
        &access,
        &mcp_path,
        prompt,
        &images.files,
        resume_ref,
        ClaudePermissionTransport::Stdio,
        true,
    ) {
        Ok(inv) => inv,
        Err(e) => {
            if let Some(slot) = &wt_slot { let _ = fs::remove_dir(slot); }
            return Some(Err(e));
        }
    };

    let mut env = providers::cli_env(root);
    providers::apply_claude_runtime_env(&mut env);
    env.insert("MCP_TOOL_TIMEOUT".into(), providers::CHAT_MCP_TOOL_TIMEOUT_MS.to_string());

    if let Some(p) = &steer { p.enable_pooled(); }
    let mut steers = ChatPipeSteers(steer.clone());
    let (permission_handler, permission_cancel) = build_stdio_permission_handlers(cfg, session_id, channels);
    let timeout = (cfg.timeout_seconds > 0).then(|| Duration::from_secs(cfg.timeout_seconds));
    let req = ClaudeTurnRequest {
        session_key: format!("chat:{}", session_id.trim()),
        binary,
        cwd: root.to_path_buf(),
        args: inv.args,
        env,
        strip_env: STRIPPED_ENV,
        owned_files: vec![mcp_path.clone()],
        write_files: vec![(mcp_path, mcp_json)],
        mcp_fingerprint: Some(mcp_doc.to_string()),
        hot_controls: Some(chat_hot_controls(cfg)),
        permission_handler,
        permission_cancel,
        fetch_context_usage: true,
        stdin_line: inv.stdin.unwrap_or_else(|| claude_pool::user_message_line(prompt)),
        cancel,
        timeout,
    };

    let started = Instant::now();
    let mut decoder = StreamLineDecoder::default();
    let (mut saw_stream, mut saw_result) = (false, false);
    let pool_res = claude_pool::execute_turn(root, &req, &mut steers, |line| {
        let (evs, keep) = decoder.decode("claude", line);
        let trimmed = line.trim();
        if !keep {
            saw_stream = true;
        } else if trimmed.starts_with('{') && serde_json::from_str::<Value>(trimmed).is_ok_and(|d| d["type"] == "result" || (d["type"].is_null() && d.get("result").is_some())) {
            saw_result = true;
        }
        for ev in evs {
            on_event(ev);
        }
    });
    if let Some(slot) = &wt_slot { let _ = fs::remove_dir(slot); }

    let out = match pool_res {
        Ok(out) => {
            if let Some(p) = &steer { p.close_pooled(); }
            out
        }
        Err(e) => {
            if let Some(p) = &steer { p.disable_pooled(); }
            events::eprint("warn", &format!("claude chat persistent pool error, falling back: {}", events::redact(&e, 200)));
            return None;
        }
    };

    let cancelled = out.exit_code == runtime::CANCELLED_EXIT_CODE && cancel.is_some_and(|c| c());
    let mut parsed = providers::parse_output_full("claude", out.exit_code, &out.stdout, &out.stderr);
    if parsed.ok && !cancelled && parsed.full_text.trim().is_empty() {
        parsed.ok = false;
        parsed.summary.clear();
        parsed.error = Some("模型未生成回复，请重试或切换引擎。".into());
    }
    let dur = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let mut res = CliRunResult::from_parsed(parsed, out.exit_code, dur, inv.preview, cancelled);
    res.context_usage = out.context_usage;
    if res.exit_code == 0 && !res.cancelled && saw_stream && !saw_result {
        res.ok = false;
        res.summary.clear();
        res.full_text.clear();
        res.error = Some(format!("claude 未返回最终结果（exit code {}）", res.exit_code));
    }
    Some(Ok(res))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        base::testkit::write_exec_script,
        data::chat_permissions::{self, ChatEventSink},
        engines::brain::providers::ChatPermissionChannel,
    };
    use std::sync::{Mutex, atomic::AtomicBool};

    #[derive(Default)]
    struct CaptureSink { events: Mutex<Vec<(String, Value)>>, closed: AtomicBool }
    impl ChatEventSink for CaptureSink {
        fn send(&self, event: &str, payload: Value) -> bool {
            self.events.lock().unwrap().push((event.into(), payload));
            !self.closed.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn is_closed(&self) -> bool { self.closed.load(std::sync::atomic::Ordering::SeqCst) }
        fn permission_url(&self) -> Option<String> { None }
    }

    #[test]
    fn pooled_chat_reuses_process_hot_switches_approves_over_stdio_and_steers() {
        let _g = claude_pool::test_guard();
        claude_pool::shutdown_all();
        let root = util::test_root();
        let r = root.path();
        let boots = r.join("chat-boots.log");
        let argv_log = r.join("chat-argv.log");
        let stub = write_exec_script(r, "mock-claude-chat.py", &format!(
            r#"#!/usr/bin/env python3
import sys, json
with open({boots:?}, "a") as f: f.write("boot\n")
with open({argv:?}, "a") as f: f.write(" ".join(sys.argv[1:]) + "\n")
model, effort = "sonnet", "medium"
def out(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    doc = json.loads(line)
    if doc.get("type") == "control_request":
        rid = doc["request_id"]
        req = doc["request"]
        if req["subtype"] == "set_model":
            model = req["model"]
            out({{"type": "control_response", "response": {{"subtype": "success", "request_id": rid, "response": {{"model": model}}}}}})
        elif req["subtype"] == "apply_flag_settings":
            effort = req["settings"].get("effortLevel", effort)
            out({{"type": "control_response", "response": {{"subtype": "success", "request_id": rid}}}})
        else:
            out({{"type": "control_response", "response": {{"subtype": "success", "request_id": rid}}}})
    elif doc.get("type") == "user":
        text = doc["message"]["content"][-1]["text"]
        if text == "need-perm":
            out({{"type": "control_request", "request_id": "p_req_1", "request": {{"subtype": "can_use_tool", "tool_name": "Bash", "input": {{"command": "git status"}}, "tool_use_id": "tu_chat_1"}}}})
            reply = json.loads(sys.stdin.readline().strip())
            beh = reply["response"]["response"]["behavior"]
            out({{"type": "stream_event", "parent_tool_use_id": None, "event": {{"type": "content_block_delta", "delta": {{"type": "text_delta", "text": f"perm={{beh}}"}}}}}})
            out({{"type": "result", "subtype": "success", "is_error": False, "session_id": "csid-1", "result": f"perm={{beh}}|{{model}}|{{effort}}"}})
        elif text == "need-steer":
            out({{"type": "stream_event", "parent_tool_use_id": None, "event": {{"type": "content_block_delta", "delta": {{"type": "text_delta", "text": "PART1"}}}}}})
            steer = json.loads(sys.stdin.readline().strip())
            out(dict(steer, isReplay=True, parent_tool_use_id=None))
            st_text = steer["message"]["content"][0]["text"]
            out({{"type": "stream_event", "parent_tool_use_id": None, "event": {{"type": "content_block_delta", "delta": {{"type": "text_delta", "text": "PART2"}}}}}})
            out({{"type": "result", "subtype": "success", "is_error": False, "session_id": "csid-1", "result": f"steered:{{st_text}}|{{model}}|{{effort}}"}})
"#,
            boots = boots.to_string_lossy(),
            argv = argv_log.to_string_lossy(),
        ));

        let sid = "s_pooled_chat_1";
        let sink = Arc::new(CaptureSink::default());
        let guard = chat_permissions::broker().register_run_with_cancel(sid, Some(sink.clone()), &[r.to_path_buf()], &[], None);
        let nonce = guard.nonce.clone();
        let decider = {
            let sink = sink.clone();
            std::thread::spawn(move || {
                for _ in 0..200 {
                    let req_id = sink.events.lock().unwrap().iter()
                        .find(|(e, _)| e == "permission_request")
                        .and_then(|(_, v)| v["request_id"].as_str().map(str::to_string));
                    if let Some(rid) = req_id {
                        let (code, _) = chat_permissions::broker().decide(&json!({"session_id": sid, "request_id": rid, "decision": "allow_once"}));
                        assert_eq!(code, 200);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                panic!("never received stdio permission_request");
            })
        };

        let mut cfg = BrainConfig {
            provider: "claude".into(),
            binary: stub.to_string_lossy().into(),
            model: "sonnet".into(),
            effort: "medium".into(),
            chat_permission_mode: ChatPermissionMode::Review,
            timeout_seconds: 30,
            ..Default::default()
        };
        let mut channels = ChatChannels {
            permission: Some(ChatPermissionChannel { nonce, url: String::new() }),
            session_resume: Some(None),
            ..Default::default()
        };
        let mut ev1 = vec![];
        let res1 = execute_chat_pooled(r, &cfg, "need-perm", &ChatImages::default(), sid, &channels, None, None, &mut |e| ev1.push(e)).unwrap().unwrap();
        decider.join().unwrap();
        drop(guard);
        assert!(res1.ok && res1.full_text == "perm=allow|sonnet|medium", "{:?} {}", res1.error, res1.full_text);
        let argv = fs::read_to_string(&argv_log).unwrap();
        assert!(argv.contains("--permission-prompt-tool stdio"), "{argv}");
        assert!(argv.contains("--thinking-display summarized"), "{argv}");

        // Turn 2: resume same session, switch model + effort, and send a mid-turn steer!
        cfg.model = "opus".into();
        cfg.effort = "high".into();
        channels.permission = None;
        channels.session_resume = Some(Some("csid-1".into()));
        let pipe = Arc::new(ClaudeSteerPipe::default());
        let steer_id = "22222222-2222-4222-8222-222222222222";
        let mut ev2 = vec![];
        let res2 = execute_chat_pooled(r, &cfg, "need-steer", &ChatImages::default(), sid, &channels, None, Some(pipe.clone()), &mut |e| {
            if e == ChatStreamEvent::TextDelta("PART1".into()) {
                assert!(pipe.send(steer_id, "add banana"));
            }
            ev2.push(e);
        }).unwrap().unwrap();
        assert!(res2.ok && res2.full_text == "steered:add banana|opus|high", "{:?} {}", res2.error, res2.full_text);
        assert!(ev2.contains(&ChatStreamEvent::SteerAck(steer_id.into())), "{ev2:?}");
        assert!(pipe.undelivered().is_empty() && pipe.is_closed());
        assert_eq!(fs::read_to_string(&boots).unwrap().lines().count(), 1, "turn 2 must reuse warm chat process without cold start");
        claude_pool::shutdown_all();
    }
}
