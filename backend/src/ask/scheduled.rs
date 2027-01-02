//! Carries out the scheduled tasks (`crate::data::scheduled_tasks`) in zeno-server: every 15 s the tasks that are due run
//! as turns of the owner, each in the topic of its own. A time that passed while the computer slept or Zeno was closed
//! runs once when it is back, however many were missed.
//!
//! A task counts as run only once its turn has started. While its topic is busy or no chat slot is free nothing is
//! recorded and the next tick tries again; a turn that cannot start at all has failed and waits for the next planned
//! time, so that it is not tried over and over.
use crate::{
    ask::{chat::{self, Dispatched}, chat_followup},
    base::{events, http::Http, i18n, runtime, util::Result},
    data::{
        attention::{self, Event}, chat_log, chat_runs, records::chat::ScheduledTurn,
        scheduled_tasks::{self as store, RunState, ScheduledTask},
    },
    work::scheduled::{self, InFlight},
};
use chrono::{DateTime, FixedOffset, Utc};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};

const TICK: Duration = Duration::from_secs(15);

type Planned = HashMap<(PathBuf, String), DateTime<FixedOffset>>;
/// The planned time each task was last dealt with. Normally the file says so; when it cannot be written, or was read a
/// moment too early, this keeps a task from running twice for the same time.
static SETTLED: LazyLock<Mutex<Planned>> = LazyLock::new(Default::default);

/// A run of `task`: planned for a time, or started by the owner (`planned`: `None`).
struct Run { root: PathBuf, task: ScheduledTask, planned: Option<DateTime<FixedOffset>>, now: DateTime<Utc> }

/// Settles what the last process left, then starts the thread (zeno-server startup, before it takes requests).
pub fn start(root: PathBuf) {
    if let Err(e) = store::fail_interrupted(&root, &i18n::t(&root, "schedule.interrupted", &[])) { log_error(&root, &e); }
    std::thread::spawn(move || {
        let mut said = String::new();
        loop {
            std::thread::sleep(TICK);
            if runtime::cancelled() { break; }
            let problem = match std::panic::catch_unwind(|| tick_at(&root, Utc::now())) {
                Ok(done) => done.err().unwrap_or_default(),
                Err(_) => "tick panicked".into(),
            };
            // A file that stays unreadable is reported once.
            if !problem.is_empty() && problem != said { log_error(&root, &problem); }
            said = problem;
        }
    });
}

fn log_error(root: &Path, e: &str) { events::log_error(root, &format!("Scheduled tasks: {}", events::redact(e, 200))); }

/// Starts what is due at `now`.
pub(crate) fn tick_at(root: &Path, now: DateTime<Utc>) -> Result<()> {
    for task in store::list(root)?.into_iter().filter(|t| t.due(now)) {
        let (key, planned) = ((root.to_path_buf(), task.id.clone()), task.next_at);
        let Some(mark) = InFlight::claim(root, &task.id) else { continue };
        if SETTLED.lock().unwrap_or_else(|e| e.into_inner()).get(&key) == planned.as_ref() { continue; }
        launch(Run { root: key.0, task, planned, now }, mark);
    }
    Ok(())
}

/// Carries the run out on a thread of its own (synchronous in tests).
fn launch(run: Run, mark: InFlight) {
    let go = move || {
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| carry_out(&run)))
            .unwrap_or_else(|_| Some((RunState::Failed, Some(i18n::t(&run.root, "schedule.crashed", &[])))));
        let Some((state, error)) = ended else { return };
        let Run { root, task, planned, now } = run;
        if let Some(e) = &error { events::log_error(&root, &format!("Scheduled task {} failed: {e}", task.id)); }
        if let Some(at) = planned { SETTLED.lock().unwrap_or_else(|e| e.into_inner()).insert((root.clone(), task.id.clone()), at); }
        if let Err(e) = store::run_ended(&root, &task.id, planned, now, state, error) { log_error(&root, &e); }
        drop(mark);
        if state == RunState::Stopped || cfg!(test) { return; }
        if chat_log::session_exists(&root, &task.session_id) { attention::emit(&root, Event::new("chat_reply", &task.domain, &task.session_id).in_session(&task.session_id)); }
        let key = if state == RunState::Done { "schedule.done" } else { "schedule.failed" };
        events::notify(&root, &i18n::t(&root, key, &[]), "Zeno", &task.title);
    };
    if cfg!(test) { go(); } else { std::thread::spawn(go); }
}

/// The turn, and how it ended. `None`: there is nothing to record (not started yet, or Zeno is quitting: the next start
/// settles that).
fn carry_out(run: &Run) -> Option<(RunState, Option<String>)> {
    let Run { root, task, planned, now } = run;
    let mut engine = task.engine.clone();
    loop {
        let (r, id, planned, now) = (root.clone(), task.id.clone(), *planned, *now);
        let on_start = move || {
            if let Err(e) = store::run_started(&r, &id, planned, now) { log_error(&r, &e); }
        };
        let turn = ScheduledTurn { session_id: task.session_id.clone(), domain: task.domain.clone(), title: task.title.clone(), prompt: task.prompt.clone(), engine: engine.take() };
        let chosen = turn.engine.is_some();
        match chat::dispatch_scheduled(root, turn, Box::new(on_start)) {
            Dispatched::NoPermit | Dispatched::Busy => return None,
            // The engine is gone or has changed its models: better the default one than no result.
            Dispatched::NotStarted { code, error } if chosen && code == "invalid_engine" => events::log_warn(root, &format!("Scheduled task {}: {error}; using the default engine", task.id)),
            Dispatched::NotStarted { error, .. } => return Some((RunState::Failed, Some(error))),
            Dispatched::Ran { log, error } => {
                let stopped = log.outcome().cancelled;
                if stopped && runtime::cancelled() { return None; }
                chat_followup::turn_ended(root, &log);
                return Some(match error { Some(e) => (RunState::Failed, Some(e)), None if stopped => (RunState::Stopped, None), None => (RunState::Done, None) });
            }
        }
    }
}

/// `POST /api/scheduled-tasks/run {id}` → `{ok, task}`: runs it now, switched off or not, and leaves its next time alone.
pub fn run_api(root: &Path, body: &Value) -> Result<Http> {
    let task = match scheduled::find(root, body) { Ok(t) => t, Err(e) => return Ok(e) };
    let busy = |key: &str| (409, json!({"ok": false, "code": "busy", "error": i18n::t(root, key, &[])}));
    if chat_runs::session_running(&task.session_id) { return Ok(busy("schedule.busy")); }
    if chat::chat_permits().available_permits() == 0 { return Ok(busy("err.chat_busy")); }
    let Some(mark) = InFlight::claim(root, &task.id) else { return Ok(busy("schedule.busy")) };
    launch(Run { root: root.to_path_buf(), task: task.clone(), planned: None, now: Utc::now() }, mark);
    // As it is now: on its way, or over already.
    Ok(scheduled::find(root, body).map_or_else(|e| e, |t| scheduled::answer(root, &t)))
}

#[cfg(test)]
mod tests;
