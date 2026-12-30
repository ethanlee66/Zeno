//! Runner processes that stay alive inside `zeno-server`, so a turn does not pay the CLI's cold start.
//! `agy acp` and `codex app-server` serve many sessions over JSON-RPC ([`rpc`]); `claude` keeps one process per session
//! ([`super::claude_pool`]). This module owns what they share: the switch, the turn worker threads, the child process
//! and the stop / timeout bookkeeping of a turn.
pub mod rpc;

use super::{SessionState, host::TurnHost, managed_cli};
use crate::{base::{events, platform, runtime::ChildGroup}, data::records::runner::ManagedSessionMeta};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

const STDERR_CAP: usize = 16 * 1024;
const TERM_GRACE: Duration = Duration::from_millis(800);

static HOST: OnceLock<&'static dyn TurnHost> = OnceLock::new();

/// Called once by `zeno-server`: other binaries end after their work and must not hold resident processes.
pub fn enable(host: &'static dyn TurnHost) { let _ = HOST.set(host); }

pub fn enabled() -> bool { host().is_some() }

fn host() -> Option<&'static dyn TurnHost> { HOST.get().copied().filter(|_| !cfg!(test)) }

/// Starts the processes the current settings will need first.
pub fn warm(root: &Path) {
    super::agy_acp::warm(root);
    super::codex_app::warm(root);
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

/// The environment of a shared process is fixed when it starts, so the push lock needs a process of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile { Standard, PushLocked }

impl Profile {
    /// `None`: the turn needs git settings of its own (a remote with a `pushurl`), which a shared process cannot give.
    pub(super) fn for_turn(root: &Path, meta: &ManagedSessionMeta, env: &BTreeMap<String, String>) -> Option<Self> {
        if meta.is_chat() || meta.release_ok { return Some(Self::Standard); }
        let git: BTreeMap<&String, &String> = env.iter().filter(|(k, _)| k.starts_with("GIT_CONFIG_")).collect();
        (git == Self::PushLocked.env(root).iter().collect()).then_some(Self::PushLocked)
    }

    fn env(self, root: &Path) -> BTreeMap<String, String> {
        match self {
            Self::Standard => BTreeMap::new(),
            Self::PushLocked => crate::data::next_input::push_lock_env(root, &[]),
        }
    }
}

/// Session variables for the `zeno` MCP server; the git settings belong to the process ([`Profile`]).
pub(super) fn mcp_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter().filter(|(k, _)| !k.starts_with("GIT_CONFIG_")).map(|(k, v)| (k.clone(), v.clone())).collect()
}

// ---------------------------------------------------------------------------
// Turn workers
// ---------------------------------------------------------------------------

static WORKERS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static WORKER_DONE: Condvar = Condvar::new();

/// One worker per session: a follow-up sent right after a stop waits until the stopped turn has really ended.
struct WorkerSlot(String);

impl WorkerSlot {
    fn enter(session_id: &str) -> Self {
        let mut running = lock(&WORKERS);
        while running.contains(session_id) {
            running = WORKER_DONE.wait(running).unwrap_or_else(|e| e.into_inner());
        }
        running.insert(session_id.to_string());
        Self(session_id.to_string())
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        lock(&WORKERS).remove(&self.0);
        WORKER_DONE.notify_all();
    }
}

/// Runs the turn on a thread of this process when its runner has a resident process. `None`: use a worker process.
pub(super) fn kick(root: &Path, session_id: &str) -> Option<crate::base::util::Result<()>> {
    let host = host()?;
    let meta = managed_cli::read_meta(root, session_id).ok().flatten()?;
    if !matches!(meta.runner_id.as_str(), "agy" | "claude" | "codex") { return None; }
    let (dir, sid) = (root.to_path_buf(), session_id.to_string());
    let spawned = thread::Builder::new().name(format!("runner-{sid}")).spawn(move || {
        let _slot = WorkerSlot::enter(&sid);
        run_guarded(&dir, &sid, || managed_cli::run_worker(&dir, &sid, host).map(|_| ()));
    });
    Some(match spawned {
        Ok(_) => {
            events::log(root, &format!("Runner worker (in-process {}) started for {session_id}", meta.runner_id));
            Ok(())
        }
        Err(e) => Err(format!("启动进程内 {} worker 失败：{e}", meta.runner_id)),
    })
}

/// A crashed worker process is noticed by its dead pid. A thread shares the server's pid, so its turn is closed here.
fn run_guarded(root: &Path, session_id: &str, work: impl FnOnce() -> crate::base::util::Result<()>) {
    let reason = match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(())) => return,
        Ok(Err(e)) => events::redact(&e, 240),
        Err(_) => "后台执行线程已异常退出".to_string(),
    };
    events::eprint("error", &format!("in-process worker {session_id} failed: {reason}"));
    let closed = crate::data::session_store::runner::update_meta(root, session_id, |meta| {
        if meta.state == SessionState::Running && meta.active_pid == Some(std::process::id()) {
            meta.state = SessionState::Failed;
            meta.active_pid = None;
            meta.error = Some(reason);
            meta.updated_at = crate::base::util::iso_now();
        }
        Ok(())
    });
    if let Err(e) = closed { events::log_error(root, &format!("failed turn of {session_id} not closed: {}", events::redact(&e, 240))); }
}

// ---------------------------------------------------------------------------
// Stop / timeout of one turn
// ---------------------------------------------------------------------------

/// Tells a turn loop when to ask its runner to stop, and how long it has been waiting for that.
pub struct TurnStop<'a> {
    cancel: Option<&'a (dyn Fn() -> bool + Sync)>,
    limit: Option<Duration>,
    started: Instant,
    asked: Option<Instant>,
    pub cancelled: bool,
    pub timed_out: bool,
}

impl<'a> TurnStop<'a> {
    pub fn new(cancel: Option<&'a (dyn Fn() -> bool + Sync)>, limit: Option<Duration>) -> Self {
        Self { cancel, limit: limit.filter(|l| !l.is_zero()), started: Instant::now(), asked: None, cancelled: false, timed_out: false }
    }

    /// True exactly once: the owner pressed stop or the time is up.
    pub fn due(&mut self) -> bool {
        if self.asked.is_some() { return false; }
        self.cancelled = self.cancel.is_some_and(|c| c());
        self.timed_out = !self.cancelled && self.limit.is_some_and(|l| self.started.elapsed() >= l);
        let due = self.stopped();
        if due { self.asked = Some(Instant::now()); }
        due
    }

    pub fn waited(&self) -> Option<Duration> { self.asked.map(|t| t.elapsed()) }

    pub fn stopped(&self) -> bool { self.cancelled || self.timed_out }
}

/// Owner messages meant for the turn that is running ([`super::turn_steers`]).
pub trait Steers {
    /// `(id, text)` of the messages not handed out yet.
    fn waiting(&mut self) -> Vec<(String, String)>;
    /// The engine took the message. `answered`: the reply that was already complete before it.
    fn delivered(&mut self, id: &str, answered: Option<&str>);
    /// The engine refused the message: it waits for the end of the turn.
    fn refused(&mut self, id: &str);
}

/// A turn that takes no messages.
impl Steers for () {
    fn waiting(&mut self) -> Vec<(String, String)> { vec![] }
    fn delivered(&mut self, _id: &str, _answered: Option<&str>) {}
    fn refused(&mut self, _id: &str) {}
}

// ---------------------------------------------------------------------------
// Child process
// ---------------------------------------------------------------------------

/// A child spoken to line by line over stdin / stdout.
pub struct ChildIo {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<(Child, ChildGroup)>>,
    stderr_tail: Mutex<String>,
}

impl ChildIo {
    pub fn spawn(mut cmd: Command, label: &str) -> Result<(Arc<Self>, ChildStdout), String> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        platform::configure_child(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("spawn {label} failed: {e}"))?;
        let group = ChildGroup::track_child(&child);
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let io = Arc::new(Self { stdin: Mutex::new(stdin), child: Mutex::new(Some((child, group))), stderr_tail: Mutex::default() });
        let Some(stdout) = stdout else {
            io.shutdown();
            return Err(format!("{label}: stdout unavailable"));
        };
        if let Some(mut pipe) = stderr {
            let tail = Arc::clone(&io);
            let _ = thread::Builder::new().name(format!("{label} stderr")).spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 { break; }
                    let mut text = lock(&tail.stderr_tail);
                    text.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if text.len() > STDERR_CAP {
                        let from = (text.len() - STDERR_CAP..text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
                        text.drain(..from);
                    }
                }
            });
        }
        Ok((io, stdout))
    }

    pub fn write_line(&self, line: &str) -> Result<(), String> {
        let mut guard = lock(&self.stdin);
        let pipe = guard.as_mut().ok_or("stdin is closed")?;
        pipe.write_all(format!("{}\n", line.trim_end_matches('\n')).as_bytes()).and_then(|()| pipe.flush()).map_err(|e| e.to_string())
    }

    pub fn stderr_tail(&self) -> String { lock(&self.stderr_tail).clone() }

    pub fn clear_stderr(&self) { lock(&self.stderr_tail).clear(); }

    /// Ends the whole process group (MCP servers and running shell commands too) and reaps the child.
    pub fn shutdown(&self) {
        let Some((mut child, group)) = lock(&self.child).take() else { return };
        group.terminate_graceful();
        if let Ok(mut pipe) = self.stdin.try_lock() { *pipe = None; }
        let deadline = Instant::now() + TERM_GRACE;
        while Instant::now() < deadline && !platform::child_has_exited(&child) {
            thread::sleep(Duration::from_millis(20));
        }
        // Not reaped yet, so the group id cannot belong to anyone else.
        group.kill_force();
        let _ = child.wait();
        let mut group = group;
        group.disarm();
    }
}

/// Reads `stdout` until it closes. Bytes that are not UTF-8 are replaced: they must not end the process.
pub fn read_lines(stdout: ChildStdout, name: String, mut on_line: impl FnMut(&str) + Send + 'static, on_end: impl FnOnce() + Send + 'static) -> Result<(), String> {
    thread::Builder::new().name(name).spawn(move || {
        let (mut reader, mut buf) = (BufReader::new(stdout), Vec::new());
        while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            on_line(&String::from_utf8_lossy(&buf));
            buf.clear();
        }
        on_end();
    }).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
