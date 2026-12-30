//! What messages are serialized and queued by.
use super::{card::{ActionProposal, valid_proposal_id}, runner::ManagedSessionMeta};
use crate::{base::util, data::artifacts};

/// What messages are serialized and queued by: a to-do (whichever session runs it now), or a session without a to-do.
/// A session linked to a to-do always resolves to the to-do, so both ways in share one queue.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Todo { domain: String, todo_id: String },
    Session { domain: String, proposal_id: String },
}

impl Scope {
    pub fn todo(domain: &str, todo_id: &str) -> Self { Self::Todo { domain: domain.into(), todo_id: todo_id.into() } }
    pub fn session(domain: &str, proposal_id: &str) -> Self { Self::Session { domain: domain.into(), proposal_id: proposal_id.into() } }

    /// The scope of an existing session.
    pub fn of(p: &ActionProposal) -> Self {
        match p.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(tid) => Self::todo(&p.domain, tid),
            None => Self::session(&p.domain, &p.id),
        }
    }

    /// Whose messages a stored runner session gets; `None` for one that belongs to no task.
    pub fn of_meta(meta: &ManagedSessionMeta) -> Option<Self> {
        let domain = meta.own_domain()?;
        non_empty(&meta.todo_id).map(|id| Self::todo(domain, id)).or_else(|| meta.own_proposal().map(|id| Self::session(domain, id)))
    }

    pub fn domain(&self) -> &str { match self { Self::Todo { domain, .. } | Self::Session { domain, .. } => domain } }
    pub fn todo_id(&self) -> Option<&str> { match self { Self::Todo { todo_id, .. } => Some(todo_id), _ => None } }
    pub fn proposal_id(&self) -> Option<&str> { match self { Self::Session { proposal_id, .. } => Some(proposal_id), _ => None } }

    /// File name of the scope's queue and locks; `None` for ids that do not belong in a path.
    pub(crate) fn stem(&self) -> Option<String> {
        if !util::valid_store_id(self.domain()) { return None; }
        match self {
            Self::Todo { domain, todo_id } => artifacts::valid_todo_id(todo_id).then(|| format!("todo__{domain}__{todo_id}")),
            Self::Session { domain, proposal_id } => valid_proposal_id(proposal_id).then(|| format!("session__{domain}__{proposal_id}")),
        }
    }

    /// `(kind, domain, id)` of a [`Scope::stem`], also when more follows (a file extension).
    pub(crate) fn split_stem(name: &str) -> Option<(&str, &str, &str)> {
        let (kind, rest) = name.split_once("__").filter(|(k, _)| matches!(*k, "todo" | "session"))?;
        rest.split_once("__").map(|(domain, id)| (kind, domain, id))
    }
}

fn non_empty(v: &Option<String>) -> Option<&str> { v.as_deref().map(str::trim).filter(|s| !s.is_empty()) }
