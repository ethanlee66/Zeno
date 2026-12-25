//! Built-in Claude Code CLI (`claude`) task runner adapter.
//! Uses official CLI flags (`-p`, `--input-format stream-json`, `--output-format stream-json`, `--verbose`,
//! `--no-session-persistence`, `--permission-mode`, `--mcp-config`, `--settings`, `--add-dir`, `--resume`,
//! `--model`, `--effort`).
//! Never reads OAuth credentials directly and never mutates global `~/.claude` user settings.
use super::{
    ModelCatalog, ModelEntry, ModelOptionDesc, ModelProviderEntry,
    RUNNER_STRIP_ENV, RunnerCapabilities, SessionSnapshot, StartSessionRequest, StartSessionResult, TaskRunner,
    events::SessionEventRecorder,
    managed_cli::{self, ManagedSessionMeta, TurnOutput},
    model_cache::{CliModel, ModelList, locked, saved_default_models},
    trim_opt, valid_model_token, valid_option_token, worktree_mgr,
};
use crate::{
    brain::providers,
    events::redact,
    runtime,
    util::{self, Result, expand, first_str, s},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub struct ClaudeRunner;

const MODEL_PROBE_TIMEOUT_SECS: f64 = 15.0;

/// Models reported by `claude`'s `stream-json` `initialize` control handshake (the same source the Claude Agent SDK reads).
pub(super) static MODELS: ModelList = ModelList::new("state/runner_models/claude.json", |root, bin| {
    probe_init_models(root, bin, MODEL_PROBE_TIMEOUT_SECS)
});

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct InitModelRow {
    value: Option<String>,
    resolved_model: Option<String>,
    display_name: Option<String>,
    supports_effort: Option<bool>,
    supported_effort_levels: Vec<String>,
}

fn format_init_label(id: &str, display_name: Option<&str>) -> String {
    let Some(name) = trim_opt(display_name) else {
        return id.to_string();
    };
    let is_claude_id = id.to_ascii_lowercase().starts_with("claude-");
    let has_claude_prefix = name.to_ascii_lowercase().starts_with("claude");
    if is_claude_id && !has_claude_prefix {
        format!("Claude {name}")
    } else {
        name.to_string()
    }
}

/// Parses one `control_response` for `initialize` from `claude -p --input-format stream-json --output-format stream-json`.
#[derive(Default)]
struct ClaudeInitProbe {
    models: Vec<CliModel>,
    ok: Option<bool>,
}

impl ClaudeInitProbe {
    const REQUEST_ID: &str = "zeno_init";
    const INITIALIZE: &str = "{\"type\":\"control_request\",\"request_id\":\"zeno_init\",\"request\":{\"subtype\":\"initialize\"}}\n";

    fn on_line(&mut self, line: &str) {
        if self.ok.is_some() { return; }
        let Ok(doc) = serde_json::from_str::<Value>(line) else { return };
        if doc["type"].as_str() != Some("control_response") { return; }
        let resp = &doc["response"];
        if let Some(rid) = resp["request_id"].as_str() && rid != Self::REQUEST_ID { return; }
        if resp["subtype"].as_str() == Some("error") {
            self.ok = Some(false);
            return;
        }
        let Some(rows) = resp["response"]["models"].as_array() else {
            self.ok = Some(false);
            return;
        };
        for raw in rows {
            let Ok(row) = serde_json::from_value::<InitModelRow>(raw.clone()) else { continue };
            if row.value.as_deref().is_some_and(|v| v.trim().eq_ignore_ascii_case("default")) {
                continue;
            }
            let Some(id) = trim_opt(row.resolved_model.as_deref()).or_else(|| trim_opt(row.value.as_deref())) else {
                continue;
            };
            if !valid_model_token(id) || self.models.iter().any(|m| m.id == id) { continue; }
            let efforts: Vec<String> = if row.supports_effort == Some(false) {
                vec![]
            } else {
                row.supported_effort_levels
                    .into_iter()
                    .map(|e| e.trim().to_string())
                    .filter(|e| valid_option_token(e))
                    .collect()
            };
            let label = format_init_label(id, row.display_name.as_deref());
            self.models.push(CliModel { id: id.into(), label, efforts, default_effort: None });
        }
        self.ok = Some(!self.models.is_empty());
    }
}

/// Models reported by `claude`'s `initialize` control handshake; empty on error or timeout.
/// Stdin stays open until the response arrives, then the child is terminated immediately.
fn probe_init_models(root: &Path, bin: &Path, timeout: f64) -> Vec<CliModel> {
    let probe = Arc::new(Mutex::new(ClaudeInitProbe::default()));
    let (stdin, on_line) = (runtime::LiveStdin::default(), probe.clone());
    let done = || locked(&probe).ok.is_some();
    let ctl = runtime::RunControl {
        cancel: Some(&done),
        live_stdin: Some(stdin),
        on_stdout_line: Some(Arc::new(move |line: &str| {
            locked(&on_line).on_line(line);
            false
        })),
        ..Default::default()
    };
    let args = vec![
        bin.to_string_lossy().into_owned(),
        "-p".into(),
        "--input-format".into(), "stream-json".into(),
        "--output-format".into(), "stream-json".into(),
        "--verbose".into(),
        "--no-session-persistence".into(),
        "--settings".into(), r#"{"disableAllHooks":true}"#.into(),
    ];
    runtime::run_controlled(root, &args, timeout, None, Some(ClaudeInitProbe::INITIALIZE), &BTreeMap::new(), RUNNER_STRIP_ENV, &ctl);
    let mut probe = locked(&probe);
    if probe.ok == Some(true) { std::mem::take(&mut probe.models) } else { vec![] }
}

fn runner_cfg(root: &Path) -> Value {
    runtime::config(root)["task_runner"]["runners"]["claude"].clone()
}

pub fn find_binary(root: &Path) -> Result<PathBuf> {
    let cfg = runner_cfg(root);
    let configured = s(&cfg["binary"]);
    if let Some(raw) = trim_opt(Some(&configured)) {
        return providers::resolve_binary(root, raw)
            .ok_or_else(|| format!("config/runtime.json 配置的 claude binary 不存在：{}", expand(raw).display()));
    }
    providers::resolve_binary(root, "claude")
        .ok_or_else(|| "未找到 claude CLI（已检查 PATH 与常用目录），请先安装 Claude Code CLI，或在「设置 → 常规 → 网络与快捷键」补充额外 PATH，或在 config/runtime.json 配置 task_runner.runners.claude.binary".into())
}

/// Efforts offered while a model's own list is unknown.
fn effort_option() -> ModelOptionDesc {
    ModelOptionDesc {
        id: "effort".into(),
        label: "思考深度".into(),
        values: runtime::strings(&["low", "medium", "high", "xhigh", "max"]),
        default: Some("high".into()),
    }
}

/// The model's own efforts as `claude` reports them; none reported ⇒ no option.
fn listed_option(m: &CliModel) -> Option<ModelOptionDesc> {
    (!m.efforts.is_empty()).then(|| {
        let default = m.default_effort.clone()
            .filter(|d| m.efforts.contains(d))
            .or_else(|| ["high", "medium"].into_iter().find(|d| m.efforts.iter().any(|e| e == d)).map(str::to_string))
            .or_else(|| m.efforts.first().cloned());
        ModelOptionDesc { values: m.efforts.clone(), default, ..effort_option() }
    })
}

fn push_model(list: &mut Vec<ModelEntry>, id: &str, label: Option<&str>, option: Option<ModelOptionDesc>) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) || list.iter().any(|m| m.id == clean) {
        return;
    }
    list.push(ModelEntry {
        id: clean.into(),
        label: trim_opt(label).unwrap_or(clean).into(),
        option,
    });
}

/// Effort passed to `--effort`: respects a known model's supported effort list (downgrading `xhigh` → `high` if needed,
/// and omitting `--effort` when the model supports none); falls back to standard levels while the list is unknown.
fn launch_effort(raw: &str, known: Option<&CliModel>) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() { return None; }
    if let Some(m) = known {
        if m.efforts.is_empty() { return None; }
        if m.efforts.iter().any(|e| e == raw) { return Some(raw.into()); }
        if raw.eq_ignore_ascii_case("xhigh") && m.efforts.iter().any(|e| e == "high") {
            return Some("high".into());
        }
        return None;
    }
    matches!(raw, "low" | "medium" | "high" | "xhigh" | "max").then(|| raw.into())
}

fn claude_rule(tool: &str, pattern: &str) -> String {
    let mut p = pattern.trim().replace('\\', "/");
    if let Some(rest) = p.strip_prefix("//?/") { p = rest.to_string(); }
    let b = p.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'/') {
        p = format!("/{}{}", (b[0] as char).to_ascii_lowercase(), &p[2..]);
    }
    if p.starts_with("~/") {
        format!("{tool}({p})")
    } else if let Some(rest) = p.strip_prefix("**/") {
        format!("{tool}(//**/{rest})")
    } else if let Some(rest) = p.strip_prefix('/') {
        format!("{tool}(//{rest})")
    } else {
        format!("{tool}({p})")
    }
}

pub(crate) fn build_session_settings_with_mounts(
    root: &Path,
    workspace: &Path,
    design_only: bool,
    inputs_dir: Option<&Path>,
    mounts: &super::ScopedRepoMounts,
) -> Value {
    if !design_only {
        return json!({"sandbox": {"enabled": false}});
    }
    let mut deny: Vec<String> = providers::chat_secret_paths(root)
        .into_iter()
        .flat_map(|p| [claude_rule("Read", &p), claude_rule("Edit", &p), claude_rule("Write", &p)])
        .collect();
    let root_canon = util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let ws_canon = util::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let inputs_in_root = inputs_dir
        .map(|d| util::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()))
        .is_some_and(|ic| ic.starts_with(&root_canon));
    if !ws_canon.starts_with(&root_canon) && !inputs_in_root {
        let r = root_canon.to_string_lossy().replace('\\', "/");
        let r_sub = format!("{}/**", r.trim_end_matches('/'));
        for tool in ["Read", "Edit", "Write"] {
            deny.push(claude_rule(tool, &r));
            deny.push(claude_rule(tool, &r_sub));
        }
    }
    for ro in &mounts.readonly_repos {
        let rp = ro.to_string_lossy().replace('\\', "/");
        let rp_sub = format!("{}/**", rp.trim_end_matches('/'));
        for tool in ["Edit", "Write"] {
            deny.push(claude_rule(tool, &rp));
            deny.push(claude_rule(tool, &rp_sub));
        }
    }
    json!({
        "permissions": {
            "deny": deny,
        }
    })
}

pub(crate) fn build_turn_args(
    root: &Path,
    meta: &ManagedSessionMeta,
    bin: &Path,
    settings_json: &str,
    mcp_config_path: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        bin.to_string_lossy().into_owned(),
        "-p".into(),
        "--output-format".into(), "stream-json".into(),
        "--verbose".into(),
        "--disable-slash-commands".into(),
        "--settings".into(), settings_json.into(),
    ];
    if meta.design_only {
        args.extend([
            "--permission-mode".into(), "plan".into(),
            "--tools".into(), "Read,Glob,Grep,WebFetch,WebSearch".into(),
        ]);
    } else {
        args.push("--dangerously-skip-permissions".into());
    }
    if let Some(mcp_path) = mcp_config_path {
        args.extend(["--mcp-config".into(), mcp_path.to_string_lossy().into_owned()]);
        let allowed = [
            "mcp__zeno__zeno_prepare_worktree",
            "mcp__zeno__zeno_save_todo_draft",
            "mcp__zeno__zeno_draft_reply",
            "mcp__zeno__zeno_get_todos",
            "mcp__zeno__zeno_update_todo",
            "mcp__zeno__zeno_attach_artifact",
            "mcp__zeno__zeno_show_html",
            "mcp__zeno__zeno_get_message_context",
            "mcp__zeno__zeno_get_inbox",
            "mcp__zeno__zeno_search_wechat",
            "mcp__zeno__zeno_search_history",
            "mcp__zeno__zeno_get_memory",
            "mcp__zeno__zeno_search_notes",
            "mcp__zeno__zeno_read_note",
            "mcp__zeno__zeno_get_decisions",
            "mcp__zeno__zeno_calendar_events",
        ].join(",");
        args.extend(["--allowedTools".into(), allowed]);
    }
    let mut add_dirs: Vec<PathBuf> = worktree_mgr::worktree_git_dirs(root, Path::new(&meta.workspace_path));
    if let Some(wt) = trim_opt(meta.worktree_path.as_deref()).map(Path::new).filter(|p| p.is_dir()) {
        if !add_dirs.iter().any(|d| d == wt) { add_dirs.push(wt.to_path_buf()); }
        for gd in worktree_mgr::worktree_git_dirs(root, wt) {
            if !add_dirs.contains(&gd) { add_dirs.push(gd); }
        }
    }
    let mounts = super::scoped_repo_mounts(root, meta);
    if let Some(slot) = mounts.worktree_slot {
        if !add_dirs.contains(&slot) { add_dirs.push(slot); }
    }
    for d in mounts.direct_write_repos
        .into_iter()
        .chain(mounts.readonly_repos)
        .chain(mounts.readonly_repo_git_dirs)
    {
        if !add_dirs.contains(&d) { add_dirs.push(d); }
    }
    for d in add_dirs {
        args.extend(["--add-dir".into(), d.to_string_lossy().into_owned()]);
    }
    if let Some(idir) = trim_opt(meta.inputs_dir.as_deref()).filter(|p| Path::new(p).is_dir()) {
        args.extend(["--add-dir".into(), idir.into()]);
    }
    if let Some(dir) = meta.own_session_dir() {
        args.extend(["--add-dir".into(), dir.to_string_lossy().into_owned()]);
    }
    if let Some(sid) = trim_opt(meta.native_session_id.as_deref()) {
        args.extend(["--resume".into(), sid.into()]);
    }
    if let Some(m) = trim_opt(meta.model.as_deref()) {
        args.extend(["--model".into(), m.into()]);
    }
    let effort = meta.model_options.get("effort")
        .or_else(|| meta.model_options.get("reasoningEffort"))
        .and_then(|v| {
            let model = trim_opt(meta.model.as_deref()).unwrap_or("");
            let known = MODELS.known(root, bin).into_iter().find(|m| m.id == model);
            launch_effort(v, known.as_ref())
        });
    if let Some(e) = effort {
        args.extend(["--effort".into(), e]);
    }
    args
}

#[derive(Debug, Default)]
pub(crate) struct ClaudeTurnParsed {
    pub session_id: Option<String>,
    pub resolved_model: Option<String>,
    pub text: Option<String>,
    pub err: Option<String>,
    pub is_error: bool,
    pub saw_result: bool,
}

pub(crate) fn parse_claude_stream_json(stdout: &str) -> ClaudeTurnParsed {
    let mut parsed = ClaudeTurnParsed::default();
    let mut assistant_chunks: Vec<String> = Vec::new();
    for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
        let Ok(doc) = serde_json::from_str::<Value>(line) else { continue };
        if parsed.session_id.is_none()
            && let Some(sid) = first_str(&doc, &["session_id", "sessionId"])
        {
            parsed.session_id = Some(sid.to_string());
        }
        match doc["type"].as_str() {
            Some("assistant") if doc["parent_tool_use_id"].is_null() => {
                if parsed.resolved_model.is_none()
                    && let Some(m) = first_str(&doc["message"], &["model"]).map(str::trim).filter(|m| !m.is_empty())
                {
                    parsed.resolved_model = Some(m.to_string());
                }
                let mut turn_text = Vec::new();
                for block in doc["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "text"
                        && let Some(t) = block["text"].as_str().map(str::trim).filter(|t| !t.is_empty())
                    {
                        turn_text.push(t.to_string());
                    }
                }
                if !turn_text.is_empty() {
                    assistant_chunks.push(turn_text.join("\n\n"));
                }
            }
            Some("result") => {
                parsed.saw_result = true;
                parsed.is_error = doc["is_error"] == true;
                if let Some(sid) = first_str(&doc, &["session_id", "sessionId"]) {
                    parsed.session_id = Some(sid.to_string());
                }
                if let Some((name, _)) = doc["modelUsage"]
                    .as_object()
                    .and_then(|m| m.iter().max_by_key(|(_, u)| u["outputTokens"].as_u64().unwrap_or(0)))
                {
                    parsed.resolved_model = Some(name.clone());
                }
                let res_text = s(&doc["result"]);
                if !res_text.trim().is_empty() {
                    if parsed.is_error {
                        parsed.err = Some(res_text.trim().to_string());
                    } else {
                        parsed.text = Some(res_text.trim().to_string());
                    }
                } else if parsed.is_error
                    && let Some(errs) = doc["errors"].as_array()
                {
                    let joined: Vec<String> = errs.iter().filter_map(|v| v.as_str().map(str::trim)).filter(|s| !s.is_empty()).map(str::to_string).collect();
                    if !joined.is_empty() { parsed.err = Some(joined.join("；")); }
                }
            }
            _ => {}
        }
    }
    if parsed.text.is_none() && !assistant_chunks.is_empty() {
        parsed.text = assistant_chunks.pop();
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
    let bin = find_binary(root)?;
    let cwd = PathBuf::from(&meta.workspace_path);
    let inputs_path = trim_opt(meta.inputs_dir.as_deref()).map(Path::new).filter(|p| p.is_dir());
    let mounts = super::scoped_repo_mounts(root, meta);
    let settings = build_session_settings_with_mounts(root, &cwd, meta.design_only, inputs_path, &mounts);
    let settings_json = serde_json::to_string(&settings).unwrap_or_else(|_| "{}".into());

    let mcp_path = if let Some(spec) = super::bound_mcp_spec_for_meta(root, meta) {
        let p = stdout_log.with_extension("claude-mcp.json");
        util::write_json(&p, &spec.mcp_servers_json())?;
        runtime::register_cleanup_file(&p);
        Some(p)
    } else {
        None
    };

    let args = build_turn_args(root, meta, &bin, &settings_json, mcp_path.as_deref());
    let (mut env, strip_env) = super::session_env_and_strip_for_meta(root, meta);
    env.insert("MCP_TOOL_TIMEOUT".into(), providers::CHAT_MCP_TOOL_TIMEOUT_MS.to_string());
    let out = managed_cli::with_turn_control(root, &meta.session_id, meta.turn_count.max(1), recorder, |ctl| {
        runtime::run_controlled(root, &args, 0.0, Some(&cwd), Some(prompt), &env, strip_env, ctl)
    });
    if let Some(p) = &mcp_path {
        runtime::unregister_cleanup_file(p);
        let _ = fs::remove_file(p);
    }
    let _ = fs::write(stderr_log, &out.stderr);
    let usage = providers::cli_usage("claude", &out.stdout);
    let parsed = parse_claude_stream_json(&out.stdout);
    let resolved_model = parsed.resolved_model.or_else(|| meta.model.clone());
    if out.code == runtime::CANCELLED_EXIT_CODE
        || managed_cli::is_turn_cancelled(root, &meta.session_id, meta.turn_count.max(1))
    {
        return Ok(TurnOutput {
            ok: false,
            cancelled: true,
            native_session_id: parsed.session_id,
            assistant_text: parsed.text,
            error: None,
            usage,
            resolved_model,
        });
    }
    if out.code != 0 || parsed.is_error || !parsed.saw_result {
        let detail = parsed.err.unwrap_or_else(|| {
            let raw = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            let clipped = redact(raw, 320);
            if clipped.is_empty() { format!("claude 未返回最终结果（exit {}）", out.code) } else { clipped }
        });
        return Ok(TurnOutput {
            ok: false,
            cancelled: false,
            native_session_id: parsed.session_id,
            assistant_text: parsed.text,
            error: Some(format!("claude 执行失败（exit {}）：{detail}", out.code)),
            usage,
            resolved_model,
        });
    }
    Ok(TurnOutput {
        ok: true,
        cancelled: false,
        native_session_id: parsed.session_id,
        assistant_text: parsed.text,
        error: None,
        usage,
        resolved_model,
    })
}

impl TaskRunner for ClaudeRunner {
    fn id(&self) -> &str { "claude" }

    fn capabilities(&self, root: &Path) -> RunnerCapabilities {
        RunnerCapabilities {
            id: "claude".into(),
            label: "Claude Code".into(),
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
        let bin = find_binary(root).ok();
        let available = bin.is_some();
        let listed = bin.map(|b| MODELS.discover(root, &b)).unwrap_or_default();
        let mut models = vec![];
        for item in runner_cfg(root)["models"].as_array().into_iter().flatten() {
            let id = s(item);
            match listed.iter().find(|m| m.id == id.trim()) {
                Some(m) => push_model(&mut models, &m.id, Some(&m.label), listed_option(m)),
                None => push_model(&mut models, &id, None, Some(effort_option())),
            }
        }
        for m in &listed {
            push_model(&mut models, &m.id, Some(&m.label), listed_option(m));
        }
        if listed.is_empty() {
            for (slug, lbl) in [
                ("opus", "Claude Opus"),
                ("sonnet", "Claude Sonnet"),
                ("fable", "Claude Fable"),
                ("haiku", "Claude Haiku"),
            ] {
                push_model(&mut models, slug, Some(lbl), Some(effort_option()));
            }
            for id in saved_default_models(root, self.id()) {
                push_model(&mut models, &id, None, Some(effort_option()));
            }
        }
        ModelCatalog {
            available,
            default: None,
            providers: vec![ModelProviderEntry {
                id: "claude".into(),
                driver: "claude".into(),
                label: "Claude Code".into(),
                models,
                default_option: Some(effort_option()),
                runner_id: Some("claude".into()),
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
mod model_tests {
    use super::*;
    use crate::testkit::{set_runner_models, write_exec_script};
    use std::time::{Duration, Instant};

    /// Emits noise, an unrelated control response, and then the real `initialize` model list.
    /// Exits if stdin closes before reading `initialize`, and stays alive forever after replying like the real CLI.
    const STUB: &str = r#"#!/bin/sh
case "$*" in
  *"--input-format stream-json"*"--output-format stream-json"*"--no-session-persistence"*"disableAllHooks"*) ;;
  *) exit 9 ;;
esac
read -r line || exit 8
case "$line" in *'"subtype":"initialize"'*) ;; *) exit 7 ;; esac
echo 'not json'
echo '{"type":"system","subtype":"init"}'
echo '{"type":"control_response","response":{"subtype":"success","request_id":"other","response":{"models":[]}}}'
echo '{"type":"control_response","response":{"subtype":"success","request_id":"zeno_init","response":{"models":[{"value":"default","resolvedModel":"claude-opus-5-6","displayName":"Default (recommended)","supportsEffort":true,"supportedEffortLevels":["low","medium","high","xhigh","max"]},{"value":"opus","resolvedModel":"claude-opus-5-6","displayName":"Opus 5.6","supportsEffort":true,"supportedEffortLevels":["low","medium","high","xhigh","max"]},{"value":"fable","resolvedModel":"claude-fable-5-2","displayName":"Fable 5.2","supportsEffort":true,"supportedEffortLevels":["low","medium","high","xhigh","max"]},{"value":"claude-opus-4-6","resolvedModel":"claude-opus-4-6","displayName":"Opus 4.6","supportsEffort":true,"supportedEffortLevels":["low","medium","high","max"]},{"value":"claude-haiku-4-5-20251001","resolvedModel":"claude-haiku-4-5-20251001","displayName":"Haiku 4.5"},{"value":"my-gw-model","displayName":"Gateway Pro","supportsEffort":false,"supportedEffortLevels":["high"]}]}}}'
while :; do sleep 0.1; done
"#;

    fn model(id: &str, label: &str, efforts: &[&str]) -> CliModel {
        CliModel { id: id.into(), label: label.into(), efforts: runtime::strings(efforts), default_effort: None }
    }

    fn listed() -> Vec<CliModel> {
        vec![
            model("claude-opus-5-6", "Claude Opus 5.6", &["low", "medium", "high", "xhigh", "max"]),
            model("claude-fable-5-2", "Claude Fable 5.2", &["low", "medium", "high", "xhigh", "max"]),
            model("claude-opus-4-6", "Claude Opus 4.6", &["low", "medium", "high", "max"]),
            model("claude-haiku-4-5-20251001", "Claude Haiku 4.5", &[]),
            model("my-gw-model", "Gateway Pro", &[]),
        ]
    }

    #[test]
    fn init_probe_parses_models_efforts_and_always_ends_child() {
        let root = util::test_root();
        let r = root.path();
        let started = Instant::now();
        let bin = write_exec_script(r, "claude-stub", STUB);
        assert_eq!(probe_init_models(r, &bin, 15.0), listed());
        assert!(started.elapsed() < Duration::from_secs(10), "ended once control_response arrived");

        for (name, body) in [
            ("silent", "cat >/dev/null"),
            ("exits", "exit 1"),
            ("error", "read -r l; echo '{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\"request_id\":\"zeno_init\",\"error\":\"no\"}}'; cat >/dev/null"),
            ("empty", "read -r l; echo '{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"zeno_init\",\"response\":{\"models\":[]}}}'; cat >/dev/null"),
        ] {
            let started = Instant::now();
            assert!(probe_init_models(r, &write_exec_script(r, name, &format!("#!/bin/sh\n{body}\n")), 1.0).is_empty(), "{name}");
            assert!(started.elapsed() < Duration::from_secs(8), "{name}");
        }
    }

    #[test]
    fn catalog_and_launch_use_discovered_models_and_efforts() {
        let root = util::test_root();
        let r = root.path();
        let bin = write_exec_script(r, "claude", "#!/bin/sh\nexit 1\n");
        util::write_json(&r.join("config/runtime.json"), &json!({
            "task_runner": {"runners": {"claude": {"binary": bin, "models": ["claude-opus-4-6", "my-own"]}}}
        })).unwrap();
        set_runner_models(r, "claude", json!({"general": {"provider": "claude", "model": "claude-opus-5-6", "options": {"effort": "xhigh"}}}));

        let rows = || ClaudeRunner.list_models(r).providers.remove(0).models.into_iter()
            .map(|m| (m.id, m.label, m.option.map(|o| (o.values.join(","), o.default.unwrap_or_default()))))
            .collect::<Vec<_>>();
        let row = |id: &str, label: &str, values: &str, default: &str| {
            (id.to_string(), label.to_string(), (!values.is_empty()).then(|| (values.to_string(), default.to_string())))
        };
        let effort_arg = |model: Option<&str>, value: &str| {
            let meta = ManagedSessionMeta {
                model: model.map(str::to_string),
                model_options: BTreeMap::from([("effort".into(), value.into())]),
                ..Default::default()
            };
            let args = build_turn_args(r, &meta, &find_binary(r).unwrap(), "{}", None);
            args.windows(2).find_map(|w| (w[0] == "--effort").then(|| w[1].clone()))
        };
        let generic = "low,medium,high,xhigh,max";

        // Before cache exists: configured models + 4 fallback aliases + saved default concrete model.
        assert_eq!(rows(), [
            row("claude-opus-4-6", "claude-opus-4-6", generic, "high"),
            row("my-own", "my-own", generic, "high"),
            row("opus", "Claude Opus", generic, "high"),
            row("sonnet", "Claude Sonnet", generic, "high"),
            row("fable", "Claude Fable", generic, "high"),
            row("haiku", "Claude Haiku", generic, "high"),
            row("claude-opus-5-6", "claude-opus-5-6", generic, "high"),
        ]);
        assert_eq!(effort_arg(Some("claude-opus-4-6"), "xhigh").as_deref(), Some("xhigh"));
        assert_eq!(effort_arg(Some("claude-opus-4-6"), "bogus"), None);

        // Once cache is populated: concrete models with per-model efforts replace fallback aliases.
        util::write_json(&r.join("state/runner_models/claude.json"), &json!({
            "binary": find_binary(r).unwrap(),
            "at": 1,
            "models": listed(),
        })).unwrap();
        assert_eq!(rows(), [
            row("claude-opus-4-6", "Claude Opus 4.6", "low,medium,high,max", "high"),
            row("my-own", "my-own", generic, "high"),
            row("claude-opus-5-6", "Claude Opus 5.6", generic, "high"),
            row("claude-fable-5-2", "Claude Fable 5.2", generic, "high"),
            row("claude-haiku-4-5-20251001", "Claude Haiku 4.5", "", ""),
            row("my-gw-model", "Gateway Pro", "", ""),
        ]);
        assert_eq!(effort_arg(Some("claude-opus-5-6"), "xhigh").as_deref(), Some("xhigh"));
        assert_eq!(effort_arg(Some("claude-opus-4-6"), "xhigh").as_deref(), Some("high"));
        assert_eq!(effort_arg(Some("claude-opus-4-6"), "max").as_deref(), Some("max"));
        assert_eq!(effort_arg(Some("claude-haiku-4-5-20251001"), "high"), None);
        assert_eq!(effort_arg(Some("my-own"), "xhigh").as_deref(), Some("xhigh"));
    }
}
