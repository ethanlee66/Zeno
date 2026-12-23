//! Deterministic event guards and desktop reminders. Webhooks are sent only by explicit router modes.
pub mod dream;
pub mod guards;
pub mod health;
pub mod housekeeping;
pub mod reminders;
pub mod schedules;
pub mod stream;
pub mod tick;
pub mod wecom_stream;

use crate::{config::Domains, runtime, util::{self, Result, s}};
use chrono::{DateTime, FixedOffset, Local, TimeZone, Timelike};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs::OpenOptions, io::Write, path::Path, time::Duration};

pub fn array(v: &Value) -> &[Value] { v.as_array().map(Vec::as_slice).unwrap_or(&[]) }
pub fn object(v: &Value) -> Value { if v.is_object() { v.clone() } else { json!({}) } }
pub fn integer(v: &Value, default: i64) -> i64 { s(v).parse().unwrap_or(default) }
pub fn date() -> String { Local::now().format("%Y-%m-%d").to_string() }
pub(crate) fn iso(t: DateTime<FixedOffset>) -> String { t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false) }
pub fn parse_time(value: &Value) -> Option<DateTime<FixedOffset>> {
    crate::timestamps::parse(value).and_then(|t| DateTime::from_timestamp_micros(t.micros)).map(|t| t.with_timezone(&Local).fixed_offset())
}
pub fn active_hours(cfg: &Value) -> (u32, u32) {
    (
        integer(&cfg["triage_prescreen"]["active_hours"][0], 8).clamp(0, 23) as u32,
        integer(&cfg["triage_prescreen"]["active_hours"][1], 23).clamp(0, 23) as u32,
    )
}
pub(crate) fn in_active_hours(cfg: &Value, now: i64) -> bool {
    let (start, end) = active_hours(cfg);
    Local.timestamp_opt(now, 0).single().is_none_or(|t| (start..=end).contains(&t.hour()))
}
pub fn default_domain(reg: &Domains) -> &str { &reg.default_domain().id }
pub fn message_domain(reg: &Domains, raw: &Value) -> Option<String> {
    if !util::present(raw) { Some(default_domain(reg).into()) } else { reg.message_domain(&s(raw)) }
}
/// The masking of [`redact`] alone: line breaks and length are kept.
pub(crate) fn mask(raw: &str) -> String {
    // URL paths first: the shared table's userinfo mask changes the host part.
    let out = util::replace(r#"(https?://(?:<redacted>@)?[^/\s\"'<>]+)/(?!<redacted>)[^\s\"'<>]*"#, raw, "$1/<redacted>");
    util::replace(r"[A-Za-z0-9_\-]{32,}", &util::redact_secret_patterns(&out), "<redacted>")
}
pub fn redact(raw: &str, limit: usize) -> String {
    let out = util::clean(&mask(raw));
    if out.chars().count() > limit { format!("{}...", out.chars().take(limit.saturating_sub(3)).collect::<String>()) } else { out }
}
/// `[<iso ts>] [info|warn|error] message`: the line format of `state/events.log` and every service's stderr log
/// (`logs.rs` reads the level back from it).
fn level_line(level: &str, message: &str) -> String { format!("[{}] [{level}] {message}", util::iso_now()) }
/// A levelled line on stderr only, for binaries with no usable data root yet (or no longer).
pub fn eprint(level: &str, message: &str) { eprintln!("{}", level_line(level, message)); }
fn write_log(root: &Path, level: &str, message: &str) {
    let line = level_line(level, message);
    eprintln!("{line}");
    let path = root.join("state/events.log");
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) { let _ = writeln!(f, "{line}"); }
}
/// Normal progress, owner actions, busy / deferred / coalesced work.
pub fn log(root: &Path, message: &str) { write_log(root, "info", message) }
/// Degraded: will retry, a fallback was used, something was dropped or skipped.
pub fn log_warn(root: &Path, message: &str) { write_log(root, "warn", message) }
/// Something the owner relies on did not complete.
pub fn log_error(root: &Path, message: &str) { write_log(root, "error", message) }
pub fn event_id(kind: &str, domain: &str, ids: impl IntoIterator<Item = String>) -> String {
    let ids: BTreeSet<_> = ids.into_iter().collect();
    util::sha256(format!("{kind}|{domain}|{}", ids.into_iter().collect::<Vec<_>>().join("\n")), 20)
}
/// Reads `config/events.json` as a JSON object (`None` when the file is missing). A file that exists but is not a
/// JSON object becomes a 422 reply: writers must refuse rather than replace a file the owner may be hand-editing.
pub(crate) fn read_config_doc(root: &Path) -> Result<std::result::Result<Option<Value>, crate::api::Http>> {
    let path = root.join("config/events.json");
    if !path.is_file() { return Ok(Ok(None)); }
    let bytes = util::read(&path)?;
    Ok(match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) if v.is_object() => Ok(Some(v)),
        Ok(_) => Err(crate::api::error_tr(root, 422, "events_config_malformed", &[("error", "not a JSON object")])),
        Err(e) => Err(crate::api::error_tr(root, 422, "events_config_malformed", &[("error", &e.to_string())])),
    })
}

/// `config/events.json` for a read-modify-write; the caller holds `events-config.lock`. The current file is backed
/// up first; a missing file starts from the embedded example; a malformed one is refused (see [`read_config_doc`]).
pub(crate) fn config_doc_for_write(root: &Path) -> Result<std::result::Result<Value, crate::api::Http>> {
    Ok(match read_config_doc(root)? {
        Err(resp) => Err(resp),
        Ok(Some(doc)) => {
            let _ = util::backup(root, "events", &util::read(&root.join("config/events.json"))?);
            Ok(doc)
        }
        Ok(None) => Ok(crate::config::example("events").and_then(|raw| serde_json::from_str::<Value>(raw).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))),
    })
}

/// Locked read-modify-write of `state/event_state.json`, preserving all keys owned by other callers.
pub(crate) fn update_state(root: &Path, f: impl FnOnce(&mut Value)) -> Result<()> {
    let _lock = util::Lock::acquire(root, "event-state.lock")?;
    let path = root.join("state/event_state.json");
    let mut state = object(&util::read_json_opt(&path)?.unwrap_or_default());
    f(&mut state);
    util::write_json(&path, &state)
}
pub fn notify(root: &Path, message: &str, title: &str, subtitle: &str) {
    match runtime::supervisor("POST", "/notify", Some(&json!({"title": title, "subtitle": subtitle, "body": message})), 3) {
        Some(Ok((st, _))) if (200..300).contains(&st) => return,
        Some(Ok((st, _))) => log_warn(root, &format!("Supervisor notify failed: HTTP {st}")),
        Some(Err(e)) => log_warn(root, &format!("Supervisor notify failed: {}", redact(&e, 120))),
        None => {}
    }
    if cfg!(target_os = "macos") {
        let out = runtime::run(root, &runtime::strings(&[
            "osascript", "-e", "on run argv",
            "-e", "display notification (item 1 of argv) with title (item 2 of argv) subtitle (item 3 of argv)",
            "-e", "end run", "--", message, title, subtitle,
        ]), 5.0, None, None);
        if out.code != 0 { log_error(root, &format!("Local notification failed: {}", redact(&out.stderr, 120))); }
    }
}
pub fn dispatch(root: &Path, cfg: &Value, domain: &str, source: &str, summary: &Value, id: Option<&str>, dry: bool) -> bool {
    crate::brain::dispatch(root, cfg, domain, source, summary, id, dry)
}
pub fn webhook(root: &Path, cfg: &Value, domain: &str, source: &str, summary: &Value, id: Option<&str>, dry: bool) -> bool {
    dispatch(root, cfg, domain, source, summary, id, dry)
}

/// Harvests finished task sessions, then (coding loop on) queues their verification; if queuing fails the owner
/// still gets the original "session finished" notification instead of silence.
/// Full-auto mode (design task-sessions.md §15): the auto queue is pumped after every harvest (a slot may be free).
pub(crate) fn harvest_and_enqueue(root: &Path, dry: bool) -> Option<Value> {
    let out = harvest_and_enqueue_inner(root, dry);
    if !dry { crate::auto_mode::tick(root); }
    out
}

fn harvest_and_enqueue_inner(root: &Path, dry: bool) -> Option<Value> {
    let h = match crate::proposals::harvest_finished_sessions(root, dry) {
        Ok(h) => h,
        Err(e) => { log_error(root, &format!("Session harvest failed: {}", redact(&e, 160))); return None; }
    };
    if !dry { after_harvest(root, array(&h["harvested"])); }
    Some(h)
}

/// One card's harvest with every post-harvest hook (design chat-subagents.md §3.1), the same path as the periodic
/// harvest: probe its runner, persist the result when the session finished, run [`after_harvest`], pump the auto
/// queue. Returns the harvest row, or `None` (still running, unreachable, not a harvest target, or another process
/// harvested it first: `persist_harvest` is idempotent under the card lock, whoever writes `harvested_at` first runs
/// the hooks). `snap`: a snapshot the caller already polled.
pub fn harvest_one_with_hooks(root: &Path, domain: &str, id: &str, snap: Option<crate::runners::SessionSnapshot>) -> Option<Value> {
    let p = crate::proposals::read_proposal(root, domain, id).ok().flatten()?;
    let snap = match snap { Some(s) => s, None => crate::proposals::probe_session(root, &p)? };
    let row = crate::proposals::harvest_probed(root, &p, &snap, false)?;
    after_harvest(root, std::slice::from_ref(&row));
    crate::auto_mode::tick(root);
    Some(row)
}

/// Immediate post-harvest hooks for one harvest row (design-ready git check + auto-mode confirmation marker).
/// Returns `Some((domain, pid))` when the card is ready for a task-group join check.
pub(crate) fn after_harvest_immediate(root: &Path, row: &Value) -> Option<(String, String)> {
    let (domain, pid) = (s(&row["domain"]), s(&row["proposal_id"]));
    if row["design_ready"] == true {
        crate::verify::design::on_design_ready(root, &domain, &pid);
        return None;
    }
    if row["session_failed"] != true
        && let Ok(Some(doc)) = crate::proposals::read_proposal(root, &domain, &pid)
    {
        crate::auto_mode::after_review(root, &doc, "ready");
    }
    Some((domain, pid))
}

/// Post-harvest hooks for harvest rows (`proposals::harvest_probed`): design plans ready for review, auto-mode
/// confirmation marking, and task-group joins.
pub(crate) fn after_harvest(root: &Path, rows: &[Value]) {
    let joinable: Vec<_> = rows.iter().filter_map(|row| after_harvest_immediate(root, row)).collect();
    for (domain, pid) in joinable { crate::task_groups::check_join(root, &domain, &pid); }
}

#[derive(Clone, Default)]
pub struct Options {
    pub mode: String, pub session: Option<String>, pub dry_run: bool, pub seed: bool, pub force: bool, pub skip_sync: bool,
    /// `tick`: the supervisor watches every `wechat_watch_files` path and the queue directory / one of them changed.
    pub wechat_watched: bool, pub wechat_changed: bool,
}

/// How long `prescreen` and `catchup` wait for `router.lock`: a tick may hold it during several AI runs.
pub const LOCK_WAIT_SECS: f64 = 300.0;

pub fn run(root: &Path, options: &Options) -> Result<Value> {
    let cfg = util::read_json_opt(&root.join("config/events.json"))?.unwrap_or_default();
    match options.mode.as_str() {
        "health" => return health::update(root, &cfg, None, None, None, false),
        "feishu-stream" => return stream::run(root),
        "wecom-stream" => return wecom_stream::run(root),
        "tick" => return tick::run(root, &cfg, options),
        "feishu-bot" => return crate::bot::run_daemon(root, options.dry_run),
        "housekeeping" => return housekeeping::run(root, &cfg, options),
        "memory-dream" => return dream::run(root, &cfg, options),
        "runner-worker" => {
            let sid = options.session.as_deref().unwrap_or("").trim();
            return crate::runners::run_worker(root, sid);
        }
        "reminders" => {
            let mut res = reminders::check(root, Local::now().fixed_offset(), options.dry_run)?;
            if let Some(h) = harvest_and_enqueue(root, options.dry_run) { res["sessions_harvested"] = h["harvested"].clone(); }
            // Task-group backstop: joins missed by a hook, deliveries a running chat turn held back.
            if !options.dry_run { res["task_groups"] = crate::task_groups::tick(root); }
            // Source-message attachments: copy / download for open todos, then cache + retention cleanup.
            res["attachments"] = crate::attachments::tick(root, options.dry_run);
            health::update(root, &cfg, None, None, None, false)?;
            if !options.dry_run && let Err(e) = crate::merge_watch::scan(root, false) {
                log_error(root, &format!("Merge watch failed: {}", redact(&e, 160)));
            }
            return Ok(res);
        }
        _ => {}
    }
    if !matches!(options.mode.as_str(), "catchup" | "prescreen") { return Err("unknown router mode".into()); }
    let lock = util::Lock::wait(&root.join("state/locks/router.lock"), LOCK_WAIT_SECS)?;
    let mut guard = guards::Guard::new(root, &cfg, options);
    let result = if lock.is_none() {
        Ok(json!({"ok": true, "busy": true}))
    } else {
        if options.mode == "prescreen" {
            let _ = harvest_and_enqueue(root, options.dry_run);
        }
        if options.mode == "catchup" { guard.catchup() } else { guard.prescreen() }
    };
    if options.mode == "prescreen" {
        if let Err(e) = reminders::check(root, Local::now().fixed_offset(), options.dry_run) { log_error(root, &format!("Due reminders failed: {}", redact(&e, 160))); }
    }
    if let Err(e) = health::update(root, &cfg, None, None, guard.sync_summary().as_ref(), !options.dry_run) {
        log_error(root, &format!("Health update failed: {}", redact(&e, 160)));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_are_order_independent_and_logs_strip_secrets() {
        assert_eq!(event_id("x", "a", ["2".into(), "1".into(), "1".into()]), event_id("x", "a", ["1".into(), "2".into()]));
        let r = redact("https://relay.example/hooks/secret-token access_token=abc12345 Bearer abcdef123456", 500);
        assert!(!r.contains("secret-token") && !r.contains("abc12345") && !r.contains("abcdef123456"));
    }
}
