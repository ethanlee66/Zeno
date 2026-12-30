//! Cross-platform executable discovery, `PATH` / `PATHEXT` handling, and Windows-aware `Command` construction.
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;

pub fn has_path_sep(raw: &str) -> bool {
    raw.contains('/')
        || raw.contains('\\')
        || (cfg!(windows) && raw.as_bytes().get(1) == Some(&b':'))
}

pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        path.is_file()
            && path
                .metadata()
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(windows)]
fn windows_pathext() -> &'static [String] {
    static EXTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    EXTS.get_or_init(|| {
        let mut exts: Vec<String> = vec![".exe".into(), ".cmd".into(), ".bat".into(), ".com".into()];
        if let Ok(raw) = env::var("PATHEXT") {
            for part in raw.split(';') {
                let t = part.trim().to_ascii_lowercase();
                if t.starts_with('.') && !exts.contains(&t) {
                    exts.push(t);
                }
            }
        }
        exts
    })
}

/// Resolves an explicit binary path (already containing path separators or `~`).
pub fn resolve_explicit_binary(path: &Path) -> Option<PathBuf> {
    if is_executable(path) {
        return Some(path.to_path_buf());
    }
    #[cfg(windows)]
    if path.extension().is_none() {
        let base = path.as_os_str().to_string_lossy();
        for ext in windows_pathext() {
            let cand = PathBuf::from(format!("{base}{ext}"));
            if is_executable(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// Searches `dirs` for an executable named `name`, consulting cached `PATHEXT` on Windows.
pub fn resolve_in_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        dirs.iter().map(|d| d.join(name)).find(|c| is_executable(c))
    }
    #[cfg(windows)]
    {
        let has_ext = Path::new(name).extension().is_some();
        let exts = windows_pathext();
        for dir in dirs {
            if has_ext {
                let cand = dir.join(name);
                if is_executable(&cand) {
                    return Some(cand);
                }
            } else {
                for ext in exts {
                    let cand = dir.join(format!("{name}{ext}"));
                    if is_executable(&cand) {
                        return Some(cand);
                    }
                }
                let bare = dir.join(name);
                if is_executable(&bare) {
                    return Some(bare);
                }
            }
        }
        None
    }
    #[cfg(not(any(unix, windows)))]
    {
        dirs.iter().map(|d| d.join(name)).find(|c| is_executable(c))
    }
}

/// Builds a `Command` for `program`. On Windows, `CreateProcessW` searches the *parent* `PATH` rather than
/// `cmd`'s child `PATH`, so bare program names are resolved against `child_path_env` (+ `PATHEXT`) first.
pub fn command(program: &str, child_path_env: Option<&str>) -> Command {
    #[cfg(windows)]
    {
        let trimmed = program.trim();
        if !trimmed.is_empty() && !has_path_sep(trimmed) {
            if let Some(raw_path) = child_path_env {
                let dirs = split_paths(raw_path);
                if let Some(found) = resolve_in_dirs(trimmed, &dirs) {
                    return Command::new(found);
                }
            }
        } else if !trimmed.is_empty() {
            if let Some(found) = resolve_explicit_binary(Path::new(trimmed)) {
                return Command::new(found);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = child_path_env;
    Command::new(program)
}

pub fn join_paths<I, S>(paths: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let items: Vec<PathBuf> = paths
        .into_iter()
        .map(|s| PathBuf::from(s.as_ref()))
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    env::join_paths(&items)
        .map(|os| os.to_string_lossy().into_owned())
        .unwrap_or_else(|_| {
            let sep = if cfg!(windows) { ";" } else { ":" };
            items
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(sep)
        })
}

pub fn split_paths(raw: &str) -> Vec<PathBuf> {
    env::split_paths(raw).filter(|p| !p.as_os_str().is_empty()).collect()
}
