//! A message Ask Zeno dispatched, on its way into a session: whether it can go there now, and its record
//! (`crate::work::dispatch_records`) while it is sent.
use super::Scope;
use crate::{
    base::{events, http::Http, util::{Lock, Result, s}},
    data::{records::{card::ActionProposal, dispatch::{Dispatch, State}}, todos::Todos},
    engines::runners,
    work::{dispatch_records::{self as store, hooks, refused as text}, proposals::{Relay, Speaker}},
};
use serde_json::Value;
use std::path::Path;

pub(crate) fn invalid_text(root: &Path, error: &str) -> String { text(root, "invalid", &[("error", &events::redact(error, 200))]) }

/// The runner that takes the message (`None`: the active one) accepts dispatched work.
fn runner_refusal(root: &Path, runner: Option<&str>) -> Option<String> {
    let id = runner.map(str::trim).filter(|r| !r.is_empty()).map_or_else(|| runners::active_runner_id(root), str::to_string);
    if !runners::allow_spawn(root, &id) { return Some(text(root, "runner", &[("runner", &id)])); }
    let e = runners::check_runner_available(root, &id).err()?;
    Some(text(root, "runner_unavailable", &[("runner", &id), ("error", &events::redact(&e, 160))]))
}

fn runner_of(p: &ActionProposal) -> Option<&str> { p.receipt.as_ref().map(|r| r.runner_id.as_str()) }

/// What has to hold when an item is accepted and again when its turn comes: the to-do is open, the session can be
/// continued, the runner accepts the work. `None` scope: a new topic.
pub(crate) fn target_refusal(root: &Path, scope: Option<&Scope>) -> Option<String> {
    let current = match scope.map(|s| s.current_session(root)) {
        None => return runner_refusal(root, None),
        Some(Ok(p)) => p,
        Some(Err(e)) => return Some(invalid_text(root, &e)),
    };
    match scope? {
        Scope::Todo { domain, todo_id } => match Todos::new(root).get(domain, todo_id) {
            Ok(Some(t)) if !t.done && !t.rejected => {}
            Ok(Some(_)) => return Some(text(root, "todo_closed", &[])),
            Ok(None) => return Some(text(root, "todo_missing", &[("id", todo_id)])),
            Err(e) => return Some(invalid_text(root, &e)),
        },
        Scope::Session { .. } => match current.as_ref() {
            Some(p) if p.receipt.as_ref().is_some_and(|r| r.workspace_reclaimed_at.is_some()) => return Some(text(root, "reclaimed", &[])),
            Some(p) if p.status == "executed" && p.receipt.is_some() => {}
            _ => return Some(text(root, "no_session", &[])),
        },
    }
    runner_refusal(root, current.as_ref().and_then(runner_of))
}

pub(crate) fn send_lock(id: &str) -> String { format!("dispatch-send-{id}.lock") }

/// `from` → `sending`; `None` when the record moved on (stopped, or taken by someone else).
pub(crate) fn claim(root: &Path, id: &str, from: State) -> Option<Dispatch> {
    store::update(root, id, |d| {
        if d.state != from { return false; }
        (d.state, d.sent_at, d.queue_item_id, d.reason) = (State::Sending, Some(store::now()), None, None);
        true
    })
}

/// Sends the record's message into `scope` now: at its own start, or when the session's queue reaches it. The caller
/// holds the scope's dispatch lock.
pub(crate) fn send_queued(root: &Path, scope: &Scope, id: &str, body: &Value) -> Result<Http> {
    send_record(root, scope, id, body, &|why| hooks::not_started(root, id, why))
}

/// [`send_queued`] for a message that stays in its session's queue when it cannot be sent.
pub(crate) fn send_kept(root: &Path, scope: &Scope, id: &str, body: &Value) -> Result<Http> {
    let item = store::dispatch(root, id).and_then(|d| d.queue_item_id);
    send_record(root, scope, id, body, &|why| hooks::still_queued(root, id, item.clone(), why))
}

fn send_record(root: &Path, scope: &Scope, id: &str, body: &Value, failed: &dyn Fn(&str)) -> Result<Http> {
    let popped = store::dispatch(root, id).is_some_and(|d| d.state == State::Queued);
    // Held already by `start` for its own record.
    let _sending = popped.then(|| Lock::try_acquire(root, &send_lock(id))).flatten();
    let taken = if popped { claim(root, id, State::Queued) } else { store::dispatch(root, id).filter(|d| d.state == State::Sending) };
    let Some(d) = taken else { return Ok(crate::base::http::error(409, "dispatch no longer pending")) };
    if popped && let Some(why) = target_refusal(root, Some(scope)) {
        failed(&why);
        return Ok(crate::base::http::error(409, why));
    }
    // Noted before the turn starts: it may end, in the runner's process, before this call returns.
    if let Ok(Some(p)) = scope.current_session(root) { hooks::expect_turn(root, id, &p.id, p.receipt.as_ref().map_or(0, |r| r.turn + 1)); }
    let sent = super::send_now(root, scope, body, Speaker::Dispatch(Relay { plan_only: d.plan_only, context: &d.context }));
    match &sent {
        Ok((200, out)) if out["ok"] == true => match serde_json::from_value::<ActionProposal>(out["proposal"].clone()) {
            Ok(p) => hooks::on_sent(root, id, &p),
            Err(e) => events::log_error(root, &format!("Dispatch {id}: unreadable session after the start: {e}")),
        },
        Ok((_, out)) => failed(&s(&out["error"])),
        Err(e) => failed(e),
    }
    sent
}
