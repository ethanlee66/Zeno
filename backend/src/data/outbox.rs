//! Reply-draft outbox (`state/outbox/<domain>/<id>.json`). Drafts only: never sends anything.
use crate::{
    base::{perf_cache::{FileStamp, load_json_dir_cached}, util::{self, Lock, Result, redact_secrets, s}},
    data::todos::Todos,
};
use chrono::{DateTime, Duration, FixedOffset, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

/// Reply channels: every chat source, else `other`.
pub fn channels() -> Vec<&'static str> { ["wechat", "feishu"].into_iter().chain(crate::base::chat_rows::KINDS.iter().map(|k| k.kind)).chain(["other"]).collect() }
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
    /// The Ask Zeno chat whose reply wrote it; none for the drafts of to-do cards, task sessions and background runs.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub chat_session: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    /// The owner's own messages its tone was learnt from (`reply_voice`); none for verbatim and older drafts.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub voice: Option<VoiceInfo>,
    /// The agent's own text, because rewriting it in the owner's voice failed. Cleared by an owner edit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub unvoiced: bool,
}

#[derive(Clone, Debug, Default)]
pub struct NewDraft {
    pub domain: String, pub channel: String, pub to: String, pub text: String,
    pub intent: String, pub todo_id: Option<String>, pub source_ids: Vec<String>, pub chat_session: Option<String>,
    pub voice: Option<VoiceInfo>, pub unvoiced: bool,
}

fn dir(root: &Path) -> PathBuf { root.join("state/outbox") }
fn draft_path(root: &Path, domain: &str, id: &str) -> PathBuf { dir(root).join(domain).join(format!("{id}.json")) }
fn lock(root: &Path) -> Result<Lock> { Lock::wait(&dir(root).join(".lock"), 5.0)?.ok_or_else(|| "outbox 正忙，请稍后重试".into()) }
pub fn valid_id(id: &str) -> bool {
    id.len() == 19 && id.starts_with("od_") && id.as_bytes()[3..].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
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

static OUTBOX_CACHE: LazyLock<Mutex<HashMap<PathBuf, (FileStamp, Draft)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn load_domain_outbox_cached(dir: &Path, domain: &str) -> Vec<Draft> {
    load_json_dir_cached::<Draft, Draft>(dir, &OUTBOX_CACHE, |d| {
        (valid_id(&d.id) && d.domain == domain).then_some(d)
    })
}

fn load_domain(root: &Path, domain: &str) -> Vec<Draft> {
    load_domain_outbox_cached(&dir(root).join(domain), domain)
}
fn domain_ids(root: &Path) -> Result<Vec<String>> {
    Ok(crate::base::perf_cache::domains(root)?.domains.iter().map(|d| d.id.clone()).collect())
}
fn load_all(root: &Path) -> Result<Vec<Draft>> {
    Ok(domain_ids(root)?.iter().flat_map(|d| load_domain(root, d)).collect())
}

fn prune(root: &Path, domain: &str) {
    let json_count = std::fs::read_dir(dir(root).join(domain))
        .into_iter().flatten().flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .count();
    if json_count <= KEEP_PER_DOMAIN { return; }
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
    let preview = util::clip(&util::clean(&d.text), 56);
    let note = match (crate::base::runtime::locale(root), copied, preview.is_empty()) {
        (crate::base::i18n::Locale::En, true, false) => format!("Copied {} reply draft to \"{}\": \"{}\"", d.channel, d.to, preview),
        (crate::base::i18n::Locale::En, true, true) => format!("Copied {} reply draft to \"{}\"", d.channel, d.to),
        (crate::base::i18n::Locale::En, false, false) => format!("Updated {} reply draft to \"{}\": \"{}\"", d.channel, d.to, preview),
        (crate::base::i18n::Locale::En, false, true) => format!("Updated {} reply draft to \"{}\"", d.channel, d.to),
        (crate::base::i18n::Locale::ZhCn, true, false) => format!("已复制致「{}」的回复草稿：「{}」", d.to, preview),
        (crate::base::i18n::Locale::ZhCn, true, true) => format!("已复制致「{}」的回复草稿", d.to),
        (crate::base::i18n::Locale::ZhCn, false, false) => format!("已更新致「{}」的回复草稿：「{}」", d.to, preview),
        (crate::base::i18n::Locale::ZhCn, false, true) => format!("已更新致「{}」的回复草稿", d.to),
    };
    let _ = Todos::new(root).upsert_workbench_note(&d.domain, tid, &note);
}

pub(crate) fn infer_todo_draft_defaults(root: &Path, domain: &str, todo_id: &str) -> (String, String, Vec<String>) {
    let mut existing = load_domain(root, domain);
    existing.sort_by(|a, b| time_key(b).cmp(&time_key(a)));
    if let Some(prev) = existing.into_iter().find(|d| d.todo_id.as_deref() == Some(todo_id) && d.status != "discarded") {
        return (prev.channel, prev.to, prev.source_ids);
    }
    let fallback_to = match crate::base::runtime::locale(root) {
        crate::base::i18n::Locale::En => "Recipient".to_string(),
        crate::base::i18n::Locale::ZhCn => "对方".to_string(),
    };
    let Ok(Some(todo)) = Todos::new(root).get(domain, todo_id) else {
        return ("other".into(), fallback_to, vec![]);
    };
    let sids = todo.source_ids.clone();
    let mut channel = sids.first().map(|sid| {
        if sid.starts_with("om_") { "feishu" }
        else if crate::base::wechat_policy::is_wechat_id(sid) { "wechat" }
        else { crate::base::chat_rows::of_id(sid).map_or("other", |k| k.kind) }
    }).unwrap_or("other").to_string();
    let blob = todo.full_text();
    if channel == "other" {
        if blob.contains("飞书") { channel = "feishu".into(); }
        else if blob.contains("微信") && !blob.contains("企业微信") { channel = "wechat".into(); }
    }
    let mut to = String::new();
    if let Some(first_sid) = sids.first() {
        let mut ctx = crate::base::context::Context::new(root);
        if let Ok((200, doc)) = ctx.query(crate::base::events::date(), domain, first_sid) {
            let pm = &doc["message"];
            let sender = util::clean(&s(&pm["sender"]));
            let chat_name = util::clean(&s(&pm["chat_name"]));
            if !sender.is_empty() && !matches!(sender.to_ascii_lowercase().as_str(), "owner" | "me" | "self") && sender != "我" {
                to = sender;
            } else if !chat_name.is_empty() {
                to = chat_name;
            }
        }
    }
    if to.is_empty() {
        for line in &todo.details {
            let trimmed = line.trim().trim_start_matches(['-', '*', ' ']);
            if let Some(rest) = trimmed.strip_prefix("来源：").or_else(|| trimmed.strip_prefix("Source:")) {
                if let Some(m) = util::matches(r"[「『]([^」』]{1,40})[」』]", rest).into_iter().next() {
                    to = util::clean(&m.groups[1]);
                    break;
                }
            }
        }
    }
    if to.is_empty()
        && let Some(m) = util::matches(r"^(?:微信|飞书|企业微信|企微|钉钉)(?:群|私聊)?[「『]([^」』]{1,40})[」』]", &util::clean(&todo.text)).into_iter().next()
    {
        to = util::clean(&m.groups[1]);
    }
    if to.is_empty() {
        to = fallback_to;
    }
    to = util::clip(&to, MAX_TO_CHARS);
    (channel, to, sids)
}

pub fn create(root: &Path, input: NewDraft) -> Result<Draft> {
    let draft = create_unnoted(root, input)?;
    sync_todo_draft_note(root, &draft, false);
    Ok(draft)
}

/// [`create`] without the progress line on the to-do: nobody has worked on it yet.
pub fn create_unnoted(root: &Path, input: NewDraft) -> Result<Draft> {
    let domain = resolve_domain(root, &input.domain)?;
    let channel = crate::base::util::choice(&input.channel, "channel", &channels(), "other")?.to_string();
    let to = util::clean(&input.to);
    if to.is_empty() { return Err("to 不能为空".into()); }
    if to.chars().count() > MAX_TO_CHARS { return Err(format!("to 超过 {MAX_TO_CHARS} 字")); }
    let text = clean_text(&input.text)?;
    let intent: String = redact_secrets(&input.intent).chars().take(MAX_TEXT_CHARS).collect();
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
        id: format!("od_{}", &crate::data::mcp_binding::new_run_token()?[..16]),
        domain: domain.clone(), channel, to, text, intent, todo_id, source_ids, chat_session: input.chat_session,
        status: "draft".into(), created_at: now.clone(), updated_at: now, voice: input.voice, unvoiced: input.unvoiced,
    };
    util::write_typed(&draft_path(root, &draft.domain, &draft.id), &draft)?;
    prune(root, &domain);
    Ok(draft)
}

/// `input` for the reply draft of `(input.domain, input.todo_id)`, checked and normalized: the todo exists, an omitted
/// recipient, channel or source list is inferred, limits hold. Writes nothing.
pub fn resolve_for_todo(root: &Path, input: NewDraft) -> Result<NewDraft> {
    let domain = resolve_domain(root, &input.domain)?;
    let todo_id = input.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty())
        .ok_or_else(|| "todo_id 必填".to_string())?.to_string();
    if !util::is_match(r"^[A-Za-z0-9_.:-]{1,64}$", &todo_id) { return Err("todo_id 格式无效".into()); }
    if Todos::new(root).get(&domain, &todo_id)?.is_none() {
        return Err(format!("todo_id {todo_id} 不属于域 {domain}"));
    }
    let need_defaults = input.to.trim().is_empty() || input.channel.trim().is_empty() || input.source_ids.is_empty();
    let (def_channel, def_to, def_sids) = if need_defaults {
        infer_todo_draft_defaults(root, &domain, &todo_id)
    } else {
        (String::new(), String::new(), vec![])
    };
    let raw_channel = if input.channel.trim().is_empty() { &def_channel } else { input.channel.as_str() };
    let channel = crate::base::util::choice(raw_channel, "channel", &channels(), "other")?.to_string();
    let raw_to = if input.to.trim().is_empty() { &def_to } else { input.to.as_str() };
    let to = util::clean(raw_to);
    if to.is_empty() { return Err("to 不能为空".into()); }
    if to.chars().count() > MAX_TO_CHARS { return Err(format!("to 超过 {MAX_TO_CHARS} 字")); }
    let text = clean_text(&input.text)?;
    let intent: String = redact_secrets(&input.intent).chars().take(MAX_TEXT_CHARS).collect();
    let source_input = if input.source_ids.is_empty() { &def_sids } else { &input.source_ids };
    let mut source_ids: Vec<String> = vec![];
    for sid in source_input.iter().map(|r| util::clean(r)).filter(|s| !s.is_empty()) {
        if source_ids.contains(&sid) { continue; }
        if sid.chars().count() > MAX_SOURCE_ID_CHARS { return Err("source_ids 单项过长".into()); }
        source_ids.push(sid);
    }
    if source_ids.len() > MAX_SOURCE_IDS { return Err(format!("source_ids 最多 {MAX_SOURCE_IDS} 项")); }
    Ok(NewDraft { domain, channel, to, text, intent, todo_id: Some(todo_id), source_ids, chat_session: input.chat_session, voice: input.voice, unvoiced: input.unvoiced })
}

/// Creates or updates in place the active (`status == "draft"`) reply draft bound to `(input.domain, input.todo_id)`.
pub fn upsert_for_todo(root: &Path, input: NewDraft) -> Result<Draft> {
    let new = resolve_for_todo(root, input)?;
    let existing_id = {
        let _lock = lock(root)?;
        let mut open: Vec<Draft> = load_domain(root, &new.domain).into_iter()
            .filter(|d| d.status == "draft" && d.todo_id == new.todo_id)
            .collect();
        open.sort_by(|a, b| time_key(b).cmp(&time_key(a)));
        open.first().map(|d| d.id.clone())
    };
    if let Some(id) = existing_id {
        let updated = mutate(root, &id, |d| {
            (d.channel, d.to, d.text, d.voice, d.unvoiced) = (new.channel, new.to, new.text, new.voice, new.unvoiced);
            if !new.intent.is_empty() { d.intent = new.intent; }
            if !new.source_ids.is_empty() { d.source_ids = new.source_ids; }
            Ok(())
        })?;
        sync_todo_draft_note(root, &updated, false);
        return Ok(updated);
    }
    create(root, new)
}

/// Replaces the text of a draft with its rewritten version, unless anything touched the draft since `seen` was read
/// (edited, copied, discarded or saved again). `None` = left alone.
pub fn revoice(root: &Path, seen: &Draft, text: &str, voice: Option<VoiceInfo>) -> Result<Option<Draft>> {
    let text = clean_text(text)?;
    let mut touched = false;
    let res = mutate(root, &seen.id, |d| {
        touched = d != seen;
        if touched { return Err("草稿已变动".into()); }
        (d.text, d.voice, d.unvoiced) = (text, voice, false);
        Ok(())
    });
    if touched { return Ok(None); }
    let updated = res?;
    sync_todo_draft_note(root, &updated, false);
    Ok(Some(updated))
}

/// Removes a draft Zeno wrote by itself and no longer needs, unless it changed since `seen`.
pub fn withdraw(root: &Path, seen: &Draft) -> Result<()> {
    let _lock = lock(root)?;
    let path = draft_path(root, &seen.domain, &seen.id);
    if util::read_typed::<Draft>(&path)?.as_ref() == Some(seen) { std::fs::remove_file(&path).map_err(|e| e.to_string())?; }
    Ok(())
}

pub fn list(root: &Path, domain: Option<&str>, status: Option<&str>) -> Result<Vec<Draft>> {
    list_filtered(root, domain, status, None)
}

pub fn list_filtered(root: &Path, domain: Option<&str>, status: Option<&str>, todo_id: Option<&str>) -> Result<Vec<Draft>> {
    let status = status.map(str::trim).filter(|v| !v.is_empty())
        .map(|v| crate::base::util::choice(v, "status", STATUSES, "draft")).transpose()?;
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
    let st = crate::base::util::choice(status, "status", STATUSES, "draft")?;
    let updated = mutate(root, id, |d| { d.status = st.into(); Ok(()) })?;
    if st == "copied" { sync_todo_draft_note(root, &updated, true); }
    Ok(updated)
}

pub fn update_text(root: &Path, id: &str, text: &str) -> Result<Draft> {
    let text = clean_text(text)?;
    let updated = mutate(root, id, |d| {
        if d.status == "discarded" { return Err("草稿已丢弃，不能再编辑".into()); }
        d.text = text;
        d.unvoiced = false;
        Ok(())
    })?;
    sync_todo_draft_note(root, &updated, false);
    Ok(updated)
}

/// Drafts the chat `session` wrote since `since_iso`, oldest first. Other chats, to-do cards and task sessions write
/// theirs at the same time, so the time alone does not tell whose a draft is.
pub fn created_in_chat(root: &Path, session: &str, since_iso: &str) -> Vec<Draft> {
    let Some(since) = parse_time(since_iso) else { return vec![]; };
    let mut out: Vec<Draft> = load_all(root).unwrap_or_default().into_iter()
        .filter(|d| d.chat_session.as_deref() == Some(session) && parse_time(&d.created_at).is_some_and(|t| t >= since)).collect();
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
        channel: s(&body["channel"]),
        to: s(&body["to"]),
        text: s(&body["text"]),
        intent: s(&body["intent"]),
        todo_id: Some(s(&body["todo_id"])),
        source_ids,
        ..Default::default()
    };
    Ok(match upsert_for_todo(root, input) {
        Ok(draft) => (200, json!({"ok": true, "draft": draft})),
        Err(e) => (400, json!({"ok": false, "error": e})),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level { Person, Mixed, Workspace, #[default] None }

/// What a draft's tone was learnt from, stored with the draft for the console.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceInfo {
    pub level: Level,
    #[serde(default)] pub chat: String,
    #[serde(default)] pub turns: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::testkit::root_with_domains;

    fn work_root() -> tempfile::TempDir {
        root_with_domains(json!([{"id":"work","aliases":["job"]},{"id":"personal","is_default":true}]))
    }
    fn input(domain: &str, text: &str) -> NewDraft {
        NewDraft {
            domain: domain.into(), channel: "wechat".into(), to: "  张三\n ".into(), text: text.into(),
            intent: String::new(), todo_id: Some("t_abc123".into()), source_ids: vec!["wx3:1".into(), "wx3:1".into(), " ".into()], ..Default::default()
        }
    }

    #[test]
    fn lifecycle_validation_redaction_and_prune() {
        let root = work_root();
        let r = root.path();
        let before = util::iso_now();
        let a = create(r, input("job", "明天下午三点可以")).unwrap();
        assert!(valid_id(&a.id) && a.domain == "work" && a.to == "张三" && a.source_ids == ["wx3:1"] && a.status == "draft");
        let b = create(r, NewDraft { chat_session: Some("s_1".into()), ..input("personal", "好的") }).unwrap();
        assert_eq!((list(r, None, None).unwrap().len(), list(r, Some("work"), None).unwrap()), (2, vec![a.clone()]));
        assert!(list(r, Some("work"), Some("copied")).unwrap().is_empty() && list(r, Some("nope"), None).is_err() && list(r, None, Some("sent")).is_err());
        assert_eq!(update_status(r, &a.id, "copied").unwrap().status, "copied");
        assert!(update_status(r, &a.id, "sent").is_err() && update_status(r, "od_0000000000000000", "copied").is_err() && update_status(r, "../x", "copied").is_err());
        assert_eq!(update_text(r, &b.id, "改成：周六见").unwrap().text, "改成：周六见");
        update_status(r, &b.id, "discarded").unwrap();
        assert!(update_text(r, &b.id, "again").is_err());
        let in_chat = |sid: &str, since: &str| created_in_chat(r, sid, since).into_iter().map(|d| d.id).collect::<Vec<_>>();
        assert_eq!(in_chat("s_1", &before), [b.id.as_str()], "a draft written elsewhere at the same time is not this chat's");
        for (sid, since) in [("s_2", before.as_str()), ("", &before), ("s_1", "2999-01-01T00:00:00+08:00"), ("s_1", "garbage")] { assert!(in_chat(sid, since).is_empty(), "{sid} {since}"); }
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
                to: "x".into(), text: "y".into(), intent: String::new(), todo_id: None, source_ids: vec![], chat_session: None,
                status: if i < 5 { "draft" } else { "copied" }.into(),
                created_at: if i < 5 { open_at.clone() } else { old.clone() }, updated_at: old.clone(), voice: None, unvoiced: false,
            };
            util::write_typed(&draft_path(r2, "work", &d.id), &d).unwrap();
        }
        create(r2, input("work", "new")).unwrap();
        assert_eq!((list(r2, Some("work"), None).unwrap().len(), list(r2, Some("work"), Some("draft")).unwrap().len()), (KEEP_PER_DOMAIN, 6));

        // `upsert_todo_api` infers channel, recipient, and source_ids from the todo when omitted.
        let added = Todos::new(r).add(
            "work",
            "triage",
            "P1",
            "飞书私聊「王总」：确认周五方案 `om_msg999`",
            &json!({"children": ["来源：飞书私聊「王总」 · `om_msg999`"]}),
        ).unwrap();
        let tid = s(&added["todo"]["id"]);
        let (st, res) = upsert_todo_api(r, &json!({
            "domain": "work",
            "todo_id": tid,
            "text": "王总好，周五中午前把初版方案发您审阅。",
        })).unwrap();
        assert_eq!(st, 200, "{res}");
        assert_eq!(res["draft"]["channel"], "feishu");
        assert_eq!(res["draft"]["to"], "王总");
        assert_eq!(res["draft"]["source_ids"], json!(["om_msg999"]));
        let updated_todo = Todos::new(r).get("work", &tid).unwrap().unwrap();
        assert!(updated_todo.details.iter().any(|l| l.contains("王总") && l.contains("周五中午前")), "{:?}", updated_todo.details);
    }
}
