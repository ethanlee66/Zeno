//! The event log, `config/events.json`, `state/event_state.json` and local notifications.
pub mod schedules;

use crate::base::{config::Domains, runtime, sources, util::{self, Result, s}};
use chrono::{DateTime, FixedOffset, Local, TimeZone, Timelike};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs::OpenOptions, io::Write, path::Path};

pub use crate::base::util::redact;
pub(crate) use crate::base::util::mask;

pub fn array(v: &Value) -> &[Value] { v.as_array().map(Vec::as_slice).unwrap_or(&[]) }
pub fn object(v: &Value) -> Value { if v.is_object() { v.clone() } else { json!({}) } }
pub fn integer(v: &Value, default: i64) -> i64 { s(v).parse().unwrap_or(default) }
pub fn date() -> String { Local::now().format("%Y-%m-%d").to_string() }
pub(crate) fn iso(t: DateTime<FixedOffset>) -> String { t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false) }
pub fn parse_time(value: &Value) -> Option<DateTime<FixedOffset>> {
    crate::base::timestamps::parse(value).and_then(|t| DateTime::from_timestamp_micros(t.micros)).map(|t| t.with_timezone(&Local).fixed_offset())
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
pub(crate) fn read_config_doc(root: &Path) -> Result<std::result::Result<Option<Value>, crate::base::http::Http>> {
    let path = root.join("config/events.json");
    if !path.is_file() { return Ok(Ok(None)); }
    let bytes = util::read(&path)?;
    Ok(match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) if v.is_object() => Ok(Some(v)),
        Ok(_) => Err(crate::base::http::error_tr(root, 422, "events_config_malformed", &[("error", "not a JSON object")])),
        Err(e) => Err(crate::base::http::error_tr(root, 422, "events_config_malformed", &[("error", &e.to_string())])),
    })
}

/// `config/events.json` for a read-modify-write; the caller holds `events-config.lock`. The current file is backed
/// up first; a missing file starts from the embedded example; a malformed one is refused (see [`read_config_doc`]).
pub(crate) fn config_doc_for_write(root: &Path) -> Result<std::result::Result<Value, crate::base::http::Http>> {
    Ok(match read_config_doc(root)? {
        Err(resp) => Err(resp),
        Ok(Some(doc)) => {
            let _ = util::backup(root, "events", &util::read(&root.join("config/events.json"))?);
            Ok(doc)
        }
        Ok(None) => Ok(crate::base::config::example("events").and_then(|raw| serde_json::from_str::<Value>(raw).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))),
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

/// How long `prescreen` and `catchup` wait for `router.lock`: a tick may hold it during several AI runs.
pub const LOCK_WAIT_SECS: f64 = 300.0;

/// Every configured stream as the console lists it (`enabled` = its connection and the stream are both on).
pub fn feishu_stream_rows(root: &Path, reg: &Domains) -> Vec<Value> {
    let Ok((_, cols)) = sources::load(root, reg) else { return vec![] };
    cols.iter().filter(|c| c.kind == "feishu").flat_map(|c| sources::feishu_streams(&c.config).iter().map(|st| json!({
        "enabled": c.enabled() && st["enabled"] == true, "domain": c.domain, "profile": s(&c.config["profile"]).trim(),
        "event_key": s(&st["event_key"]), "as": st["as"].as_str().unwrap_or("auto"), "note": s(&st["note"]),
    }))).collect()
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
