//! Background CLI session host (`ManagedCliHost`) for standalone CLI runners (`codex`, `opencode`, `agy`).
//! Session metadata, normalized messages and events live in the database (`session_store::runner`); the files of each turn
//! (prompts, logs, temporary CLI configs, the stop marker) in `state/runner_sessions/<session_id>/turns/`. Each turn runs
//! in a detached `zeno-event-router --mode runner-worker --session <id>` process.
use super::{
    FollowupMeta, RUNNER_STRIP_ENV, SessionMessage, SessionSnapshot, SessionState, StartSessionRequest,
    StartSessionResult, agy, claude, codex,
    events::{self as session_events, SessionEventRecorder},
    fast, opencode,
    transport_retry::{self, RetryOptions},
    trim_opt, valid_session_id, worktree_mgr,
};
use crate::{
    brain::providers,
    chat_attachments::reply_images,
    events::{self, redact},
    runtime,
    session_store::runner::{self as store, SessionTx},
    util::{self, Result, iso_now},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, OpenOptions},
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
    pub fn all_attached_worktrees(&self) -> Vec<AttachedWorktree> { self.attached_by(&canonical) }

    /// Whether a worktree is attached at all; does not touch the disk.
    fn has_attached_worktree(&self) -> bool { !self.attached_by(&|p| PathBuf::from(p)).is_empty() }

    fn attached_by(&self, canon: &dyn Fn(&str) -> PathBuf) -> Vec<AttachedWorktree> {
        let mut out = self.attached_worktrees.clone();
        if let (Some(rp), Some(wt)) = (
            self.repo_path.as_deref().and_then(|s| trim_opt(Some(s))),
            self.worktree_path
                .clone()
                .or_else(|| self.use_worktree.then(|| self.workspace_path.clone()))
                .and_then(|s| trim_opt(Some(&s)).map(str::to_string)),
        ) {
            let wt_canon = canon(&wt);
            if !out.iter().any(|item| canon(&item.worktree_path) == wt_canon) {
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

fn canonical(path: &str) -> PathBuf { util::canonicalize(Path::new(path)).unwrap_or_else(|_| PathBuf::from(path)) }

/// Canonical paths of a session, looked up before the transaction that compares them (it must not touch the disk). A path
/// stored by another process in between stands for itself.
struct Canon(HashMap<String, PathBuf>);

impl Canon {
    fn of(meta: Option<&ManagedSessionMeta>, more: &str) -> Self {
        let mut paths = vec![more.to_string()];
        if let Some(m) = meta {
            paths.push(m.workspace_path.clone());
            paths.extend(m.worktree_path.clone());
            paths.extend(m.attached_worktrees.iter().flat_map(|w| [w.repo_path.clone(), w.worktree_path.clone()]));
        }
        Self(paths.into_iter().map(|p| { let c = canonical(&p); (p, c) }).collect())
    }

    fn get(&self, path: &str) -> PathBuf { self.0.get(path).cloned().unwrap_or_else(|| PathBuf::from(path)) }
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

pub(crate) fn turn_prompt_path(root: &Path, session_id: &str, turn: u32) -> PathBuf { session_dir(root, session_id).join("turns").join(format!("turn-{turn}.prompt")) }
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

pub fn read_meta(root: &Path, session_id: &str) -> Result<Option<ManagedSessionMeta>> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    store::meta(root, session_id)
}

/// The newest `limit` messages, oldest first. A store error reads as no messages; ask [`store::messages`] where that would
/// be a wrong answer.
pub fn read_messages(root: &Path, session_id: &str, limit: usize) -> Vec<SessionMessage> {
    store::messages(root, session_id, Some(limit)).unwrap_or_default()
}

/// A message as it is stored: secrets redacted, the `zeno-next` block of a reply taken out. `None` when nothing is left.
pub(crate) fn new_message(role: &str, text: &str, turn: u32, inputs: &[crate::task_session::InputRef], via: Option<&str>) -> Option<SessionMessage> {
    let cleaned = providers::redact_secrets(text.trim());
    let (text, next) = if role == "assistant" { crate::next_input::extract(&cleaned) } else { (cleaned, None) };
    if text.is_empty() && inputs.is_empty() && next.is_none() { return None; }
    Some(SessionMessage { role: role.into(), text, turn: Some(turn), inputs: inputs.to_vec(), via: via.map(str::to_string), at: Some(iso_now()), next, images: vec![], editable: false, steer: false })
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
    if let Some(res) = super::resident::kick(root, session_id) { return res; }
    let exe = runtime::binary("zeno-event-router")?;
    let log_dir = session_dir(root, session_id);
    fs::create_dir_all(&log_dir).map_err(|e| e.to_string())?;
    let open = |name: &str| OpenOptions::new().create(true).append(true).open(log_dir.join(name)).map_err(|e| e.to_string());
    let mut env = runtime::environment(root);
    runtime::strip_env(&mut env, RUNNER_STRIP_ENV);
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--root", &root.to_string_lossy(), "--mode", "runner-worker", "--session", session_id])
        .current_dir(root).env_clear().envs(env).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(open("worker.out.log")?)).stderr(std::process::Stdio::from(open("worker.err.log")?));
    let mut child = crate::platform::spawn_detached(&mut cmd).map_err(|e| format!("启动任务执行 worker 失败：{e}"))?;
    let pid = child.id();
    std::thread::spawn(move || { let _ = child.wait(); });
    events::log(root, &format!("Runner worker started for {session_id} (pid {pid})"));
    Ok(())
}

/// Writes the files a turn starts from. The prompt comes last: [`run_worker`] takes its presence as "this turn is ready".
fn write_turn_files(root: &Path, session_id: &str, turn: u32, raw_prompt: &str, shown: &str) -> Result<()> {
    util::atomic_write(&turn_display_path(root, session_id, turn), shown.as_bytes())?;
    super::write_turn_prompts(&turn_prompt_path(root, session_id, turn), &turn_raw_prompt_path(root, session_id, turn), raw_prompt).map(|_| ())
}

/// Closes a claimed turn whose worker never started, so that the session takes the next message.
fn fail_unstarted_turn(root: &Path, session_id: &str, turn: u32, error: &str) {
    let _ = fs::remove_file(turn_raw_prompt_path(root, session_id, turn));
    let res = store::update_meta(root, session_id, |m| {
        if m.state == SessionState::Running && m.turn_count == turn {
            m.state = SessionState::Failed;
            m.active_pid = None;
            m.error = Some(error.to_string());
            m.updated_at = iso_now();
        }
        Ok(())
    });
    if let Err(e) = res { events::log_error(root, &format!("turn {turn} of {session_id} could not be closed: {}", redact(&e, 240))); }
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
    // Nobody knows the id yet: files first, then the session with its first message.
    let first = new_message("user", &first_user_msg, 1, &req.turn_inputs, req.via.as_deref());
    let init_res = write_turn_files(root, &session_id, 1, raw_prompt, &first_user_msg).and_then(|_| store::create(root, &meta, first.as_slice()));
    if let Err(e) = init_res {
        let _ = fs::remove_dir_all(&dir);
        rollback_wt();
        return Err(e);
    }
    if let Err(e) = kick_worker(root, &session_id) {
        fail_unstarted_turn(root, &session_id, 1, &e);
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
    store::update_meta(root, session_id, |meta| {
        if let Some(next) = model { meta.model = next; }
        if let Some(next) = model_options { meta.model_options = next; }
        Ok(())
    }).map(|_| ())
}

/// Records or updates the external read-only `inputs/` directory on an existing managed CLI session (e.g. when the
/// first screenshot or attachment is added on a follow-up turn of a worktree session).
pub fn update_session_inputs_dir(root: &Path, session_id: &str, inputs_dir: &str) -> Result<()> {
    let clean = inputs_dir.trim();
    if clean.is_empty() { return Ok(()); }
    store::update_meta(root, session_id, |meta| { meta.inputs_dir = Some(clean.into()); Ok(()) }).map(|_| ())
}

/// Initial context supplied by `zeno-mcp` when lazily creating the runner session of an Ask Zeno chat (`claude` / `agy`).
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
    let Some(clean_repo) = trim_opt(Some(repo_path)).map(str::to_string) else { return Ok(()) };
    let now = iso_now();
    let seen = read_meta(root, session_id)?;
    let canon = Canon::of(seen.as_ref(), &clean_repo);
    let new = match (&seen, chat_init) {
        (None, Some(init)) => {
            let ws_dir = chat_workspace_dir(root, init.chat_session_id);
            let _ = fs::create_dir_all(&ws_dir);
            Some(ManagedSessionMeta {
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
            })
        }
        _ => None,
    };
    store::update(root, session_id, new, |s| {
        let meta = &mut s.meta;
        if let Some(wt) = trim_opt(worktree_path) {
            // Seed `attached_worktrees` with any pre-existing legacy scalar worktree before mutating scalar fields.
            meta.attached_worktrees = meta.attached_by(&|p| canon.get(p));
            let clean_br = trim_opt(branch).map(str::to_string);
            let clean_base = trim_opt(base_ref).map(str::to_string);
            let repo_canon = canon.get(&clean_repo);
            if let Some(slot) = meta.attached_worktrees.iter_mut().find(|item| canon.get(&item.repo_path) == repo_canon) {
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
        Ok(())
    }).map(|_| ())
}

/// Binds a `chat-*` session's meta to `domain` when it is still unbound (`None` / empty / `all`): the in-turn carrier of
/// an Ask Zeno topic's workspace auto-binding (design lightweight-workspaces §3.3 出口二), merged into the chat session
/// at the end of the turn. `Ok(true)` when the meta now carries `domain`; `Err` when it is bound to another domain.
pub fn bind_chat_session_domain(root: &Path, session_id: &str, domain: &str) -> Result<bool> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    let bound = store::update_meta(root, session_id, |meta| {
        match meta.domain.as_deref().map(str::trim).filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case("all")) {
            Some(d) if d == domain => return Ok(true),
            Some(d) => return Err(format!("当前会话已绑定域 `{d}`，不能改绑到 `{domain}`（严禁串域）")),
            None => {}
        }
        meta.domain = Some(domain.to_string());
        meta.updated_at = iso_now();
        Ok(true)
    })?;
    Ok(bound.unwrap_or(false))
}

/// Clears one reclaimed worktree (or all worktree tracking when `reclaimed_worktree` is `None`) on a `chat-*` session.
pub fn clear_chat_session_worktree(root: &Path, session_id: &str, reclaimed_worktree: Option<&Path>) {
    if !valid_session_id(session_id) { return; }
    let res = store::meta(root, session_id).and_then(|seen| {
        let target = reclaimed_worktree.map(|wt| wt.to_string_lossy().into_owned());
        let canon = Canon::of(seen.as_ref(), target.as_deref().unwrap_or(""));
        store::update_meta(root, session_id, |meta| {
            if !meta.is_chat() { return Ok(()); }
            meta.attached_worktrees = match &target {
                Some(target) => {
                    let gone = canon.get(target);
                    meta.attached_by(&|p| canon.get(p)).into_iter().filter(|item| canon.get(&item.worktree_path) != gone).collect()
                }
                None => vec![],
            };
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
            Ok(())
        })
    });
    if let Err(e) = res { events::log_warn(root, &format!("reclaimed worktree still recorded on {session_id}: {}", redact(&e, 240))); }
}

/// Deletes the session `chat-<chat_sid>`, its files and its isolated scratch workspace on `chat::delete_session` when no
/// unreclaimed git worktrees remain attached to it. A store error keeps the session and its files: they may be all that
/// still names a worktree. Opens its own write transaction, so never call it inside one.
pub fn delete_chat_runner_session_if_clean(root: &Path, chat_session_id: &str) {
    let slot_sid = format!("chat-{chat_session_id}");
    if !valid_session_id(&slot_sid) { return; }
    match store::delete_if(root, &slot_sid, |m| !m.has_attached_worktree()) {
        Ok(true) => { let _ = fs::remove_dir_all(session_dir(root, &slot_sid)); }
        Ok(false) => {}
        Err(e) => events::log_error(root, &format!("runner session of a deleted chat kept ({slot_sid}): {}", redact(&e, 240))),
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
    dispatch_env: Option<(&str, &str)>,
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
    // The row exists before the recorder's first event, which would not be stored without it.
    let new = ManagedSessionMeta {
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
    };
    let mut opts = BTreeMap::new();
    if !effort.trim().is_empty() {
        let e = effort.trim().to_string();
        opts.insert("effort".into(), e.clone());
        opts.insert("reasoningEffort".into(), e.clone());
        opts.insert("variant".into(), e);
    }
    let meta = store::update(root, &slot_session_id, Some(new), |s| {
        let mut prev = std::mem::take(&mut s.meta);
        if resume_clean.is_none() && (prev.workspace_path.trim().is_empty() || prev.workspace_path == root_str) {
            prev.workspace_path = isolated_ws_str;
        }
        s.meta = ManagedSessionMeta {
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
            turn_count: prev.turn_count.saturating_add(1),
            updated_at: now,
            error: None,
            ..prev
        };
        Ok(s.meta.clone())
    })?.ok_or_else(|| format!("未找到任务会话：{slot_session_id}"))?;
    let _ = fs::remove_file(turn_cancel_path(root, &slot_session_id, meta.turn_count));
    let mut transient_env = BTreeMap::new();
    if let Some((nonce, url)) = dispatch_env {
        transient_env.insert(crate::dispatch::turns::ENV_NONCE.into(), nonce.to_string());
        transient_env.insert(crate::dispatch::turns::ENV_URL.into(), url.to_string());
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
        let handle = scope.spawn(move || transport_retry::execute_turn_with_retry(
            root, m_ref, turn, prompt, Some(el_ref), &rec, RetryOptions::chat(), || is_turn_cancelled(root, &m_ref.session_id, turn),
            |m, p, err_log| match runner_id {
                "codex" => codex::execute_turn_with_env(root, m, p, sl_ref, err_log.unwrap_or(el_ref), &rec, env_ref),
                "opencode" => opencode::execute_turn_with_env(root, m, p, sl_ref, err_log.unwrap_or(el_ref), &rec, env_ref),
                other => Err(format!("不支持的对话任务执行器：{other}")),
            },
        ).result);
        while !handle.is_finished() {
            if cancel() && !cancel_path.exists() {
                if let Some(p) = cancel_path.parent() { let _ = fs::create_dir_all(p); }
                let _ = util::atomic_write(&cancel_path, b"1");
            }
            if let Ok(first) = rx.recv_timeout(std::time::Duration::from_millis(35)) {
                if first.turn == turn { on_event(&first); }
                for ev in rx.try_iter() { if ev.turn == turn { on_event(&ev); } }
            }
        }
        let out = handle.join().unwrap_or_else(|_| Err("chat task runner panicked".into()));
        recorder.finish_turn(out.as_ref().is_ok_and(|o| o.ok), None);
        for ev in rx.try_iter() { if ev.turn == turn { on_event(&ev); } }
        out
    });

    if let Some(s) = &wt_slot {
        let _ = fs::remove_dir(s);
    }
    let saved = store::update_meta(root, &slot_session_id, |fresh| {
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
        Ok(())
    });
    if let Err(e) = saved { events::log_error(root, &format!("end of the turn of {slot_session_id} not stored: {}", redact(&e, 240))); }
    res
}

/// Appends a follow-up turn to an idle/completed managed CLI session and launches a detached worker.
pub fn send_followup(root: &Path, session_id: &str, message: &str) -> Result<Value> {
    send_followup_with_meta(root, session_id, message, FollowupMeta::default())
}

/// [`send_followup`] with the display text, attachments, author and release authorization of this turn.
/// 1. Claim: one transaction checks that no turn runs, takes the next turn number, sets `Running`, takes back
///    the turns of a rewind and stores the owner's message. A second follow-up at the same time finds the turn running and is refused, before it wrote any file.
/// 2. Files of the claimed turn, the prompt last. A worker that is still around from an earlier kick runs nothing until the
///    prompt is there ([`run_worker`]).
/// 3. Kick the worker.
///
/// A failure in 2 or 3 closes the claimed turn as `Failed`. After a crash there no worker ever registers, and
/// [`poll_meta_only`] closes the turn once `SPAWN_GRACE_SECS` are over.
pub fn send_followup_with_meta(root: &Path, session_id: &str, prompt_for_runner: &str, followup: FollowupMeta) -> Result<Value> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    let raw = prompt_for_runner.trim();
    if raw.is_empty() { return Err("消息内容不能为空".into()); }
    let shown = followup.display.map(|d| providers::redact_secrets(d.trim())).filter(|d| !d.is_empty()).unwrap_or_else(|| providers::redact_secrets(raw));
    let turn = store::update(root, session_id, None, |s| {
        let meta = &mut s.meta;
        // A Running session may only be re-kicked once its worker is provably gone: pid recorded and dead,
        // or no pid yet and the spawn grace expired. A fresh kick (pid still None) must not get a second worker.
        if meta.state == SessionState::Running && !worker_gone(meta) { return Err("会话仍在运行，无法并发发送跟进消息".into()); }
        meta.turn_count += 1;
        let turn = meta.turn_count;
        // Sessions stored before 2026-12-26 may still have their plan turn's read-only switch on.
        meta.design_only = false;
        meta.release_ok = followup.release_ok;
        meta.state = SessionState::Running;
        meta.active_pid = None;
        meta.error = None;
        meta.updated_at = iso_now();
        if let Some(from) = followup.rewind_turn { super::rewind::cut(s, from)?; }
        if let Some(m) = new_message("user", &shown, turn, followup.inputs, followup.via) { s.push_message(&m)?; }
        Ok(turn)
    })?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
    // A stop from now on finds no worker and sets `Cancelled` itself, so this only removes a marker nobody needs.
    if let Some(from) = followup.rewind_turn { super::rewind::remove_turn_files(root, session_id, from, turn); }
    let _ = fs::remove_file(turn_cancel_path(root, session_id, turn));
    if let Err(e) = write_turn_files(root, session_id, turn, raw, &shown).and_then(|_| kick_worker(root, session_id)) {
        fail_unstarted_turn(root, session_id, turn, &e);
        return Err(e);
    }
    Ok(json!({"ok": true, "session_id": session_id, "turn": turn}))
}

/// Polls the metadata of a managed CLI session (performing dead-PID / spawn-grace fail-closed recovery) without
/// reading its events or messages.
pub fn poll_meta_only(root: &Path, session_id: &str) -> Result<ManagedSessionMeta> {
    let mut meta = read_meta(root, session_id)?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
    if meta.state == SessionState::Running {
        let dead_pid = meta.active_pid.is_some_and(|pid| !pid_alive(pid));
        let stale_spawn = !cfg!(test) && spawn_grace_expired(&meta);
        if (dead_pid || stale_spawn)
            && let Ok(Some(fresh)) = store::update_meta(root, session_id, |m| {
                // Check again with the grace: a follow-up may have just re-kicked (pid None, fresh updated_at).
                if m.state == SessionState::Running && worker_gone(m) {
                    m.state = SessionState::Failed;
                    m.active_pid = None;
                    m.error = Some(if dead_pid { "后台执行进程已异常退出" } else { "后台执行 worker 未能在预期时间内启动" }.into());
                    m.updated_at = iso_now();
                }
                Ok(m.clone())
            })
        {
            meta = fresh;
        }
    }
    Ok(meta)
}

/// What the console shows of a session.
pub(super) fn snapshot(meta: ManagedSessionMeta, messages: Vec<SessionMessage>, progress: session_events::SessionProgress) -> SessionSnapshot {
    let worktree_path = meta.effective_worktree_path();
    SessionSnapshot {
        state: meta.state,
        started_at: Some(meta.started_at),
        updated_at: Some(meta.updated_at),
        messages,
        provider: meta.provider,
        model: meta.model,
        branch: meta.branch,
        worktree_path,
        error: meta.error,
        progress: Some(progress),
        ..Default::default()
    }
}

/// Polls the status of a managed CLI session, fail-closed on crashed worker PIDs.
pub fn poll_status(root: &Path, session_id: &str, messages: usize) -> Result<SessionSnapshot> {
    let meta = poll_meta_only(root, session_id)?;
    let progress = session_events::summarize_progress(root, &meta)?;
    let messages = store::messages(root, session_id, Some(messages))?;
    Ok(snapshot(meta, messages, progress))
}

/// When a follow-up turn (`turn > 1`) executes without an established `native_session_id` (e.g. Turn 1 was stopped or
/// failed before emitting a thread/session handle, or the CLI adapter is stateless), prepends Turn 1's full prompt
/// (task, untrusted background, `inputs/`, `zeno-mcp` lead, and rules) plus any prior turn transcript so the runner
/// retains full Todo context.
fn build_unresumed_turn_prompt(root: &Path, session_id: &str, turn: u32, current_prompt: &str) -> Result<String> {
    let Ok(base_prompt) = fs::read_to_string(turn_prompt_path(root, session_id, 1)) else {
        return Ok(current_prompt.to_string());
    };
    let base_trimmed = base_prompt.trim();
    if base_trimmed.is_empty() {
        return Ok(current_prompt.to_string());
    }
    let existing = store::messages(root, session_id, Some(200))?;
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
        for m in existing.iter().filter(|m| m.turn == Some(t) && (m.steer || m.role == "assistant") && !m.text.trim().is_empty()) {
            let who = match (en, m.steer) { (true, true) => "owner, during the turn", (true, false) => "assistant", (false, true) => "主人，过程中补充", (false, false) => "助手" };
            history_lines.push(if en { format!("### Turn {t} ({who})\n{}", m.text.trim()) } else { format!("### 第 {t} 轮（{who}）\n{}", m.text.trim()) });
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
    Ok(out)
}

/// `zeno-event-router --mode runner-worker --session <id>`: executes the latest turn and records results. Does nothing
/// when that turn is over, not ready (its prompt is written after the claim, see [`send_followup_with_meta`]; the worker
/// for it is kicked afterwards) or already run by another live worker.
pub fn run_worker(root: &Path, session_id: &str) -> Result<Value> {
    let Some(seen) = read_meta(root, session_id)? else { return Err(format!("未找到任务会话：{session_id}")) };
    let ready = turn_prompt_path(root, session_id, seen.turn_count.max(1)).is_file();
    let claimed = store::update_meta(root, session_id, |m| {
        let taken = m.active_pid.is_some_and(|p| p != std::process::id() && pid_alive(p));
        let run = ready && !taken && m.state == SessionState::Running && m.turn_count == seen.turn_count;
        if run {
            m.active_pid = Some(std::process::id());
            m.updated_at = iso_now();
        }
        Ok((run, m.clone()))
    })?;
    let Some((run, meta)) = claimed else { return Err(format!("未找到任务会话：{session_id}")) };
    if !run {
        // Stopped before it started: its raw prompt has no reader any more.
        if meta.state != SessionState::Running { let _ = fs::remove_file(turn_raw_prompt_path(root, session_id, meta.turn_count.max(1))); }
        return Ok(json!({
            "ok": meta.state == SessionState::Completed,
            "session_id": session_id,
            "state": meta.state.as_str(),
            "skipped": true,
        }));
    }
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
        build_unresumed_turn_prompt(root, session_id, turn, &prompt)?
    } else {
        prompt.clone()
    };
    let slot_dir = meta.domain.as_deref().is_some_and(|d| !d.trim().is_empty() && !d.eq_ignore_ascii_case("all")).then(|| {
        let dir = worktree_mgr::session_worktree_slot(root, session_id);
        let _ = fs::create_dir_all(&dir);
        dir
    });
    let outcome = transport_retry::execute_turn_with_retry(
        root, &meta, turn, &effective_prompt, Some(&stderr_log), &recorder,
        RetryOptions::worker(meta.runner_id != "fast"), || is_turn_cancelled(root, session_id, turn),
        |m, p, err_log| match m.runner_id.as_str() {
            "codex" => codex::execute_turn(root, m, p, &stdout_log, err_log.unwrap_or(&stderr_log), &recorder),
            "claude" => claude::execute_turn(root, m, p, &stdout_log, err_log.unwrap_or(&stderr_log), &recorder),
            "opencode" => opencode::execute_turn(root, m, p, &stdout_log, err_log.unwrap_or(&stderr_log), &recorder),
            "agy" => agy::execute_turn(root, m, p, &stdout_log, err_log.unwrap_or(&stderr_log), &recorder),
            "fast" => fast::execute_turn(root, m, p, &recorder),
            other => Err(format!("不支持的托管 CLI 执行器：{other}")),
        },
    );
    if let Some(dir) = &slot_dir { let _ = fs::remove_dir(dir); }
    let duration_secs = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let res = outcome.result;
    if outcome.usage.calls > 0 || outcome.usage.is_known() {
        let (engine, provider) = if meta.runner_id == "fast" {
            ("fast_brain", fast::configured_provider_id(root))
        } else {
            ("local_cli", meta.runner_id.clone())
        };
        let model = outcome.resolved_model.as_deref().or(meta.model.as_deref())
            .filter(|m| !m.trim().is_empty()).unwrap_or(&meta.runner_id);
        crate::usage::record(root, crate::usage::UsageRow {
            kind: if meta.todo_id.is_some() { "workbench" } else { "task_session" },
            domain: meta.domain.as_deref().unwrap_or("all"),
            session: Some(&meta.session_id),
            event_id: meta.todo_id.as_deref().or(meta.proposal_id.as_deref()),
            engine, provider: &provider, model,
            ok: res.as_ref().is_ok_and(|out| out.ok && !out.cancelled) && !outcome.cancelled,
            duration_seconds: Some(duration_secs), usage: &outcome.usage,
        });
    }

    // Everything that touches files happens before the transaction: the last events, the stop marker, the reply's text.
    let end = recorder.close_turn();
    let was_cancelled = is_turn_cancelled(root, session_id, turn);
    let cancelled = was_cancelled || outcome.cancelled || res.as_ref().is_ok_and(|out| out.cancelled);
    let (native_id, text, error) = match res {
        Ok(out) => {
            let error = (!out.ok).then(|| out.error.unwrap_or_else(|| "执行器返回失败".into()));
            (out.native_session_id.or(outcome.native_session_id), out.assistant_text.or(outcome.assistant_text), error)
        }
        Err(e) => (outcome.native_session_id, outcome.assistant_text, Some(redact(&e, 320))),
    };
    let mut reply = if cancelled { stopped_reply(root, turn, text.as_deref()) } else { text.and_then(|t| new_message("assistant", &t, turn, &[], None)) };
    // A chat keeps the pictures of its replies itself (`chat::turn`).
    if let Some(m) = reply.as_mut().filter(|_| !meta.is_chat()) { m.images = reply_images::capture(root, session_id, &m.text); }
    // Reply, `turn_end` and the final state in one transaction: nobody sees a completed turn without its last message.
    let done = store::update(root, session_id, None, |s| {
        if s.meta.turn_count.max(1) != turn {
            // An `interrupt: true` follow-up already stopped `turn` and advanced this session to `turn + 1`:
            // finish `turn`'s events without clobbering the newer turn's Running state!
            s.push_event(end.with_outcome(true, None))?;
            return Ok((true, s.meta.clone()));
        }
        if let Some(m) = &reply && (!cancelled || lacks_reply(s, turn)?) { s.push_message(m)?; }
        let fresh = &mut s.meta;
        fresh.active_pid = None;
        fresh.updated_at = iso_now();
        if let Some(nsid) = trim_opt(native_id.as_deref()) { fresh.native_session_id = Some(nsid.into()); }
        (fresh.state, fresh.error) = match error {
            _ if cancelled => (SessionState::Cancelled, None),
            None => (SessionState::Completed, None),
            Some(e) => (SessionState::Failed, Some(e)),
        };
        let fresh = fresh.clone();
        s.push_event(end.with_outcome(fresh.state != SessionState::Failed, fresh.error.as_deref()))?;
        Ok((false, fresh))
    })?;
    let Some((superseded, fresh)) = done else { return Err(format!("未找到任务会话：{session_id}")) };
    if superseded {
        return Ok(json!({
            "ok": false,
            "session_id": session_id,
            "state": fresh.state.as_str(),
            "superseded": true,
        }));
    }
    crate::sessions::on_managed_turn_finished(root, &fresh);
    Ok(json!({
        "ok": fresh.state == SessionState::Completed,
        "session_id": session_id,
        "state": fresh.state.as_str(),
        "error": fresh.error,
    }))
}

fn stopped_marker(root: &Path) -> &'static str {
    match runtime::locale(root) {
        crate::i18n::Locale::En => "(Stopped)",
        crate::i18n::Locale::ZhCn => "（已停止）",
    }
}

/// A stopped turn keeps user and assistant messages paired: true while the last message of `turn` still has no reply.
fn lacks_reply(s: &SessionTx<'_>, turn: u32) -> Result<bool> {
    let existing = s.messages(Some(200))?;
    if existing.iter().rev().take_while(|m| m.role != "user").any(|m| m.role == "assistant" && m.turn == Some(turn)) { return Ok(false); }
    let count = |role: &str| existing.iter().filter(|m| m.role == role).count();
    let paired = existing.iter().all(|m| m.turn.is_none()) && count("user") > 0 && count("assistant") >= count("user");
    Ok(!paired)
}

/// The reply of a stopped turn: what was already written, marked as stopped. Stored only when [`lacks_reply`].
fn stopped_reply(root: &Path, turn: u32, partial: Option<&str>) -> Option<SessionMessage> {
    let marker = stopped_marker(root);
    // The prediction of a stopped turn is void, and an unfinished block would swallow the marker.
    let partial = partial.map(|p| crate::next_input::extract(p).0);
    let text = match trim_opt(partial.as_deref()) {
        Some(p) if p.ends_with(marker) => p.to_string(),
        Some(p) => format!("{p}\n\n{marker}"),
        None => marker.to_string(),
    };
    new_message("assistant", &text, turn, &[], None)
}

/// Stops the currently running turn of a managed CLI session, preserving partial output and native session resume state.
pub fn stop_session(root: &Path, session_id: &str) -> Result<Value> {
    let meta = read_meta(root, session_id)?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
    if meta.state != SessionState::Running {
        return Ok(json!({
            "ok": true,
            "stopped": false,
            "session_id": session_id,
            "state": meta.state.as_str(),
        }));
    }
    // Both files belong to this one turn, so it does no harm when the turn ends (or the next one starts) meanwhile.
    let (turn, pid) = (meta.turn_count.max(1), meta.active_pid);
    let _ = fs::remove_file(turn_raw_prompt_path(root, session_id, turn));
    let cancel_file = turn_cancel_path(root, session_id, turn);
    if let Some(p) = cancel_file.parent() { let _ = fs::create_dir_all(p); }
    let _ = util::atomic_write(&cancel_file, b"1");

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

    // A worker thread shares our pid; it sees the cancel file and stops its runner (`resident::TurnStop`).
    if let Some(p) = pid && p != std::process::id() && pid_alive(p) {
        crate::platform::terminate_pid_tree(p);
    }

    let reply = stopped_reply(root, turn, None);
    store::update(root, session_id, None, |s| {
        if s.meta.state != SessionState::Running || s.meta.turn_count.max(1) != turn { return Ok(()); }
        if let Some(m) = &reply && lacks_reply(s, turn)? { s.push_message(m)?; }
        s.meta.state = SessionState::Cancelled;
        s.meta.active_pid = None;
        s.meta.error = None;
        s.meta.updated_at = iso_now();
        Ok(())
    })?;
    Ok(json!({
        "ok": true,
        "stopped": true,
        "session_id": session_id,
        "turn": turn,
        "state": SessionState::Cancelled.as_str(),
    }))
}
