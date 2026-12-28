//! Task (runner) sessions: `runner_sessions` (the meta), `runner_messages`, `runner_events`. The files of a turn stay in
//! `state/runner_sessions/<id>/turns/`.
//!
//! Every write adds 1 to the session's `rev`, so a watcher asks for one number. A meta is only ever changed inside
//! [`update`]: `zeno-mcp`, the turn worker and the server write the same row, and a copy read earlier would undo what
//! another one stored. Its closure must not touch files, processes or the store ([`super`]).
use super::{from_text, read, sql_err, to_text, write, write_events};
use crate::{
    runners::{SessionMessage, events::SessionEvent, managed_cli::ManagedSessionMeta},
    util::Result,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

fn no_session(id: &str) -> String { format!("未找到任务会话：{id}") }

/// A `seq` or a limit as SQLite stores it.
fn int(n: impl TryInto<i64>) -> i64 { n.try_into().unwrap_or(i64::MAX) }

fn parse_meta(id: &str, raw: &str) -> Result<ManagedSessionMeta> {
    let mut meta: ManagedSessionMeta = from_text(raw).map_err(|e| format!("任务会话 {id}：{e}"))?;
    if meta.session_id.is_empty() { meta.session_id = id.into(); }
    Ok(meta)
}

fn raw_meta(c: &Connection, id: &str) -> Result<Option<String>> {
    c.query_row("SELECT payload FROM runner_sessions WHERE session_id=?1", [id], |r| r.get(0)).optional().map_err(sql_err)
}

/// Every stored session. One unreadable row fails the call: what may delete a worktree must not miss its user.
pub(crate) fn metas(root: &Path) -> Result<Vec<ManagedSessionMeta>> { read(root, all_metas) }

fn all_metas(c: &Connection) -> Result<Vec<ManagedSessionMeta>> {
    let mut st = c.prepare_cached("SELECT session_id, payload FROM runner_sessions ORDER BY session_id").map_err(sql_err)?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
    rows.map(|r| { let (id, raw) = r.map_err(sql_err)?; parse_meta(&id, &raw) }).collect()
}

pub(crate) fn meta(root: &Path, id: &str) -> Result<Option<ManagedSessionMeta>> {
    read(root, |c| raw_meta(c, id)?.map(|raw| parse_meta(id, &raw)).transpose())
}

/// Changes with every write to the session; `None` when there is no such session.
pub(crate) fn rev(root: &Path, id: &str) -> Result<Option<i64>> {
    read(root, |c| c.query_row("SELECT rev FROM runner_sessions WHERE session_id=?1", [id], |r| r.get(0)).optional().map_err(sql_err))
}

/// A row that is no message is skipped, like an unreadable line of the old file.
fn query_messages(c: &Connection, id: &str, last: Option<usize>) -> Result<Vec<SessionMessage>> {
    let mut st = c.prepare_cached(
        "SELECT payload FROM (SELECT seq, payload FROM runner_messages WHERE session_id=?1 ORDER BY seq DESC LIMIT ?2) ORDER BY seq").map_err(sql_err)?;
    let rows = st.query_map(params![id, last.map_or(-1, int)], |r| r.get::<_, String>(0)).map_err(sql_err)?;
    let raw: Vec<String> = rows.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    Ok(raw.iter().filter_map(|m| serde_json::from_str(m).ok()).collect())
}

/// The newest `last` messages (`None`: all), oldest first.
pub(crate) fn messages(root: &Path, id: &str, last: Option<usize>) -> Result<Vec<SessionMessage>> {
    read(root, |c| query_messages(c, id, last))
}

/// `seq` of the newest message, 0 without one: whether there are new ones, unless a `rewind` event tells that the last
/// ones were removed.
pub(crate) fn last_message_seq(root: &Path, id: &str) -> Result<i64> {
    read(root, |c| c.query_row("SELECT coalesce(max(seq), 0) FROM runner_messages WHERE session_id=?1", [id], |r| r.get(0)).map_err(sql_err))
}

/// The sessions `want` accepts with all their messages, read in one pass.
pub(crate) fn transcripts(root: &Path, want: impl Fn(&ManagedSessionMeta) -> bool) -> Result<Vec<(ManagedSessionMeta, Vec<SessionMessage>)>> {
    read(root, |c| {
        let mut out: Vec<(ManagedSessionMeta, Vec<SessionMessage>)> = all_metas(c)?.into_iter().filter(|m| want(m)).map(|m| (m, vec![])).collect();
        let at: HashMap<String, usize> = out.iter().enumerate().map(|(i, (m, _))| (m.session_id.clone(), i)).collect();
        let mut st = c.prepare_cached("SELECT session_id, payload FROM runner_messages ORDER BY session_id, seq").map_err(sql_err)?;
        let mut rows = st.query([]).map_err(sql_err)?;
        while let Some(row) = rows.next().map_err(sql_err)? {
            let id: String = row.get(0).map_err(sql_err)?;
            let Some(i) = at.get(&id) else { continue };
            let raw: String = row.get(1).map_err(sql_err)?;
            if let Ok(m) = serde_json::from_str(&raw) { out[*i].1.push(m); }
        }
        Ok(out)
    })
}

/// The column is the event's number; `seq` inside an imported payload may be an old one.
fn query_events(root: &Path, sql: &str, id: &str, after_seq: u64, limit: i64) -> Result<Vec<SessionEvent>> {
    read(root, |c| {
        let mut st = c.prepare_cached(sql).map_err(sql_err)?;
        let rows = st.query_map(params![id, int(after_seq), limit], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
        let raw: Vec<(i64, String)> = rows.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
        Ok(raw.into_iter().filter_map(|(seq, raw)| {
            let mut ev: SessionEvent = serde_json::from_str(&raw).ok()?;
            ev.seq = u64::try_from(seq).unwrap_or(0);
            Some(ev)
        }).collect())
    })
}

/// The next `limit` events after `after_seq`, oldest first: to read a session page by page.
pub(crate) fn events_after(root: &Path, id: &str, after_seq: u64, limit: usize) -> Result<Vec<SessionEvent>> {
    query_events(root, "SELECT seq, payload FROM runner_events WHERE session_id=?1 AND seq>?2 ORDER BY seq LIMIT ?3", id, after_seq, int(limit))
}

/// The newest `limit` events after `after_seq` (0: all of them), oldest first.
pub(crate) fn last_events(root: &Path, id: &str, after_seq: u64, limit: usize) -> Result<Vec<SessionEvent>> {
    query_events(root, "SELECT seq, payload FROM (SELECT seq, payload FROM runner_events WHERE session_id=?1 AND seq>?2 ORDER BY seq DESC LIMIT ?3) ORDER BY seq",
        id, after_seq, if limit == 0 { -1 } else { int(limit) })
}

/// All `tool_start` / `tool_done` events of `turn` (plus legacy `turn == 0` rows), oldest first.
/// Filters inside SQLite so streaming `text` / `thinking` deltas are never read or deserialized,
/// and turns with > 1,000 streaming deltas never drop early tool records.
pub(crate) fn turn_tool_events(root: &Path, id: &str, turn: u32) -> Result<Vec<SessionEvent>> {
    read(root, |c| {
        let mut st = c.prepare_cached(
            "SELECT seq, payload FROM runner_events \
             WHERE session_id=?1 \
               AND kind IN ('tool_start', 'tool_done') \
               AND CAST(coalesce(json_extract(payload, '$.turn'), 0) AS INTEGER) IN (?2, 0) \
             ORDER BY seq",
        ).map_err(sql_err)?;
        let rows = st.query_map(params![id, i64::from(turn)], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
        let raw: Vec<(i64, String)> = rows.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
        Ok(raw.into_iter().filter_map(|(seq, raw)| {
            let mut ev: SessionEvent = serde_json::from_str(&raw).ok()?;
            ev.seq = u64::try_from(seq).unwrap_or(0);
            Some(ev)
        }).collect())
    })
}

pub(crate) fn last_seq(root: &Path, id: &str) -> Result<u64> {
    let seq: i64 = read(root, |c| c.query_row("SELECT coalesce(max(seq), 0) FROM runner_events WHERE session_id=?1", [id], |r| r.get(0)).map_err(sql_err))?;
    Ok(u64::try_from(seq).unwrap_or(0))
}

/// `(turn, ts)` of every `turn_start` event, oldest first.
pub(crate) fn turn_starts(root: &Path, id: &str) -> Result<Vec<(u32, String)>> {
    read(root, |c| {
        let mut st = c.prepare_cached(
            "SELECT CAST(coalesce(json_extract(payload, '$.turn'), 0) AS INTEGER), CAST(coalesce(json_extract(payload, '$.ts'), '') AS TEXT) \
             FROM runner_events WHERE session_id=?1 AND kind='turn_start' ORDER BY seq").map_err(sql_err)?;
        let rows = st.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
        rows.map(|r| r.map(|(turn, ts)| (u32::try_from(turn).unwrap_or(0), ts)).map_err(sql_err)).collect()
    })
}

fn bump(c: &Connection, id: &str) -> Result<()> {
    match c.execute("UPDATE runner_sessions SET rev=rev+1 WHERE session_id=?1", [id]).map_err(sql_err)? {
        0 => Err(no_session(id)),
        _ => Ok(()),
    }
}

fn insert_message(c: &Connection, id: &str, m: &SessionMessage) -> Result<()> {
    c.execute(
        "INSERT INTO runner_messages(session_id, seq, payload) VALUES (?1, (SELECT coalesce(max(seq), 0) + 1 FROM runner_messages WHERE session_id=?1), ?2)",
        params![id, to_text(m)?]).map(|_| ()).map_err(sql_err)
}

/// Numbers the event in the transaction that stores it, so two writers of one session cannot use a `seq` twice.
fn insert_event(c: &Connection, id: &str, ev: &mut SessionEvent) -> Result<()> {
    let seq: i64 = c.query_row("SELECT coalesce(max(seq), 0) + 1 FROM runner_events WHERE session_id=?1", [id], |r| r.get(0)).map_err(sql_err)?;
    ev.seq = u64::try_from(seq).unwrap_or(0);
    c.execute("INSERT INTO runner_events(session_id, seq, payload) VALUES (?1, ?2, ?3)", params![id, seq, to_text(&*ev)?]).map(|_| ()).map_err(sql_err)
}

/// Stores one event and sets its `seq`. A session without a row is an error, never created here: an event of a turn that
/// is still running must not bring a deleted session back.
pub(crate) fn append_event(root: &Path, id: &str, ev: &mut SessionEvent) -> Result<()> {
    write_events(root, |c| { bump(c, id)?; insert_event(c, id, ev) })
}

/// Creates the session together with its first messages. An existing one is an error.
pub(crate) fn create(root: &Path, meta: &ManagedSessionMeta, first: &[SessionMessage]) -> Result<()> {
    write(root, |c| {
        insert_session(c, &meta.session_id, meta)?;
        for m in first { insert_message(c, &meta.session_id, m)?; }
        Ok(())
    })
}

fn insert_session(c: &Connection, id: &str, meta: &ManagedSessionMeta) -> Result<String> {
    let raw = to_text(meta)?;
    c.execute("INSERT INTO runner_sessions(session_id, payload) VALUES (?1, ?2)", params![id, raw]).map_err(sql_err)?;
    Ok(raw)
}

/// One session inside a write transaction: what happens to `meta`, the messages and the events becomes visible at once.
pub(crate) struct SessionTx<'a> {
    conn: &'a Connection,
    id: &'a str,
    pub(crate) meta: ManagedSessionMeta,
    appended: bool,
}

impl SessionTx<'_> {
    pub(crate) fn messages(&self, last: Option<usize>) -> Result<Vec<SessionMessage>> { query_messages(self.conn, self.id, last) }

    pub(crate) fn push_message(&mut self, m: &SessionMessage) -> Result<()> {
        self.appended = true;
        insert_message(self.conn, self.id, m)
    }

    pub(crate) fn push_event(&mut self, mut ev: SessionEvent) -> Result<()> {
        self.appended = true;
        insert_event(self.conn, self.id, &mut ev)
    }

    /// Stores the `rewind` event `ev`, then deletes the messages and the other events of the turns from its `from_turn`
    /// on. In this order, so that the numbers of the deleted events are not used again.
    pub(crate) fn cut(&mut self, ev: SessionEvent) -> Result<()> {
        let from = i64::from(ev.from_turn.unwrap_or(ev.turn));
        self.push_event(ev)?;
        for table in ["runner_messages", "runner_events"] {
            let sql = format!("DELETE FROM {table} WHERE session_id=?1 AND CAST(coalesce(json_extract(payload, '$.turn'), 0) AS INTEGER)>=?2 \
                AND coalesce(json_extract(payload, '$.kind'), '')<>'rewind'");
            self.conn.execute(&sql, params![self.id, from]).map_err(sql_err)?;
        }
        Ok(())
    }
}

fn as_value(meta: &ManagedSessionMeta) -> Result<Value> { serde_json::to_value(meta).map_err(|e| e.to_string()) }

/// Reads the session, lets `f` change it and stores the result, all in one write transaction; an error of `f` changes
/// nothing. A missing session starts as `new`; without one the answer is `None`. When `f` changed nothing, nothing is
/// written. Fields of the stored meta this build does not know are kept.
pub(crate) fn update<T>(root: &Path, id: &str, new: Option<ManagedSessionMeta>, f: impl FnOnce(&mut SessionTx<'_>) -> Result<T>) -> Result<Option<T>> {
    write(root, |c| {
        let raw = match (raw_meta(c, id)?, new) {
            (Some(raw), _) => raw,
            (None, Some(new)) => insert_session(c, id, &new)?,
            (None, None) => return Ok(None),
        };
        let meta = parse_meta(id, &raw)?;
        let before = as_value(&meta)?;
        let mut tx = SessionTx { conn: c, id, meta, appended: false };
        let out = f(&mut tx)?;
        let mut after = as_value(&tx.meta)?;
        if after != before {
            if let (Value::Object(stored), Some(next), Some(known)) = (from_text::<Value>(&raw)?, after.as_object_mut(), before.as_object()) {
                for (k, v) in stored {
                    if !known.contains_key(&k) && !next.contains_key(&k) { next.insert(k, v); }
                }
            }
            c.execute("UPDATE runner_sessions SET payload=?2, rev=rev+1 WHERE session_id=?1", params![id, to_text(&after)?]).map_err(sql_err)?;
        } else if tx.appended {
            bump(c, id)?;
        }
        Ok(Some(out))
    })
}

/// [`update`] of the meta alone; `None` when there is no such session.
pub(crate) fn update_meta<T>(root: &Path, id: &str, f: impl FnOnce(&mut ManagedSessionMeta) -> Result<T>) -> Result<Option<T>> {
    update(root, id, None, |s| f(&mut s.meta))
}

/// Deletes the session with its messages and events when `ok` accepts its current meta. True when it is gone (or never
/// was there). The files of its turns are the caller's.
pub(crate) fn delete_if(root: &Path, id: &str, ok: impl FnOnce(&ManagedSessionMeta) -> bool) -> Result<bool> {
    write(root, |c| {
        let Some(raw) = raw_meta(c, id)? else { return Ok(true) };
        if !ok(&parse_meta(id, &raw)?) { return Ok(false); }
        c.execute("DELETE FROM runner_sessions WHERE session_id=?1", [id]).map_err(sql_err)?;
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_store::seed_runner;
    use serde_json::json;

    const SID: &str = "rs-agy-1";

    fn seeded() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        seed_runner(dir.path(), SID, json!({"state": "running", "turn_count": 1, "from_the_future": {"kept": 1}}),
            vec![json!({"role": "user", "text": "a"}), json!({"role": "assistant", "text": "b"}), json!({"role": "user", "text": "c"})],
            (1..=5).map(|i| json!({"kind": if i == 1 { "turn_start" } else { "text" }, "turn": 1, "ts": format!("t{i}")})).collect());
        dir
    }

    #[test]
    fn reads_page_forward_or_take_the_newest() {
        let dir = seeded();
        let r = dir.path();
        let seqs = |evs: Vec<SessionEvent>| evs.iter().map(|e| e.seq).collect::<Vec<_>>();
        assert_eq!(seqs(events_after(r, SID, 0, 2).unwrap()), [1, 2]);
        assert_eq!(seqs(events_after(r, SID, 2, 2).unwrap()), [3, 4]);
        assert_eq!(seqs(events_after(r, SID, 4, 2).unwrap()), [5]);
        assert!(events_after(r, SID, 5, 2).unwrap().is_empty() && events_after(r, SID, u64::MAX, 2).unwrap().is_empty());
        assert_eq!(seqs(last_events(r, SID, 0, 2).unwrap()), [4, 5]);
        assert_eq!(seqs(last_events(r, SID, 1, 0).unwrap()), [2, 3, 4, 5]);
        assert_eq!(turn_starts(r, SID).unwrap(), [(1, "t1".to_string())]);
        let texts = |last| messages(r, SID, last).unwrap().into_iter().map(|m| m.text).collect::<Vec<_>>();
        assert_eq!((texts(Some(2)), texts(None).len(), last_message_seq(r, SID).unwrap()), (vec!["b".to_string(), "c".to_string()], 3, 3));
        assert_eq!((last_seq(r, SID).unwrap(), last_seq(r, "rs-none").unwrap(), rev(r, "rs-none").unwrap()), (5, 0, None));
    }

    #[test]
    fn every_write_moves_the_rev_and_an_unchanged_meta_is_no_write() {
        let dir = seeded();
        let r = dir.path();
        let now = || rev(r, SID).unwrap().unwrap();
        let start = now();
        update_meta(r, SID, |m| { m.title = "t".into(); Ok(()) }).unwrap().unwrap();
        assert_eq!(now(), start + 1);
        update_meta(r, SID, |_| Ok(())).unwrap().unwrap();
        assert_eq!(now(), start + 1);
        let mut ev = SessionEvent { kind: "text".into(), ..Default::default() };
        append_event(r, SID, &mut ev).unwrap();
        assert_eq!((ev.seq, now()), (6, start + 2));
        update(r, SID, None, |s| s.push_message(&SessionMessage { role: "user".into(), text: "d".into(), ..Default::default() })).unwrap().unwrap();
        assert_eq!((now(), messages(r, SID, None).unwrap().len()), (start + 3, 4));
        // An error takes everything back.
        assert!(update(r, SID, None, |s| { s.meta.title = "x".into(); s.push_message(&SessionMessage::default())?; Err::<(), _>("stop".into()) }).is_err());
        assert_eq!((now(), meta(r, SID).unwrap().unwrap().title.as_str(), messages(r, SID, None).unwrap().len()), (start + 3, "t", 4));
        let stored = read(r, |c| crate::session_store::get_runner(c, SID)).unwrap().unwrap().meta;
        assert_eq!((&stored["from_the_future"], &stored["title"]), (&json!({"kept": 1}), &json!("t")));
    }

    #[test]
    fn two_threads_changing_one_meta_lose_no_field() {
        let dir = seeded();
        let r = dir.path();
        std::thread::scope(|s| {
            s.spawn(|| for _ in 0..40 { update_meta(r, SID, |m| { m.turn_count += 1; Ok(()) }).unwrap(); });
            s.spawn(|| for i in 0..40 { update_meta(r, SID, |m| { m.domain = Some(format!("d{i}")); m.model_options.insert(format!("k{i}"), "v".into()); Ok(()) }).unwrap(); });
        });
        let m = meta(r, SID).unwrap().unwrap();
        assert_eq!((m.turn_count, m.domain.as_deref(), m.model_options.len()), (41, Some("d39"), 40));
    }

    #[test]
    fn a_missing_session_is_created_only_on_purpose_and_deleted_only_when_allowed() {
        let dir = seeded();
        let r = dir.path();
        assert!(append_event(r, "chat-s_1", &mut SessionEvent::default()).is_err());
        assert_eq!(update_meta(r, "chat-s_1", |_| Ok(())).unwrap(), None);
        assert!(meta(r, "chat-s_1").unwrap().is_none());
        let new = ManagedSessionMeta { session_id: "chat-s_1".into(), title: "new".into(), ..Default::default() };
        update(r, "chat-s_1", Some(new.clone()), |s| { s.meta.turn_count = 1; Ok(()) }).unwrap().unwrap();
        update(r, "chat-s_1", Some(new.clone()), |s| { s.meta.turn_count += 1; Ok(()) }).unwrap().unwrap();
        assert_eq!(meta(r, "chat-s_1").unwrap().unwrap().turn_count, 2);
        assert!(create(r, &new, &[]).is_err());
        let all = transcripts(r, |m| !m.is_chat()).unwrap();
        assert_eq!((metas(r).unwrap().len(), all.len(), all[0].1.len()), (2, 1, 3));

        assert!(!delete_if(r, SID, |m| m.turn_count > 1).unwrap() && meta(r, SID).unwrap().is_some());
        assert!(delete_if(r, SID, |_| true).unwrap() && delete_if(r, SID, |_| false).unwrap());
        assert!(messages(r, SID, None).unwrap().is_empty() && last_events(r, SID, 0, 0).unwrap().is_empty());
    }

    #[test]
    fn turn_tool_events_filters_in_sqlite_past_1000_streaming_deltas() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let mut evs = vec![
            json!({"turn": 1, "kind": "tool_start", "step_id": "s1", "name": "edit_file", "arguments": {"path": "src/a.rs"}}),
            json!({"turn": 1, "kind": "tool_done", "step_id": "s1", "name": "edit_file", "ok": true}),
            json!({"turn": 2, "kind": "tool_start", "step_id": "s2", "name": "edit_file", "arguments": {"path": "src/other.rs"}}),
        ];
        for i in 0..1_200 {
            evs.push(json!({"turn": 1, "kind": if i % 2 == 0 { "thinking" } else { "text" }, "text": format!("delta {i}")}));
        }
        evs.push(json!({"turn": 1, "kind": "tool_done", "step_id": "s3", "name": "run_command", "ok": true, "summary": "ok"}));
        seed_runner(r, "rs-tools-big", json!({"state": "completed", "turn_count": 1}), vec![], evs);

        let got = turn_tool_events(r, "rs-tools-big", 1).unwrap();
        assert_eq!(got.len(), 3, "only turn-1 tool events returned despite 1200 streaming deltas: {got:?}");
        assert_eq!(
            got.iter().map(|e| (e.kind.as_str(), e.step_id.as_deref())).collect::<Vec<_>>(),
            vec![("tool_start", Some("s1")), ("tool_done", Some("s1")), ("tool_done", Some("s3"))]
        );
        assert!(got[0].seq < got[1].seq && got[1].seq < got[2].seq);

        let turn2 = turn_tool_events(r, "rs-tools-big", 2).unwrap();
        assert_eq!(turn2.len(), 1);
        assert_eq!(turn2[0].step_id.as_deref(), Some("s2"));
    }
}
