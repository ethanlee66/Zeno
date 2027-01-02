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
    base::{background, http::Http, prompts, util::{self, Lock, Result, s}},
    data::{
        card_store, next_input,
        records::{card::{APPROVED_BY_CHAT_AGENT, ActionProposal, CREATED_BY_DISPATCH}, dispatch::{Child, Dispatch, NewTopic, State}, scope::Scope, task},
        session_store::dispatch::Records, session_queue, todos::Todos,
    },
    engines::task_session,
    work::{crews, proposals, sessions::{self, Origin, dispatched::{claim, send_lock, target_refusal}}},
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

pub fn running_count(root: &Path) -> usize {
    let Ok(reg) = Todos::new(root).registry() else { return 0 };
    reg.domains.iter().map(|d| card_store::read_domain_proposals(root, &d.id).iter().filter(|p| p.is_running()).count()).sum()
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
fn session_running(root: &Path, scope: &Scope) -> bool { scope.current_session(root).ok().flatten().is_some_and(|p| p.is_running()) }

/// `{waiting, running}` for the settings page.
pub fn status(root: &Path) -> Value {
    let waiting = store::records(root, Records::Open).iter().filter(|d| d.state == State::Waiting).count();
    json!({"waiting": waiting, "running": running_count(root)})
}

/// The session the message goes to; a crew's member gets a new one for every job.
pub(super) fn scope_of(root: &Path, d: &Dispatch) -> Option<Scope> {
    if d.crew.is_some() { crews::scope(root, d) } else { store::child(root, &d.child_id)?.target.scope() }
}

/// Starts what may start now. Never waits: when another process is already starting things, that one goes on, and the
/// watcher asks again within 10 s. Returns the ids it handled.
pub fn pump(root: &Path) -> Vec<String> {
    let mut done = vec![];
    if !store::records(root, Records::Open).iter().any(|d| d.state == State::Waiting) { return done; }
    let Some(_pump) = Lock::try_acquire(root, PUMP_LOCK) else { return done };
    while done.len() < MAX_STARTS_PER_PUMP && !crate::base::runtime::cancelled() {
        close_blocked(root);
        let cfg = settings(root);
        if cfg.paused { break; }
        let records = store::records(root, Records::Open);
        let free = occupied(root, &records) < cfg.max_running as usize;
        let next = records.iter().filter(|d| d.state == State::Waiting && !done.contains(&d.id))
            .find(|d| if d.crew.is_some() { free && crews::gate(root, d) == crews::Gate::Go } else { free || scope_of(root, d).is_some_and(|sc| sc.active(root).is_some()) });
        let Some(d) = next else { break };
        start(root, &d.id);
        done.push(d.id.clone());
    }
    done
}

/// Ends the steps of a crew that wait behind one that did not succeed. Before the reports: the lead hears about the whole
/// batch at once.
pub fn close_blocked(root: &Path) {
    // One that is closed may be what another waits for.
    while crews::close_blocked(root, &store::records(root, Records::Open)) {}
}

/// Harvests finished task sessions, then starts what waits for a free slot.
pub(crate) fn harvest_and_pump(root: &Path, dry: bool) -> Option<Value> {
    let out = sessions::settle::harvest_all(root, dry);
    if !dry { pump(root); }
    out
}

/// [`pump`] off the caller's thread ([`background::run`]).
pub fn pump_async(root: &Path) { background::run(root, |r| { pump(r); }); }

fn start(root: &Path, id: &str) {
    let Some(_sending) = Lock::try_acquire(root, &send_lock(id)) else { return };
    // Nobody else may start a turn in a crew's shared code until this one is under way.
    let _place = match store::dispatch(root, id).filter(|d| d.crew.is_some()) {
        Some(d) => {
            let Some(lock) = d.crew.as_ref().and_then(|c| crews::lock(root, &c.crew_id)) else { return };
            if crews::gate(root, &d) != crews::Gate::Go { return; }
            Some(lock)
        }
        None => None,
    };
    let Some(d) = claim(root, id, State::Waiting) else { return };
    let d = crews::note_handoff(root, d);
    let scope = scope_of(root, &d);
    if let Some(why) = target_refusal(root, scope.as_ref()) { return hooks::not_started(root, id, &why); }
    let sent = match &scope {
        Some(scope) => {
            if let (Some(_), Some(pid)) = (&d.crew, scope.proposal_id()) { crews::show(root, &d.child_id, pid); }
            sessions::send_as(root, scope, &body_of(root, scope, &d), Origin::Dispatch(id))
        }
        None => create(root, &d),
    };
    let why = match sent {
        Ok((200, out)) if out["ok"] == true => return,
        Ok((_, out)) => s(&out["error"]),
        Err(e) => e,
    };
    hooks::not_started(root, id, &why);
}

/// The request [`sessions::send_as`] gets, and the session's queue keeps.
fn body_of(root: &Path, scope: &Scope, d: &Dispatch) -> Value {
    let mut body = json!({"domain": scope.domain(), "message": crews::again_message(root, d)});
    if let Some(t) = scope.todo_id() { body["todo_id"] = json!(t); }
    if !d.inputs.is_empty() { body["extra_inputs"] = json!(d.inputs); }
    body
}

/// Creates and starts the session of a new topic.
fn create(root: &Path, d: &Dispatch) -> Result<Http> {
    let child = store::child(root, &d.child_id).ok_or("child topic is gone")?;
    let new = d.new.clone().ok_or("no session to continue")?;
    let loc = crate::base::runtime::locale(root);
    // The members of a crew's job share the code of its first session in the same repository.
    let job = d.crew.as_ref().map(|step| crews::of_job(root, &step.job_id)).unwrap_or_default();
    let repo = new.repo.as_deref().unwrap_or_default();
    let shared = crews::job_dir(root, &job, repo)?;
    // A repository that wants a plan first gets one per job, and never from a member that changes nothing.
    let design_settled = d.crew.as_ref().is_some_and(|c| !c.builds()) || crews::code_begun(root, &job, repo);
    let mut prompt = prompts::tr(loc, "session.dispatch.lead", &[("instruction", &d.message)]);
    prompt.push_str(&folder_line(loc, &new));
    prompt.push_str(&crews::first_block(root, loc, d));
    let title = if d.crew.is_some() { util::clip(&util::clean(&format!("{} · {}", child.title, d.message)), validate::TITLE_MAX_CHARS) } else { child.title.clone() };
    let card = proposals::create_session_proposal(root, proposals::CreateSessionProposalInput {
        domain: child.target.domain.clone(), title, prompt, acceptance: new.acceptance.clone(),
        background: d.context.iter().filter(|_| d.crew.is_none()).filter_map(|c| task_session::context_chunk(loc, c)).collect(), inputs: d.inputs.clone(),
        created_by: CREATED_BY_DISPATCH.into(), design_first: Some(d.plan_only), design_settled, open_app: Some(false),
        // A repository always gets a worktree, registered or not; anything else runs in the session's own directory.
        workspace_kind: new.repo.is_none().then(|| task::SESSION_DIR.to_string()),
        use_worktree: new.repo.is_some().then_some(true), repo_hint: new.repo.unwrap_or_default(),
        reason: crate::base::i18n::t(root, "dispatch.card_reason", &[]),
        ..Default::default()
    })?;
    hooks::expect_turn(root, &d.id, &card.id, 0);
    if let Some(dir) = &shared { hooks::expect_shared(root, &d.id, &dir.owner); }
    let mut body = json!({"domain": card.domain, "id": card.id, "expected_hash": card.content_hash, "payload": {"design_settled": design_settled},
        "display_prompt": d.message, "owner_text": d.message, "via": next_input::VIA_DISPATCH});
    if let Some(dir) = &shared { (body["reuse_worktree_path"], body["reuse_branch"]) = (json!(dir.path), json!(dir.branch)); }
    let (code, out) = proposals::start_record(root, &body, APPROVED_BY_CHAT_AGENT)?;
    if code != 200 || out["ok"] != true {
        proposals::discard_proposal(root, &card.domain, &card.id);
        return Ok((code, json!({"ok": false, "error": out["error"]})));
    }
    let p: ActionProposal = serde_json::from_value(out["proposal"].clone()).map_err(|e| e.to_string())?;
    store::update_child(root, &d.child_id, |c| { c.target.proposal_id = Some(p.id.clone()); true });
    hooks::on_sent(root, &d.id, &p);
    // The branch of a job began where its first session did.
    if let Some(first) = shared.and_then(|s| s.owner.receipt) {
        card_store::update_proposal(root, &p.domain, &p.id, |p| {
            let Some(r) = p.receipt.as_mut() else { return false };
            (r.worktree, r.base_sha) = (first.worktree, first.base_sha);
            true
        });
    }
    Ok((200, out))
}

fn folder_line(loc: crate::base::i18n::Locale, new: &NewTopic) -> String {
    let Some(folder) = new.folder.as_deref() else { return String::new() };
    let key = if new.repo.is_some() { "session.dispatch.subdir" } else { "session.dispatch.folder" };
    prompts::tr(loc, key, &[("path", &crate::base::untrusted::line(folder, 400))])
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
    let Some(child) = store::child(root, &d.child_id) else { return hooks::not_started(root, id, &crate::base::i18n::t(root, "dispatch.lost.interrupted", &[])) };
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
            hooks::not_started(root, id, &crate::base::i18n::t(root, "dispatch.lost.interrupted", &[]));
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
    if lost { hooks::not_started(root, &d.id, &crate::base::i18n::t(root, "dispatch.lost.interrupted", &[])); }
}

/// Sends queued messages whose session has nothing running: the hook that should have done it after the last turn did
/// not run.
pub fn drain_idle(root: &Path) {
    // The owner's messages to a crew's member may have waited for another member.
    for scope in queued_scopes(root, &store::records(root, Records::Open)).into_iter().chain(crews::queues(root)).collect::<HashSet<_>>() {
        if !session_running(root, &scope) { let _ = sessions::queue::drain_next_if_idle(root, &scope); }
    }
}

fn recover_running(root: &Path, d: &Dispatch) {
    let Some(child) = store::child(root, &d.child_id) else { return };
    let doc = d.proposal_id.as_deref().and_then(|pid| card_store::read_proposal(root, &child.target.domain, pid).ok().flatten());
    let Some(p) = doc else { return hooks::fail(root, &d.id, &crate::base::i18n::t(root, "dispatch.lost.session_gone", &[])) };
    let Some(r) = p.receipt.as_ref() else { return };
    if r.turn > d.turn.unwrap_or(0) { hooks::superseded(root, &d.id); return; }
    if r.harvested_at.is_some() {
        // Settled without the hook: read back what the harvest saved.
        let text = if r.is_design_ready() { None } else { card_store::read_session_summary(root, &p) };
        hooks::on_harvested(root, &p, text.as_deref());
        return;
    }
    let live = chrono::Utc::now() - chrono::Duration::days(proposals::SESSION_LIVE_WINDOW_DAYS);
    if store::time(d.sent_at.as_deref().unwrap_or(&d.created_at)).is_some_and(|t| t < live) {
        hooks::fail(root, &d.id, prompts::text(crate::base::runtime::locale(root), "subagent.st.expired"));
    }
}

/// The open to-do or session title a record's topic shows now.
pub(super) fn live_title(root: &Path, child: &Child) -> String {
    child.target.todo_id.as_deref()
        .and_then(|t| Todos::new(root).get(&child.target.domain, t).ok().flatten())
        .map(|t| validate::todo_title(&t)).filter(|t| !t.is_empty()).unwrap_or_else(|| child.title.clone())
}
