//! What the owner turned down lately (`state/decisions.json`, 30 days), as hints for triage.
use crate::base::util::{self, s};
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
    }
}
