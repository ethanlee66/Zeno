//! Pluggable AI runner layer: local CLI agents (Claude / Codex / Agy / OpenCode / custom), Fast Brain HTTP, or optional webhook.
pub mod fast;
pub mod oneshot;
pub mod providers;
mod sandbox;
pub mod scope_paths;
pub mod webhook;

use crate::{base::{events::redact, util::{self, Lock, Result}}, data::records::chat::ChatPermissionMode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BrainConfig {
    pub mode: String, pub provider: String, pub model: String, pub effort: String,
    pub chat_permission_mode: ChatPermissionMode,
    pub timeout_seconds: u64, pub coalesce_window_seconds: u64, pub binary: String,
    pub extra_args: Vec<String>, pub custom: CustomCliConfig, pub webhook: WebhookConfig,
    pub fast_brain: FastBrainConfig,
    pub single_shot_triage: bool, pub triage_effort: String, pub triage_reuse_session: bool,
}
impl Default for BrainConfig {
    fn default() -> Self {
        Self {
            mode: "local_cli".into(), provider: "claude".into(), model: String::new(), effort: "medium".into(),
            chat_permission_mode: ChatPermissionMode::default(),
            timeout_seconds: 300, coalesce_window_seconds: 180, binary: String::new(), extra_args: vec![],
            custom: CustomCliConfig::default(), webhook: WebhookConfig::default(), fast_brain: FastBrainConfig::default(),
            single_shot_triage: true, triage_effort: "low".into(), triage_reuse_session: true,
        }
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
        if let Some(win) = events_cfg["coalesce_window_seconds"].as_u64() {
            cfg.coalesce_window_seconds = win.min(3600);
        }
        return finish("legacy_webhook", cfg);
    }
    if let Some(doc) = crate::base::config::example("brain").and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        && let Ok(cfg) = validate(&doc)
    {
        return finish("example", cfg);
    }
    finish("default", BrainConfig::default())
}

pub(crate) struct RunningGuard(std::path::PathBuf);
impl Drop for RunningGuard { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

pub(crate) fn start_running_guard(root: &Path, cfg: &BrainConfig, mode: &str, effort: &str, domain: &str, source: &str, event_id: &str) -> RunningGuard {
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
    let pid = doc["pid"].as_i64().unwrap_or(0);
    if pid <= 0 || pid > u32::MAX as i64 || !crate::base::platform::pid_alive(pid as u32) {
        let _ = std::fs::remove_file(&path);
        return json!({"running": false});
    }
    doc["running"] = json!(true);
    doc
}

pub fn recent_runs(root: &Path, limit: usize) -> Vec<Value> {
    let mut rows = util::jsonl_tail(&root.join("state/brain_runs.jsonl"), limit);
    rows.reverse();
    rows
}

pub(crate) fn append_run(root: &Path, record: &Value) {
    let path = root.join("state/brain_runs.jsonl");
    let Ok(_lock) = Lock::wait(&root.join("state/locks/brain-runs.lock"), 5.0) else { return };
    // A failed read (e.g. a Windows lock) must not replace the history with this one row.
    let Ok(text) = util::read_text(&path) else { return };
    let mut rows = util::parse_jsonl(&text);
    rows.push(record.clone());
    let mut bytes = Vec::new();
    for row in util::retained_tail(rows, 200) {
        if let Ok(line) = serde_json::to_string(&row) { bytes.extend_from_slice(line.as_bytes()); bytes.push(b'\n'); }
    }
    let _ = util::atomic_write(&path, &bytes);
}

pub fn runner_label(cfg: &BrainConfig) -> String {
    match cfg.mode.as_str() {
        "local_cli" if cfg.model.is_empty() => format!("local_cli:{}", cfg.provider),
        "local_cli" => format!("local_cli:{}/{}", cfg.provider, cfg.model),
        other => other.into(),
    }
}

pub fn public_summary(root: &Path) -> Value {
    let (_, cfg) = load(root, &util::read_json(&root.join("config/events.json"))).unwrap_or(("default", BrainConfig::default()));
    let ready = match cfg.mode.as_str() {
        "local_cli" => {
            let name = if cfg.provider == "custom" { cfg.custom.binary.as_str() }
                else if !cfg.binary.is_empty() { cfg.binary.as_str() }
                else { providers::spec(&cfg.provider).map_or("", |p| p.default_binary) };
            providers::resolve_binary(root, name).is_some()
        }
        mode => mode == "disabled" || mode == "webhook",
    };
    json!({"label": runner_label(&cfg), "ready": ready, "running": running_status(root)})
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
                    crate::base::usage::record(root, crate::base::usage::UsageRow {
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

    #[test]
    fn append_run_keeps_history_when_the_read_fails() {
        let root = util::test_root();
        let path = root.path().join("state/brain_runs.jsonl");
        append_run(root.path(), &json!({"n": 1}));
        append_run(root.path(), &json!({"n": 2}));
        assert_eq!(util::jsonl(&path).len(), 2);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(&path).unwrap();
        append_run(root.path(), &json!({"n": 3}));
        assert!(path.is_dir());
    }

    #[test]
    fn provider_invocations_and_claude_json_parsing_work() {
        let root = util::test_root();
        let (mcp, settings) = (root.path().join("mcp.json"), root.path().join("agy-settings.json"));
        let mut cfg = BrainConfig { provider: "claude".into(), model: "sonnet".into(), effort: "high".into(), ..Default::default() };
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

        let safe = providers::agy_session_settings(root.path(), None);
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
    fn codex_invocation_forwards_bound_mcp_args() {
        let tmp = util::test_root();
        let (root, mcp) = (tmp.path(), tmp.path().join("mcp.json"));
        let cfg = BrainConfig { provider: "codex".into(), ..Default::default() };
        let bin = Path::new("/usr/local/bin/codex");
        let plain = providers::build_invocation(root, &cfg, bin, &mcp, None, "hi", "work", false, &Default::default()).unwrap();
        assert!(plain.args.iter().any(|a| a.starts_with("mcp_servers.zeno.args=[\"--root\"")) && !plain.args.iter().any(|a| a.contains("--bind-domain")));
        let mut args = vec!["--root".to_string(), root.to_string_lossy().into_owned()];
        args.extend(crate::data::mcp_binding::explicit_args("work", "triage_safe"));
        util::write_json(&mcp, &json!({"mcpServers": {"zeno": {"command": "x", "args": args}}})).unwrap();
        let bound = providers::build_invocation(root, &cfg, bin, &mcp, None, "hi", "work", false, &Default::default()).unwrap();
        assert!(bound.args.iter().any(|a| a.starts_with("mcp_servers.zeno.args=") && a.contains("\"--bind-domain\",\"work\"")));
    }
}
