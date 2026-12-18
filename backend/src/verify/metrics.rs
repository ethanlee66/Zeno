//! Coding-loop observability (M3): one row per finished round in `state/verifications/metrics.jsonl` and a
//! windowed summary (first-pass rate, rework convergence, escalations) for the console. Counts
//! only: no code, prompts or message text. (The reviewer false-positive figures went with the AI reviewer, 2026-12-15.)
use super::VerificationRecord;
use crate::{api::Http, util::{self, iso_now, s}};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

const KEEP_DAYS: i64 = 90;
const COMPACT_BYTES: u64 = 2 * 1024 * 1024;
const ESCALATIONS: &[&str] = &["round_cap", "same_error", "spread", "budget", "timeout", "other"];

fn path(root: &Path) -> PathBuf { root.join("state/verifications/metrics.jsonl") }

fn outcome(rec: &VerificationRecord) -> String {
    match rec.state.as_str() {
        "ready" => rec.delivery.as_ref().map(|d| d.conclusion.clone()).unwrap_or_else(|| "pass_with_notes".into()),
        "waiting_session" => "blocked".into(),
        st => st.into(),
    }
}

/// Appends the latest round's outcome (one write). Rows are de-duplicated by (proposal, round) at read time.
pub fn record(root: &Path, rec: &VerificationRecord) {
    let Some(r) = rec.rounds.last() else { return };
    let secs = |a: &str| chrono::DateTime::parse_from_rfc3339(a).ok().map(|t| t.timestamp());
    let end = r.finished_at.as_deref().and_then(secs).unwrap_or_else(|| chrono::Utc::now().timestamp());
    let row = json!({
        "ts": iso_now(), "domain": rec.domain, "proposal_id": rec.proposal_id, "kind": if rec.is_general() { "general" } else { "code" }, "round": r.round,
        "tier": r.risk_tier.clone().or(rec.risk_tier.clone()), "outcome": outcome(rec), "mode": rec.mode, "trigger": rec.trigger,
        "duration_s": secs(&r.started_at).map(|st| (end - st).max(0)), "llm_calls": rec.llm_calls,
        "gate_failures": r.gates.iter().filter(|g| g.is_failure()).count(), "paused_gates": r.paused_gates.len(), "hard_fails": r.hard_fails.len(),
        "auto_dispatched": r.auto_dispatched, "escalation": rec.escalation,
    });
    let p = path(root);
    let _ = util::append_jsonl(&p, &[row]);
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > COMPACT_BYTES) { compact(&p); }
}

/// Never rewrites from a failed or unparsable read (e.g. a Windows lock that outlasted `util::read`'s retries).
fn compact(p: &Path) {
    let Ok(text) = util::read_text(p) else { return };
    let rows = util::parse_jsonl(&text);
    if rows.is_empty() && !text.trim().is_empty() { return; }
    let cutoff = chrono::Utc::now() - chrono::Duration::days(KEEP_DAYS);
    let keep: Vec<Value> = rows.into_iter().filter(|r| chrono::DateTime::parse_from_rfc3339(&s(&r["ts"])).is_ok_and(|t| t >= cutoff)).collect();
    let body: String = keep.iter().map(|r| format!("{r}\n")).collect();
    let _ = util::atomic_write(p, body.as_bytes());
}

fn rate(n: u64, d: u64) -> Value { if d == 0 { Value::Null } else { json!(((n as f64 / d as f64) * 1000.0).round() / 1000.0) } }

fn stats(rows: &[&Value]) -> Value {
    // `unverified` (gates paused or none ran) counts as a delivered round but never as a pass.
    let pass = |o: &str| matches!(o, "pass" | "pass_with_notes");
    let (mut fp_pass, mut fp_total, mut dismissed, mut dur, mut dur_n) = (0u64, 0u64, 0u64, 0i64, 0i64);
    let mut esc: BTreeMap<&str, u64> = ESCALATIONS.iter().map(|e| (*e, 0)).collect();
    let mut tiers: BTreeMap<String, u64> = ["T0", "T1", "T2", "T3"].iter().map(|t| (t.to_string(), 0)).collect();
    let mut last_by_pid: BTreeMap<String, &Value> = BTreeMap::new();
    for r in rows {
        let o = s(&r["outcome"]);
        if r["round"] == 0 && matches!(o.as_str(), "pass" | "pass_with_notes" | "unverified" | "blocked" | "escalated") {
            fp_total += 1;
            if pass(&o) { fp_pass += 1; }
        }
        if o == "dismissed" { dismissed += 1; }
        if o == "escalated" { *esc.entry(ESCALATIONS.iter().find(|e| r["escalation"] == **e).copied().unwrap_or("other")).or_default() += 1; }
        if let Some(t) = r["tier"].as_str() { *tiers.entry(t.into()).or_default() += 1; }
        if let Some(d) = r["duration_s"].as_i64() { dur += d; dur_n += 1; }
        let pid = s(&r["proposal_id"]);
        if last_by_pid.get(&pid).is_none_or(|prev| prev["round"].as_u64() <= r["round"].as_u64()) { last_by_pid.insert(pid, r); }
    }
    // Rework convergence: proposals that went through ≥1 rework round and are no longer in flight.
    let reworked: Vec<&&Value> = last_by_pid.values().filter(|r| r["round"].as_u64().unwrap_or(0) >= 1 && r["auto_dispatched"] != true).collect();
    let converged = reworked.iter().filter(|r| pass(&s(&r["outcome"]))).count() as u64;
    json!({
        "verifications": last_by_pid.len(), "rounds": rows.len(),
        "first_pass": {"passed": fp_pass, "total": fp_total, "rate": rate(fp_pass, fp_total)},
        "rework": {"converged": converged, "total": reworked.len(), "rate": rate(converged, reworked.len() as u64)},
        "dismissed": dismissed, "avg_duration_s": if dur_n == 0 { Value::Null } else { json!(dur / dur_n) },
        "escalations": esc, "by_tier": tiers,
    })
}

/// Windowed summary: total + per domain. Rows de-duplicated by (proposal, round), last write wins.
pub fn summary(root: &Path, days: i64) -> Value {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(days.clamp(1, KEEP_DAYS));
    let mut dedup: BTreeMap<(String, u64), Value> = BTreeMap::new();
    for r in util::jsonl(&path(root)) {
        if chrono::DateTime::parse_from_rfc3339(&s(&r["ts"])).is_ok_and(|t| t >= cutoff) {
            dedup.insert((s(&r["proposal_id"]), r["round"].as_u64().unwrap_or(0)), r);
        }
    }
    let all: Vec<&Value> = dedup.values().collect();
    let mut by_domain = Map::new();
    let mut doms: Vec<String> = all.iter().map(|r| s(&r["domain"])).collect();
    doms.sort();
    doms.dedup();
    for d in doms {
        let rows: Vec<&Value> = all.iter().copied().filter(|r| r["domain"] == d.as_str()).collect();
        by_domain.insert(d, stats(&rows));
    }
    json!({"ok": true, "days": days, "total": stats(&all), "by_domain": by_domain})
}

pub fn api(root: &Path, days_raw: &str) -> Http { (200, summary(root, days_raw.trim().parse::<i64>().unwrap_or(7))) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_never_rewrites_from_a_failed_or_unparsable_read() {
        let tmp = util::test_root();
        let p = tmp.path().join("metrics.jsonl");
        std::fs::write(&p, "garbage\nmore garbage\n").unwrap();
        compact(&p);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "garbage\nmore garbage\n");
        let dir = tmp.path().join("dir.jsonl");
        std::fs::create_dir_all(&dir).unwrap();
        compact(&dir);
        assert!(dir.is_dir());
        let old = json!({"ts": "2000-01-01T00:00:00Z"});
        let fresh = json!({"ts": iso_now()});
        util::append_jsonl(&p, &[old, fresh.clone()]).unwrap();
        compact(&p);
        assert_eq!(util::jsonl(&p), [fresh]);
    }

    #[test]
    fn summary_dedups_rounds_and_computes_rates() {
        let tmp = util::test_root();
        let r = tmp.path();
        let now = iso_now();
        let row = |pid: &str, round: u64, outcome: &str, extra: Value| {
            let mut v = json!({"ts": now, "domain": "work", "proposal_id": pid, "round": round, "tier": "T2", "outcome": outcome, "duration_s": 60});
            for (k, x) in extra.as_object().unwrap() { v[k] = x.clone(); }
            v
        };
        util::append_jsonl(&path(r), &[
            row("p1", 0, "pass", json!({})),
            row("p2", 0, "blocked", json!({"gate_failures": 1, "auto_dispatched": true})),
            row("p2", 1, "pass_with_notes", json!({})),
            row("p3", 0, "error", json!({})), row("p3", 0, "blocked", json!({"gate_failures": 2})), // retried: last write wins
            row("p4", 0, "blocked", json!({"auto_dispatched": true})), row("p4", 1, "escalated", json!({"escalation": "same_error"})),
            row("p5", 0, "dismissed", json!({"tier": "T1"})),
            json!({"ts": "2020-01-01T00:00:00+00:00", "domain": "work", "proposal_id": "old", "round": 0, "outcome": "pass"}),
        ]).unwrap();
        let s7 = summary(r, 7);
        let t = &s7["total"];
        assert_eq!((t["verifications"].as_u64(), t["rounds"].as_u64()), (Some(5), Some(7)));
        assert_eq!((t["first_pass"]["passed"].as_u64(), t["first_pass"]["total"].as_u64()), (Some(1), Some(4)));
        assert_eq!((t["rework"]["converged"].as_u64(), t["rework"]["total"].as_u64()), (Some(1), Some(2)));
        assert!(t.get("false_positive").is_none(), "the reviewer false-positive proxy is gone: {t}");
        assert_eq!((t["dismissed"].as_u64(), t["escalations"]["same_error"].as_u64(), t["avg_duration_s"].as_i64()), (Some(1), Some(1), Some(60)));
        assert_eq!(s7["by_domain"]["work"]["verifications"], 5);
        assert_eq!(summary(tmp.path().join("nope").as_path(), 7)["total"]["verifications"].as_u64().unwrap_or(0), 0);
    }
}
