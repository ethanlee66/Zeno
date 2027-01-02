//! One resident `claude` stream-json process per session: follow-ups skip the ~4 s cold start, thinking summaries
//! arrive live, model/effort changes hot-switch via `control_request`, `--permission-prompt-tool stdio`
//! approvals resolve in-process without an MCP hop, and a stop is a `control_request` interrupt.
//! Idle processes end after [`IDLE_TTL`].
use super::resident::{ChildIo, Steers, TurnStop, read_lines};
use crate::{base::{runtime, util::{self, s}}, data::chat_runs::{STEER_IDLE_CLOSE, not_a_command}, engines::brain::providers};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard, Once, atomic::{AtomicU64, Ordering}, mpsc},
    thread,
    time::{Duration, Instant},
};

const MAX_WARM_SESSIONS: usize = 8;
const IDLE_TTL: Duration = Duration::from_secs(15 * 60);
const REAP_EVERY: Duration = Duration::from_secs(60);
const INTERRUPT_GRACE: Duration = Duration::from_secs(2);
const CONTROL_RPC_TIMEOUT: Duration = Duration::from_secs(5);

static CONTROL_SEQ: AtomicU64 = AtomicU64::new(1);

/// Runtime parameters that can be hot-switched on an existing warm `claude` process via `control_request`
/// (`set_model`, `apply_flag_settings`) without paying a cold start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotControls {
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Handles an incoming `control_request` (`subtype: "can_use_tool"`) from `--permission-prompt-tool stdio`.
/// Args: `(tool_name, input, tool_use_id)` → Claude decision JSON (`{"behavior":"allow"|"deny", ...}`).
pub type PermissionHandler = Arc<dyn Fn(&str, &Value, &str) -> Value + Send + Sync>;

/// Invoked when `control_cancel_request` cancels a pending `can_use_tool` approval (arg: `tool_use_id`).
pub type PermissionCancelHandler = Arc<dyn Fn(&str) + Send + Sync>;

pub struct ClaudeTurnRequest<'a> {
    pub session_key: String,
    pub binary: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub strip_env: &'static [&'static str],
    /// Temporary files (e.g. per-session `--mcp-config`) kept alive for the lifetime of the pooled process.
    pub owned_files: Vec<PathBuf>,
    /// Private files materialized atomically inside `checkout` (under the file refcount lock) before spawning.
    pub write_files: Vec<(PathBuf, String)>,
    /// Stable content fingerprint of `--mcp-config` JSON (so random temp paths don't bust process reuse).
    pub mcp_fingerprint: Option<String>,
    /// Optional hot-switchable controls; when set, `--model` / `--effort` are excluded from the static process
    /// fingerprint and applied via `control_request` on warm reuse (falling back to respawn on error).
    pub hot_controls: Option<HotControls>,
    /// Optional in-process handler for `--permission-prompt-tool stdio` (`can_use_tool` control requests).
    pub permission_handler: Option<PermissionHandler>,
    /// Optional cancellation hook paired with `permission_handler` for `control_cancel_request`.
    pub permission_cancel: Option<PermissionCancelHandler>,
    /// Query `get_context_usage` right after the turn completes (best-effort, ignored on error/timeout).
    pub fetch_context_usage: bool,
    /// One NDJSON user message line (`{"type":"user",...}\n`).
    pub stdin_line: String,
    pub cancel: Option<&'a (dyn Fn() -> bool + Sync)>,
    pub timeout: Option<Duration>,
}

pub struct ClaudeTurnOutput {
    pub stdout: String,
    pub stderr: String,
    pub saw_result: bool,
    pub exit_code: i32,
    /// Where the last answer starts in `stdout`: a message taken after a `result` gets an answer of its own.
    pub answer_from: usize,
    pub context_usage: Option<providers::ContextUsage>,
}

#[derive(PartialEq, Eq)]
struct Fingerprint {
    binary: PathBuf,
    /// Canonical path of `binary`: when the user upgrades `claude`, a symlink update invalidates old warm workers.
    binary_real: Option<PathBuf>,
    cwd: PathBuf,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    /// Kept by the process from its start, so a proxy switched on or off needs a new one.
    proxy: BTreeMap<String, String>,
    mcp_fingerprint: Option<String>,
}

impl Fingerprint {
    fn of(req: &ClaudeTurnRequest<'_>, child_env: &BTreeMap<String, String>) -> Self {
        Self {
            binary: req.binary.clone(),
            binary_real: fs::canonicalize(&req.binary).ok(),
            cwd: req.cwd.clone(),
            args: strip_ephemeral_flags(&req.args, req.hot_controls.is_some()),
            env: req.env.clone(),
            proxy: runtime::proxy_vars(child_env),
            mcp_fingerprint: req.mcp_fingerprint.clone(),
        }
    }
}

struct WorkerState {
    alive: bool,
    turn_tx: Option<mpsc::Sender<String>>,
    last_used: Instant,
    busy: bool,
    active_controls: HotControls,
    /// True once this process has echoed a `{"type":"user","isReplay":true}` line, proving turn UUID correlation works.
    supports_replay: bool,
}

struct ClaudeWorker {
    fp: Fingerprint,
    io: Arc<ChildIo>,
    state: Mutex<WorkerState>,
    owned_files: Vec<PathBuf>,
}

impl ClaudeWorker {
    fn spawn(req: &ClaudeTurnRequest<'_>, env: BTreeMap<String, String>, fp: Fingerprint) -> Result<Arc<Self>, String> {
        let mut cmd = crate::base::platform::command(&req.binary.to_string_lossy(), runtime::env_get(&env, "PATH"));
        cmd.args(req.args.iter().skip(1)).current_dir(&req.cwd).env_clear().envs(env);
        let (io, stdout) = ChildIo::spawn(cmd, "claude")?;
        let worker = Arc::new(Self {
            fp,
            io,
            state: Mutex::new(WorkerState {
                alive: true,
                turn_tx: None,
                last_used: Instant::now(),
                busy: true,
                active_controls: req.hot_controls.clone().unwrap_or_default(),
                supports_replay: false,
            }),
            owned_files: req.owned_files.clone(),
        });
        let (on_line, on_end) = (Arc::clone(&worker), Arc::clone(&worker));
        let reading = read_lines(stdout, "claude reader".into(), move |line| {
            let tx = on_line.state().turn_tx.clone();
            if let Some(tx) = tx {
                let _ = tx.send(line.to_string());
            } else {
                deny_idle_control_request(&on_line.io, line);
            }
        }, move || {
            let mut st = on_end.state();
            st.alive = false;
            st.turn_tx = None;
        });
        if let Err(e) = reading {
            worker.shutdown();
            return Err(e);
        }
        Ok(worker)
    }

    fn state(&self) -> MutexGuard<'_, WorkerState> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }

    fn send_interrupt(&self) {
        let id = format!("zeno_int_{}", CONTROL_SEQ.fetch_add(1, Ordering::Relaxed));
        let msg = json!({ "type": "control_request", "request_id": id, "request": { "subtype": "interrupt" } });
        let _ = self.io.write_line(&msg.to_string());
    }

    /// Sends one `control_request` and awaits its matching `control_response` (`subtype == "success"`), returning its `response` payload.
    fn send_control(&self, request: Value, timeout: Duration) -> Result<Value, String> {
        let req_id = format!("zeno_ctl_{}", CONTROL_SEQ.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = mpsc::channel::<String>();
        {
            let mut st = self.state();
            if !st.alive { return Err("claude worker is not alive".into()); }
            st.turn_tx = Some(tx);
        }
        let msg = json!({ "type": "control_request", "request_id": req_id, "request": request });
        let write_res = self.io.write_line(&msg.to_string());
        let deadline = Instant::now() + timeout;
        let outcome = if let Err(e) = write_res {
            Err(format!("write control_request failed: {e}"))
        } else {
            loop {
                let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                    break Err("control_request timed out".into());
                };
                match rx.recv_timeout(rem.min(Duration::from_millis(50))) {
                    Ok(line) => {
                        let Ok(doc) = serde_json::from_str::<Value>(line.trim()) else { continue };
                        if doc["type"] == "control_request" {
                            deny_idle_control_request(&self.io, &line);
                            continue;
                        }
                        if doc["type"] != "control_response" { continue; }
                        let resp = &doc["response"];
                        if resp["request_id"].as_str() != Some(req_id.as_str()) { continue; }
                        if resp["subtype"] == "success" {
                            break Ok(resp["response"].clone());
                        }
                        break Err(format!("control_request rejected: {}", s(&resp["error"])));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Err("claude worker disconnected".into()),
                }
            }
        };
        self.state().turn_tx = None;
        outcome
    }

    fn query_context_usage(&self) -> Option<providers::ContextUsage> {
        let resp = self.send_control(json!({ "subtype": "get_context_usage", "detail": "summary" }), Duration::from_secs(2)).ok()?;
        let max_tokens = resp["maxTokens"].as_u64().filter(|&m| m > 0)?;
        let total_tokens = resp["totalTokens"].as_u64().unwrap_or(0);
        let percentage = resp["percentage"].as_u64()
            .unwrap_or_else(|| ((total_tokens.saturating_mul(100)) / max_tokens).min(100))
            .min(100) as u8;
        let auto_compact_threshold = resp["autoCompactThreshold"].as_u64().filter(|&t| t > 0);
        Some(providers::ContextUsage { total_tokens, max_tokens, percentage, auto_compact_threshold })
    }

    fn apply_hot_controls(&self, target: &HotControls) -> Result<(), String> {
        let current = self.state().active_controls.clone();
        if current == *target { return Ok(()); }
        if target.model != current.model {
            let Some(model) = target.model.as_deref().filter(|m| !m.trim().is_empty()) else {
                return Err("clearing model requires respawn".into());
            };
            self.send_control(json!({ "subtype": "set_model", "model": model }), CONTROL_RPC_TIMEOUT)?;
        }
        if target.effort != current.effort {
            let Some(effort) = target.effort.as_deref().filter(|e| !e.trim().is_empty()) else {
                return Err("clearing effort requires respawn".into());
            };
            self.send_control(json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } }), CONTROL_RPC_TIMEOUT)?;
        }
        self.state().active_controls = target.clone();
        Ok(())
    }

    fn shutdown(&self) {
        self.io.shutdown();
        release_files(&self.owned_files);
    }
}

static FILE_REFS: LazyLock<Mutex<HashMap<PathBuf, usize>>> = LazyLock::new(Mutex::default);

/// Atomically increments refcounts for `owned_files` and writes `write_files` under `FILE_REFS`, preventing a
/// concurrent idle reap from deleting a shared deterministic config path right before `spawn`.
fn retain_and_write_files(owned: &[PathBuf], writes: &[(PathBuf, String)]) -> Result<(), String> {
    let mut refs = FILE_REFS.lock().unwrap_or_else(|e| e.into_inner());
    for (p, content) in writes {
        if let Err(e) = fs::write(p, content) {
            return Err(format!("写入 claude 临时配置失败：{e}"));
        }
        #[cfg(unix)]
        if let Ok(f) = fs::File::open(p) {
            let _ = crate::base::platform::set_file_private(&f);
        }
        runtime::register_cleanup_file(p);
    }
    for p in owned {
        *refs.entry(p.clone()).or_insert(0) += 1;
    }
    Ok(())
}

fn release_files(files: &[PathBuf]) {
    if files.is_empty() { return; }
    let mut refs = FILE_REFS.lock().unwrap_or_else(|e| e.into_inner());
    for p in files {
        let remove = match refs.get_mut(p) {
            Some(n) if *n > 1 => { *n -= 1; false }
            Some(_) => { refs.remove(p); true }
            None => true,
        };
        if remove {
            runtime::unregister_cleanup_file(p);
            let _ = fs::remove_file(p);
        }
    }
}

fn drop_unretained_files(files: &[PathBuf]) {
    for p in files {
        runtime::unregister_cleanup_file(p);
        let _ = fs::remove_file(p);
    }
}

fn strip_ephemeral_flags(args: &[String], strip_hot_controls: bool) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut skip_next = false;
    for a in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        let ephemeral = a == "--resume" || a == "--mcp-config"
            || (strip_hot_controls && matches!(a.as_str(), "--model" | "--effort"));
        if ephemeral {
            skip_next = true;
            continue;
        }
        let ephemeral_eq = a.starts_with("--resume=") || a.starts_with("--mcp-config=")
            || (strip_hot_controls && (a.starts_with("--model=") || a.starts_with("--effort=")));
        if ephemeral_eq {
            continue;
        }
        out.push(a.clone());
    }
    out
}

fn is_uuid(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() == 36
        && b[8] == b'-' && b[13] == b'-' && b[18] == b'-' && b[23] == b'-'
        && b.iter().enumerate().all(|(i, c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
}

/// Ensures the outgoing `{"type":"user",...}` line carries a UUID when `--replay-user-messages` is enabled so a
/// warm worker can correlate `isReplay` echoes and ignore unsolicited background-task output/results.
fn prepare_turn_stdin(stdin_line: &str, replay_enabled: bool) -> (String, Option<String>) {
    if !replay_enabled { return (stdin_line.to_string(), None); }
    let Ok(mut doc) = serde_json::from_str::<Value>(stdin_line.trim()) else {
        return (stdin_line.to_string(), None);
    };
    if doc["type"] != "user" { return (stdin_line.to_string(), None); }
    let existing = s(&doc["uuid"]);
    let uuid = if !existing.is_empty() {
        existing
    } else {
        let seq = CONTROL_SEQ.fetch_add(1, Ordering::Relaxed);
        let generated = util::uuid_v4(&util::sha256(format!("turn:{seq}:{}", std::process::id()), 32));
        doc["uuid"] = json!(generated);
        generated
    };
    (format!("{doc}\n"), Some(uuid))
}

/// Fail-closed responder for `control_request` lines arriving outside an active turn (idle reader, `send_control`,
/// or unsolicited background turn before this turn's `isReplay` echo) so the resident CLI never hangs waiting.
fn deny_idle_control_request(io: &Arc<ChildIo>, line: &str) {
    let trimmed = line.trim();
    if !trimmed.contains("\"control_request\"") { return; }
    let Ok(doc) = serde_json::from_str::<Value>(trimmed) else { return };
    if doc["type"] != "control_request" { return; }
    let req_id = s(&doc["request_id"]);
    if req_id.is_empty() { return; }
    let req = &doc["request"];
    let reply = if req["subtype"] == "can_use_tool" {
        let tool_use_id = s(&req["tool_use_id"]);
        let mut decision = json!({"behavior": "deny", "message": "当前没有活跃对话轮次，已自动拒绝"});
        if !tool_use_id.is_empty() && let Some(obj) = decision.as_object_mut() {
            obj.insert("toolUseID".into(), json!(tool_use_id));
        }
        json!({ "type": "control_response", "response": { "subtype": "success", "request_id": req_id, "response": decision } })
    } else {
        json!({ "type": "control_response", "response": { "subtype": "error", "request_id": req_id, "error": "no active turn" } })
    };
    let _ = io.write_line(&reply.to_string());
}

fn dispatch_control_request(
    io: &Arc<ChildIo>,
    handler: Option<&PermissionHandler>,
    cancelled_reqs: &Arc<Mutex<HashSet<String>>>,
    inflight_perms: &Arc<Mutex<HashMap<String, String>>>,
    doc: &Value,
) {
    let req_id = s(&doc["request_id"]);
    if req_id.is_empty() { return; }
    let req = &doc["request"];
    let subtype = s(&req["subtype"]);
    if subtype != "can_use_tool" {
        let reply = json!({
            "type": "control_response",
            "response": { "subtype": "error", "request_id": req_id, "error": format!("unsupported control_request subtype: {subtype}") }
        });
        let _ = io.write_line(&reply.to_string());
        return;
    }
    let tool_name = s(&req["tool_name"]);
    let input = req["input"].clone();
    let tool_use_id = s(&req["tool_use_id"]);
    let effective_id = if tool_use_id.is_empty() { req_id.clone() } else { tool_use_id.clone() };
    inflight_perms.lock().unwrap_or_else(|e| e.into_inner()).insert(req_id.clone(), effective_id.clone());
    let io = Arc::clone(io);
    let handler = handler.cloned();
    let cancelled_reqs = Arc::clone(cancelled_reqs);
    let inflight_perms = Arc::clone(inflight_perms);
    let _ = thread::Builder::new().name("claude-perm-stdio".into()).spawn(move || {
        let mut decision = match handler {
            Some(h) => h(&tool_name, &input, &effective_id),
            None => json!({"behavior": "deny", "message": "无权限审批通道，已自动拒绝"}),
        };
        inflight_perms.lock().unwrap_or_else(|e| e.into_inner()).remove(&req_id);
        if !tool_use_id.is_empty() && let Some(obj) = decision.as_object_mut() {
            obj.entry("toolUseID").or_insert(json!(tool_use_id));
        }
        if cancelled_reqs.lock().unwrap_or_else(|e| e.into_inner()).remove(&req_id) {
            return;
        }
        let reply = json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": req_id, "response": decision }
        });
        let _ = io.write_line(&reply.to_string());
    });
}

/// Ensures `"showThinkingSummaries": true` is merged into a Claude `--settings` JSON object.
pub fn with_thinking_summaries(mut settings: Value) -> Value {
    if let Some(obj) = settings.as_object_mut() {
        obj.entry("showThinkingSummaries").or_insert(json!(true));
    }
    settings
}

fn user_message(text: &str) -> Value { json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": not_a_command(text)}]}}) }

/// Builds a stream-json user input line for Claude.
pub fn user_message_line(prompt: &str) -> String { format!("{}\n", user_message(prompt)) }

type Pool = HashMap<String, Arc<ClaudeWorker>>;

static POOL: LazyLock<Mutex<Pool>> = LazyLock::new(Mutex::default);

fn pool() -> MutexGuard<'static, Pool> { POOL.lock().unwrap_or_else(|e| e.into_inner()) }

/// Takes dead and long idle processes out of the pool, then the least recently used idle ones above `keep`.
fn take_expired(pool: &mut Pool, ttl: Duration, keep: usize) -> Vec<Arc<ClaudeWorker>> {
    let mut idle: Vec<(Instant, String)> = vec![];
    let mut out: Vec<String> = vec![];
    for (key, worker) in pool.iter() {
        let st = worker.state();
        if st.busy { continue; }
        if !st.alive || st.last_used.elapsed() > ttl { out.push(key.clone()); } else { idle.push((st.last_used, key.clone())); }
    }
    idle.sort();
    let excess = (pool.len() - out.len()).saturating_sub(keep);
    out.extend(idle.into_iter().take(excess).map(|(_, key)| key));
    out.iter().filter_map(|key| pool.remove(key)).collect()
}

fn reap(ttl: Duration, keep: usize) {
    let expired = take_expired(&mut pool(), ttl, keep);
    for worker in expired { worker.shutdown(); }
}

/// Without this an idle process would stay until the next Claude turn.
fn start_reaper() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = thread::Builder::new().name("claude-pool-reaper".into()).spawn(|| loop {
            thread::sleep(REAP_EVERY);
            reap(IDLE_TTL, MAX_WARM_SESSIONS);
        });
    });
}

/// The session's process, marked busy: the one of its last turn if this one resumes it and nothing about its start
/// changed (hot-switching model/effort in place when possible), else a new one. Returns `(worker, reused)`.
fn checkout(root: &Path, req: &ClaudeTurnRequest<'_>) -> Result<(Arc<ClaudeWorker>, bool), String> {
    let mut env = runtime::environment(root);
    for (k, v) in &req.env { runtime::env_set(&mut env, k.clone(), v.clone()); }
    runtime::strip_env(&mut env, req.strip_env);
    providers::apply_claude_runtime_env(&mut env);
    if runtime::env_get(&env, "CLAUDE_CODE_DISABLE_CRON").is_none() && std::env::var_os("CLAUDE_CODE_DISABLE_CRON").is_none() {
        runtime::env_set(&mut env, "CLAUDE_CODE_DISABLE_CRON", "1".into());
    }
    let fp = Fingerprint::of(req, &env);
    // A turn that resumes nothing starts a new conversation, which the old process would answer from the old one.
    let resumes = req.args.iter().any(|a| a == "--resume" || a.starts_with("--resume="));
    let mut reused: Option<Arc<ClaudeWorker>> = None;
    let old = {
        let mut pool = pool();
        if let Some(worker) = pool.get(&req.session_key) {
            let mut st = worker.state();
            if st.busy { return Err("claude session is busy".into()); }
            if st.alive && resumes && worker.fp == fp {
                st.busy = true;
                reused = Some(Arc::clone(worker));
            }
        }
        if reused.is_some() { None } else { pool.remove(&req.session_key) }
    };
    if let Some(worker) = reused {
        let applied = match &req.hot_controls {
            Some(target) => worker.apply_hot_controls(target),
            None => Ok(()),
        };
        if applied.is_ok() {
            let extra: Vec<PathBuf> = req.owned_files.iter().filter(|p| !worker.owned_files.contains(p)).cloned().collect();
            drop_unretained_files(&extra);
            return Ok((worker, true));
        }
        pool().retain(|_, w| !Arc::ptr_eq(w, &worker));
        let prepared = retain_and_write_files(&req.owned_files, &req.write_files);
        worker.shutdown();
        prepared?;
    } else {
        let prepared = retain_and_write_files(&req.owned_files, &req.write_files);
        if let Some(old) = old {
            old.shutdown();
        }
        prepared?;
    }
    let worker = ClaudeWorker::spawn(req, env, fp).inspect_err(|_| release_files(&req.owned_files))?;
    pool().insert(req.session_key.clone(), Arc::clone(&worker));
    start_reaper();
    reap(IDLE_TTL, MAX_WARM_SESSIONS);
    Ok((worker, false))
}

/// Runs one turn on the session's resident `claude`. Each stdout line goes to `on_line` as it arrives.
/// `Err`: nothing ran, the caller may start a one-shot CLI instead.
///
/// `steers` are written to the same stdin while the turn runs (needs `--replay-user-messages`). The CLI echoes one back
/// when it takes it: within the turn, or right after its `result`, and then it answers with a further `result`.
pub fn execute_turn(root: &Path, req: &ClaudeTurnRequest<'_>, steers: &mut dyn Steers, mut on_line: impl FnMut(&str)) -> Result<ClaudeTurnOutput, String> {
    let (worker, reused) = checkout(root, req)?;
    let replay_enabled = req.args.iter().any(|a| a == "--replay-user-messages");
    let (wire_stdin, turn_uuid) = prepare_turn_stdin(&req.stdin_line, replay_enabled);
    let mut replay_recorded = worker.state().supports_replay;
    let mut awaiting_turn_uuid = if reused && replay_recorded { turn_uuid } else { None };

    let (tx, rx) = mpsc::channel::<String>();
    {
        let mut st = worker.state();
        if st.alive { st.turn_tx = Some(tx); }
    }
    worker.io.clear_stderr();
    let sent = worker.io.write_line(&wire_stdin);

    let mut stop = TurnStop::new(req.cancel, req.timeout);
    let (mut stdout, mut answer_from) = (String::new(), 0);
    // The text of a finished answer.
    let mut answered: Option<String> = None;
    // `(uuid, id)` of the messages written but not echoed yet.
    let mut written: Vec<(String, String)> = vec![];
    let cancelled_reqs: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let inflight_perms: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
    let mut last_line = Instant::now();
    // False once the process is gone or did not react to the interrupt: then it must not be used again.
    let mut usable = sent.is_ok();
    while usable {
        if answered.is_some() && (written.is_empty() || stop.stopped() || last_line.elapsed() >= STEER_IDLE_CLOSE) { break; }
        if stop.due() {
            worker.send_interrupt();
        } else if stop.waited().is_some_and(|w| w >= INTERRUPT_GRACE) {
            usable = false;
        }
        if awaiting_turn_uuid.is_none() && answered.is_none() && !stop.stopped() {
            for (id, text) in steers.waiting() {
                let uuid = if is_uuid(&id) { id.clone() } else { util::uuid_v4(&util::sha256(&id, 32)) };
                let mut msg = user_message(&text);
                msg["uuid"] = json!(uuid);
                usable &= worker.io.write_line(&msg.to_string()).is_ok();
                written.push((uuid, id));
            }
        }
        match rx.recv_timeout(Duration::from_millis(35)) {
            Ok(line) => {
                last_line = Instant::now();
                let doc = serde_json::from_str::<Value>(line.trim()).unwrap_or_default();
                if let Some(expected_uuid) = awaiting_turn_uuid.as_deref() {
                    if doc["type"] == "control_request" {
                        deny_idle_control_request(&worker.io, &line);
                    } else if doc["type"] == "user" && doc["isReplay"] == true && doc["uuid"].as_str() == Some(expected_uuid) {
                        awaiting_turn_uuid = None;
                    }
                    continue;
                }
                match doc["type"].as_str() {
                    Some("control_request") => {
                        dispatch_control_request(&worker.io, req.permission_handler.as_ref(), &cancelled_reqs, &inflight_perms, &doc);
                        continue;
                    }
                    Some("control_cancel_request") => {
                        let rid = s(&doc["request_id"]);
                        if !rid.is_empty() {
                            cancelled_reqs.lock().unwrap_or_else(|e| e.into_inner()).insert(rid.clone());
                            if let Some(tuid) = inflight_perms.lock().unwrap_or_else(|e| e.into_inner()).remove(&rid)
                                && let Some(on_cancel) = req.permission_cancel.as_ref()
                            {
                                on_cancel(&tuid);
                            }
                        }
                        continue;
                    }
                    Some("control_response" | "keep_alive") => continue,
                    _ => {}
                }
                if doc["type"] == "user" && doc["isReplay"] == true {
                    if !replay_recorded {
                        worker.state().supports_replay = true;
                        replay_recorded = true;
                    }
                    if let Some(at) = written.iter().position(|(uuid, _)| doc["uuid"] == uuid.as_str()) {
                        let (_, id) = written.remove(at);
                        if answered.is_some() { answer_from = stdout.len(); }
                        steers.delivered(&id, answered.take().as_deref());
                    }
                }
                stdout.push_str(&line);
                on_line(line.trim());
                if doc["type"] == "result" {
                    answered = Some(s(&doc["result"]));
                } else if doc["type"].is_null() && doc.get("result").is_some() {
                    answered = Some(s(&doc["result"]));
                    usable = false;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => usable = false,
        }
    }

    // A message without an echo is sent again after the turn, so this process must not answer it as well.
    usable &= written.is_empty();
    let saw_result = answered.is_some();
    let stderr = worker.io.stderr_tail();
    let context_usage = if usable && saw_result && !stop.stopped() && req.fetch_context_usage {
        worker.query_context_usage()
    } else {
        None
    };
    {
        let mut st = worker.state();
        st.turn_tx = None;
        st.busy = false;
        st.last_used = Instant::now();
    }
    if !usable {
        pool().retain(|_, w| !Arc::ptr_eq(w, &worker));
        worker.shutdown();
    }
    sent.map_err(|e| format!("写入 claude stdin 失败：{e}"))?;
    let exit_code = if stop.cancelled {
        runtime::CANCELLED_EXIT_CODE
    } else if stop.timed_out {
        124
    } else if saw_result {
        0
    } else {
        1
    };
    Ok(ClaudeTurnOutput { stdout, stderr, saw_result, exit_code, answer_from, context_usage })
}

#[cfg(test)]
pub(super) fn shutdown_all() {
    let all: Vec<_> = pool().drain().map(|(_, w)| w).collect();
    for worker in all { worker.shutdown(); }
}

#[cfg(test)]
pub(super) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::util;

    fn write_mock_claude(dir: &Path, boot_counter: &Path) -> PathBuf {
        let script = format!(
            r#"#!/usr/bin/env python3
import sys, json
with open({cnt:?}, "a") as f:
    f.write("boot\n")
turn = 0
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    doc = json.loads(line)
    if doc.get("type") == "user":
        turn += 1
        sys.stdout.write(json.dumps({{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"thinking_delta","thinking":"plan..."}}}}}}) + "\n")
        sys.stdout.write(json.dumps({{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":f"reply-{{turn}}"}}}}}}) + "\n")
        sys.stdout.write(json.dumps({{"type":"result","subtype":"success","is_error":False,"session_id":"claude-sid-1","result":f"reply-{{turn}}"}}) + "\n")
        sys.stdout.flush()
"#,
            cnt = boot_counter.to_string_lossy()
        );
        crate::base::testkit::write_exec_script(dir, "mock-claude-pool.py", &script)
    }

    fn base_req(session_key: &str, binary: &Path, cwd: &Path, args: Vec<String>, prompt: &str) -> ClaudeTurnRequest<'static> {
        ClaudeTurnRequest {
            session_key: session_key.into(), binary: binary.to_path_buf(), cwd: cwd.to_path_buf(), args,
            env: BTreeMap::new(), strip_env: &[], owned_files: vec![], write_files: vec![], mcp_fingerprint: None,
            hot_controls: None, permission_handler: None, permission_cancel: None, fetch_context_usage: false,
            stdin_line: user_message_line(prompt), cancel: None, timeout: Some(Duration::from_secs(10)),
        }
    }

    #[test]
    fn a_message_is_never_a_command_of_the_cli() {
        let sent = |text: &str| s(&user_message(text)["message"]["content"][0]["text"]);
        assert_eq!((sent("/clear"), sent("a /clear")), ("\n/clear".into(), "a /clear".into()));
    }

    #[test]
    fn persistent_claude_reuses_live_process_for_same_session() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let r = dir.path();
        let cnt = r.join("claude-boots.log");
        let bin = write_mock_claude(r, &cnt);

        let args1 = vec![
            bin.to_string_lossy().into_owned(),
            "-p".into(), "--input-format".into(), "stream-json".into(), "--output-format".into(), "stream-json".into(),
        ];
        let mut lines1 = vec![];
        let o1 = execute_turn(r, &base_req("managed:s1", &bin, r, args1.clone(), "hi 1"), &mut (), |l| lines1.push(l.to_string())).unwrap();
        assert!(o1.saw_result && o1.stdout.contains("reply-1"));

        // Second turn adds --resume claude-sid-1; fingerprint ignores --resume so it reuses the same live process!
        let mut args2 = args1.clone();
        args2.extend(["--resume".into(), "claude-sid-1".into()]);
        let mut lines2 = vec![];
        let o2 = execute_turn(r, &base_req("managed:s1", &bin, r, args2, "hi 2"), &mut (), |l| lines2.push(l.to_string())).unwrap();
        assert!(o2.saw_result && o2.stdout.contains("reply-2"));
        assert_eq!(fs::read_to_string(&cnt).unwrap().lines().count(), 1, "same session must reuse warm claude process");

        // Nothing to resume (the session was cut back): the old process still knows the removed turns.
        let o3 = execute_turn(r, &base_req("managed:s1", &bin, r, args1, "hi 3"), &mut (), |_| {}).unwrap();
        assert!(o3.stdout.contains("reply-1"));
        assert_eq!((fs::read_to_string(&cnt).unwrap().lines().count(), pool().len()), (2, 1));
        shutdown_all();
    }

    /// Hands out `texts` once; keeps what came back.
    #[derive(Default)]
    struct Sent { texts: Vec<&'static str>, delivered: Vec<(String, Option<String>)> }
    impl Steers for Sent {
        fn waiting(&mut self) -> Vec<(String, String)> { std::mem::take(&mut self.texts).into_iter().map(|t| (t.to_string(), t.to_string())).collect() }
        fn delivered(&mut self, id: &str, answered: Option<&str>) { self.delivered.push((id.into(), answered.map(str::to_string))); }
        fn refused(&mut self, _id: &str) {}
    }

    #[test]
    fn a_message_joins_the_running_turn_or_follows_its_result() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let r = dir.path();
        // `mid`: taken before the result; `late`: after it, with an answer of its own; `deaf`: never taken.
        let bin = crate::base::testkit::write_exec_script(r, "mock-claude-steer.py", r#"#!/usr/bin/env python3
import sys, json
def out(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def read(): return json.loads(sys.stdin.readline() or "{}")
def text(d): return d["message"]["content"][0]["text"]
def result(t): out({"type": "result", "subtype": "success", "is_error": False, "session_id": "c1", "result": t})
def replay(d): out(dict(d, isReplay=True))
while True:
    d = read()
    if not d: break
    if d.get("type") != "user": continue
    how = text(d); replay(d)
    steer = read()
    if how == "deaf": result("A"); continue
    if how == "late": result("A")
    replay(steer)
    result(("B" if how == "late" else "AB") + " " + text(steer))
"#);
        let run = |how: &str, cancel: Option<&(dyn Fn() -> bool + Sync)>| {
            let mut sent = Sent { texts: vec!["more"], ..Default::default() };
            let req = ClaudeTurnRequest {
                session_key: format!("managed:{how}"), binary: bin.clone(), cwd: r.to_path_buf(), args: vec![bin.to_string_lossy().into_owned()],
                env: BTreeMap::new(), strip_env: &[], owned_files: vec![], write_files: vec![], mcp_fingerprint: None,
                hot_controls: None, permission_handler: None, permission_cancel: None,
                fetch_context_usage: false,
                stdin_line: user_message_line(how), cancel, timeout: Some(Duration::from_secs(20)),
            };
            let out = execute_turn(r, &req, &mut sent, |_| {}).unwrap();
            let answer = crate::engines::runners::claude::parse_claude_stream_json(&out.stdout[out.answer_from..]).text;
            (out.exit_code, answer.unwrap_or_default(), sent.delivered, pool().contains_key(&req.session_key))
        };
        assert_eq!(run("mid", None), (0, "AB more".into(), vec![("more".into(), None)], true));
        assert_eq!(run("late", None), (0, "B more".into(), vec![("more".into(), Some("A".into()))], true));
        assert_eq!(run("deaf", None), (0, "A".into(), vec![], false), "a process that may still answer the message is not used again");
        shutdown_all();
    }

    #[test]
    fn a_changed_proxy_starts_a_new_process() {
        // A proxy from the environment wins over the setting this test changes.
        if ["HTTPS_PROXY", "https_proxy"].iter().any(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty())) { return; }
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let cnt = dir.path().join("boots.log");
        let bin = write_mock_claude(dir.path(), &cnt);
        let boots_after_turn = || {
            let req = base_req("managed:proxy", &bin, dir.path(), vec!["claude".into(), "-p".into(), "--resume".into(), "s".into()], "hi");
            assert!(execute_turn(dir.path(), &req, &mut (), |_| {}).unwrap().saw_result);
            fs::read_to_string(&cnt).unwrap().lines().count()
        };
        assert_eq!(boots_after_turn(), 1);
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let settings = json!({"http_proxy": format!("http://{}", proxy.local_addr().unwrap())});
        util::write_json(&dir.path().join("config/runtime.json"), &settings).unwrap();
        assert_eq!(boots_after_turn(), 2, "the old process still has the old proxy");
        assert_eq!(boots_after_turn(), 2);
        shutdown_all();
    }

    #[test]
    fn idle_processes_are_reaped_and_a_dead_one_is_replaced() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let cnt = dir.path().join("boots.log");
        let bin = write_mock_claude(dir.path(), &cnt);
        let mcp = dir.path().join("mcp.json");
        let turn = || {
            fs::write(&mcp, "{}").unwrap();
            let mut req = base_req("managed:idle", &bin, dir.path(), vec!["claude".into(), "-p".into()], "hi");
            req.owned_files = vec![mcp.clone()];
            execute_turn(dir.path(), &req, &mut (), |_| {}).unwrap()
        };
        assert!(turn().saw_result && pool().len() == 1);
        reap(IDLE_TTL, MAX_WARM_SESSIONS);
        assert_eq!(pool().len(), 1, "a fresh process stays");
        reap(Duration::ZERO, MAX_WARM_SESSIONS);
        assert!(pool().is_empty() && !mcp.exists(), "an idle process ends and takes its files along");
        assert!(turn().saw_result);
        assert_eq!(fs::read_to_string(&cnt).unwrap().lines().count(), 2);
        shutdown_all();
    }

    #[test]
    fn hot_controls_switch_in_place_and_respawn_on_rejection() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let r = dir.path();
        let cnt = r.join("hot-boots.log");
        let bin = crate::base::testkit::write_exec_script(r, "mock-claude-hot.py", &format!(
            r#"#!/usr/bin/env python3
import sys, json
with open({cnt:?}, "a") as f:
    f.write("boot\n")
model, effort = "sonnet", "medium"
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    doc = json.loads(line)
    if doc.get("type") == "control_request":
        rid = doc["request_id"]
        req = doc["request"]
        st = req.get("subtype")
        if st == "set_model":
            if req["model"] == "reject-me":
                resp = {{"subtype": "error", "request_id": rid, "error": "unknown model"}}
            else:
                model = req["model"]
                resp = {{"subtype": "success", "request_id": rid, "response": {{"model": model}}}}
        elif st == "apply_flag_settings":
            effort = req.get("settings", {{}}).get("effortLevel", effort)
            resp = {{"subtype": "success", "request_id": rid}}
        else:
            resp = {{"subtype": "error", "request_id": rid, "error": "unknown"}}
        sys.stdout.write(json.dumps({{"type": "control_response", "response": resp}}) + "\n")
        sys.stdout.flush()
    elif doc.get("type") == "user":
        sys.stdout.write(json.dumps({{"type": "result", "subtype": "success", "is_error": False, "session_id": "hot-1", "result": f"{{model}}|{{effort}}"}}) + "\n")
        sys.stdout.flush()
"#,
            cnt = cnt.to_string_lossy()
        ));

        let run = |resume: bool, model: &str, effort: &str| {
            let mut args = vec![
                bin.to_string_lossy().into_owned(),
                "-p".into(), "--model".into(), model.into(), "--effort".into(), effort.into(),
            ];
            if resume { args.extend(["--resume".into(), "hot-1".into()]); }
            let req = ClaudeTurnRequest {
                session_key: "chat:hot".into(),
                binary: bin.clone(),
                cwd: r.to_path_buf(),
                args,
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                write_files: vec![],
                mcp_fingerprint: None,
                hot_controls: Some(HotControls {
                    model: Some(model.into()),
                    effort: Some(effort.into()),
                }),
                permission_handler: None,
                permission_cancel: None,
                fetch_context_usage: false,
                stdin_line: user_message_line("go"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            };
            let out = execute_turn(r, &req, &mut (), |_| {}).unwrap();
            assert!(out.saw_result);
            crate::engines::runners::claude::parse_claude_stream_json(&out.stdout).text.unwrap()
        };

        assert_eq!(run(false, "sonnet", "medium"), "sonnet|medium");
        assert_eq!(fs::read_to_string(&cnt).unwrap().lines().count(), 1);
        // Switching model and effort on resume hot-switches on the SAME process!
        assert_eq!(run(true, "opus", "high"), "opus|high");
        assert_eq!(fs::read_to_string(&cnt).unwrap().lines().count(), 1, "hot controls must not respawn");
        // A rejected control_request cleanly falls back to respawning a fresh worker.
        let _ = run(true, "reject-me", "high");
        assert_eq!(fs::read_to_string(&cnt).unwrap().lines().count(), 2, "rejected control must respawn");
        shutdown_all();
    }

    #[test]
    fn stdio_can_use_tool_dispatches_to_handler_and_denies_fail_closed() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let r = dir.path();
        let bin = crate::base::testkit::write_exec_script(r, "mock-claude-perm.py", r#"#!/usr/bin/env python3
import sys, json
def out(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    doc = json.loads(line)
    if doc.get("type") != "user": continue
    out({"type": "control_request", "request_id": "perm_1", "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "git status"}, "tool_use_id": "tu_99"}})
    resp_line = sys.stdin.readline().strip()
    resp = json.loads(resp_line)
    body = resp["response"]["response"]
    out({"type": "result", "subtype": "success", "is_error": False, "session_id": "p1", "result": f"{body['behavior']}:{body.get('toolUseID', '')}"})
"#);
        let handler: PermissionHandler = Arc::new(|tool, input, id| {
            assert_eq!((tool, input["command"].as_str(), id), ("Bash", Some("git status"), "tu_99"));
            json!({"behavior": "allow", "updatedInput": input})
        });
        let run = |h: Option<PermissionHandler>| {
            let req = ClaudeTurnRequest {
                session_key: "chat:perm".into(),
                binary: bin.clone(),
                cwd: r.to_path_buf(),
                args: vec![bin.to_string_lossy().into_owned(), "-p".into()],
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                write_files: vec![],
                mcp_fingerprint: None,
                hot_controls: None,
                permission_handler: h,
                permission_cancel: None,
                fetch_context_usage: false,
                stdin_line: user_message_line("check"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            };
            let out = execute_turn(r, &req, &mut (), |_| {}).unwrap();
            assert!(!out.stdout.contains("can_use_tool"), "control_request must not leak into transcript stdout");
            crate::engines::runners::claude::parse_claude_stream_json(&out.stdout).text.unwrap()
        };
        assert_eq!(run(Some(handler)), "allow:tu_99");
        assert_eq!(run(None), "deny:tu_99", "missing handler must fail-closed deny");
        shutdown_all();
    }

    #[cfg(unix)]
    #[test]
    fn binary_realpath_update_invalidates_warm_worker() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let r = dir.path();
        let cnt = r.join("real-boots.log");
        let (v1_dir, v2_dir) = (r.join("v1"), r.join("v2"));
        fs::create_dir_all(&v1_dir).unwrap();
        fs::create_dir_all(&v2_dir).unwrap();
        write_mock_claude(&v1_dir, &cnt);
        write_mock_claude(&v2_dir, &cnt);
        let current = r.join("current");
        std::os::unix::fs::symlink(&v1_dir, &current).unwrap();
        let bin = current.join("mock-claude-pool.py");

        let turn = || {
            let req = ClaudeTurnRequest {
                session_key: "managed:upgrade".into(),
                binary: bin.clone(),
                cwd: r.to_path_buf(),
                args: vec![bin.to_string_lossy().into_owned(), "-p".into(), "--resume".into(), "s1".into()],
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                write_files: vec![],
                mcp_fingerprint: None,
                hot_controls: None,
                permission_handler: None,
                permission_cancel: None,
                fetch_context_usage: false,
                stdin_line: user_message_line("hi"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            };
            let out = execute_turn(r, &req, &mut (), |_| {}).unwrap();
            assert!(out.saw_result, "exit={} stderr={}", out.exit_code, out.stderr);
            fs::read_to_string(&cnt).unwrap().lines().count()
        };
        assert_eq!(turn(), 1);
        assert_eq!(turn(), 1, "unchanged symlink reuses warm process");
        fs::remove_file(&current).unwrap();
        std::os::unix::fs::symlink(&v2_dir, &current).unwrap();
        assert_eq!(turn(), 2, "repointed symlink invalidates warm process");
        shutdown_all();
    }

    #[test]
    fn context_usage_rpc_works_on_warm_worker() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let r = dir.path();
        let bin = crate::base::testkit::write_exec_script(r, "mock-claude-ctx.py", r#"#!/usr/bin/env python3
import sys, json
def out(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    doc = json.loads(line)
    if doc.get("type") == "user":
        out({"type": "result", "subtype": "success", "is_error": False, "session_id": "ctx-1", "result": "ok"})
    elif doc.get("type") == "control_request":
        rid = doc["request_id"]
        req = doc["request"]
        if req["subtype"] == "get_context_usage":
            out({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": {"totalTokens": 42000, "maxTokens": 200000, "percentage": 21, "autoCompactThreshold": 180000}}})
"#);
        let req = ClaudeTurnRequest {
            session_key: "chat:ctx".into(),
            binary: bin.clone(),
            cwd: r.to_path_buf(),
            args: vec![bin.to_string_lossy().into_owned(), "-p".into()],
            env: BTreeMap::new(),
            strip_env: &[],
            owned_files: vec![],
            write_files: vec![],
            mcp_fingerprint: None,
            hot_controls: None,
            permission_handler: None,
            permission_cancel: None,
            fetch_context_usage: true,
            stdin_line: user_message_line("hi"),
            cancel: None,
            timeout: Some(Duration::from_secs(10)),
        };
        let out = execute_turn(r, &req, &mut (), |_| {}).unwrap();
        assert_eq!(out.context_usage, Some(providers::ContextUsage {
            total_tokens: 42000, max_tokens: 200000, percentage: 21, auto_compact_threshold: Some(180000),
        }));
        shutdown_all();
    }

    #[test]
    fn unsolicited_background_result_before_echo_is_ignored_and_idle_tool_denied() {
        let _g = test_guard();
        shutdown_all();
        let dir = util::test_root();
        let r = dir.path();
        let bin = crate::base::testkit::write_exec_script(r, "mock-claude-bg.py", r#"#!/usr/bin/env python3
import sys, json
def out(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
turn = 0
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    doc = json.loads(line)
    if doc.get("type") != "user": continue
    turn += 1
    if turn == 1:
        out(dict(doc, isReplay=True))
        out({"type": "result", "subtype": "success", "is_error": False, "session_id": "bg-1", "result": "STARTED"})
    else:
        # Simulate an unsolicited background-task turn firing a tool prompt and a result before this turn's echo!
        out({"type": "control_request", "request_id": "bg_perm", "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "echo bg"}, "tool_use_id": "bg_tu"}})
        perm_resp = json.loads(sys.stdin.readline().strip())
        assert perm_resp["response"]["response"]["behavior"] == "deny"
        out({"type": "result", "subtype": "success", "is_error": False, "session_id": "bg-1", "result": "BG_REPORT"})
        out(dict(doc, isReplay=True))
        out({"type": "result", "subtype": "success", "is_error": False, "session_id": "bg-1", "result": "PONG"})
"#);
        let run = |resume: bool, prompt: &str| {
            let mut args = vec![bin.to_string_lossy().into_owned(), "-p".into(), "--replay-user-messages".into()];
            if resume { args.extend(["--resume".into(), "bg-1".into()]); }
            let req = ClaudeTurnRequest {
                session_key: "chat:bg".into(),
                binary: bin.clone(),
                cwd: r.to_path_buf(),
                args,
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                write_files: vec![],
                mcp_fingerprint: None,
                hot_controls: None,
                permission_handler: None,
                permission_cancel: None,
                fetch_context_usage: false,
                stdin_line: user_message_line(prompt),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            };
            let out = execute_turn(r, &req, &mut (), |_| {}).unwrap();
            assert!(out.saw_result);
            crate::engines::runners::claude::parse_claude_stream_json(&out.stdout).text.unwrap()
        };
        assert_eq!(run(false, "start bg"), "STARTED");
        assert_eq!(run(true, "Reply PONG"), "PONG", "unsolicited background result must not be taken as this turn's reply");
        shutdown_all();
    }
}
