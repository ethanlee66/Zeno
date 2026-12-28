use super::*;
use crate::{testkit::write_repos, verify::git_snap::tests::g, domain_guard::tests::guard_root, draft_compose::tests::{calls, fake_agy, fake_replies}, prompts::{assert_en, assert_zh_snapshot, en_root}};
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
fn act(title: &str) -> Value { json!({"title": title, "instruction": format!("乙要一个结论。{title}，写清依据。")}) }
fn answer(body: &str, actions: &[&str], points: &str) -> String {
    json!({"cards": [{"n": 1, "body": body, "actions": actions.iter().map(|t| act(t)).collect::<Vec<_>>(), "reply_points": points}]}).to_string()
}
/// The record of a to-do's session, as its last turn left it.
fn session(r: &Path, todo: &str, status: &str, finished: &str, result: &str) {
    let store = r.join("state/proposals/work");
    let id = match proposals::read_domain_proposals(r, "work").into_iter().find(|p| p.todo_id.as_deref() == Some(todo)) {
        Some(p) => p.id,
        None => proposals::create_session_proposal(r, proposals::CreateSessionProposalInput { domain: "work".into(), todo_id: Some(todo.into()), title: "做".into(), prompt: "做".into(), ..Default::default() }).unwrap().id,
    };
    let path = store.join(format!("{id}.json"));
    let mut doc = util::read_json(&path);
    doc["status"] = json!("executed");
    doc["receipt"] = json!({"session_id": "rs-1", "runner_id": "claude", "session_status": status, "finished_at": finished, "harvested_at": finished, "result_summary": result, "executed_at": "2026-12-01T00:00:00+00:00"});
    util::write_json(&path, &doc).unwrap();
}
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
    assert_eq!((c.body.as_str(), c.actions.len(), c.actions[0].text.as_str(), c.actions[0].prompt.as_str()),
        ("问两版方案选哪个。", 1, "对比两版方案，列出差异", "乙要一个结论。对比两版方案，列出差异，写清依据。"));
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
    let written = || todo_card::load(r, "work").unwrap().cards.into_values().filter_map(|e| Some(e.card?.lead.message_id)).collect::<Vec<_>>();
    let ids = written();
    assert_eq!((calls(r), ids.len()), (1, PER_CALL));
    assert!(!ids.contains(&"wx3:0".into()) && !ids.contains(&"wx3:1".into()), "{ids:?}");
    pass(r, Some(&cfg)).unwrap();
    assert_eq!((calls(r), written().len()), (2, 12));
}

#[test]
fn strict_workspaces_never_see_each_other() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 20, "工作绝密内容"), row("wx3:2", "side", "群二", "丙", 20, "侧业务绝密内容")]);
    util::atomic_write(&r.join("memory/domains/work.md"), "- 工作绝密内容的记忆\n".as_bytes()).unwrap();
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
    assert!(!p.contains("acme-portal") && !p.contains("side-api"), "a repository that is not on this computer is not offered");
    assert_eq!(card(r, "work", &work).body, "问进度。");
    assert!(entry(r, "side", &side).card.is_none(), "a card that names another workspace is dropped");
    assert!(entry(r, "side", &crossed).card.is_none());
}

#[test]
fn actions_are_cleaned() {
    let clean = |loc, raw: &[Value]| clean_actions(loc, raw, &[]).into_iter().map(|a| a.text).collect::<Vec<_>>();
    let texts = |loc, raw: &[&str]| clean(loc, &raw.iter().map(|t| act(t)).collect::<Vec<_>>());
    let long = "很".repeat(31);
    assert_eq!(texts(Locale::ZhCn, &["", "  \n ", &long, " 对比两版\n报价 ", "对比两版 报价", "合并并推送到 main", "起草回复", "查资料", "第四个"]), ["对比两版 报价", "起草回复", "查资料"]);
    assert!(texts(Locale::En, &[&"word ".repeat(17), "merge it and push to main"]).is_empty());
    assert_eq!(texts(Locale::En, &["Compare the two quotes and list the differences"]).len(), 1);
    let with = |instruction: &str| json!({"title": "整理差异", "instruction": instruction});
    assert!(clean(Locale::ZhCn, &[json!(null), json!("整理差异"), with(""), with("改完后合并到 main 并推送"), with(&"长".repeat(INSTRUCTION_CHARS + 1))]).is_empty());
    let plan = clean_actions(Locale::ZhCn, &[json!({"title": "看代码", "instruction": "看", "repo": "unknown", "look_for": ["a", "登录", "登录", "x\ny"]})], &[]);
    assert_eq!((plan[0].repo.is_none(), plan[0].terms.as_slice()), (true, ["登录".to_string()].as_slice()));
}

#[test]
fn an_action_about_code_names_its_repository_and_real_files() {
    let root = guard_root(); let r = root.path();
    let repo = r.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(repo.join("dist")).unwrap();
    for (f, text) in [("src/chat_page.ts", "export const openChat = 1"), ("src/pay.ts", "openChat()"), ("src/other.ts", "nothing"), ("dist/out.js", "openChat"), ("notes.txt", "openChat")] { std::fs::write(repo.join(f), text).unwrap(); }
    g(&repo, &["init", "-q"]);
    g(&repo, &["add", "src", "dist"]);
    g(&repo, &["commit", "-q", "-m", "x"]);
    write_repos(r, json!([{"workspace": "work", "name": "shop", "path": repo, "about": "店铺插件"}, {"workspace": "side", "name": "secret-side", "path": repo}]));
    let found = code::find(r, &repo, &["openChat".into(), "chat_page".into()]);
    assert_eq!(found.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["src/chat_page.ts", "src/pay.ts"], "tracked source files, best match first");

    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 20, "消息页要能打开聊天")]);
    let id = add(r, "work", "支持打开聊天", "wx3:1");
    let action = json!({"title": "查聊天页的适配代码", "instruction": "乙反馈消息页打不开聊天，先看现有实现。", "repo": "shop", "look_for": ["openChat"]});
    let first = json!({"cards": [{"n": 1, "body": "反馈打不开。", "actions": [action, act("起草回复")], "reply_points": ""}]}).to_string();
    let second = json!({"actions": [{"n": 1, "files": ["src/chat_page.ts", "src/made_up.ts", "src/chat_page.ts"]}]}).to_string();
    pass(r, Some(&fake_replies(r, &[&first, &second]))).unwrap();
    let c = card(r, "work", &id);
    let (a, plain) = (&c.actions[0], &c.actions[1]);
    assert_eq!((calls(r), a.repo.as_deref(), a.files.as_slice()), (2, Some("shop"), ["src/chat_page.ts".to_string()].as_slice()), "a made-up file is left out");
    let path = projects::canonical_path(&repo.to_string_lossy());
    assert_eq!(a.prompt, format!("乙反馈消息页打不开聊天，先看现有实现。\n\n代码仓库：shop（{}）\n先看这些文件：\n- src/chat_page.ts", path.display()));
    assert_eq!((plain.repo.is_none(), plain.files.is_empty()), (true, true));
    assert!(log(r).contains("shop（店铺插件）") && !log(r).contains("secret-side"), "{}", log(r));
    assert_eq!(card_api(r, "work", &id).unwrap().1["card"]["actions"][0]["files"], json!(["src/chat_page.ts"]));

    // One file has every word: there is nothing to ask.
    let (words, vague) = (["openChat", "chat_page"].map(String::from), ["openChat", "missing"].map(String::from));
    assert_eq!(code::clear_match(&code::find(r, &repo, &words), &words), Some(vec!["src/chat_page.ts".to_string()]));
    assert_eq!(code::clear_match(&code::find(r, &repo, &vague), &vague), None);
    assert_eq!(code::clear_match(&code::find(r, &repo, &words[..1]), &words[..1]), None, "one word says too little");
    let id = add(r, "work", "聊天页白屏", "wx3:1");
    let action = json!({"title": "查聊天页", "instruction": "先看现有实现。", "repo": "shop", "look_for": words});
    let cfg = fake_replies(r, &[&json!({"cards": [{"n": 1, "body": "反馈白屏。", "actions": [action]}]}).to_string()]);
    let asked = calls(r);
    pass(r, Some(&cfg)).unwrap();
    assert_eq!((calls(r) - asked, card(r, "work", &id).actions[0].files.clone()), (1, vec!["src/chat_page.ts".to_string()]));
}

#[test]
fn a_card_waits_until_its_session_has_been_quiet() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 60, "选哪个"), row("wx3:2", "work", "群一", "丙", 50, "几点开会")]);
    let id = add(r, "work", "选定方案", "wx3:1");
    let cfg = fake_replies(r, &[&answer("问选哪个。", &["对比两版方案"], ""), &answer("问几点开会。", &["查日程"], ""), &answer("已对比完。", &["起草结论"], "")]);
    let run = || { pass(r, Some(&cfg)).unwrap(); calls(r) };
    assert_eq!(run(), 1);
    session(r, &id, "succeeded", &at(1), "建议选乙版。");
    assert_eq!(run(), 1, "the owner may go on");
    // A first card does not wait.
    let other = add(r, "work", "确认会议时间", "wx3:2");
    session(r, &id, "succeeded", &at(1), "建议选乙版。");
    assert_eq!((run(), card(r, "work", &other).body.as_str(), card(r, "work", &id).body.as_str()), (2, "问几点开会。", "问选哪个。"));
    session(r, &id, "succeeded", &at(4), "建议选乙版。");
    assert_eq!((run(), card(r, "work", &id).body.as_str()), (3, "已对比完。"));
}

#[test]
fn a_pass_comes_after_a_change_once_more_when_it_is_quiet_and_for_retries() {
    let start = Instant::now();
    let mut pace = Pace::new(start);
    let mut due = |stamps: usize, secs: u64| pace.due(vec![None; stamps], start + Duration::from_secs(secs));
    assert!(due(1, 30) && !due(1, 60), "a change");
    assert!(due(2, 90) && !due(2, 120) && !due(2, 260), "another one starts the wait again");
    assert!(due(2, 270) && !due(2, 300) && !due(2, 840), "quiet, once");
    assert!(due(2, 870) && !due(2, 900), "idle");
}

#[test]
fn files_are_fetched_before_anyone_clicks() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 60, "看下这个文件"), row("wx3:2", "work", "群一", "乙", 59, "[文件] 报价.xlsx")]);
    let id = add(r, "work", "核对报价文件", "wx3:1");
    let noted = |id: &str| attachments::list(r, "work", id).unavailable.len();
    pass(r, Some(&fake_replies(r, &[&answer("要核对报价。", &["核对报价"], "")]))).unwrap();
    let e = entry(r, "work", &id);
    assert_eq!((noted("wx3:2"), e.fetched == e.basis), (1, true), "the file next to the message was looked for");
    // Also while an agent works, for what waits behind its turn.
    store_rows(r, &[row("wx3:3", "work", "群一", "乙", 5, "[文件] 新报价.xlsx")]);
    Todos::new(r).update("work", &id, &json!({"append_children": ["进展：又发来一份 `wx3:3`"]})).unwrap();
    session(r, &id, "running", "", "");
    pass(r, Some(&fake_replies(r, &[]))).unwrap();
    assert_eq!(noted("wx3:3"), 1);
}

#[test]
fn a_card_follows_new_messages_and_finished_turns() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 60, "两版方案选哪个")]);
    let id = add(r, "work", "选定方案", "wx3:1");
    let replies = ["问选哪个。", "催今天定。", "已对比完，差你拍板。"].map(|b| answer(b, &["对比两版方案"], ""));
    let cfg = fake_replies(r, &replies.each_ref().map(String::as_str));
    let run = || { pass(r, Some(&cfg)).unwrap(); (calls(r), card(r, "work", &id).body) };
    assert_eq!(run(), (1, "问选哪个。".into()));
    let old = card(r, "work", &id).actions[0].clone();

    store_rows(r, &[row("wx3:2", "work", "群一", "乙", 30, "今天能定吗")]);
    Todos::new(r).update("work", &id, &json!({"append_children": ["进展：乙在催 `wx3:2`"]})).unwrap();
    assert_eq!(run(), (2, "催今天定。".into()));
    assert!(log(r).contains("后来记到这条待办的消息") && log(r).contains("今天能定吗"));

    // While an agent works the card stays; what it did is on the next one.
    assert_eq!(todo_card::claim_action(r, "work", &id, &old.id).unwrap().unwrap().prompt, old.prompt);
    session(r, &id, "running", "", "");
    assert_eq!(run().0, 2);
    session(r, &id, "succeeded", "2026-12-28T10:00:00+08:00", "两版差在价格，建议选乙版。");
    assert_eq!(run(), (3, "已对比完，差你拍板。".into()));
    let p = log(r);
    assert!(p.contains("建议选乙版") && p.contains("主人已经让 Zeno 做过：乙要一个结论。对比两版方案"), "{p}");
    assert_eq!(run().0, 3, "nothing new, no call");
    // Zeno's words stay Zeno's after the card has moved on.
    assert!(todo_card::worded(r, "work", &id).unwrap().contains(&old.prompt));
    // The notes a session leaves on the to-do are not news: its turn was.
    Todos::new(r).update("work", &id, &json!({"append_children": ["工作台进展（2026-12-28）：已对比"]})).unwrap();
    assert_eq!(run().0, 3);
}

#[test]
fn a_new_to_do_always_has_something_to_click() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 60, "明天三点开会")]);
    let id = add(r, "work", "参加会议", "wx3:1");
    let cfg = fake_replies(r, &[&answer("通知明天三点开会。", &[], "")]);
    pass(r, Some(&cfg)).unwrap();
    let a = card(r, "work", &id).actions;
    assert_eq!((a.len(), a[0].text.as_str(), a[0].prompt.as_str()), (1, "帮我处理这条待办", prompts::text(Locale::ZhCn, "card.action.any.prompt")));
    // Once Zeno has worked on it, no next step means that there is none.
    session(r, &id, "succeeded", "2026-12-28T10:00:00+08:00", "都准备好了。");
    pass(r, Some(&cfg)).unwrap();
    assert!(card(r, "work", &id).actions.is_empty());
}

#[test]
fn a_click_during_the_writing_keeps_the_old_card() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "群一", "乙", 60, "选哪个")]);
    let id = add(r, "work", "选定方案", "wx3:1");
    pass(r, Some(&fake_replies(r, &[&answer("问选哪个。", &["对比两版方案"], "")]))).unwrap();
    let before = card(r, "work", &id);
    todo_card::update(r, "work", |d| d.cards.get_mut(&id).unwrap().basis = "old".into()).unwrap();
    let reg = Todos::new(r).registry().unwrap();
    let ws = Workspace { root: r, reg: &reg, id: "work", label: "Acme", inbox: &reg.domains[0].inbox, signals: Signals { aliases: vec![], allow_filehelper: false } };
    // The engine's answer arrives after the click: the script starts the action before it answers.
    let file = todo_card::path(r, "work");
    let cfg = fake_replies(r, &[&answer("新的说法。", &["起草结论"], "")]);
    let script = std::fs::read_to_string(&cfg.binary).unwrap();
    let edit = format!("cat >> prompt.log\npython3 - <<'PY'\nimport json\np='{}'\nd=json.load(open(p))\nd['cards']['{id}']['sent']=['x']\njson.dump(d,open(p,'w'))\nPY\n", file.display());
    std::fs::write(&cfg.binary, script.replacen("cat >> prompt.log\n", &edit, 1)).unwrap();
    ws.write(&cfg, &Todos::new(r).list("work", true).unwrap(), &mut 5).unwrap();
    assert_eq!(card(r, "work", &id), before);
}

#[test]
fn cards_of_another_format_are_written_again() {
    let root = guard_root(); let r = root.path();
    util::write_json(&todo_card::path(r, "work"), &json!({"cards": {"t": {"card": {"todo_id": "t", "body": "旧", "actions": [{"id": "a1", "text": "旧动作"}]}, "rev": 3}}, "rated": []})).unwrap();
    assert!(todo_card::load(r, "work").unwrap().cards.is_empty());
    todo_card::update(r, "work", |d| { d.cards.insert("n".into(), Entry::default()); }).unwrap();
    assert_eq!(todo_card::load(r, "work").unwrap().cards.into_keys().collect::<Vec<_>>(), ["n"]);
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
        let id = add(r, "work", "给乙文档", "wx3:1");
        if replied {
            store_rows(r, &[row("wx3:2", "work", "乙", "", 10, "周五给")]);
            Todos::new(r).update("work", &id, &json!({"append_children": ["进展：主人已回应 `wx3:2`"]})).unwrap();
        }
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
fn an_untouched_draft_follows_the_card() {
    for touched in [false, true] {
        let root = guard_root(); let r = root.path();
        store_rows(r, &[row("wx3:1", "work", "乙", "乙", 60, "文档哪天给")]);
        let id = add(r, "work", "给乙文档", "wx3:1");
        let cfg = fake_replies(r, &[&answer("问文档。", &[], "文档周五给"), "周五给你哈", &answer("问评审。", &[], "评审下周一开"), "评审下周一开哈"]);
        pass(r, Some(&cfg)).unwrap();
        if touched { outbox::update_text(r, &drafts(r, "work", &id)[0].id, "我改过的").unwrap(); }
        store_rows(r, &[row("wx3:2", "work", "乙", "乙", 30, "那评审呢")]);
        Todos::new(r).update("work", &id, &json!({"append_children": ["进展：又问评审 `wx3:2`"]})).unwrap();
        pass(r, Some(&cfg)).unwrap();
        let (d, c) = (drafts(r, "work", &id), card(r, "work", &id));
        assert_eq!((d.len(), d[0].text.as_str(), c.body.as_str(), c.draft_id.as_deref()), (1, if touched { "我改过的" } else { "评审下周一开哈" }, "问评审。", Some(d[0].id.as_str())));

        // The next question has no answer yet, so the reply to the last one goes.
        store_rows(r, &[row("wx3:3", "work", "乙", "乙", 20, "图纸谁画")]);
        Todos::new(r).update("work", &id, &json!({"append_children": ["进展：又问图纸 `wx3:3`"]})).unwrap();
        pass(r, Some(&fake_replies(r, &[&answer("问图纸。", &[], "")]))).unwrap();
        assert_eq!(drafts(r, "work", &id).len(), usize::from(touched));
    }
}

#[test]
fn only_an_answer_to_the_to_do_counts_as_replied() {
    let root = guard_root(); let r = root.path();
    store_rows(r, &[row("wx3:1", "work", "乙", "乙", 60, "文档能给吗"), row("wx3:2", "work", "群一", "甲", 60, "谁来定方案")]);
    let (direct, group) = (add(r, "work", "给乙文档", "wx3:1"), add(r, "work", "定方案", "wx3:2"));
    let both = json!({"cards": [{"n": 1, "body": "问。"}, {"n": 2, "body": "问。"}]}).to_string();
    pass(r, Some(&fake_replies(r, &[&both]))).unwrap();
    // Somebody else, another chat, and the owner about something else, in the group and in the direct chat.
    store_rows(r, &[row("wx3:3", "work", "乙", "乙", 50, "在吗"), row("wx3:4", "work", "丙", "", 45, "别处的话"), row("wx3:5", "work", "群一", "", 40, "午饭吃啥"), row("wx3:6", "work", "乙", "", 40, "堵车")]);
    pass(r, None).unwrap();
    assert!(card(r, "work", &direct).replied.is_none() && card(r, "work", &group).replied.is_none());
    let rev = entry(r, "work", &direct).rev;
    store_rows(r, &[row("wx3:7", "work", "乙", "", 20, "晚点给你"), row("wx3:8", "work", "群一", "", 20, "方案还要等评审")]);
    // Triage noted both on their to-dos.
    for (id, source) in [(&direct, "wx3:7"), (&group, "wx3:8")] { Todos::new(r).update("work", id, &json!({"append_children": [format!("进展：主人已回应 `{source}`")]})).unwrap(); }
    pass(r, None).unwrap();
    let c = card(r, "work", &direct).replied.unwrap();
    assert_eq!((c.text.as_str(), c.message_id.as_str(), entry(r, "work", &direct).rev), ("晚点给你", "wx3:7", rev + 1));
    assert_eq!(card(r, "work", &group).replied.map(|c| c.message_id), Some("wx3:8".into()));

    // A later question is open again.
    store_rows(r, &[row("wx3:9", "work", "乙", "乙", 5, "那图纸呢")]);
    Todos::new(r).update("work", &direct, &json!({"append_children": ["进展：又问图纸 `wx3:9`"]})).unwrap();
    pass(r, Some(&fake_replies(r, &[&both]))).unwrap();
    assert!(card(r, "work", &direct).replied.is_none());
}

#[test]
fn a_quote_or_thread_reply_counts_in_any_chat() {
    let root = guard_root(); let r = root.path();
    let id = add(r, "work", "定方案", "om_a1");
    let todo = Todos::new(r).get("work", &id).unwrap().unwrap();
    let e = Entry { chat: "oc_1".into(), asked: "2026-12-24 10:00".into(), ..Default::default() };
    let msg = |id: &str, link: &str| { let mut m = json!({"id": id, "chat_id": "oc_1", "create_time": "2026-12-24 11:00", "content": "好的"}); if !link.is_empty() { m[link] = json!("om_a1"); } m };
    let found = |m: Value| find_reply(&e, &todo, &[m]).map(|r| r.message_id);
    assert_eq!(found(msg("om_b1", "reply_to")), Some("om_b1".into()));
    assert_eq!(found(msg("om_b2", "thread_id")), Some("om_b2".into()));
    assert_eq!(found(msg("om_b3", "")), None);
}

#[test]
fn chat_links_are_for_feishu_only() {
    let url = |id: &str, chat: &str| chat_url(&json!({"id": id, "chat_id": chat}), &[], "work");
    assert_eq!(url("om_a1", "oc_abc1").as_deref(), Some("https://applink.feishu.cn/client/chat/open?openChatId=oc_abc1"));
    assert_eq!((url("om_a1", "oc_a&x=1"), url("om_a1", ""), url("wx3:1", "oc_abc1")), (None, None, None));
}

fn sample_prompt(r: &Path, loc: Locale, texts: [&str; 6]) -> String {
    let reg = Todos::new(r).registry().unwrap();
    let [title, detail, before, source, after, about] = texts;
    let id = add(r, "work", title, "");
    let todo = Todos::new(r).get("work", &id).unwrap().unwrap();
    let tr = |key: &str, text: &str| prompts::tr(loc, key, &[("text", text)]);
    let repo: ProjectRepo = serde_json::from_value(json!({"name": "portal", "path": "/x", "exists": true, "is_git": true, "about": about, "source": "registered"})).unwrap();
    let lines = vec![tr("card.detail", detail), tr("card.before", before), tr("card.source", source), tr("card.after", after)];
    let ws = Workspace { root: r, reg: &reg, id: "work", label: &reg.domains[0].label, inbox: &reg.domains[0].inbox, signals: Signals { aliases: vec!["Owner".into()], allow_filehelper: false } };
    ws.prompt(loc, &[Item { todo: &todo, entry: Entry::default(), lead: Lead::default(), lines, fresh: true }], &[detail.into()], &[repo])
}

#[test]
fn prompts_in_both_languages() {
    let root = crate::prompts::snapshot_root();
    assert_zh_snapshot("todo_card", &sample_prompt(root.path(), Locale::ZhCn, ["**选定方案**", "周五前定", "[10:00] 甲: 背景", "群一 [10:05] 乙: 选哪个", "[10:06] 甲: 等结论", "客户门户网站"]), None);
    assert_en("todo_card", &sample_prompt(en_root().path(), Locale::En, ["**Pick a plan**", "due Friday", "[10:00] A: background", "Group [10:05] B: which one", "[10:06] A: waiting", "the customer portal"]));
}

#[test]
fn file_prompts_in_both_languages() {
    let sample = |loc, title: &str| {
        let lines = [prompts::tr(loc, "card.files.item", &[("n", "1"), ("repo", "portal"), ("text", title)]), "- src/chat.ts (openChat)".into()];
        prompts::render("todo_card_files", loc, &[("items", &untrusted::block(prompts::text(loc, "card.files.notice"), &lines))])
    };
    assert_zh_snapshot("todo_card_files", &sample(Locale::ZhCn, "看聊天页"), None);
    assert_en("todo_card_files", &sample(Locale::En, "read the chat page"));
}
