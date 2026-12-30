//! Registry & HTTP settings API for pluggable task runners (`GET /api/runners`, `PUT /api/runners`).
use super::{
    TaskRunner, agy::AgyRunner, claude::ClaudeRunner, codex::CodexRunner,
    external::{self, ExternalRunner, ExternalRunnerConfig},
    fast::FastRunner,
    opencode::OpenCodeRunner, package, trim_opt, valid_runner_name,
};
use crate::{base::{http::Http, runtime, util::{self, Result, s}}, data::git_tools};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const BUILTIN_IDS: &[&str] = &["codex", "claude", "agy", "opencode", "fast"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskRunnerConfig {
    pub active: String,
    #[serde(default)]
    pub runners: BTreeMap<String, Value>,
    #[serde(default)]
    pub external: BTreeMap<String, ExternalRunnerConfig>,
}

pub fn load_config(root: &Path) -> TaskRunnerConfig {
    let raw = &runtime::config(root)["task_runner"];
    serde_json::from_value(raw.clone()).unwrap_or_default()
}

pub fn all(root: &Path) -> Vec<Box<dyn TaskRunner>> {
    let mut list: Vec<Box<dyn TaskRunner>> = vec![
        Box::new(AgyRunner),
        Box::new(CodexRunner),
        Box::new(ClaudeRunner),
        Box::new(OpenCodeRunner),
        Box::new(FastRunner),
    ];
    for (name, cfg) in external::external_entries(root) {
        list.push(Box::new(ExternalRunner::new(&name, cfg)));
    }
    list
}

pub fn get_by_id(root: &Path, id: &str) -> Option<Box<dyn TaskRunner>> {
    let trimmed = id.trim();
    match trimmed {
        "codex" => Some(Box::new(CodexRunner)),
        "claude" => Some(Box::new(ClaudeRunner)),
        "opencode" => Some(Box::new(OpenCodeRunner)),
        "agy" => Some(Box::new(AgyRunner)),
        "fast" => Some(Box::new(FastRunner)),
        other => {
            let name = other.strip_prefix("external:")?;
            let cfg = external::external_entries(root).remove(name)?;
            Some(Box::new(ExternalRunner::new(name, cfg)))
        }
    }
}

/// Active runner ID: explicit `task_runner.active` → first available external runner → first available
/// built-in (`codex`, `agy`, `opencode`) → `"codex"`.
pub fn active_id(root: &Path) -> String {
    let cfg = load_config(root);
    if let Some(a) = trim_opt(Some(&cfg.active)) && get_by_id(root, a).is_some() {
        return a.to_string();
    }
    for (name, ecfg) in external::external_entries(root) {
        let r = ExternalRunner::new(&name, ecfg);
        if r.is_available(root).is_ok() { return r.id().to_string(); }
    }
    for id in ["codex", "agy", "claude", "opencode"] {
        if let Some(r) = get_by_id(root, id) && r.is_available(root).is_ok() {
            return id.to_string();
        }
    }
    "codex".into()
}

pub fn resolve(root: &Path, runner_id: Option<&str>) -> Result<Box<dyn TaskRunner>> {
    let target = trim_opt(runner_id).map(str::to_string).unwrap_or_else(|| active_id(root));
    get_by_id(root, &target).ok_or_else(|| format!("未找到已注册的任务执行器：{target}"))
}

pub fn all_worktree_roots(root: &Path) -> Vec<PathBuf> {
    let mut roots = vec![git_tools::default_worktree_root(root)];
    let home = util::home_dir();
    for runner in all(root) {
        if runner.id() == "fast" || runner.is_available(root).is_err() { continue; }
        let Some(wt) = runner.capabilities(root).worktree_root else { continue };
        if !acceptable_worktree_root(&wt, &home, root) {
            eprintln!("zeno: ignoring unsafe worktree_root reported by runner {}: {}", runner.id(), wt.display());
            continue;
        }
        if !roots.contains(&wt) { roots.push(wt); }
    }
    roots
}

/// Whether a runner-reported worktree root (already `~`-expanded) is narrow enough to scan and reclaim under:
/// absolute, free of `..`, at least 3 normal components deep, and not equal to or an ancestor of `/`, the home
/// dir or the data root.
pub(crate) fn acceptable_worktree_root(wt: &Path, home: &Path, data_root: &Path) -> bool {
    use std::path::Component;
    if !wt.is_absolute() { return false; }
    let mut normal = 0;
    for c in wt.components() {
        match c {
            Component::Normal(_) => normal += 1,
            Component::RootDir => {}
            _ => return false,
        }
    }
    if normal < 3 { return false; }
    // Under home, require at least two levels below it (`~/.agent/worktrees` ok, `~/code` / `~/Desktop` not).
    if !home.as_os_str().is_empty() {
        if let Ok(rest) = wt.strip_prefix(home) {
            if rest.components().count() < 2 { return false; }
        }
    }
    let canon = |p: &Path| crate::base::util::canonicalize(p).ok();
    let wt_forms: Vec<PathBuf> = [Some(wt.to_path_buf()), canon(wt)].into_iter().flatten().collect();
    let protected: Vec<PathBuf> = [home, data_root]
        .into_iter()
        .filter(|p| !p.as_os_str().is_empty())
        .flat_map(|p| [Some(p.to_path_buf()), canon(p)])
        .flatten()
        .collect();
    !wt_forms.iter().any(|w| protected.iter().any(|p| p.starts_with(w)))
}

pub fn summary_list(root: &Path) -> Value {
    let active = active_id(root);
    let externals = external::external_entries(root);
    let rows: Vec<Value> = all(root).into_iter().map(|r| {
        let avail = r.is_available(root);
        let entry = r.id().strip_prefix("external:").and_then(|name| externals.get_key_value(name));
        let caps = if avail.is_ok() { r.capabilities(root) } else {
            super::RunnerCapabilities {
                id: r.id().into(),
                label: match r.id() {
                    "codex" => "Codex CLI".into(),
                    "claude" => "Claude Code".into(),
                    "opencode" => "OpenCode CLI".into(),
                    "agy" => "Antigravity CLI".into(),
                    "fast" => "Fast Brain".into(),
                    other => entry.and_then(|(_, cfg)| trim_opt(cfg.label.as_deref())).unwrap_or(other).into(),
                },
                ..Default::default()
            }
        };
        json!({
            "id": caps.id,
            "label": caps.label,
            "active": caps.id == active,
            "available": avail.is_ok(),
            "error": avail.err(),
            "builtin": BUILTIN_IDS.contains(&caps.id.as_str()),
            "allow_spawn": super::allow_spawn(root, &caps.id),
            "package": entry.map_or(Value::Null, |(name, cfg)| package::view(root, name, &cfg.command)),
            "capabilities": caps,
        })
    }).collect();
    Value::Array(rows)
}

pub fn get_api(root: &Path) -> Result<Http> {
    let cfg = load_config(root);
    let active = active_id(root);
    Ok((200, json!({
        "ok": true,
        "active": active,
        "runners_config": cfg.runners,
        "external": cfg.external,
        "runners": summary_list(root),
    })))
}

/// Changes `task_runner` in config/runtime.json, keeping every other key. An `Err` of `change` writes nothing; neither
/// does a file that is not a JSON object.
pub(super) fn edit_task_runner<T>(root: &Path, change: impl FnOnce(&mut Map<String, Value>) -> Result<T>) -> Result<T> {
    let _lock = util::Lock::acquire(root, "config.lock")?;
    let path = root.join("config/runtime.json");
    let malformed = |e: &str| crate::base::i18n::t(root, "err.runtime_config_malformed", &[("error", e)]);
    let mut doc = util::read_json_opt(&path).map_err(|e| malformed(&e))?.unwrap_or_else(|| json!({}));
    if !doc.is_object() { return Err(malformed("root is not an object")); }
    if !doc["task_runner"].is_object() { doc["task_runner"] = json!({}); }
    let out = change(doc["task_runner"].as_object_mut().unwrap())?;
    util::write_json(&path, &doc)?;
    Ok(out)
}

/// The runner in use when `task_runner.active` names none: registering another one could change it.
pub(super) fn implied_active(root: &Path) -> Option<String> {
    let raw = s(&runtime::config(root)["task_runner"]["active"]);
    let named = trim_opt(Some(&raw)).is_some_and(|id| get_by_id(root, id).is_some());
    (!named).then(|| active_id(root))
}

pub fn put_api(root: &Path, body: &Value) -> Result<Http> {
    let active = s(&body["active"]).trim().to_string();
    let mut external_map: BTreeMap<String, ExternalRunnerConfig> = BTreeMap::new();
    if let Some(ext_obj) = body["external"].as_object() {
        for (name, val) in ext_obj {
            if !valid_runner_name(name) {
                return Ok(crate::base::http::error(400, format!("外部执行器名称格式无效：{name}（仅允许小写字母、数字、-、_）")));
            }
            let cfg: ExternalRunnerConfig = serde_json::from_value(val.clone())
                .map_err(|e| format!("外部执行器 {name} 配置格式无效：{e}"))?;
            if cfg.command.trim().is_empty() {
                return Ok(crate::base::http::error(400, format!("外部执行器 {name} 必须提供 command 路径")));
            }
            external_map.insert(name.clone(), cfg);
        }
    }
    if !active.is_empty() && !BUILTIN_IDS.contains(&active.as_str()) {
        let valid_ext = active.strip_prefix("external:").is_some_and(|n| external_map.contains_key(n));
        if !valid_ext {
            return Ok(crate::base::http::error(400, format!("指定的默认执行器未注册：{active}")));
        }
    }
    edit_task_runner(root, |tr| {
        if !active.is_empty() { tr.insert("active".into(), json!(active)); }
        tr.shift_remove("spawn_daily_max");
        tr.shift_remove("timeout_secs");
        if body["runners_config"].is_object() {
            let mut rc = body["runners_config"].clone();
            for obj in rc.as_object_mut().into_iter().flat_map(|m| m.values_mut()).filter_map(Value::as_object_mut) {
                obj.remove("permission_mode");
                obj.remove("sandbox");
            }
            tr.insert("runners".into(), rc);
        }
        if body["external"].is_object() { tr.insert("external".into(), json!(external_map)); }
        Ok(())
    })?;
    get_api(root)
}
