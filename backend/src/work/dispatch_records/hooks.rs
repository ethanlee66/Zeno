//! What moves a dispatch record from state to state (design §7.6). Each hook runs where the event happens, in
//! whichever process that is, and only ever moves a record forward.
use super::Checks;
use crate::{
    base::util::{clip_middle, redact_secrets},
    data::{
        card_store, git_tools, records::{card::{ActionProposal, CREATED_BY_TODO_ADE}, crew::{Verdict, split_verdict}, dispatch::{Dispatch, State}},
        session_store::dispatch::Records, session_queue::SessionQueueView,
    },
    engines::{runners::managed_cli, task_session, verify::{evidence, git_snap}},
    work::dispatch_records as store,
};
use std::path::Path;

/// The saved conclusion (design §6).
const RESULT_MAX_CHARS: usize = 4_000;
const MAX_FILES: usize = 20;
const REASON_MAX_CHARS: usize = 300;

/// Moves an open record to `state` and stamps its end.
fn end(root: &Path, id: &str, state: State, reason: Option<&str>) -> Option<Dispatch> {
    store::update(root, id, |d| {
        if d.state.ended() { return false; }
        (d.state, d.finished_at, d.queue_item_id) = (state, Some(store::now()), None);
        if let Some(why) = reason { d.reason = Some(crate::base::events::redact(why, REASON_MAX_CHARS)); }
        // What was noted for a turn that never ran must not claim a later one.
        if state == State::NotStarted { (d.proposal_id, d.turn, d.runner_session_id) = (None, None, None); }
        true
    })
}

pub(crate) fn not_started(root: &Path, id: &str, why: &str) {
    if end(root, id, State::NotStarted, Some(why)).is_none() { return; }
    crate::base::events::log_warn(root, &format!("Dispatch {id} not started: {}", crate::base::events::redact(why, 200)));
}
pub(crate) fn fail(root: &Path, id: &str, why: &str) { end(root, id, State::Failed, Some(why)); }
pub(crate) fn superseded(root: &Path, id: &str) { end(root, id, State::Superseded, None); }

/// The message is about to become turn `turn` of session `pid`.
pub(crate) fn expect_turn(root: &Path, id: &str, pid: &str, turn: u32) {
    let before = (turn > 0)
        .then(|| {
            let d = store::dispatch(root, id)?;
            let c = store::child(root, &d.child_id)?;
            let p = card_store::read_proposal(root, &c.target.domain, pid).ok().flatten()?;
            Some(Before::of(root, &p, d.crew.is_some()))
        })
        .flatten();
    store::update(root, id, |d| {
        (d.proposal_id, d.turn) = (Some(pid.into()), Some(turn));
        if let Some(before) = before { before.note(d); }
        true
    });
}

/// A new session is about to start in the worktree that `owner` works in: what is there already is not its doing.
pub(crate) fn expect_shared(root: &Path, id: &str, owner: &ActionProposal) {
    let before = Before::of(root, owner, true);
    store::update(root, id, |d| { before.note(d); true });
}

/// The code before a turn, so that earlier changes are not blamed on it.
struct Before { mark: Option<String>, base: Option<String> }
impl Before {
    /// `shared`: others worked in the same place, so the turn is measured from the commit it starts at.
    fn of(root: &Path, p: &ActionProposal, shared: bool) -> Self {
        let dir = p.receipt.as_ref().and_then(|r| r.worktree_path.as_deref()).filter(|_| shared);
        let base = dir.and_then(|d| git_tools::rev_parse(root, Path::new(d), "HEAD"));
        Self { mark: git_snap::proposal_changes(root, &since(p, base.as_deref())).fingerprint, base }
    }
    fn note(self, d: &mut Dispatch) {
        if self.mark.is_some() { d.before_change_mark = self.mark; }
        if let Some(step) = &mut d.crew { step.base = self.base; }
    }
}

/// `p` as if its worktree had been created at `base`.
fn since(p: &ActionProposal, base: Option<&str>) -> ActionProposal {
    let mut p = p.clone();
    if let (Some(base), Some(r)) = (base, p.receipt.as_mut()) { (r.base_sha, r.attached_worktrees) = (Some(base.into()), vec![]); }
    p
}

/// The turn has started (`p`: the session after the start).
pub(crate) fn on_sent(root: &Path, id: &str, p: &ActionProposal) {
    let Some(r) = p.receipt.as_ref() else { return };
    store::update(root, id, |d| {
        // A quick turn may have ended, and been settled, before its start was noted.
        if d.state == State::Sending { d.state = State::Running; }
        // Read back after a restart, the session may be further on than this turn.
        let turn = d.turn.filter(|_| d.proposal_id.as_deref() == Some(p.id.as_str())).unwrap_or(r.turn);
        (d.proposal_id, d.turn, d.runner_session_id) = (Some(p.id.clone()), Some(turn), Some(r.session_id.clone()));
        true
    });
}

/// The message waits in its session's queue.
pub(crate) fn on_queued(root: &Path, id: &str, queue: &SessionQueueView) {
    let item = queue.items.iter().find(|i| i.dispatch_id.as_deref() == Some(id)).map(|i| i.id.clone());
    let reason = queue.paused.then(|| crate::base::i18n::t(root, "dispatch.queue_paused", &[]));
    store::update(root, id, |d| {
        if d.state != State::Sending { return false; }
        (d.state, d.queue_item_id, d.sent_at, d.reason) = (State::Queued, item, None, reason);
        true
    });
}

/// The owner changed the waiting message.
pub(crate) fn on_edited(root: &Path, id: &str, message: &str, inputs: Vec<crate::data::records::task::InputRef>) {
    store::update(root, id, |d| {
        (d.message, d.inputs) = (message.into(), inputs);
        true
    });
}

/// Sending it now failed, and it stays in the session's queue.
pub(crate) fn still_queued(root: &Path, id: &str, item: Option<String>, why: &str) {
    store::update(root, id, |d| {
        if d.state != State::Sending { return false; }
        (d.state, d.sent_at, d.queue_item_id, d.reason) = (State::Queued, None, item, Some(crate::base::events::redact(why, REASON_MAX_CHARS)));
        (d.proposal_id, d.turn, d.runner_session_id) = (None, None, None);
        true
    });
}

/// The owner took it back out of the session's queue.
pub(crate) fn on_recalled(root: &Path, id: &str) { end(root, id, State::Stopped, None); }

/// The owner removed who was to do it.
pub(crate) fn withdrawn(root: &Path, id: &str, why: &str) { end(root, id, State::Stopped, Some(why)); }

/// Whether `p`'s current turn works on record `d`. A to-do's first session has no id before it is created, so the
/// record being sent is told by its to-do and the time.
pub(crate) fn matches(root: &Path, d: &Dispatch, p: &ActionProposal) -> bool {
    let turn = p.receipt.as_ref().map_or(0, |r| r.turn);
    if d.proposal_id.is_some() || d.state != State::Sending { return d.proposal_id.as_deref() == Some(p.id.as_str()) && d.turn == Some(turn); }
    let since = d.sent_at.as_deref().and_then(store::time).map(|t| t - chrono::Duration::seconds(1));
    turn == 0 && p.created_by == CREATED_BY_TODO_ADE
        && store::time(&p.created_at).zip(since).is_some_and(|(made, since)| made >= since)
        && store::child(root, &d.child_id).is_some_and(|c| c.target.domain == p.domain && c.target.todo_id.is_some() && c.target.todo_id == p.todo_id)
}

/// The open records of `p`'s current turn.
fn open_records(root: &Path, p: &ActionProposal) -> Vec<Dispatch> {
    store::records(root, Records::Open).into_iter().filter(|d| matches!(d.state, State::Running | State::Sending) && matches(root, d, p)).collect()
}

/// Whether the turn that just ended was dispatched: its topic reports it, so no notice of its own goes out.
pub fn owns_turn(root: &Path, p: &ActionProposal) -> bool { !open_records(root, p).is_empty() }

/// The turn ended and was harvested. Runs before the next queued message is sent, which would overwrite its result.
pub(crate) fn on_harvested(root: &Path, p: &ActionProposal, text: Option<&str>) {
    let open = open_records(root, p);
    let Some(r) = p.receipt.as_ref().filter(|_| !open.is_empty()) else { return };
    let plan = r.is_design_ready();
    let state = match r.session_status.as_deref() {
        Some("failed" | "error") => State::Failed,
        Some("cancelled") => State::Stopped,
        _ if plan => State::NeedsOwner,
        _ => State::Completed,
    };
    let last = if plan { card_store::read_design_plan(root, &p.domain, &p.id).or_else(|| text.map(str::to_string)) } else { text.map(str::to_string) };
    let files: Vec<String> = r.delivery.as_ref().filter(|_| !plan).map(|d| d.files.iter().take(MAX_FILES).map(|f| f.name.clone()).collect()).unwrap_or_default();
    let next = managed_cli::read_messages(root, &r.session_id, 1).pop().and_then(|m| m.next).map(|n| n.text);
    let harvest_ctx = (state == State::Completed && open.iter().any(|d| !d.plan_only))
        .then(|| evidence::HarvestContext::collect(root, &since(p, open.iter().find_map(|d| d.crew.as_ref()?.base.as_deref())), open.iter().any(|d| d.crew.as_ref().is_some_and(|c| !c.builds()))))
        .flatten();
    for d in open {
        let note = delivery_note(p, &d).filter(|_| !plan);
        let mut verification = harvest_ctx
            .as_ref()
            .and_then(|ctx| ctx.assess(d.plan_only, d.before_change_mark.as_deref(), &[note.as_deref(), last.as_deref()]));
        let (mut note, mut last, mut verdict) = (note, last.clone(), None);
        if state == State::Completed && d.crew.as_ref().is_some_and(|c| c.check) {
            // A checker changes nothing, so what it ran is asked for separately.
            if let (Some(v), Some(ctx)) = (&mut verification, &harvest_ctx) && !v.code_changed {
                v.evidence = ctx.evidence(&[note.as_deref(), last.as_deref()]);
                v.verified = !v.evidence.is_empty();
            }
            let mut take = |text: &mut Option<String>| {
                let Some((v, rest)) = text.as_deref().map(split_verdict) else { return };
                if v != Verdict::Missing { verdict = verdict.or(Some(v)); *text = Some(rest); }
            };
            take(&mut last);
            take(&mut note);
            verdict = verdict.or(Some(Verdict::Missing));
        }
        let result = note.or(last)
            .map(|t| clip_middle(redact_secrets(&t).trim(), RESULT_MAX_CHARS))
            .filter(|t| !t.is_empty());
        store::update(root, &d.id, |d| {
            if d.state.ended() { return false; }
            (d.state, d.finished_at) = (state, Some(store::now()));
            (d.proposal_id, d.turn, d.runner_session_id) = (Some(p.id.clone()), Some(r.turn), Some(r.session_id.clone()));
            (d.result, d.files, d.next, d.verification) = (result, files.clone(), next.clone(), verification.clone());
            if let Some(step) = &mut d.crew { step.verdict = verdict; }
            true
        });
    }
}

/// The session's `DELIVERY.md`, when this very turn wrote it.
fn delivery_note(p: &ActionProposal, d: &Dispatch) -> Option<String> {
    let dir = p.receipt.as_ref()?.session_dir.as_deref().map(Path::new)?;
    let written: chrono::DateTime<chrono::Utc> = std::fs::metadata(dir.join(task_session::DELIVERY_MD)).ok()?.modified().ok()?.into();
    let sent = store::time(d.sent_at.as_deref()?)?;
    (written >= sent).then(|| task_session::read_delivery_md(dir)).flatten()
}

/// The owner stopped the running turn (which skips the harvest).
pub(crate) fn on_stopped(root: &Path, p: &ActionProposal) {
    for d in open_records(root, p) { end(root, &d.id, State::Stopped, None); }
}

/// The owner cuts in: called before the running turn is stopped.
pub(crate) fn on_interrupted(root: &Path, domain: &str, pid: &str) {
    let Ok(Some(p)) = card_store::read_proposal(root, domain, pid) else { return };
    for d in open_records(root, &p) { superseded(root, &d.id); }
}

/// The owner approved a plan or sent it back (`verify::design`): the answered turn (`turn`) is over, and the one the
/// answer started is followed and reported on its own.
pub(crate) fn on_design_sent(root: &Path, p: &ActionProposal, turn: u32, approved: bool, note: &str) {
    let Some(r) = p.receipt.as_ref() else { return };
    let answered = store::records(root, Records::OfSession(&p.id)).into_iter().rfind(|d| d.turn.is_some_and(|t| t <= turn));
    let Some(old) = answered else { return };
    let old = store::update(root, &old.id, |d| {
        if d.state != State::NeedsOwner { return false; }
        d.state = State::Completed;
        // The owner has read the plan: nothing left to tell.
        if d.followup_at.is_none() { (d.followup_at, d.reported) = (Some(store::now()), true); }
        true
    }).unwrap_or(old);
    let Some(child) = store::child(root, &old.child_id) else { return };
    let message = match (approved, note.trim()) {
        (true, "") => crate::base::i18n::t(root, "dispatch.plan_approved", &[]),
        (true, note) => format!("{}\n{}", crate::base::i18n::t(root, "dispatch.plan_approved", &[]), redact_secrets(note)),
        (false, note) => redact_secrets(note),
    };
    // When revising (`!approved`), the next turn is `plan_only` and `proposals::design::api_send` already recorded
    // `design_base`, so skip redundant git scanning here.
    let before = approved.then(|| Before::of(root, p, old.crew.is_some()));
    let mut next = Dispatch {
        message, plan_only: !approved, chat_session: child.parent_chat.clone(), run_id: old.run_id, index: old.index, new: old.new,
        state: State::Running, proposal_id: Some(p.id.clone()), turn: Some(r.turn), runner_session_id: Some(r.session_id.clone()),
        sent_at: Some(store::now()), crew: old.crew.as_ref().map(|c| c.again()), ..Default::default()
    };
    if let Some(before) = before { before.note(&mut next); }
    if let Err(e) = store::insert(root, &child.target, &child.title, next, Checks::default()) {
        crate::base::events::log_error(root, &format!("Dispatch: the turn after a plan could not be recorded (proposal_id={}): {}", p.id, crate::base::events::redact(&store::refusal_text(root, e), 160)));
    }
}
