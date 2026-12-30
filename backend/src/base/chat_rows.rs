//! Chat sources that store their messages in one shared shape (`docs/design/slack-source.md` §2).
//!
//! A kind listed in [`KINDS`] writes every message once to `<Collector::out_rel>/<arrival day>.jsonl`; triage, the event
//! guards, search, evidence, message context, MCP and drafts read it through this module and know no kind by name. What
//! a new kind still needs besides its descriptor and collector is listed in the design document. Feishu, WeCom, WeChat
//! and mail predate this and keep their own files.
//!
//! Row: `id` (`<kind>:<A-Za-z0-9_->-<Unix second sent>-<digits>`), `source_tag`, `chat_id`, `chat_name`, `chat_type` (`p2p` | `group`),
//! `sender`, `sender_id`, `sender_type` (`user` | `app`), `direction` (`in` | `out`), `at_me`, `create_time` and `received_at` (RFC 3339),
//! `content` (plain text), and optionally `thread_id` (id of the thread's first message), `url`, `files` (`[{id, name, size, mime}]`)
//! and `emoji_only` (`content` is nothing but emoji written as codes).
//!
//! `source_tag`: `at_me`, `p2p`, `watch`, `thread` (a thread the owner takes part in), `own` (written by the owner elsewhere), or
//! `context` (stored only so a neighbouring message can be understood; never triaged on its own).
use crate::base::util::{self, s};
use chrono::{DateTime, Duration, Local, NaiveDate};
use indexmap::IndexMap;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const TAG_AT_ME: &str = "at_me";
pub const TAG_P2P: &str = "p2p";
pub const TAG_WATCH: &str = "watch";
pub const TAG_THREAD: &str = "thread";
pub const TAG_OWN: &str = "own";
pub const TAG_CONTEXT: &str = "context";

#[derive(Debug, PartialEq, Eq)]
pub struct ChatKind {
    /// Collector kind, search / draft channel and snapshot directory.
    pub kind: &'static str,
    /// Product name, the same in every language.
    pub label: &'static str,
    /// Event signals of a mention and of a private message.
    pub at_me_signal: &'static str,
    pub p2p_signal: &'static str,
}

pub const KINDS: &[ChatKind] = &[
    ChatKind { kind: "slack", label: "Slack", at_me_signal: "slack_at_me", p2p_signal: "slack_p2p" },
];

pub fn of_kind(kind: &str) -> Option<&'static ChatKind> { KINDS.iter().find(|k| k.kind == kind) }
/// The kind a message id belongs to.
pub fn of_id(id: &str) -> Option<&'static ChatKind> { id.trim().split_once(':').filter(|(_, rest)| !rest.is_empty()).and_then(|(kind, _)| of_kind(kind)) }

/// The first day file a message can be in, read from its id: the day before it was sent, since clocks and time zones differ.
pub fn first_day(id: &str) -> Option<NaiveDate> {
    of_id(id)?;
    let sent = id.rsplit('-').nth(1)?.parse().ok()?;
    Some(DateTime::from_timestamp(sent, 0)?.with_timezone(&Local).date_naive() - Duration::days(1))
}

pub fn is_context(row: &Value) -> bool { row["source_tag"] == TAG_CONTEXT }

/// Every directory of `kind` in one workspace's inbox: the primary connection's, one per extra connection and what a
/// workspace merge put inside them. Read from disk, so the history of a removed connection stays readable.
pub fn dirs(root: &Path, inbox: &str, kind: &ChatKind) -> Vec<PathBuf> {
    let (mut out, mut next) = (vec![root.join(inbox).join(kind.kind)], 0);
    while next < out.len() {
        let mut inner: Vec<PathBuf> = std::fs::read_dir(&out[next]).into_iter().flatten().flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
        inner.sort();
        out.extend(inner);
        next += 1;
    }
    out
}

/// Day files of one directory dated on / after `since` (`None` = all), newest first.
pub fn day_files(dir: &Path, since: Option<NaiveDate>) -> Vec<PathBuf> {
    let mut files: Vec<(NaiveDate, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter_map(|p| {
        let day = NaiveDate::parse_from_str(p.file_name()?.to_str()?.strip_suffix(".jsonl")?, "%Y-%m-%d").ok()?;
        (p.is_file() && since.is_none_or(|s| day >= s)).then_some((day, p))
    }).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().map(|(_, p)| p).collect()
}

fn micros(row: &Value) -> i64 { crate::base::timestamps::parse(&row["create_time"]).map_or(i64::MIN, |t| t.micros) }

/// When the message reached this computer; the message's own time for rows without `received_at`.
fn arrived(row: &Value) -> i64 { crate::base::timestamps::parse(&row["received_at"]).map_or(i64::MIN, |t| t.micros).max(micros(row)) }

/// Messages that arrived in the last `hours` in one connection's directory, oldest first, each id once. By arrival, so what
/// was collected after the computer had been off for days still reaches triage.
pub fn rows(dir: &Path, hours: i64) -> Vec<Value> {
    let from = Local::now() - Duration::hours(hours);
    let cutoff = from.timestamp_micros();
    let mut by_id: IndexMap<String, Value> = IndexMap::new();
    for file in day_files(dir, Some(from.date_naive())).iter().rev() {
        for row in util::jsonl(file) {
            let id = s(&row["id"]);
            if !id.is_empty() && arrived(&row) >= cutoff { by_id.entry(id).or_insert(row); }
        }
    }
    let mut out: Vec<Value> = by_id.into_values().collect();
    out.sort_by_cached_key(micros);
    out
}

/// Day files of `kind` in one workspace dated on / after `since` (`None` = all), newest first.
pub fn files(root: &Path, inbox: &str, kind: &ChatKind, since: Option<NaiveDate>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dirs(root, inbox, kind).iter().flat_map(|d| day_files(d, since)).collect();
    out.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    out
}

/// Every stored message of `kind` in one workspace from files dated on / after `since`, newest file first.
pub fn stored(root: &Path, inbox: &str, kind: &ChatKind, since: Option<NaiveDate>) -> impl Iterator<Item = Value> {
    files(root, inbox, kind, since).into_iter().flat_map(|p| util::jsonl(&p))
}

/// The stored message `id` of one workspace. Most messages arrive soon after they were sent, so the search starts there.
pub fn find(root: &Path, inbox: &str, id: &str) -> Option<Value> {
    files(root, inbox, of_id(id)?, first_day(id)).iter().rev().find_map(|p| util::jsonl_with(p, id).into_iter().find(|row| row["id"] == id))
}

/// The messages of one chat from files dated on / after `since`, each id once.
pub fn in_chat(root: &Path, inbox: &str, kind: &ChatKind, chat_id: &str, since: Option<NaiveDate>) -> Vec<Value> {
    if chat_id.is_empty() { return vec![]; }
    let mut seen = std::collections::HashSet::new();
    files(root, inbox, kind, since).iter().flat_map(|p| util::jsonl_with(p, chat_id)).filter(|r| r["chat_id"] == chat_id && seen.insert(s(&r["id"]))).collect()
}

/// Messages of the last `hours` of every kind in one workspace, newest first, each id once.
pub fn recent(root: &Path, inbox: &str, hours: i64) -> Vec<(&'static ChatKind, Value)> {
    let mut out: Vec<(&ChatKind, Value)> = KINDS.iter().flat_map(|k| dirs(root, inbox, k).into_iter().flat_map(|d| rows(&d, hours)).map(move |r| (k, r))).collect();
    let mut seen = std::collections::HashSet::new();
    out.retain(|(_, r)| seen.insert(s(&r["id"])));
    out.sort_by_cached_key(|(_, r)| std::cmp::Reverse(micros(r)));
    out
}

/// Messages (without `context` rows) in one workspace's day files of the last `days` days.
pub fn count(root: &Path, inbox: &str, days: i64) -> u64 {
    let since = Local::now().date_naive() - Duration::days(days - 1);
    KINDS.iter().map(|k| stored(root, inbox, k, Some(since)).filter(|r| !is_context(r)).count() as u64).sum()
}

/// The thread of `target` among `rows` of its chat, oldest first and without `target`.
pub fn thread_of<'a>(rows: &'a [Value], target: &Value) -> Vec<&'a Value> {
    let first = if s(&target["thread_id"]).is_empty() { &target["id"] } else { &target["thread_id"] };
    let mut out: Vec<&Value> = rows.iter().filter(|r| r["id"] != target["id"] && (r["thread_id"] == *first || r["id"] == *first)).collect();
    out.sort_by_cached_key(|r| micros(r));
    out
}

#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, ago_hours: i64) -> Value {
        json!({"id": id, "create_time": (Local::now() - Duration::hours(ago_hours)).to_rfc3339(), "content": id})
    }

    #[test]
    fn rows_are_unique_oldest_first_and_limited_to_the_window() {
        let root = util::test_root();
        let dir = root.path().join("inbox/work/slack");
        let day = |back: i64| (Local::now() - Duration::days(back)).format("%Y-%m-%d").to_string();
        util::append_jsonl(&dir.join(format!("{}.jsonl", day(0))), &[row("slack:c", 1), row("slack:b", 2), row("slack:b", 2), row("slack:old", 30)]).unwrap();
        util::append_jsonl(&dir.join(format!("{}.jsonl", day(9))), &[row("slack:ancient", 216)]).unwrap();
        let ids = |rows: Vec<Value>| rows.iter().map(|r| s(&r["id"])).collect::<Vec<_>>();
        assert_eq!(ids(rows(&dir, 24)), ["slack:b", "slack:c"]);
        assert_eq!(ids(rows(&dir, 48)), ["slack:old", "slack:b", "slack:c"]);
        assert!(rows(&root.path().join("inbox/none/slack"), 24).is_empty());
        // Written on Friday evening, collected just now.
        let mut late = row("slack:late", 60);
        late["received_at"] = json!(Local::now().to_rfc3339());
        util::append_jsonl(&dir.join(format!("{}.jsonl", day(0))), &[late]).unwrap();
        assert_eq!(ids(rows(&dir, 24)), ["slack:late", "slack:b", "slack:c"]);
    }

    #[test]
    fn extra_connections_are_found_and_other_workspaces_are_not() {
        let root = util::test_root();
        let r = root.path();
        util::append_jsonl(&r.join("inbox/work/slack/2026-01-02.jsonl"), &[row("slack:main", 1)]).unwrap();
        util::append_jsonl(&r.join("inbox/work/slack/client/2026-01-01.jsonl"), &[row("slack:extra", 1)]).unwrap();
        assert!(find(r, "inbox/work", "slack:main").is_some() && find(r, "inbox/work", "slack:extra").is_some());
        assert!(find(r, "inbox/side", "slack:extra").is_none() && find(r, "inbox/work", "om_1").is_none());
        // What a merge put inside a connection's directory, and two connections at once.
        util::append_jsonl(&r.join("inbox/work/slack/client/merged-x/2026-01-01.jsonl"), &[row("slack:moved", 1)]).unwrap();
        assert!(find(r, "inbox/work", "slack:moved").is_some());
        assert_eq!((of_id("slack:T1-C1-1-2").map(|k| k.kind), of_id("slack:"), of_id("mail:1")), (Some("slack"), None, None));
    }

    #[test]
    fn a_message_is_looked_for_from_the_day_it_was_sent() {
        let root = util::test_root();
        let r = root.path();
        let sent = DateTime::from_timestamp(1_766_712_345, 0).unwrap().with_timezone(&Local).date_naive();
        let id = "slack:T1-C1-1766712345-000100";
        assert_eq!((first_day(id), first_day("slack:c"), first_day("mail:1-1766712345-1")), (Some(sent - Duration::days(1)), None, None));
        let put = |days: i64, id: &str, chat: &str| util::append_jsonl(&r.join(format!("inbox/work/slack/{}.jsonl", sent + Duration::days(days))), &[json!({"id": id, "chat_id": chat, "content": format!("{chat} {id}")})]).unwrap();
        // Collected five days late; a file from before it was sent is never opened.
        put(-2, id, "too early");
        assert!(find(r, "inbox/work", id).is_none());
        put(5, id, "C1");
        assert_eq!(find(r, "inbox/work", id).unwrap()["chat_id"], "C1");
        put(5, "slack:T1-C2-1766712346-000100", "C2");
        put(6, id, "C1");
        let kind = of_kind("slack").unwrap();
        assert_eq!((in_chat(r, "inbox/work", kind, "C1", None).len(), in_chat(r, "inbox/work", kind, "", None).len()), (1, 0));
    }
}
