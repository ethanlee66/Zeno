//! What the owner turned down lately (`state/decisions.json`, 30 days), as hints for triage.
use crate::util::{self, Lock, Result, s};
use chrono::{Duration, Local, NaiveDate};
use serde_json::{Value, json};
use std::path::Path;

const LOOKBACK_DAYS: i64 = 30;

fn parse_day(raw: &str) -> Option<NaiveDate> { raw.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) }

/// Up to 8 distinct titles rejected in `domain`, newest day first.
fn recent_rejections(root: &Path, domain: &str) -> Vec<String> {
    let (mut rejected, cutoff) = (vec![], Local::now().date_naive() - Duration::days(LOOKBACK_DAYS));
    let decisions = util::read_json(&root.join("state/decisions.json"));
    if let Some(by_date) = decisions.as_object() {
        let mut days: Vec<_> = by_date.keys().collect();
        days.sort();
        for day_key in days.into_iter().rev().filter(|k| parse_day(k).is_none_or(|d| d >= cutoff)) {
            for val in by_date[day_key].as_object().into_iter().flat_map(|o| o.values()) {
                if s(&val["domain"]) == domain && s(&val["decision"]) == "rejected" {
                    let title = util::clean(&s(&val["title"]));
                    if !title.is_empty() && !rejected.contains(&title) && rejected.len() < 8 { rejected.push(title); }
                }
            }
        }
    }
    rejected
}

pub fn domain_feedback_hints(root: &Path, domain: &str) -> Value {
    let rejected = recent_rejections(root, domain);
    let summary = if rejected.is_empty() { String::new() } else { format!("近期已驳回同类事项：{}", rejected.iter().take(4).cloned().collect::<Vec<_>>().join("；")) };
    json!({"has_hints": !rejected.is_empty(), "summary": summary, "recent_rejections": rejected})
}

/// Records that `title` should never have become a to-do, or takes that back (`None`). `key` identifies the to-do.
pub fn set_rejected(root: &Path, domain: &str, key: &str, title: Option<&str>) -> Result<()> {
    let _lock = Lock::acquire(root, "decisions.lock")?;
    let path = root.join("state/decisions.json");
    let mut doc = util::read_json_opt(&path)?.unwrap_or_else(|| json!({}));
    let days = doc.as_object_mut().ok_or("state/decisions.json is not a JSON object")?;
    let before = days.clone();
    let ours = |v: &Value| s(&v["domain"]) == domain && s(&v["decision"]) == "rejected";
    for entries in days.values_mut().filter_map(Value::as_object_mut) {
        if entries.get(key).is_some_and(ours) { entries.remove(key); }
    }
    days.retain(|day, v| before.get(day) == Some(v) || !v.as_object().is_some_and(serde_json::Map::is_empty));
    if let Some(title) = title {
        let today = Local::now().format("%Y-%m-%d").to_string();
        days.entry(today).or_insert_with(|| json!({}))[key] = json!({"domain": domain, "decision": "rejected", "title": title, "at": util::iso_now()});
    }
    if *days == before { return Ok(()); }
    util::write_json(&path, &doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hints_are_the_domains_recent_rejections() {
        let root = util::test_root();
        let day = |ago: i64| (Local::now().date_naive() - Duration::days(ago)).format("%Y-%m-%d").to_string();
        let (today, old) = (day(0), day(LOOKBACK_DAYS + 1));
        util::write_json(&root.path().join("state/decisions.json"), &json!({
            today: {"a": {"domain": "personal", "decision": "rejected", "title": "周报自动发群"}, "b": {"domain": "personal", "decision": "approved", "title": "交房租"}, "c": {"domain": "work", "decision": "rejected", "title": "别的域"}},
            old: {"d": {"domain": "personal", "decision": "rejected", "title": "过期"}},
        })).unwrap();
        assert_eq!(domain_feedback_hints(root.path(), "personal"), json!({"has_hints": true, "summary": "近期已驳回同类事项：周报自动发群", "recent_rejections": ["周报自动发群"]}));
        assert_eq!(domain_feedback_hints(root.path(), "none")["has_hints"], false);
        set_rejected(root.path(), "personal", "todo:t1", Some("新的驳回")).unwrap();
        assert_eq!(recent_rejections(root.path(), "personal"), ["周报自动发群", "新的驳回"]);
        set_rejected(root.path(), "work", "todo:t1", None).unwrap();
        assert_eq!(recent_rejections(root.path(), "personal").len(), 2, "another workspace cannot take it back");
        set_rejected(root.path(), "personal", "todo:t1", None).unwrap();
        assert_eq!(recent_rejections(root.path(), "personal"), ["周报自动发群"]);
    }
}
