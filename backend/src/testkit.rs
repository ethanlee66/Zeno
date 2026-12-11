//! Shared test fixtures and stub helpers to avoid repeating domains/scripts boilerplate.
use crate::util;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::{Path, PathBuf}};
use tempfile::TempDir;

pub fn root_with_domains(domains: Value) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    util::write_json(&dir.path().join("config/domains.json"), &json!({"version": 1, "domains": domains})).unwrap();
    dir
}

pub fn root_work_personal() -> TempDir {
    root_with_domains(json!([
        {"id": "company", "label": "工作", "color": "#2563eb", "work": true, "isolation": "strict", "inbox_dir": "inbox/company", "brief_tag": "工作"},
        {"id": "personal", "label": "个人", "color": "#d97706", "is_default": true, "inbox_dir": "inbox/personal", "brief_tag": "个人"}
    ]))
}

pub fn write_exec_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}
