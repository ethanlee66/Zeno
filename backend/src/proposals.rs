//! Task sessions (`state/proposals/<domain>/<id>.json`): what a session was started with and how it went. The directory
//! and the word "proposal" are from the time when each one was a card the owner approved; such cards still load.

mod cache;
mod create;
mod draft;
mod followup;
mod harvest;
mod message_model;
mod model;
mod prompt;
mod records;
mod rewind;
mod settle;
mod speaker;
mod start;
mod stream;
mod todo_ade;
#[cfg(test)]
mod tests;

pub use create::{create_session_proposal, suggest_branch_name};
pub use followup::{
    attach_proposal_worktree, open_session, stop_session_api, todo_attachments_api, todo_remove_upload_api,
};
pub use harvest::{harvest_finished_sessions, harvest_stream_completion, notify_session_finished};
pub use model::{
    APPROVED_BY_CHAT_AGENT, APPROVED_BY_OWNER, ActionProposal, ChatFollowupRef, CreateSessionProposalInput,
    SessionExecutionReceipt, SessionProposalPayload, SpawnRef, WaitingInputs,
};
pub use prompt::{read_design_plan, read_session_summary, reference_block};
pub use records::{
    annotate_session_live, compute_content_hash, list, read_proposal, todo_session_summaries, valid_proposal_id,
};
pub use rewind::mark_editable;
pub use settle::harvest_one_with_hooks;
pub(crate) use settle::{after_harvest, harvest_and_enqueue};
pub(crate) use rewind::rewind_refusal;
pub use stream::{
    SessionStreamTarget, active_session, active_session_for_todo, resolve_session_stream_target, session_events_api,
};
pub use todo_ade::todo_ade_send_direct;
#[cfg(test)]
pub use followup::todo_ade_send;
pub(crate) use create::default_worktree_base_ref;
pub(crate) use followup::followup_session_as;
pub(crate) use message_model::model_changed;
pub(crate) use harvest::{harvest_probed, harvest_target, probe_session};
pub(crate) use prompt::design_plan_path;
pub(crate) use records::{
    is_recent, parse_model_options_value, proposal_lock, read_domain_proposals, save_proposal, update_proposal,
};
pub(crate) use speaker::{Relay, Speaker};
pub(crate) use start::{discard_proposal, start_record};
pub(crate) use todo_ade::{instruction_of, reusable_session, todo_ade_send_as, with_default_model};
#[cfg(test)]
pub(crate) use followup::followup_session;
#[cfg(test)]
pub(crate) use prompt::build_session_prompt;
#[cfg(test)]
pub(crate) use start::start_as_owner;

pub const KIND_TASK_SESSION: &str = "task_session";
pub const CREATED_BY_AUTO_TRIAGE: &str = "auto_triage";
/// Sub-topics Ask Zeno opened for a new piece of work (`crate::dispatch`).
pub const CREATED_BY_DISPATCH: &str = "zeno_dispatch";
/// Inline Todo ADE workbench session started directly from a todo's composer (`/api/proposals/session/todo-send`).
pub const CREATED_BY_TODO_ADE: &str = "todo_ade";
/// Executed, unharvested sessions older than this are no longer harvested (nor counted as running).
pub(crate) const SESSION_LIVE_WINDOW_DAYS: i64 = 7;
#[cfg(test)]
thread_local! {
    /// Cards [`notify_session_finished`] would have notified on this thread (tests; nothing is sent under test).
    pub(crate) static FINISHED_NOTICES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}
