//! Child topics and dispatch records: rows of the conversation database (`crate::session_store`).
//!
//! The database is the truth: a turn is started, harvested and reported by different processes (server, runner worker,
//! event router). Every change reads and writes its rows in one transaction, so the module rules of `session_store`
//! apply to the closures given to [`update`]. A session's proposal lock may be held around a call, never the other way
//! round.
use crate::{
    events,
    session_store::{self as db, dispatch::{self as rows, Records}},
    sessions::Scope,
    task_session::InputRef,
    util::Result,
    verify::evidence::Verification,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::Path,
    sync::{Mutex, atomic::{AtomicU32, Ordering}},
    time::{Duration, Instant},
};

/// How long a reported record is kept (design §6).
const KEEP_DAYS: i64 = 30;

/// What a child topic shows: a to-do (whichever session runs it), or one session. Neither id is set while a new topic
/// waits for its turn: its session is created when it starts.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Target {
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
}

impl Target {
    pub fn of(scope: &Scope) -> Self {
        Self { domain: scope.domain().into(), todo_id: scope.todo_id().map(str::to_string), proposal_id: scope.proposal_id().map(str::to_string) }
    }
    pub fn scope(&self) -> Option<Scope> {
        match (&self.todo_id, &self.proposal_id) {
            (Some(t), _) => Some(Scope::todo(&self.domain, t)),
            (None, Some(p)) => Some(Scope::session(&self.domain, p)),
            _ => None,
        }
    }
}

/// "This session is listed under that chat topic", without any content of its own. One per target: dispatching to it
/// from another topic moves it there.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Child {
    pub id: String,
    pub target: Target,
    /// Chat session id of the topic it is listed under.
    pub parent_chat: String,
    pub title: String,
    pub created_at: String,
    pub last_dispatch_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden_at: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waits for a free slot.
    #[default]
    Waiting,
    /// Waits in its session's own queue, behind the running turn.
    Queued,
    Sending,
    Running,
    /// The plan is ready for the owner's approval.
    NeedsOwner,
    Completed,
    Failed,
    NotStarted,
    /// Stopped or recalled by the owner.
    Stopped,
    /// The owner cut in with a message of their own.
    Superseded,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting", Self::Queued => "queued", Self::Sending => "sending", Self::Running => "running",
            Self::NeedsOwner => "needs_owner", Self::Completed => "completed", Self::Failed => "failed",
            Self::NotStarted => "not_started", Self::Stopped => "stopped", Self::Superseded => "superseded",
        }
    }
    /// Nothing more happens to the record.
    pub fn ended(self) -> bool { !matches!(self, Self::Waiting | Self::Queued | Self::Sending | Self::Running) }
    /// The owner may have the same message sent once more.
    pub fn retryable(self) -> bool { matches!(self, Self::Failed | Self::NotStarted | Self::Stopped) }
}

/// How the session of a new topic is created once it is its turn.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NewTopic {
    /// Git repository; the session always gets a worktree of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Plain folder: named in the instructions, the session runs in its own directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub acceptance: Vec<String>,
}

/// One message Ask Zeno sent to a session, followed until that turn ends and is reported.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Dispatch {
    pub id: String,
    pub child_id: String,
    pub message: String,
    pub plan_only: bool,
    /// The topic that hears about the result; `run_id` is the batch.
    pub chat_session: String,
    pub run_id: String,
    /// Number within the batch, from 1: the report uses the numbers the owner saw.
    pub index: usize,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_session_id: Option<String>,
    /// The session and the turn of it (`SessionExecutionReceipt::turn`) that work on this message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<InputRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<NewTopic>,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The turn's conclusion, saved when it ended: the session's own summary is overwritten by its next turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// The next line the session itself suggested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Git change fingerprint before a follow-up turn started, so earlier turns' edits are not blamed on this turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_change_mark: Option<String>,
    /// Code/config change and verification evidence snapshot captured when this turn was harvested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification: Option<Verification>,
    /// When the turn that reports it started. Set without `reported`: the report was cut off by a restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followup_at: Option<String>,
    pub reported: bool,
    /// The record that repeats this one; each can be retried once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retried_by: Option<String>,
}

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
    Failed(String),
}

/// What [`insert`] checks in the transaction that stores the record.
#[derive(Clone, Copy, Default)]
pub(crate) struct Checks<'a> {
    pub one_waiting: bool,
    /// The record this one repeats: it is marked as retried, and as dealt with when its topic was not told yet.
    pub retry_of: Option<&'a str>,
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

/// Moves the children of a deleted topic, and every report still owed to it, to `to`.
pub(crate) fn reparent(root: &Path, from: &str, to: &str) {
    or_none(root, db::write(root, |c| {
        for mut child in rows::children_on(c)?.into_iter().filter(|x| x.parent_chat == from) {
            child.parent_chat = to.into();
            rows::put_child_on(c, &child)?;
        }
        for mut d in rows::records_on(c, Records::Unreported)?.into_iter().filter(|d| d.chat_session == from) {
            d.chat_session = to.into();
            rows::put_record_on(c, &d)?;
        }
        Ok(())
    }));
}

/// Ids (to-do or session) of `domain` that some topic lists: their sessions are exempt from the per-workspace cap.
pub fn listed_targets(root: &Path, domain: &str) -> Result<HashSet<String>> {
    Ok(db::read(root, rows::children_on)?.into_iter().filter(|c| c.hidden_at.is_none() && c.target.domain == domain)
        .filter_map(|c| c.target.todo_id.or(c.target.proposal_id)).collect())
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
