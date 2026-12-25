//! Background CLI session host (`ManagedCliHost`) for standalone CLI runners (`codex`, `opencode`, `agy`).
//! Persists session metadata + normalized messages under `state/runner_sessions/<session_id>/` and runs
//! each turn in a detached `zeno-event-router --mode runner-worker --session <id>` process.
use super::{
    FollowupMeta, RUNNER_STRIP_ENV, SessionMessage, SessionSnapshot, SessionState, StartSessionRequest,
    StartSessionResult, agy, claude, codex,
    events::{self as session_events, SessionEventRecorder},
    fast, opencode, trim_opt, valid_session_id, worktree_mgr,
};
use crate::{
    brain::providers,
    events::{self, redact},
    runtime,
    util::{self, Lock, Result, iso_now},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicU64, Ordering}},
};

const SESSIONS_DIR: &str = "state/runner_sessions";
const SPAWN_GRACE_SECS: i64 = 90;
static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachedWorktree {
    pub repo_path: String,
    pub worktree_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManagedSessionMeta {
    pub session_id: String,
    pub runner_id: String,
    pub workspace_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    /// Dedicated worktree path attached at startup or on-demand via `zeno_prepare_worktree` (keeps `workspace_path` stable as `cwd`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    /// All Git worktrees checked out in this session (supports multi-repo `zeno_prepare_worktree` without losing earlier receipts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attached_worktrees: Vec<AttachedWorktree>,
    pub workspace_kind: String,
    pub design_only: bool,
    pub use_worktree: bool,
    /// Explicit actor namespace (`"chat"` for Ask Zeno sessions, `None` for Todo/Task sessions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_mode: Option<String>,
    /// Explicit Ask Zeno `ChatSession` ID when `actor_mode == Some("chat")`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_user_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub model_options: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_session_id: Option<String>,
    pub state: SessionState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_pid: Option<u32>,
    pub turn_count: u32,
    pub started_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The owner named a merge, push or release in the current turn; otherwise its `git push` is locked.
    pub release_ok: bool,
}

impl ManagedSessionMeta {
    pub fn is_chat(&self) -> bool {
        self.actor_mode.as_deref() == Some("chat")
            || self.chat_session_id.is_some()
            || self.session_id.starts_with("chat-")
    }

    /// The card's own directory when the session runs in a folder of the owner (`session_dir` with an external
    /// `inputs/`): it is outside the cwd, and `inputs/`, `deliverables/` and `DELIVERY.md` live there.
    pub fn own_session_dir(&self) -> Option<&Path> {
        if self.is_chat() || self.workspace_kind != crate::task_session::SESSION_DIR { return None; }
        let dir = Path::new(trim_opt(self.inputs_dir.as_deref())?).parent()?;
        (dir.is_dir() && dir != Path::new(&self.workspace_path)).then_some(dir)
    }

    pub fn resolved_chat_session_id(&self) -> Option<&str> {
        self.chat_session_id
            .as_deref()
            .and_then(|s| trim_opt(Some(s)))
            .or_else(|| self.session_id.strip_prefix("chat-").and_then(|s| trim_opt(Some(s))))
    }

    /// Returns the primary attached Git worktree directory (either pre-created as `workspace_path` or lazily attached via
    /// `zeno_prepare_worktree` while `workspace_path` stays pinned as the session's `cwd`).
    pub fn effective_worktree_path(&self) -> Option<String> {
        self.worktree_path
            .clone()
            .or_else(|| self.use_worktree.then(|| self.workspace_path.clone()))
            .or_else(|| self.attached_worktrees.last().map(|w| w.worktree_path.clone()))
    }

    /// Returns all worktrees attached to this session (deduplicated, including legacy scalar fields).
    pub fn all_attached_worktrees(&self) -> Vec<AttachedWorktree> {
        let mut out = self.attached_worktrees.clone();
        if let (Some(rp), Some(wt)) = (
            self.repo_path.as_deref().and_then(|s| trim_opt(Some(s))),
            self.worktree_path
                .clone()
                .or_else(|| self.use_worktree.then(|| self.workspace_path.clone()))
                .and_then(|s| trim_opt(Some(&s)).map(str::to_string)),
        ) {
            let wt_canon = util::canonicalize(Path::new(&wt)).unwrap_or_else(|_| PathBuf::from(&wt));
            let already = out.iter().any(|item| {
                let c = util::canonicalize(Path::new(&item.worktree_path))
                    .unwrap_or_else(|_| PathBuf::from(&item.worktree_path));
                c == wt_canon
            });
            if !already {
                out.push(AttachedWorktree {
                    repo_path: rp.to_string(),
                    worktree_path: wt,
                    branch: self.branch.clone(),
                    base_ref: self.base_ref.clone(),
                });
            }
        }
        out
    }

    /// Finds an existing live worktree directory already checked out for `repo_path` in this session.
    pub fn worktree_for_repo(&self, repo_path: &str) -> Option<AttachedWorktree> {
        let target = util::canonicalize(Path::new(repo_path)).unwrap_or_else(|_| PathBuf::from(repo_path));
        self.all_attached_worktrees().into_iter().rev().find(|item| {
            let cand = util::canonicalize(Path::new(&item.repo_path)).unwrap_or_else(|_| PathBuf::from(&item.repo_path));
            cand == target && Path::new(&item.worktree_path).is_dir()
        })
    }
}

/// Output parsed from one CLI turn execution.
#[derive(Clone, Debug, Default)]
pub struct TurnOutput {
    pub ok: bool,
    pub cancelled: bool,
    pub native_session_id: Option<String>,
    pub assistant_text: Option<String>,
    pub error: Option<String>,
    pub usage: crate::usage::TokenUsage,
    pub resolved_model: Option<String>,
}

pub fn session_dir(root: &Path, session_id: &str) -> PathBuf {
    root.join(SESSIONS_DIR).join(session_id)
}

fn meta_path(root: &Path, session_id: &str) -> PathBuf {
    session_dir(root, session_id).join("meta.json")
}

pub fn messages_path(root: &Path, session_id: &str) -> PathBuf {
    session_dir(root, session_id).join("messages.jsonl")
}

fn turn_prompt_path(root: &Path, session_id: &str, turn: u32) -> PathBuf { session_dir(root, session_id).join("turns").join(format!("turn-{turn}.prompt")) }
fn turn_raw_prompt_path(root: &Path, session_id: &str, turn: u32) -> PathBuf { session_dir(root, session_id).join("turns").join(format!("turn-{turn}.prompt.raw")) }

pub fn read_turn_prompt(root: &Path, session_id: &str, turn: u32) -> Option<String> {
    fs::read_to_string(turn_prompt_path(root, session_id, turn))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn chat_workspace_dir(root: &Path, chat_session_id: &str) -> PathBuf {
    crate::projects::workspace_root(root).join("_chat").join(chat_session_id)
}

fn turn_display_path(root: &Path, session_id: &str, turn: u32) -> PathBuf {
    session_dir(root, session_id).join("turns").join(format!("turn-{turn}.display"))
}

pub fn turn_cancel_path(root: &Path, session_id: &str, turn: u32) -> PathBuf {
    session_dir(root, session_id).join("turns").join(format!("turn-{turn}.cancel"))
}

pub fn is_turn_cancelled(root: &Path, session_id: &str, turn: u32) -> bool {
    turn_cancel_path(root, session_id, turn).exists()
}

pub fn with_turn_control<T>(
    root: &Path,
    session_id: &str,
    turn: u32,
    recorder: &Arc<SessionEventRecorder>,
    f: impl FnOnce(&runtime::RunControl<'_>) -> T,
) -> T {
    let rec = Arc::clone(recorder);
    let cancel_file = turn_cancel_path(root, session_id, turn);
    let ticks = AtomicU64::new(0);
    let cancel_fn = || ticks.fetch_add(1, Ordering::Relaxed).is_multiple_of(4) && cancel_file.exists();
    let ctl = runtime::RunControl {
        on_stdout_line: Some(Arc::new(move |line: &str| {
            rec.on_stdout_line(line);
            true
        })),
        cancel: Some(&cancel_fn),
        ..Default::default()
    };
    f(&ctl)
}

pub fn turn_log_paths(root: &Path, session_id: &str, turn: u32) -> (PathBuf, PathBuf) {
    let dir = session_dir(root, session_id).join("turns");
    (dir.join(format!("turn-{turn}.stdout.log")), dir.join(format!("turn-{turn}.stderr.log")))
}

fn session_lock(root: &Path, session_id: &str) -> Result<Lock> {
    Lock::wait(&session_dir(root, session_id).join("meta.lock"), 10.0)?
        .ok_or_else(|| format!("任务会话 {session_id} 正在更新中，请稍后重试"))
}

pub fn read_meta(root: &Path, session_id: &str) -> Result<Option<ManagedSessionMeta>> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    util::read_typed(&meta_path(root, session_id))
}

fn write_meta(root: &Path, meta: &ManagedSessionMeta) -> Result<()> {
    let val = serde_json::to_value(meta).map_err(|e| e.to_string())?;
    util::write_json(&meta_path(root, &meta.session_id), &val)
}

fn append_message_with_meta(
    root: &Path,
    session_id: &str,
    role: &str,
    text: &str,
    turn: Option<u32>,
    inputs: &[crate::task_session::InputRef],
    via: Option<&str>,
) -> Result<()> {
    let cleaned = providers::redact_secrets(text.trim());
    let (cleaned, next) = if role == "assistant" { crate::next_input::extract(&cleaned) } else { (cleaned, None) };
    if cleaned.is_empty() && inputs.is_empty() && next.is_none() { return Ok(()); }
    let path = messages_path(root, session_id);
    if let Some(p) = path.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
    let mut f = OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
    let line = serde_json::to_string(&SessionMessage {
        role: role.into(),
        text: cleaned,
        turn,
        inputs: inputs.to_vec(),
        via: via.map(str::to_string),
        at: Some(iso_now()),
        next,
    })
    .map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

/// Metadata of every stored session, unordered.
pub fn list_metas(root: &Path) -> Vec<ManagedSessionMeta> {
    fs::read_dir(root.join(SESSIONS_DIR)).into_iter().flatten().flatten()
        .filter_map(|e| read_meta(root, e.file_name().to_str()?).ok().flatten())
        .collect()
}

pub fn read_messages(root: &Path, session_id: &str, limit: usize) -> Vec<SessionMessage> {
    let Ok(raw) = fs::read_to_string(messages_path(root, session_id)) else { return vec![]; };
    let mut msgs: Vec<SessionMessage> = raw.lines()
        .filter_map(|l| serde_json::from_str::<SessionMessage>(l).ok())
        .collect();
    if msgs.len() > limit {
        msgs = msgs.split_off(msgs.len() - limit);
    }
    msgs
}

fn new_session_id(runner_id: &str) -> String {
    let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = chrono::Utc::now().timestamp_millis();
    format!("rs-{runner_id}-{ts:x}-{seq:03x}")
}

fn pid_alive(pid: u32) -> bool {
    crate::platform::pid_alive(pid)
}

/// True when the worker was kicked (`active_pid == None`) more than `SPAWN_GRACE_SECS` ago and never registered.
fn spawn_grace_expired(meta: &ManagedSessionMeta) -> bool {
    meta.active_pid.is_none()
        && chrono::DateTime::parse_from_rfc3339(&meta.updated_at)
            .is_ok_and(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() > SPAWN_GRACE_SECS)
}

/// True when a Running session's worker is provably gone: recorded pid dead, or never started within the grace.
fn worker_gone(meta: &ManagedSessionMeta) -> bool {
    match meta.active_pid {
        Some(pid) => !pid_alive(pid),
        None => spawn_grace_expired(meta),
    }
}

/// Spawns a detached `zeno-event-router --mode runner-worker --session <id>` process.
/// Never spawns in `cfg!(test)`; unit tests invoke `run_worker(root, &session_id)` directly.
fn kick_worker(root: &Path, session_id: &str) -> Result<()> {
    if cfg!(test) { return Ok(()); }
    let exe = runtime::binary("zeno-event-router")?;
    let log_dir = session_dir(root, session_id);
    fs::create_dir_all(&log_dir).map_err(|e| e.to_string())?;
    let open = |name: &str| OpenOptions::new().create(true).append(true).open(log_dir.join(name)).map_err(|e| e.to_string());
    let mut env = runtime::environment(root);
    runtime::strip_env(&mut env, RUNNER_STRIP_ENV);
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--root", &root.to_string_lossy(), "--mode", "runner-worker", "--session", session_id])
        .current_dir(root)
        .env_clear()
        .envs(env)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(open("worker.out.log")?))
        .stderr(std::process::Stdio::from(open("worker.err.log")?));
    let mut child = crate::platform::spawn_detached(&mut cmd)
        .map_err(|e| format!("启动任务执行 worker 失败：{e}"))?;
    let pid = child.id();
    std::thread::spawn(move || { let _ = child.wait(); });
    events::log(root, &format!("Runner worker started for {session_id} (pid {pid})"));
    Ok(())
}

/// Starts a new managed CLI session (creating a Zeno worktree first when `use_worktree == true`).
pub fn start_session(root: &Path, runner_id: &str, req: &StartSessionRequest) -> Result<StartSessionResult> {
    let raw_prompt = req.prompt.trim();
    if raw_prompt.is_empty() { return Err("任务 Prompt 不能为空".into()); }
    let clean_prompt = providers::redact_secrets(raw_prompt);
    let (workspace_path, worktree_path, branch, base_ref, fresh_wt) = if req.use_worktree {
        let repo = PathBuf::from(trim_opt(req.repo_path.as_deref()).unwrap_or(&req.workspace_path));
        let (wt_dir, br) = worktree_mgr::create_worktree(
            root,
            &repo,
            req.base_ref.as_deref(),
            req.branch.as_deref(),
            &req.title,
        )?;
        let wt_str = wt_dir.to_string_lossy().into_owned();
        let base = trim_opt(req.base_ref.as_deref()).unwrap_or("HEAD").to_string();
        (wt_str.clone(), Some(wt_str), Some(br.clone()), Some(base), Some((repo, wt_dir, br)))
    } else if req.workspace_kind == crate::task_session::WORKTREE {
        (
            req.workspace_path.clone(),
            Some(req.workspace_path.clone()),
            req.branch.clone(),
            req.base_ref.clone(),
            None,
        )
    } else {
        (req.workspace_path.clone(), None, req.branch.clone(), req.base_ref.clone(), None)
    };
    let rollback_wt = || {
        if let Some((repo, wt_dir, br)) = &fresh_wt {
            worktree_mgr::rollback_fresh_worktree(root, repo, wt_dir, br);
        }
    };
    let session_id = new_session_id(runner_id);
    let dir = session_dir(root, &session_id);
    if let Err(e) = fs::create_dir_all(dir.join("turns")) {
        rollback_wt();
        return Err(format!("创建会话目录失败：{e}"));
    }
    let now = iso_now();
    let initial_user_text = trim_opt(req.display_prompt.as_deref())
        .map(providers::redact_secrets)
        .filter(|s| !s.is_empty());
    let first_user_msg = initial_user_text.clone().unwrap_or_else(|| clean_prompt.clone());
    let initial_attached = match (req.repo_path.as_deref().and_then(|s| trim_opt(Some(s))), worktree_path.as_deref()) {
        (Some(rp), Some(wt)) => vec![AttachedWorktree {
            repo_path: rp.to_string(),
            worktree_path: wt.to_string(),
            branch: branch.clone(),
            base_ref: base_ref.clone(),
        }],
        _ => Vec::new(),
    };
    let meta = ManagedSessionMeta {
        session_id: session_id.clone(),
        runner_id: runner_id.into(),
        workspace_path: workspace_path.clone(),
        repo_path: req.repo_path.clone(),
        worktree_path: worktree_path.clone(),
        attached_worktrees: initial_attached,
        workspace_kind: req.workspace_kind.clone(),
        design_only: req.design_only,
        use_worktree: req.use_worktree || worktree_path.is_some(),
        actor_mode: None,
        chat_session_id: None,
        domain: trim_opt(req.domain.as_deref()).map(str::to_string),
        todo_id: trim_opt(req.todo_id.as_deref()).map(str::to_string),
        proposal_id: trim_opt(req.proposal_id.as_deref()).map(str::to_string),
        initial_user_text,
        inputs_dir: trim_opt(req.inputs_dir.as_deref()).map(str::to_string),
        base_ref: base_ref.clone(),
        branch: branch.clone(),
        title: req.title.clone(),
        provider: req.provider.clone().or_else(|| Some(runner_id.into())),
        model: req.model.clone(),
        model_options: req.model_options.clone(),
        native_session_id: None,
        state: SessionState::Running,
        active_pid: None,
        turn_count: 1,
        started_at: now.clone(),
        updated_at: now,
        error: None,
        release_ok: req.release_ok,
    };
    let init_res = super::write_turn_prompts(&turn_prompt_path(root, &session_id, 1), &turn_raw_prompt_path(root, &session_id, 1), raw_prompt)
        .and_then(|_| util::atomic_write(&turn_display_path(root, &session_id, 1), first_user_msg.as_bytes()))
        .and_then(|_| append_message_with_meta(root, &session_id, "user", &first_user_msg, Some(1), &req.turn_inputs, req.via.as_deref()))
        .and_then(|_| write_meta(root, &meta));
    if let Err(e) = init_res {
        let _ = fs::remove_file(turn_raw_prompt_path(root, &session_id, 1));
        rollback_wt();
        return Err(e);
    }
    if let Err(e) = kick_worker(root, &session_id) {
        let _ = fs::remove_file(turn_raw_prompt_path(root, &session_id, 1));
        let mut failed = meta;
        failed.state = SessionState::Failed;
        failed.error = Some(e.clone());
        failed.updated_at = iso_now();
        let _ = write_meta(root, &failed);
        rollback_wt();
        return Err(e);
    }
    Ok(StartSessionResult {
        runner_id: runner_id.into(),
        session_id,
        project_id: None,
        title: req.title.clone(),
        link: None,
        worktree_path,
        base_ref,
        branch,
        provider: req.provider.clone().or_else(|| Some(runner_id.into())),
        model: req.model.clone(),
        app_opened: false,
    })
}

/// Updates model / effort options on an existing managed CLI session before a follow-up turn.
pub fn update_session_model(
    root: &Path,
    session_id: &str,
    model: Option<Option<String>>,
    model_options: Option<BTreeMap<String, String>>,
) -> Result<()> {
    let Ok(_lock) = session_lock(root, session_id) else { return Ok(()) };
    let Ok(Some(mut meta)) = read_meta(root, session_id) else { return Ok(()) };
    let mut changed = false;
    if let Some(next_model) = model && meta.model != next_model {
        meta.model = next_model;
        changed = true;
    }
    if let Some(next_opts) = model_options && meta.model_options != next_opts {
        meta.model_options = next_opts;
        changed = true;
    }
    if changed {
        write_meta(root, &meta)?;
    }
    Ok(())
}

/// Records or updates the external read-only `inputs/` directory on an existing managed CLI session (e.g. when the
/// first screenshot or attachment is added on a follow-up turn of a worktree session).
pub fn update_session_inputs_dir(root: &Path, session_id: &str, inputs_dir: &str) -> Result<()> {
    let clean = inputs_dir.trim();
    if clean.is_empty() { return Ok(()); }
    let _lock = session_lock(root, session_id)?;
    let Some(mut meta) = read_meta(root, session_id)? else { return Ok(()) };
    if meta.inputs_dir.as_deref() != Some(clean) {
        meta.inputs_dir = Some(clean.into());
        write_meta(root, &meta)?;
    }
    Ok(())
}

/// Initial context supplied by `zeno-mcp` when lazily materializing `meta.json` for an Ask Zeno session (`claude` / `agy`).
pub struct ChatWorktreeInit<'a> {
    pub chat_session_id: &'a str,
    pub domain: Option<&'a str>,
    pub todo_id: Option<&'a str>,
    pub title: &'a str,
}

/// Records an on-demand worktree (or direct repository binding) onto an active managed CLI session without changing
/// `workspace_path` (`cwd`), so native `--resume` handles stay valid across turns.
/// Preserves all previously checked-out worktrees in `attached_worktrees`, and never clobbers an active worktree
/// attachment when inspecting/editing a secondary `edit_mode: direct` directory.
pub fn attach_session_worktree(
    root: &Path,
    session_id: &str,
    repo_path: &str,
    worktree_path: Option<&str>,
    branch: Option<&str>,
    base_ref: Option<&str>,
    chat_init: Option<ChatWorktreeInit<'_>>,
) -> Result<()> {
    let dir = session_dir(root, session_id);
    fs::create_dir_all(dir.join("turns")).map_err(|e| e.to_string())?;
    let _lock = session_lock(root, session_id)?;
    let now = iso_now();
    let mut meta = match read_meta(root, session_id)? {
        Some(existing) => existing,
        None => {
            let Some(init) = chat_init else { return Ok(()) };
            let ws_dir = chat_workspace_dir(root, init.chat_session_id);
            let _ = fs::create_dir_all(&ws_dir);
            ManagedSessionMeta {
                session_id: session_id.to_string(),
                runner_id: "chat".into(),
                workspace_path: ws_dir.to_string_lossy().into_owned(),
                repo_path: None,
                worktree_path: None,
                attached_worktrees: Vec::new(),
                workspace_kind: crate::task_session::SESSION_DIR.into(),
                design_only: false,
                use_worktree: false,
                actor_mode: Some("chat".into()),
                chat_session_id: Some(init.chat_session_id.to_string()),
                domain: init.domain.and_then(|d| trim_opt(Some(d))).map(str::to_string),
                todo_id: init.todo_id.and_then(|t| trim_opt(Some(t))).map(str::to_string),
                proposal_id: None,
                initial_user_text: None,
                inputs_dir: None,
                base_ref: None,
                branch: None,
                title: if init.title.trim().is_empty() {
                    format!("问 Zeno ({})", init.chat_session_id)
                } else {
                    init.title.trim().to_string()
                },
                provider: None,
                model: None,
                model_options: BTreeMap::new(),
                native_session_id: None,
                state: SessionState::Completed,
                active_pid: None,
                turn_count: 1,
                started_at: now.clone(),
                updated_at: now.clone(),
                error: None,
                release_ok: false,
            }
        }
    };
    let Some(clean_repo) = trim_opt(Some(repo_path)).map(str::to_string) else {
        return Ok(());
    };
    if let Some(wt) = trim_opt(worktree_path) {
        // Seed `attached_worktrees` with any pre-existing legacy scalar worktree before mutating scalar fields.
        meta.attached_worktrees = meta.all_attached_worktrees();
        let clean_br = trim_opt(branch).map(str::to_string);
        let clean_base = trim_opt(base_ref).map(str::to_string);
        let repo_canon = util::canonicalize(Path::new(&clean_repo)).unwrap_or_else(|_| PathBuf::from(&clean_repo));
        if let Some(slot) = meta.attached_worktrees.iter_mut().find(|item| {
            let c = util::canonicalize(Path::new(&item.repo_path)).unwrap_or_else(|_| PathBuf::from(&item.repo_path));
            c == repo_canon
        }) {
            slot.repo_path = clean_repo.clone();
            slot.worktree_path = wt.to_string();
            if clean_br.is_some() { slot.branch = clean_br.clone(); }
            if clean_base.is_some() { slot.base_ref = clean_base.clone(); }
        } else {
            meta.attached_worktrees.push(AttachedWorktree {
                repo_path: clean_repo.clone(),
                worktree_path: wt.to_string(),
                branch: clean_br.clone(),
                base_ref: clean_base.clone(),
            });
        }
        meta.repo_path = Some(clean_repo);
        meta.worktree_path = Some(wt.to_string());
        meta.use_worktree = true;
        if let Some(br) = clean_br { meta.branch = Some(br); }
        if let Some(base) = clean_base { meta.base_ref = Some(base); }
    } else if meta.effective_worktree_path().is_none() {
        // `edit_mode: direct` — record `repo_path` only when no git worktree is currently attached,
        // so inspecting/editing a direct directory never corrupts `(repo_path, worktree_path, branch)` of an active worktree.
        meta.repo_path = Some(clean_repo);
    }
    meta.updated_at = now;
    write_meta(root, &meta)
}

/// Binds a `chat-*` session's meta to `domain` when it is still unbound (`None` / empty / `all`): the in-turn carrier of
/// an Ask Zeno topic's workspace auto-binding (design lightweight-workspaces §3.3 出口二), merged into the chat session
/// at the end of the turn. `Ok(true)` when the meta now carries `domain`; `Err` when it is bound to another domain.
pub fn bind_chat_session_domain(root: &Path, session_id: &str, domain: &str) -> Result<bool> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    let _lock = session_lock(root, session_id)?;
    let Some(mut meta) = read_meta(root, session_id)? else { return Ok(false) };
    match meta.domain.as_deref().map(str::trim).filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case("all")) {
        Some(d) if d == domain => return Ok(true),
        Some(d) => return Err(format!("当前会话已绑定域 `{d}`，不能改绑到 `{domain}`（严禁串域）")),
        None => {}
    }
    meta.domain = Some(domain.to_string());
    meta.updated_at = iso_now();
    write_meta(root, &meta)?;
    Ok(true)
}

/// Clears one reclaimed worktree (or all worktree tracking when `reclaimed_worktree` is `None`) on a `chat-*` session.
pub fn clear_chat_session_worktree(root: &Path, session_id: &str, reclaimed_worktree: Option<&Path>) {
    if !valid_session_id(session_id) { return; }
    let Ok(_lock) = session_lock(root, session_id) else { return };
    let Ok(Some(mut meta)) = read_meta(root, session_id) else { return };
    if !meta.is_chat() { return; }
    meta.attached_worktrees = meta.all_attached_worktrees();
    if let Some(target_wt) = reclaimed_worktree {
        let target_canon = util::canonicalize(target_wt).unwrap_or_else(|_| target_wt.to_path_buf());
        meta.attached_worktrees.retain(|item| {
            let c = util::canonicalize(Path::new(&item.worktree_path))
                .unwrap_or_else(|_| PathBuf::from(&item.worktree_path));
            c != target_canon
        });
    } else {
        meta.attached_worktrees.clear();
    }
    if let Some(last) = meta.attached_worktrees.last().cloned() {
        meta.repo_path = Some(last.repo_path);
        meta.worktree_path = Some(last.worktree_path);
        meta.branch = last.branch;
        meta.base_ref = last.base_ref;
        meta.use_worktree = true;
    } else {
        meta.worktree_path = None;
        meta.branch = None;
        meta.use_worktree = false;
    }
    meta.updated_at = iso_now();
    let _ = write_meta(root, &meta);
}

/// Deletes `state/runner_sessions/chat-<chat_sid>` and its isolated scratch workspace on `chat::delete_session`
/// when no unreclaimed git worktrees remain attached to it.
pub fn delete_chat_runner_session_if_clean(root: &Path, chat_session_id: &str) {
    let slot_sid = format!("chat-{chat_session_id}");
    if !valid_session_id(&slot_sid) { return; }
    let has_live_wt = read_meta(root, &slot_sid)
        .ok()
        .flatten()
        .is_some_and(|m| !m.all_attached_worktrees().is_empty());
    if !has_live_wt {
        let _ = fs::remove_dir_all(session_dir(root, &slot_sid));
    }
    let ws = chat_workspace_dir(root, chat_session_id);
    if ws.is_dir() {
        let _ = fs::remove_dir_all(ws);
    }
}

/// Synchronous streaming turn execution for Ask Zeno conversations routed through built-in `TaskRunner` adapters
/// (`codex`, `opencode`). Reuses `SessionEventRecorder` with an in-memory event channel (zero disk polling),
/// `<worktree_root>/chat-<sid>` pre-authorization, an isolated per-chat scratch `cwd`, and native `--resume` handles.
#[allow(clippy::too_many_arguments)]
pub fn execute_chat_runner_turn(
    root: &Path,
    chat_session_id: &str,
    runner_id: &str,
    domain: &str,
    todo_id: Option<&str>,
    title: &str,
    model: &str,
    effort: &str,
    permission_mode: crate::brain::ChatPermissionMode,
    resume_session_id: Option<&str>,
    staged_dir: Option<&Path>,
    spawn_env: Option<(&str, &str)>,
    prompt: &str,
    cancel: &(dyn Fn() -> bool + Sync),
    on_event: &mut dyn FnMut(&session_events::SessionEvent),
) -> Result<TurnOutput> {
    let slot_session_id = format!("chat-{chat_session_id}");
    if !valid_session_id(&slot_session_id) {
        return Err("chat session_id 格式无效".into());
    }
    let dir = session_dir(root, &slot_session_id);
    fs::create_dir_all(dir.join("turns")).map_err(|e| format!("创建对话执行目录失败：{e}"))?;
    let isolated_ws = chat_workspace_dir(root, chat_session_id);
    fs::create_dir_all(&isolated_ws).map_err(|e| format!("创建对话隔离工作目录失败：{e}"))?;
    let isolated_ws_str = isolated_ws.to_string_lossy().into_owned();
    let root_str = root.to_string_lossy().into_owned();
    let now = iso_now();
    let resume_clean = resume_session_id.and_then(|s| trim_opt(Some(s))).map(str::to_string);
    let meta = {
        let _lock = session_lock(root, &slot_session_id)?;
        let mut prev = read_meta(root, &slot_session_id)?.unwrap_or_else(|| ManagedSessionMeta {
            session_id: slot_session_id.clone(),
            runner_id: runner_id.into(),
            workspace_path: isolated_ws_str.clone(),
            repo_path: None,
            worktree_path: None,
            attached_worktrees: Vec::new(),
            workspace_kind: crate::task_session::SESSION_DIR.into(),
            design_only: false,
            use_worktree: false,
            actor_mode: Some("chat".into()),
            chat_session_id: Some(chat_session_id.to_string()),
            domain: Some(domain.into()),
            todo_id: todo_id.map(str::to_string),
            proposal_id: None,
            initial_user_text: None,
            inputs_dir: None,
            base_ref: None,
            branch: None,
            title: title.into(),
            provider: Some(runner_id.into()),
            model: None,
            model_options: BTreeMap::new(),
            native_session_id: None,
            state: SessionState::Running,
            active_pid: Some(std::process::id()),
            turn_count: 0,
            started_at: now.clone(),
            updated_at: now.clone(),
            error: None,
            release_ok: false,
        });
        if resume_clean.is_none() && (prev.workspace_path.trim().is_empty() || prev.workspace_path == root_str) {
            prev.workspace_path = isolated_ws_str;
        }
        let mut opts = BTreeMap::new();
        if !effort.trim().is_empty() {
            let e = effort.trim().to_string();
            opts.insert("effort".into(), e.clone());
            opts.insert("reasoningEffort".into(), e.clone());
            opts.insert("variant".into(), e);
        }
        let next_turn = prev.turn_count.saturating_add(1);
        let updated = ManagedSessionMeta {
            runner_id: runner_id.into(),
            provider: Some(runner_id.into()),
            actor_mode: Some("chat".into()),
            chat_session_id: Some(chat_session_id.to_string()),
            domain: Some(domain.into()),
            todo_id: todo_id.map(str::to_string).or(prev.todo_id),
            title: if title.trim().is_empty() { prev.title } else { title.into() },
            design_only: permission_mode == crate::brain::ChatPermissionMode::Review,
            inputs_dir: staged_dir.map(|p| p.to_string_lossy().into_owned()),
            model: trim_opt(Some(model)).map(str::to_string),
            model_options: opts,
            native_session_id: resume_clean,
            state: SessionState::Running,
            active_pid: Some(std::process::id()),
            turn_count: next_turn,
            updated_at: now,
            error: None,
            ..prev
        };
        let _ = fs::remove_file(turn_cancel_path(root, &slot_session_id, next_turn));
        write_meta(root, &updated)?;
        updated
    };
    let mut transient_env = BTreeMap::new();
    if let Some((nonce, url)) = spawn_env {
        transient_env.insert(crate::chat_spawns::ENV_SPAWN_NONCE.into(), nonce.to_string());
        transient_env.insert(crate::chat_spawns::ENV_SPAWN_URL.into(), url.to_string());
    }
    let turn = meta.turn_count.max(1);
    let (stdout_log, stderr_log) = turn_log_paths(root, &slot_session_id, turn);
    let (tx, rx) = std::sync::mpsc::channel::<session_events::SessionEvent>();
    let recorder = Arc::new(SessionEventRecorder::with_listener(
        root,
        &slot_session_id,
        turn,
        runner_id,
        &stdout_log,
        Some(Arc::new(move |ev| {
            let _ = tx.send(ev.clone());
        })),
    ));
    let wt_slot = (!meta.design_only).then(|| {
        let s = worktree_mgr::session_worktree_slot(root, &slot_session_id);
        let _ = fs::create_dir_all(&s);
        s
    });
    let cancel_path = turn_cancel_path(root, &slot_session_id, turn);

    let res = std::thread::scope(|scope| {
        let rec = Arc::clone(&recorder);
        let m_ref = &meta;
        let sl_ref = &stdout_log;
        let el_ref = &stderr_log;
        let env_ref = (!transient_env.is_empty()).then_some(&transient_env);
        let handle = scope.spawn(move || match runner_id {
            "codex" => codex::execute_turn_with_env(root, m_ref, prompt, sl_ref, el_ref, &rec, env_ref),
            "opencode" => opencode::execute_turn_with_env(root, m_ref, prompt, sl_ref, el_ref, &rec, env_ref),
            other => Err(format!("不支持的对话任务执行器：{other}")),
        });
        while !handle.is_finished() {
            if cancel() && !cancel_path.exists() {
                if let Some(p) = cancel_path.parent() { let _ = fs::create_dir_all(p); }
                let _ = util::atomic_write(&cancel_path, b"1");
            }
            if let Ok(first) = rx.recv_timeout(std::time::Duration::from_millis(35)) {
                if first.turn == turn { on_event(&first); }
                for ev in rx.try_iter() {
                    if ev.turn == turn { on_event(&ev); }
                }
            }
        }
        let out = handle.join().unwrap_or_else(|_| Err("chat task runner panicked".into()));
        recorder.finish_turn(out.as_ref().is_ok_and(|o| o.ok), None);
        for ev in rx.try_iter() {
            if ev.turn == turn { on_event(&ev); }
        }
        out
    });

    if let Some(s) = &wt_slot {
        let _ = fs::remove_dir(s);
    }
    if let Ok(_lock) = session_lock(root, &slot_session_id)
        && let Ok(Some(mut fresh)) = read_meta(root, &slot_session_id)
    {
        fresh.active_pid = None;
        fresh.inputs_dir = None;
        fresh.updated_at = iso_now();
        match &res {
            Ok(out) => {
                if let Some(nsid) = trim_opt(out.native_session_id.as_deref()) {
                    fresh.native_session_id = Some(nsid.into());
                }
                fresh.state = if out.cancelled { SessionState::Cancelled } else if out.ok { SessionState::Completed } else { SessionState::Failed };
                fresh.error = out.error.clone();
            }
            Err(e) => {
                fresh.state = SessionState::Failed;
                fresh.error = Some(e.clone());
            }
        }
        let _ = write_meta(root, &fresh);
    }
    res
}

/// Appends a follow-up turn to an idle/completed managed CLI session and launches a detached worker.
pub fn send_followup(root: &Path, session_id: &str, message: &str) -> Result<Value> {
    send_followup_with_meta(root, session_id, message, FollowupMeta::default())
}

/// [`send_followup`] with the display text, attachments, author and release authorization of this turn.
pub fn send_followup_with_meta(root: &Path, session_id: &str, prompt_for_runner: &str, followup: FollowupMeta) -> Result<Value> {
    let raw = prompt_for_runner.trim();
    if raw.is_empty() { return Err("消息内容不能为空".into()); }
    let shown = followup.display.map(|d| providers::redact_secrets(d.trim())).filter(|d| !d.is_empty()).unwrap_or_else(|| providers::redact_secrets(raw));
    let _lock = session_lock(root, session_id)?;
    let mut meta = read_meta(root, session_id)?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
    // A Running session may only be re-kicked once its worker is provably gone: pid recorded and dead,
    // or no pid yet and the spawn grace expired. A fresh kick (pid still None) must not get a second worker.
    if meta.state == SessionState::Running && !worker_gone(&meta) { return Err("会话仍在运行，无法并发发送跟进消息".into()); }
    meta.turn_count += 1;
    let turn = meta.turn_count;
    // Follow-up after a design-only turn switches to execution mode so rework / approval can edit files.
    if meta.design_only { meta.design_only = false; }
    meta.release_ok = followup.release_ok;
    meta.state = SessionState::Running;
    meta.active_pid = None;
    meta.error = None;
    meta.updated_at = iso_now();
    let _ = fs::remove_file(turn_cancel_path(root, session_id, turn));
    super::write_turn_prompts(&turn_prompt_path(root, session_id, turn), &turn_raw_prompt_path(root, session_id, turn), raw)?;
    util::atomic_write(&turn_display_path(root, session_id, turn), shown.as_bytes())?;
    append_message_with_meta(root, session_id, "user", &shown, Some(turn), followup.inputs, followup.via)?;
    write_meta(root, &meta)?;
    drop(_lock);
    if let Err(e) = kick_worker(root, session_id) {
        let _ = fs::remove_file(turn_raw_prompt_path(root, session_id, turn));
        if let Ok(_lock) = session_lock(root, session_id) {
            let mut failed = read_meta(root, session_id).ok().flatten().unwrap_or(meta);
            failed.state = SessionState::Failed;
            failed.active_pid = None;
            failed.error = Some(e.clone());
            failed.updated_at = iso_now();
            let _ = write_meta(root, &failed);
        }
        return Err(e);
    }
    Ok(json!({"ok": true, "session_id": session_id, "turn": turn}))
}

/// Polls `meta.json` of a managed CLI session (performing dead-PID / spawn-grace fail-closed recovery) without
/// reading or parsing `events.jsonl` or `messages.jsonl`.
pub fn poll_meta_only(root: &Path, session_id: &str) -> Result<ManagedSessionMeta> {
    let mut meta = read_meta(root, session_id)?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
    if meta.state == SessionState::Running {
        let dead_pid = meta.active_pid.is_some_and(|pid| !pid_alive(pid));
        let stale_spawn = !cfg!(test) && spawn_grace_expired(&meta);
        if (dead_pid || stale_spawn)
            && let Ok(_lock) = session_lock(root, session_id)
            && let Ok(Some(mut fresh)) = read_meta(root, session_id)
        {
            if fresh.state == SessionState::Running
                // Re-check under the lock with the grace: a follow-up may have just re-kicked (pid None, fresh updated_at).
                && worker_gone(&fresh)
            {
                fresh.state = SessionState::Failed;
                fresh.active_pid = None;
                fresh.error = Some(if dead_pid {
                    "后台执行进程已异常退出".into()
                } else {
                    "后台执行 worker 未能在预期时间内启动".into()
                });
                fresh.updated_at = iso_now();
                let _ = write_meta(root, &fresh);
                meta = fresh;
            } else {
                meta = fresh;
            }
        }
    }
    Ok(meta)
}

/// Polls the status of a managed CLI session, fail-closed on crashed worker PIDs.
pub fn poll_status(root: &Path, session_id: &str, messages: usize) -> Result<SessionSnapshot> {
    let meta = poll_meta_only(root, session_id)?;
    let progress = session_events::summarize_progress(root, &meta);
    let resolved_wt = meta.effective_worktree_path();
    Ok(SessionSnapshot {
        state: meta.state,
        started_at: Some(meta.started_at),
        updated_at: Some(meta.updated_at),
        messages: read_messages(root, session_id, messages),
        link: None,
        provider: meta.provider,
        model: meta.model,
        branch: meta.branch,
        worktree_path: resolved_wt,
        error: meta.error,
        progress: Some(progress),
    })
}

/// When a follow-up turn (`turn > 1`) executes without an established `native_session_id` (e.g. Turn 1 was stopped or
/// failed before emitting a thread/session handle, or the CLI adapter is stateless), prepends Turn 1's full prompt
/// (task, untrusted background, `inputs/`, `zeno-mcp` lead, and rules) plus any prior turn transcript so the runner
/// retains full Todo context.
fn build_unresumed_turn_prompt(root: &Path, session_id: &str, turn: u32, current_prompt: &str) -> String {
    let Ok(base_prompt) = fs::read_to_string(turn_prompt_path(root, session_id, 1)) else {
        return current_prompt.to_string();
    };
    let base_trimmed = base_prompt.trim();
    if base_trimmed.is_empty() {
        return current_prompt.to_string();
    }
    let existing = read_messages(root, session_id, 200);
    let en = runtime::locale(root) == crate::i18n::Locale::En;
    let mut history_lines: Vec<String> = Vec::new();
    for t in 1..turn {
        if t > 1
            && let Ok(p) = fs::read_to_string(turn_prompt_path(root, session_id, t))
            && !p.trim().is_empty()
        {
            if en {
                history_lines.push(format!("### Turn {t} (owner)\n{}", p.trim()));
            } else {
                history_lines.push(format!("### 第 {t} 轮（主人）\n{}", p.trim()));
            }
        }
        if let Some(asst) = existing.iter().find(|m| m.role == "assistant" && m.turn == Some(t))
            && !asst.text.trim().is_empty()
        {
            if en {
                history_lines.push(format!("### Turn {t} (assistant)\n{}", asst.text.trim()));
            } else {
                history_lines.push(format!("### 第 {t} 轮（助手）\n{}", asst.text.trim()));
            }
        }
    }
    let mut out = base_trimmed.to_string();
    if !history_lines.is_empty() {
        if en {
            out.push_str("\n\n## Prior turn transcript (reconstructed because no native resume handle was established)\n");
        } else {
            out.push_str("\n\n## 前序对话记录（因首轮未建立原生会话句柄，已自动补齐上下文）\n");
        }
        out.push_str(&history_lines.join("\n\n"));
    }
    if en {
        out.push_str(&format!(
            "\n\n## Owner's latest follow-up (turn {turn}; respond to this instruction using the context above)\n{}",
            current_prompt.trim()
        ));
    } else {
        out.push_str(&format!(
            "\n\n## 主人最新跟进指令（第 {turn} 轮，请基于上方背景与前序记录直接响应本轮指令）\n{}",
            current_prompt.trim()
        ));
    }
    out
}

/// `zeno-event-router --mode runner-worker --session <id>`: executes the latest turn and records results.
pub fn run_worker(root: &Path, session_id: &str) -> Result<Value> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    let meta = {
        let _lock = session_lock(root, session_id)?;
        let Some(mut m) = read_meta(root, session_id)? else {
            return Err(format!("未找到任务会话：{session_id}"));
        };
        if m.state != SessionState::Running {
            return Ok(json!({
                "ok": m.state == SessionState::Completed,
                "session_id": session_id,
                "state": m.state.as_str(),
                "skipped": true,
            }));
        }
        m.active_pid = Some(std::process::id());
        m.updated_at = iso_now();
        write_meta(root, &m)?;
        m
    };
    let turn = meta.turn_count.max(1);
    let started = std::time::Instant::now();
    let prompt = super::take_turn_prompt(&turn_prompt_path(root, session_id, turn), &turn_raw_prompt_path(root, session_id, turn))?;
    let (stdout_log, stderr_log) = turn_log_paths(root, session_id, turn);
    let recorder = Arc::new(SessionEventRecorder::new(root, session_id, turn, &meta.runner_id, &stdout_log));
    let display_from_disk = fs::read_to_string(turn_display_path(root, session_id, turn))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let shown_prompt: &str = if let Some(ref d) = display_from_disk {
        d.as_str()
    } else if turn == 1 {
        meta.initial_user_text.as_deref().unwrap_or(&prompt)
    } else {
        &prompt
    };
    recorder.emit_turn_start(shown_prompt);
    let effective_prompt = if turn > 1 && trim_opt(meta.native_session_id.as_deref()).is_none() {
        build_unresumed_turn_prompt(root, session_id, turn, &prompt)
    } else {
        prompt.clone()
    };
    let slot_dir = (!meta.design_only
        && meta.domain.as_deref().is_some_and(|d| !d.trim().is_empty() && !d.eq_ignore_ascii_case("all")))
    .then(|| {
        let dir = worktree_mgr::session_worktree_slot(root, session_id);
        let _ = fs::create_dir_all(&dir);
        dir
    });
    let res = match meta.runner_id.as_str() {
        "codex" => codex::execute_turn(root, &meta, &effective_prompt, &stdout_log, &stderr_log, &recorder),
        "claude" => claude::execute_turn(root, &meta, &effective_prompt, &stdout_log, &stderr_log, &recorder),
        "opencode" => opencode::execute_turn(root, &meta, &effective_prompt, &stdout_log, &stderr_log, &recorder),
        "agy" => agy::execute_turn(root, &meta, &effective_prompt, &stdout_log, &stderr_log, &recorder),
        "fast" => fast::execute_turn(root, &meta, &effective_prompt, &recorder),
        other => Err(format!("不支持的托管 CLI 执行器：{other}")),
    };
    if let Some(dir) = &slot_dir {
        // Non-recursive remove_dir only deletes the slot when empty (no worktree was checked out during the turn).
        let _ = fs::remove_dir(dir);
    }
    let duration_secs = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    if let Ok(ref out) = res && (out.usage.calls > 0 || out.usage.is_known()) {
        let (engine_label, provider_label): (&str, String) = if meta.runner_id == "fast" {
            ("fast_brain", fast::configured_provider_id(root))
        } else {
            ("local_cli", meta.runner_id.clone())
        };
        let model_label = out
            .resolved_model
            .as_deref()
            .or(meta.model.as_deref())
            .filter(|m| !m.trim().is_empty())
            .unwrap_or(&meta.runner_id);
        crate::usage::record(
            root,
            crate::usage::UsageRow {
                kind: if meta.todo_id.is_some() { "workbench" } else { "task_session" },
                domain: meta.domain.as_deref().unwrap_or("all"),
                session: Some(&meta.session_id),
                event_id: meta.todo_id.as_deref().or(meta.proposal_id.as_deref()),
                engine: engine_label,
                provider: &provider_label,
                model: model_label,
                ok: out.ok && !out.cancelled,
                duration_seconds: Some(duration_secs),
                usage: &out.usage,
            },
        );
    }

    let _lock = session_lock(root, session_id)?;
    let mut fresh = read_meta(root, session_id)?.unwrap_or(meta);
    if fresh.turn_count != turn {
        // An `interrupt: true` follow-up already stopped `turn` and advanced this session to `turn + 1`:
        // finish `turn`'s event recorder without clobbering the newer turn's Running state!
        recorder.finish_turn(true, None);
        return Ok(json!({
            "ok": false,
            "session_id": session_id,
            "state": fresh.state.as_str(),
            "superseded": true,
        }));
    }
    let was_cancelled = is_turn_cancelled(root, session_id, turn);
    fresh.active_pid = None;
    fresh.updated_at = iso_now();
    match res {
        Ok(out) if out.cancelled || was_cancelled => {
            if let Some(nsid) = trim_opt(out.native_session_id.as_deref()) {
                fresh.native_session_id = Some(nsid.into());
            }
            ensure_cancelled_reply(root, session_id, turn, out.assistant_text.as_deref());
            fresh.state = SessionState::Cancelled;
            fresh.error = None;
        }
        Ok(out) => {
            if let Some(nsid) = trim_opt(out.native_session_id.as_deref()) {
                fresh.native_session_id = Some(nsid.into());
            }
            if let Some(text) = trim_opt(out.assistant_text.as_deref()) {
                let _ = append_message_with_meta(root, session_id, "assistant", text, Some(turn), &[], None);
            }
            if out.ok {
                fresh.state = SessionState::Completed;
                fresh.error = None;
            } else {
                fresh.state = SessionState::Failed;
                fresh.error = out.error.or_else(|| Some("执行器返回失败".into()));
            }
        }
        Err(_) if was_cancelled => {
            ensure_cancelled_reply(root, session_id, turn, None);
            fresh.state = SessionState::Cancelled;
            fresh.error = None;
        }
        Err(e) => {
            fresh.state = SessionState::Failed;
            fresh.error = Some(redact(&e, 320));
        }
    }
    recorder.finish_turn(
        fresh.state == SessionState::Completed || fresh.state == SessionState::Cancelled,
        fresh.error.as_deref(),
    );
    write_meta(root, &fresh)?;
    let out_state = fresh.state;
    let out_error = fresh.error.clone();
    drop(_lock);
    crate::sessions::on_managed_turn_finished(root, &fresh);
    Ok(json!({
        "ok": out_state == SessionState::Completed,
        "session_id": session_id,
        "state": out_state.as_str(),
        "error": out_error,
    }))
}

fn stopped_marker(root: &Path) -> &'static str {
    match runtime::locale(root) {
        crate::i18n::Locale::En => "(Stopped)",
        crate::i18n::Locale::ZhCn => "（已停止）",
    }
}

/// Ensures 1:1 user/assistant message pairing when a turn is stopped mid-run, preserving any partial reply.
fn ensure_cancelled_reply(root: &Path, session_id: &str, turn: u32, partial: Option<&str>) {
    let existing = read_messages(root, session_id, 200);
    if existing.iter().any(|m| m.role == "assistant" && m.turn == Some(turn)) {
        return;
    }
    if existing.iter().all(|m| m.turn.is_none()) {
        let user_n = existing.iter().filter(|m| m.role == "user").count();
        let asst_n = existing.iter().filter(|m| m.role == "assistant").count();
        if asst_n >= user_n && user_n > 0 {
            return;
        }
    }
    let marker = stopped_marker(root);
    // The prediction of a stopped turn is void, and an unfinished block would swallow the marker.
    let partial = partial.map(|p| crate::next_input::extract(p).0);
    let text = match trim_opt(partial.as_deref()) {
        Some(p) if p.ends_with(marker) => p.to_string(),
        Some(p) => format!("{p}\n\n{marker}"),
        None => marker.to_string(),
    };
    let _ = append_message_with_meta(root, session_id, "assistant", &text, Some(turn), &[], None);
}

/// Stops the currently running turn of a managed CLI session, preserving partial output and native session resume state.
pub fn stop_session(root: &Path, session_id: &str) -> Result<Value> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    let (turn, pid) = {
        let _lock = session_lock(root, session_id)?;
        let meta = read_meta(root, session_id)?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
        if meta.state != SessionState::Running {
            return Ok(json!({
                "ok": true,
                "stopped": false,
                "session_id": session_id,
                "state": meta.state.as_str(),
            }));
        }
        let turn = meta.turn_count.max(1);
        let _ = fs::remove_file(turn_raw_prompt_path(root, session_id, turn));
        let cancel_file = turn_cancel_path(root, session_id, turn);
        if let Some(p) = cancel_file.parent() { let _ = fs::create_dir_all(p); }
        let _ = util::atomic_write(&cancel_file, b"1");
        (turn, meta.active_pid)
    };

    if pid.is_some_and(pid_alive) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1200);
        while std::time::Instant::now() < deadline {
            if read_meta(root, session_id).ok().flatten().is_some_and(|m| m.state != SessionState::Running) {
                return Ok(json!({
                    "ok": true,
                    "stopped": true,
                    "session_id": session_id,
                    "turn": turn,
                    "state": SessionState::Cancelled.as_str(),
                }));
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }

    if let Some(p) = pid && pid_alive(p) {
        crate::platform::terminate_pid_tree(p);
    }

    let _lock = session_lock(root, session_id)?;
    if let Some(mut fresh) = read_meta(root, session_id)? && fresh.state == SessionState::Running {
        ensure_cancelled_reply(root, session_id, turn, None);
        fresh.state = SessionState::Cancelled;
        fresh.active_pid = None;
        fresh.error = None;
        fresh.updated_at = iso_now();
        write_meta(root, &fresh)?;
    }
    Ok(json!({
        "ok": true,
        "stopped": true,
        "session_id": session_id,
        "turn": turn,
        "state": SessionState::Cancelled.as_str(),
    }))
}
