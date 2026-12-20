//! Built-in Codex CLI (`codex`) task runner adapter.
//! Uses `codex exec --json` for the initial turn and `codex exec resume <thread_id> --json` for follow-ups.
use super::{
    ModelCatalog, ModelEntry, ModelOptionDesc, ModelProviderEntry,
    RunnerCapabilities, SessionSnapshot, StartSessionRequest, StartSessionResult, TaskRunner,
    events::SessionEventRecorder,
    managed_cli::{self, ManagedSessionMeta, TurnOutput},
    trim_opt, valid_model_token, worktree_mgr,
};
use crate::{
    brain::providers,
    events::redact,
    runtime,
    util::{self, Result, expand, first_str, s},
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};

pub struct CodexRunner;

type CodexCacheEntry = (PathBuf, Option<SystemTime>, Vec<(String, Option<String>)>);
static CODEX_MODEL_CACHE: LazyLock<Mutex<Option<CodexCacheEntry>>> = LazyLock::new(Default::default);

fn cached_codex_models() -> Vec<(String, Option<String>)> {
    let cache_path = expand("~/.codex/models_cache.json");
    let mtime = fs::metadata(&cache_path).ok().and_then(|m| m.modified().ok());
    if let Ok(guard) = CODEX_MODEL_CACHE.lock()
        && let Some((prev_path, prev_mtime, items)) = guard.as_ref()
        && prev_path == &cache_path
        && *prev_mtime == mtime
    {
        return items.clone();
    }
    let cache = util::read_json(&cache_path);
    let rows: Vec<CacheModelRow> = serde_json::from_value(cache["models"].clone()).unwrap_or_default();
    let mut items = Vec::new();
    for row in rows {
        if row.visibility.as_deref() == Some("list")
            && let Some(slug) = trim_opt(row.slug.as_deref())
        {
            items.push((slug.to_string(), row.display_name));
        }
    }
    if let Ok(mut guard) = CODEX_MODEL_CACHE.lock() {
        *guard = Some((cache_path, mtime, items.clone()));
    }
    items
}

fn runner_cfg(root: &Path) -> Value {
    runtime::config(root)["task_runner"]["runners"]["codex"].clone()
}

pub fn find_binary(root: &Path) -> Result<PathBuf> {
    let cfg = runner_cfg(root);
    let configured = s(&cfg["binary"]);
    if let Some(raw) = trim_opt(Some(&configured)) {
        return providers::resolve_binary(root, raw)
            .ok_or_else(|| format!("config/runtime.json 配置的 codex binary 不存在：{}", expand(raw).display()));
    }
    if let Some(doc) = util::read_json_opt(&root.join("config/brain.json")).ok().flatten()
        && s(&doc["provider"]).trim().eq_ignore_ascii_case("codex")
        && let Some(raw) = trim_opt(doc["binary"].as_str())
    {
        return providers::resolve_binary(root, raw)
            .ok_or_else(|| format!("config/brain.json 配置的 codex binary 不存在：{}", expand(raw).display()));
    }
    providers::resolve_binary(root, "codex")
        .ok_or_else(|| "未找到 codex CLI（已检查 PATH 与常用目录），请先安装 Codex CLI，或在「设置 → 常规 → 网络与快捷键」补充额外 PATH，或在 config/runtime.json 配置 task_runner.runners.codex.binary".into())
}

fn effort_option() -> ModelOptionDesc {
    ModelOptionDesc {
        id: "reasoningEffort".into(),
        label: "推理强度".into(),
        values: runtime::strings(&["low", "medium", "high", "xhigh"]),
        default: Some("medium".into()),
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CacheModelRow {
    slug: Option<String>,
    display_name: Option<String>,
    visibility: Option<String>,
}

fn push_model(list: &mut Vec<ModelEntry>, id: &str, label: Option<&str>) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) { return; }
    if list.iter().any(|m| m.id == clean) { return; }
    list.push(ModelEntry {
        id: clean.into(),
        label: trim_opt(label).unwrap_or(clean).into(),
        option: Some(effort_option()),
    });
}

fn normalize_effort(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "xhigh" | "max" => Some("xhigh"),
        _ => None,
    }
}

fn append_bound_mcp_args(root: &Path, meta: &ManagedSessionMeta, args: &mut Vec<String>) {
    let Some(spec) = super::bound_mcp_spec_for_meta(root, meta) else { return };
    let serialized = spec.args.iter().map(|a| providers::toml_string(a)).collect::<Vec<_>>().join(",");
    args.extend([
        "-c".into(), format!("mcp_servers.zeno.command={}", providers::toml_string(&spec.command)),
        "-c".into(), format!("mcp_servers.zeno.args=[{serialized}]"),
    ]);
}

pub(crate) fn build_turn_args(root: &Path, meta: &ManagedSessionMeta, bin: &Path) -> Vec<String> {
    let effort = meta.model_options.get("reasoningEffort")
        .or_else(|| meta.model_options.get("effort"))
        .and_then(|v| normalize_effort(v));

    let mut args = vec![bin.to_string_lossy().into_owned(), "exec".into()];
    if let Some(tid) = trim_opt(meta.native_session_id.as_deref()) {
        args.extend(["resume".into(), tid.into(), "--json".into()]);
        if meta.design_only {
            args.extend(["-c".into(), "sandbox_mode=\"read-only\"".into()]);
        } else {
            args.push("--dangerously-bypass-approvals-and-sandbox".into());
        }
        if meta.workspace_kind == crate::task_session::SESSION_DIR {
            args.push("--skip-git-repo-check".into());
        }
        append_bound_mcp_args(root, meta, &mut args);
        if let Some(m) = trim_opt(meta.model.as_deref()) { args.extend(["-m".into(), m.into()]); }
        if let Some(e) = effort { args.extend(["-c".into(), format!("model_reasoning_effort=\"{e}\"")]); }
        args.push("-".into());
        return args;
    }

    args.extend(["--json".into(), "-C".into(), meta.workspace_path.clone()]);
    if meta.design_only {
        args.extend(["-s".into(), "read-only".into()]);
    } else {
        args.push("--dangerously-bypass-approvals-and-sandbox".into());
    }
    if meta.workspace_kind == crate::task_session::SESSION_DIR {
        args.push("--skip-git-repo-check".into());
    }
    append_bound_mcp_args(root, meta, &mut args);
    if let Some(m) = trim_opt(meta.model.as_deref()) {
        args.extend(["-m".into(), m.into()]);
    }
    if let Some(e) = effort {
        args.extend(["-c".into(), format!("model_reasoning_effort=\"{e}\"")]);
    }
    args.push("-".into());
    args
}

#[derive(Debug, Default)]
pub(crate) struct CodexTurnParsed {
    pub thread_id: Option<String>,
    pub text: Option<String>,
    pub err: Option<String>,
    pub turn_failed: bool,
    pub saw_turn_completed: bool,
}

pub(crate) fn parse_codex_jsonl(stdout: &str) -> CodexTurnParsed {
    let mut parsed = CodexTurnParsed::default();
    for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
        let Ok(doc) = serde_json::from_str::<Value>(line) else { continue };
        let ty = s(&doc["type"]);
        if ty == "thread.started" {
            if let Some(tid) = first_str(&doc, &["thread_id", "threadId", "id"]) {
                parsed.thread_id = Some(tid.to_string());
            }
        } else if ty == "item.completed" {
            let item = &doc["item"];
            let item_type = s(&item["type"]);
            if item_type.is_empty() || item_type == "agent_message" || item_type == "message" {
                if let Some(text) = first_str(item, &["text", "content"]).map(str::trim).filter(|t| !t.is_empty()) {
                    parsed.text = Some(text.to_string());
                }
            }
        } else if ty == "turn.completed" {
            parsed.saw_turn_completed = true;
            parsed.turn_failed = false;
        } else if matches!(ty.as_str(), "turn.failed" | "error") {
            if ty == "turn.failed" {
                parsed.turn_failed = true;
            }
            let msg = first_str(&doc, &["message", "error"])
                .or_else(|| first_str(&doc["error"], &["message"]))
                .unwrap_or("");
            if !msg.trim().is_empty() { parsed.err = Some(msg.trim().to_string()); }
        }
    }
    parsed
}

pub fn execute_turn(
    root: &Path,
    meta: &ManagedSessionMeta,
    prompt: &str,
    stdout_log: &Path,
    stderr_log: &Path,
    recorder: &Arc<SessionEventRecorder>,
) -> Result<TurnOutput> {
    execute_turn_with_env(root, meta, prompt, stdout_log, stderr_log, recorder, None)
}

pub fn execute_turn_with_env(
    root: &Path,
    meta: &ManagedSessionMeta,
    prompt: &str,
    _stdout_log: &Path,
    stderr_log: &Path,
    recorder: &Arc<SessionEventRecorder>,
    transient_env: Option<&BTreeMap<String, String>>,
) -> Result<TurnOutput> {
    let bin = find_binary(root)?;
    let args = build_turn_args(root, meta, &bin);
    let cwd = PathBuf::from(&meta.workspace_path);
    let (mut env, strip_env) = super::session_env_and_strip_for_meta(root, meta);
    if let Some(extra) = transient_env {
        for (k, v) in extra {
            env.insert(k.clone(), v.clone());
        }
    }
    let out = managed_cli::with_turn_control(root, &meta.session_id, meta.turn_count.max(1), recorder, |ctl| {
        runtime::run_controlled(root, &args, 0.0, Some(&cwd), Some(prompt), &env, strip_env, ctl)
    });
    let _ = fs::write(stderr_log, &out.stderr);
    let usage = providers::cli_usage("codex", &out.stdout);
    let resolved_model = meta.model.clone();
    let parsed = parse_codex_jsonl(&out.stdout);
    let fallback_text = parsed.text.or_else(|| {
        let t = out.stdout.trim();
        (!t.is_empty() && !t.starts_with('{')).then(|| t.to_string())
    });
    if out.code == runtime::CANCELLED_EXIT_CODE
        || managed_cli::is_turn_cancelled(root, &meta.session_id, meta.turn_count.max(1))
    {
        return Ok(TurnOutput {
            ok: false,
            cancelled: true,
            native_session_id: parsed.thread_id,
            assistant_text: fallback_text,
            error: None,
            usage,
            resolved_model,
        });
    }
    if out.code != 0 || parsed.turn_failed || (parsed.err.is_some() && !parsed.saw_turn_completed && fallback_text.is_none()) {
        let detail = parsed.err.unwrap_or_else(|| {
            let raw = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            redact(raw, 320)
        });
        return Ok(TurnOutput {
            ok: false,
            cancelled: false,
            native_session_id: parsed.thread_id,
            assistant_text: fallback_text,
            error: Some(format!("codex exec 失败（exit {}）：{detail}", out.code)),
            usage,
            resolved_model,
        });
    }
    Ok(TurnOutput {
        ok: true,
        cancelled: false,
        native_session_id: parsed.thread_id,
        assistant_text: fallback_text,
        error: None,
        usage,
        resolved_model,
    })
}

impl TaskRunner for CodexRunner {
    fn id(&self) -> &str { "codex" }

    fn capabilities(&self, root: &Path) -> RunnerCapabilities {
        RunnerCapabilities {
            id: "codex".into(),
            label: "Codex CLI".into(),
            manages_worktree: false,
            supports_followup: true,
            supports_design_mode: true,
            supports_model_catalog: true,
            supports_open_external: false,
            worktree_root: Some(worktree_mgr::default_worktree_root(root)),
        }
    }

    fn is_available(&self, root: &Path) -> Result<()> {
        find_binary(root).map(|_| ())
    }

    fn list_models(&self, root: &Path) -> ModelCatalog {
        let available = find_binary(root).is_ok();
        let mut models = vec![];
        for item in runner_cfg(root)["models"].as_array().into_iter().flatten() {
            push_model(&mut models, &s(item), None);
        }
        for (slug, display_name) in cached_codex_models() {
            push_model(&mut models, &slug, display_name.as_deref());
        }
        if models.is_empty() {
            for slug in ["gpt-5.4", "gpt-5.3-codex", "o3"] {
                push_model(&mut models, slug, None);
            }
        }
        ModelCatalog {
            available,
            default: None,
            providers: vec![ModelProviderEntry {
                id: "codex".into(),
                driver: "codex".into(),
                label: "Codex".into(),
                models,
                runner_id: None,
            }],
        }
    }

    fn start_session(&self, root: &Path, req: &StartSessionRequest) -> Result<StartSessionResult> {
        managed_cli::start_session(root, self.id(), req)
    }

    fn poll_status(&self, root: &Path, session_id: &str, messages: usize, _timeout_secs: f64) -> Result<SessionSnapshot> {
        managed_cli::poll_status(root, session_id, messages)
    }

    fn send_followup(&self, root: &Path, session_id: &str, message: &str) -> Result<Value> {
        managed_cli::send_followup(root, session_id, message)
    }

    fn stop_session(&self, root: &Path, session_id: &str) -> Result<Value> {
        managed_cli::stop_session(root, session_id)
    }
}
