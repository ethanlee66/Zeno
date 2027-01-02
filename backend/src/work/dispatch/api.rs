//! HTTP endpoints of dispatches and child topics (shapes: design §12).
use super::{
    hooks, queue,
    store::{self, Refused},
    validate, views,
};
use crate::{
    base::{http::{Http, error, error_code, error_tr}, i18n, util::{self, Result, s}},
    data::{
        card_store, chat_log, chat_turns, crews, records::{chat::MAIN_SESSION_ID, dispatch::{Child, Dispatch, State}},
        session_queue,
    },
    work::sessions::{self, dispatched::target_refusal},
};
use serde_json::{Value, json};
use std::path::Path;

fn id_of(body: &Value) -> String { s(&body["id"]).trim().to_string() }
fn missing(root: &Path) -> Http { error_tr(root, 404, "dispatch_not_found", &[]) }
fn child_missing(root: &Path) -> Http { error_tr(root, 404, "child_not_found", &[]) }

/// `POST /api/chat/dispatch {nonce, items}` (loopback only, from the turn's `zeno-mcp`) →
/// `{results: [{child_id, dispatch_id, title, domain, state, reason?}]}`; a refused item has `state: "refused"`, no ids
/// and, when the workspace is the question, `candidates`. With `{nonce, crew}` it is `zeno_crew` ([`super::change_crew`]).
pub fn dispatch_api(root: &Path, body: &Value) -> Result<Http> {
    let nonce = s(&body["nonce"]).trim().to_string();
    if body["crew"].is_object() { return Ok((200, super::change_crew(root, &nonce, &body["crew"]))); }
    let items = body["items"].as_array().cloned().unwrap_or_default();
    Ok(match super::dispatch(root, &nonce, &items) {
        Ok(done) => {
            for f in done.iter().filter_map(|o| o.frame.clone()) { chat_turns::announce(&nonce, f); }
            (200, json!({"ok": true, "results": done.into_iter().map(|o| o.result).collect::<Vec<_>>()}))
        }
        Err((code, why)) => error_code(400, code, why),
    })
}

fn answer(root: &Path, id: &str) -> Result<Http> {
    Ok(match store::dispatch(root, id) {
        Some(d) => (200, json!({"ok": true, "dispatch": views::dispatch_view(&d)})),
        None => missing(root),
    })
}

/// `POST /api/chat/dispatch/stop {id}`: waiting work is dropped, a queued message is recalled, a running turn is stopped.
pub fn stop_api(root: &Path, body: &Value) -> Result<Http> {
    let id = id_of(body);
    let Some(d) = store::dispatch(root, &id) else { return Ok(missing(root)) };
    // Checked again in the transaction: it may be starting this very moment.
    let dropped = store::update(root, &id, |d| {
        if d.state != State::Waiting { return false; }
        (d.state, d.finished_at) = (State::Stopped, Some(store::now()));
        true
    });
    if dropped.is_some() { return answer(root, &id); }
    let child = store::child(root, &d.child_id);
    if d.state == State::Queued
        && let (Some(scope), Some(item)) = (queue::scope_of(root, &d), d.queue_item_id.as_deref())
        && session_queue::take(root, &scope, item)?.0.is_some()
    {
        hooks::on_recalled(root, &id);
        return answer(root, &id);
    }
    // Popped in the meantime, or running all along.
    let d = store::dispatch(root, &id).unwrap_or(d);
    match (d.state, child, d.proposal_id.as_deref()) {
        (State::Running, Some(c), Some(pid)) => {
            let (code, out) = sessions::stop_api(root, &json!({"domain": c.target.domain, "id": pid}))?;
            if code != 200 { return Ok((code, out)); }
            // The turn may have ended just before the stop; then the record already says how.
            if let Ok(Some(p)) = card_store::read_proposal(root, &c.target.domain, pid) { hooks::on_stopped(root, &p); }
            answer(root, &id)
        }
        (State::Sending | State::Queued | State::Waiting, ..) => Ok(error_tr(root, 409, "dispatch_starting", &[])),
        _ => Ok(error_tr(root, 409, "dispatch_ended", &[])),
    }
}

/// `POST /api/chat/dispatch/retry {id}`: the same message once more, as a new record of the same batch. A record can be
/// retried once: pressed twice (or on two devices) it runs once, and a retry that failed is retried itself.
pub fn retry_api(root: &Path, body: &Value) -> Result<Http> {
    let id = id_of(body);
    let Some(old) = store::dispatch(root, &id) else { return Ok(missing(root)) };
    if !old.state.retryable() { return Ok(error_tr(root, 409, "dispatch_not_retryable", &[])); }
    if let Some(key) = old.crew.as_ref().and_then(|c| crews::gone(root, &c.crew_id, &c.member_id)) { return Ok(error_code(409, "dispatch_refused", i18n::t(root, key, &[]))); }
    let Some(child) = store::child(root, &old.child_id) else { return Ok(child_missing(root)) };
    let scope = queue::scope_of(root, &old);
    if scope.is_none() && old.new.is_none() { return Ok(child_missing(root)); }
    if let Some(why) = target_refusal(root, scope.as_ref()) { return Ok(error_code(409, "dispatch_refused", why)); }
    let again = Dispatch {
        message: old.message.clone(), plan_only: old.plan_only, chat_session: child.parent_chat.clone(), run_id: old.run_id.clone(), index: old.index,
        context: old.context.clone(), inputs: old.inputs.clone(), new: old.new.clone(), child_id: child.id.clone(),
        crew: old.crew.as_ref().map(|c| c.again()), ..Default::default()
    };
    let d = match super::insert(root, &child.target, &child.title, again, Some(&id)) {
        Ok(d) => d,
        Err(Refused::NotRetryable) => return Ok(error_tr(root, 409, "dispatch_not_retryable", &[])),
        Err(Refused::AlreadyRetried) => return Ok(error_tr(root, 409, "dispatch_retried", &[])),
        Err(e) => return Ok(error_code(409, "dispatch_refused", super::refusal_text(root, e))),
    };
    queue::pump_async(root);
    answer(root, &d.id)
}

/// `GET /api/chat/child?id=` → `{child: ChildView, dispatches: [DispatchView]}`, newest last.
pub fn child_api(root: &Path, id: &str) -> Result<Http> {
    Ok(match views::child_detail(root, id.trim()) {
        Some(mut v) => { v["ok"] = json!(true); (200, v) }
        None => child_missing(root),
    })
}

fn change_child(root: &Path, body: &Value, f: impl FnOnce(&mut Child)) -> Result<Http> {
    let id = id_of(body);
    if store::update_child(root, &id, |c| { f(c); true }).is_none() { return Ok(child_missing(root)); }
    child_api(root, &id)
}
/// `POST /api/chat/children/seen {id}`: the owner has looked at the latest result.
pub fn seen_api(root: &Path, body: &Value) -> Result<Http> { change_child(root, body, |c| c.seen_at = Some(store::now())) }
/// `POST /api/chat/children/hide {id}`: off the list; the session and the to-do stay, and a new dispatch shows it again.
pub fn hide_api(root: &Path, body: &Value) -> Result<Http> { change_child(root, body, |c| c.hidden_at = Some(store::now())) }

/// `POST /api/chat/children/rename {id, title}`: 1 to 60 characters; a to-do's topic is named by the to-do.
pub fn rename_api(root: &Path, body: &Value) -> Result<Http> {
    let title = crate::base::util::redact_secrets(&util::clean(&s(&body["title"])));
    if title.is_empty() || title.chars().count() > validate::TITLE_MAX_CHARS { return Ok(error_tr(root, 400, "child_title", &[])); }
    let Some(c) = store::child(root, &id_of(body)) else { return Ok(child_missing(root)) };
    if c.target.todo_id.is_some() { return Ok(error(400, i18n::t(root, "err.child_title_todo", &[]))); }
    change_child(root, body, |c| c.title = title)
}

/// Adds each topic's `children` to the `GET /api/chat/sessions` listing.
pub fn add_children(root: &Path, listing: &mut Value) {
    let Some(rows) = listing["sessions"].as_array_mut() else { return };
    let mut by_topic = views::by_topic(root, |sid| sid == MAIN_SESSION_ID || chat_log::session_exists(root, sid));
    for row in rows.iter_mut() {
        let mine = by_topic.remove(row["id"].as_str().unwrap_or_default()).unwrap_or_default();
        row["children"] = json!(mine);
    }
    crate::work::crews::views::annotate(root, rows);
}
