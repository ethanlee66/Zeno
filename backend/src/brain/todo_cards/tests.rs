use super::*;
use crate::{domain_guard::tests::guard_root, draft_compose::tests::{calls, fake_agy, fake_replies}, prompts::{assert_en, assert_zh_snapshot, en_root}};
use chrono::Duration as Ago;

fn at(mins: i64) -> String { (Local::now() - Ago::minutes(mins)).to_rfc3339_opts(chrono::SecondsFormat::Secs, false) }
/// A WeChat row; `sender` "" is the owner. `chat` starting with `群` is a group.
fn row(id: &str, domain: &str, chat: &str, sender: &str, mins: i64, content: &str) -> Value {
    let group = chat.starts_with('群');
    json!({"id": id, "domain": domain, "chat_name": chat, "chat_username": format!("{chat}{}", if group { "@chatroom" } else { "" }), "chat_type": if group { "group" } else { "p2p" },
        "sender": sender, "direction": if sender.is_empty() { "out" } else { "in" }, "timestamp": at(mins), "content": content})
}
fn store_rows(r: &Path, rows: &[Value]) {
    for row in rows { util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", &s(&row["timestamp"])[..10])), std::slice::from_ref(row)).unwrap(); }
}
fn add(r: &Path, domain: &str, text: &str, source: &str) -> String {
    let children = if source.is_empty() { json!([]) } else { json!([format!("来源：微信 · `{source}`")]) };
    s(&Todos::new(r).add(domain, "triage", "P1", text, &json!({"children": children})).unwrap()["todo"]["id"])
}
fn entry(r: &Path, domain: &str, id: &str) -> Entry { todo_card::load(r, domain).unwrap().cards.remove(id).unwrap_or_default() }
fn card(r: &Path, domain: &str, id: &str) -> Card { entry(r, domain, id).card.expect("a card") }
fn drafts(r: &Path, domain: &str, id: &str) -> Vec<outbox::Draft> { outbox::list_filtered(r, Some(domain), None, Some(id)).unwrap() }
fn answer(body: &str, actions: &[&str], points: &str) -> String { json!({"cards": [{"n": 1, "body": body, "actions": actions, "reply_points": points}]}).to_string() }
fn log(r: &Path) -> String { util::read_text(&r.join("prompt.log")).unwrap_or_default() }
/// Makes the next attempt due now.
fn age(r: &Path, domain: &str) { todo_card::update(r, domain, |d| for e in d.cards.values_mut() { e.tried_at = 0; }).unwrap(); }

#[test]
fn a_card_is_written_once_and_the_markdown_never_changes() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:0", "work", "群一", "甲", 30, "先看下背景"), row("wx3:1", "work", "群一", "乙", 20, "两版方案选哪个"), row("wx3:2", "work", "群一", "甲", 10, "我也想知道")]);
    let id = add(r, "work", "选定方案", "wx3:1");
    let plain = add(r, "work", "没有来源的待办", "");
    let elsewhere = add(r, "work", "来源不在本机", "wx3:404");
    let before = std::fs::read(Todos::new(r).path("work")).unwrap();
    let cfg = fake_replies(r, &[&answer("问两版方案选哪个。", &["对比两版方案，列出差异"], "")]);
    pass(r, Some(&cfg)).unwrap();
    pass(r, Some(&cfg)).unwrap();
    assert_eq!(calls(r), 1, "one call, and no second one");
    let c = card(r, "work", &id);
    assert_eq!((c.lead.sender.as_str(), c.lead.chat_name.as_str(), c.lead.chat_type.as_str(), c.lead.message_id.as_str(), c.lead.chat_url), ("乙", "群一", "group", "wx3:1", None));
    assert_eq!((c.body.as_str(), c.actions.len(), c.actions[0].id.as_str(), c.actions[0].text.as_str()), ("问两版方案选哪个。", 1, "a1", "对比两版方案，列出差异"));
    let cards = todo_card::load(r, "work").unwrap().cards;
    assert!(!cards.contains_key(&plain) && cards[&elsewhere].card.is_none(), "no source message, no card");
    assert_eq!(std::fs::read(Todos::new(r).path("work")).unwrap(), before);
    let p = log(r);
    assert!(["先看下背景", "两版方案选哪个", "我也想知道"].iter().all(|t| p.contains(t)), "{p}");

    // Gone from the list, gone from the store; so are the cards of a removed workspace.
    std::fs::write(Todos::new(r).path("work"), "# 待办\n").unwrap();
    todo_card::update(r, "old", |d| { d.cards.insert("x".into(), Entry::default()); }).unwrap();
    pass(r, None).unwrap();
    assert!(todo_card::load(r, "work").unwrap().cards.is_empty() && !todo_card::path(r, "old").exists());
}

#[test]
fn failures_are_counted_and_end() {
    for (fail, reply) in [(true, ""), (false, "不是 JSON"), (false, r#"{"cards":[{"n":7,"body":"别的"}]}"#), (false, r#"{"cards":[{"n":1,"body":"  "}]}"#)] {
        let root = guard_root(); let r = root.path();
        store_rows(r, &[row("wx3:1", "work", "群一", "乙", 20, "在吗")]);
        let id = add(r, "work", "回复乙", "wx3:1");
        let cfg = fake_agy(r, reply, fail);
        let mut seen = 0;
        for n in 1..=4 {
            let _ = pass(r, Some(&cfg));
            let size = log(r).len();
            assert!(size > seen, "attempt {n}: {reply}");
            let _ = pass(r, Some(&cfg));
            assert_eq!(log(r).len(), size, "no attempt before the pause is over");
            assert_eq!((entry(r, "work", &id).attempts, entry(r, "work", &id).card), (n, None));
            seen = size;
            age(r, "work");
        }
        pass(r, Some(&cfg)).unwrap();
        assert_eq!(log(r).len(), seen, "given up: {reply}");
    }
}

#[test]
fn a_pass_writes_the_newest_first_and_stops_at_its_limit() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &(0..12).map(|i| row(&format!("wx3:{i}"), "work", "群一", "乙", 200 - i, "问题")).collect::<Vec<_>>());
    for i in 0..12 { Todos::new(r).add("work", "triage", "P1", &format!("事项{i}"), &json!({"children": [format!("来源：微信 · 2026-12-{:02} 09:00 · `wx3:{i}`", i + 1)]})).unwrap(); }
    let cards: Vec<Value> = (1..=PER_CALL).map(|n| json!({"n": n, "body": "问问题。"})).collect();
    let cfg = fake_replies(r, &[&json!({"cards": cards}).to_string()]);
    pass(r, Some(&cfg)).unwrap();
    let doc = todo_card::load(r, "work").unwrap();
    assert_eq!((calls(r), doc.cards.len()), (1, PER_CALL));
    let ids: Vec<String> = doc.cards.values().map(|e| e.card.as_ref().unwrap().lead.message_id.clone()).collect();
    assert!(!ids.contains(&"wx3:0".into()) && !ids.contains(&"wx3:1".into()), "{ids:?}");
    pass(r, Some(&cfg)).unwrap();
    assert_eq!((calls(r), todo_card::load(r, "work").unwrap().cards.len()), (2, 12));
}

#[test]
fn strict_workspaces_never_see_each_other() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 20, "工作绝密内容"), row("wx3:2", "side", "群二", "丙", 20, "侧业务绝密内容")]);
    util::atomic_write(&r.join("memory/domains/work.md"), "- 工作绝密内容的记忆\n".as_bytes()).unwrap();
    todo_card::update(r, "work", |d| d.rate("t", Some(Rated { todo_id: "t".into(), vote: Vote::Down, reason: None, text: "工作卡片反馈".into() }))).unwrap();
    let (work, side) = (add(r, "work", "工作待办", "wx3:1"), add(r, "side", "侧业务待办", "wx3:2"));
    // A to-do that names a message of another workspace gets nothing from it.
    let crossed = add(r, "side", "串域待办", "wx3:1");
    // The second answer names a chat of the other workspace.
    let cfg = fake_replies(r, &[&answer("问进度。", &[], ""), &answer("王大锤问报价。", &[], "")]);
    pass(r, Some(&cfg)).unwrap();
    let p = log(r);
    let prompts: Vec<&str> = p.split("你是 Zeno，主人的 AI 同事").skip(1).collect();
    assert_eq!(prompts.len(), 2);
    for (p, own, other) in [(prompts[0], "工作", "侧业务"), (prompts[1], "侧业务", "工作")] {
        assert!(p.contains(&format!("{own}绝密内容")) && !p.contains(&format!("{other}绝密")) && !p.contains(&format!("{other}待办")), "{p}");
    }
    assert!(prompts[0].contains("工作卡片反馈") && !prompts[1].contains("工作卡片反馈"));
    assert_eq!(card(r, "work", &work).body, "问进度。");
    assert!(entry(r, "side", &side).card.is_none(), "a card that names another workspace is dropped");
    assert!(entry(r, "side", &crossed).card.is_none());
}

#[test]
fn actions_are_cleaned() {
    let texts = |loc, raw: &[&str]| clean_actions(loc, &raw.iter().map(|t| json!(t)).collect::<Vec<_>>()).into_iter().map(|a| (a.id, a.text)).collect::<Vec<_>>();
    let long = "很".repeat(31);
    assert_eq!(texts(Locale::ZhCn, &["", "  \n ", &long, " 对比两版\n报价 ", "对比两版 报价", "合并并推送到 main", "起草回复", "查资料", "第四个"]),
        [("a1".into(), "对比两版 报价".to_string()), ("a2".into(), "起草回复".into()), ("a3".into(), "查资料".into())]);
    assert!(texts(Locale::En, &[&"word ".repeat(17), "merge it and push to main"]).is_empty());
    assert_eq!(texts(Locale::En, &["Compare the two quotes and list the differences"]).len(), 1);
    assert!(clean_actions(Locale::ZhCn, &[json!(null), json!({"a": 1})]).iter().all(|a| !a.text.is_empty()));
}

#[test]
fn a_draft_needs_reply_points_the_setting_and_no_earlier_reply() {
    // (reply points, setting, replied already, own draft already) -> written
    for (name, points, on, replied, has, want) in [
        ("all there", "文档周五给", true, false, false, true),
        ("no points", "", true, false, false, false),
        ("switched off", "文档周五给", false, false, false, false),
        ("answered", "文档周五给", true, true, false, false),
        ("has one", "文档周五给", true, false, true, false),
        ("made-up number", "文档 88 号给", true, false, false, false),
    ] {
        let root = guard_root(); let r = root.path();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_draft_reply": on}})).unwrap();
        store_rows(r, &[row("wx3:1", "work", "乙", "乙", 20, "文档周五能给吗")]);
        if replied { store_rows(r, &[row("wx3:2", "work", "乙", "", 10, "周五给")]); }
        let id = add(r, "work", "给乙文档", "wx3:1");
        if has { outbox::create_unnoted(r, outbox::NewDraft { domain: "work".into(), channel: "wechat".into(), to: "乙".into(), text: "主人写的".into(), todo_id: Some(id.clone()), ..Default::default() }).unwrap(); }
        let before = std::fs::read(Todos::new(r).path("work")).unwrap();
        pass(r, Some(&fake_replies(r, &[&answer("问文档周五能不能给。", &[], points), "周五给你哈"]))).unwrap();
        let (c, d) = (card(r, "work", &id), drafts(r, "work", &id));
        assert_eq!((calls(r), c.draft_id.is_some(), c.replied.is_some()), (1 + usize::from(want), want, replied), "{name}");
        assert_eq!(d.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), if want { vec!["周五给你哈"] } else if has { vec!["主人写的"] } else { vec![] }, "{name}");
        assert_eq!(std::fs::read(Todos::new(r).path("work")).unwrap(), before, "{name}: markdown");
        if want {
            assert_eq!((d[0].status.as_str(), d[0].to.as_str(), d[0].channel.as_str()), ("draft", "乙", "wechat"));
            let (_, out) = card_api(r, "work", &id).unwrap();
            assert_eq!((&out["card"]["draft"]["text"], &out["card"]["draft"]["id"]), (&json!("周五给你哈"), &json!(c.draft_id)));
        }
    }
    // A draft that cannot be written leaves the card, and nothing else.
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "乙", "乙", 20, "文档周五能给吗")]);
    let id = add(r, "work", "给乙文档", "wx3:1");
    pass(r, Some(&fake_replies(r, &[&answer("问文档。", &[], "文档周五给"), "77 号给", "78 号给"]))).unwrap();
    assert!(card(r, "work", &id).draft_id.is_none() && drafts(r, "work", &id).is_empty());
}

#[test]
fn replies_are_noticed_later_and_only_the_owners() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "乙", "乙", 60, "文档能给吗"), row("wx3:2", "work", "群一", "甲", 60, "谁来定方案")]);
    let (direct, group) = (add(r, "work", "给乙文档", "wx3:1"), add(r, "work", "定方案", "wx3:2"));
    let both = json!({"cards": [{"n": 1, "body": "问。"}, {"n": 2, "body": "问。"}]}).to_string();
    pass(r, Some(&fake_replies(r, &[&both]))).unwrap();
    // Somebody else, another chat, and the owner in the group without any link to the to-do.
    store_rows(r, &[row("wx3:3", "work", "乙", "乙", 50, "在吗"), row("wx3:4", "work", "丙", "", 45, "别处的话"), row("wx3:5", "work", "群一", "", 40, "午饭吃啥")]);
    pass(r, None).unwrap();
    assert!(card(r, "work", &direct).replied.is_none() && card(r, "work", &group).replied.is_none());
    let rev = entry(r, "work", &direct).rev;
    store_rows(r, &[row("wx3:6", "work", "乙", "", 30, "晚点给你"), row("wx3:7", "work", "乙", "", 20, "给了"), row("wx3:8", "work", "群一", "", 20, "方案还要等评审")]);
    // Triage noted the group message on the to-do.
    Todos::new(r).update("work", &group, &json!({"append_children": ["进展：主人已回应 `wx3:8`"]})).unwrap();
    pass(r, None).unwrap();
    let c = card(r, "work", &direct).replied.unwrap();
    assert_eq!((c.text.as_str(), c.message_id.as_str(), entry(r, "work", &direct).rev), ("晚点给你", "wx3:6", rev + 1));
    assert_eq!(card(r, "work", &group).replied.map(|c| c.message_id), Some("wx3:8".into()));
}

#[test]
fn a_quote_or_thread_reply_counts_in_any_chat() {
    let root = guard_root(); let r = root.path();
    let id = add(r, "work", "定方案", "om_a1");
    let todo = Todos::new(r).get("work", &id).unwrap().unwrap();
    let (e, lead) = (Entry { chat: "oc_1".into(), ..Default::default() }, Lead { time: "2026-12-24 10:00".into(), message_id: "om_a1".into(), ..Default::default() });
    let msg = |id: &str, link: &str| { let mut m = json!({"id": id, "chat_id": "oc_1", "create_time": "2026-12-24 11:00", "content": "好的"}); if !link.is_empty() { m[link] = json!("om_a1"); } m };
    let found = |m: Value| find_reply(&e, &lead, &todo, &[m]).map(|r| r.message_id);
    assert_eq!(found(msg("om_b1", "reply_to")), Some("om_b1".into()));
    assert_eq!(found(msg("om_b2", "thread_id")), Some("om_b2".into()));
    assert_eq!((found(msg("om_b3", "")), found(msg("om_a1", ""))), (None, None));
}

#[test]
fn chat_links_are_for_feishu_only() {
    let url = |id: &str, chat: &str| chat_url(&json!({"id": id, "chat_id": chat}), &[], "work");
    assert_eq!(url("om_a1", "oc_abc1").as_deref(), Some("https://applink.feishu.cn/client/chat/open?openChatId=oc_abc1"));
    assert_eq!((url("om_a1", "oc_a&x=1"), url("om_a1", ""), url("wx3:1", "oc_abc1")), (None, None, None));
}

#[test]
fn feedback_reaches_triage_and_the_next_cards() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 20, "方案选哪个")]);
    let id = add(r, "work", "选定方案", "wx3:1");
    let send = |vote: Value, reason: &str| { let mut b = json!({"domain": "work", "todo_id": id, "vote": vote}); if !reason.is_empty() { b["reason"] = json!(reason); } feedback_api(r, &b).unwrap().0 };
    assert_eq!((send(json!("up"), ""), card_api(r, "work", &id).unwrap().1["card"].is_null()), (404, true), "no card yet");
    pass(r, Some(&fake_replies(r, &[&answer("问方案选哪个。", &["整理会议室清单"], "")]))).unwrap();
    assert_eq!([send(json!("maybe"), ""), send(json!("up"), "not_a_todo"), send(json!(null), "bad_actions"), send(json!("down"), "other")], [400; 4]);
    assert_eq!(feedback_api(r, &json!({"domain": "work", "todo_id": "nope", "vote": "up"})).unwrap().0, 404);
    let rejected = || feedback::domain_feedback_hints(r, "work")["recent_rejections"].clone();

    assert_eq!(send(json!("down"), "not_a_todo"), 200);
    assert_eq!((rejected(), feedback::domain_feedback_hints(r, "side")["has_hints"].clone()), (json!(["选定方案"]), json!(false)));
    assert_eq!(card_api(r, "work", &id).unwrap().1["card"]["feedback"]["reason"], "not_a_todo");
    assert_eq!(send(json!("down"), "bad_actions"), 200);
    assert_eq!(rejected(), json!([]), "a changed mind takes the hint back");

    store_rows(r, &[row("wx3:2", "work", "群一", "乙", 5, "报名截止了吗")]);
    add(r, "work", "确认报名", "wx3:2");
    std::fs::remove_file(r.join("prompt.log")).unwrap();
    pass(r, Some(&fake_agy(r, &answer("问报名。", &[], ""), false))).unwrap();
    assert!(log(r).contains("动作没用: 整理会议室清单"), "{}", log(r));
    assert_eq!(send(json!(null), ""), 200);
    assert!(card(r, "work", &id).feedback.is_none() && todo_card::load(r, "work").unwrap().rated.is_empty());
}

fn sample_prompt(r: &Path, loc: Locale, texts: [&str; 6]) -> String {
    let reg = Todos::new(r).registry().unwrap();
    let [title, detail, before, source, after, rated] = texts;
    let id = add(r, "work", title, "");
    let todo = Todos::new(r).get("work", &id).unwrap().unwrap();
    let tr = |key: &str, text: &str| prompts::tr(loc, key, &[("text", text)]);
    let lines = vec![tr("card.detail", detail), tr("card.before", before), tr("card.source", source), tr("card.after", after)];
    let ws = Workspace { root: r, reg: &reg, id: "work", label: &reg.domains[0].label, inbox: &reg.domains[0].inbox, signals: Signals { aliases: vec!["Owner".into()], allow_filehelper: false } };
    ws.prompt(loc, &[Item { todo: &todo, entry: Entry::default(), lead: Lead::default(), lines }], &[detail.into()], &[Rated { todo_id: "t0".into(), vote: Vote::Down, reason: Some(Reason::WrongFacts), text: rated.into() }])
}

#[test]
fn prompts_in_both_languages() {
    let root = crate::prompts::snapshot_root();
    assert_zh_snapshot("todo_card", &sample_prompt(root.path(), Locale::ZhCn, ["**选定方案**", "周五前定", "[10:00] 甲: 背景", "群一 [10:05] 乙: 选哪个", "[10:06] 甲: 等结论", "问的是报价。"]), None);
    assert_en("todo_card", &sample_prompt(en_root().path(), Locale::En, ["**Pick a plan**", "due Friday", "[10:00] A: background", "Group [10:05] B: which one", "[10:06] A: waiting", "asks for a quote."]));
}
