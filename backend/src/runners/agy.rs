//! Built-in Antigravity CLI (`agy`) task runner adapter.
//! Runs every turn in full-access mode (`--dangerously-skip-permissions`). Never mutates global user settings.
use super::{
    ModelCatalog, ModelEntry, ModelOptionDesc, ModelProviderEntry, RUNNER_STRIP_ENV,
    RunnerCapabilities, SessionSnapshot, StartSessionRequest, StartSessionResult, TaskRunner,
    agy_acp::{AcpError, AcpEventSink, AcpMcpServer, AcpToolEvent, AcpTurnRequest},
    events::SessionEventRecorder,
    managed_cli::{self, ManagedSessionMeta, TurnOutput},
    model_cache::{CliModel, ModelList, saved_default_models},
    resident::{self, Profile},
    trim_opt, valid_model_token, worktree_mgr,
};
use crate::{
    brain::providers,
    events::redact,
    runtime,
    util::{self, Result, expand, first_str, s},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct AgyRunner;

/// `agy models` takes about 11 seconds.
const MODEL_PROBE_TIMEOUT_SECS: f64 = 30.0;

pub(super) static MODELS: ModelList = ModelList::new("state/runner_models/agy.json", probe_cli_models);

fn runner_cfg(root: &Path) -> Value {
    runtime::config(root)["task_runner"]["runners"]["agy"].clone()
}

pub fn find_binary(root: &Path) -> Result<PathBuf> {
    let cfg = runner_cfg(root);
    let configured = s(&cfg["binary"]);
    if let Some(raw) = trim_opt(Some(&configured)) {
        return providers::resolve_binary(root, raw)
            .ok_or_else(|| format!("config/runtime.json 配置的 agy binary 不存在：{}", expand(raw).display()));
    }
    providers::resolve_binary(root, "agy")
        .ok_or_else(|| "未找到 agy CLI（已检查 PATH 与常用目录），请先安装 Antigravity CLI，或在「设置 → 常规 → 网络与快捷键」补充额外 PATH，或在 config/runtime.json 配置 task_runner.runners.agy.binary".into())
}

fn effort_rank(effort: &str) -> Option<usize> { providers::EFFORTS.iter().position(|e| *e == effort) }

/// Efforts of a model as `agy models` listed them (none = no effort setting). A model it did not list, or a list saved
/// before efforts were read, gets the usual ones; no agy model takes `max`.
pub(crate) fn efforts_of(listed: &[CliModel], model: &str) -> Vec<String> {
    if model.to_ascii_lowercase().contains("orchestrator") { return vec![]; }
    let reported = listed.iter().any(|m| !m.efforts.is_empty());
    listed.iter().find(|m| reported && m.id == model)
        .map_or_else(|| runtime::strings(&["low", "medium", "high", "xhigh"]), |m| m.efforts.clone())
}

/// `effort`, or the highest supported one below it; a value that is no effort at all stays as it is.
pub fn lower_effort<S: AsRef<str>>(effort: &str, supported: &[S]) -> String {
    let effort = effort.trim().to_ascii_lowercase();
    let rank = effort_rank(&effort);
    supported.iter().map(AsRef::as_ref).filter(|e| effort_rank(e).is_some_and(|r| Some(r) <= rank))
        .max_by_key(|e| effort_rank(e)).map(str::to_string).unwrap_or(effort)
}

/// Effort to launch `model` (without suffix) with, going by the last known list; empty when it takes none.
pub(crate) fn launch_effort(root: &Path, bin: &Path, model: &str, effort: &str) -> String {
    let supported = efforts_of(&MODELS.known(root, bin), model);
    if supported.is_empty() { String::new() } else { lower_effort(effort, &supported) }
}

fn effort_option(values: Vec<String>) -> Option<ModelOptionDesc> {
    let default = ["high", "medium"].into_iter().find(|d| values.iter().any(|v| v == d)).map(str::to_string).or_else(|| values.first().cloned());
    (!values.is_empty()).then(|| ModelOptionDesc { id: "effort".into(), label: "思考深度".into(), values, default })
}

fn push_model(list: &mut Vec<ModelEntry>, id: &str, label: Option<&str>, listed: &[CliModel]) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) || list.iter().any(|m| m.id == clean) { return; }
    list.push(ModelEntry { id: clean.into(), label: trim_opt(label).unwrap_or(clean).into(), option: effort_option(efforts_of(listed, clean)) });
}

/// Splits an effort-suffixed id (`gemini-4-neon-high`) into family and effort.
fn split_effort(model: &str) -> Option<(&str, &str)> {
    model.rsplit_once('-').filter(|(base, suf)| !base.is_empty() && matches!(*suf, "low" | "medium" | "high" | "xhigh" | "max" | "none"))
}

/// `(family, effort)` of a stored or requested selection: an effort suffix moves out of the model id, an explicit
/// effort wins over it. `--effort` has no `none`, so that suffix is dropped.
pub fn normalize_selection(model: &str, effort: &str) -> (String, String) {
    let (model, effort) = (model.trim(), effort.trim());
    let Some((family, suffix)) = split_effort(model) else { return (model.into(), effort.into()) };
    let suffix = if suffix == "none" { "" } else { suffix };
    (family.into(), if effort.is_empty() { suffix } else { effort }.into())
}

/// `agy models` output (`<id>\t<label>` per line, or bare ids) as deduplicated model families
/// with the efforts each one has a line for.
fn parse_cli_models(stdout: &str) -> Vec<CliModel> {
    let mut out: Vec<CliModel> = vec![];
    for line in stdout.lines() {
        let line = line.trim().trim_start_matches(['*', '-', '•', ' ']);
        let (head, label) = line.split_once('\t').map_or((line, ""), |(id, l)| (id, l.trim()));
        let token = head.split_whitespace().next().unwrap_or("");
        if !valid_model_token(token) || !(token.contains('-') || token.contains('/')) || token.eq_ignore_ascii_case("fetching") { continue; }
        let (id, effort, label) = match split_effort(token) {
            Some((family, effort)) => (family, effort, label.strip_suffix(')').and_then(|l| l.rsplit_once(" ("))
                .filter(|(_, paren)| paren.eq_ignore_ascii_case(effort)).map_or(label, |(base, _)| base)),
            None => (token, "", label),
        };
        let at = out.iter().position(|m| m.id == id).unwrap_or_else(|| {
            out.push(CliModel { id: id.into(), label: label.into(), ..Default::default() });
            out.len() - 1
        });
        let efforts = &mut out[at].efforts;
        if !matches!(effort, "" | "none") && !efforts.iter().any(|e| e == effort) { efforts.push(effort.into()); }
    }
    for m in &mut out { m.efforts.sort_by_key(|e| effort_rank(e)); }
    out
}

fn probe_cli_models(root: &Path, bin: &Path) -> Vec<CliModel> {
    let args = vec![bin.to_string_lossy().into_owned(), "models".into()];
    let out = runtime::run_with_env(root, &args, MODEL_PROBE_TIMEOUT_SECS, None, None, &BTreeMap::new(), RUNNER_STRIP_ENV);
    if out.code == 0 { parse_cli_models(&out.stdout) } else { vec![] }
}

fn discover_cli_models(root: &Path, bin: &Path) -> Vec<CliModel> {
    if cfg!(test) { probe_cli_models(root, bin) } else { MODELS.discover(root, bin) }
}

/// Session-scoped `--settings` JSON: full access.
fn session_settings() -> Value {
    json!({
        "agentMode": "",
        "allowNonWorkspaceAccess": true,
        "enableTerminalSandbox": false,
        "permissions": { "allow": [], "deny": [] }
    })
}

pub(crate) fn build_turn_args(
    root: &Path,
    meta: &ManagedSessionMeta,
    bin: &Path,
    settings_path: &Path,
) -> Vec<String> {
    let mut args = vec![
        bin.to_string_lossy().into_owned(),
        "--input-format".into(), "stream-json".into(),
        "--output-format".into(), "stream-json".into(),
        "--disable-slash-commands".into(),
        "--print-timeout".into(), "0s".into(),
        "--dangerously-skip-permissions".into(),
        "--settings".into(), settings_path.to_string_lossy().into_owned(),
    ];
    for d in collect_turn_add_dirs(root, meta) {
        args.extend(["--add-dir".into(), d.to_string_lossy().into_owned()]);
    }
    if let Some(cid) = trim_opt(meta.native_session_id.as_deref()) {
        args.extend(["--resume".into(), cid.into()]);
    }
    let effort = meta.model_options.get("effort")
        .or_else(|| meta.model_options.get("thought_level"))
        .map(String::as_str)
        .unwrap_or("");
    if let Some(model) = trim_opt(meta.model.as_deref()) {
        providers::append_agy_model_args(&mut args, root, bin, model, effort);
    } else if !effort.is_empty() {
        args.extend(["--effort".into(), launch_effort(root, bin, "", effort)]);
    }
    args
}

#[derive(Debug, Default)]
pub(crate) struct AgyTurnParsed {
    pub conv_id: Option<String>,
    pub resolved_model: Option<String>,
    pub text: Option<String>,
    pub err: Option<String>,
    pub saw_success: bool,
    pub print_timeout: bool,
    pub denied_actions: Vec<String>,
}

pub(crate) fn extract_denied_actions(val: &Value) -> Vec<String> {
    let mut out = vec![];
    for item in val.as_array().into_iter().flatten() {
        let label = if let Some(raw) = item.as_str() {
            raw.trim().to_string()
        } else {
            let display = first_str(item, &["display_name", "displayName", "tool", "name"]).map(str::trim).unwrap_or("");
            let action = first_str(item, &["action", "permission", "kind"]).map(str::trim).unwrap_or("");
            match (display.is_empty(), action.is_empty()) {
                (false, false) if !display.eq_ignore_ascii_case(action) => format!("{display} ({action})"),
                (false, _) => display.to_string(),
                (true, false) => action.to_string(),
                (true, true) => String::new(),
            }
        };
        if !label.is_empty() && !out.contains(&label) {
            out.push(label);
        }
    }
    out
}

pub(crate) fn parse_agy_stream_json(stdout: &str) -> AgyTurnParsed {
    let (mut conv_id, mut resolved_model, mut result_text, mut streamed, mut err, mut saw_success, mut print_timeout) =
        (None, None, None, String::new(), None, false, false);
    let mut denied_actions = vec![];
    for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
        let Ok(doc) = serde_json::from_str::<Value>(line) else { continue };
        if conv_id.is_none() {
            conv_id = first_str(&doc, &["conversation_id", "conversationId", "session_id"])
                .or_else(|| first_str(&doc["init"], &["conversation_id", "conversationId", "session_id"]))
                .or_else(|| first_str(&doc["step_update"], &["conversation_id", "conversationId", "session_id"]))
                .or_else(|| first_str(&doc["result"], &["conversation_id", "conversationId", "session_id"]))
                .map(str::to_string);
        }
        if resolved_model.is_none()
            && let Some(m) = first_str(&doc["init"], &["model"]).map(str::trim).filter(|m| !m.is_empty())
        {
            resolved_model = Some(m.to_string());
        }
        let ev = s(&doc["event"]);
        if ev == "result" || doc["result"].is_object() {
            let res = if doc["result"].is_object() { &doc["result"] } else { &doc };
            let status = s(&res["status"]).to_ascii_uppercase();
            if status == "SUCCESS" || status == "OK" { saw_success = true; }
            if s(&res["finished_reason"]).eq_ignore_ascii_case("print_timeout") {
                print_timeout = true;
            }
            if let Some(r) = first_str(res, &["response", "text", "content"]).map(str::trim).filter(|t| !t.is_empty()) {
                result_text = Some(r.to_string());
            }
            for d in extract_denied_actions(&res["denied_actions"]) {
                if !denied_actions.contains(&d) { denied_actions.push(d); }
            }
            if !status.is_empty() && status != "SUCCESS" && status != "OK" {
                err = first_str(res, &["error", "message"]).map(str::to_string).or(Some(format!("agy 返回状态 {status}")));
            }
        } else if ev == "step_update" {
            let su = &doc["step_update"];
            if su["step_type"] == "agent_response"
                && let Some(chunk) = su["text_delta"].as_str().filter(|t| !t.is_empty())
            {
                streamed.push_str(chunk);
            }
        } else if ev == "error" {
            err = first_str(&doc, &["error", "message"])
                .or_else(|| first_str(&doc["error"], &["message"]))
                .map(str::to_string);
        } else if ev == "delta" || ev == "assistant" {
            if let Some(chunk) = first_str(&doc, &["text", "delta", "content"]) {
                streamed.push_str(chunk);
            }
        }
    }
    let text = result_text.or_else(|| (!streamed.trim().is_empty()).then(|| streamed.trim().to_string()));
    AgyTurnParsed { conv_id, resolved_model, text, err, saw_success, print_timeout, denied_actions }
}

fn collect_turn_add_dirs(root: &Path, meta: &ManagedSessionMeta) -> Vec<PathBuf> {
    let mut dirs = worktree_mgr::worktree_git_dirs(root, Path::new(&meta.workspace_path));
    if let Some(wt) = trim_opt(meta.worktree_path.as_deref()).map(Path::new).filter(|p| p.is_dir()) {
        dirs.push(wt.to_path_buf());
        dirs.extend(worktree_mgr::worktree_git_dirs(root, wt));
    }
    let mounts = super::scoped_repo_mounts(root, meta);
    dirs.extend(mounts.worktree_slot);
    dirs.extend(mounts.direct_write_repos);
    dirs.extend(mounts.readonly_repos);
    dirs.extend(mounts.readonly_repo_git_dirs);
    dirs.extend(trim_opt(meta.inputs_dir.as_deref()).map(PathBuf::from).filter(|p| p.is_dir()));
    dirs.extend(meta.own_session_dir().map(|d| d.to_path_buf()));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

struct ManagedAcpSink<'a> {
    recorder: &'a Arc<SessionEventRecorder>,
}

impl ManagedAcpSink<'_> {
    fn resolve_name(tool: &AcpToolEvent) -> String {
        if let Some(ref inner) = tool.mcp_tool_name {
            let srv = tool.server_name.as_deref().unwrap_or("");
            if srv.is_empty() || crate::legacy::MCP_SERVER_KEYS.contains(&srv) {
                inner.clone()
            } else {
                format!("mcp__{srv}__{inner}")
            }
        } else {
            tool.raw_name.clone()
        }
    }
}

impl AcpEventSink for ManagedAcpSink<'_> {
    fn on_thinking(&mut self, delta: &str) { self.recorder.emit_thinking_delta(delta); }
    fn on_text(&mut self, delta: &str) { self.recorder.emit_text_delta(delta); }
    fn on_tool_start(&mut self, tool: &AcpToolEvent) {
        let name = Self::resolve_name(tool);
        self.recorder.emit_tool_start(&tool.id, &name, tool.args.clone());
    }
    fn on_tool_done(&mut self, tool: &AcpToolEvent) {
        let name = Self::resolve_name(tool);
        self.recorder.emit_tool_done(&tool.id, &name, tool.ok, &tool.summary, tool.args.clone());
    }
}

const TURN_TIMED_OUT: &str = "单轮执行触发了 CLI 超时中断，当前回合已安全暂停；已产生的工作区改动与会话上下文均完整保留，直接发送一条跟进消息即可继续收尾。";

/// `None`: no resident process for this turn, run the one-shot CLI.
fn try_execute_turn_acp(
    root: &Path,
    bin: &Path,
    meta: &ManagedSessionMeta,
    prompt: &str,
    stdout_log: &Path,
    stderr_log: &Path,
    recorder: &Arc<SessionEventRecorder>,
) -> Option<TurnOutput> {
    if !resident::enabled() { return None; }
    let (env, _) = super::session_env_and_strip_for_meta(root, meta);
    let profile = Profile::for_turn(root, meta, &env)?;
    let mcp_servers = super::bound_mcp_spec_for_meta(root, meta)
        .map(|spec| AcpMcpServer { command: spec.command, args: spec.args, env: resident::mcp_env(&env).into_iter().collect() })
        .into_iter()
        .collect();
    let turn = meta.turn_count.max(1);
    let cancel = || managed_cli::is_turn_cancelled(root, &meta.session_id, turn);
    let req = AcpTurnRequest {
        profile,
        cwd: PathBuf::from(&meta.workspace_path),
        additional_dirs: collect_turn_add_dirs(root, meta),
        mcp_servers,
        resume_session_id: meta.native_session_id.clone(),
        model: meta.model.clone(),
        effort: meta.model_options.get("effort").or_else(|| meta.model_options.get("thought_level")).cloned(),
        prompt: prompt.to_string(),
        images: vec![],
        cancel: Some(&cancel),
        timeout: None,
        raw_log_path: Some(stdout_log.to_path_buf()),
    };
    match super::agy_acp::execute_turn(root, bin, &req, &mut ManagedAcpSink { recorder }) {
        Ok(res) => {
            let _ = fs::write(stderr_log, "");
            let assistant_text = trim_opt(Some(&res.full_text)).map(str::to_string);
            let cancelled = res.cancelled || cancel();
            let error = if cancelled {
                None
            } else if res.timed_out {
                Some(TURN_TIMED_OUT.to_string())
            } else {
                assistant_text.is_none().then(|| "agy 未生成回复（任务可能被权限拒绝或执行已中断）".to_string())
            };
            Some(TurnOutput {
                ok: !cancelled && error.is_none(),
                cancelled,
                native_session_id: Some(res.session_id),
                assistant_text,
                error,
                usage: res.usage,
                resolved_model: res.resolved_model.or_else(|| meta.model.clone()),
            })
        }
        Err(AcpError::Unavailable(reason)) => {
            crate::events::eprint("warn", &format!("agy acp unavailable, falling back to stream-json: {}", redact(&reason, 200)));
            None
        }
        Err(AcpError::Turn { message, session_id }) => {
            let _ = fs::write(stderr_log, &message);
            Some(TurnOutput {
                cancelled: cancel(),
                native_session_id: trim_opt(Some(&session_id)).map(str::to_string).or_else(|| meta.native_session_id.clone()),
                error: Some(format!("agy ACP 执行失败：{}", redact(&message, 320))),
                resolved_model: meta.model.clone(),
                ..Default::default()
            })
        }
    }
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
    if let Some(res) = try_execute_turn_acp(root, &bin, meta, prompt, stdout_log, stderr_log, recorder) {
        return Ok(res);
    }
    let cwd = PathBuf::from(&meta.workspace_path);
    let settings_path = stdout_log.with_extension("agy-settings.json");
    util::write_json(&settings_path, &session_settings())?;
    runtime::register_cleanup_file(&settings_path);
    let args = build_turn_args(root, meta, &bin, &settings_path);
    let stdin_payload = format!("{}\n", json!({"event": "user", "message": {"content": prompt}}));
    let (env, strip_env) = super::session_env_and_strip_for_meta(root, meta);
    let mut temp_mcp_cfg: Option<(PathBuf, bool)> = None;
    if let Some(spec) = super::bound_mcp_spec_for_meta(root, meta) {
        let ws_mcp = cwd.join(".agents/mcp_config.json");
        if !providers::agy_global_has_zeno() && !ws_mcp.exists() {
            let had_dir = cwd.join(".agents").exists();
            if util::write_json(&ws_mcp, &spec.mcp_servers_json()).is_ok() {
                runtime::register_cleanup_file(&ws_mcp);
                temp_mcp_cfg = Some((ws_mcp, had_dir));
            }
        }
    }
    let out = managed_cli::with_turn_control(root, &meta.session_id, meta.turn_count.max(1), recorder, |ctl| {
        runtime::run_controlled(root, &args, 0.0, Some(&cwd), Some(&stdin_payload), &env, strip_env, ctl)
    });
    if let Some((ws_mcp, had_dir)) = temp_mcp_cfg {
        runtime::unregister_cleanup_file(&ws_mcp);
        let _ = fs::remove_file(&ws_mcp);
        if !had_dir { let _ = fs::remove_dir(cwd.join(".agents")); }
    }
    runtime::unregister_cleanup_file(&settings_path);
    let _ = fs::remove_file(&settings_path);
    let _ = fs::write(stderr_log, &out.stderr);
    let usage = providers::cli_usage("agy", &out.stdout);
    let parsed = parse_agy_stream_json(&out.stdout);
    let resolved_model = parsed.resolved_model.or_else(|| meta.model.clone());
    if out.code == runtime::CANCELLED_EXIT_CODE
        || managed_cli::is_turn_cancelled(root, &meta.session_id, meta.turn_count.max(1))
    {
        return Ok(TurnOutput {
            ok: false,
            cancelled: true,
            native_session_id: parsed.conv_id,
            assistant_text: parsed.text,
            error: None,
            usage,
            resolved_model,
        });
    }
    if out.code != 0 || (parsed.err.is_some() && !parsed.saw_success) {
        let detail = parsed.err.unwrap_or_else(|| {
            let raw = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            redact(raw, 320)
        });
        return Ok(TurnOutput {
            ok: false,
            cancelled: false,
            native_session_id: parsed.conv_id,
            assistant_text: parsed.text,
            error: Some(format!("agy 执行失败（exit {}）：{detail}", out.code)),
            usage,
            resolved_model,
        });
    }
    if !parsed.saw_success {
        // Parity with `brain::providers`: exit 0 without a SUCCESS result event is a truncated / aborted turn.
        return Ok(TurnOutput {
            ok: false,
            cancelled: false,
            native_session_id: parsed.conv_id,
            assistant_text: parsed.text,
            error: Some(format!("agy 未返回最终结果（exit {}）", out.code)),
            usage,
            resolved_model,
        });
    }
    let timed_out = parsed.print_timeout || out.stderr.contains("reason\":\"print_timeout\"") || out.stderr.contains("print timeout after");
    if timed_out {
        return Ok(TurnOutput {
            ok: false,
            cancelled: false,
            native_session_id: parsed.conv_id,
            assistant_text: parsed.text,
            error: Some(TURN_TIMED_OUT.into()),
            usage,
            resolved_model,
        });
    }
    if parsed.text.is_none() {
        // Headless agy exits 0 with status=SUCCESS and empty response when a tool permission is auto-denied.
        let error = if !parsed.denied_actions.is_empty() {
            format!("agy 因无交互权限被自动拒绝而中断（被拒工具：{}）", parsed.denied_actions.join("、"))
        } else {
            let hint = redact(out.stderr.trim(), 240);
            if hint.is_empty() {
                "agy 未生成回复（任务可能被权限拒绝或执行已中断）".into()
            } else {
                format!("agy 未生成回复：{hint}")
            }
        };
        return Ok(TurnOutput {
            ok: false,
            cancelled: false,
            native_session_id: parsed.conv_id,
            assistant_text: None,
            error: Some(error),
            usage,
            resolved_model,
        });
    }
    Ok(TurnOutput {
        ok: true,
        cancelled: false,
        native_session_id: parsed.conv_id,
        assistant_text: parsed.text,
        error: None,
        usage,
        resolved_model,
    })
}

impl TaskRunner for AgyRunner {
    fn id(&self) -> &str { "agy" }

    fn capabilities(&self, root: &Path) -> RunnerCapabilities {
        RunnerCapabilities {
            id: "agy".into(),
            label: "Antigravity CLI".into(),
            manages_worktree: false,
            supports_followup: true,
            supports_model_catalog: true,
            supports_open_external: false,
            supports_read_only: false,
            worktree_root: Some(worktree_mgr::default_worktree_root(root)),
        }
    }

    fn is_available(&self, root: &Path) -> Result<()> {
        find_binary(root).map(|_| ())
    }

    fn list_models(&self, root: &Path) -> ModelCatalog {
        let bin = find_binary(root).ok();
        let available = bin.is_some();
        let listed = bin.map(|b| discover_cli_models(root, &b)).unwrap_or_default();
        let mut models = vec![];
        for item in runner_cfg(root)["models"].as_array().into_iter().flatten() {
            push_model(&mut models, &normalize_selection(&s(item), "").0, None, &listed);
        }
        for m in &listed { push_model(&mut models, &m.id, Some(&m.label), &listed); }
        if models.is_empty() {
            for (slug, lbl) in [
                ("gemini-4-neon", "Gemini 4 Neon"),
                ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
                ("gemini-4-carbon", "Gemini 4 Carbon"),
                ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                ("claude-opus-5-5", "Claude Opus 5.5"),
                ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
            ] {
                push_model(&mut models, slug, Some(lbl), &listed);
            }
        }
        if listed.is_empty() { for id in saved_default_models(root, "agy") { push_model(&mut models, &id, None, &listed); } }
        ModelCatalog {
            available,
            default: None,
            providers: vec![ModelProviderEntry {
                id: "agy".into(),
                driver: "agy".into(),
                label: "Antigravity".into(),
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
mod model_tests {
    use super::*;

    fn m(id: &str, label: &str, efforts: &[&str]) -> CliModel {
        CliModel { id: id.into(), label: label.into(), efforts: runtime::strings(efforts), default_effort: None }
    }

    /// Lines of `agy models` 1.6.4, which are not in effort order.
    const REAL_MODELS: &str = "gemini-4-neon-high\tGemini 4 Neon (High)\ngemini-4-neon-xhigh\tGemini 4 Neon (XHigh)\n\
        gemini-4-neon-medium\tGemini 4 Neon (Medium)\ngemini-4-neon-low\tGemini 4 Neon (Low)\n\
        gemini-4-carbon-high\tGemini 4 Carbon (High)\ngemini-4-carbon-medium\tGemini 4 Carbon (Medium)\ngemini-4-carbon-low\tGemini 4 Carbon (Low)\n\
        gemini-pro-orchestrator-neon\tOrchestrator (Neon)\n";
    const UP_TO_XHIGH: &[&str] = &["low", "medium", "high", "xhigh"];

    fn save_list(root: &Path, bin: &Path, models: &[CliModel]) {
        util::write_json(&root.join("state/runner_models/agy.json"), &json!({"binary": bin, "at": 1, "models": models})).unwrap();
    }

    #[test]
    fn efforts_come_from_the_list_in_order() {
        let listed = parse_cli_models(&format!("{REAL_MODELS}gemini-4-neon-high\tGemini 4 Neon (High)\nodd-none\tOdd (None)\n"));
        assert_eq!(listed, [
            m("gemini-4-neon", "Gemini 4 Neon", UP_TO_XHIGH), m("gemini-4-carbon", "Gemini 4 Carbon", &["low", "medium", "high"]),
            m("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", &[]), m("odd", "Odd", &[]),
        ]);
        assert_eq!(effort_option(runtime::strings(&["low", "medium"])).unwrap().default.as_deref(), Some("medium"));
        assert_eq!(effort_option(runtime::strings(&["xhigh"])).unwrap().default.as_deref(), Some("xhigh"));
    }

    #[test]
    fn catalog_offers_each_model_its_own_efforts() {
        let root = util::test_root();
        let r = root.path();
        let rows = |script: &str| {
            let bin = crate::testkit::write_exec_script(r, "agy", script);
            util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "agy", "runners": {"agy": {
                "binary": bin, "models": ["gemini-4-carbon-high", "my-own", "gemini-pro-orchestrator-neon"]}}}})).unwrap();
            AgyRunner.list_models(r).providers.remove(0).models.into_iter()
                .map(|m| (m.id, m.option.map(|o| format!("{} {}", o.values.join(","), o.default.unwrap())).unwrap_or_default())).collect::<Vec<_>>()
        };
        let row = |id: &str, option: &str| (id.to_string(), option.to_string());
        let usual = "low,medium,high,xhigh high";
        assert_eq!(rows(&format!("#!/bin/sh\ncat <<'END'\n{REAL_MODELS}END\n")), [
            row("gemini-4-carbon", "low,medium,high high"), row("my-own", usual), row("gemini-pro-orchestrator-neon", ""), row("gemini-4-neon", usual),
        ]);
        assert_eq!(rows("#!/bin/sh\nexit 1\n"), [row("gemini-4-carbon", usual), row("my-own", usual), row("gemini-pro-orchestrator-neon", "")], "unknown list");
        let old = [m("gemini-4-carbon", "Gemini 4 Carbon", &[]), m("gemini-pro-orchestrator", "Orchestrator", &[])];
        let options = old.iter().map(|m| effort_option(efforts_of(&old, &m.id)).map(|o| o.values)).collect::<Vec<_>>();
        assert_eq!(options, [Some(runtime::strings(UP_TO_XHIGH)), None], "a list saved without efforts");
    }

    #[test]
    fn an_effort_above_the_model_is_lowered() {
        let carbon = ["low", "medium", "high"];
        for (effort, supported, want) in [
            ("max", UP_TO_XHIGH, "xhigh"), ("max", &carbon, "high"), ("xhigh", &carbon, "high"), (" Medium ", &carbon, "medium"),
            ("max", &["high", "low"], "high"), ("low", &["high"], "low"), ("bogus", &carbon, "bogus"), ("", &carbon, ""), ("max", &[], "max"),
        ] {
            assert_eq!(lower_effort(effort, supported), want, "{effort} {supported:?}");
        }
    }

    #[test]
    fn a_turn_starts_with_an_effort_the_model_takes() {
        let root = util::test_root();
        let (r, bin) = (root.path(), Path::new("/bin/agy"));
        let picked = |model: &str, effort: &str| {
            let meta = ManagedSessionMeta {
                model: trim_opt(Some(model)).map(str::to_string), model_options: BTreeMap::from([("effort".into(), effort.into())]), ..Default::default()
            };
            let args = build_turn_args(r, &meta, bin, Path::new("/s.json"));
            let value = |flag: &str| args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone()).unwrap_or_default();
            (value("--model"), value("--effort"))
        };
        let got = |model: &str, effort: &str| (model.to_string(), effort.to_string());
        assert_eq!(picked("gemini-4-carbon", "max"), got("gemini-4-carbon", "xhigh"), "unknown list");
        save_list(r, bin, &[m("gemini-4-carbon", "", &[])]);
        assert_eq!(picked("gemini-4-carbon", "max"), got("gemini-4-carbon", "xhigh"), "a list saved without efforts");
        save_list(r, bin, &parse_cli_models(REAL_MODELS));
        for (model, effort, want) in [
            ("gemini-4-neon", "max", got("gemini-4-neon", "xhigh")), ("gemini-4-carbon", "max", got("gemini-4-carbon", "high")),
            ("gemini-4-carbon-medium", "xhigh", got("gemini-4-carbon", "high")), ("gemini-4-carbon-medium", "", got("gemini-4-carbon-medium", "")),
            ("gemini-pro-orchestrator-neon", "high", got("gemini-pro-orchestrator-neon", "")), ("", "max", got("", "xhigh")),
        ] {
            assert_eq!(picked(model, effort), want, "{model}/{effort}");
        }
    }

    #[test]
    fn saved_defaults_stay_listed_only_while_the_cli_list_is_unknown() {
        let root = util::test_root();
        let r = root.path();
        let ids = |script: &str| {
            let bin = crate::testkit::write_exec_script(r, "agy", script);
            util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "agy", "runners": {"agy": {"binary": bin}}}})).unwrap();
            AgyRunner.list_models(r).providers.remove(0).models.into_iter().map(|m| m.id).collect::<Vec<_>>()
        };
        crate::testkit::set_runner_models(r, "agy", json!({"general": {"provider": "agy", "model": "gemini-helium"}}));
        let unknown = ids("#!/bin/sh\nexit 1\n");
        assert!(unknown.contains(&"gemini-4-neon".to_string()) && unknown.contains(&"gemini-helium".to_string()), "{unknown:?}");
        assert_eq!(ids("#!/bin/sh\nprintf 'gemini-4-neon-low\\tGemini Neon (Low)\\n'\n"), ["gemini-4-neon"]);
    }

    #[test]
    fn effort_suffixed_ids_collapse_to_labelled_families() {
        let out = "Fetching available models...\n\
            gemini-4-neon-high\tGemini Neon (High)\ngemini-4-neon-low\tGemini Neon (Low)\n\
            gemini-pro-orchestrator-neon\tOrchestrator (Neon)\ngemini-pro-orchestrator\tOrchestrator (Carbon)\n\
            claude-opus-5-5-low\tClaude Opus 5.5 (Low)\nclaude-opus-5-5-xhigh\tClaude Opus 5.5 (XHigh)\n* bare-model\n";
        assert_eq!(parse_cli_models(out), vec![
            m("gemini-4-neon", "Gemini Neon", &["low", "high"]), m("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", &[]),
            m("gemini-pro-orchestrator", "Orchestrator (Carbon)", &[]), m("claude-opus-5-5", "Claude Opus 5.5", &["low", "xhigh"]), m("bare-model", "", &[]),
        ]);
        assert!(parse_cli_models("Fetching available models...\n").is_empty());
    }

    #[test]
    fn selection_moves_the_effort_suffix_out_of_the_model() {
        for (model, effort, want) in [
            ("gemini-4-neon-medium", "", ("gemini-4-neon", "medium")), ("gemini-4-neon-medium", "high", ("gemini-4-neon", "high")),
            ("gemini-4-neon", "low", ("gemini-4-neon", "low")), ("gemini-pro-orchestrator-neon", "", ("gemini-pro-orchestrator-neon", "")),
            ("gemini-4-neon-none", "", ("gemini-4-neon", "")), ("", "", ("", "")),
        ] {
            assert_eq!(normalize_selection(model, effort), (want.0.to_string(), want.1.to_string()), "{model}/{effort}");
        }
    }
}
