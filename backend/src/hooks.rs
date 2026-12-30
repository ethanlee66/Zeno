//! Authenticated inbound responsive webhooks (`POST /api/hooks/<hook_id>`).
//! Secrets live exclusively in macOS Keychain or env vars; every hook is strictly bound to a
//! single domain, deduplicated by delivery/body hash, and rate-limited against alert storms.
use crate::{
    http::{Http, error},
    bot,
    brain::fast,
    chat::{self, ChatTicket, MainEventInput},
    events::{self, date, redact},
    i18n::Locale, prompts,
    skills,
    todos::Todos,
    util::{self, Lock, Result, s},
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type HmacSha256 = Hmac<Sha256>;
const MAX_SEEN_DELIVERIES: usize = 500;
const MAX_HOOK_LOG_LINES: usize = 60;
const BODY_DEDUP_TTL_SECS: u64 = 10 * 60;
const MAX_BODY_DEDUP_SECS: u64 = 24 * 3600;
const MAX_SEEN_BODIES: usize = 2000;
const SECRET_CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_AUDIT_LOG_BYTES: u64 = 5 * 1024 * 1024;
const MAX_UNAUTHORIZED_LOGS_PER_MIN: u32 = 20;
const MAX_INBOX_BODY_BYTES: usize = 64 * 1024;
const MAX_INBOX_FILE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_HOOK_SKILL_INJECT_CHARS: usize = 2000;
const MAX_HOOK_RESULT_CHARS: usize = 800;

fn default_auth_type() -> String { "hmac_sha256".into() }
fn default_action() -> String { "notify_main".into() }
fn default_min_interval() -> u64 { 15 }
fn default_body_dedup() -> u64 { BODY_DEDUP_TTL_SECS }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HookRule {
    pub id: String,
    #[serde(default)] pub enabled: bool,
    pub domain: String,
    #[serde(default)] pub label: String,
    #[serde(default = "default_auth_type")] pub auth_type: String,
    #[serde(default)] pub secret_keychain: String,
    #[serde(default)] pub secret_env: String,
    #[serde(default = "default_action")] pub action: String,
    #[serde(default)] pub skill_id: String,
    #[serde(default = "default_min_interval")] pub min_interval_seconds: u64,
    #[serde(default = "default_body_dedup")] pub body_dedup_seconds: u64,
    #[serde(default)] pub match_field: String,
    #[serde(default)] pub match_equals: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HookListener { #[serde(default)] pub port: u16 }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HooksConfig {
    #[serde(default)] pub allowed_hosts: Vec<String>,
    #[serde(default)] pub listener: HookListener,
    #[serde(default)] pub hooks: Vec<HookRule>,
}

pub fn valid_hook_id(id: &str) -> bool {
    let t = id.trim();
    if t.len() < 2 || t.len() > 48 || matches!(t, "." | "..") { return false; }
    let b = t.as_bytes();
    b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}
pub fn load_config(root: &Path) -> HooksConfig {
    util::read_typed::<HooksConfig>(&root.join("config/hooks.json")).ok().flatten().unwrap_or_default()
}
pub fn listener_port(root: &Path) -> Option<u16> { Some(load_config(root).listener.port).filter(|p| *p != 0) }

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().to_lowercase();
    let bare = if h.starts_with('[') { h.split(']').next().map(|b| format!("{b}]")).unwrap_or_default() } else { h.split(':').next().unwrap_or("").into() };
    matches!(bare.as_str(), "127.0.0.1" | "localhost" | "[::1]")
}
pub fn listener_host_ok(root: &Path, host: &str) -> bool {
    load_config(root).allowed_hosts.iter().all(|a| a.trim().is_empty()) || is_loopback_host(host) || host_allowed(root, host)
}
pub fn host_allowed(root: &Path, host: &str) -> bool {
    let h = host.trim().to_lowercase();
    if h.is_empty() { return false; }
    let bare = h.split(':').next().unwrap_or(&h);
    load_config(root).allowed_hosts.iter().map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()).any(|a| a == h || a == bare)
}

type SecretCache = HashMap<(String, String), (Option<String>, Instant)>;
static SECRET_CACHE: LazyLock<Mutex<SecretCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));
fn clear_secret_cache() { SECRET_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear(); }

fn cached_hook_secret(root: &Path, rule: &HookRule) -> Option<String> {
    let key = (rule.secret_env.trim().into(), rule.secret_keychain.trim().into());
    if let Some((secret, at)) = SECRET_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) && at.elapsed() < SECRET_CACHE_TTL {
        return secret.clone();
    }
    let secret = resolve_hook_secret(root, rule);
    SECRET_CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (secret.clone(), Instant::now()));
    secret
}

fn resolve_hook_secret(root: &Path, rule: &HookRule) -> Option<String> {
    let env_name = rule.secret_env.trim();
    if !env_name.is_empty() && let Ok(v) = std::env::var(env_name) && !v.trim().is_empty() {
        return Some(v.trim().into());
    }
    let kc = rule.secret_keychain.trim();
    (!kc.is_empty() && fast::is_valid_keychain_service(kc)).then(|| util::keychain_get(root, kc).ok()).flatten()
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (&x, &y)| acc | (x ^ y)) == 0
}
fn hex_decode(raw: &str) -> Option<Vec<u8>> {
    let s = raw.trim();
    if s.is_empty() || s.len() % 2 != 0 { return None; }
    s.as_bytes().chunks_exact(2).map(|p| Some((((p[0] as char).to_digit(16)? << 4) | (p[1] as char).to_digit(16)?) as u8)).collect()
}

pub fn verify_auth(rule: &HookRule, secret: &str, headers: &BTreeMap<String, String>, raw_body: &[u8]) -> bool {
    let get = |k: &str| headers.get(&k.to_lowercase()).map(|v| v.trim()).unwrap_or("");
    match rule.auth_type.as_str() {
        "bearer" => {
            let auth = get("authorization");
            let token = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer "))
                .map(str::trim).filter(|t| !t.is_empty()).unwrap_or_else(|| get("x-gitlab-token"));
            !token.is_empty() && constant_time_eq(token.as_bytes(), secret.as_bytes())
        }
        _ => {
            let sig_raw = match get("x-zeno-signature") { "" => get("x-hub-signature-256"), z => z };
            let hex = sig_raw.strip_prefix("sha256=").or_else(|| sig_raw.strip_prefix("SHA256=")).unwrap_or(sig_raw);
            let (Some(expected), Ok(mut mac)) = (hex_decode(hex), HmacSha256::new_from_slice(secret.as_bytes())) else { return false; };
            mac.update(raw_body);
            mac.verify_slice(&expected).is_ok()
        }
    }
}

fn dot_lookup<'a>(val: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').map(str::trim).filter(|s| !s.is_empty()).try_fold(val, |cur, seg| cur.get(seg))
}
fn first_val(val: &Value, paths: &[&str]) -> Option<String> {
    paths.iter().find_map(|p| dot_lookup(val, p).map(s).filter(|v| !v.trim().is_empty()))
}
fn matches_filter(rule: &HookRule, payload: &Value) -> bool {
    let (field, expected) = (rule.match_field.trim(), rule.match_equals.trim());
    field.is_empty() || expected.is_empty() || dot_lookup(payload, field).is_some_and(|v| s(v).trim().eq_ignore_ascii_case(expected))
}
fn now_epoch_secs() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate { Duplicate, DuplicateBody, Throttled, Fresh }

#[derive(Default, Serialize, Deserialize)]
struct HooksState {
    #[serde(default)] seen: Vec<String>,
    #[serde(default)] seen_bodies: HashMap<String, u64>,
    #[serde(default)] last_at: HashMap<String, u64>,
}

fn check_dedup_and_rate_limit(root: &Path, hook_id: &str, delivery_key: &str, body_key: &str, min_interval: u64, body_ttl: u64) -> Result<Gate> {
    let _lock = Lock::acquire(root, "hooks-state.lock")?;
    let path = root.join("state/hooks_state.json");
    let mut state = util::read_typed::<HooksState>(&path)?.unwrap_or_default();
    let now_s = now_epoch_secs();
    if state.seen.iter().any(|v| v == delivery_key) { return Ok(Gate::Duplicate); }
    state.seen_bodies.retain(|_, at| now_s.saturating_sub(*at) < MAX_BODY_DEDUP_SECS);
    let body_ttl = body_ttl.min(MAX_BODY_DEDUP_SECS);
    let body_dup = body_ttl > 0 && state.seen_bodies.get(body_key).is_some_and(|at| now_s.saturating_sub(*at) < body_ttl);
    let last_s = state.last_at.get(hook_id).copied().unwrap_or(0);
    let throttled = !body_dup && min_interval > 0 && now_s.saturating_sub(last_s) < min_interval;
    state.seen.push(delivery_key.into());
    state.seen = util::retained_tail(state.seen, MAX_SEEN_DELIVERIES);
    if !body_dup {
        state.seen_bodies.insert(body_key.into(), now_s);
        if state.seen_bodies.len() > MAX_SEEN_BODIES {
            let mut entries: Vec<_> = state.seen_bodies.into_iter().collect();
            entries.sort_by_key(|(_, at)| *at);
            state.seen_bodies = util::retained_tail(entries, MAX_SEEN_BODIES).into_iter().collect();
        }
    }
    if !throttled && !body_dup { state.last_at.insert(hook_id.into(), now_s); }
    util::write_typed(&path, &state)?;
    Ok(if body_dup { Gate::DuplicateBody } else if throttled { Gate::Throttled } else { Gate::Fresh })
}

fn summarize_payload(rule: &HookRule, payload: &Value) -> (String, String) {
    let label = match rule.label.trim() { "" => rule.id.as_str(), l => l };
    let title = first_val(payload, &["title", "subject", "alert_name", "event", "workflow_run.name", "object_attributes.title"])
        .unwrap_or_else(|| format!("收到入站事件 ({})", rule.id));
    let mut lines = vec![];
    if let Some(st) = first_val(payload, &["status", "conclusion", "state"]) { lines.push(format!("**状态**：`{st}`")); }
    if let Some(d) = first_val(payload, &["summary", "message", "body", "text", "description"]) { lines.push(redact(&d, 600)); }
    else { lines.push(redact(&serde_json::to_string(payload).unwrap_or_default(), 400)); }
    if let Some(url) = first_val(payload, &["url", "html_url", "workflow_run.html_url", "object_attributes.url"]) { lines.push(format!("**链接**：{url}")); }
    (format!("[{label}] {}", redact(&title, 100)), lines.join("\n"))
}

fn file_len(path: &Path) -> u64 { std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) }
fn append_hook_audit(root: &Path, entry: Value) {
    let path = root.join("state/hooks_log.jsonl");
    if file_len(&path) <= MAX_AUDIT_LOG_BYTES { let _ = util::append_jsonl(&path, &[entry]); }
}

static UNAUTHORIZED_LOG_WINDOW: Mutex<(u64, u32)> = Mutex::new((0, 0));
fn unauthorized_log_allowed() -> bool {
    let minute = now_epoch_secs() / 60;
    let mut w = UNAUTHORIZED_LOG_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    if w.0 != minute { *w = (minute, 0); }
    w.1 += 1;
    w.1 <= MAX_UNAUTHORIZED_LOGS_PER_MIN
}

pub(crate) fn hook_session_id(domain: &str, delivery_key: &str) -> String {
    let dom: String = domain.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(24).collect();
    format!("hook-{}-{}", if dom.is_empty() { "x" } else { &dom }, util::sha256(delivery_key, 12))
}
fn skill_allows_hook(skill: &skills::SkillDoc, domain: &str) -> bool {
    matches!(skill.mode.as_str(), "all" | "hook") && skill.domains.iter().any(|d| d == "*" || d == domain)
}
fn select_hook_skill(root: &Path, skill_id: &str, domain: &str) -> Option<skills::SkillDoc> {
    let id = skill_id.trim();
    if id.is_empty() { return None; }
    let mut skill = skills::list_skills(root).into_iter().find(|sk| sk.id == id && skill_allows_hook(sk, domain))?;
    if skill.body.chars().count() > MAX_HOOK_SKILL_INJECT_CHARS {
        skill.body = util::clip(&skill.body, MAX_HOOK_SKILL_INJECT_CHARS - 1);
    }
    Some(skill)
}
fn post_main_event(root: &Path, kind: &str, domain: &str, ref_id: &str, title: String, body: String) -> Result<()> {
    chat::append_main_event(root, MainEventInput {
        kind: kind.into(), domain: Some(domain.into()), ref_id: Some(ref_id.into()), title, body, proposal_ids: vec![],
    }).map(|_| ())
}

fn skill_hint(loc: Locale, title: &str, body: &str) -> String { prompts::tr(loc, "hook.skill", &[("title", title), ("body", body)]) }

fn hook_prompt(loc: Locale, hook_label: &str, title: &str, body_md: &str, skill_hint: &str) -> String {
    prompts::tr(loc, "hook.prompt", &[("hook", hook_label), ("title", title), ("body", body_md), ("skill", skill_hint)])
}

#[allow(clippy::too_many_arguments)]
fn run_hook_skill(root: &Path, hook_id: &str, hook_label: &str, domain: &str, skill_id: &str, delivery_key: &str, title: &str, body_md: &str) {
    let skill = select_hook_skill(root, skill_id, domain);
    let loc = crate::runtime::locale(root);
    let skill_hint = skill.as_ref().map(|sk| skill_hint(loc, &sk.title, &sk.body)).unwrap_or_default();
    if skill_hint.is_empty() && !skill_id.trim().is_empty() {
        events::log_warn(root, &format!("inbound hook {hook_id}: skill `{}` unavailable for domain {domain} / hook mode; running without it", skill_id.trim()));
    }
    let prompt = hook_prompt(loc, hook_label, title, body_md, &skill_hint);
    let session_id = hook_session_id(domain, delivery_key);
    let req = json!({"session_id": session_id, "domain": domain, "channel": "inbound_hook", "message": prompt, "stream": false});
    let reply = match chat::ask_sync_ticketed(root, &req, &ChatTicket::new(&req)) {
        Ok((200, resp)) => chat::strip_choice_block(&s(&resp["full_text"])),
        Ok((st, resp)) => { events::log_error(root, &format!("inbound hook {hook_id} run_skill failed ({st} {}): {}", s(&resp["code"]), redact(&s(&resp["error"]), 200))); return; }
        Err(e) => { events::log_error(root, &format!("inbound hook {hook_id} run_skill error: {}", redact(&e, 200))); return; }
    };
    if reply.trim().is_empty() { events::log_warn(root, &format!("inbound hook {hook_id} run_skill returned an empty reply")); return; }
    let (summary, result_title) = (redact(&reply, MAX_HOOK_RESULT_CHARS), format!("{title} · 自动排查结论"));
    if let Err(e) = post_main_event(root, "hook_result", domain, delivery_key, result_title.clone(), format!("{summary}\n\n完整结论见会话 `{session_id}`。")) {
        events::log_error(root, &format!("inbound hook {hook_id} result post to main failed: {}", redact(&e, 200)));
    }
    bot::push_hook_event(root, domain, &result_title, &summary, &format!("hook-res-{}", util::sha256(delivery_key, 18)));
}

#[allow(clippy::too_many_arguments)]
fn write_hook_inbox(root: &Path, domain: &str, hook_id: &str, delivery_key: &str, title: &str, body_md: &str, body_len: usize, gate: Gate) {
    let Ok(reg) = Todos::new(root).registry() else { return };
    let Some(dom) = reg.domains.iter().find(|d| d.id == domain) else { return };
    let out_file = root.join(&dom.inbox).join("hooks").join(format!("events-{}.jsonl", date()));
    if file_len(&out_file) > MAX_INBOX_FILE_BYTES { return; }
    let mut row = json!({"received_at": util::iso_now(), "hook_id": hook_id, "domain": domain, "delivery_key": delivery_key, "title": title});
    if body_len > MAX_INBOX_BODY_BYTES { row["oversize_bytes"] = json!(body_len); } else { row["summary"] = json!(body_md); }
    match gate { Gate::Throttled => row["throttled"] = json!(true), Gate::DuplicateBody => row["duplicate_body"] = json!(true), _ => {} }
    let _ = util::append_jsonl(&out_file, &[row]);
}

pub fn handle_inbound(root: &Path, hook_id: &str, headers: &BTreeMap<String, String>, raw_body: &[u8]) -> Result<Http> {
    let hook_id = hook_id.trim();
    if !valid_hook_id(hook_id) { return Ok(error(400, "hook_id 格式无效")); }
    let Some(rule) = load_config(root).hooks.into_iter().find(|h| h.id == hook_id) else { return Ok(error(404, "hook 不存在")); };
    if !rule.enabled { return Ok(error(403, "该 hook 已停用")); }
    let Some(secret) = cached_hook_secret(root, &rule) else {
        return Ok(error(503, "hook 密钥未配置（请在 Keychain 或环境变量中配置密钥）"));
    };
    if !verify_auth(&rule, &secret, headers, raw_body) {
        if unauthorized_log_allowed() {
            append_hook_audit(root, json!({"at": util::iso_now(), "hook_id": hook_id, "domain": rule.domain, "status": "unauthorized"}));
        }
        return Ok(error(401, "签名或令牌校验失败"));
    }
    let payload = match serde_json::from_slice::<Value>(raw_body) {
        Ok(v) if v.is_object() => v,
        _ => return Ok(error(400, "请求体必须为合法 JSON 对象")),
    };
    let Some(domain) = Todos::new(root).lookup(&rule.domain)? else {
        return Ok(error(400, format!("hook 绑定了未知域：{}", rule.domain)));
    };
    if !matches_filter(&rule, &payload) {
        return Ok((200, json!({"ok": true, "hook_id": hook_id, "ignored": true, "reason": "filter_mismatch"})));
    }
    let body_hash = util::sha256(raw_body, 24);
    let delivery_hdr = headers.get("x-event-id").or_else(|| headers.get("x-github-delivery"))
        .map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).unwrap_or_else(|| body_hash.clone());
    let (delivery_key, body_key) = (format!("{hook_id}:{delivery_hdr}"), format!("{hook_id}:{body_hash}"));
    let gate = check_dedup_and_rate_limit(root, hook_id, &delivery_key, &body_key, rule.min_interval_seconds, rule.body_dedup_seconds)?;
    if gate == Gate::Duplicate { return Ok((200, json!({"ok": true, "hook_id": hook_id, "duplicate": true}))); }
    let ((title, body_md), now_iso) = (summarize_payload(&rule, &payload), util::iso_now());
    write_hook_inbox(root, &domain, hook_id, &delivery_key, &title, &body_md, raw_body.len(), gate);
    if let Some((status, tag)) = match gate { Gate::DuplicateBody => Some((200, "duplicate_body")), Gate::Throttled => Some((202, "throttled")), _ => None } {
        append_hook_audit(root, json!({"at": now_iso, "hook_id": hook_id, "domain": domain, "title": title, "status": tag}));
        let mut out = json!({"ok": true, "hook_id": hook_id, "delivery_key": delivery_key});
        out[tag] = json!(true);
        return Ok((status, out));
    }
    match rule.action.as_str() {
        "ingest_signal" => {
            let ev_cfg = util::read_json(&root.join("config/events.json"));
            let _ = crate::brain::dispatch(root, &ev_cfg, &domain, "inbound_hook", &json!({"hook_id": hook_id, "title": title, "summary": body_md}), Some(&delivery_key), false);
        }
        "run_skill" => {
            let _ = post_main_event(root, "inbound_hook", &domain, &delivery_key, title.clone(), body_md.clone());
            let (root_buf, dom_c, title_c, body_c, skill_id, hid, deliv) = (
                root.to_path_buf(), domain.clone(), title.clone(), body_md.clone(), rule.skill_id.clone(), hook_id.to_string(), delivery_key.clone(),
            );
            let hlabel = if rule.label.is_empty() { hook_id.to_string() } else { rule.label.clone() };
            std::thread::spawn(move || run_hook_skill(&root_buf, &hid, &hlabel, &dom_c, &skill_id, &deliv, &title_c, &body_c));
        }
        _ => {
            let _ = post_main_event(root, "inbound_hook", &domain, &delivery_key, title.clone(), body_md.clone());
            bot::push_hook_event(root, &domain, &title, &body_md, &format!("hook-{}", util::sha256(&delivery_key, 20)));
        }
    }
    append_hook_audit(root, json!({"at": now_iso, "hook_id": hook_id, "domain": domain, "action": rule.action, "title": title, "status": "accepted"}));
    Ok((200, json!({"ok": true, "hook_id": hook_id, "domain": domain, "action": rule.action, "delivery_key": delivery_key})))
}

pub fn get_config_api(root: &Path) -> Result<Http> {
    let cfg = load_config(root);
    let hooks_view: Vec<Value> = cfg.hooks.iter().map(|h| {
        let mut v = serde_json::to_value(h).unwrap_or_else(|_| json!({}));
        v["has_secret"] = json!(cached_hook_secret(root, h).is_some());
        v
    }).collect();
    let logs: Vec<Value> = util::jsonl(&root.join("state/hooks_log.jsonl")).into_iter().rev().take(MAX_HOOK_LOG_LINES).collect();
    Ok((200, json!({"ok": true, "config": {"allowed_hosts": cfg.allowed_hosts, "listener": cfg.listener, "hooks": hooks_view}, "recent_logs": logs})))
}

pub fn save_config_api(root: &Path, body: &Value) -> Result<Http> {
    let raw = if body["config"].is_object() { &body["config"] } else { body };
    if !raw.is_object() { return Ok(error(400, "hooks 配置必须为 JSON 对象")); }
    let mut cfg: HooksConfig = serde_json::from_value(raw.clone()).map_err(|e| format!("hooks 配置解析失败: {e}"))?;
    if raw.get("listener").is_none() { cfg.listener = load_config(root).listener; }
    if cfg.listener.port != 0 && (cfg.listener.port < 1024 || cfg.listener.port == 3721) {
        return Ok(error(400, "listener.port 必须 ≥1024 且不能是控制台端口 3721（0 表示停用）"));
    }
    let (store, skill_list, mut seen_ids) = (Todos::new(root), skills::list_skills(root), HashSet::new());
    for h in &mut cfg.hooks {
        h.id = h.id.trim().to_lowercase();
        if !valid_hook_id(&h.id) { return Ok(error(400, format!("hook id `{}` 格式无效（2-48位小写字母/数字/-/_）", h.id))); }
        if !seen_ids.insert(h.id.clone()) { return Ok(error(400, format!("重复的 hook id: {}", h.id))); }
        let Some(dom) = store.lookup(&h.domain)? else { return Ok(error(400, format!("hook `{}` 绑定了未知域：{}", h.id, h.domain))); };
        h.domain = dom;
        if !matches!(h.auth_type.as_str(), "hmac_sha256" | "bearer") { return Ok(error(400, "auth_type 必须为 hmac_sha256 或 bearer")); }
        if !matches!(h.action.as_str(), "ingest_signal" | "notify_main" | "run_skill") { return Ok(error(400, "action 必须为 ingest_signal | notify_main | run_skill")); }
        h.skill_id = h.skill_id.trim().into();
        if !h.skill_id.is_empty() {
            let Some(sk) = skill_list.iter().find(|sk| sk.id == h.skill_id) else {
                return Ok(error(400, format!("hook `{}` 引用了不存在的 Skill：{}", h.id, h.skill_id)));
            };
            if !skill_allows_hook(sk, &h.domain) {
                return Ok(error(400, format!("hook `{}` 的 Skill `{}` 不适用于域 {} 或不允许 hook 模式", h.id, h.skill_id, h.domain)));
            }
        }
        if h.secret_keychain.trim().is_empty() { h.secret_keychain = format!("zeno-hook-{}", h.id); }
    }
    cfg.allowed_hosts = cfg.allowed_hosts.into_iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    let path = root.join("config/hooks.json");
    if path.is_file() && let Ok(bytes) = util::read(&path) { let _ = util::backup(root, "hooks", &bytes); }
    util::write_typed(&path, &cfg)?;
    clear_secret_cache();
    get_config_api(root)
}

pub fn save_secret_api(root: &Path, body: &Value) -> Result<Http> {
    let (service, clear) = (s(&body["secret_keychain"]).trim().to_string(), body["clear"] == true);
    if !fast::is_valid_keychain_service(&service) || !crate::legacy::is_hook_keychain_service(&service) {
        return Ok(error(400, "secret_keychain 必须以 zeno-hook- 开头且仅含安全字符"));
    }
    fast::save_keychain_key(root, &service, &s(&body["secret"]), clear)?;
    clear_secret_cache();
    Ok((200, json!({"ok": true, "secret_keychain": service, "cleared": clear})))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn signed(secret: &[u8], body: &[u8]) -> BTreeMap<String, String> {
        let mut mac = HmacSha256::new_from_slice(secret).unwrap();
        mac.update(body);
        let hex: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
        BTreeMap::from([("x-zeno-signature".into(), format!("sha256={hex}"))])
    }
    fn inbox_rows(root: &Path, domain: &str) -> Vec<Value> {
        let reg = Todos::new(root).registry().unwrap();
        let dom = reg.domains.iter().find(|d| d.id == domain).unwrap();
        util::jsonl(&root.join(&dom.inbox).join("hooks").join(format!("events-{}.jsonl", date())))
    }
    fn write_skill(root: &Path, id: &str, domains: &str, mode: &str, body: &str) {
        util::atomic_write(&root.join(format!("skills/local/{id}/SKILL.md")), format!("---\nid: {id}\ndomains: {domains}\nmode: {mode}\n---\n{body}\n").as_bytes()).unwrap();
    }

    #[test]
    fn run_skill_session_is_per_domain_and_never_main() {
        let sid = hook_session_id("personal", "ci-alerts:deliv-42");
        assert!(sid.starts_with("hook-personal-") && chat::valid_session_id(&sid) && sid != chat::MAIN_SESSION_ID);
        assert!(sid != hook_session_id("personal", "ci-alerts:deliv-43") && sid != hook_session_id("company", "ci-alerts:deliv-42"));
        let odd = hook_session_id(&"域/x.y".repeat(20), "k");
        assert!(chat::valid_session_id(&odd) && odd.len() <= 64, "{odd}");
    }

    #[test]
    fn hook_skill_selection_respects_domain_and_mode() {
        let root = crate::testkit::root_work_personal();
        for (id, d, m, b) in [("company-only", "[company]", "hook", "公司排查"), ("chat-only", "[\"*\"]", "chat", "只用于聊天"), ("personal-all", "[personal]", "all", "个人排查")] {
            write_skill(root.path(), id, d, m, b);
        }
        write_skill(root.path(), "any-hook", "[\"*\"]", "hook", &"长".repeat(5000));
        assert!(select_hook_skill(root.path(), "company-only", "personal").is_none() && select_hook_skill(root.path(), "company-only", "company").is_some());
        assert!(select_hook_skill(root.path(), "chat-only", "personal").is_none() && select_hook_skill(root.path(), "personal-all", "personal").is_some() && select_hook_skill(root.path(), "missing", "personal").is_none());
        assert_eq!(select_hook_skill(root.path(), "any-hook", "company").unwrap().body.chars().count(), MAX_HOOK_SKILL_INJECT_CHARS);
        let hook = |sk: &str| json!({"hooks": [{"id": "alerts", "enabled": true, "domain": "personal", "action": "run_skill", "skill_id": sk}]});
        for (sk, want) in [("company-only", 400), ("chat-only", 400), ("missing", 400), ("personal-all", 200)] {
            assert_eq!(save_config_api(root.path(), &hook(sk)).unwrap().0, want, "{sk}");
        }
    }

    #[test]
    fn listener_config_is_preserved_validated_and_host_filtered() {
        let root = util::test_root();
        let sv = |v: Value| save_config_api(root.path(), &v).unwrap().0;
        assert_eq!((sv(json!({"listener": {"port": 3721}, "hooks": []})), sv(json!({"listener": {"port": 3722}, "hooks": []}))), (400, 200));
        assert_eq!((listener_port(root.path()), sv(json!({"allowed_hosts": [], "hooks": []})), listener_port(root.path())), (Some(3722), 200, Some(3722)));
        assert!(listener_host_ok(root.path(), "anything.example"));
        assert_eq!(sv(json!({"allowed_hosts": ["zeno.example.ts.net"], "hooks": []})), 200);
        assert!(listener_host_ok(root.path(), "zeno.example.ts.net") && listener_host_ok(root.path(), "127.0.0.1:3722") && !listener_host_ok(root.path(), "evil.example.com"));
        assert_eq!((sv(json!({"listener": {"port": 0}, "hooks": []})), listener_port(root.path())), (200, None));
    }

    #[test]
    fn body_hash_dedup_is_short_lived_and_delivery_id_dedup_is_not() {
        let root = util::test_root();
        let g = |dk: &str, bk: &str, ttl: u64| check_dedup_and_rate_limit(root.path(), "h1", dk, bk, 0, ttl).unwrap();
        assert_eq!((g("h1:a", "h1:body1", BODY_DEDUP_TTL_SECS), g("h1:a", "h1:body2", BODY_DEDUP_TTL_SECS), g("h1:b", "h1:body1", BODY_DEDUP_TTL_SECS), g("h1:c", "h1:body1", 0)),
            (Gate::Fresh, Gate::Duplicate, Gate::DuplicateBody, Gate::Fresh));
        let path = root.path().join("state/hooks_state.json");
        let age = |secs: u64| { let mut d = util::read_json(&path); d["seen_bodies"]["h1:body1"] = json!(now_epoch_secs() - secs); util::write_json(&path, &d).unwrap(); };
        age(BODY_DEDUP_TTL_SECS + 5);
        assert_eq!((g("h1:d", "h1:body1", BODY_DEDUP_TTL_SECS), g("h1:a", "h1:body9", BODY_DEDUP_TTL_SECS)), (Gate::Fresh, Gate::Duplicate));
        age(20 * 60);
        assert_eq!((g("h1:e", "h1:body1", 3600), g("h1:f", "h1:body1", BODY_DEDUP_TTL_SECS)), (Gate::DuplicateBody, Gate::Fresh));
    }

    #[test]
    fn throttle_keeps_interval_anchor_and_body_dup_wins() {
        let root = util::test_root();
        let g = |dk: &str, bk: &str| check_dedup_and_rate_limit(root.path(), "h2", dk, bk, 3600, BODY_DEDUP_TTL_SECS).unwrap();
        assert_eq!((g("h2:a", "h2:b1"), g("h2:b", "h2:b2"), g("h2:c", "h2:b1"), g("h2:b", "h2:b3")), (Gate::Fresh, Gate::Throttled, Gate::DuplicateBody, Gate::Duplicate));
    }

    #[test]
    fn inbound_hook_verifies_hmac_filters_dedups_and_writes_main_event() {
        let root = util::test_root();
        let env_key = "ZENO_TEST_HOOK_SECRET_991";
        unsafe { std::env::set_var(env_key, "super-secret-key-123"); }
        assert_eq!(save_config_api(root.path(), &json!({
            "allowed_hosts": ["zeno.example.ts.net"],
            "hooks": [{"id": "ci-alerts", "enabled": true, "domain": "personal", "label": "CI", "auth_type": "hmac_sha256",
                "secret_keychain": "zeno-hook-ci-alerts", "secret_env": env_key, "action": "notify_main",
                "min_interval_seconds": 60, "match_field": "status", "match_equals": "failed"}]
        })).unwrap().0, 200);
        assert!(host_allowed(root.path(), "zeno.example.ts.net:443") && !host_allowed(root.path(), "evil.example.com"));
        let body = br#"{"status":"failed","title":"build #42 failed","summary":"cargo test failed"}"#;
        assert_eq!(handle_inbound(root.path(), "ci-alerts", &BTreeMap::from([("x-zeno-signature".into(), "sha256=deadbeef".into())]), body).unwrap().0, 401);
        let mut h = signed(b"super-secret-key-123", body);
        h.insert("x-event-id".into(), "deliv-42".into());
        assert_eq!(handle_inbound(root.path(), "ci-alerts", &h, body).unwrap().0, 200);
        let (c, r) = handle_inbound(root.path(), "ci-alerts", &h, body).unwrap();
        assert_eq!((c, r["duplicate"].as_bool()), (200, Some(true)));
        h.insert("x-event-id".into(), "deliv-43".into());
        let (c, r) = handle_inbound(root.path(), "ci-alerts", &h, body).unwrap();
        assert_eq!((c, r["duplicate_body"].as_bool(), r.get("duplicate").is_none()), (200, Some(true), true));
        let body2 = br#"{"status":"failed","title":"build #43 failed","summary":"clippy failed"}"#;
        let mut th = signed(b"super-secret-key-123", body2);
        th.insert("x-event-id".into(), "deliv-44".into());
        let (c, r) = handle_inbound(root.path(), "ci-alerts", &th, body2).unwrap();
        assert_eq!((c, r["throttled"].as_bool()), (202, Some(true)));
        let rows = inbox_rows(root.path(), "personal");
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!((rows[0]["delivery_key"].as_str(), rows[0].get("duplicate_body").is_none(), rows[0].get("throttled").is_none()), (Some("ci-alerts:deliv-42"), true, true));
        assert_eq!((rows[1]["delivery_key"].as_str(), rows[1]["duplicate_body"].as_bool()), (Some("ci-alerts:deliv-43"), Some(true)));
        assert_eq!((rows[2]["delivery_key"].as_str(), rows[2]["throttled"].as_bool()), (Some("ci-alerts:deliv-44"), Some(true)));
        let pass = br#"{"status":"passed","title":"build #44"}"#;
        let (c, r) = handle_inbound(root.path(), "ci-alerts", &signed(b"super-secret-key-123", pass), pass).unwrap();
        assert_eq!((c, r["ignored"].as_bool()), (200, Some(true)));
        unsafe { std::env::remove_var(env_key); }
    }

    #[test]
    fn zh_prompt_snapshots() {
        crate::prompts::assert_zh_snapshot("hook", &[hook_prompt(Locale::ZhCn, "GitHub CI", "构建失败", "**状态**：`failed`", &skill_hint(Locale::ZhCn, "排障", "步骤1")), hook_prompt(Locale::ZhCn, "h", "t", "b", "")].join("\n=====\n"), None);
    }

    #[test]
    fn en_prompts() {
        crate::prompts::assert_en("hook", &hook_prompt(Locale::En, "GitHub CI", "Build failed", "**Status**: `failed`", &skill_hint(Locale::En, "triage", "step 1")));
    }
}
