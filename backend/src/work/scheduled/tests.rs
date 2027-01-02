use super::*;
use crate::{base::testkit::root_with_domains, data::{chat_turns::TurnBinding, session_store::seed_chat}};

fn root() -> tempfile::TempDir {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "aliases": ["job"]}, {"id": "side", "label": "Side", "is_default": true}]));
    util::write_json(&tmp.path().join("config/runtime.json"), &json!({"home_timezone": "+08:00"})).unwrap();
    tmp
}
fn at(raw: &str) -> DateTime<Utc> { DateTime::parse_from_rfc3339(raw).unwrap().to_utc() }
fn next(t: &ScheduledTask) -> Option<String> { t.next_at.map(|at| at.to_rfc3339()) }
const MORNING: &str = "2027-01-04T08:00:00+08:00";

#[test]
fn a_task_is_checked_and_completed_when_it_is_saved() {
    let tmp = root();
    let r = tmp.path();
    let daily = json!({"kind": "weekly", "days": [1, 2, 3, 4, 5, 6, 7], "time": "09:00"});
    let t = save(r, &json!({"prompt": "  Sum up the news\nwith links ", "domain": "job", "repeat": daily}), at(MORNING)).unwrap();
    assert_eq!((t.title.as_str(), t.domain.as_str(), t.enabled, next(&t).as_deref()), ("Sum up the news", "work", true, Some("2027-01-04T09:00:00+08:00")));
    assert!(t.id.len() == 15 && t.session_id.len() == 14 && t.id[3..] != t.session_id[2..]);
    assert_eq!(save(r, &json!({"prompt": "x", "repeat": daily}), at(MORNING)).unwrap().domain, "all");
    for (body, code) in [
        (json!({"prompt": " ", "repeat": daily}), "schedule_prompt"), (json!({"prompt": "x".repeat(PROMPT_MAX_CHARS + 1), "repeat": daily}), "schedule_prompt"),
        (json!({"prompt": "x", "title": "t".repeat(TITLE_MAX_CHARS + 1), "repeat": daily}), "schedule_title"), (json!({"prompt": "x", "domain": "nope", "repeat": daily}), "invalid_domain"),
        (json!({"prompt": "x"}), "schedule_repeat"), (json!({"prompt": "x", "repeat": {"kind": "interval", "minutes": 1}}), "schedule_repeat"),
        (json!({"prompt": "x", "repeat": daily, "engine": {"engine": "other"}}), "schedule_engine"),
        (json!({"prompt": "x", "repeat": {"kind": "once", "at": "2027-01-04T08:00"}}), "schedule_past"), (json!({"id": "st_none", "prompt": "x", "repeat": daily}), "not_found"),
    ] {
        let (status, doc) = save(r, &body, at(MORNING)).unwrap_err();
        assert!(doc["code"] == code && status == if code == "not_found" { 404 } else { 400 } && !s(&doc["error"]).contains("schedule"), "{doc}");
    }
    assert_eq!(store::list(r).unwrap().len(), 2);
}

#[test]
fn a_change_keeps_the_rest_and_the_next_time_unless_the_time_changed() {
    let tmp = root();
    let r = tmp.path();
    let t = save(r, &json!({"title": "News", "prompt": "a", "domain": "work", "repeat": {"kind": "interval", "minutes": 60}, "engine": {"engine": "local_cli", "provider": "claude"}}), at(MORNING)).unwrap();
    let change = |body: Value, now: &str| { let mut b = body; b["id"] = json!(t.id); save(r, &b, at(now)) };
    let later = "2027-01-04T08:30:00+08:00";
    let edited = change(json!({"prompt": "b"}), later).unwrap();
    assert_eq!((edited.prompt.as_str(), edited.title.as_str(), edited.next_at, edited.engine.clone(), &edited.session_id), ("b", "News", t.next_at, t.engine.clone(), &t.session_id));
    assert!(change(json!({"engine": null}), later).unwrap().engine.is_none());
    assert_eq!(next(&change(json!({"enabled": false}), later).unwrap()), None);
    assert_eq!(next(&change(json!({"repeat": {"kind": "once", "at": "2027-01-04T09:00"}}), later).unwrap()), None, "still switched off");
    assert_eq!(change(json!({"enabled": true}), "2027-01-04T09:00:00+08:00").unwrap_err().1["code"], "schedule_past");
    assert_eq!(next(&change(json!({"enabled": true}), later).unwrap()).as_deref(), Some("2027-01-04T09:00:00+08:00"));
    // The workspace may change until there is a conversation, or a run that is about to store one.
    let run = InFlight::claim(r, &t.id).unwrap();
    assert_eq!(change(json!({"domain": "side"}), later).unwrap_err().1["code"], "schedule_domain_fixed");
    drop(run);
    assert_eq!(change(json!({"domain": "side"}), later).unwrap().domain, "side");
    seed_chat(r, json!({"id": t.session_id, "domain": "side", "messages": []}));
    assert_eq!(change(json!({"domain": "work"}), later).unwrap_err().1["code"], "schedule_domain_fixed");
    assert!(change(json!({"domain": "side", "title": "Evening news"}), later).is_ok());
    let (_, doc) = list_api(r).unwrap();
    assert!(doc["tasks"][0]["has_topic"] == true && doc["tasks"][0]["running"] == false && doc["tasks"][0]["next_at"] == "2027-01-04T09:00:00+08:00", "{doc}");
    assert_eq!((delete_api(r, &json!({"id": t.id})).unwrap().0, delete_api(r, &json!({"id": t.id})).unwrap().0), (200, 404));
}

#[test]
fn the_tool_serves_registered_turns_and_a_scheduled_run_only_looks() {
    let tmp = root();
    let r = tmp.path();
    let turn = |sid: &str, origin: &str| chat_turns::register(TurnBinding { session_id: sid.into(), run_id: "r1".into(), domain: "work".into(), todo_id: None, origin: origin.into(), crew: None }, None);
    let create = json!({"action": "create", "id": "st_mine", "prompt": "Check the build", "repeat": {"kind": "interval", "minutes": 60}});
    assert_eq!(run_tool(r, "forged", &create)["code"], "unknown_run");
    let owner = turn("s_sched_tool1", "console");
    let made = run_tool(r, &owner.nonce, &create);
    assert!(made["ok"] == true && made["task"]["title"] == "Check the build" && store::list(r).unwrap()[0].domain == "work", "{made}");
    let id = made["task"]["id"].clone();
    assert_eq!(run_tool(r, &owner.nonce, &json!({"action": "update", "prompt": "x"}))["code"], "not_found");
    assert_eq!(run_tool(r, &owner.nonce, &json!({"action": "update", "id": id, "enabled": false}))["task"]["next_at"], Value::Null);
    assert_eq!(run_tool(r, &owner.nonce, &json!({"action": "pause"}))["code"], "invalid_action");

    let run = turn("s_sched_tool2", SCHEDULE_CHANNEL);
    for action in ["create", "update", "delete"] {
        let mut args = create.clone();
        (args["action"], args["id"]) = (json!(action), id.clone());
        assert_eq!(run_tool(r, &run.nonce, &args)["code"], "list_only", "{action}");
    }
    let seen = tool_api(r, &json!({"nonce": run.nonce, "action": "list"})).unwrap();
    assert!(seen.0 == 200 && seen.1["tasks"][0]["id"] == id && seen.1["now"].is_string(), "{seen:?}");
    let lead_report = chat_turns::register(TurnBinding {
        session_id: "s_sched_tool3".into(), run_id: "r1".into(), domain: "work".into(), todo_id: None, origin: crate::data::records::chat::FOLLOWUP_CHANNEL.into(),
        crew: Some(crate::data::records::crew::CrewTurn { crew_id: "c1".into(), job_id: Some("j1".into()), auto: true, ..Default::default() }),
    }, None);
    assert_eq!(run_tool(r, &lead_report.nonce, &json!({"action": "list"}))["code"], "unknown_run");
    assert_eq!(run_tool(r, &owner.nonce, &json!({"action": "delete", "id": id}))["ok"], true);
    assert!(store::list(r).unwrap().is_empty());
}
