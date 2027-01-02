//! Argv, stdin and host probes of the sandboxed single shots (guarantees per provider: `brain::oneshot`).
use super::{
    BrainConfig,
    oneshot::{Need, Session, UNSUPPORTED},
    providers::{STRIPPED_ENV, agy_stream_base_args, agy_user_stdin, append_agy_model_args, claude_path_rule, cli_env, push_opt_flag, toml_string},
};
use crate::base::{runtime, util::{self, Result, s}};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::{LazyLock, Mutex}};

const AGY_SANDBOX_DENY_ALL: &[&str] = &["command(*)", "write_file(*)", "read_file(*)", "mcp(*)", "read_url(*)", "execute_url(*)", "download_url(*)"];
const AGY_SANDBOX_READONLY_DENY: &[&str] = &["command(*)", "write_file(*)", "mcp(*)", "read_url(*)", "execute_url(*)", "download_url(*)"];
const CLAUDE_READONLY_TOOLS: &str = "Read,Glob,Grep";
/// codex features turned off for every sandboxed shot (anything that reaches beyond the read-only sandbox: plugin /
/// app connectors, hooks, browser / computer use, image generation, the code-mode host). Only the ones the installed
/// codex knows are passed (an unknown `--disable` is a hard error).
const CODEX_SANDBOX_OFF: &[&str] = &["plugins", "hooks", "apps", "browser_use", "computer_use", "image_generation", "code_mode_host"];
/// Text shots additionally lose every command tool; `shell_tool` must exist or the run fails closed.
const CODEX_COMMAND_TOOLS: &[&str] = &["shell_tool", "unified_exec"];
const CODEX_REQUIRED_TEXT_FEATURE: &str = "shell_tool";

/// What the installed CLI supports, probed before a sandboxed run (`claude --help`, `codex features list`, and the
/// enabled MCP servers from the user's codex config, which run outside codex's sandbox and are turned off one by one).
#[derive(Clone, Debug, Default)]
pub struct SandboxHost { pub claude_restricted: bool, pub codex_features: Vec<String>, pub codex_mcp_on: Vec<String> }

pub struct SandboxSpec<'a> {
    pub binary: &'a Path, pub prompt: &'a str, pub effort: &'a str, pub timeout: u64,
    /// `Text` only: every other run is without history.
    pub session: Session<'a>,
    /// agy single shots keep `cfg.extra_args` (unchanged behaviour); every other sandboxed run drops them.
    pub extra_args: bool,
    /// Working dir of the run: an empty private dir for `Text`, the canonical read dir for `ReadOnly`.
    pub cwd: &'a Path,
    /// claude `ReadOnly`: secret path patterns denied to `Read` / `Grep` / `Glob`.
    pub secrets: &'a [String],
    /// Optional JSON Schema string enforced by `claude --json-schema` (`structured_output`).
    pub json_schema: Option<&'a str>,
    pub host: &'a SandboxHost,
}

pub struct SandboxInvocation {
    pub args: Vec<String>, pub stdin: String,
    /// Kept alive for the duration of the run (agy `--settings` file).
    pub settings: Option<tempfile::NamedTempFile>,
}

/// Effort value as the provider's CLI spells it (codex has no `max`).
pub fn sandbox_effort(provider: &str, effort: &str) -> String {
    match (provider, effort.trim()) { ("codex", "max") => "xhigh".into(), (_, e) => e.into() }
}

fn toml_key(name: &str) -> String {
    if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) { name.into() } else { toml_string(name) }
}

/// Argv / stdin for one sandboxed single shot (see `brain::oneshot` for the guarantees per provider × need).
pub fn sandbox_args(root: &Path, provider: &str, cfg: &BrainConfig, need: &Need, sp: &SandboxSpec) -> Result<SandboxInvocation> {
    let session = if matches!(need, Need::Text) { sp.session } else { Session::Off };
    let resume = session.resumed().map(str::trim).filter(|id| !id.is_empty());
    let model = cfg.model.trim();
    let effort = sandbox_effort(provider, sp.effort);
    let mut args = vec![sp.binary.to_string_lossy().into_owned()];
    match provider {
        "agy" => {
            let (prefix, settings) = match need {
                Need::Text => ("zeno-agy-ss-settings-", json!({
                    "toolPermission": "request-review", "allowNonWorkspaceAccess": false, "permissions": {"allow": [], "deny": AGY_SANDBOX_DENY_ALL},
                })),
                Need::ReadOnly(dir) => ("zeno-agy-ro-settings-", json!({
                    "toolPermission": "request-review", "allowNonWorkspaceAccess": false, "enableTerminalSandbox": true,
                    "permissions": {"allow": [format!("read_file({})", dir.display())], "deny": AGY_SANDBOX_READONLY_DENY},
                })),
            };
            let settings_file = util::write_temp_json(prefix, &settings)?;
            if let Some(cid) = resume { args.extend(["--conversation".into(), cid.into()]); }
            agy_stream_base_args(&mut args, sp.timeout, Some(settings_file.path()));
            append_agy_model_args(&mut args, root, sp.binary, model, &effort);
            args.push("--sandbox".into());
            if sp.extra_args { args.extend(cfg.extra_args.iter().cloned()); }
            Ok(SandboxInvocation { args, stdin: agy_user_stdin(sp.prompt), settings: Some(settings_file) })
        }
        "claude" => {
            let tools = if matches!(need, Need::ReadOnly(_)) { CLAUDE_READONLY_TOOLS } else { "" };
            args.extend(runtime::strings(&["-p", "--output-format", "json"]));
            if session == Session::Off { args.push("--no-session-persistence".into()); }
            if !super::providers::claude::has_managed_mcp_config() { args.push("--strict-mcp-config".into()); }
            args.extend(runtime::strings(&[
                "--tools", tools,
                "--setting-sources", "", "--disable-slash-commands", "--permission-mode", "dontAsk",
            ]));
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--effort", &effort);
            if let Some(schema) = sp.json_schema.map(str::trim).filter(|s| !s.is_empty()) {
                args.extend(["--json-schema".into(), schema.into()]);
            }
            if let Some(id) = resume { args.extend(["--resume".into(), id.into()]); }
            if matches!(need, Need::ReadOnly(_)) {
                if sp.host.claude_restricted { args.push("--restricted".into()); }
                let deny: Vec<String> = sp.secrets.iter().map(|p| claude_path_rule("Read", p)).collect();
                args.extend(["--settings".into(), json!({"permissions": {"deny": deny}}).to_string()]);
            }
            Ok(SandboxInvocation { args, stdin: sp.prompt.into(), settings: None })
        }
        "codex" => {
            let text = matches!(need, Need::Text);
            if sp.host.codex_features.is_empty() { return Err(format!("{}: 无法读取 codex 功能列表，已拒绝沙箱单发", UNSUPPORTED)); }
            if text && !sp.host.codex_features.iter().any(|f| f == CODEX_REQUIRED_TEXT_FEATURE) {
                return Err(format!("{}: 当前 codex 无法关闭命令工具（缺少 {CODEX_REQUIRED_TEXT_FEATURE}），已拒绝沙箱单发", UNSUPPORTED));
            }
            args.push("exec".into());
            if session == Session::Off { args.push("--ephemeral".into()); }
            args.extend(runtime::strings(&["--skip-git-repo-check", "-C"]));
            args.push(sp.cwd.to_string_lossy().into_owned());
            args.extend(runtime::strings(&["-s", "read-only", "--json"]));
            let off = CODEX_COMMAND_TOOLS.iter().filter(|_| text).chain(CODEX_SANDBOX_OFF);
            for f in off.filter(|f| sp.host.codex_features.iter().any(|k| k == *f)) { args.extend(["--disable".into(), (*f).into()]); }
            args.extend(runtime::strings(&["-c", "agents.enabled=false", "-c", "web_search=\"disabled\"", "-c", "approval_policy=\"never\""]));
            for name in &sp.host.codex_mcp_on { args.extend(["-c".into(), format!("mcp_servers.{}.enabled=false", toml_key(name))]); }
            push_opt_flag(&mut args, "-m", model);
            if !effort.is_empty() { args.extend(["-c".into(), format!("model_reasoning_effort={}", toml_string(&effort))]); }
            // The sandbox flags go before the subcommand: `codex exec resume` has no `-s` / `-C` of its own.
            if let Some(id) = resume { args.extend(["resume".into(), id.into()]); }
            args.push("-".into());
            Ok(SandboxInvocation { args, stdin: sp.prompt.into(), settings: None })
        }
        other => Err(format!("{}: {other} 没有沙箱单发", UNSUPPORTED)),
    }
}

/// `(probe, binary)` → probed values.
type HostProbeCache = BTreeMap<(String, PathBuf), Vec<String>>;
static HOST_PROBES: LazyLock<Mutex<HostProbeCache>> = LazyLock::new(Default::default);

fn probe_lines(root: &Path, binary: &Path, args: &[&str], cwd: &Path) -> Option<String> {
    let mut argv = vec![binary.to_string_lossy().into_owned()];
    argv.extend(args.iter().map(|a| (*a).to_string()));
    let out = runtime::run_with_env(root, &argv, 15.0, Some(cwd), None, &cli_env(root), STRIPPED_ENV);
    (out.code == 0).then_some(out.stdout)
}

/// Cached per binary: claude builds with `--restricted` (file tools confined to the working dirs).
pub fn claude_supports_restricted(root: &Path, binary: &Path) -> bool {
    let key = ("claude_help".to_string(), binary.to_path_buf());
    if let Some(hit) = HOST_PROBES.lock().ok().and_then(|m| m.get(&key).cloned()) { return !hit.is_empty(); }
    let found = probe_lines(root, binary, &["--help"], root).is_some_and(|h| h.contains("--restricted"));
    if let Ok(mut m) = HOST_PROBES.lock() { m.insert(key, if found { vec!["--restricted".into()] } else { vec![] }); }
    found
}

/// Cached per binary: the feature names this codex accepts for `--disable` (removed features excluded).
pub fn codex_features(root: &Path, binary: &Path) -> Vec<String> {
    let key = ("codex_features".to_string(), binary.to_path_buf());
    if let Some(hit) = HOST_PROBES.lock().ok().and_then(|m| m.get(&key).cloned()) { return hit; }
    let feats: Vec<String> = probe_lines(root, binary, &["features", "list"], root).unwrap_or_default().lines().filter_map(|l| {
        let mut cols = l.split_whitespace();
        let (name, stage) = (cols.next()?, cols.next().unwrap_or(""));
        (stage != "removed" && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then(|| name.to_string())
    }).collect();
    if !feats.is_empty() && let Ok(mut m) = HOST_PROBES.lock() { m.insert(key, feats.clone()); }
    feats
}

/// The MCP servers the user's codex config (as seen from `cwd`) would start; plugin / app servers are excluded
/// because those features are disabled for the run. Not cached (the config can change between runs).
pub fn codex_enabled_mcp_servers(root: &Path, binary: &Path, cwd: &Path, features: &[String]) -> Result<Vec<String>> {
    let mut args = vec!["mcp", "list", "--json"];
    for f in ["plugins", "apps"].into_iter().filter(|f| features.iter().any(|k| k == f)) { args.extend(["--disable", f]); }
    let raw = probe_lines(root, binary, &args, cwd)
        .ok_or_else(|| format!("{}: 无法读取 codex MCP 配置，已拒绝沙箱单发", UNSUPPORTED))?;
    let doc: Value = serde_json::from_str(raw.trim()).map_err(|_| format!("{}: codex MCP 列表无法解析，已拒绝沙箱单发", UNSUPPORTED))?;
    Ok(doc.as_array().into_iter().flatten().filter(|x| x["enabled"] != false).map(|x| s(&x["name"])).filter(|n| !n.is_empty()).collect())
}

/// Thread id of a `codex exec --json` run. Only kept single shots use it: codex chat turns have no native resume.
pub(super) fn codex_thread_id(stdout: &str) -> String {
    stdout.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .find(|ev| ev["type"] == "thread.started").map(|ev| s(&ev["thread_id"])).unwrap_or_default()
}
