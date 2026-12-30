//! External pluggable runner adapter speaking the `zeno-runner-v1` JSON CLI protocol.
//! Executes the configured command directly (no shell) with stripped host-agent env vars.
use super::{
    MAX_STATUS_MESSAGES, ModelCatalog, package, RUNNER_STRIP_ENV, RunnerCapabilities, SessionSnapshot, StartSessionRequest,
    StartSessionResult, TaskRunner, parse_json_output, snapshot_from_json, trim_opt,
    valid_session_id,
};
use crate::{
    base::{events::{log_warn, redact}, i18n, plugin_package, runtime, util::{Result, expand, first_str}},
    engines::brain::providers,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalRunnerConfig {
    /// A path, a name on PATH, or `plugin:<id>` for an installed package (`package.rs`).
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Timeout for the `start` subcommand; default `DEFAULT_START_TIMEOUT_SECS`, clamped to 10–600s.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_timeout_secs: Option<u64>,
    /// Ask Zeno may start chat sub-agents on this plugin (design chat-subagents.md §2.6); off unless the owner opts in,
    /// since the plugin's sandbox is opaque to Zeno.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_spawn: bool,
}

/// Plugins may need to create a thread, register a project, retry and open an app (~85s worst case) before `start` returns.
const DEFAULT_START_TIMEOUT_SECS: u64 = 120;
const MIN_START_TIMEOUT_SECS: u64 = 10;
const MAX_START_TIMEOUT_SECS: u64 = 600;

impl ExternalRunnerConfig {
    pub fn start_timeout(&self) -> u64 {
        self.start_timeout_secs
            .unwrap_or(DEFAULT_START_TIMEOUT_SECS)
            .clamp(MIN_START_TIMEOUT_SECS, MAX_START_TIMEOUT_SECS)
    }
}

pub struct ExternalRunner {
    id: String,
    name: String,
    cfg: ExternalRunnerConfig,
    /// Runs instead of the configured command: a package version that is not active yet.
    candidate: Option<PathBuf>,
}

impl ExternalRunner {
    pub fn new(name: &str, cfg: ExternalRunnerConfig) -> Self {
        Self { id: format!("external:{name}"), name: name.into(), cfg, candidate: None }
    }

    pub(super) fn candidate(name: &str, cfg: ExternalRunnerConfig, program: PathBuf) -> Self {
        Self { candidate: Some(program), ..Self::new(name, cfg) }
    }

    /// The program's own `manifest` answer, or why there is none.
    pub(super) fn manifest(&self, root: &Path, timeout_secs: f64) -> Result<Value> {
        let out = self.run_sub(root, &runtime::strings(&["manifest"]), timeout_secs, None)?;
        plugin_package::answer(root, "manifest", timeout_secs, &out, parse_json_output)
    }

    fn resolve_command(&self, root: &Path) -> Result<PathBuf> {
        if let Some(program) = &self.candidate { return Ok(program.clone()); }
        let raw = self.cfg.command.trim();
        if let Some(id) = package::id_of(raw) { return package::program(root, id); }
        if raw.is_empty() { return Err(format!("外部执行器 {} 未配置 command", self.name)); }
        if crate::base::platform::has_path_sep(raw) || raw.starts_with('~') {
            let expanded = expand(raw);
            return crate::base::platform::resolve_explicit_binary(&expanded)
                .ok_or_else(|| format!("外部执行器 {} 的命令不存在：{}", self.name, expanded.display()));
        }
        providers::resolve_binary(root, raw)
            .ok_or_else(|| format!("未在 PATH 中找到外部执行器 {} 的命令：{raw}", self.name))
    }

    fn run_sub(&self, root: &Path, sub_args: &[String], timeout_secs: f64, stdin: Option<&str>) -> Result<runtime::Output> {
        let bin = self.resolve_command(root)?;
        let mut args = vec![bin.to_string_lossy().into_owned()];
        args.extend(self.cfg.args.iter().cloned());
        args.extend(sub_args.iter().cloned());
        let mut env = self.cfg.env.clone();
        env.insert("ZENO_RUNNER_PROTOCOL".into(), "1".into());
        env.insert("ZENO_ROOT".into(), root.to_string_lossy().into_owned());
        if let Some(id) = package::id_of(&self.cfg.command) {
            env.insert("ZENO_PLUGIN_STATE_DIR".into(), package::data_dir(root, id)?.to_string_lossy().into_owned());
        }
        Ok(runtime::run_with_env(root, &args, timeout_secs, None, stdin, &env, RUNNER_STRIP_ENV))
    }

    fn run_json(&self, root: &Path, sub_args: &[String], timeout_secs: f64, stdin: Option<&str>, label: &str) -> Result<Value> {
        let out = self.run_sub(root, sub_args, timeout_secs, stdin)?;
        if out.code != 0 {
            let detail = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            return Err(format!("{label}（exit {}）：{}", out.code, redact(detail, 320)));
        }
        parse_json_output(&out.stdout)
            .ok_or_else(|| format!("{label}：返回输出不是有效 JSON"))
    }

    fn fallback_caps(&self) -> RunnerCapabilities {
        RunnerCapabilities {
            id: self.id.clone(),
            label: self.cfg.label.clone().unwrap_or_else(|| format!("External ({})", self.name)),
            manages_worktree: false,
            supports_followup: true,
            supports_model_catalog: true,
            supports_open_external: false,
            supports_read_only: false,
            worktree_root: None,
        }
    }
}

impl TaskRunner for ExternalRunner {
    fn id(&self) -> &str { &self.id }

    fn capabilities(&self, root: &Path) -> RunnerCapabilities {
        let args = runtime::strings(&["manifest"]);
        let Ok(doc) = self.run_json(root, &args, 5.0, None, "读取外部执行器 manifest 失败") else {
            return self.fallback_caps();
        };
        let mut caps: RunnerCapabilities = serde_json::from_value(doc.clone()).unwrap_or_else(|_| self.fallback_caps());
        caps.id = self.id.clone();
        if caps.label.trim().is_empty() {
            caps.label = self.cfg.label.clone().unwrap_or_else(|| format!("External ({})", self.name));
        }
        if let Some(raw_root) = first_str(&doc, &["worktree_root"]) {
            caps.worktree_root = Some(expand(raw_root));
        }
        caps
    }

    fn is_available(&self, root: &Path) -> Result<()> {
        self.resolve_command(root).map(|_| ())
    }

    fn list_models(&self, root: &Path) -> ModelCatalog {
        let available = self.is_available(root).is_ok();
        if !available { return ModelCatalog { available: false, default: None, providers: vec![] }; }
        let args = runtime::strings(&["models"]);
        let Ok(doc) = self.run_json(root, &args, 10.0, None, "获取外部执行器模型列表失败") else {
            return ModelCatalog { available: true, default: None, providers: vec![] };
        };
        let mut cat: ModelCatalog = serde_json::from_value(doc).unwrap_or_default();
        cat.available = true;
        cat
    }

    fn start_session(&self, root: &Path, req: &StartSessionRequest) -> Result<StartSessionResult> {
        let mut sanitized = req.clone();
        sanitized.prompt = req.prompt.trim().to_string();
        let payload = serde_json::to_string(&sanitized).map_err(|e| e.to_string())?;
        let args = runtime::strings(&["start"]);
        let doc = self.run_json(root, &args, self.cfg.start_timeout() as f64, Some(&payload), &format!("外部执行器 {} start 失败", self.name))?;
        let session_id = first_str(&doc, &["session_id", "sessionId", "thread_id", "threadId", "id"])
            .filter(|id| valid_session_id(id))
            .map(str::to_string)
            .ok_or_else(|| format!("外部执行器 {} start 未返回有效 session_id", self.name))?;
        Ok(StartSessionResult {
            runner_id: self.id.clone(),
            session_id,
            project_id: first_str(&doc, &["project_id", "projectId"]).map(str::to_string),
            title: first_str(&doc, &["title"]).unwrap_or(&req.title).to_string(),
            link: first_str(&doc, &["link", "url"]).map(str::to_string),
            worktree_path: first_str(&doc, &["worktree_path", "worktreePath"]).map(str::to_string),
            base_ref: first_str(&doc, &["base_ref", "worktree"]).map(str::to_string).or_else(|| req.base_ref.clone()),
            branch: first_str(&doc, &["branch"]).map(str::to_string).or_else(|| req.branch.clone()),
            provider: first_str(&doc, &["provider", "providerInstanceId"]).map(str::to_string).or_else(|| req.provider.clone()),
            model: first_str(&doc, &["model"]).map(str::to_string).or_else(|| req.model.clone()),
            app_opened: doc["app_opened"].as_bool().unwrap_or(false),
        })
    }

    fn poll_status(&self, root: &Path, session_id: &str, messages: usize, timeout_secs: f64) -> Result<SessionSnapshot> {
        let args = vec![
            "status".into(),
            session_id.into(),
            "--messages".into(),
            messages.clamp(1, MAX_STATUS_MESSAGES).to_string(),
        ];
        let doc = self.run_json(root, &args, timeout_secs, None, &format!("外部执行器 {} status 失败", self.name))?;
        snapshot_from_json(&doc)
    }

    fn send_followup(&self, root: &Path, session_id: &str, message: &str) -> Result<Value> {
        let payload = serde_json::to_string(&json!({"message": message.trim()}))
            .map_err(|e| e.to_string())?;
        let args = vec!["send".into(), session_id.into()];
        self.run_json(root, &args, 25.0, Some(&payload), &format!("外部执行器 {} send 失败", self.name))
    }

    /// An error is what the owner reads; the technical reason goes to the log.
    fn stop_session(&self, root: &Path, session_id: &str) -> Result<Value> {
        let args = vec!["stop".into(), session_id.into()];
        self.run_json(root, &args, 15.0, None, &format!("外部执行器 {} stop 失败", self.name)).map_err(|why| {
            log_warn(root, &why);
            let label = trim_opt(self.cfg.label.as_deref()).map_or_else(|| self.capabilities(root).label, str::to_string);
            i18n::t(root, "err.runner_stop_failed", &[("label", &label)])
        })
    }

    fn open_external(&self, root: &Path, session_id: &str, workspace_path: &Path) -> Result<Value> {
        let payload = serde_json::to_string(&json!({
            "session_id": session_id,
            "workspace_path": workspace_path.to_string_lossy(),
        })).map_err(|e| e.to_string())?;
        let args = runtime::strings(&["open"]);
        let out = self.run_sub(root, &args, 10.0, Some(&payload))?;
        if out.code != 0 {
            let detail = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            return Err(format!("外部执行器 {} 打开桌面端失败：{}", self.name, redact(detail, 240)));
        }
        Ok(parse_json_output(&out.stdout).unwrap_or_else(|| json!({"ok": true, "workspace_path": workspace_path.to_string_lossy()})))
    }
}

pub fn external_entries(root: &Path) -> BTreeMap<String, ExternalRunnerConfig> {
    let raw = &runtime::config(root)["task_runner"]["external"];
    let mut out = BTreeMap::new();
    for (name, val) in raw.as_object().into_iter().flatten() {
        if super::valid_runner_name(name)
            && let Ok(cfg) = serde_json::from_value::<ExternalRunnerConfig>(val.clone())
            && trim_opt(Some(&cfg.command)).is_some()
        {
            out.insert(name.clone(), cfg);
        }
    }
    out
}
