//! What a proposal's worktree(s) / repo changed, for the evidence of a task session.
use crate::{base::util, data::git_tools::{GIT_SECS, git_out, hex, is_git_dir, parse_status_z, resolve_worktree_path}};
use std::{fs, path::{Path, PathBuf}};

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
        .or_else(|| base_ref.and_then(|b| crate::data::git_tools::merge_base(root, wt, b, &head)))
        .or_else(|| branch.and_then(|b| crate::data::git_tools::branch_fork_point(root, repo, b, base_ref)))?;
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
pub fn proposal_changes(root: &Path, p: &crate::data::records::card::ActionProposal) -> ProposalChanges {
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
mod tests {
    use super::*;
    use crate::data::git_tools::tests::{g, repo_with_worktree};

    #[test]
    fn proposal_changes_tracks_worktree_commits_and_large_untracked_metadata_without_reading_content() {
        use crate::data::records::card::{ActionProposal, SessionExecutionReceipt, SessionProposalPayload};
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
