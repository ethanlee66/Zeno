//! `schedules` in `config/events.json`: the due-reminder interval behind `/api/schedules` and the overview.
use super::*;
use crate::api::Http;
use serde::Serialize;

#[derive(Serialize)]
struct RemindersCfg { enabled: bool, interval_minutes: u64 }

pub fn schedules(events_cfg: &Value) -> Value {
    let sched = &events_cfg["schedules"];
    json!({"reminders": RemindersCfg {
        enabled: sched["reminders"].get("enabled").and_then(Value::as_bool).unwrap_or(true),
        interval_minutes: sched["reminders"].get("interval_minutes").and_then(Value::as_u64).unwrap_or(2).clamp(1, 10),
    }})
}

/// Saves `schedules.reminders`. Other keys under `schedules` (e.g. slots of removed rhythms in an older file) are
/// left as they are.
pub fn save_schedules(root: &Path, body: &Value) -> Result<Http> {
    let raw = if body["schedules"].is_object() { &body["schedules"] } else { body };
    if !raw.is_object() { return Ok(crate::api::error_tr(root, 400, "schedules_object", &[])); }
    let _lock = util::Lock::acquire(root, "events-config.lock")?;
    let mut doc = match super::config_doc_for_write(root)? { Ok(d) => d, Err(resp) => return Ok(resp) };
    let base = schedules(&doc);
    let rem_in = if raw["reminders"].is_object() { &raw["reminders"] } else { &base["reminders"] };
    let interval = rem_in.get("interval_minutes").and_then(|v| v.as_u64().or_else(|| s(v).parse().ok()))
        .unwrap_or_else(|| base["reminders"]["interval_minutes"].as_u64().unwrap_or(2));
    if !(1..=10).contains(&interval) { return Ok(crate::api::error_tr(root, 400, "reminder_interval", &[])); }
    let reminders = json!(RemindersCfg { enabled: rem_in.get("enabled").and_then(Value::as_bool).unwrap_or(true), interval_minutes: interval });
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
        assert_eq!(schedules(&json!({})), json!({"reminders": {"enabled": true, "interval_minutes": 2}}));
        assert_eq!(save_schedules(root.path(), &json!({"reminders": {"enabled": true, "interval_minutes": 11}})).unwrap().0, 400);
        let (code, saved) = save_schedules(root.path(), &json!({"reminders": {"enabled": false, "interval_minutes": 3}})).unwrap();
        assert_eq!((code, &saved["schedules"]), (200, &json!({"reminders": {"enabled": false, "interval_minutes": 3}})));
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
