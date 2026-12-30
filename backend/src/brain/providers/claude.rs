//! Where the Claude Code executable is.
use super::resolve_binary;
use crate::{runners::trim_opt, runtime, util::{Result, expand, s}};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) fn runner_cfg(root: &Path) -> Value {
    runtime::config(root)["task_runner"]["runners"]["claude"].clone()
}

pub fn find_binary(root: &Path) -> Result<PathBuf> {
    let cfg = runner_cfg(root);
    let configured = s(&cfg["binary"]);
    if let Some(raw) = trim_opt(Some(&configured)) {
        return resolve_binary(root, raw)
            .ok_or_else(|| format!("config/runtime.json 配置的 claude binary 不存在：{}", expand(raw).display()));
    }
    resolve_binary(root, "claude")
        .ok_or_else(|| "未找到 claude CLI（已检查 PATH 与常用目录），请先安装 Claude Code CLI，或在「设置 → 常规 → 网络与快捷键」补充额外 PATH，或在 config/runtime.json 配置 task_runner.runners.claude.binary".into())
}
