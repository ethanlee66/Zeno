//! Chat runs: what the turn may access, the invocation, the channels its MCP server talks back on, and execution.
use super::{
    CHAT_MCP_TOOL_TIMEOUT_MS, CHAT_PERMISSION_PROMPT_TOOL, CHAT_PROVIDERS, STREAMING_CHAT_PROVIDERS, STRIPPED_ENV,
    access::{ChatAccess, agy_chat_settings, chat_secret_paths, claude_path_rule, claude_protected_rules, claude_scope_rules, ensure_agy_workspace_mcp, flag_safe},
    cli_env,
    invoke::{Invocation, agy_stream_base_args, agy_user_stdin, append_agy_model_args, invocation_preview, push_opt_flag},
    mcp_binary_path, parse::{CliRunResult, parse_output_full}, resolve_binary,
    round_dur,
};
use crate::{
    base::{runtime, util::{self, Result}},
    data::{chat_runs::not_a_command, records::chat::ChatPermissionMode},
    engines::brain::{BrainConfig, scope_paths},
};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::Instant};

pub(super) const CLAUDE_CHAT_TOOLS: &str = "Read,Glob,Grep,Bash,Edit,Write,WebFetch,WebSearch";
const CLAUDE_CHAT_DENIED_TOOLS: &[&str] = &["NotebookEdit", "Task", "Agent"];

pub fn chat_binary(root: &Path, cfg: &BrainConfig, provider: &str) -> Option<PathBuf> {
    if !CHAT_PROVIDERS.contains(&provider) { return None; }
    if provider == cfg.provider && !cfg.binary.trim().is_empty() {
        return resolve_binary(root, cfg.binary.trim());
    }
    match provider {
        "codex" => super::codex::find_binary(root).ok(),
        "opencode" => super::opencode::find_binary(root).ok(),
        "agy" => super::agy::find_binary(root).ok(),
        _ => super::claude::find_binary(root).ok(),
    }
}

pub fn chat_access(root: &Path, session: &str) -> Result<ChatAccess> {
    let scope = match crate::data::evidence::chat_session_meta(root, session) {
        Some(m) if m.webhook => scope_paths::for_run(root, &m.domain)?,
        _ => None,
    };
    let mut read_dirs = vec![root.to_path_buf()];
    let mut writable_dirs = vec![];
    let mut readonly_repos = vec![];
    for (id, repos) in crate::data::projects::list_by_domain(root).unwrap_or_default() {
        if scope.as_ref().is_some_and(|sc| sc.domain != id) { continue; }
        for repo in repos {
            let path = PathBuf::from(&repo.path);
            if repo.exists && path.is_dir() {
                if !read_dirs.contains(&path) { read_dirs.push(path.clone()); }
                if repo.is_direct_edit() {
                    if !writable_dirs.contains(&path) { writable_dirs.push(path); }
                } else {
                    if !readonly_repos.contains(&path) { readonly_repos.push(path.clone()); }
                    for gd in crate::data::git_tools::repo_git_dirs(root, &path) {
                        if !writable_dirs.contains(&gd) { writable_dirs.push(gd); }
                    }
                }
            }
        }
    }
    Ok(ChatAccess { read_dirs, writable_dirs, readonly_repos, secrets: chat_secret_paths(root), scope })
}

/// Current-turn chat attachments: `dir` is the run's private copy (see `chat_attachments::stage`; images and
/// documents with their extracted text) and is the only attachment location the CLI may read; claude additionally
/// receives the image `files` natively via stream-json input (documents are only ever referenced by path).
#[derive(Clone, Debug, Default)]
pub struct ChatImages { pub dir: Option<PathBuf>, pub files: Vec<ChatImageFile> }
#[derive(Clone, Debug)]
pub struct ChatImageFile { pub path: PathBuf, pub mime: String }

/// `chat_access` plus read access to this turn's staged image dir and extra read-only dirs (e.g. a sub-agent
/// follow-up's child repo, worktree, or session dir). Paths inside `root` or a scoped chat's `deny_read` are never added.
pub fn chat_turn_access_with_extra(root: &Path, session: &str, images: &ChatImages, extra_read_dirs: &[PathBuf]) -> Result<ChatAccess> {
    let mut access = chat_access(root, session)?;
    if let Some(dir) = &images.dir {
        if !access.read_dirs.contains(dir) { access.read_dirs.push(dir.clone()); }
        if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(dir) { sc.allow_read.push(dir.clone()); }
    }
    if !extra_read_dirs.is_empty() {
        let root_canon = util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        for raw in extra_read_dirs {
            if !raw.is_dir() { continue; }
            let canon = util::canonicalize(raw).unwrap_or_else(|_| raw.clone());
            if raw.starts_with(root) || canon.starts_with(&root_canon) { continue; }
            if let Some(sc) = access.scope.as_ref() {
                let denied = sc.deny_read.iter().any(|d| {
                    let dc = util::canonicalize(d).unwrap_or_else(|_| d.clone());
                    raw.starts_with(d) || canon.starts_with(d) || raw.starts_with(&dc) || canon.starts_with(&dc)
                });
                if denied { continue; }
            }
            if !access.read_dirs.contains(&canon) { access.read_dirs.push(canon.clone()); }
            if let Some(sc) = access.scope.as_mut() {
                for p in [raw.clone(), canon] {
                    if !sc.allow_read.contains(&p) { sc.allow_read.push(p); }
                }
            }
        }
    }
    Ok(access)
}

fn push_add_dirs(args: &mut Vec<String>, access: &ChatAccess) {
    for dir in access.read_dirs.iter().skip(1) { args.extend(["--add-dir".into(), dir.to_string_lossy().into_owned()]); }
}

/// One `--input-format stream-json` user message for claude: image blocks first, then the text prompt.
fn claude_stream_user_stdin(prompt: &str, images: &[ChatImageFile]) -> Result<String> {
    let mut content = images.iter().map(|img| {
        let bytes = std::fs::read(&img.path).map_err(|e| format!("读取图片失败：{e}"))?;
        Ok(json!({"type": "image", "source": {"type": "base64", "media_type": img.mime, "data": crate::data::chat_attachments::encode_base64(&bytes)}}))
    }).collect::<Result<Vec<Value>>>()?;
    content.push(json!({"type": "text", "text": not_a_command(prompt)}));
    Ok(format!("{}\n", json!({"type": "user", "message": {"role": "user", "content": content}})))
}

pub(super) fn chat_timeout(cfg: &BrainConfig) -> u64 { cfg.timeout_seconds }

/// `images` only change the claude invocation (native image blocks in its stream-json stdin message); agy reads them
/// from the paths listed in `prompt` because its stream-json input accepts text blocks only.
#[cfg(test)]
pub fn build_chat_invocation(
    cfg: &BrainConfig, binary: &Path, access: &ChatAccess, mcp_config: Option<&Path>, agy_settings: Option<&Path>, prompt: &str, images: &[ChatImageFile],
) -> Result<Invocation> {
    build_chat_invocation_with_session(Path::new(""), cfg, binary, access, mcp_config, agy_settings, prompt, images, None)
}

/// How `claude` in `Review` mode asks the host to approve a tool call:
/// - `Mcp`: legacy one-shot fallback via `mcp__zeno__permission_prompt` over HTTP.
/// - `Stdio`: resident pooled chat via `--permission-prompt-tool stdio` (`control_request` `can_use_tool` over stdout/stdin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClaudePermissionTransport { Mcp, Stdio }

#[allow(clippy::too_many_arguments)]
pub fn build_chat_invocation_with_session(
    root: &Path, cfg: &BrainConfig, binary: &Path, access: &ChatAccess, mcp_config: Option<&Path>, agy_settings: Option<&Path>,
    prompt: &str, images: &[ChatImageFile], session_resume: Option<Option<&str>>,
) -> Result<Invocation> {
    build_chat_invocation_inner(root, cfg, binary, access, mcp_config, agy_settings, prompt, images, session_resume, ClaudePermissionTransport::Mcp, false)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_claude_chat_invocation_with_transport(
    root: &Path, cfg: &BrainConfig, binary: &Path, access: &ChatAccess, mcp_config: &Path,
    prompt: &str, images: &[ChatImageFile], session_resume: Option<Option<&str>>,
    permission_transport: ClaudePermissionTransport, thinking_summaries: bool,
) -> Result<Invocation> {
    build_chat_invocation_inner(root, cfg, binary, access, Some(mcp_config), None, prompt, images, session_resume, permission_transport, thinking_summaries)
}

#[allow(clippy::too_many_arguments)]
fn build_chat_invocation_inner(
    root: &Path, cfg: &BrainConfig, binary: &Path, access: &ChatAccess, mcp_config: Option<&Path>, agy_settings: Option<&Path>,
    prompt: &str, images: &[ChatImageFile], session_resume: Option<Option<&str>>,
    permission_transport: ClaudePermissionTransport, thinking_summaries: bool,
) -> Result<Invocation> {
    let (model, effort, full_access, sandbox) = (
        cfg.model.trim(),
        cfg.effort.trim(),
        cfg.chat_permission_mode == ChatPermissionMode::FullAccess,
        cfg.chat_permission_mode == ChatPermissionMode::Sandbox,
    );
    let mut args = vec![binary.to_string_lossy().into_owned()];
    let stdin = match cfg.provider.as_str() {
        "claude" => {
            let mcp = mcp_config.ok_or("claude 对话缺少 MCP 配置")?;
            let root = access.read_dirs.first().ok_or("claude 对话缺少工作目录")?;
            let mut hard_deny = if full_access { vec![] } else { claude_protected_rules(root, mcp) };
            if sandbox {
                for tool in ["Edit", "Write"] {
                    hard_deny.extend(claude_scope_rules(tool, &access.readonly_repos));
                }
                for secret in &access.secrets {
                    for tool in ["Read", "Edit", "Write"] {
                        hard_deny.push(claude_path_rule(tool, secret));
                    }
                }
            }
            if let Some(sc) = access.scope.as_ref().filter(|_| !full_access) {
                for tool in ["Read", "Edit", "Write"] { hard_deny.extend(claude_scope_rules(tool, &sc.deny_read)); }
            }
            let mut settings = if full_access {
                json!({"sandbox": {"enabled": false}})
            } else if sandbox {
                json!({"permissions": {"deny": hard_deny}})
            } else {
                json!({"permissions": {"ask": access.secrets.iter().map(|p| claude_path_rule("Read", p)).collect::<Vec<_>>(), "deny": hard_deny}})
            };
            if thinking_summaries && let Some(obj) = settings.as_object_mut() {
                obj.entry("showThinkingSummaries").or_insert(json!(true));
            }
            args.push("-p".into());
            if session_resume.is_none() {
                args.push("--no-session-persistence".into());
            }
            args.extend(runtime::strings(&[
                "--output-format", "stream-json", "--verbose",
                "--include-partial-messages",
            ]));
            if !super::claude::has_managed_mcp_config() {
                args.extend(runtime::strings(&["--mcp-config", &mcp.to_string_lossy(), "--strict-mcp-config"]));
            }
            args.extend(runtime::strings(&[
                // With full access the owner's own skills and global rules apply, as on the other engines.
                "--setting-sources", if full_access { "user" } else { "project" }, "--settings", &settings.to_string(),
            ]));
            if thinking_summaries {
                args.extend(runtime::strings(&["--thinking-display", "summarized"]));
            }
            if full_access {
                args.push("--dangerously-skip-permissions".into());
            } else if sandbox {
                args.extend(runtime::strings(&["--permission-mode", "auto"]));
            } else {
                let prompt_tool = match permission_transport {
                    ClaudePermissionTransport::Mcp => CHAT_PERMISSION_PROMPT_TOOL,
                    ClaudePermissionTransport::Stdio => "stdio",
                };
                args.extend(runtime::strings(&["--permission-mode", "default", "--permission-prompt-tool", prompt_tool]));
            }
            push_add_dirs(&mut args, access);
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--effort", effort);
            let zeno_tools: Vec<String> = crate::data::mcp_binding::TOOL_NAMES.iter()
                .map(|n| format!("mcp__zeno__{n}")).filter(|t| t != CHAT_PERMISSION_PROMPT_TOOL).collect();
            args.extend(["--allowedTools".into(), zeno_tools.join(",")]);
            if !full_access {
                // A skill can allow tools by itself, which would get round the approvals of these modes.
                args.extend(["--disable-slash-commands".into(), "--disallowedTools".into()]);
                args.extend(CLAUDE_CHAT_DENIED_TOOLS.iter().map(|t| (*t).into()));
                args.extend(flag_safe(&hard_deny));
            }
            let tools = if full_access {
                "default".to_string()
            } else if !sandbox && permission_transport == ClaudePermissionTransport::Stdio {
                // `AskUserQuestion` is delivered over `--permission-prompt-tool stdio` (`can_use_tool`) in Review mode.
                format!("{CLAUDE_CHAT_TOOLS},AskUserQuestion")
            } else {
                CLAUDE_CHAT_TOOLS.to_string()
            };
            args.extend(["--tools".into(), tools]);
            if let Some(Some(rid)) = session_resume.map(|r| r.map(str::trim).filter(|s| !s.is_empty())) {
                args.extend(["--resume".into(), rid.into()]);
            }
            // Always stream-json input, so a running turn can take steers on the same stdin (see `ClaudeSteerPipe`).
            args.extend(runtime::strings(&["--input-format", "stream-json", "--replay-user-messages"]));
            claude_stream_user_stdin(prompt, images)?
        }
        "agy" => {
            // `0` tells agy to wait until the turn completes; positive timeouts stop shortly before the outer kill to flush events.
            let print_timeout = match chat_timeout(cfg) {
                0 => 0,
                t => t.saturating_sub(15).max(1),
            };
            agy_stream_base_args(&mut args, print_timeout, Some(agy_settings.ok_or("agy 对话缺少会话级权限配置")?));
            push_add_dirs(&mut args, access);
            append_agy_model_args(&mut args, root, binary, model, effort);
            if let Some(Some(rid)) = session_resume.map(|r| r.map(str::trim).filter(|s| !s.is_empty())) {
                args.extend(["--resume".into(), rid.into()]);
            }
            args.push(if full_access { "--dangerously-skip-permissions" } else { "--sandbox" }.into());
            agy_user_stdin(prompt)
        }
        other => return Err(format!("{other} 不支持流式直连对话（仅支持 {}）", STREAMING_CHAT_PROVIDERS.join(" / "))),
    };
    let preview = invocation_preview(&args, prompt);
    Ok(Invocation { args, stdin: Some(stdin), preview, prompt_file: None })
}

pub struct ChatPermissionChannel { pub nonce: String, pub url: String }

/// The chat run's dispatch channel (`crate::data::chat_turns`): its registry nonce and the server's endpoint.
pub struct ChatDispatchChannel { pub nonce: String, pub url: String }

/// Per-run channels a chat CLI's MCP server talks back on (all optional), plus per-turn extra read-only dirs.
#[derive(Default)]
pub struct ChatChannels {
    pub permission: Option<ChatPermissionChannel>,
    pub dispatch: Option<ChatDispatchChannel>,
    pub extra_read_dirs: Vec<PathBuf>,
    pub bind_session_id: Option<String>,
    pub session_resume: Option<Option<String>>,
}

#[allow(clippy::too_many_arguments)]
pub fn execute_chat(
    root: &Path, cfg: &BrainConfig, prompt: &str, images: &ChatImages, session_id: &str, channels: &ChatChannels, ctl: &runtime::RunControl,
) -> Result<CliRunResult> {
    if !STREAMING_CHAT_PROVIDERS.contains(&cfg.provider.as_str()) {
        return Err(format!("{} 不支持对话模式（对话仅支持 {}）", cfg.provider, STREAMING_CHAT_PROVIDERS.join(" / ")));
    }
    let binary = chat_binary(root, cfg, &cfg.provider)
        .ok_or_else(|| format!("未找到 CLI 可执行文件：{}（请确认已安装并在 PATH / 自定义路径中可用）", cfg.provider))?;
    let mut access = chat_turn_access_with_extra(root, session_id, images, &channels.extra_read_dirs)?;
    let wt_slot = channels.bind_session_id.as_deref()
        .filter(|sid| crate::data::records::runner::valid_session_id(sid) && matches!(cfg.chat_permission_mode, ChatPermissionMode::Sandbox | ChatPermissionMode::FullAccess))
        .map(|sid| crate::data::git_tools::session_worktree_slot(root, sid));
    if let Some(slot) = &wt_slot {
        let _ = std::fs::create_dir_all(slot);
        if !access.read_dirs.contains(slot) { access.read_dirs.push(slot.clone()); }
        if !access.writable_dirs.contains(slot) { access.writable_dirs.push(slot.clone()); }
        if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(slot) {
            sc.allow_read.push(slot.clone());
        }
        for gd in &access.writable_dirs {
            if !access.read_dirs.contains(gd) { access.read_dirs.push(gd.clone()); }
            if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(gd) {
                sc.allow_read.push(gd.clone());
            }
        }
    }
    let (mcp_file, agy_settings_file) = if cfg.provider == "agy" {
        ensure_agy_workspace_mcp(root)?;
        (None, Some(util::write_temp_json("zeno-agy-chat-settings-", &agy_chat_settings(&access, cfg.chat_permission_mode))?))
    } else {
        let mut mcp_args = vec!["--root".into(), root.to_string_lossy().into_owned(), "--actor".into(), "chat".into()];
        if !session_id.trim().is_empty() { mcp_args.extend(["--chat-session".into(), session_id.trim().into()]); }
        if let Some(bsid) = channels.bind_session_id.as_deref().filter(|s| crate::data::records::runner::valid_session_id(s)) {
            mcp_args.extend(["--bind-session-id".into(), bsid.into()]);
        }
        let mut server = json!({"command": mcp_binary_path().to_string_lossy(), "args": mcp_args});
        let mut env = serde_json::Map::new();
        if let Some(p) = channels.permission.as_ref().filter(|p| cfg.chat_permission_mode == ChatPermissionMode::Review && !p.url.trim().is_empty()) {
            env.insert(crate::data::chat_permissions::ENV_RUN_NONCE.into(), json!(p.nonce));
            env.insert(crate::data::chat_permissions::ENV_PERMISSION_URL.into(), json!(p.url));
        }
        if let Some(sp) = channels.dispatch.as_ref() {
            env.insert(crate::data::mcp_binding::ENV_NONCE.into(), json!(sp.nonce));
            env.insert(crate::data::mcp_binding::ENV_URL.into(), json!(sp.url));
        }
        if !env.is_empty() { server["env"] = Value::Object(env); }
        (Some(util::write_temp_json("zeno-chat-mcp-", &json!({"mcpServers": {"zeno": server}}))?), None)
    };
    let resume_ref = channels.session_resume.as_ref().map(|opt| opt.as_deref());
    let inv = build_chat_invocation_with_session(root, cfg, &binary, &access, mcp_file.as_ref().map(|f| f.path()), agy_settings_file.as_ref().map(|f| f.path()), prompt, &images.files, resume_ref)?;
    let mut extra = cli_env(root);
    if cfg.provider == "claude" {
        super::claude::apply_runtime_env(&mut extra);
        extra.insert("MCP_TOOL_TIMEOUT".into(), CHAT_MCP_TOOL_TIMEOUT_MS.to_string());
    }
    // agy shares the workspace MCP config, so the chat identity and session reach its MCP server only through the
    // inherited env.
    if cfg.provider == "agy" {
        extra.insert(crate::data::mcp_binding::ENV_MCP_ACTOR.into(), "chat".into());
        if util::valid_store_id(session_id.trim()) { extra.insert(crate::data::mcp_binding::ENV_CHAT_SESSION.into(), session_id.trim().into()); }
        if let Some(bsid) = channels.bind_session_id.as_deref().filter(|s| crate::data::records::runner::valid_session_id(s)) {
            extra.insert(crate::data::mcp_binding::ENV_BIND_SESSION_ID.into(), bsid.into());
        }
        if let Some(sp) = channels.dispatch.as_ref() {
            extra.insert(crate::data::mcp_binding::ENV_NONCE.into(), sp.nonce.clone());
            extra.insert(crate::data::mcp_binding::ENV_URL.into(), sp.url.clone());
        }
    }
    let started = Instant::now();
    let mut args = inv.args;
    let mut preview = inv.preview;
    let mut out = runtime::run_controlled(root, &args, chat_timeout(cfg) as f64, Some(root), inv.stdin.as_deref(), &extra, STRIPPED_ENV, ctl);
    if cfg.provider == "agy" && out.code != 0 && super::agy::effort_unsupported_error(&out.stderr, &out.stdout) {
        let listed = super::agy::MODELS.known(root, &binary);
        if let Some(retry_args) = super::agy::retry_args_without_unsupported_effort(&args, &listed) {
            args = retry_args;
            preview = invocation_preview(&args, prompt);
            out = runtime::run_controlled(root, &args, chat_timeout(cfg) as f64, Some(root), inv.stdin.as_deref(), &extra, STRIPPED_ENV, ctl);
        }
    }
    if let Some(slot) = &wt_slot {
        let _ = std::fs::remove_dir(slot);
    }
    let cancelled = out.code == runtime::CANCELLED_EXIT_CODE && ctl.cancel.is_some_and(|c| c());
    let mut parsed = parse_output_full(&cfg.provider, out.code, &out.stdout, &out.stderr);
    if parsed.ok && !cancelled && parsed.full_text.trim().is_empty() {
        parsed.ok = false;
        parsed.summary.clear();
        if cfg.provider == "agy" {
            parsed.error_code = Some("permission_denied".into());
            parsed.error = Some("Antigravity 未生成回复。后台工具可能被权限拒绝或执行已中断；请检查聊天权限设置，或切换引擎重试。".into());
        } else {
            parsed.error = Some("模型未生成回复，请重试或切换引擎。".into());
        }
    }
    Ok(CliRunResult::from_parsed(parsed, out.code, round_dur(started), preview, cancelled))
}
