//! Parsed to-do files, kept until the file's stamp changes (see [`crate::base::perf_cache`]).
use super::Todo;
use crate::base::{i18n::Locale, perf_cache::{FileStamp, file_stamp}, util::{self, Result}};
use chrono::{DateTime, Duration, FixedOffset};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

const MAX_TODOS_ENTRIES: usize = 128;

#[derive(Clone)]
pub struct CachedTodoItem {
    pub todo: Todo,
    pub due_dt: Option<(DateTime<FixedOffset>, bool)>,
    pub snooze_dt: Option<DateTime<FixedOffset>>,
}

#[derive(Clone)]
pub struct CachedTodoFile {
    pub version: String,
    pub items: Arc<Vec<CachedTodoItem>>,
    pub converted_ids: Arc<BTreeSet<String>>,
}

type TodosMap = HashMap<(PathBuf, String, Locale), (Option<FileStamp>, CachedTodoFile)>;
static TODOS_CACHE: LazyLock<Mutex<TodosMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn cached_todo_file(
    root: &Path,
    domain: &str,
    locale: Locale,
    parse_fn: impl FnOnce(&str) -> (Vec<CachedTodoItem>, BTreeSet<String>),
) -> Result<CachedTodoFile> {
    let path = root.join("todos").join(format!("{domain}.md"));
    let before = file_stamp(&path);
    let key = (root.to_path_buf(), domain.to_string(), locale);
    {
        let cache = TODOS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((st, entry)) = cache.get(&key)
            && *st == before
        {
            return Ok(entry.clone());
        }
    }
    let data = util::read(&path)?;
    let version = util::sha(&data, 16);
    let text = String::from_utf8_lossy(&data);
    let (items, converted_ids) = parse_fn(&text);
    let entry = CachedTodoFile {
        version,
        items: Arc::new(items),
        converted_ids: Arc::new(converted_ids),
    };
    if file_stamp(&path) == before {
        let mut cache = TODOS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= MAX_TODOS_ENTRIES && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(key, (before, entry.clone()));
    }
    Ok(entry)
}

pub fn materialize_todos(items: &[CachedTodoItem], now: DateTime<FixedOffset>, include_done: bool) -> Vec<Todo> {
    let mut out = Vec::with_capacity(items.len());
    for entry in items {
        if !include_done && entry.todo.done {
            continue;
        }
        let mut t = entry.todo.clone();
        t.snoozed = entry.snooze_dt.is_some_and(|d| d > now);
        t.overdue = !t.done && entry.due_dt.is_some_and(|(d, timed)| now >= if timed { d } else { d + Duration::days(1) });
        out.push(t);
    }
    out
}
