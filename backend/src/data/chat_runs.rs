//! The chat runs in flight in this process: who holds a session, how a running turn takes steers, and its log.
//! `crate::ask::chat` starts, steers and cancels runs.
use crate::{base::{runtime, util::s}, data::{chat_runlog::RunLog, records::chat::{QueueItem, SpawnItem}}};
use serde_json::{Value, json};
use std::{
    collections::HashMap, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct RunFlags { pub(crate) cancel: Arc<AtomicBool>, pub(crate) deleted: AtomicBool, steer: Mutex<SteerSlot>, handoff: Mutex<HandoffSlot> }

impl RunFlags {
    pub(crate) fn steer(&self) -> std::sync::MutexGuard<'_, SteerSlot> { self.steer.lock().unwrap_or_else(|e| e.into_inner()) }
    pub(crate) fn handoff(&self) -> std::sync::MutexGuard<'_, HandoffSlot> { self.handoff.lock().unwrap_or_else(|e| e.into_inner()) }
}

/// What `POST /api/chat/handoff_session` sent to the background for this run; `sealed` once `finalize_turn` took it.
#[derive(Default)]
pub(crate) struct HandoffSlot { pub(crate) sealed: bool, pub(crate) sent: Option<SpawnItem> }

/// How the running turn takes owner messages sent while it is still replying (`POST /api/chat/steer`).
#[derive(Default)]
pub(crate) enum SteerMode {
    /// Engine not started yet: steers wait in `pending` and ride along with the first engine request.
    #[default]
    Preparing,
    /// Fast Brain: `pending` is drained between tool-loop iterations.
    Fast,
    /// claude CLI: written straight to the run's live stdin.
    Claude(Arc<ClaudeSteerPipe>),
    /// agy / other CLIs: the client interrupts and restarts instead.
    Unsupported,
    /// The reply is finishing: new steers are deferred (the client queues them for after the turn).
    Closed,
}

#[derive(Default)]
pub(crate) struct SteerSlot {
    pub(crate) mode: SteerMode,
    /// Accepted (id, text) not yet handed to an engine.
    pub(crate) pending: Vec<(String, String)>,
    /// Every accepted steer this turn (id → owner text).
    pub(crate) accepted: HashMap<String, String>,
    /// The turn already produced a task card or draft: a steered "好" must never read as its approval.
    pub(crate) approval_locked: bool,
    pub(crate) started_iso: String,
    /// Steers taken from the queue (id and item, in the order they were sent): back to it unless the reply took them.
    pub(crate) queued: Vec<(String, QueueItem)>,
}

#[derive(Default)]
pub(crate) struct PendingTurns { pub(crate) count: usize, pub(crate) stop_at: Option<Instant> }

#[derive(Default)]
pub(crate) struct RunCoordinator { pub(crate) active: HashMap<String, Arc<RunFlags>>, pub(crate) pending: HashMap<String, PendingTurns>, pub(crate) logs: HashMap<String, Arc<RunLog>> }

static RUN_COORD: LazyLock<Mutex<RunCoordinator>> = LazyLock::new(|| Mutex::new(RunCoordinator::default()));

/// `f` never starts a store call: a store transaction may be waiting for the coordinator (`delete_session`).
pub(crate) fn with_coord<T>(f: impl FnOnce(&mut RunCoordinator) -> T) -> T { f(&mut RUN_COORD.lock().unwrap_or_else(|e| e.into_inner())) }

pub(crate) fn active_run(session_id: &str) -> Option<Arc<RunFlags>> { with_coord(|c| c.active.get(session_id).cloned()) }

/// A turn currently holds this session (claimed, possibly still preparing).
pub fn session_running(session_id: &str) -> bool { with_coord(|c| c.active.contains_key(session_id)) }

/// The session's live run log (also briefly after its terminal frame, until the run releases it).
pub fn run_log(session_id: &str) -> Option<Arc<RunLog>> { with_coord(|c| c.logs.get(session_id).cloned()) }

pub(crate) fn active_run_logs() -> Vec<Arc<RunLog>> {
    with_coord(|c| {
        c.logs.iter()
            .filter(|(sid, log)| !log.is_closed() && !c.active.get(*sid).is_some_and(|f| f.deleted.load(Ordering::Relaxed)))
            .map(|(_, log)| log.clone())
            .collect()
    })
}

/// A message that begins with `/` starts on a new line: Claude Code would take it for one of its own commands, and
/// `/clear` would empty the session behind Zeno's back. The model still loads a skill that is named like this.
pub fn not_a_command(text: &str) -> String { if text.starts_with('/') { format!("\n{text}") } else { text.into() } }

/// Silence after a `result` before a still-open steer stdin is closed anyway, so a missed close cannot hang the run.
/// Closing never loses a steer already written: claude still answers everything queued on stdin before it exits.
pub const STEER_IDLE_CLOSE: Duration = Duration::from_secs(2);

/// Owner messages injected into a running claude chat over its stream-json stdin, which is kept open for them.
/// A steer counts as delivered only when the CLI echoes it back (`--replay-user-messages`:
/// `{"type":"user","isReplay":true,"uuid":<our id>,...}`), which happens when the CLI actually consumes it — mid-turn
/// (absorbed into the running turn) or right after a `result` (answered in a follow-up turn with its own `result`).
/// stdin closes on a `result` once every written steer is acknowledged. That decision and every steer write happen
/// under the same lock, so nothing is written after the close (`send` then returns false and the caller defers it).
#[derive(Default)]
pub struct ClaudeSteerPipe { pub(crate) stdin: runtime::LiveStdin, state: std::sync::Mutex<SteerPipeState> }

#[derive(Default)]
struct SteerPipeState {
    written: Vec<String>,
    acked: std::collections::HashSet<String>,
    saw_result: bool,
    last_line: Option<Instant>,
    pooled: bool,
    pooled_closed: bool,
    queued: Vec<(String, String)>,
}

impl ClaudeSteerPipe {
    fn state(&self) -> std::sync::MutexGuard<'_, SteerPipeState> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }
    /// Routes subsequent `send` calls into the in-memory queue drained by the resident `claude_pool` turn loop.
    pub fn enable_pooled(&self) {
        let mut st = self.state();
        st.pooled = true;
        st.pooled_closed = false;
    }
    /// Restores direct `LiveStdin` mode when falling back from the resident pool to a one-shot CLI run.
    pub fn disable_pooled(&self) {
        let mut st = self.state();
        st.pooled = false;
        st.pooled_closed = false;
    }
    /// Drains steers queued while running on the resident pool.
    pub fn take_queued(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.state().queued)
    }
    /// Records that a queued steer was echoed back by the CLI (`isReplay: true`).
    pub fn mark_acked(&self, id: &str) {
        if !id.is_empty() { self.state().acked.insert(id.to_string()); }
    }
    /// Marks the pooled pipe closed so late steers are deferred rather than queued into a finished turn.
    pub fn close_pooled(&self) {
        self.state().pooled_closed = true;
    }
    /// One stream-json user message on the live stdin (or queued for the resident pool); false = already closed.
    pub fn send(&self, id: &str, text: &str) -> bool {
        let mut st = self.state();
        if st.pooled {
            if st.pooled_closed { return false; }
            st.queued.push((id.into(), text.into()));
            st.written.push(id.into());
            return true;
        }
        let line = format!("{}\n", json!({"type": "user", "uuid": id, "message": {"role": "user", "content": [{"type": "text", "text": not_a_command(text)}]}}));
        if !self.stdin.lock().write(&line) { return false; }
        st.written.push(id.into());
        true
    }
    pub fn is_closed(&self) -> bool {
        let st = self.state();
        if st.pooled { st.pooled_closed } else { self.stdin.lock().is_closed() }
    }
    /// Written steers the CLI never acknowledged (meaningful once the run is over).
    pub fn undelivered(&self) -> Vec<String> {
        let st = self.state();
        st.written.iter().filter(|id| !st.acked.contains(*id)).cloned().collect()
    }
    pub(crate) fn observe(&self, line: &str) {
        let mut st = self.state();
        st.last_line = Some(Instant::now());
        let trimmed = line.trim();
        let (replay, result) = (trimmed.contains("\"isReplay\""), trimmed.contains("\"result\""));
        if !trimmed.starts_with('{') || !(replay || result) { return; }
        let Ok(doc) = serde_json::from_str::<Value>(trimmed) else { return };
        match doc["type"].as_str() {
            Some("user") if doc["isReplay"] == true => { let id = s(&doc["uuid"]); if !id.is_empty() { st.acked.insert(id); } }
            Some("result") => {
                st.saw_result = true;
                if st.written.iter().all(|id| st.acked.contains(id)) { self.stdin.lock().close(); }
            }
            _ => {}
        }
    }
    pub(crate) fn tick(&self) {
        let st = self.state();
        if st.saw_result && st.last_line.is_some_and(|t| t.elapsed() >= STEER_IDLE_CLOSE) { self.stdin.lock().close(); }
    }
}
