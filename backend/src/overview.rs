//! Console snapshots and shared read models. A request never refreshes external sources implicitly.
use crate::{
    api::Api, events::{array, object}, perf_cache::{self, FileStamp}, runtime, sources,
    todos::Todos, util::{self, Result, s},
};
use chrono::{Duration, Local};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashSet}, path::{Path, PathBuf}};

pub fn last(rows: Vec<Value>, limit: usize) -> Vec<Value> { util::retained_tail(rows, limit) }

fn insert_rows(by_id: &mut IndexMap<String, Value>, rows: impl IntoIterator<Item = Value>) {
    for row in rows {
        let id = s(&row["id"]);
        if !id.is_empty() { by_id.insert(id, row); }
    }
}

pub fn feishu(root: &Path, inbox: &str, days: usize) -> Value {
    let dir = root.join(inbox).join("feishu");
    let mut latest = object(&util::read_json(&dir.join("latest.json")));
    let mut by_id = IndexMap::new();
    for d in (0..days).rev() {
        let day = (Local::now() - Duration::days(d as i64)).format("%Y-%m-%d").to_string();
        insert_rows(&mut by_id, util::jsonl_tail(&dir.join(format!("{day}.jsonl")), 400));
    }
    insert_rows(&mut by_id, array(&latest["window_messages"]).iter().cloned());
    let mut rows: Vec<_> = by_id.into_values().collect();
    crate::sync::feishu::backfill_p2p_chat_names(&mut rows, &crate::feishu_ids::cached_p2p_peers(root));
    rows.sort_by_key(|r| std::cmp::Reverse(s(&r["create_time"])));
    latest["window_messages"] = json!(rows);
    latest
}

fn enrich_todo_feishu_peers(root: &Path, inbox: &str, items: &mut [Value]) {
    let mut needed = HashSet::new();
    for item in items.iter() {
        for line in item["details"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !line.contains("oc_") { continue; }
            for m in util::matches(r"\b(oc_[0-9a-f]{10,})\b", line) {
                needed.insert(m.groups[1].clone());
            }
        }
    }
    if needed.is_empty() { return; }
    let peers = crate::sync::feishu::resolve_p2p_peers_for_ids(root, inbox, &needed);
    if peers.is_empty() { return; }
    for item in items.iter_mut() {
        let Some(details) = item["details"].as_array_mut() else { continue };
        for val in details.iter_mut() {
            let Some(orig) = val.as_str() else { continue };
            if !orig.contains("oc_") { continue; }
            let mut next = orig.to_string();
            for (cid, peer) in &peers {
                if next.contains(cid) {
                    next = next.replace(&format!("`{cid}`"), &format!("`{peer}`")).replace(cid, peer);
                }
            }
            if next != orig {
                *val = Value::String(next);
            }
        }
    }
}

pub fn wechat_rows(root: &Path, hours: i64, limit_per_file: usize) -> Vec<Value> {
    let now = Local::now().fixed_offset();
    let cutoff = now - Duration::hours(hours);
    let mut by_id = IndexMap::new();
    for d in (0..(hours / 24 + 1).max(2)).rev() {
        let day = (now - Duration::days(d)).format("%Y-%m-%d").to_string();
        let rows = util::jsonl_tail(&root.join(format!("inbox/wechat/processed-{day}.jsonl")), limit_per_file)
            .into_iter().filter(|r| crate::events::parse_time(&r["timestamp"]).is_none_or(|t| t >= cutoff));
        insert_rows(&mut by_id, rows);
    }
    let mut rows: Vec<_> = by_id.into_values().collect();
    rows.sort_by_key(|r| s(&r["timestamp"]));
    rows
}

/// WeCom bot messages of the last `hours` from a connection's daily event files (`dir` = `Collector::out_rel`).
pub fn wecom_rows(root: &Path, dir: &Path, hours: i64) -> Vec<Value> {
    let now = Local::now().fixed_offset();
    let mut by_id = IndexMap::new();
    for d in (0..(hours / 24 + 1).max(2)).rev() {
        let day = (now - Duration::days(d)).format("%Y-%m-%d").to_string();
        insert_rows(&mut by_id, util::jsonl(&root.join(dir).join(format!("events-{day}.jsonl"))).into_iter()
            .filter(|r| crate::events::parse_time(&r["received_at"]).is_none_or(|t| t >= now - Duration::hours(hours))));
    }
    by_id.into_values().collect()
}

pub fn converted_for_domain(root: &Path, domain: &str) -> Result<BTreeSet<String>> {
    let path = root.join("todos").join(format!("{domain}.md"));
    if !path.is_file() { return Ok(BTreeSet::new()); }
    Ok((*Todos::new(root).cached_file(domain)?.converted_ids).clone())
}

pub fn converted(api: &Api) -> Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    for d in &perf_cache::domains(&api.root)?.domains { ids.extend(converted_for_domain(&api.root, &d.id)?); }
    Ok(ids)
}

/// The console's snapshot in two parts, polled separately: to-dos rarely change between two polls and the status nearly
/// always does, so each is answered (and skipped when unchanged) on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// `GET /api/overview`: the to-dos and what is shown on them. Also read by the phone.
    Todos,
    /// `GET /api/overview/status`: services, health, sync and schedules. Console only.
    Status,
}

impl Part {
    pub fn of_path(path: &str) -> Option<Self> {
        match path {
            "/api/overview" => Some(Self::Todos),
            "/api/overview/status" => Some(Self::Status),
            _ => None,
        }
    }
}

/// `state/event_state.json` keys the console shows; the rest is the event router's own bookkeeping.
const EVENT_STATE_KEYS: [&str; 6] = ["last_catchup_at", "last_catchup_result", "last_prescreen_at", "last_prescreen_result", "last_reminders_at", "last_housekeeping_at"];

/// Stamps of the files and directories that affect [`build`], used by the HTTP server's overview cache.
pub fn watched_stamps(root: &Path, part: Part) -> Vec<(PathBuf, Option<FileStamp>)> {
    let mut paths = vec![root.join("config/domains.json")];
    let reg = perf_cache::domains(root);
    match part {
        Part::Todos => {
            paths.push(root.join("state/merge_watch.json"));
            for d in reg.iter().flat_map(|r| &r.domains) {
                paths.push(root.join("todos").join(format!("{}.md", d.id)));
                for dir in ["proposals", "outbox", "attachments"] { paths.push(root.join("state").join(dir).join(&d.id)); }
                paths.push(crate::todo_card::path(root, &d.id));
                paths.push(root.join(&d.inbox).join("feishu/latest.json"));
            }
        }
        Part::Status => {
            paths.extend([
                "config/sources.json", "config/brain.json", "config/events.json", "config/runtime.json",
                "state/health.json", "state/sync_status.json", "state/event_state.json", "state/brain_running.json",
            ].map(|rel| root.join(rel)));
            if let Ok(reg) = &reg {
                let cols = sources::load(root, reg).map(|(_, c)| c).unwrap_or_default();
                paths.extend(cols.iter().filter_map(|c| Some(root.join(&c.inbox).join("mail").join(c.account.as_ref()?).join("latest.json"))));
            }
        }
    }
    paths.into_iter().map(|p| { let st = perf_cache::file_stamp(&p); (p, st) }).collect()
}

pub fn build(api: &Api, part: Part) -> Result<Value> {
    match part { Part::Todos => build_todos(api), Part::Status => build_status(&api.root) }
}

fn build_todos(api: &Api) -> Result<Value> {
    let (root, reg) = (&api.root, perf_cache::domains(&api.root)?);
    let (mut todos, mut versions) = (json!({}), json!({}));
    for d in &reg.domains {
        let mut dom_todos = api.list_todos(&d.id)?;
        enrich_todo_feishu_peers(root, &d.inbox, &mut dom_todos);
        todos[&d.id] = json!(dom_todos);
        versions[&d.id] = json!(api.todos.version(&d.id)?);
    }
    let merge_hints = crate::merge_watch::public_hints(root, &todos);
    let todo_workbenches = workbench_summaries(root, &reg, &todos);
    Ok(json!({"todos": todos, "todo_versions": versions, "merge_hints": merge_hints, "todo_workbenches": todo_workbenches}))
}

fn build_status(root: &Path) -> Result<Value> {
    let reg = perf_cache::domains(root)?;
    let mut mail = json!({});
    // Per-account status only; message records stay in the snapshot.
    for col in sources::load(root, &reg).map(|(_, c)| c).unwrap_or_default().iter().filter(|c| c.enabled()) {
        let Some(acct) = &col.account else { continue };
        if !mail[&col.domain].is_object() { mail[&col.domain] = json!({}); }
        mail[&col.domain][acct] = crate::sync::mail::status_summary(root, col);
    }
    let mut health = util::read_json_opt(&root.join("state/health.json")).ok().flatten().filter(Value::is_object).unwrap_or(Value::Null);
    if health.is_object() {
        let alerts: Vec<_> = array(&health["alerts"]).iter().filter(|a| a.is_object()).cloned().collect();
        health = json!({"alerts": alerts, "brain": health["brain"], "webhook": health["webhook"]});
    }
    let state = util::read_json(&root.join("state/event_state.json"));
    let event_state: serde_json::Map<String, Value> = EVENT_STATE_KEYS.iter().filter_map(|k| Some((k.to_string(), state.get(k)?.clone()))).collect();
    let (events_config, schedules) = events_config(root, &reg);
    Ok(json!({
        "demo": crate::demo::is_demo(root),
        "brain": crate::brain::public_summary(root),
        "health": health, "sync_status": {"last_sync_at": util::read_json(&root.join("state/sync_status.json"))["last_sync_at"]},
        "event_state": event_state, "events_config": events_config, "schedules": schedules,
        "daemons": runtime::daemons(root).unwrap_or_default(), "mail_accounts": mail,
    }))
}

/// Public view of `config/events.json` (defaults for missing keys) and its schedules; `feishu_streams` lists the
/// realtime streams of every Feishu connection.
fn events_config(root: &Path, reg: &crate::config::Domains) -> (Value, Value) {
    let events = util::read_json(&root.join("config/events.json"));
    let schedules = crate::events::schedules::schedules(&events);
    let mut pub_ev = json!({"scheduled_task_id":"","coalesce_window_seconds":180,"catchup":{},"triage_prescreen":{}});
    for (k, v) in pub_ev.as_object_mut().unwrap() { if let Some(ev) = events.get(k) { *v = ev.clone(); } }
    pub_ev["feishu_streams"] = json!(crate::events::stream::public_rows(root, reg));
    pub_ev["schedules"] = schedules.clone();
    (pub_ev, schedules)
}

fn workbench_summaries(root: &Path, reg: &crate::config::Domains, todos: &Value) -> Value {
    let mut by_dom = json!({});
    let att_root = root.join("state/attachments");
    for d in &reg.domains {
        let mut dom_map: serde_json::Map<String, Value> = serde_json::Map::new();
        let cards = crate::todo_card::load(root, &d.id).unwrap_or_default().cards;
        // The card's own reply no longer waits once the owner has answered in the original chat.
        let answered: std::collections::HashSet<&str> = cards.values().filter_map(|e| e.card.as_ref().filter(|c| c.replied.is_some())?.draft_id.as_deref()).collect();
        if let Ok(drafts) = crate::outbox::list(root, Some(&d.id), Some("draft")) {
            for dr in drafts {
                let Some(tid) = dr.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty() && !answered.contains(dr.id.as_str())) else { continue };
                let entry = dom_map.entry(tid.to_string()).or_insert_with(|| json!({"open_draft_count": 0}));
                let count = entry["open_draft_count"].as_u64().unwrap_or(0) + 1;
                entry["open_draft_count"] = json!(count);
                if count == 1 {
                    entry["draft_id"] = json!(dr.id);
                    entry["draft_to"] = json!(dr.to);
                    entry["draft_channel"] = json!(dr.channel);
                    entry["draft_updated_at"] = json!(dr.updated_at);
                }
            }
        }
        for (tid, ses) in crate::proposals::todo_session_summaries(root, &d.id) {
            let entry = dom_map.entry(tid).or_insert_with(|| json!({"open_draft_count": 0}));
            entry["proposal_id"] = ses["proposal_id"].clone();
            entry["proposal_status"] = ses["status"].clone();
            entry["runner_id"] = ses["runner_id"].clone();
            entry["session_id"] = ses["session_id"].clone();
            entry["session_status"] = ses["session_status"].clone();
            entry["finished_at"] = ses["finished_at"].clone();
        }
        for (tid, e) in cards.iter().filter(|(_, e)| e.card.is_some()) {
            dom_map.entry(tid.clone()).or_insert_with(|| json!({"open_draft_count": 0}))["card_rev"] = json!(e.rev);
        }
        if att_root.join(&d.id).is_dir() {
            let existing_digests = crate::attachments::existing_source_digests(root, &d.id);
            if !existing_digests.is_empty() {
                for item in todos[&d.id].as_array().into_iter().flatten() {
                    if item["done"] == true || item["rejected"] == true { continue; }
                    let tid = s(&item["id"]);
                    if tid.is_empty() { continue; }
                    let has_att = std::iter::once(format!("upload:{tid}"))
                        .chain(item["source_ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string))
                        .any(|sid| {
                            existing_digests.contains(&crate::attachments::source_digest(&sid))
                                && crate::attachments::has_stored_items(root, &d.id, &sid)
                        });
                    if has_att {
                        let entry = dom_map.entry(tid).or_insert_with(|| json!({"open_draft_count": 0}));
                        entry["has_attachments"] = json!(true);
                    }
                }
            }
        }
        if !dom_map.is_empty() {
            by_dom[&d.id] = Value::Object(dom_map);
        }
    }
    by_dom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feishu_streams_are_listed_from_the_connections() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work", "is_default": true}, {"id": "side"}]));
        let r = root.path();
        // A leftover list in events.json is not read.
        util::write_json(&r.join("config/events.json"), &json!({"feishu_streams": [{"enabled": true, "domain": "work", "profile": "old", "event_key": "old.event_v1"}]})).unwrap();
        util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "work-fs", "kind": "feishu", "enabled": true, "config": {"profile": "corp", "streams": [
                {"event_key": "im.message.receive_v1", "as": "bot", "enabled": true, "note": "n"}, {"event_key": "vc.note.generated_v1", "enabled": false}]}},
            {"id": "side-fs", "kind": "feishu", "workspace": "side", "enabled": false, "config": {"profile": "alt", "streams": [{"event_key": "im.message.receive_v1", "enabled": true}]}},
        ]})).unwrap();
        assert_eq!(build(&Api::new(r), Part::Status).unwrap()["events_config"]["feishu_streams"], json!([
            {"enabled": true, "domain": "work", "profile": "corp", "event_key": "im.message.receive_v1", "as": "bot", "note": "n"},
            {"enabled": false, "domain": "work", "profile": "corp", "event_key": "vc.note.generated_v1", "as": "auto", "note": ""},
            {"enabled": false, "domain": "side", "profile": "alt", "event_key": "im.message.receive_v1", "as": "auto", "note": ""},
        ]));
    }

    #[test]
    fn each_part_carries_only_what_its_readers_show() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work", "is_default": true}]));
        let r = root.path();
        util::write_json(&r.join("state/event_state.json"), &json!({"last_reminders_at": "2026-12-08T09:00:00+08:00", "seen": {"wx3:1": 1}})).unwrap();
        util::write_json(&r.join("state/health.json"), &json!({"updated_at": "x", "sources": {"work_feishu": {}}, "alerts": [{"kind": "brain"}, "junk"], "brain": {"last_ok_at": "y"}})).unwrap();
        let api = Api::new(r);
        let keys = |v: &Value| { let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect(); k.sort(); k };
        assert_eq!(keys(&build(&api, Part::Todos).unwrap()), ["merge_hints", "todo_versions", "todo_workbenches", "todos"]);
        let status = build(&api, Part::Status).unwrap();
        assert_eq!(status["event_state"], json!({"last_reminders_at": "2026-12-08T09:00:00+08:00"}));
        assert_eq!(status["health"], json!({"alerts": [{"kind": "brain"}], "brain": {"last_ok_at": "y"}, "webhook": null}));
        assert!(status.get("todos").is_none() && status["daemons"].is_array(), "{status}");
        // Router bookkeeping and collector churn change neither part.
        util::write_json(&r.join("state/event_state.json"), &json!({"last_reminders_at": "2026-12-08T09:00:00+08:00", "seen": {"wx3:2": 1}})).unwrap();
        util::write_json(&r.join("state/health.json"), &json!({"updated_at": "z", "sources": {}, "alerts": [{"kind": "brain"}], "brain": {"last_ok_at": "y"}})).unwrap();
        assert_eq!(build(&api, Part::Status).unwrap(), status);
    }

    #[test]
    fn a_changed_card_shows_in_the_todos() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work", "is_default": true}]));
        let r = root.path();
        let id = s(&Todos::new(r).add("work", "triage", "P1", "x", &json!({})).unwrap()["todo"]["id"]);
        let rev = || build(&Api::new(r), Part::Todos).unwrap()["todo_workbenches"]["work"][&id]["card_rev"].clone();
        assert!(rev().is_null(), "no card yet");
        for want in 1..=2 {
            crate::todo_card::update(r, "work", |d| d.cards.entry(id.clone()).or_default().card.get_or_insert_default().body.push('x')).unwrap();
            assert_eq!(rev(), want);
        }
        let draft = crate::outbox::create_unnoted(r, crate::outbox::NewDraft { domain: "work".into(), to: "A".into(), text: "好".into(), todo_id: Some(id.clone()), ..Default::default() }).unwrap();
        let waiting = || build(&Api::new(r), Part::Todos).unwrap()["todo_workbenches"]["work"][&id]["open_draft_count"].clone();
        let set = |f: &dyn Fn(&mut crate::todo_card::Card)| crate::todo_card::update(r, "work", |d| f(d.cards.get_mut(&id).unwrap().card.as_mut().unwrap())).unwrap();
        set(&|c| c.draft_id = Some(draft.id.clone()));
        assert_eq!(waiting(), 1);
        set(&|c| c.replied = Some(Default::default()));
        assert_eq!(waiting(), 0, "answered in the original chat");
    }
}
