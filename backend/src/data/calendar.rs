//! Read-only macOS Calendar access through the bundled `zeno-calendar` EventKit helper.
use crate::base::{runtime, tz, util::{self, Result, s}};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const MISSING_HELPER: &str = if cfg!(target_os = "macos") {
    "未安装日历组件，请重新安装 Zeno.app"
} else {
    "当前系统不支持 Apple 日历组件（仅支持 macOS）"
};
pub const MAX_RANGE_DAYS: i64 = 62;
const DEFAULT_RANGE_DAYS: i64 = 7;
const TIMEOUT_SECS: f64 = 10.0;
const MAX_EVENTS: usize = 500;
const PERMISSIONS: &[&str] = &["granted", "denied", "not_determined", "restricted"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalEvent {
    pub title: String, pub start: String, pub end: String,
    pub all_day: bool, pub calendar: String, pub location: String,
}

/// `ZENO_CALENDAR_BIN`, else sibling `zeno-calendar` next to the running binary, else the helper in the code dir.
pub fn helper_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ZENO_CALENDAR_BIN").filter(|v| !v.is_empty()).map(PathBuf::from) {
        return p;
    }
    if let Some(sibling) = runtime::exe_dir().map(|d| d.join("zeno-calendar")).filter(|p| p.is_file()) {
        return sibling;
    }
    runtime::code_dir().join("desktop/native/bin/zeno-calendar")
}

fn clip(raw: &str, max: usize) -> String {
    let t = util::clean(raw);
    if t.chars().count() > max { util::clip(&t, max - 1) } else { t }
}
fn permission(v: &Value) -> String { let p = s(v); if PERMISSIONS.contains(&p.as_str()) { p } else { "unknown".into() } }
fn rfc(dt: DateTime<FixedOffset>) -> String { dt.to_rfc3339_opts(SecondsFormat::Secs, false) }

fn run_helper(root: &Path, bin: &Path, args: &[&str]) -> Result<Value> {
    if !bin.is_file() { return Err(MISSING_HELPER.into()); }
    let argv: Vec<String> = std::iter::once(bin.to_string_lossy().into_owned()).chain(args.iter().map(|a| (*a).into())).collect();
    let out = runtime::run(root, &argv, TIMEOUT_SECS, None, None);
    match serde_json::from_str::<Value>(out.stdout.trim()) {
        Ok(v) if v.is_object() => Ok(v),
        _ if out.code == 127 => Err(MISSING_HELPER.into()),
        _ => Err(format!("日历组件运行失败（退出码 {}）", out.code)),
    }
}

pub fn status(root: &Path) -> Value { status_with(root, &helper_path()) }
fn status_with(root: &Path, bin: &Path) -> Value {
    match run_helper(root, bin, &["status"]) {
        Ok(v) => json!({"ok": v["ok"] == true, "installed": true, "permission": permission(&v["permission"])}),
        Err(e) => json!({"ok": false, "installed": e != MISSING_HELPER, "permission": "unknown", "error": e}),
    }
}

fn in_display_tz(root: &Path, naive: NaiveDateTime) -> DateTime<FixedOffset> {
    let guess = tz::display_offset(root, naive.and_utc().timestamp());
    let off = tz::display_offset(root, (naive - Duration::seconds(guess.local_minus_utc() as i64)).and_utc().timestamp());
    (naive - Duration::seconds(off.local_minus_utc() as i64)).and_utc().with_timezone(&off)
}

fn parse_bound(root: &Path, raw: &str, end_of_day: bool) -> Result<DateTime<FixedOffset>> {
    let raw = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) { return Ok(dt); }
    let naive = if let Ok(day) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        (if end_of_day { day + Duration::days(1) } else { day }).and_hms_opt(0, 0, 0).unwrap()
    } else {
        ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"].iter()
            .find_map(|f| NaiveDateTime::parse_from_str(raw, f).ok())
            .ok_or_else(|| format!("时间格式无效：{raw}（应为 YYYY-MM-DD 或 ISO 日期时间）"))?
    };
    Ok(in_display_tz(root, naive))
}

pub fn normalize_range(root: &Path, from: &str, to: &str) -> Result<(DateTime<FixedOffset>, DateTime<FixedOffset>)> {
    let now = Utc::now();
    let today = now.with_timezone(&tz::display_offset(root, now.timestamp())).date_naive();
    let start = if from.trim().is_empty() { in_display_tz(root, today.and_hms_opt(0, 0, 0).unwrap()) } else { parse_bound(root, from, false)? };
    let end = if to.trim().is_empty() { start + Duration::days(DEFAULT_RANGE_DAYS) } else { parse_bound(root, to, true)? };
    if end <= start { return Err("to 必须晚于 from".into()); }
    if end - start > Duration::days(MAX_RANGE_DAYS) { return Err(format!("查询范围最长 {MAX_RANGE_DAYS} 天")); }
    Ok((start, end))
}

fn helper_error(v: &Value) -> String {
    match permission(&v["permission"]).as_str() {
        "denied" | "restricted" => "Zeno 未获得日历访问权限，请在「系统设置 → 隐私与安全性 → 日历」中允许".into(),
        "not_determined" => "尚未授权日历访问，请在 Zeno.app 中授权日历".into(),
        _ => { let e = clip(&s(&v["error"]), 200); format!("读取日历失败：{}", if e.is_empty() { "未知错误" } else { &e }) }
    }
}

pub fn events(root: &Path, from: &str, to: &str) -> Result<Vec<CalEvent>> {
    events_with(root, &helper_path(), from, to).map(|(_, _, list)| list)
}

fn events_with(root: &Path, bin: &Path, from: &str, to: &str) -> Result<(DateTime<FixedOffset>, DateTime<FixedOffset>, Vec<CalEvent>)> {
    let (start, end) = normalize_range(root, from, to)?;
    let (from_s, to_s) = (rfc(start), rfc(end));
    let v = run_helper(root, bin, &["events", "--from", &from_s, "--to", &to_s])?;
    if v["ok"] != true { return Err(helper_error(&v)); }
    let list = crate::base::events::array(&v["events"]).iter().take(MAX_EVENTS).map(|e| CalEvent {
        title: clip(&s(&e["title"]), 200), start: clip(&s(&e["start"]), 40), end: clip(&s(&e["end"]), 40),
        all_day: e["all_day"] == true, calendar: clip(&s(&e["calendar"]), 80), location: clip(&s(&e["location"]), 200),
    }).collect();
    Ok((start, end, list))
}

pub fn query(root: &Path, from: &str, to: &str) -> Value { query_with(root, &helper_path(), from, to) }
fn query_with(root: &Path, bin: &Path, from: &str, to: &str) -> Value {
    match events_with(root, bin, from, to) {
        Ok((a, b, list)) => json!({"ok": true, "from": rfc(a), "to": rfc(b), "count": list.len(), "events": list}),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use crate::base::testkit::write_exec_script;

    pub(crate) fn fake_helper(dir: &Path, status_json: &str, events_json: &str) -> PathBuf {
        write_exec_script(dir, "zeno-calendar", &format!(
            "#!/bin/sh\nif [ \"$1\" = status ]; then echo '{status_json}'; exit 0; fi\n\
             echo \"$@\" > \"$(dirname \"$0\")/args.txt\"\necho '{events_json}'\n"
        ))
    }

    #[test]
    fn helper_events_errors_env_and_range_validation() {
        let root = util::test_root();
        let r = root.path();
        util::write_json(&r.join("config/runtime.json"), &json!({"display_timezone": "+08:00", "home_timezone": "+08:00"})).unwrap();
        let bin = fake_helper(r, r#"{"ok":true,"permission":"granted"}"#,
            &format!(r#"{{"ok":true,"events":[{{"title":"{}","start":"2026-12-08T10:00:00+08:00","end":"2026-12-08T11:00:00+08:00","all_day":false,"calendar":"工作","location":"A 会议室"}}]}}"#, "长".repeat(300)));
        assert_eq!(status_with(r, &bin), json!({"ok":true,"installed":true,"permission":"granted"}));
        let (a, b, list) = events_with(r, &bin, "2026-12-08", "2026-12-08").unwrap();
        assert!(b - a == Duration::days(1) && list.len() == 1 && list[0].title.chars().count() == 200 && list[0].location == "A 会议室" && !list[0].all_day);
        assert!(std::fs::read_to_string(r.join("args.txt")).unwrap().contains("--from 2026-12-08T00:00:00+08:00 --to 2026-12-09T00:00:00+08:00"));
        assert_eq!((query_with(r, &bin, "", "")["ok"].clone(), query_with(r, &bin, "", "")["count"].clone()), (json!(true), json!(1)));

        let denied = fake_helper(r, r#"{"ok":true,"permission":"denied"}"#, r#"{"ok":false,"error":"access denied","permission":"denied"}"#);
        assert!(status_with(r, &denied)["permission"] == "denied" && events_with(r, &denied, "", "").unwrap_err().contains("未获得日历访问权限"));
        let missing = r.join("nope/zeno-calendar");
        assert!(status_with(r, &missing)["installed"] == false && events_with(r, &missing, "", "").unwrap_err() == MISSING_HELPER);

        let ok_bin = fake_helper(r, r#"{"ok":true,"permission":"granted"}"#, r#"{"ok":true,"events":[]}"#);
        unsafe { std::env::set_var("ZENO_CALENDAR_BIN", &ok_bin) };
        assert!(helper_path() == ok_bin && status(r)["permission"] == "granted" && events(r, "2026-12-01", "2026-12-02").unwrap().is_empty());
        unsafe { std::env::remove_var("ZENO_CALENDAR_BIN") };
        assert_eq!(helper_path(), runtime::code_dir().join("desktop/native/bin/zeno-calendar"));

        let (a, b) = normalize_range(r, "", "").unwrap();
        assert!(b - a == Duration::days(7) && a.offset().local_minus_utc() == 8 * 3600);
        let (a, b) = normalize_range(r, "2026-12-01T09:30", "2026-12-01T10:00:00+08:00").unwrap();
        assert!(b - a == Duration::minutes(30) && normalize_range(r, "2026-01-01", "2026-03-03").is_ok());
        for (f, t) in [("2026-12-02", "2026-12-01"), ("2026-01-01", "2026-03-05"), ("tomorrow", "")] { assert!(normalize_range(r, f, t).is_err()); }
    }
}
