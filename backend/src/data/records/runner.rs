//! What a runner session is made of: its stored header, messages and events, the live snapshot, and the token checks.
use super::{chat::ReplyImage, task::{InputRef, SESSION_DIR}};
use crate::base::util::{self, check_token, trim_opt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::{Path, PathBuf}};

/// Host-agent environment variables stripped before launching an unbound task runner child process.
pub const RUNNER_STRIP_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CLAUDE_AGENT_SDK_VERSION",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_*",
    "ZENO_MCP_ACTOR",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    #[default]
    Idle,
    Completed,
    Failed,
    Cancelled,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Idle => "idle",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" | "working" | "in_progress" | "executing" | "queued" | "pending" | "waiting" | "preparing" | "starting" => Self::Running,
            "completed" | "done" | "succeeded" | "success" => Self::Completed,
            "failed" | "error" => Self::Failed,
            "cancelled" | "canceled" | "aborted" | "interrupted" | "rolled_back" => Self::Cancelled,
            _ => Self::Idle,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionMessage {
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<InputRef>,
    /// Who wrote a user message (`next_input::VIA_*`); `None` in sessions older than the field and for external runners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The predicted next input an assistant message ended with (taken out of `text`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<NextInput>,
    /// Local pictures an assistant message refers to, copied into the session's attachments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ReplyImage>,
    /// The owner may change this message and send it again. Set in views only, never stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub editable: bool,
    /// A user message that went into the turn while it ran, after the one that started it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub steer: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSnapshot {
    pub state: SessionState,
    /// The running turn needs an answer or an approval, given in the runner's own app (`link`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waiting_for_owner: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub messages: Vec<SessionMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<SessionProgress>,
}

pub fn valid_session_id(id: &str) -> bool {
    check_token(id, 4, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

pub fn valid_model_token(raw: &str) -> bool {
    check_token(raw, 1, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'[' | b']'))
}

pub fn valid_option_token(raw: &str) -> bool {
    check_token(raw, 1, 64, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn valid_runner_name(raw: &str) -> bool {
    check_token(raw, 1, 48, |b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SessionEvent {
    pub seq: u64,
    pub turn: u32,
    pub ts: String,
    /// `turn_start` | `tool_start` | `tool_done` | `text` | `thinking` | `error` | `retry` | `turn_end` | `rewind`
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// `rewind`: the turns from this one on were removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_turn: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionProgress {
    pub step_count: usize,
    pub active_steps: usize,
    pub completed_steps: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_seconds: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NextInput {
    pub kind: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachedWorktree {
    pub repo_path: String,
    pub worktree_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManagedSessionMeta {
    pub session_id: String,
    pub runner_id: String,
    pub workspace_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    /// Dedicated worktree path attached at startup or on-demand via `zeno_prepare_worktree` (keeps `workspace_path` stable as `cwd`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    /// All Git worktrees checked out in this session (supports multi-repo `zeno_prepare_worktree` without losing earlier receipts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attached_worktrees: Vec<AttachedWorktree>,
    pub workspace_kind: String,
    pub design_only: bool,
    pub use_worktree: bool,
    /// Explicit actor namespace (`"chat"` for Ask Zeno sessions, `None` for Todo/Task sessions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_mode: Option<String>,
    /// Explicit Ask Zeno `ChatSession` ID when `actor_mode == Some("chat")`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_user_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub model_options: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_session_id: Option<String>,
    pub state: SessionState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_pid: Option<u32>,
    pub turn_count: u32,
    pub started_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The owner named a merge, push or release in the current turn; otherwise its `git push` is locked.
    pub release_ok: bool,
}

impl ManagedSessionMeta {
    /// The one workspace the session belongs to.
    pub fn own_domain(&self) -> Option<&str> { self.domain.as_deref().map(str::trim).filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case("all")) }
    /// The card the session was started for.
    pub fn own_proposal(&self) -> Option<&str> { self.proposal_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) }

    pub fn is_chat(&self) -> bool {
        self.actor_mode.as_deref() == Some("chat")
            || self.chat_session_id.is_some()
            || self.session_id.starts_with("chat-")
    }

    /// The card's own directory when the session runs in a folder of the owner (`session_dir` with an external
    /// `inputs/`): it is outside the cwd, and `inputs/`, `deliverables/` and `DELIVERY.md` live there.
    pub fn own_session_dir(&self) -> Option<&Path> {
        if self.is_chat() || self.workspace_kind != SESSION_DIR { return None; }
        let dir = Path::new(trim_opt(self.inputs_dir.as_deref())?).parent()?;
        (dir.is_dir() && dir != Path::new(&self.workspace_path)).then_some(dir)
    }

    pub fn resolved_chat_session_id(&self) -> Option<&str> {
        self.chat_session_id
            .as_deref()
            .and_then(|s| trim_opt(Some(s)))
            .or_else(|| self.session_id.strip_prefix("chat-").and_then(|s| trim_opt(Some(s))))
    }

    /// Returns the primary attached Git worktree directory (either pre-created as `workspace_path` or lazily attached via
    /// `zeno_prepare_worktree` while `workspace_path` stays pinned as the session's `cwd`).
    pub fn effective_worktree_path(&self) -> Option<String> {
        self.worktree_path
            .clone()
            .or_else(|| self.use_worktree.then(|| self.workspace_path.clone()))
            .or_else(|| self.attached_worktrees.last().map(|w| w.worktree_path.clone()))
    }

    /// Returns all worktrees attached to this session (deduplicated, including legacy scalar fields).
    pub fn all_attached_worktrees(&self) -> Vec<AttachedWorktree> { self.attached_by(&canonical) }

    /// Whether a worktree is attached at all; does not touch the disk.
    pub(crate) fn has_attached_worktree(&self) -> bool { !self.attached_by(&|p| PathBuf::from(p)).is_empty() }

    pub(crate) fn attached_by(&self, canon: &dyn Fn(&str) -> PathBuf) -> Vec<AttachedWorktree> {
        let mut out = self.attached_worktrees.clone();
        if let (Some(rp), Some(wt)) = (
            self.repo_path.as_deref().and_then(|s| trim_opt(Some(s))),
            self.worktree_path
                .clone()
                .or_else(|| self.use_worktree.then(|| self.workspace_path.clone()))
                .and_then(|s| trim_opt(Some(&s)).map(str::to_string)),
        ) {
            let wt_canon = canon(&wt);
            if !out.iter().any(|item| canon(&item.worktree_path) == wt_canon) {
                out.push(AttachedWorktree {
                    repo_path: rp.to_string(),
                    worktree_path: wt,
                    branch: self.branch.clone(),
                    base_ref: self.base_ref.clone(),
                });
            }
        }
        out
    }

    /// Finds an existing live worktree directory already checked out for `repo_path` in this session.
    pub fn worktree_for_repo(&self, repo_path: &str) -> Option<AttachedWorktree> {
        let target = util::canonicalize(Path::new(repo_path)).unwrap_or_else(|_| PathBuf::from(repo_path));
        self.all_attached_worktrees().into_iter().rev().find(|item| {
            let cand = util::canonicalize(Path::new(&item.repo_path)).unwrap_or_else(|_| PathBuf::from(&item.repo_path));
            cand == target && Path::new(&item.worktree_path).is_dir()
        })
    }
}

pub(crate) fn canonical(path: &str) -> PathBuf { util::canonicalize(Path::new(path)).unwrap_or_else(|_| PathBuf::from(path)) }
