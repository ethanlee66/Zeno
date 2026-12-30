//! Where the OpenCode CLI executable is.
use super::resolve_binary;
use crate::base::{runtime, util::{Result, expand, s, trim_opt}};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) fn runner_cfg(root: &Path) -> Value {
    runtime::config(root)["task_runner"]["runners"]["opencode"].clone()
}

pub fn find_binary(root: &Path) -> Result<PathBuf> {
    let cfg = runner_cfg(root);
    let configured = s(&cfg["binary"]);
    if let Some(raw) = trim_opt(Some(&configured)) {
        return resolve_binary(root, raw)
            .ok_or_else(|| format!("config/runtime.json 配置的 opencode binary 不存在：{}", expand(raw).display()));
    }
    if let Some(doc) = crate::base::util::read_json_opt(&root.join("config/brain.json")).ok().flatten()
        && s(&doc["provider"]).trim().eq_ignore_ascii_case("opencode")
        && let Some(raw) = trim_opt(doc["binary"].as_str())
    {
        return resolve_binary(root, raw)
            .ok_or_else(|| format!("config/brain.json 配置的 opencode binary 不存在：{}", expand(raw).display()));
    }
    resolve_binary(root, "opencode")
        .ok_or_else(|| "未找到 opencode CLI（已检查 PATH 与常用目录），请先安装 OpenCode，或在「设置 → 常规 → 网络与快捷键」补充额外 PATH，或在 config/runtime.json 配置 task_runner.runners.opencode.binary".into())
}
