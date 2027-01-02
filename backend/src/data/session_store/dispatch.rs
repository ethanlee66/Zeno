//! Child topics and dispatch records of Ask Zeno: one row each, no history of their own. What they mean and who changes
//! them is in `crate::work::dispatch_records`; every function here runs inside the caller's transaction.
use super::{from_text, sql_err, to_text};
use crate::{base::util::Result, data::records::dispatch::{Child, Dispatch, Target}};
use rusqlite::{Connection, OptionalExtension, Params, params};
use serde::de::DeserializeOwned;

fn list<T: DeserializeOwned>(c: &Connection, sql: &str, params: impl Params) -> Result<Vec<T>> {
    let mut st = c.prepare_cached(sql).map_err(sql_err)?;
    let rows = st.query_map(params, |r| r.get::<_, String>(0)).map_err(sql_err)?;
    rows.map(|r| from_text(&r.map_err(sql_err)?)).collect()
}

fn one<T: DeserializeOwned>(c: &Connection, sql: &str, params: impl Params) -> Result<Option<T>> {
    let raw: Option<String> = c.prepare_cached(sql).map_err(sql_err)?.query_row(params, |r| r.get(0)).optional().map_err(sql_err)?;
    raw.map(|raw| from_text(&raw)).transpose()
}

/// Every child topic, oldest first.
pub(crate) fn children_on(c: &Connection) -> Result<Vec<Child>> { list(c, "SELECT payload FROM chat_children ORDER BY id", []) }
pub(crate) fn child_on(c: &Connection, id: &str) -> Result<Option<Child>> { one(c, "SELECT payload FROM chat_children WHERE id=?1", [id]) }
/// The one child topic that shows `target`.
pub(crate) fn child_of_on(c: &Connection, target: &Target) -> Result<Option<Child>> {
    one(c, "SELECT payload FROM chat_children WHERE domain=?1 AND todo_id IS ?2 AND proposal_id IS ?3 ORDER BY id LIMIT 1",
        params![target.domain, target.todo_id, target.proposal_id])
}
pub(crate) fn put_child_on(c: &Connection, child: &Child) -> Result<()> { super::raw::put_row(c, "chat_children", &child.id, &to_text(child)?) }

/// Which dispatch records to read.
#[derive(Clone, Copy)]
pub(crate) enum Records<'a> {
    #[cfg(test)]
    All,
    /// Something still happens to them (`State::ended` is false).
    Open,
    /// Their topic was not told yet; open ones are among them.
    Unreported,
    Reported,
    OfChild(&'a str),
    /// What one chat turn sent off: chat session and run id.
    Batch(&'a str, &'a str),
    /// Those a session (by proposal id) worked on.
    OfSession(&'a str),
    LastOfEachChild,
    /// The steps of the crew this chat session leads.
    OfCrew(&'a str),
    /// Those of one job.
    OfJob(&'a str),
}

/// The records asked for, oldest first.
pub(crate) fn records_on(c: &Connection, which: Records) -> Result<Vec<Dispatch>> {
    let q = |cond: &str| format!("SELECT payload FROM dispatches WHERE {cond} ORDER BY id");
    match which {
        #[cfg(test)]
        Records::All => list(c, &q("1"), []),
        Records::Open => list(c, &q("state IN ('waiting', 'queued', 'sending', 'running')"), []),
        Records::Unreported => list(c, &q("reported=0"), []),
        Records::Reported => list(c, &q("reported=1"), []),
        Records::OfChild(id) => list(c, &q("child_id=?1"), [id]),
        Records::Batch(chat, run) => list(c, &q("chat_session=?1 AND run_id=?2"), [chat, run]),
        Records::OfSession(pid) => list(c, &q("proposal_id=?1"), [pid]),
        Records::LastOfEachChild => list(c, &q("id IN (SELECT max(id) FROM dispatches GROUP BY child_id)"), []),
        Records::OfCrew(chat) => list(c, &q("chat_session=?1 AND json_extract(payload, '$.crew') IS NOT NULL"), [chat]),
        Records::OfJob(id) => list(c, &q("json_extract(payload, '$.crew.job_id')=?1"), [id]),
    }
}

pub(crate) fn record_on(c: &Connection, id: &str) -> Result<Option<Dispatch>> { one(c, "SELECT payload FROM dispatches WHERE id=?1", [id]) }
pub(crate) fn put_record_on(c: &Connection, d: &Dispatch) -> Result<()> { super::raw::put_row(c, "dispatches", &d.id, &to_text(d)?) }
pub(crate) fn delete_record_on(c: &Connection, id: &str) -> Result<()> { c.execute("DELETE FROM dispatches WHERE id=?1", [id]).map(|_| ()).map_err(sql_err) }

/// The number after the highest one of the batch.
pub(crate) fn next_index_on(c: &Connection, chat: &str, run: &str) -> Result<usize> {
    let last: i64 = c.query_row("SELECT coalesce(max(json_extract(payload, '$.index')), 0) FROM dispatches WHERE chat_session=?1 AND run_id=?2", [chat, run], |r| r.get(0)).map_err(sql_err)?;
    Ok(usize::try_from(last).unwrap_or(0) + 1)
}
