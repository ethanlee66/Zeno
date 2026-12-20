//! Built-in Antigravity CLI (`agy`) task runner adapter.
//! Runs normal execution turns in full-access mode (`--dangerously-skip-permissions`) and restricts
//! Phase-1 `design_only` turns to read-only plan mode (`--sandbox --mode plan`). Never mutates global user settings.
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
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

pub struct AgyRunner;

const MODEL_CACHE_TTL: Duration = Duration::from_secs(300);
type ModelCacheEntry = (PathBuf, Instant, Vec<String>);
static MODEL_CACHE: LazyLock<Mutex<Option<ModelCacheEntry>>> = LazyLock::new(Default::default);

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

fn effort_option() -> ModelOptionDesc {
    ModelOptionDesc {
        id: "effort".into(),
        label: "思考深度".into(),
        values: runtime::strings(&["low", "medium", "high", "xhigh", "max"]),
        default: Some("high".into()),
    }
}

fn push_model(list: &mut Vec<ModelEntry>, id: &str, label: Option<&str>) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) || list.iter().any(|m| m.id == clean) { return; }
    let opt = (!clean.to_ascii_lowercase().contains("orchestrator")).then(effort_option);
    list.push(ModelEntry { id: clean.into(), label: trim_opt(label).unwrap_or(clean).into(), option: opt });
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
    let out = runtime::run_with_env(root, &args, 8.0, None, None, &BTreeMap::new(), RUNNER_STRIP_ENV);
    let mut items = vec![];
    if out.code == 0 {
        for line in out.stdout.lines() {
            let token = line.trim().trim_start_matches(['*', '-', '•', ' ']).split_whitespace().next().unwrap_or("");
            if valid_model_token(token) && (token.contains('-') || token.contains('/')) && !token.eq_ignore_ascii_case("fetching") {
                if !items.iter().any(|x| x == token) { items.push(token.to_string()); }
            }
        }
    }
    if !cfg!(test) && let Ok(mut guard) = MODEL_CACHE.lock() {
        *guard = Some((bin.to_path_buf(), Instant::now(), items.clone()));
    }
    items
}

pub(crate) use super::worktree_mgr::worktree_git_dirs;

/// Session-scoped `--settings` JSON: full access during normal execution turns (`!design_only`),
/// and read-only workspace/repo access when `design_only` is active.
#[cfg(test)]
pub(crate) fn build_session_settings(root: &Path, workspace: &Path, design_only: bool) -> Value {
    build_session_settings_with_mounts(root, workspace, design_only, None, &super::ScopedRepoMounts::default())
}

pub(crate) fn build_session_settings_with_mounts(
    root: &Path,
    workspace: &Path,
    design_only: bool,
    inputs_dir: Option<&Path>,
    mounts: &super::ScopedRepoMounts,
) -> Value {
    if !design_only {
        return json!({
            "agentMode": "",
            "allowNonWorkspaceAccess": true,
            "enableTerminalSandbox": false,
            "permissions": {
                "allow": [],
                "deny": [],
            }
        });
    }
    let ws = workspace.to_string_lossy().into_owned();
    let git_dirs = worktree_git_dirs(root, workspace);
    let mut secret_bases = vec![workspace.to_path_buf()];
    for r in mounts.readonly_repos.iter().chain(&mounts.direct_write_repos) {
        if !secret_bases.contains(r) { secret_bases.push(r.clone()); }
    }
    let mut deny: Vec<String> = Vec::new();
    for secret in providers::chat_secret_paths(root) {
        let reads = providers::agy_read_rules(&secret, &secret_bases);
        let writes: Vec<String> = reads
            .iter()
            .filter_map(|r| r.strip_prefix("read_file(").map(|rest| format!("write_file({rest}")))
            .collect();
        for rule in reads.into_iter().chain(writes) {
            if !deny.contains(&rule) { deny.push(rule); }
        }
    }
    let root_canon = crate::util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let ws_canon = crate::util::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let inputs_canon = inputs_dir.map(|d| (d.to_string_lossy().into_owned(), crate::util::canonicalize(d).unwrap_or_else(|_| d.to_path_buf())));
    let inputs_in_root = inputs_canon.as_ref().is_some_and(|(_, ic)| ic.starts_with(&root_canon));
    if !ws_canon.starts_with(&root_canon) && !inputs_in_root {
        let r = root_canon.to_string_lossy().into_owned();
        deny.push(format!("read_file({r})"));
        deny.push(format!("write_file({r})"));
    }
    let push_ro_dir = |allow: &mut Vec<String>, p: &Path| {
        let ps = p.to_string_lossy().into_owned();
        let r_rule = format!("read_file({ps})");
        if !allow.contains(&r_rule) { allow.push(r_rule); }
        let canon = crate::util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let cs = canon.to_string_lossy().into_owned();
        if cs != ps {
            let rc = format!("read_file({cs})");
            if !allow.contains(&rc) { allow.push(rc); }
        }
    };
    let ws_canon_s = ws_canon.to_string_lossy().into_owned();
    deny.extend(runtime::strings(&["command(*)", "write_file(*)", "execute_url(*)", "download_url(*)"]));
    let mcp_schema_dir = expand("~/.gemini/antigravity-cli/mcp").to_string_lossy().into_owned();
    let mut allow: Vec<String> = crate::legacy::MCP_SERVER_KEYS.iter().map(|k| format!("mcp({k}/*)")).collect();
    allow.push(format!("read_file({mcp_schema_dir})"));
    allow.push(format!("read_file({ws})"));
    if ws_canon_s != ws {
        allow.push(format!("read_file({ws_canon_s})"));
    }
    if let Some((raw_i, canon_i)) = &inputs_canon {
        allow.push(format!("read_file({raw_i})"));
        let cs = canon_i.to_string_lossy().into_owned();
        if cs != *raw_i { allow.push(format!("read_file({cs})")); }
    }
    for d in &git_dirs { push_ro_dir(&mut allow, d); }
    for d in &mounts.readonly_repos { push_ro_dir(&mut allow, d); }
    for d in &mounts.direct_write_repos { push_ro_dir(&mut allow, d); }
    json!({
        "toolPermission": "request-review",
        "allowNonWorkspaceAccess": false,
        "permissions": {
            "allow": allow,
            "deny": deny,
        }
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
    ];
    if meta.design_only {
        args.extend(["--sandbox".into(), "--mode".into(), "plan".into()]);
    } else {
        args.push("--dangerously-skip-permissions".into());
    }
    args.extend(["--settings".into(), settings_path.to_string_lossy().into_owned()]);
    let mut add_dirs: Vec<PathBuf> = worktree_git_dirs(root, Path::new(&meta.workspace_path));
    if let Some(wt) = trim_opt(meta.worktree_path.as_deref()).map(Path::new).filter(|p| p.is_dir()) {
        if !add_dirs.iter().any(|d| d == wt) { add_dirs.push(wt.to_path_buf()); }
        for gd in worktree_git_dirs(root, wt) {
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
    if let Some(cid) = trim_opt(meta.native_session_id.as_deref()) {
        args.extend(["--resume".into(), cid.into()]);
    }
    let effort = meta.model_options.get("effort")
        .or_else(|| meta.model_options.get("thought_level"))
        .map(String::as_str)
        .unwrap_or("");
    if let Some(model) = trim_opt(meta.model.as_deref()) {
        // Strip legacy effort suffix when explicit effort is provided, matching `brain::providers`.
        let use_effort = !effort.is_empty() && !model.to_ascii_lowercase().contains("orchestrator");
        let base_model = if use_effort {
            model.rsplit_once('-')
                .filter(|(b, suf)| !b.is_empty() && providers::EFFORTS.contains(suf))
                .map_or(model, |(b, _)| b)
        } else {
            model
        };
        args.extend(["--model".into(), base_model.into()]);
        if use_effort { args.extend(["--effort".into(), effort.into()]); }
    } else if !effort.is_empty() {
        args.extend(["--effort".into(), effort.into()]);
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
    let settings_path = stdout_log.with_extension("agy-settings.json");
    let inputs_path = trim_opt(meta.inputs_dir.as_deref()).map(Path::new).filter(|p| p.is_dir());
    let mounts = super::scoped_repo_mounts(root, meta);
    let settings = build_session_settings_with_mounts(
        root,
        &cwd,
        meta.design_only,
        inputs_path,
        &mounts,
    );
    util::write_json(&settings_path, &settings)?;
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
            error: Some(
                "单轮执行触发了 CLI 超时中断，当前回合已安全暂停；已产生的工作区改动与会话上下文均完整保留，直接发送一条跟进消息即可继续收尾。".into()
            ),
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
        let mut models = vec![];
        for item in runner_cfg(root)["models"].as_array().into_iter().flatten() {
            push_model(&mut models, &s(item), None);
        }
        if let Some(b) = bin {
            for item in discover_cli_models(root, &b) {
                push_model(&mut models, &item, None);
            }
        }
        if models.is_empty() {
            for (slug, lbl) in [
                ("gemini-4-neon", "Gemini 4 Neon"),
                ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
                ("gemini-4-carbon", "Gemini 4 Carbon"),
                ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                ("claude-opus-5-5", "Claude Opus 5.5"),
                ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
            ] {
                push_model(&mut models, slug, Some(lbl));
            }
        }
        ModelCatalog {
            available,
            default: None,
            providers: vec![ModelProviderEntry {
                id: "agy".into(),
                driver: "agy".into(),
                label: "Antigravity".into(),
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
