//! Conversation storage (`state/zeno.db`, design `docs/design/session-store-sqlite.md`): Ask Zeno chats, the work they
//! dispatched, and task (runner) sessions. Unlike `search.db` this is source data. Several processes write it, so:
//! - every write runs in one short [`write`] transaction (`BEGIN IMMEDIATE`) that only touches the database: no model
//!   call, no file or process work, and never another [`write`] inside it;
//! - a stored row is changed by reading and writing it in the same transaction, never from a copy read before it;
//! - only this module and its children contain SQL for these tables.
//!
//! The first process that opens the database creates it and moves the old session files in ([`import`]), under
//! `state/locks/zeno-db.lock`. While that has not succeeded every call fails: an empty list would hide the owner's chats.
use crate::base::{platform, util::{Lock, Result}};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub mod chat;
pub(crate) mod dispatch;
pub mod export;
pub(crate) mod images;
pub mod import;
pub mod raw;
pub mod runner;

pub const DB_FILE: &str = "state/zeno.db";
const DB_LOCK: &str = "state/locks/zeno-db.lock";
/// `PRAGMA user_version` of a database this build can use. A newer one is refused, never downgraded.
/// 2 added `chat_children` and `dispatches`: opening an older one creates what is missing.
const VERSION: i64 = 2;
/// First SQLite release without the WAL-reset corruption bug (several connections writing / checkpointing at once).
#[cfg(test)]
const MIN_SQLITE: i32 = 3_051_003;
/// Writes take milliseconds, so this long a wait means trouble; giving up earlier would lose a finished reply.
const BUSY: Duration = Duration::from_secs(30);
/// Another process may be importing: longer than any import takes, checking old workers included.
const OPEN_LOCK_SECS: f64 = 120.0;
const FAILED_OPEN_RETRY: Duration = Duration::from_secs(60);
const MAX_ROOTS: usize = 16;
const MAX_IDLE: usize = 8;

/// `payload` holds the whole JSON object; what queries filter on is a generated column of it, so the two cannot differ.
/// Order inside a session is `seq` alone (messages of one turn share their time).
const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS chat_sessions (
  id TEXT PRIMARY KEY,
  rev INTEGER NOT NULL DEFAULT 1,
  window_start INTEGER NOT NULL DEFAULT 1,
  payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS chat_messages (
  id INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  payload TEXT NOT NULL,
  role TEXT GENERATED ALWAYS AS (json_extract(payload, '$.role')) VIRTUAL,
  UNIQUE (session_id, seq));
CREATE TABLE IF NOT EXISTS runner_sessions (
  session_id TEXT PRIMARY KEY,
  rev INTEGER NOT NULL DEFAULT 1,
  payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS runner_messages (
  id INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES runner_sessions(session_id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  payload TEXT NOT NULL,
  role TEXT GENERATED ALWAYS AS (json_extract(payload, '$.role')) VIRTUAL,
  UNIQUE (session_id, seq));
CREATE TABLE IF NOT EXISTS runner_events (
  id INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES runner_sessions(session_id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  payload TEXT NOT NULL,
  kind TEXT GENERATED ALWAYS AS (json_extract(payload, '$.kind')) VIRTUAL,
  UNIQUE (session_id, seq));
CREATE TABLE IF NOT EXISTS chat_children (
  id TEXT PRIMARY KEY,
  payload TEXT NOT NULL,
  domain TEXT GENERATED ALWAYS AS (json_extract(payload, '$.target.domain')) VIRTUAL,
  todo_id TEXT GENERATED ALWAYS AS (json_extract(payload, '$.target.todo_id')) VIRTUAL,
  proposal_id TEXT GENERATED ALWAYS AS (json_extract(payload, '$.target.proposal_id')) VIRTUAL);
CREATE TABLE IF NOT EXISTS dispatches (
  id TEXT PRIMARY KEY,
  payload TEXT NOT NULL,
  child_id TEXT GENERATED ALWAYS AS (json_extract(payload, '$.child_id')) VIRTUAL,
  chat_session TEXT GENERATED ALWAYS AS (json_extract(payload, '$.chat_session')) VIRTUAL,
  run_id TEXT GENERATED ALWAYS AS (json_extract(payload, '$.run_id')) VIRTUAL,
  proposal_id TEXT GENERATED ALWAYS AS (json_extract(payload, '$.proposal_id')) VIRTUAL,
  state TEXT GENERATED ALWAYS AS (json_extract(payload, '$.state')) VIRTUAL,
  reported INTEGER GENERATED ALWAYS AS (coalesce(json_extract(payload, '$.reported'), 0)) VIRTUAL);
CREATE INDEX IF NOT EXISTS dispatches_child ON dispatches(child_id, id);
CREATE INDEX IF NOT EXISTS dispatches_batch ON dispatches(chat_session, run_id);
CREATE INDEX IF NOT EXISTS dispatches_session ON dispatches(proposal_id);
CREATE INDEX IF NOT EXISTS dispatches_state ON dispatches(state);
CREATE INDEX IF NOT EXISTS dispatches_unreported ON dispatches(reported);
CREATE TABLE IF NOT EXISTS imports (
  source TEXT NOT NULL,
  sha256 TEXT NOT NULL,
  imported_at TEXT NOT NULL,
  PRIMARY KEY (source, sha256));";

pub fn db_path(root: &Path) -> PathBuf { root.join(DB_FILE) }

pub(crate) fn sql_err(e: rusqlite::Error) -> String { format!("会话数据库错误（{DB_FILE}）：{e}") }

/// How a connection syncs: `Full` for what must survive a power cut (messages, session state), `Fast` for runner events
/// (a power cut may cost the last few, never the file).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind { Full, Fast }

struct RootPool { inode: Option<(u64, u64)>, idle: HashMap<Kind, Vec<Connection>> }

static POOL: LazyLock<Mutex<HashMap<PathBuf, RootPool>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Failed opens, so that a page polling every few seconds does not repeat a failing import each time.
static FAILED: LazyLock<Mutex<HashMap<PathBuf, (Instant, String)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn connect(path: &Path, kind: Kind) -> Result<Connection> {
    let conn = Connection::open(path).map_err(sql_err)?;
    conn.busy_timeout(BUSY).map_err(sql_err)?;
    let sync = if kind == Kind::Full { "FULL" } else { "NORMAL" };
    conn.execute_batch(&format!("PRAGMA synchronous={sync}; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY;")).map_err(sql_err)?;
    Ok(conn)
}

fn user_version(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(sql_err)
}

fn check_version(v: i64) -> Result<()> {
    if v > VERSION { return Err(format!("{DB_FILE} 由更新版本的 Zeno 写入（结构版本 {v}），请升级 Zeno")); }
    Ok(())
}

fn inode(path: &Path) -> Option<(u64, u64)> { fs::metadata(path).ok().map(|m| platform::file_inode_key(&m)) }

/// Creates or upgrades the database and moves old session files in. Only this creates the file.
fn prepare(root: &Path) -> Result<()> {
    let path = db_path(root);
    let _lock = Lock::wait(&root.join(DB_LOCK), OPEN_LOCK_SECS)?.ok_or("会话数据正在由另一个 Zeno 进程升级，请稍后重试")?;
    // Private from its first byte: SQLite gives its -wal and -shm the mode of the database.
    let file = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(|e| format!("open {DB_FILE}: {e}"))?;
    platform::set_file_private(&file).map_err(|e| format!("chmod {DB_FILE}: {e}"))?;
    drop(file);
    let mut conn = connect(&path, Kind::Full)?;
    conn.execute_batch("PRAGMA journal_mode=WAL;").map_err(sql_err)?;
    let version = user_version(&conn)?;
    check_version(version)?;
    // Old files next to a current database: written by a process of the version before that outlived the upgrade, or
    // left by a crash before the clean-up.
    let mut stored = import::Sources::default();
    if version < VERSION || import::pending(root) {
        import::stop_old_workers(root, &conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_err)?;
        tx.execute_batch(SCHEMA).map_err(sql_err)?;
        stored = import::import_files(root, &tx)?;
        tx.execute_batch(&format!("PRAGMA user_version={VERSION};")).map_err(sql_err)?;
        tx.commit().map_err(sql_err)?;
    }
    import::finish(root, &conn, &stored);
    Ok(())
}

fn failed(root: &Path) -> Option<String> {
    let map = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    map.get(root).filter(|(at, _)| at.elapsed() < FAILED_OPEN_RETRY).map(|(_, e)| e.clone())
}

fn try_prepare(root: &Path) -> Result<()> {
    if let Some(e) = failed(root) { return Err(e); }
    let res = prepare(root);
    let mut map = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    match &res {
        Ok(()) => { map.remove(root); }
        Err(e) => {
            crate::base::events::log_error(root, &format!("session store not available: {}", crate::base::events::redact(e, 300)));
            map.insert(root.to_path_buf(), (Instant::now(), e.clone()));
        }
    }
    res
}

/// `zeno-server` start: like the first use, and also takes in session files that appeared after the import.
pub fn open_at_start(root: &Path) -> Result<()> { try_prepare(root) }

fn open(root: &Path, kind: Kind) -> Result<Connection> {
    let path = db_path(root);
    if path.is_file() {
        let conn = connect(&path, kind)?;
        let version = user_version(&conn)?;
        check_version(version)?;
        if version == VERSION { return Ok(conn); }
    }
    try_prepare(root)?;
    connect(&path, kind)
}

fn checkout(root: &Path, kind: Kind) -> Result<Connection> {
    let cur = inode(&db_path(root));
    {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = pool.get_mut(root) {
            if cur.is_none() || p.inode != cur { pool.remove(root); }
            else if let Some(c) = p.idle.get_mut(&kind).and_then(Vec::pop) { return Ok(c); }
        }
    }
    open(root, kind)
}

fn checkin(root: &Path, kind: Kind, conn: Connection) {
    let cur = inode(&db_path(root));
    if cur.is_none() { return; }
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    if pool.len() >= MAX_ROOTS && !pool.contains_key(root) { pool.clear(); }
    let p = pool.entry(root.to_path_buf()).or_insert_with(|| RootPool { inode: cur, idle: HashMap::new() });
    if p.inode != cur { return; }
    let idle = p.idle.entry(kind).or_default();
    if idle.len() < MAX_IDLE { idle.push(conn); }
}

/// Runs `f` on a consistent snapshot. Without a database and without old files nothing is created: `f` sees empty tables.
pub(crate) fn read<T>(root: &Path, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    if !db_path(root).is_file() && !import::pending(root) {
        let conn = Connection::open_in_memory().map_err(sql_err)?;
        conn.execute_batch(SCHEMA).map_err(sql_err)?;
        return f(&conn);
    }
    let mut conn = checkout(root, Kind::Full)?;
    let res = {
        let tx = conn.transaction().map_err(sql_err)?;
        f(&tx)
    };
    checkin(root, Kind::Full, conn);
    res
}

fn write_kind<T>(root: &Path, kind: Kind, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    fs::create_dir_all(root.join("state")).map_err(|e| format!("create state dir: {e}"))?;
    let mut conn = checkout(root, kind)?;
    let res = (|| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_err)?;
        let out = f(&tx)?;
        tx.commit().map_err(sql_err)?;
        Ok(out)
    })();
    checkin(root, kind, conn);
    res
}

/// One transaction that holds the write lock from its start; an error rolls everything back. See the module rules.
pub(crate) fn write<T>(root: &Path, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> { write_kind(root, Kind::Full, f) }

/// [`write`] for runner events only: not synced to disk on every commit.
pub(crate) fn write_events<T>(root: &Path, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> { write_kind(root, Kind::Fast, f) }

pub(crate) fn to_text<T: serde::Serialize>(v: &T) -> Result<String> { serde_json::to_string(v).map_err(|e| e.to_string()) }

pub(crate) fn from_text<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T> {
    serde_json::from_str(raw).map_err(|e| format!("会话数据库中的记录无法解析：{e}"))
}

/// Raw row access shared by the import, the export, workspace merges and test fixtures. `payload` values are stored as
/// given: fields this build does not know survive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawChat {
    pub id: String,
    /// The session without `messages`.
    pub header: Value,
    /// First message (1-based `seq`) of the live window; earlier ones are main-session history.
    pub window_start: i64,
    /// `seq` = position + 1 on a [`put_chat`].
    pub messages: Vec<Value>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawRunner { pub session_id: String, pub meta: Value, pub messages: Vec<Value>, pub events: Vec<Value> }

fn payloads(conn: &Connection, sql: &str, id: &str) -> Result<Vec<Value>> {
    let mut st = conn.prepare_cached(sql).map_err(sql_err)?;
    let rows = st.query_map([id], |r| r.get::<_, String>(0)).map_err(sql_err)?;
    rows.map(|r| from_text(&r.map_err(sql_err)?)).collect()
}

fn insert_rows(conn: &Connection, sql: &str, id: &str, rows: &[Value], seq: impl Fn(usize, &Value) -> i64) -> Result<()> {
    let mut st = conn.prepare_cached(sql).map_err(sql_err)?;
    for (i, row) in rows.iter().enumerate() { st.execute(params![id, seq(i, row), to_text(row)?]).map_err(sql_err)?; }
    Ok(())
}

/// The `rev` a replaced (or new) session gets, so a watcher of the old one still sees a change.
fn next_rev(conn: &Connection, sql: &str, id: &str) -> Result<i64> {
    let rev: Option<i64> = conn.query_row(sql, [id], |r| r.get(0)).optional().map_err(sql_err)?;
    Ok(rev.unwrap_or(0) + 1)
}

/// Replaces the whole session.
pub fn put_chat(conn: &Connection, chat: &RawChat) -> Result<()> {
    let rev = next_rev(conn, "SELECT rev FROM chat_sessions WHERE id=?1", &chat.id)?;
    conn.execute("DELETE FROM chat_sessions WHERE id=?1", [&chat.id]).map_err(sql_err)?;
    conn.execute("INSERT INTO chat_sessions(id, rev, window_start, payload) VALUES (?1, ?2, ?3, ?4)",
        params![chat.id, rev, chat.window_start.max(1), to_text(&chat.header)?]).map_err(sql_err)?;
    insert_rows(conn, "INSERT INTO chat_messages(session_id, seq, payload) VALUES (?1, ?2, ?3)", &chat.id, &chat.messages, |i, _| i as i64 + 1)
}

pub fn get_chat(conn: &Connection, id: &str) -> Result<Option<RawChat>> {
    let row = conn.query_row("SELECT window_start, payload FROM chat_sessions WHERE id=?1", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).optional().map_err(sql_err)?;
    let Some((window_start, header)) = row else { return Ok(None) };
    let messages = payloads(conn, "SELECT payload FROM chat_messages WHERE session_id=?1 ORDER BY seq", id)?;
    Ok(Some(RawChat { id: id.into(), header: from_text(&header)?, window_start, messages }))
}

/// Replaces the whole session. Every event needs its own `seq`.
pub fn put_runner(conn: &Connection, s: &RawRunner) -> Result<()> {
    let rev = next_rev(conn, "SELECT rev FROM runner_sessions WHERE session_id=?1", &s.session_id)?;
    conn.execute("DELETE FROM runner_sessions WHERE session_id=?1", [&s.session_id]).map_err(sql_err)?;
    conn.execute("INSERT INTO runner_sessions(session_id, rev, payload) VALUES (?1, ?2, ?3)", params![s.session_id, rev, to_text(&s.meta)?]).map_err(sql_err)?;
    insert_rows(conn, "INSERT INTO runner_messages(session_id, seq, payload) VALUES (?1, ?2, ?3)", &s.session_id, &s.messages, |i, _| i as i64 + 1)?;
    insert_rows(conn, "INSERT INTO runner_events(session_id, seq, payload) VALUES (?1, ?2, ?3)", &s.session_id, &s.events, |i, e| e["seq"].as_i64().unwrap_or(i as i64 + 1))
}

pub fn get_runner(conn: &Connection, id: &str) -> Result<Option<RawRunner>> {
    let meta: Option<String> = conn.query_row("SELECT payload FROM runner_sessions WHERE session_id=?1", [id], |r| r.get(0)).optional().map_err(sql_err)?;
    let Some(meta) = meta else { return Ok(None) };
    Ok(Some(RawRunner {
        session_id: id.into(), meta: from_text(&meta)?,
        messages: payloads(conn, "SELECT payload FROM runner_messages WHERE session_id=?1 ORDER BY seq", id)?,
        events: payloads(conn, "SELECT payload FROM runner_events WHERE session_id=?1 ORDER BY seq", id)?,
    }))
}

fn ids(conn: &Connection, sql: &str) -> Result<Vec<String>> {
    let mut st = conn.prepare_cached(sql).map_err(sql_err)?;
    let rows = st.query_map([], |r| r.get(0)).map_err(sql_err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql_err)
}
pub fn chat_ids(conn: &Connection) -> Result<Vec<String>> { ids(conn, "SELECT id FROM chat_sessions ORDER BY id") }
pub fn runner_ids(conn: &Connection) -> Result<Vec<String>> { ids(conn, "SELECT session_id FROM runner_sessions ORDER BY session_id") }

/// Fixtures: a chat given as the JSON of the old session file (`messages` inside; missing header fields get defaults).
#[cfg(test)]
pub(crate) fn seed_chat(root: &Path, doc: Value) {
    let mut header = doc;
    let messages = header.as_object_mut().unwrap().shift_remove("messages").and_then(|m| m.as_array().cloned()).unwrap_or_default();
    let id = crate::base::util::s(&header["id"]);
    assert!(!id.is_empty(), "seed_chat needs an id");
    for (k, v) in [("domain", "all"), ("title", ""), ("created_at", ""), ("updated_at", "")] {
        if header[k].is_null() { header[k] = v.into(); }
    }
    let messages = messages.into_iter().map(|mut m| { for k in ["role", "content", "at"] { if m[k].is_null() { m[k] = "".into(); } } m }).collect();
    write(root, |c| put_chat(c, &RawChat { id, header, window_start: 1, messages })).unwrap();
}

/// Fixtures: a row of one of [`raw::ROW_TABLES`], given as its JSON (with an `id`).
#[cfg(test)]
pub(crate) fn seed_row(root: &Path, table: &str, doc: Value) {
    write(root, |c| raw::put_row(c, table, doc["id"].as_str().unwrap(), &doc.to_string())).unwrap();
}

/// Fixtures: a runner session from its `meta`, messages and events (events without `seq` are numbered from 1).
#[cfg(test)]
pub(crate) fn seed_runner(root: &Path, session_id: &str, meta: Value, messages: Vec<Value>, mut events: Vec<Value>) {
    for (i, e) in events.iter_mut().enumerate() { if e["seq"].is_null() { e["seq"] = (i + 1).into(); } }
    let mut meta = meta;
    if meta["session_id"].is_null() { meta["session_id"] = session_id.into(); }
    write(root, |c| put_runner(c, &RawRunner { session_id: session_id.into(), meta, messages, events })).unwrap();
}

#[cfg(test)]
mod tests;
