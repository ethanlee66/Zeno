//! Child topics and dispatch records: rows of the conversation database (`crate::data::session_store`).
//!
//! The database is the truth: a turn is started, harvested and reported by different processes (server, runner worker,
//! event router). Every change reads and writes its rows in one transaction, so the module rules of `session_store`
//! apply to the closures given to [`update`]. A session's proposal lock may be held around a call, never the other way
//! round.
pub(crate) mod hooks;

use crate::{
    base::{events, i18n, util::Result},
    data::{
        records::dispatch::{Child, Dispatch, State, Target},
        session_store::{self as db, dispatch::{self as rows, Records}},
    },
};
use std::{
    collections::HashSet,
    path::Path,
    sync::{Mutex, atomic::{AtomicU32, Ordering}},
    time::{Duration, Instant},
};

/// How long a reported record is kept (design §6).
const KEEP_DAYS: i64 = 30;

/// Millisecond times: "ended after the owner looked" has to be right within a second.
pub(crate) fn now() -> String { chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, false) }
pub(crate) fn time(at: &str) -> Option<chrono::DateTime<chrono::Utc>> { chrono::DateTime::parse_from_rfc3339(at).ok().map(|t| t.with_timezone(&chrono::Utc)) }

/// Ids sort by creation time, across processes too.
fn new_id(prefix: &str) -> String {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let (ms, seq) = (chrono::Utc::now().timestamp_millis(), SEQ.fetch_add(1, Ordering::Relaxed) & 0xffff);
    format!("{prefix}_{ms:011x}{seq:04x}{:04x}", std::process::id() & 0xffff)
}

/// A database that cannot be read counts as "nothing there": the chats, in the same database, tell the owner. Callers
/// that would delete or move something because of it use the functions that return a `Result`. Logged once a minute, as
/// pages poll.
fn or_none<T: Default>(root: &Path, res: Result<T>) -> T {
    static LOGGED: Mutex<Option<Instant>> = Mutex::new(None);
    res.unwrap_or_else(|e| {
        let mut last = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            *last = Some(Instant::now());
            events::log_error(root, &format!("Dispatch records not available: {}", events::redact(&e, 300)));
        }
        T::default()
    })
}

/// Every child topic, oldest first.
pub fn children(root: &Path) -> Vec<Child> { or_none(root, db::read(root, rows::children_on)) }
pub fn child(root: &Path, id: &str) -> Option<Child> { or_none(root, db::read(root, |c| rows::child_on(c, id))) }
/// The child topic that shows `target`.
pub fn child_of(root: &Path, target: &Target) -> Option<Child> { or_none(root, db::read(root, |c| rows::child_of_on(c, target))) }

/// The records asked for, oldest first.
pub(crate) fn records(root: &Path, which: Records) -> Vec<Dispatch> { or_none(root, db::read(root, |c| rows::records_on(c, which))) }
pub fn dispatch(root: &Path, id: &str) -> Option<Dispatch> { or_none(root, db::read(root, |c| rows::record_on(c, id))) }
#[cfg(test)]
pub(crate) fn dispatches(root: &Path) -> Vec<Dispatch> { records(root, Records::All) }

/// Read-modify-write in one transaction; the record when `f` changed it, else `None`.
pub(crate) fn update(root: &Path, id: &str, f: impl FnOnce(&mut Dispatch) -> bool) -> Option<Dispatch> {
    or_none(root, db::write(root, |c| {
        let Some(mut d) = rows::record_on(c, id)? else { return Ok(None) };
        if !f(&mut d) { return Ok(None); }
        rows::put_record_on(c, &d)?;
        Ok(Some(d))
    }))
}
/// [`update`] for a child topic.
pub(crate) fn update_child(root: &Path, id: &str, f: impl FnOnce(&mut Child) -> bool) -> Option<Child> {
    or_none(root, db::write(root, |c| {
        let Some(mut child) = rows::child_on(c, id)? else { return Ok(None) };
        if !f(&mut child) { return Ok(None); }
        rows::put_child_on(c, &child)?;
        Ok(Some(child))
    }))
}

/// Why [`insert`] stored nothing.
#[derive(Debug, PartialEq)]
pub(crate) enum Refused {
    /// The target already has a message waiting for a slot.
    AlreadyWaiting,
    /// The record to retry did not fail, or was not stopped.
    NotRetryable,
    /// It was retried before: the same instruction must not be carried out twice.
    AlreadyRetried,
    /// The lead sent this member back as often as it may by itself.
    EnoughRework,
    Failed(String),
}

/// Why something is not dispatched, in the owner's language.
pub(crate) fn refused(root: &Path, key: &str, args: &[(&str, &str)]) -> String { i18n::t(root, &format!("dispatch.refused.{key}"), args) }

pub(crate) fn refusal_text(root: &Path, why: Refused) -> String {
    match why {
        Refused::AlreadyWaiting => refused(root, "already_waiting", &[]),
        Refused::NotRetryable => i18n::t(root, "err.dispatch_not_retryable", &[]),
        Refused::AlreadyRetried => i18n::t(root, "err.dispatch_retried", &[]),
        Refused::EnoughRework => refused(root, "crew_rework", &[("max", &MAX_AUTO_STEPS.to_string())]),
        Refused::Failed(e) => e,
    }
}

/// What [`insert`] checks in the transaction that stores the record.
#[derive(Clone, Copy, Default)]
pub(crate) struct Checks<'a> {
    pub one_waiting: bool,
    /// The record this one repeats: it is marked as retried, and as dealt with when its topic was not told yet.
    pub retry_of: Option<&'a str>,
    /// A new step of a crew's job: it gets its number, and one the lead sent off by itself counts.
    pub new_step: bool,
}

/// Steps a crew's lead may send to one member in a job before the owner has to say something.
pub(crate) const MAX_AUTO_STEPS: usize = 2;

/// The steps of `member` the lead sent off by itself since the owner last asked for something in the job. Counted by
/// step: a retry or an approved plan repeats one.
pub(crate) fn auto_steps<'a>(job: impl Iterator<Item = &'a Dispatch> + Clone, member: &str) -> usize {
    let steps = job.filter_map(|d| d.crew.as_ref());
    let asked = steps.clone().filter(|c| !c.auto).map(|c| c.step).max().unwrap_or(0);
    steps.filter(|c| c.auto && c.step > asked && c.member_id == member).map(|c| c.step).collect::<HashSet<_>>().len()
}

/// Stores a new record for `target`, listed under the record's topic: the target's child topic is reused (moved there,
/// shown again) or created. A record without an `index` gets the next one of its batch.
pub(crate) fn insert(root: &Path, target: &Target, title: &str, mut d: Dispatch, checks: Checks) -> std::result::Result<(Child, Dispatch), Refused> {
    db::write(root, |c| {
        let known = match (&target.todo_id, &target.proposal_id) {
            (None, None) => rows::child_on(c, &d.child_id)?,
            _ => rows::child_of_on(c, target)?,
        };
        if checks.one_waiting && let Some(k) = &known && rows::records_on(c, Records::OfChild(&k.id))?.iter().any(|x| x.state == State::Waiting) {
            return Ok(Err(Refused::AlreadyWaiting));
        }
        let old = match checks.retry_of {
            Some(id) => match rows::record_on(c, id)? {
                Some(o) if o.retried_by.is_some() => return Ok(Err(Refused::AlreadyRetried)),
                Some(o) if o.state.retryable() => Some(o),
                _ => return Ok(Err(Refused::NotRetryable)),
            },
            None => None,
        };
        if checks.new_step && let Some(step) = &mut d.crew {
            let job = rows::records_on(c, Records::OfJob(&step.job_id))?;
            if step.auto && auto_steps(job.iter(), &step.member_id) >= MAX_AUTO_STEPS { return Ok(Err(Refused::EnoughRework)); }
            step.step = job.iter().filter_map(|d| d.crew.as_ref()).map(|c| c.step).max().unwrap_or(0) + 1;
        }
        let at = now();
        let mut child = known.unwrap_or_else(|| Child { id: new_id("c"), target: target.clone(), title: title.into(), created_at: at.clone(), ..Default::default() });
        (child.parent_chat, child.last_dispatch_at, child.hidden_at) = (d.chat_session.clone(), at.clone(), None);
        (d.id, d.child_id) = (new_id("d"), child.id.clone());
        if d.index == 0 { d.index = rows::next_index_on(c, &d.chat_session, &d.run_id)?; }
        if d.created_at.is_empty() { d.created_at = at.clone(); }
        rows::put_child_on(c, &child)?;
        rows::put_record_on(c, &d)?;
        if let Some(mut old) = old {
            old.retried_by = Some(d.id.clone());
            if old.followup_at.is_none() { (old.followup_at, old.reported) = (Some(at), true); }
            rows::put_record_on(c, &old)?;
        }
        Ok(Ok((child, d)))
    }).unwrap_or_else(|e| Err(Refused::Failed(e)))
}

/// Moves the children of a deleted topic, and every report still owed to it, to `to`; those in `finished` are hidden, unless they
/// were sent new work meanwhile.
pub(crate) fn reparent(root: &Path, from: &str, to: &str, finished: &HashSet<String>) {
    or_none(root, db::write(root, |c| {
        let open: HashSet<String> = rows::records_on(c, Records::Open)?.into_iter().map(|d| d.child_id).collect();
        for mut child in rows::children_on(c)?.into_iter().filter(|x| x.parent_chat == from) {
            child.parent_chat = to.into();
            if finished.contains(&child.id) && !open.contains(&child.id) { child.hidden_at.get_or_insert_with(now); }
            rows::put_child_on(c, &child)?;
        }
        for mut d in rows::records_on(c, Records::Unreported)?.into_iter().filter(|d| d.chat_session == from) {
            d.chat_session = to.into();
            rows::put_record_on(c, &d)?;
        }
        Ok(())
    }));
}

/// Whether something dispatched into a matching workspace has not started. A new topic has no session until it does, so
/// only these records know about it.
pub(crate) fn unsent(root: &Path, domain: impl Fn(&str) -> bool) -> Result<bool> {
    let (children, open) = db::read(root, |c| Ok((rows::children_on(c)?, rows::records_on(c, Records::Open)?)))?;
    let topics: HashSet<String> = children.into_iter().filter(|c| domain(&c.target.domain)).map(|c| c.id).collect();
    Ok(open.iter().any(|d| topics.contains(&d.child_id) && d.state != State::Running))
}

/// Drops records reported more than [`KEEP_DAYS`] days ago (the 23:00 job); child topics stay. Returns how many.
pub fn cleanup(root: &Path) -> usize {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(KEEP_DAYS);
    or_none(root, db::write(root, |c| {
        let old: Vec<String> = rows::records_on(c, Records::Reported)?.into_iter()
            .filter(|d| d.state.ended() && time(d.finished_at.as_deref().unwrap_or(&d.created_at)).is_some_and(|t| t < cutoff)).map(|d| d.id).collect();
        for id in &old { rows::delete_record_on(c, id)?; }
        Ok(old.len())
    }))
}
