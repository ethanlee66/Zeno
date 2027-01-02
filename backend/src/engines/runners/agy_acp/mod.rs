//! Turns on the resident Antigravity ACP server (`agy acp`): no ~7 s auth / model handshake per turn, and live
//! `agent_thought_chunk`, `agent_message_chunk` and `tool_call` updates.
use super::{
    questions::Question,
    resident::{
        self, Profile, TurnStop,
        rpc::{Launch, Lease, Protocol, RpcClient, RpcError, Slot, unsupported},
    },
    trim_opt,
};
use crate::{
    base::{events, prompts, runtime, usage::{ContextUsage, TokenUsage}, util::{self, first_str, first_text, s}},
    engines::brain::providers,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const INIT_TIMEOUT: Duration = Duration::from_secs(20);
const WARM_TIMEOUT: Duration = Duration::from_secs(30);
const SESSION_OP_TIMEOUT: Duration = Duration::from_secs(30);
const CONFIG_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_WARM_SESSIONS: usize = 24;
/// `agy`'s own tool for questions with options.
const ASK_TOOL: &str = "ask_question";

static PROTOCOL: Protocol = Protocol {
    label: "agy acp",
    jsonrpc: true,
    stream_of: |params| first_str(params, &["sessionId"]),
    answer,
};

/// Only full-access turns run here, so a permission question is answered with yes, as `--dangerously-skip-permissions`
/// does; without an answer the turn would hang.
fn answer(method: &str, params: &Value) -> Value {
    if method != "session/request_permission" { return unsupported(method); }
    let options = params["options"].as_array().map(Vec::as_slice).unwrap_or_default();
    let allow = options.iter().find(|o| s(&o["kind"]).contains("allow") || s(&o["optionId"]).contains("allow"));
    match allow {
        Some(o) => json!({ "result": { "outcome": { "outcome": "selected", "optionId": o["optionId"] } } }),
        None => json!({ "result": { "outcome": { "outcome": "cancelled" } } }),
    }
}

/// Idle sessions the process still holds in memory, oldest first, each with the MCP setup it was opened with.
#[derive(Default)]
struct WarmSessions(Mutex<VecDeque<(String, String)>>);

impl WarmSessions {
    fn take(&self, sid: &str) -> Option<String> {
        let mut warm = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let at = warm.iter().position(|(id, _)| id == sid)?;
        warm.remove(at).map(|(_, setup)| setup)
    }

    /// Returns the session that has to make room.
    fn put(&self, sid: &str, setup: String) -> Option<String> {
        let mut warm = self.0.lock().unwrap_or_else(|e| e.into_inner());
        warm.push_back((sid.to_string(), setup));
        if warm.len() > MAX_WARM_SESSIONS { warm.pop_front().map(|(id, _)| id) } else { None }
    }
}

type Client = RpcClient<WarmSessions>;

static STANDARD: Slot<WarmSessions> = Slot::new();
static PUSH_LOCKED: Slot<WarmSessions> = Slot::new();

#[derive(Clone, Debug)]
pub struct AcpMcpServer {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Prefix of [`AcpMcpServer::unique_name`]; the rest is hex.
const SERVER_PREFIX: &str = "zeno_s";
const SERVER_HASH_CHARS: usize = 10;

/// `agy` finds an MCP server by its name in the whole process, not in the conversation: with one name for all, a call
/// can reach the server of another conversation. It also keeps a server's old setup in a conversation that goes on under
/// the same name. So each setup has a name of its own; an unchanged one keeps it from turn to turn.
fn is_own_server(name: &str) -> bool {
    name.strip_prefix(SERVER_PREFIX).is_some_and(|h| h.len() == SERVER_HASH_CHARS && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// `agy` keeps the tool descriptions of every server name in a folder and never removes one. It writes them anew when
/// the server starts.
fn sweep_tool_descriptions(gemini_dir: &Path) {
    const KEEP: Duration = Duration::from_secs(3 * 24 * 3600);
    for entry in fs::read_dir(gemini_dir.join("antigravity-cli/mcp")).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > KEEP));
        if old && is_own_server(&entry.file_name().to_string_lossy()) { let _ = fs::remove_dir_all(entry.path()); }
    }
}

impl AcpMcpServer {
    fn unique_name(&self) -> String {
        format!("{SERVER_PREFIX}{}", util::sha256(json!([self.command, self.args, self.env]).to_string(), SERVER_HASH_CHARS))
    }

    fn to_json(&self) -> Value {
        let env_list: Vec<Value> = self
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .chain([(crate::data::mcp_binding::ENV_UNBOUND, "0")])
            .map(|(k, v)| json!({"name": k, "value": v}))
            .collect();
        json!({
            "name": self.unique_name(),
            "command": self.command,
            "args": self.args,
            "env": env_list,
        })
    }
}

#[derive(Clone, Debug)]
pub struct AcpImage {
    pub path: PathBuf,
    pub mime: String,
}

pub struct AcpTurnRequest<'a> {
    pub profile: Profile,
    pub cwd: PathBuf,
    pub additional_dirs: Vec<PathBuf>,
    pub mcp_servers: Vec<AcpMcpServer>,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub prompt: String,
    pub images: Vec<AcpImage>,
    pub cancel: Option<&'a (dyn Fn() -> bool + Sync)>,
    pub timeout: Option<Duration>,
    pub raw_log_path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct AcpToolEvent {
    pub id: String,
    pub raw_name: String,
    pub server_name: Option<String>,
    pub mcp_tool_name: Option<String>,
    pub args: Value,
    pub ok: bool,
    pub summary: String,
}

pub trait AcpEventSink {
    fn on_thinking(&mut self, delta: &str);
    fn on_message_break(&mut self) {}
    fn on_text(&mut self, delta: &str);
    /// The reply text for questions asked with `ask_question`; `None` keeps the plain list `agy` writes.
    fn questions(&self, _asked: &[Question]) -> Option<String> { None }
    fn on_tool_start(&mut self, tool: &AcpToolEvent);
    fn on_tool_done(&mut self, tool: &AcpToolEvent);
}

#[derive(Clone, Debug, Default)]
pub struct AcpTurnResult {
    pub session_id: String,
    pub resolved_model: Option<String>,
    pub full_text: String,
    pub cancelled: bool,
    pub timed_out: bool,
    pub usage: TokenUsage,
    pub context_usage: Option<ContextUsage>,
}

#[derive(Clone, Debug)]
pub enum AcpError {
    /// Nothing ran yet: the caller falls back to `stream-json`.
    Unavailable(String),
    /// The turn started and failed (carries the established `session_id` so retries can resume).
    Turn { message: String, session_id: String },
}

fn lease(root: &Path, binary: &Path, profile: Profile) -> Result<Lease<WarmSessions>, String> {
    let slot = match profile {
        Profile::Standard => &STANDARD,
        Profile::PushLocked => &PUSH_LOCKED,
    };
    let args = [
        "acp", "--gemini-dir", &util::expand("~/.gemini").to_string_lossy(),
        "--app-data-dir", "antigravity-cli", "--dangerously-skip-permissions",
    ].map(str::to_string).to_vec();
    let mut launch = Launch::new(root, binary, args, profile);
    launch.env(crate::data::mcp_binding::ENV_UNBOUND, "1");
    slot.lease(&PROTOCOL, launch, |client| {
        sweep_tool_descriptions(&util::expand("~/.gemini"));
        initialize(client)
    })
}

fn initialize(client: &Client) -> Result<(), RpcError> {
    client.call(
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": { "name": "zeno", "version": env!("CARGO_PKG_VERSION") }
        }),
        INIT_TIMEOUT,
    )?;
    // Loads the login and the model catalog without creating a conversation.
    client.call("session/list", json!({}), WARM_TIMEOUT).map(|_| ())
}

fn close_session(client: &Client, sid: &str) {
    let _ = client.call("session/close", json!({ "sessionId": sid }), CLOSE_TIMEOUT);
}

/// Starts the processes for task sessions / Ask Zeno when `agy` is configured for them.
pub(super) fn warm(root: &Path) {
    let root = root.to_path_buf();
    let _ = thread::Builder::new().name("agy-acp-warm".into()).spawn(move || {
        let Ok(bin) = providers::agy::find_binary(&root) else { return };
        let cfg = runtime::config(&root);
        let tasks = s(&cfg["task_runner"]["active"]) == "agy";
        let chat = crate::engines::brain::load(&root, &cfg).is_ok_and(|(_, b)| {
            b.mode == "local_cli" && b.provider == "agy" && b.chat_permission_mode == crate::data::records::chat::ChatPermissionMode::FullAccess
        });
        thread::scope(|scope| {
            for profile in [tasks.then_some(Profile::PushLocked), chat.then_some(Profile::Standard)].into_iter().flatten() {
                let (root, bin) = (&root, &bin);
                scope.spawn(move || {
                    if let Err(e) = lease(root, bin, profile) {
                        events::eprint("warn", &format!("agy acp warm-up ({profile:?}) skipped: {e}"));
                    }
                });
            }
        });
    });
}

fn parse_acp_tool(upd: &Value) -> AcpToolEvent {
    let id = first_str(upd, &["toolCallId", "id"]).unwrap_or("acp-tool").to_string();
    let raw_name = first_str(upd, &["name", "title"]).unwrap_or("tool").to_string();
    let raw_args = upd
        .get("args")
        .or_else(|| upd.get("rawInput"))
        .cloned()
        .unwrap_or_else(|| json!({}));

    let (server_name, mcp_tool_name, args) = if raw_name == "call_mcp_tool" {
        let srv = first_str(&raw_args, &["ServerName", "server_name", "server"])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| if is_own_server(s) { crate::base::legacy::MCP_SERVER_KEY } else { s })
            .map(str::to_string);
        let tname = first_str(&raw_args, &["ToolName", "tool_name", "name"])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let inner = raw_args
            .get("Arguments")
            .or_else(|| raw_args.get("arguments"))
            .map(|v| match v {
                Value::String(txt) => serde_json::from_str::<Value>(txt).unwrap_or_else(|_| json!({})),
                Value::Object(_) => v.clone(),
                _ => json!({}),
            })
            .unwrap_or_else(|| json!({}));
        (srv, tname, inner)
    } else {
        (None, None, raw_args)
    };

    let status = s(&upd["status"]).to_ascii_lowercase();
    let ok = status == "completed" || status == "done" || status == "ok";
    let summary = extract_tool_summary(upd, &status, ok);
    AcpToolEvent { id, raw_name, server_name, mcp_tool_name, args, ok, summary }
}

fn parse_questions(args: &Value) -> Vec<Question> {
    args["questions"].as_array().into_iter().flatten().map(|q| Question {
        title: s(&q["question"]),
        options: q["options"].as_array().into_iter().flatten().map(s).collect(),
        multi: q["is_multi_select"] == true,
    }).collect()
}

fn extract_tool_summary(upd: &Value, status: &str, ok: bool) -> String {
    if let Some(err) = upd.get("error").filter(|v| !v.is_null()) {
        if let Some(m) = err.as_str().or_else(|| first_str(err, &["message"])) {
            return m.to_string();
        }
    }
    if let Some(out) = upd.get("rawOutput").filter(|v| !v.is_null()) {
        if let Some(s) = out.as_str() {
            return s.to_string();
        }
        if let Some(t) = first_str(out, &["output", "text", "content", "stdout", "error", "message"]) {
            return t.to_string();
        }
        if let Ok(ser) = serde_json::to_string(out) {
            return ser;
        }
    }
    if let Some(arr) = upd.get("content").and_then(Value::as_array) {
        let joined: Vec<&str> = arr
            .iter()
            .filter_map(|item| {
                item.get("content")
                    .and_then(|c| c.get("text"))
                    .and_then(Value::as_str)
                    .or_else(|| item.get("text").and_then(Value::as_str))
            })
            .collect();
        if !joined.is_empty() {
            return joined.join("\n");
        }
    }
    if !ok && !status.is_empty() {
        return format!("状态：{status}");
    }
    String::new()
}

fn parse_acp_usage(u: &Value) -> TokenUsage {
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    let input = n("inputTokens");
    let output = n("outputTokens");
    let cache_read = n("cachedReadTokens");
    let cache_write = n("cachedWriteTokens");
    let total = n("totalTokens");
    if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 && total == 0 {
        return TokenUsage::default();
    }
    // When the total equals input + output, the input already holds the cached tokens; the ledger counts them apart.
    let cached = if input + output == total { cache_read + cache_write } else { 0 };
    TokenUsage {
        input_tokens: input.saturating_sub(cached),
        output_tokens: output,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        cost_usd: None,
        metered: true,
        calls: 1,
    }
}

fn build_prompt_blocks(prompt: &str, images: &[AcpImage]) -> Result<Vec<Value>, String> {
    let mut blocks = Vec::with_capacity(images.len() + 1);
    for img in images {
        let bytes = fs::read(&img.path)
            .map_err(|e| format!("读取图片附件失败 {}: {e}", img.path.display()))?;
        let mime = if img.mime.trim().is_empty() { "image/png" } else { img.mime.trim() };
        blocks.push(json!({
            "type": "image",
            "data": B64.encode(bytes),
            "mimeType": mime,
        }));
    }
    blocks.push(json!({ "type": "text", "text": prompt }));
    Ok(blocks)
}

fn dedup_dirs(cwd: &Path, dirs: &[PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let cwd_str = cwd.to_string_lossy();
    for d in dirs {
        if !d.is_dir() {
            continue;
        }
        let ds = d.to_string_lossy().into_owned();
        if ds != cwd_str && !out.contains(&ds) {
            out.push(ds);
        }
    }
    out
}

/// Runs one complete turn on the resident `agy acp` server.
pub fn execute_turn(
    root: &Path,
    binary: &Path,
    req: &AcpTurnRequest<'_>,
    sink: &mut dyn AcpEventSink,
) -> Result<AcpTurnResult, AcpError> {
    let client = lease(root, binary, req.profile).map_err(AcpError::Unavailable)?;
    let server = req.mcp_servers.first().map(|m| prompts::tr(runtime::locale(root), "mcp.server", &[("name", &m.unique_name())])).unwrap_or_default();
    let prompt = build_prompt_blocks(&format!("{server}{}", req.prompt), &req.images).map_err(AcpError::Unavailable)?;
    let mcp: Vec<Value> = req.mcp_servers.iter().map(AcpMcpServer::to_json).collect();
    let setup = json!(mcp).to_string();
    let mut params = json!({ "cwd": req.cwd.to_string_lossy(), "mcpServers": mcp });
    let dirs = dedup_dirs(&req.cwd, &req.additional_dirs);
    if !dirs.is_empty() { params["additionalDirectories"] = json!(dirs); }
    let method = match trim_opt(req.resume_session_id.as_deref()) {
        Some(prev) => {
            // A session still in memory keeps its MCP setup.
            if client.ext.take(prev).is_some_and(|had| had != setup) { close_session(&client, prev); }
            // The other process would later go on from a copy that misses this turn.
            let other = match req.profile {
                Profile::Standard => PUSH_LOCKED.running(),
                Profile::PushLocked => STANDARD.running(),
            };
            if let Some(other) = other.filter(|o| o.ext.take(prev).is_some()) { close_session(&other, prev); }
            params["sessionId"] = json!(prev);
            "session/resume"
        }
        None => "session/new",
    };
    // A session that cannot be resumed is not replaced by an empty one: that would drop the conversation unnoticed.
    let opened = client.call(method, params, SESSION_OP_TIMEOUT).map_err(|e| {
        if matches!(e, RpcError::Lost(_)) { client.retire(); }
        AcpError::Unavailable(e.to_string())
    })?;
    let sid = first_str(&opened, &["sessionId"])
        .or(trim_opt(req.resume_session_id.as_deref()))
        .map(str::to_string)
        .ok_or_else(|| AcpError::Unavailable("agy acp 未返回 sessionId".into()))?;
    let resolved_model = select_model(root, binary, &client, &sid, req).or_else(|| first_str(&opened["models"], &["currentModelId"]).map(str::to_string));

    let stream = client.open_stream(&sid);
    let out = run_turn(&client, &sid, prompt, req, &stream, sink);
    client.close_stream(&sid);
    match out {
        Ok(mut res) => {
            if let Some(oldest) = client.ext.put(&sid, setup) { close_session(&client, &oldest); }
            res.resolved_model = resolved_model;
            Ok(res)
        }
        Err(message) => {
            client.retire();
            Err(AcpError::Turn { message, session_id: sid })
        }
    }
}

/// Applies the requested model and thinking level; returns the model when the server took it.
fn select_model(root: &Path, binary: &Path, client: &Client, sid: &str, req: &AcpTurnRequest<'_>) -> Option<String> {
    let (model, effort) = providers::agy::normalize_selection(req.model.as_deref().unwrap_or(""), req.effort.as_deref().unwrap_or(""));
    let set = |id: &str, value: &str| {
        client.call("session/set_config_option", json!({ "sessionId": sid, "configId": id, "value": value }), CONFIG_TIMEOUT).is_ok()
    };
    let taken = !model.is_empty() && set("model", &model);
    // The server refuses a level the model does not have and stays at the one before.
    let level = providers::agy::launch_effort(root, binary, &model, &effort);
    if !level.is_empty() { set("thought_level", &level); }
    taken.then_some(model)
}

fn run_turn(
    client: &Lease<WarmSessions>,
    sid: &str,
    prompt: Vec<Value>,
    req: &AcpTurnRequest<'_>,
    stream: &mpsc::Receiver<Value>,
    sink: &mut dyn AcpEventSink,
) -> Result<AcpTurnResult, String> {
    let mut raw_log = req.raw_log_path.as_ref().and_then(|p| {
        if let Some(parent) = p.parent() { let _ = fs::create_dir_all(parent); }
        OpenOptions::new().create(true).append(true).open(p).ok()
    });
    let mut full_text = String::new();
    let mut last_msg_id: Option<String> = None;
    let mut asked: Option<Vec<Question>> = None;
    let mut started_tools: HashSet<String> = HashSet::new();
    let mut finished_tools: HashSet<String> = HashSet::new();
    let mut usage = TokenUsage::default();
    let mut context_usage = None;

    let mut handle_update = |doc: Value| {
        if let Some(f) = raw_log.as_mut() { let _ = writeln!(f, "{doc}"); }
        let upd = &doc["params"]["update"];
        match s(&upd["sessionUpdate"]).as_str() {
            "agent_thought_chunk" => {
                if let Some(t) = first_text(&upd["content"], &["text"]) {
                    sink.on_thinking(t);
                }
            }
            "agent_message_chunk" => {
                if let Some(t) = first_text(&upd["content"], &["text"]) {
                    let mid = first_str(upd, &["messageId"]).map(str::to_string);
                    // `ask_question` ends the turn: `agy` lists the questions in a chunk without a message id.
                    let listed = asked.take().filter(|_| mid.is_none());
                    let own = listed.as_ref().and_then(|q| sink.questions(q));
                    let t = own.as_deref().unwrap_or(t);
                    if (listed.is_some() && !full_text.is_empty())
                        || matches!((&last_msg_id, &mid), (Some(prev), Some(cur)) if prev != cur)
                    {
                        sink.on_message_break();
                        if !full_text.is_empty() && !full_text.ends_with('\n') {
                            full_text.push_str("\n\n");
                        }
                    }
                    if mid.is_some() {
                        last_msg_id = mid;
                    }
                    full_text.push_str(t);
                    sink.on_text(t);
                }
            }
            "tool_call" | "tool_call_update" => {
                let tool = parse_acp_tool(upd);
                if tool.raw_name == ASK_TOOL && tool.args["questions"].is_array() { asked = Some(parse_questions(&tool.args)); }
                let status = s(&upd["status"]).to_ascii_lowercase();
                let terminal = matches!(status.as_str(), "completed" | "done" | "failed" | "error" | "cancelled");
                if started_tools.insert(tool.id.clone()) {
                    sink.on_tool_start(&tool);
                }
                if terminal && finished_tools.insert(tool.id.clone()) {
                    sink.on_tool_done(&tool);
                }
            }
            "usage_update" => {
                let n = |k: &str| upd[k].as_u64().unwrap_or(0);
                context_usage = ContextUsage::new(n("used"), n("size")).or(context_usage.take());
                let tu = &upd["_meta"]["antigravity"]["turnUsage"];
                if tu.is_object() {
                    let parsed = parse_acp_usage(tu);
                    if parsed.metered {
                        usage = parsed;
                    }
                }
            }
            _ => {}
        }
    };

    let (_, answer) = client.start("session/prompt", json!({ "sessionId": sid, "prompt": prompt })).map_err(|e| e.to_string())?;
    let mut stop = TurnStop::new(req.cancel, req.timeout);
    let response = loop {
        while let Ok(update) = stream.try_recv() { handle_update(update); }
        match answer.try_recv() {
            Ok(doc) => break Some(doc),
            Err(mpsc::TryRecvError::Disconnected) if !stop.stopped() => return Err("agy acp 进程在执行期间意外断开".into()),
            Err(mpsc::TryRecvError::Disconnected) => break None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if stop.due() {
            let _ = client.notify("session/cancel", json!({ "sessionId": sid }));
        } else if stop.waited().is_some_and(|w| client.end_if_stuck(w)) {
            break None;
        }
        if let Ok(update) = stream.recv_timeout(Duration::from_millis(40)) { handle_update(update); }
    };
    // Updates queued right before the response.
    let until = Instant::now() + Duration::from_millis(25);
    while Instant::now() < until
        && let Ok(update) = stream.recv_timeout(Duration::from_millis(5))
    {
        handle_update(update);
    }
    if let Some(doc) = response {
        if let Some(f) = raw_log.as_mut() { let _ = writeln!(f, "{doc}"); }
        if !doc["error"].is_null() && !stop.stopped() {
            return Err(first_str(&doc["error"], &["message"]).unwrap_or("agy acp 执行失败").to_string());
        }
        if s(&doc["result"]["stopReason"]).eq_ignore_ascii_case("cancelled") && !stop.timed_out { stop.cancelled = true; }
        let total = parse_acp_usage(&doc["result"]["usage"]);
        if total.metered { usage = total; }
    }
    Ok(AcpTurnResult {
        session_id: sid.to_string(),
        resolved_model: None,
        full_text: full_text.trim().to_string(),
        cancelled: stop.cancelled,
        timed_out: stop.timed_out,
        usage,
        context_usage,
    })
}

#[cfg(test)]
fn shutdown_all() {
    STANDARD.shutdown();
    PUSH_LOCKED.shutdown();
}

mod chat;
pub use chat::try_execute_chat_acp;

#[cfg(test)]
mod tests;
