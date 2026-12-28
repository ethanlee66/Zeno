//! Persistent server-side turn queue for unified `AgentSession` threads (`state/sessions/queues/`).
//!
//! When a turn is actively running and the owner presses `Enter` (`interrupt != true`), the message
//! (together with any model/workspace overrides and uploaded attachments) is persisted here. As soon
//! as the active turn completes, the worker or harvest hook pops the head item in FIFO order and
//! immediately continues the session (`--resume`). If a turn fails or is manually stopped, the queue
//! pauses (`paused = true`) so the owner can inspect, edit/remove queued items, or click Resume.
//!
//! One queue per [`Scope`]: a to-do, or a session without one. A message Ask Zeno dispatched carries its record id
//! (`payload.dispatch_id`), so the record follows it: running when popped, stopped when recalled, not started when it
//! cannot be sent (then it leaves the queue: a dispatch is never retried by itself).
//!
//! A message for the turn that is running waits here too until the engine takes it, see [`super::steer`].
use super::{Scope, steer};
use crate::{
    http::Http,
    brain::providers,
    dispatch,
    i18n::Locale,
    todo_card,
    util::{self, Lock, Result, iso_now, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
    /// Sanitized request payload replayed into [`super::send_now`] when popped.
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
struct StoredQueue {
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<String>,
    pub items: Vec<QueuedTurnItem>,
}

impl StoredQueue {
    /// At the end, or behind the other messages for the running turn.
    fn place(&mut self, item: QueuedTurnItem) {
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

fn new_item_id() -> String {
    let seq = ITEM_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = chrono::Utc::now().timestamp_millis();
    format!("qt_{ts:x}_{seq:03x}")
}

pub fn valid_item_id(id: &str) -> bool {
    let t = id.trim();
    t.len() >= 4 && t.len() <= 64 && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn queue_path(root: &Path, scope: &Scope) -> Option<PathBuf> { Some(root.join(QUEUES_DIR).join(format!("{}.json", scope.stem()?))) }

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
fn queue_lock(root: &Path, scope: &Scope) -> Result<Lock> { wait_lock(root, scope, "lock", 5.0, "会话队列正忙，请稍后重试") }

fn read_stored(root: &Path, scope: &Scope) -> StoredQueue {
    let Some(path) = queue_path(root, scope) else {
        return StoredQueue::default();
    };
    if !path.is_file() {
        return StoredQueue::default();
    }
    util::read_typed::<StoredQueue>(&path).ok().flatten().unwrap_or_default()
}

fn write_stored(root: &Path, scope: &Scope, q: &StoredQueue) -> Result<()> {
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

fn extract_attachment_names(root: &Path, domain: &str, body: &Value) -> Vec<String> {
    let mut names = Vec::new();
    for key in ["extra_inputs", "inputs"] {
        let Some(val) = body.get(key).filter(|v| v.is_array()) else { continue };
        if let Ok(parsed) = crate::task_session::parse_inputs(val, true)
            && let Ok(resolved) = crate::task_session::resolve_inputs(root, domain, &parsed)
        {
            for inp in resolved {
                if inp.source_kind == crate::attachments::KIND_UPLOAD && !names.contains(&inp.name) {
                    names.push(inp.name);
                }
            }
        }
    }
    names
}

/// The queued form of a request to [`super::send_as`], or the refusal.
fn build_item(root: &Path, scope: &Scope, body: &Value) -> std::result::Result<QueuedTurnItem, Http> {
    let has_inputs = body.get("inputs").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
        || body.get("extra_inputs").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let mut text = providers::redact_secrets(s(&body["message"]).trim());
    if text.is_empty() {
        if !has_inputs {
            return Err(crate::http::error(400, "消息内容不能为空"));
        }
        text = match crate::runtime::locale(root) {
            Locale::En => "Please inspect the attached files or screenshots and continue.".into(),
            Locale::ZhCn => "请查看附上的截图或文件并继续处理。".into(),
        };
    }
    let attachment_names = extract_attachment_names(root, scope.domain(), body);
    let mut clean_payload = body.clone();
    if let Some(obj) = clean_payload.as_object_mut() {
        obj.remove("interrupt");
        obj.remove("steer");
        // Clear proposal_id so popped turns resolve the latest active/executed proposal dynamically.
        if matches!(scope, Scope::Todo { .. }) { obj.remove("proposal_id"); }
    }
    let opt_str = |k: &str| {
        let v = s(&body[k]).trim().to_string();
        (!v.is_empty()).then_some(v)
    };
    Ok(QueuedTurnItem {
        id: new_item_id(),
        domain: scope.domain().to_string(),
        todo_id: scope.todo_id().unwrap_or_default().to_string(),
        proposal_id: scope.proposal_id().map(str::to_string),
        text,
        attachment_names,
        runner_id: opt_str("runner_id"),
        model: opt_str("model"),
        created_at: iso_now(),
        steer: None,
        payload: clean_payload,
    })
}

/// Appends a turn to `scope`'s persistent queue while a turn is running (or while paused). With `steer`, the mark of the
/// running turn, the message is to join that turn and goes ahead of the ones that wait for its end.
pub fn enqueue(root: &Path, scope: &Scope, body: &Value, steer: Option<String>) -> Result< std::result::Result<SessionQueueView, (u16, Value)> > {
    let item = match build_item(root, scope, body) {
        Ok(item) => QueuedTurnItem { steer, ..item },
        Err(http) => return Ok(Err(http)),
    };
    let _lock = queue_lock(root, scope)?;
    let mut q = read_stored(root, scope);
    if q.items.len() >= MAX_QUEUE_ITEMS {
        let view = SessionQueueView::from(&q);
        return Ok(Err((
            409,
            json!({
                "ok": false,
                "code": "queue_full",
                "error": format!("排队消息最多 {MAX_QUEUE_ITEMS} 条"),
                "queue": view,
            }),
        )));
    }
    q.place(item);
    write_stored(root, scope, &q)?;
    Ok(Ok(SessionQueueView::from(&q)))
}

/// Tells whether the queue file changed.
pub(super) type Stamp = Option<(SystemTime, u64)>;
pub(super) fn stamp(root: &Path, scope: &Scope) -> Stamp {
    let md = fs::metadata(queue_path(root, scope)?).ok()?;
    Some((md.modified().ok()?, md.len()))
}

/// The messages that are to join the turn `key`.
pub(super) fn marked(root: &Path, scope: &Scope, key: &str) -> Vec<QueuedTurnItem> {
    read_stored(root, scope).items.into_iter().filter(|it| it.steer.as_deref() == Some(key)).collect()
}

/// The message waits for the end of the turn after all.
pub(super) fn unmark(root: &Path, scope: &Scope, id: &str) { drop_marks(root, scope, |it| it.id == id); }

/// What a finished turn did not take waits like any other message.
fn settle_marks(root: &Path, scope: &Scope) {
    let live = steer::live_key(root, scope);
    drop_marks(root, scope, |it| it.steer != live);
}

fn drop_marks(root: &Path, scope: &Scope, which: impl Fn(&QueuedTurnItem) -> bool) {
    let Ok(_lock) = queue_lock(root, scope) else { return };
    let mut q = read_stored(root, scope);
    let mut changed = false;
    for it in q.items.iter_mut().filter(|it| it.steer.is_some() && which(it)) { (it.steer, changed) = (None, true); }
    if changed { let _ = write_stored(root, scope, &q); }
}

/// Marks a non-empty queue as paused when the running turn is manually stopped.
pub fn pause_if_non_empty(root: &Path, scope: &Scope, reason: &str) { pause_unless(root, scope, reason, || false); }

/// `skip` is asked under the queue lock.
fn pause_unless(root: &Path, scope: &Scope, reason: &str, skip: impl FnOnce() -> bool) {
    let Some(path) = queue_path(root, scope) else { return };
    if !path.is_file() {
        return;
    }
    settle_marks(root, scope);
    let Ok(_lock) = queue_lock(root, scope) else { return };
    let mut q = read_stored(root, scope);
    if q.items.is_empty() {
        let _ = fs::remove_file(&path);
        return;
    }
    if skip() { return; }
    q.paused = true;
    q.pause_reason = Some(reason.to_string());
    let _ = write_stored(root, scope, &q);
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

/// Called whenever a turn on `scope` reaches a terminal state (`completed` / `failed` / `cancelled`).
/// Fast O(1) no-op when no queue file exists. When `completed` and not paused, pops the next item and dispatches it.
pub fn on_turn_settled(root: &Path, scope: &Scope, status: &str) {
    let Some(path) = queue_path(root, scope) else { return };
    if !path.is_file() {
        return;
    }
    let normalized = status.trim().to_ascii_lowercase();
    if normalized != "completed" && normalized != "idle" && normalized != "done" {
        // A stopped turn may report its end only after the message that replaced it is running.
        pause_unless(root, scope, &normalized, || scope.active(root).is_some());
        return;
    }
    settle_marks(root, scope);
    let _ = drain_next_if_idle(root, scope);
}

/// Pops and dispatches the head item when the queue is unpaused and no turn is currently running on `scope`.
pub fn drain_next_if_idle(root: &Path, scope: &Scope) -> Result<Option<Value>> {
    let Some(path) = queue_path(root, scope) else { return Ok(None) };
    if !path.is_file() {
        return Ok(None);
    }
    let _dispatch_guard = dispatch_lock(root, scope)?;
    drain_next_under_dispatch_lock(root, scope)
}

/// Same as [`drain_next_if_idle`] when the caller already holds [`dispatch_lock`]. A dispatched message that cannot be
/// sent is dropped with its record, and the next one is tried; the owner's own goes back to the front, paused.
pub(crate) fn drain_next_under_dispatch_lock(root: &Path, scope: &Scope) -> Result<Option<Value>> {
    let Some(path) = queue_path(root, scope) else { return Ok(None) };
    loop {
        if !path.is_file() || scope.active(root).is_some() { return Ok(None); }
        let popped = {
            let _lock = queue_lock(root, scope)?;
            let mut q = read_stored(root, scope);
            if q.paused || q.items.is_empty() {
                if q.items.is_empty() {
                    let _ = fs::remove_file(&path);
                }
                return Ok(None);
            }
            let head = q.items.remove(0);
            write_stored(root, scope, &q)?;
            head
        };
        let sent = match popped.dispatch_id() {
            Some(id) => dispatch::send_queued(root, scope, id, &popped.payload),
            None => super::send_now(root, scope, &popped.payload, super::speaker_of(root, scope, &popped.payload)),
        };
        let error = match sent {
            Ok((200, resp)) if resp["ok"] == true => return Ok(Some(resp)),
            Ok((_, resp)) => s(&resp["error"]),
            Err(err) => err,
        };
        if popped.dispatch_id().is_some() { continue; }
        requeue_front_paused(root, scope, popped, if error.is_empty() { "dispatch_failed" } else { &error });
        return Ok(None);
    }
}

fn requeue_front_paused(root: &Path, scope: &Scope, item: QueuedTurnItem, reason: &str) {
    let Ok(_lock) = queue_lock(root, scope) else { return };
    let mut q = read_stored(root, scope);
    q.items.insert(0, item);
    q.paused = true;
    q.pause_reason = Some(util::clip(reason.trim(), 200));
    let _ = write_stored(root, scope, &q);
}

/// `GET /api/sessions/queue?domain=<d>&todo_id=<id>` (or `&proposal_id=<id>`)
pub fn get_api(root: &Path, domain: &str, todo_id: &str, proposal_id: &str) -> Result<Http> {
    let scope = match Scope::resolve(root, domain, todo_id, proposal_id)? {
        Ok(scope) => scope,
        Err(http) => return Ok(http),
    };
    let queue = load_queue(root, &scope);
    Ok((200, json!({"ok": true, "domain": scope.domain(), "todo_id": scope.todo_id(), "proposal_id": scope.proposal_id(), "queue": queue})))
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

fn steering(queue: &SessionQueueView) -> Http {
    (409, json!({"ok": false, "code": "steering", "error": "这条消息正在插入当前回复", "queue": queue}))
}

fn not_found(queue: &SessionQueueView) -> Http {
    (404, json!({"ok": false, "code": "not_found", "error": "排队消息不存在或已发送", "queue": queue}))
}

/// The queue and the item a request names, or the refusal.
fn item_arg(root: &Path, body: &Value) -> Result<std::result::Result<(Scope, String), Http>> {
    let scope = match Scope::from_body(root, body)? {
        Ok(scope) => scope,
        Err(http) => return Ok(Err(http)),
    };
    let id = s(&body["id"]).trim().to_string();
    if !valid_item_id(&id) { return Ok(Err(crate::http::error(400, "排队消息 id 格式无效"))); }
    Ok(Ok((scope, id)))
}

const MODEL_KEYS: &[&str] = &["runner_id", "provider", "model", "model_options", "model_source"];

/// `POST /api/sessions/queue/update {domain, todo_id | proposal_id, id, message, inputs | extra_inputs, …}`: changes a
/// waiting message in its place. Text and files are the new ones; the model stays unless the request names one.
pub fn update_api(root: &Path, body: &Value) -> Result<Http> {
    let (scope, id) = match item_arg(root, body)? {
        Ok(arg) => arg,
        Err(http) => return Ok(http),
    };
    let Some(old) = read_stored(root, &scope).items.into_iter().find(|it| it.id == id) else { return Ok(not_found(&load_queue(root, &scope))) };
    if old.steer.is_some() { return Ok(steering(&load_queue(root, &scope))); }
    let mut asked = body.clone();
    if let Some(o) = asked.as_object_mut() { o.retain(|k, _| !super::INTERNAL_KEYS.contains(&k.as_str()) && !matches!(k.as_str(), "id" | "interrupt" | "rewind_turn" | "proposal_id" | "card_action")); }
    let mut asked = super::with_default_model(root, &scope, &asked)?;
    let mut payload = old.payload.clone();
    if let (Some(payload), Some(asked)) = (payload.as_object_mut(), asked.as_object_mut()) {
        let new_model = MODEL_KEYS.iter().any(|k| asked.contains_key(*k));
        payload.retain(|k, _| match k.as_str() {
            "message" | "inputs" | "extra_inputs" | "suggestion" => false,
            k => !new_model || !MODEL_KEYS.contains(&k),
        });
        payload.append(asked);
    }
    let item = match build_item(root, &scope, &payload) {
        Ok(item) => QueuedTurnItem { id: old.id, created_at: old.created_at, ..item },
        Err(http) => return Ok(http),
    };
    let (dispatched, text) = (item.dispatch_id().map(str::to_string), item.text.clone());
    let inputs = ["inputs", "extra_inputs"].iter().filter_map(|k| item.payload.get(*k)).filter_map(|v| crate::task_session::parse_inputs(v, true).ok()).flatten().collect();
    let view = {
        let _lock = queue_lock(root, &scope)?;
        let mut q = read_stored(root, &scope);
        let Some(slot) = q.items.iter_mut().find(|it| it.id == id) else { return Ok(not_found(&SessionQueueView::from(&q))) };
        if slot.steer.is_some() { return Ok(steering(&SessionQueueView::from(&q))); }
        *slot = item;
        write_stored(root, &scope, &q)?;
        SessionQueueView::from(&q)
    };
    if let Some(id) = dispatched { dispatch::on_edited(root, &id, &text, inputs); }
    Ok((200, json!({"ok": true, "queue": view})))
}

/// `POST /api/sessions/queue/move {domain, todo_id | proposal_id, id, to}`: `to` is the new index, clamped.
pub fn move_api(root: &Path, body: &Value) -> Result<Http> {
    let (scope, id) = match item_arg(root, body)? {
        Ok(arg) => arg,
        Err(http) => return Ok(http),
    };
    let Some(to) = body["to"].as_i64() else { return Ok(crate::http::error(400, "to 格式无效")) };
    let _lock = queue_lock(root, &scope)?;
    let mut q = read_stored(root, &scope);
    let Some(at) = q.items.iter().position(|it| it.id == id) else { return Ok(not_found(&SessionQueueView::from(&q))) };
    if q.items[at].steer.is_some() { return Ok(steering(&SessionQueueView::from(&q))); }
    let first = q.items.iter().take_while(|it| it.steer.is_some()).count() as i64;
    util::move_item(&mut q.items, at, to.max(first));
    write_stored(root, &scope, &q)?;
    Ok((200, json!({"ok": true, "queue": SessionQueueView::from(&q)})))
}

/// `POST /api/sessions/queue/send_now {domain, todo_id | proposal_id, id}`: hands the message to the running turn when it
/// can join it (`mode: "steered"`), else stops that turn, if any, and sends the message; answers like
/// [`super::send_as`], with `mode: "interrupted"` when a turn was stopped. The message leaves the queue only after it
/// was sent.
pub fn send_now_api(root: &Path, body: &Value) -> Result<Http> {
    let (scope, id) = match item_arg(root, body)? {
        Ok(arg) => arg,
        Err(http) => return Ok(http),
    };
    super::settle_finished_turn(root, &scope);
    let _dispatch_guard = dispatch_lock(root, &scope)?;
    let Some(item) = read_stored(root, &scope).items.into_iter().find(|it| it.id == id) else { return Ok(not_found(&load_queue(root, &scope))) };
    if item.dispatch_id().is_none() && let Ok(key) = steer::target(root, &scope, &item.payload) {
        let _lock = queue_lock(root, &scope)?;
        let mut q = read_stored(root, &scope);
        let Some(at) = q.items.iter().position(|it| it.id == id) else { return Ok(not_found(&SessionQueueView::from(&q))) };
        if q.items[at].steer.is_none() {
            let item = QueuedTurnItem { steer: Some(key), ..q.items.remove(at) };
            q.place(item);
            write_stored(root, &scope, &q)?;
        }
        return Ok((200, json!({"ok": true, "mode": "steered", "queue": SessionQueueView::from(&q)})));
    }
    let stopped = super::stop_active_turn(root, &scope);
    let (code, mut resp) = match item.dispatch_id() {
        Some(record) => dispatch::send_kept(root, &scope, record, &item.payload),
        None => super::send_now(root, &scope, &item.payload, super::speaker_of(root, &scope, &item.payload)),
    }?;
    if code == 200 && resp["ok"] == true {
        take(root, &scope, &id)?;
        unpause_if_present(root, &scope);
        if stopped { resp["mode"] = json!("interrupted"); }
    }
    if let Some(obj) = resp.as_object_mut() { obj.insert("queue".into(), json!(load_queue(root, &scope))); }
    Ok((code, resp))
}

/// `POST /api/sessions/queue/remove {domain, todo_id | proposal_id, id}`: removes one queued turn and returns its text
/// so the UI can optionally restore it into the composer for editing.
pub fn remove_api(root: &Path, body: &Value) -> Result<Http> {
    let (scope, id) = match item_arg(root, body)? {
        Ok(arg) => arg,
        Err(http) => return Ok(http),
    };
    if read_stored(root, &scope).items.iter().any(|it| it.id == id && it.steer.is_some()) { return Ok(steering(&load_queue(root, &scope))); }
    let (removed, view) = take(root, &scope, &id)?;
    let Some(item) = removed else { return Ok(not_found(&view)) };
    if let Some(id) = item.dispatch_id() { dispatch::on_recalled(root, id); }
    if let (Some(action), Some(todo_id)) = (item.payload["card_action"].as_str(), scope.todo_id()) {
        todo_card::release_action(root, scope.domain(), todo_id, action)?;
    }
    Ok((200, json!({"ok": true, "removed": QueuedTurnView::from(&item), "queue": view})))
}

/// `POST /api/sessions/queue/resume {domain, todo_id | proposal_id}`: unpauses the queue and dispatches the next turn
/// immediately if idle.
pub fn resume_api(root: &Path, body: &Value) -> Result<Http> {
    let scope = match Scope::from_body(root, body)? {
        Ok(scope) => scope,
        Err(http) => return Ok(http),
    };
    {
        let _lock = queue_lock(root, &scope)?;
        let mut q = read_stored(root, &scope);
        q.paused = false;
        q.pause_reason = None;
        write_stored(root, &scope, &q)?;
    }
    let dispatched = drain_next_if_idle(root, &scope)?;
    let queue = load_queue(root, &scope);
    Ok((200, json!({
        "ok": true,
        "dispatched": dispatched.is_some(),
        "result": dispatched,
        "queue": queue,
    })))
}
