//! What a member learned in earlier jobs (`docs/design/crews.md` §4.5): one small file per member, written by
//! `crate::ask::crew_notes`. Its next new session gets the notes; the owner can delete them.
use super::lock;
use crate::base::util::{self, Result, iso_now};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Notes kept, the newest ones; and so many texts the owner deleted.
const KEPT: usize = 20;
pub(crate) const TEXT_MAX_CHARS: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note { pub id: String, pub at: String, pub text: String }

impl Note {
    pub(crate) fn new(text: &str) -> Self {
        let at = iso_now();
        Self { id: format!("n_{}", util::sha256(format!("{at}|{text}"), 10)), at, text: text.into() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// Oldest first.
    pub notes: Vec<Note>,
    /// Texts the owner deleted: they are not learned again.
    pub removed: Vec<String>,
}

/// Both ids were checked when the crew was saved; neither has a dot, so this is no other member's file.
fn path(root: &Path, crew: &str, member: &str) -> PathBuf { root.join("state/crews").join(crew).join(format!("{member}.notes.json")) }

pub fn read(root: &Path, crew: &str, member: &str) -> Notes { util::read_typed(&path(root, crew, member)).ok().flatten().unwrap_or_default() }

/// Without the oldest when there are too many. The caller holds [`lock`].
pub(crate) fn write(root: &Path, crew: &str, member: &str, mut all: Notes) -> Result<()> {
    all.notes.drain(..all.notes.len().saturating_sub(KEPT));
    all.removed.drain(..all.removed.len().saturating_sub(KEPT));
    util::write_typed(&path(root, crew, member), &all)
}

/// The owner deletes a note; one that is gone already is fine. Returns what is left.
pub(crate) fn remove(root: &Path, crew: &str, member: &str, id: &str) -> Result<Vec<Note>> {
    let _config = lock(root)?;
    let mut all = read(root, crew, member);
    let Some(at) = all.notes.iter().position(|n| n.id == id) else { return Ok(all.notes) };
    let gone = all.notes.remove(at);
    all.removed.push(gone.text);
    let left = all.notes.clone();
    write(root, crew, member, all)?;
    Ok(left)
}

/// Of a member that was removed. A later one may get the same id.
pub(super) fn forget(root: &Path, crew: &str, member: &str) { let _ = std::fs::remove_file(path(root, crew, member)); }
