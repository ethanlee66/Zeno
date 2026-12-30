//! One-time move of the old session files into the database (design §6): `state/chat_sessions/<id>.json`, the monthly
//! main-session archives `state/chat/main-YYYY-MM.jsonl` and `state/runner_sessions/<id>/{meta.json,messages.jsonl,
//! events.jsonl}`. Rows are taken as raw JSON, so fields this build does not know survive. `turns/` stays a directory.
//!
//! Every file is recorded in `imports` with the hash of its bytes. A recorded file is never taken in again (it is a
//! leftover of a crash before the clean-up, and its session may have been deleted since); any other file next to a
//! current database was written by a process of the version before, and only what the database lacks is added.
//! Errors name files and line numbers, never their content.
use super::{Kind, RawChat, RawRunner, connect, db_path, get_chat, get_runner, put_chat, put_runner, sql_err};
use crate::{
    base::{events, platform, util::{self, Result, s}},
    data::records::{chat::{ChatRecord, ChatSession, MAIN_SESSION_ID}, runner::ManagedSessionMeta},
};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const CHATS: &str = "state/chat_sessions";
pub(super) const MAIN_ARCHIVE: &str = "state/chat";
pub(super) const RUNNERS: &str = "state/runner_sessions";
pub(super) const RUNNER_FILES: [&str; 3] = ["meta.json", "messages.jsonl", "events.jsonl"];
/// Records of a task runner that no longer exists: nothing reads them.
const DEAD_DIR: &str = "state/sessions/todos";
/// How long a task of the version before gets to stop.
const OLD_WORKER_WAIT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(30) };

/// Hashes of the recorded files, by relative path.
type Known = HashMap<String, HashSet<String>>;

fn fail(rel: &str, why: impl std::fmt::Display) -> String { format!("数据升级失败：{rel}：{why}") }
fn name(p: &Path) -> &str { p.file_name().and_then(|n| n.to_str()).unwrap_or("") }
fn is_chat(name: &str) -> bool { !name.starts_with('.') && name.len() > 5 && name.ends_with(".json") }
fn is_archive(name: &str) -> bool { name.starts_with("main-") && name.ends_with(".jsonl") }
/// An empty file counts as absent, as it always did for chats.
fn filled(p: &Path) -> bool { fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0) }

/// Whether old session files are there to be taken in. Asked on every read as long as there is no database.
pub fn pending(root: &Path) -> bool {
    let any = |dir: &str, hit: &dyn Fn(&Path) -> bool| match fs::read_dir(root.join(dir)) {
        Ok(rd) => rd.flatten().any(|e| hit(&e.path())),
        // A folder that cannot be read is not an empty one: the import then fails with the reason.
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    any(CHATS, &|p| is_chat(name(p)) && filled(p))
        || any(MAIN_ARCHIVE, &|p| is_archive(name(p)) && filled(p))
        || any(RUNNERS, &|p| RUNNER_FILES.iter().any(|f| filled(&p.join(f))))
}

/// Sorted entries of a folder below the root; none when it does not exist.
fn entries(root: &Path, dir: &str) -> Result<Vec<PathBuf>> {
    let rd = match fs::read_dir(root.join(dir)) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(fail(dir, e)),
    };
    let mut out = vec![];
    for e in rd { out.push(e.map_err(|e| fail(dir, e))?.path()); }
    out.sort();
    Ok(out)
}

/// The old files that hold something, by relative path: archives oldest month first, runner files per session.
struct Found { chats: Vec<String>, archives: Vec<String>, runners: Vec<(String, Vec<String>)> }

impl Found {
    fn all(&self) -> impl Iterator<Item = &String> { self.chats.iter().chain(&self.archives).chain(self.runners.iter().flat_map(|(_, f)| f)) }
}

fn find(root: &Path) -> Result<Found> {
    let files = |dir: &str, want: fn(&str) -> bool| -> Result<Vec<String>> {
        Ok(entries(root, dir)?.iter().filter(|p| want(name(p)) && filled(p)).map(|p| format!("{dir}/{}", name(p))).collect())
    };
    let mut runners = vec![];
    for p in entries(root, RUNNERS)? {
        let id = name(&p);
        let has: Vec<String> = RUNNER_FILES.iter().filter(|f| filled(&p.join(f))).map(|f| format!("{RUNNERS}/{id}/{f}")).collect();
        if !id.is_empty() && !has.is_empty() { runners.push((id.to_string(), has)); }
    }
    Ok(Found { chats: files(CHATS, is_chat)?, archives: files(MAIN_ARCHIVE, is_archive)?, runners })
}

fn recorded(conn: &Connection) -> Result<Known> {
    let mut out = Known::new();
    // The database may have been created a moment ago, without tables.
    let there: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type='table' AND name='imports')", [], |r| r.get(0)).map_err(sql_err)?;
    if !there { return Ok(out); }
    let mut st = conn.prepare("SELECT source, sha256 FROM imports").map_err(sql_err)?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
    for row in rows {
        let (source, sha) = row.map_err(sql_err)?;
        out.entry(source).or_default().insert(sha);
    }
    Ok(out)
}

fn is_recorded(known: &Known, rel: &str, bytes: &[u8]) -> bool { known.get(rel).is_some_and(|h| h.contains(&util::sha256(bytes, 64))) }

/// Sessions read from old files, or stored from them ([`import_files`]).
#[derive(Default)]
pub struct Sources {
    /// `(relative path, sha256)` of the files read.
    files: Vec<(String, String)>,
    bytes: u64,
    chats: Vec<RawChat>,
    /// `meta` is `null` when there was no `meta.json`.
    runners: Vec<RawRunner>,
    /// Files that ended in an unfinished line.
    torn: Vec<String>,
    renumbered: usize,
    messages: usize,
    events: usize,
}

impl Sources {
    /// Reads the recorded files (`old`) or the ones that are not.
    fn load(root: &Path, known: &Known, old: bool) -> Result<Self> {
        let found = find(root)?;
        let mut out = Self::default();
        let (mut live, mut archive) = (None, vec![]);
        for rel in &found.chats {
            let Some(bytes) = out.take(root, rel, known, old)? else { continue };
            // A session was always opened by its file name.
            let id = Path::new(rel).file_stem().and_then(|n| n.to_str()).unwrap_or("");
            let chat = parse_chat(rel, id, &bytes)?;
            if id == MAIN_SESSION_ID { live = Some(chat); } else { out.chats.push(chat); }
        }
        for rel in &found.archives {
            let Some(bytes) = out.take(root, rel, known, old)? else { continue };
            archive.extend(out.lines(rel, &bytes, is_message)?);
        }
        if live.is_some() || !archive.is_empty() { out.chats.push(main_chat(live, archive)); }
        for (id, files) in &found.runners {
            let mut run = RawRunner { session_id: id.clone(), ..Default::default() };
            let mut any = false;
            for rel in files {
                let Some(bytes) = out.take(root, rel, known, old)? else { continue };
                any = true;
                match name(Path::new(rel)) {
                    "meta.json" => {
                        run.meta = parse_object(rel, &bytes)?;
                        if ManagedSessionMeta::deserialize(&run.meta).is_err() { return Err(fail(rel, "会话信息无法读取")); }
                    }
                    "messages.jsonl" => run.messages = out.lines(rel, &bytes, Value::is_object)?,
                    _ => run.events = out.lines(rel, &bytes, Value::is_object)?,
                }
            }
            if any { out.runners.push(run); }
        }
        Ok(out)
    }

    fn take(&mut self, root: &Path, rel: &str, known: &Known, old: bool) -> Result<Option<Vec<u8>>> {
        let bytes = fs::read(root.join(rel)).map_err(|e| fail(rel, e))?;
        if is_recorded(known, rel, &bytes) != old { return Ok(None); }
        self.bytes += bytes.len() as u64;
        self.files.push((rel.to_string(), util::sha256(&bytes, 64)));
        Ok(Some(bytes))
    }

    /// The JSON lines of a file. A line that cannot be read is an error, except an unfinished last one (a crash while it
    /// was being appended), which was never readable.
    fn lines(&mut self, rel: &str, bytes: &[u8], valid: impl Fn(&Value) -> bool) -> Result<Vec<Value>> {
        let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
        let mut out = vec![];
        for (i, line) in lines.iter().enumerate() {
            if line.iter().all(u8::is_ascii_whitespace) { continue; }
            match serde_json::from_slice::<Value>(line) {
                Ok(v) if valid(&v) => out.push(v),
                Err(_) if i + 1 == lines.len() => self.torn.push(rel.to_string()),
                _ => return Err(fail(rel, format!("第 {} 行无法读取", i + 1))),
            }
        }
        Ok(out)
    }

    fn log(&self, root: &Path) {
        if self.files.is_empty() { return; }
        events::log(root, &format!("session store: moved {} chat(s) and {} task session(s) with {} message(s) and {} event(s) into {} ({} event(s) renumbered)",
            self.chats.len(), self.runners.len(), self.messages, self.events, super::DB_FILE, self.renumbered));
        for rel in &self.torn { events::log_warn(root, &format!("session store: {rel} ended in an unfinished line, which was dropped")); }
    }
}

fn parse_object(rel: &str, bytes: &[u8]) -> Result<Value> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(v) if v.is_object() => Ok(v),
        Ok(_) => Err(fail(rel, "不是会话记录")),
        Err(e) => Err(fail(rel, format!("JSON 无法读取（第 {} 行）", e.line()))),
    }
}

/// Missing fields are fine, another shape is not (serde would take an array for a struct).
fn is_message(v: &Value) -> bool { v.is_object() && ChatRecord::deserialize(v).is_ok() }

fn parse_chat(rel: &str, id: &str, bytes: &[u8]) -> Result<RawChat> {
    let mut header = parse_object(rel, bytes)?;
    header["id"] = json!(id);
    let obj = header.as_object_mut().ok_or_else(|| fail(rel, "不是会话记录"))?;
    // Follows from `window_start`.
    obj.shift_remove("archived_count");
    let messages = match obj.shift_remove("messages") {
        None => vec![],
        Some(Value::Array(a)) => a,
        Some(_) => return Err(fail(rel, "不是会话记录")),
    };
    // Listing sessions parses all of them and fails on one it cannot: that has to be found here, while the file is there.
    if ChatSession::deserialize(&header).is_err() { return Err(fail(rel, "会话信息无法读取")); }
    if let Some(i) = messages.iter().position(|m| !is_message(m)) { return Err(fail(rel, format!("第 {} 条消息无法读取", i + 1))); }
    Ok(RawChat { id: id.into(), header, window_start: 1, messages })
}

/// Tells main-session records apart: the archive and the window hold copies of the same one, which differ only in what
/// was added later (`proposal_ids`).
fn record_key(m: &Value) -> String {
    json!([s(&m["at"]), s(&m["role"]), m["event_kind"].as_str(), m["event_ref"].as_str(), util::sha256(s(&m["content"]), 16)]).to_string()
}

/// The main session: what only the archive has (its history), then the window as it was.
fn main_chat(live: Option<RawChat>, archive: Vec<Value>) -> RawChat {
    let live = live.unwrap_or_else(|| {
        let now = util::iso_now();
        let header = json!({"id": MAIN_SESSION_ID, "domain": "all", "todo_id": null, "title": "Zeno 主会话", "created_at": now, "updated_at": now, "engine_pref": null});
        RawChat { id: MAIN_SESSION_ID.into(), header, window_start: 1, messages: vec![] }
    });
    let mut seen: HashSet<String> = live.messages.iter().map(record_key).collect();
    let mut messages: Vec<Value> = archive.into_iter().filter(|m| seen.insert(record_key(m))).collect();
    let window_start = messages.len() as i64 + 1;
    messages.extend(live.messages);
    RawChat { id: live.id, header: live.header, window_start, messages }
}

/// Runner messages have no key of their own.
fn message_key(m: &Value) -> String { m.to_string() }
/// Without `seq`, which the import may have changed.
fn event_key(e: &Value) -> String {
    let mut e = e.clone();
    if let Some(o) = e.as_object_mut() { o.shift_remove("seq"); }
    e.to_string()
}

/// The `rows` that `have` lacks; of equal ones as many as are missing.
fn missing(have: &[Value], rows: &[Value], key: fn(&Value) -> String) -> Vec<Value> {
    let mut left: HashMap<String, usize> = HashMap::new();
    for h in have { *left.entry(key(h)).or_default() += 1; }
    let mut out = vec![];
    for row in rows {
        match left.get_mut(&key(row)) {
            Some(n) if *n > 0 => *n -= 1,
            _ => out.push(row.clone()),
        }
    }
    out
}

/// Gives events without a `seq` above the one before (`last` before the first) the next one; returns how many.
fn renumber(events: &mut [Value], mut last: i64) -> usize {
    let mut changed = 0;
    for e in events {
        last = match e["seq"].as_i64() {
            Some(seq) if seq > last => seq,
            _ => {
                changed += 1;
                e["seq"] = json!(last + 1);
                last + 1
            }
        };
    }
    changed
}

/// The stored session with what a file written after the import adds; `None` when it adds nothing.
fn late_chat(mut cur: RawChat, file: &RawChat) -> Option<RawChat> {
    let new = missing(&cur.messages, &file.messages, record_key);
    if new.is_empty() { return None; }
    cur.messages.extend(new);
    if s(&file.header["updated_at"]) > s(&cur.header["updated_at"]) { cur.header["updated_at"] = file.header["updated_at"].clone(); }
    Some(cur)
}

fn late_runner(mut cur: RawRunner, file: &RawRunner, renumbered: &mut usize) -> Option<RawRunner> {
    let (messages, mut events) = (missing(&cur.messages, &file.messages, message_key), missing(&cur.events, &file.events, event_key));
    let newer = !file.meta.is_null() && s(&file.meta["updated_at"]) > s(&cur.meta["updated_at"]);
    if messages.is_empty() && events.is_empty() && !newer { return None; }
    *renumbered += renumber(&mut events, cur.events.last().and_then(|e| e["seq"].as_i64()).unwrap_or(0));
    cur.messages.extend(messages);
    cur.events.extend(events);
    if newer { cur.meta = file.meta.clone(); }
    Some(cur)
}

/// `(pid, turn)` when a process of the version before still runs the session of this `meta.json`.
fn old_worker(root: &Path, rel: &str, known: &Known) -> Option<(u32, u64)> {
    let bytes = fs::read(root.join(rel)).ok()?;
    if is_recorded(known, rel, &bytes) { return None; }
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    let pid = u32::try_from(meta["active_pid"].as_u64()?).ok()?;
    // Our own pid was reused: this process has not started any session yet.
    let runs = meta["state"] == "running" && pid != std::process::id() && platform::pid_alive(pid);
    runs.then(|| (pid, meta["turn_count"].as_u64().unwrap_or(1).max(1)))
}

/// Stops tasks still running under the version before, which would go on writing the old files. Called before the
/// import transaction: waiting inside it would block every other writer.
pub(super) fn stop_old_workers(root: &Path, conn: &Connection) -> Result<()> {
    let known = recorded(conn)?;
    let mut left = vec![];
    for (id, _) in find(root)?.runners {
        let meta = format!("{RUNNERS}/{id}/meta.json");
        let Some((pid, turn)) = old_worker(root, &meta, &known) else { continue };
        util::atomic_write(&root.join(RUNNERS).join(&id).join("turns").join(format!("turn-{turn}.cancel")), b"1").map_err(|e| fail(&meta, e))?;
        left.push((meta, pid));
    }
    let until = Instant::now() + OLD_WORKER_WAIT;
    loop {
        left.retain(|(meta, _)| old_worker(root, meta, &known).is_some());
        let Some((meta, pid)) = left.first() else { return Ok(()) };
        if Instant::now() >= until { return Err(fail(meta, format!("这个任务仍由旧版本的 Zeno 运行（进程 {pid}），请完全退出 Zeno 后重新打开"))); }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Reads, stores and compares every old file inside the caller's transaction; returns the sessions as stored.
///
/// A runner folder without `meta.json` was invisible, but its messages are kept: the session gets a `meta` with only its
/// id. Without a workspace nothing counts it, and `idle` (the default state) offers nothing to stop.
pub(super) fn import_files(root: &Path, tx: &Connection) -> Result<Sources> {
    let known = recorded(tx)?;
    let mut src = Sources::load(root, &known, false)?;
    if src.files.is_empty() { return Ok(src); }
    let free = fs2::available_space(root.join("state")).map_err(|e| fail("state", format!("无法读取磁盘剩余空间：{e}")))?;
    if free / 3 < src.bytes { return Err(fail("state", format!("磁盘空间不足，至少需要 {} MB 可用空间", src.bytes * 3 / 1_000_000 + 1))); }
    let (chats, runners) = (std::mem::take(&mut src.chats), std::mem::take(&mut src.runners));
    for chat in chats {
        let rel = format!("{CHATS}/{}.json", chat.id);
        let cur = get_chat(tx, &chat.id)?;
        let before = cur.as_ref().map_or(0, |c| c.messages.len());
        let next = match cur {
            Some(cur) => late_chat(cur, &chat),
            // Taken in before and not there any more: the owner deleted it.
            None if known.contains_key(&rel) => None,
            None => Some(chat),
        };
        let Some(next) = next else { continue };
        put_chat(tx, &next)?;
        if get_chat(tx, &next.id)?.as_ref() != Some(&next) { return Err(fail(&rel, "写入后核对不一致")); }
        src.messages += next.messages.len() - before;
        src.chats.push(next);
    }
    for mut run in runners {
        let rel = |f: &str| format!("{RUNNERS}/{}/{f}", run.session_id);
        let (meta_rel, seen) = (rel("meta.json"), RUNNER_FILES.iter().any(|f| known.contains_key(&rel(f))));
        let cur = get_runner(tx, &run.session_id)?;
        let before = cur.as_ref().map_or((0, 0), |c| (c.messages.len(), c.events.len()));
        let next = match cur {
            Some(cur) => late_runner(cur, &run, &mut src.renumbered),
            None if seen => None,
            None => {
                if run.meta.is_null() { run.meta = json!({"session_id": run.session_id}); }
                src.renumbered += renumber(&mut run.events, 0);
                Some(run)
            }
        };
        let Some(next) = next else { continue };
        put_runner(tx, &next)?;
        if get_runner(tx, &next.session_id)?.as_ref() != Some(&next) { return Err(fail(&meta_rel, "写入后核对不一致")); }
        src.messages += next.messages.len() - before.0;
        src.events += next.events.len() - before.1;
        src.runners.push(next);
    }
    let now = util::iso_now();
    for (rel, sha) in &src.files {
        tx.execute("INSERT OR REPLACE INTO imports(source, sha256, imported_at) VALUES (?1, ?2, ?3)", params![rel, sha, now]).map_err(sql_err)?;
    }
    Ok(src)
}

/// After the commit: says what was taken in, then deletes the recorded files once they were compared with the database
/// again. Never fails: the sessions are stored, so a problem here must not keep the owner from them. Then nothing is
/// deleted and the next start tries again.
pub(super) fn finish(root: &Path, conn: &Connection, stored: &Sources) {
    stored.log(root);
    if let Err(e) = remove_files(root, conn, stored) {
        events::log_error(root, &format!("old session files kept until the next start: {}", events::redact(&e, 300)));
    }
}

fn remove_files(root: &Path, conn: &Connection, stored: &Sources) -> Result<()> {
    let found = find(root)?;
    if found.all().next().is_some() {
        let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).map_err(sql_err)?;
        if busy != 0 { return Err("the database is in use".into()); }
        let fresh = connect(&db_path(root), Kind::Full)?;
        let state: String = fresh.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(sql_err)?;
        if state != "ok" { return Err(format!("integrity check: {state}")); }
        let known = recorded(&fresh)?;
        compare(root, &fresh, &known, stored)?;
        for rel in found.all() {
            let path = root.join(rel);
            // Written again since it was read: taken in by the next start.
            if !is_recorded(&known, rel, &fs::read(&path).map_err(|e| fail(rel, e))?) { continue; }
            fs::remove_file(&path).map_err(|e| fail(rel, e))?;
        }
    }
    remove_junk(root, &found)
}

/// Sessions stored by this start must be exactly there. Files recorded by an earlier start are only looked up: their
/// sessions may have grown, been edited or been deleted since.
fn compare(root: &Path, db: &Connection, known: &Known, stored: &Sources) -> Result<()> {
    let differs = |dir: &str, id: &str| Err(fail(&format!("{dir}/{id}"), "再次核对不一致"));
    for c in &stored.chats { if get_chat(db, &c.id)?.as_ref() != Some(c) { return differs(CHATS, &c.id); } }
    for r in &stored.runners { if get_runner(db, &r.session_id)?.as_ref() != Some(r) { return differs(RUNNERS, &r.session_id); } }
    let old = Sources::load(root, known, true)?;
    for c in &old.chats {
        let Some(cur) = get_chat(db, &c.id)? else { continue };
        if !missing(&cur.messages, &c.messages, record_key).is_empty() { return differs(CHATS, &c.id); }
    }
    for r in &old.runners {
        let Some(cur) = get_runner(db, &r.session_id)? else { continue };
        if !missing(&cur.messages, &r.messages, message_key).is_empty() || !missing(&cur.events, &r.events, event_key).is_empty() { return differs(RUNNERS, &r.session_id); }
    }
    Ok(())
}

/// Removes what holds no session (unfinished writes, empty files, locks, [`DEAD_DIR`]) and the folders left empty.
fn remove_junk(root: &Path, found: &Found) -> Result<()> {
    let drop_junk = |dir: &str, junk: &dyn Fn(&str) -> bool| -> Result<usize> {
        let mut n = 0;
        for p in entries(root, dir)? {
            let name = name(&p);
            if ((name.starts_with(".zeno-") && name.ends_with(".tmp")) || (junk(name) && !filled(&p))) && fs::remove_file(&p).is_ok() { n += 1; }
        }
        Ok(n)
    };
    for (dir, source) in [(CHATS, is_chat as fn(&str) -> bool), (MAIN_ARCHIVE, is_archive as fn(&str) -> bool)] {
        if drop_junk(dir, &source)? > 0 || found.all().any(|f| f.starts_with(&format!("{dir}/"))) { let _ = fs::remove_dir(root.join(dir)); }
    }
    for p in entries(root, RUNNERS)? {
        let id = name(&p);
        if id.is_empty() || !util::real_dir(&p) { continue; }
        // `meta.lock` is empty: only its owner's lock mattered.
        let n = drop_junk(&format!("{RUNNERS}/{id}"), &|f| f == "meta.lock" || RUNNER_FILES.contains(&f))?;
        // Not every empty folder: a session being started creates its own before it has files.
        if n > 0 || found.runners.iter().any(|(f, _)| f == id) { let _ = fs::remove_dir(&p); }
    }
    match fs::remove_dir_all(root.join(DEAD_DIR)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(fail(DEAD_DIR, e)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;
