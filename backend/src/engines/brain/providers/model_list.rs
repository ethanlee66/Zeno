//! Non-blocking cache of the model list a CLI reports itself (`agy models`, codex app-server): the last good
//! list is served from memory or disk while a background thread refreshes it, so no caller waits for the CLI.
use crate::base::util;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, atomic::{AtomicBool, Ordering}},
};

const TTL_SECS: i64 = 300;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct CliModel {
    pub id: String,
    pub label: String,
    /// Effort values this model supports, when the CLI reports them per model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

/// The last good list, kept in memory and on disk (`at`: unix seconds).
/// `efforts_probed`: true when this entry came from a probe that recorded per-model efforts (false for legacy cache files).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct CachedModels {
    binary: PathBuf,
    at: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    efforts_probed: bool,
    models: Vec<CliModel>,
}

fn same_binary_path(a: &Path, b: &Path, windows: bool) -> bool {
    if !windows { return a == b; }
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('/', "\\");
        let trimmed = if s.len() > 3 { s.trim_end_matches('\\') } else { s.as_str() };
        trimmed.to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

fn same_binary(a: &Path, b: &Path) -> bool { same_binary_path(a, b, cfg!(windows)) }

struct ModelCache { good: Option<CachedModels>, failed: Option<(PathBuf, i64)> }

#[derive(Debug, PartialEq)]
enum CacheStep { Use, Refresh }

/// `Use` what is cached (possibly nothing, after a recent failure), or also `Refresh` it in the background.
fn cache_step(good_at: Option<i64>, failed_at: Option<i64>, now: i64) -> CacheStep {
    let recent = |at: Option<i64>| at.is_some_and(|at| (0..TTL_SECS).contains(&(now - at)));
    if recent(good_at) || recent(failed_at) { CacheStep::Use } else { CacheStep::Refresh }
}

impl ModelCache {
    /// An empty probe is only remembered: it never replaces a good list. Returns the list to write to disk.
    fn record(&mut self, bin: &Path, models: Vec<CliModel>, now: i64) -> Option<&CachedModels> {
        if models.is_empty() { self.failed = Some((bin.into(), now)); return None; }
        self.failed = None;
        Some(self.good.insert(CachedModels { binary: bin.into(), at: now, efforts_probed: true, models }))
    }
    fn lookup_with_meta(&self, bin: &Path, now: i64) -> (Vec<CliModel>, bool, CacheStep) {
        let good = self.good.as_ref().filter(|c| same_binary(&c.binary, bin));
        let failed = self.failed.as_ref().filter(|(b, _)| same_binary(b, bin)).map(|(_, at)| *at);
        (
            good.map(|c| c.models.clone()).unwrap_or_default(),
            good.is_some_and(|c| c.efforts_probed),
            cache_step(good.map(|c| c.at), failed, now),
        )
    }
    #[cfg(test)]
    fn lookup(&self, bin: &Path, now: i64) -> (Vec<CliModel>, CacheStep) {
        let (models, _, step) = self.lookup_with_meta(bin, now);
        (models, step)
    }
}

fn read_disk(path: &Path, bin: &Path) -> Option<CachedModels> {
    util::read_typed::<CachedModels>(path).ok().flatten().filter(|c| same_binary(&c.binary, bin) && !c.models.is_empty())
}

pub(crate) fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn now_secs() -> i64 { chrono::Utc::now().timestamp() }

/// One runner's model list: `probe` asks the CLI (slow; empty = failed), `file` is the disk copy under the data root.
pub(crate) struct ModelList {
    file: &'static str,
    probe: fn(&Path, &Path) -> Vec<CliModel>,
    cache: Mutex<ModelCache>,
    refreshing: AtomicBool,
}

impl ModelList {
    pub const fn new(file: &'static str, probe: fn(&Path, &Path) -> Vec<CliModel>) -> Self {
        Self { file, probe, cache: Mutex::new(ModelCache { good: None, failed: None }), refreshing: AtomicBool::new(false) }
    }

    /// Unit tests share the process, so there only the root's own disk copy counts and nothing is ever probed.
    fn lookup_with_meta(&self, root: &Path, bin: &Path) -> (Vec<CliModel>, bool, CacheStep) {
        let disk = || read_disk(&root.join(self.file), bin);
        if cfg!(test) {
            let d = disk();
            return (
                d.as_ref().map(|c| c.models.clone()).unwrap_or_default(),
                d.as_ref().is_some_and(|c| c.efforts_probed),
                CacheStep::Use,
            );
        }
        let mut cache = locked(&self.cache);
        if cache.good.as_ref().is_none_or(|c| !same_binary(&c.binary, bin)) && let Some(good) = disk() { cache.good = Some(good); }
        cache.lookup_with_meta(bin, now_secs())
    }

    /// The last good list, without refreshing it; empty = unknown.
    pub fn known(&self, root: &Path, bin: &Path) -> Vec<CliModel> { self.lookup_with_meta(root, bin).0 }

    /// The last good list plus whether per-model efforts were probed (vs a legacy cache without efforts).
    pub fn known_probed(&self, root: &Path, bin: &Path) -> (Vec<CliModel>, bool) {
        let (models, probed, _) = self.lookup_with_meta(root, bin);
        (models, probed)
    }

    /// The last good list (empty = unknown), refreshed in the background when due.
    pub fn discover(&'static self, root: &Path, bin: &Path) -> Vec<CliModel> {
        self.discover_probed(root, bin).0
    }

    /// Like [`Self::discover`], also returning whether per-model efforts were probed (vs a legacy cache).
    pub fn discover_probed(&'static self, root: &Path, bin: &Path) -> (Vec<CliModel>, bool) {
        let (models, probed, step) = self.lookup_with_meta(root, bin);
        if step == CacheStep::Refresh && !self.refreshing.swap(true, Ordering::SeqCst) {
            let (root, bin) = (root.to_path_buf(), bin.to_path_buf());
            std::thread::spawn(move || {
                let models = (self.probe)(&root, &bin);
                if let Some(good) = locked(&self.cache).record(&bin, models, now_secs()) {
                    let _ = util::write_typed(&root.join(self.file), good);
                }
                self.refreshing.store(false, Ordering::SeqCst);
            });
        }
        (models, probed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cache_serves_stale_lists_and_remembers_failures_without_losing_them() {
        let (now, old) = (10_000, 10_000 - TTL_SECS);
        for (good, failed, want) in [
            (Some(now - 1), None, CacheStep::Use), (Some(old), None, CacheStep::Refresh), (Some(old), Some(now - 1), CacheStep::Use),
            (Some(old), Some(old), CacheStep::Refresh), (None, None, CacheStep::Refresh), (None, Some(now - 1), CacheStep::Use), (None, Some(old), CacheStep::Refresh),
            (Some(now + 60), None, CacheStep::Refresh),
        ] {
            assert_eq!(cache_step(good, failed, now), want, "{good:?} {failed:?}");
        }
        let neon = CliModel { id: "gemini-4-neon".into(), label: "Gemini Neon".into(), ..Default::default() };
        let (bin, list, mut cache) = (Path::new("/x/agy"), vec![neon], ModelCache { good: None, failed: None });
        assert!(cache.record(bin, vec![], old).is_none());
        assert_eq!(cache.lookup(bin, old), (vec![], CacheStep::Use));
        let good = cache.record(bin, list.clone(), old).unwrap().clone();
        assert!(cache.record(bin, vec![], now).is_none());
        assert_eq!(cache.lookup(bin, now), (list.clone(), CacheStep::Use), "a failed refresh keeps the good list");
        assert_eq!(cache.lookup(Path::new("/y/agy"), now), (vec![], CacheStep::Refresh), "another binary");

        let root = util::test_root();
        let file = root.path().join("state/runner_models/agy.json");
        util::write_typed(&file, &good).unwrap();
        assert_eq!(util::read_json(&file), json!({"binary": "/x/agy", "at": old, "efforts_probed": true, "models": [{"id": "gemini-4-neon", "label": "Gemini Neon"}]}));
        assert_eq!(read_disk(&file, bin).unwrap().models, list);
        assert!(read_disk(&file, Path::new("/y/agy")).is_none());

        // Legacy cache files without `efforts_probed` still load with `efforts_probed == false`.
        util::write_json(&file, &json!({"binary": "/x/agy", "at": old, "models": [{"id": "gemini-4-neon", "label": "Gemini Neon"}]})).unwrap();
        let legacy = read_disk(&file, bin).unwrap();
        assert!(!legacy.efforts_probed && legacy.models == list);

        // Windows path comparison ignores drive/directory case and mixed slash direction.
        assert!(same_binary_path(
            Path::new(r"C:\ZenoHome\AppData\Local/agy/bin\agy.exe"),
            Path::new(r"c:\zenohome\appdata\local\agy\bin\agy.exe"),
            true,
        ));
        assert!(!same_binary_path(Path::new("/x/agy"), Path::new("/X/agy"), false));
    }
}
