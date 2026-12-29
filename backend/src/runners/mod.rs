//! Pluggable task & coding session runners (`docs/design/coding-runners.md`).
//! Decouples approval cards, task sessions, coding-loop verification, and worktree reclaim from any
//! single coding agent. Built-in adapters (`codex`, `opencode`, `agy`) share Zeno's managed worktree
//! and background worker host; `external` adapters speak the `zeno-runner-v1` JSON CLI protocol.
pub mod agy;
pub mod agy_acp;
pub mod claude;
pub mod claude_pool;
pub mod codex;
pub mod codex_app;
pub mod events;
pub mod external;
pub mod fast;
pub mod managed_cli;
pub mod model_cache;
pub mod opencode;
pub mod package;
pub mod questions;
pub mod registry;
pub mod resident;
pub(crate) mod rewind;
pub mod transport_retry;
pub mod worktree_mgr;

#[cfg(test)]
mod tests;

use crate::{
    http::Http,
    brain::providers,
    events::redact,
    runtime,
    util::{Result, first_str, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Host-agent environment variables stripped before launching an unbound task runner child process.
pub const RUNNER_STRIP_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_*",
    "ZENO_MCP_ACTOR",
];

/// Strip list when the session intentionally exports `ZENO_BIND_DOMAIN` and `ZENO_BIND_PERMISSION_MODE` in `extra_env`
/// (`runtime::run_controlled` runs `strip_env` after `extra_env`, so `"ZENO_BIND_*"` would delete them).
pub const RUNNER_BOUND_STRIP_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_RUN_TOKEN",
    "ZENO_BIND_TRIAGE_EVENT",
    "ZENO_BIND_SESSION_ID",
    "ZENO_BIND_PROPOSAL_ID",
    "ZENO_MCP_ACTOR",
];

pub const RUNNER_SESSION_STRIP_NO_PROPOSAL: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_RUN_TOKEN",
    "ZENO_BIND_TRIAGE_EVENT",
    "ZENO_BIND_PROPOSAL_ID",
    "ZENO_MCP_ACTOR",
];

pub const RUNNER_SESSION_STRIP_WITH_PROPOSAL: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_RUN_TOKEN",
    "ZENO_BIND_TRIAGE_EVENT",
    "ZENO_MCP_ACTOR",
];

pub const RUNNER_CHAT_STRIP_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "CLAUDECODE",
    "GEMINI_HOME",
    "CODEX_THREAD_ID",
    "CLAUDE_CODE_*",
    "ANTIGRAVITY_*",
    "AGY_*",
    "CODEX_SANDBOX*",
    "ZENO_BIND_RUN_TOKEN",
    "ZENO_BIND_TRIAGE_EVENT",
    "ZENO_BIND_DOMAIN",
    "ZENO_BIND_PERMISSION_MODE",
    "ZENO_BIND_PROPOSAL_ID",
];

#[derive(Clone, Debug)]
pub(crate) struct BoundMcpSpec {
    pub domain: String,
    pub command: String,
    pub args: Vec<String>,
}

impl BoundMcpSpec {
    pub fn mcp_servers_json(&self) -> Value {
        json!({
            "mcpServers": {
                "zeno": {
                    "command": self.command,
                    "args": self.args,
                }
            }
        })
    }
}

pub(crate) fn bound_mcp_spec_for_session(
    root: &Path,
    raw_domain: Option<&str>,
    session_id: Option<&str>,
    proposal_id: Option<&str>,
) -> Option<BoundMcpSpec> {
    let dom = trim_opt(raw_domain).filter(|d| !d.eq_ignore_ascii_case("all"))?;
    let command = providers::mcp_binary_path().to_string_lossy().into_owned();
    let root_str = root.to_string_lossy().into_owned();
    let mut args = vec![
        "--root".into(),
        root_str,
        "--bind-domain".into(),
        dom.to_string(),
        "--bind-permission-mode".into(),
        crate::mcp::binding::PERM_TODO_ADE.into(),
    ];
    if let Some(sid) = trim_opt(session_id) {
        args.extend(["--bind-session-id".into(), sid.to_string()]);
    }
    if let Some(pid) = trim_opt(proposal_id) {
        args.extend(["--bind-proposal-id".into(), pid.to_string()]);
    }
    Some(BoundMcpSpec { domain: dom.to_string(), command, args })
}

pub(crate) fn bound_mcp_spec_for_meta(
    root: &Path,
    meta: &managed_cli::ManagedSessionMeta,
) -> Option<BoundMcpSpec> {
    if meta.is_chat() && let Some(chat_sid) = meta.resolved_chat_session_id() {
        let command = providers::mcp_binary_path().to_string_lossy().into_owned();
        let mut args = vec![
            "--root".into(),
            root.to_string_lossy().into_owned(),
            "--actor".into(),
            "chat".into(),
            "--chat-session".into(),
            chat_sid.to_string(),
            "--bind-session-id".into(),
            meta.session_id.clone(),
        ];
        if let Some(pid) = trim_opt(meta.proposal_id.as_deref()) {
            args.extend(["--bind-proposal-id".into(), pid.to_string()]);
        }
        return Some(BoundMcpSpec {
            domain: trim_opt(meta.domain.as_deref()).unwrap_or("all").to_string(),
            command,
            args,
        });
    }
    bound_mcp_spec_for_session(
        root,
        meta.domain.as_deref(),
        Some(&meta.session_id),
        meta.proposal_id.as_deref(),
    )
}

pub(crate) fn session_env_and_strip_for(
    root: &Path,
    raw_domain: Option<&str>,
    session_id: Option<&str>,
    proposal_id: Option<&str>,
) -> (BTreeMap<String, String>, &'static [&'static str]) {
    let mut env = BTreeMap::new();
    if let Some(spec) = bound_mcp_spec_for_session(root, raw_domain, session_id, proposal_id) {
        env.insert("ZENO_ROOT".into(), root.to_string_lossy().into_owned());
        env.insert(crate::mcp::binding::ENV_BIND_DOMAIN.into(), spec.domain);
        env.insert(crate::mcp::binding::ENV_BIND_PERMISSION_MODE.into(), crate::mcp::binding::PERM_TODO_ADE.into());
        if let Some(sid) = trim_opt(session_id) {
            env.insert(crate::mcp::binding::ENV_BIND_SESSION_ID.into(), sid.to_string());
            if let Some(pid) = trim_opt(proposal_id) {
                env.insert(crate::mcp::binding::ENV_BIND_PROPOSAL_ID.into(), pid.to_string());
                return (env, RUNNER_SESSION_STRIP_WITH_PROPOSAL);
            }
            return (env, RUNNER_SESSION_STRIP_NO_PROPOSAL);
        }
        (env, RUNNER_BOUND_STRIP_ENV)
    } else {
        (env, RUNNER_STRIP_ENV)
    }
}

pub(crate) fn session_env_and_strip_for_meta(
    root: &Path,
    meta: &managed_cli::ManagedSessionMeta,
) -> (BTreeMap<String, String>, &'static [&'static str]) {
    if meta.is_chat() && let Some(chat_sid) = meta.resolved_chat_session_id() {
        let mut env = BTreeMap::new();
        env.insert("ZENO_ROOT".into(), root.to_string_lossy().into_owned());
        env.insert(crate::mcp::ENV_MCP_ACTOR.into(), "chat".into());
        if crate::util::valid_store_id(chat_sid) {
            env.insert(crate::mcp::ENV_CHAT_SESSION.into(), chat_sid.to_string());
        }
        env.insert(crate::mcp::binding::ENV_BIND_SESSION_ID.into(), meta.session_id.clone());
        return (env, RUNNER_CHAT_STRIP_ENV);
    }
    let (mut env, strip) = session_env_and_strip_for(
        root,
        meta.domain.as_deref(),
        Some(&meta.session_id),
        meta.proposal_id.as_deref(),
    );
    if !meta.is_chat() && !meta.release_ok {
        let mut repos: Vec<PathBuf> = [Some(&meta.workspace_path), meta.repo_path.as_ref()].into_iter().flatten().map(PathBuf::from).collect();
        repos.extend(meta.domain.as_deref().and_then(|d| crate::projects::list_for_domain(root, d).ok()).into_iter().flatten()
            .filter(|r| r.exists && r.is_git).map(|r| PathBuf::from(r.path)));
        env.extend(crate::next_input::push_lock_env(root, &repos));
    }
    (env, strip)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ScopedRepoMounts {
    /// Existing git repos in the session's domain mounted read-only on their working tree.
    pub readonly_repos: Vec<PathBuf>,
    /// `.git` / `commondir` directories of `readonly_repos` so worktrees checked out into `worktree_slot` can commit.
    pub readonly_repo_git_dirs: Vec<PathBuf>,
    /// Repos configured with `edit_mode: direct` (or non-git local folders) mounted read-write.
    pub direct_write_repos: Vec<PathBuf>,
    /// Pre-authorized `<worktree_root>/<session_id>` directory where `zeno_prepare_worktree` creates branches live.
    pub worktree_slot: Option<PathBuf>,
}

pub(crate) fn scoped_repo_mounts(
    root: &Path,
    meta: &managed_cli::ManagedSessionMeta,
) -> ScopedRepoMounts {
    let slot_dir = worktree_mgr::session_worktree_slot(root, &meta.session_id);
    let is_chat_all = meta.is_chat()
        && trim_opt(meta.domain.as_deref()).is_none_or(|d| d.eq_ignore_ascii_case("all"));
    let dom_opt = trim_opt(meta.domain.as_deref()).filter(|d| !d.eq_ignore_ascii_case("all"));
    if dom_opt.is_none() && !is_chat_all {
        return ScopedRepoMounts::default();
    }
    let root_canon = crate::util::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let ws_canon = crate::util::canonicalize(Path::new(&meta.workspace_path))
        .unwrap_or_else(|_| PathBuf::from(&meta.workspace_path));
    let fence_root = !ws_canon.starts_with(&root_canon);

    let mut out = ScopedRepoMounts::default();
    if slot_dir.is_dir() {
        out.worktree_slot = Some(slot_dir);
    }
    let uses_repo_catalog = meta.workspace_kind == crate::task_session::SESSION_DIR
        || !meta.attached_worktrees.is_empty()
        || out.worktree_slot.is_some();
    if !uses_repo_catalog {
        return out;
    }
    let repos: Vec<crate::projects::ProjectRepo> = if let Some(dom) = dom_opt {
        crate::projects::list_for_domain(root, dom).unwrap_or_default()
    } else {
        crate::projects::list_by_domain(root)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|(_, rs)| rs)
            .collect()
    };
    for aw in meta.all_attached_worktrees() {
        let wt_p = PathBuf::from(&aw.worktree_path);
        if !wt_p.is_dir() { continue; }
        let wt_canon = crate::util::canonicalize(&wt_p).unwrap_or(wt_p);
        if wt_canon == ws_canon || (fence_root && wt_canon.starts_with(&root_canon)) {
            continue;
        }
        let covered_by_slot = out.worktree_slot.as_ref().is_some_and(|s| wt_canon.starts_with(s));
        if !covered_by_slot && !out.direct_write_repos.contains(&wt_canon) {
            out.direct_write_repos.push(wt_canon.clone());
        }
        for gd in worktree_mgr::worktree_git_dirs(root, &wt_canon) {
            let fenced = fence_root && gd.starts_with(&root_canon);
            if !fenced && !out.readonly_repo_git_dirs.contains(&gd) {
                out.readonly_repo_git_dirs.push(gd);
            }
        }
    }
    for repo in repos.into_iter().filter(|r| r.exists) {
        let p = PathBuf::from(&repo.path);
        let canon = crate::util::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if canon == ws_canon || (fence_root && canon.starts_with(&root_canon)) {
            continue;
        }
        if repo.is_direct_edit() {
            if !out.direct_write_repos.contains(&canon) {
                out.direct_write_repos.push(canon);
            }
        } else if repo.is_git {
            if !out.readonly_repos.contains(&canon) {
                for gd in worktree_mgr::repo_git_dirs(root, &canon) {
                    let fenced = fence_root && gd.starts_with(&root_canon);
                    if !fenced && !out.readonly_repo_git_dirs.contains(&gd) {
                        out.readonly_repo_git_dirs.push(gd);
                    }
                }
                out.readonly_repos.push(canon);
            }
        }
    }
    out
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RunnerCapabilities {
    pub id: String,
    pub label: String,
    pub manages_worktree: bool,
    pub supports_followup: bool,
    pub supports_model_catalog: bool,
    pub supports_open_external: bool,
    /// A session started with `design_only` stays read-only, in its follow-ups too. A review-mode chat needs it of a
    /// plugin; the chats of built-in runners set their access per turn, and follow-ups of their task sessions have full access.
    pub supports_read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_root: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StartSessionRequest {
    pub workspace_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_title: Option<String>,
    pub title: String,
    pub prompt: String,
    pub workspace_kind: String,
    /// Read-only access, for chats in review mode. Only `codex`, `opencode` and plugins read it. A task session that
    /// writes a plan first runs with full access: only its prompt asks for no changes, and
    /// `verify::design::on_design_ready` warns the owner about changed files.
    pub design_only: bool,
    pub use_worktree: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub model_options: BTreeMap<String, String>,
    pub open_app: bool,
    /// Single canonical domain bound to this runner session (`zeno-mcp --bind-domain`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Optional todo ID this session serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    /// Optional task-session proposal ID backing this session (`zeno_prepare_worktree` syncs its receipt).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    /// Human-typed instruction for Turn 1 shown in the UI timeline instead of the full system template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_prompt: Option<String>,
    /// Optional external read-only directory holding `inputs/` (attachments / screenshots) for code/worktree sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_dir: Option<String>,
    /// Structured attachments associated with Turn 1 so the UI timeline renders per-turn attachment chips directly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_inputs: Vec<crate::task_session::InputRef>,
    /// Who wrote Turn 1 (`next_input::VIA_*`); bookkeeping of managed sessions, not sent to external runners.
    #[serde(skip)]
    pub via: Option<String>,
    /// The owner named a merge, push or release in Turn 1 (`next_input::authorizes_release`).
    #[serde(skip)]
    pub release_ok: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StartSessionResult {
    pub runner_id: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub app_opened: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    #[default]
    Idle,
    Completed,
    Failed,
    Cancelled,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Idle => "idle",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" | "working" | "in_progress" | "executing" | "queued" | "pending" | "waiting" | "preparing" | "starting" => Self::Running,
            "completed" | "done" | "succeeded" | "success" => Self::Completed,
            "failed" | "error" => Self::Failed,
            "cancelled" | "canceled" | "aborted" | "interrupted" | "rolled_back" => Self::Cancelled,
            _ => Self::Idle,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionMessage {
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<crate::task_session::InputRef>,
    /// Who wrote a user message (`next_input::VIA_*`); `None` in sessions older than the field and for external runners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The predicted next input an assistant message ended with (taken out of `text`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<crate::next_input::NextInput>,
    /// Local pictures an assistant message refers to, copied into the session's attachments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<crate::chat_attachments::reply_images::ReplyImage>,
    /// The owner may change this message and send it again. Set in views only, never stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub editable: bool,
    /// A user message that went into the turn while it ran, after the one that started it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub steer: bool,
}

/// How a follow-up enters the session: what the timeline shows, who wrote it and what it authorizes.
#[derive(Clone, Copy, Debug, Default)]
pub struct FollowupMeta<'a> {
    /// Text shown in the timeline when it differs from the message the agent gets.
    pub display: Option<&'a str>,
    pub inputs: &'a [crate::task_session::InputRef],
    pub via: Option<&'a str>,
    pub release_ok: bool,
    /// The agent may only write a plan; its closing note says so.
    pub plan_only: bool,
    /// Removes this turn and the later ones first (managed sessions only).
    pub rewind_turn: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSnapshot {
    pub state: SessionState,
    /// The running turn needs an answer or an approval, given in the runner's own app (`link`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waiting_for_owner: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub messages: Vec<SessionMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<events::SessionProgress>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelOptionDesc {
    pub id: String,
    pub label: String,
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelEntry {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option: Option<ModelOptionDesc>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelProviderEntry {
    pub id: String,
    pub driver: String,
    pub label: String,
    pub models: Vec<ModelEntry>,
    /// Effort option while no listed model is picked (CLI default, typed id), when it differs from the models' own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_option: Option<ModelOptionDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DefaultModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelCatalog {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<DefaultModelSelection>,
    #[serde(default)]
    pub providers: Vec<ModelProviderEntry>,
}

pub trait TaskRunner: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self, root: &Path) -> RunnerCapabilities;
    fn is_available(&self, root: &Path) -> Result<()>;
    fn list_models(&self, root: &Path) -> ModelCatalog;
    fn start_session(&self, root: &Path, req: &StartSessionRequest) -> Result<StartSessionResult>;
    fn poll_status(&self, root: &Path, session_id: &str, messages: usize, timeout_secs: f64) -> Result<SessionSnapshot>;
    fn send_followup(&self, root: &Path, session_id: &str, message: &str) -> Result<Value>;
    fn stop_session(&self, _root: &Path, _session_id: &str) -> Result<Value> {
        Err(format!("执行器 {} 不支持停止运行中的会话", self.id()))
    }
    fn open_external(&self, _root: &Path, _session_id: &str, _workspace_path: &Path) -> Result<Value> {
        Err(format!("执行器 {} 不支持在外部应用打开会话", self.id()))
    }
}

/// Most messages one status answer carries.
pub const MAX_STATUS_MESSAGES: usize = 200;

pub fn trim_opt(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|v| !v.is_empty())
}

fn check_token(raw: &str, min: usize, max: usize, ok: impl Fn(u8) -> bool) -> bool {
    let t = raw.trim();
    t.len() >= min && t.len() <= max && !t.starts_with('-') && t.bytes().all(ok)
}

pub fn valid_session_id(id: &str) -> bool {
    check_token(id, 4, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

pub fn valid_git_ref(raw: &str) -> bool {
    let t = raw.trim();
    check_token(t, 1, 120, |b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
        && !t.starts_with('/')
        && !t.ends_with('/')
        && !t.contains("..")
        && !t.contains("//")
}

pub fn valid_model_token(raw: &str) -> bool {
    check_token(raw, 1, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'[' | b']'))
}

pub fn valid_option_token(raw: &str) -> bool {
    check_token(raw, 1, 64, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn valid_runner_name(raw: &str) -> bool {
    check_token(raw, 1, 48, |b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

pub fn parse_json_output(stdout: &str) -> Option<Value> {
    let t = stdout.trim();
    if t.is_empty() { return None; }
    serde_json::from_str(t).ok().or_else(|| {
        t.lines().rev().map(str::trim).find_map(|l| {
            ((l.starts_with('{') && l.ends_with('}')) || (l.starts_with('[') && l.ends_with(']')))
                .then(|| serde_json::from_str(l).ok())
                .flatten()
        })
    })
}

pub fn is_active(snap: &SessionSnapshot) -> bool {
    snap.state == SessionState::Running
}

/// Returns the latest non-user message text (secret-redacted), if any.
pub fn latest_assistant_text(snap: &SessionSnapshot) -> Option<String> {
    snap.messages
        .iter()
        .rev()
        .filter(|m| !m.role.trim().eq_ignore_ascii_case("user"))
        .find_map(|m| {
            let cleaned = providers::redact_secrets(&m.text).trim().to_string();
            (!cleaned.is_empty()).then_some(cleaned)
        })
}

/// A follow-up (rework ticket / design approval) carrying `nonce` has been answered when the session
/// is no longer running and a non-user message follows the user message containing `nonce`.
/// If the nonce scrolled out of the fetched window, an idle/finished session ≥ 10 minutes after
/// `sent_at` counts as answered.
pub fn replied_after_nonce(snap: &SessionSnapshot, nonce: &str, sent_at: &str) -> bool {
    if is_active(snap) || nonce.trim().is_empty() { return false; }
    let is_user = |m: &SessionMessage| m.role.trim().eq_ignore_ascii_case("user");
    match snap.messages.iter().rposition(|m| is_user(m) && m.text.contains(nonce)) {
        Some(i) => snap.messages[i + 1..].iter().any(|m| !is_user(m) && !m.text.trim().is_empty()),
        None => !snap.messages.is_empty() && chrono::DateTime::parse_from_rfc3339(sent_at)
            .is_ok_and(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_minutes() >= 10),
    }
}

/// Parse a generic JSON payload (e.g. from an external runner) into a normalized `SessionSnapshot`.
pub fn snapshot_from_json(doc: &Value) -> Result<SessionSnapshot> {
    if !doc.is_object() { return Err("执行器返回的状态不是 JSON 对象".into()); }
    let root_obj = if doc["snapshot"].is_object() { &doc["snapshot"] } else if doc["thread"].is_object() { &doc["thread"] } else { doc };
    let active_flag = !s(&root_obj["activeRunId"]).trim().is_empty()
        || root_obj["blockedOnThreadWait"] == true
        || root_obj["pendingRequestCount"].as_u64().unwrap_or(0) > 0;
    let raw_state = first_str(root_obj, &["state", "status"])
        .or_else(|| first_str(doc, &["state", "status"]))
        .unwrap_or("");
    let state = if active_flag { SessionState::Running } else { SessionState::parse(raw_state) };
    let known = !raw_state.is_empty()
        || active_flag
        || ["id", "session_id", "sessionId", "threadId"].iter().any(|k| !s(&root_obj[*k]).trim().is_empty())
        || doc["messages"].is_array()
        || root_obj["messages"].is_array();
    if !known { return Err("执行器返回的会话状态缺少必要字段".into()); }
    let raw_msgs = doc["messages"].as_array().or_else(|| root_obj["messages"].as_array());
    let messages = raw_msgs.into_iter().flatten().filter_map(|m| {
        let role = first_str(m, &["role"]).unwrap_or("assistant").trim().to_string();
        let text = first_str(m, &["text", "content", "summary"])
            .map(str::to_string)
            .or_else(|| {
                ["text", "content", "summary"].iter().find_map(|k| {
                    let v = &m[*k];
                    match v {
                        Value::Null => None,
                        Value::String(st) if !st.trim().is_empty() => Some(st.clone()),
                        Value::Array(_) | Value::Object(_) => serde_json::to_string(v).ok().filter(|st| !st.trim().is_empty()),
                        _ => None,
                    }
                })
            })?;
        let cleaned = providers::redact_secrets(&text).trim().to_string();
        (!cleaned.is_empty()).then_some(SessionMessage { role, text: cleaned, ..Default::default() })
    }).collect();
    let pick = |keys: &[&str]| first_str(root_obj, keys).or_else(|| first_str(doc, keys)).map(str::to_string);
    Ok(SessionSnapshot {
        state,
        waiting_for_owner: state == SessionState::Running && root_obj["waiting_for_owner"] == true,
        started_at: pick(&["started_at", "startedAt", "created_at", "createdAt"]),
        updated_at: pick(&["updated_at", "updatedAt"]),
        messages,
        link: pick(&["link", "url"]),
        provider: pick(&["provider", "providerInstanceId"]),
        model: pick(&["model"]),
        branch: pick(&["branch"]),
        worktree_path: pick(&["worktree_path", "worktreePath"]),
        error: pick(&["error"]).map(|e| redact(&e, 320)),
        progress: None,
    })
}

pub fn validate_request_tokens(req: &StartSessionRequest) -> Result<()> {
    if req.prompt.trim().is_empty() {
        return Err("任务 Prompt 不能为空".into());
    }
    if req.use_worktree {
        if let Some(base) = trim_opt(req.base_ref.as_deref()).filter(|b| !valid_git_ref(b)) {
            return Err(format!("基线分支名格式无效：{base}"));
        }
        if let Some(br) = trim_opt(req.branch.as_deref()).filter(|b| !valid_git_ref(b)) {
            return Err(format!("新分支名格式无效：{br}"));
        }
    }
    for (kind, val) in [("provider", &req.provider), ("model", &req.model)] {
        if let Some(v) = trim_opt(val.as_deref()).filter(|v| !valid_model_token(v)) {
            return Err(format!("执行器 {kind} 格式无效：{v}"));
        }
    }
    for (k, v) in &req.model_options {
        if !valid_option_token(k) || !valid_option_token(v) {
            return Err(format!("执行器模型参数格式无效：{k}={v}"));
        }
    }
    Ok(())
}

// ---- Facade functions used by proposals, dispatch, verify, task_models, worktrees, reclaim ----

pub fn is_managed_cli_runner(id: &str) -> bool {
    matches!(id.trim(), "claude" | "codex" | "agy" | "opencode" | "fast")
}

/// Whether the runner is a plugin. Another program starts its agent, so nothing Zeno sets for its own runners reaches it:
/// no `zeno_*` tools and no `git push` lock.
pub fn is_external(id: &str) -> bool {
    id.trim().starts_with("external:")
}

pub fn active_runner_id(root: &Path) -> String {
    registry::active_id(root)
}

pub fn check_available(root: &Path) -> Result<()> {
    let r = registry::resolve(root, None)?;
    r.is_available(root)
}

/// [`check_available`] for a named runner (the one a session was started with).
pub fn check_runner_available(root: &Path, runner_id: &str) -> Result<()> {
    registry::resolve(root, Some(runner_id))?.is_available(root)
}

pub fn is_available(root: &Path) -> bool {
    check_available(root).is_ok()
}

/// Whether Ask Zeno may dispatch work to `runner_id`: the owner's
/// `task_runner.runners.<id>.allow_spawn` (built-ins) or `task_runner.external.<name>.allow_spawn` (plugins). Defaults:
/// built-in `codex` / `claude` / `agy` on (`true`); `opencode` and external plugins off unless opted in.
pub fn allow_spawn(root: &Path, runner_id: &str) -> bool {
    let tr = &runtime::config(root)["task_runner"];
    let flag = |id: &str, default: bool| tr["runners"][id]["allow_spawn"].as_bool().unwrap_or(default);
    match runner_id.trim() {
        "codex" => flag("codex", true),
        "claude" => flag("claude", true),
        "agy" => flag("agy", true),
        "opencode" => flag("opencode", false),
        other => other.strip_prefix("external:").and_then(|n| external::external_entries(root).remove(n)).is_some_and(|c| c.allow_spawn),
    }
}

#[cfg(test)]
pub fn capabilities(root: &Path, runner_id: Option<&str>) -> Option<RunnerCapabilities> {
    registry::resolve(root, runner_id).ok().map(|r| r.capabilities(root))
}

pub fn list_models(root: &Path) -> Value {
    list_models_for(root, None)
}

pub fn list_models_for(root: &Path, runner_id: Option<&str>) -> Value {
    let Ok(runner) = registry::resolve(root, runner_id) else {
        return json!({"ok": true, "runner_available": false, "runner_id": "", "capabilities": null, "default": null, "providers": []});
    };
    let caps = runner.capabilities(root);
    let cat = runner.list_models(root);
    json!({
        "ok": true,
        "runner_available": cat.available,
        "runner_id": caps.id,
        "capabilities": caps,
        "default": cat.default,
        "providers": cat.providers,
    })
}

fn models_doc(root: &Path, runner_id: Option<&str>) -> Value {
    let mut out = list_models_for(root, runner_id);
    out["task_defaults"] = crate::task_models::preview(root, &out);
    out["runners"] = registry::summary_list(root);
    out
}

pub fn models_api(root: &Path, runner_id: Option<&str>) -> Result<Http> {
    let mut out = models_doc(root, runner_id);
    if trim_opt(runner_id).is_none() { out["all_providers"] = json!(merged_providers(provider_lists(root, &out))); }
    Ok((200, out))
}

/// The list of [`models_api`] for choosing what answers in Ask Zeno: a program Zeno runs itself comes before the same
/// one behind a plugin, which has none of Zeno's tools. The second value is the usual order, when that is another one.
pub fn chat_models(root: &Path) -> (Value, Option<Vec<ModelProviderEntry>>) {
    let mut out = models_doc(root, None);
    let mut lists = provider_lists(root, &out);
    let for_tasks = is_external(&s(&out["runner_id"])).then(|| merged_providers(lists.clone()));
    lists.sort_by_key(|(runner_id, _)| is_external(runner_id));
    out["all_providers"] = json!(merged_providers(lists));
    (out, for_tasks)
}

/// The providers of every available runner by runner id: the active one (`active`, from [`list_models_for`]) first.
fn provider_lists(root: &Path, active: &Value) -> Vec<(String, Vec<ModelProviderEntry>)> {
    let active_id = s(&active["runner_id"]);
    let others: Vec<Box<dyn TaskRunner>> = registry::all(root).into_iter().filter(|r| r.id() != active_id).collect();
    let probed: Vec<(String, Vec<ModelProviderEntry>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = others
            .iter()
            .map(|runner| {
                scope.spawn(move || {
                    if runner.is_available(root).is_err() {
                        return None;
                    }
                    let cat = runner.list_models(root);
                    cat.available.then(|| (runner.id().to_string(), cat.providers))
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    let own = serde_json::from_value(active["providers"].clone()).unwrap_or_default();
    std::iter::once((active_id, own)).chain(probed).collect()
}

/// One list for a model picker: a provider whose driver an earlier runner offers is left out.
fn merged_providers(lists: Vec<(String, Vec<ModelProviderEntry>)>) -> Vec<ModelProviderEntry> {
    let driver = |p: &ModelProviderEntry| match p.driver.trim().to_ascii_lowercase().as_str() {
        "antigravity" => "agy".to_string(),
        "claudeagent" => "claude".to_string(),
        other => other.to_string(),
    };
    let mut offered: Vec<String> = vec![];
    let mut out = vec![];
    for (runner_id, mut providers) in lists {
        providers.retain(|p| !offered.contains(&driver(p)));
        offered.extend(providers.iter().map(driver));
        for p in &mut providers {
            if !runner_id.is_empty() { p.runner_id.get_or_insert_with(|| runner_id.clone()); }
        }
        out.extend(providers);
    }
    out
}

pub fn start_session(root: &Path, runner_id: Option<&str>, req: &StartSessionRequest) -> Result<StartSessionResult> {
    validate_request_tokens(req)?;
    let runner = registry::resolve(root, runner_id)?;
    runner.is_available(root)?;
    runner.start_session(root, req)
}

pub fn poll_status(root: &Path, runner_id: Option<&str>, session_id: &str, messages: usize, timeout_secs: f64) -> Result<SessionSnapshot> {
    let sid = session_id.trim();
    if !valid_session_id(sid) { return Err("session_id 格式无效".into()); }
    let runner = registry::resolve(root, runner_id)?;
    let mut snap = runner.poll_status(root, sid, messages.clamp(1, MAX_STATUS_MESSAGES), timeout_secs)?;
    // Managed sessions store clean text; an external runner returns what the agent wrote and what it was sent.
    for m in &mut snap.messages {
        if m.role == "user" {
            let clean = crate::next_input::without_reminder(&m.text).len();
            m.text.truncate(clean);
        } else if m.next.is_none() {
            (m.text, m.next) = crate::next_input::extract(&m.text);
        }
    }
    Ok(snap)
}

pub fn probe_idle(root: &Path, runner_id: Option<&str>, session_id: &str) -> Result<bool> {
    let sid = session_id.trim();
    if !valid_session_id(sid) {
        return Err("session_id 格式无效".into());
    }
    if managed_cli::read_meta(root, sid)?.is_some() {
        let meta = managed_cli::poll_meta_only(root, sid)?;
        return Ok(meta.state != SessionState::Running);
    }
    let snap = poll_status(root, runner_id, sid, 1, 6.0)?;
    Ok(!is_active(&snap))
}

pub fn send_followup(root: &Path, runner_id: Option<&str>, session_id: &str, message: &str) -> Result<Value> {
    send_followup_with_meta(root, runner_id, session_id, message, FollowupMeta { via: Some(crate::next_input::VIA_ZENO), ..Default::default() })
}

/// Writes the persisted redacted prompt to `prompt_path`, plus a transient private (`0600`) raw handoff file at
/// `raw_path` only when `raw` differs from the redacted text (consumed and deleted by the worker on turn start). The raw
/// file comes first: a worker starts as soon as it sees `prompt_path`.
pub(crate) fn write_turn_prompts(prompt_path: &Path, raw_path: &Path, raw: &str) -> Result<String> {
    let clean = providers::redact_secrets(raw);
    let _ = std::fs::remove_file(raw_path);
    if raw != clean {
        use std::io::Write as _;
        if let Some(p) = raw_path.parent() { std::fs::create_dir_all(p).map_err(|e| e.to_string())?; }
        let mut f = crate::platform::create_new_private(raw_path).map_err(|e| format!("write {}: {e}", raw_path.display()))?;
        f.write_all(raw.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| format!("write {}: {e}", raw_path.display()))?;
    }
    crate::util::atomic_write(prompt_path, clean.as_bytes())?;
    Ok(clean)
}

/// Reads the transient raw handoff prompt if present (immediately removing it), else the persisted prompt.
pub(crate) fn take_turn_prompt(prompt_path: &Path, raw_path: &Path) -> Result<String> {
    if let Ok(raw) = std::fs::read_to_string(raw_path) {
        let _ = std::fs::remove_file(raw_path);
        return Ok(raw);
    }
    std::fs::read_to_string(prompt_path).map_err(|e| format!("读取任务会话 Prompt 失败：{e}"))
}

pub fn send_followup_with_meta(
    root: &Path,
    runner_id: Option<&str>,
    session_id: &str,
    message: &str,
    meta: FollowupMeta,
) -> Result<Value> {
    let sid = session_id.trim();
    if !valid_session_id(sid) { return Err("session_id 格式无效".into()); }
    let raw = message.trim();
    if raw.is_empty() { return Err("消息内容不能为空".into()); }
    let with_reminder = |external: bool| crate::next_input::with_reminder(crate::runtime::locale(root), raw, meta.release_ok, meta.plan_only, external);
    if managed_cli::read_meta(root, sid)?.is_some() {
        let fallback_display = providers::redact_secrets(raw);
        return managed_cli::send_followup_with_meta(
            root,
            sid,
            &with_reminder(false),
            FollowupMeta { display: meta.display.or(Some(&fallback_display)), ..meta },
        );
    }
    let runner = registry::resolve(root, runner_id)?;
    let caps = runner.capabilities(root);
    if !caps.supports_followup {
        return Err(format!("执行器 {} 不支持向已有会话发送跟进消息", caps.label));
    }
    runner.send_followup(root, sid, &with_reminder(is_external(runner.id())))
}

pub fn stop_session(root: &Path, runner_id: Option<&str>, session_id: &str) -> Result<Value> {
    let sid = session_id.trim();
    if !valid_session_id(sid) { return Err("session_id 格式无效".into()); }
    if managed_cli::read_meta(root, sid)?.is_some() {
        return managed_cli::stop_session(root, sid);
    }
    let runner = registry::resolve(root, runner_id)?;
    runner.stop_session(root, sid)
}

pub fn open_external(root: &Path, runner_id: Option<&str>, session_id: &str, workspace_path: &Path) -> Result<Value> {
    let runner = registry::resolve(root, runner_id)?;
    runner.open_external(root, session_id, workspace_path)
}

pub fn all_worktree_roots(root: &Path) -> Vec<PathBuf> {
    registry::all_worktree_roots(root)
}

pub fn run_worker(root: &Path, session_id: &str) -> Result<Value> {
    managed_cli::run_worker(root, session_id)
}
