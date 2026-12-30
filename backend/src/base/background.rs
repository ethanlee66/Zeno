//! Work that zeno-server does off the caller's thread, and the sign that there is some. Only for roots a server has
//! turned on ([`enable`]): in a runner worker or a job a thread would end with the process, half-way through a start. What
//! those leave is done by the server's next tick (`crate::ask::chat_followup`).
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Condvar, LazyLock, Mutex, MutexGuard},
    time::Duration,
};

/// Roots a server works on, each with whether it was woken since it last looked.
static ROOTS: LazyLock<Mutex<HashMap<PathBuf, bool>>> = LazyLock::new(Default::default);
static WOKEN: Condvar = Condvar::new();

fn roots() -> MutexGuard<'static, HashMap<PathBuf, bool>> { ROOTS.lock().unwrap_or_else(|e| e.into_inner()) }

/// Returns false when `root` was on already.
pub(crate) fn enable(root: &Path) -> bool { roots().insert(root.to_path_buf(), false).is_none() }
pub(crate) fn enabled(root: &Path) -> bool { roots().contains_key(root) }
#[cfg(test)]
pub(crate) fn disable(root: &Path) { roots().remove(root); }

/// Runs `f` on a thread of its own (synchronous in tests).
pub(crate) fn run(root: &Path, f: fn(&Path)) {
    if cfg!(test) { return f(root); }
    if !enabled(root) { return; }
    let r = root.to_path_buf();
    std::thread::spawn(move || f(&r));
}

/// A task session has ended: there may be something to report, and a free slot for what waits.
pub(crate) fn wake(root: &Path) {
    if let Some(woken) = roots().get_mut(root) { *woken = true; }
    WOKEN.notify_all();
}

/// Waits for [`wake`], for `timeout` at most; false when nothing came.
pub(crate) fn wait(root: &Path, timeout: Duration) -> bool {
    let asleep = |roots: &mut HashMap<PathBuf, bool>| !roots.get(root).copied().unwrap_or(false);
    let (mut roots, _) = WOKEN.wait_timeout_while(roots(), timeout, asleep).unwrap_or_else(|e| e.into_inner());
    roots.get_mut(root).is_some_and(std::mem::take)
}
