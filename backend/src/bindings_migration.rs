//! One-time migration of the two bindings that used to live outside their workspace: `config/projects.yaml` →
//! `config/repos.json`, and `config/events.json` `feishu_streams` → the `streams` of the matching Feishu connection in
//! `config/sources.json`. This is the only code that understands the old formats. Runs automatically at `zeno-server`
//! start (`settings_migration::run`, right after `sources_migration`) and by hand as
//! `zeno-runtime migrate-bindings [--apply]`.
//!
//! The two parts are independent: one that fails writes nothing and is reported. Log lines carry counts, workspace
//! ids, connection ids and event keys only, never a path, profile or command.
use crate::{
    config::Domains,
    projects::{self, LEGACY_FILE, REPOS_FILE, RepoEntry, RepoVerifyConfig},
    sources,
    todos::Todos,
    util::{self, Lock, Result, s},
};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::path::Path;

const SOURCES: &str = "config/sources.json";
const EVENTS: &str = "config/events.json";

/// Log lines (what changed) and warnings (what the owner has to look at) of a run.
#[derive(Default)]
pub struct Report { pub lines: Vec<String>, pub warnings: Vec<String> }

fn dump(v: &Value) -> Vec<u8> { let mut b = serde_json::to_vec_pretty(v).unwrap(); b.push(b'\n'); b }

/// Runs both parts under an already held `config.lock`; a part that cannot be migrated is an `Err` line in the second
/// value. `apply: false` only plans.
fn run_parts(root: &Path, apply: bool) -> (Report, Vec<String>) {
    let (mut rep, mut errors) = (Report::default(), vec![]);
    let reg = match Todos::new(root).registry() { Ok(r) => r, Err(e) => return (rep, vec![format!("工作区配置无效：{e}")]) };
    for (what, part) in [("本地仓库登记（projects.yaml）", migrate_repos as fn(&Path, &Domains, bool) -> Result<Report>), ("飞书实时事件（feishu_streams）", migrate_streams)] {
        match part(root, &reg, apply) {
            Ok(r) => { rep.lines.extend(r.lines); rep.warnings.extend(r.warnings); }
            Err(e) => errors.push(format!("{what}未迁移：{e}")),
        }
    }
    (rep, errors)
}

/// Applies the migration under an already held `config.lock` (server start); empty when nothing to do.
pub fn migrate_locked(root: &Path) -> Report {
    let (mut rep, errors) = run_parts(root, true);
    rep.warnings.extend(errors);
    rep
}

/// `zeno-runtime migrate-bindings`: prints the plan (dry-run by default); writes only when `apply`.
pub fn run(root: &Path, apply: bool) -> Result<String> {
    let _lock = Lock::acquire(root, "config.lock")?;
    let (rep, errors) = run_parts(root, apply);
    let mut out: Vec<String> = rep.lines;
    out.extend(rep.warnings.into_iter().map(|w| format!("注意：{w}")));
    if !errors.is_empty() { out.extend(errors); return Err(out.join("\n")); }
    out.push(match (out.is_empty(), apply) {
        (true, _) => format!("{REPOS_FILE} / {SOURCES}: 无需迁移"),
        (_, true) => "已写入；原文件备份于 state/backups/".into(),
        _ => "（预演：未写入任何文件；确认后加 --apply 执行）".into(),
    });
    Ok(out.join("\n") + "\n")
}

/// `projects.yaml` → `repos.json`: domains in registry order, entries in file order. The old file is removed only after
/// the new one was written and read back; its backup stays.
fn migrate_repos(root: &Path, reg: &Domains, apply: bool) -> Result<Report> {
    let mut rep = Report::default();
    let before = util::read(&root.join(LEGACY_FILE))?;
    if before.iter().all(u8::is_ascii_whitespace) { return Ok(rep); }
    if root.join(REPOS_FILE).exists() {
        return Err(format!("{LEGACY_FILE} 与 {REPOS_FILE} 同时存在，两个文件都未改动；只有 {REPOS_FILE} 会被读取，请核对后手动删除 {LEGACY_FILE}"));
    }
    let text = std::str::from_utf8(&before).map_err(|_| format!("{LEGACY_FILE} 不是 UTF-8 文本"))?;
    let raw = parse_legacy(text)?;
    for key in raw.keys().filter(|k| reg.resolve(k).is_none()) {
        rep.warnings.push(format!("{LEGACY_FILE}: 键「{key}」不是任何工作区，其下 {} 个仓库一直未生效，未迁移", raw[key].len()));
    }
    let mut list = vec![];
    for d in &reg.domains {
        for (key, entries) in raw.iter().filter(|(k, _)| reg.resolve(k).as_deref() == Some(d.id.as_str())) {
            for (i, e) in entries.iter().enumerate() {
                if e.path.is_empty() { rep.warnings.push(format!("{LEGACY_FILE}: 键「{key}」下第 {} 个仓库没有 path，一直未生效，未迁移", i + 1)); continue; }
                if !util::expand(&e.path).has_root() { return Err(format!("{LEGACY_FILE}: 键「{key}」下第 {} 个仓库的 path 不是绝对路径（或 ~/ 开头），请修正后重试", i + 1)); }
                let verify = e.verify.clone().filter(|v| !v.is_null()).filter(|v| {
                    let ok = v.is_object() && serde_json::from_value::<RepoVerifyConfig>(v.clone()).is_ok();
                    if !ok { rep.warnings.push(format!("{LEGACY_FILE}: 键「{key}」下第 {} 个仓库的 verify 格式无效，一直未生效，未迁移", i + 1)); }
                    ok
                });
                list.push(RepoEntry {
                    workspace: d.id.clone(), name: e.name.clone(), path: e.path.clone(), keywords: e.keywords.clone(),
                    cnb_repo: e.cnb_repo.clone(), edit_mode: e.edit_mode.clone(), verify, ..Default::default()
                });
            }
        }
    }
    let read = list.len();
    let list = projects::fold(list);
    let count = |id: &str| list.iter().filter(|e| e.workspace == id).count();
    let per: Vec<String> = reg.domains.iter().map(|d| (&d.id, count(&d.id))).filter(|(_, n)| *n > 0).map(|(id, n)| format!("{id} {n}")).collect();
    rep.lines.push(format!("{LEGACY_FILE} → {REPOS_FILE}：{} 个仓库{}；原文件（含注释）备份后移除", list.len(), if per.is_empty() { String::new() } else { format!("（{}）", per.join("，")) }));
    if read > list.len() { rep.lines.push(format!("  同一工作区内重复登记的 {} 个路径已合并", read - list.len())); }
    if list.is_empty() { rep.warnings.push(format!("{LEGACY_FILE} 里没有读到任何仓库；如果其中本应有登记，请对照 state/backups 里的备份在控制台补登")); }
    if !apply { return Ok(rep); }
    let doc = projects::repos_doc(&list, &Value::Null);
    util::backup(root, "projects.yaml", &before)?;
    util::atomic_write(&root.join(REPOS_FILE), &dump(&doc))?;
    match projects::load_repos(root, reg) {
        Ok(back) if back == list => {}
        got => {
            let _ = std::fs::remove_file(root.join(REPOS_FILE));
            return Err(format!("写入后校验失败（{}），已撤销", got.err().unwrap_or_else(|| "内容不一致".into())));
        }
    }
    std::fs::remove_file(root.join(LEGACY_FILE)).map_err(|e| format!("{REPOS_FILE} 已写入，但无法移除 {LEGACY_FILE}（{e}）；请手动删除"))?;
    Ok(rep)
}

/// `events.json` `feishu_streams` → `streams` of the Feishu connection of the same workspace and profile, else of the
/// only connection anywhere with that profile. An enabled entry without one stays where it is (nothing reads it) and
/// warns; a disabled one is dropped. sources.json is written first, so an interrupted run only repeats work.
fn migrate_streams(root: &Path, reg: &Domains, apply: bool) -> Result<Report> {
    // Writers of events.json hold this lock and take no config lock inside it.
    let _lock = Lock::acquire(root, "events-config.lock")?;
    let mut rep = Report::default();
    let events_before = util::read(&root.join(EVENTS))?;
    if events_before.is_empty() { return Ok(rep); }
    let mut events: Value = serde_json::from_slice(&events_before).map_err(|_| format!("{EVENTS} 不是合法 JSON，请先手动修复"))?;
    let Some(old) = events.get("feishu_streams").cloned() else { return Ok(rep) };
    let (mut sdoc, conns) = sources::load_connections(root, reg)?;
    let mut kept: Vec<Value> = vec![];
    let (mut moved, mut touched) = (0, false);
    for st in old.as_array().into_iter().flatten() {
        let (key, profile, on) = (s(&st["event_key"]).trim().to_string(), s(&st["profile"]).trim().to_string(), st["enabled"] == true);
        let mut new = json!({"event_key": key});
        for k in ["as", "enabled", "note"] { if !st[k].is_null() { new[k] = st[k].clone(); } }
        let valid = sources::validate_streams(&json!({"streams": [new]})).is_ok() && !profile.is_empty();
        let home = reg.resolve(&s(&st["domain"]));
        let with_profile: Vec<usize> = (0..conns.len()).filter(|&i| conns[i].kind == "feishu" && s(&conns[i].config["profile"]).trim() == profile).collect();
        let at = with_profile.iter().copied().find(|&i| home.as_deref() == Some(conns[i].workspace.as_str()))
            .or_else(|| (with_profile.len() == 1).then(|| with_profile[0])).filter(|_| valid);
        // An invalid key could be anything: name it only when it is one.
        let name = if sources::valid_event_key(&key) { key.as_str() } else { "（无效）" };
        let Some(i) = at else {
            if on {
                rep.warnings.push(format!("{EVENTS}: 已启用的飞书实时事件 {name} 没有对应的飞书连接（或内容无效），已停止接收；请在控制台「设置 → 数据源」的飞书连接里重新添加，然后从 {EVENTS} 删除它"));
                kept.push(st.clone());
            } else { rep.lines.push(format!("  停用的飞书实时事件 {name} 没有对应的飞书连接，已丢弃")); }
            continue;
        };
        let c = &conns[i];
        moved += 1;
        rep.lines.push(format!("  {name} → 连接 {}（工作区 {}）", c.id, c.workspace));
        if home.as_deref() != Some(c.workspace.as_str()) { rep.lines.push(format!("    原属工作区 {}：之后的事件写入 {}", home.as_deref().unwrap_or("（未知）"), c.workspace)); }
        if on && !c.enabled { rep.warnings.push(format!("飞书实时事件 {name} 已移到连接 {}，但该连接已停用，启用连接后才会接收", c.id)); }
        let config = &mut sdoc["connections"][i]["config"];
        if !config.is_object() { *config = json!({}); }
        if !config["streams"].is_array() { config["streams"] = json!([]); }
        let streams = config["streams"].as_array_mut().unwrap();
        match streams.iter_mut().find(|x| x["event_key"] == new["event_key"]) {
            Some(have) => {
                rep.lines.push(format!("    连接 {} 已有 {name}，保留{}的一条", c.id, if on && have["enabled"] != true { "启用" } else { "原有" }));
                if on && have["enabled"] != true { *have = new; touched = true; }
            }
            None => { streams.push(new); touched = true; }
        }
    }
    if kept.is_empty() { events.as_object_mut().unwrap().shift_remove("feishu_streams"); } else { events["feishu_streams"] = Value::Array(kept.clone()); }
    if events["feishu_streams"] == old { return Ok(rep); }
    rep.lines.insert(0, format!("{EVENTS} feishu_streams → {SOURCES} 飞书连接的 streams：{moved} 条移动，{} 条保留在原处", kept.len()));
    sources::parse(&sdoc, reg, SOURCES)?;
    if !apply { return Ok(rep); }
    if touched {
        util::backup(root, "sources", &util::read(&root.join(SOURCES))?)?;
        util::atomic_write(&root.join(SOURCES), &dump(&sdoc))?;
    }
    util::backup(root, "events", &events_before)?;
    util::atomic_write(&root.join(EVENTS), &dump(&events))?;
    Ok(rep)
}

// ---- The old projects.yaml: a JSON document, or the YAML subset its hand-written reader understood ----

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawProjectEntry {
    name: String, path: String, cnb_repo: Option<String>, keywords: Vec<String>,
    edit_mode: Option<String>,
    verify: Option<Value>,
    #[serde(skip)] verify_lines: Vec<(usize, String)>,
}

fn normalize_edit_mode(raw: &str) -> Option<String> {
    let m = raw.trim().to_ascii_lowercase();
    projects::EDIT_MODES.contains(&m.as_str()).then_some(m)
}

fn yaml_scalar(raw: &str) -> Value {
    let t = raw.trim();
    if t.starts_with('[') { return Value::Array(parse_inline_list(t).into_iter().map(Value::String).collect()); }
    if t.starts_with('{') && let Ok(v) = serde_json::from_str::<Value>(t) { return v; }
    match t { "true" => return Value::Bool(true), "false" => return Value::Bool(false), "null" | "~" => return Value::Null, _ => {} }
    if let Ok(n) = t.parse::<i64>() { return Value::from(n); }
    Value::String(unquote(t))
}
fn yaml_key(line: &str) -> Option<(&str, &str)> {
    if line.starts_with('"') || line.starts_with('\'') || line.starts_with('[') { return None; }
    if let Some(k) = line.strip_suffix(':') { return Some((k.trim(), "")); }
    line.find(": ").map(|i| (line[..i].trim(), line[i + 2..].trim()))
}
/// Tiny YAML subset for the `verify:` block: maps, scalars, inline lists, block lists of scalars or maps.
fn yaml_block(lines: &[(usize, String)]) -> Value {
    let Some((base, first)) = lines.first() else { return Value::Null };
    let base = *base;
    let mut i = 0;
    if first.starts_with("- ") || first == "-" {
        let mut items = vec![];
        while i < lines.len() {
            let (ind, line) = (&lines[i].0, lines[i].1.as_str());
            i += 1;
            if *ind != base || !(line.starts_with("- ") || line == "-") { continue; }
            let rest = line.trim_start_matches('-').trim();
            let mut child: Vec<(usize, String)> = vec![];
            if !rest.is_empty() { child.push((base + 2, rest.to_string())); }
            while i < lines.len() && lines[i].0 > base { child.push(lines[i].clone()); i += 1; }
            items.push(if child.len() == 1 && yaml_key(&child[0].1).is_none() { yaml_scalar(&child[0].1) } else { yaml_block(&child) });
        }
        return Value::Array(items);
    }
    let mut map = serde_json::Map::new();
    while i < lines.len() {
        let (ind, line) = (lines[i].0, lines[i].1.clone());
        i += 1;
        let Some((k, v)) = yaml_key(&line).filter(|_| ind <= base) else { continue };
        let mut child = vec![];
        while i < lines.len() && lines[i].0 > ind { child.push(lines[i].clone()); i += 1; }
        map.insert(unquote(k), if v.is_empty() { yaml_block(&child) } else { yaml_scalar(v) });
    }
    Value::Object(map)
}

fn unquote(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\''))) {
        if t.starts_with('"') && let Ok(s) = serde_json::from_str::<String>(t) { return s; }
        return t[1..t.len() - 1].into();
    }
    t.into()
}

fn split_unquoted(s: &str, sep: char) -> Vec<&str> {
    let (mut out, mut start, mut q, mut esc) = (vec![], 0, None, false);
    for (i, c) in s.char_indices() {
        if esc { esc = false; continue; }
        if q == Some('"') && c == '\\' { esc = true; continue; }
        if q.is_none() && (c == '"' || c == '\'') { q = Some(c); }
        else if q == Some(c) { q = None; }
        else if q.is_none() && c == sep { out.push(&s[start..i]); start = i + c.len_utf8(); }
    }
    out.push(&s[start..]);
    out
}

fn parse_inline_list(raw: &str) -> Vec<String> {
    let t = raw.trim();
    if t.is_empty() { return vec![]; }
    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(t) {
        return arr.into_iter().filter_map(|v| v.as_str().map(|s| s.trim().into())).filter(|s: &String| !s.is_empty()).collect();
    }
    let inner = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(t);
    split_unquoted(inner, ',').into_iter().map(unquote).filter(|v| !v.is_empty()).collect()
}

/// Entries per domain key as written, in file order. A document that starts like JSON must be the JSON form.
fn parse_legacy(text: &str) -> Result<IndexMap<String, Vec<RawProjectEntry>>> {
    #[derive(Deserialize, Default)] struct Dom { #[serde(default)] active_projects: Vec<RawProjectEntry> }
    #[derive(Deserialize, Default)] struct Doc { #[serde(default)] domains: Map<String, Value> }
    if !text.trim_start().starts_with('{') { return Ok(parse_yaml(text)); }
    // The parser's own message may quote a value.
    let doc: Doc = serde_json::from_str(text).map_err(|e| format!("{LEGACY_FILE} 第 {} 行附近不是合法 JSON，请先手动修复", e.line()))?;
    doc.domains.into_iter().map(|(k, d)| {
        let d: Dom = serde_json::from_value(d).map_err(|_| format!("{LEGACY_FILE}: 键「{k}」的内容不是有效的仓库登记，请先手动修复"))?;
        Ok((k, d.active_projects.into_iter().map(|mut e| {
            (e.name, e.path) = (e.name.trim().into(), e.path.trim().into());
            e.cnb_repo = e.cnb_repo.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            e.edit_mode = e.edit_mode.as_deref().and_then(normalize_edit_mode);
            e.keywords = e.keywords.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            e
        }).collect()))
    }).collect()
}

fn parse_yaml(text: &str) -> IndexMap<String, Vec<RawProjectEntry>> {
    let mut by_domain: IndexMap<String, Vec<RawProjectEntry>> = IndexMap::new();
    let (mut doms_i, mut cur_dom, mut dom_i, mut act_i, mut kw_i, mut verify_i) = (None, None::<String>, 0, None, None, None::<usize>);
    let mut cur: Option<RawProjectEntry> = None;
    let mut flush = |dom: &Option<String>, entry: &mut Option<RawProjectEntry>| {
        if let (Some(d), Some(mut e)) = (dom, entry.take()) && (!e.path.is_empty() || !e.name.is_empty()) {
            if !e.verify_lines.is_empty() { e.verify = Some(yaml_block(&std::mem::take(&mut e.verify_lines))); }
            by_domain.entry(d.clone()).or_default().push(e);
        }
    };
    for raw_line in text.lines() {
        let stripped = split_unquoted(raw_line, '#')[0];
        let trimmed = stripped.trim();
        if trimmed.is_empty() { continue; }
        let indent = stripped.len() - stripped.trim_start_matches([' ', '\t']).len();
        if let Some(vi) = verify_i {
            if indent > vi { if let Some(e) = cur.as_mut() { e.verify_lines.push((indent, trimmed.to_string())); } continue; }
            verify_i = None;
        }
        let Some(di) = doms_i else { if trimmed == "domains:" { doms_i = Some(indent); } continue; };
        if indent <= di && !trimmed.starts_with('-') { flush(&cur_dom, &mut cur); doms_i = None; continue; }
        if let Some(ki) = kw_i {
            if indent > ki && let Some(rest) = trimmed.strip_prefix("- ") {
                if let Some(e) = cur.as_mut() { let kw = unquote(rest); if !kw.is_empty() { e.keywords.push(kw); } }
                continue;
            }
            if indent <= ki { kw_i = None; }
        }
        if (cur_dom.is_none() || (indent <= dom_i && !trimmed.starts_with('-'))) && let Some(dk) = trimmed.strip_suffix(':') {
            flush(&cur_dom, &mut cur);
            let clean = unquote(dk);
            if !clean.is_empty() { (cur_dom, dom_i, act_i) = (Some(clean), indent, None); }
            continue;
        }
        let Some(ai) = act_i else { if cur_dom.is_some() && trimmed == "active_projects:" { act_i = Some(indent); } continue; };
        if indent <= ai && !trimmed.starts_with('-') {
            flush(&cur_dom, &mut cur);
            act_i = None;
            if indent <= dom_i && let Some(clean) = trimmed.strip_suffix(':').map(unquote).filter(|s| !s.is_empty()) {
                (cur_dom, dom_i) = (Some(clean), indent);
            }
            continue;
        }
        let field = if let Some(rest) = trimmed.strip_prefix("- ") { flush(&cur_dom, &mut cur); cur = Some(Default::default()); rest.trim() }
            else if trimmed == "-" { flush(&cur_dom, &mut cur); cur = Some(Default::default()); continue; }
            else { trimmed };
        if let Some((k, v)) = field.split_once(':') {
            let (key, val, e) = (k.trim(), v.trim(), cur.get_or_insert_with(Default::default));
            match key {
                "name" => e.name = unquote(val),
                "path" => e.path = unquote(val),
                "cnb_repo" | "repo" | "remote_repo" => { let s = unquote(val); if !s.is_empty() { e.cnb_repo = Some(s); } }
                "edit_mode" => e.edit_mode = normalize_edit_mode(&unquote(val)),
                "keywords" if val.is_empty() => kw_i = Some(indent),
                "verify" if val.is_empty() => verify_i = Some(indent),
                "verify" => e.verify = Some(yaml_scalar(val)),
                "keywords" => e.keywords = parse_inline_list(val),
                _ => {}
            }
        }
    }
    flush(&cur_dom, &mut cur);
    by_domain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn root() -> tempfile::TempDir {
        root_with_domains(json!([
            {"id": "work", "aliases": ["job"], "isolation": "strict"}, {"id": "side"}, {"id": "personal", "is_default": true}
        ]))
    }
    fn put(r: &Path, rel: &str, v: Value) { util::write_json(&r.join(rel), &v).unwrap(); }
    fn backups(r: &Path, name: &str) -> Vec<Vec<u8>> {
        std::fs::read_dir(r.join("state/backups")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{name}-"))).map(|e| std::fs::read(e.path()).unwrap()).collect()
    }
    fn feishu(id: &str, ws: &str, profile: &str, enabled: bool) -> Value { json!({"id": id, "kind": "feishu", "workspace": ws, "enabled": enabled, "config": {"profile": profile}}) }
    fn stream(domain: &str, profile: &str, key: &str, enabled: bool) -> Value { json!({"enabled": enabled, "domain": domain, "profile": profile, "event_key": key, "as": "bot", "note": key}) }

    const YAML: &str = r#"# project map
domains:
  personal:
    active_projects:
      - name: "blog"   # inline comment
        path: "~/code/blog"
        keywords:
          - 博客
          - "a # b"
  job:  # an alias
    # comment
    active_projects:
      - name: "svc-a"
        path: "/srv/svc-a"
        keywords: ["svc-a", "auth"]
        edit_mode: Direct
        verify:
          mode: "active"
          min_tier: "T2"  # comment
          require_design_first: false
          sensitive_paths: ["src/auth/**", "db/migrations/**"]
          gates:
            - name: "check"
              cmd: ["./scripts/check.sh", "--fast"]
              timeout_secs: 240
            - name: unit
              cmd: ["cargo", "test"]
          e2e_hint: "如需界面验证，可在本地起 dev 服务"
      - name: svc-b
        path: /srv/svc-b
        cnb_repo: org/svc-b
      - name: again
        path: /srv/svc-a
        keywords: [AUTH, extra]
      - name: nopath
  ghost:
    active_projects:
      - name: "x"
        path: "/srv/secret-place"
"#;

    #[test]
    fn projects_yaml_becomes_repos_json() {
        let dir = root();
        let r = dir.path();
        std::fs::write(r.join(LEGACY_FILE), YAML).unwrap();
        // The dry run says what would happen, and writes nothing.
        let out = run(r, false).unwrap();
        assert!(out.contains("3 个仓库（work 2，personal 1）") && out.contains("ghost") && out.contains("预演") && !out.contains("/srv"), "{out}");
        assert!(!r.join(REPOS_FILE).exists() && backups(r, "projects.yaml").is_empty());
        let rep = migrate_locked(r);
        assert_eq!(rep.warnings.len(), 2, "{:?}", rep.warnings);
        assert!(rep.lines.iter().chain(&rep.warnings).all(|l| !l.contains("/srv") && !l.contains("check.sh")));
        assert_eq!(util::read_json(&r.join(REPOS_FILE)), json!({"version": 1, "repos": [
            {"workspace": "work", "name": "svc-a", "path": "/srv/svc-a", "keywords": ["svc-a", "auth", "extra"], "edit_mode": "direct", "verify": {
                "mode": "active", "min_tier": "T2", "require_design_first": false, "sensitive_paths": ["src/auth/**", "db/migrations/**"],
                "gates": [{"name": "check", "cmd": ["./scripts/check.sh", "--fast"], "timeout_secs": 240}, {"name": "unit", "cmd": ["cargo", "test"]}],
                "e2e_hint": "如需界面验证，可在本地起 dev 服务"}},
            {"workspace": "work", "name": "svc-b", "path": "/srv/svc-b", "cnb_repo": "org/svc-b"},
            {"workspace": "personal", "name": "blog", "path": "~/code/blog", "keywords": ["博客", "a # b"]},
        ]}));
        assert!(!r.join(LEGACY_FILE).exists());
        assert_eq!(backups(r, "projects.yaml"), [YAML.as_bytes().to_vec()]);
        // Again: nothing to do.
        let before = std::fs::read(r.join(REPOS_FILE)).unwrap();
        let rep = migrate_locked(r);
        assert!(rep.lines.is_empty() && rep.warnings.is_empty() && run(r, true).unwrap().contains("无需迁移"));
        assert_eq!(std::fs::read(r.join(REPOS_FILE)).unwrap(), before);
    }

    #[test]
    fn projects_yaml_in_json_form_is_migrated_and_bad_input_is_left_alone() {
        let dir = root();
        let r = dir.path();
        put(r, LEGACY_FILE, json!({"domains": {"side": {"active_projects": [{"name": " s ", "path": "/srv/s", "keywords": [" k ", ""], "verify": {"min_tier": "T3"}}, {"name": "t", "path": "/srv/t", "verify": {"gates": 3}}]}}}));
        let rep = migrate_locked(r);
        assert!(rep.warnings.len() == 1 && rep.warnings[0].contains("verify"), "{:?}", rep.warnings);
        assert_eq!(util::read_json(&r.join(REPOS_FILE))["repos"], json!([
            {"workspace": "side", "name": "s", "path": "/srv/s", "keywords": ["k"], "verify": {"min_tier": "T3"}}, {"workspace": "side", "name": "t", "path": "/srv/t"}]));
        // Both files: neither is touched, every start says so.
        std::fs::write(r.join(LEGACY_FILE), YAML).unwrap();
        let before = std::fs::read(r.join(REPOS_FILE)).unwrap();
        let rep = migrate_locked(r);
        assert!(rep.lines.is_empty() && rep.warnings.len() == 1 && rep.warnings[0].contains("同时存在"), "{:?}", rep.warnings);
        assert!(std::fs::read(r.join(REPOS_FILE)).unwrap() == before && std::fs::read_to_string(r.join(LEGACY_FILE)).unwrap() == YAML);
        assert!(run(r, true).is_err());
        // Mistyped JSON or a relative path: an error, nothing written, and the readers keep refusing.
        std::fs::remove_file(r.join(REPOS_FILE)).unwrap();
        for bad in [r#"{"domains": {"side": {"active_projects": "x"}}}"#, "domains:\n  side:\n    active_projects:\n      - path: rel/dir\n"] {
            std::fs::write(r.join(LEGACY_FILE), bad).unwrap();
            assert_eq!(migrate_locked(r).warnings.len(), 1);
            assert!(!r.join(REPOS_FILE).exists() && std::fs::read_to_string(r.join(LEGACY_FILE)).unwrap() == bad);
            assert!(projects::list_by_domain(r).is_err());
        }
        // Comments only: an empty list, so the readers work again.
        std::fs::write(r.join(LEGACY_FILE), "# nothing yet\n").unwrap();
        assert_eq!(migrate_locked(r).warnings.len(), 1);
        assert_eq!(util::read_json(&r.join(REPOS_FILE))["repos"], json!([]));
    }

    #[test]
    fn feishu_streams_move_to_their_connections() {
        let dir = root();
        let r = dir.path();
        put(r, SOURCES, json!({"version": 2, "connections": [
            {"id": "work-github", "kind": "github", "workspace": "work", "enabled": false, "config": {}},
            feishu("work-feishu", "work", "acme", true), feishu("side-feishu", "side", "gig", false),
        ], "wechat": {"enabled": false}}));
        put(r, EVENTS, json!({"local_debounce_seconds": 9, "feishu_streams": [
            stream("job", "acme", "im.message.receive_v1", false), stream("work", "acme", "im.message.receive_v1", true), stream("work", "acme", "im.message.receive_v1", false),
            stream("personal", "gig", "im.chat.updated_v1", true),
            stream("work", "nobody", "im.gone_v1", false), stream("work", "nobody", "im.lost_v1", true), stream("work", "acme", "Bad Key", true),
        ]}));
        let (sources_before, events_before) = (std::fs::read(r.join(SOURCES)).unwrap(), std::fs::read(r.join(EVENTS)).unwrap());
        let out = run(r, false).unwrap();
        assert!(out.contains("4 条移动，2 条保留") && out.contains("im.lost_v1") && !out.contains("nobody") && !out.contains("Bad Key"), "{out}");
        assert_eq!((std::fs::read(r.join(SOURCES)).unwrap(), std::fs::read(r.join(EVENTS)).unwrap()), (sources_before.clone(), events_before.clone()));
        let rep = migrate_locked(r);
        // Unmatched enabled, invalid enabled, and one that landed on a disabled connection.
        assert_eq!(rep.warnings.len(), 3, "{:?}", rep.warnings);
        assert!(rep.lines.iter().any(|l| l.contains("im.gone_v1") && l.contains("丢弃")) && rep.lines.iter().any(|l| l.contains("原属工作区 personal")), "{:?}", rep.lines);
        let doc = util::read_json(&r.join(SOURCES));
        assert_eq!(doc["connections"][1]["config"], json!({"profile": "acme", "streams": [{"event_key": "im.message.receive_v1", "as": "bot", "enabled": true, "note": "im.message.receive_v1"}]}));
        assert_eq!(doc["connections"][2]["config"]["streams"].as_array().unwrap().len(), 1);
        assert_eq!(doc["wechat"], json!({"enabled": false}));
        let ev = util::read_json(&r.join(EVENTS));
        assert_eq!(ev, json!({"local_debounce_seconds": 9, "feishu_streams": [stream("work", "nobody", "im.lost_v1", true), stream("work", "acme", "Bad Key", true)]}));
        assert_eq!((backups(r, "sources"), backups(r, "events")), (vec![sources_before], vec![events_before]));
        // Again: only the warnings about what stays; no write, no new backup.
        let rep = migrate_locked(r);
        assert!(rep.lines.is_empty() && rep.warnings.len() == 2, "{:?}", rep.lines);
        assert_eq!((util::read_json(&r.join(EVENTS)), backups(r, "events").len()), (ev, 1));
    }

    #[test]
    fn stream_migration_is_repeatable_and_fails_without_writing() {
        let dir = root();
        let r = dir.path();
        // Interrupted after sources.json was written: the stream is already there, only events.json is left.
        let mut c = feishu("work-feishu", "work", "acme", true);
        c["config"]["streams"] = json!([{"event_key": "im.a_v1", "as": "bot", "enabled": true, "note": "im.a_v1"}]);
        put(r, SOURCES, json!({"version": 2, "connections": [c]}));
        put(r, EVENTS, json!({"feishu_streams": [stream("work", "acme", "im.a_v1", true)]}));
        let before = std::fs::read(r.join(SOURCES)).unwrap();
        assert!(migrate_locked(r).warnings.is_empty());
        assert_eq!((std::fs::read(r.join(SOURCES)).unwrap(), util::read_json(&r.join(EVENTS))), (before, json!({})));
        // An unreadable sources.json: a warning, events.json keeps everything; the repository part still ran.
        let events = json!({"feishu_streams": [stream("work", "acme", "im.a_v1", true)]});
        put(r, EVENTS, events.clone());
        std::fs::write(r.join(SOURCES), "{oops").unwrap();
        std::fs::write(r.join(LEGACY_FILE), YAML).unwrap();
        let rep = migrate_locked(r);
        assert!(rep.warnings.iter().any(|w| w.contains("feishu_streams")), "{:?}", rep.warnings);
        assert!(util::read_json(&r.join(EVENTS)) == events && r.join(REPOS_FILE).is_file());
        // An empty list just goes.
        put(r, SOURCES, json!({"version": 2, "connections": []}));
        put(r, EVENTS, json!({"feishu_streams": [], "x": 1}));
        assert!(migrate_locked(r).warnings.is_empty());
        assert_eq!(util::read_json(&r.join(EVENTS)), json!({"x": 1}));
    }
}
