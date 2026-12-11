//! Brief parsing and local approve / reject / snooze effects.
use crate::{
    api::error,
    brief_schema::{self, BriefHorizonItem, BriefStructured},
    config::Domains,
    i18n,
    todos::{self, Todos},
    util::{self, Lock, Result, first, replace, s},
};
use chrono::{Duration, Local, NaiveDate};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Line-level parser for the numbered items of a needs-decision section (shared by the Markdown and JSON routes,
/// so both produce byte-identical titles / bullets and therefore identical decision keys).
struct TriageLines<'a> { reg: &'a Domains, items: Vec<Value>, current: bool }
impl<'a> TriageLines<'a> {
    fn new(reg: &'a Domains) -> Self { Self { reg, items: Vec::new(), current: false } }
    fn line(&mut self, line: &str) {
        if let Some(m) = first(r"^(\d+)\.\s+\*\*(.+?)\*\*\s*$", line.trim()) {
            let title_raw = m.groups[2].trim();
            let (mut domain, mut tag, mut priority) = (Value::Null, String::new(), String::new());
            for cap in util::matches(r"`?\[([^\[\]`·•]+?)\s*[·•]\s*(P[0-3])\]`?", title_raw) {
                let cand = cap.groups[1].trim();
                let resolved = self.reg.resolve(cand);
                if resolved.is_some() || cand.eq_ignore_ascii_case("wechat") {
                    (tag, priority, domain) = (cand.into(), cap.groups[2].clone(), json!(resolved));
                    break;
                }
            }
            let title = replace(r"`?\[[^\]]+\]`?\s*", title_raw, "").trim().to_string();
            let idx = m.groups[1].parse::<usize>().unwrap_or(0);
            self.items.push(json!({"index":idx,"domain":domain,"domain_tag":tag,"priority":priority,"title":title,"bullets":[]}));
            self.current = true;
        } else if self.current && let Some(bullet) = line.trim().strip_prefix("- ") {
            self.items.last_mut().unwrap()["bullets"].as_array_mut().unwrap().push(json!(bullet.trim()));
        }
    }
}

/// Decision keys, matched todos and recorded decisions for parsed queue items.
fn resolve_items(store: &Todos, mut items: Vec<Value>, date: &str) -> Result<Vec<Value>> {
    let decision_doc = store.decision_history()?;
    let keys = todos::decision_keys(&items);
    for (item, key) in items.iter_mut().zip(keys) {
        let mut text = s(&item["title"]);
        for b in item["bullets"].as_array().unwrap() {
            text.push('\n');
            text.push_str(&s(b));
        }
        let sources = todos::source_ids(&text);
        let dom = item["domain"].as_str();
        let matched = dom.map(|d| store.find_best_source(d, &sources, &s(&item["title"]), &text)).transpose()?.flatten();
        item["decision"] = todos::resolve_decision_from_doc(&decision_doc, date, &key, dom, matched.as_ref());
        item["source_ids"] = json!(sources);
        item["key"] = json!(key);
        item["todo_id"] = json!(matched.map(|v| v.id));
    }
    Ok(items)
}

/// Markdown route of the approve / reject queue: numbered items under any needs-decision heading
/// (`【待确认】`, `Needs decision`, … — see [`i18n::is_needs_decision_heading`]). Used for briefs without a
/// trusted v3 sidecar (legacy, hand-written or Markdown-mode briefs).
pub fn parse(root: &Path, raw: &str, date: &str) -> Result<Vec<Value>> {
    let store = Todos::new(root);
    let reg = store.registry()?;
    let (mut parser, mut in_triage) = (TriageLines::new(&reg), false);
    for line in util::lines(raw) {
        if let Some(h) = line.strip_prefix("## ") {
            (in_triage, parser.current) = (i18n::is_needs_decision_heading(h), false);
            continue;
        }
        if in_triage { parser.line(&line); }
    }
    resolve_items(&store, parser.items, date)
}

/// JSON route: queue items from a trusted sidecar's `triage`, re-using the exact lines `render_markdown` wrote
/// for them so decision keys match the Markdown route; the structured domain id wins over tag resolution.
fn parse_structured(root: &Path, doc: &BriefStructured, date: &str) -> Result<Vec<Value>> {
    let store = Todos::new(root);
    let reg = store.registry()?;
    let mut parser = TriageLines::new(&reg);
    for line in brief_schema::render_triage_lines(doc, &reg, brief_schema::doc_locale(doc)) { parser.line(&line); }
    let mut items = parser.items;
    for (item, entry) in items.iter_mut().zip(&doc.triage) {
        if let Some(d) = entry.domain.as_deref().and_then(|d| reg.resolve(d)) { item["domain"] = json!(d); }
    }
    resolve_items(&store, items, date)
}

/// The approve / reject queue of a daily brief: from `structured.triage` when the sidecar is trusted and v3+
/// (language-neutral), otherwise parsed from the Markdown.
pub fn triage_items(root: &Path, raw: &str, date: &str) -> Result<Vec<Value>> {
    match pinned_sidecar(root, raw, date) {
        Some(doc) if doc.version >= 3 => parse_structured(root, &doc, date),
        _ => parse(root, raw, date),
    }
}

pub fn is_daily_brief_name(name: &str) -> bool { util::is_match(r"^\d{4}-\d{2}-\d{2}\.md$", name) }
pub fn is_weekly_brief_name(name: &str) -> bool { util::is_match(r"^weekly-\d{4}-W\d{2}\.md$", name) }
pub fn valid_brief_date(day: &str) -> bool {
    (day.len() == 10 && NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok())
        || util::is_match(r"^weekly-\d{4}-W(?:0[1-9]|[1-4]\d|5[0-3])$", day)
}
pub fn sidecar_path(root: &Path, day: &str) -> PathBuf { root.join("briefs").join(format!("{day}.json")) }
fn md_path(root: &Path, day: &str) -> PathBuf { root.join("briefs").join(format!("{day}.md")) }
fn validate_day(day: &str) -> Result<&str> {
    let day = day.trim();
    if valid_brief_date(day) { Ok(day) } else { Err("date 必须为 YYYY-MM-DD 或 weekly-YYYY-Www 格式".into()) }
}

/// The structured sidecar of `date`, if it is a supported version and still pinned to exactly this Markdown.
fn pinned_sidecar(root: &Path, raw: &str, date: &str) -> Option<BriefStructured> {
    let bytes = util::read(&sidecar_path(root, date)).ok()?;
    let mut doc = serde_json::from_slice::<BriefStructured>(&bytes).ok()?;
    let supported = (brief_schema::MIN_SIDECAR_VERSION..=brief_schema::SCHEMA_VERSION).contains(&doc.version);
    (supported && doc.md_sha256.as_deref() == Some(util::sha256(raw, 64).as_str())).then(|| { doc.inferred = false; doc })
}

pub fn load_structured(root: &Path, raw: &str, date: &str, triage_items: &[Value]) -> Result<BriefStructured> {
    if let Some(doc) = pinned_sidecar(root, raw, date) { return Ok(doc); }
    let reg = Todos::new(root).registry()?;
    Ok(brief_schema::parse_legacy_markdown(&reg, raw, date, triage_items))
}

fn norm_horizon_title(s: &str) -> String {
    s.replace("**", "").replace('`', "").chars()
        .filter(|c| !c.is_whitespace() && !"，。、；：！？「」“”（）()[]".contains(*c))
        .collect::<String>().to_lowercase()
}

pub fn enrich_horizon_from_todos(root: &Path, brief_date: &str, doc: &mut BriefStructured) {
    let Ok(start) = NaiveDate::parse_from_str(brief_date, "%Y-%m-%d") else { return };
    let (end, store) = (start + Duration::days(30), Todos::new(root));
    let Ok(reg) = store.registry() else { return };
    for d in &reg.domains {
        let Ok(open_todos) = store.list(&d.id, false) else { continue };
        for t in open_todos {
            let (false, false, Some(raw_due)) = (t.done, t.rejected, t.due.as_deref()) else { continue };
            let Some(date_part) = raw_due.get(..10) else { continue };
            if NaiveDate::parse_from_str(date_part, "%Y-%m-%d").is_ok_and(|dt| dt >= start && dt <= end) {
                let clean_title = util::clean(&t.text.replace("**", "").replace('`', ""));
                let norm_t = norm_horizon_title(&clean_title);
                let dup = doc.horizon.iter().any(|h| {
                    if h.domain.as_deref() != Some(d.id.as_str()) || h.date != date_part { return false; }
                    if !t.source_ids.is_empty() && h.source_ids.iter().any(|id| t.source_ids.contains(id)) { return true; }
                    let norm_h = norm_horizon_title(&h.title);
                    let (pt, ph): (String, String) = (norm_t.chars().take(6).collect(), norm_h.chars().take(6).collect());
                    !pt.is_empty() && !ph.is_empty() && (norm_h.contains(&pt) || norm_t.contains(&ph))
                });
                if !dup {
                    let time = if t.due_has_time { raw_due.get(11..16).unwrap_or("").into() } else { String::new() };
                    doc.horizon.push(BriefHorizonItem {
                        date: date_part.into(), time, domain: Some(d.id.clone()), title: clean_title,
                        note: t.priority.clone().unwrap_or_default(), source_ids: t.source_ids.clone(),
                    });
                }
            }
        }
    }
    doc.horizon.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.time.cmp(&b.time)));
    doc.horizon.truncate(12);
}

pub fn write_markdown(root: &Path, day: &str, markdown: &str) -> Result<Value> {
    // Brief 【待确认】 items surface in the console's top-bar reminder bell & Today cockpit, not in the Zeno chat.
    let day = validate_day(day)?;
    let (out, _lock) = (md_path(root, day), Lock::acquire(root, "brief-write.lock")?);
    let body = format!("{}\n", markdown.trim());
    util::atomic_write(&out, body.as_bytes())?;
    let sidecar = sidecar_path(root, day);
    if sidecar.is_file() { let _ = std::fs::remove_file(sidecar); }
    Ok(json!({"ok": true, "path": out, "bytes": body.len(), "mode": "markdown"}))
}

pub fn write_structured(root: &Path, day: &str, structured_val: &Value, merge_domain: Option<&str>) -> Result<Value> {
    // Brief 【待确认】 items surface in the console's top-bar reminder bell & Today cockpit, not in the Zeno chat.
    let day = validate_day(day)?;
    let _lock = Lock::acquire(root, "brief-write.lock")?;
    let reg = Todos::new(root).registry()?;
    // Briefs are rendered in the root's locale unless the caller (or the doc being re-written) names one.
    let mut structured_val = structured_val.clone();
    if structured_val.is_object() && structured_val["lang"].as_str().and_then(i18n::Locale::parse).is_none() {
        structured_val["lang"] = json!(crate::runtime::locale(root).as_str());
    }
    let incoming = brief_schema::validate_and_normalize(&reg, &structured_val, day)?;
    let lang = incoming.lang.clone();
    let out_md = md_path(root, day);
    let (mut doc, merged_dom) = if let Some(raw_dom) = merge_domain.map(str::trim).filter(|s| !s.is_empty()) {
        let resolved = reg.resolve(raw_dom).ok_or_else(|| format!("未知域：{raw_dom}"))?;
        let existing = if out_md.is_file() {
            let raw = util::read_text(&out_md)?;
            load_structured(root, &raw, day, &triage_items(root, &raw, day)?)?
        } else {
            BriefStructured { title: brief_schema::default_title(brief_schema::doc_locale(&incoming), "daily", day), ..Default::default() }
        };
        (brief_schema::merge_domain(existing, incoming, &resolved, &reg)?, Some(resolved))
    } else { (incoming, None) };
    (doc.version, doc.lang) = (brief_schema::SCHEMA_VERSION, lang);
    let md = format!("{}\n", brief_schema::render_markdown(&doc, &reg, brief_schema::doc_locale(&doc)));
    doc.md_sha256 = Some(util::sha256(&md, 64));
    doc.inferred = false;
    let json_path = sidecar_path(root, day);
    util::atomic_write(&out_md, md.as_bytes())?;
    util::write_typed(&json_path, &doc)?;
    Ok(json!({
        "ok": true, "path": out_md, "json_path": json_path, "bytes": md.len(), "mode": "structured",
        "merged_domain": merged_dom, "triage_count": doc.triage.len(), "domains_count": doc.domains.len(),
    }))
}

/// Replaces the first `## {alias}` section (up to the next `## ` heading) in `markdown` with `## {heading}` + body,
/// or appends it at the end.
fn with_section(markdown: &str, heading: &str, aliases: &[&str], body: &str) -> String {
    let h2 = format!("## {heading}");
    let lines: Vec<&str> = markdown.lines().collect();
    let section = format!("{h2}\n\n{}", body.trim());
    let is_target = |l: &str| l.trim().strip_prefix("## ").is_some_and(|h| h.trim() == heading || aliases.contains(&h.trim()));
    let Some(start) = lines.iter().position(|l| is_target(l)) else { return format!("{}\n\n{section}\n", markdown.trim_end()); };
    let end = lines.iter().enumerate().skip(start + 1).find(|(_, l)| l.starts_with("## ")).map_or(lines.len(), |(i, _)| i);
    let (head, tail) = (lines[..start].join("\n"), lines[end..].join("\n"));
    let mut out = format!("{}\n\n{section}\n", head.trim_end());
    if !tail.trim().is_empty() { out.push_str(&format!("\n{}\n", tail.trim_end())); }
    out
}

/// Deterministic, rhythm-owned section of an existing brief (e.g. the weekly 记忆体检): replaced in place on re-runs.
/// A structured sidecar that matched the old markdown is re-pinned to the new text. `Ok(false)` when the brief does
/// not exist (the model did not write it).
pub fn upsert_section(root: &Path, day: &str, heading: &str, body: &str) -> Result<bool> { upsert_section_as(root, day, heading, &[], body) }

/// [`upsert_section`] for a section with `headings` = [zh-CN, en] spellings: written in the root's locale, and an
/// existing section in either spelling is replaced in place (no duplicate after a locale switch).
pub fn upsert_localized_section(root: &Path, day: &str, headings: &[&'static str; 2], body: &str) -> Result<bool> {
    upsert_section_as(root, day, i18n::pick_alias(crate::runtime::locale(root), headings), headings, body)
}

fn upsert_section_as(root: &Path, day: &str, heading: &str, aliases: &[&str], body: &str) -> Result<bool> {
    let day = validate_day(day)?;
    let _lock = Lock::acquire(root, "brief-write.lock")?;
    let path = md_path(root, day);
    if !path.is_file() { return Ok(false); }
    let raw = util::read_text(&path)?;
    let next = with_section(&raw, heading, aliases, body);
    if next == raw { return Ok(true); }
    let sidecar = sidecar_path(root, day);
    let pinned = util::read_typed::<BriefStructured>(&sidecar).ok().flatten().filter(|d| d.md_sha256.as_deref() == Some(util::sha256(&raw, 64).as_str()));
    util::atomic_write(&path, next.as_bytes())?;
    if let Some(mut doc) = pinned {
        doc.md_sha256 = Some(util::sha256(&next, 64));
        util::write_typed(&sidecar, &doc)?;
    }
    Ok(true)
}

fn scan_briefs(root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>) {
    let (mut daily, mut weekly, mut other) = (Vec::new(), Vec::new(), Vec::new());
    for entry in std::fs::read_dir(root.join("briefs")).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "md") { continue; }
        let name = path.file_name().unwrap().to_string_lossy();
        if is_daily_brief_name(&name) { daily.push(path); }
        else if is_weekly_brief_name(&name) { weekly.push(path); }
        else { other.push(path); }
    }
    for list in [&mut daily, &mut weekly, &mut other] { list.sort_by(|a, b| b.cmp(a)); }
    (daily, weekly, other)
}

fn load_brief(root: &Path, path: &Path, is_daily: bool, enrich: bool) -> Result<(String, String, Vec<Value>, BriefStructured)> {
    let raw = util::read_text(path)?;
    let date = path.file_stem().unwrap().to_string_lossy().into_owned();
    let triage = if is_daily { triage_items(root, &raw, &date)? } else { vec![] };
    let mut structured = load_structured(root, &raw, &date, &triage)?;
    if enrich { enrich_horizon_from_todos(root, &date, &mut structured); }
    Ok((raw, date, triage, structured))
}

pub fn latest(root: &Path) -> Result<Value> {
    let (daily, weekly, other) = scan_briefs(root);
    let Some(path) = daily.first().or_else(|| other.first()).or_else(|| weekly.first()) else {
        return Ok(json!({"filename":"","raw":"","triage_items":[],"structured":Value::Null,"history":[],"weekly_history":[]}));
    };
    let filename = path.file_name().unwrap().to_string_lossy().into_owned();
    let is_daily = is_daily_brief_name(&filename);
    let (raw, date, triage_items, structured) = load_brief(root, path, is_daily, is_daily)?;
    let names = |v: &[PathBuf], n: usize| -> Vec<_> { v.iter().take(n).map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect() };
    Ok(json!({
        "filename": filename, "date": date, "raw": raw, "triage_items": triage_items,
        "structured": structured, "history": names(&daily, 20), "weekly_history": names(&weekly, 12),
    }))
}

pub fn read_file(root: &Path, raw_name: &str) -> Result<(u16, Value)> {
    let trimmed = raw_name.trim();
    let filename = if trimmed.ends_with(".md") { trimmed.to_string() } else { format!("{trimmed}.md") };
    let is_weekly = is_weekly_brief_name(&filename);
    if !is_weekly && !is_daily_brief_name(&filename) {
        return Ok(error(400, "简报文件名无效（应为 YYYY-MM-DD.md 或 weekly-YYYY-Www.md）"));
    }
    let path = root.join("briefs").join(&filename);
    if !path.is_file() { return Ok(error(404, format!("brief not found: {filename}"))); }
    let is_latest_daily = !is_weekly && scan_briefs(root).0.first().and_then(|p| p.file_name()).is_some_and(|n| n == filename.as_str());
    let (raw, date, triage_items, structured) = load_brief(root, &path, !is_weekly, is_latest_daily)?;
    Ok((200, json!({
        "ok": true, "filename": filename, "date": date, "is_weekly": is_weekly,
        "raw": raw, "triage_items": triage_items, "structured": structured,
    })))
}

pub fn decide(root: &Path, payload: &Value) -> Result<(u16, Value)> {
    let (date, key, decision) = (s(&payload["date"]).trim().to_string(), s(&payload["key"]).trim().to_string(), s(&payload["decision"]).trim().to_lowercase());
    if !["approved", "rejected", "later"].contains(&decision.as_str()) {
        return Ok(error(400, "decision 必须为 approved / rejected / later"));
    }
    let path = md_path(root, &date);
    if !util::is_match(r"^\d{4}-\d{2}-\d{2}$", &date) || !path.is_file() {
        return Ok(error(404, format!("brief not found: {date}")));
    }
    // Serializes decisions for source-less items too, so simultaneous approvals cannot duplicate them.
    let _lock = Lock::acquire(root, "brief-decisions.lock")?;
    let Some(item) = triage_items(root, &util::read_text(&path)?, &date)?.into_iter().find(|v| v["key"] == key) else {
        return Ok(error(404, format!("待确认条目不存在：{key}")));
    };
    let store = Todos::new(root);
    let Some(raw_domain) = item["domain"].as_str() else {
        let tags = store.registry()?.domains.iter().map(|d| d.brief_tag.as_str()).collect::<Vec<_>>().join(" / ");
        return Ok(error(400, format!("该条目缺少可识别的域标签（{tags}），无法落盘")));
    };
    // Decisions are only ever recorded under a registered, canonical domain id.
    let Some(canonical) = store.lookup(raw_domain)? else {
        return Ok(error(400, format!("未知域「{raw_domain}」：不在域注册表中，拍板未落盘")));
    };
    let domain = canonical.as_str();
    let ids: Vec<_> = item["source_ids"].as_array().unwrap().iter().map(s).collect();
    let mut matched = item["todo_id"].as_str().filter(|v| !v.is_empty()).map(|tid| store.get(domain, tid)).transpose()?.flatten();
    if matched.is_none() {
        let bullets = item["bullets"].as_array().map(|a| a.iter().map(s).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        matched = store.find_best_source(domain, &ids, &s(&item["title"]), &format!("{}\n{bullets}", s(&item["title"])))?;
    }
    if matched.is_none() && item["decision"]["domain"] == domain && !s(&item["decision"]["todo_id"]).is_empty() {
        matched = store.get(domain, &s(&item["decision"]["todo_id"]))?;
    }
    let mut todo = matched.as_ref().map(|t| json!(t));
    let change = match decision.as_str() {
        "approved" => match &matched {
            Some(it) if !it.done && it.section_key != Some("active") => Some(store.update(domain, &it.id, &json!({"move_to_section": "active"}))?),
            Some(_) => None,
            None => {
                let src = ids.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(" · ");
                let loc = crate::runtime::locale(root);
                let tag = if loc == i18n::Locale::En { "Needs decision " } else { "【待确认】" };
                let child = format!("{}{tag}{date} #{}{}", i18n::child_prefix(loc, i18n::SOURCE_PREFIXES), item["index"], if src.is_empty() { String::new() } else { format!(" · {src}") });
                Some(store.add(domain, "active", &s(&item["priority"]), &s(&item["title"]), &json!({"children": [child]}))?)
            }
        },
        "rejected" => matched.as_ref().map(|it| store.update(domain, &it.id, &json!({"rejected": true}))).transpose()?,
        "later" => {
            let tomorrow = (Local::now() + Duration::days(1)).format("%Y-%m-%dT09:00").to_string();
            matched.as_ref().map(|it| store.update(domain, &it.id, &json!({"snooze": tomorrow}))).transpose()?
        }
        _ => unreachable!(),
    };
    if let Some(changed) = change {
        if changed["ok"] != true { return Ok((if changed["code"] == "conflict" { 409 } else { 400 }, changed)); }
        todo = changed.get("todo").filter(|v| !v.is_null()).cloned();
    }
    store.record_decision(&date, &key, &decision, &s(&item["title"]), Some(domain), todo.as_ref().and_then(|t| t["id"].as_str()))?;
    let mut preexec = Value::Null;
    if decision == "approved" && payload["trigger_preexec"] == true
        && (root.join("config/brain.json").is_file() || root.join("config/llm.json").is_file())
        && let Some(tid) = todo.as_ref().and_then(|t| t["id"].as_str())
        && let Ok(res) = crate::artifacts::trigger_preexec(root, domain, tid, "decision_approved", None, None)
    { preexec = res; }
    Ok((200, json!({"ok": true, "decision": decision, "key": key, "todo": todo, "preexec": preexec})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    #[test]
    fn decision_is_idempotent_and_domain_scoped() {
        let root = util::test_root();
        util::atomic_write(&root.path().join("briefs/2026-12-05.md"), "## 【待确认】\n1. **`[Personal · P1]` Native task**\n   - 来源 `wx3:999`\n".as_bytes()).unwrap();
        let p = json!({"date":"2026-12-05","key":"wx3:999","decision":"approved"});
        assert_eq!((decide(root.path(), &p).unwrap().0, decide(root.path(), &p).unwrap().0), (200, 200));
        assert_eq!(Todos::new(root.path()).list("personal", true).unwrap().len(), 1);
        assert_eq!(decide(root.path(), &json!({"date":"2026-12-05","key":"wx3:999","decision":"rejected"})).unwrap().1["todo"]["rejected"], true);
    }

    #[test]
    fn decisions_only_record_registered_canonical_domains() {
        let root = root_with_domains(json!([
            {"id": "personal", "label": "Personal", "is_default": true},
            {"id": "family", "label": "家庭", "isolation": "strict"},
            {"id": "studio", "label": "Studio", "aliases": ["side"], "brief_tag": "Studio", "isolation": "strict"}
        ]));
        let store = Todos::new(root.path());
        assert!(store.record_decision("2026-12-05", "k1", "approved", "t", Some("bogus"), None).unwrap_err().contains("unknown domain"));
        assert_eq!(store.record_decision("2026-12-05", "k2", "later", "t", Some("side"), None).unwrap()["domain"], "studio");
        assert_eq!(store.record_decision("2026-12-05", "k3", "rejected", "t", Some("family"), None).unwrap()["domain"], "family");
        assert!(store.decisions("2026-12-05").unwrap().get("k1").is_none());
        util::atomic_write(&root.path().join("briefs/2026-12-05.md"), "## 【待确认】\n1. **`[side · P1]` 报价确认**\n   - 来源 `wx3:777`\n".as_bytes()).unwrap();
        let (code, body) = decide(root.path(), &json!({"date":"2026-12-05","key":"wx3:777","decision":"later"})).unwrap();
        assert_eq!((code, store.decisions("2026-12-05").unwrap()["wx3:777"]["domain"].clone()), (200, json!("studio")), "{body}");
    }

    #[test]
    fn upsert_section_appends_then_replaces_in_place() {
        let root = util::test_root();
        let r = root.path();
        assert!(!upsert_section(r, "weekly-2026-W49", "记忆体检", "- a").unwrap(), "missing brief is left alone");
        util::atomic_write(&r.join("briefs/weekly-2026-W49.md"), b"# Weekly\n\n## Summary\n- week\n").unwrap();
        assert!(upsert_section(r, "weekly-2026-W49", "记忆体检", "- a 1").unwrap());
        let read = || util::read_text(&r.join("briefs/weekly-2026-W49.md")).unwrap();
        assert_eq!(read(), "# Weekly\n\n## Summary\n- week\n\n## 记忆体检\n\n- a 1\n");
        util::atomic_write(&r.join("briefs/weekly-2026-W49.md"), format!("{}\n## Next\n- n\n", read()).as_bytes()).unwrap();
        upsert_section(r, "weekly-2026-W49", "记忆体检", "- a 2").unwrap();
        assert_eq!(read(), "# Weekly\n\n## Summary\n- week\n\n## 记忆体检\n\n- a 2\n\n## Next\n- n\n");
    }

    #[test]
    fn latest_prefers_daily_over_weekly_and_read_file_blocks_traversal() {
        let root = util::test_root();
        util::atomic_write(&root.path().join("briefs/2026-12-05.md"), b"# Daily\n\n## Personal\n- item\n").unwrap();
        util::atomic_write(&root.path().join("briefs/weekly-2026-W49.md"), b"# Weekly\n\n## Summary\n- week\n").unwrap();
        let l = latest(root.path()).unwrap();
        assert_eq!((&l["filename"], &l["weekly_history"]), (&json!("2026-12-05.md"), &json!(["weekly-2026-W49.md"])));
        let (code, wk) = read_file(root.path(), "weekly-2026-W49.md").unwrap();
        assert_eq!((code, wk["is_weekly"].clone(), read_file(root.path(), "../secrets.md").unwrap().0), (200, json!(true), 400));
    }

    #[test]
    fn write_structured_writes_md_and_json_and_manual_md_edit_invalidates_sidecar() {
        let root = util::test_root();
        let res = write_structured(root.path(), "2026-12-06", &json!({
            "headline": "工作域平稳，个人域专注账单核对", "takeaways": ["今日重点核对个人账单"],
            "sources": [{"label": "微信", "status": "ok", "delta": "+5"}],
            "fyi": [{"domain": "personal", "topic": "水电账单已出", "outcome": "待核对"}],
            "horizon": [{"date": "2026-12-12", "domain": "personal", "title": "家庭聚餐"}],
            "triage": [{"domain": "personal", "priority": "P1", "title": "核对账单", "source_ids": ["wx3:888"]}],
            "domains": [{"domain": "personal", "status": "attention", "highlights": [{"kind": "new", "title": "核对账单"}]}]
        }), None).unwrap();
        assert_eq!((&res["ok"], &res["mode"]), (&json!(true), &json!("structured")));
        assert!(root.path().join("briefs/2026-12-06.md").is_file() && root.path().join("briefs/2026-12-06.json").is_file());
        let l1 = latest(root.path()).unwrap();
        assert_eq!((&l1["history"], &l1["structured"]["version"], &l1["structured"]["inferred"]), (&json!(["2026-12-06.md"]), &json!(brief_schema::SCHEMA_VERSION), &json!(false)));
        assert_eq!((&l1["structured"]["headline"], &l1["structured"]["fyi"][0]["topic"]), (&json!("工作域平稳，个人域专注账单核对"), &json!("水电账单已出")));
        util::atomic_write(&root.path().join("briefs/2026-12-06.md"), "# Custom Edited Brief\n\n> 今日定调：手工修订\n\n## 个人重点\n- 新增：手动补录\n".as_bytes()).unwrap();
        let l2 = latest(root.path()).unwrap();
        assert_eq!((&l2["structured"]["inferred"], &l2["structured"]["title"], &l2["structured"]["headline"]), (&json!(true), &json!("Custom Edited Brief"), &json!("手工修订")));
    }

    #[test]
    fn enrich_horizon_from_todos_adds_upcoming_open_and_dedups_and_skips_closed() {
        let root = root_with_domains(json!([{"id": "personal", "label": "个人", "short_label": "个人", "brief_tag": "个人", "todo_file": "todos/personal.md", "is_default": true}]));
        util::atomic_write(&root.path().join("todos/personal.md"), concat!(
            "- [ ] [P1] 预约体检复查 `due:2026-12-10` `wx3:101`\n- [ ] [P1] 已在简报里的日程 `due:2026-12-12` `wx3:202`\n",
            "- [ ] [P2] 看房预约 `due:2026-12-20`\n- [x] [P1] 已完成旧任务 `due:2026-12-11`\n",
            "- [ ] [P2] 已拒绝任务 `status:rejected` `due:2026-12-11`\n- [ ] [P1] 已过期任务 `due:2026-12-03`\n- [ ] [P2] 超出30天远期任务 `due:2027-02-01`\n"
        ).as_bytes()).unwrap();
        write_structured(root.path(), "2026-12-04", &json!({"headline": "历史简报", "domains": [{"domain": "personal", "status": "quiet"}]}), None).unwrap();
        write_structured(root.path(), "2026-12-06", &json!({
            "headline": "今日定调",
            "horizon": [{"date": "2026-12-12", "domain": "personal", "title": "已有相同源 ID 日程", "source_ids": ["wx3:202"]}, {"date": "2026-12-20", "domain": "personal", "title": "看房预约（小林确认）"}],
            "domains": [{"domain": "personal", "status": "quiet"}]
        }), None).unwrap();
        let horizon = latest(root.path()).unwrap()["structured"]["horizon"].as_array().unwrap().clone();
        let titles: Vec<&str> = horizon.iter().filter_map(|h| h["title"].as_str()).collect();
        assert_eq!(horizon.len(), 3, "unexpected horizon items: {horizon:?}");
        assert!(titles.iter().any(|t| t.contains("预约体检复查")));
        for ex in ["已完成", "已拒绝", "已过期", "超出30天"] { assert!(!titles.iter().any(|t| t.contains(ex))); }
        let (code, old_res) = read_file(root.path(), "2026-12-04.md").unwrap();
        assert_eq!((code, old_res["structured"]["horizon"].as_array().unwrap().len()), (200, 0));
    }

    #[test]
    fn cross_day_decisions_inherit_approved_and_rejected_but_not_later_or_sibling_todos() {
        let root = util::test_root();
        let store = Todos::new(root.path());
        util::atomic_write(&store.path("personal"), concat!(
            "# 个人待办\n\n## 🔴 待确认\n",
            "- [ ] `[P2]` **12月25日签租房合同** `due:2026-12-25`\n  - 来源 `wx3:345` · `wx3:835`\n",
            "- [ ] `[P2]` **12月20日看房** `due:2026-12-20`\n  - 来源 `wx3:345` · `wx3:571`\n",
            "- [ ] `[P2]` **昨日稍后项**\n  - 来源 `wx3:601`\n- [x] `[P2]` **昨日驳回项** `status:rejected`\n  - 来源 `wx3:701`\n\n",
            "## 🟡 进行中\n- [ ] `[P1]` **测试员画布费用**\n  - 来源 `wx3:901` · `wx3:902`\n\n## ✅ 近期已完成\n"
        ).as_bytes()).unwrap();
        let list = store.list("personal", true).unwrap();
        let id_of = |kw: &str| list.iter().find(|t| t.text.contains(kw)).unwrap().id.clone();
        for (k, dec, title, kw) in [("wx3:345","approved","看房合并项","12月25日"),("wx3:901","approved","测试员画布费用","测试员画布费用"),("wx3:601","later","昨日稍后项","昨日稍后项"),("wx3:701","rejected","昨日驳回项","昨日驳回项")] {
            store.record_decision("2026-12-05", k, dec, title, Some("personal"), Some(&id_of(kw))).unwrap();
        }
        let md = "## 【待确认】\n1. **`[Personal · P2]` 12月20日看房**\n   - **背景**：看房（`due:2026-12-20`）\n   - **来源**：微信（`wx3:345` / `wx3:571`）\n2. **`[Personal · P1]` 测试员画布费用**\n   - **来源**：微信（`wx3:902` / `wx3:901`）\n3. **`[Personal · P2]` 昨日稍后项**\n   - **来源**：微信（`wx3:601`）\n4. **`[Personal · P2]` 昨日驳回项**\n   - **来源**：微信（`wx3:701`）\n";
        let items = parse(root.path(), md, "2026-12-06").unwrap();
        assert_eq!(items[0]["todo_id"], id_of("12月20日"));
        assert!(items[0]["decision"].is_null() && items[2]["decision"].is_null());
        assert_eq!((&items[1]["todo_id"], &items[1]["decision"]["decision"], &items[1]["decision"]["inherited_from"]), (&json!(id_of("测试员画布费用")), &json!("approved"), &json!("2026-12-05")));
        assert_eq!((&items[3]["decision"]["decision"], &items[3]["decision"]["inherited_from"]), (&json!("rejected"), &json!("2026-12-05")));
    }

    fn triage_fixture() -> Value {
        json!({
            "headline": "h", "domains": [{"domain": "work", "status": "attention"}, {"domain": "personal", "status": "quiet"}],
            "triage": [
                {"domain": "work", "priority": "P0", "title": "确认发版窗口", "status_tag": "今日行程", "due": "2026-12-09", "background": "周四发版", "suggestion": "回复法务", "source_label": "飞书群", "source_ids": ["om_1"]},
                {"domain": "personal", "priority": "P1", "title": "周六看场地", "source_ids": ["wx3:111"]},
                {"domain": "personal", "priority": "P2", "title": "周日试菜", "source_ids": ["wx3:111"]},
                {"domain": "personal", "title": "无来源事项 [备注]", "ai_preexec": "起草清单"}
            ]
        })
    }
    fn keys(items: &[Value]) -> Vec<(Value, Value, Value)> { items.iter().map(|i| (i["key"].clone(), i["domain"].clone(), i["title"].clone())).collect() }

    #[test]
    fn structured_queue_keys_match_markdown_keys_in_both_locales() {
        for (locale, heading) in [(None, "## 【待确认】（按紧急度与风险排序）"), (Some("en"), "## Needs decision (by urgency and risk)")] {
            let root = root_with_domains(json!([{"id": "work", "label": "Work", "brief_tag": "Work", "isolation": "strict"}, {"id": "personal", "label": "Personal", "brief_tag": "Personal", "is_default": true}]));
            let r = root.path();
            if let Some(l) = locale { util::write_json(&r.join("config/runtime.json"), &json!({"locale": l})).unwrap(); }
            write_structured(r, "2026-12-08", &triage_fixture(), None).unwrap();
            let raw = util::read_text(&md_path(r, "2026-12-08")).unwrap();
            let doc = pinned_sidecar(r, &raw, "2026-12-08").expect("v3 sidecar pinned to the markdown");
            assert_eq!((doc.version, doc.lang.as_str(), raw.contains(heading)), (3, locale.unwrap_or("zh-CN"), true), "{raw}");
            let (from_json, from_md) = (parse_structured(r, &doc, "2026-12-08").unwrap(), parse(r, &raw, "2026-12-08").unwrap());
            assert_eq!(from_json.len(), 4);
            assert_eq!(keys(&from_json), keys(&from_md), "JSON route must produce the markdown route's keys ({locale:?})");
            assert_eq!(from_json, triage_items(r, &raw, "2026-12-08").unwrap());
            let k: Vec<String> = from_json.iter().map(|i| s(&i["key"])).collect();
            assert!(k[0] == "om_1" && k[1].starts_with("wx3:111|t:") && k[2].starts_with("wx3:111|t:") && k[1] != k[2] && k[3].starts_with("t:"), "{k:?}");
            // Approving through the (JSON-routed) queue creates a todo whose source child is in the root's locale.
            let (code, body) = decide(r, &json!({"date": "2026-12-08", "key": k[3], "decision": "approved"})).unwrap();
            assert_eq!(code, 200, "{body}");
            let child = s(&body["todo"]["children"][0]).trim_start_matches("- ").to_string();
            assert_eq!(child, if locale.is_some() { "Source: Needs decision 2026-12-08 #4" } else { "来源：【待确认】2026-12-08 #4" });
        }
    }

    #[test]
    fn localized_rhythm_section_replaces_either_spelling() {
        let root = util::test_root();
        let r = root.path();
        util::atomic_write(&r.join("briefs/weekly-2026-W49.md"), "# Weekly\n\n## 记忆体检\n\n- old\n\n## Next\n- n\n".as_bytes()).unwrap();
        util::write_json(&r.join("config/runtime.json"), &json!({"locale": "en"})).unwrap();
        assert!(upsert_localized_section(r, "weekly-2026-W49", &["记忆体检", "Memory check-up"], "- new").unwrap());
        assert_eq!(util::read_text(&r.join("briefs/weekly-2026-W49.md")).unwrap(), "# Weekly\n\n## Memory check-up\n\n- new\n\n## Next\n- n\n");
    }

    #[test]
    fn brief_write_does_not_post_triage_to_main_chat() {
        let root = root_with_domains(json!([{"id": "work", "label": "Work", "brief_tag": "Work", "isolation": "strict"}, {"id": "personal", "label": "Personal", "brief_tag": "Personal", "is_default": true}]));
        write_structured(root.path(), "2026-12-08", &json!({"headline": "今日", "triage": [{"domain": "work", "priority": "P1", "title": "确认发版窗口", "source_ids": ["om_1"]}, {"domain": "personal", "priority": "P2", "title": "回复房东", "source_ids": ["wx3:2"]}]}), None).unwrap();
        let (_, doc) = crate::chat::get_main_session(root.path()).unwrap();
        let msgs: Vec<crate::chat::ChatRecord> = serde_json::from_value(doc["session"]["messages"].clone()).unwrap();
        assert!(msgs.iter().all(|m| m.event_kind.as_deref() != Some("triage")));
    }
}
