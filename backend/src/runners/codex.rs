//! Built-in Codex CLI (`codex`) task runner adapter.
//! Uses `codex exec --json` for the initial turn and `codex exec resume <thread_id> --json` for follow-ups.
use super::{
    ModelCatalog, ModelEntry, ModelOptionDesc, ModelProviderEntry, RUNNER_STRIP_ENV,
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
    sync::Arc,
};

pub struct CodexRunner;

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
    let Some(spec) = super::bound_mcp_spec(root, meta.domain.as_deref()) else { return };
    let serialized = spec.args.iter().map(|a| providers::toml_string(a)).collect::<Vec<_>>().join(",");
    args.extend([
        "-c".into(), format!("mcp_servers.zeno.command={}", providers::toml_string(&spec.command)),
        "-c".into(), format!("mcp_servers.zeno.args=[{serialized}]"),
    ]);
}

pub(crate) fn build_turn_args(root: &Path, meta: &ManagedSessionMeta, bin: &Path) -> Vec<String> {
    let cfg = runner_cfg(root);
    let full_access = !meta.design_only
        && super::effective_permission_mode(root, "codex", meta.permission_mode.as_deref()) == super::PERM_FULL_ACCESS;
    let sandbox_cfg = trim_opt(cfg["sandbox"].as_str()).unwrap_or("workspace-write");
    let sandbox = if meta.design_only {
        "read-only"
    } else if full_access {
        "danger-full-access"
    } else if sandbox_cfg == "danger-full-access" {
        "workspace-write"
    } else {
        sandbox_cfg
    };
    let effort = meta.model_options.get("reasoningEffort")
        .or_else(|| meta.model_options.get("effort"))
        .and_then(|v| normalize_effort(v));

    let approve_for_me = !meta.design_only && !full_access && sandbox == "workspace-write" && cfg["approve_for_me"].as_bool().unwrap_or(true);

    let mut args = vec![bin.to_string_lossy().into_owned(), "exec".into()];
    if let Some(tid) = trim_opt(meta.native_session_id.as_deref()) {
        // `codex exec resume` has no `-s` / `--approve-for-me`; pass the same policy as config overrides
        // (`--approve-for-me` == approvals_reviewer="auto_review" + approval_policy="on-request" + workspace-write).
        // When `full_access` is active, both `exec` and `exec resume` accept `--dangerously-bypass-approvals-and-sandbox`.
        args.extend(["resume".into(), tid.into(), "--json".into()]);
        if full_access {
            args.push("--dangerously-bypass-approvals-and-sandbox".into());
        } else {
            args.extend(["-c".into(), format!("sandbox_mode=\"{sandbox}\"")]);
            if approve_for_me {
                args.extend(["-c".into(), "approvals_reviewer=\"auto_review\"".into()]);
                args.extend(["-c".into(), "approval_policy=\"on-request\"".into()]);
            }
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
    if full_access {
        args.push("--dangerously-bypass-approvals-and-sandbox".into());
    } else if approve_for_me {
        // `--approve-for-me` implies `workspace-write` sandbox and conflicts with `-s`/`--sandbox` in codex CLI.
        args.push("--approve-for-me".into());
    } else {
        args.extend(["-s".into(), sandbox.into()]);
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
    _stdout_log: &Path,
    stderr_log: &Path,
    recorder: &Arc<SessionEventRecorder>,
) -> Result<TurnOutput> {
    let bin = find_binary(root)?;
    let args = build_turn_args(root, meta, &bin);
    let cwd = PathBuf::from(&meta.workspace_path);
    let timeout = managed_cli::timeout_secs(root) as f64;
    let rec = Arc::clone(recorder);
    let ctl = runtime::RunControl {
        on_stdout_line: Some(Arc::new(move |line: &str| { rec.on_stdout_line(line); true })),
        ..Default::default()
    };
    let out = runtime::run_controlled(root, &args, timeout, Some(&cwd), Some(prompt), &BTreeMap::new(), RUNNER_STRIP_ENV, &ctl);
    let _ = fs::write(stderr_log, &out.stderr);
    let parsed = parse_codex_jsonl(&out.stdout);
    let fallback_text = parsed.text.or_else(|| {
        let t = out.stdout.trim();
        (!t.is_empty() && !t.starts_with('{')).then(|| t.to_string())
    });
    if out.code != 0 || parsed.turn_failed || (parsed.err.is_some() && !parsed.saw_turn_completed && fallback_text.is_none()) {
        let detail = parsed.err.unwrap_or_else(|| {
            let raw = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            redact(raw, 320)
        });
        return Ok(TurnOutput {
            ok: false,
            native_session_id: parsed.thread_id,
            assistant_text: fallback_text,
            error: Some(format!("codex exec 失败（exit {}）：{detail}", out.code)),
        });
    }
    Ok(TurnOutput {
        ok: true,
        native_session_id: parsed.thread_id,
        assistant_text: fallback_text,
        error: None,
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
        let cache = util::read_json(&expand("~/.codex/models_cache.json"));
        let rows: Vec<CacheModelRow> = serde_json::from_value(cache["models"].clone()).unwrap_or_default();
        for row in rows {
            if row.visibility.as_deref() == Some("list") && let Some(slug) = trim_opt(row.slug.as_deref()) {
                push_model(&mut models, slug, row.display_name.as_deref());
            }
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
}
