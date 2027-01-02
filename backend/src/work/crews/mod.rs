//! A crew at work (`docs/design/crews.md` §4): which step may start, where its session runs, what it is told, and who
//! else has to keep out of the shared code. The steps are ordinary dispatch records (`crate::work::dispatch_records`) with
//! [`CrewStep`]; `crate::work::dispatch` starts them, `crate::ask::chat_followup` reports them.
//!
//! A *job* is every record with the same job id, done strictly by one member at a time, with one worktree and branch in
//! each repository it touches. Of a step only the newest record counts, as a retry and the turn after a plan repeat it.
//! A job that only looks into something ([`is_apart`]) changes nothing, so it and the others do not wait for each other.
pub mod api;
pub mod lead;
mod member;
pub mod views;

pub(crate) use member::{again_message, first_block, note_handoff, owner_said, with_names};

use crate::{
    base::{i18n, util::Lock},
    data::{
        card_store, crews,
        records::{card::ActionProposal, crew::{Crew, CrewStep, repo_name}, dispatch::{Child, Dispatch, State}, scope::Scope},
        session_queue, session_store::dispatch::Records,
    },
    work::dispatch_records::{self as store, refused},
};
use std::{collections::BTreeMap, path::Path};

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

/// Of the records of a crew, those of one job.
fn job_in<'a>(all: &'a [Dispatch], job: &'a str) -> impl Iterator<Item = &'a Dispatch> + Clone { all.iter().filter(move |d| d.crew.as_ref().is_some_and(|c| c.job_id == job)) }
/// The jobs of these records, the one with the newest record first.
pub(crate) fn job_ids(all: &[Dispatch]) -> Vec<&str> {
    let mut ids = vec![];
    for id in all.iter().rev().filter_map(|d| d.crew.as_ref()).map(|c| c.job_id.as_str()) { if !ids.contains(&id) { ids.push(id); } }
    ids
}
/// Every step of the job only looks into something. One step that changes or checks code makes it an ordinary job.
fn is_apart<'a>(job: impl IntoIterator<Item = &'a Dispatch>) -> bool {
    let mut steps = job.into_iter().filter_map(|d| d.crew.as_ref()).peekable();
    steps.peek().is_some() && steps.all(|c| c.look)
}
/// The newest job that changes or checks code.
fn newest_ordinary(all: &[Dispatch]) -> Option<&str> { job_ids(all).into_iter().find(|id| !is_apart(job_in(all, id))) }

/// The repository step `d` works in.
pub(crate) fn repo_of(root: &Path, d: &Dispatch) -> String {
    d.new.as_ref().and_then(|n| n.repo.clone())
        .or_else(|| crews::get(root, &d.crew.as_ref()?.crew_id).map(|c| c.repo)).unwrap_or_default()
}
/// [`name`], with the repository when the crew has several.
pub(crate) fn name_in(root: &Path, crew: &Crew, d: &Dispatch) -> String {
    match crew.repo_label(&repo_of(root, d)) { Some(repo) => format!("{} · {repo}", name(root, d)), None => name(root, d) }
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

/// Nothing of the job is running, to be reported, or waiting for the owner.
pub(crate) fn at_rest(root: &Path, job: &[Dispatch]) -> bool { !job.iter().any(|d| unfinished(root, d)) }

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

/// Who asks whether it may start, for a step or in the session of one.
enum Asks<'a> {
    Record(&'a str),
    /// A session, and its member's child topic: what waits in the session's own queue is not in its way.
    Session(&'a str, &'a str),
}

/// A session of a member, and the job it belongs to; that one is unknown once its records are gone.
struct Seat { scope: Scope, name: String, member: String, job: Option<String> }

/// Where the owner may talk to members directly: their sessions now, and those of jobs that are not over or can be
/// handed over.
fn sessions(root: &Path, crew: &str, records: &[Dispatch]) -> Vec<Seat> {
    let mut out: BTreeMap<String, Seat> = BTreeMap::new();
    for m in crews::get(root, crew).map(|c| c.members).unwrap_or_default() {
        let Some(t) = store::child(root, &m.child_id).map(|c| c.target) else { continue };
        let Some(pid) = t.proposal_id else { continue };
        let job = records.iter().rfind(|d| d.proposal_id.as_deref() == Some(pid.as_str())).and_then(|d| Some(d.crew.as_ref()?.job_id.clone()));
        out.insert(pid.clone(), Seat { scope: Scope::session(&t.domain, &pid), name: m.name, member: m.id, job });
    }
    let (open, newest): (Vec<&str>, _) = (records.iter().filter(|d| !d.reported).filter_map(|d| Some(d.crew.as_ref()?.job_id.as_str())).collect(), newest_ordinary(records));
    for d in records {
        let (Some(step), Some(pid)) = (&d.crew, &d.proposal_id) else { continue };
        if out.contains_key(pid) || !open.contains(&step.job_id.as_str()) && newest != Some(step.job_id.as_str()) { continue; }
        let Some(c) = child_of(root, d) else { continue };
        out.insert(pid.clone(), Seat { scope: Scope::session(&c.target.domain, pid), name: name(root, d), member: step.member_id.clone(), job: Some(step.job_id.clone()) });
    }
    out.into_values().collect()
}

/// The sessions whose own queue [`at_work`] waits for: somebody has to send what is in it once the code is free.
pub(crate) fn queues(root: &Path) -> Vec<Scope> {
    crews::list(root).iter().flat_map(|c| sessions(root, &c.id, &of_crew(root, &c.chat_session))).map(|s| s.scope).collect()
}

/// The member that is at work, or about to be, and that `who` has to wait for; `step` is theirs. Everyone waits for work
/// in the same job and for what the same member does; of different jobs, those that change or check code for each other.
fn at_work(root: &Path, records: &[Dispatch], who: Asks, step: &CrewStep) -> Option<String> {
    let apart = is_apart(job_in(records, &step.job_id));
    let in_way = |job: Option<&str>, member: &str| job == Some(step.job_id.as_str()) || member == step.member_id || !apart && !job.is_some_and(|j| is_apart(job_in(records, j)));
    let busy = |d: &&Dispatch| matches!(d.state, State::Sending | State::Queued | State::Running) && match who {
        Asks::Record(id) => d.id != id,
        Asks::Session(pid, child) => d.proposal_id.as_deref() != Some(pid) && !(d.state == State::Queued && d.child_id == child),
    } && d.crew.as_ref().is_some_and(|c| in_way(Some(&c.job_id), &c.member_id));
    let but = match who { Asks::Session(pid, _) => Some(pid), Asks::Record(_) => None };
    if let Some(d) = records.iter().find(busy) { return Some(name(root, d)); }
    sessions(root, &step.crew_id, records).into_iter().filter(|s| s.scope.proposal_id() != but && in_way(s.job.as_deref(), &s.member)).find(|s| {
        card_store::read_proposal(root, s.scope.domain(), s.scope.proposal_id().unwrap_or_default()).ok().flatten().is_some_and(|p| p.is_running())
            // A step lets the owner's messages go first. Two sessions that wait for each other's would both wait for good.
            || but.is_none() && { let q = session_queue::load_queue(root, &s.scope); !q.paused && !q.items.is_empty() }
    }).map(|s| s.name)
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
    let job = || job_in(&all, &step.job_id);
    let batch = |run: &str| { let run = run.to_string(); steps(job().filter(move |x| x.run_id == run)) };
    let mut open = false;
    for before in batch(&d.run_id).range(..step.step).map(|(_, d)| *d) {
        if let Some(why) = blocks(root, before) { return Gate::Never(why); }
        open |= before.state != State::Completed;
    }
    // A step asked for earlier in the job may wait for its member alone, who looks into something else. One behind a plan
    // does not hold up what the owner asks for meanwhile.
    open = open || steps(job()).range(..step.step).any(|(n, x)| {
        x.state == State::Waiting && x.run_id != d.run_id && !batch(&x.run_id).range(..*n).any(|(_, b)| b.state == State::NeedsOwner)
    });
    if open || at_work(root, &all, Asks::Record(&d.id), step).is_some() { return Gate::Wait; }
    if is_apart(job()) { return Gate::Go; }
    let mine = place(root, job()).unwrap_or(&d.id);
    let ahead = |j: &str| j != step.job_id && !is_apart(job_in(&all, j)) && place(root, job_in(&all, j)).is_some_and(|at| at < mine);
    if job_ids(&all).into_iter().any(ahead) { Gate::Wait } else { Gate::Go }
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
    if let Some(who) = at_work(root, &of_crew(root, &chat), Asks::Session(pid, &child), &step) { return Err(busy(&who)); }
    show(root, &child, pid);
    Ok(Some(lock))
}

/// The member's topic shows the session it goes on in: it may have one in each repository of a job.
pub(crate) fn show(root: &Path, child: &str, pid: &str) {
    store::update_child(root, child, |c| c.target.proposal_id.replace(pid.into()).as_deref() != Some(pid));
}

/// The session step `d` goes on in: the one its member already has in this job and repository. `None`: a new one.
pub(crate) fn scope(root: &Path, d: &Dispatch) -> Option<Scope> {
    let step = d.crew.as_ref()?;
    let domain = child_of(root, d)?.target.domain;
    let pid = match (&d.proposal_id, d.state) {
        (Some(pid), State::Running | State::NeedsOwner) => Some(pid.clone()),
        _ => member_session(root, &of_job(root, &step.job_id), &step.member_id, &repo_of(root, d), &d.id),
    }?;
    Some(Scope::session(&domain, &pid))
}
pub(crate) fn member_session(root: &Path, job: &[Dispatch], member: &str, repo: &str, but: &str) -> Option<String> {
    job.iter().rev().filter(|x| x.id != but && x.crew.as_ref().is_some_and(|c| c.member_id == member) && repo_of(root, x) == repo).find_map(|x| x.proposal_id.clone())
}

/// The session `pid` worked on a job that has steps to come.
pub(crate) fn job_open(root: &Path, pid: &str) -> bool {
    let step = store::records(root, Records::OfSession(pid)).pop().and_then(|d| d.crew);
    step.is_some_and(|c| of_job(root, &c.job_id).iter().any(|d| !d.state.ended()))
}

/// A member that changes code was at work on the job in `repo`: when that wants a plan first, it was asked for then.
pub(crate) fn code_begun(root: &Path, job: &[Dispatch], repo: &str) -> bool {
    job.iter().any(|d| d.crew.as_ref().is_some_and(CrewStep::builds) && repo_of(root, d) == repo && session(root, d).is_some())
}

/// The code of a job in one repository: what its first session there works on.
pub(crate) struct JobDir { pub path: String, pub branch: Option<String>, pub owner: ActionProposal }

/// `None` while the job has no session in `repo`; `Err`: its code is not there to go on with.
pub(crate) fn job_dir(root: &Path, job: &[Dispatch], repo: &str) -> std::result::Result<Option<JobDir>, String> {
    let Some((p, r)) = job.iter().filter(|d| repo_of(root, d) == repo).find_map(|d| { let p = session(root, d)?; let r = p.receipt.clone()?; Some((p, r)) }) else { return Ok(None) };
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

/// The repositories the job has code in.
pub(crate) fn job_repos(root: &Path, job: &[Dispatch]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for repo in job.iter().filter(|d| d.proposal_id.is_some()).map(|d| repo_of(root, d)) { if !out.contains(&repo) { out.push(repo); } }
    out
}

/// A text as a member working in `repo` reads it: in the job's own copy of the code. The lead knows the paths of the
/// repositories themselves, and a member that is told one would change the wrong copy. Another repository of the crew is
/// called by its name.
pub(crate) fn in_own_copy(crew: &Crew, repo: &str, text: &str) -> String {
    let mut paths: Vec<&str> = crew.repos().chain([repo]).collect();
    // One inside another comes before it.
    paths.sort_by_key(|p| (std::cmp::Reverse(p.len()), *p));
    paths.dedup();
    paths.into_iter().fold(text.to_string(), |text, path| without_path(path, if path == repo { "" } else { repo_name(path) }, &text))
}

/// `text` with the directory `repo` called `name`; an empty name makes its paths relative.
fn without_path(repo: &str, name: &str, text: &str) -> String {
    let repo = repo.trim_end_matches(['/', '\\']);
    if repo.is_empty() { return text.into(); }
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(at) = rest.find(repo) {
        let after = &rest[at + repo.len()..];
        out.push_str(&rest[..at]);
        match after.chars().next() {
            Some('/' | '\\') if name.is_empty() && after[1..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '_')) => rest = &after[1..],
            // A sibling whose name only starts the same.
            Some(c) if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') => { out.push_str(repo); rest = after; }
            _ => { out.push_str(if name.is_empty() { "." } else { name }); rest = after; }
        }
    }
    out.push_str(rest);
    out
}
