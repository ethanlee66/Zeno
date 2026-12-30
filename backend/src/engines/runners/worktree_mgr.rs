//! Zeno-managed Git worktrees for standalone CLI task runners (`manages_worktree == false`).
//! Created under `<state_dir>/worktrees/<repo-slug>/<branch-slug>-<short-id>` using hardened git env.
use super::{trim_opt, valid_git_ref};
use crate::{
    base::{events::redact, runtime, util::Result},
    data::git_tools::{default_worktree_root, git_env, git_out, session_worktree_slot},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const WORKTREE_ADD_TIMEOUT_SECS: f64 = 90.0;
const GIT_META_TIMEOUT_SECS: f64 = 5.0;

static WT_SEQ: AtomicU64 = AtomicU64::new(1);

/// Non-interactive git env for `worktree add`: keeps prompt/lock hardening from `git_env()`,
/// but allows promisor lazy-fetch so blobless partial clones (`--filter=blob:none`) can check out
/// refs whose blobs are not yet in the local object store.
fn worktree_add_env() -> BTreeMap<String, String> {
    let mut env = git_env();
    env.remove("GIT_NO_LAZY_FETCH");
    env
}

fn slug(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= max_len { break; }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() { "task".into() } else { trimmed }
}

fn short_suffix() -> String {
    let n = WT_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = chrono::Utc::now().timestamp_millis() as u64;
    format!("{:06x}", (ts ^ (n.wrapping_mul(2654435761))) & 0x00ff_ffff)
}

/// Creates a dedicated git worktree for a task session and returns `(worktree_path, branch)`.
pub fn create_worktree(
    root: &Path,
    repo_path: &Path,
    base_ref: Option<&str>,
    branch: Option<&str>,
    title: &str,
) -> Result<(PathBuf, String)> {
    create_worktree_inner(root, None, repo_path, base_ref, branch, title)
}

/// Creates a dedicated git worktree inside `<default_worktree_root>/<session_id>/` and returns `(worktree_path, branch)`.
pub fn create_worktree_in_slot(
    root: &Path,
    session_id: &str,
    repo_path: &Path,
    base_ref: Option<&str>,
    branch: Option<&str>,
    title: &str,
) -> Result<(PathBuf, String)> {
    if !super::valid_session_id(session_id) {
        return Err("session_id 格式无效".into());
    }
    create_worktree_inner(root, Some(session_id), repo_path, base_ref, branch, title)
}

fn create_worktree_inner(
    root: &Path,
    session_slot: Option<&str>,
    repo_path: &Path,
    base_ref: Option<&str>,
    branch: Option<&str>,
    title: &str,
) -> Result<(PathBuf, String)> {
    if !repo_path.is_dir() {
        return Err(format!("目标仓库目录不存在：{}", repo_path.display()));
    }
    let base = trim_opt(base_ref).unwrap_or("HEAD");
    if !valid_git_ref(base) {
        return Err(format!("基线分支名格式无效：{base}"));
    }
    let suffix = short_suffix();
    let mut branch_name = match trim_opt(branch) {
        Some(b) => {
            if !valid_git_ref(b) { return Err(format!("新分支名格式无效：{b}")); }
            b.to_string()
        }
        None => format!("zeno/{}-{suffix}", slug(title, 28)),
    };
    let absent = |name: &str| git_out(root, repo_path, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{name}")], GIT_META_TIMEOUT_SECS).code == 1;
    // A name Zeno makes is the same for every session of a to-do; an earlier one may still hold it.
    let mut branch_was_absent = absent(&branch_name);
    if !branch_was_absent && branch_name.starts_with("zeno/") {
        branch_name = format!("{branch_name}-{suffix}");
        branch_was_absent = absent(&branch_name);
    }
    let repo_slug = repo_path.file_name().and_then(|n| n.to_str()).map(|s| slug(s, 32)).unwrap_or_else(|| "repo".into());
    let dir_name = format!("{}-{suffix}", slug(&branch_name, 36));
    let wt_dir = match session_slot {
        Some(sid) => session_worktree_slot(root, sid).join(&dir_name),
        None => default_worktree_root(root).join(&repo_slug).join(&dir_name),
    };
    if let Some(parent) = wt_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建 worktree 父目录失败：{e}"))?;
    }
    let repo_str = repo_path.to_string_lossy().into_owned();
    let wt_str = wt_dir.to_string_lossy().into_owned();
    let args = runtime::strings(&["git", "-C", &repo_str, "worktree", "add", "-b", &branch_name, &wt_str, base]);
    let out = runtime::run_with_env(
        root,
        &args,
        WORKTREE_ADD_TIMEOUT_SECS,
        None,
        None,
        &worktree_add_env(),
        &["GIT_NO_LAZY_FETCH"],
    );
    if out.code != 0 {
        // Git may create the branch and then fail mid-checkout (e.g. network error on a partial clone): roll back the
        // orphan so retrying the card does not collide with it.
        if branch_was_absent {
            let _ = git_out(root, repo_path, &["branch", "-D", "--", &branch_name], GIT_META_TIMEOUT_SECS);
        }
        let detail = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
        return Err(format!("创建 git worktree 失败：{}", redact(detail, 260)));
    }
    Ok((wt_dir, branch_name))
}

/// Best-effort rollback of a worktree and branch that `create_worktree` just created when session
/// startup fails before any worker runs (so retrying the same card does not collide on the branch).
pub fn rollback_fresh_worktree(root: &Path, repo_path: &Path, wt_dir: &Path, branch: &str) {
    let wt_str = wt_dir.to_string_lossy().into_owned();
    let _ = git_out(root, repo_path, &["worktree", "remove", "--force", &wt_str], GIT_META_TIMEOUT_SECS);
    let _ = git_out(root, repo_path, &["branch", "-D", "--", branch], GIT_META_TIMEOUT_SECS);
}
