//! The records of a chat: messages, spawned items, follow-up turns, and the handle of a native CLI session.
use crate::base::{usage::{ContextUsage, TokenUsage}, util};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

fn is_zero(n: &usize) -> bool { *n == 0 }

pub fn valid_session_id(id: &str) -> bool {
    let t = id.trim();
    t.len() >= 4 && t.len() <= 64 && util::valid_store_id(t)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EnginePref {
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    /// Provider instance inside an external runner's catalog (`providers[].id`); empty for built-in engines.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance: String,
}

impl EnginePref {
    pub(crate) fn native_context(&self, permission_mode: ChatPermissionMode) -> NativeResumeContext {
        let t = |v: &str| v.trim().to_string();
        NativeResumeContext { permission_mode, model: t(&self.model), effort: t(&self.effort), instance: t(&self.instance), rules: RULES_REV }
    }
    pub(crate) fn label(&self) -> String {
        format!("{} · {}", self.provider, if self.model.is_empty() { "默认" } else { &self.model })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ChatToolRecord {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ChatThoughtRecord {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatRecord {
    pub role: String,
    pub content: String,
    pub at: String,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ChatToolRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thoughts: Vec<ChatThoughtRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposal_ids: Vec<String>,
    /// Task groups of an old reply (`old_cards`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drafts: Vec<crate::data::outbox::Draft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<ContextUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_ref: Option<String>,
    /// Images on a user turn, served from `GET /api/chat/attachments/<session_id>/<id>`; `content` stays the typed text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ChatAttachment>,
    /// Local pictures `content` refers to, copied into the session's attachments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ReplyImage>,
    /// A user message injected into the following assistant reply while it was still running (`POST /api/chat/steer`).
    /// Stored between the turn's user record and its assistant record; the UI draws it inside that reply.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub steer: bool,
    /// Char offset into the assistant reply's `content` at which the steer reached the engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steer_at: Option<usize>,
    /// The run (`chat_runlog`) of a turn that sent work off (its user and assistant records), or the batch a
    /// [`ROLE_SUBAGENT_REPORT`] record reports on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// Work this reply sent off, or that is reported by a
    /// [`ROLE_SUBAGENT_REPORT`] record (with their terminal `state`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawns: Vec<SpawnItem>,
}

/// Role of the record a report turn stores in place of an owner message (`crate::ask::chat_followup`): a
/// clipped digest of the batch's results. Kept in later turns' history as a labelled system note (unlike
/// `system_event`); never an owner message (memory, skills, evidence and start intents only read `user` records).
pub const ROLE_SUBAGENT_REPORT: &str = "subagent_report";
/// Channel / run-log origin of a report turn.
pub const FOLLOWUP_CHANNEL: &str = "subagents";
/// Channel / run-log origin of a run of a scheduled task (`crate::ask::scheduled`).
pub const SCHEDULE_CHANNEL: &str = "schedule";

/// Work a reply sent off, or a report covers (`crate::work::dispatch`). Without `dispatch_id`: a record from before
/// dispatches existed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnItem {
    /// The session; null until it is created.
    pub proposal_id: Option<String>,
    pub domain: String,
    pub title: String,
    /// How it ended, in a [`ROLE_SUBAGENT_REPORT`] record (`dispatch::State`). Empty on the reply that sent it off.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dispatch_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    /// The crew's member that does it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member: Option<super::crew::MemberRef>,
}

impl SpawnItem {
    /// From a `spawn` frame; the frame's state (`waiting`) is only true at that moment, so it is not kept.
    pub(crate) fn from_frame(f: &Value) -> Self { Self { state: String::new(), ..serde_json::from_value(f.clone()).unwrap_or_default() } }
}

/// A report turn built by `crate::ask::chat_followup`: `message` is the server-built template the engine
/// sees (never stored); `digest` + `spawns` are stored as the turn's [`ROLE_SUBAGENT_REPORT`] record.
#[derive(Clone, Debug, Default)]
pub struct FollowupTurn {
    pub run_id: String,
    pub domain: String,
    pub message: String,
    pub digest: String,
    pub spawns: Vec<SpawnItem>,
    pub extra_read_dirs: Vec<PathBuf>,
    /// The batch is a crew's and this is its lead: the turn may send more work to the members.
    pub crew: Option<super::crew::CrewTurn>,
}

/// One run of a scheduled task, for the chat that carries it out.
#[derive(Clone, Debug, Default)]
pub struct ScheduledTurn {
    pub session_id: String,
    pub domain: String,
    /// Names the topic when this run creates it.
    pub title: String,
    pub prompt: String,
    /// `None`: the default engine, whatever the topic used before.
    pub engine: Option<EnginePref>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeResumeContext {
    pub permission_mode: ChatPermissionMode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub effort: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance: String,
    /// [`RULES_REV`] the native session was started with.
    #[serde(default)]
    pub rules: u32,
}

/// Raised when the chat rules change what Zeno may do: a resumed native session only knows the rules it was started
/// with, so older ones start afresh (with the conversation's history).
pub(crate) const RULES_REV: u32 = 3;

#[derive(Clone, Debug, Default)]
pub(crate) struct NativeHandle {
    pub(crate) provider: String,
    pub(crate) session_id: String,
    pub(crate) context: Option<NativeResumeContext>,
}

impl NativeHandle {
    /// An empty id clears the session's native conversation.
    pub(crate) fn store_in(&self, sess: &mut ChatSession) {
        let on = !self.session_id.trim().is_empty();
        sess.native_session_id = on.then(|| self.session_id.clone());
        sess.native_provider = on.then(|| self.provider.clone());
        sess.native_resume_ctx = self.context.clone().filter(|_| on);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatSession {
    pub id: String,
    pub domain: String,
    #[serde(default)]
    pub todo_id: Option<String>,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<ChatRecord>,
    #[serde(default)]
    pub engine_pref: Option<EnginePref>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolling_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_compacted_at: Option<String>,
    /// Main session: messages older than the live window (`session_store::chat`); never read from the stored header.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub archived_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_resume_ctx: Option<NativeResumeContext>,
}

/// What Ask Zeno may do. Background triage has no choice: it reads files and uses the Zeno MCP tools, nothing else.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatPermissionMode { #[default] Review, Sandbox, FullAccess }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AttachmentKind { #[default] Image, File }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatAttachment {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Missing on records written before documents existed: those are images.
    #[serde(default)]
    pub kind: AttachmentKind,
}

impl ChatAttachment { pub fn is_file(&self) -> bool { self.kind == AttachmentKind::File } }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplyImage {
    /// The link target as written, without `<>`.
    pub src: String,
    /// The attachment; null when the original was already gone.
    pub id: Option<String>,
}

pub const MAIN_SESSION_ID: &str = "main";

/// Batch / `run_id` prefix of a session that an older task card started.
pub const CARD_RUN_PREFIX: &str = "card:";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<ChatAttachment>,
    pub domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    pub created_at: String,
}
