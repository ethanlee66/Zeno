use super::*;
use crate::{
    base::{testkit::write_exec_script, util},
    data::chat_runs::STEER_IDLE_CLOSE,
    engines::brain::providers::tests::{chat_cfg, real_result_line, stream_fixture},
};
#[cfg(unix)]
use crate::{data::records::chat::ChatPermissionMode, engines::brain::providers::tests::scoped_root};
use serde_json::json;
use std::time::{Duration, Instant};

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
        if ev == ChatStreamEvent::TextDelta(steer_on.into()) { assert!(pipe.send("11111111-1111-4111-8111-111111111111", "/clear")); }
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
    // It starts on a new line, so the CLI does not take it for a command.
    let cfg = steer_stub(r, &format!("{}IFS= read -r steer\ncase \"$steer\" in *'\"\\n/clear\"'*) ;; *) exit 4;; esac\n{SH_ACK}{}{}IFS= read -r eof && exit 3\nexit 0\n",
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
