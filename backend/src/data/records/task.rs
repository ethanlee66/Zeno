//! Inputs, deliverables and check results of a task session, and the names its workspace kinds and models are stored under.
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const WORKTREE: &str = "worktree";
pub const REPO: &str = "repo";
pub const SESSION_DIR: &str = "session_dir";
/// Payload version `crate::engines::task_session` writes (0 = drafted before task sessions).
pub const VERSION: u32 = 1;

pub const INPUT_CHAT: &str = "chat_attachment";
pub const INPUT_LOCAL: &str = "local_file";
/// A collected attachment of a source message (`state/attachments/<card domain>/…`, design §11).
pub const INPUT_SOURCE: &str = "source_attachment";
/// A file of another card of the same task group. Only on the review cards of old groups; never resolved any more.
pub const INPUT_GROUP: &str = "group_deliverable";
/// `source_kind` of a file the owner added on the workbench.
pub const KIND_UPLOAD: &str = "upload";

/// One input material of a card: an Ask Zeno upload (`session` + `id`), a file on the owner's machine (`path`) or
/// a collected source-message attachment (`source_id` + `attachment_id`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct InputRef {
    /// `chat_attachment` | `local_file`
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// Display name (also the base of the file name under `inputs/`).
    pub name: String,
    pub size: u64,
    /// `source_attachment`: the message id (`mail:` / `om_` / `wx3:` / `wx4:`) and the file's sha256.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub attachment_id: String,
    /// `source_attachment`: `mail` | `feishu` | `wechat` (derived from `source_id`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_kind: String,
    /// Added automatically from the todo's source messages (owner can remove it).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// Third-party file from a message (always true for `source_attachment`); shown separately at approval.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub third_party: bool,
    /// `group_deliverable`: the task group, the child card whose archive holds the file and its manifest index
    /// (`attachment_id` then carries the manifest sha256, verified again when copied).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proposal: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub index: usize,
    /// `group_deliverable` from a child card of another domain of the same group (design §14): shown as a badge at
    /// approval; `source_domain` is that child's domain.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cross_domain: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_domain: String,
}

fn is_zero(n: &usize) -> bool { *n == 0 }

impl InputRef {
    /// Added to a message by the owner, on the workbench or from a chat; not collected from a source message.
    pub fn is_owner_file(&self) -> bool { self.kind == INPUT_CHAT || self.source_kind == KIND_UPLOAD }
    pub fn same_source(&self, o: &InputRef) -> bool {
        if self.kind == INPUT_GROUP { return o.kind == INPUT_GROUP && self.group == o.group && self.proposal == o.proposal && self.index == o.index; }
        self.kind == o.kind && self.session == o.session && self.id == o.id && self.path == o.path && self.source_id == o.source_id && self.attachment_id == o.attachment_id
    }
    pub fn source_attachment(source_id: &str, attachment_id: &str) -> Self {
        Self { kind: INPUT_SOURCE.into(), source_id: source_id.trim().into(), attachment_id: attachment_id.trim().into(), ..Default::default() }
    }
}

/// A source-message attachment of a card that is not an input (yet): `pending_pick` (ambiguous match: the owner
/// picks one candidate at approval) or `unavailable` (with a reason). Display only; never copied.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AttachmentNote {
    /// Stable key (approval picks reference it).
    pub key: String,
    pub source_id: String,
    pub source_kind: String,
    pub name: String,
    pub size: u64,
    /// `pending_pick` | `unavailable`
    pub status: String,
    /// Unavailable: `too_large` | `over_limit` | `not_found` | `unsupported` | `redaction_mode` | `expired`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<Candidate>,
}

/// One archived (or listed-only) file of a session's `deliverables/`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DeliveryFile {
    /// 1-based position in the manifest; the download API only accepts this.
    pub index: usize,
    /// Path relative to `deliverables/`.
    pub name: String,
    pub size: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    /// `false` ⇒ over the file / size cap: listed, not copied (not downloadable).
    pub stored: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub suspected_secret: bool,
}

/// Harvest result of a session-directory card, stored on the receipt (`receipt.delivery`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TaskDelivery {
    /// Whether the session wrote `DELIVERY.md` (missing ⇒ "not delivered as agreed").
    pub delivery_md: bool,
    pub files: Vec<DeliveryFile>,
    pub stored_bytes: u64,
    /// Files listed but not archived (over 50 files or the size cap).
    pub overflow: usize,
    /// Symlinks, devices, hidden and other non-regular entries that were skipped.
    pub ignored: usize,
    pub archived_at: String,
    /// Manifest version: 0 = first harvest, +1 per re-archive after a rework round. Files are replaced; earlier
    /// manifests stay in the archive as `manifest.r<N>.json` for audit.
    pub round: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_draft_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_draft_error: Option<String>,
}

pub fn normalize_kind(raw: &str) -> Option<&'static str> {
    match raw.trim() { "worktree" => Some(WORKTREE), "repo" => Some(REPO), "session_dir" => Some(SESSION_DIR), _ => None }
}

/// Kind of a card that has no stored `workspace_kind` (design §1: `repo.is_git && use_worktree`).
pub fn derive_kind(repo_path: &str, use_worktree: bool) -> &'static str {
    if use_worktree { WORKTREE } else if !repo_path.trim().is_empty() && Path::new(repo_path).join(".git").exists() { REPO } else { SESSION_DIR }
}

/// One candidate of an ambiguous match (all candidates are stored; only the picked one is copied into a session).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Candidate { pub attachment_id: String, pub name: String, pub size: u64, pub time: String }

/// What the harvest observed about code/config changes and verification evidence for a completed turn.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Verification {
    /// Whether this turn produced code/config changes (git diff or file-editing tool records).
    pub code_changed: bool,
    /// Sample of changed file paths observed (capped), for follow-up reporting context.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<String>,
    /// Whether verifiable verification commands and observed pass results were found.
    pub verified: bool,
    /// Concise extracted verification evidence lines (commands + observed results), surviving truncation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

pub const EXPLICIT: &str = "explicit";
pub const RUNNER_DEFAULT: &str = "runner_default";
