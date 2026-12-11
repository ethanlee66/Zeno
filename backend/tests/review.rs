use chrono::{Duration, Local};
use serde_json::{Value, json};
use zeno::{api::Api, store::Operation, util};

fn setup() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [
        {"id": "work", "aliases": ["office"], "isolation": "strict"}, {"id": "home", "is_default": true}
    ]})).unwrap();
    util::write_json(&root.path().join("config/events.json"), &json!({"triage_prescreen": {"self_aliases": ["alice"]}})).unwrap();
    let now = Local::now();
    let rows: Vec<_> = [
        ("wx3:1", "work", 60, "@alice old question"),
        ("wx3:2", "work", 50, "@alice already handled"),
        ("wx3:3", "work", 40, "@alice new question"),
        ("wx3:4", "work", 30, "502 please check"),
        ("wx3:5", "home", 20, "@alice private question"),
        ("wx3:6", "missing", 10, "@alice unknown domain"),
    ].into_iter().map(|(id, domain, mins, content)| json!({
        "id": id, "domain": domain, "timestamp": (now - Duration::minutes(mins)).to_rfc3339(),
        "chat_name": "Project", "chat_username": "group@chatroom", "chat_type": "group", "direction": "in", "content": content
    })).collect();
    util::append_jsonl(&root.path().join(format!("inbox/wechat/processed-{}.jsonl", now.format("%Y-%m-%d"))), &rows).unwrap();
    root
}

#[test]
fn review_hides_handled_history_and_feedback_is_isolated_and_idempotent() {
    let root = setup();
    let mut api = Api::new(root.path());
    let added = api.from_message(&json!({"domain": "office", "message_id": "wx3:2", "content": "handled"})).unwrap();
    assert_eq!(added["ok"], true);
    assert_eq!(api.todos.update("work", added["id"].as_str().unwrap(), &json!({"done": true})).unwrap()["ok"], true);
    let now = Local::now().fixed_offset();
    let (status, review) = api.review("office", 24, now).unwrap();
    assert_eq!((status, &review["domain"], &review["total_messages"], &review["groups"][0]["messages"][0]["id"], &review["unflagged_count"]), (200, &json!("work"), &json!(1), &json!("wx3:3"), &json!(1)));
    for (id, code) in [("wx3:5", 403), ("wx3:6", 404), ("missing", 404)] {
        let fb = api.feedback(&json!({"domain": "work", "id": id, "verdict": "important"})).unwrap();
        assert_eq!(fb.0, code);
        assert!(!fb.1.to_string().contains("private question"));
    }
    assert!(!root.path().join("state/filter_feedback.jsonl").exists());
    for already_exists in [false, true] {
        let (st, fb) = api.feedback(&json!({"domain": "office", "id": "wx3:3", "verdict": "important"})).unwrap();
        assert_eq!((st, &fb["already_exists"]), (200, &json!(already_exists)));
    }
    assert_eq!(api.todos.list("work", true).unwrap().len(), 2);
    assert!(api.todos.list("home", true).unwrap().is_empty());
    assert_eq!(api.review("work", 24, now).unwrap().1["total_messages"], 0);
    assert_eq!(api.review("all", 24, now).unwrap().0, 400);
}

#[test]
fn rule_and_file_changes_invalidate_warm_queries_without_cross_domain_leaks() {
    let root = setup();
    let mut api = Api::new(root.path());
    let now = Local::now().fixed_offset();
    let lookup = |api: &mut Api, domain: &str| api.query(7, Operation::Lookup { domain: domain.into(), id: "wx3:3".into() }, now).unwrap();
    assert_eq!((&lookup(&mut api, "work")["status"], &lookup(&mut api, "home")["status"]), (&json!("ok"), &json!("domain_mismatch")));
    util::write_json(&root.path().join("inbox/wechat/buckets.json"), &json!({"buckets": {"Home": {"domain": "home", "chat_keywords": ["Project"]}}})).unwrap();
    assert_eq!((&lookup(&mut api, "work")["status"], &lookup(&mut api, "home")["status"]), (&json!("domain_mismatch"), &json!("ok")));
    util::atomic_write(&root.path().join(format!("inbox/wechat/processed-{}.jsonl", now.format("%Y-%m-%d"))), b"").unwrap();
    assert_eq!(lookup(&mut api, "home")["status"], "not_found");
    let bad: Value = json!({"domain": "home", "id": "wx3:3", "verdict": "unsupported"});
    assert_eq!(api.feedback(&bad).unwrap().0, 400);
}
