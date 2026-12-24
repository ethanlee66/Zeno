//! Local CLI provider catalog, binary discovery, command assembly, and structured output parsing.
use super::{BrainConfig, ChatPermissionMode, scope_paths::{self, ScopePaths}};
use crate::{events::redact, runtime, usage::TokenUsage, util::{self, Result, s, expand}};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}, time::{Duration, Instant}};

pub const PROVIDERS: &[&str] = &["claude", "codex", "agy", "opencode", "custom"];
pub const EFFORTS: &[&str] = &["", "low", "medium", "high", "xhigh", "max"];
pub const PERMISSION_MODES: &[&str] = &["triage_safe", "workspace_auto"];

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
        efforts: &["", "low", "medium", "high", "xhigh", "max"],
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
pub const CHAT_SECRET_PATHS: &[&str] = &[
    "~/.ssh/**", "~/.config/**", "~/.aws/**", "~/.gnupg/**", "~/Library/Keychains/**",
    "**/.env", "**/.env.*", "**/.git-credentials", "**/.netrc",
];
pub const CHAT_PROTECTED_PATHS: &[&str] = &[
    ".claude/**", ".agents/**", "config/**", "state/decisions.json",
    "state/chat_actions.log", "CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", "GEMINI.md",
];
const CLAUDE_CHAT_TOOLS: &str = "Read,Glob,Grep,Bash,Edit,Write,WebFetch,WebSearch";
const CLAUDE_CHAT_DENIED_TOOLS: &[&str] = &["NotebookEdit", "Task", "Agent"];
const AGY_CHAT_COMMAND_DENIES: &[&str] = &["command(*)"];
pub(super) const STRIPPED_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE", "CLAUDECODE", "CLAUDE_CODE_*", "ANTIGRAVITY_*",
    "AGY_*", "GEMINI_HOME", "CODEX_THREAD_ID", "CODEX_SANDBOX*",
];

pub fn chat_binary(root: &Path, cfg: &BrainConfig, provider: &str) -> Option<PathBuf> {
    if !CHAT_PROVIDERS.contains(&provider) { return None; }
    if provider == cfg.provider && !cfg.binary.trim().is_empty() {
        return resolve_binary(root, cfg.binary.trim());
    }
    match provider {
        "codex" => crate::runners::codex::find_binary(root).ok(),
        "opencode" => crate::runners::opencode::find_binary(root).ok(),
        "agy" => crate::runners::agy::find_binary(root).ok(),
        _ => crate::runners::claude::find_binary(root).ok(),
    }
}

/// `scope` is set for focused-domain chats (design §10A).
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
    for extra in crate::events::array(&runtime::config(root)["chat_secret_paths"]) { push(s(extra)); }
    #[cfg(feature = "wechat-vault")]
    if let Ok(vcfg) = crate::vault::config::Config::load(root, None) {
        if !vcfg.key_file.as_os_str().is_empty() { push(vcfg.key_file.to_string_lossy().into_owned()); }
    }
    out
}

pub fn chat_access(root: &Path, domain: &str) -> Result<ChatAccess> {
    let scope = scope_paths::for_run(root, domain)?;
    // A focused chat only gets its own domain's repos as extra workspace dirs.
    let ids: Vec<String> = match &scope {
        Some(sc) => vec![sc.domain.clone()],
        None => crate::todos::Todos::new(root).registry().map(|r| r.domains.into_iter().map(|d| d.id).collect()).unwrap_or_default(),
    };
    let mut read_dirs = vec![root.to_path_buf()];
    let mut writable_dirs = vec![];
    let mut readonly_repos = vec![];
    for id in &ids {
        for repo in crate::projects::list_for_domain(root, id).unwrap_or_default() {
            let path = PathBuf::from(&repo.path);
            if repo.exists && path.is_dir() {
                if !read_dirs.contains(&path) { read_dirs.push(path.clone()); }
                if repo.is_direct_edit() {
                    if !writable_dirs.contains(&path) { writable_dirs.push(path); }
                } else {
                    if !readonly_repos.contains(&path) { readonly_repos.push(path.clone()); }
                    for gd in crate::runners::worktree_mgr::repo_git_dirs(root, &path) {
                        if !writable_dirs.contains(&gd) { writable_dirs.push(gd); }
                    }
                }
            }
        }
    }
    Ok(ChatAccess { read_dirs, writable_dirs, readonly_repos, secrets: chat_secret_paths(root), scope })
}

/// Current-turn chat attachments: `dir` is the run's private copy (see `chat_attachments::stage`; images and
/// documents with their extracted text) and is the only attachment location the CLI may read; claude additionally
/// receives the image `files` natively via stream-json input (documents are only ever referenced by path).
#[derive(Clone, Debug, Default)]
pub struct ChatImages { pub dir: Option<PathBuf>, pub files: Vec<ChatImageFile> }
#[derive(Clone, Debug)]
pub struct ChatImageFile { pub path: PathBuf, pub mime: String }

/// `chat_access` plus read access to this turn's staged image dir (an extra workspace dir, and an allowed read
/// path for focused-domain scopes).
#[cfg(test)]
pub fn chat_turn_access(root: &Path, domain: &str, images: &ChatImages) -> Result<ChatAccess> {
    chat_turn_access_with_extra(root, domain, images, &[])
}

/// `chat_turn_access` plus extra read-only dirs scoped to this turn (e.g. a sub-agent follow-up's child repo,
/// worktree, or session dir). Paths inside `root` or inside a focused domain's `deny_read` are never added.
pub fn chat_turn_access_with_extra(root: &Path, domain: &str, images: &ChatImages, extra_read_dirs: &[PathBuf]) -> Result<ChatAccess> {
    let mut access = chat_access(root, domain)?;
    if let Some(dir) = &images.dir {
        if !access.read_dirs.contains(dir) { access.read_dirs.push(dir.clone()); }
        if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(dir) { sc.allow_read.push(dir.clone()); }
    }
    if !extra_read_dirs.is_empty() {
        let root_canon = util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        for raw in extra_read_dirs {
            if !raw.is_dir() { continue; }
            let canon = util::canonicalize(raw).unwrap_or_else(|_| raw.clone());
            if raw.starts_with(root) || canon.starts_with(&root_canon) { continue; }
            if let Some(sc) = access.scope.as_ref() {
                let denied = sc.deny_read.iter().any(|d| {
                    let dc = util::canonicalize(d).unwrap_or_else(|_| d.clone());
                    raw.starts_with(d) || canon.starts_with(d) || raw.starts_with(&dc) || canon.starts_with(&dc)
                });
                if denied { continue; }
            }
            if !access.read_dirs.contains(&canon) { access.read_dirs.push(canon.clone()); }
            if let Some(sc) = access.scope.as_mut() {
                for p in [raw.clone(), canon] {
                    if !sc.allow_read.contains(&p) { sc.allow_read.push(p); }
                }
            }
        }
    }
    Ok(access)
}

fn home_dir() -> PathBuf { expand("~") }

fn claude_path_rule(tool: &str, pattern: &str) -> String {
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

fn claude_protected_rules(root: &Path, mcp_config: &Path) -> Vec<String> {
    CHAT_PROTECTED_PATHS.iter().map(|rel| root.join(rel).to_string_lossy().into_owned())
        .chain(["~/.claude/**".into(), mcp_config.to_string_lossy().into_owned()])
        .flat_map(|t| [claude_path_rule("Edit", &t), claude_path_rule("Write", &t)])
        .collect()
}

/// Claude rules for scoped paths, each as itself and as a subtree so files and directories both match
/// (probe-validated: `Read(//abs)` / `Read(//abs/**)`; Read rules also gate Grep and Glob).
fn claude_scope_rules(tool: &str, paths: &[PathBuf]) -> Vec<String> {
    paths.iter().flat_map(|p| {
        let raw = p.to_string_lossy().replace('\\', "/");
        [claude_path_rule(tool, &raw), claude_path_rule(tool, &format!("{}/**", raw.trim_end_matches('/')))]
    }).collect()
}

/// agy rules for scoped paths (probe-validated: path-component prefix match, deny beats allow).
fn agy_scope_rules(kind: &str, paths: &[PathBuf]) -> Vec<String> { paths.iter().map(|p| format!("{kind}({})", p.display())).collect() }

/// Rules safe to pass as CLI flag values (claude splits flag lists on commas/whitespace); the rest go via `--settings`.
fn flag_safe(rules: &[String]) -> Vec<String> { rules.iter().filter(|r| !r.contains(char::is_whitespace) && !r.contains(',')).cloned().collect() }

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
    // The legacy server key stays allowed: a user-owned agy MCP config may still use the pre-rename server key (see crate::legacy).
    let mut allow: Vec<String> = crate::legacy::MCP_SERVER_KEYS.iter().map(|k| format!("mcp({k}/*)")).collect();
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
    let extra = cli_env(root);
    let out = runtime::run_with_env(
        root, &[binary.to_string_lossy().into_owned(), "--version".into()],
        2.5, Some(root), None, &extra, STRIPPED_ENV,
    );
    let raw = if !out.stdout.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
    raw.lines().next().map(|l| l.trim().chars().take(80).collect()).unwrap_or_default()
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

/// `prompt_file`: a temp file the args point at (Windows opencode); kept alive with the invocation, removed on drop.
pub struct Invocation { pub args: Vec<String>, pub stdin: Option<String>, pub preview: String, pub prompt_file: Option<tempfile::TempPath> }
pub(crate) fn toml_string(value: &str) -> String { serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\"")) }
/// opencode takes the prompt as a positional arg. On Windows it is an npm `.cmd` shim and std refuses `\r`/`\n` in
/// batch-file args, so the prompt goes to a private temp file via `-f` (message first: `-f` is a yargs array option).
fn push_opencode_prompt(args: &mut Vec<String>, prompt: &str, windows: bool) -> Result<Option<tempfile::TempPath>> {
    if !windows { args.push(prompt.into()); return Ok(None); }
    let mut f = tempfile::Builder::new().prefix("zeno-opencode-prompt-").suffix(".md").tempfile()
        .map_err(|e| format!("创建 OpenCode 临时指令文件失败：{e}"))?;
    let _ = crate::platform::set_file_private(f.as_file());
    std::io::Write::write_all(f.as_file_mut(), prompt.as_bytes()).and_then(|_| f.as_file().sync_all())
        .map_err(|e| format!("写入 OpenCode 临时指令文件失败：{e}"))?;
    args.extend(["Follow the full task instructions in the attached file.".into(), "-f".into(), f.path().to_string_lossy().into_owned()]);
    Ok(Some(f.into_temp_path()))
}
/// A multi-line prompt in the argv of a Windows `.cmd` / `.bat` program fails at spawn ("batch file arguments are invalid").
fn batch_argv_rejects(binary: &Path, prompt: &str, windows: bool) -> bool {
    windows && prompt.contains(['\r', '\n'])
        && binary.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}
fn push_opt_flag(args: &mut Vec<String>, flag: &str, val: &str) { if !val.is_empty() { args.extend([flag.into(), val.into()]); } }
fn push_add_dirs(args: &mut Vec<String>, access: &ChatAccess) {
    for dir in access.read_dirs.iter().skip(1) { args.extend(["--add-dir".into(), dir.to_string_lossy().into_owned()]); }
}
pub(super) fn round_dur(started: Instant) -> f64 { (started.elapsed().as_secs_f64() * 100.0).round() / 100.0 }

pub(super) fn agy_stream_base_args(args: &mut Vec<String>, timeout: u64, settings: Option<&Path>) {
    args.extend(runtime::strings(&["--input-format", "stream-json", "--output-format", "stream-json", "--disable-slash-commands"]));
    args.extend(["--print-timeout".into(), format!("{timeout}s")]);
    if let Some(p) = settings { args.extend(["--settings".into(), p.to_string_lossy().into_owned()]); }
}
pub(super) fn agy_user_stdin(prompt: &str) -> String { format!("{}\n", json!({"event": "user", "message": {"content": prompt}})) }

/// One `--input-format stream-json` user message for claude: image blocks first, then the text prompt.
fn claude_stream_user_stdin(prompt: &str, images: &[ChatImageFile]) -> Result<String> {
    let mut content = images.iter().map(|img| {
        let bytes = std::fs::read(&img.path).map_err(|e| format!("读取图片失败：{e}"))?;
        Ok(json!({"type": "image", "source": {"type": "base64", "media_type": img.mime, "data": crate::chat_attachments::encode_base64(&bytes)}}))
    }).collect::<Result<Vec<Value>>>()?;
    content.push(json!({"type": "text", "text": prompt}));
    Ok(format!("{}\n", json!({"type": "user", "message": {"role": "user", "content": content}})))
}

pub(super) fn invocation_preview(args: &[String], prompt: &str) -> String {
    args.iter().map(|a| {
        if a == prompt { "<prompt>".into() }
        else if a.chars().count() > 100 { format!("{}…", a.chars().take(97).collect::<String>()) }
        else { a.clone() }
    }).collect::<Vec<_>>().join(" ")
}

/// Background-run agy permissions. With a single-domain `scope` the repo-root grants are replaced by the scoped
/// lists; agy reads its workspace by default, so the other-domain denies are what actually fence the run.
pub fn agy_session_settings(root: &Path, permission_mode: &str, is_probe: bool, scope: Option<&ScopePaths>) -> Value {
    let root_str = root.to_string_lossy().into_owned();
    let mcp_schema_dir = expand("~/.gemini/antigravity-cli/mcp").to_string_lossy().into_owned();
    let scope = scope.filter(|_| !is_probe);
    // Scoped runs get per-path grants instead of the repo root.
    let grant = |kind: &str, scoped: fn(&ScopePaths) -> &[PathBuf]| match scope {
        Some(sc) => agy_scope_rules(kind, scoped(sc)),
        None => vec![format!("{kind}({root_str})")],
    };
    let mut allow: Vec<String> = crate::legacy::MCP_SERVER_KEYS.iter().map(|k| format!("mcp({k}/*)")).collect();
    allow.extend(grant("read_file", |sc| &sc.allow_read));
    allow.push(format!("read_file({mcp_schema_dir})"));
    let deny_paths = scope.map(|sc| sc.deny_read.as_slice()).unwrap_or_default();
    if is_probe || permission_mode == "triage_safe" {
        let mut deny: Vec<String> = runtime::strings(&["command(*)", "write_file(*)", "execute_url(*)", "download_url(*)"]);
        deny.extend(agy_scope_rules("read_file", deny_paths));
        json!({"toolPermission": "request-review", "permissions": {"allow": allow, "deny": deny}})
    } else {
        allow.extend(grant("write_file", |sc| &sc.allow_write));
        let mut deny: Vec<String> = runtime::strings(&["execute_url(*)", "download_url(*)"]);
        deny.extend(agy_scope_rules("read_file", deny_paths));
        deny.extend(agy_scope_rules("write_file", deny_paths));
        json!({
            "toolPermission": "proceed-in-sandbox", "enableTerminalSandbox": true,
            "permissions": {"allow": allow, "deny": deny},
        })
    }
}

const AGY_GLOBAL_MCP: &str = "~/.gemini/config/mcp_config.json";

/// Health warning when agy's global MCP config defines `zeno` without `--binding-file`: agy then uses it instead of
/// the workspace config, so background runs lose their MCP run binding (domain lock, chat-only tools refused).
pub fn agy_mcp_binding_warning(cfg: &BrainConfig) -> Option<String> { agy_binding_warning_at(cfg, &expand(AGY_GLOBAL_MCP)) }

fn agy_binding_warning_at(cfg: &BrainConfig, global_cfg: &Path) -> Option<String> {
    let doc = util::read_json(global_cfg);
    let srv = crate::legacy::mcp_server_entry(&doc);
    let unbound = srv.is_object() && !srv["args"].as_array().is_some_and(|a| a.iter().any(|v| v == "--binding-file"));
    (cfg.provider == "agy" && unbound).then(|| {
        format!("agy 全局 MCP 配置（{AGY_GLOBAL_MCP}）中的 zeno 未带 --binding-file：后台运行的域绑定与「记忆仅限对话」不生效，请删除该条目或补上 --binding-file")
    })
}

pub(crate) fn agy_global_has_zeno() -> bool {
    let global_cfg = expand(AGY_GLOBAL_MCP);
    global_cfg.is_file() && crate::legacy::mcp_server_entry(&util::read_json(&global_cfg)).is_object()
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
    let binding_file = crate::mcp::binding::run_binding_path(root);
    // Generated file: drop a pre-rename entry so agy does not start the server twice.
    if let Some(servers) = doc["mcpServers"].as_object_mut() { servers.remove(crate::legacy::LEGACY_MCP_SERVER_KEY); }
    doc["mcpServers"]["zeno"] = json!({
        "command": mcp_binary_path().to_string_lossy(),
        "args": ["--root", root.to_string_lossy(), "--binding-file", binding_file.to_string_lossy()],
    });
    if existing.as_ref() == Some(&doc) { return Ok(()); }
    util::write_json(&path, &doc)
}

fn mcp_server_args(root: &Path, mcp_config: &Path) -> Vec<String> {
    let args: Vec<String> = crate::legacy::mcp_server_entry(&util::read_json(mcp_config))["args"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    if args.is_empty() { vec!["--root".into(), root.to_string_lossy().into_owned()] } else { args }
}

/// AGY accepts either a concrete model (with an effort suffix) or a model family plus `--effort`.
pub(super) fn append_agy_model_args(args: &mut Vec<String>, model: &str, effort: &str) {
    if model.is_empty() { return; }
    let use_effort = !effort.is_empty() && !model.to_ascii_lowercase().contains("orchestrator");
    let model = if use_effort {
        model.rsplit_once('-')
            .filter(|(base, suf)| !base.is_empty() && !suf.is_empty() && EFFORTS.contains(suf))
            .map_or(model, |(base, _)| base)
    } else { model };
    args.extend(["--model".into(), model.into()]);
    if use_effort { args.extend(["--effort".into(), effort.into()]); }
}

// ---- sandboxed single shots (`brain::oneshot`) ----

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
    /// agy only (`--conversation`); claude / codex sessions are never resumed.
    pub conversation_id: Option<&'a str>,
    /// agy single shots keep `cfg.extra_args` (unchanged behaviour); every other sandboxed run drops them.
    pub extra_args: bool,
    /// Working dir of the run: an empty private dir for `Text`, the canonical read dir for `ReadOnly`.
    pub cwd: &'a Path,
    /// claude `ReadOnly`: secret path patterns denied to `Read` / `Grep` / `Glob`.
    pub secrets: &'a [String],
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

/// Whether `model` can be passed to `provider` (rejects another vendor's model names; agy accepts anything).
pub fn model_fits_provider(provider: &str, model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    if m.is_empty() || provider == "agy" || spec(provider).is_some_and(|p| p.models.contains(&m.as_str())) { return true; }
    let claude_like = ["claude", "sonnet", "opus", "haiku"].iter().any(|k| m.contains(k));
    let openai_like = m.contains("gpt") || m.contains("codex") || (m.starts_with('o') && m[1..].starts_with(|c: char| c.is_ascii_digit()));
    match provider {
        "claude" => claude_like || !(openai_like || m.contains("gemini")),
        "codex" => !claude_like && !m.contains("gemini"),
        _ => true,
    }
}

fn toml_key(name: &str) -> String {
    if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) { name.into() } else { toml_string(name) }
}

/// Argv / stdin for one sandboxed single shot (see `brain::oneshot` for the guarantees per provider × need).
pub fn sandbox_args(provider: &str, cfg: &BrainConfig, need: &super::oneshot::Need, sp: &SandboxSpec) -> Result<SandboxInvocation> {
    use super::oneshot::Need;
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
            if matches!(need, Need::Text) && let Some(cid) = sp.conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
                args.extend(["--conversation".into(), cid.into()]);
            }
            agy_stream_base_args(&mut args, sp.timeout, Some(settings_file.path()));
            append_agy_model_args(&mut args, model, &effort);
            args.push("--sandbox".into());
            if sp.extra_args { args.extend(cfg.extra_args.iter().cloned()); }
            Ok(SandboxInvocation { args, stdin: agy_user_stdin(sp.prompt), settings: Some(settings_file) })
        }
        "claude" => {
            let tools = if matches!(need, Need::ReadOnly(_)) { CLAUDE_READONLY_TOOLS } else { "" };
            args.extend(runtime::strings(&[
                "-p", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config", "--tools", tools,
                "--setting-sources", "", "--disable-slash-commands", "--permission-mode", "dontAsk",
            ]));
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--effort", &effort);
            if matches!(need, Need::ReadOnly(_)) {
                if sp.host.claude_restricted { args.push("--restricted".into()); }
                let deny: Vec<String> = sp.secrets.iter().map(|p| claude_path_rule("Read", p)).collect();
                args.extend(["--settings".into(), json!({"permissions": {"deny": deny}}).to_string()]);
            }
            Ok(SandboxInvocation { args, stdin: sp.prompt.into(), settings: None })
        }
        "codex" => {
            let text = matches!(need, Need::Text);
            if sp.host.codex_features.is_empty() { return Err(format!("{}: 无法读取 codex 功能列表，已拒绝沙箱单发", super::oneshot::UNSUPPORTED)); }
            if text && !sp.host.codex_features.iter().any(|f| f == CODEX_REQUIRED_TEXT_FEATURE) {
                return Err(format!("{}: 当前 codex 无法关闭命令工具（缺少 {CODEX_REQUIRED_TEXT_FEATURE}），已拒绝沙箱单发", super::oneshot::UNSUPPORTED));
            }
            args.extend(runtime::strings(&["exec", "--ephemeral", "--skip-git-repo-check", "-C"]));
            args.push(sp.cwd.to_string_lossy().into_owned());
            args.extend(runtime::strings(&["-s", "read-only", "--json"]));
            let off = CODEX_COMMAND_TOOLS.iter().filter(|_| text).chain(CODEX_SANDBOX_OFF);
            for f in off.filter(|f| sp.host.codex_features.iter().any(|k| k == *f)) { args.extend(["--disable".into(), (*f).into()]); }
            args.extend(runtime::strings(&["-c", "agents.enabled=false", "-c", "web_search=\"disabled\"", "-c", "approval_policy=\"never\""]));
            for name in &sp.host.codex_mcp_on { args.extend(["-c".into(), format!("mcp_servers.{}.enabled=false", toml_key(name))]); }
            push_opt_flag(&mut args, "-m", model);
            if !effort.is_empty() { args.extend(["-c".into(), format!("model_reasoning_effort={}", toml_string(&effort))]); }
            args.push("-".into());
            Ok(SandboxInvocation { args, stdin: sp.prompt.into(), settings: None })
        }
        other => Err(format!("{}: {other} 没有沙箱单发", super::oneshot::UNSUPPORTED)),
    }
}

/// `(probe, binary)` → probed values.
type HostProbeCache = BTreeMap<(String, PathBuf), Vec<String>>;
static HOST_PROBES: std::sync::LazyLock<std::sync::Mutex<HostProbeCache>> = std::sync::LazyLock::new(Default::default);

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
        .ok_or_else(|| format!("{}: 无法读取 codex MCP 配置，已拒绝沙箱单发", super::oneshot::UNSUPPORTED))?;
    let doc: Value = serde_json::from_str(raw.trim()).map_err(|_| format!("{}: codex MCP 列表无法解析，已拒绝沙箱单发", super::oneshot::UNSUPPORTED))?;
    Ok(doc.as_array().into_iter().flatten().filter(|x| x["enabled"] != false).map(|x| s(&x["name"])).filter(|n| !n.is_empty()).collect())
}

/// Single-domain scope of a background run: `paths` (None = cross-domain, repo-wide as before) and, for providers
/// without path-level permissions (codex / opencode / custom), the read-only view dir used as their working dir.
#[derive(Default)]
pub struct RunScope { pub paths: Option<ScopePaths>, pub workdir: Option<PathBuf> }

/// claude `--allowedTools` / `--disallowedTools` lists for a scoped background run.
fn claude_scoped_rules(sc: &ScopePaths, safe: bool) -> (Vec<String>, Vec<String>) {
    let mut allowed = vec!["mcp__zeno__*".to_string()];
    allowed.extend(claude_scope_rules("Read", &sc.allow_read));
    let mut denied = claude_scope_rules("Read", &sc.deny_read);
    if !safe {
        for tool in ["Edit", "Write"] {
            allowed.extend(claude_scope_rules(tool, &sc.allow_write));
            denied.extend(claude_scope_rules(tool, &sc.deny_read));
        }
    }
    (allowed, denied)
}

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
            args.extend(runtime::strings(&["-p", "--no-session-persistence", "--output-format", "json", "--mcp-config", &mcp_str, "--strict-mcp-config"]));
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--effort", effort);
            let safe = is_probe || cfg.permission_mode == "triage_safe";
            if let Some(sc) = &scope.paths {
                let (allowed, denied) = claude_scoped_rules(sc, safe);
                args.extend(runtime::strings(&["--permission-mode", if safe { "dontAsk" } else { "acceptEdits" }, "--permission-prompts", "none"]));
                if safe { args.extend(runtime::strings(&["--tools", "Read,Glob,Grep"])); }
                args.extend(["--allowedTools".into(), flag_safe(&allowed).join(",")]);
                let deny_flags = flag_safe(&denied);
                if !deny_flags.is_empty() { args.push("--disallowedTools".into()); args.extend(deny_flags); }
                args.extend(["--settings".into(), json!({"permissions": {"allow": allowed, "deny": denied}}).to_string()]);
            } else if safe {
                args.extend(runtime::strings(&[
                    "--permission-mode", "dontAsk", "--permission-prompts", "none",
                    "--tools", if is_probe { "Read" } else { "Read,Glob,Grep" },
                    "--allowedTools", if is_probe { "mcp__zeno__*,Read" } else { "mcp__zeno__*,Read,Glob,Grep" },
                ]));
            } else {
                args.extend(runtime::strings(&[
                    "--permission-mode", "acceptEdits", "--permission-prompts", "none",
                    "--allowedTools", "mcp__zeno__*,Read,Edit,Write,Glob,Grep",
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
            if is_probe || cfg.permission_mode == "triage_safe" {
                args.extend(runtime::strings(&["-s", "read-only"]));
            } else {
                // `--approve-for-me` implies `workspace-write` sandbox and conflicts with `-s`/`--sandbox`.
                args.push("--approve-for-me".into());
            }
            args.extend(cfg.extra_args.iter().cloned());
            args.push("-".into());
            stdin = Some(prompt.into());
        }
        "agy" => {
            agy_stream_base_args(&mut args, timeout, agy_settings);
            append_agy_model_args(&mut args, model, effort);
            if !is_probe && cfg.permission_mode == "workspace_auto" {
                args.extend(runtime::strings(&["--mode", "auto", "--sandbox"]));
            } else {
                args.push("--sandbox".into());
            }
            args.extend(cfg.extra_args.iter().cloned());
            stdin = Some(agy_user_stdin(prompt));
        }
        "opencode" => {
            args.extend(runtime::strings(&["run", "--dir", &root_str, "--format", "json"]));
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--variant", effort);
            if !is_probe && cfg.permission_mode == "workspace_auto" { args.push("--auto".into()); }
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

pub struct CliRunResult {
    pub ok: bool, pub exit_code: i32, pub duration_seconds: f64, pub resolved_model: String,
    pub conversation_id: String, pub num_turns: Option<u64>, pub cost_usd: Option<f64>,
    pub usage: TokenUsage, pub summary: String, pub full_text: String, pub error: Option<String>,
    pub error_code: Option<String>,
    pub command_preview: String, pub cancelled: bool,
    /// Usage-accounting engine: `local_cli`, or `fast_brain` for a Fast Brain single shot (`brain::oneshot`).
    pub engine: &'static str,
}
impl CliRunResult {
    pub(super) fn from_parsed(p: ParsedOutput, exit_code: i32, duration_seconds: f64, command_preview: String, cancelled: bool) -> Self {
        Self {
            ok: p.ok, exit_code, duration_seconds, resolved_model: p.resolved_model,
            conversation_id: p.conversation_id, num_turns: p.num_turns, cost_usd: p.cost_usd,
            usage: p.usage, summary: p.summary, full_text: p.full_text, error: p.error, error_code: p.error_code, command_preview, cancelled,
            engine: "local_cli",
        }
    }
}

pub struct ParsedOutput {
    pub ok: bool, pub summary: String, pub full_text: String, pub error: Option<String>,
    pub error_code: Option<String>,
    pub resolved_model: String, pub conversation_id: String, pub num_turns: Option<u64>,
    pub cost_usd: Option<f64>, pub usage: TokenUsage,
}

struct ParseMeta {
    resolved_model: String, conversation_id: String, num_turns: Option<u64>, cost_usd: Option<f64>, usage: TokenUsage,
}
impl ParseMeta {
    fn set_cid(&mut self, v: &Value) { let c = s(v); if !c.is_empty() { self.conversation_id = c; } }
    fn ok(self, body: &str) -> ParsedOutput { self.ok_with(redact(body, 280), body) }
    fn ok_with(self, summary: String, body: &str) -> ParsedOutput {
        ParsedOutput {
            ok: true, summary, full_text: redact_secrets(body), error: None, error_code: None,
            resolved_model: self.resolved_model, conversation_id: self.conversation_id,
            num_turns: self.num_turns, cost_usd: self.cost_usd, usage: self.usage,
        }
    }
    fn err(self, msg: &str) -> ParsedOutput { self.err_raw(redact(msg, 240)) }
    fn err_raw(self, error: String) -> ParsedOutput {
        ParsedOutput {
            ok: false, summary: String::new(), full_text: String::new(), error: Some(error), error_code: None,
            resolved_model: self.resolved_model, conversation_id: self.conversation_id,
            num_turns: self.num_turns, cost_usd: self.cost_usd, usage: self.usage,
        }
    }
    fn err_coded(self, code: &str, error: String) -> ParsedOutput {
        ParsedOutput { error_code: Some(code.into()), ..self.err_raw(error) }
    }
}

pub fn redact_secrets(raw: &str) -> String {
    let out = util::redact_secret_patterns(raw);
    let trimmed = out.trim();
    if trimmed.chars().count() > 64_000 {
        format!("{}…", trimmed.chars().take(63_999).collect::<String>())
    } else {
        trimmed.into()
    }
}


#[derive(Debug, Clone, PartialEq)]
pub enum ChatStreamEvent {
    TextDelta(String),
    ThinkingDelta(String),
    MessageBreak,
    BlockEnd,
    ToolStart { id: String, name: String, arguments: Value },
    ToolDone { id: String, name: String, ok: bool, summary: String, arguments: Value },
    /// claude consumed an injected user message (its `--replay-user-messages` echo carries the uuid we sent).
    SteerAck(String),
}

fn sanitize_tool_text(raw: &str, max_chars: usize) -> String {
    let compact = util::clean(&util::redact_secret_patterns(raw));
    if compact.chars().count() <= max_chars { compact }
    else { util::clip(&compact, max_chars.saturating_sub(1)) }
}

fn sanitize_tool_output(raw: &str, max_chars: usize) -> String {
    let redacted = redact_secrets(&util::redact_secret_patterns(raw));
    let trimmed = redacted.trim();
    if trimmed.chars().count() <= max_chars { trimmed.to_string() }
    else { util::clip(trimmed, max_chars.saturating_sub(1)) }
}

fn is_sensitive_arg_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    ["token", "secret", "password", "passwd", "api_key", "apikey", "auth", "cookie", "credential"]
        .iter().any(|k| lower.contains(k))
}

fn sanitize_tool_args(val: &Value) -> Value {
    let Some(map) = val.as_object() else { return json!({}) };
    let mut out = serde_json::Map::new();
    for (k, v) in map.iter().filter(|(_, v)| !v.is_null()).take(10) {
        let clean = if is_sensitive_arg_key(k) {
            json!("<redacted>")
        } else {
            match v {
                Value::String(text) => json!(sanitize_tool_text(text, 240)),
                Value::Bool(_) | Value::Number(_) => v.clone(),
                Value::Array(_) | Value::Object(_) => json!(sanitize_tool_text(&serde_json::to_string(v).unwrap_or_default(), 200)),
                Value::Null => continue,
            }
        };
        out.insert(k.clone(), clean);
    }
    Value::Object(out)
}

fn claude_tool_result_summary(content: &Value) -> String {
    if let Some(text) = content.as_str() { return sanitize_tool_output(text, 800); }
    let Some(arr) = content.as_array() else { return String::new() };
    let joined = arr.iter().filter_map(|i| i.get("text").and_then(Value::as_str).or_else(|| i.as_str())).collect::<Vec<_>>().join("\n");
    sanitize_tool_output(&joined, 800)
}

fn agy_tool_args(su: &Value) -> Value {
    let mut args = sanitize_tool_args(&su["tool_info"]["parameters"]);
    if let Some(subs) = su["subagent_info"]["subagents"].as_array().filter(|a| !a.is_empty()) {
        let roles: Vec<String> = subs.iter().filter_map(|sa| {
            let v = [s(&sa["role"]), s(&sa["type_name"])].into_iter().find(|x| !x.is_empty())?;
            Some(sanitize_tool_text(&v, 60))
        }).collect();
        let types: Vec<String> = subs.iter().filter_map(|sa| {
            let ty = s(&sa["type_name"]);
            (!ty.is_empty()).then(|| sanitize_tool_text(&ty, 40))
        }).collect();
        if let Some(obj) = args.as_object_mut() {
            if !roles.is_empty() && !obj.contains_key("role") && !obj.contains_key("Role") {
                obj.insert("role".into(), json!(roles.join(", ")));
            }
            if !types.is_empty() && !obj.contains_key("type") && !obj.contains_key("TypeName") {
                obj.insert("type".into(), json!(types.join(", ")));
            }
        }
    }
    args
}

fn unwrap_agy_mcp_call(name: String, su: &Value) -> (String, Value) {
    let params = &su["tool_info"]["parameters"];
    if name == "call_mcp_tool" {
        let tool_name = [s(&params["ToolName"]), s(&params["tool_name"])]
            .into_iter().find(|n| !n.trim().is_empty()).unwrap_or_default();
        if !tool_name.is_empty() {
            let server = [s(&params["ServerName"]), s(&params["server_name"])]
                .into_iter().find(|n| !n.trim().is_empty()).unwrap_or_default();
            let resolved = if !server.is_empty() && !tool_name.starts_with("mcp__") {
                format!("mcp__{}__{}", server.trim(), tool_name.trim())
            } else {
                tool_name.trim().to_string()
            };
            let raw_args = params.get("Arguments").or_else(|| params.get("arguments"));
            let parsed_args = match raw_args {
                Some(Value::String(text)) => serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!({})),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => json!({}),
            };
            return (resolved, sanitize_tool_args(&parsed_args));
        }
    }
    (name, agy_tool_args(su))
}

#[derive(Default)]
struct StreamLineDecoder {
    agy_last_text_step: Option<u64>,
    claude_saw_thinking_delta: bool,
}

impl StreamLineDecoder {
    fn decode(&mut self, provider: &str, line: &str) -> (Vec<ChatStreamEvent>, bool) {
        if provider != "claude" && provider != "agy" { return (vec![], true); }
        let trimmed = line.trim();
        if trimmed.is_empty() { return (vec![], true); }
        let Ok(doc) = serde_json::from_str::<Value>(trimmed) else {
            return (vec![], !trimmed.starts_with('{'));
        };
        if provider == "agy" { self.decode_agy(&doc) } else { self.decode_claude(&doc) }
    }

    fn decode_agy(&mut self, doc: &Value) -> (Vec<ChatStreamEvent>, bool) {
        match doc["event"].as_str() {
            Some("init" | "result") => (vec![], true),
            Some("step_update") => {
                let mut events = vec![];
                let su = &doc["step_update"];
                let (step_type, state, step_index) = (s(&su["step_type"]), s(&su["state"]), su["step_index"].as_u64());
                if step_type == "agent_response" {
                    let delta = s(&su["text_delta"]);
                    if !delta.is_empty() {
                        if let Some(idx) = step_index {
                            if self.agy_last_text_step.is_some_and(|p| p != idx) {
                                events.push(ChatStreamEvent::MessageBreak);
                            }
                            self.agy_last_text_step = Some(idx);
                        }
                        events.push(ChatStreamEvent::TextDelta(delta));
                    }
                    if state == "DONE" { events.push(ChatStreamEvent::BlockEnd); }
                } else if matches!(step_type.as_str(), "thinking" | "thought" | "reasoning") {
                    let delta = crate::util::first_str(su, &["text_delta", "thought_delta", "text", "content"]).unwrap_or("");
                    if !delta.is_empty() {
                        events.push(ChatStreamEvent::ThinkingDelta(delta.to_string()));
                    }
                    if state == "DONE" { events.push(ChatStreamEvent::BlockEnd); }
                } else if step_type == "tool" || su["subagent_info"].is_object() {
                    let id = step_index.map_or_else(|| "agy-step".into(), |i| format!("agy-step-{i}"));
                    let raw_name = [s(&su["tool_name"]), s(&su["tool_info"]["name"])].into_iter()
                        .find(|n| !n.is_empty())
                        .unwrap_or_else(|| if su["subagent_info"].is_object() { "invoke_subagent" } else { "tool" }.into());
                    let (name, arguments) = unwrap_agy_mcp_call(raw_name, su);
                    if name != CHAT_PERMISSION_PROMPT_TOOL {
                        if state == "ACTIVE" {
                            events.extend([ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id, name, arguments }]);
                        } else if !state.is_empty() {
                            let err_val = &su["tool_info"]["error"];
                            let has_err = !err_val.is_null();
                            let ok = state == "DONE" && !has_err;
                            let summary = if has_err {
                                err_val["message"].as_str().or_else(|| err_val.as_str())
                                    .map(|m| sanitize_tool_text(m, 180)).filter(|m| !m.is_empty())
                                    .unwrap_or_else(|| "执行失败".into())
                            } else if !ok {
                                format!("状态：{state}")
                            } else {
                                su["tool_info"]["output"].as_str().map(|o| sanitize_tool_output(o, 800))
                                    .filter(|o| !o.is_empty()).unwrap_or_else(|| "已返回".into())
                            };
                            events.push(ChatStreamEvent::ToolDone { id, name, ok, summary, arguments });
                        }
                    }
                }
                (events, false)
            }
            _ => (vec![], true),
        }
    }

    fn decode_claude(&mut self, doc: &Value) -> (Vec<ChatStreamEvent>, bool) {
        let is_main = doc["parent_tool_use_id"].is_null();
        match doc["type"].as_str() {
            Some("stream_event") => {
                let mut events = vec![];
                let ev = &doc["event"];
                if is_main {
                    match ev["type"].as_str() {
                        Some("message_start") => {
                            self.claude_saw_thinking_delta = false;
                            events.push(ChatStreamEvent::MessageBreak);
                        }
                        Some("content_block_stop" | "message_stop") => events.push(ChatStreamEvent::BlockEnd),
                        Some("content_block_start") if ev["content_block"]["type"] == "tool_use" => {
                            events.push(ChatStreamEvent::BlockEnd);
                            let name = s(&ev["content_block"]["name"]);
                            if !name.is_empty() && name != CHAT_PERMISSION_PROMPT_TOOL {
                                let raw_id = s(&ev["content_block"]["id"]);
                                let id = if raw_id.is_empty() { format!("claude-block-{}", ev["index"].as_u64().unwrap_or(0)) } else { raw_id };
                                events.push(ChatStreamEvent::ToolStart { id, name, arguments: sanitize_tool_args(&ev["content_block"]["input"]) });
                            }
                        }
                        Some("content_block_delta") if ev["delta"]["type"] == "text_delta" => {
                            let text = s(&ev["delta"]["text"]);
                            if !text.is_empty() { events.push(ChatStreamEvent::TextDelta(text)); }
                        }
                        Some("content_block_delta") if ev["delta"]["type"] == "thinking_delta" => {
                            let text = s(&ev["delta"]["thinking"]);
                            if !text.is_empty() {
                                self.claude_saw_thinking_delta = true;
                                events.push(ChatStreamEvent::ThinkingDelta(text));
                            }
                        }
                        _ => {}
                    }
                }
                (events, false)
            }
            Some("assistant") => {
                let mut events = vec![];
                if is_main {
                    for block in crate::events::array(&doc["message"]["content"]) {
                        if block["type"] == "tool_use" {
                            let (id, name) = (s(&block["id"]), s(&block["name"]));
                            if !id.is_empty() && !name.is_empty() && name != CHAT_PERMISSION_PROMPT_TOOL {
                                events.push(ChatStreamEvent::ToolStart { id, name, arguments: sanitize_tool_args(&block["input"]) });
                            }
                        } else if block["type"] == "thinking" && !self.claude_saw_thinking_delta {
                            if let Some(t) = block["thinking"].as_str().filter(|t| !t.trim().is_empty()) {
                                events.push(ChatStreamEvent::ThinkingDelta(t.to_string()));
                                events.push(ChatStreamEvent::BlockEnd);
                            }
                        }
                    }
                }
                (events, false)
            }
            Some("user") if doc["isReplay"] == true => {
                let id = s(&doc["uuid"]);
                (if is_main && !id.is_empty() { vec![ChatStreamEvent::SteerAck(id)] } else { vec![] }, false)
            }
            Some("user") => {
                let mut events = vec![];
                if is_main {
                    for block in crate::events::array(&doc["message"]["content"]) {
                        if block["type"] == "tool_result" {
                            let id = s(&block["tool_use_id"]);
                            if !id.is_empty() {
                                let ok = block["is_error"] != true;
                                let raw = claude_tool_result_summary(&block["content"]);
                                let summary = if !raw.is_empty() { raw } else if ok { "已返回".into() } else { "执行失败".into() };
                                events.push(ChatStreamEvent::ToolDone { id, name: String::new(), ok, summary, arguments: Value::Null });
                            }
                        }
                    }
                }
                (events, false)
            }
            Some("system") => (vec![], false),
            _ => (vec![], true),
        }
    }
}

#[cfg(test)]
pub fn stream_line_event(provider: &str, line: &str) -> (Vec<ChatStreamEvent>, bool) {
    StreamLineDecoder::default().decode(provider, line)
}

fn is_claude_stream_line(doc: &Value) -> bool {
    matches!(doc["type"].as_str(), Some("system" | "stream_event" | "assistant" | "user"))
}

/// Every `result` line in order: a chat run that absorbed a late steer answers it in a follow-up turn with its own
/// `result` (`modelUsage` / `total_cost_usd` are cumulative, so the last one carries the run's usage).
fn claude_result_docs(stdout: &str) -> Vec<Value> {
    stdout.lines().map(str::trim)
        .filter(|l| l.starts_with('{') && l.contains("\"result\""))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|doc| doc["type"] == "result")
        .collect()
}

fn claude_result_doc(stdout: &str) -> Option<Value> {
    claude_result_docs(stdout).pop().or_else(|| parse_last_json(stdout).filter(|doc| !is_claude_stream_line(doc)))
}

pub(crate) fn cli_usage(provider: &str, stdout: &str) -> TokenUsage {
    let mut usage = match provider {
        "claude" => claude_result_doc(stdout).map(|d| TokenUsage::from_claude_cli(&d)).unwrap_or_default(),
        "codex" => TokenUsage::from_codex_stdout(stdout),
        "agy" => {
            let mut found = TokenUsage::default();
            for line in stdout.lines() {
                if let Ok(ev) = serde_json::from_str::<Value>(line.trim()) {
                    for doc in [&ev, &ev["result"]] {
                        let u = TokenUsage::from_any(doc);
                        if u.metered { found = u; }
                    }
                }
            }
            found
        }
        _ => parse_last_json(stdout).map(|d| TokenUsage::from_any(&d)).unwrap_or_default(),
    };
    usage.calls = 1;
    usage
}

pub fn parse_output_full(provider: &str, code: i32, stdout: &str, stderr: &str) -> ParsedOutput {
    let mut meta = ParseMeta {
        resolved_model: String::new(), conversation_id: String::new(),
        num_turns: None, cost_usd: None, usage: cli_usage(provider, stdout),
    };
    let first_nonempty = |candidates: &[&str], fallback: String| -> String {
        candidates.iter().find(|s| !s.trim().is_empty()).map(|s| (*s).to_string()).unwrap_or(fallback)
    };

    if provider == "claude" {
        let result_doc = claude_result_doc(stdout);
        if result_doc.is_none() && stdout.lines().any(|l| serde_json::from_str::<Value>(l.trim()).is_ok_and(|d| is_claude_stream_line(&d))) {
            let err = first_nonempty(&[stderr], format!("claude 未返回最终结果（exit code {code}）"));
            return meta.err(&err);
        }
        if let Some(doc) = result_doc {
            let docs = claude_result_docs(stdout);
            let (is_error, mut result_text) = (doc["is_error"] == true, s(&doc["result"]));
            if docs.len() > 1 && !is_error {
                result_text = docs.iter().filter(|d| d["is_error"] != true).map(|d| s(&d["result"]))
                    .filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n\n");
            }
            meta.num_turns = if docs.len() > 1 { Some(docs.iter().filter_map(|d| d["num_turns"].as_u64()).sum()) } else { doc["num_turns"].as_u64() };
            meta.cost_usd = doc["total_cost_usd"].as_f64();
            meta.set_cid(&doc["session_id"]);
            if let Some((name, _)) = doc["modelUsage"].as_object()
                .and_then(|m| m.iter().max_by_key(|(_, u)| u["outputTokens"].as_u64().unwrap_or(0)))
            {
                meta.resolved_model = name.clone();
            }
            let denials = doc["permission_denials"].as_array().map_or(0, Vec::len);
            if code == 0 && !is_error {
                let mut note = redact(&result_text, 280);
                if denials > 0 { note = format!("{note} (permission_denials={denials})"); }
                return meta.ok_with(note, &result_text);
            }
            return meta.err(&first_nonempty(&[&result_text, stderr], format!("claude exited with code {code}")));
        }
    } else if provider == "codex" {
        let (mut last_message, mut last_error) = (String::new(), String::new());
        for line in stdout.lines() {
            if let Ok(ev) = serde_json::from_str::<Value>(line.trim()) {
                match s(&ev["type"]).as_str() {
                    // Only the agent's own messages: reasoning / command / tool items also carry `text`.
                    "item.completed" if ev["item"]["type"] == "agent_message" => { let t = s(&ev["item"]["text"]); if !t.trim().is_empty() { last_message = t; } }
                    "error" | "turn.failed" => {
                        let m = first_nonempty(&[&s(&ev["message"]), &s(&ev["error"]["message"])], String::new());
                        if !m.is_empty() { last_error = m; }
                    }
                    _ => {}
                }
            }
        }
        if code == 0 && last_error.is_empty() { return meta.ok(if last_message.is_empty() { stdout } else { &last_message }); }
        return meta.err(&first_nonempty(&[&last_error, stderr], format!("codex exited with code {code}")));
    } else if provider == "agy" {
        let mut final_result: Option<Value> = None;
        for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
            let Ok(ev) = serde_json::from_str::<Value>(line) else { continue };
            match s(&ev["event"]).as_str() {
                "init" => {
                    let m = s(&ev["init"]["model"]);
                    if !m.is_empty() { meta.resolved_model = m; }
                    meta.set_cid(&ev["conversation_id"]);
                    if meta.conversation_id.is_empty() { meta.set_cid(&ev["init"]["conversation_id"]); }
                }
                "result" if ev["result"].is_object() => {
                    meta.set_cid(&ev["result"]["conversation_id"]);
                    if meta.conversation_id.is_empty() { meta.set_cid(&ev["conversation_id"]); }
                    final_result = Some(ev["result"].clone());
                }
                _ if ev["status"].is_string() && (ev.get("response").is_some() || ev.get("error").is_some()) => { meta.set_cid(&ev["conversation_id"]); final_result = Some(ev); }
                _ => {}
            }
        }
        if let Some(doc) = final_result {
            let (status, response, err_field, finished_reason) = (
                s(&doc["status"]),
                s(&doc["response"]),
                s(&doc["error"]),
                s(&doc["finished_reason"]),
            );
            meta.num_turns = doc["num_turns"].as_u64();
            if finished_reason.eq_ignore_ascii_case("print_timeout") || stderr.contains("reason\":\"print_timeout\"") {
                return meta.err_raw("单轮对话执行已达超时上限，已产生的上下文已保留，可直接继续发送消息接着处理。".into());
            }
            if code == 0 && status == "SUCCESS" && err_field.is_empty() {
                if response.trim().is_empty() {
                    let denied = crate::runners::agy::extract_denied_actions(&doc["denied_actions"]);
                    if !denied.is_empty() {
                        return meta.err_coded(
                            "permission_denied",
                            format!(
                                "Antigravity 未生成回复（权限被拒：{}）。后台工具可能被权限拒绝或执行已中断；请检查聊天权限设置，或切换引擎重试。",
                                denied.join("、")
                            ),
                        );
                    }
                }
                return meta.ok(&response);
            }
            let status_err = if !status.is_empty() && status != "SUCCESS" { format!("agy status={status}") } else { String::new() };
            return meta.err(&first_nonempty(&[&err_field, stderr, &status_err], format!("agy exited with code {code}")));
        }
        return meta.err_raw(if stderr.trim().is_empty() { format!("Antigravity 未返回最终结果（exit code {code}）") } else { redact(stderr, 240) });
    } else if let Some(doc) = parse_last_json(stdout) {
        let is_error = doc["is_error"] == true || doc["ok"] == false;
        let text = [s(&doc["result"]), s(&doc["text"]), s(&doc["message"])].into_iter().find(|v| !v.trim().is_empty()).unwrap_or_default();
        let err_field = s(&doc["error"]);
        if code == 0 && !is_error && err_field.is_empty() { return meta.ok(if text.is_empty() { stdout } else { &text }); }
        return meta.err(&first_nonempty(&[&err_field, &text, stderr], format!("{provider} exited with code {code}")));
    }
    if code == 0 { meta.ok(stdout) } else { meta.err(&first_nonempty(&[stderr, stdout], format!("{provider} exited with code {code}"))) }
}

#[cfg(test)]
pub fn parse_output(provider: &str, code: i32, stdout: &str, stderr: &str) -> (bool, String, Option<String>, String, Option<u64>, Option<f64>) {
    let p = parse_output_full(provider, code, stdout, stderr);
    (p.ok, p.summary, p.error, p.resolved_model, p.num_turns, p.cost_usd)
}

fn parse_last_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() { return None; }
    let parse_obj = |s: &str| serde_json::from_str::<Value>(s).ok().filter(Value::is_object);
    if let Some(doc) = parse_obj(trimmed) { return Some(doc); }
    trimmed.lines().rev().map(str::trim)
        .filter(|l| l.starts_with('{') && l.ends_with('}'))
        .find_map(parse_obj)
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
/// token, exported as `mcp::binding::ENV_RUN_TOKEN` to this run's MCP server only.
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
    if let Some(b) = bind_domain.filter(|_| !is_probe) { mcp_args.extend(crate::mcp::binding::explicit_args(b, &cfg.permission_mode)); }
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
        Some(util::write_temp_json("zeno-agy-settings-", &agy_session_settings(root, &cfg.permission_mode, is_probe, scope.paths.as_ref()))?)
    } else { None };
    let inv = build_invocation(root, cfg, &binary, mcp_file.path(), agy_settings_file.as_ref().map(|f| f.path()), prompt, domain, is_probe, &scope)?;
    let timeout = if is_probe { cfg.timeout_seconds.min(60) } else { cfg.timeout_seconds };
    let started = Instant::now();
    let cwd = scope.workdir.as_deref().unwrap_or(root);
    let mut env = cli_env(root);
    if let Some(tok) = run_token { env.insert(crate::mcp::binding::ENV_RUN_TOKEN.into(), tok.into()); }
    // Background runs never inherit a chat actor marker (it would give their MCP server the chat tool subset).
    let stripped: Vec<&str> = STRIPPED_ENV.iter().copied().chain([
        crate::mcp::ENV_MCP_ACTOR,
        crate::chat_spawns::ENV_SPAWN_NONCE,
        crate::chat_spawns::ENV_SPAWN_URL,
        crate::mcp::binding::ENV_BIND_SESSION_ID,
        crate::mcp::binding::ENV_BIND_PROPOSAL_ID,
    ]).collect();
    let out = runtime::run_with_env(root, &inv.args, timeout as f64, Some(cwd), inv.stdin.as_deref(), &env, &stripped);
    Ok(CliRunResult::from_parsed(parse_output_full(&cfg.provider, out.code, &out.stdout, &out.stderr), out.code, round_dur(started), inv.preview, false))
}

fn chat_timeout(cfg: &BrainConfig) -> u64 { cfg.timeout_seconds }

/// `images` only change the claude invocation (native image blocks in its stream-json stdin message); agy reads them
/// from the paths listed in `prompt` because its stream-json input accepts text blocks only.
#[cfg(test)]
pub fn build_chat_invocation(
    cfg: &BrainConfig, binary: &Path, access: &ChatAccess, mcp_config: Option<&Path>, agy_settings: Option<&Path>, prompt: &str, images: &[ChatImageFile],
) -> Result<Invocation> {
    build_chat_invocation_with_session(cfg, binary, access, mcp_config, agy_settings, prompt, images, None)
}

#[allow(clippy::too_many_arguments)]
pub fn build_chat_invocation_with_session(
    cfg: &BrainConfig, binary: &Path, access: &ChatAccess, mcp_config: Option<&Path>, agy_settings: Option<&Path>,
    prompt: &str, images: &[ChatImageFile], session_resume: Option<Option<&str>>,
) -> Result<Invocation> {
    let (model, effort, full_access, sandbox) = (
        cfg.model.trim(),
        cfg.effort.trim(),
        cfg.chat_permission_mode == ChatPermissionMode::FullAccess,
        cfg.chat_permission_mode == ChatPermissionMode::Sandbox,
    );
    let mut args = vec![binary.to_string_lossy().into_owned()];
    let stdin = match cfg.provider.as_str() {
        "claude" => {
            let mcp = mcp_config.ok_or("claude 对话缺少 MCP 配置")?;
            let root = access.read_dirs.first().ok_or("claude 对话缺少工作目录")?;
            let mut hard_deny = if full_access { vec![] } else { claude_protected_rules(root, mcp) };
            if sandbox {
                for tool in ["Edit", "Write"] {
                    hard_deny.extend(claude_scope_rules(tool, &access.readonly_repos));
                }
                for secret in &access.secrets {
                    for tool in ["Read", "Edit", "Write"] {
                        hard_deny.push(claude_path_rule(tool, secret));
                    }
                }
            }
            if let Some(sc) = access.scope.as_ref().filter(|_| !full_access) {
                for tool in ["Read", "Edit", "Write"] { hard_deny.extend(claude_scope_rules(tool, &sc.deny_read)); }
            }
            let settings = if full_access {
                json!({"sandbox": {"enabled": false}})
            } else if sandbox {
                json!({"permissions": {"deny": hard_deny}})
            } else {
                json!({"permissions": {"ask": access.secrets.iter().map(|p| claude_path_rule("Read", p)).collect::<Vec<_>>(), "deny": hard_deny}})
            };
            args.push("-p".into());
            if session_resume.is_none() {
                args.push("--no-session-persistence".into());
            }
            args.extend(runtime::strings(&[
                "--output-format", "stream-json", "--verbose",
                "--include-partial-messages", "--mcp-config", &mcp.to_string_lossy(),
                "--strict-mcp-config", "--disable-slash-commands",
                "--setting-sources", if full_access { "" } else { "project" }, "--settings", &settings.to_string(),
            ]));
            if full_access {
                args.push("--dangerously-skip-permissions".into());
            } else if sandbox {
                args.extend(runtime::strings(&["--permission-mode", "auto"]));
            } else {
                args.extend(runtime::strings(&["--permission-mode", "default", "--permission-prompt-tool", CHAT_PERMISSION_PROMPT_TOOL]));
            }
            push_add_dirs(&mut args, access);
            push_opt_flag(&mut args, "--model", model);
            push_opt_flag(&mut args, "--effort", effort);
            let zeno_tools: Vec<String> = crate::mcp::schema::NAMES.iter()
                .map(|n| format!("mcp__zeno__{n}")).filter(|t| t != CHAT_PERMISSION_PROMPT_TOOL).collect();
            args.extend(["--allowedTools".into(), zeno_tools.join(",")]);
            if !full_access {
                args.push("--disallowedTools".into());
                args.extend(CLAUDE_CHAT_DENIED_TOOLS.iter().map(|t| (*t).into()));
                args.extend(flag_safe(&hard_deny));
            }
            args.extend(["--tools".into(), if full_access { "default" } else { CLAUDE_CHAT_TOOLS }.into()]);
            if let Some(Some(rid)) = session_resume.map(|r| r.map(str::trim).filter(|s| !s.is_empty())) {
                args.extend(["--resume".into(), rid.into()]);
            }
            // Always stream-json input, so a running turn can take steers on the same stdin (see `ClaudeSteerPipe`).
            args.extend(runtime::strings(&["--input-format", "stream-json", "--replay-user-messages"]));
            claude_stream_user_stdin(prompt, images)?
        }
        "agy" => {
            // `0` tells agy to wait until the turn completes; positive timeouts stop shortly before the outer kill to flush events.
            let print_timeout = match chat_timeout(cfg) {
                0 => 0,
                t => t.saturating_sub(15).max(1),
            };
            agy_stream_base_args(&mut args, print_timeout, Some(agy_settings.ok_or("agy 对话缺少会话级权限配置")?));
            push_add_dirs(&mut args, access);
            append_agy_model_args(&mut args, model, effort);
            if let Some(Some(rid)) = session_resume.map(|r| r.map(str::trim).filter(|s| !s.is_empty())) {
                args.extend(["--resume".into(), rid.into()]);
            }
            args.push(if full_access { "--dangerously-skip-permissions" } else { "--sandbox" }.into());
            agy_user_stdin(prompt)
        }
        other => return Err(format!("{other} 不支持流式直连对话（仅支持 {}）", STREAMING_CHAT_PROVIDERS.join(" / "))),
    };
    let preview = invocation_preview(&args, prompt);
    Ok(Invocation { args, stdin: Some(stdin), preview, prompt_file: None })
}

pub struct ChatPermissionChannel { pub nonce: String, pub url: String }

/// The chat run's sub-agent channel (`crate::chat_spawns`): its registry nonce and the server's spawn endpoint.
pub struct ChatSpawnChannel { pub nonce: String, pub url: String }

/// Per-run channels a chat CLI's MCP server talks back on (all optional), plus per-turn extra read-only dirs.
#[derive(Default)]
pub struct ChatChannels {
    pub permission: Option<ChatPermissionChannel>,
    pub spawn: Option<ChatSpawnChannel>,
    pub extra_read_dirs: Vec<PathBuf>,
    pub bind_session_id: Option<String>,
    pub session_resume: Option<Option<String>>,
}

/// Silence after a `result` before a still-open steer stdin is closed anyway, so a missed close cannot hang the run.
/// Closing never loses a steer already written: claude still answers everything queued on stdin before it exits.
pub const STEER_IDLE_CLOSE: Duration = Duration::from_secs(2);

/// Owner messages injected into a running claude chat over its stream-json stdin, which is kept open for them.
/// A steer counts as delivered only when the CLI echoes it back (`--replay-user-messages`:
/// `{"type":"user","isReplay":true,"uuid":<our id>,...}`), which happens when the CLI actually consumes it — mid-turn
/// (absorbed into the running turn) or right after a `result` (answered in a follow-up turn with its own `result`).
/// stdin closes on a `result` once every written steer is acknowledged. That decision and every steer write happen
/// under the same lock, so nothing is written after the close (`send` then returns false and the caller defers it).
#[derive(Default)]
pub struct ClaudeSteerPipe { stdin: runtime::LiveStdin, state: std::sync::Mutex<SteerPipeState> }

#[derive(Default)]
struct SteerPipeState { written: Vec<String>, acked: std::collections::HashSet<String>, saw_result: bool, last_line: Option<Instant> }

impl ClaudeSteerPipe {
    fn state(&self) -> std::sync::MutexGuard<'_, SteerPipeState> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }
    /// One stream-json user message on the live stdin; false = stdin already closed (nothing written).
    pub fn send(&self, id: &str, text: &str) -> bool {
        let mut st = self.state();
        let line = format!("{}\n", json!({"type": "user", "uuid": id, "message": {"role": "user", "content": [{"type": "text", "text": text}]}}));
        if !self.stdin.lock().write(&line) { return false; }
        st.written.push(id.into());
        true
    }
    pub fn is_closed(&self) -> bool { let _st = self.state(); self.stdin.lock().is_closed() }
    /// Written steers the CLI never acknowledged (meaningful once the run is over).
    pub fn undelivered(&self) -> Vec<String> {
        let st = self.state();
        st.written.iter().filter(|id| !st.acked.contains(*id)).cloned().collect()
    }
    fn observe(&self, line: &str) {
        let mut st = self.state();
        st.last_line = Some(Instant::now());
        let trimmed = line.trim();
        let (replay, result) = (trimmed.contains("\"isReplay\""), trimmed.contains("\"result\""));
        if !trimmed.starts_with('{') || !(replay || result) { return; }
        let Ok(doc) = serde_json::from_str::<Value>(trimmed) else { return };
        match doc["type"].as_str() {
            Some("user") if doc["isReplay"] == true => { let id = s(&doc["uuid"]); if !id.is_empty() { st.acked.insert(id); } }
            Some("result") => {
                st.saw_result = true;
                if st.written.iter().all(|id| st.acked.contains(id)) { self.stdin.lock().close(); }
            }
            _ => {}
        }
    }
    fn tick(&self) {
        let st = self.state();
        if st.saw_result && st.last_line.is_some_and(|t| t.elapsed() >= STEER_IDLE_CLOSE) { self.stdin.lock().close(); }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn execute_chat(
    root: &Path, cfg: &BrainConfig, prompt: &str, images: &ChatImages, session_id: &str, domain: &str, channels: &ChatChannels, ctl: &runtime::RunControl,
) -> Result<CliRunResult> {
    if !STREAMING_CHAT_PROVIDERS.contains(&cfg.provider.as_str()) {
        return Err(format!("{} 不支持对话模式（对话仅支持 {}）", cfg.provider, STREAMING_CHAT_PROVIDERS.join(" / ")));
    }
    let binary = chat_binary(root, cfg, &cfg.provider)
        .ok_or_else(|| format!("未找到 CLI 可执行文件：{}（请确认已安装并在 PATH / 自定义路径中可用）", cfg.provider))?;
    let mut access = chat_turn_access_with_extra(root, domain, images, &channels.extra_read_dirs)?;
    let wt_slot = channels.bind_session_id.as_deref()
        .filter(|sid| crate::runners::valid_session_id(sid) && matches!(cfg.chat_permission_mode, ChatPermissionMode::Sandbox | ChatPermissionMode::FullAccess))
        .map(|sid| crate::runners::worktree_mgr::session_worktree_slot(root, sid));
    if let Some(slot) = &wt_slot {
        let _ = std::fs::create_dir_all(slot);
        if !access.read_dirs.contains(slot) { access.read_dirs.push(slot.clone()); }
        if !access.writable_dirs.contains(slot) { access.writable_dirs.push(slot.clone()); }
        if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(slot) {
            sc.allow_read.push(slot.clone());
        }
        for gd in &access.writable_dirs {
            if !access.read_dirs.contains(gd) { access.read_dirs.push(gd.clone()); }
            if let Some(sc) = access.scope.as_mut() && !sc.allow_read.contains(gd) {
                sc.allow_read.push(gd.clone());
            }
        }
    }
    let (mcp_file, agy_settings_file) = if cfg.provider == "agy" {
        ensure_agy_workspace_mcp(root)?;
        (None, Some(util::write_temp_json("zeno-agy-chat-settings-", &agy_chat_settings(&access, cfg.chat_permission_mode))?))
    } else {
        let mut mcp_args = vec!["--root".into(), root.to_string_lossy().into_owned(), "--actor".into(), "chat".into()];
        if !session_id.trim().is_empty() { mcp_args.extend(["--chat-session".into(), session_id.trim().into()]); }
        if let Some(bsid) = channels.bind_session_id.as_deref().filter(|s| crate::runners::valid_session_id(s)) {
            mcp_args.extend(["--bind-session-id".into(), bsid.into()]);
        }
        let mut server = json!({"command": mcp_binary_path().to_string_lossy(), "args": mcp_args});
        let mut env = serde_json::Map::new();
        if let Some(p) = channels.permission.as_ref().filter(|_| cfg.chat_permission_mode == ChatPermissionMode::Review) {
            env.insert(crate::chat_permissions::ENV_RUN_NONCE.into(), json!(p.nonce));
            env.insert(crate::chat_permissions::ENV_PERMISSION_URL.into(), json!(p.url));
        }
        if let Some(sp) = channels.spawn.as_ref() {
            env.insert(crate::chat_spawns::ENV_SPAWN_NONCE.into(), json!(sp.nonce));
            env.insert(crate::chat_spawns::ENV_SPAWN_URL.into(), json!(sp.url));
        }
        if !env.is_empty() { server["env"] = Value::Object(env); }
        (Some(util::write_temp_json("zeno-chat-mcp-", &json!({"mcpServers": {"zeno": server}}))?), None)
    };
    let resume_ref = channels.session_resume.as_ref().map(|opt| opt.as_deref());
    let inv = build_chat_invocation_with_session(cfg, &binary, &access, mcp_file.as_ref().map(|f| f.path()), agy_settings_file.as_ref().map(|f| f.path()), prompt, &images.files, resume_ref)?;
    let mut extra = cli_env(root);
    if cfg.provider == "claude" { extra.insert("MCP_TOOL_TIMEOUT".into(), CHAT_MCP_TOOL_TIMEOUT_MS.to_string()); }
    // agy shares the workspace MCP config, so the chat identity and session reach its MCP server only through the
    // inherited env.
    if cfg.provider == "agy" {
        extra.insert(crate::mcp::ENV_MCP_ACTOR.into(), "chat".into());
        if util::valid_store_id(session_id.trim()) { extra.insert(crate::mcp::ENV_CHAT_SESSION.into(), session_id.trim().into()); }
        if let Some(bsid) = channels.bind_session_id.as_deref().filter(|s| crate::runners::valid_session_id(s)) {
            extra.insert(crate::mcp::binding::ENV_BIND_SESSION_ID.into(), bsid.into());
        }
        if let Some(sp) = channels.spawn.as_ref() {
            extra.insert(crate::chat_spawns::ENV_SPAWN_NONCE.into(), sp.nonce.clone());
            extra.insert(crate::chat_spawns::ENV_SPAWN_URL.into(), sp.url.clone());
        }
    }
    let started = Instant::now();
    let out = runtime::run_controlled(root, &inv.args, chat_timeout(cfg) as f64, Some(root), inv.stdin.as_deref(), &extra, STRIPPED_ENV, ctl);
    if let Some(slot) = &wt_slot {
        let _ = std::fs::remove_dir(slot);
    }
    let cancelled = out.code == runtime::CANCELLED_EXIT_CODE && ctl.cancel.is_some_and(|c| c());
    let mut parsed = parse_output_full(&cfg.provider, out.code, &out.stdout, &out.stderr);
    if parsed.ok && !cancelled && parsed.full_text.trim().is_empty() {
        parsed.ok = false;
        parsed.summary.clear();
        if cfg.provider == "agy" {
            parsed.error_code = Some("permission_denied".into());
            parsed.error = Some("Antigravity 未生成回复。后台工具可能被权限拒绝或执行已中断；请检查聊天权限设置，或切换引擎重试。".into());
        } else {
            parsed.error = Some("模型未生成回复，请重试或切换引擎。".into());
        }
    }
    Ok(CliRunResult::from_parsed(parsed, out.code, round_dur(started), inv.preview, cancelled))
}

/// `steer` (claude only): keeps stdin open for owner messages injected while the run is going; without it stdin
/// closes after the prompt as before.
#[allow(clippy::too_many_arguments)]
pub fn execute_chat_streaming(
    root: &Path, cfg: &BrainConfig, prompt: &str, images: &ChatImages, session_id: &str, domain: &str,
    channels: &ChatChannels, cancel: Option<&(dyn Fn() -> bool + Sync)>, steer: Option<std::sync::Arc<ClaudeSteerPipe>>,
    on_event: &mut dyn FnMut(ChatStreamEvent),
) -> Result<CliRunResult> {
    use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
    let (tx, rx) = std::sync::mpsc::channel::<ChatStreamEvent>();
    let provider = cfg.provider.clone();
    let steer = steer.filter(|_| provider == "claude");
    let (saw_stream, saw_result) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (sf, rf, decoder) = (saw_stream.clone(), saw_result.clone(), Mutex::new(StreamLineDecoder::default()));
    let (line_pipe, tick_pipe) = (steer.clone(), steer.clone());
    let tick = move || if let Some(p) = &tick_pipe { p.tick(); };
    let ctl = runtime::RunControl {
        cancel,
        live_stdin: steer.as_ref().map(|p| p.stdin.clone()),
        tick: steer.is_some().then_some(&tick as &(dyn Fn() + Sync)),
        on_stdout_line: Some(Arc::new(move |line: &str| {
            // Ack / close bookkeeping runs before the line's events are forwarded, so `SteerAck` never outruns it.
            if let Some(p) = &line_pipe { p.observe(line); }
            let (events, keep) = decoder.lock().unwrap_or_else(|e| e.into_inner()).decode(&provider, line);
            if provider == "claude" {
                let trimmed = line.trim();
                if !keep { sf.store(true, Ordering::Relaxed); }
                else if trimmed.starts_with('{') && serde_json::from_str::<Value>(trimmed).is_ok_and(|d| d["type"] == "result") {
                    rf.store(true, Ordering::Relaxed);
                }
            }
            for ev in events { let _ = tx.send(ev); }
            keep
        })),
    };
    let res = std::thread::scope(|scope| {
        let run = scope.spawn(move || { let ctl = ctl; execute_chat(root, cfg, prompt, images, session_id, domain, channels, &ctl) });
        for ev in rx { on_event(ev); }
        run.join().unwrap_or_else(|_| Err("chat CLI runner panicked".into()))
    });
    res.map(|mut res| {
        if res.exit_code == 0 && !res.cancelled && saw_stream.load(Ordering::Relaxed) && !saw_result.load(Ordering::Relaxed) {
            res.ok = false;
            res.summary.clear();
            res.full_text.clear();
            res.error = Some(format!("claude 未返回最终结果（exit code {}）", res.exit_code));
        }
        res
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_prompt_goes_to_a_temp_file_on_windows() {
        let prompt = "line 1\r\nline 2";
        let mut args = vec!["opencode".to_string()];
        assert!(push_opencode_prompt(&mut args, prompt, false).unwrap().is_none());
        assert_eq!(args, ["opencode", prompt]);
        let mut args = vec!["opencode".to_string()];
        let f = push_opencode_prompt(&mut args, prompt, true).unwrap().unwrap();
        let path = f.to_path_buf();
        assert_eq!(&args[1..], ["Follow the full task instructions in the attached file.", "-f", &*path.to_string_lossy()]);
        assert!(args.iter().all(|a| !a.contains(['\r', '\n'])));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), prompt);
        drop(f);
        assert!(!path.exists());
        assert!(batch_argv_rejects(Path::new(r"C:\npm\x.CMD"), "a\nb", true) && batch_argv_rejects(Path::new("x.bat"), "a\rb", true));
        assert!(!batch_argv_rejects(Path::new("x.cmd"), "a\nb", false) && !batch_argv_rejects(Path::new("x.cmd"), "ab", true));
        assert!(!batch_argv_rejects(Path::new("x.exe"), "a\nb", true));
    }

    #[test]
    fn claude_path_rule_uses_posix_form_for_windows_paths() {
        assert_eq!(claude_path_rule("Read", r"C:\Users\you\ZenoData\todos\a.md"), "Read(//c/Users/you/ZenoData/todos/a.md)");
        assert_eq!(claude_path_rule("Edit", r"\\?\D:\data\x"), "Edit(//d/data/x)");
        assert_eq!(claude_path_rule("Read", r"C:\Users\you\**"), "Read(//c/Users/you/**)");
        assert_eq!(claude_path_rule("Read", "C:"), "Read(//c)");
        assert_eq!(claude_path_rule("Read", "C:foo"), "Read(C:foo)");
        assert_eq!(claude_scope_rules("Read", &[PathBuf::from(r"C:\Users\you")]), ["Read(//c/Users/you)", "Read(//c/Users/you/**)"]);
        assert_eq!(claude_path_rule("Read", "/abs/p"), "Read(//abs/p)");
        assert_eq!(claude_path_rule("Edit", "~/.claude/**"), "Edit(~/.claude/**)");
        assert_eq!(claude_path_rule("Read", "**/.env"), "Read(//**/.env)");
        assert_eq!(claude_path_rule("Read", "rel/p"), "Read(rel/p)");
    }

    #[test]
    fn agy_global_mcp_without_binding_file_is_flagged() {
        let tmp = util::test_root();
        let path = tmp.path().join("mcp_config.json");
        let (agy, claude) = (BrainConfig { provider: "agy".into(), ..Default::default() }, BrainConfig { provider: "claude".into(), ..Default::default() });
        assert!(agy_binding_warning_at(&agy, &path).is_none(), "missing file");
        for (doc, flagged) in [
            (json!({}), false),
            (json!({"mcpServers": {"other": {"command": "x"}}}), false),
            (json!({"mcpServers": {"zeno": {"command": "zeno-mcp", "args": ["--root", "/r"]}}}), true),
            (json!({"mcpServers": {"zeno": {"command": "zeno-mcp"}}}), true),
            (json!({"mcpServers": {"zeno": {"command": "zeno-mcp", "args": ["--root", "/r", "--binding-file", "/b.json"]}}}), false),
        ] {
            util::write_json(&path, &doc).unwrap();
            assert_eq!(agy_binding_warning_at(&agy, &path).is_some(), flagged, "{doc}");
            assert!(agy_binding_warning_at(&claude, &path).is_none());
        }
    }
    use crate::testkit::write_exec_script;

    fn chat_cfg(provider: &str) -> BrainConfig {
        BrainConfig {
            provider: provider.into(), model: "m1".into(), effort: "high".into(), permission_mode: "workspace_auto".into(),
            extra_args: vec!["--dangerously-skip-permissions".into(), "--add-dir".into(), "/".into()],
            ..Default::default()
        }
    }

    fn test_access() -> ChatAccess {
        ChatAccess {
            read_dirs: vec![PathBuf::from("/data/zeno"), PathBuf::from("/code/repo-a")],
            secrets: CHAT_SECRET_PATHS.iter().map(|p| (*p).into()).chain(["/keys/wechat.json".into()]).collect(),
            scope: None,
            ..Default::default()
        }
    }

    fn values_after<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
        let Some(pos) = args.iter().position(|a| a == flag) else { return vec![] };
        args[pos + 1..].iter().take_while(|a| !a.starts_with("--")).map(String::as_str).collect()
    }

    fn stream_fixture() -> Vec<String> {
        let delta = |text: &str| json!({"type":"stream_event","parent_tool_use_id":null,"session_id":"x","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}}).to_string();
        vec![
            json!({"type":"system","subtype":"init","model":"claude-x","tools":["Read"]}).to_string(),
            json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start","message":{"id":"m1"}}}).to_string(),
            delta("你好"),
            delta("，世界"),
            json!({"type":"stream_event","parent_tool_use_id":"toolu_1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"SUBAGENT"}}}).to_string(),
            json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{\"a\""}}}).to_string(),
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"你好，世界"}]}}).to_string(),
            json!({"type":"user","message":{"content":[{"type":"tool_result","content":"x".repeat(50_000)}]}}).to_string(),
            json!({"type":"result","subtype":"success","is_error":false,"result":"最终回答","num_turns":2,"total_cost_usd":0.02,"modelUsage":{"claude-x":{"inputTokens":10,"outputTokens":20}}}).to_string(),
        ]
    }

    #[test]
    fn claude_resolved_model_prefers_main_model_over_helper() {
        let stdout = r#"{"type":"result","is_error":false,"result":"ok","num_turns":1,"total_cost_usd":0.0123,"usage":{"input_tokens":1,"output_tokens":480},"modelUsage":{"claude-haiku-x":{"inputTokens":300,"outputTokens":12,"cacheReadInputTokens":0,"cacheCreationInputTokens":0},"claude-sonnet-x":{"inputTokens":9,"outputTokens":480,"cacheReadInputTokens":20000,"cacheCreationInputTokens":1500}}}"#;
        let p = parse_output_full("claude", 0, stdout, "");
        assert_eq!(p.resolved_model, "claude-sonnet-x");
        assert_eq!((p.usage.input_tokens, p.usage.output_tokens, p.usage.cache_read_tokens, p.usage.cache_write_tokens, p.usage.calls, p.usage.metered), (309, 492, 20000, 1500, 1, true));
        assert_eq!((p.usage.cost_usd, p.cost_usd), (Some(0.0123), Some(0.0123)));
    }

    #[test]
    fn cli_usage_codex_last_turn_and_unknown_engines_unmetered() {
        let p = parse_output_full("codex", 0, "{\"type\":\"thread.started\"}\n{\"type\":\"item.completed\",\"item\":{\"text\":\"done\"}}\n{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1200,\"cached_input_tokens\":1000,\"output_tokens\":80}}\n", "");
        assert!(p.ok);
        assert_eq!((p.usage.input_tokens, p.usage.cache_read_tokens, p.usage.output_tokens, p.usage.metered), (200, 1000, 80, true));
        let p = parse_output_full("agy", 0, r#"{"status":"SUCCESS","response":"hi"}"#, "");
        assert!(p.ok && !p.usage.metered && p.usage.calls == 1);
        assert!(!parse_output_full("custom", 0, "plain text", "").usage.metered);
    }

    #[test]
    fn agy_missing_result_does_not_surface_protocol_json_as_an_answer() {
        for output in ["", r#"{"event":"init","init":{"model":"m1"}}"#] {
            let p = parse_output_full("agy", 0, output, "");
            assert!(!p.ok && p.full_text.is_empty() && p.error.unwrap().contains("未返回最终结果"));
        }
    }

    #[test]
    fn agy_full_access_settings_are_passed_to_the_process() {
        let root = util::test_root();
        let stub = write_exec_script(root.path(), "fake-agy.sh", "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do if [ \"$1\" = \"--settings\" ]; then shift; cat \"$1\" > captured-settings.json; fi; shift; done\ncat > captured-prompt.txt\nprintf '%s' \"$ZENO_CHAT_SESSION\" > captured-session.txt\nprintf '%s' \"$ZENO_MCP_ACTOR\" > captured-actor.txt\nprintf '%s|%s' \"$ZENO_CHAT_SPAWN_NONCE\" \"$ZENO_CHAT_SPAWN_URL\" > captured-spawn.txt\nprintf '%s\\n' '{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"ok\"}}'\n");
        let cfg = BrainConfig { provider: "agy".into(), binary: stub.to_string_lossy().into(), chat_permission_mode: ChatPermissionMode::FullAccess, ..Default::default() };
        let spawn = ChatSpawnChannel { nonce: "sp4wn-agy".into(), url: "http://127.0.0.1:9/api/chat/spawn".into() };
        let res = execute_chat(root.path(), &cfg, "hello", &Default::default(), "s_fullagy", "all", &ChatChannels { spawn: Some(spawn), ..Default::default() }, &Default::default()).unwrap();
        assert!(res.ok && res.full_text == "ok", "{:?}", res.error);
        let st = util::read_json(&root.path().join("captured-settings.json"));
        assert_eq!((&st["allowNonWorkspaceAccess"], &st["enableTerminalSandbox"], &st["permissions"]["deny"]), (&json!(true), &json!(false), &json!([])));
        assert_eq!(util::read_json(&root.path().join("captured-prompt.txt"))["message"]["content"], "hello");
        assert_eq!(util::read_text(&root.path().join("captured-session.txt")).unwrap(), "s_fullagy", "agy's MCP server learns the chat session from the env");
        assert_eq!(util::read_text(&root.path().join("captured-actor.txt")).unwrap(), "chat", "agy's MCP server learns it serves a chat run from the env");
        assert_eq!(util::read_text(&root.path().join("captured-spawn.txt")).unwrap(), "sp4wn-agy|http://127.0.0.1:9/api/chat/spawn", "agy's MCP server gets the spawn channel from the env");
    }

    #[test]
    fn full_access_chat_uses_cli_bypass_without_zeno_restrictions() {
        let access = test_access();
        let mode = ChatPermissionMode::FullAccess;
        let st = agy_chat_settings(&access, mode);
        assert_eq!((&st["permissions"]["deny"], &st["allowNonWorkspaceAccess"], &st["enableTerminalSandbox"]), (&json!([]), &json!(true), &json!(false)));
        for provider in ["claude", "agy"] {
            let mut cfg = chat_cfg(provider);
            cfg.chat_permission_mode = mode;
            let inv = build_chat_invocation(&cfg, Path::new("/usr/bin/true"), &access, Some(Path::new("/tmp/mcp.json")), Some(Path::new("/tmp/agy.json")), "hello", &[]).unwrap();
            assert_eq!(inv.args.iter().filter(|a| *a == "--dangerously-skip-permissions").count(), 1);
            for flag in ["--sandbox", "--permission-prompt-tool", "--permission-mode", "--disallowedTools", "/"] {
                assert!(!inv.args.iter().any(|a| a == flag), "{provider}: {flag}");
            }
            if provider == "claude" {
                assert_eq!((values_after(&inv.args, "--tools"), values_after(&inv.args, "--setting-sources")), (vec!["default"], vec![""]));
                let doc: Value = serde_json::from_str(values_after(&inv.args, "--settings")[0]).unwrap();
                assert_eq!(doc["sandbox"]["enabled"], false);
                assert!(doc.get("permissions").is_none());
            }
            let root = util::test_root();
            cfg.permission_mode = "triage_safe".into();
            cfg.extra_args.clear();
            let bg = build_invocation(root.path(), &cfg, Path::new("/usr/bin/true"), Path::new("/tmp/mcp.json"), Some(Path::new("/tmp/agy.json")), "hello", "personal", false, &Default::default()).unwrap();
            assert!(!bg.args.iter().any(|a| a == "--dangerously-skip-permissions"));
        }
    }

    #[test]
    fn claude_chat_invocation_prompts_for_risky_calls() {
        let (bin, access, mcp) = (Path::new("/usr/bin/true"), test_access(), Path::new("/tmp/chat-mcp.json"));
        let claude = build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(mcp), None, "hello", &[]).unwrap();
        let a = &claude.args;
        let pos = |f: &str| a.iter().position(|x| x == f).unwrap();
        assert_eq!(values_after(a, "--output-format"), vec!["stream-json"]);
        assert!(pos("--verbose") < pos("--tools") && pos("--include-partial-messages") < pos("--tools"));
        assert_eq!((values_after(a, "--permission-mode"), values_after(a, "--permission-prompt-tool"), values_after(a, "--setting-sources")),
            (vec!["default"], vec!["mcp__zeno__permission_prompt"], vec!["project"]));
        assert!(!a.iter().any(|x| x == "dontAsk" || x == "--permission-prompts"));
        assert_eq!((values_after(a, "--add-dir"), values_after(a, "--mcp-config"), values_after(a, "--tools")),
            (vec!["/code/repo-a"], vec!["/tmp/chat-mcp.json"], vec![CLAUDE_CHAT_TOOLS]));
        assert!(a.iter().any(|x| x == "--strict-mcp-config"));
        let allowed = values_after(a, "--allowedTools")[0];
        for want in ["mcp__zeno__zeno_add_todo", "mcp__zeno__zeno_calendar_events", "mcp__zeno__zeno_draft_reply"] {
            assert!(allowed.contains(want));
        }
        assert!(!allowed.contains("permission_prompt") && !allowed.contains("Bash") && !allowed.split(',').any(|t| t == "Read" || t == "Edit"));
        let denied = values_after(a, "--disallowedTools");
        for want in [
            "NotebookEdit", "Task", "Agent", "Edit(//data/zeno/.claude/**)", "Write(//data/zeno/config/**)",
            "Edit(//data/zeno/state/decisions.json)", "Edit(//data/zeno/state/chat_actions.log)",
            "Edit(//data/zeno/CLAUDE.md)", "Write(//data/zeno/CLAUDE.local.md)", "Edit(//data/zeno/.agents/**)",
            "Edit(~/.claude/**)", "Edit(//tmp/chat-mcp.json)",
        ] {
            assert!(denied.contains(&want), "missing deny {want}");
        }
        assert!(!denied.iter().any(|d| *d == "Bash" || d.starts_with("Read(")));
        let settings: Value = serde_json::from_str(values_after(a, "--settings")[0]).unwrap();
        let perms = &settings["permissions"];
        assert!(perms.get("blockReadsOutsideWorkingDirectories").is_none());
        let ask: Vec<&str> = perms["ask"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for want in [
            "Read(~/.ssh/**)", "Read(~/.config/**)", "Read(~/.aws/**)", "Read(~/.gnupg/**)",
            "Read(~/Library/Keychains/**)", "Read(//**/.env)", "Read(//**/.env.*)",
            "Read(//**/.git-credentials)", "Read(//**/.netrc)", "Read(//keys/wechat.json)",
        ] {
            assert!(ask.contains(&want), "missing ask {want}");
        }
        assert!(perms["deny"].as_array().unwrap().contains(&json!("Edit(//data/zeno/config/**)")));
        for bad in ["--dangerously-skip-permissions", "/", "acceptEdits"] { assert!(!a.iter().any(|x| x == bad)); }
        let user_line = json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "hello"}]}});
        assert_eq!(serde_json::from_str::<Value>(claude.stdin.as_deref().unwrap().trim()).unwrap(), user_line);
        assert!(build_chat_invocation(&chat_cfg("claude"), bin, &access, None, None, "hi", &[]).is_err());
        let mut unlimited = chat_cfg("claude");
        unlimited.timeout_seconds = 0;
        assert_eq!(chat_timeout(&unlimited), 0);
        let mut long = chat_cfg("claude");
        long.timeout_seconds = 5000;
        assert_eq!(chat_timeout(&long), 5000);
    }

    #[test]
    fn agy_model_effort_selection_is_consistent_across_invocations() {
        let root = util::test_root();
        let (bin, mcp, settings, access) = (Path::new("/usr/bin/true"), root.path().join("mcp.json"), root.path().join("agy-settings.json"), test_access());
        for (model, effort, exp_m, exp_e) in [
            ("gemini-4-hydrogen-medium", "high", "gemini-4-hydrogen", "high"),
            ("claude-sonnet-5-5-medium", "high", "claude-sonnet-5-5", "high"),
            ("gemini-4-neon-high", "low", "gemini-4-neon", "low"),
            ("gemini-4-carbon-medium", "medium", "gemini-4-carbon", "medium"),
            ("gemini-4-hydrogen-xhigh", "high", "gemini-4-hydrogen", "high"),
            ("gemini-4-hydrogen", "high", "gemini-4-hydrogen", "high"),
            ("gemini-4-hydrogen-medium", "", "gemini-4-hydrogen-medium", ""),
            ("gemini-pro-orchestrator-neon", "high", "gemini-pro-orchestrator-neon", ""),
            ("", "high", "", ""),
        ] {
            let cfg = BrainConfig { provider: "agy".into(), model: model.into(), effort: effort.into(), ..Default::default() };
            let mut invs = vec![build_chat_invocation(&cfg, bin, &access, None, Some(&settings), "hello", &[]).unwrap()];
            for probe in [false, true] {
                invs.push(build_invocation(root.path(), &cfg, bin, &mcp, Some(&settings), "hello", "personal", probe, &Default::default()).unwrap());
            }
            for inv in invs {
                for (flag, exp) in [("--model", exp_m), ("--effort", exp_e)] {
                    let expected: Vec<&str> = if exp.is_empty() { vec![] } else { vec![exp] };
                    assert_eq!(values_after(&inv.args, flag), expected, "{model}/{effort}");
                }
            }
        }
    }

    #[test]
    fn agy_chat_denies_every_command() {
        let (bin, access, settings) = (Path::new("/usr/bin/true"), test_access(), Path::new("/tmp/agy-settings.json"));
        let mut agy_cfg = chat_cfg("agy");
        agy_cfg.timeout_seconds = 0;
        let agy_unlimited = build_chat_invocation(&agy_cfg, bin, &access, None, Some(settings), "hello", &[]).unwrap();
        assert!(agy_unlimited.args.windows(2).any(|w| w == ["--print-timeout", "0s"]));
        agy_cfg.timeout_seconds = 3600;
        let agy = build_chat_invocation(&agy_cfg, bin, &access, None, Some(settings), "hello", &[]).unwrap();
        let a = &agy.args;
        assert!(a.iter().any(|x| x == "3585s") && a.iter().any(|x| x == "--sandbox"));
        assert_eq!((values_after(a, "--add-dir"), values_after(a, "--settings")), (vec!["/code/repo-a"], vec!["/tmp/agy-settings.json"]));
        for bad in ["--mode", "auto", "--dangerously-skip-permissions", "/"] { assert!(!a.iter().any(|x| x == bad)); }
        assert!(build_chat_invocation(&chat_cfg("agy"), bin, &access, None, None, "hi", &[]).is_err());

        let doc = agy_chat_settings(&access, ChatPermissionMode::Review);
        let rules = |k: &str| doc["permissions"][k].as_array().unwrap().iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>();
        let (allow, deny) = (rules("allow"), rules("deny"));
        for w in ["read_file(/data/zeno)", "read_file(/code/repo-a)", "mcp(zeno/*)"] { assert!(allow.contains(&w.into())); }
        assert!(!allow.iter().any(|r| r.starts_with("command(") || r.starts_with("write_file") || r.contains("url")));
        for w in [
            "write_file(*)".into(), "read_url(*)".into(), "execute_url(*)".into(), "command(*)".into(),
            format!("read_file({})", home_dir().join(".ssh").display()),
            "read_file(/code/repo-a/.env)".into(), "read_file(/keys/wechat.json)".into(),
        ] {
            assert!(deny.contains(&w), "missing deny {w}");
        }
        assert_eq!(doc["allowNonWorkspaceAccess"], false);
        for excluded in ["codex", "opencode", "custom"] {
            assert!(build_chat_invocation(&chat_cfg(excluded), bin, &access, Some(Path::new("/tmp/m.json")), Some(settings), "hi", &[]).is_err());
        }
    }

    #[test]
    fn execute_chat_runs_in_repo_root_with_private_permission_channel() {
        let root = util::test_root();
        let log = root.path().join("chat-run.log");
        let stub = write_exec_script(root.path(), "fake-claude.sh", &format!(
            "#!/bin/sh\ncat >/dev/null\n{{ pwd; printf '%s\\n' \"$@\"; echo \"MCP_TOOL_TIMEOUT=$MCP_TOOL_TIMEOUT\"; }} > '{l}'\ncfg=$(printf '%s\\n' \"$@\" | sed -n '/--mcp-config/{{n;p;}}')\ncat \"$cfg\" >> '{l}'\necho '{{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}}'\n",
            l = log.display()
        ));
        util::write_json(&root.path().join("config/runtime.json"), &json!({"chat_secret_paths": ["~/private-notes/**"]})).unwrap();
        let mut cfg = chat_cfg("claude");
        cfg.binary = stub.to_string_lossy().into();
        let ch = ChatPermissionChannel { nonce: "n0nce-abc".into(), url: "http://127.0.0.1:9/api/chat/permission/request".into() };
        let res = execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", "all", &ChatChannels { permission: Some(ch), ..Default::default() }, &Default::default()).unwrap();
        assert!(res.ok, "{:?}", res.error);
        let logged = std::fs::read_to_string(&log).unwrap();
        assert_eq!(PathBuf::from(logged.lines().next().unwrap()).canonicalize().unwrap(), root.path().canonicalize().unwrap());
        assert!(logged.contains("Read(~/private-notes/**)") && logged.contains("MCP_TOOL_TIMEOUT=330000") && !logged.contains("--dangerously-skip-permissions"));
        assert!(logged.contains("\"--actor\"") && logged.contains("\"s_abc123\"") && logged.contains("\"ZENO_CHAT_RUN_NONCE\": \"n0nce-abc\""));
        assert_eq!(logged.matches("n0nce-abc").count(), 1);
        assert!(!logged.contains("--bind-domain") && !logged.contains("--binding-file"));

        assert!(execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", "all", &Default::default(), &Default::default()).unwrap().ok);
        assert!(!std::fs::read_to_string(&log).unwrap().contains("ZENO_CHAT_RUN_NONCE"));
        // The spawn channel rides along in every permission mode (only the permission channel is review-only).
        cfg.chat_permission_mode = ChatPermissionMode::FullAccess;
        let channels = ChatChannels { spawn: Some(ChatSpawnChannel { nonce: "sp4wn-xyz".into(), url: "http://127.0.0.1:9/api/chat/spawn".into() }), ..Default::default() };
        assert!(execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", "all", &channels, &Default::default()).unwrap().ok);
        let logged = std::fs::read_to_string(&log).unwrap();
        assert!(logged.contains("\"ZENO_CHAT_SPAWN_NONCE\": \"sp4wn-xyz\"") && logged.contains("\"ZENO_CHAT_SPAWN_URL\": \"http://127.0.0.1:9/api/chat/spawn\"") && !logged.contains("ZENO_CHAT_RUN_NONCE"), "{logged}");
        cfg.chat_permission_mode = ChatPermissionMode::default();
        cfg.provider = "codex".into();
        assert!(execute_chat(root.path(), &cfg, "hi", &Default::default(), "s_abc123", "all", &Default::default(), &Default::default()).is_err());
    }

    #[test]
    fn stream_line_event_parses_claude_partial_messages() {
        let lines = stream_fixture();
        let (mut events, mut kept) = (vec![], vec![]);
        for line in &lines {
            let (evs, keep) = stream_line_event("claude", line);
            events.extend(evs);
            if keep { kept.push(line.clone()); }
        }
        assert_eq!(events, vec![ChatStreamEvent::MessageBreak, ChatStreamEvent::TextDelta("你好".into()), ChatStreamEvent::TextDelta("，世界".into())]);
        assert_eq!(kept, vec![lines.last().unwrap().clone()]);
        for stdout in [kept.join("\n"), lines.join("\n")] {
            let p = parse_output_full("claude", 0, &stdout, "");
            assert!(p.ok && p.full_text == "最终回答" && p.num_turns == Some(2) && p.resolved_model == "claude-x" && p.usage.metered && p.usage.output_tokens == 20);
        }
        assert_eq!(stream_line_event("claude", r#"{"is_error":false,"result":"ok"}"#), (vec![], true));
        assert_eq!(stream_line_event("claude", "Error: boom"), (vec![], true));
        assert_eq!(stream_line_event("claude", r#"{"type":"user","message":{"content":"xxx"#), (vec![], false));
        assert_eq!(stream_line_event("agy", r#"{"event":"init","init":{"model":"m"}}"#), (vec![], true));
        let ev = |parent: Value, event: Value| json!({"type":"stream_event","parent_tool_use_id":parent,"event":event}).to_string();
        for e in [json!({"type":"content_block_stop","index":0}), json!({"type":"message_stop"})] {
            assert_eq!(stream_line_event("claude", &ev(Value::Null, e.clone())), (vec![ChatStreamEvent::BlockEnd], false));
            assert_eq!(stream_line_event("claude", &ev(json!("toolu_1"), e)), (vec![], false));
        }
        let ts = json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"Bash"}});
        assert_eq!(stream_line_event("claude", &ev(Value::Null, ts.clone())), (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "claude-block-1".into(), name: "Bash".into(), arguments: json!({}) }], false));
        assert_eq!(stream_line_event("claude", &ev(json!("toolu_1"), ts)), (vec![], false));
        assert_eq!(stream_line_event("claude", &ev(Value::Null, json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}))), (vec![], false));
        let partial = parse_output_full("claude", 0, &lines[..4].join("\n"), "");
        assert!(!partial.ok && partial.full_text.is_empty() && partial.error.unwrap().contains("未返回最终结果"));
        assert!(!parse_output_full("claude", 0, &lines[0], "").ok);
    }

    /// Two-domain root (`company` strict, `personal` default) with todos and inboxes on disk.
    fn scoped_root() -> tempfile::TempDir {
        let root = crate::testkit::root_work_personal();
        for rel in ["todos/company.md", "todos/personal.md", "inbox/company/x.json", "inbox/personal/x.json"] {
            util::atomic_write(&root.path().join(rel), b"x").unwrap();
        }
        root
    }

    fn strs(v: &Value) -> Vec<String> { v.as_array().unwrap().iter().filter_map(|x| x.as_str().map(str::to_string)).collect() }

    #[test]
    fn agy_settings_are_domain_scoped_and_all_is_unchanged() {
        let root = scoped_root();
        let r = root.path();
        let rule = |k: &str, rel: &str| format!("{k}({})", r.join(rel).display());
        let sc = scope_paths::for_run(r, "personal").unwrap().unwrap();
        for mode in ["triage_safe", "workspace_auto"] {
            let st = agy_session_settings(r, mode, false, Some(&sc));
            let (allow, deny) = (strs(&st["permissions"]["allow"]), strs(&st["permissions"]["deny"]));
            assert!(!allow.contains(&format!("read_file({})", r.display())) && !allow.contains(&format!("write_file({})", r.display())), "{mode}: blanket root grant");
            assert!(allow.contains(&rule("read_file", "todos/personal.md")) && allow.contains(&"mcp(zeno/*)".into()));
            for rel in ["todos/company.md", "inbox/company", "state", "inbox/wechat"] { assert!(deny.contains(&rule("read_file", rel)), "{mode}: {rel}"); }
            assert!(!allow.iter().any(|a| a.contains("company")));
            if mode == "workspace_auto" {
                assert!(allow.contains(&rule("write_file", "todos/personal.md")) && deny.contains(&rule("write_file", "todos/company.md")));
            } else {
                assert!(deny.contains(&"write_file(*)".into()) && deny.contains(&"command(*)".into()));
            }
        }
        let unscoped = agy_session_settings(r, "triage_safe", false, None);
        assert!(strs(&unscoped["permissions"]["allow"]).contains(&format!("read_file({})", r.display())));
        assert_eq!(strs(&unscoped["permissions"]["deny"]), vec!["command(*)", "write_file(*)", "execute_url(*)", "download_url(*)"]);
        assert_eq!(agy_session_settings(r, "triage_safe", true, Some(&sc)), unscoped, "probe runs ignore scope");
    }

    #[test]
    fn claude_patrol_args_are_domain_scoped_and_all_is_unchanged() {
        let root = scoped_root();
        let r = root.path();
        let sc = scope_paths::for_run(r, "company").unwrap().unwrap();
        let rule = |t: &str, rel: &str| claude_path_rule(t, &r.join(rel).to_string_lossy());
        let (bin, mcp) = (Path::new("/usr/bin/true"), Path::new("/tmp/mcp.json"));
        for mode in ["triage_safe", "workspace_auto"] {
            let cfg = BrainConfig { provider: "claude".into(), permission_mode: mode.into(), ..Default::default() };
            let scope = RunScope { paths: Some(sc.clone()), workdir: None };
            let a = build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args;
            let allowed: Vec<&str> = values_after(&a, "--allowedTools")[0].split(',').collect();
            assert!(allowed.contains(&"mcp__zeno__*") && allowed.contains(&rule("Read", "todos/company.md").as_str()));
            assert!(!allowed.iter().any(|t| ["Read", "Glob", "Grep", "Edit", "Write"].contains(t)), "{mode}: blanket tool grant");
            assert!(!allowed.iter().any(|t| t.contains("personal")), "{mode}: other domain allowed");
            let denied = values_after(&a, "--disallowedTools");
            for rel in ["todos/personal.md", "inbox/personal", "state", "inbox/wechat"] {
                assert!(denied.contains(&rule("Read", rel).as_str()) && denied.contains(&rule("Read", &format!("{rel}/**")).as_str()), "{mode}: {rel}");
            }
            let settings: Value = serde_json::from_str(values_after(&a, "--settings")[0]).unwrap();
            assert!(strs(&settings["permissions"]["deny"]).contains(&rule("Read", "todos/personal.md")));
            if mode == "workspace_auto" {
                assert!(allowed.contains(&rule("Edit", "todos/company.md").as_str()) && denied.contains(&rule("Write", "todos/personal.md").as_str()));
                assert_eq!(values_after(&a, "--permission-mode"), vec!["acceptEdits"]);
            } else {
                assert_eq!((values_after(&a, "--permission-mode"), values_after(&a, "--tools")), (vec!["dontAsk"], vec!["Read,Glob,Grep"]));
                assert!(!allowed.iter().any(|t| t.starts_with("Edit(") || t.starts_with("Write(")));
            }
        }
        let cfg = BrainConfig { provider: "claude".into(), permission_mode: "triage_safe".into(), ..Default::default() };
        let all = build_invocation(r, &cfg, bin, mcp, None, "hi", "all", false, &Default::default()).unwrap().args;
        assert_eq!(values_after(&all, "--allowedTools"), vec!["mcp__zeno__*,Read,Glob,Grep"]);
        assert!(!all.iter().any(|x| x == "--disallowedTools" || x == "--settings"));
    }

    #[test]
    fn providers_without_path_permissions_run_single_domain_jobs_from_a_view_dir() {
        let root = scoped_root();
        let r = root.path();
        let (bin, mcp) = (Path::new("/usr/bin/true"), Path::new("/tmp/mcp.json"));
        let view = PathBuf::from("/views/company/run-1");
        let scope = RunScope { paths: scope_paths::for_run(r, "company").unwrap(), workdir: Some(view.clone()) };
        let mut cfg = BrainConfig { provider: "codex".into(), permission_mode: "triage_safe".into(), ..Default::default() };
        assert_eq!(values_after(&build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args, "-C"), vec!["/views/company/run-1"]);
        cfg.provider = "opencode".into();
        assert_eq!(values_after(&build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args, "--dir"), vec!["/views/company/run-1"]);
        cfg.provider = "custom".into();
        cfg.custom = super::super::CustomCliConfig { binary: "/usr/bin/true".into(), args: vec!["--cwd".into(), "{root}".into()], prompt_via: "stdin".into() };
        assert_eq!(values_after(&build_invocation(r, &cfg, bin, mcp, None, "hi", "company", false, &scope).unwrap().args, "--cwd"), vec!["/views/company/run-1"]);

        // End to end: the custom CLI runs inside a per-run view that only exposes the bound domain, then it is removed.
        let log = r.join("custom-run.log");
        let stub = write_exec_script(r, "fake-custom.sh", &format!(
            "#!/bin/sh\ncat >/dev/null\n{{ pwd; ls todos; ls inbox; [ -e state ] && echo HAS_STATE; }} > '{}' 2>&1\necho '{{\"result\":\"ok\"}}'\n", log.display()));
        cfg.custom.binary = stub.to_string_lossy().into();
        let res = execute(r, &cfg, "hi", "company", false).unwrap();
        assert!(res.ok, "{:?}", res.error);
        let logged = std::fs::read_to_string(&log).unwrap();
        let cwd = PathBuf::from(logged.lines().next().unwrap());
        assert!(cwd.starts_with(r.join("state/views/company").canonicalize().unwrap()), "{logged}");
        assert!(logged.contains("company.md") && !logged.contains("personal") && !logged.contains("HAS_STATE"), "{logged}");
        assert!(!cwd.exists(), "view dir not cleaned up");
        execute(r, &cfg, "hi", "all", false).unwrap();
        assert_eq!(PathBuf::from(std::fs::read_to_string(&log).unwrap().lines().next().unwrap()).canonicalize().unwrap(), r.canonicalize().unwrap());
        assert!(execute(r, &cfg, "hi", "nope", false).is_err(), "unknown domain must fail closed");
    }

    #[test]
    fn focused_chat_access_is_domain_scoped() {
        let root = scoped_root();
        let r = root.path();
        let rule = |t: &str, rel: &str| claude_path_rule(t, &r.join(rel).to_string_lossy());
        assert!(chat_access(r, "all").unwrap().scope.is_none() && chat_access(r, "nope").is_err());
        let access = chat_access(r, "personal").unwrap();
        assert_eq!(access.scope.as_ref().unwrap().domain, "personal");

        let doc = agy_chat_settings(&access, ChatPermissionMode::Review);
        let (allow, deny) = (strs(&doc["permissions"]["allow"]), strs(&doc["permissions"]["deny"]));
        assert!(!allow.contains(&format!("read_file({})", r.display())) && allow.contains(&format!("read_file({})", r.join("todos/personal.md").display())));
        assert!(deny.contains(&format!("read_file({})", r.join("todos/company.md").display())) && deny.contains(&"write_file(*)".into()));

        let a = build_chat_invocation(&chat_cfg("claude"), Path::new("/usr/bin/true"), &access, Some(Path::new("/tmp/m.json")), None, "hi", &[]).unwrap().args;
        let denied = values_after(&a, "--disallowedTools");
        for t in ["Read", "Edit", "Write"] { assert!(denied.contains(&rule(t, "todos/company.md").as_str()) && denied.contains(&rule(t, "inbox/company/**").as_str()), "{t}"); }
        // Nothing of the pool's own data is denied — only its legacy memory paths (its memory is the global layer).
        assert!(!denied.iter().any(|d| d.contains("personal") && !d.contains("memory/domains/personal") && !d.contains("memory/archive/personal")), "{denied:?}");
        assert!(denied.contains(&rule("Read", "memory/domains/personal.md").as_str()));
        let settings: Value = serde_json::from_str(values_after(&a, "--settings")[0]).unwrap();
        assert!(strs(&settings["permissions"]["deny"]).contains(&rule("Read", "state/**")));
    }

    #[test]
    fn turn_images_dir_is_readable_for_this_run_only() {
        let root = scoped_root();
        let r = root.path();
        let stage = tempfile::tempdir().unwrap();
        let (own, other) = (stage.path().join("s_own0001"), stage.path().join("s_other01"));
        for d in [&own, &other] { std::fs::create_dir_all(d).unwrap(); }
        let img = own.join("0123456789abcdef.png");
        std::fs::write(&img, b"\x89PNG\r\n\x1a\nfake").unwrap();
        // Documents share the staged dir (original + extracted text) but are never native blocks.
        std::fs::write(own.join("0123456789abcdef.pdf.extracted.txt"), "doc text").unwrap();
        let images = ChatImages { dir: Some(own.clone()), files: vec![ChatImageFile { path: img.clone(), mime: "image/png".into() }] };
        let has = |v: &[PathBuf], d: &Path| v.iter().any(|p| p == d);

        assert_eq!(chat_turn_access(r, "personal", &ChatImages::default()).unwrap().read_dirs, chat_access(r, "personal").unwrap().read_dirs);
        for domain in ["personal", "all"] {
            let access = chat_turn_access(r, domain, &images).unwrap();
            assert!(has(&access.read_dirs, &own) && !has(&access.read_dirs, &other), "{domain}");
            if let Some(sc) = &access.scope { assert!(has(&sc.allow_read, &own) && !has(&sc.allow_read, &other) && !has(&sc.deny_read, &own)); }
            for mode in [ChatPermissionMode::Review, ChatPermissionMode::FullAccess] {
                let doc = agy_chat_settings(&access, mode);
                let allow = strs(&doc["permissions"]["allow"]);
                if mode == ChatPermissionMode::Review {
                    assert!(allow.contains(&format!("read_file({})", own.display())) && !allow.iter().any(|a| a.contains("s_other01")), "{domain}");
                    let covers = |d: &String| d.strip_prefix("read_file(").and_then(|p| p.strip_suffix(')')).is_some_and(|p| img.starts_with(p));
                    assert!(!strs(&doc["permissions"]["deny"]).iter().any(covers), "{domain}: no deny rule covers the image");
                }
            }
            let mut agy_cfg = chat_cfg("agy");
            agy_cfg.chat_permission_mode = ChatPermissionMode::Review;
            let agy = build_chat_invocation(&agy_cfg, Path::new("/usr/bin/true"), &access, None, Some(Path::new("/tmp/a.json")), "看图\n[Attached image \"a.png\" is saved at: /x]", &images.files).unwrap();
            assert!(values_after(&agy.args, "--add-dir").contains(&own.to_string_lossy().as_ref()));
            let line: Value = serde_json::from_str(agy.stdin.as_deref().unwrap().trim()).unwrap();
            assert_eq!(line, json!({"event": "user", "message": {"content": "看图\n[Attached image \"a.png\" is saved at: /x]"}}), "agy stdin stays text-only");

            let claude = build_chat_invocation(&chat_cfg("claude"), Path::new("/usr/bin/true"), &access, Some(Path::new("/tmp/m.json")), None, "看图", &images.files).unwrap();
            assert!(values_after(&claude.args, "--add-dir").contains(&own.to_string_lossy().as_ref()));
            let denied = values_after(&claude.args, "--disallowedTools").join(" ") + &values_after(&claude.args, "--settings").join(" ");
            assert!(!denied.contains("s_own0001"), "{domain}: staged dir must not be caught by deny rules");
        }
    }

    #[test]
    fn claude_images_switch_to_stream_json_input() {
        let access = test_access();
        let bin = Path::new("/usr/bin/true");
        let plain = build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(Path::new("/tmp/m.json")), None, "hello", &[]).unwrap();
        // Always stream-json input (one user line) with replay acks, so a running turn can take steers.
        assert_eq!(values_after(&plain.args, "--input-format"), vec!["stream-json"]);
        assert!(plain.args.iter().any(|a| a == "--replay-user-messages"));
        assert_eq!(serde_json::from_str::<Value>(plain.stdin.as_deref().unwrap().trim()).unwrap(),
            json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "hello"}]}}));

        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.png"), dir.path().join("b.jpg"));
        std::fs::write(&a, [1u8, 2, 3]).unwrap();
        std::fs::write(&b, [4u8, 5, 6]).unwrap();
        let files = vec![ChatImageFile { path: a, mime: "image/png".into() }, ChatImageFile { path: b, mime: "image/jpeg".into() }];
        let inv = build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(Path::new("/tmp/m.json")), None, "这是什么", &files).unwrap();
        assert_eq!((values_after(&inv.args, "--input-format"), values_after(&inv.args, "--output-format")), (vec!["stream-json"], vec!["stream-json"]));
        let stdin = inv.stdin.unwrap();
        assert!(stdin.ends_with('\n') && stdin.trim().lines().count() == 1);
        assert_eq!(serde_json::from_str::<Value>(stdin.trim()).unwrap(), json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AQID"}},
            {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "BAUG"}},
            {"type": "text", "text": "这是什么"},
        ]}}));
        assert!(!inv.preview.contains("AQID"));
        let missing = vec![ChatImageFile { path: dir.path().join("gone.png"), mime: "image/png".into() }];
        assert!(build_chat_invocation(&chat_cfg("claude"), bin, &access, Some(Path::new("/tmp/m.json")), None, "x", &missing).is_err());
    }

    /// Real-CLI check of the chat image path (focused domain, Review mode, staged copy outside the repo):
    /// `ZENO_REAL_IMAGE=/abs/synthetic.png cargo test --release --lib real_cli_reads_staged_chat_image -- --ignored --nocapture`
    #[cfg(unix)]
    #[test]
    #[ignore = "runs the installed claude / agy CLIs against ZENO_REAL_IMAGE"]
    fn real_cli_reads_staged_chat_image() {
        use crate::chat_attachments as ca;
        let Ok(src) = std::env::var("ZENO_REAL_IMAGE") else { return };
        let root = scoped_root();
        let r = root.path();
        // The permission-prompt MCP server must exist (as in production) or claude aborts on its first tool call.
        std::fs::create_dir_all(r.join("backend/target/release")).unwrap();
        std::os::unix::fs::symlink(Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/zeno-mcp"), r.join("backend/target/release/zeno-mcp")).unwrap();
        let bytes = std::fs::read(&src).unwrap();
        let img = ca::IncomingImage { name: "synthetic.png".into(), mime: ca::sniff_mime(&bytes).unwrap(), bytes };
        let stored = ca::store(r, "s_realimg1", vec![img]).unwrap();
        let staged = ca::stage(&stored, "s_realimg1").unwrap().unwrap();
        let line = ca::prompt_line("synthetic.png", &staged.files[0].path);
        let native = ChatImages { dir: Some(staged.dir.clone()), files: vec![ChatImageFile { path: staged.files[0].path.clone(), mime: stored[0].meta.mime.clone() }] };
        let path_only = ChatImages { dir: Some(staged.dir.clone()), files: vec![] };
        let question = "What text and what colored shape are in the attached image? Answer in one short line.";
        let runs: [(&str, &str, &ChatImages, String); 3] = [
            ("claude", "haiku", &native, question.to_string()),
            ("claude", "haiku", &path_only, format!("{question}\n\n{line}")),
            ("agy", "", &path_only, format!("{question}\n\n{line}")),
        ];
        let wanted: Vec<String> = std::env::var("ZENO_REAL_PROVIDERS").unwrap_or_else(|_| "claude,agy".into()).split(',').map(str::to_string).collect();
        for (provider, model, images, prompt) in runs.iter().filter(|r| wanted.iter().any(|w| w == r.0)) {
            let cfg = BrainConfig { provider: (*provider).into(), model: (*model).into(), timeout_seconds: 240, chat_permission_mode: ChatPermissionMode::Review, ..Default::default() };
            let res = execute_chat(r, &cfg, prompt, images, "s_realimg1", "personal", &Default::default(), &Default::default()).unwrap();
            println!("[{provider} native_images={}] ok={} answer={}", !images.files.is_empty(), res.ok, res.full_text.trim());
            assert!(res.ok && res.full_text.to_uppercase().contains("ZEBRA"), "{provider}: {:?}", res.error);
        }
    }

    /// Real-CLI check of mid-turn steering: `cargo test --lib real_cli_absorbs_a_mid_turn_steer -- --ignored --nocapture`
    #[cfg(unix)]
    #[test]
    #[ignore = "runs the installed claude CLI"]
    fn real_cli_absorbs_a_mid_turn_steer() {
        let root = scoped_root();
        let r = root.path();
        std::fs::create_dir_all(r.join("backend/target/release")).unwrap();
        std::os::unix::fs::symlink(Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/zeno-mcp"), r.join("backend/target/release/zeno-mcp")).unwrap();
        let cfg = BrainConfig { provider: "claude".into(), model: "haiku".into(), timeout_seconds: 240, chat_permission_mode: ChatPermissionMode::FullAccess, ..Default::default() };
        let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
        let (id, mut seen, mut sent) = ("44444444-4444-4444-8444-444444444444", vec![], false);
        let res = execute_chat_streaming(r, &cfg, "Run the bash command `sleep 6; echo step-done` and then tell me its output in one line.", &Default::default(), "s_realsteer", "all", &Default::default(), None, Some(pipe.clone()), &mut |ev| {
            if !sent && matches!(ev, ChatStreamEvent::ToolStart { .. }) { sent = pipe.send(id, "Also: end your final answer with the word BANANA."); }
            seen.push(ev);
        }).unwrap();
        println!("ok={} acked={} answer={}", res.ok, seen.contains(&ChatStreamEvent::SteerAck(id.into())), res.full_text.trim());
        assert!(sent && res.ok && seen.contains(&ChatStreamEvent::SteerAck(id.into())) && pipe.undelivered().is_empty());
        assert!(res.full_text.contains("BANANA"), "{}", res.full_text);
    }

    #[test]
    fn redact_secret_patterns_keeps_whitespace() {
        assert_eq!(util::redact_secret_patterns("  token: abcdefgh123 \n"), "  token: <redacted> \n");
        assert_eq!(redact_secrets("  token: abcdefgh123 \n"), "token: <redacted>");
    }

    #[test]
    fn execute_chat_streaming_emits_deltas_before_exit() {
        let root = util::test_root();
        let lines = stream_fixture();
        let quote = |l: &str| format!("printf '%s\\n' '{}'\n", l.replace('\'', "'\\''"));
        let mut script = String::from("#!/bin/sh\ncat >/dev/null\n");
        for l in &lines[..4] { script.push_str(&quote(l)); }
        script.push_str("sleep 1\n");
        for l in &lines[4..] { script.push_str(&quote(l)); }
        let stub = write_exec_script(root.path(), "fake-claude-stream.sh", &script);
        let mut cfg = chat_cfg("claude");
        cfg.binary = stub.to_string_lossy().into();
        let mut seen = vec![];
        let res = execute_chat_streaming(root.path(), &cfg, "hi", &Default::default(), "s_stream1", "all", &Default::default(), None, None, &mut |ev| seen.push((Instant::now(), ev))).unwrap();
        let returned = Instant::now();
        assert!(res.ok && res.full_text == "最终回答" && res.usage.metered, "{:?}", res.error);
        let deltas: Vec<_> = seen.iter().filter_map(|(at, ev)| match ev { ChatStreamEvent::TextDelta(t) => Some((*at, t.as_str())), _ => None }).collect();
        assert_eq!(deltas.iter().map(|(_, t)| *t).collect::<Vec<_>>(), vec!["你好", "，世界"]);
        assert!(returned.duration_since(deltas[0].0) >= std::time::Duration::from_millis(800));

        let started = Instant::now();
        let saw_delta = std::sync::atomic::AtomicBool::new(false);
        let stop = || saw_delta.load(std::sync::atomic::Ordering::Relaxed);
        write_exec_script(root.path(), "fake-claude-stream.sh", &format!("#!/bin/sh\ncat >/dev/null\n{}sleep 30\n", quote(&lines[2])));
        let mut got = vec![];
        let res = execute_chat_streaming(root.path(), &cfg, "hi", &Default::default(), "s_stream2", "all", &Default::default(), Some(&stop), None, &mut |ev| {
            saw_delta.store(true, std::sync::atomic::Ordering::Relaxed);
            got.push(ev);
        }).unwrap();
        assert!(res.cancelled && !res.ok && got == vec![ChatStreamEvent::TextDelta("你好".into())]);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    /// Line shapes captured from claude 2.1.330 with `--input-format stream-json --replay-user-messages` (ids shortened).
    fn real_replay_line(uuid: &str, text: &str) -> String {
        json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}, "session_id": "d5ac4e72", "parent_tool_use_id": null, "uuid": uuid, "timestamp": "2026-12-10T12:13:41.056Z", "isReplay": true}).to_string()
    }
    fn real_result_line(text: &str, num_turns: u64, cost: f64, out_tokens: u64) -> String {
        json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": num_turns, "result": text, "total_cost_usd": cost, "session_id": "d5ac4e72", "user_message_uuids": ["22222222-2222-4222-8222-222222222222"], "queued_turn_count": 0, "usage": {"input_tokens": 2, "output_tokens": 309}, "modelUsage": {"claude-haiku-5-5": {"inputTokens": 1191, "outputTokens": out_tokens, "cacheReadInputTokens": 60300, "cacheCreationInputTokens": 21980, "costUSD": cost}}}).to_string()
    }

    #[test]
    fn claude_replay_acks_steers_and_results_accumulate() {
        let id = "22222222-2222-4222-8222-222222222222";
        assert_eq!(stream_line_event("claude", &real_replay_line(id, "Also end with the word BANANA.")), (vec![ChatStreamEvent::SteerAck(id.into())], false));
        let lifecycle = json!({"type": "command_lifecycle", "command_uuid": id, "state": "started", "uuid": "d8b81e92", "session_id": "d5ac4e72"}).to_string();
        assert!(stream_line_event("claude", &lifecycle).0.is_empty());
        let tool_result = json!({"type": "user", "message": {"role": "user", "content": [{"tool_use_id": "toolu_1", "type": "tool_result", "content": "step1-done", "is_error": false}]}, "parent_tool_use_id": null, "uuid": "f7d3"}).to_string();
        assert!(matches!(&stream_line_event("claude", &tool_result).0[..], [ChatStreamEvent::ToolDone { ok: true, .. }]));

        // A late steer is answered in a follow-up turn with its own `result`: both answers are kept, usage is the
        // last (cumulative) one.
        let stdout = [real_result_line("Every evening… leaving it burning for her.", 1, 0.0056, 2933), lifecycle.clone(), real_result_line("He climbed the stairs one final time. BANANA", 1, 0.0067, 3242), lifecycle].join("\n");
        let p = parse_output_full("claude", 0, &stdout, "");
        assert!(p.ok && p.full_text == "Every evening… leaving it burning for her.\n\nHe climbed the stairs one final time. BANANA", "{}", p.full_text);
        assert_eq!((p.num_turns, p.usage.output_tokens, p.usage.cost_usd), (Some(2), 3242, Some(0.0067)));
        assert_eq!(parse_output_full("claude", 0, &real_result_line("only", 3, 0.1, 5), "").num_turns, Some(3));
    }

    fn steer_stub(root: &Path, body: &str) -> BrainConfig {
        let stub = write_exec_script(root, "fake-claude-steer.sh", &format!("#!/bin/sh\nIFS= read -r prompt\n{body}"));
        BrainConfig { binary: stub.to_string_lossy().into(), ..chat_cfg("claude") }
    }
    fn sh_print(line: &str) -> String { format!("printf '%s\\n' '{}'\n", line.replace('\'', "'\\''")) }
    const SH_ACK: &str = "id=$(printf '%s' \"$steer\" | sed -n 's/.*\"uuid\":\"\\([^\"]*\\)\".*/\\1/p')\nprintf '{\"type\":\"user\",\"isReplay\":true,\"parent_tool_use_id\":null,\"uuid\":\"%s\",\"message\":{\"role\":\"user\",\"content\":[]}}\\n' \"$id\"\n";
    fn delta_line(text: &str) -> String { json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"text_delta","text":text}}}).to_string() }

    fn run_steered(root: &Path, cfg: &BrainConfig, pipe: &std::sync::Arc<ClaudeSteerPipe>, steer_on: &str) -> (CliRunResult, Vec<ChatStreamEvent>, Instant) {
        let (mut seen, started) = (vec![], Instant::now());
        let res = execute_chat_streaming(root, cfg, "hi", &Default::default(), "s_steer1", "all", &Default::default(), None, Some(pipe.clone()), &mut |ev| {
            if ev == ChatStreamEvent::TextDelta(steer_on.into()) { assert!(pipe.send("11111111-1111-4111-8111-111111111111", "补充：最后加 BANANA")); }
            seen.push(ev);
        }).unwrap();
        (res, seen, started)
    }

    #[test]
    fn claude_steer_pipe_mid_turn_late_turn_and_idle_close() {
        let root = util::test_root();
        let r = root.path();
        let ack = ChatStreamEvent::SteerAck("11111111-1111-4111-8111-111111111111".into());
        // Mid-turn: the steer is consumed (replayed) inside the running turn; stdin closes on its `result`.
        let cfg = steer_stub(r, &format!("{}IFS= read -r steer\n{SH_ACK}{}{}IFS= read -r eof && exit 3\nexit 0\n",
            sh_print(&delta_line("A")), sh_print(&delta_line("B")), sh_print(&real_result_line("AB", 2, 0.01, 9))));
        let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
        let (res, seen, started) = run_steered(r, &cfg, &pipe, "A");
        assert!(res.ok && res.full_text == "AB" && res.exit_code == 0, "{:?} {}", res.error, res.exit_code);
        assert_eq!(seen, vec![ChatStreamEvent::TextDelta("A".into()), ack.clone(), ChatStreamEvent::TextDelta("B".into())]);
        assert!(pipe.undelivered().is_empty() && started.elapsed() < Duration::from_secs(5));
        assert!(pipe.is_closed() && !pipe.send("33333333-3333-4333-8333-333333333333", "too late"), "no write after the close");

        // Late: written before the first `result` but consumed after it → a second turn and `result`; both texts kept.
        let cfg = steer_stub(r, &format!("{}sleep 1\n{}while IFS= read -r steer; do\n{SH_ACK}{}{}done\nexit 0\n",
            sh_print(&delta_line("A")), sh_print(&real_result_line("A", 1, 0.01, 5)), sh_print(&delta_line("B")), sh_print(&real_result_line("B", 1, 0.02, 9))));
        let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
        let (res, seen, _) = run_steered(r, &cfg, &pipe, "A");
        assert!(res.ok && res.full_text == "A\n\nB", "{:?} {}", res.error, res.full_text);
        assert!(seen.contains(&ack) && pipe.undelivered().is_empty() && res.usage.output_tokens == 9);

        // Never acknowledged (e.g. an old CLI without replay): the idle grace closes stdin, the steer counts as undelivered.
        let cfg = steer_stub(r, &format!("{}sleep 0.3\n{}while IFS= read -r steer; do :; done\nexit 0\n", sh_print(&delta_line("A")), sh_print(&real_result_line("A", 1, 0.01, 5))));
        let pipe = std::sync::Arc::new(ClaudeSteerPipe::default());
        let (res, seen, started) = run_steered(r, &cfg, &pipe, "A");
        let took = started.elapsed();
        assert!(res.ok && !seen.contains(&ack) && pipe.undelivered() == vec!["11111111-1111-4111-8111-111111111111".to_string()]);
        assert!(took >= STEER_IDLE_CLOSE && took < STEER_IDLE_CLOSE + Duration::from_secs(4), "{took:?}");
    }

    #[test]
    fn execute_chat_streaming_without_result_line_is_an_error() {
        let root = util::test_root();
        let lines = stream_fixture();
        let quote = |l: &str| format!("printf '%s\\n' '{}'\n", l.replace('\'', "'\\''"));
        let mut cfg = chat_cfg("claude");
        let mut run = |script: String| {
            let stub = write_exec_script(root.path(), "fake-claude-noresult.sh", &script);
            cfg.binary = stub.to_string_lossy().into();
            execute_chat_streaming(root.path(), &cfg, "hi", &Default::default(), "s_nores", "all", &Default::default(), None, None, &mut |_| {}).unwrap()
        };
        let mut script = format!("#!/bin/sh\ncat >/dev/null\n{}", lines[..4].iter().map(|l| quote(l)).collect::<String>());
        let res = run(script.clone());
        assert!(!res.ok && !res.cancelled && res.exit_code == 0 && res.full_text.is_empty() && res.error.unwrap().contains("未返回最终结果"));

        script.push_str("printf '%s' '{\"type\":\"result\",\"is_error\":false,\"result\":\"'\nhead -c 1100000 /dev/zero | tr '\\0' x\nprintf '\"}\\n'\n");
        let res = run(script);
        assert!(!res.ok && !res.cancelled && res.error.unwrap().contains("未返回最终结果"));

        let res = run(format!("#!/bin/sh\ncat >/dev/null\n{}", lines.iter().map(|l| quote(l)).collect::<String>()));
        assert!(res.ok && res.full_text == "最终回答", "{:?}", res.error);
        let res = run(format!("#!/bin/sh\ncat >/dev/null\n{}", quote(r#"{"is_error":false,"result":"ok"}"#)));
        assert!(res.ok && res.full_text == "ok", "{:?}", res.error);
    }

    #[test]
    fn stream_line_event_parses_agy_deltas_and_tools() {
        let mut d = StreamLineDecoder::default();
        assert_eq!(d.decode("agy", &json!({"event":"init","init":{"model":"gemini-4-hydrogen"}}).to_string()), (vec![], true));
        let su = |d: &mut StreamLineDecoder, v: Value| d.decode("agy", &json!({"event":"step_update","step_update":v}).to_string());
        assert_eq!(su(&mut d, json!({"step_index":0,"state":"ACTIVE","step_type":"thinking","thought_delta":"分析请求意图"})),
            (vec![ChatStreamEvent::ThinkingDelta("分析请求意图".into())], false));
        assert_eq!(su(&mut d, json!({"step_index":0,"state":"DONE","step_type":"thinking"})),
            (vec![ChatStreamEvent::BlockEnd], false));
        assert_eq!(su(&mut d, json!({"step_index":1,"state":"DONE","step_type":"agent_response"})), (vec![ChatStreamEvent::BlockEnd], false));
        assert_eq!(su(&mut d, json!({"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"/tmp/a.txt","api_key":"secret123"}}})),
            (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "agy-step-2".into(), name: "read_file".into(), arguments: json!({"Path":"/tmp/a.txt","api_key":"<redacted>"}) }], false));
        assert_eq!(su(&mut d, json!({"step_index":2,"state":"DONE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"/tmp/a.txt"},"output":"token: sk-abcdefghijklmnopqrstu"}})),
            (vec![ChatStreamEvent::ToolDone { id: "agy-step-2".into(), name: "read_file".into(), ok: true, summary: "token: <redacted>".into(), arguments: json!({"Path":"/tmp/a.txt"}) }], false));
        assert_eq!(su(&mut d, json!({"step_index":3,"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","error":{"message":"permission denied"}}})),
            (vec![ChatStreamEvent::ToolDone { id: "agy-step-3".into(), name: "run_command".into(), ok: false, summary: "permission denied".into(), arguments: json!({}) }], false));
        assert_eq!(su(&mut d, json!({"step_index":4,"state":"ACTIVE","step_type":"tool","subagent_info":{"subagents":[{"type_name":"research","role":"Codebase Researcher"}]}})),
            (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "agy-step-4".into(), name: "invoke_subagent".into(), arguments: json!({"role":"Codebase Researcher","type":"research"}) }], false));
        assert_eq!(su(&mut d, json!({"step_index":5,"state":"ACTIVE","step_type":"agent_response","text_delta":"第一段"})), (vec![ChatStreamEvent::TextDelta("第一段".into())], false));
        assert_eq!(su(&mut d, json!({"step_index":5,"state":"DONE","step_type":"agent_response","text_delta":"\n"})), (vec![ChatStreamEvent::TextDelta("\n".into()), ChatStreamEvent::BlockEnd], false));
        assert_eq!(su(&mut d, json!({"step_index":6,"state":"ACTIVE","step_type":"agent_response","text_delta":"第二段"})), (vec![ChatStreamEvent::MessageBreak, ChatStreamEvent::TextDelta("第二段".into())], false));
        assert_eq!(su(&mut d, json!({"step_index":7,"state":"ACTIVE","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"name":"call_mcp_tool","parameters":{"ServerName":"zeno","ToolName":"zeno_configure_source","Arguments":"{\"domain\":\"work\",\"kind\":\"gitlab\"}"}}})),
            (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "agy-step-7".into(), name: "mcp__zeno__zeno_configure_source".into(), arguments: json!({"domain":"work","kind":"gitlab"}) }], false));
        assert_eq!(d.decode("agy", &json!({"event":"result","result":{"status":"SUCCESS","response":"ok"}}).to_string()), (vec![], true));
    }

    #[test]
    fn stream_line_event_parses_claude_tool_lifecycle() {
        let mut d = StreamLineDecoder::default();
        assert_eq!(d.decode("claude", &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"先查配置项"}}}).to_string()),
            (vec![ChatStreamEvent::ThinkingDelta("先查配置项".into())], false));
        assert_eq!(d.decode("claude", &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_abc","name":"Bash","input":{}}}}).to_string()),
            (vec![ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id: "toolu_abc".into(), name: "Bash".into(), arguments: json!({}) }], false));
        assert_eq!(d.decode("claude", &json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_abc","name":"Bash","input":{"command":"echo hi","token":"secret"}}]}}).to_string()),
            (vec![ChatStreamEvent::ToolStart { id: "toolu_abc".into(), name: "Bash".into(), arguments: json!({"command":"echo hi","token":"<redacted>"}) }], false));
        assert_eq!(d.decode("claude", &json!({"type":"user","parent_tool_use_id":null,"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_abc","content":[{"type":"text","text":"hello world"}]},{"type":"tool_result","tool_use_id":"toolu_err","is_error":true,"content":"boom"}]}}).to_string()),
            (vec![
                ChatStreamEvent::ToolDone { id: "toolu_abc".into(), name: String::new(), ok: true, summary: "hello world".into(), arguments: Value::Null },
                ChatStreamEvent::ToolDone { id: "toolu_err".into(), name: String::new(), ok: false, summary: "boom".into(), arguments: Value::Null },
            ], false));
        assert_eq!(d.decode("claude", &json!({"type":"assistant","parent_tool_use_id":"toolu_parent","message":{"content":[{"type":"tool_use","id":"toolu_sub","name":"Read","input":{"file_path":"/a"}}]}}).to_string()), (vec![], false));
    }

    #[test]
    fn parse_output_full_flags_agy_empty_response_with_denied_actions() {
        let stdout = r#"{"event":"init","conversation_id":"c-1","init":{"model":"gemini-4-neon"}}
{"event":"result","result":{"conversation_id":"c-1","status":"SUCCESS","response":"","denied_actions":[{"action":"read_file","display_name":"ReadFile"}]}}"#;
        let parsed = parse_output_full("agy", 0, stdout, "");
        assert!(!parsed.ok);
        assert_eq!(parsed.error_code.as_deref(), Some("permission_denied"));
        let err = parsed.error.unwrap_or_default();
        assert!(err.contains("Antigravity 未生成回复") && err.contains("ReadFile (read_file)"), "{err}");
    }

    #[test]
    fn chat_turn_access_with_extra_grants_unregistered_repo_and_respects_fences() {
        let root = crate::testkit::root_with_domains(json!([
            {"id": "work", "label": "Work", "work": true, "isolation": "strict", "inbox_dir": "inbox/work", "brief_tag": "Work"},
            {"id": "personal", "label": "Personal", "is_default": true, "inbox_dir": "inbox/personal", "brief_tag": "Personal"}
        ]));
        let r = root.path();
        let other_repo = tempfile::tempdir().unwrap();
        let unregistered = tempfile::tempdir().unwrap();
        let in_root = r.join("state/secret_dir");
        std::fs::create_dir_all(&in_root).unwrap();
        crate::testkit::write_repos(r, serde_json::json!([{"workspace": "work", "name": "secret-work", "path": other_repo.path().to_string_lossy()}]));

        let access = chat_turn_access_with_extra(
            r, "personal", &ChatImages::default(),
            &[unregistered.path().to_path_buf(), other_repo.path().to_path_buf(), in_root.clone()],
        ).unwrap();
        let unreg_canon = std::fs::canonicalize(unregistered.path()).unwrap();
        let other_canon = std::fs::canonicalize(other_repo.path()).unwrap();
        let in_root_canon = std::fs::canonicalize(&in_root).unwrap();
        assert!(access.read_dirs.contains(&unreg_canon), "{:?}", access.read_dirs);
        assert!(!access.read_dirs.contains(&other_canon), "must not add other domain's denied repo");
        assert!(!access.read_dirs.contains(&in_root_canon), "must not add paths inside Zeno root");
        let sc = access.scope.as_ref().unwrap();
        assert!(sc.allow_read.contains(&unreg_canon));
        assert!(!sc.allow_read.contains(&other_canon));
        assert!(!sc.allow_read.contains(&in_root_canon));
    }
}
