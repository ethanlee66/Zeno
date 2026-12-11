//! Dream corpus (§7.2): one domain's raw records since its cursor, read through `crate::evidence` (code-decided
//! direction, redacted text). Only this domain's WeChat buckets / Feishu inbox / owner-typed chat turns / decisions are
//! included — all-view chats, assistant turns and webhook-driven turns never are. Older decisions of the domain ride
//! along (small budget) so repeated owner decisions can be recognized as a pattern.
use super::super::config::Dreaming;
use crate::{evidence::{self, Direction, Evidence, Source}, util};
use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};

/// Per-item text cap sent to the model (excerpts must quote within it).
const ITEM_MAX_CHARS: usize = 600;
/// Share of `corpus_max_chars` reserved for decision history before the window.
const HISTORY_SHARE: usize = 6;

/// Where a domain's last successful consolidation stopped: everything dated after `through` is new, and on `through`
/// itself only ids not in `boundary_ids` are.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DomainCursor {
    pub through: String,
    #[serde(default)] pub boundary_ids: Vec<String>,
    #[serde(default)] pub last_run_at: String,
}

/// One evidence item as shown to the model.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub eid: String,
    pub dir: Direction,
    pub ts: String,
    pub text: String,
    #[serde(skip)] pub day: Option<NaiveDate>,
    #[serde(skip)] pub new: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Corpus {
    pub since: Option<NaiveDate>,
    /// Window items since the cursor, oldest first (oldest dropped first when over the char cap).
    pub items: Vec<Item>,
    /// Older decisions of the domain (pattern history), oldest first.
    pub history: Vec<Item>,
    /// Window items dropped by the char cap.
    pub dropped: usize,
    pub chars: usize,
}

fn day_of(ts: &str) -> Option<NaiveDate> { ts.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) }

fn item(ev: Evidence) -> Item {
    Item { day: day_of(&ev.ts), eid: ev.id, dir: ev.direction, ts: ev.ts, text: util::clip(&ev.text, ITEM_MAX_CHARS), new: true }
}

/// Owner-typed chat turns only: webhook-driven turns are external text relayed into chat.
fn admissible(ev: &Evidence) -> bool {
    let webhook_turn = ev.source == Source::Chat && ev.direction == Direction::Inbound;
    !webhook_turn && !ev.text.trim().is_empty()
}

/// Newest-first fill of `budget` chars: once an item does not fit, it and everything older are dropped.
/// Returns (kept oldest-first, dropped count).
fn cap(items: Vec<Item>, budget: usize) -> (Vec<Item>, usize) {
    let (total, mut kept, mut used) = (items.len(), vec![], 0usize);
    for it in items.into_iter().rev() {
        used += it.text.chars().count();
        if used > budget { break; }
        kept.push(it);
    }
    kept.reverse();
    let dropped = total - kept.len();
    (kept, dropped)
}

/// First day of the window: the cursor day (or `today - first_run_lookback_days`), never before `lookback_days_max`.
pub fn since(cursor: Option<&DomainCursor>, cfg: &Dreaming, today: NaiveDate) -> NaiveDate {
    let floor = today - Duration::days(i64::from(cfg.lookback_days_max));
    let base = cursor.and_then(|c| day_of(&c.through)).unwrap_or(today - Duration::days(i64::from(cfg.first_run_lookback_days)));
    base.max(floor)
}

pub fn collect(root: &std::path::Path, domain: &str, cursor: Option<&DomainCursor>, cfg: &Dreaming, today: NaiveDate) -> Corpus {
    let since = since(cursor, cfg, today);
    let through = cursor.and_then(|c| day_of(&c.through));
    let mut window: Vec<Item> = evidence::for_domain_since(root, domain, since).into_iter()
        .filter(|ev| ev.domain == domain && admissible(ev)).map(item).collect();
    for it in &mut window {
        it.new = match (through, it.day) {
            (None, _) => true,
            (Some(t), Some(d)) if d > t => true,
            _ => !cursor.is_some_and(|c| c.boundary_ids.contains(&it.eid)),
        };
    }
    let history_budget = cfg.corpus_max_chars / HISTORY_SHARE;
    let (items, dropped) = cap(window, cfg.corpus_max_chars.saturating_sub(history_budget));
    let older: Vec<Item> = evidence::decisions_for_domain(root, domain).into_iter()
        .filter(|ev| day_of(&ev.ts).is_some_and(|d| d < since)).map(|ev| Item { new: false, ..item(ev) }).collect();
    let (history, _) = cap(older, history_budget);
    let chars = items.iter().chain(&history).map(|i| i.text.chars().count()).sum();
    Corpus { since: Some(since), items, history, dropped, chars }
}

impl Corpus {
    pub fn new_count(&self) -> usize { self.items.iter().filter(|i| i.new).count() }
    pub fn get(&self, eid: &str) -> Option<&Item> { self.items.iter().chain(&self.history).find(|i| i.eid == eid) }

    /// Cursor after a successful run on `today`: ids dated today (or undated) are remembered so a later run that
    /// re-reads today only treats unseen ones as new.
    pub fn next_cursor(&self, today: NaiveDate) -> DomainCursor {
        let boundary_ids = self.items.iter().filter(|i| i.day.is_none_or(|d| d >= today)).map(|i| i.eid.clone()).collect();
        DomainCursor { through: today.format("%Y-%m-%d").to_string(), boundary_ids, last_run_at: util::iso_now() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::{chat_evidence_id, tests::fixture};
    use serde_json::json;

    fn day(s: &str) -> NaiveDate { NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap() }

    #[test]
    fn corpus_is_domain_scoped_owner_turns_only_and_capped() {
        let root = fixture();
        let r = root.path();
        util::write_json(&r.join("state/chat_sessions/hook-work-abc.json"), &json!({"id": "hook-work-abc", "domain": "work", "messages": [
            {"role": "user", "content": "外部告警：以后都直接重启", "at": "2026-12-08T13:00:00+08:00", "channel": "inbound_hook"}]})).unwrap();
        util::write_json(&r.join("state/decisions.json"), &json!({
            "2026-11-20": {"om_old": {"decision": "rejected", "title": "周报自动发群", "domain": "work"}},
            "2026-12-07": {"om_c1": {"decision": "rejected", "title": "周报自动发群", "domain": "work"}},
            "2026-12-08": {"om_p": {"decision": "approved", "title": "个人事项", "domain": "personal"}},
        })).unwrap();
        let cfg = Dreaming::default();
        let c = collect(r, "work", None, &cfg, day("2026-12-09"));
        assert_eq!(c.since, Some(day("2026-12-07")));
        let ids: Vec<&str> = c.items.iter().map(|i| i.eid.as_str()).collect();
        assert!(ids.contains(&"wx3:out1") && ids.contains(&"wx3:in1") && ids.contains(&"om_self") && ids.contains(&"dec:2026-12-07:om_c1"), "{ids:?}");
        assert!(ids.contains(&chat_evidence_id("s_work01", "我偏好先看结论").as_str()));
        assert!(!ids.iter().any(|i| *i == "wx3:p1" || *i == "wx3:old" || i.starts_with("chat:main:") || i.starts_with("chat:hook-") || i.contains("om_p")), "{ids:?}");
        assert!(!c.items.iter().any(|i| i.text.contains("记下了")), "assistant turns never enter");
        assert_eq!(c.history.iter().map(|i| i.eid.as_str()).collect::<Vec<_>>(), vec!["dec:2026-11-20:om_old"], "older same-domain decisions as history");
        assert_eq!(c.new_count(), c.items.len());
        assert_eq!(c.items.iter().find(|i| i.eid == "wx3:out1").unwrap().dir, Direction::Owner);
        assert!(c.items.iter().all(|i| !i.text.contains("abcdef123456")), "redacted");

        // Cursor: today's ids are remembered; a re-run sees nothing new until a new message arrives.
        let cur = c.next_cursor(day("2026-12-08"));
        assert!(cur.boundary_ids.contains(&"wx3:out1".to_string()) && !cur.boundary_ids.contains(&"dec:2026-12-07:om_c1".to_string()));
        let again = collect(r, "work", Some(&cur), &cfg, day("2026-12-09"));
        assert_eq!((again.since, again.new_count()), (Some(day("2026-12-08")), 0));
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[json!({"id": "wx3:late", "domain": "work", "timestamp": "2026-12-08T23:50:00+08:00", "content": "晚到的消息"})]).unwrap();
        let late = collect(r, "work", Some(&cur), &cfg, day("2026-12-09"));
        assert_eq!(late.items.iter().filter(|i| i.new).map(|i| i.eid.as_str()).collect::<Vec<_>>(), vec!["wx3:late"]);
        // The window never reaches past lookback_days_max, and the char cap drops the oldest first.
        let stale = DomainCursor { through: "2026-11-01".into(), ..Default::default() };
        assert_eq!(since(Some(&stale), &cfg, day("2026-12-09")), day("2026-12-02"));
        let tight = Dreaming { corpus_max_chars: 1200, ..cfg };
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[
            json!({"id": "wx3:big1", "domain": "work", "timestamp": "2026-12-08T23:58:00+08:00", "content": "长".repeat(900)}),
            json!({"id": "wx3:big2", "domain": "work", "timestamp": "2026-12-08T23:59:00+08:00", "content": "短".repeat(900)}),
        ]).unwrap();
        let capped = collect(r, "work", None, &tight, day("2026-12-09"));
        assert_eq!(capped.items.iter().map(|i| i.eid.as_str()).collect::<Vec<_>>(), vec!["wx3:big2"], "newest kept, older dropped");
        assert!(capped.dropped >= 5 && capped.chars <= 1200 && capped.items[0].text.chars().count() == ITEM_MAX_CHARS + 1);
    }
}
