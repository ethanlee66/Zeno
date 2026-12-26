//! The changed files of a [`Range`] and the diff of one of them.
use super::{compare::Range, git};
use crate::verify::git_snap::{parse_status_z, read_small, safe_regular_file};
use serde::Serialize;
use std::{collections::{BTreeMap, HashSet}, fs, io::Read, path::Path, time::UNIX_EPOCH};

pub const MAX_FILES: usize = 500;
const MAX_LINES: u64 = 2000;
const MAX_LINE_CHARS: usize = 2000;
const UNTRACKED_MAX: u64 = 1_000_000;
/// Untracked files whose lines are counted. More than [`MAX_FILES`], so every listed file has its numbers.
const UNTRACKED_READ: usize = 1000;
const BINARY_PROBE: u64 = 8192;
const DIFF: [&str; 11] = ["diff", "-M", "--no-ext-diff", "--no-textconv", "--no-color", "--submodule=short", "--ignore-submodules=dirty", "--no-abbrev", "--raw", "--numstat", "-z"];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum View { Text, Binary, Generated, Large, Link }

#[derive(Debug, Serialize)]
pub struct FileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub status: &'static str,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub uncommitted: bool,
    pub view: View,
    /// Changes whenever the content does, also when the numbers stay the same.
    pub stamp: String,
}

pub struct Changed { pub files: Vec<FileChange>, /** Git reports something that is not committed. */ pub dirty: bool }

fn is_generated(path: &str) -> bool {
    const LOCKS: [&str; 10] = ["Cargo.lock", "package-lock.json", "pnpm-lock.yaml", "yarn.lock", "bun.lock", "go.sum", "uv.lock", "poetry.lock", "Gemfile.lock", "composer.lock"];
    let name = path.rsplit('/').next().unwrap_or(path);
    LOCKS.contains(&name) || [".min.js", ".min.css", ".map"].iter().any(|e| name.ends_with(e))
}
fn view_of(path: &str, link: bool, lines: Option<(u64, u64)>) -> View {
    // A name that is not UTF-8 was decoded with replacement characters: git would not find it again.
    if link { View::Link } else if lines.is_none() || path.contains('\u{fffd}') { View::Binary } else if is_generated(path) { View::Generated }
    else if lines.is_some_and(|(a, d)| a + d > MAX_LINES) { View::Large } else { View::Text }
}
fn disk_stamp(dir: &Path, path: &str) -> String {
    let Ok(meta) = fs::symlink_metadata(dir.join(path)) else { return "gone".into() };
    let at = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    format!("{at:x}-{:x}", meta.len())
}

/// Parses `git diff --raw --numstat -z`: all raw records come first (`:modes shas X\0path\0`, renames with two paths),
/// then the line counts (`a\td\tpath\0`, renames `a\td\t\0old\0new\0`).
fn parse_list(dir: &Path, raw: &str) -> BTreeMap<String, FileChange> {
    let mut out: BTreeMap<String, FileChange> = BTreeMap::new();
    let mut links = HashSet::new();
    let mut it = raw.split('\0');
    while let Some(rec) = it.next() {
        if let Some(meta) = rec.strip_prefix(':') {
            let f: Vec<&str> = meta.split(' ').collect();
            let [old_mode, new_mode, _, sha, code] = f[..] else { continue };
            let Some(first) = it.next() else { break };
            let code = code.chars().next().unwrap_or('M');
            let (path, old_path) = if matches!(code, 'R' | 'C') { (it.next().unwrap_or(first), Some(first.to_string())) } else { (first, None) };
            if [old_mode, new_mode].contains(&"120000") { links.insert(path.to_string()); }
            let status = match code { 'A' | 'C' => "added", 'D' => "deleted", 'R' => "renamed", _ => "modified" };
            // Git gives no id for content that is only in the working tree.
            let stamp = if sha.bytes().all(|b| b == b'0') { disk_stamp(dir, path) } else { sha.into() };
            out.insert(path.into(), FileChange { path: path.into(), old_path, status, additions: None, deletions: None, uncommitted: false, view: View::Binary, stamp });
        } else {
            let mut f = rec.splitn(3, '\t');
            let (Some(a), Some(d), Some(path)) = (f.next(), f.next(), f.next()) else { continue };
            let path = if path.is_empty() { it.next(); it.next().unwrap_or("") } else { path };
            let lines = a.trim().parse().ok().zip(d.trim().parse().ok());
            if let Some(c) = out.get_mut(path) { (c.additions, c.deletions, c.view) = (lines.map(|l| l.0), lines.map(|l| l.1), view_of(path, links.contains(path), lines)); }
        }
    }
    out
}

fn untracked_file(dir: &Path, path: &str, read: bool) -> FileChange {
    let is_link = fs::symlink_metadata(dir.join(path)).is_ok_and(|m| m.file_type().is_symlink());
    let probe = || {
        let mut head = vec![];
        let file = fs::File::open(safe_regular_file(dir, path)?).ok()?;
        let len = file.metadata().ok()?.len();
        file.take(BINARY_PROBE).read_to_end(&mut head).ok()?;
        (!head.contains(&0)).then_some(len)
    };
    let (additions, view) = if is_link { (Some(1), View::Link) } else {
        match if read { probe() } else { None } {
            None => (None, View::Binary),
            Some(len) if len > UNTRACKED_MAX => (None, if is_generated(path) { View::Generated } else { View::Large }),
            Some(_) => {
                let n = read_small(dir, path, UNTRACKED_MAX).map(|b| b.iter().filter(|c| **c == b'\n').count() as u64 + u64::from(b.last().is_some_and(|c| *c != b'\n')));
                (n, view_of(path, false, n.map(|n| (n, 0))))
            }
        }
    };
    FileChange { path: path.into(), old_path: None, status: "added", additions, deletions: additions.map(|_| 0), uncommitted: true, view, stamp: disk_stamp(dir, path) }
}

/// Everything that differs, sorted by path. `None`: git failed.
pub fn list(root: &Path, dir: &Path, range: &Range) -> Option<Changed> {
    let diff = || {
        let mut args = DIFF.to_vec();
        args.push(&range.base);
        args.extend(range.end.as_deref());
        args.push("--");
        git(root, dir, &args)
    };
    let status = || git(root, dir, &["status", "--porcelain=v1", "-z", "-uall", "--no-renames", "--ignore-submodules=dirty"]);
    // Both walk the whole working tree: side by side they take half the time.
    let (diff, status) = if range.end.is_some() { (diff()?, String::new()) } else {
        std::thread::scope(|s| { let status = s.spawn(status); Some((diff()?, status.join().ok()??)) })?
    };
    let mut files = parse_list(dir, &diff);
    let dirty = parse_status_z(&status);
    let paths: HashSet<&str> = dirty.iter().map(|d| d.path.as_str()).collect();
    for f in files.values_mut() { f.uncommitted = paths.contains(f.path.as_str()) || f.old_path.as_deref().is_some_and(|o| paths.contains(o)); }
    for (i, d) in dirty.iter().filter(|d| d.code == "??").enumerate() {
        files.entry(d.path.clone()).or_insert_with(|| untracked_file(dir, &d.path, i < UNTRACKED_READ));
    }
    Some(Changed { files: files.into_values().collect(), dirty: !dirty.is_empty() })
}

// ---- one file ----

#[derive(Debug, Serialize)]
pub struct Hunk { old_start: u64, new_start: u64, heading: String, lines: Vec<(char, String)> }

pub enum FileDiff { Hunks(Vec<Hunk>), NotText, NotChanged, GitFailed }

/// The diff of one file, without looking at the others. `old_path`: its name before a rename, as [`list`] gave it.
pub fn diff(root: &Path, dir: &Path, range: &Range, path: &str, old_path: Option<&str>) -> FileDiff {
    // Git fails on a path outside the repository; that is an answer about the file, not about git.
    let inside = |p: &str| !p.is_empty() && !Path::new(p).is_absolute() && !p.split('/').any(|s| s == "..");
    if !inside(path) || !old_path.is_none_or(inside) { return FileDiff::NotChanged; }
    let mut args = DIFF.to_vec();
    args.extend(["--patch", "-U3", "--inter-hunk-context=0", "-O/dev/null", &range.base]);
    args.extend(range.end.as_deref());
    args.push("--");
    args.extend(old_path);
    args.push(path);
    let Some(out) = git(root, dir, &args) else { return FileDiff::GitFailed };
    let (head, patch) = out.split_once("\0diff --git ").unwrap_or((&out, ""));
    if let Some(f) = parse_list(dir, head).remove(path) {
        // No rename any more: the old name is a file of its own.
        if old_path.is_some() && f.old_path.is_none() { return diff(root, dir, range, path, None); }
        return if f.view == View::Text { FileDiff::Hunks(parse_hunks(patch)) } else { FileDiff::NotText };
    }
    let untracked = range.end.is_none()
        && git(root, dir, &["ls-files", "-z", "--others", "--exclude-standard", "--", path]).is_some_and(|o| o.strip_suffix('\0') == Some(path));
    if !untracked { return FileDiff::NotChanged; }
    if untracked_file(dir, path, true).view != View::Text { return FileDiff::NotText; }
    match read_small(dir, path, UNTRACKED_MAX) {
        Some(bytes) => FileDiff::Hunks(added(&String::from_utf8_lossy(&bytes))),
        None => FileDiff::NotChanged,
    }
}

fn clip_line(line: &str) -> String {
    let line = line.strip_suffix('\r').unwrap_or(line);
    match line.char_indices().nth(MAX_LINE_CHARS) { Some((at, _)) => format!("{}…", &line[..at]), None => line.into() }
}
fn parse_hunks(patch: &str) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = vec![];
    for line in patch.split('\n') {
        // A path that was a file and now is a directory also matches the files in it; the file comes first.
        if line.starts_with("diff --git ") { break; }
        if let Some(rest) = line.strip_prefix("@@ -") {
            let (range, heading) = rest.split_once(" @@").unwrap_or((rest, ""));
            let (old, new) = range.split_once(" +").unwrap_or((range, ""));
            let start = |r: &str| r.split(',').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            out.push(Hunk { old_start: start(old), new_start: start(new), heading: clip_line(heading.trim()), lines: vec![] });
        } else if let Some(hunk) = out.last_mut() && let Some(sign @ (' ' | '-' | '+')) = line.chars().next() {
            hunk.lines.push((sign, clip_line(&line[1..])));
        }
    }
    out
}
fn added(text: &str) -> Vec<Hunk> {
    if text.is_empty() { return vec![]; }
    vec![Hunk { old_start: 0, new_start: 1, heading: String::new(), lines: text.strip_suffix('\n').unwrap_or(text).split('\n').map(|l| ('+', clip_line(l))).collect() }]
}
