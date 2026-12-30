//! `config/runtime.json`, the deployment settings: reading it through a cache and writing one of its keys.
use crate::base::{files::{FileStamp, file_stamp}, util::{self, Result}};
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{LazyLock, Mutex}};

type RuntimeCfgMap = HashMap<PathBuf, (Option<FileStamp>, Value)>;
static RUNTIME_CFG_CACHE: LazyLock<Mutex<RuntimeCfgMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn config(root: &Path) -> Value {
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

/// Writes one string setting into config/runtime.json (backup + atomic, other keys kept).
pub(crate) fn set_key(root: &Path, key: &str, value: &str) -> Result<()> {
    let _lock = util::Lock::acquire(root, "config.lock")?;
    let path = root.join("config/runtime.json");
    let prev = util::read(&path)?;
    let mut doc = if prev.is_empty() { json!({}) } else {
        serde_json::from_slice::<Value>(&prev).map_err(|e| format!("config/runtime.json: {e}"))?
    };
    if !doc.is_object() { return Err("config/runtime.json must be a JSON object".into()); }
    doc[key] = json!(value);
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if bytes != prev {
        if !prev.is_empty() { util::backup(root, "runtime", &prev)?; }
        util::atomic_write(&path, &bytes)?;
    }
    Ok(())
}
