#![cfg(unix)]

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use zeno::{
    records::runner, runners::{self, StartSessionRequest},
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
    assert_eq!(snap.state, runner::SessionState::Completed);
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

    use runner::SessionState::{Cancelled, Failed, Running};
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

const TOKEN: &str = "tok-made-for-this-test";
const TICKET: &str = "ticket/made+for this=test";

/// How the fake T3 Code server takes a stop request.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Stops,
    /// The run had just ended by itself.
    AlreadyOver,
    /// Quotes the credentials in its refusal.
    Refuses,
    /// Says yes, but the run goes on.
    GoesOn,
    DeniesTicket,
}

fn log_call(root: &Path, line: &str) {
    let mut f = fs::OpenOptions::new().append(true).create(true).open(root.join("calls.log")).unwrap();
    writeln!(f, "{line}").unwrap();
}

fn set_active_run(root: &Path, run: Option<&str>) {
    util::write_json(&root.join("show.json"), &json!({"thread": {"id": "thr-12345678", "status": "running", "activeRunId": run}, "messages": []})).unwrap();
}

fn send_frame(sock: &mut TcpStream, opcode: u8, payload: &[u8]) {
    let mut frame = vec![0x80 | opcode];
    if payload.len() < 126 {
        frame.push(payload.len() as u8);
    } else {
        frame.push(126);
        frame.extend((payload.len() as u16).to_be_bytes());
    }
    frame.extend(payload);
    sock.write_all(&frame).unwrap();
}

/// One masked client frame.
fn read_client_frame(sock: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut head = [0u8; 2];
    sock.read_exact(&mut head).unwrap();
    assert_eq!(head[1] & 0x80, 0x80, "a client masks its frames");
    let mut len = (head[1] & 0x7f) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        sock.read_exact(&mut ext).unwrap();
        len = u16::from_be_bytes(ext) as usize;
    }
    let mut mask = [0u8; 4];
    sock.read_exact(&mut mask).unwrap();
    let mut payload = vec![0u8; len];
    sock.read_exact(&mut payload).unwrap();
    payload.iter_mut().enumerate().for_each(|(i, b)| *b ^= mask[i % 4]);
    (head[0] & 0x0f, payload)
}

fn serve_one(sock: &mut TcpStream, root: &Path, answer: Answer) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8; 1];
        sock.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let header = |name: &str| head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case(name))).map(|(_, v)| v.to_string());
    let path = head.split(' ').nth(1).unwrap();
    if head.starts_with("POST ") {
        assert_eq!((path, header("authorization")), ("/api/auth/websocket-ticket", Some(format!("Bearer {TOKEN}"))));
        log_call(root, "POST ticket");
        let (status, body) = if answer == Answer::DeniesTicket { ("401 Unauthorized", json!({"error": TOKEN})) } else { ("200 OK", json!({"ticket": TICKET})) };
        let body = body.to_string();
        write!(sock, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        return;
    }
    let url = url::Url::parse(&format!("http://t3.test{path}")).unwrap();
    let query: Vec<_> = url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    assert_eq!((url.path(), query), ("/ws", vec![("orchestrationProtocol".into(), "2".into()), ("wsTicket".into(), TICKET.into())]));
    let accept = B64.encode(Sha1::digest(format!("{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11", header("sec-websocket-key").unwrap())));
    write!(sock, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").unwrap();
    let (opcode, request) = read_client_frame(sock);
    assert_eq!(opcode, 0x1);
    log_call(root, "WS request");
    fs::write(root.join("request.json"), request).unwrap();
    send_frame(sock, 0x9, b"hb");
    assert_eq!(read_client_frame(sock), (0xA, b"hb".to_vec()));
    send_frame(sock, 0x1, br#"{"_tag":"Exit","requestId":"0","exit":{"_tag":"Failure"}}"#);
    if matches!(answer, Answer::Stops | Answer::AlreadyOver) { set_active_run(root, None); }
    let exit = if matches!(answer, Answer::Stops | Answer::GoesOn) { json!({"_tag": "Success", "value": {}}) } else {
        json!({"_tag": "Failure", "cause": [{"_tag": "Fail", "error": {"message": format!("Run run-1 is not interruptible. {TOKEN} {TICKET}")}}]})
    };
    send_frame(sock, 0x1, json!({"_tag": "Exit", "requestId": "1", "exit": exit}).to_string().as_bytes());
    let _ = sock.read(&mut [0u8; 16]);
}

/// Runs `zeno-runner-t3 stop` against a fake `t3` and, at `origin` or on a free port, a fake T3 Code server. Returns
/// whether it succeeded, what it printed and the calls in their order.
fn run_stop(root: &Path, active: Option<&str>, answer: Answer, origin: Option<&str>) -> (bool, String, Vec<String>) {
    let fake = write_exec_script(root, "stop-t3.sh", &format!(r#"#!/bin/sh
cd "$(dirname "$0")"
echo "$*" >> calls.log
case "$1 $2 $3" in
  "thread show "*) cat show.json ;;
  "auth session issue") echo '{{"sessionId":"auth-session-1","token":"{TOKEN}","expiresAt":"2030-01-01T00:00:00Z"}}' ;;
  "auth session revoke") echo revoked ;;
  *) exit 9 ;;
esac
"#));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = origin.map_or_else(|| format!("http://{}", listener.local_addr().unwrap()), str::to_string);
    let dir = root.to_path_buf();
    std::thread::spawn(move || {
        for sock in listener.incoming() { serve_one(&mut sock.unwrap(), &dir, answer); }
    });
    util::write_json(&root.join("t3home/userdata/server-runtime.json"), &json!({"origin": origin})).unwrap();
    util::write_json(&root.join("config/runtime.json"), &json!({"task_runner": {"runners": {"t3": {"bin": fake, "base_dir": root.join("t3home")}}}})).unwrap();
    set_active_run(root, active);
    let _ = fs::remove_file(root.join("calls.log"));
    let out = Command::new(env!("CARGO_BIN_EXE_zeno-runner-t3"))
        .args(["--root", root.to_str().unwrap(), "stop", "thr-12345678"])
        // A credential for this machine never goes through a proxy.
        .envs(["HTTP_PROXY", "http_proxy", "ALL_PROXY"].map(|k| (k, "http://127.0.0.1:1")))
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let calls = fs::read_to_string(root.join("calls.log")).unwrap_or_default();
    for secret in [TOKEN, TICKET] {
        assert!(!said.contains(secret) && !calls.contains(secret), "{said}\n{calls}");
    }
    let base = format!(" --base-dir {}", root.join("t3home").display());
    (out.status.success(), said.trim().into(), calls.lines().map(|l| l.replace(&base, "")).collect())
}

const SHOW: &str = "thread show --messages 1 --json thr-12345678";
const ISSUE: &str = "auth session issue --scope orchestration:read --scope orchestration:operate --ttl 1m --label Zeno: stop --json";
const REVOKE: &str = "auth session revoke auth-session-1";

#[test]
fn stop_interrupts_the_active_run_with_a_credential_that_is_always_revoked() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    let ok = r#"{"ok":true}"#.to_string();

    let (success, said, calls) = run_stop(r, Some("run-1"), Answer::Stops, None);
    assert!(success && said == ok, "{said}");
    assert_eq!(calls, [SHOW, ISSUE, "POST ticket", "WS request", REVOKE, SHOW]);
    let mut request: Value = util::read_json(&r.join("request.json"));
    let command_id = request["payload"]["commandId"].take();
    assert!(command_id.as_str().unwrap().strip_prefix("zeno:").is_some_and(|id| id.len() == 32), "{command_id}");
    assert_eq!(request, json!({
        "_tag": "Request", "id": "1", "tag": "orchestration.dispatchCommand", "headers": [],
        "payload": {"type": "run.interrupt", "commandId": null, "threadId": "thr-12345678", "runId": "run-1"},
    }));

    let (success, said, calls) = run_stop(r, Some("run-1"), Answer::AlreadyOver, None);
    assert!(success && said == ok, "{said}");
    assert_eq!(calls, [SHOW, ISSUE, "POST ticket", "WS request", REVOKE, SHOW]);

    // Nothing runs: no credential at all.
    let (success, said, calls) = run_stop(r, None, Answer::Stops, None);
    assert!(success && said == ok, "{said}");
    assert_eq!(calls, [SHOW]);
}

#[test]
fn stop_fails_when_the_run_goes_on_and_still_revokes() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    let (success, said, calls) = run_stop(r, Some("run-1"), Answer::Refuses, None);
    assert!(!success && said.contains("not interruptible"), "{said}");
    assert_eq!(calls, [SHOW, ISSUE, "POST ticket", "WS request", REVOKE, SHOW]);

    let (success, said, calls) = run_stop(r, Some("run-1"), Answer::DeniesTicket, None);
    assert!(!success && said.contains("HTTP 401"), "{said}");
    assert_eq!(calls, [SHOW, ISSUE, "POST ticket", REVOKE, SHOW]);

    let (success, said, calls) = run_stop(r, Some("run-1"), Answer::GoesOn, None);
    assert!(!success && said.contains("仍在运行"), "{said}");
    assert!(calls[4] == REVOKE && calls.len() > 6 && calls[5..].iter().all(|c| c == SHOW), "{calls:?}");
}

#[test]
fn stop_never_sends_a_credential_to_another_machine() {
    let tmp = tempfile::tempdir().unwrap();
    for origin in ["http://192.0.2.7:3773", "http://127.0.0.1.example.com:3773", "http://127.0.0.1@example.com", "https://example.com", ""] {
        let (success, said, calls) = run_stop(tmp.path(), Some("run-1"), Answer::Stops, Some(origin));
        assert!(!success && !said.is_empty(), "{origin}: {said}");
        assert_eq!(calls, [SHOW], "{origin}");
    }
}
