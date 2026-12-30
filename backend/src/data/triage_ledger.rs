//! Background-triage "already reviewed" ledger (message IDs only, never content).
//! Kill switch: `ZENO_TRIAGE_LEDGER=0` disables both filtering and recording.
use crate::base::util::{self, Lock, Result, s};
use chrono::{DateTime, Duration, FixedOffset, Local};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeMap, HashSet}, path::Path};

pub const REVIEWED_FILE: &str = "state/triage_reviewed.json";
pub const SERVED_FILE: &str = "state/triage_served.json";
const LOCK: &str = "triage-ledger.lock";
pub const RETENTION_DAYS: i64 = 8;
pub const MAX_ITEMS: usize = 20_000;
const JOURNAL_TTL_HOURS: i64 = 24;
pub const TRIAGE_SOURCES: &[&str] = &["prescreen_guard", "catchup_guard", "feishu_realtime"];

pub fn is_triage_source(source: &str) -> bool { TRIAGE_SOURCES.contains(&source) }

#[cfg(test)]
thread_local! { static TEST_DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[cfg(test)]
pub fn set_test_disabled(disabled: bool) { TEST_DISABLED.with(|c| c.set(disabled)); }

fn enabled_value(raw: Option<&str>) -> bool {
    !matches!(raw.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("0" | "false" | "off" | "no"))
}
pub fn enabled() -> bool {
    #[cfg(test)]
    if TEST_DISABLED.with(|c| c.get()) { return false; }
    enabled_value(crate::base::legacy::env_compat("TRIAGE_LEDGER").as_deref())
}

pub fn is_protected(row: &Value, _self_aliases: &[String]) -> bool { row["at_me"] == true || s(&row["source_tag"]) == "at_me" }
pub fn self_aliases(root: &Path) -> Vec<String> { crate::data::signals::Signals::load(root).aliases }

fn parse_at(v: &Value) -> Option<DateTime<FixedOffset>> { DateTime::parse_from_rfc3339(v.as_str()?).ok() }
fn now() -> DateTime<FixedOffset> { Local::now().fixed_offset() }
fn iso(t: DateTime<FixedOffset>) -> String { t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false) }
fn obj(v: &Value) -> Map<String, Value> { v.as_object().cloned().unwrap_or_default() }
fn read_ledger(root: &Path) -> (Map<String, Value>, Map<String, Value>) {
    let mut doc = util::read_json(&root.join(REVIEWED_FILE));
    let mut take = |key: &str| doc.get_mut(key).and_then(Value::as_object_mut).map(std::mem::take).unwrap_or_default();
    (take("items"), take("commits"))
}

fn prune_map(map: &mut Map<String, Value>, cutoff: DateTime<FixedOffset>, cap: Option<usize>, req_dom: bool) {
    map.retain(|_, v| parse_at(&v["at"]).is_some_and(|t| t >= cutoff) && (!req_dom || !s(&v["domain"]).is_empty()));
    if let Some(max) = cap && map.len() > max {
        let mut order: Vec<_> = map.iter().filter_map(|(id, v)| Some((parse_at(&v["at"])?, id.clone()))).collect();
        order.sort();
        for (_, id) in order.into_iter().take(map.len() - max) { map.remove(&id); }
    }
}

fn reviewed(items: Map<String, Value>, domain: Option<&str>) -> impl Iterator<Item = (String, String)> {
    let cutoff = now() - Duration::days(RETENTION_DAYS);
    items.into_iter().filter_map(move |(id, mut item)| {
        let Value::String(dom) = item.get_mut("domain")?.take() else { return None };
        if dom.is_empty() || domain.is_some_and(|d| d != dom) || parse_at(&item["at"])? < cutoff { return None; }
        Some((dom, id))
    })
}

/// One snapshot for every workspace in the current scan. Discard it before dispatch.
pub(crate) fn reviewed_by_domain(root: &Path) -> BTreeMap<String, HashSet<String>> {
    let mut by_domain = BTreeMap::<String, HashSet<String>>::new();
    for (domain, id) in reviewed(read_ledger(root).0, None) {
        by_domain.entry(domain).or_default().insert(id);
    }
    by_domain
}

pub fn reviewed_ids(root: &Path, domain: &str) -> HashSet<String> {
    reviewed(read_ledger(root).0, Some(domain)).map(|(_, id)| id).collect()
}

fn committed_items(root: &Path, event_id: &str) -> Option<Map<String, Value>> {
    let evt = event_id.trim();
    if !enabled() || evt.is_empty() { return None; }
    let (items, commits) = read_ledger(root);
    let cutoff = now() - Duration::hours(JOURNAL_TTL_HOURS);
    (parse_at(&commits.get(evt)?["at"])? >= cutoff).then_some(items)
}

pub fn was_committed(root: &Path, event_id: &str) -> bool {
    committed_items(root, event_id).is_some()
}

pub(crate) fn reviewed_after_commit(root: &Path, event_id: &str, domain: &str) -> Option<HashSet<String>> {
    let items = committed_items(root, event_id)?;
    Some(reviewed(items, Some(domain)).map(|(_, id)| id).collect())
}

pub fn record_served(root: &Path, event_id: &str, ids: &[(String, String)]) -> Result<()> {
    let evt = event_id.trim();
    if evt.is_empty() || ids.is_empty() || !enabled() { return Ok(()); }
    let _lock = Lock::acquire(root, LOCK)?;
    let path = root.join(SERVED_FILE);
    let (mut journal, t) = (obj(&util::read_json(&path)), now());
    prune_map(&mut journal, t - Duration::hours(JOURNAL_TTL_HOURS), None, false);
    let entry = journal.entry(evt).or_insert_with(|| json!({"at": iso(t), "ids": {}}));
    if !entry["ids"].is_object() { entry["ids"] = json!({}); }
    let map = entry["ids"].as_object_mut().unwrap();
    for (id, dom) in ids { if !id.is_empty() && !dom.is_empty() { map.insert(id.clone(), json!(dom)); } }
    util::write_json(&path, &Value::Object(journal))
}

fn commit_pairs(root: &Path, evt: &str, pairs: Vec<(String, String)>, t: DateTime<FixedOffset>, always_receipt: bool) -> Result<usize> {
    let (mut items, mut commits) = read_ledger(root);
    let mut triaged: Vec<String> = vec![];
    for (id, dom) in pairs {
        if !id.is_empty() && !dom.is_empty() { triaged.push(id.clone()); items.insert(id, json!({"domain": dom, "at": iso(t)})); }
    }
    let n = triaged.len();
    // Triage finished with these messages: start the 24-hour clock of their cached mail attachments.
    crate::data::attachment_store::mark_triaged(root, &triaged);
    if always_receipt || !commits.contains_key(evt) { commits.insert(evt.into(), json!({"at": iso(t), "count": n})); }
    prune_map(&mut items, t - Duration::days(RETENTION_DAYS), Some(MAX_ITEMS), true);
    prune_map(&mut commits, t - Duration::hours(JOURNAL_TTL_HOURS), Some(64), false);
    util::write_json(&root.join(REVIEWED_FILE), &json!({"version": 1, "items": items, "commits": commits}))?;
    Ok(n)
}

pub fn commit_served(root: &Path, event_id: &str) -> Result<usize> {
    let evt = event_id.trim();
    if !enabled() || evt.is_empty() { return Ok(0); }
    let _lock = Lock::acquire(root, LOCK)?;
    let served_path = root.join(SERVED_FILE);
    let mut journal = obj(&util::read_json(&served_path));
    let (entry, t) = (journal.remove(evt), now());
    let pairs = entry.as_ref().map(|e| obj(&e["ids"]).into_iter().map(|(id, d)| (id, s(&d))).collect()).unwrap_or_default();
    let n = commit_pairs(root, evt, pairs, t, entry.is_some())?;
    if entry.is_some() {
        prune_map(&mut journal, t - Duration::hours(JOURNAL_TTL_HOURS), None, false);
        util::write_json(&served_path, &Value::Object(journal))?;
    }
    Ok(n)
}

pub fn commit_direct(root: &Path, event_id: &str, domain: &str, ids: &[String]) -> Result<usize> {
    let (evt, dom) = (event_id.trim(), domain.trim());
    if !enabled() || evt.is_empty() || dom.is_empty() { return Ok(0); }
    let _lock = Lock::acquire(root, LOCK)?;
    commit_pairs(root, evt, ids.iter().map(|id| (id.trim().to_string(), dom.to_string())).collect(), now(), true)
}

pub fn discard_served(root: &Path, event_id: &str) -> Result<()> {
    let path = root.join(SERVED_FILE);
    if !path.exists() { return Ok(()); }
    let _lock = Lock::acquire(root, LOCK)?;
    let mut journal = obj(&util::read_json(&path));
    let before = journal.len();
    journal.remove(event_id.trim());
    prune_map(&mut journal, now() - Duration::hours(JOURNAL_TTL_HOURS), None, false);
    if journal.len() != before { util::write_json(&path, &Value::Object(journal))?; }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pairs(ids: &[(&str, &str)]) -> Vec<(String, String)> { ids.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect() }
    fn set(ids: &[&str]) -> HashSet<String> { ids.iter().map(|s| (*s).into()).collect() }

    #[test]
    fn ledger_commit_prune_kill_switch_and_protection() {
        let tmp = util::test_root();
        let r = tmp.path();
        record_served(r, "evt", &pairs(&[("a", "work"), ("b", "work")])).unwrap();
        assert!(reviewed_ids(r, "work").is_empty());
        assert_eq!(commit_served(r, "evt").unwrap(), 2);
        assert_eq!((reviewed_ids(r, "work"), reviewed_ids(r, "personal")), (set(&["a", "b"]), set(&[])));
        assert!(util::read_json(&r.join(SERVED_FILE)).get("evt").is_none() && commit_served(r, "evt").unwrap() == 0 && was_committed(r, "evt"));

        record_served(r, "evt2", &pairs(&[("c", "work")])).unwrap();
        discard_served(r, "evt2").unwrap();
        assert!(!was_committed(r, "evt2") && commit_served(r, "evt2").unwrap() == 0 && !reviewed_ids(r, "work").contains("c") && was_committed(r, "evt2"));

        record_served(r, "all", &pairs(&[("w1", "work")])).unwrap();
        record_served(r, "all", &pairs(&[("p1", "personal")])).unwrap();
        assert!(commit_served(r, "all").unwrap() == 2 && reviewed_ids(r, "work").contains("w1") && reviewed_ids(r, "personal").contains("p1"));
        assert_eq!(commit_direct(r, "direct", "personal", &["wx3:1".into(), "wx3:2".into()]).unwrap(), 2);
        assert!(was_committed(r, "direct") && reviewed_ids(r, "personal").contains("wx3:1") && !reviewed_ids(r, "work").contains("wx3:1"));
        let snapshot = reviewed_by_domain(r);
        assert_eq!(snapshot["work"], set(&["a", "b", "w1"]));
        assert_eq!(snapshot["personal"], set(&["p1", "wx3:1", "wx3:2"]));
        assert_eq!(reviewed_after_commit(r, "missing", "work"), None);
        commit_direct(r, "next", "work", &["new".into()]).unwrap();
        assert!(!snapshot["work"].contains("new"));
        assert_eq!(reviewed_after_commit(r, "next", "work"), Some(set(&["a", "b", "w1", "new"])));

        util::write_json(&r.join(REVIEWED_FILE), &json!({"version":1,"items":{"old":{"domain":"work","at":iso(now()-Duration::days(10))},"keep":{"domain":"work","at":iso(now()-Duration::hours(1))}}})).unwrap();
        assert_eq!(reviewed_ids(r, "work"), set(&["keep"]));
        assert_eq!(reviewed_by_domain(r)["work"], set(&["keep"]));
        record_served(r, "e", &pairs(&[("n", "work")])).unwrap();
        commit_served(r, "e").unwrap();
        let items = read_ledger(r).0;
        assert!(!items.contains_key("old") && items.contains_key("keep") && items.contains_key("n"));
        let base = now() - Duration::hours(2);
        let mut big: Map<_, _> = (0..MAX_ITEMS + 5).map(|i| (format!("m{i}"), json!({"domain":"work","at": iso(base + Duration::seconds(i as i64))}))).collect();
        prune_map(&mut big, now() - Duration::days(RETENTION_DAYS), Some(MAX_ITEMS), true);
        assert!(big.len() == MAX_ITEMS && !big.contains_key("m0") && big.contains_key(&format!("m{}", MAX_ITEMS + 4)));

        util::write_json(&r.join(SERVED_FILE), &json!({"stale":{"at": iso(now() - Duration::hours(30)), "ids":{"x":"work"}}})).unwrap();
        record_served(r, "fresh", &pairs(&[("y", "work")])).unwrap();
        assert!(util::read_json(&r.join(SERVED_FILE)).get("stale").is_none() && util::read_json(&r.join(SERVED_FILE)).get("fresh").is_some());
        assert!(!enabled_value(Some("0")) && !enabled_value(Some(" off ")) && enabled_value(None) && enabled_value(Some("1")));
        set_test_disabled(true);
        record_served(r, "off", &pairs(&[("z", "work")])).unwrap();
        assert!(commit_served(r, "fresh").unwrap() == 0 && !was_committed(r, "e"));
        set_test_disabled(false);
        assert!(util::read_json(&r.join(SERVED_FILE)).get("off").is_none() && was_committed(r, "e"));

        let aliases = vec!["Owner".into(), " 主人 ".into()];
        for (row, exp) in [
            (json!({"at_me": true}), true), (json!({"source_tag": "at_me"}), true),
            (json!({"direction": "out"}), false), (json!({"direction": "in", "at_me": false}), false),
            (json!({"source_tag": "p2p", "sender": "owner", "sender_type": "user"}), false),
            (json!({"source_tag": "p2p", "sender": "ou_abc", "sender_type": "bot"}), false),
        ] { assert_eq!(is_protected(&row, &aliases), exp); }
    }
}
