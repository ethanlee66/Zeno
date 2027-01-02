//! Child topics and dispatch records as stored in the conversation database (`crate::work::dispatch_records` changes them).
use super::{crew::CrewStep, scope::Scope, task::{InputRef, Verification}};
use serde::{Deserialize, Serialize};

/// What a child topic shows: a to-do (whichever session runs it), or one session. Neither id is set while a new topic
/// waits for its turn: its session is created when it starts.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Target {
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
}

impl Target {
    pub fn of(scope: &Scope) -> Self {
        Self { domain: scope.domain().into(), todo_id: scope.todo_id().map(str::to_string), proposal_id: scope.proposal_id().map(str::to_string) }
    }
    pub fn scope(&self) -> Option<Scope> {
        match (&self.todo_id, &self.proposal_id) {
            (Some(t), _) => Some(Scope::todo(&self.domain, t)),
            (None, Some(p)) => Some(Scope::session(&self.domain, p)),
            _ => None,
        }
    }
}

/// "This session is listed under that chat topic", without any content of its own. One per target: dispatching to it
/// from another topic moves it there.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Child {
    pub id: String,
    pub target: Target,
    /// Chat session id of the topic it is listed under.
    pub parent_chat: String,
    pub title: String,
    pub created_at: String,
    pub last_dispatch_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden_at: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waits for a free slot.
    #[default]
    Waiting,
    /// Waits in its session's own queue, behind the running turn.
    Queued,
    Sending,
    Running,
    /// The plan is ready for the owner's approval.
    NeedsOwner,
    Completed,
    Failed,
    NotStarted,
    /// Stopped or recalled by the owner.
    Stopped,
    /// The owner cut in with a message of their own.
    Superseded,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting", Self::Queued => "queued", Self::Sending => "sending", Self::Running => "running",
            Self::NeedsOwner => "needs_owner", Self::Completed => "completed", Self::Failed => "failed",
            Self::NotStarted => "not_started", Self::Stopped => "stopped", Self::Superseded => "superseded",
        }
    }
    /// Nothing more happens to the record.
    pub fn ended(self) -> bool { !matches!(self, Self::Waiting | Self::Queued | Self::Sending | Self::Running) }
    /// The owner may have the same message sent once more.
    pub fn retryable(self) -> bool { matches!(self, Self::Failed | Self::NotStarted | Self::Stopped) }
}

/// How the session of a new topic is created once it is its turn.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NewTopic {
    /// Git repository; the session always gets a worktree of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Plain folder: named in the instructions, the session runs in its own directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub acceptance: Vec<String>,
}

/// One message Ask Zeno sent to a session, followed until that turn ends and is reported.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Dispatch {
    pub id: String,
    pub child_id: String,
    pub message: String,
    pub plan_only: bool,
    /// The topic that hears about the result; `run_id` is the batch.
    pub chat_session: String,
    pub run_id: String,
    /// Number within the batch, from 1: the report uses the numbers the owner saw.
    pub index: usize,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_session_id: Option<String>,
    /// The session and the turn of it (`SessionExecutionReceipt::turn`) that work on this message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<InputRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<NewTopic>,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The turn's conclusion, saved when it ended: the session's own summary is overwritten by its next turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// The next line the session itself suggested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Git change fingerprint before a follow-up turn started, so earlier turns' edits are not blamed on this turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_change_mark: Option<String>,
    /// Code/config change and verification evidence snapshot captured when this turn was harvested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification: Option<Verification>,
    /// When the turn that reports it started. Set without `reported`: the report was cut off by a restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followup_at: Option<String>,
    pub reported: bool,
    /// The record that repeats this one; each can be retried once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retried_by: Option<String>,
    /// Work of a crew's member (`crate::work::crews`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crew: Option<CrewStep>,
}
