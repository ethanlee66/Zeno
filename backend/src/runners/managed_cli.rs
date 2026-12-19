//! Background CLI session host (`ManagedCliHost`) for standalone CLI runners (`codex`, `opencode`, `agy`).
//! Persists session metadata + normalized messages under `state/runner_sessions/<session_id>/` and runs
//! each turn in a detached `zeno-event-router --mode runner-worker --session <id>` process.
use super::{
    RUNNER_STRIP_ENV, SessionMessage, SessionSnapshot, SessionState, StartSessionRequest,
    StartSessionResult, agy, claude, codex,
    events::{self as session_events, SessionEventRecorder},
    opencode, trim_opt, valid_session_id, worktree_mgr,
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManagedSessionMeta {
    pub session_id: String,
    pub runner_id: String,
    pub workspace_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    pub workspace_kind: String,
    pub design_only: bool,
    pub use_worktree: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_id: Option<String>,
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
}

/// Output parsed from one CLI turn execution.
#[derive(Clone, Debug, Default)]
pub struct TurnOutput {
    pub ok: bool,
    pub native_session_id: Option<String>,
    pub assistant_text: Option<String>,
    pub error: Option<String>,
}

pub fn session_dir(root: &Path, session_id: &str) -> PathBuf {
    root.join(SESSIONS_DIR).join(session_id)
}

fn meta_path(root: &Path, session_id: &str) -> PathBuf {
    session_dir(root, session_id).join("meta.json")
}

fn messages_path(root: &Path, session_id: &str) -> PathBuf {
    session_dir(root, session_id).join("messages.jsonl")
}

fn turn_prompt_path(root: &Path, session_id: &str, turn: u32) -> PathBuf {
    session_dir(root, session_id).join("turns").join(format!("turn-{turn}.prompt"))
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

fn append_message(root: &Path, session_id: &str, role: &str, text: &str) -> Result<()> {
    let cleaned = providers::redact_secrets(text.trim());
    if cleaned.is_empty() { return Ok(()); }
    let path = messages_path(root, session_id);
    if let Some(p) = path.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
    let mut f = OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
    let line = serde_json::to_string(&SessionMessage { role: role.into(), text: cleaned }).map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

fn read_messages(root: &Path, session_id: &str, limit: usize) -> Vec<SessionMessage> {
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

pub fn timeout_secs(root: &Path) -> u64 {
    runtime::config(root)["task_runner"]["timeout_secs"]
        .as_u64()
        .unwrap_or(1800)
        .clamp(60, 7200)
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
    let clean_prompt = providers::redact_secrets(req.prompt.trim());
    if clean_prompt.is_empty() { return Err("任务 Prompt 不能为空".into()); }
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
    let meta = ManagedSessionMeta {
        session_id: session_id.clone(),
        runner_id: runner_id.into(),
        workspace_path: workspace_path.clone(),
        repo_path: req.repo_path.clone(),
        workspace_kind: req.workspace_kind.clone(),
        design_only: req.design_only,
        use_worktree: req.use_worktree,
        permission_mode: super::normalize_permission_mode(req.permission_mode.as_deref()).map(str::to_string),
        domain: trim_opt(req.domain.as_deref()).map(str::to_string),
        todo_id: trim_opt(req.todo_id.as_deref()).map(str::to_string),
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
    };
    let init_res = util::atomic_write(&turn_prompt_path(root, &session_id, 1), clean_prompt.as_bytes())
        .and_then(|_| append_message(root, &session_id, "user", &first_user_msg))
        .and_then(|_| write_meta(root, &meta));
    if let Err(e) = init_res {
        rollback_wt();
        return Err(e);
    }
    if let Err(e) = kick_worker(root, &session_id) {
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
        raw: json!({"managed_cli": true, "workspace_path": workspace_path}),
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

/// Appends a follow-up turn to an idle/completed managed CLI session and launches a detached worker.
pub fn send_followup(root: &Path, session_id: &str, message: &str) -> Result<Value> {
    send_followup_with_display(root, session_id, message, None)
}

/// [`send_followup`] with an optional separate display string recorded in the user-visible message log when the
/// runner prompt has extra system metadata (such as newly attached `inputs/` paths) appended.
pub fn send_followup_with_display(root: &Path, session_id: &str, prompt_for_runner: &str, display_text: Option<&str>) -> Result<Value> {
    let clean = providers::redact_secrets(prompt_for_runner.trim());
    if clean.is_empty() { return Err("消息内容不能为空".into()); }
    let shown = display_text.map(|d| providers::redact_secrets(d.trim())).filter(|d| !d.is_empty()).unwrap_or_else(|| clean.clone());
    let _lock = session_lock(root, session_id)?;
    let mut meta = read_meta(root, session_id)?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
    // A Running session may only be re-kicked once its worker is provably gone: pid recorded and dead,
    // or no pid yet and the spawn grace expired. A fresh kick (pid still None) must not get a second worker.
    if meta.state == SessionState::Running && !worker_gone(&meta) {
        return Err("会话仍在运行，无法并发发送跟进消息".into());
    }
    meta.turn_count += 1;
    let turn = meta.turn_count;
    // Follow-up after a design-only turn switches to execution mode so rework / approval can edit files.
    if meta.design_only { meta.design_only = false; }
    meta.state = SessionState::Running;
    meta.active_pid = None;
    meta.error = None;
    meta.updated_at = iso_now();
    util::atomic_write(&turn_prompt_path(root, session_id, turn), clean.as_bytes())?;
    append_message(root, session_id, "user", &shown)?;
    write_meta(root, &meta)?;
    drop(_lock);
    if let Err(e) = kick_worker(root, session_id) {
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

/// Polls the status of a managed CLI session, fail-closed on crashed worker PIDs.
pub fn poll_status(root: &Path, session_id: &str, messages: usize) -> Result<SessionSnapshot> {
    let mut meta = read_meta(root, session_id)?.ok_or_else(|| format!("未找到任务会话：{session_id}"))?;
    if meta.state == SessionState::Running {
        let dead_pid = meta.active_pid.is_some_and(|pid| !pid_alive(pid));
        let stale_spawn = !cfg!(test) && spawn_grace_expired(&meta);
        if dead_pid || stale_spawn {
            if let Ok(_lock) = session_lock(root, session_id) {
                if let Ok(Some(mut fresh)) = read_meta(root, session_id) {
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
        }
    }
    let progress = session_events::summarize_progress(root, &meta);
    Ok(SessionSnapshot {
        state: meta.state,
        started_at: Some(meta.started_at),
        updated_at: Some(meta.updated_at),
        messages: read_messages(root, session_id, messages),
        link: None,
        provider: meta.provider,
        model: meta.model,
        branch: meta.branch,
        worktree_path: meta.use_worktree.then_some(meta.workspace_path),
        error: meta.error,
        progress: Some(progress),
    })
}

/// `zeno-event-router --mode runner-worker --session <id>`: executes the latest turn and records results.
pub fn run_worker(root: &Path, session_id: &str) -> Result<Value> {
    if !valid_session_id(session_id) { return Err("session_id 格式无效".into()); }
    let meta = {
        let _lock = session_lock(root, session_id)?;
        let Some(mut m) = read_meta(root, session_id)? else {
            return Err(format!("未找到任务会话：{session_id}"));
        };
        m.active_pid = Some(std::process::id());
        m.state = SessionState::Running;
        m.updated_at = iso_now();
        write_meta(root, &m)?;
        m
    };
    let turn = meta.turn_count.max(1);
    let prompt = fs::read_to_string(turn_prompt_path(root, session_id, turn))
        .map_err(|e| format!("读取任务会话 Prompt 失败：{e}"))?;
    let (stdout_log, stderr_log) = turn_log_paths(root, session_id, turn);
    let recorder = Arc::new(SessionEventRecorder::new(root, session_id, turn, &meta.runner_id, &stdout_log));
    let shown_prompt = if turn == 1 {
        meta.initial_user_text.as_deref().unwrap_or(&prompt)
    } else {
        &prompt
    };
    recorder.emit_turn_start(shown_prompt);
    let res = match meta.runner_id.as_str() {
        "codex" => codex::execute_turn(root, &meta, &prompt, &stdout_log, &stderr_log, &recorder),
        "claude" => claude::execute_turn(root, &meta, &prompt, &stdout_log, &stderr_log, &recorder),
        "opencode" => opencode::execute_turn(root, &meta, &prompt, &stdout_log, &stderr_log, &recorder),
        "agy" => agy::execute_turn(root, &meta, &prompt, &stdout_log, &stderr_log, &recorder),
        other => Err(format!("不支持的托管 CLI 执行器：{other}")),
    };
    let _lock = session_lock(root, session_id)?;
    let mut fresh = read_meta(root, session_id)?.unwrap_or(meta);
    fresh.active_pid = None;
    fresh.updated_at = iso_now();
    match res {
        Ok(out) => {
            if let Some(nsid) = trim_opt(out.native_session_id.as_deref()) {
                fresh.native_session_id = Some(nsid.into());
            }
            if let Some(text) = trim_opt(out.assistant_text.as_deref()) {
                let _ = append_message(root, session_id, "assistant", text);
            }
            if out.ok {
                fresh.state = SessionState::Completed;
                fresh.error = None;
            } else {
                fresh.state = SessionState::Failed;
                fresh.error = out.error.or_else(|| Some("执行器返回失败".into()));
            }
        }
        Err(e) => {
            fresh.state = SessionState::Failed;
            fresh.error = Some(redact(&e, 320));
        }
    }
    recorder.finish_turn(fresh.state == SessionState::Completed, fresh.error.as_deref());
    write_meta(root, &fresh)?;
    Ok(json!({
        "ok": fresh.state == SessionState::Completed,
        "session_id": session_id,
        "state": fresh.state.as_str(),
        "error": fresh.error,
    }))
}
