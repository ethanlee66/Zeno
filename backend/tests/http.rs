use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
use zeno::base::util;

#[path = "../src/base/testkit/fake_program.rs"]
mod fake_program;
use fake_program::write_fake_program;

struct Server { child: Child, base: String, port: u16 }
impl Server {
    fn start(root: &Path) -> Self { Self::start_with_env(root, &[]) }
    fn start_with_env(root: &Path, env: &[(&str, &str)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_zeno-server"))
            .args(["--root", root.to_str().unwrap(), "--port", "0", "--web-dist", root.join("web/dist").to_str().unwrap()])
            .env_clear().env("HOME", root).env("PATH", "").envs(env.iter().copied())
            .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || { let mut l = String::new(); let _ = BufReader::new(stdout).read_line(&mut l); let _ = tx.send(l); });
        let base = rx.recv_timeout(Duration::from_secs(10)).unwrap().trim().split("listening on ").nth(1).expect("server startup").to_string();
        let port = base.rsplit(':').next().unwrap().parse().unwrap();
        Self { child, base, port }
    }
    fn client(&self, secs: u64) -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_secs(secs)).build().unwrap()
    }
    fn get(&self, p: &str) -> reqwest::blocking::Response { self.client(15).get(format!("{}{p}", self.base)).send().unwrap() }
    fn get_json(&self, p: &str) -> Value { self.get(p).json().unwrap() }
    fn post(&self, p: &str, body: &Value) -> reqwest::blocking::Response { self.client(15).post(format!("{}{p}", self.base)).json(body).send().unwrap() }
    fn post_json(&self, p: &str, body: &Value) -> Value { self.post(p, body).json().unwrap() }
    fn ask(&self, body: &Value) -> reqwest::blocking::Response { self.client(60).post(format!("{}/api/chat/ask", self.base)).json(body).send().unwrap() }
    fn mcp_call(&self, id: u64, name: &str, arguments: Value) -> Value {
        let rpc = self.post_json("/mcp", &json!({"id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}}));
        serde_json::from_str(rpc["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn raw(&self, req: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM); }
        #[cfg(not(unix))]
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn root() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [{"id": "work", "label": "Work"}, {"id": "personal", "label": "Personal", "is_default": true}]})).unwrap();
    // The server lists models at start: never through a real CLI.
    let missing = json!({"binary": root.path().join("missing/cli")});
    util::write_json(&root.path().join("config/runtime.json"), &json!({"task_runner": {"runners": {"codex": missing, "agy": missing}}})).unwrap();
    util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": [], "wechat": {"enabled": false}})).unwrap();
    util::atomic_write(&root.path().join("web/dist/index.html"), b"<!doctype html><title>Native console</title>").unwrap();
    util::atomic_write(&root.path().join("web/dist/tray.html"), b"<!doctype html><title>Panel</title>").unwrap();
    util::atomic_write(&root.path().join("web/dist/assets/app.js"), b"console.log('native')").unwrap();
    root
}
fn seed_custom_brain(root: &Path) {
    util::write_json(&root.join("config/brain.json"), &json!({
        "mode": "local_cli", "provider": "custom", "timeout_seconds": 30, "coalesce_window_seconds": 0,
        "custom": {"binary": "/bin/sh", "args": ["-c", "/bin/cat >/dev/null; printf '{\"type\":\"result\",\"result\":\"OK from custom brain\"}\\n'"], "prompt_via": "stdin"}
    })).unwrap();
}
fn seed_claude_stub(root: &Path, script: &str, timeout: u64) {
    let stub = root.join("stub-claude.sh");
    write_fake_program(&stub, script);
    util::write_json(&root.join("config/brain.json"), &json!({"mode": "local_cli", "provider": "claude", "binary": stub.to_string_lossy(), "timeout_seconds": timeout})).unwrap();
}
fn seed_sleepy_claude(root: &Path) -> PathBuf {
    let flag = root.join("stub-sleep");
    seed_claude_stub(root, &format!("#!/bin/sh\n/usr/bin/head -n 1 >/dev/null\nif [ -f '{}' ]; then /bin/sleep $(/bin/cat '{}'); fi\nprintf '{{\"is_error\":false,\"result\":\"OK from stub\"}}\\n'\n", flag.display(), flag.display()), 60);
    flag
}
fn read_sse(reader: &mut BufReader<reqwest::blocking::Response>, until: &str) -> Vec<(String, Value)> {
    let (mut out, mut event, mut line) = (vec![], String::new(), String::new());
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let l = line.trim_end().to_string();
        line.clear();
        if let Some(e) = l.strip_prefix("event: ") { event = e.to_string(); }
        else if let Some(data) = l.strip_prefix("data: ") {
            out.push((event.clone(), serde_json::from_str(data).unwrap()));
            if event == until || event == "error" { break; }
        }
    }
    out
}
fn assert_sse(reader: &mut BufReader<reqwest::blocking::Response>, until: &str) -> Vec<(String, Value)> {
    let evs = read_sse(reader, until);
    assert!(evs.iter().any(|(e, _)| e == until), "missing {until}: {evs:?}");
    evs
}

#[test]
fn pure_native_http_mcp_business_and_static_routes() {
    let root = root();
    let s = Server::start(root.path());
    assert_eq!(s.get_json("/api/health")["ok"], true);
    // Startup writes the managed agent manuals into the data root.
    for name in ["CLAUDE.md", "AGENTS.md", "GEMINI.md"] {
        assert!(std::fs::read_to_string(root.path().join(name)).unwrap().starts_with("<!-- zeno:managed"), "{name}");
    }
    assert!(s.get("/route/inside/spa").text().unwrap().contains("Native console"));
    assert_eq!(s.get("/assets/missing.js").status(), 404);
    assert_eq!(s.get("/missing.html").status(), 404);
    for (page, title) in [("/", "Native console"), ("/index.html", "Native console"), ("/route/inside/spa", "Native console"), ("/tray.html", "Panel")] {
        let r = s.get(page);
        assert_eq!(r.headers()["cache-control"], "no-cache", "{page}");
        assert!(r.text().unwrap().contains(title), "{page}");
    }
    assert_eq!(s.get("/assets/app.js").headers()["cache-control"], "public, max-age=31536000, immutable");
    assert_eq!(s.get_json("/api/domains")["domains"].as_array().unwrap().len(), 2);
    assert_eq!(s.post_json("/api/todos/add", &json!({"domain": "work", "text": "Native todo", "priority": "P1"}))["ok"], true);
    let ov = s.get_json("/api/overview");
    assert!(s.get_json("/api/overview/status")["daemons"].is_array());
    // Usage ledger endpoint: empty ledger, window clamped to 1..=90 days.
    let usage = s.get_json("/api/usage?days=500");
    assert_eq!((&usage["days"], &usage["totals"]["calls"], &s.get_json("/api/usage")["days"]), (&json!(90), &json!(0), &json!(7)));
    assert_eq!((ov["todos"]["work"].as_array().unwrap().len(), ov["todos"]["personal"].as_array().unwrap().len()), (1, 0));
    // Legacy line-based toggles are gone: an id is required.
    assert_eq!(s.post("/api/todos/toggle", &json!({"domain": "work", "line": 1})).status(), 400);
    let todo = &ov["todos"]["work"][0];
    assert_eq!(s.post("/api/todos/update", &json!({"domain": "work", "id": todo["id"], "version": "outdated", "done": true})).status(), 409);
    assert_eq!(s.post("/api/todos/update", &json!({"domain": "work", "id": todo["id"], "version": todo["version"], "done": true})).status(), 200);
    assert_eq!(s.get("/api/message/context?domain=unknown&id=x").status(), 400);
    assert_eq!(s.get("/api/message/context?domain=work&id=missing").status(), 404);
    assert_eq!(s.mcp_call(1, "zeno_get_todos", json!({"domain": "personal"}))["items"].as_array().unwrap().len(), 0);
    assert_eq!(s.post("/mcp", &json!({"method": "notifications/initialized"})).status(), 202);
    assert_eq!(s.get("/mcp").status(), 405);
    assert_eq!(s.post("/api/capture", &json!({"bucket": "work", "text": "captured locally"})).status(), 404);
    assert_eq!(s.post_json("/api/sync", &json!({"only": "wechat"}))["ok"], true);
}

#[test]
fn localhost_guards_and_static_paths_cannot_be_bypassed() {
    let root = root();
    let secret = root.path().join("secret.txt");
    util::atomic_write(&secret, b"private").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, root.path().join("web/dist/leak")).unwrap();
    }
    let s = Server::start(root.path());
    #[cfg(unix)]
    assert_eq!(s.get("/leak").status().as_u16(), 403);
    assert_eq!(s.get("/%2e%2e%2fsecret.txt").status().as_u16(), 403);
    assert_eq!(s.client(15).get(format!("{}/api/health", s.base)).header("Origin", "https://evil.example").send().unwrap().status(), 403);
    assert_eq!(s.client(15).post(format!("{}/api/todos/add", s.base)).header("Content-Type", "text/plain").body("{}").send().unwrap().status(), 415);
    assert!(s.raw(&format!("GET /api/health HTTP/1.1\r\nHost: localhost:{0}\r\nHost: localhost:{0}\r\nConnection: close\r\n\r\n", s.port)).starts_with("HTTP/1.1 400"));
    let reply = s.raw(&format!("POST /mcp HTTP/1.1\r\nHost: localhost:{}\r\nContent-Type: application/json\r\nContent-Length: 1\r\nConnection: close\r\n\r\n{{", s.port));
    assert!(reply.starts_with("HTTP/1.1 400") && reply.contains("Parse error"));
}

#[test]
fn stdio_mcp_needs_no_interpreter() {
    let root = root();
    let mut child = Command::new(env!("CARGO_BIN_EXE_zeno-mcp"))
        .arg("--root").arg(root.path()).env_clear().env("HOME", root.path()).env("PATH", "")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"{\n{\"id\":2,\"method\":\"ping\"}\n{\"method\":\"notifications/initialized\"}\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let replies: Vec<Value> = String::from_utf8(out.stdout).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect();
    assert_eq!((replies.len(), &replies[0]["error"]["code"], &replies[1]["id"]), (2, &json!(-32700), &json!(2)));
}

#[test]
fn phase1_artifacts_and_schedules() {
    let root = root();
    let s = Server::start(root.path());
    let added = s.post_json("/api/todos/add", &json!({"domain": "work", "text": "Prepare release checklist", "priority": "P1"}));
    assert_eq!(added["ok"], true);
    let todo_id = added["todo"]["id"].as_str().unwrap().to_string();
    let attached = s.mcp_call(10, "zeno_attach_artifact", json!({"domain": "work", "todo_id": todo_id, "kind": "checklist", "title": "MCP attached checklist", "markdown": "- Step 1\n- Step 2"}));
    assert_eq!((&attached["ok"], attached["artifact"]["runs"].as_array().unwrap().len()), (&json!(true), 1));
    let draft_rm = s.post_json("/mcp", &json!({"id": 11, "method": "tools/call", "params": {"name": "zeno_create_outbox_draft", "arguments": {"domain": "work", "channel": "feishu", "target": {"chat_id": "oc_1"}, "content": "x"}}}));
    assert_eq!(draft_rm["error"]["code"], -32601);
    assert_eq!((s.get("/api/outbox").status().as_u16(), s.post("/api/outbox/send", &json!({"confirm": true})).status().as_u16()), (200, 404));
    let sched_get = s.get("/api/schedules");
    assert_eq!(sched_get.status(), 200);
    let mut sched_cfg = sched_get.json::<Value>().unwrap()["schedules"].clone();
    sched_cfg["reminders"]["interval_minutes"] = json!(3);
    sched_cfg["reminders"]["min_level"] = json!("high");
    sched_cfg["reminders"]["quiet_hours"] = json!({"enabled": true, "start": "22:30", "end": "08:00"});
    assert_eq!(s.post("/api/schedules", &json!({"schedules": sched_cfg})).status(), 200);
    assert_eq!(
        s.get_json("/api/schedules")["schedules"],
        json!({"reminders": {"enabled": true, "interval_minutes": 3, "min_level": "high", "quiet_hours": {"enabled": true, "start": "22:30", "end": "08:00"}}})
    );
    // Runtime network/timezone, info & export endpoints.
    assert_eq!(s.get_json("/api/settings/runtime")["ok"], true);
    let rt_saved = s.post("/api/settings/runtime", &json!({"config": {"http_proxy": "", "home_timezone": "Asia/Shanghai", "display_timezone": "Asia/Tokyo", "extra_path": ["/opt/homebrew/bin"]}}));
    assert_eq!(rt_saved.status(), 200);
    assert_eq!(rt_saved.json::<Value>().unwrap()["config"]["display_timezone"], "Asia/Tokyo");
    assert_eq!(s.get_json("/api/settings/info")["ok"], true);
    assert_eq!(s.get_json("/api/settings/export")["ok"], true);
    // Routes nothing called any more are gone.
    for path in ["/api/calendar/events", "/api/wechat/vault/status", "/api/wechat/vault/recent", "/api/wechat/vault/search"] { assert_eq!(s.get(path).status(), 404, "{path}"); }
    for path in ["/api/todos/preexec", "/api/todos/from-message"] { assert_eq!(s.post(path, &json!({})).status(), 404, "{path}"); }
    // The brief feature is gone: its endpoints, MCP tool and overview key.
    assert_eq!((s.get("/api/brief").status().as_u16(), s.post("/api/brief/decision", &json!({})).status().as_u16()), (404, 404));
    let gone = s.post_json("/mcp", &json!({"id": 12, "method": "tools/call", "params": {"name": "zeno_write_brief", "arguments": {"markdown": "x"}}}));
    assert_eq!(gone["error"]["code"], -32601);
    assert!(s.get_json("/api/overview").get("brief").is_none());
    assert_eq!(s.post("/api/rhythm/run", &json!({"kind": "morning-brief"})).status(), 400);
}

#[test]
fn phase1_chat_ask_sync_sse_and_workspace() {
    let root = root();
    seed_claude_stub(root.path(), "#!/bin/sh\n/usr/bin/head -n 1 >/dev/null\nprintf '{\"is_error\":false,\"result\":\"OK from stub\"}\\n'\n", 30);
    let s = Server::start(root.path());
    let engines = s.get_json("/api/chat/engines");
    assert_eq!(engines["default"]["provider"], "claude");
    assert!(engines.get("options").is_none());
    assert_eq!(engines["catalog"], s.get_json("/api/runners/models"));
    assert_eq!(s.post("/api/chat/ask", &json!({"domain": "work", "message": "hi", "provider": "codex", "stream": false})).status(), 400);
    let first = s.post("/api/chat/ask", &json!({"domain": "work", "message": "hello", "stream": false}));
    assert_eq!(first.status(), 200);
    let fj = first.json::<Value>().unwrap();
    let sid = fj["session_id"].as_str().unwrap().to_string();
    assert!(fj["ok"] == true && !sid.is_empty());
    // The topic belongs to a workspace, whatever later requests say.
    assert_eq!(s.post("/api/chat/ask", &json!({"domain": "personal", "message": "more", "session_id": sid, "stream": false})).status(), 200);
    assert_eq!(s.get_json(&format!("/api/chat/session?id={sid}"))["session"]["domain"], "work");
    let sse = s.post("/api/chat/ask", &json!({"domain": "work", "message": "stream hi", "stream": true}));
    assert_eq!(sse.status(), 200);
    assert!(sse.headers()["content-type"].to_str().unwrap().contains("text/event-stream"));
    let body = sse.text().unwrap();
    assert!(body.contains("event: meta") && body.contains("event: done"), "missing events: {body}");
    assert_eq!((s.post("/api/chat/cancel", &json!({"session_id": sid})).status().as_u16(), s.post("/api/chat/cancel", &json!({"session_id": "../etc"})).status().as_u16()), (404, 400));
}

/// End-to-end approval round trip without an LLM via real `zeno-mcp` permission_prompt tool.
fn chat_permission_round_trip(decision: &str) -> String {
    let root = root();
    seed_claude_stub(root.path(), &format!(
        r#"#!/bin/sh
/usr/bin/head -n 1 >/dev/null
cfg=$(printf '%s\n' "$@" | /usr/bin/sed -n '/^--mcp-config$/{{n;p;}}')
nonce=$(/usr/bin/sed -n 's/.*"ZENO_CHAT_RUN_NONCE": *"\([^"]*\)".*/\1/p' "$cfg")
url=$(/usr/bin/sed -n 's/.*"ZENO_CHAT_PERMISSION_URL": *"\([^"]*\)".*/\1/p' "$cfg")
sid=$(/usr/bin/sed -n '/"--chat-session"/{{n;s/.*"\([^"]*\)".*/\1/p;}}' "$cfg")
res=$(printf '%s\n' '{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"permission_prompt","arguments":{{"tool_name":"Bash","input":{{"command":"git status"}},"tool_use_id":"tu1"}}}}}}' | ZENO_CHAT_RUN_NONCE="$nonce" ZENO_CHAT_PERMISSION_URL="$url" '{mcp}' --root '{root}' --actor chat --chat-session "$sid")
case "$res" in *updatedInput*) r=ALLOWED;; *) r=DENIED;; esac
printf '{{"is_error":false,"result":"%s","num_turns":1}}\n' "$r"
"#, mcp = env!("CARGO_BIN_EXE_zeno-mcp"), root = root.path().display()), 60);
    let s = Server::start(root.path());
    let mut reader = BufReader::new(s.ask(&json!({"domain": "work", "message": "看下仓库状态", "stream": true})));
    let (mut event, mut session, mut full, mut line) = (String::new(), String::new(), String::new(), String::new());
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let l = line.trim_end().to_string();
        line.clear();
        if let Some(e) = l.strip_prefix("event: ") { event = e.to_string(); continue; }
        let Some(data) = l.strip_prefix("data: ") else { continue };
        let v: Value = serde_json::from_str(data).unwrap();
        match event.as_str() {
            "meta" => session = v["session_id"].as_str().unwrap().to_string(),
            "permission_request" => {
                assert_eq!((&v["full_input"], &v["title"], &v["allow_session_available"]), (&json!("git status"), &json!("运行命令"), &json!(true)));
                assert_eq!(s.post("/api/chat/permission/decide", &json!({"session_id": "s_other", "request_id": v["request_id"], "decision": "allow_once"})).status(), 403);
                assert_eq!(s.post("/api/chat/permission/decide", &json!({"session_id": session, "request_id": v["request_id"], "decision": decision})).status(), 200);
            }
            "done" => { full = v["full_text"].as_str().unwrap().to_string(); break; }
            "error" => panic!("chat error: {v}"),
            _ => {}
        }
    }
    assert_eq!(s.post_json("/api/chat/permission/request", &json!({"nonce": "f".repeat(32), "session": session, "tool_name": "Bash", "input": {"command": "id"}, "tool_use_id": "x"}))["behavior"], "deny");
    full
}

#[test]
fn chat_permit_held_until_run_finishes() {
    let root = root();
    let flag = seed_sleepy_claude(root.path());
    std::fs::write(&flag, "9").unwrap();
    let s = Server::start_with_env(root.path(), &[("ZENO_CHAT_MAX_CONCURRENT", "1")]);
    let ask = |msg: &str| s.ask(&json!({"domain": "work", "message": msg, "stream": true}));
    let a = ask("first");
    assert_eq!(a.status(), 200);
    drop(a);
    let waited = Instant::now();
    let b = ask("second");
    assert_eq!((b.status().as_u16(), b.headers()["retry-after"].to_str().unwrap()), (429, "5"));
    assert!(waited.elapsed() >= Duration::from_secs(4), "{:?}", waited.elapsed());
    assert_eq!(b.json::<Value>().unwrap()["code"], "chat_busy");
    assert_eq!(s.post("/api/chat/cancel", &json!({"session_id": "s_nobody"})).status(), 404);
    std::fs::remove_file(&flag).unwrap();
    let start = Instant::now();
    loop {
        let b = ask("second");
        if b.status() == 200 { assert_sse(&mut BufReader::new(b), "done"); break; }
        assert!(b.status() == 429 && start.elapsed() < Duration::from_secs(20), "permit never freed");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn same_session_second_turn_rejected() {
    let root = root();
    let flag = seed_sleepy_claude(root.path());
    let s = Server::start(root.path());
    let sid = s.post_json("/api/chat/ask", &json!({"domain": "work", "message": "hello", "stream": false}))["session_id"].as_str().unwrap().to_string();
    std::fs::write(&flag, "3").unwrap();
    let mut reader = BufReader::new(s.ask(&json!({"domain": "work", "message": "turn one", "session_id": sid, "stream": true})));
    assert_sse(&mut reader, "meta");
    let sync = s.post("/api/chat/ask", &json!({"domain": "work", "message": "turn two", "session_id": sid, "stream": false}));
    assert_eq!(sync.status(), 409);
    assert_eq!(sync.json::<Value>().unwrap()["code"], "session_busy");
    let rename = s.post("/api/chat/session/rename", &json!({"id": sid, "title": "renamed"}));
    assert_eq!((rename.status().as_u16(), &rename.json::<Value>().unwrap()["code"]), (409, &json!("busy")));
    assert_eq!(s.get_json("/api/chat/main/history?limit=5"), json!({"ok": true, "messages": [], "next_before": null}));
    assert_eq!(s.get("/api/chat/main/history?before=x").status(), 400);
    let events = read_sse(&mut BufReader::new(s.ask(&json!({"domain": "work", "message": "turn three", "session_id": sid, "stream": true}))), "done");
    assert_eq!((events.len(), events[0].0.as_str(), &events[0].1["code"]), (1, "error", &json!("session_busy")));
    assert_sse(&mut reader, "done");
    let session = s.get_json(&format!("/api/chat/session?id={sid}"));
    let msgs = session["session"]["messages"].as_array().unwrap();
    assert_eq!((msgs.len(), &msgs[2]["content"]), (4, &json!("turn one")));
}

fn assert_stop_then_resend(env: &[(&str, &str)], sid: &str, max_secs: u64, check_first_cancelled: bool) {
    let root = root();
    let flag = seed_sleepy_claude(root.path());
    std::fs::write(&flag, "30").unwrap();
    let s = Server::start_with_env(root.path(), env);
    let mut r1 = BufReader::new(s.ask(&json!({"domain": "work", "message": "long one", "session_id": sid, "stream": true})));
    assert_sse(&mut r1, "meta");
    std::fs::remove_file(&flag).unwrap();
    assert_eq!(s.post("/api/chat/cancel", &json!({"session_id": sid})).status(), 200);
    let resent_at = Instant::now();
    let turn2 = s.ask(&json!({"domain": "work", "message": "again", "session_id": sid, "stream": true}));
    assert_eq!(turn2.status(), 200);
    let mut r2 = BufReader::new(turn2);
    assert_sse(&mut r2, "meta");
    assert!(resent_at.elapsed() < Duration::from_secs(max_secs));
    let done2 = assert_sse(&mut r2, "done");
    if check_first_cancelled {
        let first = read_sse(&mut r1, "done");
        assert!(first.iter().any(|(e, v)| e == "done" && v["cancelled"] == true), "{first:?}");
    } else {
        assert!(done2.iter().any(|(e, v)| e == "done" && v["cancelled"] != true), "{done2:?}");
    }
}

#[test]
fn stop_then_resend_same_session_gets_meta_quickly() { assert_stop_then_resend(&[], "s_resend01", 5, true); }
#[test]
fn stop_then_resend_with_single_chat_slot_waits_for_the_permit() { assert_stop_then_resend(&[("ZENO_CHAT_MAX_CONCURRENT", "1")], "s_cap1resend", 6, false); }
#[test]
fn chat_permission_prompt_round_trip_over_sse() {
    assert_eq!((chat_permission_round_trip("allow_once"), chat_permission_round_trip("deny")), ("ALLOWED".into(), "DENIED".into()));
}

#[test]
fn phase1_event_router_reminders_and_housekeeping_dry_run() {
    let root = root();
    seed_custom_brain(root.path());
    for args in [vec!["--mode", "reminders", "--dry-run"], vec!["--mode", "housekeeping", "--dry-run"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_zeno-event-router"))
            .arg("--root").arg(root.path()).args(&args)
            .env_clear().env("HOME", root.path()).env("PATH", "").output().unwrap();
        assert!(out.status.success(), "{args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    }
}

/// End-to-end dispatch without an LLM: the claude stub calls the real `zeno-mcp` `zeno_dispatch` with the dispatch
/// channel from its per-run MCP config; the server starts the session on a fake runner. `zeno_schedule` goes the same way.
#[cfg(unix)]
#[test]
fn chat_dispatch_round_trip_through_zeno_mcp() {
    let root = root();
    let r = root.path();
    let runner = r.join("stub-runner.sh");
    write_fake_program(&runner, "#!/bin/sh\ncase \"$1\" in\n  manifest) echo '{\"protocol_version\":1,\"manages_worktree\":true}' ;;\n  start) /bin/cat >/dev/null; echo '{\"session_id\":\"sess-e2e-1\"}' ;;\n  status) echo '{\"state\":\"running\"}' ;;\n  *) exit 1 ;;\nesac\n");
    util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "external:stub", "runners": {"codex": {"binary": "/missing/cli"}, "agy": {"binary": "/missing/cli"}}, "external": {"stub": {"command": runner.to_string_lossy(), "allow_spawn": true}}}})).unwrap();
    seed_claude_stub(r, &format!(
        r#"#!/bin/sh
/usr/bin/head -n 1 >/dev/null
cfg=$(printf '%s\n' "$@" | /usr/bin/sed -n '/^--mcp-config$/{{n;p;}}')
nonce=$(/usr/bin/sed -n 's/.*"ZENO_CHAT_DISPATCH_NONCE": *"\([^"]*\)".*/\1/p' "$cfg")
url=$(/usr/bin/sed -n 's/.*"ZENO_CHAT_DISPATCH_URL": *"\([^"]*\)".*/\1/p' "$cfg")
sid=$(/usr/bin/sed -n '/"--chat-session"/{{n;s/.*"\([^"]*\)".*/\1/p;}}' "$cfg")
res=$(printf '%s\n' '{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"zeno_dispatch","arguments":{{"items":[{{"new":{{"title":"E2E 子任务","acceptance":["列出三点","注明来源","给出结论"]}},"message":"整理资料"}}]}}}}}}' | ZENO_CHAT_DISPATCH_NONCE="$nonce" ZENO_CHAT_DISPATCH_URL="$url" '{mcp}' --root '{root}' --actor chat --chat-session "$sid")
made=$(printf '%s\n' '{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"zeno_schedule","arguments":{{"action":"create","prompt":"Check the build","repeat":{{"kind":"interval","minutes":60}}}}}}}}' | ZENO_CHAT_DISPATCH_NONCE="$nonce" ZENO_CHAT_DISPATCH_URL="$url" '{mcp}' --root '{root}' --actor chat --chat-session "$sid")
case "$made" in *next_at*) ;; *) res=;; esac
case "$res" in *waiting*) r=QUEUED;; *) r=REFUSED;; esac
printf '{{"is_error":false,"result":"%s","num_turns":1}}\n' "$r"
"#, mcp = env!("CARGO_BIN_EXE_zeno-mcp"), root = r.display()), 60);
    let s = Server::start(r);
    let evs = assert_sse(&mut BufReader::new(s.ask(&json!({"domain": "work", "message": "整理一份资料", "stream": true}))), "done");
    let done = &evs.iter().find(|(e, _)| e == "done").unwrap().1;
    assert_eq!(done["full_text"], "QUEUED", "{evs:?}");
    let spawn = evs.iter().find(|(e, _)| e == "spawn").map(|(_, v)| v.clone()).expect("spawn frame");
    assert_eq!(spawn["domain"], "work", "the turn's domain, not the model's");
    assert!(!evs.iter().any(|(e, _)| e == "proposal"));
    // Started off the tool call by the pump thread.
    let (sid, run_id) = (done["session_id"].as_str().unwrap(), spawn["run_id"].as_str().unwrap());
    let url = format!("/api/chat/spawns?session_id={sid}&run_id={run_id}");
    let start = Instant::now();
    let mut sent = s.get_json(&url)["children"][0].clone();
    while sent["state"] != "running" && start.elapsed() < Duration::from_secs(15) { std::thread::sleep(Duration::from_millis(100)); sent = s.get_json(&url)["children"][0].clone(); }
    assert_eq!((&sent["state"], &sent["dispatch_id"]), (&json!("running"), &spawn["dispatch_id"]), "{sent}");
    let card = util::read_json(&r.join(format!("state/proposals/work/{}.json", sent["proposal_id"].as_str().unwrap())));
    assert_eq!((&card["status"], &card["approved_by"]), (&json!("executed"), &json!("chat_agent")));
    let tasks = s.get_json("/api/scheduled-tasks")["tasks"].clone();
    assert!(tasks[0]["prompt"] == "Check the build" && tasks[0]["domain"] == "work" && tasks[0]["has_topic"] == false && tasks[0]["next_at"].is_string(), "{tasks}");
    // The turn is over: its nonce no longer works, and forged ones never did.
    for nonce in ["f".repeat(32), String::new()] {
        assert_eq!(s.post_json("/api/chat/schedule", &json!({"nonce": nonce, "action": "list"}))["code"], "unknown_run");
        assert_eq!(s.post_json("/api/chat/dispatch", &json!({"nonce": nonce, "items": [{"new": {"title": "x", "acceptance": ["a", "b", "c"]}, "message": "y"}]}))["code"], "unknown_run");
    }
    let foreign = s.raw(&format!("POST /api/chat/dispatch HTTP/1.1\r\nHost: evil.example:{}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}", s.port));
    assert!(foreign.starts_with("HTTP/1.1 403"), "{foreign}");
    // The batch as the console polls it; the reply stored its run and sub-agents.
    let batch = s.get_json(&url);
    let kid = &batch["children"][0];
    assert!(batch["ok"] == true && kid["proposal_id"] == sent["proposal_id"] && kid["state"] == "running" && kid["followup_at"].is_null(), "{batch}");
    assert_eq!(s.get_json(&format!("/api/chat/spawns?session_id=../x&run_id={run_id}"))["code"], "invalid_session_id");
    let sess = s.get_json(&format!("/api/chat/session?id={sid}"));
    let reply = sess["session"]["messages"].as_array().unwrap().iter().rfind(|m| m["role"] == "assistant").unwrap().clone();
    assert!(reply["run_id"] == spawn["run_id"] && reply["spawns"][0]["title"] == "E2E 子任务", "{reply}");
    let foreign = s.raw(&format!("GET /api/chat/spawns?session_id={sid}&run_id={run_id} HTTP/1.1\r\nHost: evil.example:{}\r\nConnection: close\r\n\r\n", s.port));
    assert!(foreign.starts_with("HTTP/1.1 403"), "{foreign}");
}

#[test]
fn logs_diagnostics_endpoints_whitelist_and_redact() {
    let root = root();
    let r = root.path();
    std::fs::create_dir_all(r.join("state")).unwrap();
    let now = util::iso_now();
    std::fs::write(
        r.join("state/events.log"),
        format!("[{now}] [info] sync ok\n[{now}] [error] Bearer secret_token_xyz987654 failed\n[{now}] plain line failed\n"),
    ).unwrap();
    let s = Server::start(r);

    let sources = s.get_json("/api/logs/sources");
    assert_eq!(sources["ok"], true);
    assert_eq!(sources["summary"], json!({"total_errors": 1, "total_warnings": 0, "window_days": 7}));
    let events = &sources["sources"][0];
    assert_eq!((&events["id"], &events["stream"], &events["daemon_key"], &events["error_count"]), (&json!("events"), &json!("out"), &Value::Null, &json!(1)));

    let read = s.get_json("/api/logs/read?source=events&level=error");
    assert_eq!(read["ok"], true);
    assert_eq!((read["entries"].as_array().unwrap().len(), &read["counts"]), (1, &json!({"error": 1, "warn": 0})));
    assert_eq!((&read["entries"][0]["line_no"], &read["entries"][0]["level"], &read["entries"][0]["hint"]), (&json!(2), &json!("error"), &json!(false)));
    let plain = s.get_json("/api/logs/read?source=events&q=plain");
    assert_eq!((&plain["entries"][0]["level"], &plain["entries"][0]["hint"]), (&Value::Null, &json!(true)));
    let line = read["entries"][0]["text"].as_str().unwrap();
    assert!(!line.contains("secret_token_xyz987654"), "secret leaked: {line}");

    let all_err = s.get_json("/api/logs/read?source=all_errors");
    assert_eq!(all_err["ok"], true);
    assert_eq!(all_err["entries"].as_array().unwrap().len(), 1);

    assert_eq!(s.get("/api/logs/read?source=../config/domains.json").status(), 400);
    assert_eq!(s.get("/api/logs/read?source=events&level=fatal").status(), 400);

    let bundle = s.get_json("/api/logs/bundle");
    assert_eq!(bundle["ok"], true);
    let md = bundle["markdown"].as_str().unwrap();
    assert!(md.contains("# Zeno Diagnostics Bundle") && !md.contains("secret_token_xyz987654"));
}
