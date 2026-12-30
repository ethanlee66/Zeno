use super::*;
use crate::data::todos::{self, Todo, Todos};
use crate::base::{i18n::{self, Locale}, tz};
use chrono::{Duration as ChronoDuration, NaiveDate, Timelike};

/// Max look-back for overdue catch-up after a long check gap (sleep / app down).
const OVERDUE_CATCHUP_MS: i64 = 24 * 3_600_000;

pub fn active(root: &Path, now: DateTime<FixedOffset>) -> Result<Vec<Todo>> {
    let reg = Todos::new(root).registry()?;
    let mut out = vec![];
    for domain in &reg.domains {
        let lines = util::lines(&util::read_text(&root.join("todos").join(format!("{}.md", domain.id)))?);
        out.extend(todos::parse(&domain.id, &lines, now).into_iter().filter(|t| !t.done && !t.rejected && !t.snoozed));
    }
    Ok(out)
}

/// Graded reminder windows:
/// - Timed tasks: `soon_60m` (15m..60m), `soon_15m` (0..15m), `overdue` (-15m..0m)
/// - Date-only tasks: `today_am` (09:00+ once), `today_pm` (17:00+ re-ping for P0/P1)
pub fn matches(due: Option<&str>, timed: bool, priority: Option<&str>, now: DateTime<FixedOffset>, display_label: &str) -> Vec<(&'static str, String)> {
    matches_since(due, timed, priority, now, display_label, None, Locale::ZhCn)
}

/// Like [`matches`], but `overdue` also catches up on anything that came due since `last_check` (bounded to 24h).
pub fn matches_since(
    due: Option<&str>,
    timed: bool,
    priority: Option<&str>,
    now: DateTime<FixedOffset>,
    display_label: &str,
    last_check: Option<DateTime<FixedOffset>>,
    loc: Locale,
) -> Vec<(&'static str, String)> {
    let Some(raw) = due.filter(|d| !d.is_empty()) else { return vec![] };
    let mut out = vec![];
    if timed {
        let Some(due_dt) = parse_time(&json!(raw)) else { return vec![] };
        let delta = (due_dt - now).num_milliseconds();
        let label = if display_label.is_empty() { due_dt.with_timezone(now.offset()).format("%H:%M").to_string() } else { display_label.into() };
        let kind = if delta > 0 && delta <= 900_000 { Some("soon_15m") }
            else if delta > 900_000 && delta <= 3_600_000 { Some("soon_60m") }
            else if (-900_000..0).contains(&delta)
                || ((-OVERDUE_CATCHUP_MS..0).contains(&delta) && last_check.is_some_and(|lc| due_dt > lc)) { Some("overdue") }
            else { None };
        if let Some(kind) = kind { out.push((kind, i18n::tr(loc, &format!("reminder.when.{kind}"), &[("time", &label)]))); }
    } else if raw.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) == Some(now.date_naive()) {
        let (is_high, hour) = (matches!(priority, Some("P0" | "P1")), now.hour());
        if hour >= 9 && (hour < 17 || !is_high) {
            out.push(("today_am", i18n::tr(loc, "reminder.when.today_am", &[])));
        } else if hour >= 17 && is_high {
            out.push(("today_pm", i18n::tr(loc, "reminder.when.today_pm", &[])));
        }
    }
    out
}

/// Whether `now_hm` (minutes since midnight) falls inside `[start_hm, end_hm)` (supports overnight ranges like 22:00 → 08:30).
pub(crate) fn in_quiet_hours(now_hm: u16, start_hm: u16, end_hm: u16) -> bool {
    if start_hm == end_hm { return false; }
    if start_hm < end_hm { now_hm >= start_hm && now_hm < end_hm }
    else { now_hm >= start_hm || now_hm < end_hm }
}

pub(crate) fn passes_min_level(min_level: &str, kind: &str, priority: Option<&str>) -> bool {
    match min_level {
        "high" => matches!(priority, Some("P0" | "P1")),
        "overdue" => kind == "overdue",
        _ => true,
    }
}

pub fn check(root: &Path, now: DateTime<FixedOffset>, dry: bool) -> Result<Value> {
    let now_disp = now.with_timezone(&tz::display_offset(root, now.timestamp()));
    let ev_cfg = util::read_json(&root.join("config/events.json"));
    let rem_cfg = schedules::reminders_cfg(&ev_cfg);
    let now_hm = (now_disp.hour() * 60 + now_disp.minute()) as u16;
    let quiet_now = rem_cfg.quiet_hours.enabled
        && schedules::parse_hm(&rem_cfg.quiet_hours.start)
            .zip(schedules::parse_hm(&rem_cfg.quiet_hours.end))
            .is_some_and(|(st, en)| in_quiet_hours(now_hm, st, en));

    let todos: Vec<_> = active(root, now_disp)?.into_iter().filter(|t| t.due.is_some()).collect();
    let reg = Todos::new(root).registry()?;
    let loc = crate::base::runtime::locale(root);
    let Some(lock) = util::Lock::wait(&root.join("state/locks/reminders.lock"), 30.0)? else {
        return Ok(json!({"ok": false, "available": true, "busy": true, "fired": [], "already_sent": 0, "considered": todos.len()}));
    };
    let last_check = util::read_json_opt(&root.join("state/event_state.json")).ok().flatten().and_then(|s| parse_time(&s["last_reminders_at"]));
    let path = root.join("state/reminders.json");
    let sent = object(&util::read_json_opt(&path)?.unwrap_or_default());
    let mut pruned = sent.clone();
    pruned.as_object_mut().unwrap().retain(|_, v| parse_time(v).unwrap_or(now) >= now - ChronoDuration::days(7));
    let (mut fired, mut already) = (vec![], 0usize);
    for todo in &todos {
        let due = todo.due.as_deref().unwrap_or("");
        let disp = if todo.due_has_time { parse_time(&json!(due)).map(|dt| tz::format_display_hm(root, dt)).unwrap_or_default() } else { String::new() };
        let windows = matches_since(Some(due), todo.due_has_time, todo.priority.as_deref(), now_disp, &disp, last_check, loc);
        if windows.is_empty() { continue; }
        let label = reg.domains.iter().find(|d| d.id == todo.domain).map(|d| d.short_label.as_str()).unwrap_or(&todo.domain);
        let text = util::clip(&util::clean(&todo.text), 59);
        for (kind, when) in windows {
            if !passes_min_level(&rem_cfg.min_level, kind, todo.priority.as_deref()) { continue; }
            let key = format!("{}|{due}|{kind}", todo.id);
            if pruned.get(&key).is_some() { already += 1; continue; }
            fired.push(json!({"key": key, "kind": kind, "domain": todo.domain, "todo_id": todo.id, "message": format!("[{label}] {text} · {when}")}));
            if !dry && !quiet_now { pruned[&key] = json!(iso(now)); }
        }
    }
    if !dry && pruned != sent { util::write_json(&path, &pruned)?; }
    drop(lock);
    if !dry && !quiet_now { let _ = update_state(root, |st| { st["last_reminders_at"] = json!(iso(now)); }); }
    if quiet_now {
        if !fired.is_empty() {
            log(root, &format!("Quiet hours ({}–{}): suppressed {} due reminder(s)", rem_cfg.quiet_hours.start, rem_cfg.quiet_hours.end, fired.len()));
        }
        return Ok(json!({"ok": true, "available": true, "considered": todos.len(), "fired": [], "suppressed_quiet": fired.len(), "already_sent": already}));
    }
    for item in &fired {
        let kind = s(&item["kind"]);
        log(root, &format!("{}Due reminder [{kind}]", if dry { "[DRY-RUN] " } else { "" }));
        if !dry {
            let msg = s(&item["message"]);
            let sub = match kind.as_str() { k @ ("soon_15m" | "soon_60m" | "overdue" | "today_pm") => k, _ => "today_am" };
            notify(root, &msg, &i18n::tr(loc, "notify.reminder.title", &[]), &i18n::tr(loc, &format!("notify.reminder.{sub}"), &[]));
            if matches!(kind.as_str(), "soon_15m" | "overdue") {
                crate::channels::bot::push_reminder(root, &s(&item["domain"]), &s(&item["todo_id"]), &kind, &msg, &s(&item["key"]));
            }
        }
    }
    Ok(json!({"ok": true, "available": true, "considered": todos.len(), "fired": fired, "already_sent": already}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(raw: &str) -> DateTime<FixedOffset> { DateTime::parse_from_rfc3339(raw).unwrap() }
    /// Wall-clock time in the machine's zone: todo `due:` tokens are local, so `check()` fixtures must be too (CI runs UTC).
    fn local(raw: &str) -> DateTime<FixedOffset> {
        use chrono::{Local, NaiveDateTime, Offset, TimeZone};
        let dt = Local.from_local_datetime(&NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S").unwrap()).unwrap();
        dt.with_timezone(&dt.offset().fix())
    }

    #[test]
    fn reminder_boundaries_and_dry_run_preserve_state() {
        let (now, evening) = (ts("2026-12-05T10:00:00+09:00"), ts("2026-12-05T17:05:00+09:00"));
        assert_eq!(matches(Some("2026-12-05T11:00:00+09:00"), true, None, now, "11:00")[0].0, "soon_60m");
        assert_eq!(matches(Some("2026-12-05T10:20:00+09:00"), true, None, now, "10:20")[0].0, "soon_60m");
        assert_eq!(matches(Some("2026-12-05T10:15:00+09:00"), true, None, now, "10:15")[0].0, "soon_15m");
        assert!(matches(Some("2026-12-05T10:00:00+09:00"), true, None, now, "10:00").is_empty());
        assert!(matches(Some("2026-12-04T10:00:00+09:00"), true, None, now, "10:00").is_empty());
        assert_eq!(matches(Some("2026-12-05T09:50:00+09:00"), true, None, now, "09:50")[0].0, "overdue");
        assert_eq!(matches(Some("2026-12-05"), false, Some("P1"), now, "")[0].0, "today_am");
        assert_eq!(matches(Some("2026-12-05"), false, Some("P0"), evening, "")[0].0, "today_pm");
        assert_eq!(matches(Some("2026-12-05"), false, Some("P2"), evening, "")[0].0, "today_am");

        let root = util::test_root();
        util::atomic_write(&root.path().join("todos/personal.md"), b"# Personal\n- [ ] `P1` due task <!-- due:2026-12-05 -->\n").unwrap();
        let now = local("2026-12-05T10:00:00");
        let res = check(root.path(), now, true).unwrap();
        assert_eq!(res["fired"].as_array().unwrap().len(), 1);
        assert!(!root.path().join("state/reminders.json").exists() && !root.path().join("state/event_state.json").exists());
        util::write_json(&root.path().join("state/reminders.json"), &json!({s(&res["fired"][0]["key"]): now.to_rfc3339()})).unwrap();
        assert_eq!(check(root.path(), now, true).unwrap()["already_sent"], 1);
    }

    #[test]
    fn overdue_catches_up_since_last_check_within_24h() {
        let (now, due) = (ts("2026-12-05T10:00:00+09:00"), Some("2026-12-05T08:00:00+09:00"));
        let (before, after, old) = (ts("2026-12-05T07:30:00+09:00"), ts("2026-12-05T08:30:00+09:00"), ts("2026-12-01T00:00:00+09:00"));
        assert!(matches_since(due, true, None, now, "08:00", None, Locale::ZhCn).is_empty());
        assert_eq!(matches_since(due, true, None, now, "08:00", Some(before), Locale::ZhCn)[0].0, "overdue");
        assert!(matches_since(due, true, None, now, "08:00", Some(after), Locale::ZhCn).is_empty());
        assert!(matches_since(Some("2026-12-04T09:00:00+09:00"), true, None, now, "09:00", Some(old), Locale::ZhCn).is_empty());

        let root = util::test_root();
        util::atomic_write(&root.path().join("todos/personal.md"), b"# Personal\n- [ ] `P1` timed task `due:2026-12-05T08:00`\n").unwrap();
        let (now, before) = (local("2026-12-05T10:00:00"), local("2026-12-05T07:30:00"));
        util::write_json(&root.path().join("state/event_state.json"), &json!({"last_reminders_at": before.to_rfc3339()})).unwrap();
        let first = check(root.path(), now, true).unwrap();
        assert_eq!(first["fired"].as_array().unwrap().iter().map(|f| s(&f["kind"])).collect::<Vec<_>>(), vec!["overdue"]);
        util::write_json(&root.path().join("state/reminders.json"), &json!({s(&first["fired"][0]["key"]): now.to_rfc3339()})).unwrap();
        let second = check(root.path(), now, true).unwrap();
        assert!(second["fired"].as_array().unwrap().is_empty() && second["already_sent"] == 1);
    }

    #[test]
    fn reminder_texts_follow_the_configured_locale() {
        let now = ts("2026-12-05T10:00:00+09:00");
        assert_eq!(matches_since(Some("2026-12-05T10:10:00+09:00"), true, None, now, "10:10", None, Locale::En)[0].1, "10:10 · within 15 min");
        assert_eq!(matches_since(Some("2026-12-05"), false, Some("P1"), now, "", None, Locale::En)[0].1, "Due today");
        let root = util::test_root();
        util::write_json(&root.path().join("config/runtime.json"), &json!({"locale": "en"})).unwrap();
        util::atomic_write(&root.path().join("todos/personal.md"), b"# Personal\n- [ ] `P1` timed task `due:2026-12-05T10:10`\n").unwrap();
        let fired = check(root.path(), local("2026-12-05T10:00:00"), true).unwrap();
        assert!(s(&fired["fired"][0]["message"]).ends_with("· within 15 min"), "{fired}");
    }

    #[test]
    fn quiet_hours_and_min_level_filter_reminders() {
        // Overnight quiet window 22:00..08:30
        assert!(in_quiet_hours(23 * 60, 22 * 60, 8 * 60 + 30));
        assert!(in_quiet_hours(7 * 60 + 15, 22 * 60, 8 * 60 + 30));
        assert!(!in_quiet_hours(8 * 60 + 30, 22 * 60, 8 * 60 + 30));
        assert!(!in_quiet_hours(14 * 60, 22 * 60, 8 * 60 + 30));
        // Daytime quiet window 12:00..14:00
        assert!(in_quiet_hours(12 * 60 + 30, 12 * 60, 14 * 60));
        assert!(!in_quiet_hours(14 * 60, 12 * 60, 14 * 60));

        assert!(passes_min_level("all", "soon_60m", Some("P2")));
        assert!(passes_min_level("high", "soon_60m", Some("P1")));
        assert!(!passes_min_level("high", "soon_60m", Some("P2")));
        assert!(passes_min_level("overdue", "overdue", Some("P3")));
        assert!(!passes_min_level("overdue", "soon_15m", Some("P0")));

        let root = util::test_root();
        util::atomic_write(&root.path().join("todos/personal.md"), b"# Personal\n- [ ] `P2` low task `due:2026-12-05T10:10`\n- [ ] `P1` high task `due:2026-12-05T10:10`\n").unwrap();
        util::write_json(&root.path().join("config/events.json"), &json!({
            "schedules": {"reminders": {"enabled": true, "interval_minutes": 2, "min_level": "high", "quiet_hours": {"enabled": false, "start": "22:00", "end": "08:30"}}}
        })).unwrap();
        let res = check(root.path(), local("2026-12-05T10:00:00"), true).unwrap();
        assert_eq!(res["fired"].as_array().unwrap().len(), 1);
        assert!(s(&res["fired"][0]["message"]).contains("high task"));

        // Enable quiet hours covering 10:00 -> suppressed without marking sent
        util::write_json(&root.path().join("config/events.json"), &json!({
            "schedules": {"reminders": {"enabled": true, "interval_minutes": 2, "min_level": "all", "quiet_hours": {"enabled": true, "start": "09:00", "end": "11:00"}}}
        })).unwrap();
        let quiet_res = check(root.path(), local("2026-12-05T10:00:00"), false).unwrap();
        assert!(quiet_res["fired"].as_array().unwrap().is_empty());
        assert_eq!(quiet_res["suppressed_quiet"], 2);
        assert!(!root.path().join("state/reminders.json").exists());
    }
}
