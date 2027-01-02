//! What the owner and a member said to each other before, and besides, its work (`docs/design/crews.md` §7): one small
//! file per member. What came of it is in the member's duty; this is only shown, and read again for the next answer.
use crate::base::util::{self, Result, iso_now};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Messages kept, the newest ones.
const KEPT: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub at: String,
    /// The owner's words; otherwise the member's answer.
    pub owner: bool,
    pub text: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File { lines: Vec<Line> }

fn dir(root: &Path, crew: &str) -> PathBuf { root.join("state/crews").join(crew) }
/// Both ids were checked when the crew was saved, so they are fit for a path.
fn path(root: &Path, crew: &str, member: &str) -> PathBuf { dir(root, crew).join(format!("{member}.json")) }

pub fn read(root: &Path, crew: &str, member: &str) -> Vec<Line> {
    util::read_typed::<File>(&path(root, crew, member)).ok().flatten().unwrap_or_default().lines
}

/// Notes a message and its answer; the caller holds `crate::data::crews::lock`.
pub(crate) fn add(root: &Path, crew: &str, member: &str, asked: &str, answer: &str) -> Result<()> {
    let mut lines = read(root, crew, member);
    let at = iso_now();
    lines.extend([(true, asked), (false, answer)].map(|(owner, text)| Line { at: at.clone(), owner, text: text.into() }));
    lines.drain(..lines.len().saturating_sub(KEPT));
    util::write_typed(&path(root, crew, member), &File { lines })
}

/// Of one member, or everything kept of the whole crew. A later crew may get the same id.
pub(super) fn forget(root: &Path, crew: &str, member: Option<&str>) {
    let _ = match member { Some(m) => std::fs::remove_file(path(root, crew, m)), None => std::fs::remove_dir_all(dir(root, crew)) };
}
