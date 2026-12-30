//! Fake programs for tests, also for those of the binaries and in `backend/tests/` (`#[path]`).
//!
//! macOS checks an executable file the first time it runs: seconds per file when many tests start new ones at once, longer
//! than the time limits under test. So all fakes are hard links to one file that has run before.
use std::{fs, path::Path};

/// Makes `path` a program that runs `text`, a script starting with `#!`. It can be written again at any time.
pub fn write_fake_program(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    #[cfg(not(unix))]
    fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        let mut body = path.as_os_str().to_owned();
        body.push(".body");
        fs::write(body, text).unwrap();
        let _ = fs::remove_file(path);
        let launcher = launcher();
        // Another file system: a file of its own, checked like any new one.
        if fs::hard_link(launcher, path).is_err() { fs::copy(launcher, path).unwrap(); }
    }
}

/// The shared file. It stays in the temporary directory for the next run and is read-only: a test that writes to a fake
/// directly would change them all.
#[cfg(unix)]
fn launcher() -> &'static Path {
    use std::{os::unix::fs::PermissionsExt, path::PathBuf, process::Command, sync::OnceLock};
    static LAUNCHER: OnceLock<PathBuf> = OnceLock::new();
    const TEXT: &str = include_str!("fake_program.sh");
    LAUNCHER.get_or_init(|| {
        let path = std::env::temp_dir().join("zeno-test-fake-program.sh");
        if !fs::read_to_string(&path).is_ok_and(|now| now == TEXT) {
            let new = path.with_extension(std::process::id().to_string());
            fs::write(&new, TEXT).unwrap();
            fs::set_permissions(&new, fs::Permissions::from_mode(0o555)).unwrap();
            fs::rename(&new, &path).unwrap();
        }
        // The check happens here, before any time limit runs.
        let _ = Command::new(&path).status();
        path
    })
}
