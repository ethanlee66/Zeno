//! What a session's code is compared with (`docs/design/code-changes.md` §2).
use super::{git, places::Origin};
use crate::{data::git_tools::{branch_fork_point, is_hex_oid, merge_base}, work::worktrees::canonical};
use std::{collections::{HashMap, HashSet}, path::Path};

/// From `base` to the working tree, or to the commit `end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Range { pub base: String, pub end: Option<String> }

pub struct Head { pub sha: String, pub branch: Option<String> }

/// The checkout at `dir`; `None` when git cannot read it.
pub fn head(root: &Path, dir: &Path) -> Option<Head> {
    let out = git(root, dir, &["rev-parse", "--show-toplevel", "HEAD", "--symbolic-full-name", "HEAD"])?;
    let mut lines = out.lines().map(str::trim_end);
    let (top, sha, full) = (lines.next()?, lines.next()?, lines.next()?);
    // A broken `.git` makes git answer for a repository further up.
    (canonical(Path::new(top)) == dir && is_hex_oid(sha)).then(|| Head { sha: sha.into(), branch: full.strip_prefix("refs/heads/").map(str::to_string) })
}

pub fn is_ancestor(root: &Path, dir: &Path, old: &str, new: &str) -> bool {
    git(root, dir, &["merge-base", "--is-ancestor", old, new]).is_some()
}

/// A branch the work may be merged into, and its commit.
#[derive(Clone, Debug)]
pub struct Target { pub name: String, pub sha: String }

/// The existing branches the work may go to, best first, each commit once.
pub fn targets(root: &Path, dir: &Path, base_ref: Option<&str>, branch: Option<&str>) -> Vec<Target> {
    let mut names: Vec<String> = vec![];
    for name in [base_ref.unwrap_or(""), "origin/main", "origin/master", "origin/HEAD"] {
        let name = name.trim().trim_start_matches("refs/heads/").trim_start_matches("refs/remotes/");
        let local = name.strip_prefix("origin/").unwrap_or(name);
        // A commit id is where the work started, not where it goes: that is `base_sha`'s part. Its own upstream is no target.
        if local.is_empty() || name == "HEAD" || name.starts_with('-') || Some(local) == branch || is_hex_oid(local) { continue; }
        for full in [format!("refs/remotes/{name}"), format!("refs/heads/{name}"), format!("refs/heads/{local}")] {
            if !names.contains(&full) { names.push(full); }
        }
    }
    let mut args = vec!["for-each-ref", "--format=%(refname) %(objectname) %(symref)"];
    args.extend(names.iter().map(String::as_str));
    let out = git(root, dir, &args).unwrap_or_default();
    let found: HashMap<&str, (&str, &str)> = out.lines().filter_map(|l| {
        let mut f = l.split(' ');
        Some((f.next()?, (f.next()?, f.next().unwrap_or(""))))
    }).collect();
    let short = |full: &str| full.trim_start_matches("refs/heads/").trim_start_matches("refs/remotes/").trim_start_matches("origin/").to_string();
    let mut seen = HashSet::new();
    names.iter().filter_map(|full| {
        let (sha, symref) = found.get(full.as_str())?;
        let name = short(if symref.is_empty() { full } else { symref });
        (Some(name.as_str()) != branch && is_hex_oid(sha) && seen.insert(*sha)).then(|| Target { name, sha: sha.to_string() })
    }).collect()
}

/// The target that lacks the fewest commits of `head`, and where the two parted.
pub fn nearest(root: &Path, dir: &Path, targets: Vec<Target>, head: &str) -> Option<(String, Target)> {
    let mut counted: Vec<(u64, Target)> = targets.into_iter().filter_map(|t| {
        let n = git(root, dir, &["rev-list", "--count", &format!("{}..{head}", t.sha)])?.trim().parse().ok()?;
        Some((n, t))
    }).collect();
    counted.sort_by_key(|(n, _)| *n);
    counted.into_iter().find_map(|(_, t)| Some((merge_base(root, dir, &t.sha, head)?, t)))
}

/// Commit the session started from: the recorded one while it is still behind `tip`, else where the branch was created.
pub fn started_at(root: &Path, repo: &Path, origin: &Origin, branch: Option<&str>, tip: &str) -> Option<String> {
    origin.base_sha.clone().filter(|b| is_ancestor(root, repo, b, tip))
        .or_else(|| branch_fork_point(root, repo, branch?, origin.base_ref.as_deref()).filter(|b| is_ancestor(root, repo, b, tip)))
}

/// The part of a session that worked in the repository itself. What the owner does there after the session is not the
/// session's: its commits end with the last turn. Without a usable start an ended session's part cannot be told apart.
pub fn in_place(root: &Path, dir: &Path, base_sha: Option<&str>, ended_at: Option<&str>, head: &str) -> Option<Range> {
    let base = base_sha.filter(|b| is_ancestor(root, dir, b, head)).map(str::to_string);
    let Some(at) = ended_at else { return Some(Range { base: base.unwrap_or_else(|| head.into()), end: None }) };
    let base = base?;
    let last = git(root, dir, &["rev-list", "-1", "--first-parent", &format!("--before={at}"), head])?.trim().to_string();
    if last == head { return Some(Range { base, end: None }); }
    is_hex_oid(&last).then_some(Range { base, end: Some(last) })
}
