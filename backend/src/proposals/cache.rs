//! Parsed proposal files of one domain, re-read only when a file changes.
use super::ActionProposal;
use crate::perf_cache::{FileStamp, load_json_dir_cached};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

static PROPOSALS_CACHE: LazyLock<Mutex<HashMap<PathBuf, (FileStamp, ActionProposal)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn load_domain_proposals_cached(dir: &Path) -> Vec<ActionProposal> {
    load_json_dir_cached::<ActionProposal, ActionProposal>(dir, &PROPOSALS_CACHE, |mut p| {
        p.payload.normalize();
        Some(p)
    })
}
