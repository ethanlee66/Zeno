//! Turns answered by a local CLI or a task runner.
use super::{
    ChatToolRecord, EnginePref, HISTORY_MAX_CHARS, HISTORY_MSG_MAX_CHARS, RETRIEVAL_MAX_CHARS,
    engine_pref::{chat_cli_config, external_effort_options}, history::{history_window_indexed, main_context_block},
    records::{NativeHandle, RULES_REV}, retrieval::retrieval_block_capped, rewind, runs::{DeliveredSteer, SteerMode, steer_engine_text},
    system_context::cli_permission_rules, tools::{audit_snapshot_diff, record_chat_usage, todo_snapshot},
    turn::{
        TraceState, TurnCtx, TurnError, TurnState, deliver_steer, engine_owner_text,
        take_waiting_steers, upsert_tool_event, window_documents,
    },
    valid_session_id,
};
use crate::{
    brain::{self, providers}, chat_attachments::{self, StoredAttachment}, chat_permissions, dispatch::turns,
    events::redact, i18n::Locale, prompts, runners::ModelCatalog, util,
};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}, sync::Arc};

pub(super) const HISTORY_MIN_CHARS: usize = 2000;
const CONTEXT_BUDGET_CHARS: usize = 24_000;

#[derive(Default)]
pub(super) struct CliDeltaGate { pending: String, pub(super) emitted: bool, since_break: bool, pub(super) streamed: String }

impl CliDeltaGate {
    pub(super) fn push(&mut self, chunk: &str) -> String {
        self.pending.push_str(chunk);
        let mut out = String::new();
        while let Some(pos) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=pos).collect();
            out.push_str(&util::redact_secret_patterns(&line[..line.len() - 1]));
            out.push('\n');
        }
        if let Some(cut) = cli_delta_soft_flush_point(&self.pending) {
            let piece: String = self.pending.drain(..cut).collect();
            out.push_str(&util::redact_secret_patterns(&piece));
        }
        self.record(out)
    }
    fn message_break(&mut self) -> String {
        if !self.since_break && self.pending.is_empty() { return String::new(); }
        let sep = if self.pending.is_empty() && self.streamed.ends_with('\n') { "\n" } else { "\n\n" };
        let out = self.push(sep);
        self.since_break = false;
        out
    }
    /// Everything still held back: a content block or the whole reply is over.
    pub(super) fn finish(&mut self) -> String {
        let rest = std::mem::take(&mut self.pending);
        self.record(util::redact_secret_patterns(&rest))
    }
    fn record(&mut self, out: String) -> String {
        if !out.is_empty() { self.emitted = true; self.since_break = true; self.streamed.push_str(&out); }
        out
    }
}

fn cli_delta_soft_flush_point(pending: &str) -> Option<usize> {
    if pending.chars().count() <= 32 || pending.trim_start().starts_with('`') { return None; }
    let after_ws = pending.char_indices().rfind(|(_, c)| c.is_whitespace()).map(|(i, c)| i + c.len_utf8());
    let ws = after_ws.unwrap_or(0);
    let mut after_wide = None;
    for (i, c) in pending[ws..].char_indices() {
        if matches!(c, '=' | ':' | '/') { break; }
        if !c.is_ascii() { after_wide = Some(ws + i + c.len_utf8()); }
    }
    let cut = after_wide.or(after_ws).filter(|cut| *cut > 0)?;
    (!util::is_match(r"(?i)(bearer|token|basic|key|secret|sig|signature|password|passwd|auth)\W*$", &pending[..cut])).then_some(cut)
}

pub(super) fn cli_turn_prompt(loc: Locale, system: &str, retrieval: &str, permission_rules: &str, history_text: &str, owner_text: &str) -> String {
    prompts::render("chat_cli_turn", loc, &[
        ("system", system), ("retrieval", &if retrieval.is_empty() { String::new() } else { format!("\n\n{retrieval}") }),
        ("permission_rules", permission_rules), ("history", if history_text.is_empty() { prompts::text(loc, "chat.new_conversation") } else { history_text }),
        ("owner", owner_text),
    ])
}

fn cli_resumed_turn_prompt(main_events: &str, retrieval: &str, permission_rules: &str, owner_text: &str) -> String {
    let mut parts = Vec::new();
    if !main_events.trim().is_empty() { parts.push(main_events.trim().to_string()); }
    if !retrieval.trim().is_empty() { parts.push(retrieval.trim().to_string()); }
    if !permission_rules.trim().is_empty() { parts.push(permission_rules.trim().to_string()); }
    parts.push(owner_text.to_string());
    parts.join("\n\n")
}

#[allow(clippy::too_many_arguments)]
fn run_task_runner_chat(
    root: &Path,
    ctx: &TurnCtx,
    run_cfg: &brain::BrainConfig,
    local_pref: &EnginePref,
    resume_id: Option<&str>,
    full_prompt: &str,
    resumed_prompt: Option<&str>,
    staged_dir: Option<&Path>,
    spawn: Option<&turns::TurnGuard>,
    st: &mut TurnState,
    emit: &mut dyn FnMut(&str, Value),
) -> std::result::Result<(), TurnError> {
    let stop = || ctx.run_cancel.is_cancelled();
    let provider = local_pref.provider.as_str();
    let title = if ctx.session.title.trim().is_empty() {
        format!("问 Zeno ({})", ctx.session_id)
    } else {
        ctx.session.title.clone()
    };

    let native_ctx = local_pref.native_context(run_cfg.chat_permission_mode);

    if provider.starts_with("external:") {
        let runner = crate::runners::registry::get_by_id(root, provider)
            .ok_or_else(|| TurnError::msg(format!("外部执行器未注册或不可用：{provider}")))?;
        let mut gate = CliDeltaGate::default();
        let mut active_sid = resume_id.map(str::to_string);
        let mut baseline_msg_count = 0usize;
        let mut baseline_last_asst = String::new();
        if let Some(ref sid) = active_sid {
            if let Ok(prev_snap) = runner.poll_status(root, sid, 50, 5.0) {
                baseline_msg_count = prev_snap.messages.len();
                if let Some(prev_asst) = prev_snap.messages.iter().rfind(|m| m.role == "assistant") {
                    baseline_last_asst = prev_asst.text.clone();
                }
            }
            let prompt_to_send = resumed_prompt.unwrap_or(full_prompt);
            if runner.send_followup(root, sid, prompt_to_send).is_err() {
                active_sid = None;
                baseline_msg_count = 0;
                baseline_last_asst.clear();
            }
        }
        if active_sid.is_none() {
            let cat = if local_pref.effort.is_empty() { ModelCatalog::default() } else { runner.list_models(root) };
            let ext_ws = crate::runners::managed_cli::chat_workspace_dir(root, &ctx.session_id);
            let _ = fs::create_dir_all(&ext_ws);
            let req = crate::runners::StartSessionRequest {
                workspace_path: ext_ws.to_string_lossy().into_owned(),
                title,
                prompt: full_prompt.to_string(),
                workspace_kind: crate::task_session::SESSION_DIR.into(),
                design_only: run_cfg.chat_permission_mode == brain::ChatPermissionMode::Review,
                use_worktree: false,
                domain: Some(ctx.domain.clone()),
                todo_id: ctx.effective_todo_id.clone(),
                provider: (!local_pref.instance.is_empty()).then(|| local_pref.instance.clone()),
                model: (!local_pref.model.trim().is_empty()).then(|| local_pref.model.clone()),
                model_options: external_effort_options(&cat, local_pref),
                ..Default::default()
            };
            let started = runner.start_session(root, &req).map_err(TurnError::msg)?;
            active_sid = Some(started.session_id);
        }
        let sid = active_sid.unwrap();
        let mut last_reply = String::new();
        let mut saw_new_turn_asst = baseline_msg_count == 0 && baseline_last_asst.is_empty();
        let deadline = (run_cfg.timeout_seconds > 0)
            .then(|| std::time::Instant::now() + std::time::Duration::from_secs(run_cfg.timeout_seconds));
        loop {
            if stop() {
                let _ = runner.stop_session(root, &sid);
                st.cancelled = true;
                break;
            }
            if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
                let _ = runner.stop_session(root, &sid);
                st.error = Some(format!("本轮执行超过 {} 分钟上限，已被中断", (run_cfg.timeout_seconds / 60).max(1)));
                break;
            }
            match runner.poll_status(root, &sid, 50, 10.0) {
                Ok(snap) => {
                    if let Some(asst) = snap.messages.iter().rfind(|m| m.role == "assistant") {
                        if !saw_new_turn_asst
                            && (snap.messages.len() > baseline_msg_count || asst.text != baseline_last_asst)
                        {
                            saw_new_turn_asst = true;
                        }
                        if saw_new_turn_asst && asst.text != last_reply {
                            if asst.text.len() > last_reply.len() && asst.text.starts_with(&last_reply) {
                                let chunk = &asst.text[last_reply.len()..];
                                let delta = gate.push(chunk);
                                if !delta.is_empty() { emit("delta", json!({"text": delta})); }
                            }
                            last_reply = asst.text.clone();
                        }
                    }
                    if snap.state.is_terminal() {
                        if snap.state == crate::runners::SessionState::Failed {
                            st.error = Some(redact(&snap.error.unwrap_or_else(|| "外部执行器执行失败".into()), 220));
                        } else if snap.state == crate::runners::SessionState::Cancelled {
                            st.cancelled = true;
                        }
                        break;
                    }
                }
                Err(e) => {
                    st.error = Some(redact(&e, 220));
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(180));
        }
        let tail = gate.finish();
        if !tail.is_empty() { emit("delta", json!({"text": tail})); }
        st.native_handle = Some(NativeHandle {
            provider: provider.to_string(),
            session_id: sid,
            context: Some(native_ctx),
        });
        if st.error.is_none() && !st.cancelled {
            st.final_text = providers::redact_secrets(&last_reply).trim().into();
            if !st.final_text.is_empty() && !gate.emitted { emit("delta", json!({"text": st.final_text})); }
            st.handled = true;
        } else {
            st.final_text = gate.streamed;
        }
        return Ok(());
    }

    let spawn_pair = spawn.and_then(|g| turns::url().map(|url| (g.nonce.clone(), url)));
    let spawn_ref = spawn_pair.as_ref().map(|(n, u)| (n.as_str(), u.as_str()));
    let mut gate = CliDeltaGate::default();
    let run_once = |rid: Option<&str>, prompt_str: &str, gate: &mut CliDeltaGate, tools: &mut Vec<ChatToolRecord>, trace: &mut TraceState, saw_retry: &mut bool, emit: &mut dyn FnMut(&str, Value)| {
        crate::runners::managed_cli::execute_chat_runner_turn(
            root,
            &ctx.session_id,
            provider,
            &ctx.domain,
            ctx.effective_todo_id.as_deref(),
            &title,
            &local_pref.model,
            &local_pref.effort,
            run_cfg.chat_permission_mode,
            rid,
            staged_dir,
            spawn_ref,
            prompt_str,
            &stop,
            &mut |ev| {
                let ev_at = (!ev.ts.is_empty()).then(|| ev.ts.clone());
                let delta = match ev.kind.as_str() {
                    "text" => {
                        trace.flush_open_thought(emit, true);
                        gate.push(ev.text.as_deref().unwrap_or(""))
                    }
                    "thinking" => {
                        if let Some(txt) = ev.text.as_deref().filter(|t| !t.trim().is_empty()) {
                            trace.push_thinking(txt, emit);
                            trace.flush_open_thought(emit, true);
                        }
                        String::new()
                    }
                    "retry" => {
                        *saw_retry = true;
                        if let Some(txt) = ev.summary.as_deref().or(ev.text.as_deref()).map(str::trim).filter(|t| !t.is_empty()) {
                            trace.flush_open_thought(emit, true);
                            trace.push_thinking(txt, emit);
                            trace.flush_open_thought(emit, true);
                        }
                        String::new()
                    }
                    "tool_start" => {
                        let id = ev.step_id.clone().unwrap_or_else(|| format!("step-{}", ev.seq));
                        let name = ev.name.clone().unwrap_or_else(|| "tool".into());
                        ctx.note_steer_tool(&name);
                        upsert_tool_event(tools, trace, emit, id, name, None, ev.arguments.clone().unwrap_or_else(|| json!({})), ev_at, None);
                        gate.finish()
                    }
                    "tool_done" => {
                        let id = ev.step_id.clone().unwrap_or_else(|| format!("step-{}", ev.seq));
                        let name = ev.name.clone().unwrap_or_else(|| "tool".into());
                        upsert_tool_event(
                            tools,
                            trace,
                            emit,
                            id,
                            name,
                            Some((ev.ok.unwrap_or(true), ev.summary.clone().unwrap_or_default())),
                            ev.arguments.clone().unwrap_or_else(|| json!({})),
                            ev_at,
                            ev.duration_ms,
                        );
                        String::new()
                    }
                    _ => String::new(),
                };
                if !delta.is_empty() { emit("delta", json!({"text": delta})); }
            },
        )
    };

    let mut out = if let (Some(rid), Some(rp)) = (resume_id, resumed_prompt) {
        let mut saw_retry = false;
        let first = run_once(Some(rid), rp, &mut gate, &mut st.tools_used, &mut st.trace, &mut saw_retry, emit);
        let fallback_fresh = !saw_retry
            && matches!(
                &first,
                Ok(o) if !o.ok
                    && !o.cancelled
                    && !gate.emitted
                    && st.tools_used.is_empty()
                    && !o.error.as_deref().is_some_and(crate::runners::transport_retry::is_retryable_transport_error)
            );
        if fallback_fresh {
            st.trace.reset();
            let mut unused_retry = false;
            run_once(None, full_prompt, &mut gate, &mut st.tools_used, &mut st.trace, &mut unused_retry, emit)
        } else {
            first
        }
    } else {
        let mut unused_retry = false;
        run_once(None, full_prompt, &mut gate, &mut st.tools_used, &mut st.trace, &mut unused_retry, emit)
    };
    st.trace.flush_open_thought(emit, true);
    let tail = gate.finish();
    if !tail.is_empty() { emit("delta", json!({"text": tail})); }

    let dur = (ctx.started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let ok_for_usage = out.as_ref().is_ok_and(|o| o.ok && !o.cancelled);
    let turn_usage = out.as_ref().map(|o| o.usage.clone()).unwrap_or_default();
    st.usage_total.add(&turn_usage);
    if let Ok(ref res) = out
        && let Some(rm) = res.resolved_model.as_deref().filter(|m| !m.trim().is_empty())
    {
        st.model_used = rm.to_string();
    }
    record_chat_usage(root, &ctx.domain, &ctx.session_id, "local_cli", provider, &st.model_used, ok_for_usage, Some(dur), &turn_usage);

    match &mut out {
        Ok(res) if res.cancelled || stop() => {
            st.cancelled = true;
            if let Some(nsid) = res.native_session_id.take().filter(|s| !s.trim().is_empty()) {
                st.native_handle = Some(NativeHandle {
                    provider: provider.to_string(),
                    session_id: nsid,
                    context: Some(native_ctx),
                });
            }
            st.final_text = if let Some(txt) = res.assistant_text.as_deref().filter(|t| !t.trim().is_empty() && !gate.emitted) {
                providers::redact_secrets(txt).trim().into()
            } else {
                gate.streamed
            };
        }
        Ok(res) if res.ok => {
            if let Some(nsid) = res.native_session_id.take().filter(|s| !s.trim().is_empty()) {
                st.native_handle = Some(NativeHandle {
                    provider: provider.to_string(),
                    session_id: nsid,
                    context: Some(native_ctx),
                });
            }
            let raw_text = res.assistant_text.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(&gate.streamed);
            st.final_text = providers::redact_secrets(raw_text).trim().into();
            if !st.final_text.is_empty() && !gate.emitted { emit("delta", json!({"text": st.final_text})); }
            st.handled = true;
        }
        Ok(res) => {
            let err = res.error.clone().unwrap_or_else(|| format!("{provider} 执行失败"));
            (st.error, st.final_text) = (Some(redact(&err, 220)), gate.streamed);
        }
        Err(e) => {
            (st.error, st.final_text) = (Some(redact(e, 220)), gate.streamed);
        }
    }
    Ok(())
}

pub(super) fn run_local_cli(root: &Path, ctx: &TurnCtx, sink: Option<Arc<dyn chat_permissions::ChatEventSink>>, spawn: Option<&turns::TurnGuard>, st: &mut TurnState, emit: &mut dyn FnMut(&str, Value)) -> std::result::Result<(), TurnError> {
    let stop = || ctx.run_cancel.is_cancelled();
    let local_pref = &ctx.pref;
    let mut run_cfg = chat_cli_config(&ctx.cfg, local_pref);
    if ctx.is_external_channel {
        run_cfg.chat_permission_mode = brain::ChatPermissionMode::Review;
        run_cfg.timeout_seconds = providers::EXTERNAL_CHAT_TIMEOUT_SECONDS;
    }
    let can_dispatch = spawn.is_some() && turns::url().is_some();
    let permission_rules = &format!("{}\n{}",
        cli_permission_rules(ctx.loc, &run_cfg, sink.as_ref().and_then(|s| s.permission_url()).is_some()),
        prompts::text(ctx.loc, if can_dispatch { "chat.dispatch.on" } else { "chat.dispatch.off" }));
    st.engine_used = "local_cli".into();
    st.model_used = if local_pref.provider.starts_with("external:") {
        if local_pref.model.is_empty() { local_pref.provider.clone() } else { format!("{} ({})", local_pref.provider, local_pref.model) }
    } else {
        brain::runner_label(&run_cfg)
    };
    st.announced = true;
    emit("meta", json!({"session_id": ctx.session_id, "domain": ctx.domain, "engine": "local_cli", "model": st.model_used, "engine_pref": local_pref, "engine_notice": ctx.engine_notice, "chat_permission_mode": run_cfg.chat_permission_mode, "persona": ctx.persona_json}));

    // An external runner's follow-up keeps the session's model, so any other choice needs a fresh native session.
    let external = local_pref.provider.starts_with("external:");
    let resume_ctx_compatible = ctx.session.native_resume_ctx.as_ref().is_some_and(|nc| {
        if external { return *nc == local_pref.native_context(run_cfg.chat_permission_mode); }
        nc.rules == RULES_REV && nc.permission_mode == run_cfg.chat_permission_mode
            && (nc.model.trim().is_empty() || !local_pref.model.trim().is_empty())
            && (nc.effort.trim().is_empty() || !local_pref.effort.trim().is_empty())
    });
    let resume_id = (!ctx.is_external_channel
        && !ctx.scoped_history
        && !ctx.convo_messages.is_empty()
        && ctx.session.native_provider.as_deref() == Some(local_pref.provider.as_str())
        && resume_ctx_compatible)
    .then(|| ctx.session.native_session_id.clone())
    .flatten()
    .filter(|s| !s.trim().is_empty());

    let remaining = CONTEXT_BUDGET_CHARS.saturating_sub(ctx.system.chars().count());
    let (records, chars, per_message) = if ctx.rewound { (rewind::HISTORY_RECORDS, rewind::HISTORY_CHARS, rewind::HISTORY_MSG_CHARS) }
        else { (8, (remaining * 2 / 3).clamp(HISTORY_MIN_CHARS, HISTORY_MAX_CHARS), HISTORY_MSG_MAX_CHARS) };
    let window = history_window_indexed(ctx.loc, &ctx.convo_messages, records, chars, per_message);
    let earlier_docs = if resume_id.is_some() { vec![] } else { window_documents(root, ctx, &window) };
    let history_text = window.into_iter().map(|(_, r, c)| format!("{r}: {c}")).collect::<Vec<_>>().join("\n\n");
    let retrieval = if ctx.followup.is_some() { String::new() } else { retrieval_block_capped(root, &ctx.domain, &ctx.user_msg, remaining.saturating_sub(history_text.chars().count()).clamp(1500, RETRIEVAL_MAX_CHARS)) };
    // This turn's attachments plus (when not natively resuming) the window's earlier documents, copied into a private per-run dir.
    let to_stage: Vec<StoredAttachment> = ctx.attachments.iter().chain(&earlier_docs).cloned().collect();
    let staged = chat_attachments::stage(&to_stage, &ctx.session_id).map_err(TurnError::msg)?;
    let staged_files = staged.as_ref().map_or(&[][..], |st| st.files.as_slice());
    let attachment_lines: Vec<String> = staged_files.iter().enumerate().map(|(i, f)| {
        if f.meta.is_file() { chat_attachments::file_prompt_line(f, i >= ctx.attachments.len()) } else { chat_attachments::prompt_line(&f.meta.name, &f.path) }
    }).collect();
    let images = providers::ChatImages {
        dir: staged.as_ref().map(|st| st.dir.clone()),
        files: staged_files.iter().filter(|f| !f.meta.is_file()).map(|f| providers::ChatImageFile { path: f.path.clone(), mime: f.meta.mime.clone() }).collect(),
    };
    // Steers sent before the CLI started go into its prompt; later ones reach claude on its live stdin.
    let pipe = (run_cfg.provider == "claude").then(|| Arc::new(providers::ClaudeSteerPipe::default()));
    let early = take_waiting_steers(ctx, st, emit);
    ctx.steer().mode = pipe.clone().map_or(SteerMode::Unsupported, SteerMode::Claude);
    let mut owner_text = engine_owner_text(ctx, &attachment_lines);
    for (id, text) in early {
        owner_text.push_str(&format!("\n\n{}", steer_engine_text(ctx.loc, &text)));
        deliver_steer(&mut st.steers, emit, id, text, "");
    }
    let full_prompt = cli_turn_prompt(ctx.loc, &ctx.system, &retrieval, permission_rules, &history_text, &owner_text);
    let resumed_prompt = resume_id.as_ref().map(|_| {
        let recent_events = main_context_block(ctx.loc, &ctx.session, None);
        cli_resumed_turn_prompt(&recent_events, &retrieval, permission_rules, &owner_text)
    });

    if !providers::STREAMING_CHAT_PROVIDERS.contains(&run_cfg.provider.as_str()) {
        let res = run_task_runner_chat(
            root, ctx, &run_cfg, local_pref, resume_id.as_deref(),
            &full_prompt, resumed_prompt.as_deref(), staged.as_ref().map(|s| s.dir.as_path()),
            spawn, st, emit,
        );
        drop(staged);
        res?;
        for tc in st.tools_used.iter_mut().filter(|t| t.status == "running") {
            let (status, fallback) = if st.cancelled { ("pending", "已中止") } else if st.handled { ("complete", "已完成") }
                else if st.error.is_some() { ("interrupted", "中断时仍在执行，结果未知") } else { ("error", "执行中断") };
            tc.status = status.into();
            if tc.summary.is_empty() { tc.summary = fallback.into(); }
        }
        st.drafts_created = crate::outbox::created_since(root, &ctx.now_iso);
        for draft in &st.drafts_created { emit("draft", json!(draft)); }
        return Ok(());
    }

    let prompt = resumed_prompt.as_deref().unwrap_or(&full_prompt);
    let extra_read_dirs: Vec<PathBuf> = ctx.followup.as_ref().map(|f| f.extra_read_dirs.clone()).unwrap_or_default();
    let (before, access) = (
        (run_cfg.provider == "agy").then(|| todo_snapshot(root)),
        providers::chat_turn_access_with_extra(root, &ctx.domain, &images, &extra_read_dirs).map_err(TurnError::msg)?,
    );
    let run_guard = (run_cfg.chat_permission_mode == brain::ChatPermissionMode::Review && run_cfg.provider == "claude").then(|| {
        chat_permissions::broker().register_run_with_cancel(&ctx.session_id, sink.clone(), &access.read_dirs, &access.secrets, Some(ctx.run_cancel.flags.cancel.clone())).announce_in(root, &ctx.domain)
    });
    let bind_session_id = (!ctx.is_external_channel && valid_session_id(&ctx.session_id))
        .then(|| format!("chat-{}", ctx.session_id));
    let mut channels = providers::ChatChannels {
        permission: run_guard.as_ref().and_then(|g| sink.as_ref().and_then(|s| s.permission_url()).map(|url| providers::ChatPermissionChannel { nonce: g.nonce.clone(), url })),
        dispatch: spawn.and_then(|g| turns::url().map(|url| providers::ChatDispatchChannel { nonce: g.nonce.clone(), url })),
        extra_read_dirs,
        bind_session_id,
        session_resume: (!ctx.is_external_channel).then(|| resume_id.clone()),
    };
    let mut gate = CliDeltaGate::default();
    let stream_cb = |gate: &mut CliDeltaGate, tools: &mut Vec<ChatToolRecord>, trace: &mut TraceState, steers: &mut Vec<DeliveredSteer>, emit: &mut dyn FnMut(&str, Value), ev: providers::ChatStreamEvent| {
        let delta = match ev {
            providers::ChatStreamEvent::TextDelta(t) => {
                trace.flush_open_thought(emit, true);
                gate.push(&t)
            }
            providers::ChatStreamEvent::ThinkingDelta(t) => {
                trace.push_thinking(&t, emit);
                String::new()
            }
            providers::ChatStreamEvent::MessageBreak => {
                trace.flush_open_thought(emit, true);
                gate.message_break()
            }
            providers::ChatStreamEvent::BlockEnd => {
                trace.flush_open_thought(emit, true);
                gate.finish()
            }
            providers::ChatStreamEvent::ToolStart { id, name, arguments } => {
                ctx.note_steer_tool(&name);
                upsert_tool_event(tools, trace, emit, id, name, None, arguments, None, None);
                String::new()
            }
            providers::ChatStreamEvent::SteerAck(id) => {
                trace.flush_open_thought(emit, true);
                let text = ctx.steer().accepted.get(&id).cloned();
                if let Some(text) = text.filter(|_| !steers.iter().any(|d| d.id == id)) {
                    let flushed = gate.finish();
                    if !flushed.is_empty() { emit("delta", json!({"text": flushed})); }
                    deliver_steer(steers, emit, id, text, &gate.streamed);
                }
                String::new()
            }
            providers::ChatStreamEvent::ToolDone { id, name, ok, summary, arguments } => {
                upsert_tool_event(tools, trace, emit, id, name, Some((ok, summary)), arguments, None, None);
                String::new()
            }
        };
        if !delta.is_empty() { emit("delta", json!({"text": delta})); }
    };
    let mut run = (!stop()).then(|| {
        providers::execute_chat_streaming(root, &run_cfg, prompt, &images, &ctx.session_id, &ctx.domain, &channels, Some(&stop), pipe.clone(), &mut |ev| {
            stream_cb(&mut gate, &mut st.tools_used, &mut st.trace, &mut st.steers, emit, ev);
        })
    });
    if resume_id.is_some()
        && matches!(&run, Some(Ok(r)) if !r.ok && !r.cancelled && !gate.emitted && st.tools_used.is_empty())
        && !stop()
    {
        st.trace.reset();
        channels.session_resume = Some(None);
        let retry_pipe = (run_cfg.provider == "claude").then(|| Arc::new(providers::ClaudeSteerPipe::default()));
        ctx.steer().mode = retry_pipe.clone().map_or(SteerMode::Unsupported, SteerMode::Claude);
        run = Some(providers::execute_chat_streaming(root, &run_cfg, &full_prompt, &images, &ctx.session_id, &ctx.domain, &channels, Some(&stop), retry_pipe, &mut |ev| {
            stream_cb(&mut gate, &mut st.tools_used, &mut st.trace, &mut st.steers, emit, ev);
        }));
    }
    let tail = gate.finish();
    if !tail.is_empty() { emit("delta", json!({"text": tail})); }
    drop(run_guard);
    drop(staged);
    if let Some(Ok(res)) = &run {
        st.usage_total.add(&res.usage);
        let model = if res.resolved_model.is_empty() { brain::runner_label(&run_cfg) } else { res.resolved_model.clone() };
        record_chat_usage(root, &ctx.domain, &ctx.session_id, "local_cli", &run_cfg.provider, &model, res.ok, Some(res.duration_seconds), &res.usage);
        if !res.conversation_id.trim().is_empty() {
            st.native_handle = Some(NativeHandle {
                provider: run_cfg.provider.clone(),
                session_id: res.conversation_id.trim().to_string(),
                context: Some(local_pref.native_context(run_cfg.chat_permission_mode)),
            });
        }
    }
    if let Some(before) = before { audit_snapshot_diff(root, &ctx.session_id, &before, &todo_snapshot(root)); }
    match run {
        None => st.cancelled = true,
        Some(Ok(res)) if res.cancelled => {
            st.cancelled = true;
            st.final_text = if res.ok && st.steers.is_empty() { providers::redact_secrets(&res.full_text).trim().into() } else { gate.streamed.clone() };
        }
        Some(Ok(res)) if res.ok => {
            let text = providers::redact_secrets(if !res.full_text.trim().is_empty() { &res.full_text } else { &res.summary });
            st.cancelled |= stop();
            // With steers the reply is what the owner watched stream (steer offsets point into it); the `result` text
            // would drop the narration before tool calls and misplace the markers.
            st.final_text = if st.steers.is_empty() || !gate.emitted { text.trim().into() } else { gate.streamed.clone() };
            if !res.resolved_model.is_empty() { st.model_used = res.resolved_model; }
            if !st.final_text.is_empty() && !gate.emitted { emit("delta", json!({"text": st.final_text})); }
            st.handled = !st.cancelled;
        }
        // Failed / timed-out runs still flow into finalize_turn so the turn (partial text + tool trail) is persisted.
        Some(Ok(res)) => {
            let (err, code) = if res.exit_code == 124 && run_cfg.timeout_seconds > 0 {
                (format!("本轮执行超过 {} 分钟上限，已被中断", (run_cfg.timeout_seconds / 60).max(1)), Some("timeout".into()))
            } else {
                (res.error.unwrap_or_else(|| format!("CLI exited with {}", res.exit_code)), res.error_code)
            };
            (st.error, st.error_code, st.final_text) = (Some(redact(&err, 220)), code, gate.streamed.clone());
        }
        Some(Err(e)) => (st.error, st.final_text) = (Some(redact(&e, 220)), gate.streamed.clone()),
    }
    for tc in st.tools_used.iter_mut().filter(|t| t.status == "running") {
        let (status, fallback) = if st.cancelled { ("pending", "已中止") } else if st.handled { ("complete", "已完成") }
            else if st.error.is_some() { ("interrupted", "中断时仍在执行，结果未知") } else { ("error", "执行中断") };
        tc.status = status.into();
        if tc.summary.is_empty() { tc.summary = fallback.into(); }
    }
    st.drafts_created = crate::outbox::created_since(root, &ctx.now_iso);
    for draft in &st.drafts_created { emit("draft", json!(draft)); }
    Ok(())
}
