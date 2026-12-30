//! `stop`: interrupts the active run of a thread. `t3` has no command for it, so this asks the running T3 Code server
//! with a credential made for this one call: see docs/design/t3-runner.md §4. Token and ticket stay in memory; they never
//! reach a log, an error, an argument list or a file.
use super::{base_args, run_t3, show_thread, thread_id, userdata_dir};
use crate::{
    base::{events::redact, platform, util::{self, Result, s}, websocket::{Frame, WsClient}},
    data::records::runner::valid_session_id,
    engines::runners::parse_json_output,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// Zeno gives `stop` 15 s (`runners::external`). The steps below stay under that even when each one uses all its time,
/// so the credential is always revoked by this process.
const TOTAL: Duration = Duration::from_secs(12);
/// One `t3` call.
const CALL_SECS: f64 = 2.5;
/// Ticket, connection and answer together.
const EXCHANGE: Duration = Duration::from_secs(3);
/// How long an interrupted run may take to end.
const SETTLE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(300);
const LABEL: &str = "Zeno: stop";
const REQUEST_ID: &str = "1";

pub fn stop(root: &Path, session_id: &str) -> Result<Value> {
    let tid = thread_id(session_id)?;
    let end = Instant::now() + TOTAL;
    if let Some(run_id) = active_run(root, tid)? {
        let asked = interrupt(root, &Server::find(root)?, tid, &run_id);
        // The run may also have ended by itself, which is why T3 Code refuses; only the thread tells.
        let until = if asked.is_ok() { end.min(Instant::now() + SETTLE) } else { Instant::now() };
        if !run_ended(root, tid, &run_id, until) {
            return Err(asked.err().unwrap_or_else(|| "T3 Code 已收到停止请求，但任务仍在运行".into()));
        }
    }
    Ok(json!({"ok": true}))
}

fn active_run(root: &Path, tid: &str) -> Result<Option<String>> {
    let (thread, _) = show_thread(root, tid, 1, CALL_SECS)?;
    Ok(Some(s(&thread["activeRunId"]).trim().to_string()).filter(|id| !id.is_empty()))
}

/// Looks at least once, then again until `until`.
fn run_ended(root: &Path, tid: &str, run_id: &str, until: Instant) -> bool {
    loop {
        if active_run(root, tid).is_ok_and(|active| active.as_deref() != Some(run_id)) {
            return true;
        }
        if Instant::now() + POLL >= until {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

fn interrupt(root: &Path, server: &Server, tid: &str, run_id: &str) -> Result<()> {
    let command = json!({
        "type": "run.interrupt",
        "commandId": format!("zeno:{}", random_hex()?),
        "threadId": tid,
        "runId": run_id,
    });
    let credential = Credential::issue(root)?;
    let until = Instant::now() + EXCHANGE;
    let ticket = server.ticket(&credential.token, until)?;
    server
        .dispatch(&ticket, command, until)
        .map_err(|e| e.replace(&ticket, "***").replace(&credential.token, "***"))
}

fn random_hex() -> Result<String> {
    let mut bytes = [0u8; 16];
    platform::random_bytes(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A short-lived access token of the T3 Code server, revoked when dropped.
struct Credential<'a> {
    root: &'a Path,
    session_id: String,
    token: String,
}

impl<'a> Credential<'a> {
    fn issue(root: &'a Path) -> Result<Self> {
        let mut args = base_args(root, &["auth", "session", "issue"]);
        args.extend(
            ["--scope", "orchestration:read", "--scope", "orchestration:operate", "--ttl", "1m", "--label", LABEL, "--json"]
                .map(String::from),
        );
        let out = run_t3(root, &args, CALL_SECS, None)?;
        // stdout may hold the token, so no error quotes it.
        if out.code != 0 {
            return Err(format!("t3 auth session issue 失败（exit {}）：{}", out.code, redact(out.stderr.trim(), 200)));
        }
        let doc = parse_json_output(&out.stdout).unwrap_or(Value::Null);
        let session_id = s(&doc["sessionId"]).trim().to_string();
        if !valid_session_id(&session_id) {
            return Err("t3 auth session issue 未返回有效的 sessionId".into());
        }
        let credential = Self { root, session_id, token: s(&doc["token"]).trim().to_string() };
        if credential.token.is_empty() {
            return Err("t3 auth session issue 未返回 token".into());
        }
        Ok(credential)
    }
}

impl Drop for Credential<'_> {
    fn drop(&mut self) {
        let mut args = base_args(self.root, &["auth", "session", "revoke"]);
        args.push(self.session_id.clone());
        if !run_t3(self.root, &args, CALL_SECS, None).is_ok_and(|out| out.code == 0) {
            eprintln!("t3 auth session revoke 失败，凭据将在 1 分钟内自动过期");
        }
    }
}

/// `host:port` of the running T3 Code server, always on this machine.
struct Server(String);

impl Server {
    /// The address T3 Code wrote down for itself. Another machine is refused: the credential must not leave this one.
    fn find(root: &Path) -> Result<Self> {
        let raw = s(&util::read_json(&userdata_dir(root).join("server-runtime.json"))["origin"]);
        let url = url::Url::parse(raw.trim()).map_err(|_| "未找到 T3 Code 服务地址（server-runtime.json），请确认 T3 Code 正在运行")?;
        match (url.scheme(), url.host_str(), url.port_or_known_default()) {
            ("http", Some(host @ ("127.0.0.1" | "localhost")), Some(port)) => Ok(Self(format!("{host}:{port}"))),
            _ => Err("T3 Code 服务地址不在本机，已拒绝发送凭据".into()),
        }
    }

    fn ticket(&self, token: &str, until: Instant) -> Result<String> {
        let resp = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(left(until))
            .build()
            .and_then(|c| c.post(format!("http://{}/api/auth/websocket-ticket", self.0)).bearer_auth(token).send())
            .map_err(|e| format!("无法连接 T3 Code：{}", e.without_url()))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("T3 Code 拒绝了连接凭据（HTTP {}）", status.as_u16()));
        }
        let doc: Value = resp.json().unwrap_or_default();
        Some(s(&doc["ticket"])).filter(|t| !t.is_empty()).ok_or_else(|| "T3 Code 未返回连接凭据".into())
    }

    /// Sends one orchestration command and waits for its answer.
    fn dispatch(&self, ticket: &str, command: Value, until: Instant) -> Result<()> {
        let mut url = url::Url::parse(&format!("ws://{}/ws", self.0)).map_err(|e| e.to_string())?;
        url.query_pairs_mut().append_pair("orchestrationProtocol", "2").append_pair("wsTicket", ticket);
        let mut ws = WsClient::connect_within(url.as_str(), left(until), POLL)?;
        ws.send_json(&json!({
            "_tag": "Request",
            "id": REQUEST_ID,
            "tag": "orchestration.dispatchCommand",
            "payload": command,
            "headers": [],
        }))?;
        let answer = read_answer(&mut ws, until);
        ws.send_close();
        answer
    }
}

/// Time left, never zero: a zero timeout is an error for sockets.
fn left(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now()).max(Duration::from_millis(100))
}

fn read_answer(ws: &mut WsClient, until: Instant) -> Result<()> {
    while Instant::now() < until {
        match ws.read_frame()? {
            Frame::Ping(payload) => ws.send_pong(&payload)?,
            Frame::Close => return Err("T3 Code 在回答停止请求前断开了连接".into()),
            Frame::Text(text) => {
                let doc: Value = serde_json::from_str(&text).unwrap_or_default();
                if doc["_tag"] == "Exit" && doc["requestId"] == REQUEST_ID {
                    return exit_result(&doc["exit"]);
                }
            }
            Frame::Pong(_) | Frame::Timeout => {}
        }
    }
    Err("T3 Code 没有及时回答停止请求".into())
}

fn exit_result(exit: &Value) -> Result<()> {
    if exit["_tag"] == "Success" {
        return Ok(());
    }
    let why = s(&exit["cause"][0]["error"]["message"]);
    Err(format!("T3 Code 拒绝停止：{}", if why.is_empty() { "未说明原因".into() } else { redact(&why, 200) }))
}
