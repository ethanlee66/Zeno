//! Collected messages of the last days, read back from the inbox files.
use crate::base::{events::{array, object}, util::{self, s}};
use chrono::{Duration, Local};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::path::Path;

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
    crate::channels::sync::feishu::backfill_p2p_chat_names(&mut rows, &crate::base::feishu_ids::cached_p2p_peers(root));
    rows.sort_by_key(|r| std::cmp::Reverse(s(&r["create_time"])));
    latest["window_messages"] = json!(rows);
    latest
}

pub fn wechat_rows(root: &Path, hours: i64, limit_per_file: usize) -> Vec<Value> {
    let now = Local::now().fixed_offset();
    let cutoff = now - Duration::hours(hours);
    let mut by_id = IndexMap::new();
    for d in (0..(hours / 24 + 1).max(2)).rev() {
        let day = (now - Duration::days(d)).format("%Y-%m-%d").to_string();
        let rows = util::jsonl_tail(&root.join(format!("inbox/wechat/processed-{day}.jsonl")), limit_per_file)
            .into_iter().filter(|r| crate::base::events::parse_time(&r["timestamp"]).is_none_or(|t| t >= cutoff));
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
            .filter(|r| crate::base::events::parse_time(&r["received_at"]).is_none_or(|t| t >= now - Duration::hours(hours))));
    }
    by_id.into_values().collect()
}
