//! `schedules` in `config/events.json`: due-reminder interval, priority threshold, and quiet hours behind `/api/schedules`.
use super::*;
use crate::base::http::Http;
use serde::Serialize;

const DEFAULT_QUIET_START: &str = "22:00";
const DEFAULT_QUIET_END: &str = "08:30";

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct QuietHoursCfg {
    pub enabled: bool,
    pub start: String,
    pub end: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct RemindersCfg {
    pub enabled: bool,
    pub interval_minutes: u64,
    pub min_level: String,
    pub quiet_hours: QuietHoursCfg,
}

/// Parses strict `HH:MM` (00:00..=23:59) into minutes since midnight.
pub(crate) fn parse_hm(raw: &str) -> Option<u16> {
    let t = raw.trim();
    let (h, m) = t.split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !h.bytes().all(|b| b.is_ascii_digit()) || !m.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (hh, mm): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (hh < 24 && mm < 60).then_some(hh * 60 + mm)
}

fn valid_min_level(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "all" => Some("all"),
        "high" => Some("high"),
        "overdue" => Some("overdue"),
        _ => None,
    }
}

pub(crate) fn reminders_cfg(events_cfg: &Value) -> RemindersCfg {
    let rem = &events_cfg["schedules"]["reminders"];
    let qh = &rem["quiet_hours"];
    let start = qh.get("start").and_then(Value::as_str).filter(|v| parse_hm(v).is_some()).unwrap_or(DEFAULT_QUIET_START).to_string();
    let end = qh.get("end").and_then(Value::as_str).filter(|v| parse_hm(v).is_some()).unwrap_or(DEFAULT_QUIET_END).to_string();
    RemindersCfg {
        enabled: rem.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        interval_minutes: rem.get("interval_minutes").and_then(Value::as_u64).unwrap_or(2).clamp(1, 10),
        min_level: rem.get("min_level").and_then(Value::as_str).and_then(valid_min_level).unwrap_or("all").to_string(),
        quiet_hours: QuietHoursCfg {
            enabled: qh.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            start,
            end,
        },
    }
}

pub fn schedules(events_cfg: &Value) -> Value {
    json!({"reminders": reminders_cfg(events_cfg)})
}

/// Saves `schedules.reminders`. Other keys under `schedules` (e.g. slots of removed rhythms in an older file) are
/// left as they are.
pub fn save_schedules(root: &Path, body: &Value) -> Result<Http> {
    let raw = if body["schedules"].is_object() { &body["schedules"] } else { body };
    if !raw.is_object() { return Ok(crate::base::http::error_tr(root, 400, "schedules_object", &[])); }
    let _lock = util::Lock::acquire(root, "events-config.lock")?;
    let mut doc = match super::config_doc_for_write(root)? { Ok(d) => d, Err(resp) => return Ok(resp) };
    let base = reminders_cfg(&doc);
    let rem_in = if raw["reminders"].is_object() { &raw["reminders"] } else { &Value::Null };

    let interval = rem_in.get("interval_minutes").and_then(|v| v.as_u64().or_else(|| s(v).parse().ok())).unwrap_or(base.interval_minutes);
    if !(1..=10).contains(&interval) { return Ok(crate::base::http::error_tr(root, 400, "reminder_interval", &[])); }

    let min_level = match rem_in.get("min_level").and_then(Value::as_str) {
        Some(v) => match valid_min_level(v) {
            Some(ok) => ok.to_string(),
            None => return Ok(crate::base::http::error_tr(root, 400, "reminder_min_level", &[("value", v.trim())])),
        },
        None => base.min_level,
    };

    let qh_in = rem_in.get("quiet_hours").filter(|v| v.is_object());
    let quiet_enabled = qh_in.and_then(|q| q.get("enabled")).and_then(Value::as_bool).unwrap_or(base.quiet_hours.enabled);
    let quiet_start = match qh_in.and_then(|q| q.get("start")).and_then(Value::as_str) {
        Some(v) => {
            if parse_hm(v).is_none() { return Ok(crate::base::http::error_tr(root, 400, "reminder_quiet_time", &[("value", v.trim())])); }
            v.trim().to_string()
        }
        None => base.quiet_hours.start,
    };
    let quiet_end = match qh_in.and_then(|q| q.get("end")).and_then(Value::as_str) {
        Some(v) => {
            if parse_hm(v).is_none() { return Ok(crate::base::http::error_tr(root, 400, "reminder_quiet_time", &[("value", v.trim())])); }
            v.trim().to_string()
        }
        None => base.quiet_hours.end,
    };

    let reminders = json!(RemindersCfg {
        enabled: rem_in.get("enabled").and_then(Value::as_bool).unwrap_or(base.enabled),
        interval_minutes: interval,
        min_level,
        quiet_hours: QuietHoursCfg { enabled: quiet_enabled, start: quiet_start, end: quiet_end },
    });
    if !doc["schedules"].is_object() { doc["schedules"] = json!({}); }
    doc["schedules"]["reminders"] = reminders;
    util::write_json(&root.join("config/events.json"), &doc)?;
    Ok((200, json!({"ok": true, "schedules": schedules(&doc)})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_defaults_and_validation_work() {
        let root = util::test_root();
        assert_eq!(schedules(&json!({})), json!({
            "reminders": {
                "enabled": true,
                "interval_minutes": 2,
                "min_level": "all",
                "quiet_hours": {"enabled": false, "start": "22:00", "end": "08:30"}
            }
        }));
        assert_eq!(save_schedules(root.path(), &json!({"reminders": {"enabled": true, "interval_minutes": 11}})).unwrap().0, 400);
        assert_eq!(save_schedules(root.path(), &json!({"reminders": {"min_level": "bogus"}})).unwrap().0, 400);
        assert_eq!(save_schedules(root.path(), &json!({"reminders": {"quiet_hours": {"enabled": true, "start": "25:00"}}})).unwrap().0, 400);
        let (code, saved) = save_schedules(root.path(), &json!({
            "reminders": {
                "enabled": false,
                "interval_minutes": 3,
                "min_level": "high",
                "quiet_hours": {"enabled": true, "start": "22:30", "end": "08:00"}
            }
        })).unwrap();
        assert_eq!(code, 200);
        assert_eq!(saved["schedules"], json!({
            "reminders": {
                "enabled": false,
                "interval_minutes": 3,
                "min_level": "high",
                "quiet_hours": {"enabled": true, "start": "22:30", "end": "08:00"}
            }
        }));
    }

    #[test]
    fn save_schedules_refuses_malformed_events_json() {
        let root = util::test_root();
        let path = root.path().join("config/events.json");
        for bad in ["{\"schedules\": {", "[1, 2]"] {
            util::atomic_write(&path, bad.as_bytes()).unwrap();
            let (code, body) = save_schedules(root.path(), &json!({"reminders": {"enabled": true, "interval_minutes": 3}})).unwrap();
            assert_eq!((code, body["code"].as_str()), (422, Some("events_config_malformed")));
            assert_eq!(util::read_text(&path).unwrap(), bad, "malformed file is left untouched");
        }
        // A valid file keeps unrelated keys, including slots of removed rhythms under `schedules`.
        util::write_json(&path, &json!({"coding_loop": {"enabled": true, "_comment": "x"}, "custom": 1,
            "schedules": {"morning_brief": {"enabled": true, "time": "08:30"}}})).unwrap();
        assert_eq!(save_schedules(root.path(), &json!({"reminders": {"enabled": true, "interval_minutes": 3}})).unwrap().0, 200);
        let doc = util::read_json(&path);
        assert_eq!((&doc["custom"], &doc["coding_loop"]["_comment"], &doc["schedules"]["reminders"]["interval_minutes"], &doc["schedules"]["morning_brief"]["time"]),
            (&json!(1), &json!("x"), &json!(3), &json!("08:30")));
    }
}
