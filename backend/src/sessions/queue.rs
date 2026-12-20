//! Persistent server-side turn queue for unified `AgentSession` threads (`state/sessions/queues/`).
//!
//! When a turn is actively running and the owner presses `Enter` (`interrupt != true`), the message
//! (together with any model/workspace overrides and uploaded attachments) is persisted here. As soon
//! as the active turn completes, the worker or harvest hook pops the head item in FIFO order and
//! immediately continues the session (`--resume`). If a turn fails or is manually stopped, the queue
//! pauses (`paused = true`) so the owner can inspect, edit/remove queued items, or click Resume.
use crate::{
    api::Http,
    artifacts,
    brain::providers,
    i18n::Locale,
    proposals,
    todos::Todos,
    util::{self, Lock, Result, iso_now, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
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
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachment_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub created_at: String,
    /// Sanitized request payload replayed into `proposals::todo_ade_send_direct` when popped.
    #[serde(default)]
    pub payload: Value,
}

/// Public view of a queued turn (omits internal `payload` blob while exposing recallable `inputs`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueuedTurnView {
    pub id: String,
    pub domain: String,
    pub todo_id: String,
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
            text: item.text.clone(),
            attachment_names: item.attachment_names.clone(),
            inputs: recallable_inputs_from_payload(&item.payload),
            runner_id: item.runner_id.clone(),
            model: item.model.clone(),
            created_at: item.created_at.clone(),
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

fn scope_stem(domain: &str, todo_id: &str) -> Option<String> {
    if !util::valid_store_id(domain) || !artifacts::valid_todo_id(todo_id) {
        return None;
    }
    Some(format!("todo__{domain}__{todo_id}"))
}

fn queue_path(root: &Path, domain: &str, todo_id: &str) -> Option<PathBuf> {
    Some(root.join(QUEUES_DIR).join(format!("{}.json", scope_stem(domain, todo_id)?)))
}

fn lock_path(root: &Path, domain: &str, todo_id: &str) -> Option<PathBuf> {
    Some(root.join(QUEUES_DIR).join(format!("{}.lock", scope_stem(domain, todo_id)?)))
}

fn dispatch_lock_path(root: &Path, domain: &str, todo_id: &str) -> Option<PathBuf> {
    Some(root.join(QUEUES_DIR).join(format!("{}.dispatch.lock", scope_stem(domain, todo_id)?)))
}

pub(crate) fn dispatch_lock(root: &Path, domain: &str, todo_id: &str) -> Result<Lock> {
    let lp = dispatch_lock_path(root, domain, todo_id).ok_or("会话作用域参数无效")?;
    if let Some(p) = lp.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    Lock::wait(&lp, 10.0)?.ok_or_else(|| "当前待办会话正在派发中，请稍后重试".into())
}

fn queue_lock(root: &Path, domain: &str, todo_id: &str) -> Result<Lock> {
    let lp = lock_path(root, domain, todo_id).ok_or("队列作用域参数无效")?;
    if let Some(p) = lp.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    Lock::wait(&lp, 5.0)?.ok_or_else(|| "会话队列正忙，请稍后重试".into())
}

fn read_stored(root: &Path, domain: &str, todo_id: &str) -> StoredQueue {
    let Some(path) = queue_path(root, domain, todo_id) else {
        return StoredQueue::default();
    };
    if !path.is_file() {
        return StoredQueue::default();
    }
    util::read_typed::<StoredQueue>(&path).ok().flatten().unwrap_or_default()
}

fn write_stored(root: &Path, domain: &str, todo_id: &str, q: &StoredQueue) -> Result<()> {
    let path = queue_path(root, domain, todo_id).ok_or("队列作用域参数无效")?;
    if q.items.is_empty() {
        let _ = fs::remove_file(&path);
        return Ok(());
    }
    let val = serde_json::to_value(q).map_err(|e| e.to_string())?;
    util::write_json(&path, &val)
}

pub fn load_todo_queue(root: &Path, domain: &str, todo_id: &str) -> SessionQueueView {
    SessionQueueView::from(&read_stored(root, domain, todo_id))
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

/// Appends a turn to `(domain, todo_id)`'s persistent queue while a turn is running (or while paused).
pub fn enqueue_todo(root: &Path, domain: &str, todo_id: &str, body: &Value) -> Result< std::result::Result<SessionQueueView, (u16, Value)> > {
    let has_inputs = body.get("inputs").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
        || body.get("extra_inputs").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let mut text = providers::redact_secrets(s(&body["message"]).trim());
    if text.is_empty() {
        if !has_inputs {
            return Ok(Err(crate::api::error(400, "消息内容不能为空")));
        }
        text = match crate::runtime::locale(root) {
            Locale::En => "Please inspect the attached files or screenshots and continue.".into(),
            Locale::ZhCn => "请查看附上的截图或文件并继续处理。".into(),
        };
    }
    let attachment_names = extract_attachment_names(root, domain, body);
    let mut clean_payload = body.clone();
    if let Some(obj) = clean_payload.as_object_mut() {
        obj.remove("interrupt");
        // Clear proposal_id so popped turns resolve the latest active/executed proposal dynamically.
        obj.remove("proposal_id");
    }
    let opt_str = |k: &str| {
        let v = s(&body[k]).trim().to_string();
        (!v.is_empty()).then_some(v)
    };
    let item = QueuedTurnItem {
        id: new_item_id(),
        domain: domain.to_string(),
        todo_id: todo_id.to_string(),
        text,
        attachment_names,
        runner_id: opt_str("runner_id"),
        model: opt_str("model"),
        created_at: iso_now(),
        payload: clean_payload,
    };

    let _lock = queue_lock(root, domain, todo_id)?;
    let mut q = read_stored(root, domain, todo_id);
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
    q.items.push(item);
    write_stored(root, domain, todo_id, &q)?;
    Ok(Ok(SessionQueueView::from(&q)))
}

/// Marks a non-empty queue as paused when the running turn is manually stopped or fails.
pub fn pause_if_non_empty(root: &Path, domain: &str, todo_id: &str, reason: &str) {
    let Some(path) = queue_path(root, domain, todo_id) else { return };
    if !path.is_file() {
        return;
    }
    let Ok(_lock) = queue_lock(root, domain, todo_id) else { return };
    let mut q = read_stored(root, domain, todo_id);
    if q.items.is_empty() {
        let _ = fs::remove_file(&path);
        return;
    }
    q.paused = true;
    q.pause_reason = Some(reason.to_string());
    let _ = write_stored(root, domain, todo_id, &q);
}

/// Clears `paused` after an explicit owner interrupt-and-send so remaining queued items continue after the new turn.
pub fn unpause_if_present(root: &Path, domain: &str, todo_id: &str) {
    let Some(path) = queue_path(root, domain, todo_id) else { return };
    if !path.is_file() {
        return;
    }
    let Ok(_lock) = queue_lock(root, domain, todo_id) else { return };
    let mut q = read_stored(root, domain, todo_id);
    if q.paused {
        q.paused = false;
        q.pause_reason = None;
        let _ = write_stored(root, domain, todo_id, &q);
    }
}

/// Called whenever a turn on `(domain, todo_id)` reaches a terminal state (`completed` / `failed` / `cancelled`).
/// Fast O(1) no-op when no queue file exists. When `completed` and not paused, pops the next item and dispatches it.
pub fn on_todo_turn_settled(root: &Path, domain: &str, todo_id: &str, status: &str) {
    let Some(path) = queue_path(root, domain, todo_id) else { return };
    if !path.is_file() {
        return;
    }
    let normalized = status.trim().to_ascii_lowercase();
    if normalized != "completed" && normalized != "idle" && normalized != "done" {
        pause_if_non_empty(root, domain, todo_id, &normalized);
        return;
    }
    let _ = drain_next_if_idle(root, domain, todo_id);
}

/// Pops and dispatches the head item when the queue is unpaused and no turn is currently running on `(domain, todo_id)`.
pub fn drain_next_if_idle(root: &Path, domain: &str, todo_id: &str) -> Result<Option<Value>> {
    let Some(path) = queue_path(root, domain, todo_id) else { return Ok(None) };
    if !path.is_file() {
        return Ok(None);
    }
    let _dispatch_guard = dispatch_lock(root, domain, todo_id)?;
    drain_next_under_dispatch_lock(root, domain, todo_id)
}

/// Same as [`drain_next_if_idle`] when the caller already holds [`dispatch_lock`].
pub(crate) fn drain_next_under_dispatch_lock(root: &Path, domain: &str, todo_id: &str) -> Result<Option<Value>> {
    let Some(path) = queue_path(root, domain, todo_id) else { return Ok(None) };
    if !path.is_file() {
        return Ok(None);
    }
    if proposals::active_session_for_todo(root, domain, todo_id).is_some() {
        return Ok(None);
    }
    let popped = {
        let _lock = queue_lock(root, domain, todo_id)?;
        let mut q = read_stored(root, domain, todo_id);
        if q.paused || q.items.is_empty() {
            if q.items.is_empty() {
                let _ = fs::remove_file(&path);
            }
            return Ok(None);
        }
        let head = q.items.remove(0);
        write_stored(root, domain, todo_id, &q)?;
        head
    };

    match proposals::todo_ade_send_direct(root, &popped.payload) {
        Ok((200, resp)) if resp["ok"] == true => Ok(Some(resp)),
        Ok((_, resp)) => {
            let err_text = s(&resp["error"]);
            requeue_front_paused(root, domain, todo_id, popped, if err_text.is_empty() { "dispatch_failed" } else { &err_text });
            Ok(None)
        }
        Err(err) => {
            requeue_front_paused(root, domain, todo_id, popped, &err);
            Ok(None)
        }
    }
}

fn requeue_front_paused(root: &Path, domain: &str, todo_id: &str, item: QueuedTurnItem, reason: &str) {
    let Ok(_lock) = queue_lock(root, domain, todo_id) else { return };
    let mut q = read_stored(root, domain, todo_id);
    q.items.insert(0, item);
    q.paused = true;
    q.pause_reason = Some(util::clip(reason.trim(), 200));
    let _ = write_stored(root, domain, todo_id, &q);
}

fn resolve_todo_scope(root: &Path, raw_domain: &str, raw_todo_id: &str) -> Result<std::result::Result<(String, String), Http>> {
    let store = Todos::new(root);
    let Some(domain) = store.lookup(raw_domain.trim())? else {
        return Ok(Err(crate::api::error(400, "domain 必须为单一明确域")));
    };
    let todo_id = raw_todo_id.trim().to_string();
    if !artifacts::valid_todo_id(&todo_id) {
        return Ok(Err(crate::api::error(400, "todo_id 格式无效")));
    }
    if store.get(&domain, &todo_id)?.is_none() {
        return Ok(Err(crate::api::error(404, format!("todo_id {todo_id} 不属于域 {domain}"))));
    }
    Ok(Ok((domain, todo_id)))
}

/// `GET /api/sessions/queue?domain=<d>&todo_id=<id>`
pub fn get_api(root: &Path, raw_domain: &str, raw_todo_id: &str) -> Result<Http> {
    let (domain, todo_id) = match resolve_todo_scope(root, raw_domain, raw_todo_id)? {
        Ok(pair) => pair,
        Err(http) => return Ok(http),
    };
    let queue = load_todo_queue(root, &domain, &todo_id);
    Ok((200, json!({"ok": true, "domain": domain, "todo_id": todo_id, "queue": queue})))
}

/// `POST /api/sessions/queue/remove {domain, todo_id, id}`: removes one queued turn and returns its text so the UI
/// can optionally restore it into the composer for editing.
pub fn remove_api(root: &Path, body: &Value) -> Result<Http> {
    let (domain, todo_id) = match resolve_todo_scope(root, &s(&body["domain"]), &s(&body["todo_id"]))? {
        Ok(pair) => pair,
        Err(http) => return Ok(http),
    };
    let id = s(&body["id"]).trim().to_string();
    if !valid_item_id(&id) {
        return Ok(crate::api::error(400, "排队消息 id 格式无效"));
    }
    let (removed, view) = {
        let _lock = queue_lock(root, &domain, &todo_id)?;
        let mut q = read_stored(root, &domain, &todo_id);
        let pos = q.items.iter().position(|it| it.id == id);
        let removed = pos.map(|idx| QueuedTurnView::from(&q.items.remove(idx)));
        if q.items.is_empty() {
            q.paused = false;
            q.pause_reason = None;
        }
        write_stored(root, &domain, &todo_id, &q)?;
        (removed, SessionQueueView::from(&q))
    };
    let Some(removed_item) = removed else {
        return Ok((404, json!({"ok": false, "code": "not_found", "error": "排队消息不存在或已发送", "queue": view})));
    };
    Ok((200, json!({"ok": true, "removed": removed_item, "queue": view})))
}

/// `POST /api/sessions/queue/resume {domain, todo_id}`: unpauses the queue and dispatches the next turn immediately if idle.
pub fn resume_api(root: &Path, body: &Value) -> Result<Http> {
    let (domain, todo_id) = match resolve_todo_scope(root, &s(&body["domain"]), &s(&body["todo_id"]))? {
        Ok(pair) => pair,
        Err(http) => return Ok(http),
    };
    {
        let _lock = queue_lock(root, &domain, &todo_id)?;
        let mut q = read_stored(root, &domain, &todo_id);
        q.paused = false;
        q.pause_reason = None;
        write_stored(root, &domain, &todo_id, &q)?;
    }
    let dispatched = drain_next_if_idle(root, &domain, &todo_id)?;
    let queue = load_todo_queue(root, &domain, &todo_id);
    Ok((200, json!({
        "ok": true,
        "dispatched": dispatched.is_some(),
        "result": dispatched,
        "queue": queue,
    })))
}
