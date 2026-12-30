//! Checks and normalises the submitted workspaces, connections, repositories and WeChat routing.
use super::{EditError, EditResult, MASK, invalid, norm_rel, obj, prefixed, views::routing_view};
use crate::{
    base::{config::Domains, i18n::Locale, rules, sources::{self, Connection}, util::{self, s}, wechat_policy},
    data::projects::{self, RepoEntry},
    channels::sync::plugin,
};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, path::Path};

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
pub(super) fn build_connections(client: &Value, known: &[Connection], reg: &Domains, locale: Locale) -> EditResult<Vec<Connection>> {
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

/// The console's full `repos` list → validated entries. `verify` holds commands that run on this machine, so it is
/// server-owned: a payload naming it is refused, and the stored one (with any unknown keys) of the entry `stored_path`
/// names is kept. An entry without `stored_path` is new.
pub(super) fn build_repos(client: &Value, stored: &[RepoEntry], old: &Domains, reg: &Domains) -> EditResult<Vec<RepoEntry>> {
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
        out.push(RepoEntry { workspace, name: text("name")?, path, keywords, about: text("about")?, cnb_repo: Some(text("cnb_repo")?).filter(|c| !c.is_empty()), edit_mode, ..Default::default() });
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
        (e.verify, e.extra, e.about) = (p.verify.clone(), p.extra.clone(), if list[i]["about"].is_null() { p.about.clone() } else { std::mem::take(&mut e.about) });
        // The console shows the directory name of an unnamed entry; echoing it back does not name the entry.
        if p.name.is_empty() && e.name == projects::repo_name("", &e.path) { e.name.clear(); }
    }
    let mut seen = HashSet::new();
    for (i, e) in out.iter().enumerate() {
        if !seen.insert((&e.workspace, projects::canonical_path(&e.path))) {
            return Err(invalid(format!("仓库路径「{}」在同一工作区里重复登记", e.path), format!("repos[{i}].path")));
        }
    }
    Ok(out)
}

/// The console's full `wechat_routing` list → a buckets.json document built on the stored raw `old` one: entries keep
/// their `bucket` name (new ones get a unique name from the workspace label), buckets are stably sorted by workspace
/// (registry order; list order is kept within a workspace — the same invariant every buckets.json write keeps),
/// unchanged entries keep their stored object verbatim and other keys (`ignore_chats`, …) stay. An unchanged list
/// returns `old` as stored (never re-sorted, so an echo never changes classification). Also returns the bucket names
/// in the submitted order.
pub(super) fn build_routing(client: &Value, old: &Value, reg: &Domains) -> EditResult<(Value, Vec<String>)> {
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
    let preferred = defaults.first().map_or_else(|| crate::base::config::default_bucket_name(old), |&i| names[i].clone());
    let default = rules::pick_default(&mut buckets, reg, &preferred);
    let mut out = if old.is_object() { old.clone() } else { json!({}) };
    out["default_bucket"] = json!(default);
    out["buckets"] = Value::Object(buckets);
    rules::normalize_fields(&out, reg, true, false).map_err(|(m, f)| invalid(format!("现有 buckets.json 无效：{m}"), prefixed("buckets", &f)))?;
    Ok((rules::sort_by_domain(&out, reg), names))
}

pub(super) fn bucket_order(doc: &Value) -> Vec<String> { doc["buckets"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default() }

pub(super) fn build_wechat(root: &Path, client: &Value, base: &Value) -> EditResult<Value> {
    let client = client.as_object().ok_or_else(|| invalid("wechat 必须是对象", "wechat"))?;
    let mut out = obj(base);
    for (k, v) in client {
        if v.is_null() { out.as_object_mut().unwrap().remove(k); }
        else if k == wechat_policy::migration::OLD_SECTION {
            // Stored, it would stand for a policy file that still has to be moved.
            return Err(invalid(format!("wechat.{k} 已移除：Zeno 不再自带微信读取功能，请刷新页面后重试"), format!("wechat.{k}")));
        } else if k == "plugin" {
            let patch = v.as_object().ok_or_else(|| invalid(format!("{k} 必须是对象"), format!("wechat.{k}")))?;
            let mut child = obj(&out[k]);
            for (key, value) in patch {
                if value.is_null() { child.as_object_mut().unwrap().remove(key); }
                else { child[key] = value.clone(); }
            }
            out[k] = child;
        } else { out[k] = v.clone(); }
    }
    for fd in sources::WECHAT_SCHEMA["fields"].as_array().unwrap() {
        let (key, typ) = (s(&fd["key"]), s(&fd["type"]));
        let value = match key.split_once('.') { Some((a, b)) => out.get(a).and_then(|v| v.get(b)), None => out.get(&key) };
        if let Some(value) = value {
            if key == "plugin.options" && !plugin::valid_options(value) { return Err(invalid(crate::base::i18n::t(root, "plugin.bad_options", &[]), "wechat.plugin.options")); }
            let ok = match typ.as_str() {
                "int" => value.as_i64().is_some_and(|n| n > 0),
                "enum" => fd["options"].as_array().unwrap().iter().any(|o| o["value"] != "" && o["value"] == *value),
                _ => field_type(value, &typ),
            };
            if !ok { return Err(invalid(format!("微信「{}」格式无效", s(&fd["label"])), format!("wechat.{key}"))); }
            let range = match key.as_str() { "plugin.lookback_hours_initial" => Some(plugin::LOOKBACK_HOURS), "plugin.max_messages_per_sync" => Some(plugin::MAX_MESSAGES), _ => None };
            if let Some((min, max)) = range && !value.as_i64().is_some_and(|n| (min..=max).contains(&n)) {
                return Err(invalid(crate::base::i18n::t(root, "plugin.range", &[("label", &s(&fd["label"])), ("min", &min.to_string()), ("max", &max.to_string())]), format!("wechat.{key}")));
            }
        }
    }
    // Only when this save switches it on: other settings stay editable if the program went missing.
    if client.get("plugin").is_some_and(|p| p["enabled"] == true) && !plugin::is_installed(root) { return Err(invalid(crate::base::i18n::t(root, "plugin.not_installed", &[]), "wechat.plugin.enabled")); }
    Ok(out)
}
