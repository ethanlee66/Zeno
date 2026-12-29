//! Built-in Codex CLI (`codex`) task runner adapter.
//! Uses `codex exec --json` for the initial turn and `codex exec resume <thread_id> --json` for follow-ups.
use super::{
    ModelCatalog, ModelEntry, ModelOptionDesc, ModelProviderEntry,
    RunnerCapabilities, SessionSnapshot, StartSessionRequest, StartSessionResult, TaskRunner,
    codex_app::{CodexAppError, CodexEventSink, CodexMcpConfig, CodexToolEvent, CodexTurnRequest},
    events::SessionEventRecorder,
    managed_cli::{self, ManagedSessionMeta, TurnOutput},
    model_cache::{CliModel, ModelList, locked, saved_default_models},
    questions::{Question, choice_text},
    resident::{self, Profile},
    RUNNER_STRIP_ENV, trim_opt, valid_model_token, valid_option_token, worktree_mgr,
};
use crate::{
    brain::providers,
    events::redact,
    i18n::Locale,
    runtime,
    sessions::steer::TurnSteers,
    util::{self, Result, expand, first_str, s},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};

pub struct CodexRunner;

const MODEL_PROBE_TIMEOUT_SECS: f64 = 15.0;

/// What `codex app-server` lists: unlike `models_cache.json` it follows a custom `model_provider` / `model_catalog_json`.
pub(super) static MODELS: ModelList = ModelList::new("state/runner_models/codex.json", |root, bin| probe_app_server(root, bin, MODEL_PROBE_TIMEOUT_SECS));

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AppServerModel {
    model: String,
    display_name: String,
    hidden: bool,
    supported_reasoning_efforts: Vec<AppServerEffort>,
    default_reasoning_effort: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AppServerEffort { reasoning_effort: String }

/// One `initialize` → `config/read` → `model/list` (page by page) exchange; `request` is the id being waited for.
#[derive(Default)]
struct AppServerProbe { request: u64, config_effort: Option<String>, models: Vec<CliModel>, ok: Option<bool> }

impl AppServerProbe {
    const INITIALIZE: &str = "{\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"zeno\",\"title\":\"Zeno\",\"version\":\"0\"}}}\n";

    /// Takes one stdout line; returns what to send next. Notifications and server requests are skipped.
    fn on_line(&mut self, line: &str) -> Option<String> {
        let doc: Value = serde_json::from_str(line).ok()?;
        if self.ok.is_some() || doc["id"] != self.request || doc.get("method").is_some() { return None; }
        let result = &doc["result"];
        let request = |id: u64, method: &str, params: Value| format!("{}\n", json!({"id": id, "method": method, "params": params}));
        self.request += 1;
        if self.request == 3 {
            // Optional: a codex without `config/read` answers with an error.
            self.config_effort = result["config"]["model_reasoning_effort"].as_str().map(str::to_string);
            return Some(request(3, "model/list", json!({})));
        }
        if !result.is_object() { self.ok = Some(false); return None; }
        if self.request == 2 { return Some(format!("{}\n{}", json!({"method": "initialized"}), request(2, "config/read", json!({})))); }
        for row in result["data"].as_array().into_iter().flatten() {
            let Ok(m) = serde_json::from_value::<AppServerModel>(row.clone()) else { continue };
            if m.hidden || !valid_model_token(&m.model) { continue; }
            let efforts: Vec<String> = m.supported_reasoning_efforts.into_iter().map(|e| e.reasoning_effort).filter(|e| valid_option_token(e)).collect();
            // `model_reasoning_effort` in config.toml wins over the model's own default when no effort is passed.
            let default_effort = [self.config_effort.clone(), m.default_reasoning_effort].into_iter().flatten().find(|d| efforts.contains(d));
            self.models.push(CliModel { default_effort, id: m.model, label: m.display_name, efforts });
        }
        match result["nextCursor"].as_str() {
            Some(cursor) => Some(request(self.request, "model/list", json!({"cursor": cursor}))),
            None => { self.ok = Some(true); None }
        }
    }
}

/// Every visible model of `codex app-server`; empty when it fails or does not answer in time. Stdin stays open until
/// the last page (app-server exits on EOF without answering); then the child is ended.
fn probe_app_server(root: &Path, bin: &Path, timeout: f64) -> Vec<CliModel> {
    let probe = Arc::new(Mutex::new(AppServerProbe { request: 1, ..Default::default() }));
    let (stdin, on_line) = (runtime::LiveStdin::default(), probe.clone());
    let answers = stdin.clone();
    let done = || locked(&probe).ok.is_some();
    let ctl = runtime::RunControl {
        cancel: Some(&done),
        live_stdin: Some(stdin),
        on_stdout_line: Some(Arc::new(move |line: &str| {
            if let Some(next) = locked(&on_line).on_line(line) { answers.lock().write(&next); }
            false
        })),
        ..Default::default()
    };
    let args = vec![bin.to_string_lossy().into_owned(), "app-server".into()];
    runtime::run_controlled(root, &args, timeout, None, Some(AppServerProbe::INITIALIZE), &BTreeMap::new(), RUNNER_STRIP_ENV, &ctl);
    let mut probe = locked(&probe);
    if probe.ok == Some(true) { std::mem::take(&mut probe.models) } else { vec![] }
}

type CodexCacheEntry = (PathBuf, Option<SystemTime>, Vec<(String, Option<String>)>);
static CODEX_MODEL_CACHE: LazyLock<Mutex<Option<CodexCacheEntry>>> = LazyLock::new(Default::default);

fn cached_codex_models() -> Vec<(String, Option<String>)> {
    if cfg!(test) { return vec![]; }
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

/// Efforts offered while a model's own list is unknown.
fn effort_option() -> ModelOptionDesc {
    ModelOptionDesc {
        id: "reasoningEffort".into(),
        label: "推理强度".into(),
        values: runtime::strings(&["low", "medium", "high", "xhigh"]),
        default: Some("medium".into()),
    }
}

/// The model's own efforts as app-server reports them; none reported ⇒ no option.
fn listed_option(m: &CliModel) -> Option<ModelOptionDesc> {
    (!m.efforts.is_empty()).then(|| ModelOptionDesc { values: m.efforts.clone(), default: m.default_effort.clone(), ..effort_option() })
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CacheModelRow {
    slug: Option<String>,
    display_name: Option<String>,
    visibility: Option<String>,
}

fn push_model(list: &mut Vec<ModelEntry>, id: &str, label: Option<&str>, option: Option<ModelOptionDesc>) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) { return; }
    if list.iter().any(|m| m.id == clean) { return; }
    list.push(ModelEntry {
        id: clean.into(),
        label: trim_opt(label).unwrap_or(clean).into(),
        option,
    });
}

/// The effort to launch with: what the model lists goes through unchanged. Otherwise (e.g. list unknown)
/// `max`, which not every model takes, becomes `xhigh`, and values codex does not know are dropped.
fn launch_effort(raw: &str, supported: &[String]) -> Option<String> {
    let raw = raw.trim();
    if supported.iter().any(|e| e == raw) { return Some(raw.into()); }
    match raw.to_ascii_lowercase().as_str() {
        "max" => Some("xhigh".into()),
        e @ ("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "ultra") => Some(e.into()),
        _ => None,
    }
}

fn append_bound_mcp_args(root: &Path, meta: &ManagedSessionMeta, args: &mut Vec<String>) {
    let Some(spec) = super::bound_mcp_spec_for_meta(root, meta) else { return };
    let serialized = spec.args.iter().map(|a| providers::toml_string(a)).collect::<Vec<_>>().join(",");
    args.extend([
        "-c".into(), format!("mcp_servers.zeno.command={}", providers::toml_string(&spec.command)),
        "-c".into(), format!("mcp_servers.zeno.args=[{serialized}]"),
        // Saving a reply draft runs a model of its own, longer than Codex's default tool timeout.
        "-c".into(), format!("mcp_servers.zeno.tool_timeout_sec={}", providers::CHAT_MCP_TOOL_TIMEOUT_MS / 1000),
    ]);
}

pub(crate) fn build_turn_args(root: &Path, meta: &ManagedSessionMeta, bin: &Path) -> Vec<String> {
    let effort = meta.model_options.get("reasoningEffort")
        .or_else(|| meta.model_options.get("effort"))
        .and_then(|v| {
            let model = trim_opt(meta.model.as_deref()).unwrap_or("");
            let supported = MODELS.known(root, bin).into_iter().find(|m| m.id == model).map(|m| m.efforts).unwrap_or_default();
            launch_effort(v, &supported)
        });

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

/// Codex's own tool for questions with options, as `codex exec --json` names it.
const ASK_TOOL: &str = "request_user_input_async";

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
    let (mut texts, mut asked): (Vec<String>, Vec<String>) = (vec![], vec![]);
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
                    texts.push(text.to_string());
                }
            } else if item_type == "tool_call" && item["tool"] == ASK_TOOL {
                // The message right before the call holds its questions; the turn goes on after them.
                asked.extend(texts.pop());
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
    let parts: Vec<String> = texts.pop().into_iter().chain(asked).collect();
    parsed.text = (!parts.is_empty()).then(|| parts.join("\n\n"));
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

struct ManagedCodexSink<'a> {
    /// Set in Ask Zeno only: a task session has no panel for choices.
    choices: Option<Locale>,
    recorder: &'a Arc<SessionEventRecorder>,
}

impl CodexEventSink for ManagedCodexSink<'_> {
    fn on_thinking(&mut self, delta: &str) { self.recorder.emit_thinking_delta(delta); }
    fn on_text(&mut self, delta: &str) { self.recorder.emit_text_delta(delta); }
    fn questions(&self, asked: &[Question]) -> Option<String> { choice_text(self.choices?, asked) }
    fn on_tool_start(&mut self, t: &CodexToolEvent) {
        self.recorder.emit_tool_start(&t.id, &t.name, t.args.clone());
    }
    fn on_tool_done(&mut self, t: &CodexToolEvent) {
        self.recorder.emit_tool_done(&t.id, &t.name, t.ok, &t.summary, t.args.clone());
    }
}

/// `None`: no resident process for this turn, run `codex exec`. `env` holds the variables of this session and turn.
#[allow(clippy::too_many_arguments)]
fn try_execute_turn_app_server(
    root: &Path,
    bin: &Path,
    meta: &ManagedSessionMeta,
    prompt: &str,
    stdout_log: &Path,
    stderr_log: &Path,
    recorder: &Arc<SessionEventRecorder>,
    env: &BTreeMap<String, String>,
) -> Option<TurnOutput> {
    if !resident::enabled() { return None; }
    let profile = Profile::for_turn(root, meta, env)?;
    let mcp = super::bound_mcp_spec_for_meta(root, meta).map(|spec| CodexMcpConfig {
        command: spec.command,
        args: spec.args,
        tool_timeout_sec: providers::CHAT_MCP_TOOL_TIMEOUT_MS / 1000,
        env: resident::mcp_env(env),
    });
    let effort = meta.model_options.get("reasoningEffort")
        .or_else(|| meta.model_options.get("effort"))
        .and_then(|v| {
            let model = trim_opt(meta.model.as_deref()).unwrap_or("");
            let supported = MODELS.known(root, bin).into_iter().find(|m| m.id == model).map(|m| m.efforts).unwrap_or_default();
            launch_effort(v, &supported)
        });
    let turn = meta.turn_count.max(1);
    let cancel = || managed_cli::is_turn_cancelled(root, &meta.session_id, turn);
    let req = CodexTurnRequest {
        profile,
        cwd: PathBuf::from(&meta.workspace_path),
        design_only: meta.design_only,
        resume_thread_id: meta.native_session_id.clone(),
        model: meta.model.clone(),
        effort,
        mcp,
        prompt: prompt.to_string(),
        cancel: Some(&cancel),
        timeout: None,
        raw_log_path: Some(stdout_log.to_path_buf()),
    };
    match super::codex_app::execute_turn(root, bin, &req, &mut TurnSteers::new(root, meta, recorder),
        &mut ManagedCodexSink { choices: meta.is_chat().then(|| runtime::locale(root)), recorder }) {
        Ok(res) => {
            let _ = fs::write(stderr_log, "");
            let cancelled = res.cancelled || cancel();
            Some(TurnOutput {
                ok: !cancelled,
                cancelled,
                native_session_id: Some(res.thread_id),
                assistant_text: trim_opt(Some(&res.full_text)).map(str::to_string),
                error: None,
                usage: res.usage,
                resolved_model: meta.model.clone(),
            })
        }
        Err(CodexAppError::Unavailable(reason)) => {
            crate::events::eprint("warn", &format!("codex app-server unavailable, falling back to codex exec: {}", redact(&reason, 200)));
            None
        }
        Err(CodexAppError::Turn { message, thread_id }) => {
            let _ = fs::write(stderr_log, &message);
            Some(TurnOutput {
                cancelled: cancel(),
                native_session_id: trim_opt(Some(&thread_id)).map(str::to_string).or_else(|| meta.native_session_id.clone()),
                error: Some(format!("codex app-server 执行失败：{}", redact(&message, 320))),
                resolved_model: meta.model.clone(),
                ..Default::default()
            })
        }
    }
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
    let bin = find_binary(root)?;
    let (mut env, strip_env) = super::session_env_and_strip_for_meta(root, meta);
    env.extend(transient_env.cloned().unwrap_or_default());
    if let Some(res) = try_execute_turn_app_server(root, &bin, meta, prompt, stdout_log, stderr_log, recorder, &env) {
        return Ok(res);
    }
    let args = build_turn_args(root, meta, &bin);
    let cwd = PathBuf::from(&meta.workspace_path);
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
        let listed = bin.map(|b| MODELS.discover(root, &b)).unwrap_or_default();
        let mut models = vec![];
        for item in runner_cfg(root)["models"].as_array().into_iter().flatten() {
            let id = s(item);
            match listed.iter().find(|m| m.id == id.trim()) {
                Some(m) => push_model(&mut models, &m.id, Some(&m.label), listed_option(m)),
                None => push_model(&mut models, &id, None, Some(effort_option())),
            }
        }
        for m in &listed { push_model(&mut models, &m.id, Some(&m.label), listed_option(m)); }
        if listed.is_empty() {
            for (slug, display_name) in cached_codex_models() {
                push_model(&mut models, &slug, display_name.as_deref(), Some(effort_option()));
            }
            if models.is_empty() {
                for slug in ["gpt-5.4", "gpt-5.3-codex", "o3"] {
                    push_model(&mut models, slug, None, Some(effort_option()));
                }
            }
            for id in saved_default_models(root, self.id()) { push_model(&mut models, &id, None, Some(effort_option())); }
        }
        ModelCatalog {
            available,
            default: None,
            providers: vec![ModelProviderEntry {
                id: "codex".into(),
                driver: "codex".into(),
                label: "Codex".into(),
                models,
                default_option: Some(effort_option()),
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
    use crate::testkit::{set_runner_models, write_exec_script};
    use std::time::{Duration, Instant};

    #[test]
    fn exec_output_keeps_a_question_asked_before_the_last_message() {
        let msg = |t: &str| json!({"type": "item.completed", "item": {"id": "i", "type": "agent_message", "text": t}}).to_string();
        let ask = json!({"type": "item.completed", "item": {"id": "i", "type": "tool_call", "tool": ASK_TOOL}}).to_string();
        let text = |lines: &[&str]| parse_codex_jsonl(&lines.join("\n")).text;
        assert_eq!(text(&[&msg("Looking."), &msg("Which?\n- a\n- b"), &ask, &msg("Done.")]).as_deref(), Some("Done.\n\nWhich?\n- a\n- b"));
        assert_eq!(text(&[&msg("Which?\n- a\n- b"), &ask]).as_deref(), Some("Which?\n- a\n- b"));
        assert_eq!((text(&[&msg("One."), &msg("Two.")]).as_deref(), text(&[])), (Some("Two."), None));
    }

    /// Two pages, a hidden row and interleaved notifications. Exits when stdin closes before a page is answered, and
    /// never on its own afterwards, like the real app-server.
    const STUB: &str = r#"#!/bin/sh
[ "$1" = app-server ] || exit 9
exec 3<&0
next() { read -r line || exit 0; case "$line" in *"$1"*) ;; *) exit 8 ;; esac; }
still_open() { cat <&3 >/dev/null & sleep 0.2; kill $! 2>/dev/null || exit 0; }
next '"initialize"'
echo '{"method":"configWarning","params":{"id":2}}'
echo '{"id":1,"result":{"userAgent":"stub"}}'
next '"initialized"'
next '"config/read"'
echo '{"id":2,CONFIG}'
next '"model/list"'
still_open
echo '{"method":"account/updated","params":{}}'
echo 'not json'
echo '{"id":3,"result":{"data":[{"model":"gpt-a","displayName":"GPT A","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"max"},{"reasoningEffort":"ultra"}],"defaultReasoningEffort":"low"},{"model":"gpt-hidden","displayName":"H","hidden":true,"supportedReasoningEfforts":[]}],"nextCursor":"p2"}}'
next '"cursor":"p2"'
still_open
echo '{"method":"account/updated","params":{}}'
echo '{"id":4,"result":{"data":[{"model":"claude-b","displayName":"B","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"none"},{"reasoningEffort":"high"}],"defaultReasoningEffort":"high"},{"model":"plain-c","displayName":"C","hidden":false,"supportedReasoningEfforts":[],"defaultReasoningEffort":"medium"}],"nextCursor":null}}'
while :; do sleep 0.1; done
"#;

    fn model(id: &str, label: &str, efforts: &[&str], default: Option<&str>) -> CliModel {
        CliModel { id: id.into(), label: label.into(), efforts: runtime::strings(efforts), default_effort: default.map(str::to_string) }
    }
    fn listed() -> Vec<CliModel> {
        vec![model("gpt-a", "GPT A", &["low", "max", "ultra"], Some("low")), model("claude-b", "B", &["none", "high"], Some("high")), model("plain-c", "C", &[], None)]
    }

    #[test]
    fn app_server_probe_reads_every_page_and_always_ends_the_child() {
        let root = util::test_root();
        let r = root.path();
        let started = Instant::now();
        let stub = |name: &str, config: &str| probe_app_server(r, &write_exec_script(r, name, &STUB.replace("CONFIG", config)), 15.0);
        assert_eq!(stub("codex", r#""error":{"code":-32601}"#), listed());
        assert!(started.elapsed() < Duration::from_secs(10), "ended once the last page arrived");
        let defaults = stub("configured", r#""result":{"config":{"model_reasoning_effort":"max"}}"#).into_iter().map(|m| m.default_effort).collect::<Vec<_>>();
        assert_eq!(defaults, [Some("max".into()), Some("high".into()), None], "config.toml's effort where the model has it");
        for (name, body) in [
            ("silent", "cat >/dev/null"), ("exits", "exit 1"),
            ("error", "read -r l; echo '{\"id\":1,\"error\":{\"message\":\"no\"}}'; cat >/dev/null"),
            ("half", "read -r l; echo '{\"id\":1,\"result\":{}}'; read -r l; read -r l; echo '{\"id\":2,\"result\":{}}'; read -r l; echo '{\"id\":3,\"result\":{\"data\":[{\"model\":\"gpt-a\"}],\"nextCursor\":\"x\"}}'; cat >/dev/null"),
        ] {
            let started = Instant::now();
            assert!(probe_app_server(r, &write_exec_script(r, name, &format!("#!/bin/sh\n{body}\n")), 1.0).is_empty(), "{name}");
            assert!(started.elapsed() < Duration::from_secs(8), "{name}");
        }
    }

    #[test]
    fn catalog_and_launch_use_each_models_own_efforts() {
        let root = util::test_root();
        let r = root.path();
        let bin = write_exec_script(r, "codex", "#!/bin/sh\nexit 1\n");
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"runners": {"codex": {"binary": bin, "models": ["claude-b", "my-own"]}}}})).unwrap();
        set_runner_models(r, "codex", json!({"general": {"provider": "codex", "model": "gpt-a", "options": {"reasoningEffort": "ultra"}}}));
        let rows = || CodexRunner.list_models(r).providers.remove(0).models.into_iter()
            .map(|m| (m.id, m.option.map(|o| (o.values.join(","), o.default.unwrap_or_default())))).collect::<Vec<_>>();
        let row = |id: &str, values: &str, default: &str| (id.to_string(), (!values.is_empty()).then(|| (values.to_string(), default.to_string())));
        let effort = |model: Option<&str>, value: &str| {
            let meta = ManagedSessionMeta { model: model.map(str::to_string), model_options: BTreeMap::from([("reasoningEffort".into(), value.into())]), ..Default::default() };
            build_turn_args(r, &meta, &find_binary(r).unwrap()).into_iter().find_map(|a| a.strip_prefix("model_reasoning_effort=").map(str::to_string))
        };
        let is = |v: &str| Some(format!("\"{v}\""));
        let generic = "low,medium,high,xhigh";

        assert_eq!(rows(), [row("claude-b", generic, "medium"), row("my-own", generic, "medium"), row("gpt-a", generic, "medium")], "list unknown: a saved default stays");
        assert_eq!((effort(Some("gpt-a"), "max"), effort(Some("gpt-a"), "ultra"), effort(Some("gpt-a"), "bogus")), (is("xhigh"), is("ultra"), None));

        util::write_json(&r.join("state/runner_models/codex.json"), &json!({"binary": find_binary(r).unwrap(), "at": 1, "models": listed()})).unwrap();
        assert_eq!(rows(), [row("claude-b", "none,high", "high"), row("my-own", generic, "medium"), row("gpt-a", "low,max,ultra", "low"), row("plain-c", "", "")]);
        for (m, e) in [("gpt-a", "max"), ("gpt-a", "ultra"), ("claude-b", "none"), ("claude-b", "high")] { assert_eq!(effort(Some(m), e), is(e), "{m}"); }
        for m in [Some("claude-b"), Some("my-own"), None] { assert_eq!(effort(m, "max"), is("xhigh"), "{m:?}"); }
    }
}
