//! One resident `claude` stream-json process per session: follow-ups skip the ~4 s cold start, thinking summaries
//! arrive live and a stop is a `control_request` interrupt. Idle processes end after [`IDLE_TTL`].
use super::resident::{ChildIo, TurnStop, read_lines};
use crate::runtime;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock, Mutex, MutexGuard, Once, mpsc},
    thread,
    time::{Duration, Instant},
};

const MAX_WARM_SESSIONS: usize = 8;
const IDLE_TTL: Duration = Duration::from_secs(15 * 60);
const REAP_EVERY: Duration = Duration::from_secs(60);
const INTERRUPT_GRACE: Duration = Duration::from_secs(2);

pub struct ClaudeTurnRequest<'a> {
    pub session_key: String,
    pub binary: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub strip_env: &'static [&'static str],
    /// Temporary files (e.g. per-session `--mcp-config`) kept alive for the lifetime of the pooled process.
    pub owned_files: Vec<PathBuf>,
    /// Stable content fingerprint of `--mcp-config` JSON (so random temp paths don't bust process reuse).
    pub mcp_fingerprint: Option<String>,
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
}

#[derive(PartialEq, Eq)]
struct Fingerprint {
    binary: PathBuf,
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
            cwd: req.cwd.clone(),
            args: strip_ephemeral_flags(&req.args),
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
}

struct ClaudeWorker {
    fp: Fingerprint,
    io: Arc<ChildIo>,
    state: Mutex<WorkerState>,
    owned_files: Vec<PathBuf>,
}

impl ClaudeWorker {
    fn spawn(req: &ClaudeTurnRequest<'_>, env: BTreeMap<String, String>, fp: Fingerprint) -> Result<Arc<Self>, String> {
        let mut cmd = Command::new(&req.binary);
        cmd.args(req.args.iter().skip(1)).current_dir(&req.cwd).env_clear().envs(env);
        let (io, stdout) = ChildIo::spawn(cmd, "claude")?;
        let worker = Arc::new(Self {
            fp,
            io,
            state: Mutex::new(WorkerState { alive: true, turn_tx: None, last_used: Instant::now(), busy: true }),
            owned_files: req.owned_files.clone(),
        });
        let (on_line, on_end) = (Arc::clone(&worker), Arc::clone(&worker));
        let reading = read_lines(stdout, "claude reader".into(), move |line| {
            let tx = on_line.state().turn_tx.clone();
            if let Some(tx) = tx { let _ = tx.send(line.to_string()); }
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
        // One interrupt per turn, so the start of the turn is enough to tell them apart.
        let id = format!("zeno_int_{}", chrono::Utc::now().timestamp_millis());
        let msg = json!({ "type": "control_request", "request_id": id, "request": { "subtype": "interrupt" } });
        let _ = self.io.write_line(&msg.to_string());
    }

    fn shutdown(&self) {
        self.io.shutdown();
        drop_files(&self.owned_files);
    }
}

fn drop_files(files: &[PathBuf]) {
    for p in files {
        runtime::unregister_cleanup_file(p);
        let _ = fs::remove_file(p);
    }
}

fn strip_ephemeral_flags(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut skip_next = false;
    for a in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a == "--resume" || a == "--mcp-config" {
            skip_next = true;
            continue;
        }
        if a.starts_with("--resume=") || a.starts_with("--mcp-config=") {
            continue;
        }
        out.push(a.clone());
    }
    out
}

/// Ensures `"showThinkingSummaries": true` is merged into a Claude `--settings` JSON object.
pub fn with_thinking_summaries(mut settings: Value) -> Value {
    if let Some(obj) = settings.as_object_mut() {
        obj.entry("showThinkingSummaries").or_insert(json!(true));
    }
    settings
}

/// Builds a stream-json user input line for Claude.
pub fn user_message_line(prompt: &str) -> String {
    format!("{}\n", json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": prompt}]}}))
}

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
/// changed, else a new one.
fn checkout(root: &Path, req: &ClaudeTurnRequest<'_>) -> Result<Arc<ClaudeWorker>, String> {
    let mut env = runtime::environment(root);
    env.extend(req.env.clone());
    runtime::strip_env(&mut env, req.strip_env);
    let fp = Fingerprint::of(req, &env);
    // A turn that resumes nothing starts a new conversation, which the old process would answer from the old one.
    let resumes = req.args.iter().any(|a| a == "--resume" || a.starts_with("--resume="));
    let old = {
        let mut pool = pool();
        if let Some(worker) = pool.get(&req.session_key) {
            let mut st = worker.state();
            if st.busy { return Err("claude session is busy".into()); }
            if st.alive && resumes && worker.fp == fp {
                st.busy = true;
                drop_files(&req.owned_files);
                return Ok(Arc::clone(worker));
            }
        }
        pool.remove(&req.session_key)
    };
    if let Some(old) = old { old.shutdown(); }
    let worker = ClaudeWorker::spawn(req, env, fp).inspect_err(|_| drop_files(&req.owned_files))?;
    pool().insert(req.session_key.clone(), Arc::clone(&worker));
    start_reaper();
    reap(IDLE_TTL, MAX_WARM_SESSIONS);
    Ok(worker)
}

/// Runs one turn on the session's resident `claude`. Each stdout line goes to `on_line` as it arrives.
/// `Err`: nothing ran, the caller may start a one-shot CLI instead.
pub fn execute_turn(root: &Path, req: &ClaudeTurnRequest<'_>, mut on_line: impl FnMut(&str)) -> Result<ClaudeTurnOutput, String> {
    let worker = checkout(root, req)?;
    let (tx, rx) = mpsc::channel::<String>();
    {
        let mut st = worker.state();
        if st.alive { st.turn_tx = Some(tx); }
    }
    worker.io.clear_stderr();
    let sent = worker.io.write_line(&req.stdin_line);

    let mut stop = TurnStop::new(req.cancel, req.timeout);
    let mut stdout = String::new();
    let mut saw_result = false;
    // False once the process is gone or did not react to the interrupt: then it must not be used again.
    let mut usable = sent.is_ok();
    while usable && !saw_result {
        if stop.due() {
            worker.send_interrupt();
        } else if stop.waited().is_some_and(|w| w >= INTERRUPT_GRACE) {
            usable = false;
        }
        match rx.recv_timeout(Duration::from_millis(35)) {
            Ok(line) => {
                stdout.push_str(&line);
                on_line(line.trim());
                saw_result = serde_json::from_str::<Value>(line.trim()).is_ok_and(|doc| doc["type"] == "result");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => usable = false,
        }
    }

    let stderr = worker.io.stderr_tail();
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
    Ok(ClaudeTurnOutput { stdout, stderr, saw_result, exit_code })
}

#[cfg(test)]
fn shutdown_all() {
    let all: Vec<_> = pool().drain().map(|(_, w)| w).collect();
    for worker in all { worker.shutdown(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;
    use std::sync::OnceLock;

    fn test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner())
    }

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
        crate::testkit::write_exec_script(dir, "mock-claude-pool.py", &script)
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
        let o1 = execute_turn(
            r,
            &ClaudeTurnRequest {
                session_key: "managed:s1".into(),
                binary: bin.clone(),
                cwd: r.to_path_buf(),
                args: args1.clone(),
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                mcp_fingerprint: None,
                stdin_line: user_message_line("hi 1"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            },
            |l| lines1.push(l.to_string()),
        )
        .unwrap();
        assert!(o1.saw_result && o1.stdout.contains("reply-1"));

        // Second turn adds --resume claude-sid-1; fingerprint ignores --resume so it reuses the same live process!
        let mut args2 = args1.clone();
        args2.extend(["--resume".into(), "claude-sid-1".into()]);
        let mut lines2 = vec![];
        let o2 = execute_turn(
            r,
            &ClaudeTurnRequest {
                session_key: "managed:s1".into(),
                binary: bin.clone(),
                cwd: r.to_path_buf(),
                args: args2,
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                mcp_fingerprint: None,
                stdin_line: user_message_line("hi 2"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            },
            |l| lines2.push(l.to_string()),
        )
        .unwrap();
        assert!(o2.saw_result && o2.stdout.contains("reply-2"));
        assert_eq!(fs::read_to_string(&cnt).unwrap().lines().count(), 1, "same session must reuse warm claude process");

        // Nothing to resume (the session was cut back): the old process still knows the removed turns.
        let o3 = execute_turn(
            r,
            &ClaudeTurnRequest {
                session_key: "managed:s1".into(),
                binary: bin,
                cwd: r.to_path_buf(),
                args: args1,
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                mcp_fingerprint: None,
                stdin_line: user_message_line("hi 3"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            },
            |_| {},
        )
        .unwrap();
        assert!(o3.stdout.contains("reply-1"));
        assert_eq!((fs::read_to_string(&cnt).unwrap().lines().count(), pool().len()), (2, 1));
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
            let req = ClaudeTurnRequest {
                session_key: "managed:proxy".into(),
                binary: bin.clone(),
                cwd: dir.path().to_path_buf(),
                args: vec!["claude".into(), "-p".into(), "--resume".into(), "s".into()],
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![],
                mcp_fingerprint: None,
                stdin_line: user_message_line("hi"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            };
            assert!(execute_turn(dir.path(), &req, |_| {}).unwrap().saw_result);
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
            let req = ClaudeTurnRequest {
                session_key: "managed:idle".into(),
                binary: bin.clone(),
                cwd: dir.path().to_path_buf(),
                args: vec!["claude".into(), "-p".into()],
                env: BTreeMap::new(),
                strip_env: &[],
                owned_files: vec![mcp.clone()],
                mcp_fingerprint: None,
                stdin_line: user_message_line("hi"),
                cancel: None,
                timeout: Some(Duration::from_secs(10)),
            };
            execute_turn(dir.path(), &req, |_| {}).unwrap()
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
}
