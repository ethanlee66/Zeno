//! The stored queue of messages that wait for a task session (`state/sessions/queues/`), one per [`Scope`]: its file, its
//! locks and what is in it. Sending what waits is `crate::work::sessions::queue`.
use crate::{base::util::{self, Lock, Result}, data::records::scope::Scope};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

pub const MAX_QUEUE_ITEMS: usize = 10;
const QUEUES_DIR: &str = "state/sessions/queues";
static ITEM_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueuedTurnItem {
    pub id: String,
    pub domain: String,
    pub todo_id: String,
    /// The session, in the queue of a session without a to-do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachment_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub created_at: String,
    /// The running turn this message is to join.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steer: Option<String>,
    /// Sanitized request payload replayed into `crate::work::sessions::send_now` when popped.
    #[serde(default)]
    pub payload: Value,
}

impl QueuedTurnItem {
    pub fn dispatch_id(&self) -> Option<&str> { self.payload["dispatch_id"].as_str().filter(|s| !s.is_empty()) }
}

/// Public view of a queued turn (omits internal `payload` blob while exposing recallable `inputs`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueuedTurnView {
    pub id: String,
    pub domain: String,
    pub todo_id: String,
    /// The session, in the queue of a session without a to-do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachment_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub created_at: String,
    /// The dispatch record of a message Ask Zeno queued.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dispatch_id: Option<String>,
    /// On its way into the running reply: it can no longer be changed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub steering: bool,
}

fn recallable_inputs_from_payload(payload: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for key in ["extra_inputs", "inputs"] {
        if let Some(arr) = payload.get(key).and_then(Value::as_array) {
            for item in arr {
                if !out.contains(item) {
                    out.push(item.clone());
                }
            }
        }
    }
    out
}

impl From<&QueuedTurnItem> for QueuedTurnView {
    fn from(item: &QueuedTurnItem) -> Self {
        Self {
            id: item.id.clone(),
            domain: item.domain.clone(),
            todo_id: item.todo_id.clone(),
            proposal_id: item.proposal_id.clone(),
            text: item.text.clone(),
            attachment_names: item.attachment_names.clone(),
            inputs: recallable_inputs_from_payload(&item.payload),
            runner_id: item.runner_id.clone(),
            model: item.model.clone(),
            created_at: item.created_at.clone(),
            dispatch_id: item.dispatch_id().map(str::to_string),
            steering: item.steer.is_some(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredQueue {
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<String>,
    pub items: Vec<QueuedTurnItem>,
}

impl StoredQueue {
    /// At the end, or behind the other messages for the running turn.
    pub fn place(&mut self, item: QueuedTurnItem) {
        let at = if item.steer.is_some() { self.items.iter().take_while(|it| it.steer.is_some()).count() } else { self.items.len() };
        self.items.insert(at, item);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionQueueView {
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<String>,
    pub items: Vec<QueuedTurnView>,
}

impl From<&StoredQueue> for SessionQueueView {
    fn from(q: &StoredQueue) -> Self {
        Self {
            paused: q.paused,
            pause_reason: q.pause_reason.clone(),
            items: q.items.iter().map(QueuedTurnView::from).collect(),
        }
    }
}

pub(crate) fn new_item_id() -> String {
    let seq = ITEM_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = chrono::Utc::now().timestamp_millis();
    format!("qt_{ts:x}_{seq:03x}")
}

pub fn valid_item_id(id: &str) -> bool {
    let t = id.trim();
    t.len() >= 4 && t.len() <= 64 && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn queue_path(root: &Path, scope: &Scope) -> Option<PathBuf> { Some(root.join(QUEUES_DIR).join(format!("{}.json", scope.stem()?))) }

fn wait_lock(root: &Path, scope: &Scope, ext: &str, secs: f64, busy: &str) -> Result<Lock> {
    let lp = root.join(QUEUES_DIR).join(format!("{}.{ext}", scope.stem().ok_or("会话作用域参数无效")?));
    if let Some(p) = lp.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    Lock::wait(&lp, secs)?.ok_or_else(|| busy.into())
}
pub(crate) fn dispatch_lock(root: &Path, scope: &Scope) -> Result<Lock> { wait_lock(root, scope, "dispatch.lock", 10.0, "当前会话正在派发中，请稍后重试") }
/// [`dispatch_lock`] when it is free.
pub(crate) fn try_dispatch_lock(root: &Path, scope: &Scope) -> Result<Lock> { wait_lock(root, scope, "dispatch.lock", 0.0, "当前会话正在派发中，请稍后重试") }
pub(crate) fn queue_lock(root: &Path, scope: &Scope) -> Result<Lock> { wait_lock(root, scope, "lock", 5.0, "会话队列正忙，请稍后重试") }

pub(crate) fn read_stored(root: &Path, scope: &Scope) -> StoredQueue {
    let Some(path) = queue_path(root, scope) else {
        return StoredQueue::default();
    };
    if !path.is_file() {
        return StoredQueue::default();
    }
    util::read_typed::<StoredQueue>(&path).ok().flatten().unwrap_or_default()
}

pub(crate) fn write_stored(root: &Path, scope: &Scope, q: &StoredQueue) -> Result<()> {
    let path = queue_path(root, scope).ok_or("队列作用域参数无效")?;
    if q.items.is_empty() {
        let _ = fs::remove_file(&path);
        return Ok(());
    }
    let val = serde_json::to_value(q).map_err(|e| e.to_string())?;
    util::write_json(&path, &val)
}

pub fn load_queue(root: &Path, scope: &Scope) -> SessionQueueView {
    SessionQueueView::from(&read_stored(root, scope))
}

/// Tells whether the queue file changed.
pub(crate) type Stamp = Option<(SystemTime, u64)>;
pub(crate) fn stamp(root: &Path, scope: &Scope) -> Stamp {
    let md = fs::metadata(queue_path(root, scope)?).ok()?;
    Some((md.modified().ok()?, md.len()))
}

/// The messages that are to join the turn `key`.
pub(crate) fn marked(root: &Path, scope: &Scope, key: &str) -> Vec<QueuedTurnItem> {
    read_stored(root, scope).items.into_iter().filter(|it| it.steer.as_deref() == Some(key)).collect()
}

/// The message waits for the end of the turn after all.
pub(crate) fn unmark(root: &Path, scope: &Scope, id: &str) { drop_marks(root, scope, |it| it.id == id); }

pub(crate) fn drop_marks(root: &Path, scope: &Scope, which: impl Fn(&QueuedTurnItem) -> bool) {
    let Ok(_lock) = queue_lock(root, scope) else { return };
    let mut q = read_stored(root, scope);
    let mut changed = false;
    for it in q.items.iter_mut().filter(|it| it.steer.is_some() && which(it)) { (it.steer, changed) = (None, true); }
    if changed { let _ = write_stored(root, scope, &q); }
}

/// Clears `paused` after an explicit owner interrupt-and-send so remaining queued items continue after the new turn.
/// Call it once that turn runs: from then on a late end of the stopped one no longer pauses the queue ([`on_turn_settled`]).
pub fn unpause_if_present(root: &Path, scope: &Scope) {
    let Some(path) = queue_path(root, scope) else { return };
    if !path.is_file() {
        return;
    }
    let Ok(_lock) = queue_lock(root, scope) else { return };
    let mut q = read_stored(root, scope);
    if q.paused {
        q.paused = false;
        q.pause_reason = None;
        let _ = write_stored(root, scope, &q);
    }
}

pub(crate) fn requeue_front_paused(root: &Path, scope: &Scope, item: QueuedTurnItem, reason: &str) {
    let Ok(_lock) = queue_lock(root, scope) else { return };
    let mut q = read_stored(root, scope);
    q.items.insert(0, item);
    q.paused = true;
    q.pause_reason = Some(util::clip(reason.trim(), 200));
    let _ = write_stored(root, scope, &q);
}

/// Takes one waiting message out of the queue (`None`: not there, or already sent).
pub(crate) fn take(root: &Path, scope: &Scope, id: &str) -> Result<(Option<QueuedTurnItem>, SessionQueueView)> {
    let _lock = queue_lock(root, scope)?;
    let mut q = read_stored(root, scope);
    let removed = q.items.iter().position(|it| it.id == id).map(|at| q.items.remove(at));
    if q.items.is_empty() {
        q.paused = false;
        q.pause_reason = None;
    }
    write_stored(root, scope, &q)?;
    Ok((removed, SessionQueueView::from(&q)))
}
