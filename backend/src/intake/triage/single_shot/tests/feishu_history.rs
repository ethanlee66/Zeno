use super::*;
use crate::server::router::{Options, guards::Guard};

fn historical_chat(kind: &str) -> (tempfile::TempDir, Collector, String) {
    let root = setup_domains(json!([{"id":"personal","is_default":true}]));
    let r = root.path();
    util::write_json(
        &r.join("config/sources.json"),
        &json!({"version":2,"connections":[
            {"id":"fs","kind":"feishu","enabled":true,"config":{"profile":"p","collect_flags":false}}
        ]}),
    )
    .unwrap();
    let store = Todos::new(r);
    let id = s(&store
        .add("personal", "triage", "P1", "确认上线时间", &json!({"children":["来源：飞书 · `om_question`"]}))
        .unwrap()["todo"]["id"]);
    let col = sources::load(r, &store.registry().unwrap()).unwrap().1.remove(0);
    let old = Local::now() - Duration::days(12);
    util::append_jsonl(&r.join(format!("inbox/personal/feishu/{}.jsonl", old.date_naive())), &[
        json!({"id":"om_question","chat_id":"oc_team","chat_name":"项目组","chat_type":kind,"create_time":old.to_rfc3339()})
    ]).unwrap();
    (root, col, id)
}

type Fetch<'a> = &'a dyn Fn(&str, &[String], u64) -> Result<Value>;

fn sync_times(r: &Path, col: &Collector, times: usize, fetch: Fetch<'_>) -> Value {
    let mut last = Value::Null;
    for _ in 0..times {
        last = crate::channels::sync::feishu::sync_with(r, col, &mut json!({}), &Value::Null, &fetch, Some("ou_me")).unwrap();
    }
    last
}

fn evidence(r: &Path, col: &Collector) -> Vec<Value> {
    let todos = Todos::new(r).list("personal", false).unwrap();
    crate::work::proposals::feishu_replies::pending(r, col, &todos).into_iter().map(|c| c.row).collect()
}

/// Times as `lark-cli` prints them: no seconds.
fn minute(ago: Duration) -> String {
    (Local::now() - ago).format("%Y-%m-%d %H:%M").to_string()
}

fn forget_inbox(r: &Path) {
    let day = (Local::now() - Duration::days(12)).date_naive();
    std::fs::remove_file(r.join(format!("inbox/personal/feishu/{day}.jsonl"))).unwrap();
}

#[test]
fn feishu_history_waits_for_live_messages_and_skips_protected_todos() {
    let (root, col, id) = historical_chat("group");
    let r = root.path();
    let store = Todos::new(r);
    let asked = (Local::now() - Duration::days(12)).to_rfc3339();
    let old = (Local::now() - Duration::days(8)).to_rfc3339();
    let mut history = vec![];
    for kind in ["done", "snoozed", "reopened", "rejected"] {
        let mid = format!("om_{kind}");
        let tid = s(&store
            .add("personal", "active", "P1", kind, &json!({"children":[format!("来源：`{mid}`")]}))
            .unwrap()["todo"]["id"]);
        let changes = match kind {
            "done" => json!({"done":true}),
            "snoozed" => json!({"snooze":(Local::now()+Duration::days(2)).format("%Y-%m-%d").to_string()}),
            "reopened" => json!({"append_children":["重开（2026-01-01）：复发"]}),
            _ => json!({"rejected":true}),
        };
        assert_eq!(store.update("personal", &tid, &changes).unwrap()["ok"], true);
        history.push(json!({"id":mid,"chat_id":"oc_team","chat_type":"group","create_time":asked}));
    }
    util::append_jsonl(&r.join("inbox/personal/feishu/2026-01-01.jsonl"), &history).unwrap();
    let fetch = |_: &str, args: &[String], _: u64| {
        Ok(if args.contains(&"--sender".to_string()) {
            let messages: Vec<_> = ["question","done","snoozed","reopened","rejected"].into_iter().map(|kind| {
            json!({"message_id":format!("om_reply_{kind}"),"reply_to":format!("om_{kind}"),"sender":{"id":"ou_me"},"content":"周五上线","create_time":old})
        }).collect();
            json!({"messages":messages})
        } else {
            json!({"messages":[]})
        })
    };
    crate::channels::sync::feishu::sync_with(r, &col, &mut json!({}), &Value::Null, &fetch, Some("ou_me")).unwrap();
    let candidates = crate::work::proposals::feishu_replies::pending(r, &col, &store.list("personal", false).unwrap());
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].todo_id, id);
    util::write_json(
        &r.join("inbox/personal/feishu/latest.json"),
        &json!({"window_messages":[
            {"id":"om_live","content":"新消息需要确认","direction":"in","chat_type":"p2p","create_time":util::iso_now()}
        ]}),
    )
    .unwrap();
    let opts = Options { skip_sync: true, ..Default::default() };
    let cfg = json!({"triage_prescreen":{"active_hours":[0,23]}});
    for expected in ["om_live", "om_reply_question"] {
        let result = Guard::new(r, &cfg, &opts)
            .prescreen_with(&mut |_, _, summary, _| {
                assert_eq!(summary["message_ids"], json!([expected]));
                true
            })
            .unwrap();
        assert_eq!(result["candidates"], 1);
    }
}

#[test]
fn feishu_history_recovers_missing_source_and_serves_mcp_evidence_once() {
    let (root, col, id) = historical_chat("group");
    let r = root.path();
    let now = Local::now();
    std::fs::remove_file(r.join(format!("inbox/personal/feishu/{}.jsonl", (now - Duration::days(12)).date_naive())))
        .unwrap();
    let fetch = |_: &str, args: &[String], _: u64| {
        Ok(if args[1] == "+messages-mget" {
            assert_eq!(args[3], "om_question");
            json!({"messages":[{"message_id":"om_question","create_time":(now-Duration::days(40)).to_rfc3339(),
            "thread_replies":[{"message_id":"om_answer","create_time":(now-Duration::days(10)).to_rfc3339(),
                "sender":{"id":"ou_me"},"content":"周五上线"}]}]})
        } else {
            json!({"messages":[]})
        })
    };
    crate::channels::sync::feishu::sync_with(r, &col, &mut json!({}), &Value::Null, &fetch, Some("ou_me")).unwrap();
    let mut api = crate::data::api_context::Api::new(r);
    api.mcp_actor.triage_event = "evt_backfill".into();
    let mut inbox = || {
        let response = crate::tools::mcp::handle(
            &mut api,
            &json!({"id":1,"method":"tools/call","params":{
                "name":"zeno_get_inbox","arguments":{"domain":"personal","only_unreviewed":true}
            }}),
        )
        .unwrap();
        serde_json::from_str::<Value>(&s(&response["result"]["content"][0]["text"])).unwrap()
    };
    let first = inbox();
    assert_eq!(first["collectors"]["feishu"]["messages"], json!([]));
    assert_eq!(first["current_open_todos"][0]["id"], id);
    assert_eq!(first["current_open_todos"][0]["feishu_closure_evidence"][0]["id"], "om_answer");
    triage_ledger::commit_served(r, "evt_backfill").unwrap();
    assert!(inbox()["current_open_todos"][0].get("feishu_closure_evidence").is_none());
}

#[test]
fn feishu_history_retries_and_resumes_direct_chat_pages_then_retires_evidence() {
    let (root, col, id) = historical_chat("p2p");
    let r = root.path();
    let now = Local::now();
    let page = std::cell::Cell::new(0);
    let fetch = |_: &str, args: &[String], _: u64| {
        if args[1] != "+chat-messages-list" {
            return Ok(json!({"messages":[]}));
        }
        assert!(args.contains(&"oc_team".into()) && args.contains(&"asc".into()));
        page.set(page.get() + 1);
        match page.get() {
            1 => Err("timeout".into()),
            2 => Ok(json!({"has_more":true,"page_token":"next","messages":[
                {"message_id":"om_other","chat_id":"oc_other","sender":{"id":"ou_me"},"content":"其他群","create_time":(now-Duration::days(12)+Duration::minutes(1)).to_rfc3339()},
                {"message_id":"om_answer","sender":{"id":"ou_me"},"content":"周五上线","create_time":(now-Duration::days(12)+Duration::minutes(3)).to_rfc3339()}
            ]})),
            3 => {
                assert!(args.contains(&"next".into()));
                Ok(json!({"messages":[
                    {"message_id":"om_later","sender":{"id":"ou_peer"},"content":"好的","create_time":(now-Duration::days(10)).to_rfc3339()}
                ]}))
            }
            _ => panic!("completed history must not restart"),
        }
    };
    let sync = || crate::channels::sync::feishu::sync_with(r, &col, &mut json!({}), &Value::Null, &fetch, Some("ou_me")).unwrap();
    let store = Todos::new(r);
    let pending = || crate::work::proposals::feishu_replies::pending(r, &col, &store.list("personal", false).unwrap());
    let failed = sync();
    assert_eq!((&failed["incomplete"], &failed["cursor_ok"]), (&json!(false), &json!(true)));
    assert_eq!(failed["warnings"], json!(["todo_reply_backfill: timeout"]));
    assert!(pending().is_empty());
    sync();
    assert!(pending().is_empty());
    assert_eq!(sync()["new_count"], 0);
    let evidence = pending();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].row["id"], "om_answer");
    assert_eq!(evidence[0].row["later_reply"]["content"], "好的");
    assert_eq!(inbox_rows::feishu(r, &col.inbox, 2)["window_messages"], json!([]));
    sync();
    assert_eq!(pending().len(), 1, "survives restart before triage");
    let other = s(&store.add("personal", "active", "P1", "无关任务", &json!({})).unwrap()["todo"]["id"]);
    let (bin, log) = agy_replying(
        r,
        &json!({
            "adds":[{"title":"旧回复不能建项","msg":1}],
            "updates":[{"id":other,"sec":"done","msg":1}],
            "completes":[{"id":other,"msg":1},{"id":id,"msg":2}]
        }),
    );
    let run = run_domain_triage(r, &agy_cfg(&bin), "personal", "prescreen_guard", &json!({}), "evt_history").unwrap();
    assert!(run.ok && !run.short_circuited);
    let prompt = util::read_text(&log).unwrap();
    assert!(prompt.contains("周五上线") && prompt.contains("好的") && !prompt.contains("其他群"));
    assert_eq!(store.list("personal", true).unwrap().len(), 2);
    assert_eq!(store.list("personal", false).unwrap().len(), 2);
    sync();
    assert!(pending().is_empty());
    std::fs::remove_file(r.join(triage_ledger::REVIEWED_FILE)).unwrap();
    sync();
    assert!(pending().is_empty(), "one pass survives ledger expiration");
    assert_eq!(page.get(), 3);
}

#[test]
fn feishu_history_quoted_reply_is_scoped_to_owner_source_and_unchanged_todo() {
    let (root, col, id) = historical_chat("group");
    let r = root.path();
    let store = Todos::new(r);
    let stamp = (Local::now() - Duration::days(9)).to_rfc3339();
    let fetch = |_: &str, args: &[String], _: u64| {
        Ok(if args.contains(&"--sender".to_string()) {
            assert!(args.contains(&"ou_me".into()) && args.contains(&"oc_team".into()));
            json!({"messages":[
                {"message_id":"om_other","reply_to":"om_other_parent","sender":{"id":"ou_me"},"content":"周一","create_time":stamp},
                {"message_id":"om_peer","reply_to":"om_question","sender":{"id":"ou_peer"},"content":"周二","create_time":stamp},
                {"message_id":"om_answer","reply_to":"om_question","sender":{"id":"ou_me"},"content":"周五","create_time":stamp}
            ]})
        } else {
            json!({"messages":[]})
        })
    };
    let sync =
        |col| crate::channels::sync::feishu::sync_with(r, col, &mut json!({}), &Value::Null, &fetch, Some("ou_me")).unwrap();
    let pending = || crate::work::proposals::feishu_replies::pending(r, &col, &store.list("personal", false).unwrap());
    let mut off = col.clone();
    off.config["follow_open_todo_chats"] = json!(false);
    sync(&off);
    assert!(pending().is_empty());
    sync(&col);
    let evidence = pending();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].row["id"], "om_answer");
    let (invalid, _) = agy_replying(r, &json!([]));
    let failed = run_domain_triage(r, &agy_cfg(&invalid), "personal", "prescreen_guard", &json!({}), "fail").unwrap();
    assert!(!failed.ok && !triage_ledger::was_committed(r, "fail"));
    sync(&col);
    assert_eq!(pending().len(), 1);
    store.update("personal", &id, &json!({"append_children":["还有新需求"]})).unwrap();
    assert!(pending().is_empty());
    sync(&col);
    assert!(store.get("personal", &id).unwrap().is_some_and(|t| !t.done));
}

#[test]
fn feishu_history_rechecks_new_links_once_without_replaying_old_replies_as_new() {
    for (hours, limit, prior, eligible) in [
        (24, 48, "none", true),
        (72, 48, "none", true),
        (72, 168, "none", true),
        (24, 48, "reviewed", true),
        (24, 48, "prescreened", true),
        (24, 48, "synced", true),
        (24, 48, "converted", false),
        (24, 48, "pending", true),
        (29 * 24, 48, "reviewed", true),
        (31 * 24, 48, "none", false),
        (72, 48, "pending", true),
        (72, 48, "converted", false),
    ] {
        let root = setup_domains(json!([{"id":"personal","is_default":true}]));
        let r = root.path();
        util::write_json(&r.join("config/sources.json"), &json!({"version":2,"connections":[
            {"id":"fs","kind":"feishu","enabled":true,"config":{"profile":"p","collect_flags":false,"max_lookback_hours":limit}}
        ]})).unwrap();
        let store = Todos::new(r);
        let id = s(&store
            .add("personal", "triage", "P1", "确认上线时间", &json!({"children":["来源：飞书 · `om_question`"]}))
            .unwrap()["todo"]["id"]);
        let col = sources::load(r, &store.registry().unwrap()).unwrap().1.remove(0);
        let now = Local::now().fixed_offset();
        let old = now - Duration::days(40);
        let dir = r.join("inbox/personal/feishu");
        util::append_jsonl(&dir.join(format!("{}.jsonl",old.date_naive())), &[
            json!({"id":"om_question","chat_id":"oc_team","chat_name":"项目组","chat_type":"group","create_time":old.to_rfc3339()})
        ]).unwrap();
        util::write_json(&dir.join("latest.json"), &json!({"followup_chat_ids":["oc_team"]})).unwrap();
        let reply = (now - Duration::hours(hours)).to_rfc3339();
        let content = if prior == "pending" { "我晚点查一下" } else { "周五上线" };
        let fetch = |_: &str, args: &[String], _: u64| {
            Ok(if args[1] == "+messages-mget" {
                json!({"messages":[{"message_id":"om_question","create_time":old.to_rfc3339(),"thread_replies":[
                    {"message_id":"om_answer","sender":{"id":"ou_me"},"content":content,"create_time":reply}
                ]}]})
            } else {
                json!({"messages":[]})
            })
        };
        let mut seen = json!({"feishu:p":["om_question"]});
        if prior != "none" {
            seen["feishu:p"] = json!(["om_question", "om_answer"]);
        }
        if matches!(prior, "reviewed" | "pending") {
            triage_ledger::commit_direct(r, "old", "personal", &["om_answer".into()]).unwrap();
        }
        if prior == "prescreened" {
            util::write_json(&r.join("state/event_state.json"), &json!({"prescreened_msg_ids":["om_answer"]})).unwrap();
        }
        if prior == "converted" {
            store
                .add("personal", "active", "P1", "跟进上线", &json!({"children":["来源：飞书 · `om_answer`"]}))
                .unwrap();
        }
        let cursor = json!(now.to_rfc3339());
        let mut sync = || crate::channels::sync::feishu::sync_with(r, &col, &mut seen, &cursor, &fetch, Some("ou_me")).unwrap();
        let result = sync();
        assert_eq!(result["new_count"], usize::from(prior == "none" && hours <= limit));
        let actions = if prior == "pending" {
            json!({"completes":[]})
        } else {
            json!({"completes":[{"id":id,"msg":1,"note":"已回复时间"}]})
        };
        let (bin, _) = agy_replying(r, &actions);
        let opts = Options { skip_sync: true, ..Default::default() };
        let cfg = json!({"triage_prescreen":{"active_hours":[0,23]}});
        let scan = || {
            Guard::new(r, &cfg, &opts)
                .prescreen_with(&mut |domain, src, summary, event| {
                    assert_eq!(summary["message_ids"], json!(["om_answer"]));
                    run_domain_triage(r, &agy_cfg(&bin), domain, src, summary, event.unwrap()).unwrap().ok
                })
                .unwrap()
        };
        let checked = scan();
        assert_eq!(checked["candidates"], usize::from(eligible), "{prior}, {hours}h / {limit}h");
        let todo = store.get("personal", &id).unwrap().unwrap();
        assert_eq!(todo.done, eligible && prior != "pending", "{prior}, {hours}h / {limit}h");
        assert_eq!(todo.source_ids.contains(&"om_answer".into()), todo.done);
        sync();
        assert_eq!(scan()["candidates"], 0);
        assert!(
            run_domain_triage(r, &agy_cfg("/nonexistent"), "personal", "prescreen_guard", &json!({}), "again")
                .unwrap()
                .short_circuited
        );
    }
}

/// Replies in a thread carry no `reply_to`, and the question itself can be a reply. The listing links everything to the
/// thread's first message; the answer still belongs to the latest open question before it.
#[test]
fn feishu_live_answer_links_to_the_question_inside_its_thread() {
    let (root, col, _) = historical_chat("group");
    let r = root.path();
    Todos::new(r).add("personal", "active", "P1", "另一问", &json!({"children":["来源：`om_second`"]})).unwrap();
    let (asked, later) = (minute(Duration::minutes(60)), minute(Duration::minutes(30)));
    let row = |id: &str, from: &str, at: &str, place: u32| {
        json!({"message_id":id,"thread_id":"omt","sender":{"id":from},"content":id,"create_time":at,"thread_message_position":place.to_string()})
    };
    let thread = json!([
        row("om_root", "ou_x", &asked, 0), row("om_early", "ou_me", &asked, 1), row("om_question", "ou_x", &asked, 2),
        row("om_answer", "ou_me", &asked, 3), row("om_second", "ou_x", &later, 4), row("om_reply", "ou_me", &later, 5)
    ]);
    util::append_jsonl(&r.join("inbox/personal/feishu/2026-01-01.jsonl"), &[
        json!({"id":"om_second","chat_id":"oc_team","chat_type":"group","create_time":later})
    ]).unwrap();
    let host = |i: usize| { let mut m = thread[i].clone(); m["thread_replies"] = thread.clone(); m };
    for listed in [false, true] {
        let fetch = |_: &str, args: &[String], _: u64| Ok(match args[1].as_str() {
            "+chat-messages-list" if listed => json!({"messages":[host(0)]}),
            "+messages-mget" => json!({"messages":[host(4), host(2)]}),
            _ => json!({"messages":[]}),
        });
        sync_times(r, &col, 1, &fetch);
        let doc = util::read_json(&r.join("inbox/personal/feishu/latest.json"));
        let link = |id: &str| array(&doc["window_messages"]).iter().find(|m| m["id"] == id).map(|m| s(&m["reply_to"])).unwrap_or_default();
        assert_eq!((link("om_answer"), link("om_reply")), ("om_question".into(), "om_second".into()), "root listed: {listed}");
        assert_eq!(link("om_early"), if listed { "om_root" } else { "" }, "said before the question");
    }
}

#[test]
fn feishu_history_orders_messages_within_the_minute_of_the_question() {
    let at = &minute(Duration::days(9));
    let row = |id: &str, from: &str, reply_to: &str| json!({"message_id":id,"reply_to":reply_to,"sender":{"id":from},"content":id,"create_time":at});
    let (early, question) = (row("om_early", "ou_me", ""), row("om_question", "ou_x", ""));
    let (answer, more) = (row("om_answer", "ou_me", ""), row("om_more", "ou_x", ""));
    for (kind, listing, expected) in [
        ("group", vec![row("om_quoted", "ou_me", "om_question")], Some(("om_quoted", None))),
        ("p2p", vec![early.clone(), question.clone(), answer.clone()], Some(("om_answer", None))),
        ("p2p", vec![question.clone(), answer.clone(), more.clone()], Some(("om_answer", Some("om_more")))),
        ("p2p", vec![question.clone(), more, answer], None),
        ("p2p", vec![early, question], None),
    ] {
        let (root, col, _) = historical_chat(kind);
        let r = root.path();
        forget_inbox(r);
        util::append_jsonl(&r.join("inbox/personal/feishu/2026-01-01.jsonl"), &[
            json!({"id":"om_question","chat_id":"oc_team","chat_type":kind,"create_time":at})
        ]).unwrap();
        let fetch = |_: &str, args: &[String], _: u64| Ok(
            if args.contains(&"--sender".to_string()) || args[1] == "+chat-messages-list" && kind == "p2p" { json!({"messages":listing}) } else { json!({"messages":[]}) }
        );
        sync_times(r, &col, 1, &fetch);
        let got = evidence(r, &col);
        let got = got.first().map(|m| (m["id"].as_str().unwrap(), m["later_reply"]["content"].as_str()));
        assert_eq!(got, expected, "{kind}");
    }
}

#[test]
fn feishu_history_gets_past_unknown_ids_expired_pages_and_unreadable_chats() {
    let reply = |id: &str, ago: Duration| json!({"message_id":id,"reply_to":"om_question","sender":{"id":"ou_me"},"content":"周五上线","create_time":minute(ago)});
    let answer = reply("om_answer", Duration::days(9));

    // One mistyped source among the IDs that must be looked up.
    let (root, col, _) = historical_chat("group");
    let r = root.path();
    forget_inbox(r);
    Todos::new(r).add("personal", "active", "P1", "来源有误", &json!({"children":["来源：`om_bad`"]})).unwrap();
    let fetch = |_: &str, args: &[String], _: u64| {
        if args[1] != "+messages-mget" { return Ok(json!({"messages":[]})); }
        if args[3].contains("om_bad") { return Err("Invalid ids: [om_bad]".into()); }
        Ok(json!({"messages":[{"message_id":"om_question","create_time":minute(Duration::days(12)),"thread_replies":[answer]}]}))
    };
    assert_eq!(sync_times(r, &col, 1, &fetch)["warnings"], json!([]));
    assert_eq!(evidence(r, &col)[0]["id"], "om_answer");

    // The saved page is no longer accepted: the chat is listed again from its start.
    let (root, col, _) = historical_chat("p2p");
    let r = root.path();
    let lists = std::cell::Cell::new(0);
    let fetch = |_: &str, args: &[String], _: u64| {
        if args[1] != "+chat-messages-list" { return Ok(json!({"messages":[]})); }
        if args.contains(&"--page-token".to_string()) { return Err("page token expired".into()); }
        lists.set(lists.get() + 1);
        Ok(if lists.get() == 1 { json!({"has_more":true,"page_token":"next","messages":[]}) } else { json!({"messages":[answer]}) })
    };
    sync_times(r, &col, 3, &fetch);
    assert_eq!(evidence(r, &col)[0]["id"], "om_answer");

    // A chat that cannot be read is given up, but never because the whole connection is down.
    let (root, col, _) = historical_chat("p2p");
    let r = root.path();
    let (offline, tries) = (std::cell::Cell::new(true), std::cell::Cell::new(0));
    let fetch = |_: &str, args: &[String], _: u64| {
        if args[1] == "+chat-messages-list" { tries.set(tries.get() + 1); return Err("no permission".into()); }
        if offline.get() { Err("offline".into()) } else { Ok(json!({"messages":[]})) }
    };
    sync_times(r, &col, 15, &fetch);
    assert_eq!(tries.replace(0), 15);
    offline.set(false);
    let last = sync_times(r, &col, 15, &fetch);
    assert_eq!((tries.get(), &last["warnings"], &last["incomplete"]), (10, &json!([]), &json!(false)));
}

#[test]
fn feishu_history_does_not_replace_the_turn_of_externally_closed_items() {
    let (root, col, id) = historical_chat("group");
    let r = root.path();
    let mut cfg = util::read_json(&r.join("config/sources.json"));
    cfg["connections"].as_array_mut().unwrap().push(json!({"id":"gl","kind":"gitlab","enabled":true,"config":{"base_url":"https://gitlab.example"}}));
    util::write_json(&r.join("config/sources.json"), &cfg).unwrap();
    util::write_json(&r.join("inbox/personal/gitlab/gitlab_api.json"), &json!({"api_status":"ok","stale":false,"errors":[],"todos":[],"assigned_mrs":[],"created_mrs":[],"assigned_issues":[],"recent_open_mrs":[]})).unwrap();
    let mr = "gitlab:mr:team/app!7".to_string();
    let store = Todos::new(r);
    store.add("personal", "active", "", "合并请求", &json!({"children":[todos::format_external_refs_child(&[mr]).unwrap()]})).unwrap();
    crate::channels::external_live::set_test_live(&[("gitlab:mr:team/app!7", crate::channels::external_live::LiveState::Closed)]);
    let answer = json!({"message_id":"om_answer","reply_to":"om_question","sender":{"id":"ou_me"},"content":"周五上线","create_time":minute(Duration::days(9))});
    let fetch = |_: &str, args: &[String], _: u64| Ok(json!({"messages": if args.contains(&"--sender".to_string()) { json!([answer]) } else { json!([]) }}));
    sync_times(r, &col, 1, &fetch);
    let (bin, log) = agy_replying(r, &json!({"completes":[{"id":id,"msg":1,"note":"已答复"}]}));
    let run = run_domain_triage(r, &agy_cfg(&bin), "personal", "catchup_guard", &json!({}), "evt_both").unwrap();
    assert!(run.ok && store.get("personal", &id).unwrap().unwrap().done);
    let prompt = util::read_text(&log).unwrap();
    assert!(prompt.contains("周五上线") && prompt.contains("外部已关:"), "{prompt}");
    assert_eq!(run.usage.calls, 2);
}

#[test]
fn feishu_thread_reply_reaches_triage_after_the_question_became_a_todo() {
    let root = setup_domains(json!([{"id":"work","is_default":true}]));
    let r = root.path();
    util::write_json(&r.join("config/sources.json"), &json!({"version":2,"connections":[
        {"id":"fs","kind":"feishu","enabled":true,"config":{"profile":"p","collect_flags":false}}
    ]})).unwrap();
    let store = Todos::new(r);
    let id = s(&store.add("work", "triage", "P1", "确认上线时间", &json!({"children":["来源：飞书 · `om_question`"]})).unwrap()["todo"]["id"]);
    let col = sources::load(r, &store.registry().unwrap()).unwrap().1.remove(0);
    let now = util::iso_now();
    util::write_json(&r.join("inbox/work/feishu/latest.json"), &json!({"window_messages":[
        {"id":"om_question","chat_id":"oc_team","chat_name":"项目组","chat_type":"group","create_time":now}
    ]})).unwrap();
    let fetch = |_: &str, args: &[String], _: u64| Ok(if args[1] == "+chat-messages-list" {
        json!({"messages":[{"message_id":"om_question","content":"何时上线？","thread_replies":[
            {"message_id":"om_answer","sender":{"id":"ou_me"},"content":"周五上线","create_time":now}
        ]}]})
    } else { json!({"messages":[]}) });
    let mut seen = json!({"feishu:p":["om_question"]});
    let result = crate::channels::sync::feishu::sync_with(r, &col, &mut seen, &Value::Null, &fetch, Some("ou_me")).unwrap();
    assert_eq!(result["new_count"], 1);
    let (bin, log) = agy_replying(r, &json!({"completes":[{"id":id,"msg":1,"note":"已回复时间"}]}));
    let run = run_domain_triage(r, &agy_cfg(&bin), "work", "prescreen_guard", &json!({}), "evt_reply").unwrap();
    assert!(run.ok && !run.short_circuited);
    let prompt = util::read_text(&log).unwrap();
    assert!(prompt.contains(&format!("项目组[回复待办 {id}]|我>:周五上线")) && !prompt.contains("何时上线？"));
    let todo = store.get("work", &id).unwrap().unwrap();
    assert!(todo.done && todo.source_ids.contains(&"om_answer".to_string()));
}
