//! Derived SQLite FTS5 cross-channel history search index (`state/search.db`).
//! Local files remain the sole source of truth; `search.db` is incrementally synced by file
//! mtime/size and can be deleted and rebuilt at any time. Every row carries an explicit `domain`
//! column and single-domain queries strictly filter `WHERE domain = ?`. Message rows also carry the code-decided
//! `direction` (`out` = the owner's own message, `in` = anyone else, empty = not a message) for evidence lookups.
use crate::{
    api::Http,
    events::{message_domain, redact},
    todos::Todos,
    util::{self, Lock, Result, s},
};
use chrono::{DateTime, Duration, Local};
use rusqlite::{Connection, ToSql, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Instant, UNIX_EPOCH},
};

const NOTES_SCAN_COOLDOWN_SECS: u64 = 15;
static NOTES_LAST_SCAN: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Debug, Default)]
pub struct HistoryQuery {
    pub domain: String,
    pub query: String,
    pub channel: Option<String>,
    pub since: Option<String>,
    pub limit: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryHit {
    pub doc_id: String,
    pub domain: String,
    pub channel: String,
    pub title: String,
    pub sender: String,
    pub ts: String,
    pub snippet: String,
    pub source_file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IndexedMessage {
    pub doc_id: String,
    pub domain: String,
    pub channel: String,
    pub chat: String,
    pub sender: String,
    pub ts: String,
    pub body: String,
    /// `out` (owner) / `in` (others) / empty.
    pub direction: String,
    /// WeChat chat id (`chat_username`); empty for other channels and rows without one.
    pub chat_id: String,
}

/// One of the owner's own messages, with its line breaks (`IndexedMessage::body` is flattened).
#[derive(Clone, Debug, PartialEq)]
pub struct OwnMessage {
    pub chat: String,
    pub chat_id: String,
    pub ts: String,
    pub text: String,
}

/// A chat to match: by `id` when it has one (names change), else by `title`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatRef {
    pub id: String,
    pub title: String,
}

struct DocRow {
    doc_id: String,
    domain: String,
    channel: String,
    title: String,
    sender: String,
    ts: String,
    body: String,
    direction: String,
    chat_id: String,
    own_text: String,
}

const SCHEMA: &str = "\
PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
CREATE TABLE IF NOT EXISTS indexed_files (path TEXT PRIMARY KEY, mtime_sec INTEGER NOT NULL, size INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS docs (id INTEGER PRIMARY KEY AUTOINCREMENT, doc_id TEXT NOT NULL UNIQUE, source_file TEXT NOT NULL, domain TEXT NOT NULL, channel TEXT NOT NULL, title TEXT NOT NULL, sender TEXT NOT NULL, ts TEXT NOT NULL, body TEXT NOT NULL, direction TEXT NOT NULL DEFAULT '', chat_id TEXT NOT NULL DEFAULT '', own_text TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS idx_docs_domain_ts ON docs(domain, ts DESC);
CREATE INDEX IF NOT EXISTS idx_docs_source ON docs(source_file);
CREATE VIRTUAL TABLE IF NOT EXISTS docs_fts USING fts5(title, sender, body, content='docs', content_rowid='id', tokenize='trigram');
CREATE TRIGGER IF NOT EXISTS docs_ai AFTER INSERT ON docs BEGIN INSERT INTO docs_fts(rowid, title, sender, body) VALUES (new.id, new.title, new.sender, new.body); END;
CREATE TRIGGER IF NOT EXISTS docs_ad AFTER DELETE ON docs BEGIN INSERT INTO docs_fts(docs_fts, rowid, title, sender, body) VALUES ('delete', old.id, old.title, old.sender, old.body); END;";

const MESSAGE_COLUMNS: &str = "doc_id, domain, channel, title, sender, ts, body, direction, chat_id";

fn open_db(root: &Path) -> Result<Connection> {
    let path = root.join("state/search.db");
    if let Some(p) = path.parent() { let _ = fs::create_dir_all(p); }
    let conn = Connection::open(&path).map_err(|e| format!("打开 search.db 失败: {e}"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    conn.execute_batch(SCHEMA).map_err(|e| format!("初始化 search.db schema 失败: {e}"))?;
    migrate_columns(&conn)?;
    Ok(conn)
}

/// Columns added to `docs` after its first release.
const ADDED_COLUMNS: [&str; 3] = ["direction", "chat_id", "own_text"];

fn has_column(conn: &Connection, name: &str) -> bool {
    conn.prepare("SELECT 1 FROM pragma_table_info('docs') WHERE name = ?1").and_then(|mut st| st.exists([name])).unwrap_or(false)
}

/// Databases built before one of [`ADDED_COLUMNS`] gain it in place, and every file is marked for re-indexing so the
/// next sync fills it (the index is derived, so this only costs one rebuild). A concurrent opener racing the ALTER is
/// fine: losing it just means the column already exists.
fn migrate_columns(conn: &Connection) -> Result<()> {
    for name in ADDED_COLUMNS {
        if has_column(conn, name) { continue; }
        match conn.execute_batch(&format!("ALTER TABLE docs ADD COLUMN {name} TEXT NOT NULL DEFAULT ''; DELETE FROM indexed_files;")) {
            Err(e) if !has_column(conn, name) => return Err(format!("升级 search.db（{name} 列）失败: {e}")),
            _ => {}
        }
    }
    Ok(())
}

/// `out` only for the owner's own messages (`direction == "out"` decided at collection time); other messages `in`.
fn msg_direction(item: &Value) -> String { if item["direction"] == "out" { "out" } else { "in" }.into() }

/// Text of the owner's own chat message with its line breaks (reply tone, `reply_voice`); empty for other people's.
fn own_text(item: &Value, content: &str) -> String {
    if item["direction"] == "out" { crate::events::mask(content).trim().to_string() } else { String::new() }
}

fn mask_full(raw: &str) -> String { util::clean(&crate::events::mask(raw)) }

fn file_sig(path: &Path) -> Option<(i64, i64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    Some((mtime, meta.len() as i64))
}

fn rel_str(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn non_empty(v: String) -> Option<String> { (!v.is_empty()).then_some(v) }

fn parse_structured_rows(
    root: &Path, path: &Path, kind: &str, domain: &str, reg: &crate::config::Domains,
) -> Vec<DocRow> {
    let rel = rel_str(root, path);
    if kind == "chat" {
        let doc = util::read_json(path);
        let id = non_empty(s(&doc["id"]).trim().into())
            .unwrap_or_else(|| path.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| rel.clone()));
        let dom = non_empty(s(&doc["domain"]).trim().into()).unwrap_or_else(|| "all".into());
        let title = non_empty(redact(s(&doc["title"]).trim(), 120)).unwrap_or_else(|| "历史对话".into());
        return doc["messages"].as_array().into_iter().flatten().enumerate().filter_map(|(idx, item)| {
            let role = s(&item["role"]);
            let content = s(&item["content"]).trim().to_string();
            (matches!(role.as_str(), "user" | "assistant") && !content.is_empty()).then(|| DocRow {
                doc_id: format!("chat:{id}:{idx}"), domain: dom.clone(), channel: "chat".into(),
                direction: if role == "user" { "out".into() } else { String::new() }, chat_id: String::new(), own_text: String::new(),
                title: title.clone(), sender: role, ts: s(&item["at"]), body: mask_full(&content),
            })
        }).collect();
    }

    util::jsonl(path).into_iter().enumerate().filter_map(|(idx, item): (usize, Value)| {
        let content = s(&item["content"]).trim().to_string();
        if content.is_empty() { return None; }
        let mid = s(&item["id"]);
        match kind {
            "wechat" => Some(DocRow {
                doc_id: if mid.is_empty() { format!("wechat:{rel}:{idx}") } else { format!("wechat:{mid}") },
                domain: message_domain(reg, &item["domain"])?,
                channel: "wechat".into(), title: s(&item["chat_name"]), sender: s(&item["sender"]),
                ts: s(&item["timestamp"]), body: mask_full(&content), direction: msg_direction(&item), chat_id: s(&item["chat_username"]), own_text: own_text(&item, &content),
            }),
            "feishu" => Some(DocRow {
                doc_id: if mid.is_empty() { format!("feishu:{domain}:{rel}:{idx}") } else { format!("feishu:{domain}:{mid}") },
                domain: domain.into(), channel: "feishu".into(), title: s(&item["chat_name"]), sender: s(&item["sender"]),
                ts: util::first_str(&item, &["create_time", "received_at"]).unwrap_or("").into(),
                body: mask_full(&content), direction: msg_direction(&item), chat_id: String::new(), own_text: own_text(&item, &content),
            }),
            "main_chat" => {
                let role = s(&item["role"]);
                let title = match role.as_str() {
                    "user" => "主会话提问".into(),
                    "assistant" => "Zeno 回复".into(),
                    "system_event" => format!("系统动态 · {}", s(&item["event_kind"])),
                    _ => "主会话".into(),
                };
                Some(DocRow {
                    direction: if role == "user" { "out".into() } else { String::new() }, chat_id: String::new(), own_text: String::new(),
                    doc_id: format!("main:{rel}:{idx}"),
                    domain: non_empty(s(&item["event_domain"]).trim().into()).unwrap_or_else(|| "all".into()),
                    channel: "main_chat".into(), title, sender: role, ts: s(&item["at"]), body: mask_full(&content),
                })
            }
            _ => None,
        }
    }).collect()
}

fn parse_markdown_chunks(root: &Path, path: &Path, domain: &str, channel: &str, ts_hint: &str) -> Vec<DocRow> {
    let Ok(text) = util::read_text(path) else { return vec![]; };
    let rel = rel_str(root, path);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (mut rows, mut heading, mut buf, mut idx) = (vec![], stem.clone(), vec![], 0usize);
    let mut flush = |heading: &str, buf: &mut Vec<&str>| {
        let body = buf.join("\n").trim().to_string();
        buf.clear();
        if !body.is_empty() {
            rows.push(DocRow {
                doc_id: format!("{channel}:{rel}:{idx}"), domain: domain.into(), channel: channel.into(),
                title: heading.into(), sender: stem.clone(), ts: ts_hint.into(), body: mask_full(&body), direction: String::new(), chat_id: String::new(), own_text: String::new(),
            });
            idx += 1;
        }
    };
    for line in text.lines() {
        if let Some(h) = line.trim().strip_prefix("## ") {
            flush(&heading, &mut buf);
            heading = format!("{stem} · {}", h.trim());
        } else {
            buf.push(line);
            if buf.len() >= 25 { flush(&heading, &mut buf); }
        }
    }
    flush(&heading, &mut buf);
    rows
}

fn parse_note_chunks(path: &Path, domain: &str, rel_path: &str, mtime_sec: i64) -> Vec<DocRow> {
    let Ok(text) = util::read_text(path) else { return vec![]; };
    let (fm, body_raw) = crate::notes::parse_frontmatter(&text);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| rel_path.into());
    let base_title = fm.title.unwrap_or(stem);
    let tag_suffix = if fm.tags.is_empty() {
        String::new()
    } else {
        format!(" {}", fm.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "))
    };
    let alias_hint = if fm.aliases.is_empty() { String::new() } else { format!(" ({})", fm.aliases.join(", ")) };
    let ts_hint = fm.date
        .or_else(|| DateTime::from_timestamp(mtime_sec, 0).map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string()))
        .unwrap_or_default();

    let (mut rows, mut heading, mut buf, mut idx) = (vec![], format!("{base_title}{alias_hint}{tag_suffix}"), vec![], 0usize);
    let mut flush = |heading: &str, buf: &mut Vec<&str>| {
        let body = buf.join("\n").trim().to_string();
        buf.clear();
        if !body.is_empty() {
            rows.push(DocRow {
                doc_id: format!("notes:{domain}:{rel_path}:{idx}"),
                domain: domain.into(),
                channel: "notes".into(),
                title: heading.into(),
                sender: rel_path.into(),
                ts: ts_hint.clone(),
                body: mask_full(&body),
                direction: String::new(), chat_id: String::new(), own_text: String::new(),
            });
            idx += 1;
        }
    };
    for line in body_raw.lines() {
        let trimmed = line.trim();
        if let Some(h) = trimmed.strip_prefix("## ").or_else(|| trimmed.strip_prefix("### ")) {
            flush(&heading, &mut buf);
            heading = format!("{base_title} · {}{tag_suffix}", h.trim());
        } else {
            buf.push(line);
            if buf.len() >= 25 { flush(&heading, &mut buf); }
        }
    }
    flush(&heading, &mut buf);
    // Keep frontmatter-only / empty-body notes discoverable by title/tags.
    if rows.is_empty() && !base_title.trim().is_empty() {
        rows.push(DocRow {
            doc_id: format!("notes:{domain}:{rel_path}:0"),
            domain: domain.into(),
            channel: "notes".into(),
            title: heading,
            sender: rel_path.into(),
            ts: ts_hint,
            body: mask_full(&base_title),
            direction: String::new(), chat_id: String::new(), own_text: String::new(),
        });
    }
    rows
}

fn push_dir_files(
    out: &mut Vec<(PathBuf, String, String)>, dir: PathBuf, domain: &str, kind: &str,
    pred: impl Fn(&str, &Path) -> bool,
) {
    let Ok(entries) = fs::read_dir(dir) else { return; };
    for p in entries.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if pred(name, &p) { out.push((p, domain.into(), kind.into())); }
    }
}

fn is_archived_chat_session(stem: &str) -> bool {
    stem != crate::chat::MAIN_SESSION_ID && !stem.starts_with("hook-") && !stem.starts_with("eval-")
}

fn collect_candidate_files(root: &Path, reg: &crate::config::Domains) -> Vec<(PathBuf, String, String)> {
    let mut out = vec![];
    push_dir_files(&mut out, root.join("inbox/wechat"), "", "wechat", |n, _| n.starts_with("processed-") && n.ends_with(".jsonl"));
    for d in &reg.domains {
        push_dir_files(&mut out, root.join(&d.inbox).join("feishu"), &d.id, "feishu", |n, _| n.ends_with(".jsonl"));
        let p = root.join("todos").join(format!("{}.md", d.id));
        if p.is_file() { out.push((p, d.id.clone(), "todo".into())); }
        let prefix = format!("{}-", d.id);
        push_dir_files(&mut out, root.join("todos/archive"), &d.id, "todo", |n, _| n.starts_with(&prefix) && n.ends_with(".md"));
    }
    let ids: Vec<String> = reg.domains.iter().map(|d| d.id.clone()).collect();
    out.extend(crate::memory::index_files(root, &ids).into_iter().map(|(p, dom)| (p, dom, "memory".into())));
    push_dir_files(&mut out, root.join("state/chat"), "all", "main_chat", |n, _| n.starts_with("main-") && n.ends_with(".jsonl"));
    push_dir_files(&mut out, root.join("state/chat_sessions"), "", "chat", |n, p| {
        n.ends_with(".json") && p.file_stem().and_then(|s| s.to_str()).is_some_and(is_archived_chat_session)
    });
    out
}

pub fn sync_index(root: &Path) -> Result<usize> {
    sync_index_inner(root, false)
}

/// Like [`sync_index`], bypassing the Obsidian directory-scan cooldown (used after note saves, config edits and daily housekeeping).
pub fn sync_index_force_notes(root: &Path) -> Result<usize> {
    sync_index_inner(root, true)
}

fn should_scan_notes(root: &Path, force: bool) -> bool {
    let key = util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut map = NOTES_LAST_SCAN.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if !force && map.get(&key).is_some_and(|t| now.duration_since(*t).as_secs() < NOTES_SCAN_COOLDOWN_SECS) {
        return false;
    }
    map.insert(key, now);
    true
}

fn sync_index_inner(root: &Path, force_notes: bool) -> Result<usize> {
    let _lock = Lock::wait(&root.join("state/locks/search-db.lock"), 10.0)?;
    let reg = Todos::new(root).registry()?;
    let mut conn = open_db(root)?;
    let mut seen_rel = HashSet::new();
    let mut updated = 0usize;

    for (path, domain, kind) in collect_candidate_files(root, &reg) {
        let Some((mtime, size)) = file_sig(&path) else { continue; };
        let rel = rel_str(root, &path);
        seen_rel.insert(rel.clone());
        let unchanged = conn.query_row(
            "SELECT mtime_sec = ?1 AND size = ?2 FROM indexed_files WHERE path = ?3",
            params![mtime, size, rel], |r| r.get::<_, bool>(0),
        ).unwrap_or(false);
        if unchanged { continue; }

        let ts_hint = path.file_stem().and_then(|s| s.to_str())
            .and_then(|stem| util::first(r"(\d{4}-\d{2}(?:-\d{2})?)", stem).map(|m| m.groups[1].clone()))
            .unwrap_or_default();
        let rows = match kind.as_str() {
            "wechat" | "feishu" | "main_chat" | "chat" => parse_structured_rows(root, &path, &kind, &domain, &reg),
            other => parse_markdown_chunks(root, &path, &domain, other, &ts_hint),
        };
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM docs WHERE source_file = ?1", params![rel]).map_err(|e| e.to_string())?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO docs(doc_id, source_file, domain, channel, title, sender, ts, body, direction, chat_id, own_text) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)"
            ).map_err(|e| e.to_string())?;
            for r in rows {
                stmt.execute(params![r.doc_id, rel, r.domain, r.channel, r.title, r.sender, r.ts, r.body, r.direction, r.chat_id, r.own_text]).map_err(|e| e.to_string())?;
            }
        }
        tx.execute("INSERT OR REPLACE INTO indexed_files(path, mtime_sec, size) VALUES (?1, ?2, ?3)", params![rel, mtime, size]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        updated += 1;
    }

    let scan_notes = should_scan_notes(root, force_notes);
    if scan_notes {
        for (abs_path, domain, rel_note) in crate::notes::index_files(root) {
            let Some((mtime, size)) = file_sig(&abs_path) else { continue; };
            let key = format!("notes:{domain}:{rel_note}");
            seen_rel.insert(key.clone());
            let unchanged = conn.query_row(
                "SELECT mtime_sec = ?1 AND size = ?2 FROM indexed_files WHERE path = ?3",
                params![mtime, size, key], |r| r.get::<_, bool>(0),
            ).unwrap_or(false);
            if unchanged { continue; }
            let rows = parse_note_chunks(&abs_path, &domain, &rel_note, mtime);
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM docs WHERE source_file = ?1", params![key]).map_err(|e| e.to_string())?;
            {
                let mut stmt = tx.prepare(
                    "INSERT OR REPLACE INTO docs(doc_id, source_file, domain, channel, title, sender, ts, body, direction, chat_id, own_text) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)"
                ).map_err(|e| e.to_string())?;
                for r in rows {
                    stmt.execute(params![r.doc_id, key, r.domain, r.channel, r.title, r.sender, r.ts, r.body, r.direction, r.chat_id, r.own_text]).map_err(|e| e.to_string())?;
                }
            }
            tx.execute("INSERT OR REPLACE INTO indexed_files(path, mtime_sec, size) VALUES (?1, ?2, ?3)", params![key, mtime, size]).map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            updated += 1;
        }
    }

    let existing: Vec<String> = {
        let mut stmt = conn.prepare("SELECT path FROM indexed_files").map_err(|e| e.to_string())?;
        stmt.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?.flatten().collect()
    };
    for old in existing.into_iter().filter(|p| !seen_rel.contains(p) && (scan_notes || !p.starts_with("notes:"))) {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM docs WHERE source_file = ?1", params![old]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM indexed_files WHERE path = ?1", params![old]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
    }
    Ok(updated)
}

fn parse_since_cutoff(since: Option<&str>) -> Option<String> {
    let raw = since.map(str::trim).filter(|s| !s.is_empty())?;
    if let Some(days) = raw.strip_suffix('d').and_then(|d| d.parse::<i64>().ok()) {
        return Some((Local::now().date_naive() - Duration::days(days.clamp(1, 3650))).format("%Y-%m-%d").to_string());
    }
    (raw.len() >= 7 && raw.as_bytes()[4] == b'-').then(|| raw.into())
}

fn make_snippet(body: &str, query: &str) -> String {
    let clean = util::clean(body);
    if clean.chars().count() <= 180 { return clean; }
    if let Some(byte_pos) = clean.to_lowercase().find(&query.to_lowercase()) {
        let start = clean[..byte_pos].chars().count().saturating_sub(45);
        let slice: String = clean.chars().skip(start).take(180).collect();
        return if start > 0 { format!("…{slice}…") } else { format!("{slice}…") };
    }
    util::clip(&clean, 180)
}

pub fn query_history(root: &Path, q: &HistoryQuery) -> Result<Vec<HistoryHit>> {
    let keyword = q.query.trim();
    if keyword.is_empty() { return Ok(vec![]); }
    let domain = match q.domain.trim() {
        "" | "all" => "all".to_string(),
        raw => Todos::new(root).lookup(raw)?.ok_or_else(|| format!("unknown domain: {}", q.domain))?,
    };
    sync_index(root)?;
    let conn = open_db(root)?;
    let limit = q.limit.clamp(1, 60) as i64;
    let fetch_limit = (limit * 4).min(240);
    let channel = q.channel.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != "all");
    let since_cutoff = parse_since_cutoff(q.since.as_deref());
    let use_fts = keyword.chars().count() >= 3 && !keyword.contains('"');

    let needle = if use_fts { format!("\"{}\"", keyword.replace('"', "\"\"")) } else { format!("%{keyword}%") };
    let (sql, bind): (&str, Vec<&dyn ToSql>) = match (use_fts, domain == "all") {
        (true, true) => (
            "SELECT d.doc_id, d.domain, d.channel, d.title, d.sender, d.ts, d.body, d.source_file
             FROM docs_fts f JOIN docs d ON d.id = f.rowid WHERE docs_fts MATCH ?1 ORDER BY d.ts DESC, rank LIMIT ?2",
            vec![&needle, &fetch_limit],
        ),
        (true, false) => (
            "SELECT d.doc_id, d.domain, d.channel, d.title, d.sender, d.ts, d.body, d.source_file
             FROM docs_fts f JOIN docs d ON d.id = f.rowid WHERE docs_fts MATCH ?1 AND d.domain = ?2 ORDER BY d.ts DESC, rank LIMIT ?3",
            vec![&needle, &domain, &fetch_limit],
        ),
        (false, true) => (
            "SELECT doc_id, domain, channel, title, sender, ts, body, source_file
             FROM docs WHERE title LIKE ?1 OR body LIKE ?1 OR sender LIKE ?1 ORDER BY ts DESC LIMIT ?2",
            vec![&needle, &fetch_limit],
        ),
        (false, false) => (
            "SELECT doc_id, domain, channel, title, sender, ts, body, source_file
             FROM docs WHERE domain = ?1 AND (title LIKE ?2 OR body LIKE ?2 OR sender LIKE ?2) ORDER BY ts DESC LIMIT ?3",
            vec![&domain, &needle, &fetch_limit],
        ),
    };

    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let mut rows = stmt.query(bind.as_slice()).map_err(|e| e.to_string())?;
    let mut hits = vec![];
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        let ch: String = r.get(2).unwrap_or_default();
        let ts: String = r.get(5).unwrap_or_default();
        if channel.is_some_and(|w| w != ch) || since_cutoff.as_deref().is_some_and(|c| !ts.is_empty() && ts.as_str() < c) {
            continue;
        }
        let body: String = r.get(6).unwrap_or_default();
        hits.push(HistoryHit {
            doc_id: r.get(0).unwrap_or_default(), domain: r.get(1).unwrap_or_default(), channel: ch,
            title: r.get(3).unwrap_or_default(), sender: r.get(4).unwrap_or_default(), ts,
            snippet: make_snippet(&body, keyword), source_file: r.get(7).unwrap_or_default(),
        });
        if hits.len() >= limit as usize { break; }
    }
    Ok(hits)
}

fn message_row(r: &rusqlite::Row) -> rusqlite::Result<IndexedMessage> {
    Ok(IndexedMessage {
        doc_id: r.get(0)?, domain: r.get(1)?, channel: r.get(2)?,
        chat: r.get(3)?, sender: r.get(4)?, ts: r.get(5)?, body: r.get(6)?, direction: r.get(7)?, chat_id: r.get(8)?,
    })
}
fn message_rows(stmt: &mut rusqlite::Statement, params: impl rusqlite::Params) -> Result<Vec<IndexedMessage>> {
    Ok(stmt.query_map(params, message_row).map_err(|e| e.to_string())?.flatten().collect())
}

pub fn lookup_source_id(root: &Path, source_id: &str) -> Result<Vec<IndexedMessage>> {
    let sid = source_id.trim();
    if sid.is_empty() { return Ok(vec![]); }
    let conn = open_db(root)?;
    let suffix = format!(":{sid}");
    let sql = format!("SELECT {MESSAGE_COLUMNS} FROM docs WHERE doc_id = ?1 OR (channel = 'feishu' AND doc_id LIKE 'feishu:%' AND substr(doc_id, -?2) = ?3)");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    message_rows(&mut stmt, params![format!("wechat:{sid}"), suffix.chars().count() as i64, suffix])
}

/// Collected WeChat messages of one domain, newest first: body containing `keyword` and chat name containing `chat`
/// (each optional). `since` takes the `zeno_search_wechat` spellings (`30m`, `24h`, `7d`, `today`, `yesterday`, a date
/// or time, `all`), at day precision. Only rows passing `visible` are returned and count towards `limit`.
pub fn collected_wechat(root: &Path, domain: &str, keyword: &str, chat: &str, since: &str, limit: usize, visible: impl Fn(&IndexedMessage) -> bool) -> Result<Vec<IndexedMessage>> {
    let since = since.trim().to_lowercase();
    let cutoff = match since.as_str() {
        "" | "all" => None,
        "today" => Some(Local::now().format("%Y-%m-%d").to_string()),
        "yesterday" => parse_since_cutoff(Some("1d")),
        t if t.strip_suffix(['h', 'm']).is_some_and(|n| n.trim().parse::<i64>().is_ok()) => {
            let n = t[..t.len() - 1].trim().parse::<i64>().unwrap_or(0) * if t.ends_with('h') { 1 } else { 0 };
            parse_since_cutoff(Some(&format!("{}d", n / 24 + 1)))
        }
        t => Some(parse_since_cutoff(Some(t)).ok_or_else(|| format!("无法解析 since 参数: {t}（支持 all/today/yesterday/24h/7d/日期）"))?),
    };
    sync_index(root)?;
    let conn = open_db(root)?;
    let like = |t: &str| format!("%{}%", t.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let sql = format!("SELECT {MESSAGE_COLUMNS} FROM docs WHERE domain = ?1 AND channel = 'wechat' AND body LIKE ?2 ESCAPE '\\' AND title LIKE ?3 ESCAPE '\\' AND ts >= ?4 ORDER BY ts DESC");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![domain, like(keyword), like(chat), cutoff.unwrap_or_default()], message_row).map_err(|e| e.to_string())?;
    Ok(rows.flatten().filter(visible).take(limit).collect())
}

pub fn recent_in_chat(root: &Path, domain: &str, chat: &str, limit: usize) -> Result<Vec<IndexedMessage>> {
    let chat = chat.trim();
    if chat.is_empty() || domain.trim().is_empty() || domain == "all" { return Ok(vec![]); }
    let conn = open_db(root)?;
    let sql = format!("SELECT {MESSAGE_COLUMNS} FROM docs WHERE domain = ?1 AND channel IN ('wechat', 'feishu') AND (title = ?2 OR sender = ?2) ORDER BY ts DESC LIMIT ?3");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut rows = message_rows(&mut stmt, params![domain, chat, limit.clamp(1, 50) as i64])?;
    rows.reverse();
    Ok(rows)
}

/// The chat of `domain` + `channel` now or formerly titled `title` (newest row, one with an id first).
pub fn find_chat(root: &Path, domain: &str, channel: &str, title: &str) -> Result<Option<ChatRef>> {
    let title = title.trim();
    if title.is_empty() { return Ok(None); }
    let conn = open_db(root)?;
    let mut stmt = conn.prepare("SELECT chat_id, title FROM docs WHERE domain = ?1 AND channel = ?2 AND title = ?3 ORDER BY chat_id = '', ts DESC LIMIT 1").map_err(|e| e.to_string())?;
    let mut rows = stmt.query_map(params![domain, channel, title], |r| Ok(ChatRef { id: r.get(0)?, title: r.get(1)? })).map_err(|e| e.to_string())?;
    Ok(rows.next().and_then(|r| r.ok()))
}

/// The owner's own messages (`direction = 'out'`) of one domain and channel, newest first; `chat` limits them to one
/// chat (rows stored before chat ids existed still match by title).
pub fn own_messages(root: &Path, domain: &str, channel: &str, chat: Option<&ChatRef>, limit: usize) -> Result<Vec<OwnMessage>> {
    if domain.trim().is_empty() || domain == "all" { return Ok(vec![]); }
    let conn = open_db(root)?;
    let filter = match chat {
        None => "?3 = ?4",
        Some(c) if c.id.is_empty() => "?3 = '' AND title = ?4",
        Some(_) => "(chat_id = ?3 OR (chat_id = '' AND title = ?4))",
    };
    let (id, title) = chat.map_or(("", ""), |c| (c.id.as_str(), c.title.as_str()));
    let sql = format!("SELECT title, chat_id, ts, own_text FROM docs WHERE domain = ?1 AND channel = ?2 AND direction = 'out' AND own_text <> '' AND {filter} ORDER BY ts DESC, id DESC LIMIT ?5");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![domain, channel, id, title, limit as i64], |r| Ok(OwnMessage { chat: r.get(0)?, chat_id: r.get(1)?, ts: r.get(2)?, text: r.get(3)? })).map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

/// Redacted message snippets and frequent senders for a set of already-collected WeChat chats (used by routing
/// suggestion). Callers must filter out denied chats before passing `chat_names`.
#[derive(Clone, Debug, Default)]
pub struct WechatChatSample {
    pub senders: Vec<String>,
    pub messages: Vec<(String, String)>,
}

fn is_trivial_media_placeholder(text: &str) -> bool {
    matches!(
        text.trim(),
        "" | "[图片]" | "[动画表情]" | "[语音]" | "[视频]" | "[表情]" | "[位置]" | "[名片]" | "[转账]" | "[红包]"
            | "[Image]" | "[Sticker]" | "[Voice]" | "[Video]" | "[Emoji]"
    )
}

pub fn wechat_chat_samples(root: &Path, chat_names: &[String], per_chat: usize) -> Result<HashMap<String, WechatChatSample>> {
    if chat_names.is_empty() || per_chat == 0 { return Ok(HashMap::new()); }
    sync_index(root)?;
    let conn = open_db(root)?;
    let mut stmt = conn.prepare("SELECT sender, body FROM docs WHERE channel = 'wechat' AND title = ?1 ORDER BY ts DESC LIMIT 30")
        .map_err(|e| e.to_string())?;
    let mut out = HashMap::new();
    for name in chat_names {
        let trimmed = name.trim();
        if trimmed.is_empty() || out.contains_key(trimmed) { continue; }
        let rows: Vec<(String, String)> = stmt.query_map(params![trimmed], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?.flatten().collect();
        if rows.is_empty() { continue; }
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut messages = Vec::new();
        for (sender, body) in rows {
            let snd = util::clean(&sender);
            if !snd.is_empty() { *counts.entry(snd.clone()).or_default() += 1; }
            if messages.len() < per_chat {
                let clean = util::clean(&body);
                if clean.chars().count() >= 2 && !is_trivial_media_placeholder(&clean) {
                    messages.push((snd, util::clip(&clean, 120)));
                }
            }
        }
        let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let senders: Vec<String> = ranked.into_iter().take(6).map(|(s, _)| s).collect();
        if !senders.is_empty() || !messages.is_empty() {
            out.insert(trimmed.to_string(), WechatChatSample { senders, messages });
        }
    }
    Ok(out)
}

/// Collected WeChat chats `(title, chat id, last time)` from the local search index, newest first; the fallback when neither
/// the local snapshot nor a collector plugin lists chats. Chats sharing a title stay separate, so each can be judged by id.
pub fn indexed_wechat_chats(root: &Path, limit: usize) -> Result<Vec<(String, String, Option<String>)>> {
    sync_index(root)?;
    let conn = open_db(root)?;
    let mut stmt = conn.prepare("SELECT title, chat_id, MAX(ts) AS last_at FROM docs WHERE channel = 'wechat' AND title <> '' GROUP BY title, chat_id ORDER BY last_at DESC, title ASC LIMIT ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![limit.clamp(1, 2000) as i64], |r| {
        let ts: String = r.get(2).unwrap_or_default();
        Ok((r.get(0)?, r.get(1)?, (!ts.trim().is_empty()).then_some(ts)))
    }).map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

pub fn search_api(
    root: &Path, domain: &str, query: &str, channel: Option<&str>, since: Option<&str>, limit: usize,
) -> Result<Http> {
    if query.trim().is_empty() { return Ok(crate::api::error(400, "query 不能为空")); }
    let hits = query_history(root, &HistoryQuery {
        domain: domain.into(), query: query.into(),
        channel: channel.map(str::to_string), since: since.map(str::to_string), limit,
    })?;
    Ok((200, json!({
        "ok": true, "domain": if domain.trim().is_empty() { "all" } else { domain },
        "query": query, "count": hits.len(), "hits": hits,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn work_root() -> tempfile::TempDir {
        root_with_domains(json!([
            {"id": "work", "label": "Work", "short_label": "Work", "brief_tag": "Work", "inbox_dir": "inbox/work", "isolation": "strict", "work": true},
            {"id": "personal", "label": "Personal", "short_label": "Personal", "brief_tag": "Personal", "inbox_dir": "inbox/personal", "is_default": true}
        ]))
    }

    #[test]
    fn fts5_history_search_enforces_strict_domain_isolation_and_cjk_queries() {
        let root = work_root();
        util::append_jsonl(&root.path().join("inbox/wechat/processed-2026-10-15.jsonl"), &[
            json!({"id": "wx3:w1", "domain": "work", "timestamp": "2026-10-15T10:00:00+08:00", "chat_name": "架构群", "sender": "Bob", "content": "线上网关超时告警需要扩容"}),
            json!({"id": "wx3:p1", "domain": "personal", "timestamp": "2026-10-15T12:00:00+08:00", "chat_name": "家庭群", "sender": "Mom", "content": "周末订了浅烘咖啡豆和体检"}),
        ]).unwrap();
        util::atomic_write(&root.path().join("todos/archive/personal-2026-10.md"),
            "# personal archive\n- [x] `P1` 预约体检中心 2026-10-08\n".as_bytes()).unwrap();
        let q = |domain: &str, query: &str| query_history(root.path(), &HistoryQuery {
            domain: domain.into(), query: query.into(), limit: 10, ..Default::default()
        }).unwrap();
        let work_hits = q("work", "网关超时");
        assert_eq!(work_hits.len(), 1);
        assert_eq!(work_hits[0].domain, "work");
        assert!(q("personal", "网关超时").is_empty());
        assert_eq!(q("personal", "体检").len(), 2);
    }

    #[test]
    fn briefs_are_not_indexed_and_previously_indexed_briefs_are_dropped() {
        let root = work_root();
        let r = root.path();
        util::atomic_write(&r.join("briefs/2026-12-01.md"), "# 简报\n## 工作重点\n- 灰度发布节奏\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("todos/archive/personal-2026-10.md"), "# archive\n- [x] `P1` 灰度发布复盘 2026-10-08\n".as_bytes()).unwrap();
        // A database written by a version that still indexed briefs/.
        sync_index(r).unwrap();
        {
            let conn = Connection::open(r.join("state/search.db")).unwrap();
            conn.execute("INSERT INTO docs(doc_id, source_file, domain, channel, title, sender, ts, body) VALUES ('brief:briefs/2026-12-01.md:0', 'briefs/2026-12-01.md', 'all', 'brief', '简报', '', '2026-12-01', '灰度发布节奏')", []).unwrap();
            conn.execute("INSERT INTO indexed_files(path, mtime_sec, size) VALUES ('briefs/2026-12-01.md', 1, 1)", []).unwrap();
        }
        let hits = query_history(r, &HistoryQuery { domain: "all".into(), query: "灰度发布".into(), limit: 10, ..Default::default() }).unwrap();
        assert!(!hits.is_empty() && hits.iter().all(|h| h.channel != "brief"), "{hits:?}");
        let conn = Connection::open(r.join("state/search.db")).unwrap();
        let left: i64 = conn.query_row("SELECT COUNT(*) FROM docs WHERE source_file LIKE 'briefs/%'", [], |row| row.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn added_columns_reach_an_existing_old_schema_db_and_are_filled() {
        let root = work_root();
        let r = root.path();
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[
            json!({"id": "wx3:o1", "domain": "work", "direction": "out", "timestamp": "2026-12-08T09:00:00+08:00", "chat_name": "群", "chat_username": "9@chatroom", "sender": "我", "content": "我来跟进网关扩容"}),
            json!({"id": "wx3:i1", "domain": "work", "timestamp": "2026-12-08T09:01:00+08:00", "chat_name": "群", "sender": "Bob", "content": "网关扩容谁跟进"}),
        ]).unwrap();
        util::append_jsonl(&r.join("inbox/work/feishu/2026-12-08.jsonl"), &[json!({"id": "om_o1", "direction": "out", "create_time": "2026-12-08 10:00", "content": "网关扩容已排期"})]).unwrap();
        // A database created by the previous schema (no direction column), already marked as fully indexed.
        let old = SCHEMA.replace(", direction TEXT NOT NULL DEFAULT '', chat_id TEXT NOT NULL DEFAULT '', own_text TEXT NOT NULL DEFAULT ''", "");
        {
            fs::create_dir_all(r.join("state")).unwrap();
            let conn = Connection::open(r.join("state/search.db")).unwrap();
            conn.execute_batch(&old).unwrap();
            assert!(ADDED_COLUMNS.iter().all(|c| !has_column(&conn, c)));
            let wx = r.join("inbox/wechat/processed-2026-12-08.jsonl");
            let (m, sz) = file_sig(&wx).unwrap();
            conn.execute("INSERT INTO docs(doc_id, source_file, domain, channel, title, sender, ts, body) VALUES ('wechat:wx3:o1', ?1, 'work', 'wechat', '群', '我', '2026-12-08', 'old row')", params![rel_str(r, &wx)]).unwrap();
            conn.execute("INSERT INTO indexed_files(path, mtime_sec, size) VALUES (?1, ?2, ?3)", params![rel_str(r, &wx), m, sz]).unwrap();
        }
        sync_index(r).unwrap();
        let dir = |id: &str| lookup_source_id(r, id).unwrap().into_iter().map(|m| m.direction).collect::<Vec<_>>();
        assert_eq!((dir("wx3:o1"), dir("wx3:i1"), dir("om_o1")), (vec!["out".to_string()], vec!["in".to_string()], vec!["out".to_string()]));
        assert_eq!(lookup_source_id(r, "wx3:o1").unwrap()[0].body, "我来跟进网关扩容", "stale rows were re-indexed");
        assert_eq!(lookup_source_id(r, "wx3:o1").unwrap()[0].chat_id, "9@chatroom");
        // Re-opening an upgraded database is a no-op.
        let conn = open_db(r).unwrap();
        assert!(ADDED_COLUMNS.iter().all(|c| has_column(&conn, c)) && sync_index(r).unwrap() == 0);
    }

    #[test]
    fn entity_pages_are_indexed_under_their_domain() {
        let root = work_root();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work/people/zhang-san.md"), "# 张三\n\n- 负责网关灰度扩容 `mem:0a000001` `kind:person`\n".as_bytes()).unwrap();
        let q = |domain: &str| query_history(r, &HistoryQuery { domain: domain.into(), query: "网关灰度".into(), limit: 10, ..Default::default() }).unwrap();
        let work = q("work");
        assert!(work.len() == 1 && work[0].domain == "work" && work[0].channel == "memory", "{work:?}");
        assert!(q("personal").is_empty());
    }

    #[test]
    fn old_chat_sessions_are_indexed_per_domain_and_isolated() {
        let root = work_root();
        let dir = root.path().join("state/chat_sessions");
        let session = |id: &str, domain: &str, text: &str| json!({
            "id": id, "domain": domain, "title": format!("{id} 标题"),
            "created_at": "2026-11-01T09:00:00+08:00", "updated_at": "2026-11-01T09:05:00+08:00",
            "messages": [
                {"role": "user", "content": text, "at": "2026-11-01T09:00:00+08:00"},
                {"role": "assistant", "content": format!("关于{text}的回答"), "at": "2026-11-01T09:01:00+08:00"},
                {"role": "system_event", "content": format!("事件{text}"), "at": "2026-11-01T09:02:00+08:00"}
            ]
        });
        for (id, dom) in [("s_work01", "work"), ("s_all001", "all"), ("hook-work-abc", "work"), ("main", "all")] {
            util::write_json(&dir.join(format!("{id}.json")), &session(id, dom, "灰度发布方案")).unwrap();
        }
        let q = |domain: &str| query_history(root.path(), &HistoryQuery {
            domain: domain.into(), query: "灰度发布".into(), channel: Some("chat".into()), limit: 20, ..Default::default()
        }).unwrap();
        let work = q("work");
        assert_eq!(work.len(), 2);
        assert!(work.iter().all(|h| h.domain == "work" && h.channel == "chat" && h.doc_id.starts_with("chat:s_work01:")));
        assert_eq!(work[0].title, "s_work01 标题");
        assert!(q("personal").is_empty());
        let all = q("all");
        assert_eq!(all.len(), 4);
        assert!(all.iter().any(|h| h.domain == "all"));
        assert!(!all.iter().any(|h| h.doc_id.contains("hook-") || h.doc_id.starts_with("chat:main:")));
        fs::remove_file(dir.join("s_work01.json")).unwrap();
        assert!(q("work").is_empty());
    }

    #[test]
    fn obsidian_notes_are_indexed_per_domain_with_frontmatter_and_isolation() {
        let root = work_root();
        let vaults = tempfile::tempdir().unwrap();
        let work_v = vaults.path().join("WorkVault");
        let pers_v = vaults.path().join("PersonalVault");
        fs::create_dir_all(&work_v).unwrap();
        fs::create_dir_all(&pers_v).unwrap();
        let mut cfg = crate::notes::NotesConfig::default();
        cfg.domains.insert("work".into(), crate::notes::DomainNotesConfig { enabled: true, root_dir: work_v.to_string_lossy().into(), ..Default::default() });
        cfg.domains.insert("personal".into(), crate::notes::DomainNotesConfig { enabled: true, root_dir: pers_v.to_string_lossy().into(), ..Default::default() });
        crate::notes::config::save(root.path(), &cfg).unwrap();

        util::atomic_write(&work_v.join("Architecture.md"), b"---\ntitle: \"Gateway Design\"\ntags: [arch, gateway]\n---\n\n## Routing\nWe use canary rollout for gateway traffic.\n").unwrap();
        util::atomic_write(&pers_v.join("Coffee.md"), b"# Coffee\nFavorite pour-over bean notes.\n").unwrap();
        sync_index_force_notes(root.path()).unwrap();

        let hits = query_history(root.path(), &HistoryQuery { domain: "work".into(), query: "canary".into(), channel: Some("notes".into()), limit: 10, ..Default::default() }).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].domain, "work");
        assert!(hits[0].title.contains("Gateway Design") && hits[0].title.contains("#arch"));
        assert!(query_history(root.path(), &HistoryQuery { domain: "personal".into(), query: "canary".into(), channel: Some("notes".into()), limit: 10, ..Default::default() }).unwrap().is_empty());
        assert_eq!(query_history(root.path(), &HistoryQuery { domain: "personal".into(), query: "pour-over".into(), channel: Some("notes".into()), limit: 10, ..Default::default() }).unwrap().len(), 1);
    }
}
