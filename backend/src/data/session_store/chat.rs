//! Ask Zeno chats: one row per session (the [`ChatSession`] without its messages) and one per message, ordered by a
//! 1-based `seq` without gaps. Functions ending in `_on` run inside the caller's transaction; the others open their own.
//!
//! The main session keeps every message: its live window is what starts at `window_start`, older rows are its history,
//! and a compaction only moves that start. `ChatSession::archived_count` is `window_start - 1`, so message `i` of a
//! loaded session always has `seq = archived_count + i + 1`. Other sessions have no history: all of them is live.
use super::{chat_ids, from_text, read, sql_err, to_text};
use crate::{base::util::Result, data::records::chat::{ChatRecord, ChatSession, MAIN_SESSION_ID}};
use rusqlite::{Connection, OptionalExtension, Params, params};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

/// Not stored in the header: messages have their own rows, `archived_count` follows from `window_start`.
const DERIVED: [&str; 2] = ["messages", "archived_count"];

fn header_of(id: &str, window_start: i64, payload: &str) -> Result<ChatSession> {
    let mut sess: ChatSession = from_text(payload)?;
    sess.messages = vec![];
    sess.archived_count = if id == MAIN_SESSION_ID { usize::try_from(window_start - 1).unwrap_or(0) } else { 0 };
    Ok(sess)
}

fn header_json(sess: &ChatSession) -> Result<Value> {
    // Every field but the messages, which would be copied for nothing. No `..`: a new field has to be decided here.
    let bare = ChatSession {
        id: sess.id.clone(), domain: sess.domain.clone(), todo_id: sess.todo_id.clone(), title: sess.title.clone(),
        created_at: sess.created_at.clone(), updated_at: sess.updated_at.clone(), messages: vec![], engine_pref: sess.engine_pref.clone(),
        rolling_summary: sess.rolling_summary.clone(), last_compacted_at: sess.last_compacted_at.clone(), archived_count: 0,
        native_session_id: sess.native_session_id.clone(), native_provider: sess.native_provider.clone(), native_resume_ctx: sess.native_resume_ctx.clone(),
    };
    let mut doc = serde_json::to_value(&bare).map_err(|e| e.to_string())?;
    if let Some(obj) = doc.as_object_mut() { for k in DERIVED { obj.shift_remove(k); } }
    Ok(doc)
}

/// The header as stored next, keeping the fields of the current one that this build does not know.
fn next_header(sess: &ChatSession, old: Option<&str>) -> Result<Value> {
    let mut doc = header_json(sess)?;
    let Some(old) = old else { return Ok(doc) };
    let (raw, known) = (from_text::<Value>(old)?, header_json(&from_text::<ChatSession>(old)?)?);
    for (k, v) in raw.as_object().into_iter().flatten() {
        if !DERIVED.contains(&k.as_str()) && known.get(k).is_none() && doc.get(k).is_none() { doc[k.as_str()] = v.clone(); }
    }
    Ok(doc)
}

/// `(seq, message)` rows of a query that selects `seq, payload`.
fn numbered(c: &Connection, sql: &str, params: impl Params) -> Result<Vec<(i64, ChatRecord)>> {
    let mut st = c.prepare_cached(sql).map_err(sql_err)?;
    let rows = st.query_map(params, |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
    let mut out = vec![];
    for row in rows {
        let (seq, raw) = row.map_err(sql_err)?;
        out.push((seq, from_text(&raw)?));
    }
    Ok(out)
}

/// The session without its messages.
pub(crate) fn header_on(c: &Connection, id: &str) -> Result<Option<ChatSession>> {
    let row = c.query_row("SELECT window_start, payload FROM chat_sessions WHERE id=?1", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .optional().map_err(sql_err)?;
    row.map(|(start, raw)| header_of(id, start, &raw)).transpose()
}

/// The session with its live messages.
pub(crate) fn load_on(c: &Connection, id: &str) -> Result<Option<ChatSession>> {
    let Some(mut sess) = header_on(c, id)? else { return Ok(None) };
    sess.messages = messages_after_on(c, id, sess.archived_count as i64, i64::MAX)?.into_iter().map(|(_, m)| m).collect();
    Ok(Some(sess))
}

/// Messages with `after < seq <= last`, oldest first.
pub(crate) fn messages_after_on(c: &Connection, id: &str, after: i64, last: i64) -> Result<Vec<(i64, ChatRecord)>> {
    numbered(c, "SELECT seq, payload FROM chat_messages WHERE session_id=?1 AND seq>?2 AND seq<=?3 ORDER BY seq", params![id, after, last])
}

/// The session with its live messages. `Err` when the store is unavailable: never the same as a missing session.
pub(crate) fn load(root: &Path, id: &str) -> Result<Option<ChatSession>> { read(root, |c| load_on(c, id)) }

pub(crate) fn exists(root: &Path, id: &str) -> Result<bool> {
    read(root, |c| c.query_row("SELECT EXISTS (SELECT 1 FROM chat_sessions WHERE id=?1)", [id], |r| r.get(0)).map_err(sql_err))
}

/// Every session without its messages, with the number of its live ones.
pub(crate) fn headers(root: &Path) -> Result<Vec<(ChatSession, usize)>> {
    read(root, |c| {
        let mut st = c.prepare_cached(
            "SELECT s.id, s.window_start, s.payload, (SELECT count(*) FROM chat_messages m WHERE m.session_id=s.id AND (s.id<>?1 OR m.seq>=s.window_start)) \
             FROM chat_sessions s ORDER BY s.id").map_err(sql_err)?;
        let rows = st.query_map([MAIN_SESSION_ID], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))).map_err(sql_err)?;
        let mut out = vec![];
        for row in rows {
            let (id, start, raw, live) = row.map_err(sql_err)?;
            out.push((header_of(&id, start, &raw)?, usize::try_from(live).unwrap_or(0)));
        }
        Ok(out)
    })
}

/// Sessions with a reply that ends with a question (`zeno-choice`) and no word from the owner since. A report between
/// the question and its answer leaves the question open.
pub(crate) fn open_questions(root: &Path) -> Result<HashSet<String>> {
    const FENCE: &str = "```zeno-choice";
    read(root, |c| {
        let mut st = c.prepare_cached(
            "SELECT m.session_id, json_extract(m.payload, '$.content') FROM chat_sessions s JOIN chat_messages m ON m.session_id=s.id \
             WHERE m.role='assistant' AND instr(m.payload, ?1) > 0 AND m.seq > coalesce(\
             (SELECT u.seq FROM chat_messages u WHERE u.session_id=s.id AND u.role='user' ORDER BY u.seq DESC LIMIT 1), 0)").map_err(sql_err)?;
        let rows = st.query_map([FENCE], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
        let mut out = HashSet::new();
        for row in rows {
            let (id, content) = row.map_err(sql_err)?;
            let tail = content.rsplit_once(FENCE).and_then(|(_, rest)| rest.split_once("```")).map(|(_, tail)| tail);
            if tail.is_some_and(|t| t.trim().is_empty()) { out.insert(id); }
        }
        Ok(out)
    })
}

/// Stores the header of `sess` (a new session is created) and appends `new`. Messages already stored are not touched
/// and `sess.messages` is not read; for the main session `sess.archived_count` places the live window.
pub(crate) fn save_on(c: &Connection, sess: &ChatSession, new: &[ChatRecord]) -> Result<()> {
    let old: Option<String> = c.query_row("SELECT payload FROM chat_sessions WHERE id=?1", [&sess.id], |r| r.get(0)).optional().map_err(sql_err)?;
    let window_start = if sess.id == MAIN_SESSION_ID { sess.archived_count as i64 + 1 } else { 1 };
    let mut header = next_header(sess, old.as_deref())?;
    // A deleted main session begins again under the same id: a revision no earlier one had, noted as a cut, tells the
    // search index that the numbers of its messages are used again.
    let first_rev = if sess.id == MAIN_SESSION_ID { chrono::Utc::now().timestamp_millis() } else { 1 };
    if old.is_none() && first_rev > 1 { header["cut_rev"] = first_rev.into(); }
    c.execute("INSERT INTO chat_sessions(id, rev, window_start, payload) VALUES (?1, ?4, ?2, ?3) \
               ON CONFLICT(id) DO UPDATE SET rev=rev+1, window_start=excluded.window_start, payload=excluded.payload",
        params![sess.id, window_start, to_text(&header)?, first_rev]).map_err(sql_err)?;
    if new.is_empty() { return Ok(()); }
    let last = last_seq_on(c, &sess.id)?;
    let mut st = c.prepare_cached("INSERT INTO chat_messages(session_id, seq, payload) VALUES (?1, ?2, ?3)").map_err(sql_err)?;
    for (i, m) in new.iter().enumerate() { st.execute(params![sess.id, last + i as i64 + 1, to_text(m)?]).map_err(sql_err)?; }
    Ok(())
}

/// Pins or unpins the session; `false` when there is none. `pinned` is a field of the payload only, not of
/// [`ChatSession`]: a running turn saves the header it read at its start, and [`next_header`] keeps what it does not know.
pub(crate) fn set_pinned_on(c: &Connection, id: &str, pinned: bool) -> Result<bool> {
    let sql = if pinned { "UPDATE chat_sessions SET payload=json_set(payload, '$.pinned', json('true')) WHERE id=?1" }
        else { "UPDATE chat_sessions SET payload=json_remove(payload, '$.pinned') WHERE id=?1" };
    c.execute(sql, [id]).map(|n| n > 0).map_err(sql_err)
}

pub(crate) fn pinned(root: &Path) -> Result<HashSet<String>> {
    read(root, |c| {
        let mut st = c.prepare_cached("SELECT id FROM chat_sessions WHERE json_extract(payload, '$.pinned')=1").map_err(sql_err)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(sql_err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql_err)
    })
}

/// When the newest message of the main session that its thread shows was written; `None`: it has none. Reminders and
/// triage notes are stored there as well and never shown.
pub(crate) fn main_news(root: &Path) -> Result<Option<String>> {
    read(root, |c| c.query_row(
        "SELECT json_extract(payload, '$.at') FROM chat_messages WHERE session_id=?1 AND (role<>'system_event' \
         OR coalesce(json_extract(payload, '$.event_kind'), '') NOT IN ('reminder', 'triage')) ORDER BY seq DESC LIMIT 1",
        [MAIN_SESSION_ID], |r| r.get(0)).optional().map_err(sql_err))
}

/// Attachments and stored pictures of every message of the session, its history included.
pub(crate) fn files_on(c: &Connection, id: &str) -> Result<HashSet<String>> {
    Ok(messages_after_on(c, id, 0, i64::MAX)?.into_iter().flat_map(|(_, m)| {
        m.attachments.into_iter().map(|a| a.id).chain(m.images.into_iter().filter_map(|i| i.id))
    }).collect())
}

/// Deletes the session with its messages; `false` when there was none.
pub(crate) fn delete_on(c: &Connection, id: &str) -> Result<bool> {
    c.execute("DELETE FROM chat_sessions WHERE id=?1", [id]).map(|n| n > 0).map_err(sql_err)
}

/// `seq` of the newest message, 0 without one.
pub(crate) fn last_seq_on(c: &Connection, id: &str) -> Result<i64> {
    c.query_row("SELECT coalesce(max(seq), 0) FROM chat_messages WHERE session_id=?1", [id], |r| r.get(0)).map_err(sql_err)
}

/// Removes the messages from `seq` on; the caller then stores the header with [`save_on`]. Their numbers are used
/// again, so the revision is noted for the search index ([`revs_on`]).
pub(crate) fn cut_on(c: &Connection, id: &str, seq: i64) -> Result<()> {
    c.execute("DELETE FROM chat_messages WHERE session_id=?1 AND seq>=?2", params![id, seq]).map_err(sql_err)?;
    c.execute("UPDATE chat_sessions SET rev=rev+1, payload=json_set(payload, '$.cut_rev', rev+1) WHERE id=?1", [id]).map(|_| ()).map_err(sql_err)
}

/// Up to `limit` main-session messages older than `before` and than the live window, oldest first with their `seq`,
/// and whether older ones remain.
pub(crate) fn main_history(root: &Path, before: Option<i64>, limit: usize) -> Result<(Vec<(i64, ChatRecord)>, bool)> {
    read(root, |c| {
        let Some(main) = header_on(c, MAIN_SESSION_ID)? else { return Ok((vec![], false)) };
        let live = main.archived_count as i64 + 1;
        let mut page = numbered(c, "SELECT seq, payload FROM chat_messages WHERE session_id=?1 AND seq<?2 ORDER BY seq DESC LIMIT ?3",
            params![MAIN_SESSION_ID, before.map_or(live, |b| b.min(live)), limit as i64 + 1])?;
        let more = page.len() > limit;
        page.truncate(limit);
        page.reverse();
        Ok((page, more))
    })
}

/// `(id, rev, last seq, rev of the last cut or 0)` of every session: what an index needs to see that something changed.
pub(crate) fn revs_on(c: &Connection) -> Result<Vec<(String, i64, i64, i64)>> {
    let mut st = c.prepare_cached("SELECT s.id, s.rev, (SELECT coalesce(max(m.seq), 0) FROM chat_messages m WHERE m.session_id=s.id), \
        coalesce(json_extract(s.payload, '$.cut_rev'), 0) FROM chat_sessions s").map_err(sql_err)?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))).map_err(sql_err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql_err)
}

/// The session's domain and its `user` messages (main: history included), oldest first. `last` limits them to the
/// newest ones holding that many different texts; messages of one time are never split.
fn user_turns_on(c: &Connection, id: &str, last: Option<usize>) -> Result<Option<(String, Vec<ChatRecord>)>> {
    let Some(head) = header_on(c, id)? else { return Ok(None) };
    let mut st = c.prepare_cached("SELECT payload FROM chat_messages WHERE session_id=?1 AND role='user' ORDER BY seq DESC").map_err(sql_err)?;
    let mut rows = st.query([id]).map_err(sql_err)?;
    let (mut out, mut texts): (Vec<ChatRecord>, HashSet<String>) = (vec![], HashSet::new());
    while let Some(row) = rows.next().map_err(sql_err)? {
        let rec: ChatRecord = from_text(&row.get::<_, String>(0).map_err(sql_err)?)?;
        if last.is_some_and(|n| texts.len() >= n) && out.last().is_none_or(|m| m.at != rec.at) { break; }
        if !rec.content.trim().is_empty() { texts.insert(rec.content.trim().to_string()); }
        out.push(rec);
    }
    out.reverse();
    Ok(Some((head.domain, out)))
}

/// [`user_turns_on`] of one session; `None` when it is not stored.
pub(crate) fn user_turns(root: &Path, id: &str, last: Option<usize>) -> Result<Option<(String, Vec<ChatRecord>)>> {
    read(root, |c| user_turns_on(c, id, last))
}

/// `(id, domain, user messages)` of every session.
pub(crate) fn all_user_turns(root: &Path) -> Result<Vec<(String, String, Vec<ChatRecord>)>> {
    read(root, |c| {
        let mut out = vec![];
        for id in chat_ids(c)? {
            if let Some((domain, turns)) = user_turns_on(c, &id, None)? { out.push((id, domain, turns)); }
        }
        Ok(out)
    })
}

/// The session's domain and whether a live `user` message came through `channel`; `None` when it is not stored.
pub(crate) fn domain_and_channel(root: &Path, id: &str, channel: &str) -> Result<Option<(String, bool)>> {
    read(root, |c| {
        let Some(head) = header_on(c, id)? else { return Ok(None) };
        let found = c.query_row(
            "SELECT EXISTS (SELECT 1 FROM chat_messages WHERE session_id=?1 AND seq>?2 AND role='user' AND json_extract(payload, '$.channel')=?3)",
            params![id, head.archived_count as i64, channel], |r| r.get(0)).map_err(sql_err)?;
        Ok(Some((head.domain, found)))
    })
}

/// Fixtures: replaces the whole session. Messages before `archived_count` + 1 become main-session history.
#[cfg(test)]
pub(crate) fn replace(root: &Path, sess: &ChatSession) {
    let messages = sess.messages.iter().map(|m| serde_json::to_value(m).unwrap()).collect();
    let chat = super::RawChat { id: sess.id.clone(), header: header_json(sess).unwrap(), window_start: sess.archived_count as i64 + 1, messages };
    super::write(root, |c| super::put_chat(c, &chat)).unwrap();
}

#[cfg(test)]
mod tests {
    use super::super::{RawChat, get_chat, put_chat, write};
    use super::*;
    use serde_json::json;

    fn rec(role: &str, content: &str) -> ChatRecord { ChatRecord { role: role.into(), content: content.into(), at: "2026-12-08T10:00:00+08:00".into(), ..Default::default() } }

    #[test]
    fn a_save_appends_and_keeps_unknown_fields_of_header_and_messages() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let raw = RawChat {
            id: "s_0001".into(), window_start: 1,
            header: json!({"id": "s_0001", "domain": "work", "title": "t", "created_at": "", "updated_at": "", "native_provider": "agy", "archived_count": 7, "later": {"x": 1}}),
            messages: vec![json!({"role": "user", "content": "一", "at": "", "proposal_ids": ["p_1"], "later": true})],
        };
        write(r, |c| put_chat(c, &raw)).unwrap();
        let rev = || read(r, revs_on).unwrap()[0].clone();
        assert_eq!(rev(), ("s_0001".to_string(), 1, 1, 0));
        write(r, |c| {
            let mut sess = load_on(c, "s_0001")?.unwrap();
            assert_eq!((sess.messages.len(), sess.archived_count), (1, 0), "history is the main session's only");
            (sess.title, sess.native_provider) = ("新".into(), None);
            save_on(c, &sess, &[rec("assistant", "二"), rec("user", "三")])
        }).unwrap();
        assert_eq!(rev(), ("s_0001".to_string(), 2, 3, 0));
        let got = read(r, |c| get_chat(c, "s_0001")).unwrap().unwrap();
        assert_eq!((&got.header["title"], &got.header["later"], got.header.get("native_provider"), got.header.get("archived_count")), (&json!("新"), &json!({"x": 1}), None, None));
        assert_eq!((&got.messages[0]["later"], &got.messages[0]["proposal_ids"], &got.messages[2]["content"]), (&json!(true), &json!(["p_1"]), &json!("三")));
        assert_eq!(headers(r).unwrap()[0].1, 3);
        write(r, |c| { cut_on(c, "s_0001", 2)?; let sess = header_on(c, "s_0001")?.unwrap(); save_on(c, &sess, &[]) }).unwrap();
        assert_eq!((rev(), load(r, "s_0001").unwrap().unwrap().messages.len()), (("s_0001".to_string(), 4, 1, 3), 1), "the cut stays noted");
        assert!(exists(r, "s_0001").unwrap() && write(r, |c| delete_on(c, "s_0001")).unwrap() && !exists(r, "s_0001").unwrap());
    }

    #[test]
    fn a_question_is_open_until_the_owner_writes_again() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        const ASK: &str = "选一个\n```zeno-choice\n{\"options\": []}\n```\n";
        let put = |id: &str, messages: Vec<ChatRecord>| replace(r, &ChatSession { id: id.into(), domain: "all".into(), messages, ..Default::default() });
        put("s_open", vec![rec("user", "一"), rec("assistant", ASK)]);
        put("s_report", vec![rec("user", "一"), rec("assistant", ASK), rec("subagent_report", "r"), rec("assistant", "完成")]);
        put("s_answered", vec![rec("user", "一"), rec("assistant", ASK), rec("user", "1"), rec("assistant", "好")]);
        put("s_quoted", vec![rec("user", "一"), rec("assistant", &format!("{ASK}上面是格式示例"))]);
        put("s_plain", vec![rec("user", "一"), rec("assistant", "答")]);
        let mut open: Vec<_> = open_questions(r).unwrap().into_iter().collect();
        open.sort();
        assert_eq!(open, ["s_open", "s_report"]);
    }

    #[test]
    fn recent_user_turns_stop_at_enough_different_texts() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let at = |content: &str, at: &str| ChatRecord { at: at.into(), ..rec("user", content) };
        let messages = vec![at("一", "1"), at("二", "2"), rec("assistant", "答"), at("三", "3"), at("三补", "3"), at("四", "4"), at("四", "5")];
        replace(r, &ChatSession { id: MAIN_SESSION_ID.into(), domain: "all".into(), archived_count: 4, messages, ..Default::default() });
        let texts = |last| user_turns(r, MAIN_SESSION_ID, last).unwrap().unwrap().1.into_iter().map(|m| m.content).collect::<Vec<_>>();
        assert_eq!(texts(Some(1)), ["四"]);
        assert_eq!(texts(Some(2)), ["三", "三补", "四", "四"], "messages of one time stay together");
        assert_eq!(texts(None).len(), 6, "history included");
        assert_eq!(load(r, MAIN_SESSION_ID).unwrap().unwrap().messages.len(), 3);
        assert!(user_turns(r, "s_none", None).unwrap().is_none());
    }
}
