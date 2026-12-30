//! Row access for code that goes over every session without knowing its fields: workspace merges and the todo id
//! migration. Like the rest of this module it fails when the database cannot be read, so a caller looking for
//! references never takes "unreadable" for "none".
use super::{from_text, sql_err};
use crate::base::util::Result;
use rusqlite::{Connection, params};
use serde_json::Value;

fn objects(conn: &Connection, sql: &str) -> Result<Vec<(String, Value)>> {
    let mut st = conn.prepare_cached(sql).map_err(sql_err)?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
    let mut out = vec![];
    for row in rows {
        let (id, raw) = row.map_err(sql_err)?;
        out.push((id, from_text(&raw)?));
    }
    Ok(out)
}

/// `(id, session without its messages)` of every chat.
pub fn chat_headers(conn: &Connection) -> Result<Vec<(String, Value)>> { objects(conn, "SELECT id, payload FROM chat_sessions ORDER BY id") }

/// `(session id, meta)` of every task session.
pub fn runner_metas(conn: &Connection) -> Result<Vec<(String, Value)>> { objects(conn, "SELECT session_id, payload FROM runner_sessions ORDER BY session_id") }

/// Tables of single rows (`id`, `payload`): child topics and dispatch records.
pub const ROW_TABLES: [&str; 2] = ["chat_children", "dispatches"];

/// `(id, payload)` of every row of one of [`ROW_TABLES`].
pub fn rows(conn: &Connection, table: &str) -> Result<Vec<(String, Value)>> { objects(conn, &format!("SELECT id, payload FROM {table} ORDER BY id")) }

/// Stores a row of one of [`ROW_TABLES`], replacing the one with this id.
pub fn put_row(conn: &Connection, table: &str, id: &str, payload: &str) -> Result<()> {
    let sql = format!("INSERT INTO {table}(id, payload) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload");
    conn.prepare_cached(&sql).map_err(sql_err)?.execute(params![id, payload]).map(|_| ()).map_err(sql_err)
}

/// Calls `f` with the JSON text of every stored session, message, event, child topic and dispatch record.
pub fn each_text(conn: &Connection, mut f: impl FnMut(&str)) -> Result<()> {
    for table in ["chat_sessions", "chat_messages", "runner_sessions", "runner_messages", "runner_events"].into_iter().chain(ROW_TABLES) {
        let mut st = conn.prepare(&format!("SELECT payload FROM {table}")).map_err(sql_err)?;
        let mut rows = st.query([]).map_err(sql_err)?;
        while let Some(row) = rows.next().map_err(sql_err)? { f(&row.get::<_, String>(0).map_err(sql_err)?); }
    }
    Ok(())
}
