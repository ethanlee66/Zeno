use super::*;
use crate::{
    base::{testkit::write_exec_script, util},
    data::{
        git_tools::valid_git_ref, records::runner::{ManagedSessionMeta, SessionEvent},
        session_store::{runner as store, seed_runner},
    },
};
use serde_json::json;
use std::fs;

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
fn token_validators_and_nonce_reply_work() {
    assert!(valid_git_ref("origin/main") && valid_git_ref("zeno/fix-billing_1"));
    assert!(!valid_git_ref("-evil") && !valid_git_ref("a..b") && !valid_git_ref("feat name"));
    assert!(valid_session_id("rs-codex-1a2b3c-001") && !valid_session_id("--help"));
    assert!(valid_runner_name("my_runner-1") && !valid_runner_name("Bad/Name"));

    let now = util::iso_now();
    let old = "2020-01-01T00:00:00+00:00";
    let running = SessionSnapshot { state: SessionState::Running, ..Default::default() };
    assert!(!replied_after_nonce(&running, "n1", old));

    let waiting = SessionSnapshot {
        state: SessionState::Completed,
        messages: vec![SessionMessage { role: "user".into(), text: "fix it [ref:n1]".into(), ..Default::default() }],
        ..Default::default()
    };
    assert!(!replied_after_nonce(&waiting, "n1", old));

    let answered = SessionSnapshot {
        state: SessionState::Completed,
        messages: vec![
            SessionMessage { role: "user".into(), text: "fix it [ref:n1]".into(), ..Default::default() },
            SessionMessage { role: "assistant".into(), text: "done".into(), ..Default::default() },
        ],
        ..Default::default()
    };
    assert!(replied_after_nonce(&answered, "n1", &now));

    let scrolled_new = SessionSnapshot {
        state: SessionState::Completed,
        messages: vec![SessionMessage { role: "assistant".into(), text: "older".into(), ..Default::default() }],
        ..Default::default()
    };
    assert!(!replied_after_nonce(&scrolled_new, "n1", &now));
    assert!(replied_after_nonce(&scrolled_new, "n1", old));
}

#[test]
fn codex_runner_exec_and_resume_end_to_end() {
    let tmp = util::test_root();
    let r = tmp.path();
    let repo = r.join("repo");
    init_git_repo(&repo);
    let log_args = r.join("codex-args.log");
    let fake = write_exec_script(r, "fake-codex.sh", &format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncat >/dev/null\necho '{{\"type\":\"thread.started\",\"thread_id\":\"codex-thr-99\"}}'\necho '{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"Fixed bug with token=sk-abcdefghijklmnopqrstuvwxyz0123\"}}}}'\n",
        log_args.display()
    ));
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "codex",
            "runners": { "codex": { "binary": fake } }
        }
    })).unwrap();

    let req = StartSessionRequest {
        workspace_path: repo.to_string_lossy().into(),
        repo_path: Some(repo.to_string_lossy().into()),
        title: "Fix auth timeout".into(),
        prompt: "Investigate auth timeout".into(),
        workspace_kind: "worktree".into(),
        use_worktree: true,
        base_ref: Some("HEAD".into()),
        branch: Some("zeno/fix-auth".into()),
        model: Some("gpt-5.4".into()),
        model_options: BTreeMap::from([("reasoningEffort".into(), "high".into())]),
        ..Default::default()
    };
    let started = start_session(r, Some("codex"), &req).unwrap();
    assert_eq!(started.runner_id, "codex");
    assert!(started.worktree_path.as_deref().is_some_and(|p| Path::new(p).is_dir()));
    assert_eq!(started.branch.as_deref(), Some("zeno/fix-auth"));

    // Run turn 1 worker
    let w1 = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(w1["ok"], true);
    let snap1 = poll_status(r, Some("codex"), &started.session_id, 6, 5.0).unwrap();
    assert_eq!(snap1.state, SessionState::Completed);
    let reply = latest_assistant_text(&snap1).unwrap();
    assert!(reply.contains("Fixed bug") && !reply.contains("abcdefghijklmnop"));

    // Follow-up turn 2 uses `codex exec resume codex-thr-99`
    send_followup(r, Some("codex"), &started.session_id, "Please add a unit test [ref:n42]").unwrap();
    let w2 = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(w2["ok"], true);
    let snap2 = poll_status(r, Some("codex"), &started.session_id, 6, 5.0).unwrap();
    assert!(replied_after_nonce(&snap2, "n42", &util::iso_now()));
    let logged = fs::read_to_string(&log_args).unwrap();
    assert!(logged.contains("exec --json") && logged.contains("--dangerously-bypass-approvals-and-sandbox"), "{logged}");
    assert!(logged.contains("exec resume codex-thr-99 --json --dangerously-bypass-approvals-and-sandbox"), "{logged}");
}

#[test]
fn agy_runner_uses_official_flags_and_session_settings() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("work-dir");
    fs::create_dir_all(&ws).unwrap();
    let cap_args = r.join("agy-args.log");
    let cap_settings = r.join("agy-settings-copy.json");
    let fake = write_exec_script(r, "fake-agy.sh", &format!(
        "#!/bin/sh\nif [ \"$1\" = \"models\" ]; then echo 'gemini-4-neon'; exit 0; fi\nprintf '%s\\n' \"$*\" >> '{}'\nprev=''\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"--settings\" ]; then cp \"$a\" '{}'; fi\n  prev=\"$a\"\ndone\ncat >/dev/null\necho '{{\"event\":\"init\",\"init\":{{\"conversation_id\":\"conv-agy-77\"}}}}'\necho '{{\"event\":\"result\",\"result\":{{\"status\":\"SUCCESS\",\"response\":\"Plan ready\"}}}}'\n",
        cap_args.display(), cap_settings.display()
    ));
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "agy",
            "runners": { "agy": { "binary": fake } }
        }
    })).unwrap();

    let req = StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Design caching".into(),
        prompt: "Draft a caching plan".into(),
        workspace_kind: "session_dir".into(),
        model: Some("gemini-4-neon".into()),
        model_options: BTreeMap::from([("effort".into(), "high".into())]),
        ..Default::default()
    };
    let started = start_session(r, Some("agy"), &req).unwrap();
    assert_eq!(crate::tools::turn_host::run_worker(r, &started.session_id).unwrap()["ok"], true);
    let args_text = fs::read_to_string(&cap_args).unwrap();
    assert!(args_text.contains("--input-format stream-json"));
    assert!(args_text.contains("--output-format stream-json"));
    assert!(args_text.contains("--dangerously-skip-permissions") && !args_text.contains("--sandbox"));

    send_followup(r, Some("agy"), &started.session_id, "Approved, go ahead [ref:d1]").unwrap();
    assert_eq!(crate::tools::turn_host::run_worker(r, &started.session_id).unwrap()["ok"], true);
    let args_text = fs::read_to_string(&cap_args).unwrap();
    assert!(args_text.contains("--dangerously-skip-permissions"));
    assert!(args_text.contains("--resume conv-agy-77"));
    let settings_doc = util::read_json(&cap_settings);
    assert_eq!(settings_doc["enableTerminalSandbox"], false);
    assert_eq!(settings_doc["allowNonWorkspaceAccess"], true);
}

#[test]
fn opencode_runner_lists_models_and_resumes_session() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("oc-dir");
    fs::create_dir_all(&ws).unwrap();
    let cap_args = r.join("oc-args.log");
    let fake = write_exec_script(r, "fake-opencode.sh", &format!(
        "#!/bin/sh\nif [ \"$1\" = \"models\" ]; then printf 'opencode/fast-1\\ndeepseek/v4\\n'; exit 0; fi\nprintf '%s\\n' \"$*\" >> '{}'\necho '{{\"type\":\"text\",\"sessionID\":\"oc-sess-5\",\"part\":{{\"text\":\"All done\"}}}}'\n",
        cap_args.display()
    ));
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "opencode",
            "runners": { "opencode": { "binary": fake } }
        }
    })).unwrap();

    let models = list_models_for(r, Some("opencode"));
    assert_eq!(models["runner_available"], true);
    assert_eq!(models["providers"][0]["models"][0]["id"], "opencode/fast-1");

    let started = start_session(r, Some("opencode"), &StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Tidy docs".into(),
        prompt: "Update docs".into(),
        workspace_kind: "session_dir".into(),
        model: Some("opencode/fast-1".into()),
        ..Default::default()
    }).unwrap();
    assert_eq!(crate::tools::turn_host::run_worker(r, &started.session_id).unwrap()["ok"], true);
    send_followup(r, Some("opencode"), &started.session_id, "Check links [ref:oc1]").unwrap();
    assert_eq!(crate::tools::turn_host::run_worker(r, &started.session_id).unwrap()["ok"], true);
    let logged = fs::read_to_string(&cap_args).unwrap();
    assert!(logged.contains("run --format json --dir"));
    assert!(logged.contains("--session oc-sess-5"));
}

#[test]
fn external_runner_speaks_zeno_runner_v1_protocol() {
    let tmp = util::test_root();
    let r = tmp.path();
    let plugin = write_exec_script(r, "fake-ext-runner.sh", r#"#!/bin/sh
cmd="$1"; shift
case "$cmd" in
  manifest)
    echo '{"protocol_version":1,"id":"external:demo","label":"Demo Plugin","manages_worktree":true,"supports_followup":true,"supports_model_catalog":true,"supports_open_external":true}'
    ;;
  models)
    echo '{"providers":[{"id":"demo","driver":"demo","label":"Demo","models":[{"id":"demo-1","label":"Demo 1"}]}]}'
    ;;
  start)
    cat >/dev/null
    echo '{"session_id":"ext-sess-101","title":"Demo task","branch":"feat/demo","link":"https://example.invalid/s/101"}'
    ;;
  status)
    long=$(printf 'x%.0s' $(seq 400))
    echo '{"state":"completed","waiting_for_owner":true,"error":"quota exceeded, token=sk-abcdefghijklmnopqrstuvwxyz0123 '"$long"'","messages":[{"role":"user","text":"hi [ref:x1]"},{"role":"assistant","text":"completed cleanly"}]}'
    ;;
  send)
    cat >/dev/null
    echo '{"ok":true,"message_id":"m-1"}'
    ;;
  open)
    cat >/dev/null
    echo '{"ok":true}'
    ;;
  *)
    echo "unknown subcommand: $cmd" >&2
    exit 2
    ;;
esac
"#);
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "external:demo",
            "external": {
                "demo": { "command": plugin, "label": "Demo Plugin" }
            }
        }
    })).unwrap();

    assert_eq!(active_runner_id(r), "external:demo");
    let caps = capabilities(r, None).unwrap();
    assert!(caps.manages_worktree && caps.supports_open_external);
    assert!(!caps.supports_read_only, "a plugin that does not say so cannot run read-only");
    let started = start_session(r, None, &StartSessionRequest {
        workspace_path: r.to_string_lossy().into(),
        title: "Demo task".into(),
        prompt: "Run demo".into(),
        ..Default::default()
    }).unwrap();
    assert_eq!(started.session_id, "ext-sess-101");
    let snap = poll_status(r, Some("external:demo"), "ext-sess-101", 6, 5.0).unwrap();
    assert_eq!((snap.state, snap.waiting_for_owner), (SessionState::Completed, false), "only a running turn can wait");
    assert!(replied_after_nonce(&snap, "x1", &util::iso_now()));
    let error = snap.error.unwrap();
    assert!(error.starts_with("quota exceeded") && !error.contains("sk-abcdef") && error.chars().count() <= 321, "{error}");
    assert_eq!(send_followup(r, Some("external:demo"), "ext-sess-101", "follow up").unwrap()["ok"], true);
    assert_eq!(open_external(r, Some("external:demo"), "ext-sess-101", r).unwrap()["ok"], true);
}

#[test]
fn runner_worktree_roots_reject_broad_or_relative_paths() {
    use registry::acceptable_worktree_root as ok;
    let (home, data) = (Path::new("/home/user"), Path::new("/home/user/ZenoData"));
    assert!(ok(Path::new("/home/user/.agent-runner/worktrees"), home, data));
    assert!(ok(Path::new("/home/user/ZenoData/state/worktrees"), home, data));
    assert!(ok(Path::new("/opt/runner/worktrees"), home, data));
    for bad in ["/", "/home", "/home/user", "/home/user/ZenoData", "/tmp/wt", "relative/a/b/c",
                "/home/user/../other/wt", "/home/user/code", "/home/user/Desktop"] {
        assert!(!ok(Path::new(bad), home, data), "{bad} should be rejected");
    }
    // A data root deeper than 3 components still protects its ancestors.
    let deep = Path::new("/Volumes/disk/zeno/data");
    assert!(!ok(Path::new("/Volumes/disk/zeno"), home, deep) && ok(Path::new("/Volumes/disk/zeno/data/wt"), home, deep));
}

#[test]
fn all_worktree_roots_skips_unsafe_root_from_external_manifest() {
    let tmp = util::test_root();
    let r = tmp.path();
    let plugin = write_exec_script(r, "wide-root-runner.sh", r#"#!/bin/sh
case "$1" in
  manifest) echo '{"protocol_version":1,"id":"external:wide","label":"Wide","worktree_root":"/"}' ;;
  *) exit 2 ;;
esac
"#);
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": { "external": { "wide": { "command": plugin } } }
    })).unwrap();
    assert_eq!(capabilities(r, Some("external:wide")).unwrap().worktree_root.as_deref(), Some(Path::new("/")));
    let roots = all_worktree_roots(r);
    assert!(!roots.iter().any(|p| p == Path::new("/")), "{roots:?}");
}

#[test]
fn a_session_in_an_owner_folder_can_reach_its_own_directory() {
    let tmp = util::test_root();
    let r = tmp.path();
    let (folder, own) = (r.join("owner"), r.join("session-workspaces/work/p_1"));
    for d in [folder.join("inputs"), own.join("inputs")] { fs::create_dir_all(d).unwrap(); }
    let mut meta = ManagedSessionMeta {
        workspace_path: folder.to_string_lossy().into(),
        workspace_kind: crate::data::records::task::SESSION_DIR.into(),
        inputs_dir: Some(own.join("inputs").to_string_lossy().into()),
        ..Default::default()
    };
    let own_s = own.to_string_lossy().into_owned();
    let added = |args: Vec<String>| args.windows(2).any(|w| w[0] == "--add-dir" && w[1] == own_s);
    let rule = format!("{own_s}/**");
    assert!(added(claude::build_turn_args(r, &meta, Path::new("/bin/claude"), "{}", None)));
    assert!(added(agy::build_turn_args(r, &meta, Path::new("/bin/agy"), Path::new("/s.json"))));
    assert_eq!(opencode::session_config(r, &meta).unwrap()["permission"]["external_directory"][&rule], "allow");

    // Its own directory as cwd, a code session's sidecar and a chat's staged files add nothing.
    meta.workspace_path = own_s.clone();
    assert!(meta.own_session_dir().is_none());
    meta.workspace_path = folder.to_string_lossy().into();
    meta.workspace_kind = crate::data::records::task::WORKTREE.into();
    assert!(meta.own_session_dir().is_none());
    meta.workspace_kind = crate::data::records::task::SESSION_DIR.into();
    meta.session_id = "chat-s_1".into();
    assert!(meta.own_session_dir().is_none());
}

#[test]
fn codex_resume_keeps_sandbox_approval_and_git_check_overrides() {
    let tmp = util::test_root();
    let r = tmp.path();
    let bin = Path::new("/bin/codex");
    let mut meta = ManagedSessionMeta {
        workspace_path: r.to_string_lossy().into(),
        workspace_kind: crate::data::records::task::SESSION_DIR.into(),
        native_session_id: Some("thr-1".into()),
        model: Some("gpt-5.4".into()),
        ..Default::default()
    };
    let args = codex::build_turn_args(r, &meta, bin);
    assert_eq!(&args[1..5], ["exec", "resume", "thr-1", "--json"]);
    assert!(args.contains(&"--dangerously-bypass-approvals-and-sandbox".to_string()));
    assert!(args.contains(&"--skip-git-repo-check".to_string()));
    assert_eq!(args.last().map(String::as_str), Some("-"));
    assert_eq!(args.iter().filter(|a| *a == "-").count(), 1);

    // Design-only resume stays read-only without bypass; git workspaces keep the trust check.
    meta.design_only = true;
    meta.workspace_kind = crate::data::records::task::WORKTREE.into();
    let args = codex::build_turn_args(r, &meta, bin);
    assert!(args.windows(2).any(|w| w == ["-c", "sandbox_mode=\"read-only\""]));
    assert!(!args.contains(&"--dangerously-bypass-approvals-and-sandbox".to_string()));
    assert!(!args.contains(&"--skip-git-repo-check".to_string()));
    assert_eq!(args.last().map(String::as_str), Some("-"));
}

#[test]
fn opencode_prompt_file_puts_message_before_file_flag() {
    let tmp = util::test_root();
    let r = tmp.path();
    let meta = ManagedSessionMeta { workspace_path: r.to_string_lossy().into(), ..Default::default() };
    let pf = r.join("turn-1.input.md");
    let args = opencode::build_turn_args(r, &meta, Path::new("/bin/opencode"), "ignored", Some(&pf));
    let n = args.len();
    assert_eq!(args[n - 3], "Follow the full task instructions in the attached file.");
    assert_eq!(args[n - 2], "-f");
    assert_eq!(args[n - 1], pf.to_string_lossy());
}

#[test]
fn opencode_prompt_file_always_on_windows() {
    let big = "x".repeat(60 * 1024 + 1);
    assert!(!opencode::use_prompt_file("line 1\nline 2", false));
    assert!(opencode::use_prompt_file(&big, false));
    assert!(opencode::use_prompt_file("short", true));
    assert!(opencode::use_prompt_file("line 1\nline 2", true));
}

#[test]
fn agy_exit_zero_without_success_result_fails_the_turn() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("agy-ws");
    fs::create_dir_all(&ws).unwrap();
    let fake = write_exec_script(r, "fake-agy-trunc.sh",
        "#!/bin/sh\ncat >/dev/null\necho '{\"event\":\"init\",\"init\":{\"conversation_id\":\"conv-t\"}}'\necho '{\"event\":\"delta\",\"text\":\"partial\"}'\n");
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": { "active": "agy", "runners": { "agy": { "binary": fake } } }
    })).unwrap();
    let started = start_session(r, Some("agy"), &StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Truncated".into(),
        prompt: "Do it".into(),
        workspace_kind: "session_dir".into(),
        ..Default::default()
    }).unwrap();
    let w = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(w["ok"], false);
    assert!(w["error"].as_str().unwrap().contains("未返回最终结果"));
    let meta = managed_cli::read_meta(r, &started.session_id).unwrap().unwrap();
    assert_eq!(meta.native_session_id.as_deref(), Some("conv-t"));
}

#[test]
fn external_start_timeout_defaults_and_clamps() {
    let parse = |v: Value| serde_json::from_value::<external::ExternalRunnerConfig>(v).unwrap().start_timeout();
    assert_eq!(parse(json!({"command": "x"})), 120);
    assert_eq!(parse(json!({"command": "x", "start_timeout_secs": 240})), 240);
    assert_eq!(parse(json!({"command": "x", "start_timeout_secs": 1})), 10);
    assert_eq!(parse(json!({"command": "x", "start_timeout_secs": 99999})), 600);
}

#[test]
fn managed_followup_rejected_while_worker_spawn_pending() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let fake = write_exec_script(r, "fake-codex-noop.sh", "#!/bin/sh\ncat >/dev/null\n");
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": { "active": "codex", "runners": { "codex": { "binary": fake } } }
    })).unwrap();
    let started = start_session(r, Some("codex"), &StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Race".into(),
        prompt: "Go".into(),
        workspace_kind: "session_dir".into(),
        ..Default::default()
    }).unwrap();
    let sid = &started.session_id;
    let rewrite = |f: &dyn Fn(&mut ManagedSessionMeta)| {
        store::update_meta(r, sid, |m| { f(m); Ok(()) }).unwrap().unwrap();
    };
    let prompts = || fs::read_dir(managed_cli::session_dir(r, sid).join("turns")).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".prompt")).count();

    // Worker kicked but pid not yet recorded: a follow-up must not launch a second worker.
    let err = send_followup(r, Some("codex"), sid, "second").unwrap_err();
    assert!(err.contains("仍在运行"));
    assert_eq!((store::messages(r, sid, None).unwrap().len(), prompts()), (1, 1), "a refused follow-up leaves nothing");
    // Live worker pid: still rejected.
    rewrite(&|m| m.active_pid = Some(std::process::id()));
    assert!(send_followup(r, Some("codex"), sid, "second").is_err());
    // Recorded pid is dead: allowed.
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    rewrite(&|m| m.active_pid = Some(dead));
    assert_eq!(send_followup(r, Some("codex"), sid, "after crash").unwrap()["turn"], 2);
    // Immediately after that follow-up the new spawn is pending again: rejected.
    assert!(send_followup(r, Some("codex"), sid, "third").is_err());
    // Spawn grace expired with no pid: allowed.
    rewrite(&|m| m.updated_at = "2020-01-01T00:00:00+00:00".into());
    assert_eq!(send_followup(r, Some("codex"), sid, "retry").unwrap()["turn"], 3);
    assert_eq!((store::messages(r, sid, None).unwrap().len(), prompts()), (3, 3));
}

#[test]
fn of_parallel_followups_one_wins_and_a_turn_without_its_prompt_never_runs() {
    let tmp = util::test_root();
    let r = tmp.path();
    let sid = "rs-codex-1-001";
    seed_runner(r, sid, json!({"runner_id": "codex", "state": "completed", "turn_count": 1}), vec![], vec![]);
    let sent: Vec<Result<Value>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..4).map(|i| s.spawn(move || managed_cli::send_followup(r, sid, &format!("message {i}")))).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(sent.iter().filter(|x| x.is_ok()).count(), 1, "{sent:?}");
    let msgs = store::messages(r, sid, None).unwrap();
    assert_eq!((msgs.len(), msgs[0].turn), (1, Some(2)));
    assert_eq!(managed_cli::read_turn_prompt(r, sid, 2).as_deref(), Some(msgs[0].text.as_str()), "the prompt of the one that was accepted");

    // A worker of an earlier kick arrives between the claim of the next turn and its files.
    store::update_meta(r, sid, |m| { m.turn_count = 3; Ok(()) }).unwrap();
    assert_eq!(crate::tools::turn_host::run_worker(r, sid).unwrap()["skipped"], true);
    let meta = managed_cli::read_meta(r, sid).unwrap().unwrap();
    assert_eq!((meta.state, meta.active_pid), (SessionState::Running, None));

    // A follow-up whose files cannot be written frees the session again.
    store::update_meta(r, sid, |m| { m.state = SessionState::Completed; Ok(()) }).unwrap();
    let turns = managed_cli::session_dir(r, sid).join("turns");
    fs::remove_dir_all(&turns).unwrap();
    fs::write(&turns, "in the way").unwrap();
    assert!(managed_cli::send_followup(r, sid, "lost").is_err());
    let meta = managed_cli::read_meta(r, sid).unwrap().unwrap();
    assert!(meta.state == SessionState::Failed && meta.error.is_some() && meta.turn_count == 4);
}

#[test]
fn a_completed_turn_is_never_seen_without_its_reply() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let fake = write_exec_script(r, "fake-codex-done.sh", "#!/bin/sh\ncat >/dev/null\necho '{\"type\":\"item.completed\",\"item\":{\"id\":\"m\",\"type\":\"agent_message\",\"text\":\"All done\"}}'\n");
    util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "codex", "runners": {"codex": {"binary": fake}}}})).unwrap();
    let sid = start_session(r, Some("codex"), &StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(), title: "Done".into(), prompt: "Go".into(), workspace_kind: "session_dir".into(), ..Default::default()
    }).unwrap().session_id;
    std::thread::scope(|s| {
        let worker = s.spawn(|| crate::tools::turn_host::run_worker(r, &sid).unwrap());
        let mut tail = events::SessionTail::default();
        let mut kinds = vec![];
        let start = std::time::Instant::now();
        loop {
            assert!(start.elapsed().as_secs() < 30, "the turn did not end");
            if tail.changed(r, &sid) {
                let read = tail.read(r, &sid).unwrap();
                kinds.extend(read.events.into_iter().map(|e| e.kind));
                if !is_active(&read.snapshot) {
                    assert_eq!(latest_assistant_text(&read.snapshot).as_deref(), Some("All done"));
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!((kinds[0].as_str(), kinds.last().map(String::as_str)), ("turn_start", Some("turn_end")));
        assert_eq!(worker.join().unwrap()["ok"], true);
        assert!(tail.read(r, &sid).unwrap().events.is_empty() && !tail.changed(r, &sid));
    });
}

#[test]
fn allow_spawn_defaults_sandbox_rule_and_api_round_trip() {
    let root = util::test_root();
    let r = root.path();
    let set = |tr: Value| util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": tr})).unwrap();
    set(json!({}));
    let ids = ["codex", "agy", "opencode", "external:t3", "nope"];
    let flags = |r: &Path| ids.map(|id| allow_spawn(r, id));
    // Defaults: built-in codex / claude / agy on; opencode and external plugins off unless opted in.
    assert_eq!(flags(r), [true, true, false, false, false]);
    set(json!({"external": {"t3": {"command": "/bin/echo", "allow_spawn": true}}, "runners": {"opencode": {"allow_spawn": true}, "agy": {"allow_spawn": false}}}));
    assert_eq!(flags(r), [true, false, true, true, false]);
    // GET / PUT keep the flags, drop legacy spawn_daily_max / timeout_secs / permission_mode / sandbox on save, and each runner row reports its effective flag.
    set(json!({"spawn_daily_max": 10, "timeout_secs": 1800}));
    let (code, out) = registry::put_api(r, &json!({
        "runners_config": {"opencode": {"allow_spawn": true}, "agy": {"permission_mode": "sandbox"}, "codex": {"sandbox": "workspace-write"}},
        "external": {"t3": {"command": "/bin/echo", "allow_spawn": true}, "other": {"command": "/bin/echo"}},
    })).unwrap();
    assert_eq!(code, 200, "{out}");
    assert!(out.get("spawn_daily_max").is_none() && out.get("timeout_secs").is_none());
    assert!(out["runners_config"]["agy"].get("permission_mode").is_none() && out["runners_config"]["codex"].get("sandbox").is_none());
    assert_eq!((&out["external"]["t3"]["allow_spawn"], &out["runners_config"]["opencode"]["allow_spawn"]), (&json!(true), &json!(true)));
    assert!(out["external"]["other"].get("allow_spawn").is_none());
    let row = |id: &str| out["runners"].as_array().unwrap().iter().find(|x| x["id"] == id).cloned().unwrap_or_default();
    assert_eq!((&row("external:t3")["allow_spawn"], &row("external:other")["allow_spawn"], &row("opencode")["allow_spawn"]), (&json!(true), &json!(false), &json!(true)));
    let stored = util::read_json(&r.join("config/runtime.json"))["task_runner"].clone();
    assert_eq!(&stored["external"]["t3"]["allow_spawn"], &json!(true));
    assert!(stored.get("spawn_daily_max").is_none() && stored.get("timeout_secs").is_none());
}

#[test]
fn agy_runner_fails_when_permission_denied_with_empty_response() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("work-dir");
    fs::create_dir_all(&ws).unwrap();
    let fake = write_exec_script(r, "fake-agy-denied.sh", "\
#!/bin/sh
cat >/dev/null
echo '{\"event\":\"init\",\"conversation_id\":\"conv-denied-1\",\"init\":{\"model\":\"gemini-4-neon\"}}'
echo '{\"event\":\"result\",\"result\":{\"conversation_id\":\"conv-denied-1\",\"status\":\"SUCCESS\",\"response\":\"\",\"denied_actions\":[{\"action\":\"command\",\"display_name\":\"Bash\"}]}}'
echo 'jetski: no output produced — a tool required the \"command\" permission' >&2
exit 0
");
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": { "active": "agy", "runners": { "agy": { "binary": fake } } }
    })).unwrap();
    let req = StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Denied turn".into(),
        prompt: "Do the fix".into(),
        workspace_kind: "session_dir".into(),
        ..Default::default()
    };
    let started = start_session(r, Some("agy"), &req).unwrap();
    let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(out["ok"], false, "{out}");
    assert_eq!(out["state"], "failed", "{out}");
    let err = out["error"].as_str().unwrap_or("");
    assert!(err.contains("Bash (command)") && err.contains("自动拒绝"), "unexpected error: {err}");
    let snap = poll_status(r, Some("agy"), &started.session_id, 5, 5.0).unwrap();
    assert_eq!(snap.state, SessionState::Failed);
}

#[test]
fn runners_get_the_worktree_git_common_dir() {
    let tmp = util::test_root();
    let r = tmp.path();
    let repo_dir = tempfile::tempdir().unwrap();
    let repo = repo_dir.path();
    init_git_repo(repo);
    let wt_parent = tempfile::tempdir().unwrap();
    let wt = wt_parent.path().join("wt-branch");
    let ok = std::process::Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "worktree", "add", "-b", "fix/test-wt", &wt.to_string_lossy(), "HEAD"])
        .status().unwrap().success();
    assert!(ok, "git worktree add failed");

    let git_common = fs::canonicalize(repo.join(".git")).unwrap();
    let git_common_s = git_common.to_string_lossy().into_owned();

    let mut meta = ManagedSessionMeta {
        workspace_path: wt.to_string_lossy().into(),
        use_worktree: true,
        ..Default::default()
    };
    let agy_full_args = agy::build_turn_args(r, &meta, Path::new("/bin/agy"), Path::new("/tmp/s.json"));
    let add_dirs: Vec<&str> = agy_full_args.windows(2).filter(|w| w[0] == "--add-dir").map(|w| w[1].as_str()).collect();
    assert_eq!(add_dirs, vec![git_common_s.as_str()], "{agy_full_args:?}");
    assert!(agy_full_args.windows(2).any(|w| w == ["--print-timeout", "0s"]), "{agy_full_args:?}");
    assert!(agy_full_args.iter().any(|a| a == "--dangerously-skip-permissions") && !agy_full_args.iter().any(|a| a == "--sandbox"), "{agy_full_args:?}");

    let codex_full_args = codex::build_turn_args(r, &meta, Path::new("/bin/codex"));
    assert!(codex_full_args.iter().any(|a| a == "--dangerously-bypass-approvals-and-sandbox"), "{codex_full_args:?}");
    meta.native_session_id = Some("thr-1".into());
    let codex_resume_full = codex::build_turn_args(r, &meta, Path::new("/bin/codex"));
    assert!(codex_resume_full.iter().any(|a| a == "--dangerously-bypass-approvals-and-sandbox"), "{codex_resume_full:?}");

    meta.design_only = true;
    meta.native_session_id = None;
    let codex_design_args = codex::build_turn_args(r, &meta, Path::new("/bin/codex"));
    assert!(codex_design_args.windows(2).any(|w| w == ["-s", "read-only"]) && !codex_design_args.iter().any(|a| a == "--dangerously-bypass-approvals-and-sandbox"), "{codex_design_args:?}");
}

#[test]
fn agy_runner_streams_structured_events_and_progress() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("work-stream");
    fs::create_dir_all(&ws).unwrap();
    let fake = write_exec_script(r, "fake-agy-stream.sh", r#"#!/bin/sh
cat >/dev/null
echo '{"event":"init","init":{"conversation_id":"conv-stream-1"}}'
echo '{"event":"step_update","step_update":{"step_index":1,"step_type":"tool","state":"ACTIVE","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"/tmp/a.tsx","api_key":"sk-abcdefghijklmnopqrstuvwxyz"}}}}'
echo '{"event":"step_update","step_update":{"step_index":1,"step_type":"tool","state":"DONE","tool_name":"read_file","tool_info":{"name":"read_file","output":"const ok = true; token=sk-abcdefghijklmnopqrstuvwxyz0123"}}}'
echo '{"event":"step_update","step_update":{"step_index":2,"step_type":"agent_response","state":"ACTIVE","text_delta":"Checked file. "}}'
echo '{"event":"step_update","step_update":{"step_index":2,"step_type":"agent_response","state":"DONE","text_delta":"Applying edit."}}'
echo '{"event":"result","result":{"status":"SUCCESS","response":"Done editing."}}'
"#);
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": { "active": "agy", "runners": { "agy": { "binary": fake } } }
    })).unwrap();
    let req = StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Stream events test".into(),
        prompt: "Inspect and fix".into(),
        workspace_kind: "session_dir".into(),
        ..Default::default()
    };
    let started = start_session(r, Some("agy"), &req).unwrap();
    let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(out["ok"], true, "{out}");

    let evs = events::read_events(r, &started.session_id, 0, 100);
    let kinds: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
    assert!(kinds.contains(&"turn_start"), "{kinds:?}");
    assert!(kinds.contains(&"tool_start"), "{kinds:?}");
    assert!(kinds.contains(&"tool_done"), "{kinds:?}");
    assert!(kinds.contains(&"text"), "{kinds:?}");
    assert!(kinds.contains(&"turn_end"), "{kinds:?}");

    let start_ev = evs.iter().find(|e| e.kind == "tool_start").unwrap();
    assert_eq!(start_ev.name.as_deref(), Some("read_file"));
    assert_eq!(start_ev.arguments.as_ref().unwrap()["api_key"], "<redacted>");

    let done_ev = evs.iter().find(|e| e.kind == "tool_done").unwrap();
    assert_eq!(done_ev.ok, Some(true));
    assert!(!done_ev.summary.as_deref().unwrap_or("").contains("abcdefghijklmnop"));

    let snap = poll_status(r, Some("agy"), &started.session_id, 6, 5.0).unwrap();
    let prog = snap.progress.expect("progress should be populated");
    assert_eq!(prog.step_count, 1);
    assert_eq!(prog.completed_steps, 1);
    assert_eq!(prog.active_steps, 0);
}

#[test]
fn codex_runner_streams_tool_and_reasoning_events() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("work-codex-stream");
    fs::create_dir_all(&ws).unwrap();
    let fake = write_exec_script(r, "fake-codex-stream.sh", r#"#!/bin/sh
cat >/dev/null
echo '{"type":"thread.started","thread_id":"codex-stream-1"}'
echo '{"type":"item.started","item":{"id":"cmd-1","type":"command_execution","command":"npm run build"}}'
echo '{"type":"item.completed","item":{"id":"cmd-1","type":"command_execution","command":"npm run build","exit_code":0,"aggregated_output":"Build succeeded"}}'
echo '{"type":"item.completed","item":{"id":"r-1","type":"reasoning","text":"Verified build output"}}'
echo '{"type":"item.completed","item":{"id":"m-1","type":"agent_message","text":"All green"}}'
"#);
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": { "active": "codex", "runners": { "codex": { "binary": fake } } }
    })).unwrap();
    let req = StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Codex stream test".into(),
        prompt: "Run build".into(),
        workspace_kind: "session_dir".into(),
        ..Default::default()
    };
    let started = start_session(r, Some("codex"), &req).unwrap();
    let out = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(out["ok"], true, "{out}");

    let evs = events::read_events(r, &started.session_id, 0, 100);
    assert!(evs.iter().any(|e| e.kind == "tool_start" && e.name.as_deref() == Some("run_command")));
    assert!(evs.iter().any(|e| e.kind == "tool_done" && e.ok == Some(true) && e.summary.as_deref() == Some("Build succeeded")));
    assert!(evs.iter().any(|e| e.kind == "thinking" && e.text.as_deref() == Some("Verified build output")));
    assert!(evs.iter().any(|e| e.kind == "text" && e.text.as_deref() == Some("All green")));
}

#[test]
fn two_recorders_of_one_session_number_their_events_uniquely() {
    let tmp = util::test_root();
    let r = tmp.path();
    let sid = "rs-agy-two";
    seed_runner(r, sid, json!({"state": "running", "turn_count": 1}), vec![], vec![json!({"seq": 7, "turn": 1, "kind": "text", "text": "old"})]);
    let seen = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for w in 0..2 {
            let seen = &seen;
            s.spawn(move || {
                let (tx, rx) = std::sync::mpsc::channel();
                let tx = std::sync::Mutex::new(tx);
                let listener: events::EventListener = std::sync::Arc::new(move |e: &SessionEvent| { let _ = tx.lock().unwrap().send(e.seq); });
                let rec = events::SessionEventRecorder::with_listener(r, sid, 1, "agy", &r.join(format!("out-{w}.log")), Some(listener));
                for i in 0..20 { rec.emit_tool_start(&format!("{w}-{i}"), "read_file", json!({})); }
                let mine: Vec<u64> = rx.try_iter().collect();
                assert!(mine.len() == 20 && mine.is_sorted(), "the listener gets the stored numbers in order: {mine:?}");
                seen.lock().unwrap().extend(mine);
            });
        }
    });
    let mut seen = seen.into_inner().unwrap();
    seen.sort_unstable();
    assert_eq!(seen, (8..48).collect::<Vec<u64>>());
    assert_eq!(events::read_events(r, sid, 7, 0).iter().map(|e| e.seq).collect::<Vec<_>>(), seen);
}

#[test]
fn an_event_that_cannot_be_stored_still_reaches_the_listener() {
    let tmp = util::test_root();
    let r = tmp.path();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let listener: events::EventListener = std::sync::Arc::new(move |e: &SessionEvent| { let _ = tx.lock().unwrap().send((e.seq, e.kind.clone())); });
    let rec = events::SessionEventRecorder::with_listener(r, "chat-s_gone", 1, "agy", &r.join("out.log"), Some(listener));
    rec.emit_turn_start("hi");
    rec.finish_turn(true, None);
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [(1, "turn_start".to_string()), (2, "turn_end".to_string())]);
    assert!(managed_cli::read_meta(r, "chat-s_gone").unwrap().is_none(), "an event never creates a session");
    let log = fs::read_to_string(r.join("state/events.log")).unwrap();
    assert_eq!(log.matches("are not stored").count(), 1);
}

#[test]
fn create_worktree_allows_partial_clone_lazy_fetch_and_rolls_back_orphan_branch() {
    let tmp = util::test_root();
    let r = tmp.path();
    let sandbox = tempfile::tempdir().unwrap();
    let origin = sandbox.path().join("origin");
    let clone = sandbox.path().join("clone");
    init_git_repo(&origin);

    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Zeno Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Zeno Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {:?} in {} failed: {}", args, dir.display(), String::from_utf8_lossy(&out.stderr));
    };

    // Enable partial-clone filtering on the local origin and add two extra branches whose blobs
    // won't be fetched during a blobless clone of `main`.
    git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    git(&origin, &["checkout", "-b", "prod"]);
    fs::write(origin.join("prod.txt"), "lazy-fetched-blob\n").unwrap();
    git(&origin, &["add", "prod.txt"]);
    git(&origin, &["commit", "-m", "add prod file"]);
    git(&origin, &["checkout", "main"]);
    git(&origin, &["checkout", "-b", "broken"]);
    fs::write(origin.join("broken.txt"), "unreachable-blob\n").unwrap();
    git(&origin, &["add", "broken.txt"]);
    git(&origin, &["commit", "-m", "add broken file"]);
    git(&origin, &["checkout", "main"]);

    let p = origin.to_string_lossy().replace('\\', "/");
    let origin_url = if p.starts_with('/') { format!("file://{p}") } else { format!("file:///{p}") };
    git(sandbox.path(), &["clone", "--filter=blob:none", "--branch", "main", &origin_url, &clone.to_string_lossy()]);

    // Confirm `origin/prod:prod.txt` is truly missing locally (would fail under GIT_NO_LAZY_FETCH=1).
    let missing = std::process::Command::new("git")
        .current_dir(&clone)
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["cat-file", "-e", "origin/prod:prod.txt"])
        .status()
        .unwrap();
    assert!(!missing.success(), "expected blobless partial clone to lack origin/prod:prod.txt locally");

    // 1) `create_worktree` must lazy-fetch the missing blob from the promisor remote and succeed.
    let (wt_dir, branch) = worktree_mgr::create_worktree(r, &clone, Some("origin/prod"), Some("zeno/partial-ok"), "partial ok").unwrap();
    assert_eq!(branch, "zeno/partial-ok");
    assert_eq!(fs::read_to_string(wt_dir.join("prod.txt")).unwrap(), "lazy-fetched-blob\n");

    // 2) If checkout fails mid-way (promisor remote gone), the freshly-created branch must be rolled back.
    fs::remove_dir_all(&origin).unwrap();
    let err = worktree_mgr::create_worktree(r, &clone, Some("origin/broken"), Some("zeno/should-rollback"), "rollback").unwrap_err();
    assert!(err.contains("创建 git worktree 失败"), "unexpected error: {err}");
    let rolled_back = std::process::Command::new("git")
        .current_dir(&clone)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/zeno/should-rollback"])
        .status()
        .unwrap();
    assert!(!rolled_back.success(), "orphan branch should have been deleted on worktree add failure");

    // 3) Failing because the target branch already existed must NOT delete the pre-existing branch.
    let dup_err = worktree_mgr::create_worktree(r, &clone, Some("HEAD"), Some("main"), "dup").unwrap_err();
    assert!(dup_err.contains("创建 git worktree 失败"), "unexpected error: {dup_err}");
    let main_still_there = std::process::Command::new("git")
        .current_dir(&clone)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/main"])
        .status()
        .unwrap();
    assert!(main_still_there.success(), "pre-existing branch must never be deleted on failure");

    // 4) `rollback_fresh_worktree` removes both the freshly created worktree directory and branch.
    worktree_mgr::rollback_fresh_worktree(r, &clone, &wt_dir, "zeno/partial-ok");
    assert!(!wt_dir.exists(), "rolled-back worktree dir should be removed");
    let gone = std::process::Command::new("git")
        .current_dir(&clone)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/zeno/partial-ok"])
        .status()
        .unwrap();
    assert!(!gone.success(), "rolled-back branch should be deleted");
}

#[test]
fn codex_and_opencode_fail_on_exit_zero_error_events_and_opencode_guards_dash_prompt() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();

    // Codex emits turn.failed with exit 0 -> must mark failed.
    let fake_codex = write_exec_script(r, "fake-codex-fail.sh", "\
#!/bin/sh
cat >/dev/null
echo '{\"type\":\"thread.started\",\"thread_id\":\"thr-fail-1\"}'
echo '{\"type\":\"turn.failed\",\"error\":{\"message\":\"quota exceeded\"}}'
exit 0
");
    // OpenCode emits error with exit 0 -> must mark failed.
    let fake_oc = write_exec_script(r, "fake-oc-fail.sh", "\
#!/bin/sh
echo '{\"type\":\"error\",\"sessionID\":\"ses-fail-1\",\"error\":{\"message\":\"provider auth failed\"}}'
exit 0
");
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "codex",
            "runners": {
                "codex": { "binary": fake_codex },
                "opencode": { "binary": fake_oc }
            }
        }
    })).unwrap();

    let codex_req = StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Codex turn.failed".into(),
        prompt: "Check".into(),
        workspace_kind: "session_dir".into(),
        ..Default::default()
    };
    let s1 = start_session(r, Some("codex"), &codex_req).unwrap();
    let o1 = crate::tools::turn_host::run_worker(r, &s1.session_id).unwrap();
    assert_eq!(o1["ok"], false, "{o1}");
    assert_eq!(o1["state"], "failed", "{o1}");
    assert!(o1["error"].as_str().unwrap_or("").contains("quota exceeded"), "{o1}");

    let oc_req = StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "OpenCode error".into(),
        prompt: "- bullet prompt".into(),
        workspace_kind: "session_dir".into(),
        ..Default::default()
    };
    let oc_args = opencode::build_turn_args(r, &ManagedSessionMeta {
        workspace_path: ws.to_string_lossy().into(),
        title: "OpenCode error".into(),
        ..Default::default()
    }, Path::new("/bin/opencode"), "- bullet prompt", None);
    let tail: Vec<&str> = oc_args.iter().rev().take(2).map(String::as_str).collect();
    assert_eq!(tail, vec!["- bullet prompt", "--"], "expected `--` before inline prompt: {oc_args:?}");

    let s2 = start_session(r, Some("opencode"), &oc_req).unwrap();
    let o2 = crate::tools::turn_host::run_worker(r, &s2.session_id).unwrap();
    assert_eq!(o2["ok"], false, "{o2}");
    assert_eq!(o2["state"], "failed", "{o2}");
    assert!(o2["error"].as_str().unwrap_or("").contains("provider auth failed"), "{o2}");
}

#[test]
fn claude_runner_exec_resume_and_all_providers_aggregation() {
    let tmp = util::test_root();
    let r = tmp.path();
    let ws = r.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let log_args = r.join("claude-args.log");
    let fake_claude = write_exec_script(r, "fake-claude.sh", &format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncat >/dev/null\necho '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu_1\",\"name\":\"Read\",\"input\":{{\"file_path\":\"README.md\"}}}}]}}}}'\necho '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu_1\",\"content\":\"ok\"}}]}}}}'\necho '{{\"type\":\"result\",\"is_error\":false,\"session_id\":\"claude-sid-77\",\"result\":\"Completed Claude turn\"}}'\n",
        log_args.display()
    ));
    let fake_codex = write_exec_script(r, "fake-codex-cat.sh", "#!/bin/sh\nexit 0\n");
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "claude",
            "runners": {
                "claude": { "binary": fake_claude },
                "codex": { "binary": fake_codex }
            }
        }
    })).unwrap();

    let (_, models_doc) = crate::engines::task_models::models_api(r, None).unwrap();
    let all_provs = models_doc["all_providers"].as_array().unwrap();
    assert!(all_provs.iter().any(|p| p["driver"] == "claude" && p["runner_id"] == "claude"), "{all_provs:?}");
    assert!(all_provs.iter().any(|p| p["driver"] == "codex" && p["runner_id"] == "codex"), "{all_provs:?}");

    let sidecar_inputs = r.join("state/session_workspaces/work/p_test/inputs");
    fs::create_dir_all(&sidecar_inputs).unwrap();
    let req = StartSessionRequest {
        workspace_path: ws.to_string_lossy().into(),
        title: "Claude ADE test".into(),
        prompt: "Inspect workspace".into(),
        workspace_kind: "session_dir".into(),
        domain: Some("work".into()),
        todo_id: Some("td_1".into()),
        model: Some("opus".into()),
        model_options: BTreeMap::from([("effort".into(), "high".into())]),
        inputs_dir: Some(sidecar_inputs.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let started = start_session(r, Some("claude"), &req).unwrap();
    assert_eq!(started.runner_id, "claude");
    let w1 = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(w1["ok"], true, "{w1}");
    let snap1 = poll_status(r, Some("claude"), &started.session_id, 6, 5.0).unwrap();
    assert_eq!(snap1.state, SessionState::Completed);
    assert_eq!(latest_assistant_text(&snap1).as_deref(), Some("Completed Claude turn"));

    send_followup(r, Some("claude"), &started.session_id, "Follow up question").unwrap();
    let w2 = crate::tools::turn_host::run_worker(r, &started.session_id).unwrap();
    assert_eq!(w2["ok"], true, "{w2}");
    let logged = fs::read_to_string(&log_args).unwrap();
    assert!(logged.contains("--mcp-config") && logged.contains("--model opus") && logged.contains("--effort high"), "{logged}");
    assert!(logged.contains("--resume claude-sid-77"), "{logged}");
    assert!(
        logged.contains("mcp__zeno__zeno_get_message_context")
            && logged.contains("mcp__zeno__zeno_save_todo_draft")
            && !logged.contains("mcp__zeno__get_todos"),
        "{logged}"
    );
    assert!(logged.contains(&format!("--add-dir {}", sidecar_inputs.display())), "{logged}");

    // Verify `session_env_and_strip_for` preserves explicit `ZENO_BIND_DOMAIN` / `ZENO_BIND_PERMISSION_MODE` across
    // `runtime::run_with_env` while stripping host `ZENO_BIND_RUN_TOKEN` and `ZENO_MCP_ACTOR` (regression for agy).
    let (mut bound_env, bound_strip) = session_env_and_strip_for(r, Some("work"), None, None);
    bound_env.insert("ZENO_BIND_RUN_TOKEN".into(), "leak_tok".into());
    bound_env.insert("ZENO_MCP_ACTOR".into(), "chat".into());
    let env_probe = crate::base::runtime::run_with_env(
        r,
        &crate::base::runtime::strings(&["/bin/sh", "-c", "printf '%s|%s|%s|%s' \"$ZENO_BIND_DOMAIN\" \"$ZENO_BIND_PERMISSION_MODE\" \"$ZENO_BIND_RUN_TOKEN\" \"$ZENO_MCP_ACTOR\""]),
        3.0,
        None,
        None,
        &bound_env,
        bound_strip,
    );
    assert_eq!(env_probe.stdout, "work|todo_ade||");
}

#[test]
fn managed_cli_stop_session_cancels_running_turn_preserves_partial_reply_and_allows_followup() {
    let tmp = util::test_root();
    let r = tmp.path();
    let bin_dir = r.join("fake-stop-bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let claude_bin = write_exec_script(&bin_dir, "claude", r#"#!/bin/sh
cat >/dev/null
case "$*" in
  *--resume*)
    echo '{"type":"system","subtype":"init","session_id":"claude-stop-sid"}'
    echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Resumed cleanly after stop"}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"session_id":"claude-stop-sid","result":"Resumed cleanly after stop"}'
    ;;
  *)
    echo '{"type":"system","subtype":"init","session_id":"claude-stop-sid"}'
    echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Partial investigation finding"}]}}'
    sleep 30
    ;;
esac
"#);
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "claude",
            "runners": { "claude": { "binary": claude_bin } }
        }
    })).unwrap();

    let ws = r.join("ws-stop");
    fs::create_dir_all(&ws).unwrap();
    let started = start_session(r, Some("claude"), &StartSessionRequest {
        workspace_path: ws.to_string_lossy().into_owned(),
        workspace_kind: crate::data::records::task::SESSION_DIR.into(),
        title: "Stop & steer test".into(),
        prompt: "Long task".into(),
        ..Default::default()
    }).unwrap();
    let sid = started.session_id.clone();

    let root_bg = r.to_path_buf();
    let sid_bg = sid.clone();
    let worker_handle = std::thread::spawn(move || crate::tools::turn_host::run_worker(&root_bg, &sid_bg));

    let wait_start = std::time::Instant::now();
    while wait_start.elapsed() < std::time::Duration::from_secs(15) {
        if managed_cli::read_meta(r, &sid).unwrap().and_then(|m| m.active_pid).is_some()
            && session_dir_has_events(r, &sid)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(session_dir_has_events(r, &sid), "worker did not emit partial output within 15s");

    let stop_res = stop_session(r, Some("claude"), &sid).unwrap();
    assert_eq!(stop_res["ok"], true, "{stop_res}");
    assert_eq!(stop_res["state"], "cancelled", "{stop_res}");
    let worker_out = worker_handle.join().unwrap().unwrap();
    assert_eq!(worker_out["state"], "cancelled", "{worker_out}");

    let snap1 = poll_status(r, Some("claude"), &sid, 10, 5.0).unwrap();
    assert_eq!(snap1.state, SessionState::Cancelled);
    assert!(snap1.error.is_none());
    assert_eq!(snap1.messages.len(), 2, "must preserve 1:1 user/assistant pairing: {:?}", snap1.messages);
    assert!(snap1.messages[1].text.contains("Partial investigation finding"));

    send_followup(r, Some("claude"), &sid, "Steered instruction").unwrap();
    let w2 = crate::tools::turn_host::run_worker(r, &sid).unwrap();
    assert_eq!(w2["ok"], true, "{w2}");
    let snap2 = poll_status(r, Some("claude"), &sid, 10, 5.0).unwrap();
    assert_eq!(snap2.state, SessionState::Completed);
    assert_eq!(snap2.messages.len(), 4);
    assert_eq!(snap2.messages[3].text, "Resumed cleanly after stop");
}

fn session_dir_has_events(root: &Path, session_id: &str) -> bool {
    let (stdout_log, _) = managed_cli::turn_log_paths(root, session_id, 1);
    fs::read_to_string(stdout_log).is_ok_and(|t| t.contains("Partial"))
}

#[test]
fn managed_cli_unresumed_followup_recovers_turn1_context_stamps_turns_and_codex_exports_bound_env() {
    let tmp = util::test_root();
    let r = tmp.path();
    let bin_dir = r.join("fake-unresumed-bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let turn2_stdin = r.join("turn2-stdin.txt");
    let flag_file = r.join("turn1-ran.flag");
    let claude_bin = write_exec_script(&bin_dir, "claude", &format!(
        "#!/bin/sh\nif [ ! -f \"{flag}\" ]; then\n  cat >/dev/null\n  touch \"{flag}\"\n  echo 'fatal simulated CLI crash before init' >&2\n  exit 1\nfi\ncat > \"{cap}\"\necho '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-recovered-sid\"}}'\necho '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"claude-recovered-sid\",\"result\":\"Recovered with full todo context\"}}'\n",
        flag = flag_file.display(),
        cap = turn2_stdin.display(),
    ));
    let codex_env_out = r.join("codex-bound-env.txt");
    let codex_bin = write_exec_script(&bin_dir, "codex", &format!(
        "#!/bin/sh\ncat >/dev/null\nprintf '%s|%s' \"$ZENO_BIND_DOMAIN\" \"$ZENO_BIND_PERMISSION_MODE\" > \"{env_out}\"\necho '{{\"type\":\"thread.started\",\"thread_id\":\"cx-1\"}}'\necho '{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"ok\"}}}}'\necho '{{\"type\":\"turn.completed\"}}'\n",
        env_out = codex_env_out.display(),
    ));
    util::write_json(&r.join("config/runtime.json"), &json!({
        "task_runner": {
            "active": "claude",
            "runners": {
                "claude": { "binary": claude_bin },
                "codex": { "binary": codex_bin }
            }
        }
    })).unwrap();

    let ws = r.join("ws-unresumed");
    fs::create_dir_all(&ws).unwrap();
    let inp1 = crate::data::records::task::InputRef {
        kind: crate::data::records::task::INPUT_SOURCE.into(),
        name: "first-shot.png".into(),
        size: 128,
        source_id: "upload:t1".into(),
        attachment_id: "a".repeat(64),
        source_kind: "upload".into(),
        ..Default::default()
    };
    let started = start_session(r, Some("claude"), &StartSessionRequest {
        workspace_path: ws.to_string_lossy().into_owned(),
        workspace_kind: crate::data::records::task::SESSION_DIR.into(),
        title: "Unresumed context recovery".into(),
        prompt: "UNIQUE_TODO_BG_MARKER: original WeChat context + zeno_save_todo_draft rules".into(),
        display_prompt: Some("先帮我分析异常".into()),
        domain: Some("work".into()),
        turn_inputs: vec![inp1.clone()],
        ..Default::default()
    }).unwrap();
    let sid = started.session_id.clone();

    // Turn 1 crashes before emitting `native_session_id` (and produces no assistant message).
    let w1 = crate::tools::turn_host::run_worker(r, &sid).unwrap();
    assert_eq!(w1["state"], "failed", "{w1}");
    assert!(managed_cli::read_meta(r, &sid).unwrap().unwrap().native_session_id.is_none());

    // Turn 2 adds a new attachment and a short follow-up instruction with hidden system input metadata.
    let inp2 = crate::data::records::task::InputRef {
        kind: crate::data::records::task::INPUT_SOURCE.into(),
        name: "second-log.txt".into(),
        size: 256,
        source_id: "upload:t1".into(),
        attachment_id: "b".repeat(64),
        source_kind: "upload".into(),
        ..Default::default()
    };
    send_followup_with_meta(
        r,
        Some("claude"),
        &sid,
        "改为只看最近三天\n\n## 本轮新增输入材料（只读附件与截图）\n- `inputs/second-log.txt`",
        FollowupMeta { display: Some("改为只看最近三天"), inputs: std::slice::from_ref(&inp2), ..Default::default() },
    ).unwrap();
    let w2 = crate::tools::turn_host::run_worker(r, &sid).unwrap();
    assert_eq!(w2["ok"], true, "{w2}");

    // Turn 2's prompt recovered Turn 1's full Todo context even without `--resume`.
    let captured_prompt = fs::read_to_string(&turn2_stdin).unwrap();
    assert!(captured_prompt.contains("UNIQUE_TODO_BG_MARKER"), "{captured_prompt}");
    assert!(captured_prompt.contains("改为只看最近三天"), "{captured_prompt}");

    // The turn_start event for Turn 2 used clean `turn-2.display` without leaking `## 本轮新增输入材料`.
    let evs = events::read_events(r, &sid, 0, 50);
    let t2_start = evs.iter().find(|e| e.turn == 2 && e.kind == "turn_start").unwrap();
    assert_eq!(t2_start.text.as_deref(), Some("改为只看最近三天"));

    // Messages carry explicit `turn` numbers and per-turn `inputs` so failed Turn 1 never shifts Turn 2's reply.
    let snap = poll_status(r, Some("claude"), &sid, 50, 5.0).unwrap();
    assert_eq!(snap.messages.len(), 3, "{:?}", snap.messages);
    assert_eq!((snap.messages[0].role.as_str(), snap.messages[0].turn, snap.messages[0].inputs.len()), ("user", Some(1), 1));
    assert_eq!(snap.messages[0].inputs[0].name, "first-shot.png");
    assert_eq!((snap.messages[1].role.as_str(), snap.messages[1].turn, snap.messages[1].inputs.len()), ("user", Some(2), 1));
    assert_eq!(snap.messages[1].inputs[0].name, "second-log.txt");
    assert_eq!((snap.messages[2].role.as_str(), snap.messages[2].turn), ("assistant", Some(2)));
    assert_eq!(snap.messages[2].text, "Recovered with full todo context");

    // Verify CodexRunner exports bound MCP domain & permission mode env vars to child processes.
    let ws_cx = r.join("ws-codex-env");
    fs::create_dir_all(&ws_cx).unwrap();
    let cx = start_session(r, Some("codex"), &StartSessionRequest {
        workspace_path: ws_cx.to_string_lossy().into_owned(),
        workspace_kind: crate::data::records::task::SESSION_DIR.into(),
        title: "Codex bound env".into(),
        prompt: "Check env".into(),
        domain: Some("work".into()),
        ..Default::default()
    }).unwrap();
    let cx_out = crate::tools::turn_host::run_worker(r, &cx.session_id).unwrap();
    assert_eq!(cx_out["ok"], true, "{cx_out}");
    assert_eq!(fs::read_to_string(&codex_env_out).unwrap(), "work|todo_ade");
}

#[test]
fn progress_step_lists_are_recorded_whole() {
    let tmp = tempfile::tempdir().unwrap();
    seed_runner(tmp.path(), "rs-plan", json!({"state": "running"}), vec![], vec![]);
    let rec = events::SessionEventRecorder::new(tmp.path(), "rs-plan", 1, "agy", &tmp.path().join("out.log"));
    let steps: Vec<_> = (0..30).map(|i| json!({"status": "pending", "title": format!("Step {i} of a long plan")})).collect();
    rec.emit_tool_start("s1", "update_steps", json!({"steps": steps, "other": steps}));

    let evs = events::read_events(tmp.path(), "rs-plan", 0, 10);
    let args = evs[0].arguments.as_ref().unwrap();
    let kept: Vec<serde_json::Value> = serde_json::from_str(args["steps"].as_str().unwrap()).unwrap();
    assert_eq!(kept, steps);
    assert!(args["other"].as_str().unwrap().chars().count() <= 600);
}
