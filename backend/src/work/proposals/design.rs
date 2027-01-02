//! Design-first two-phase execution (design §4.2, M4). Phase 1 (`design`): the task session only writes a plan;
//! harvest turns it into `design_ready` (plan kept in `<id>.design.md`, never verified, always notified).
//! The owner then approves (→ `implementing`, normal flow incl. verification) or sends revision notes (→ `design`).
//! Each follow-up carries a nonce; the next harvest needs a reply after it. Only the proposal lock is used here
//! (never the verify record lock), and `dispatching` is persisted before sending to stop double sends.
use crate::{
    base::{http::Http, events, i18n::Locale, prompts, util::{self, Result, iso_now, redact_secrets, s}},
    data::{
        card_store, git_tools::{self, branch_fork_point, rev_parse}, next_input, todos::Todos,
        records::{card::{ActionProposal, SessionExecutionReceipt, valid_proposal_id}, runner},
    },
    engines::runners,
};
use serde_json::{Value, json};
use std::path::Path;

const NOTE_MAX: usize = 800;
const STALE_DISPATCH_MINUTES: i64 = 2;

/// Whether this message to the session is the owner's go for the plan ([`follow_up`]).
pub(crate) fn is_approval(m: &runner::SessionMessage) -> bool {
    m.via.as_deref() == Some(next_input::VIA_ZENO) && [Locale::ZhCn, Locale::En].into_iter()
        .any(|loc| prompts::text(loc, "design.approved").split("{nonce}").next().is_some_and(|head| m.text.starts_with(head)))
}

/// Names what the owner reads before agreeing: the plan and the warning above it.
pub fn plan_hash(root: &Path, p: &ActionProposal) -> String {
    let warning = p.receipt.as_ref().and_then(|r| r.design_warning.clone());
    util::sha256(json!([card_store::read_design_plan(root, &p.domain, &p.id), warning]).to_string(), 32)
}

/// `GET /api/proposals/:domain/:id/design`
pub fn api_get(root: &Path, domain: &str, pid: &str) -> Result<Http> {
    let Some(p) = card_store::read_proposal(root, domain, pid)? else { return Ok(err(404, "not_found", "审批提案不存在")) };
    let r = p.receipt.as_ref();
    Ok((200, json!({
        "ok": true, "design_phase": r.and_then(|r| r.design_phase.clone()), "design_warning": r.and_then(|r| r.design_warning.clone()),
        "plan": card_store::read_design_plan(root, domain, pid), "plan_hash": plan_hash(root, &p),
    })))
}

/// The session's workspace first, then every other worktree it has checked out; only those with changes.
fn changed(root: &Path, p: &ActionProposal) -> Vec<git_tools::Snapshot> {
    let Some(r) = p.receipt.as_ref() else { return vec![] };
    let main = git_tools::SnapInput {
        repo_path: Path::new(&r.repo_path), branch: r.branch.as_deref(), use_worktree: p.payload.use_worktree,
        base_ref: r.worktree.as_deref(), base_sha: r.base_sha.as_deref(),
    };
    let mut out = vec![git_tools::snapshot(root, &main)];
    for w in r.attached_worktrees.iter().filter(|w| Some(&w.worktree_path) != r.worktree_path.as_ref()) {
        let Some(branch) = w.branch.as_deref() else { continue };
        let repo_path = Path::new(&w.repo_path);
        let fork = branch_fork_point(root, repo_path, branch, w.base_ref.as_deref());
        out.push(git_tools::snapshot(root, &git_tools::SnapInput {
            repo_path, branch: Some(branch), use_worktree: true, base_ref: w.base_ref.as_deref(), base_sha: fork.as_deref(),
        }));
    }
    out.into_iter().flatten().filter(|s| s.is_git && !s.is_empty()).collect()
}

fn mark(changed: &[git_tools::Snapshot]) -> Option<String> {
    let mut marks: Vec<String> = changed.iter().map(|s| util::sha256(json!([s.head_sha, s.diff_hash, s.changed_paths()]).to_string(), 24)).collect();
    if marks.len() < 2 { return marks.pop(); }
    marks.sort();
    Some(util::sha256(json!(marks).to_string(), 24))
}

/// What the session's code looks like before a plan-only turn, so that earlier turns' changes are not blamed on it.
/// Another plan-only turn keeps the first one's mark: a change made while planning is reported until the owner approves.
/// `None` without a git workspace, or while nothing has changed.
pub(crate) fn plan_base(root: &Path, p: &ActionProposal) -> Option<String> {
    if p.is_planning() { return p.receipt.as_ref()?.design_base.clone(); }
    mark(&changed(root, p))
}

/// [`plan_base`] of a session about to start: its worktree or checkout may already hold changes.
pub(crate) fn start_mark(root: &Path, p: &ActionProposal, repo_path: &str, branch: Option<&str>) -> Option<String> {
    if !p.payload.design_first { return None; }
    let base_ref = p.payload.base_ref.clone();
    let base_sha = rev_parse(root, Path::new(repo_path), base_ref.as_deref().unwrap_or("HEAD"));
    let receipt = SessionExecutionReceipt {
        repo_path: repo_path.into(), branch: branch.map(str::to_string), worktree: base_ref, base_sha, ..Default::default()
    };
    mark(&changed(root, &ActionProposal { receipt: Some(receipt), ..p.clone() }))
}

/// After a design-phase harvest: flag code changes made during the "plan only" phase (cheap git check).
pub fn on_design_ready(root: &Path, domain: &str, pid: &str) {
    let Ok(Some(p)) = card_store::read_proposal(root, domain, pid) else { return };
    if !p.receipt.as_ref().is_some_and(SessionExecutionReceipt::is_design_ready) { return; }
    let changed = changed(root, &p);
    if changed.is_empty() || p.receipt.as_ref().and_then(|r| r.design_base.clone()) == mark(&changed) { return; }
    let files: usize = changed.iter().map(|s| s.files.len()).sum();
    let warning = format!("方案阶段已改动 {files} 个文件（要求只出方案），请先核对");
    card_store::update_proposal(root, domain, pid, |doc| { doc.receipt.as_mut().is_some_and(|r| { r.design_warning = Some(warning.clone()); true }) });
}

fn follow_up(loc: Locale, approve: bool, nonce: &str, note: &str) -> String {
    let note = redact_secrets(note.trim());
    if approve {
        let mut t = prompts::tr(loc, "design.approved", &[("nonce", nonce)]);
        if !note.is_empty() { t.push_str(&prompts::tr(loc, "design.owner_note", &[("note", &note)])); }
        t.push_str(prompts::text(loc, "design.constraints"));
        t
    } else {
        prompts::tr(loc, "design.revise", &[("nonce", nonce), ("note", &note)])
    }
}

/// `POST …/design/approve {note?, expected_hash}` / `POST …/design/revise {note}`. `expected_hash`: only this plan is approved.
pub fn api_send(root: &Path, domain: &str, pid: &str, body: &Value, approve: bool) -> Result<Http> {
    let note: String = util::clean(&s(&body["note"])).chars().take(NOTE_MAX).collect();
    if !approve && note.trim().is_empty() { return Ok(err(400, "invalid", "请填写修改意见")); }
    let _lock = card_store::proposal_lock(root, domain, pid)?;
    let Some(mut doc) = card_store::read_proposal(root, domain, pid)? else { return Ok(err(404, "not_found", "审批提案不存在")) };
    let Some(r) = doc.receipt.as_ref().filter(|_| doc.status == "executed") else { return Ok(err(400, "invalid", "该提案尚未创建任务会话")) };
    let phase = r.design_phase.clone().unwrap_or_default();
    let stale_dispatch = phase == "dispatching" && minutes_since(r.nonce_sent_at.as_deref().unwrap_or("")) >= STALE_DISPATCH_MINUTES;
    if !r.is_design_ready() && !stale_dispatch { return Ok(err(409, "not_allowed", "当前不在「方案待审」阶段")); }
    let expected = s(&body["expected_hash"]);
    if approve && expected.trim().is_empty() { return Ok(crate::base::http::error_tr(root, 400, "expected_hash_required", &[])); }
    if approve && expected.trim() != plan_hash(root, &doc) { return Ok(err(409, "hash_mismatch", "方案内容已变化，请重新查看后再同意")); }
    let _place = match crate::work::crews::hold(root, &crate::data::records::scope::Scope::session(domain, pid)) { Ok(place) => place, Err(why) => return Ok(err(409, "crew_busy", why)) };
    match runners::probe_idle(root, runner_opt(&r.runner_id), &r.session_id) {
        Ok(true) => {}
        Ok(false) => return Ok(err(409, "not_ready", "任务会话仍在运行，请稍后再试")),
        Err(e) => return Ok(err(502, "send_failed", events::redact(&format!("无法确认任务会话状态：{e}"), 240))),
    }
    let nonce = short_nonce();
    let runner_id = r.runner_id.clone();
    let session_id = r.session_id.clone();
    let answered = r.turn;
    let design_base = if approve { None } else { plan_base(root, &doc) };
    {
        let r = doc.receipt.as_mut().unwrap();
        (r.design_phase, r.nonce_sent_at) = (Some("dispatching".into()), Some(iso_now()));
    }
    doc.updated_at = iso_now();
    card_store::save_proposal(root, &doc)?;
    let sent = runners::send_followup_with_meta(root, runner_opt(&runner_id), &session_id, &follow_up(crate::base::runtime::locale(root), approve, &nonce, &note),
        runners::FollowupMeta { via: Some(next_input::VIA_ZENO), release_ok: approve && next_input::authorizes_release(&note), plan_only: !approve, ..Default::default() });
    let r = doc.receipt.as_mut().unwrap();
    let resp = match sent {
        Ok(_) => {
            r.design_phase = Some(if approve { "implementing" } else { "design" }.into());
            (r.pending_nonce, r.nonce_sent_at, r.harvested_at, r.design_warning) = (Some(nonce), Some(iso_now()), None, None);
            (r.turn, r.design_base) = (r.turn + 1, design_base);
            (r.session_status, r.finished_at) = (Some("running".into()), None);
            doc.last_error = None;
            events::log(root, &format!("Design follow-up sent (domain={domain}, proposal_id={pid}, approve={approve})"));
            None
        }
        Err(e) => {
            r.design_phase = Some("design_ready".into());
            doc.last_error = Some(events::redact(&format!("发送失败：{e}"), 300));
            doc.last_error.clone()
        }
    };
    doc.updated_at = iso_now();
    card_store::save_proposal(root, &doc)?;
    // The answered turn is over; the one it started is reported on its own.
    if resp.is_none() { crate::work::dispatch_records::hooks::on_design_sent(root, &doc, answered, approve, &note); }
    Ok(match resp {
        None => (200, json!({"ok": true, "proposal": doc, "message": if approve { "已批准方案并通知任务会话开始实现；完成后按常规流程收割与验收。" } else { "已把修改意见发回任务会话，等待新方案。" }})),
        Some(e) => (502, json!({"ok": false, "code": "send_failed", "error": e, "proposal": doc})),
    })
}

pub(crate) fn err(status: u16, code: &str, msg: impl Into<String>) -> Http {
    (status, json!({"ok": false, "code": code, "error": msg.into()}))
}

fn minutes_since(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_minutes())
        .unwrap_or(0)
}

fn short_nonce() -> String {
    util::sha256(format!("{}|{}|{:?}", iso_now(), std::process::id(), std::time::Instant::now()), 10)
}

pub(crate) fn runner_opt(runner_id: &str) -> Option<&str> {
    let s = runner_id.trim();
    (!s.is_empty()).then_some(s)
}

/// Routes `/api/proposals/:domain/:id/design[/approve|/revise]`; `None` = not a design path.
pub fn route(root: &Path, method: &str, path: &str, body: &Value) -> Option<Result<Http>> {
    let rest = path.strip_prefix("/api/proposals/")?;
    let segs: Vec<&str> = rest.split('/').collect();
    let (raw_dom, pid, tail) = match segs.as_slice() {
        [d, i, "design"] => (*d, *i, "design"),
        [d, i, "design", "approve"] => (*d, *i, "design_approve"),
        [d, i, "design", "revise"] => (*d, *i, "design_revise"),
        _ => return None,
    };
    Some((|| {
        if !valid_proposal_id(pid) {
            return Ok(err(400, "invalid", "proposal id 格式无效"));
        }
        let Some(domain) = (!matches!(raw_dom.trim(), "" | "all"))
            .then(|| Todos::new(root).lookup(raw_dom))
            .transpose()?
            .flatten()
        else {
            return Ok(err(400, "invalid_domain", "domain 必须为单一明确域"));
        };
        match (method, tail) {
            ("GET", "design") => api_get(root, &domain, pid),
            ("POST", "design_approve") => api_send(root, &domain, pid, body, true),
            ("POST", "design_revise") => api_send(root, &domain, pid, body, false),
            _ => Ok(err(405, "method_not_allowed", "method not allowed")),
        }
    })())
}

#[cfg(test)]
mod prompt_snapshots {
    use super::*;

    #[test]
    fn zh_prompt_snapshots() {
        use crate::base::prompts::assert_zh_snapshot as snap;
        snap("design_follow_up", &[follow_up(Locale::ZhCn, true, "n1", "注意兼容"), follow_up(Locale::ZhCn, true, "n2", ""), follow_up(Locale::ZhCn, false, "n3", "改成两步")].join("\n=====\n"), None);
    }

    #[test]
    fn en_prompts() {
        let out = [follow_up(Locale::En, true, "n1", "keep it compatible"), follow_up(Locale::En, false, "n2", "two steps")].join("\n");
        crate::base::prompts::assert_en("design_follow_up", &out);
        assert!(out.contains("## Design approved [ref:n1]") && out.contains("## Design needs changes [ref:n2]"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::proposals;

    #[test]
    fn only_the_plan_that_was_read_is_approved() {
        let tmp = util::test_root();
        let r = tmp.path();
        let card = proposals::create_session_proposal(r, proposals::CreateSessionProposalInput { domain: "personal".into(), title: "Compare".into(), prompt: "Compare them".into(), ..Default::default() }).unwrap();
        let plan = card_store::design_plan_path(r, "personal", &card.id);
        let path = plan.with_file_name(format!("{}.json", card.id));
        let mut doc = util::read_json(&path);
        doc["status"] = json!("executed");
        doc["receipt"] = json!({"session_id": "sess-12345678", "runner_id": "external:gone", "design_phase": "design_ready"});
        util::write_json(&path, &doc).unwrap();
        std::fs::write(&plan, "Plan A").unwrap();
        let hash = || api_get(r, "personal", &card.id).unwrap().1["plan_hash"].as_str().unwrap().to_string();
        let approve = |body: Value| s(&api_send(r, "personal", &card.id, &body, true).unwrap().1["code"]);
        let read = hash();
        std::fs::write(&plan, "Plan B").unwrap();
        assert_eq!(approve(json!({"expected_hash": read})), "hash_mismatch");
        // The runner is gone, so this gets as far as asking it; without the hash nothing shows which plan was read.
        assert_eq!((approve(json!({"expected_hash": hash()})), approve(json!({}))), ("send_failed".into(), "expected_hash_required".into()));
        let read = hash();
        doc["receipt"]["design_warning"] = json!("2 files changed");
        util::write_json(&path, &doc).unwrap();
        assert_eq!(approve(json!({"expected_hash": read})), "hash_mismatch");
    }

    #[test]
    fn a_change_made_while_planning_is_flagged_until_approval_in_every_worktree() {
        use crate::data::records::runner::AttachedWorktree;
        use git_tools::tests::{g, repo_with_worktree};
        let tmp = util::test_root();
        let r = tmp.path();
        let (repo, wt, base) = repo_with_worktree(&r.join("a"), "zeno/plan-a");
        let (repo_b, wt_b, base_b) = repo_with_worktree(&r.join("b"), "zeno/plan-b");
        std::fs::write(wt.join("before.txt"), "earlier work\n").unwrap();
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let card = proposals::create_session_proposal(r, proposals::CreateSessionProposalInput { domain: "personal".into(), title: "Plan".into(), prompt: "Plan it".into(), ..Default::default() }).unwrap();
        // The session starts in a worktree that already holds changes: those are not the plan's.
        let mut doc = card.clone();
        (doc.payload.use_worktree, doc.payload.design_first, doc.payload.base_ref) = (true, true, Some("main".into()));
        let design_base = start_mark(r, &doc, &text(&repo), Some("zeno/plan-a"));
        assert!(design_base.is_some());
        let attached = |repo: &Path, wt: &Path, branch: &str| AttachedWorktree { repo_path: text(repo), worktree_path: text(wt), branch: Some(branch.into()), base_ref: Some("main".into()) };
        doc.receipt = Some(SessionExecutionReceipt {
            repo_path: text(&repo), worktree_path: Some(text(&wt)), branch: Some("zeno/plan-a".into()), worktree: Some("main".into()),
            base_sha: Some(base), design_phase: Some("design_ready".into()), design_base: design_base.clone(), ..Default::default()
        });
        let check = |doc: &mut ActionProposal| {
            doc.receipt.as_mut().unwrap().design_warning = None;
            card_store::save_proposal(r, doc).unwrap();
            on_design_ready(r, &doc.domain, &doc.id);
            card_store::read_proposal(r, &doc.domain, &doc.id).unwrap().unwrap().receipt.unwrap().design_warning
        };
        assert_eq!(check(&mut doc), None);

        // It checks out a second repository; the first worktree is no longer the receipt's main one.
        let rc = doc.receipt.as_mut().unwrap();
        rc.attached_worktrees = vec![attached(&repo, &wt, "zeno/plan-a"), attached(&repo_b, &wt_b, "zeno/plan-b")];
        (rc.repo_path, rc.worktree_path, rc.branch, rc.base_sha) = (text(&repo_b), Some(text(&wt_b)), Some("zeno/plan-b".into()), Some(base_b));
        assert_eq!(check(&mut doc), None, "an untouched worktree is no change");
        std::fs::write(wt.join("while-planning.txt"), "x\n").unwrap();
        g(&wt, &["add", "-A"]);
        g(&wt, &["commit", "-q", "-m", "too early"]);
        assert!(check(&mut doc).is_some_and(|w| w.contains("2 个文件")));

        // Another version of the plan, without touching anything: still flagged. Approved: later plans start afresh.
        assert_eq!(plan_base(r, &doc), design_base);
        assert!(check(&mut doc).is_some());
        doc.receipt.as_mut().unwrap().design_phase = Some("implementing".into());
        doc.receipt.as_mut().unwrap().design_base = plan_base(r, &doc);
        assert_eq!(check(&mut doc), None);
    }
}
