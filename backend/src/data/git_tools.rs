//! Local git: bounded, non-interactive commands, revision helpers and the snapshot of a real worktree (design §3.1): the
//! worktree directory via `git worktree list --porcelain`, base/head, the changed paths, the dirty tree and a content hash.
//! Also where task-session worktrees live and which Git directories outside a worktree belong to it.
use crate::base::{runtime, util::{self, Result, check_token}};
use chrono::{DateTime, Utc};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

pub(crate) const GIT_TIMEOUT_SECS: f64 = 15.0;

/// `GIT_NO_LAZY_FETCH`: partial clones must not reach the network for missing blobs during local checks.
pub(crate) fn git_env() -> BTreeMap<String, String> {
    [("GIT_TERMINAL_PROMPT", "0"), ("GIT_SSH_COMMAND", "ssh -oBatchMode=yes"), ("GIT_OPTIONAL_LOCKS", "0"), ("GCM_INTERACTIVE", "never"), ("GIT_NO_LAZY_FETCH", "1")]
        .into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

pub(crate) fn git_out(root: &Path, repo: &Path, args: &[&str], secs: f64) -> runtime::Output {
    let mut full = vec!["git".to_string(), "-C".into(), repo.to_string_lossy().into_owned()];
    full.extend(args.iter().map(|a| a.to_string()));
    runtime::run_with_env(root, &full, secs, None, None, &git_env(), &[])
}

pub(crate) fn git(root: &Path, repo: &Path, args: &[&str]) -> Option<String> {
    let out = git_out(root, repo, args, GIT_TIMEOUT_SECS);
    (out.code == 0).then_some(out.stdout)
}

pub(crate) fn safe_rev(rev: &str) -> bool {
    let t = rev.trim();
    !t.is_empty() && !t.starts_with('-') && !t.contains("..") && t.len() <= 255 && !t.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub(crate) fn is_hex_oid(s: &str) -> bool { matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()) }

/// Full commit id for a revision in `repo`, or `None` when it does not resolve to a commit.
pub fn rev_parse(root: &Path, repo: &Path, rev: &str) -> Option<String> {
    if !safe_rev(rev) || !repo.is_dir() { return None; }
    let out = git(root, repo, &["rev-parse", "--verify", "--quiet", &format!("{}^{{commit}}", rev.trim())])?;
    Some(out.trim().to_string()).filter(|s| is_hex_oid(s))
}

/// Fork point of `head` from `base` (used to pin a task session's base when only the base ref is known).
pub fn merge_base(root: &Path, repo: &Path, base: &str, head: &str) -> Option<String> {
    if !safe_rev(base) || !safe_rev(head) || !repo.is_dir() { return None; }
    Some(git(root, repo, &["merge-base", base.trim(), head.trim()])?.trim().to_string()).filter(|s| is_hex_oid(s))
}

/// Commit a session branch was created at: the oldest reflog entry of `refs/heads/<branch>` (worktrees share the
/// main repository's `logs/refs`), accepted only while it is still an ancestor of the branch tip. Falls back to
/// `merge-base(base_ref, branch)`; `None` when neither resolves. Runner-independent: it does not matter which
/// checkout the runner forked the worktree from.
pub fn branch_fork_point(root: &Path, repo: &Path, branch: &str, base_ref: Option<&str>) -> Option<String> {
    let b = branch.trim();
    if !valid_git_ref(b) || !repo.is_dir() { return None; }
    let full = format!("refs/heads/{b}");
    let tip = rev_parse(root, repo, &full)?;
    let created = git(root, repo, &["reflog", "show", "--format=%H", &full])
        .and_then(|out| out.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_string))
        .filter(|sha| is_hex_oid(sha))
        .filter(|sha| git_out(root, repo, &["merge-base", "--is-ancestor", sha, &tip], GIT_TIMEOUT_SECS).code == 0);
    created.or_else(|| base_ref.and_then(|base| merge_base(root, repo, base, &tip)))
}

pub(crate) fn parse_ts(raw: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw?.trim()).ok().map(|t| t.with_timezone(&Utc))
}

pub fn valid_git_ref(raw: &str) -> bool {
    let t = raw.trim();
    check_token(t, 1, 120, |b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
        && !t.starts_with('/')
        && !t.ends_with('/')
        && !t.contains("..")
        && !t.contains("//")
}

pub(crate) const GIT_SECS: f64 = 20.0;

const UNTRACKED_HASH_MAX: u64 = 1_000_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DirtyFile { pub path: String, pub code: String }

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub is_git: bool,
    pub head_sha: Option<String>,
    /// Paths that differ from the base: committed, uncommitted and untracked.
    pub files: Vec<String>,
    pub dirty: Vec<DirtyFile>,
    pub diff_hash: Option<String>,
}

impl Snapshot {
    pub fn changed_paths(&self) -> Vec<String> {
        let mut out = self.files.clone();
        for d in &self.dirty { if !out.contains(&d.path) { out.push(d.path.clone()); } }
        out
    }
    /// Nothing committed since base and nothing dirty.
    pub fn is_empty(&self) -> bool { self.files.is_empty() && self.dirty.is_empty() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorktreeEntry { pub path: PathBuf, pub head: Option<String>, pub branch: Option<String> }

pub struct SnapInput<'a> {
    pub repo_path: &'a Path,
    pub branch: Option<&'a str>,
    pub use_worktree: bool,
    pub base_ref: Option<&'a str>,
    pub base_sha: Option<&'a str>,
}

fn git_ok(root: &Path, dir: &Path, args: &[&str]) -> Result<String> {
    let out = git_out(root, dir, args, GIT_SECS);
    if out.code != 0 { return Err(format!("git {} 失败：{}", args.first().unwrap_or(&""), crate::base::util::redact(out.stderr.trim(), 200))); }
    Ok(out.stdout)
}

pub(crate) fn hex(raw: Option<&str>) -> Option<String> { raw.map(str::trim).filter(|s| is_hex_oid(s)).map(str::to_string) }

pub(crate) fn is_git_dir(p: &Path) -> bool { p.join(".git").exists() }

pub fn parse_worktree_porcelain(text: &str) -> Vec<WorktreeEntry> {
    let mut out = vec![];
    for block in text.split("\n\n") {
        let mut e = WorktreeEntry::default();
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") { e.path = PathBuf::from(p.trim()); }
            else if let Some(h) = line.strip_prefix("HEAD ") { e.head = hex(Some(h)); }
            else if let Some(b) = line.strip_prefix("branch ") { e.branch = Some(b.trim().trim_start_matches("refs/heads/").to_string()); }
        }
        if !e.path.as_os_str().is_empty() { out.push(e); }
    }
    out
}

/// Real directory of the worktree that has `branch` checked out (must exist and contain `.git`).
pub fn resolve_worktree_path(root: &Path, repo_path: &Path, branch: &str) -> Result<PathBuf> {
    if !valid_git_ref(branch) { return Err(format!("分支名无效：{branch}")); }
    if !repo_path.is_dir() { return Err(format!("仓库目录已不存在：{}", repo_path.display())); }
    let listing = git_ok(root, repo_path, &["worktree", "list", "--porcelain"])?;
    let hit = parse_worktree_porcelain(&listing).into_iter().find(|w| w.branch.as_deref() == Some(branch.trim()))
        .ok_or_else(|| format!("工作树已不存在：未找到检出分支 `{branch}` 的 git worktree（可能已被清理或分支已删除）"))?;
    if !hit.path.is_dir() || !is_git_dir(&hit.path) { return Err(format!("工作树已不存在：{}", hit.path.display())); }
    Ok(util::canonicalize(&hit.path).unwrap_or(hit.path))
}

fn parse_numstat_z(raw: &str) -> Vec<String> {
    raw.split('\0').filter(|r| !r.trim().is_empty()).filter_map(|rec| rec.trim_start_matches('\n').splitn(3, '\t').nth(2).map(str::to_string)).collect()
}

pub(crate) fn parse_status_z(raw: &str) -> Vec<DirtyFile> {
    raw.split('\0').filter(|r| r.len() > 3).map(|rec| DirtyFile { code: rec[..2].to_string(), path: rec[3..].to_string() }).collect()
}

/// Regular (non-symlink) file inside `dir`: neither the file nor any intermediate directory may be a symlink that
/// escapes the (canonical) directory, so the hash and the check-command detection never read outside the worktree.
pub fn safe_regular_file(dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|s| s == "..") { return None; }
    let p = dir.join(rel);
    if !fs::symlink_metadata(&p).ok()?.file_type().is_file() { return None; }
    let (canon_dir, canon) = (util::canonicalize(dir).ok()?, util::canonicalize(&p).ok()?);
    canon.starts_with(&canon_dir).then_some(p)
}

/// Contents of a small safe regular file (`None` when unsafe or larger than `max` bytes).
pub fn read_small(dir: &Path, rel: &str, max: u64) -> Option<Vec<u8>> {
    let p = safe_regular_file(dir, rel)?;
    if fs::metadata(&p).ok()?.len() > max { return None; }
    fs::read(p).ok()
}

/// Untracked entry digest: content hash for small files, size+mtime for large ones, link target for symlinks.
fn untracked_digest(wt: &Path, rel: &str) -> String {
    let p = wt.join(rel);
    let Ok(meta) = fs::symlink_metadata(&p) else { return "missing".into() };
    if meta.file_type().is_symlink() { return format!("link:{}", fs::read_link(&p).map(|t| t.to_string_lossy().into_owned()).unwrap_or_default()); }
    if let Some(b) = read_small(wt, rel, UNTRACKED_HASH_MAX) { return util::sha256(b, 16); }
    let mtime = meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    format!("size:{}:{mtime}", meta.len())
}

fn content_hash(root: &Path, wt: &Path, head: &str, dirty: &[DirtyFile]) -> Result<String> {
    let tracked = git_ok(root, wt, &["diff", "--no-ext-diff", "--no-color", "HEAD"])?;
    let mut material = format!("{head}\n{tracked}\n");
    for d in dirty.iter().filter(|d| d.code == "??") { material.push_str(&format!("?? {} {}\n", d.path, untracked_digest(wt, &d.path))); }
    Ok(util::sha256(material, 24))
}

pub fn snapshot(root: &Path, inp: &SnapInput) -> Result<Snapshot> {
    let repo = inp.repo_path;
    if !repo.is_dir() { return Err(format!("仓库目录已不存在：{}", repo.display())); }
    if !is_git_dir(repo) { return Ok(Snapshot::default()); }
    let branch = inp.branch.map(str::trim).filter(|b| !b.is_empty());
    let wt = match (inp.use_worktree, branch) {
        (true, Some(b)) => resolve_worktree_path(root, repo, b)?,
        (true, None) => return Err("会话开启了 worktree 但未记录分支名，无法定位真实工作树".into()),
        (false, b) => {
            if let Some(b) = b {
                let cur = git_out(root, repo, &["symbolic-ref", "--short", "-q", "HEAD"], GIT_SECS).stdout.trim().to_string();
                if cur != b { return Err(format!("主仓库当前检出 `{cur}`，与会话分支 `{b}` 不一致，已拒绝验证（避免测错分支）")); }
            }
            util::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf())
        }
    };
    let head = hex(Some(&git_ok(root, &wt, &["rev-parse", "HEAD"])?)).ok_or("无法解析 HEAD 提交")?;
    let base = hex(inp.base_sha)
        .or_else(|| inp.base_ref.and_then(|b| merge_base(root, &wt, b, &head)))
        // Never fall back to HEAD: that would report committed work as "no change" (false T0).
        .ok_or("无法确定会话基线提交（base_sha / base_ref 均缺失），无法核验本次改动")?;
    // Working tree vs base: committed + uncommitted tracked changes in one pass.
    let mut files = parse_numstat_z(&git_ok(root, &wt, &["diff", "--numstat", "-z", "--no-renames", "--no-ext-diff", &base])?);
    let dirty = parse_status_z(&git_ok(root, &wt, &["status", "--porcelain=v1", "-z", "-uall", "--no-renames"])?);
    for d in dirty.iter().filter(|d| d.code == "??") { if !files.contains(&d.path) { files.push(d.path.clone()); } }
    let diff_hash = Some(content_hash(root, &wt, &head, &dirty)?);
    Ok(Snapshot { is_git: true, head_sha: Some(head), files, dirty, diff_hash })
}

/// Root directory for Zeno-managed task-session git worktrees.
pub fn default_worktree_root(root: &Path) -> PathBuf {
    if cfg!(test) {
        root.join("worktrees")
    } else {
        crate::data::mcp_binding::state_dir().join("worktrees")
    }
}

/// Per-session pre-authorized directory `<default_worktree_root>/<session_id>` where `zeno_prepare_worktree`
/// checks out branches on demand without restarting the running CLI process.
pub fn session_worktree_slot(root: &Path, session_id: &str) -> PathBuf {
    default_worktree_root(root).join(session_id)
}

/// External Git metadata dirs referenced by a git worktree's `.git` file (`commondir`, plus its
/// per-worktree `gitdir` if not nested inside `commondir`). Skips dirs inside `workspace` and
/// (when `workspace` is outside `root`) dirs inside Zeno's data root. Empty for normal repos and plain dirs.
pub fn worktree_git_dirs(root: &Path, workspace: &Path) -> Vec<PathBuf> {
    let dot_git = workspace.join(".git");
    if !dot_git.is_file() { return vec![]; }
    let Ok(raw) = fs::read_to_string(&dot_git) else { return vec![]; };
    let Some(target_raw) = raw.trim().strip_prefix("gitdir:").map(str::trim).filter(|s| !s.is_empty()) else {
        return vec![];
    };
    let git_dir_raw = {
        let p = PathBuf::from(target_raw);
        if p.is_absolute() { p } else { workspace.join(p) }
    };
    let git_dir = crate::base::util::canonicalize(&git_dir_raw).unwrap_or(git_dir_raw);
    let common_dir = fs::read_to_string(git_dir.join("commondir")).ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let p = PathBuf::from(s);
            let joined = if p.is_absolute() { p } else { git_dir.join(p) };
            crate::base::util::canonicalize(&joined).unwrap_or(joined)
        });
    let root_canon = crate::base::util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let ws_canon = crate::base::util::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let fence_root = !ws_canon.starts_with(&root_canon);
    let mut dirs: Vec<PathBuf> = vec![];
    let mut push_ext = |p: PathBuf| {
        if !p.is_dir() || p.starts_with(&ws_canon) { return; }
        if fence_root && p.starts_with(&root_canon) { return; }
        if dirs.iter().any(|d| p.starts_with(d)) { return; }
        dirs.push(p);
    };
    if let Some(common) = common_dir {
        push_ext(common);
    }
    push_ext(git_dir);
    dirs
}

/// Git metadata directories (`.git` directory or linked `commondir` + `gitdir`) of `repo_path`,
/// fenced against exposing `root` when `repo_path` lives outside `root`.
pub fn repo_git_dirs(root: &Path, repo_path: &Path) -> Vec<PathBuf> {
    let dot_git = repo_path.join(".git");
    if dot_git.is_dir() {
        let root_canon = crate::base::util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let repo_canon = crate::base::util::canonicalize(repo_path).unwrap_or_else(|_| repo_path.to_path_buf());
        let git_canon = crate::base::util::canonicalize(&dot_git).unwrap_or(dot_git);
        if !repo_canon.starts_with(&root_canon) && git_canon.starts_with(&root_canon) {
            return vec![];
        }
        return vec![git_canon];
    }
    worktree_git_dirs(root, repo_path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::Command;


    pub(crate) fn g(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@e", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"])
            .args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Repo with one commit on main plus a worktree on `branch` (returns (repo, worktree, base_sha)).
    pub(crate) fn repo_with_worktree(base: &Path, branch: &str) -> (PathBuf, PathBuf, String) {
        let repo = base.join("repo");
        fs::create_dir_all(repo.join("src")).unwrap();
        g(&repo, &["init", "-q"]);
        fs::write(repo.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
        fs::write(repo.join("README.md"), "hi\n").unwrap();
        g(&repo, &["add", "-A"]);
        g(&repo, &["commit", "-q", "-m", "init"]);
        let base_sha = g(&repo, &["rev-parse", "HEAD"]);
        let wt = base.join("wt");
        g(&repo, &["worktree", "add", "-q", "-b", branch, &wt.to_string_lossy(), "main"]);
        (repo, fs::canonicalize(&wt).unwrap(), base_sha)
    }

    #[test]
    fn parses_porcelain_blocks() {
        let txt = "worktree /r\nHEAD 1111111111111111111111111111111111111111\nbranch refs/heads/main\n\nworktree /w\nHEAD 2222222222222222222222222222222222222222\nbranch refs/heads/zeno/fix-a\n\nworktree /d\nHEAD 3333333333333333333333333333333333333333\ndetached\n";
        let e = parse_worktree_porcelain(txt);
        assert_eq!(e.len(), 3);
        assert_eq!((e[1].path.to_str(), e[1].branch.as_deref()), (Some("/w"), Some("zeno/fix-a")));
        assert!(e[2].branch.is_none() && e[0].head.is_some());
    }

    #[test]
    fn snapshot_handles_t0_dirty_committed_and_deleted_worktree() {
        let tmp = util::test_root();
        let r = tmp.path();
        let (repo, wt, base) = repo_with_worktree(r, "zeno/fix-a");
        let inp = SnapInput { repo_path: &repo, branch: Some("zeno/fix-a"), use_worktree: true, base_ref: Some("main"), base_sha: Some(&base) };
        let s0 = snapshot(r, &inp).unwrap();
        assert!(s0.is_empty() && resolve_worktree_path(r, &repo, "zeno/fix-a").unwrap() == wt);

        fs::write(wt.join("src/lib.rs"), "pub fn a() { let _x = 1; }\npub fn b() {}\n").unwrap();
        fs::write(wt.join("notes.txt"), "one\ntwo\n").unwrap();
        let s1 = snapshot(r, &inp).unwrap();
        assert!(!s1.is_empty() && s1.dirty.len() == 2 && s1.dirty.iter().any(|d| d.code == "??" && d.path == "notes.txt"));
        assert_eq!(s1.files, ["src/lib.rs", "notes.txt"]);
        assert_ne!(s1.diff_hash, s0.diff_hash);

        g(&wt, &["add", "-A"]);
        g(&wt, &["commit", "-q", "-m", "fix"]);
        let s2 = snapshot(r, &SnapInput { base_sha: None, ..inp }).unwrap();
        assert!(s2.dirty.is_empty() && s2.files.len() == 2 && s2.head_sha != s0.head_sha);

        // An untracked link pointing outside the worktree counts as a change.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(r.join("repo/README.md"), wt.join("leak")).unwrap();
            let s3 = snapshot(r, &inp).unwrap();
            assert!(s3.files.iter().any(|f| f == "leak"), "{:?}", s3.files);
        }

        g(&repo, &["worktree", "remove", "--force", &wt.to_string_lossy()]);
        assert!(snapshot(r, &inp).unwrap_err().contains("工作树已不存在"));
    }

    #[test]
    fn non_worktree_session_requires_matching_branch_and_plain_dirs_are_not_git() {
        let tmp = util::test_root();
        let r = tmp.path();
        let (repo, _wt, _) = repo_with_worktree(r, "zeno/fix-b");
        let inp = SnapInput { repo_path: &repo, branch: Some("other"), use_worktree: false, base_ref: None, base_sha: None };
        assert!(snapshot(r, &inp).unwrap_err().contains("不一致"));
        assert!(snapshot(r, &SnapInput { branch: Some("main"), ..inp }).unwrap_err().contains("基线"), "no HEAD fallback");
        let head = g(&repo, &["rev-parse", "HEAD"]);
        assert!(snapshot(r, &SnapInput { branch: Some("main"), base_sha: Some(&head), ..inp }).unwrap().is_empty());
        // Committed work on a non-worktree session is seen once the base is pinned (no false T0).
        fs::write(repo.join("README.md"), "changed\n").unwrap();
        g(&repo, &["commit", "-qam", "direct"]);
        assert_eq!(snapshot(r, &SnapInput { branch: Some("main"), base_sha: Some(&head), ..inp }).unwrap().files.len(), 1);
        // Intermediate directory symlink escaping the dir is refused.
        #[cfg(unix)]
        {
            let outside = r.join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("secret.txt"), "k").unwrap();
            std::os::unix::fs::symlink(&outside, repo.join("cfg")).unwrap();
            assert!(safe_regular_file(&repo, "cfg/secret.txt").is_none() && safe_regular_file(&repo, "README.md").is_some());
        }
        let plain = r.join("plain");
        fs::create_dir_all(&plain).unwrap();
        let s = snapshot(r, &SnapInput { repo_path: &plain, branch: None, use_worktree: false, base_ref: None, base_sha: None }).unwrap();
        assert!(!s.is_git && s.is_empty());
    }
}
