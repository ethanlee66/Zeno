//! Shared test fixtures and stub helpers to avoid repeating domains/scripts boilerplate.
use crate::base::util;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

mod fake_program;
pub use fake_program::write_fake_program;

pub fn root_with_domains(domains: Value) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    util::write_json(&dir.path().join("config/domains.json"), &json!({"version": 1, "domains": domains})).unwrap();
    dir
}

pub fn root_work_personal() -> TempDir {
    root_with_domains(json!([
        {"id": "company", "label": "工作", "color": "#2563eb", "work": true, "inbox_dir": "inbox/company", "brief_tag": "工作"},
        {"id": "personal", "label": "个人", "color": "#d97706", "is_default": true, "inbox_dir": "inbox/personal", "brief_tag": "个人"}
    ]))
}

/// Writes `config/repos.json` with these `repos[]` entries (`{workspace, name, path, …}`).
pub fn write_repos(root: &Path, repos: Value) {
    util::write_json(&root.join(crate::data::projects::REPOS_FILE), &json!({"version": 1, "repos": repos})).unwrap();
}

/// Puts a WeChat collector plugin in place, switched on, whose program is this shell script (the subcommand is the last
/// argument, `$1` without options). Nothing of the installation is tested here.
pub fn install_collector(root: &Path, capabilities: &[&str], body: &str) {
    let app = root.join("state/plugins/wechat-app");
    write_exec_script(&app, "v1/run.sh", &format!("#!/bin/sh\n{body}\n"));
    util::write_json(&app.join("current.json"), &json!({"dir": "v1", "command": "run.sh", "id": "fake", "capabilities": capabilities})).unwrap();
    merge_json(&root.join("config/sources.json"), "wechat", json!({"enabled": true, "plugin": {"enabled": true}}));
}

/// A fake program in `dir`; it may call `wait_until` (`testkit/fake_program.sh`).
pub fn write_exec_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    write_fake_program(&path, body);
    path
}

/// Changes the first `from` in the text of the fake program `path` to `to`.
pub fn edit_exec_script(path: &Path, from: &str, to: &str) {
    let body = if cfg!(unix) { PathBuf::from(format!("{}.body", path.display())) } else { path.into() };
    let text = util::read_text(&body).unwrap();
    assert!(text.contains(from), "{text}");
    write_fake_program(path, &text.replacen(from, to, 1));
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
    echo '{{"protocol_version":1,"id":"external:mock","label":"Mock Runner","manages_worktree":true,"supports_followup":true,"supports_model_catalog":true,"supports_open_external":true,"supports_read_only":true}}'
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

/// Default `TcpListener::accept()` budget for synchronous test mock servers so a client early-exit
/// fails promptly instead of deadlocking the test process forever.
pub const DEFAULT_ACCEPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Accepts one connection from `listener` within `timeout`, returning `Ok(None)` if the deadline
/// elapses. Switches `listener` to non-blocking mode and restores blocking mode on the accepted
/// `TcpStream` (macOS/Windows sockets inherit non-blocking mode from their listener).
pub fn accept_with_timeout(
    listener: &std::net::TcpListener,
    timeout: std::time::Duration,
) -> std::io::Result<Option<(std::net::TcpStream, std::net::SocketAddr)>> {
    listener.set_nonblocking(true)?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, addr)) => {
                stream.set_nonblocking(false)?;
                return Ok(Some((stream, addr)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                let now = std::time::Instant::now();
                if now >= deadline {
                    return Ok(None);
                }
                std::thread::sleep(std::time::Duration::from_millis(5).min(deadline - now));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    #[test]
    fn accept_with_timeout_returns_none_promptly_without_client() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let start = Instant::now();
        let got = accept_with_timeout(&listener, Duration::from_millis(40)).unwrap();
        assert!(got.is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn accept_with_timeout_accepts_and_restores_blocking_mode() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            s.write_all(b"ping").unwrap();
        });
        let (mut conn, _) = accept_with_timeout(&listener, Duration::from_secs(2)).unwrap().expect("connection accepted");
        conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut buf = [0u8; 4];
        conn.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
        client.join().unwrap();
    }
}
