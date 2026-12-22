//! Ask Zeno chat sub-agents, part 2 (`docs/design/chat-subagents.md` §3): watching the sub-agents a chat turn started
//! and following them up in the same chat once they are done.
//!
//! Watcher (§3.2, zeno-server only, [`start_watcher`]): every 10 s it looks at the spawn cards whose
//! `spawn.followup_at` is unset (an in-memory index, rebuilt from the cards on disk at startup — so pending follow-ups
//! survive a restart — and fed by `chat_spawns` for new cards). Running children are probed through their runner
//! (every tick for their first 5 minutes, then about once a minute) and harvested at once with every post-harvest hook
//! (`events::harvest_one_with_hooks`). A batch (the children of one turn, `spawn.run_id`) is ready when every child is
//! terminal: harvested (completed / failed / cancelled), never started (its start was refused or failed: the card
//! stayed pending, `not_started`), stopped / rejected by the owner (`stopped`), or still not harvested past the
//! periodic harvest's live window (`expired`, no longer watched). When the last child of a batch started running 60
//! minutes ago and some still run, the finished ones get ONE partial follow-up; the rest follow when they end.
//!
//! Follow-up channel (§3.3), not the owner's message queue: a ready batch runs as a follow-up turn when its session
//! has no running turn (checked at every turn end and on every tick), ahead of the owner's queued messages
//! (`chat_queue` holds its dispatch while one is ready) and regardless of that queue's pause. It takes a chat permit
//! (waiting while none is free). The owner's queue waits behind a ready follow-up for 10 minutes at most (counted
//! while the session is idle). `spawn.followup_at` is set on every reported card as soon as the turn has started, so
//! a batch is never reported twice; `spawn.reported` once the report landed. A follow-up turn that fails, a chat
//! session that no longer exists, or a follow-up interrupted by a restart (`followup_at` without `reported`, found
//! at startup) falls back to a main-session notice (+ desktop notification), like a task group's delivery. A
//! follow-up turn never auto-starts a card or task group (not even in a full-auto domain), and its outcome never
//! pauses the owner's queue.
//!
//! `GET /api/chat/spawns?session_id=&run_id=` ([`spawns_api`]) lists a batch's children for the console.
use crate::{
    api::Http,
    chat::{self, FollowupDispatch, FollowupTurn, SpawnItem},
    events, i18n, prompts,
    proposals::{self, ActionProposal},
    runners, task_session,
    todos::Todos,
    untrusted,
    util::{self, Result, clip, iso_now},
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
/// A running child is probed every tick for its first 5 minutes, then about once a minute.
const FAST_PROBE_MINUTES: i64 = 5;
const SLOW_PROBE_SECONDS: i64 = 60;
/// A partial follow-up once the batch's last child has been running this long (at most one per batch).
pub const PARTIAL_AFTER_MINUTES: i64 = 60;
/// The owner's queue waits behind a ready follow-up of its session for at most this long (counted while the session
/// is idle); a follow-up still not dispatched by then no longer holds it.
pub const HOLD_MAX_MINUTES: i64 = 10;
/// `system_event` kind of the main-session fallback notice (`ref_id` = run id, `:partial` for a partial batch,
/// `:restart` for a report lost to a restart).
pub const FALLBACK_KIND: &str = "subagents_done";
/// Batch / `run_id` prefix for owner-approved Ask Zeno task-session cards (single-card follow-up batches).
pub const CARD_RUN_PREFIX: &str = "card:";
const DELIVERY_MAX_CHARS: usize = 4_000;
const DIGEST_MAX_CHARS: usize = 1_500;
const REQUEST_MAX_CHARS: usize = 2_000;
const LATEST_TEXT_CHARS: usize = 400;
const MAX_FILES_LISTED: usize = 20;
/// How long a follow-up waits for a free chat permit before leaving it to the next tick / turn end.
const PERMIT_WAIT: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 5 * 60 });

/// The children of one spawning turn still to be followed up.
#[derive(Clone, Debug, Default)]
struct Batch {
    session: String,
    run_id: String,
    /// Every child `(domain, proposal id)`, reported ones included.
    cards: BTreeSet<(String, String)>,
    /// Children already reported (`spawn.followup_at` set).
    reported: BTreeSet<String>,
    /// The batch's one partial follow-up went out.
    partial_sent: bool,
    /// Spawn order (proposal ids as listed on the spawning reply), read once when the batch is first ready.
    order: Option<Vec<String>>,
    /// Since when a follow-up of this batch has been ready while its session was idle (the owner-queue hold).
    ready_since: Option<DateTime<Utc>>,
    /// The hold expired (logged once).
    hold_expired: bool,
}

#[derive(Default)]
struct RootIndex {
    /// Only zeno-server follows up (and tests that opt in): other processes leave the batches alone.
    enabled: bool,
    built: bool,
    batches: BTreeMap<(String, String), Batch>,
    /// Latest runner text of running children (by proposal id), refreshed by the watcher.
    latest: HashMap<String, String>,
    /// Last runner probe of running children (by proposal id).
    probed: HashMap<String, DateTime<Utc>>,
    /// Sessions whose follow-ups are being run right now.
    inflight: HashSet<String>,
    /// Tests: the next follow-up run panics.
    #[cfg(test)]
    panic_next: bool,
}

static INDEX: LazyLock<Mutex<HashMap<PathBuf, RootIndex>>> = LazyLock::new(Default::default);

fn with_index<T>(root: &Path, f: impl FnOnce(&mut RootIndex) -> T) -> T {
    let mut g = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    f(g.entry(root.to_path_buf()).or_default())
}
fn enabled(root: &Path) -> bool { with_index(root, |i| i.enabled) }

/// Turns the follow-up channel on for `root` and (re)builds the index from the cards on disk.
pub fn enable(root: &Path) {
    with_index(root, |i| i.enabled = true);
    ensure_built(root);
}

/// Forgets the in-memory index (tests: a server restart).
#[cfg(test)]
pub(crate) fn forget(root: &Path) { INDEX.lock().unwrap_or_else(|e| e.into_inner()).remove(root); }

struct FollowupTarget {
    chat_session: String,
    batch_id: String,
    followup_at: Option<String>,
    reported: bool,
}

/// Follow-up target of a card: a chat sub-agent (`spawn`) batches by its spawning `run_id`; an owner-approved Ask Zeno
/// task-session card (`chat_followup`, non-group) forms a single-card batch keyed by `card:<proposal_id>`.
fn followup_target(p: &ActionProposal) -> Option<FollowupTarget> {
    if let Some(sp) = p.spawn.as_ref().filter(|sp| !sp.run_id.is_empty() && !sp.chat_session.is_empty()) {
        return Some(FollowupTarget {
            chat_session: sp.chat_session.clone(), batch_id: sp.run_id.clone(),
            followup_at: sp.followup_at.clone(), reported: sp.reported,
        });
    }
    if p.group_id.is_none()
        && let Some(cf) = p.chat_followup.as_ref().filter(|cf| !cf.chat_session.is_empty())
    {
        return Some(FollowupTarget {
            chat_session: cf.chat_session.clone(), batch_id: format!("{CARD_RUN_PREFIX}{}", p.id),
            followup_at: cf.followup_at.clone(), reported: cf.reported,
        });
    }
    None
}

fn ensure_built(root: &Path) {
    if with_index(root, |i| i.built) { return; }
    let now = Utc::now();
    let cutoff = now - chrono::Duration::days(proposals::SESSION_LIVE_WINDOW_DAYS);
    let mut batches: BTreeMap<(String, String), Batch> = BTreeMap::new();
    // Children whose follow-up turn started (`followup_at`) but whose report never landed: a restart mid follow-up.
    let mut lost: BTreeMap<(String, String), Vec<ActionProposal>> = BTreeMap::new();
    for d in Todos::new(root).registry().map(|r| r.domains).unwrap_or_default() {
        for p in proposals::read_domain_proposals(root, &d.id) {
            let Some(ft) = followup_target(&p) else { continue };
            if !DateTime::parse_from_rfc3339(&p.created_at).is_ok_and(|t| t >= cutoff) { continue; }
            let key = (ft.chat_session.clone(), ft.batch_id.clone());
            if ft.followup_at.is_some() && !ft.reported { lost.entry(key.clone()).or_default().push(p.clone()); }
            let b = batches.entry(key).or_insert_with(|| Batch { session: ft.chat_session.clone(), run_id: ft.batch_id.clone(), ..Default::default() });
            b.cards.insert((p.domain.clone(), p.id.clone()));
            if ft.followup_at.is_some() { b.reported.insert(p.id.clone()); }
        }
    }
    batches.retain(|_, b| b.reported.len() < b.cards.len());
    for b in batches.values_mut() { b.partial_sent = !b.reported.is_empty(); }
    let n = batches.len();
    let fresh = with_index(root, |i| {
        if i.built { return false; }
        (i.batches, i.built) = (batches, true);
        true
    });
    if !fresh { return; }
    if n > 0 { events::log(root, &format!("Ask Zeno sub-agents: {n} batch(es) awaiting a follow-up after startup")); }
    for ((sid, run_id), cards) in lost { recover_lost_report(root, &sid, &run_id, cards, now); }
}

/// Startup: children of `run_id` whose follow-up turn started before the restart. A report record of that run in the
/// chat that covers them means it landed (only the `reported` stamp was lost); otherwise the main session gets the
/// fallback notice once. Either way the cards are stamped `reported`, so this never repeats.
fn recover_lost_report(root: &Path, sid: &str, run_id: &str, cards: Vec<ActionProposal>, now: DateTime<Utc>) {
    let landed: BTreeSet<String> = chat::read_session(root, sid).ok().flatten().map(|s| s.messages).unwrap_or_default().into_iter()
        .filter(|m| m.role == chat::ROLE_SUBAGENT_REPORT && m.run_id.as_deref() == Some(run_id))
        .flat_map(|m| m.spawns.into_iter().map(|x| x.proposal_id)).collect();
    let (covered, missing): (Vec<ActionProposal>, Vec<ActionProposal>) = cards.into_iter().partition(|p| landed.contains(&p.id));
    let ready = |cards: Vec<ActionProposal>| Ready {
        session: sid.into(), run_id: run_id.into(), children: cards.into_iter().map(|p| child_at(p, now)).collect(),
        partial: false, still_running: 0, ready_since: None,
    };
    if !covered.is_empty() { settle(root, &ready(covered)); }
    if missing.is_empty() { return; }
    let mut missing = ready(missing);
    sort_children(&listed_order(root, sid, run_id), &mut missing.children);
    events::log_warn(root, &format!("Ask Zeno sub-agents: follow-up interrupted by a restart (session={sid}, run={run_id}, children={}); main-session notice", missing.children.len()));
    fallback(root, &missing, &format!("{run_id}:restart"), &i18n::t(root, "subagents.done.why.interrupted", &[]));
    settle(root, &missing);
}

/// A chat sub-agent (`chat_spawns`) or owner-approved Ask Zeno card (`proposals`) just started: watched from now on.
pub fn track(root: &Path, card: &ActionProposal) {
    if !enabled(root) { return; }
    let Some(ft) = followup_target(card) else { return };
    if ft.followup_at.is_some() { return; }
    with_index(root, |i| {
        let b = i.batches.entry((ft.chat_session.clone(), ft.batch_id.clone())).or_insert_with(|| Batch { session: ft.chat_session.clone(), run_id: ft.batch_id.clone(), ..Default::default() });
        b.cards.insert((card.domain.clone(), card.id.clone()));
    });
}

// ---------------------------------------------------------------------------
// Child states
// ---------------------------------------------------------------------------

/// A child as the follow-up sees it.
#[derive(Clone, Debug)]
pub struct Child { pub card: ActionProposal, pub state: &'static str, pub reason: Option<String> }

impl Child {
    pub fn terminal(&self) -> bool { !matches!(self.state, "queued" | "running") }
    fn started_at(&self) -> Option<&str> { self.card.receipt.as_ref().map(|r| r.executed_at.as_str()).filter(|s| !s.is_empty()).or(self.card.dequeued_at.as_deref()) }
    fn item(&self) -> SpawnItem {
        SpawnItem { proposal_id: self.card.id.clone(), domain: self.card.domain.clone(), title: self.card.payload.title.clone(), state: self.state.into() }
    }
}

fn non_empty(v: Option<&String>) -> Option<String> { v.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) }

/// [`child_at`] now.
pub fn child_of(p: ActionProposal) -> Child { child_at(p, Utc::now()) }

/// `queued` | `running` | `completed` | `failed` | `cancelled` | `not_started` | `stopped` | `expired` (still not
/// harvested past the periodic harvest's live window, `proposals::SESSION_LIVE_WINDOW_DAYS`: no longer watched).
pub fn child_at(p: ActionProposal, now: DateTime<Utc>) -> Child {
    let live = |p: &ActionProposal| {
        let started = p.receipt.as_ref().map(|r| r.executed_at.as_str()).unwrap_or("");
        proposals::is_recent(started, &p.updated_at, now - chrono::Duration::days(proposals::SESSION_LIVE_WINDOW_DAYS))
    };
    let (state, reason): (&'static str, Option<String>) = match p.status.as_str() {
        "pending_approval" if crate::auto_mode::is_queued(&p) => ("queued", None),
        "pending_approval" if p.auto_state.as_deref() == Some("stopped") => ("stopped", None),
        // Its start was refused or failed at pump time: left to the owner, never started.
        "pending_approval" => ("not_started", non_empty(p.auto_note.as_ref()).or_else(|| non_empty(p.last_error.as_ref()))),
        "executing" => ("running", None),
        "executed" => match p.receipt.as_ref().filter(|r| r.harvested_at.is_some()).map(|r| (r.design_phase.as_deref(), r.session_status.as_deref().unwrap_or(""))) {
            None if !live(&p) => ("expired", None),
            None => ("running", None),
            // Design-first cards waiting for owner plan approval are not finished yet.
            Some((Some("design" | "design_ready" | "dispatching"), _)) => ("running", None),
            Some((_, "failed")) => ("failed", None),
            Some((_, "cancelled")) => ("cancelled", None),
            Some((_, _)) => ("completed", None),
        },
        "rejected" => ("stopped", non_empty(p.reject_reason.as_ref())),
        "failed" => ("not_started", non_empty(p.last_error.as_ref())),
        _ => ("not_started", non_empty(p.last_error.as_ref())),
    };
    Child { card: p, state, reason }
}

/// A batch whose follow-up can run.
#[derive(Clone, Debug)]
struct Ready {
    session: String,
    run_id: String,
    children: Vec<Child>,
    partial: bool,
    still_running: usize,
    /// See [`Batch::ready_since`].
    ready_since: Option<DateTime<Utc>>,
}

/// The batch's children not reported yet (unordered: see [`sort_children`]).
fn read_children(root: &Path, b: &Batch, now: DateTime<Utc>) -> Vec<Child> {
    b.cards.iter().filter(|(_, id)| !b.reported.contains(id))
        .filter_map(|(d, id)| proposals::read_proposal(root, d, id).ok().flatten()).map(|p| child_at(p, now)).collect()
}

/// Proposal ids as listed on the spawning reply (`spawns`; empty when the reply is not there).
fn listed_order(root: &Path, sid: &str, run_id: &str) -> Vec<String> {
    chat::read_session(root, sid).ok().flatten()
        .and_then(|s| s.messages.into_iter().find(|m| m.role == "assistant" && m.run_id.as_deref() == Some(run_id)))
        .map(|m| m.spawns.into_iter().map(|x| x.proposal_id).collect()).unwrap_or_default()
}

/// Spawn order: as `listed`, else by creation time.
fn sort_spawn_order(listed: &[String], cards: &mut [ActionProposal]) {
    let pos = |id: &str| listed.iter().position(|x| x == id).unwrap_or(usize::MAX);
    cards.sort_by(|a, b| pos(&a.id).cmp(&pos(&b.id)).then_with(|| a.created_at.cmp(&b.created_at)).then_with(|| a.id.cmp(&b.id)));
}
fn sort_children(listed: &[String], children: &mut [Child]) {
    let pos = |id: &str| listed.iter().position(|x| x == id).unwrap_or(usize::MAX);
    children.sort_by(|a, b| pos(&a.card.id).cmp(&pos(&b.card.id)).then_with(|| a.card.created_at.cmp(&b.card.created_at)).then_with(|| a.card.id.cmp(&b.card.id)));
}

/// When the batch's last child started running (`None` while some child has not started yet).
fn last_start(children: &[Child]) -> Option<DateTime<Utc>> {
    if children.iter().any(|c| c.state == "queued") { return None; }
    children.iter().filter_map(|c| c.started_at()).filter_map(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc)).max()
}

fn readiness(b: &Batch, children: Vec<Child>, now: DateTime<Utc>) -> Option<Ready> {
    let open = children.iter().filter(|c| !c.terminal()).count();
    let ready = |children: Vec<Child>, partial| Ready { session: b.session.clone(), run_id: b.run_id.clone(), children, partial, still_running: open, ready_since: None };
    if open == 0 { return Some(ready(children, false)); }
    if b.partial_sent || open == children.len() { return None; }
    let due = last_start(&children).is_some_and(|t| now - t >= chrono::Duration::minutes(PARTIAL_AFTER_MINUTES));
    due.then(|| ready(children.into_iter().filter(Child::terminal).collect(), true))
}

/// Ready batches (of `session` only, when given), oldest first, children in spawn order. Batches with nothing left are
/// dropped. Keeps each batch's hold clock ([`Batch::ready_since`]): running only while it is ready and its session idle.
fn ready_batches(root: &Path, session: Option<&str>, now: DateTime<Utc>) -> Vec<Ready> {
    if !enabled(root) { return vec![]; }
    ensure_built(root);
    let batches: Vec<Batch> = with_index(root, |i| i.batches.values().filter(|b| session.is_none_or(|s| b.session == s)).cloned().collect());
    let mut out = vec![];
    for b in batches {
        let key = (b.session.clone(), b.run_id.clone());
        let children = read_children(root, &b, now);
        if children.is_empty() {
            with_index(root, |i| {
                i.batches.remove(&key);
                for (_, id) in &b.cards { i.probed.remove(id); }
            });
            continue;
        }
        let Some(mut ready) = readiness(&b, children, now) else {
            with_index(root, |i| if let Some(x) = i.batches.get_mut(&key) { (x.ready_since, x.hold_expired) = (None, false); });
            continue;
        };
        let order = b.order.clone().unwrap_or_else(|| listed_order(root, &b.session, &b.run_id));
        sort_children(&order, &mut ready.children);
        let since = (!chat::session_running(&b.session)).then(|| b.ready_since.unwrap_or(now));
        with_index(root, |i| if let Some(x) = i.batches.get_mut(&key) {
            x.order.get_or_insert(order);
            x.ready_since = since;
            if since.is_none() { x.hold_expired = false; }
        });
        ready.ready_since = since;
        out.push(ready);
    }
    out.sort_by(|a, b| a.children.first().map(|c| c.card.created_at.clone()).cmp(&b.children.first().map(|c| c.card.created_at.clone())));
    out
}

/// A follow-up is ready for `sid` and the owner's queue waits behind it.
pub fn pending_for(root: &Path, sid: &str) -> bool { holds_queue_at(root, sid, Utc::now()) }

/// [`pending_for`] at `now`: a ready follow-up holds the owner's queue for [`HOLD_MAX_MINUTES`] at most (so a
/// follow-up that cannot be dispatched never blocks the owner's messages for good).
fn holds_queue_at(root: &Path, sid: &str, now: DateTime<Utc>) -> bool {
    let mut hold = false;
    for r in ready_batches(root, Some(sid), now) {
        if r.ready_since.is_none_or(|t| now - t < chrono::Duration::minutes(HOLD_MAX_MINUTES)) { hold = true; continue; }
        let first = with_index(root, |i| i.batches.get_mut(&(r.session.clone(), r.run_id.clone())).is_some_and(|b| !std::mem::replace(&mut b.hold_expired, true)));
        if first {
            events::log_warn(root, &format!("Ask Zeno sub-agents: follow-up ready for {HOLD_MAX_MINUTES}+ minutes but not dispatched (session={sid}, run={}); the owner's queue no longer waits for it", r.run_id));
        }
    }
    hold
}

// ---------------------------------------------------------------------------
// Watcher
// ---------------------------------------------------------------------------

/// Starts the watcher thread (zeno-server startup): enables the follow-up channel and rebuilds the index.
pub fn start_watcher(root: PathBuf) {
    enable(&root);
    std::thread::spawn(move || loop {
        std::thread::sleep(TICK);
        if crate::runtime::cancelled() { break; }
        let r = root.clone();
        if std::panic::catch_unwind(move || tick_at(&r, Utc::now())).is_err() {
            events::log_error(&root, "Ask Zeno sub-agents: watcher tick panicked; retrying next tick");
        }
    });
}

/// A running child is probed every tick for [`FAST_PROBE_MINUTES`] after it started, then every
/// [`SLOW_PROBE_SECONDS`] (half a tick of slack for timer jitter).
fn probe_due(c: &Child, last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    let Some(last) = last else { return true };
    let started = c.started_at().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc));
    let tick = chrono::Duration::from_std(TICK).unwrap_or_default();
    let every = if started.is_none_or(|t| now - t < chrono::Duration::minutes(FAST_PROBE_MINUTES)) { tick } else { chrono::Duration::seconds(SLOW_PROBE_SECONDS) };
    now - last >= every - tick / 2
}

/// One watcher pass at `now`: probes (with back-off) and harvests running children, then runs the ready follow-ups.
pub(crate) fn tick_at(root: &Path, now: DateTime<Utc>) {
    if !enabled(root) { return; }
    ensure_built(root);
    let batches: Vec<Batch> = with_index(root, |i| i.batches.values().cloned().collect());
    let probed = with_index(root, |i| i.probed.clone());
    let running: Vec<ActionProposal> = batches.iter().flat_map(|b| read_children(root, b, now))
        .filter(|c| c.state == "running" && proposals::harvest_target(&c.card).is_some() && probe_due(c, probed.get(&c.card.id).copied(), now))
        .map(|c| c.card).collect();
    with_index(root, |i| for p in &running { i.probed.insert(p.id.clone(), now); });
    let probed: Vec<(ActionProposal, runners::SessionSnapshot)> = std::thread::scope(|scope| {
        let handles: Vec<_> = running.into_iter().map(|p| scope.spawn(move || proposals::probe_session(root, &p).map(|s| (p, s)))).collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    for (p, snap) in probed {
        if let Some(t) = runners::latest_assistant_text(&snap) {
            with_index(root, |i| i.latest.insert(p.id.clone(), clip(&crate::brain::providers::redact_secrets(&t), LATEST_TEXT_CHARS)));
        }
        // Terminal at the runner ⇒ harvested now, with the same hooks as the periodic harvest.
        events::harvest_one_with_hooks(root, &p.domain, &p.id, Some(snap));
    }
    let sessions: BTreeSet<String> = ready_batches(root, None, now).into_iter().map(|r| r.session).collect();
    for sid in sessions { kick(root, &sid, Some(now)); }
}

/// A turn of `sid` ended (`chat::drive`): its ready follow-ups run now.
pub fn after_run(root: &Path, sid: &str) {
    if crate::runtime::cancelled() || !enabled(root) { return; }
    if !ready_batches(root, Some(sid), Utc::now()).is_empty() { kick(root, sid, None); }
}

/// Nudges the follow-up channel for `sid` right after a card harvest (e.g. `proposals::refresh_session_status`).
pub fn poke(root: &Path, sid: &str) {
    if crate::runtime::cancelled() || !enabled(root) { return; }
    if !ready_batches(root, Some(sid), Utc::now()).is_empty() { kick(root, sid, None); }
}

/// The in-flight mark of a session's follow-up run: cleared however the run ends (panics included), then the owner's
/// queue gets its turn (it may have held its dispatch behind these follow-ups).
struct Inflight { root: PathBuf, sid: String }
impl Drop for Inflight {
    fn drop(&mut self) {
        with_index(&self.root, |i| i.inflight.remove(&self.sid));
        crate::chat_queue::kick(&self.root, &self.sid);
    }
}

/// Runs the ready follow-ups of `sid` unless a turn holds the session or they are already being run (`now`: the
/// clock for partial follow-ups, tests). Synchronous under test.
fn kick(root: &Path, sid: &str, now: Option<DateTime<Utc>>) {
    if chat::session_running(sid) { return; }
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
    loop {
        let Some(ready) = ready_batches(root, Some(sid), now.unwrap_or_else(Utc::now)).into_iter().next() else { return };
        if sid != chat::MAIN_SESSION_ID && chat::read_session(root, sid).ok().flatten().is_none() {
            mark_reported(root, &ready);
            fallback(root, &ready, &fallback_ref(&ready), &i18n::t(root, "subagents.done.why.session_gone", &[]));
            settle(root, &ready);
            continue;
        }
        let turn = build_turn(root, sid, &ready);
        let (r, marked) = (root.to_path_buf(), ready.clone());
        match chat::dispatch_followup(root, sid, turn, Box::new(move || mark_reported(&r, &marked))) {
            FollowupDispatch::NoPermit if start.elapsed() < PERMIT_WAIT => {
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_secs(10));
            }
            FollowupDispatch::NoPermit | FollowupDispatch::Busy => return,
            FollowupDispatch::NotStarted(e) => {
                mark_reported(root, &ready);
                events::log_error(root, &format!("Ask Zeno sub-agents: follow-up could not start (session={sid}, run={}): {e}", ready.run_id));
                fallback(root, &ready, &fallback_ref(&ready), &i18n::t(root, "subagents.done.why.followup_failed", &[("error", &e)]));
                settle(root, &ready);
            }
            FollowupDispatch::Ran { error: Some(e) } => {
                events::log_error(root, &format!("Ask Zeno sub-agents: follow-up turn failed (session={sid}, run={}): {e}", ready.run_id));
                fallback(root, &ready, &fallback_ref(&ready), &i18n::t(root, "subagents.done.why.followup_failed", &[("error", &e)]));
                settle(root, &ready);
            }
            FollowupDispatch::Ran { error: None } => {
                settle(root, &ready);
                events::log(root, &format!("Ask Zeno sub-agents: followed up (session={sid}, run={}, children={}, partial={})", ready.run_id, ready.children.len(), ready.partial));
            }
        }
    }
}

/// Sets `followup_at` on every reported child (never cleared: a child is reported once) and updates the index.
fn mark_reported(root: &Path, ready: &Ready) {
    let now = iso_now();
    for c in &ready.children {
        proposals::update_proposal(root, &c.card.domain, &c.card.id, |doc| {
            if let Some(sp) = doc.spawn.as_mut() {
                if sp.followup_at.is_none() { sp.followup_at = Some(now.clone()); return true; }
            } else if let Some(cf) = doc.chat_followup.as_mut()
                && cf.followup_at.is_none()
            {
                cf.followup_at = Some(now.clone());
                return true;
            }
            false
        });
    }
    with_index(root, |i| {
        let key = (ready.session.clone(), ready.run_id.clone());
        for c in &ready.children { i.latest.remove(&c.card.id); i.probed.remove(&c.card.id); }
        let Some(b) = i.batches.get_mut(&key) else { return };
        b.reported.extend(ready.children.iter().map(|c| c.card.id.clone()));
        b.partial_sent |= ready.partial;
        (b.ready_since, b.hold_expired) = (None, false);
        if b.reported.len() >= b.cards.len() { i.batches.remove(&key); }
    });
}

/// The report reached the chat or the main session: stamps `reported` on every child.
fn settle(root: &Path, ready: &Ready) {
    for c in &ready.children {
        proposals::update_proposal(root, &c.card.domain, &c.card.id, |doc| {
            if let Some(sp) = doc.spawn.as_mut() {
                if !sp.reported { sp.reported = true; return true; }
            } else if let Some(cf) = doc.chat_followup.as_mut()
                && !cf.reported
            {
                cf.reported = true;
                return true;
            }
            false
        });
    }
}

// ---------------------------------------------------------------------------
// Follow-up turn
// ---------------------------------------------------------------------------

fn state_label(loc: i18n::Locale, c: &Child) -> String {
    let base = prompts::text(loc, &format!("subagent.st.{}", c.state)).to_string();
    match &c.reason {
        Some(why) => format!("{base}{}", prompts::tr(loc, "subagent.reason", &[("why", &untrusted::line(why, 200))])),
        None => base,
    }
}

/// `DELIVERY.md` of the child's session directory, else the full saved session summary (falling back to the clipped
/// receipt summary), redacted.
fn delivery_text(root: &Path, p: &ActionProposal) -> Option<String> {
    let r = p.receipt.as_ref()?;
    r.session_dir.as_deref().and_then(|d| task_session::read_delivery_md(Path::new(d)))
        .or_else(|| proposals::read_session_summary(root, p))
        .or_else(|| r.result_summary.clone()).map(|t| crate::brain::providers::redact_secrets(&t)).filter(|t| !t.trim().is_empty())
}

/// The owner's message of the originating turn (`run_id` on its record; for a manual card batch `card:<id>`, the
/// user message right before the assistant message that proposed `<id>`).
fn originating_user_record<'a>(msgs: &'a [chat::ChatRecord], run_id: &str) -> Option<&'a chat::ChatRecord> {
    if let Some(card_id) = run_id.strip_prefix(CARD_RUN_PREFIX) {
        let at = msgs.iter().position(|m| m.role == "assistant" && m.proposal_ids.iter().any(|p| p == card_id))?;
        return msgs[..at].iter().rev().find(|m| m.role == "user" && !m.steer);
    }
    let mine = |m: &chat::ChatRecord| m.run_id.as_deref() == Some(run_id);
    msgs.iter().find(|m| m.role == "user" && !m.steer && mine(m)).or_else(|| {
        let at = msgs.iter().position(|m| m.role == "assistant" && mine(m))?;
        msgs[..at].iter().rev().find(|m| m.role == "user" && !m.steer)
    })
}

fn original_request(root: &Path, sid: &str, run_id: &str) -> Option<String> {
    let msgs = chat::read_session(root, sid).ok().flatten()?.messages;
    let found = originating_user_record(&msgs, run_id)?;
    Some(found.content.clone()).filter(|t| !t.trim().is_empty())
}

/// The follow-up turn's domain: the chat session's own (fixed per session); in the main session the originating
/// turn's focused domain, else `all`.
fn turn_domain(root: &Path, sid: &str, run_id: &str) -> String {
    let sess = chat::read_session(root, sid).ok().flatten();
    if sid != chat::MAIN_SESSION_ID { return sess.map(|s| s.domain).filter(|d| !d.is_empty()).unwrap_or_else(|| "all".into()); }
    sess.and_then(|s| originating_user_record(&s.messages, run_id).and_then(|m| m.event_domain.clone())).unwrap_or_else(|| "all".into())
}

/// The engine-side template (`chat_subagent_followup`).
fn followup_message(root: &Path, sid: &str, ready: &Ready) -> String {
    let loc = crate::runtime::locale(root);
    let request = original_request(root, sid, &ready.run_id).map(|t| untrusted::text(&clip(&t, REQUEST_MAX_CHARS)))
        .unwrap_or_else(|| prompts::text(loc, "subagent.no_request").into());
    let children: Vec<String> = ready.children.iter().enumerate().map(|(i, c)| {
        let p = &c.card;
        let acceptance = if p.payload.acceptance.is_empty() { format!("  - {}", prompts::text(loc, "subagent.no_files")) }
            else { p.payload.acceptance.iter().map(|a| format!("  - {}", untrusted::line(a, 300))).collect::<Vec<_>>().join("\n") };
        let files: Vec<String> = p.receipt.as_ref().and_then(|r| r.delivery.as_ref()).map(|d| d.files.iter().take(MAX_FILES_LISTED).map(|f| format!("`{}`", untrusted::line(&f.name, 120))).collect()).unwrap_or_default();
        let files = if files.is_empty() { prompts::text(loc, "subagent.no_files").to_string() } else { files.join(", ") };
        let delivery = match delivery_text(root, p) {
            Some(t) => format!("{}\n{}\n{}", untrusted::BEGIN, untrusted::text(&clip(&t, DELIVERY_MAX_CHARS)).trim_end(), untrusted::END),
            None => prompts::text(loc, "subagent.no_delivery").to_string(),
        };
        prompts::tr(loc, "subagent.child", &[
            ("n", &(i + 1).to_string()), ("title", &untrusted::line(&p.payload.title, 160)), ("domain", &p.domain), ("id", &p.id),
            ("state", &state_label(loc, c)), ("acceptance", &acceptance), ("files", &files), ("delivery", &delivery),
        ])
    }).collect();
    let partial = if ready.partial { prompts::tr(loc, "subagent.partial", &[("n", &ready.still_running.to_string())]) } else { String::new() };
    prompts::render("chat_subagent_followup", loc, &[("request", &request), ("partial", &partial), ("children", &children.join("\n"))])
}

/// The stored report: per child its title, state and a short delivery summary, at most 1,500 chars in all.
fn digest(root: &Path, ready: &Ready) -> String {
    let loc = crate::runtime::locale(root);
    let per = (DIGEST_MAX_CHARS / ready.children.len().max(1)).clamp(80, 600);
    let lines: Vec<String> = ready.children.iter().map(|c| {
        let head = format!("{} · {}", untrusted::line(&c.card.payload.title, 80), state_label(loc, c));
        let room = per.saturating_sub(head.chars().count() + 6);
        let summary = delivery_text(root, &c.card).filter(|_| room >= 20).map(|t| format!(" — {}", untrusted::line(&t, room))).unwrap_or_default();
        prompts::tr(loc, "subagent.digest.line", &[("title", &untrusted::line(&c.card.payload.title, 80)), ("state", &state_label(loc, c)), ("summary", &summary)])
    }).collect();
    clip(&lines.join("\n"), DIGEST_MAX_CHARS - 1)
}

fn followup_read_dirs(domain: &str, ready: &Ready) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut push = |raw: &str| {
        let t = raw.trim();
        if t.is_empty() { return; }
        let p = PathBuf::from(t);
        if p.is_dir() && !out.contains(&p) { out.push(p); }
    };
    for c in &ready.children {
        if domain != "all" && c.card.domain != domain { continue; }
        push(&c.card.payload.repo_path);
        if let Some(r) = c.card.receipt.as_ref() {
            if let Some(wt) = r.worktree_path.as_deref() { push(wt); }
            if let Some(sd) = r.session_dir.as_deref() { push(sd); }
        }
    }
    out
}

fn build_turn(root: &Path, sid: &str, ready: &Ready) -> FollowupTurn {
    let domain = turn_domain(root, sid, &ready.run_id);
    let extra_read_dirs = followup_read_dirs(&domain, ready);
    FollowupTurn {
        run_id: ready.run_id.clone(), domain, message: followup_message(root, sid, ready),
        digest: digest(root, ready), spawns: ready.children.iter().map(Child::item).collect(),
        extra_read_dirs,
    }
}

fn fallback_ref(ready: &Ready) -> String { if ready.partial { format!("{}:partial", ready.run_id) } else { ready.run_id.clone() } }

/// Main-session notice (+ desktop notification) when the follow-up turn cannot report the batch (`ref_id`: the
/// notice's dedup key, see [`FALLBACK_KIND`]).
fn fallback(root: &Path, ready: &Ready, ref_id: &str, why: &str) {
    let title = i18n::t(root, "subagents.done.title", &[("n", &ready.children.len().to_string())]);
    let domains: BTreeSet<&str> = ready.children.iter().map(|c| c.card.domain.as_str()).collect();
    let body = format!("{}\n{why}", digest(root, ready));
    let ref_id = ref_id.to_string();
    let ok = chat::append_main_event(root, chat::MainEventInput {
        kind: FALLBACK_KIND.into(), domain: (domains.len() == 1).then(|| domains.iter().next().map(|d| d.to_string())).flatten(),
        ref_id: Some(ref_id), title: title.clone(), body: body.clone(), proposal_ids: ready.children.iter().map(|c| c.card.id.clone()).collect(),
    });
    if let Err(e) = ok { events::log_error(root, &format!("Ask Zeno sub-agents: fallback notice failed (run={}): {}", ready.run_id, events::redact(&e, 160))); }
    if !cfg!(test) { events::notify(root, &clip(&util::clean(&body), 120), &title, domains.iter().next().copied().unwrap_or("")); }
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

pub fn valid_run_id(id: &str) -> bool { util::is_match(r"^r_[0-9a-f]{16}$", id) }

/// `GET /api/chat/spawns?session_id=&run_id=` → `{ok, session_id, run_id, children: [{proposal_id, domain, title,
/// state, reason, started_at, finished_at, latest_text, followup_at}]}` in spawn order.
pub fn spawns_api(root: &Path, session_id: &str, run_id: &str) -> Result<Http> {
    let (sid, rid) = (session_id.trim(), run_id.trim());
    if !chat::valid_session_id(sid) { return Ok(crate::api::error_tr(root, 400, "invalid_session_id", &[])); }
    if !valid_run_id(rid) { return Ok(crate::api::error_code(400, "invalid_run_id", "run_id 格式无效")); }
    let mut cards: Vec<ActionProposal> = Todos::new(root).registry()?.domains.iter()
        .flat_map(|d| proposals::read_domain_proposals(root, &d.id))
        .filter(|p| p.spawn.as_ref().is_some_and(|sp| sp.chat_session == sid && sp.run_id == rid)).collect();
    sort_spawn_order(&listed_order(root, sid, rid), &mut cards);
    let latest = with_index(root, |i| i.latest.clone());
    let children: Vec<Value> = cards.into_iter().map(|p| {
        let followup_at = p.spawn.as_ref().and_then(|sp| sp.followup_at.clone());
        let c = child_of(p);
        let r = c.card.receipt.as_ref();
        let latest_text = match c.state {
            "running" => latest.get(&c.card.id).cloned(),
            _ => r.and_then(|r| r.result_summary.as_deref()).map(|t| clip(t, LATEST_TEXT_CHARS)),
        };
        let finished_at = match c.state {
            "queued" | "running" | "expired" => None,
            "completed" | "failed" | "cancelled" => r.and_then(|r| r.finished_at.clone()),
            _ => c.card.rejected_at.clone().or(c.card.auto_stopped_at.clone()).or(Some(c.card.updated_at.clone())),
        };
        json!({
            "proposal_id": c.card.id, "domain": c.card.domain, "title": c.card.payload.title, "state": c.state, "reason": c.reason,
            "started_at": c.started_at(), "finished_at": finished_at, "latest_text": latest_text, "followup_at": followup_at,
        })
    }).collect();
    Ok((200, json!({"ok": true, "session_id": sid, "run_id": rid, "children": children})))
}

#[cfg(test)]
mod tests;
