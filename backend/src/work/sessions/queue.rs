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
use super::{Scope, dispatched, steer};
use crate::{
    base::{http::Http, i18n::Locale, util::{self, Result, iso_now, s}},
    data::{
        session_queue::{MAX_QUEUE_ITEMS, QueuedTurnItem, QueuedTurnView, SessionQueueView, dispatch_lock, drop_marks, load_queue, new_item_id, queue_lock, queue_path, read_stored, requeue_front_paused, take, unpause_if_present, valid_item_id, write_stored},
        todo_card,
    },
    work::dispatch_records::hooks as records,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn extract_attachment_names(root: &Path, domain: &str, body: &Value) -> Vec<String> {
    let mut names = Vec::new();
    for key in ["extra_inputs", "inputs"] {
        let Some(val) = body.get(key).filter(|v| v.is_array()) else { continue };
        if let Ok(parsed) = crate::engines::task_session::parse_inputs(val, true)
            && let Ok(resolved) = crate::engines::task_session::resolve_inputs(root, domain, &parsed)
        {
            for inp in resolved {
                if inp.is_owner_file() && !names.contains(&inp.name) {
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
    let mut text = util::redact_secrets(s(&body["message"]).trim());
    if text.is_empty() {
        if !has_inputs {
            return Err(crate::base::http::error(400, "消息内容不能为空"));
        }
        text = match crate::base::runtime::locale(root) {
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

/// What a finished turn did not take waits like any other message.
fn settle_marks(root: &Path, scope: &Scope) {
    let live = steer::live_key(root, scope);
    drop_marks(root, scope, |it| it.steer != live);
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
        // Another member of the crew is at work: it waits until the code is free (`dispatch::queue::drain_idle`).
        let Ok(_place) = crate::work::crews::hold(root, scope) else { return Ok(None) };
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
            Some(id) => dispatched::send_queued(root, scope, id, &popped.payload),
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

/// `GET /api/sessions/queue?domain=<d>&todo_id=<id>` (or `&proposal_id=<id>`)
pub fn get_api(root: &Path, domain: &str, todo_id: &str, proposal_id: &str) -> Result<Http> {
    let scope = match Scope::resolve(root, domain, todo_id, proposal_id)? {
        Ok(scope) => scope,
        Err(http) => return Ok(http),
    };
    let queue = load_queue(root, &scope);
    Ok((200, json!({"ok": true, "domain": scope.domain(), "todo_id": scope.todo_id(), "proposal_id": scope.proposal_id(), "queue": queue})))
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
    if !valid_item_id(&id) { return Ok(Err(crate::base::http::error(400, "排队消息 id 格式无效"))); }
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
    let inputs = ["inputs", "extra_inputs"].iter().filter_map(|k| item.payload.get(*k)).filter_map(|v| crate::engines::task_session::parse_inputs(v, true).ok()).flatten().collect();
    let view = {
        let _lock = queue_lock(root, &scope)?;
        let mut q = read_stored(root, &scope);
        let Some(slot) = q.items.iter_mut().find(|it| it.id == id) else { return Ok(not_found(&SessionQueueView::from(&q))) };
        if slot.steer.is_some() { return Ok(steering(&SessionQueueView::from(&q))); }
        *slot = item;
        write_stored(root, &scope, &q)?;
        SessionQueueView::from(&q)
    };
    if let Some(id) = dispatched { records::on_edited(root, &id, &text, inputs); }
    Ok((200, json!({"ok": true, "queue": view})))
}

/// `POST /api/sessions/queue/move {domain, todo_id | proposal_id, id, to}`: `to` is the new index, clamped.
pub fn move_api(root: &Path, body: &Value) -> Result<Http> {
    let (scope, id) = match item_arg(root, body)? {
        Ok(arg) => arg,
        Err(http) => return Ok(http),
    };
    let Some(to) = body["to"].as_i64() else { return Ok(crate::base::http::error(400, "to 格式无效")) };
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
    let _place = match scope.active(root).is_none().then(|| crate::work::crews::hold(root, &scope)).transpose() {
        Ok(place) => place,
        Err(why) => return Ok(crate::base::http::error_code(409, "crew_busy", why)),
    };
    let stopped = super::stop_active_turn(root, &scope);
    let (code, mut resp) = match item.dispatch_id() {
        Some(record) => dispatched::send_kept(root, &scope, record, &item.payload),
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
    if let Some(id) = item.dispatch_id() { records::on_recalled(root, id); }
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
