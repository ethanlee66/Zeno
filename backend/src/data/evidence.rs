//! Raw-layer evidence reader (L1). Resolves a stable source id to its domain, code-decided direction, time and
//! redacted text, straight from the raw data: WeChat `processed-*.jsonl` (`wx3:` / `wx4:`), per-domain Feishu JSONL (`om_`),
//! the shared rows of `chat_rows::KINDS` (`slack:`; their `context` rows resolve by id but are never collected),
//! per-account mail snapshots `<inbox>/mail/<account>/latest.json` (`mail:`; subject + snippet only, always untrusted),
//! Ask Zeno user turns (`chat:<session>:<turn>`), owner decisions (`dec:<date>:<key>`) and task-session cards
//! (`task:<domain>:<proposal_id>`: the card + its verification record, domain-scoped). Direction is never taken
//! from a model: `direction == "out"` → owner, decisions → decision, anything else → inbound. A chat user turn is owner
//! evidence only when typed by the owner (desktop / Feishu bot); webhook-driven turns (`hook-*` sessions, channel
//! `inbound_hook`) are inbound. Assistant turns are never evidence. A task card is owner evidence only through the
//! owner's own feedback typed in the console (reject reason, dismiss / send-back notes); otherwise its text is the
//! QA findings (failed gates, hard fails; legacy reviewer findings) and it is inbound. What the owner typed into a Todo /
//! task session is `sess:<session>:<turn>` (owner); it only feeds the habits pass ([`session_turns`]) and is never part of
//! [`for_domain_since`]: such messages steer an agent and are no facts. Depends only on util / config / the domain
//! registry and the conversation store (proposal and verification files are read as raw JSON); never reads memory files.
use crate::{
    base::{chat_rows, config::Domains, events, util::{self, Result}},
    data::{records::{chat::{ChatRecord, MAIN_SESSION_ID}, runner::ManagedSessionMeta}, session_store, todos::Todos},
};
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Value, json};
use std::{borrow::Cow, collections::{HashMap, HashSet}, fs, hash::{DefaultHasher, Hash, Hasher}, io::{Read, Seek, SeekFrom}, path::{Path, PathBuf}, sync::{LazyLock, Mutex}, time::SystemTime};

/// Chat channels the owner types into.
const OWNER_CHANNELS: &[&str] = &["desktop", "feishu_bot"];

const WECHAT_DIR: &str = "inbox/wechat";
const PENDING_DIR: &str = "state/chat_pending";
const DECISIONS: &str = "state/decisions.json";
const PROPOSALS_DIR: &str = "state/proposals";
const VERIFICATIONS_DIR: &str = "state/verifications";
/// The same as `records::card::KIND_TASK_SESSION`.
const TASK_CARD_KIND: &str = "task_session";
const HOOK_CHANNEL: &str = "inbound_hook";
/// `next_input::VIA_OWNER` (not imported: this module sits below runners).
const VIA_OWNER: &str = "owner";
/// End of the agent's reply kept as context of the owner's answer: conclusions and questions sit there.
const BEFORE_MAX_CHARS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction { Owner, Inbound, Decision }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Wechat, Feishu,
    /// A message of one of [`chat_rows::KINDS`].
    Message,
    Mail, Chat, Decision, Task, Session,
}

impl Source {
    pub fn of(id: &str) -> Option<Self> {
        let t = id.trim();
        if crate::base::wechat_policy::is_wechat_id(t) { return Some(Self::Wechat); }
        if chat_rows::of_id(t).is_some() { return Some(Self::Message); }
        [("om_", Self::Feishu), ("mail:", Self::Mail), ("chat:", Self::Chat), ("dec:", Self::Decision), ("task:", Self::Task), ("sess:", Self::Session)]
            .into_iter().find(|(p, _)| t.starts_with(p)).map(|(_, s)| s)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Evidence {
    pub id: String,
    pub source: Source,
    /// Canonical domain id; `all` for an Ask Zeno turn in the all-domain view.
    pub domain: String,
    pub direction: Direction,
    pub ts: String,
    /// Secret-redacted raw text.
    pub text: String,
}

fn redacted(raw: &str) -> String { util::redact_secret_patterns(raw.trim()).trim().to_string() }
fn registry(root: &Path) -> Option<Domains> { Todos::new(root).registry().ok() }
fn row_direction(row: &Value) -> Direction { if row["direction"] == "out" { Direction::Owner } else { Direction::Inbound } }
fn day_of(stem: &str) -> Option<NaiveDate> { NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok() }

/// These readers have no way to report an error, and a failed read must not pass for "nothing there" unnoticed.
fn logged<T>(root: &Path, res: Result<T>) -> Option<T> {
    res.map_err(|e| events::log_error(root, &format!("evidence: conversation store not readable: {}", events::redact(&e, 200)))).ok()
}

/// Stable turn id of an Ask Zeno user message: hash of the stored (redacted) content, so it is known before the
/// turn is persisted and survives session trimming.
pub fn chat_turn_id(content: &str) -> String { util::sha256(content.trim(), 8) }
pub fn chat_evidence_id(session: &str, content: &str) -> String { format!("chat:{session}:{}", chat_turn_id(content)) }

pub fn resolve(root: &Path, id: &str) -> Option<Evidence> {
    let id = id.trim();
    let reg = registry(root)?;
    match Source::of(id)? {
        Source::Wechat => jsonl_files(&root.join(WECHAT_DIR), "processed-", None).iter()
            .find_map(|p| wechat_row(p, id).and_then(|row| wechat_evidence(&reg, &row))),
        Source::Feishu => reg.domains.iter().find_map(|d| {
            feishu_rows(root, &d.inbox, None).into_iter().find(|row| row["id"] == id).map(|row| feishu_evidence(&d.id, &row))
        }),
        Source::Message => reg.domains.iter().find_map(|d| chat_rows::find(root, &d.inbox, id).map(|row| rows_evidence(&d.id, &row))),
        Source::Mail => reg.domains.iter().find_map(|d| mail_rows(root, &d.inbox).into_iter().find(|row| row["id"] == id).map(|row| mail_evidence(&d.id, &row))),
        Source::Chat => {
            let (session, _) = id.strip_prefix("chat:")?.rsplit_once(':')?;
            chat_user_turns(root, &reg, session, None).into_iter().find(|e| e.id == id)
        }
        Source::Decision => {
            let rest = id.strip_prefix("dec:")?;
            let (date, key) = (rest.get(..10)?, rest.get(10..)?.strip_prefix(':')?);
            decision_evidence(&reg, date, key, &util::read_json(&root.join(DECISIONS))[date][key])
        }
        Source::Task => task_evidence(root, &reg, id),
        Source::Session => {
            let (session, _) = id.strip_prefix("sess:")?.rsplit_once(':')?;
            if !util::valid_store_id(session) { return None; }
            let meta = logged(root, session_store::runner::meta(root, session))??;
            owner_session_turns(root, &reg, &meta).into_iter().map(|t| t.evidence).find(|e| e.id == id)
        }
    }
}

/// Raw (unredacted) row of a message source id (WeChat, Feishu, [`chat_rows::KINDS`], mail) with the canonical domain it resolves to — the same
/// lookup as [`resolve`]. For code that needs structured fields (attachment collection: file keys, attachment
/// lists); never log or prompt the row. `None` for other sources, unknown ids and unmapped WeChat rows.
pub fn source_row(root: &Path, id: &str) -> Option<(String, Value)> {
    let id = id.trim();
    let reg = registry(root)?;
    match Source::of(id)? {
        Source::Wechat => jsonl_files(&root.join(WECHAT_DIR), "processed-", None).iter()
            .find_map(|p| wechat_row(p, id).and_then(|row| Some((reg.message_domain(util::s(&row["domain"]).trim())?, row)))),
        Source::Feishu => reg.domains.iter().find_map(|d| feishu_rows(root, &d.inbox, None).into_iter().find(|row| row["id"] == id).map(|row| (d.id.clone(), row))),
        Source::Message => reg.domains.iter().find_map(|d| chat_rows::find(root, &d.inbox, id).map(|row| (d.id.clone(), row))),
        Source::Mail => reg.domains.iter().find_map(|d| mail_rows(root, &d.inbox).into_iter().find(|row| row["id"] == id).map(|row| (d.id.clone(), row))),
        _ => None,
    }
}

/// Messages around a source message in its own chat ([`chat_neighbours`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatNeighbours {
    /// The source message's canonical domain.
    pub domain: String,
    /// The source message's time (unix seconds).
    pub at: i64,
    /// Raw row of the source message itself (already loaded during lookup).
    pub source_row: Value,
    /// Other rows of the same chat and domain in the window, with their time (unix seconds); unordered.
    pub rows: Vec<(i64, Value)>,
}

/// A chat row's time (unix seconds): `key`, else WeChat's `wx_msg_time`.
fn row_secs(row: &Value, key: &str) -> Option<i64> {
    crate::base::timestamps::parse(&row[key]).map(|t| t.micros.div_euclid(1_000_000)).or_else(|| row["wx_msg_time"].as_i64())
}

/// Rows of the same chat and the same domain as source `id` within ±`window_secs` of it (sibling files of a
/// task-session card, design task-sessions.md §11.9): WeChat rows with the same `chat_username` (else `wx_chat_hash`)
/// whose `domain` maps to the source's domain; Feishu and [`chat_rows::KINDS`] rows with the same `chat_id` in the source domain's inbox.
/// `None` when the source row is unknown, has no chat key or no parsable time. Other domains' rows never appear.
pub fn chat_neighbours(root: &Path, id: &str, window_secs: i64) -> Option<ChatNeighbours> {
    let id = id.trim();
    let reg = registry(root)?;
    let (domain, src) = source_row(root, id)?;
    let source = Source::of(id)?;
    let (time_key, chat_keys): (&str, &[&str]) = match source {
        Source::Wechat => ("timestamp", &["chat_username", "wx_chat_hash"]),
        Source::Feishu | Source::Message => ("create_time", &["chat_id"]),
        _ => return None,
    };
    let at = row_secs(&src, time_key)?;
    let (chat_key, chat) = chat_keys.iter().map(|k| (*k, util::s(&src[*k]).trim().to_string())).find(|(_, v)| !v.is_empty())?;
    let day = |secs: i64| chrono::DateTime::from_timestamp(secs, 0).map(|d| d.date_naive());
    // Files are named by the day a row was written, never before the message itself (one day of slack for clocks) but
    // possibly long after it (a computer that was off), so there is no upper bound.
    let since = day(at - window_secs - 86_400)?;
    let candidates: Vec<Value> = match source {
        Source::Wechat => jsonl_files(&root.join(WECHAT_DIR), "processed-", Some(since)).into_iter()
            .flat_map(|p| util::jsonl_with(&p, &chat)).filter(|r| reg.message_domain(util::s(&r["domain"]).trim()).as_deref() == Some(domain.as_str())).collect(),
        _ => {
            let inbox = &reg.domains.iter().find(|d| d.id == domain)?.inbox;
            let files = match chat_rows::of_id(id) {
                Some(kind) => chat_rows::files(root, inbox, kind, Some(since)),
                None => jsonl_files(&root.join(inbox).join("feishu"), "", Some(since)),
            };
            files.iter().flat_map(|p| util::jsonl_with(p, &chat)).collect()
        }
    };
    let mut seen: HashSet<String> = HashSet::from([id.to_string()]);
    let rows = candidates.into_iter().filter_map(|r| {
        let rid = util::s(&r["id"]);
        if util::s(&r[chat_key]).trim() != chat || !seen.insert(rid) { return None; }
        let t = row_secs(&r, time_key)?;
        ((t - at).abs() <= window_secs).then_some((t, r))
    }).collect();
    Some(ChatNeighbours { domain, at, source_row: src, rows })
}

/// Other mail records in the same thread (`thread_key` + same mailbox snapshot & exact `account`) and domain as `id`,
/// newest first. `None` when `id` is not a known mail record. Other domains and other mailboxes are never read.
pub fn mail_thread_siblings(root: &Path, id: &str) -> Option<(String, Vec<Value>)> {
    let id = id.trim();
    if Source::of(id) != Some(Source::Mail) { return None; }
    let reg = registry(root)?;
    let (domain, src, account_rows) = reg.domains.iter().find_map(|d| {
        let rd = fs::read_dir(root.join(&d.inbox).join("mail")).ok()?;
        rd.flatten().find_map(|e| {
            let msgs = util::read_json(&e.path().join("latest.json"))["messages"].as_array().cloned()?;
            let found = msgs.iter().find(|r| r["id"] == id).cloned()?;
            Some((d.id.clone(), found, msgs))
        })
    })?;
    let key = util::s(&src["thread_key"]).trim().to_string();
    if key.is_empty() { return Some((domain, vec![])); }
    let account = util::s(&src["account"]).trim().to_string();
    let mut seen: HashSet<String> = HashSet::from([id.to_string()]);
    let mut rows: Vec<Value> = account_rows
        .into_iter()
        .filter(|r| {
            let rid = util::s(&r["id"]).trim().to_string();
            !rid.is_empty()
                && util::s(&r["thread_key"]).trim() == key
                && util::s(&r["account"]).trim() == account
                && seen.insert(rid)
        })
        .collect();
    rows.sort_by(|a, b| util::s(&b["date"]).cmp(&util::s(&a["date"])).then_with(|| util::s(&a["id"]).cmp(&util::s(&b["id"]))));
    Some((domain, rows))
}

/// `task:<domain>:<proposal_id>`: a task-session card stored under exactly that canonical domain (aliases and
/// cross-domain ids never resolve). Text = the owner's console feedback (reject reason, dismiss / send-back notes;
/// owner direction) or else the latest QA findings (failed gates, hard fails, legacy reviewer issues; inbound).
fn task_evidence(root: &Path, reg: &Domains, id: &str) -> Option<Evidence> {
    let (domain, pid) = id.strip_prefix("task:")?.split_once(':')?;
    let valid_pid = (4..=64).contains(&pid.len()) && util::valid_store_id(pid);
    if !valid_pid || !reg.domains.iter().any(|d| d.id == domain) { return None; }
    let doc = util::read_json(&root.join(PROPOSALS_DIR).join(domain).join(format!("{pid}.json")));
    if doc["domain"] != domain || doc["kind"] != TASK_CARD_KIND || doc["id"] != pid { return None; }
    let ver = util::read_json(&root.join(VERIFICATIONS_DIR).join(domain).join(format!("{pid}.json")));
    let ver = if ver["domain"] == domain && ver["proposal_id"] == pid { ver } else { Value::Null };
    let mut owner: Vec<String> = vec![];
    if let Some(r) = doc["reject_reason"].as_str().map(str::trim).filter(|r| !r.is_empty()) { owner.push(r.to_string()); }
    for n in ver["notes"].as_array().into_iter().flatten() {
        if let Some(t) = n["note"].as_str().map(str::trim).filter(|t| !t.is_empty()) && !owner.iter().any(|o| o == t) { owner.push(t.to_string()); }
    }
    let ts = util::first_str(&doc, &["rejected_at", "updated_at"]).unwrap_or("").to_string();
    if !owner.is_empty() {
        return Some(Evidence { id: id.into(), source: Source::Task, domain: domain.into(), direction: Direction::Owner, ts, text: redacted(&owner.join("\n")) });
    }
    let mut lines = vec![util::s(&doc["payload"]["title"])];
    if let Some(round) = ver["rounds"].as_array().and_then(|r| r.last()) {
        // Deterministic findings: failed gates and non-code hard fails.
        for g in round["gates"].as_array().into_iter().flatten().filter(|g| g["status"] == "failed") {
            lines.push(format!("[gate failed] {} — {}", util::s(&g["name"]), util::s(&g["summary"])));
        }
        for c in round["hard_fails"].as_array().into_iter().flatten() { lines.push(format!("[hard fail] {}", util::s(c))); }
        // Legacy records: findings of the removed AI reviewer.
        let v = &round["review"];
        for c in v["spec_checks"].as_array().into_iter().flatten().filter(|c| c["status"] != "met") {
            lines.push(format!("[{}] {}", util::s(&c["status"]), util::s(&c["requirement"])));
        }
        for b in v["blocking_issues"].as_array().into_iter().flatten() { lines.push(format!("{} — {}", util::s(&b["title"]), util::s(&b["evidence"]))); }
    }
    Some(Evidence { id: id.into(), source: Source::Task, domain: domain.into(), direction: Direction::Inbound, ts, text: redacted(&lines.join("\n")) })
}

/// One message the owner typed into a Todo / task session.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionTurn {
    pub session: String,
    pub turn: u64,
    /// When the session started: habits learned later were not part of it.
    pub started: String,
    pub evidence: Evidence,
    /// End of the agent's reply the owner answered (redacted; empty on the first turn). Context only, never evidence.
    pub before: String,
}

/// What the owner typed into one session. Clicked suggestions and Zeno's own messages (`via`) teach nothing. Messages
/// older than `via` count only in sessions the owner started by typing (`initial_user_text`), and Ask Zeno slots never
/// do: their turns are `chat:` evidence. Old messages without `turn` are numbered by their position.
fn owner_session_turns(root: &Path, reg: &Domains, meta: &ManagedSessionMeta) -> Vec<SessionTurn> {
    let session = meta.session_id.as_str();
    if !util::valid_store_id(session) || meta.is_chat() { return vec![]; }
    let Some(domain) = reg.resolve(meta.domain.as_deref().unwrap_or("")) else { return vec![] };
    let typed_start = meta.initial_user_text.as_deref().is_some_and(|t| !t.trim().is_empty());
    let turn_starts = std::cell::LazyCell::new(|| -> HashMap<u32, String> {
        logged(root, session_store::runner::turn_starts(root, session)).unwrap_or_default().into_iter().filter(|(_, ts)| !ts.is_empty()).collect()
    });
    let (mut out, mut before, mut position) = (Vec::<SessionTurn>::new(), String::new(), 0);
    for m in logged(root, session_store::runner::messages(root, session, None)).unwrap_or_default() {
        if m.role == "assistant" { before = m.text; continue; }
        if m.role != "user" { continue; }
        position += 1;
        let said = std::mem::take(&mut before);
        let typed = m.via.as_deref().map_or(typed_start, |v| v == VIA_OWNER);
        let turn = m.turn.unwrap_or(position);
        if !typed || m.text.trim().is_empty() || out.iter().any(|t| t.turn == u64::from(turn)) { continue; }
        let ts = m.at.filter(|at| !at.trim().is_empty()).or_else(|| turn_starts.get(&turn).cloned()).unwrap_or_else(|| meta.started_at.clone());
        // Redacted before the cut, so a secret split by it cannot slip through.
        let said = util::redact_secret_patterns(said.trim());
        let skip = said.chars().count().saturating_sub(BEFORE_MAX_CHARS);
        out.push(SessionTurn {
            session: session.into(), turn: turn.into(), started: meta.started_at.clone(),
            evidence: Evidence {
                id: format!("sess:{session}:{turn}"), source: Source::Session, domain: domain.clone(), direction: Direction::Owner, ts, text: redacted(&m.text),
            },
            before: if skip == 0 { said } else { format!("…{}", said.chars().skip(skip).collect::<String>()) },
        });
    }
    out
}

/// The stored conversations can be read. The collectors below only log when they cannot, so whoever moves a cursor past
/// what they returned asks first: otherwise the unread turns would never be looked at again.
pub fn conversations_readable(root: &Path) -> Result<()> {
    session_store::chat::all_user_turns(root)?;
    session_store::runner::metas(root).map(|_| ())
}

/// Everything the owner typed into the Todo / task sessions of one canonical domain, oldest first.
pub fn session_turns(root: &Path, domain: &str) -> Vec<SessionTurn> {
    let Some(reg) = registry(root) else { return vec![] };
    let mut out: Vec<SessionTurn> = logged(root, session_store::runner::metas(root)).unwrap_or_default().iter()
        .filter(|m| m.domain.as_deref().and_then(|d| reg.resolve(d)).as_deref() == Some(domain))
        .flat_map(|m| owner_session_turns(root, &reg, m)).collect();
    // By time, not text: `at` and event timestamps may differ in offset. Ties keep a session's own order.
    out.sort_by_cached_key(|t| (crate::base::timestamps::parse(&json!(t.evidence.ts)).map_or(0, |p| p.micros), t.session.clone(), t.turn));
    out
}

/// Every evidence item of one canonical domain dated on/after `since` (WeChat rows mapped to the domain, its Feishu
/// and [`chat_rows::KINDS`] inboxes, user turns of chat sessions bound to it, and its decisions), oldest first. All-view chats are excluded.
pub fn for_domain_since(root: &Path, domain: &str, since: NaiveDate) -> Vec<Evidence> {
    let Some(reg) = registry(root) else { return vec![] };
    let Some(d) = reg.domains.iter().find(|d| d.id == domain) else { return vec![] };
    let mut out: Vec<Evidence> = wechat_rows(root, Some(since)).into_iter()
        .filter_map(|(_, row)| wechat_evidence(&reg, &row)).filter(|e| e.domain == domain).collect();
    out.extend(feishu_rows(root, &d.inbox, Some(since)).iter().map(|row| feishu_evidence(domain, row)));
    out.extend(message_rows(root, &d.inbox, since).map(|row| rows_evidence(domain, &row)));
    let since_s = since.format("%Y-%m-%d").to_string();
    for (session, raw_domain, turns) in logged(root, session_store::chat::all_user_turns(root)).unwrap_or_default() {
        let session_domain = chat_domain(&reg, &raw_domain);
        out.extend(turns.iter().filter(|m| m.at.as_str() >= since_s.as_str()).filter_map(|m| chat_evidence(&reg, &session, &session_domain, m)).chain(pending_evidence(root, &reg, &session))
            .filter(|e| e.domain == domain && e.ts.as_str() >= since_s.as_str()));
    }
    let doc = util::read_json(&root.join(DECISIONS));
    for (date, entries) in doc.as_object().into_iter().flatten().filter(|(d, _)| d.as_str() >= since_s.as_str()) {
        for (key, e) in entries.as_object().into_iter().flatten() {
            out.extend(decision_evidence(&reg, date, key, e).filter(|ev| ev.domain == domain));
        }
    }
    out.sort_by(|a, b| a.ts.cmp(&b.ts));
    out
}

/// Every decision of one canonical domain (all dates), oldest first: the history nightly consolidation scans for
/// repeated owner decisions without reading every raw message file.
pub fn decisions_for_domain(root: &Path, domain: &str) -> Vec<Evidence> {
    let Some(reg) = registry(root) else { return vec![] };
    let doc = util::read_json(&root.join(DECISIONS));
    let mut out: Vec<Evidence> = doc.as_object().into_iter().flatten()
        .flat_map(|(date, entries)| entries.as_object().into_iter().flatten().filter_map(|(key, e)| decision_evidence(&reg, date, key, e)).collect::<Vec<_>>())
        .filter(|ev| ev.domain == domain).collect();
    out.sort_by(|a, b| a.ts.cmp(&b.ts));
    out
}

/// Prompt-visible hints of a raw message (chat name, sender, group chat, @-mention), as the triage prompt shows them.
/// Raw-row fields only; domain and direction stay with the `Evidence`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MessageHints { pub chat: String, pub sender: String, pub group: bool, pub at_me: bool }

fn hints(row: &Value, at_me: bool) -> MessageHints {
    MessageHints {
        chat: util::s(&row["chat_name"]), sender: util::s(&row["sender"]), group: row["chat_type"] == "group",
        at_me,
    }
}

/// WeChat / Feishu / [`chat_rows::KINDS`] messages of one canonical domain from files dated on/after `since`, with their prompt hints
/// (offline replay of triage batches; chat turns and decisions are not messages). Unordered: the sources write
/// different timestamp formats, so callers order by parsed time.
pub fn messages_for_domain_since(root: &Path, domain: &str, since: NaiveDate) -> Vec<(Evidence, MessageHints)> {
    let Some(reg) = registry(root) else { return vec![] };
    let Some(d) = reg.domains.iter().find(|d| d.id == domain) else { return vec![] };
    let signals = crate::data::signals::Signals::load(root);
    let mut out: Vec<(Evidence, MessageHints)> = wechat_rows(root, Some(since)).into_iter()
        .filter_map(|(_, row)| wechat_evidence(&reg, &row).filter(|e| e.domain == domain).map(|e| (e, hints(&row, signals.is_at_me(&row, "wechat"))))).collect();
    out.extend(feishu_rows(root, &d.inbox, Some(since)).iter().map(|row| (feishu_evidence(domain, row), hints(row, signals.is_at_me(row, "feishu")))));
    out.extend(message_rows(root, &d.inbox, since).map(|row| (rows_evidence(domain, &row), hints(&row, row["at_me"] == true || row["source_tag"] == chat_rows::TAG_AT_ME))));
    out
}

/// Ids of the session's most recent user turns (in-flight turn first, then persisted ones), newest first.
pub fn recent_chat_turns(root: &Path, session: &str, n: usize) -> Vec<String> {
    if n == 0 || !util::valid_store_id(session) { return vec![]; }
    let Some(reg) = registry(root) else { return vec![] };
    let mut turns = chat_user_turns(root, &reg, session, Some(n));
    turns.sort_by(|a, b| b.ts.cmp(&a.ts));
    let mut out: Vec<String> = vec![];
    for e in turns { if !out.contains(&e.id) { out.push(e.id); } }
    out.truncate(n);
    out
}

/// Focus and provenance of an Ask Zeno session, read from the stored session and the code-written in-flight file only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionMeta {
    /// Canonical focused domain of the current turn (the in-flight turn's, else the session's); `all` for the all-view.
    pub domain: String,
    /// Driven by an inbound webhook: a `hook-*` session, or any user turn relayed through the `inbound_hook` channel.
    pub webhook: bool,
}

/// `None` when the session is neither stored nor has an in-flight turn, unless its id says a webhook started it. A
/// store that cannot be read says nothing about where the session came from: it counts as webhook-driven then, and
/// without an in-flight turn its domain is `?`, which matches no workspace.
pub fn chat_session_meta(root: &Path, session: &str) -> Option<SessionMeta> {
    if !util::valid_store_id(session) { return None; }
    let reg = registry(root)?;
    let pending = pending_turn(root, session);
    let (stored, relayed) = match session_store::chat::domain_and_channel(root, session, HOOK_CHANNEL) {
        Ok(Some((domain, hook))) => (Some(domain), hook),
        Ok(None) => (None, false),
        Err(e) => { logged::<()>(root, Err(e)); (Some("?".into()), true) }
    };
    let webhook = session.starts_with("hook-") || relayed || pending.as_ref().is_some_and(|p| p["channel"] == HOOK_CHANNEL);
    let raw = pending.map(|p| util::s(&p["domain"])).or(stored).or_else(|| session.starts_with("hook-").then(|| "?".into()))?;
    Some(SessionMeta { domain: chat_domain(&reg, &raw), webhook })
}

/// In-flight Ask Zeno user turn, visible as evidence while the turn runs (before it is persisted with the reply).
/// Written only by chat code from the owner's own message; removed on drop.
pub struct PendingTurn(PathBuf);
impl Drop for PendingTurn { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }

pub fn begin_chat_turn(root: &Path, session: &str, domain: &str, channel: &str, content: &str) -> Result<PendingTurn> {
    if !util::valid_store_id(session) { return Err("invalid chat session id".into()); }
    let path = root.join(PENDING_DIR).join(format!("{session}.json"));
    util::write_json(&path, &json!({"domain": domain, "channel": channel, "content": content, "at": util::iso_now()}))?;
    Ok(PendingTurn(path))
}

fn jsonl_files(dir: &Path, prefix: &str, since: Option<NaiveDate>) -> Vec<PathBuf> {
    let mut files: Vec<(NaiveDate, PathBuf)> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?;
            let day = day_of(name.strip_prefix(prefix)?.strip_suffix(".jsonl")?)?;
            (p.is_file() && since.is_none_or(|s| day >= s)).then_some((day, p))
        }).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().map(|(_, p)| p).collect()
}

fn wechat_rows(root: &Path, since: Option<NaiveDate>) -> Vec<(PathBuf, Value)> {
    jsonl_files(&root.join(WECHAT_DIR), "processed-", since).into_iter()
        .flat_map(|p| util::jsonl(&p).into_iter().map(move |r| (p.clone(), r))).collect()
}

/// In-process index of one `processed-*.jsonl` file: hashed message id → byte range of its first row. Valid while the
/// file's mtime and size are unchanged; a changed file is re-indexed lazily on its next lookup.
struct FileIndex { mtime: Option<SystemTime>, size: u64, rows: HashMap<u64, (u64, usize)> }

static WECHAT_INDEX: LazyLock<Mutex<HashMap<PathBuf, FileIndex>>> = LazyLock::new(Default::default);

#[cfg(test)]
thread_local! { static INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

fn id_hash(id: &str) -> u64 { let mut h = DefaultHasher::new(); id.hash(&mut h); h.finish() }

#[derive(serde::Deserialize)]
struct RowIdOnly<'a> {
    #[serde(borrow)]
    id: Option<Cow<'a, str>>,
}

fn index_file(path: &Path) -> Option<HashMap<u64, (u64, usize)>> {
    #[cfg(test)]
    INDEX_BUILDS.with(|c| c.set(c.get() + 1));
    let bytes = fs::read(path).ok()?;
    let mut rows = HashMap::new();
    let mut start = 0usize;
    for line in bytes.split(|b| *b == b'\n') {
        if let Ok(r) = serde_json::from_slice::<RowIdOnly>(line) && let Some(id) = r.id {
            rows.entry(id_hash(&id)).or_insert((start as u64, line.len()));
        }
        start += line.len() + 1;
    }
    Some(rows)
}

/// The row of `id` in one WeChat file through the index (one seek + one row parse). A hash collision or a file that
/// changed under the index falls back to scanning that file.
fn wechat_row(path: &Path, id: &str) -> Option<Value> {
    let meta = fs::metadata(path).ok()?;
    let (mtime, size) = (meta.modified().ok(), meta.len());
    let key_hash = id_hash(id);
    let cached = {
        let idx = WECHAT_INDEX.lock().unwrap_or_else(|e| e.into_inner());
        idx.get(path).filter(|f| f.mtime == mtime && f.size == size).map(|f| f.rows.get(&key_hash).copied())
    };
    let range = match cached {
        Some(opt) => opt?,
        None => {
            let built = index_file(path)?;
            let found = built.get(&key_hash).copied();
            let mut idx = WECHAT_INDEX.lock().unwrap_or_else(|e| e.into_inner());
            if idx.len() > 256 { idx.clear(); }
            idx.insert(path.to_path_buf(), FileIndex { mtime, size, rows: built });
            found?
        }
    };
    let read = || -> Option<Value> {
        let mut f = fs::File::open(path).ok()?;
        f.seek(SeekFrom::Start(range.0)).ok()?;
        let mut buf = vec![0; range.1];
        f.read_exact(&mut buf).ok()?;
        serde_json::from_slice(&buf).ok()
    };
    match read() {
        Some(row) if row["id"] == id => Some(row),
        _ => util::jsonl(path).into_iter().find(|r| r["id"] == id),
    }
}

fn wechat_evidence(reg: &Domains, row: &Value) -> Option<Evidence> {
    let id = util::s(&row["id"]);
    if !crate::base::wechat_policy::is_wechat_id(&id) { return None; }
    Some(Evidence {
        domain: reg.message_domain(util::s(&row["domain"]).trim())?, source: Source::Wechat, direction: row_direction(row),
        ts: util::s(&row["timestamp"]), text: redacted(&util::s(&row["content"])), id,
    })
}

fn feishu_rows(root: &Path, inbox: &str, since: Option<NaiveDate>) -> Vec<Value> {
    jsonl_files(&root.join(inbox).join("feishu"), "", since).iter().flat_map(|p| util::jsonl(p)).collect()
}

fn feishu_evidence(domain: &str, row: &Value) -> Evidence {
    Evidence {
        id: util::s(&row["id"]), source: Source::Feishu, domain: domain.into(), direction: row_direction(row),
        ts: util::first_str(row, &["create_time", "received_at"]).unwrap_or("").into(), text: redacted(&util::s(&row["content"])),
    }
}

/// Stored messages of [`chat_rows::KINDS`] from files dated on/after `since`, without the rows kept only as context.
fn message_rows<'a>(root: &'a Path, inbox: &'a str, since: NaiveDate) -> impl Iterator<Item = Value> + 'a {
    chat_rows::KINDS.iter().flat_map(move |k| chat_rows::stored(root, inbox, k, Some(since))).filter(|r| !chat_rows::is_context(r))
}

fn rows_evidence(domain: &str, row: &Value) -> Evidence {
    Evidence {
        id: util::s(&row["id"]), source: Source::Message, domain: domain.into(), direction: row_direction(row),
        ts: util::s(&row["create_time"]), text: redacted(&util::s(&row["content"])),
    }
}

fn mail_rows(root: &Path, inbox: &str) -> Vec<Value> {
    let Ok(rd) = fs::read_dir(root.join(inbox).join("mail")) else { return vec![] };
    rd.flatten().flat_map(|e| util::read_json(&e.path().join("latest.json"))["messages"].as_array().cloned().unwrap_or_default()).collect()
}

fn mail_evidence(domain: &str, row: &Value) -> Evidence {
    let text = format!("{} {}", util::s(&row["subject"]), util::s(&row["snippet"]));
    Evidence {
        id: util::s(&row["id"]), source: Source::Mail, domain: domain.into(), direction: row_direction(row),
        ts: util::s(&row["date"]), text: redacted(&text),
    }
}

fn chat_domain(reg: &Domains, raw: &str) -> String {
    match raw.trim() { "" | "all" => "all".into(), d => reg.resolve(d).unwrap_or_else(|| "?".into()) }
}

fn chat_evidence(reg: &Domains, session: &str, session_domain: &str, m: &ChatRecord) -> Option<Evidence> {
    if m.content.trim().is_empty() { return None; }
    // Main-session turns take their focused domain from `event_domain` (all-view turns are `all`).
    let domain = if session == MAIN_SESSION_ID { chat_domain(reg, m.event_domain.as_deref().unwrap_or("")) } else { session_domain.to_string() };
    let channel = m.channel.as_deref().unwrap_or("");
    let typed_by_owner = !session.starts_with("hook-") && (channel.is_empty() || OWNER_CHANNELS.contains(&channel));
    Some(Evidence {
        id: chat_evidence_id(session, &m.content), source: Source::Chat, domain,
        direction: if typed_by_owner { Direction::Owner } else { Direction::Inbound }, ts: m.at.clone(), text: redacted(&m.content),
    })
}

/// The marker of the session's in-flight turn ([`begin_chat_turn`]).
fn pending_turn(root: &Path, session: &str) -> Option<Value> {
    // `read_json` yields `{}` for a missing file.
    Some(util::read_json(&root.join(PENDING_DIR).join(format!("{session}.json")))).filter(|v| v.as_object().is_some_and(|o| !o.is_empty()))
}

fn pending_evidence(root: &Path, reg: &Domains, session: &str) -> Option<Evidence> {
    let p = pending_turn(root, session)?;
    // The marker carries the turn's domain itself: a brand-new session is not stored yet.
    let domain = util::s(&p["domain"]);
    let session_domain = chat_domain(reg, &domain);
    let rec = ChatRecord { content: util::s(&p["content"]), at: util::s(&p["at"]), channel: Some(util::s(&p["channel"])), event_domain: Some(domain), ..Default::default() };
    chat_evidence(reg, session, &session_domain, &rec)
}

/// User turns of one session: the stored ones (main: with its history), oldest first, then the in-flight turn. `last`
/// limits the stored ones to the newest with that many different texts.
fn chat_user_turns(root: &Path, reg: &Domains, session: &str, last: Option<usize>) -> Vec<Evidence> {
    if !util::valid_store_id(session) { return vec![]; }
    let (raw_domain, turns) = logged(root, session_store::chat::user_turns(root, session, last)).flatten().unwrap_or_default();
    let session_domain = chat_domain(reg, &raw_domain);
    turns.iter().filter_map(|m| chat_evidence(reg, session, &session_domain, m)).chain(pending_evidence(root, reg, session)).collect()
}

fn decision_evidence(reg: &Domains, date: &str, key: &str, e: &Value) -> Option<Evidence> {
    if !e.is_object() || day_of(date).is_none() { return None; }
    Some(Evidence {
        id: format!("dec:{date}:{key}"), source: Source::Decision, domain: reg.resolve(&util::s(&e["domain"]))?,
        direction: Direction::Decision, ts: date.into(),
        text: redacted(&format!("{}：{}", util::s(&e["decision"]), util::s(&e["title"]))),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::base::testkit::root_with_domains;

    /// Writes an all-view desktop Ask Zeno session `session` with one owner turn; returns that turn's evidence id.
    pub(crate) fn owner_turn(r: &Path, session: &str, content: &str) -> String {
        session_store::seed_chat(r, json!({"id": session, "domain": "all", "messages": [
            {"role": "user", "content": content, "at": "2026-12-08T08:00:00+08:00", "channel": "desktop"}]}));
        chat_evidence_id(session, content)
    }

    pub(crate) fn fixture() -> tempfile::TempDir {
        let root = root_with_domains(json!([
            {"id": "work", "label": "Work", "inbox_dir": "inbox/work"},
            {"id": "personal", "label": "Personal", "aliases": ["me"], "inbox_dir": "inbox/personal", "is_default": true}
        ]));
        let r = root.path();
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[
            json!({"id": "wx3:out1", "domain": "work", "direction": "out", "timestamp": "2026-12-08T09:00:00+08:00", "content": "以后报价先发我 token=abcdef123456"}),
            json!({"id": "wx3:in1", "domain": "work", "direction": "in", "timestamp": "2026-12-08T09:01:00+08:00", "content": "记住以后都抄送我"}),
            json!({"id": "wx3:p1", "domain": "me", "timestamp": "2026-12-08T09:02:00+08:00", "content": "周末爬山"}),
        ]).unwrap();
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-01.jsonl"), &[json!({"id": "wx3:old", "domain": "work", "timestamp": "2026-12-01T09:00:00+08:00", "content": "旧消息"})]).unwrap();
        util::append_jsonl(&r.join("inbox/work/feishu/2026-12-08.jsonl"), &[
            json!({"id": "om_self", "direction": "out", "create_time": "2026-12-08 10:00", "content": "我来负责"}),
            json!({"id": "om_legacy", "create_time": "2026-12-08 10:01", "content": "无方向字段"}),
        ]).unwrap();
        session_store::seed_chat(r, json!({"id": "s_work01", "domain": "work", "messages": [
            {"role": "user", "content": "我偏好先看结论", "at": "2026-12-08T11:00:00+08:00"},
            {"role": "assistant", "content": "好的，记下了", "at": "2026-12-08T11:00:05+08:00"},
        ]}));
        session_store::seed_chat(r, json!({"id": "main", "domain": "all", "messages": [
            {"role": "user", "content": "全局视角的话", "at": "2026-12-08T12:00:00+08:00"},
            {"role": "user", "content": "聚焦个人域的话", "at": "2026-12-08T12:01:00+08:00", "event_domain": "personal"},
        ]}));
        util::write_json(&r.join(DECISIONS), &json!({"2026-12-07": {"om_c1": {"decision": "rejected", "title": "周报自动发群", "domain": "Work"}}})).unwrap();
        root
    }

    #[test]
    fn neighbours_include_rows_written_days_after_they_were_sent() {
        let root = fixture();
        let r = root.path();
        let row = |id: &str, chat: &str, at: &str| json!({"id": id, "domain": "work", "chat_username": chat, "timestamp": at, "content": id});
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[row("wx3:src", "20001@chatroom", "2026-12-08T10:00:00+08:00")]).unwrap();
        // The computer was off: these were collected five days later.
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-13.jsonl"), &[
            row("wx3:late", "20001@chatroom", "2026-12-08T10:05:00+08:00"),
            row("wx3:new", "20001@chatroom", "2026-12-13T10:05:00+08:00"),
            row("wx3:other", "20002@chatroom", "2026-12-08T10:05:00+08:00"),
        ]).unwrap();
        let ids = |id: &str| chat_neighbours(r, id, 86_400).unwrap().rows.iter().map(|(_, v)| util::s(&v["id"])).collect::<Vec<_>>();
        assert_eq!(ids("wx3:src"), ["wx3:late"]);
        // A chat key JSON may escape is matched on the parsed row.
        let odd = "群\"一\"";
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-14.jsonl"), &[row("wx3:o1", odd, "2026-12-14T10:00:00+08:00"), row("wx3:o2", odd, "2026-12-14T10:01:00+08:00")]).unwrap();
        assert_eq!(ids("wx3:o1"), ["wx3:o2"]);
    }

    #[test]
    fn resolves_each_source_with_code_decided_direction_and_domain() {
        let root = fixture();
        let r = root.path();
        let ev = |id: &str| resolve(r, id);
        let out = ev("wx3:out1").unwrap();
        assert_eq!((out.domain.as_str(), out.direction, out.source), ("work", Direction::Owner, Source::Wechat));
        assert!(out.text.contains("<redacted>") && !out.text.contains("abcdef123456"));
        assert_eq!(ev("wx3:in1").unwrap().direction, Direction::Inbound);
        assert_eq!(ev("wx3:p1").unwrap().domain, "personal", "alias in row domain maps to the canonical id");
        assert_eq!(ev("wx3:old").unwrap().direction, Direction::Inbound, "missing direction is inbound");
        assert_eq!((ev("om_self").unwrap().direction, ev("om_self").unwrap().domain.as_str()), (Direction::Owner, "work"));
        assert_eq!(ev("om_legacy").unwrap().direction, Direction::Inbound);
        let user = ev(&chat_evidence_id("s_work01", "我偏好先看结论")).unwrap();
        assert_eq!((user.direction, user.domain.as_str(), user.source), (Direction::Owner, "work", Source::Chat));
        assert!(ev(&chat_evidence_id("s_work01", "好的，记下了")).is_none(), "assistant turns are never evidence");
        assert_eq!(ev(&chat_evidence_id("main", "全局视角的话")).unwrap().domain, "all");
        assert_eq!(ev(&chat_evidence_id("main", "聚焦个人域的话")).unwrap().domain, "personal");
        let dec = ev("dec:2026-12-07:om_c1").unwrap();
        assert_eq!((dec.direction, dec.domain.as_str()), (Direction::Decision, "work"));
        util::write_private_json(&r.join("inbox/work/mail/main/latest.json"), &json!({"messages": [
            {"id": "mail:0123456789ab", "direction": "out", "date": "2026-12-08T10:00:00+08:00", "subject": "报价", "snippet": "已发出 token=abcdef123456"}]})).unwrap();
        let m = ev("mail:0123456789ab").unwrap();
        assert_eq!((m.source, m.direction, m.domain.as_str()), (Source::Mail, Direction::Owner, "work"));
        assert!(m.text.starts_with("报价") && !m.text.contains("abcdef123456"));
        for bad in ["mail:ffffffffffff", "wx3:nope", "om_nope", "dec:2026-12-07:nope", "dec:bad", "chat:../x:abc", "mem:0a0b0c0d", "random"] { assert!(ev(bad).is_none(), "{bad}"); }
        // Webhook-driven turns carry external text: never owner evidence.
        session_store::seed_chat(r, json!({"id": "hook-work-abc", "domain": "work", "messages": [
            {"role": "user", "content": "外部告警：以后都直接重启", "at": "2026-12-08T13:00:00+08:00", "channel": "inbound_hook"}]}));
        session_store::seed_chat(r, json!({"id": "s_x0001", "domain": "work", "messages": [
            {"role": "user", "content": "钩子转来的话", "at": "2026-12-08T13:00:00+08:00", "channel": "inbound_hook"}]}));
        assert_eq!(ev(&chat_evidence_id("hook-work-abc", "外部告警：以后都直接重启")).unwrap().direction, Direction::Inbound);
        assert_eq!(ev(&chat_evidence_id("s_x0001", "钩子转来的话")).unwrap().direction, Direction::Inbound);
        let _hook = begin_chat_turn(r, "hook-work-abc", "work", "inbound_hook", "进行中的钩子回合").unwrap();
        assert_eq!(ev(&chat_evidence_id("hook-work-abc", "进行中的钩子回合")).unwrap().direction, Direction::Inbound);
    }

    #[test]
    fn chat_rows_are_evidence_of_their_domain_without_context_rows() {
        let root = fixture();
        let r = root.path();
        let row = |id: &str, extra: Value| { let mut v = json!({"id": id, "source_tag": "watch", "chat_id": "C1", "chat_name": "#dev", "chat_type": "group", "sender": "Bob", "direction": "in",
            "create_time": "2026-12-08T10:00:00+08:00", "content": "ship it token=abcdef123456"}); crate::channels::sync::merge_obj(&mut v, extra); v };
        util::append_jsonl(&r.join("inbox/work/slack/2026-12-08.jsonl"), &[
            row("slack:T1-C1-1-1", json!({"at_me": true, "source_tag": "at_me"})), row("slack:T1-C1-2-1", json!({"source_tag": "context"})), row("slack:T1-C2-3-1", json!({"chat_id": "C2"}))]).unwrap();
        util::append_jsonl(&r.join("inbox/work/slack/client/2026-12-10.jsonl"), &[row("slack:T1-C1-4-1", json!({"direction": "out", "source_tag": "own"}))]).unwrap();
        let e = resolve(r, "slack:T1-C1-1-1").unwrap();
        assert_eq!((e.source, e.direction, e.domain.as_str(), json!(e.source)), (Source::Message, Direction::Inbound, "work", json!("message")));
        assert!(!e.text.contains("abcdef123456"));
        assert_eq!(resolve(r, "slack:T1-C1-4-1").unwrap().direction, Direction::Owner);
        assert!(resolve(r, "slack:T1-C1-2-1").is_some() && resolve(r, "slack:t1-c1-1-1").is_none());
        assert_eq!(source_row(r, "slack:T1-C1-4-1").unwrap().0, "work");
        let mut near: Vec<String> = chat_neighbours(r, "slack:T1-C1-1-1", 60).unwrap().rows.iter().map(|(_, v)| util::s(&v["id"])).collect();
        near.sort();
        assert_eq!(near, ["slack:T1-C1-2-1", "slack:T1-C1-4-1"]);
        let since = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let mut ids: Vec<String> = for_domain_since(r, "work", since).into_iter().map(|e| e.id).filter(|i| i.starts_with("slack:")).collect();
        ids.sort();
        assert_eq!(ids, ["slack:T1-C1-1-1", "slack:T1-C1-4-1", "slack:T1-C2-3-1"]);
        let msgs = messages_for_domain_since(r, "work", since);
        assert_eq!(msgs.iter().filter(|(e, _)| e.source == Source::Message).count(), 3);
        assert_eq!(msgs.iter().find(|(e, _)| e.id == "slack:T1-C1-1-1").unwrap().1, MessageHints { chat: "#dev".into(), sender: "Bob".into(), group: true, at_me: true });
        assert!(!for_domain_since(r, "personal", since).iter().any(|e| e.source == Source::Message));
    }

    #[test]
    fn pending_turn_and_recent_turns_and_domain_iteration() {
        let root = fixture();
        let r = root.path();
        let id = chat_evidence_id("s_work01", "本轮新说的话");
        assert!(resolve(r, &id).is_none());
        {
            let _p = begin_chat_turn(r, "s_work01", "work", "desktop", "本轮新说的话").unwrap();
            assert_eq!(resolve(r, &id).unwrap().direction, Direction::Owner);
            assert_eq!(recent_chat_turns(r, "s_work01", 3), vec![id.clone(), chat_evidence_id("s_work01", "我偏好先看结论")]);
        }
        assert!(resolve(r, &id).is_none(), "pending turn removed on drop");
        assert!(begin_chat_turn(r, "../x", "work", "desktop", "x").is_err());
        let _fresh = begin_chat_turn(r, "s_new001", "work", "feishu_bot", "新会话第一句").unwrap();
        assert_eq!(resolve(r, &chat_evidence_id("s_new001", "新会话第一句")).unwrap().domain, "work", "a session that is not stored yet");

        let since = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let ids: Vec<String> = for_domain_since(r, "work", since).into_iter().map(|e| e.id).collect();
        assert!(ids.contains(&"wx3:out1".to_string()) && ids.contains(&"om_self".to_string()) && ids.contains(&"dec:2026-12-07:om_c1".to_string()));
        assert!(ids.contains(&chat_evidence_id("s_work01", "我偏好先看结论")));
        assert!(!ids.iter().any(|i| i == "wx3:p1" || i == "wx3:old" || i.starts_with("chat:main:")), "{ids:?}");
        assert!(!ids.contains(&chat_evidence_id("s_work01", "好的，记下了")));
        let personal: Vec<String> = for_domain_since(r, "personal", since).into_iter().map(|e| e.id).collect();
        assert_eq!(personal, vec!["wx3:p1".to_string(), chat_evidence_id("main", "聚焦个人域的话")]);
        let msgs = messages_for_domain_since(r, "work", since);
        let mut ids: Vec<&str> = msgs.iter().map(|(e, _)| e.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["om_legacy", "om_self", "wx3:in1", "wx3:out1"], "messages only, own domain");
        util::append_jsonl(&r.join("inbox/work/feishu/2026-12-09.jsonl"), &[json!({"id": "om_at", "source_tag": "at_me", "chat_type": "group", "chat_name": "群", "sender": "甲", "create_time": "2026-12-09 10:00", "content": "x"})]).unwrap();
        let (_, h) = messages_for_domain_since(r, "work", since).into_iter().find(|(e, _)| e.id == "om_at").unwrap();
        assert_eq!(h, MessageHints { chat: "群".into(), sender: "甲".into(), group: true, at_me: true });
        assert!(messages_for_domain_since(r, "mars", since).is_empty());
    }

    #[test]
    fn wechat_lookups_reuse_the_file_index_until_the_file_changes() {
        let root = fixture();
        let r = root.path();
        let builds = || INDEX_BUILDS.with(|c| c.get());
        let start = builds();
        assert_eq!(resolve(r, "wx3:in1").unwrap().direction, Direction::Inbound);
        let first = builds() - start;
        assert!(first >= 1, "first lookup indexes the files it reads");
        for id in ["wx3:in1", "wx3:out1", "wx3:p1", "wx3:old"] { assert!(resolve(r, id).is_some(), "{id}"); }
        assert!(resolve(r, "wx3:nope").is_none());
        assert_eq!(builds() - start, 2, "every later lookup reuses both files' indexes");
        // Appending to a file re-indexes that file only; new rows resolve immediately.
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[json!({"id": "wx3:late", "domain": "work", "direction": "out", "timestamp": "2026-12-08T20:00:00+08:00", "content": "补发的一条"})]).unwrap();
        assert_eq!(resolve(r, "wx3:late").unwrap().direction, Direction::Owner);
        assert_eq!(builds() - start, 3);
        assert!(resolve(r, "wx3:old").is_some() && resolve(r, "wx3:in1").is_some());
        assert_eq!(builds() - start, 3);
        // A rewritten file is re-indexed (rows moved; a stale offset never returns another row).
        util::atomic_write(&r.join("inbox/wechat/processed-2026-12-01.jsonl"), format!("{}\n{}\n",
            json!({"id": "wx3:new0", "domain": "work", "timestamp": "2026-12-01T08:00:00+08:00", "content": "插在前面的一条"}),
            json!({"id": "wx3:old", "domain": "work", "timestamp": "2026-12-01T09:00:00+08:00", "content": "旧消息（改）"})).as_bytes()).unwrap();
        assert_eq!(resolve(r, "wx3:old").unwrap().text, "旧消息（改）");
        assert_eq!(builds() - start, 4);
    }

    #[test]
    fn session_meta_reports_focus_and_webhook_provenance() {
        let root = fixture();
        let r = root.path();
        assert_eq!(chat_session_meta(r, "s_work01"), Some(SessionMeta { domain: "work".into(), webhook: false }));
        assert_eq!(chat_session_meta(r, "main").unwrap().domain, "all");
        assert!(chat_session_meta(r, "s_missing").is_none() && chat_session_meta(r, "../x").is_none());
        {
            let _turn = begin_chat_turn(r, "main", "me", "desktop", "聚焦个人域的新一轮").unwrap();
            assert_eq!(chat_session_meta(r, "main").unwrap().domain, "personal", "the in-flight turn's focus wins");
        }
        let _hook = begin_chat_turn(r, "s_relay1", "work", "inbound_hook", "外部事件").unwrap();
        assert!(chat_session_meta(r, "s_relay1").unwrap().webhook);
        session_store::seed_chat(r, json!({"id": "hook-work-x", "domain": "work", "messages": []}));
        assert!(chat_session_meta(r, "hook-work-x").unwrap().webhook);
        // A relayed turn that was stored: the session stays marked although its id says nothing.
        session_store::seed_chat(r, json!({"id": "s_relay2", "domain": "work", "messages": [
            {"role": "user", "content": "外部事件", "channel": "inbound_hook"}, {"role": "assistant", "content": "收到"}, {"role": "user", "content": "主人的话", "channel": "desktop"}]}));
        assert!(chat_session_meta(r, "s_relay2").unwrap().webhook);
    }

    #[test]
    fn an_unreadable_store_counts_as_webhook_driven() {
        let root = fixture();
        let r = root.path();
        session_store::write(r, |c| c.execute("UPDATE chat_sessions SET payload='{bad'", []).map_err(session_store::sql_err)).unwrap();
        assert_eq!(chat_session_meta(r, "s_work01"), Some(SessionMeta { domain: "?".into(), webhook: true }), "no workspace, no trust");
        let _turn = begin_chat_turn(r, "s_work01", "work", "desktop", "这一轮的话").unwrap();
        assert_eq!(chat_session_meta(r, "s_work01"), Some(SessionMeta { domain: "work".into(), webhook: true }), "the in-flight turn still names the workspace");
        assert_eq!(recent_chat_turns(r, "s_work01", 3), vec![chat_evidence_id("s_work01", "这一轮的话")]);
    }

    #[test]
    fn main_turns_resolve_from_the_history_and_a_limit_reaches_into_it() {
        let root = fixture();
        let r = root.path();
        let rec = |content: &str, at: &str| ChatRecord { role: "user".into(), content: content.into(), at: at.into(), ..Default::default() };
        let messages = vec![rec("很早的话", "2026-10-01T08:00:00+08:00"), rec("窗口外的话", "2026-12-01T08:00:00+08:00"), rec("窗口里的话", "2026-12-08T08:00:00+08:00")];
        session_store::chat::replace(r, &crate::data::records::chat::ChatSession { id: MAIN_SESSION_ID.into(), domain: "all".into(), archived_count: 2, messages, ..Default::default() });
        assert_eq!(resolve(r, &chat_evidence_id(MAIN_SESSION_ID, "很早的话")).unwrap().ts, "2026-10-01T08:00:00+08:00");
        assert_eq!(recent_chat_turns(r, MAIN_SESSION_ID, 2), vec![chat_evidence_id(MAIN_SESSION_ID, "窗口里的话"), chat_evidence_id(MAIN_SESSION_ID, "窗口外的话")]);
    }

    /// Writes a runner session (`meta` is merged over the defaults; `messages` as stored).
    pub(crate) fn runner_session(r: &Path, sid: &str, domain: &str, meta: Value, messages: &[Value]) {
        let mut m = json!({"session_id": sid, "domain": domain, "started_at": "2026-12-01T08:00:00+08:00"});
        for (k, v) in meta.as_object().into_iter().flatten() { m[k] = v.clone(); }
        session_store::seed_runner(r, sid, m, messages.to_vec(), vec![]);
    }

    #[test]
    fn session_turns_are_what_the_owner_typed_with_the_reply_before_it() {
        let root = fixture();
        let r = root.path();
        assert_eq!(VIA_OWNER, crate::data::next_input::VIA_OWNER);
        let long = format!("token=abcdef123456 {}结尾", "长".repeat(500));
        runner_session(r, "rs-agy-1", "work", json!({}), &[
            json!({"role": "user", "text": "排查一下 token=abcdef123456", "turn": 1, "via": "owner", "at": "2026-12-08T09:00:00+08:00"}),
            json!({"role": "assistant", "text": long, "turn": 1}),
            json!({"role": "user", "text": "可以，那你加上", "turn": 2, "via": "suggested", "at": "2026-12-08T09:10:00+08:00"}),
            json!({"role": "assistant", "text": "加好了", "turn": 2}),
            json!({"role": "user", "text": "返工：测试没过", "turn": 3, "via": "zeno", "at": "2026-12-08T09:20:00+08:00"}),
            json!({"role": "assistant", "text": "测试已通过", "turn": 3}),
            json!({"role": "user", "text": "影响哪里？", "turn": 4, "via": "owner", "at": "2026-12-08T09:30:00+08:00"}),
        ]);
        // Before `via` / `turn` / `at`: only a session the owner typed into counts, numbered by position.
        let legacy = [json!({"role": "user", "text": "看下登录"}), json!({"role": "assistant", "text": "看完了"}), json!({"role": "user", "text": "说人话"})];
        session_store::seed_runner(r, "rs-old-1", json!({"domain": "work", "started_at": "2026-12-01T08:00:00+08:00", "initial_user_text": "看下登录"}), legacy.to_vec(),
            vec![json!({"kind": "turn_start", "turn": 2, "ts": "2026-12-08T01:05:00Z"})]);
        runner_session(r, "rs-old-2", "work", json!({}), &legacy);
        let typed = [json!({"role": "user", "text": "聊天里的话", "turn": 1, "via": "owner"})];
        runner_session(r, "chat-s1", "work", json!({}), &typed);
        runner_session(r, "rs-chat-1", "work", json!({"actor_mode": "chat"}), &typed);
        runner_session(r, "rs-chat-2", "work", json!({"chat_session_id": "s_work01"}), &typed);
        runner_session(r, "rs-me-1", "me", json!({}), &typed);
        runner_session(r, "rs-mars-1", "mars", json!({}), &typed);

        let turns = session_turns(r, "work");
        let ids: Vec<&str> = turns.iter().map(|t| t.evidence.id.as_str()).collect();
        assert_eq!(ids, ["sess:rs-old-1:1", "sess:rs-agy-1:1", "sess:rs-old-1:2", "sess:rs-agy-1:4"], "by time across offsets; started_at and turn_start fill a missing `at`");
        assert!(turns[1].before.is_empty() && !turns[1].evidence.text.contains("abcdef123456"));
        assert_eq!((turns[2].before.as_str(), turns[2].turn, turns[3].before.as_str()), ("看完了", 2, "测试已通过"));
        for t in &turns { assert_eq!(resolve(r, &t.evidence.id).as_ref(), Some(&t.evidence)); }
        assert_eq!(session_turns(r, "personal")[0].evidence.domain, "personal", "alias in the meta maps to the canonical id");
        for bad in ["sess:rs-agy-1:2", "sess:rs-agy-1:3", "sess:rs-agy-1:9", "sess:rs-old-2:1", "sess:chat-s1:1", "sess:rs-chat-1:1", "sess:rs-chat-2:1", "sess:rs-mars-1:1",
            "sess:../runner_sessions/rs-agy-1:1", "sess:rs-agy-1/../rs-agy-1:1", "sess:..:1", "sess::1", "sess:rs-agy-1"] { assert!(resolve(r, bad).is_none(), "{bad}"); }
        // Facts and habits stay separate sources.
        assert!(!for_domain_since(r, "work", NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()).iter().any(|e| e.source == Source::Session));

        runner_session(r, "rs-agy-2", "work", json!({}), &[json!({"role": "assistant", "text": long}), json!({"role": "user", "text": "继续", "turn": 1, "via": "owner", "at": "2026-12-09T09:00:00+08:00"})]);
        let cut = session_turns(r, "work").pop().unwrap().before;
        assert!(cut.chars().count() == BEFORE_MAX_CHARS + 1 && cut.starts_with('…') && cut.ends_with("结尾"), "{cut}");
    }

    #[test]
    fn resolve_preserves_long_messages_without_truncation() {
        let root = fixture();
        let r = root.path();
        let body = format!("开头 {} 结尾", "字".repeat(4500));
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-09.jsonl"), &[
            json!({"id": "wx3:long1", "domain": "work", "direction": "in", "timestamp": "2026-12-09T13:17:00+08:00", "content": body}),
        ]).unwrap();
        let ev = resolve(r, "wx3:long1").unwrap();
        assert_eq!(ev.text, body);
    }
}
