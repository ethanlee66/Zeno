//! Starting what is waiting (design §7.5). The `waiting` records are the queue, oldest first; one process at a time
//! takes from it, and at most `max_running` task sessions run. A target whose session is busy takes no slot: the
//! message goes into that session's own queue. After a restart, waiting records keep waiting, while one that was being
//! sent is never sent again: the same instruction must not be carried out twice.
use super::{
    hooks,
    store,
    validate,
};
use crate::{
    card_store, http::Http,
    events, next_input, prompts,
    proposals::{self, Relay, Speaker},
    records::{card::{APPROVED_BY_CHAT_AGENT, ActionProposal, CREATED_BY_DISPATCH, KIND_TASK_SESSION}, dispatch::{Child, Dispatch, NewTopic, State}, scope::Scope, task},
    session_store::dispatch::Records,
    sessions::{self, Origin, queue as session_queue},
    task_session,
    todos::Todos,
    util::{self, Lock, Result, s},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

const PUMP_LOCK: &str = "dispatch-pump.lock";
const MAX_STARTS_PER_PUMP: usize = 50;
/// Accepted range of `max_running` (reading clamps, saving refuses).
pub const RUNNING_RANGE: (u64, u64) = (1, 10);
const DEFAULT_RUNNING: u64 = 3;

/// `config/events.json` → `coding_loop.queue`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Settings {
    /// Task sessions running at once; the owner's own count, but never wait.
    pub max_running: u32,
    /// Nothing new starts; running sessions are not touched.
    pub paused: bool,
}

pub fn settings_from(coding_loop: &Value) -> Settings {
    let queue = &coding_loop["queue"];
    Settings {
        max_running: queue["max_running"].as_u64().unwrap_or(DEFAULT_RUNNING).clamp(RUNNING_RANGE.0, RUNNING_RANGE.1) as u32,
        paused: queue["paused"] == true,
    }
}
pub fn settings(root: &Path) -> Settings { settings_from(&util::read_json(&root.join("config/events.json"))["coding_loop"]) }

fn recent(at: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|t| chrono::Utc::now().signed_duration_since(t) <= chrono::Duration::days(proposals::SESSION_LIVE_WINDOW_DAYS))
}

/// A task session whose turn is running (or about to start).
pub fn is_running(p: &ActionProposal) -> bool {
    if p.kind != KIND_TASK_SESSION { return false; }
    p.status == "executing" || p.status == "executed" && p.receipt.as_ref().is_some_and(|r| r.harvested_at.is_none() && recent(&r.executed_at))
}

pub fn running_count(root: &Path) -> usize {
    let Ok(reg) = Todos::new(root).registry() else { return 0 };
    reg.domains.iter().map(|d| card_store::read_domain_proposals(root, &d.id).iter().filter(|p| is_running(p)).count()).sum()
}

/// Running task sessions, plus queued dispatches about to run in a session that is between two turns.
fn occupied(root: &Path, records: &[Dispatch]) -> usize {
    let about_to = queued_scopes(root, records).into_iter()
        .filter(|sc| !session_queue::load_queue(root, sc).paused && !session_running(root, sc)).count();
    running_count(root) + about_to
}
/// The sessions that have a dispatched message in their own queue.
fn queued_scopes(root: &Path, records: &[Dispatch]) -> HashSet<Scope> {
    records.iter().filter(|d| d.state == State::Queued).filter_map(|d| scope_of(root, d)).collect()
}
fn session_running(root: &Path, scope: &Scope) -> bool { scope.current_session(root).ok().flatten().is_some_and(|p| is_running(&p)) }

/// `{waiting, running}` for the settings page.
pub fn status(root: &Path) -> Value {
    let waiting = store::records(root, Records::Open).iter().filter(|d| d.state == State::Waiting).count();
    json!({"waiting": waiting, "running": running_count(root)})
}

fn scope_of(root: &Path, d: &Dispatch) -> Option<Scope> { store::child(root, &d.child_id)?.target.scope() }
fn send_lock(id: &str) -> String { format!("dispatch-send-{id}.lock") }

/// Starts what may start now. Never waits: when another process is already starting things, that one goes on, and the
/// watcher asks again within 10 s. Returns the ids it handled.
pub fn pump(root: &Path) -> Vec<String> {
    let mut done = vec![];
    if !store::records(root, Records::Open).iter().any(|d| d.state == State::Waiting) { return done; }
    let Some(_pump) = Lock::try_acquire(root, PUMP_LOCK) else { return done };
    while done.len() < MAX_STARTS_PER_PUMP && !crate::runtime::cancelled() {
        let cfg = settings(root);
        if cfg.paused { break; }
        let records = store::records(root, Records::Open);
        let free = occupied(root, &records) < cfg.max_running as usize;
        let next = records.iter().filter(|d| d.state == State::Waiting && !done.contains(&d.id))
            .find(|d| free || scope_of(root, d).is_some_and(|sc| sc.active(root).is_some()));
        let Some(d) = next else { break };
        start(root, &d.id);
        done.push(d.id.clone());
    }
    done
}

/// [`pump`] off the caller's thread (`chat_followup::in_background`).
pub fn pump_async(root: &Path) { crate::chat_followup::in_background(root, |r| { pump(r); }); }

fn start(root: &Path, id: &str) {
    let Some(_sending) = Lock::try_acquire(root, &send_lock(id)) else { return };
    let Some(d) = claim(root, id, State::Waiting) else { return };
    let scope = scope_of(root, &d);
    if let Some(why) = validate::target_refusal(root, scope.as_ref()) { return hooks::not_started(root, id, &why); }
    let sent = match &scope {
        Some(scope) => sessions::send_as(root, scope, &body_of(scope, &d), Origin::Dispatch(id)),
        None => create(root, &d),
    };
    let why = match sent {
        Ok((200, out)) if out["ok"] == true => return,
        Ok((_, out)) => s(&out["error"]),
        Err(e) => e,
    };
    hooks::not_started(root, id, &why);
}

/// `from` → `sending`; `None` when the record moved on (stopped, or taken by someone else).
fn claim(root: &Path, id: &str, from: State) -> Option<Dispatch> {
    store::update(root, id, |d| {
        if d.state != from { return false; }
        (d.state, d.sent_at, d.queue_item_id, d.reason) = (State::Sending, Some(store::now()), None, None);
        true
    })
}

/// The request [`sessions::send_as`] gets, and the session's queue keeps.
fn body_of(scope: &Scope, d: &Dispatch) -> Value {
    let mut body = json!({"domain": scope.domain(), "message": d.message});
    if let Some(t) = scope.todo_id() { body["todo_id"] = json!(t); }
    if !d.inputs.is_empty() { body["extra_inputs"] = json!(d.inputs); }
    body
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
    let Some(d) = taken else { return Ok(crate::http::error(409, "dispatch no longer pending")) };
    if popped && let Some(why) = validate::target_refusal(root, Some(scope)) {
        failed(&why);
        return Ok(crate::http::error(409, why));
    }
    // Noted before the turn starts: it may end, in the runner's process, before this call returns.
    if let Ok(Some(p)) = scope.current_session(root) { hooks::expect_turn(root, id, &p.id, p.receipt.as_ref().map_or(0, |r| r.turn + 1)); }
    let sent = sessions::send_now(root, scope, body, Speaker::Dispatch(Relay { plan_only: d.plan_only, context: &d.context }));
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

/// Creates and starts the session of a new topic.
fn create(root: &Path, d: &Dispatch) -> Result<Http> {
    let child = store::child(root, &d.child_id).ok_or("child topic is gone")?;
    let new = d.new.clone().ok_or("no session to continue")?;
    let loc = crate::runtime::locale(root);
    let mut prompt = prompts::tr(loc, "session.dispatch.lead", &[("instruction", &d.message)]);
    prompt.push_str(&folder_line(loc, &new));
    let card = proposals::create_session_proposal(root, proposals::CreateSessionProposalInput {
        domain: child.target.domain.clone(), title: child.title.clone(), prompt, acceptance: new.acceptance.clone(),
        background: d.context.iter().filter_map(|c| task_session::context_chunk(loc, c)).collect(), inputs: d.inputs.clone(),
        created_by: CREATED_BY_DISPATCH.into(), design_first: Some(d.plan_only), open_app: Some(false),
        // A repository always gets a worktree, registered or not; anything else runs in the session's own directory.
        workspace_kind: new.repo.is_none().then(|| task::SESSION_DIR.to_string()),
        use_worktree: new.repo.is_some().then_some(true), repo_hint: new.repo.unwrap_or_default(),
        reason: crate::i18n::t(root, "dispatch.card_reason", &[]),
        ..Default::default()
    })?;
    hooks::expect_turn(root, &d.id, &card.id, 0);
    let body = json!({"domain": card.domain, "id": card.id, "expected_hash": card.content_hash, "payload": {},
        "display_prompt": d.message, "owner_text": d.message, "via": next_input::VIA_DISPATCH});
    let (code, out) = proposals::start_record(root, &body, APPROVED_BY_CHAT_AGENT)?;
    if code != 200 || out["ok"] != true {
        proposals::discard_proposal(root, &card.domain, &card.id);
        return Ok((code, json!({"ok": false, "error": out["error"]})));
    }
    let p: ActionProposal = serde_json::from_value(out["proposal"].clone()).map_err(|e| e.to_string())?;
    store::update_child(root, &d.child_id, |c| { c.target.proposal_id = Some(p.id.clone()); true });
    hooks::on_sent(root, &d.id, &p);
    Ok((200, out))
}

fn folder_line(loc: crate::i18n::Locale, new: &NewTopic) -> String {
    let Some(folder) = new.folder.as_deref() else { return String::new() };
    let key = if new.repo.is_some() { "session.dispatch.subdir" } else { "session.dispatch.folder" };
    prompts::tr(loc, key, &[("path", &crate::untrusted::line(folder, 400))])
}

// ---------------------------------------------------------------------------
// Recovery
// ---------------------------------------------------------------------------

/// Puts records right that a restart, a crash or a missed hook left behind (startup, and every watcher tick). Only
/// states are corrected; nothing is sent, and nothing here waits for a start that is going on.
pub fn recover(root: &Path) {
    for d in store::records(root, Records::Open) {
        match d.state {
            State::Sending => recover_sending(root, &d.id),
            State::Queued => recover_queued(root, &d),
            State::Running => recover_running(root, &d),
            _ => {}
        }
    }
}

fn recover_sending(root: &Path, id: &str) {
    // Someone is sending it right now.
    let Some(_sending) = Lock::try_acquire(root, &send_lock(id)) else { return };
    let Some(d) = store::dispatch(root, id).filter(|d| d.state == State::Sending) else { return };
    let Some(child) = store::child(root, &d.child_id) else { return hooks::not_started(root, id, &crate::i18n::t(root, "dispatch.lost.interrupted", &[])) };
    let domain = child.target.domain.as_str();
    let doc = match (&d.proposal_id, &child.target.todo_id) {
        (Some(pid), _) => card_store::read_proposal(root, domain, pid).ok().flatten(),
        (None, Some(_)) => card_store::read_domain_proposals(root, domain).into_iter().find(|p| hooks::matches(root, &d, p)),
        _ => None,
    };
    match doc {
        Some(p) if p.status == "executed" && p.receipt.as_ref().is_some_and(|r| r.turn >= d.turn.unwrap_or(0)) => {
            if child.target.todo_id.is_none() { store::update_child(root, &child.id, |c| { c.target.proposal_id = Some(p.id.clone()); true }); }
            hooks::on_sent(root, id, &p);
        }
        doc => {
            // Its session was never started: a card left half way would keep a slot for good.
            if let Some(p) = doc.filter(|p| p.created_by == CREATED_BY_DISPATCH && p.receipt.is_none()) { proposals::discard_proposal(root, domain, &p.id); }
            hooks::not_started(root, id, &crate::i18n::t(root, "dispatch.lost.interrupted", &[]));
        }
    }
}

fn recover_queued(root: &Path, d: &Dispatch) {
    let Some(scope) = scope_of(root, d) else { return };
    // Under the scope's own lock nothing is between the queue and the runner.
    let lost = {
        let Ok(_guard) = session_queue::try_dispatch_lock(root, &scope) else { return };
        store::dispatch(root, &d.id).is_some_and(|d| d.state == State::Queued)
            && !session_queue::load_queue(root, &scope).items.iter().any(|i| i.dispatch_id.as_deref() == Some(d.id.as_str()))
    };
    if lost { hooks::not_started(root, &d.id, &crate::i18n::t(root, "dispatch.lost.interrupted", &[])); }
}

/// Sends queued messages whose session has nothing running: the hook that should have done it after the last turn did
/// not run.
pub fn drain_idle(root: &Path) {
    for scope in queued_scopes(root, &store::records(root, Records::Open)) {
        if !session_running(root, &scope) { let _ = session_queue::drain_next_if_idle(root, &scope); }
    }
}

fn recover_running(root: &Path, d: &Dispatch) {
    let Some(child) = store::child(root, &d.child_id) else { return };
    let doc = d.proposal_id.as_deref().and_then(|pid| card_store::read_proposal(root, &child.target.domain, pid).ok().flatten());
    let Some(p) = doc else { return hooks::fail(root, &d.id, &crate::i18n::t(root, "dispatch.lost.session_gone", &[])) };
    let Some(r) = p.receipt.as_ref() else { return };
    if r.turn > d.turn.unwrap_or(0) { hooks::superseded(root, &d.id); return; }
    if r.harvested_at.is_some() {
        // Settled without the hook: read back what the harvest saved.
        let text = if r.is_design_ready() { None } else { proposals::read_session_summary(root, &p) };
        hooks::on_harvested(root, &p, text.as_deref());
        return;
    }
    let live = chrono::Utc::now() - chrono::Duration::days(proposals::SESSION_LIVE_WINDOW_DAYS);
    if store::time(d.sent_at.as_deref().unwrap_or(&d.created_at)).is_some_and(|t| t < live) {
        hooks::fail(root, &d.id, prompts::text(crate::runtime::locale(root), "subagent.st.expired"));
    }
}

/// The open to-do or session title a record's topic shows now.
pub(super) fn live_title(root: &Path, child: &Child) -> String {
    child.target.todo_id.as_deref()
        .and_then(|t| Todos::new(root).get(&child.target.domain, t).ok().flatten())
        .map(|t| validate::todo_title(&t)).filter(|t| !t.is_empty()).unwrap_or_else(|| child.title.clone())
}
