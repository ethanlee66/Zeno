//! Reply-draft outbox (`state/outbox/<domain>/<id>.json`). Drafts only: never sends anything.
use crate::{
    brain::providers::redact_secrets,
    todos::Todos,
    util::{self, Lock, Result, s},
};
use chrono::{DateTime, Duration, FixedOffset, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const CHANNELS: &[&str] = &["wechat", "feishu", "other"];
pub const STATUSES: &[&str] = &["draft", "copied", "discarded"];
pub const MAX_TEXT_CHARS: usize = 4000;
pub const MAX_TO_CHARS: usize = 100;
const MAX_SOURCE_IDS: usize = 20;
const MAX_SOURCE_ID_CHARS: usize = 128;
const KEEP_PER_DOMAIN: usize = 200;
const KEEP_OPEN_DAYS: i64 = 30;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub domain: String,
    pub channel: String,
    pub to: String,
    pub text: String,
    #[serde(default)] pub intent: String,
    #[serde(default)] pub todo_id: Option<String>,
    #[serde(default)] pub source_ids: Vec<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default)]
pub struct NewDraft {
    pub domain: String, pub channel: String, pub to: String, pub text: String,
    pub intent: String, pub todo_id: Option<String>, pub source_ids: Vec<String>,
}

fn dir(root: &Path) -> PathBuf { root.join("state/outbox") }
fn draft_path(root: &Path, domain: &str, id: &str) -> PathBuf { dir(root).join(domain).join(format!("{id}.json")) }
fn lock(root: &Path) -> Result<Lock> { Lock::wait(&dir(root).join(".lock"), 5.0)?.ok_or_else(|| "outbox 正忙，请稍后重试".into()) }
pub fn valid_id(id: &str) -> bool { util::is_match(r"^od_[0-9a-f]{16}$", id) }
fn parse_time(raw: &str) -> Option<DateTime<FixedOffset>> { DateTime::parse_from_rfc3339(raw.trim()).ok() }
fn time_key(d: &Draft) -> (Option<i64>, &str) { (parse_time(&d.created_at).map(|t| t.timestamp_micros()), &d.id) }

pub(crate) fn resolve_domain(root: &Path, raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("all") { return Err("domain 必填且必须为单一已注册域".into()); }
    Todos::new(root).lookup(raw)?.ok_or_else(|| format!("未知域：{raw}"))
}

fn clean_text(raw: &str) -> Result<String> {
    let text = redact_secrets(raw);
    if text.is_empty() { return Err("text 不能为空".into()); }
    if text.chars().count() > MAX_TEXT_CHARS { return Err(format!("text 超过 {MAX_TEXT_CHARS} 字")); }
    Ok(text)
}

fn load_domain(root: &Path, domain: &str) -> Vec<Draft> {
    util::load_json_dir::<Draft>(&dir(root).join(domain))
        .into_iter().filter(|d| valid_id(&d.id) && d.domain == domain).collect()
}
fn domain_ids(root: &Path) -> Result<Vec<String>> {
    Ok(Todos::new(root).registry()?.domains.into_iter().map(|d| d.id).collect())
}
fn load_all(root: &Path) -> Result<Vec<Draft>> {
    Ok(domain_ids(root)?.iter().flat_map(|d| load_domain(root, d)).collect())
}

fn prune(root: &Path, domain: &str) {
    let mut rows = load_domain(root, domain);
    if rows.len() <= KEEP_PER_DOMAIN { return; }
    let cutoff = Local::now().fixed_offset() - Duration::days(KEEP_OPEN_DAYS);
    rows.sort_by(|a, b| time_key(a).cmp(&time_key(b)));
    let mut excess = rows.len() - KEEP_PER_DOMAIN;
    for d in rows {
        if excess == 0 { break; }
        let fresh_open = d.status == "draft" && parse_time(&d.created_at).is_none_or(|t| t > cutoff);
        if !fresh_open && std::fs::remove_file(draft_path(root, domain, &d.id)).is_ok() { excess -= 1; }
    }
}

fn sync_todo_draft_note(root: &Path, d: &Draft, copied: bool) {
    let Some(tid) = d.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty()) else { return };
    let note = match (crate::runtime::locale(root), copied) {
        (crate::i18n::Locale::En, true) => format!("Copied {} reply draft to \"{}\"", d.channel, d.to),
        (crate::i18n::Locale::En, false) => format!("Updated {} reply draft to \"{}\"", d.channel, d.to),
        (crate::i18n::Locale::ZhCn, true) => format!("已复制致「{}」的回复草稿", d.to),
        (crate::i18n::Locale::ZhCn, false) => format!("已更新致「{}」的回复草稿", d.to),
    };
    let _ = Todos::new(root).upsert_workbench_note(&d.domain, tid, &note);
}

pub fn create(root: &Path, input: NewDraft) -> Result<Draft> {
    let domain = resolve_domain(root, &input.domain)?;
    let channel = crate::api::choice(&input.channel, "channel", CHANNELS, "other")?.to_string();
    let to = util::clean(&input.to);
    if to.is_empty() { return Err("to 不能为空".into()); }
    if to.chars().count() > MAX_TO_CHARS { return Err(format!("to 超过 {MAX_TO_CHARS} 字")); }
    let text = clean_text(&input.text)?;
    let intent: String = redact_secrets(&input.intent).chars().take(MAX_TEXT_CHARS).collect();
    crate::domain_guard::enforce(root, "draft", &domain, &[&to, &text, &intent])?;
    let todo_id = input.todo_id.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if let Some(t) = &todo_id && !util::is_match(r"^[A-Za-z0-9_.:-]{1,64}$", t) { return Err("todo_id 格式无效".into()); }
    let mut source_ids: Vec<String> = vec![];
    for sid in input.source_ids.iter().map(|r| util::clean(r)).filter(|s| !s.is_empty()) {
        if source_ids.contains(&sid) { continue; }
        if sid.chars().count() > MAX_SOURCE_ID_CHARS { return Err("source_ids 单项过长".into()); }
        source_ids.push(sid);
    }
    if source_ids.len() > MAX_SOURCE_IDS { return Err(format!("source_ids 最多 {MAX_SOURCE_IDS} 项")); }
    let _lock = lock(root)?;
    let now = util::iso_now();
    let draft = Draft {
        id: format!("od_{}", &crate::mcp::binding::new_run_token()?[..16]),
        domain: domain.clone(), channel, to, text, intent, todo_id, source_ids,
        status: "draft".into(), created_at: now.clone(), updated_at: now,
    };
    util::write_typed(&draft_path(root, &draft.domain, &draft.id), &draft)?;
    prune(root, &domain);
    drop(_lock);
    sync_todo_draft_note(root, &draft, false);
    Ok(draft)
}

/// Creates or updates in place the active (`status == "draft"`) reply draft bound to `(input.domain, input.todo_id)`.
pub fn upsert_for_todo(root: &Path, input: NewDraft) -> Result<Draft> {
    let domain = resolve_domain(root, &input.domain)?;
    let todo_id = input.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty())
        .ok_or_else(|| "todo_id 必填".to_string())?.to_string();
    if !util::is_match(r"^[A-Za-z0-9_.:-]{1,64}$", &todo_id) { return Err("todo_id 格式无效".into()); }
    if Todos::new(root).get(&domain, &todo_id)?.is_none() {
        return Err(format!("todo_id {todo_id} 不属于域 {domain}"));
    }
    let channel = crate::api::choice(&input.channel, "channel", CHANNELS, "other")?.to_string();
    let to = util::clean(&input.to);
    if to.is_empty() { return Err("to 不能为空".into()); }
    if to.chars().count() > MAX_TO_CHARS { return Err(format!("to 超过 {MAX_TO_CHARS} 字")); }
    let text = clean_text(&input.text)?;
    let intent: String = redact_secrets(&input.intent).chars().take(MAX_TEXT_CHARS).collect();
    crate::domain_guard::enforce(root, "draft", &domain, &[&to, &text, &intent])?;
    let mut source_ids: Vec<String> = vec![];
    for sid in input.source_ids.iter().map(|r| util::clean(r)).filter(|s| !s.is_empty()) {
        if source_ids.contains(&sid) { continue; }
        if sid.chars().count() > MAX_SOURCE_ID_CHARS { return Err("source_ids 单项过长".into()); }
        source_ids.push(sid);
    }
    if source_ids.len() > MAX_SOURCE_IDS { return Err(format!("source_ids 最多 {MAX_SOURCE_IDS} 项")); }
    let existing_id = {
        let _lock = lock(root)?;
        let mut open: Vec<Draft> = load_domain(root, &domain).into_iter()
            .filter(|d| d.status == "draft" && d.todo_id.as_deref() == Some(todo_id.as_str()))
            .collect();
        open.sort_by(|a, b| time_key(b).cmp(&time_key(a)));
        open.first().map(|d| d.id.clone())
    };
    if let Some(id) = existing_id {
        let updated = mutate(root, &id, |d| {
            d.channel = channel;
            d.to = to;
            d.text = text;
            if !intent.is_empty() { d.intent = intent; }
            if !source_ids.is_empty() { d.source_ids = source_ids; }
            Ok(())
        })?;
        sync_todo_draft_note(root, &updated, false);
        return Ok(updated);
    }
    create(root, NewDraft { domain, channel, to, text, intent, todo_id: Some(todo_id), source_ids })
}

pub fn list(root: &Path, domain: Option<&str>, status: Option<&str>) -> Result<Vec<Draft>> {
    list_filtered(root, domain, status, None)
}

pub fn list_filtered(root: &Path, domain: Option<&str>, status: Option<&str>, todo_id: Option<&str>) -> Result<Vec<Draft>> {
    let status = status.map(str::trim).filter(|v| !v.is_empty())
        .map(|v| crate::api::choice(v, "status", STATUSES, "draft")).transpose()?;
    let todo_filter = todo_id.map(str::trim).filter(|v| !v.is_empty());
    let rows = match domain.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) if !d.eq_ignore_ascii_case("all") => load_domain(root, &resolve_domain(root, d)?),
        _ => load_all(root)?,
    };
    let mut out: Vec<Draft> = rows.into_iter()
        .filter(|d| status.is_none_or(|st| d.status == st))
        .filter(|d| todo_filter.is_none_or(|tid| d.todo_id.as_deref() == Some(tid)))
        .collect();
    out.sort_by(|a, b| time_key(b).cmp(&time_key(a)));
    Ok(out)
}

fn mutate(root: &Path, id: &str, f: impl FnOnce(&mut Draft) -> Result<()>) -> Result<Draft> {
    let id = id.trim();
    if !valid_id(id) { return Err("id 格式无效".into()); }
    let _lock = lock(root)?;
    let mut d = domain_ids(root)?.into_iter().find_map(|dom| {
        util::read_typed::<Draft>(&draft_path(root, &dom, id)).ok().flatten().filter(|d| d.id == id && d.domain == dom)
    }).ok_or_else(|| format!("草稿不存在：{id}"))?;
    f(&mut d)?;
    d.updated_at = util::iso_now();
    util::write_typed(&draft_path(root, &d.domain, &d.id), &d)?;
    Ok(d)
}

pub fn update_status(root: &Path, id: &str, status: &str) -> Result<Draft> {
    let st = crate::api::choice(status, "status", STATUSES, "draft")?;
    let updated = mutate(root, id, |d| { d.status = st.into(); Ok(()) })?;
    if st == "copied" { sync_todo_draft_note(root, &updated, true); }
    Ok(updated)
}

pub fn update_text(root: &Path, id: &str, text: &str) -> Result<Draft> {
    let text = clean_text(text)?;
    let dom_check = domain_ids(root)?;
    let target_dom = dom_check.into_iter().find(|dom| draft_path(root, dom, id.trim()).is_file());
    if let Some(dom) = target_dom.as_deref() {
        crate::domain_guard::enforce(root, "draft", dom, &[&text])?;
    }
    let updated = mutate(root, id, |d| {
        if d.status == "discarded" { return Err("草稿已丢弃，不能再编辑".into()); }
        d.text = text;
        Ok(())
    })?;
    sync_todo_draft_note(root, &updated, false);
    Ok(updated)
}

pub fn created_since(root: &Path, since_iso: &str) -> Vec<Draft> {
    let Some(since) = parse_time(since_iso) else { return vec![]; };
    let mut out: Vec<Draft> = load_all(root).unwrap_or_default().into_iter()
        .filter(|d| parse_time(&d.created_at).is_some_and(|t| t >= since)).collect();
    out.sort_by(|a, b| time_key(a).cmp(&time_key(b)));
    out
}

pub fn list_api(root: &Path, domain: &str, status: &str) -> Result<(u16, Value)> {
    list_api_filtered(root, domain, status, "")
}

pub fn list_api_filtered(root: &Path, domain: &str, status: &str, todo_id: &str) -> Result<(u16, Value)> {
    Ok(match list_filtered(root, Some(domain).filter(|d| !d.is_empty()), Some(status).filter(|v| !v.is_empty()), Some(todo_id).filter(|v| !v.is_empty())) {
        Ok(items) => (200, json!({"ok": true, "items": items})),
        Err(e) => (400, json!({"ok": false, "error": e})),
    })
}

pub fn update_api(root: &Path, body: &Value) -> Result<(u16, Value)> {
    let id = s(&body["id"]);
    let res = match (body["status"].is_string(), body["text"].is_string()) {
        (true, false) => update_status(root, &id, &s(&body["status"])),
        (false, true) => update_text(root, &id, &s(&body["text"])),
        _ => Err("必须且只能提供 status 或 text 之一".into()),
    };
    Ok(match res {
        Ok(draft) => (200, json!({"ok": true, "draft": draft})),
        Err(e) if e.starts_with("草稿不存在") => (404, json!({"ok": false, "error": e})),
        Err(e) => (400, json!({"ok": false, "error": e})),
    })
}

pub fn upsert_todo_api(root: &Path, body: &Value) -> Result<(u16, Value)> {
    let source_ids: Vec<String> = body["source_ids"].as_array().into_iter().flatten().map(s).collect();
    let input = NewDraft {
        domain: s(&body["domain"]),
        channel: if s(&body["channel"]).trim().is_empty() { "other".into() } else { s(&body["channel"]) },
        to: s(&body["to"]),
        text: s(&body["text"]),
        intent: s(&body["intent"]),
        todo_id: Some(s(&body["todo_id"])),
        source_ids,
    };
    Ok(match upsert_for_todo(root, input) {
        Ok(draft) => (200, json!({"ok": true, "draft": draft})),
        Err(e) => (400, json!({"ok": false, "error": e})),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn work_root() -> tempfile::TempDir {
        root_with_domains(json!([{"id":"work","aliases":["job"],"isolation":"strict"},{"id":"personal","is_default":true}]))
    }
    fn input(domain: &str, text: &str) -> NewDraft {
        NewDraft {
            domain: domain.into(), channel: "wechat".into(), to: "  张三\n ".into(), text: text.into(),
            intent: String::new(), todo_id: Some("t_abc123".into()), source_ids: vec!["wx3:1".into(), "wx3:1".into(), " ".into()],
        }
    }

    #[test]
    fn lifecycle_validation_redaction_and_prune() {
        let root = work_root();
        let r = root.path();
        let before = util::iso_now();
        let a = create(r, input("job", "明天下午三点可以")).unwrap();
        assert!(valid_id(&a.id) && a.domain == "work" && a.to == "张三" && a.source_ids == ["wx3:1"] && a.status == "draft");
        let b = create(r, input("personal", "好的")).unwrap();
        assert_eq!((list(r, None, None).unwrap().len(), list(r, Some("work"), None).unwrap()), (2, vec![a.clone()]));
        assert!(list(r, Some("work"), Some("copied")).unwrap().is_empty() && list(r, Some("nope"), None).is_err() && list(r, None, Some("sent")).is_err());
        assert_eq!(update_status(r, &a.id, "copied").unwrap().status, "copied");
        assert!(update_status(r, &a.id, "sent").is_err() && update_status(r, "od_0000000000000000", "copied").is_err() && update_status(r, "../x", "copied").is_err());
        assert_eq!(update_text(r, &b.id, "改成：周六见").unwrap().text, "改成：周六见");
        update_status(r, &b.id, "discarded").unwrap();
        assert!(update_text(r, &b.id, "again").is_err());
        assert!(created_since(r, &before).len() == 2 && created_since(r, "2999-01-01T00:00:00+08:00").is_empty() && created_since(r, "garbage").is_empty());
        assert_eq!((update_api(r, &json!({"id": a.id, "status": "draft", "text": "x"})).unwrap().0, update_api(r, &json!({"id": "od_0000000000000000", "status": "draft"})).unwrap().0), (400, 404));
        assert_eq!(list_api(r, "work", "").unwrap().1["items"].as_array().unwrap().len(), 1);
        for bad in [
            input("all", "x"), input("unknown", "x"), input("", "x"), input("work", "   "), input("work", &"字".repeat(MAX_TEXT_CHARS + 1)),
            NewDraft { to: "a".repeat(MAX_TO_CHARS + 1), ..input("work", "x") },
            NewDraft { channel: "email".into(), ..input("work", "x") },
            NewDraft { todo_id: Some("../t".into()), ..input("work", "x") },
        ] { assert!(create(r, bad).is_err()); }
        assert!(create(r, input("work", &"字".repeat(MAX_TEXT_CHARS))).is_ok());
        let d = create(r, input("work", "token: abcdefgh12345678 以及 sk-ABCDEFGHIJKLMNOPQRSTUV")).unwrap();
        assert!(!d.text.contains("abcdefgh12345678") && d.text.contains("<redacted>"));

        let root2 = work_root();
        let r2 = root2.path();
        let (open_at, old) = ((Local::now() - Duration::days(20)).to_rfc3339(), (Local::now() - Duration::days(10)).to_rfc3339());
        for i in 0..KEEP_PER_DOMAIN + 5 {
            let d = Draft {
                id: format!("od_{i:016x}"), domain: "work".into(), channel: "other".into(),
                to: "x".into(), text: "y".into(), intent: String::new(), todo_id: None, source_ids: vec![],
                status: if i < 5 { "draft" } else { "copied" }.into(),
                created_at: if i < 5 { open_at.clone() } else { old.clone() }, updated_at: old.clone(),
            };
            util::write_typed(&draft_path(r2, "work", &d.id), &d).unwrap();
        }
        create(r2, input("work", "new")).unwrap();
        assert_eq!((list(r2, Some("work"), None).unwrap().len(), list(r2, Some("work"), Some("draft")).unwrap().len()), (KEEP_PER_DOMAIN, 6));
    }
}
