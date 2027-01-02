//! Ask Zeno chat adapter over the persistent `agy acp` server pool.
use super::{
    AcpError, AcpEventSink, AcpImage, AcpMcpServer, AcpToolEvent, AcpTurnRequest, execute_turn,
    resident::{self, Profile},
};
use crate::{
    base::{events, i18n::Locale, runtime, usage::TokenUsage, util::{self, trim_opt}},
    data::{chat_turns, git_tools, mcp_binding, records::{chat::ChatPermissionMode, runner::valid_session_id}},
    engines::{brain::{BrainConfig, providers}, runners::questions::{Question, choice_text}},
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct ChatAcpSink<'a> {
    loc: Locale,
    on_event: &'a mut dyn FnMut(providers::ChatStreamEvent),
}

impl ChatAcpSink<'_> {
    fn resolve_name(tool: &AcpToolEvent) -> String {
        if let Some(ref inner) = tool.mcp_tool_name {
            let srv = tool.server_name.as_deref().unwrap_or("");
            if !srv.is_empty() && !inner.starts_with("mcp__") {
                format!("mcp__{srv}__{inner}")
            } else {
                inner.clone()
            }
        } else {
            tool.raw_name.clone()
        }
    }
}

impl AcpEventSink for ChatAcpSink<'_> {
    fn on_thinking(&mut self, delta: &str) {
        (self.on_event)(providers::ChatStreamEvent::ThinkingDelta(delta.to_string()));
    }
    fn on_message_break(&mut self) {
        (self.on_event)(providers::ChatStreamEvent::MessageBreak);
    }
    fn on_text(&mut self, delta: &str) {
        (self.on_event)(providers::ChatStreamEvent::TextDelta(delta.to_string()));
    }
    fn questions(&self, asked: &[Question]) -> Option<String> { choice_text(self.loc, asked) }
    fn on_tool_start(&mut self, tool: &AcpToolEvent) {
        let name = Self::resolve_name(tool);
        if name == providers::CHAT_PERMISSION_PROMPT_TOOL {
            return;
        }
        let args = crate::base::tool_args::sanitize(&tool.args, &providers::CHAT_ARGS);
        (self.on_event)(providers::ChatStreamEvent::BlockEnd);
        (self.on_event)(providers::ChatStreamEvent::ToolStart {
            id: tool.id.clone(),
            name,
            arguments: args,
        });
    }
    fn on_tool_done(&mut self, tool: &AcpToolEvent) {
        let name = Self::resolve_name(tool);
        if name == providers::CHAT_PERMISSION_PROMPT_TOOL {
            return;
        }
        let args = crate::base::tool_args::sanitize(&tool.args, &providers::CHAT_ARGS);
        let summary = events::redact(tool.summary.trim(), 800);
        (self.on_event)(providers::ChatStreamEvent::ToolDone {
            id: tool.id.clone(),
            name,
            ok: tool.ok,
            summary,
            arguments: args,
        });
    }
}

/// Runs an Ask Zeno `agy` turn over the persistent `agy acp` server when in `FullAccess` mode.
/// Returns `None` to fall back to `stream-json` (e.g. non-FullAccess permission modes, tests, or ACP unavailable).
#[allow(clippy::too_many_arguments)]
pub fn try_execute_chat_acp(
    root: &Path,
    cfg: &BrainConfig,
    prompt: &str,
    images: &providers::ChatImages,
    session_id: &str,
    channels: &providers::ChatChannels,
    cancel: Option<&(dyn Fn() -> bool + Sync)>,
    on_event: &mut dyn FnMut(providers::ChatStreamEvent),
) -> Option<util::Result<providers::CliRunResult>> {
    if !resident::enabled() || cfg.chat_permission_mode != ChatPermissionMode::FullAccess {
        return None;
    }
    let binary = match providers::chat_binary(root, cfg, "agy") {
        Some(b) => b,
        None => return Some(Err("未找到 CLI 可执行文件：agy（请确认已安装并在 PATH / 自定义路径中可用）".into())),
    };
    let mut access = match providers::chat_turn_access_with_extra(root, session_id, images, &channels.extra_read_dirs) {
        Ok(a) => a,
        Err(e) => return Some(Err(e)),
    };
    let wt_slot = channels
        .bind_session_id
        .as_deref()
        .filter(|sid| valid_session_id(sid))
        .map(|sid| git_tools::session_worktree_slot(root, sid));
    if let Some(slot) = &wt_slot {
        let _ = fs::create_dir_all(slot);
        if !access.read_dirs.contains(slot) { access.read_dirs.push(slot.clone()); }
        if !access.writable_dirs.contains(slot) { access.writable_dirs.push(slot.clone()); }
    }
    let mut mcp_args = vec![
        "--root".into(), root.to_string_lossy().into_owned(),
        "--actor".into(), "chat".into(),
    ];
    if !session_id.trim().is_empty() {
        mcp_args.extend(["--chat-session".into(), session_id.trim().into()]);
    }
    if let Some(bsid) = channels.bind_session_id.as_deref().filter(|s| valid_session_id(s)) {
        mcp_args.extend(["--bind-session-id".into(), bsid.into()]);
    }
    let mut mcp_env = vec![
        ("ZENO_ROOT".into(), root.to_string_lossy().into_owned()),
        (crate::data::mcp_binding::ENV_MCP_ACTOR.into(), "chat".into()),
    ];
    if util::valid_store_id(session_id.trim()) {
        mcp_env.push((crate::data::mcp_binding::ENV_CHAT_SESSION.into(), session_id.trim().into()));
    }
    if let Some(bsid) = channels.bind_session_id.as_deref().filter(|s| valid_session_id(s)) {
        mcp_env.push((crate::data::mcp_binding::ENV_BIND_SESSION_ID.into(), bsid.into()));
    }
    // The same in every turn of the topic, also in one that may not dispatch (the server refuses it): the tool server
    // stays as it is from turn to turn.
    if let Some(url) = chat_turns::url() {
        mcp_env.push((mcp_binding::ENV_NONCE.into(), chat_turns::nonce_of(session_id)));
        mcp_env.push((mcp_binding::ENV_URL.into(), url));
    }
    let mcp_servers = vec![AcpMcpServer {
        command: providers::mcp_binary_path().to_string_lossy().into_owned(),
        args: mcp_args,
        env: mcp_env,
    }];
    let additional_dirs: Vec<PathBuf> = access.read_dirs.iter().skip(1).cloned().collect();
    let acp_images: Vec<AcpImage> = images
        .files
        .iter()
        .map(|f| AcpImage { path: f.path.clone(), mime: f.mime.clone() })
        .collect();
    let resume_session_id = channels
        .session_resume
        .as_ref()
        .and_then(|opt| opt.as_deref())
        .and_then(|s| trim_opt(Some(s)))
        .map(str::to_string);
    let timeout = (cfg.timeout_seconds > 0).then(|| Duration::from_secs(cfg.timeout_seconds));
    let req = AcpTurnRequest {
        profile: Profile::Standard,
        cwd: root.to_path_buf(),
        additional_dirs,
        mcp_servers,
        resume_session_id,
        model: trim_opt(Some(&cfg.model)).map(str::to_string),
        effort: trim_opt(Some(&cfg.effort)).map(str::to_string),
        prompt: prompt.to_string(),
        images: acp_images,
        cancel,
        timeout,
        raw_log_path: None,
    };
    let started = Instant::now();
    let mut sink = ChatAcpSink { loc: runtime::locale(root), on_event };
    let acp_out = execute_turn(root, &binary, &req, &mut sink);
    if let Some(slot) = &wt_slot {
        let _ = fs::remove_dir(slot);
    }
    let duration_seconds = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let run = |conversation_id: String, resolved_model: String, usage: TokenUsage| providers::CliRunResult {
        ok: false,
        exit_code: 1,
        duration_seconds,
        resolved_model,
        conversation_id,
        num_turns: None,
        cost_usd: None,
        usage,
        context_usage: None,
        summary: String::new(),
        full_text: String::new(),
        error: None,
        error_code: None,
        command_preview: format!("{} acp (persistent)", binary.display()),
        cancelled: false,
        engine: "local_cli",
    };
    let res = match acp_out {
        Ok(res) => res,
        Err(AcpError::Unavailable(reason)) => {
            events::eprint("warn", &format!("agy acp unavailable for chat, falling back to stream-json: {}", events::redact(&reason, 200)));
            return None;
        }
        Err(AcpError::Turn { message, session_id }) => {
            let sid = trim_opt(Some(&session_id))
                .map(str::to_string)
                .or(req.resume_session_id)
                .unwrap_or_default();
            let mut out = run(sid, cfg.model.clone(), TokenUsage::default());
            out.error = Some(events::redact(&message, 240));
            out.cancelled = cancel.is_some_and(|c| c());
            return Some(Ok(out));
        }
    };
    (sink.on_event)(providers::ChatStreamEvent::BlockEnd);
    let mut out = run(res.session_id, res.resolved_model.unwrap_or_else(|| cfg.model.clone()), res.usage);
    out.num_turns = Some(1);
    out.context_usage = res.context_usage;
    let text = util::redact_secrets(&res.full_text);
    if res.timed_out {
        out.exit_code = 124;
        out.error = Some("单轮对话执行已达超时上限，已产生的上下文已保留，可直接继续发送消息接着处理。".into());
    } else if text.trim().is_empty() && !res.cancelled {
        out.exit_code = 0;
        out.error = Some("Antigravity 未生成回复。后台工具可能被权限拒绝或执行已中断；请检查聊天权限设置，或切换引擎重试。".into());
        out.error_code = Some("permission_denied".into());
    } else {
        out.ok = !res.cancelled;
        out.cancelled = res.cancelled;
        out.exit_code = if res.cancelled { runtime::CANCELLED_EXIT_CODE } else { 0 };
        out.summary = events::redact(&text, 280);
        out.full_text = text;
    }
    Some(Ok(out))
}
