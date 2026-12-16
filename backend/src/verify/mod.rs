//! Coding Loop v1 (design `docs/design/coding-loop.md`): deterministic post-session QA between a finished task
//! session and the owner's decision — the session's own summary plus real gates (code) or deterministic delivery
//! checks (non-code). The zero-context AI reviewer was removed (owner decision 2026-12-15): the session self-checks
//! its acceptance items before it stops (`task_session::closing_sections`); Zeno no longer judges them. One record
//! per proposal (`state/verifications/<domain>/<id>.json`) guarded by its own lock; the heavy pipeline runs in a detached `zeno-event-router --mode verify-worker` process so the
//! 2-minute reminders tick never blocks. Nothing here pushes, opens PRs/MRs, merges or messages anyone: outputs stop
//! at local drafts; the only outbound action is the owner-clicked rework ticket to the owner's own task session.
//!
//! Dependency direction: events / api → verify → {proposals (data + receipt summary), runners, projects, git, brain,
//! draft_compose}. `proposals` only reads the leaf `verify::config`.
pub mod config;
pub mod delivery;
pub mod design;
pub mod fence;
pub mod gates;
pub mod general;
pub mod git_snap;
pub mod metrics;
pub mod policy;
pub mod settings;
pub mod steward;

use crate::{
    api::Http, events, outbox, proposals::{self, ActionProposal, KIND_TASK_SESSION}, runners, todos::Todos,
    util::{self, Lock, Result, iso_now},
};
use config::CodingLoopConfig;
use gates::{GateResult, PausedGate};
use git_snap::{DiffStats, DirtyFile};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}};

const MAX_PER_DOMAIN: usize = 80;
const WAITING_SESSION_TIMEOUT_HOURS: i64 = 12;
const BACKSTOP_WINDOW_MINUTES: i64 = 30;
const MAX_PROBES_PER_TICK: usize = 5;
/// States only ever written while the record lock is held by a worker / API handler.
const RUNNING: &[&str] = &["collecting_diff", "running_gates", "needs_fix", "skipped_no_diff", "building_delivery", "dispatching_fix"];
/// Running states of the removed AI reviewer (never written since 2026-12-15): an old record left in one of them is
/// recovered like any other interrupted run.
const LEGACY_RUNNING: &[&str] = &["running_review", "passed", "passed_with_notes"];
const TERMINAL: &[&str] = &["ready", "blocked", "escalated", "error"];
fn is_running(state: &str) -> bool { RUNNING.contains(&state) || LEGACY_RUNNING.contains(&state) }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RoundRecord {
    pub round: u32,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub base_sha: Option<String>,
    pub head_sha: Option<String>,
    pub diff: DiffStats,
    pub dirty_files: Vec<DirtyFile>,
    pub diff_hash: Option<String>,
    pub gates: Vec<GateResult>,
    pub paused_gates: Vec<PausedGate>,
    pub gate_notes: Vec<String>,
    /// Legacy: verdict of the removed AI reviewer (records written before 2026-12-15); new rounds leave it null.
    pub review: Option<Value>,
    pub failure_fingerprint: Option<String>,
    pub fix_dispatched_at: Option<String>,
    pub risk_tier: Option<String>,
    /// Sensitive paths touched in this round (spread-fuse comparison).
    pub sensitive: Vec<String>,
    pub spread_alert: Option<String>,
    /// The rework ticket after this round was sent automatically (active mode).
    pub auto_dispatched: bool,
    /// Non-code QA: deterministic hard fails of this round (`missing_delivery_md`, `external_action_claim`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hard_fails: Vec<String>,
    /// Non-code QA: manifest version (`receipt.delivery.round`) the round checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_round: Option<u32>,
}

/// An owner action on a verification with its optional note (feedback for lesson drafting, design §3.4).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OwnerNote {
    /// `dismiss` (ignore the warnings and deliver) | `fix` (send back for rework)
    pub action: String,
    pub note: String,
    pub at: String,
    /// `current_round` when the action was taken.
    pub round: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PrDraft { pub title: String, pub base: String, pub head: String, pub body: String }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Delivery {
    pub conclusion: String,
    pub headline: String,
    pub summary_markdown: String,
    pub pr_draft: Option<PrDraft>,
    pub reply_draft_id: Option<String>,
    pub reply_draft_text: Option<String>,
    pub reply_draft_error: Option<String>,
    pub warnings: Vec<String>,
    pub generated_at: String,
}

/// What the owner reads instead of a reviewer verdict: the session's own final report (`session`) or, for a
/// non-code card, its `DELIVERY.md` (`delivery_md`). Redacted, capped at [`proposals::SESSION_SUMMARY_MAX`] chars.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SessionSummary {
    /// `session` | `delivery_md`
    pub source: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VerificationRecord {
    pub proposal_id: String,
    pub domain: String,
    /// `code` (git snapshot + gates; also every record written before task sessions) | `general` (non-code
    /// review of a session-directory card's deliverables, `verify::general`).
    pub kind: String,
    pub todo_id: Option<String>,
    pub repo_name: String,
    pub repo_path: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    pub runner_id: String,
    pub session_id: String,
    pub mode: String,
    pub state: String,
    pub risk_tier: Option<String>,
    pub risk_reasons: Vec<String>,
    pub current_round: u32,
    pub max_fix_rounds: u32,
    pub budget_started_at: String,
    pub llm_calls: u32,
    pub trust_modified_scripts: bool,
    /// Trust applies only to this exact diff (a later rework round must be re-trusted).
    pub trusted_diff_hash: Option<String>,
    /// `verify` (full pipeline) or `deliver` (owner dismissed warnings: rebuild the package only).
    pub queued_action: String,
    pub queued_at: Option<String>,
    pub dismissed: bool,
    pub trigger: String,
    pub fix_nonce: Option<String>,
    pub fix_dispatched_at: Option<String>,
    pub rounds: Vec<RoundRecord>,
    pub delivery: Option<Delivery>,
    pub last_error: Option<String>,
    /// Metrics code when escalated: round_cap | same_error | spread | budget | timeout | other.
    pub escalation: Option<String>,
    /// Owner dismiss / send-back actions with their notes (oldest first).
    pub notes: Vec<OwnerNote>,
    /// Session's own summary (refreshed every round, also after a rework harvest).
    pub session_summary: Option<SessionSummary>,
    /// Set when the first round found the session branch forked somewhere else than the requested base (listed in
    /// `risk_reasons` every round; the diff base stays pinned to the real fork point).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_note: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl VerificationRecord {
    pub fn is_general(&self) -> bool { self.kind == general::KIND }
}

/// Model-backed steps, injectable for tests (only the isolated reply draft is left).
pub trait Engines {
    fn compose(&self, root: &Path, draft: outbox::NewDraft) -> Result<outbox::Draft>;
    /// Test seam: runs between the post-gate baseline and the change re-check (no-op in production).
    fn after_gates(&self) {}
}
pub struct RealEngines;
impl Engines for RealEngines {
    fn compose(&self, root: &Path, draft: outbox::NewDraft) -> Result<outbox::Draft> { crate::draft_compose::compose_isolated(root, draft) }
}

// ---- storage ----

fn dom_dir(root: &Path, domain: &str) -> PathBuf { root.join("state/verifications").join(domain) }
pub(crate) fn logs_dir(root: &Path, domain: &str) -> PathBuf { dom_dir(root, domain).join("logs") }
fn record_path(root: &Path, domain: &str, pid: &str) -> PathBuf { dom_dir(root, domain).join(format!("{pid}.json")) }
fn lock_name(domain: &str, pid: &str) -> String { format!("verify-{domain}-{pid}.lock") }
fn try_lock(root: &Path, domain: &str, pid: &str) -> Option<Lock> { Lock::try_acquire(root, &lock_name(domain, pid)) }

pub fn read_record(root: &Path, domain: &str, pid: &str) -> Option<VerificationRecord> {
    if !proposals::valid_proposal_id(pid) { return None; }
    util::read_typed(&record_path(root, domain, pid)).ok().flatten()
}
fn domain_records(root: &Path, domain: &str) -> Vec<VerificationRecord> { util::load_json_dir(&dom_dir(root, domain)) }
fn all_domains(root: &Path) -> Vec<String> { Todos::new(root).registry().map(|r| r.domains.into_iter().map(|d| d.id).collect()).unwrap_or_default() }

/// Persists (caller holds the record lock) and mirrors the light summary onto the proposal receipt.
fn save(root: &Path, rec: &mut VerificationRecord) -> Result<()> {
    rec.updated_at = iso_now();
    util::write_typed(&record_path(root, &rec.domain, &rec.proposal_id), rec)?;
    // The receipt's verdict slot now holds the delivery conclusion of a finished run (task-group display).
    let verdict = rec.delivery.as_ref().filter(|_| TERMINAL.contains(&rec.state.as_str())).map(|d| d.conclusion.clone());
    proposals::set_verification_summary(root, &rec.domain, &rec.proposal_id, proposals::VerificationSummary {
        state: Some(rec.state.clone()), verdict, risk_tier: rec.risk_tier.clone(), worktree_path: rec.worktree_path.clone(),
    });
    prune(root, &rec.domain);
    Ok(())
}
fn prune(root: &Path, domain: &str) {
    let mut rows: Vec<(String, String)> = domain_records(root, domain).into_iter()
        .filter(|r| TERMINAL.contains(&r.state.as_str())).map(|r| (r.updated_at, r.proposal_id)).collect();
    let total = fs::read_dir(dom_dir(root, domain)).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count()).unwrap_or(0);
    if total <= MAX_PER_DOMAIN { return; }
    rows.sort();
    for (_, pid) in rows.into_iter().take(total - MAX_PER_DOMAIN) {
        let _ = fs::remove_file(record_path(root, domain, &pid));
        let prefix = format!("{pid}-");
        for e in fs::read_dir(logs_dir(root, domain)).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) { let _ = fs::remove_file(e.path()); }
        }
    }
}

fn minutes_since(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_minutes()).unwrap_or(0)
}
fn short_nonce() -> String { util::sha256(format!("{}|{}|{:?}", iso_now(), std::process::id(), std::time::Instant::now()), 10) }

pub(crate) fn runner_opt(runner_id: &str) -> Option<&str> {
    let s = runner_id.trim();
    (!s.is_empty()).then_some(s)
}

fn new_record(p: &ActionProposal, cfg: &CodingLoopConfig, trigger: &str) -> Result<VerificationRecord> {
    let r = p.receipt.as_ref().filter(|_| p.kind == KIND_TASK_SESSION && p.status == "executed")
        .ok_or("该提案尚未创建任务会话，无法验收")?;
    let now = iso_now();
    let kind = if general::session_dir_of(p).is_some() { general::KIND } else { "code" };
    Ok(VerificationRecord {
        proposal_id: p.id.clone(), domain: p.domain.clone(), kind: kind.into(), todo_id: p.todo_id.clone(), repo_name: p.payload.repo_name.clone(),
        repo_path: r.repo_path.clone(), worktree_path: r.worktree_path.clone(), branch: r.branch.clone().or(p.payload.branch.clone()),
        base_ref: r.worktree.clone().or(p.payload.base_ref.clone()), runner_id: r.runner_id.clone(), session_id: r.session_id.clone(), mode: cfg.mode.clone(),
        state: "queued".into(), max_fix_rounds: cfg.max_fix_rounds, budget_started_at: now.clone(), queued_action: "verify".into(),
        queued_at: Some(now.clone()), trigger: trigger.into(), created_at: now.clone(), updated_at: now, ..Default::default()
    })
}

/// Queues a (re)run. Owner-triggered runs reset the time budget. Errors with `busy` when a run holds the lock.
pub fn enqueue(root: &Path, domain: &str, pid: &str, trigger: &str, trust: bool, action: &str) -> Result<VerificationRecord> {
    let _lock = try_lock(root, domain, pid).ok_or("busy: 该提案的验收正在进行中，请稍后再试")?;
    let p = proposals::read_proposal(root, domain, pid)?.ok_or("审批提案不存在")?;
    if action == "verify" && design::blocks_verification(&p) { return Err("not_ready: 该任务处于「先出方案」阶段，方案批准并实现后再验收".into()); }
    let cfg = config::load(root);
    let existing = read_record(root, domain, pid);
    if let Some(r) = existing.as_ref().filter(|r| r.state == "queued" && r.queued_action == action && !trust) { return Ok(r.clone()); }
    let waiting = existing.as_ref().is_some_and(|r| r.state == "waiting_session");
    if waiting && trigger != "rework" { return Err("not_ready: 已发回原任务会话返工，正在等待会话结束；结束后会自动进入下一轮验收".into()); }
    if trigger == "rework" && !waiting { return Err("not_ready: 记录已不在等待返工状态".into()); }
    let mut rec = match existing { Some(r) => r, None => new_record(&p, &cfg, trigger)? };
    // Records written before task sessions (M1 manual runs of a session-folder card) switch to the non-code review.
    if general::session_dir_of(&p).is_some() { rec.kind = general::KIND.into(); }
    if trigger != "rework" { rec.budget_started_at = iso_now(); rec.llm_calls = 0; }
    if trust {
        rec.trust_modified_scripts = true;
        rec.trusted_diff_hash = rec.rounds.last().and_then(|r| r.diff_hash.clone());
    }
    rec.dismissed = action == "deliver";
    // A new verification round (re-run, trust-and-run, rework) builds a new package; the old one is dropped so a stale
    // conclusion is never shown while it runs. `deliver` rebuilds it from the current evidence.
    if action == "verify" { rec.delivery = None; }
    rec.mode = effective_mode(&rec, root);
    rec.escalation = None;
    // Auto-started cards (design task-sessions.md §15.1 #4): at most two automatic rework rounds.
    rec.max_fix_rounds = if crate::auto_mode::forces_review(&p) { crate::auto_mode::MAX_FIX_ROUNDS } else { cfg.max_fix_rounds };
    (rec.state, rec.queued_action, rec.trigger, rec.queued_at, rec.last_error) = ("queued".into(), action.into(), trigger.into(), Some(iso_now()), None);
    save(root, &mut rec)?;
    events::log(root, &format!("Verification queued (domain={domain}, proposal_id={pid}, trigger={trigger}, action={action})"));
    Ok(rec)
}

/// Harvest hook (events-driven, single direction): auto-enqueue when the loop is enabled for the domain (code
/// cards: `enabled` + domain filter + pilot repos; session-directory cards: `general.enabled` + its domain filter).
/// `Ok(false)` = not enabled (caller keeps the original notification behaviour).
pub fn enqueue_after_harvest(root: &Path, domain: &str, pid: &str) -> Result<bool> {
    if read_record(root, domain, pid).is_some() { return Ok(false); }
    let Some(p) = proposals::read_proposal(root, domain, pid)? else { return Ok(false) };
    if design::blocks_verification(&p) || session_failed(&p) || !auto_scope_for(root, domain, &p) { return Ok(false); }
    enqueue(root, domain, pid, "auto", false, "verify").map(|_| true)
}
/// Automatic work allowed for this card's kind (see [`enqueue_after_harvest`]). Cards started by full-auto mode are
/// always in scope, whatever `enabled` / `general.enabled` / the pilot repos say (design task-sessions.md §15.2 step 3).
fn auto_scope_for(root: &Path, domain: &str, p: &ActionProposal) -> bool {
    if crate::auto_mode::forces_review(p) { return true; }
    if general::session_dir_of(p).is_some() { config::general_enabled_for(root, domain) } else { config::auto_enabled_for_repo(root, domain, &receipt_repo(p)) }
}
/// [`auto_scope_for`] from a record (re-checked before queued auto runs and automatic rework rounds).
fn auto_scope_ok(root: &Path, rec: &VerificationRecord) -> bool {
    if crate::auto_mode::forces_review_for(root, &rec.domain, &rec.proposal_id) { return true; }
    if rec.is_general() { config::general_enabled_for(root, &rec.domain) } else { config::auto_enabled_for_repo(root, &rec.domain, &rec.repo_path) }
}
fn receipt_repo(p: &ActionProposal) -> String { p.receipt.as_ref().map(|r| r.repo_path.clone()).unwrap_or_default() }
/// The card's session ended failed / cancelled: no QA at all (owner decision 2026-12-15).
pub fn session_failed(p: &ActionProposal) -> bool { p.receipt.as_ref().is_some_and(proposals::SessionExecutionReceipt::session_failed) }
const SESSION_FAILED_MSG: &str = "任务会话执行失败或已取消，不自动质检；请在任务执行器查看原因（续跑后可在卡片上手动运行验收），或重新发起 / 转手动";

// ---- worker orchestration ----

fn queued(root: &Path) -> Vec<VerificationRecord> {
    let mut q: Vec<_> = all_domains(root).iter().flat_map(|d| domain_records(root, d)).filter(|r| r.state == "queued").collect();
    q.sort_by(|a, b| a.queued_at.cmp(&b.queued_at));
    q
}
fn free_slot(root: &Path, cap: usize) -> Option<Lock> { (0..cap).find_map(|i| Lock::try_acquire(root, &format!("verify-worker-{i}.lock"))) }

/// Spawns a detached worker when work is queued and a slot is free (never in tests; tests call `run_pending`).
pub fn kick(root: &Path) {
    if cfg!(test) || queued(root).is_empty() { return; }
    if free_slot(root, config::load(root).max_concurrent).is_none() { return; }
    let spawn = || -> Result<u32> {
        let exe = runtime_router()?;
        let state = root.join("state");
        fs::create_dir_all(&state).map_err(|e| e.to_string())?;
        let open = |ext| fs::OpenOptions::new().create(true).append(true).open(state.join(format!("launchd-verify.{ext}.log"))).map_err(|e| e.to_string());
        let mut env = crate::runtime::environment(root);
        env.retain(|k, _| !matches!(k.as_str(), "ELECTRON_RUN_AS_NODE" | "CLAUDECODE" | "GEMINI_HOME" | "CODEX_THREAD_ID")
            && !["CLAUDE_CODE_", "ANTIGRAVITY_", "AGY_", "CODEX_SANDBOX"].iter().any(|p| k.starts_with(p)));
        let mut cmd = std::process::Command::new(exe);
        cmd.args(["--mode", "verify-worker"]).current_dir(root).env_clear().envs(env)
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::from(open("out")?)).stderr(std::process::Stdio::from(open("err")?));
        crate::platform::configure_child(&mut cmd);
        let child = cmd.spawn().map_err(|e| e.to_string())?;
        let pid = child.id();
        // Reap it from long-lived callers (the API server) so no zombie is left behind.
        let mut child = child;
        std::thread::spawn(move || { let _ = child.wait(); });
        Ok(pid)
    };
    match spawn() {
        Ok(pid) => events::log(root, &format!("Verification worker started (pid {pid})")),
        Err(e) => events::log(root, &format!("Verification worker spawn failed: {}", events::redact(&e, 200))),
    }
}
fn runtime_router() -> Result<PathBuf> { crate::runtime::binary("zeno-event-router") }

/// Picks the oldest queued record it can lock and runs it. `None` when nothing is runnable.
pub fn process_next(root: &Path, eng: &dyn Engines) -> Option<(String, String, String)> {
    for cand in queued(root) {
        let Some(_lock) = try_lock(root, &cand.domain, &cand.proposal_id) else { continue };
        let Some(mut rec) = read_record(root, &cand.domain, &cand.proposal_id).filter(|r| r.state == "queued") else { continue };
        process(root, &mut rec, eng);
        return Some((rec.domain.clone(), rec.proposal_id.clone(), rec.state.clone()));
    }
    None
}
pub fn run_pending(root: &Path, eng: &dyn Engines) -> Vec<(String, String, String)> {
    let mut done = vec![];
    while let Some(row) = process_next(root, eng) {
        done.push(row);
        if done.len() > 50 { break; }
    }
    done
}
/// `zeno-event-router --mode verify-worker`: drains the queue while holding a concurrency slot.
pub fn run_worker(root: &Path) -> Result<Value> {
    let Some(_slot) = free_slot(root, config::load(root).max_concurrent) else { return Ok(json!({"ok": true, "busy": true})) };
    let done = run_pending(root, &RealEngines);
    Ok(json!({"ok": true, "processed": done.iter().map(|(d, p, st)| json!({"domain": d, "proposal_id": p, "state": st})).collect::<Vec<_>>()}))
}

/// Cheap periodic housekeeping from the reminders tick: stale-run recovery, rework re-harvest, waiting timeouts,
/// harvest backstop, then spawn a worker if needed. Never runs the pipeline itself.
pub fn tick(root: &Path, dry: bool) -> Value {
    let mut out = json!({"recovered": [], "rework_harvested": [], "backstop": []});
    let mut waiting: Vec<VerificationRecord> = vec![];
    for domain in all_domains(root) {
        for rec in domain_records(root, &domain) {
            if is_running(&rec.state) {
                if dry { continue; }
                let Some(_lock) = try_lock(root, &domain, &rec.proposal_id) else { continue };
                let Some(mut fresh) = read_record(root, &domain, &rec.proposal_id).filter(|r| is_running(&r.state)) else { continue };
                let msg = if fresh.state == "dispatching_fix" {
                    "发送返工单时进程中断：请先在任务执行器确认该会话是否已收到返工单，再决定是否重发（不会自动重发）"
                } else { "验收进程中断（可能是服务重启），已保留已得证据，可一键重跑" };
                fail(root, &mut fresh, msg);
                out["recovered"].as_array_mut().unwrap().push(json!(rec.proposal_id));
            } else if rec.state == "waiting_session" {
                waiting.push(rec);
            }
        }
        if dry { continue; }
        let (code_on, general_on) = (config::auto_enabled_for(root, &domain), config::general_enabled_for(root, &domain));
        for p in proposals::read_domain_proposals(root, &domain) {
            let Some(h) = p.receipt.as_ref().and_then(|r| r.harvested_at.as_deref()) else { continue };
            let in_scope = crate::auto_mode::forces_review(&p)
                || if general::session_dir_of(&p).is_some() { general_on } else { code_on && config::repo_allowed(&config::load(root), &receipt_repo(&p)) };
            if p.kind == KIND_TASK_SESSION && p.status == "executed" && minutes_since(h) <= BACKSTOP_WINDOW_MINUTES && !design::blocks_verification(&p)
                && !session_failed(&p) && in_scope
                && read_record(root, &domain, &p.id).is_none() && enqueue(root, &domain, &p.id, "auto", false, "verify").is_ok()
            {
                out["backstop"].as_array_mut().unwrap().push(json!(p.id));
            }
        }
    }
    // Bounded runner probes per tick, rotating so later waiting records are not starved.
    if !waiting.is_empty() {
        waiting.sort_by(|a, b| a.proposal_id.cmp(&b.proposal_id));
        let offset = (chrono::Utc::now().timestamp() / 120) as usize % waiting.len();
        waiting.rotate_left(offset);
        for rec in waiting.iter().take(MAX_PROBES_PER_TICK) {
            if let Some(row) = check_rework(root, rec, dry) { out["rework_harvested"].as_array_mut().unwrap().push(row); }
        }
    }
    if !dry { kick(root); }
    out
}

fn check_rework(root: &Path, rec: &VerificationRecord, dry: bool) -> Option<Value> {
    let dispatched = rec.fix_dispatched_at.clone().unwrap_or_default();
    if minutes_since(&dispatched) > WAITING_SESSION_TIMEOUT_HOURS * 60 {
        if dry { return None; }
        let _lock = try_lock(root, &rec.domain, &rec.proposal_id)?;
        let mut fresh = read_record(root, &rec.domain, &rec.proposal_id).filter(|r| r.state == "waiting_session")?;
        (fresh.state, fresh.escalation) = ("escalated".into(), Some("timeout".into()));
        fresh.last_error = Some(format!("返工会话超过 {WAITING_SESSION_TIMEOUT_HOURS} 小时未结束，已升级给主人"));
        finish_with_delivery(root, &mut fresh, None, &RealEngines);
        return None;
    }
    let snap = runners::poll_status(root, runner_opt(&rec.runner_id), &rec.session_id, 20, 6.0).ok()?;
    let failed = rework_session_failed(&snap, &dispatched);
    if !failed && !runners::replied_after_nonce(&snap, rec.fix_nonce.as_deref().unwrap_or("\u{0}"), &dispatched) { return None; }
    if dry { return Some(json!({"domain": rec.domain, "proposal_id": rec.proposal_id})); }
    let _ = proposals::persist_rework_harvest(root, &rec.domain, &rec.proposal_id, &snap);
    if failed {
        // The rework round's session failed / was cancelled: no QA, the record ends instead of waiting for 12 h.
        let _lock = try_lock(root, &rec.domain, &rec.proposal_id)?;
        let mut fresh = read_record(root, &rec.domain, &rec.proposal_id).filter(|r| r.state == "waiting_session")?;
        if let Ok(Some(p)) = proposals::read_proposal(root, &rec.domain, &rec.proposal_id) { fresh.session_summary = session_summary(root, &p); }
        let msg = format!("返工会话（第 {} 轮）{SESSION_FAILED_MSG}", fresh.current_round);
        fail(root, &mut fresh, &msg);
        return Some(json!({"domain": rec.domain, "proposal_id": rec.proposal_id, "round": rec.current_round, "session_failed": true}));
    }
    enqueue(root, &rec.domain, &rec.proposal_id, "rework", false, "verify").ok()?;
    Some(json!({"domain": rec.domain, "proposal_id": rec.proposal_id, "round": rec.current_round}))
}

/// A rework session that ended `failed` / `cancelled` after the ticket was sent (a stale snapshot from before the
/// ticket does not count: the runner must have updated it after dispatch, or 10 minutes must have passed).
fn rework_session_failed(snap: &runners::SessionSnapshot, dispatched: &str) -> bool {
    if !matches!(snap.state, runners::SessionState::Failed | runners::SessionState::Cancelled) || runners::is_active(snap) { return false; }
    let ts = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
    match (snap.updated_at.as_deref().and_then(ts), ts(dispatched)) {
        (Some(u), Some(d)) => u > d,
        _ => minutes_since(dispatched) >= 10,
    }
}

// ---- pipeline ----

fn set_state(root: &Path, rec: &mut VerificationRecord, st: &str) { rec.state = st.into(); let _ = save(root, rec); }
fn fail(root: &Path, rec: &mut VerificationRecord, msg: &str) {
    rec.last_error = Some(events::redact(msg, 400));
    rec.state = "error".into();
    // An earlier run's package must not outlive this error (console, receipt verdict mirror).
    rec.delivery = None;
    if let Some(r) = rec.rounds.last_mut() && r.finished_at.is_none() { r.finished_at = Some(iso_now()); }
    let _ = save(root, rec);
    metrics::record(root, rec);
    events::log(root, &format!("Verification error (domain={}, proposal_id={}): {}", rec.domain, rec.proposal_id, events::redact(msg, 160)));
    if let Ok(Some(p)) = proposals::read_proposal(root, &rec.domain, &rec.proposal_id) { delivery::notify(root, rec, &p); }
    crate::task_groups::check_join(root, &rec.domain, &rec.proposal_id);
}
/// Time-only budget wall (the LLM-call budget went with the AI reviewer).
fn budget_exceeded(rec: &VerificationRecord, cfg: &CodingLoopConfig) -> Option<String> {
    (minutes_since(&rec.budget_started_at) > cfg.budget_minutes).then(|| format!("验证+返工累计耗时超过 {} 分钟预算墙", cfg.budget_minutes))
}

/// Builds the delivery package and settles the final state (`ready` unless already blocked / escalated).
fn finish_with_delivery(root: &Path, rec: &mut VerificationRecord, cfg: Option<&CodingLoopConfig>, eng: &dyn Engines) {
    let Ok(Some(p)) = proposals::read_proposal(root, &rec.domain, &rec.proposal_id) else { return fail(root, rec, "审批提案已不存在") };
    let owned;
    let cfg = match cfg { Some(c) => c, None => { owned = config::load(root); &owned } };
    let final_state = if matches!(rec.state.as_str(), "blocked" | "escalated") { rec.state.clone() } else { "ready".into() };
    if final_state == "ready" { set_state(root, rec, "building_delivery"); }
    delivery::build(root, rec, &p, cfg, eng);
    if let Some(r) = rec.rounds.last_mut() && r.finished_at.is_none() { r.finished_at = Some(iso_now()); }
    rec.state = final_state;
    let _ = save(root, rec);
    metrics::record(root, rec);
    if let Some(tid) = rec.todo_id.as_deref() && let Some(d) = rec.delivery.as_ref() {
        let _ = crate::artifacts::attach(root, &rec.domain, tid, "verification_report", &format!("验收报告：{}", util::clip(&p.payload.title, 60)), &d.summary_markdown, "zeno-verify");
    }
    events::log(root, &format!("Verification finished (domain={}, proposal_id={}, state={}, tier={})", rec.domain, rec.proposal_id, rec.state, rec.risk_tier.as_deref().unwrap_or("-")));
    delivery::notify(root, rec, &p);
    // Full-auto card (design task-sessions.md §15.2 step 4): a delivery waits for the owner's confirmation (an
    // `unverified` one too: its notice says 「未核实」, it is never treated as verified).
    crate::auto_mode::after_review(root, &p, &rec.state);
    // Rework stopped on a failing round (round cap, same error, spread, budget, timeout): draft lessons (pending only).
    if rec.state == "escalated" && rec.rounds.last().is_some_and(round_failed) {
        crate::task_lessons::draft_detached(root, &rec.domain, &rec.proposal_id, crate::task_lessons::TRIGGER_REVIEW_FAIL);
    }
    // Task group (design §13.2 step 4): this card's review is over — its group may be complete now.
    crate::task_groups::check_join(root, &rec.domain, &rec.proposal_id);
}

/// A round that failed on evidence: a failed gate or a deterministic hard fail (non-code).
pub(crate) fn round_failed(r: &RoundRecord) -> bool {
    r.gates.iter().any(GateResult::is_failure) || !r.hard_fails.is_empty()
}

/// Blocked outcome: fingerprint + fuses (round cap, same-error) decide `blocked` vs `escalated`.
fn settle_blocked(root: &Path, rec: &mut VerificationRecord, cfg: &CodingLoopConfig, eng: &dyn Engines) {
    let fp = rec.rounds.last().and_then(delivery::failure_fingerprint);
    let prev = rec.rounds.iter().rev().nth(1).and_then(|r| r.failure_fingerprint.clone());
    if let Some(r) = rec.rounds.last_mut() { r.failure_fingerprint = fp.clone(); }
    set_state(root, rec, "needs_fix");
    let escalate = |rec: &mut VerificationRecord, code: &str, why: String| { (rec.state, rec.escalation, rec.last_error) = ("escalated".into(), Some(code.into()), Some(why)); };
    if rec.current_round >= rec.max_fix_rounds { escalate(rec, "round_cap", format!("已达返工上限（{}/{} 轮），需主人拍板", rec.current_round, rec.max_fix_rounds)); }
    else if fp.is_some() && fp == prev { escalate(rec, "same_error", "同错熔断：连续两轮失败指纹相同，原会话可能已卡死".into()); }
    else { rec.state = "blocked".into(); }
    // Active mode (opted in per repo): auto rework only after system-triggered runs, never after an owner re-run.
    // A rework round continues automatically only if the ticket that caused it was itself sent automatically.
    let auto_chain = rec.trigger == "auto" || (rec.trigger == "rework" && rec.rounds.iter().rev().nth(1).is_some_and(|r| r.auto_dispatched));
    // The pilot scope is re-read here: narrowing it in the console stops further automatic rounds.
    if rec.state == "blocked" && rec.mode == "active" && auto_chain && auto_scope_ok(root, rec) {
        match steward::auto_stop_reason(root, rec, cfg) {
            Some((code, why)) => escalate(rec, code, format!("自动返工已停止：{why}")),
            None => {
                if let Ok(Some(p)) = proposals::read_proposal(root, &rec.domain, &rec.proposal_id) { delivery::build(root, rec, &p, cfg, eng); }
                if let Some(r) = rec.rounds.last_mut() { r.finished_at = Some(iso_now()); }
                if steward::dispatch_fix(root, rec, "", "auto").is_ok() { return metrics::record(root, rec); }
                rec.state = "blocked".into();
            }
        }
    }
    finish_with_delivery(root, rec, Some(cfg), eng);
}

/// Auto rework is opened per repository (`config/projects.yaml` → `verify.mode: active`, design §8 decision 2);
/// non-code cards follow `coding_loop.general.auto_rework`. Everything else stays advisory.
fn effective_mode(rec: &VerificationRecord, root: &Path) -> String {
    if crate::auto_mode::forces_review_for(root, &rec.domain, &rec.proposal_id) { return "active".into(); }
    let active = if rec.is_general() { config::load(root).general.auto_rework }
        else { crate::projects::verify_config_for(root, &rec.repo_path).is_some_and(|c| c.mode.as_deref() == Some("active")) };
    if active { "active".into() } else { "advisory".into() }
}

/// A system-queued first run whose domain / repository left the coding-loop scope after it was queued: drop the
/// record (the owner can still run it by hand) and send the plain "session finished" notice the harvest held back.
fn cancel_out_of_scope(root: &Path, rec: &mut VerificationRecord, cfg: &CodingLoopConfig) -> bool {
    if rec.trigger != "auto" || rec.queued_action != "verify" || !rec.rounds.is_empty() || auto_scope_ok(root, rec) { return false; }
    let _ = fs::remove_file(record_path(root, &rec.domain, &rec.proposal_id));
    proposals::set_verification_summary(root, &rec.domain, &rec.proposal_id, proposals::VerificationSummary::default());
    rec.state = "cancelled".into();
    events::log(root, &format!("Verification cancelled: out of coding-loop scope (domain={}, proposal_id={})", rec.domain, rec.proposal_id));
    if !cfg.notify_on_harvest && let Ok(Some(p)) = proposals::read_proposal(root, &rec.domain, &rec.proposal_id) {
        proposals::notify_session_finished(root, &p, None);
    }
    true
}

/// The session's own summary for the verification page: `DELIVERY.md` for a non-code card when present, else the
/// session's last message (full text kept by the harvest, see [`proposals::read_session_summary`]).
pub(crate) fn session_summary(root: &Path, p: &ActionProposal) -> Option<SessionSummary> {
    // Head + end: the self-check list sits at the end of the message / DELIVERY.md.
    let cap = |t: &str| util::clip_middle(crate::brain::providers::redact_secrets(t).trim(), proposals::SESSION_SUMMARY_MAX);
    if let Some(md) = general::session_dir_of(p).and_then(|d| crate::task_session::read_delivery_md(&d)).filter(|t| !t.trim().is_empty()) {
        return Some(SessionSummary { source: "delivery_md".into(), text: cap(&md) });
    }
    proposals::read_session_summary(root, p).map(|t| SessionSummary { source: "session".into(), text: cap(&t) })
}

/// Diff base of this round. Pinned by the first round that recorded one and kept across rework rounds. Before that
/// it is the commit the session branch was created at (`merge_watch::branch_fork_point`, any runner), which also
/// corrects a wrong base pinned at approval (e.g. a runner that forked the worktree from the checkout's current branch
/// instead of `base_ref`); the mismatch is kept as a risk note.
fn round_base(root: &Path, rec: &mut VerificationRecord, p: &ActionProposal, receipt: &proposals::SessionExecutionReceipt) -> Option<String> {
    if let Some(b) = rec.rounds.iter().find_map(|r| r.base_sha.clone()) { return Some(b); }
    let fork = rec.branch.as_deref().filter(|_| p.payload.use_worktree)
        .and_then(|b| crate::merge_watch::branch_fork_point(root, Path::new(&rec.repo_path), b, rec.base_ref.as_deref()));
    let Some(fork) = fork else { return receipt.base_sha.clone() };
    if let Some(want) = receipt.base_sha.as_deref().filter(|w| *w != fork) {
        let short: String = fork.chars().take(10).collect();
        let base = rec.base_ref.clone().unwrap_or_else(|| want.chars().take(10).collect());
        rec.base_note = Some(format!("会话实际起点 {short} 与要求的 {base} 不一致（执行器可能从当前检出分支建的工作树），改动按实际起点统计"));
        let fixed = fork.clone();
        proposals::update_proposal(root, &rec.domain, &rec.proposal_id, |d| d.receipt.as_mut().is_some_and(|r| { r.base_sha = Some(fixed.clone()); true }));
        events::log(root, &format!("Verification base corrected to the session fork point (domain={}, proposal_id={})", rec.domain, rec.proposal_id));
    }
    Some(fork)
}

pub fn process(root: &Path, rec: &mut VerificationRecord, eng: &dyn Engines) {
    let cfg = config::load(root);
    if cancel_out_of_scope(root, rec, &cfg) { return; }
    rec.mode = effective_mode(rec, root);
    if rec.queued_action == "deliver" { rec.state = "building_delivery".into(); return finish_with_delivery(root, rec, Some(&cfg), eng); }
    let Ok(Some(p)) = proposals::read_proposal(root, &rec.domain, &rec.proposal_id) else { return fail(root, rec, "审批提案已不存在") };
    let Some(receipt) = p.receipt.clone() else { return fail(root, rec, "该提案没有任务会话执行回执") };
    rec.session_summary = session_summary(root, &p);
    // Automatic runs skip a failed / cancelled session (a rework round whose session failed ends here too); the owner
    // may have resumed it in the runner, so a manual run goes ahead.
    if receipt.session_failed() && rec.trigger != "manual" { return fail(root, rec, SESSION_FAILED_MSG); }
    // A slow rework round is still checked (evidence kept); the wall then stops further automatic rounds.
    if let Some(why) = budget_exceeded(rec, &cfg).filter(|_| rec.trigger != "rework") {
        (rec.state, rec.escalation) = ("escalated".into(), Some("budget".into()));
        rec.last_error = Some(why);
        return finish_with_delivery(root, rec, Some(&cfg), eng);
    }
    let round = rec.current_round;
    if rec.rounds.last().is_some_and(|r| r.round == round) { rec.rounds.pop(); }
    if rec.is_general() {
        rec.rounds.push(RoundRecord { round, started_at: iso_now(), ..Default::default() });
        let Some(dir) = general::session_dir_of(&p) else { return fail(root, rec, "该卡片没有会话目录，无法做非代码验收") };
        return general::check_deliverables(root, rec, &p, &dir, &cfg, eng);
    }
    let base_sha = round_base(root, rec, &p, &receipt);
    rec.rounds.push(RoundRecord { round, started_at: iso_now(), ..Default::default() });
    set_state(root, rec, "collecting_diff");

    let snap = match git_snap::snapshot(root, &git_snap::SnapInput {
        repo_path: Path::new(&rec.repo_path), branch: rec.branch.as_deref(), use_worktree: p.payload.use_worktree,
        base_ref: rec.base_ref.as_deref(), base_sha: base_sha.as_deref(),
    }) { Ok(s) => s, Err(e) => return fail(root, rec, &e) };
    rec.worktree_path = Some(snap.worktree_path.to_string_lossy().into_owned());
    {
        let r = rec.rounds.last_mut().unwrap();
        (r.base_sha, r.head_sha, r.diff, r.dirty_files, r.diff_hash) = (snap.base_sha.clone(), snap.head_sha.clone(), snap.diff.clone(), snap.dirty.clone(), snap.diff_hash.clone());
    }
    if !snap.is_git || snap.is_empty() {
        rec.risk_tier = Some("T0".into());
        rec.risk_reasons = vec![if snap.is_git { "无代码改动（纯排查/调研会话）".into() } else { "非 Git 目录，无法核验代码改动（结论不可核验）".into() }];
        rec.risk_reasons.extend(rec.base_note.clone());
        set_state(root, rec, "skipped_no_diff");
        return finish_with_delivery(root, rec, Some(&cfg), eng);
    }
    let repo_cfg = crate::projects::verify_config_for(root, &rec.repo_path);
    let trusted = rec.trust_modified_scripts && rec.trusted_diff_hash.is_some() && rec.trusted_diff_hash == snap.diff_hash;
    let a = policy::assess(&snap, repo_cfg.as_ref(), &cfg, trusted);
    (rec.risk_tier, rec.risk_reasons) = (Some(a.tier.clone()), a.reasons.clone());
    rec.risk_reasons.extend(rec.base_note.clone());
    let spread = steward::spread_alert(rec.rounds.iter().rev().nth(1), snap.diff.total_files, &a.tier, &a.sensitive);
    if let Some(s) = &spread { rec.risk_reasons.push(format!("扩散告警：{s}")); }
    {
        let r = rec.rounds.last_mut().unwrap();
        (r.risk_tier, r.sensitive, r.spread_alert) = (Some(a.tier.clone()), a.sensitive.clone(), spread);
    }
    set_state(root, rec, "running_gates");

    let (results, paused) = gates::run_all(root, &snap.worktree_path, &a.gates, cfg.total_gate_timeout_secs, &logs_dir(root, &rec.domain), &format!("{}-r{round}", rec.proposal_id));
    {
        let r = rec.rounds.last_mut().unwrap();
        (r.gates, r.paused_gates, r.gate_notes) = (results.clone(), paused, a.notes.clone());
    }
    // Paused gates (scripts modified by this diff) are a reminder, not a block: the round ends `ready` with the
    // conclusion `unverified` unless another gate failed. Trust-and-run re-runs them.
    if results.iter().any(GateResult::is_failure) { return settle_blocked(root, rec, &cfg, eng); }
    let _ = save(root, rec);
    // Baseline for mid-run change detection is taken after gates (they may legitimately write build artefacts) and
    // re-checked right before the package is built.
    let post_gate_hash = git_snap::current_diff_hash(root, &snap.worktree_path);
    eng.after_gates();
    if post_gate_hash.is_none() || git_snap::current_diff_hash(root, &snap.worktree_path) != post_gate_hash {
        return fail(root, rec, "验收期间工作树代码发生变化（可能仍有进程在改代码），本轮结论作废，请确认后重跑");
    }
    finish_with_delivery(root, rec, Some(&cfg), eng)
}

// ---- owner actions (HTTP) ----

fn fix_block_reason(rec: &VerificationRecord) -> Option<String> {
    if !runners::valid_session_id(&rec.session_id) { return Some("缺少有效的任务会话 ID".into()); }
    if !matches!(rec.state.as_str(), "blocked" | "escalated") { return Some("仅在验收阻塞或已升级时可发回返工".into()); }
    if rec.current_round >= config::HARD_MAX_FIX_ROUNDS { return Some(format!("已达返工硬上限 {} 轮", config::HARD_MAX_FIX_ROUNDS)); }
    let last = rec.rounds.last()?;
    if !round_failed(last) {
        return Some(if last.paused_gates.is_empty() { "没有可返工的失败门禁或阻塞项".into() } else { "门禁脚本被本次改动修改而暂停：请先核对脚本 diff 并「信任并运行门禁」".into() });
    }
    None
}
fn can_dismiss(rec: &VerificationRecord) -> bool { matches!(rec.state.as_str(), "blocked" | "escalated" | "error") }

fn view(rec: Option<&VerificationRecord>, cfg: &CodingLoopConfig) -> Value {
    json!({
        "ok": true, "enabled": cfg.enabled, "general_enabled": cfg.general.enabled, "mode": cfg.mode, "verification": rec,
        "can_fix": rec.is_some_and(|r| fix_block_reason(r).is_none()),
        "fix_block_reason": rec.and_then(fix_block_reason), "can_dismiss": rec.is_some_and(can_dismiss),
    })
}
pub(crate) fn err(status: u16, code: &str, msg: impl Into<String>) -> Http { (status, json!({"ok": false, "code": code, "error": msg.into()})) }
fn busy_or(e: String) -> Http {
    if let Some(m) = e.strip_prefix("busy: ") { err(409, "busy", m) }
    else if let Some(m) = e.strip_prefix("not_ready: ") { err(409, "not_ready", m) }
    else { err(400, "invalid", e) }
}

fn session_running(root: &Path, runner_id: &str, session_id: &str) -> bool {
    runners::valid_session_id(session_id)
        && runners::poll_status(root, runner_opt(runner_id), session_id, 1, 6.0)
            .is_ok_and(|s| s.state == runners::SessionState::Running)
}

pub fn api_get(root: &Path, domain: &str, pid: &str) -> Result<Http> {
    let cfg = config::load(root);
    if proposals::read_proposal(root, domain, pid)?.is_none() { return Ok(err(404, "not_found", "审批提案不存在")); }
    Ok((200, view(read_record(root, domain, pid).as_ref(), &cfg)))
}

pub fn api_verify(root: &Path, domain: &str, pid: &str, body: &Value) -> Result<Http> {
    let Some(p) = proposals::read_proposal(root, domain, pid)? else { return Ok(err(404, "not_found", "审批提案不存在")) };
    let Some(r) = p.receipt.as_ref().filter(|_| p.status == "executed" && p.kind == KIND_TASK_SESSION) else {
        return Ok(err(400, "invalid", "该提案尚未创建任务会话，无法验收"));
    };
    if session_running(root, &r.runner_id, &r.session_id) { return Ok(err(409, "not_ready", "任务会话仍在运行，请等会话结束后再验收")); }
    if r.pending_nonce.is_some() && r.harvested_at.is_none() { return Ok(err(409, "not_ready", "已向任务会话发送后续指令（如批准方案），等待其完成后再验收")); }
    if let Some(rec) = read_record(root, domain, pid) && rec.state == "waiting_session" {
        return Ok(err(409, "not_ready", "已发回原任务会话返工，正在等待会话结束；结束后会自动进入下一轮验收"));
    }
    match enqueue(root, domain, pid, "manual", body["trust_modified_scripts"] == true, "verify") {
        Ok(rec) => { kick(root); Ok((200, json!({"ok": true, "queued": true, "verification": rec}))) }
        Err(e) => Ok(busy_or(e)),
    }
}

fn owner_note(rec: &VerificationRecord, action: &str, note: &str) -> OwnerNote {
    OwnerNote { action: action.into(), note: note.into(), at: iso_now(), round: rec.current_round }
}

/// `POST …/verification/dismiss` `{note?}`: ignore the warnings and deliver. The action and its note are stored on
/// the record; a non-empty note drafts pending memory lessons.
pub fn api_dismiss(root: &Path, domain: &str, pid: &str, body: &Value) -> Result<Http> {
    let note = proposals::feedback_text(&body["note"]);
    {
        let Some(_lock) = try_lock(root, domain, pid) else { return Ok(err(409, "busy", "该提案的验收正在进行中，请稍后再试")) };
        let Some(mut rec) = read_record(root, domain, pid) else { return Ok(err(404, "not_found", "尚无验收记录")) };
        if !can_dismiss(&rec) { return Ok(err(409, "not_allowed", "仅在阻塞、已升级或异常时可忽略告警")); }
        rec.notes.push(owner_note(&rec, "dismiss", &note));
        save(root, &mut rec)?;
    }
    match enqueue(root, domain, pid, "manual", false, "deliver") {
        Ok(rec) => {
            kick(root);
            if !note.is_empty() { crate::task_lessons::draft_detached(root, domain, pid, crate::task_lessons::TRIGGER_DISMISS); }
            Ok((200, json!({"ok": true, "verification": rec})))
        }
        Err(e) => Ok(busy_or(e)),
    }
}

/// `POST …/fix` `{note?}`: send the rework ticket back to the original session (the note is appended to the ticket
/// and stored on the record; a non-empty note drafts pending memory lessons).
pub fn api_fix(root: &Path, domain: &str, pid: &str, body: &Value) -> Result<Http> {
    let note = proposals::feedback_text(&body["note"]);
    let Some(lock) = try_lock(root, domain, pid) else { return Ok(err(409, "busy", "该提案的验收正在进行中，请稍后再试")) };
    let Some(mut rec) = read_record(root, domain, pid) else { return Ok(err(404, "not_found", "尚无验收记录")) };
    if let Some(why) = fix_block_reason(&rec) { return Ok(err(409, "fix_not_allowed", why)); }
    match runners::probe_idle(root, runner_opt(&rec.runner_id), &rec.session_id) {
        Ok(true) => {}
        Ok(false) => return Ok(err(409, "not_ready", "任务会话仍在运行，暂不能发送返工单")),
        Err(e) => return Ok(err(502, "send_failed", events::redact(&format!("无法确认任务会话状态：{e}"), 240))),
    }
    rec.notes.push(owner_note(&rec, "fix", &note));
    match steward::dispatch_fix(root, &mut rec, &note, "owner") {
        Ok(message) => {
            drop(lock);
            if !note.is_empty() { crate::task_lessons::draft_detached(root, domain, pid, crate::task_lessons::TRIGGER_SEND_BACK); }
            Ok((200, json!({"ok": true, "verification": rec, "message": message})))
        }
        Err(e) => Ok(err(502, "send_failed", e)),
    }
}

/// 打回 of a delivery waiting for the owner's confirmation (full-auto, design task-sessions.md §15.2 step 4): sends the
/// owner's note back to the original session as a rework ticket. Unlike [`api_fix`] it also works on a passed
/// (`ready`) verification; the hard round cap, the idle probe and the dispatch path are the same.
pub fn owner_send_back(root: &Path, domain: &str, pid: &str, note: &str) -> Result<Http> {
    let Some(lock) = try_lock(root, domain, pid) else { return Ok(err(409, "busy", "该提案的验收正在进行中，请稍后再试")) };
    let Some(mut rec) = read_record(root, domain, pid) else { return Ok(err(409, "no_verification", "该任务没有验收记录，无法发回返工；可改为转手动")) };
    if !runners::valid_session_id(&rec.session_id) { return Ok(err(409, "fix_not_allowed", "缺少有效的任务会话 ID")); }
    if !matches!(rec.state.as_str(), "ready" | "blocked" | "escalated" | "error") { return Ok(err(409, "fix_not_allowed", "验收尚未结束，暂不能发回返工")); }
    if rec.current_round >= config::HARD_MAX_FIX_ROUNDS { return Ok(err(409, "fix_not_allowed", format!("已达返工硬上限 {} 轮，可改为转手动", config::HARD_MAX_FIX_ROUNDS))); }
    match runners::probe_idle(root, runner_opt(&rec.runner_id), &rec.session_id) {
        Ok(true) => {}
        Ok(false) => return Ok(err(409, "not_ready", "任务会话仍在运行，暂不能发送返工单")),
        Err(e) => return Ok(err(502, "send_failed", events::redact(&format!("无法确认任务会话状态：{e}"), 240))),
    }
    rec.notes.push(owner_note(&rec, "fix", note));
    match steward::dispatch_fix(root, &mut rec, note, "owner") {
        Ok(message) => {
            drop(lock);
            if !note.is_empty() { crate::task_lessons::draft_detached(root, domain, pid, crate::task_lessons::TRIGGER_SEND_BACK); }
            Ok((200, json!({"ok": true, "verification": rec, "message": message})))
        }
        Err(e) => Ok(err(502, "send_failed", e)),
    }
}

/// Routes `/api/proposals/:domain/:id/{verification|verify|fix|verification/dismiss|design[/approve|/revise]}`;
/// `None` = not a coding-loop path.
pub fn route(root: &Path, method: &str, path: &str, body: &Value) -> Option<Result<Http>> {
    let rest = path.strip_prefix("/api/proposals/")?;
    let segs: Vec<&str> = rest.split('/').collect();
    let (raw_dom, pid, tail) = match segs.as_slice() {
        [d, i, "verification"] => (*d, *i, "verification"),
        [d, i, "verify"] => (*d, *i, "verify"),
        [d, i, "fix"] => (*d, *i, "fix"),
        [d, i, "verification", "dismiss"] => (*d, *i, "dismiss"),
        [d, i, "design"] => (*d, *i, "design"),
        [d, i, "design", "approve"] => (*d, *i, "design_approve"),
        [d, i, "design", "revise"] => (*d, *i, "design_revise"),
        _ => return None,
    };
    Some((|| {
        if !proposals::valid_proposal_id(pid) { return Ok(err(400, "invalid", "proposal id 格式无效")); }
        let Some(domain) = (!matches!(raw_dom.trim(), "" | "all")).then(|| Todos::new(root).lookup(raw_dom)).transpose()?.flatten() else {
            return Ok(err(400, "invalid_domain", "domain 必须为单一明确域"));
        };
        match (method, tail) {
            ("GET", "verification") => api_get(root, &domain, pid),
            ("POST", "verify") => api_verify(root, &domain, pid, body),
            ("POST", "fix") => api_fix(root, &domain, pid, body),
            ("POST", "dismiss") => api_dismiss(root, &domain, pid, body),
            ("GET", "design") => design::api_get(root, &domain, pid),
            ("POST", "design_approve") => design::api_send(root, &domain, pid, body, true),
            ("POST", "design_revise") => design::api_send(root, &domain, pid, body, false),
            _ => Ok(err(405, "method_not_allowed", "method not allowed")),
        }
    })())
}

#[cfg(test)]
mod tests;
