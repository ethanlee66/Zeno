use crate::base::{events::{array, integer, iso, notify, object, parse_time, redact}, i18n, util::{self, Result, s}};
use chrono::{DateTime, FixedOffset, Local};
use serde_json::{Value, json};
use std::path::Path;

/// A `network` / `other` source alert (and `zeno_sync`) needs this many failed runs in a row ...
const FAILING_RUNS: i64 = 3;
/// ... over at least this long: one source may be synced every minute.
const FAILING_SECS: i64 = 30 * 60;
/// A brain failure streak without any new error for this long is stale and clears automatically.
const BRAIN_STALE_SECS: i64 = 24 * 3600;
/// A dismissed config warning comes back after this long while its cause remains.
const CONFIG_DISMISS_SECS: i64 = 7 * 24 * 3600;

pub fn update(root: &Path, cfg: &Value, webhook_ok: Option<bool>, webhook_error: Option<&str>, sync_result: Option<&Value>, send_notifications: bool) -> Result<Value> {
    update_at(root, cfg, webhook_ok, webhook_error, sync_result, send_notifications, Local::now().fixed_offset())
}

/// Refreshes `state/health.json` after AI engine config changes; resets the failure streak when `reset_failures` is set.
pub fn on_brain_config_saved(root: &Path, reset_failures: bool) -> Result<Value> {
    let now = Local::now().fixed_offset();
    let cfg = util::read_json(&root.join("config/events.json"));
    update_inner(root, &cfg, None, None, None, false, reset_failures, now)
}

/// Dismisses one active health alert by key without silencing future failures.
/// - `brain_failing`: resets `consecutive_failures` to 0 so the alert clears until 2 new failures occur.
/// - `source:<name>`: resets `bad_runs` / `bad_since` while keeping `checked_at` so unchanged snapshots stay quiet.
/// - Config warnings have no failure count: they stay away for `CONFIG_DISMISS_SECS`.
///
/// `dismissed.<key>` = `{at, since}` is kept until the cause is gone, so an alert that comes back without a recovery in
/// between is the same episode and `should_notify` does not raise it as a new one.
pub fn dismiss(root: &Path, key: &str) -> Result<Value> {
    dismiss_at(root, key, Local::now().fixed_offset())
}

fn dismiss_at(root: &Path, key: &str, now: DateTime<FixedOffset>) -> Result<Value> {
    let key = key.trim();
    if key.is_empty() { return Err("alert key is required".into()); }
    let path = root.join("state/health.json");
    let stamp = iso(now);
    let Some(lock) = util::Lock::wait(&root.join("state/health.lock"), 30.0)? else { return Err("health lock busy".into()) };
    let mut health = object(&util::read_json(&path));
    if key == "brain_failing" {
        for slot in ["brain", "webhook"] {
            if let Some(obj) = health.get_mut(slot).and_then(Value::as_object_mut) {
                obj.insert("consecutive_failures".into(), json!(0));
            }
        }
    } else if let Some(name) = key.strip_prefix("source:") {
        if let Some(src) = health.get_mut("sources").and_then(|v| v.get_mut(name)).and_then(Value::as_object_mut) {
            src.insert("bad_runs".into(), json!(0));
            src.insert("bad_since".into(), Value::Null);
            src.insert("kind".into(), Value::Null);
        }
    }
    if let Some(since) = array(&health["alerts"]).iter().find(|a| a["key"] == key).map(|a| a["since"].clone()) {
        let mut dismissed = object(&health["dismissed"]);
        dismissed[key] = json!({"at": stamp, "since": since});
        health["dismissed"] = dismissed;
    }
    let next_alerts: Vec<Value> = array(&health["alerts"]).iter().filter(|a| a["key"] != key).cloned().collect();
    health["alerts"] = json!(next_alerts);
    health["updated_at"] = json!(stamp);
    util::write_json(&path, &health)?;
    drop(lock);
    Ok(health)
}

fn recently_dismissed(entry: &Value, now: DateTime<FixedOffset>) -> bool {
    parse_time(&entry["at"]).is_some_and(|t| (now - t).num_seconds() < CONFIG_DISMISS_SECS)
}

fn disabled_source_keys(root: &Path) -> std::collections::HashSet<String> {
    let mut keys = std::collections::HashSet::new();
    if !root.join("config/sources.json").is_file() { return keys; }
    let Ok(reg) = crate::data::todos::Todos::new(root).registry() else { return keys };
    let Ok((sdoc, cols)) = crate::base::sources::load(root, &reg) else { return keys };
    for c in cols {
        if !c.enabled() { keys.insert(c.source_key); }
    }
    if sdoc["wechat"]["enabled"] == false { keys.insert("wechat".into()); }
    keys
}

fn update_at(root: &Path, cfg: &Value, webhook_ok: Option<bool>, webhook_error: Option<&str>, sync_result: Option<&Value>, send_notifications: bool, now: DateTime<FixedOffset>) -> Result<Value> {
    update_inner(root, cfg, webhook_ok, webhook_error, sync_result, send_notifications, false, now)
}

#[allow(clippy::too_many_arguments)]
fn update_inner(
    root: &Path, cfg: &Value, webhook_ok: Option<bool>, webhook_error: Option<&str>,
    sync_result: Option<&Value>, send_notifications: bool, reset_brain_failures: bool, now: DateTime<FixedOffset>,
) -> Result<Value> {
    let path = root.join("state/health.json");
    let stamp = iso(now);
    let Some(lock) = util::Lock::wait(&root.join("state/health.lock"), 30.0)? else { return Err("health lock busy".into()) };
    let mut health = object(&util::read_json(&path));
    let brain_cfg = crate::engines::brain::load(root, cfg).map(|(_, c)| c).unwrap_or_default();
    let runner_label = crate::engines::brain::runner_label(&brain_cfg);
    let prev = if health["brain"].is_object() { &health["brain"] } else { &health["webhook"] };
    let (prev_mode, prev_provider, prev_label) = (s(&prev["mode"]), s(&prev["provider"]), s(&prev["label"]));
    let engine_changed = (!prev_mode.is_empty() && prev_mode != brain_cfg.mode)
        || (!prev_provider.is_empty() && prev_provider != brain_cfg.provider)
        || (!prev_label.is_empty() && prev_label != runner_label);
    // Another engine starts with a clean record.
    let prev = if engine_changed { &Value::Null } else { prev };
    let mut wh = json!({
        "mode": brain_cfg.mode, "provider": brain_cfg.provider, "label": runner_label,
        "last_ok_at": prev["last_ok_at"], "last_error": prev["last_error"],
        "last_error_at": prev["last_error_at"], "consecutive_failures": integer(&prev["consecutive_failures"], 0),
    });
    let last_failure = parse_time(&wh["last_error_at"]).or_else(|| {
        array(&health["alerts"]).iter().find(|a| a["key"] == "brain_failing").and_then(|a| parse_time(&a["since"]))
    });
    let stale = integer(&wh["consecutive_failures"], 0) > 0 && last_failure.is_some_and(|t| (now - t).num_seconds() >= BRAIN_STALE_SECS);
    let brain_recovered = webhook_ok == Some(true) || engine_changed || brain_cfg.mode == "disabled" || reset_brain_failures || stale;
    if brain_recovered { wh["consecutive_failures"] = json!(0); }
    match webhook_ok {
        Some(true) => { wh["last_ok_at"] = json!(stamp); wh["consecutive_failures"] = json!(0); }
        Some(false) => {
            wh["last_error"] = json!(redact(webhook_error.unwrap_or("unknown error"), 160));
            wh["last_error_at"] = json!(stamp);
            wh["consecutive_failures"] = json!(integer(&wh["consecutive_failures"], 0) + 1);
        }
        None => {}
    }
    health["brain"] = wh.clone();
    health["webhook"] = wh.clone();
    // Written by versions that still had the brief feature.
    if let Some(o) = health.as_object_mut() { o.remove("brief"); o.remove("sources_synced_at"); }

    let sync = util::read_json(&root.join("state/sync_status.json"));
    let disabled_cfg = disabled_source_keys(root);
    let since = |prev: &Value, bad: i64| if bad == 0 { Value::Null } else if util::present(&prev["bad_since"]) { prev["bad_since"].clone() } else { json!(stamp) };
    let mut sources = object(&health["sources"]);
    crate::base::legacy::migrate_key(&mut sources, "zeno_sync");
    if let Some(sync_sources) = sync["sources"].as_object() {
        if let Some(map) = sources.as_object_mut() {
            map.retain(|k, _| k == "zeno_sync" || sync_sources.get(k).is_some_and(Value::is_object));
        }
        for (name, info) in sync_sources.iter().filter(|(_, v)| v.is_object()) {
            // Only a source this run synced counts: the others still show their previous result.
            let checked = if util::present(&info["checked_at"]) { &info["checked_at"] } else { &sync["last_sync_at"] };
            let fresh = util::present(checked) && *checked != sources[name]["checked_at"];
            let status = if disabled_cfg.contains(name) { "disabled" } else { info["status"].as_str().unwrap_or("unknown") };
            let stale = status != "disabled" && info["stale"] == true;
            let (mut bad, mut err) = (integer(&sources[name]["bad_runs"], 0), sources[name]["last_error"].clone());
            let ok = status == "disabled" || (status == "ok" && !stale);
            if status == "disabled" || (fresh && ok) { bad = 0; err = Value::Null; }
            else if fresh {
                bad += 1;
                err = json!(array(&info["errors"]).first().or_else(|| array(&info["warnings"]).first())
                    .map(|e| redact(&s(e), 160)).unwrap_or_else(|| if stale { "stale".into() } else { format!("status={status}") }));
            }
            let kind = source_kind(info);
            sources[name] = json!({"status": if stale && status == "ok" { "stale" } else { status }, "bad_runs": bad, "bad_since": since(&sources[name], bad), "checked_at": checked, "last_error": err,
                "kind": if ok { Value::Null } else { json!(kind) }});
        }
    }
    if let Some(res) = sync_result {
        sources["zeno_sync"] = if res["ok"] != false { json!({"status": "ok", "bad_runs": 0, "bad_since": null, "last_error": null, "kind": null}) }
            else { json!({"status": "error", "bad_runs": integer(&sources["zeno_sync"]["bad_runs"], 0) + 1, "bad_since": since(&sources["zeno_sync"], 1), "last_error": redact(&s(&res["error"]), 160), "kind": "other"}) };
    }

    let agy_warning = crate::engines::brain::providers::agy_mcp_binding_warning(&brain_cfg);
    let mut dismissed = object(&health["dismissed"]);
    if let Some(map) = dismissed.as_object_mut() {
        map.retain(|key, _| match key.strip_prefix("source:") {
            Some(name) => sources.get(name).is_some_and(|src| !matches!(src["status"].as_str(), Some("ok" | "disabled"))),
            None if key == "brain_failing" => !brain_recovered,
            None => key == "agy_global_mcp_unbound" && agy_warning.is_some(),
        });
    }
    let mut alerts = vec![];
    let mut add = |key: String, kind: &str, level: &str, message: String| {
        let since = array(&health["alerts"]).iter().find(|a| a["key"] == key).map(|a| a["since"].clone()).filter(util::present)
            .or_else(|| Some(dismissed[&key]["since"].clone()).filter(util::present)).unwrap_or_else(|| json!(stamp));
        alerts.push(json!({"key": key, "kind": kind, "level": level, "message": message, "since": since}));
    };
    let failures = integer(&wh["consecutive_failures"], 0);
    if brain_cfg.mode != "disabled" && failures >= 2 {
        let msg = i18n::t(root, "health.brain_failing", &[("runner", &runner_label), ("n", &failures.to_string()), ("error", &redact(&s(&wh["last_error"]), 60))]);
        add("brain_failing".into(), "brain", "error", msg);
    }
    if let Some(msg) = agy_warning && !recently_dismissed(&dismissed["agy_global_mcp_unbound"], now) {
        add("agy_global_mcp_unbound".into(), "config", "warn", msg);
    }
    let mut names: Vec<_> = sources.as_object().unwrap().keys().collect();
    names.sort();
    for name in names {
        let src = &sources[name];
        let bad = integer(&src["bad_runs"], 0);
        let kind = src["kind"].as_str().filter(|k| matches!(*k, "auth" | "setup" | "network")).unwrap_or("other");
        let (n, error, status) = (bad.to_string(), redact(&s(&src["last_error"]), 80), s(&src["status"]));
        let args: [(&str, &str); 4] = [("name", name), ("n", &n), ("error", &error), ("status", &status)];
        let (level, threshold, key) = match kind {
            "auth" => ("error", 1, "health.source_auth"),
            "setup" => ("error", 1, "health.source_setup"),
            "network" => ("warn", FAILING_RUNS, "health.source_offline"),
            _ => ("warn", FAILING_RUNS, "health.source_failing"),
        };
        let lasting = threshold == 1 || parse_time(&src["bad_since"]).is_some_and(|t| (now - t).num_seconds() >= FAILING_SECS);
        if bad >= threshold && lasting { add(format!("source:{name}"), kind, level, i18n::t(root, key, &args)); }
    }

    let (mut throttle, mut to_notify) = (object(&health["notify_throttle"]), vec![]);
    if send_notifications {
        for a in &alerts {
            let (key, kind, level, since) = (s(&a["key"]), s(&a["kind"]), s(&a["level"]), s(&a["since"]));
            let sig = format!("{kind}:{level}");
            if should_notify(&throttle[&key], &sig, &since, &level, &kind, now) {
                throttle[&key] = json!({"at": stamp, "sig": sig, "since": since});
                to_notify.push(s(&a["message"]));
            }
        }
    }
    health["sources"] = sources;
    health["alerts"] = json!(alerts);
    health["dismissed"] = dismissed;
    health["notify_throttle"] = throttle;
    health["updated_at"] = json!(stamp);
    util::write_json(&path, &health)?;
    drop(lock);
    for msg in to_notify { notify(root, &msg, "Zeno", ""); }
    Ok(health)
}

/// Classifies a failing `sync_status` source as `auth` (needs the owner), `setup` (a one-time step on this computer
/// needs the owner, no password or token), `network` (expected outage, e.g. off the
/// intranet) or `other`, from structured collector fields only: `error_kind` (`auth` | `setup` | `network`), else the mail-style
/// `api_status` codes. Error text is never parsed (it is not standardized). `credential_missing` stays `other` (often
/// never configured).
pub(crate) fn source_kind(info: &Value) -> &'static str {
    match (s(&info["error_kind"]).as_str(), s(&info["api_status"]).as_str()) {
        ("auth", _) | (_, "auth_failed" | "access_disabled") => "auth",
        ("setup", _) => "setup",
        ("network", _) | (_, "dns_error") => "network",
        _ => "other",
    }
}

/// Whether an alert should raise a desktop notification now. `entry` is its `notify_throttle` record
/// (`{at, sig, since}`; a bare timestamp string from older versions counts as already notified for the current
/// `since` at level warn, so upgrading causes no burst while an alert that is now an error notifies once). Network alerts wait until the outage is 24 h old; then an alert
/// notifies on first appearance, when its cause / level changes, on a new episode (at most hourly, to damp flapping)
/// and, for errors, once a day while it persists.
fn should_notify(entry: &Value, sig: &str, since: &str, level: &str, kind: &str, now: DateTime<FixedOffset>) -> bool {
    let older = |t: &Value, hours: i64| parse_time(t).is_none_or(|t| (now - t).num_seconds() >= hours * 3600);
    if kind == "network" && parse_time(&json!(since)).is_none_or(|t| (now - t).num_seconds() < 24 * 3600) { return false; }
    let (at, entry_sig, entry_since) = match entry {
        Value::Null => return true,
        // Source alerts were always warnings before kinds existed; other keys kept their level.
        Value::String(at) => (json!(at), if matches!(kind, "auth" | "network" | "other") { format!("{kind}:warn") } else { sig.to_string() }, since.to_string()),
        _ => (entry["at"].clone(), s(&entry["sig"]), s(&entry["since"])),
    };
    if entry_sig != sig { return true; }
    if entry_since != since { return older(&at, 1); }
    level == "error" && older(&at, 24)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(minute: i64) -> DateTime<FixedOffset> { parse_time(&json!("2026-12-12T12:00:00+00:00")).unwrap() + chrono::Duration::minutes(minute) }
    fn update_min(root: &Path, sync: Option<&Value>, minute: i64) -> Value { update_at(root, &json!({}), None, None, sync, false, at(minute)).unwrap() }

    #[test]
    fn each_source_counts_its_own_syncs_and_must_fail_for_a_while() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let write = |mail: i64, git: i64| util::write_json(&r.join("state/sync_status.json"), &json!({"last_sync_at": format!("run{}", mail.max(git)), "sources": {
            "mail": {"status": "error", "errors": ["HTTP 500"], "checked_at": format!("run{mail}")},
            "gitlab": {"status": "partial", "error_kind": "network", "checked_at": format!("run{git}")},
        }})).unwrap();
        let keys = |h: &Value| array(&h["alerts"]).iter().map(|a| s(&a["key"])).collect::<Vec<_>>();
        // Mail is synced every minute, GitLab failed once: only mail adds up, and three quick failures are no alert yet.
        for i in 0..=29 {
            write(i, 0);
            let h = update_min(r, None, i);
            assert_eq!((&h["sources"]["mail"]["bad_runs"], &h["sources"]["gitlab"]["bad_runs"]), (&json!(i + 1), &json!(1)));
            assert!(keys(&h).is_empty(), "minute {i}");
        }
        assert_eq!(keys(&update_min(r, None, 30)), ["source:mail"]);
        // Long enough but only two failed runs: no alert.
        write(29, 31);
        assert_eq!(keys(&update_min(r, None, 60)), ["source:mail"]);
        write(29, 32);
        assert_eq!(keys(&update_min(r, None, 61)), ["source:gitlab", "source:mail"]);
        // A success clears the time too.
        util::write_json(&r.join("state/sync_status.json"), &json!({"sources": {"mail": {"status": "ok", "checked_at": "run40"}}})).unwrap();
        assert!(update_min(r, None, 62)["sources"]["mail"]["bad_since"].is_null());
        let bad = json!({"ok": false, "error": "rc=2"});
        for i in 70..100 { assert!(keys(&update_min(r, Some(&bad), i)).is_empty()); }
        assert_eq!(keys(&update_min(r, Some(&bad), 100)), ["source:zeno_sync"]);
        assert!(keys(&update_min(r, Some(&json!({"ok": true})), 101)).is_empty());
    }

    #[test]
    fn failures_count_distinct_sync_runs_and_keep_alert_since() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state/sync_status.json");
        for i in 0..3 {
            util::write_json(&path, &json!({"last_sync_at": format!("run{i}"), "sources": {"sample": {"status": "partial", "errors": ["secret=https://example.test/private"]}}})).unwrap();
            update_min(root.path(), None, i * 15);
        }
        let first = update_min(root.path(), None, 31);
        let again = update_min(root.path(), None, 32);
        assert_eq!((array(&first["alerts"]).len(), &again["sources"]["sample"]["bad_runs"], &first["alerts"]), (1, &json!(3), &again["alerts"]));
        util::write_json(&path, &json!({"last_sync_at": "recovered", "sources": {"sample": {"status": "ok"}}})).unwrap();
        assert_eq!(update(root.path(), &json!({}), Some(true), None, None, false).unwrap()["sources"]["sample"]["bad_runs"], 0);
    }

    #[test]
    fn classifies_failing_sources_by_structured_fields_only() {
        assert_eq!(source_kind(&json!({"status": "partial", "error_kind": "network", "errors": ["user: HTTP 0"]})), "network");
        assert_eq!(source_kind(&json!({"status": "partial", "error_kind": "auth", "errors": ["user: HTTP 401"]})), "auth");
        assert_eq!(source_kind(&json!({"status": "error", "api_status": "auth_failed", "errors": ["EWS authentication failed (HTTP 401 after NTLM)"]})), "auth");
        assert_eq!(source_kind(&json!({"api_status": "access_disabled"})), "auth");
        assert_eq!(source_kind(&json!({"status": "partial", "error_kind": "setup"})), "setup");
        assert_eq!(source_kind(&json!({"api_status": "dns_error"})), "network");
        // error_kind wins over api_status.
        assert_eq!(source_kind(&json!({"api_status": "error", "error_kind": "network"})), "network");
        assert_eq!(source_kind(&json!({"status": "error", "api_status": "credential_missing"})), "other");
        assert_eq!(source_kind(&json!({"status": "error", "errors": ["HTTP 500"]})), "other");
        // Error text is ignored: transport- or auth-looking messages without a structured code stay `other`.
        let gitlab = "error sending request for url (http://10.0.0.1:8088/api/v4/user) (after 2 attempts)";
        assert_eq!(source_kind(&json!({"status": "partial", "api_status": format!("error: {gitlab}"), "errors": [gitlab]})), "other");
        assert_eq!(source_kind(&json!({"status": "error", "warnings": ["HTTP 401 Unauthorized"]})), "other");
        assert_eq!(source_kind(&json!({"error_kind": "bogus"})), "other");
    }

    #[test]
    fn auth_alerts_at_once_as_errors_and_network_waits_three_runs() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state/sync_status.json");
        let alert = |h: &Value, name: &str| array(&h["alerts"]).iter().find(|a| a["key"] == format!("source:{name}")).cloned();
        for i in 1..=3 {
            util::write_json(&path, &json!({"last_sync_at": format!("run{i}"), "sources": {
                "mail": {"status": "error", "api_status": "auth_failed", "errors": ["EWS authentication failed (HTTP 401 after NTLM)"]},
                "gitlab": {"status": "partial", "api_status": "error: error sending request", "error_kind": "network", "errors": ["error sending request for url (http://10.0.0.1/api)"]},
                "wechat": {"status": "partial", "error_kind": "setup", "errors": ["plugin: keys missing"]},
                "text_auth": {"status": "error", "errors": ["HTTP 401 Unauthorized"]},
            }})).unwrap();
            let h = update_min(root.path(), None, i * 15);
            let mail = alert(&h, "mail").expect("auth alerts on the first run");
            assert_eq!((&mail["level"], &mail["kind"], &h["sources"]["mail"]["kind"]), (&json!("error"), &json!("auth"), &json!("auth")));
            assert!(s(&mail["message"]).contains("mail"));
            let setup = alert(&h, "wechat").expect("setup alerts on the first run");
            assert_eq!((&setup["level"], &setup["kind"]), (&json!("error"), &json!("setup")));
            assert!(!s(&setup["message"]).contains("Keychain"), "no password advice: {setup}");
            match alert(&h, "text_auth") {
                // Text-only 401 is not classified: a plain failing-source warning after three runs.
                Some(a) => { assert_eq!(i, 3); assert_eq!((&a["level"], &a["kind"]), (&json!("warn"), &json!("other"))); }
                None => assert!(i < 3),
            }
            match alert(&h, "gitlab") {
                Some(a) => { assert_eq!(i, 3); assert_eq!((&a["level"], &a["kind"]), (&json!("warn"), &json!("network"))); }
                None => assert!(i < 3),
            }
        }
        util::write_json(&path, &json!({"last_sync_at": "ok", "sources": {"mail": {"status": "ok"}}})).unwrap();
        let h = update(root.path(), &json!({}), None, None, None, false).unwrap();
        assert!(alert(&h, "mail").is_none() && h["sources"]["mail"]["kind"].is_null());
        assert!(h["notify_throttle"].as_object().unwrap().is_empty(), "throttle untouched without notifications");
    }

    #[test]
    fn notification_decisions() {
        let t = |v: &str| parse_time(&json!(v)).unwrap();
        let now = t("2026-12-12T12:00:00+00:00");
        let since = "2026-12-12T11:00:00+00:00";
        let entry = |at: &str, sig: &str, since: &str| json!({"at": at, "sig": sig, "since": since});
        // First appearance.
        assert!(should_notify(&Value::Null, "auth:error", since, "error", "auth", now));
        assert!(should_notify(&Value::Null, "other:warn", since, "warn", "other", now));
        // Same episode, same cause: quiet; cause / level change notifies.
        let recent = entry("2026-12-12T11:30:00+00:00", "other:warn", since);
        assert!(!should_notify(&recent, "other:warn", since, "warn", "other", now));
        assert!(should_notify(&recent, "auth:error", since, "error", "auth", now));
        // Flapping: a new episode within an hour of the last notification is damped, later it notifies.
        let new_since = "2026-12-12T11:55:00+00:00";
        assert!(!should_notify(&recent, "other:warn", new_since, "warn", "other", now));
        assert!(should_notify(&entry("2026-12-12T10:30:00+00:00", "other:warn", since), "other:warn", new_since, "warn", "other", now));
        // Errors repeat daily, warnings do not.
        let day_old = |sig: &str| entry("2026-12-11T11:00:00+00:00", sig, since);
        assert!(should_notify(&day_old("auth:error"), "auth:error", since, "error", "auth", now));
        assert!(!should_notify(&entry("2026-12-11T13:00:00+00:00", "auth:error", since), "auth:error", since, "error", "auth", now));
        assert!(!should_notify(&day_old("other:warn"), "other:warn", since, "warn", "other", now));
        // Network: suppressed until the outage is 24 h old, then notifies once.
        assert!(!should_notify(&Value::Null, "network:warn", since, "warn", "network", now));
        let old_since = "2026-12-11T11:00:00+00:00";
        assert!(should_notify(&Value::Null, "network:warn", old_since, "warn", "network", now));
        let notified = entry("2026-12-12T11:00:00+00:00", "network:warn", old_since);
        assert!(!should_notify(&notified, "network:warn", old_since, "warn", "network", t("2026-12-14T12:00:00+00:00")));
        // Old plain-timestamp entries count as already notified at level warn: warnings stay quiet on upgrade,
        // an alert that is now an error (e.g. an auth failure) notifies once.
        let legacy = json!("2026-12-12T11:30:00+00:00");
        assert!(!should_notify(&legacy, "other:warn", since, "warn", "other", now));
        assert!(!should_notify(&legacy, "network:warn", old_since, "warn", "network", now));
        assert!(should_notify(&legacy, "auth:error", since, "error", "auth", now));
        assert!(!should_notify(&legacy, "brain:error", since, "error", "brain", now));
        let upgraded = entry("2026-12-12T12:00:00+00:00", "auth:error", since);
        assert!(!should_notify(&upgraded, "auth:error", since, "error", "auth", now));
    }

    #[test]
    fn disabled_sources_never_alert_and_clear_stale_failures() {
        let root = tempfile::tempdir().unwrap();
        let sync_path = root.path().join("state/sync_status.json");
        let health_path = root.path().join("state/health.json");
        // Simulate pre-existing buggy health.json from an older version before a new sync runs.
        util::write_json(&health_path, &json!({
            "sources_synced_at": "run5",
            "sources": {
                "work_dingtalk": {"status": "disabled", "bad_runs": 5, "last_error": "status=disabled", "kind": "other"},
                "work_gitlab": {"status": "disabled", "bad_runs": 5, "last_error": "status=disabled", "kind": "other"}
            }
        })).unwrap();
        util::write_json(&sync_path, &json!({
            "last_sync_at": "run5",
            "sources": {"work_dingtalk": {"status": "disabled"}, "work_gitlab": {"status": "disabled"}}
        })).unwrap();
        let h = update(root.path(), &json!({}), None, None, None, false).unwrap();
        assert!(array(&h["alerts"]).is_empty());
        assert_eq!((&h["sources"]["work_dingtalk"]["bad_runs"], &h["sources"]["work_dingtalk"]["last_error"], &h["sources"]["work_dingtalk"]["kind"]),
            (&json!(0), &Value::Null, &Value::Null));
        // Repeated fresh syncs with disabled sources never accumulate bad_runs or raise alerts.
        for i in 6..10 {
            util::write_json(&sync_path, &json!({
                "last_sync_at": format!("run{i}"),
                "sources": {"work_dingtalk": {"status": "disabled"}, "work_gitlab": {"status": "disabled"}}
            })).unwrap();
            let h = update(root.path(), &json!({}), None, None, None, false).unwrap();
            assert!(array(&h["alerts"]).is_empty());
            assert_eq!(h["sources"]["work_dingtalk"]["bad_runs"], 0);
        }
    }

    #[test]
    fn removed_sources_are_pruned_from_health_and_alerts() {
        let root = tempfile::tempdir().unwrap();
        let sync_path = root.path().join("state/sync_status.json");
        for i in 1..=3 {
            util::write_json(&sync_path, &json!({
                "last_sync_at": format!("run{i}"),
                "sources": {"gone_source": {"status": "error", "errors": ["boom"]}, "kept": {"status": "ok"}}
            })).unwrap();
            update(root.path(), &json!({}), None, None, None, false).unwrap();
        }
        util::write_json(&sync_path, &json!({"last_sync_at": "run4", "sources": {"kept": {"status": "ok"}}})).unwrap();
        let h = update(root.path(), &json!({}), Some(true), None, Some(&json!({"ok": true})), false).unwrap();
        assert!(h["sources"].get("gone_source").is_none());
        assert!(h["sources"].get("zeno_sync").is_some());
        assert!(array(&h["alerts"]).is_empty());
    }

    #[test]
    fn brain_alert_clears_on_disable_engine_change_staleness_and_dismiss() {
        let root = util::test_root();
        let r = root.path();
        let write_brain = |mode: &str, provider: &str, model: &str| {
            util::write_json(&r.join("config/brain.json"), &json!({
                "mode": mode, "provider": provider, "model": model,
            })).unwrap();
        };
        let keys = |h: &Value| array(&h["alerts"]).iter().map(|a| s(&a["key"])).collect::<Vec<_>>();

        write_brain("local_cli", "agy", "");
        update_at(r, &json!({}), Some(false), Some("timeout after 300s"), None, false, at(0)).unwrap();
        let h = update_at(r, &json!({}), Some(false), Some("timeout after 300s"), None, false, at(5)).unwrap();
        assert_eq!((keys(&h), &h["brain"]["consecutive_failures"]), (vec!["brain_failing".to_string()], &json!(2)));

        // Still failing within 24h -> stays alerted; after 24h with no new error -> auto-clears.
        let still = update_at(r, &json!({}), None, None, None, false, at(23 * 60)).unwrap();
        assert_eq!(keys(&still), ["brain_failing"]);
        let stale = update_at(r, &json!({}), None, None, None, false, at(25 * 60)).unwrap();
        assert!(keys(&stale).is_empty() && stale["brain"]["consecutive_failures"] == 0);

        // One failure after a stale streak starts fresh at 1 (no immediate alert).
        let fresh_one = update_at(r, &json!({}), Some(false), Some("boom"), None, false, at(25 * 60 + 1)).unwrap();
        assert!(keys(&fresh_one).is_empty() && fresh_one["brain"]["consecutive_failures"] == 1);
        let fresh_two = update_at(r, &json!({}), Some(false), Some("boom"), None, false, at(25 * 60 + 2)).unwrap();
        assert_eq!(keys(&fresh_two), ["brain_failing"]);

        // Dismiss clears the alert and resets the counter until 2 new failures occur.
        let dismissed = dismiss_at(r, "brain_failing", at(25 * 60 + 3)).unwrap();
        assert!(keys(&dismissed).is_empty() && dismissed["brain"]["consecutive_failures"] == 0);
        let after_poll = update_at(r, &json!({}), None, None, None, false, at(25 * 60 + 4)).unwrap();
        assert!(keys(&after_poll).is_empty());

        // Switching provider clears old failures and stale error metadata.
        update_at(r, &json!({}), Some(false), Some("err1"), None, false, at(26 * 60)).unwrap();
        update_at(r, &json!({}), Some(false), Some("err2"), None, false, at(26 * 60 + 1)).unwrap();
        write_brain("local_cli", "claude", "sonnet");
        let switched = update_at(r, &json!({}), None, None, None, false, at(26 * 60 + 2)).unwrap();
        assert!(keys(&switched).is_empty() && switched["brain"]["consecutive_failures"] == 0 && switched["brain"]["last_error"].is_null());

        // Disabling brain clears any active brain_failing alert immediately.
        update_at(r, &json!({}), Some(false), Some("err1"), None, false, at(27 * 60)).unwrap();
        update_at(r, &json!({}), Some(false), Some("err2"), None, false, at(27 * 60 + 1)).unwrap();
        write_brain("disabled", "claude", "sonnet");
        let disabled = update_at(r, &json!({}), None, None, None, false, at(27 * 60 + 2)).unwrap();
        assert!(keys(&disabled).is_empty() && disabled["brain"]["consecutive_failures"] == 0);
    }

    #[test]
    fn dismiss_source_alert_stays_quiet_until_new_failing_sync_and_disabled_config_clears() {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work", "is_default": true}]));
        let r = root.path();
        util::write_json(&r.join("config/sources.json"), &json!({
            "version": 2,
            "connections": [{"id": "work-mail", "kind": "mail", "workspace": "work", "enabled": true, "config": {"accounts": [{"id": "main", "host": "imap.example", "username": "u@example.com", "env_var": "X"}]}}]
        })).unwrap();
        let sync_path = r.join("state/sync_status.json");
        util::write_json(&sync_path, &json!({
            "last_sync_at": "run1",
            "sources": {"work_mail_main": {"status": "error", "api_status": "auth_failed", "errors": ["401"], "checked_at": "run1"}}
        })).unwrap();
        let keys = |h: &Value| array(&h["alerts"]).iter().map(|a| s(&a["key"])).collect::<Vec<_>>();
        let h = update_min(r, None, 0);
        assert_eq!(keys(&h), ["source:work_mail_main"]);

        // Dismiss keeps checked_at, so unchanged sync_status.json does not re-raise the alert.
        let d = dismiss_at(r, "source:work_mail_main", at(1)).unwrap();
        assert!(keys(&d).is_empty());
        let same = update_min(r, None, 2);
        assert!(keys(&same).is_empty());

        // A newer failing sync re-raises the alert.
        util::write_json(&sync_path, &json!({
            "last_sync_at": "run2",
            "sources": {"work_mail_main": {"status": "error", "api_status": "auth_failed", "errors": ["401"], "checked_at": "run2"}}
        })).unwrap();
        let again = update_min(r, None, 3);
        assert_eq!(keys(&again), ["source:work_mail_main"]);

        // Disabling the connection in config/sources.json clears the alert immediately even before next sync.
        util::write_json(&r.join("config/sources.json"), &json!({
            "version": 2,
            "connections": [{"id": "work-mail", "kind": "mail", "workspace": "work", "enabled": false, "config": {"accounts": [{"id": "main", "host": "imap.example", "username": "u@example.com", "env_var": "X"}]}}]
        })).unwrap();
        let cleared = update_min(r, None, 4);
        assert!(keys(&cleared).is_empty() && cleared["sources"]["work_mail_main"]["status"] == "disabled");
    }

    #[test]
    fn a_dismissed_alert_that_returns_is_the_same_episode_until_the_source_recovers() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let sync = |n: i64, ok: bool| {
            let src = if ok { json!({"status": "ok", "checked_at": format!("run{n}")}) }
                else { json!({"status": "error", "api_status": "auth_failed", "errors": ["401"], "checked_at": format!("run{n}")}) };
            util::write_json(&r.join("state/sync_status.json"), &json!({"sources": {"mail": src}})).unwrap();
            update_at(r, &json!({}), None, None, None, true, at(n)).unwrap()
        };
        let first = sync(0, false);
        let notified = |h: &Value| h["notify_throttle"]["source:mail"]["at"].clone();
        dismiss_at(r, "source:mail", at(1)).unwrap();
        let back = sync(120, false);
        assert_eq!((&back["alerts"][0]["since"], notified(&back)), (&first["alerts"][0]["since"], notified(&first)));
        // After a recovery the next failure is a new episode.
        assert!(sync(130, true)["dismissed"].as_object().unwrap().is_empty());
        assert_ne!(notified(&sync(240, false)), notified(&first));
    }

    #[test]
    fn a_good_sync_clears_the_sync_alert_and_config_warnings_return_after_a_week() {
        let root = tempfile::tempdir().unwrap();
        let bad = json!({"ok": false, "error": "rc=2"});
        for i in 0..=30 { update_min(root.path(), Some(&bad), i); }
        assert_eq!(array(&update_min(root.path(), None, 31)["alerts"]).len(), 1);
        assert!(array(&update_min(root.path(), Some(&json!({"ok": true})), 32)["alerts"]).is_empty());
        let entry = json!({"at": iso(at(0)), "since": iso(at(0))});
        assert!(recently_dismissed(&entry, at(6 * 24 * 60)) && !recently_dismissed(&entry, at(7 * 24 * 60)) && !recently_dismissed(&Value::Null, at(0)));
    }
}
