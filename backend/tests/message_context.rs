use chrono::{Duration, Local};
use serde_json::json;
use zeno::{context::Context, util};

fn setup() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [
        {"id": "work", "aliases": ["office"], "isolation": "strict"}, {"id": "home", "is_default": true}
    ]})).unwrap();
    let now = Local::now();
    let rows: Vec<_> = [
        ("wx3:3", "work", 40, "new question"),
        ("wx3:5", "home", 20, "private question"),
    ].into_iter().map(|(id, domain, mins, content)| json!({
        "id": id, "domain": domain, "timestamp": (now - Duration::minutes(mins)).to_rfc3339(),
        "chat_name": "Project", "chat_username": "group@chatroom", "chat_type": "group", "direction": "in", "content": content
    })).collect();
    util::append_jsonl(&root.path().join(format!("inbox/wechat/processed-{}.jsonl", now.format("%Y-%m-%d"))), &rows).unwrap();
    root
}

#[test]
fn rule_and_file_changes_invalidate_warm_queries_without_cross_domain_leaks() {
    let root = setup();
    let mut ctx = Context::new(root.path());
    let day = Local::now().format("%Y-%m-%d").to_string();
    let lookup = |ctx: &mut Context, domain: &str| ctx.query(day.clone(), domain, "wx3:3").unwrap().0;
    assert_eq!((lookup(&mut ctx, "work"), lookup(&mut ctx, "home")), (200, 403));
    util::write_json(&root.path().join("inbox/wechat/buckets.json"), &json!({"buckets": {"Home": {"domain": "home", "chat_keywords": ["Project"]}}})).unwrap();
    assert_eq!((lookup(&mut ctx, "work"), lookup(&mut ctx, "home")), (403, 200));
    util::atomic_write(&root.path().join(format!("inbox/wechat/processed-{day}.jsonl")), b"").unwrap();
    assert_eq!(lookup(&mut ctx, "home"), 404);
}
