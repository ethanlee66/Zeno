//! Private Assistant Bot subsystem (Feishu Bot first, transport-abstracted for future IM channels).
pub mod cards;
pub mod feishu;

use crate::{api::Http, events::{self, redact}, proposals::ActionProposal, todos::Todos, util::{self, Result}};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, sync::Mutex};

pub const DEFAULT_PUSH_EVENTS: &[&str] = &[
    "due_soon_15m", "session_proposal", "session_finished", "evolution_proposal", "inbound_hook",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FeishuBotConfig {
    pub profile: String,
    pub owner_open_id: String,
    pub allow_all_domains: bool,
    pub default_domain: String,
    pub push_events: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_override: Option<String>,
}
impl Default for FeishuBotConfig {
    fn default() -> Self {
        Self {
            profile: String::new(), owner_open_id: String::new(), allow_all_domains: true, default_domain: "all".into(),
            push_events: DEFAULT_PUSH_EVENTS.iter().map(|v| (*v).to_string()).collect(), engine_override: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BotConfig {
    pub enabled: bool,
    pub provider: String,
    pub feishu: FeishuBotConfig,
}
impl Default for BotConfig {
    fn default() -> Self { Self { enabled: false, provider: "feishu".into(), feishu: FeishuBotConfig::default() } }
}
impl BotConfig {
    pub fn is_ready(&self) -> bool {
        self.enabled && self.provider == "feishu" && !self.feishu.profile.trim().is_empty() && self.feishu.owner_open_id.trim().starts_with("ou_")
    }
    pub fn pushes(&self, event_name: &str) -> bool {
        self.is_ready() && self.feishu.push_events.iter().any(|e| e == event_name || e == "*")
    }
}

pub trait BotTransport {
    fn send_card(&self, target: &str, card: &Value, idempotency_key: Option<&str>) -> Result<Option<String>>;
    fn reply_card(&self, message_id: &str, card: &Value, idempotency_key: Option<&str>) -> Result<Option<String>>;
    fn patch_card(&self, message_id: &str, card: &Value) -> Result<()>;
    fn update_card_by_token(&self, token: &str, card: &Value) -> Result<()>;
}

pub fn load_config(root: &Path) -> BotConfig {
    util::read_typed(&root.join("config/bot.json")).ok().flatten().unwrap_or_default()
}

fn push_feishu_profiles(val: &Value, loc: &str, out: &mut Vec<(String, String)>) {
    if let Some(p) = util::first_str(val, &["profile"]) { out.push((p.into(), loc.into())); }
    else if let Some(arr) = val.as_array() { arr.iter().for_each(|v| push_feishu_profiles(v, loc, out)); }
}

/// Every lark-cli profile used by a domain collector (`sources.json`) or realtime stream (`events.json`).
fn collector_feishu_profiles(root: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    let sources = util::read_json_opt(&root.join("config/sources.json")).ok().flatten().unwrap_or(Value::Null);
    for (dom, section) in sources["domains"].as_object().into_iter().flatten() {
        for (key, col) in section.as_object().into_iter().flatten() {
            if key.to_lowercase().starts_with("feishu") || col["type"] == "feishu" || col["kind"] == "feishu" {
                push_feishu_profiles(col, &format!("sources.json 域「{dom}」的 {key} 采集器"), &mut out);
            }
        }
    }
    let events = util::read_json_opt(&root.join("config/events.json")).ok().flatten().unwrap_or(Value::Null);
    for (i, spec) in events["feishu_streams"].as_array().into_iter().flatten().enumerate() {
        let dom = spec["domain"].as_str().unwrap_or("?");
        push_feishu_profiles(spec, &format!("events.json feishu_streams[{i}]（域「{dom}」）"), &mut out);
    }
    out
}

/// Returns a reason when `profile` is shared with any domain collector / realtime stream.
pub fn profile_conflict(root: &Path, profile: &str) -> Option<String> {
    let profile = profile.trim();
    if profile.is_empty() { return None; }
    let mut places: Vec<String> = collector_feishu_profiles(root)
        .into_iter().filter(|(p, _)| p.eq_ignore_ascii_case(profile)).map(|(_, loc)| loc).collect();
    if places.is_empty() { return None; }
    places.dedup();
    Some(format!(
        "飞书私人助理的 lark-cli profile「{profile}」与域采集器共用（{}）。私人助理承载全域数据，严禁运行在任一域的飞书租户/应用上，请为私人助理单独配置一个个人飞书应用 profile。",
        places.join("；")
    ))
}

pub fn run_daemon(root: &Path, dry: bool) -> Result<Value> {
    let cfg = load_config(root);
    if cfg.enabled {
        if let Some(reason) = profile_conflict(root, &cfg.feishu.profile) {
            events::log(root, &format!("Feishu private bot refused to start: {reason}"));
            return Ok(json!({"ok": false, "enabled": false, "config_invalid": true, "reason": reason}));
        }
    }
    match cfg.provider.as_str() {
        "feishu" | "" => feishu::run_daemon(root, &cfg, dry),
        other => Err(format!("不支持的 bot provider: {other}")),
    }
}

/// With `allow_all_domains == false` the bot is pinned to one domain (`Some("")` = fail closed).
pub(crate) fn restricted_domain(root: &Path, cfg: &BotConfig) -> Option<String> {
    if cfg.feishu.allow_all_domains { return None; }
    let (store, def) = (Todos::new(root), cfg.feishu.default_domain.trim());
    let resolved = if def.is_empty() || def == "all" { store.registry().ok().map(|r| r.default_domain().id.clone()) } else { store.lookup(def).ok().flatten() };
    Some(resolved.unwrap_or_default())
}

/// Single gate for every outbound bot path. `domain == None` means multi-domain content.
pub(crate) fn domain_allowed(root: &Path, cfg: &BotConfig, domain: Option<&str>) -> bool {
    let Some(only) = restricted_domain(root, cfg) else { return true };
    let Some(d) = domain.map(str::trim).filter(|d| !only.is_empty() && !d.is_empty()) else { return false };
    d == only || Todos::new(root).lookup(d).ok().flatten().as_deref() == Some(only.as_str())
}

fn log_once(root: &Path, key: &str, message: &str) {
    static LAST_LOGGED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let mut seen = LAST_LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, prev)) = seen.iter_mut().find(|(k, _)| k == key) {
        if prev == message { return; }
        *prev = message.to_string();
    } else { seen.push((key.to_string(), message.to_string())); }
    drop(seen);
    events::log(root, message);
}

#[cfg(test)]
thread_local! {
    static TEST_OUTBOX: std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<Vec<Value>>>>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn domain_label(root: &Path, domain: &str) -> String {
    Todos::new(root).registry().ok()
        .and_then(|r| r.domains.into_iter().find(|d| d.id == domain).map(|d| d.label))
        .unwrap_or_else(|| domain.to_string())
}

/// Label of a task group: its domain's, or the labels of every domain a cross-domain group spans.
pub(crate) fn group_label(root: &Path, group: &crate::task_groups::TaskGroup) -> String {
    if let Some(d) = group.single_domain() { return domain_label(root, d); }
    let mut doms: Vec<&str> = group.card_domains.values().map(String::as_str).collect();
    doms.sort_unstable();
    doms.dedup();
    doms.into_iter().map(|d| domain_label(root, d)).collect::<Vec<_>>().join(" / ")
}

/// Shared outbound push gate: event enabled, no profile conflict, domain allowed, send card.
fn push_event(root: &Path, event: &str, domain: Option<&str>, idem: Option<&str>, label: &str, build_card: impl FnOnce() -> Value) {
    let cfg = load_config(root);
    if !cfg.pushes(event) { return; }
    if let Some(reason) = profile_conflict(root, &cfg.feishu.profile) {
        return log_once(root, "profile_conflict", &format!("Feishu bot push suppressed: {reason}"));
    }
    if !domain_allowed(root, &cfg, domain) {
        if domain.is_none() {
            log_once(root, &format!("restricted:{event}"), &format!("Feishu bot push ({event}) skipped: multi-domain content is not sent while allow_all_domains=false"));
        }
        return;
    }
    let card = build_card();
    #[cfg(test)]
    if let Some(outbox) = TEST_OUTBOX.with(|o| o.borrow().clone()) {
        outbox.borrow_mut().push(card);
        return;
    }
    if let Err(e) = feishu::FeishuTransport::new(root, &cfg.feishu.profile).send_card(&cfg.feishu.owner_open_id, &card, idem) {
        events::log(root, &format!("Feishu bot {label} failed: {}", redact(&e, 180)));
    }
}

fn hash_idem(prefix: &str, key: &str) -> String { format!("{prefix}-{}", util::sha256(key, 24)) }

pub fn push_reminder(root: &Path, domain: &str, todo_id: &str, kind: &str, message: &str, key: &str) {
    if matches!(kind, "soon_15m" | "overdue") {
        push_event(root, "due_soon_15m", Some(domain), Some(&hash_idem("rem", key)), "reminder push", || {
            cards::reminder_card(crate::runtime::locale(root), domain, &domain_label(root, domain), todo_id, kind, message, None)
        });
    }
}
pub fn push_session_proposal(root: &Path, proposal: &ActionProposal, label: &str) {
    push_event(root, "session_proposal", Some(&proposal.domain), Some(&hash_idem("sesp", &proposal.id)), "task proposal push", || cards::session_proposal_card(crate::runtime::locale(root), proposal, label, None));
}
pub fn push_session_finished(root: &Path, proposal: &ActionProposal, label: &str, status_label: &str, summary: &str) {
    push_event(root, "session_finished", Some(&proposal.domain), Some(&hash_idem("sesf", &proposal.id)), "task finish push", || cards::session_finished_card(crate::runtime::locale(root), proposal, label, status_label, summary));
}
/// Full-auto start (design task-sessions.md §15.2 step 5): one card per auto start with a 「停止」 button; shares the
/// `session_proposal` push switch and the domain gate.
pub fn push_auto_started(root: &Path, proposal: &ActionProposal, label: &str) {
    push_event(root, "session_proposal", Some(&proposal.domain), Some(&hash_idem("sesa", &proposal.id)), "auto start push", || cards::auto_started_card(crate::runtime::locale(root), proposal, label, None));
}
/// A queued full-auto card held for its attachments (design task-sessions.md §15.4): one push per hold.
pub fn push_auto_waiting(root: &Path, proposal: &ActionProposal, label: &str, text: &str) {
    let since = proposal.waiting_inputs.as_ref().map(|w| w.since.as_str()).unwrap_or("");
    push_event(root, "session_proposal", Some(&proposal.domain), Some(&hash_idem("sesw", &format!("{}|{since}", proposal.id))), "auto waiting push", || cards::auto_waiting_card(crate::runtime::locale(root), proposal, label, text));
}
/// Task-group summary card (design §13.2 step 6); shares the `session_finished` push switch and the domain gate. A
/// cross-domain group (§14) is multi-domain content: skipped while the bot is restricted to one domain.
pub fn push_task_group_done(root: &Path, group: &crate::task_groups::TaskGroup, summary: &str) {
    push_event(root, "session_finished", group.single_domain(), Some(&hash_idem("tgd", &group.id)), "task group push", || {
        cards::task_group_card(crate::runtime::locale(root), group, &group_label(root, group), &[], Some(summary))
    });
}
/// Coding-loop verdict card; shares the `session_finished` push switch (it replaces that card while the loop is on).
pub fn push_session_verified(root: &Path, proposal: &ActionProposal, label: &str, conclusion: &str, body: &str) {
    let key = format!("{}|{}|{}", proposal.id, conclusion, util::sha256(body, 8));
    push_event(root, "session_finished", Some(&proposal.domain), Some(&hash_idem("sesv", &key)), "task verification push", || cards::session_verified_card(crate::runtime::locale(root), proposal, label, conclusion, body));
}
pub fn push_evolution_proposal(root: &Path, proposal: &crate::evolution::EvolutionProposal) {
    push_event(root, "evolution_proposal", Some(&proposal.scope), Some(&hash_idem("evo", &proposal.id)), "evolution proposal push", || cards::evolution_proposal_card(crate::runtime::locale(root), proposal, None));
}
pub fn push_hook_event(root: &Path, domain: &str, title: &str, body_md: &str, idempotency_key: &str) {
    push_event(root, "inbound_hook", Some(domain), Some(idempotency_key), "hook event push", || cards::hook_event_card(crate::runtime::locale(root), &domain_label(root, domain), title, body_md));
}

pub fn get_config_api(root: &Path) -> Result<Http> {
    let cfg = load_config(root);
    let state = util::read_json_opt(&root.join("state/bot_state.json"))?.unwrap_or_else(|| json!({}));
    Ok((200, json!({"ok": true, "config": cfg, "ready": cfg.is_ready(), "state": state, "available_push_events": DEFAULT_PUSH_EVENTS})))
}

fn trimmed_or(s: &str, fallback: &str) -> String {
    let t = s.trim();
    if t.is_empty() { fallback.into() } else { t.into() }
}

pub fn save_config_api(root: &Path, body: &Value) -> Result<Http> {
    let raw = if body["config"].is_object() { &body["config"] } else { body };
    if !raw.is_object() { return Ok(crate::api::error_tr(root, 400, "bot_config_object", &[])); }
    let mut cfg: BotConfig = serde_json::from_value(raw.clone()).map_err(|e| format!("bot 配置解析失败: {e}"))?;
    cfg.provider = trimmed_or(&cfg.provider, "feishu");
    if cfg.provider != "feishu" { return Ok(crate::api::error_tr(root, 400, "bot_provider_unsupported", &[])); }
    cfg.feishu.profile = cfg.feishu.profile.trim().into();
    cfg.feishu.owner_open_id = cfg.feishu.owner_open_id.trim().into();
    cfg.feishu.default_domain = trimmed_or(&cfg.feishu.default_domain, "all");
    if cfg.enabled {
        if cfg.feishu.profile.is_empty() { return Ok(crate::api::error_tr(root, 400, "bot_profile_required", &[])); }
        if !cfg.feishu.owner_open_id.starts_with("ou_") { return Ok(crate::api::error_tr(root, 400, "bot_owner_required", &[])); }
        if let Some(msg) = profile_conflict(root, &cfg.feishu.profile) { return Ok(crate::api::error_code(400, "bot_profile_conflict", msg)); }
    }
    if cfg.feishu.default_domain != "all" {
        let Some(dom) = Todos::new(root).lookup(&cfg.feishu.default_domain)? else {
            return Ok(crate::api::error_tr(root, 400, "bot_unknown_default_domain", &[("domain", &cfg.feishu.default_domain)]));
        };
        cfg.feishu.default_domain = dom;
    }
    let path = root.join("config/bot.json");
    if let Ok(bytes) = util::read(&path) {
        if !bytes.is_empty() { let _ = util::backup(root, "bot", &bytes); }
    }
    util::write_typed(&path, &cfg)?;
    Ok((200, json!({"ok": true, "config": cfg, "ready": cfg.is_ready()})))
}

pub fn test_push_api(root: &Path) -> Result<Http> {
    let cfg = load_config(root);
    if cfg.feishu.profile.trim().is_empty() || !cfg.feishu.owner_open_id.trim().starts_with("ou_") {
        return Ok(crate::api::error_tr(root, 400, "bot_not_configured", &[]));
    }
    if let Some(reason) = profile_conflict(root, &cfg.feishu.profile) { return Ok(crate::api::error(400, reason)); }
    let tr = feishu::FeishuTransport::new(root, &cfg.feishu.profile);
    match tr.send_card(&cfg.feishu.owner_open_id, &cards::test_card(crate::runtime::locale(root), &cfg.feishu.profile), None) {
        Ok(msg_id) => Ok((200, json!({"ok": true, "message_id": msg_id, "message": crate::i18n::t(root, "bot.test_sent", &[])}))),
        Err(e) => Ok(crate::api::error_tr(root, 502, "bot_test_failed", &[("error", &e)])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn restricted_root(default_domain: &str) -> tempfile::TempDir {
        let root = testkit::root_with_domains(json!([
            {"id": "personal", "label": "Personal", "is_default": true, "color": "#d97706"},
            {"id": "work", "label": "Work", "aliases": ["job"], "color": "#2563eb"}
        ]));
        util::write_json(&root.path().join("config/bot.json"), &json!({"enabled": true, "feishu": {
            "profile": "personal_bot", "owner_open_id": "ou_owner", "allow_all_domains": false, "default_domain": default_domain, "push_events": ["*"]
        }})).unwrap();
        root
    }

    pub(crate) fn sample_session(domain: &str, id: &str) -> ActionProposal {
        ActionProposal {
            id: id.into(), kind: crate::proposals::KIND_TASK_SESSION.into(), domain: domain.into(), status: "pending_approval".into(), content_hash: "h".into(), created_by: "test".into(),
            payload: crate::proposals::SessionProposalPayload { repo_name: "demo".into(), repo_path: "/tmp/demo".into(), title: format!("{domain} task"), prompt: "p".into(), ..Default::default() },
            ..Default::default()
        }
    }
    pub(crate) fn sample_evo(scope: &str) -> crate::evolution::EvolutionProposal {
        serde_json::from_value(json!({
            "id": format!("evo_{scope}x"), "kind": crate::evolution::KIND_MEMORY_UPDATE, "scope": scope, "title": format!("{scope} memo"),
            "reason": "", "target": "memory", "section_or_skill": "s", "content": "- c", "status": "pending_approval",
            "content_hash": "h", "created_by": "test", "created_at": "", "updated_at": ""
        })).unwrap()
    }
    fn with_outbox(f: impl FnOnce()) -> Vec<Value> {
        let outbox = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        TEST_OUTBOX.with(|o| *o.borrow_mut() = Some(outbox.clone()));
        f();
        TEST_OUTBOX.with(|o| *o.borrow_mut() = None);
        outbox.take()
    }

    #[test]
    fn bot_config_validation_and_persistence_work() {
        let root = util::test_root();
        assert_eq!(get_config_api(root.path()).unwrap().1["ready"], false);
        assert_eq!(save_config_api(root.path(), &json!({"enabled": true, "provider": "feishu", "feishu": {"profile": "personal_bot", "owner_open_id": "bad_id"}})).unwrap().0, 400);
        let (ok, saved) = save_config_api(root.path(), &json!({"enabled": true, "provider": "feishu", "feishu": {"profile": "personal_bot", "owner_open_id": "ou_test_owner", "allow_all_domains": true}})).unwrap();
        assert_eq!((ok, saved["ready"].as_bool()), (200, Some(true)));
        let reloaded = load_config(root.path());
        assert!(reloaded.pushes("session_proposal") && reloaded.pushes("due_soon_15m") && !reloaded.pushes("morning_brief"));
        // Push events of removed features in an older bot.json are ignored, not an error.
        util::write_json(&root.path().join("config/bot.json"), &json!({"enabled": true, "feishu": {"profile": "personal_bot", "owner_open_id": "ou_test_owner",
            "push_events": ["morning_brief", "weekly_review", "session_proposal"]}})).unwrap();
        let legacy = load_config(root.path());
        assert!(legacy.is_ready() && legacy.pushes("session_proposal") && !legacy.pushes("due_soon_15m"));
        assert_eq!(get_config_api(root.path()).unwrap().1["available_push_events"], json!(DEFAULT_PUSH_EVENTS));
    }

    #[test]
    fn profile_conflict_blocks_collector_and_stream_profiles() {
        let root = util::test_root();
        util::write_json(&root.path().join("config/sources.json"), &json!({"domains": {"work": {"feishu": {"enabled": false, "profile": "work_app"}}}})).unwrap();
        util::write_json(&root.path().join("config/events.json"), &json!({"feishu_streams": [{"domain": "work", "profile": "stream_app", "event_key": "im.message.receive_v1"}]})).unwrap();
        assert!(profile_conflict(root.path(), "personal_bot").is_none() && profile_conflict(root.path(), "").is_none());
        assert!(profile_conflict(root.path(), "work_app").unwrap().contains("sources.json"));
        assert!(profile_conflict(root.path(), " stream_app ").unwrap().contains("feishu_streams[0]"));
        assert_eq!(save_config_api(root.path(), &json!({"enabled": true, "feishu": {"profile": "stream_app", "owner_open_id": "ou_test_owner"}})).unwrap().0, 400);
        assert_eq!(save_config_api(root.path(), &json!({"enabled": false, "feishu": {"profile": "stream_app", "owner_open_id": "ou_test_owner"}})).unwrap().0, 200);
        assert_eq!(test_push_api(root.path()).unwrap().0, 400);
        util::write_json(&root.path().join("config/bot.json"), &json!({"enabled": true, "feishu": {"profile": "work_app", "owner_open_id": "ou_test_owner"}})).unwrap();
        let doc = run_daemon(root.path(), true).unwrap();
        assert_eq!((doc["ok"].as_bool(), doc["config_invalid"].as_bool()), (Some(false), Some(true)));
    }

    #[test]
    fn domain_allowed_gate_semantics() {
        let root = restricted_root("work");
        let cfg = load_config(root.path());
        for (dom, want) in [(Some("work"), true), (Some("job"), true), (Some("personal"), false), (Some("global"), false), (Some(""), false), (None, false)] {
            assert_eq!(domain_allowed(root.path(), &cfg, dom), want);
        }
        let mut open = cfg.clone();
        open.feishu.allow_all_domains = true;
        assert!(domain_allowed(root.path(), &open, None) && domain_allowed(root.path(), &open, Some("personal")));
        let all = restricted_root("all");
        let cfg_all = load_config(all.path());
        assert!(domain_allowed(all.path(), &cfg_all, Some("personal")) && !domain_allowed(all.path(), &cfg_all, Some("work")));
        let ghost = restricted_root("ghost");
        let cfg_ghost = load_config(ghost.path());
        assert_eq!(restricted_domain(ghost.path(), &cfg_ghost).as_deref(), Some(""));
        assert!([Some("personal"), Some("work"), None].into_iter().all(|d| !domain_allowed(ghost.path(), &cfg_ghost, d)));
    }

    #[test]
    fn restricted_pushes_only_send_pinned_domain_items() {
        let fire_all = |p: &Path| {
            for (d, id, msg, k) in [("personal", "t1", "personal reminder", "k1"), ("work", "t2", "work reminder", "k2")] {
                push_reminder(p, d, id, "soon_15m", msg, k);
                let card = sample_session(d, &format!("prop_{id}"));
                push_session_proposal(p, &card, d);
                push_session_finished(p, &card, d, "完成", "s");
                push_hook_event(p, d, &format!("hook {d}"), "b", k);
            }
            for scope in ["global", "personal", "work"] { push_evolution_proposal(p, &sample_evo(scope)); }
        };
        let root = restricted_root("work");
        let r = root.path();
        let sent = with_outbox(|| fire_all(r));
        let all = serde_json::to_string(&sent).unwrap();
        assert_eq!(sent.len(), 5, "{all}");
        for denied in ["personal reminder", "personal task", "global memo", "personal memo", "hook personal"] { assert!(!all.contains(denied)); }
        for allowed in ["work reminder", "work task", "work memo", "hook work"] { assert!(all.contains(allowed)); }
        let ghost = restricted_root("ghost");
        assert!(with_outbox(|| fire_all(ghost.path())).is_empty());
        let mut cfg = load_config(r);
        cfg.feishu.allow_all_domains = true;
        util::write_typed(&r.join("config/bot.json"), &cfg).unwrap();
        assert_eq!(with_outbox(|| {
            push_evolution_proposal(r, &sample_evo("global"));
            push_evolution_proposal(r, &sample_evo("personal"));
        }).len(), 2);
    }
}
