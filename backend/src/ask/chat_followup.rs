//! What follows a chat turn: the results of dispatched work are reported in the chat they came from
//! (`docs/design/zeno-dispatcher.md` §9), then the owner's queued messages go out ([`queue`]). A chat turn (`crate::ask::chat`)
//! knows nothing of this, so everything that starts one goes through this module ([`turn_ended`]).
//!
//! A batch is the dispatch records (`crate::work::dispatch`) of one chat turn: same chat session, same run id. The stored
//! records are the only state that counts, so pending reports survive a restart; this module only remembers clocks and the
//! latest text of running sessions.
//!
//! Watcher (zeno-server only, [`start_watcher`]): every 10 s it asks the runners about running dispatches (every
//! tick for their first 5 minutes, then about once a minute), harvests what has ended, with every post-harvest hook,
//! repairs the records (`dispatch::queue`) and reports. What waits is started last and on a thread of its own: a start
//! may take a minute, and no report waits for it. External runners are only harvested here.
//!
//! When a batch reports: at once when everything in it has ended, else 2 minutes after the first unreported end, so
//! that things finishing close together arrive in one message. Every record is reported once. A plan waiting for the
//! owner counts as ended; the turn after the owner's answer is a record of its own. Work the owner stopped or took over
//! needs no report by itself.
//!
//! Follow-up channel, not the owner's message queue: a ready batch runs as a follow-up turn when its session has no
//! running turn (checked at every turn end and on every tick), ahead of the owner's queued messages ([`queue`] holds
//! its dispatch while one is ready) and regardless of that queue's pause. It takes a chat permit (waiting while none is
//! free). The owner's queue waits behind a ready report for 10 minutes at most (counted while the session is idle).
//! `followup_at` is set on every reported record as soon as the turn has started; `reported` once the report landed. A
//! follow-up turn that fails, or that a restart cut off (`followup_at` without `reported`, found at startup), falls
//! back to a main-session notice (+ desktop notification). When the source topic is gone, its work is reported in the
//! main session. A follow-up turn cannot dispatch, except that of a crew's lead, to its members ([`crew`]).
//!
//! `GET /api/chat/spawns?session_id=&run_id=` ([`spawns_api`]) lists a batch for the console.
mod crew;
pub mod queue;

use crate::{
    base::{background, http::Http, events, i18n, prompts, untrusted, util::{self, Result, clip}},
    data::{
        card_store, chat_log, chat_runlog::{RunLog, Subscriber}, chat_runs,
        records::{card::ActionProposal, chat::{CARD_RUN_PREFIX, ChatRecord, FollowupTurn, MAIN_SESSION_ID, ROLE_SUBAGENT_REPORT, SpawnItem, valid_session_id}, dispatch::{Dispatch, State}, runner, task::Verification},
        session_store::{chat as store_chat, dispatch::Records},
    },
    engines::{runners, verify::evidence},
    work::{crews, dispatch::{self, views}, dispatch_records as store, proposals, sessions::settle},
    ask::{chat::{self, ChatTicket, Dispatched}, crew_handover, crew_notes},
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// Watcher period.
pub const TICK: Duration = Duration::from_secs(10);
/// A running session is probed every tick for its first 5 minutes, then about once a minute.
const FAST_PROBE_MINUTES: i64 = 5;
const SLOW_PROBE_SECONDS: i64 = 60;
/// How long a report waits for the rest of its batch after the first unreported end.
pub const GATHER_MINUTES: i64 = 2;
/// The owner's queue waits behind a ready follow-up of its session for at most this long (counted while the session
/// is idle); a follow-up still not dispatched by then no longer holds it.
pub const HOLD_MAX_MINUTES: i64 = 10;
/// `system_event` kind of the main-session fallback notice (`ref_id` = run id + the first reported dispatch, plus
/// `:restart` for a report lost to a restart).
pub const FALLBACK_KIND: &str = "subagents_done";
const DIGEST_MAX_CHARS: usize = 1_500;
const REQUEST_MAX_CHARS: usize = 2_000;
const LATEST_TEXT_CHARS: usize = 400;
/// How long a follow-up waits for a free chat permit before leaving it to the next tick / turn end.
const PERMIT_WAIT: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 5 * 60 });

/// `(chat session, run id)`.
type BatchKey = (String, String);

/// Since when a batch has been ready while its session was idle, and whether its hold on the owner's queue ran out.
#[derive(Clone, Default)]
struct Hold { since: Option<DateTime<Utc>>, expired: bool }

#[derive(Default)]
struct Memory {
    holds: HashMap<BatchKey, Hold>,
    /// Latest runner text of running sessions (by proposal id), refreshed by the watcher.
    latest: HashMap<String, String>,
    /// Last runner probe of running sessions (by proposal id).
    probed: HashMap<String, DateTime<Utc>>,
    /// Sessions whose follow-ups are being run right now.
    inflight: HashSet<String>,
    /// Tests: the next follow-up run panics.
    #[cfg(test)]
    panic_next: bool,
}

static MEMORY: LazyLock<Mutex<HashMap<PathBuf, Memory>>> = LazyLock::new(Default::default);

fn with_index<T>(root: &Path, f: impl FnOnce(&mut Memory) -> T) -> T {
    let mut g = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    f(g.entry(root.to_path_buf()).or_default())
}
/// Only zeno-server follows up (and tests that opt in): other processes leave the batches alone.
fn enabled(root: &Path) -> bool { background::enabled(root) }

/// `POST /api/chat/ask` (stream): the owner's turn, attached to `attach`, and what follows it.
pub fn ask_attached(root: &Path, body: &Value, ticket: &ChatTicket, attach: Subscriber) {
    if let Some(log) = chat::ask_attached(root, body, ticket, attach) { turn_ended(root, &log); }
}

/// A turn answered as a whole, and what follows it.
pub fn ask_sync(root: &Path, body: &Value, ticket: &ChatTicket) -> Http {
    let (answer, log) = chat::ask_sync_ticketed(root, body, ticket);
    if let Some(log) = log { turn_ended(root, &log); }
    answer
}

/// The run `log` has ended and released its session: ready reports go first, ahead of the owner's queue.
pub(crate) fn turn_ended(root: &Path, log: &RunLog) {
    queue::after_run(root, log);
    after_run(root, &log.session_id);
    crew_handover::after_turn(root, &log.session_id);
}

/// Turns the follow-up channel on for `root` (server start): repairs the records, then settles the reports a restart
/// cut off.
pub fn enable(root: &Path) {
    if !background::enable(root) { return; }
    dispatch::queue::recover(root);
    let mut lost: BTreeMap<BatchKey, Vec<Dispatch>> = BTreeMap::new();
    for d in store::records(root, Records::Unreported).into_iter().filter(|d| d.followup_at.is_some()) {
        lost.entry((d.chat_session.clone(), d.run_id.clone())).or_default().push(d);
    }
    for ((sid, run_id), records) in lost { recover_lost_report(root, &sid, &run_id, records); }
}

/// Forgets the in-memory state (tests: a server restart).
#[cfg(test)]
pub(crate) fn forget(root: &Path) {
    background::disable(root);
    MEMORY.lock().unwrap_or_else(|e| e.into_inner()).remove(root);
}

/// Records whose follow-up turn started before the restart. A report record in the chat that covers them means it
/// landed (only the `reported` stamp was lost); otherwise the main session gets the fallback notice once. Either way
/// they are stamped `reported`, so this never repeats.
fn recover_lost_report(root: &Path, sid: &str, run_id: &str, records: Vec<Dispatch>) {
    let sess = match store_chat::load(root, sid) {
        Ok(sess) => sess,
        // Not settled: the next startup looks again.
        Err(e) => return events::log_error(root, &format!("Ask Zeno dispatch: interrupted follow-up not checked (session={sid}, run={run_id}): {e}")),
    };
    let landed: BTreeSet<String> = sess.map(|s| s.messages).unwrap_or_default().into_iter()
        .filter(|m| m.role == ROLE_SUBAGENT_REPORT && m.run_id.as_deref() == Some(run_id))
        .flat_map(|m| m.spawns.into_iter().filter_map(|x| x.dispatch_id)).collect();
    let (covered, missing): (Vec<Dispatch>, Vec<Dispatch>) = records.into_iter().partition(|d| landed.contains(&d.id));
    settle(root, &covered);
    if missing.is_empty() { return; }
    let missing = Ready { session: sid.into(), run_id: run_id.into(), items: missing, still_open: 0 };
    events::log_warn(root, &format!("Dispatch report interrupted by a restart (session={sid}, run={run_id}, items={}); main-session notice", missing.items.len()));
    fallback(root, &missing, ":restart", &i18n::t(root, "subagents.done.why.interrupted", &[]));
    settle(root, &missing.items);
}

// ---------------------------------------------------------------------------
// Readiness
// ---------------------------------------------------------------------------

/// What one report covers, in batch order.
#[derive(Clone, Debug)]
struct Ready {
    session: String,
    run_id: String,
    items: Vec<Dispatch>,
    /// Items of the batch that are not done yet.
    still_open: usize,
}
impl Ready { fn key(&self) -> BatchKey { (self.session.clone(), self.run_id.clone()) } }

/// The owner ended these: nothing to tell unless something else is reported anyway.
fn owners_doing(d: &Dispatch) -> bool { matches!(d.state, State::Stopped | State::Superseded) }

/// What to report of a batch now. `Err`: records that only need to be ticked off.
fn readiness(batch: &[Dispatch], now: DateTime<Utc>) -> Option<std::result::Result<Vec<Dispatch>, Vec<Dispatch>>> {
    let open = batch.iter().filter(|d| !d.state.ended()).count();
    let mut ended: Vec<Dispatch> = batch.iter().filter(|d| d.state.ended() && d.followup_at.is_none()).cloned().collect();
    if ended.is_empty() { return None; }
    if ended.iter().all(owners_doing) { return (open == 0).then_some(Err(ended)); }
    let first = ended.iter().filter(|d| !owners_doing(d)).filter_map(|d| store::time(d.finished_at.as_deref()?)).min();
    if crew::is_crew(batch) { if !crew::ready(batch, &ended) { return None; } }
    else if open > 0 && first.is_some_and(|t| now - t < chrono::Duration::minutes(GATHER_MINUTES)) { return None; }
    // A message the owner took over is the owner's business now.
    ended.sort_by(|a, b| a.index.cmp(&b.index).then_with(|| a.id.cmp(&b.id)));
    Some(Ok(ended))
}

/// Ready batches (of `session` only, when given), oldest first. Keeps each batch's hold clock: running only while it
/// is ready and its session idle.
fn ready_batches(root: &Path, session: Option<&str>, now: DateTime<Utc>) -> Vec<Ready> {
    if !enabled(root) { return vec![]; }
    let mut batches: BTreeMap<BatchKey, Vec<Dispatch>> = BTreeMap::new();
    for d in store::records(root, Records::Unreported).into_iter().filter(|d| session.is_none_or(|s| d.chat_session == s)) {
        batches.entry((d.chat_session.clone(), d.run_id.clone())).or_default().push(d);
    }
    // A batch the owner dealt with (a retry, an answered plan) is not among them any more.
    with_index(root, |i| i.holds.retain(|k, _| session.is_some_and(|s| k.0 != s) || batches.contains_key(k)));
    let mut out = vec![];
    for (key, batch) in batches {
        match readiness(&batch, now) {
            Some(Ok(items)) => {
                let idle = !chat_runs::session_running(&key.0);
                with_index(root, |i| {
                    let h = i.holds.entry(key.clone()).or_default();
                    h.since = idle.then(|| h.since.unwrap_or(now));
                    if !idle { h.expired = false; }
                });
                let still_open = batch.iter().filter(|d| !d.state.ended()).count();
                out.push(Ready { session: key.0, run_id: key.1, items, still_open });
            }
            other => {
                with_index(root, |i| i.holds.remove(&key));
                if let Some(Err(silent)) = other { mark_reported(root, &silent); settle(root, &silent); }
            }
        }
    }
    out.sort_by(|a, b| a.items.first().map(|d| &d.id).cmp(&b.items.first().map(|d| &d.id)));
    out
}

/// A follow-up is ready for `sid` and the owner's queue waits behind it.
fn pending_for(root: &Path, sid: &str) -> bool { holds_queue_at(root, sid, Utc::now()) }

/// [`pending_for`] at `now`: a ready follow-up holds the owner's queue for [`HOLD_MAX_MINUTES`] at most (so a
/// follow-up that cannot be dispatched never blocks the owner's messages for good).
fn holds_queue_at(root: &Path, sid: &str, now: DateTime<Utc>) -> bool {
    let mut hold = false;
    for r in ready_batches(root, Some(sid), now) {
        let held = with_index(root, |i| i.holds.get(&r.key()).cloned()).unwrap_or_default();
        if held.since.is_none_or(|t| now - t < chrono::Duration::minutes(HOLD_MAX_MINUTES)) { hold = true; continue; }
        let first = with_index(root, |i| i.holds.get_mut(&r.key()).is_some_and(|h| !std::mem::replace(&mut h.expired, true)));
        if first {
            events::log_warn(root, &format!("Dispatch report ready for {HOLD_MAX_MINUTES}+ minutes but not sent (session={sid}, run={}); the owner's queue no longer waits for it", r.run_id));
        }
    }
    hold
}

// ---------------------------------------------------------------------------
// Watcher
// ---------------------------------------------------------------------------

/// Starts the watcher thread (zeno-server startup).
pub fn start_watcher(root: PathBuf) {
    std::thread::spawn(move || {
        enable(&root);
        let r = root.clone();
        std::thread::spawn(move || while !crate::base::runtime::cancelled() {
            if background::wait(&r, TICK) { background::run(&r, on_wake); }
        });
        loop {
            std::thread::sleep(TICK);
            if crate::base::runtime::cancelled() { break; }
            let r = root.clone();
            if std::panic::catch_unwind(move || tick_at(&r, Utc::now())).is_err() {
                events::log_error(&root, "Dispatch watcher tick panicked; retrying next tick");
            }
        }
    });
}

/// A running session is probed every tick for [`FAST_PROBE_MINUTES`] after its turn started, then every
/// [`SLOW_PROBE_SECONDS`] (half a tick of slack for timer jitter).
fn probe_due(sent_at: Option<&str>, last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    let Some(last) = last else { return true };
    let tick = chrono::Duration::from_std(TICK).unwrap_or_default();
    let fresh = sent_at.and_then(store::time).is_none_or(|t| now - t < chrono::Duration::minutes(FAST_PROBE_MINUTES));
    now - last >= (if fresh { tick } else { chrono::Duration::seconds(SLOW_PROBE_SECONDS) }) - tick / 2
}

/// One watcher pass at `now`: harvests ended turns, repairs the records, runs the ready follow-ups, then starts
/// what waits.
pub(crate) fn tick_at(root: &Path, now: DateTime<Utc>) {
    if !enabled(root) { return; }
    let last = with_index(root, |i| i.probed.clone());
    let running: Vec<ActionProposal> = store::records(root, Records::Open).into_iter()
        .filter(|d| d.state == State::Running && d.proposal_id.as_ref().is_some_and(|p| probe_due(d.sent_at.as_deref(), last.get(p).copied(), now)))
        .filter_map(|d| views::session(root, &d)).filter(|p| proposals::harvest_target(p).is_some()).collect();
    with_index(root, |i| for p in &running { i.probed.insert(p.id.clone(), now); });
    let probed: Vec<(ActionProposal, runner::SessionSnapshot)> = std::thread::scope(|scope| {
        let handles: Vec<_> = running.into_iter().map(|p| scope.spawn(move || proposals::probe_session(root, &p).map(|s| (p, s)))).collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    for (p, snap) in probed {
        // Before the first words of a turn, the newest text is the answer to the turn before.
        let spoke = snap.messages.iter().rfind(|m| !m.text.trim().is_empty()).is_some_and(|m| m.role != "user");
        if let Some(t) = runners::latest_assistant_text(&snap).filter(|_| spoke) {
            with_index(root, |i| i.latest.insert(p.id.clone(), clip(&crate::base::util::redact_secrets(&t), LATEST_TEXT_CHARS)));
        }
        // Terminal at the runner ⇒ harvested now, with the same hooks as the periodic harvest.
        settle::harvest_one_with_hooks(root, &p.domain, &p.id, Some(snap));
    }
    dispatch::queue::recover(root);
    dispatch::queue::close_blocked(root);
    kick_ready(root, Some(now));
    background::run(root, |r| {
        dispatch::queue::drain_idle(r);
        dispatch::pump(r);
    });
}

fn kick_ready(root: &Path, now: Option<DateTime<Utc>>) {
    let sessions: BTreeSet<String> = ready_batches(root, None, now.unwrap_or_else(Utc::now)).into_iter().map(|r| r.session).collect();
    for sid in sessions { kick(root, &sid, now); }
}

/// A turn of `sid` ended: its ready follow-ups run now.
fn after_run(root: &Path, sid: &str) {
    if crate::base::runtime::cancelled() || !enabled(root) { return; }
    if !ready_batches(root, Some(sid), Utc::now()).is_empty() { kick(root, sid, None); }
}

/// A session has ended (`background::wake`), so a finished batch does not wait for the next tick. The report comes first:
/// a start may take a minute (a new worktree).
pub(crate) fn on_wake(root: &Path) {
    if !crate::base::runtime::cancelled() && enabled(root) { dispatch::queue::close_blocked(root); }
    poke(root);
    dispatch::pump(root);
}

/// Runs the reports that are ready.
fn poke(root: &Path) {
    if crate::base::runtime::cancelled() || !enabled(root) { return; }
    kick_ready(root, None);
}

/// The in-flight mark of a session's follow-up run: cleared however the run ends (panics included), then the owner's
/// queue gets its turn (it may have held its dispatch behind these follow-ups).
struct Inflight { root: PathBuf, sid: String }
impl Drop for Inflight {
    fn drop(&mut self) {
        with_index(&self.root, |i| i.inflight.remove(&self.sid));
        queue::kick(&self.root, &self.sid);
    }
}

/// Runs the ready follow-ups of `sid` unless a turn holds the session or they are already being run (`now`: the
/// clock for partial follow-ups, tests). Synchronous under test.
fn kick(root: &Path, sid: &str, now: Option<DateTime<Utc>>) {
    if chat_runs::session_running(sid) { return; }
    if !with_index(root, |i| i.inflight.insert(sid.to_string())) { return; }
    let (r, s) = (root.to_path_buf(), sid.to_string());
    let run = move || {
        let _inflight = Inflight { root: r.clone(), sid: s.clone() };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_followups(&r, &s, now))).is_err() {
            events::log_error(&r, &format!("Ask Zeno sub-agents: follow-up run panicked (session={s}); retried on the next tick"));
        }
    };
    if cfg!(test) { run(); } else { std::thread::spawn(run); }
}

fn run_followups(root: &Path, sid: &str, now: Option<DateTime<Utc>>) {
    #[cfg(test)]
    if with_index(root, |i| std::mem::take(&mut i.panic_next)) { panic!("test: follow-up run panics"); }
    let (start, mut delay) = (Instant::now(), Duration::from_millis(250));
    let landed = |items: &[Dispatch]| { settle(root, items); crew_notes::learn_async(root, items); crew_handover::after_turn(root, sid); };
    loop {
        let Some(ready) = ready_batches(root, Some(sid), now.unwrap_or_else(Utc::now)).into_iter().next() else { return };
        if sid != MAIN_SESSION_ID && !chat_log::session_exists(root, sid) {
            // Deleted while the work ran: everything it was owed goes to the main session.
            dispatch::on_topic_deleted(root, sid);
            return kick(root, MAIN_SESSION_ID, now);
        }
        let turn = build_turn(root, sid, &ready);
        let (r, marked) = (root.to_path_buf(), ready.items.clone());
        let done = chat::dispatch_followup(root, sid, turn, Box::new(move || mark_reported(&r, &marked)));
        if let Dispatched::Ran { log, .. } = &done { turn_ended(root, log); }
        match done {
            Dispatched::NoPermit if start.elapsed() < PERMIT_WAIT => {
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_secs(10));
            }
            Dispatched::NoPermit | Dispatched::Busy => return,
            Dispatched::NotStarted { error: e, .. } => {
                mark_reported(root, &ready.items);
                events::log_error(root, &format!("Dispatch report could not start (session={sid}, run={}): {e}", ready.run_id));
                fallback(root, &ready, "", &i18n::t(root, "subagents.done.why.followup_failed", &[("error", &e)]));
                landed(&ready.items);
            }
            Dispatched::Ran { error: Some(e), .. } => {
                events::log_error(root, &format!("Dispatch report turn failed (session={sid}, run={}): {e}", ready.run_id));
                fallback(root, &ready, "", &i18n::t(root, "subagents.done.why.followup_failed", &[("error", &e)]));
                landed(&ready.items);
            }
            Dispatched::Ran { error: None, .. } => {
                landed(&ready.items);
                events::log(root, &format!("Dispatch report sent (session={sid}, run={}, items={}, open={})", ready.run_id, ready.items.len(), ready.still_open));
            }
        }
    }
}

/// Sets `followup_at` on every reported record (never cleared: each is reported once).
fn mark_reported(root: &Path, items: &[Dispatch]) {
    for d in items {
        store::update(root, &d.id, |d| {
            if d.followup_at.is_some() { return false; }
            d.followup_at = Some(store::now());
            true
        });
        // An older card remembers it too: the record is cleaned up one day, and the card must not be followed again.
        if let Some(p) = views::session(root, d) && (p.spawn.is_some() || p.chat_followup.is_some()) {
            card_store::update_proposal(root, &p.domain, &p.id, |p| {
                let marks = [p.spawn.as_mut().map(|x| &mut x.followup_at), p.chat_followup.as_mut().map(|x| &mut x.followup_at)];
                marks.into_iter().flatten().fold(false, |new, at| { let first = at.is_none(); at.get_or_insert_with(util::iso_now); new | first })
            });
        }
    }
    with_index(root, |i| for d in items {
        i.holds.remove(&(d.chat_session.clone(), d.run_id.clone()));
        if let Some(p) = &d.proposal_id { i.latest.remove(p); i.probed.remove(p); }
    });
}

/// The report reached the chat or the main session.
fn settle(root: &Path, items: &[Dispatch]) {
    for d in items { store::update(root, &d.id, |d| !std::mem::replace(&mut d.reported, true)); }
}

// ---------------------------------------------------------------------------
// Follow-up turn
// ---------------------------------------------------------------------------

fn state_label(loc: i18n::Locale, d: &Dispatch) -> String {
    let base = crew::verdict(loc, d).unwrap_or_else(|| prompts::text(loc, &format!("subagent.st.{}", d.state.as_str())).to_string());
    match &d.reason {
        Some(why) => format!("{base}{}", prompts::tr(loc, "subagent.reason", &[("why", &untrusted::line(why, 200))])),
        None => base,
    }
}

/// The owner's message of the originating turn (`run_id` on its record; for a manual card batch `card:<id>`, the
/// user message right before the assistant message that proposed `<id>`).
fn originating_user_record<'a>(msgs: &'a [ChatRecord], run_id: &str) -> Option<&'a ChatRecord> {
    if let Some(card_id) = run_id.strip_prefix(CARD_RUN_PREFIX) {
        let at = msgs.iter().position(|m| m.role == "assistant" && m.proposal_ids.iter().any(|p| p == card_id))?;
        return msgs[..at].iter().rev().find(|m| m.role == "user" && !m.steer);
    }
    let mine = |m: &ChatRecord| m.run_id.as_deref() == Some(run_id);
    msgs.iter().find(|m| m.role == "user" && !m.steer && mine(m)).or_else(|| {
        let at = msgs.iter().position(|m| m.role == "assistant" && mine(m))?;
        msgs[..at].iter().rev().find(|m| m.role == "user" && !m.steer)
    })
}

fn original_request(root: &Path, sid: &str, run_id: &str) -> Option<String> {
    let msgs = store_chat::load(root, sid).ok().flatten()?.messages;
    let found = originating_user_record(&msgs, run_id)?;
    Some(found.content.clone()).filter(|t| !t.trim().is_empty())
}

/// The follow-up turn's domain: the chat session's own (fixed per session); in the main session the originating
/// turn's focused domain, else `all`.
fn turn_domain(root: &Path, sid: &str, run_id: &str) -> String {
    let sess = store_chat::load(root, sid).ok().flatten();
    if sid != MAIN_SESSION_ID { return sess.map(|s| s.domain).filter(|d| !d.is_empty()).unwrap_or_else(|| "all".into()); }
    sess.and_then(|s| originating_user_record(&s.messages, run_id).and_then(|m| m.event_domain.clone())).unwrap_or_else(|| "all".into())
}

fn verification_of(root: &Path, d: &Dispatch) -> Option<Verification> {
    if let Some(v) = &d.verification { return Some(v.clone()); }
    if d.state != State::Completed || d.plan_only { return None; }
    let p = views::session(root, d)?;
    evidence::assess(root, &p, d.plan_only, d.before_change_mark.as_deref(), &[d.result.as_deref()])
}

fn verification_files_note(loc: i18n::Locale, files: &[String]) -> String {
    if files.is_empty() { return String::new(); }
    let shown: Vec<String> = files.iter().take(3).map(|f| untrusted::line(f, 80)).collect();
    let list = shown.join(", ");
    if files.len() > shown.len() {
        prompts::tr(loc, "subagent.verify.files_more", &[("list", &list), ("n", &files.len().to_string())])
    } else {
        prompts::tr(loc, "subagent.verify.files", &[("list", &list)])
    }
}

fn verification_line(loc: i18n::Locale, v: Option<&Verification>) -> String {
    let Some(v) = v.filter(|v| v.code_changed) else { return String::new() };
    let files = verification_files_note(loc, &v.changed_files);
    if v.verified {
        let evidence = v.evidence.iter().map(|e| untrusted::line(e, 160)).collect::<Vec<_>>().join("; ");
        prompts::tr(loc, "subagent.verify.ok", &[("files", &files), ("evidence", &evidence)])
    } else {
        prompts::tr(loc, "subagent.verify.missing", &[("files", &files)])
    }
}

/// The engine-side template (`chat_subagent_followup`, for a crew's steps `chat_crew_followup`).
fn followup_message_with(root: &Path, sid: &str, ready: &Ready, verifications: &[Option<Verification>]) -> String {
    let loc = crate::base::runtime::locale(root);
    let none = prompts::text(loc, "subagent.no_files").to_string();
    let first_run = crew::first_run(root, &ready.items);
    let request = original_request(root, sid, first_run.as_deref().unwrap_or(&ready.run_id)).or_else(|| crew::asked(root, &ready.items)).map(|t| untrusted::text(&clip(&t, REQUEST_MAX_CHARS)))
        .unwrap_or_else(|| prompts::text(loc, "subagent.no_request").into());
    let children: Vec<String> = ready.items.iter().enumerate().map(|(idx, d)| {
        let item = views::spawn_item(root, d);
        let verified = verifications.get(idx).and_then(Option::as_ref);
        let mut verification = verification_line(loc, verified);
        if verification.is_empty() && crew::unproven(d, verified) { verification = prompts::text(loc, "subagent.verify.check_missing").into(); }
        let checklist = views::session(root, d).map(|p| p.payload.acceptance).filter(|a| !a.is_empty())
            .or_else(|| d.new.as_ref().map(|n| n.acceptance.clone())).unwrap_or_default();
        let acceptance = if checklist.is_empty() { format!("  - {none}") }
            else { checklist.iter().map(|a| format!("  - {}", untrusted::line(a, 300))).collect::<Vec<_>>().join("\n") };
        let files = if d.files.is_empty() { none.clone() } else { d.files.iter().map(|f| format!("`{}`", untrusted::line(f, 120))).collect::<Vec<_>>().join(", ") };
        let result = match d.result.as_deref() {
            Some(t) => format!("{}\n{}\n{}", untrusted::BEGIN, untrusted::text(t).trim_end(), untrusted::END),
            None => prompts::text(loc, "subagent.no_delivery").to_string(),
        };
        let target = match item.todo_id.as_deref() {
            _ if d.crew.is_some() => prompts::tr(loc, "subagent.target.member", &[("id", d.crew.as_ref().map_or("", |c| &c.member_id))]),
            Some(t) => prompts::tr(loc, "subagent.target.todo", &[("id", t), ("domain", &item.domain)]),
            None => prompts::tr(loc, "subagent.target.topic", &[("id", &d.child_id), ("domain", &item.domain)]),
        };
        prompts::tr(loc, "subagent.child", &[
            ("n", &d.index.to_string()), ("title", &untrusted::line(&item.title, 160)), ("target", &target), ("message", &untrusted::line(&d.message, 600)),
            ("state", &state_label(loc, d)), ("verification", &verification), ("acceptance", &acceptance), ("files", &files),
            ("next", &d.next.as_deref().map_or_else(|| none.clone(), |n| untrusted::line(n, 120))), ("delivery", &result),
        ])
    }).collect();
    let partial = if ready.still_open > 0 { prompts::tr(loc, "subagent.partial", &[("n", &ready.still_open.to_string())]) } else { String::new() };
    // A crew deleted meanwhile has no one to send work to.
    if crews::lead::report_turn(root, sid, &ready.items).is_some() { return prompts::render("chat_crew_followup", loc, &[("request", &request), ("children", &children.join("\n"))]); }
    prompts::render("chat_subagent_followup", loc, &[("request", &request), ("partial", &partial), ("children", &children.join("\n"))])
}

#[cfg(test)]
fn followup_message(root: &Path, sid: &str, ready: &Ready) -> String {
    let verifications: Vec<Option<Verification>> = ready.items.iter().map(|d| verification_of(root, d)).collect();
    followup_message_with(root, sid, ready, &verifications)
}

/// The stored report: per item its title, state and a short summary, at most 1,500 chars in all.
fn digest_with(root: &Path, items: &[Dispatch], verifications: &[Option<Verification>]) -> String {
    let loc = crate::base::runtime::locale(root);
    let per = (DIGEST_MAX_CHARS / items.len().max(1)).clamp(80, 600);
    let lines: Vec<String> = items.iter().enumerate().map(|(idx, d)| {
        let title = untrusted::line(&views::spawn_item(root, d).title, 80);
        let verified = verifications.get(idx).and_then(Option::as_ref);
        let unverified = verified.is_some_and(|v| v.code_changed && !v.verified) || crew::unproven(d, verified);
        let state = if unverified {
            format!("{}{}", state_label(loc, d), prompts::text(loc, "subagent.verify.unverified_tag"))
        } else {
            state_label(loc, d)
        };
        let room = per.saturating_sub(title.chars().count() + state.chars().count() + 9);
        let summary = d.result.as_deref().filter(|_| room >= 20).map(|t| format!(" — {}", untrusted::line(t, room))).unwrap_or_default();
        prompts::tr(loc, "subagent.digest.line", &[("title", &title), ("state", &state), ("summary", &summary)])
    }).collect();
    clip(&lines.join("\n"), DIGEST_MAX_CHARS - 1)
}

fn digest(root: &Path, items: &[Dispatch]) -> String {
    let verifications: Vec<Option<Verification>> = items.iter().map(|d| verification_of(root, d)).collect();
    digest_with(root, items, &verifications)
}

/// Directories the report may read to check the results. A focused topic never reads another workspace's.
fn followup_read_dirs(root: &Path, domain: &str, items: &[Dispatch]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for p in items.iter().filter_map(|d| views::session(root, d)).filter(|p| domain == "all" || p.domain == domain) {
        let r = p.receipt.as_ref();
        let dirs = [Some(p.payload.repo_path.as_str()), r.and_then(|r| r.worktree_path.as_deref()), r.and_then(|r| r.session_dir.as_deref())];
        for dir in dirs.into_iter().flatten().map(str::trim).filter(|d| !d.is_empty()).map(PathBuf::from) {
            if dir.is_dir() && !out.contains(&dir) { out.push(dir); }
        }
    }
    out
}

fn build_turn(root: &Path, sid: &str, ready: &Ready) -> FollowupTurn {
    let domain = turn_domain(root, sid, &ready.run_id);
    let extra_read_dirs = followup_read_dirs(root, &domain, &ready.items);
    let verifications: Vec<Option<Verification>> = ready.items.iter().map(|d| verification_of(root, d)).collect();
    FollowupTurn {
        run_id: ready.run_id.clone(),
        domain,
        message: followup_message_with(root, sid, ready, &verifications),
        digest: digest_with(root, &ready.items, &verifications),
        spawns: ready.items.iter().map(|d| views::spawn_item(root, d)).collect(),
        extra_read_dirs,
        crew: crews::lead::report_turn(root, sid, &ready.items),
    }
}

/// Main-session notice (+ desktop notification) when the follow-up turn cannot report the batch. Its `ref_id` is the
/// dedup key, see [`FALLBACK_KIND`].
fn fallback(root: &Path, ready: &Ready, suffix: &str, why: &str) {
    let title = i18n::t(root, "subagents.done.title", &[("n", &ready.items.len().to_string())]);
    let topics: Vec<SpawnItem> = ready.items.iter().map(|d| views::spawn_item(root, d)).collect();
    let domains: BTreeSet<&str> = topics.iter().map(|t| t.domain.as_str()).collect();
    let domain = domains.iter().next().map(|d| d.to_string()).filter(|_| domains.len() == 1);
    let body = format!("{}\n{why}", digest(root, &ready.items));
    let ref_id = format!("{}:{}{suffix}", ready.run_id, ready.items.first().map(|d| d.id.as_str()).unwrap_or_default());
    let ok = chat_log::append_main_event(root, chat_log::MainEventInput {
        kind: FALLBACK_KIND.into(), domain, ref_id: Some(ref_id), title: title.clone(), body: body.clone(),
        proposal_ids: topics.iter().filter_map(|t| t.proposal_id.clone()).collect(),
    });
    if let Err(e) = ok { events::log_error(root, &format!("Dispatch report: fallback notice failed (run={}): {}", ready.run_id, events::redact(&e, 160))); }
    if !cfg!(test) { events::notify(root, &clip(&util::clean(&body), 120), &title, domains.iter().next().copied().unwrap_or("")); }
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

pub fn valid_run_id(id: &str) -> bool { util::is_match(r"^r_[0-9a-f]{16}$", id) }

/// `GET /api/chat/spawns?session_id=&run_id=` → `{ok, session_id, run_id, children: [SpawnRow]}` in dispatch order.
pub fn spawns_api(root: &Path, session_id: &str, run_id: &str) -> Result<Http> {
    let (sid, rid) = (session_id.trim(), run_id.trim());
    if !valid_session_id(sid) { return Ok(crate::base::http::error_tr(root, 400, "invalid_session_id", &[])); }
    if !valid_run_id(rid) { return Ok(crate::base::http::error_code(400, "invalid_run_id", "run_id 格式无效")); }
    let latest = with_index(root, |i| i.latest.clone());
    Ok((200, json!({"ok": true, "session_id": sid, "run_id": rid, "children": views::spawn_rows(root, sid, rid, |pid| latest.get(pid).cloned())})))
}

#[cfg(test)]
mod tests;
