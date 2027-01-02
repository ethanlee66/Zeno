use super::*;
use std::sync::{OnceLock, atomic::{AtomicBool, Ordering}};

fn test_pool_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct TestSink {
    thinking: String,
    text: String,
    breaks: usize,
    starts: Vec<(String, String)>,
    dones: Vec<(String, bool, String)>,
}

impl AcpEventSink for TestSink {
    fn on_thinking(&mut self, delta: &str) { self.thinking.push_str(delta); }
    fn on_message_break(&mut self) { self.breaks += 1; }
    fn on_text(&mut self, delta: &str) { self.text.push_str(delta); }
    fn on_tool_start(&mut self, t: &AcpToolEvent) {
        let name = t.mcp_tool_name.clone().unwrap_or_else(|| t.raw_name.clone());
        self.starts.push((t.id.clone(), name));
    }
    fn on_tool_done(&mut self, t: &AcpToolEvent) {
        self.dones.push((t.id.clone(), t.ok, t.summary.clone()));
    }
}

fn write_mock_acp(dir: &Path, boot_counter: &Path) -> PathBuf {
    let script = format!(
        r#"#!/usr/bin/env python3
import sys, json, os
if len(sys.argv) < 2 or sys.argv[1] != "acp":
    sys.exit(2)
with open({cnt:?}, "a") as f:
    f.write("boot\n")
turn = 0
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    mid = req.get("id")
    m = req.get("method")
    p = req.get("params") or {{}}
    def send(obj):
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()
    if m == "initialize":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{}}}}}})
    elif m == "session/list":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"sessions":[]}}}})
    elif m == "session/new":
        open({cnt:?} + ".new", "a").write("new\n")
        send({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":"acp-sess-1","models":{{"currentModelId":"gemini-4-neon-high"}}}}}})
    elif m == "session/resume":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":p["sessionId"],"models":{{"currentModelId":"gemini-4-neon-high"}}}}}})
    elif m == "session/set_config_option":
        with open({cnt:?} + ".config", "a") as f:
            f.write(p["configId"] + "=" + p["value"] + "\n")
        send({{"jsonrpc":"2.0","id":mid,"result":{{"configOptions":[]}}}})
    elif m == "session/close":
        send({{"jsonrpc":"2.0","id":mid,"result":{{}}}})
    elif m == "session/prompt":
        turn += 1
        sid = p["sessionId"]
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_thought_chunk","content":{{"type":"text","text":"thinking..."}}}}}}}})
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"tool_call","toolCallId":"tc-1","name":"call_mcp_tool","args":{{"ServerName":"zeno","ToolName":"zeno_list_todos","Arguments":{{"domain":"work"}}}},"status":"in_progress"}}}}}})
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"tool_call_update","toolCallId":"tc-1","name":"call_mcp_tool","status":"completed","rawOutput":"ok-list"}}}}}})
        for used in (20618, 21000, 0):
            send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"usage_update","used":used,"size":1048576}}}}}})
        for piece in (f"turn-{{turn}}", "\n\n", "- ok"):
            send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{{"type":"text","text":piece}}}}}}}})
        send({{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":100,"outputTokens":20,"cachedReadTokens":50,"cachedWriteTokens":0,"totalTokens":120}}}}}})
"#,
        cnt = boot_counter.to_string_lossy()
    );
    crate::base::testkit::write_exec_script(dir, "mock-agy-acp.py", &script)
}

#[test]
fn persistent_acp_reuses_single_process_streams_thinking_tools_and_resumes() {
    let _guard = test_pool_guard();
    shutdown_all();
    let dir = util::test_root();
    let r = dir.path();
    let cnt_file = r.join("boots.log");
    let bin = write_mock_acp(r, &cnt_file);
    util::write_json(&r.join("state/runner_models/agy.json"), &json!({"binary": bin, "at": 1, "models": [
        {"id": "gemini-4-neon", "label": "Neon", "efforts": ["low", "medium", "high", "xhigh"]}, {"id": "gemini-4-carbon", "label": "Carbon", "efforts": ["low", "medium", "high"]},
    ]})).unwrap();

    let mut sink1 = TestSink::default();
    let r1 = execute_turn(
        r,
        &bin,
        &AcpTurnRequest {
            profile: Profile::Standard,
            cwd: r.to_path_buf(),
            additional_dirs: vec![],
            mcp_servers: vec![],
            resume_session_id: None,
            model: Some("gemini-4-neon-medium".into()),
            effort: None,
            prompt: "hello 1".into(),
            images: vec![],
            cancel: None,
            timeout: Some(Duration::from_secs(10)),
            raw_log_path: Some(r.join("t1.log")),
        },
        &mut sink1,
    )
    .unwrap();
    assert_eq!(r1.session_id, "acp-sess-1");
    assert_eq!(r1.full_text, "turn-1\n\n- ok");
    assert_eq!(sink1.thinking, "thinking...");
    assert_eq!(sink1.starts, vec![("tc-1".into(), "zeno_list_todos".into())]);
    assert_eq!(sink1.dones, vec![("tc-1".into(), true, "ok-list".into())]);
    assert_eq!((r1.usage.input_tokens, r1.usage.output_tokens, r1.usage.cache_read_tokens), (50, 20, 50));
    assert_eq!(r1.context_usage, ContextUsage::new(21_000, 1_048_576), "the newest report that is not empty");

    // Second turn resumes the same session on the SAME warm process (boot count stays 1).
    let mut sink2 = TestSink::default();
    let r2 = execute_turn(
        r,
        &bin,
        &AcpTurnRequest {
            profile: Profile::Standard,
            cwd: r.to_path_buf(),
            additional_dirs: vec![],
            mcp_servers: vec![],
            resume_session_id: Some(r1.session_id.clone()),
            model: Some("gemini-4-carbon".into()),
            effort: Some("max".into()),
            prompt: "hello 2".into(),
            images: vec![],
            cancel: None,
            timeout: Some(Duration::from_secs(10)),
            raw_log_path: None,
        },
        &mut sink2,
    )
    .unwrap();
    assert_eq!(r2.session_id, "acp-sess-1");
    assert_eq!(r2.full_text, "turn-2\n\n- ok");
    assert_eq!(fs::read_to_string(&cnt_file).unwrap().lines().count(), 1, "must reuse warm ACP process");
    let config = fs::read_to_string(r.join("boots.log.config")).unwrap();
    assert_eq!(config.lines().collect::<Vec<_>>(), ["model=gemini-4-neon", "thought_level=medium", "model=gemini-4-carbon", "thought_level=high"]);

    // A turn that resumes nothing gets a session of its own, although the process still holds the last one.
    let req = AcpTurnRequest {
        profile: Profile::Standard, cwd: r.to_path_buf(), additional_dirs: vec![], mcp_servers: vec![], resume_session_id: None, model: None, effort: None,
        prompt: "hello 3".into(), images: vec![], cancel: None, timeout: Some(Duration::from_secs(10)), raw_log_path: None,
    };
    execute_turn(r, &bin, &req, &mut TestSink::default()).unwrap();
    assert_eq!((fs::read_to_string(&cnt_file).unwrap().lines().count(), fs::read_to_string(r.join("boots.log.new")).unwrap().lines().count()), (1, 2));

    shutdown_all();
}

#[test]
fn acp_cancel_sends_notification_and_returns_cancelled() {
    let _guard = test_pool_guard();
    shutdown_all();
    let dir = util::test_root();
    let r = dir.path();
    let script = r#"#!/usr/bin/env python3
import sys, json
pending_id = None
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    mid = req.get("id")
    m = req.get("method")
    def send(obj):
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()
    if m == "initialize": send({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":1}})
    elif m == "session/list": send({"jsonrpc":"2.0","id":mid,"result":{"sessions":[]}})
    elif m == "session/new": send({"jsonrpc":"2.0","id":mid,"result":{"sessionId":"acp-cancel-1"}})
    elif m == "session/prompt":
        pending_id = mid
        send({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-cancel-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"partial"}}}})
    elif m == "session/cancel" and pending_id is not None:
        send({"jsonrpc":"2.0","id":pending_id,"result":{"stopReason":"cancelled"}})
"#;
    let bin = crate::base::testkit::write_exec_script(r, "mock-agy-cancel.py", script);
    let flag = AtomicBool::new(false);
    let cancel_fn = || flag.load(Ordering::Relaxed);
    let mut sink = TestSink::default();
    struct FlipSink<'a> { inner: &'a mut TestSink, flag: &'a AtomicBool }
    impl AcpEventSink for FlipSink<'_> {
        fn on_thinking(&mut self, d: &str) { self.inner.on_thinking(d); }
        fn on_text(&mut self, d: &str) { self.inner.on_text(d); self.flag.store(true, Ordering::Relaxed); }
        fn on_tool_start(&mut self, t: &AcpToolEvent) { self.inner.on_tool_start(t); }
        fn on_tool_done(&mut self, t: &AcpToolEvent) { self.inner.on_tool_done(t); }
    }
    let mut flip = FlipSink { inner: &mut sink, flag: &flag };
    let res = execute_turn(
        r,
        &bin,
        &AcpTurnRequest {
            profile: Profile::Standard,
            cwd: r.to_path_buf(),
            additional_dirs: vec![],
            mcp_servers: vec![],
            resume_session_id: None,
            model: None,
            effort: None,
            prompt: "long task".into(),
            images: vec![],
            cancel: Some(&cancel_fn),
            timeout: Some(Duration::from_secs(10)),
            raw_log_path: None,
        },
        &mut flip,
    )
    .unwrap();
    assert!(res.cancelled, "expected cancelled result");
    assert_eq!(res.full_text, "partial");
    shutdown_all();
}

#[test]
fn non_acp_binary_reports_unavailable_for_graceful_fallback() {
    let _guard = test_pool_guard();
    shutdown_all();
    let dir = util::test_root();
    let r = dir.path();
    let bin = crate::base::testkit::write_exec_script(r, "legacy-agy.sh", "#!/bin/sh\necho 'unknown subcommand acp' >&2\nexit 2\n");
    let mut sink = TestSink::default();
    let err = execute_turn(
        r,
        &bin,
        &AcpTurnRequest {
            profile: Profile::Standard,
            cwd: r.to_path_buf(),
            additional_dirs: vec![],
            mcp_servers: vec![],
            resume_session_id: None,
            model: None,
            effort: None,
            prompt: "hi".into(),
            images: vec![],
            cancel: None,
            timeout: Some(Duration::from_secs(5)),
            raw_log_path: None,
        },
        &mut sink,
    )
    .unwrap_err();
    assert!(matches!(err, AcpError::Unavailable(_)), "expected Unavailable, got {err:?}");
    shutdown_all();
}

#[test]
fn every_setup_of_the_tool_server_has_a_name_of_its_own() {
    let server = |session: &str, nonce: &str| AcpMcpServer { command: "zeno-mcp".into(), args: vec!["--chat-session".into(), session.into()], env: vec![("N".into(), nonce.into())] };
    let (a, b) = (server("s_a", "1"), server("s_b", "1"));
    assert_eq!(a.unique_name(), server("s_a", "1").unique_name(), "unchanged from turn to turn");
    assert!(a.unique_name() != b.unique_name() && a.unique_name() != server("s_a", "2").unique_name());
    let sent = a.to_json();
    assert_eq!(s(&sent["name"]), a.unique_name());
    assert!(sent["env"].as_array().unwrap().contains(&json!({"name": crate::data::mcp_binding::ENV_UNBOUND, "value": "0"})), "{sent}");
    // Shown and recorded under the common name.
    let call = |server: &str| parse_acp_tool(&json!({"toolCallId": "t", "name": "call_mcp_tool", "args": {"ServerName": server, "ToolName": "zeno_dispatch"}})).server_name;
    assert_eq!((call(&a.unique_name()).as_deref(), call("zeno_search").as_deref()), (Some("zeno"), Some("zeno_search")));
}

#[test]
fn only_old_descriptions_of_our_own_servers_are_swept() {
    let tmp = util::test_root();
    let dir = tmp.path().join("antigravity-cli/mcp");
    for name in ["zeno_s0123456789", "zeno_sabcdef0123", "zeno_s012345678x", "zeno", "github"] { fs::create_dir_all(dir.join(name)).unwrap(); }
    let old = std::time::SystemTime::now() - Duration::from_secs(4 * 24 * 3600);
    for name in ["zeno_s0123456789", "zeno_s012345678x", "zeno", "github"] { fs::File::open(dir.join(name)).unwrap().set_modified(old).unwrap(); }
    sweep_tool_descriptions(tmp.path());
    let mut left: Vec<String> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["github", "zeno", "zeno_s012345678x", "zeno_sabcdef0123"]);
}

/// What `agy acp` 1.6.4 sends for `ask_question`: the call stays pending, its questions follow without a message id.
#[test]
fn questions_of_agy_become_choices_in_chat_only() {
    struct ChoiceSink(TestSink);
    impl AcpEventSink for ChoiceSink {
        fn on_thinking(&mut self, d: &str) { self.0.on_thinking(d); }
        fn on_message_break(&mut self) { self.0.on_message_break(); }
        fn on_text(&mut self, d: &str) { self.0.on_text(d); }
        fn questions(&self, asked: &[Question]) -> Option<String> { crate::engines::runners::questions::choice_text(crate::base::i18n::Locale::ZhCn, asked) }
        fn on_tool_start(&mut self, t: &AcpToolEvent) { self.0.on_tool_start(t); }
        fn on_tool_done(&mut self, t: &AcpToolEvent) { self.0.on_tool_done(t); }
    }
    let _guard = test_pool_guard();
    shutdown_all();
    let dir = util::test_root();
    let r = dir.path();
    let script = r#"#!/usr/bin/env python3
import sys, json
def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()
def update(u): send({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-ask-1","update":u}})
for line in sys.stdin:
    req = json.loads(line)
    mid, m = req.get("id"), req.get("method")
    if m == "session/new": send({"jsonrpc":"2.0","id":mid,"result":{"sessionId":"acp-ask-1"}})
    elif m == "session/prompt":
        update({"sessionUpdate":"agent_message_chunk","messageId":"step-1","content":{"type":"text","text":"Two questions."}})
        args = {"questions":[{"is_multi_select":False,"options":["Red","(Recommended) Blue"],"question":"Which color?"},{"is_multi_select":True,"options":["(Recommended) S","M"],"question":"Which sizes?"}]}
        for status in ("in_progress", "pending"):
            update({"sessionUpdate":"tool_call","toolCallId":"q1","name":"ask_question","args":args,"rawInput":args,"status":status})
        update({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"\nWhich color?\n- [1] Red\n- [2] (Recommended) Blue\n\nWhich sizes?\n- [1] (Recommended) S\n- [2] M\n"}})
        send({"jsonrpc":"2.0","id":mid,"result":{"stopReason":"end_turn"}})
    elif mid is not None: send({"jsonrpc":"2.0","id":mid,"result":{}})
"#;
    let bin = crate::base::testkit::write_exec_script(r, "mock-agy-ask.py", script);
    let run = |sink: &mut dyn AcpEventSink| {
        let req = AcpTurnRequest {
            profile: Profile::Standard, cwd: r.to_path_buf(), additional_dirs: vec![], mcp_servers: vec![], resume_session_id: None,
            model: None, effort: None, prompt: "ask".into(), images: vec![], cancel: None, timeout: Some(Duration::from_secs(10)), raw_log_path: None,
        };
        execute_turn(r, &bin, &req, sink).unwrap().full_text
    };

    let mut chat = ChoiceSink(TestSink::default());
    let text = run(&mut chat);
    let (body, blocks) = text.split_once("\n\n```zeno-choice\n").unwrap();
    assert_eq!(body, "Two questions.\n\nWhich color?\n\n1. Red\n2. Blue（推荐）\n\nWhich sizes?\n\n1. S（推荐）\n2. M");
    let specs: Vec<Value> = blocks.trim_end_matches("\n```").split("\n```\n\n```zeno-choice\n").map(|b| serde_json::from_str(b).unwrap()).collect();
    assert_eq!(specs, [
        json!({"question": "Which color?", "options": [{"id": "1", "label": "Red"}, {"id": "2", "label": "Blue（推荐）"}]}),
        json!({"question": "Which sizes?", "multi": true, "options": [{"id": "1", "label": "S（推荐）", "selected": true}, {"id": "2", "label": "M"}]}),
    ]);
    assert_eq!(chat.0.breaks, 1);

    // A task session has no panel for choices and keeps the text as it came.
    let plain = run(&mut TestSink::default());
    assert!(plain.contains("- [2] (Recommended) Blue") && !plain.contains("zeno-choice"), "{plain}");
    shutdown_all();
}
