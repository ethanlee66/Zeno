//! Chief-of-Staff scheduled rhythms: Morning Briefing, Evening Wrap-up, and Weekly Review.
use super::*;
use crate::{api::Http, briefs, sources, todos::{Todo, Todos}, tz};
use chrono::{Datelike, Duration as ChronoDuration, NaiveDate};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ALL_DAYS: &[u8] = &[1, 2, 3, 4, 5, 6, 7];
const DEFAULT_SLOTS: [(&str, &str, &[u8]); 3] = [
    ("morning_brief", "08:30", ALL_DAYS),
    ("evening_wrapup", "22:30", ALL_DAYS),
    ("weekly_review", "20:00", &[7]),
];

/// Weekly brief sections the rhythm appends deterministically after the model wrote the brief: written in the
/// root's locale, and an existing section in either spelling is replaced in place.
const MEMORY_CHECKUP_HEADINGS: [&str; 2] = ["记忆体检", "Memory check-up"];
const CODING_LOOP_HEADINGS: [&str; 2] = ["编码闭环体检", "Coding loop check-up"];

#[derive(Serialize)]
struct SlotCfg { enabled: bool, time: String, days: Vec<u8> }
#[derive(Serialize)]
struct RemindersCfg { enabled: bool, interval_minutes: u64 }

fn validate_hhmm(raw: &str) -> Result<String> {
    let t = raw.trim();
    let Some((hs, ms)) = t.split_once(':') else { return Err(format!("时间格式无效：{t}（应为 HH:MM）")) };
    if hs.len() != 2 || ms.len() != 2 || !hs.bytes().all(|b| b.is_ascii_digit()) || !ms.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("时间格式无效：{t}（应为 HH:MM）"));
    }
    let (h, m): (u32, u32) = (hs.parse().map_err(|_| "小时无效")?, ms.parse().map_err(|_| "分钟无效")?);
    if h > 23 || m > 59 { return Err(format!("时间超出范围：{t}")); }
    Ok(format!("{h:02}:{m:02}"))
}

fn validate_days(raw: &Value, default: &[u8]) -> Result<Vec<u8>> {
    if raw.is_null() { return Ok(default.to_vec()); }
    let mut days = vec![];
    for v in raw.as_array().ok_or("days 必须为 1-7 的星期数字数组")? {
        let n = v.as_u64().ok_or("days 中的星期值必须为 1-7 整数")?;
        if !(1..=7).contains(&n) { return Err(format!("星期数值必须在 1 到 7 之间：{n}")); }
        let d = n as u8;
        if !days.contains(&d) { days.push(d); }
    }
    days.sort();
    Ok(days)
}

pub fn schedules(events_cfg: &Value) -> Value {
    let sched = &events_cfg["schedules"];
    let mut out = json!({"reminders": RemindersCfg {
        enabled: sched["reminders"].get("enabled").and_then(Value::as_bool).unwrap_or(true),
        interval_minutes: sched["reminders"].get("interval_minutes").and_then(Value::as_u64).unwrap_or(2).clamp(1, 10),
    }});
    for (key, def_t, def_d) in DEFAULT_SLOTS {
        let raw = &sched[key];
        out[key] = json!(SlotCfg {
            enabled: raw.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            time: raw.get("time").and_then(Value::as_str).and_then(|t| validate_hhmm(t).ok()).unwrap_or_else(|| def_t.into()),
            days: validate_days(raw.get("days").unwrap_or(&Value::Null), def_d).ok().filter(|d| !d.is_empty()).unwrap_or_else(|| def_d.to_vec()),
        });
    }
    out
}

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
    let mut next = json!({"reminders": RemindersCfg { enabled: rem_in.get("enabled").and_then(Value::as_bool).unwrap_or(true), interval_minutes: interval }});
    for (key, def_t, def_d) in DEFAULT_SLOTS {
        let slot = if raw[key].is_object() { &raw[key] } else { &base[key] };
        let enabled = slot.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let time = match validate_hhmm(slot.get("time").and_then(Value::as_str).unwrap_or(def_t)) {
            Ok(t) => t, Err(e) => return Ok(crate::api::error(400, format!("{key}: {e}"))),
        };
        let days = match validate_days(slot.get("days").unwrap_or(&Value::Null), def_d) {
            Ok(d) if !d.is_empty() || !enabled => if d.is_empty() { def_d.to_vec() } else { d },
            Ok(_) => return Ok(crate::api::error_tr(root, 400, "schedule_no_days", &[("key", key)])),
            Err(e) => return Ok(crate::api::error(400, format!("{key}: {e}"))),
        };
        next[key] = json!(SlotCfg { enabled, time, days });
    }
    doc["schedules"] = next.clone();
    util::write_json(&root.join("config/events.json"), &doc)?;
    Ok((200, json!({"ok": true, "schedules": next})))
}

fn find_stale_date_hint(text: &str, details: &[String], cutoff: NaiveDate) -> Option<String> {
    let mut blob = text.to_string();
    for d in details { blob.push('\n'); blob.push_str(d); }
    util::matches(r"(?<!\d)(\d{4}-\d{2}-\d{2})(?!\d)", &blob).into_iter()
        .filter_map(|m| NaiveDate::parse_from_str(&m.groups[1], "%Y-%m-%d").ok())
        .min().filter(|d| *d <= cutoff).map(|d| d.format("%Y-%m-%d").to_string())
}

fn todo_brief(t: &Todo) -> Value { json!({"id": t.id, "priority": t.priority, "due": t.due, "text": util::clean(&t.text)}) }

pub fn run(root: &Path, cfg: &Value, mode: &str, options: &Options) -> Result<Value> {
    let (source_tag, title, subtitle) = match mode {
        "morning-brief" => ("morning_brief", "Zeno 晨报", "今日聚焦与日程已生成"),
        "evening-wrapup" => ("evening_wrapup", "Zeno 晚间复盘", "承诺核对与复盘已更新"),
        "weekly-review" => ("weekly_review", "Zeno 周报", "本周复盘已写入简报"),
        _ => return Err(format!("unknown rhythm mode: {mode}")),
    };
    let router_wait = crate::brain::load(root, cfg).map(|(_, b)| b.timeout_seconds as f64).unwrap_or(0.0).max(60.0);
    let Some(_lock) = util::Lock::wait(&root.join("state/locks/router.lock"), router_wait)? else {
        log(root, &format!("Rhythm {source_tag} skipped: router busy"));
        return Ok(json!({"ok": false, "busy": true, "rhythm": source_tag}));
    };
    let mut guard = guards::Guard::new(root, cfg, options);
    let sync_info = if !options.skip_sync && !options.dry_run { guard.run_sync("all") } else { Value::Null };
    let now = Local::now().fixed_offset();
    let now_disp = now.with_timezone(&tz::display_offset(root, now.timestamp()));
    let today_str = now_disp.format("%Y-%m-%d").to_string();
    let todos_store = Todos::new(root);
    let reg = todos_store.registry()?;
    let (_, collectors) = sources::load(root, &reg).unwrap_or_else(|_| (json!({}), vec![]));
    let wechat_rows = util::jsonl(&root.join(format!("inbox/wechat/processed-{today_str}.jsonl")));
    let mut per_domain = json!({});

    for domain in &reg.domains {
        let all = todos_store.list(&domain.id, true).unwrap_or_default();
        let open: Vec<_> = all.iter().filter(|t| !t.done && !t.rejected && !t.snoozed).collect();
        let overdue: Vec<_> = open.iter().filter(|t| t.overdue).take(5).map(|t| todo_brief(t)).collect();
        let due_today: Vec<_> = open.iter().filter(|t| !t.overdue && t.due.as_deref().is_some_and(|d| d.starts_with(&today_str))).take(5).map(|t| todo_brief(t)).collect();
        let mut entry = json!({
            "label": domain.label, "isolation": domain.isolation, "open_count": open.len(),
            "done_count": all.iter().filter(|t| t.done && !t.rejected).count(),
            "overdue_count": open.iter().filter(|t| t.overdue).count(), "overdue": overdue, "due_today": due_today,
        });
        match mode {
            "morning-brief" => {
                entry["wechat_today_count"] = json!(wechat_rows.iter().filter(|r| message_domain(&reg, &r["domain"]).as_deref() == Some(domain.id.as_str())).count());
                entry["feishu_window_count"] = json!(collectors.iter().filter(|c| c.domain == domain.id && c.enabled() && c.kind == "feishu")
                    .map(|c| array(&util::read_json(&root.join(&c.inbox).join("feishu/latest.json"))["window_messages"]).len()).sum::<usize>());
            }
            "evening-wrapup" => {
                entry["outgoing_today"] = json!(wechat_rows.iter()
                    .filter(|r| r["direction"] == "out" && message_domain(&reg, &r["domain"]).as_deref() == Some(domain.id.as_str()))
                    .rev().take(15).map(|r| json!({"id": r["id"], "chat": r["chat_name"], "timestamp": r["timestamp"], "content": s(&r["content"]).chars().take(180).collect::<String>()})).collect::<Vec<_>>());
                let cutoff = now_disp.date_naive() - ChronoDuration::days(7);
                entry["stale_low_priority_candidates"] = json!(open.iter().filter(|t| !matches!(t.priority.as_deref(), Some("P0" | "P1")))
                    .filter_map(|t| find_stale_date_hint(&t.text, &t.details, cutoff).map(|dt| json!({"id": t.id, "line": t.line, "priority": t.priority, "first_seen": dt, "text": util::clean(&t.text)})))
                    .take(10).collect::<Vec<_>>());
            }
            "weekly-review" => {
                let end = now_disp.date_naive() + ChronoDuration::days(7);
                entry["next_7d_deadlines"] = json!(open.iter()
                    .filter(|t| t.due.as_deref().and_then(|r| r.get(..10)).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()).is_some_and(|d| d <= end))
                    .take(10).map(|t| todo_brief(t)).collect::<Vec<_>>());
            }
            _ => {}
        }
        per_domain[&domain.id] = entry;
    }

    let mut summary = json!({"rhythm": source_tag, "date": today_str, "timezone": now_disp.offset().to_string(), "domains": per_domain});
    let mut memory_checkup = None;
    match mode {
        "morning-brief" => {
            let latest = briefs::latest(root).unwrap_or_default();
            summary["pending_triage_count"] = json!(array(&latest["triage_items"]).iter().filter(|i| i["decision"].is_null()).count());
            summary["target_brief_date"] = json!(today_str);
        }
        "evening-wrapup" => {
            summary["decisions_today_count"] = json!(todos_store.decisions(&today_str).unwrap_or_default().as_object().map_or(0, |o| o.len()));
            summary["target_brief_date"] = json!(today_str);
        }
        "weekly-review" => {
            let iw = now_disp.iso_week();
            let week_id = format!("weekly-{}-W{:02}", iw.year(), iw.week());
            let mut week_briefs = BTreeMap::new();
            for off in 0..7 {
                let day = (now_disp.date_naive() - ChronoDuration::days(off)).format("%Y-%m-%d").to_string();
                let path = root.join("briefs").join(format!("{day}.md"));
                if path.is_file() { week_briefs.insert(day, util::read_text(&path).unwrap_or_default().lines().next().unwrap_or("").to_string()); }
            }
            summary["week_id"] = json!(week_id);
            summary["target_brief_path"] = json!(format!("briefs/{week_id}.md"));
            summary["daily_briefs_this_week"] = json!(week_briefs);
            let loop_metrics = crate::verify::metrics::summary(root, 7);
            if loop_metrics["total"]["verifications"].as_u64().unwrap_or(0) > 0 { summary["coding_loop"] = loop_metrics["total"].clone(); }
            if crate::memory::load_config(root).checkup.weekly {
                match crate::evolution::run_memory_checkup(root, !options.dry_run) {
                    Ok(report) => { summary["memory_checkup"] = report.summary(); memory_checkup = Some((week_id, report)); }
                    Err(e) => log(root, &format!("Memory checkup failed: {}", redact(&e, 160))),
                }
            }
        }
        _ => {}
    }
    if !sync_info.is_null() { summary["sync_ok"] = json!(sync_info["ok"] != false); }

    let id = event_id(source_tag, "all", [today_str.clone(), now_disp.format("%H:%M").to_string()]);
    let ok = dispatch(root, cfg, "all", source_tag, &summary, Some(&id), options.dry_run);
    if !options.dry_run {
        if mode == "evening-wrapup" {
            let archived: usize = reg.domains.iter().filter_map(|d| todos_store.archive_old_completed(&d.id, 3, now_disp).ok()).sum();
            if archived > 0 { summary["archived_completed_todos"] = json!(archived); }
            if let Ok(c) = crate::feedback::propose_recurring_rule_hints(root) { if !c.is_empty() { summary["rule_hint_proposals_created"] = json!(c.len()); } }
            let _ = crate::search::sync_index(root);
        } else if mode == "weekly-review" {
            let _ = crate::feedback::propose_recurring_rule_hints(root);
            if let Some((week_id, report)) = &memory_checkup
                && let Err(e) = briefs::upsert_localized_section(root, week_id, &MEMORY_CHECKUP_HEADINGS, &report.markdown())
            {
                log(root, &format!("Memory checkup section not written: {}", redact(&e, 160)));
            }
            if let Some(md) = crate::verify::metrics::weekly_markdown(&crate::verify::metrics::summary(root, 7))
                && let Err(e) = briefs::upsert_localized_section(root, &s(&summary["week_id"]), &CODING_LOOP_HEADINGS, &md)
            {
                log(root, &format!("Coding loop section not written: {}", redact(&e, 160)));
            }
            let _ = crate::search::sync_index(root);
        }
        let stamp = iso(now);
        let _ = update_state(root, |st| {
            let (k, r) = if ok { (format!("last_{source_tag}_at"), "triggered_ai") } else { (format!("last_{source_tag}_failed_at"), "failed") };
            st[k] = json!(stamp);
            st[format!("last_{source_tag}_result")] = json!(r);
        });
        if let Err(e) = health::update(root, cfg, None, None, guard.sync_summary().as_ref(), true) {
            log(root, &format!("Health update failed: {}", redact(&e, 160)));
        }
        if ok {
            let nk = match source_tag { "morning_brief" => "morning", "evening_wrapup" => "evening", _ => "weekly" };
            let t = |k: &str| crate::i18n::t(root, k, &[]);
            notify(root, &t(&format!("notify.rhythm.{nk}")), &t("notify.rhythm.title"), &t(&format!("notify.rhythm.{nk}.sub")));
            let (digest, full_title) = (build_rhythm_digest(root, subtitle), format!("{title}（{today_str}）"));
            let _ = crate::chat::append_main_event(root, crate::chat::MainEventInput {
                kind: source_tag.into(), domain: None, ref_id: Some(format!("{source_tag}:{today_str}")),
                title: full_title.clone(), body: digest.clone(), proposal_ids: vec![],
            });
            crate::bot::push_rhythm(root, source_tag, &full_title, &digest, &format!("{source_tag}-{today_str}"));
        }
    }
    Ok(json!({"ok": ok, "rhythm": source_tag, "dry_run": options.dry_run, "summary": summary}))
}

fn build_rhythm_digest(root: &Path, fallback: &str) -> String {
    let latest = briefs::latest(root).unwrap_or_default();
    let st = &latest["structured"];
    let mut parts = vec![];
    let headline = s(&st["headline"]).trim().to_string();
    if !headline.is_empty() { parts.push(headline); }
    let takeaways: Vec<_> = array(&st["takeaways"]).iter().map(s).filter(|t| !t.trim().is_empty()).take(3).map(|t| format!("- {}", util::clean(&t))).collect();
    if !takeaways.is_empty() { parts.push(takeaways.join("\n")); }
    if parts.is_empty() { fallback.into() } else { parts.join("\n\n") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_defaults_and_validation_work() {
        let root = util::test_root();
        let def = schedules(&json!({}));
        assert_eq!((&def["reminders"]["interval_minutes"], &def["morning_brief"]["time"], &def["evening_wrapup"]["time"], &def["weekly_review"]["days"]),
            (&json!(2), &json!("08:30"), &json!("22:30"), &json!([7])));
        assert_eq!(save_schedules(root.path(), &json!({"morning_brief": {"enabled": true, "time": "25:99", "days": [1]}})).unwrap().0, 400);
        let (code, saved) = save_schedules(root.path(), &json!({
            "reminders": {"enabled": true, "interval_minutes": 3}, "morning_brief": {"enabled": true, "time": "08:45", "days": [1, 2, 3, 4, 5]},
            "evening_wrapup": {"enabled": false, "time": "22:15", "days": [1, 2, 3, 4, 5, 6, 7]}, "weekly_review": {"enabled": true, "time": "19:30", "days": [7]},
        })).unwrap();
        assert_eq!((code, &saved["schedules"]["reminders"]["interval_minutes"], &saved["schedules"]["morning_brief"]["time"], &saved["schedules"]["evening_wrapup"]["enabled"]),
            (200, &json!(3), &json!("08:45"), &json!(false)));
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
        // A valid file keeps unrelated keys.
        util::write_json(&path, &json!({"coding_loop": {"enabled": true, "_comment": "x"}, "custom": 1})).unwrap();
        assert_eq!(save_schedules(root.path(), &json!({"reminders": {"enabled": true, "interval_minutes": 3}})).unwrap().0, 200);
        let doc = util::read_json(&path);
        assert_eq!((&doc["custom"], &doc["coding_loop"]["_comment"], &doc["schedules"]["reminders"]["interval_minutes"]), (&json!(1), &json!("x"), &json!(3)));
    }

    #[test]
    fn failed_rhythm_keeps_last_at_and_records_failure() {
        let root = util::test_root();
        let fake = crate::testkit::write_exec_script(root.path(), "fail-cli.sh", "#!/bin/sh\ncat >/dev/null\nexit 1\n");
        util::write_json(&root.path().join("config/brain.json"), &json!({"mode": "local_cli", "provider": "custom", "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"}})).unwrap();
        util::write_json(&root.path().join("state/event_state.json"), &json!({"last_morning_brief_at": "2026-12-05T08:30:00+08:00"})).unwrap();
        assert_eq!(run(root.path(), &json!({}), "morning-brief", &Options { mode: "morning-brief".into(), skip_sync: true, ..Default::default() }).unwrap()["ok"], false);
        let state = util::read_json(&root.path().join("state/event_state.json"));
        assert_eq!((&state["last_morning_brief_at"], &state["last_morning_brief_result"], state["last_morning_brief_failed_at"].is_string()), (&json!("2026-12-05T08:30:00+08:00"), &json!("failed"), true));
    }

    #[test]
    fn weekly_review_runs_memory_checkup_without_leaking_fact_text() {
        let root = util::test_root();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/personal.md"), "# P\n\n## 事实\n\n- 机密的过期安排 `kind:fact` `by:owner` `seen:2026-01-02` `until:2026-01-31`\n- 没有编号的手写行\n".as_bytes()).unwrap();
        let opts = |dry_run| Options { mode: "weekly-review".into(), dry_run, skip_sync: true, ..Default::default() };
        let dry = run(r, &json!({}), "weekly-review", &opts(true)).unwrap();
        let mc = &dry["summary"]["memory_checkup"];
        assert_eq!((mc["issues_by_scope"]["personal"]["expired"].as_u64(), mc["archive_proposals"].as_u64()), (Some(1), Some(0)));
        assert!(!dry.to_string().contains("机密") && !dry.to_string().contains("手写"));
        assert!(!util::read_text(&r.join("memory/domains/personal.md")).unwrap().contains("`mem:") && !r.join("state/memory/checkup.json").exists(), "dry run writes nothing");

        // Live run (the brain fails here, so no notifications): proposal + report saved, section appended to the weekly brief.
        let fake = crate::testkit::write_exec_script(r, "fail-cli.sh", "#!/bin/sh\ncat >/dev/null\nexit 1\n");
        util::write_json(&r.join("config/brain.json"), &json!({"mode": "local_cli", "provider": "custom", "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"}})).unwrap();
        let now = Local::now().fixed_offset();
        let iw = now.with_timezone(&tz::display_offset(r, now.timestamp())).iso_week();
        let brief = r.join(format!("briefs/weekly-{}-W{:02}.md", iw.year(), iw.week()));
        util::atomic_write(&brief, b"# Weekly\n\n## Summary\n- ok\n").unwrap();
        let live = run(r, &json!({}), "weekly-review", &opts(false)).unwrap();
        assert_eq!(live["summary"]["memory_checkup"]["normalized_ids"].as_u64(), Some(2));
        let md = util::read_text(&brief).unwrap();
        assert!(md.contains("## 记忆体检\n\n- **全局**：无异常\n- **Personal**：已过期 1") && md.contains("已生成 1 个体检提案"), "{md}");
        assert!(!md.contains("机密") && r.join("state/memory/checkup.json").is_file());
        assert_eq!(crate::evolution::list_all(r, Some("pending_approval"))[0].created_by, "checkup");
        // Respect `checkup.weekly = false`.
        util::atomic_write(&r.join("config/memory.json"), br#"{"checkup": {"weekly": false}}"#).unwrap();
        assert!(run(r, &json!({}), "weekly-review", &opts(true)).unwrap()["summary"].get("memory_checkup").is_none());
    }

    #[test]
    fn rhythm_dry_run_preserves_state_and_builds_summary() {
        let root = util::test_root();
        util::atomic_write(&root.path().join("todos/personal.md"), b"# Personal\n- [ ] `P2` old low prio item 2026-11-01\n").unwrap();
        let out = run(root.path(), &json!({}), "evening-wrapup", &Options { mode: "evening-wrapup".into(), dry_run: true, skip_sync: true, ..Default::default() }).unwrap();
        assert_eq!((&out["ok"], &out["rhythm"], root.path().join("state/event_state.json").exists()), (&json!(true), &json!("evening_wrapup"), false));
    }
}
