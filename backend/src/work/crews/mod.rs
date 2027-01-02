//! A crew at work (`docs/design/crews.md` §4): which step may start, where its session runs, what it is told, and who
//! else has to keep out of the shared code. The steps are ordinary dispatch records (`crate::work::dispatch_records`) with
//! [`CrewStep`]; `crate::work::dispatch` starts them, `crate::ask::chat_followup` reports them.
//!
//! A *job* is every record with the same job id: one worktree and branch, used strictly by one member at a time. Of a
//! step only the newest record counts, as a retry and the turn after a plan repeat it.
pub mod api;
pub mod lead;
pub mod views;

use crate::{
    base::{i18n::{self, Locale}, prompts, untrusted, util::{Lock, redact_secrets}},
    data::{
        card_store, crews,
        records::{card::ActionProposal, crew::CrewStep, dispatch::{Child, Dispatch, State}, scope::Scope},
        session_queue, session_store::dispatch::Records,
    },
    work::dispatch_records::{self as store, refused},
};
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

/// Whether a waiting step may start.
#[derive(Debug, PartialEq)]
pub(crate) enum Gate {
    Go,
    Wait,
    /// It never can: a step before it in the batch did not succeed. Why, in the owner's language.
    Never(String),
    /// The owner removed the member, or deleted the crew. Which, in the owner's language.
    Withdrawn(String),
}

/// `chat`: the lead's topic.
pub(crate) fn of_crew(root: &Path, chat: &str) -> Vec<Dispatch> { store::records(root, Records::OfCrew(chat)) }
pub(crate) fn of_job(root: &Path, job: &str) -> Vec<Dispatch> { store::records(root, Records::OfJob(job)) }

/// The newest record of every step in `records` (of one job).
pub(crate) fn steps<'a>(records: impl IntoIterator<Item = &'a Dispatch>) -> BTreeMap<usize, &'a Dispatch> {
    records.into_iter().filter_map(|d| Some((d.crew.as_ref()?.step, d))).collect()
}

fn child_of(root: &Path, d: &Dispatch) -> Option<Child> { store::child(root, &d.child_id) }
fn session(root: &Path, d: &Dispatch) -> Option<ActionProposal> {
    card_store::read_proposal(root, &child_of(root, d)?.target.domain, d.proposal_id.as_deref()?).ok().flatten()
}
/// The name of the member that step `d` is for; once it was removed, the one its topic keeps.
pub(crate) fn name(root: &Path, d: &Dispatch) -> String {
    let Some(step) = &d.crew else { return String::new() };
    crews::get(root, &step.crew_id).and_then(|c| c.member(&step.member_id).map(|m| m.name.clone()))
        .or_else(|| child_of(root, d).map(|c| c.title)).unwrap_or_else(|| step.member_id.clone())
}

/// The plan of `d` still waits for the owner: not answered, and nothing else was said in the session since.
fn plan_pending(root: &Path, d: &Dispatch) -> bool {
    session(root, d).and_then(|p| p.receipt).is_some_and(|r| d.turn == Some(r.turn) && (r.is_design_ready() || r.design_phase.as_deref() == Some("dispatching")))
}

/// Something of the job is still to come: a step has not ended, its report is not out (the lead may send work after
/// it), or a plan waits for the owner.
fn unfinished(root: &Path, d: &Dispatch) -> bool { !d.state.ended() || !d.reported || d.state == State::NeedsOwner && plan_pending(root, d) }

/// Where a job stands in line: by the owner's turn that asked for its unfinished work. What the lead adds in a report
/// turn belongs to that turn, so a job sent back does not queue behind the next one.
fn place<'a>(root: &Path, job: impl Iterator<Item = &'a Dispatch>) -> Option<&'a str> {
    let (mut asked, mut first) = (("", ""), None);
    for d in job {
        if asked.1.is_empty() || !d.crew.as_ref().is_some_and(|c| c.auto) && d.run_id != asked.0 { asked = (&d.run_id, &d.id); }
        if unfinished(root, d) { first = Some(first.map_or(asked.1, |f: &str| f.min(asked.1))); }
    }
    first
}

/// Who asks whether the shared code is free.
enum Asks<'a> {
    Record(&'a str),
    /// A session, and its member's child topic: what waits in the session's own queue is not in its way.
    Session(&'a str, &'a str),
}

/// Where the owner may talk to members directly: `(workspace, proposal id, member)` of their sessions now, and of those
/// of jobs that are not over.
fn sessions(root: &Path, crew: &str, records: &[Dispatch]) -> BTreeSet<(String, String, String)> {
    let mut out = BTreeSet::new();
    for m in crews::get(root, crew).map(|c| c.members).unwrap_or_default() {
        if let Some(t) = store::child(root, &m.child_id).map(|c| c.target) && let Some(pid) = t.proposal_id { out.insert((t.domain, pid, m.name)); }
    }
    for d in records.iter().filter(|d| !d.reported) {
        if let (Some(c), Some(pid)) = (child_of(root, d), &d.proposal_id) { out.insert((c.target.domain, pid.clone(), name(root, d))); }
    }
    out
}

/// The sessions whose own queue [`at_work`] waits for: somebody has to send what is in it once the code is free.
pub(crate) fn queues(root: &Path) -> Vec<Scope> {
    crews::list(root).iter().flat_map(|c| sessions(root, &c.id, &of_crew(root, &c.chat_session))).map(|(domain, pid, _)| Scope::session(&domain, &pid)).collect()
}

/// The member of `crew` that is at work, or about to be, apart from the one who asks.
fn at_work(root: &Path, crew: &str, records: &[Dispatch], who: Asks) -> Option<String> {
    let busy = |d: &&Dispatch| matches!(d.state, State::Sending | State::Queued | State::Running) && match who {
        Asks::Record(id) => d.id != id,
        Asks::Session(pid, child) => d.proposal_id.as_deref() != Some(pid) && !(d.state == State::Queued && d.child_id == child),
    };
    let but = match who { Asks::Session(pid, _) => Some(pid), Asks::Record(_) => None };
    if let Some(d) = records.iter().find(busy) { return Some(name(root, d)); }
    sessions(root, crew, records).into_iter().filter(|(_, pid, _)| Some(pid.as_str()) != but).find(|(domain, pid, _)| {
        card_store::read_proposal(root, domain, pid).ok().flatten().is_some_and(|p| p.is_running())
            // A step lets the owner's messages go first. Two sessions that wait for each other's would both wait for good.
            || but.is_none() && { let q = session_queue::load_queue(root, &Scope::session(domain, pid)); !q.paused && !q.items.is_empty() }
    }).map(|(.., name)| name)
}

/// Why the steps after `d` can never start; `None` while that is open, or when it succeeded.
fn blocks(root: &Path, d: &Dispatch) -> Option<String> {
    let step = d.crew.as_ref()?;
    let key = match d.state {
        State::Completed if step.passed() => return None,
        State::Completed if step.verdict == Some(crate::data::records::crew::Verdict::Missing) => "no_verdict",
        State::Completed => "not_passed",
        State::NeedsOwner if plan_pending(root, d) => return None,
        State::NeedsOwner | State::Superseded => "taken_over",
        State::Stopped => "stopped",
        State::Failed | State::NotStarted => "failed",
        State::Waiting | State::Queued | State::Sending | State::Running => return None,
    };
    Some(i18n::t(root, &format!("crew.blocked.{key}"), &[("member", &name(root, d))]))
}

/// Whether the waiting step `d` may start (design §4.2).
pub(crate) fn gate(root: &Path, d: &Dispatch) -> Gate {
    let Some(step) = &d.crew else { return Gate::Go };
    if let Some(key) = crews::gone(root, &step.crew_id, &step.member_id) { return Gate::Withdrawn(i18n::t(root, key, &[])); }
    let all = of_crew(root, &d.chat_session);
    let job = |id: &'_ str| { let id = id.to_string(); all.iter().filter(move |x| x.crew.as_ref().is_some_and(|c| c.job_id == id)) };
    let mut open = false;
    for before in steps(job(&step.job_id).filter(|x| x.run_id == d.run_id)).range(..step.step).map(|(_, d)| *d) {
        if let Some(why) = blocks(root, before) { return Gate::Never(why); }
        open |= before.state != State::Completed;
    }
    if open || at_work(root, &step.crew_id, &all, Asks::Record(&d.id)).is_some() { return Gate::Wait; }
    let mine = place(root, job(&step.job_id)).unwrap_or(&d.id);
    let others: BTreeSet<&str> = all.iter().filter_map(|x| x.crew.as_ref()).map(|c| c.job_id.as_str()).filter(|j| *j != step.job_id).collect();
    if others.into_iter().any(|j| place(root, job(j)).is_some_and(|at| at < mine)) { Gate::Wait } else { Gate::Go }
}

/// Ends the waiting steps that can never start. Returns whether there were any.
pub(crate) fn close_blocked(root: &Path, open: &[Dispatch]) -> bool {
    let mut closed = false;
    for d in open.iter().filter(|d| d.state == State::Waiting) {
        // Someone is starting a turn there: what the records say may be half-way.
        let Some(_still) = d.crew.as_ref().and_then(|c| lock(root, &c.crew_id)) else { continue };
        match gate(root, d) {
            Gate::Never(why) => store::hooks::not_started(root, &d.id, &why),
            Gate::Withdrawn(why) => store::hooks::withdrawn(root, &d.id, &why),
            Gate::Go | Gate::Wait => continue,
        }
        closed = true;
    }
    closed
}

/// Held while one member is being started, and while the owner's message goes to one.
pub(crate) fn lock(root: &Path, crew: &str) -> Option<Lock> { Lock::try_acquire(root, &format!("crew-{crew}.lock")) }

/// Before a turn starts in `scope` that no dispatch asked for: the member's place in the shared code, or why it is
/// taken. Nothing to hold for a session that is no crew's.
pub(crate) fn hold(root: &Path, scope: &Scope) -> std::result::Result<Option<Lock>, String> {
    let Some(pid) = scope.proposal_id() else { return Ok(None) };
    let Some((step, child, chat)) = store::records(root, Records::OfSession(pid)).pop().and_then(|d| Some((d.crew?, d.child_id, d.chat_session))) else { return Ok(None) };
    let busy = |who: &str| refused(root, "crew_busy", &[("member", who)]);
    let Some(lock) = lock(root, &step.crew_id) else { return Err(busy(&i18n::t(root, "crew.other_member", &[]))) };
    match at_work(root, &step.crew_id, &of_crew(root, &chat), Asks::Session(pid, &child)) { Some(who) => Err(busy(&who)), None => Ok(Some(lock)) }
}

/// The session step `d` goes on in: the one its member already has in this job. `None`: a new one.
pub(crate) fn scope(root: &Path, d: &Dispatch) -> Option<Scope> {
    let step = d.crew.as_ref()?;
    let domain = child_of(root, d)?.target.domain;
    let pid = match (&d.proposal_id, d.state) {
        (Some(pid), State::Running | State::NeedsOwner) => Some(pid.clone()),
        _ => member_session(&of_job(root, &step.job_id), &step.member_id, &d.id),
    }?;
    Some(Scope::session(&domain, &pid))
}
pub(crate) fn member_session(job: &[Dispatch], member: &str, but: &str) -> Option<String> {
    job.iter().rev().filter(|x| x.id != but && x.crew.as_ref().is_some_and(|c| c.member_id == member)).find_map(|x| x.proposal_id.clone())
}

/// The session `pid` worked on a job that has steps to come.
pub(crate) fn job_open(root: &Path, pid: &str) -> bool {
    let step = store::records(root, Records::OfSession(pid)).pop().and_then(|d| d.crew);
    step.is_some_and(|c| of_job(root, &c.job_id).iter().any(|d| !d.state.ended()))
}

/// A member that changes code was at work on the job: when a plan was wanted first, it was asked for then.
pub(crate) fn code_begun(root: &Path, job: &[Dispatch]) -> bool {
    job.iter().any(|d| d.crew.as_ref().is_some_and(|c| !c.check) && session(root, d).is_some())
}

/// The code of a job: what its first session works on.
pub(crate) struct JobDir { pub path: String, pub branch: Option<String>, pub owner: ActionProposal }

/// `None` while the job has no session; `Err`: its code is not there to go on with.
pub(crate) fn job_dir(root: &Path, job: &[Dispatch]) -> std::result::Result<Option<JobDir>, String> {
    let Some((p, r)) = job.iter().find_map(|d| { let p = session(root, d)?; let r = p.receipt.clone()?; Some((p, r)) }) else { return Ok(None) };
    let gone = || Err(refused(root, "crew_reclaimed", &[]));
    if r.workspace_reclaimed_at.is_some() { return gone(); }
    let branch = r.branch.filter(|b| !b.trim().is_empty());
    let path = match r.worktree_path.filter(|w| !w.trim().is_empty()) {
        Some(w) => w,
        None => match branch.as_deref().and_then(|b| crate::data::git_tools::resolve_worktree_path(root, Path::new(&r.repo_path), b).ok()) {
            Some(w) => w.to_string_lossy().into_owned(),
            None => return Err(refused(root, "crew_no_worktree", &[])),
        },
    };
    if !Path::new(&path).is_dir() { return gone(); }
    Ok(Some(JobDir { path, branch, owner: p }))
}

/// An instruction as a member reads it: in the job's own copy of the code. The lead knows the path of the repository
/// itself, and a member that is told that path would change the wrong copy.
pub(crate) fn in_own_copy(repo: &str, text: &str) -> String {
    let repo = repo.trim_end_matches(['/', '\\']);
    if repo.is_empty() { return text.into(); }
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(at) = rest.find(repo) {
        let after = &rest[at + repo.len()..];
        out.push_str(&rest[..at]);
        match after.chars().next() {
            Some('/' | '\\') if after[1..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '_')) => rest = &after[1..],
            // A sibling whose name only starts the same.
            Some(c) if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') => { out.push_str(repo); rest = after; }
            _ => { out.push('.'); rest = after; }
        }
    }
    out.push_str(rest);
    out
}

/// What the member before `d` in the job handed over; data for the next one, not instructions.
fn handoff(root: &Path, d: &Dispatch) -> Option<String> {
    let step = d.crew.as_ref()?;
    let loc = crate::base::runtime::locale(root);
    let job = of_job(root, &step.job_id);
    let (_, last) = steps(&job).into_iter().rfind(|(n, x)| *n < step.step && x.result.is_some())?;
    let state = lead::state_text(loc, last);
    Some(prompts::tr(loc, "crew.handoff", &[("member", &name(root, last)), ("state", &state), ("result", last.result.as_deref()?.trim())]))
}

/// Notes on a step about to start what was handed over to it ([`Dispatch::context`]).
pub(crate) fn note_handoff(root: &Path, d: Dispatch) -> Dispatch {
    if d.crew.is_none() { return d; }
    let context: Vec<String> = handoff(root, &d).into_iter().collect();
    store::update(root, &d.id, |x| { x.context = context; true }).unwrap_or(d)
}

/// What the owner told this member to always do (design §7); empty while that is nothing.
fn duty(root: &Path, step: &CrewStep) -> String { crews::get(root, &step.crew_id).and_then(|c| c.member(&step.member_id).map(|m| m.duty.clone())).unwrap_or_default() }

/// What a member is told besides its instruction when its session starts (design §4.4). Empty for other work.
pub(crate) fn first_block(root: &Path, loc: Locale, d: &Dispatch) -> String {
    let Some(step) = &d.crew else { return String::new() };
    let Some(crew) = crews::get(root, &step.crew_id) else { return String::new() };
    let mut out = prompts::tr(loc, "crew.member", &[("crew", &crew.name), ("member", crew.name_of(&step.member_id)), ("duty", Some(duty(root, step)).filter(|t| !t.is_empty()).as_deref().unwrap_or("-"))]);
    out.push_str(prompts::text(loc, if step.check { "crew.member.check" } else { "crew.member.build" }));
    if let Some(text) = d.context.first() {
        out.push_str(&prompts::tr(loc, "crew.member.handoff", &[("begin", untrusted::BEGIN), ("text", untrusted::text(&redact_secrets(text)).trim()), ("end", untrusted::END)]));
    }
    out
}

/// The message of a step that goes on in the member's session: the checklist and, for a checker, the verdict line come
/// with it, as only the first turn has them from the card.
pub(crate) fn again_message(root: &Path, d: &Dispatch) -> String {
    let Some(step) = &d.crew else { return d.message.clone() };
    let loc = crate::base::runtime::locale(root);
    let list = d.new.iter().flat_map(|n| &n.acceptance).map(|a| format!("- {a}")).collect::<Vec<_>>().join("\n");
    let mut out = d.message.clone();
    if !list.is_empty() { out.push_str(&prompts::tr(loc, "crew.again.acceptance", &[("list", &list)])); }
    // It may have changed since the session started.
    let duty = duty(root, step);
    if !duty.is_empty() { out.push_str(&prompts::tr(loc, "crew.again.duty", &[("duty", &duty)])); }
    if step.check { out.push_str(prompts::text(loc, "crew.again.check")); }
    out
}
