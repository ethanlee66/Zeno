//! Pluggable task & coding session runners (`docs/design/coding-runners.md`).
//! Decouples approval cards, task sessions, coding-loop verification, and worktree reclaim from any
//! single coding agent. Built-in adapters (`codex`, `opencode`, `agy`) share Zeno's managed worktree
//! and background worker host; `external` adapters speak the `zeno-runner-v1` JSON CLI protocol.
pub mod agy;
pub mod claude;
pub mod codex;
pub mod events;
pub mod external;
pub mod managed_cli;
pub mod opencode;
pub mod registry;
pub mod worktree_mgr;

#[cfg(test)]
mod tests;

use crate::{
    api::Http,
    brain::providers,
    runtime,
    util::{Result, first_str, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Host-agent environment variables stripped before launching an unbound task runner child process.
pub const RUNNER_STRIP_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_*",
    "ZENO_MCP_ACTOR",
];

/// Strip list when the session intentionally exports `ZENO_BIND_DOMAIN` and `ZENO_BIND_PERMISSION_MODE` in `extra_env`
/// (`runtime::run_controlled` runs `strip_env` after `extra_env`, so `"ZENO_BIND_*"` would delete them).
pub const RUNNER_BOUND_STRIP_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_RUN_TOKEN",
    "ZENO_BIND_TRIAGE_EVENT",
    "ZENO_MCP_ACTOR",
];

#[derive(Clone, Debug)]
pub(crate) struct BoundMcpSpec {
    pub domain: String,
    pub command: String,
    pub args: Vec<String>,
}

impl BoundMcpSpec {
    pub fn mcp_servers_json(&self) -> Value {
        json!({
            "mcpServers": {
                "zeno": {
                    "command": self.command,
                    "args": self.args,
                }
            }
        })
    }
}

pub(crate) fn bound_mcp_spec(root: &Path, raw_domain: Option<&str>) -> Option<BoundMcpSpec> {
    let dom = trim_opt(raw_domain).filter(|d| !d.eq_ignore_ascii_case("all"))?;
    let command = providers::mcp_binary_path().to_string_lossy().into_owned();
    let root_str = root.to_string_lossy().into_owned();
    let args = vec![
        "--root".into(),
        root_str,
        "--bind-domain".into(),
        dom.to_string(),
        "--bind-permission-mode".into(),
        crate::mcp::binding::PERM_TODO_ADE.into(),
    ];
    Some(BoundMcpSpec { domain: dom.to_string(), command, args })
}

pub(crate) fn session_env_and_strip(
    root: &Path,
    raw_domain: Option<&str>,
) -> (BTreeMap<String, String>, &'static [&'static str]) {
    let mut env = BTreeMap::new();
    if let Some(spec) = bound_mcp_spec(root, raw_domain) {
        env.insert("ZENO_ROOT".into(), root.to_string_lossy().into_owned());
        env.insert(crate::mcp::binding::ENV_BIND_DOMAIN.into(), spec.domain);
        env.insert(crate::mcp::binding::ENV_BIND_PERMISSION_MODE.into(), crate::mcp::binding::PERM_TODO_ADE.into());
        (env, RUNNER_BOUND_STRIP_ENV)
    } else {
        (env, RUNNER_STRIP_ENV)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RunnerCapabilities {
    pub id: String,
    pub label: String,
    pub manages_worktree: bool,
    pub supports_followup: bool,
    pub supports_design_mode: bool,
    pub supports_model_catalog: bool,
    pub supports_open_external: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_root: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StartSessionRequest {
    pub workspace_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_title: Option<String>,
    pub title: String,
    pub prompt: String,
    pub workspace_kind: String,
    pub design_only: bool,
    pub use_worktree: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub model_options: BTreeMap<String, String>,
    pub open_app: bool,
    /// Per-session permission mode override (`"sandbox"` | `"full_access"`); `None` follows runner config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// Single canonical domain bound to this runner session (`zeno-mcp --bind-domain`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Optional todo ID this session serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    /// Human-typed instruction for Turn 1 shown in the UI timeline instead of the full system template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_prompt: Option<String>,
    /// Optional external read-only directory holding `inputs/` (attachments / screenshots) for code/worktree sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_dir: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StartSessionResult {
    pub runner_id: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub app_opened: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub raw: Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    #[default]
    Idle,
    Completed,
    Failed,
    Cancelled,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Idle => "idle",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" | "working" | "in_progress" | "executing" | "queued" | "pending" | "waiting" | "starting" => Self::Running,
            "completed" | "done" | "succeeded" | "success" => Self::Completed,
            "failed" | "error" => Self::Failed,
            "cancelled" | "canceled" | "aborted" => Self::Cancelled,
            _ => Self::Idle,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionMessage {
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSnapshot {
    pub state: SessionState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub messages: Vec<SessionMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<events::SessionProgress>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelOptionDesc {
    pub id: String,
    pub label: String,
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelEntry {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option: Option<ModelOptionDesc>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelProviderEntry {
    pub id: String,
    pub driver: String,
    pub label: String,
    pub models: Vec<ModelEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DefaultModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelCatalog {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<DefaultModelSelection>,
    #[serde(default)]
    pub providers: Vec<ModelProviderEntry>,
}

pub trait TaskRunner: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self, root: &Path) -> RunnerCapabilities;
    fn is_available(&self, root: &Path) -> Result<()>;
    fn list_models(&self, root: &Path) -> ModelCatalog;
    fn start_session(&self, root: &Path, req: &StartSessionRequest) -> Result<StartSessionResult>;
    fn poll_status(&self, root: &Path, session_id: &str, messages: usize, timeout_secs: f64) -> Result<SessionSnapshot>;
    fn send_followup(&self, root: &Path, session_id: &str, message: &str) -> Result<Value>;
    fn open_external(&self, _root: &Path, _session_id: &str, _workspace_path: &Path) -> Result<Value> {
        Err(format!("执行器 {} 不支持在外部应用打开会话", self.id()))
    }
}

pub fn trim_opt(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|v| !v.is_empty())
}

fn check_token(raw: &str, min: usize, max: usize, ok: impl Fn(u8) -> bool) -> bool {
    let t = raw.trim();
    t.len() >= min && t.len() <= max && !t.starts_with('-') && t.bytes().all(ok)
}

pub fn valid_session_id(id: &str) -> bool {
    check_token(id, 4, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

pub fn valid_git_ref(raw: &str) -> bool {
    let t = raw.trim();
    check_token(t, 1, 120, |b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
        && !t.starts_with('/')
        && !t.ends_with('/')
        && !t.contains("..")
        && !t.contains("//")
}

pub fn valid_model_token(raw: &str) -> bool {
    check_token(raw, 1, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'[' | b']'))
}

pub fn valid_option_token(raw: &str) -> bool {
    check_token(raw, 1, 64, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn valid_runner_name(raw: &str) -> bool {
    check_token(raw, 1, 48, |b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

pub fn parse_json_output(stdout: &str) -> Option<Value> {
    let t = stdout.trim();
    if t.is_empty() { return None; }
    serde_json::from_str(t).ok().or_else(|| {
        t.lines().rev().map(str::trim).find_map(|l| {
            ((l.starts_with('{') && l.ends_with('}')) || (l.starts_with('[') && l.ends_with(']')))
                .then(|| serde_json::from_str(l).ok())
                .flatten()
        })
    })
}

pub fn is_active(snap: &SessionSnapshot) -> bool {
    snap.state == SessionState::Running
}

/// Returns the latest non-user message text (secret-redacted), if any.
pub fn latest_assistant_text(snap: &SessionSnapshot) -> Option<String> {
    snap.messages
        .iter()
        .rev()
        .filter(|m| !m.role.trim().eq_ignore_ascii_case("user"))
        .find_map(|m| {
            let cleaned = providers::redact_secrets(&m.text).trim().to_string();
            (!cleaned.is_empty()).then_some(cleaned)
        })
}

/// A follow-up (rework ticket / design approval) carrying `nonce` has been answered when the session
/// is no longer running and a non-user message follows the user message containing `nonce`.
/// If the nonce scrolled out of the fetched window, an idle/finished session ≥ 10 minutes after
/// `sent_at` counts as answered.
pub fn replied_after_nonce(snap: &SessionSnapshot, nonce: &str, sent_at: &str) -> bool {
    if is_active(snap) || nonce.trim().is_empty() { return false; }
    let is_user = |m: &SessionMessage| m.role.trim().eq_ignore_ascii_case("user");
    match snap.messages.iter().rposition(|m| is_user(m) && m.text.contains(nonce)) {
        Some(i) => snap.messages[i + 1..].iter().any(|m| !is_user(m) && !m.text.trim().is_empty()),
        None => !snap.messages.is_empty() && chrono::DateTime::parse_from_rfc3339(sent_at)
            .is_ok_and(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_minutes() >= 10),
    }
}

/// Parse a generic JSON payload (e.g. from an external runner) into a normalized `SessionSnapshot`.
pub fn snapshot_from_json(doc: &Value) -> Result<SessionSnapshot> {
    if !doc.is_object() { return Err("执行器返回的状态不是 JSON 对象".into()); }
    let root_obj = if doc["snapshot"].is_object() { &doc["snapshot"] } else if doc["thread"].is_object() { &doc["thread"] } else { doc };
    let active_flag = !s(&root_obj["activeRunId"]).trim().is_empty()
        || root_obj["blockedOnThreadWait"] == true
        || root_obj["pendingRequestCount"].as_u64().unwrap_or(0) > 0;
    let raw_state = first_str(root_obj, &["state", "status"])
        .or_else(|| first_str(doc, &["state", "status"]))
        .unwrap_or("");
    let state = if active_flag { SessionState::Running } else { SessionState::parse(raw_state) };
    let known = !raw_state.is_empty()
        || active_flag
        || ["id", "session_id", "sessionId", "threadId"].iter().any(|k| !s(&root_obj[*k]).trim().is_empty())
        || doc["messages"].is_array()
        || root_obj["messages"].is_array();
    if !known { return Err("执行器返回的会话状态缺少必要字段".into()); }
    let raw_msgs = doc["messages"].as_array().or_else(|| root_obj["messages"].as_array());
    let messages = raw_msgs.into_iter().flatten().filter_map(|m| {
        let role = first_str(m, &["role"]).unwrap_or("assistant").trim().to_string();
        let text = first_str(m, &["text", "content", "summary"])
            .map(str::to_string)
            .or_else(|| {
                ["text", "content", "summary"].iter().find_map(|k| {
                    let v = &m[*k];
                    match v {
                        Value::Null => None,
                        Value::String(st) if !st.trim().is_empty() => Some(st.clone()),
                        Value::Array(_) | Value::Object(_) => serde_json::to_string(v).ok().filter(|st| !st.trim().is_empty()),
                        _ => None,
                    }
                })
            })?;
        let cleaned = providers::redact_secrets(&text).trim().to_string();
        (!cleaned.is_empty()).then_some(SessionMessage { role, text: cleaned })
    }).collect();
    let pick = |keys: &[&str]| first_str(root_obj, keys).or_else(|| first_str(doc, keys)).map(str::to_string);
    Ok(SessionSnapshot {
        state,
        started_at: pick(&["started_at", "startedAt", "created_at", "createdAt"]),
        updated_at: pick(&["updated_at", "updatedAt"]),
        messages,
        link: pick(&["link", "url"]),
        provider: pick(&["provider", "providerInstanceId"]),
        model: pick(&["model"]),
        branch: pick(&["branch"]),
        worktree_path: pick(&["worktree_path", "worktreePath"]),
        error: pick(&["error"]),
        progress: None,
    })
}

pub fn validate_request_tokens(req: &StartSessionRequest) -> Result<()> {
    if providers::redact_secrets(req.prompt.trim()).is_empty() {
        return Err("任务 Prompt 不能为空".into());
    }
    if req.use_worktree {
        if let Some(base) = trim_opt(req.base_ref.as_deref()).filter(|b| !valid_git_ref(b)) {
            return Err(format!("基线分支名格式无效：{base}"));
        }
        if let Some(br) = trim_opt(req.branch.as_deref()).filter(|b| !valid_git_ref(b)) {
            return Err(format!("新分支名格式无效：{br}"));
        }
    }
    for (kind, val) in [("provider", &req.provider), ("model", &req.model)] {
        if let Some(v) = trim_opt(val.as_deref()).filter(|v| !valid_model_token(v)) {
            return Err(format!("执行器 {kind} 格式无效：{v}"));
        }
    }
    for (k, v) in &req.model_options {
        if !valid_option_token(k) || !valid_option_token(v) {
            return Err(format!("执行器模型参数格式无效：{k}={v}"));
        }
    }
    if let Some(pm) = trim_opt(req.permission_mode.as_deref()) && normalize_permission_mode(Some(pm)).is_none() {
        return Err(format!("执行器权限模式无效：{pm}（仅支持 sandbox / full_access）"));
    }
    Ok(())
}

pub const PERM_SANDBOX: &str = "sandbox";
pub const PERM_FULL_ACCESS: &str = "full_access";

pub fn normalize_permission_mode(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("full_access" | "full-access" | "danger-full-access" | "bypass") => Some(PERM_FULL_ACCESS),
        Some("sandbox" | "workspace-write" | "workspace_write") => Some(PERM_SANDBOX),
        _ => None,
    }
}

/// Effective permission mode configured on `task_runner.runners.<runner_id>` (defaults to `"sandbox"`).
pub fn configured_permission_mode(root: &Path, runner_id: &str) -> &'static str {
    let id = runner_id.trim();
    let cfg = &runtime::config(root)["task_runner"]["runners"][id];
    if let Some(m) = normalize_permission_mode(cfg["permission_mode"].as_str()) {
        return m;
    }
    if id == "codex" && trim_opt(cfg["sandbox"].as_str()) == Some("danger-full-access") {
        return PERM_FULL_ACCESS;
    }
    PERM_SANDBOX
}

/// Effective permission mode for a session: explicit per-session override → runner config → `"sandbox"`.
pub fn effective_permission_mode(root: &Path, runner_id: &str, session_override: Option<&str>) -> &'static str {
    normalize_permission_mode(session_override).unwrap_or_else(|| configured_permission_mode(root, runner_id))
}

// ---- Facade functions used by proposals, verify, auto_mode, task_models, worktrees, reclaim ----

pub fn active_runner_id(root: &Path) -> String {
    registry::active_id(root)
}

pub fn check_available(root: &Path) -> Result<()> {
    let r = registry::resolve(root, None)?;
    r.is_available(root)
}

pub fn is_available(root: &Path) -> bool {
    check_available(root).is_ok()
}

/// Whether Ask Zeno may start chat sub-agents on `runner_id` (design chat-subagents.md §2.6): the owner's
/// `task_runner.runners.<id>.allow_spawn` (built-ins) or `task_runner.external.<name>.allow_spawn` (plugins). Defaults:
/// `agy` / `codex` on while sandboxed, off when switched to `full_access` (owner can opt back in explicitly);
/// `opencode` (no sandbox) and external plugins (opaque to Zeno) off.
pub fn allow_spawn(root: &Path, runner_id: &str) -> bool {
    let tr = &runtime::config(root)["task_runner"];
    let flag = |id: &str, default: bool| tr["runners"][id]["allow_spawn"].as_bool().unwrap_or(default);
    match runner_id.trim() {
        "codex" => {
            let full = configured_permission_mode(root, "codex") == PERM_FULL_ACCESS;
            flag("codex", !full)
        }
        "claude" => {
            let full = configured_permission_mode(root, "claude") == PERM_FULL_ACCESS;
            flag("claude", !full)
        }
        "agy" => {
            let full = configured_permission_mode(root, "agy") == PERM_FULL_ACCESS;
            flag("agy", !full)
        }
        "opencode" => flag("opencode", false),
        other => other.strip_prefix("external:").and_then(|n| external::external_entries(root).remove(n)).is_some_and(|c| c.allow_spawn),
    }
}

/// The active runner can take a chat sub-agent now (available and [`allow_spawn`]); else the owner-facing reason.
pub fn spawn_allowed(root: &Path) -> std::result::Result<(), String> {
    let id = active_runner_id(root);
    if let Err(e) = check_available(root) {
        return Err(crate::i18n::t(root, "spawn.refused.runner_unavailable", &[("runner", &id), ("error", &crate::events::redact(&e, 160))]));
    }
    if !allow_spawn(root, &id) { return Err(crate::i18n::t(root, "spawn.refused.runner", &[("runner", &id)])); }
    Ok(())
}

pub fn capabilities(root: &Path, runner_id: Option<&str>) -> Option<RunnerCapabilities> {
    registry::resolve(root, runner_id).ok().map(|r| r.capabilities(root))
}

pub fn list_models(root: &Path) -> Value {
    list_models_for(root, None)
}

pub fn list_models_for(root: &Path, runner_id: Option<&str>) -> Value {
    let Ok(runner) = registry::resolve(root, runner_id) else {
        return json!({"ok": true, "runner_available": false, "runner_id": "", "capabilities": null, "default": null, "providers": []});
    };
    let caps = runner.capabilities(root);
    let cat = runner.list_models(root);
    json!({
        "ok": true,
        "runner_available": cat.available,
        "runner_id": caps.id,
        "capabilities": caps,
        "default": cat.default,
        "providers": cat.providers,
    })
}

pub fn models_api(root: &Path, runner_id: Option<&str>) -> Result<Http> {
    let mut out = list_models_for(root, runner_id);
    out["task_defaults"] = crate::task_models::preview(root, &out);
    out["runners"] = registry::summary_list(root);
    if trim_opt(runner_id).is_none() {
        let active_id = s(&out["runner_id"]);
        let mut all_providers: Vec<ModelProviderEntry> = serde_json::from_value(out["providers"].clone())
            .unwrap_or_default();
        for p in &mut all_providers {
            if p.runner_id.is_none() && !active_id.is_empty() {
                p.runner_id = Some(active_id.clone());
            }
        }
        let norm_drv = |raw: &str| match raw.trim().to_ascii_lowercase().as_str() {
            "antigravity" => "agy".to_string(),
            "claudeagent" => "claude".to_string(),
            other => other.to_string(),
        };
        let mut seen_drivers: Vec<String> = all_providers.iter().map(|p| norm_drv(&p.driver)).collect();
        for runner in registry::all(root) {
            let rid = runner.id().to_string();
            if rid == active_id || runner.is_available(root).is_err() {
                continue;
            }
            let cat = runner.list_models(root);
            if !cat.available { continue; }
            for mut p in cat.providers {
                let nd = norm_drv(&p.driver);
                if seen_drivers.contains(&nd) {
                    continue;
                }
                seen_drivers.push(nd);
                p.runner_id = Some(rid.clone());
                all_providers.push(p);
            }
        }
        out["all_providers"] = serde_json::to_value(&all_providers).unwrap_or_else(|_| json!([]));
    }
    Ok((200, out))
}

pub fn start_session(root: &Path, runner_id: Option<&str>, req: &StartSessionRequest) -> Result<StartSessionResult> {
    validate_request_tokens(req)?;
    let runner = registry::resolve(root, runner_id)?;
    runner.is_available(root)?;
    runner.start_session(root, req)
}

pub fn poll_status(root: &Path, runner_id: Option<&str>, session_id: &str, messages: usize, timeout_secs: f64) -> Result<SessionSnapshot> {
    let sid = session_id.trim();
    if !valid_session_id(sid) { return Err("session_id 格式无效".into()); }
    let runner = registry::resolve(root, runner_id)?;
    runner.poll_status(root, sid, messages.clamp(1, 20), timeout_secs)
}

pub fn probe_idle(root: &Path, runner_id: Option<&str>, session_id: &str) -> Result<bool> {
    let snap = poll_status(root, runner_id, session_id, 1, 6.0)?;
    Ok(!is_active(&snap))
}

pub fn send_followup(root: &Path, runner_id: Option<&str>, session_id: &str, message: &str) -> Result<Value> {
    send_followup_with_display(root, runner_id, session_id, message, None)
}

pub fn send_followup_with_display(
    root: &Path,
    runner_id: Option<&str>,
    session_id: &str,
    message: &str,
    display_text: Option<&str>,
) -> Result<Value> {
    let sid = session_id.trim();
    if !valid_session_id(sid) { return Err("session_id 格式无效".into()); }
    let clean = providers::redact_secrets(message.trim());
    if clean.is_empty() { return Err("消息内容不能为空".into()); }
    if display_text.is_some() && managed_cli::read_meta(root, sid)?.is_some() {
        return managed_cli::send_followup_with_display(root, sid, &clean, display_text);
    }
    let runner = registry::resolve(root, runner_id)?;
    let caps = runner.capabilities(root);
    if !caps.supports_followup {
        return Err(format!("执行器 {} 不支持向已有会话发送跟进消息", caps.label));
    }
    runner.send_followup(root, sid, &clean)
}

pub fn open_external(root: &Path, runner_id: Option<&str>, session_id: &str, workspace_path: &Path) -> Result<Value> {
    let runner = registry::resolve(root, runner_id)?;
    runner.open_external(root, session_id, workspace_path)
}

pub fn all_worktree_roots(root: &Path) -> Vec<PathBuf> {
    registry::all_worktree_roots(root)
}

pub fn run_worker(root: &Path, session_id: &str) -> Result<Value> {
    managed_cli::run_worker(root, session_id)
}
