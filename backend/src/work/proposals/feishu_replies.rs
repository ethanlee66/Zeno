//! The owner's earlier Feishu replies that may close an open to-do, as the sync collected them
//! ([`crate::channels::sync::feishu::history`]). To-dos an agent is working on are left out, which only the sessions know.
use crate::{
    base::{feishu_ids::SELF_CACHE, sources::Collector, util::{self, s}},
    data::todos::Todo,
    channels::sync::{cfg_bool, feishu::history::{Candidate, Pass, enabled, path}},
};
use std::path::Path;

/// Revalidate at dispatch, including edits made since collection. Read-only:
/// only sync (under sync.lock) advances the checkpoint.
pub(crate) fn pending(root: &Path, col: &Collector, todos: &[Todo]) -> Vec<Candidate> {
    if !enabled(col) {
        return vec![];
    }
    let Ok(Some(pass)) = util::read_typed::<Pass>(&path(root, col)) else { return vec![] };
    if pass.pending.is_empty() {
        return vec![];
    }
    let profile = s(&col.config["profile"]);
    let key = if profile.trim().is_empty() { "default" } else { profile.trim() };
    let owner = s(&util::read_json(&root.join(SELF_CACHE))[key]["open_id"]);
    if !owner.is_empty() && pass.owner != util::sha256(owner.trim(), 32) {
        return vec![];
    }
    pass.pending
        .into_iter()
        .filter(|c| {
            (c.row["chat_type"] != "p2p" || cfg_bool(&col.config, "collect_recent_messages", true))
                && todos.iter().any(|t| c.matches(t))
                && super::active_session_for_todo(root, &col.domain, &c.todo_id).is_none()
        })
        .collect()
}
