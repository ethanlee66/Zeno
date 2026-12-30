//! Cross-platform OS primitives (Unix & Windows), split by concern:
//! - [`process`]: child isolation, process-group / Job Object tree cleanup, liveness, signal handlers.
//! - [`fs`]: symlink-safe regular reads, opaque file fingerprints, permissions, scoped views, bounded dir sizing.
//! - [`exec`]: `PATH` / `PATHEXT` resolution and Windows-aware `Command` construction.
//! - [`proxy`]: OS system proxy detection (Windows WinINET & macOS `scutil`).
pub mod exec;
pub mod fs;
pub mod process;
pub mod proxy;

pub use exec::{
    command, has_path_sep, is_executable, join_paths, resolve_explicit_binary, resolve_in_dirs, split_paths,
};
pub use fs::{
    FileFingerprint, binding_file_safe, copy_mode_or_default, create_new_private, dir_size_bytes,
    file_fingerprint, file_identity_matches, file_inode_key, link_view_entry, open_regular_nofollow,
    remove_view_dir, set_executable, set_file_private, set_private_dir, set_private_file, set_readonly, sync_dir,
};
pub use process::{
    ChildGroup, cancelled, child_has_exited, configure_child, exit_code, install_signal_cleanup, pid_alive,
    register_cleanup_file, spawn_detached, terminate_pid_tree, unregister_cleanup_file,
};
pub use proxy::{SystemProxy, refresh_system_proxy, system_proxy};

use std::{
    env, io,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;

pub fn home_dir() -> PathBuf {
    if let Some(h) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(h);
    }
    if let Some(h) = env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(h);
    }
    if let (Some(drive), Some(path)) = (
        env::var_os("HOMEDRIVE").filter(|v| !v.is_empty()),
        env::var_os("HOMEPATH").filter(|v| !v.is_empty()),
    ) {
        let mut combined = drive;
        combined.push(path);
        return PathBuf::from(combined);
    }
    PathBuf::new()
}

/// Per-user Zeno state dir outside the data root (`ZENO_STATE_DIR` overrides).
pub fn default_state_dir() -> PathBuf {
    let env_dir = |k: &str| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = env_dir("ZENO_STATE_DIR") {
        return dir;
    }
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library/Application Support/Zeno")
    }
    #[cfg(windows)]
    {
        env_dir("LOCALAPPDATA")
            .or_else(|| env_dir("APPDATA"))
            .map(|d| d.join("Zeno"))
            .unwrap_or_else(|| home_dir().join("AppData").join("Local").join("Zeno"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        env_dir("XDG_STATE_HOME")
            .map(|d| d.join("zeno"))
            .unwrap_or_else(|| home_dir().join(".local/state/zeno"))
    }
}

/// The checkout this binary was compiled from (`CARGO_MANIFEST_DIR/..`).
pub fn build_code_dir() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap_or(manifest).to_path_buf()
}

/// Canonicalizes `path` while stripping Windows `\\?\` verbatim prefixes so external tools (`git`, Node/AI CLIs)
/// and path prefix comparisons behave consistently.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

pub fn random_bytes(buf: &mut [u8]) -> Result<()> {
    getrandom::fill(buf).map_err(|e| format!("random_bytes: {e}"))
}

pub fn system_locale() -> Option<String> {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = env::var(key)
            && !v.trim().is_empty()
            && !matches!(v.trim(), "C" | "POSIX")
            && !v.starts_with("C.")
        {
            return Some(v);
        }
    }
    if let Some(loc) = sys_locale::get_locale().filter(|v| !v.trim().is_empty()) {
        return Some(loc);
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/bin/defaults")
            .args(["read", "-g", "AppleLocale"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !v.is_empty() {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_bytes_produces_non_zero_entropy() {
        let mut a = [0u8; 16];
        let mut b = [0u8; 16];
        random_bytes(&mut a).unwrap();
        random_bytes(&mut b).unwrap();
        assert_ne!(a, [0u8; 16]);
        assert_ne!(a, b);
    }

    #[test]
    fn pid_alive_detects_current_process_and_zero() {
        assert!(!pid_alive(0));
        assert!(pid_alive(std::process::id()));
    }

    #[test]
    fn join_and_split_paths_round_trip() {
        let joined = join_paths(["/alpha", "/beta"]);
        let parts = split_paths(&joined);
        assert_eq!(parts, vec![PathBuf::from("/alpha"), PathBuf::from("/beta")]);
    }
}
