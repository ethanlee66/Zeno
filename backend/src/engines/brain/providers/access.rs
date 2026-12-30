//! What an agent CLI may read and write: secret and protected paths, the claude and agy permission rules, and agy's workspace MCP config.
use super::mcp_binary_path;
use crate::{
    base::{runtime, util::{self, Result, expand, s}},
    data::records::chat::ChatPermissionMode,
    engines::brain::{BrainConfig, scope_paths::ScopePaths},
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const CHAT_SECRET_PATHS: &[&str] = &[
    "~/.ssh/**", "~/.config/**", "~/.aws/**", "~/.gnupg/**", "~/Library/Keychains/**",
    "**/.env", "**/.env.*", "**/.git-credentials", "**/.netrc",
];
pub const CHAT_PROTECTED_PATHS: &[&str] = &[
    ".claude/**", ".agents/**", "config/**", "state/decisions.json",
    "state/chat_actions.log", "CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", "GEMINI.md",
];

const AGY_CHAT_COMMAND_DENIES: &[&str] = &["command(*)"];

/// `scope` is set only for a conversation an outside webhook started (unattended, about what others wrote): its own
/// workspace. Every other chat reads all of them.
#[derive(Clone, Debug, Default)]
pub struct ChatAccess {
    pub read_dirs: Vec<PathBuf>,
    pub writable_dirs: Vec<PathBuf>,
    pub readonly_repos: Vec<PathBuf>,
    pub secrets: Vec<String>,
    pub scope: Option<ScopePaths>,
}

pub fn chat_secret_paths(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = CHAT_SECRET_PATHS.iter().map(|p| (*p).into()).collect();
    let mut push = |p: String| { let p = p.trim().to_string(); if !p.is_empty() && !out.contains(&p) { out.push(p); } };
    for extra in crate::base::events::array(&runtime::config(root)["chat_secret_paths"]) { push(s(extra)); }
    out
}

pub(super) fn home_dir() -> PathBuf { expand("~") }

pub(in crate::engines::brain) fn claude_path_rule(tool: &str, pattern: &str) -> String {
    let mut p = pattern.trim().replace('\\', "/");
    if let Some(rest) = p.strip_prefix("//?/") { p = rest.to_string(); }
    // Claude matches Windows paths in POSIX form: `C:\Users\x` is `/c/Users/x`.
    let b = p.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'/') {
        p = format!("/{}{}", (b[0] as char).to_ascii_lowercase(), &p[2..]);
    }
    if p.starts_with("~/") { format!("{tool}({p})") }
    else if let Some(rest) = p.strip_prefix("**/") { format!("{tool}(//**/{rest})") }
    else if let Some(rest) = p.strip_prefix('/') { format!("{tool}(//{rest})") }
    else { format!("{tool}({p})") }
}

pub(super) fn claude_protected_rules(root: &Path, mcp_config: &Path) -> Vec<String> {
    CHAT_PROTECTED_PATHS.iter().map(|rel| root.join(rel).to_string_lossy().into_owned())
        .chain(["~/.claude/**".into(), mcp_config.to_string_lossy().into_owned()])
        .flat_map(|t| [claude_path_rule("Edit", &t), claude_path_rule("Write", &t)])
        .collect()
}

/// Claude rules for scoped paths, each as itself and as a subtree so files and directories both match
/// (probe-validated: `Read(//abs)` / `Read(//abs/**)`; Read rules also gate Grep and Glob).
pub(super) fn claude_scope_rules(tool: &str, paths: &[PathBuf]) -> Vec<String> {
    paths.iter().flat_map(|p| {
        let raw = p.to_string_lossy().replace('\\', "/");
        [claude_path_rule(tool, &raw), claude_path_rule(tool, &format!("{}/**", raw.trim_end_matches('/')))]
    }).collect()
}

/// agy rules for scoped paths (probe-validated: path-component prefix match, deny beats allow).
fn agy_scope_rules(kind: &str, paths: &[PathBuf]) -> Vec<String> { paths.iter().map(|p| format!("{kind}({})", p.display())).collect() }

/// Rules safe to pass as CLI flag values (claude splits flag lists on commas/whitespace); the rest go via `--settings`.
pub(super) fn flag_safe(rules: &[String]) -> Vec<String> { rules.iter().filter(|r| !r.contains(char::is_whitespace) && !r.contains(',')).cloned().collect() }

pub(crate) fn agy_read_rules(pattern: &str, read_dirs: &[PathBuf]) -> Vec<String> {
    let p = pattern.trim().trim_end_matches("/**");
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        return vec![format!("read_file({})", home_dir().join(rest).display())];
    }
    if Path::new(p).is_absolute() || p.starts_with('/') { return vec![format!("read_file({p})")]; }
    let name = p.strip_prefix("**/").unwrap_or(p);
    let names: Vec<String> = if let Some(prefix) = name.strip_suffix('*') {
        ["local", "development", "production", "test"].iter().map(|v| format!("{prefix}{v}")).collect()
    } else { vec![name.into()] };
    read_dirs.iter().flat_map(|dir| names.iter().map(move |n| format!("read_file({})", dir.join(n).display()))).collect()
}

fn push_agy_rule_with_canon(out: &mut Vec<String>, kind: &str, path: &Path) {
    let raw = format!("{kind}({})", path.display());
    if !out.contains(&raw) { out.push(raw); }
    if let Ok(canon) = util::canonicalize(path) && canon != path {
        let cr = format!("{kind}({})", canon.display());
        if !out.contains(&cr) { out.push(cr); }
    }
}

pub fn agy_chat_settings(access: &ChatAccess, mode: ChatPermissionMode) -> Value {
    if mode == ChatPermissionMode::FullAccess {
        return json!({"agentMode": "", "allowNonWorkspaceAccess": true, "enableTerminalSandbox": false, "permissions": {"allow": [], "deny": []}});
    }
    let mcp_schema_dir = expand("~/.gemini/antigravity-cli/mcp").to_string_lossy().into_owned();
    // The legacy server key stays allowed: a user-owned agy MCP config may still use the pre-rename server key (see crate::base::legacy).
    let mut allow: Vec<String> = crate::base::legacy::MCP_SERVER_KEYS.iter().map(|k| format!("mcp({k}/*)")).collect();
    allow.push(format!("read_file({mcp_schema_dir})"));
    match &access.scope {
        Some(sc) => {
            for d in &sc.allow_read {
                push_agy_rule_with_canon(&mut allow, "read_file", d);
            }
        }
        None => {
            for d in &access.read_dirs {
                push_agy_rule_with_canon(&mut allow, "read_file", d);
            }
        }
    }
    if mode == ChatPermissionMode::Sandbox {
        for d in &access.writable_dirs {
            push_agy_rule_with_canon(&mut allow, "read_file", d);
            push_agy_rule_with_canon(&mut allow, "write_file", d);
        }
        let mut deny: Vec<String> = runtime::strings(&["execute_url(*)", "download_url(*)"]);
        if let Some(root) = access.read_dirs.first() {
            for rel in CHAT_PROTECTED_PATHS.iter().copied().chain(["memory"]) {
                let clean = rel.trim_end_matches("/**");
                push_agy_rule_with_canon(&mut deny, "write_file", &root.join(clean));
            }
        }
        let scoped_deny = access.scope.iter().flat_map(|sc| {
            agy_scope_rules("read_file", &sc.deny_read)
                .into_iter()
                .chain(agy_scope_rules("write_file", &sc.deny_read))
        });
        for rule in access.secrets.iter().flat_map(|p| {
            let reads = agy_read_rules(p, &access.read_dirs);
            let writes: Vec<String> = reads.iter().filter_map(|r| r.strip_prefix("read_file(").map(|rest| format!("write_file({rest}"))).collect();
            reads.into_iter().chain(writes)
        }).chain(scoped_deny) {
            if !deny.contains(&rule) { deny.push(rule); }
        }
        return json!({
            "toolPermission": "proceed-in-sandbox", "agentMode": "", "allowNonWorkspaceAccess": false,
            "enableTerminalSandbox": true, "permissions": {"allow": allow, "deny": deny},
        });
    }
    let mut deny: Vec<String> = ["write_file(*)", "read_url(*)", "execute_url(*)", "download_url(*)"]
        .into_iter().chain(AGY_CHAT_COMMAND_DENIES.iter().copied()).map(str::to_string).collect();
    let scoped_deny = access.scope.iter().flat_map(|sc| agy_scope_rules("read_file", &sc.deny_read));
    for rule in access.secrets.iter().flat_map(|p| agy_read_rules(p, &access.read_dirs)).chain(scoped_deny) {
        if !deny.contains(&rule) { deny.push(rule); }
    }
    json!({
        "toolPermission": "request-review", "agentMode": "", "allowNonWorkspaceAccess": false,
        "enableTerminalSandbox": true, "permissions": {"allow": allow, "deny": deny},
    })
}

/// Background-run agy permissions: reading and the Zeno MCP tools, never writing files, commands or the network (these
/// runs read what other people wrote). With a single-domain `scope` the repo-root grants are replaced by the scoped
/// lists; agy reads its workspace by default, so the other-domain denies are what actually fence the run.
pub fn agy_session_settings(root: &Path, scope: Option<&ScopePaths>) -> Value {
    let root_str = root.to_string_lossy().into_owned();
    let mcp_schema_dir = expand("~/.gemini/antigravity-cli/mcp").to_string_lossy().into_owned();
    let mut allow: Vec<String> = crate::base::legacy::MCP_SERVER_KEYS.iter().map(|k| format!("mcp({k}/*)")).collect();
    // Scoped runs get per-path grants instead of the repo root.
    match scope {
        Some(sc) => allow.extend(agy_scope_rules("read_file", &sc.allow_read)),
        None => allow.push(format!("read_file({root_str})")),
    }
    allow.push(format!("read_file({mcp_schema_dir})"));
    let mut deny: Vec<String> = runtime::strings(&["command(*)", "write_file(*)", "execute_url(*)", "download_url(*)"]);
    if let Some(sc) = scope { deny.extend(agy_scope_rules("read_file", &sc.deny_read)); }
    json!({"toolPermission": "request-review", "permissions": {"allow": allow, "deny": deny}})
}

const AGY_GLOBAL_MCP: &str = "~/.gemini/config/mcp_config.json";

/// Health warning when agy's global MCP config defines `zeno` without `--binding-file`: agy then uses it instead of
/// the workspace config, so background runs lose their MCP run binding (domain lock, chat-only tools refused).
pub fn agy_mcp_binding_warning(cfg: &BrainConfig) -> Option<String> { agy_binding_warning_at(cfg, &expand(AGY_GLOBAL_MCP)) }

pub(super) fn agy_binding_warning_at(cfg: &BrainConfig, global_cfg: &Path) -> Option<String> {
    let doc = util::read_json(global_cfg);
    let srv = crate::base::legacy::mcp_server_entry(&doc);
    let unbound = srv.is_object() && !srv["args"].as_array().is_some_and(|a| a.iter().any(|v| v == "--binding-file"));
    (cfg.mode == "local_cli" && cfg.provider == "agy" && unbound).then(|| {
        format!("agy 全局 MCP 配置（{AGY_GLOBAL_MCP}）中的 zeno 未带 --binding-file：后台运行的域绑定与「记忆仅限对话」不生效，请删除该条目或补上 --binding-file")
    })
}

pub(crate) fn agy_global_has_zeno() -> bool {
    let global_cfg = expand(AGY_GLOBAL_MCP);
    global_cfg.is_file() && crate::base::legacy::mcp_server_entry(&util::read_json(&global_cfg)).is_object()
}

pub fn ensure_agy_workspace_mcp(root: &Path) -> Result<()> {
    if agy_global_has_zeno() {
        return Ok(());
    }
    let path = root.join(".agents/mcp_config.json");
    let existing = if path.is_file() { Some(util::read_json(&path)) } else { None };
    let mut doc = existing.clone().unwrap_or_else(|| json!({}));
    if !doc.is_object() { doc = json!({}); }
    if !doc["mcpServers"].is_object() { doc["mcpServers"] = json!({}); }
    let binding_file = crate::data::mcp_binding::run_binding_path(root);
    // Generated file: drop a pre-rename entry so agy does not start the server twice.
    if let Some(servers) = doc["mcpServers"].as_object_mut() { servers.remove(crate::base::legacy::LEGACY_MCP_SERVER_KEY); }
    doc["mcpServers"]["zeno"] = json!({
        "command": mcp_binary_path().to_string_lossy(),
        "args": ["--root", root.to_string_lossy(), "--binding-file", binding_file.to_string_lossy()],
    });
    if existing.as_ref() == Some(&doc) { return Ok(()); }
    util::write_json(&path, &doc)
}

/// claude `--allowedTools` / `--disallowedTools` lists for a scoped background run.
pub(super) fn claude_scoped_rules(sc: &ScopePaths) -> (Vec<String>, Vec<String>) {
    let mut allowed = vec!["mcp__zeno__*".to_string()];
    allowed.extend(claude_scope_rules("Read", &sc.allow_read));
    (allowed, claude_scope_rules("Read", &sc.deny_read))
}
