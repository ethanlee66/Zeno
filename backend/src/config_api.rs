//! Configuration editing with optimistic versions, reference checks, backups and rollback.
use crate::{
    config::{Domains, RESERVED},
    i18n::Locale,
    projects::{self, RepoEntry},
    rules, sources::{self, Connection},
    store::{Operation, Request, Store, StoreError},
    sync::plugin, todos,
    util::{self, Lock, Result, s},
    wechat_policy::{Policy, merge_policy, policy_file, policy_path},
};
use chrono::Local;
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{collections::{BTreeMap, BTreeSet, HashSet}, path::{Path, PathBuf}};

const MASK: &str = "••••";
type Places = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

fn ver(b: &[u8]) -> String { if b.is_empty() { String::new() } else { util::sha(b, 16) } }
fn obj(v: &Value) -> Value { if v.is_object() { v.clone() } else { json!({}) } }
fn json_bytes(v: &Value) -> Vec<u8> { let mut b = serde_json::to_vec_pretty(v).unwrap(); b.push(b'\n'); b }
fn prefixed(p: &str, f: &str) -> String { if f.is_empty() { p.into() } else { format!("{p}.{f}") } }
fn norm_rel(raw: &str) -> String { raw.split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/") }
/// Order-sensitive content comparison (formatting ignored): serde_json maps compare order-insensitively.
fn same_json(a: &Value, b: &Value) -> bool { serde_json::to_string(a).ok() == serde_json::to_string(b).ok() }
fn conn_norm(conns: &[Connection]) -> Vec<Value> { conns.iter().map(sources::connection_json).collect() }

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
fn source_views(out: &mut Value, doc: &Value, reg: &Domains) {
    out["connections"] = load_conns(doc, reg).map(|c| connections_view(&c, reg)).unwrap_or_else(|_| json!([]));
    out["multi_instance_kinds"] = json!(sources::MULTI_INSTANCE);
}

fn load_conns(doc: &Value, reg: &Domains) -> Result<Vec<Connection>> { sources::connections(doc, reg, "sources.json") }

/// The WeChat routing view of a buckets.json document, in bucket order (invalid rules are skipped; `buckets_error`
/// names them). `bucket` is the hidden stable name; `is_default` marks where unmatched chats land.
pub fn routing_view(raw: &Value, reg: &Domains) -> Value {
    let Ok(doc) = rules::normalize_fields(raw, reg, false, false) else { return json!([]) };
    let default = crate::config::default_bucket_name(raw);
    json!(doc["buckets"].as_object().into_iter().flatten().map(|(name, b)| json!({
        "bucket": name, "workspace": rules::resolve_domain(reg, &s(&b["domain"])),
        "chat_keywords": b["chat_keywords"], "content_keywords": b["content_keywords"],
        "scoped_rules": if b["scoped_rules"].is_array() { b["scoped_rules"].clone() } else { json!([]) },
        "is_default": *name == default,
    })).collect::<Vec<_>>())
}

/// The console's repository rows: `path` as written (also `stored_path`, which names the entry in a save).
fn repos_view(list: &[RepoEntry]) -> Value {
    json!(list.iter().map(|e| {
        let dir = projects::canonical_path(&e.path);
        json!({"workspace": e.workspace, "name": projects::repo_name(&e.name, &e.path), "path": e.path, "stored_path": e.path, "keywords": e.keywords,
               "cnb_repo": e.cnb_repo, "edit_mode": e.edit_mode, "has_verify": e.verify.is_some(), "exists": dir.is_dir(), "is_git": dir.join(".git").exists()})
    }).collect::<Vec<_>>())
}

/// First free connection id for `(workspace, kind)`: `<workspace>-<kind>`, then `-2`, `-3`… (skipping names that
/// resolve to a workspace, see [`sources::connection_id_clash`]).
pub fn next_connection_id(taken: &HashSet<String>, reg: &Domains, workspace: &str, kind: &str) -> String {
    let base = format!("{workspace}-{kind}");
    std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}")))
        .find(|c| !taken.contains(c) && sources::connection_id_clash(c, reg).is_none()).unwrap()
}

/// Owner-facing reason a connection id is refused because `zeno-sync --only` would resolve it to something else.
fn id_clash_message(id: &str, reg: &Domains) -> Option<String> {
    Some(match sources::connection_id_clash(id, reg)? {
        sources::IdClash::Keyword => format!("连接 id「{id}」是同步关键字，`zeno-sync --only {id}` 无法单独选中该连接；请换一个 id"),
        sources::IdClash::Workspace(ws) => {
            let label = reg.domains.iter().find(|d| d.id == ws).map_or(ws.clone(), |d| d.label.clone());
            format!("连接 id「{id}」与工作区「{label}」的 ID、别名或名称相同，`zeno-sync --only {id}` 会同步整个工作区；请换一个 id")
        }
    })
}

/// The file the console edits: the real config, or — before it exists — what the backend runs on instead: the
/// built-in single `personal` registry for domains (`builtin`), nothing for sources (`missing`).
fn effective(root: &Path, name: &str) -> Result<(&'static str, Vec<u8>)> {
    let primary = root.join(format!("config/{name}.json"));
    if primary.is_file() { return Ok(("file", util::read(&primary)?)); }
    if name == "domains" { return Ok(("builtin", json_bytes(&crate::config::builtin_domains(root)))); }
    Ok(("missing", vec![]))
}

pub fn versions(root: &Path) -> Result<Value> {
    Ok(json!({
        "domains": ver(&effective(root, "domains")?.1), "sources": ver(&effective(root, "sources")?.1),
        "buckets": ver(&util::read(&rules::path(root))?), "policy": ver(&util::read(&policy_path(root))?),
        "repos": ver(&util::read(&root.join(projects::REPOS_FILE))?),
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
    pub recent_messages: u64, pub spellings_in_use: Vec<String>,
}
impl Usage {
    fn in_use(&self) -> bool { self.todo_items > 0 || !self.buckets.is_empty() || self.recent_messages > 0 }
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
        "capabilities": {"wechat_vault": crate::wechat_api::VAULT_ENABLED},
    });
    match document(&sb, "sources.json") {
        Ok(doc) => {
            out["wechat"] = sources::mask(&obj(&doc["wechat"]));
            source_views(&mut out, &doc, &reg);
            let checked = sources::reject_legacy(&doc, "sources.json", crate::runtime::locale(root));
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

pub(crate) struct EditError { code: &'static str, pub(crate) message: String, pub(crate) field: Option<String> }
pub(crate) type EditResult<T> = std::result::Result<T, EditError>;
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

pub(crate) fn validate_domains(raw: &Value, old: &Domains) -> EditResult<Domains> {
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
        "string_map" => v.as_object().is_some_and(|o| o.values().all(Value::is_string)),
        "object_list" => v.as_array().is_some_and(|a| a.iter().all(Value::is_object)), _ => true,
    }
}
fn type_label(k: &str) -> &str { match k { "bool" => "true/false", "int" => "整数", "string" => "字符串", "string_list" => "字符串数组", "string_map" => "字符串键值", "object_list" => "对象数组", _ => k } }

/// Schema field types, required-when-enabled fields and mail account rules for one collector config (`cfg` carries
/// `enabled`); mail account passwords are stripped. `cf` prefixes the field path in errors.
fn check_collector(kind: &str, cfg: &mut Value, cf: &str) -> EditResult<()> {
    let labels = sources::labels();
    for fd in sources::SCHEMA[kind]["fields"].as_array().unwrap() {
        let (key, typ) = (s(&fd["key"]), s(&fd["type"]));
        if cfg.get(&key).is_some_and(|v| !field_type(v, &typ)) {
            return Err(invalid(format!("{}「{}」必须是{}", s(&labels[kind]), s(&fd["label"]), type_label(&typ)), format!("{cf}.{key}")));
        }
        if cfg["enabled"] == true && fd["required"] == true && cfg[&key].as_str().is_none_or(|v| v.trim().is_empty()) {
            return Err(invalid(format!("启用{}采集器时「{}」必填", s(&labels[kind]), s(&fd["label"])), format!("{cf}.{key}")));
        }
    }
    // Account passwords go to the Keychain only; never persist one that slipped into the payload.
    if kind == "mail" { sources::strip_mail_secrets(cfg); }
    if kind == "mail" && let Err((msg, field)) = sources::validate_mail(cfg) {
        return Err(invalid(format!("邮件：{msg}"), format!("{cf}.{field}")));
    }
    if kind == "feishu" && let Err((msg, field)) = sources::validate_streams(cfg) {
        return Err(invalid(format!("飞书：{msg}"), format!("{cf}.{field}")));
    }
    Ok(())
}

/// Drops masked secret placeholders at any depth, so `••••` is never written to disk.
fn drop_masks(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|k, x| !(sources::secret(k) && *x == MASK));
            o.values_mut().for_each(drop_masks);
        }
        Value::Array(a) => a.iter_mut().for_each(drop_masks),
        _ => {}
    }
}

/// `connections[N]` named in a loader message, else the whole list.
fn conn_field(msg: &str) -> String {
    msg.find("connections[").and_then(|at| msg[at..].find(']').map(|end| msg[at..at + end + 1].to_string())).unwrap_or_else(|| "connections".into())
}

/// The console's full `connections` list → validated connections. Ids are generated against stored and submitted
/// ids together; masked secrets keep the stored value of the same id; `primary` is kept for an existing id that
/// stays in its workspace and otherwise defaults to "first of its (workspace, kind)".
fn build_connections(client: &Value, known: &[Connection], reg: &Domains, locale: Locale) -> EditResult<Vec<Connection>> {
    let list = client.as_array().ok_or_else(|| invalid("connections 必须是数组", "connections"))?;
    let labels = sources::labels();
    struct Draft<'a> { item: &'a Value, kind: String, ws: String, id: Option<String>, prev: Option<&'a Connection> }
    let mut drafts = vec![];
    for (i, item) in list.iter().enumerate() {
        let f = format!("connections[{i}]");
        let o = item.as_object().ok_or_else(|| invalid("每个连接必须是对象", &f))?;
        let kind = s(&item["kind"]).trim().to_string();
        if !sources::TYPES.contains(&kind.as_str()) { return Err(invalid(format!("未知采集器类型「{kind}」"), format!("{f}.kind"))); }
        let ws = match item.get("workspace") {
            None | Some(Value::Null) => reg.default_domain().id.clone(),
            Some(Value::String(w)) if w.trim().is_empty() => reg.default_domain().id.clone(),
            Some(Value::String(w)) => reg.resolve(w).ok_or_else(|| invalid(format!("工作区「{w}」不存在"), format!("{f}.workspace")))?,
            Some(_) => return Err(invalid("workspace 必须是字符串", format!("{f}.workspace"))),
        };
        let id = match item.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) if id.trim().is_empty() => None,
            Some(Value::String(id)) if sources::valid_connection_id(id.trim()) => Some(id.trim().to_string()),
            Some(_) => return Err(invalid("连接 id 无效：仅限小写字母、数字与 -，以字母或数字开头和结尾，最长 48 位", format!("{f}.id"))),
        };
        if let Some(msg) = id.as_deref().and_then(|id| id_clash_message(id, reg)) { return Err(invalid(msg, format!("{f}.id"))); }
        if let Some(id) = &id && drafts.iter().any(|d: &Draft| d.id.as_ref() == Some(id)) { return Err(invalid(format!("连接 id「{id}」重复"), format!("{f}.id"))); }
        let prev = id.as_ref().and_then(|id| known.iter().find(|c| c.id == *id));
        if let Some(p) = prev && p.kind != kind { return Err(invalid(format!("连接「{}」的类型不能从 {} 改为 {kind}；请删除后新建", p.id, p.kind), format!("{f}.kind"))); }
        for (k, ok) in [("enabled", Value::is_boolean as fn(&Value) -> bool), ("primary", Value::is_boolean), ("label", Value::is_string), ("config", Value::is_object)] {
            if o.get(k).is_some_and(|v| !v.is_null() && !ok(v)) { return Err(invalid(format!("{k} 类型无效"), format!("{f}.{k}"))); }
        }
        drafts.push(Draft { item, kind, ws, id, prev });
    }
    let mut taken: HashSet<String> = known.iter().map(|c| c.id.clone()).chain(drafts.iter().filter_map(|d| d.id.clone())).collect();
    for d in &mut drafts {
        if d.id.is_none() {
            let id = next_connection_id(&taken, reg, &d.ws, &d.kind);
            taken.insert(id.clone());
            d.id = Some(id);
        }
    }
    // An id that stays in its workspace keeps its stored `primary` (never re-assigned); a moved or new connection
    // takes an explicit `primary`, else the first of its (workspace, kind) becomes primary.
    for (i, d) in drafts.iter().enumerate() {
        if let (Some(p), Some(want)) = (d.prev.filter(|p| p.workspace == d.ws), d.item["primary"].as_bool()) && want != p.primary {
            return Err(invalid(format!("连接「{}」的 primary 不能修改（主连接决定快照目录与凭据名）；如需换主连接，请删除后重建", p.id), format!("connections[{i}].primary")));
        }
    }
    let fixed: Vec<Option<bool>> = drafts.iter().map(|d| d.prev.filter(|p| p.workspace == d.ws).map(|p| p.primary).or_else(|| d.item["primary"].as_bool())).collect();
    let mut claimed: HashSet<(String, String)> = drafts.iter().zip(&fixed).filter(|(_, p)| **p == Some(true)).map(|(d, _)| (d.ws.clone(), d.kind.clone())).collect();
    let mut out = vec![];
    for (i, (d, fixed)) in drafts.iter().zip(&fixed).enumerate() {
        let f = format!("connections[{i}]");
        let primary = fixed.unwrap_or_else(|| claimed.insert((d.ws.clone(), d.kind.clone())) || !sources::MULTI_INSTANCE.contains(&d.kind.as_str()));
        let enabled = d.item["enabled"].as_bool().or(d.prev.map(|p| p.enabled)).unwrap_or(false);
        let label = Some(s(&d.item["label"]).trim().to_string()).filter(|l| !l.is_empty())
            .or_else(|| d.prev.map(|p| p.label.clone())).unwrap_or_else(|| sources::default_label(&d.kind, locale));
        let mut config = json!({});
        for (k, v) in d.item["config"].as_object().into_iter().flatten() {
            if v.is_null() || k == "enabled" { continue; }
            if *v == MASK && sources::secret(k) {
                if let Some(old) = d.prev.map(|p| &p.config[k]).filter(|v| !v.is_null()) { config[k] = old.clone(); }
                continue;
            }
            config[k] = v.clone();
        }
        drop_masks(&mut config);
        config["enabled"] = json!(enabled);
        let mut conn = Connection { id: d.id.clone().unwrap(), kind: d.kind.clone(), label, enabled, workspace: d.ws.clone(), primary, config };
        // A move (or primary ↔ extra) changes the default credential names: keep the stored credential resolving.
        if let Some(p) = d.prev { sources::pin_default_credentials(p, &mut conn); }
        check_collector(&d.kind, &mut conn.config, &format!("{f}.config"))?;
        out.push(conn);
    }
    let mut primaries: HashSet<(&str, &str)> = HashSet::new();
    // Owner-facing messages name the workspace by its label, not its id.
    let ws_label = |id: &str| reg.domains.iter().find(|d| d.id == id).map_or_else(|| id.to_string(), |d| d.label.clone());
    for (i, c) in out.iter().enumerate() {
        let f = format!("connections[{i}]");
        let multi = sources::MULTI_INSTANCE.contains(&c.kind.as_str());
        let dup = (!c.primary && !multi) || (c.primary && !primaries.insert((&c.workspace, &c.kind)));
        if dup && !multi {
            let msg = if c.kind == "mail" { format!("工作区「{}」已有邮箱连接；更多邮箱请加到它的 accounts 里", ws_label(&c.workspace)) }
                else { format!("工作区「{}」只能有一个{}连接", ws_label(&c.workspace), s(&labels[&c.kind])) };
            return Err(invalid(msg, f));
        }
        if dup { return Err(invalid(format!("工作区「{}」有两个主{}连接；把多出来的一个设为 primary: false", ws_label(&c.workspace), s(&labels[&c.kind])), format!("{f}.primary"))); }
    }
    let doc = sources::to_doc(&out, None, &Map::new());
    let conns = sources::connections(&doc, reg, "connections").map_err(|e| invalid(e.clone(), conn_field(&e)))?;
    sources::collectors(&conns, reg, "connections").map_err(|e| invalid(e, "connections"))?;
    Ok(conns)
}

/// Index of the first entry whose directory another strict workspace registers too: such a path would have two owners.
fn strict_clash(list: &[RepoEntry], reg: &Domains) -> Option<(usize, String)> {
    let label = |id: &str| reg.domains.iter().find(|d| d.id == id && d.isolation == crate::config::Isolation::Strict).map(|d| d.label.clone());
    let paths: Vec<_> = list.iter().map(|e| projects::canonical_path(&e.path)).collect();
    list.iter().enumerate().find_map(|(i, e)| {
        label(&e.workspace)?;
        (0..i).filter(|&j| list[j].workspace != e.workspace && paths[j] == paths[i]).find_map(|j| label(&list[j].workspace)).map(|l| (i, l))
    })
}

/// The console's full `repos` list → validated entries. `verify` holds commands that run on this machine, so it is
/// server-owned: a payload naming it is refused, and the stored one (with any unknown keys) of the entry `stored_path`
/// names is kept. An entry without `stored_path` is new.
fn build_repos(client: &Value, stored: &[RepoEntry], old: &Domains, reg: &Domains) -> EditResult<Vec<RepoEntry>> {
    let list = client.as_array().ok_or_else(|| invalid("repos 必须是数组", "repos"))?;
    let mut out: Vec<RepoEntry> = vec![];
    for (i, item) in list.iter().enumerate() {
        let f = format!("repos[{i}]");
        let o = item.as_object().ok_or_else(|| invalid("每个仓库必须是对象", &f))?;
        if o.contains_key("verify") { return Err(invalid("verify 含有会在本机执行的验证命令，不能通过控制台修改；请直接编辑 config/repos.json", format!("{f}.verify"))); }
        let text = |k: &str| match &item[k] {
            Value::Null => Ok(String::new()),
            Value::String(v) => Ok(v.trim().to_string()),
            _ => Err(invalid(format!("{k} 必须是字符串"), format!("{f}.{k}"))),
        };
        let workspace = match text("workspace")? {
            w if w.is_empty() => reg.default_domain().id.clone(),
            w => match (reg.resolve(&w), old.resolve(&w)) {
                (Some(id), _) => id,
                (None, Some(id)) => return Err(EditError::new("in_use", format!("工作区「{id}」仍登记着本地仓库，不能删除；请先把仓库移到其他工作区或移除"), Some(format!("{f}.workspace")))),
                _ => return Err(invalid(format!("工作区「{w}」不存在"), format!("{f}.workspace"))),
            },
        };
        let path = text("path")?;
        if path.is_empty() { return Err(invalid("仓库路径不能为空", format!("{f}.path"))); }
        if !util::expand(&path).has_root() { return Err(invalid(format!("仓库路径「{path}」必须是绝对路径或以 ~/ 开头"), format!("{f}.path"))); }
        let edit_mode = Some(text("edit_mode")?).filter(|m| !m.is_empty());
        if let Some(m) = edit_mode.as_deref().filter(|m| !projects::EDIT_MODES.contains(m)) {
            return Err(invalid(format!("edit_mode「{m}」无效：只能是 {}", projects::EDIT_MODES.join(" / ")), format!("{f}.edit_mode")));
        }
        if !item["keywords"].is_null() && !field_type(&item["keywords"], "string_list") { return Err(invalid("keywords 必须是字符串数组", format!("{f}.keywords"))); }
        let keywords = item["keywords"].as_array().into_iter().flatten().map(|k| s(k).trim().to_string()).filter(|k| !k.is_empty()).collect();
        out.push(RepoEntry { workspace, name: text("name")?, path, keywords, cnb_repo: Some(text("cnb_repo")?).filter(|c| !c.is_empty()), edit_mode, ..Default::default() });
    }
    // `stored_path` claims its stored entry: the one of the same workspace first, then (moved entries) any left over.
    let mut claim: Vec<Option<usize>> = vec![None; out.len()];
    for same_ws in [true, false] {
        for (i, e) in out.iter().enumerate() {
            let Some(sp) = list[i]["stored_path"].as_str().filter(|_| claim[i].is_none()) else { continue };
            claim[i] = stored.iter().enumerate().position(|(j, p)| p.path == sp.trim() && !claim.contains(&Some(j)) && (!same_ws || p.workspace == e.workspace));
        }
    }
    for (i, e) in out.iter_mut().enumerate() {
        if list[i]["stored_path"].is_null() { continue; }
        let Some(p) = claim[i].map(|j| &stored[j]) else {
            return Err(invalid("stored_path 不是已登记仓库的路径（或被多个条目重复引用），请刷新后重试", format!("repos[{i}].stored_path")));
        };
        (e.verify, e.extra) = (p.verify.clone(), p.extra.clone());
        // The console shows the directory name of an unnamed entry; echoing it back does not name the entry.
        if p.name.is_empty() && e.name == projects::repo_name("", &e.path) { e.name.clear(); }
    }
    let mut seen = HashSet::new();
    for (i, e) in out.iter().enumerate() {
        if !seen.insert((&e.workspace, projects::canonical_path(&e.path))) {
            return Err(invalid(format!("仓库路径「{}」在同一工作区里重复登记", e.path), format!("repos[{i}].path")));
        }
    }
    if let Some((i, other)) = strict_clash(&out, reg) {
        return Err(invalid(format!("仓库路径「{}」已登记在严格隔离工作区「{other}」，不能再登记到另一个严格隔离工作区", out[i].path), format!("repos[{i}].path")));
    }
    Ok(out)
}

/// The console's full `wechat_routing` list → a buckets.json document built on the stored raw `old` one: entries keep
/// their `bucket` name (new ones get a unique name from the workspace label), buckets are stably sorted by workspace
/// (registry order; list order is kept within a workspace — the same invariant every buckets.json write keeps),
/// unchanged entries keep their stored object verbatim and other keys (`ignore_chats`, …) stay. An unchanged list
/// returns `old` as stored (never re-sorted, so an echo never changes classification). Also returns the bucket names
/// in the submitted order.
fn build_routing(client: &Value, old: &Value, reg: &Domains) -> EditResult<(Value, Vec<String>)> {
    let list = client.as_array().ok_or_else(|| invalid("wechat_routing 必须是数组", "wechat_routing"))?;
    let old_buckets = old["buckets"].as_object().cloned().unwrap_or_default();
    let old_raw = |name: &str| old_buckets.iter().find(|(k, _)| k.trim() == name).map(|(_, v)| v.clone());
    let (mut names, mut wss, mut defaults) = (vec![], vec![], vec![]);
    for (i, e) in list.iter().enumerate() {
        let f = format!("wechat_routing[{i}]");
        let o = e.as_object().ok_or_else(|| invalid("每条微信路由规则必须是对象", &f))?;
        let ws = match e.get("workspace") {
            None | Some(Value::Null) => reg.default_domain().id.clone(),
            Some(Value::String(w)) if w.trim().is_empty() => reg.default_domain().id.clone(),
            Some(Value::String(w)) => reg.resolve(w).ok_or_else(|| invalid(format!("工作区「{w}」不存在"), format!("{f}.workspace")))?,
            Some(_) => return Err(invalid("workspace 必须是字符串", format!("{f}.workspace"))),
        };
        let name = match e.get("bucket") {
            None | Some(Value::Null) => None,
            Some(Value::String(b)) => Some(b.trim().to_string()).filter(|b| !b.is_empty()),
            Some(_) => return Err(invalid("bucket 必须是字符串", format!("{f}.bucket"))),
        };
        if let Some(n) = &name && names.iter().flatten().any(|x: &String| x == n) { return Err(invalid(format!("规则名称「{n}」重复"), format!("{f}.bucket"))); }
        if o.get("is_default").is_some_and(|v| !v.is_boolean() && !v.is_null()) { return Err(invalid("is_default 必须是 true 或 false", format!("{f}.is_default"))); }
        if e["is_default"] == true { defaults.push(i); }
        names.push(name);
        wss.push(ws);
    }
    if defaults.len() > 1 { return Err(invalid("只能有一条规则接收未命中的会话（is_default）", format!("wechat_routing[{}].is_default", defaults[1]))); }
    let mut taken: HashSet<String> = names.iter().flatten().cloned().chain(old_buckets.keys().map(|k| k.trim().to_string())).collect();
    let names: Vec<String> = names.into_iter().zip(&wss).map(|(n, ws)| n.unwrap_or_else(|| {
        let d = reg.domains.iter().find(|d| d.id == *ws).unwrap();
        let base = Some(d.label.trim()).filter(|l| !l.is_empty()).unwrap_or(&d.id).to_string();
        let name = std::iter::once(base.clone()).chain((2..).map(|k| format!("{base} {k}"))).find(|c| !taken.contains(c)).unwrap();
        taken.insert(name.clone());
        name
    })).collect();
    let mut cand = Map::new();
    for (i, e) in list.iter().enumerate() {
        let spelling = old_raw(&names[i]).map(|b| s(&b["domain"]).trim().to_string())
            .filter(|sp| !sp.is_empty() && rules::resolve_domain(reg, sp).as_ref() == Some(&wss[i])).unwrap_or_else(|| wss[i].clone());
        let mut b = json!({"domain": spelling, "chat_keywords": e["chat_keywords"], "content_keywords": e["content_keywords"]});
        if !e["scoped_rules"].is_null() { b["scoped_rules"] = e["scoped_rules"].clone(); }
        cand.insert(names[i].clone(), b);
    }
    let norm = rules::normalize_fields(&json!({"buckets": cand}), reg, true, false).map_err(|(m, f)| {
        let hit = names.iter().enumerate().filter(|(_, n)| f == **n || f.starts_with(&format!("{n}."))).max_by_key(|(_, n)| n.len());
        invalid(m, hit.map_or_else(|| "wechat_routing".into(), |(i, n)| prefixed(&format!("wechat_routing[{i}]"), f[n.len()..].trim_start_matches('.'))))
    })?;
    let view: Vec<Value> = names.iter().zip(&wss).enumerate().map(|(i, (n, ws))| {
        let b = &norm["buckets"][n];
        json!({"bucket": n, "workspace": ws, "chat_keywords": b["chat_keywords"], "content_keywords": b["content_keywords"],
               "scoped_rules": if b["scoped_rules"].is_array() { b["scoped_rules"].clone() } else { json!([]) }, "is_default": defaults.first() == Some(&i)})
    }).collect();
    let current = routing_view(old, reg);
    let strip = |v: &[Value]| v.iter().map(|e| { let mut e = e.clone(); e.as_object_mut().unwrap().remove("is_default"); e }).collect::<Vec<_>>();
    if strip(&view) == strip(current.as_array().unwrap()) && (defaults.is_empty() || view == *current.as_array().unwrap()) {
        return Ok((old.clone(), bucket_order(old)));
    }
    let mut buckets = Map::new();
    for n in &names {
        let nb = &norm["buckets"][n];
        let reuse = old_raw(n).filter(|ob| rules::normalize_fields(&json!({"buckets": {n: ob}}), reg, false, false).is_ok_and(|d| d["buckets"][n] == *nb));
        buckets.insert(n.clone(), reuse.unwrap_or_else(|| nb.clone()));
    }
    let preferred = defaults.first().map_or_else(|| crate::config::default_bucket_name(old), |&i| names[i].clone());
    let default = rules::pick_default(&mut buckets, reg, &preferred);
    let mut out = if old.is_object() { old.clone() } else { json!({}) };
    out["default_bucket"] = json!(default);
    out["buckets"] = Value::Object(buckets);
    rules::normalize_fields(&out, reg, true, false).map_err(|(m, f)| invalid(format!("现有 buckets.json 无效：{m}"), prefixed("buckets", &f)))?;
    Ok((rules::sort_by_domain(&out, reg), names))
}

fn bucket_order(doc: &Value) -> Vec<String> { doc["buckets"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default() }

/// `true` when `saved` orders the buckets both documents share differently from `intended` (the submitted or stored
/// order): the domain-order sort changed which workspace wins for a chat several rules match.
fn reordered(intended: &[String], saved: &Value) -> bool {
    let saved = bucket_order(saved);
    let a: Vec<_> = intended.iter().filter(|n| saved.contains(n)).collect();
    let b: Vec<_> = saved.iter().filter(|n| intended.contains(n)).collect();
    a != b
}

/// One snapshot path moved aside by a connection save (undone in reverse when the save fails).
struct Moved { from: PathBuf, to: PathBuf }
fn undo_moves(moved: &[Moved]) { for m in moved.iter().rev() { let _ = std::fs::rename(&m.to, &m.from); } }

/// Collectors of connections that were deleted or changed workspace / primary whose source key is gone after the
/// save: their snapshot directories are archived and their sync state is stale.
fn stale_collectors(old: (&[Connection], &Domains), new: (&[Connection], &Domains)) -> Vec<sources::Collector> {
    let (Ok(old_cols), Ok(new_cols)) = (sources::collectors(old.0, old.1, ""), sources::collectors(new.0, new.1, "")) else { return vec![] };
    let changed: HashSet<&str> = old.0.iter().filter(|c| !new.0.iter().any(|n| n.id == c.id && n.workspace == c.workspace && n.primary == c.primary)).map(|c| c.id.as_str()).collect();
    let live: HashSet<&str> = new_cols.iter().map(|c| c.source_key.as_str()).collect();
    old_cols.into_iter().filter(|c| changed.contains(c.connection.as_str()) && !live.contains(c.source_key.as_str())).collect()
}

/// Moves the snapshot directories of `stale` collectors (see [`stale_collectors`]) to
/// `state/archived-snapshots/<stamp>/<old source_key>/`, so their data is never left readable in the old workspace.
/// A primary's directory keeps the sub-directories of extra connections (`<inbox>/<kind>/<id>`). The caller holds
/// `sync.lock`.
fn archive_snapshots(root: &Path, stale: &[sources::Collector], conns: (&[Connection], &[Connection]), stamp: &str) -> EditResult<Vec<Moved>> {
    let mut moved = vec![];
    let res = (|| -> std::io::Result<()> {
        for col in stale {
            let src = root.join(col.out_rel());
            if !src.is_dir() { continue; }
            let base = root.join("state/archived-snapshots").join(stamp).join(&col.source_key);
            let dest = std::iter::once(base.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", base.display())))).find(|p| !p.exists()).unwrap();
            let extras: HashSet<&str> = if col.primary && col.account.is_none() {
                conns.0.iter().chain(conns.1).filter(|c| !c.primary && c.workspace == col.domain && c.kind == col.kind).map(|c| c.id.as_str()).collect()
            } else { HashSet::new() };
            let keep: Vec<_> = std::fs::read_dir(&src)?.filter_map(|e| e.ok()).filter(|e| e.path().is_dir() && extras.contains(e.file_name().to_string_lossy().as_ref())).collect();
            if keep.is_empty() {
                std::fs::create_dir_all(dest.parent().unwrap())?;
                std::fs::rename(&src, &dest)?;
                moved.push(Moved { from: src, to: dest });
                continue;
            }
            std::fs::create_dir_all(&dest)?;
            for e in std::fs::read_dir(&src)?.filter_map(|e| e.ok()) {
                if extras.contains(e.file_name().to_string_lossy().as_ref()) && e.path().is_dir() { continue; }
                let to = dest.join(e.file_name());
                std::fs::rename(e.path(), &to)?;
                moved.push(Moved { from: e.path(), to });
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => Ok(moved),
        Err(e) => {
            undo_moves(&moved);
            Err(EditError::new("write_failed", format!("归档旧快照目录失败（{e}），未保存任何修改"), None))
        }
    }
}

const SYNC_STATE_SECTIONS: [&str; 3] = ["sources", "cursors", "daily_increments"];

/// Whether the sync status document holds an entry for any of `keys` (source keys).
fn stale_sync_keys(status: &Value, keys: &[&str]) -> bool {
    SYNC_STATE_SECTIONS.iter().any(|sec| status[*sec].as_object().is_some_and(|o| keys.iter().any(|k| o.contains_key(*k))))
}

/// Drops the entries of `keys` from `state/sync_status.json`'s per-source sections (the caller holds sync.lock).
fn prune_sync_status(path: &Path, keys: &[&str]) -> Result<()> {
    let Some(mut status) = util::read_json_opt(path)? else { return Ok(()) };
    for sec in SYNC_STATE_SECTIONS {
        if let Some(o) = status.get_mut(sec).and_then(Value::as_object_mut) { for k in keys { o.shift_remove(*k); } }
    }
    util::write_json(path, &status)
}

/// Refuses removing a workspace that any store still references ([`crate::domain_merge::references`]): deleting would
/// strand that data, merging moves it. Runs only when a save removes workspaces (it walks the data root).
fn check_unreferenced(root: &Path, removed: &[&crate::config::Domain], old: &Domains) -> EditResult<()> {
    for d in removed {
        // The scan plans a merge into another existing space (which one does not matter for finding references; the
        // only space is probed against a stand-in).
        let into = std::iter::once(old.default_domain()).chain(&old.domains)
            .find(|o| o.id != d.id && !removed.iter().any(|r| r.id == o.id))
            .or_else(|| old.domains.iter().find(|o| o.id != d.id)).unwrap_or(d);
        let refs = crate::domain_merge::references(root, &d.id, &into.id)
            .map_err(|e| EditError::new("invalid", format!("无法检查工作区「{}」是否仍被引用（{}），未删除", d.id, e.message), Some("domains".into())))?;
        if !refs.is_empty() {
            return Err(EditError::new("in_use", format!("工作区「{}」仍被以下数据引用，不能删除（删除不会迁移它们）：{}。请改用「合并到默认空间」把它整体并入另一个空间。", d.id, refs.join("；")), Some("domains".into())));
        }
    }
    Ok(())
}

fn build_wechat(root: &Path, client: &Value, base: &Value) -> EditResult<Value> {
    let client = client.as_object().ok_or_else(|| invalid("wechat 必须是对象", "wechat"))?;
    let mut out = obj(base);
    for (k, v) in client {
        if v.is_null() { out.as_object_mut().unwrap().remove(k); }
        else if k == "wxvault3" || k == "plugin" {
            let patch = v.as_object().ok_or_else(|| invalid(format!("{k} 必须是对象"), format!("wechat.{k}")))?;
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
            if key == "plugin.options" && !plugin::valid_options(value) { return Err(invalid(crate::i18n::t(root, "plugin.bad_options", &[]), "wechat.plugin.options")); }
            let ok = match typ.as_str() {
                "int" => value.as_i64().is_some_and(|n| n > 0),
                "enum" => fd["options"].as_array().unwrap().iter().any(|o| o["value"] != "" && o["value"] == *value),
                _ => field_type(value, &typ),
            };
            if !ok { return Err(invalid(format!("微信「{}」格式无效", s(&fd["label"])), format!("wechat.{key}"))); }
            let range = match key.as_str() { "plugin.lookback_hours_initial" => Some(plugin::LOOKBACK_HOURS), "plugin.max_messages_per_sync" => Some(plugin::MAX_MESSAGES), _ => None };
            if let Some((min, max)) = range && !value.as_i64().is_some_and(|n| (min..=max).contains(&n)) {
                return Err(invalid(crate::i18n::t(root, "plugin.range", &[("label", &s(&fd["label"])), ("min", &min.to_string()), ("max", &max.to_string())]), format!("wechat.{key}")));
            }
        }
    }
    if plugin::enabled(&out) && out["wxvault3"]["enabled"] == true { return Err(invalid(crate::i18n::t(root, "plugin.both_enabled", &[]), "wechat.plugin.enabled")); }
    // Only when this save switches it on: other settings stay editable if the program went missing.
    if client.get("plugin").is_some_and(|p| p["enabled"] == true) && !plugin::is_installed(root) { return Err(invalid(crate::i18n::t(root, "plugin.not_installed", &[]), "wechat.plugin.enabled")); }
    Ok(out)
}

/// Writes every file of `plan` (each backed up first); any failure — reading, backing up or writing a file — restores
/// the files already written, so a save is all or nothing.
fn write_plan_with_rollback(root: &Path, plan: Vec<(&str, PathBuf, Vec<u8>)>) -> EditResult<()> {
    let mut written: Vec<(PathBuf, Vec<u8>)> = vec![];
    let fail = |written: &[(PathBuf, Vec<u8>)], path: &Path, err: String| {
        let rb_fail = written.iter().rev().fold(false, |acc, (p, old)| acc | if old.is_empty() {
            std::fs::remove_file(p).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).is_err()
        } else { util::atomic_write(p, old).is_err() });
        let tail = if rb_fail { "回滚未完成，请从 state/backups 恢复" } else { "已回滚" };
        EditError::new("write_failed", format!("写入 {} 失败（{err}），{tail}", path.file_name().unwrap_or_default().to_string_lossy()), None)
    };
    for (name, path, data) in plan {
        let prev = match util::read(&path) { Ok(p) => p, Err(err) => return Err(fail(&written, &path, err)) };
        let res = (|| -> Result<()> { if !prev.is_empty() { util::backup(root, name, &prev)?; } util::atomic_write(&path, &data) })();
        written.push((path.clone(), prev));
        if let Err(err) = res { return Err(fail(&written, &path, err)); }
    }
    Ok(())
}

/// How long a save that archives snapshots waits for a running sync before refusing.
const SYNC_LOCK_WAIT: f64 = if cfg!(test) { 0.2 } else { 5.0 };

pub fn save(root: &Path, payload: &Value) -> Result<(u16, Value)> {
    // Lock order everywhere: config.lock, then buckets.lock, then — only for a save that archives snapshots or prunes
    // sync state — state/locks/sync.lock with a bounded wait (`SYNC_LOCK_WAIT`). zeno-sync holds sync.lock without
    // ever taking config.lock or buckets.lock, so this cannot deadlock; contention ends in a retryable 409 `in_use`.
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
    let has = |k: &str| !payload[k].is_null();
    if has("sources") { return Err(invalid("sources 字段已移除：请用 connections 提交完整的连接列表", "sources")); }
    if has("buckets") { return Err(invalid("buckets 字段已移除：请用 wechat_routing 提交完整的微信分流规则列表", "buckets")); }
    let (hd, hw, hp, hc, hr, hg) = (has("domains"), has("wechat"), has("policy"), has("connections"), has("wechat_routing"), has("repos"));
    if !(hd || hw || hp || hc || hr || hg) { return Err("请至少提供 domains、connections、wechat、wechat_routing、policy 或 repos 之一".to_string().into()); }
    if !payload["expected_versions"].is_object() { return Err(invalid("expected_versions 必填（取自 GET /api/config 的 versions）", "expected_versions")); }
    let ((dk, db), (sk, sb)) = (effective(root, "domains")?, effective(root, "sources")?);
    let sdoc = document(&sb, "config/sources.json")?;
    // A file still in the old `domains` layout is never edited (it would read as "no connections" and be wiped).
    sources::reject_legacy(&sdoc, "config/sources.json", crate::runtime::locale(root)).map_err(|e| invalid(e, "sources"))?;
    let (policy_file_path, bucket_path, repos_path) = (policy_file(root, &sdoc["wechat"]["wxvault3"]), rules::path(root), root.join(projects::REPOS_FILE));
    let (bucket_bytes, policy_bytes, repos_bytes) = (util::read(&bucket_path)?, util::read(&policy_file_path)?, util::read(&repos_path)?);
    let cur = json!({"domains": ver(&db), "sources": ver(&sb), "buckets": ver(&bucket_bytes), "policy": ver(&policy_bytes), "repos": ver(&repos_bytes)});
    let policy_name = policy_file_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for (sec, present, file) in [("domains", hd, "domains.json"), ("sources", hw || hc, "sources.json"), ("buckets", hr, "buckets.json"), ("policy", hp, policy_name.as_str()), ("repos", hg, "repos.json")] {
        if present {
            let exp = payload["expected_versions"][sec].as_str().ok_or_else(|| invalid(format!("expected_versions.{sec} 必填（取自 GET /api/config 的 versions）"), format!("expected_versions.{sec}")))?;
            if cur[sec] != exp { return Err(EditError::new("conflict", format!("{file} 已被其他人或进程修改，请刷新后重新编辑"), None)); }
        }
    }
    let ddoc = document(&db, "config/domains.json")?;
    let old = Domains::parse(&ddoc)?;
    let new = if hd { validate_domains(&payload["domains"], &old)? } else { Domains::parse(&json!({"domains": old.domains}))? };
    let changed = hd && json!(old.domains) != json!(new.domains);
    let removed: Vec<_> = old.domains.iter().filter(|d| !new.domains.iter().any(|n| n.id == d.id)).collect();
    let added: Vec<_> = new.domains.iter().filter(|d| !old.domains.iter().any(|o| o.id == d.id)).collect();
    // A space that becomes strict (or a new strict one) must not share or nest an Obsidian vault with another space:
    // the rule a notes.json save enforces, rechecked against the stored notes config.
    let strict = crate::config::Isolation::Strict;
    if let Some(i) = new.domains.iter().position(|d| d.isolation == strict && !old.domains.iter().any(|o| o.id == d.id && o.isolation == strict)) {
        crate::notes::config::check_strict_vaults(&new, &crate::notes::config::load(root)).map_err(|e| invalid(e, format!("domains[{i}]")))?;
    }
    let locale = crate::runtime::locale(root);
    let stored = load_conns(&sdoc, &old);
    // An unreadable file shows as `connections: []` in the console: saving the client's list would wipe it.
    if hc && let Err(e) = &stored {
        return Err(invalid(crate::prompts::tr(locale, "sources.err.unreadable_save", &[("error", e)]), "sources"));
    }
    if hd {
        // A new workspace spelling equal to a connection id that stays (the submitted list's explicit ids, else the
        // stored ones) would shadow that connection in `zeno-sync --only`. Spellings the domain already had are left to
        // the connection checks.
        let ids: Vec<String> = if hc {
            payload["connections"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).map(|i| i.trim().to_string()).collect()
        } else { stored.as_ref().map(|c| c.iter().map(|c| c.id.clone()).collect()).unwrap_or_default() };
        for (i, d) in new.domains.iter().enumerate() {
            for sp in sources::spellings(d) {
                let key = sp.trim().to_lowercase();
                if old.resolve(&key).as_deref() == Some(d.id.as_str()) || !ids.contains(&key) { continue; }
                return Err(invalid(format!("工作区「{}」的写法「{sp}」与连接 id「{key}」相同，`zeno-sync --only {key}` 将无法单独同步该连接；请换一个写法，或先给该连接改名", d.id), format!("domains[{i}]")));
            }
        }
    }
    // `stored` is readable whenever `hc` (refused above otherwise).
    let new_conns = if hc { Some(build_connections(&payload["connections"], stored.as_deref().unwrap_or_default(), &new, locale)?) } else { None };
    let conns_changed = new_conns.as_ref().is_some_and(|n| stored.as_ref().map_or(true, |s| conn_norm(s) != conn_norm(n)));
    let stored_repos = projects::load_repos(root, &old);
    let new_repos = match &stored_repos {
        _ if !hg => None,
        Err(e) => return Err(invalid(crate::prompts::tr(locale, "repos.err.unreadable_save", &[("error", e)]), "repos")),
        Ok(list) => Some(build_repos(&payload["repos"], list, &old, &new)?),
    };
    let repo_json = |list: &[RepoEntry]| Value::Array(list.iter().map(projects::entry_json).collect());
    let repos_changed = new_repos.as_ref().is_some_and(|n| stored_repos.as_ref().map_or(true, |o| !same_json(&repo_json(o), &repo_json(n))));
    // Making a space strict must not give a repository two strict owners either.
    if new_repos.is_none() && changed && let Ok(list) = &stored_repos && let (None, Some((i, other))) = (strict_clash(list, &old), strict_clash(list, &new)) {
        let at = new.domains.iter().position(|d| d.id == list[i].workspace).unwrap_or(0);
        return Err(invalid(format!("本地仓库「{}」同时登记在严格隔离工作区「{other}」，两个严格隔离工作区不能共用同一个仓库；请先移除其中一处登记", projects::repo_name(&list[i].name, &list[i].path)), format!("domains[{at}]")));
    }
    let wechat = if hw { Some(build_wechat(root, &payload["wechat"], &sdoc["wechat"])?) } else { None };
    let old_buckets = if bucket_bytes.is_empty() { json!({}) } else { document(&bucket_bytes, "inbox/wechat/buckets.json")? };
    let old_default = s(&old_buckets["default_bucket"]).trim().to_string();
    // The order the caller meant (submitted list, else the stored file); saves sort by domain order.
    let mut intended = bucket_order(&old_buckets);
    let submitted = if hr {
        let (doc, names) = build_routing(&payload["wechat_routing"], &old_buckets, &new)?;
        intended = names;
        Some(doc)
    } else { None };
    let policy = if hp { Some(merge_policy(&document(&policy_bytes, &policy_name)?, &payload["policy"]).map_err(|(m, k)| invalid(m, prefixed("policy", &k)))?) } else { None };

    // Reference counts (todos, routing, events, recent messages, spellings in use) only matter when a workspace or one
    // of its spellings goes away; every other save skips them (they query the message store under both locks).
    let drops_spelling = new.domains.iter().any(|d| old.domains.iter().find(|o| o.id == d.id).is_some_and(|prev| {
        let kept: HashSet<_> = sources::spellings(d).iter().map(|s| s.to_lowercase()).collect();
        sources::spellings(prev).iter().any(|sp| !kept.contains(&sp.to_lowercase()))
    }));
    let (usage, places) = if removed.is_empty() && !drops_spelling { (IndexMap::new(), Places::new()) } else { usage_with(root, &old, submitted.as_ref())? };
    for d in &removed {
        let src_use = match &new_conns {
            Some(conns) => conns.iter().any(|c| c.workspace == d.id),
            None => sk == "file" && stored.as_ref().map_or_else(
                |_| sources::workspace_keys(&sdoc).iter().any(|k| old.resolve(k).as_deref() == Some(d.id.as_str())),
                |c| c.iter().any(|c| c.workspace == d.id)),
        };
        // Judged on what the save leaves behind ([`build_repos`] refuses a submitted entry that still names `d`).
        if new_repos.is_none() && stored_repos.as_ref().map_err(|e| invalid(format!("无法检查工作区「{}」是否仍登记着本地仓库（{e}），未删除", d.id), "domains"))?.iter().any(|r| r.workspace == d.id) {
            return Err(EditError::new("in_use", format!("工作区「{}」仍登记着本地仓库（repos.json），不能删除。请先把这些仓库移到其他工作区或移除，或改用「合并到默认空间」把它整体并入另一个空间。", d.id), Some("domains".into())));
        }
        if usage[&d.id].in_use() || src_use {
            return Err(EditError::new("in_use", format!("域「{}」仍在使用中（待办、微信分流规则、数据源连接或近期消息），不能删除。请先清空/迁移这些引用后再删除，或改用「合并到默认空间」把它整体并入另一个空间；文件不会被自动删除。", d.id), Some("domains".into())));
        }
    }
    for (i, d) in new.domains.iter().enumerate() {
        let Some(prev) = old.domains.iter().find(|o| o.id == d.id) else { continue };
        let kept: HashSet<_> = sources::spellings(d).iter().map(|s| s.to_lowercase()).collect();
        for sp in sources::spellings(prev) {
            if kept.contains(&sp.to_lowercase()) { continue; }
            let mut locs: BTreeSet<String> = places.get(&d.id).into_iter().flat_map(|m| m.iter())
                .filter(|(k, _)| k.to_lowercase() == sp.to_lowercase()).flat_map(|(_, v)| v.iter().cloned()).collect();
            if hc && conns_changed { locs.remove("sources.json"); }
            if repos_changed { locs.remove("repos.json"); }
            if !locs.is_empty() {
                return Err(EditError::new("in_use", format!("域「{}」的写法「{sp}」仍被 {} 使用，不能移除或改名。如需改名，请把「{sp}」加入 aliases 保留。", d.id, locs.into_iter().collect::<Vec<_>>().join("、")), Some(format!("domains[{i}]"))));
            }
        }
    }
    let new_buckets = match submitted {
        Some(doc) => Some(doc),
        None if changed && !bucket_bytes.is_empty() => {
            let doc = rules::normalize_fields(&old_buckets, &new, true, false)
                .map_err(|(m, f)| invalid(format!("现有 buckets.json 无效，请先修复微信分流规则：{m}"), prefixed("buckets", &f)))?;
            Some(rules::arrange(&doc, &new, &old_default))
        }
        None => None,
    };
    let default_bucket_note = new_buckets.as_ref().map(|b| s(&b["default_bucket"])).filter(|d| *d != old_default).map(|d| {
        if old_default.is_empty() { format!("未命中会话改由微信分流规则「{d}」接收") } else { format!("接收未命中会话的微信分流规则将从「{old_default}」改为「{d}」") }
    });
    let (old_def, new_def) = (&old.default_domain().id, &new.default_domain().id);
    if old_def != new_def && payload["confirm_default_change"] != true {
        let mut note = default_bucket_note.as_ref().map(|n| format!("；{n}")).unwrap_or_default();
        // The new default space's own memory becomes the general memory layer: the next server start merges its old
        // own memory file into it (backed up) instead of reading both.
        if crate::memory::pool_domain(&new).as_deref() == Some(new_def.as_str()) && crate::memory::pool_legacy_exists(root, new_def) {
            let file = crate::memory::domain_memory_rels(new_def).into_iter().next().unwrap_or_default();
            note.push_str(&format!("；「{new_def}」现有的专属记忆（{file}）将成为通用个人记忆，下次启动时自动并入（原文件先备份，切回默认域不会还原）"));
        }
        return Err(EditError::new("confirm_required", format!("默认域将从「{old_def}」改为「{new_def}」：之后未标注域的消息和手动记录都会归入「{new_def}」{note}。确认无误请勾选确认后再保存。"), Some("domains".into())));
    }
    let mut new_sdoc = sdoc.clone();
    if let Some(conns) = new_conns.as_ref().filter(|_| conns_changed) {
        new_sdoc = sources::to_doc(conns, sdoc.get("wechat"), sdoc.as_object().unwrap());
    }
    if let Some(wechat) = wechat && (wechat.as_object().is_some_and(|o| !o.is_empty()) || new_sdoc.get("wechat").is_some()) {
        new_sdoc["wechat"] = wechat;
    }
    if hw && let Some(v) = new_sdoc.get_mut("wechat").and_then(|w| w.get_mut("wxvault3")).and_then(Value::as_object_mut) {
        v.remove("redaction_mode");
    }
    if hp && policy_file(root, &new_sdoc["wechat"]["wxvault3"]) != policy_file_path {
        return Err(invalid("不能在同一次保存中既修改 wxvault3 策略文件路径（config_file）又修改隐私策略，请分两次保存", "wechat.wxvault3.config_file"));
    }
    if hw || hc || sk == "file" {
        sources::parse(&new_sdoc, &new, "sources.json").map_err(|e| invalid(format!("采集器配置无效：{e}"), "sources"))?;
    }
    let mut plan: Vec<(&str, PathBuf, Vec<u8>)> = vec![];
    // A builtin root keeps running without domains.json until its registry actually changes (sources-only saves
    // leave it absent).
    if changed {
        let mut doc = ddoc;
        doc.as_object_mut().unwrap().remove("domains");
        doc["domains"] = json!(new.domains);
        plan.push(("domains", root.join("config/domains.json"), json_bytes(&doc)));
    }
    let mut push_diff = |name: &'static str, path: PathBuf, doc: &Value, prev: &[u8]| {
        let bytes = json_bytes(doc);
        // An empty document over a missing file is a no-op too (empty lists on a zero-config root create nothing).
        let same = bytes == prev || (prev.is_empty() && doc.as_object().is_some_and(Map::is_empty))
            || (!prev.is_empty() && serde_json::from_slice::<Value>(prev).is_ok_and(|p| same_json(&p, doc)));
        if !same { plan.push((name, path, bytes)); }
    };
    if hw || hc {
        let path = root.join("config/sources.json");
        let prev = util::read(&path)?;
        push_diff("sources", path, &new_sdoc, &prev);
    }
    // Also when the stored file (written by an older version) was not in domain order: the console sends its list
    // already sorted, so the rewrite changes the stored match order even though it matches the submitted one.
    let stored_unsorted = bucket_order(&rules::sort_by_domain(&old_buckets, &new)) != bucket_order(&old_buckets);
    let routing_sorted = new_buckets.as_ref().is_some_and(|doc| reordered(&intended, doc) || (stored_unsorted && reordered(&bucket_order(&old_buckets), doc)));
    if let Some(doc) = &new_buckets { push_diff("buckets", bucket_path, doc, &bucket_bytes); }
    if let Some(doc) = &policy { push_diff("wxvault3", policy_file_path, doc, &policy_bytes); }
    if let Some(list) = new_repos.as_ref().filter(|_| repos_changed) {
        let doc = projects::repos_doc(list, &document(&repos_bytes, "config/repos.json")?);
        plan.push(("repos", repos_path, json_bytes(&doc)));
    }
    let routing_sorted = routing_sorted && plan.iter().any(|(n, _, _)| *n == "buckets");
    plan.sort_by_key(|(name, _, _)| usize::from(if removed.is_empty() { *name != "domains" } else { *name == "domains" }));
    let old_conns = stored.unwrap_or_default();
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let stale = match &new_conns {
        Some(conns) if hc && conns_changed && plan.iter().any(|(n, _, _)| *n == "sources") => stale_collectors((&old_conns, &old), (conns, &new)),
        _ => vec![],
    };
    // Sync state (`state/sync_status.json` results, cursors, daily counts) of deleted connections is pruned. A moved
    // connection keeps its old entries, so moving it back resumes its cursor.
    let gone: Vec<&str> = stale.iter().filter(|c| new_conns.as_ref().is_some_and(|n| !n.iter().any(|n| n.id == c.connection))).map(|c| c.source_key.as_str()).collect();
    let status_path = root.join("state/sync_status.json");
    let prune = !gone.is_empty() && util::read_json_opt(&status_path).ok().flatten().is_some_and(|st| stale_sync_keys(&st, &gone));
    // Moving snapshot directories or rewriting the sync status under a running sync would race its writes: wait
    // briefly for it, else refuse.
    let _sync = if prune || stale.iter().any(|c| root.join(c.out_rel()).is_dir()) {
        match Lock::wait(&root.join("state/locks/sync.lock"), SYNC_LOCK_WAIT)? {
            Some(l) => Some(l),
            None => return Err(EditError::new("in_use", "数据源同步正在进行，请稍后再保存", None)),
        }
    } else { None };
    let moved = match &new_conns {
        Some(conns) if !stale.is_empty() => archive_snapshots(root, &stale, (&old_conns, conns), &stamp)?,
        _ => vec![],
    };
    // Every other store that names a removed workspace (notes, memory, coding-loop config, cards and
    // other state, …; the merge's list of stores, minus repos.json judged above). Checked after the snapshots of its deleted connections moved aside.
    if let Err(e) = check_unreferenced(root, &removed, &old) {
        undo_moves(&moved);
        return Err(e);
    }
    // What the files hold once the plan is written (the response falls back to these when a re-read fails).
    let planned = |name: &str, cur: &[u8]| plan.iter().find(|(n, _, _)| *n == name).map_or_else(|| ver(cur), |(_, _, b)| ver(b));
    let planned_versions = json!({"domains": planned("domains", &db), "sources": planned("sources", &sb), "buckets": planned("buckets", &bucket_bytes), "policy": planned("wxvault3", &policy_bytes), "repos": planned("repos", &repos_bytes)});
    if let Err(e) = write_plan_with_rollback(root, plan) {
        undo_moves(&moved);
        return Err(e);
    }

    // Committed: from here on nothing fails the save (a retry would only meet a version conflict); problems are notices.
    let mut notices = vec![];
    let init_domains: Vec<_> = if dk != "file" { new.domains.iter().collect() } else { added };
    for d in init_domains {
        if let Err(e) = std::fs::create_dir_all(root.join(&d.inbox)) {
            notices.push(format!("已保存，但无法创建「{}」的收件目录 {}（{e}）：请检查该路径后手动创建", d.id, d.inbox));
        }
        let p = root.join(format!("todos/{}.md", d.id));
        if !p.exists() && let Err(e) = todos::Todos::new(root).template(&d.id).and_then(|t| util::atomic_write(&p, t.as_bytes())) {
            notices.push(format!("已保存，但无法创建待办文件 todos/{}.md（{e}）：首次添加待办时会自动创建", d.id));
        }
    }
    if changed { notices.push("已打开的 MCP / AI 会话需新开会话才能看到新的域列表".into()); }
    if let Some(note) = default_bucket_note { notices.push(format!("{note}（接收未命中会话的规则须属于默认工作区）")); }
    if routing_sorted {
        notices.push("微信分流规则已按工作区顺序重新排列（同一工作区内的顺序不变）：一个会话同时命中多个工作区的规则时，排在前面的工作区优先".into());
    }
    if !moved.is_empty() {
        notices.push(format!("已把被删除或换了工作区的连接的旧快照移到 state/archived-snapshots/{stamp}/，不再出现在原工作区"));
    }
    if prune && let Err(e) = prune_sync_status(&status_path, &gone) {
        notices.push(format!("已保存，但清理已删除连接的同步状态失败（{e}）：控制台可能仍显示它们的旧同步结果"));
    }
    let after = effective(root, "sources").and_then(|(_, b)| document(&b, "sources.json")).unwrap_or(new_sdoc);
    let after_policy = Policy::load(&policy_path(root)).map(|p| p.public()).unwrap_or_else(|_| json!({}));
    let after_buckets = rules::load(root).unwrap_or_else(|_| new_buckets.unwrap_or(old_buckets));
    let mut out = json!({
        "ok": true, "versions": versions(root).unwrap_or(planned_versions), "domains": new.domains, "wechat": sources::mask(&obj(&after["wechat"])),
        "policy": after_policy, "notices": notices,
        "wechat_routing": routing_view(&after_buckets, &new),
        "repos": repos_view(&projects::load_repos(root, &new).unwrap_or_else(|_| new_repos.or(stored_repos.ok()).unwrap_or_default())),
    });
    source_views(&mut out, &after, &new);
    Ok(out)
}

/// `POST /api/config/merge` (docs/design/phase4-merge-api.md): merges a workspace into another space. Dry run unless
/// `dry_run: false`; an apply needs `expected_versions` (from `GET /api/config`) for domains, sources and buckets.
/// `abandon: true` gives up an interrupted merge of `from` instead (its journal is kept, never resumed).
pub fn merge(root: &Path, payload: &Value) -> Result<(u16, Value)> {
    use crate::domain_merge::{self as dm, MergeArgs, MergeError, TagChoice};
    let fail = |e: MergeError| -> Result<(u16, Value)> {
        let status = match e.code { "invalid" | "confirm_required" => 400, "not_found" => 404, "conflict" | "refused" | "busy" => 409, _ => 500 };
        let mut v = json!({"ok": false, "code": e.code, "error": e.message, "versions": versions(root)?});
        if !e.reasons.is_empty() { v["reasons"] = json!(e.reasons); }
        if !e.visibility.is_empty() { v["visibility"] = json!(e.visibility); }
        Ok((status, v))
    };
    if !payload.is_object() { return fail(MergeError::new("invalid", "请求体必须是 JSON 对象")); }
    let from = s(&payload["from"]);
    if from.trim().is_empty() { return fail(MergeError::new("invalid", "from 必填")); }
    if payload["abandon"] == true {
        return match dm::abandon(root, &from) {
            Ok(a) => Ok((200, json!({"ok": true, "abandoned": a, "versions": versions(root)?}))),
            Err(e) => fail(e),
        };
    }
    let tag = match payload.get("tag") {
        None => TagChoice::Default,
        Some(Value::Null) => TagChoice::None,
        Some(Value::String(t)) => TagChoice::Label(t.clone()),
        Some(_) => return fail(MergeError::new("invalid", "tag 必须是字符串或 null")),
    };
    let args = MergeArgs { from, into: payload["into"].as_str().map(str::to_string), tag, allow_strict: payload["allow_strict"] == true };
    if payload["dry_run"] != false {
        return match dm::plan(root, &args) {
            Ok(plan) => Ok((200, json!({"ok": true, "dry_run": true, "notices": plan.notices.clone(), "plan": plan, "versions": versions(root)?}))),
            Err(e) => fail(e),
        };
    }
    let expected = payload["expected_versions"].clone();
    if !expected.is_object() { return fail(MergeError::new("invalid", "expected_versions 必填（取自 GET /api/config 的 versions）")); }
    let check = || -> std::result::Result<(), MergeError> {
        let cur = versions(root).map_err(MergeError::from)?;
        for sec in ["domains", "sources", "buckets"] {
            let exp = expected[sec].as_str().ok_or_else(|| MergeError::new("invalid", format!("expected_versions.{sec} 必填（取自 GET /api/config 的 versions）")))?;
            if cur[sec] != exp { return Err(MergeError::new("conflict", "配置已被其他人或进程修改，请刷新后重试")); }
        }
        Ok(())
    };
    match dm::apply_checked(root, &args, &check) {
        Ok(res) => Ok((200, json!({"ok": true, "dry_run": false, "notices": res.plan.notices.clone(), "result": res, "versions": versions(root)?}))),
        Err(e) => fail(e),
    }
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
        let p = json!({"expected_versions":orig["versions"],"connections":[{"kind":"feishu","workspace":"side","enabled":true,"config":{"profile":"work","private_token":"keep-me","custom":{"x":1}}}]});
        let (c, saved) = sv(r, p.clone());
        assert_eq!((c, saved["connections"][0]["config"]["private_token"].as_str()), (200, Some(MASK)), "{saved}");
        assert_eq!(sv(r, p).0, 409);
        let mut list = saved["connections"].clone();
        list[0]["enabled"] = json!(false);
        assert_eq!(sv(r, json!({"expected_versions":saved["versions"],"connections":list})).0, 200);
        let disk = util::read_json(&r.join("config/sources.json"));
        let feishu = &disk["connections"][0]["config"];
        assert_eq!((&disk["connections"][0]["id"], feishu["private_token"].as_str(), feishu["custom"]["x"].as_i64()), (&json!("nova-feishu"), Some("keep-me"), Some(1)));
        assert_eq!(std::fs::read_dir(r.join("state/backups")).unwrap().count(), 1);
    }

    #[test]
    fn mail_accounts_are_validated_as_object_list() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let acct = |id: &str| json!({"id": id, "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-x"});
        let save_mail = |accounts: Value| sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "mail", "workspace": "side", "enabled": true, "config": {"accounts": accounts}}]}));
        let (c, out) = save_mail(json!([acct("a"), acct("a")]));
        assert_eq!((c, out["field"].as_str()), (400, Some("connections[0].config.accounts[1].id")), "{out}");
        assert_eq!(save_mail(json!([acct("Bad Id")])).0, 400);
        assert_eq!(save_mail(json!("nope")).0, 400);
        let (c, out) = save_mail(json!([acct("a"), acct("b")]));
        assert_eq!(c, 200, "{out}");
        assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"][0]["config"]["accounts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn mail_account_passwords_are_never_persisted() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mut a = json!({"id": "a", "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-nova-a"});
        a["password"] = json!("hunter2-example");
        a["token"] = json!(MASK);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "mail", "workspace": "side", "enabled": true, "config": {"accounts": [a]}}]}));
        assert_eq!(c, 200, "{out}");
        let raw = std::fs::read_to_string(r.join("config/sources.json")).unwrap();
        assert!(!raw.contains("hunter2-example") && !raw.contains("password") && !raw.contains(MASK), "{raw}");
        assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"][0]["config"]["accounts"][0]["keychain_service"], "zeno-mail-nova-a");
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
    fn collector_plugin_settings_are_checked_and_merged() {
        let dir = setup();
        let r = dir.path();
        let save = |plugin: Value, vault: bool| sv(r, json!({"expected_versions": get(r).unwrap()["versions"], "wechat": {"plugin": plugin, "wxvault3": {"enabled": vault}}}));
        let refused = |plugin: Value, vault: bool, field: &str| { let (c, out) = save(plugin, vault); assert_eq!((c, out["field"].as_str()), (400, Some(field)), "{out}"); };
        refused(json!({"enabled": true}), false, "wechat.plugin.enabled");
        // Stands in for an installed package.
        util::write_json(&r.join("state/plugins/wechat-app/current.json"), &json!({"dir": "abc-1", "command": "run"})).unwrap();
        util::atomic_write(&r.join("state/plugins/wechat-app/abc-1/run"), b"x").unwrap();
        refused(json!({"enabled": true}), true, "wechat.plugin.enabled");
        let nine: Value = (0..9).map(|n| (format!("k{n}"), json!("v"))).collect::<serde_json::Map<_, _>>().into();
        for bad in [json!("--a"), json!(["a"]), nine, json!({"Account": "me"}), json!({"a_b": "me"}), json!({"account": 1}), json!({"account": null}), json!({"account": "a\nb"}), json!({"account": "x".repeat(1001)})] {
            refused(json!({"options": bad}), false, "wechat.plugin.options");
        }
        for (key, bad) in [("lookback_hours_initial", 721), ("lookback_hours_initial", 0), ("max_messages_per_sync", 2001)] { refused(json!({key: bad}), false, &format!("wechat.plugin.{key}")); }
        refused(json!("x"), false, "wechat.plugin");
        let (c, out) = save(json!({"enabled": true, "options": {"account": "me", "data-dir": "/a b"}, "max_messages_per_sync": 2000}), false);
        assert_eq!(c, 200, "{out}");
        // A later save patches single keys, `options` as a whole; the vault cannot be switched on beside it.
        let (c, out) = save(json!({"max_messages_per_sync": 50, "options": {"data-dir": "/b"}}), false);
        assert_eq!((c, &out["wechat"]["plugin"]), (200, &json!({"enabled": true, "options": {"data-dir": "/b"}, "max_messages_per_sync": 50})), "{out}");
        let (c, out) = save(json!({"options": null}), false);
        assert_eq!((c, &out["wechat"]["plugin"]), (200, &json!({"enabled": true, "max_messages_per_sync": 50})), "{out}");
        refused(json!({}), true, "wechat.plugin.enabled");
        // The program went missing: other settings can still be saved, switching on cannot.
        std::fs::remove_dir_all(r.join("state/plugins")).unwrap();
        assert_eq!(save(json!({"max_messages_per_sync": 60}), false).0, 200);
        refused(json!({"enabled": true}), false, "wechat.plugin.enabled");
        assert_eq!(save(json!({"enabled": false}), true).0, 200);
    }

    #[test]
    fn deleting_a_workspace_is_refused_while_any_store_references_it() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden", "isolation": "normal"}));
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
        assert_eq!(c, 200, "{out}");
        // What an unused workspace accumulates at runtime: the todo template and inbox (from the save), an empty memory
        // skeleton, the per-domain WeChat summary, a temporary view.
        let mem = crate::memory::domain_memory_rels("garden")[0].clone();
        util::atomic_write(&r.join(&mem), b"# Garden\n\n## People\n").unwrap();
        util::atomic_write(&r.join("inbox/garden/wechat_today.json"), br#"{"domain":"garden","items":[]}"#).unwrap();
        std::fs::create_dir_all(r.join("state/views/garden/run-1")).unwrap();
        // Only events.json still names it: refused, pointing at the merge.
        write_j(r, "config/events.json", json!({"coding_loop": {"exclude_domains": ["garden"]}}));
        let without = || { let mut d = out["domains"].clone(); d.as_array_mut().unwrap().pop(); d };
        let scans = crate::domain_merge::reference_scans();
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": without()}));
        assert_eq!((c, &res["code"]), (409, &json!("in_use")), "{res}");
        assert!(s(&res["error"]).contains("events.json") && s(&res["error"]).contains("合并到默认空间"), "{res}");
        assert_eq!(crate::domain_merge::reference_scans(), scans + 1);
        assert!(crate::todos::Todos::new(r).registry().unwrap().resolve("garden").is_some());
        // A save that removes nothing never runs the reference scan.
        let mut relabel = out["domains"].clone();
        relabel[3]["label"] = json!("Garden 2");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": relabel}));
        assert_eq!(c, 200, "{res}");
        assert_eq!(crate::domain_merge::reference_scans(), scans + 1);
        // Unreferenced: deleted (its files stay on disk).
        write_j(r, "config/events.json", json!({"coding_loop": {"exclude_domains": []}}));
        let mut d = res["domains"].clone();
        d.as_array_mut().unwrap().pop();
        let (c, res) = sv(r, json!({"expected_versions": res["versions"], "domains": d}));
        assert_eq!(c, 200, "{res}");
        assert!(crate::todos::Todos::new(r).registry().unwrap().resolve("garden").is_none() && r.join("todos/garden.md").is_file());
    }

    #[test]
    fn a_workspace_and_its_connections_can_be_deleted_in_one_save() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden", "isolation": "normal"}));
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d, "connections": [gh(Some("garden-github"), Some("garden"))]}));
        assert_eq!(c, 200, "{out}");
        // It synced once: snapshots in its inbox and sync state keyed by its source key.
        util::atomic_write(&r.join("inbox/garden/github/github_api.json"), br#"{"repos":[]}"#).unwrap();
        write_j(r, "state/sync_status.json", json!({"sources": {"garden_github": {"status": "ok", "new_count": 0}}, "cursors": {}, "daily_increments": {}}));
        let mut d = out["domains"].clone();
        d.as_array_mut().unwrap().pop();
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": d, "connections": []}));
        assert_eq!(c, 200, "{res}");
        assert!(!r.join("inbox/garden/github").exists() && util::read_json(&r.join("state/sync_status.json"))["sources"] == json!({}));
        // Dropping the default space while another existing one becomes the default is checked the same way.
        let mut d = res["domains"].clone();
        let list = d.as_array_mut().unwrap();
        list[0]["is_default"] = json!(true);
        list[0]["isolation"] = json!("normal");
        list.pop();
        let (c, res) = sv(r, json!({"expected_versions": res["versions"], "domains": d, "confirm_default_change": true}));
        assert_eq!(c, 200, "{res}");
        assert_eq!(crate::todos::Todos::new(r).registry().unwrap().default_domain().id, "company");
    }

    fn repo_paths(v: &Value) -> Vec<(String, String)> { v["repos"].as_array().unwrap().iter().map(|e| (s(&e["workspace"]), s(&e["path"]))).collect() }

    #[test]
    fn repos_round_trip_keeping_server_owned_keys() {
        let dir = setup();
        let r = dir.path();
        let real = r.join("code/svc");
        std::fs::create_dir_all(real.join(".git")).unwrap();
        let real = real.to_string_lossy().into_owned();
        // A zero-config root: an empty list creates no file.
        let cfg = get(r).unwrap();
        assert_eq!((&cfg["repos"], &cfg["versions"]["repos"]), (&json!([]), &json!("")));
        assert_eq!(sv(r, json!({"expected_versions": cfg["versions"], "repos": []})).0, 200);
        assert!(!r.join("config/repos.json").exists());
        let verify = json!({"min_tier": "t1", "gates": [{"name": "unit", "cmd": ["make", "test"]}]});
        write_j(r, "config/repos.json", json!({"version": 1, "note": "mine", "repos": [
            {"workspace": "side", "path": real, "keywords": ["api"], "verify": verify, "owner_note": "keep"},
            {"path": "~/no/such/dir", "name": "gone", "cnb_repo": "org/x", "edit_mode": "direct"},
        ]}));
        let before = std::fs::read(r.join("config/repos.json")).unwrap();
        let cfg = get(r).unwrap();
        assert_eq!(cfg["repos"][0], json!({"workspace": "nova", "name": "svc", "path": real, "stored_path": real, "keywords": ["api"], "cnb_repo": null, "edit_mode": null, "has_verify": true, "exists": true, "is_git": true}));
        assert_eq!(cfg["repos"][1], json!({"workspace": cfg["repos"][1]["workspace"], "name": "gone", "path": "~/no/such/dir", "stored_path": "~/no/such/dir", "keywords": [], "cnb_repo": "org/x", "edit_mode": "direct", "has_verify": false, "exists": false, "is_git": false}));
        // The unchanged list writes nothing (read-only facts in it are ignored).
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": cfg["repos"]}));
        assert_eq!((c, &out["repos"], &out["versions"]), (200, &cfg["repos"], &cfg["versions"]), "{out}");
        assert_eq!(std::fs::read(r.join("config/repos.json")).unwrap(), before);
        // Moving the entry to another workspace and path keeps `verify` and unknown keys; a new entry has none.
        let mut list = cfg["repos"].clone();
        list[0]["workspace"] = json!("company");
        list[0]["path"] = json!("/opt/moved");
        list.as_array_mut().unwrap().push(json!({"workspace": "side", "name": "", "path": "/opt/new", "keywords": [" a ", ""], "cnb_repo": "", "edit_mode": null}));
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": list}));
        assert_eq!(c, 200, "{out}");
        let disk = util::read_json(&r.join("config/repos.json"));
        assert_eq!(disk["note"], "mine");
        assert_eq!(disk["repos"][0], json!({"workspace": "company", "name": "svc", "path": "/opt/moved", "keywords": ["api"], "verify": verify, "owner_note": "keep"}));
        assert_eq!(disk["repos"][2], json!({"workspace": "nova", "path": "/opt/new", "keywords": ["a"]}));
        assert!(std::fs::read_dir(r.join("state/backups")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("repos-")));
        // The old version conflicts.
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": []}));
        assert_eq!((c, &out["code"]), (409, &json!("conflict")), "{out}");
        let (c, out) = sv(r, json!({"expected_versions": {}, "repos": []}));
        assert_eq!((c, &out["field"]), (400, &json!("expected_versions.repos")));
    }

    #[test]
    fn repos_saves_are_validated_by_field() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        for x in d.as_array_mut().unwrap() { if x["id"] == "company" || x["id"] == "nova" { x["isolation"] = json!("strict"); } }
        let (c, cfg) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
        assert_eq!(c, 200, "{cfg}");
        let bad = |list: Value| { let (c, v) = sv(r, json!({"expected_versions": cfg["versions"], "repos": list})); assert_eq!(c, 400, "{v}"); s(&v["field"]) };
        assert_eq!(bad(json!({})), "repos");
        assert_eq!(bad(json!([{"workspace": "company", "path": " "}])), "repos[0].path");
        assert_eq!(bad(json!([{"workspace": "company", "path": "rel/dir"}])), "repos[0].path");
        assert_eq!(bad(json!([{"workspace": "company", "path": "/a"}, {"workspace": "nope", "path": "/b"}])), "repos[1].workspace");
        assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "edit_mode": "yolo"}])), "repos[0].edit_mode");
        assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "keywords": [1]}])), "repos[0].keywords");
        assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "stored_path": "/zzz"}])), "repos[0].stored_path");
        assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "verify": null}])), "repos[0].verify");
        assert_eq!(bad(json!([{"workspace": "company", "path": "/a"}, {"workspace": "company", "path": "/a"}])), "repos[1].path");
        assert_eq!(bad(json!([{"workspace": "company", "path": "/a"}, {"workspace": "nova", "path": "/a"}])), "repos[1].path");
        assert!(!r.join("config/repos.json").exists());
        // One strict and one normal workspace may share a path; making the second strict is then refused.
        let mut d = cfg["domains"].clone();
        for x in d.as_array_mut().unwrap() { if x["id"] == "nova" { x["isolation"] = json!("normal"); } }
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d, "repos": [{"workspace": "company", "path": "/a"}, {"workspace": "nova", "path": "/a"}]}));
        assert_eq!(c, 200, "{out}");
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "domains": cfg["domains"]}));
        assert!(c == 400 && s(&out["field"]).starts_with("domains["), "{out}");
    }

    #[test]
    fn an_unreadable_repo_list_is_never_overwritten() {
        let dir = setup();
        let r = dir.path();
        for (rel, raw) in [("config/repos.json", "{oops"), ("config/repos.json", r#"{"repos":[{"workspace":"nope","path":"/a"}]}"#), ("config/projects.yaml", "work:\n  - path: /a\n")] {
            let _ = std::fs::remove_file(r.join("config/repos.json"));
            util::atomic_write(&r.join(rel), raw.as_bytes()).unwrap();
            let cfg = get(r).unwrap();
            assert!(cfg["repos_error"].is_string() && cfg["repos"] == json!([]), "{cfg}");
            let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": []}));
            assert_eq!((c, &out["field"]), (400, &json!("repos")), "{out}");
            // Whether a workspace still has repositories cannot be told: it is not deleted.
            let mut d = cfg["domains"].clone();
            d.as_array_mut().unwrap().retain(|x| x["id"] != "nova");
            let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
            assert_eq!(c, 400, "{out}");
            assert_eq!(std::fs::read_to_string(r.join(rel)).unwrap(), raw);
        }
    }

    #[test]
    fn a_workspace_can_be_deleted_with_its_repositories_in_one_save() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let full = { let mut d = cfg["domains"].clone(); d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden", "aliases": ["yard"], "isolation": "normal"})); d };
        let repo = |ws: &str| json!([{"workspace": ws, "name": "site", "path": "/opt/site"}]);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": full, "repos": repo("yard")}));
        assert_eq!((c, repo_paths(&out)), (200, vec![("garden".into(), "/opt/site".into())]), "{out}");
        // The registry entry counts whether the list is submitted unchanged or not at all.
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": cfg["domains"]}));
        assert!((c, &res["code"]) == (409, &json!("in_use")) && s(&res["error"]).contains("repos.json"), "{res}");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": cfg["domains"], "repos": out["repos"]}));
        assert_eq!((c, &res["code"], &res["field"]), (409, &json!("in_use"), &json!("repos[0].workspace")), "{res}");
        // Moved in the same save: deleted.
        let mut list = out["repos"].clone();
        list[0]["workspace"] = json!("company");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": cfg["domains"], "repos": list}));
        assert_eq!((c, repo_paths(&res)), (200, vec![("company".into(), "/opt/site".into())]), "{res}");
        assert!(crate::todos::Todos::new(r).registry().unwrap().resolve("garden").is_none());
        // Removed in the same save: deleted too. An alias repos.json is written with cannot be dropped meanwhile.
        crate::testkit::write_repos(r, json!([{"workspace": "yard", "path": "/opt/site"}]));
        write_j(r, "config/domains.json", json!({"domains": full}));
        let v = versions(r).unwrap();
        let mut d = full.clone();
        d.as_array_mut().unwrap().last_mut().unwrap()["aliases"] = json!([]);
        let (c, res) = sv(r, json!({"expected_versions": v, "domains": d}));
        assert!(c == 409 && s(&res["error"]).contains("repos.json"), "{res}");
        let (c, res) = sv(r, json!({"expected_versions": v, "domains": cfg["domains"], "repos": []}));
        assert_eq!((c, &res["repos"]), (200, &json!([])), "{res}");
    }

    #[test]
    fn feishu_streams_are_validated_and_move_with_their_connection() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let conn = |ws: &str, streams: Value| json!([{"id": "chat-feed", "kind": "feishu", "workspace": ws, "enabled": true, "config": {"profile": "p", "streams": streams}}]);
        let bad = |st: Value| { let (c, v) = sv(r, json!({"expected_versions": cfg["versions"], "connections": conn("side", st)})); assert_eq!(c, 400, "{v}"); s(&v["field"]) };
        assert_eq!(bad(json!(["x"])), "connections[0].config.streams");
        assert_eq!(bad(json!([{"event_key": "Bad Key"}])), "connections[0].config.streams[0].event_key");
        assert_eq!(bad(json!([{"event_key": "im.a"}, {"event_key": "im.a"}])), "connections[0].config.streams[1].event_key");
        assert_eq!(bad(json!([{"event_key": "im.a", "as": "root"}])), "connections[0].config.streams[0].as");
        let streams = json!([{"event_key": "im.message.receive_v1", "as": "bot", "enabled": true, "note": "n"}]);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": conn("side", streams.clone())}));
        assert_eq!(c, 200, "{out}");
        let mut list = out["connections"].clone();
        list[0]["workspace"] = json!("company");
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!(c, 200, "{out}");
        // feishu-events reloads by itself: no restart notice.
        assert!(!out["notices"].to_string().contains("feishu-events"), "{out}");
        assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"][0]["config"]["streams"], streams);
        let reg = crate::todos::Todos::new(r).registry().unwrap();
        assert_eq!(crate::events::stream::public_rows(r, &reg)[0]["domain"], "company");
    }

    #[test]
    fn making_a_workspace_strict_rechecks_shared_obsidian_vaults() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden", "isolation": "normal"}));
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
        assert_eq!(c, 200, "{out}");
        // Two normal spaces may share (nest) one vault.
        let vaults = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vaults.path().join("Main/Garden")).unwrap();
        let mut notes = crate::notes::NotesConfig::default();
        for (dom, rel) in [("personal", "Main"), ("garden", "Main/Garden")] {
            notes.domains.insert(dom.into(), crate::notes::DomainNotesConfig { enabled: true, root_dir: vaults.path().join(rel).to_string_lossy().into(), ..Default::default() });
        }
        crate::notes::config::save(r, &notes).unwrap();
        // Turning `garden` strict would leave it nested in another space's vault: refused like a notes.json save is.
        let mut d = out["domains"].clone();
        d[3]["isolation"] = json!("strict");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": d.clone()}));
        assert_eq!((c, &res["field"]), (400, &json!("domains[3]")), "{res}");
        assert!(s(&res["error"]).contains("重合或嵌套") && s(&res["error"]).contains("garden"), "{res}");
        assert_eq!(crate::todos::Todos::new(r).registry().unwrap().domains[3].isolation, crate::config::Isolation::Normal);
        // Once the vaults are separate, the change goes through.
        std::fs::create_dir_all(vaults.path().join("GardenVault")).unwrap();
        notes.domains.get_mut("garden").unwrap().root_dir = vaults.path().join("GardenVault").to_string_lossy().into();
        crate::notes::config::save(r, &notes).unwrap();
        assert_eq!(sv(r, json!({"expected_versions": out["versions"], "domains": d})).0, 200);
    }

    #[test]
    fn a_failed_read_mid_plan_rolls_back_files_already_written() {
        let dir = setup();
        let r = dir.path();
        let (first, blocked) = (r.join("config/first.json"), r.join("config/blocked.json"));
        util::atomic_write(&first, b"old").unwrap();
        std::fs::create_dir_all(&blocked).unwrap();
        let plan = vec![("first", first.clone(), b"new".to_vec()), ("blocked", blocked, b"x".to_vec())];
        let err = write_plan_with_rollback(r, plan).expect_err("a directory cannot be read as a file");
        assert_eq!(err.code, "write_failed");
        assert_eq!(std::fs::read(&first).unwrap(), b"old", "the file written before the failure is restored");
    }

    #[test]
    fn errors_after_the_config_is_written_are_notices_not_failures() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        // The new workspace's inbox path is taken by a file: its folder cannot be created once domains.json is written.
        util::atomic_write(&r.join("inbox/garden"), b"not a folder").unwrap();
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden", "isolation": "normal"}));
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
        assert_eq!(c, 200, "the save is committed: {out}");
        assert!(out["notices"].to_string().contains("inbox/garden"), "{out}");
        assert!(crate::todos::Todos::new(r).registry().unwrap().resolve("garden").is_some() && r.join("todos/garden.md").is_file());
        // The returned versions are current: once the path is fixed, the next save is not a conflict.
        std::fs::remove_file(r.join("inbox/garden")).unwrap();
        let mut d = out["domains"].clone();
        d[3]["label"] = json!("Garden 2");
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "domains": d}));
        assert_eq!(c, 200, "{out}");
    }

    #[test]
    fn builtin_registry_is_editable_and_only_a_change_creates_domains_json() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // An empty data root edits the built-in `personal` pool; a stray example file in the root is ignored (examples are code).
        util::atomic_write(&r.join("config/domains.example.json"), FIXTURE).unwrap();
        let cfg = get(r).unwrap();
        assert_eq!((cfg["domains_source"].as_str(), cfg["sources_source"].as_str()), (Some("builtin"), Some("missing")));
        assert_eq!((cfg["domains"].as_array().unwrap().len(), &cfg["domains"][0]["id"], &cfg["domains"][0]["isolation"], &cfg["connections"]), (1, &json!("personal"), &json!("normal"), &json!([])));
        assert!(!cfg["versions"]["domains"].as_str().unwrap().is_empty() && crate::todos::Todos::new(r).registry().is_ok());
        // A sources-only save keeps the root on the built-in registry but seeds the default domain's files.
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"connections":[{"kind":"cnb","enabled":false,"config":{}}]}));
        assert_eq!(c, 200, "{out}");
        assert!(!r.join("config/domains.json").exists() && r.join("config/sources.json").is_file());
        assert!(r.join("todos/personal.md").is_file() && r.join("inbox/personal").is_dir());
        let cfg = get(r).unwrap();
        assert_eq!((cfg["domains_source"].as_str(), cfg["sources_source"].as_str()), (Some("builtin"), Some("file")));
        // Adding a second domain writes domains.json with both, personal still the default.
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().push(json!({"id":"work","label":"Work","isolation":"strict"}));
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
        assert_eq!(c, 200, "{out}");
        assert!(r.join("config/domains.json").is_file() && get(r).unwrap()["domains_source"] == "file");
        let reg = crate::todos::Todos::new(r).registry().unwrap();
        assert_eq!((reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), reg.default_domain().id.as_str()), (vec!["personal", "work"], "personal"));
        assert!(r.join("todos/work.md").is_file() && r.join("inbox/work").is_dir());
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
    fn combined_routing_and_policy_save_validates_first_and_checks_each_version() {
        let dir = setup();
        let r = dir.path();
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket":"私聊","ignore_chats":["legacy"],"buckets":{"Nova":{"domain":"side","chat_keywords":["nova"]},"私聊":{"domain":"personal"}}}));
        write_j(r, "config/wxvault3.json", json!({"deny_chats":["noise"],"key_file":"/private/key.json","redaction_mode":"standard"}));
        let cfg = get(r).unwrap();
        assert_eq!(keys(&cfg["versions"]), ["domains", "sources", "buckets", "policy", "repos"]);
        assert!(cfg.get("buckets").is_none() && routing_names(&cfg) == ["Nova", "私聊"]);
        assert!(cfg["policy"]["deny_chats"] == json!(["noise"]) && keys(&cfg["policy"]).len() == 7 && !cfg["policy"].to_string().contains("/private/key.json"));
        let b = json!([{"bucket":"Nova","workspace":"nova","chat_keywords":["nova"]},{"workspace":"公司","chat_keywords":["globex"]},{"bucket":"私聊","workspace":"personal","is_default":true}]);
        let p = json!({"deny_chats":["noise","more"],"redaction_mode":"strict"});
        let body = |v: &Value, b: &Value, p: &Value| json!({"expected_versions":v,"wechat_routing":b,"policy":p});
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
        bad_b[0]["chat_keywords"] = json!(["re:("]);
        for (bk, pk, f) in [(&bad_b, &p, "wechat_routing[0].chat_keywords"), (&b, &json!({"deny_chats":"x"}), "policy.deny_chats"), (&b, &json!({"key_file":"/elsewhere"}), "policy.key_file"), (&b, &json!({"redaction_mode":"loud"}), "policy.redaction_mode")] {
            let (c, out) = sv(r, body(&cfg["versions"], bk, pk));
            assert_eq!((c, out["field"].as_str()), (400, Some(f)), "{out}");
        }
        assert_eq!(get(r).unwrap()["versions"], cfg["versions"]);
        let (c, out) = sv(r, body(&cfg["versions"], &b, &p));
        assert!(c == 200 && out.get("buckets").is_none() && routing_names(&out) == ["公司（Globex）", "Nova", "私聊"] && routing_default(&out) == "私聊", "{out}");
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
        let mut b = cfg["wechat_routing"].clone();
        assert_eq!(s(&b[1]["bucket"]), "Nova");
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"wechat_routing":b}));
        assert_eq!((c, out["field"].as_str()), (400, Some("wechat_routing[1].workspace")), "{out}");
        b[1]["workspace"] = json!("company");
        assert_eq!(sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"wechat_routing":b})).0, 200);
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
        assert!(c == 409 && out["error"].as_str().unwrap().contains("接收未命中会话的微信分流规则将从「私聊」改为「Work」"), "{out}");
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"confirm_default_change":true}));
        // The stored file was not in domain order: the domain save sorts it and says so.
        assert!(c == 200 && out["notices"].to_string().contains("「Work」") && out["notices"].to_string().contains("重新排列"), "{out}");
        let disk = util::read_json(&rules::path(r));
        assert!(disk["default_bucket"] == "Work" && keys(&disk["buckets"]) == ["Work", "私聊"]);
        let mut d = out["domains"].clone();
        (d[0]["is_default"], d[1]["is_default"]) = (json!(false), json!(true));
        let (c, out) = sv(r, json!({"expected_versions":out["versions"],"domains":d,"confirm_default_change":true}));
        assert!(c == 200 && routing_default(&out) == "副业（Nova）" && routing_names(&out) == ["Work", "副业（Nova）", "私聊"]);
    }

    #[test]
    fn default_change_warns_that_the_new_pool_memory_file_joins_global_memory() {
        let dir = setup();
        let r = dir.path();
        util::atomic_write(&r.join("memory/domains/company.md"), "## 偏好\n- 周会在周一\n".as_bytes()).unwrap();
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        (d[2]["is_default"], d[0]["is_default"]) = (json!(false), json!(true));
        // A strict default is no pool: its memory file stays its own.
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d.clone()}));
        assert!(c == 409 && !out["error"].as_str().unwrap().contains("专属记忆"), "{out}");
        d[0]["isolation"] = json!("normal");
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
        assert!(c == 409 && out["error"].as_str().unwrap().contains("memory/domains/company.md") && out["error"].as_str().unwrap().contains("下次启动时自动并入"), "{out}");
    }

    /// Bucket names of a GET / POST response's `wechat_routing`, in order, and the one marked `is_default`.
    fn routing_names(v: &Value) -> Vec<String> { v["wechat_routing"].as_array().unwrap().iter().map(|e| s(&e["bucket"])).collect() }
    fn routing_default(v: &Value) -> String {
        v["wechat_routing"].as_array().unwrap().iter().find(|e| e["is_default"] == true).map(|e| s(&e["bucket"])).unwrap_or_default()
    }

    fn conn_ids(v: &Value) -> Vec<(String, String, bool)> {
        v["connections"].as_array().unwrap().iter().map(|c| (s(&c["id"]), s(&c["workspace"]), c["primary"] == true)).collect()
    }
    fn gh(id: Option<&str>, ws: Option<&str>) -> Value {
        let mut c = json!({"kind": "github", "enabled": true, "config": {"repos": ["acme/core"]}});
        if let Some(id) = id { c["id"] = json!(id); }
        if let Some(ws) = ws { c["workspace"] = json!(ws); }
        c
    }

    #[test]
    fn get_reports_connections_and_routing() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        assert_eq!((&cfg["connections"], &cfg["wechat_routing"], cfg.get("sources")), (&json!([]), &json!([]), None));
        assert_eq!(cfg["multi_instance_kinds"], json!(["github", "gitlab", "cnb", "dingtalk"]));
        write_j(r, "config/sources.json", json!({"version": 2, "connections": [{"id": "nova-feishu", "kind": "feishu", "workspace": "side", "enabled": true, "config": {"profile": "p", "private_token": "keep"}}]}));
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "buckets": {"Nova": {"domain": "副业", "chat_keywords": ["nova"]}, "私聊": {"domain": "personal"}, "Globex": {"domain": "company", "scoped_rules": [{"chat_keywords": ["a"], "content_keywords": ["b"]}]}}}));
        let cfg = get(r).unwrap();
        assert_eq!(cfg["connections"], json!([{"id": "nova-feishu", "kind": "feishu", "label": "飞书", "enabled": true, "workspace": "nova", "primary": true,
            "config": {"profile": "p", "private_token": MASK}, "source_key": "side_feishu", "out_rel": "inbox/side/feishu"}]));
        // File order is kept (not registry order); aliases resolve to the canonical workspace.
        let routing = cfg["wechat_routing"].as_array().unwrap();
        assert_eq!(routing.iter().map(|e| (s(&e["bucket"]), s(&e["workspace"]), e["is_default"] == true)).collect::<Vec<_>>(),
            [("Nova".into(), "nova".into(), false), ("私聊".into(), "personal".into(), true), ("Globex".into(), "company".into(), false)]);
        assert_eq!((&routing[0]["scoped_rules"], &routing[2]["scoped_rules"][0]["content_keywords"]), (&json!([]), &json!(["b"])));
    }

    #[test]
    fn connections_save_keeps_other_keys_and_secrets_by_id() {
        let dir = setup();
        let r = dir.path();
        write_j(r, "config/sources.json", json!({"_comment": "keep", "version": 2, "connections": [{"id": "nova-github", "kind": "github", "label": "GitHub", "enabled": true,
            "workspace": "side", "primary": true, "config": {"repos": ["a/b"], "private_token": "keep-me"}}], "wechat": {"enabled": true}}));
        let cfg = get(r).unwrap();
        let mut list = cfg["connections"].clone();
        list.as_array_mut().unwrap().extend([gh(None, Some("副业")), gh(None, None), json!({"kind": "cnb", "enabled": false, "config": {"private_token": MASK}})]);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": list}));
        assert_eq!(c, 200, "{out}");
        // Ids are generated per (workspace, kind); the second github of `nova` is an extra; omitted workspace = default.
        assert_eq!(conn_ids(&out), [("nova-github".into(), "nova".into(), true), ("nova-github-2".into(), "nova".into(), false),
            ("personal-github".into(), "personal".into(), true), ("personal-cnb".into(), "personal".into(), true)]);
        assert_eq!((&out["connections"][1]["source_key"], &out["connections"][1]["out_rel"]),
            (&json!("side_github_nova-github-2"), &json!("inbox/side/github/nova-github-2")));
        let disk = util::read_json(&r.join("config/sources.json"));
        assert_eq!(keys(&disk), ["version", "_comment", "connections", "wechat"]);
        assert_eq!((&disk["connections"][0]["config"]["private_token"], &disk["wechat"]), (&json!("keep-me"), &json!({"enabled": true})));
        assert!(disk["connections"][3]["config"].get("private_token").is_none() && !std::fs::read_to_string(r.join("config/sources.json")).unwrap().contains(MASK));
        // Same list again (as the console echoes it) writes nothing.
        let before = std::fs::read(r.join("config/sources.json")).unwrap();
        let (c, again) = sv(r, json!({"expected_versions": out["versions"], "connections": out["connections"]}));
        assert_eq!((c, std::fs::read(r.join("config/sources.json")).unwrap() == before, &again["versions"]), (200, true, &out["versions"]));
        assert_eq!(std::fs::read_dir(r.join("state/backups")).unwrap().count(), 1);
    }

    #[test]
    fn connections_save_validates_ids_workspaces_and_multi_instance_limits() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let bad = |list: Value| { let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": list})); assert_eq!(c, 400, "{out}"); (s(&out["field"]), s(&out["error"])) };
        assert_eq!(bad(json!([gh(None, Some("nope"))])).0, "connections[0].workspace");
        assert_eq!(bad(json!([gh(Some("Bad_Id"), None)])).0, "connections[0].id");
        assert_eq!(bad(json!([gh(Some("x"), None), gh(Some("x"), Some("company"))])).0, "connections[1].id");
        assert_eq!(bad(json!([{"kind": "feishu", "config": {}}, {"kind": "feishu", "config": {}}])).0, "connections[1]");
        let (f, e) = bad(json!([{"kind": "mail", "config": {}}, {"kind": "mail", "config": {}}]));
        assert!(f == "connections[1]" && e.contains("accounts"), "{e}");
        assert_eq!(bad(json!([{"kind": "wecom", "primary": false, "config": {}}])).0, "connections[0]");
        let mut two = gh(None, None); two["primary"] = json!(true);
        assert_eq!(bad(json!([two.clone(), two])).0, "connections[1].primary");
        assert_eq!(bad(json!([{"kind": "gitlab", "enabled": true, "config": {}}])).0, "connections[0].config.base_url");
        assert_eq!(bad(json!([{"kind": "slack", "config": {}}])).0, "connections[0].kind");
        // Mail passwords are stripped; mail accounts are validated as today.
        let acct = json!({"id": "a", "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-x", "password": "hunter2-example"});
        assert_eq!(bad(json!([{"kind": "mail", "enabled": true, "config": {"accounts": [acct, acct]}}])).0, "connections[0].config.accounts[1].id");
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "mail", "enabled": true, "config": {"accounts": [acct]}}]}));
        assert_eq!(c, 200, "{out}");
        assert!(!std::fs::read_to_string(r.join("config/sources.json")).unwrap().contains("hunter2"));
        // The removed `sources` map and `buckets` document are refused, never ignored.
        let before = (std::fs::read(r.join("config/sources.json")).unwrap(), util::read(&rules::path(r)).unwrap());
        for (extra, field) in [(json!({"sources": {}}), "sources"), (json!({"connections": [], "sources": {}}), "sources"),
                               (json!({"buckets": {"buckets": {}}}), "buckets"), (json!({"wechat_routing": [], "buckets": {}}), "buckets")] {
            let mut p = extra.clone();
            p["expected_versions"] = out["versions"].clone();
            let (c, res) = sv(r, p);
            assert_eq!((c, res["code"].as_str(), res["field"].as_str()), (400, Some("invalid"), Some(field)), "{res}");
        }
        assert_eq!((std::fs::read(r.join("config/sources.json")).unwrap(), util::read(&rules::path(r)).unwrap()), before);
        // A kind change on an existing id is refused.
        let mut list = out["connections"].clone();
        list[0]["kind"] = json!("cnb");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!((c, res["field"].as_str()), (400, Some("connections[0].kind")), "{res}");
    }

    #[test]
    fn empty_lists_on_a_zero_config_root_create_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [], "wechat_routing": []}));
        assert_eq!(c, 200, "{out}");
        assert!(!r.join("config/sources.json").exists() && !rules::path(r).exists());
        assert_eq!((&out["versions"], &out["connections"]), (&cfg["versions"], &json!([])));
    }

    #[test]
    fn primary_of_a_connection_that_stays_is_never_reassigned() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
        let mut list = out["connections"].clone();
        (list[0]["primary"], list[1]["primary"]) = (json!(false), json!(true));
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!((c, res["field"].as_str()), (400, Some("connections[0].primary")), "{res}");
        // Omitting `primary` keeps the stored value.
        let mut list = out["connections"].clone();
        list.as_array_mut().unwrap().iter_mut().for_each(|c| { c.as_object_mut().unwrap().remove("primary"); });
        list.as_array_mut().unwrap().reverse();
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!(c, 200, "{res}");
        assert_eq!(conn_ids(&res), [("oss".into(), "company".into(), false), ("main".into(), "company".into(), true)]);
    }

    #[test]
    fn archiving_snapshots_waits_for_a_running_sync() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
        util::atomic_write(&r.join("inbox/company/github/oss/prs.json"), b"oss").unwrap();
        let sources_before = std::fs::read(r.join("config/sources.json")).unwrap();
        let delete_oss = json!({"expected_versions": out["versions"], "connections": [out["connections"][0].clone()]});
        // A sync holds sync.lock: the save would move its snapshot directory away under it, so it is refused (retryable).
        let sync = Lock::wait(&r.join("state/locks/sync.lock"), 0.0).unwrap().unwrap();
        let (c, res) = sv(r, delete_oss.clone());
        assert_eq!((c, &res["code"]), (409, &json!("in_use")), "{res}");
        assert!(s(&res["error"]).contains("数据源同步正在进行"), "{res}");
        assert!(r.join("inbox/company/github/oss/prs.json").is_file() && std::fs::read(r.join("config/sources.json")).unwrap() == sources_before);
        // A save that archives nothing does not wait for the sync.
        let mut relabel = out["connections"].clone();
        relabel[0]["label"] = json!("Main GitHub");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": relabel}));
        assert_eq!(c, 200, "{res}");
        drop(sync);
        let mut retry = delete_oss;
        retry["expected_versions"] = res["versions"].clone();
        retry["connections"] = json!([res["connections"][0].clone()]);
        let (c, res) = sv(r, retry);
        assert_eq!(c, 200, "{res}");
        assert!(!r.join("inbox/company/github/oss").exists());
    }

    #[test]
    fn deleting_a_connection_prunes_its_sync_state() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
        // `oss` never synced successfully (no snapshot directory), but left sync state behind.
        let entry = json!({"company_github": {"status": "ok"}, "company_github_oss": {"status": "error"}, "wechat": {"status": "ok"}});
        write_j(r, "state/sync_status.json", json!({"day": "2026-12-21", "sources": entry, "cursors": {"company_github_oss": "2026-12-20T00:00:00", "wechat_vault": "x"}, "daily_increments": {"company_github_oss": 3, "wechat_buckets": {}}}));
        let delete_oss = json!({"expected_versions": out["versions"], "connections": [out["connections"][0].clone()]});
        // Pruning rewrites a file the sync writes: it waits for sync.lock too.
        let sync = Lock::wait(&r.join("state/locks/sync.lock"), 0.0).unwrap().unwrap();
        assert_eq!(sv(r, delete_oss.clone()).0, 409);
        drop(sync);
        let (c, res) = sv(r, delete_oss);
        assert_eq!(c, 200, "{res}");
        let st = util::read_json(&r.join("state/sync_status.json"));
        assert_eq!(st["sources"], json!({"company_github": {"status": "ok"}, "wechat": {"status": "ok"}}), "{st}");
        assert_eq!((&st["cursors"], &st["daily_increments"]), (&json!({"wechat_vault": "x"}), &json!({"wechat_buckets": {}})), "{st}");
        assert_eq!(st["day"], "2026-12-21");
    }

    #[test]
    fn moving_or_deleting_a_connection_archives_its_snapshots_but_not_extras() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
        assert_eq!(conn_ids(&out), [("main".into(), "company".into(), true), ("oss".into(), "company".into(), false)]);
        for (rel, body) in [("inbox/company/github/prs.json", "main"), ("inbox/company/github/oss/prs.json", "oss")] { util::atomic_write(&r.join(rel), body.as_bytes()).unwrap(); }
        // Move the primary to `nova`: its files leave inbox/company/github, the extra's sub-directory stays.
        let mut list = out["connections"].clone();
        list[0]["workspace"] = json!("nova");
        list[0].as_object_mut().unwrap().remove("primary");
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!(c, 200, "{out}");
        assert_eq!(conn_ids(&out)[0], ("main".into(), "nova".into(), true));
        assert!(out["notices"].to_string().contains("archived-snapshots"), "{out}");
        let archive = std::fs::read_dir(r.join("state/archived-snapshots")).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read_to_string(archive.join("company_github/prs.json")).unwrap(), "main");
        assert!(!r.join("inbox/company/github/prs.json").exists() && r.join("inbox/company/github/oss/prs.json").is_file());
        // Deleting the extra archives its own directory.
        let list = json!([out["connections"][0].clone()]);
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!(c, 200, "{out}");
        assert!(!r.join("inbox/company/github/oss").exists());
        let found: Vec<_> = std::fs::read_dir(r.join("state/archived-snapshots")).unwrap().flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap()).map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(found.contains(&"company_github_oss".to_string()), "{found:?}");
    }

    /// Credential names each collector resolves to: its explicit names when it has any, else the defaults for where
    /// it is now.
    fn resolved_names(r: &Path) -> BTreeMap<String, (Option<String>, Option<String>)> {
        let reg = crate::todos::Todos::new(r).registry().unwrap();
        let (_, cols) = sources::load(r, &reg).unwrap();
        let name = |cfg: &Value, k: &str| Some(s(&cfg[k]).trim().to_string()).filter(|v| !v.is_empty());
        cols.iter().map(|c| (format!("{}/{}", c.connection, c.account.clone().unwrap_or_default()),
            if sources::no_explicit_credential(&c.config) { (c.default_keychain_service(), c.default_env_var()) }
            else { (name(&c.config, "keychain_service"), name(&c.config, "env_var")) })).collect()
    }

    #[test]
    fn moving_a_connection_pins_its_default_credential_names() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let mail = json!({"kind": "mail", "id": "box", "workspace": "company", "enabled": true, "config": {"accounts": [
            {"id": "old", "enabled": false, "host": "imap.example.com", "username": "a@example.com"},
            {"id": "w", "host": "imap.example.com", "username": "w@example.com", "keychain_service": "custom-mail"}]}});
        let mut named = gh(Some("named"), Some("company"));
        named["config"]["keychain_service"] = json!("my-own-token");
        named["primary"] = json!(false);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company")), named, mail]}));
        assert_eq!(c, 200, "{out}");
        let before = resolved_names(r);
        assert_eq!(before["main/"], (Some("zeno-company-github-token".into()), Some("ZENO_COMPANY_GITHUB_TOKEN".into())));
        assert_eq!(before["box/old"].0.as_deref(), Some("zeno-mail-company-old"));
        // Move everything to `nova` (the primary stays primary there, the extras stay extras).
        let mut list = out["connections"].clone();
        for c in list.as_array_mut().unwrap() { c["workspace"] = json!("nova"); }
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!(c, 200, "{out}");
        assert_eq!(resolved_names(r), before);
        let disk = util::read_json(&r.join("config/sources.json"));
        assert_eq!((&disk["connections"][1]["config"]["keychain_service"], &disk["connections"][1]["config"]["env_var"]),
            (&json!("zeno-company-github-oss-token"), &json!("ZENO_COMPANY_GITHUB_OSS_TOKEN")));
        // Explicit names are untouched (no env var is invented next to them).
        assert!(disk["connections"][2]["config"]["keychain_service"] == "my-own-token" && disk["connections"][2]["config"].get("env_var").is_none());
        assert!(disk["connections"][3]["config"]["accounts"][1]["keychain_service"] == "custom-mail" && disk["connections"][3]["config"]["accounts"][1].get("env_var").is_none());
        // The echo of the moved list writes nothing.
        let bytes = std::fs::read(r.join("config/sources.json")).unwrap();
        let (c, _) = sv(r, json!({"expected_versions": out["versions"], "connections": out["connections"]}));
        assert!(c == 200 && std::fs::read(r.join("config/sources.json")).unwrap() == bytes);
    }

    #[test]
    fn clearing_explicit_credential_names_sticks_unless_the_connection_moves() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let named = |id: &str| { let mut c = gh(Some(id), Some("company")); c["config"]["keychain_service"] = json!(format!("{id}-svc")); c["config"]["env_var"] = json!("MY_TOKEN"); c };
        let mut extra = named("moving");
        extra["primary"] = json!(false);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [named("stay"), extra]}));
        assert_eq!(c, 200, "{out}");
        // The console sends every connection's full config: a name it omits was cleared by the owner.
        let mut list = out["connections"].clone();
        for c in list.as_array_mut().unwrap() {
            let o = c["config"].as_object_mut().unwrap();
            o.remove("keychain_service");
            o.remove("env_var");
        }
        list[1]["workspace"] = json!("nova");
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!(c, 200, "{out}");
        let disk = util::read_json(&r.join("config/sources.json"));
        let stay = &disk["connections"][0]["config"];
        assert!(stay.get("keychain_service").is_none() && stay.get("env_var").is_none(), "unmoved connection keeps its names cleared: {stay}");
        // A moved connection still pins what it resolved before (its explicit names), so its token keeps working.
        let moved = &disk["connections"][1]["config"];
        assert_eq!((&moved["keychain_service"], &moved["env_var"]), (&json!("moving-svc"), &json!("MY_TOKEN")), "{moved}");
    }

    #[test]
    fn old_layout_is_refused_by_get_and_every_save() {
        let dir = setup();
        let r = dir.path();
        let raw = b"{\"domains\":{\"side\":{\"feishu\":{\"enabled\":true,\"profile\":\"p\",\"private_token\":\"keep\"}}}}";
        util::atomic_write(&r.join("config/sources.json"), raw).unwrap();
        write_j(r, "config/runtime.json", json!({"locale": "zh-CN"}));
        crate::runtime::forget_locale(r);
        let cfg = get(r).unwrap();
        assert!(s(&cfg["sources_error"]).contains("仍是旧的") && s(&cfg["sources_error"]).contains("zeno-runtime migrate-sources --apply") && cfg["connections"] == json!([]), "{cfg}");
        // Never read as "no connections": a connections save (even an empty list), a domain edit, a WeChat edit and
        // the removed `sources` map are all refused, and the file stays byte-identical.
        let mut d = cfg["domains"].clone();
        d[0]["label"] = json!("Globex Inc");
        for body in [json!({"connections": []}), json!({"connections": [gh(None, Some("company"))]}), json!({"domains": d}),
                     json!({"wechat": {"enabled": false}}), json!({"wechat_routing": []}), json!({"sources": {}})] {
            let mut p = body.clone();
            p["expected_versions"] = cfg["versions"].clone();
            let (c, res) = sv(r, p);
            assert!(c == 400 && res["field"] == "sources" && (body.get("sources").is_some() || s(&res["error"]).contains("migrate-sources")), "{body} → {res}");
        }
        assert_eq!(std::fs::read(r.join("config/sources.json")).unwrap(), raw);
        assert!(!r.join("state/backups").exists());
    }

    #[test]
    fn an_invalid_sources_file_is_never_overwritten_by_a_connections_save() {
        let dir = setup();
        let r = dir.path();
        // Two valid connections and one whose workspace does not exist: GET shows `connections: []`.
        let raw = serde_json::to_vec_pretty(&json!({"version": 2, "connections": [
            {"id": "lab-github", "kind": "github", "workspace": "company", "enabled": true, "config": {"repos": ["acme/core"]}},
            {"id": "studio-feishu", "kind": "feishu", "workspace": "side", "enabled": true, "config": {"profile": "p", "private_token": "keep"}},
            {"id": "ghost-cnb", "kind": "cnb", "workspace": "ghost", "config": {}}]})).unwrap();
        util::atomic_write(&r.join("config/sources.json"), &raw).unwrap();
        let cfg = get(r).unwrap();
        assert!(cfg["connections"] == json!([]) && s(&cfg["sources_error"]).contains("ghost"), "{cfg}");
        // Adding one connection to that (empty) list would delete the others: refused, naming the parse error.
        let (c, res) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(None, Some("company"))]}));
        assert_eq!((c, res["code"].as_str(), res["field"].as_str()), (400, Some("invalid"), Some("sources")), "{res}");
        assert!(s(&res["error"]).contains("ghost") && s(&res["error"]).contains("config/sources.json"), "{res}");
        // A WeChat-only save is already refused by the final validation.
        let (c, res) = sv(r, json!({"expected_versions": cfg["versions"], "wechat": {"enabled": false}}));
        assert_eq!((c, res["field"].as_str()), (400, Some("sources")), "{res}");
        assert_eq!(std::fs::read(r.join("config/sources.json")).unwrap(), raw);
        assert!(!r.join("state/backups").exists());
    }

    #[test]
    fn connection_ids_never_shadow_sync_keywords_or_workspaces() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        // Explicit ids equal to a sync keyword or a workspace id / alias / label, or ending in `-`, are refused.
        for id in ["mail", "all", "wecom", "company", "globex", "side", "nova", "gh-"] {
            let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some(id), Some("company"))]}));
            assert_eq!((c, out["field"].as_str()), (400, Some("connections[0].id")), "{id} → {out}");
            assert!(id == "gh-" || s(&out["error"]).contains("zeno-sync --only"), "{id} → {out}");
        }
        // A generated id skips a name that resolves to a workspace (`lab`'s alias here).
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().push(json!({"id": "lab", "label": "Lab", "aliases": ["personal-github"]}));
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d, "connections": [gh(None, None), gh(Some("lab-github"), Some("lab"))]}));
        assert_eq!(c, 200, "{out}");
        assert_eq!(conn_ids(&out), [("personal-github-2".into(), "personal".into(), true), ("lab-github".into(), "lab".into(), true)]);
        // A new workspace spelling equal to an existing connection id is refused on the domain (alone or with the
        // connections echoed back), and nothing is written.
        let before = (std::fs::read(r.join("config/domains.json")).unwrap(), std::fs::read(r.join("config/sources.json")).unwrap());
        let mut d = out["domains"].clone();
        d[1]["aliases"] = json!(["side", "副业", "lab-github"]);
        for extra in [json!({}), json!({"connections": out["connections"]})] {
            let mut p = json!({"expected_versions": out["versions"], "domains": d});
            for (k, v) in extra.as_object().unwrap() { p[k] = v.clone(); }
            let (c, res) = sv(r, p);
            assert_eq!((c, res["code"].as_str(), res["field"].as_str()), (400, Some("invalid"), Some("domains[1]")), "{res}");
            assert!(s(&res["error"]).contains("lab-github"), "{res}");
        }
        let mut d = out["domains"].clone();
        d.as_array_mut().unwrap().push(json!({"id": "studio", "label": "lab-github"}));
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": d}));
        assert_eq!((c, res["field"].as_str()), (400, Some("domains[4]")), "{res}");
        assert_eq!((std::fs::read(r.join("config/domains.json")).unwrap(), std::fs::read(r.join("config/sources.json")).unwrap()), before);
    }

    #[test]
    fn new_connections_get_the_root_locale_default_labels() {
        let dir = setup();
        let r = dir.path();
        write_j(r, "config/runtime.json", json!({"locale": "en"}));
        crate::runtime::forget_locale(r);
        let cfg = get(r).unwrap();
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "feishu", "workspace": "side", "config": {}}, {"kind": "dingtalk", "workspace": "company", "config": {}}]}));
        assert_eq!(c, 200, "{out}");
        let disk = util::read_json(&r.join("config/sources.json"));
        assert_eq!((&disk["connections"][0]["label"], &disk["connections"][1]["label"]), (&json!("Feishu"), &json!("DingTalk")));
    }

    #[test]
    fn a_domain_used_only_by_an_extra_connection_cannot_be_removed() {
        let dir = setup();
        let r = dir.path();
        let cfg = get(r).unwrap();
        let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
        let mut list = out["connections"].clone();
        list.as_array_mut().unwrap().remove(0);
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
        assert_eq!((c, conn_ids(&out)), (200, vec![("oss".into(), "company".into(), false)]), "{out}");
        let mut d = out["domains"].clone();
        d.as_array_mut().unwrap().retain(|x| x["id"] != "company");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": d}));
        assert_eq!((c, res["code"].as_str()), (409, Some("in_use")), "{res}");
    }

    #[test]
    fn saves_that_do_not_touch_sources_leave_the_file_byte_identical() {
        let dir = setup();
        let r = dir.path();
        let raw = b"{\"version\":2,\"connections\":[{\"id\":\"nova-github\",\"kind\":\"github\",\"workspace\":\"side\",\"config\":{}}],\"wechat\":{\"enabled\":false}}";
        util::atomic_write(&r.join("config/sources.json"), raw).unwrap();
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        d[0]["label"] = json!("Globex Inc");
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d, "wechat_routing": [{"workspace": "company", "chat_keywords": ["globex"]}]}));
        assert_eq!(c, 200, "{out}");
        // An unchanged connections list (as the console echoes it) also writes nothing.
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": out["connections"], "wechat": {"enabled": false}}));
        assert_eq!(c, 200, "{out}");
        assert_eq!(std::fs::read(r.join("config/sources.json")).unwrap(), raw);
    }

    #[test]
    fn reply_style_round_trips_and_is_not_written_when_unset() {
        let dir = setup();
        let r = dir.path();
        let file = || std::fs::read(r.join("config/domains.json")).unwrap();
        let save = |f: &dyn Fn(&mut Value)| {
            let cfg = get(r).unwrap();
            let mut d = cfg["domains"].clone();
            f(&mut d);
            sv(r, json!({"expected_versions": cfg["versions"], "domains": d}))
        };
        // Normalize the hand-written fixture once; setting and clearing the field then restores the same bytes.
        assert_eq!(save(&|d| d[0]["label"] = json!("Globex Inc")).0, 200);
        let plain = file();
        assert!(!String::from_utf8_lossy(&plain).contains("reply_style") && get(r).unwrap()["domains"][0].get("reply_style").is_none());
        let (c, out) = save(&|d| d[0]["reply_style"] = json!("  对客户客气一点\r\n不用感叹号 \n"));
        assert_eq!((c, &out["domains"][0]["reply_style"]), (200, &json!("对客户客气一点\n不用感叹号")), "{out}");
        // Kept by a save about something else.
        let description = get(r).unwrap()["domains"][1]["description"].clone();
        assert_eq!(save(&|d| d[1]["description"] = json!("x")).0, 200);
        assert_eq!(get(r).unwrap()["domains"][0]["reply_style"], "对客户客气一点\n不用感叹号");
        assert_eq!(save(&|d| d[1]["description"] = description.clone()).0, 200);
        for bad in [json!("长".repeat(crate::config::MAX_REPLY_STYLE_CHARS + 1)), json!(["x"])] {
            let (c, out) = save(&|d| d[0]["reply_style"] = bad.clone());
            assert_eq!((c, &out["field"]), (400, &json!("domains[0].reply_style")), "{out}");
        }
        assert_eq!(save(&|d| d[0]["reply_style"] = json!(" ")).0, 200);
        assert_eq!(file(), plain);
    }

    const PARITY_CHATS: &[(&str, &str)] = &[("Nova 群", ""), ("tester", "sd2 is slow"), ("tester", "canvas"), ("Globex 研发", "deploy"), ("someone", "nova launch"),
        ("someone", ""), ("", "urgent"), ("家人", "晚饭"), ("legacy noise", "x")];
    fn parity(r: &Path, chats: &[(String, String)]) -> usize {
        let reg = crate::todos::Todos::new(r).registry().unwrap();
        let bytes = std::fs::read(rules::path(r)).unwrap();
        let old: Value = serde_json::from_slice(&bytes).unwrap();
        let view = routing_view(&old, &reg);
        // Rebuilding from the view gives the same document (and so the same bytes when it was written by Zeno).
        let rebuilt = build_routing(&view, &old, &reg).ok().unwrap().0;
        assert!(same_json(&rebuilt, &old));
        // Force the slow path too: a changed-then-restored list must classify identically.
        let mut moved = view.clone();
        moved.as_array_mut().unwrap().iter_mut().for_each(|e| { e.as_object_mut().unwrap().remove("is_default"); });
        let slow = build_routing(&json!(moved), &json!({"ignore_chats": old["ignore_chats"].clone(), "default_bucket": old["default_bucket"].clone(), "buckets": {}}), &reg).ok().unwrap().0;
        let (a, b) = (rules::compile(&old).unwrap(), rules::compile(&slow).unwrap());
        for (chat, content) in chats {
            let msg = json!({"chat_name": chat, "content": content});
            let (x, y) = (rules::classify(r, &msg, &a, false).unwrap(), rules::classify(r, &msg, &b, false).unwrap());
            let dom = |v: &Value| rules::resolve_domain(&reg, &s(&v["domain"]));
            assert_eq!((dom(&x), &x["ignored"]), (dom(&y), &y["ignored"]), "{chat}/{content}");
        }
        view.as_array().unwrap().len()
    }

    #[test]
    fn wechat_routing_round_trips_and_classifies_like_buckets() {
        let dir = setup();
        let r = dir.path();
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "ignore_chats": ["legacy"], "x_note": "keep",
            "buckets": {"Globex": {"domain": "公司", "chat_keywords": ["globex"], "content_keywords": ["urgent"]},
                        "Nova": {"domain": "nova", "chat_keywords": ["nova"], "scoped_rules": [{"chat_keywords": ["re:^tester$"], "content_keywords": ["re:^sd\\d"]}]},
                        "私聊": {"domain": "personal"}}}));
        let chats: Vec<_> = PARITY_CHATS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        assert_eq!(parity(r, &chats), 3);
        // The save path: unchanged → no write; a new rule gets a unique name from the workspace label; buckets are
        // stably sorted by workspace (registry order), the list order kept within a workspace, and the reorder noticed.
        let cfg = get(r).unwrap();
        let before = std::fs::read(rules::path(r)).unwrap();
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": cfg["wechat_routing"]}));
        assert_eq!((c, std::fs::read(rules::path(r)).unwrap() == before), (200, true), "{out}");
        let mut list = cfg["wechat_routing"].as_array().unwrap().clone();
        list.insert(0, json!({"workspace": "nova", "chat_keywords": ["studio"]}));
        list.push(json!({"workspace": "副业", "content_keywords": ["canvas"]}));
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": list}));
        assert_eq!(c, 200, "{out}");
        let disk = util::read_json(&rules::path(r));
        assert_eq!(keys(&disk["buckets"]), ["Globex", "副业（Nova）", "Nova", "副业（Nova） 2", "私聊"]);
        assert!(out["notices"].to_string().contains("按工作区顺序重新排列"), "{out}");
        assert_eq!((&disk["ignore_chats"], &disk["x_note"], &disk["default_bucket"], &disk["buckets"]["Globex"]["domain"]), (&json!(["legacy"]), &json!("keep"), &json!("私聊"), &json!("公司")));
        assert_eq!(out["wechat_routing"].as_array().unwrap().iter().filter(|e| e["is_default"] == true).map(|e| s(&e["bucket"])).collect::<Vec<_>>(), ["私聊"]);
        // A default outside the default workspace falls back to the default rule; two defaults are an error.
        let mut list = out["wechat_routing"].as_array().unwrap().clone();
        list.iter_mut().for_each(|e| e["is_default"] = json!(e["bucket"] == "Nova"));
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list.clone()}));
        assert_eq!((c, &util::read_json(&rules::path(r))["default_bucket"]), (200, &json!("私聊")), "{out}");
        list[3]["is_default"] = json!(true);
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list.clone()}));
        assert_eq!((c, res["field"].as_str()), (400, Some("wechat_routing[3].is_default")), "{res}");
        list[2]["is_default"] = json!(false);
        list[2]["chat_keywords"] = json!(["re:("]);
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list.clone()}));
        assert_eq!((c, res["field"].as_str()), (400, Some("wechat_routing[2].chat_keywords")), "{res}");
        list[2]["workspace"] = json!("nope");
        let (c, res) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list}));
        assert_eq!((c, res["field"].as_str()), (400, Some("wechat_routing[2].workspace")), "{res}");
        // Without any rule for the default workspace, a default bucket is created.
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": [{"workspace": "company", "chat_keywords": ["globex"]}]}));
        assert_eq!(c, 200, "{out}");
        let disk = util::read_json(&rules::path(r));
        assert_eq!((keys(&disk["buckets"]), &disk["default_bucket"]), (vec!["公司（Globex）".to_string(), "个人 / 私聊".into()], &json!("个人 / 私聊")));
    }

    #[test]
    fn wechat_routing_saves_keep_domain_order_and_echoes_of_an_unsorted_file_write_nothing() {
        let dir = setup();
        let r = dir.path();
        // Written by the old behaviour (list order kept): personal before company.
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "buckets": {
            "私聊": {"domain": "personal", "chat_keywords": ["team"]}, "Globex": {"domain": "company", "chat_keywords": ["team a"]}}}));
        let before = std::fs::read(rules::path(r)).unwrap();
        let cfg = get(r).unwrap();
        // GET shows file order (what classification does); echoing it writes nothing and never re-sorts.
        assert_eq!(cfg["wechat_routing"].as_array().unwrap().iter().map(|e| s(&e["bucket"])).collect::<Vec<_>>(), ["私聊", "Globex"]);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": cfg["wechat_routing"]}));
        assert!(c == 200 && std::fs::read(rules::path(r)).unwrap() == before && !out["notices"].to_string().contains("重新排列"), "{out}");
        // A real edit writes domain order and says so.
        let mut list = cfg["wechat_routing"].as_array().unwrap().clone();
        list[1]["chat_keywords"] = json!(["team a", "globex"]);
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": list}));
        assert!(c == 200 && out["notices"].to_string().contains("重新排列"), "{out}");
        assert_eq!(keys(&util::read_json(&rules::path(r))["buckets"]), ["Globex", "私聊"]);
        // The console's way: it sends the list of an unsorted file already sorted by workspace; still noticed.
        write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "buckets": {
            "私聊": {"domain": "personal", "chat_keywords": ["team"]}, "Globex": {"domain": "company", "chat_keywords": ["team a"]}}}));
        let cfg = get(r).unwrap();
        let mut list = cfg["wechat_routing"].as_array().unwrap().clone();
        list.reverse();
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": list}));
        assert!(c == 200 && out["notices"].to_string().contains("重新排列"), "{out}");
        assert_eq!(keys(&util::read_json(&rules::path(r))["buckets"]), ["Globex", "私聊"]);
        // Already in domain order: a save neither reorders nor notices.
        let mut list = out["wechat_routing"].as_array().unwrap().clone();
        list[0]["chat_keywords"] = json!(["globex"]);
        let (c, out) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list}));
        assert!(c == 200 && !out["notices"].to_string().contains("重新排列"), "{out}");
    }

    /// Parity on a temp copy of a data root's config (read-only source, no network):
    /// `ZENO_PARITY_ROOT=<root> cargo test parity_on_a_real_root -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn parity_on_a_real_root() {
        let Ok(src) = std::env::var("ZENO_PARITY_ROOT").map(PathBuf::from) else { return };
        let dir = tempfile::tempdir().unwrap();
        for rel in ["config/domains.json", "config/sources.json", "inbox/wechat/buckets.json"] {
            if src.join(rel).is_file() { util::atomic_write(&dir.path().join(rel), &std::fs::read(src.join(rel)).unwrap()).unwrap(); }
        }
        // The console echoing both unchanged lists writes nothing.
        let (sources_before, buckets_before) = (util::read(&dir.path().join("config/sources.json")).unwrap(), std::fs::read(rules::path(dir.path())).unwrap());
        let cfg = get(dir.path()).unwrap();
        let (c, out) = save(dir.path(), &json!({"expected_versions": cfg["versions"], "connections": cfg["connections"], "wechat_routing": cfg["wechat_routing"]})).unwrap();
        assert_eq!(c, 200, "{}", out["error"]);
        assert!(util::read(&dir.path().join("config/sources.json")).unwrap() == sources_before && std::fs::read(rules::path(dir.path())).unwrap() == buckets_before);
        assert!(!dir.path().join("state/backups").exists());
        let raw = util::read_json(&dir.path().join("inbox/wechat/buckets.json"));
        // Samples: every keyword as a chat name and as content, plus neutral text.
        let mut chats: Vec<(String, String)> = vec![("".into(), "".into()), ("zzz".into(), "zzz".into())];
        for b in raw["buckets"].as_object().unwrap().values() {
            for k in ["chat_keywords", "content_keywords"] {
                for kw in b[k].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|k| !k.starts_with("re:")) {
                    chats.push((kw.into(), "".into()));
                    chats.push(("zzz".into(), kw.into()));
                }
            }
            for sr in b["scoped_rules"].as_array().into_iter().flatten() {
                let first = |k: &str| sr[k].as_array().and_then(|a| a.iter().filter_map(Value::as_str).find(|k| !k.starts_with("re:"))).unwrap_or("").to_string();
                chats.push((first("chat_keywords"), first("content_keywords")));
            }
        }
        let n = parity(dir.path(), &chats);
        let same_bytes = json_bytes(&raw) == std::fs::read(dir.path().join("inbox/wechat/buckets.json")).unwrap();
        println!("parity: {n} routing entries, {} sample chats, file is Zeno-formatted: {same_bytes}, {} connections echoed unchanged", chats.len(), cfg["connections"].as_array().map_or(0, Vec::len));
    }
}
