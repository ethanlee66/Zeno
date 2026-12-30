//! What the console reads: connections, routing and repositories as documents, and where each workspace is used.
use super::{Places, document, effective, obj, versions};
use crate::{
    base::{
        config::{Domains, RESERVED}, rules, sources::{self, Connection}, util::{self, Result, s},
        wechat_policy::Policy,
    },
    data::{projects::{self, RepoEntry}, todos},
};
use chrono::Local;
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

/// The console's connection rows: masked config without `enabled`, plus where the connection's data lands.
pub fn connections_view(conns: &[Connection], reg: &Domains) -> Value {
    json!(conns.iter().filter_map(|c| {
        let d = reg.domains.iter().find(|d| d.id == c.workspace)?;
        let (key, rel) = sources::connection_location(c, d);
        let mut v = sources::connection_json(c);
        v["config"] = sources::mask(&v["config"]);
        v["source_key"] = json!(key);
        v["out_rel"] = json!(rel.to_string_lossy().replace('\\', "/"));
        Some(v)
    }).collect::<Vec<_>>())
}

/// `connections` (empty when the document is invalid) for a sources.json document.
pub(super) fn source_views(out: &mut Value, doc: &Value, reg: &Domains) {
    out["connections"] = load_conns(doc, reg).map(|c| connections_view(&c, reg)).unwrap_or_else(|_| json!([]));
    out["multi_instance_kinds"] = json!(sources::MULTI_INSTANCE);
}

pub(super) fn load_conns(doc: &Value, reg: &Domains) -> Result<Vec<Connection>> { sources::connections(doc, reg, "sources.json") }

/// The WeChat routing view of a buckets.json document, in bucket order (invalid rules are skipped; `buckets_error`
/// names them). `bucket` is the hidden stable name; `is_default` marks where unmatched chats land.
pub fn routing_view(raw: &Value, reg: &Domains) -> Value {
    let Ok(doc) = rules::normalize_fields(raw, reg, false, false) else { return json!([]) };
    let default = crate::base::config::default_bucket_name(raw);
    json!(doc["buckets"].as_object().into_iter().flatten().map(|(name, b)| json!({
        "bucket": name, "workspace": rules::resolve_domain(reg, &s(&b["domain"])),
        "chat_keywords": b["chat_keywords"], "content_keywords": b["content_keywords"],
        "scoped_rules": if b["scoped_rules"].is_array() { b["scoped_rules"].clone() } else { json!([]) },
        "is_default": *name == default,
    })).collect::<Vec<_>>())
}

/// The console's repository rows: `path` as written (also `stored_path`, which names the entry in a save).
pub(super) fn repos_view(list: &[RepoEntry]) -> Value {
    json!(list.iter().map(|e| {
        let dir = projects::canonical_path(&e.path);
        json!({"workspace": e.workspace, "name": projects::repo_name(&e.name, &e.path), "path": e.path, "stored_path": e.path, "keywords": e.keywords, "about": e.about,
               "cnb_repo": e.cnb_repo, "edit_mode": e.edit_mode, "has_verify": e.verify.is_some(), "exists": dir.is_dir(), "is_git": dir.join(".git").exists()})
    }).collect::<Vec<_>>())
}

pub(super) fn note(reg: &Domains, places: &mut Places, spelling: &str, location: &str) -> Option<String> {
    let spelling = spelling.trim();
    if spelling.is_empty() { return None; }
    let id = reg.resolve(spelling)?;
    let d = reg.domains.iter().find(|d| d.id == id)?;
    let all = sources::spellings(d);
    let key = all.iter().find(|s| s.as_str() == spelling)
        .or_else(|| all.iter().find(|s| s.to_lowercase() == spelling.to_lowercase()))
        .cloned().unwrap_or_else(|| spelling.into());
    places.entry(id.clone()).or_default().entry(key).or_default().insert(location.into());
    Some(id)
}

/// Everything that still refers to a domain; a domain in use cannot be deleted.
#[derive(Default, Serialize)]
pub struct Usage {
    pub todo_items: u64, pub todo_open: u64, pub buckets: Vec<String>,
    pub recent_messages: u64, pub spellings_in_use: Vec<String>,
}
impl Usage {
    pub(super) fn in_use(&self) -> bool { self.todo_items > 0 || !self.buckets.is_empty() || self.recent_messages > 0 }
}

pub fn usage(root: &Path, reg: &Domains) -> Result<(IndexMap<String, Usage>, Places)> { usage_with(root, reg, None) }

pub(super) fn usage_with(root: &Path, reg: &Domains, buckets: Option<&Value>) -> Result<(IndexMap<String, Usage>, Places)> {
    let mut usage: IndexMap<String, Usage> = reg.domains.iter().map(|d| (d.id.clone(), Usage::default())).collect();
    let mut places = Places::new();
    let todo_store = todos::Todos::new(root);
    for d in &reg.domains {
        let u = &mut usage[&d.id];
        for item in todo_store.cached_file(&d.id)?.items.iter() {
            u.todo_items += 1;
            if !item.todo.done { u.todo_open += 1; }
        }
    }
    let buckets = match buckets { Some(b) => b.clone(), None => rules::load(root)? };
    for (name, bucket) in buckets["buckets"].as_object().into_iter().flatten() {
        if let Some(id) = note(reg, &mut places, bucket["domain"].as_str().unwrap_or(""), &format!("buckets.json（微信分流规则「{name}」）")) {
            usage[&id].buckets.push(name.clone());
        }
    }
    let sdoc = util::read_json_opt(&root.join("config/sources.json"))?.unwrap_or_default();
    for key in sources::workspace_keys(&sdoc) { note(reg, &mut places, key, "sources.json"); }
    // An unreadable repos.json is reported on its own (`repos_error`) and refuses deleting a workspace.
    let repos = projects::read_repos(root).ok().flatten().unwrap_or_default();
    for e in repos["repos"].as_array().into_iter().flatten() { note(reg, &mut places, e["workspace"].as_str().unwrap_or(""), "repos.json"); }
    {
        let shared = crate::base::perf_cache::shared_store(root);
        let mut store = shared.lock().unwrap_or_else(|e| e.into_inner());
        let day = Local::now().format("%Y-%m-%d").to_string();
        store.with_snapshot(&day, 7, |wechat, feishu| {
            for row in wechat {
                let stamped = note(reg, &mut places, row["domain"].as_str().unwrap_or(""), "近 7 天微信消息");
                let Some(rule) = row["_rule_domain"].as_str() else { continue };
                if let Some(id) = if rule.is_empty() { stamped } else { reg.resolve(rule) } { usage[&id].recent_messages += 1; }
            }
            for d in &reg.domains {
                usage[&d.id].recent_messages += crate::base::chat_rows::count(root, &d.inbox, 7);
                if root.join(&d.inbox).join("feishu").is_dir() { usage[&d.id].recent_messages += feishu.get(&d.inbox_key).map_or(0, Vec::len) as u64; }
            }
        }).map_err(|e| format!("消息引用检查失败：{}", e.code()))?;
    }
    for d in &reg.domains {
        usage[&d.id].spellings_in_use = sources::spellings(d).into_iter().filter(|sp| places.get(&d.id).is_some_and(|m| m.contains_key(sp))).collect();
    }
    Ok((usage, places))
}

pub fn get(root: &Path) -> Result<Value> {
    let (dk, db) = effective(root, "domains")?;
    let reg = Domains::parse(&document(&db, "config/domains.json")?).map_err(|e| e.to_string())?;
    let (sk, sb) = effective(root, "sources")?;
    let mut out = json!({
        "ok": true, "versions": versions(root)?, "domains_source": dk, "sources_source": sk,
        "domains": reg.domains, "wechat": {}, "connections": [],
        "multi_instance_kinds": sources::MULTI_INSTANCE, "wechat_routing": [], "repos": [],
        "collector_schema": *sources::SCHEMA, "wechat_schema": *sources::WECHAT_SCHEMA,
        "reserved_ids": RESERVED, "id_pattern": "^[a-z][a-z0-9-]{0,31}$",
        "policy": {},
    });
    match document(&sb, "sources.json") {
        Ok(doc) => {
            out["wechat"] = sources::mask(&obj(&doc["wechat"]));
            source_views(&mut out, &doc, &reg);
            let checked = sources::reject_legacy(&doc, "sources.json", crate::base::runtime::locale(root));
            if let Err(e) = checked.and_then(|_| sources::parse(&doc, &reg, "sources.json").map(drop)) { out["sources_error"] = json!(e); }
        }
        Err(e) => out["sources_error"] = json!(e),
    }
    match rules::load(root) {
        Ok(raw) => {
            out["wechat_routing"] = routing_view(&raw, &reg);
            if let Err((e, _)) = rules::normalize_fields(&raw, &reg, true, false) { out["buckets_error"] = json!(e); }
        }
        Err(e) => out["buckets_error"] = json!(e),
    }
    match projects::load_repos(root, &reg) {
        Ok(list) => out["repos"] = repos_view(&list),
        Err(e) => out["repos_error"] = json!(e),
    }
    match Policy::of_root(root) {
        Ok(p) => out["policy"] = p.public(),
        Err(e) => out["policy_error"] = json!(e),
    }
    match usage(root, &reg) {
        Ok((u, _)) => out["usage"] = Value::Object(u.iter().map(|(k, v)| (k.clone(), json!(v))).collect()),
        Err(e) => out["usage_error"] = json!(e),
    }
    Ok(out)
}
