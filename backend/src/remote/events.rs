//! Attention events for paired devices (`state/remote/events.json`): what needs the owner, by type and id only.
//! Titles, summaries and message text never enter this file; a device reads them through the API with its own scope.
//! Written by several processes under one lock and replaced whole, so readers never see a torn file.
use super::config;
use crate::proposals::ActionProposal;
use crate::util::{self, Lock, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

const MAX_EVENTS: usize = 1000;
const LOCK: &str = "remote-events.lock";

/// `kind`: `session_proposal` | `session_finished` | `task_group_done` | `auto_waiting` | `reminder_due` |
/// `chat_permission` | `chat_reply` (a turn started by a device has ended) | `resolved` (then `resolves` is the type that is settled).
pub struct Event<'a> { kind: &'a str, domain: &'a str, ref_id: &'a str, session_id: Option<&'a str>, resolves: Option<&'a str> }
impl<'a> Event<'a> {
    pub fn new(kind: &'a str, domain: &'a str, ref_id: &'a str) -> Self { Self { kind, domain, ref_id, session_id: None, resolves: None } }
    pub fn resolved(resolves: &'a str, domain: &'a str, ref_id: &'a str) -> Self { Self { resolves: Some(resolves), ..Self::new("resolved", domain, ref_id) } }
    pub fn in_session(self, session_id: &'a str) -> Self { Self { session_id: Some(session_id), ..self } }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    pub seq: u64,
    #[serde(rename = "type")] pub kind: String,
    pub domain: String,
    pub ref_id: String,
    pub ts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub resolves: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Log { epoch: String, last_seq: u64, events: Vec<Row> }
impl Log {
    fn fresh() -> Result<Self> {
        let mut buf = [0u8; 8];
        crate::platform::random_bytes(&mut buf)?;
        Ok(Self { epoch: buf.iter().map(|b| format!("{b:02x}")).collect(), last_seq: 0, events: vec![] })
    }
    fn sound(&self) -> bool { valid_epoch(&self.epoch) && self.events.last().map_or(0, |r| r.seq) == self.last_seq && self.events.windows(2).all(|w| w[0].seq + 1 == w[1].seq) }
    fn cursor(&self) -> String { cursor(&self.epoch, self.last_seq) }
}

/// Events after a cursor. `reset`: the cursor cannot be continued, so the device refreshes everything from `cursor` on.
#[derive(Debug)]
pub struct Batch { pub reset: bool, pub cursor: String, pub epoch: String, pub events: Vec<Row> }

fn valid_epoch(e: &str) -> bool { e.len() == 16 && e.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) }
pub fn cursor(epoch: &str, seq: u64) -> String { format!("{epoch}-{seq}") }
fn parse_cursor(raw: &str) -> Option<(&str, u64)> {
    let (epoch, seq) = raw.split_once('-')?;
    (valid_epoch(epoch) && !seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit())).then(|| seq.parse().ok().map(|n| (epoch, n))).flatten()
}

pub fn path(root: &Path) -> PathBuf { root.join("state/remote/events.json") }
/// `None` for a missing or damaged file: both continue in a new epoch, which resets every cursor.
fn load(root: &Path) -> Option<Log> { util::read_typed::<Log>(&path(root)).ok().flatten().filter(Log::sound) }
fn save(root: &Path, log: &Log) -> Result<()> { util::write_private_json(&path(root), &json!(log)) }

/// Records an event for paired devices; does nothing while remote access is off and never fails the caller.
pub fn emit(root: &Path, event: Event) {
    if !config::enabled(root) { return; }
    if let Err(e) = append(root, event) { crate::events::log_error(root, &format!("remote attention event not recorded: {e}")); }
}
/// Saves a task card; once it no longer waits for the owner, phones withdraw its notification.
pub(crate) fn write_card(root: &Path, path: &Path, card: &ActionProposal) -> Result<()> {
    let settled = card.status != "pending_approval" && config::enabled(root) && util::read_json(path)["status"] == "pending_approval";
    util::write_typed(path, card)?;
    if settled { emit(root, Event::resolved("session_proposal", &card.domain, &card.id)); }
    Ok(())
}
fn append(root: &Path, e: Event) -> Result<()> {
    let _lock = Lock::acquire(root, LOCK)?;
    // Checked again under the lock, so nothing is written after `clear`.
    if !config::enabled(root) { return Ok(()); }
    let mut log = match load(root) { Some(l) => l, None => Log::fresh()? };
    log.last_seq += 1;
    log.events.push(Row {
        seq: log.last_seq, kind: e.kind.into(), domain: e.domain.into(), ref_id: e.ref_id.into(), ts: util::iso_now(),
        session_id: e.session_id.map(str::to_string), resolves: e.resolves.map(str::to_string),
    });
    log.events = util::retained_tail(log.events, MAX_EVENTS);
    save(root, &log)
}

pub fn read_after(root: &Path, after: &str) -> Result<Batch> {
    let log = match load(root) {
        Some(l) => l,
        None => {
            let _lock = Lock::acquire(root, LOCK)?;
            if !config::enabled(root) { return Err("remote access is off".into()); }
            match load(root) { Some(l) => l, None => { let l = Log::fresh()?; save(root, &l)?; l } }
        }
    };
    let from = parse_cursor(after).filter(|(epoch, seq)| {
        *epoch == log.epoch && *seq <= log.last_seq && log.events.first().is_none_or(|first| seq + 1 >= first.seq)
    }).map(|(_, seq)| seq);
    let cursor = log.cursor();
    Ok(match from {
        Some(seq) => Batch { reset: false, cursor, epoch: log.epoch, events: log.events.into_iter().filter(|r| r.seq > seq).collect() },
        None => Batch { reset: true, cursor, epoch: log.epoch, events: vec![] },
    })
}

/// Drops the events: none are recorded while remote access is off, so older cursors must reset.
pub fn clear(root: &Path) -> Result<()> {
    let _lock = Lock::acquire(root, LOCK)?;
    match std::fs::remove_file(path(root)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("remove {}: {e}", path(root).display())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::test_support::enabled_root;
    use std::collections::BTreeSet;

    fn send(r: &Path, id: &str) { emit(r, Event::new("session_finished", "work", id)); }

    #[test]
    fn concurrent_writers_get_unique_contiguous_numbers() {
        let root = enabled_root();
        let r = root.path();
        let start = read_after(r, "").unwrap();
        assert!(start.reset && start.cursor.ends_with("-0") && read_after(r, "").unwrap().cursor == start.cursor);
        std::thread::scope(|sc| for t in 0..8 { sc.spawn(move || for i in 0..20 { send(r, &format!("p_{t}_{i}")); }); });
        let got = read_after(r, &start.cursor).unwrap();
        assert!(!got.reset);
        assert_eq!(got.events.iter().map(|e| e.seq).collect::<Vec<_>>(), (1..=160).collect::<Vec<_>>());
        assert_eq!(got.events.iter().map(|e| e.ref_id.as_str()).collect::<BTreeSet<_>>().len(), 160);
        assert!(read_after(r, &got.cursor).unwrap().events.is_empty());
    }

    #[test]
    fn cursors_that_cannot_continue_reset() {
        let root = enabled_root();
        let r = root.path();
        let mut log = Log::fresh().unwrap();
        log.events = (1..=1000).map(|seq| Row { seq, kind: "session_finished".into(), domain: "work".into(), ref_id: "p".into(), ts: String::new(), session_id: None, resolves: None }).collect();
        log.last_seq = 1000;
        save(r, &log).unwrap();
        let at = |n: u64| read_after(r, &cursor(&log.epoch, n)).unwrap();
        assert!(!at(0).reset && at(0).events.len() == 1000);
        for i in 0..2 { send(r, &format!("n{i}")); }
        assert_eq!(at(1000).events.iter().map(|e| e.seq).collect::<Vec<_>>(), [1001, 1002]);
        // 3 is the first retained event now: 2 can continue, 1 missed one.
        assert!(!at(2).reset && at(2).events.len() == 1000 && at(1).reset && at(1).events.is_empty());
        assert!(at(1003).reset && at(u64::MAX).reset && at(1).cursor == cursor(&log.epoch, 1002));
        for bad in ["", "7", "-7", &format!("{}-", log.epoch), &format!("{}-+7", log.epoch), &format!("{}-7-7", log.epoch), "0123456789abcdef-1002", &format!("{}-99999999999999999999", log.epoch)] {
            assert!(read_after(r, bad).unwrap().reset, "{bad}");
        }
        // A damaged file continues in a new epoch.
        std::fs::write(path(r), "{\"epoch\":").unwrap();
        send(r, "after");
        let b = read_after(r, &cursor(&log.epoch, 1002)).unwrap();
        assert!(b.reset && b.epoch != log.epoch && b.cursor.ends_with("-1"));
    }

    #[test]
    fn nothing_is_recorded_while_off() {
        let root = util::test_root();
        send(root.path(), "p_1");
        assert!(!root.path().join("state").exists(), "no extra IO");
        assert!(read_after(root.path(), "").is_err() && !path(root.path()).exists());
    }

    #[test]
    fn rows_name_things_by_id_only() {
        use crate::{bot, proposals::{ActionProposal, SessionProposalPayload}, task_groups::TaskGroup};
        let root = enabled_root();
        let r = root.path();
        let marker = "MARKER-secret-text";
        let mut card = ActionProposal {
            id: "p_card0001".into(), kind: crate::proposals::KIND_TASK_SESSION.into(), domain: "personal".into(), status: "pending_approval".into(),
            payload: SessionProposalPayload { title: marker.into(), prompt: marker.into(), ..Default::default() }, ..Default::default()
        };
        crate::proposals::save_proposal(r, &card).unwrap();
        bot::push_session_proposal(r, &card, marker);
        bot::push_auto_started(r, &card, marker);
        card.status = "executing".into();
        crate::proposals::save_proposal(r, &card).unwrap();
        card.status = "executed".into();
        crate::proposals::save_proposal(r, &card).unwrap();
        bot::push_session_finished(r, &card, marker, marker, marker);
        bot::push_auto_waiting(r, &card, marker, marker);
        for kind in ["soon_60m", "soon_15m", "overdue"] { bot::push_reminder(r, "personal", "t_1", kind, marker, marker); }
        for domain in ["personal", "multi"] { bot::push_task_group_done(r, &TaskGroup { id: "g_1".into(), domain: domain.into(), goal: marker.into(), ..Default::default() }, marker); }
        bot::push_hook_event(r, "personal", marker, marker, marker);
        let text = util::read_text(&path(r)).unwrap();
        assert!(!text.contains(marker), "{text}");
        let doc = util::read_json(&path(r));
        let rows: Vec<_> = doc["events"].as_array().unwrap().iter().map(|e| {
            assert!(e.as_object().unwrap().keys().all(|k| ["seq", "type", "domain", "ref_id", "ts", "session_id", "resolves"].contains(&k.as_str())), "{e}");
            format!("{}:{}:{}:{}", util::s(&e["type"]), util::s(&e["domain"]), util::s(&e["ref_id"]), util::s(&e["resolves"]))
        }).collect();
        assert_eq!(rows, ["session_proposal:personal:p_card0001:", "resolved:personal:p_card0001:session_proposal", "session_finished:personal:p_card0001:", "auto_waiting:personal:p_card0001:",
            "reminder_due:personal:t_1:", "reminder_due:personal:t_1:", "task_group_done:personal:g_1:", "task_group_done:multi:g_1:"]);
    }
}
