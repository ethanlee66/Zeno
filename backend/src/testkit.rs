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

fn merge_json(path: &Path, key: &str, v: Value) {
    let mut doc = util::read_json(path);
    if !doc.is_object() { doc = json!({}); }
    doc[key] = v;
    util::write_json(path, &doc).unwrap();
}

/// Fake T3 userdata (providers `claudeAgent` with `claude-opus-5-5` / `claude-sonnet-5-5`, and `antigravity` with
/// its built-in list) under `<root>/t3home`, wired through `config/runtime.json` → `t3_base_dir` (merged, so a
/// `t3_bin` set before or after survives). Tests never read the real `~/.t3`.
pub fn fake_t3_models(root: &Path) {
    let home = root.join("t3home");
    util::write_json(&home.join("settings.json"), &json!({
        "providerInstances": {"claudeAgent": {"driver": "claudeAgent", "enabled": true}, "antigravity": {"driver": "antigravity", "enabled": true}},
        "defaultModelSelection": {"instanceId": "antigravity", "model": "gemini-4-neon", "options": []},
    })).unwrap();
    merge_json(&root.join("config/runtime.json"), "t3_base_dir", json!(home.to_string_lossy()));
    merge_json(&root.join("config/runtime.json"), "t3_models", json!({"claudeAgent": ["claude-opus-5-5", "claude-sonnet-5-5"]}));
}

/// Sets `config/events.json` → `coding_loop.models` (other keys kept).
pub fn set_task_models(root: &Path, models: Value) {
    let path = root.join("config/events.json");
    let mut cl = util::read_json(&path)["coding_loop"].clone();
    if !cl.is_object() { cl = json!({}); }
    cl["models"] = models;
    merge_json(&path, "coding_loop", cl);
}
