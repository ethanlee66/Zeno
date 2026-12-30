//! Message timestamps, retaining their original fixed offset for API serialization.
use crate::base::store_error::StoreError;
use chrono::{DateTime, Datelike, Duration, FixedOffset, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone, Timelike, Utc};
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Timestamp {
    pub micros: i64,
    pub iso: String,
}

fn render(dt: DateTime<FixedOffset>) -> Option<Timestamp> {
    if !(1..=9999).contains(&dt.year()) { return None; }
    let mut iso = dt.format("%Y-%m-%dT%H:%M:%S").to_string();
    if dt.nanosecond() != 0 { iso.push_str(&format!(".{:06}", dt.nanosecond() / 1000)); }
    iso.push_str(&dt.format("%:z").to_string());
    Some(Timestamp { micros: dt.timestamp_micros(), iso })
}

fn local(naive: NaiveDateTime) -> Option<Timestamp> {
    let dt = match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) => dt,
        LocalResult::Ambiguous(a, b) => a.min(b),
        LocalResult::None => [naive - Duration::days(1), naive + Duration::days(1)].iter()
            .filter_map(|p| Local.offset_from_utc_datetime(p).fix().from_local_datetime(&naive).single())
            .min()?.with_timezone(&Local),
    };
    render(dt.fixed_offset())
}

pub fn minimum_micros() -> i64 {
    local(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap().and_time(NaiveTime::MIN)).map_or(0, |t| t.micros)
}

fn epoch(n: u64) -> Option<Timestamp> {
    let micros = if n >= 1_000_000_000_000 { n.checked_mul(1_000)? } else { n.checked_mul(1_000_000)? };
    let dt = DateTime::<Utc>::from_timestamp_micros(i64::try_from(micros).ok()?)?;
    render(dt.with_timezone(&Local).fixed_offset())
}

/// Parses `Z`, `+HH:MM`, `+HHMM`, `+HH` (and `+H` / `+H:MM` when `short_hour` is true).
pub(crate) fn offset(raw: &str, short_hour: bool) -> Option<FixedOffset> {
    if raw.eq_ignore_ascii_case("z") { return FixedOffset::east_opt(0); }
    let sign = match raw.as_bytes().first()? { b'+' => 1, b'-' => -1, _ => return None };
    let body = &raw[1..];
    let (h, m): (i32, i32) = if let Some((h, m)) = body.split_once(':') {
        let ok_h = if short_hour { !h.is_empty() && h.len() <= 2 } else { h.len() == 2 };
        if !ok_h || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) { return None; }
        (h.parse().ok()?, m.parse().ok()?)
    } else if body.bytes().all(|b| b.is_ascii_digit()) {
        match body.len() {
            1 if short_hour => (body.parse().ok()?, 0),
            2 => (body.parse().ok()?, 0),
            4 => (body[..2].parse().ok()?, body[2..].parse().ok()?),
            _ => return None,
        }
    } else { return None };
    (h <= 23 && m <= 59).then(|| FixedOffset::east_opt(sign * (h * 3600 + m * 60)))?
}

fn clock(raw: &str) -> Option<NaiveTime> {
    let t = NaiveTime::parse_from_str(raw, "%H:%M:%S%.f").or_else(|_| NaiveTime::parse_from_str(raw, "%H:%M")).ok()?;
    let ns = t.nanosecond();
    (ns < 1_000_000_000).then(|| t.with_nanosecond(ns / 1000 * 1000))?
}

pub fn parse_str(s: &str) -> Option<Timestamp> {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) { return epoch(s.parse().ok()?); }
    let day = NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()?;
    let rest = &s[10..];
    if rest.is_empty() { return local(day.and_time(NaiveTime::MIN)); }
    if !matches!(rest.as_bytes()[0], b'T' | b't' | b' ') { return None; }
    let rest = &rest[1..];
    let (time, zone) = match rest.find(['+', '-', 'Z', 'z']) {
        Some(i) => (&rest[..i], Some(&rest[i..])),
        None => (rest, None),
    };
    let naive = day.and_time(clock(time)?);
    match zone { None => local(naive), Some(z) => render(offset(z, false)?.from_local_datetime(&naive).single()?) }
}

pub fn parse(raw: &Value) -> Option<Timestamp> {
    match raw { Value::String(s) => parse_str(s.trim()), Value::Number(n) => epoch(n.as_u64()?), _ => None }
}

/// Parses `all`, `today`, `yesterday`, `<n>m|h|d`, Unix seconds or an ISO time; 0 means no lower bound.
pub fn since_timestamp(since: &str) -> std::result::Result<i64, String> {
    let (text, now) = (since.trim().to_lowercase(), Local::now());
    let invalid = || format!("无法解析 since 参数: {since:?}（支持 all/today/yesterday/30m/24h/7d/Unix 秒/ISO 时间）");
    if text.is_empty() || text == "all" { return Ok(0); }
    if matches!(text.as_str(), "today" | "yesterday") {
        let date = now.date_naive() - Duration::days(i64::from(text == "yesterday"));
        return Local.from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap()).earliest().map(|d| d.timestamp()).ok_or_else(invalid);
    }
    if let Some(m) = crate::base::util::first(r"^(\d+)\s*([mhd])$", &text) {
        let unit = match m.groups[2].as_str() { "m" => 60, "h" => 3600, _ => 86400 };
        return m.groups[1].parse::<i64>().ok().and_then(|n| n.checked_mul(unit))
            .and_then(|n| now.timestamp().checked_sub(n)).ok_or_else(invalid);
    }
    if text.chars().all(|c| c.is_ascii_digit()) { return text.parse::<i64>().map_err(|_| invalid()); }
    parse_str(since.trim()).map(|d| d.micros.div_euclid(1_000_000)).ok_or_else(invalid)
}

pub fn dates(day: &str, days: usize) -> Result<Vec<String>, StoreError> {
    let day = NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|_| StoreError::Request)?;
    (0..days.max(1))
        .map(|n| day.checked_sub_signed(Duration::days(n as i64)).map(|d| d.format("%Y-%m-%d").to_string()).ok_or(StoreError::Request))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn since_takes_all_epochs_and_dates_and_refuses_typos() {
        for (raw, exp) in [("all", 0), ("", 0), ("1796428800", 1_796_428_800), ("1796428800000", 1_796_428_800_000)] { assert_eq!(since_timestamp(raw).unwrap(), exp, "{raw}"); }
        assert!(since_timestamp("2026-12-05T10:00:00+09:00").unwrap() > 0);
        for bad in ["yesterdy", "7 days", "-5h", "99999999999999999999d"] { assert!(since_timestamp(bad).is_err(), "{bad}"); }
    }

    #[test]
    fn parses_offsets_epochs_and_naive_local_dates() {
        for v in ["2026-12-04T12:34:56.123456+09:00", "2026-12-04 12:34:56.1234569+0900", " 2026-12-04T03:34:56.123456Z "] {
            assert_eq!(parse(&json!(v)).unwrap().micros, 1_796_355_296_123_456);
        }
        for (raw, exp) in [
            ("2026-12-04T12:34:56.123456+09:00", "2026-12-04T12:34:56.123456+09:00"),
            ("2026-12-04T12:43:00+09:00", "2026-12-04T12:43:00+09:00"),
            ("2026-12-04T12:34:56Z", "2026-12-04T12:34:56+00:00"),
            ("2026-12-04T12:34-05", "2026-12-04T12:34:00-05:00"),
        ] {
            assert_eq!(parse(&json!(raw)).unwrap().iso, exp);
        }
        assert_eq!(parse(&json!("1796355296")).unwrap().micros, 1_796_355_296_000_000);
        assert_eq!(parse(&json!(1_796_355_296_123u64)).unwrap().micros, 1_796_355_296_123_000);
        for bad in [json!("bad"), json!("2026-02-30"), json!("2026-12-04T24:00"), json!("2026-12-04T12:34:60"),
            json!("2026-12-04T12:34+24:00"), json!("999999999999999999999999"), json!(""), json!(1.5), json!(true), Value::Null] {
            assert!(parse(&bad).is_none(), "{bad}");
        }
        let local_us = |s: &str| Local.from_local_datetime(&NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()).earliest().unwrap().timestamp_micros();
        assert_eq!(parse(&json!("2026-12-04 12:43")).unwrap().micros, local_us("2026-12-04 12:43:00"));
        assert_eq!(parse(&json!("2026-12-04T12:43:05")).unwrap().micros, local_us("2026-12-04 12:43:05"));
        assert_eq!(parse(&json!("2026-12-04")).unwrap().micros, local_us("2026-12-04 00:00:00"));
        assert_eq!(minimum_micros(), local_us("1970-01-01 00:00:00"));
    }
}
