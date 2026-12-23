//! Built-in Claude Code CLI (`claude`) task runner adapter.
//! Strictly uses official documented CLI flags (`-p`, `--output-format stream-json`, `--verbose`,
//! `--permission-mode`, `--mcp-config`, `--settings`, `--add-dir`, `--resume`, `--model`, `--effort`).
//! Never reads OAuth credentials directly and never mutates global `~/.claude` user settings.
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
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct ClaudeRunner;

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
    if clean.is_empty() || !valid_model_token(clean) || list.iter().any(|m| m.id == clean) {
        return;
    }
    list.push(ModelEntry {
        id: clean.into(),
        label: trim_opt(label).unwrap_or(clean).into(),
        option: Some(effort_option()),
    });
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
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    if !effort.is_empty() && matches!(effort, "low" | "medium" | "high" | "xhigh" | "max") {
        args.extend(["--effort".into(), effort.into()]);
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
        let available = find_binary(root).is_ok();
        let mut models = vec![];
        for item in runner_cfg(root)["models"].as_array().into_iter().flatten() {
            push_model(&mut models, &s(item), None);
        }
        for (slug, lbl) in [
            ("opus", "Claude Opus"),
            ("sonnet", "Claude Sonnet"),
            ("fable", "Claude Fable"),
            ("haiku", "Claude Haiku"),
        ] {
            push_model(&mut models, slug, Some(lbl));
        }
        ModelCatalog {
            available,
            default: None,
            providers: vec![ModelProviderEntry {
                id: "claude".into(),
                driver: "claude".into(),
                label: "Claude Code".into(),
                models,
                default_option: None,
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
