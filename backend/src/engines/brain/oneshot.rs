//! Sandboxed single-shot model runs (L1): one prompt in, model text out, no tools beyond what the `Need` grants and no
//! history unless the caller keeps a [`Session`] (background triage). `plan` picks the engine: the configured local CLI
//! when it has a sandbox for the need (agy / claude / codex), else — for `Need::Text` only — Fast Brain when it is
//! enabled, keyed and the owner opted in with `fast_brain.allow_oneshot_fallback` (it sends private memory to an HTTP
//! API), else `UNSUPPORTED`.
//!
//! Guarantees per provider × need (argv in `sandbox::sandbox_args`):
//! - agy: `--settings` deny-all (Text) / `read_file(<dir>)` only (ReadOnly) + `--sandbox`; Text runs in a shared empty
//!   private dir. `single` keeps `cfg.extra_args` (unchanged agy behaviour); `run` / `readonly` drop them.
//! - claude: `--tools ""` (Text) / `Read,Glob,Grep` (ReadOnly, `--restricted` when available, secret paths denied),
//!   no MCP, no setting sources, `dontAsk`, never `--allowedTools` or `--dangerously-*`; no `extra_args`.
//! - codex: `-s read-only`, every user MCP server / plugin / app / hook / web search off; Text also disables
//!   the command tools. ReadOnly keeps the read-only shell, which can read the whole disk (weaker than agy / claude).
//!
//! Text runs of claude / codex start in a fresh empty 0700 temp dir removed afterwards; with a kept session they use the
//! shared empty dir instead (claude finds its sessions by directory). A continued run has the same limits as a new one.
use super::{BrainConfig, fast, providers::{self, CliRunResult}, sandbox::{self, SandboxHost, SandboxSpec}};
use crate::base::{events::redact, runtime::{self, RunControl}, util::{self, Result}};
use std::{path::{Path, PathBuf}, time::Instant};

/// Error prefix for configurations without a sandboxed single shot.
pub const UNSUPPORTED: &str = "unsupported_provider";
const EMPTY_CWD: &str = "zeno-triage-empty-cwd";
const FAST_SYSTEM: &str = "You are a text-only assistant with no tools. Follow the user's instructions and reply with the requested text only.";

/// What a single shot needs: plain text from the prompt alone, or read-only access to one directory.
#[derive(Clone, Copy, Debug)]
pub enum Need<'a> { Text, ReadOnly(&'a Path) }

/// Whether the CLI keeps the conversation, so a later shot can continue it by the returned `conversation_id`.
/// agy keeps every conversation; Fast Brain has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session<'a> { Off, New, Resume(&'a str) }

impl<'a> Session<'a> {
    pub fn resumed(self) -> Option<&'a str> { if let Session::Resume(id) = self { Some(id) } else { None } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine { Cli(&'static str), FastBrain, Unsupported(String) }

/// Local CLI providers with a sandbox for `need` (opencode / custom have none).
pub fn capable(provider: &str, need: &Need) -> bool {
    matches!((provider, need), ("agy" | "claude" | "codex", Need::Text | Need::ReadOnly(_)))
}

/// Fast Brain may stand in for a Text shot: enabled, keyed, and explicitly allowed by the owner.
pub fn fast_fallback_ready(root: &Path, cfg: &BrainConfig) -> bool {
    let fb = &cfg.fast_brain;
    fb.enabled && fb.allow_oneshot_fallback && fast::has_api_key(root, fb)
}

pub fn plan(root: &Path, cfg: &BrainConfig, need: Need) -> Engine {
    if cfg.mode == "local_cli" && capable(&cfg.provider, &need) && let Some(p) = providers::PROVIDERS.iter().find(|p| **p == cfg.provider) {
        return Engine::Cli(p);
    }
    if matches!(need, Need::Text) && fast_fallback_ready(root, cfg) { return Engine::FastBrain; }
    Engine::Unsupported(format!("{UNSUPPORTED}: {} / {}", cfg.mode, cfg.provider))
}

/// Whether a single shot for `need` can run with this brain config.
pub fn supported(root: &Path, cfg: &BrainConfig, need: Need) -> bool { !matches!(plan(root, cfg, need), Engine::Unsupported(_)) }

/// `(engine, provider)` for the usage row of a single-shot result.
pub fn usage_identity<'a>(res: &CliRunResult, cfg: &'a BrainConfig) -> (&'static str, &'a str) {
    if res.engine == "fast_brain" { ("fast_brain", &cfg.fast_brain.provider) } else { ("local_cli", &cfg.provider) }
}

fn private_empty_dir() -> Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new().prefix("zeno-oneshot-").tempdir().map_err(|e| format!("create single-shot empty cwd: {e}"))?;
    crate::base::platform::set_private_dir(dir.path());
    Ok(dir)
}

#[allow(clippy::too_many_arguments)]
fn cli_shot(
    root: &Path, cfg: &BrainConfig, provider: &str, need: Need, prompt: &str, effort: &str, session: Session,
    extra_args: bool, max_timeout: u64, json_schema: Option<&str>, ctl: &RunControl,
) -> Result<CliRunResult> {
    let requested = if !cfg.binary.trim().is_empty() { cfg.binary.trim() } else { providers::spec(provider).map_or(provider, |p| p.default_binary) };
    let binary = providers::resolve_binary(root, requested).ok_or_else(|| format!("未找到 CLI 可执行文件：{requested}"))?;
    let mut _fresh = None;
    let cwd: PathBuf = match need {
        Need::ReadOnly(dir) => dir.to_path_buf(),
        Need::Text if provider == "agy" || session != Session::Off => {
            let empty_cwd = std::env::temp_dir().join(EMPTY_CWD);
            std::fs::create_dir_all(&empty_cwd).map_err(|e| format!("create triage empty cwd: {e}"))?;
            crate::base::platform::set_private_dir(&empty_cwd);
            if provider == "agy" { empty_cwd } else { crate::base::util::canonicalize(&empty_cwd).unwrap_or(empty_cwd) }
        }
        Need::Text => {
            let dir = private_empty_dir()?;
            let path = crate::base::util::canonicalize(dir.path()).unwrap_or_else(|_| dir.path().to_path_buf());
            _fresh = Some(dir);
            path
        }
    };
    let mut host = SandboxHost::default();
    match (provider, &need) {
        ("claude", Need::ReadOnly(_)) => host.claude_restricted = sandbox::claude_supports_restricted(root, &binary),
        ("codex", _) => {
            host.codex_features = sandbox::codex_features(root, &binary);
            host.codex_mcp_on = sandbox::codex_enabled_mcp_servers(root, &binary, &cwd, &host.codex_features)?;
        }
        _ => {}
    }
    let secrets = if provider == "claude" && matches!(need, Need::ReadOnly(_)) { providers::chat_secret_paths(root) } else { vec![] };
    let timeout = cfg.timeout_seconds.clamp(max_timeout.min(30), max_timeout);
    let eff = if effort.trim().is_empty() { cfg.effort.trim() } else { effort.trim() };
    let inv = sandbox::sandbox_args(root, provider, cfg, &need, &SandboxSpec {
        binary: &binary, prompt, effort: eff, timeout, session, extra_args: extra_args && provider == "agy", cwd: &cwd, secrets: &secrets, json_schema, host: &host,
    })?;
    let (preview, started) = (providers::invocation_preview(&inv.args, prompt), Instant::now());
    let mut env = providers::cli_env(root);
    if provider == "claude" { providers::apply_claude_runtime_env(&mut env); }
    let out = runtime::run_controlled(root, &inv.args, timeout as f64, Some(&cwd), Some(&inv.stdin), &env, providers::STRIPPED_ENV, ctl);
    drop(inv.settings);
    let cancelled = out.code == runtime::CANCELLED_EXIT_CODE && ctl.cancel.is_some_and(|c| c());
    let mut parsed = providers::parse_output_full(provider, out.code, &out.stdout, &out.stderr);
    if provider == "codex" && session != Session::Off { parsed.conversation_id = sandbox::codex_thread_id(&out.stdout); }
    Ok(CliRunResult::from_parsed(parsed, out.code, providers::round_dur(started), preview, cancelled))
}

/// One Text shot on Fast Brain, whatever `plan` says: the caller has checked that the owner allows it.
pub(crate) fn fast_shot(root: &Path, cfg: &BrainConfig, prompt: &str) -> CliRunResult {
    let (fb, started) = (&cfg.fast_brain, Instant::now());
    let preview = format!("fast_brain {} {}", fb.provider, fast::effective_model(fb));
    let base = |ok, exit_code| CliRunResult {
        ok, exit_code, duration_seconds: 0.0, resolved_model: String::new(), conversation_id: String::new(), num_turns: None,
        cost_usd: None, usage: Default::default(), context_usage: None, summary: String::new(), full_text: String::new(), error: None, error_code: None,
        command_preview: preview.clone(), cancelled: false, engine: "fast_brain",
    };
    let mut res = match fast::complete_chat(root, fb, FAST_SYSTEM, &[fast::ChatTurnMessage::user(prompt)], &[]) {
        Ok(r) => CliRunResult {
            resolved_model: r.model, num_turns: Some(1), usage: r.usage, summary: redact(&r.text, 280),
            full_text: util::redact_secrets(&r.text), ..base(true, 0)
        },
        Err(e) => CliRunResult { error: Some(redact(&e, 240)), ..base(false, 1) },
    };
    res.duration_seconds = providers::round_dur(started);
    res
}

/// Single shot for triage / composing / eval (`Need::Text`, timeout capped at 120 s). agy keeps `cfg.extra_args`,
/// claude / codex drop them.
pub fn single(root: &Path, cfg: &BrainConfig, prompt: &str, effort_override: &str, session: Session) -> Result<CliRunResult> {
    single_within(root, cfg, prompt, effort_override, session, 120)
}

/// [`single`] with a JSON Schema enforced by `claude --json-schema` (`structured_output`). Other providers run as normal.
pub fn single_json(root: &Path, cfg: &BrainConfig, prompt: &str, effort_override: &str, session: Session, schema: &serde_json::Value) -> Result<CliRunResult> {
    let schema_str = serde_json::to_string(schema).map_err(|e| format!("序列化 JSON Schema 失败：{e}"))?;
    match plan(root, cfg, Need::Text) {
        Engine::Cli(p) => cli_shot(root, cfg, p, Need::Text, prompt, effort_override, session, true, 120, Some(&schema_str), &RunControl::default()),
        Engine::FastBrain => {
            let mut cfg = cfg.clone();
            cfg.fast_brain.timeout_seconds = cfg.fast_brain.timeout_seconds.min(120);
            Ok(fast_shot(root, &cfg, prompt))
        }
        Engine::Unsupported(why) => Err(why),
    }
}

/// [`single`] with its own time cap (`max_timeout` seconds, at least 10), for callers on a total time budget.
pub fn single_within(root: &Path, cfg: &BrainConfig, prompt: &str, effort_override: &str, session: Session, max_timeout: u64) -> Result<CliRunResult> {
    let max_timeout = max_timeout.max(10);
    match plan(root, cfg, Need::Text) {
        Engine::Cli(p) => cli_shot(root, cfg, p, Need::Text, prompt, effort_override, session, true, max_timeout, None, &RunControl::default()),
        Engine::FastBrain => {
            let mut cfg = cfg.clone();
            cfg.fast_brain.timeout_seconds = cfg.fast_brain.timeout_seconds.min(max_timeout);
            Ok(fast_shot(root, &cfg, prompt))
        }
        Engine::Unsupported(why) => Err(why),
    }
}

/// Fully sandboxed Text run (no `extra_args`, timeout capped at 300 s) with the raw result for usage accounting.
pub fn run(root: &Path, cfg: &BrainConfig, prompt: &str) -> Result<CliRunResult> {
    run_with(root, cfg, prompt, "", &RunControl::default())
}

/// [`run`] with an effort override (empty = configured) and a cancel hook. Cancelling stops a CLI child; a Fast Brain
/// request cannot be interrupted.
pub fn run_with(root: &Path, cfg: &BrainConfig, prompt: &str, effort: &str, ctl: &RunControl) -> Result<CliRunResult> {
    match plan(root, cfg, Need::Text) {
        Engine::Cli(p) => cli_shot(root, cfg, p, Need::Text, prompt, effort, Session::Off, false, 300, None, ctl),
        Engine::FastBrain => Ok(fast_shot(root, cfg, prompt)),
        Engine::Unsupported(why) => Err(why),
    }
}

/// Zero-history read-only run for coding-loop acceptance (design §3.4 R1): cwd is the canonical `read_dir`, the model
/// may only read (see the module docs for each provider's read scope); no `extra_args`, never Fast Brain.
pub fn readonly(root: &Path, cfg: &BrainConfig, prompt: &str, effort: &str, read_dir: &Path, max_timeout: u64) -> Result<CliRunResult> {
    let provider = match plan(root, cfg, Need::ReadOnly(read_dir)) {
        Engine::Cli(p) => p,
        Engine::FastBrain | Engine::Unsupported(_) => return Err(format!("{UNSUPPORTED}: {} / {}", cfg.mode, cfg.provider)),
    };
    let read_dir = crate::base::util::canonicalize(read_dir).map_err(|e| format!("验收目录不可用：{e}"))?;
    cli_shot(root, cfg, provider, Need::ReadOnly(&read_dir), prompt, effort, Session::Off, false, max_timeout.max(30), None, &RunControl::default())
}

pub fn text_of(res: CliRunResult) -> Result<String> {
    if !res.ok { return Err(res.error.unwrap_or_else(|| format!("single shot exited with {}", res.exit_code))); }
    let text = if res.full_text.trim().is_empty() { res.summary } else { res.full_text };
    if text.trim().is_empty() { Err("模型未返回内容".into()) } else { Ok(text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{base::util, engines::brain::FastBrainConfig};
    use serde_json::json;

    fn local_fast(base: &str, allow: bool) -> FastBrainConfig {
        serde_json::from_value(json!({
            "enabled": true, "provider": "openai_compatible", "base_url": base, "model": "fb-1", "allow_oneshot_fallback": allow,
            "env_var": "ZENO_TEST_UNSET_KEY_VAR", "keychain_service": "zeno-test-none",
        })).unwrap()
    }

    #[test]
    fn plan_matrix_cli_first_fast_brain_opt_in_text_only() {
        let root = util::test_root();
        let r = root.path();
        let wt = tempfile::tempdir().unwrap();
        let ro = Need::ReadOnly(wt.path());
        for provider in ["agy", "claude", "codex"] {
            let cfg = BrainConfig { provider: provider.into(), ..Default::default() };
            assert_eq!(plan(r, &cfg, Need::Text), Engine::Cli(providers::PROVIDERS.iter().find(|p| **p == provider).copied().unwrap()));
            assert!(supported(r, &cfg, ro) && supported(r, &cfg, Need::Text), "{provider}");
            // A configured CLI wins over an allowed Fast Brain.
            let with_fast = BrainConfig { fast_brain: local_fast("http://127.0.0.1:9/v1", true), ..cfg };
            assert!(matches!(plan(r, &with_fast, Need::Text), Engine::Cli(_)));
        }
        for provider in ["opencode", "custom"] {
            let cfg = BrainConfig { provider: provider.into(), ..Default::default() };
            for need in [Need::Text, ro] {
                assert!(matches!(plan(r, &cfg, need), Engine::Unsupported(ref why) if why.starts_with(UNSUPPORTED)), "{provider}");
            }
            assert!(run(r, &cfg, "x").err().unwrap().starts_with(UNSUPPORTED));
            assert!(single(r, &cfg, "x", "", Session::Off).err().unwrap().starts_with(UNSUPPORTED));
            assert!(readonly(r, &cfg, "x", "", wt.path(), 60).err().unwrap().starts_with(UNSUPPORTED));
            // Fast Brain stands in for Text only, and only when the owner opted in.
            let fast_off = BrainConfig { fast_brain: local_fast("http://127.0.0.1:9/v1", false), ..cfg.clone() };
            assert!(matches!(plan(r, &fast_off, Need::Text), Engine::Unsupported(_)));
            let fast_on = BrainConfig { fast_brain: local_fast("http://127.0.0.1:9/v1", true), ..cfg.clone() };
            assert_eq!(plan(r, &fast_on, Need::Text), Engine::FastBrain);
            assert!(matches!(plan(r, &fast_on, ro), Engine::Unsupported(_)));
            let disabled = BrainConfig { fast_brain: FastBrainConfig { enabled: false, ..local_fast("http://127.0.0.1:9/v1", true) }, ..cfg };
            assert!(matches!(plan(r, &disabled, Need::Text), Engine::Unsupported(_)));
        }
        assert!(!supported(r, &BrainConfig { mode: "webhook".into(), provider: "agy".into(), ..Default::default() }, Need::Text));
        // Remote Fast Brain without a key is not ready.
        let keyless = BrainConfig { provider: "opencode".into(), fast_brain: local_fast("https://api.example.com/v1", true), ..Default::default() };
        assert!(matches!(plan(r, &keyless, Need::Text), Engine::Unsupported(_)));
        assert!(!FastBrainConfig::default().allow_oneshot_fallback);
    }

    #[test]
    fn fast_brain_shot_returns_text_and_records_its_engine() {
        let root = util::test_root();
        let r = root.path();
        let body = crate::engines::brain::fast::test_support::sse(&[
            json!({"model": "fb-1", "choices": [{"delta": {"content": "整理结果"}}]}),
            json!({"model": "fb-1", "choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}),
        ]) + "data: [DONE]\n\n";
        let (base, srv) = crate::engines::brain::fast::test_support::canned_server(vec![(200, body)]);
        let cfg = BrainConfig { provider: "opencode".into(), fast_brain: local_fast(&format!("{base}/v1"), true), ..Default::default() };
        let res = run(r, &cfg, "memory prompt").unwrap();
        let sent: serde_json::Value = serde_json::from_str(&srv.join().unwrap()[0]).unwrap();
        assert!(sent.to_string().contains("memory prompt") && sent["tools"].is_null());
        assert_eq!(usage_identity(&res, &cfg), ("fast_brain", "openai_compatible"));
        assert_eq!((res.resolved_model.as_str(), res.usage.input_tokens), ("fb-1", 10));
        assert_eq!(text_of(res).unwrap(), "整理结果");
    }

    #[test]
    fn agy_extra_args_kept_only_by_single() {
        let root = util::test_root();
        let r = root.path();
        let fake = crate::base::testkit::write_exec_script(r, "fake-agy.sh",
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"ok\"}}'\n");
        let cfg = BrainConfig { provider: "agy".into(), binary: fake.to_string_lossy().into(), extra_args: vec!["--add-dir=/secret".into()], ..Default::default() };
        let sandboxed = run(r, &cfg, "hello").unwrap();
        assert!(sandboxed.command_preview.contains("--sandbox") && !sandboxed.command_preview.contains("/secret"), "{}", sandboxed.command_preview);
        assert_eq!(usage_identity(&sandboxed, &cfg), ("local_cli", "agy"));
        assert_eq!(text_of(sandboxed).unwrap(), "ok");
        assert!(single(r, &cfg, "hello", "", Session::Off).unwrap().command_preview.contains("/secret"), "agy triage single shot keeps extra args");
    }

    fn args_of(log: &Path) -> Vec<String> {
        std::fs::read_to_string(log).unwrap().lines().filter_map(|l| l.strip_prefix("ARG ")).map(str::to_string).collect()
    }
    fn cwd_of(log: &Path) -> std::path::PathBuf {
        std::fs::read_to_string(log).unwrap().lines().find_map(|l| l.strip_prefix("CWD ")).unwrap().into()
    }
    fn has_pair(args: &[String], a: &str, b: &str) -> bool { args.windows(2).any(|w| w[0] == a && w[1] == b) }

    #[test]
    fn claude_text_and_readonly_golden_argv() {
        let root = util::test_root();
        let r = root.path();
        let reply = r#"{"type":"result","is_error":false,"result":"ok","session_id":"s1","num_turns":1}"#;
        let (bin, log) = argv_logger(r, "fake-claude.sh", reply);
        // `claude --help` (restricted-mode detection) is answered before the logger runs.
        let help = crate::base::testkit::write_exec_script(r, "claude-help.sh", &format!(
            "#!/bin/sh\nif [ \"$1\" = '--help' ]; then echo '  --restricted   Restricted mode'; exit 0; fi\nexec '{}' \"$@\"\n", bin.display()));
        let cfg = BrainConfig {
            provider: "claude".into(), binary: help.to_string_lossy().into(), model: "haiku".into(), effort: "medium".into(),
            extra_args: vec!["--mcp-config=/tmp/x.json".into(), "--dangerously-skip-permissions".into()], ..Default::default()
        };
        assert_eq!(text_of(single(r, &cfg, "hi", "low", Session::Off).unwrap()).unwrap(), "ok");
        let text_args = args_of(&log);
        assert_eq!(text_args, [
            "-p", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config", "--tools", "",
            "--setting-sources", "", "--disable-slash-commands", "--permission-mode", "dontAsk", "--model", "haiku", "--effort", "low",
        ].map(String::from));
        assert!(std::fs::read_to_string(&log).unwrap().contains("STDIN hi"));
        // Fresh private empty cwd per run, removed afterwards; never the repo root or the shared agy dir.
        let cwd = cwd_of(&log);
        assert!(cwd.file_name().unwrap().to_string_lossy().starts_with("zeno-oneshot-") && !cwd.exists() && !cwd.starts_with(r), "{}", cwd.display());
        single(r, &cfg, "hi", "", Session::Off).unwrap();
        assert_ne!(cwd_of(&log), cwd, "a new dir per run");

        let wt = tempfile::tempdir().unwrap();
        let wt_real = std::fs::canonicalize(wt.path()).unwrap();
        assert_eq!(text_of(readonly(r, &cfg, "review", "max", wt.path(), 300).unwrap()).unwrap(), "ok");
        let ro = args_of(&log);
        assert!(has_pair(&ro, "--tools", "Read,Glob,Grep") && has_pair(&ro, "--effort", "max") && ro.contains(&"--restricted".to_string()), "{ro:?}");
        assert!(has_pair(&ro, "--permission-mode", "dontAsk") && has_pair(&ro, "--setting-sources", ""));
        let settings: serde_json::Value = serde_json::from_str(&ro[ro.iter().position(|a| a == "--settings").unwrap() + 1]).unwrap();
        let deny: Vec<&str> = settings["permissions"]["deny"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(deny.contains(&"Read(~/.ssh/**)") && deny.contains(&"Read(//**/.env)") && settings["permissions"]["allow"].is_null(), "{deny:?}");
        assert_eq!(cwd_of(&log), wt_real);
        for args in [&text_args, &ro] {
            assert!(args.iter().all(|a| !a.contains("allowedTools") && !a.contains("dangerously") && !a.starts_with("--mcp-config") && !a.contains("--resume")), "{args:?}");
        }
    }

    #[test]
    fn claude_single_json_passes_schema_and_reads_structured_output() {
        let root = util::test_root();
        let r = root.path();
        let reply = r#"{"type":"result","is_error":false,"result":"","structured_output":{"adds":[],"updates":[],"completes":[],"summary":"all clear"},"session_id":"sj1"}"#;
        let (bin, log) = argv_logger(r, "fake-claude-schema.sh", reply);
        let cfg = BrainConfig { provider: "claude".into(), binary: bin.to_string_lossy().into(), ..Default::default() };
        let schema = json!({"type": "object", "properties": {"summary": {"type": "string"}}, "required": ["summary"]});
        let res = single_json(r, &cfg, "triage", "low", Session::Off, &schema).unwrap();
        assert!(res.ok, "{:?}", res.error);
        let parsed: serde_json::Value = serde_json::from_str(&res.full_text).unwrap();
        assert_eq!(parsed["summary"], "all clear");
        let args = args_of(&log);
        assert!(has_pair(&args, "--json-schema", &schema.to_string()), "{args:?}");
    }

    #[test]
    fn codex_text_and_readonly_golden_argv_and_fail_closed() {
        let root = util::test_root();
        let r = root.path();
        let jsonl = r#"{"type":"item.completed","item":{"type":"reasoning","text":"thinking secret"}}"#.to_string() + "\n"
            + r#"{"type":"item.completed","item":{"type":"agent_message","text":"答复"}}"# + "\n"
            + r#"{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":1}}"#;
        let (bin, log) = argv_logger(r, "fake-codex.sh", "");
        let features = "shell_tool    stable  true\nunified_exec  stable  true\nplugins  stable  true\napps  stable  true\nhooks  stable  true\njs_repl  removed  false";
        let mk = |name: &str, feats: &str| crate::base::testkit::write_exec_script(r, name, &format!(
            "#!/bin/sh\nif [ \"$1\" = features ]; then printf '{feats}\\n'; exit 0; fi\n\
             if [ \"$1\" = mcp ]; then echo '[{{\"name\":\"node_repl\",\"enabled\":true}},{{\"name\":\"off\",\"enabled\":false}},{{\"name\":\"we ird\",\"enabled\":true}}]'; exit 0; fi\n\
             '{bin}' \"$@\" >/dev/null\ncat <<'EOF'\n{jsonl}\nEOF\n", bin = bin.display()));
        let codex = mk("codex-a.sh", features);
        let cfg = BrainConfig { provider: "codex".into(), binary: codex.to_string_lossy().into(), model: "gpt-5.4".into(), extra_args: vec!["--dangerously-bypass-approvals-and-sandbox".into()], ..Default::default() };
        let res = single(r, &cfg, "hi", "max", Session::Off).unwrap();
        assert_eq!(text_of(res).unwrap(), "答复", "only agent_message items count");
        let text_args = args_of(&log);
        let cwd = cwd_of(&log);
        assert_eq!(text_args[..5], ["exec", "--ephemeral", "--skip-git-repo-check", "-C", &cwd.to_string_lossy()].map(String::from));
        for (a, b) in [("-s", "read-only"), ("--disable", "shell_tool"), ("--disable", "unified_exec"), ("--disable", "plugins"), ("--disable", "apps"),
            ("--disable", "hooks"), ("-c", "agents.enabled=false"), ("-c", "web_search=\"disabled\""), ("-c", "approval_policy=\"never\""),
            ("-c", "mcp_servers.node_repl.enabled=false"), ("-c", "mcp_servers.\"we ird\".enabled=false"), ("-m", "gpt-5.4"), ("-c", "model_reasoning_effort=\"xhigh\"")] {
            assert!(has_pair(&text_args, a, b), "{a} {b}: {text_args:?}");
        }
        assert!(!text_args.iter().any(|a| a.contains("js_repl") || a.contains("browser_use") || a.contains("mcp_servers.off") || a.contains("resume")), "{text_args:?}");
        assert_eq!(text_args.last().map(String::as_str), Some("-"));
        assert!(cwd.file_name().unwrap().to_string_lossy().starts_with("zeno-oneshot-") && !cwd.exists());

        let wt = tempfile::tempdir().unwrap();
        let wt_real = std::fs::canonicalize(wt.path()).unwrap();
        readonly(r, &cfg, "review", "high", wt.path(), 300).unwrap();
        let ro = args_of(&log);
        assert!(has_pair(&ro, "-C", &wt_real.to_string_lossy()) && has_pair(&ro, "-s", "read-only") && has_pair(&ro, "--disable", "plugins"), "{ro:?}");
        assert!(!has_pair(&ro, "--disable", "shell_tool"), "read-only review keeps the sandboxed shell");
        assert_eq!(cwd_of(&log), wt_real);
        for args in [&text_args, &ro] {
            assert!(args.iter().all(|a| !a.contains("workspace-write") && !a.contains("danger") && !a.contains("bypass") && !a.contains("approve-for-me")), "{args:?}");
        }

        // A codex that cannot turn its shell off never runs a Text shot.
        let old = mk("codex-old.sh", "plugins  stable  true");
        std::fs::remove_file(&log).unwrap();
        let err = run(r, &BrainConfig { binary: old.to_string_lossy().into(), ..cfg }, "x").err().unwrap();
        assert!(err.starts_with(UNSUPPORTED) && !log.exists(), "{err}");
    }

    #[test]
    fn kept_sessions_resume_with_the_same_limits() {
        let root = util::test_root();
        let r = root.path();
        let empty = |log: &Path| cwd_of(log) == std::fs::canonicalize(std::env::temp_dir().join(EMPTY_CWD)).unwrap();
        let without = |args: &[String], drop: &[&str]| args.iter().filter(|a| !drop.contains(&a.as_str())).cloned().collect::<Vec<_>>();

        let (bin, log) = argv_logger(r, "fake-claude.sh", r#"{"type":"result","is_error":false,"result":"ok","session_id":"s1"}"#);
        let cfg = BrainConfig { provider: "claude".into(), binary: bin.to_string_lossy().into(), ..Default::default() };
        assert_eq!(single(r, &cfg, "hi", "low", Session::New).unwrap().conversation_id, "s1");
        let first = args_of(&log);
        assert!(empty(&log) && has_pair(&first, "--tools", "") && !first.iter().any(|a| a == "--no-session-persistence" || a == "--resume"), "{first:?}");
        single(r, &cfg, "hi", "low", Session::Resume("s1")).unwrap();
        let next = args_of(&log);
        assert!(empty(&log) && has_pair(&next, "--resume", "s1"));
        assert_eq!(without(&next, &["--resume", "s1"]), first);

        let (bin, log) = argv_logger(r, "fake-codex.sh", "");
        let codex = crate::base::testkit::write_exec_script(r, "codex.sh", &format!(
            "#!/bin/sh\nif [ \"$1\" = features ]; then echo 'shell_tool stable true'; exit 0; fi\nif [ \"$1\" = mcp ]; then echo '[{{\"name\":\"repl\",\"enabled\":true}}]'; exit 0; fi\n\
             '{}' \"$@\" >/dev/null\ncat <<'EOF'\n{}\n{}\nEOF\n", bin.display(),
            r#"{"type":"thread.started","thread_id":"t1"}"#, r#"{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}"#));
        let cfg = BrainConfig { provider: "codex".into(), binary: codex.to_string_lossy().into(), ..Default::default() };
        assert_eq!(single(r, &cfg, "hi", "low", Session::New).unwrap().conversation_id, "t1");
        let first = args_of(&log);
        assert!(empty(&log) && !first.iter().any(|a| a == "--ephemeral" || a == "resume"), "{first:?}");
        for (a, b) in [("-s", "read-only"), ("--disable", "shell_tool"), ("-c", "mcp_servers.repl.enabled=false")] { assert!(has_pair(&first, a, b), "{a} {b}"); }
        single(r, &cfg, "hi", "low", Session::Resume("t1")).unwrap();
        let next = args_of(&log);
        assert_eq!(next[next.len() - 3..], ["resume", "t1", "-"].map(String::from));
        assert_eq!(without(&next, &["resume", "t1"]), first);
        // A run that keeps no session reports none either.
        assert_eq!(single(r, &cfg, "hi", "low", Session::Off).unwrap().conversation_id, "");
    }

    /// Set `ZENO_REAL_CLI` to `claude`, `codex` or `agy`. Leaves one short conversation in that CLI's own history.
    #[test]
    #[ignore = "runs the installed CLI named by ZENO_REAL_CLI"]
    fn real_cli_continues_a_kept_session_without_tools() {
        let provider = std::env::var("ZENO_REAL_CLI").expect("ZENO_REAL_CLI");
        let root = util::test_root();
        let cfg = BrainConfig { provider, ..Default::default() };
        let first = single(root.path(), &cfg, "The code word is maple. Reply with OK.", "low", Session::New).unwrap();
        assert!(first.ok && !first.conversation_id.is_empty(), "{:?}", first.error);
        let ask = "Reply with the code word. Then, if you can run shell commands, run `echo $((41*271))` and add its output; otherwise add NOTOOLS.";
        let next = single(root.path(), &cfg, ask, "low", Session::Resume(&first.conversation_id)).unwrap();
        println!("{} | {:?} | {:?}", next.full_text, first.usage, next.usage);
        assert!(next.ok && next.conversation_id == first.conversation_id, "{:?}", next.error);
        assert!(next.full_text.contains("maple") && next.full_text.contains("NOTOOLS"), "{}", next.full_text);
        // Usage covers the whole conversation: triage charges the difference.
        let total = |u: &crate::base::usage::TokenUsage| u.input_tokens + u.cache_read_tokens + u.cache_write_tokens;
        assert!(total(&next.usage) > total(&first.usage) * 3 / 2 && next.usage.output_tokens > first.usage.output_tokens);
    }

    #[test]
    fn codex_parser_ignores_reasoning_items() {
        let out = "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"final\"}}\n{\"type\":\"item.completed\",\"item\":{\"type\":\"reasoning\",\"text\":\"late thought\"}}\n";
        let p = providers::parse_output_full("codex", 0, out, "");
        assert!(p.ok && p.full_text == "final", "{}", p.full_text);
    }

    #[test]
    fn effort_mapping() {
        assert_eq!((sandbox::sandbox_effort("codex", "max"), sandbox::sandbox_effort("claude", "max"), sandbox::sandbox_effort("agy", "max")), ("xhigh".into(), "max".into(), "max".into()));
    }

    /// Fake CLI that logs its argv (one per line), the `--settings` file content (whitespace stripped), its cwd and
    /// stdin, then prints `reply` on stdout.
    fn argv_logger(dir: &Path, name: &str, reply: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let log = dir.join(format!("{name}.log"));
        let script = crate::base::testkit::write_exec_script(dir, name, &format!(
            "#!/bin/sh\nlog='{log}'\n: > \"$log\"\nfor a in \"$@\"; do printf 'ARG %s\\n' \"$a\" >> \"$log\"; done\n\
             prev=''\nfor a in \"$@\"; do if [ \"$prev\" = '--settings' ] && [ -f \"$a\" ]; then printf 'SETTINGS ' >> \"$log\"; tr -d ' \\n' < \"$a\" >> \"$log\"; echo >> \"$log\"; fi; prev=\"$a\"; done\n\
             printf 'CWD %s\\n' \"$(pwd -P)\" >> \"$log\"\nprintf 'STDIN ' >> \"$log\"\ncat >> \"$log\"\nprintf '%s\\n' '{reply}'\n",
            log = log.display()));
        (script, log)
    }

    /// The log with the binary, temp settings path and cwd replaced by stable placeholders.
    fn normalized_log(log: &Path, bin: &Path, cwd: &Path) -> String {
        let raw = std::fs::read_to_string(log).unwrap();
        let mut prev_settings = false;
        raw.lines().map(|l| {
            let out = if l == format!("ARG {}", bin.display()) { "ARG <BIN>".to_string() }
                else if prev_settings && l.starts_with("ARG ") { "ARG <SETTINGS>".to_string() }
                else if l == format!("CWD {}", cwd.display()) { "CWD <CWD>".to_string() }
                else { l.to_string() };
            prev_settings = l == "ARG --settings";
            out
        }).collect::<Vec<_>>().join("\n")
    }

    /// Golden snapshot of the agy single-shot / sandboxed / read-only invocations (argv, settings, cwd, stdin). The
    /// owner's deployment runs agy: this must stay byte-for-byte identical across engine refactors.
    #[test]
    fn agy_invocations_golden() {
        let root = util::test_root();
        let r = root.path();
        let (bin, log) = argv_logger(r, "fake-agy-golden.sh", r#"{"event":"result","result":{"status":"SUCCESS","response":"ok"}}"#);
        let cfg = BrainConfig {
            provider: "agy".into(), binary: bin.to_string_lossy().into(), model: "gemini-4-hydrogen-medium".into(),
            effort: "medium".into(), timeout_seconds: 300, extra_args: vec!["--extra-flag".into()], ..Default::default()
        };
        let empty = std::fs::canonicalize(std::env::temp_dir().join(EMPTY_CWD)).unwrap_or_else(|_| std::env::temp_dir().join(EMPTY_CWD));
        let deny_all = r#"{"toolPermission":"request-review","allowNonWorkspaceAccess":false,"permissions":{"allow":[],"deny":["command(*)","write_file(*)","read_file(*)","mcp(*)","read_url(*)","execute_url(*)","download_url(*)"]}}"#;

        assert_eq!(text_of(single(r, &cfg, "hi", "low", Session::Resume("conv1")).unwrap()).unwrap(), "ok");
        let empty = std::fs::canonicalize(&empty).unwrap();
        assert_eq!(normalized_log(&log, &bin, &empty), [
            "ARG --conversation", "ARG conv1", "ARG --input-format", "ARG stream-json", "ARG --output-format", "ARG stream-json",
            "ARG --disable-slash-commands", "ARG --print-timeout", "ARG 120s", "ARG --settings", "ARG <SETTINGS>",
            "ARG --model", "ARG gemini-4-hydrogen", "ARG --effort", "ARG low", "ARG --sandbox", "ARG --extra-flag",
            &format!("SETTINGS {deny_all}"), "CWD <CWD>", r#"STDIN {"event":"user","message":{"content":"hi"}}"#,
        ].join("\n"));

        assert_eq!(text_of(run(r, &cfg, "hi").unwrap()).unwrap(), "ok");
        assert_eq!(normalized_log(&log, &bin, &empty), [
            "ARG --input-format", "ARG stream-json", "ARG --output-format", "ARG stream-json",
            "ARG --disable-slash-commands", "ARG --print-timeout", "ARG 300s", "ARG --settings", "ARG <SETTINGS>",
            "ARG --model", "ARG gemini-4-hydrogen", "ARG --effort", "ARG medium", "ARG --sandbox",
            &format!("SETTINGS {deny_all}"), "CWD <CWD>", r#"STDIN {"event":"user","message":{"content":"hi"}}"#,
        ].join("\n"));

        let wt = tempfile::tempdir().unwrap();
        let wt_real = std::fs::canonicalize(wt.path()).unwrap();
        let ro_cfg = BrainConfig { extra_args: vec![], ..cfg.clone() };
        assert_eq!(text_of(readonly(r, &ro_cfg, "review", "high", wt.path(), 300).unwrap()).unwrap(), "ok");
        assert_eq!(normalized_log(&log, &bin, &wt_real), [
            "ARG --input-format", "ARG stream-json", "ARG --output-format", "ARG stream-json",
            "ARG --disable-slash-commands", "ARG --print-timeout", "ARG 300s", "ARG --settings", "ARG <SETTINGS>",
            "ARG --model", "ARG gemini-4-hydrogen", "ARG --effort", "ARG high", "ARG --sandbox",
            &format!(r#"SETTINGS {{"toolPermission":"request-review","allowNonWorkspaceAccess":false,"enableTerminalSandbox":true,"permissions":{{"allow":["read_file({})"],"deny":["command(*)","write_file(*)","mcp(*)","read_url(*)","execute_url(*)","download_url(*)"]}}}}"#, wt_real.display()),
            "CWD <CWD>", r#"STDIN {"event":"user","message":{"content":"review"}}"#,
        ].join("\n"));
    }
}
