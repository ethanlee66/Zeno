//! Built-in OpenCode CLI (`opencode`) task runner adapter.
//! Uses `opencode run --format json --dir <workspace>` and resumes via `--session <id>`.
use super::{
    ModelCatalog, ModelEntry, ModelOptionDesc, ModelProviderEntry, RUNNER_STRIP_ENV,
    RunnerCapabilities, SessionSnapshot, StartSessionRequest, StartSessionResult, TaskRunner,
    events::SessionEventRecorder,
    managed_cli::{self, TurnOutput},
    trim_opt, valid_model_token,
};
use crate::{
    base::{events::redact, runtime, usage::ContextUsage, util::{Result, first_str, s}},
    data::{git_tools, records::runner::ManagedSessionMeta},
    engines::brain::providers::{self, opencode::{find_binary, runner_cfg}},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

pub struct OpenCodeRunner;

const MODEL_CACHE_TTL: Duration = Duration::from_secs(300);
const INLINE_PROMPT_MAX_BYTES: usize = 60 * 1024;

/// Windows always uses the file: `opencode` is an npm `.cmd` shim there, and std refuses `\r`/`\n` in batch-file
/// arguments (command lines also cap at 32,767 chars).
pub(crate) fn use_prompt_file(prompt: &str, windows: bool) -> bool { windows || prompt.len() > INLINE_PROMPT_MAX_BYTES }

type ModelCacheEntry = (PathBuf, Instant, Vec<String>);
static MODEL_CACHE: LazyLock<Mutex<Option<ModelCacheEntry>>> = LazyLock::new(Default::default);

fn variant_option() -> ModelOptionDesc {
    ModelOptionDesc {
        id: "variant".into(),
        label: "推理强度".into(),
        values: runtime::strings(&["minimal", "low", "medium", "high", "max"]),
        default: None,
    }
}

fn push_model(list: &mut Vec<ModelEntry>, id: &str) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) || list.iter().any(|m| m.id == clean) { return; }
    list.push(ModelEntry { id: clean.into(), label: clean.into(), option: Some(variant_option()) });
}

fn discover_cli_models(root: &Path, bin: &Path) -> Vec<String> {
    if !cfg!(test) {
        if let Ok(guard) = MODEL_CACHE.lock()
            && let Some((cached_bin, at, items)) = guard.as_ref()
            && cached_bin == bin && at.elapsed() < MODEL_CACHE_TTL
        {
            return items.clone();
        }
    }
    let args = vec![bin.to_string_lossy().into_owned(), "models".into()];
    let out = runtime::run_with_env(root, &args, 10.0, None, None, &BTreeMap::new(), RUNNER_STRIP_ENV);
    let items: Vec<String> = if out.code == 0 {
        out.stdout.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && l.contains('/') && valid_model_token(l))
            .map(str::to_string)
            .collect()
    } else {
        vec![]
    };
    if !cfg!(test) && let Ok(mut guard) = MODEL_CACHE.lock() {
        *guard = Some((bin.to_path_buf(), Instant::now(), items.clone()));
    }
    items
}

pub(crate) fn build_turn_args(
    root: &Path,
    meta: &ManagedSessionMeta,
    bin: &Path,
    prompt: &str,
    prompt_file: Option<&Path>,
) -> Vec<String> {
    let cfg = runner_cfg(root);
    let mut args = vec![
        bin.to_string_lossy().into_owned(),
        "run".into(),
        "--format".into(), "json".into(),
        "--dir".into(), meta.workspace_path.clone(),
    ];
    if let Some(sid) = trim_opt(meta.native_session_id.as_deref()) {
        args.extend(["--session".into(), sid.into()]);
    } else if let Some(title) = trim_opt(Some(&meta.title)) {
        args.extend(["--title".into(), title.into()]);
    }
    if let Some(m) = trim_opt(meta.model.as_deref()) {
        args.extend(["-m".into(), m.into()]);
    }
    if let Some(v) = meta.model_options.get("variant")
        .or_else(|| meta.model_options.get("effort"))
        .and_then(|v| trim_opt(Some(v)))
    {
        args.extend(["--variant".into(), v.into()]);
    }
    if cfg["auto_approve"].as_bool().unwrap_or(false) && !meta.design_only {
        args.push("--auto".into());
    }
    if let Some(pf) = prompt_file {
        // Message first: `-f/--file` is a yargs array option and would swallow a trailing positional as a 2nd file.
        args.push("Follow the full task instructions in the attached file.".into());
        args.extend(["-f".into(), pf.to_string_lossy().into_owned()]);
    } else {
        // End option parsing before an inline prompt so prompts starting with `-` (e.g. markdown lists) aren't parsed as flags.
        args.push("--".into());
        args.push(prompt.to_string());
    }
    args
}

/// Session-scoped OpenCode config: the bound Zeno MCP server, and access to the card's own directory when that is
/// outside the cwd (`opencode run` otherwise rejects every path out there).
pub(crate) fn session_config(root: &Path, meta: &ManagedSessionMeta) -> Option<Value> {
    let mut cfg = json!({});
    if let Some(spec) = super::bound_mcp_spec_for_meta(root, meta) {
        let mut cmd = vec![spec.command];
        cmd.extend(spec.args);
        cfg["mcp"] = json!({"zeno": {"type": "local", "command": cmd, "enabled": true}});
    }
    if let Some(dir) = meta.own_session_dir() {
        let glob_dir = dir.to_string_lossy().replace('\\', "/");
        let glob_dir = glob_dir.trim_end_matches('/');
        cfg["permission"] = json!({"external_directory": {format!("{glob_dir}/**"): "allow"}});
    }
    cfg.as_object().is_some_and(|o| !o.is_empty()).then_some(cfg)
}

pub(crate) fn parse_opencode_json(stdout: &str) -> (Option<String>, Option<String>, Option<String>) {
    let (mut session_id, mut chunks, mut last_err) = (None, Vec::<String>::new(), None);
    for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
        let Ok(doc) = serde_json::from_str::<Value>(line) else { continue };
        if session_id.is_none() {
            session_id = first_str(&doc, &["sessionID", "session_id", "sessionId"])
                .or_else(|| first_str(&doc["part"], &["sessionID", "session_id"]))
                .map(str::to_string);
        }
        let ty = s(&doc["type"]);
        if ty == "text" {
            if let Some(t) = first_str(&doc["part"], &["text"]).or_else(|| first_str(&doc, &["text"])) {
                if !t.trim().is_empty() { chunks.push(t.to_string()); }
            }
        } else if ty == "error" {
            let msg = first_str(&doc, &["message", "error"])
                .or_else(|| first_str(&doc["error"], &["message", "name"]))
                .unwrap_or("");
            if !msg.trim().is_empty() { last_err = Some(msg.trim().to_string()); }
        } else if let Some(t) = first_str(&doc, &["response", "content"]).map(str::trim).filter(|t| !t.is_empty()) {
            chunks.push(t.to_string());
        }
    }
    let text = if chunks.is_empty() { None } else { Some(chunks.join("\n")) };
    (session_id, text, last_err)
}

/// The tokens of the last step: it read the whole conversation. OpenCode does not say how much fits.
fn context_usage(stdout: &str) -> Option<ContextUsage> {
    stdout.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter(|d| d["type"] == "step_finish")
        .find_map(|d| ContextUsage::new(d["part"]["tokens"]["total"].as_u64()?, 0))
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
    stdout_log: &Path,
    stderr_log: &Path,
    recorder: &Arc<SessionEventRecorder>,
    transient_env: Option<&BTreeMap<String, String>>,
) -> Result<TurnOutput> {
    if meta.design_only {
        return Err("OpenCode CLI 暂不支持只读审查/方案模式（无内建只读沙箱），请改用沙箱执行模式或切换为 Claude / Antigravity / Codex".into());
    }
    let bin = find_binary(root)?;
    let prompt_file = use_prompt_file(prompt, cfg!(windows)).then(|| {
        stdout_log.with_extension("input.md")
    });
    if let Some(pf) = &prompt_file {
        fs::write(pf, prompt).map_err(|e| format!("写入 OpenCode 临时指令文件失败：{e}"))?;
    }
    let args = build_turn_args(root, meta, &bin, prompt, prompt_file.as_deref());
    let cwd = PathBuf::from(&meta.workspace_path);
    let (mut extra_env, strip_env) = super::session_env_and_strip_for_meta(root, meta);
    if let Some(extra) = transient_env {
        for (k, v) in extra {
            runtime::env_set(&mut extra_env, k.clone(), v.clone());
        }
    }
    if std::env::var_os("OPENCODE_CONFIG_CONTENT").is_none() && let Some(cfg) = session_config(root, meta) {
        runtime::env_set(&mut extra_env, "OPENCODE_CONFIG_CONTENT", cfg.to_string());
    }
    let out = managed_cli::with_turn_control(root, &meta.session_id, meta.turn_count.max(1), recorder, |ctl| {
        runtime::run_controlled(root, &args, 0.0, Some(&cwd), None, &extra_env, strip_env, ctl)
    });
    if let Some(pf) = &prompt_file { let _ = fs::remove_file(pf); }
    let _ = fs::write(stderr_log, &out.stderr);
    let usage = providers::cli_usage("opencode", &out.stdout);
    let context_usage = context_usage(&out.stdout);
    let resolved_model = meta.model.clone();
    let (session_id, text, parsed_err) = parse_opencode_json(&out.stdout);
    let fallback_text = text.or_else(|| {
        let t = out.stdout.trim();
        (!t.is_empty() && !t.starts_with('{')).then(|| t.to_string())
    });
    if out.code == runtime::CANCELLED_EXIT_CODE
        || managed_cli::is_turn_cancelled(root, &meta.session_id, meta.turn_count.max(1))
    {
        return Ok(TurnOutput {
            ok: false,
            cancelled: true,
            native_session_id: session_id,
            assistant_text: fallback_text,
            error: None,
            usage,
            context_usage,
            resolved_model,
        });
    }
    if out.code != 0 || (parsed_err.is_some() && fallback_text.is_none()) {
        let detail = parsed_err.unwrap_or_else(|| {
            let raw = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            redact(raw, 320)
        });
        return Ok(TurnOutput {
            ok: false,
            cancelled: false,
            native_session_id: session_id,
            assistant_text: fallback_text,
            error: Some(format!("opencode run 失败（exit {}）：{detail}", out.code)),
            usage,
            context_usage,
            resolved_model,
        });
    }
    Ok(TurnOutput {
        ok: true,
        cancelled: false,
        native_session_id: session_id,
        assistant_text: fallback_text,
        error: None,
        usage,
        context_usage,
        resolved_model,
    })
}

impl TaskRunner for OpenCodeRunner {
    fn id(&self) -> &str { "opencode" }

    fn capabilities(&self, root: &Path) -> RunnerCapabilities {
        RunnerCapabilities {
            id: "opencode".into(),
            label: "OpenCode CLI".into(),
            manages_worktree: false,
            supports_followup: true,
            supports_model_catalog: true,
            supports_open_external: false,
            supports_read_only: false,
            worktree_root: Some(git_tools::default_worktree_root(root)),
        }
    }

    fn is_available(&self, root: &Path) -> Result<()> {
        find_binary(root).map(|_| ())
    }

    fn list_models(&self, root: &Path) -> ModelCatalog {
        let bin = find_binary(root).ok();
        let available = bin.is_some();
        let mut models = vec![];
        for item in runner_cfg(root)["models"].as_array().into_iter().flatten() {
            push_model(&mut models, &s(item));
        }
        if let Some(b) = bin {
            for item in discover_cli_models(root, &b) {
                push_model(&mut models, &item);
            }
        }
        ModelCatalog {
            available,
            default: None,
            providers: vec![ModelProviderEntry {
                id: "opencode".into(),
                driver: "opencode".into(),
                label: "OpenCode".into(),
                models,
                default_option: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_step_tells_how_full_the_session_is() {
        let step = |total: u64| json!({"type": "step_finish", "part": {"tokens": {"total": total, "input": 5, "output": 1, "cache": {"read": 9}}}}).to_string();
        let out = [step(20_000), step(22_648), json!({"type": "text", "part": {"text": "ok"}}).to_string()].join("\n");
        assert_eq!(context_usage(&out), Some(ContextUsage { total_tokens: 22_648, max_tokens: 0, percentage: 0, auto_compact_threshold: None }));
        assert_eq!(context_usage("{\"type\":\"text\"}"), None);
    }
}
