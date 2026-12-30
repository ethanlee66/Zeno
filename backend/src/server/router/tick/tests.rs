use super::*;
use chrono::Timelike;
use std::{cell::{Cell, RefCell}, collections::BTreeMap};

const T0_AGO: i64 = 3600;

type DuringSync = Box<dyn Fn(&Path)>;

/// A root with workspaces `work` / `side`, a clock, a scripted `zeno-sync` and a recording AI dispatch.
struct Fx {
    root: tempfile::TempDir, cfg: Value, now: Cell<i64>,
    sync_reply: RefCell<BTreeMap<String, Value>>, on_sync: RefCell<Option<DuringSync>>, synced: RefCell<Vec<String>>, runs: RefCell<Vec<String>>,
    send_ok: Cell<bool>, sent: RefCell<Vec<(String, String, Value)>>,
}

impl Fx {
    /// `t0` is an hour ago, so clocks up to 60 minutes later stay inside the real 24 h inbox windows.
    fn new(sources: Value) -> Self {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work", "is_default": true}, {"id": "side"}]));
        util::write_json(&root.path().join("config/sources.json"), &sources).unwrap();
        Self {
            // Any time of day is active.
            cfg: json!({"triage_prescreen": {"active_hours": [0, 23]}}), now: Cell::new(Local::now().timestamp() - T0_AGO), root,
            sync_reply: Default::default(), on_sync: RefCell::new(None), synced: Default::default(), runs: Default::default(), send_ok: Cell::new(true), sent: Default::default(),
        }
    }
    fn plain() -> Self { Self::new(json!({"version": 2, "connections": []})) }
    fn r(&self) -> &Path { self.root.path() }
    fn state(&self) -> Value { util::read_json(&self.r().join("state/event_state.json")) }
    fn set_state(&self, f: impl FnOnce(&mut Value)) { update_state(self.r(), f).unwrap(); }
    fn after(&self, secs: i64) -> &Self { self.now.set(self.now.get() + secs); self }
    fn at(&self, secs: i64) -> String { iso_at(self.now.get() + secs) }
    fn wx(&self, id: &str, domain: &str, extra: Value) {
        let mut row = json!({"id": id, "domain": domain, "chat_name": "群A", "chat_type": "group", "sender": "张三", "direction": "in", "content": "明天发版吗", "timestamp": self.at(0)});
        crate::channels::sync::merge_obj(&mut row, extra);
        util::append_jsonl(&self.r().join(format!("inbox/wechat/processed-{}.jsonl", date())), &[row]).unwrap();
    }
    fn tick_with(&self, options: &Options) -> Value {
        let mut sync = |only: &str| {
            self.runs.borrow_mut().push(only.into());
            let mut doc = json!({"ok": true, "sources": {}});
            for id in only.split(',') {
                let Some(reply) = self.sync_reply.borrow().get(id).cloned() else { continue };
                // One that fails as a process takes the others of the same run down.
                if reply["ok"] == false { doc = reply; break; }
                crate::channels::sync::merge_obj(&mut doc["sources"], reply["sources"].clone());
            }
            if doc["ok"] == true || !only.contains(',') { self.synced.borrow_mut().extend(only.split(',').map(String::from)); }
            if let Some(f) = &*self.on_sync.borrow() { f(self.r()); }
            doc
        };
        let mut send = |d: &str, src: &str, v: &Value, _: Option<&str>| { self.sent.borrow_mut().push((d.into(), src.into(), v.clone())); self.send_ok.get() };
        tick(self.r(), &self.cfg, options, &mut Io { sync: &mut sync, send: &mut send, clock: &|| self.now.get() }).unwrap()
    }
    /// A tick without syncs.
    fn tick(&self) -> Value { self.tick_with(&Options { skip_sync: true, ..Default::default() }) }
    /// What one tick synced.
    fn syncs(&self, watched: bool) -> Vec<String> {
        self.tick_with(&Options { wechat_watched: watched, ..Default::default() });
        self.synced.take()
    }
    fn sends(&self) -> Vec<(String, Vec<String>)> { self.sent.take().into_iter().map(|(d, _, v)| (d, array(&v["message_ids"]).iter().map(s).collect())).collect() }
    fn seen(&self) -> Vec<String> { array(&self.state()["prescreened_msg_ids"]).iter().map(s).collect() }
}

fn held(chat: &str, at: i64, fast: bool) -> Held { Held { chat_key: chat.into(), at, fast, ..Default::default() } }

#[test]
fn due_time_merges_bursts_caps_waiting_and_lets_the_rest_wait() {
    let slow = 1800;
    assert_eq!(due_at(&[held("a", 1000, false), held("b", 1500, false)], slow), 2800, "slow messages wait from the oldest");
    assert_eq!(due_at(&[held("a", 1000, true)], slow), 1120);
    assert_eq!(due_at(&[held("a", 1000, true), held("a", 1060, true), held("a", 1090, false)], slow), 1210, "a burst is one batch, own replies in the chat count");
    assert_eq!(due_at(&[held("a", 1000, true), held("a", 1290, false)], slow), 1300, "never later than the cap");
    assert_eq!(due_at(&[held("a", 1000, true), held("b", 1100, false)], slow), 1120, "other chats do not extend the wait");
    assert_eq!(due_at(&[held("b", 0, false), held("a", 9000, true)], slow), 1800, "an old slow message is not held back by a fast one");
    assert!(due_at(&[held("a", 0, false)], slow) <= slow && due_at(&[held("a", 0, true)], slow) <= FAST_CAP_SECS, "no time = due now");
}

#[test]
fn only_messages_from_others_that_address_the_owner_are_fast_and_bad_times_are_due_now() {
    let fx = Fx::new(json!({"version": 2, "connections": [{"id": "fs", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "p"}}]}));
    util::write_json(&fx.r().join("config/events.json"), &json!({"triage_prescreen": {"self_aliases": ["Alice"]}})).unwrap();
    fx.wx("group", "work", json!({}));
    fx.wx("at_me", "work", json!({"at_me": true}));
    fx.wx("at_me_out", "work", json!({"at_me": true, "direction": "out"}));
    fx.wx("p2p", "work", json!({"chat_type": "p2p", "timestamp": fx.at(61)}));
    fx.wx("p2p_out", "work", json!({"chat_type": "p2p", "direction": "out", "timestamp": "soon"}));
    let row = |id: &str, sender: &str, tag: &str| json!({"id": id, "source_tag": tag, "sender": sender, "chat_id": "oc_1", "content": "看下方案", "create_time": fx.at(-5)});
    util::write_json(&fx.r().join("inbox/work/feishu/latest.json"), &json!({"window_messages": [row("om_in", "Bob", "p2p"), row("om_own", "alice", "p2p"), row("om_grp", "Bob", "window")]})).unwrap();
    let reg = Todos::new(fx.r()).registry().unwrap();
    let cols = sources::load(fx.r(), &reg).unwrap().1;
    let found = scan(fx.r(), &reg, &cols, &Default::default(), fx.now.get());
    let mut fast: Vec<_> = found.held["work"].iter().filter(|h| h.fast).map(|h| h.id.as_str()).collect();
    fast.sort();
    assert_eq!(fast, ["at_me", "om_in", "p2p"]);
    let at = |id: &str| found.held["work"].iter().find(|h| h.id == id).unwrap().at;
    assert_eq!((at("group"), at("om_in"), at("p2p"), at("p2p_out")), (fx.now.get(), fx.now.get() - 5, 0, 0));
    assert!(found.held["work"].iter().filter(|h| h.channel == "feishu").all(|h| h.chat_key == "feishu|oc_1"));
}

#[test]
fn held_messages_are_not_seen_and_survive_until_due() {
    let fx = Fx::plain();
    fx.wx("wx3:1", "work", json!({"at_me": true}));
    fx.wx("wx3:noise", "work", json!({"content": "[表情]"}));
    let out = fx.tick();
    assert_eq!((&out["held"], &out["due_at"]["work"]), (&json!({"work": 1}), &json!(fx.at(QUIET_SECS))));
    assert_eq!((fx.sends().len(), fx.seen(), &fx.state()["last_prescreen_result"]), (0, vec!["wx3:noise".to_string()], &json!("holding (1 msgs)")));
    // Every tick is a new process: nothing but the files carries over.
    fx.after(QUIET_SECS - 1).tick();
    assert!(fx.sends().is_empty());
    fx.after(1).tick();
    assert_eq!(fx.sends(), [("work".to_string(), vec!["wx3:1".to_string()])]);
    assert_eq!(fx.state()["last_prescreen_result"], "triggered (1 msgs)");
    assert_eq!(fx.after(60).tick()["held"], json!({}));
    assert!(fx.sends().is_empty() && fx.seen().contains(&"wx3:1".to_string()));
}

#[test]
fn held_feishu_row_outlives_the_sync_window() {
    let fx = Fx::new(json!({"version": 2, "connections": [{"id": "fs", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "p"}}]}));
    let row = json!({"id": "om_1", "source_tag": "window", "chat_id": "oc_1", "chat_name": "群", "sender": "Bob", "content": "周五评审方案", "create_time": fx.at(0)});
    util::append_jsonl(&fx.r().join(format!("inbox/work/feishu/{}.jsonl", date())), std::slice::from_ref(&row)).unwrap();
    let latest = |rows: Value| util::write_json(&fx.r().join("inbox/work/feishu/latest.json"), &json!({"window_messages": rows})).unwrap();
    latest(json!([row]));
    assert_eq!(fx.tick()["held"]["work"], 1);
    latest(json!([]));
    fx.after(1800).tick();
    assert_eq!(fx.sends(), [("work".to_string(), vec!["om_1".to_string()])]);
}

#[test]
fn messages_from_before_midnight_are_dispatched_after_it() {
    let fx = Fx::new(json!({"version": 2, "connections": [{"id": "wc", "kind": "wecom", "workspace": "side", "enabled": true, "config": {}}]}));
    // Both files are yesterday's; the times are recent so the 24 h window holds at any hour of the day.
    let day = (Local::now() - chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
    util::append_jsonl(&fx.r().join(format!("inbox/wechat/processed-{day}.jsonl")), &[json!({"id": "wx3:late", "domain": "work", "chat_name": "群", "chat_type": "group", "content": "明早看下", "timestamp": fx.at(-1800)})]).unwrap();
    util::append_jsonl(&fx.r().join(format!("inbox/side/wecom/events-{day}.jsonl")), &[json!({"id": "wecom:late", "source_tag": "p2p", "direction": "in", "chat_id": "dm:1", "content": "合同好了吗", "received_at": fx.at(-600)})]).unwrap();
    fx.tick();
    let mut sends = fx.sends();
    sends.sort();
    assert_eq!(sends, [("side".to_string(), vec!["wecom:late".to_string()]), ("work".to_string(), vec!["wx3:late".to_string()])]);
}

#[test]
fn workspaces_are_independent_and_reviewed_or_converted_messages_are_done() {
    let fx = Fx::plain();
    fx.wx("wx3:w", "work", json!({"at_me": true}));
    fx.wx("wx3:s", "side", json!({}));
    fx.wx("wx3:reviewed", "side", json!({}));
    fx.wx("wx3:converted", "work", json!({"at_me": true}));
    crate::data::triage_ledger::commit_direct(fx.r(), "e", "side", &["wx3:reviewed".to_string()]).unwrap();
    Todos::new(fx.r()).add("work", "active", "", "发版", &json!({"children": ["来源：微信 · `wx3:converted`"]})).unwrap();
    let out = fx.after(QUIET_SECS).tick();
    assert_eq!(fx.sends(), [("work".to_string(), vec!["wx3:w".to_string()])]);
    assert_eq!(out["held"], json!({"work": 0, "side": 1}));
    let seen = fx.seen();
    assert!(["wx3:w", "wx3:reviewed", "wx3:converted"].iter().all(|i| seen.contains(&i.to_string())) && !seen.contains(&"wx3:s".to_string()));
    fx.after(1800 - QUIET_SECS).tick();
    assert_eq!(fx.sends(), [("side".to_string(), vec!["wx3:s".to_string()])]);
}

#[test]
fn failed_runs_back_off_keep_the_messages_and_recover() {
    let fx = Fx::plain();
    fx.wx("wx3:1", "work", json!({"at_me": true}));
    fx.send_ok.set(false);
    fx.after(300);
    for (failures, pause) in [(1, 180), (2, 600), (3, 1800)] {
        assert_eq!(fx.tick()["ok"], false);
        assert_eq!((fx.sends().len(), &fx.state()["triage_backoff"]["work"]["failures"]), (1, &json!(failures)));
        assert_eq!(fx.after(pause - 1).tick()["held"]["work"], 1);
        assert!(fx.sends().is_empty() && !fx.seen().contains(&"wx3:1".to_string()));
        fx.after(1);
    }
    fx.send_ok.set(true);
    assert_eq!(fx.tick()["ok"], true);
    assert_eq!(fx.sends().len(), 1);
    assert!(fx.state()["triage_backoff"].get("work").is_none() && fx.seen().contains(&"wx3:1".to_string()));
}

#[test]
fn a_run_that_reviewed_nothing_is_not_repeated_at_once() {
    let fx = Fx::plain();
    fx.wx("wx3:1", "work", json!({"at_me": true}));
    fx.after(300);
    let r = fx.r();
    let send_count = Cell::new(0);
    let run = || tick(r, &fx.cfg, &Options { skip_sync: true, ..Default::default() }, &mut Io {
        sync: &mut |_| unreachable!(), clock: &|| fx.now.get(),
        send: &mut |d, _, _, id| { send_count.set(send_count.get() + 1); crate::data::triage_ledger::commit_direct(r, id.unwrap(), d, &[]).unwrap(); true },
    }).unwrap();
    assert_eq!((run()["ok"].clone(), send_count.get()), (json!(true), 1));
    fx.after(30);
    assert_eq!((run()["held"]["work"].clone(), send_count.get()), (json!(1), 1), "kept, but paused");
    fx.after(180);
    run();
    assert_eq!(send_count.get(), 2);
}

#[test]
fn cool_down_holds_and_a_waiting_catch_up_goes_first_afterwards() {
    let fx = Fx::plain();
    util::write_json(&fx.r().join("config/brain.json"), &json!({"mode": "local_cli", "provider": "agy", "coalesce_window_seconds": 180})).unwrap();
    util::write_json(&fx.r().join("state/brain_state.json"), &json!({"last_run_by_domain": {"work": fx.at(300)}})).unwrap();
    let summary = json!({"domain_label": "Work", "collectors": {"gitlab": {"new_refs": ["gitlab:issue:g/p#1"]}}, "wechat_new": 0});
    fx.set_state(|st| { st["catchup_pending"] = json!({"work": summary}); st["last_catchup_result"] = json!("partial_failure"); });
    fx.wx("wx3:1", "work", json!({"at_me": true}));
    assert_eq!(fx.after(310).tick()["held"]["work"], 1);
    assert!(fx.sends().is_empty());
    let out = fx.after(170).tick();
    assert_eq!(fx.sent.take(), [("work".to_string(), "catchup_guard".to_string(), summary)]);
    assert_eq!((&out["dispatched"], &out["held"]["work"]), (&json!({"work": "catchup_guard"}), &json!(1)), "one run per workspace and tick");
    let st = fx.state();
    assert!(st["catchup_pending"].get("work").is_none() && st["last_catchup_result"] == "triggered_ai");
    fx.tick();
    assert_eq!(fx.sends(), [("work".to_string(), vec!["wx3:1".to_string()])]);
}

fn conn_sources(wechat: Value) -> Value {
    let acct = |id: &str| json!({"id": id, "host": "imap.example.com", "username": "you@example.com", "env_var": "X"});
    json!({"version": 2, "wechat": wechat, "connections": [
        {"id": "fs", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "p"}},
        {"id": "mb", "kind": "mail", "workspace": "work", "enabled": true, "config": {"accounts": [acct("a"), acct("b")]}},
        {"id": "wc", "kind": "wecom", "workspace": "side", "enabled": true, "config": {}},
        {"id": "gh", "kind": "github", "workspace": "work", "enabled": true, "config": {}},
        {"id": "off", "kind": "feishu", "workspace": "side", "enabled": false, "config": {"profile": "q"}},
    ]})
}

#[test]
fn each_source_has_its_own_cadence_and_backoff() {
    let fx = Fx::new(conn_sources(json!({"enabled": true})));
    let source = |ty: &str| { let reg = Todos::new(fx.r()).registry().unwrap(); sources::load(fx.r(), &reg).unwrap().1.into_iter().find(|c| c.connection == ty).unwrap().source_key };
    let mut auth = json!({"ok": true, "sources": {}});
    auth["sources"][source("mb")] = json!({"status": "error", "api_status": "auth_failed"});
    let mut partial = json!({"ok": true, "sources": {}});
    partial["sources"][source("wc")] = json!({"status": "partial", "errors": ["x"]});
    fx.sync_reply.borrow_mut().extend([("mb".to_string(), auth), ("wc".to_string(), partial), ("fs".to_string(), json!({"ok": false, "error": "timeout"}))]);
    assert_eq!(fx.syncs(false), ["wechat", "fs", "mb", "wc"]);
    assert_eq!(fx.runs.take(), ["wechat", "fs,mb,wc", "fs", "mb", "wc"], "side by side, then alone because that failed");
    let rec = |k: &str| fx.state()["tick_sync"][k].clone();
    assert_eq!((&rec("mb")["next_at"], &rec("fs")["next_at"], &rec("wc")["failures"]), (&json!(fx.now.get() + 1800), &json!(fx.now.get() + 240), &json!(0)));
    assert!(fx.after(30).syncs(false).is_empty());
    assert_eq!(fx.after(30).syncs(false), ["wechat"]);
    // A realtime event does not shorten a pause: a wrong password stays at one login per half hour.
    fx.set_state(|st| st["sync_dirty"] = json!({"mb": 1, "fs": 1, "wc": 1}));
    assert_eq!(fx.syncs(false), ["wc"]);
    assert_eq!(fx.state()["sync_dirty"], json!({"mb": 1, "fs": 1}));
    assert_eq!(fx.after(180).syncs(false), ["wechat", "fs", "wc"]);
    assert_eq!(rec("fs")["next_at"], fx.now.get() + 480);
    fx.sync_reply.borrow_mut().clear();
    fx.runs.take();
    assert_eq!(fx.after(1560).syncs(false), ["wechat", "fs", "mb", "wc"]);
    assert_eq!(fx.runs.take(), ["wechat", "fs,mb,wc"]);
    assert_eq!((&rec("mb")["failures"], &rec("fs")["failures"], &fx.state()["sync_dirty"]), (&json!(0), &json!(0), &json!({})));
}

#[test]
fn chat_row_connections_are_synced_and_their_mentions_are_fast() {
    let conn = |id: &str, primary: bool| json!({"id": id, "kind": "slack", "workspace": "work", "enabled": true, "primary": primary, "config": {}});
    let fx = Fx::new(json!({"version": 2, "connections": [conn("sl", true), conn("sl-2", false)]}));
    assert_eq!(fx.syncs(false), ["sl", "sl-2"]);
    assert!(fx.after(60).syncs(false).is_empty());
    assert_eq!(fx.after(60).syncs(false), ["sl", "sl-2"]);
    let row = |id: &str, tag: &str, dir: &str| json!({"id": id, "source_tag": tag, "at_me": tag == "at_me", "direction": dir, "sender_type": "user", "chat_id": id, "create_time": fx.at(0), "content": "could you look?"});
    util::append_jsonl(&fx.r().join(format!("inbox/work/slack/{}.jsonl", date())), &[row("slack:a", "at_me", "in"), row("slack:p", "p2p", "in"), row("slack:mine", "p2p", "out"), row("slack:w", "watch", "in")]).unwrap();
    let reg = Todos::new(fx.r()).registry().unwrap();
    let found = scan(fx.r(), &reg, &sources::load(fx.r(), &reg).unwrap().1, &Default::default(), fx.now.get());
    let held: Vec<_> = found.held["work"].iter().map(|h| (h.id.as_str(), h.signal.as_str(), h.fast, h.chat_key.as_str(), h.at == fx.now.get())).collect();
    assert_eq!(held, [("slack:a", "slack_at_me", true, "slack|slack:a", true), ("slack:p", "slack_p2p", true, "slack|slack:p", true),
        ("slack:mine", "slack_p2p", false, "slack|slack:mine", true), ("slack:w", "slack_delta", false, "slack|slack:w", true)]);
}

#[test]
fn a_dirty_mark_set_during_the_sync_is_kept_and_busy_is_no_attempt() {
    let fx = Fx::new(conn_sources(json!({"enabled": true})));
    fx.sync_reply.borrow_mut().insert("wechat".into(), json!({"ok": false, "busy": true}));
    assert_eq!(fx.syncs(true), ["wechat"], "the others would wait for the same lock");
    assert!(fx.state().get("tick_sync").is_none());
    fx.sync_reply.borrow_mut().clear();
    fx.syncs(true);
    mark_wechat_changed(fx.r()).unwrap();
    *fx.on_sync.borrow_mut() = Some(Box::new(|r| mark_wechat_changed(r).unwrap()));
    assert_eq!(fx.after(1).syncs(true), ["wechat"]);
    assert_eq!(fx.state()["wechat_dirty"], true);
    *fx.on_sync.borrow_mut() = None;
    assert_eq!(fx.after(1).syncs(true), ["wechat"]);
    assert!(fx.state().get("wechat_dirty").is_none() && fx.after(1).syncs(true).is_empty());
    // An event right before the sync started may have been followed by unmarked ones: synced once more.
    let now = fx.now.get();
    fx.set_state(|st| st["sync_dirty"] = json!({"fs": now}));
    assert_eq!((fx.syncs(true), fx.after(30).syncs(true), fx.after(1).syncs(true)), (vec!["fs".into()], vec!["fs".into()], vec![]));
    // A failed sync keeps the mark.
    mark_wechat_changed(fx.r()).unwrap();
    fx.sync_reply.borrow_mut().insert("wechat".into(), json!({"ok": false, "error": "rc=2"}));
    assert_eq!((fx.syncs(true), fx.after(30).syncs(true)), (vec!["wechat".into()], vec![]));
    assert_eq!(fx.state()["wechat_dirty"], true);
}

#[test]
fn wechat_pace_follows_its_source() {
    let plugin = Fx::new(json!({"version": 2, "connections": [], "wechat": {"enabled": true, "plugin": {"enabled": true}}}));
    assert_eq!((plugin.syncs(true), plugin.after(60).syncs(true), plugin.after(60).syncs(true)), (vec!["wechat".into()], vec![], vec!["wechat".into()]));
    // Only the queue folder, which the supervisor watches; unwatched it is polled every minute.
    let queue = Fx::new(json!({"version": 2, "connections": [], "wechat": {"enabled": true}}));
    assert_eq!((queue.syncs(true), queue.after(240).syncs(true), queue.after(60).syncs(true)), (vec!["wechat".into()], vec![], vec!["wechat".into()]));
    assert_eq!(queue.after(60).syncs(false), ["wechat"]);
}

#[test]
fn a_plugin_that_names_files_is_polled_rarely() {
    let reply = |n: i64, backlog: bool| json!({"ok": true, "sources": {"wechat": {"status": "ok", "plugin_new_count": n, "plugin_backlog": backlog}}});
    let fx = Fx::new(json!({"version": 2, "connections": [], "wechat": {"enabled": true, "plugin": {"enabled": true}}}));
    let set = |n: i64, backlog: bool| { fx.sync_reply.borrow_mut().insert("wechat".into(), reply(n, backlog)); };
    let watch = |files: Value| util::write_json(&fx.r().join(crate::channels::sync::plugin::WATCH_FILE), &json!({"files": files})).unwrap();
    let ran = || vec!["wechat".to_string()];
    // Nothing to watch: every 120 s, a backlog and new messages change nothing.
    set(5, true);
    assert_eq!((fx.syncs(true), fx.after(60).syncs(true), fx.after(60).syncs(true)), (ran(), vec![], ran()));
    assert!(fx.state().get("wechat_dirty").is_none() && fx.state().get("wechat_watch_deaf").is_none());
    // The files a sync reports are watched from then on.
    watch(json!(["/x/a.db"]));
    set(0, false);
    assert_eq!(fx.after(120).syncs(true), ran());
    assert_eq!(fx.state()["wechat_watch_files"], json!(["/x/a.db"]));
    assert_eq!((fx.after(240).syncs(true), fx.after(60).syncs(true)), (vec![], ran()));
    assert_eq!(fx.after(120).syncs(false), ran(), "the supervisor does not watch");
    // A plain poll that finds messages: the watchers are deaf until one reports a change.
    set(2, false);
    assert_eq!(fx.after(300).syncs(true), ran());
    assert_eq!(fx.state()["wechat_watch_deaf"], true);
    assert_eq!((fx.after(60).syncs(true), fx.after(60).syncs(true)), (vec![], ran()));
    mark_wechat_changed(fx.r()).unwrap();
    set(200, true);
    assert_eq!(fx.after(1).syncs(true), ran());
    assert!(fx.state()["wechat_dirty"] == true && fx.state().get("wechat_watch_deaf").is_none());
    set(5, false);
    assert_eq!(fx.after(30).syncs(true), ran(), "a backlog is fetched right away");
    assert!(fx.state().get("wechat_dirty").is_none() && fx.state().get("wechat_watch_deaf").is_none());
    assert!(fx.after(240).syncs(true).is_empty());
}

#[test]
fn idle_ticks_leave_the_state_file_alone() {
    let fx = Fx::plain();
    fx.set_state(|st| { st["last_watch_trigger_at"] = json!("x"); st["watch_pending_wechat"] = json!({"a": "work"}); });
    fx.wx("wx3:1", "work", json!({}));
    fx.tick();
    let first = fx.state();
    assert!(first.get("last_watch_trigger_at").is_none() && first.get("watch_pending_wechat").is_none());
    let path = fx.r().join("state/event_state.json");
    let stamp = || std::fs::metadata(&path).unwrap().modified().unwrap();
    let before = stamp();
    fx.after(30).tick();
    fx.after(IDLE_WRITE_SECS - 31).tick();
    assert_eq!((fx.state(), stamp()), (first, before));
    fx.after(1).tick();
    assert_eq!(fx.state()["last_prescreen_at"], fx.at(0));
}

#[test]
fn dry_run_reports_without_syncing_sending_or_writing() {
    let fx = Fx::new(conn_sources(json!({"enabled": true})));
    fx.wx("wx3:1", "work", json!({"at_me": true}));
    let due = fx.at(QUIET_SECS);
    let out = fx.after(600).tick_with(&Options { dry_run: true, ..Default::default() });
    assert_eq!((&out["held"], &out["due_at"], &out["dry_run"]), (&json!({"work": 1}), &json!({"work": due}), &json!(true)));
    assert!(fx.synced.borrow().is_empty() && fx.sent.borrow().is_empty() && !fx.r().join("state/event_state.json").exists());
    run(fx.r(), &fx.cfg, &Options { dry_run: true, wechat_changed: true, ..Default::default() }).unwrap();
    assert!(!fx.r().join("state/event_state.json").exists() && !fx.r().join("state/health.json").exists());
}

#[test]
fn nothing_happens_outside_active_hours_or_when_switched_off() {
    let mut fx = Fx::new(conn_sources(json!({"enabled": true})));
    let hour = |t: i64| Local.timestamp_opt(t, 0).unwrap().hour();
    let next = (hour(fx.now.get()) + 1) % 24;
    fx.cfg = json!({"triage_prescreen": {"active_hours": [next, next]}});
    fx.wx("wx3:1", "work", json!({"timestamp": "2026-01-01"}));
    assert_eq!(fx.tick_with(&Options::default())["skipped"], true);
    fx.cfg = json!({"triage_prescreen": {"enabled": false, "active_hours": [0, 23]}});
    assert_eq!(fx.tick_with(&Options::default())["skipped"], true);
    assert!(fx.synced.borrow().is_empty() && !fx.r().join("state/event_state.json").exists());
}

#[test]
fn a_change_reported_while_another_tick_runs_is_remembered() {
    let fx = Fx::plain();
    let held = util::Lock::wait(&fx.r().join("state/locks/router.lock"), 0.0).unwrap().unwrap();
    fx.set_state(|st| st["wechat_watch_deaf"] = json!(true));
    let out = run(fx.r(), &fx.cfg, &Options { wechat_changed: true, ..Default::default() }).unwrap();
    drop(held);
    assert_eq!((&out, &fx.state()), (&json!({"ok": true, "busy": true}), &json!({"wechat_dirty": true, "wechat_dirty_seq": 1})));
}
