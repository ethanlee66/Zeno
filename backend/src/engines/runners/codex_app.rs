//! Turns on the resident Codex App Server (`codex app-server --stdio`), one thread per session: no `codex exec` cold
//! start, live reasoning / message deltas / tool items and native `turn/interrupt`.
use super::{
    questions::Question,
    resident::{
        Profile, Steers, TurnStop,
        rpc::{Launch, Lease, Protocol, RpcClient, RpcError, Slot, unsupported},
    },
    trim_opt,
};
use crate::{base::{events, runtime, usage::{ContextUsage, TokenUsage}, util::{first_str, first_text, s}}, engines::brain::providers};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

const INIT_TIMEOUT: Duration = Duration::from_secs(15);
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(2);
const STEER_ANSWER_TIMEOUT: Duration = Duration::from_secs(1);

static PROTOCOL: Protocol = Protocol {
    label: "codex app-server",
    jsonrpc: false,
    stream_of: |params| first_str(params, &["threadId"]).or_else(|| first_str(&params["thread"], &["id"])),
    // Turns run with `approvalPolicy: never`, so a question means something outside the agreed access: never say yes.
    answer: |method, _| {
        if method.ends_with("/requestApproval") { json!({ "result": { "decision": "decline" } }) } else { unsupported(method) }
    },
};

static STANDARD: Slot<()> = Slot::new();
static PUSH_LOCKED: Slot<()> = Slot::new();

#[derive(Clone, Debug)]
pub struct CodexMcpConfig {
    pub command: String,
    pub args: Vec<String>,
    pub tool_timeout_sec: u64,
    pub env: BTreeMap<String, String>,
}

pub struct CodexTurnRequest<'a> {
    pub profile: Profile,
    pub cwd: PathBuf,
    pub design_only: bool,
    pub resume_thread_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mcp: Option<CodexMcpConfig>,
    pub prompt: String,
    pub cancel: Option<&'a (dyn Fn() -> bool + Sync)>,
    pub timeout: Option<Duration>,
    pub raw_log_path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct CodexToolEvent {
    pub id: String,
    pub name: String,
    pub args: Value,
    pub ok: bool,
    pub summary: String,
}

pub trait CodexEventSink {
    fn on_thinking(&mut self, delta: &str);
    fn on_text(&mut self, delta: &str);
    /// The reply text for questions asked with Codex's own tool; `None` keeps the plain list Codex writes.
    fn questions(&self, _asked: &[Question]) -> Option<String> { None }
    fn on_tool_start(&mut self, tool: &CodexToolEvent);
    fn on_tool_done(&mut self, tool: &CodexToolEvent);
}

#[derive(Clone, Debug, Default)]
pub struct CodexTurnResult {
    pub thread_id: String,
    pub full_text: String,
    pub cancelled: bool,
    pub timed_out: bool,
    pub usage: TokenUsage,
    pub context_usage: Option<ContextUsage>,
}

#[derive(Clone, Debug)]
pub enum CodexAppError {
    /// Nothing ran yet: the caller falls back to `codex exec`.
    Unavailable(String),
    /// The turn started and failed (carries the established `thread_id` so retries can resume).
    Turn { message: String, thread_id: String },
}

fn lease(root: &Path, binary: &Path, profile: Profile) -> Result<Lease<()>, String> {
    let slot = match profile {
        Profile::Standard => &STANDARD,
        Profile::PushLocked => &PUSH_LOCKED,
    };
    slot.lease(&PROTOCOL, Launch::new(root, binary, vec!["app-server".into(), "--stdio".into()], profile), initialize)
}

fn initialize(client: &RpcClient<()>) -> Result<(), RpcError> {
    client.call(
        "initialize",
        json!({ "clientInfo": { "name": "zeno", "title": "Zeno", "version": env!("CARGO_PKG_VERSION") } }),
        INIT_TIMEOUT,
    )?;
    client.notify("initialized", Value::Null).map_err(RpcError::Lost)
}

/// Starts the process for task sessions when `codex` is the active task runner.
pub(super) fn warm(root: &Path) {
    let root = root.to_path_buf();
    let _ = thread::Builder::new().name("codex-app-warm".into()).spawn(move || {
        if s(&runtime::config(&root)["task_runner"]["active"]) != "codex" { return; }
        let Ok(bin) = providers::codex::find_binary(&root) else { return };
        if let Err(e) = lease(&root, &bin, Profile::PushLocked) {
            events::eprint("warn", &format!("codex app-server warm-up skipped: {e}"));
        }
    });
}

fn build_thread_config(m: &CodexMcpConfig) -> Value {
    json!({ "mcp_servers": { "zeno": {
        "command": m.command, "args": m.args, "tool_timeout_sec": m.tool_timeout_sec, "env": m.env,
    } } })
}

fn parse_item_tool(item: &Value) -> Option<CodexToolEvent> {
    let id = first_str(item, &["id"]).unwrap_or("codex-item").to_string();
    let ty = s(&item["type"]);
    let status = s(&item["status"]).to_ascii_lowercase();
    let ok = !matches!(status.as_str(), "failed" | "error" | "declined" | "cancelled");
    match ty.as_str() {
        "commandExecution" => {
            let cmd = first_str(item, &["command"]).unwrap_or("");
            let exit_ok = item["exitCode"].as_i64().is_none_or(|c| c == 0);
            let summary = first_str(item, &["aggregatedOutput"]).unwrap_or("").to_string();
            Some(CodexToolEvent {
                id,
                name: "run_command".into(),
                args: json!({ "command": cmd }),
                ok: ok && exit_ok,
                summary,
            })
        }
        "fileChange" => {
            let changes: Vec<String> = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| first_str(c, &["path"]).map(str::to_string))
                .collect();
            let summary = if changes.is_empty() {
                "已更新文件".into()
            } else {
                changes.join("\n")
            };
            Some(CodexToolEvent {
                id,
                name: "edit_file".into(),
                args: item.clone(),
                ok,
                summary,
            })
        }
        "mcpToolCall" => {
            let name = first_str(item, &["tool", "name"]).unwrap_or("mcp_tool").to_string();
            let has_err = !item["error"].is_null();
            let summary = first_str(&item["error"], &["message"])
                .or_else(|| item["error"].as_str())
                .or_else(|| first_str(&item["result"], &["output", "text"]))
                .or_else(|| item["result"].as_str())
                .map(str::to_string)
                .or_else(|| (!item["result"].is_null()).then(|| serde_json::to_string(&item["result"]).ok()).flatten())
                .unwrap_or_default();
            Some(CodexToolEvent {
                id,
                name,
                args: item["arguments"].clone(),
                ok: ok && !has_err,
                summary,
            })
        }
        "webSearch" => {
            let q = first_str(item, &["query"]).unwrap_or("");
            Some(CodexToolEvent {
                id,
                name: "search_web".into(),
                args: json!({ "query": q }),
                ok,
                summary: String::new(),
            })
        }
        _ => None,
    }
}

/// Usage of a turn = the sum of its model calls; Codex reports them one by one and counts cached tokens as input too.
#[derive(Default)]
struct TurnUsage { sum: TokenUsage, seen_total: Option<Value> }

impl TurnUsage {
    fn add(&mut self, report: &Value) {
        // The same call can be reported twice; the thread total only moves with a new one.
        if report["last"].is_null() || self.seen_total.as_ref() == Some(&report["total"]) { return; }
        self.seen_total = Some(report["total"].clone());
        let n = |k: &str| report["last"][k].as_u64().unwrap_or(0);
        let (cache_read, cache_write) = (n("cachedInputTokens"), n("cacheWriteInputTokens"));
        self.sum.add(&TokenUsage {
            input_tokens: n("inputTokens").saturating_sub(cache_read + cache_write),
            output_tokens: n("outputTokens"),
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
            metered: true,
            ..Default::default()
        });
        self.sum.calls = 1;
    }
}

/// The last model call holds the whole conversation.
fn context_of(report: &Value) -> Option<ContextUsage> {
    let n = |k: &str| report["last"][k].as_u64().filter(|n| *n > 0);
    let total = n("totalTokens").unwrap_or_else(|| n("inputTokens").unwrap_or(0) + n("outputTokens").unwrap_or(0));
    ContextUsage::new(total, report["modelContextWindow"].as_u64().unwrap_or(0))
}

fn parse_question(q: &Value) -> Question {
    Question { title: s(&q["title"]), options: q["options"].as_array().into_iter().flatten().map(s).collect(), multi: false }
}

/// Runs one turn on the resident `codex app-server`; `steers` join it with `turn/steer`.
pub fn execute_turn(
    root: &Path,
    binary: &Path,
    req: &CodexTurnRequest<'_>,
    steers: &mut dyn Steers,
    sink: &mut dyn CodexEventSink,
) -> Result<CodexTurnResult, CodexAppError> {
    let client = lease(root, binary, req.profile).map_err(CodexAppError::Unavailable)?;
    let mut params = json!({
        "cwd": req.cwd.to_string_lossy(),
        "approvalPolicy": "never",
        "sandbox": if req.design_only { "read-only" } else { "danger-full-access" },
    });
    if let Some(m) = trim_opt(req.model.as_deref()) { params["model"] = json!(m); }
    if let Some(m) = &req.mcp { params["config"] = build_thread_config(m); }
    let method = match trim_opt(req.resume_thread_id.as_deref()) {
        Some(prev) => {
            params["threadId"] = json!(prev);
            "thread/resume"
        }
        None => "thread/start",
    };
    // A thread that cannot be resumed is not replaced by an empty one: that would drop the conversation unnoticed.
    let opened = client.call(method, params, RPC_TIMEOUT).map_err(|e| {
        if matches!(e, RpcError::Lost(_)) { client.retire(); }
        CodexAppError::Unavailable(e.to_string())
    })?;
    let tid = first_str(&opened["thread"], &["id"])
        .map(str::to_string)
        .ok_or_else(|| CodexAppError::Unavailable("codex app-server 未返回 threadId".into()))?;

    let stream = client.open_stream(&tid);
    let out = run_turn(&client, &tid, req, &stream, steers, sink);
    client.close_stream(&tid);
    if out.is_err() {
        client.retire();
    } else {
        // Frees the thread and its MCP server. It is also what makes the next `thread/resume` read our config again: a
        // thread still loaded keeps the old one, with the spawn nonce of an ended Ask Zeno turn.
        let _ = client.call("thread/unsubscribe", json!({ "threadId": tid }), RELEASE_TIMEOUT);
    }
    out.map_err(|message| CodexAppError::Turn { message, thread_id: tid })
}

/// Messages sent with `turn/steer` whose answer is still open.
#[derive(Default)]
struct OpenSteers(Vec<(String, mpsc::Receiver<Value>)>);

impl OpenSteers {
    fn send(&mut self, client: &Lease<()>, tid: &str, turn_id: &str, steers: &mut dyn Steers) {
        for (id, text) in steers.waiting() {
            let params = json!({ "threadId": tid, "expectedTurnId": turn_id, "input": [{ "type": "text", "text": text }] });
            if let Ok((_, answer)) = client.start("turn/steer", params) { self.0.push((id, answer)); }
        }
    }

    /// Codex refuses a message when the turn is ending or cannot take one (a review, a compaction, an old version).
    fn settle(&mut self, steers: &mut dyn Steers, wait: Duration) {
        self.0.retain(|(id, answer)| match answer.recv_timeout(wait) {
            Ok(doc) if doc["error"].is_null() => { steers.delivered(id, None); false }
            Ok(_) => { steers.refused(id); false }
            Err(e) => e == mpsc::RecvTimeoutError::Timeout,
        });
    }
}

fn run_turn(
    client: &Lease<()>,
    tid: &str,
    req: &CodexTurnRequest<'_>,
    stream: &mpsc::Receiver<Value>,
    steers: &mut dyn Steers,
    sink: &mut dyn CodexEventSink,
) -> Result<CodexTurnResult, String> {
    let mut params = json!({
        "threadId": tid,
        "cwd": req.cwd.to_string_lossy(),
        "approvalPolicy": "never",
        "input": [{ "type": "text", "text": req.prompt }],
        "sandboxPolicy": if req.design_only {
            json!({ "type": "readOnly", "networkAccess": false })
        } else {
            json!({ "type": "dangerFullAccess" })
        },
    });
    if let Some(m) = trim_opt(req.model.as_deref()) { params["model"] = json!(m); }
    if let Some(e) = trim_opt(req.effort.as_deref()) { params["effort"] = json!(e); }
    let started = client.call("turn/start", params, RPC_TIMEOUT).map_err(|e| {
        // Without an answer the turn may be running all the same.
        if matches!(e, RpcError::Lost(_)) { client.shutdown(); }
        e.to_string()
    })?;
    let turn_id = first_str(&started["turn"], &["id"]).ok_or("codex app-server 未返回 turnId")?;

    let mut raw_log = req.raw_log_path.as_ref().and_then(|p| {
        if let Some(parent) = p.parent() { let _ = fs::create_dir_all(parent); }
        OpenOptions::new().create(true).append(true).open(p).ok()
    });
    let mut stop = TurnStop::new(req.cancel, req.timeout);
    let (mut streamed, mut answer) = (String::new(), String::new());
    let (mut started_tools, mut finished_tools) = (HashSet::new(), HashSet::new());
    let (mut asked, mut asked_text) = (vec![], vec![]);
    let mut usage = TurnUsage::default();
    let mut context_usage = None;
    let mut err: Option<String> = None;
    let mut open = OpenSteers::default();

    loop {
        if stop.due() {
            let _ = client.start("turn/interrupt", json!({ "threadId": tid, "turnId": turn_id }));
        } else if stop.waited().is_some_and(|w| client.end_if_stuck(w)) {
            break;
        }
        if !stop.stopped() { open.send(client, tid, turn_id, steers); }
        open.settle(steers, Duration::ZERO);
        let doc = match stream.recv_timeout(Duration::from_millis(40)) {
            Ok(doc) => doc,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                err = Some("codex app-server 进程意外退出".into());
                break;
            }
        };
        let params = &doc["params"];
        // Late messages of an earlier turn on this thread.
        if first_str(params, &["turnId"]).or_else(|| first_str(&params["turn"], &["id"])).is_some_and(|id| id != turn_id) { continue; }
        if let Some(f) = raw_log.as_mut() { let _ = writeln!(f, "{doc}"); }
        match doc["method"].as_str().unwrap_or("") {
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                if let Some(d) = first_text(params, &["delta"]) { sink.on_thinking(d); }
            }
            "item/agentMessage/delta" => {
                if let Some(d) = first_text(params, &["delta"]) {
                    streamed.push_str(d);
                    sink.on_text(d);
                }
            }
            "item/started" => {
                if let Some(tool) = parse_item_tool(&params["item"])
                    && started_tools.insert(tool.id.clone())
                {
                    sink.on_tool_start(&tool);
                }
            }
            "item/completed" => {
                let item = &params["item"];
                if item["type"] == "agentMessage" {
                    if let Some(t) = first_str(item, &["text"]).map(str::trim).filter(|t| !t.is_empty()) {
                        // Questions come as a message of their own, without deltas, and the turn goes on after them.
                        match item["questions"].as_array().filter(|q| !q.is_empty()) {
                            Some(q) => {
                                asked.extend(q.iter().map(parse_question));
                                asked_text.push(t.to_string());
                            }
                            None => answer = t.to_string(),
                        }
                    }
                } else if let Some(tool) = parse_item_tool(item) {
                    if started_tools.insert(tool.id.clone()) { sink.on_tool_start(&tool); }
                    if finished_tools.insert(tool.id.clone()) { sink.on_tool_done(&tool); }
                }
            }
            "thread/tokenUsage/updated" => {
                usage.add(&params["tokenUsage"]);
                context_usage = context_of(&params["tokenUsage"]).or(context_usage);
            }
            "turn/completed" => {
                match params["turn"]["status"].as_str().unwrap_or("") {
                    "interrupted" if !stop.timed_out => stop.cancelled = true,
                    "failed" => {
                        let why = first_str(&params["turn"]["error"], &["message"]).map(str::to_string);
                        err = why.or(err).or_else(|| Some("codex 回合执行失败".into()));
                    }
                    _ => err = None,
                }
                break;
            }
            "error" if params["willRetry"] != true => err = first_str(&params["error"], &["message"]).map(str::to_string),
            _ => {}
        }
    }
    open.settle(steers, STEER_ANSWER_TIMEOUT);
    if let Some(e) = err.filter(|_| !stop.stopped()) { return Err(e); }
    if answer.is_empty() {
        answer = streamed.trim().to_string();
    } else if streamed.trim().is_empty() {
        sink.on_text(&answer);
    }
    if !asked.is_empty() && !stop.stopped() {
        let list = sink.questions(&asked).unwrap_or_else(|| asked_text.join("\n\n"));
        let tail = if answer.is_empty() { list } else { format!("\n\n{list}") };
        sink.on_text(&tail);
        answer.push_str(&tail);
    }
    Ok(CodexTurnResult { thread_id: tid.to_string(), full_text: answer, cancelled: stop.cancelled, timed_out: stop.timed_out, usage: usage.sum, context_usage })
}

#[cfg(test)]
fn shutdown_all() {
    STANDARD.shutdown();
    PUSH_LOCKED.shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner())
    }

    #[derive(Default)]
    struct Sink {
        thinking: String,
        text: String,
        tools: Vec<(String, bool)>,
    }
    impl CodexEventSink for Sink {
        fn on_thinking(&mut self, d: &str) { self.thinking.push_str(d); }
        fn on_text(&mut self, d: &str) { self.text.push_str(d); }
        fn on_tool_start(&mut self, _t: &CodexToolEvent) {}
        fn on_tool_done(&mut self, t: &CodexToolEvent) { self.tools.push((t.name.clone(), t.ok)); }
    }

    #[test]
    fn codex_app_server_reuses_single_process_across_turns() {
        let _g = test_guard();
        shutdown_all();
        let dir = crate::base::util::test_root();
        let r = dir.path();
        let cnt = r.join("codex-boots.log");
        let script = format!(
            r#"#!/usr/bin/env python3
import sys, json
if len(sys.argv) < 2 or sys.argv[1] != "app-server":
    sys.exit(2)
with open({cnt:?}, "a") as f:
    f.write("boot\n")
turn = 0
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    mid = req.get("id")
    m = req.get("method")
    p = req.get("params") or {{}}
    def send(obj):
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()
    if m == "initialize":
        send({{"id":mid,"result":{{"userAgent":"mock"}}}})
    elif m == "thread/start":
        send({{"id":mid,"result":{{"thread":{{"id":"th-1"}}}}}})
    elif m == "thread/resume":
        send({{"id":mid,"result":{{"thread":{{"id":p["threadId"]}}}}}})
    elif m == "turn/start":
        turn += 1
        tid = p["threadId"]
        turn_id = f"turn-{{turn}}"
        send({{"id":mid,"result":{{"turn":{{"id":turn_id,"status":"inProgress"}}}}}})
        send({{"method":"item/reasoning/summaryTextDelta","params":{{"threadId":tid,"turnId":turn_id,"delta":"think..."}}}})
        send({{"method":"item/started","params":{{"threadId":tid,"item":{{"id":"cmd-1","type":"commandExecution","command":"ls","status":"inProgress"}}}}}})
        send({{"method":"item/completed","params":{{"threadId":tid,"item":{{"id":"cmd-1","type":"commandExecution","command":"ls","status":"completed","exitCode":0,"aggregatedOutput":"ok"}}}}}})
        send({{"method":"item/agentMessage/delta","params":{{"threadId":tid,"turnId":turn_id,"delta":f"codex-{{turn}}"}}}})
        send({{"method":"thread/tokenUsage/updated","params":{{"threadId":tid,"turnId":turn_id,"tokenUsage":{{"last":{{"inputTokens":50,"outputTokens":10,"cachedInputTokens":20,"cacheWriteInputTokens":0}}}}}}}})
        send({{"method":"turn/completed","params":{{"threadId":tid,"turn":{{"id":turn_id,"status":"completed"}}}}}})
"#,
            cnt = cnt.to_string_lossy()
        );
        let bin = crate::base::testkit::write_exec_script(r, "mock-codex-app.py", &script);

        let mut s1 = Sink::default();
        let r1 = execute_turn(
            r,
            &bin,
            &CodexTurnRequest {
                profile: Profile::Standard,
                cwd: r.to_path_buf(),
                design_only: false,
                resume_thread_id: None,
                model: Some("gpt-5.4".into()),
                effort: Some("medium".into()),
                mcp: None,
                prompt: "t1".into(),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
                raw_log_path: None,
            },
            &mut (),
            &mut s1,
        )
        .unwrap();
        assert_eq!(r1.thread_id, "th-1");
        assert_eq!(r1.full_text, "codex-1");
        assert_eq!(s1.thinking, "think...");
        assert_eq!(s1.tools, vec![("run_command".into(), true)]);
        assert_eq!((r1.usage.input_tokens, r1.usage.output_tokens, r1.usage.cache_read_tokens), (30, 10, 20));

        let mut s2 = Sink::default();
        let r2 = execute_turn(
            r,
            &bin,
            &CodexTurnRequest {
                profile: Profile::Standard,
                cwd: r.to_path_buf(),
                design_only: false,
                resume_thread_id: Some("th-1".into()),
                model: Some("gpt-5.4".into()),
                effort: Some("medium".into()),
                mcp: None,
                prompt: "t2".into(),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
                raw_log_path: None,
            },
            &mut (),
            &mut s2,
        )
        .unwrap();
        assert_eq!(r2.full_text, "codex-2");
        assert_eq!(fs::read_to_string(&cnt).unwrap().lines().count(), 1, "must reuse warm codex app-server");
        shutdown_all();
    }

    fn request(root: &Path, resume: Option<&str>) -> CodexTurnRequest<'static> {
        CodexTurnRequest {
            profile: Profile::Standard,
            cwd: root.to_path_buf(),
            design_only: true,
            resume_thread_id: resume.map(str::to_string),
            model: None,
            effort: None,
            mcp: None,
            prompt: "go".into(),
            cancel: None,
            timeout: Some(Duration::from_secs(10)),
            raw_log_path: None,
        }
    }

    /// Logs every incoming line; `on_turn` is the python that answers `turn/start`.
    fn mock(dir: &Path, on_turn: &str) -> (PathBuf, PathBuf) {
        let log = dir.join("rpc.log");
        let script = format!(r#"#!/usr/bin/env python3
import sys, json, time
def send(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def note(m, **p): send({{"method": m, "params": dict(p, threadId="th-1")}})
for line in sys.stdin:
    open({log:?}, "a").write(line)
    r = json.loads(line); mid = r.get("id"); m = r.get("method")
    if m == "thread/resume": send({{"id": mid, "error": {{"code": -32600, "message": "no rollout found"}}}})
    elif m == "thread/start": send({{"id": mid, "result": {{"thread": {{"id": "th-1"}}}}}})
    elif m == "turn/start":
        send({{"id": mid, "result": {{"turn": {{"id": "t2"}}}}}})
{on_turn}
    elif m and mid is not None: send({{"id": mid, "result": {{}}}})
"#, log = log.to_string_lossy());
        (crate::base::testkit::write_exec_script(dir, "mock-codex.py", &script), log)
    }

    #[test]
    fn a_turn_ignores_late_messages_sums_its_calls_declines_approvals_and_frees_the_thread() {
        let _g = test_guard();
        shutdown_all();
        let dir = crate::base::util::test_root();
        let (bin, log) = mock(dir.path(), r#"
        send({"id": 900, "method": "item/commandExecution/requestApproval", "params": {"threadId": "th-1"}})
        note("item/agentMessage/delta", turnId="t1", delta="OLD")
        note("thread/tokenUsage/updated", turnId="t1", tokenUsage={"total": {"totalTokens": 9}, "last": {"inputTokens": 9, "outputTokens": 9}})
        for total in (105, 105, 210):
            note("thread/tokenUsage/updated", turnId="t2", tokenUsage={"total": {"totalTokens": total}, "last": {"inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 5}, "modelContextWindow": 200})
        note("error", turnId="t2", willRetry=True, error={"message": "reconnecting"})
        note("item/agentMessage/delta", turnId="t2", delta="new")
        note("turn/completed", turn={"id": "t1", "status": "interrupted"})
        note("turn/completed", turn={"id": "t2", "status": "completed"})
"#);
        let mut sink = Sink::default();
        let res = execute_turn(dir.path(), &bin, &request(dir.path(), None), &mut (), &mut sink).unwrap();
        assert_eq!((res.full_text.as_str(), sink.text.as_str(), res.cancelled), ("new", "new", false));
        assert_eq!((res.usage.input_tokens, res.usage.cache_read_tokens, res.usage.output_tokens, res.usage.calls), (120, 80, 10, 1));
        assert_eq!(res.context_usage, Some(ContextUsage { total_tokens: 105, max_tokens: 200, percentage: 52, auto_compact_threshold: None }), "the last call, not the sum");
        // The process stays, a turn that resumes nothing gets a thread of its own all the same.
        execute_turn(dir.path(), &bin, &request(dir.path(), None), &mut (), &mut Sink::default()).unwrap();
        let sent = fs::read_to_string(&log).unwrap();
        assert!(sent.contains(r#""decision":"decline""#) && !sent.contains("accept"), "{sent}");
        assert!(sent.matches(r#""thread/start""#).count() == 2 && !sent.contains("thread/resume"), "{sent}");
        assert!(sent.contains("thread/unsubscribe"), "a loaded thread ignores the MCP config of the next resume: {sent}");
        shutdown_all();
    }

    #[derive(Default)]
    struct Sent { texts: Vec<&'static str>, delivered: Vec<String>, refused: Vec<String> }
    impl Steers for Sent {
        fn waiting(&mut self) -> Vec<(String, String)> { std::mem::take(&mut self.texts).into_iter().map(|t| (t.to_string(), t.to_string())).collect() }
        fn delivered(&mut self, id: &str, _answered: Option<&str>) { self.delivered.push(id.into()); }
        fn refused(&mut self, id: &str) { self.refused.push(id.into()); }
    }

    #[test]
    fn messages_join_the_running_turn_unless_codex_refuses_them() {
        let _g = test_guard();
        shutdown_all();
        let dir = crate::base::util::test_root();
        let (bin, log) = mock(dir.path(), r#"
        steers = [json.loads(sys.stdin.readline()) for _ in range(2)]
        open(LOG, "a").write("".join(json.dumps(s) + "\n" for s in steers))
        send({"id": steers[1]["id"], "error": {"code": -32600, "message": "cannot steer"}})
        note("item/completed", turnId="t2", item={"type": "agentMessage", "id": "m1", "text": "with more"})
        note("turn/completed", turn={"id": "t2", "status": "completed"})
        time.sleep(0.2)
        send({"id": steers[0]["id"], "result": {"turnId": "t2"}})
"#.replace("LOG", &format!("{:?}", dir.path().join("rpc.log").to_string_lossy())).as_str());
        let mut sent = Sent { texts: vec!["more", "no"], ..Default::default() };
        let res = execute_turn(dir.path(), &bin, &request(dir.path(), None), &mut sent, &mut Sink::default()).unwrap();
        assert_eq!((res.full_text.as_str(), sent.delivered, sent.refused), ("with more", vec!["more".to_string()], vec!["no".to_string()]));
        let rpc = fs::read_to_string(&log).unwrap();
        let steer: Value = rpc.lines().filter_map(|l| serde_json::from_str(l).ok()).find(|d: &Value| d["method"] == "turn/steer").unwrap();
        assert_eq!(steer["params"], json!({"threadId": "th-1", "expectedTurnId": "t2", "input": [{"type": "text", "text": "more"}]}));
        shutdown_all();
    }

    /// What `codex app-server` 0.179.0 sends for its question tool.
    #[test]
    fn questions_are_kept_and_end_the_reply() {
        struct Chat(Sink);
        impl CodexEventSink for Chat {
            fn on_thinking(&mut self, d: &str) { self.0.on_thinking(d); }
            fn on_text(&mut self, d: &str) { self.0.on_text(d); }
            fn questions(&self, asked: &[Question]) -> Option<String> { crate::engines::runners::questions::choice_text(crate::base::i18n::Locale::En, asked) }
            fn on_tool_start(&mut self, t: &CodexToolEvent) { self.0.on_tool_start(t); }
            fn on_tool_done(&mut self, t: &CodexToolEvent) { self.0.on_tool_done(t); }
        }
        let _g = test_guard();
        shutdown_all();
        let dir = crate::base::util::test_root();
        let (bin, _) = mock(dir.path(), r#"
        ask = {"type": "agentMessage", "id": "call_1", "text": "Which name?\n- zap\n- bolt", "phase": "final_answer", "delivery": "async", "questions": [{"title": "Which name?", "options": ["zap", "bolt"]}]}
        note("item/started", turnId="t2", item=ask)
        note("item/completed", turnId="t2", item=ask)
        note("item/agentMessage/delta", turnId="t2", itemId="m1", delta="Both are short.")
        note("item/completed", turnId="t2", item={"type": "agentMessage", "id": "m1", "text": "Both are short.", "questions": None})
        note("turn/completed", turn={"id": "t2", "status": "completed"})
"#);
        let mut plain = Sink::default();
        let res = execute_turn(dir.path(), &bin, &request(dir.path(), None), &mut (), &mut plain).unwrap();
        assert_eq!(res.full_text, "Both are short.\n\nWhich name?\n- zap\n- bolt");
        assert_eq!(plain.text, res.full_text);

        let mut chat = Chat(Sink::default());
        let res = execute_turn(dir.path(), &bin, &request(dir.path(), None), &mut (), &mut chat).unwrap();
        assert!(res.full_text.starts_with("Both are short.\n\nWhich name?\n\n1. zap\n2. bolt\n\n```zeno-choice\n{") && res.full_text.ends_with("}\n```"), "{}", res.full_text);
        assert_eq!(chat.0.text, res.full_text);
        shutdown_all();
    }

    #[test]
    fn a_thread_that_cannot_be_resumed_falls_back_instead_of_starting_empty() {
        let _g = test_guard();
        shutdown_all();
        let dir = crate::base::util::test_root();
        let (bin, log) = mock(dir.path(), "        pass");
        let err = execute_turn(dir.path(), &bin, &request(dir.path(), Some("gone")), &mut (), &mut Sink::default()).unwrap_err();
        assert!(matches!(&err, CodexAppError::Unavailable(m) if m.contains("no rollout found")), "{err:?}");
        let sent = fs::read_to_string(&log).unwrap();
        assert!(!sent.contains("thread/start") && !sent.contains("turn/start"), "{sent}");
        shutdown_all();
    }

    #[test]
    fn a_stopped_turn_that_does_not_end_takes_the_process_down() {
        let _g = test_guard();
        shutdown_all();
        let dir = crate::base::util::test_root();
        let (bin, _) = mock(dir.path(), "        pass");
        let mut req = request(dir.path(), None);
        req.cancel = Some(&|| true);
        let res = execute_turn(dir.path(), &bin, &req, &mut (), &mut Sink::default()).unwrap();
        assert!(res.cancelled);
        assert!(STANDARD.running().is_none(), "the stuck turn must not go on in the background");
        shutdown_all();
    }
}
