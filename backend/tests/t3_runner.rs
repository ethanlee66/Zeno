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
