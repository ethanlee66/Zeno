//! Shared test fixtures and stub helpers to avoid repeating domains/scripts boilerplate.
use crate::{platform, util};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}};
use tempfile::TempDir;

pub fn root_with_domains(domains: Value) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    util::write_json(&dir.path().join("config/domains.json"), &json!({"version": 1, "domains": domains})).unwrap();
    dir
}

pub fn root_work_personal() -> TempDir {
    root_with_domains(json!([
        {"id": "company", "label": "工作", "color": "#2563eb", "work": true, "isolation": "strict", "inbox_dir": "inbox/company", "brief_tag": "工作"},
        {"id": "personal", "label": "个人", "color": "#d97706", "is_default": true, "inbox_dir": "inbox/personal", "brief_tag": "个人"}
    ]))
}

/// Writes `config/repos.json` with these `repos[]` entries (`{workspace, name, path, …}`).
pub fn write_repos(root: &Path, repos: Value) {
    util::write_json(&root.join(crate::projects::REPOS_FILE), &json!({"version": 1, "repos": repos})).unwrap();
}

/// Puts a WeChat collector plugin in place, switched on, whose program is this shell script (the subcommand is the last
/// argument, `$1` without options). Nothing of the installation is tested here.
pub fn install_collector(root: &Path, capabilities: &[&str], body: &str) {
    let app = root.join("state/plugins/wechat-app");
    write_exec_script(&app, "v1/run.sh", &format!("#!/bin/sh\n{body}\n"));
    util::write_json(&app.join("current.json"), &json!({"dir": "v1", "command": "run.sh", "id": "fake", "capabilities": capabilities})).unwrap();
    merge_json(&root.join("config/sources.json"), "wechat", json!({"enabled": true, "plugin": {"enabled": true}}));
}

pub fn write_exec_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(&path, body).unwrap();
    platform::set_executable(&path);
    path
}

fn merge_json(path: &Path, key: &str, v: Value) {
    let mut doc = util::read_json(path);
    if !doc.is_object() { doc = json!({}); }
    doc[key] = v;
    util::write_json(path, &doc).unwrap();
}

/// Registers a custom `zeno-runner-v1` external runner script in `config/runtime.json` as the active runner.
pub fn set_external_runner(root: &Path, name: &str, script_name: &str, body: &str) -> PathBuf {
    let bin = write_exec_script(root, script_name, body);
    let mut doc = util::read_json(&root.join("config/runtime.json"));
    if !doc.is_object() { doc = json!({}); }
    let mut tr = if doc["task_runner"].is_object() { doc["task_runner"].clone() } else { json!({}) };
    tr["active"] = json!(format!("external:{name}"));
    if !tr["external"].is_object() { tr["external"] = json!({}); }
    tr["external"][name] = json!({"command": bin.to_string_lossy(), "label": format!("Mock ({name})")});
    doc["task_runner"] = tr;
    util::write_json(&root.join("config/runtime.json"), &doc).unwrap();
    bin
}

/// Registers a missing external runner so `runners::is_available(root)` returns `false`.
pub fn set_missing_runner(root: &Path) {
    let missing = root.join("missing/runner");
    merge_json(&root.join("config/runtime.json"), "task_runner", json!({
        "active": "external:missing",
        "external": { "missing": { "command": missing.to_string_lossy() } }
    }));
}

/// Points every built-in CLI runner at a missing binary, so a test never finds (or probes) the CLIs installed here.
pub fn hide_builtin_clis(root: &Path) {
    let missing = json!({"binary": root.join("missing/cli").to_string_lossy()});
    let mut tr = util::read_json(&root.join("config/runtime.json"))["task_runner"].clone();
    if !tr.is_object() { tr = json!({}); }
    if !tr["runners"].is_object() { tr["runners"] = json!({}); }
    for id in ["claude", "codex", "agy", "opencode"] { tr["runners"][id] = missing.clone(); }
    merge_json(&root.join("config/runtime.json"), "task_runner", tr);
}

/// Installs a full-featured `zeno-runner-v1` mock runner (`external:mock`) that logs `start` requests
/// to `<root>/runner-start.jsonl` and exposes providers `claudeAgent` (`claude-opus-5-5`,
/// `claude-sonnet-5-5`) and `antigravity` (`gemini-4-neon`).
pub fn fake_runner_models(root: &Path) -> PathBuf {
    let log = root.join("runner-start.jsonl");
    let body = format!(r#"#!/bin/sh
cmd="$1"; shift
case "$cmd" in
  manifest)
    echo '{{"protocol_version":1,"id":"external:mock","label":"Mock Runner","manages_worktree":true,"supports_followup":true,"supports_model_catalog":true,"supports_open_external":true}}'
    ;;
  models)
    echo '{{"default":{{"provider":"antigravity","model":"gemini-4-neon","options":{{}}}},"providers":[{{"id":"antigravity","driver":"antigravity","label":"Antigravity","models":[{{"id":"gemini-4-neon","label":"Gemini 4 Neon"}}]}},{{"id":"claudeAgent","driver":"claudeAgent","label":"Claude","models":[{{"id":"claude-opus-5-5","label":"Claude Opus 5.5"}},{{"id":"claude-sonnet-5-5","label":"Claude Sonnet 5.5"}}]}}]}}'
    ;;
  start)
    cat >> '{}'
    printf '\n' >> '{}'
    echo '{{"session_id":"sess-mock-1","title":"mock task"}}'
    ;;
  status)
    echo '{{"state":"completed","updated_at":"2026-12-12T10:00:00Z","messages":[{{"role":"assistant","text":"done"}}]}}'
    ;;
  send)
    cat >/dev/null
    echo '{{"ok":true,"message_id":"m1"}}'
    ;;
  open)
    cat >/dev/null
    echo '{{"ok":true}}'
    ;;
  *)
    exit 2
    ;;
esac
"#, log.display(), log.display());
    set_external_runner(root, "mock", "bin/mock-runner.sh", &body)
}

/// Sets `config/events.json` → `coding_loop.models` (other keys kept).
pub fn set_task_models(root: &Path, models: Value) {
    let path = root.join("config/events.json");
    let mut cl = util::read_json(&path)["coding_loop"].clone();
    if !cl.is_object() { cl = json!({}); }
    cl["models"] = models;
    merge_json(&path, "coding_loop", cl);
}

/// Sets `config/events.json` → `coding_loop.models_by_runner.<runner_id>` (other keys and runners kept).
pub fn set_runner_models(root: &Path, runner_id: &str, entry: Value) {
    let path = root.join("config/events.json");
    let mut cl = util::read_json(&path)["coding_loop"].clone();
    if !cl.is_object() { cl = json!({}); }
    if !cl["models_by_runner"].is_object() { cl["models_by_runner"] = json!({}); }
    cl["models_by_runner"][runner_id] = entry;
    merge_json(&path, "coding_loop", cl);
}
