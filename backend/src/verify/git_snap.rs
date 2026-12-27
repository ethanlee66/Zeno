//! Real-worktree snapshot (design §3.1): resolves the session's git worktree directory via
//! `git worktree list --porcelain`, pins base/head, and collects the changed paths, the dirty tree and a content hash.
//! All git calls go through `merge_watch::git_out` (bounded, non-interactive env).
use crate::{merge_watch::{git_out, is_hex_oid}, util::{self, Result}};
use std::{fs, path::{Path, PathBuf}};

const GIT_SECS: f64 = 20.0;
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
        .or_else(|| inp.base_ref.and_then(|b| crate::merge_watch::merge_base(root, &wt, b, &head)))
        // Never fall back to HEAD: that would report committed work as "no change" (false T0).
        .ok_or("无法确定会话基线提交（base_sha / base_ref 均缺失），无法核验本次改动")?;
    // Working tree vs base: committed + uncommitted tracked changes in one pass.
    let mut files = parse_numstat_z(&git_ok(root, &wt, &["diff", "--numstat", "-z", "--no-renames", "--no-ext-diff", &base])?);
    let dirty = parse_status_z(&git_ok(root, &wt, &["status", "--porcelain=v1", "-z", "-uall", "--no-renames"])?);
    for d in dirty.iter().filter(|d| d.code == "??") { if !files.contains(&d.path) { files.push(d.path.clone()); } }
    let diff_hash = Some(content_hash(root, &wt, &head, &dirty)?);
    Ok(Snapshot { is_git: true, head_sha: Some(head), files, dirty, diff_hash })
}

/// Lightweight git change summary across a single proposal's worktree(s) / repo.
/// Only queries `HEAD`, `diff --name-only -z --no-renames`, and `status --porcelain=v1 -z -uall --no-renames`;
/// dirty/untracked files use `symlink_metadata` (`mtime + len`) without `--numstat` or reading file contents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProposalChanges {
    pub files: Vec<String>,
    pub fingerprint: Option<String>,
}

fn git_readonly(root: &Path, dir: &Path, args: &[&str]) -> Option<String> {
    let mut full = vec!["-c", "core.fsmonitor=false", "--literal-pathspecs"];
    full.extend(args);
    let out = git_out(root, dir, &full, GIT_SECS);
    (out.code == 0).then_some(out.stdout)
}

fn parse_name_only_z(raw: &str) -> Vec<String> {
    raw.split('\0').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn metadata_stamp(dir: &Path, rel: &str) -> String {
    let Ok(meta) = fs::symlink_metadata(dir.join(rel)) else { return "missing".into() };
    let mtime = meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    format!("{}:{mtime}", meta.len())
}

fn light_dir_changes(
    root: &Path,
    wt: &Path,
    repo: &Path,
    branch: Option<&str>,
    base_ref: Option<&str>,
    base_sha: Option<&str>,
) -> Option<(Vec<String>, Vec<String>)> {
    if !wt.is_dir() || !is_git_dir(wt) { return None; }
    let head = hex(git_readonly(root, wt, &["rev-parse", "HEAD"]).as_deref())?;
    let base = hex(base_sha)
        .or_else(|| base_ref.and_then(|b| crate::merge_watch::merge_base(root, wt, b, &head)))
        .or_else(|| branch.and_then(|b| crate::merge_watch::branch_fork_point(root, repo, b, base_ref)))?;
    let mut files = parse_name_only_z(&git_readonly(root, wt, &["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", &base])?);
    let dirty = parse_status_z(&git_readonly(root, wt, &["status", "--porcelain=v1", "-z", "-uall", "--no-renames"])?);
    for d in dirty.iter().filter(|d| d.code == "??") {
        if !files.contains(&d.path) { files.push(d.path.clone()); }
    }
    if files.is_empty() && dirty.is_empty() { return Some((vec![], vec![])); }
    let id = util::sha256(wt.to_string_lossy().as_bytes(), 12);
    let mut stamps = Vec::with_capacity(files.len() + dirty.len() + 1);
    stamps.push(format!("{id}:H:{head}"));
    for f in &files { stamps.push(format!("{id}:F:{f}")); }
    for d in &dirty { stamps.push(format!("{id}:D:{}:{}:{}", d.code, d.path, metadata_stamp(wt, &d.path))); }
    Some((files, stamps))
}

struct LightTarget {
    wt: PathBuf,
    repo: PathBuf,
    branch: Option<String>,
    base_ref: Option<String>,
    base_sha: Option<String>,
}

/// Collects changed paths and a lightweight content-free fingerprint across all git directories recorded on `p`.
/// Zero git subprocesses are spawned when the session has no git repository / worktree.
pub fn proposal_changes(root: &Path, p: &crate::proposals::ActionProposal) -> ProposalChanges {
    let Some(r) = p.receipt.as_ref() else { return ProposalChanges::default() };
    fn clean(v: Option<&str>) -> Option<&str> { v.map(str::trim).filter(|s| !s.is_empty()) }
    let canon = |raw: &str| {
        let p = util::expand_home(raw.trim());
        util::canonicalize(&p).unwrap_or(p)
    };
    let mut targets: Vec<LightTarget> = Vec::new();
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

    if !r.repo_path.trim().is_empty() {
        let repo = canon(&r.repo_path);
        if repo.is_dir() && is_git_dir(&repo) {
            let branch = clean(r.branch.as_deref()).map(str::to_string);
            let base_ref = clean(r.worktree.as_deref()).map(str::to_string);
            let base_sha = hex(r.base_sha.as_deref());
            let recorded_wt = clean(r.worktree_path.as_deref()).map(canon);
            let is_wt = p.payload.use_worktree || recorded_wt.as_ref().is_some_and(|w| *w != repo);
            let wt = if is_wt {
                recorded_wt
                    .filter(|w| w.is_dir() && is_git_dir(w))
                    .or_else(|| branch.as_deref().and_then(|b| resolve_worktree_path(root, &repo, b).ok()))
            } else {
                // Direct-edit in-place repository: keep branch guard when a branch was pinned.
                let ok = branch.as_deref().is_none_or(|b| {
                    git_readonly(root, &repo, &["symbolic-ref", "--short", "-q", "HEAD"])
                        .is_some_and(|cur| cur.trim() == b)
                });
                ok.then(|| repo.clone())
            };
            if let Some(wt) = wt && seen.insert(wt.clone()) {
                targets.push(LightTarget { wt, repo, branch, base_ref, base_sha });
            }
        }
    }

    for a in r.attached_worktrees.iter().rev() {
        if a.repo_path.trim().is_empty() || a.worktree_path.trim().is_empty() { continue; }
        let (repo, wt) = (canon(&a.repo_path), canon(&a.worktree_path));
        if repo == wt || !wt.is_dir() || !is_git_dir(&wt) || !seen.insert(wt.clone()) { continue; }
        targets.push(LightTarget {
            wt,
            repo,
            branch: clean(a.branch.as_deref()).map(str::to_string),
            base_ref: clean(a.base_ref.as_deref()).map(str::to_string),
            base_sha: None,
        });
    }

    if targets.is_empty() { return ProposalChanges::default(); }

    let mut files = Vec::new();
    let mut stamps = Vec::new();
    for t in targets {
        let Some((f, s)) = light_dir_changes(root, &t.wt, &t.repo, t.branch.as_deref(), t.base_ref.as_deref(), t.base_sha.as_deref()) else { continue };
        for path in f {
            if !files.contains(&path) { files.push(path); }
        }
        stamps.extend(s);
    }
    stamps.sort();
    let fingerprint = (!stamps.is_empty()).then(|| util::sha256(stamps.join("\n"), 24));
    ProposalChanges { files, fingerprint }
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

    #[test]
    fn proposal_changes_tracks_worktree_commits_and_large_untracked_metadata_without_reading_content() {
        use crate::proposals::{ActionProposal, SessionExecutionReceipt, SessionProposalPayload};
        let tmp = util::test_root();
        let r = tmp.path();
        let (repo, wt, base) = repo_with_worktree(r, "zeno/light-fp");

        // Non-git proposal produces empty summary without spawning git.
        let non_git = ActionProposal {
            id: "p_plain".into(),
            domain: "work".into(),
            receipt: Some(SessionExecutionReceipt { repo_path: String::new(), ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(proposal_changes(r, &non_git), ProposalChanges::default());

        let prop = ActionProposal {
            id: "p_wt".into(),
            domain: "work".into(),
            payload: SessionProposalPayload {
                repo_path: repo.to_string_lossy().into_owned(),
                use_worktree: true,
                ..Default::default()
            },
            receipt: Some(SessionExecutionReceipt {
                repo_path: repo.to_string_lossy().into_owned(),
                worktree_path: Some(wt.to_string_lossy().into_owned()),
                branch: Some("zeno/light-fp".into()),
                worktree: Some("main".into()),
                base_sha: Some(base),
                ..Default::default()
            }),
            ..Default::default()
        };

        // Clean worktree => no changes, no fingerprint.
        assert_eq!(proposal_changes(r, &prop), ProposalChanges::default());

        // Large sparse untracked file with 0o000 mode (cannot be read): metadata-only fingerprinting still succeeds!
        let big = wt.join("blob.bin");
        fs::File::create(&big).unwrap().set_len(12 * 1024 * 1024).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&big, fs::Permissions::from_mode(0o000)).unwrap();
        }
        let c1 = proposal_changes(r, &prop);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&big, fs::Permissions::from_mode(0o644));
        }
        assert!(c1.files == ["blob.bin"] && c1.fingerprint.is_some(), "{c1:?}");

        // Remove untracked blob, edit tracked file (uncommitted), then commit -> distinct fingerprints for baseline diffing.
        fs::remove_file(&big).unwrap();
        fs::write(wt.join("src/lib.rs"), "pub fn a() { let _ = 1; }\n").unwrap();
        let c2 = proposal_changes(r, &prop);
        assert!(c2.files == ["src/lib.rs"] && c2.fingerprint.is_some() && c2.fingerprint != c1.fingerprint, "{c2:?}");

        g(&wt, &["add", "src/lib.rs"]);
        g(&wt, &["commit", "-q", "-m", "commit edit"]);
        let c3 = proposal_changes(r, &prop);
        assert!(c3.files == ["src/lib.rs"] && c3.fingerprint.is_some() && c3.fingerprint != c2.fingerprint, "{c3:?}");
    }
}
