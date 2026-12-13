//! Real-worktree snapshot (design §3.1): resolves the session's git worktree directory via
//! `git worktree list --porcelain`, pins base/head, and collects diff stats, the dirty tree and a content hash.
//! All git calls go through `merge_watch::git_out` (bounded, non-interactive env).
use crate::{merge_watch::{git_out, is_hex_oid}, util::{self, Result}};
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}};

const GIT_SECS: f64 = 20.0;
const LOCKFILES: &[&str] = &["Cargo.lock", "package-lock.json", "pnpm-lock.yaml", "yarn.lock", "bun.lockb", "poetry.lock", "go.sum", "Gemfile.lock", "composer.lock"];
const UNTRACKED_HASH_MAX: u64 = 1_000_000;
/// Untracked files larger than this are never read (line counts / reviewer diff); only their size is used.
const UNTRACKED_READ_MAX: u64 = 512 * 1024;
const UNTRACKED_MAX_FILES: usize = 400;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FileStat { pub path: String, pub insertions: Option<u64>, pub deletions: Option<u64> }

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DirtyFile { pub path: String, pub code: String }

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DiffStats { pub files: Vec<FileStat>, pub total_files: usize, pub insertions: u64, pub deletions: u64 }

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub worktree_path: PathBuf,
    pub is_git: bool,
    pub base_sha: Option<String>,
    pub head_sha: Option<String>,
    pub diff: DiffStats,
    pub dirty: Vec<DirtyFile>,
    pub diff_hash: Option<String>,
}
impl Snapshot {
    pub fn changed_paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.diff.files.iter().map(|f| f.path.clone()).collect();
        for d in &self.dirty { if !out.contains(&d.path) { out.push(d.path.clone()); } }
        out
    }
    /// T0: nothing committed since base and nothing dirty.
    pub fn is_empty(&self) -> bool { self.diff.files.is_empty() && self.dirty.is_empty() }
    pub fn changed_lines(&self) -> u64 { self.diff.insertions + self.diff.deletions }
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
    if out.code != 0 { return Err(format!("git {} 失败：{}", args.first().unwrap_or(&""), crate::events::redact(out.stderr.trim(), 200))); }
    Ok(out.stdout)
}
fn hex(raw: Option<&str>) -> Option<String> { raw.map(str::trim).filter(|s| is_hex_oid(s)).map(str::to_string) }
fn is_git_dir(p: &Path) -> bool { p.join(".git").exists() }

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
    if !crate::runners::valid_git_ref(branch) { return Err(format!("分支名无效：{branch}")); }
    if !repo_path.is_dir() { return Err(format!("仓库目录已不存在：{}", repo_path.display())); }
    let listing = git_ok(root, repo_path, &["worktree", "list", "--porcelain"])?;
    let hit = parse_worktree_porcelain(&listing).into_iter().find(|w| w.branch.as_deref() == Some(branch.trim()))
        .ok_or_else(|| format!("工作树已不存在：未找到检出分支 `{branch}` 的 git worktree（可能已被清理或分支已删除）"))?;
    if !hit.path.is_dir() || !is_git_dir(&hit.path) { return Err(format!("工作树已不存在：{}", hit.path.display())); }
    Ok(fs::canonicalize(&hit.path).unwrap_or(hit.path))
}

fn parse_numstat_z(raw: &str) -> Vec<FileStat> {
    raw.split('\0').filter(|r| !r.trim().is_empty()).filter_map(|rec| {
        let mut parts = rec.trim_start_matches('\n').splitn(3, '\t');
        let (ins, del, path) = (parts.next()?, parts.next()?, parts.next()?);
        Some(FileStat { path: path.to_string(), insertions: ins.parse().ok(), deletions: del.parse().ok() })
    }).collect()
}
pub(crate) fn parse_status_z(raw: &str) -> Vec<DirtyFile> {
    raw.split('\0').filter(|r| r.len() > 3).map(|rec| DirtyFile { code: rec[..2].to_string(), path: rec[3..].to_string() }).collect()
}

/// Regular (non-symlink) file inside `dir`: neither the file nor any intermediate directory may be a symlink that
/// escapes the (canonical) directory, so the reviewer, hash and gate planner never read outside the worktree.
pub fn safe_regular_file(dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|s| s == "..") { return None; }
    let p = dir.join(rel);
    if !fs::symlink_metadata(&p).ok()?.file_type().is_file() { return None; }
    let (canon_dir, canon) = (fs::canonicalize(dir).ok()?, fs::canonicalize(&p).ok()?);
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

/// Current worktree content hash (head + tracked diff + untracked contents); used to detect mid-run changes.
pub fn current_diff_hash(root: &Path, wt: &Path) -> Option<String> {
    let head = hex(Some(&git_ok(root, wt, &["rev-parse", "HEAD"]).ok()?))?;
    let dirty = parse_status_z(&git_ok(root, wt, &["status", "--porcelain=v1", "-z", "-uall", "--no-renames"]).ok()?);
    content_hash(root, wt, &head, &dirty).ok()
}

pub fn snapshot(root: &Path, inp: &SnapInput) -> Result<Snapshot> {
    let repo = inp.repo_path;
    if !repo.is_dir() { return Err(format!("仓库目录已不存在：{}", repo.display())); }
    if !is_git_dir(repo) {
        return Ok(Snapshot { worktree_path: fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf()), ..Default::default() });
    }
    let branch = inp.branch.map(str::trim).filter(|b| !b.is_empty());
    let wt = match (inp.use_worktree, branch) {
        (true, Some(b)) => resolve_worktree_path(root, repo, b)?,
        (true, None) => return Err("会话开启了 worktree 但未记录分支名，无法定位真实工作树".into()),
        (false, b) => {
            if let Some(b) = b {
                let cur = git_out(root, repo, &["symbolic-ref", "--short", "-q", "HEAD"], GIT_SECS).stdout.trim().to_string();
                if cur != b { return Err(format!("主仓库当前检出 `{cur}`，与会话分支 `{b}` 不一致，已拒绝验证（避免测错分支）")); }
            }
            fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf())
        }
    };
    let head = hex(Some(&git_ok(root, &wt, &["rev-parse", "HEAD"])?)).ok_or("无法解析 HEAD 提交")?;
    let base = hex(inp.base_sha)
        .or_else(|| inp.base_ref.and_then(|b| crate::merge_watch::merge_base(root, &wt, b, &head)))
        // Never fall back to HEAD: that would report committed work as "no change" (false T0).
        .ok_or("无法确定会话基线提交（base_sha / base_ref 均缺失），无法核验本次改动")?;
    // Working tree vs base: committed + uncommitted tracked changes in one pass.
    let mut files = parse_numstat_z(&git_ok(root, &wt, &["diff", "--numstat", "-z", "--no-renames", "--no-ext-diff", &base])?);
    let dirty = parse_status_z(&git_ok(root, &wt, &["status", "--porcelain=v1", "-z", "-uall", "--no-renames"])?);
    for (i, d) in dirty.iter().filter(|d| d.code == "??").enumerate() {
        if !files.iter().any(|f| f.path == d.path) {
            let lines = (i < UNTRACKED_MAX_FILES).then(|| read_small(&wt, &d.path, UNTRACKED_READ_MAX)).flatten().map(|b| b.iter().filter(|c| **c == b'\n').count() as u64);
            files.push(FileStat { path: d.path.clone(), insertions: lines, deletions: Some(0) });
        }
    }
    let (insertions, deletions) = files.iter().fold((0, 0), |(i, d), f| (i + f.insertions.unwrap_or(0), d + f.deletions.unwrap_or(0)));
    let diff_hash = Some(content_hash(root, &wt, &head, &dirty)?);
    Ok(Snapshot {
        worktree_path: wt, is_git: true, base_sha: Some(base), head_sha: Some(head),
        diff: DiffStats { total_files: files.len(), files, insertions, deletions }, dirty, diff_hash,
    })
}

/// Bounded unified diff (working tree vs base, incl. untracked text files) for the zero-context reviewer.
/// Lockfiles and oversized files are skipped and listed.
pub fn unified_diff(root: &Path, snap: &Snapshot, max_total: usize, max_file: usize) -> (String, Vec<String>) {
    let (mut out, mut skipped) = (String::new(), vec![]);
    let Some(base) = snap.base_sha.as_deref().filter(|_| snap.is_git) else { return (out, skipped) };
    let wt = &snap.worktree_path;
    let raw = git_out(root, wt, &["diff", "--no-ext-diff", "--no-color", "--no-renames", base], GIT_SECS).stdout;
    let push = |name: &str, chunk: &str, out: &mut String, skipped: &mut Vec<String>| {
        let base_name = name.rsplit('/').next().unwrap_or(name);
        if LOCKFILES.contains(&base_name) { skipped.push(format!("{name}（锁文件）")); }
        else if chunk.len() > max_file { skipped.push(format!("{name}（单文件 diff 过大）")); }
        else if out.len() + chunk.len() > max_total { skipped.push(format!("{name}（超出总体积预算）")); }
        else { out.push_str(chunk); if !chunk.ends_with('\n') { out.push('\n'); } }
    };
    for chunk in raw.split("diff --git ").filter(|c| !c.trim().is_empty()) {
        let name = chunk.lines().next().and_then(|l| l.split(" b/").last()).unwrap_or("?").trim().to_string();
        push(&name, &format!("diff --git {chunk}"), &mut out, &mut skipped);
    }
    for d in snap.dirty.iter().filter(|d| d.code == "??").take(UNTRACKED_MAX_FILES) {
        match read_small(wt, &d.path, max_file as u64).and_then(|b| String::from_utf8(b).ok()) {
            Some(text) => {
                let body: String = text.lines().map(|l| format!("+{l}\n")).collect();
                push(&d.path, &format!("--- /dev/null（未追踪新文件）\n+++ b/{}\n{body}", d.path), &mut out, &mut skipped);
            }
            None => skipped.push(format!("{}（未追踪：二进制/过大/符号链接/不可读）", d.path)),
        }
    }
    (out, skipped)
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
        assert!(s0.is_empty() && s0.worktree_path == wt && s0.base_sha.as_deref() == Some(base.as_str()));

        fs::write(wt.join("src/lib.rs"), "pub fn a() { let _x = 1; }\npub fn b() {}\n").unwrap();
        fs::write(wt.join("notes.txt"), "one\ntwo\n").unwrap();
        let s1 = snapshot(r, &inp).unwrap();
        assert!(!s1.is_empty() && s1.dirty.len() == 2 && s1.dirty.iter().any(|d| d.code == "??" && d.path == "notes.txt"));
        assert_eq!((s1.diff.total_files, s1.diff.insertions), (2, 4));
        assert_ne!(s1.diff_hash, s0.diff_hash);
        let (diff, skipped) = unified_diff(r, &s1, 40_000, 20_000);
        assert!(diff.contains("pub fn b()") && diff.contains("+two") && skipped.is_empty());

        g(&wt, &["add", "-A"]);
        g(&wt, &["commit", "-q", "-m", "fix"]);
        let s2 = snapshot(r, &SnapInput { base_sha: None, ..inp }).unwrap();
        assert!(s2.dirty.is_empty() && s2.diff.total_files == 2 && s2.base_sha.as_deref() == Some(base.as_str()) && s2.head_sha != s0.head_sha);
        assert_eq!(current_diff_hash(r, &wt), s2.diff_hash);

        // Symlinks are never read (untracked link pointing outside the worktree).
        std::os::unix::fs::symlink(r.join("repo/README.md"), wt.join("leak")).unwrap();
        let s3 = snapshot(r, &inp).unwrap();
        let (_, skipped) = unified_diff(r, &s3, 40_000, 20_000);
        assert!(skipped.iter().any(|s| s.starts_with("leak")));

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
        assert_eq!(snapshot(r, &SnapInput { branch: Some("main"), base_sha: Some(&head), ..inp }).unwrap().diff.total_files, 1);
        // Intermediate directory symlink escaping the dir is refused.
        let outside = r.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "k").unwrap();
        std::os::unix::fs::symlink(&outside, repo.join("cfg")).unwrap();
        assert!(safe_regular_file(&repo, "cfg/secret.txt").is_none() && safe_regular_file(&repo, "README.md").is_some());
        let plain = r.join("plain");
        fs::create_dir_all(&plain).unwrap();
        let s = snapshot(r, &SnapInput { repo_path: &plain, branch: None, use_worktree: false, base_ref: None, base_sha: None }).unwrap();
        assert!(!s.is_git && s.is_empty());
    }
}
