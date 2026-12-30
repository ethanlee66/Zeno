use super::*;
use crate::engines::runners::managed_cli;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn classifier_accepts_transient_transport_errors() {
    let retryable_cases = [
        ("read ECONNRESET", "socket_error"),
        ("connect ECONNREFUSED 127.0.0.1:443", "socket_error"),
        ("write ECONNABORTED", "socket_error"),
        ("connect ETIMEDOUT 10.0.0.1:443", "socket_error"),
        ("write EPIPE", "socket_error"),
        ("Error: socket hang up", "connection_dropped"),
        ("upstream connection dropped unexpectedly", "connection_dropped"),
        ("connection lost while reading body", "connection_dropped"),
        ("Connection reset by peer", "connection_dropped"),
        ("connection closed before message completed", "connection_dropped"),
        ("stream disconnected before completion", "stream_error"),
        ("stream error: unexpected EOF", "connection_dropped"),
        ("TypeError: fetch failed", "network_error"),
        ("Network error: unable to reach endpoint", "network_error"),
        ("Fast Brain HTTP 500: Internal Server Error", "http_5xx"),
        ("codex exec 失败（exit 1）：HTTP 502 Bad Gateway", "http_5xx"),
        ("agy 执行失败（exit 1）：503 Service Unavailable", "http_5xx"),
        ("Fast Brain HTTP 504: Gateway Timeout", "http_5xx"),
        ("API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}", "http_5xx"),
        ("claude 执行失败（exit 1）：Overloaded", "overloaded"),
        ("Overloaded", "overloaded"),
        ("server is temporarily overloaded", "overloaded"),
        ("API is overloaded", "overloaded"),
        ("model overloaded", "overloaded"),
        ("{\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}", "overloaded"),
        ("{\"message\":\"Overloaded\"}", "overloaded"),
        ("502 Bad Gateway from cloudflare", "http_5xx"),
        ("读取 Fast Brain SSE 流失败：unexpected eof", "connection_dropped"),
        ("读取 SSE 流失败：broken chunk", "stream_error"),
    ];
    for (msg, expected_tag) in retryable_cases {
        let tag = classify_retryable_transport_error(msg);
        assert!(tag.is_some(), "expected retryable for: {msg}");
        assert_eq!(tag.unwrap(), expected_tag, "tag mismatch for: {msg}");
    }
}

#[test]
fn classifier_strictly_excludes_non_retryable_errors() {
    let non_retryable_cases = [
        "",
        "   ",
        // Rate limit / 429 (even if paired with overloaded / connection wording)
        "HTTP 429 Too Many Requests",
        "API Error: 429 rate_limit_error: overloaded",
        "Error: rate limit exceeded, please retry later",
        "status 429: requests per minute limit reached",
        "请求过于频繁，已触发限流",
        // Auth / Login / 401 / 403
        "HTTP 401 Unauthorized: invalid api key",
        "API Error: 401 authentication_error: fetch failed",
        "HTTP 403 Forbidden: access denied",
        "Error: not logged in, please sign in required",
        "登录已失效，请重新认证",
        "未配置 Fast Brain API Key",
        "agy 因无交互权限被自动拒绝而中断（被拒工具：Bash）",
        // Account / Region restrictions
        "Account suspended due to policy violation",
        "This service is not available in your region",
        "Unsupported country, region, or territory",
        "当前地区受限，暂不支持访问",
        // Quota / Billing / 402
        "HTTP 402 Payment Required",
        "insufficient_quota: You exceeded your current quota",
        "Error: credit balance is too low",
        "账户额度用尽，请充值后再试",
        // 400 / Invalid param / Model not found / Context length
        "HTTP 400 Bad Request: invalid_request_error",
        "API Error: 400 invalid parameter 'temperature'",
        "HTTP 404 Not Found: model 'claude-nonexistent' does not exist",
        "Error: model not found: gpt-999",
        "context length exceeded: prompt is too long",
        "参数错误：缺少必要字段",
        "OpenCode CLI 暂不支持只读审查/方案模式",
        "未找到 claude CLI",
        // User stop / cancel
        "Request cancelled by user",
        "Operation was canceled (connection closed)",
        "用户主动停止了当前回合",
        "回合已停止",
        // CLI turn duration limit
        "单轮执行触发了 CLI 超时中断，当前回合已安全暂停",
        "print_timeout after 600s",
        // Unrelated runtime bug / non-network exit / code prose containing "overloaded"
        "TypeError: cannot read properties of undefined",
        "claude 未返回最终结果（exit 1）",
        "processed 500 items and exited with code 1",
        "operator overloaded",
        "error: method overloaded in class Foo",
        "overloaded function call is ambiguous",
        "claude 执行失败（exit 1）：compile error: operator overloaded",
    ];
    for msg in non_retryable_cases {
        assert!(
            !is_retryable_transport_error(msg),
            "must NOT classify as retryable: {msg} (matched {:?})",
            classify_retryable_transport_error(msg)
        );
    }
}

#[test]
fn attempt_failure_checks_stderr_tail_and_respects_exclusions() {
    // Clipped top of a Python traceback in err, real transport cause at end of stderr
    let err = "claude 执行失败（exit 1）：Traceback (most recent call last):\n  File \"main.py\", line 1";
    let stderr = "Traceback...\nConnectionResetError: [Errno 54] Connection reset by peer\n";
    assert!(classify_attempt_failure(err, stderr).is_some());

    // Exclusion in stderr blocks retry even if err looks like a transport error
    assert!(classify_attempt_failure("fetch failed", "HTTP 401 Unauthorized: invalid api key").is_none());
    assert!(classify_attempt_failure("Overloaded", "statusCode: 429 Too Many Requests").is_none());
}

#[test]
fn sleep_with_cancel_interrupts_immediately() {
    let flag = Arc::new(AtomicBool::new(false));
    let f2 = Arc::clone(&flag);
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(40));
        f2.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let cancelled = sleep_with_cancel(Duration::from_secs(5), Duration::from_millis(10), || {
        flag.load(Ordering::Relaxed)
    });
    handle.join().unwrap();
    assert!(cancelled);
    assert!(started.elapsed() < Duration::from_millis(500), "cancel did not interrupt backoff quickly");
}

#[test]
fn merge_resumed_text_preserves_prefix_dedups_and_keeps_zeno_next_at_end() {
    let part1 = "第一段分析已完成。";
    let part2 = "第二段收尾结论。\n\n```zeno-next\n{\"kind\":\"accept\",\"text\":\"继续下一步\"}\n```";
    let merged = merge_resumed_text(part1, part2);
    let (body, next) = crate::data::next_input::extract(&merged);
    assert_eq!(body, "第一段分析已完成。\n\n第二段收尾结论。");
    assert_eq!(next.as_ref().map(|n| (n.kind.as_str(), n.text.as_str())), Some(("accept", "继续下一步")));

    // Stale zeno-next block from interrupted attempt 0 is stripped; only the final zeno-next remains.
    let part1_with_stale_next = "第一段。\n```zeno-next\n{\"kind\":\"continue\",\"text\":\"旧建议\"}\n```";
    let merged2 = merge_resumed_text(part1_with_stale_next, part2);
    let (body2, next2) = crate::data::next_input::extract(&merged2);
    assert_eq!(body2, "第一段。\n\n第二段收尾结论。");
    assert_eq!(next2.as_ref().map(|n| n.text.as_str()), Some("继续下一步"));

    // Continuation that already repeats the full prefix is not duplicated.
    let full = "第一段分析已完成。\n\n第二段收尾结论。";
    assert_eq!(merge_resumed_text(part1, full), full);

    // Empty edge cases.
    assert_eq!(merge_resumed_text("", "仅后段"), "仅后段");
    assert_eq!(merge_resumed_text("仅前段", ""), "仅前段");
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Zeno Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Zeno Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
    };
    run(&["init", "-b", "main"]);
    fs::write(dir.join("README.md"), "hello\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

#[test]
fn e2e_worker_retries_with_native_resume_preserves_push_lock_and_keeps_user_messages_clean() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let repo = r.join("repo");
    init_git_repo(&repo);
    let counter = r.join("claude-count.txt");
    let calls_log = r.join("claude-calls.log");
    let fake = crate::base::testkit::write_exec_script(
        r,
        "fake-claude-retry.sh",
        &format!(
            r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
prompt=$(cat)
printf 'ATTEMPT=%s|CWD=%s|PUSH_LOCK=%s|ARGS=%s|PROMPT=%s\n' "$n" "$(pwd)" "${{GIT_CONFIG_COUNT:-none}}" "$*" "$prompt" >> '{log}'
if [ "$n" -eq 1 ]; then
  echo '{{"type":"system","subtype":"init","session_id":"claude-sid-42"}}'
  echo '{{"type":"assistant","parent_tool_use_id":null,"message":{{"content":[{{"type":"tool_use","id":"tu-1","name":"Bash","input":{{"command":"ls"}}}}]}}}}'
  echo '{{"type":"user","isReplay":false,"message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-1","is_error":false,"content":"ok"}}]}}}}'
  echo 'Error: read ECONNRESET' >&2
  exit 1
fi
echo '{{"type":"system","subtype":"init","session_id":"claude-sid-42"}}'
echo '{{"type":"result","subtype":"success","is_error":false,"session_id":"claude-sid-42","result":"Recovered cleanly after resume"}}'
exit 0
"#,
            cnt = counter.display(),
            log = calls_log.display(),
        ),
    );
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({
            "task_runner": {
                "active": "claude",
                "runners": { "claude": { "binary": fake } }
            }
        }),
    )
    .unwrap();

    let started = crate::engines::runners::start_session(
        r,
        Some("claude"),
        &crate::engines::runners::StartSessionRequest {
            workspace_path: repo.to_string_lossy().into(),
            repo_path: Some(repo.to_string_lossy().into()),
            title: "Retry resume test".into(),
            prompt: "Original owner instruction".into(),
            workspace_kind: "worktree".into(),
            use_worktree: true,
            base_ref: Some("HEAD".into()),
            branch: Some("zeno/retry-resume".into()),
            release_ok: false,
            ..Default::default()
        },
    )
    .unwrap();

    let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(out["ok"], true, "{out}");
    assert_eq!(out["state"], "completed", "{out}");

    // Verify 2 attempts ran, 2nd used --resume claude-sid-42, continuation prompt, same worktree cwd & push lock.
    let calls = fs::read_to_string(&calls_log).unwrap();
    let lines: Vec<&str> = calls.lines().collect();
    assert_eq!(lines.len(), 2, "expected 2 attempts:\n{calls}");
    assert!(lines[0].contains("PROMPT=Original owner instruction"), "{}", lines[0]);
    assert!(!lines[0].contains("--resume"), "{}", lines[0]);
    assert!(!lines[0].contains("PUSH_LOCK=none"), "push lock must be set on attempt 1: {}", lines[0]);
    assert!(lines[1].contains("--resume claude-sid-42"), "{}", lines[1]);
    assert!(lines[1].contains("继续完成未完成的步骤"), "expected continuation prompt on retry: {}", lines[1]);
    assert!(!lines[1].contains("Original owner instruction"), "should send short continuation, not full prompt: {}", lines[1]);
    assert!(!lines[1].contains("PUSH_LOCK=none"), "push lock must be preserved on retry: {}", lines[1]);

    let wt = started.worktree_path.as_deref().unwrap();
    let wt_canon = fs::canonicalize(wt).unwrap();
    assert!(lines[0].contains(&wt_canon.to_string_lossy().to_string()), "{}", lines[0]);
    assert!(lines[1].contains(&wt_canon.to_string_lossy().to_string()), "{}", lines[1]);

    // User messages must NOT be polluted by internal continuation prompt.
    let snap = crate::engines::runners::poll_status(r, Some("claude"), &started.session_id, 20, 5.0).unwrap();
    assert_eq!(snap.state, SessionState::Completed);
    assert!(snap.error.is_none());
    let user_msgs: Vec<_> = snap.messages.iter().filter(|m| m.role == "user").collect();
    assert_eq!(user_msgs.len(), 1, "internal retry prompt must not appear as user message: {:?}", snap.messages);
    assert_eq!(user_msgs[0].text, "Original owner instruction");
    assert_eq!(crate::engines::runners::latest_assistant_text(&snap).as_deref(), Some("Recovered cleanly after resume"));

    // Events must record a readable `retry` event between `turn_start` and `turn_end`.
    let evs = crate::engines::runners::events::read_events(r, &started.session_id, 0, 100);
    assert_eq!(evs.first().map(|e| e.kind.as_str()), Some("turn_start"));
    assert_eq!(evs.last().map(|e| e.kind.as_str()), Some("turn_end"));
    let retry_ev = evs.iter().find(|e| e.kind == "retry").expect("expected retry event");
    assert_eq!(retry_ev.name.as_deref(), Some("socket_error"));
    assert_eq!(retry_ev.arguments.as_ref().and_then(|a| a["attempt"].as_u64()), Some(1));
    assert_eq!(retry_ev.arguments.as_ref().and_then(|a| a["mode"].as_str()), Some("resume"));
    assert!(retry_ev.summary.as_deref().is_some_and(|s| s.contains("1/2") && s.contains("复用原生会话")));
}

#[test]
fn e2e_worker_retries_without_native_session_when_safe_and_blocks_after_tools() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();

    // Case A: no native_session_id AND 0 tool calls -> safely re-runs original prompt.
    let cnt_a = r.join("cnt-a.txt");
    let prompts_a = r.join("prompts-a.log");
    let fake_a = crate::base::testkit::write_exec_script(
        r,
        "fake-codex-safe-rerun.sh",
        &format!(
            r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
cat >> '{log}'
printf '\n---\n' >> '{log}'
if [ "$n" -eq 1 ]; then
  echo '503 Service Unavailable' >&2
  exit 1
fi
echo '{{"type":"thread.started","thread_id":"thr-clean-2"}}'
echo '{{"type":"item.completed","item":{{"type":"agent_message","text":"Succeeded on rerun"}}}}'
exit 0
"#,
            cnt = cnt_a.display(),
            log = prompts_a.display(),
        ),
    );
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({ "task_runner": { "active": "codex", "runners": { "codex": { "binary": fake_a } } } }),
    )
    .unwrap();
    let s_a = crate::engines::runners::start_session(
        r,
        Some("codex"),
        &crate::engines::runners::StartSessionRequest {
            workspace_path: ws.to_string_lossy().into(),
            title: "Safe rerun".into(),
            prompt: "Analyze logs".into(),
            workspace_kind: "session_dir".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let res_a = crate::tools::turn_host::run_worker(r, &s_a.session_id).unwrap();
    assert_eq!(res_a["ok"], true, "{res_a}");
    assert_eq!(fs::read_to_string(&cnt_a).unwrap(), "2");
    let sent_prompts = fs::read_to_string(&prompts_a).unwrap();
    assert_eq!(sent_prompts.matches("Analyze logs").count(), 2, "safe rerun should resend original prompt:\n{sent_prompts}");
    let evs_a = crate::engines::runners::events::read_events(r, &s_a.session_id, 0, 50);
    let retry_ev = evs_a.iter().find(|e| e.kind == "retry").expect("expected retry event");
    assert_eq!(retry_ev.arguments.as_ref().and_then(|a| a["mode"].as_str()), Some("rerun"));

    // Case B: no native_session_id AND a tool already ran -> NOT safely re-entrant -> must NOT retry.
    let cnt_b = r.join("cnt-b.txt");
    let fake_b = crate::base::testkit::write_exec_script(
        r,
        "fake-codex-unsafe-rerun.sh",
        &format!(
            r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
cat >/dev/null
echo '{{"type":"item.started","item":{{"id":"cmd-1","type":"command_execution","command":"rm -f tmp"}}}}'
echo '{{"type":"item.completed","item":{{"id":"cmd-1","type":"command_execution","command":"rm -f tmp","exit_code":0}}}}'
echo 'Error: ECONNRESET' >&2
exit 1
"#,
            cnt = cnt_b.display(),
        ),
    );
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({ "task_runner": { "active": "codex", "runners": { "codex": { "binary": fake_b } } } }),
    )
    .unwrap();
    let s_b = crate::engines::runners::start_session(
        r,
        Some("codex"),
        &crate::engines::runners::StartSessionRequest {
            workspace_path: ws.to_string_lossy().into(),
            title: "Unsafe rerun".into(),
            prompt: "Mutate workspace".into(),
            workspace_kind: "session_dir".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let res_b = crate::tools::turn_host::run_worker(r, &s_b.session_id).unwrap();
    assert_eq!(res_b["ok"], false, "{res_b}");
    assert_eq!(res_b["state"], "failed", "{res_b}");
    assert_eq!(fs::read_to_string(&cnt_b).unwrap(), "1", "must not retry without native_session_id after tool calls");
    let evs_b = crate::engines::runners::events::read_events(r, &s_b.session_id, 0, 50);
    assert!(!evs_b.iter().any(|e| e.kind == "retry"));
}

#[test]
fn e2e_worker_marks_failed_with_retry_count_when_retries_exhausted() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let cnt = r.join("agy-exhaust.txt");
    let fake = crate::base::testkit::write_exec_script(
        r,
        "fake-agy-exhaust.sh",
        &format!(
            r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
cat >/dev/null
echo '{{"event":"init","init":{{"conversation_id":"conv-ex-1"}}}}'
echo 'HTTP 502 Bad Gateway' >&2
exit 1
"#,
            cnt = cnt.display(),
        ),
    );
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({ "task_runner": { "active": "agy", "runners": { "agy": { "binary": fake } } } }),
    )
    .unwrap();
    let started = crate::engines::runners::start_session(
        r,
        Some("agy"),
        &crate::engines::runners::StartSessionRequest {
            workspace_path: ws.to_string_lossy().into(),
            title: "Exhaust retries".into(),
            prompt: "Check service".into(),
            workspace_kind: "session_dir".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(out["ok"], false, "{out}");
    assert_eq!(out["state"], "failed", "{out}");
    assert_eq!(fs::read_to_string(&cnt).unwrap(), "3", "1 initial + 2 retries = 3 attempts");

    let err = out["error"].as_str().unwrap_or("");
    assert!(err.contains("502 Bad Gateway"), "missing root error: {err}");
    assert!(err.contains("已自动重试 2 次仍失败"), "missing retry count note: {err}");

    let meta = managed_cli::read_meta(r, &started.session_id).unwrap().unwrap();
    assert_eq!(meta.state, SessionState::Failed);
    assert_eq!(meta.native_session_id.as_deref(), Some("conv-ex-1"));

    let evs = crate::engines::runners::events::read_events(r, &started.session_id, 0, 50);
    let retry_evs: Vec<_> = evs.iter().filter(|e| e.kind == "retry").collect();
    assert_eq!(retry_evs.len(), 2, "expected 2 retry events: {retry_evs:?}");
    assert_eq!(evs.last().and_then(|e| e.ok), Some(false));
}

#[test]
fn e2e_worker_does_not_retry_non_retryable_errors() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();

    for (name, stderr_msg) in [
        ("rate_limit", "HTTP 429 Too Many Requests: rate limit exceeded"),
        ("auth_fail", "HTTP 401 Unauthorized: invalid api key"),
        ("bad_param", "HTTP 400 Bad Request: invalid parameter temperature"),
    ] {
        let cnt = r.join(format!("cnt-{name}.txt"));
        let fake = crate::base::testkit::write_exec_script(
            r,
            &format!("fake-codex-{name}.sh"),
            &format!(
                r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
cat >/dev/null
echo '{msg}' >&2
exit 1
"#,
                cnt = cnt.display(),
                msg = stderr_msg,
            ),
        );
        crate::base::util::write_json(
            &r.join("config/runtime.json"),
            &serde_json::json!({ "task_runner": { "active": "codex", "runners": { "codex": { "binary": fake } } } }),
        )
        .unwrap();
        let started = crate::engines::runners::start_session(
            r,
            Some("codex"),
            &crate::engines::runners::StartSessionRequest {
                workspace_path: ws.to_string_lossy().into(),
                title: format!("No retry {name}"),
                prompt: "Run task".into(),
                workspace_kind: "session_dir".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
        assert_eq!(out["state"], "failed", "{name}: {out}");
        assert_eq!(fs::read_to_string(&cnt).unwrap(), "1", "{name} must not retry");
        let err = out["error"].as_str().unwrap_or("");
        assert!(!err.contains("已自动重试"), "{name} error should stay clean: {err}");
        let evs = crate::engines::runners::events::read_events(r, &started.session_id, 0, 50);
        assert!(!evs.iter().any(|e| e.kind == "retry"), "{name} must not emit retry events");
    }
}

#[test]
fn stop_during_backoff_immediately_cancels_without_retrying() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let dummy = crate::base::testkit::write_exec_script(r, "dummy-claude.sh", "#!/bin/sh\nexit 0\n");
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({ "task_runner": { "active": "claude", "runners": { "claude": { "binary": dummy } } } }),
    )
    .unwrap();

    let started_sess = crate::engines::runners::start_session(
        r,
        Some("claude"),
        &crate::engines::runners::StartSessionRequest {
            workspace_path: ws.to_string_lossy().into(),
            title: "Stop in backoff".into(),
            prompt: "Do work".into(),
            workspace_kind: "session_dir".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let sid = started_sess.session_id;
    let meta = managed_cli::read_meta(r, &sid).unwrap().unwrap();
    let (stdout_log, stderr_log) = managed_cli::turn_log_paths(r, &sid, 1);
    let recorder = Arc::new(SessionEventRecorder::new(r, &sid, 1, "claude", &stdout_log));
    recorder.emit_turn_start("Do work");

    let root_buf = r.to_path_buf();
    let sid_clone = sid.clone();
    let attempts = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let attempts_ref = Arc::clone(&attempts);
    let opts = RetryOptions {
        supports_native_resume: true,
        require_no_text_for_rerun: false,
        policy: RetryPolicy {
            max_retries: 2,
            backoff: [Duration::from_secs(5), Duration::from_secs(5)],
            cancel_poll: Duration::from_millis(10),
        },
    };

    let t0 = Instant::now();
    let outcome = execute_turn_with_retry(
        r,
        &meta,
        1,
        "Do work",
        Some(&stderr_log),
        &recorder,
        opts,
        || managed_cli::is_turn_cancelled(r, &sid, 1),
        |_, _, _| {
            let n = attempts_ref.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 1 {
                // Schedule user stop shortly after entering the 5s backoff wait.
                let rb = root_buf.clone();
                let sc = sid_clone.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(40));
                    let _ = managed_cli::stop_session(&rb, &sc);
                });
            }
            Ok(TurnOutput {
                ok: false,
                cancelled: false,
                native_session_id: Some("claude-stop-1".into()),
                assistant_text: Some("partial progress".into()),
                error: Some("claude 执行失败（exit 1）：socket hang up".into()),
                ..Default::default()
            })
        },
    );

    assert!(outcome.cancelled, "must be marked cancelled");
    assert_eq!(attempts.load(Ordering::SeqCst), 1, "must NOT launch retry after user stop");
    assert!(t0.elapsed() < Duration::from_secs(2), "backoff must be interrupted immediately, took {:?}", t0.elapsed());
    assert_eq!(outcome.native_session_id.as_deref(), Some("claude-stop-1"));
    assert_eq!(outcome.assistant_text.as_deref(), Some("partial progress"));
    let saved = managed_cli::read_meta(r, &sid).unwrap().unwrap();
    assert_eq!(saved.native_session_id.as_deref(), Some("claude-stop-1"), "native_session_id should be saved before backoff");
}

#[test]
fn fast_runner_retries_before_tools_but_not_after_tool_side_effects() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let (stdout_log, stderr_log) = managed_cli::turn_log_paths(r, "rs-fast-test-1", 1);
    let meta = ManagedSessionMeta {
        session_id: "rs-fast-test-1".into(),
        runner_id: "fast".into(),
        workspace_path: ws.to_string_lossy().into(),
        native_session_id: Some("fast-native".into()),
        turn_count: 1,
        state: SessionState::Running,
        ..Default::default()
    };

    // Case 1: 0 tools ran -> retries safely with original prompt and succeeds.
    let rec1 = Arc::new(SessionEventRecorder::new(r, "rs-fast-test-1", 1, "fast", &stdout_log));
    let mut seen_prompts = Vec::new();
    let out1 = execute_turn_with_retry(
        r,
        &meta,
        1,
        "Summarize inbox",
        Some(&stderr_log),
        &rec1,
        RetryOptions::worker(false),
        || false,
        |_, prompt, _| {
            seen_prompts.push(prompt.to_string());
            if seen_prompts.len() == 1 {
                Err("Fast Brain HTTP 503: Service Unavailable".into())
            } else {
                Ok(TurnOutput {
                    ok: true,
                    native_session_id: Some("fast-native".into()),
                    assistant_text: Some("Inbox summary".into()),
                    ..Default::default()
                })
            }
        },
    );
    assert!(out1.result.as_ref().is_ok_and(|o| o.ok));
    assert_eq!(out1.retries_done, 1);
    assert_eq!(seen_prompts, vec!["Summarize inbox", "Summarize inbox"]);

    // Case 2: a tool already ran -> fast has no native resume -> must NOT retry.
    let rec2 = Arc::new(SessionEventRecorder::new(r, "rs-fast-test-2", 1, "fast", &stdout_log));
    let mut calls = 0;
    let out2 = execute_turn_with_retry(
        r,
        &meta,
        1,
        "Save draft",
        Some(&stderr_log),
        &rec2,
        RetryOptions::worker(false),
        || false,
        |_, _, _| {
            calls += 1;
            rec2.emit_tool_start("t1", "zeno_save_todo_draft", serde_json::json!({}));
            rec2.emit_tool_done("t1", "zeno_save_todo_draft", true, "saved", serde_json::json!({}));
            Err("Fast Brain HTTP 502: Bad Gateway".into())
        },
    );
    assert!(out2.result.is_err());
    assert_eq!(calls, 1);
    assert_eq!(out2.retries_done, 0);
}

#[test]
fn progress_accumulator_tracks_retry_event_status() {
    let mut acc = crate::engines::runners::events::ProgressAccumulator::default();
    acc.ingest(&[
        crate::data::records::runner::SessionEvent {
            seq: 1,
            turn: 1,
            kind: "tool_start".into(),
            step_id: Some("s1".into()),
            name: Some("Bash".into()),
            ..Default::default()
        },
        crate::data::records::runner::SessionEvent {
            seq: 2,
            turn: 1,
            kind: "retry".into(),
            name: Some("socket_error".into()),
            summary: Some("检测到瞬时网络传输异常（socket_error），2 秒后自动续跑第 1/2 次".into()),
            ..Default::default()
        },
    ]);
    let meta = ManagedSessionMeta {
        state: SessionState::Running,
        started_at: crate::base::util::iso_now(),
        ..Default::default()
    };
    let prog = acc.snapshot(&meta);
    assert_eq!(prog.active_steps, 0);
    assert_eq!(prog.current_label.as_deref(), Some("retrying"));
    assert!(prog.current_detail.as_deref().is_some_and(|d| d.contains("1/2")));
}

#[test]
fn e2e_chat_runner_turn_retries_and_resumes_on_transport_error() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let cnt = r.join("chat-codex-cnt.txt");
    let calls_log = r.join("chat-codex-calls.log");
    let fake = crate::base::testkit::write_exec_script(
        r,
        "fake-chat-codex.sh",
        &format!(
            r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
prompt=$(cat)
printf 'N=%s|ARGS=%s|PROMPT=%s\n' "$n" "$*" "$prompt" >> '{log}'
if [ "$n" -eq 1 ]; then
  echo '{{"type":"thread.started","thread_id":"chat-thr-7"}}'
  echo 'stream disconnected before completion' >&2
  exit 1
fi
echo '{{"type":"thread.started","thread_id":"chat-thr-7"}}'
echo '{{"type":"item.completed","item":{{"type":"agent_message","text":"Chat recovered"}}}}'
exit 0
"#,
            cnt = cnt.display(),
            log = calls_log.display(),
        ),
    );
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({ "task_runner": { "active": "codex", "runners": { "codex": { "binary": fake } } } }),
    )
    .unwrap();

    let mut seen_events = Vec::new();
    let out = managed_cli::execute_chat_runner_turn(
        r,
        "chat01",
        "codex",
        "personal",
        None,
        "Ask Zeno retry",
        "",
        "",
        crate::data::records::chat::ChatPermissionMode::FullAccess,
        None,
        None,
        None,
        "Help inspect repo",
        &|| false,
        &mut |ev| seen_events.push(ev.clone()),
    )
    .unwrap();

    assert!(out.ok);
    assert_eq!(out.assistant_text.as_deref(), Some("Chat recovered"));
    assert_eq!(out.native_session_id.as_deref(), Some("chat-thr-7"));
    assert!(seen_events.iter().any(|e| e.kind == "retry"));
    let log_text = fs::read_to_string(&calls_log).unwrap();
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 2, "{log_text}");
    assert!(lines[1].contains("exec resume chat-thr-7"), "{}", lines[1]);
}

#[test]
fn e2e_resumed_retry_preserves_partial_text_and_keeps_zeno_next_at_end() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let cnt = r.join("partial-cnt.txt");
    let fake = crate::base::testkit::write_exec_script(
        r,
        "fake-claude-partial-resume.sh",
        &format!(
            r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
cat >/dev/null
if [ "$n" -eq 1 ]; then
  echo '{{"type":"system","subtype":"init","session_id":"claude-part-1"}}'
  echo '{{"type":"assistant","parent_tool_use_id":null,"message":{{"content":[{{"type":"text","text":"第一段排查已完成。"}}]}}}}'
  echo 'Error: read ECONNRESET' >&2
  exit 1
fi
echo '{{"type":"system","subtype":"init","session_id":"claude-part-1"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"claude-part-1","result":"第二段修复已验证。\n\n```zeno-next\n{{\"kind\":\"accept\",\"text\":\"可以，继续收尾\"}}\n```"}}'
exit 0
"#,
            cnt = cnt.display(),
        ),
    );
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({ "task_runner": { "active": "claude", "runners": { "claude": { "binary": fake } } } }),
    )
    .unwrap();

    let started = crate::engines::runners::start_session(
        r,
        Some("claude"),
        &crate::engines::runners::StartSessionRequest {
            workspace_path: ws.to_string_lossy().into(),
            title: "Partial merge".into(),
            prompt: "Run analysis and fix".into(),
            workspace_kind: "session_dir".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(out["ok"], true, "{out}");
    let snap = crate::engines::runners::poll_status(r, Some("claude"), &started.session_id, 10, 5.0).unwrap();
    let asst = snap.messages.iter().rfind(|m| m.role == "assistant").expect("assistant message");
    assert!(asst.text.contains("第一段排查已完成。"), "lost prefix from attempt 1: {}", asst.text);
    assert!(asst.text.contains("第二段修复已验证。"), "missing continuation text: {}", asst.text);
    assert_eq!(asst.next.as_ref().map(|n| (n.kind.as_str(), n.text.as_str())), Some(("accept", "可以，继续收尾")));
}

#[test]
fn e2e_retry_preserves_initial_stderr_and_never_cross_reads_prior_stderr() {
    let tmp = crate::base::util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let cnt = r.join("stderr-iso-cnt.txt");
    // Attempt 1 writes ECONNRESET to stderr and exits 1 (triggers retry 1).
    // Attempt 2 fails with a non-retryable error & distinct stderr (must NOT cross-read attempt 1's ECONNRESET!).
    let fake = crate::base::testkit::write_exec_script(
        r,
        "fake-codex-stderr-iso.sh",
        &format!(
            r#"#!/bin/sh
n=0
if [ -f '{cnt}' ]; then n=$(cat '{cnt}'); fi
n=$((n + 1))
printf '%s' "$n" > '{cnt}'
cat >/dev/null
if [ "$n" -eq 1 ]; then
  echo '{{"type":"thread.started","thread_id":"thr-stderr-1"}}'
  echo 'first-attempt-trace: read ECONNRESET' >&2
  exit 1
fi
echo '{{"type":"thread.started","thread_id":"thr-stderr-1"}}'
echo 'second-attempt-logic-bug: syntax mismatch' >&2
exit 1
"#,
            cnt = cnt.display(),
        ),
    );
    crate::base::util::write_json(
        &r.join("config/runtime.json"),
        &serde_json::json!({ "task_runner": { "active": "codex", "runners": { "codex": { "binary": fake } } } }),
    )
    .unwrap();

    let started = crate::engines::runners::start_session(
        r,
        Some("codex"),
        &crate::engines::runners::StartSessionRequest {
            workspace_path: ws.to_string_lossy().into(),
            title: "Stderr isolation".into(),
            prompt: "Investigate".into(),
            workspace_kind: "session_dir".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(out["state"], "failed", "{out}");
    assert_eq!(fs::read_to_string(&cnt).unwrap(), "2", "retry 2 must NOT trigger by cross-reading attempt 1's ECONNRESET stderr");

    let (_, stderr_log) = managed_cli::turn_log_paths(r, &started.session_id, 1);
    let saved_stderr = fs::read_to_string(&stderr_log).unwrap();
    assert!(saved_stderr.contains("first-attempt-trace: read ECONNRESET"), "attempt 1 stderr was overwritten:\n{saved_stderr}");
    assert!(saved_stderr.contains("--- retry 1/2 stderr ---"), "missing retry delimiter:\n{saved_stderr}");
    assert!(saved_stderr.contains("second-attempt-logic-bug: syntax mismatch"), "missing attempt 2 stderr:\n{saved_stderr}");
    assert!(!retry_stderr_path(&stderr_log, 1).exists(), "temp retry stderr file should be cleaned up");
}
