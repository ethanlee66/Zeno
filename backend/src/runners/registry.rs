//! Registry & HTTP settings API for pluggable task runners (`GET /api/runners`, `PUT /api/runners`).
use super::{
    TaskRunner, agy::AgyRunner, claude::ClaudeRunner, codex::CodexRunner,
    external::{self, ExternalRunner, ExternalRunnerConfig},
    opencode::OpenCodeRunner, trim_opt, valid_runner_name, worktree_mgr,
};
use crate::{
    api::Http,
    runtime,
    util::{self, Result, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const BUILTIN_IDS: &[&str] = &["codex", "claude", "agy", "opencode"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskRunnerConfig {
    pub active: String,
    pub timeout_secs: Option<u64>,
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
    let mut roots = vec![worktree_mgr::default_worktree_root(root)];
    let home = util::home_dir();
    for runner in all(root) {
        if runner.is_available(root).is_err() { continue; }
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
    let canon = |p: &Path| crate::util::canonicalize(p).ok();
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
    let rows: Vec<Value> = all(root).into_iter().map(|r| {
        let avail = r.is_available(root);
        let caps = if avail.is_ok() { r.capabilities(root) } else {
            super::RunnerCapabilities {
                id: r.id().into(),
                label: match r.id() {
                    "codex" => "Codex CLI".into(),
                    "claude" => "Claude Code".into(),
                    "opencode" => "OpenCode CLI".into(),
                    "agy" => "Antigravity CLI".into(),
                    other => other.into(),
                },
                ..Default::default()
            }
        };
        let perm_mode = matches!(caps.id.as_str(), "codex" | "claude" | "agy")
            .then(|| super::configured_permission_mode(root, &caps.id));
        json!({
            "id": caps.id,
            "label": caps.label,
            "active": caps.id == active,
            "available": avail.is_ok(),
            "error": avail.err(),
            "builtin": BUILTIN_IDS.contains(&caps.id.as_str()),
            "allow_spawn": super::allow_spawn(root, &caps.id),
            "permission_mode": perm_mode,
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
        "timeout_secs": cfg.timeout_secs.unwrap_or(1800),
        "runners_config": cfg.runners,
        "external": cfg.external,
        "runners": summary_list(root),
    })))
}

pub fn put_api(root: &Path, body: &Value) -> Result<Http> {
    let active = s(&body["active"]).trim().to_string();
    let timeout_secs = body["timeout_secs"].as_u64().map(|t| t.clamp(60, 7200));
    let mut external_map: BTreeMap<String, ExternalRunnerConfig> = BTreeMap::new();
    if let Some(ext_obj) = body["external"].as_object() {
        for (name, val) in ext_obj {
            if !valid_runner_name(name) {
                return Ok(crate::api::error(400, format!("外部执行器名称格式无效：{name}（仅允许小写字母、数字、-、_）")));
            }
            let cfg: ExternalRunnerConfig = serde_json::from_value(val.clone())
                .map_err(|e| format!("外部执行器 {name} 配置格式无效：{e}"))?;
            if cfg.command.trim().is_empty() {
                return Ok(crate::api::error(400, format!("外部执行器 {name} 必须提供 command 路径")));
            }
            external_map.insert(name.clone(), cfg);
        }
    }
    if !active.is_empty() && !BUILTIN_IDS.contains(&active.as_str()) {
        let valid_ext = active.strip_prefix("external:").is_some_and(|n| external_map.contains_key(n));
        if !valid_ext {
            return Ok(crate::api::error(400, format!("指定的默认执行器未注册：{active}")));
        }
    }
    let path = root.join("config/runtime.json");
    let mut doc = if path.is_file() { util::read_json(&path) } else { json!({}) };
    if !doc.is_object() { doc = json!({}); }
    let mut tr = if doc["task_runner"].is_object() { doc["task_runner"].clone() } else { json!({}) };
    if !active.is_empty() { tr["active"] = json!(active); }
    if let Some(t) = timeout_secs { tr["timeout_secs"] = json!(t); }
    if let Some(obj) = tr.as_object_mut() { obj.remove("spawn_daily_max"); }
    if body["runners_config"].is_object() {
        let mut rc = body["runners_config"].clone();
        if let Some(map) = rc.as_object_mut() {
            for (id, entry) in map.iter_mut() {
                if let Some(obj) = entry.as_object_mut()
                    && let Some(raw_val) = obj.get("permission_mode").cloned()
                {
                    if raw_val.is_null() {
                        obj.remove("permission_mode");
                    } else if let Some(raw_pm) = raw_val.as_str() {
                        if raw_pm.trim().is_empty() {
                            obj.remove("permission_mode");
                        } else if let Some(norm) = super::normalize_permission_mode(Some(raw_pm)) {
                            obj.insert("permission_mode".into(), json!(norm));
                            // Switching codex back to sandbox clears legacy `sandbox: "danger-full-access"`.
                            if id == "codex" && norm == super::PERM_SANDBOX && obj.get("sandbox").and_then(Value::as_str) == Some("danger-full-access") {
                                obj.remove("sandbox");
                            }
                        } else {
                            return Ok(crate::api::error(400, format!("执行器 {id} 的权限模式无效：{raw_pm}（仅支持 sandbox / full_access）")));
                        }
                    } else {
                        return Ok(crate::api::error(400, format!("执行器 {id} 的权限模式格式无效（仅支持 sandbox / full_access）")));
                    }
                }
            }
        }
        tr["runners"] = rc;
    }
    if body["external"].is_object() { tr["external"] = serde_json::to_value(&external_map).unwrap_or_else(|_| json!({})); }
    doc["task_runner"] = tr;
    util::write_json(&path, &doc)?;
    get_api(root)
}
