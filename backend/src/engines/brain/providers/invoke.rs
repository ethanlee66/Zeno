//! Command assembly and execution of background (non-chat) runs, and the argument helpers chats share.
use super::{
    CHAT_MCP_TOOL_TIMEOUT_MS, STRIPPED_ENV,
    agy, access::{agy_session_settings, claude_scoped_rules, ensure_agy_workspace_mcp, flag_safe}, cli_env, mcp_binary_path,
    parse::{CliRunResult, parse_output_full}, resolve_binary, round_dur, spec,
};
use crate::{base::{runtime, util::{self, Result}}, engines::brain::{BrainConfig, scope_paths::{self, ScopePaths}}};
use serde_json::json;
use std::{path::{Path, PathBuf}, time::Instant};

/// `prompt_file`: a temp file the args point at (Windows opencode); kept alive with the invocation, removed on drop.
pub struct Invocation { pub args: Vec<String>, pub stdin: Option<String>, pub preview: String, pub prompt_file: Option<tempfile::TempPath> }
pub(crate) fn toml_string(value: &str) -> String { serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\"")) }
/// opencode takes the prompt as a positional arg. On Windows it is an npm `.cmd` shim and std refuses `\r`/`\n` in
/// batch-file args, so the prompt goes to a private temp file via `-f` (message first: `-f` is a yargs array option).
pub(super) fn push_opencode_prompt(args: &mut Vec<String>, prompt: &str, windows: bool) -> Result<Option<tempfile::TempPath>> {
    if !windows { args.push(prompt.into()); return Ok(None); }
    let mut f = tempfile::Builder::new().prefix("zeno-opencode-prompt-").suffix(".md").tempfile()
        .map_err(|e| format!("创建 OpenCode 临时指令文件失败：{e}"))?;
    let _ = crate::base::platform::set_file_private(f.as_file());
    std::io::Write::write_all(f.as_file_mut(), prompt.as_bytes()).and_then(|_| f.as_file().sync_all())
        .map_err(|e| format!("写入 OpenCode 临时指令文件失败：{e}"))?;
    args.extend(["Follow the full task instructions in the attached file.".into(), "-f".into(), f.path().to_string_lossy().into_owned()]);
    Ok(Some(f.into_temp_path()))
}
/// A multi-line prompt in the argv of a Windows `.cmd` / `.bat` program fails at spawn ("batch file arguments are invalid").
pub(super) fn batch_argv_rejects(binary: &Path, prompt: &str, windows: bool) -> bool {
    windows && prompt.contains(['\r', '\n'])
        && binary.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}
pub(in crate::engines::brain) fn push_opt_flag(args: &mut Vec<String>, flag: &str, val: &str) { if !val.is_empty() { args.extend([flag.into(), val.into()]); } }

pub(in crate::engines::brain) fn agy_stream_base_args(args: &mut Vec<String>, timeout: u64, settings: Option<&Path>) {
    args.extend(runtime::strings(&["--input-format", "stream-json", "--output-format", "stream-json", "--disable-slash-commands"]));
    args.extend(["--print-timeout".into(), format!("{timeout}s")]);
    if let Some(p) = settings { args.extend(["--settings".into(), p.to_string_lossy().into_owned()]); }
}
pub(in crate::engines::brain) fn agy_user_stdin(prompt: &str) -> String { format!("{}\n", json!({"event": "user", "message": {"content": prompt}})) }

pub(in crate::engines::brain) fn invocation_preview(args: &[String], prompt: &str) -> String {
    args.iter().map(|a| {
        if a == prompt { "<prompt>".into() }
        else if a.chars().count() > 100 { format!("{}…", a.chars().take(97).collect::<String>()) }
        else { a.clone() }
    }).collect::<Vec<_>>().join(" ")
}

fn mcp_server_args(root: &Path, mcp_config: &Path) -> Vec<String> {
    let args: Vec<String> = crate::base::legacy::mcp_server_entry(&util::read_json(mcp_config))["args"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    if args.is_empty() { vec!["--root".into(), root.to_string_lossy().into_owned()] } else { args }
}

/// AGY accepts either a concrete model (with an effort suffix) or a model family plus an `--effort` that model has.
pub(crate) fn append_agy_model_args(args: &mut Vec<String>, root: &Path, binary: &Path, model: &str, effort: &str) {
    if model.is_empty() { return; }
    let (family, _) = agy::normalize_selection(model, "");
    let effort = agy::launch_effort(root, binary, &family, effort);
    if effort.is_empty() { args.extend(["--model".into(), model.into()]); }
    else { args.extend(["--model".into(), family, "--effort".into(), effort]); }
}

/// Single-domain scope of a background run: `paths` (None = cross-domain, repo-wide as before) and, for providers
/// without path-level permissions (codex / opencode / custom), the read-only view dir used as their working dir.
#[derive(Default)]
pub struct RunScope { pub paths: Option<ScopePaths>, pub workdir: Option<PathBuf> }

#[allow(clippy::too_many_arguments)]
pub fn build_invocation(
    root: &Path,
    cfg: &BrainConfig,
    binary: &Path,
    mcp_config: &Path,
    agy_settings: Option<&Path>,
    prompt: &str,
    domain: &str,
    is_probe: bool,
    scope: &RunScope,
) -> Result<Invocation> {
    let mcp_str = mcp_config.to_string_lossy().into_owned();
    let root_str = scope.workdir.as_deref().unwrap_or(root).to_string_lossy().into_owned();
    let mcp_bin = mcp_binary_path().to_string_lossy().into_owned();
    let model = cfg.model.trim();
    let effort = if is_probe && cfg.provider == "claude" && cfg.effort.trim().is_empty() { "low" } else { cfg.effort.trim() };
    let timeout = if is_probe { cfg.timeout_seconds.min(60) } else { cfg.timeout_seconds };
    let mut args = vec![binary.to_string_lossy().into_owned()];
    let mut stdin: Option<String> = None;
    let mut prompt_file = None;

    match cfg.provider.as_str() {
        "claude" => {
            args.extend(runtime::strings(&["-p", "--no-session-persistence", "--output-format", "json"]));
            if !super::claude::has_managed_mcp_config() {
                args.extend(runtime::strings(&["--mcp-config", &mcp_str, "--strict-mcp-config"]));
            }
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--effort", effort);
            args.extend(runtime::strings(&["--permission-mode", "dontAsk", "--permission-prompts", "none"]));
            if let Some(sc) = &scope.paths {
                let (allowed, denied) = claude_scoped_rules(sc);
                args.extend(["--tools".into(), "Read,Glob,Grep".into(), "--allowedTools".into(), flag_safe(&allowed).join(",")]);
                let deny_flags = flag_safe(&denied);
                if !deny_flags.is_empty() { args.push("--disallowedTools".into()); args.extend(deny_flags); }
                args.extend(["--settings".into(), json!({"permissions": {"allow": allowed, "deny": denied}}).to_string()]);
            } else {
                args.extend(runtime::strings(&[
                    "--tools", if is_probe { "Read" } else { "Read,Glob,Grep" },
                    "--allowedTools", if is_probe { "mcp__zeno__*,Read" } else { "mcp__zeno__*,Read,Glob,Grep" },
                ]));
            }
            args.extend(cfg.extra_args.iter().cloned());
            stdin = Some(prompt.into());
        }
        "codex" => {
            args.extend(runtime::strings(&["exec", "--ephemeral", "--skip-git-repo-check", "-C", &root_str, "--json"]));
            let serialized_args = mcp_server_args(root, mcp_config).iter().map(|a| toml_string(a)).collect::<Vec<_>>().join(",");
            args.extend([
                "-c".into(), format!("mcp_servers.zeno.command={}", toml_string(&mcp_bin)),
                "-c".into(), format!("mcp_servers.zeno.args=[{serialized_args}]"),
                "-c".into(), format!("mcp_servers.zeno.tool_timeout_sec={}", CHAT_MCP_TOOL_TIMEOUT_MS / 1000),
            ]);
            push_opt_flag(&mut args, "-m", model);
            if !effort.is_empty() { args.extend(["-c".into(), format!("model_reasoning_effort={}", toml_string(effort))]); }
            args.extend(runtime::strings(&["-s", "read-only"]));
            args.extend(cfg.extra_args.iter().cloned());
            args.push("-".into());
            stdin = Some(prompt.into());
        }
        "agy" => {
            agy_stream_base_args(&mut args, timeout, agy_settings);
            append_agy_model_args(&mut args, root, binary, model, effort);
            args.push("--sandbox".into());
            args.extend(cfg.extra_args.iter().cloned());
            stdin = Some(agy_user_stdin(prompt));
        }
        "opencode" => {
            args.extend(runtime::strings(&["run", "--dir", &root_str, "--format", "json"]));
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--variant", effort);
            args.extend(cfg.extra_args.iter().cloned());
            prompt_file = push_opencode_prompt(&mut args, prompt, cfg!(windows))?;
        }
        "custom" => {
            if cfg.custom.binary.trim().is_empty() { return Err("custom.binary 不能为空".into()); }
            let mut prompt_embedded = false;
            for raw_arg in &cfg.custom.args {
                if raw_arg.contains("{prompt}") { prompt_embedded = true; }
                args.push(raw_arg
                    .replace("{root}", &root_str).replace("{mcp_config}", &mcp_str)
                    .replace("{prompt}", prompt).replace("{domain}", domain)
                    .replace("{model}", model).replace("{effort}", effort));
            }
            args.extend(cfg.extra_args.iter().cloned());
            if !prompt_embedded {
                if cfg.custom.prompt_via == "arg" { args.push(prompt.into()); }
                else { stdin = Some(prompt.into()); }
            }
            if stdin.is_none() && batch_argv_rejects(binary, prompt, cfg!(windows)) {
                return Err("自定义 CLI 是 .cmd/.bat 脚本，Windows 不允许多行命令行参数：请把 custom.prompt_via 改为 stdin 并去掉 args 中的 {prompt}".into());
            }
        }
        other => return Err(format!("未知的 CLI provider: {other}")),
    }

    let preview = invocation_preview(&args, prompt);
    Ok(Invocation { args, stdin, preview, prompt_file })
}

pub fn execute(root: &Path, cfg: &BrainConfig, prompt: &str, domain: &str, is_probe: bool) -> Result<CliRunResult> {
    execute_with_binding(root, cfg, prompt, domain, is_probe, None, None, None)
}

pub fn tags_triage_run(cfg: &BrainConfig) -> bool {
    match cfg.provider.as_str() {
        "claude" | "codex" | "agy" => true,
        "custom" => cfg.custom.args.iter().any(|a| a.contains("{mcp_config}")),
        _ => false,
    }
}

/// `bind_domain`: MCP binding passed as explicit args (`all` for all-domain patrols). `run_token`: the agy run-binding
/// token, exported as `mcp_binding::ENV_RUN_TOKEN` to this run's MCP server only.
#[allow(clippy::too_many_arguments)]
pub fn execute_with_binding(
    root: &Path, cfg: &BrainConfig, prompt: &str, domain: &str, is_probe: bool, bind_domain: Option<&str>, triage_event: Option<&str>, run_token: Option<&str>,
) -> Result<CliRunResult> {
    let requested = if cfg.provider == "custom" { cfg.custom.binary.trim() }
        else if !cfg.binary.trim().is_empty() { cfg.binary.trim() }
        else { spec(&cfg.provider).map_or("", |p| p.default_binary) };
    let binary = resolve_binary(root, requested)
        .ok_or_else(|| format!("未找到 CLI 可执行文件：{requested}（请确认已安装并在 PATH / 自定义路径中可用）"))?;
    let mut mcp_args = vec!["--root".to_string(), root.to_string_lossy().into_owned()];
    if let Some(b) = bind_domain.filter(|_| !is_probe) { mcp_args.extend(crate::data::mcp_binding::explicit_args(b, crate::data::mcp_binding::PERM_TRIAGE)); }
    if let Some(event) = triage_event.map(str::trim).filter(|e| !e.is_empty() && !is_probe) {
        mcp_args.extend(["--triage-event".into(), event.into()]);
    }
    let mcp_file = util::write_temp_json("zeno-mcp-", &json!({"mcpServers": {"zeno": {"command": mcp_binary_path().to_string_lossy(), "args": mcp_args}}}))?;
    let paths = if is_probe { None } else { scope_paths::for_run(root, domain)? };
    // Providers without path-level permissions run single-domain jobs from a read-only view dir.
    let view = match (&paths, cfg.provider.as_str()) {
        (Some(sc), "codex" | "opencode" | "custom") => Some(scope_paths::build_view(root, sc)?),
        _ => None,
    };
    let scope = RunScope { workdir: view.as_ref().map(|v| v.path().to_path_buf()), paths };
    let agy_settings_file = if cfg.provider == "agy" {
        ensure_agy_workspace_mcp(root)?;
        Some(util::write_temp_json("zeno-agy-settings-", &agy_session_settings(root, scope.paths.as_ref()))?)
    } else { None };
    let inv = build_invocation(root, cfg, &binary, mcp_file.path(), agy_settings_file.as_ref().map(|f| f.path()), prompt, domain, is_probe, &scope)?;
    let timeout = if is_probe { cfg.timeout_seconds.min(60) } else { cfg.timeout_seconds };
    let started = Instant::now();
    let cwd = scope.workdir.as_deref().unwrap_or(root);
    let mut env = cli_env(root);
    if cfg.provider == "claude" { super::claude::apply_runtime_env(&mut env); }
    if let Some(tok) = run_token { env.insert(crate::data::mcp_binding::ENV_RUN_TOKEN.into(), tok.into()); }
    // Background runs never inherit a chat actor marker (it would give their MCP server the chat tool subset).
    let stripped: Vec<&str> = STRIPPED_ENV.iter().copied().chain([
        crate::data::mcp_binding::ENV_MCP_ACTOR,
        crate::data::mcp_binding::ENV_NONCE,
        crate::data::mcp_binding::ENV_URL,
        crate::data::mcp_binding::ENV_BIND_SESSION_ID,
        crate::data::mcp_binding::ENV_BIND_PROPOSAL_ID,
    ]).collect();
    let mut args = inv.args;
    let mut preview = inv.preview;
    let mut out = runtime::run_with_env(root, &args, timeout as f64, Some(cwd), inv.stdin.as_deref(), &env, &stripped);
    if cfg.provider == "agy" && out.code != 0 && agy::effort_unsupported_error(&out.stderr, &out.stdout) {
        let listed = agy::MODELS.known(root, &binary);
        if let Some(retry_args) = agy::retry_args_without_unsupported_effort(&args, &listed) {
            args = retry_args;
            preview = invocation_preview(&args, prompt);
            out = runtime::run_with_env(root, &args, timeout as f64, Some(cwd), inv.stdin.as_deref(), &env, &stripped);
        }
    }
    Ok(CliRunResult::from_parsed(parse_output_full(&cfg.provider, out.code, &out.stdout, &out.stderr), out.code, round_dur(started), preview, false))
}
