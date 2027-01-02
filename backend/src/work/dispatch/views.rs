//! What the console and the phone read (shapes: design §12). A topic shows one state, merged from its last dispatch
//! and whatever the owner did in the session since.
use super::{
    queue,
    store,
};
use crate::{
    base::util::clip,
    data::{
        card_store,
        records::{card::ActionProposal, chat::{MAIN_SESSION_ID, SpawnItem}, dispatch::{Child, Dispatch, State}},
        session_store::dispatch::Records,
    },
    work::crews,
};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::Path};

const LATEST_TEXT_CHARS: usize = 400;

/// The state of the session itself: `(state, when its last turn ended)`.
pub(super) fn session_state(p: &ActionProposal) -> (&'static str, Option<String>) {
    let Some(r) = p.receipt.as_ref().filter(|_| p.status == "executed") else {
        return (if p.status == "executing" { "running" } else { "failed" }, Some(p.updated_at.clone()).filter(|_| p.status != "executing"));
    };
    let ended = r.finished_at.clone().or_else(|| r.harvested_at.clone());
    if r.harvested_at.is_none() { return ("running", None); }
    (match (r.design_phase.as_deref(), r.session_status.as_deref()) {
        (_, Some("failed" | "error")) => "failed",
        (_, Some("cancelled")) => "stopped",
        (Some("design_ready" | "dispatching"), _) => "needs_owner",
        _ => "completed",
    }, ended)
}

/// Whether the session has moved on since `d` ended: another turn, or another session of the to-do.
fn moved_on(d: &Dispatch, p: &ActionProposal) -> bool {
    let turn = p.receipt.as_ref().map_or(0, |r| r.turn);
    if d.state == State::Superseded || d.state == State::NeedsOwner && session_state(p).0 != "needs_owner" { return true; }
    let since = |at: &str| store::time(at).zip(d.finished_at.as_deref().and_then(store::time)).is_some_and(|(a, b)| a > b);
    match d.proposal_id.as_deref() {
        Some(pid) if pid == p.id => d.turn.is_some_and(|t| turn > t),
        // A crew's member may go on in an older session.
        Some(_) if d.crew.is_none() => since(&p.created_at),
        _ => session_state(p).0 == "running" || p.receipt.as_ref().and_then(|r| r.finished_at.as_deref()).is_some_and(since),
    }
}

fn session_of(root: &Path, c: &Child) -> Option<ActionProposal> { c.target.scope()?.current_session(root).ok().flatten() }

/// `ChildView`; `last`: the child's newest record.
fn child_view(root: &Path, c: &Child, last: Option<&Dispatch>) -> Value {
    let session = session_of(root, c);
    let own = session.as_ref().map(session_state);
    let (state, reason, ended) = match (last, &session) {
        (Some(d), Some(p)) if d.state.ended() && moved_on(d, p) => { let (st, at) = own.clone().unwrap_or(("completed", None)); (st, None, at) }
        (Some(d), _) => {
            let st = match d.state {
                State::Waiting | State::Queued if own.as_ref().is_some_and(|(st, _)| *st == "running") => "running",
                State::Waiting | State::Queued => "queued",
                State::Sending | State::Running => "running",
                State::NeedsOwner => "needs_owner",
                State::Failed | State::NotStarted => "failed",
                State::Stopped | State::Superseded => "stopped",
                State::Completed => "completed",
            };
            (st, d.reason.clone(), d.finished_at.clone())
        }
        // Its records are gone by now (30 days).
        (None, Some(_)) => { let (st, at) = own.clone().unwrap_or(("completed", None)); (st, None, at) }
        (None, None) => ("completed", None, None),
    };
    let news = matches!(state, "completed" | "failed" | "needs_owner")
        && ended.as_deref().and_then(store::time).is_some_and(|t| c.seen_at.as_deref().and_then(store::time).is_none_or(|seen| t > seen));
    let updated = [Some(c.last_dispatch_at.clone()), last.and_then(|d| d.sent_at.clone()), ended].into_iter().flatten()
        .max_by_key(|at| store::time(at)).unwrap_or_default();
    json!({
        "id": c.id, "parent_chat": c.parent_chat, "kind": if c.target.todo_id.is_some() { "todo" } else { "session" },
        "title": queue::live_title(root, c), "domain": c.target.domain, "todo_id": c.target.todo_id,
        "proposal_id": session.map(|p| p.id).or_else(|| c.target.proposal_id.clone()),
        "state": state, "reason": reason, "unseen": news, "created_at": c.created_at, "updated_at": updated,
    })
}

pub fn dispatch_view(d: &Dispatch) -> Value {
    json!({
        "id": d.id, "child_id": d.child_id, "message": d.message, "plan_only": d.plan_only, "state": d.state, "reason": d.reason,
        "own": d.crew.as_ref().is_some_and(|c| c.direct), "created_at": d.created_at, "sent_at": d.sent_at, "finished_at": d.finished_at,
    })
}

/// Child topics by the chat topic they are listed under, in dispatch order. Those of a topic that is gone (`exists`)
/// are listed under the main session.
pub fn by_topic(root: &Path, exists: impl Fn(&str) -> bool) -> BTreeMap<String, Vec<Value>> {
    let last: HashMap<String, Dispatch> = store::records(root, Records::LastOfEachChild).into_iter().map(|d| (d.child_id.clone(), d)).collect();
    let mut out: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for mut c in store::children(root).into_iter().filter(|c| c.hidden_at.is_none()) {
        if !exists(&c.parent_chat) { c.parent_chat = MAIN_SESSION_ID.into(); }
        out.entry(c.parent_chat.clone()).or_default().push(child_view(root, &c, last.get(&c.id)));
    }
    out
}

/// Children of `topic` that neither run, wait for their turn nor wait for the owner.
pub(super) fn finished_under(root: &Path, topic: &str) -> HashSet<String> {
    store::children(root).into_iter().filter(|c| c.parent_chat == topic && c.hidden_at.is_none()).filter(|c| {
        let last = store::records(root, Records::OfChild(&c.id)).pop();
        matches!(child_view(root, c, last.as_ref())["state"].as_str(), Some("completed" | "failed" | "stopped"))
    }).map(|c| c.id).collect()
}

/// `{child, dispatches}` of one child topic.
pub fn child_detail(root: &Path, id: &str) -> Option<Value> {
    let c = store::child(root, id)?;
    let mine = store::records(root, Records::OfChild(id));
    Some(json!({"child": child_view(root, &c, mine.last()), "dispatches": mine.iter().map(dispatch_view).collect::<Vec<_>>()}))
}

/// `SpawnRow`s of the work one reply sent off; `live`: the newest text of a running session, by proposal id.
pub fn spawn_rows(root: &Path, session: &str, run: &str, live: impl Fn(&str) -> Option<String>) -> Vec<Value> {
    store::records(root, Records::Batch(session, run)).into_iter().map(|d| {
        let c = store::child(root, &d.child_id).unwrap_or_default();
        let latest = match d.state {
            State::Running => d.proposal_id.as_deref().and_then(&live),
            _ => d.result.as_deref().map(|t| clip(t, LATEST_TEXT_CHARS)),
        };
        json!({
            "dispatch_id": d.id, "child_id": d.child_id, "proposal_id": d.proposal_id, "todo_id": c.target.todo_id, "domain": c.target.domain,
            "title": queue::live_title(root, &c), "message": d.message, "plan_only": d.plan_only, "state": d.state, "reason": d.reason,
            "started_at": d.sent_at, "finished_at": d.finished_at, "latest_text": latest, "followup_at": d.followup_at,
            "member": crews::views::member_of(root, &d),
        })
    }).collect()
}

/// The `spawns` entry of a chat record, and the `spawn` frame of the run log.
pub fn spawn_item(root: &Path, d: &Dispatch) -> SpawnItem {
    let c = store::child(root, &d.child_id).unwrap_or_default();
    SpawnItem {
        proposal_id: d.proposal_id.clone(), domain: c.target.domain.clone(), title: queue::live_title(root, &c), state: d.state.as_str().into(),
        dispatch_id: Some(d.id.clone()), child_id: Some(d.child_id.clone()), todo_id: c.target.todo_id,
        member: crews::views::member_of(root, d),
    }
}

/// Session behind a record, for its files, checklist and directories.
pub fn session(root: &Path, d: &Dispatch) -> Option<ActionProposal> {
    let c = store::child(root, &d.child_id)?;
    card_store::read_proposal(root, &c.target.domain, d.proposal_id.as_deref()?).ok().flatten()
}
