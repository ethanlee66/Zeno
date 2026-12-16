//! Bounded rework (design §3.5, M3): sends the structured rework ticket back to the original task session — on the
//! owner's click, or automatically in `active` mode (opted in per repo) — behind four fuses: round cap and
//! same-error fingerprint (decided in `settle_blocked`), spread (file-count growth / new sensitive paths) and the
//! cumulative time budget wall. Only owner actions reset the budget, so auto rounds can never extend it.
use super::{RoundRecord, VerificationRecord, budget_exceeded, config::CodingLoopConfig, delivery, runner_opt, save, short_nonce};
use crate::{events, runners, util::{Result, iso_now}};
use std::path::Path;

pub const SPREAD_MAX_NEW_FILES: i64 = 10;

/// Dispatches the rework ticket. Caller holds the record lock. The intent (`dispatching_fix` + nonce) is persisted
/// before sending so a crash mid-send is recovered as `error` and never resent; a send failure restores the state.
pub fn dispatch_fix(root: &Path, rec: &mut VerificationRecord, note: &str, by: &str) -> Result<String> {
    let prev_state = rec.state.clone();
    let nonce = short_nonce();
    let ticket = if rec.is_general() {
        let p = crate::proposals::read_proposal(root, &rec.domain, &rec.proposal_id).ok().flatten();
        super::general::fix_ticket(root, rec, p.as_ref(), &nonce, note)
    } else { delivery::fix_ticket(rec, &nonce, note) };
    (rec.fix_nonce, rec.state) = (Some(nonce), "dispatching_fix".into());
    save(root, rec)?;
    match runners::send_followup(root, runner_opt(&rec.runner_id), &rec.session_id, &ticket) {
        Ok(_) => {
            let now = iso_now();
            rec.current_round += 1;
            if let Some(r) = rec.rounds.last_mut() { r.fix_dispatched_at = Some(now.clone()); r.auto_dispatched = by == "auto"; }
            (rec.fix_dispatched_at, rec.state, rec.last_error) = (Some(now.clone()), "waiting_session".into(), None);
            if by == "owner" { (rec.budget_started_at, rec.llm_calls) = (now, 0); }
            save(root, rec)?;
            events::log(root, &format!("Verification rework dispatched (domain={}, proposal_id={}, round={}, by={by})", rec.domain, rec.proposal_id, rec.current_round));
            Ok(format!("已把返工单（第 {}/{} 轮）发回原任务会话；会话结束后自动进入下一轮验收。", rec.current_round, rec.max_fix_rounds))
        }
        Err(e) => {
            let msg = events::redact(&format!("返工单发送失败：{e}"), 300);
            (rec.state, rec.last_error) = (prev_state, Some(msg.clone()));
            save(root, rec)?;
            Err(msg)
        }
    }
}

/// Spread fuse input (computed for every rework round): file-count growth > 10, or new sensitive paths that pushed
/// the tier to T3.
pub fn spread_alert(prev: Option<&RoundRecord>, files: usize, tier: &str, sensitive: &[String]) -> Option<String> {
    let prev = prev?;
    let grown = files as i64 - prev.diff.total_files as i64;
    if grown > SPREAD_MAX_NEW_FILES { return Some(format!("返工后改动文件净增 {grown} 个（上限 {SPREAD_MAX_NEW_FILES}）")); }
    let fresh: Vec<&String> = sensitive.iter().filter(|s| !prev.sensitive.contains(s)).collect();
    (tier == "T3" && prev.risk_tier.as_deref() != Some("T3") && !fresh.is_empty())
        .then(|| format!("返工新触及敏感路径并升级为 T3：{}", fresh.iter().take(3).map(|s| s.as_str()).collect::<Vec<_>>().join("、")))
}

/// Why active-mode auto-rework must stop (→ `escalated`), as (metrics code, reason). The runner probe fails closed.
pub fn auto_stop_reason(root: &Path, rec: &VerificationRecord, cfg: &CodingLoopConfig) -> Option<(&'static str, String)> {
    if let Some(a) = rec.rounds.last().and_then(|r| r.spread_alert.clone()) { return Some(("spread", format!("扩散熔断：{a}"))); }
    if let Some(b) = budget_exceeded(rec, cfg) { return Some(("budget", format!("预算墙：{b}"))); }
    match runners::probe_idle(root, runner_opt(&rec.runner_id), &rec.session_id) {
        Ok(true) => None,
        Ok(false) => Some(("other", "任务会话仍在运行，未自动发送返工单".into())),
        Err(e) => Some(("other", events::redact(&format!("无法确认任务会话状态，未自动发送返工单：{e}"), 200))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_fuse_triggers_on_growth_or_new_sensitive_t3() {
        let prev = RoundRecord { risk_tier: Some("T2".into()), sensitive: vec![], diff: super::super::git_snap::DiffStats { total_files: 3, ..Default::default() }, ..Default::default() };
        assert!(spread_alert(None, 50, "T3", &["a".into()]).is_none(), "first round never spreads");
        assert!(spread_alert(Some(&prev), 14, "T2", &[]).unwrap().contains("净增 11"));
        assert!(spread_alert(Some(&prev), 13, "T2", &[]).is_none());
        assert!(spread_alert(Some(&prev), 4, "T3", &["src/auth/a.rs".into()]).unwrap().contains("src/auth/a.rs"));
        let prev3 = RoundRecord { risk_tier: Some("T3".into()), sensitive: vec!["src/auth/a.rs".into()], ..prev.clone() };
        assert!(spread_alert(Some(&prev3), 4, "T3", &["src/auth/a.rs".into(), "src/auth/b.rs".into()]).is_none(), "already T3");
    }
}
