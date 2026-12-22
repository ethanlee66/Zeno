//! Compatibility with the project's former name ("Jarvis"). Every legacy spelling the backend still accepts lives here
//! (env vars, keychain service names, MCP tool names / resource URIs / server key); see docs/MIGRATING.md.
//! New names are always written and advertised; legacy ones are only read, so existing deployments keep working.
use std::{
    borrow::Cow,
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

const ENV_PREFIX: &str = "ZENO_";
pub const LEGACY_ENV_PREFIX: &str = "JARVIS_";
/// Both names of the data root variable, for child processes that must not learn it.
pub const ROOT_ENV_NAMES: [&str; 2] = ["ZENO_ROOT", "JARVIS_ROOT"];
const KEYCHAIN_PREFIX: &str = "zeno-";
const LEGACY_KEYCHAIN_PREFIX: &str = "jarvis-";
const TOOL_PREFIX: &str = "zeno_";
const LEGACY_TOOL_PREFIX: &str = "jarvis_";
const URI_SCHEME: &str = "zeno://";
const LEGACY_URI_SCHEME: &str = "jarvis://";
/// MCP server key in runner / client configs (`mcpServers.zeno`, `mcp__zeno__*`).
pub const MCP_SERVER_KEY: &str = "zeno";
/// Former MCP server key (`mcpServers.jarvis`, `mcp__jarvis__*`), still recognized in user-owned client configs.
pub const LEGACY_MCP_SERVER_KEY: &str = "jarvis";
/// Both keys, new first.
pub const MCP_SERVER_KEYS: [&str; 2] = [MCP_SERVER_KEY, LEGACY_MCP_SERVER_KEY];

/// The `mcpServers` entry under the new key, else under the legacy key.
pub fn mcp_server_entry(doc: &serde_json::Value) -> &serde_json::Value {
    let servers = &doc["mcpServers"];
    if servers[MCP_SERVER_KEY].is_object() { &servers[MCP_SERVER_KEY] } else { &servers[LEGACY_MCP_SERVER_KEY] }
}

/// GitHub OAuth client id baked in at build time under the legacy env name.
pub const BUILD_GITHUB_CLIENT_ID: Option<&str> = option_env!("JARVIS_GITHUB_CLIENT_ID");

static WARNED: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(|| Mutex::new(BTreeSet::new()));

fn nonempty(name: &str) -> Option<String> { std::env::var(name).ok().filter(|v| !v.trim().is_empty()) }

/// Reads env var `name`; when it is a `ZENO_*` name that is unset, falls back to the legacy `JARVIS_*` spelling and
/// logs a one-time deprecation notice (stderr; stdout may be a JSON-RPC channel).
pub fn env_var(name: &str) -> Option<String> {
    if let Some(v) = nonempty(name) { return Some(v); }
    let legacy = format!("{LEGACY_ENV_PREFIX}{}", name.strip_prefix(ENV_PREFIX)?);
    let v = nonempty(&legacy)?;
    if WARNED.lock().map(|mut w| w.insert(legacy.clone())).unwrap_or(false) {
        eprintln!("zeno: env {legacy} is deprecated; set {name} instead");
    }
    Some(v)
}

/// `env_compat("ROOT")` reads `ZENO_ROOT`, else legacy `JARVIS_ROOT`.
pub fn env_compat(suffix: &str) -> Option<String> { env_var(&format!("{ENV_PREFIX}{suffix}")) }

/// Where [`default_root`] found the data root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootSource {
    /// `ZENO_ROOT` (or legacy `JARVIS_ROOT`).
    Env,
    /// The checkout this binary was built from, because it holds `config/domains.json` (legacy single-dir setup).
    LegacyCodeDir,
    /// `~/ZenoData`.
    Default,
}
impl RootSource {
    pub fn as_str(self) -> &'static str {
        match self { Self::Env => "env", Self::LegacyCodeDir => "legacy-code-dir", Self::Default => "default" }
    }
}

/// Default data root directory name under the home directory.
pub const DEFAULT_ROOT_DIR: &str = "ZenoData";

/// Resolution order: `env_root` → `build_code_dir` when it holds `config/domains.json` → `<home>/ZenoData`.
pub fn resolve_root_with(env_root: Option<String>, build_code_dir: &Path, home: Option<PathBuf>) -> (PathBuf, RootSource) {
    if let Some(v) = env_root { return (PathBuf::from(v), RootSource::Env); }
    if build_code_dir.join("config/domains.json").is_file() { return (build_code_dir.to_path_buf(), RootSource::LegacyCodeDir); }
    (home.unwrap_or_default().join(DEFAULT_ROOT_DIR), RootSource::Default)
}

/// [`resolve_root_with`] for this process: `ZENO_ROOT` / `JARVIS_ROOT`, the build checkout, `$HOME/ZenoData`.
pub fn resolve_root() -> (PathBuf, RootSource) {
    let home = crate::platform::home_dir();
    resolve_root_with(env_compat("ROOT"), &crate::runtime::build_code_dir(), (!home.as_os_str().is_empty()).then_some(home))
}

/// Default `--root` for the binaries when neither the flag nor `ZENO_ROOT` (clap's own env) is set.
pub fn default_root() -> PathBuf { resolve_root().0 }

/// Startup-log label for the `--root` argument `id` of a parsed command line: `flag` / `env` when clap took it from
/// the command line / `ZENO_ROOT`, else where [`default_root`] found it.
pub fn root_source(matches: &clap::ArgMatches, id: &str) -> &'static str {
    match matches.value_source(id) {
        Some(clap::parser::ValueSource::CommandLine) => "flag",
        Some(clap::parser::ValueSource::EnvVariable) => "env",
        _ => resolve_root().1.as_str(),
    }
}

/// Webhook URL env var from before the T3 integration became an external runner; read after `ZENO_WEBHOOK_URL`.
pub const LEGACY_T3_WEBHOOK_ENV: &str = "ZENO_T3_WEBHOOK_URL";
/// Webhook URL keychain service from before the T3 runner extraction; read after `zeno-webhook-url`.
pub const LEGACY_T3_WEBHOOK_KEYCHAIN: &str = "zeno-t3-webhook-url";

/// Canonical Feishu card action: buttons on cards pushed before the T3 runner extraction carry `t3_approve` /
/// `t3_reject`, which map to `session_approve` / `session_reject`.
pub fn bot_card_action(act: &str) -> &str {
    match act {
        "t3_approve" => "session_approve",
        "t3_reject" => "session_reject",
        other => other,
    }
}

/// Canonical Feishu bot command: the former `/t3` (list pending T3 proposals) is now `/tasks`.
pub fn bot_command(text: &str) -> &str {
    match text {
        "/t3" => "/tasks",
        other => other,
    }
}

/// Legacy keychain service for a built-in `zeno-*` default (`zeno-webhook-url` → `jarvis-webhook-url`).
pub fn legacy_keychain_service(service: &str) -> Option<String> {
    service.strip_prefix(KEYCHAIN_PREFIX).map(|rest| format!("{LEGACY_KEYCHAIN_PREFIX}{rest}"))
}

/// Accepted keychain prefix for hook secrets (new `zeno-hook-`, legacy `jarvis-hook-` kept for configured hooks).
pub fn is_hook_keychain_service(service: &str) -> bool {
    [KEYCHAIN_PREFIX, LEGACY_KEYCHAIN_PREFIX].iter().any(|p| service.strip_prefix(p).is_some_and(|r| r.starts_with("hook-")))
}

/// Canonical MCP tool name: legacy `jarvis_x` and `mcp__jarvis__x` / `mcp__zeno__jarvis_x` map to `zeno_x`.
pub fn tool_name(name: &str) -> Cow<'_, str> {
    let bare = name.strip_prefix(&format!("mcp__{MCP_SERVER_KEY}__")).or_else(|| name.strip_prefix(&format!("mcp__{LEGACY_MCP_SERVER_KEY}__"))).unwrap_or(name);
    match bare.strip_prefix(LEGACY_TOOL_PREFIX) {
        Some(rest) => Cow::Owned(format!("{TOOL_PREFIX}{rest}")),
        None if bare.len() != name.len() => Cow::Owned(bare.to_string()),
        None => Cow::Borrowed(name),
    }
}

/// Canonical MCP resource URI: `jarvis://...` → `zeno://...`.
pub fn resource_uri(uri: &str) -> Cow<'_, str> {
    match uri.strip_prefix(LEGACY_URI_SCHEME) {
        Some(rest) => Cow::Owned(format!("{URI_SCHEME}{rest}")),
        None => Cow::Borrowed(uri),
    }
}

/// MCP tools and resources that no longer exist (an older agent manual or client config may still name them), with
/// the reason returned to the caller. Matched after [`tool_name`] / [`resource_uri`], so legacy spellings are covered.
const REMOVED: &[(&str, &str)] = &[
    ("zeno_write_brief", "the brief feature was removed; record results with zeno_add_todo / zeno_update_todo / zeno_complete_todo"),
    ("zeno://brief/latest", "the brief feature was removed; read todos with zeno_get_todos"),
];

/// Why a canonical tool name or resource URI was removed, if it was.
pub fn removed(name_or_uri: &str) -> Option<&'static str> { REMOVED.iter().find(|(n, _)| *n == name_or_uri).map(|(_, why)| *why) }

/// Renames a stored legacy `jarvis_x` object key to its `zeno_x` form (keeping an existing new key) and drops the old one.
pub fn migrate_key(obj: &mut serde_json::Value, new_key: &str) {
    let Some(rest) = new_key.strip_prefix(TOOL_PREFIX) else { return };
    let Some(map) = obj.as_object_mut() else { return };
    if let Some(old) = map.remove(&format!("{LEGACY_TOOL_PREFIX}{rest}")) { map.entry(new_key).or_insert(old); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_legacy_tool_names_and_uris() {
        assert_eq!(tool_name("jarvis_add_todo"), "zeno_add_todo");
        assert_eq!(tool_name("mcp__jarvis__jarvis_sync"), "zeno_sync");
        assert_eq!(tool_name("mcp__zeno__zeno_sync"), "zeno_sync");
        assert_eq!(tool_name("zeno_get_todos"), "zeno_get_todos");
        assert_eq!(tool_name("permission_prompt"), "permission_prompt");
        assert_eq!(resource_uri("jarvis://rules/soul"), "zeno://rules/soul");
        assert_eq!(resource_uri("zeno://rules/triage"), "zeno://rules/triage");
        assert_eq!(legacy_keychain_service("zeno-webhook-url").as_deref(), Some("jarvis-webhook-url"));
        assert_eq!(legacy_keychain_service("custom-name"), None);
        assert!(is_hook_keychain_service("zeno-hook-ci") && is_hook_keychain_service("jarvis-hook-ci") && !is_hook_keychain_service("x-hook-ci"));
        assert_eq!([bot_card_action("t3_approve"), bot_card_action("t3_reject"), bot_card_action("evo_approve")], ["session_approve", "session_reject", "evo_approve"]);
        assert_eq!([bot_command("/t3"), bot_command("/tasks"), bot_command("/evo")], ["/tasks", "/tasks", "/evo"]);
    }

    #[test]
    fn mcp_serves_legacy_tool_names_and_uris_but_lists_only_new_names() {
        use crate::{api::Api, mcp::handle, util::{self, s}};
        use serde_json::json;
        let root = util::test_root();
        let mut api = Api::new(root.path());
        let call = |api: &mut Api, name: &str, args: serde_json::Value| {
            let resp = handle(api, &json!({"id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap();
            serde_json::from_str::<serde_json::Value>(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        let added = call(&mut api, "jarvis_add_todo", json!({"domain": "personal", "title": "旧名工具调用"}));
        assert_eq!(added["ok"], true, "{added}");
        let todos = call(&mut api, "jarvis_get_todos", json!({"domain": "personal"}));
        assert!(todos.to_string().contains("旧名工具调用"), "{todos}");
        let listed = handle(&mut api, &json!({"id": 2, "method": "tools/list"})).unwrap()["result"]["tools"].to_string();
        assert!(listed.contains("\"zeno_add_todo\"") && !listed.contains(LEGACY_TOOL_PREFIX), "{listed}");
        let soul = handle(&mut api, &json!({"id": 3, "method": "resources/read", "params": {"uri": "jarvis://rules/soul"}})).unwrap();
        assert!(soul["error"].is_null() && s(&soul["result"]["contents"][0]["uri"]) == "zeno://rules/soul", "{soul}");
        let resources = handle(&mut api, &json!({"id": 4, "method": "resources/list"})).unwrap().to_string();
        assert!(!resources.contains(LEGACY_URI_SCHEME), "{resources}");
        let prompt = handle(&mut api, &json!({"id": 5, "method": "prompts/get", "params": {"name": "jarvis_daily_triage"}})).unwrap();
        assert!(prompt["error"].is_null(), "{prompt}");
        // Removed tools / resources answer with the reason instead of a bare "unknown".
        for name in ["zeno_write_brief", "jarvis_write_brief", "mcp__zeno__zeno_write_brief"] {
            let gone = handle(&mut api, &json!({"id": 6, "method": "tools/call", "params": {"name": name, "arguments": {"markdown": "x"}}})).unwrap();
            assert!(gone["error"]["message"].as_str().is_some_and(|m| m.contains("removed") && m.contains("zeno_write_brief")), "{gone}");
        }
        for uri in ["zeno://brief/latest", "jarvis://brief/latest"] {
            let gone = handle(&mut api, &json!({"id": 7, "method": "resources/read", "params": {"uri": uri}})).unwrap();
            assert!(gone["error"]["message"].as_str().is_some_and(|m| m.contains("removed")), "{gone}");
        }
    }

    #[test]
    fn legacy_root_env_selects_the_data_root() {
        unsafe {
            std::env::remove_var("ZENO_ROOT");
            std::env::set_var("JARVIS_ROOT", "/legacy/zeno-data");
        }
        assert_eq!(resolve_root(), (PathBuf::from("/legacy/zeno-data"), RootSource::Env));
        unsafe { std::env::remove_var("JARVIS_ROOT") };
        assert_ne!(resolve_root().1, RootSource::Env);
    }

    #[test]
    fn root_resolution_order_env_then_legacy_code_dir_then_home() {
        let (code, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let home_root = home.path().join(DEFAULT_ROOT_DIR);
        assert_eq!(resolve_root_with(None, code.path(), Some(home.path().into())), (home_root.clone(), RootSource::Default));
        // A checkout without config/domains.json is a code dir only; with it, a legacy single-dir setup.
        std::fs::create_dir_all(code.path().join("config")).unwrap();
        std::fs::write(code.path().join("config/domains.example.json"), "{}").unwrap();
        assert_eq!(resolve_root_with(None, code.path(), Some(home.path().into())).1, RootSource::Default);
        std::fs::write(code.path().join("config/domains.json"), "{}").unwrap();
        assert_eq!(resolve_root_with(None, code.path(), Some(home.path().into())), (code.path().to_path_buf(), RootSource::LegacyCodeDir));
        assert_eq!(resolve_root_with(Some("/data/z".into()), code.path(), Some(home.path().into())), (PathBuf::from("/data/z"), RootSource::Env));
        assert_eq!(resolve_root_with(None, Path::new("/nonexistent-code"), None).0, PathBuf::from(DEFAULT_ROOT_DIR));
        assert_eq!([RootSource::Env, RootSource::LegacyCodeDir, RootSource::Default].map(RootSource::as_str), ["env", "legacy-code-dir", "default"]);
    }

    #[test]
    fn env_prefers_zeno_and_falls_back_to_jarvis() {
        // Unique names: tests share the process environment.
        unsafe {
            std::env::remove_var("ZENO_COMPAT_TEST_A");
            std::env::set_var("JARVIS_COMPAT_TEST_A", "/legacy");
        }
        assert_eq!(env_compat("COMPAT_TEST_A").as_deref(), Some("/legacy"));
        unsafe { std::env::set_var("ZENO_COMPAT_TEST_A", "/new") };
        assert_eq!(env_compat("COMPAT_TEST_A").as_deref(), Some("/new"));
        assert_eq!(env_var("OTHER_UNSET_COMPAT_TEST"), None);
        unsafe {
            std::env::remove_var("ZENO_COMPAT_TEST_A");
            std::env::remove_var("JARVIS_COMPAT_TEST_A");
        }
    }
}
