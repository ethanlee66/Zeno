use super::*;
use crate::{
    base::{testkit::{root_with_domains, write_exec_script}, util},
    data::{records::chat::{ChatSession, EnginePref, NativeHandle, NativeResumeContext, SCHEDULE_CHANNEL}, scheduled_tasks::{LastRun, Repeat}, session_store::chat as store_chat},
};

const DAILY: &str = "09:00";

/// A chat engine that logs each prompt to `prompts.log` and answers, or fails while there is a file `broken`.
fn root() -> tempfile::TempDir {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work"}, {"id": "side", "label": "Side", "is_default": true}]));
    let r = tmp.path();
    let delta = json!({"event": "step_update", "step_update": {"step_index": 9, "state": "DONE", "step_type": "agent_response", "text_delta": "Nothing new."}});
    let result = json!({"event": "result", "result": {"status": "SUCCESS", "response": "Nothing new.", "conversation_id": "conv-1"}});
    let fake = write_exec_script(r, "agy.sh", &format!("#!/bin/sh\nIFS= read -r line\nprintf '%s\\n' \"$line\" \"$@\" >> '{0}/prompts.log'\nif [ -f '{0}/broken' ]; then exit 3; fi\nprintf '%s\\n' '{delta}' '{result}'\n", r.display()));
    util::write_json(&r.join("config/brain.json"), &json!({"mode": "local_cli", "provider": "agy", "binary": fake})).unwrap();
    util::write_json(&r.join("config/runtime.json"), &json!({"home_timezone": "+08:00"})).unwrap();
    tmp
}
fn at(raw: &str) -> DateTime<Utc> { DateTime::parse_from_rfc3339(raw).unwrap().to_utc() }
/// A task due on 2027-01-04 at 09:00, every day after that.
fn task(r: &Path, sid: &str, edit: impl FnOnce(&mut ScheduledTask)) -> String {
    let mut t = ScheduledTask {
        id: format!("st_{sid}"), title: "Morning news".into(), prompt: "Sum up the news".into(), domain: "work".into(),
        repeat: Repeat::Weekly { days: (1..=7).collect(), time: DAILY.into() }, engine: None, enabled: true, session_id: sid.into(),
        next_at: DateTime::parse_from_rfc3339("2027-01-04T09:00:00+08:00").ok(), last_run: None, created_at: util::iso_now(), updated_at: util::iso_now(),
    };
    edit(&mut t);
    let id = t.id.clone();
    store::update(r, |tasks| tasks.push(t)).unwrap();
    id
}
fn read(r: &Path, id: &str) -> ScheduledTask { store::list(r).unwrap().into_iter().find(|t| t.id == id).unwrap() }
fn next(t: &ScheduledTask) -> Option<String> { t.next_at.map(|at| at.to_rfc3339()) }
fn state(t: &ScheduledTask) -> Option<RunState> { t.last_run.as_ref().map(|r| r.state) }
fn topic(r: &Path, sid: &str) -> Option<ChatSession> { store_chat::load(r, sid).unwrap() }
fn prompts(r: &Path) -> String { std::fs::read_to_string(r.join("prompts.log")).unwrap_or_default() }

#[test]
fn a_missed_time_runs_once_in_the_topic_of_the_task() {
    let tmp = root();
    let r = tmp.path();
    let id = task(r, "s_sched0001", |_| {});
    tick_at(r, at("2027-01-04T08:59:59+08:00")).unwrap();
    assert!(read(r, &id).last_run.is_none() && prompts(r).is_empty());
    let back = at("2027-01-07T12:00:00+08:00");
    tick_at(r, back).unwrap();
    tick_at(r, back).unwrap();
    let t = read(r, &id);
    assert_eq!((state(&t), next(&t).as_deref(), t.enabled), (Some(RunState::Done), Some("2027-01-08T09:00:00+08:00"), true));
    assert!(t.last_run.as_ref().is_some_and(|l| l.finished_at.is_some() && l.error.is_none()));
    let sess = topic(r, "s_sched0001").unwrap();
    assert_eq!((sess.title.as_str(), sess.domain.as_str(), sess.messages.len()), ("Morning news", "work", 2));
    assert_eq!((sess.messages[0].content.as_str(), sess.messages[0].channel.as_deref()), ("Sum up the news", Some(SCHEDULE_CHANNEL)));
    assert!(prompts(r).contains("「Morning news」") && prompts(r).contains("Sum up the news"), "{}", prompts(r));
    // Only what the owner wrote can be edited.
    let (_, doc) = chat::get_session(r, "s_sched0001").unwrap();
    assert!(doc["session"]["messages"][0]["editable"].is_null(), "{doc}");

    // Deleting the topic leaves the task; its next run starts the topic again.
    assert_eq!(chat::delete_session(r, &json!({"id": "s_sched0001"})).unwrap().0, 200);
    tick_at(r, at("2027-01-08T09:00:05+08:00")).unwrap();
    assert!(topic(r, "s_sched0001").is_some_and(|s| s.messages.len() == 2) && state(&read(r, &id)) == Some(RunState::Done));
}

#[test]
fn every_run_starts_its_own_engine_conversation() {
    let tmp = root();
    let r = tmp.path();
    task(r, "s_sched0002", |_| {});
    tick_at(r, at("2027-01-04T09:00:05+08:00")).unwrap();
    // What the owner's next message would go on with.
    let mut sess = topic(r, "s_sched0002").unwrap();
    NativeHandle { provider: "agy".into(), session_id: "conv-old".into(), context: Some(NativeResumeContext { rules: crate::data::records::chat::RULES_REV, ..Default::default() }) }.store_in(&mut sess);
    store_chat::replace(r, &sess);
    std::fs::remove_file(r.join("prompts.log")).unwrap();
    tick_at(r, at("2027-01-05T09:00:05+08:00")).unwrap();
    assert!(!prompts(r).contains("conv-old") && prompts(r).contains("Nothing new."), "not resumed, but told of the run before: {}", prompts(r));
    assert_ne!(topic(r, "s_sched0002").unwrap().native_session_id.as_deref(), Some("conv-old"));
    assert_eq!(topic(r, "s_sched0002").unwrap().messages.len(), 4);
}

#[test]
fn a_busy_topic_keeps_the_task_due() {
    let tmp = root();
    let r = tmp.path();
    let id = task(r, "s_sched0003", |_| {});
    let now = at("2027-01-04T09:00:05+08:00");
    let claim = chat::test_claim("s_sched0003");
    tick_at(r, now).unwrap();
    assert!(read(r, &id).last_run.is_none() && read(r, &id).due(now));
    assert_eq!(run_api(r, &json!({"id": id})).unwrap().1["code"], "busy");
    drop(claim);
    let mark = InFlight::claim(r, &id).unwrap();
    tick_at(r, now).unwrap();
    assert!(read(r, &id).due(now) && run_api(r, &json!({"id": id})).unwrap().0 == 409);
    drop(mark);
    tick_at(r, now).unwrap();
    assert_eq!(state(&read(r, &id)), Some(RunState::Done));
}

#[test]
fn a_failure_is_recorded_and_waits_for_the_next_time() {
    let tmp = root();
    let r = tmp.path();
    let now = at("2027-01-04T09:00:05+08:00");
    // The turn cannot start: the workspace is gone.
    let lost = task(r, "s_sched0004", |t| t.domain = "gone".into());
    // It starts, and the engine fails.
    let failing = task(r, "s_sched0005", |_| {});
    std::fs::write(r.join("broken"), "").unwrap();
    tick_at(r, now).unwrap();
    for id in [&lost, &failing] {
        let t = read(r, id);
        assert_eq!((state(&t), next(&t).as_deref()), (Some(RunState::Failed), Some("2027-01-05T09:00:00+08:00")), "{id}");
        assert!(t.last_run.unwrap().error.is_some_and(|e| !e.is_empty()));
    }
    std::fs::remove_file(r.join("broken")).unwrap();
    // An engine that is not available any more: the default one answers.
    let old = task(r, "s_sched0006", |t| t.engine = Some(EnginePref { engine: "fast_brain".into(), ..Default::default() }));
    tick_at(r, now).unwrap();
    assert_eq!(state(&read(r, &old)), Some(RunState::Done));
    assert!(topic(r, "s_sched0006").unwrap().engine_pref.is_none());
}

#[test]
fn a_single_run_switches_itself_off_and_a_manual_one_changes_no_time() {
    let tmp = root();
    let r = tmp.path();
    let id = task(r, "s_sched0007", |t| t.repeat = Repeat::Once { at: "2027-01-04T09:00".into() });
    let (code, doc) = run_api(r, &json!({"id": id})).unwrap();
    assert!(code == 200 && doc["task"]["last_run"]["state"] == "done" && doc["task"]["next_at"] == "2027-01-04T09:00:00+08:00" && doc["task"]["has_topic"] == true, "{doc}");
    tick_at(r, at("2027-01-04T09:00:05+08:00")).unwrap();
    let t = read(r, &id);
    assert_eq!((t.enabled, t.next_at, state(&t)), (false, None, Some(RunState::Done)));
    assert_eq!(run_api(r, &json!({"id": id})).unwrap().0, 200, "also when it is switched off");
    assert_eq!(topic(r, "s_sched0007").unwrap().messages.len(), 6);
    assert_eq!(run_api(r, &json!({"id": "st_none"})).unwrap().1["code"], "not_found");
}

#[test]
fn a_run_only_writes_its_own_fields_and_never_brings_a_task_back() {
    let tmp = root();
    let r = tmp.path();
    let planned = DateTime::parse_from_rfc3339("2027-01-04T09:00:00+08:00").unwrap();
    let now = at("2027-01-04T09:00:05+08:00");
    let id = task(r, "s_sched0008", |_| {});
    store::run_started(r, &id, Some(planned), now).unwrap();
    // Edited meanwhile: new text, new time.
    let moved = DateTime::parse_from_rfc3339("2027-02-01T10:00:00+08:00").unwrap();
    store::update(r, |tasks| { tasks[0].prompt = "Other".into(); tasks[0].next_at = Some(moved); }).unwrap();
    store::run_ended(r, &id, Some(planned), now, RunState::Stopped, None).unwrap();
    let t = read(r, &id);
    assert_eq!((t.prompt.as_str(), t.next_at, state(&t)), ("Other", Some(moved), Some(RunState::Stopped)));
    store::update(r, |tasks| tasks.clear()).unwrap();
    store::run_ended(r, &id, None, now, RunState::Done, None).unwrap();
    assert!(store::list(r).unwrap().is_empty());
}

#[test]
fn a_restart_ends_the_runs_it_cut_off() {
    let tmp = root();
    let r = tmp.path();
    let run = |state| Some(LastRun { started_at: util::iso_now(), state, ..Default::default() });
    let (cut, done) = (task(r, "s_sched0009", |t| t.last_run = run(RunState::Running)), task(r, "s_sched0010", |t| t.last_run = run(RunState::Done)));
    store::fail_interrupted(r, "cut off").unwrap();
    let last = read(r, &cut).last_run.unwrap();
    assert!(last.state == RunState::Failed && last.error.as_deref() == Some("cut off") && last.finished_at.is_some());
    assert_eq!(state(&read(r, &done)), Some(RunState::Done));
}
