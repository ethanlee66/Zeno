//! Ask Zeno sends work to sessions and hears back (`docs/design/zeno-dispatcher.md`).
//!
//! Zeno never does the work in the chat: a chat turn *dispatches* messages, each to a to-do, an existing child topic or
//! a new one. Two small records describe that. A **child topic** lists a session under the chat topic it was sent from; a
//! **dispatch record** follows one message until the turn it caused has ended and was reported. The sessions
//! themselves stay ordinary task sessions (`crate::proposals`), sent to through `crate::sessions`.
//!
//! - [`turns`]: which chat turns may dispatch. - [`validate`]: what is refused, and the workspace of a new topic.
//! - [`queue`]: starting within `max_running`, and repair after a restart. - [`hooks`]: state changes.
//! - [`tools`]: the chat tools. - [`views`]: what the console and the phone read. - [`api`]: the HTTP endpoints.
//!
//! There is no approval step, so the limits are elsewhere: only an owner's chat turn can dispatch, a message Zeno words
//! never unlocks `git push`, and code is only touched in a worktree. `crate::chat_followup` reports the results.
pub mod api;
pub(crate) mod hooks;
pub mod queue;
pub mod store;
pub mod tools;
pub mod turns;
mod validate;
pub mod views;

pub(crate) use hooks::{on_design_sent, on_harvested, on_interrupted, on_edited, on_queued, on_recalled, on_stopped};
pub use hooks::owns_turn;
pub use queue::pump;
pub(crate) use queue::{send_kept, send_queued};
pub use store::{Dispatch, State, listed_targets};
pub use validate::{ACCEPTANCE_RANGE, MESSAGE_MAX_CHARS};

use crate::{
    chat, i18n,
    proposals::ActionProposal,
    session_store::dispatch::Records,
    sessions::Scope,
    task_session::InputRef,
    util::{Result, clip, s},
};
use serde_json::{Value, json};
use std::path::Path;
use store::{Checks, Refused};
use turns::TurnBinding;

/// One item's answer and, when it was accepted, the `spawn` frame for the run log.
pub struct Outcome { pub result: Value, pub frame: Option<Value> }

/// `zeno_dispatch` for the registered turn `nonce`: every item is judged on its own. `Err`: the turn may not dispatch
/// at all (`(code, owner-facing reason)`). Returns at once: accepted items are `waiting` and start off this call.
pub fn dispatch(root: &Path, nonce: &str, items: &[Value]) -> std::result::Result<Vec<Outcome>, (&'static str, String)> {
    let Some(turn) = turns::binding(nonce) else { return Err(("unknown_run", validate::text(root, "unknown_run", &[]))) };
    if queue::settings(root).paused { return Err(("paused", validate::text(root, "paused", &[]))); }
    if items.is_empty() { return Err(("invalid_items", validate::text(root, "empty", &[]))); }
    let mut out = vec![];
    for item in items {
        let one = accept(root, &turn, item);
        // On the turn at once: a parallel call has to see it for the numbering.
        if let Some(f) = &one.frame { turns::push_frame(nonce, f.clone()); }
        out.push(one);
    }
    queue::pump_async(root);
    Ok(out)
}

fn accept(root: &Path, turn: &TurnBinding, item: &Value) -> Outcome {
    let refuse = |why: validate::Refused| {
        let title = crate::util::clean(&s(&item["new"]["title"]));
        let mut result = json!({"child_id": null, "dispatch_id": null, "title": clip(&title, 60), "domain": null, "state": "refused", "reason": why.reason});
        if !why.candidates.is_empty() { result["candidates"] = json!(why.candidates); }
        Outcome { result, frame: None }
    };
    let ok = match validate::check(root, turn, item) { Ok(a) => a, Err(why) => return refuse(why) };
    let record = Dispatch { chat_session: turn.session_id.clone(), run_id: turn.run_id.clone(), ..ok.record };
    match insert(root, &ok.target, &ok.title, record, None) {
        Ok(d) => {
            let item = views::spawn_item(root, &d);
            chat::record_chat_action(root, &turn.session_id, &item.domain, item.todo_id.as_deref().unwrap_or(""), &item.title, "spawn", "zeno_dispatch");
            let mut frame = json!(item);
            frame["run_id"] = json!(turn.run_id);
            Outcome { result: json!({"child_id": d.child_id, "dispatch_id": d.id, "title": item.title, "domain": item.domain, "state": d.state}), frame: Some(frame) }
        }
        Err(e) => refuse(refusal_text(root, e).into()),
    }
}

fn refusal_text(root: &Path, why: Refused) -> String {
    match why {
        Refused::AlreadyWaiting => validate::text(root, "already_waiting", &[]),
        Refused::NotRetryable => i18n::t(root, "err.dispatch_not_retryable", &[]),
        Refused::AlreadyRetried => i18n::t(root, "err.dispatch_retried", &[]),
        Refused::Failed(e) => e,
    }
}

/// Stores a waiting record, unless its target already has one waiting; `retry_of`: the record it repeats.
fn insert(root: &Path, target: &store::Target, title: &str, d: Dispatch, retry_of: Option<&str>) -> std::result::Result<Dispatch, Refused> {
    let (_, d) = store::insert(root, target, title, d, Checks { one_waiting: true, retry_of })?;
    crate::events::log(root, &format!("Dispatched (dispatch_id={}, child_id={}, session={}, run={})", d.id, d.child_id, d.chat_session, d.run_id));
    Ok(d)
}

/// A running reply the owner moves to the background (`chat::handoff_session`).
pub struct HandOff<'a> {
    pub turn: &'a TurnBinding,
    pub message: &'a str,
    /// What the reply had found out so far.
    pub context: Vec<String>,
    /// Attachments of the chat message (ids or names).
    pub attachments: &'a [String],
}

/// Why a hand-off could not run now; checked before the reply is stopped.
pub fn hand_off_refusal(root: &Path, turn: &TurnBinding) -> Option<String> {
    if queue::settings(root).paused { return Some(validate::text(root, "paused", &[])); }
    validate::target_refusal(root, hand_off_scope(root, turn).as_ref())
}

/// The turn's to-do while it is open.
fn hand_off_scope(root: &Path, turn: &TurnBinding) -> Option<Scope> {
    let id = turn.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
    let store = crate::todos::Todos::new(root);
    let domain = match turn.domain.as_str() { "all" | "" => crate::domain_pick::todo_domain(root, id).ok()??, d => d.to_string() };
    store.get(&domain, id).ok().flatten().filter(|t| !t.done && !t.rejected).map(|_| Scope::todo(&domain, id))
}

/// Dispatches the hand-off to the turn's to-do, else to a new child topic. The owner's click is the authorisation, so
/// there is no checklist to ask for.
pub fn hand_off(root: &Path, h: HandOff) -> Result<Dispatch> {
    let request = crate::brain::providers::redact_secrets(h.message.trim());
    let scope = hand_off_scope(root, h.turn);
    let (target, title) = match &scope {
        Some(sc) => (store::Target::of(sc), String::new()),
        None => {
            let domain = match h.turn.domain.as_str() {
                "all" | "" => crate::domain_pick::infer(root, None, "", &[&[request.as_str()]])?.domain,
                d => d.to_string(),
            };
            (store::Target { domain, ..Default::default() }, clip(&crate::util::clean(&request), validate::TITLE_MAX_CHARS - 1))
        }
    };
    crate::domain_guard::enforce(root, "zeno_dispatch", &target.domain, &[&request])?;
    // Tool output of an "all" reply may touch any workspace: what belongs to another one stays behind.
    let mut context = h.context;
    for c in &mut context {
        let mut kept = vec![];
        for line in c.lines() { if crate::domain_guard::check(root, &target.domain, &[line])?.is_empty() { kept.push(line); } }
        *c = kept.join("\n");
    }
    context.retain(|c| !c.trim().is_empty());
    let inputs: Vec<InputRef> = crate::task_session::chat_refs(root, &h.turn.session_id, h.attachments)
        .and_then(|refs| crate::task_session::resolve_inputs(root, &target.domain, &refs))?;
    let d = insert(root, &target, &title, Dispatch {
        message: request.clone(), chat_session: h.turn.session_id.clone(), run_id: h.turn.run_id.clone(), context, inputs,
        new: scope.is_none().then(Default::default), ..Default::default()
    }, None).map_err(|e| refusal_text(root, e))?;
    if let Some(title) = Some(queue::live_title(root, &store::child(root, &d.child_id).unwrap_or_default())).filter(|t| !t.is_empty()) {
        store::update_child(root, &d.child_id, |c| { c.title = title; true });
    }
    queue::pump_async(root);
    Ok(store::dispatch(root, &d.id).unwrap_or(d))
}

/// Follows a session that an older card started from a chat (`spawn` / `chat_followup`), so its result is still
/// reported there. Once per session; nothing for cards that have not started or were reported.
pub fn adopt(root: &Path, p: &ActionProposal) -> Option<Dispatch> {
    let (chat_session, run_id) = unreported(root, p)?;
    let r = p.receipt.as_ref()?;
    let record = Dispatch {
        message: i18n::t(root, "dispatch.adopted", &[]), chat_session, run_id, state: State::Running, index: 1,
        proposal_id: Some(p.id.clone()), turn: Some(r.turn), runner_session_id: Some(r.session_id.clone()), sent_at: Some(r.executed_at.clone()),
        ..Default::default()
    };
    let title = clip(&crate::util::clean(&p.payload.title), validate::TITLE_MAX_CHARS);
    store::insert(root, &store::Target::of(&Scope::of(p)), &title, record, Checks::default()).ok().map(|(_, d)| d)
}

/// `(chat session, run)` an older card still owes its result to; `None` when it never started, was reported or already
/// has a record.
pub(crate) fn unreported(root: &Path, p: &ActionProposal) -> Option<(String, String)> {
    let (chat_session, run_id, done) = match (&p.spawn, &p.chat_followup) {
        (Some(sp), _) if !sp.run_id.is_empty() => (sp.chat_session.clone(), sp.run_id.clone(), sp.followup_at.is_some()),
        (_, Some(cf)) if p.group_id.is_none() => (cf.chat_session.clone(), format!("{}{}", crate::chat_followup::CARD_RUN_PREFIX, p.id), cf.followup_at.is_some()),
        _ => return None,
    };
    let started = p.status == "executed" && p.receipt.as_ref().is_some_and(|r| !r.session_id.is_empty());
    (started && !done && !chat_session.is_empty() && store::records(root, Records::OfSession(&p.id)).is_empty()).then_some((chat_session, run_id))
}

/// A chat topic was deleted: its children move to the main session, which also hears about what is still running.
pub fn on_topic_deleted(root: &Path, session: &str) { store::reparent(root, session, chat::MAIN_SESSION_ID); }

#[cfg(test)]
mod tests;
