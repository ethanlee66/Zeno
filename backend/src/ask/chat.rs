//! "Ask Zeno": the conversational assistant with SSE streaming and restricted tool calling.
use crate::{
    base::{events::{self, redact}, http::Http, i18n::Locale, prompts, util::{self, Result, first_str, s}},
    data::{
        chat_log::record_chat_action, chat_permissions, chat_queue,
        chat_runlog::{Frame, RunLog, RunLogInit, Step, Subscriber},
        chat_runs::{RunFlags, active_run_logs, run_log, with_coord}, chat_turns,
        records::chat::{ChatRecord, ChatSession, ChatThoughtRecord, ChatToolRecord, EnginePref, FOLLOWUP_CHANNEL, FollowupTurn, MAIN_SESSION_ID, ROLE_SUBAGENT_REPORT, SCHEDULE_CHANNEL, ScheduledTurn, SpawnItem, valid_session_id},
    },
};
use serde_json::{Value, json};
use std::{cell::RefCell, path::Path, sync::{Arc, LazyLock, OnceLock, atomic::{AtomicU64, Ordering}}};
#[cfg(test)]
use crate::{base::util::iso_now, data::session_store::chat as store_chat};

mod cli;
mod cli_exec;
mod compaction;
mod engine_pref;
mod external;
mod history;
mod old_cards;
mod pi;
mod receipts;
mod retrieval;
mod rewind;
mod row_sections;
mod runs;
mod sessions;
mod system_context;
mod tools;
mod turn;
#[cfg(test)]
mod tests;

pub use engine_pref::engines;
pub use runs::{ChatTicket, cancel_run, cancel_session_run_with, steer_run};
pub use sessions::{
    delete_session, get_session, list_sessions, main_history, pin_session, rename_session,
};
pub(crate) use history::transcript;
pub(crate) use runs::{RunCancel, interrupt_for_queue, run_needs_owner, steer_queued};
pub(crate) use sessions::topic_domain;
use cli::run_local_cli;
use compaction::compact_main_outside_lock;
use turn::{Timing, TurnCtx, TurnError, TurnState, close_steers, finalize_turn, prepare_turn, turn_metas};

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);
pub const CANCELLED_MARKER: &str = "（已中止生成）";
pub const MAIN_HISTORY_DEFAULT: i64 = 30;
const MAX_TOOL_TURNS: usize = 4;
const RETRIEVAL_MAX_CHARS: usize = 6000;
const HISTORY_MAX_CHARS: usize = 8000;
const HISTORY_MSG_MAX_CHARS: usize = 2000;
/// Messages a Fast Brain turn sees of the conversation: it has no session of its own.
pub(crate) const FAST_HISTORY_RECORDS: usize = 12;
/// Stored on a turn the owner handed to a task session mid-run (`POST /api/chat/handoff_session`).
pub const HANDOFF_NOTE: &str = "已转到后台继续做，做完会在这里汇报";
const HANDOFF_STEP_LINES: usize = 40;

/// Optional cap on chat turns in flight at once (`/api/chat/ask` and the queue dispatcher share these permits).
/// Unlimited unless `CHAT_MAX_CONCURRENT` is set to a positive number.
pub fn chat_max_concurrent() -> Option<usize> {
    crate::base::legacy::env_compat("CHAT_MAX_CONCURRENT").and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| *n > 0)
}
pub fn chat_permits() -> Arc<tokio::sync::Semaphore> {
    use tokio::sync::Semaphore;
    static PERMITS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| {
        let permits = chat_max_concurrent().unwrap_or(Semaphore::MAX_PERMITS).min(Semaphore::MAX_PERMITS);
        Arc::new(Semaphore::new(permits))
    });
    PERMITS.clone()
}
static PERMISSION_URL: OnceLock<String> = OnceLock::new();
/// The console's permission endpoint (set once by the server): interactive runs (console streams and queued turns)
/// route tool approvals through it into their run log.
pub fn set_permission_url(url: String) { let _ = PERMISSION_URL.set(url); }

#[cfg(test)]
type CancelHook = Box<dyn Fn(&str)>;
#[cfg(test)]
thread_local! {
    static AFTER_CANCEL_REGISTER: std::cell::RefCell<Option<CancelHook>> = const { std::cell::RefCell::new(None) };
    static WECHAT_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SCANNED_DOMAINS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) };
}

/// How a turn was started; see `drive`.
#[derive(Default)]
pub(crate) struct Launch {
    /// `console` / `feishu_bot` / `queue` / `schedule` (`inbound_hook` for webhook turns).
    origin: String,
    /// Console stream: attached to the run log from seq 0 (frames before the log exists are sent to it directly).
    attach: Option<Subscriber>,
    /// Explicit permission sink (in-process callers); otherwise an interactive run routes approvals into its log.
    sink: Option<Arc<dyn chat_permissions::ChatEventSink>>,
    /// The owner can answer tool approvals (console stream, queued or scheduled turn) when the server's permission URL is set.
    interactive: bool,
    pre_claim: Option<RunCancel>,
    timing: Timing,
    /// Never registered for dispatching (`chat_turns`), e.g. a report turn. Interactive owner turns
    /// (console stream, queued message) register by default.
    no_spawn: bool,
    /// A report turn (`crate::ask::chat_followup`).
    followup: Option<FollowupTurn>,
    /// Called once the turn has started (validated, run log open).
    on_start: Option<Box<dyn FnOnce() + Send>>,
}

fn origin_of(body: &Value) -> String {
    match first_str(body, &["channel"]).unwrap_or("desktop") {
        "feishu_bot" => "feishu_bot".into(),
        "inbound_hook" => "inbound_hook".into(),
        _ => "console".into(),
    }
}

impl Launch {
    fn new(body: &Value) -> Self { Self { origin: origin_of(body), ..Default::default() } }
}

/// The run's log once its turn is prepared, and the console subscriber waiting for it.
#[derive(Default)]
struct LogSlot { log: RefCell<Option<Arc<RunLog>>>, early: RefCell<Option<Subscriber>>, flags: RefCell<Option<Arc<RunFlags>>> }

impl LogSlot {
    /// Opens the run log (after the slot claim and every validation): registered for `/api/chat/active` and
    /// `/api/chat/attach`, console subscriber attached from seq 0, `run_started` first.
    fn open(&self, ctx: &TurnCtx, launch: &Launch) -> Arc<RunLog> {
        let mut user = match &ctx.followup {
            Some(f) => json!({"text": util::redact_secrets(&f.digest), "attachments": [], "role": ROLE_SUBAGENT_REPORT, "run_id": f.run_id, "spawns": f.spawns}),
            None => json!({"text": util::redact_secrets(&ctx.user_msg), "attachments": turn_metas(ctx)}),
        };
        // A new topic is listed by its text while its first turn runs; a scheduled one has a name already.
        if matches!(ctx.timing, Timing::Scheduled(_)) { user["title"] = json!(ctx.session.title); }
        let permission_url = launch.interactive.then(|| PERMISSION_URL.get().cloned()).flatten();
        let log = RunLog::start(RunLogInit {
            session_id: ctx.session_id.clone(), domain: ctx.domain.clone(), todo_id: ctx.effective_todo_id.clone(),
            origin: launch.origin.clone(), user, permission_url,
        });
        with_coord(|c| c.logs.insert(ctx.session_id.clone(), log.clone()));
        if let Some(sub) = self.early.borrow_mut().take() { log.attach(0, sub); }
        *self.log.borrow_mut() = Some(log.clone());
        *self.flags.borrow_mut() = Some(ctx.run_cancel.flags.clone());
        log
    }
}

fn run_turn(root: &Path, body: &Value, ticket: &ChatTicket, launch: &mut Launch, slot: &LogSlot, emit: &mut dyn FnMut(&str, Value)) -> std::result::Result<bool, TurnError> {
    let ctx = prepare_turn(root, body, ticket, launch.pre_claim.take(), std::mem::take(&mut launch.timing), launch.followup.take())?;
    let log = slot.open(&ctx, launch);
    if let Some(f) = launch.on_start.take() { f(); }
    let sink = launch.sink.take().or_else(|| chat_permissions::ChatEventSink::permission_url(log.as_ref()).is_some().then(|| log.clone() as Arc<dyn chat_permissions::ChatEventSink>));
    // The owner's message is citable evidence (`chat:<session>:<turn>`) while the turn runs, before it is persisted.
    // A follow-up turn's text is a server template, not the owner's words.
    let _turn = ctx.followup.is_none().then(|| crate::data::evidence::begin_chat_turn(root, &ctx.session_id, &ctx.domain, &ctx.origin_channel, &util::redact_secrets(&ctx.user_msg))
        .map_err(|e| events::log_warn(root, &format!("Ask Zeno: in-flight turn marker failed: {e}"))).ok()).flatten();
    // Interactive owner turns may dispatch, and the report turn of a crew's lead to its members; the guard unregisters the
    // turn however it ends.
    let lead_report = ctx.followup.is_some() && ctx.crew.is_some();
    let spawn = (launch.interactive && !launch.no_spawn || lead_report).then(|| chat_turns::register(chat_turns::TurnBinding {
        session_id: ctx.session_id.clone(), run_id: log.run_id.clone(), domain: ctx.domain.clone(),
        todo_id: ctx.effective_todo_id.clone(), origin: launch.origin.clone(), crew: ctx.crew.clone(),
    }, Some(log.clone() as Arc<dyn chat_permissions::ChatEventSink>)));
    let mut st = TurnState { cancelled: ctx.run_cancel.is_cancelled(), ..Default::default() };
    let ran = if st.cancelled { Ok(()) }
        else if ctx.pref.engine == "fast_brain" { pi::run(root, &ctx, spawn.as_ref(), &mut st, emit) }
        else { run_local_cli(root, &ctx, sink, spawn.as_ref(), &mut st, emit) };
    st.run_id = log.run_id.clone();
    st.spawns = spawn.as_ref().map(|g| chat_turns::frames(&g.nonce)).unwrap_or_default().iter()
        .map(SpawnItem::from_frame).collect();
    drop(spawn);
    if let Err(e) = ran {
        if st.spawns.is_empty() && !ctx.rewound { return Err(e); }
        // Work was already sent off, or an edited message was replaced: the turn is kept like a failed CLI run (the
        // owner's message and an error reply, both with the run and its dispatches), so the console shows them and the follow-up finds the original request.
        st.error = Some(first_str(&e.0, &["error"]).unwrap_or("error").to_string());
        if ctx.rewound { st.error_code = first_str(&e.0, &["code"]).map(str::to_string); }
    }
    let waiting = if st.cancelled || st.error.is_some() { "dropped" } else { "deferred" };
    close_steers(&ctx, &mut st, emit, waiting);
    finalize_turn(root, ctx, st, emit)
}

/// Runs one turn with its run log as the single frame sink: every frame goes to the log (seq-stamped, fanned out to
/// attachers) and, unstamped, to `emit` (in-process callers). Frames before the log exists (errors before the turn
/// started, e.g. `session_busy`) go only to `emit` and the console subscriber. When the run has released the session,
/// its log is dropped. Returns the log if the turn started; what comes next in the session is the caller's to decide
/// (`crate::ask::chat_followup`).
#[must_use]
fn drive(root: &Path, body: &Value, ticket: &ChatTicket, mut launch: Launch, emit: &mut dyn FnMut(&str, Value)) -> Option<Arc<RunLog>> {
    let slot = LogSlot { early: RefCell::new(launch.attach.take()), ..Default::default() };
    let mut stored = true;
    {
        let mut out = |ev: &str, pl: Value| {
            let log = slot.log.borrow().clone();
            match log {
                Some(log) => { log.push(ev, pl.clone()); }
                None => if let Some(sub) = slot.early.borrow().as_ref() { sub(&Frame::unlogged(ev, pl.clone())); },
            }
            emit(ev, pl);
        };
        match run_turn(root, body, ticket, &mut launch, &slot, &mut out) {
            Ok(true) => {
                #[cfg(test)]
                compact_main_outside_lock(root);
                #[cfg(not(test))]
                { let r = root.to_path_buf(); std::thread::spawn(move || { compact_main_outside_lock(&r); }); }
            }
            Ok(false) => {}
            Err(e) => { stored = false; out("error", e.0) }
        }
    }
    let log = slot.log.take()?;
    log.close();
    with_coord(|c| if c.logs.get(&log.session_id).is_some_and(|l| Arc::ptr_eq(l, &log)) { c.logs.remove(&log.session_id); });
    // Queued messages steered into this reply that it did not take (or that were lost with it) wait in the queue again,
    // unless the chat was deleted meanwhile.
    if let Some(flags) = slot.flags.take().filter(|f| !f.deleted.load(Ordering::Relaxed)) {
        let taken = if stored { log.outcome().delivered_steers } else { vec![] };
        chat_queue::restore_steers(root, &log.session_id, || {
            std::mem::take(&mut flags.steer().queued).into_iter().filter(|(id, _)| !taken.contains(id)).map(|(_, item)| item).collect()
        });
    }
    Some(log)
}

/// A turn and what follows it, as in the server.
#[cfg(test)]
pub(crate) fn ask_stream<F: FnMut(&str, Value)>(root: &Path, body: &Value, emit: F) {
    if let Some(log) = ask_stream_ticketed(root, body, &ChatTicket::new(body), None, emit) { crate::ask::chat_followup::turn_ended(root, &log); }
}

#[must_use]
pub(crate) fn ask_stream_ticketed<F: FnMut(&str, Value)>(root: &Path, body: &Value, ticket: &ChatTicket, sink: Option<Arc<dyn chat_permissions::ChatEventSink>>, mut emit: F) -> Option<Arc<RunLog>> {
    drive(root, body, ticket, Launch { sink, ..Launch::new(body) }, &mut emit)
}

/// `crate::ask::chat_followup::ask_attached`: starts the run and attaches `attach` to its log from seq 0 (single ordering
/// source); tool approvals go through the run log, so a browser disconnect never aborts them.
#[must_use]
pub(crate) fn ask_attached(root: &Path, body: &Value, ticket: &ChatTicket, attach: Subscriber) -> Option<Arc<RunLog>> {
    drive(root, body, ticket, Launch { attach: Some(attach), interactive: true, ..Launch::new(body) }, &mut |_, _| {})
}

#[cfg(test)]
pub(crate) fn ask_sync(root: &Path, body: &Value) -> Result<Http> { Ok(crate::ask::chat_followup::ask_sync(root, body, &ChatTicket::new(body))) }

/// The whole answer, and the run it came from.
#[must_use]
pub(crate) fn ask_sync_ticketed(root: &Path, body: &Value, ticket: &ChatTicket) -> (Http, Option<Arc<RunLog>>) {
    let (mut done_doc, mut err_doc) = (None, None);
    let log = ask_stream_ticketed(root, body, ticket, None, |ev, p| match ev { "done" => done_doc = Some(p), "error" => err_doc = Some(p), _ => {} });
    if let Some(err) = err_doc {
        let status = match err["code"].as_str() {
            Some("session_busy" | "run_active" | "rewind_conflict" | "rewind_unsupported") => 409,
            Some(
                "empty_message" | "invalid_domain" | "invalid_todo_id" | "invalid_session_id"
                | "invalid_engine" | "invalid_attachment",
            ) => 400,
            _ => 502,
        };
        return ((status, err), log);
    }
    ((200, done_doc.unwrap_or_else(|| json!({"ok": false, "error": "empty response"}))), log)
}

fn run_summary(log: &RunLog) -> Value {
    let mut doc = log.summary();
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("pending_permission".into(), json!(chat_permissions::broker().has_pending(&log.session_id)));
    }
    doc
}

/// `GET /api/chat/active?session_id=` → `{ok, run: null | {…}}`; without `session_id` returns `{ok, runs: […], max_concurrent}`.
pub fn active_api(session_id: &str) -> Result<Http> {
    let sid = session_id.trim();
    if sid.is_empty() {
        let mut runs: Vec<Value> = active_run_logs().into_iter().map(|l| run_summary(&l)).collect();
        runs.sort_by(|a, b| s(&b["started_at"]).cmp(&s(&a["started_at"])));
        return Ok((200, json!({"ok": true, "runs": runs, "max_concurrent": chat_max_concurrent()})));
    }
    if !valid_session_id(sid) { return Ok(crate::base::http::error_code(400, "invalid_session_id", "session_id 格式无效")); }
    let run = run_log(sid).filter(|l| !l.is_closed()).map(|l| run_summary(&l));
    Ok((200, json!({"ok": true, "run": run})))
}

/// Result of [`dispatch_next_queued`]. `Ran`: the run, when it started.
pub(crate) enum QueuedRun { NoPermit, Busy, Idle, Ran(Option<Arc<RunLog>>) }

/// The queue dispatcher's slot hand-off: takes a chat permit, claims the session inside the coordinator lock (a
/// console turn that claimed first wins; this re-runs when that turn ends), then runs the next queued item as an
/// interactive desktop turn with origin `queue`. It only talks to the model: no client, nothing sent anywhere.
pub(crate) fn dispatch_next_queued(root: &Path, sid: &str) -> QueuedRun {
    if !chat_queue::next_ready(root, sid) { return QueuedRun::Idle; }
    let Ok(permit) = chat_permits().try_acquire_owned() else { return QueuedRun::NoPermit };
    let Some(claim) = RunCancel::try_claim(sid) else { return QueuedRun::Busy };
    let Some(item) = chat_queue::pop_next(root, sid) else { return QueuedRun::Idle };
    let mut body = json!({"session_id": sid, "message": item.text, "domain": item.domain, "attachment_ids": item.attachment_ids, "channel": "desktop"});
    if let Some(tid) = &item.todo_id { body["todo_id"] = json!(tid); }
    let ticket = ChatTicket::new(&body);
    let mut early_error = None;
    let launch = Launch { origin: "queue".into(), interactive: true, pre_claim: Some(claim), timing: Timing::Queued, ..Default::default() };
    let started = drive(root, &body, &ticket, launch, &mut |ev, pl| if ev == "error" { early_error = Some(pl); });
    drop(permit);
    if started.is_none() {
        events::log_error(root, &format!("Ask Zeno queue: queued message could not start ({}); queue paused", redact(&s(&early_error.unwrap_or_default()["error"]), 160)));
        chat_queue::requeue_failed(root, sid, item);
    }
    QueuedRun::Ran(started)
}

/// Result of a turn the server starts by itself: [`dispatch_followup`], [`dispatch_scheduled`].
pub(crate) enum Dispatched {
    NoPermit,
    /// A turn holds the session (in this process or another): tried again later.
    Busy,
    /// The turn never started (validation failed).
    NotStarted { code: String, error: String },
    /// The turn ran (`log`); `error` when it ended in an error.
    Ran { log: Arc<RunLog>, error: Option<String> },
}

/// Takes a chat permit and the session, then runs the turn.
fn dispatch_turn(root: &Path, sid: &str, body: &Value, launch: Launch) -> Dispatched {
    let Ok(permit) = chat_permits().try_acquire_owned() else { return Dispatched::NoPermit };
    let Some(claim) = RunCancel::try_claim(sid) else { return Dispatched::Busy };
    let ticket = ChatTicket::new(body);
    let mut error = Value::Null;
    let log = drive(root, body, &ticket, Launch { pre_claim: Some(claim), ..launch }, &mut |ev, pl| if ev == "error" { error = pl; });
    drop(permit);
    let text = redact(&s(&error["error"]), 200);
    match log {
        None if error["code"] == "session_busy" => Dispatched::Busy,
        None => Dispatched::NotStarted { code: s(&error["code"]), error: text },
        Some(log) => Dispatched::Ran { error: (log.outcome().terminal.as_deref() != Some("done")).then_some(text), log },
    }
}

/// Runs a report turn (`crate::ask::chat_followup`), like the queue dispatcher: a turn with origin / channel
/// `subagents` that is not interactive (in review mode tool approvals are auto-denied), keeps the owner's chat
/// permission mode, cannot dispatch (but for `turn.crew`), never auto-starts a card, and stores `turn.digest` as a
/// [`ROLE_SUBAGENT_REPORT`] record instead of an owner message. `on_start` runs once the turn has started.
pub(crate) fn dispatch_followup(root: &Path, sid: &str, turn: FollowupTurn, on_start: Box<dyn FnOnce() + Send>) -> Dispatched {
    let body = json!({"session_id": sid, "message": turn.message, "domain": turn.domain, "channel": FOLLOWUP_CHANNEL});
    dispatch_turn(root, sid, &body, Launch { origin: FOLLOWUP_CHANNEL.into(), no_spawn: true, followup: Some(turn), on_start: Some(on_start), ..Default::default() })
}

/// Runs a scheduled task that is due (`crate::ask::scheduled`) as a turn of the owner in the task's own topic: tool
/// approvals wait in the run log, and it may dispatch. `on_start` runs once the turn has started.
pub(crate) fn dispatch_scheduled(root: &Path, turn: ScheduledTurn, on_start: Box<dyn FnOnce() + Send>) -> Dispatched {
    let mut body = turn.engine.as_ref().map_or_else(|| json!({"engine": "default"}), |pref| json!(pref));
    for (k, v) in [("session_id", &turn.session_id), ("message", &turn.prompt), ("domain", &turn.domain)] { body[k] = json!(v); }
    body["channel"] = json!(SCHEDULE_CHANNEL);
    dispatch_turn(root, &turn.session_id, &body, Launch { origin: SCHEDULE_CHANNEL.into(), interactive: true, timing: Timing::Scheduled(turn.title), on_start: Some(on_start), ..Default::default() })
}

/// Message + background of a hand-off: ONLY the owner's request this turn (text + delivered steers) and the step log.
/// No other conversation content.
fn handoff_brief(loc: Locale, request: &str, steers: &[String], steps: &[Step]) -> (String, String) {
    let (t, tr) = (|key: &str| prompts::text(loc, key), |key: &str, args: &[(&str, &str)]| prompts::tr(loc, key, args));
    let mut req = vec![request.trim().to_string()];
    req.extend(steers.iter().map(|s| tr("chat.handoff.steer", &[("text", s.trim())])));
    req.retain(|r| !r.is_empty());
    if req.is_empty() { req.push(t("chat.handoff.no_text").to_string()); }
    let shown = if steps.len() > HANDOFF_STEP_LINES { &steps[steps.len() - (HANDOFF_STEP_LINES - 1)..] } else { steps };
    let mut lines = vec![];
    if shown.len() < steps.len() { lines.push(tr("chat.handoff.omitted", &[("n", &(steps.len() - shown.len()).to_string())])); }
    lines.extend(shown.iter().map(|st| {
        let summary = if st.summary.trim().is_empty() { t("chat.handoff.no_summary") } else { st.summary.as_str() };
        tr("chat.handoff.step", &[("name", &crate::base::untrusted::line(&st.name, 60)), ("summary", &crate::base::untrusted::line(summary, 160))])
    }));
    let steps_text = if lines.is_empty() { t("chat.handoff.no_steps").trim_end().to_string() } else { lines.join("\n") };
    let steps_block = tr("session.bg.steps", &[("n", &steps.len().to_string()), ("steps", &steps_text)]);
    (req.join("\n"), format!("{steps_block}{}", t("chat.handoff.note")))
}

/// `POST /api/chat/handoff_session {session_id}`: "move to the background". Dispatches the running turn's request to
/// its to-do, or to a new child topic, and stops the reply like a "replace" (the queue is not paused). The owner's
/// click is the authorisation; the result is reported in this conversation.
pub fn handoff_session(root: &Path, body: &Value) -> Result<Http> {
    let sid = s(&body["session_id"]).trim().to_string();
    if !valid_session_id(&sid) { return Ok(crate::base::http::error_tr(root, 400, "invalid_session_id", &[])); }
    let no_run = || Ok((409, json!({"ok": false, "code": "no_active_run", "error": "当前没有进行中的回复"})));
    let (Some(flags), Some(log)) = with_coord(|c| (c.active.get(&sid).cloned(), c.logs.get(&sid).cloned())) else { return no_run() };
    // A report turn is Zeno's own text: there is no request of the owner to move.
    if flags.cancel.load(Ordering::Relaxed) || log.is_closed() || log.user["role"] == ROLE_SUBAGENT_REPORT { return no_run(); }
    let turn = crate::data::chat_turns::TurnBinding {
        session_id: sid.clone(), run_id: log.run_id.clone(), domain: log.domain.clone(), todo_id: log.todo_id.clone(), origin: "handoff".into(), crew: None,
    };
    if let Some(why) = crate::work::dispatch::hand_off_refusal(root, &turn) { return Ok(crate::base::http::error_code(409, "dispatch_refused", why)); }
    let steers: Vec<String> = { let slot = flags.steer(); log.outcome().delivered_steers.iter().filter_map(|id| slot.accepted.get(id).cloned()).collect() };
    let (message, steps) = handoff_brief(crate::base::runtime::locale(root), &s(&log.user["text"]), &steers, &log.steps());
    let attachments: Vec<String> = log.user["attachments"].as_array().into_iter().flatten().map(|a| s(&a["id"])).collect();
    let mut slot = flags.handoff();
    if slot.sealed || slot.sent.is_some() { return no_run(); }
    let sent = match crate::work::dispatch::hand_off(root, crate::work::dispatch::HandOff { turn: &turn, message: &message, context: vec![steps], attachments: &attachments }) {
        Ok(d) => d,
        Err(e) => return Ok(crate::base::http::error_code(409, "dispatch_refused", redact(&e, 200))),
    };
    let item = SpawnItem { state: String::new(), ..crate::work::dispatch::views::spawn_item(root, &sent) };
    slot.sent = Some(item.clone());
    drop(slot);
    flags.steer().approval_locked = true;
    log.set_cancel_reason(Some("replace"));
    flags.cancel.store(true, Ordering::Relaxed);
    record_chat_action(root, &sid, &item.domain, item.todo_id.as_deref().unwrap_or(""), &item.title, "session_handoff", "ask_zeno");
    Ok((200, json!({"ok": true, "dispatch": crate::work::dispatch::views::dispatch_view(&sent)})))
}

#[cfg(test)]
pub(crate) fn test_claim(session_id: &str) -> RunCancel { RunCancel::try_claim(session_id).expect("session already claimed") }
#[cfg(test)]
pub(crate) fn write_test_session(root: &Path, id: &str, domain: &str) {
    let now = iso_now();
    let sess = ChatSession { id: id.into(), domain: domain.into(), title: "t".into(), created_at: now.clone(), updated_at: now, ..Default::default() };
    store_chat::replace(root, &sess);
}
