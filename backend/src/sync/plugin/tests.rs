use super::{host::{PROTOCOL, STATE_DIR}, install::{APP_DIR, install, installed, uninstall}, *};
use crate::{api::Api, doc_extract::test_zip, plugin_package::{Kind, Package}, sync::{Options, run, wechat::Backfill}, testkit::root_with_domains, wechat_policy};
use std::fs;
use tempfile::TempDir;

/// A root whose plugin answers from files in `<root>/fake`: `manifest.json`, `check.json`, `page-<cursor.n>.json` (a
/// missing page = nothing new), or `<step>.sh` sourced instead. Every pull input is appended to `pulls.jsonl`, the
/// arguments of the last call are in `args-<step>`. The program is installed from a real package.
struct Fake { root: TempDir }
/// A package with these `(path, bytes, executable)` files; `patch` overrides `plugin.json` fields.
fn package(files: &[(&str, &[u8], bool)], patch: Value) -> Vec<u8> { zipped("", files, &descriptor(files, patch)) }
fn descriptor(files: &[(&str, &[u8], bool)], patch: Value) -> Value {
    let mut doc = json!({"protocol": PROTOCOL, "channel": "wechat", "id": "fake-one", "label": "Fake", "version": "0.1", "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "command": files[0].0,
        "files": files.iter().map(|(p, b, x)| json!({"path": p, "sha256": util::sha256(b, 64), "executable": x})).collect::<Vec<_>>(),
        "options": [{"key": "account", "label": "Account", "type": "choice"}, {"key": "data-dir", "label": "Data folder", "type": "text", "help": "Only when moved"}]});
    crate::sync::merge_obj(&mut doc, patch);
    doc
}
fn zipped(prefix: &str, files: &[(&str, &[u8], bool)], descriptor: &Value) -> Vec<u8> {
    let named: Vec<(String, Vec<u8>)> = std::iter::once((format!("{prefix}plugin.json"), descriptor.to_string().into_bytes())).chain(files.iter().map(|(p, b, _)| (format!("{prefix}{p}"), b.to_vec()))).collect();
    test_zip::build(&named.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect::<Vec<_>>(), true)
}
/// Every path below `dir`, sorted.
fn tree(dir: &Path) -> Vec<String> {
    let mut out = vec![];
    for e in fs::read_dir(dir).into_iter().flatten().flatten() { out.push(e.path().display().to_string()); if e.path().is_dir() { out.extend(tree(&e.path())); } }
    out.sort();
    out
}
impl Fake {
    fn new() -> Self {
        let root = root_with_domains(json!([{"id": "work", "isolation": "strict"}, {"id": "personal", "is_default": true}]));
        let fake = Self { root };
        fake.put("manifest.json", json!({"protocol": PROTOCOL, "id": "fake-one", "label": "Fake", "version": "0.1", "channel": "wechat"}));
        fake.put("check.json", json!({"state": "ready"}));
        fake.install(json!({})).unwrap();
        fake.sources(json!({"enabled": true, "options": {"account": "me"}}));
        util::write_json(&fake.path().join("inbox/wechat/buckets.json"), &json!({"default_bucket": "me", "buckets": {"me": {"domain": "personal"}, "dev": {"domain": "work", "chat_keywords": ["Team"]}}})).unwrap();
        fake
    }
    fn program(&self) -> String {
        format!(r#"#!/bin/sh
D='{}'
for step; do :; done
printf '%s\n' "$@" > "$D/args-$step"
if [ "$step" = pull ]; then IN=$(cat); printf '%s\n' "$IN" >> "$D/pulls.jsonl"; fi
if [ -f "$D/$step.sh" ]; then . "$D/$step.sh"; exit $?; fi
case "$step" in
manifest) cat "$D/manifest.json" ;;
check) cat "$D/check.json" ;;
pull) n=$(printf '%s' "$IN" | sed -n 's/.*"n":\([0-9]*\).*/\1/p'); f="$D/page-${{n:-0}}.json"
  if [ -f "$f" ]; then cat "$f"; else printf '{{"messages":[],"cursor":{{"n":%s}},"has_more":false}}' "${{n:-0}}"; fi ;;
esac
"#, self.path().join("fake").display())
    }
    /// The program's package; `patch` overrides `plugin.json` fields.
    fn zip(&self, patch: Value) -> Vec<u8> { package(&[("bin/collector.sh", self.program().as_bytes(), true), ("LICENSE.txt", b"free", false)], patch) }
    fn install(&self, patch: Value) -> Result<Value> { let zip = self.zip(patch); install(self.path(), &zip, &util::sha256(&zip, 64)) }
    /// Installs `version`, with a program that says so.
    fn upgrade(&self, version: &str) -> Result<Value> {
        self.put("manifest.json", json!({"protocol": PROTOCOL, "id": "fake-one", "label": "Fake", "version": version, "channel": "wechat"}));
        self.install(json!({"version": version}))
    }
    fn args(&self, step: &str) -> Vec<String> { util::read_text(&self.path().join(format!("fake/args-{step}"))).unwrap().lines().map(String::from).collect() }
    fn versions(&self) -> Vec<String> { let mut v: Vec<_> = fs::read_dir(self.path().join(APP_DIR)).unwrap().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(); v.sort(); v }
    fn path(&self) -> &Path { self.root.path() }
    fn put(&self, name: &str, v: Value) { util::write_json(&self.path().join("fake").join(name), &v).unwrap(); }
    fn script(&self, step: &str, body: &str) { fs::write(self.path().join(format!("fake/{step}.sh")), body).unwrap(); }
    fn unscript(&self, step: &str) { fs::remove_file(self.path().join(format!("fake/{step}.sh"))).unwrap(); }
    fn sources(&self, plugin: Value) { util::write_json(&self.path().join("config/sources.json"), &json!({"version": 2, "connections": [], "wechat": {"enabled": true, "plugin": plugin}})).unwrap(); }
    fn set(&self, key: &str, v: Value) {
        let path = self.path().join("config/sources.json");
        let mut doc = util::read_json(&path);
        doc["wechat"]["plugin"][key] = v;
        util::write_json(&path, &doc).unwrap();
    }
    fn policy(&self, v: Value) { util::write_json(&self.path().join("config/wxvault3.json"), &v).unwrap(); }
    fn page(&self, n: usize, messages: Value, has_more: bool) { self.put(&format!("page-{n}.json"), json!({"messages": messages, "cursor": {"n": n + 1}, "has_more": has_more})); }
    fn sync(&self) -> Value { run(self.path(), &Options { only: "wechat".into(), lock_wait: Some(0.0), ..Default::default() }).unwrap()["sources"]["wechat"].clone() }
    fn cursor(&self) -> Value { util::read_json(&self.path().join("state/sync_status.json"))["cursors"]["wechat_plugin"].clone() }
    fn rewind(&self, v: Value) {
        let path = self.path().join("state/sync_status.json");
        let mut doc = util::read_json(&path);
        doc["cursors"]["wechat_plugin"] = v;
        util::write_json(&path, &doc).unwrap();
    }
    fn rows(&self) -> Vec<Value> { util::jsonl(&self.path().join(format!("inbox/wechat/processed-{}.jsonl", Local::now().format("%Y-%m-%d")))) }
    fn ids(&self) -> Vec<String> { self.rows().iter().map(|r| s(&r["id"])).collect() }
    fn pulls(&self) -> Vec<Value> { util::jsonl(&self.path().join("fake/pulls.jsonl")) }
    /// Everything a sync persists or reports.
    fn traces(&self) -> String {
        ["state/sync_status.json", "state/seen_ids.json", "inbox/wechat/latest.json", "inbox/personal/wechat_today.json", "inbox/work/wechat_today.json"].iter()
            .map(|p| util::read_text(&self.path().join(p)).unwrap_or_default()).chain(self.rows().iter().map(Value::to_string)).collect()
    }
}
fn msg(id: u64, extra: Value) -> Value {
    let mut m = json!({"id": id.to_string(), "timestamp": Local::now().timestamp(), "chat_id": "100@chatroom", "chat_name": "Team", "chat_type": "group",
        "sender": "Alice", "direction": "in", "msg_type": "text", "content": format!("message {id}")});
    crate::sync::merge_obj(&mut m, extra);
    m
}

#[test]
fn pages_are_committed_and_replays_are_dropped() {
    let f = Fake::new();
    f.page(0, json!([msg(1, json!({})), msg(2, json!({"direction": "out", "sender": "", "at_me": true}))]), true);
    f.page(1, json!([msg(3, json!({"chat_name": "Mum", "chat_id": "wxid_mum", "chat_type": "p2p", "content": "dinner?"})), msg(3, json!({}))]), false);
    let res = f.sync();
    assert_eq!((&res["status"], &res["plugin_state"], &res["plugin_new_count"], &res["new_count"], &res["plugin_backlog"]), (&json!("ok"), &json!("ready"), &json!(3), &json!(3), &json!(false)), "{res}");
    assert!(res.get("plugin_cursor").is_none());
    assert_eq!(f.cursor(), json!({"command_id": "fake-one", "cursor": {"n": 2}}));
    let rows = f.rows();
    assert_eq!(f.ids(), ["wx4:1", "wx4:2", "wx4:3"]);
    assert_eq!((&rows[0]["domain"], &rows[2]["domain"], &rows[0]["source"], &rows[0]["chat_username"]), (&json!("work"), &json!("personal"), &json!("plugin"), &json!("100@chatroom")));
    // The owner's own message stays outgoing and is never a mention of the owner, so triage does not flag it.
    assert_eq!((&rows[1]["direction"], &rows[1]["at_me"], &rows[1]["sender"]), (&json!("out"), &json!(false), &json!("我")));
    assert_eq!((Signals::default().classify(&rows[1], "wechat"), Signals::default().classify(&rows[2], "wechat")), (None, Some("wechat_p2p_in")));
    // First pull: no cursor but `since`; later pulls continue from the committed one.
    let pulls = f.pulls();
    let since = pulls[0]["since"].as_i64().unwrap();
    assert!(pulls[0]["cursor"].is_null() && (Local::now().timestamp() - 24 * 3600 - since).abs() < 60 && pulls[1]["cursor"] == json!({"n": 1}));
    // At-least-once delivery: an older cursor replays the same messages.
    f.rewind(json!({"command_id": "fake-one", "cursor": {"n": 0}}));
    assert_eq!((f.sync()["plugin_new_count"].as_u64(), f.rows().len(), f.cursor()["cursor"]["n"].as_u64()), (Some(0), 3, Some(2)));
    // A sync killed after writing its page has saved neither seen ids nor the cursor.
    fs::remove_file(f.path().join("state/seen_ids.json")).unwrap();
    f.rewind(Value::Null);
    assert_eq!((f.sync()["plugin_new_count"].as_u64(), f.rows().len()), (Some(0), 3));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(f.path().join(STATE_DIR)).unwrap().permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn batch_limit_leaves_a_backlog_and_a_new_plugin_starts_over() {
    let f = Fake::new();
    f.set("max_messages_per_sync", json!(2));
    f.page(0, json!([msg(1, json!({})), msg(2, json!({}))]), true);
    f.page(1, json!([msg(3, json!({}))]), false);
    let res = f.sync();
    assert_eq!((&res["plugin_new_count"], &res["plugin_backlog"], f.pulls()[0]["limit"].as_u64()), (&json!(2), &json!(true), Some(2)));
    let res = f.sync();
    assert_eq!((&res["plugin_new_count"], &res["plugin_backlog"]), (&json!(1), &json!(false)));
    f.put("manifest.json", json!({"protocol": PROTOCOL, "id": "fake-two", "channel": "wechat"}));
    f.sync();
    assert!(f.pulls().iter().filter(|p| p["cursor"].is_null()).count() == 2, "another manifest id starts from `since`");
    assert_eq!((f.cursor()["command_id"].clone(), f.rows().len()), (json!("fake-two"), 3));
}

/// A busy denied chat must not use the batch up: allowed messages behind it arrive in the same sync.
#[test]
fn dropped_rows_do_not_count_towards_the_batch() {
    let f = Fake::new();
    f.policy(json!({"deny_chats": ["Casino"]}));
    f.set("max_messages_per_sync", json!(3));
    for n in 0..4 { f.page(n, json!((0..3).map(|i| msg((n * 10 + i) as u64 + 1, json!({"chat_name": "Casino"}))).collect::<Vec<_>>()), true); }
    f.page(4, json!([msg(50, json!({})), msg(51, json!({}))]), true);
    f.page(5, json!([msg(60, json!({})), msg(61, json!({}))]), true);
    f.page(6, json!([msg(70, json!({}))]), false);
    let res = f.sync();
    // Pages are not cut, so the batch may end above the maximum; then it stops.
    assert_eq!((&res["plugin_new_count"], &res["plugin_backlog"], f.pulls().len()), (&json!(4), &json!(true), 6), "{res}");
    assert_eq!(f.sync()["plugin_new_count"], 1);
}

#[test]
fn mention_only_chats_without_an_alias_are_reported() {
    let f = Fake::new();
    f.policy(json!({"deny_chats": ["Noisy", "Mum"], "mention_only_chats": ["Noisy", "Mum"]}));
    let page = |f: &Fake, n: usize| f.page(n, json!([
        msg(n as u64 * 10 + 1, json!({"chat_name": "Noisy", "content": "@bob ping"})), msg(n as u64 * 10 + 2, json!({"chat_name": "Noisy", "content": "@bob plugin says no", "at_me": false})),
        msg(n as u64 * 10 + 3, json!({"chat_name": "Noisy", "direction": "out"})), msg(n as u64 * 10 + 4, json!({"chat_name": "Mum", "chat_type": "p2p"}))]), false);
    let check = || test_api(f.path(), &json!({"options": {}})).unwrap().1["check"].clone();
    f.put("check.json", json!({"state": "ready"}));
    page(&f, 0);
    // Only the message an alias could have decided counts; the text itself is not quoted.
    let res = f.sync();
    let warnings = res["warnings"].as_array().unwrap();
    assert!(res["status"] == "ok" && res["plugin_new_count"] == 0 && warnings.len() == 1 && s(&warnings[0]).contains("self_aliases") && s(&warnings[0]).contains(" 1 ") && !s(&warnings[0]).contains("ping"), "{res}");
    assert!(check()["state"] == "ready" && s(&check()["warnings"][0]).contains("self_aliases"));
    util::write_json(&f.path().join("config/events.json"), &json!({"triage_prescreen": {"self_aliases": ["Bob"]}})).unwrap();
    page(&f, 1);
    let res = f.sync();
    assert!(res["plugin_new_count"] == 1 && res["warnings"].is_null() && check()["warnings"] == json!([]), "{res}");
}

/// A reply that quotes an older "@me" is not a mention, neither at intake nor in the triage pre-screen.
#[test]
fn quoted_mentions_do_not_count() {
    let f = Fake::new();
    f.policy(json!({"deny_chats": ["Noisy"], "mention_only_chats": ["Noisy"]}));
    util::write_json(&f.path().join("config/events.json"), &json!({"triage_prescreen": {"self_aliases": ["Bob"]}})).unwrap();
    let phone = format!("138{}", "12345678");
    f.page(0, json!([
        msg(1, json!({"content": "fine by me", "quoted": format!("Carol：@Bob @所有人 call {phone}")})), msg(2, json!({"content": "@Bob see below", "quoted": "Carol：hi"})),
        msg(3, json!({"chat_name": "Noisy", "content": "ok", "quoted": "Carol：@Bob ping"})), msg(4, json!({"chat_name": "Noisy", "content": "@Bob ok", "quoted": "Carol：ping"})),
        msg(5, json!({"content": "", "quoted": "Carol：@Bob"})), msg(6, json!({"content": " ", "quoted": " "}))]), false);
    let res = f.sync();
    assert!(res["warnings"].is_null() && f.ids() == ["wx4:1", "wx4:2", "wx4:4", "wx4:5"], "{res}");
    let (rows, signals) = (f.rows(), Signals::load(f.path()));
    assert_eq!(rows.iter().map(|r| (r["at_me"] == true, signals.is_at_me(r, "wechat"))).collect::<Vec<_>>(), [(false, false), (true, true), (true, true), (false, false)]);
    assert!(rows[0]["at_all"] == false && s(&rows[0]["content"]).starts_with("fine by me\n引用：Carol：@Bob") && !s(&rows[0]["content"]).contains(&phone), "{}", rows[0]);
    assert_eq!(rows[3]["content"], "引用：Carol：@Bob");
}

#[test]
fn policy_filters_apply_before_anything_is_written() {
    let f = Fake::new();
    f.policy(json!({"deny_chats": ["Casino", "200@chatroom", "Noisy"], "mention_only_chats": ["Noisy"], "ignore_filehelper": true}));
    util::write_json(&f.path().join("config/events.json"), &json!({"triage_prescreen": {"self_aliases": ["Bob"]}})).unwrap();
    // Assembled so the export leak scan does not take it for a real number.
    let phone = format!("138{}", "12345678");
    f.put("page-0.json", json!({"has_more": false, "cursor": {"n": 1}, "messages": [
        msg(1, json!({"chat_name": "Casino club", "content": "denied-by-name"})),
        msg(2, json!({"chat_name": "Renamed", "chat_id": "200@chatroom", "content": "denied-by-id"})),
        msg(3, json!({"chat_name": "Noisy", "content": "chatter-dropped"})),
        msg(4, json!({"chat_name": "Noisy", "content": "kept ping", "at_me": true})),
        msg(5, json!({"chat_name": "Noisy", "content": "@bob kept alias"})),
        msg(6, json!({"chat_name": "Noisy", "content": "@bob but the plugin knows better", "at_me": false})),
        msg(7, json!({"chat_name": "Shop", "chat_type": "official", "content": "official-dropped"})),
        msg(8, json!({"chat_name": "File Transfer", "chat_id": "filehelper", "chat_type": "p2p", "content": "filehelper-dropped"})),
        msg(9, json!({"msg_type": "system", "content": "system-dropped"})),
        msg(10, json!({"content": format!("call {phone} Bearer abcdefghijklmnopqrstu")})),
        msg(11, json!({"content": "@所有人 hi"})),
        msg(12, json!({"content": "x".repeat(4000)}))],
        "chats": [
            {"chat_name": "Team", "chat_id": "100@chatroom", "chat_type": "group", "last_at": 1766400000},
            {"chat_name": "Casino club", "chat_id": "1@chatroom", "chat_type": "group", "last_at": 1766400001},
            {"chat_name": "Renamed", "chat_id": "200@chatroom", "chat_type": "group"},
            {"chat_name": "Noisy", "chat_id": "3@chatroom", "chat_type": "group"},
            {"chat_name": "Shop", "chat_id": "gh_shop", "chat_type": "official"}, {"chat_name": "File Transfer", "chat_id": "filehelper", "chat_type": "system"}]}));
    let res = f.sync();
    assert_eq!((res["status"].as_str(), f.ids()), (Some("ok"), ["wx4:4", "wx4:5", "wx4:10", "wx4:11", "wx4:12"].map(String::from).to_vec()), "{res}");
    let rows = f.rows();
    assert!(rows[0]["mention_only"] == true && rows[0]["at_me"] == true && rows[1]["at_me"] == true && rows[2].get("mention_only").is_none());
    assert!(rows[3]["at_all"] == true && rows[3]["at_me"] == false && s(&rows[4]["content"]).len() == 3000);
    let traces = f.traces();
    for secret in ["denied-by", "-dropped", &phone, "abcdefghijklmnopqrstu", "knows better", "gh_shop"] { assert!(!traces.contains(secret), "{secret}"); }

    // The routing page lists the plugin's chats, flagged with the current policy.
    let (_, page) = crate::wechat_api::get_rules(f.path()).unwrap();
    let chats: Vec<_> = page["recent_chats"].as_array().unwrap().iter().map(|c| (s(&c["chat_name"]), c["denied"] == true, c["mention_only"] == true, s(&c["domain"]))).collect();
    assert_eq!((page["recent_chats_source"].as_str(), chats[0].0.as_str()), (Some("plugin"), "Casino club"));
    assert_eq!((&page["plugin"]["enabled"], &page["plugin"]["state"]), (&json!(true), &json!("ready")));
    assert!(chats.contains(&("Team".into(), false, false, "work".into())) && chats.contains(&("Noisy".into(), true, true, "personal".into())) && chats.iter().any(|c| c.0 == "Renamed" && c.1), "{chats:?}");
    assert_eq!(chats.len(), 4);
    // The chat setup tool shows an agent only chats whose messages it may see.
    let setup = crate::setup_tools::get_setup(f.path(), None);
    assert_eq!(setup["recent_wechat_chats"].as_array().unwrap().iter().map(|c| s(&c["chat_name"])).collect::<Vec<_>>(), ["Team", "Noisy"]);
    assert!(!setup.to_string().contains("Casino") && !setup.to_string().contains("Renamed"), "{setup}");
    let set_wechat = |on: bool| {
        let path = f.path().join("config/sources.json");
        let mut doc = util::read_json(&path);
        doc["wechat"]["enabled"] = json!(on);
        util::write_json(&path, &doc).unwrap();
    };
    set_wechat(false);
    assert!(crate::setup_tools::get_setup(f.path(), None).get("recent_wechat_chats").is_none(), "WeChat is off");
    set_wechat(true);
    // A sync without `chats` keeps the list.
    f.sync();
    assert_eq!(crate::wechat_api::get_rules(f.path()).unwrap().1["recent_chats"].as_array().unwrap().len(), 4);
}

/// The picker offers every named chat once, the routing page stays at its newest 200.
#[test]
fn the_chat_picker_lists_quiet_and_denied_chats() {
    let f = Fake::new();
    let picker = || { let (st, v) = Api::new(f.path()).get("/api/wechat/chats", &[]).unwrap(); assert_eq!((st, &v["ok"]), (200, &json!(true)), "{v}"); v };
    assert_eq!((&picker()["chats"], &picker()["source"], &picker()["plugin"]["state"]), (&json!([]), &json!("plugin"), &Value::Null), "not synced yet");
    f.policy(json!({"deny_chats": ["Casino"], "ignore_official_accounts": true}));
    let chat = |name: &str, id: &str, at: i64| json!({"chat_name": name, "chat_id": id, "chat_type": if id.ends_with("@chatroom") { "group" } else { "p2p" }, "last_at": at});
    let mut chats: Vec<Value> = (0..300).map(|i| chat(&format!("Group {i}"), &format!("{i}@chatroom"), 1_766_400_000 - i)).collect();
    chats.extend([
        chat("Casino club", "900@chatroom", 1_600_000_000), chat(" group 7 ", "901@chatroom", 1_600_000_001), chat("wxid_nameless", "wxid_nameless", 1_766_500_000),
        chat("Unknown chat", "unknown_0123456789", 1_766_500_001), chat(" ", "902@chatroom", 1_766_500_002), chat("Mum", "wxid_mum", 1_766_500_003), chat("Shop", "gh_shop", 1_766_500_004)]);
    f.put("page-0.json", json!({"messages": [], "cursor": {"n": 1}, "has_more": false, "chats": chats}));
    f.sync();
    let page = picker();
    let names: Vec<_> = page["chats"].as_array().unwrap().iter().map(|c| s(&c["chat_name"])).collect();
    let want: Vec<_> = std::iter::once("Mum".to_string()).chain((0..300).map(|i| format!("Group {i}"))).chain(["Casino club".to_string()]).collect();
    assert_eq!((names, &page["source"], &page["plugin"]["state"]), (want, &json!("plugin"), &json!("ready")));
    assert_eq!(page["chats"][0], json!({"chat_name": "Mum", "chat_type": "p2p", "last_at": util::unix_iso(1_766_500_003)}));
    assert_eq!(page["chats"][301]["chat_type"], "group");
    let rules = crate::wechat_api::get_rules(f.path()).unwrap().1;
    assert_eq!((rules["recent_chats"].as_array().unwrap().len(), &rules["recent_chats_source"]), (200, &json!("plugin")));
    // Denied names stay on the console.
    assert!(!crate::setup_tools::get_setup(f.path(), None).to_string().contains("Casino"));
}

/// Every page may repeat the list: a chat is kept once, as last reported, and chats only an earlier page had stay.
#[test]
fn chats_of_several_pages_are_merged() {
    let f = Fake::new();
    let page = |n: u64, chats: Value| json!({"messages": [msg(n, json!({}))], "cursor": {"n": n}, "has_more": n == 1, "chats": chats});
    f.put("page-0.json", page(1, json!([{"chat_name": "Old name", "chat_id": "1@chatroom", "last_at": 10}, {"chat_name": "Only here", "chat_id": "2@chatroom", "last_at": 20}])));
    f.put("page-1.json", page(2, json!([{"chat_name": "New name", "chat_id": "1@chatroom", "last_at": 30}])));
    f.sync();
    let (_, v) = Api::new(f.path()).get("/api/wechat/chats", &[]).unwrap();
    let names: Vec<_> = v["chats"].as_array().unwrap().iter().map(|c| s(&c["chat_name"])).collect();
    assert_eq!(names, ["New name", "Only here"]);
}

/// Ignored chats leave the list after it was cut, so its length alone does not show that chats are missing.
#[test]
fn a_cut_chat_list_is_marked_incomplete() {
    for (total, complete) in [(MAX_CHATS - 1, true), (MAX_CHATS + 5, false)] {
        let f = Fake::new();
        let chats: Vec<Value> = (0..total).map(|i| json!({"chat_name": format!("Chat {i}"), "chat_id": format!("{}{i}", if i < 10 { "gh_" } else { "wxid_" }), "last_at": 10})).collect();
        f.put("page-0.json", json!({"messages": [msg(1, json!({}))], "cursor": {"n": 1}, "has_more": false, "chats": chats}));
        f.sync();
        let (listed, all) = chats_of(&f);
        assert!(listed < MAX_CHATS && all == complete, "{total}: {listed} {all}");
    }
}
fn chats_of(f: &Fake) -> (usize, bool) {
    let policy = Policy::load(&wechat_policy::policy_path(f.path())).unwrap();
    let (list, complete) = chats(f.path(), &util::read_json(&f.path().join("config/sources.json"))["wechat"], &policy).unwrap();
    (list.len(), complete)
}

#[test]
fn the_chat_picker_is_empty_without_a_source() {
    let dir = util::test_root();
    // Never the snapshot of this machine.
    util::write_json(&dir.path().join("config/wxvault3.json"), &json!({"deny_chats": ["Casino"], "data_dir": dir.path().join("vault")})).unwrap();
    let (st, v) = Api::new(dir.path()).get("/api/wechat/chats", &[]).unwrap();
    assert_eq!((st, v), (200, json!({"ok": true, "chats": [], "source": null, "plugin": {"enabled": false, "state": "disabled"}})));
}

#[test]
fn an_invalid_pattern_denies_everything() {
    let dir = util::test_root();
    let path = dir.path().join("p.json");
    util::write_json(&path, &json!({"deny_chats": [], "allow_chats": ["re:("]})).unwrap();
    let rules = Policy::load(&path).unwrap().compile();
    assert!(rules.invalid() && rules.access(&["Team", "1@chatroom"]) == (true, false));
    util::write_json(&path, &json!({"deny_chats": [], "allow_chats": ["7@chatroom"]})).unwrap();
    let rules = Policy::load(&path).unwrap().compile();
    assert_eq!((rules.access(&["Any", "7@chatroom"]), rules.access(&["Any", "8@chatroom"]), rules.access(&["Any", ""])), ((false, false), (true, false), (true, false)));
}

#[test]
fn bad_rows_are_skipped_with_a_count() {
    let f = Fake::new();
    f.page(0, json!([msg(1, json!({"id": "abc"})), msg(1, json!({"id": 5})), msg(1, json!({"id": "1".repeat(21)})), msg(1, json!({"timestamp": 0})), msg(1, json!({"timestamp": 9e17})),
        msg(1, json!({"chat_name": " "})), msg(1, json!({"direction": "sideways"})), "text", msg(8, json!({}))]), false);
    let res = f.sync();
    assert_eq!((&res["status"], f.ids(), f.cursor()["cursor"]["n"].as_u64()), (&json!("ok"), vec!["wx4:8".to_string()], Some(1)));
    assert!(res["warnings"].as_array().unwrap().len() == 1 && s(&res["warnings"][0]).contains('8'), "{res}");
}

#[test]
fn failures_keep_the_cursor_and_the_queue_results() {
    let f = Fake::new();
    f.page(0, json!([msg(1, json!({}))]), false);
    f.sync();
    let cursor = f.cursor();
    let queue = |n: usize| util::write_json(&f.path().join(format!("inbox/wechat/queue/q{n}.json")), &json!([{"id": format!("q{n}"), "chat_name": "Team", "content": "queued"}])).unwrap();
    let secret = "sk-abcdefghijklmnopqrstuvwxyz0123";
    let cases = [
        ("exit 3; :", "plugin_error"), ("echo 'not json'", "plugin_error"), ("echo '{\"messages\":[]}'", "plugin_error"), ("echo '{\"cursor\":{}}'", "plugin_error"),
        ("echo '{\"messages\":[],\"cursor\":{\"n\":1},\"has_more\":true}'", "plugin_error"),
        ("echo '{\"error\":{\"state\":\"setup_required\",\"message\":\"log in first\",\"hint\":\"run setup\"}}'", "setup_required"),
        ("echo '{\"error\":{\"state\":\"tool_missing\",\"message\":\"no tool\"}}'", "tool_missing"), ("echo '{\"error\":{\"state\":\"weird\"}}'", "error"),
    ];
    for (i, (body, state)) in cases.iter().enumerate() {
        queue(i);
        // Whatever the plugin printed on stdout may be message content: it is never quoted.
        f.script("pull", &format!("echo 'key {secret}' >&2\n{}\n", body.replace("exit 3; :", "echo denied-content; exit 3")));
        let res = f.sync();
        assert_eq!((&res["status"], &res["plugin_state"], &res["queue_new_count"], &res["plugin_new_count"]), (&json!("partial"), &json!(state), &json!(1), &json!(0)), "{body}: {res}");
        assert_eq!((f.cursor(), res["errors"].as_array().unwrap().len()), (cursor.clone(), 1), "{body}");
        // Structured cause only: `setup_required` needs the owner, nothing else is guessed from the text.
        assert_eq!(res["error_kind"], if *state == "setup_required" { json!("setup") } else { Value::Null });
        assert!(!f.traces().contains(secret) && !f.traces().contains("denied-content"));
    }
    f.unscript("pull");
    // A page written before the failing one keeps its cursor: the plugin may already have discarded it.
    f.rewind(json!({"command_id": "fake-one", "cursor": {"n": 5}}));
    f.page(5, json!([msg(50, json!({}))]), true);
    f.put("page-6.json", json!({"messages": "nope", "cursor": {}}));
    let res = f.sync();
    assert_eq!((&res["plugin_state"], &res["plugin_new_count"], &res["plugin_backlog"], f.cursor()["cursor"]["n"].as_u64()), (&json!("plugin_error"), &json!(1), &json!(true), Some(6)));
    // Without a program the queue is still imported.
    fs::remove_dir_all(f.path().join(APP_DIR)).unwrap();
    queue(99);
    let res = f.sync();
    assert_eq!((&res["status"], &res["plugin_state"], &res["queue_new_count"], f.cursor()["cursor"]["n"].as_u64()), (&json!("partial"), &json!("plugin_error"), &json!(1), Some(6)));
    assert!(s(&res["plugin_message"]).contains(&i18n::t(f.path(), "plugin.not_installed", &[])), "{res}");
}

/// The routing page tells "not synced yet" and "the last sync failed" from "no chats".
#[test]
fn the_routing_page_reports_the_last_sync() {
    let f = Fake::new();
    let page = || crate::wechat_api::get_rules(f.path()).unwrap().1;
    assert!(page()["plugin"]["enabled"] == true && page()["plugin"]["state"].is_null() && page()["recent_chats"] == json!([]), "{}", page());
    f.script("pull", "echo '{\"error\":{\"state\":\"error\",\"message\":\"cannot read\"}}'\n");
    f.sync();
    assert_eq!((&page()["plugin"]["state"], &page()["plugin"]["message"]), (&json!("error"), &json!("cannot read")));
}

#[test]
fn an_unwritable_inbox_does_not_mark_messages_as_seen() {
    let f = Fake::new();
    f.page(0, json!([msg(1, json!({}))]), false);
    let reg = crate::todos::Todos::new(f.path()).registry().unwrap();
    let section = util::read_json(&f.path().join("config/sources.json"))["wechat"]["plugin"].clone();
    let mut seen = json!({});
    let mut go = |write: &mut dyn FnMut(&[Value]) -> Result<()>| pull(f.path(), &section, &f.path().join("config/wxvault3.json"), &reg, &Rules::default(), &mut seen, &Value::Null, write);
    let res = go(&mut |_| Err("disk full".into()));
    assert!(res.cursor.is_none() && res.new_count == 0 && res.state == "plugin_error" && res.message.contains("disk full"));
    let res = go(&mut |rows| { assert_eq!(rows.len(), 1); Ok(()) });
    assert!(res.new_count == 1 && res.cursor.is_some());
}

#[test]
fn timeouts_and_environment_are_enforced() {
    let f = Fake::new();
    let host = Host::installed(f.path(), &json!({})).unwrap();
    f.script("pull", "sleep 20");
    let start = Instant::now();
    assert!(host.call("pull", 0.5, Some("{}")).unwrap_err().message.contains("pull") && start.elapsed() < Duration::from_secs(10));
    f.script("check", "printf '{\"protocol\":\"%s\",\"dir\":\"%s\",\"root\":\"%s\"}' \"$ZENO_COLLECTOR_PROTOCOL\" \"${ZENO_PLUGIN_STATE_DIR##*/}\" \"$ZENO_ROOT\"");
    assert_eq!(host.call("check", 10.0, None).unwrap(), json!({"protocol": "1", "dir": "wechat", "root": ""}));
}

#[test]
fn incompatible_manifests_never_pull() {
    let f = Fake::new();
    for (key, v) in [("protocol", "zeno-collector-v2"), ("channel", "mail"), ("id", "Bad Id")] {
        let mut m = json!({"protocol": PROTOCOL, "id": "fake-one", "channel": "wechat"});
        m[key] = json!(v);
        f.put("manifest.json", m);
        assert_eq!(f.sync()["plugin_state"], "plugin_error", "{key}");
    }
    assert!(f.pulls().is_empty() && f.cursor().is_null());
}

#[test]
fn both_sources_on_fail_the_sync_before_the_queue_is_read() {
    let f = Fake::new();
    let path = f.path().join("config/sources.json");
    let mut doc = util::read_json(&path);
    doc["wechat"]["wxvault3"] = json!({"enabled": true});
    util::write_json(&path, &doc).unwrap();
    util::write_json(&f.path().join("inbox/wechat/queue/q.json"), &json!([{"id": "q", "chat_name": "Team", "content": "queued"}])).unwrap();
    let res = f.sync();
    assert!(res["status"] == "error" && s(&res["errors"][0]).contains("wxvault3.enabled") && f.pulls().is_empty(), "{res}");
    f.set("enabled", json!(false));
    doc = util::read_json(&path);
    doc["wechat"]["wxvault3"]["enabled"] = json!(false);
    util::write_json(&path, &doc).unwrap();
    let res = f.sync();
    assert_eq!((&res["queue_new_count"], &res["plugin_state"]), (&json!(1), &json!("disabled")));
}

#[test]
fn backfill_is_ignored_with_a_warning() {
    let f = Fake::new();
    f.page(0, json!([msg(1, json!({}))]), false);
    let opts = Options { only: "wechat".into(), lock_wait: Some(0.0), backfill: Backfill { hours: 48, ..Default::default() } };
    let res = run(f.path(), &opts).unwrap()["sources"]["wechat"].clone();
    assert!(res["plugin_new_count"] == 1 && s(&res["warnings"][0]).contains("--backfill"), "{res}");
    assert!((Local::now().timestamp() - 24 * 3600 - f.pulls()[0]["since"].as_i64().unwrap()).abs() < 60);
}

#[test]
fn test_api_reports_the_check_without_touching_sync_state() {
    let f = Fake::new();
    let test = || { let (st, v) = Api::new(f.path()).post("/api/wechat/plugin/test", &json!({"options": {"account": "work"}})).unwrap(); assert_eq!(st, 200); v };
    f.put("check.json", json!({"state": "ready", "message": "all good"}));
    assert_eq!(test(), json!({"ok": true, "check": {"state": "ready", "message": "all good", "hint": "", "commands": [], "warnings": [], "choices": {}}, "error": null}));
    // The draft, not the saved value.
    assert_eq!(f.args("check"), ["--account=work", "check"]);
    f.put("check.json", json!({"state": "setup_required", "message": "not set up", "hint": "see https://example.com/setup/guide", "commands": ["my-tool init\nrm -rf x"], "warnings": ["old version"]}));
    let v = test();
    assert!(v["ok"] == false && v["error"].is_null() && v["check"]["hint"] == "see https://example.com/setup/guide" && v["check"]["commands"] == json!(["my-tool init rm -rf x"]), "{v}");
    f.put("check.json", json!({"error": {"state": "tool_missing", "message": "no tool", "commands": ["get-tool"]}}));
    let v = test();
    assert!(v["check"]["state"] == "tool_missing" && v["check"]["commands"] == json!(["get-tool"]) && v["error"] == "no tool");
    f.put("check.json", json!({"state": "fine"}));
    assert!(test()["error"].is_string());
    f.put("manifest.json", json!({"protocol": "zeno-collector-v2", "id": "fake-one", "channel": "wechat"}));
    let v = test();
    assert!(v["ok"] == false && v["check"].is_null() && v["error"].is_string(), "{v}");
    fs::remove_dir_all(f.path().join(APP_DIR)).unwrap();
    assert_eq!(test(), json!({"ok": false, "check": null, "error": i18n::t(f.path(), "plugin.not_installed", &[])}));
    assert!(!f.path().join("state/sync_status.json").exists() && f.pulls().is_empty());
}

#[test]
fn wx4_ids_link_todos_evidence_and_search() {
    let f = Fake::new();
    f.page(0, json!([msg(41, json!({"content": "[文件] plan.pdf"})), msg(42, json!({"content": "please review the gateway rollout"})),
        msg(43, json!({"chat_name": "Mum", "chat_id": "m", "chat_type": "p2p", "content": "gateway at home"}))]), false);
    f.sync();
    let r = f.path();
    assert!(wechat_policy::is_wechat_id("wx3:1") && wechat_policy::is_wechat_id("wx4:1") && !wechat_policy::is_wechat_id("wx5:1"));
    assert_eq!(crate::todos::source_ids("来源：微信 · `wx4:42` · `wx3:7`"), ["wx4:42", "wx3:7"]);
    let todo = crate::todos::Todos::new(r).add("work", "triage", "P1", "Review", &json!({"children": ["Source: WeChat · `wx4:42`"]})).unwrap();
    assert_eq!(todo["todo"]["source_ids"], json!(["wx4:42"]));
    assert_eq!(crate::evidence::Source::of("wx4:42"), Some(crate::evidence::Source::Wechat));
    assert_eq!(crate::outbox::infer_todo_draft_defaults(r, "work", &s(&todo["todo"]["id"])).0, "wechat");
    let (st, ctx) = crate::context::Context::new(r).query(crate::events::date(), "work", "wx4:42").unwrap();
    assert!(st == 200 && ctx["message"]["direction"] == "in", "{ctx}");
    // No local file stands behind a plugin message, in any build.
    let att = crate::attachments::inspect_local(r, "wx4:41", "work").unwrap();
    assert!(att.items.is_empty() && att.unavailable[0].reason == crate::attachments::REASON_UNSUPPORTED);
    // `zeno_search_wechat` searches what was collected, for that domain only.
    let search = |args: Value| crate::search::collected_wechat(r, "work", args["k"].as_str().unwrap_or(""), args["c"].as_str().unwrap_or(""), "7d", 10, |_| true).unwrap().into_iter().map(|m| m.doc_id).collect::<Vec<_>>();
    assert_eq!((search(json!({"k": "gateway"})), search(json!({"c": "tea"})).len(), search(json!({"k": "100%"})).len()), (vec!["wechat:wx4:42".to_string()], 2, 0));
}

/// A plugin made of one shell script, for a root without anything else.
const SCRIPT: &[(&str, &[u8], bool)] = &[("run.sh", b"#!/bin/sh\nexit 1\n", true)];

#[test]
fn every_broken_package_is_refused_with_its_reason() {
    let root = root_with_domains(json!([{"id": "me", "is_default": true}]));
    let r = root.path();
    let ok = descriptor(SCRIPT, json!({}));
    let file = |path: &str| json!({"path": path, "sha256": util::sha256(b"x", 64)});
    // `run.sh` plus these list entries, all of them packed with the content `x`.
    let listing = |paths: &[&str]| {
        let mut list = vec![ok["files"][0].clone()];
        list.extend(paths.iter().map(|p| file(p)));
        let files: Vec<(&str, &[u8], bool)> = SCRIPT.iter().copied().chain(paths.iter().map(|p| (*p, b"x".as_slice(), false))).collect();
        zipped("", &files, &descriptor(SCRIPT, json!({"files": list})))
    };
    let many: Vec<String> = (0..80).map(|n| format!("f{n}")).collect();
    let extra = |path: &'static str| { let files: Vec<(&str, &[u8], bool)> = SCRIPT.iter().copied().chain([(path, b"x".as_slice(), false)]).collect(); zipped("", &files, &ok) };
    let patched = |patch: Value| package(SCRIPT, patch);
    let option = |o: Value| patched(json!({"options": [o]}));
    let good_option = json!({"key": "a", "label": "A", "type": "text"});
    let mut damaged = patched(json!({}));
    let half = damaged.len() / 2;
    damaged.truncate(half);
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("no zip", b"hello".to_vec(), "not_zip"), ("empty", vec![], "not_zip"), ("cut off", damaged, "not_zip"),
        ("no plugin.json", test_zip::build(&[("run.sh", b"x")], true), "no_descriptor"),
        ("two folders", test_zip::build(&[("a/plugin.json", b"{}"), ("b/run.sh", b"x")], true), "no_descriptor"),
        ("two levels", test_zip::build(&[("a/b/plugin.json", b"{}")], true), "no_descriptor"),
        ("no JSON", test_zip::build(&[("plugin.json", b"{")], true), "bad_descriptor"), ("no object", test_zip::build(&[("plugin.json", b"[]")], true), "bad_descriptor"),
        ("long plugin.json", patched(json!({"note": "x".repeat(70_000)})), "bad_descriptor"),
        ("protocol", patched(json!({"protocol": "zeno-collector-v2"})), "incompatible"), ("channel", patched(json!({"channel": "mail"})), "incompatible"),
        ("runner package", patched(json!({"protocol": "zeno-runner-v1", "channel": null})), "is_runner"),
        ("other system", patched(json!({"os": if cfg!(windows) { "linux" } else { "windows" }})), "wrong_system"),
        ("other cpu", patched(json!({"arch": if cfg!(target_arch = "x86_64") { "aarch64" } else { "x86_64" }})), "wrong_system"),
        ("unknown system", patched(json!({"os": "beos"})), "bad_descriptor"), ("no arch", patched(json!({"arch": null})), "bad_descriptor"),
        ("id", patched(json!({"id": "Bad Id"})), "bad_descriptor"), ("id newline", patched(json!({"id": "a\n"})), "bad_descriptor"),
        ("version", patched(json!({"version": " "})), "bad_descriptor"), ("label", patched(json!({"label": 1})), "bad_descriptor"),
        ("files", patched(json!({"files": []})), "bad_descriptor"), ("files type", patched(json!({"files": {}})), "bad_descriptor"),
        ("sha256", patched(json!({"files": [{"path": "run.sh", "sha256": "abc", "executable": true}]})), "bad_descriptor"),
        ("executable type", patched(json!({"files": [{"path": "run.sh", "sha256": ok["files"][0]["sha256"], "executable": "yes"}]})), "bad_descriptor"),
        ("command unlisted", patched(json!({"command": "other.sh"})), "bad_descriptor"), ("command path", patched(json!({"command": "/bin/sh"})), "bad_descriptor"),
        ("command not executable", package(&[("run.sh", b"x", false)], json!({})), "bad_descriptor"),
        ("option key", option(json!({"key": "A", "label": "A", "type": "text"})), "bad_descriptor"), ("option type", option(json!({"key": "a", "label": "A", "type": "secret"})), "bad_descriptor"),
        ("option label", option(json!({"key": "a", "type": "text"})), "bad_descriptor"), ("options type", patched(json!({"options": {}})), "bad_descriptor"),
        ("option twice", patched(json!({"options": [good_option, good_option]})), "bad_descriptor"),
        ("nine options", patched(json!({"options": (0..9).map(|n| json!({"key": format!("k{n}"), "label": "K", "type": "text"})).collect::<Vec<_>>()})), "bad_descriptor"),
        ("parent folder", listing(&["../x"]), "bad_path"), ("parent inside", listing(&["a/../x"]), "bad_path"), ("absolute", listing(&["/etc/x"]), "bad_path"),
        ("backslash", listing(&["a\\x"]), "bad_path"), ("drive", listing(&["C:x"]), "bad_path"), ("hidden", listing(&[".env"]), "bad_path"), ("space", listing(&["a b"]), "bad_path"),
        ("same name but case", listing(&["Data", "data"]), "bad_path"), ("plugin.json again", listing(&["Plugin.json"]), "bad_path"),
        ("unlisted", extra("more.txt"), "unlisted_file"), ("unlisted parent", extra("../more.txt"), "bad_path"),
        ("missing", zipped("", &[], &ok), "missing_file"), ("changed", zipped("", &[("run.sh", b"other", true)], &ok), "changed_file"),
        ("too many", listing(&many.iter().map(String::as_str).collect::<Vec<_>>()), "too_many_files"),
        ("too large", vec![0; MAX_ZIP_BYTES + 1], "zip_too_large"),
    ];
    let before = tree(r);
    for (what, zip, key) in cases {
        let got = Package::open(r, Kind::Collector, &zip).err().unwrap_or_else(|| panic!("{what}: accepted"));
        // The fixed part of the message in front of its first placeholder.
        let raw = i18n::t(r, &format!("plugin.{key}"), &[]);
        assert!(got.starts_with(raw.split('{').next().unwrap()), "{what}: {got}");
        assert!(install(r, &zip, &util::sha256(&zip, 64)).is_err(), "{what}");
    }
    assert!(installed(r).is_none() && tree(r).iter().filter(|p| !before.contains(p)).all(|p| p.ends_with("plugins") || p.ends_with("wechat-app.lock") || p.ends_with("state")), "{:?}", tree(r));
    // The size limit counts unpacked bytes, whatever the zip declares.
    let zeros = vec![0u8; 100_000];
    let bomb = package(&[("run.sh", b"x", true), ("zeros", &zeros, false)], json!({}));
    assert!(bomb.len() < 5_000 && Package::open(r, Kind::Collector, &bomb).is_ok());
    assert_eq!(Package::open_capped(r, Kind::Collector, &bomb, 50_000).err(), Some(i18n::t(r, "plugin.unpacked_too_large", &[])));
}

#[test]
fn repacked_folders_and_macos_extras_are_accepted() {
    let root = util::test_root();
    let mut files: Vec<(&str, &[u8], bool)> = SCRIPT.to_vec();
    let doc = descriptor(SCRIPT, json!({"label": "A\nB", "files": [{"path": "run.sh", "sha256": util::sha256(SCRIPT[0].1, 64).to_uppercase(), "executable": true}]}));
    files.extend([(".DS_Store", b"x".as_slice(), false), ("._run.sh", b"x", false), ("__MACOSX/._run.sh", b"x", false)]);
    for prefix in ["", "my plugin 2/"] {
        let zip = zipped(prefix, &files, &doc);
        let pkg = Package::open(root.path(), Kind::Collector, &zip).unwrap();
        assert_eq!(pkg.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["plugin.json", "run.sh"]);
        assert_eq!(pkg.view(), json!({"id": "fake-one", "label": "A B", "version": "0.1", "size": zip.len(), "sha256": util::sha256(&zip, 64)}));
    }
    // Finder puts `__MACOSX` beside the folder.
    let raw = doc.to_string();
    let zip = test_zip::build(&[("p/plugin.json", raw.as_bytes()), ("p/run.sh", SCRIPT[0].1), ("__MACOSX/p/._run.sh", b"x")], false);
    assert!(Package::open(root.path(), Kind::Collector, &zip).is_ok());
}

#[test]
fn inspecting_runs_and_writes_nothing() {
    let root = util::test_root();
    let r = root.path();
    let marker = r.join("ran");
    let script = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
    let zip = package(&[("run.sh", script.as_bytes(), true)], json!({}));
    let before = tree(r);
    let (st, v) = inspect_api(r, &zip).unwrap();
    assert_eq!((st, &v["package"]["id"], &v["installed"]), (200, &json!("fake-one"), &Value::Null), "{v}");
    assert_eq!(tree(r), before);
    // Not the file the owner confirmed: still nothing runs.
    for sha in ["", &util::sha256(b"other", 64)] {
        let (st, v) = install_api(r, &zip, sha).unwrap();
        assert_eq!((st, &v["error"]), (400, &json!(i18n::t(r, "plugin.not_confirmed", &[]))));
    }
    assert!(!marker.exists() && !r.join(APP_DIR).exists());
    // Installing does run it, and its missing answer refuses the package.
    assert_eq!(install_api(r, &zip, &util::sha256(&zip, 64)).unwrap().0, 400);
    assert!(marker.exists() && installed(r).is_none() && fs::read_dir(r.join(APP_DIR)).unwrap().next().is_none());
}

#[test]
fn an_installed_plugin_is_reported_and_private() {
    let f = Fake::new();
    let (st, v) = Api::new(f.path()).get("/api/wechat/plugin", &[]).unwrap();
    let app = &v["installed"];
    assert_eq!((st, &app["id"], &app["label"], &app["version"], &app["sha256"]), (200, &json!("fake-one"), &json!("Fake"), &json!("0.1"), &json!(util::sha256(f.zip(json!({})), 64))), "{v}");
    assert_eq!(app["options"], json!([{"key": "account", "label": "Account", "type": "choice", "help": ""}, {"key": "data-dir", "label": "Data folder", "type": "text", "help": "Only when moved"}]));
    assert!(app["installed_at"].is_string() && app.get("dir").is_none() && app.get("command").is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = f.path().join(APP_DIR).join(&f.versions()[0]);
        assert_eq!((mode(&f.path().join(APP_DIR)), mode(&dir), mode(&dir.join("bin")), mode(&dir.join("LICENSE.txt"))), (0o700, 0o700, 0o700, 0o600));
        assert!(mode(&dir.join("bin/collector.sh")) & 0o100 != 0);
    }
    // `current.json` never leads out of the folder, and a missing program counts as not installed.
    let current = f.path().join(APP_DIR).join("current.json");
    let good = util::read_json(&current);
    for (key, bad) in [("dir", ".."), ("dir", "../wechat-app"), ("dir", "/tmp"), ("command", "../current.json"), ("command", "gone.sh")] {
        let mut doc = good.clone();
        doc[key] = json!(bad);
        util::write_json(&current, &doc).unwrap();
        assert!(!is_installed(f.path()), "{key} {bad}");
    }
}

#[test]
fn a_failing_upgrade_keeps_the_version_in_use() {
    let f = Fake::new();
    f.page(0, json!([msg(1, json!({}))]), false);
    let (kept, before) = (f.versions(), installed(f.path()).unwrap().view);
    let same = |what: &str| assert!(f.versions() == kept && installed(f.path()).unwrap().view == before, "{what}");
    // The program still says 0.1.
    assert!(f.install(json!({"version": "0.2"})).unwrap_err().contains(&i18n::t(f.path(), "plugin.package_mismatch", &[])));
    same("version");
    assert!(f.install(json!({"id": "fake-two"})).is_err());
    same("id");
    for (what, body) in [("crash", "exit 3"), ("no JSON", "echo hi"), ("unknown state", "echo '{\"state\":\"fine\"}'"), ("tool", "echo '{\"state\":\"tool_missing\",\"message\":\"get the tool\"}'"),
        ("tool as error", "echo '{\"error\":{\"state\":\"tool_missing\",\"message\":\"get the tool\"}}'")] {
        f.script("check", body);
        let e = f.upgrade("0.2").unwrap_err();
        assert!(!what.starts_with("tool") || e.contains("get the tool"), "{e}");
        same(what);
    }
    f.unscript("check");
    f.upgrade("0.1").unwrap();
    assert_eq!(f.sync()["plugin_new_count"], 1);
}

#[test]
fn a_first_install_may_still_need_setup() {
    for state in ["tool_missing", "setup_required", "error"] {
        let f = Fake::new();
        f.sources(json!({}));
        uninstall(f.path()).unwrap();
        f.put("check.json", json!({"error": {"state": state, "message": "do this", "choices": {"account": ["me"]}}}));
        let check = f.install(json!({})).unwrap();
        assert_eq!((&check["state"], &check["message"], &check["choices"]), (&json!(state), &json!("do this"), &json!({"account": ["me"]})));
        assert!(is_installed(f.path()));
    }
}

#[test]
fn upgrades_keep_plugin_data_and_one_previous_version() {
    let f = Fake::new();
    let data = f.path().join(STATE_DIR).join("data");
    fs::write(&data, "kept").unwrap();
    let first = f.versions()[0].clone();
    f.upgrade("0.2").unwrap();
    // Checked with the saved options.
    assert_eq!(f.args("check"), ["--account=me", "check"]);
    let second = installed(f.path()).unwrap().dir;
    assert!(f.versions().len() == 2 && f.versions().contains(&first) && first != second);
    f.upgrade("0.3").unwrap();
    let third = installed(f.path()).unwrap();
    let mut want = vec![second, third.dir];
    want.sort();
    assert_eq!((f.versions(), &third.view["version"], util::read_text(&data).unwrap().as_str()), (want, &json!("0.3"), "kept"));
}

#[test]
fn only_declared_options_reach_the_program() {
    let f = Fake::new();
    f.set("options", json!({"other": "x", "data-dir": "/a b;$(id)", "account": ""}));
    f.sync();
    assert_eq!((f.args("pull"), f.args("manifest")), (vec!["--data-dir=/a b;$(id)".to_string(), "pull".into()], vec!["--data-dir=/a b;$(id)".to_string(), "manifest".into()]));
    f.set("options", json!({"account": 5, "data-dir": "a\nb"}));
    f.sync();
    assert_eq!(f.args("pull"), ["pull"]);
}

#[test]
fn choices_are_limited_to_declared_options_and_plain_text() {
    let f = Fake::new();
    let mut values = vec![json!(1), json!(""), json!("a\nb"), json!("x".repeat(201)), json!({"a": 1})];
    values.extend((0..30).map(|n| json!(format!("acc{n}"))));
    f.put("check.json", json!({"state": "setup_required", "choices": {"account": values, "other": ["x"], "data-dir": "text"}}));
    let test = || test_api(f.path(), &json!({})).unwrap().1["check"]["choices"].clone();
    assert_eq!(test(), json!({"account": (0..20).map(|n| format!("acc{n}")).collect::<Vec<_>>()}));
    // Beside a structured error too.
    f.put("check.json", json!({"error": {"state": "setup_required", "message": "m"}, "choices": {"account": ["me"]}}));
    assert_eq!(test(), json!({"account": ["me"]}));
    f.put("check.json", json!({"state": "ready", "choices": ["me"]}));
    assert_eq!(test(), json!({}));
}

#[test]
fn uninstalling_needs_the_switch_off_and_removes_the_data() {
    let f = Fake::new();
    f.put("page-0.json", json!({"messages": [msg(1, json!({}))], "cursor": {"n": 1}, "has_more": false, "chats": [{"chat_name": "Team", "chat_id": "100@chatroom", "chat_type": "group"}]}));
    f.sync();
    let post = || Api::new(f.path()).post("/api/wechat/plugin/uninstall", &json!({})).unwrap();
    let (st, v) = post();
    assert_eq!((st, &v["error"], is_installed(f.path())), (400, &json!(i18n::t(f.path(), "plugin.uninstall_enabled", &[])), true));
    assert!(f.path().join(CHATS_FILE).exists() && f.path().join(STATE_DIR).exists());
    f.set("enabled", json!(false));
    assert_eq!(post(), (200, json!({"ok": true, "installed": null})));
    for gone in [CHATS_FILE, STATE_DIR, APP_DIR] { assert!(!f.path().join(gone).exists(), "{gone}"); }
    assert_eq!((f.cursor()["cursor"]["n"].as_u64(), f.rows().len()), (Some(1), 1));
    assert_eq!(post().0, 200, "nothing left to remove");
}
