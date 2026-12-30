use super::*;
use super::{access::{agy_binding_warning_at, claude_scope_rules, home_dir}, chat::{CLAUDE_CHAT_TOOLS, chat_timeout}, invoke::{batch_argv_rejects, push_opencode_prompt}, parse::StreamLineDecoder};
use crate::{brain::scope_paths, chat_runs::{ClaudeSteerPipe, STEER_IDLE_CLOSE}, records::chat::ChatPermissionMode, util::{self, redact_secrets}};
use std::time::Duration;

#[test]
fn opencode_prompt_goes_to_a_temp_file_on_windows() {
    let prompt = "line 1\r\nline 2";
    let mut args = vec!["opencode".to_string()];
    assert!(push_opencode_prompt(&mut args, prompt, false).unwrap().is_none());
    assert_eq!(args, ["opencode", prompt]);
    let mut args = vec!["opencode".to_string()];
    let f = push_opencode_prompt(&mut args, prompt, true).unwrap().unwrap();
    let path = f.to_path_buf();
    assert_eq!(&args[1..], ["Follow the full task instructions in the attached file.", "-f", &*path.to_string_lossy()]);
    assert!(args.iter().all(|a| !a.contains(['\r', '\n'])));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), prompt);
    drop(f);
    assert!(!path.exists());
    assert!(batch_argv_rejects(Path::new(r"C:\npm\x.CMD"), "a\nb", true) && batch_argv_rejects(Path::new("x.bat"), "a\rb", true));
    assert!(!batch_argv_rejects(Path::new("x.cmd"), "a\nb", false) && !batch_argv_rejects(Path::new("x.cmd"), "ab", true));
    assert!(!batch_argv_rejects(Path::new("x.exe"), "a\nb", true));
}

#[test]
fn claude_path_rule_uses_posix_form_for_windows_paths() {
    assert_eq!(claude_path_rule("Read", r"C:\Users\you\ZenoData\todos\a.md"), "Read(//c/Users/you/ZenoData/todos/a.md)");
    assert_eq!(claude_path_rule("Edit", r"\\?\D:\data\x"), "Edit(//d/data/x)");
    assert_eq!(claude_path_rule("Read", r"C:\Users\you\**"), "Read(//c/Users/you/**)");
    assert_eq!(claude_path_rule("Read", "C:"), "Read(//c)");
    assert_eq!(claude_path_rule("Read", "C:foo"), "Read(C:foo)");
    assert_eq!(claude_scope_rules("Read", &[PathBuf::from(r"C:\Users\you")]), ["Read(//c/Users/you)", "Read(//c/Users/you/**)"]);
    assert_eq!(claude_path_rule("Read", "/abs/p"), "Read(//abs/p)");
    assert_eq!(claude_path_rule("Edit", "~/.claude/**"), "Edit(~/.claude/**)");
    assert_eq!(claude_path_rule("Read", "**/.env"), "Read(//**/.env)");
    assert_eq!(claude_path_rule("Read", "rel/p"), "Read(rel/p)");
}

#[test]
fn agy_global_mcp_without_binding_file_is_flagged() {
    let tmp = util::test_root();
    let path = tmp.path().join("mcp_config.json");
    let (agy, claude) = (BrainConfig { provider: "agy".into(), ..Default::default() }, BrainConfig { provider: "claude".into(), ..Default::default() });
    assert!(agy_binding_warning_at(&agy, &path).is_none(), "missing file");
    for (doc, flagged) in [
        (json!({}), false),
        (json!({"mcpServers": {"other": {"command": "x"}}}), false),
        (json!({"mcpServers": {"zeno": {"command": "zeno-mcp", "args": ["--root", "/r"]}}}), true),
        (json!({"mcpServers": {"zeno": {"command": "zeno-mcp"}}}), true),
        (json!({"mcpServers": {"zeno": {"command": "zeno-mcp", "args": ["--root", "/r", "--binding-file", "/b.json"]}}}), false),
    ] {
        util::write_json(&path, &doc).unwrap();
        assert_eq!(agy_binding_warning_at(&agy, &path).is_some(), flagged, "{doc}");
        assert!(agy_binding_warning_at(&claude, &path).is_none());
    }
}
use crate::testkit::write_exec_script;

fn chat_cfg(provider: &str) -> BrainConfig {
    BrainConfig {
        provider: provider.into(), model: "m1".into(), effort: "high".into(),
        extra_args: vec!["--dangerously-skip-permissions".into(), "--add-dir".into(), "/".into()],
        ..Default::default()
    }
}

fn test_access() -> ChatAccess {
    ChatAccess {
        read_dirs: vec![PathBuf::from("/data/zeno"), PathBuf::from("/code/repo-a")],
        secrets: CHAT_SECRET_PATHS.iter().map(|p| (*p).into()).chain(["/keys/wechat.json".into()]).collect(),
        scope: None,
        ..Default::default()
    }
}

fn values_after<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
    let Some(pos) = args.iter().position(|a| a == flag) else { return vec![] };
    args[pos + 1..].iter().take_while(|a| !a.starts_with("--")).map(String::as_str).collect()
}

fn stream_fixture() -> Vec<String> {
    let delta = |text: &str| json!({"type":"stream_event","parent_tool_use_id":null,"session_id":"x","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}}).to_string();
    vec![
        json!({"type":"system","subtype":"init","model":"claude-x","tools":["Read"]}).to_string(),
        json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start","message":{"id":"m1"}}}).to_string(),
        delta("你好"),
        delta("，世界"),
        json!({"type":"stream_event","parent_tool_use_id":"toolu_1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"SUBAGENT"}}}).to_string(),
        json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{\"a\""}}}).to_string(),
        json!({"type":"assistant","message":{"content":[{"type":"text","text":"你好，世界"}]}}).to_string(),
        json!({"type":"user","message":{"content":[{"type":"tool_result","content":"x".repeat(50_000)}]}}).to_string(),
        json!({"type":"result","subtype":"success","is_error":false,"result":"最终回答","num_turns":2,"total_cost_usd":0.02,"modelUsage":{"claude-x":{"inputTokens":10,"outputTokens":20}}}).to_string(),
    ]
}

#[test]
fn claude_resolved_model_prefers_main_model_over_helper() {
    let stdout = r#"{"type":"result","is_error":false,"result":"ok","num_turns":1,"total_cost_usd":0.0123,"usage":{"input_tokens":1,"output_tokens":480},"modelUsage":{"claude-haiku-x":{"inputTokens":300,"outputTokens":12,"cacheReadInputTokens":0,"cacheCreationInputTokens":0},"claude-sonnet-x":{"inputTokens":9,"outputTokens":480,"cacheReadInputTokens":20000,"cacheCreationInputTokens":1500}}}"#;
    let p = parse_output_full("claude", 0, stdout, "");
    assert_eq!(p.resolved_model, "claude-sonnet-x");
    assert_eq!((p.usage.input_tokens, p.usage.output_tokens, p.usage.cache_read_tokens, p.usage.cache_write_tokens, p.usage.calls, p.usage.metered), (309, 492, 20000, 1500, 1, true));
    assert_eq!((p.usage.cost_usd, p.cost_usd), (Some(0.0123), Some(0.0123)));
}

#[test]
fn cli_usage_codex_last_turn_and_unknown_engines_unmetered() {
    let p = parse_output_full("codex", 0, "{\"type\":\"thread.started\"}\n{\"type\":\"item.completed\",\"item\":{\"text\":\"done\"}}\n{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1200,\"cached_input_tokens\":1000,\"output_tokens\":80}}\n", "");
    assert!(p.ok);
    assert_eq!((p.usage.input_tokens, p.usage.cache_read_tokens, p.usage.output_tokens, p.usage.metered), (200, 1000, 80, true));
    let p = parse_output_full("agy", 0, r#"{"status":"SUCCESS","response":"hi"}"#, "");
    assert!(p.ok && !p.usage.metered && p.usage.calls == 1);
    assert!(!parse_output_full("custom", 0, "plain text", "").usage.metered);
}

#[test]
fn agy_missing_result_does_not_surface_protocol_json_as_an_answer() {
    for output in ["", r#"{"event":"init","init":{"model":"m1"}}"#] {
        let p = parse_output_full("agy", 0, output, "");
        assert!(!p.ok && p.full_text.is_empty() && p.error.unwrap().contains("未返回最终结果"));
    }
}

#[test]
fn agy_full_access_settings_are_passed_to_the_process() {
    let root = util::test_root();
    let stub = write_exec_script(root.path(), "fake-agy.sh", "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do if [ \"$1\" = \"--settings\" ]; then shift; cat \"$1\" > captured-settings.json; fi; shift; done\ncat > captured-prompt.txt\nprintf '%s' \"$ZENO_CHAT_SESSION\" > captured-session.txt\nprintf '%s' \"$ZENO_MCP_ACTOR\" > captured-actor.txt\nprintf '%s|%s' \"$ZENO_CHAT_DISPATCH_NONCE\" \"$ZENO_CHAT_DISPATCH_URL\" > captured-spawn.txt\nprintf '%s\\n' '{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"ok\"}}'\n");
    let cfg = BrainConfig { provider: "agy".into(), binary: stub.to_string_lossy().into(), chat_permission_mode: ChatPermissionMode::FullAccess, ..Default::default() };
    let spawn = ChatDispatchChannel { nonce: "sp4wn-agy".into(), url: "http://127.0.0.1:9/api/chat/dispatch".into() };
    let res = execute_chat(root.path(), &cfg, "hello", &Default::default(), "s_fullagy", &ChatChannels { dispatch: Some(spawn), ..Default::default() }, &Default::default()).unwrap();
    assert!(res.ok && res.full_text == "ok", "{:?}", res.error);
    let st = util::read_json(&root.path().join("captured-settings.json"));
    assert_eq!((&st["allowNonWorkspaceAccess"], &st["enableTerminalSandbox"], &st["permissions"]["deny"]), (&json!(true), &json!(false), &json!([])));
    assert_eq!(util::read_json(&root.path().join("captured-prompt.txt"))["message"]["content"], "hello");
    assert_eq!(util::read_text(&root.path().join("captured-session.txt")).unwrap(), "s_fullagy", "agy's MCP server learns the chat session from the env");
    assert_eq!(util::read_text(&root.path().join("captured-actor.txt")).unwrap(), "chat", "agy's MCP server learns it serves a chat run from the env");
    assert_eq!(util::read_text(&root.path().join("captured-spawn.txt")).unwrap(), "sp4wn-agy|http://127.0.0.1:9/api/chat/dispatch", "agy's MCP server gets the spawn channel from the env");
}

#[test]
fn full_access_chat_uses_cli_bypass_without_zeno_restrictions() {
    let access = test_access();
    let mode = ChatPermissionMode::FullAccess;
    let st = agy_chat_settings(&access, mode);
    assert_eq!((&st["permissions"]["deny"], &st["allowNonWorkspaceAccess"], &st["enableTerminalSandbox"]), (&json!([]), &json!(true), &json!(false)));
    for provider in ["claude", "agy"] {
        let mut cfg = chat_cfg(provider);
        cfg.chat_permission_mode = mode;
        let inv = build_chat_invocation(&cfg, Path::new("/usr/bin/true"), &access, Some(Path::new("/tmp/mcp.json")), Some(Path::new("/tmp/agy.json")), "hello", &[]).unwrap();
        assert_eq!(inv.args.iter().filter(|a| *a == "--dangerously-skip-permissions").count(), 1);
        for flag in ["--sandbox", "--permission-prompt-tool", "--permission-mode", "--disallowedTools", "/"] {
            assert!(!inv.args.iter().any(|a| a == flag), "{provider}: {flag}");
        }
        if provider == "claude" {
            assert_eq!((values_after(&inv.args, "--tools"), values_after(&inv.args, "--setting-sources")), (vec!["default"], vec![""]));
            let doc: Value = serde_json::from_str(values_after(&inv.args, "--settings")[0]).unwrap();
            assert_eq!(doc["sandbox"]["enabled"], false);
            assert!(doc.get("permissions").is_none());
        }
        let root = util::test_root();
        cfg.extra_args.clear();
        let bg = build_invocation(root.path(), &cfg, Path::new("/usr/bin/true"), Path::new("/tmp/mcp.json"), Some(Path::new("/tmp/agy.json")), "hello", "personal", false, &Default::default()).unwrap();
        assert!(!bg.args.iter().any(|a| a == "--dangerously-skip-permissions"));
    }
}

#[test]
fn claude_chat_invocation_prompts_for_risky_calls() {
    let (bin, access, mcp) = (Path::new("/usr/bin/true"), test_access(), Path::new("/tmp/chat-mcp.json"));
    let claude = build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(mcp), None, "hello", &[]).unwrap();
    let a = &claude.args;
    let pos = |f: &str| a.iter().position(|x| x == f).unwrap();
    assert_eq!(values_after(a, "--output-format"), vec!["stream-json"]);
    assert!(pos("--verbose") < pos("--tools") && pos("--include-partial-messages") < pos("--tools"));
    assert_eq!((values_after(a, "--permission-mode"), values_after(a, "--permission-prompt-tool"), values_after(a, "--setting-sources")),
        (vec!["default"], vec!["mcp__zeno__permission_prompt"], vec!["project"]));
    assert!(!a.iter().any(|x| x == "dontAsk" || x == "--permission-prompts"));
    assert_eq!((values_after(a, "--add-dir"), values_after(a, "--mcp-config"), values_after(a, "--tools")),
        (vec!["/code/repo-a"], vec!["/tmp/chat-mcp.json"], vec![CLAUDE_CHAT_TOOLS]));
    assert!(a.iter().any(|x| x == "--strict-mcp-config"));
    let allowed = values_after(a, "--allowedTools")[0];
    for want in ["mcp__zeno__zeno_add_todo", "mcp__zeno__zeno_calendar_events", "mcp__zeno__zeno_draft_reply"] {
        assert!(allowed.contains(want));
    }
    assert!(!allowed.contains("permission_prompt") && !allowed.contains("Bash") && !allowed.split(',').any(|t| t == "Read" || t == "Edit"));
    let denied = values_after(a, "--disallowedTools");
    for want in [
        "NotebookEdit", "Task", "Agent", "Edit(//data/zeno/.claude/**)", "Write(//data/zeno/config/**)",
        "Edit(//data/zeno/state/decisions.json)", "Edit(//data/zeno/state/chat_actions.log)",
        "Edit(//data/zeno/CLAUDE.md)", "Write(//data/zeno/CLAUDE.local.md)", "Edit(//data/zeno/.agents/**)",
        "Edit(~/.claude/**)", "Edit(//tmp/chat-mcp.json)",
    ] {
        assert!(denied.contains(&want), "missing deny {want}");
    }
    assert!(!denied.iter().any(|d| *d == "Bash" || d.starts_with("Read(")));
    let settings: Value = serde_json::from_str(values_after(a, "--settings")[0]).unwrap();
    let perms = &settings["permissions"];
    assert!(perms.get("blockReadsOutsideWorkingDirectories").is_none());
    let ask: Vec<&str> = perms["ask"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    for want in [
        "Read(~/.ssh/**)", "Read(~/.config/**)", "Read(~/.aws/**)", "Read(~/.gnupg/**)",
        "Read(~/Library/Keychains/**)", "Read(//**/.env)", "Read(//**/.env.*)",
        "Read(//**/.git-credentials)", "Read(//**/.netrc)", "Read(//keys/wechat.json)",
    ] {
        assert!(ask.contains(&want), "missing ask {want}");
    }
    assert!(perms["deny"].as_array().unwrap().contains(&json!("Edit(//data/zeno/config/**)")));
    for bad in ["--dangerously-skip-permissions", "/", "acceptEdits"] { assert!(!a.iter().any(|x| x == bad)); }
    let user_line = json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "hello"}]}});
    assert_eq!(serde_json::from_str::<Value>(claude.stdin.as_deref().unwrap().trim()).unwrap(), user_line);
    assert!(build_chat_invocation(&chat_cfg("claude"), bin, &access, None, None, "hi", &[]).is_err());
    let mut unlimited = chat_cfg("claude");
    unlimited.timeout_seconds = 0;
    assert_eq!(chat_timeout(&unlimited), 0);
    let mut long = chat_cfg("claude");
    long.timeout_seconds = 5000;
    assert_eq!(chat_timeout(&long), 5000);
}

#[test]
fn agy_model_effort_selection_is_consistent_across_invocations() {
    let root = util::test_root();
    let (bin, mcp, settings, access) = (Path::new("/usr/bin/true"), root.path().join("mcp.json"), root.path().join("agy-settings.json"), test_access());
    util::write_json(&root.path().join("state/runner_models/agy.json"), &json!({"binary": bin, "models": [{"id": "gemini-4-carbon", "label": "", "efforts": ["low", "medium", "high"]}]})).unwrap();
    for (model, effort, exp_m, exp_e) in [
        ("gemini-4-hydrogen-medium", "high", "gemini-4-hydrogen", "high"),
        ("claude-sonnet-5-5-medium", "high", "claude-sonnet-5-5", "high"),
        ("gemini-4-neon-high", "low", "gemini-4-neon", "low"),
        ("gemini-4-carbon-medium", "medium", "gemini-4-carbon", "medium"),
        ("gemini-4-hydrogen-xhigh", "high", "gemini-4-hydrogen", "high"),
        ("gemini-4-hydrogen", "max", "gemini-4-hydrogen", "xhigh"), ("gemini-4-carbon", "max", "gemini-4-carbon", "high"),
        ("gemini-4-hydrogen-medium", "", "gemini-4-hydrogen-medium", ""),
        ("gemini-pro-orchestrator-neon", "high", "gemini-pro-orchestrator-neon", ""),
        ("", "high", "", ""),
    ] {
        let cfg = BrainConfig { provider: "agy".into(), model: model.into(), effort: effort.into(), ..Default::default() };
        let mut invs = vec![build_chat_invocation_with_session(root.path(), &cfg, bin, &access, None, Some(&settings), "hello", &[], None).unwrap()];
        for probe in [false, true] {
            invs.push(build_invocation(root.path(), &cfg, bin, &mcp, Some(&settings), "hello", "personal", probe, &Default::default()).unwrap());
        }
        for inv in invs {
            for (flag, exp) in [("--model", exp_m), ("--effort", exp_e)] {
                let expected: Vec<&str> = if exp.is_empty() { vec![] } else { vec![exp] };
                assert_eq!(values_after(&inv.args, flag), expected, "{model}/{effort}");
            }
        }
    }
}

#[test]
fn agy_chat_denies_every_command() {
    let (bin, access, settings) = (Path::new("/usr/bin/true"), test_access(), Path::new("/tmp/agy-settings.json"));
    let mut agy_cfg = chat_cfg("agy");
    agy_cfg.timeout_seconds = 0;
    let agy_unlimited = build_chat_invocation(&agy_cfg, bin, &access, None, Some(settings), "hello", &[]).unwrap();
    assert!(agy_unlimited.args.windows(2).any(|w| w == ["--print-timeout", "0s"]));
    agy_cfg.timeout_seconds = 3600;
    let agy = build_chat_invocation(&agy_cfg, bin, &access, None, Some(settings), "hello", &[]).unwrap();
    let a = &agy.args;
    assert!(a.iter().any(|x| x == "3585s") && a.iter().any(|x| x == "--sandbox"));
    assert_eq!((values_after(a, "--add-dir"), values_after(a, "--settings")), (vec!["/code/repo-a"], vec!["/tmp/agy-settings.json"]));
    for bad in ["--mode", "auto", "--dangerously-skip-permissions", "/"] { assert!(!a.iter().any(|x| x == bad)); }
    assert!(build_chat_invocation(&chat_cfg("agy"), bin, &access, None, None, "hi", &[]).is_err());

    let doc = agy_chat_settings(&access, ChatPermissionMode::Review);
    let rules = |k: &str| doc["permissions"][k].as_array().unwrap().iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>();
    let (allow, deny) = (rules("allow"), rules("deny"));
    for w in ["read_file(/data/zeno)", "read_file(/code/repo-a)", "mcp(zeno/*)"] { assert!(allow.contains(&w.into())); }
    assert!(!allow.iter().any(|r| r.starts_with("command(") || r.starts_with("write_file") || r.contains("url")));
    for w in [
        "write_file(*)".into(), "read_url(*)".into(), "execute_url(*)".into(), "command(*)".into(),
        format!("read_file({})", home_dir().join(".ssh").display()),
        "read_file(/code/repo-a/.env)".into(), "read_file(/keys/wechat.json)".into(),
    ] {
        assert!(deny.contains(&w), "missing deny {w}");
    }
    assert_eq!(doc["allowNonWorkspaceAccess"], false);
    for excluded in ["codex", "opencode", "custom"] {
        assert!(build_chat_invocation(&chat_cfg(excluded), bin, &access, Some(Path::new("/tmp/m.json")), Some(settings), "hi", &[]).is_err());
    }
}

#[test]
fn execute_chat_runs_in_repo_root_with_private_permission_channel() {
    let root = util::test_root();
    let log = root.path().join("chat-run.log");
    let stub = write_exec_script(root.path(), "fake-claude.sh", &format!(
        "#!/bin/sh\ncat >/dev/null\n{{ pwd; printf '%s\\n' \"$@\"; echo \"MCP_TOOL_TIMEOUT=$MCP_TOOL_TIMEOUT\"; }} > '{l}'\ncfg=$(printf '%s\\n' \"$@\" | sed -n '/--mcp-config/{{n;p;}}')\ncat \"$cfg\" >> '{l}'\necho '{{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}}'\n",
        l = log.display()
    ));
    util::write_json(&root.path().join("config/runtime.json"), &json!({"chat_secret_paths": ["~/private-notes/**"]})).unwrap();
    let mut cfg = chat_cfg("claude");
    cfg.binary = stub.to_string_lossy().into();
    let ch = ChatPermissionChannel { nonce: "n0nce-abc".into(), url: "http://127.0.0.1:9/api/chat/permission/request".into() };
    let res = execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", &ChatChannels { permission: Some(ch), ..Default::default() }, &Default::default()).unwrap();
    assert!(res.ok, "{:?}", res.error);
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(PathBuf::from(logged.lines().next().unwrap()).canonicalize().unwrap(), root.path().canonicalize().unwrap());
    assert!(logged.contains("Read(~/private-notes/**)") && logged.contains("MCP_TOOL_TIMEOUT=330000") && !logged.contains("--dangerously-skip-permissions"));
    assert!(logged.contains("\"--actor\"") && logged.contains("\"s_abc123\"") && logged.contains("\"ZENO_CHAT_RUN_NONCE\": \"n0nce-abc\""));
    assert_eq!(logged.matches("n0nce-abc").count(), 1);
    assert!(!logged.contains("--bind-domain") && !logged.contains("--binding-file"));

    assert!(execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", &Default::default(), &Default::default()).unwrap().ok);
    assert!(!std::fs::read_to_string(&log).unwrap().contains("ZENO_CHAT_RUN_NONCE"));
    // The spawn channel rides along in every permission mode (only the permission channel is review-only).
    cfg.chat_permission_mode = ChatPermissionMode::FullAccess;
    let channels = ChatChannels { dispatch: Some(ChatDispatchChannel { nonce: "sp4wn-xyz".into(), url: "http://127.0.0.1:9/api/chat/dispatch".into() }), ..Default::default() };
    assert!(execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", &channels, &Default::default()).unwrap().ok);
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(logged.contains("\"ZENO_CHAT_DISPATCH_NONCE\": \"sp4wn-xyz\"") && logged.contains("\"ZENO_CHAT_DISPATCH_URL\": \"http://127.0.0.1:9/api/chat/dispatch\"") && !logged.contains("ZENO_CHAT_RUN_NONCE"), "{logged}");
    cfg.chat_permission_mode = ChatPermissionMode::default();
    cfg.provider = "codex".into();
    assert!(execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", &Default::default(), &Default::default()).is_err());
}

#[test]
fn stream_line_event_parses_claude_partial_messages() {
    let lines = stream_fixture();
    let (mut events, mut kept) = (vec![], vec![]);
    for line in &lines {
        let (evs, keep) = stream_line_event("claude", line);
        events.extend(evs);
        if keep { kept.push(line.clone()); }
    }
    assert_eq!(events, vec![ChatStreamEvent::MessageBreak, ChatStreamEvent::TextDelta("你好".into()), ChatStreamEvent::TextDelta("，世界".into())]);
    assert_eq!(kept, vec![lines.last().unwrap().clone()]);
    for stdout in [kept.join("\n"), lines.join("\n")] {
        let p = parse_output_full("claude", 0, &stdout, "");
        assert!(p.ok && p.full_text == "最终回答" && p.num_turns == Some(2) && p.resolved_model == "claude-x" && p.usage.metered && p.usage.output_tokens == 20);
    }
    assert_eq!(stream_line_event("claude", r#"{"is_error":false,"result":"ok"}"#), (vec![], true));
    assert_eq!(stream_line_event("claude", "Error: boom"), (vec![], true));
    assert_eq!(stream_line_event("claude", r#"{"type":"user","message":{"content":"xxx"#), (vec![], false));
    assert_eq!(stream_line_event("agy", r#"{"event":"init","init":{"model":"m"}}"#), (vec![], true));
    let ev = |parent: Value, event: Value| json!({"type":"stream_event","parent_tool_use_id":parent,"event":event}).to_string();
    for e in [json!({"type":"content_block_stop","index":0}), json!({"type":"message_stop"})] {
        assert_eq!(stream_line_event("claude", &ev(Value::Null, e.clone())), (vec![ChatStreamEvent::BlockEnd], false));
        assert_eq!(stream_line_event("claude", &ev(json!("toolu_1"), e)), (vec![], false));
    }
    let ts = json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"Bash"}});
    assert_eq!(stream_line_event("claude", &ev(Value::Null, ts.clone())), (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "claude-block-1".into(), name: "Bash".into(), arguments: json!({}) }], false));
    assert_eq!(stream_line_event("claude", &ev(json!("toolu_1"), ts)), (vec![], false));
    assert_eq!(stream_line_event("claude", &ev(Value::Null, json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}))), (vec![], false));
    let partial = parse_output_full("claude", 0, &lines[..4].join("\n"), "");
    assert!(!partial.ok && partial.full_text.is_empty() && partial.error.unwrap().contains("未返回最终结果"));
    assert!(!parse_output_full("claude", 0, &lines[0], "").ok);
}

/// Two-domain root (`company`, `personal` default) with todos and inboxes on disk.
fn scoped_root() -> tempfile::TempDir {
    let root = crate::testkit::root_work_personal();
    for rel in ["todos/company.md", "todos/personal.md", "inbox/company/x.json", "inbox/personal/x.json"] {
        util::atomic_write(&root.path().join(rel), b"x").unwrap();
    }
    root
}

fn strs(v: &Value) -> Vec<String> { v.as_array().unwrap().iter().filter_map(|x| x.as_str().map(str::to_string)).collect() }

#[test]
fn agy_settings_are_domain_scoped_and_all_is_unchanged() {
    let root = scoped_root();
    let r = root.path();
    let rule = |k: &str, rel: &str| format!("{k}({})", r.join(rel).display());
    let sc = scope_paths::for_run(r, "personal").unwrap().unwrap();
    let st = agy_session_settings(r, Some(&sc));
    let (allow, deny) = (strs(&st["permissions"]["allow"]), strs(&st["permissions"]["deny"]));
    assert!(!allow.contains(&format!("read_file({})", r.display())), "blanket root grant");
    assert!(allow.contains(&rule("read_file", "todos/personal.md")) && allow.contains(&"mcp(zeno/*)".into()));
    for rel in ["todos/company.md", "inbox/company", "state", "inbox/wechat"] { assert!(deny.contains(&rule("read_file", rel)), "{rel}"); }
    assert!(!allow.iter().any(|a| a.contains("company") || a.starts_with("write_file(")));
    assert!(deny.contains(&"write_file(*)".into()) && deny.contains(&"command(*)".into()));
    let unscoped = agy_session_settings(r, None);
    assert!(strs(&unscoped["permissions"]["allow"]).contains(&format!("read_file({})", r.display())));
    assert_eq!(strs(&unscoped["permissions"]["deny"]), vec!["command(*)", "write_file(*)", "execute_url(*)", "download_url(*)"]);
}

#[test]
fn claude_patrol_args_are_domain_scoped_and_all_is_unchanged() {
    let root = scoped_root();
    let r = root.path();
    let sc = scope_paths::for_run(r, "company").unwrap().unwrap();
    let rule = |t: &str, rel: &str| claude_path_rule(t, &r.join(rel).to_string_lossy());
    let (bin, mcp) = (Path::new("/usr/bin/true"), Path::new("/tmp/mcp.json"));
    let cfg = BrainConfig { provider: "claude".into(), ..Default::default() };
    let scope = RunScope { paths: Some(sc.clone()), workdir: None };
    let a = build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args;
    let allowed: Vec<&str> = values_after(&a, "--allowedTools")[0].split(',').collect();
    assert!(allowed.contains(&"mcp__zeno__*") && allowed.contains(&rule("Read", "todos/company.md").as_str()));
    assert!(!allowed.iter().any(|t| ["Read", "Glob", "Grep"].contains(t) || t.starts_with("Edit") || t.starts_with("Write")), "blanket or writing tool grant");
    assert!(!allowed.iter().any(|t| t.contains("personal")), "other domain allowed");
    let denied = values_after(&a, "--disallowedTools");
    for rel in ["todos/personal.md", "inbox/personal", "state", "inbox/wechat"] {
        assert!(denied.contains(&rule("Read", rel).as_str()) && denied.contains(&rule("Read", &format!("{rel}/**")).as_str()), "{rel}");
    }
    let settings: Value = serde_json::from_str(values_after(&a, "--settings")[0]).unwrap();
    assert!(strs(&settings["permissions"]["deny"]).contains(&rule("Read", "todos/personal.md")));
    assert_eq!((values_after(&a, "--permission-mode"), values_after(&a, "--tools")), (vec!["dontAsk"], vec!["Read,Glob,Grep"]));
    let all = build_invocation(r, &cfg, bin, mcp, None, "hi", "all", false, &Default::default()).unwrap().args;
    assert_eq!(values_after(&all, "--allowedTools"), vec!["mcp__zeno__*,Read,Glob,Grep"]);
    assert!(!all.iter().any(|x| x == "--disallowedTools" || x == "--settings"));
}

#[test]
fn providers_without_path_permissions_run_single_domain_jobs_from_a_view_dir() {
    let root = scoped_root();
    let r = root.path();
    let (bin, mcp) = (Path::new("/usr/bin/true"), Path::new("/tmp/mcp.json"));
    let view = PathBuf::from("/views/company/run-1");
    let scope = RunScope { paths: scope_paths::for_run(r, "company").unwrap(), workdir: Some(view.clone()) };
    let mut cfg = BrainConfig { provider: "codex".into(), ..Default::default() };
    assert_eq!(values_after(&build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args, "-C"), vec!["/views/company/run-1"]);
    cfg.provider = "opencode".into();
    assert_eq!(values_after(&build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args, "--dir"), vec!["/views/company/run-1"]);
    cfg.provider = "custom".into();
    cfg.custom = super::super::CustomCliConfig { binary: "/usr/bin/true".into(), args: vec!["--cwd".into(), "{root}".into()], prompt_via: "stdin".into() };
    assert_eq!(values_after(&build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args, "--cwd"), vec!["/views/company/run-1"]);

    // End to end: the custom CLI runs inside a per-run view that only exposes the bound domain, then it is removed.
    let log = r.join("custom-run.log");
    let stub = write_exec_script(r, "fake-custom.sh", &format!(
        "#!/bin/sh\ncat >/dev/null\n{{ pwd; ls todos; ls inbox; [ -e state ] && echo HAS_STATE; }} > '{}' 2>&1\necho '{{\"result\":\"ok\"}}'\n", log.display()));
    cfg.custom.binary = stub.to_string_lossy().into();
    let res = execute(r, &cfg, "hi", "company", false).unwrap();
    assert!(res.ok, "{:?}", res.error);
    let logged = std::fs::read_to_string(&log).unwrap();
    let cwd = PathBuf::from(logged.lines().next().unwrap());
    assert!(cwd.starts_with(r.join("state/views/company").canonicalize().unwrap()), "{logged}");
    assert!(logged.contains("company.md") && !logged.contains("personal") && !logged.contains("HAS_STATE"), "{logged}");
    assert!(!cwd.exists(), "view dir not cleaned up");
    execute(r, &cfg, "hi", "all", false).unwrap();
    assert_eq!(PathBuf::from(std::fs::read_to_string(&log).unwrap().lines().next().unwrap()).canonicalize().unwrap(), r.canonicalize().unwrap());
    assert!(execute(r, &cfg, "hi", "nope", false).is_err(), "unknown domain must fail closed");
}

/// Only a chat an outside webhook started has a scope; the owner's own chats read everything.
#[test]
fn a_chat_started_from_outside_is_scoped_to_its_workspace() {
    let root = scoped_root();
    let r = root.path();
    for (id, dom) in [("s_own", "personal"), ("hook-me-1", "personal"), ("hook-gone-1", "nope")] { crate::session_store::seed_chat(r, json!({"id": id, "domain": dom})); }
    let rule = |t: &str, rel: &str| claude_path_rule(t, &r.join(rel).to_string_lossy());
    for own in ["s_own", "s_new", "main"] { assert!(chat_access(r, own).unwrap().scope.is_none(), "{own}"); }
    assert!(chat_access(r, "hook-gone-1").is_err());
    let access = chat_access(r, "hook-me-1").unwrap();
    assert_eq!(access.scope.as_ref().unwrap().domain, "personal");

    let doc = agy_chat_settings(&access, ChatPermissionMode::Review);
    let (allow, deny) = (strs(&doc["permissions"]["allow"]), strs(&doc["permissions"]["deny"]));
    assert!(!allow.contains(&format!("read_file({})", r.display())) && allow.contains(&format!("read_file({})", r.join("todos/personal.md").display())));
    assert!(deny.contains(&format!("read_file({})", r.join("todos/company.md").display())) && deny.contains(&"write_file(*)".into()));

    let a = build_chat_invocation(&chat_cfg("claude"), Path::new("/usr/bin/true"), &access, Some(Path::new("/tmp/m.json")), None, "hi", &[]).unwrap().args;
    let denied = values_after(&a, "--disallowedTools");
    for t in ["Read", "Edit", "Write"] { assert!(denied.contains(&rule(t, "todos/company.md").as_str()) && denied.contains(&rule(t, "inbox/company/**").as_str()), "{t}"); }
    assert!(!denied.iter().any(|d| d.contains("todos/personal") || d.contains("inbox/personal")), "{denied:?}");
    let settings: Value = serde_json::from_str(values_after(&a, "--settings")[0]).unwrap();
    assert!(strs(&settings["permissions"]["deny"]).contains(&rule("Read", "state/**")));
}

#[test]
fn turn_images_dir_is_readable_for_this_run_only() {
    let root = scoped_root();
    let r = root.path();
    let stage = tempfile::tempdir().unwrap();
    let (own, other) = (stage.path().join("s_own0001"), stage.path().join("s_other01"));
    for d in [&own, &other] { std::fs::create_dir_all(d).unwrap(); }
    let img = own.join("0123456789abcdef.png");
    std::fs::write(&img, b"\x89PNG\r\n\x1a\nfake").unwrap();
    // Documents share the staged dir (original + extracted text) but are never native blocks.
    std::fs::write(own.join("0123456789abcdef.pdf.extracted.txt"), "doc text").unwrap();
    let images = ChatImages { dir: Some(own.clone()), files: vec![ChatImageFile { path: img.clone(), mime: "image/png".into() }] };
    let has = |v: &[PathBuf], d: &Path| v.iter().any(|p| p == d);

    crate::session_store::seed_chat(r, json!({"id": "hook-me-1", "domain": "personal"}));
    assert_eq!(chat_turn_access_with_extra(r, "s_own", &ChatImages::default(), &[]).unwrap().read_dirs, chat_access(r, "s_own").unwrap().read_dirs);
    for domain in ["hook-me-1", "s_own"] {
        let access = chat_turn_access_with_extra(r, domain, &images, &[]).unwrap();
        assert!(has(&access.read_dirs, &own) && !has(&access.read_dirs, &other), "{domain}");
        if let Some(sc) = &access.scope { assert!(has(&sc.allow_read, &own) && !has(&sc.allow_read, &other) && !has(&sc.deny_read, &own)); }
        for mode in [ChatPermissionMode::Review, ChatPermissionMode::FullAccess] {
            let doc = agy_chat_settings(&access, mode);
            let allow = strs(&doc["permissions"]["allow"]);
            if mode == ChatPermissionMode::Review {
                assert!(allow.contains(&format!("read_file({})", own.display())) && !allow.iter().any(|a| a.contains("s_other01")), "{domain}");
                let covers = |d: &String| d.strip_prefix("read_file(").and_then(|p| p.strip_suffix(')')).is_some_and(|p| img.starts_with(p));
                assert!(!strs(&doc["permissions"]["deny"]).iter().any(covers), "{domain}: no deny rule covers the image");
            }
        }
        let mut agy_cfg = chat_cfg("agy");
        agy_cfg.chat_permission_mode = ChatPermissionMode::Review;
        let agy = build_chat_invocation(&agy_cfg, Path::new("/usr/bin/true"), &access, None, Some(Path::new("/tmp/a.json")), "看图\n[Attached image \"a.png\" is saved at: /x]", &images.files).unwrap();
        assert!(values_after(&agy.args, "--add-dir").contains(&own.to_string_lossy().as_ref()));
        let line: Value = serde_json::from_str(agy.stdin.as_deref().unwrap().trim()).unwrap();
        assert_eq!(line, json!({"event": "user", "message": {"content": "看图\n[Attached image \"a.png\" is saved at: /x]"}}), "agy stdin stays text-only");

        let claude = build_chat_invocation(&chat_cfg("claude"), Path::new("/usr/bin/true"), &access, Some(Path::new("/tmp/m.json")), None, "看图", &images.files).unwrap();
        assert!(values_after(&claude.args, "--add-dir").contains(&own.to_string_lossy().as_ref()));
        let denied = values_after(&claude.args, "--disallowedTools").join(" ") + &values_after(&claude.args, "--settings").join(" ");
        assert!(!denied.contains("s_own0001"), "{domain}: staged dir must not be caught by deny rules");
    }
}

#[test]
fn claude_images_switch_to_stream_json_input() {
    let access = test_access();
    let bin = Path::new("/usr/bin/true");
    let plain = build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(Path::new("/tmp/m.json")), None, "hello", &[]).unwrap();
    // Always stream-json input (one user line) with replay acks, so a running turn can take steers.
    assert_eq!(values_after(&plain.args, "--input-format"), vec!["stream-json"]);
    assert!(plain.args.iter().any(|a| a == "--replay-user-messages"));
    assert_eq!(serde_json::from_str::<Value>(plain.stdin.as_deref().unwrap().trim()).unwrap(),
        json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "hello"}]}}));

    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.png"), dir.path().join("b.jpg"));
    std::fs::write(&a, [1u8, 2, 3]).unwrap();
    std::fs::write(&b, [4u8, 5, 6]).unwrap();
    let files = vec![ChatImageFile { path: a, mime: "image/png".into() }, ChatImageFile { path: b, mime: "image/jpeg".into() }];
    let inv = build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(Path::new("/tmp/m.json")), None, "这是什么", &files).unwrap();
    assert_eq!((values_after(&inv.args, "--input-format"), values_after(&inv.args, "--output-format")), (vec!["stream-json"], vec!["stream-json"]));
    let stdin = inv.stdin.unwrap();
    assert!(stdin.ends_with('\n') && stdin.trim().lines().count() == 1);
    assert_eq!(serde_json::from_str::<Value>(stdin.trim()).unwrap(), json!({"type": "user", "message": {"role": "user", "content": [
        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AQID"}},
        {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "BAUG"}},
        {"type": "text", "text": "这是什么"},
    ]}}));
    assert!(!inv.preview.contains("AQID"));
    let missing = vec![ChatImageFile { path: dir.path().join("gone.png"), mime: "image/png".into() }];
    assert!(build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(Path::new("/tmp/m.json")), None, "x", &missing).is_err());
}

/// Real-CLI check of the chat image path (focused domain, Review mode, staged copy outside the repo):
/// `ZENO_REAL_IMAGE=/abs/synthetic.png cargo test --release --lib real_cli_reads_staged_chat_image -- --ignored --nocapture`
#[cfg(unix)]
#[test]
#[ignore = "runs the installed claude / agy CLIs against ZENO_REAL_IMAGE"]
fn real_cli_reads_staged_chat_image() {
    use crate::chat_attachments as ca;
    let Ok(src) = std::env::var("ZENO_REAL_IMAGE") else { return };
    let root = scoped_root();
    let r = root.path();
    // The permission-prompt MCP server must exist (as in production) or claude aborts on its first tool call.
    std::fs::create_dir_all(r.join("backend/target/release")).unwrap();
    std::os::unix::fs::symlink(Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/zeno-mcp"), r.join("backend/target/release/zeno-mcp")).unwrap();
    let bytes = std::fs::read(&src).unwrap();
    let img = ca::IncomingImage { name: "synthetic.png".into(), mime: util::sniff_mime(&bytes).unwrap(), bytes };
    let stored = ca::store(r, "s_realimg1", vec![img]).unwrap();
    let staged = ca::stage(&stored, "s_realimg1").unwrap().unwrap();
    let line = ca::prompt_line("synthetic.png", &staged.files[0].path);
    let native = ChatImages { dir: Some(staged.dir.clone()), files: vec![ChatImageFile { path: staged.files[0].path.clone(), mime: stored[0].meta.mime.clone() }] };
    let path_only = ChatImages { dir: Some(staged.dir.clone()), files: vec![] };
    let question = "What text and what colored shape are in the attached image? Answer in one short line.";
    let runs: [(&str, &str, &ChatImages, String); 3] = [
        ("claude", "haiku", &native, question.to_string()),
        ("claude", "haiku", &path_only, format!("{question}\n\n{line}")),
        ("agy", "", &path_only, format!("{question}\n\n{line}")),
    ];
    let wanted: Vec<String> = std::env::var("ZENO_REAL_PROVIDERS").unwrap_or_else(|_| "claude,agy".into()).split(',').map(str::to_string).collect();
    for (provider, model, images, prompt) in runs.iter().filter(|r| wanted.iter().any(|w| w == r.0)) {
        let cfg = BrainConfig { provider: (*provider).into(), model: (*model).into(), timeout_seconds: 240, chat_permission_mode: ChatPermissionMode::Review, ..Default::default() };
        let res = execute_chat(r, &cfg, prompt, images, "s_realimg1", &Default::default(), &Default::default()).unwrap();
        println!("[{provider} native_images={}] ok={} answer={}", !images.files.is_empty(), res.ok, res.full_text.trim());
        assert!(res.ok && res.full_text.to_uppercase().contains("ZEBRA"), "{provider}: {:?}", res.error);
    }
}

/// Real-CLI check of mid-turn steering: `cargo test --lib real_cli_absorbs_a_mid_turn_steer -- --ignored --nocapture`
#[cfg(unix)]
#[test]
#[ignore = "runs the installed claude CLI"]
fn real_cli_absorbs_a_mid_turn_steer() {
    let root = scoped_root();
    let r = root.path();
    std::fs::create_dir_all(r.join("backend/target/release")).unwrap();
    std::os::unix::fs::symlink(Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/zeno-mcp"), r.join("backend/target/release/zeno-mcp")).unwrap();
    let cfg = BrainConfig { provider: "claude".into(), model: "haiku".into(), timeout_seconds: 240, chat_permission_mode: ChatPermissionMode::FullAccess, ..Default::default() };
    let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
    let (id, mut seen, mut sent) = ("44444444-4444-4444-8444-444444444444", vec![], false);
    let res = execute_chat_streaming(r, &cfg, "Run the bash command `sleep 6; echo step-done` and then tell me its output in one line.", &Default::default(), "s_realsteer", &Default::default(), None, Some(pipe.clone()), &mut |ev| {
        if !sent && matches!(ev, ChatStreamEvent::ToolStart { .. }) { sent = pipe.send(id, "Also: end your final answer with the word BANANA."); }
        seen.push(ev);
    }).unwrap();
    println!("ok={} acked={} answer={}", res.ok, seen.contains(&ChatStreamEvent::SteerAck(id.into())), res.full_text.trim());
    assert!(sent && res.ok && seen.contains(&ChatStreamEvent::SteerAck(id.into())) && pipe.undelivered().is_empty());
    assert!(res.full_text.contains("BANANA"), "{}", res.full_text);
}

#[test]
fn redact_secret_patterns_keeps_whitespace() {
    assert_eq!(util::redact_secret_patterns("  token: abcdefgh123 \n"), "  token: <redacted> \n");
    assert_eq!(redact_secrets("  token: abcdefgh123 \n"), "token: <redacted>");
}

#[test]
fn execute_chat_streaming_emits_deltas_before_exit() {
    let root = util::test_root();
    let lines = stream_fixture();
    let quote = |l: &str| format!("printf '%s\\n' '{}'\n", l.replace('\'', "'\\''"));
    let mut script = String::from("#!/bin/sh\ncat >/dev/null\n");
    for l in &lines[..4] { script.push_str(&quote(l)); }
    script.push_str("sleep 1\n");
    for l in &lines[4..] { script.push_str(&quote(l)); }
    let stub = write_exec_script(root.path(), "fake-claude-stream.sh", &script);
    let mut cfg = chat_cfg("claude");
    cfg.binary = stub.to_string_lossy().into();
    let mut seen = vec![];
    let res = execute_chat_streaming(root.path(), &cfg, "hi", &Default::default(), "s_stream1", &Default::default(), None, None, &mut |ev| seen.push((Instant::now(), ev))).unwrap();
    let returned = Instant::now();
    assert!(res.ok && res.full_text == "最终回答" && res.usage.metered, "{:?}", res.error);
    let deltas: Vec<_> = seen.iter().filter_map(|(at, ev)| match ev { ChatStreamEvent::TextDelta(t) => Some((*at, t.as_str())), _ => None }).collect();
    assert_eq!(deltas.iter().map(|(_, t)| *t).collect::<Vec<_>>(), vec!["你好", "，世界"]);
    assert!(returned.duration_since(deltas[0].0) >= std::time::Duration::from_millis(800));

    let started = Instant::now();
    let saw_delta = std::sync::atomic::AtomicBool::new(false);
    let stop = || saw_delta.load(std::sync::atomic::Ordering::Relaxed);
    write_exec_script(root.path(), "fake-claude-stream.sh", &format!("#!/bin/sh\ncat >/dev/null\n{}sleep 30\n", quote(&lines[2])));
    let mut got = vec![];
    let res = execute_chat_streaming(root.path(), &cfg, "hi", &Default::default(), "s_stream2", &Default::default(), Some(&stop), None, &mut |ev| {
        saw_delta.store(true, std::sync::atomic::Ordering::Relaxed);
        got.push(ev);
    }).unwrap();
    assert!(res.cancelled && !res.ok && got == vec![ChatStreamEvent::TextDelta("你好".into())]);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

/// Line shapes captured from claude 2.1.330 with `--input-format stream-json --replay-user-messages` (ids shortened).
fn real_replay_line(uuid: &str, text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}, "session_id": "d5ac4e72", "parent_tool_use_id": null, "uuid": uuid, "timestamp": "2026-12-10T12:13:41.056Z", "isReplay": true}).to_string()
}
fn real_result_line(text: &str, num_turns: u64, cost: f64, out_tokens: u64) -> String {
    json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": num_turns, "result": text, "total_cost_usd": cost, "session_id": "d5ac4e72", "user_message_uuids": ["22222222-2222-4222-8222-222222222222"], "queued_turn_count": 0, "usage": {"input_tokens": 2, "output_tokens": 309}, "modelUsage": {"claude-haiku-5-5": {"inputTokens": 1191, "outputTokens": out_tokens, "cacheReadInputTokens": 60300, "cacheCreationInputTokens": 21980, "costUSD": cost}}}).to_string()
}

#[test]
fn claude_replay_acks_steers_and_results_accumulate() {
    let id = "22222222-2222-4222-8222-222222222222";
    assert_eq!(stream_line_event("claude", &real_replay_line(id, "Also end with the word BANANA.")), (vec![ChatStreamEvent::SteerAck(id.into())], false));
    let lifecycle = json!({"type": "command_lifecycle", "command_uuid": id, "state": "started", "uuid": "d8b81e92", "session_id": "d5ac4e72"}).to_string();
    assert!(stream_line_event("claude", &lifecycle).0.is_empty());
    let tool_result = json!({"type": "user", "message": {"role": "user", "content": [{"tool_use_id": "toolu_1", "type": "tool_result", "content": "step1-done", "is_error": false}]}, "parent_tool_use_id": null, "uuid": "f7d3"}).to_string();
    assert!(matches!(&stream_line_event("claude", &tool_result).0[..], [ChatStreamEvent::ToolDone { ok: true, .. }]));

    // A late steer is answered in a follow-up turn with its own `result`: both answers are kept, usage is the
    // last (cumulative) one.
    let stdout = [real_result_line("Every evening… leaving it burning for her.", 1, 0.0056, 2933), lifecycle.clone(), real_result_line("He climbed the stairs one final time. BANANA", 1, 0.0067, 3242), lifecycle].join("\n");
    let p = parse_output_full("claude", 0, &stdout, "");
    assert!(p.ok && p.full_text == "Every evening… leaving it burning for her.\n\nHe climbed the stairs one final time. BANANA", "{}", p.full_text);
    assert_eq!((p.num_turns, p.usage.output_tokens, p.usage.cost_usd), (Some(2), 3242, Some(0.0067)));
    assert_eq!(parse_output_full("claude", 0, &real_result_line("only", 3, 0.1, 5), "").num_turns, Some(3));
}

fn steer_stub(root: &Path, body: &str) -> BrainConfig {
    let stub = write_exec_script(root, "fake-claude-steer.sh", &format!("#!/bin/sh\nIFS= read -r prompt\n{body}"));
    BrainConfig { binary: stub.to_string_lossy().into(), ..chat_cfg("claude") }
}
fn sh_print(line: &str) -> String { format!("printf '%s\\n' '{}'\n", line.replace('\'', "'\\''")) }
const SH_ACK: &str = "id=$(printf '%s' \"$steer\" | sed -n 's/.*\"uuid\":\"\\([^\"]*\\)\".*/\\1/p')\nprintf '{\"type\":\"user\",\"isReplay\":true,\"parent_tool_use_id\":null,\"uuid\":\"%s\",\"message\":{\"role\":\"user\",\"content\":[]}}\\n' \"$id\"\n";
fn delta_line(text: &str) -> String { json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"text_delta","text":text}}}).to_string() }

fn run_steered(root: &Path, cfg: &BrainConfig, pipe: &std::sync::Arc<ClaudeSteerPipe>, steer_on: &str) -> (CliRunResult, Vec<ChatStreamEvent>, Instant) {
    let (mut seen, started) = (vec![], Instant::now());
    let res = execute_chat_streaming(root, cfg, "hi", &Default::default(), "s_steer1", &Default::default(), None, Some(pipe.clone()), &mut |ev| {
        if ev == ChatStreamEvent::TextDelta(steer_on.into()) { assert!(pipe.send("11111111-1111-4111-8111-111111111111", "补充：最后加 BANANA")); }
        seen.push(ev);
    }).unwrap();
    (res, seen, started)
}

#[test]
fn claude_steer_pipe_mid_turn_late_turn_and_idle_close() {
    let root = util::test_root();
    let r = root.path();
    let ack = ChatStreamEvent::SteerAck("11111111-1111-4111-8111-111111111111".into());
    // Mid-turn: the steer is consumed (replayed) inside the running turn; stdin closes on its `result`.
    let cfg = steer_stub(r, &format!("{}IFS= read -r steer\n{SH_ACK}{}{}IFS= read -r eof && exit 3\nexit 0\n",
        sh_print(&delta_line("A")), sh_print(&delta_line("B")), sh_print(&real_result_line("AB", 2, 0.01, 9))));
    let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
    let (res, seen, started) = run_steered(r, &cfg, &pipe, "A");
    assert!(res.ok && res.full_text == "AB" && res.exit_code == 0, "{:?} {}", res.error, res.exit_code);
    assert_eq!(seen, vec![ChatStreamEvent::TextDelta("A".into()), ack.clone(), ChatStreamEvent::TextDelta("B".into())]);
    assert!(pipe.undelivered().is_empty() && started.elapsed() < Duration::from_secs(5));
    assert!(pipe.is_closed() && !pipe.send("33333333-3333-4333-8333-333333333333", "too late"), "no write after the close");

    // Late: written before the first `result` but consumed after it → a second turn and `result`; both texts kept.
    let cfg = steer_stub(r, &format!("{}sleep 1\n{}while IFS= read -r steer; do\n{SH_ACK}{}{}done\nexit 0\n",
        sh_print(&delta_line("A")), sh_print(&real_result_line("A", 1, 0.01, 5)), sh_print(&delta_line("B")), sh_print(&real_result_line("B", 1, 0.02, 9))));
    let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
    let (res, seen, _) = run_steered(r, &cfg, &pipe, "A");
    assert!(res.ok && res.full_text == "A\n\nB", "{:?} {}", res.error, res.full_text);
    assert!(seen.contains(&ack) && pipe.undelivered().is_empty() && res.usage.output_tokens == 9);

    // Never acknowledged (e.g. an old CLI without replay): the idle grace closes stdin, the steer counts as undelivered.
    let cfg = steer_stub(r, &format!("{}sleep 0.3\n{}while IFS= read -r steer; do :; done\nexit 0\n", sh_print(&delta_line("A")), sh_print(&real_result_line("A", 1, 0.01, 5))));
    let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
    let (res, seen, started) = run_steered(r, &cfg, &pipe, "A");
    let took = started.elapsed();
    assert!(res.ok && !seen.contains(&ack) && pipe.undelivered() == vec!["11111111-1111-4111-8111-111111111111".to_string()]);
    assert!(took >= STEER_IDLE_CLOSE && took < STEER_IDLE_CLOSE + Duration::from_secs(4), "{took:?}");
}

#[test]
fn execute_chat_streaming_without_result_line_is_an_error() {
    let root = util::test_root();
    let lines = stream_fixture();
    let quote = |l: &str| format!("printf '%s\\n' '{}'\n", l.replace('\'', "'\\''"));
    let mut cfg = chat_cfg("claude");
    let mut run = |script: String| {
        let stub = write_exec_script(root.path(), "fake-claude-noresult.sh", &script);
        cfg.binary = stub.to_string_lossy().into();
        execute_chat_streaming(root.path(), &cfg, "hi", &Default::default(), "s_nores", &Default::default(), None, None, &mut |_| {}).unwrap()
    };
    let mut script = format!("#!/bin/sh\ncat >/dev/null\n{}", lines[..4].iter().map(|l| quote(l)).collect::<String>());
    let res = run(script.clone());
    assert!(!res.ok && !res.cancelled && res.exit_code == 0 && res.full_text.is_empty() && res.error.unwrap().contains("未返回最终结果"));

    script.push_str("printf '%s' '{\"type\":\"result\",\"is_error\":false,\"result\":\"'\nhead -c 1100000 /dev/zero | tr '\\0' x\nprintf '\"}\\n'\n");
    let res = run(script);
    assert!(!res.ok && !res.cancelled && res.error.unwrap().contains("未返回最终结果"));

    let res = run(format!("#!/bin/sh\ncat >/dev/null\n{}", lines.iter().map(|l| quote(l)).collect::<String>()));
    assert!(res.ok && res.full_text == "最终回答", "{:?}", res.error);
    let res = run(format!("#!/bin/sh\ncat >/dev/null\n{}", quote(r#"{"is_error":false,"result":"ok"}"#)));
    assert!(res.ok && res.full_text == "ok", "{:?}", res.error);
}

#[test]
fn stream_line_event_parses_agy_deltas_and_tools() {
    let mut d = StreamLineDecoder::default();
    assert_eq!(d.decode("agy", &json!({"event":"init","init":{"model":"gemini-4-hydrogen"}}).to_string()), (vec![], true));
    let su = |d: &mut StreamLineDecoder, v: Value| d.decode("agy", &json!({"event":"step_update","step_update":v}).to_string());
    assert_eq!(su(&mut d, json!({"step_index":0,"state":"ACTIVE","step_type":"thinking","thought_delta":"分析请求意图"})),
        (vec![ChatStreamEvent::ThinkingDelta("分析请求意图".into())], false));
    assert_eq!(su(&mut d, json!({"step_index":0,"state":"DONE","step_type":"thinking"})),
        (vec![ChatStreamEvent::BlockEnd], false));
    assert_eq!(su(&mut d, json!({"step_index":1,"state":"DONE","step_type":"agent_response"})), (vec![ChatStreamEvent::BlockEnd], false));
    assert_eq!(su(&mut d, json!({"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"/tmp/a.txt","api_key":"secret123"}}})),
        (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "agy-step-2".into(), name: "read_file".into(), arguments: json!({"Path":"/tmp/a.txt","api_key":"<redacted>"}) }], false));
    assert_eq!(su(&mut d, json!({"step_index":2,"state":"DONE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"/tmp/a.txt"},"output":"token: sk-abcdefghijklmnopqrstu"}})),
        (vec![ChatStreamEvent::ToolDone { id: "agy-step-2".into(), name: "read_file".into(), ok: true, summary: "token: <redacted>".into(), arguments: json!({"Path":"/tmp/a.txt"}) }], false));
    assert_eq!(su(&mut d, json!({"step_index":3,"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","error":{"message":"permission denied"}}})),
        (vec![ChatStreamEvent::ToolDone { id: "agy-step-3".into(), name: "run_command".into(), ok: false, summary: "permission denied".into(), arguments: json!({}) }], false));
    assert_eq!(su(&mut d, json!({"step_index":4,"state":"ACTIVE","step_type":"tool","subagent_info":{"subagents":[{"type_name":"research","role":"Codebase Researcher"}]}})),
        (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "agy-step-4".into(), name: "invoke_subagent".into(), arguments: json!({"role":"Codebase Researcher","type":"research"}) }], false));
    assert_eq!(su(&mut d, json!({"step_index":5,"state":"ACTIVE","step_type":"agent_response","text_delta":"第一段"})), (vec![ChatStreamEvent::TextDelta("第一段".into())], false));
    assert_eq!(su(&mut d, json!({"step_index":5,"state":"DONE","step_type":"agent_response","text_delta":"\n"})), (vec![ChatStreamEvent::TextDelta("\n".into()), ChatStreamEvent::BlockEnd], false));
    assert_eq!(su(&mut d, json!({"step_index":6,"state":"ACTIVE","step_type":"agent_response","text_delta":"第二段"})), (vec![ChatStreamEvent::MessageBreak, ChatStreamEvent::TextDelta("第二段".into())], false));
    assert_eq!(su(&mut d, json!({"step_index":7,"state":"ACTIVE","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"name":"call_mcp_tool","parameters":{"ServerName":"zeno","ToolName":"zeno_configure_source","Arguments":"{\"domain\":\"work\",\"kind\":\"gitlab\"}"}}})),
        (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "agy-step-7".into(), name: "mcp__zeno__zeno_configure_source".into(), arguments: json!({"domain":"work","kind":"gitlab"}) }], false));
    assert_eq!(d.decode("agy", &json!({"event":"result","result":{"status":"SUCCESS","response":"ok"}}).to_string()), (vec![], true));
}

#[test]
fn stream_line_event_parses_claude_tool_lifecycle() {
    let mut d = StreamLineDecoder::default();
    assert_eq!(d.decode("claude", &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"先查配置项"}}}).to_string()),
        (vec![ChatStreamEvent::ThinkingDelta("先查配置项".into())], false));
    assert_eq!(d.decode("claude", &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_abc","name":"Bash","input":{}}}}).to_string()),
        (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "toolu_abc".into(), name: "Bash".into(), arguments: json!({}) }], false));
    assert_eq!(d.decode("claude", &json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_abc","name":"Bash","input":{"command":"echo hi","token":"secret"}}]}}).to_string()),
        (vec![ChatStreamEvent::ToolStart { id: "toolu_abc".into(), name: "Bash".into(), arguments: json!({"command":"echo hi","token":"<redacted>"}) }], false));
    assert_eq!(d.decode("claude", &json!({"type":"user","parent_tool_use_id":null,"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_abc","content":[{"type":"text","text":"hello world"}]},{"type":"tool_result","tool_use_id":"toolu_err","is_error":true,"content":"boom"}]}}).to_string()),
        (vec![
            ChatStreamEvent::ToolDone { id: "toolu_abc".into(), name: String::new(), ok: true, summary: "hello world".into(), arguments: Value::Null },
            ChatStreamEvent::ToolDone { id: "toolu_err".into(), name: String::new(), ok: false, summary: "boom".into(), arguments: Value::Null },
        ], false));
    assert_eq!(d.decode("claude", &json!({"type":"assistant","parent_tool_use_id":"toolu_parent","message":{"content":[{"type":"tool_use","id":"toolu_sub","name":"Read","input":{"file_path":"/a"}}]}}).to_string()), (vec![], false));
}

#[test]
fn parse_output_full_flags_agy_empty_response_with_denied_actions() {
    let stdout = r#"{"event":"init","conversation_id":"c-1","init":{"model":"gemini-4-neon"}}
{"event":"result","result":{"conversation_id":"c-1","status":"SUCCESS","response":"","denied_actions":[{"action":"read_file","display_name":"ReadFile"}]}}"#;
    let parsed = parse_output_full("agy", 0, stdout, "");
    assert!(!parsed.ok);
    assert_eq!(parsed.error_code.as_deref(), Some("permission_denied"));
    let err = parsed.error.unwrap_or_default();
    assert!(err.contains("Antigravity 未生成回复") && err.contains("ReadFile (read_file)"), "{err}");
}

#[test]
fn chat_turn_access_with_extra_grants_unregistered_repo_and_respects_fences() {
    let root = crate::testkit::root_with_domains(json!([
        {"id": "work", "label": "Work", "work": true, "inbox_dir": "inbox/work", "brief_tag": "Work"},
        {"id": "personal", "label": "Personal", "is_default": true, "inbox_dir": "inbox/personal", "brief_tag": "Personal"}
    ]));
    let r = root.path();
    let other_repo = tempfile::tempdir().unwrap();
    let unregistered = tempfile::tempdir().unwrap();
    let in_root = r.join("state/secret_dir");
    std::fs::create_dir_all(&in_root).unwrap();
    crate::testkit::write_repos(r, serde_json::json!([{"workspace": "work", "name": "secret-work", "path": other_repo.path().to_string_lossy()}]));

    crate::session_store::seed_chat(r, json!({"id": "hook-me-1", "domain": "personal"}));
    let access = chat_turn_access_with_extra(
        r, "hook-me-1", &ChatImages::default(),
        &[unregistered.path().to_path_buf(), other_repo.path().to_path_buf(), in_root.clone()],
    ).unwrap();
    let unreg_canon = std::fs::canonicalize(unregistered.path()).unwrap();
    let other_canon = std::fs::canonicalize(other_repo.path()).unwrap();
    let in_root_canon = std::fs::canonicalize(&in_root).unwrap();
    assert!(access.read_dirs.contains(&unreg_canon), "{:?}", access.read_dirs);
    assert!(!access.read_dirs.contains(&other_canon), "must not add other domain's denied repo");
    assert!(!access.read_dirs.contains(&in_root_canon), "must not add paths inside Zeno root");
    let sc = access.scope.as_ref().unwrap();
    assert!(sc.allow_read.contains(&unreg_canon));
    assert!(!sc.allow_read.contains(&other_canon));
    assert!(!sc.allow_read.contains(&in_root_canon));
}
