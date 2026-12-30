//! One sync of one connection (`docs/design/slack-source.md` §3–4): decides what to read within the limits, what to store
//! of it and how far each cursor may move. All requests happen in [`Run::collect`]; [`Run::rows`] only shapes what it kept.
use super::{
    api::{Api, Outcome},
    normalize::{self, Ctx, Names, Person, names_user, parent},
    state::{Conv, Kind, State, Thread, Ts, User, thread_key},
};
use crate::base::{chat_rows, util::{self, arr, s}};
use chrono::Duration as Days;
use serde_json::Value;
use std::{cmp::Reverse, collections::{BTreeMap, BTreeSet, HashMap, HashSet}, path::Path, time::{Duration, Instant}};

pub const MAX_HISTORY_CALLS: usize = 30;
pub const MAX_REPLY_CALLS: usize = 15;
pub const MAX_USER_CALLS: usize = 50;
/// From this many unknown people on, the member list is read instead of asking for each one; at most once a day.
const MEMBERS_FROM: usize = 10;
const MEMBER_PAGES: usize = 10;
const MEMBERS_EVERY_SECS: i64 = 86_400;
/// History calls busy conversations may take before the rarely read ones get their turn.
const ACTIVE_CALLS: usize = 20;
/// No new conversation is read after this; the rest of the time is for names.
const READ_SECS: u64 = 20;
const TOTAL_SECS: u64 = 25;
const PAGE: usize = 200;
pub const MAX_PAGES: usize = 5;
const LIST_PAGES: usize = 10;
const LIST_EVERY_SECS: i64 = 600;
const ACTIVE_SECS: i64 = 3 * 86_400;
/// A conversation with a message in the last hour is read at every sync, a quieter one after `QUIET_SECS`. One silent
/// for longer than `ACTIVE_SECS`, or of which only mentions count, may wait `DORMANT_SECS` as long as search works.
const LIVE_SECS: i64 = 3600;
const QUIET_SECS: i64 = 600;
pub const DORMANT_SECS: i64 = 1800;
/// Syncs do not start to the second.
const REST_SLACK_SECS: i64 = 30;
const MAX_BACKLOG_SECS: i64 = 7 * 86_400;
const OVERLAP_SECS: i64 = 86_400;
const GONE_RETRY_SECS: i64 = 86_400;
const NAME_TTL_SECS: i64 = 30 * 86_400;
pub const MAX_THREADS: usize = 200;
const CONTEXT_BEFORE: usize = 5;
const CONTEXT_REPLIES: usize = 20;
/// After this many requests in a row without an answer the network is taken as down.
const MAX_NET_FAILURES: usize = 2;

const HISTORY: &str = "conversations.history";
const REPLIES: &str = "conversations.replies";
const USERS: &str = "users.info";
const MEMBERS: &str = "users.list";
const SEARCH: &str = "search.messages";

pub fn is_auth_error(code: &str) -> bool {
    matches!(code, "invalid_auth" | "not_authed" | "token_revoked" | "token_expired" | "account_inactive" | "missing_scope" | "not_allowed_token_type")
}
fn is_gone(code: &str) -> bool { matches!(code, "channel_not_found" | "not_in_channel" | "is_archived") }
fn describe(code: &str, needed: &str) -> String { if needed.is_empty() { code.into() } else { format!("{code} ({needed})") } }

pub struct Me { pub id: String, pub handle: String, pub url: String }

pub struct Settings { watch: Vec<String>, exclude: Vec<String>, pub lookback_secs: i64 }
impl Settings {
    pub fn new(cfg: &Value) -> Self {
        let list = |k: &str| arr(&cfg[k]).iter().map(|v| label_key(&s(v))).filter(|v| !v.is_empty()).collect();
        Self { watch: list("watch_channels"), exclude: list("exclude_channels"), lookback_secs: crate::channels::sync::cfg_i64(cfg, "lookback_hours_initial", 24).clamp(1, 168) * 3600 }
    }
}
fn label_key(raw: &str) -> String { raw.trim().trim_start_matches(['#', '@']).trim().to_lowercase() }

enum Fail {
    /// Not possible in this sync (limit, time, token or network); nothing was decided about the conversation.
    Later,
    /// This request got no answer.
    Net,
    Code(String),
}

#[derive(PartialEq)]
enum Access { Read, Skip, Later }

struct Kept { msg: Value, tag: &'static str }

/// A conversation and its threads as they were before this sync read them.
struct Before { conv: Conv, threads: Vec<(String, Thread)> }

pub struct Run<'a> {
    api: &'a dyn Api,
    cfg: Settings,
    me: Me,
    now: i64,
    started: Instant,
    pub state: State,
    kept: BTreeMap<(Ts, String), Kept>,
    before: HashMap<String, Before>,
    members: HashMap<String, User>,
    /// People Slack gave an error for in this sync; their id has to do.
    nameless: HashSet<String>,
    search_works: bool,
    used: HashMap<&'static str, usize>,
    net_failures: usize,
    reads: usize,
    failed_reads: Vec<String>,
    pub auth: Option<String>,
    pub network: Option<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl<'a> Run<'a> {
    /// `state` belongs to this team and user already.
    pub fn new(api: &'a dyn Api, cfg: Settings, me: Me, state: State, now: i64) -> Self {
        let mut run = Self {
            api, cfg, me, now, started: Instant::now(), state, kept: BTreeMap::new(), before: HashMap::new(),
            members: HashMap::new(), nameless: HashSet::new(), search_works: false, used: HashMap::new(), net_failures: 0,
            reads: 0, failed_reads: vec![], auth: None, network: None, errors: vec![], warnings: vec![],
        };
        run.state.paused.retain(|_, until| *until > now);
        if run.state.since == Ts::default() { run.state.since = Ts(now - run.cfg.lookback_secs, 0); }
        run
    }

    pub fn collect(&mut self) {
        self.refresh_list();
        self.search();
        self.read_conversations();
        self.read_threads();
        self.name_people();
        if self.reads == 0 && !self.failed_reads.is_empty() { self.errors.append(&mut self.failed_reads); } else { self.warnings.append(&mut self.failed_reads); }
        self.prune();
        for (method, until) in &self.state.paused {
            let at = chrono::DateTime::from_timestamp(*until, 0).map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default();
            self.warnings.push(format!("{method}: rate limited by Slack until {at}"));
        }
    }

    fn call(&mut self, method: &'static str, params: &[(&str, String)]) -> Result<Value, Fail> {
        let (budget, secs) = match method { HISTORY => (MAX_HISTORY_CALLS, READ_SECS), REPLIES => (MAX_REPLY_CALLS, READ_SECS), USERS => (MAX_USER_CALLS, TOTAL_SECS), MEMBERS => (MEMBER_PAGES, TOTAL_SECS), _ => (usize::MAX, READ_SECS) };
        let used = self.used.entry(method).or_default();
        if self.auth.is_some() || self.net_failures >= MAX_NET_FAILURES || self.state.paused.contains_key(method)
            || *used >= budget || self.started.elapsed() >= Duration::from_secs(secs) { return Err(Fail::Later); }
        *used += 1;
        let out = self.api.get(method, params);
        if !matches!(out, Outcome::Transport(_)) { self.net_failures = 0; }
        match out {
            Outcome::Ok(v, _) => Ok(v),
            Outcome::Limited(secs) => {
                self.state.paused.insert(method.into(), self.now + self.started.elapsed().as_secs() as i64 + secs);
                Err(Fail::Later)
            }
            // Search is only a shortcut: whatever it lacks, the rotation still finds the messages.
            Outcome::Refused { code, needed } if is_auth_error(&code) && !(method == SEARCH && matches!(code.as_str(), "missing_scope" | "not_allowed_token_type")) => {
                self.auth = Some(format!("{method}: {}", describe(&code, &needed)));
                Err(Fail::Later)
            }
            Outcome::Refused { code, needed } => Err(Fail::Code(if is_gone(&code) { code } else { describe(&code, &needed) })),
            Outcome::Transport(e) => {
                self.net_failures += 1;
                self.network = Some(format!("{method}: {}", util::clip(&e, 160)));
                Err(Fail::Net)
            }
        }
    }

    /// Nothing at or before this is new.
    fn floor(&self) -> Ts { self.state.since.max(self.week()) }
    fn week(&self) -> Ts { Ts(self.now - MAX_BACKLOG_SECS, 0) }

    // --- conversation list -------------------------------------------------------------------------------------------

    fn refresh_list(&mut self) {
        if self.now - self.state.listed_at < LIST_EVERY_SECS { return; }
        let (mut found, mut page, mut whole) = (HashSet::new(), String::new(), false);
        for _ in 0..LIST_PAGES {
            let mut params = vec![("types", "public_channel,private_channel,mpim,im".to_string()), ("exclude_archived", "true".into()), ("limit", PAGE.to_string())];
            if !page.is_empty() { params.push(("cursor", page.clone())); }
            match self.call("users.conversations", &params) {
                Ok(v) => {
                    for c in arr(&v["channels"]) {
                        let id = s(&c["id"]);
                        if id.is_empty() || c["is_archived"] == true { continue; }
                        self.know(&id, &c, true);
                        found.insert(id);
                    }
                    page = s(&v["response_metadata"]["next_cursor"]);
                    if page.is_empty() { whole = true; break; }
                }
                Err(Fail::Code(code)) => { self.list_failed(&code); return; }
                Err(_) => return,
            }
        }
        self.state.listed_at = self.now;
        if !whole { self.warnings.push(format!("users.conversations: only the first {} conversations are read", LIST_PAGES * PAGE)); return; }
        for (id, c) in &mut self.state.convs { if !found.contains(id) { c.listed = false; } }
    }

    fn list_failed(&mut self, code: &str) {
        let msg = format!("users.conversations: {code}");
        if self.state.convs.values().any(|c| c.listed) { self.warnings.push(msg) } else { self.errors.push(msg) }
    }

    /// Adds or updates a conversation from Slack's description of it.
    fn know(&mut self, id: &str, c: &Value, listed: bool) {
        let start = Ts(self.now - self.cfg.lookback_secs, 0);
        let conv = self.state.convs.entry(id.into()).or_insert_with(|| Conv { cursor: start, ..Conv::default() });
        conv.kind = if c["is_im"] == true || id.starts_with('D') { Kind::Im } else if c["is_mpim"] == true { Kind::Mpim } else { Kind::Channel };
        let name = s(&c["name"]);
        // Search names a 1:1 conversation after the other person's id.
        if conv.kind == Kind::Im { conv.user = [s(&c["user"]), name, conv.user.clone()].into_iter().find(|u| !u.is_empty()).unwrap_or_default(); }
        else if !name.is_empty() { conv.name = name; }
        if listed {
            if !conv.listed { conv.gone = 0; }
            conv.listed = true;
        }
    }

    // --- which conversations -----------------------------------------------------------------------------------------

    fn conv_keys(&self, id: &str, c: &Conv) -> Vec<String> {
        let mut out = vec![id.to_lowercase(), c.name.to_lowercase(), label_key(&self.chat_name(id, c)), c.user.to_lowercase()];
        if let Some(u) = self.state.users.get(&c.user) { out.extend(u.names.iter().map(|n| label_key(n))); }
        out
    }

    /// `None` = the other person's name is needed first and not known.
    fn excluded(&self, id: &str) -> Option<bool> {
        let c = self.state.convs.get(id)?;
        if self.cfg.exclude.is_empty() { return Some(false); }
        if self.conv_keys(id, c).iter().any(|k| self.cfg.exclude.contains(k)) { return Some(true); }
        (c.kind != Kind::Im || self.state.users.contains_key(&c.user)).then_some(false)
    }

    /// An excluded person must not be read just because their name could not be looked up yet, so that waits.
    fn access(&mut self, id: &str) -> Access {
        if self.excluded(id).is_none() && let Some(user) = self.state.convs.get(id).map(|c| c.user.clone()) { self.lookup(&user); }
        match self.excluded(id) { Some(false) => Access::Read, Some(true) => Access::Skip, None => Access::Later }
    }

    fn watched(&self, id: &str, c: &Conv) -> bool { c.kind == Kind::Channel && [id.to_lowercase(), c.name.to_lowercase()].iter().any(|k| self.cfg.watch.contains(k)) }
    /// Conversations of which everything is stored.
    fn whole(&self, id: &str, c: &Conv) -> bool { c.kind != Kind::Channel || self.watched(id, c) }
    fn blocked(&self, c: &Conv) -> bool { c.gone > 0 && self.now - c.gone < GONE_RETRY_SECS }

    /// Search is only used to learn where to look; what it returns is never stored.
    fn search(&mut self) {
        let floor = self.floor();
        for query in [format!("<@{}>", self.me.id), format!("from:<@{}>", self.me.id), "to:me".to_string()] {
            let v = match self.call(SEARCH, &[("query", query), ("sort", "timestamp".into()), ("sort_dir", "desc".into()), ("count", "100".into())]) {
                Ok(v) => v,
                Err(Fail::Code(code)) => { self.warnings.push(format!("search unavailable ({code}); new messages in channels are found more slowly")); return; }
                Err(_) => return,
            };
            for hit in arr(&v["messages"]["matches"]) {
                let (Some(ts), id) = (Ts::parse(&s(&hit["ts"])), s(&hit["channel"]["id"])) else { continue };
                if id.is_empty() || ts <= floor { continue; }
                if !self.state.convs.contains_key(&id) { self.know(&id, &hit["channel"], false); }
                if self.excluded(&id) == Some(true) || self.blocked(&self.state.convs[&id]) { continue; }
                let thread = url::Url::parse(&s(&hit["permalink"])).ok()
                    .and_then(|u| u.query_pairs().find(|(k, _)| k == "thread_ts").and_then(|(_, v)| Ts::parse(&v))).filter(|p| *p != ts);
                match thread {
                    Some(p) => self.thread_news(&id, p, ts),
                    None => { let c = self.state.convs.get_mut(&id).unwrap(); if ts > c.cursor { c.hint = c.hint.max(ts); } }
                }
            }
        }
        self.search_works = true;
    }

    fn thread_news(&mut self, channel: &str, ts: Ts, latest: Ts) {
        let t = self.state.threads.entry(thread_key(channel, ts)).or_insert_with(|| Thread { channel: channel.into(), ts, ..Thread::default() });
        if latest > t.last { t.news = t.news.max(latest); t.active = t.active.max(latest.0); }
    }

    fn hinted(c: &Conv) -> bool { c.hint > c.cursor || c.resume }

    /// Whether it is time to look at a listed conversation nothing points to.
    fn due(&self, id: &str, c: &Conv) -> bool { self.rested(c.checked, self.rest_secs(id, c)) }

    fn rest_secs(&self, id: &str, c: &Conv) -> i64 {
        let (silent, whole) = (self.now - c.active, self.whole(id, c));
        if whole && silent < LIVE_SECS { return 0; }
        if self.search_works && (!whole || silent >= ACTIVE_SECS) { return DORMANT_SECS; }
        QUIET_SECS
    }

    fn rested(&self, checked: i64, rest: i64) -> bool { checked < self.now && self.now - checked >= rest - REST_SLACK_SECS }

    /// The same for a thread without news.
    fn thread_due(&self, t: &Thread) -> bool {
        let silent = self.now - t.active;
        let rest = if silent < LIVE_SECS { 0 } else { QUIET_SECS };
        let followed = t.mine || self.state.convs.get(&t.channel).is_some_and(|c| self.whole(&t.channel, c));
        followed && silent < ACTIVE_SECS && self.rested(t.checked, rest)
    }

    /// Conversations in reading order, each with the number of history calls after which it has to wait.
    fn order(&self) -> Vec<(String, usize)> {
        let (mut first, mut active, mut others) = (vec![], vec![], vec![]);
        for (id, c) in &self.state.convs {
            if self.blocked(c) || self.excluded(id) == Some(true) { continue; }
            if Self::hinted(c) { first.push((id, c)); }
            else if !c.listed || !self.due(id, c) { continue; }
            else if c.checked > 0 && self.whole(id, c) && self.now - c.active < ACTIVE_SECS { active.push((id, c)); }
            else { others.push((id, c)); }
        }
        first.sort_by_key(|(_, c)| (!c.resume, c.checked, Reverse(c.hint)));
        active.sort_by_key(|(_, c)| c.checked);
        others.sort_by_key(|(id, c)| (c.checked, !self.whole(id, c)));
        let with = |list: &[(&String, &Conv)], cap: usize| list.iter().map(|(id, _)| (id.to_string(), cap)).collect::<Vec<_>>();
        [with(&first, MAX_HISTORY_CALLS), with(&active, ACTIVE_CALLS), with(&others, MAX_HISTORY_CALLS), with(&active, MAX_HISTORY_CALLS)].concat()
    }

    fn read_conversations(&mut self) {
        let (mut done, order) = (HashSet::new(), self.order());
        // Whom to leave out may be said by name, so the names of 1:1 conversations are needed before reading them.
        if !self.cfg.exclude.is_empty() { self.learn(order.iter().map(|(id, _)| self.state.convs[id].user.clone()).collect()); }
        for (id, cap) in order {
            if done.contains(&id) || self.used.get(HISTORY).is_some_and(|n| *n >= cap) { continue; }
            if self.access(&id) != Access::Read { continue; }
            match self.read_history(&id) {
                Ok(()) => self.reads += 1,
                Err(Fail::Later) => break,
                Err(e) => {
                    let name = self.chat_name(&id, &self.state.convs[&id]);
                    let c = self.state.convs.get_mut(&id).unwrap();
                    c.checked = self.now;
                    c.resume = false;
                    if let Fail::Code(code) = e {
                        if is_gone(&code) { c.gone = self.now; c.hint = Ts::default(); self.state.threads.retain(|_, t| t.channel != id); }
                        else { self.failed_reads.push(format!("{name}: {code}")); }
                    }
                }
            }
            done.insert(id);
        }
        self.missing_watched();
    }

    fn missing_watched(&mut self) {
        if self.state.listed_at == 0 { return; }
        let missing: Vec<&String> = self.cfg.watch.iter().filter(|w| !self.state.convs.iter().any(|(id, c)| c.listed && (id.to_lowercase() == **w || c.name.to_lowercase() == **w))).collect();
        if !missing.is_empty() { self.warnings.push(format!("watch_channels not found (only channels you have joined can be watched): {}", missing.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(", "))); }
    }

    /// Conversations whose turn it is but which this sync did not get to.
    pub fn pending(&self) -> usize { self.readable().filter(|(id, c)| Self::hinted(c) || self.due(id, c)).count() }
    pub fn conversations(&self) -> usize { self.readable().count() }
    fn readable(&self) -> impl Iterator<Item = (&String, &Conv)> { self.state.convs.iter().filter(|(id, c)| c.listed && !self.blocked(c) && self.excluded(id) != Some(true)) }

    // --- reading -----------------------------------------------------------------------------------------------------

    fn remember(&mut self, id: &str) {
        if self.before.contains_key(id) { return; }
        let threads = self.state.threads.iter().filter(|(_, t)| t.channel == id).map(|(k, t)| (k.clone(), t.clone())).collect();
        self.before.insert(id.into(), Before { conv: self.state.convs[id].clone(), threads });
    }

    fn read_history(&mut self, id: &str) -> Result<(), Fail> {
        self.remember(id);
        let conv = self.state.convs[id].clone();
        let (whole, cursor) = (self.whole(id, &conv), conv.cursor.max(self.week()));
        let oldest = Ts(cursor.0 - OVERLAP_SECS, cursor.1).max(self.week());
        let (mut msgs, mut page, mut more) = (BTreeMap::new(), String::new(), true);
        // Newest first. Behind the cursor only thread activity is of interest, which is worth extra pages only where all
        // threads count.
        for _ in 0..MAX_PAGES {
            let mut params = vec![("channel", id.to_string()), ("oldest", oldest.raw()), ("limit", PAGE.to_string())];
            if !page.is_empty() { params.push(("cursor", page.clone())); }
            let v = match self.call(HISTORY, &params) {
                Ok(v) => v,
                Err(e) => {
                    if !msgs.is_empty() { self.state.convs.get_mut(id).unwrap().resume = true; }
                    return Err(e);
                }
            };
            msgs.extend(arr(&v["messages"]).into_iter().filter_map(|m| Some((Ts::parse(&s(&m["ts"]))?, m))));
            page = s(&v["response_metadata"]["next_cursor"]);
            more = v["has_more"] == true && !page.is_empty();
            if !more || (!whole && msgs.first_key_value().is_some_and(|(ts, _)| *ts <= cursor)) { break; }
        }
        if more && msgs.first_key_value().is_some_and(|(ts, _)| *ts > cursor) {
            self.warnings.push(format!("{}: more than {} new messages; older ones were skipped", self.chat_name(id, &conv), MAX_PAGES * PAGE));
        }
        let msgs: Vec<(Ts, Value)> = msgs.into_iter().collect();
        for (i, (ts, msg)) in msgs.iter().enumerate() {
            self.reveal_thread(id, *ts, msg, whole);
            if *ts <= cursor || !normalize::keep(msg) { continue; }
            let own = msg["user"] == self.me.id.as_str();
            let at_me = self.names_me(msg);
            let Some(tag) = self.top_tag(&conv, whole, msg) else { continue };
            self.keep(id, *ts, msg, tag);
            if !whole {
                for (t, m) in msgs[..i].iter().rev().filter(|(_, m)| normalize::human(m) && normalize::keep(m)).take(CONTEXT_BEFORE) { self.keep(id, *t, m, chat_rows::TAG_CONTEXT); }
            }
            // Later replies to it concern the owner; a reply days later shows up nowhere else.
            if (own || at_me) && conv.kind != Kind::Im && parent(msg).is_none() {
                self.state.threads.entry(thread_key(id, *ts)).or_insert_with(|| Thread { channel: id.into(), ts: *ts, last: *ts, mine: true, seen: true, active: ts.0, ..Thread::default() });
                self.reveal_thread(id, *ts, msg, whole);
            }
        }
        let newest = msgs.last().map(|(ts, _)| *ts).unwrap_or_default();
        let now = self.now;
        let c = self.state.convs.get_mut(id).unwrap();
        // A hinted message that did not come back was deleted meanwhile; after a complete read it must not hint again.
        c.cursor = cursor.max(newest).max(if more { Ts::default() } else { c.hint });
        c.active = c.active.max(newest.0);
        (c.hint, c.resume, c.gone, c.checked) = (Ts::default(), false, 0, now);
        Ok(())
    }

    fn names_me(&self, msg: &Value) -> bool { msg["user"] != self.me.id.as_str() && names_user(&normalize::raw_text(msg), &self.me.id) }

    /// Tag of a message on its own merits; `None` = not stored.
    fn top_tag(&self, conv: &Conv, whole: bool, msg: &Value) -> Option<&'static str> {
        if self.names_me(msg) { return Some(chat_rows::TAG_AT_ME); }
        if whole { return Some(if conv.kind == Kind::Im { chat_rows::TAG_P2P } else { chat_rows::TAG_WATCH }); }
        (msg["user"] == self.me.id.as_str()).then_some(chat_rows::TAG_OWN)
    }

    /// Notes a newer reply announced by a thread's first message.
    fn reveal_thread(&mut self, channel: &str, ts: Ts, msg: &Value, whole: bool) {
        if parent(msg).is_some() { return; }
        let latest = Ts::parse(&s(&msg["latest_reply"])).unwrap_or_default();
        let me = self.me.id.as_str();
        let hint = whole || msg["user"] == me || msg["subscribed"] == true || arr(&msg["reply_users"]).iter().any(|u| u == me) || self.names_me(msg);
        let (floor, now) = (self.floor(), self.now);
        match self.state.threads.get_mut(&thread_key(channel, ts)) {
            // Nothing new: that also answers this thread's turn in the rotation.
            Some(t) if latest <= t.last => t.checked = now,
            Some(t) if t.mine || hint => t.news = t.news.max(latest),
            None if hint && latest > floor => self.thread_news(channel, ts, latest),
            _ => {}
        }
    }

    fn keep(&mut self, channel: &str, ts: Ts, msg: &Value, tag: &'static str) {
        let key = (ts, channel.to_string());
        if self.kept.get(&key).is_none_or(|k| k.tag == chat_rows::TAG_CONTEXT && tag != chat_rows::TAG_CONTEXT) { self.kept.insert(key, Kept { msg: msg.clone(), tag }); }
    }

    fn read_threads(&mut self) {
        let left_out: HashSet<String> = self.state.threads.values().map(|t| &t.channel).filter(|c| self.excluded(c) == Some(true)).cloned().collect();
        self.state.threads.retain(|_, t| !left_out.contains(&t.channel));
        let mut order: Vec<(bool, i64, String)> = self.state.threads.iter().filter(|(_, t)| t.news > t.last || self.thread_due(t))
            .map(|(k, t)| (t.news <= t.last, t.checked, k.clone())).collect();
        order.sort();
        for (_, _, key) in order {
            let channel = self.state.threads[&key].channel.clone();
            match self.access(&channel) { Access::Read => {} Access::Later => continue, Access::Skip => { self.state.threads.remove(&key); continue; } }
            match self.read_thread(&key) {
                Ok(()) => {}
                Err(Fail::Later) => break,
                Err(Fail::Code(code)) if is_gone(&code) || matches!(code.as_str(), "thread_not_found" | "message_not_found") => { self.state.threads.remove(&key); }
                Err(e) => {
                    if let Fail::Code(code) = e { self.warnings.push(format!("{} (thread): {code}", self.chat_name(&channel, &self.state.convs[&channel]))); }
                    self.state.threads.get_mut(&key).unwrap().checked = self.now;
                }
            }
        }
    }

    /// Replies after `from`, oldest first as Slack sends them, and whether more follow.
    fn replies(&mut self, t: &Thread, from: Option<Ts>, pages: usize, out: &mut BTreeMap<Ts, Value>) -> Result<bool, Fail> {
        let mut page = String::new();
        for _ in 0..pages {
            let mut params = vec![("channel", t.channel.clone()), ("ts", t.ts.raw()), ("limit", PAGE.to_string())];
            if let Some(from) = from { params.push(("oldest", from.raw())); }
            if !page.is_empty() { params.push(("cursor", page.clone())); }
            let v = self.call(REPLIES, &params)?;
            out.extend(arr(&v["messages"]).into_iter().filter_map(|m| Some((Ts::parse(&s(&m["ts"]))?, m))));
            page = s(&v["response_metadata"]["next_cursor"]);
            if v["has_more"] != true || page.is_empty() { return Ok(false); }
        }
        Ok(true)
    }

    fn read_thread(&mut self, key: &str) -> Result<(), Fail> {
        let t = self.state.threads[key].clone();
        let Some(conv) = self.state.convs.get(&t.channel).cloned() else { return Err(Fail::Code("thread_not_found".into())) };
        self.remember(&t.channel);
        let (whole, floor, mut msgs) = (self.whole(&t.channel, &conv), self.floor(), BTreeMap::new());
        let more = if t.seen { self.replies(&t, Some(t.last), MAX_PAGES, &mut msgs)? }
            // A thread seen for the first time is read from its start; of a long one, the start and what can be new.
            else { self.replies(&t, None, 1, &mut msgs)? && self.replies(&t, Some(floor.max(t.last)), MAX_PAGES, &mut msgs)? };
        let own = |m: &Value| m["user"] == self.me.id.as_str();
        let mine = |run: &Self, m: &Value| own(m) || run.names_me(m);
        let involved = if t.seen || whole { Some(t.ts) } else { msgs.iter().find(|(_, m)| mine(self, m)).map(|(ts, _)| *ts) };
        let is_mine = t.mine || msgs.values().any(|m| mine(self, m));
        let from = if t.seen { t.last } else { t.last.max(floor) };
        let fresh: Vec<Ts> = involved.map(|i| msgs.keys().copied().filter(|ts| *ts != t.ts && *ts > from && *ts >= i).collect()).unwrap_or_default();
        for ts in &fresh {
            let m = &msgs[ts];
            if !normalize::keep(m) { continue; }
            let tag = if self.names_me(m) { chat_rows::TAG_AT_ME } else if conv.kind == Kind::Im { chat_rows::TAG_P2P } else if is_mine { chat_rows::TAG_THREAD } else { chat_rows::TAG_WATCH };
            self.keep(&t.channel, *ts, m, tag);
        }
        if !t.seen && let Some(first) = fresh.first() {
            if let Some(m) = msgs.get(&t.ts).filter(|m| normalize::keep(m)) {
                let tag = Some(t.ts).filter(|ts| *ts > floor).and_then(|_| self.top_tag(&conv, whole, m)).unwrap_or(chat_rows::TAG_CONTEXT);
                self.keep(&t.channel, t.ts, m, tag);
            }
            for (ts, m) in msgs.range(..first).rev().filter(|(ts, m)| **ts != t.ts && normalize::keep(m)).take(CONTEXT_REPLIES) { self.keep(&t.channel, *ts, m, chat_rows::TAG_CONTEXT); }
        }
        let last = t.last.max(msgs.keys().next_back().copied().unwrap_or_default());
        let now = self.now;
        let e = self.state.threads.get_mut(key).unwrap();
        // Like a hint: an announced reply that a complete read does not show is gone.
        e.last = if more { last } else { last.max(t.news) };
        if more { e.news = t.news.max(last.next()); }
        e.active = e.active.max(last.0);
        (e.mine, e.seen, e.checked) = (is_mine, involved.is_some(), now);
        Ok(())
    }

    fn prune(&mut self) {
        let now = self.now;
        let State { convs, threads, users, .. } = &mut self.state;
        // Longer than they are followed: a quiet conversation keeps showing the same old thread as if it had news.
        threads.retain(|_, t| convs.contains_key(&t.channel) && now - t.active < MAX_BACKLOG_SECS);
        if threads.len() > MAX_THREADS {
            let mut keys: Vec<_> = threads.iter().map(|(k, t)| (t.news <= t.last, Reverse(t.active), k.clone())).collect();
            keys.sort();
            for (_, _, k) in keys.drain(MAX_THREADS..) { threads.remove(&k); }
        }
        let busy: HashSet<&String> = threads.values().map(|t| &t.channel).collect();
        convs.retain(|id, c| c.listed || busy.contains(id) || now - c.checked.max(c.active).max(c.hint.0).max(c.cursor.0) < MAX_BACKLOG_SECS);
        users.retain(|_, u| now - u.at < 3 * NAME_TTL_SECS);
    }

    // --- names -------------------------------------------------------------------------------------------------------

    /// Learns the names the kept messages show. A row is written once and never changed, so a conversation with people the
    /// limits left no time to ask about goes back to where it was and is read again at the next sync, when more are known.
    fn name_people(&mut self) {
        let mut needed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for ((_, channel), k) in &self.kept { needed.entry(channel.clone()).or_default().extend(normalize::people(&k.msg)); }
        for (id, people) in &mut needed { people.extend(self.state.convs.get(id).map(|c| c.user.clone()).filter(|u| !u.is_empty())); }
        let unknown: BTreeSet<&String> = needed.values().flatten().filter(|p| self.wants(p)).collect();
        self.expect_unknown(unknown.len());
        // Fewest unknown first, so that one crowded channel does not hold up the private messages.
        let mut needed: Vec<(String, BTreeSet<String>)> = needed.into_iter().collect();
        needed.sort_by_cached_key(|(_, people)| people.iter().filter(|p| self.wants(p)).count());
        for (_, people) in &needed { self.learn(people.clone()); }
        for (id, people) in needed {
            if people.iter().all(|p| self.state.users.contains_key(p) || self.nameless.contains(p)) { continue; }
            let Some(Before { conv, threads }) = self.before.remove(&id) else { continue };
            self.kept.retain(|(_, channel), _| *channel != id);
            self.state.threads.retain(|_, t| t.channel != id);
            self.state.threads.extend(threads);
            self.state.convs.insert(id, Conv { resume: true, ..conv });
        }
    }

    /// Learns the names of `people`, as far as the limits allow; those never heard of come first.
    fn learn(&mut self, mut people: BTreeSet<String>) {
        people.retain(|id| self.wants(id));
        self.expect_unknown(people.len());
        people.retain(|id| match self.members.remove(id) { Some(u) => { self.state.users.insert(id.clone(), u); false } None => true });
        let (known, new): (Vec<String>, Vec<String>) = people.into_iter().partition(|id| self.state.users.contains_key(id));
        for id in new.iter().chain(&known) { self.lookup(id); }
    }

    fn wants(&self, id: &str) -> bool { !id.is_empty() && !self.nameless.contains(id) && self.state.users.get(id).is_none_or(|u| self.now - u.at >= NAME_TTL_SECS) }

    /// Reads the member list when so many names are missing that asking one by one would take longer.
    fn expect_unknown(&mut self, people: usize) {
        if people < MEMBERS_FROM || self.now - self.state.members_at < MEMBERS_EVERY_SECS { return; }
        let mut page = String::new();
        for _ in 0..MEMBER_PAGES {
            let mut params = vec![("limit", PAGE.to_string())];
            if !page.is_empty() { params.push(("cursor", page.clone())); }
            let v = match self.call(MEMBERS, &params) {
                Ok(v) => v,
                // Refused: the people are asked for one by one, and the list not again today.
                Err(Fail::Code(_)) => { self.state.members_at = self.now; return; }
                Err(_) => return,
            };
            self.state.members_at = self.now;
            self.members.extend(arr(&v["members"]).iter().map(|u| (s(&u["id"]), User::new(u, self.now))));
            page = s(&v["response_metadata"]["next_cursor"]);
            if page.is_empty() { return; }
        }
    }

    fn lookup(&mut self, id: &str) {
        if !self.wants(id) { return; }
        let user = match self.call(USERS, &[("user", id.to_string())]) {
            Ok(v) => User::new(&v["user"], self.now),
            Err(Fail::Code(code)) if matches!(code.as_str(), "user_not_found" | "user_not_visible" | "users_not_found") => User { at: self.now, ..User::default() },
            Err(Fail::Code(_)) => { self.nameless.insert(id.into()); return; }
            Err(_) => return,
        };
        self.state.users.insert(id.into(), user);
    }

    // --- rows --------------------------------------------------------------------------------------------------------

    /// The rows to append to today's file: whatever was kept and is not stored in `dir` yet, oldest first. A day file never
    /// holds a message younger than its date, so the files since the oldest kept message are enough. Older than the
    /// backlog is only the start of an old thread; that it may be stored twice is better than reading years of files.
    pub fn rows(&mut self, dir: &Path) -> Vec<Value> {
        let kept = std::mem::take(&mut self.kept);
        let Some(((oldest, _), _)) = kept.first_key_value() else { return vec![] };
        let since = chrono::DateTime::from_timestamp(oldest.0.max(self.week().0), 0).map(|t| t.with_timezone(&chrono::Local).date_naive() - Days::days(1));
        let stored: HashSet<String> = chat_rows::day_files(dir, since).iter().flat_map(|p| util::jsonl(p)).map(|r| s(&r["id"])).collect();
        let mut out = vec![];
        for ((ts, channel), k) in kept {
            if stored.contains(&normalize::message_id(&self.state.team, &channel, ts)) { continue; }
            let conv = self.state.convs.get(&channel).cloned().unwrap_or_default();
            let ctx = Ctx {
                team: self.state.team.clone(), me: self.me.id.clone(), url: self.me.url.clone(), chat_name: self.chat_name(&channel, &conv),
                channel, p2p: conv.kind == Kind::Im,
            };
            let mut row = normalize::row(&ctx, ts, &k.msg, k.tag, self);
            row["received_at"] = util::unix_iso(self.now).into();
            out.push(row);
        }
        out
    }

    /// The name shown for a conversation; ids stand in for unknown names.
    fn chat_name(&self, id: &str, c: &Conv) -> String {
        match c.kind {
            Kind::Im => self.state.users.get(&c.user).map(|u| u.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| if c.user.is_empty() { id.into() } else { c.user.clone() }),
            // Without `#`: in a to-do's title that would be read as a tag.
            Kind::Channel => if c.name.is_empty() { id.into() } else { c.name.clone() },
            Kind::Mpim => {
                // `mpdm-alice--bob--carol-1`
                let list = c.name.strip_prefix("mpdm-").and_then(|n| n.rsplit_once('-')).map_or("", |(n, _)| n);
                let others: Vec<&str> = list.split("--").filter(|h| !h.is_empty() && *h != self.me.handle).collect();
                if others.is_empty() { if c.name.is_empty() { id.into() } else { c.name.clone() } } else { others.join(", ") }
            }
        }
    }
}

impl Names for Run<'_> {
    fn person(&self, id: &str) -> Person {
        let u = self.state.users.get(id).cloned().unwrap_or_default();
        Person { name: if u.name.is_empty() { id.into() } else { u.name }, app: u.app }
    }
    fn channel(&self, id: &str) -> String { self.state.convs.get(id).map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| id.into()) }
}
