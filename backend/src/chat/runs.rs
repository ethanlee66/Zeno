//! Runs in flight: who holds a session, steering a running turn, and cancelling it.
use super::{SESSION_SEQ, SpawnItem, valid_session_id};
use crate::{brain::providers, chat_permissions, chat_queue::QueueItem, chat_runlog::RunLog, http::Http, i18n::Locale, prompts, util::{self, Result, s}};
use serde_json::{Value, json};
use std::{
    collections::HashMap, path::Path, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

const CANCEL_HANDOFF_WAIT: Duration = Duration::from_secs(5);
const MAX_STEERS_PER_TURN: usize = 5;
/// Small on purpose: steers are written to a CLI's stdin under a lock, so a full pipe must stay impossible.
pub(super) const STEER_MAX_CHARS: usize = 2000;

/// Engine-side framing of a steer (the stored record keeps the owner's plain text).
pub(super) fn steer_engine_text(loc: Locale, text: &str) -> String { format!("{}\n{text}", prompts::text(loc, "chat.steer_prefix")) }

#[derive(Default)]
pub(super) struct RunFlags { pub(super) cancel: Arc<AtomicBool>, pub(super) deleted: AtomicBool, steer: Mutex<SteerSlot>, handoff: Mutex<HandoffSlot> }

impl RunFlags {
    pub(super) fn steer(&self) -> std::sync::MutexGuard<'_, SteerSlot> { self.steer.lock().unwrap_or_else(|e| e.into_inner()) }
    pub(super) fn handoff(&self) -> std::sync::MutexGuard<'_, HandoffSlot> { self.handoff.lock().unwrap_or_else(|e| e.into_inner()) }
}

/// What `POST /api/chat/handoff_session` sent to the background for this run; `sealed` once `finalize_turn` took it.
#[derive(Default)]
pub(super) struct HandoffSlot { pub(super) sealed: bool, pub(super) sent: Option<SpawnItem> }

/// How the running turn takes owner messages sent while it is still replying (`POST /api/chat/steer`).
#[derive(Default)]
pub(super) enum SteerMode {
    /// Engine not started yet: steers wait in `pending` and ride along with the first engine request.
    #[default]
    Preparing,
    /// Fast Brain: `pending` is drained between tool-loop iterations.
    Fast,
    /// claude CLI: written straight to the run's live stdin.
    Claude(Arc<providers::ClaudeSteerPipe>),
    /// agy / other CLIs: the client interrupts and restarts instead.
    Unsupported,
    /// The reply is finishing: new steers are deferred (the client queues them for after the turn).
    Closed,
}

#[derive(Default)]
pub(super) struct SteerSlot {
    pub(super) mode: SteerMode,
    /// Accepted (id, text) not yet handed to an engine.
    pub(super) pending: Vec<(String, String)>,
    /// Every accepted steer this turn (id → owner text).
    pub(super) accepted: HashMap<String, String>,
    /// The turn already produced a task card or draft: a steered "好" must never read as its approval.
    pub(super) approval_locked: bool,
    pub(super) started_iso: String,
    /// Steers taken from the queue (id → item and its place): back to it unless the reply took them.
    pub(super) queued: HashMap<String, (usize, QueueItem)>,
}

#[derive(Clone, Debug)]
pub(super) struct DeliveredSteer { pub(super) id: String, pub(super) text: String, pub(super) at: usize }
#[derive(Default)]
pub(super) struct PendingTurns { count: usize, stop_at: Option<Instant> }
#[derive(Default)]
pub(super) struct RunCoordinator { pub(super) active: HashMap<String, Arc<RunFlags>>, pub(super) pending: HashMap<String, PendingTurns>, pub(super) logs: HashMap<String, Arc<RunLog>> }

static RUN_COORD: LazyLock<Mutex<RunCoordinator>> = LazyLock::new(|| Mutex::new(RunCoordinator::default()));
/// `f` never starts a store call: a store transaction may be waiting for the coordinator (`delete_session`).
pub(super) fn with_coord<T>(f: impl FnOnce(&mut RunCoordinator) -> T) -> T { f(&mut RUN_COORD.lock().unwrap_or_else(|e| e.into_inner())) }

pub struct ChatTicket { session_id: Option<String>, requested_at: Instant }

impl ChatTicket {
    pub fn new(body: &Value) -> Self {
        let sid = s(&body["session_id"]).trim().to_string();
        let session_id = valid_session_id(&sid).then_some(sid);
        if let Some(sid) = &session_id { with_coord(|c| c.pending.entry(sid.clone()).or_default().count += 1); }
        Self { session_id, requested_at: Instant::now() }
    }
    fn stop_requested(&self, session_id: &str) -> bool {
        self.session_id.as_deref() == Some(session_id)
            && with_coord(|c| c.pending.get(session_id).and_then(|p| p.stop_at).is_some_and(|at| at >= self.requested_at))
    }
}

impl Drop for ChatTicket {
    fn drop(&mut self) {
        if let Some(sid) = &self.session_id {
            with_coord(|c| if let Some(p) = c.pending.get_mut(sid) {
                p.count = p.count.saturating_sub(1);
                if p.count == 0 { c.pending.remove(sid); }
            });
        }
    }
}

pub(super) fn active_run(session_id: &str) -> Option<Arc<RunFlags>> { with_coord(|c| c.active.get(session_id).cloned()) }
/// A turn currently holds this session (claimed, possibly still preparing).
pub fn session_running(session_id: &str) -> bool { with_coord(|c| c.active.contains_key(session_id)) }
/// The session's live run log (also briefly after its terminal frame, until the run releases it).
pub fn run_log(session_id: &str) -> Option<Arc<RunLog>> { with_coord(|c| c.logs.get(session_id).cloned()) }
pub(super) fn active_run_logs() -> Vec<Arc<RunLog>> {
    with_coord(|c| {
        c.logs.iter()
            .filter(|(sid, log)| !log.is_closed() && !c.active.get(*sid).is_some_and(|f| f.deleted.load(Ordering::Relaxed)))
            .map(|(_, log)| log.clone())
            .collect()
    })
}

/// RFC 4122 v4 layout (the claude CLI echoes the `uuid` we send with each injected message).
fn steer_uuid() -> String {
    let mut hex: Vec<char> = crate::mcp::binding::new_run_token()
        .unwrap_or_else(|_| util::sha256(format!("{:?}{}", Instant::now(), SESSION_SEQ.fetch_add(1, Ordering::Relaxed)), 32))
        .chars().take(32).collect();
    hex[12] = '4';
    hex[16] = ['8', '9', 'a', 'b'][hex[16].to_digit(16).unwrap_or(0) as usize % 4];
    let h: String = hex.into_iter().collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn steer_refusal(status: u16, code: &str, msg: &str) -> Result<Http> { Ok((status, json!({"ok": false, "code": code, "error": msg}))) }

/// `POST /api/chat/steer {session_id, message}`: hands a text-only owner message to the session's running reply.
/// claude absorbs it on its live stdin, Fast Brain between tool steps; agy is `unsupported` (the client interrupts and
/// restarts). Refused while a tool approval is pending, once the turn made a task card / draft (human-in-the-loop), with
/// attachments, or when nothing runs. A steer never changes the turn's owner start intent or evidence marker: both are
/// computed once from the turn's first message (so a steered "开始改" cannot auto-start a task card).
pub fn steer_run(root: &Path, body: &Value) -> Result<Http> { steer(root, body, None) }

/// Steers with the queue's item at `place`; the caller holds the queue lock and removes the item once accepted.
pub(crate) fn steer_queued(root: &Path, sid: &str, place: usize, item: &QueueItem) -> Result<Http> {
    steer(root, &json!({"session_id": sid, "message": item.text, "attachment_ids": item.attachment_ids}), Some((place, item)))
}

fn steer(root: &Path, body: &Value, queued: Option<(usize, &QueueItem)>) -> Result<Http> {
    let sid = s(&body["session_id"]).trim().to_string();
    if !valid_session_id(&sid) { return Ok(crate::http::error_tr(root, 400, "invalid_session_id", &[])); }
    if ["attachments", "attachment_ids"].iter().any(|k| body[*k].as_array().is_some_and(|a| !a.is_empty())) {
        return steer_refusal(400, "has_attachments", "插入当前回复只支持文字，带附件的消息已改为排队");
    }
    let text = s(&body["message"]).trim().to_string();
    if text.is_empty() { return Ok(crate::http::error(400, "message 不能为空")); }
    if text.chars().count() > STEER_MAX_CHARS { return steer_refusal(400, "too_long", &format!("插入的消息不能超过 {STEER_MAX_CHARS} 字，已改为排队")); }
    let Some(flags) = active_run(&sid).filter(|f| !f.cancel.load(Ordering::Relaxed)) else {
        return steer_refusal(409, "no_active_run", "当前没有进行中的回复");
    };
    if chat_permissions::broker().has_pending(&sid) {
        return steer_refusal(409, "pending_permission", "当前回复正在等你审批工具调用，消息已改为排队");
    }
    let started = flags.steer().started_iso.clone();
    let drafted = !started.is_empty() && !crate::outbox::created_since(root, &started).is_empty();
    let mut slot = flags.steer();
    if slot.approval_locked || drafted {
        return steer_refusal(409, "has_pending_approval", "当前回复已生成待你确认的卡片或草稿，消息已改为排队，避免被当作确认");
    }
    if slot.accepted.len() >= MAX_STEERS_PER_TURN { return steer_refusal(409, "steer_limit", "本轮插入的消息已达上限，已改为排队"); }
    let id = steer_uuid();
    let deferred = || steer_refusal(409, "deferred", "本轮回复即将结束，消息已改为排队");
    match &slot.mode {
        SteerMode::Unsupported => return steer_refusal(409, "unsupported", "当前引擎不支持在回复中插入消息"),
        SteerMode::Closed => return deferred(),
        SteerMode::Claude(pipe) => if !pipe.send(&id, &steer_engine_text(crate::runtime::locale(root), &text)) { return deferred(); },
        SteerMode::Preparing | SteerMode::Fast => slot.pending.push((id.clone(), text.clone())),
    }
    slot.accepted.insert(id.clone(), text);
    if let Some((place, item)) = queued { slot.queued.insert(id.clone(), (place, item.clone())); }
    Ok((200, json!({"ok": true, "steer_id": id, "mode": "steer"})))
}

pub(crate) struct RunCancel { pub(super) session_id: String, pub(super) flags: Arc<RunFlags> }

impl RunCancel {
    pub(super) fn try_claim(session_id: &str) -> Option<Self> {
        with_coord(|c| {
            if c.active.contains_key(session_id) { return None; }
            let flags = Arc::new(RunFlags::default());
            c.active.insert(session_id.into(), flags.clone());
            Some(Self { session_id: session_id.into(), flags })
        })
    }
    pub(super) fn claim(session_id: &str, ticket: &ChatTicket) -> Option<Self> {
        let start = Instant::now();
        loop {
            if let Some(claim) = Self::try_claim(session_id) {
                if ticket.stop_requested(session_id) { claim.flags.cancel.store(true, Ordering::Relaxed); }
                return Some(claim);
            }
            if !active_run(session_id).is_none_or(|f| f.cancel.load(Ordering::Relaxed)) || start.elapsed() >= CANCEL_HANDOFF_WAIT {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    pub(super) fn is_cancelled(&self) -> bool { self.flags.cancel.load(Ordering::Relaxed) || crate::runtime::cancelled() }
    pub(super) fn is_deleted(&self) -> bool { self.flags.deleted.load(Ordering::Relaxed) }
}

impl Drop for RunCancel {
    fn drop(&mut self) {
        with_coord(|c| if c.active.get(&self.session_id).is_some_and(|f| Arc::ptr_eq(f, &self.flags)) { c.active.remove(&self.session_id); });
    }
}

#[cfg(test)]
pub(super) fn cancel_session_run(session_id: &str) -> bool { cancel_session_run_with(session_id, None) }

/// `reason: Some("replace")` marks the client's interrupt-and-restart (steer fallback): it does not pause the queue.
pub fn cancel_session_run_with(session_id: &str, reason: Option<&str>) -> bool {
    with_coord(|c| {
        let pending = match c.pending.get_mut(session_id) {
            Some(p) if p.count > 0 => { p.stop_at = Some(Instant::now()); true }
            _ => false,
        };
        let running = c.active.get(session_id).is_some_and(|f| { f.cancel.store(true, Ordering::Relaxed); true });
        if running && let Some(log) = c.logs.get(session_id) { log.set_cancel_reason(reason); }
        running || pending
    })
}

/// Whether the session's run waits for the owner: a tool approval, a draft or a question.
pub(crate) fn run_needs_owner(root: &Path, session_id: &str) -> bool {
    if chat_permissions::broker().has_pending(session_id) { return true; }
    if run_log(session_id).is_some_and(|l| { let o = l.outcome(); o.draft || o.choice }) { return true; }
    let Some(flags) = active_run(session_id) else { return false };
    let (locked, started) = { let slot = flags.steer(); (slot.approval_locked, slot.started_iso.clone()) };
    locked || (!started.is_empty() && !crate::outbox::created_since(root, &started).is_empty())
}

/// Stops the session's run for a queued message the owner wants sent now; `false` when none is running. The queue
/// learns the reason from the run's log, so a run that is still preparing gets a moment to open it.
pub(crate) fn interrupt_for_queue(session_id: &str) -> bool {
    let start = Instant::now();
    while session_running(session_id) && run_log(session_id).is_none() && start.elapsed() < CANCEL_HANDOFF_WAIT {
        std::thread::sleep(Duration::from_millis(20));
    }
    with_coord(|c| {
        let Some(flags) = c.active.get(session_id) else { return false };
        flags.cancel.store(true, Ordering::Relaxed);
        if let Some(log) = c.logs.get(session_id) { log.set_cancel_reason(Some(crate::chat_queue::SEND_NOW)); }
        true
    })
}

pub fn cancel_run(body: &Value) -> Result<Http> {
    let id = s(&body["session_id"]).trim().to_string();
    if !valid_session_id(&id) { return Ok(crate::http::error_code(400, "invalid_session_id", "session_id 格式无效")); }
    let reason = (s(&body["reason"]).trim() == "replace").then_some("replace");
    if cancel_session_run_with(&id, reason) {
        Ok((200, json!({"ok": true, "cancelled": true, "session_id": id})))
    } else {
        Ok((404, json!({"ok": false, "code": "not_running", "error": "没有进行中的对话"})))
    }
}
