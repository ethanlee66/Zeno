//! The optional parts of the protocol: `id_prefix`, `chat_aliases`, `watch`, `attachment` + `fetch`, `search`.
use super::*;
use crate::channels::attachments::{self as att, SourceAttachments};

fn all() -> Fake { Fake::with(json!({"capabilities": ["fetch", "search", "teleport"]})) }
impl Fake {
    fn asked(&self, step: &str) -> Vec<Value> { util::jsonl(&self.path().join(format!("fake/{step}s.jsonl"))) }
    fn watched(&self) -> Vec<String> { watch_files(self.path()) }
    fn mcp(&self, args: Value) -> Value {
        let msg = json!({"id": 1, "method": "tools/call", "params": {"name": "zeno_search_wechat", "arguments": args}});
        let out = crate::tools::mcp::handle(&mut Api::new(self.path()), &msg).unwrap();
        serde_json::from_str(&s(&out["result"]["content"][0]["text"])).unwrap()
    }
    /// What the attachments of message `id` are after a to-do or card referred to it.
    fn reference(&self, id: &str) -> SourceAttachments {
        let got = att::reference_with(self.path(), id, "work", &|_: &[String], _: &Path| -> Result<()> { panic!("no download") }).unwrap();
        assert!(fs::read_dir(self.path().join("state/attachments/_tmp")).into_iter().flatten().next().is_none(), "working directories are removed");
        got
    }
    /// Collects one message with a file; `extra` overrides its fields.
    fn file_row(&self, extra: Value) {
        let mut row = msg(1, json!({"content": "[文件] plan.pdf", "msg_type": "file", "attachment": {"key": "k1"}}));
        crate::channels::sync::merge_obj(&mut row, extra);
        self.page(0, json!([row]), false);
        self.sync();
    }
}
fn missed(a: &SourceAttachments) -> Vec<(&str, u64, &str)> { a.unavailable.iter().map(|u| (u.name.as_str(), u.size, u.reason.as_str())).collect() }
fn ids(v: &Value) -> Vec<String> { v["messages"].as_array().unwrap().iter().map(|m| s(&m["id"])).collect() }

#[test]
fn a_package_without_the_new_fields_is_unchanged() {
    let f = Fake::new();
    let app = installed(f.path()).unwrap();
    assert_eq!((app.id_prefix, app.capabilities.len()), ("wx4", 0));
    f.file_row(json!({"attachment": null}));
    let row = &f.rows()[0];
    assert!(row["id"] == "wx4:1" && row.get("attachment").is_none() && !f.path().join(WATCH_FILE).exists());
    assert_eq!(missed(&f.reference("wx4:1")), [("plan.pdf", 0, "unsupported")]);
    let out = f.mcp(json!({"domain": "work", "keyword": "plan"}));
    assert!(ids(&out) == ["wx4:1"] && out["note"] == crate::base::prompts::text(crate::base::runtime::locale(f.path()), "mcp.wechat_collected_only"), "{out}");
    assert!(f.asked("fetch").is_empty() && f.asked("search").is_empty());
    // An installation from before the fields existed.
    let path = f.path().join(APP_DIR).join("current.json");
    let mut doc = util::read_json(&path);
    for k in ["id_prefix", "capabilities"] { assert!(doc.as_object_mut().unwrap().remove(k).is_some()); }
    util::write_json(&path, &doc).unwrap();
    let app = installed(f.path()).unwrap();
    assert_eq!((app.id_prefix, app.capabilities.len()), ("wx4", 0));
    assert!(f.install(json!({"id_prefix": "wx4"})).is_ok());
}

#[test]
fn the_id_prefix_comes_from_the_package_and_stays() {
    let f = Fake::with(json!({"id_prefix": "wx3"}));
    util::write_json(&f.path().join("config/events.json"), &json!({"triage_prescreen": {"self_aliases": ["Bob"]}})).unwrap();
    f.page(0, json!([msg(1, json!({"content": "ok", "quoted": "Carol：@Bob"}))]), false);
    f.sync();
    assert_eq!((f.ids(), f.sync()["plugin_new_count"].as_u64()), (vec!["wx3:1".to_string()], Some(0)));
    // The source tells a plugin message, not its id: neither a quoted mention nor a local file is looked for.
    assert!(!Signals::load(f.path()).is_at_me(&f.rows()[0], "wechat"));
    let e = f.install(json!({"id_prefix": "wx4"})).unwrap_err();
    assert!(e.contains("wx3") && e.contains("wx4") && installed(f.path()).unwrap().id_prefix == "wx3" && f.versions().len() == 1, "{e}");
    assert!(f.install(json!({})).is_err(), "no prefix is wx4");
    // Another plugin may use its own.
    f.put("manifest.json", json!({"protocol": PROTOCOL, "id": "fake-two", "version": "0.1", "channel": "wechat"}));
    f.install(json!({"id": "fake-two"})).unwrap();
    for patch in [json!({"id_prefix": "wx5"}), json!({"id_prefix": 3}), json!({"capabilities": "fetch"}), json!({"capabilities": ["fetch", 1]})] {
        assert!(Package::open(f.path(), Kind::Collector, &f.zip(patch.clone())).is_err(), "{patch}");
    }
    let pkg = Package::open(f.path(), Kind::Collector, &f.zip(json!({"capabilities": ["search", "teleport", "search"]}))).unwrap();
    assert_eq!((pkg.capabilities, pkg.id_prefix), (vec!["search"], "wx4"));
}

#[test]
fn aliases_decide_like_the_name_and_are_shown_nowhere() {
    let f = all();
    f.policy(json!({"deny_chats": ["Casino", "Noisy"], "mention_only_chats": ["Noisy"]}));
    let long = "y".repeat(300);
    f.put("page-0.json", json!({"has_more": false, "cursor": {"n": 1}, "messages": [
        msg(1, json!({"chat_aliases": [" ", 5, " Casino club "]})),
        msg(2, json!({"chat_aliases": ["Noisy"], "content": "chatter"})), msg(3, json!({"chat_aliases": ["Noisy"], "at_me": true})),
        msg(4, json!({"chat_aliases": ["Kept secret name"], "content": "[文件] plan.pdf", "attachment": {"k": 1}})), msg(5, json!({"chat_aliases": "Casino"})),
        // Only the first eight count.
        msg(6, json!({"chat_aliases": ["a", "b", "c", "d", "e", "f", "g", "h", "Casino"]}))],
        "chats": [{"chat_name": "Team", "chat_id": "100@chatroom", "chat_type": "group", "chat_aliases": ["Kept secret name", "", long]},
            {"chat_name": "Hall", "chat_id": "7@chatroom", "chat_type": "group", "chat_aliases": ["Casino club"]}, {"chat_name": "Plain", "chat_id": "8@chatroom"}]}));
    f.sync();
    assert_eq!(f.ids(), ["wx4:3", "wx4:4", "wx4:5", "wx4:6"]);
    assert_eq!(f.rows()[0]["mention_only"], true);
    let stored = util::read_json(&f.path().join(CHATS_FILE))["chats"].clone();
    assert!(stored[0]["chat_aliases"][0] == "Kept secret name" && stored[0]["chat_aliases"].as_array().unwrap().len() == 2 && s(&stored[0]["chat_aliases"][1]).chars().count() == 201 && stored[2].get("chat_aliases").is_none(), "{stored}");

    let api = |path: &str| Api::new(f.path()).get(path, &[]).unwrap().1;
    let rules = api("/api/rules");
    let denied: Vec<_> = rules["recent_chats"].as_array().unwrap().iter().filter(|c| c["denied"] == true).map(|c| s(&c["chat_name"])).collect();
    assert_eq!(denied, ["Hall"]);
    let found = f.mcp(json!({"domain": "work", "chat": "Team"}));
    let shown = [f.traces(), rules.to_string(), api("/api/wechat/chats").to_string(), api("/api/overview").to_string(), found.to_string(), crate::setup::setup_tools::get_setup(f.path()).to_string()].concat();
    for hidden in ["Kept secret name", "Casino club", "chat_aliases"] { assert!(!shown.contains(hidden), "{hidden}"); }

    // Denied by an alias only later: what was collected is hidden too, by id and for rows that only have the name.
    f.put("search.json", json!({"error": {"state": "error", "message": "off"}}));
    let hits = || ids(&f.mcp(json!({"domain": "work", "keyword": "plan"})));
    assert_eq!(hits(), ["wx4:4"]);
    f.policy(json!({"deny_chats": ["Kept secret"]}));
    assert!(hits().is_empty());
    let got = f.reference("wx4:4");
    assert!(got.items.is_empty() && got.unavailable.is_empty() && f.asked("fetch").is_empty(), "a denied chat never starts the program");
}

/// A row without a known id is judged by every chat of that name, each on its own.
#[test]
fn chats_sharing_a_name_fail_closed() {
    let f = Fake::new();
    util::write_json(&f.path().join(CHATS_FILE), &json!({"chats": [{"chat_name": "Team", "chat_id": "1@chatroom", "chat_aliases": ["Good"]}, {"chat_name": "team", "chat_id": "2@chatroom", "chat_aliases": ["Bad"]}]})).unwrap();
    let known = KnownChats::load(f.path());
    let access = |policy: Value, id: &str| {
        f.policy(policy);
        known.access(&Policy::of_root(f.path()).unwrap().compile(), "Team", id).0
    };
    for (policy, one, two, any) in [(json!({"deny_chats": ["Bad"]}), false, true, true), (json!({"deny_chats": [], "allow_chats": ["Good"]}), false, true, true), (json!({"deny_chats": []}), false, false, false)] {
        assert_eq!((access(policy.clone(), "1@chatroom"), access(policy.clone(), "2@chatroom"), access(policy.clone(), ""), access(policy.clone(), "9@chatroom")), (one, two, any, any), "{policy}");
    }
}

#[test]
fn the_watch_list_is_that_of_the_last_complete_sync() {
    let f = Fake::new();
    let page = |n: usize, has_more: bool, watch: Value| f.put(&format!("page-{n}.json"), json!({"messages": [msg(n as u64 + 1, json!({}))], "cursor": {"n": n + 1}, "has_more": has_more, "watch": watch}));
    let wechat = || util::read_json(&f.path().join("config/sources.json"))["wechat"].clone();
    let long = format!("/{}", "x".repeat(1024));
    page(0, true, json!(["/not/the/last/page"]));
    page(1, false, json!(["/a.db", "relative.db", "/a.db", "/b\n.db", long, 5, "", "/c d.db"]));
    let res = f.sync();
    assert_eq!((f.watched(), crate::channels::wechat_api::watch_files(f.path(), &wechat())), (vec!["/a.db".to_string(), "/c d.db".into()], f.watched()));
    assert!(!res.to_string().contains("/a.db") && !f.traces().contains("/a.db"));
    // A sync that fails, or stops before the last page, tells nothing about the files.
    f.script("pull", "exit 3");
    f.sync();
    assert_eq!(f.watched().len(), 2);
    f.unscript("pull");
    f.set("max_messages_per_sync", json!(1));
    page(2, true, json!([]));
    assert_eq!((f.sync()["plugin_backlog"].as_bool(), f.watched().len()), (Some(true), 2));
    page(3, false, json!((0..80).map(|n| format!("/{n}.db")).collect::<Vec<_>>()));
    f.sync();
    assert_eq!(f.watched().len(), 64);
    f.set("enabled", json!(false));
    assert!(crate::channels::wechat_api::watch_files(f.path(), &wechat()).is_empty(), "the plugin is off");
    f.set("enabled", json!(true));
    // No field: the plugin has nothing to watch any more.
    f.sync();
    assert!(f.watched().is_empty() && f.path().join(WATCH_FILE).exists());
    f.set("enabled", json!(false));
    uninstall(f.path()).unwrap();
    assert!(!f.path().join(WATCH_FILE).exists());
}

#[test]
fn fetch_stores_the_file_the_plugin_copied() {
    let f = all();
    f.script("fetch", r#"printf 'pdf-bytes' > 1; pwd > "$D/cwd"; ls -A | wc -l > "$D/count"; echo '{"match":"exact","files":[{"path":"1","name":"../plan.pdf","modified":1766400000}]}'"#);
    f.file_row(json!({}));
    assert_eq!(f.rows()[0]["attachment"], json!({"key": "k1"}));
    // Looking at a list starts nothing and records nothing.
    let seen = att::inspect_local(f.path(), "wx4:1", "work").unwrap();
    assert!(seen.items.is_empty() && seen.unavailable.is_empty() && f.asked("fetch").is_empty() && !att::collected(f.path(), "work", "wx4:1"));
    let got = f.reference("wx4:1");
    let m = &got.items[0];
    assert_eq!((got.items.len(), m.original_name.as_str(), m.size, m.matched.kind.as_str(), missed(&got).len()), (1, "plan.pdf", 9, "exact", 0));
    let asked = &f.asked("fetch")[0];
    let at = crate::base::timestamps::parse(&f.rows()[0]["timestamp"]).unwrap().micros / 1_000_000;
    assert_eq!(*asked, json!({"attachment": {"key": "k1"}, "id": "1", "chat_id": "100@chatroom", "timestamp": at, "max_bytes": 20 * 1024 * 1024, "max_files": 5}));
    let read = |n: &str| util::read_text(&f.path().join("fake").join(n)).unwrap().trim().to_string();
    assert!(read("cwd").contains("state/attachments/_tmp/") && read("count") == "1" && f.args("fetch") == ["--account=me", "fetch"]);
    // Once is enough, and looking shows it.
    assert!(f.reference("wx4:1").items.len() == 1 && f.asked("fetch").len() == 1);
    assert_eq!(att::inspect_local(f.path(), "wx4:1", "work").unwrap().items.len(), 1);
}

#[test]
fn several_files_are_the_owners_choice() {
    let f = all();
    f.script("fetch", r#"echo a > 1; echo b > 2; echo a > 3; echo '{"match":"exact","files":[{"path":"1","name":"plan.pdf","modified":1766400000},{"path":"2","name":"plan(1).pdf"},{"path":"3","name":"same.pdf"}]}'"#);
    f.file_row(json!({}));
    let got = f.reference("wx4:1");
    let m = &got.items[0].matched;
    assert!(got.items.len() == 2 && got.items.iter().all(|i| i.matched == *m) && m.is_ambiguous() && !m.group.is_empty() && m.confidence == 0.5, "{got:?}");
    assert_eq!(m.candidates.iter().map(|c| (c.name.as_str(), c.time.clone())).collect::<Vec<_>>(), [("plan.pdf", util::unix_iso(1_766_400_000)), ("plan(1).pdf", String::new())]);
    // One file the plugin is not sure of, and one it chose by size and time.
    for (kind, stored, confidence) in [("ambiguous", "ambiguous", 1.0), ("size_time", "size_time", 0.9), ("surely", "ambiguous", 1.0)] {
        let f = all();
        f.script("fetch", &format!(r#"echo a > 1; echo '{{"match":"{kind}","files":[{{"path":"1"}}]}}'"#));
        f.file_row(json!({}));
        let got = f.reference("wx4:1");
        assert_eq!((got.items[0].original_name.as_str(), got.items[0].matched.kind.as_str(), got.items[0].matched.confidence), ("plan.pdf", stored, confidence), "{kind}");
    }
}

#[test]
fn a_missing_file_is_looked_for_again_when_it_is_referenced_again() {
    let f = all();
    f.file_row(json!({}));
    f.put("fetch.json", json!({"files": [], "reason": "not_found", "size": 12}));
    assert_eq!(missed(&f.reference("wx4:1")), [("plan.pdf", 12, "not_found")]);
    // A failing plugin is no better than a missing file, and what it says is not kept.
    for body in ["echo secret-words >&2; exit 3", "echo nonsense", "echo '{}'", "echo '{\"error\":{\"state\":\"error\",\"message\":\"secret-words\"}}'"] {
        f.script("fetch", body);
        let got = f.reference("wx4:1");
        assert!(missed(&got) == [("plan.pdf", 0, "not_found")] && !format!("{got:?}").contains("secret-words"), "{body}");
    }
    // While the plugin is off the miss stays as it is.
    f.set("enabled", json!(false));
    assert_eq!(missed(&f.reference("wx4:1")), [("plan.pdf", 0, "not_found")]);
    f.set("enabled", json!(true));
    f.script("fetch", r#"echo a > 1; echo '{"match":"exact","files":[{"path":"1","name":"plan.pdf"}]}'"#);
    let got = f.reference("wx4:1");
    assert!(got.items.len() == 1 && got.unavailable.is_empty() && f.asked("fetch").len() == 6, "{got:?}");
    // Other reasons are final.
    for reason in ["too_large", "unsupported"] {
        let f = all();
        f.file_row(json!({"content": "[图片]"}));
        f.put("fetch.json", json!({"files": [], "reason": reason, "size": 7}));
        for _ in 0..2 { assert_eq!(missed(&f.reference("wx4:1")), [("[图片]", 7, reason)]); }
        assert_eq!(f.asked("fetch").len(), 1);
    }
}

#[cfg(unix)]
#[test]
fn only_plain_files_from_the_working_directory_are_read() {
    let f = all();
    let outside = f.path().join("outside");
    fs::write(&outside, "private").unwrap();
    f.file_row(json!({}));
    let link = format!("ln -s '{}' 1; ", outside.display());
    for (setup, paths) in [(link.as_str(), vec!["1"]), ("mkdir d; echo a > d/1; ", vec!["d/1"]), ("", vec!["../../outside"]), ("", vec![".."]), ("mkdir d; ", vec!["d"]), ("", vec!["gone"]), (link.as_str(), vec!["1", "../x"])] {
        f.script("fetch", &format!("{setup}echo '{}'", json!({"match": "exact", "files": paths.iter().map(|p| json!({"path": p, "name": "plan.pdf"})).collect::<Vec<_>>()})));
        let got = f.reference("wx4:1");
        assert_eq!((got.items.len(), missed(&got).iter().map(|m| (m.0, m.2)).collect::<Vec<_>>()), (0, vec![("plan.pdf", "not_found")]), "{paths:?}");
    }
    // Zeno does not trust the plugin with the limit either.
    for paths in [r#"{"path":"1","name":"plan.pdf"}"#, r#"{"path":"1","name":"plan.pdf"},{"path":"1","name":"b.pdf"}"#] {
        let f = all();
        f.file_row(json!({}));
        f.script("fetch", &format!("dd if=/dev/zero of=1 bs=1 count=0 seek=20971521 2>/dev/null; echo '{{\"match\":\"exact\",\"files\":[{paths}]}}'"));
        assert_eq!(missed(&f.reference("wx4:1")), [("plan.pdf", 20 * 1024 * 1024 + 1, "too_large")]);
    }
}

#[test]
fn a_denied_chat_never_starts_the_program() {
    let f = all();
    f.put("fetch.json", json!({"files": []}));
    f.put("page-0.json", json!({"cursor": {"n": 1}, "has_more": false, "chats": [{"chat_name": "Shop", "chat_id": "5", "chat_type": "official"}],
        "messages": (1..=5).map(|n| msg(n, json!({"content": "[文件] a.pdf", "attachment": {}, "at_me": n == 2, "chat_name": if n == 3 { "Shop Team" } else { "Team" }, "chat_id": if n == 3 { "5" } else { "100@chatroom" }}))).collect::<Vec<_>>()}));
    f.policy(json!({"deny_chats": [], "ignore_official_accounts": false}));
    f.sync();
    let count = || f.asked("fetch").len();
    for (id, policy, started) in [
        ("wx4:1", json!({"deny_chats": ["Team"], "mention_only_chats": ["Team"]}), false), ("wx4:2", json!({"deny_chats": ["Team"], "mention_only_chats": ["Team"]}), true),
        ("wx4:3", json!({"deny_chats": [], "ignore_official_accounts": true}), false), ("wx4:4", json!({"deny_chats": ["re:("]}), false), ("wx4:5", json!({"deny_chats": ["100@chatroom"]}), false)] {
        f.policy(policy.clone());
        let before = count();
        let got = f.reference(id);
        // The names of files from denied chats are not listed either.
        assert_eq!((count() > before, got.unavailable.len()), (started, usize::from(started)), "{id} {policy}");
        assert!(att::collected(f.path(), "work", id));
    }
}

#[test]
fn attachments_need_an_object_and_a_plugin_that_can_fetch() {
    let f = all();
    f.put("fetch.json", json!({"files": []}));
    f.page(0, json!([msg(1, json!({"attachment": "text"})), msg(2, json!({"attachment": {"k": "x".repeat(2100)}})), msg(3, json!({"attachment": {}})), msg(4, json!({"content": "[文件] a.pdf"}))]), false);
    f.sync();
    assert_eq!(f.rows().iter().map(|r| r["attachment"].is_object()).collect::<Vec<_>>(), [false, false, true, false]);
    assert!(f.reference("wx4:1").unavailable.is_empty() && f.asked("fetch").is_empty(), "a text message has no file");
    assert_eq!(missed(&f.reference("wx4:3")), [("[文件]", 0, "not_found")]);
    // The plugin may know the message by its id.
    assert_eq!((missed(&f.reference("wx4:4")), &f.asked("fetch")[1]["attachment"]), (vec![("a.pdf", 0, "not_found")], &json!({})));
    // A row of another source, left with an `attachment`.
    let row = json!({"id": "wx3:77", "domain": "work", "chat_name": "Team", "source": "wxvault3", "timestamp": util::iso_now(), "content": "[文件] old.pdf", "attachment": {"k": 1}});
    util::append_jsonl(&f.path().join(format!("inbox/wechat/processed-{}.jsonl", Local::now().format("%Y-%m-%d"))), &[row]).unwrap();
    assert_eq!((missed(&f.reference("wx3:77")), &f.asked("fetch")[2]["id"]), (vec![("old.pdf", 0, "not_found")], &json!("77")));
    // Agents get the message, not what the plugin needs to find the file.
    let inbox = crate::tools::mcp::handle(&mut Api::new(f.path()), &json!({"id": 1, "method": "tools/call", "params": {"name": "zeno_get_inbox", "arguments": {"domain": "work"}}})).unwrap().to_string();
    assert!(inbox.contains("wx4:3") && !inbox.contains("attachment\\\""), "{inbox}");

    let f = Fake::with(json!({"capabilities": ["search"]}));
    f.file_row(json!({}));
    assert_eq!(missed(&f.reference("wx4:1")), [("plan.pdf", 0, "unsupported")]);
}

#[test]
fn search_results_take_the_way_of_collected_messages() {
    let f = all();
    f.policy(json!({"deny_chats": ["Casino", "Noisy"], "mention_only_chats": ["Noisy"]}));
    let key = format!("sk-{}", "a1b2".repeat(6));
    let at = |n: i64| 1_766_400_000 + n;
    f.put("search.json", json!({"messages": [
        msg(1, json!({"timestamp": at(1), "content": "Rollout one", "attachment": {"k": 1}, "chat_aliases": ["Hidden name"]})), msg(2, json!({"timestamp": at(5), "content": "rollout two", "at_me": true})),
        msg(2, json!({"timestamp": at(5), "content": "rollout two"})), msg(3, json!({"chat_name": "Mum", "chat_id": "m", "chat_type": "p2p", "content": "rollout at home"})),
        msg(4, json!({"chat_name": "Casino", "content": "rollout denied"})), msg(5, json!({"chat_name": "Team x", "chat_aliases": ["Casino"], "content": "rollout alias"})),
        msg(6, json!({"chat_name": "Noisy Team", "content": "rollout chatter"})), msg(7, json!({"timestamp": at(3), "content": format!("token {key}")})), msg(8, json!({"timestamp": at(4), "chat_name": "Team rollout", "content": "hi"})), msg(9, json!({"id": "x"}))]}));
    let find = |args: Value| { let mut a = json!({"domain": "work"}); crate::channels::sync::merge_obj(&mut a, args); f.mcp(a) };
    let out = find(json!({"keyword": "ROLLOUT", "chat": " Te ", "since": "7d", "limit": 10}));
    assert_eq!((ids(&out), &out["count"], &out["chat"], out.get("note")), (vec!["wx4:2".to_string(), "wx4:8".into(), "wx4:1".into()], &json!(3), &json!("Te"), None), "{out}");
    assert_eq!(out["messages"][0], json!({"id": "wx4:2", "timestamp": util::unix_iso(at(5)), "chat_name": "Team", "chat_type": "group", "sender": "Alice", "direction": "in", "content": "rollout two", "at_me": true}));
    assert!(!out.to_string().contains("Hidden name"));
    let asked = &f.asked("search")[0];
    assert!(asked["keyword"] == "ROLLOUT" && asked["chat"] == "Te" && asked["limit"] == 1000 && (Local::now().timestamp() - 7 * 86400 - asked["since"].as_i64().unwrap()).abs() < 60, "{asked}");
    // What redaction removed cannot be confirmed by searching for it.
    assert!(ids(&find(json!({"keyword": key}))).is_empty());
    assert_eq!(ids(&find(json!({"keyword": "rollout", "limit": 1}))), ["wx4:2"]);
    // Without a keyword: the newest, in the order they were written.
    let last = find(json!({"chat": "Team", "limit": 3, "since": "all"}));
    assert_eq!((ids(&last), f.asked("search").last().unwrap()["since"].as_i64()), (vec!["wx4:7".to_string(), "wx4:8".into(), "wx4:2".into()], Some(0)));
    assert!(!last.to_string().contains(&key));
    assert_eq!(ids(&f.mcp(json!({"domain": "personal", "keyword": "rollout"}))), ["wx4:3"]);
    // Nothing is stored: the same messages are still new to a sync.
    assert!(f.rows().is_empty() && f.cursor().is_null() && !f.path().join("state/seen_ids.json").exists());
    f.page(0, json!([msg(2, json!({}))]), false);
    assert_eq!(f.sync()["plugin_new_count"], 1);
}

#[test]
fn a_failing_search_falls_back_to_what_was_collected() {
    let f = all();
    f.page(0, json!([msg(1, json!({"content": "rollout plan"}))]), false);
    f.sync();
    let hint = crate::base::prompts::text(crate::base::runtime::locale(f.path()), "mcp.wechat_live_failed");
    for body in ["echo private-text >&2; exit 3", "echo '{\"error\":{\"state\":\"error\",\"message\":\"private-text\"}}'", "echo '{\"messages\":5}'"] {
        f.script("search", body);
        let out = f.mcp(json!({"domain": "work", "keyword": "rollout"}));
        assert!(ids(&out) == ["wx4:1"] && s(&out["note"]).starts_with(hint) && s(&out["note"]).contains("zeno_search_history") && !out.to_string().contains("private-text"), "{body}: {out}");
    }
    // An unreadable policy shows nothing, and the program is not asked.
    let asked = f.asked("search").len();
    fs::write(f.path().join("config/wechat_policy.json"), "{").unwrap();
    assert!(matches!(search(f.path(), "work", "rollout", "", 0, 5, 5.0), Some(Err(_))) && f.asked("search").len() == asked);
    f.policy(json!({}));
    // Off, or WeChat off: not started.
    f.set("enabled", json!(false));
    assert!(search(f.path(), "work", "rollout", "", 0, 5, 5.0).is_none());
    assert!(search(Fake::new().path(), "work", "rollout", "", 0, 5, 5.0).is_none());
}

/// The plugin cannot leave denied chats out, so their matches must not use up the answer.
#[test]
fn busy_denied_chats_do_not_push_search_results_out() {
    let f = all();
    f.policy(json!({"deny_chats": ["Casino"]}));
    let now = Local::now().timestamp();
    let mut rows: Vec<Value> = (0..600).map(|i| msg(1000 + i, json!({"timestamp": now - i as i64, "chat_name": "Casino", "chat_id": "9@chatroom", "content": "rollout"}))).collect();
    rows.push(msg(7, json!({"timestamp": now - 86400, "content": "rollout plan"})));
    f.put("search.json", json!({"messages": rows}));
    // Like a real plugin: the newest `limit` matches only.
    f.script("search", r#"n=$(printf '%s' "$IN" | sed -n 's/.*"limit":\([0-9]*\).*/\1/p'); if [ "$n" -gt 600 ]; then cat "$D/search.json"; else echo '{"messages":[]}'; fi"#);
    assert_eq!(ids(&f.mcp(json!({"domain": "work", "keyword": "rollout", "limit": 5}))), ["wx4:7"]);
}
