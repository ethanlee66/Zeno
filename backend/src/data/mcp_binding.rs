//! What ties a `zeno-mcp` process to the run or chat it serves: the run-scoped binding of a background triage domain, who
//! calls ([`McpActor`]), the environment both sides agree on and the names of the tools.
use crate::base::{platform, runtime, util::{self, Result}};
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}};

pub const MAX_BINDING_TTL_SECS: i64 = 2 * 3600;
/// Per-run token in the patrol CLI's environment. Every agy process (patrol and chat) shares the workspace MCP config and
/// thus the binding file; agy passes its environment to the MCP servers it spawns, so a `zeno-mcp` applies the file
/// only when its `env_token` equals the file's run token.
pub const ENV_RUN_TOKEN: &str = "ZENO_RUN_TOKEN";
pub const ENV_BIND_DOMAIN: &str = "ZENO_BIND_DOMAIN";
pub const ENV_BIND_PERMISSION_MODE: &str = "ZENO_BIND_PERMISSION_MODE";
pub const ENV_BIND_SESSION_ID: &str = "ZENO_BIND_SESSION_ID";
pub const ENV_BIND_PROPOSAL_ID: &str = "ZENO_BIND_PROPOSAL_ID";
/// Permission mode tying a single-domain Todo ADE runner's MCP server to its todo domain.
pub const PERM_TODO_ADE: &str = "todo_ade";
/// Permission mode of every background triage run.
pub const PERM_TRIAGE: &str = "triage_safe";

#[derive(Clone, Debug, Default)]
pub struct McpBinding {
    pub domain: Option<String>,
    pub permission_mode: Option<String>,
    pub binding_file: Option<PathBuf>,
    pub env_token: Option<String>,
    pub session_id: Option<String>,
    pub proposal_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundRun { pub domain: String, pub permission_mode: String, pub run_token: Option<String>, pub triage_event: Option<String> }

#[derive(Serialize, Deserialize)]
struct BindingDoc {
    domain: String,
    #[serde(default)]
    permission_mode: Option<String>,
    pid: i64,
    created_epoch: i64,
    expires_epoch: i64,
    run_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    triage_event: Option<String>,
}

fn pid_alive(pid: i64) -> bool {
    if pid <= 0 || pid > u32::MAX as i64 { return false; }
    platform::pid_alive(pid as u32)
}

/// Validates and parses a binding file; `None` for missing, forged-looking, stale or dead bindings.
pub fn read_binding_file(path: &Path) -> Option<BoundRun> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !platform::binding_file_safe(&meta) {
        return None;
    }
    let doc: BindingDoc = serde_json::from_value(util::read_json(path)).ok()?;
    let now = chrono::Utc::now().timestamp();
    if doc.expires_epoch <= now || doc.expires_epoch <= doc.created_epoch || doc.expires_epoch - doc.created_epoch > MAX_BINDING_TTL_SECS || !pid_alive(doc.pid) {
        return None;
    }
    let (token, domain) = (doc.run_token.trim().to_string(), doc.domain.trim().to_string());
    if token.len() < 32 || domain.is_empty() { return None; }
    Some(BoundRun { domain, permission_mode: doc.permission_mode.unwrap_or_default(), run_token: Some(token), triage_event: doc.triage_event.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) })
}

impl McpBinding {
    pub fn explicit(domain: &str, permission_mode: &str) -> Self {
        let trim = |s: &str| Some(s.trim().to_string()).filter(|v| !v.is_empty());
        Self { domain: trim(domain), permission_mode: trim(permission_mode), ..Default::default() }
    }
    pub fn with_session(mut self, session_id: Option<&str>, proposal_id: Option<&str>) -> Self {
        let trim = |s: Option<&str>| s.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        self.session_id = trim(session_id);
        self.proposal_id = trim(proposal_id);
        self
    }
    pub fn resolve(&self) -> Option<BoundRun> {
        if let Some(d) = self.domain.as_deref().filter(|d| !d.trim().is_empty()) {
            return Some(BoundRun { domain: d.trim().into(), permission_mode: self.permission_mode.clone().unwrap_or_default(), run_token: None, triage_event: None });
        }
        let bound = read_binding_file(self.binding_file.as_ref()?)?;
        let env = self.env_token()?;
        (bound.run_token.as_deref() == Some(env)).then_some(bound)
    }
    pub fn is_todo_ade(&self) -> bool {
        self.resolve().is_some_and(|b| b.domain != "all" && b.permission_mode == PERM_TODO_ADE)
    }
    fn env_token(&self) -> Option<&str> { self.env_token.as_deref().map(str::trim).filter(|t| !t.is_empty()) }
    /// Fail-closed check for every tool / resource call: a process started with a run token belongs to a background
    /// run, so a missing, mismatched, expired or dead binding refuses everything instead of falling back to unbound
    /// (chat) behaviour. Explicit bindings and processes without the token (chat) pass.
    pub fn check(&self) -> std::result::Result<(), String> {
        if self.domain.as_deref().is_some_and(|d| !d.trim().is_empty()) || self.env_token().is_none() || self.resolve().is_some() { return Ok(()); }
        Err(format!("本进程带有后台运行令牌（{ENV_RUN_TOKEN}），但找不到有效且匹配的运行绑定（缺失 / 不匹配 / 已过期 / 进程已退出），已拒绝所有工具调用"))
    }
}

/// Per-user Zeno state dir outside the data root (`ZENO_STATE_DIR` overrides).
pub(crate) fn state_dir() -> PathBuf {
    platform::default_state_dir()
}

pub fn run_binding_path(root: &Path) -> PathBuf {
    let root = util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    state_dir().join("run").join(format!("mcp_run_binding-{}.json", util::sha256(root.to_string_lossy().as_bytes(), 12)))
}

pub fn new_run_token() -> Result<String> {
    let mut buf = [0u8; 16];
    platform::random_bytes(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn write_binding_file(path: &Path, domain: &str, permission_mode: &str, ttl_secs: u64, run_token: &str, triage_event: Option<&str>) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    let ttl = (ttl_secs.max(60) as i64).min(MAX_BINDING_TTL_SECS);
    let doc = BindingDoc {
        domain: domain.into(), permission_mode: Some(permission_mode.into()), pid: std::process::id() as i64,
        created_epoch: now, expires_epoch: now + ttl, run_token: run_token.into(),
        triage_event: triage_event.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
    };
    let bytes = serde_json::to_vec(&doc).map_err(|e| e.to_string())?;
    util::write_private(path, &bytes)
}

pub struct BindingGuard(PathBuf);
impl Drop for BindingGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        runtime::unregister_cleanup_file(&self.0);
    }
}

pub fn write_run_binding(root: &Path, domain: &str, permission_mode: &str, ttl_secs: u64, run_token: &str, triage_event: Option<&str>) -> Result<BindingGuard> {
    let path = run_binding_path(root);
    runtime::register_cleanup_file(&path);
    if let Err(e) = write_binding_file(&path, domain, permission_mode, ttl_secs, run_token, triage_event) {
        runtime::unregister_cleanup_file(&path);
        return Err(e);
    }
    Ok(BindingGuard(path))
}

pub fn clear_stale_run_binding(root: &Path) {
    let path = run_binding_path(root);
    if path.exists() && read_binding_file(&path).is_none() { let _ = fs::remove_file(path); }
}

pub fn explicit_args(domain: &str, permission_mode: &str) -> Vec<String> {
    vec!["--bind-domain".into(), domain.into(), "--bind-permission-mode".into(), permission_mode.into()]
}

/// `chat_env`: the server inherited `ENV_MCP_ACTOR=chat` (agy chat, which shares the workspace MCP config and so cannot
/// pass `--actor chat`). It only drives the chat tool subset; `is_chat` (audit, permission prompts) stays `--actor` only.
#[derive(Clone, Debug, Default)]
pub struct McpActor {
    pub actor: String, pub session: String, pub run_nonce: String, pub permission_url: String, pub triage_event: String, pub chat_env: bool,
    /// The chat turn's dispatch channel (`crate::data::chat_turns`): registry nonce and the server's endpoint.
    pub dispatch_nonce: String, pub dispatch_url: String,
    /// Started by a shared agent process ([`ENV_UNBOUND`]): the server does not know whose turn a call belongs to.
    pub unbound: bool,
}

impl McpActor {
    pub fn is_chat(&self) -> bool { self.actor == "chat" }
    /// Any Ask Zeno chat run (claude `--actor chat` or agy via the inherited env).
    pub fn is_chat_run(&self) -> bool { self.is_chat() || self.chat_env }
    /// This chat run may use `zeno_dispatch`, `zeno_crew` and `zeno_schedule`.
    pub fn can_dispatch(&self) -> bool { self.is_chat_run() && !self.dispatch_nonce.trim().is_empty() && !self.dispatch_url.trim().is_empty() }
}

/// Exported (value `chat`) to an agy chat run only; its MCP server inherits it. Background runs strip it.
pub const ENV_MCP_ACTOR: &str = "ZENO_MCP_ACTOR";

/// Ask Zeno session id exported to an agy chat run (its MCP server inherits it; read by `zeno-mcp --chat-session`).
pub const ENV_CHAT_SESSION: &str = "ZENO_CHAT_SESSION";

/// `1` in the environment of a shared agent process (`agy acp`): the Zeno server it starts by itself from the workspace
/// config serves all its conversations, so it refuses every call. The server of a conversation gets `0`.
pub const ENV_UNBOUND: &str = "ZENO_MCP_UNBOUND";

pub const TOOL_NAMES: &[&str] = &[
    "zeno_status", "zeno_sync", "zeno_list_domains", "zeno_get_inbox",
    "zeno_search_wechat", "zeno_get_message_context", "zeno_fetch_message_attachments", "zeno_get_todos", "zeno_add_todo", "zeno_complete_todo",
    "zeno_update_todo", "zeno_attach_artifact",
    "zeno_propose_memory", "zeno_propose_skill", "zeno_get_memory",
    "zeno_search_history", "zeno_search_notes", "zeno_read_note", "zeno_save_note",
    "zeno_calendar_events", "zeno_draft_reply", "zeno_save_todo_draft", "zeno_prepare_worktree",
    "zeno_get_decisions", "permission_prompt", "zeno_dispatch", "zeno_crew", "zeno_schedule", "zeno_work_overview", "zeno_read_session", "zeno_show_html",
    "zeno_get_setup", "zeno_configure_domains", "zeno_configure_source", "zeno_test_source",
];

pub const ENV_NONCE: &str = "ZENO_CHAT_DISPATCH_NONCE";

pub const ENV_URL: &str = "ZENO_CHAT_DISPATCH_URL";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_file_and_security_rejections() {
        assert!(McpBinding::default().resolve().is_none());
        let b = McpBinding::explicit("side", "triage_safe").resolve().unwrap();
        assert_eq!((b.domain.as_str(), b.permission_mode.as_str(), b.run_token), ("side", "triage_safe", None));

        let tmp = util::test_root();
        let path = tmp.path().join("run/binding.json");
        let token = new_run_token().unwrap();
        assert_eq!(token.len(), 32);
        let with_env = |tok: Option<&str>| McpBinding { binding_file: Some(path.clone()), env_token: tok.map(str::to_string), ..Default::default() };
        let binding = with_env(Some(&token));
        assert!(binding.resolve().is_none());
        write_binding_file(&path, "side", "triage_safe", 600, &token, Some("evt_123")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Only the process carrying this run's token is bound; other users of the shared file (agy chat) stay unbound.
        for other in [None, Some(""), Some("0".repeat(32).as_str())] { assert!(with_env(other).resolve().is_none(), "{other:?}"); }
        let mut explicit = McpBinding::explicit("side", "triage_safe");
        explicit.binding_file = Some(path.clone());
        assert_eq!(explicit.resolve().unwrap().domain, "side", "explicit args do not need the env token");
        let got = binding.resolve().unwrap();
        assert_eq!((got.domain.as_str(), got.run_token.as_deref(), got.triage_event.as_deref()), ("side", Some(token.as_str()), Some("evt_123")));
        assert!(!run_binding_path(tmp.path()).starts_with(tmp.path()));

        let write_raw = |p: &Path, doc: &serde_json::Value, mode: u32| {
            fs::write(p, doc.to_string()).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
            }
            #[cfg(not(unix))]
            let _ = mode;
        };
        let now = chrono::Utc::now().timestamp();
        let good = json!({"domain":"side","permission_mode":"triage_safe","pid":std::process::id(),"created_epoch":now,"expires_epoch":now+600,"run_token":"a".repeat(32)});
        let mut no_tok = good.clone(); no_tok.as_object_mut().unwrap().remove("run_token");
        let mut expired = good.clone(); expired["expires_epoch"] = json!(now - 1);
        let mut overlong = good.clone(); overlong["created_epoch"] = json!(now - 10); overlong["expires_epoch"] = json!(now + MAX_BINDING_TTL_SECS);
        let binding = with_env(Some(&"a".repeat(32)));
        write_raw(&path, &good, 0o600);
        assert!(binding.resolve().is_some());
        for (doc, mode) in [(&no_tok, 0o600), (&expired, 0o600), (&overlong, 0o600)] {
            write_raw(&path, doc, mode);
            assert!(binding.resolve().is_none());
        }
        #[cfg(unix)]
        {
            let mut child = std::process::Command::new("true").spawn().unwrap();
            let dead = child.id();
            child.wait().unwrap();
            let mut stale = good.clone(); stale["pid"] = json!(dead);
            for (doc, mode) in [(&good, 0o666), (&stale, 0o600)] {
                write_raw(&path, doc, mode);
                assert!(binding.resolve().is_none());
            }
            fs::remove_file(&path).unwrap();
            let real = tmp.path().join("real.json");
            write_raw(&real, &good, 0o600);
            std::os::unix::fs::symlink(&real, &path).unwrap();
            assert!(binding.resolve().is_none());
        }
    }
}
