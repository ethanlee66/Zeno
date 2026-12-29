//! The stored record of a task session and the input that creates one.
use crate::{runners, task_models, task_session::{self, AttachmentNote, InputRef, SESSION_DIR, TaskDelivery}, util};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Who started a session: the owner, or Zeno dispatching for them. `auto` (on old cards): full-auto mode.
pub const APPROVED_BY_OWNER: &str = "owner";
pub const APPROVED_BY_CHAT_AGENT: &str = "chat_agent";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionProposalPayload {
    pub repo_name: String,
    pub repo_path: String,
    pub title: String,
    pub prompt: String,
    #[serde(default = "util::default_true")]
    pub use_worktree: bool,
    pub base_ref: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: BTreeMap<String, String>,
    #[serde(default = "util::default_true")]
    pub open_app: bool,
    #[serde(default = "util::default_true")]
    pub move_todo_to_active: bool,
    pub reason: String,
    /// Two-phase execution (design §4): the runner first writes a one-page plan without touching code.
    pub design_first: bool,
    /// `worktree` | `repo` | `session_dir`; empty on cards stored before task sessions (see [`Self::kind`]).
    pub workspace_kind: String,
    /// Owner-editable acceptance checklist (0–7 checkable statements).
    pub acceptance: Vec<String>,
    /// Input materials copied into the session directory's `inputs/` at approval (session-directory cards only).
    pub inputs: Vec<InputRef>,
    /// 0 = drafted before task sessions (baked legacy prompt, shared scratch dir); see [`task_session::VERSION`].
    pub task_session_version: u32,
    /// Source-message attachments that are not inputs: ambiguous ones waiting for the owner's pick at approval
    /// (`attachment_picks`) and ones that could not be collected (with a reason). Display only, never copied.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_attachments: Vec<AttachmentNote>,
    /// Source attachments the owner took out before the start: later turns do not bring them back. Not hashed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_inputs: Vec<InputRef>,
    /// Where `provider` / `model` came from (design §16): `explicit` | `type_default` | `global_default` |
    /// `runner_default`. Empty on cards drafted before default models (see [`Self::model_source`]); not hashed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model_source: String,
}

impl SessionProposalPayload {
    /// Stored model source, or for older cards `explicit` when a provider is set, else `runner_default`.
    pub fn model_source(&self) -> &str {
        match self.model_source.as_str() {
            "" if self.provider.is_some() => task_models::EXPLICIT,
            "" => task_models::RUNNER_DEFAULT,
            s => s,
        }
    }
    /// Stored workspace kind, or the one derived for old cards (`repo.is_git && use_worktree`, design §1).
    pub fn kind(&self) -> &'static str {
        task_session::normalize_kind(&self.workspace_kind).unwrap_or_else(|| task_session::derive_kind(&self.repo_path, self.use_worktree))
    }
    /// Task-session (v1) card whose session runs in a session directory with the inputs / deliverables contract.
    pub fn is_session_dir(&self) -> bool { self.task_session_version >= task_session::VERSION && self.kind() == SESSION_DIR }
    pub(crate) fn normalize(&mut self) { if task_session::normalize_kind(&self.workspace_kind).is_none() { self.workspace_kind = self.kind().into(); } }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionExecutionReceipt {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub runner_id: String,
    pub session_id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub link: Option<String>,
    pub repo_path: String,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub todo_moved: bool,
    pub app_opened: bool,
    pub executed_at: String,
    pub session_status: Option<String>,
    pub finished_at: Option<String>,
    pub result_summary: Option<String>,
    pub harvested_at: Option<String>,
    pub external_refs: Vec<String>,
    /// Commit the session's worktree branched from (pinned at execution / harvest; used by merge watch).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// Session branch tip at harvest time, so merge watch survives branch / worktree deletion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    /// Real git worktree directory, not the base ref.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    /// All git worktrees attached during this session (multi-repo `zeno_prepare_worktree` inventory tracking).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attached_worktrees: Vec<runners::managed_cli::AttachedWorktree>,
    /// Design-first phase: `design` → `design_ready` → (`dispatching`) → `implementing`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub design_phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub design_warning: Option<String>,
    /// Nonce of the last follow-up sent to the thread; the next harvest needs a reply after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_nonce: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nonce_sent_at: Option<String>,
    /// The card's own session directory prepared when it starts; harvest archives its
    /// `deliverables/`. Not the session's cwd when the card runs in a folder of the owner. Older cards may name that
    /// folder here: it is never archived (`projects::is_session_workspace`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_dir: Option<String>,
    /// Read-only `inputs/` directory outside the session's cwd, prepared at approval: code (`worktree` / `repo`)
    /// sessions with inputs, and session-directory cards that run in a folder of the owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs_dir: Option<String>,
    /// Archived deliverables manifest + `DELIVERY.md` status (download: `/api/deliverables/<domain>/<id>/<index>`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<TaskDelivery>,
    /// Set when M5 reclaim removed this card's session directory or worktree (`crate::reclaim`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_reclaimed_at: Option<String>,
    /// The `[参考资料]` block sent with the dispatch (memory, skills, local-skill hint; design §12), frozen for audit.
    /// Not shown on the card and never fed to reviewers or lesson drafting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_block: Option<String>,
    /// Follow-up turns sent so far (0: the first turn). A result belongs to the turn that was running when the runner
    /// was asked, so a slow answer about an earlier turn never settles the next one.
    #[serde(skip_serializing_if = "is_zero")]
    pub turn: u32,
    /// Workspace fingerprint before the first plan-only turn since the last approval, when there already were changes
    /// (`verify::design::plan_base`): only later changes break the "plan only" rule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub design_base: Option<String>,
}
fn is_zero(n: &u32) -> bool { *n == 0 }

impl SessionExecutionReceipt {
    pub fn session_failed(&self) -> bool {
        self.session_status
            .as_deref()
            .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "failed" | "error" | "cancelled"))
    }
    /// True only when a plan turn finished cleanly and is waiting for owner review (guards legacy failed `design_ready` cards).
    pub fn is_design_ready(&self) -> bool {
        self.design_phase.as_deref() == Some("design_ready") && !self.session_failed()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionProposal {
    pub id: String,
    pub kind: String,
    pub domain: String,
    pub todo_id: Option<String>,
    pub session_id: Option<String>,
    pub status: String,
    pub content_hash: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub payload: SessionProposalPayload,
    pub receipt: Option<SessionExecutionReceipt>,
    pub last_error: Option<String>,
    /// Original message ids (`wx3:` / `wx4:` / `om_` / `mail:`) the proposal was drafted from; used for dedup.
    pub source_ids: Vec<String>,
    /// Owner's optional reason when rejecting the card (feedback for lesson drafting, design §3.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reject_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected_at: Option<String>,
    /// Task group (`state/task_groups/<domain>/<gid>.json`) this card belongs to. Only on old records.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// Drafted in the all view without a domain: Zeno picked `domain` (design §14); `domain_reason` says why.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inferred_domain: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain_reason: Option<String>,
    /// Who started the card: `owner` or `chat_agent` (`auto` on old records). Not hashed; audit only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    /// The removed full-auto mode's state, kept so that old records load unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queued_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dequeued_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_stopped_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_inputs: Option<WaitingInputs>,
    /// Started by a chat turn as a sub-agent. Only on old records, see [`crate::dispatch::adopt`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spawn: Option<SpawnRef>,
    /// Reporting state of a card the owner started from Ask Zeno. Only on old records, see [`crate::dispatch::adopt`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_followup: Option<ChatFollowupRef>,
    /// The failed / cancelled card this one was re-created from. Only on old records. Not hashed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<String>,
    /// The session that started the to-do over: this one is no longer shown or continued.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
}

/// See [`ActionProposal::chat_followup`].
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChatFollowupRef {
    pub chat_session: String,
    /// When the report turn started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followup_at: Option<String>,
    /// The report reached the chat or fell back to a main-session notice.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reported: bool,
}

/// The chat turn that started a sub-agent.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SpawnRef {
    pub chat_session: String,
    pub run_id: String,
    /// When the batch's follow-up turn ran (set by the follow-up channel).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followup_at: Option<String>,
    /// The report reached the chat or fell back to a main-session notice.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reported: bool,
}

/// See [`ActionProposal::waiting_inputs`].
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WaitingInputs {
    /// WeChat files not downloaded yet (WeChat fetches a file only once the owner opens it).
    pub files: Vec<String>,
    /// Ambiguous attachments the owner has to pick on the card.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<String>,
    /// When the card was first held.
    pub since: String,
}

#[derive(Clone, Debug, Default)]
pub struct CreateSessionProposalInput {
    pub domain: String,
    pub todo_id: Option<String>,
    pub session_id: Option<String>,
    pub created_by: String,
    pub repo_hint: String,
    pub title: String,
    pub prompt: String,
    pub use_worktree: Option<bool>,
    pub base_ref: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: BTreeMap<String, String>,
    /// Set when the caller already resolved the model: provider / model / options are stored as given, with this source.
    pub model_source: Option<&'static str>,
    pub open_app: Option<bool>,
    pub move_todo_to_active: Option<bool>,
    pub reason: String,
    pub source_ids: Vec<String>,
    pub design_first: Option<bool>,
    /// Untrusted background chunks (todo details, quoted messages …) for the prompt's UNTRUSTED block.
    pub background: Vec<String>,
    pub acceptance: Vec<String>,
    pub inputs: Vec<InputRef>,
    /// `session_dir` forces the card's own session directory; anything else is derived from the target.
    pub workspace_kind: Option<String>,
}

fn some_val<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Value>, D::Error> { Value::deserialize(d).map(Some) }
#[derive(Default, Deserialize)] #[serde(default)]
pub(super) struct SessionParams {
    repo: Option<String>, pub(super) repo_path: Option<String>, pub(super) repo_name: Option<String>,
    pub(super) title: Option<String>, pub(super) prompt: Option<String>, pub(super) use_worktree: Option<bool>,
    pub(super) base_ref: Option<String>, pub(super) branch: Option<String>,
    #[serde(default, deserialize_with = "some_val")] pub(super) provider: Option<Value>,
    #[serde(default, deserialize_with = "some_val")] pub(super) model: Option<Value>,
    #[serde(default, deserialize_with = "some_val")] pub(super) model_options: Option<Value>,
    pub(super) open_app: Option<bool>, pub(super) move_todo_to_active: Option<bool>, pub(super) design_first: Option<bool>,
    pub(super) workspace_kind: Option<String>,
    #[serde(default, deserialize_with = "some_val")] pub(super) acceptance: Option<Value>,
    #[serde(default, deserialize_with = "some_val")] pub(super) inputs: Option<Value>,
    /// `[{key, attachment_id}]`: the owner's choice for ambiguous source attachments (`payload.source_attachments`).
    #[serde(default, deserialize_with = "some_val")] pub(super) attachment_picks: Option<Value>,
}
pub(super) struct ParsedSessionResult {
    pub(super) normalized_status: String, pub(super) finished_at: String, pub(super) latest_text: Option<String>,
    pub(super) link: Option<String>, pub(super) provider: Option<String>, pub(super) model: Option<String>, pub(super) branch: Option<String>,
    pub(super) worktree_path: Option<String>, pub(super) external_refs: Vec<String>,
}
