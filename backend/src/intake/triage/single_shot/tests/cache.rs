use super::*;

#[test]
fn resumed_triage_sends_new_memory_once_and_restarts_after_revocation() {
    let tmp = setup_domains(json!([{"id":"work","label":"Work"},{"id":"personal","label":"Personal","is_default":true}]));
    let r = tmp.path();
    let (bin, log) = agy_replying(r, &json!({"summary":"ok"}));
    let cfg = agy_cfg(&bin);
    let file = r.join(crate::knowledge::memory::target_rel(r, "domain_memory", "work").unwrap());
    let rule = "- 发版先走评审 `kind:rule`\n";
    let first = "- 甲方联系人是小林 `mem:0000aaaa` `kind:person`\n";
    let second = "- 乙方负责人是小李 `mem:0000bbbb` `kind:person`\n";
    util::atomic_write(&file, format!("{rule}{first}{second}").as_bytes()).unwrap();
    let run = |id: &str, content: &str| {
        util::atomic_write(&log, b"").unwrap();
        util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", date())), &[
            json!({"id":format!("wx3:{id}"), "domain":"work", "chat_name":"研发群", "sender":"小张",
                "at_me":true, "timestamp":util::iso_now(), "content":content}),
        ]).unwrap();
        let out = run_domain_triage(r, &cfg, "work", "prescreen_guard", &json!({}), id).unwrap();
        assert!(out.ok, "{:?}", out.error);
        let text = s(&util::jsonl(&log)[0]["message"]["content"]);
        let stats = out.triage.unwrap();
        let sizes = &stats.attempts[0];
        assert_eq!(sizes.prompt_chars, text.chars().count());
        assert!(sizes.todo_chars > 0 && sizes.message_chars > 0);
        (text, stats)
    };
    let (cold, _) = run("1", "请确认甲方报价");
    assert!(cold.contains("发版先走评审") && cold.contains("小林") && !cold.contains("小李"));
    let (delta, stats) = run("2", "请确认乙方报价");
    assert!(stats.resumed && delta.contains("小李") && !delta.contains("发版先走评审") && !delta.contains("小林"));
    let (repeat, _) = run("3", "请确认乙方和甲方合同");
    assert!(!repeat.contains("[域记忆]"));
    assert!(!util::read_text(&r.join(SESSIONS_FILE)).unwrap().contains("小李"));
    util::atomic_write(&file, format!("{rule}{first}").as_bytes()).unwrap();
    let (fresh, stats) = run("4", "请确认甲方合同");
    assert_eq!((stats.reason, stats.session_turn), ("memory_changed", 1));
    assert!(fresh.contains("小林") && fresh.contains("发版先走评审") && !fresh.contains("小李"));
    util::atomic_write(&file, format!("{rule}{first}- 测试前要确认环境 `kind:rule`\n").as_bytes()).unwrap();
    let (fresh, stats) = run("5", "请确认甲方合同进度");
    assert_eq!(stats.reason, "memory_changed");
    assert!(fresh.contains("测试前要确认环境"));
}

#[test]
fn dispatch_accounts_for_invalid_resume_and_only_caches_valid_json() {
    let tmp = setup_domains(json!([{"id":"work","label":"Work"},{"id":"personal","label":"Personal","is_default":true}]));
    let r = tmp.path();
    let fake = write_exec_script(r, "fake-agy.sh", &format!(r#"#!/bin/sh
cat >/dev/null
for arg in "$@"; do
    if [ "$arg" = "--conversation" ]; then
        cat "{dir}/resume.json"
        exit 0
    fi
done
cat "{dir}/cold.json"
"#, dir = r.display()));
    let cfg = BrainConfig { coalesce_window_seconds: 0, ..agy_cfg(&fake.to_string_lossy()) };
    util::write_json(&r.join("config/brain.json"), &json!(cfg)).unwrap();
    let file = r.join(crate::knowledge::memory::target_rel(r, "domain_memory", "work").unwrap());
    util::atomic_write(&file, "- 发布需要复核 `kind:rule`\n".as_bytes()).unwrap();
    let reply = |file: &str, id: &str, text: &str, input: u64, output: u64, cached: u64| {
        let msg = json!({"event":"result","result":{"conversation_id":id,"status":"SUCCESS","response":text,
            "usage":{"input_tokens":input,"output_tokens":output,"cache_read_tokens":cached}}});
        util::atomic_write(&r.join(file), msg.to_string().as_bytes()).unwrap();
    };
    let run = |id: &str| {
        util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", date())), &[
            json!({"id":format!("wx3:{id}"),"domain":"work","chat_name":"研发群","sender":"小张",
                "at_me":true,"timestamp":util::iso_now(),"content":"请确认发布窗口"}),
        ]).unwrap();
        crate::intake::triage::dispatch(r, &json!({}), "work", "prescreen_guard", &json!({}), Some(id), false)
    };
    reply("cold.json", "old", "{}", 1000, 20, 500);
    assert!(run("a"));
    reply("resume.json", "old", "invalid", 1100, 22, 700);
    reply("cold.json", "new", "{}", 400, 10, 0);
    assert!(run("b"));
    let rows = util::jsonl(&r.join(format!("state/usage/{}.jsonl", date())));
    assert_eq!(rows.len(), 2);
    let row = &rows[1];
    assert_eq!((&row["calls"], &row["input_tokens"], &row["output_tokens"], &row["cache_read_tokens"]),
        (&json!(2), &json!(500), &json!(12), &json!(200)));
    let stats = &row["triage"];
    assert_eq!(stats, &crate::engines::brain::recent_runs(r, 1)[0]["triage"]);
    assert_eq!(stats["reason"], "invalid_json");
    assert_eq!(stats["attempts"][0]["memory_chars"], 0);
    assert!(stats["attempts"][1]["memory_chars"].as_u64().unwrap() > 0);
    assert!(!row.to_string().contains("发布"));
    let session = load_session(r, "work").unwrap();
    assert_eq!((session.conversation_id.as_str(), session.cumulative_usage.input_tokens), ("new", 400));
    assert_eq!(crate::base::usage::summary(r, 1)["totals"]["calls"], 3);
    reply("resume.json", "new", "invalid", 450, 15, 50);
    reply("cold.json", "broken", "invalid", 200, 5, 0);
    assert!(!run("c"));
    assert!(load_session(r, "work").is_none());
    assert!(!triage_ledger::reviewed_ids(r, "work").contains("wx3:c"));
    assert_eq!(crate::base::usage::summary(r, 1)["totals"]["input_tokens"], 1750);
}
