use super::*;
use chrono::{Datelike, Timelike};

pub fn update(root: &Path, cfg: &Value, webhook_ok: Option<bool>, webhook_error: Option<&str>, sync_result: Option<&Value>, send_notifications: bool) -> Result<Value> {
    let (now, path) = (Local::now().fixed_offset(), root.join("state/health.json"));
    let stamp = iso(now);
    let Some(lock) = util::Lock::wait(&root.join("state/health.lock"), 30.0)? else { return Err("health lock busy".into()) };
    let mut health = object(&util::read_json(&path));
    let brain_cfg = crate::brain::load(root, cfg).map(|(_, c)| c).unwrap_or_default();
    let runner_label = crate::brain::runner_label(&brain_cfg);
    let prev = if health["brain"].is_object() { &health["brain"] } else { &health["webhook"] };
    let mut wh = json!({
        "mode": brain_cfg.mode, "provider": brain_cfg.provider, "label": runner_label,
        "last_ok_at": prev["last_ok_at"], "last_error": prev["last_error"],
        "last_error_at": prev["last_error_at"], "consecutive_failures": integer(&prev["consecutive_failures"], 0),
    });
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
    let today = now.format("%Y-%m-%d").to_string();
    let brief = root.join("briefs").join(format!("{today}.md")).is_file();
    health["brief"] = json!({"date": today, "exists": brief, "checked_at": stamp});

    let sync = util::read_json(&root.join("state/sync_status.json"));
    let fresh = util::present(&sync["last_sync_at"]) && sync["last_sync_at"] != health["sources_synced_at"];
    let mut sources = object(&health["sources"]);
    crate::legacy::migrate_key(&mut sources, "zeno_sync");
    for (name, info) in sync["sources"].as_object().into_iter().flatten().filter(|(_, v)| v.is_object()) {
        let (status, stale) = (info["status"].as_str().unwrap_or("unknown"), info["stale"] == true);
        let (mut bad, mut err) = (integer(&sources[name]["bad_runs"], 0), sources[name]["last_error"].clone());
        if fresh {
            if status == "ok" && !stale { bad = 0; err = Value::Null; }
            else {
                bad += 1;
                err = json!(array(&info["errors"]).first().or_else(|| array(&info["warnings"]).first())
                    .map(|e| redact(&s(e), 160)).unwrap_or_else(|| if stale { "stale".into() } else { format!("status={status}") }));
            }
        }
        sources[name] = json!({"status": if stale && status == "ok" { "stale" } else { status }, "bad_runs": bad, "last_error": err});
    }
    if fresh { health["sources_synced_at"] = sync["last_sync_at"].clone(); }
    if let Some(res) = sync_result {
        sources["zeno_sync"] = if res["ok"] != false { json!({"status": "ok", "bad_runs": 0, "last_error": null}) }
            else { json!({"status": "error", "bad_runs": integer(&sources["zeno_sync"]["bad_runs"], 0) + 1, "last_error": redact(&s(&res["error"]), 160)}) };
    }

    let mut alerts = vec![];
    let mut add = |key: String, level: &str, message: String| {
        let since = array(&health["alerts"]).iter().find(|a| a["key"] == key).map(|a| a["since"].clone()).filter(util::present).unwrap_or_else(|| json!(stamp));
        alerts.push(json!({"key": key, "level": level, "message": message, "since": since}));
    };
    let failures = integer(&wh["consecutive_failures"], 0);
    if failures >= 2 {
        add("brain_failing".into(), "error", format!("AI 引擎（{runner_label}）连续失败 {failures} 次：{}", redact(&s(&wh["last_error"]), 60)));
    }
    if let Some(msg) = crate::brain::providers::agy_mcp_binding_warning(&brain_cfg) { add("agy_global_mcp_unbound".into(), "warn", msg); }
    let (h0, h1) = active_hours(cfg);
    if !brief && now.weekday().num_days_from_monday() < 5 && (now.hour(), now.minute()) >= (9, 30) && (h0..=h1).contains(&now.hour()) {
        add("brief_missing".into(), "warn", format!("今日简报 briefs/{today}.md 尚未生成"));
    }
    let mut names: Vec<_> = sources.as_object().unwrap().keys().collect();
    names.sort();
    for name in names {
        let bad = integer(&sources[name]["bad_runs"], 0);
        if bad >= 3 { add(format!("source:{name}"), "warn", format!("数据源 {name} 连续 {bad} 次异常（{}）", s(&sources[name]["status"]))); }
    }

    let (mut throttle, mut to_notify) = (object(&health["notify_throttle"]), vec![]);
    if send_notifications {
        for a in &alerts {
            let key = s(&a["key"]);
            if parse_time(&throttle[&key]).is_none_or(|last| (now - last).num_seconds() >= 3600) {
                throttle[&key] = json!(stamp);
                to_notify.push(s(&a["message"]));
            }
        }
    }
    health["sources"] = sources;
    health["alerts"] = json!(alerts);
    health["notify_throttle"] = throttle;
    health["updated_at"] = json!(stamp);
    util::write_json(&path, &health)?;
    drop(lock);
    for msg in to_notify { notify(root, &msg, "Zeno", ""); }
    Ok(health)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failures_count_distinct_sync_runs_and_keep_alert_since() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state/sync_status.json");
        for i in 0..3 {
            util::write_json(&path, &json!({"last_sync_at": format!("run{i}"), "sources": {"sample": {"status": "partial", "errors": ["secret=https://example.test/private"]}}})).unwrap();
            update(root.path(), &json!({}), None, None, None, false).unwrap();
        }
        let first = update(root.path(), &json!({}), None, None, None, false).unwrap();
        let again = update(root.path(), &json!({}), None, None, None, false).unwrap();
        assert_eq!((&again["sources"]["sample"]["bad_runs"], &first["alerts"]), (&json!(3), &again["alerts"]));
        util::write_json(&path, &json!({"last_sync_at": "recovered", "sources": {"sample": {"status": "ok"}}})).unwrap();
        assert_eq!(update(root.path(), &json!({}), Some(true), None, None, false).unwrap()["sources"]["sample"]["bad_runs"], 0);
    }
}
