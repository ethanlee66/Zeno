//! Ask Zeno sends work to sessions and hears back (`docs/design/zeno-dispatcher.md`).
//!
//! Zeno never does the work in the chat: a chat turn *dispatches* messages, each to a to-do, an existing child topic or
//! a new one. Two small records describe that. A **child topic** lists a session under the chat topic it was sent from; a
//! **dispatch record** follows one message until the turn it caused has ended and was reported. The sessions
//! themselves stay ordinary task sessions (`crate::work::proposals`), sent to through `crate::work::sessions`.
//!
//! - `crate::data::chat_turns`: which chat turns may dispatch. - [`validate`]: what is refused, and the workspace of a new topic.
//! - [`queue`]: starting within `max_running`, and repair after a restart. - `crate::work::dispatch_records`: the records and what
//!   changes them.
//! - [`tools`]: the chat tools. - [`views`]: what the console and the phone read. - [`api`]: the HTTP endpoints.
//!
//! There is no approval step, so the limits are elsewhere: only an owner's chat turn can dispatch, a message Zeno words
//! never unlocks `git push`, and code is only touched in a worktree. `crate::ask::chat_followup` reports the results.
pub mod api;
pub mod queue;
pub mod tools;
mod validate;
pub mod views;

pub use queue::pump;
pub(crate) use queue::harvest_and_pump;
pub use validate::{ACCEPTANCE_RANGE, MESSAGE_MAX_CHARS};

use crate::{
    base::{i18n, util::{Result, clip, s}},
    data::{
        chat_log, chat_turns::{self, TurnBinding}, crews,
        records::{card::ActionProposal, chat::MAIN_SESSION_ID, crew::repo_name, dispatch::{Dispatch, State, Target}, scope::Scope, task::InputRef},
        session_store::dispatch::Records,
    },
    work::{
        dispatch_records::{self as store, Checks, Refused, hooks, refusal_text}, sessions::dispatched::target_refusal,
    },
};
use serde_json::{Value, json};
use std::path::Path;

/// One item's answer and, when it was accepted, the `spawn` frame for the run log.
pub struct Outcome { pub result: Value, pub frame: Option<Value> }

/// `zeno_dispatch` for the registered turn `nonce`: every item is judged on its own. `Err`: the turn may not dispatch
/// at all (`(code, owner-facing reason)`). Returns at once: accepted items are `waiting` and start off this call.
pub fn dispatch(root: &Path, nonce: &str, items: &[Value]) -> std::result::Result<Vec<Outcome>, (&'static str, String)> {
    let Some(turn) = chat_turns::binding(nonce) else { return Err(("unknown_run", validate::text(root, "unknown_run", &[]))) };
    send(root, &turn, items, |f| chat_turns::push_frame(nonce, f))
}

/// Sends `items` off for `turn`; `taken` gets the frame of each accepted one at once: a parallel call has to see it for
/// the numbering.
pub(crate) fn send(root: &Path, turn: &TurnBinding, items: &[Value], taken: impl Fn(Value)) -> std::result::Result<Vec<Outcome>, (&'static str, String)> {
    if queue::settings(root).paused { return Err(("paused", validate::text(root, "paused", &[]))); }
    if items.is_empty() { return Err(("invalid_items", validate::text(root, "empty", &[]))); }
    let (mut out, mut gap) = (vec![], false);
    for item in items {
        let member = !s(&item["member"]).trim().is_empty();
        // The steps of a crew build on each other: what follows one that is not taken is not taken either.
        let one = if member && gap { refusal(item, validate::text(root, "step_gap", &[]).into()) } else { accept(root, turn, item) };
        gap |= member && one.frame.is_none();
        if let Some(f) = &one.frame { taken(f.clone()); }
        out.push(one);
    }
    queue::pump_async(root);
    Ok(out)
}

/// `zeno_crew` for the registered turn `nonce`, which has to be the owner's with a crew's lead. What it writes counts at
/// once: it is what the owner just said. Only the owner removes or renames, in the console.
pub fn change_crew(root: &Path, nonce: &str, patch: &Value) -> Value {
    let refuse = |key: &str| json!({"ok": false, "error": validate::text(root, key, &[])});
    let Some(turn) = chat_turns::binding(nonce) else { return refuse("unknown_run") };
    let Some(lead) = turn.crew.filter(|c| !c.auto) else { return refuse("not_lead") };
    match crate::work::crews::api::amend(root, &lead.crew_id, &json!({"brief": patch["brief"], "add_repos": patch["add_repos"], "members": patch["members"]})) {
        Ok((crew, added)) => json!({"ok": true, "added": added, "brief": crew.brief, "repos": crew.repos().map(repo_name).collect::<Vec<_>>(), "members": crew.members.iter().map(|m| json!({"id": m.id, "name": m.name, "kind": m.kind, "duty": m.duty})).collect::<Vec<_>>()}),
        Err(why) => json!({"ok": false, "error": why}),
    }
}

fn refusal(item: &Value, why: validate::Refused) -> Outcome {
    let title = crate::base::util::clean(&s(&item["new"]["title"]));
    let mut result = json!({"child_id": null, "dispatch_id": null, "title": clip(&title, 60), "domain": null, "state": "refused", "reason": why.reason});
    if !why.candidates.is_empty() { result["candidates"] = json!(why.candidates); }
    if let Some(member) = item["member"].as_str() { result["member"] = json!(clip(member, 40)); }
    Outcome { result, frame: None }
}

fn accept(root: &Path, turn: &TurnBinding, item: &Value) -> Outcome {
    let refuse = |why: validate::Refused| refusal(item, why);
    // Two calls at once must not give a member two child topics.
    let _crew = match turn.crew.as_ref().map(|_| crews::lock(root)).transpose() { Ok(l) => l, Err(e) => return refuse(e.into()) };
    let ok = match validate::check(root, turn, item) { Ok(a) => a, Err(why) => return refuse(why) };
    let record = Dispatch { chat_session: turn.session_id.clone(), run_id: turn.run_id.clone(), ..ok.record };
    match insert(root, &ok.target, &ok.title, record, None) {
        Ok(d) => {
            if let Some(step) = &d.crew && let Err(e) = crews::set_child(root, &step.crew_id, &step.member_id, &d.child_id) {
                crate::base::events::log_error(root, &format!("Crew member's topic not noted (dispatch_id={}): {}", d.id, crate::base::events::redact(&e, 160)));
            }
            let item = views::spawn_item(root, &d);
            chat_log::record_chat_action(root, &turn.session_id, &item.domain, item.todo_id.as_deref().unwrap_or(""), &item.title, "spawn", "zeno_dispatch");
            let mut frame = json!(item);
            frame["run_id"] = json!(turn.run_id);
            let mut result = json!({"child_id": d.child_id, "dispatch_id": d.id, "title": item.title, "domain": item.domain, "state": d.state});
            if let Some(step) = &d.crew { (result["member"], result["job_id"]) = (json!(step.member_id), json!(step.job_id)); }
            Outcome { result, frame: Some(frame) }
        }
        Err(e) => refuse(refusal_text(root, e).into()),
    }
}

/// Stores a waiting record, unless its target already has one waiting; `retry_of`: the record it repeats.
fn insert(root: &Path, target: &Target, title: &str, d: Dispatch, retry_of: Option<&str>) -> std::result::Result<Dispatch, Refused> {
    // A crew's member may have several steps in line: they are started in order.
    let checks = Checks { one_waiting: d.crew.is_none(), retry_of, new_step: retry_of.is_none() };
    let (_, d) = store::insert(root, target, title, d, checks)?;
    crate::base::events::log(root, &format!("Dispatched (dispatch_id={}, child_id={}, session={}, run={})", d.id, d.child_id, d.chat_session, d.run_id));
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
    target_refusal(root, hand_off_scope(root, turn).as_ref())
}

/// The turn's to-do while it is open.
fn hand_off_scope(root: &Path, turn: &TurnBinding) -> Option<Scope> {
    let id = turn.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
    let store = crate::data::todos::Todos::new(root);
    let domain = match turn.domain.as_str() { "all" | "" => crate::work::domain_pick::todo_domain(root, id).ok()??, d => d.to_string() };
    store.get(&domain, id).ok().flatten().filter(|t| !t.done && !t.rejected).map(|_| Scope::todo(&domain, id))
}

/// Dispatches the hand-off to the turn's to-do, else to a new child topic. The owner's click is the authorisation, so
/// there is no checklist to ask for.
pub fn hand_off(root: &Path, h: HandOff) -> Result<Dispatch> {
    let request = crate::base::util::redact_secrets(h.message.trim());
    let scope = hand_off_scope(root, h.turn);
    let (target, title) = match &scope {
        Some(sc) => (Target::of(sc), String::new()),
        None => {
            let domain = match h.turn.domain.as_str() {
                "all" | "" => crate::work::domain_pick::infer(root, None, "", &[&[request.as_str()]])?.domain,
                d => d.to_string(),
            };
            (Target { domain, ..Default::default() }, clip(&crate::base::util::clean(&request), validate::TITLE_MAX_CHARS - 1))
        }
    };
    let context: Vec<String> = h.context.into_iter().filter(|c| !c.trim().is_empty()).collect();
    let inputs: Vec<InputRef> = crate::engines::task_session::chat_refs(root, &h.turn.session_id, h.attachments)
        .and_then(|refs| crate::engines::task_session::resolve_inputs(root, &target.domain, &refs))?;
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
    let title = clip(&crate::base::util::clean(&p.payload.title), validate::TITLE_MAX_CHARS);
    store::insert(root, &Target::of(&Scope::of(p)), &title, record, Checks::default()).ok().map(|(_, d)| d)
}

/// `(chat session, run)` an older card still owes its result to; `None` when it never started, was reported or already
/// has a record.
pub(crate) fn unreported(root: &Path, p: &ActionProposal) -> Option<(String, String)> {
    let (chat_session, run_id, done) = match (&p.spawn, &p.chat_followup) {
        (Some(sp), _) if !sp.run_id.is_empty() => (sp.chat_session.clone(), sp.run_id.clone(), sp.followup_at.is_some()),
        (_, Some(cf)) if p.group_id.is_none() => (cf.chat_session.clone(), format!("{}{}", crate::data::records::chat::CARD_RUN_PREFIX, p.id), cf.followup_at.is_some()),
        _ => return None,
    };
    let started = p.status == "executed" && p.receipt.as_ref().is_some_and(|r| !r.session_id.is_empty());
    (started && !done && !chat_session.is_empty() && store::records(root, Records::OfSession(&p.id)).is_empty()).then_some((chat_session, run_id))
}

/// How many children of a chat topic run, wait for their turn or wait for the owner: it is not deleted before they end.
pub fn unfinished_under(root: &Path, session: &str) -> usize {
    let done = views::finished_under(root, session);
    store::children(root).iter().filter(|c| c.parent_chat == session && c.hidden_at.is_none() && !done.contains(&c.id)).count()
}

/// A chat topic was deleted: its finished children leave the list with it. One that was sent off at the same moment, or
/// was taken off the list while it ran, moves to the main session, which also hears how it ends. A crew it led is none
/// any more.
pub fn on_topic_deleted(root: &Path, session: &str) {
    crews::on_topic_deleted(root, session);
    store::reparent(root, session, MAIN_SESSION_ID, &views::finished_under(root, session));
}

#[cfg(test)]
mod tests;
