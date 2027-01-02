//! Where the Claude Code executable is, plus managed-MCP detection and stable runtime environment defaults.
use super::resolve_binary;
use crate::base::{runtime, util::{Result, expand, s, trim_opt}};
use serde_json::Value;
use std::{collections::BTreeMap, path::{Path, PathBuf}};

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

fn managed_mcp_config_path() -> &'static Path {
    #[cfg(target_os = "macos")]
    { Path::new("/Library/Application Support/ClaudeCode/managed-mcp.json") }
    #[cfg(target_os = "windows")]
    { Path::new(r"C:\Program Files\ClaudeCode\managed-mcp.json") }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    { Path::new("/etc/claude-code/managed-mcp.json") }
}

/// Enterprise `managed-mcp.json` excludes other MCP configs and causes `claude` to reject `--strict-mcp-config`.
pub fn has_managed_mcp_config() -> bool {
    has_managed_mcp_config_at(managed_mcp_config_path())
}

pub(crate) fn has_managed_mcp_config_at(path: &Path) -> bool {
    path.is_file()
}

/// Safe runtime defaults for `claude` child processes (stream watchdog + quiet telemetry/error reporting).
/// Respects explicit values already present in `env` or the host environment.
pub fn apply_runtime_env(env: &mut BTreeMap<String, String>) {
    for (k, v) in [
        ("CLAUDE_ENABLE_STREAM_WATCHDOG", "true"),
        ("CLAUDE_STREAM_IDLE_TIMEOUT_MS", "300000"),
        ("DISABLE_ERROR_REPORTING", "1"),
        ("OTEL_SDK_DISABLED", "true"),
    ] {
        let already = runtime::env_get(env, k).is_some() || std::env::var_os(k).is_some();
        if !already {
            runtime::env_set(env, k, v.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_mcp_detection_checks_file_existence() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("managed-mcp.json");
        assert!(!has_managed_mcp_config_at(&file));
        std::fs::write(&file, "{}").unwrap();
        assert!(has_managed_mcp_config_at(&file));
    }

    #[test]
    fn apply_runtime_env_sets_defaults_without_overwriting_existing() {
        let mut env = BTreeMap::from([("CLAUDE_STREAM_IDLE_TIMEOUT_MS".into(), "60000".into())]);
        apply_runtime_env(&mut env);
        assert_eq!(env.get("CLAUDE_STREAM_IDLE_TIMEOUT_MS").map(String::as_str), Some("60000"));
        assert!(env.contains_key("CLAUDE_ENABLE_STREAM_WATCHDOG") || std::env::var_os("CLAUDE_ENABLE_STREAM_WATCHDOG").is_some());
        assert!(env.contains_key("DISABLE_ERROR_REPORTING") || std::env::var_os("DISABLE_ERROR_REPORTING").is_some());
        assert!(env.contains_key("OTEL_SDK_DISABLED") || std::env::var_os("OTEL_SDK_DISABLED").is_some());
    }
}
