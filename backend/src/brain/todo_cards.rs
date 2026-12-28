//! Writes the message cards of open to-dos ([`crate::todo_card`], docs/design/todo-card.md) and keeps them current. A
//! thread of `zeno-server` looks every [`EVERY_SECS`]: to-dos of any origin are covered, and triage never waits for it.
//!
//! One tool-less single shot per workspace writes the cards of a batch, with that workspace's messages, memory,
//! repositories and session results only; a second one picks the files of actions about code ([`code`]). A card is
//! written again once its [`Workspace::basis`] changed. One with reply points also gets a draft through
//! [`crate::draft_compose`]. Nothing is ever sent.
mod code;
use super::{BrainConfig, oneshot, providers::redact_secrets};
use crate::{
    chat_rows, config::Domains, context::Context, domain_guard, draft_compose, events::{self, array}, evidence, feishu_ids,
    http::{self, Http}, i18n::{self, Locale}, memory, next_input, outbox, overview, perf_cache::{self, FileStamp}, prompts,
    projects::{self, ProjectRepo}, proposals, runners::managed_cli, sessions::{self, Scope},
    signals::Signals, sources::{self, Collector}, sources_api, timestamps, todo_card::{self, Action, Card, Entry, Lead, Replied},
    todos::{self, Todo, Todos}, untrusted, usage::{self, UsageRow}, util::{self, Lock, Result, s},
};
use chrono::Local;
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, time::{Duration, Instant}};

/// Raised when the prompt changes so much that the cards are worth writing again.
const WORDING: u32 = 2;
const EVERY_SECS: u64 = 30;
/// Without any change on disk a pass is only due this often, for the retries.
const IDLE_SECS: u64 = 600;
/// Cards written in one pass, and in one call.
const PER_PASS: usize = 20;
const PER_CALL: usize = 6;
const CALL_SECONDS: u64 = 180;
const EFFORT: &str = "low";
/// Pauses after the first, second and third failed attempt; a to-do gets no further one.
const RETRY_SECS: [i64; 3] = [600, 3_600, 21_600];
/// How far back every pass looks for the owner's replies. A new card also looks at everything since its message.
const REPLY_HOURS: i64 = 72;
const BEFORE: usize = 4;
const AFTER: usize = 3;
const MSG_CHARS: usize = 600;
const NEAR_CHARS: usize = 200;
const DETAIL_CHARS: usize = 600;
const BODY_CHARS: usize = 240;
const REPLIED_CHARS: usize = 200;
const POINTS_CHARS: usize = 400;
const MAX_ACTIONS: usize = 3;
/// Messages triage noted on the to-do after the first one, newest last.
const LATER: usize = 3;
const RESULT_CHARS: usize = 800;
/// A longer instruction is dropped: a cut one would say something else.
const INSTRUCTION_CHARS: usize = 900;

/// Never returns: keeps the cards current while the server runs.
pub fn watch(root: &Path) {
    let (mut last, mut seen, mut ran) = (String::new(), vec![], Instant::now());
    while !crate::runtime::cancelled() {
        std::thread::sleep(Duration::from_secs(EVERY_SECS));
        let now = stamps(root);
        if now == seen && ran.elapsed() < Duration::from_secs(IDLE_SECS) { continue; }
        (seen, ran) = (now, Instant::now());
        let error = run(root).err().map(|e| events::redact(&e, 200)).unwrap_or_default();
        // A lasting problem is logged once.
        if !error.is_empty() && error != last { events::log_warn(root, &format!("To-do cards: {error}")); }
        last = error;
    }
}

/// What a pass depends on: the to-dos, cards and sessions, the engine, and the last sync of the messages.
fn stamps(root: &Path) -> Vec<Option<FileStamp>> {
    let mut paths: Vec<_> = ["state/sync_status.json", "config/brain.json", "config/events.json", "config/domains.json"].iter().map(|p| root.join(p)).collect();
    for d in perf_cache::domains(root).iter().flat_map(|r| &r.domains) { paths.extend([Todos::new(root).path(&d.id), todo_card::path(root, &d.id), root.join("state/proposals").join(&d.id)]); }
    paths.iter().map(|p| perf_cache::file_stamp(p)).collect()
}

/// One pass. Without an engine, or with automatic triage switched off, only replies and removed to-dos are looked after.
fn run(root: &Path) -> Result<()> {
    let events_cfg = util::read_json(&root.join("config/events.json"));
    let (_, cfg) = super::load(root, &events_cfg)?;
    let write = cfg.mode != "disabled" && events_cfg["triage_prescreen"]["enabled"] != false && oneshot::supported(root, &cfg, oneshot::Need::Text);
    pass(root, write.then_some(&cfg))
}

pub(crate) fn pass(root: &Path, cfg: Option<&BrainConfig>) -> Result<()> {
    let Some(_running) = Lock::try_acquire(root, "todo-cards-run.lock") else { return Ok(()) };
    let store = Todos::new(root);
    let reg = store.registry()?;
    todo_card::keep_domains(root, &reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>());
    let (mut left, mut failed) = (PER_PASS, None);
    for d in reg.domains.iter().filter(|d| store.path(&d.id).is_file()) {
        let done = store.list(&d.id, true).and_then(|todos| {
            let ws = Workspace { root, reg: &reg, id: &d.id, label: &d.label, inbox: &d.inbox, signals: Signals::load(root) };
            ws.tidy(&todos)?;
            match cfg { Some(cfg) => ws.write(cfg, &todos, &mut left), None => Ok(()) }
        });
        // One workspace's problem does not stop the others.
        if let Err(e) = done { failed.get_or_insert(format!("{}: {e}", d.id)); }
    }
    failed.map_or(Ok(()), Err)
}

/// A message source a card can be about; `id:` marks and work items are none.
fn message_id(todo: &Todo) -> Option<&str> {
    todo.source_ids.iter().map(String::as_str).find(|id| {
        crate::wechat_policy::is_wechat_id(id) || chat_rows::of_id(id).is_some() || ["om_", "mail:", "wecom:", "dingtalk:", "dt:"].iter().any(|p| id.starts_with(p))
    })
}
fn is_open(t: &Todo) -> bool { !t.done && !t.rejected }

/// The last time named in the to-do's lines (source or update): new to-dos come first.
fn newest_time(t: &Todo) -> String {
    t.details.iter().flat_map(|d| util::matches(r"\d{4}-\d{2}-\d{2}(?: \d{2}:\d{2})?", d)).map(|m| m.groups[0].clone()).max().unwrap_or_default()
}

fn due(e: Option<&Entry>, basis: &str, now: i64) -> bool {
    let Some(e) = e else { return true };
    if e.basis == basis { return false; }
    if e.tried != basis { return true; }
    let pause = e.attempts.checked_sub(1).map(|n| RETRY_SECS.get(n as usize).copied());
    match pause { None => true, Some(Some(secs)) => now - e.tried_at >= secs, Some(None) => false }
}

fn micros(raw: &str) -> Option<i64> { timestamps::parse_str(raw).map(|t| t.micros) }
fn row_time(row: &Value) -> &str { util::first_str(row, &["timestamp", "create_time", "received_at", "date"]).unwrap_or("") }
fn chat_of(row: &Value) -> String { util::first_str(row, &["chat_id", "chat_username", "wx_chat_hash"]).unwrap_or("").into() }
/// A stored WeChat group without a type says `p2p`, so its id decides.
fn is_direct(row: &Value) -> bool { s(&row["chat_type"]).eq_ignore_ascii_case("p2p") && !s(&row["chat_username"]).ends_with("@chatroom") }
/// The row of an answer about item `i`, which the prompt numbered from 1.
fn numbered(rows: &Value, i: usize) -> Option<&Value> { array(rows).iter().find(|r| s(&r["n"]).trim().trim_start_matches('#').parse() == Ok(i + 1)) }
fn tidy_text(raw: &str, cap: usize) -> String { util::clip(&util::clean(&redact_secrets(raw)), cap) }

/// The owner's answer among `rows` (their own messages) to what they were asked last: a quote or thread reply to one of
/// the to-do's messages, or a message of the same chat that triage noted on the to-do. The earliest counts.
fn find_reply(e: &Entry, todo: &Todo, rows: &[Value]) -> Option<Replied> {
    let asked = micros(&e.asked).unwrap_or(i64::MAX);
    rows.iter().filter(|r| {
        let id = s(&r["id"]);
        if id.is_empty() || micros(row_time(r)).is_none_or(|at| at < asked) { return false; }
        if ["reply_to", "thread_id"].iter().any(|k| r[*k].as_str().is_some_and(|q| q != id && todo.source_ids.iter().any(|i| i == q))) { return true; }
        !e.chat.is_empty() && chat_of(r) == e.chat && todo.source_ids.contains(&id)
    }).min_by_key(|r| micros(row_time(r)).unwrap_or(i64::MAX))
        .map(|r| Replied { text: tidy_text(&s(&r["content"]), REPLIED_CHARS), message_id: s(&r["id"]), at: row_time(r).into() })
}

/// Link that opens the chat in the Feishu (or Lark) app.
fn chat_url(row: &Value, cols: &[Collector], domain: &str) -> Option<String> {
    let chat = s(&row["chat_id"]);
    if !s(&row["id"]).starts_with("om_") || !util::is_match(r"^oc_[A-Za-z0-9]+$", &chat) { return None; }
    let lark = cols.iter().find(|c| c.domain == domain && c.kind == "feishu" && c.enabled()).is_some_and(|c| sources_api::is_lark(&s(&c.config["profile"])));
    Some(format!("https://applink.{}/client/chat/open?openChatId={chat}", if lark { "larksuite.com" } else { "feishu.cn" }))
}

/// A to-do on its way to a card. `fresh`: it has no session yet.
struct Item<'a> { todo: &'a Todo, entry: Entry, lead: Lead, lines: Vec<String>, fresh: bool }

struct Workspace<'a> { root: &'a Path, reg: &'a Domains, id: &'a str, label: &'a str, inbox: &'a str, signals: Signals }

/// An action as the model gave it, checked. `repo` is one of the workspace's; `terms` are what to look for in it.
struct Planned { text: String, prompt: String, repo: Option<ProjectRepo>, terms: Vec<String>, files: Vec<String> }

impl Workspace<'_> {
    /// Drops the cards of deleted to-dos and notes replies the owner has sent meanwhile.
    fn tidy(&self, todos: &[Todo]) -> Result<()> {
        let doc = todo_card::load(self.root, self.id)?;
        let by_id: HashMap<&str, &Todo> = todos.iter().map(|t| (t.id.as_str(), t)).collect();
        let waiting: Vec<_> = doc.cards.iter().filter_map(|(id, e)| {
            let unanswered = !e.own && e.card.as_ref()?.replied.is_none();
            unanswered.then_some((id, e, *by_id.get(id.as_str())?))
        }).collect();
        let rows = if waiting.is_empty() { vec![] } else { self.own_messages() };
        let replies: HashMap<String, Replied> = waiting.into_iter().filter_map(|(id, e, todo)| Some((id.clone(), find_reply(e, todo, &rows)?))).collect();
        if replies.is_empty() && doc.cards.keys().all(|id| by_id.contains_key(id.as_str())) { return Ok(()); }
        todo_card::update(self.root, self.id, |doc| {
            doc.cards.retain(|id, _| by_id.contains_key(id.as_str()));
            for (id, r) in replies { if let Some(c) = doc.cards.get_mut(&id).and_then(|e| e.card.as_mut()) { c.replied.get_or_insert(r); } }
        })
    }

    fn mine(&self, row: &Value) -> bool { self.signals.is_self(row) }

    /// The owner's messages of the last [`REPLY_HOURS`] in this workspace.
    fn own_messages(&self) -> Vec<Value> {
        let mut rows = array(&overview::feishu(self.root, self.inbox, (REPLY_HOURS / 24) as usize)["window_messages"]).to_vec();
        rows.extend(overview::wechat_rows(self.root, REPLY_HOURS, 1000).into_iter().filter(|r| events::message_domain(self.reg, &r["domain"]).as_deref() == Some(self.id)));
        rows.extend(chat_rows::recent(self.root, self.inbox, REPLY_HOURS).into_iter().map(|(_, r)| r));
        rows.retain(|r| self.mine(r));
        rows
    }

    /// The owner's messages in the chat of `id` since it was sent.
    fn own_since(&self, id: &str, time: &str) -> Vec<Value> {
        let Some(at) = micros(time) else { return vec![] };
        let window = (Local::now().timestamp() - at.div_euclid(1_000_000)).max(0) + 60;
        evidence::chat_neighbours(self.root, id, window).filter(|n| n.domain == self.id)
            .map(|n| n.rows.into_iter().map(|(_, r)| r).filter(|r| self.mine(r)).collect()).unwrap_or_default()
    }

    /// What the to-do's card depends on: its text, the messages noted on it and where its session stands.
    fn basis(&self, todo: &Todo, session: Option<&Value>) -> String {
        let details: Vec<&str> = todo.details.iter().map(String::as_str).filter(|d| !todos::is_workbench_note(d)).collect();
        let turn = session.map(|v| json!([v["session_id"], v["session_status"], v["finished_at"]]));
        util::sha256(json!([WORDING, todo.text, details, todo.source_ids, turn]).to_string(), 16)
    }

    /// An agent works on the to-do or is about to: its card would be outdated right away.
    fn is_busy(&self, todo: &Todo, session: Option<&Value>) -> bool {
        if session.is_some_and(|v| matches!(v["session_status"].as_str(), Some("running" | "queued"))) { return true; }
        let queue = sessions::queue::load_queue(self.root, &Scope::todo(self.id, &todo.id));
        !queue.paused && !queue.items.is_empty()
    }

    fn write(&self, cfg: &BrainConfig, todos: &[Todo], left: &mut usize) -> Result<()> {
        let (before, now) = (todo_card::load(self.root, self.id)?.cards, Local::now().timestamp());
        let running = proposals::todo_session_summaries(self.root, self.id);
        let mut open: Vec<(&Todo, &str, String)> = todos.iter().filter(|t| is_open(t)).filter_map(|t| {
            let (id, session) = (message_id(t)?, running.get(&t.id));
            let basis = self.basis(t, session);
            (due(before.get(&t.id), &basis, now) && !self.is_busy(t, session)).then_some((t, id, basis))
        }).collect();
        open.sort_by_cached_key(|(t, ..)| std::cmp::Reverse(newest_time(t)));
        open.truncate(PER_CALL.min(*left));
        if open.is_empty() { return Ok(()); }
        *left -= open.len();
        // Counted before anything can go wrong, so nothing is tried forever.
        todo_card::update(self.root, self.id, |doc| for (t, _, basis) in &open {
            let e = doc.cards.entry(t.id.clone()).or_default();
            e.attempts = if e.tried == *basis { e.attempts + 1 } else { 1 };
            (e.tried, e.tried_at) = (basis.clone(), now);
        })?;
        let (_, cols) = sources::load(self.root, self.reg)?;
        let items: Vec<Item> = open.iter().filter_map(|(t, id, basis)| {
            let mut it = self.gather(t, id, &cols)?;
            self.progress(&mut it, running.get(&t.id), before.get(&t.id));
            (it.entry.basis, it.fresh) = (basis.clone(), !running.contains_key(&t.id));
            Some(it)
        }).collect();
        if items.is_empty() { return Ok(()); }
        let written = self.compose(cfg, items)?;
        let mut kept = vec![];
        todo_card::update(self.root, self.id, |doc| for e in &written {
            let Some(card) = &e.card else { continue };
            // An action started meanwhile: the card is written again after that turn.
            let sent = before.get(&card.todo_id).map_or(&[][..], |e| &e.sent);
            let Some(slot) = doc.cards.get_mut(&card.todo_id).filter(|s| s.sent == sent) else { continue };
            let draft_id = slot.card.as_ref().and_then(|c| c.draft_id.clone());
            (slot.basis, slot.chat, slot.asked, slot.own, slot.card) = (e.basis.clone(), e.chat.clone(), e.asked.clone(), e.own, Some(Card { draft_id, ..card.clone() }));
            kept.push(card);
        })?;
        for card in kept {
            if let Err(e) = self.draft(cfg, card) { events::log_warn(self.root, &format!("To-do card without a reply draft (domain={}): {}", self.id, events::redact(&e, 200))); }
        }
        Ok(())
    }

    /// What has happened since the to-do was made: later messages, the session's result and the files it changed.
    fn progress(&self, it: &mut Item, session: Option<&Value>, old: Option<&Entry>) {
        let (todo, lines) = (it.todo, &mut it.lines);
        let loc = crate::runtime::locale(self.root);
        let tr = |key: &str, text: &str| prompts::tr(loc, key, &[("text", &untrusted::line_full(text))]);
        let first = message_id(todo).unwrap_or_default();
        let later: Vec<&String> = todo.source_ids.iter().filter(|id| *id != first).collect();
        for id in &later[later.len().saturating_sub(LATER)..] {
            let Ok((200, doc)) = Context::new(self.root).query(events::date(), self.id, id) else { continue };
            let m = &doc["message"];
            let own = m["direction"] == "out";
            let (who, time) = (if own { prompts::text(loc, "triage.me").into() } else { s(&m["sender"]) }, s(&m["timestamp"]));
            if !own && micros(&time) > micros(&it.entry.asked) { it.entry.asked = time; }
            lines.push(tr("card.later", &format!("[{}] {who}: {}", s(&m["timestamp"]), tidy_text(&s(&m["content"]), MSG_CHARS))));
        }
        let Some(session) = session else { return };
        if let Some(done) = old.map(|e| e.sent.iter().map(|t| util::clip(&util::clean(t), 120)).collect::<Vec<_>>().join(" / ")).filter(|t| !t.is_empty()) {
            lines.push(tr("card.started", &done));
        }
        let last = managed_cli::read_messages(self.root, &s(&session["session_id"]), 20).into_iter().rev().find(|m| m.role == "assistant").map(|m| m.text);
        let result = tidy_text(&last.unwrap_or_else(|| s(&session["result_summary"])), RESULT_CHARS);
        if !result.is_empty() { lines.push(tr("card.result", &result)); }
        for (repo, files) in sessions::changes::changed_files(self.root, &Scope::todo(self.id, &todo.id)) {
            lines.push(tr("card.changed", &format!("{repo}: {}", files.iter().take(12).cloned().collect::<Vec<_>>().join(", "))));
        }
    }

    /// The source message with a few lines around it; `None` when this workspace does not hold it.
    fn gather<'t>(&self, todo: &'t Todo, id: &str, cols: &[Collector]) -> Option<Item<'t>> {
        let (200, doc) = Context::new(self.root).query(events::date(), self.id, id).ok()? else { return None };
        let raw = evidence::source_row(self.root, id).filter(|(d, _)| d == self.id).map_or(Value::Null, |(_, row)| row);
        let (loc, m) = (crate::runtime::locale(self.root), &doc["message"]);
        let own = m["direction"] == "out" || self.mine(&raw);
        let chat_name = Some(s(&m["chat_name"])).filter(|c| !feishu_ids::is_raw_chat_id(c)).unwrap_or_default();
        let line = |m: &Value, cap: usize| {
            let who = if m["direction"] == "out" { prompts::text(loc, "triage.me").into() } else { s(&m["sender"]) };
            untrusted::line_full(&format!("[{}] {who}: {}", s(&m["timestamp"]), tidy_text(&s(&m["content"]), cap)))
        };
        let tr = |key: &str, text: &str| prompts::tr(loc, key, &[("text", text)]);
        let details = todo.details.iter().filter(|d| !i18n::has_child_prefix(d, i18n::SOURCE_PREFIXES)).cloned().collect::<Vec<_>>().join(" ");
        let mut lines = vec![];
        if !details.trim().is_empty() { lines.push(tr("card.detail", &untrusted::line_full(&tidy_text(&details, DETAIL_CHARS)))); }
        let before = array(&doc["before"]);
        lines.extend(before[before.len().saturating_sub(BEFORE)..].iter().map(|m| tr("card.before", &line(m, NEAR_CHARS))));
        let place = if chat_name.is_empty() { String::new() } else { format!("{} ", untrusted::line(&chat_name, 80)) };
        lines.push(tr("card.source", &format!("{place}{}", line(&json!({"direction": if own { "out" } else { "in" }, "sender": m["sender"], "timestamp": m["timestamp"], "content": m["content"]}), MSG_CHARS))));
        lines.extend(array(&doc["after"]).iter().take(AFTER).map(|m| tr("card.after", &line(m, NEAR_CHARS))));
        Some(Item {
            todo, lines, fresh: false,
            entry: Entry { chat: chat_of(&raw), asked: s(&m["timestamp"]), own, ..Default::default() },
            lead: Lead {
                sender: s(&m["sender"]), chat_name, chat_type: if raw.is_null() { s(&m["chat_type"]) } else if is_direct(&raw) { "p2p".into() } else { s(&raw["chat_type"]) },
                time: s(&m["timestamp"]), message_id: id.into(), chat_url: chat_url(&raw, cols, self.id),
            },
        })
    }

    fn prompt(&self, loc: Locale, items: &[Item], facts: &[String], repos: &[ProjectRepo]) -> String {
        let list = |rows: Vec<String>| rows.into_iter().map(|r| format!("- {}\n", untrusted::line_full(&r))).collect::<String>();
        let section = |key: &str, arg: &str, rows: String| if rows.is_empty() { rows } else { prompts::tr(loc, key, &[(arg, &rows)]) };
        let memory = section("card.memory", "facts", list(facts.to_vec()));
        let repos = section("card.repos", "repos", list(repos.iter().map(|r| projects::name_with_about(loc, r)).collect()));
        let mut lines = vec![];
        for (i, it) in items.iter().enumerate() {
            lines.push(prompts::tr(loc, "card.item", &[("n", &(i + 1).to_string()), ("title", &untrusted::line_full(&title_of(it.todo)))]));
            lines.extend(it.lines.iter().cloned());
        }
        let names: Vec<String> = self.signals.aliases.iter().map(|a| util::clean(a)).filter(|a| !a.is_empty()).collect();
        let me = if names.is_empty() { String::new() } else { prompts::tr(loc, "triage.my_names", &[("names", &names.join(" / "))]) };
        prompts::render("todo_card", loc, &[
            ("today", &events::date()), ("domain_label", self.label), ("me", &me), ("memory", &memory), ("repos", &repos),
            ("items", &untrusted::block(prompts::text(loc, "card.items.notice"), &lines)),
        ])
    }

    /// One call to the engine: the JSON object it answers with.
    fn ask(&self, cfg: &BrainConfig, prompt: &str) -> Result<Value> {
        let shot = BrainConfig { timeout_seconds: CALL_SECONDS, ..cfg.clone() };
        let res = oneshot::single_within(self.root, &shot, prompt, EFFORT, oneshot::Session::Off, CALL_SECONDS)?;
        let (engine, provider) = oneshot::usage_identity(&res, cfg);
        let answer = util::extract_json_object(if res.full_text.trim().is_empty() { &res.summary } else { &res.full_text }).filter(|_| res.ok);
        usage::record(self.root, UsageRow {
            kind: "todo_card", domain: self.id, session: None, event_id: None, engine, provider,
            model: if res.resolved_model.is_empty() { &cfg.model } else { &res.resolved_model }, ok: answer.is_some(),
            duration_seconds: Some(res.duration_seconds), usage: &res.usage,
        });
        answer.ok_or_else(|| res.error.unwrap_or_else(|| "the engine returned no cards".into()))
    }

    /// The finished cards; a to-do the answer leaves out or gets wrong has none and is tried again later.
    fn compose(&self, cfg: &BrainConfig, items: Vec<Item>) -> Result<Vec<Entry>> {
        let loc = crate::runtime::locale(self.root);
        let query = items.iter().map(|it| format!("{}\n{}", it.todo.text, it.lines.join("\n"))).collect::<Vec<_>>().join("\n");
        let facts: Vec<String> = memory::inject_draft(self.root, self.id, &query).iter().map(|f| tidy_text(f, 200)).collect();
        let repos: Vec<ProjectRepo> = projects::list_for_domain(self.root, self.id)?.into_iter().filter(|r| r.exists).collect();
        let answer = self.ask(cfg, &self.prompt(loc, &items, &facts, &repos))?;
        if !answer["cards"].is_array() { return Err("the engine returned no cards".into()); }
        let mut cards: Vec<(Entry, Vec<Planned>)> = items.into_iter().enumerate().filter_map(|(i, it)| {
            let raw = numbered(&answer["cards"], i)?;
            self.card(loc, it, raw, &facts, &repos)
        }).collect();
        // The files only make an action easier to start: without them it still names its repository.
        if let Err(e) = self.pick_files(cfg, loc, &mut cards) { events::log_warn(self.root, &format!("To-do cards without files (domain={}): {}", self.id, events::redact(&e, 200))); }
        Ok(cards.into_iter().map(|(mut e, plan)| {
            if let Some(c) = &mut e.card { c.actions = plan.into_iter().map(|p| p.into_action(loc)).collect(); }
            e
        }).collect())
    }

    /// Lets the engine pick the files of actions about code, among those that hold the words it asked for.
    fn pick_files(&self, cfg: &BrainConfig, loc: Locale, cards: &mut [(Entry, Vec<Planned>)]) -> Result<()> {
        let mut found: Vec<(&mut Planned, Vec<code::Found>)> = cards.iter_mut().flat_map(|(_, plan)| plan).filter_map(|p| {
            let files = code::find(self.root, Path::new(&p.repo.as_ref().filter(|r| r.is_git)?.path), &p.terms);
            (!files.is_empty()).then_some((p, files))
        }).collect();
        if found.is_empty() { return Ok(()); }
        let mut lines = vec![];
        for (i, (p, files)) in found.iter().enumerate() {
            let repo = p.repo.as_ref().map(|r| r.name.as_str()).unwrap_or_default();
            lines.push(prompts::tr(loc, "card.files.item", &[("n", &(i + 1).to_string()), ("repo", repo), ("text", &untrusted::line_full(&p.prompt))]));
            lines.extend(files.iter().map(|f| format!("- {} ({})", untrusted::line_full(&f.path), untrusted::line_full(&f.terms.join(", ")))));
        }
        let answer = self.ask(cfg, &prompts::render("todo_card_files", loc, &[("items", &untrusted::block(prompts::text(loc, "card.files.notice"), &lines))]))?;
        for (i, (p, files)) in found.iter_mut().enumerate() {
            let Some(row) = numbered(&answer["actions"], i) else { continue };
            let mut picked: Vec<String> = vec![];
            for path in array(&row["files"]).iter().map(s) {
                if files.iter().any(|f| f.path == path) && !picked.contains(&path) { picked.push(path); }
            }
            picked.truncate(code::MAX_FILES);
            p.files = picked;
        }
        Ok(())
    }

    /// `raw` of the engine as a card: cleaned, without actions that release something, and not naming other workspaces.
    fn card(&self, loc: Locale, it: Item, raw: &Value, facts: &[String], repos: &[ProjectRepo]) -> Option<(Entry, Vec<Planned>)> {
        let body = tidy_text(&s(&raw["body"]), BODY_CHARS);
        if body.is_empty() { return None; }
        let mut actions = clean_actions(loc, array(&raw["actions"]), repos);
        if actions.is_empty() && it.fresh { actions.push(Planned::any(loc)); }
        let mut points = Some(tidy_text(&s(&raw["reply_points"]), POINTS_CHARS)).filter(|p| !p.is_empty() && !it.entry.own);
        if let Some(p) = &points {
            let title = title_of(it.todo);
            let known: Vec<&str> = [title.as_str()].into_iter().chain(it.lines.iter().map(String::as_str)).chain(facts.iter().map(String::as_str)).collect();
            if !draft_compose::unknown_facts(&known, p).is_empty() { points = None; }
        }
        let texts: Vec<&str> = [body.as_str()].into_iter().chain(actions.iter().flat_map(|a| [a.text.as_str(), a.prompt.as_str()])).chain(points.as_deref()).collect();
        domain_guard::enforce(self.root, "todo_card", self.id, &texts).ok()?;
        let replied = if it.entry.own { None } else { find_reply(&it.entry, it.todo, &self.own_since(&it.lead.message_id, &it.lead.time)) };
        let card = Card { todo_id: it.todo.id.clone(), lead: it.lead, body, reply_points: points, replied, written_at: util::iso_now(), ..Default::default() };
        Some((Entry { card: Some(card), ..it.entry }, actions))
    }

    /// The ready reply of a card, unless the owner answered already. A to-do with a draft keeps it; only the one of an
    /// earlier card that nobody touched follows the new one, and goes when that needs no reply.
    fn draft(&self, cfg: &BrainConfig, card: &Card) -> Result<()> {
        if !crate::verify::config::load(self.root).auto_draft_reply { return Ok(()); }
        if !Todos::new(self.root).get(self.id, &card.todo_id)?.is_some_and(|t| is_open(&t)) { return Ok(()); }
        let drafts = outbox::list_filtered(self.root, Some(self.id), None, Some(&card.todo_id))?;
        let mark = todo_card::load(self.root, self.id)?.cards.remove(&card.todo_id).unwrap_or_default().draft;
        let old = match drafts.as_slice() {
            [] => None,
            [d] if d.status == "draft" && mark == util::sha256(&d.text, 16) => Some(d),
            _ => return Ok(()),
        };
        let Some(points) = card.reply_points.clone().filter(|_| card.replied.is_none()) else { return old.map_or(Ok(()), |d| outbox::withdraw(self.root, d)) };
        let input = outbox::NewDraft {
            domain: self.id.into(), to: util::clip(&card.lead.sender, outbox::MAX_TO_CHARS - 1), text: points, todo_id: Some(card.todo_id.clone()),
            source_ids: vec![card.lead.message_id.clone()], ..Default::default()
        };
        let Some(draft) = draft_compose::compose_for_card(self.root, input, old, cfg)? else { return Ok(()) };
        todo_card::update(self.root, self.id, |doc| if let Some(e) = doc.cards.get_mut(&card.todo_id) {
            e.draft = util::sha256(&draft.text, 16);
            if let Some(c) = &mut e.card { c.draft_id = Some(draft.id); }
        })
    }
}

impl Planned {
    /// Nothing better came: a to-do can still be started without typing.
    fn any(loc: Locale) -> Self {
        Self { text: prompts::text(loc, "card.action.any").into(), prompt: prompts::text(loc, "card.action.any.prompt").into(), repo: None, terms: vec![], files: vec![] }
    }

    /// The button and its whole instruction: where the code is and which files to start from are added as facts.
    fn into_action(self, loc: Locale) -> Action {
        let mut prompt = self.prompt;
        if let Some(r) = &self.repo {
            prompt.push_str("\n\n");
            prompt.push_str(&prompts::tr(loc, "card.action.repo", &[("name", &r.name), ("path", &r.path)]));
            if !self.files.is_empty() {
                let files = self.files.iter().map(|f| format!("\n- {f}")).collect::<String>();
                prompt.push('\n');
                prompt.push_str(&prompts::tr(loc, "card.action.files", &[("files", &files)]));
            }
        }
        Action { id: util::sha256(format!("{}\n{prompt}", self.text), 10), text: self.text, prompt, repo: self.repo.map(|r| r.name), files: self.files, used_at: None }
    }
}

fn title_of(t: &Todo) -> String { tidy_text(&t.text_untagged.as_ref().unwrap_or(&t.text).replace("**", "").replace('`', ""), 200) }

/// At most [`MAX_ACTIONS`] different, readable actions with their instructions. One that is too long is dropped: a cut
/// one would say something else. A repository the workspace does not have is left out.
fn clean_actions(loc: Locale, raw: &[Value], repos: &[ProjectRepo]) -> Vec<Planned> {
    let max = match loc { Locale::ZhCn => 30, Locale::En => 80 };
    let mut out: Vec<Planned> = vec![];
    for v in raw {
        let text = util::clean(&redact_secrets(&s(&v["title"])));
        let prompt = redact_secrets(s(&v["instruction"]).trim());
        let fits = |t: &str, max: usize| !t.is_empty() && t.chars().count() <= max && !next_input::authorizes_release(t);
        if !fits(&text, max) || !fits(&prompt, INSTRUCTION_CHARS) || out.iter().any(|p| next_input::same_text(&p.text, &text)) { continue; }
        let name = s(&v["repo"]);
        let repo = repos.iter().find(|r| r.name == name.trim()).cloned();
        let terms = code::clean_terms(array(&v["look_for"]).iter().map(s));
        out.push(Planned { text, prompt, repo, terms, files: vec![] });
    }
    out.truncate(MAX_ACTIONS);
    out
}

fn target(root: &Path, domain: &str, todo_id: &str) -> Result<std::result::Result<(String, Todo), Http>> {
    let store = Todos::new(root);
    let Some(domain) = store.lookup(domain.trim())? else { return Ok(Err(http::error(400, "domain 必须为单一明确域"))) };
    Ok(match store.get(&domain, todo_id.trim())? {
        Some(todo) => Ok((domain, todo)),
        None => Err(http::error(404, format!("todo_id {} 不属于域 {domain}", todo_id.trim()))),
    })
}

/// The draft a card shows: the to-do's newest one the owner did not discard.
fn draft_of(root: &Path, domain: &str, todo_id: &str) -> Result<Option<outbox::Draft>> {
    Ok(outbox::list_filtered(root, Some(domain), None, Some(todo_id))?.into_iter().find(|d| d.status != "discarded"))
}

/// `GET /api/todos/card?domain=&todo_id=` → `{ok, card}`; `card.draft` is the reply draft when there is one.
pub fn card_api(root: &Path, domain: &str, todo_id: &str) -> Result<Http> {
    let (domain, todo) = match target(root, domain, todo_id)? { Ok(t) => t, Err(e) => return Ok(e) };
    let Some(card) = todo_card::load(root, &domain)?.cards.remove(&todo.id).and_then(|e| e.card) else { return Ok((200, json!({"ok": true, "card": null}))) };
    let mut view = json!(card);
    if let Some(d) = draft_of(root, &domain, &todo.id)? { view["draft"] = json!({"id": d.id, "text": d.text, "to": d.to, "channel": d.channel, "status": d.status}); }
    Ok((200, json!({"ok": true, "card": view})))
}

#[cfg(test)]
mod tests;
