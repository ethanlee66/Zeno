//! Local CLI provider catalog, binary discovery, command assembly, and structured output parsing.
use super::BrainConfig;
use crate::{runtime, util::{self, expand}};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}, time::Instant};

mod access;
mod chat;
mod invoke;
mod parse;

pub use access::{CHAT_SECRET_PATHS, CHAT_PROTECTED_PATHS, ChatAccess, chat_secret_paths, agy_chat_settings, agy_session_settings, agy_mcp_binding_warning, ensure_agy_workspace_mcp};
pub(crate) use access::agy_global_has_zeno;
pub(super) use access::claude_path_rule;
pub use chat::{chat_binary, chat_access, ChatImages, ChatImageFile, chat_turn_access_with_extra, build_chat_invocation_with_session, ChatPermissionChannel, ChatDispatchChannel, ChatChannels, STEER_IDLE_CLOSE, ClaudeSteerPipe, execute_chat, execute_chat_streaming};
#[cfg(test)]
pub use chat::build_chat_invocation;
pub use invoke::{Invocation, RunScope, build_invocation, execute, tags_triage_run, execute_with_binding};
pub(crate) use invoke::{toml_string, append_agy_model_args};
pub(super) use invoke::{push_opt_flag, agy_stream_base_args, agy_user_stdin, invocation_preview};
pub use parse::{CliRunResult, ParsedOutput, ChatStreamEvent, parse_output_full};
#[cfg(test)]
pub use parse::{stream_line_event, parse_output};
pub(crate) use parse::{CHAT_ARGS, cli_usage};

pub const PROVIDERS: &[&str] = &["claude", "codex", "agy", "opencode", "custom"];
pub const EFFORTS: &[&str] = &["", "low", "medium", "high", "xhigh", "max"];

pub struct ProviderSpec {
    pub id: &'static str, pub label: &'static str, pub description: &'static str,
    pub default_binary: &'static str, pub models: &'static [&'static str],
    pub efforts: &'static [&'static str], pub supports_mcp_auto: bool, pub note: &'static str,
}

pub const CATALOG: &[ProviderSpec] = &[
    ProviderSpec {
        id: "claude", label: "Claude Code", default_binary: "claude", supports_mcp_auto: true,
        description: "原生挂载本地 zeno-mcp，支持严格只读+MCP 白名单与结构化输出",
        models: &["", "sonnet", "opus", "haiku"],
        efforts: &["", "low", "medium", "high", "xhigh", "max"],
        note: "推荐：使用 --strict-mcp-config 隔离加载本地 zeno-mcp，不持久化会话",
    },
    ProviderSpec {
        id: "codex", label: "Codex CLI", default_binary: "codex", supports_mcp_auto: true,
        description: "使用 codex exec 非交互沙箱并动态注入 zeno-mcp 配置",
        models: &["", "gpt-5.4", "gpt-5.3-codex", "o3"],
        efforts: &["", "low", "medium", "high", "xhigh"],
        note: "通过 -c mcp_servers.zeno 动态接入本地 MCP，--ephemeral 不落盘会话",
    },
    ProviderSpec {
        id: "agy", label: "Antigravity CLI", default_binary: "agy", supports_mcp_auto: true,
        description: "使用官方 agy stream-json 无头接口 + 会话级 --settings 权限隔离与工作区 MCP",
        models: &["", "gemini-4-hydrogen-medium", "gemini-4-neon-medium", "gemini-4-carbon-medium", "gemini-pro-orchestrator-neon", "claude-sonnet-5-5-medium"],
        efforts: &["", "low", "medium", "high", "xhigh"],
        note: "需先交互式运行 agy 登录；Zeno 会自动写入工作区 .agents/mcp_config.json 并通过 --settings 限制权限",
    },
    ProviderSpec {
        id: "opencode", label: "OpenCode CLI", default_binary: "opencode", supports_mcp_auto: false,
        description: "使用 opencode run 在工作区非交互运行，支持多厂商模型",
        models: &[""],
        efforts: &["", "low", "medium", "high", "max"],
        note: "模型格式通常为 provider/model；MCP 需在 opencode 配置中挂载 zeno-mcp",
    },
    ProviderSpec {
        id: "custom", label: "自定义 CLI", default_binary: "", supports_mcp_auto: true,
        description: "自定义任意本地 Agent CLI 命令模板，支持占位符与 stdin/参数传递",
        models: &[""],
        efforts: &["", "low", "medium", "high", "xhigh", "max"],
        note: "参数模板可用占位符：{root}、{mcp_config}、{prompt}、{domain}、{model}、{effort}",
    },
];

pub fn spec(id: &str) -> Option<&'static ProviderSpec> { CATALOG.iter().find(|p| p.id == id) }

pub const STREAMING_CHAT_PROVIDERS: &[&str] = &["claude", "agy"];
pub const CHAT_PROVIDERS: &[&str] = &["claude", "agy", "codex", "opencode"];
/// Safety wall-clock cap applied only to unattended external inbound chat channels (Feishu bot / webhooks).
pub const EXTERNAL_CHAT_TIMEOUT_SECONDS: u64 = 900;
pub const CHAT_MCP_TOOL_TIMEOUT_MS: u64 = 330_000;
pub const CHAT_PERMISSION_PROMPT_TOOL: &str = "mcp__zeno__permission_prompt";

pub(super) const STRIPPED_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE", "CLAUDECODE", "CLAUDE_CODE_*", "ANTIGRAVITY_*",
    "AGY_*", "GEMINI_HOME", "CODEX_THREAD_ID", "CODEX_SANDBOX*",
];

fn is_executable(path: &Path) -> bool {
    crate::platform::is_executable(path)
}

pub fn resolve_binary(root: &Path, name_or_path: &str) -> Option<PathBuf> {
    let raw = name_or_path.trim();
    if raw.is_empty() { return None; }
    if crate::platform::has_path_sep(raw) || raw.starts_with('~') {
        let p = expand(raw);
        return crate::platform::resolve_explicit_binary(&p);
    }
    let dirs = runtime::cli_search_paths(root);
    crate::platform::resolve_in_dirs(raw, &dirs)
}

/// Agent env: the CLI search path behind the running executable's dir, so agents can run bare `zeno-sync` etc.
pub(super) fn cli_env(root: &Path) -> BTreeMap<String, String> {
    let joined = crate::platform::join_paths(runtime::cli_search_paths(root));
    BTreeMap::from([("PATH".into(), runtime::with_exe_dir(&joined))])
}

fn probe_version(root: &Path, binary: &Path) -> String {
    crate::perf_cache::cli_version_cached(binary, || {
        let extra = cli_env(root);
        let out = runtime::run_with_env(
            root, &[binary.to_string_lossy().into_owned(), "--version".into()],
            2.5, Some(root), None, &extra, STRIPPED_ENV,
        );
        let raw = if !out.stdout.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
        raw.lines().next().map(|l| l.trim().chars().take(80).collect()).unwrap_or_default()
    })
}

pub fn discover(root: &Path, cfg: &BrainConfig) -> Vec<Value> {
    let (custom_bin, override_bin, active_provider) = (cfg.custom.binary.trim(), cfg.binary.trim(), cfg.provider.as_str());
    std::thread::scope(|scope| {
        let handles: Vec<_> = CATALOG.iter().map(|p| scope.spawn(move || {
            let query = if p.id == "custom" { custom_bin }
                else if p.id == active_provider && !override_bin.is_empty() { override_bin }
                else { p.default_binary };
            let found = resolve_binary(root, query);
            let version = found.as_ref().map(|path| probe_version(root, path)).unwrap_or_default();
            json!({
                "id": p.id, "label": p.label, "description": p.description, "default_binary": p.default_binary,
                "installed": found.is_some(),
                "binary_path": found.map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                "version": version, "models": p.models, "efforts": p.efforts,
                "supports_mcp_auto": p.supports_mcp_auto, "note": p.note,
            })
        })).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

/// Sibling `zeno-mcp` of the running binary, else a build of it in the code dir, else bare `zeno-mcp` (PATH).
pub fn mcp_binary_path() -> PathBuf {
    if let Ok(path) = runtime::binary("zeno-mcp") { return path; }
    let bin = format!("zeno-mcp{}", std::env::consts::EXE_SUFFIX);
    let code = runtime::code_dir();
    for rel in ["backend/target/release", "backend/target/debug"] {
        let cand = code.join(rel).join(&bin);
        if is_executable(&cand) { return cand; }
    }
    PathBuf::from(bin)
}

pub(super) fn round_dur(started: Instant) -> f64 { (started.elapsed().as_secs_f64() * 100.0).round() / 100.0 }

pub fn redact_secrets(raw: &str) -> String {
    let out = util::redact_secret_patterns(raw);
    let trimmed = out.trim();
    if trimmed.chars().count() > 64_000 {
        format!("{}…", trimmed.chars().take(63_999).collect::<String>())
    } else {
        trimmed.into()
    }
}

#[cfg(test)]
mod tests;
