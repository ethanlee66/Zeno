use super::{*, api::METHODS, collect::{DORMANT_SECS, MAX_HISTORY_CALLS, MAX_REPLY_CALLS, MAX_THREADS, MAX_USER_CALLS}, normalize::{Names, Person, plain}, state::{Ts, User, thread_key}};
use crate::base::sources;
use std::{cell::RefCell, collections::BTreeMap};

const NOW: i64 = 1_766_700_000;
const ME: &str = "U0ME";
const HOUR: i64 = 3600;

/// A made-up Slack workspace that answers like the real one: history newest first, replies oldest first behind the parent.
struct Slack {
    team: String,
    user: String,
    scopes: Option<Vec<String>>,
    channels: Vec<Value>,
    /// channel → top-level messages and replies alike.
    messages: BTreeMap<String, BTreeMap<Ts, Value>>,
    users: BTreeMap<String, Value>,
    search_works: bool,
    /// method or `method channel` → answer instead of the real one.
    force: BTreeMap<String, Outcome>,
    calls: RefCell<Vec<(String, BTreeMap<String, String>)>>,
}

fn ts(ago: i64) -> Ts { Ts(NOW - ago, 100) }
fn refused(code: &str) -> Outcome { Outcome::Refused { code: code.into(), needed: String::new() } }

impl Slack {
    fn new() -> Self {
        let person = |id: &str, name: &str| (id.to_string(), json!({"id": id, "name": name.to_lowercase(), "real_name": format!("{name} Real"), "is_bot": false, "profile": {"display_name": name}}));
        Self {
            team: "T01".into(), user: ME.into(), scopes: Some(SCOPES.iter().map(|x| x.to_string()).collect()), messages: BTreeMap::new(),
            channels: vec![
                json!({"id": "C1", "name": "general", "is_channel": true}), json!({"id": "C2", "name": "product-team", "is_channel": true}),
                json!({"id": "D1", "is_im": true, "user": "U1"}), json!({"id": "G1", "name": "mpdm-me--ana--bo-1", "is_mpim": true}),
            ],
            users: [person("U1", "Ana"), person("U2", "Bo"), person(ME, "Me")].into(), search_works: true, force: BTreeMap::new(), calls: RefCell::default(),
        }
    }
    fn post(&mut self, channel: &str, at: Ts, user: &str, text: &str) -> &mut Value {
        let m = json!({"type": "message", "ts": at.raw(), "user": user, "text": text});
        self.messages.entry(channel.into()).or_default().entry(at).or_insert(m)
    }
    fn reply(&mut self, channel: &str, to: Ts, at: Ts, user: &str, text: &str) {
        self.post(channel, at, user, text)["thread_ts"] = json!(to.raw());
        if let Some(p) = self.messages.get_mut(channel).unwrap().get_mut(&to) { p["thread_ts"] = json!(to.raw()); p["latest_reply"] = json!(at.raw()); }
    }
    fn count(&self, method: &str) -> usize { self.calls.borrow().iter().filter(|(m, _)| m == method).count() }
    fn read(&self, method: &str) -> Vec<String> { self.calls.borrow().iter().filter(|(m, _)| m == method).map(|(_, p)| p["channel"].clone()).collect() }
    /// `n` more people, `P000` called `Person 0`.
    fn crowd(&mut self, n: usize) { for i in 0..n { let id = format!("P{i:03}"); self.users.insert(id.clone(), json!({"id": id, "real_name": format!("Person {i}")})); } }
    fn page(all: Vec<Value>, p: &BTreeMap<String, String>) -> Value {
        let from: usize = p.get("cursor").map_or(0, |c| c.parse().unwrap());
        let to = (from + p["limit"].parse::<usize>().unwrap()).min(all.len());
        let next = if to < all.len() { to.to_string() } else { String::new() };
        json!({"ok": true, "messages": all[from..to], "has_more": to < all.len(), "response_metadata": {"next_cursor": next}})
    }
}

impl Api for Slack {
    fn get(&self, method: &str, params: &[(&str, String)]) -> Outcome {
        let p: BTreeMap<String, String> = params.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        assert!(METHODS.contains(&method));
        let channel = p.get("channel").cloned().unwrap_or_default();
        self.calls.borrow_mut().push((method.into(), p.clone()));
        if let Some(o) = self.force.get(&format!("{method} {channel}")).or_else(|| self.force.get(method)) { return o.clone(); }
        let oldest = p.get("oldest").map_or(Ts::default(), |t| Ts::parse(t).unwrap());
        let is_reply = |m: &Value| normalize::parent(m).is_some();
        let all = self.messages.get(&channel).cloned().unwrap_or_default();
        Outcome::Ok(match method {
            "auth.test" => return Outcome::Ok(json!({"ok": true, "team_id": self.team, "team": "Acme", "user_id": self.user, "user": "me", "url": "https://acme.slack.com/"}), self.scopes.clone()),
            "users.conversations" => json!({"ok": true, "channels": self.channels}),
            "conversations.history" => Self::page(all.into_iter().rev().filter(|(t, m)| *t > oldest && (!is_reply(m) || m["subtype"] == "thread_broadcast")).map(|(_, m)| m).collect(), &p),
            "conversations.replies" => {
                let root = Ts::parse(&p["ts"]).unwrap();
                Self::page(all.into_iter().filter(|(t, m)| *t == root || (*t > oldest && m["thread_ts"] == p["ts"].as_str())).map(|(_, m)| m).collect(), &p)
            }
            "users.info" => match self.users.get(&p["user"]) { Some(u) => json!({"ok": true, "user": u}), None => return refused("user_not_found") },
            "users.list" => {
                let mut v = Self::page(self.users.values().cloned().collect(), &p);
                v["members"] = v["messages"].take();
                v
            }
            "search.messages" => {
                let mut hits: Vec<(Ts, Value)> = vec![];
                for (id, msgs) in self.messages.iter().filter(|_| self.search_works) {
                    for (t, m) in msgs {
                        let hit = if p["query"] == "to:me" { id.starts_with('D') && m["user"] != ME } else if p["query"].starts_with("from:") { m["user"] == ME } else { s(&m["text"]).contains(&p["query"]) };
                        if !hit { continue; }
                        let known = self.channels.iter().find(|c| c["id"] == id.as_str()).cloned().unwrap_or_else(|| json!({"id": id, "name": format!("open-{}", id.to_lowercase())}));
                        let thread = if is_reply(m) { format!("?thread_ts={}", s(&m["thread_ts"])) } else { String::new() };
                        hits.push((*t, json!({"ts": t.raw(), "text": "from search", "channel": known, "permalink": format!("https://acme.slack.com/archives/{id}/p1{thread}")})));
                    }
                }
                hits.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
                json!({"ok": true, "messages": {"matches": hits.into_iter().take(100).map(|(_, h)| h).collect::<Vec<_>>()}})
            }
            _ => unreachable!(),
        }, self.scopes.clone())
    }
}

struct Fx { root: tempfile::TempDir, col: Collector, slack: Slack, now: i64 }

impl Fx {
    fn new(cfg: Value) -> Self {
        let mut config = json!({"enabled": true});
        merge_obj(&mut config, cfg);
        let col = Collector {
            domain: "work".into(), kind: "slack".into(), config, source_key: "work_slack".into(), inbox: "inbox/work".into(), inbox_key: "work".into(),
            account: None, connection: "work-slack".into(), primary: true, label: String::new(),
        };
        Self { root: util::test_root(), col, slack: Slack::new(), now: NOW }
    }
    /// One sync, two minutes after the one before.
    fn sync(&mut self) -> Value {
        self.slack.calls.borrow_mut().clear();
        let res = sync_with(self.root.path(), &self.col, &self.slack, self.now).unwrap();
        self.now += 120;
        res
    }
    /// [`Self::sync`] after so long that every conversation has its turn again.
    fn later(&mut self) -> Value { self.now += DORMANT_SECS; self.sync() }
    fn dir(&self) -> std::path::PathBuf { self.root.path().join(self.col.out_rel()) }
    fn rows(&self) -> Vec<Value> { chat_rows::day_files(&self.dir(), None).iter().rev().flat_map(|p| util::jsonl(p)).collect() }
    /// `(tag, text)` of everything stored, in file order.
    fn stored(&self) -> Vec<(String, String)> { self.rows().iter().map(|r| (s(&r["source_tag"]), s(&r["content"]))).collect() }
    fn state(&self) -> State { util::read_typed(&state_path(self.root.path(), &self.col.connection)).unwrap().unwrap() }
    fn has(&self, text: &str) -> bool { self.rows().iter().any(|r| r["content"] == text) }
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> { list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }

#[test]
fn the_app_manifest_asks_for_exactly_the_scopes_used() {
    let url = url::Url::parse(&s(&sources::SCHEMA["slack"]["setup_url"])).unwrap();
    let manifest: Value = serde_json::from_str(&url.query_pairs().find(|(k, _)| k == "manifest_json").unwrap().1).unwrap();
    assert_eq!(manifest["oauth_config"]["scopes"], json!({"user": SCOPES}), "user scopes only, no bot");
    assert!(manifest.get("features").is_none());
    assert_eq!(manifest["settings"]["token_rotation_enabled"], false);
}

#[test]
fn first_sync_stores_what_concerns_the_owner_and_the_second_adds_nothing() {
    let mut fx = Fx::new(json!({"watch_channels": ["#Product-Team"]}));
    let sl = &mut fx.slack;
    sl.post("C1", ts(30 * HOUR), "U1", "too old <@U0ME>");
    for i in 0..7 { sl.post("C1", ts(5 * HOUR - i), "U1", &format!("before {i}")); }
    sl.post("C1", ts(4 * HOUR), "U2", "<@U0ME> have a look");
    sl.post("C1", ts(3 * HOUR), "U2", "<!channel> unrelated");
    sl.post("C1", ts(2 * HOUR), ME, "on it");
    sl.post("C2", ts(9 * HOUR), "U1", "watched news");
    sl.post("C2", ts(8 * HOUR), "U1", "for <@U0ME>");
    sl.post("D1", ts(7 * HOUR), "U1", "hi there");
    sl.post("D1", ts(7 * HOUR - 60), ME, "hello");
    sl.post("G1", ts(6 * HOUR), "U2", "group chat");
    let res = fx.sync();
    assert_eq!((&res["status"], &res["api_status"], &res["errors"], &res["warnings"]), (&json!("ok"), &json!("ok"), &json!([]), &json!([])), "{res}");
    assert_eq!((&res["new_count"], &res["conversations_count"], &res["pending_conversations"]), (&json!(7), &json!(4), &json!(0)));
    assert_eq!(fx.stored(), pairs(&[
        ("watch", "watched news"), ("at_me", "for @Me"), ("p2p", "hi there"), ("p2p", "hello"), ("watch", "group chat"),
        ("context", "before 2"), ("context", "before 3"), ("context", "before 4"), ("context", "before 5"), ("context", "before 6"),
        ("at_me", "@Me have a look"), ("context", "@channel unrelated"), ("own", "on it"),
    ]));
    let rows = fx.rows();
    let row = rows.iter().find(|r| r["content"] == "@Me have a look").unwrap();
    assert_eq!(*row, json!({
        "id": format!("slack:T01-C1-{}-000100", NOW - 4 * HOUR), "source_tag": "at_me", "chat_id": "C1", "chat_name": "general", "chat_type": "group",
        "sender": "Bo", "sender_id": "U2", "sender_type": "user", "direction": "in", "at_me": true, "received_at": crate::base::util::unix_iso(NOW), "create_time": util::unix_iso(NOW - 4 * HOUR),
        "content": "@Me have a look", "url": format!("https://acme.slack.com/archives/C1/p{}000100", NOW - 4 * HOUR),
    }));
    let of = |text: &str| rows.iter().find(|r| r["content"] == text).unwrap();
    assert_eq!((&of("hi there")["chat_type"], &of("hi there")["chat_name"], &of("hello")["direction"]), (&json!("p2p"), &json!("Ana"), &json!("out")));
    assert_eq!(of("group chat")["chat_name"], "ana, bo");

    let again = fx.sync();
    assert_eq!((&again["new_count"], fx.rows().len()), (&json!(0), rows.len()));
    // Names are cached and the conversation list is not asked for again so soon.
    assert_eq!((fx.slack.count("users.info"), fx.slack.count("users.conversations")), (0, 0));
    let latest = util::read_json(&fx.dir().join("latest.json"));
    assert_eq!((&latest["team"], &latest["user"], &latest["api_status"]), (&json!("Acme"), &json!("me"), &json!("ok")));
    assert!(!latest.to_string().contains("have a look"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(state_path(fx.root.path(), "work-slack")).unwrap().permissions().mode() & 0o777, 0o600);
    }

    fx.slack.post("D1", Ts(NOW + 130, 7), "U1", "one more");
    fx.sync();
    assert_eq!(fx.stored().last().unwrap(), &pairs(&[("p2p", "one more")])[0]);
}

#[test]
fn excluded_conversations_leave_no_trace() {
    // By channel name, by a person's display name and by id; search and threads lead to them all the same.
    for (exclude, channel) in [("#General", "C1"), ("c1", "C1"), ("ana", "D1"), ("Ana Real", "D1"), ("U1", "D1"), ("open-c9", "C9"), ("ana, bo", "G1")] {
        let mut fx = Fx::new(json!({"exclude_channels": [exclude], "watch_channels": ["general"]}));
        let top = ts(5 * HOUR);
        fx.slack.post(channel, top, "U1", "secret <@U0ME>");
        fx.slack.reply(channel, top, ts(HOUR), "U1", "secret reply <@U0ME>");
        fx.slack.post("C2", ts(HOUR), "U1", "fine <@U0ME>");
        for _ in 0..2 { fx.sync(); }
        assert_eq!(fx.stored(), pairs(&[("at_me", "fine @Me")]), "{exclude}");
        assert!(!fx.slack.read("conversations.history").contains(&channel.to_string()), "{exclude}");
    }
    // Excluding it later also ends the threads already followed.
    let mut fx = Fx::new(json!({}));
    let top = ts(HOUR);
    fx.slack.post("C1", top, ME, "mine");
    fx.sync();
    fx.col.config["exclude_channels"] = json!(["general"]);
    fx.slack.reply("C1", top, Ts(NOW + 10, 0), "U1", "late");
    fx.sync();
    assert!(!fx.has("late") && fx.state().threads.is_empty());
}

#[test]
fn a_private_chat_waits_while_the_person_cannot_be_checked_against_the_exclusions() {
    let mut fx = Fx::new(json!({"exclude_channels": ["somebody"]}));
    fx.slack.post("D1", ts(HOUR), "U1", "hi");
    fx.slack.force.insert("users.info".into(), refused("internal_error"));
    fx.sync();
    assert!(fx.rows().is_empty() && !fx.slack.read("conversations.history").contains(&"D1".to_string()));
    fx.slack.force.clear();
    fx.sync();
    assert!(fx.has("hi"), "nothing is lost");
}

#[test]
fn names_that_cannot_be_looked_up_fall_back_to_ids() {
    let mut fx = Fx::new(json!({}));
    fx.slack.post("D1", ts(HOUR), "U1", "hi <@U9>");
    fx.slack.force.insert("users.info".into(), refused("internal_error"));
    fx.sync();
    let r = &fx.rows()[0];
    assert_eq!((&r["sender"], &r["chat_name"], &r["content"]), (&json!("U1"), &json!("U1"), &json!("hi @U9")));
}

#[test]
fn a_crowd_is_named_from_the_member_list() {
    let mut fx = Fx::new(json!({"watch_channels": ["general"]}));
    fx.slack.crowd(230);
    for i in 0..230 { fx.slack.post("C1", ts(60 + i), &format!("P{i:03}"), &format!("m{i} <@P{:03}>", 229 - i)); }
    fx.sync();
    assert_eq!((fx.rows().len(), fx.slack.count("users.list"), fx.slack.count("users.info")), (230, 2, 0));
    assert!(fx.rows().iter().all(|r| s(&r["sender"]).starts_with("Person ") && s(&r["content"]).contains("@Person ")));
    // Somebody new is asked for alone, and the list is not read again the same day.
    for i in 0..20 { fx.slack.users.insert(format!("N{i}"), json!({"id": format!("N{i}"), "name": format!("new{i}")})); fx.slack.post("C1", Ts(NOW + 60 + i, 0), &format!("N{i}"), "hello"); }
    fx.sync();
    assert_eq!((fx.rows().len(), fx.slack.count("users.list"), fx.slack.count("users.info")), (250, 0, 20));
}

#[test]
fn messages_wait_until_their_people_are_known() {
    let mut fx = Fx::new(json!({"watch_channels": ["general", "product-team"]}));
    fx.slack.search_works = false;
    fx.slack.force.insert("users.list".into(), refused("limit_required"));
    fx.slack.crowd(120);
    for i in 0..120 { fx.slack.post("C1", ts(HOUR + i), &format!("P{i:03}"), &format!("m{i}")); }
    let top = ts(2 * HOUR);
    fx.slack.post("C2", top, "U1", "topic");
    fx.slack.reply("C2", top, ts(HOUR), "P119", "reply");
    fx.slack.post("D1", ts(HOUR), "U1", "hi");
    let mut syncs = 0;
    while !(fx.has("m0") && fx.has("reply")) {
        let res = fx.sync();
        syncs += 1;
        assert!(syncs <= 4 && fx.slack.count("users.info") <= MAX_USER_CALLS && res["status"] == "ok");
        assert_eq!(fx.has("m0"), res["pending_conversations"] == 0, "{res}");
        assert!(fx.has("hi") || syncs == 1, "others are not held up");
        assert!(fx.rows().iter().all(|r| !s(&r["sender"]).starts_with('P') || s(&r["sender"]).starts_with("Person ")), "never an id for good");
    }
    assert_eq!((fx.rows().len(), syncs), (123, 3));
    let again = fx.sync();
    assert_eq!((&again["new_count"], fx.slack.count("users.info")), (&json!(0), 0));
}

#[test]
fn quiet_conversations_are_read_less_often() {
    let mut fx = Fx::new(json!({"watch_channels": ["c0"]}));
    fx.slack.channels = (0..20).map(|i| json!({"id": format!("D{i:03}"), "is_im": true, "user": "U1"})).chain((0..40).map(|i| json!({"id": format!("C{i:03}"), "name": format!("c{i}")}))).collect();
    for i in 0..20 { fx.slack.post(&format!("D{i:03}"), ts(5 * HOUR), "U1", "hi"); }
    fx.slack.post("C000", ts(60), "U1", "busy");
    for _ in 0..3 { fx.sync(); }
    assert_eq!(fx.sync()["pending_conversations"], 0);
    assert_eq!(fx.slack.read("conversations.history"), ["C000"], "only the one in use");
    // Ten minutes after their last turn the private chats are looked at again, half an hour after it the other channels.
    let mut read = vec![];
    for _ in 0..15 { fx.sync(); read.extend(fx.slack.read("conversations.history")); }
    let of = |p: &str| read.iter().filter(|c| c.starts_with(p) && *c != "C000").count();
    assert!((40..=60).contains(&of("D")) && of("C") == 39, "{} {}", of("D"), of("C"));
    // A message search shows is read at once.
    fx.slack.post("D007", Ts(fx.now - 5, 0), "U1", "are you there?");
    fx.sync();
    assert!(fx.has("are you there?"));
}

#[test]
fn threads_are_followed_from_the_first_reply_that_concerns_the_owner() {
    let mut fx = Fx::new(json!({}));
    fx.slack.search_works = false;
    let top = ts(20 * HOUR);
    fx.slack.post("C1", top, "U1", "plan");
    for i in 0..25 { fx.slack.reply("C1", top, ts(10 * HOUR - i), "U2", &format!("r{i}")); }
    fx.sync();
    assert!(fx.rows().is_empty(), "a thread of others is none of the owner's business");
    assert_eq!(fx.slack.count("conversations.replies"), 0);
    // The parent's `latest_reply` and `reply_users` give the owner's reply away without search.
    fx.slack.reply("C1", top, Ts(NOW + 30, 0), ME, "me too");
    fx.slack.reply("C1", top, Ts(NOW + 40, 0), "U1", "thanks");
    fx.slack.messages.get_mut("C1").unwrap().get_mut(&top).unwrap()["reply_users"] = json!(["U2", ME]);
    fx.later();
    let stored = fx.stored();
    assert_eq!((stored.len(), &stored[0], &stored[1]), (1 + 20 + 2, &pairs(&[("context", "plan")])[0], &pairs(&[("context", "r5")])[0]), "{stored:?}");
    assert_eq!(stored[21..], pairs(&[("thread", "me too"), ("thread", "thanks")]));
    let rows = fx.rows();
    let last = rows.last().unwrap();
    let parent = format!("slack:T01-C1-{}-000100", top.0);
    assert_eq!((&last["thread_id"], &rows[0]["id"], rows[0].get("thread_id")), (&json!(parent), &json!(parent), None));
    assert_eq!(last["url"], json!(format!("https://acme.slack.com/archives/C1/p{}000000?thread_ts={}&cid=C1", NOW + 40, top.raw())));
    fx.slack.reply("C1", top, Ts(NOW + 200, 0), "U1", "<@U0ME> done?");
    fx.later();
    assert_eq!(fx.stored()[23..], pairs(&[("at_me", "@Me done?")]));
}

#[test]
fn replies_only_search_or_the_rotation_can_find_are_found() {
    let mut fx = Fx::new(json!({"lookback_hours_initial": 48}));
    // The parent is far behind what is read of the channel.
    let old = ts(100 * HOUR);
    fx.slack.post("C1", old, "U1", "old topic");
    fx.slack.reply("C1", old, ts(99 * HOUR), "U2", "early");
    fx.slack.post("C1", ts(HOUR), "U1", "chatter");
    fx.slack.reply("C1", old, ts(HOUR / 2), "U2", "what does <@U0ME> think?");
    fx.sync();
    assert_eq!(fx.stored(), pairs(&[("context", "old topic"), ("context", "early"), ("at_me", "what does @Me think?")]));
    // Now it is followed: a plain reply no search shows comes with the rotation.
    fx.slack.search_works = false;
    fx.slack.reply("C1", old, Ts(NOW + 60, 0), "U2", "never mind");
    fx.sync();
    assert_eq!(fx.stored().last().unwrap(), &pairs(&[("thread", "never mind")])[0]);
}

#[test]
fn followed_threads_take_turns() {
    let mut fx = Fx::new(json!({}));
    fx.slack.search_works = false;
    // Own messages two days old, out of sight of the channel's own reads.
    let tops: Vec<Ts> = (0..40).map(|i| ts(40 * HOUR + i)).collect();
    fx.col.config["lookback_hours_initial"] = json!(48);
    for t in &tops { fx.slack.post("C1", *t, ME, "q"); }
    fx.slack.post("C1", ts(60), "U1", "chatter");
    fx.sync();
    assert_eq!(fx.state().threads.len(), 40);
    for t in &tops { fx.slack.reply("C1", *t, Ts(NOW + 30, t.0 as u32 % 1000), "U1", &format!("a{}", t.0)); }
    for _ in 0..3 {
        fx.later();
        assert!(fx.slack.count("conversations.replies") <= MAX_REPLY_CALLS);
    }
    assert!(tops.iter().all(|t| fx.has(&format!("a{}", t.0))));
}

#[test]
fn no_more_threads_are_followed_than_allowed() {
    let mut fx = Fx::new(json!({}));
    for i in 0..(MAX_THREADS as i64 + 50) { fx.slack.post("C1", ts(10 * HOUR - i), ME, "x"); }
    fx.sync();
    let st = fx.state();
    assert!(st.threads.len() == MAX_THREADS && st.threads.contains_key(&thread_key("C1", ts(10 * HOUR - 249))) && !st.threads.contains_key(&thread_key("C1", ts(10 * HOUR))));
}

#[test]
fn everything_in_a_watched_channel_includes_its_threads() {
    let mut fx = Fx::new(json!({"watch_channels": ["general"]}));
    let top = ts(5 * HOUR);
    fx.slack.post("C1", top, "U1", "topic");
    fx.slack.reply("C1", top, ts(4 * HOUR), "U2", "reply");
    fx.slack.post("D1", ts(3 * HOUR), "U1", "dm");
    fx.slack.reply("D1", ts(3 * HOUR), ts(2 * HOUR), "U1", "dm reply");
    fx.sync();
    assert_eq!(fx.stored(), pairs(&[("watch", "topic"), ("watch", "reply"), ("p2p", "dm"), ("p2p", "dm reply")]));
}

#[test]
fn a_channel_not_joined_is_read_once_search_points_there() {
    let mut fx = Fx::new(json!({}));
    fx.slack.post("C9", ts(HOUR + 5), "U1", "context here");
    fx.slack.post("C9", ts(HOUR), "U1", "ask <@U0ME>");
    fx.sync();
    assert_eq!(fx.stored(), pairs(&[("context", "context here"), ("at_me", "ask @Me")]));
    assert_eq!(fx.rows()[1]["chat_name"], "open-c9");
    fx.sync();
    assert!(!fx.slack.read("conversations.history").contains(&"C9".to_string()));
}

#[test]
fn a_rate_limit_keeps_the_cursors_and_the_next_sync_goes_on() {
    let mut fx = Fx::new(json!({}));
    fx.slack.post("D1", ts(HOUR), "U1", "hi");
    fx.slack.force.insert("conversations.history".into(), Outcome::Limited(200));
    let res = fx.sync();
    assert_eq!((&res["status"], &res["api_status"], res.get("error_kind")), (&json!("ok"), &json!("ok"), None), "no alert: {res}");
    assert!(res["warnings"].to_string().contains("conversations.history: rate limited") && res["pending_conversations"] == 4);
    assert_eq!((fx.slack.count("conversations.history"), fx.state().convs["D1"].cursor), (1, Ts(NOW - 24 * HOUR, 0)));
    fx.slack.force.clear();
    fx.sync();
    assert_eq!(fx.slack.count("conversations.history"), 0, "still inside Retry-After");
    fx.sync();
    assert!(fx.has("hi"));

    // A thread with news stays noted while replies are limited, even when nothing announces it again.
    let top = Ts(NOW + 400, 0);
    fx.now = NOW + 500;
    fx.slack.post("C1", top, ME, "question");
    fx.slack.reply("C1", top, Ts(NOW + 410, 0), "U1", "answer");
    fx.slack.force.insert("conversations.replies".into(), Outcome::Limited(60));
    fx.sync();
    assert!(!fx.has("answer"));
    fx.slack.force.clear();
    fx.slack.force.insert("conversations.history".into(), refused("internal_error"));
    fx.sync();
    assert!(fx.has("answer"));
}

#[test]
fn a_spent_budget_moves_on_to_the_others_next_time() {
    let mut fx = Fx::new(json!({}));
    fx.slack.search_works = false;
    fx.slack.channels = (0..70).map(|i| json!({"id": format!("C{i:03}"), "name": format!("c{i}")})).collect();
    // Always busy private chats must not starve the channels.
    for i in 0..35 { fx.slack.channels.push(json!({"id": format!("D{i:03}"), "is_im": true, "user": "U1"})); fx.slack.post(&format!("D{i:03}"), ts(HOUR), "U1", &format!("d{i}")); }
    for i in 0..70 { fx.slack.post(&format!("C{i:03}"), ts(HOUR), "U1", &format!("<@U0ME> {i}")); }
    let first = fx.sync();
    assert_eq!((fx.slack.count("conversations.history"), &first["pending_conversations"]), (MAX_HISTORY_CALLS, &json!(75)));
    let mut rounds = 1;
    while fx.rows().len() < 105 { fx.sync(); rounds += 1; assert!(fx.slack.count("conversations.history") <= MAX_HISTORY_CALLS && rounds < 10); }
    assert!((0..70).all(|i| fx.has(&format!("@Me {i}"))) && (0..35).all(|i| fx.has(&format!("d{i}"))));
}

#[test]
fn a_read_cut_off_in_the_middle_stores_nothing_half_and_goes_first_next_time() {
    let mut fx = Fx::new(json!({"watch_channels": ["c-big"]}));
    fx.slack.search_works = false;
    fx.slack.channels = (0..27).map(|i| json!({"id": format!("D{i:03}"), "is_im": true, "user": "U1"})).chain([json!({"id": "ZBIG", "name": "c-big"})]).collect();
    for i in 0..900 { fx.slack.post("ZBIG", ts(HOUR - i), "U1", &format!("m{i}")); }
    fx.sync();
    let st = fx.state();
    assert!(fx.rows().is_empty() && st.convs["ZBIG"].resume && st.convs["ZBIG"].cursor == Ts(NOW - 24 * HOUR, 0));
    let res = fx.sync();
    assert_eq!((&fx.slack.read("conversations.history")[..5], fx.rows().len(), &res["warnings"]), (&vec!["ZBIG".to_string(); 5][..], 900, &json!([])));
}

#[test]
fn a_backlog_beyond_five_pages_is_reported() {
    let mut fx = Fx::new(json!({"watch_channels": ["general"]}));
    for i in 0..1100 { fx.slack.post("C1", ts(2 * HOUR - i), "U1", &format!("m{i}")); }
    let res = fx.sync();
    assert!(res["warnings"].to_string().contains("general: more than 1000 new messages") && res["status"] == "ok", "{res}");
    assert!(fx.rows().len() == 1000 && fx.has("m1099") && !fx.has("m99"));
    // Reading back over known messages is no backlog.
    assert_eq!(fx.sync()["warnings"], json!([]));
}

#[test]
fn missing_search_is_only_slower() {
    let mut fx = Fx::new(json!({}));
    fx.slack.scopes = Some(SCOPES.iter().filter(|x| **x != SEARCH_SCOPE).map(|x| x.to_string()).collect());
    fx.slack.force.insert("search.messages".into(), Outcome::Refused { code: "missing_scope".into(), needed: SEARCH_SCOPE.into() });
    fx.slack.post("C1", ts(HOUR), "U1", "<@U0ME> hey");
    let res = fx.sync();
    assert!(res["status"] == "ok" && res["warnings"].to_string().contains("search:read") && fx.has("@Me hey"), "{res}");
    assert_eq!(fx.slack.count("search.messages"), 1);
}

#[test]
fn auth_and_network_failures_are_told_apart() {
    let mut fx = Fx::new(json!({}));
    fx.slack.post("D1", ts(HOUR), "U1", "hi");
    fx.sync();
    let before = fx.state().convs["D1"].cursor;
    let kind = |r: &Value| (s(&r["status"]), s(&r["api_status"]), crate::engines::health::source_kind(r));
    fx.slack.force.insert("auth.test".into(), refused("token_revoked"));
    let res = fx.sync();
    assert_eq!((kind(&res), &res["errors"]), (("error".into(), "auth_failed".into(), "auth"), &json!(["auth.test: token_revoked"])));
    assert_eq!(util::read_json(&fx.dir().join("latest.json"))["team"], "Acme", "still says which workspace it is");
    fx.slack.force.insert("auth.test".into(), Outcome::Transport("connection refused".into()));
    assert_eq!(kind(&fx.sync()), ("error".into(), "error".into(), "network"));
    fx.slack.force.insert("auth.test".into(), Outcome::Limited(5));
    assert_eq!(kind(&fx.sync()), ("ok".into(), "ok".into(), "other"));
    // In the middle of a sync.
    fx.slack.force = [("conversations.history".to_string(), Outcome::Transport("timeout".into()))].into();
    fx.slack.post("D1", Ts(NOW + 60, 0), "U1", "later");
    assert_eq!(kind(&fx.later()), ("partial".into(), "partial".into(), "network"));
    assert_eq!((fx.slack.count("conversations.history"), fx.state().convs["D1"].cursor), (2, before), "gives up quickly and keeps its place");
    fx.slack.force = [("conversations.history".to_string(), Outcome::Refused { code: "missing_scope".into(), needed: "im:history".into() })].into();
    assert_eq!(kind(&fx.sync()), ("error".into(), "auth_failed".into(), "auth"));
    fx.slack.force.clear();
    fx.sync();
    assert!(fx.has("later"));
    // A scope lost since the app was installed: nothing is read at all.
    fx.slack.scopes = Some(vec!["im:read".into()]);
    let res = fx.sync();
    assert!(kind(&res).2 == "auth" && res["errors"].to_string().contains("channels:history") && fx.slack.count("conversations.history") == 0);
}

#[test]
fn unreadable_conversations_do_not_fail_the_sync() {
    let mut fx = Fx::new(json!({}));
    fx.slack.post("D1", ts(HOUR), "U1", "hi");
    fx.slack.force.insert("conversations.history C1".into(), refused("channel_not_found"));
    fx.slack.force.insert("conversations.history C2".into(), refused("internal_error"));
    let res = fx.sync();
    assert_eq!((&res["status"], &res["warnings"], &res["conversations_count"]), (&json!("ok"), &json!(["product-team: internal_error"]), &json!(3)));
    assert!(fx.has("hi"));
    fx.sync();
    assert!(!fx.slack.read("conversations.history").contains(&"C1".to_string()), "left alone for a day");
}

#[test]
fn a_failed_refresh_keeps_the_known_conversations() {
    let mut fx = Fx::new(json!({}));
    fx.sync();
    fx.now += 700;
    fx.slack.force.insert("users.conversations".into(), refused("internal_error"));
    fx.slack.post("D1", Ts(NOW + 60, 0), "U1", "hi");
    let res = fx.sync();
    assert!(res["status"] == "ok" && res["conversations_count"] == 4 && fx.has("hi"), "{res}");
    fx.slack.force.clear();
    fx.slack.channels.remove(0);
    assert_eq!(fx.sync()["conversations_count"], 3);
}

#[test]
fn another_person_or_team_starts_over() {
    let mut fx = Fx::new(json!({}));
    fx.slack.post("D1", ts(HOUR), "U1", "hi");
    fx.sync();
    fx.slack.team = "T02".into();
    fx.sync();
    let ids: Vec<String> = fx.rows().iter().map(|r| s(&r["id"])).collect();
    assert!(ids.len() == 2 && ids[1].starts_with("slack:T02-") && fx.state().team == "T02");
    (fx.slack.user, fx.slack.team) = ("U1".into(), "T01".into());
    fx.sync();
    assert_eq!((fx.state().user, fx.rows().len()), ("U1".to_string(), 2), "the same message is not stored twice");
}

#[test]
fn a_crash_between_rows_and_state_repeats_nothing() {
    let mut fx = Fx::new(json!({}));
    let top = ts(200 * HOUR);
    fx.slack.post("C1", top, "U1", "old");
    fx.slack.reply("C1", top, ts(HOUR), "U1", "<@U0ME>?");
    fx.slack.post("D1", ts(30 * HOUR), "U1", "yesterday");
    fx.slack.post("D1", ts(HOUR), "U1", "hi");
    fx.sync();
    let n = fx.rows().len();
    std::fs::remove_file(state_path(fx.root.path(), "work-slack")).unwrap();
    assert_eq!((fx.sync()["new_count"].clone(), fx.rows().len(), n), (json!(0), n, 3));
    // A damaged state file is no reason to stop either.
    util::atomic_write(&state_path(fx.root.path(), "work-slack"), b"{oops").unwrap();
    let res = fx.sync();
    assert!(res["warnings"].to_string().contains("started over") && fx.rows().len() == n);
}

#[test]
fn two_connections_of_one_workspace_stay_apart() {
    let mut fx = Fx::new(json!({}));
    fx.slack.post("D1", ts(HOUR), "U1", "acme");
    fx.sync();
    let mut other = Slack::new();
    other.team = "T09".into();
    other.post("D1", ts(HOUR), "U1", "client");
    let extra = Collector { connection: "client".into(), primary: false, source_key: "work_slack_client".into(), ..fx.col.clone() };
    sync_with(fx.root.path(), &extra, &other, NOW).unwrap();
    assert_eq!(fx.stored(), pairs(&[("p2p", "acme")]));
    let r = fx.root.path();
    assert!(r.join("inbox/work/slack/client/latest.json").exists() && state_path(r, "client").exists() && fx.state().team == "T01");
    let all: Vec<String> = chat_rows::stored(r, "inbox/work", chat_rows::of_kind("slack").unwrap(), None).map(|m| s(&m["content"])).collect();
    assert_eq!(all, ["acme", "client"]);
}

#[test]
fn without_a_usable_token_nothing_is_sent() {
    let mut fx = Fx::new(json!({"env_var": "ZENO_TEST_UNSET_SLACK_SYNC"}));
    let res = sync(fx.root.path(), &fx.col).unwrap();
    assert_eq!((&res["status"], &res["api_status"], &res["new_count"]), (&json!("partial"), &json!("credential_missing"), &json!(0)));
    assert_eq!(util::read_json(&fx.dir().join("latest.json"))["api_status"], "credential_missing");
    unsafe { std::env::set_var("ZENO_TEST_SLACK_SYNC_BOT", "xoxb-example") };
    fx.col.config = json!({"enabled": true, "env_var": "ZENO_TEST_SLACK_SYNC_BOT", "api_base": "http://127.0.0.1:1"});
    let res = sync(fx.root.path(), &fx.col).unwrap();
    assert!(res["error_kind"] == "auth" && res["errors"].to_string().contains("xoxp-") && !res.to_string().contains("xoxb-example"), "{res}");
    fx.col.config["enabled"] = json!(false);
    assert_eq!(sync(fx.root.path(), &fx.col).unwrap(), json!({"status": "disabled"}));
}

struct Known;
impl Names for Known {
    fn person(&self, id: &str) -> Person { Person { name: if id == "U1" { "Ana".into() } else { id.into() }, app: id == "UBOT" } }
    fn channel(&self, id: &str) -> String { if id == "C1" { "general".into() } else { id.into() } }
}

#[test]
fn slack_markup_becomes_plain_text() {
    for (raw, want) in [
        ("<@U1> and <@U2|bob>, <@U3>", "@Ana and @bob, @U3"),
        ("<#C1> <#C2|dev> <#C1|>", "#general #dev #general"),
        ("<!here> <!channel|channel> <!everyone>", "@here @channel @everyone"),
        ("<!subteam^S1|@ops> <!subteam^S2>", "@ops @S2"),
        ("<https://a.example/x?a=1&amp;b=2|the doc>", "the doc (https://a.example/x?a=1&b=2)"),
        ("<https://a.example/x> <https://a.example/x|https://a.example/x> <http://a.example|a.example>", "https://a.example/x https://a.example/x http://a.example"),
        ("<mailto:a@b.example|a@b.example> <mailto:a@b.example|write>", "a@b.example write (a@b.example)"),
        ("<!date^1392734382^{date_short}|Feb 18, 2014>", "Feb 18, 2014"),
        ("1 &lt; 2 &amp;&amp; 3 &gt; 2, &amp;lt;@U1&amp;gt; &lt;@U1&gt;", "1 < 2 && 3 > 2, &lt;@U1&gt; <@U1>"),
        ("broken <@U1", "broken <@U1"),
    ] { assert_eq!(plain(raw, &Known), want, "{raw}"); }
}

#[test]
fn rows_of_apps_files_and_service_messages() {
    let ctx = normalize::Ctx { team: "T".into(), me: ME.into(), url: "https://acme.slack.com/".into(), channel: "C1".into(), chat_name: "#general".into(), p2p: false };
    let row = |mut m: Value| { m["ts"] = json!("1766712345.123456"); normalize::keep(&m).then(|| normalize::row(&ctx, Ts::parse("1766712345.123456").unwrap(), &m, "watch", &Known)) };
    let text = |m: Value| s(&row(m).unwrap()["content"]);
    for sub in ["channel_join", "channel_leave", "group_join", "channel_topic", "channel_purpose", "channel_name", "channel_archive", "pinned_item", "reminder_add", "tombstone", "message_changed"] {
        assert!(row(json!({"user": "U1", "text": "x", "subtype": sub})).is_none(), "{sub}");
    }
    assert!(row(json!({"user": "U1", "text": " "})).is_none());
    // An alert app: no text, everything in attachments or blocks.
    let app = row(json!({"subtype": "bot_message", "bot_id": "B1", "username": "CI", "text": "", "attachments": [{"fallback": "f", "title": "Build <https://x.example|42>", "text": "failed"}, {"fallback": "only this"}, {"fallback": "[no preview available]"}]})).unwrap();
    assert_eq!((&app["sender"], &app["sender_id"], &app["sender_type"], &app["content"]), (&json!("CI"), &json!("B1"), &json!("app"), &json!("Build 42 (https://x.example)\nfailed\nonly this")));
    assert_eq!(text(json!({"bot_id": "B1", "user": "UBOT", "blocks": [
        {"type": "header", "text": {"type": "plain_text", "text": "Deploy"}}, {"type": "divider"},
        {"type": "section", "text": {"type": "mrkdwn", "text": "by <@U1>"}, "fields": [{"type": "mrkdwn", "text": "a"}, {"type": "mrkdwn", "text": "b"}], "accessory": {"type": "button", "text": {"type": "plain_text", "text": "Open"}}},
        {"type": "rich_text", "elements": [{"type": "rich_text_section", "elements": [{"type": "text", "text": "1 < 2 "}, {"type": "user", "user_id": "U1"}, {"type": "link", "url": "https://y.example"}]}]},
    ]})), "Deploy\nby @Ana\na\nb\n1 < 2 @Anahttps://y.example");
    // A bot user is an app, a person posting through an app is not.
    assert_eq!((row(json!({"user": "UBOT", "bot_id": "B1", "text": "x"})).unwrap()["sender_type"].clone(), row(json!({"user": "U1", "bot_id": "B2", "text": "x"})).unwrap()["sender_type"].clone()), (json!("app"), json!("user")));
    let file = row(json!({"user": "U1", "subtype": "file_share", "text": "see <@U0ME>", "files": [{"id": "F1", "name": "plan.pdf", "size": 12, "mimetype": "application/pdf"}, {"id": "F2", "mode": "tombstone"}]})).unwrap();
    assert_eq!((&file["content"], &file["files"], &file["at_me"]), (&json!("see @U0ME\n📎 plan.pdf"), &json!([{"id": "F1", "name": "plan.pdf", "size": 12, "mime": "application/pdf"}]), &json!(true)));
    let own = row(json!({"user": ME, "text": "note to <@U0ME>"})).unwrap();
    assert_eq!((&own["at_me"], &own["direction"]), (&json!(false), &json!("out")));
    assert_eq!(text(json!({"user": "U1", "text": "字".repeat(9000)})).chars().count(), 8001);
}

#[test]
fn times_are_never_rounded() {
    let t = Ts::parse("1766712345.000001").unwrap();
    assert_eq!((t.raw(), t < Ts::parse("1766712345.000002").unwrap(), Ts(5, 999_999).next()), ("1766712345.000001".into(), true, Ts(6, 0)));
    for bad in ["", "1", "1.2", "a.000001", "1.0000001", "-1.000000"] { assert_eq!(Ts::parse(bad), None, "{bad}"); }
    assert_eq!(serde_json::to_value(User::default()).unwrap()["at"], 0);
}

/// Answers each request on a loopback port with the next canned response and records the request heads.
fn serve(answers: Vec<String>) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (addr, (tx, rx)) = (listener.local_addr().unwrap(), std::sync::mpsc::channel());
    std::thread::spawn(move || for a in answers {
        let Ok(Some((mut sock, _))) = crate::base::testkit::accept_with_timeout(&listener, crate::base::testkit::DEFAULT_ACCEPT_TIMEOUT) else {
            break;
        };
        let _ = sock.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let mut buf = [0u8; 4096];
        let n = sock.read(&mut buf).unwrap_or(0);
        let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
        let _ = sock.write_all(a.as_bytes());
    });
    (format!("http://{addr}"), rx)
}

#[test]
fn the_client_reads_only_and_reports_every_kind_of_answer() {
    let http = |head: &str, body: &str| format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let (base, seen) = serve(vec![
        http("200 OK\r\nx-oauth-scopes: im:read, users:read", r#"{"ok":true}"#), http("200 OK", r#"{"ok":false,"error":"missing_scope","needed":"im:history"}"#),
        http("429 Too Many Requests\r\nRetry-After: 17", ""), http("200 OK\r\nRetry-After: 9", r#"{"ok":false,"error":"ratelimited"}"#),
        http("503 Service Unavailable", "<html>"), http("302 Found\r\nLocation: http://127.0.0.1:1/", ""), http("200 OK", "<html>"),
    ]);
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), &json!({"api_base": format!("{base}/"), "no_proxy": true}), " xoxp-example ").unwrap();
    // Refused before anything is sent.
    assert!(matches!(client.get("chat.postMessage", &[]), Outcome::Refused { .. }));
    let get = || client.get("users.info", &[("user", "U1".into())]);
    assert!(matches!(get(), Outcome::Ok(_, Some(sc)) if sc == ["im:read", "users:read"]));
    let head = seen.recv().unwrap();
    assert!(head.starts_with("GET /users.info?user=U1 ") && head.to_lowercase().contains("authorization: bearer xoxp-example\r\n"), "{head}");
    assert!(matches!(get(), Outcome::Refused { code, needed } if code == "missing_scope" && needed == "im:history"));
    assert!(matches!(get(), Outcome::Limited(17)) && matches!(get(), Outcome::Limited(9)));
    for want in ["http_503", "http_302", "invalid_response"] { assert!(matches!(get(), Outcome::Refused { code, .. } if code == want), "{want}"); }
    let closed = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); format!("http://{}", l.local_addr().unwrap()) };
    let out = Client::new(root.path(), &json!({"api_base": closed, "no_proxy": true}), "xoxp-example").unwrap().get("auth.test", &[]);
    assert!(matches!(&out, Outcome::Transport(e) if !e.contains("xoxp")), "{out:?}");
    // A bot token shows in the answer too.
    let mut sl = Slack::new();
    sl.force.insert("auth.test".into(), Outcome::Ok(json!({"ok": true, "team_id": "T", "user_id": "U", "bot_id": "B"}), None));
    assert!(matches!(identify(&sl), Err(CheckError::Auth(e)) if e == BOT_TOKEN_ERROR));
}
