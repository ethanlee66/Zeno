//! Read-only file cache. A changed file is reparsed; a racing read is never cached.
use crate::store::StoreError;
use serde_json::Value;
use std::{collections::{HashMap, VecDeque}, fs, os::unix::fs::MetadataExt, path::{Path, PathBuf}, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature(u64, Option<std::time::SystemTime>, (u64, u64, i64, i64));

pub fn signature(path: &Path) -> Result<Option<Signature>, StoreError> {
    match fs::metadata(path) {
        Ok(m) => Ok(Some(Signature(m.len(), m.modified().ok(), (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(StoreError::Read),
    }
}

#[derive(Default)]
pub struct Files {
    entries: HashMap<PathBuf, (Option<Signature>, Arc<Value>)>,
    recent: VecDeque<PathBuf>,
    pub reads: u64,
}

impl Files {
    pub fn read(&mut self, path: &Path) -> Result<Arc<Value>, StoreError> {
        let before = signature(path)?;
        if let Some((_, val)) = self.entries.get(path).filter(|(s, _)| *s == before) {
            let hit = Arc::clone(val);
            self.touch(path);
            return Ok(hit);
        }
        let val = match fs::read(path) {
            Ok(bytes) => {
                self.reads += 1;
                let text = String::from_utf8_lossy(&bytes);
                if path.extension().is_some_and(|e| e == "jsonl") {
                    Value::Array(text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(Value::is_object).collect())
                } else {
                    serde_json::from_str(&text).map_err(|_| StoreError::Json)?
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
            Err(_) => return Err(StoreError::Read),
        };
        let val = Arc::new(val);
        if signature(path)? == before {
            self.entries.insert(path.to_path_buf(), (before, Arc::clone(&val)));
            self.touch(path);
            while self.recent.len() > 128 {
                if let Some(old) = self.recent.pop_front() { self.entries.remove(&old); }
            }
        }
        Ok(val)
    }

    fn touch(&mut self, path: &Path) { self.recent.retain(|p| p != path); self.recent.push_back(path.to_path_buf()); }
}
