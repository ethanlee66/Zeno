//! Configuration editing with optimistic versions, reference checks, backups and rollback.
use crate::{
    config::{Domains, RESERVED},
    rules, sources,
    store::{Operation, Request, Store, StoreError},
    todos,
    util::{self, Lock, Result, s},
    wechat_policy::{Policy, merge_policy, policy_file, policy_path},
};
use chrono::{Duration, Local};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet, HashSet}, path::{Path, PathBuf}};

const MASK: &str = "••••";
type Places = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

fn ver(b: &[u8]) -> String { if b.is_empty() { String::new() } else { util::sha(b, 16) } }
fn obj(v: &Value) -> Value { if v.is_object() { v.clone() } else { json!({}) } }
fn json_bytes(v: &Value) -> Vec<u8> { let mut b = serde_json::to_vec_pretty(v).unwrap(); b.push(b'\n'); b }
fn prefixed(p: &str, f: &str) -> String { if f.is_empty() { p.into() } else { format!("{p}.{f}") } }
fn buckets_view(doc: &Value) -> Value { json!({"default_bucket": s(&doc["default_bucket"]), "buckets": obj(&doc["buckets"])}) }
fn norm_rel(raw: &str) -> String { raw.split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/") }

/// The file the console edits: the real config, or — before it exists — the built-in example as a template. The
/// sources example names the example's domains, so it is only offered while domains.json is still the example too.
fn effective(root: &Path, name: &str) -> Result<(&'static str, Vec<u8>)> {
    let primary = root.join(format!("config/{name}.json"));
    if primary.is_file() { return Ok(("file", util::read(&primary)?)); }
    let template = name == "domains" || !root.join("config/domains.json").is_file();
    Ok(crate::config::example(name).filter(|_| template).map_or(("missing", vec![]), |example| ("example", example.as_bytes().to_vec())))
}

pub fn versions(root: &Path) -> Result<Value> {
    Ok(json!({
        "domains": ver(&effective(root, "domains")?.1), "sources": ver(&effective(root, "sources")?.1),
        "buckets": ver(&util::read(&rules::path(root))?), "policy": ver(&util::read(&policy_path(root))?),
    }))
}

fn document(bytes: &[u8], name: &str) -> Result<Value> {
    if bytes.is_empty() { return Ok(json!({})); }
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| format!("{name} 不是合法 JSON，请先手动修复该文件"))?;
    if !doc.is_object() { return Err(format!("{name} 顶层必须是对象，请先手动修复该文件")); }
    Ok(doc)
}

fn note(reg: &Domains, places: &mut Places, spelling: &str, location: &str) -> Option<String> {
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

fn query(store: &mut Store, operation: Operation) -> Result<Vec<Value>> {
    let res = store.handle(Request { day: Local::now().format("%Y-%m-%d").to_string(), days: 7, operation });
    if res["status"] != "ok" { return Err(format!("消息引用检查失败：{}", s(&res["status"]))); }
    Ok(res["rows"].as_array().cloned().unwrap_or_default())
}

/// Everything that still refers to a domain; a domain in use cannot be deleted.
#[derive(Default, Serialize)]
pub struct Usage {
    pub todo_items: u64, pub todo_open: u64, pub buckets: Vec<String>,
    pub feishu_streams: u64, pub recent_messages: u64, pub spellings_in_use: Vec<String>,
}
impl Usage {
    fn in_use(&self) -> bool { self.todo_items > 0 || !self.buckets.is_empty() || self.feishu_streams > 0 || self.recent_messages > 0 }
}

pub fn usage(root: &Path, reg: &Domains) -> Result<(IndexMap<String, Usage>, Places)> { usage_with(root, reg, None) }

fn usage_with(root: &Path, reg: &Domains, buckets: Option<&Value>) -> Result<(IndexMap<String, Usage>, Places)> {
    let mut usage: IndexMap<String, Usage> = reg.domains.iter().map(|d| (d.id.clone(), Usage::default())).collect();
    let mut places = Places::new();
    for d in &reg.domains {
        let u = &mut usage[&d.id];
        for line in util::lines(&util::read_text(&root.join(format!("todos/{}.md", d.id)))?) {
            if let Some(m) = util::first(todos::TASK, &line) {
                u.todo_items += 1;
                if m.groups[2] == " " { u.todo_open += 1; }
            }
        }
    }
    let buckets = match buckets { Some(b) => b.clone(), None => rules::load(root)? };
    for (name, bucket) in buckets["buckets"].as_object().into_iter().flatten() {
        if let Some(id) = note(reg, &mut places, bucket["domain"].as_str().unwrap_or(""), &format!("buckets.json（桶「{name}」）")) {
            usage[&id].buckets.push(name.clone());
        }
    }
    let sdoc = util::read_json_opt(&root.join("config/sources.json"))?.unwrap_or_default();
    for (key, _) in sources::sections(&sdoc) { note(reg, &mut places, key, "sources.json"); }
    let events = util::read_json_opt(&root.join("config/events.json"))?.unwrap_or_default();
    for spec in events["feishu_streams"].as_array().into_iter().flatten() {
        if let Some(id) = note(reg, &mut places, spec["domain"].as_str().unwrap_or(""), "events.json（feishu_streams）") { usage[&id].feishu_streams += 1; }
    }
    if root.join("config/domains.json").is_file() {
        let mut store = Store::new(root);
        for row in query(&mut store, Operation::Wechat)? {
            let stamped = note(reg, &mut places, row["domain"].as_str().unwrap_or(""), "近 7 天微信消息");
            let Some(rule) = row["_rule_domain"].as_str() else { continue };
            if let Some(id) = if rule.is_empty() { stamped } else { reg.resolve(rule) } { usage[&id].recent_messages += 1; }
        }
        for d in &reg.domains {
            if root.join(&d.inbox).join("feishu").is_dir() {
                usage[&d.id].recent_messages += query(&mut store, Operation::Feishu { inbox_key: d.inbox_key.clone() })?.len() as u64;
            }
        }
    }
    for days in 0..7 {
        let date = (Local::now() - Duration::days(days)).format("%Y-%m-%d").to_string();
        for m in util::matches(r"(?i)\[([^\[\]`·•]+?)\s*[·•]\s*P[0-3]\]", &util::read_text(&root.join(format!("briefs/{date}.md")))?) {
            note(reg, &mut places, &m.groups[1], &format!("简报 {date}.md"));
        }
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
        "domains": reg.domains, "sources": {}, "wechat": {},
        "collector_schema": *sources::SCHEMA, "wechat_schema": *sources::WECHAT_SCHEMA,
        "reserved_ids": RESERVED, "id_pattern": "^[a-z][a-z0-9-]{0,31}$",
        "buckets": {"default_bucket": "", "buckets": {}}, "policy": {},
        "capabilities": {"wechat_vault": crate::wechat_api::VAULT_ENABLED},
    });
    match document(&sb, "sources.json") {
        Ok(doc) => {
            out["wechat"] = sources::mask(&obj(&doc["wechat"]));
            out["sources"] = sources::mask(&sources::canonical(&doc, &reg));
            if let Err(e) = sources::parse(&doc, &reg, "sources.json") { out["sources_error"] = json!(e); }
        }
        Err(e) => out["sources_error"] = json!(e),
    }
    match rules::load(root) {
        Ok(raw) => {
            if let Ok(doc) = rules::normalize_fields(&raw, &reg, false, false) { out["buckets"] = buckets_view(&doc); }
            if let Err((e, _)) = rules::normalize_fields(&raw, &reg, true, false) { out["buckets_error"] = json!(e); }
        }
        Err(e) => out["buckets_error"] = json!(e),
    }
    match Policy::load(&policy_path(root)) {
        Ok(p) => out["policy"] = p.public(),
        Err(e) => out["policy_error"] = json!(e),
    }
    match usage(root, &reg) {
        Ok((u, _)) => out["usage"] = Value::Object(u.iter().map(|(k, v)| (k.clone(), json!(v))).collect()),
        Err(e) => out["usage_error"] = json!(e),
    }
    Ok(out)
}

struct EditError { code: &'static str, message: String, field: Option<String> }
type EditResult<T> = std::result::Result<T, EditError>;
impl EditError {
    fn new(code: &'static str, message: impl Into<String>, field: Option<String>) -> Self { Self { code, message: message.into(), field } }
}
impl From<String> for EditError { fn from(m: String) -> Self { Self::new("invalid", m, None) } }
impl From<StoreError> for EditError {
    fn from(e: StoreError) -> Self {
        match e { StoreError::Config { field, message } => invalid(message, field), other => other.to_string().into() }
    }
}
fn invalid(message: impl Into<String>, field: impl Into<String>) -> EditError {
    EditError::new("invalid", message, Some(field.into()))
}

fn inbox(value: &Value, field: &str) -> EditResult<String> {
    let raw = value.as_str().map(str::trim).filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("inbox_dir 必须是非空字符串", field))?;
    if raw.contains('\\') || raw.starts_with(['/', '~']) {
        return Err(invalid(format!("inbox_dir「{raw}」必须是 Zeno 根目录下的相对路径（如 inbox/xxx）"), field));
    }
    let parts: Vec<_> = raw.split('/').filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| matches!(*p, "." | "..")) {
        return Err(invalid(format!("inbox_dir「{raw}」不能包含 . 或 .."), field));
    }
    Ok(parts.join("/"))
}
fn overlaps(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

fn validate_domains(raw: &Value, old: &Domains) -> EditResult<Domains> {
    Domains::parse(&json!({"domains": raw}))?;
    let mut normalized = vec![];
    for (i, item) in raw.as_array().into_iter().flatten().enumerate() {
        let field = format!("domains[{i}].inbox_dir");
        let mut item = item.clone();
        let id = s(&item["id"]);
        let path = if let Some(d) = old.domains.iter().find(|d| d.id == id) {
            if !item["inbox_dir"].is_null() && inbox(&item["inbox_dir"], &field)? != norm_rel(&d.inbox) {
                return Err(invalid(format!("已有域「{id}」的 inbox_dir 不可修改（当前 {}），否则历史快照与同步游标会丢失", d.inbox), field));
            }
            d.inbox.clone()
        } else {
            let val = if item["inbox_dir"].is_null() { json!(format!("inbox/{id}")) } else { item["inbox_dir"].clone() };
            let p = inbox(&val, &field)?;
            if !p.starts_with("inbox/") || p.len() == 6 { return Err(invalid("inbox_dir 必须位于 inbox/ 之下", field)); }
            if overlaps(&p, "inbox/wechat") { return Err(invalid("inbox_dir 与系统目录重叠，请换一个", field)); }
            p
        };
        item["inbox_dir"] = json!(path);
        normalized.push(item);
    }
    for (i, item) in normalized.iter().enumerate() {
        if old.domains.iter().any(|d| item["id"] == d.id) { continue; }
        let path = s(&item["inbox_dir"]);
        for (j, other) in normalized.iter().enumerate() {
            let op = s(&other["inbox_dir"]);
            if i != j && (overlaps(&path, &op) || Path::new(&path.to_lowercase()).file_name() == Path::new(&op.to_lowercase()).file_name()) {
                return Err(invalid(format!("inbox_dir「{path}」与域「{}」的目录重叠或末级目录名相同", s(&other["id"])), format!("domains[{i}].inbox_dir")));
            }
        }
    }
    Ok(Domains::parse(&json!({"domains": normalized}))?)
}

fn field_type(v: &Value, kind: &str) -> bool {
    match kind {
        "bool" => v.is_boolean(), "int" => v.is_i64() || v.is_u64(), "string" => v.is_string(),
        "string_list" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        "object_list" => v.as_array().is_some_and(|a| a.iter().all(Value::is_object)), _ => true,
    }
}
fn type_label(k: &str) -> &str { match k { "bool" => "true/false", "int" => "整数", "string" => "字符串", "string_list" => "字符串数组", "object_list" => "对象数组", _ => k } }

fn build_sources(client: &Value, base: &Value, reg: &Domains) -> EditResult<Value> {
    let client = client.as_object().ok_or_else(|| invalid("sources 必须是以域 ID 为键的对象", "sources"))?;
    let (labels, mut out) = (sources::labels(), json!({}));
    for (key, section) in client {
        let f = format!("sources.{key}");
        let domain = reg.resolve(key).ok_or_else(|| invalid(format!("sources 中的域「{key}」不存在"), &f))?;
        if out.get(&domain).is_some() { return Err(invalid("sources 中多个键指向同一个域", &f)); }
        if section.is_null() { continue; }
        let section = section.as_object().ok_or_else(|| invalid("每个域的采集器配置必须是对象", &f))?;
        let mut cols = json!({});
        for (kind, cfg) in section {
            let cf = format!("{f}.{kind}");
            if !sources::TYPES.contains(&kind.as_str()) { return Err(invalid(format!("未知采集器类型「{kind}」"), &cf)); }
            if cfg.is_null() { continue; }
            let cfg = cfg.as_object().ok_or_else(|| invalid("采集器配置必须是对象", &cf))?;
            let mut merged = obj(&base[&domain][kind]);
            for (k, v) in cfg {
                if v.is_null() { merged.as_object_mut().unwrap().remove(k); }
                else if !(v == MASK && sources::secret(k)) { merged[k] = v.clone(); }
            }
            for fd in sources::SCHEMA[kind]["fields"].as_array().unwrap() {
                let (key, typ) = (s(&fd["key"]), s(&fd["type"]));
                if merged.get(&key).is_some_and(|v| !field_type(v, &typ)) {
                    return Err(invalid(format!("{}「{}」必须是{}", s(&labels[kind]), s(&fd["label"]), type_label(&typ)), format!("{cf}.{key}")));
                }
                if merged["enabled"] == true && fd["required"] == true && merged[&key].as_str().is_none_or(|v| v.trim().is_empty()) {
                    return Err(invalid(format!("启用{}采集器时「{}」必填", s(&labels[kind]), s(&fd["label"])), format!("{cf}.{key}")));
                }
            }
            // Account passwords go to the Keychain only; never persist one that slipped into the payload.
            if kind == "mail" { sources::strip_mail_secrets(&mut merged); }
            if kind == "mail" && let Err((msg, field)) = sources::validate_mail(&merged) {
                return Err(invalid(format!("邮件：{msg}"), format!("{cf}.{field}")));
            }
            cols[kind] = merged;
        }
        out[&domain] = cols;
    }
    Ok(sources::canonical(&json!({"domains": out}), reg))
}

fn build_wechat(client: &Value, base: &Value) -> EditResult<Value> {
    let client = client.as_object().ok_or_else(|| invalid("wechat 必须是对象", "wechat"))?;
    let mut out = obj(base);
    for (k, v) in client {
        if v.is_null() { out.as_object_mut().unwrap().remove(k); }
        else if k == "wxvault3" {
            let patch = v.as_object().ok_or_else(|| invalid("wxvault3 必须是对象", "wechat.wxvault3"))?;
            let mut child = obj(&out[k]);
            for (key, value) in patch {
                if value.is_null() || key == "redaction_mode" { child.as_object_mut().unwrap().remove(key); }
                else { child[key] = value.clone(); }
            }
            out[k] = child;
        } else { out[k] = v.clone(); }
    }
    for fd in sources::WECHAT_SCHEMA["fields"].as_array().unwrap() {
        let (key, typ) = (s(&fd["key"]), s(&fd["type"]));
        let value = match key.split_once('.') { Some((a, b)) => out.get(a).and_then(|v| v.get(b)), None => out.get(&key) };
        if let Some(value) = value {
            let ok = match typ.as_str() {
                "int" => value.as_i64().is_some_and(|n| n > 0),
                "enum" => fd["options"].as_array().unwrap().iter().any(|o| o["value"] != "" && o["value"] == *value),
                _ => field_type(value, &typ),
            };
            if !ok { return Err(invalid(format!("微信「{}」格式无效", s(&fd["label"])), format!("wechat.{key}"))); }
        }
    }
    Ok(out)
}

fn write_plan_with_rollback(root: &Path, plan: Vec<(&str, PathBuf, Vec<u8>)>) -> EditResult<()> {
    let mut written: Vec<(PathBuf, Vec<u8>)> = vec![];
    for (name, path, data) in plan {
        let prev = util::read(&path)?;
        let res = (|| -> Result<()> { if !prev.is_empty() { util::backup(root, name, &prev)?; } util::atomic_write(&path, &data) })();
        if let Err(err) = res {
            written.push((path.clone(), prev));
            let rb_fail = written.iter().rev().fold(false, |acc, (p, old)| acc | if old.is_empty() {
                std::fs::remove_file(p).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).is_err()
            } else { util::atomic_write(p, old).is_err() });
            let tail = if rb_fail { "回滚未完成，请从 state/backups 恢复" } else { "已回滚" };
            return Err(EditError::new("write_failed", format!("写入 {} 失败（{err}），{tail}", path.file_name().unwrap().to_string_lossy()), None));
        }
        written.push((path, prev));
    }
    Ok(())
}

pub fn save(root: &Path, payload: &Value) -> Result<(u16, Value)> {
    // Lock order everywhere: config.lock, then buckets.lock.
    let _lock = Lock::acquire(root, "config.lock")?;
    let _buckets = Lock::acquire(root, "buckets.lock")?;
    match save_locked(root, payload) {
        Ok(value) => Ok((200, value)),
        Err(err) => {
            let status = match err.code { "conflict" | "in_use" | "confirm_required" => 409, "write_failed" => 500, _ => 400 };
            let mut value = json!({"ok": false, "code": err.code, "error": err.message, "versions": versions(root)?});
            if let Some(field) = err.field { value["field"] = json!(field); }
            Ok((status, value))
        }
    }
}

fn save_locked(root: &Path, payload: &Value) -> EditResult<Value> {
    if !payload.is_object() { return Err("请求体必须是 JSON 对象".to_string().into()); }
    let (hd, hs, hw, hb, hp) = (!payload["domains"].is_null(), !payload["sources"].is_null(), !payload["wechat"].is_null(), !payload["buckets"].is_null(), !payload["policy"].is_null());
    if !(hd || hs || hw || hb || hp) { return Err("请至少提供 domains、sources、wechat、buckets 或 policy 之一".to_string().into()); }
    if !payload["expected_versions"].is_object() { return Err(invalid("expected_versions 必填（取自 GET /api/config 的 versions）", "expected_versions")); }
    let ((dk, db), (sk, sb)) = (effective(root, "domains")?, effective(root, "sources")?);
    let sdoc = document(&sb, "config/sources.json")?;
    let (policy_file_path, bucket_path) = (policy_file(root, &sdoc["wechat"]["wxvault3"]), rules::path(root));
    let (bucket_bytes, policy_bytes) = (util::read(&bucket_path)?, util::read(&policy_file_path)?);
    let cur = json!({"domains": ver(&db), "sources": ver(&sb), "buckets": ver(&bucket_bytes), "policy": ver(&policy_bytes)});
    let policy_name = policy_file_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for (sec, present, file) in [("domains", hd, "domains.json"), ("sources", hs || hw, "sources.json"), ("buckets", hb, "buckets.json"), ("policy", hp, policy_name.as_str())] {
        if present {
            let exp = payload["expected_versions"][sec].as_str().ok_or_else(|| invalid(format!("expected_versions.{sec} 必填（取自 GET /api/config 的 versions）"), format!("expected_versions.{sec}")))?;
            if cur[sec] != exp { return Err(EditError::new("conflict", format!("{file} 已被其他人或进程修改，请刷新后重新编辑"), None)); }
        }
    }
    let ddoc = document(&db, "config/domains.json")?;
    let old = Domains::parse(&ddoc)?;
    let old_canon = sources::canonical(&sdoc, &old);
    let new = if hd { validate_domains(&payload["domains"], &old)? } else { Domains::parse(&json!({"domains": old.domains}))? };
    let changed = hd && json!(old.domains) != json!(new.domains);
    let removed: Vec<_> = old.domains.iter().filter(|d| !new.domains.iter().any(|n| n.id == d.id)).collect();
    let added: Vec<_> = new.domains.iter().filter(|d| !old.domains.iter().any(|o| o.id == d.id)).collect();
    let new_canon = if hs { Some(build_sources(&payload["sources"], &old_canon, &new)?) } else { None };
    let wechat = if hw { Some(build_wechat(&payload["wechat"], &sdoc["wechat"])?) } else { None };
    let old_buckets = if bucket_bytes.is_empty() { json!({}) } else { document(&bucket_bytes, "inbox/wechat/buckets.json")? };
    let old_default = s(&old_buckets["default_bucket"]).trim().to_string();
    let submitted = if hb {
        let raw = &payload["buckets"];
        let mut doc = rules::normalize_fields(raw, &new, true, false).map_err(|(m, f)| invalid(m, prefixed("buckets", &f)))?;
        if raw.get("ignore_chats").is_none() { doc["ignore_chats"] = old_buckets["ignore_chats"].clone(); }
        let wanted = s(&raw["default_bucket"]).trim().to_string();
        Some(rules::arrange(&doc, &new, if wanted.is_empty() { &old_default } else { &wanted }))
    } else { None };
    let policy = if hp { Some(merge_policy(&document(&policy_bytes, &policy_name)?, &payload["policy"]).map_err(|(m, k)| invalid(m, prefixed("policy", &k)))?) } else { None };

    let (usage, places) = usage_with(root, &old, submitted.as_ref())?;
    for d in &removed {
        let src_use = new_canon.as_ref().map_or(sk == "file" && old_canon.get(&d.id).is_some(), |c| c.get(&d.id).is_some());
        if usage[&d.id].in_use() || src_use {
            return Err(EditError::new("in_use", format!("域「{}」仍在使用中（待办、微信桶、采集器、事件流或近期消息），不能删除。请先清空/迁移这些引用后再删除；文件不会被自动删除。", d.id), Some("domains".into())));
        }
    }
    for (i, d) in new.domains.iter().enumerate() {
        let Some(prev) = old.domains.iter().find(|o| o.id == d.id) else { continue };
        let kept: HashSet<_> = sources::spellings(d).iter().map(|s| s.to_lowercase()).collect();
        for sp in sources::spellings(prev) {
            if kept.contains(&sp.to_lowercase()) { continue; }
            let mut locs: BTreeSet<String> = places.get(&d.id).into_iter().flat_map(|m| m.iter())
                .filter(|(k, _)| k.to_lowercase() == sp.to_lowercase()).flat_map(|(_, v)| v.iter().cloned()).collect();
            if hs { locs.remove("sources.json"); }
            if !locs.is_empty() {
                return Err(EditError::new("in_use", format!("域「{}」的写法「{sp}」仍被 {} 使用，不能移除或改名。如需改名，请把「{sp}」加入 aliases 保留。", d.id, locs.into_iter().collect::<Vec<_>>().join("、")), Some(format!("domains[{i}]"))));
            }
        }
    }
    let new_buckets = match submitted {
        Some(doc) => Some(doc),
        None if changed && !bucket_bytes.is_empty() => {
            let doc = rules::normalize_fields(&old_buckets, &new, true, false)
                .map_err(|(m, f)| invalid(format!("现有 buckets.json 无效，请先修复微信分桶：{m}"), prefixed("buckets", &f)))?;
            Some(rules::arrange(&doc, &new, &old_default))
        }
        None => None,
    };
    let default_bucket_note = new_buckets.as_ref().map(|b| s(&b["default_bucket"])).filter(|d| *d != old_default).map(|d| {
        if old_default.is_empty() { format!("默认微信桶设为「{d}」") } else { format!("默认微信桶将从「{old_default}」改为「{d}」") }
    });
    let (old_def, new_def) = (&old.default_domain().id, &new.default_domain().id);
    if old_def != new_def && payload["confirm_default_change"] != true {
        let note = default_bucket_note.as_ref().map(|n| format!("；{n}")).unwrap_or_default();
        return Err(EditError::new("confirm_required", format!("默认域将从「{old_def}」改为「{new_def}」：之后未标注域的消息和手动记录都会归入「{new_def}」{note}。确认无误请勾选确认后再保存。"), Some("domains".into())));
    }
    let final_canon = new_canon.unwrap_or_else(|| sources::canonical(&sdoc, &new));
    let mut new_sdoc = sdoc.clone();
    if hs { new_sdoc["domains"] = final_canon.clone(); }
    if let Some(wechat) = wechat && (wechat.as_object().is_some_and(|o| !o.is_empty()) || new_sdoc.get("wechat").is_some()) {
        new_sdoc["wechat"] = wechat;
    }
    if (hs || hw) && let Some(v) = new_sdoc.get_mut("wechat").and_then(|w| w.get_mut("wxvault3")).and_then(Value::as_object_mut) {
        v.remove("redaction_mode");
    }
    if hp && policy_file(root, &new_sdoc["wechat"]["wxvault3"]) != policy_file_path {
        return Err(invalid("不能在同一次保存中既修改 wxvault3 策略文件路径（config_file）又修改隐私策略，请分两次保存", "wechat.wxvault3.config_file"));
    }
    if hs || hw || sk == "file" {
        sources::parse(&new_sdoc, &new, "sources.json").map_err(|e| invalid(format!("采集器配置无效：{e}"), "sources"))?;
    }
    let mut plan: Vec<(&str, PathBuf, Vec<u8>)> = vec![];
    if changed || dk != "file" {
        let mut doc = ddoc;
        doc.as_object_mut().unwrap().remove("domains");
        doc["domains"] = json!(new.domains);
        plan.push(("domains", root.join("config/domains.json"), json_bytes(&doc)));
    }
    let mut push_diff = |name: &'static str, path: PathBuf, doc: &Value, prev: &[u8]| {
        let bytes = json_bytes(doc);
        if bytes != prev { plan.push((name, path, bytes)); }
    };
    if hs || hw {
        let path = root.join("config/sources.json");
        let prev = util::read(&path)?;
        push_diff("sources", path, &new_sdoc, &prev);
    }
    if let Some(doc) = &new_buckets { push_diff("buckets", bucket_path, doc, &bucket_bytes); }
    if let Some(doc) = &policy { push_diff("wxvault3", policy_file_path, doc, &policy_bytes); }
    plan.sort_by_key(|(name, _, _)| usize::from(if removed.is_empty() { *name != "domains" } else { *name == "domains" }));
    write_plan_with_rollback(root, plan)?;

    for d in added {
        std::fs::create_dir_all(root.join(&d.inbox)).map_err(|e| e.to_string())?;
        let p = root.join(format!("todos/{}.md", d.id));
        if !p.exists() { util::atomic_write(&p, todos::Todos::new(root).template(&d.id)?.as_bytes())?; }
    }
    let mut notices = vec![];
    let keys: HashSet<_> = old_canon.as_object().unwrap().keys().chain(final_canon.as_object().unwrap().keys()).collect();
    if changed || (hs && keys.iter().any(|k| old_canon[*k]["feishu"] != final_canon[*k]["feishu"])) {
        notices.push("飞书实时事件进程（feishu-events）需重启才能识别域变更".into());
    }
    if changed { notices.push("已打开的 MCP / AI 会话需新开会话才能看到新的域列表".into()); }
    if let Some(note) = default_bucket_note { notices.push(format!("{note}（默认桶须属于默认域）")); }
    let after = document(&effective(root, "sources")?.1, "sources.json")?;
    let after_policy = Policy::load(&policy_path(root)).map(|p| p.public()).unwrap_or_else(|_| json!({}));
    Ok(json!({
        "ok": true, "versions": versions(root)?, "domains": new.domains,
        "sources": sources::mask(&sources::canonical(&after, &new)), "wechat": sources::mask(&obj(&after["wechat"])),
        "buckets": buckets_view(&rules::load(root)?), "policy": after_policy, "notices": notices,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/config/domains.json");
    fn setup() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        util::atomic_write(&dir.path().join("config/domains.json"), FIXTURE).unwrap();
        dir
    }
    fn keys(v: &Value) -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() }
    fn write_j(r: &Path, rel: &str, v: Value) { util::write_json(&r.join(rel), &v).unwrap(); }
    fn sv(r: &Path, v: Value) -> (u16, Value) { save(r, &v).unwrap() }

    #[test]
    fn config_versions_masking_and_backup_preserve_secrets() {
        let dir = setup();
        let r = dir.path();
        let orig = get(r).unwrap();
        let p = json!({"expected_versions":orig["versions"],"sources":{"side":{"feishu":{"enabled":true,"profile":"work","private_token":"keep-me","custom":{"x":1}}}}});
        let (c, saved) = sv(r, p.clone());
        assert_eq!((c, saved["sources"]["nova"]["feishu"]["private_token"].as_str()), (200, Some(MASK)), "{saved}");
        assert_eq!(sv(r, p).0, 409);
        assert_eq!(sv(r, json!({"expected_versions":saved["versions"],"sources":{"nova":{"feishu":{"enabled":false,"private_token":MASK}}}})).0, 200);
        let disk = util::read_json(&r.join("config/sources.json"));
        assert_eq!((disk["domains"]["nova"]["feishu"]["private_token"].as_str(), disk["domains"]["nova"]["feishu"]["custom"]["x"].as_i64()), (Some("keep-me"), Some(1)));
        assert_eq!(std::fs::read_dir(r.join("state/backups")).unwrap().count(), 1);
    }

    #[test]
    fn mail_accounts_are_validated_as_object_list() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let acct = |id: &str| json!({"id": id, "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-x"});
        let save_mail = |accounts: Value| sv(r, json!({"expected_versions": cfg["versions"], "sources": {"side": {"mail": {"enabled": true, "accounts": accounts}}}}));
        let (c, out) = save_mail(json!([acct("a"), acct("a")]));
        assert_eq!((c, s(&out["field"]).ends_with("mail.accounts[1].id")), (400, true), "{out}");
        assert_eq!(save_mail(json!([acct("Bad Id")])).0, 400);
        assert_eq!(save_mail(json!("nope")).0, 400);
        let (c, out) = save_mail(json!([acct("a"), acct("b")]));
        assert_eq!(c, 200, "{out}");
        assert_eq!(util::read_json(&r.join("config/sources.json"))["domains"]["nova"]["mail"]["accounts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn mail_account_passwords_are_never_persisted() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mut a = json!({"id": "a", "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-nova-a"});
        a["password"] = json!("hunter2-example");
        a["token"] = json!(MASK);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "sources": {"side": {"mail": {"enabled": true, "accounts": [a]}}}}));
        assert_eq!(c, 200, "{out}");
        let raw = std::fs::read_to_string(r.join("config/sources.json")).unwrap();
        assert!(!raw.contains("hunter2-example") && !raw.contains("password") && !raw.contains(MASK), "{raw}");
        assert_eq!(util::read_json(&r.join("config/sources.json"))["domains"]["nova"]["mail"]["accounts"][0]["keychain_service"], "zeno-mail-nova-a");
        assert!(!out.to_string().contains("hunter2-example"));
    }

    #[test]
    fn referenced_domains_and_aliases_cannot_be_removed() {
        let dir = setup();
        let r = dir.path();
        util::atomic_write(&r.join("inbox/wechat/buckets.json"), br#"{"buckets":{"Work":{"domain":"side"}}}"#).unwrap();
        let cfg = get(r).unwrap();
        let (mut d1, mut d2) = (cfg["domains"].clone(), cfg["domains"].clone());
        d1.as_array_mut().unwrap().retain(|d| d["id"] != "nova");
        d2[1]["aliases"] = json!([]);
        for d in [d1, d2] {
            let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
            assert_eq!((c, out["code"].as_str()), (409, Some("in_use")));
        }
        assert_eq!(get(r).unwrap()["versions"], cfg["versions"]);
    }

    #[test]
    fn default_confirmation_new_domain_and_wechat_partial_merge() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        (d[2]["is_default"], d[0]["is_default"]) = (json!(false), json!(true));
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
        assert_eq!((c, out["code"].as_str()), (409, Some("confirm_required")));
        d.as_array_mut().unwrap().push(json!({"id":"lab","label":"Lab","inbox_dir":"inbox/lab"}));
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"confirm_default_change":true,"wechat":{"wxvault3":{"enabled":true,"config_file":"private-path","redaction_mode":"strict"}}}));
        assert!(c == 200 && r.join("todos/lab.md").is_file() && r.join("inbox/lab").is_dir() && out["wechat"]["wxvault3"].get("redaction_mode").is_none());
        assert!(!sources::WECHAT_SCHEMA.to_string().contains("redaction_mode"));
        let (c, out) = sv(r, json!({"expected_versions":out["versions"],"wechat":{"wxvault3":{"redaction_mode":"strict","max_messages_per_sync":321}}}));
        assert_eq!((c, out["wechat"]["wxvault3"]["config_file"].as_str(), out["wechat"]["wxvault3"].get("redaction_mode").is_none()), (200, Some("private-path"), true));
        assert_eq!(sv(r, json!({"expected_versions":out["versions"],"wechat":{"wxvault3":{"max_messages_per_sync":0}}})).0, 400);
    }

    #[test]
    fn example_template_is_editable_and_saving_creates_domains_json() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // An empty data root edits the built-in example; a stray example file in the root is ignored (examples are code).
        util::atomic_write(&r.join("config/domains.example.json"), FIXTURE).unwrap();
        let cfg = get(r).unwrap();
        assert!(cfg["domains_source"] == "example" && cfg["sources_source"] == "example" && crate::todos::Todos::new(r).registry().is_err());
        let ids: Vec<&str> = cfg["domains"].as_array().unwrap().iter().filter_map(|d| d["id"].as_str()).collect();
        assert_eq!(ids, ["work", "side", "personal"]);
        assert_eq!(sv(r, json!({"expected_versions":cfg["versions"],"sources":{"side":{"cnb":{"enabled":false}}}})).0, 200);
        assert!(r.join("config/domains.json").is_file() && get(r).unwrap()["domains_source"] == "file");
        assert_eq!(crate::todos::Todos::new(r).registry().unwrap().domains.len(), 3);
    }

    #[test]
    fn domain_errors_from_the_shared_validator_name_the_field() {
        let dir = setup();
        let cfg = get(dir.path()).unwrap();
        for (k, v, f) in [("color", json!("blue"), "domains[1].color"), ("id", json!("Bad"), "domains[1].id"), ("aliases", json!(["公司"]), "domains[1]"), ("label", json!(""), "domains[1].label")] {
            let mut d = cfg["domains"].clone();
            d[1][k] = v;
            let (c, out) = sv(dir.path(), json!({"expected_versions":cfg["versions"],"domains":d}));
            assert_eq!((c, out["field"].as_str()), (400, Some(f)), "{out}");
        }
    }

    #[test]
    fn combined_buckets_and_policy_save_validates_first_and_checks_each_version() {
        let dir = setup();
        let r = dir.path();
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket":"私聊","ignore_chats":["legacy"],"buckets":{"Nova":{"domain":"side","chat_keywords":["nova"]},"私聊":{"domain":"personal"}}}));
        write_j(r, "config/wxvault3.json", json!({"deny_chats":["noise"],"key_file":"/private/key.json","redaction_mode":"standard"}));
        let cfg = get(r).unwrap();
        assert_eq!(keys(&cfg["versions"]), ["domains", "sources", "buckets", "policy"]);
        assert!(cfg["buckets"].get("ignore_chats").is_none() && keys(&cfg["buckets"]["buckets"]) == ["Nova", "私聊"]);
        assert!(cfg["policy"]["deny_chats"] == json!(["noise"]) && keys(&cfg["policy"]).len() == 7 && !cfg["policy"].to_string().contains("/private/key.json"));
        let b = json!({"buckets":{"Nova":{"domain":"nova","chat_keywords":["nova"]},"Work":{"domain":"公司","chat_keywords":["globex"]},"私聊":{"domain":"personal"}}});
        let p = json!({"deny_chats":["noise","more"],"redaction_mode":"strict"});
        let body = |v: &Value, b: &Value, p: &Value| json!({"expected_versions":v,"buckets":b,"policy":p});
        for (sec, file) in [("buckets", "buckets.json"), ("policy", "wxvault3.json")] {
            let (mut stale, mut miss) = (cfg["versions"].clone(), cfg["versions"].clone());
            stale[sec] = json!("stale");
            miss.as_object_mut().unwrap().remove(sec);
            let (c, out) = sv(r, body(&stale, &b, &p));
            assert!(c == 409 && out["code"] == "conflict" && out["error"].as_str().unwrap().contains(file), "{out}");
            let (c, out) = sv(r, body(&miss, &b, &p));
            assert_eq!((c, out["field"].clone()), (400, json!(format!("expected_versions.{sec}"))));
        }
        let mut bad_b = b.clone();
        bad_b["buckets"]["Nova"]["chat_keywords"] = json!(["re:("]);
        for (bk, pk, f) in [(&bad_b, &p, "buckets.Nova.chat_keywords"), (&b, &json!({"deny_chats":"x"}), "policy.deny_chats"), (&b, &json!({"key_file":"/elsewhere"}), "policy.key_file"), (&b, &json!({"redaction_mode":"loud"}), "policy.redaction_mode")] {
            let (c, out) = sv(r, body(&cfg["versions"], bk, pk));
            assert_eq!((c, out["field"].as_str()), (400, Some(f)), "{out}");
        }
        assert_eq!(get(r).unwrap()["versions"], cfg["versions"]);
        let (c, out) = sv(r, body(&cfg["versions"], &b, &p));
        assert!(c == 200 && keys(&out["buckets"]["buckets"]) == ["Work", "Nova", "私聊"] && out["buckets"]["default_bucket"] == "私聊");
        assert!(out["policy"]["deny_chats"] == json!(["noise", "more"]) && out["policy"]["redaction_mode"] == "strict" && out["versions"] == get(r).unwrap()["versions"]);
        assert!(util::read_json(&r.join("config/wxvault3.json"))["key_file"] == "/private/key.json" && util::read_json(&rules::path(r))["ignore_chats"] == json!(["legacy"]));
        let (c, out) = sv(r, json!({"expected_versions":out["versions"],"policy":{"ignore_filehelper":true},"wechat":{"wxvault3":{"config_file":"elsewhere.json"}}}));
        assert_eq!((c, out["field"].as_str()), (400, Some("wechat.wxvault3.config_file")), "{out}");
    }

    #[test]
    fn deleting_a_domain_succeeds_when_its_buckets_move_in_the_same_request() {
        let dir = setup();
        let r = dir.path();
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket":"私聊","buckets":{"私聊":{"domain":"personal"},"Nova":{"domain":"nova","chat_keywords":["nova"]}}}));
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().retain(|x| x["id"] != "nova");
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
        assert_eq!((c, out["code"].as_str()), (409, Some("in_use")));
        let mut b = cfg["buckets"].clone();
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"buckets":b}));
        assert_eq!((c, out["field"].as_str()), (400, Some("buckets.Nova.domain")), "{out}");
        b["buckets"]["Nova"]["domain"] = json!("company");
        assert_eq!(sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"buckets":b})).0, 200);
        assert_eq!(keys(&util::read_json(&rules::path(r))["buckets"]), ["Nova", "私聊"]);
        assert!(Domains::parse(&util::read_json(&r.join("config/domains.json"))).unwrap().resolve("nova").is_none());
    }

    #[test]
    fn domain_changes_resort_buckets_and_rederive_the_default_bucket() {
        let dir = setup();
        let r = dir.path();
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket":"私聊","buckets":{"私聊":{"domain":"personal"},"Work":{"domain":"company"}}}));
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        (d[2]["is_default"], d[0]["is_default"]) = (json!(false), json!(true));
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
        assert!(c == 409 && out["error"].as_str().unwrap().contains("默认微信桶将从「私聊」改为「Work」"), "{out}");
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"confirm_default_change":true}));
        assert!(c == 200 && out["notices"].to_string().contains("「Work」"), "{out}");
        let disk = util::read_json(&rules::path(r));
        assert!(disk["default_bucket"] == "Work" && keys(&disk["buckets"]) == ["Work", "私聊"]);
        let mut d = out["domains"].clone();
        (d[0]["is_default"], d[1]["is_default"]) = (json!(false), json!(true));
        let (c, out) = sv(r, json!({"expected_versions":out["versions"],"domains":d,"confirm_default_change":true}));
        assert!(c == 200 && out["buckets"]["default_bucket"] == "副业（Nova）" && keys(&out["buckets"]["buckets"]) == ["Work", "副业（Nova）", "私聊"]);
    }
}
