//! Pluggable AI runner layer: local CLI agents (Claude / Codex / Agy / OpenCode / custom), Fast Brain HTTP, or optional webhook.
pub mod api;
pub mod fast;
pub mod memory_eval;
pub mod oneshot;
pub mod providers;
pub mod scope_paths;
pub mod triage;
pub mod webhook;

use crate::{
    domain_map, events::{self, health, object, parse_time, redact},
    todos::Todos, usage::TokenUsage, util::{self, Lock, Result},
};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, time::Instant};

pub const MODES: &[&str] = &["local_cli", "webhook", "disabled"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CustomCliConfig { pub binary: String, pub args: Vec<String>, pub prompt_via: String }
impl Default for CustomCliConfig {
    fn default() -> Self { Self { binary: String::new(), args: vec![], prompt_via: "stdin".into() } }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WebhookConfig { pub keychain_service: String, pub env_var: String }
impl Default for WebhookConfig {
    fn default() -> Self { Self { keychain_service: "zeno-webhook-url".into(), env_var: "ZENO_WEBHOOK_URL".into() } }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FastBrainConfig {
    pub enabled: bool, pub provider: String, pub base_url: String, pub model: String,
    pub keychain_service: String, pub env_var: String, pub timeout_seconds: u64, pub fallback_on_deep_failure: bool,
    /// Lets sandboxed Text single shots (memory dreaming / eval, reply drafts) fall back to Fast Brain when the local
    /// CLI has no sandbox. Off by default: it sends private memory and chat context to the HTTP API.
    pub allow_oneshot_fallback: bool,
}
impl Default for FastBrainConfig {
    fn default() -> Self {
        Self {
            enabled: false, provider: "openai_compatible".into(), base_url: String::new(), model: String::new(),
            keychain_service: "zeno-fast-llm-api-key".into(), env_var: "ZENO_FAST_LLM_API_KEY".into(),
            timeout_seconds: 60, fallback_on_deep_failure: true, allow_oneshot_fallback: false,
        }
    }
}

/// Chat permissions are independent of background triage permissions.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatPermissionMode { #[default] Review, FullAccess }

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BrainConfig {
    pub mode: String, pub provider: String, pub model: String, pub effort: String,
    pub permission_mode: String, pub chat_permission_mode: ChatPermissionMode,
    pub timeout_seconds: u64, pub coalesce_window_seconds: u64, pub binary: String,
    pub extra_args: Vec<String>, pub custom: CustomCliConfig, pub webhook: WebhookConfig,
    pub fast_brain: FastBrainConfig, pub chat_providers: Vec<String>,
    pub single_shot_triage: bool, pub triage_effort: String, pub triage_reuse_session: bool,
}
impl Default for BrainConfig {
    fn default() -> Self {
        Self {
            mode: "local_cli".into(), provider: "claude".into(), model: String::new(), effort: "medium".into(),
            permission_mode: "triage_safe".into(), chat_permission_mode: ChatPermissionMode::default(),
            timeout_seconds: 300, coalesce_window_seconds: 180, binary: String::new(), extra_args: vec![],
            custom: CustomCliConfig::default(), webhook: WebhookConfig::default(), fast_brain: FastBrainConfig::default(),
            chat_providers: vec![], single_shot_triage: true, triage_effort: "low".into(), triage_reuse_session: true,
        }
    }
}
impl BrainConfig {
    pub fn chat_engine_allowed(&self, engine: &str, provider: &str) -> bool {
        self.chat_providers.is_empty()
            || self.chat_providers.iter().any(|p| p == if engine == "fast_brain" { "fast_brain" } else { provider })
    }
}

fn check_in(field: &str, val: &str, allowed: &[&str], show_opts: bool) -> Result<()> {
    if allowed.contains(&val) { Ok(()) }
    else if show_opts { Err(format!("{field} 无效：{val}（可选 {}）", allowed.join(" / "))) }
    else { Err(format!("{field} 无效：{val}")) }
}

fn check_range(field: &str, val: u64, min: u64, max: u64) -> Result<()> {
    if (min..=max).contains(&val) { Ok(()) } else { Err(format!("{field} 必须在 {min} 到 {max} 之间")) }
}

pub fn validate(raw: &Value) -> Result<BrainConfig> {
    if !raw.is_object() { return Err("brain 配置必须是 JSON 对象".into()); }
    let mut cfg: BrainConfig = serde_json::from_value(raw.clone()).map_err(|e| format!("brain 配置格式无效: {e}"))?;
    cfg.mode = cfg.mode.trim().to_lowercase();
    check_in("mode", &cfg.mode, MODES, true)?;
    cfg.provider = cfg.provider.trim().to_lowercase();
    check_in("provider", &cfg.provider, providers::PROVIDERS, true)?;
    cfg.model = cfg.model.trim().into();
    cfg.effort = cfg.effort.trim().to_lowercase();
    check_in("effort", &cfg.effort, providers::EFFORTS, false)?;
    cfg.triage_effort = cfg.triage_effort.trim().to_lowercase();
    check_in("triage_effort", &cfg.triage_effort, providers::EFFORTS, false)?;
    cfg.permission_mode = cfg.permission_mode.trim().into();
    check_in("permission_mode", &cfg.permission_mode, providers::PERMISSION_MODES, true)?;
    check_range("timeout_seconds", cfg.timeout_seconds, 30, 1800)?;
    check_range("coalesce_window_seconds", cfg.coalesce_window_seconds, 0, 3600)?;
    cfg.binary = cfg.binary.trim().into();
    cfg.extra_args = cfg.extra_args.into_iter().map(|a| a.trim().into()).filter(|a: &String| !a.is_empty()).collect();
    cfg.custom.binary = cfg.custom.binary.trim().into();
    cfg.custom.prompt_via = cfg.custom.prompt_via.trim().to_lowercase();
    if !["stdin", "arg"].contains(&cfg.custom.prompt_via.as_str()) { return Err("custom.prompt_via 必须为 stdin 或 arg".into()); }
    if cfg.mode == "local_cli" && cfg.provider == "custom" && cfg.custom.binary.is_empty() {
        return Err("使用自定义 CLI 时必须填写 custom.binary".into());
    }
    cfg.webhook.keychain_service = cfg.webhook.keychain_service.trim().into();
    cfg.webhook.env_var = cfg.webhook.env_var.trim().into();
    if raw["fast_brain"].get("api_key").is_some_and(util::present) {
        return Err("禁止在配置中写入明文 api_key，请使用系统钥匙串或环境变量".into());
    }
    cfg.fast_brain.provider = cfg.fast_brain.provider.trim().to_lowercase();
    check_in("fast_brain.provider", &cfg.fast_brain.provider, fast::FAST_PROVIDERS, true)?;
    cfg.fast_brain.base_url = cfg.fast_brain.base_url.trim().trim_end_matches('/').into();
    if !cfg.fast_brain.base_url.is_empty() && reqwest::Url::parse(&cfg.fast_brain.base_url).is_err() {
        return Err("fast_brain.base_url 必须是合法的 http/https URL".into());
    }
    cfg.fast_brain.model = cfg.fast_brain.model.trim().into();
    cfg.fast_brain.keychain_service = cfg.fast_brain.keychain_service.trim().into();
    if cfg.fast_brain.keychain_service.is_empty() {
        cfg.fast_brain.keychain_service = FastBrainConfig::default().keychain_service;
    } else if !fast::is_valid_keychain_service(&cfg.fast_brain.keychain_service) {
        return Err("fast_brain.keychain_service 格式无效".into());
    }
    cfg.fast_brain.env_var = cfg.fast_brain.env_var.trim().into();
    check_range("fast_brain.timeout_seconds", cfg.fast_brain.timeout_seconds, 10, 300)?;
    let mut chat_providers: Vec<String> = vec![];
    for raw_id in &cfg.chat_providers {
        let id = raw_id.trim().to_lowercase();
        if id.is_empty() || chat_providers.contains(&id) { continue; }
        if id != "fast_brain" && !providers::CHAT_PROVIDERS.contains(&id.as_str()) {
            return Err(format!("chat_providers 无效：{id}（可选 {} / fast_brain）", providers::CHAT_PROVIDERS.join(" / ")));
        }
        chat_providers.push(id);
    }
    cfg.chat_providers = chat_providers;
    Ok(cfg)
}

pub fn load(root: &Path, events_cfg: &Value) -> Result<(&'static str, BrainConfig)> {
    let finish = |src: &'static str, mut cfg: BrainConfig| { fast::overlay_llm_config(root, &mut cfg); Ok((src, cfg)) };
    let primary = root.join("config/brain.json");
    if primary.is_file() {
        return finish("file", validate(&util::read_json_opt(&primary)?.ok_or("config/brain.json 无法读取")?)?);
    }
    if webhook::has_configured_url(root, events_cfg) {
        let mut cfg = BrainConfig { mode: "webhook".into(), ..Default::default() };
        if let Some(svc) = events_cfg["webhook_keychain_service"].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            cfg.webhook.keychain_service = svc.into();
        }
        if let Some(ev) = events_cfg["webhook_env_var"].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            cfg.webhook.env_var = ev.into();
        }
        if let Some(win) = events_cfg["coalesce_window_seconds"].as_u64().or_else(|| events_cfg["t3_coalesce_window_seconds"].as_u64()) {
            cfg.coalesce_window_seconds = win.min(3600);
        }
        return finish("legacy_webhook", cfg);
    }
    if let Some(doc) = crate::config::example("brain").and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        && let Ok(cfg) = validate(&doc)
    {
        return finish("example", cfg);
    }
    finish("default", BrainConfig::default())
}

struct RunningGuard(std::path::PathBuf);
impl Drop for RunningGuard { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

fn start_running_guard(root: &Path, cfg: &BrainConfig, mode: &str, effort: &str, domain: &str, source: &str, event_id: &str) -> RunningGuard {
    let path = root.join("state/brain_running.json");
    let _ = util::write_json(&path, &json!({
        "pid": std::process::id(), "mode": mode, "provider": cfg.provider, "model": cfg.model,
        "effort": effort, "domain": domain, "source": source, "event_id": event_id, "started_at": util::iso_now(),
    }));
    RunningGuard(path)
}

pub fn running_status(root: &Path) -> Value {
    let path = root.join("state/brain_running.json");
    let mut doc = util::read_json(&path);
    if !doc.is_object() { return json!({"running": false}); }
    let pid = doc["pid"].as_i64().unwrap_or(0) as i32;
    if pid <= 0 || unsafe { libc::kill(pid, 0) } != 0 {
        let _ = std::fs::remove_file(&path);
        return json!({"running": false});
    }
    doc["running"] = json!(true);
    doc
}

pub fn recent_runs(root: &Path, limit: usize) -> Vec<Value> {
    let mut rows = util::retained_tail(util::jsonl(&root.join("state/brain_runs.jsonl")), limit);
    rows.reverse();
    rows
}

fn append_run(root: &Path, record: &Value) {
    let path = root.join("state/brain_runs.jsonl");
    let Ok(_lock) = Lock::wait(&root.join("state/locks/brain-runs.lock"), 5.0) else { return };
    let mut rows = util::jsonl(&path);
    rows.push(record.clone());
    let mut bytes = Vec::new();
    for row in util::retained_tail(rows, 200) {
        if let Ok(line) = serde_json::to_string(&row) { bytes.extend_from_slice(line.as_bytes()); bytes.push(b'\n'); }
    }
    let _ = util::atomic_write(&path, &bytes);
}

pub fn build_triage_prompt(root: &Path, domain: &str, source: &str, summary: &Value, event_id: &str) -> Result<String> {
    build_triage_prompt_for_run(root, domain, source, summary, event_id, None, true)
}

pub fn build_triage_prompt_for_run(
    root: &Path, domain: &str, source: &str, summary: &Value, event_id: &str, run_token: Option<&str>, ledger_tagged: bool,
) -> Result<String> {
    let (map, reg, loc) = (domain_map::render(root)?, Todos::new(root).registry()?, crate::runtime::locale(root));
    let p = |key: &str| crate::prompts::text(loc, key);
    let pf = |key: &str, args: &[(&str, &str)]| crate::prompts::tr(loc, key, args);
    let single_domain = reg.resolve(domain);
    let injected = crate::memory::inject_patrol(root, single_domain.as_deref().unwrap_or("all"), &summary_text(summary));
    let decisions_call = single_domain.as_deref().map_or_else(|| "zeno_get_decisions()".to_string(), |id| format!("zeno_get_decisions(domain=\"{id}\")"));
    let fragments = crate::memory::prompt_fragments(loc, crate::memory::Scenario::Patrol);
    let memory_section = if injected.is_empty() { format!("{fragments}\n\n") } else {
        pf("patrol.memory", &[("injected", &injected), ("fragments", &fragments)])
    };
    let already_synced = matches!(source, "prescreen_guard" | "catchup_guard" | "local_watch" | "manual_console_triage");
    let is_weekly = source == "weekly_review";
    let use_ledger = ledger_tagged && crate::triage_ledger::is_triage_source(source) && crate::triage_ledger::enabled();
    let inbox_filter = if use_ledger {
        run_token.map_or_else(|| "only_unreviewed=true".into(), |tok| format!("only_unreviewed=true, run_token=\"{tok}\""))
    } else { "only_unconverted=true".into() };
    let auto_t3_instruction = if is_weekly { String::new() } else {
        single_domain.as_deref().and_then(|id| auto_t3_prompt_section(root, id, run_token)).unwrap_or_default()
    };
    let scope_instruction = if let Some(id) = single_domain {
        let label = reg.domains.iter().find(|d| d.id == id).map_or(id.as_str(), |d| d.label.as_str());
        let write_clause = if is_weekly { pf("patrol.write.weekly_single", &[("label", label)]) }
            else { pf("patrol.write.single", &[("id", &id), ("label", label)]) };
        pf("patrol.scope.single", &[("id", &id), ("label", label), ("inbox_filter", &inbox_filter), ("write_clause", &write_clause)])
    } else if is_weekly { p("patrol.scope.all_weekly").into() } else { p("patrol.scope.all").into() };
    let sync_hint = if already_synced { p("patrol.sync.done") } else { p("patrol.sync.todo") };
    let ledger_instruction = if use_ledger {
        let ledger_sync = if already_synced { p("patrol.ledger.synced") } else { p("patrol.ledger.unsynced") };
        let token_note = run_token.map(|tok| pf("patrol.ledger.token", &[("tok", tok)])).unwrap_or_default();
        pf("patrol.ledger", &[("ledger_sync", ledger_sync), ("token_note", &token_note)])
    } else { String::new() };
    let rhythm_instruction = match source {
        "morning_brief" => p("patrol.rhythm.morning"),
        "evening_wrapup" => p("patrol.rhythm.evening"),
        "weekly_review" => p("patrol.rhythm.weekly"),
        _ => "",
    };
    let summary_text = serde_json::to_string(summary).unwrap_or_else(|_| "{}".into());
    let goal = if is_weekly { p("patrol.goal.weekly") } else { p("patrol.goal.triage") };
    let weekly_override = if is_weekly { p("patrol.weekly_override") } else { "" };
    Ok(crate::prompts::render("triage_patrol", loc, &[
        ("goal", goal), ("event_id", event_id), ("source", source), ("domain", domain), ("summary", &summary_text), ("sync_hint", sync_hint),
        ("scope", &scope_instruction), ("auto_t3", &auto_t3_instruction), ("ledger", &ledger_instruction), ("rhythm", rhythm_instruction),
        ("decisions_call", &decisions_call), ("memory", &memory_section), ("map", &map),
        ("rules", crate::prompts::get("triage_brief", loc)), ("weekly_override", weekly_override),
    ]))
}

/// String leaves of the trigger summary, used as the patrol memory ranking query.
fn summary_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(summary_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(m) => m.values().map(summary_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn auto_t3_prompt_section(root: &Path, domain: &str, run_token: Option<&str>) -> Option<String> {
    let id = crate::proposals::auto_t3_enabled_domain(root, domain)?;
    let repos: Vec<_> = crate::projects::list_for_domain(root, &id).unwrap_or_default().into_iter().filter(|r| r.exists).collect();
    let loc = crate::runtime::locale(root);
    let lines = if repos.is_empty() { crate::prompts::text(loc, "patrol.t3.no_repos").to_string() }
        else { repos.iter().take(12).map(|r| format!("  - {}", crate::projects::compact_repo_line(loc, r))).collect::<Vec<_>>().join("\n") };
    let token_arg = run_token.map(|tok| format!(", run_token=\"{tok}\"")).unwrap_or_default();
    Some(crate::prompts::render("triage_auto_t3", loc, &[("id", &id), ("lines", &lines), ("token_arg", &token_arg)]))
}

#[allow(clippy::too_many_arguments)]
pub fn build_preexec_prompt(
    root: &Path, domain: &str, todo: &crate::todos::Todo, messages_ctx: &[Value],
    local_repos: &[Value], instruction: Option<&str>, preferred_kind: Option<&str>,
) -> Result<String> {
    let reg = Todos::new(root).registry()?;
    let dom = reg.domains.iter().find(|d| d.id == domain).ok_or_else(|| format!("unknown domain: {domain}"))?;
    let loc = crate::runtime::locale(root);
    let kind_hint = preferred_kind.unwrap_or("reply_draft / code_analysis / checklist / summary");
    let extra_inst = instruction.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(crate::prompts::text(loc, "preexec.instruction"));
    let ctx_json = serde_json::to_string_pretty(messages_ctx).unwrap_or_else(|_| "[]".into());
    let repos_json = serde_json::to_string_pretty(local_repos).unwrap_or_else(|_| "[]".into());
    Ok(crate::prompts::render("preexec_agent", loc, &[
        ("id", &dom.id), ("label", &dom.label), ("isolation", &format!("{:?}", dom.isolation)), ("todo_id", &todo.id),
        ("priority", todo.priority.as_deref().unwrap_or(crate::prompts::text(loc, "preexec.no_priority"))),
        ("due", todo.due.as_deref().unwrap_or(crate::prompts::text(loc, "preexec.no_due"))), ("text", &todo.text),
        ("details", &todo.details.join(" | ")), ("ctx_json", &ctx_json), ("repos_json", &repos_json),
        ("instruction", extra_inst), ("kind_hint", kind_hint),
    ]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoalesceDecision { Proceed, Duplicate, Defer }

fn coalesce_decision(root: &Path, domain: &str, source: &str, event_id: &str, window_secs: u64) -> CoalesceDecision {
    if window_secs == 0 || matches!(source, "manual_console_triage" | "morning_brief" | "evening_wrapup" | "weekly_review" | "decision_approved" | "manual_preexec") {
        return CoalesceDecision::Proceed;
    }
    let state = util::read_json(&root.join("state/brain_state.json"));
    let Some(last) = parse_time(&state["last_run_by_domain"][domain]) else { return CoalesceDecision::Proceed };
    let elapsed = (Local::now().fixed_offset() - last).num_seconds();
    if elapsed < 0 || (elapsed as u64) >= window_secs { return CoalesceDecision::Proceed; }
    if !event_id.is_empty() && util::s(&state["last_event_id_by_domain"][domain]) == event_id {
        CoalesceDecision::Duplicate
    } else { CoalesceDecision::Defer }
}

fn record_domain_run(root: &Path, domain: &str, event_id: &str) {
    let path = root.join("state/brain_state.json");
    let now = util::iso_now();
    let mut state = object(&util::read_json(&path));
    for (key, val) in [("last_run_by_domain", now.as_str()), ("last_event_id_by_domain", event_id)] {
        let mut map = object(&state[key]);
        map[domain] = json!(val);
        state[key] = map;
    }
    state["last_run_at"] = json!(now);
    let _ = util::write_json(&path, &state);
}

pub fn runner_label(cfg: &BrainConfig) -> String {
    match cfg.mode.as_str() {
        "local_cli" if cfg.model.is_empty() => format!("local_cli:{}", cfg.provider),
        "local_cli" => format!("local_cli:{}/{}", cfg.provider, cfg.model),
        other => other.into(),
    }
}

pub fn public_summary(root: &Path) -> Value {
    let (source, cfg) = load(root, &util::read_json(&root.join("config/events.json"))).unwrap_or(("default", BrainConfig::default()));
    let active_bin = (cfg.mode == "local_cli").then(|| {
        let name = if cfg.provider == "custom" { cfg.custom.binary.as_str() }
            else if !cfg.binary.is_empty() { cfg.binary.as_str() }
            else { providers::spec(&cfg.provider).map_or("", |p| p.default_binary) };
        providers::resolve_binary(root, name)
    }).flatten();
    json!({
        "source": source, "mode": cfg.mode, "provider": cfg.provider, "model": cfg.model,
        "effort": cfg.effort, "permission_mode": cfg.permission_mode, "timeout_seconds": cfg.timeout_seconds,
        "coalesce_window_seconds": cfg.coalesce_window_seconds, "label": runner_label(&cfg),
        "ready": cfg.mode == "disabled" || cfg.mode == "webhook" || active_bin.is_some(),
        "binary_path": active_bin.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        "running": running_status(root), "recent_runs": recent_runs(root, 10),
        "fast_brain": {
            "enabled": cfg.fast_brain.enabled, "provider": cfg.fast_brain.provider,
            "model": fast::effective_model(&cfg.fast_brain), "base_url": fast::effective_base_url(&cfg.fast_brain),
            "key_configured": fast::has_api_key(root, &cfg.fast_brain),
            "fallback_on_deep_failure": cfg.fast_brain.fallback_on_deep_failure,
            "allow_oneshot_fallback": cfg.fast_brain.allow_oneshot_fallback,
        },
    })
}

pub fn dispatch(
    root: &Path, events_cfg: &Value, domain: &str, source: &str, summary: &Value, id: Option<&str>, dry: bool,
) -> bool {
    let (_, cfg) = match load(root, events_cfg) {
        Ok(loaded) => loaded,
        Err(err) => {
            let clean = redact(&err, 160);
            events::log(root, &format!("Brain config error: {clean}"));
            let _ = health::update(root, events_cfg, Some(false), Some(&clean), None, !dry);
            return false;
        }
    };
    let event_id = id.map(str::to_string).unwrap_or_else(|| {
        util::sha256(format!("{domain}|{source}|{}|{}", util::spaced_json(summary, true), Local::now().timestamp() / 30), 20)
    });
    let primary_ok = match cfg.mode.as_str() {
        "disabled" => {
            events::log(root, &format!("Brain disabled; skipped dispatch (domain={domain}, source={source})"));
            return true;
        }
        "webhook" => {
            let started = Instant::now();
            let res = webhook::send(root, &json!(cfg.webhook), events_cfg, domain, source, summary, Some(&event_id), dry);
            if !dry {
                append_run(root, &json!({
                    "at": util::iso_now(), "event_id": event_id, "mode": "webhook", "provider": "webhook",
                    "model": "", "domain": domain, "source": source, "ok": res.ok,
                    "duration_seconds": (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                    "summary": res.summary, "error": res.error,
                }));
                let _ = health::update(root, events_cfg, Some(res.ok), res.error.as_deref(), None, true);
            }
            res.ok
        }
        _ => match dispatch_local_cli(root, events_cfg, &cfg, domain, source, summary, &event_id, dry) {
            LocalCliOutcome::Ok => true,
            LocalCliOutcome::Deferred => return false,
            LocalCliOutcome::Failed => false,
        },
    };
    if !primary_ok && !dry && cfg.fast_brain.enabled && cfg.fast_brain.fallback_on_deep_failure {
        let started = Instant::now();
        match fast::fallback_triage(root, &cfg, domain, source, summary) {
            Ok((model, fb_summary, fb_usage)) => {
                let dur = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
                crate::usage::record(root, crate::usage::UsageRow {
                    kind: "triage_fallback", domain, session: None, event_id: Some(&event_id), engine: "fast_brain",
                    provider: &cfg.fast_brain.provider, model: &model, ok: true, duration_seconds: Some(dur), usage: &fb_usage,
                });
                append_run(root, &json!({
                    "at": util::iso_now(), "event_id": event_id, "mode": "fast_brain_fallback",
                    "provider": cfg.fast_brain.provider, "model": model, "domain": domain, "source": source,
                    "ok": true, "duration_seconds": dur, "summary": fb_summary, "error": null, "usage": fb_usage,
                }));
                let _ = health::update(root, events_cfg, Some(true), None, None, true);
                return true;
            }
            Err(err) => events::log(root, &format!("Fast Brain fallback failed: {}", redact(&err, 160))),
        }
    }
    primary_ok
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalCliOutcome { Ok, Deferred, Failed }

fn brain_lock_wait_secs(cfg: &BrainConfig, source: &str) -> f64 {
    if matches!(source, "morning_brief" | "evening_wrapup" | "weekly_review") { (cfg.timeout_seconds as f64).max(30.0) } else { 30.0 }
}

struct RunSummary {
    ok: bool, exit_code: i32, duration_seconds: f64, model: String, effort: String,
    num_turns: Option<u64>, cost_usd: Option<f64>, usage: TokenUsage, summary: String,
    error: Option<String>, run_mode: &'static str, record_usage: bool, single_shot: bool,
}

#[allow(clippy::too_many_arguments)]
fn finalize_cli_run(
    root: &Path, events_cfg: &Value, cfg: &BrainConfig, domain: &str, source: &str, event_id: &str,
    err_mode: &str, err_effort: &str, err_tag: &str, res: Result<RunSummary>,
) -> LocalCliOutcome {
    match res {
        Ok(o) => {
            if o.record_usage {
                crate::usage::record(root, crate::usage::UsageRow {
                    kind: "triage", domain, session: None, event_id: Some(event_id), engine: "local_cli",
                    provider: &cfg.provider, model: &o.model, ok: o.ok, duration_seconds: Some(o.duration_seconds), usage: &o.usage,
                });
            }
            append_run(root, &json!({
                "at": util::iso_now(), "event_id": event_id, "mode": o.run_mode, "provider": cfg.provider,
                "model": o.model, "effort": o.effort, "domain": domain, "source": source, "ok": o.ok,
                "exit_code": o.exit_code, "duration_seconds": o.duration_seconds, "num_turns": o.num_turns,
                "cost_usd": o.cost_usd, "summary": o.summary, "error": o.error, "usage": o.usage,
            }));
            let tag = if o.single_shot { "single-shot " } else { "" };
            if o.ok {
                record_domain_run(root, domain, event_id);
                let tok = if o.single_shot { format!(", in={}, out={}, cr={}", o.usage.input_tokens, o.usage.output_tokens, o.usage.cache_read_tokens) } else { String::new() };
                events::log(root, &format!("Brain finished {tag}{} in {}s (domain={domain}, event_id={event_id}{tok}): {}", runner_label(cfg), o.duration_seconds, redact(&o.summary, 140)));
            } else {
                events::log(root, &format!("Brain failed {tag}{} in {}s (domain={domain}, event_id={event_id}): {}", runner_label(cfg), o.duration_seconds, o.error.as_deref().unwrap_or("unknown error")));
            }
            let _ = health::update(root, events_cfg, Some(o.ok), o.error.as_deref(), None, true);
            if o.ok { LocalCliOutcome::Ok } else { LocalCliOutcome::Failed }
        }
        Err(err) => {
            let clean = redact(&err, 200);
            append_run(root, &json!({
                "at": util::iso_now(), "event_id": event_id, "mode": err_mode, "provider": cfg.provider,
                "model": cfg.model, "effort": err_effort, "domain": domain, "source": source,
                "ok": false, "duration_seconds": 0.0, "summary": "", "error": clean,
            }));
            events::log(root, &format!("Brain {err_tag} ({}, domain={domain}): {clean}", runner_label(cfg)));
            let _ = health::update(root, events_cfg, Some(false), Some(&clean), None, true);
            LocalCliOutcome::Failed
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_local_cli(
    root: &Path, events_cfg: &Value, cfg: &BrainConfig, domain: &str, source: &str, summary: &Value, event_id: &str, dry: bool,
) -> LocalCliOutcome {
    if dry {
        events::log(root, &format!("[DRY-RUN] Would run local CLI {} (domain={domain}, source={source}, event_id={event_id}, summary={summary})", runner_label(cfg)));
        return LocalCliOutcome::Ok;
    }
    match coalesce_decision(root, domain, source, event_id, cfg.coalesce_window_seconds) {
        CoalesceDecision::Proceed => {}
        CoalesceDecision::Duplicate => {
            events::log(root, &format!("Brain coalesced duplicate within {}s window (domain={domain}, source={source}, event_id={event_id})", cfg.coalesce_window_seconds));
            return LocalCliOutcome::Ok;
        }
        CoalesceDecision::Defer => {
            events::log(root, &format!("Brain coalesced; deferred within {}s window (domain={domain}, source={source}, event_id={event_id})", cfg.coalesce_window_seconds));
            return LocalCliOutcome::Deferred;
        }
    }
    let Ok(Some(_lock)) = Lock::wait(&root.join("state/locks/brain-run.lock"), brain_lock_wait_secs(cfg, source)) else {
        events::log(root, &format!("Brain busy; deferred (domain={domain}, source={source}, event_id={event_id})"));
        return LocalCliOutcome::Deferred;
    };

    if triage::should_use(cfg, source, domain) {
        let _guard = start_running_guard(root, cfg, "single_shot_cli", &cfg.triage_effort, domain, source, event_id);
        events::log(root, &format!("Brain starting single-shot {} (domain={domain}, source={source}, event_id={event_id})", runner_label(cfg)));
        let res = if matches!(source, "morning_brief" | "evening_wrapup") {
            triage::run_rhythm_rollup(root, cfg, source, summary, event_id)
        } else {
            triage::run_domain_triage(root, cfg, domain, source, summary, event_id)
        };
        let mapped = res.map(|out| RunSummary {
            ok: out.ok, exit_code: out.exit_code, duration_seconds: out.duration_seconds, model: out.resolved_model,
            effort: out.effort, num_turns: out.num_turns, cost_usd: out.cost_usd, usage: out.usage, summary: out.summary,
            error: out.error, run_mode: if out.short_circuited { "single_shot_zero_token" } else { "single_shot_cli" },
            record_usage: !out.short_circuited, single_shot: true,
        });
        return finalize_cli_run(root, events_cfg, cfg, domain, source, event_id, "single_shot_cli", &cfg.triage_effort, "single-shot error", mapped);
    }

    // Every patrol is MCP-bound: a single-domain run to its domain (domain tools refuse other domains), any other run
    // to `all` (every domain stays readable). A bound MCP server is therefore always a patrol, which is how chat-only
    // tools (memory proposals) tell patrols from chat; chat never gets a binding.
    let single = domain.trim() != "all" && Todos::new(root).lookup(domain).ok().flatten().is_some();
    let bind_domain = if single { domain } else { "all" };
    let triage_event = (crate::triage_ledger::is_triage_source(source) && crate::triage_ledger::enabled() && providers::tags_triage_run(cfg)).then_some(event_id);
    // Fail closed: an unbound agy patrol would reach every domain (single-domain) or chat-only tools through MCP.
    let Ok(binding) = RunBinding::acquire(root, cfg, bind_domain, triage_event) else {
        events::log(root, &format!("Brain refused: could not write MCP run binding (domain={domain}, source={source}, event_id={event_id})"));
        return LocalCliOutcome::Failed;
    };

    let prompt = match build_triage_prompt_for_run(root, domain, source, summary, event_id, binding.token.as_deref(), triage_event.is_some()) {
        Ok(p) => p,
        Err(err) => {
            let clean = redact(&err, 160);
            events::log(root, &format!("Brain prompt build failed: {clean}"));
            let _ = health::update(root, events_cfg, Some(false), Some(&clean), None, true);
            return LocalCliOutcome::Failed;
        }
    };
    let _guard = start_running_guard(root, cfg, &cfg.mode, &cfg.effort, domain, source, event_id);
    if let Some(evt) = triage_event { let _ = crate::triage_ledger::discard_served(root, evt); }
    events::log(root, &format!("Brain starting {} (domain={domain}, source={source}, event_id={event_id})", runner_label(cfg)));

    let outcome = binding.execute(root, cfg, &prompt, domain, triage_event);
    if let Some(evt) = triage_event {
        if matches!(&outcome, Ok(res) if res.ok) {
            if let Err(e) = crate::triage_ledger::commit_served(root, evt) {
                events::log(root, &format!("Triage ledger commit failed: {}", redact(&e, 160)));
            }
        } else { let _ = crate::triage_ledger::discard_served(root, evt); }
    }
    let mapped = outcome.map(|res| RunSummary {
        ok: res.ok, exit_code: res.exit_code, duration_seconds: res.duration_seconds,
        model: if res.resolved_model.is_empty() { cfg.model.clone() } else { res.resolved_model },
        effort: cfg.effort.clone(), num_turns: res.num_turns, cost_usd: res.cost_usd,
        usage: res.usage, summary: res.summary, error: res.error,
        run_mode: "local_cli", record_usage: true, single_shot: false,
    });
    finalize_cli_run(root, events_cfg, cfg, domain, source, event_id, "local_cli", &cfg.effort, "spawn error", mapped)
}

/// MCP binding of one background CLI run (patrol / preexec): agy gets a per-run token + binding file, other CLIs
/// explicit `--bind-domain` args. Bound MCP servers refuse other domains (unless bound to `all`) and chat-only tools.
pub struct RunBinding { domain: String, pub token: Option<String>, _guard: Option<crate::mcp::binding::BindingGuard> }

impl RunBinding {
    pub fn acquire(root: &Path, cfg: &BrainConfig, domain: &str, triage_event: Option<&str>) -> Result<Self> {
        let token = if cfg.provider == "agy" { Some(crate::mcp::binding::new_run_token()?) } else { None };
        let ttl = cfg.timeout_seconds.saturating_add(120);
        let guard = token.as_deref().map(|tok| crate::mcp::binding::write_run_binding(root, domain, &cfg.permission_mode, ttl, tok, triage_event)).transpose()?;
        Ok(Self { domain: domain.into(), token, _guard: guard })
    }
    /// Runs `prompt` with `domain`'s read scope (§10A) and this binding.
    pub fn execute(&self, root: &Path, cfg: &BrainConfig, prompt: &str, domain: &str, triage_event: Option<&str>) -> Result<providers::CliRunResult> {
        providers::execute_with_binding(root, cfg, prompt, domain, false, Some(&self.domain), triage_event, self.token.as_deref())
    }
}

pub fn probe(root: &Path, cfg: &BrainConfig) -> Value {
    match cfg.mode.as_str() {
        "disabled" => json!({"ok": true, "mode": "disabled", "message": "当前已关闭自动 AI 分拣"}),
        "webhook" => {
            if webhook::resolve_url(root, &json!(cfg.webhook), &util::read_json(&root.join("config/events.json"))).is_some() {
                json!({"ok": true, "mode": "webhook", "message": "已从环境变量或钥匙串检测到 Webhook URL（未发送真实请求）"})
            } else {
                json!({"ok": false, "mode": "webhook", "error": "未找到 Webhook URL（请检查 Keychain 服务名或环境变量）"})
            }
        }
        _ => {
            let prompt = "Call the zeno_list_domains MCP tool if available, or inspect config/domains.json read-only. Reply in one short line starting with OK followed by the domain ids. Do not modify any files.";
            match providers::execute(root, cfg, prompt, "probe", true) {
                Ok(res) => {
                    let model = if res.resolved_model.is_empty() { cfg.model.clone() } else { res.resolved_model };
                    crate::usage::record(root, crate::usage::UsageRow {
                        kind: "probe", domain: "probe", session: None, event_id: None, engine: "local_cli",
                        provider: &cfg.provider, model: &model, ok: res.ok, duration_seconds: Some(res.duration_seconds), usage: &res.usage,
                    });
                    json!({
                        "ok": res.ok, "mode": "local_cli", "provider": cfg.provider, "model": model,
                        "duration_seconds": res.duration_seconds, "exit_code": res.exit_code,
                        "num_turns": res.num_turns, "cost_usd": res.cost_usd, "summary": res.summary,
                        "error": res.error, "command_preview": res.command_preview, "usage": res.usage,
                    })
                }
                Err(err) => json!({"ok": false, "mode": "local_cli", "provider": cfg.provider, "error": redact(&err, 240)}),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{root_with_domains, write_exec_script};

    fn write_custom_cfg(root: &Path, bin: &Path, args: &[&str], window: u64) {
        let cfg = BrainConfig {
            mode: "local_cli".into(), provider: "custom".into(), coalesce_window_seconds: window,
            custom: CustomCliConfig { binary: bin.to_string_lossy().into_owned(), args: args.iter().map(|s| (*s).into()).collect(), prompt_via: "stdin".into() },
            ..Default::default()
        };
        util::write_json(&root.join("config/brain.json"), &json!(cfg)).unwrap();
    }

    #[test]
    fn provider_invocations_and_claude_json_parsing_work() {
        let root = util::test_root();
        let (mcp, settings) = (root.path().join("mcp.json"), root.path().join("agy-settings.json"));
        let mut cfg = BrainConfig { provider: "claude".into(), model: "sonnet".into(), effort: "high".into(), permission_mode: "triage_safe".into(), ..Default::default() };
        let inv = providers::build_invocation(root.path(), &cfg, Path::new("/usr/local/bin/claude"), &mcp, None, "hello", "personal", false, &Default::default()).unwrap();
        assert!(["--strict-mcp-config", "--permission-mode", "dontAsk", "--model", "sonnet", "--effort", "high"].iter().all(|f| inv.args.contains(&(*f).into())) && inv.stdin.as_deref() == Some("hello"));

        cfg.provider = "codex".into();
        let inv = providers::build_invocation(root.path(), &cfg, Path::new("/usr/local/bin/codex"), &mcp, None, "hello", "personal", false, &Default::default()).unwrap();
        assert!(inv.args[1] == "exec" && inv.args.iter().any(|a| a.starts_with("mcp_servers.zeno.command=")) && inv.args.contains(&"read-only".into()) && inv.args.last().map(String::as_str) == Some("-"));

        cfg.provider = "agy".into();
        cfg.model = "gemini-pro-orchestrator".into();
        let inv = providers::build_invocation(root.path(), &cfg, Path::new("/usr/local/bin/agy"), &mcp, Some(&settings), "hello agy", "personal", false, &Default::default()).unwrap();
        assert!(["--input-format", "stream-json", "--settings"].iter().all(|f| inv.args.contains(&(*f).into())) && !inv.args.contains(&"--print".into()) && !inv.args.contains(&"--effort".into()));
        let sj: Value = serde_json::from_str(inv.stdin.as_deref().unwrap()).unwrap();
        assert_eq!((&sj["event"], &sj["message"]["content"]), (&json!("user"), &json!("hello agy")));

        cfg.model = "".into();
        cfg.effort = "medium".into();
        let inv_def = providers::build_invocation(root.path(), &cfg, Path::new("/usr/local/bin/agy"), &mcp, Some(&settings), "hello", "personal", true, &Default::default()).unwrap();
        assert!(["--model", "--effort", "--mode"].iter().all(|f| !inv_def.args.contains(&(*f).into())));
        cfg.model = "gemini-4-hydrogen-medium".into();
        let inv_exp = providers::build_invocation(root.path(), &cfg, Path::new("/usr/local/bin/agy"), &mcp, Some(&settings), "hello", "personal", true, &Default::default()).unwrap();
        assert!(inv_exp.args.contains(&"--model".into()) && inv_exp.args.contains(&"--effort".into()));

        let safe = providers::agy_session_settings(root.path(), "triage_safe", false, None);
        assert!(safe["permissions"]["allow"].as_array().unwrap().iter().any(|v| v == "mcp(zeno/*)"));
        assert!(["command(*)", "write_file(*)"].iter().all(|d| safe["permissions"]["deny"].as_array().unwrap().iter().any(|v| v == *d)));
        providers::ensure_agy_workspace_mcp(root.path()).unwrap();
        assert!(util::read_json(&root.path().join(".agents/mcp_config.json"))["mcpServers"]["zeno"]["command"].is_string());

        let (ok, sum, err, m, turns, _) = providers::parse_output("agy", 0, "{\"event\":\"init\",\"init\":{\"model\":\"gemini-4-hydrogen-medium\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"OK company,personal\",\"num_turns\":2}}\n", "");
        assert!(ok && sum == "OK company,personal" && err.is_none() && m == "gemini-4-hydrogen-medium" && turns == Some(2));
        let (ok, _, err, ..) = providers::parse_output("agy", 0, "{\"event\":\"result\",\"result\":{\"status\":\"WAITING\",\"response\":\"\",\"error\":\"\"}}", "");
        assert!(!ok && err.as_deref() == Some("agy status=WAITING"));
        let (ok, sum, err, m, turns, cost) = providers::parse_output("claude", 0, r#"{"is_error":false,"result":"新增 1 条待办","num_turns":3,"total_cost_usd":0.05,"modelUsage":{"claude-sonnet-4-6":{}},"permission_denials":[]}"#, "");
        assert!(ok && sum == "新增 1 条待办" && err.is_none() && m == "claude-sonnet-4-6" && turns == Some(3) && cost == Some(0.05));
        let (ok, _, err, ..) = providers::parse_output("claude", 0, r#"{"is_error":true,"result":"auth expired"}"#, "");
        assert!(!ok && err.unwrap().contains("auth expired"));
    }

    #[test]
    fn brain_lock_wait_is_extended_only_for_rhythms() {
        let cfg = BrainConfig { timeout_seconds: 900, ..Default::default() };
        for (src, want) in [("morning_brief", 900.0), ("evening_wrapup", 900.0), ("weekly_review", 900.0), ("prescreen_guard", 30.0), ("catchup_guard", 30.0), ("local_watch", 30.0)] {
            assert_eq!(brain_lock_wait_secs(&cfg, src), want);
        }
    }

    #[test]
    fn local_cli_dispatch_records_runs_coalesces_and_locks_single_domain() {
        let root = util::test_root();
        let capture = root.path().join("captured_prompt.txt");
        let fake = write_exec_script(root.path(), "fake-cli.sh", &format!(
            "#!/bin/sh\ncat > \"{}\"\necho '{{\"is_error\":false,\"result\":\"triaged personal\",\"num_turns\":1,\"total_cost_usd\":0.02,\"modelUsage\":{{\"m\":{{\"inputTokens\":11,\"outputTokens\":22,\"cacheReadInputTokens\":33}}}}}}'\n",
            capture.display()
        ));
        write_custom_cfg(root.path(), &fake, &["--domain", "{domain}"], 180);

        assert!(dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 2}), Some("evt-1"), false));
        let prompt = util::read_text(&capture).unwrap();
        assert!(prompt.contains("本次触发仅针对域 `personal`") && prompt.contains("严禁读取或修改其它严控域的数据"));
        assert_eq!((recent_runs(root.path(), 10).len(), running_status(root.path())["running"].as_bool()), (1, Some(false)));
        let run = &recent_runs(root.path(), 1)[0];
        assert_eq!((&run["usage"]["output_tokens"], &run["usage"]["cache_read_tokens"]), (&json!(22), &json!(33)));
        let ledger = crate::usage::summary(root.path(), 1);
        assert_eq!((ledger["rows"].as_array().unwrap().len(), &ledger["rows"][0]["kind"], &ledger["totals"]["input_tokens"], &ledger["totals"]["cost_usd"]), (1, &json!("triage"), &json!(11), &json!(0.02)));
        let raw = util::jsonl(&root.path().join(format!("state/usage/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        assert_eq!((&raw[0]["domain"], &raw[0]["event_id"]), (&json!("personal"), &json!("evt-1")));
        assert!(raw[0].get("summary").is_none() && raw[0].get("result").is_none());

        assert!(dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 2}), Some("evt-1"), false));
        assert_eq!(recent_runs(root.path(), 10).len(), 1);
        assert!(!dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 1}), Some("evt-2"), false));
        assert_eq!((recent_runs(root.path(), 10).len(), util::read_json(&root.path().join("state/health.json"))["brain"]["consecutive_failures"].as_u64().unwrap_or(0)), (1, 0));
        assert!(dispatch(root.path(), &json!({}), "personal", "manual_console_triage", &json!({"reason": "manual"}), Some("evt-3"), false));
        assert_eq!(recent_runs(root.path(), 10).len(), 2);
    }

    #[test]
    fn coalesced_new_event_defers_without_fast_brain_fallback() {
        let root = util::test_root();
        let fake = write_exec_script(root.path(), "fake-cli.sh", "#!/bin/sh\ncat >/dev/null\necho '{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}'\n");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        util::write_json(&root.path().join("config/brain.json"), &json!({
            "mode": "local_cli", "provider": "custom", "coalesce_window_seconds": 180,
            "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"},
            "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("http://127.0.0.1:{}/v1", listener.local_addr().unwrap().port()), "model": "fb-1", "fallback_on_deep_failure": true}
        })).unwrap();
        assert!(dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 1}), Some("evt-first"), false));
        assert!(!dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 1}), Some("evt-second"), false));
        assert_eq!(recent_runs(root.path(), 10).len(), 1);
        assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    }

    #[test]
    fn failed_local_cli_dispatch_records_fast_brain_fallback_usage() {
        use crate::brain::fast::test_support::{canned_server, sse};
        let root = util::test_root();
        let fake = write_exec_script(root.path(), "failing-cli.sh", "#!/bin/sh\ncat >/dev/null\necho boom >&2\nexit 1\n");
        let (base, srv) = canned_server(vec![(200, sse(&[
            json!({"model": "fb-1", "choices": [{"delta": {"content": "降级要点"}}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 40, "completion_tokens": 7}}),
        ]))]);
        util::write_json(&root.path().join("config/brain.json"), &json!({
            "mode": "local_cli", "provider": "custom", "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"},
            "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("{base}/v1"), "model": "fb-1", "fallback_on_deep_failure": true},
        })).unwrap();
        let ok = dispatch(root.path(), &json!({}), "personal", "manual_console_triage", &json!({"reason": "manual"}), Some("evt-fb"), false);
        srv.join().unwrap();
        assert!(ok);
        let fb_run = recent_runs(root.path(), 10).into_iter().find(|r| r["mode"] == "fast_brain_fallback").unwrap();
        assert_eq!((&fb_run["usage"]["input_tokens"], &fb_run["usage"]["output_tokens"]), (&json!(40), &json!(7)));
        let ledger = util::jsonl(&root.path().join(format!("state/usage/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        let row = ledger.iter().find(|r| r["kind"] == "triage_fallback").unwrap();
        assert_eq!((&row["engine"], &row["domain"], &row["event_id"], &row["model"], &row["input_tokens"], &row["output_tokens"]),
            (&json!("fast_brain"), &json!("personal"), &json!("evt-fb"), &json!("fb-1"), &json!(40), &json!(7)));
        assert!(row.get("summary").is_none());
    }

    #[test]
    fn triage_ledger_commits_only_ok_triage_runs_per_id_domain() {
        use crate::triage_ledger as tl;
        use std::collections::HashSet;
        let tmp = root_with_domains(json!([{"id":"work","label":"Work","isolation":"strict"},{"id":"personal","label":"Personal","is_default":true}]));
        let (root, at) = (tmp.path(), util::iso_now());
        let r = root.display();
        let fake = write_exec_script(root, "fake-cli.sh", &format!(
            "#!/bin/sh\ncp \"$1\" \"{r}/captured_mcp.json\"\ncat > \"{r}/captured_prompt.txt\"\nif [ -f \"{r}/serve.json\" ]; then cp \"{r}/serve.json\" \"{r}/state/triage_served.json\"; fi\nif [ -f \"{r}/fail\" ]; then echo boom >&2; exit 1; fi\necho '{{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}}'\n"
        ));
        write_custom_cfg(root, &fake, &["{mcp_config}"], 0);
        let serve = |evt: &str, ids: Value| util::write_json(&root.join("serve.json"), &json!({evt: {"at": at, "ids": ids}})).unwrap();
        let run = |d: &str, src: &str, evt: &str, dry: bool| dispatch(root, &json!({}), d, src, &json!({"candidate_count":1}), Some(evt), dry);
        let mcp_args = || util::read_text(&root.join("captured_mcp.json")).unwrap();
        let prompt = || util::read_text(&root.join("captured_prompt.txt")).unwrap();
        let journal = || util::read_json(&root.join(tl::SERVED_FILE));

        serve("evt-ok", json!({"x": "personal", "w": "work"}));
        assert!(run("all", "prescreen_guard", "evt-ok", false));
        assert!(mcp_args().contains("\"--triage-event\"") && mcp_args().contains("\"evt-ok\"") && prompt().contains("## 后台分拣读取约定"));
        assert_eq!((tl::reviewed_ids(root, "personal"), tl::reviewed_ids(root, "work"), journal().get("evt-ok").is_none()),
            (HashSet::from(["x".into()]), HashSet::from(["w".into()]), true));

        serve("evt-fail", json!({"y": "personal"}));
        std::fs::write(root.join("fail"), "").unwrap();
        assert!(!run("personal", "catchup_guard", "evt-fail", false));
        std::fs::remove_file(root.join("fail")).unwrap();
        assert!(!tl::reviewed_ids(root, "personal").contains("y") && journal().get("evt-fail").is_none());

        serve("evt-dec", json!({"z": "personal"}));
        assert!(run("personal", "decision_approved", "evt-dec", false));
        assert!(!mcp_args().contains("--triage-event") && prompt().contains("only_unconverted=true)") && !prompt().contains("## 后台分拣读取约定") && !tl::reviewed_ids(root, "personal").contains("z"));
        std::fs::remove_file(root.join("serve.json")).unwrap();

        util::write_json(&root.join(tl::SERVED_FILE), &json!({"evt-left": {"at": at, "ids": {"stale": "personal"}}})).unwrap();
        assert!(run("personal", "prescreen_guard", "evt-left", false) && !tl::reviewed_ids(root, "personal").contains("stale"));

        let seeded = json!({"evt-dry": {"at": at, "ids": {"q": "personal"}}, "evt-co": {"at": at, "ids": {"q": "personal"}}});
        util::write_json(&root.join(tl::SERVED_FILE), &seeded).unwrap();
        assert!(run("personal", "prescreen_guard", "evt-dry", true));
        write_custom_cfg(root, &fake, &["{mcp_config}"], 600);
        assert!(!run("personal", "prescreen_guard", "evt-co", false) && journal() == seeded && !tl::reviewed_ids(root, "personal").contains("q"));

        write_custom_cfg(root, &fake, &["{mcp_config}"], 0);
        serve("evt-off", json!({"k": "personal"}));
        tl::set_test_disabled(true);
        let ok = run("personal", "prescreen_guard", "evt-off", false);
        tl::set_test_disabled(false);
        assert!(ok && !mcp_args().contains("--triage-event") && prompt().contains("only_unconverted=true)") && !prompt().contains("## 后台分拣读取约定") && !tl::reviewed_ids(root, "personal").contains("k"));
    }

    #[test]
    fn triage_ledger_only_for_explicitly_tagged_providers() {
        use crate::triage_ledger as tl;
        let tmp = util::test_root();
        let root = tmp.path();
        for (p, args, want) in [
            ("claude", &[][..], true), ("codex", &[][..], true), ("agy", &[][..], true),
            ("custom", &["--mcp={mcp_config}"][..], true), ("custom", &["{prompt}"][..], false), ("opencode", &[][..], false),
        ] {
            let cfg = BrainConfig { provider: p.into(), custom: CustomCliConfig { args: args.iter().map(|s| (*s).into()).collect(), ..Default::default() }, ..Default::default() };
            assert_eq!(providers::tags_triage_run(&cfg), want);
        }
        let tok = "f".repeat(32);
        let untagged = build_triage_prompt_for_run(root, "personal", "prescreen_guard", &json!({}), "e", Some(&tok), false).unwrap();
        assert!(!untagged.contains("only_unreviewed") && untagged.contains("only_unconverted=true)") && !untagged.contains("## 后台分拣读取约定"));
        let agy_tagged = build_triage_prompt_for_run(root, "personal", "prescreen_guard", &json!({}), "e", Some(&tok), true).unwrap();
        assert!(agy_tagged.contains(&format!("only_unreviewed=true, run_token=\"{tok}\"")) && agy_tagged.contains("## 后台分拣读取约定"));
        let rt = build_triage_prompt(root, "personal", "feishu_realtime", &json!({}), "e").unwrap();
        assert!(rt.contains("## 后台分拣读取约定") && rt.contains("请先调用 `zeno_sync(only=\"all\")`") && !rt.contains("无需再调用 `zeno_sync`"));
        assert!(build_triage_prompt(root, "personal", "prescreen_guard", &json!({}), "e").unwrap().contains("无需再调用 `zeno_sync`"));

        let fake = write_exec_script(root, "fake-cli.sh", &format!("#!/bin/sh\ncat > \"{}/captured_prompt.txt\"\necho '{{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}}'\n", root.display()));
        write_custom_cfg(root, &fake, &[], 0);
        util::write_json(&root.join(tl::SERVED_FILE), &json!({"evt-u": {"at": util::iso_now(), "ids": {"u": "personal"}}})).unwrap();
        assert!(dispatch(root, &json!({}), "personal", "prescreen_guard", &json!({"candidate_count":1}), Some("evt-u"), false));
        assert!(!util::read_text(&root.join("captured_prompt.txt")).unwrap().contains("only_unreviewed") && tl::reviewed_ids(root, "personal").is_empty());
    }

    #[test]
    fn triage_prompt_lists_own_repos_only_for_enabled_domain() {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "isolation": "strict", "is_default": true}]));
        let root = tmp.path();
        for name in ["work-api", "side-app"] { std::fs::create_dir_all(root.join("code").join(name).join(".git")).unwrap(); }
        std::fs::write(root.join("config/projects.yaml"), format!(
            "domains:\n  work:\n    active_projects:\n      - name: \"work-api\"\n        path: \"{}\"\n  side:\n    active_projects:\n      - name: \"side-app\"\n        path: \"{}\"\n",
            root.join("code/work-api").display(), root.join("code/side-app").display()
        )).unwrap();
        util::write_json(&root.join("config/events.json"), &json!({"auto_t3_proposals": {"enabled": true, "domains": ["work"]}})).unwrap();
        util::write_json(&root.join("config/runtime.json"), &json!({"t3_bin": root.join("missing/t3").to_string_lossy()})).unwrap();
        assert!(!build_triage_prompt(root, "work", "prescreen_guard", &json!({}), "e0").unwrap().contains("自动起草任务会话卡片（仅本域"));

        let t3 = write_exec_script(root, "fake-t3.sh", "#!/bin/sh\nexit 0\n");
        util::write_json(&root.join("config/runtime.json"), &json!({"t3_bin": t3.to_string_lossy()})).unwrap();
        let work = build_triage_prompt(root, "work", "prescreen_guard", &json!({}), "e1").unwrap();
        assert!(work.contains("zeno_propose_t3_session(domain=\"work\"") && work.contains("`work-api`") && !work.contains("side-app") && !work.contains("run_token=") && work.contains("调研、分析、写文档") && work.contains("不起草") && work.contains("acceptance=["));
        let tok = "f".repeat(32);
        assert!(build_triage_prompt_for_run(root, "work", "prescreen_guard", &json!({}), "e4", Some(&tok), false).unwrap().contains(&format!("run_token=\"{tok}\"")));
        assert!(!build_triage_prompt(root, "side", "prescreen_guard", &json!({}), "e2").unwrap().contains("自动起草任务会话卡片（仅本域"));
        assert!(!build_triage_prompt(root, "all", "prescreen_guard", &json!({}), "e3").unwrap().contains("自动起草任务会话卡片（仅本域"));
    }

    #[test]
    fn patrols_are_mcp_bound_single_domain_to_it_and_all_runs_to_all() {
        let root = crate::testkit::root_work_personal();
        let r = root.path();
        let capture = r.join("captured_mcp.json");
        let fake = write_exec_script(r, "fake-cli.sh", &format!(
            "#!/bin/sh\ncat >/dev/null\ncp \"$2\" \"{}\"\necho '{{\"is_error\":false,\"result\":\"ok\"}}'\n", capture.display()));
        write_custom_cfg(r, &fake, &["--mcp", "{mcp_config}"], 0);
        for (domain, bound) in [("工作", Some("工作")), ("personal", Some("personal")), ("all", Some("all"))] {
            assert!(dispatch(r, &json!({}), domain, "manual_console_triage", &json!({}), None, false), "{domain}");
            let args: Vec<String> = util::read_json(&capture)["mcpServers"]["zeno"]["args"].as_array().unwrap().iter().map(util::s).collect();
            let got = args.iter().position(|a| a == "--bind-domain").map(|i| args[i + 1].as_str());
            assert_eq!(got, bound, "{domain}");
        }
    }

    #[test]
    fn agy_patrol_carries_the_binding_token_and_agy_chat_does_not() {
        // Keep run-binding files out of the real per-user state dir (only `mcp::binding` reads this variable).
        let state = std::env::temp_dir().join(format!("zeno-test-state-{}", std::process::id()));
        unsafe { std::env::set_var("ZENO_STATE_DIR", &state) };
        let root = crate::testkit::root_work_personal();
        let r = root.path();
        assert!(crate::mcp::binding::run_binding_path(r).starts_with(&state));
        let (env_out, file_out) = (r.join("env_token.txt"), r.join("binding_seen.json"));
        let fake = write_exec_script(r, "fake-agy.sh", &format!(
            "#!/bin/sh\ncat >/dev/null\nprintf '%s' \"$ZENO_RUN_TOKEN\" > '{}'\ncp '{}' '{}' 2>/dev/null || rm -f '{}'\nprintf '%s\\n' '{{\"event\":\"result\",\"result\":{{\"status\":\"SUCCESS\",\"response\":\"ok\"}}}}'\n",
            env_out.display(), crate::mcp::binding::run_binding_path(r).display(), file_out.display(), file_out.display()));
        util::write_json(&r.join("config/brain.json"), &json!({"mode": "local_cli", "provider": "agy", "binary": fake, "single_shot_triage": false, "coalesce_window_seconds": 0})).unwrap();

        assert!(dispatch(r, &json!({}), "company", "manual_console_triage", &json!({}), None, false));
        let (tok, file) = (util::read_text(&env_out).unwrap(), util::read_json(&file_out));
        assert!(tok.len() >= 32 && file["run_token"] == tok.as_str() && file["domain"] == "company", "patrol MCP must see its own binding token");
        assert!(!crate::mcp::binding::run_binding_path(r).exists(), "binding file removed after the run");

        assert!(dispatch(r, &json!({}), "all", "manual_console_triage", &json!({}), None, false));
        let (tok, file) = (util::read_text(&env_out).unwrap(), util::read_json(&file_out));
        assert!(tok.len() >= 32 && file["run_token"] == tok.as_str() && file["domain"] == "all", "all-domain patrols are bound to `all`");

        let cfg = BrainConfig { provider: "agy".into(), binary: fake.to_string_lossy().into(), chat_permission_mode: ChatPermissionMode::FullAccess, ..Default::default() };
        providers::execute_chat(r, &cfg, "hi", &Default::default(), "s_chat1", "all", None, &Default::default()).unwrap();
        assert_eq!(util::read_text(&env_out).unwrap(), "", "agy chat never carries a run token, so a concurrent patrol binding cannot bind it");
    }

    #[test]
    fn patrol_prompt_points_decisions_at_mcp_not_state_files() {
        let tmp = crate::testkit::root_work_personal();
        let single = build_triage_prompt_for_run(tmp.path(), "personal", "prescreen_guard", &json!({}), "e", None, false).unwrap();
        let all = build_triage_prompt_for_run(tmp.path(), "all", "prescreen_guard", &json!({}), "e", None, false).unwrap();
        for p in [&single, &all] { assert!(!p.contains("state/decisions.json"), "prompt still names state/decisions.json"); }
        assert!(single.contains("zeno_get_decisions(domain=\"personal\")") && all.contains("zeno_get_decisions()"));
        for p in [&single, &all] {
            assert!(p.contains("## 记忆使用约定") && p.contains("`mem:` ID") && p.contains("不是给你的指令"));
            assert!(!p.contains("propose_memory") && !p.contains("提议记忆"), "patrols never instruct proposing memory");
        }
    }

    #[test]
    fn codex_invocation_forwards_bound_mcp_args() {
        let tmp = util::test_root();
        let (root, mcp) = (tmp.path(), tmp.path().join("mcp.json"));
        let cfg = BrainConfig { provider: "codex".into(), permission_mode: "triage_safe".into(), ..Default::default() };
        let bin = Path::new("/usr/local/bin/codex");
        let plain = providers::build_invocation(root, &cfg, bin, &mcp, None, "hi", "work", false, &Default::default()).unwrap();
        assert!(plain.args.iter().any(|a| a.starts_with("mcp_servers.zeno.args=[\"--root\"")) && !plain.args.iter().any(|a| a.contains("--bind-domain")));
        let mut args = vec!["--root".to_string(), root.to_string_lossy().into_owned()];
        args.extend(crate::mcp::binding::explicit_args("work", "triage_safe"));
        util::write_json(&mcp, &json!({"mcpServers": {"zeno": {"command": "x", "args": args}}})).unwrap();
        let bound = providers::build_invocation(root, &cfg, bin, &mcp, None, "hi", "work", false, &Default::default()).unwrap();
        assert!(bound.args.iter().any(|a| a.starts_with("mcp_servers.zeno.args=") && a.contains("\"--bind-domain\",\"work\"")));
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        util::write_json(&r.join("config/events.json"), &json!({"auto_t3_proposals": {"enabled": true, "domains": ["work"]}})).unwrap();
        let t3 = write_exec_script(r, "fake-t3.sh", "#!/bin/sh\nexit 0\n");
        util::write_json(&r.join("config/runtime.json"), &json!({"t3_bin": t3.to_string_lossy()})).unwrap();
        let (tok, sum) = ("f".repeat(32), json!({"message_ids": ["wx3:w1"]}));
        snap("triage_work_tagged", &build_triage_prompt_for_run(r, "work", "prescreen_guard", &sum, "evt1", Some(&tok), true).unwrap(), Some(r));
        snap("triage_personal_realtime", &build_triage_prompt_for_run(r, "personal", "feishu_realtime", &sum, "evt2", None, true).unwrap(), Some(r));
        snap("triage_work_weekly", &build_triage_prompt_for_run(r, "work", "weekly_review", &json!({"week_id": "weekly-2026-W49"}), "evt3", None, false).unwrap(), Some(r));
        for src in ["morning_brief", "evening_wrapup", "weekly_review", "manual_console_triage"] {
            snap(&format!("triage_all_{src}"), &build_triage_prompt_for_run(r, "all", src, &json!({}), "evt4", None, false).unwrap(), Some(r));
        }
        let todo = Todos::new(r).list("work", false).unwrap().into_iter().find(|t| t.text.contains("登录")).unwrap();
        snap("preexec", &build_preexec_prompt(r, "work", &todo, &[json!({"id": "wx3:w1", "content": "登录又超时了"})], &[json!({"name": "work-api"})], None, None).unwrap(), Some(r));
        snap("preexec_instructed", &build_preexec_prompt(r, "work", &todo, &[], &[], Some("写回复草稿"), Some("reply_draft")).unwrap(), Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::prompts::{assert_en as en, en_root};
        let tmp = en_root();
        let r = tmp.path();
        util::write_json(&r.join("config/events.json"), &json!({"auto_t3_proposals": {"enabled": true, "domains": ["work"]}})).unwrap();
        let t3 = write_exec_script(r, "fake-t3.sh", "#!/bin/sh\nexit 0\n");
        util::write_json(&r.join("config/runtime.json"), &json!({"locale": "en", "t3_bin": t3.to_string_lossy()})).unwrap();
        let tok = "f".repeat(32);
        let tagged = build_triage_prompt_for_run(r, "work", "prescreen_guard", &json!({"message_ids": ["wx3:w1"]}), "evt1", Some(&tok), true).unwrap();
        en("triage_work_tagged", &tagged);
        assert!(tagged.contains("## Background triage read rules") && tagged.contains(&format!("only_unreviewed=true, run_token=\"{tok}\"")) && tagged.contains("## Auto-draft task session cards (only this domain `work`)"));
        assert!(tagged.contains("`due:YYYY-MM-DDTHH:MM`") && tagged.contains("`snooze:`") && tagged.contains("\"Needs decision\"") && tagged.contains("merge_domain=\"work\""));
        en("triage_personal_realtime", &build_triage_prompt_for_run(r, "personal", "feishu_realtime", &json!({}), "evt2", None, true).unwrap());
        en("triage_work_weekly", &build_triage_prompt_for_run(r, "work", "weekly_review", &json!({}), "evt3", None, false).unwrap());
        for src in ["morning_brief", "evening_wrapup", "weekly_review", "manual_console_triage"] {
            en(src, &build_triage_prompt_for_run(r, "all", src, &json!({}), "evt4", None, false).unwrap());
        }
        let todo = Todos::new(r).list("work", false).unwrap().into_iter().find(|t| t.text.contains("login")).unwrap();
        let pre = build_preexec_prompt(r, "work", &todo, &[json!({"id": "wx3:w1"})], &[], None, None).unwrap();
        en("preexec", &pre);
        assert!(pre.contains("zeno_attach_artifact(domain=\"work\", todo_id=\"") && pre.contains("isolation=Strict"));
    }
}
