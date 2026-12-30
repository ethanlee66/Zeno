//! Task sessions (`state/proposals/<domain>/<id>.json`): what a session was started with and how it went. The directory
//! and the word "proposal" are from the time when each one was a card the owner approved; such cards still load.

mod create;
pub mod design;
mod draft;
pub mod feishu_replies;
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

use crate::{
    card_store::{proposal_lock, read_domain_proposals, read_proposal, save_proposal, update_proposal},
    records::card::{
        APPROVED_BY_CHAT_AGENT, APPROVED_BY_OWNER, ActionProposal, CREATED_BY_TODO_ADE, KIND_TASK_SESSION,
        SessionExecutionReceipt,
        SessionProposalPayload, parse_model_options_value, valid_proposal_id,
    },
};

pub use create::{create_session_proposal, suggest_branch_name};
pub use followup::{
    attach_proposal_worktree, open_session, stop_session_api, todo_attachments_api, todo_remove_upload_api,
};
pub use harvest::{harvest_finished_sessions, harvest_stream_completion, notify_session_finished};
pub use model::CreateSessionProposalInput;
pub use prompt::{read_design_plan, read_session_summary, reference_block};
pub use records::{
    annotate_session_live, compute_content_hash, list, slim_for_phone, todo_session_summaries,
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
    is_recent,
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

/// Executed, unharvested sessions older than this are no longer harvested (nor counted as running).
pub(crate) const SESSION_LIVE_WINDOW_DAYS: i64 = 7;
#[cfg(test)]
thread_local! {
    /// Cards [`notify_session_finished`] would have notified on this thread (tests; nothing is sent under test).
    pub(crate) static FINISHED_NOTICES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}
