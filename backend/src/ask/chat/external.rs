//! Turns answered by an external runner plugin (`zeno-runner-v1`): its session goes on or a new one starts, and polling
//! it gives the reply.
use super::{
    cli::{CliDeltaGate, session_title},
    engine_pref::external_effort_options,
    turn::{TurnCtx, TurnError, TurnState, upsert_tool_event},
};
use crate::{
    base::{events::redact, prompts, util},
    data::records::{chat::{ChatPermissionMode, NativeHandle}, runner::{SessionMessage, SessionState}},
    engines::{brain::BrainConfig, runners::{self, ModelCatalog, TaskRunner}},
};
use serde_json::{Value, json};
use std::{fs, path::Path, time::{Duration, Instant}};

/// Every status poll starts the plugin's program, so a long turn is asked less and less often.
const POLL_FIRST: Duration = Duration::from_millis(300);
const POLL_MAX: Duration = Duration::from_secs(3);
/// The step shown while the session waits for the owner; the console and the phone know it by this name.
const WAITING_STEP: &str = "waiting_for_owner";

type Emit<'a> = &'a mut dyn FnMut(&str, Value);

/// Waits before the next poll; returns early once `done` (checked at least every 100 ms).
fn wait_for_poll(wait: Duration, done: impl Fn() -> bool) {
    let until = Instant::now() + wait;
    while !done() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() { break; }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

/// Tells this turn's reply from what the session said before it.
#[derive(Default)]
struct TurnReply {
    earlier_count: usize,
    earlier_reply: String,
    begun: bool,
    text: String,
}

impl TurnReply {
    /// `earlier`: the session's messages before this turn; none for a new session.
    fn after(earlier: &[SessionMessage]) -> Self {
        let last = earlier.iter().rfind(|m| m.role == "assistant");
        Self {
            earlier_count: earlier.len(),
            earlier_reply: last.map(|m| m.text.clone()).unwrap_or_default(),
            begun: earlier.is_empty(),
            text: String::new(),
        }
    }

    /// Takes in the session's messages and returns the text that was added to this turn's reply.
    fn read<'a>(&mut self, messages: &'a [SessionMessage]) -> &'a str {
        let Some(at) = messages.iter().rposition(|m| m.role == "assistant") else { return "" };
        let reply = messages[at].text.as_str();
        // A reply the owner's new message still follows belongs to an earlier turn.
        self.begun |= !messages[at..].iter().any(|m| m.role == "user")
            && (messages.len() > self.earlier_count || reply != self.earlier_reply);
        if !self.begun { return ""; }
        let added = reply.strip_prefix(self.text.as_str()).unwrap_or("");
        self.text = reply.into();
        added
    }

    fn arrived(&self) -> bool { self.begun && !self.text.is_empty() }
}

/// The step in the process trail while the session waits for the owner; every wait of a turn is one of its own.
#[derive(Default)]
struct WaitingStep { count: u32, open: bool }

impl WaitingStep {
    fn set(&mut self, waiting: bool, link: Option<&str>, st: &mut TurnState, emit: Emit) {
        if waiting == self.open { return; }
        self.open = waiting;
        if waiting { self.count += 1; }
        let args = link.filter(|l| l.starts_with("https://") || l.starts_with("http://")).map_or_else(|| json!({}), |l| json!({"url": l}));
        upsert_tool_event(
            &mut st.tools_used, &mut st.trace, emit, format!("{WAITING_STEP}-{}", self.count), WAITING_STEP.into(),
            (!waiting).then(|| (true, String::new())), args, None, None,
        );
    }
}

/// What went wrong when a turn was cut short; `None`: the owner stopped it and the plugin did stop.
fn early_end_error(timed_out: Option<String>, stopped: Result<Value, String>) -> Option<String> {
    let still_running = stopped.err().map(|e| redact(&e, 160));
    let notes: Vec<String> = timed_out.into_iter().chain(still_running).collect();
    (!notes.is_empty()).then(|| notes.join("。"))
}

struct ExternalTurn<'a> {
    root: &'a Path,
    ctx: &'a TurnCtx,
    cfg: &'a BrainConfig,
    runner: Box<dyn TaskRunner>,
}

/// `resume`: the plugin's session to go on with, and the shorter prompt for it.
pub(super) fn run_external_chat(
    root: &Path,
    ctx: &TurnCtx,
    cfg: &BrainConfig,
    full_prompt: &str,
    resume: Option<(&str, &str)>,
    st: &mut TurnState,
    emit: Emit,
) -> Result<(), TurnError> {
    let provider = ctx.pref.provider.as_str();
    let runner = runners::registry::get_by_id(root, provider)
        .ok_or_else(|| TurnError::msg(format!("外部执行器未注册或不可用：{provider}")))?;
    let turn = ExternalTurn { root, ctx, cfg, runner };
    turn.check_read_only()?;
    let (session_id, mut reply) = turn.resume_or_start(full_prompt, resume)?;
    let mut gate = CliDeltaGate::default();
    turn.poll(&session_id, &mut reply, &mut gate, st, emit);
    let tail = gate.finish();
    if !tail.is_empty() { emit("delta", json!({"text": tail})); }
    st.native_handle = Some(NativeHandle {
        provider: provider.to_string(),
        session_id,
        context: Some(ctx.pref.native_context(cfg.chat_permission_mode)),
    });
    if st.error.is_none() && !st.cancelled {
        st.final_text = util::redact_secrets(&reply.text).trim().into();
        if !st.final_text.is_empty() && !gate.emitted { emit("delta", json!({"text": st.final_text})); }
        st.handled = true;
    } else {
        st.final_text = gate.streamed;
    }
    Ok(())
}

impl ExternalTurn<'_> {
    fn is_review(&self) -> bool { self.cfg.chat_permission_mode == ChatPermissionMode::Review }

    /// A review-mode chat never reaches a plugin that cannot run read-only, whether its session is new or goes on.
    fn check_read_only(&self) -> Result<(), TurnError> {
        if !self.is_review() { return Ok(()); }
        let caps = self.runner.capabilities(self.root);
        if caps.supports_read_only { return Ok(()); }
        Err(TurnError::msg(prompts::tr(self.ctx.loc, "chat.no_read_only", &[("label", &caps.label)])))
    }

    /// The session that answers, and what of it came before this turn. A session that takes no follow-up is replaced.
    fn resume_or_start(&self, full_prompt: &str, resume: Option<(&str, &str)>) -> Result<(String, TurnReply), TurnError> {
        let (root, ctx, pref) = (self.root, self.ctx, &self.ctx.pref);
        if let Some((sid, prompt)) = resume {
            let earlier = self.runner.poll_status(root, sid, 50, 5.0).map(|s| s.messages).unwrap_or_default();
            if self.runner.send_followup(root, sid, prompt).is_ok() {
                return Ok((sid.into(), TurnReply::after(&earlier)));
            }
        }
        let catalog = if pref.effort.is_empty() { ModelCatalog::default() } else { self.runner.list_models(root) };
        let workspace = runners::managed_cli::chat_workspace_dir(root, &ctx.session_id);
        let _ = fs::create_dir_all(&workspace);
        let req = runners::StartSessionRequest {
            workspace_path: workspace.to_string_lossy().into_owned(),
            title: session_title(ctx),
            prompt: full_prompt.to_string(),
            workspace_kind: crate::data::records::task::SESSION_DIR.into(),
            design_only: self.is_review(),
            use_worktree: false,
            domain: Some(ctx.domain.clone()),
            todo_id: ctx.effective_todo_id.clone(),
            provider: (!pref.instance.is_empty()).then(|| pref.instance.clone()),
            model: (!pref.model.trim().is_empty()).then(|| pref.model.clone()),
            model_options: external_effort_options(&catalog, pref),
            ..Default::default()
        };
        let started = self.runner.start_session(root, &req).map_err(TurnError::msg)?;
        Ok((started.session_id, TurnReply::after(&[])))
    }

    /// Streams the reply until the session ends, the owner stops it or its time is up.
    fn poll(&self, session_id: &str, reply: &mut TurnReply, gate: &mut CliDeltaGate, st: &mut TurnState, emit: Emit) {
        let stop = || self.ctx.run_cancel.is_cancelled();
        let limit = self.cfg.timeout_seconds;
        let deadline = (limit > 0).then(|| Instant::now() + Duration::from_secs(limit));
        let over = || stop() || deadline.is_some_and(|d| Instant::now() >= d);
        let mut waiting = WaitingStep::default();
        let mut poll_wait = POLL_FIRST;
        loop {
            if over() {
                let timed_out = (!stop()).then(|| format!("本轮执行超过 {} 分钟上限，已被中断", (limit / 60).max(1)));
                st.error = early_end_error(timed_out, self.runner.stop_session(self.root, session_id));
                st.cancelled = st.error.is_none();
                break;
            }
            let snap = match self.runner.poll_status(self.root, session_id, 50, 10.0) {
                Ok(snap) => snap,
                Err(e) => {
                    st.error = Some(redact(&e, 220));
                    break;
                }
            };
            let delta = gate.push(reply.read(&snap.messages));
            if !delta.is_empty() { emit("delta", json!({"text": delta})); }
            waiting.set(snap.waiting_for_owner, snap.link.as_deref(), st, emit);
            match snap.state {
                SessionState::Failed => {
                    st.error = Some(redact(&snap.error.unwrap_or_else(|| "外部执行器执行失败".into()), 220));
                    break;
                }
                SessionState::Cancelled => {
                    st.cancelled = true;
                    break;
                }
                SessionState::Completed => break,
                // Idle before a reply: the run may not have started yet.
                SessionState::Idle if reply.arrived() => break,
                SessionState::Idle | SessionState::Running => {}
            }
            wait_for_poll(poll_wait, over);
            poll_wait = poll_wait.mul_f32(1.5).min(POLL_MAX);
        }
        waiting.set(false, None, st, emit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(rows: &[(&str, &str)]) -> Vec<SessionMessage> {
        rows.iter().map(|(role, text)| SessionMessage { role: (*role).into(), text: (*text).into(), ..Default::default() }).collect()
    }

    #[test]
    fn a_turn_cut_short_says_when_the_plugin_goes_on() {
        let end = |timed_out: Option<&str>, stopped| early_end_error(timed_out.map(String::from), stopped);
        assert_eq!(end(None, Ok(json!({"ok": true}))), None);
        assert_eq!(end(None, Err("still running".into())).as_deref(), Some("still running"));
        assert_eq!(end(Some("time is up"), Ok(json!({"ok": true}))).as_deref(), Some("time is up"));
        assert_eq!(end(Some("time is up"), Err("still running".into())).as_deref(), Some("time is up。still running"));
    }

    #[test]
    fn a_new_session_streams_only_what_was_added_to_its_reply() {
        let mut reply = TurnReply::after(&[]);
        assert_eq!((reply.read(&[]), reply.arrived()), ("", false));
        assert_eq!((reply.read(&said(&[("user", "q")])), reply.arrived()), ("", false));
        assert_eq!((reply.read(&said(&[("user", "q"), ("assistant", "one")])), reply.arrived()), ("one", true));
        let more = said(&[("user", "q"), ("assistant", "one two")]);
        assert_eq!(reply.read(&more), " two");
        assert_eq!(reply.read(&more), "");
        // A rewritten reply cannot be streamed as an addition; it still is the turn's text.
        assert_eq!((reply.read(&said(&[("user", "q"), ("assistant", "other")])), reply.text.as_str()), ("", "other"));
    }

    #[test]
    fn a_follow_up_waits_for_a_reply_of_its_own() {
        let earlier = said(&[("user", "q1"), ("assistant", "first")]);
        let mut reply = TurnReply::after(&earlier);
        assert_eq!((reply.read(&earlier), reply.arrived()), ("", false));
        // The new message is there, its answer is not: the reply before it is the earlier turn's.
        assert_eq!((reply.read(&said(&[("user", "q1"), ("assistant", "first"), ("user", "q2")])), reply.arrived()), ("", false));
        let answered = said(&[("user", "q1"), ("assistant", "first"), ("user", "q2"), ("assistant", "second")]);
        assert_eq!((reply.read(&answered), reply.arrived()), ("second", true));
    }

    #[test]
    fn a_follow_up_is_recognized_in_a_window_that_only_moves() {
        // The same words again: only the longer history tells.
        let mut same = TurnReply::after(&said(&[("user", "q1"), ("assistant", "ok")]));
        assert_eq!(same.read(&said(&[("user", "q1"), ("assistant", "ok"), ("user", "q2"), ("assistant", "ok")])), "ok");
        // As many messages as before: only the words tell.
        let mut window = TurnReply::after(&said(&[("user", "q1"), ("assistant", "a1")]));
        assert_eq!(window.read(&said(&[("user", "q2"), ("assistant", "a2")])), "a2");
    }
}
