//! Read-only file cache and the stamps that tell whether a file changed. A changed file is reparsed; a racing read is
//! never cached.
use crate::base::{platform, store_error::StoreError};
use serde_json::Value;
use std::{collections::{HashMap, VecDeque}, fs, path::{Path, PathBuf}, sync::Arc, time::SystemTime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature(u64, Option<SystemTime>, platform::FileFingerprint);

pub fn signature(path: &Path) -> Result<Option<Signature>, StoreError> {
    match fs::metadata(path) {
        Ok(m) => Ok(Some(Signature(m.len(), m.modified().ok(), platform::file_fingerprint(&m)))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(StoreError::Read),
    }
}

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
