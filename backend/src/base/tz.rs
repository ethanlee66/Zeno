//! Timezone resolution supporting fixed offsets and system zoneinfo (TZif) without external crates.
use crate::base::{runtime, timestamps, util::s};
use chrono::{DateTime, FixedOffset, Local, Offset, Utc};
use std::{collections::HashMap, fs, path::Path, sync::{LazyLock, Mutex}};

static TZ_CACHE: LazyLock<Mutex<HashMap<String, Option<Vec<u8>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn parse_fixed_spec(raw: &str) -> Option<FixedOffset> {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("utc") || t.eq_ignore_ascii_case("gmt") { return FixedOffset::east_opt(0); }
    let rest = ["UTC", "utc", "GMT", "gmt"].iter().find_map(|p| t.strip_prefix(p)).map_or(t, str::trim);
    timestamps::offset(rest, true)
}

fn is_safe_iana_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.starts_with('/') && !name.ends_with('/')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'/' | b'.' | b'-'))
        && !name.split('/').any(|seg| matches!(seg, "" | "." | ".."))
}

fn read_zoneinfo(name: &str) -> Option<Vec<u8>> {
    if !is_safe_iana_name(name) { return None; }
    let mut cache = TZ_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.entry(name.to_string()).or_insert_with(|| fs::read(Path::new("/usr/share/zoneinfo").join(name)).ok()).clone()
}

fn be_u32(b: &[u8], o: usize) -> Option<usize> { Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize) }
fn be_i32(b: &[u8], o: usize) -> Option<i32> { Some(i32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?)) }
fn be_i64(b: &[u8], o: usize) -> Option<i64> { Some(i64::from_be_bytes(b.get(o..o + 8)?.try_into().ok()?)) }

fn lookup_tzif(bytes: &[u8], utc_ts: i64) -> Option<FixedOffset> {
    if bytes.get(0..4) != Some(b"TZif") || bytes.len() < 44 { return None; }
    let (v1_isut, v1_isstd, v1_leap, v1_time, v1_type, v1_char) =
        (be_u32(bytes, 20)?, be_u32(bytes, 24)?, be_u32(bytes, 28)?, be_u32(bytes, 32)?, be_u32(bytes, 36)?, be_u32(bytes, 40)?);
    let v2 = 44usize.checked_add(v1_time.checked_mul(5)?.checked_add(v1_type.checked_mul(6)?)?
        .checked_add(v1_char)?.checked_add(v1_leap.checked_mul(8)?)?.checked_add(v1_isstd)?.checked_add(v1_isut)?)?;
    let (hdr, is64) = if bytes[4] != 0 && bytes.get(v2..v2 + 4) == Some(b"TZif") { (v2, true) } else { (0, false) };
    if bytes.len() < hdr + 44 { return None; }
    let (timecnt, typecnt) = (be_u32(bytes, hdr + 32)?, be_u32(bytes, hdr + 36)?);
    if typecnt == 0 { return None; }
    let times_off = hdr + 44;
    let idx_off = times_off.checked_add(timecnt.checked_mul(if is64 { 8 } else { 4 })?)?;
    let tt_off = idx_off.checked_add(timecnt)?;
    if bytes.len() < tt_off.checked_add(typecnt.checked_mul(6)?)? { return None; }
    let (mut lo, mut hi) = (0usize, timecnt);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let t = if is64 { be_i64(bytes, times_off + mid * 8)? } else { be_i32(bytes, times_off + mid * 4)? as i64 };
        if t <= utc_ts { lo = mid + 1; } else { hi = mid; }
    }
    let idx = if lo == 0 { 0 } else { *bytes.get(idx_off + lo - 1)? as usize };
    if idx >= typecnt { return None; }
    FixedOffset::east_opt(be_i32(bytes, tt_off + idx * 6)?)
}

pub fn parse_offset(spec: &str, utc_ts: i64) -> Option<FixedOffset> {
    let t = spec.trim();
    if t.is_empty() { return None; }
    parse_fixed_spec(t).or_else(|| lookup_tzif(&read_zoneinfo(t)?, utc_ts))
}

fn local_offset_for(utc_ts: i64) -> FixedOffset {
    DateTime::from_timestamp(utc_ts, 0).map(|dt| dt.with_timezone(&Local).offset().fix())
        .unwrap_or_else(|| Local::now().offset().fix())
}

pub fn home_offset(root: &Path, utc_ts: i64) -> FixedOffset {
    parse_offset(&s(&runtime::config(root)["home_timezone"]), utc_ts).unwrap_or_else(|| local_offset_for(utc_ts))
}

/// `at` on the clocks of the home time zone, `YYYY-MM-DD HH:MM`.
pub fn home_clock(root: &Path, at: DateTime<Utc>) -> String {
    at.with_timezone(&home_offset(root, at.timestamp())).format("%Y-%m-%d %H:%M").to_string()
}

pub fn display_offset(root: &Path, utc_ts: i64) -> FixedOffset {
    parse_offset(&s(&runtime::config(root)["display_timezone"]), utc_ts).unwrap_or_else(|| home_offset(root, utc_ts))
}

pub fn format_display_hm(root: &Path, dt: DateTime<FixedOffset>) -> String {
    let (disp, home) = (display_offset(root, dt.timestamp()), home_offset(root, dt.timestamp()));
    let disp_hm = dt.with_timezone(&disp).format("%H:%M").to_string();
    if disp.local_minus_utc() != home.local_minus_utc() {
        format!("{disp_hm} (原 {})", dt.with_timezone(&home).format("%H:%M"))
    } else { disp_hm }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::util;
    use serde_json::json;

    #[test]
    fn fixed_and_iana_offsets_resolve_safely() {
        let ts = 1_765_000_000;
        for (spec, secs) in [("Z", 0), ("+08:00", 8 * 3600), ("UTC+9", 9 * 3600), ("GMT-5", -5 * 3600), ("-05:30", -(5 * 3600 + 1800))] {
            assert_eq!(parse_offset(spec, ts).unwrap().local_minus_utc(), secs);
        }
        for bad in ["../etc/passwd", "/usr/share/zoneinfo/UTC", "Asia/../Tokyo"] { assert!(parse_offset(bad, ts).is_none()); }
        for (zone, t, secs) in [
            ("Asia/Shanghai", ts, 8 * 3600), ("Asia/Tokyo", ts, 9 * 3600),
            ("America/New_York", DateTime::parse_from_rfc3339("2026-01-15T12:00:00Z").unwrap().timestamp(), -5 * 3600),
            ("America/New_York", DateTime::parse_from_rfc3339("2026-07-15T12:00:00Z").unwrap().timestamp(), -4 * 3600),
        ] {
            if Path::new("/usr/share/zoneinfo").join(zone).is_file() {
                assert_eq!(parse_offset(zone, t).unwrap().local_minus_utc(), secs);
            }
        }
        let root = util::test_root();
        util::write_json(&root.path().join("config/runtime.json"), &json!({"home_timezone": "+08:00", "display_timezone": "+09:00"})).unwrap();
        let dt = DateTime::parse_from_rfc3339("2026-12-05T14:00:00+08:00").unwrap();
        assert_eq!(format_display_hm(root.path(), dt), "15:00 (原 14:00)");
    }
}
