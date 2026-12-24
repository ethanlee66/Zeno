use super::{arr, plugin::{self, PluginPull}, retained_set};
use crate::{config::{Domains, Rules}, i18n, rules, todos::Todos, util::{self, Result, s}, wechat_policy};
use chrono::{DateTime, Local, SecondsFormat};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Default, Clone)]
pub struct Backfill { pub hours: i64, pub chat: String, pub at_me_only: bool }

/// What the optional local snapshot contributed to one WeChat sync.
pub struct VaultPull {
    pub items: Vec<Value>, pub recent: Vec<Value>, pub status: Value,
    pub cursor_ok: bool, pub cursor: Value, pub backlog: bool, pub errors: Vec<String>,
}
impl Default for VaultPull {
    fn default() -> Self {
        Self { items: vec![], recent: vec![], status: json!({"enabled": false, "ready": false, "state": "disabled"}), cursor_ok: false, cursor: Value::Null, backlog: false, errors: vec![] }
    }
}
#[allow(clippy::too_many_arguments)]
fn vault_pull(root: &Path, cfg: &Value, policy: &Path, reg: &Domains, rules: &Rules, seen: &mut Value, last_cursor: &Value, last_backlog: bool, backfill: &Backfill) -> VaultPull {
    #[cfg(feature = "wechat-vault")]
    { crate::vault::sync::pull(root, &cfg["wxvault3"], policy, reg, rules, seen, last_cursor, last_backlog, backfill) }
    #[cfg(not(feature = "wechat-vault"))]
    {
        let _ = (root, cfg, policy, reg, rules, seen, last_cursor, last_backlog, backfill);
        let mut status = crate::wechat_api::vault_unavailable();
        status["enabled"] = json!(true);
        VaultPull { status, ..VaultPull::default() }
    }
}

fn or_val(v: &Value, k: &str, fb: Value) -> Value { v.get(k).filter(|x| util::present(x)).cloned().unwrap_or(fb) }
pub(crate) fn load_seen(seen: &Value, k: &str) -> IndexSet<String> { arr(&seen[k]).into_iter().map(|v| s(&v)).collect() }

fn read_queue_file(path: &Path) -> Result<Vec<Value>> {
    Ok(match path.extension().and_then(|s| s.to_str()) {
        Some("jsonl") => util::jsonl(path),
        Some("json") => {
            let raw = util::read(path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
            if raw.is_array() { arr(&raw).into_iter().filter(Value::is_object).collect() } else if raw.is_object() { vec![raw] } else { vec![] }
        }
        Some("md" | "txt") => {
            let text = util::read_text(path)?.trim().to_string();
            if text.is_empty() { vec![] } else {
                let stamp: DateTime<Local> = path.metadata().and_then(|m| m.modified()).map_err(|e| e.to_string())?.into();
                vec![json!({"timestamp": stamp.to_rfc3339_opts(SecondsFormat::Secs, false), "chat_name": path.file_stem().unwrap().to_string_lossy(), "sender": "manual", "content": text})]
            }
        }
        _ => vec![],
    })
}

pub fn slices(root: &Path, items: &[Value]) -> Result<Value> {
    let reg = Todos::new(root).registry()?;
    let fallback = &reg.default_domain().id;
    let mut grouped: std::collections::HashMap<&str, Vec<&Value>> = reg.domains.iter().map(|d| (d.id.as_str(), vec![])).collect();
    for item in items {
        let raw = s(&item["domain"]);
        let dom = if raw.trim().is_empty() { Some(fallback.clone()) }
            else { reg.resolve(&raw).or_else(|| reg.domains.iter().find(|d| d.inbox_key == raw).map(|d| d.id.clone())) };
        if let Some(list) = dom.as_deref().and_then(|d| grouped.get_mut(d)) { list.push(item); }
    }
    let (now, mut counts) = (util::iso_now(), json!({}));
    for d in &reg.domains {
        let rows = &grouped[d.id.as_str()];
        counts[&d.id] = json!(rows.len());
        util::write_json(&root.join(&d.inbox).join("wechat_today.json"), &json!({"synced_at": now, "domain": d.inbox_key, "count": rows.len(), "items": &rows[rows.len().saturating_sub(80)..]}))?;
    }
    Ok(counts)
}

pub fn sync(root: &Path, cfg: &Value, seen: &mut Value, last_cursor: &Value, last_backlog: bool, plugin_cursor: &Value, backfill: &Backfill) -> Result<Value> {
    if cfg["enabled"] != true { return Ok(json!({"status": "disabled", "new_count": 0, "buckets": {}})); }
    // Before anything is read: the queue must not be consumed by a sync that fails.
    if plugin::enabled(cfg) && cfg["wxvault3"]["enabled"] == true { return Err(i18n::t(root, "plugin.both_enabled", &[])); }
    let queue = root.join(cfg["queue_dir"].as_str().unwrap_or("inbox/wechat/queue"));
    fs::create_dir_all(&queue).map_err(|e| e.to_string())?;
    let rule_path = root.join(cfg["buckets_file"].as_str().unwrap_or("inbox/wechat/buckets.json"));
    let policy = wechat_policy::policy_file(root, &cfg["wxvault3"]);
    let raw_rules = rules::compile_with(&util::read_json_opt(&rule_path)?.unwrap_or_else(|| json!({})), &policy)?;
    let reg = Todos::new(root).registry()?;
    let mut queue_seen = load_seen(seen, "wechat:queue");
    let (mut new, mut queue_count) = (vec![], 0usize);

    let mut files: Vec<_> = fs::read_dir(&queue).map_err(|e| e.to_string())?.flatten().map(|e| e.path())
        .filter(|p| p.is_file() && !p.file_name().unwrap().to_string_lossy().starts_with('.')).collect();
    files.sort();
    for path in files {
        let fname = path.file_name().unwrap().to_string_lossy().into_owned();
        for rec in read_queue_file(&path)? {
            let id = if util::present(&rec["id"]) { s(&rec["id"]) } else {
                util::sha256(["timestamp", "chat_name", "sender", "content"].map(|k| rec.get(k).map(s).unwrap_or_default()).join("|"), 16)
            };
            if queue_seen.contains(&id) { continue; }
            let cls = rules::classify_with(&reg, &rec, &raw_rules, true)?;
            queue_seen.insert(id.clone());
            if cls["ignored"] == true { continue; }
            new.push(json!({
                "id": id, "timestamp": or_val(&rec, "timestamp", json!(util::iso_now())),
                "chat_name": or_val(&rec, "chat_name", json!("")), "chat_type": or_val(&rec, "chat_type", json!("p2p")),
                "sender": or_val(&rec, "sender", json!("")), "content": s(&rec["content"]).chars().take(3000).collect::<String>(),
                "bucket": cls["bucket"], "domain": cls["domain"], "source": "queue", "source_file": fname,
            }));
            queue_count += 1;
        }
    }
    seen["wechat:queue"] = retained_set(&queue_seen, 10000);

    let vault_cfg = &cfg["wxvault3"];
    let pull = if vault_cfg["enabled"] == true { vault_pull(root, cfg, &policy, &reg, &raw_rules, seen, last_cursor, last_backlog, backfill) } else { VaultPull::default() };
    let VaultPull { items: vault_items, recent, status: vault_status, cursor_ok, cursor, backlog, errors } = pull;
    let vault_count = vault_items.len();
    new.extend(vault_items);

    let out = root.join("inbox/wechat");
    let today = out.join(format!("processed-{}.jsonl", Local::now().format("%Y-%m-%d")));
    // The plugin writes page by page, before the rows collected above: a sync killed while it runs then neither loses
    // nor repeats them.
    let mut plug = if plugin::enabled(cfg) {
        plugin::pull(root, &cfg["plugin"], &policy, &reg, &raw_rules, seen, plugin_cursor, &mut |rows| util::append_jsonl(&today, rows))
    } else { PluginPull::default() };
    if plugin::enabled(cfg) && backfill.hours > 0 { plug.warnings.push(i18n::t(root, "plugin.backfill_ignored", &[])); }
    util::append_jsonl(&today, &new)?;
    let items = util::jsonl(&today);
    let mut buckets = json!({});
    for item in &items {
        let b = item["bucket"].as_str().filter(|b| !b.is_empty()).unwrap_or(&raw_rules.default_bucket);
        buckets[b] = json!(buckets[b].as_u64().unwrap_or(0) + 1);
    }
    slices(root, &items)?;
    let new_count = new.len() + plug.new_count;
    let doc = json!({
        "synced_at": util::iso_now(), "new_count": new_count, "queue_new_count": queue_count,
        "vault_new_count": vault_count, "plugin_new_count": plug.new_count, "today_total": items.len(), "today_buckets": buckets,
        "recent_items": &items[items.len().saturating_sub(80)..], "recent_conversations": recent, "vault": vault_status,
    });
    util::write_json(&out.join("latest.json"), &doc)?;
    // Kept from the previous sync when this one reported none (nothing new, or the plugin failed).
    if let Some(chats) = plug.chats.take() { util::write_json(&root.join(plugin::CHATS_FILE), &json!({"chats": chats, "complete": !plug.chats_cut}))?; }
    let failed = vault_cfg["enabled"] == true && (vault_status["state"] == "error" || errors.iter().any(|e| !e.starts_with("cursor older") && !e.starts_with("backfill stopped")));
    let mut res = json!({
        "status": if failed || !plug.errors.is_empty() { "partial" } else { "ok" }, "new_count": new_count, "queue_new_count": queue_count,
        "vault_new_count": vault_count, "today_total": items.len(), "today_buckets": buckets,
        "vault_ready": vault_status["ready"] == true, "vault_state": vault_status["state"],
        "vault_cursor_ok": cursor_ok, "vault_cursor": cursor, "vault_backlog": backlog, "backfill_hours": backfill.hours,
        "plugin_new_count": plug.new_count, "plugin_state": plug.state, "plugin_message": plug.message, "plugin_backlog": plug.backlog,
        "errors": errors.into_iter().chain(plug.errors).collect::<Vec<_>>(),
    });
    // Structured cause for health alerts: the owner has to do something once.
    if plug.state == "setup_required" { res["error_kind"] = json!("setup"); }
    if !plug.warnings.is_empty() { res["warnings"] = json!(plug.warnings); }
    if let Some(c) = plug.cursor { res["plugin_cursor"] = c; }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_dedupes_ignored_rows_and_writes_domain_slices() {
        let root = util::test_root();
        let r = root.path();
        util::write_json(&r.join("inbox/wechat/queue/input.json"), &json!([{"id": "one", "chat_name": "allowed", "content": "hello"}, {"id": "two", "chat_name": "hidden", "content": "private"}])).unwrap();
        util::write_json(&r.join("inbox/wechat/buckets.json"), &json!({"default_bucket": "inbox", "buckets": {"inbox": {"domain": "personal"}}})).unwrap();
        util::write_json(&r.join("config/wxvault3.json"), &json!({"deny_chats": ["hidden"]})).unwrap();
        let (mut seen, cfg) = (json!({}), json!({"enabled": true}));
        assert_eq!(sync(r, &cfg, &mut seen, &Value::Null, false, &Value::Null, &Backfill::default()).unwrap()["new_count"], 1);
        assert_eq!(seen["wechat:queue"].as_array().unwrap().len(), 2);
        assert_eq!(sync(r, &cfg, &mut seen, &Value::Null, false, &Value::Null, &Backfill::default()).unwrap()["new_count"], 0);
        let slice = util::read_json(&r.join("inbox/personal/wechat_today.json"));
        assert!(slice["count"] == 1 && !slice.to_string().contains("private"));
    }
}
