//! Console snapshots and shared read models. A request never refreshes external sources implicitly.
use crate::{
    api::Api, events::{array, date, object}, rules, runtime, sources,
    util::{self, Result, s},
};
use chrono::{Duration, Local};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashSet}, path::Path};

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
        insert_rows(&mut by_id, last(util::jsonl(&dir.join(format!("{day}.jsonl"))), 400));
    }
    insert_rows(&mut by_id, array(&latest["window_messages"]).iter().cloned());
    let mut rows: Vec<_> = by_id.into_values().collect();
    crate::sync::feishu::backfill_p2p_chat_names(&mut rows, &crate::sync::feishu::cached_p2p_peers(root));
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
        let rows = last(util::jsonl(&root.join(format!("inbox/wechat/processed-{day}.jsonl"))), limit_per_file)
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

pub fn wechat(root: &Path) -> Value {
    let mut latest = object(&util::read_json(&root.join("inbox/wechat/latest.json")));
    let rows = wechat_rows(root, 24, 400);
    if rows.is_empty() { return latest; }
    let fallback = crate::config::default_bucket_name(&crate::rules::load(root).unwrap_or_default());
    let mut buckets = json!({});
    for row in &rows {
        let b = s(&row["bucket"]);
        let name = if b.is_empty() { &fallback } else { &b };
        buckets[name] = json!(buckets[name].as_u64().unwrap_or(0) + 1);
    }
    latest["today_total"] = json!(rows.len());
    latest["today_buckets"] = buckets;
    latest["recent_items"] = json!(last(rows, 200));
    latest
}

pub fn converted_for_domain(root: &Path, domain: &str) -> Result<BTreeSet<String>> {
    let path = root.join("todos").join(format!("{domain}.md"));
    if !path.is_file() { return Ok(BTreeSet::new()); }
    Ok(util::matches(r"`((?:om_|wx[34]:|mail:|wecom:)[A-Za-z0-9_:\-]+)`", &util::read_text(&path)?).into_iter().map(|m| m.groups[1].clone()).collect())
}

pub fn converted(api: &Api) -> Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    for d in &api.todos.registry()?.domains { ids.extend(converted_for_domain(&api.root, &d.id)?); }
    Ok(ids)
}

pub fn build(api: &Api) -> Result<Value> {
    let (root, reg) = (&api.root, api.todos.registry()?);
    let (cols, sources_error) = match sources::load(root, &reg) { Ok((_, c)) => (c, Value::Null), Err(e) => (vec![], json!(format!("config/sources.json: {e}"))) };
    let (daemons, daemons_error) = match runtime::daemons(root) { Ok(r) => (r, Value::Null), Err(e) => (vec![], json!(e)) };
    let (mut domains, mut todos, mut versions) = (json!({}), json!({}), json!({}));
    for d in &reg.domains {
        let (mut ch, base) = (json!({}), root.join(&d.inbox));
        for col in cols.iter().filter(|c| c.domain == d.id && c.enabled()) {
            if col.kind == "feishu" {
                ch["feishu"] = feishu(root, &d.inbox, 1);
                ch["feishu_live_events"] = json!(last(util::jsonl(&base.join(format!("feishu/events-{}.jsonl", date()))), 50));
            } else if col.kind == "wecom" {
                ch["wecom_api"] = util::read_json(&base.join("wecom/wecom_api.json"));
                ch["wecom_live_events"] = json!(last(util::jsonl(&base.join(format!("wecom/events-{}.jsonl", date()))), 50));
            } else if let Some(acct) = &col.account {
                // Per-account status only; message records stay in the snapshot.
                if !ch["mail"].is_object() { ch["mail"] = json!({}); }
                ch["mail"][acct] = crate::sync::mail::status_summary(root, col);
            } else if !col.primary {
                // Extra instances (`<inbox>/<kind>/<connection>`) sit beside the primary keys, keyed by connection id.
                let dir = root.join(col.out_rel());
                if !ch["connections"].is_object() { ch["connections"] = json!({}); }
                ch["connections"][&col.connection] = json!({
                    "kind": col.kind, "source_key": col.source_key, "label": col.display(),
                    "api": util::read_json(&dir.join(format!("{}_api.json", col.kind))), "repos": util::read_json(&dir.join("local_repos.json")),
                });
            } else {
                ch[format!("{}_api", col.kind)] = util::read_json(&base.join(&col.kind).join(format!("{}_api.json", col.kind)));
                ch[format!("{}_repos", col.kind)] = util::read_json(&base.join(&col.kind).join("local_repos.json"));
            }
        }
        domains[&d.id] = ch;
        let mut dom_todos = api.list_todos(&d.id)?;
        enrich_todo_feishu_peers(root, &d.inbox, &mut dom_todos);
        todos[&d.id] = json!(dom_todos);
        versions[&d.id] = json!(api.todos.version(&d.id)?);
    }
    let mut health = util::read_json_opt(&root.join("state/health.json")).ok().flatten().filter(Value::is_object).unwrap_or(Value::Null);
    if let Some(m) = health.as_object_mut() {
        m.remove("notify_throttle");
        m.remove("brief");
        let alerts: Vec<_> = array(&m.get("alerts").cloned().unwrap_or(Value::Null)).iter().filter(|a| a.is_object()).cloned().collect();
        m.insert("alerts".into(), json!(alerts));
    }
    let (pub_ev, schedules) = events_config(root, &reg);
    let merge_hints = crate::merge_watch::public_hints(root, &todos);
    let todo_workbenches = workbench_summaries(root, &reg, &todos);
    Ok(json!({
        "generated_at": util::iso_now(), "locale": runtime::locale(root).as_str(), "demo": crate::demo::is_demo(root), "first_run": false,
        "syncing": crate::actions::syncing(root), "brain": crate::brain::public_summary(root),
        "health": health, "sync_status": util::read_json(&root.join("state/sync_status.json")),
        "event_state": util::read_json(&root.join("state/event_state.json")), "events_config": pub_ev, "schedules": schedules,
        "daemons": daemons, "daemons_error": daemons_error, "sources_error": sources_error,
        "converted_message_ids": converted(api)?, "todos": todos, "todo_versions": versions,
        "artifacts": crate::artifacts::summary_map(root)?, "merge_hints": merge_hints, "todo_workbenches": todo_workbenches,
        "channels": {"domains": domains, "wechat": wechat(root), "wechat_buckets": rules::load(root).unwrap_or_else(|_| json!({})),
            "wechat_vault": crate::wechat_api::vault_default_status(root), "wechat_plugin": crate::wechat_api::plugin_status(root)},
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
        if let Ok(drafts) = crate::outbox::list(root, Some(&d.id), Some("draft")) {
            for dr in drafts {
                let Some(tid) = dr.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty()) else { continue };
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
        assert_eq!(build(&Api::new(r)).unwrap()["events_config"]["feishu_streams"], json!([
            {"enabled": true, "domain": "work", "profile": "corp", "event_key": "im.message.receive_v1", "as": "bot", "note": "n"},
            {"enabled": false, "domain": "work", "profile": "corp", "event_key": "vc.note.generated_v1", "as": "auto", "note": ""},
            {"enabled": false, "domain": "side", "profile": "alt", "event_key": "im.message.receive_v1", "as": "auto", "note": ""},
        ]));
    }

    #[test]
    fn extra_connections_sit_beside_the_primary_channel_keys() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work", "is_default": true}]));
        let r = root.path();
        util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "gh", "kind": "github", "enabled": true, "config": {}},
            {"id": "gh-oss", "kind": "github", "enabled": true, "primary": false, "config": {}},
        ]})).unwrap();
        util::write_json(&r.join("inbox/work/github/github_api.json"), &json!({"n": 1})).unwrap();
        util::write_json(&r.join("inbox/work/github/gh-oss/github_api.json"), &json!({"n": 2})).unwrap();
        let ch = &build(&Api::new(r)).unwrap()["channels"]["domains"]["work"];
        assert_eq!((&ch["github_api"]["n"], &ch["connections"]["gh-oss"]["api"]["n"], &ch["connections"]["gh-oss"]["source_key"]), (&json!(1), &json!(2), &json!("work_github_gh-oss")));
    }
}
