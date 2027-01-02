//! The input that creates a task session, its request parameters, and a parsed result.
use crate::data::records::task::InputRef;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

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
    /// The repository's plan-first rule is dealt with: an earlier session of the same job had it, or nothing is changed.
    pub design_settled: bool,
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
    /// See [`CreateSessionProposalInput::design_settled`].
    pub(super) design_settled: bool,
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
