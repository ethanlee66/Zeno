//! Design-first two-phase execution (design §4.2, M4). Phase 1 (`design`): the task session only writes a plan;
//! harvest turns it into `design_ready` (plan kept in `<id>.design.md`, never verified, always notified).
//! The owner then approves (→ `implementing`, normal flow incl. verification) or sends revision notes (→ `design`).
//! Each follow-up carries a nonce; the next harvest needs a reply after it. Only the proposal lock is used here
//! (never the verify record lock), and `dispatching` is persisted before sending to stop double sends.
use super::{err, git_snap, runner_opt};
use crate::{
    api::Http, brain::providers::redact_secrets, events, i18n::Locale, next_input, prompts, proposals, runners,
    util::{self, Result, iso_now, s},
};
use serde_json::{Value, json};
use std::path::Path;

pub const DESIGN_PHASES_BLOCKING_VERIFY: &[&str] = &["design", "design_ready", "dispatching"];
const NOTE_MAX: usize = 800;
const STALE_DISPATCH_MINUTES: i64 = 2;

pub fn blocks_verification(p: &proposals::ActionProposal) -> bool {
    p.receipt.as_ref().and_then(|r| r.design_phase.as_deref()).is_some_and(|ph| DESIGN_PHASES_BLOCKING_VERIFY.contains(&ph))
}

/// Names what the owner reads before agreeing: the plan and the warning above it.
pub fn plan_hash(root: &Path, p: &proposals::ActionProposal) -> String {
    let warning = p.receipt.as_ref().and_then(|r| r.design_warning.clone());
    util::sha256(json!([proposals::read_design_plan(root, &p.domain, &p.id), warning]).to_string(), 32)
}

/// `GET /api/proposals/:domain/:id/design`
pub fn api_get(root: &Path, domain: &str, pid: &str) -> Result<Http> {
    let Some(p) = proposals::read_proposal(root, domain, pid)? else { return Ok(err(404, "not_found", "审批提案不存在")) };
    let r = p.receipt.as_ref();
    Ok((200, json!({
        "ok": true, "design_phase": r.and_then(|r| r.design_phase.clone()), "design_warning": r.and_then(|r| r.design_warning.clone()),
        "plan": proposals::read_design_plan(root, domain, pid), "plan_hash": plan_hash(root, &p),
    })))
}

/// After a design-phase harvest: flag code changes made during the "plan only" phase (cheap git check).
pub fn on_design_ready(root: &Path, domain: &str, pid: &str) {
    let Ok(Some(p)) = proposals::read_proposal(root, domain, pid) else { return };
    let Some(r) = p.receipt.as_ref() else { return };
    let snap = git_snap::snapshot(root, &git_snap::SnapInput {
        repo_path: Path::new(&r.repo_path), branch: r.branch.as_deref(), use_worktree: p.payload.use_worktree,
        base_ref: r.worktree.as_deref(), base_sha: r.base_sha.as_deref(),
    });
    let warning = match snap {
        Ok(s) if s.is_git && !s.is_empty() => Some(format!("方案阶段已改动 {} 个文件（要求只出方案），请先核对", s.diff.total_files)),
        _ => None,
    };
    if warning.is_some() {
        proposals::update_proposal(root, domain, pid, |doc| { doc.receipt.as_mut().is_some_and(|r| { r.design_warning = warning.clone(); true }) });
    }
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

/// `POST …/design/approve {note?, expected_hash?}` / `POST …/design/revise {note}`. `expected_hash`: only this plan is approved.
pub fn api_send(root: &Path, domain: &str, pid: &str, body: &Value, approve: bool) -> Result<Http> {
    let note: String = util::clean(&s(&body["note"])).chars().take(NOTE_MAX).collect();
    if !approve && note.trim().is_empty() { return Ok(err(400, "invalid", "请填写修改意见")); }
    let _lock = proposals::proposal_lock(root, domain, pid)?;
    let Some(mut doc) = proposals::read_proposal(root, domain, pid)? else { return Ok(err(404, "not_found", "审批提案不存在")) };
    let Some(r) = doc.receipt.as_ref().filter(|_| doc.status == "executed") else { return Ok(err(400, "invalid", "该提案尚未创建任务会话")) };
    let phase = r.design_phase.clone().unwrap_or_default();
    let stale_dispatch = phase == "dispatching" && super::minutes_since(r.nonce_sent_at.as_deref().unwrap_or("")) >= STALE_DISPATCH_MINUTES;
    if phase != "design_ready" && !stale_dispatch { return Ok(err(409, "not_allowed", "当前不在「方案待审」阶段")); }
    let expected = s(&body["expected_hash"]);
    if approve && !expected.trim().is_empty() && expected.trim() != plan_hash(root, &doc) { return Ok(err(409, "hash_mismatch", "方案内容已变化，请重新查看后再同意")); }
    match runners::probe_idle(root, runner_opt(&r.runner_id), &r.session_id) {
        Ok(true) => {}
        Ok(false) => return Ok(err(409, "not_ready", "任务会话仍在运行，请稍后再试")),
        Err(e) => return Ok(err(502, "send_failed", events::redact(&format!("无法确认任务会话状态：{e}"), 240))),
    }
    let nonce = super::short_nonce();
    let runner_id = r.runner_id.clone();
    let session_id = r.session_id.clone();
    {
        let r = doc.receipt.as_mut().unwrap();
        (r.design_phase, r.nonce_sent_at) = (Some("dispatching".into()), Some(iso_now()));
    }
    doc.updated_at = iso_now();
    proposals::save_proposal(root, &doc)?;
    let sent = runners::send_followup_with_meta(root, runner_opt(&runner_id), &session_id, &follow_up(crate::runtime::locale(root), approve, &nonce, &note),
        runners::FollowupMeta { via: Some(next_input::VIA_ZENO), release_ok: approve && next_input::authorizes_release(&note), ..Default::default() });
    let r = doc.receipt.as_mut().unwrap();
    let resp = match sent {
        Ok(_) => {
            r.design_phase = Some(if approve { "implementing" } else { "design" }.into());
            (r.pending_nonce, r.nonce_sent_at, r.harvested_at, r.design_warning) = (Some(nonce), Some(iso_now()), None, None);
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
    proposals::save_proposal(root, &doc)?;
    Ok(match resp {
        None => (200, json!({"ok": true, "proposal": doc, "message": if approve { "已批准方案并通知任务会话开始实现；完成后按常规流程收割与验收。" } else { "已把修改意见发回任务会话，等待新方案。" }})),
        Some(e) => (502, json!({"ok": false, "code": "send_failed", "error": e, "proposal": doc})),
    })
}

#[cfg(test)]
mod prompt_snapshots {
    use super::*;

    #[test]
    fn zh_prompt_snapshots() {
        use crate::prompts::assert_zh_snapshot as snap;
        snap("design_follow_up", &[follow_up(Locale::ZhCn, true, "n1", "注意兼容"), follow_up(Locale::ZhCn, true, "n2", ""), follow_up(Locale::ZhCn, false, "n3", "改成两步")].join("\n=====\n"), None);
    }

    #[test]
    fn en_prompts() {
        let out = [follow_up(Locale::En, true, "n1", "keep it compatible"), follow_up(Locale::En, false, "n2", "two steps")].join("\n");
        crate::prompts::assert_en("design_follow_up", &out);
        assert!(out.contains("## Design approved [ref:n1]") && out.contains("## Design needs changes [ref:n2]"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_plan_that_was_read_is_approved() {
        let tmp = util::test_root();
        let r = tmp.path();
        let card = proposals::create_session_proposal(r, proposals::CreateSessionProposalInput { domain: "personal".into(), title: "Compare".into(), prompt: "Compare them".into(), ..Default::default() }).unwrap();
        let plan = proposals::design_plan_path(r, "personal", &card.id);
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
        // The runner is gone, so these get as far as asking it.
        assert_eq!((approve(json!({"expected_hash": hash()})), approve(json!({}))), ("send_failed".into(), "send_failed".into()));
        let read = hash();
        doc["receipt"]["design_warning"] = json!("2 files changed");
        util::write_json(&path, &doc).unwrap();
        assert_eq!(approve(json!({"expected_hash": read})), "hash_mismatch");
    }
}
