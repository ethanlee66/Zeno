//! One turn: preparing it, collecting the trace, its documents, and storing the reply.
use super::{
    CANCELLED_MARKER, ChatRecord, ChatSession, ChatThoughtRecord, ChatTicket, ChatToolRecord, EnginePref,
    FollowupTurn, HANDOFF_NOTE, MAIN_SESSION_ID, ROLE_SUBAGENT_REPORT, RunCancel, SESSION_SEQ, SpawnItem,
    engine_pref::{default_pref, follows_default, requested_pref, validate_pref},
    history::{
        SystemParts, join_system_text, main_context_block, main_record_in_scope, persona_block, relevant_memory_block,
    },
    rewind::{self, Rewind}, runs::DeliveredSteer,
    sessions::{persist_main_turn, persist_turn, sweep_main_attachments, sweep_session_attachments, topic_domain},
    system_context::build_system_context, valid_session_id,
};
use crate::{
    base::{
        events::{self, redact}, i18n::Locale, prompts, tz, untrusted, usage::TokenUsage,
        util::{self, Lock, Result, first_str, iso_now, s},
    },
    data::{
        chat_attachments::{self, StoredAttachment, reply_images}, chat_log::new_main_session,
        chat_runs::{SteerMode, SteerSlot}, crews::{self, handover}, records::{chat::{ChatAttachment, NativeHandle}, crew::CrewTurn, task::SESSION_DIR},
        session_store::chat as store_chat, todos::Todos,
    },
    engines::{brain::{self, fast, providers}, task_models},
    work::crews::lead,
};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::Path, sync::atomic::Ordering, time::{Duration, Instant}};
#[cfg(test)]
use super::AFTER_CANCEL_REGISTER;

/// Extracted document text inlined into one Fast Brain turn (current-turn documents first, then earlier ones).
pub(super) const FAST_DOC_BUDGET_CHARS: usize = 60_000;
/// Earlier-turn documents re-delivered per turn (engines are one-shot, so the window's documents ride along again).
const MAX_EARLIER_DOCS: usize = 6;

pub(super) struct TurnError(pub(super) Value);
impl TurnError {
    pub(super) fn msg(m: impl Into<String>) -> Self { Self(json!({"ok": false, "error": m.into()})) }
    pub(super) fn coded(c: &str, m: impl Into<String>) -> Self { Self(json!({"ok": false, "code": c, "error": m.into()})) }
}

/// When the owner wrote the message this turn answers. The engine is told (`engine_owner_text`); the stored message is
/// the bare text.
#[derive(Clone, Default, PartialEq)]
pub(super) enum Timing {
    #[default]
    Now,
    /// Before the reply ahead of it was finished.
    Queued,
    /// Long ago, for this moment: a run of the scheduled task of this name.
    Scheduled(String),
}

/// What the lead of a crew goes on with when its engine has no session to go on in (`crate::data::crews::handover`).
pub(super) struct Handed {
    pub(super) block: String,
    /// The engine session it ends.
    pub(super) replaces: String,
    /// Messages of `convo_messages` it does not cover.
    pub(super) since: usize,
}

pub(super) struct TurnCtx {
    pub(super) started: Instant,
    /// Prompt language of this data root (`runtime::locale`).
    pub(super) loc: Locale,
    pub(super) now_iso: String,
    pub(super) domain: String,
    pub(super) session_id: String,
    pub(super) is_main: bool,
    pub(super) user_msg: String,
    /// This turn's attachments (images and documents) in the order sent.
    pub(super) attachments: Vec<StoredAttachment>,
    pub(super) origin_channel: String,
    /// Feishu, a webhook or another caller that is not the owner at the console. A report turn is not one: it finishes
    /// what the owner asked for here, with the owner's permission mode.
    pub(super) is_external_channel: bool,
    /// Main-session turn that sees only its workspace's records, so its native CLI session must not carry on into
    /// (or from) the owner's.
    pub(super) scoped_history: bool,
    pub(super) timing: Timing,
    pub(super) effective_todo_id: Option<String>,
    pub(super) session: ChatSession,
    pub(super) system: String,
    pub(super) convo_messages: Vec<ChatRecord>,
    pub(super) cfg: brain::BrainConfig,
    pub(super) pref: EnginePref,
    pub(super) engine_notice: String,
    pub(super) persona_json: Option<Value>,
    /// This turn replaced an earlier message, which is gone from the store: it is kept however the turn ends.
    pub(super) rewound: bool,
    /// A report turn (`crate::ask::chat_followup`): `user_msg` is its server-built template.
    pub(super) followup: Option<FollowupTurn>,
    /// The topic leads a crew and this turn may send work to its members.
    pub(super) crew: Option<CrewTurn>,
    /// What the lead is told with every message ([`crate::work::crews::lead::block`]); empty elsewhere.
    crew_block: String,
    pub(super) handover: Option<Handed>,
    // `_sess_lock` declared before `run_cancel` so the flock drops before the in-process claim.
    _sess_lock: Lock,
    pub(super) run_cancel: RunCancel,
}

const MAX_THOUGHT_CHARS: usize = 2400;
const THOUGHT_FLUSH_INTERVAL: Duration = Duration::from_millis(220);
const THOUGHT_FLUSH_BYTES: usize = 160;

#[derive(Default)]
pub(super) struct TraceState {
    thoughts: Vec<ChatThoughtRecord>,
    seq: u32,
    thought_open: bool,
    raw_open_thought: String,
    dirty_bytes: usize,
    last_emit: Option<Instant>,
    tool_starts: HashMap<String, Instant>,
}

impl TraceState {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn push_thinking(&mut self, delta: &str, emit: &mut dyn FnMut(&str, Value)) {
        if delta.is_empty() { return; }
        if !self.thought_open {
            if delta.trim().is_empty() { return; }
            self.seq += 1;
            let id = format!("think-{}", self.seq);
            self.thoughts.push(ChatThoughtRecord {
                id,
                text: String::new(),
                order: Some(self.seq),
                at: Some(iso_now()),
            });
            self.thought_open = true;
            self.raw_open_thought.clear();
            self.dirty_bytes = 0;
            self.last_emit = None;
        }
        if self.raw_open_thought.len() < (MAX_THOUGHT_CHARS + 512) * 4 && self.raw_open_thought.chars().count() < MAX_THOUGHT_CHARS + 512 {
            self.raw_open_thought.push_str(delta);
        }
        self.dirty_bytes += delta.len();
        let should_emit = self.last_emit.is_none()
            || self.dirty_bytes >= THOUGHT_FLUSH_BYTES
            || delta.contains('\n')
            || self.last_emit.is_some_and(|t| t.elapsed() >= THOUGHT_FLUSH_INTERVAL);
        if should_emit {
            self.flush_open_thought(emit, false);
        }
    }

    pub(super) fn flush_open_thought(&mut self, emit: &mut dyn FnMut(&str, Value), close: bool) {
        if !self.thought_open { return; }
        if self.dirty_bytes > 0 || self.last_emit.is_none() {
            let clean = util::clip(util::redact_secrets(&self.raw_open_thought).trim(), MAX_THOUGHT_CHARS.saturating_sub(1));
            if let Some(cur) = self.thoughts.last_mut() { cur.text = clean; }
            if let Some(cur) = self.thoughts.last().filter(|c| !c.text.is_empty()) {
                emit("thinking", json!({"id": cur.id, "text": cur.text, "order": cur.order, "at": cur.at}));
            }
            self.dirty_bytes = 0;
            self.last_emit = Some(Instant::now());
        }
        if close {
            if self.thoughts.last().is_some_and(|c| c.text.trim().is_empty()) {
                self.thoughts.pop();
            }
            self.thought_open = false;
            self.raw_open_thought.clear();
        }
    }
}

#[derive(Default)]
pub(super) struct TurnState {
    pub(super) tools_used: Vec<ChatToolRecord>,
    pub(super) trace: TraceState,
    pub(super) drafts_created: Vec<crate::data::outbox::Draft>,
    pub(super) final_text: String,
    pub(super) engine_used: String,
    pub(super) model_used: String,
    pub(super) handled: bool,
    pub(super) cancelled: bool,
    pub(super) announced: bool,
    pub(super) usage_total: TokenUsage,
    pub(super) error: Option<String>,
    pub(super) error_code: Option<String>,
    /// Steers the engine consumed, in order (`at`: offset into the left-trimmed reply text).
    pub(super) steers: Vec<DeliveredSteer>,
    /// `{steer_id, status}` for accepted steers that never reached the engine (deferred / dropped).
    pub(super) undelivered_steers: Vec<Value>,
    /// This run's id and the work it sent off (stored on the reply).
    pub(super) run_id: String,
    pub(super) spawns: Vec<SpawnItem>,
    /// Native CLI/runner session handle established or refreshed by this turn.
    pub(super) native_handle: Option<NativeHandle>,
    /// How full the engine's session was after its last model call, when it says so.
    pub(super) context_usage: Option<providers::ContextUsage>,
}

impl TurnCtx {
    pub(super) fn steer(&self) -> std::sync::MutexGuard<'_, SteerSlot> { self.run_cancel.flags.steer() }
    /// A reply draft waits for the owner: later steers are refused (see `steer_run`).
    pub(super) fn note_steer_tool(&self, name: &str) {
        if name.contains("draft_reply") { self.steer().approval_locked = true; }
    }
}

/// Records a steer the engine just consumed; `streamed` is the reply text so far (offsets count its left-trimmed chars,
/// which is how `finalize_turn` stores the reply).
pub(super) fn deliver_steer(steers: &mut Vec<DeliveredSteer>, emit: &mut dyn FnMut(&str, Value), id: String, text: String, streamed: &str) {
    let at = streamed.trim_start().chars().count();
    emit("steer", json!({"steer_id": id, "status": "delivered", "steer_at": at}));
    steers.push(DeliveredSteer { id, text, at });
}

/// Status `queued`: the message came from the server's queue and goes back to it (`chat_queue::restore_steers`).
fn push_undelivered(ctx: &TurnCtx, st: &mut TurnState, emit: &mut dyn FnMut(&str, Value), id: String, status: &str) {
    let status = if ctx.steer().queued.iter().any(|(q, _)| *q == id) { "queued" } else { status };
    let ev = json!({"steer_id": id, "status": status});
    emit("steer", ev.clone());
    st.undelivered_steers.push(ev);
}

/// Ends steering for this run: later steers are deferred by `steer_run`; ones still waiting for an engine get
/// `waiting` ("deferred" → the client queues them, "dropped" → back to the composer); claude steers written but never
/// acknowledged are dropped. Idempotent.
pub(super) fn close_steers(ctx: &TurnCtx, st: &mut TurnState, emit: &mut dyn FnMut(&str, Value), waiting: &str) {
    let (mode, pending) = {
        let mut slot = ctx.steer();
        (std::mem::replace(&mut slot.mode, SteerMode::Closed), std::mem::take(&mut slot.pending))
    };
    for (id, _) in pending { push_undelivered(ctx, st, emit, id, waiting); }
    if let SteerMode::Claude(pipe) = mode {
        for id in pipe.undelivered() {
            if !st.steers.iter().any(|d| d.id == id) { push_undelivered(ctx, st, emit, id, "dropped"); }
        }
    }
}

/// Steers accepted before the engine started: they go into its first request (delivered at offset 0), unless the
/// turn already waits on an owner approval, in which case they are deferred.
pub(super) fn take_waiting_steers(ctx: &TurnCtx, st: &mut TurnState, emit: &mut dyn FnMut(&str, Value)) -> Vec<(String, String)> {
    let (pending, locked) = { let mut slot = ctx.steer(); (std::mem::take(&mut slot.pending), slot.approval_locked) };
    if !locked { return pending; }
    for (id, _) in pending { push_undelivered(ctx, st, emit, id, "deferred"); }
    vec![]
}

pub(super) fn prepare_turn(root: &Path, body: &Value, ticket: &ChatTicket, pre_claim: Option<RunCancel>, timing: Timing, followup: Option<FollowupTurn>) -> std::result::Result<TurnCtx, TurnError> {
    let (started, raw_msg) = (Instant::now(), s(&body["message"]).trim().to_string());
    let bad_attachment = |e: String| TurnError::coded("invalid_attachment", e);
    let incoming = chat_attachments::parse_request(body).map_err(bad_attachment)?;
    let attachment_ids = chat_attachments::parse_ids(body).map_err(bad_attachment)?;
    let (slash_persona, user_msg) = crate::data::personas::parse_message_override(root, &raw_msg);
    if (raw_msg.is_empty() || user_msg.is_empty()) && incoming.is_empty() && attachment_ids.is_empty() { return Err(TurnError::coded("empty_message", "message 不能为空")); }

    let raw_domain = s(&body["domain"]).trim().to_string();
    let mut domain = if raw_domain.is_empty() || raw_domain == "all" { "all".into() } else {
        Todos::new(root).lookup(&raw_domain).map_err(TurnError::msg)?.ok_or_else(|| TurnError::coded("invalid_domain", format!("unknown domain: {raw_domain}")))?
    };
    let req_sid = s(&body["session_id"]).trim().to_string();
    if valid_session_id(&req_sid) && let Some(own) = topic_domain(root, &req_sid).map_err(TurnError::msg)? { domain = own; }
    let todo_id = first_str(body, &["todo_id"]).map(str::to_string);
    if let Some(tid) = todo_id.as_deref() {
        if domain == "all" { return Err(TurnError::coded("invalid_domain", "传入 todo_id 时必须指定明确的单域")); }
        Todos::new(root).get(&domain, tid).map_err(TurnError::msg)?.ok_or_else(|| TurnError::coded("invalid_todo_id", format!("todo_id {tid} 不属于域 {domain}")))?;
    }

    let session_id = if req_sid.is_empty() {
        format!("s_{}", util::sha256(format!("{domain}|{}|{}|{user_msg}", iso_now(), SESSION_SEQ.fetch_add(1, Ordering::Relaxed)), 12))
    } else if valid_session_id(&req_sid) { req_sid } else { return Err(TurnError::coded("invalid_session_id", "session_id 格式无效")); };

    let rewind = if timing != Timing::Now || followup.is_some() { None } else { Rewind::parse(root, body)? };
    let busy = || if rewind.is_some() { rewind::refusal(root, "run_active") } else { TurnError::coded("session_busy", "该会话仍在生成上一条回复，请先停止或稍后再试") };
    let run_cancel = match pre_claim {
        // The queue dispatcher claimed the slot itself (inside the coordinator lock) before taking the item.
        Some(claim) if claim.session_id == session_id => claim,
        Some(_) => return Err(busy()),
        None => RunCancel::claim(&session_id, ticket).ok_or_else(busy)?,
    };
    let _sess_lock = Lock::wait(&root.join("state/locks").join(format!("chat-{session_id}.lock")), 0.0).map_err(TurnError::msg)?.ok_or_else(busy)?;
    #[cfg(test)]
    AFTER_CANCEL_REGISTER.with(|h| if let Some(hook) = h.borrow().as_ref() { hook(&session_id); });

    let (origin_channel, is_main, now_iso) = (first_str(body, &["channel"]).unwrap_or("desktop").to_string(), session_id == MAIN_SESSION_ID, iso_now());
    let from_owner = origin_channel == "desktop" || matches!(timing, Timing::Scheduled(_));
    let is_external_channel = !from_owner && followup.is_none();
    let mut session = match store_chat::load(root, &session_id).map_err(TurnError::msg)? {
        // A topic keeps the workspace it belongs to, whatever the client sends.
        Some(existing) if !is_main => {
            domain = existing.domain.clone();
            existing
        }
        Some(existing) => existing,
        None if is_main => new_main_session(&now_iso),
        None => ChatSession { id: session_id.clone(), domain: domain.clone(), todo_id: todo_id.clone(), created_at: now_iso.clone(), updated_at: now_iso.clone(), ..Default::default() },
    };
    if let Timing::Scheduled(title) = &timing {
        // Every run starts its own engine conversation: one that is resumed each day would grow without end. The
        // topic's recent history still tells it about the runs before.
        NativeHandle::default().store_in(&mut session);
        if session.title.is_empty() { session.title = title.clone(); }
    }
    if let Some(rw) = &rewind {
        if !from_owner { return Err(rewind::refusal(root, "rewind_unsupported")); }
        rw.shorten(root, &mut session)?;
    }
    // Uploaded attachments are only ever looked up in this (domain-checked) session's own dir.
    let uploaded = chat_attachments::resolve(root, &session_id, &attachment_ids).map_err(bad_attachment)?;
    if !is_main && session.messages.is_empty() && session.title.is_empty() {
        session.title = if !user_msg.is_empty() { util::redact_secrets(&user_msg).chars().take(40).collect() }
            else if let Some(f) = uploaded.iter().find(|a| a.meta.is_file()) { Some(f.meta.name.chars().take(40).collect::<String>()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "文件".into()) }
            else { "图片".into() };
    }
    if !is_main && session.todo_id.is_none() && todo_id.is_some() { session.todo_id = todo_id.clone(); }
    let effective_todo_id = todo_id.or_else(|| session.todo_id.clone());

    let loc = crate::base::runtime::locale(root);
    let active_persona = slash_persona.or_else(|| crate::data::personas::resolve(root, &domain, first_str(body, &["persona"])));
    let persona_extra = active_persona.as_ref().filter(|p| !p.prompt_fragment.trim().is_empty())
        .map(|p| persona_block(loc, p)).unwrap_or_default();
    let persona_json = active_persona.as_ref().map(|p| json!({"id": p.id, "label": p.label}));

    let history_scope = (is_main && !from_owner && domain != "all").then(|| domain.clone());
    // Focused-domain turns only ever see that domain's (and global) memory, on every channel. A follow-up turn's text
    // is a server template: no memory retrieval or skill matching keyed on it.
    let query = if followup.is_some() { "" } else { user_msg.as_str() };
    let mem = crate::knowledge::memory::inject_chat(root, &domain, query);
    let convo_messages = session.messages.iter().filter(|m| m.role != "system_event" && main_record_in_scope(m, history_scope.as_deref())).cloned().collect();

    let (_, cfg) = brain::load(root, &util::read_json(&root.join("config/events.json"))).map_err(|e| TurnError::msg(redact(&e, 200)))?;
    let mut engine_notice = String::new();
    let default = || default_pref(root, &cfg, || task_models::resolve(root, SESSION_DIR, None).0);
    if follows_default(body) { session.engine_pref = None; }
    let pref = match requested_pref(body).filter(|_| !follows_default(body)) {
        Some(req) => { let p = validate_pref(root, &cfg, &req).map_err(|e| TurnError::coded("invalid_engine", e))?; session.engine_pref = Some(p.clone()); Some(p) }
        None => match session.engine_pref.clone() {
            Some(stored) => match validate_pref(root, &cfg, &stored) {
                Ok(p) => Some(p),
                Err(_) => { session.engine_pref = None; engine_notice = format!("此前选择的 {} 已不可用，已改用默认引擎", stored.label()); default() }
            },
            None => default(),
        },
    };
    let pref = pref.ok_or_else(|| TurnError::msg(format!("没有可用于对话的 AI 引擎：请在「设置 → AI 引擎」配置 Fast Brain，或安装并选择支持对话的本地 CLI（{}）", providers::CHAT_PROVIDERS.join(" / "))))?;
    let external = crate::engines::runners::is_external(&pref.provider);
    let mut crew = match &followup { Some(f) => f.crew.clone(), None if from_owner && !is_main => lead::owner_turn(root, &session_id, &user_msg), None => None };
    let crew_block = crew.as_ref().map(|c| lead::block(root, loc, c, external)).unwrap_or_default();
    // An external runner has no way to call the tool.
    if external && crew.take().is_some() && engine_notice.is_empty() { engine_notice = crate::base::i18n::t(root, "crew.external_lead", &[]); }
    let handover = (!is_main && !is_external_channel).then(|| crews::of_chat(root, &session_id)).flatten()
        .and_then(|c| handover::valid(root, &c.id, &session)).map(|(h, covered)| Handed {
            block: prompts::tr(loc, "crew.handover", &[("begin", untrusted::BEGIN), ("end", untrusted::END), ("text", &untrusted::text(&h.text))]),
            since: session.messages[covered..].iter().filter(|m| m.role != "system_event").count(), replaces: h.replaces,
        });
    let ctx = build_system_context(root, &domain, effective_todo_id.as_deref(), &mem, external).map_err(TurnError::msg)?;
    let system = join_system_text(SystemParts {
        stable: ctx.stable, dynamic: ctx.dynamic, persona: persona_extra,
        main_context: main_context_block(loc, &session, history_scope.as_deref()),
        relevant_memory: relevant_memory_block(loc, &mem),
        skills: if followup.is_some() { String::new() } else { crate::base::skills::render_matched_skills_block(root, &domain, "chat", &user_msg, 2) },
    });
    {
        let mut slot = run_cancel.flags.steer();
        slot.started_iso = now_iso.clone();
        // Engines that cannot take steers say so right away; the client interrupts and restarts instead.
        if pref.engine == "local_cli" && pref.provider != "claude" { slot.mode = SteerMode::Unsupported; }
    }
    // Written last: after the session's domain lock check (never into another domain's session) and every validation.
    let mut attachments = chat_attachments::store(root, &session_id, incoming).map_err(TurnError::msg)?;
    attachments.extend(uploaded);
    if let Some(rw) = &rewind && !rw.commit(root, &session_id).map_err(|e| TurnError::msg(redact(&e, 200)))? {
        return Err(rewind::refusal(root, "rewind_conflict"));
    }
    Ok(TurnCtx {
        started, loc, now_iso, domain, session_id, is_main, user_msg, attachments, origin_channel, is_external_channel,
        scoped_history: history_scope.is_some(), timing,
        effective_todo_id, session, system, convo_messages,
        cfg, pref, engine_notice, persona_json, rewound: rewind.is_some(), followup, crew, crew_block, handover, _sess_lock, run_cancel,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn upsert_tool_event(
    tools: &mut Vec<ChatToolRecord>,
    trace: &mut TraceState,
    emit: &mut dyn FnMut(&str, Value),
    id: String,
    name: String,
    done: Option<(bool, String)>,
    arguments: Value,
    explicit_at: Option<String>,
    explicit_dur_ms: Option<u64>,
) {
    trace.flush_open_thought(emit, true);
    let has_args = arguments.as_object().is_some_and(|m| !m.is_empty());
    let emit_rec = |r: &ChatToolRecord, done_ok: Option<bool>, emit: &mut dyn FnMut(&str, Value)| {
        let mut payload = match done_ok {
            Some(ok) => json!({"id": r.id, "name": r.name, "status": "done", "ok": ok, "summary": r.summary, "arguments": r.arguments}),
            None => json!({"id": r.id, "name": r.name, "status": "running", "arguments": r.arguments}),
        };
        if let Some(obj) = payload.as_object_mut() {
            if let Some(ord) = r.order { obj.insert("order".into(), json!(ord)); }
            if let Some(ref at) = r.at { obj.insert("at".into(), json!(at)); }
            if let Some(ms) = r.duration_ms { obj.insert("duration_ms".into(), json!(ms)); }
        }
        emit("tool", payload);
    };
    if let Some(ex) = tools.iter_mut().find(|tc| tc.id == id) {
        if !name.is_empty() && ex.name.is_empty() { ex.name = name; }
        if ex.at.is_none() && explicit_at.is_some() { ex.at = explicit_at; }
        match done {
            None if has_args && ex.arguments != arguments => { ex.arguments = arguments; emit_rec(ex, None, emit); }
            None => {}
            Some((ok, summary)) => {
                if has_args { ex.arguments = arguments; }
                ex.status = if ok { "complete" } else { "error" }.into();
                ex.summary = summary;
                let dur = explicit_dur_ms.or_else(|| trace.tool_starts.remove(&id).map(|t| t.elapsed().as_millis() as u64));
                if dur.is_some() { ex.duration_ms = dur; }
                emit_rec(ex, Some(ok), emit);
            }
        }
    } else if done.is_none() || !name.is_empty() {
        trace.seq += 1;
        let order = Some(trace.seq);
        let at = explicit_at.filter(|s| !s.is_empty()).or_else(|| Some(iso_now()));
        let (status, summary, done_ok, duration_ms) = match done {
            None => {
                trace.tool_starts.insert(id.clone(), Instant::now());
                ("running", String::new(), None, None)
            }
            Some((ok, summary)) => (if ok { "complete" } else { "error" }, summary, Some(ok), explicit_dur_ms),
        };
        tools.push(ChatToolRecord { id, name, status: status.into(), summary, arguments, order, at, duration_ms });
        emit_rec(tools.last().unwrap(), done_ok, emit);
    }
}

/// The owner's text as sent to an engine: a neutral instruction for attachment-only turns, plus `extra` lines
/// (attachment paths, or inlined document text).
/// Engine-side text for the owner's message; an attachment-only turn gets a short note (the stored record keeps the
/// owner's empty text).
pub(super) fn engine_user_text(loc: Locale, user_msg: &str, atts: &[ChatAttachment], extra: &[String]) -> String {
    let files = atts.iter().filter(|a| a.is_file()).count();
    let base = match (user_msg.trim().is_empty(), atts.len() - files, files) {
        (false, _, _) | (true, 0, 0) => user_msg,
        (true, _, 0) => prompts::text(loc, "chat.image_only"),
        (true, 0, _) => prompts::text(loc, "chat.file_only"),
        _ => prompts::text(loc, "chat.mixed_only"),
    };
    if extra.is_empty() { base.into() } else { format!("{base}\n\n{}", extra.join("\n")) }
}

pub(super) fn turn_metas(ctx: &TurnCtx) -> Vec<ChatAttachment> { ctx.attachments.iter().map(|a| a.meta.clone()).collect() }

/// `engine_user_text` for this turn, framed with its [`Timing`] and any crew lead block.
pub(super) fn engine_owner_text(root: &Path, ctx: &TurnCtx, extra: &[String]) -> String {
    let mut text = engine_user_text(ctx.loc, &ctx.user_msg, &turn_metas(ctx), extra);
    match &ctx.timing {
        Timing::Now => {}
        Timing::Queued => text.insert_str(0, prompts::text(ctx.loc, "chat.queued_prefix")),
        Timing::Scheduled(title) => text.insert_str(0, &prompts::tr(ctx.loc, "chat.scheduled_prefix", &[("title", title), ("now", &tz::home_clock(root, chrono::Utc::now()))])),
    }
    if !ctx.crew_block.is_empty() { text.push_str(&format!("\n\n{}", ctx.crew_block)); }
    text
}

/// Documents attached to user records inside this turn's history window (newest first, not already attached this
/// turn, still on disk), re-delivered because every engine run is one-shot. Record names win over the sidecar's.
pub(super) fn window_documents(root: &Path, ctx: &TurnCtx, window: &[(usize, String, String)]) -> Vec<StoredAttachment> {
    let mut seen: HashSet<String> = ctx.attachments.iter().map(|a| a.meta.id.clone()).collect();
    let mut out = vec![];
    for (idx, _, _) in window.iter().rev() {
        let Some(rec) = ctx.convo_messages.get(*idx).filter(|m| m.role == "user") else { continue };
        for meta in rec.attachments.iter().filter(|a| a.is_file()) {
            if out.len() >= MAX_EARLIER_DOCS || !seen.insert(meta.id.clone()) { continue; }
            if let Some(mut att) = chat_attachments::lookup(root, &ctx.session_id, &meta.id).filter(|a| a.meta.is_file()) {
                att.meta.name = meta.name.clone();
                out.push(att);
            }
        }
    }
    out
}

/// Fast Brain cannot read files, so documents are inlined as untrusted blocks under one per-turn character budget:
/// current-turn documents first, then earlier ones newest-first; clipped or omitted documents get a short note.
pub(super) fn fast_document_blocks(loc: Locale, current: &[StoredAttachment], earlier: &[StoredAttachment]) -> Vec<String> {
    let t = |key: &str| prompts::text(loc, key);
    let mut left = FAST_DOC_BUDGET_CHARS;
    let mut out = vec![];
    for (att, is_earlier) in current.iter().filter(|a| a.meta.is_file()).map(|a| (a, false)).chain(earlier.iter().map(|a| (a, true))) {
        let name = crate::base::untrusted::line(&att.meta.name, 80);
        let origin = t(if is_earlier { "chat.doc.earlier" } else { "chat.doc.current" });
        let text = chat_attachments::read_text(att);
        if text.trim().is_empty() {
            let why = if att.note.is_empty() { t("chat.doc.no_text") } else { att.note.as_str() };
            out.push(prompts::tr(loc, "chat.doc.empty", &[("name", &name), ("origin", origin), ("why", why)]));
            continue;
        }
        if left < 200 {
            out.push(prompts::tr(loc, "chat.doc.over_budget", &[("name", &name), ("origin", origin)]));
            continue;
        }
        let total = text.chars().count();
        let shown = total.min(left);
        left -= shown;
        let mut notice = prompts::tr(loc, "chat.doc.notice", &[("name", &name), ("origin", origin)]);
        if shown < total { notice.push_str(&prompts::tr(loc, "chat.doc.partial", &[("shown", &shown.to_string()), ("total", &total.to_string())])); }
        else if att.note == chat_attachments::NOTE_TRUNCATED { notice.push_str(t("chat.doc.truncated")); }
        let body: String = text.chars().take(shown).collect();
        out.push(crate::base::untrusted::block(&notice, &[crate::base::untrusted::text(&body)]).trim_end().to_string());
    }
    out
}

pub(super) fn fast_image_parts(images: &[StoredAttachment]) -> Result<Vec<fast::ImagePart>> {
    images.iter().filter(|a| !a.meta.is_file()).map(|img| {
        let bytes = fs::read(&img.path).map_err(|e| format!("读取图片失败：{e}"))?;
        Ok(fast::ImagePart { mime: img.meta.mime.clone(), data_base64: chat_attachments::encode_base64(&bytes) })
    }).collect()
}

pub(super) fn fast_system_text(loc: Locale, system: &str) -> String {
    format!("{system}{}", prompts::text(loc, "chat.fast_tools"))
}

pub(super) fn finalize_turn(root: &Path, mut ctx: TurnCtx, mut st: TurnState, emit: &mut dyn FnMut(&str, Value)) -> std::result::Result<bool, TurnError> {
    st.trace.flush_open_thought(emit, true);
    st.trace.thoughts.retain(|t| !t.text.trim().is_empty());
    // What a mid-run hand-off sent to the background belongs to this turn's record (sealed: later hand-offs are refused).
    let handoff = { let mut h = ctx.run_cancel.flags.handoff(); h.sealed = true; h.sent.take() };
    let handed_off = handoff.is_some();
    st.spawns.extend(handoff);
    if st.cancelled && !st.announced && !handed_off && !ctx.rewound {
        emit("done", json!({"ok": true, "cancelled": true, "domain": ctx.domain, "full_text": ""}));
        return Ok(false);
    }
    if ctx.rewound && st.error.is_none() && !st.cancelled && !handed_off && (!st.handled || (st.final_text.trim().is_empty() && st.drafts_created.is_empty() && st.spawns.is_empty())) {
        (st.error, st.error_code) = (Some("模型未生成有效回复，请重试或切换引擎。".into()), Some("empty_response".into()));
    }
    let failed = st.error.is_some();
    if !failed && !st.handled && !st.cancelled { return Err(TurnError::msg("未能生成有效回复")); }
    let duration_seconds = (ctx.started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let reply_text = util::redact_secrets(&st.final_text);
    if !failed && !st.cancelled && reply_text.trim().is_empty() && st.drafts_created.is_empty() && st.spawns.is_empty() {
        return Err(TurnError::coded("empty_response", "模型未生成有效回复，请重试或切换引擎。"));
    }
    let reply_text = if handed_off {
        if reply_text.trim().is_empty() { HANDOFF_NOTE.into() } else { format!("{}\n\n{HANDOFF_NOTE}", reply_text.trim_end()) }
    } else if let Some(err) = &st.error {
        if reply_text.trim().is_empty() { format!("⚠️ 本轮未完成：{err}") } else { format!("{}\n\n⚠️ 本轮未完成：{err}", reply_text.trim()) }
    } else if !st.cancelled { reply_text }
        else if reply_text.trim().is_empty() { CANCELLED_MARKER.into() }
        else { format!("{}\n\n{CANCELLED_MARKER}", reply_text.trim_end()) };
    let (ts, event_domain, turn_usage) = (iso_now(), (ctx.is_main && ctx.domain != "all").then(|| ctx.domain.clone()), st.usage_total.is_known().then_some(st.usage_total));
    let spawn_run = (!st.spawns.is_empty()).then(|| st.run_id.clone());
    let user_rec = match ctx.followup.take() {
        // A follow-up turn stores its report digest, never the server template, and never as an owner message.
        Some(f) => ChatRecord {
            role: ROLE_SUBAGENT_REPORT.into(), content: util::redact_secrets(&f.digest), at: ts.clone(), channel: Some(ctx.origin_channel.clone()),
            event_domain: event_domain.clone(), run_id: Some(f.run_id), spawns: f.spawns, ..Default::default()
        },
        None => ChatRecord {
            role: "user".into(), content: util::redact_secrets(&ctx.user_msg), at: ts.clone(), channel: Some(ctx.origin_channel.clone()), event_domain: event_domain.clone(),
            attachments: turn_metas(&ctx), run_id: spawn_run.clone(), ..Default::default()
        },
    };
    // Steers sit between the turn's user and assistant records (history reads user, steers, reply); `steer_at` is
    // clamped to the stored reply, whose leading whitespace `redact_secrets` already trimmed like the offsets did.
    let reply_chars = reply_text.chars().count();
    let steer_recs: Vec<ChatRecord> = st.steers.iter().map(|d| ChatRecord {
        role: "user".into(), content: util::redact_secrets(&d.text), at: ts.clone(), channel: Some("desktop".into()),
        event_domain: event_domain.clone(), steer: true, steer_at: Some(d.at.min(reply_chars)), ..Default::default()
    }).collect();
    let steers_done: Vec<Value> = st.steers.iter().zip(&steer_recs).map(|(d, r)| json!({"steer_id": d.id, "text": r.content, "steer_at": r.steer_at})).collect();
    let thoughts_done = st.trace.thoughts.clone();
    let images = reply_images::capture(root, &ctx.session_id, &reply_text);
    let assistant_rec = ChatRecord {
        role: "assistant".into(), content: reply_text.clone(), at: ts.clone(),
        engine: Some(st.engine_used.clone()), model: Some(st.model_used.clone()), tool_calls: st.tools_used, thoughts: st.trace.thoughts,
        drafts: st.drafts_created.clone(), images: images.clone(),
        duration_seconds: Some(duration_seconds), cancelled: st.cancelled, error: st.error.clone(), error_code: st.error_code.clone(),
        usage: turn_usage.clone(), context_usage: st.context_usage.clone(),
        channel: Some(ctx.origin_channel), event_domain, run_id: spawn_run, spawns: st.spawns.clone(), ..Default::default()
    };
    let effective_native = if st.engine_used == "fast_brain" || ctx.scoped_history {
        Some(NativeHandle::default())
    } else {
        st.native_handle.clone()
    };
    let records: Vec<ChatRecord> = std::iter::once(user_rec).chain(steer_recs).chain([assistant_rec]).collect();
    let own_message = rewind::editable(&records[0]);
    let (compaction_due, saved_seq) = if ctx.is_main {
        let result = persist_main_turn(root, &records, ctx.session.engine_pref.as_ref(), effective_native.as_ref(), &ts, || ctx.run_cancel.is_deleted()).map_err(|e| {
            events::log_error(root, &format!("Ask Zeno main session save failed: {e}"));
            TurnError(json!({"ok": false, "code": "main_save_failed", "error": e, "session_id": ctx.session_id, "full_text": reply_text}))
        })?;
        sweep_main_attachments(root);
        result
    } else {
        ctx.session.updated_at = ts;
        if let Some(nh) = &effective_native { nh.store_in(&mut ctx.session); }
        let saved = persist_turn(root, &ctx.session, &records, || ctx.run_cancel.is_deleted()).unwrap_or_else(|e| {
            events::log_error(root, &format!("Ask Zeno session save failed: {}", redact(&e, 160)));
            None
        });
        if saved.is_some() { sweep_session_attachments(root); }
        (false, saved)
    };
    // The stored user message, so that the client can edit it without reading the session again.
    let add_user = |frame: &mut Value| if let Some(seq) = saved_seq {
        frame["user_seq"] = json!(seq);
        if own_message { (frame["user_editable"], frame["user_at"]) = (json!(true), json!(records[0].at)); }
    };
    if let Some(err) = st.error {
        let code = st.error_code.as_deref().unwrap_or("turn_interrupted");
        let mut frame = json!({"ok": false, "code": code, "error": err, "session_id": ctx.session_id, "persisted": saved_seq.is_some()});
        add_user(&mut frame);
        if !images.is_empty() { frame["images"] = json!(images); }
        if !st.spawns.is_empty() { (frame["run_id"], frame["spawns"]) = (json!(st.run_id), json!(st.spawns)); }
        emit("error", frame);
        return Ok(compaction_due);
    }
    let mut done = json!({
        "ok": true, "session_id": ctx.session_id, "domain": ctx.domain, "engine": st.engine_used, "model": st.model_used,
        "full_text": reply_text, "drafts": st.drafts_created,
        "duration_seconds": duration_seconds, "engine_notice": ctx.engine_notice, "persona": ctx.persona_json,
    });
    add_user(&mut done);
    if !ctx.attachments.is_empty() { done["user_attachments"] = json!(ctx.attachments.iter().map(|a| &a.meta).collect::<Vec<_>>()); }
    if !images.is_empty() { done["images"] = json!(images); }
    if !steers_done.is_empty() { done["steers"] = json!(steers_done); }
    if !st.undelivered_steers.is_empty() { done["undelivered_steers"] = json!(st.undelivered_steers); }
    if st.cancelled { done["cancelled"] = json!(true); }
    if handed_off { done["handoff"] = json!(true); }
    if !st.spawns.is_empty() { (done["run_id"], done["spawns"]) = (json!(st.run_id), json!(st.spawns)); }
    if !thoughts_done.is_empty() { done["thoughts"] = json!(thoughts_done); }
    if let Some(u) = turn_usage { done["usage"] = json!(u); }
    if let Some(cu) = &st.context_usage { done["context_usage"] = json!(cu); }
    emit("done", done);
    Ok(compaction_due)
}
