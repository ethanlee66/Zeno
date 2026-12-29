#![cfg(unix)]

use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use zeno::{
    runners::{self, StartSessionRequest},
    util,
};

fn write_exec_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, body).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[test]
fn external_runner_drives_zeno_runner_t3_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    let log_file = r.join("t3-invocations.log");
    let fake_t3 = write_exec_script(
        r,
        "fake-t3.sh",
        &format!(
            r#"#!/bin/sh
echo "ARGS:$*" >> '{}'
case "$1 $2" in
  "thread start")
    cat > '{}/start-prompt.txt'
    echo '{{"thread":{{"id":"thr-12345678","title":"Fix billing","branch":"zeno/fix","providerInstanceId":"codex","model":"gpt-5.3-codex","worktreePath":"/tmp/wt-1"}}}}'
    ;;
  "thread show")
    echo '{{"thread":{{"id":"thr-12345678","status":"completed","activeRunId":null,"updatedAt":"2026-12-12T10:00:00Z","providerInstanceId":"codex","model":"gpt-5.3-codex"}},"messages":[{{"role":"user","text":"fix it"}},{{"role":"assistant","text":"Done and verified."}}]}}'
    ;;
  "thread send")
    cat > '{}/send-msg.txt'
    echo '{{"ok":true,"messageId":"m-9"}}'
    ;;
  "app "*)
    echo '{{"ok":true}}'
    ;;
  *)
    echo "unexpected args: $*" >&2
    exit 9
    ;;
esac
"#,
            log_file.display(),
            r.display(),
            r.display()
        ),
    );

    let t3_home = r.join("t3home");
    fs::create_dir_all(t3_home.join("userdata")).unwrap();
    util::write_json(
        &t3_home.join("userdata/settings.json"),
        &json!({
            "defaultModelSelection": { "instanceId": "codex", "model": "gpt-5.3-codex", "options": [{"id": "reasoningEffort", "value": "medium"}] },
            "providerInstances": {
                "codex": { "enabled": true, "driver": "codex", "displayName": "Codex", "config": {} }
            }
        }),
    )
    .unwrap();

    util::write_json(
        &t3_home.join("caches/codex.json"),
        &json!({"driver": "codex", "models": [{"slug": "gpt-6", "name": "GPT-6", "capabilities": {"optionDescriptors": [
            {"id": "reasoningEffort", "type": "select", "options": [{"id": "low", "isDefault": true}, {"id": "ultra"}]}
        ]}}]}),
    )
    .unwrap();

    let plugin_bin = env!("CARGO_BIN_EXE_zeno-runner-t3");
    util::write_json(
        &r.join("config/runtime.json"),
        &json!({
            "task_runner": {
                "active": "external:t3",
                "runners": {
                    "t3": {
                        "bin": fake_t3.to_string_lossy(),
                        "base_dir": t3_home.to_string_lossy()
                    }
                },
                "external": {
                    "t3": {
                        "label": "T3 Code",
                        "command": plugin_bin
                    }
                }
            }
        }),
    )
    .unwrap();

    let runner = runners::registry::resolve(r, None).unwrap();
    assert_eq!(runner.id(), "external:t3");

    let caps = runner.capabilities(r);
    assert!(caps.manages_worktree);
    assert!(caps.supports_followup);
    assert!(caps.supports_model_catalog);
    assert!(caps.supports_open_external);
    assert!(!caps.supports_read_only);
    assert_eq!(caps.worktree_root, Some(t3_home.join("worktrees")));

    let catalog = runner.list_models(r);
    assert!(catalog.available);
    assert_eq!(catalog.default.as_ref().map(|d| d.model.as_str()), Some("gpt-5.3-codex"));
    let codex = catalog.providers.iter().find(|p| p.id == "codex").unwrap();
    assert_eq!(codex.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gpt-5.3-codex", "gpt-6"]);
    assert_eq!(codex.models[1].option.as_ref().map(|o| o.values.clone()), Some(vec!["low".to_string(), "ultra".into()]));

    let started = runner
        .start_session(
            r,
            &StartSessionRequest {
                workspace_path: "/tmp/repo".into(),
                project_title: Some("repo".into()),
                title: "Fix billing".into(),
                prompt: "Please fix billing. token=sk-abcdefghijklmnopqrstuvwxyz0123".into(),
                use_worktree: true,
                base_ref: Some("origin/main".into()),
                branch: Some("zeno/fix".into()),
                provider: Some("codex".into()),
                model: Some("gpt-5.3-codex".into()),
                model_options: BTreeMap::from([("reasoningEffort".into(), "high".into())]),
                open_app: false,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(started.session_id, "thr-12345678");
    assert_eq!(started.worktree_path.as_deref(), Some("/tmp/wt-1"));
    let prompt_sent = fs::read_to_string(r.join("start-prompt.txt")).unwrap();
    assert!(prompt_sent.contains("Please fix billing. token=sk-abcdefghijklmnopqrstuvwxyz0123"));

    let snap = runner.poll_status(r, "thr-12345678", 4, 10.0).unwrap();
    assert_eq!(snap.state, runners::SessionState::Completed);
    assert_eq!(
        runners::latest_assistant_text(&snap).as_deref(),
        Some("Done and verified.")
    );

    let sent = runner.send_followup(r, "thr-12345678", "Please add a regression test").unwrap();
    assert_eq!(sent["messageId"], "m-9");
    assert_eq!(
        fs::read_to_string(r.join("send-msg.txt")).unwrap(),
        "Please add a regression test"
    );

    let opened = runner.open_external(r, "thr-12345678", Path::new("/tmp/repo")).unwrap();
    assert_eq!(opened["ok"], true);
}

/// A fake `t3` in `root`: `thread start` knows a folder once `project add` ran, except `shared/…`; `thread show`
/// prints `show.json`. Every call is a line in `calls.log`.
fn scripted_t3(root: &Path) -> Box<dyn runners::TaskRunner> {
    let fake = write_exec_script(
        root,
        "scripted-t3.sh",
        r#"#!/bin/sh
cd "$(dirname "$0")"
echo "$1 $2" >> calls.log
case "$1 $2" in
  "thread start")
    cat >/dev/null
    case "$*" in *shared/repo*)
      echo "'/tmp/shared/repo' is in a git worktree shared by several projects: a, b. Pass a project id instead." >&2; exit 1 ;;
    esac
    [ -f registered ] || { echo "No T3 Code project matches '/tmp/repo'. Pass a project id or a path inside a project." >&2; exit 1; }
    echo '{"threadId":"thr-12345678"}' ;;
  "project add") touch registered ;;
  "thread show") cat show.json ;;
  *) exit 9 ;;
esac
"#,
    );
    util::write_json(
        &root.join("config/runtime.json"),
        &json!({"locale": "en", "task_runner": {
            "active": "external:t3",
            "runners": {"t3": {"bin": fake, "base_dir": root.join("t3home")}},
            "external": {"t3": {"command": env!("CARGO_BIN_EXE_zeno-runner-t3")}}
        }}),
    )
    .unwrap();
    runners::registry::resolve(root, None).unwrap()
}

#[test]
fn start_registers_an_unknown_folder_once() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    let runner = scripted_t3(r);
    let calls = || fs::read_to_string(r.join("calls.log")).unwrap_or_default().lines().map(str::to_string).collect::<Vec<_>>();
    let start = |path: &str| {
        let _ = fs::remove_file(r.join("calls.log"));
        runner
            .start_session(r, &StartSessionRequest { workspace_path: path.into(), title: "t".into(), prompt: "p".into(), ..Default::default() })
            .map(|s| s.session_id)
    };

    let shared = start("/tmp/shared/repo").unwrap_err();
    assert!(shared.contains("shared by several projects"), "{shared}");
    assert_eq!(calls(), ["thread start"]);

    assert_eq!(start("/tmp/repo").unwrap(), "thr-12345678");
    assert_eq!(calls(), ["thread start", "project add", "thread start"]);
}

#[test]
fn status_maps_states_errors_waiting_and_long_histories() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    let runner = scripted_t3(r);
    let show = |thread: serde_json::Value, messages: serde_json::Value, error: Option<&str>| {
        util::write_json(&r.join("show.json"), &json!({"thread": thread, "messages": messages, "error": error})).unwrap();
        runner.poll_status(r, "thr-12345678", 200, 10.0).unwrap()
    };

    use runners::SessionState::{Cancelled, Failed, Running};
    for (status, want) in [("preparing", Running), ("interrupted", Cancelled), ("rolled_back", Cancelled)] {
        assert_eq!(show(json!({"status": status}), json!([]), None).state, want, "{status}");
    }

    let failed = show(json!({"status": "failed"}), json!([]), Some("Provider quota exceeded"));
    assert_eq!((failed.state, failed.error.as_deref()), (Failed, Some("Provider quota exceeded")));

    let many: Vec<_> = (0..120).map(|i| json!({"role": "assistant", "text": format!("m{i}")})).collect();
    assert_eq!(show(json!({"status": "completed"}), json!(many), None).messages.len(), 120);

    let link = "https://app.example.com/threads/11111111-2222-3333-4444-555555555555";
    let messages = json!([{"role": "user", "text": "q"}, {"role": "assistant", "text": "a"}]);
    for (pending, waiting) in [(1, true), (0, false)] {
        let snap = show(json!({"status": "running", "pendingRequestCount": pending, "link": link}), messages.clone(), None);
        assert_eq!((snap.state, snap.waiting_for_owner, snap.link.as_deref()), (Running, waiting, Some(link)));
        assert_eq!(snap.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["q", "a"]);
    }
}
