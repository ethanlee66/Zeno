//! What the lead of a crew goes on with in a fresh engine session (`docs/design/crews.md` §4.6): one small file per crew,
//! written by `crate::ask::crew_handover`.
use crate::{base::util::{self, Result}, data::records::chat::ChatSession};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handover {
    pub at: String,
    pub text: String,
    /// `seq` of the last message it covers, and the `at` of that message.
    pub upto: i64,
    pub upto_at: String,
    /// The engine session that ends with it: the next turn does not resume this one. Empty: there was none.
    pub replaces: String,
}

/// No member has a dot in its id, so this is no member's file.
fn path(root: &Path, crew: &str) -> PathBuf { root.join("state/crews").join(crew).join("lead.handover.json") }

/// The caller holds [`super::lock`].
pub(crate) fn write(root: &Path, crew: &str, handover: &Handover) -> Result<()> { util::write_typed(&path(root, crew), handover) }

/// The handover and how many of the messages in `lead`, the lead's topic as loaded, it covers. `None` also when the
/// owner went back past the end of it: what it tells may be undone.
pub(crate) fn valid(root: &Path, crew: &str, lead: &ChatSession) -> Option<(Handover, usize)> {
    let h: Handover = util::read_typed(&path(root, crew)).ok().flatten()?;
    let covered = usize::try_from(h.upto).ok()?.checked_sub(lead.archived_count)?;
    let last = lead.messages.get(covered.checked_sub(1)?)?;
    (last.at == h.upto_at).then_some((h, covered))
}
