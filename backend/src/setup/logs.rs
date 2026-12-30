//! Whitelisted, bounded, secret-redacted log reader and shareable diagnostics bundle.
use crate::base::{http::Http, events, perf_cache::{self, FileStamp}, runtime, timestamps, util::{self, s}};
use chrono::{DateTime, Local};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};

/// One scan window for every endpoint, so counts and lists agree.
const SCAN_BYTES: u64 = 512 * 1024;
const RECENT_DAYS: i64 = 7;
const MAX_LINE_CHARS: usize = 2000;
pub const DEFAULT_LIMIT: usize = 200;
const MAX_LIMIT: usize = 1000;
const HINT_WORDS: [&str; 6] = ["error", "failed", "panic", "exception", "traceback", "timed out"];

pub struct LogSourceSpec {
    pub id: &'static str,
    pub file: &'static str,
    pub stream: &'static str,
    pub daemon_key: Option<&'static str>,
    /// Part of the shareable bundle: `events.log` and stderr only (stdout files hold job output and todo titles).
    pub bundle: bool,
}

const fn out(id: &'static str, file: &'static str, daemon_key: Option<&'static str>) -> LogSourceSpec {
    LogSourceSpec { id, file, stream: "out", daemon_key, bundle: false }
}
const fn err(id: &'static str, file: &'static str, daemon_key: Option<&'static str>) -> LogSourceSpec {
    LogSourceSpec { id, file, stream: "err", daemon_key, bundle: true }
}

const EVENTS_ID: &str = "events";
pub const ALL_ERRORS_ID: &str = "all_errors";

pub const SOURCES: &[LogSourceSpec] = &[
    LogSourceSpec { id: EVENTS_ID, file: "state/events.log", stream: "out", daemon_key: None, bundle: true },
    err("web_err", "state/launchd-web.err.log", None),
    out("web_out", "state/launchd-web.out.log", None),
    err("feishu_err", "state/launchd-feishu.err.log", Some("feishu_events")),
    out("feishu_out", "state/launchd-feishu.out.log", Some("feishu_events")),
    err("wecom_err", "state/launchd-wecom.err.log", Some("wecom_events")),
    out("wecom_out", "state/launchd-wecom.out.log", Some("wecom_events")),
    err("feishu_bot_err", "state/launchd-feishu-bot.err.log", Some("feishu_bot")),
    out("feishu_bot_out", "state/launchd-feishu-bot.out.log", Some("feishu_bot")),
    err("prescreen_err", "state/launchd-prescreen.err.log", Some("prescreen")),
    out("prescreen_out", "state/launchd-prescreen.out.log", Some("prescreen")),
    err("catchup_err", "state/launchd-catchup.err.log", Some("catchup")),
    out("catchup_out", "state/launchd-catchup.out.log", Some("catchup")),
    err("reminders_err", "state/launchd-reminders.err.log", Some("reminders")),
    out("reminders_out", "state/launchd-reminders.out.log", Some("reminders")),
    err("watch_err", "state/launchd-watch.err.log", Some("watch")),
    out("watch_out", "state/launchd-watch.out.log", Some("watch")),
    err("housekeeping_err", "state/launchd-housekeeping.err.log", Some("housekeeping")),
    out("housekeeping_out", "state/launchd-housekeeping.out.log", Some("housekeeping")),
    err("memory_dream_err", "state/launchd-memory-dream.err.log", Some("memory_dream")),
    out("memory_dream_out", "state/launchd-memory-dream.out.log", Some("memory_dream")),
    out("chat_actions", "state/chat_actions.log", None),
    out("init_root", "state/init-root.log", None),
];

#[derive(Clone)]
struct Line {
    no: usize,
    source: &'static str,
    level: Option<&'static str>,
    timestamp: Option<String>,
    /// Epoch micros: the line's own timestamp, or the inherited one (see [`scan`]).
    at: i64,
    raw: String,
}

#[derive(Clone, Default)]
struct Scan { exists: bool, size: u64, modified: Option<SystemTime>, truncated: bool, lines: Vec<Line> }

type LogScanMap = HashMap<(PathBuf, bool), (FileStamp, Arc<Scan>)>;
type PrefixWatermarkMap = HashMap<PathBuf, ((u64, u64), u64, usize)>;

static LOG_SCAN_CACHE: LazyLock<Mutex<LogScanMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static PREFIX_NEWLINE_WATERMARK: LazyLock<Mutex<PrefixWatermarkMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn iso(t: SystemTime) -> String { DateTime::<Local>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, false) }

/// The last [`SCAN_BYTES`] of a file and the number of its first whole line (1 when `number` is off).
fn read_tail(path: &Path, inode: (u64, u64), mut file: File, size: u64, number: bool) -> io::Result<(usize, String)> {
    let (start, mut first) = (size.saturating_sub(SCAN_BYTES), 1);
    if start > 0 && number {
        let mut scan_from = 0u64;
        if let Ok(wm) = PREFIX_NEWLINE_WATERMARK.lock()
            && let Some(&(in_key, prev_off, prev_first)) = wm.get(path)
            && in_key == inode && prev_off <= start
        {
            scan_from = prev_off;
            first = prev_first;
        }
        if scan_from < start {
            if scan_from > 0 { file.seek(SeekFrom::Start(scan_from))?; }
            let mut prefix = BufReader::with_capacity(64 * 1024, (&mut file).take(start - scan_from));
            loop {
                let buf = prefix.fill_buf()?;
                let n = buf.len();
                if n == 0 { break; }
                first += buf.iter().filter(|b| **b == b'\n').count();
                prefix.consume(n);
            }
            if let Ok(mut wm) = PREFIX_NEWLINE_WATERMARK.lock() {
                if wm.len() > 128 { wm.clear(); }
                wm.insert(path.to_path_buf(), (inode, start, first));
            }
        }
    }
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity((size - start) as usize);
    file.take(SCAN_BYTES).read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    if start == 0 { return Ok((first, text.into_owned())); }
    // The window starts inside a line: drop its rest.
    Ok((first + 1, text.split_once('\n').map_or("", |(_, rest)| rest).to_string()))
}

/// Timestamp text, its instant, and the rest of the line, for `[<ts>] …` and `<ts> …`.
fn split_timestamp(line: &str) -> Option<(&str, i64, &str)> {
    let line = line.trim_start();
    let (ts, rest) = match line.strip_prefix('[') {
        Some(inner) => inner.split_once(']')?,
        None => line.split_once(' ').unwrap_or((line, "")),
    };
    let ts = ts.trim_end_matches([',', ';']);
    if ts.len() < 19 || ts.as_bytes()[4] != b'-' { return None; }
    Some((ts, timestamps::parse_str(ts)?.micros, rest))
}

/// Structural only: the `[level]` token `events::log*` writes after the timestamp, or a Rust panic header.
fn level_of(line: &str, after_ts: Option<&str>) -> Option<&'static str> {
    if let Some(rest) = after_ts {
        let rest = rest.trim_start();
        return ["info", "warn", "error"].into_iter()
            .find(|l| rest.strip_prefix('[').and_then(|r| r.strip_prefix(l)).is_some_and(|r| r.starts_with(']')));
    }
    (line.starts_with("thread '") && util::is_match(r"^thread '.*' (?:\(\d+\) )?panicked at ", line)).then_some("error")
}

/// Parses a source's scan window. Unstamped lines take the previous stamped line's instant (the first one's when
/// none precedes); after the last stamped line, or in a file with none, the file's mtime.
fn scan(root: &Path, spec: &LogSourceSpec, number: bool) -> Scan {
    let path = root.join(spec.file);
    let Ok(meta) = std::fs::metadata(&path) else { return Scan::default(); };
    if !meta.is_file() { return Scan::default(); }
    let stamp = FileStamp::of_meta(&meta);
    let key = (path.clone(), number);
    if let Ok(cache) = LOG_SCAN_CACHE.lock()
        && let Some((cached_st, sc)) = cache.get(&key)
        && *cached_st == stamp
    {
        return (**sc).clone();
    }
    let Ok(file) = File::open(&path) else { return Scan::default(); };
    let Ok(fmeta) = file.metadata() else { return Scan::default(); };
    if !fmeta.is_file() { return Scan::default(); }
    let actual_stamp = FileStamp::of_meta(&fmeta);
    let (size, modified) = (fmeta.len(), fmeta.modified().ok());
    let mtime = modified.map_or(0, |t| DateTime::<Local>::from(t).timestamp_micros());
    let inode = crate::base::platform::file_inode_key(&fmeta);
    let (first, text) = read_tail(&path, inode, file, size, number).unwrap_or_default();
    let mut lines: Vec<Line> = vec![];
    let (mut last_at, mut last_stamped) = (None, 0);
    for (i, raw) in text.split('\n').enumerate() {
        let raw = raw.trim_end_matches('\r');
        if raw.trim().is_empty() { continue; }
        let stamp = split_timestamp(raw);
        if let Some((_, at, _)) = stamp {
            if last_at.is_none() { lines.iter_mut().for_each(|l| l.at = at); }
            (last_at, last_stamped) = (Some(at), lines.len() + 1);
        }
        lines.push(Line {
            no: first + i, source: spec.id, level: level_of(raw, stamp.map(|t| t.2)),
            timestamp: stamp.map(|t| t.0.to_string()), at: last_at.unwrap_or(mtime), raw: raw.to_string(),
        });
    }
    lines[last_stamped..].iter_mut().for_each(|l| l.at = mtime);
    let sc = Scan { exists: true, size, modified, truncated: size > SCAN_BYTES, lines };
    if perf_cache::file_stamp(&path) == Some(actual_stamp)
        && let Ok(mut cache) = LOG_SCAN_CACHE.lock()
    {
        if cache.len() > 128 { cache.clear(); }
        cache.insert(key, (actual_stamp, Arc::new(sc.clone())));
    }
    sc
}

fn count(lines: &[Line], level: &str) -> usize { lines.iter().filter(|l| l.level == Some(level)).count() }

/// Keeps only warnings and errors of the last [`RECENT_DAYS`] days.
fn retain_recent_issues(lines: &mut Vec<Line>) {
    let since = (Local::now() - chrono::Duration::days(RECENT_DAYS)).timestamp_micros();
    lines.retain(|l| l.at >= since && matches!(l.level, Some("warn" | "error")));
}

/// All sources' lines by time. `events::log*` writes one line to both `events.log` and its process's stderr log:
/// the per-process copy stays.
fn merge(scans: Vec<Scan>) -> Vec<Line> {
    let mut lines: Vec<Line> = scans.into_iter().flat_map(|s| s.lines).collect();
    let own: HashSet<String> = lines.iter().filter(|l| l.source != EVENTS_ID && l.timestamp.is_some()).map(|l| l.raw.clone()).collect();
    lines.retain(|l| l.source != EVENTS_ID || !own.contains(&l.raw));
    lines.sort_by_key(|l| l.at);
    lines
}

/// Masks credentials for the owner's own view.
fn redact_line(raw: &str) -> String { util::clip(&util::redact_secret_patterns(raw), MAX_LINE_CHARS) }

/// One line for the bundle, which leaves this machine: strongest masking, no personal paths or addresses, and no
/// message content (triage summaries, dry-run payloads).
fn share_line(raw: &str) -> String {
    let mut out = raw.to_string();
    for (pat, rep) in [
        (r"(?s)(Brain finished .*?\)):.*", "$1"),
        (r"(?s)(Would run local CLI .*?summary=).*", "$1<omitted>"),
        (r"(?s)(Would POST webhook:).*", "$1 <omitted>"),
    ] {
        out = util::replace(pat, &out, rep);
    }
    let home = util::home_dir().to_string_lossy().into_owned();
    if home.len() > 1 { out = out.replace(&home, "~"); }
    out = util::replace(r#"(?:/Users|/home|[A-Za-z]:\\+Users)[/\\]+[^/\\\s"'<>:]+"#, &out, "~");
    out = events::redact(&out, MAX_LINE_CHARS);
    util::replace(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", &out, "<email>").replace("```", "'''")
}

fn entry_json(l: &Line, text: String) -> Value {
    let lower = l.raw.to_ascii_lowercase();
    json!({
        "line_no": l.no, "source": l.source, "level": l.level, "timestamp": l.timestamp, "text": text,
        "hint": l.level.is_none() && HINT_WORDS.iter().any(|w| lower.contains(w)),
    })
}

/// `GET /api/logs/sources`: whitelisted log inventory with size, freshness and recent error / warning counts.
pub fn sources_api(root: &Path) -> Value {
    let mut scans: Vec<Scan> = SOURCES.iter().map(|spec| scan(root, spec, false)).collect();
    let items: Vec<Value> = SOURCES.iter().zip(&mut scans).map(|(spec, sc)| {
        retain_recent_issues(&mut sc.lines);
        json!({
            "id": spec.id, "file": spec.file, "stream": spec.stream, "daemon_key": spec.daemon_key,
            "exists": sc.exists, "size_bytes": sc.size, "updated_at": sc.modified.map(iso),
            "error_count": count(&sc.lines, "error"), "warn_count": count(&sc.lines, "warn"),
        })
    }).collect();
    let all = merge(scans);
    json!({
        "ok": true, "sources": items,
        "summary": {"total_errors": count(&all, "error"), "total_warnings": count(&all, "warn"), "window_days": RECENT_DAYS},
    })
}

/// `GET /api/logs/read?source=&limit=&level=&q=`: one source, or every source's recent warnings and errors
/// (`all_errors`). A query matches the redacted text, so it cannot probe for secrets.
pub fn read_api(root: &Path, source: &str, limit: usize, level: &str, query: &str) -> Http {
    let source = if source.trim().is_empty() { EVENTS_ID } else { source.trim() };
    let levels: &[&str] = match level.trim() {
        "" | "all" => &[],
        "warn" => &["warn", "error"],
        "error" => &["error"],
        other => return crate::base::http::error(400, format!("invalid log level: {other}")),
    };
    let all = source == ALL_ERRORS_ID;
    let specs: Vec<&LogSourceSpec> = SOURCES.iter().filter(|spec| all || spec.id == source).collect();
    let Some(file) = specs.first().map(|spec| if all { "state/*.log" } else { spec.file }) else {
        return crate::base::http::error(400, format!("unknown log source: {source}"));
    };
    let mut scans: Vec<Scan> = specs.iter().map(|spec| scan(root, spec, true)).collect();
    let (exists, truncated) = (scans.iter().any(|sc| sc.exists), scans.iter().any(|sc| sc.truncated));
    let (size, modified) = (scans.iter().map(|sc| sc.size).sum::<u64>(), scans.iter().filter_map(|sc| sc.modified).max());
    let mut lines = if all {
        scans.iter_mut().for_each(|sc| retain_recent_issues(&mut sc.lines));
        merge(scans)
    } else {
        scans.remove(0).lines
    };
    let (total, errors, warnings) = (lines.len(), count(&lines, "error"), count(&lines, "warn"));
    if !levels.is_empty() { lines.retain(|l| l.level.is_some_and(|v| levels.contains(&v))); }
    let query = query.trim().to_lowercase();
    let (matched, entries): (usize, Vec<Value>) = if query.is_empty() {
        let matched = lines.len();
        let entries = util::retained_tail(lines, limit.clamp(1, MAX_LIMIT)).iter().map(|l| entry_json(l, redact_line(&l.raw))).collect();
        (matched, entries)
    } else {
        let mut filtered: Vec<(Line, String)> = Vec::new();
        for l in lines {
            let red = redact_line(&l.raw);
            if red.to_lowercase().contains(&query) { filtered.push((l, red)); }
        }
        let matched = filtered.len();
        let entries = util::retained_tail(filtered, limit.clamp(1, MAX_LIMIT)).into_iter().map(|(l, red)| entry_json(&l, red)).collect();
        (matched, entries)
    };
    (200, json!({
        "ok": true, "source": source, "file": file, "exists": exists, "size_bytes": size, "updated_at": modified.map(iso),
        "truncated": truncated, "total_lines": total, "matched_lines": matched,
        "counts": {"error": errors, "warn": warnings}, "entries": entries,
    }))
}

/// `GET /api/logs/bundle`: markdown diagnostics report made to be shared (see [`share_line`]).
pub fn bundle_api(root: &Path) -> Value {
    let generated_at = util::iso_now();
    let info = crate::setup::settings::settings_info_json(root);
    let health = util::read_json(&root.join("state/health.json"));
    let sync = util::read_json(&root.join("state/sync_status.json"));
    let note = |v: &Value| if util::present(v) { format!(" — {}", share_line(&s(v))) } else { String::new() };
    let mut md = format!(
        "# Zeno Diagnostics Bundle\n\n- Generated: {generated_at}\n- Version: v{}\n- Platform: {} / {}\n- Mode: {}\n- Locale: {}\n- Workspace: {} domains, {} open todos, {} done todos\n",
        s(&info["version"]), s(&info["platform"]), s(&info["arch"]),
        if info["demo"] == true { "demo" } else { "live" }, s(&info["locale"]),
        info["domains_count"], info["todos_open"], info["todos_done"],
    );
    let mut section = |title: &str, rows: Vec<String>, empty: &str| {
        md.push_str(&format!("\n## {title}\n\n{}\n", if rows.is_empty() { empty.to_string() } else { rows.join("\n") }));
    };

    let alerts = events::array(&health["alerts"]).iter()
        .map(|a| format!("- [{}] `{}` ({}){}", s(&a["level"]), s(&a["key"]), s(&a["since"]), note(&a["message"]))).collect();
    section("Health Alerts", alerts, "None.");

    let daemons = match runtime::daemons(root) {
        Ok(rows) => rows.iter().map(|d| {
            let state = if d["running"] == true { format!("running (pid={})", s(&d["pid"])) } else if d["loaded"] == true { "loaded/idle".into() } else { "unloaded".into() };
            let exit = if d["last_exit"].is_null() { String::new() } else { format!(", last_exit={}", s(&d["last_exit"])) };
            format!("- `{}` ({}): {state}{exit}", s(&d["key"]), s(&d["title"]))
        }).collect(),
        Err(e) => vec![format!("Status unavailable: {}", share_line(&e))],
    };
    section("Background Services", daemons, "None reported.");

    // Status and first error only, never message content.
    let mut collectors: Vec<String> = sync["last_sync_at"].as_str().map(|t| format!("- Last sync: {t}")).into_iter().collect();
    collectors.extend(sync["sources"].as_object().into_iter().flatten().map(|(k, v)| {
        format!("- `{k}`: {}{}{}", s(&v["status"]), if v["stale"] == true { " (stale)" } else { "" }, note(&v["errors"][0]))
    }));
    section("Collector Sync Status", collectors, "None.");

    let runs = crate::engines::brain::recent_runs(root, 10).iter().map(|r| {
        format!("- {} | {} | {} | {}s{}", s(&r["at"]), s(&r["provider"]), if r["ok"] == true { "ok" } else { "failed" }, s(&r["duration_seconds"]), note(&r["error"]))
    }).collect();
    section("Recent AI Brain Runs", runs, "None.");

    let logs = SOURCES.iter().filter(|spec| spec.bundle).filter_map(|spec| {
        let sc = scan(root, spec, false);
        if sc.lines.is_empty() { return None; }
        let tail = util::retained_tail(sc.lines, if spec.id == EVENTS_ID { 60 } else { 40 });
        let text: Vec<String> = tail.iter().map(|l| share_line(&l.raw)).collect();
        Some(format!("### `{}` ({} bytes)\n\n```text\n{}\n```\n", spec.file, sc.size, text.join("\n")))
    }).collect();
    section("Recent Log Excerpts (Redacted)", logs, "No log files present.");

    json!({
        "ok": true, "generated_at": generated_at, "markdown": md,
        "filename": format!("zeno-diagnostics-{}.md", events::date()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, SecondsFormat, Utc};
    use std::fs;

    fn root() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("state")).unwrap();
        root
    }
    fn ago(minutes: i64) -> String { (Utc::now() - Duration::minutes(minutes)).to_rfc3339_opts(SecondsFormat::Secs, true) }
    fn read(root: &Path, source: &str, level: &str, q: &str) -> Value {
        let (st, v) = read_api(root, source, 100, level, q);
        assert_eq!(st, 200, "{v}");
        v
    }
    fn texts(v: &Value) -> Vec<&str> { v["entries"].as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap()).collect() }
    fn source<'a>(v: &'a Value, id: &str) -> &'a Value { v["sources"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap() }

    #[test]
    fn levels_are_structural_and_hints_are_display_only() {
        let root = root();
        let t = ago(1);
        fs::write(root.path().join("state/events.log"), [
            format!("[{t}] [info] sync ok: 失败 0, 10 errors fixed"),
            format!("[{t}] [warn] retry"),
            format!("[{t}] [error] Brain failed token=supersecretvalue123"),
            format!("[{t}] old line: 10 errors, failed"),
            format!("[{t}] old line"),
            "thread 'main' panicked at src/x.rs:1:2:".into(),
            "thread '<unnamed>' (4242) panicked at src/x.rs:1:2:".into(),
            "note: a thread 'x' panicked at noon".into(),
            "[error] no timestamp".into(),
        ].join("\n")).unwrap();
        let all = read(root.path(), "events", "all", "");
        let col = |k: &str| all["entries"].as_array().unwrap().iter().map(|e| e[k].clone()).collect::<Vec<_>>();
        assert_eq!(json!(col("level")), json!(["info", "warn", "error", null, null, "error", "error", null, null]));
        assert_eq!(json!(col("hint")), json!([false, false, false, true, false, false, false, true, true]));
        assert_eq!((&all["counts"], &all["total_lines"]), (&json!({"error": 3, "warn": 1}), &json!(9)));
        assert_eq!(read(root.path(), "events", "error", "")["matched_lines"], 3);
        assert_eq!(read(root.path(), "events", "warn", "")["matched_lines"], 4);
        // Secrets are neither shown nor searchable.
        assert!(!all.to_string().contains("supersecretvalue123"));
        assert_eq!(read(root.path(), "events", "all", "supersecretvalue123")["matched_lines"], 0);
        assert_eq!(texts(&read(root.path(), "events", "all", "BRAIN FAILED")).len(), 1);
    }

    #[test]
    fn aggregate_orders_by_instant_across_offsets_and_inherits_times() {
        let root = root();
        let at = |minutes: i64, offset: i32| (Utc::now() - Duration::minutes(minutes)).with_timezone(&chrono::FixedOffset::east_opt(offset * 3600).unwrap()).to_rfc3339_opts(SecondsFormat::Secs, false);
        fs::write(root.path().join("state/events.log"), format!("[{}] [error] third\n[{}] [error] first\nthread 'a' panicked at second:\n[{}] [warn] fourth\n", at(20, 9), at(40, -8), at(10, 0))).unwrap();
        // Before the first stamp: that stamp's time; after the last one: the file's mtime (now).
        fs::write(root.path().join("state/launchd-web.err.log"), format!("thread 'b' panicked at zero:\n[{}] boot\nthread 'c' panicked at last:\n", at(50, 5))).unwrap();
        // No stamp at all: mtime.
        fs::write(root.path().join("state/launchd-watch.err.log"), "thread 'd' panicked at old:\n").unwrap();
        fs::File::options().write(true).open(root.path().join("state/launchd-watch.err.log")).unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(15 * 60)).unwrap();
        let v = read(root.path(), ALL_ERRORS_ID, "all", "");
        let order: Vec<_> = texts(&v).iter().map(|t| t.trim_end_matches(':').rsplit(' ').next().unwrap().to_string()).collect();
        assert_eq!(order, ["zero", "first", "second", "third", "old", "fourth", "last"]);
        assert_eq!((&v["file"], &v["entries"][0]["timestamp"], &v["entries"][0]["source"]), (&json!("state/*.log"), &Value::Null, &json!("web_err")));
    }

    #[test]
    fn recent_window_and_dedup_apply_to_counts_and_the_aggregate() {
        let root = root();
        let (new, old) = (format!("[{}] [error] new", ago(5)), format!("[{}] [error] old", ago(8 * 24 * 60)));
        let warn = format!("[{}] [warn] only in events", ago(4));
        fs::write(root.path().join("state/events.log"), format!("{old}\n{new}\n{warn}\n")).unwrap();
        fs::write(root.path().join("state/launchd-web.err.log"), format!("{new}\n")).unwrap();
        let inv = sources_api(root.path());
        assert_eq!(inv["summary"], json!({"total_errors": 1, "total_warnings": 1, "window_days": 7}));
        assert_eq!((&source(&inv, "events")["error_count"], &source(&inv, "web_err")["error_count"]), (&json!(1), &json!(1)));
        assert_eq!(source(&inv, "watch_out")["exists"], false);
        let all = read(root.path(), ALL_ERRORS_ID, "all", "");
        assert_eq!((texts(&all), &all["counts"]), (vec![new.as_str(), warn.as_str()], &json!({"error": 1, "warn": 1})));
        assert_eq!(all["entries"][0]["source"], "web_err");
        assert_eq!(read(root.path(), "events", "all", "")["counts"]["error"], 2, "a single source counts its whole window");
    }

    #[test]
    fn line_numbers_are_real_when_the_file_is_truncated() {
        let root = root();
        let text: String = (1..=20_000).map(|n| if n % 10 == 0 { "\n".into() } else { format!("line {n} {}\n", "x".repeat(40)) }).collect();
        fs::write(root.path().join("state/events.log"), &text).unwrap();
        let v = read(root.path(), "events", "all", "");
        assert!(v["truncated"] == true && v["total_lines"].as_u64().unwrap() < 18_000);
        for e in v["entries"].as_array().unwrap() {
            assert!(e["text"].as_str().unwrap().starts_with(&format!("line {} ", e["line_no"])), "{e}");
        }
        assert_eq!(v["entries"][99]["line_no"], 19_999);
    }

    #[test]
    fn only_whitelisted_sources_and_known_levels_are_read() {
        let root = root();
        assert_eq!(read_api(root.path(), "../config/brain.json", 100, "all", "").0, 400);
        assert_eq!(read_api(root.path(), "events", 100, "fatal", "").0, 400);
        let v = read(root.path(), "events", "all", "");
        assert!(v["exists"] == false && v["updated_at"].is_null() && v["entries"] == json!([]));
    }

    #[test]
    fn bundle_is_safe_to_share() {
        let root = root();
        let (r, t, home) = (root.path(), ago(1), util::home_dir().display().to_string());
        let lines = [
            format!("[{t}] Brain finished agy (x) in 3s (domain=work, event_id=e1): SUMMARYLEAK (a): b"),
            format!("[{t}] [info] [DRY-RUN] Would run local CLI agy (domain=work, source=s, event_id=e2, summary={{\"t\":\"PAYLOADLEAK\"}})"),
            format!("[{t}] [info] [DRY-RUN] Would POST webhook: {{\"summary\":\"HOOKLEAK\"}}"),
            format!("[{t}] [error] open {home}/ZenoData/x and /{}/somebody/y failed for bob@example.com token=supersecretvalue123", "Users"), // Split: the export's leak scan rejects home paths.
            "``` # not a heading".into(),
        ];
        fs::write(r.join("state/events.log"), lines.join("\n")).unwrap();
        fs::write(r.join("state/launchd-web.err.log"), format!("[{t}] [error] bind failed\n")).unwrap();
        for f in ["launchd-reminders.out.log", "chat_actions.log", "init-root.log"] { fs::write(r.join("state").join(f), "TITLELEAK\n").unwrap(); }
        util::write_json(&r.join("state/health.json"), &json!({"alerts": [{"level": "error", "key": "k", "since": t, "message": format!("{home}/z ALERTTEXT carol@example.com")}]})).unwrap();
        util::write_json(&r.join("state/sync_status.json"), &json!({"sources": {"work-mail": {"status": "error", "errors": ["login dave@example.com password=\"my secret pass\""]}}})).unwrap();
        util::append_jsonl(&r.join("state/brain_runs.jsonl"), &[json!({"at": t, "provider": "agy", "ok": false, "summary": "RUNLEAK", "error": format!("no file {home}/q")})]).unwrap();
        let bundle = bundle_api(r);
        let md = bundle["markdown"].as_str().unwrap();
        for leak in ["LEAK", &home, "somebody", "@example.com", "supersecretvalue123", "secret pass"] { assert!(!md.contains(leak), "{leak}: {md}"); }
        for kept in ["Brain finished agy (x)", "Would run local CLI", "~/ZenoData/x", "<email>", "bind failed", "ALERTTEXT", "`work-mail`: error", "no file ~/q"] {
            assert!(md.contains(kept), "{kept}: {md}");
        }
        assert_eq!(md.matches("```").count(), 4, "two fenced logs: {md}");
    }
}
