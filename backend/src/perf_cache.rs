//! Process-local, metadata-validated caches for read-heavy file models.
//!
//! Every entry is validated against the backing file's [`FileStamp`] (size, mtime, and platform
//! inode/ctime fingerprint), so external or cross-process atomic writes invalidate immediately.
use crate::{
    config::Domains,
    files::Files,
    i18n::Locale,
    platform,
    store::Store,
    util::{self, Result},
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration as StdDuration, Instant, SystemTime},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub fp: platform::FileFingerprint,
}

impl FileStamp {
    pub fn of_meta(meta: &fs::Metadata) -> Self {
        Self { len: meta.len(), modified: meta.modified().ok(), fp: platform::file_fingerprint(meta) }
    }
}

pub fn file_stamp(path: &Path) -> Option<FileStamp> {
    fs::metadata(path).ok().map(|m| FileStamp::of_meta(&m))
}

const MAX_DOMAINS_ENTRIES: usize = 32;
const MAX_STORES: usize = 8;
const MAX_JSON_FILES: usize = 4096;

type DomainsMap = HashMap<(PathBuf, Locale), (Option<FileStamp>, Arc<Domains>)>;
static DOMAINS_CACHE: LazyLock<Mutex<DomainsMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn domains(root: &Path) -> Result<Arc<Domains>> {
    let locale = crate::runtime::locale(root);
    let path = root.join("config/domains.json");
    let before = file_stamp(&path);
    let key = (root.to_path_buf(), locale);
    {
        let cache = DOMAINS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((st, val)) = cache.get(&key)
            && *st == before
        {
            return Ok(Arc::clone(val));
        }
    }
    let loaded = Arc::new(Domains::load(root, &mut Files::default()).map_err(|e| e.to_string())?);
    if file_stamp(&path) == before {
        let mut cache = DOMAINS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= MAX_DOMAINS_ENTRIES && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(key, (before, Arc::clone(&loaded)));
    }
    Ok(loaded)
}

/// Loads and caches all `*.json` files in `dir`, re-parsing only files whose [`FileStamp`] changed.
pub fn load_json_dir_cached<T, R>(
    dir: &Path,
    cache: &Mutex<HashMap<PathBuf, (FileStamp, R)>>,
    map_fn: impl Fn(T) -> Option<R>,
) -> Vec<R>
where
    T: DeserializeOwned,
    R: Clone,
{
    let Ok(rd) = fs::read_dir(dir) else { return vec![]; };
    let mut files = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue; };
        if !meta.is_file() {
            continue;
        }
        files.push((path, FileStamp::of_meta(&meta)));
    }
    let mut out = Vec::with_capacity(files.len());
    let mut misses = Vec::new();
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        for (path, stamp) in files {
            if let Some((cached_stamp, val)) = guard.get(&path)
                && *cached_stamp == stamp
            {
                out.push(val.clone());
            } else {
                misses.push((path, stamp));
            }
        }
    }
    if misses.is_empty() {
        return out;
    }
    let mut newly_parsed = Vec::with_capacity(misses.len());
    for (path, stamp) in misses {
        let Ok(bytes) = fs::read(&path) else { continue; };
        let Ok(parsed) = serde_json::from_slice::<T>(&bytes) else { continue; };
        let Some(mapped) = map_fn(parsed) else { continue; };
        out.push(mapped.clone());
        if file_stamp(&path) == Some(stamp) {
            newly_parsed.push((path, stamp, mapped));
        }
    }
    if !newly_parsed.is_empty() {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() + newly_parsed.len() > MAX_JSON_FILES {
            guard.clear();
        }
        for (path, stamp, mapped) in newly_parsed {
            guard.insert(path, (stamp, mapped));
        }
    }
    out
}

static SHARED_STORES: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<Store>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn shared_store(root: &Path) -> Arc<Mutex<Store>> {
    let mut map = SHARED_STORES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = map.get(root) {
        return Arc::clone(s);
    }
    if map.len() >= MAX_STORES {
        map.clear();
    }
    let store = Arc::new(Mutex::new(Store::new(root)));
    map.insert(root.to_path_buf(), Arc::clone(&store));
    store
}

type RuntimeCfgMap = HashMap<PathBuf, (Option<FileStamp>, Value)>;
static RUNTIME_CFG_CACHE: LazyLock<Mutex<RuntimeCfgMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn runtime_config(root: &Path) -> Value {
    let path = root.join("config/runtime.json");
    let before = file_stamp(&path);
    if let Ok(map) = RUNTIME_CFG_CACHE.lock()
        && let Some((st, val)) = map.get(root)
        && *st == before
    {
        return val.clone();
    }
    let val = util::read_json(&path);
    if file_stamp(&path) == before
        && let Ok(mut map) = RUNTIME_CFG_CACHE.lock()
    {
        if map.len() > 32 { map.clear(); }
        map.insert(root.to_path_buf(), (before, val.clone()));
    }
    val
}

type NoProxyStamps = (Option<FileStamp>, Option<FileStamp>);
type NoProxyMap = HashMap<PathBuf, (NoProxyStamps, String)>;
static NO_PROXY_CACHE: LazyLock<Mutex<NoProxyMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn no_proxy_cached(root: &Path, compute: impl FnOnce() -> String) -> String {
    let stamps = (file_stamp(&root.join("config/domains.json")), file_stamp(&root.join("config/sources.json")));
    if let Ok(map) = NO_PROXY_CACHE.lock()
        && let Some((st, val)) = map.get(root)
        && *st == stamps
    {
        return val.clone();
    }
    let val = compute();
    if let Ok(mut map) = NO_PROXY_CACHE.lock() {
        if map.len() > 32 { map.clear(); }
        map.insert(root.to_path_buf(), (stamps, val.clone()));
    }
    val
}

static REACHABLE_CACHE: LazyLock<Mutex<HashMap<String, (Instant, bool)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn reachable_cached(url: &str, probe: impl FnOnce(&str) -> bool) -> bool {
    if let Ok(map) = REACHABLE_CACHE.lock()
        && let Some((at, ok)) = map.get(url)
        && at.elapsed() < StdDuration::from_secs(15)
    {
        return *ok;
    }
    let ok = probe(url);
    if let Ok(mut map) = REACHABLE_CACHE.lock() {
        if map.len() > 32 { map.clear(); }
        map.insert(url.to_string(), (Instant::now(), ok));
    }
    ok
}

type DaemonsMap = HashMap<PathBuf, (Instant, Result<Vec<Value>>)>;
static DAEMONS_CACHE: LazyLock<Mutex<DaemonsMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn daemons_cached(root: &Path, load: impl FnOnce() -> Result<Vec<Value>>) -> Result<Vec<Value>> {
    if let Ok(map) = DAEMONS_CACHE.lock()
        && let Some((at, res)) = map.get(root)
        && at.elapsed() < StdDuration::from_secs(2)
    {
        return res.clone();
    }
    let res = load();
    if let Ok(mut map) = DAEMONS_CACHE.lock() {
        if map.len() > 16 { map.clear(); }
        map.insert(root.to_path_buf(), (Instant::now(), res.clone()));
    }
    res
}

pub fn invalidate_daemons(root: &Path) {
    if let Ok(mut map) = DAEMONS_CACHE.lock() {
        map.remove(root);
    }
}

pub static SUPERVISOR_HTTP: LazyLock<reqwest::blocking::Client> = LazyLock::new(|| {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("supervisor http client")
});

type CliVersionMap = HashMap<PathBuf, (Option<FileStamp>, Instant, String)>;
static CLI_VERSION_CACHE: LazyLock<Mutex<CliVersionMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn cli_version_cached(binary: &Path, probe: impl FnOnce() -> String) -> String {
    let stamp = file_stamp(binary);
    if let Ok(map) = CLI_VERSION_CACHE.lock()
        && let Some((st, at, ver)) = map.get(binary)
        && *st == stamp && at.elapsed() < StdDuration::from_secs(300)
    {
        return ver.clone();
    }
    let ver = probe();
    if let Ok(mut map) = CLI_VERSION_CACHE.lock() {
        if map.len() > 64 { map.clear(); }
        map.insert(binary.to_path_buf(), (stamp, Instant::now(), ver.clone()));
    }
    ver
}
