//! End-to-end coding-loop tests: real temp git repo + worktree, fake external runner, injected fake reply drafting.
//! There is no AI reviewer any more (2026-12-15): outcomes come from gates (code) and hard fails (non-code).
use super::*;
use crate::{proposals::{CreateSessionProposalInput, create_session_proposal}, testkit::{root_with_domains, set_external_runner, write_exec_script}, util::s};
use git_snap::tests::{g, repo_with_worktree};

#[derive(Default)]
struct Fake { after_gates: Option<Box<dyn Fn()>> }
impl Engines for Fake {
    fn after_gates(&self) { if let Some(h) = &self.after_gates { h(); } }
    fn compose(&self, _: &Path, d: outbox::NewDraft) -> Result<outbox::Draft> {
        Ok(outbox::Draft { id: "od_0123456789abcdef".into(), domain: d.domain, channel: d.channel, to: d.to, text: "好的".into(), intent: d.intent, todo_id: d.todo_id, source_ids: d.source_ids, status: "draft".into(), created_at: iso_now(), updated_at: iso_now() })
    }
}

struct Env { _tmp: tempfile::TempDir, root: PathBuf, repo: PathBuf, wt: PathBuf, pid: String }
impl Env {
    fn r(&self) -> &Path { &self.root }
    fn rec(&self) -> VerificationRecord { util::read_typed::<VerificationRecord>(&record_path(&self.root, "work", &self.pid)).unwrap().unwrap() }
    fn post(&self, tail: &str, body: Value) -> Http { route(&self.root, "POST", &format!("/api/proposals/work/{}/{tail}", self.pid), &body).unwrap().unwrap() }
    fn get(&self) -> Http { route(&self.root, "GET", &format!("/api/proposals/work/{}/verification", self.pid), &Value::Null).unwrap().unwrap() }
    fn post_get(&self, tail: &str) -> Http { route(&self.root, "GET", &format!("/api/proposals/work/{}/{tail}", self.pid), &Value::Null).unwrap().unwrap() }
    fn show(&self, doc: Value) { util::write_json(&self.root.join("session_show.json"), &doc).unwrap(); }
    fn commit(&self, file: &str, body: &str) { fs::write(self.wt.join(file), body).unwrap(); g(&self.wt, &["add", "-A"]); g(&self.wt, &["commit", "-q", "-m", "wip"]); }
}

/// `gate_cmd` is the configured gate argv (JSON array literal).
fn setup(gate_cmd: &str, coding_loop: Value) -> Env {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
    let r = fs::canonicalize(tmp.path()).unwrap();
    let (repo, wt, base) = repo_with_worktree(&r, "zeno/fix-a");
    write_exec_script(&r, "gates/unit.sh", "#!/bin/sh\nif grep -q 'pub fn b' src/lib.rs; then echo 'test result: ok. 1 passed; 0 failed'; else echo 'error: missing fn b (1 failed)' >&2; exit 1; fi\n");
    fs::write(r.join("config/projects.yaml"), format!("domains:\n  work:\n    active_projects:\n      - name: \"svc\"\n        path: \"{}\"\n        verify:\n          gates:\n            - name: unit\n              cmd: {gate_cmd}\n", repo.display())).unwrap();
    set_external_runner(&r, "fake", "bin/fake-runner", &format!(
        "#!/bin/sh\nif [ \"$1\" = \"status\" ]; then cat '{show}'; exit 0; fi\nif [ \"$1\" = \"send\" ]; then cat > '{sent}'; echo '{{\"ok\":true}}'; exit 0; fi\nif [ \"$1\" = \"manifest\" ]; then echo '{{\"label\":\"Fake\",\"supports_followup\":true}}'; exit 0; fi\nexit 1\n",
        show = r.join("session_show.json").display(), sent = r.join("sent.txt").display()));
    util::write_json(&r.join("config/events.json"), &json!({"coding_loop": coding_loop})).unwrap();
    let tid = s(&Todos::new(&r).add("work", "triage", "P1", "给 svc 增加 b()", &json!({})).unwrap()["todo"]["id"]);
    let p = create_session_proposal(&r, CreateSessionProposalInput { domain: "work".into(), created_by: "ask_zeno".into(), repo_hint: "svc".into(), title: "增加 b()".into(), prompt: "请新增 pub fn b()".into(), todo_id: Some(tid), branch: Some("zeno/fix-a".into()), base_ref: Some("main".into()), ..Default::default() }).unwrap();
    let path = r.join(format!("state/proposals/work/{}.json", p.id));
    let mut doc = util::read_json(&path);
    doc["status"] = json!("executed");
    doc["receipt"] = json!({"runner_id": "external:fake", "session_id": "ses_verify_1", "title": "增加 b()", "repo_path": repo.to_string_lossy(), "worktree": "main", "branch": "zeno/fix-a", "base_sha": base, "executed_at": iso_now(), "harvested_at": iso_now(), "session_status": "completed", "result_summary": "已完成，测试全部通过"});
    util::write_json(&path, &doc).unwrap();
    let env = Env { _tmp: tmp, root: r, repo, wt, pid: p.id };
    env.show(json!({"state": "completed", "messages": [{"role": "assistant", "text": "done"}]}));
    env
}
fn unit_gate(env_root: &Path) -> String { format!("[\"{}\"]", env_root.join("gates/unit.sh").display()) }
fn setup_unit(coding_loop: Value) -> Env {
    // The gate path depends on the temp root, so build the env twice-free: create, then rewrite projects.yaml.
    let env = setup("[\"true\"]", coding_loop);
    let yaml = util::read_text(&env.root.join("config/projects.yaml")).unwrap().replace("[\"true\"]", &unit_gate(&env.root));
    fs::write(env.root.join("config/projects.yaml"), yaml).unwrap();
    env
}

#[test]
fn t0_then_passing_change_produce_ready_packages_and_receipt_summary() {
    let env = setup_unit(json!({}));
    let fake = Fake::default();
    let (code, body) = env.post("verify", json!({}));
    assert_eq!((code, body["queued"].as_bool(), body["verification"]["state"].as_str()), (200, Some(true), Some("queued")));
    assert_eq!(env.post("verify", json!({})).0, 200, "re-queue is idempotent");
    run_pending(env.r(), &fake);
    let t0 = env.rec();
    let d = t0.delivery.as_ref().unwrap();
    assert!(t0.state == "ready" && t0.risk_tier.as_deref() == Some("T0") && d.conclusion == "no_diff" && d.pr_draft.is_none());
    assert!(d.summary_markdown.contains("已完成，测试全部通过") && d.summary_markdown.contains("会话总结") && t0.worktree_path.as_deref() == Some(env.wt.to_str().unwrap()), "{t0:?}");
    // Harvested before the summary file existed ⇒ the short receipt summary is the session summary.
    assert_eq!(t0.session_summary, Some(SessionSummary { source: "session".into(), text: "已完成，测试全部通过".into() }));

    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    assert_eq!(env.post("verify", json!({})).0, 200);
    assert!(env.rec().delivery.is_none(), "a re-run drops the previous package while it runs");
    run_pending(env.r(), &fake);
    let rec = env.rec();
    let (last, d) = (rec.rounds.last().unwrap(), rec.delivery.as_ref().unwrap());
    assert!(rec.state == "ready" && rec.risk_tier.as_deref() == Some("T1") && d.conclusion == "pass", "{rec:?}");
    assert!(last.gates.len() == 1 && last.gates[0].passed && last.gates[0].summary.contains("1 passed") && last.diff.total_files == 1);
    let pr = d.pr_draft.as_ref().unwrap();
    assert!(pr.head == "zeno/fix-a" && pr.base == "main" && pr.body.contains("unit"));
    assert!(d.reply_draft_error.as_deref().unwrap().contains("来源消息") && rec.llm_calls == 0, "no model call without a reply target");
    assert!(rec.rounds.iter().all(|r| r.review.is_none()) && !LEGACY_RUNNING.iter().any(|st| *st == rec.state));
    let receipt = proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap();
    assert_eq!((receipt.verification_state.as_deref(), receipt.verification_verdict.as_deref(), receipt.risk_tier.as_deref()), (Some("ready"), Some("pass"), Some("T1")));
    let art = crate::artifacts::get(env.r(), "work", rec.todo_id.as_deref().unwrap()).unwrap().unwrap();
    assert!(art.runs.iter().any(|r| r.kind == "verification_report"));
    let (gc, gv) = env.get();
    assert!(gc == 200 && gv["enabled"] == false && gv["can_fix"] == false && gv["can_dismiss"] == false && gv["verification"]["state"] == "ready");
}

#[test]
fn gate_failure_blocks_then_fix_dispatch_rework_round_and_same_error_fuse() {
    let env = setup_unit(json!({"max_fix_rounds": 2}));
    env.commit("src/lib.rs", "pub fn a() { let _ = 1; }\n");
    let fake = Fake::default();
    env.post("verify", json!({}));
    run_pending(env.r(), &fake);
    let rec = env.rec();
    let last = rec.rounds.last().unwrap();
    assert!(rec.state == "blocked" && last.gates[0].is_failure() && last.review.is_none() && last.failure_fingerprint.is_some());
    assert!(rec.delivery.as_ref().unwrap().conclusion == "blocked" && rec.delivery.as_ref().unwrap().pr_draft.is_none());
    let (_, view) = env.get();
    assert!(view["can_fix"] == true && view["can_dismiss"] == true);

    // Session still running ⇒ refuse to dispatch.
    env.show(json!({"state": "running"}));
    assert_eq!(env.post("fix", json!({})).1["code"], "not_ready");
    env.show(json!({"state": "completed", "messages": []}));
    let (code, out) = env.post("fix", json!({"note": "注意保持 a() 不变"}));
    assert_eq!((code, out["verification"]["state"].as_str(), out["verification"]["current_round"].as_u64()), (200, Some("waiting_session"), Some(1)), "{out}");
    let sent = sent(&env);
    let nonce = env.rec().fix_nonce.unwrap();
    assert!(sent.contains(&format!("[ref:{nonce}]")) && sent.contains("missing fn b") && sent.contains("注意保持 a() 不变") && sent.contains("严禁 git push") && sent.contains("门禁检查未通过"));
    assert_eq!(env.post("verify", json!({})).1["code"], "not_ready");
    assert_eq!(env.post("fix", json!({})).1["code"], "fix_not_allowed");

    // Old idle session without a reply after the ticket ⇒ not finished yet.
    env.show(json!({"state": "completed", "messages": [{"role": "assistant", "text": "old"}, {"role": "user", "text": format!("ticket [ref:{nonce}]")}]}));
    tick(env.r(), false);
    assert_eq!(env.rec().state, "waiting_session");
    // Reply after the ticket ⇒ re-harvest + next round, still failing with the same fingerprint ⇒ same-error fuse.
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": format!("ticket [ref:{nonce}]")}, {"role": "assistant", "text": "已修复（其实没有）"}]}));
    let t = tick(env.r(), false);
    assert_eq!(t["rework_harvested"].as_array().unwrap().len(), 1, "{t}");
    assert_eq!(env.rec().state, "queued");
    assert!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().result_summary.unwrap().contains("其实没有"));
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.rounds.len() == 2 && rec.rounds[1].round == 1 && rec.last_error.as_deref().unwrap().contains("同错熔断"), "{rec:?}");
    assert_eq!(rec.session_summary.as_ref().unwrap().text, "已修复（其实没有）", "the rework harvest refreshes the session summary");
    assert!(rec.rounds[1].base_sha == rec.rounds[0].base_sha, "the base stays pinned across rounds");

    // Owner continues after escalation; this time the code is fixed ⇒ passes on round 2.
    env.show(json!({"state": "completed", "messages": []}));
    assert_eq!(env.post("fix", json!({})).0, 200);
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let nonce = env.rec().fix_nonce.unwrap();
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "done"}]}));
    tick(env.r(), false);
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.current_round == 2 && rec.rounds.iter().map(|r| r.round).collect::<Vec<_>>() == [0, 1, 2]);
    assert_eq!(fix_block_reason(&VerificationRecord { state: "blocked".into(), runner_id: "external:fake".into(), session_id: "ses_verify_1".into(), current_round: 3, ..rec.clone() }).unwrap(), "已达返工硬上限 3 轮");
}

#[test]
fn round_cap_escalates_and_failed_send_restores_state() {
    let env = setup_unit(json!({"max_fix_rounds": 1}));
    env.commit("src/lib.rs", "pub fn a() { let _ = 1; }\n");
    let fake = Fake::default();
    env.post("verify", json!({}));
    run_pending(env.r(), &fake);
    assert_eq!(env.rec().state, "blocked");
    // Broken runner ⇒ send fails ⇒ state restored, nothing advanced.
    let good = util::read_json(&env.r().join("config/runtime.json"));
    set_external_runner(env.r(), "fake", "bin/runner-bad", "#!/bin/sh\nif [ \"$1\" = \"status\" ]; then echo '{\"state\":\"completed\"}'; exit 0; fi\ncat >/dev/null; echo boom >&2; exit 9\n");
    let (code, out) = env.post("fix", json!({}));
    assert!(code == 502 && out["code"] == "send_failed");
    let rec = env.rec();
    assert!(rec.state == "blocked" && rec.current_round == 0 && rec.last_error.unwrap().contains("exit 9"));
    util::write_json(&env.r().join("config/runtime.json"), &good).unwrap();
    assert_eq!(env.post("fix", json!({})).0, 200);
    let nonce = env.rec().fix_nonce.unwrap();
    env.commit("src/lib.rs", "pub fn a() { let _ = 2; }\n");
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "x"}]}));
    tick(env.r(), false);
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.last_error.unwrap().contains("返工上限"));
}

#[cfg(unix)]
#[test]
fn poisoned_gate_is_a_reminder_until_trusted_then_runs() {
    let env = setup("[\"./check.sh\"]", json!({}));
    // check.sh is added by this diff ⇒ the gate would run code the session wrote.
    fs::write(env.wt.join("check.sh"), "#!/bin/sh\necho trusted-run\nexit 0\n").unwrap();
    fs::set_permissions(env.wt.join("check.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");

    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    let (last, d) = (rec.rounds.last().unwrap(), rec.delivery.as_ref().unwrap());
    // Paused gates no longer block: ready, but `unverified` (never a silent pass).
    assert!(rec.state == "ready" && rec.risk_tier.as_deref() == Some("T3") && last.paused_gates.len() == 1 && last.gates.is_empty(), "{rec:?}");
    assert!(d.conclusion == "unverified" && d.headline.contains("未核实") && d.warnings.iter().any(|w| w.contains("未核实")) && d.summary_markdown.contains("⏸ 暂停"), "{d:?}");
    let (_, view) = env.get();
    assert!(view["can_fix"] == false && view["can_dismiss"] == false && s(&view["fix_block_reason"]).contains("仅在"), "{view}");
    assert_eq!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().verification_verdict.as_deref(), Some("unverified"));

    // Trust-and-run re-runs the gate for this exact diff.
    assert_eq!(env.post("verify", json!({"trust_modified_scripts": true})).0, 200);
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    let last = rec.rounds.last().unwrap();
    assert!(rec.state == "ready" && last.gates[0].passed && last.gates[0].tail_log.contains("trusted-run") && last.paused_gates.is_empty(), "{rec:?}");
    assert_eq!(rec.delivery.as_ref().unwrap().conclusion, "pass_with_notes", "the trust note keeps it from a clean pass");

    // Trust is bound to that diff: a new change pauses the gate again.
    env.commit("check.sh", "#!/bin/sh\necho changed-again\n");
    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "ready" && !rec.rounds.last().unwrap().paused_gates.is_empty() && rec.delivery.as_ref().unwrap().conclusion == "unverified");

    // A paused gate next to a failing one: blocked as usual.
    let env2 = setup("[\"./check.sh\"]", json!({}));
    let yaml = util::read_text(&env2.r().join("config/projects.yaml")).unwrap();
    fs::write(env2.r().join("config/projects.yaml"), format!("{yaml}            - name: fails\n              cmd: [\"false\"]\n")).unwrap();
    fs::write(env2.wt.join("check.sh"), "#!/bin/sh\nexit 0\n").unwrap();
    env2.commit("src/lib.rs", "pub fn a() {}\n");
    env2.post("verify", json!({}));
    run_pending(env2.r(), &Fake::default());
    let rec2 = env2.rec();
    assert!(rec2.state == "blocked" && rec2.rounds[0].paused_gates.len() == 1 && rec2.rounds[0].gates.iter().any(GateResult::is_failure), "{rec2:?}");
}

#[test]
fn mid_run_change_errors_and_stale_runs_recover_and_dismiss_delivers() {
    let env = setup_unit(json!({}));
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let wt = env.wt.clone();
    let fake = Fake { after_gates: Some(Box::new(move || fs::write(wt.join("late.txt"), "x").unwrap())) };
    env.post("verify", json!({}));
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "error" && rec.last_error.unwrap().contains("代码发生变化") && rec.rounds.last().unwrap().gates[0].passed, "evidence kept");

    // Owner dismisses the error ⇒ package rebuilt as "dismissed" with a warned PR draft.
    let (code, _) = env.post("verification/dismiss", json!({}));
    assert_eq!(code, 200);
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    let d = rec.delivery.as_ref().unwrap();
    assert!(rec.state == "ready" && d.conclusion == "dismissed" && d.pr_draft.as_ref().unwrap().body.contains("主人已忽略"));
    assert_eq!(env.post("verification/dismiss", json!({})).1["code"], "not_allowed");

    // Stale running states (worker died) recover to error; a held lock is left alone; dispatching_fix never resends.
    // States of the removed AI reviewer found in old records recover the same way.
    for (st, needle) in [("running_gates", "中断"), ("dispatching_fix", "不会自动重发"), ("running_review", "中断"), ("passed_with_notes", "中断")] {
        let mut r = env.rec();
        r.state = st.into();
        util::write_typed(&record_path(env.r(), "work", &env.pid), &r).unwrap();
        {
            let _held = try_lock(env.r(), "work", &env.pid).unwrap();
            tick(env.r(), false);
            assert_eq!(env.rec().state, st);
        }
        let t = tick(env.r(), false);
        assert!(t["recovered"].as_array().unwrap().len() == 1 && env.rec().state == "error" && env.rec().last_error.unwrap().contains(needle));
    }
    // Busy lock ⇒ API answers 409 busy.
    let _held = try_lock(env.r(), "work", &env.pid).unwrap();
    assert_eq!(env.post("verify", json!({})).1["code"], "busy");
}

#[test]
fn deleted_worktree_errors_and_auto_enqueue_follows_config() {
    let env = setup_unit(json!({}));
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap() && read_record(env.r(), "work", &env.pid).is_none());
    util::write_json(&env.r().join("config/events.json"), &json!({"coding_loop": {"enabled": true, "domains": ["*"]}})).unwrap();
    assert!(enqueue_after_harvest(env.r(), "work", &env.pid).unwrap() && env.rec().state == "queued" && env.rec().trigger == "auto");
    g(&env.repo, &["worktree", "remove", "--force", &env.wt.to_string_lossy()]);
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "error" && rec.last_error.unwrap().contains("工作树已不存在"));
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap(), "existing record is not re-queued by harvest");
}

#[test]
fn api_routes_validate_paths_domains_and_methods() {
    let env = setup_unit(json!({}));
    let r = env.r();
    assert!(route(r, "GET", "/api/proposals/session/status", &Value::Null).is_none() && route(r, "GET", "/api/proposals", &Value::Null).is_none());
    assert_eq!(route(r, "GET", "/api/proposals/all/p_abcdef/verification", &Value::Null).unwrap().unwrap().0, 400);
    assert_eq!(route(r, "GET", "/api/proposals/work/bad id/verification", &Value::Null).unwrap().unwrap().0, 400);
    assert_eq!(route(r, "GET", "/api/proposals/work/p_missing01/verification", &Value::Null).unwrap().unwrap().0, 404);
    assert_eq!(route(r, "GET", &format!("/api/proposals/work/{}/verify", env.pid), &Value::Null).unwrap().unwrap().0, 405);
    let (code, v) = env.get();
    assert!(code == 200 && v["verification"].is_null() && v["can_fix"] == false);
    assert_eq!(env.post("fix", json!({})).0, 404);
    let mut api = crate::api::Api::new(r);
    assert_eq!(api.get(&format!("/api/proposals/work/{}/verification", env.pid), &[]).unwrap().0, 200);
    assert_eq!(api.post(&format!("/api/proposals/work/{}/nope", env.pid), &json!({})).unwrap().0, 404);
    assert_eq!(api.post(&format!("/api/proposals/work/{}/verify", env.pid), &json!({})).unwrap().0, 200);
}

#[test]
fn rework_finish_detection() {
    let old = "2000-01-01T00:00:00+00:00";
    let now = iso_now();
    let snap = |doc: Value| runners::snapshot_from_json(&doc).unwrap();
    let msgs = |m: Value| snap(json!({"state": "completed", "messages": m}));
    assert!(!runners::replied_after_nonce(&snap(json!({"state": "running"})), "n1", old));
    assert!(!runners::replied_after_nonce(&msgs(json!([{"role": "user", "text": "x [ref:n1]"}])), "n1", old));
    assert!(runners::replied_after_nonce(&msgs(json!([{"role": "user", "text": "x [ref:n1]"}, {"role": "assistant", "text": "ok"}])), "n1", &now));
    assert!(!runners::replied_after_nonce(&msgs(json!([{"role": "assistant", "text": "older reply"}])), "n1", &now), "nonce absent and too soon");
    assert!(runners::replied_after_nonce(&msgs(json!([{"role": "assistant", "text": "many later"}])), "n1", old), "nonce scrolled out long ago");
}

// ---------------- legacy records, failed sessions, diff base ----------------

#[test]
fn legacy_records_with_a_reviewer_verdict_load_and_never_get_stuck() {
    let env = setup_unit(json!({}));
    let path = record_path(env.r(), "work", &env.pid);
    let legacy = json!({
        "proposal_id": env.pid, "domain": "work", "kind": "code", "state": "running_review", "mode": "advisory", "llm_calls": 2,
        "repo_path": env.repo.to_string_lossy(), "repo_name": "svc", "branch": "zeno/fix-a", "base_ref": "main", "runner_id": "external:fake", "session_id": "ses_verify_1", "max_fix_rounds": 2,
        "rounds": [{"round": 0, "started_at": iso_now(), "gates": [], "review": {"verdict": "block", "confidence": 0.7, "spec_checks": [{"requirement": "r", "status": "missing", "evidence": "e"}],
            "blocking_issues": [{"id": "B1", "category": "bug", "severity": "high", "file": "src/lib.rs", "line": 1, "title": "越界", "evidence": "x", "fix_hint": "y"}],
            "refuted": [], "engine": "claude_readonly"}}],
        "delivery": {"conclusion": "blocked", "headline": "阻塞需拍板"},
    });
    util::write_json(&path, &legacy).unwrap();
    let rec = env.rec();
    assert!(rec.rounds[0].review.as_ref().is_some_and(|v| v["verdict"] == "block") && rec.session_summary.is_none(), "{rec:?}");
    let (code, view) = env.get();
    assert!(code == 200 && view["verification"]["rounds"][0]["review"]["blocking_issues"][0]["id"] == "B1" && view["can_fix"] == false, "{view}");
    // Round-trips without losing the legacy verdict.
    let mut again = rec.clone();
    save(env.r(), &mut again).unwrap();
    assert_eq!(util::read_json(&path)["rounds"][0]["review"]["blocking_issues"][0]["title"], "越界");
    // A removed running state is recovered like any interrupted run, then re-runs on the new pipeline.
    let t = tick(env.r(), false);
    assert!(t["recovered"].as_array().unwrap().len() == 1 && env.rec().state == "error", "{t}");
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    assert_eq!(env.post("verify", json!({})).0, 200);
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.rounds.len() == 1 && rec.rounds[0].review.is_none() && rec.delivery.as_ref().unwrap().conclusion == "pass", "{rec:?}");
}

#[test]
fn failed_sessions_get_no_qa_but_the_plain_notice() {
    let env = setup_unit(json!({"enabled": true}));
    set_receipt(&env, |d| { d["receipt"]["session_status"] = json!("failed"); });
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap() && read_record(env.r(), "work", &env.pid).is_none());
    assert!(tick(env.r(), false)["backstop"].as_array().unwrap().is_empty(), "the backstop skips it too");
    // The owner may have resumed the session in the runner: a manual run goes ahead.
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let (code, out) = env.post("verify", json!({}));
    assert!(code == 200 && out["queued"] == true, "{out}");
    run_pending(env.r(), &Fake::default());
    assert!(env.rec().state == "ready" && env.rec().delivery.unwrap().conclusion == "pass", "{:?}", env.rec());
    // …but a system-queued run of a failed session ends in error (and drops the earlier package).
    let mut r = env.rec();
    (r.state, r.trigger) = ("queued".into(), "auto".into());
    util::write_typed(&record_path(env.r(), "work", &env.pid), &r).unwrap();
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "error" && rec.last_error.as_deref().unwrap().contains("不自动质检") && rec.delivery.is_none(), "{rec:?}");
    assert!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().verification_verdict.is_none(), "no stale verdict mirrored");
    fs::remove_file(record_path(env.r(), "work", &env.pid)).unwrap();

    // Harvest of a failed session: no verification is deferred and the finished notice still goes out.
    set_receipt(&env, |d| { d["receipt"]["harvested_at"] = Value::Null; d["receipt"]["session_status"] = Value::Null; });
    env.show(json!({"state": "failed", "messages": [{"role": "assistant", "text": "编译环境缺失，无法继续"}]}));
    proposals::FINISHED_NOTICES.with(|n| n.borrow_mut().clear());
    let mut h = json!({});
    for _ in 0..5 {
        h = proposals::harvest_finished_sessions(env.r(), false).unwrap();
        if !h["harvested"].as_array().unwrap().is_empty() { break; }
    }
    let row = &h["harvested"][0];
    assert!(row["session_status"] == "failed" && row["verify_deferred"] == false, "{h}");
    assert_eq!(proposals::FINISHED_NOTICES.with(|n| n.borrow().clone()), vec![env.pid.clone()], "silent harvest never applies to a failed session");
    crate::events::after_harvest(env.r(), std::slice::from_ref(row));
    assert!(read_record(env.r(), "work", &env.pid).is_none());
}

#[test]
fn a_rework_round_whose_session_fails_ends_in_error() {
    let env = setup_unit(json!({}));
    env.commit("src/lib.rs", "pub fn a() { let _ = 1; }\n");
    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    assert_eq!(env.rec().state, "blocked");
    assert_eq!(env.post("fix", json!({})).0, 200);
    assert_eq!(env.rec().state, "waiting_session");
    // A stale failed snapshot from before the ticket does not count…
    env.show(json!({"state": "failed", "updated_at": "2000-01-01T00:00:00+00:00", "messages": []}));
    tick(env.r(), false);
    assert_eq!(env.rec().state, "waiting_session");
    // …a failure after the ticket ends the record (no QA, no 12 h wait).
    env.show(json!({"state": "failed", "updated_at": (chrono::Local::now() + chrono::Duration::seconds(5)).to_rfc3339(), "messages": [{"role": "assistant", "text": "rate limited"}]}));
    let t = tick(env.r(), false);
    let rec = env.rec();
    assert!(rec.state == "error" && rec.last_error.as_deref().unwrap().contains("返工会话（第 1 轮）任务会话执行失败") && t["rework_harvested"][0]["session_failed"] == true, "{rec:?} {t}");
    assert_eq!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().session_status.as_deref(), Some("failed"));
    assert_eq!(rec.session_summary.unwrap().text, "rate limited");
    // A rework round queued anyway (reply after the nonce, then failed) also ends in error instead of running gates.
    let mut r = env.rec();
    (r.state, r.queued_action, r.trigger) = ("queued".into(), "verify".into(), "rework".into());
    util::write_typed(&record_path(env.r(), "work", &env.pid), &r).unwrap();
    run_pending(env.r(), &Fake::default());
    assert!(env.rec().state == "error" && env.rec().last_error.unwrap().contains("执行失败"));
}

#[test]
fn diff_base_is_the_session_fork_point_not_the_requested_base() {
    let env = setup_unit(json!({}));
    let main_sha = g(&env.repo, &["rev-parse", "main"]);
    // The runner forked the session branch from `dev` (a descendant of main), not from the requested `main`.
    g(&env.repo, &["worktree", "remove", "--force", &env.wt.to_string_lossy()]);
    g(&env.repo, &["branch", "-D", "zeno/fix-a"]);
    g(&env.repo, &["checkout", "-q", "-b", "dev"]);
    fs::write(env.repo.join("dev_only.txt"), "unrelated work\n").unwrap();
    g(&env.repo, &["add", "-A"]);
    g(&env.repo, &["commit", "-q", "-m", "dev work"]);
    let dev_sha = g(&env.repo, &["rev-parse", "HEAD"]);
    g(&env.repo, &["checkout", "-q", "main"]);
    g(&env.repo, &["worktree", "add", "-q", "-b", "zeno/fix-a", &env.wt.to_string_lossy(), "dev"]);
    assert_eq!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().base_sha.as_deref(), Some(main_sha.as_str()));
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    fs::write(env.wt.join("notes.txt"), "dirty\n").unwrap();
    assert_eq!(crate::merge_watch::branch_fork_point(env.r(), &env.repo, "zeno/fix-a", Some("main")).as_deref(), Some(dev_sha.as_str()));

    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    let r0 = &rec.rounds[0];
    let files: Vec<&str> = r0.diff.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, ["src/lib.rs", "notes.txt"], "only the session's own commits + dirty files: {rec:?}");
    assert_eq!(r0.base_sha.as_deref(), Some(dev_sha.as_str()));
    let note = rec.base_note.clone().unwrap();
    assert!(note.contains(&dev_sha[..10]) && note.contains("main") && rec.risk_reasons.contains(&note), "{rec:?}");
    assert_eq!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().base_sha.as_deref(), Some(dev_sha.as_str()), "the pinned base is corrected");
    // Later rounds keep the pinned base (and the note), even if the branch is rebased meanwhile.
    fs::remove_file(env.wt.join("notes.txt")).unwrap();
    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.rounds[0].base_sha.as_deref() == Some(dev_sha.as_str()) && rec.risk_reasons.contains(&note), "{rec:?}");

    // Branch created from the requested base: nothing to correct, no note.
    let env2 = setup_unit(json!({}));
    env2.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    env2.post("verify", json!({}));
    run_pending(env2.r(), &Fake::default());
    let rec2 = env2.rec();
    assert!(rec2.base_note.is_none() && rec2.rounds[0].diff.total_files == 1 && !rec2.risk_reasons.iter().any(|r| r.contains("实际起点")), "{rec2:?}");
}

// ---------------- M3: active-mode bounded auto rework ----------------

const SMART_GATE: &str = "#!/bin/sh\nif grep -q SYNTAX src/lib.rs; then echo 'error[E0425]: cannot find value `SYNTAX` in this scope' >&2; exit 101; fi\nif ! grep -q 'pub fn b' src/lib.rs; then echo 'test result: FAILED. 0 passed; 1 failed (missing b)' >&2; exit 101; fi\necho 'test result: ok. 1 passed; 0 failed'\n";

/// Active repo (per-repo opt-in) with the smart gate; returns env after an `auto` run of round 0.
fn active_env(lib: &str, mut coding_loop: Value) -> Env {
    coding_loop["enabled"] = json!(true);
    let env = setup_unit(coding_loop);
    write_exec_script(env.r(), "gates/unit.sh", SMART_GATE);
    let yaml = util::read_text(&env.r().join("config/projects.yaml")).unwrap();
    fs::write(env.r().join("config/projects.yaml"), format!("{yaml}          mode: \"active\"\n")).unwrap();
    env.commit("src/lib.rs", lib);
    env
}
fn read_sent_message(root: &Path) -> String {
    let raw = fs::read_to_string(root.join("sent.txt")).unwrap_or_default();
    serde_json::from_str::<Value>(&raw).ok().and_then(|v| v["message"].as_str().map(str::to_string)).unwrap_or(raw)
}
fn sent(env: &Env) -> String { read_sent_message(env.r()) }
/// Simulates the runner finishing the rework: optional fix commit, then a reply after the ticket nonce, then one tick + run.
fn runner_replies(env: &Env, fix: Option<&str>, fake: &Fake) {
    if let Some(body) = fix { env.commit("src/lib.rs", body); }
    let nonce = env.rec().fix_nonce.unwrap();
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "已修复"}]}));
    tick(env.r(), false);
    run_pending(env.r(), fake);
}

#[test]
fn m3_compile_error_converges_in_one_auto_round() {
    let env = active_env("pub fn a() { SYNTAX }\npub fn b() {}\n", json!({}));
    let fake = Fake::default();
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "waiting_session" && rec.mode == "active" && rec.current_round == 1 && rec.rounds[0].auto_dispatched, "{rec:?}");
    assert!(sent(&env).contains("E0425") && sent(&env).contains("严禁 git push"));
    let started = rec.budget_started_at.clone();
    runner_replies(&env, Some("pub fn a() {}\npub fn b() {}\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.rounds.len() == 2 && rec.delivery.as_ref().unwrap().conclusion == "pass", "{rec:?}");
    assert_eq!(rec.budget_started_at, started, "auto rounds never reset the cumulative budget");
    let m = metrics::summary(env.r(), 7);
    assert_eq!((m["total"]["rework"]["converged"].as_u64(), m["total"]["first_pass"]["passed"].as_u64()), (Some(1), Some(0)));
}

#[test]
fn m3_unit_test_error_converges_in_two_auto_rounds() {
    let env = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    let fake = Fake::default();
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &fake);
    assert!(env.rec().state == "waiting_session" && sent(&env).contains("missing b"));
    // Round 1: runner introduces a different (compile) failure ⇒ new fingerprint ⇒ second auto round.
    runner_replies(&env, Some("pub fn a() { SYNTAX }\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "waiting_session" && rec.current_round == 2 && sent(&env).contains("第 2/2 轮"), "{rec:?}");
    runner_replies(&env, Some("pub fn a() {}\npub fn b() {}\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.rounds.iter().map(|r| r.round).collect::<Vec<_>>() == [0, 1, 2]);
}

#[test]
fn m3_stuck_loop_trips_same_error_fuse_after_one_auto_round() {
    let env = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    let fake = Fake::default();
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &fake);
    assert_eq!(env.rec().state, "waiting_session");
    fs::remove_file(env.r().join("sent.txt")).unwrap();
    runner_replies(&env, Some("pub fn a() { let _spin = 1; }\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.escalation.as_deref() == Some("same_error") && !env.r().join("sent.txt").exists(), "{rec:?}");
    assert_eq!(metrics::summary(env.r(), 7)["total"]["escalations"]["same_error"].as_u64(), Some(1));
}

#[test]
fn m3_spread_fuse_owner_reruns_and_advisory_repos_never_auto_dispatch() {
    // Spread: round 1 adds > 10 files with a different failure ⇒ escalated (spread), no second ticket.
    let env = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    let fake = Fake::default();
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &fake);
    for i in 0..12 { fs::write(env.wt.join(format!("extra{i}.txt")), "x\n").unwrap(); }
    fs::remove_file(env.r().join("sent.txt")).unwrap();
    runner_replies(&env, Some("pub fn a() { SYNTAX }\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.escalation.as_deref() == Some("spread") && rec.rounds[1].spread_alert.is_some() && !env.r().join("sent.txt").exists(), "{rec:?}");
    assert!(rec.delivery.as_ref().unwrap().warnings.iter().any(|w| w.contains("扩散")));

    // Owner-triggered re-run in an active repo never auto-dispatches.
    let env2 = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    env2.post("verify", json!({}));
    run_pending(env2.r(), &Fake::default());
    assert!(env2.rec().state == "blocked" && !env2.r().join("sent.txt").exists());

    // A repo without `mode: active` stays advisory even for auto runs.
    let env3 = setup_unit(json!({"enabled": true, "mode": "active"}));
    env3.commit("src/lib.rs", "pub fn a() { let _x = 0; }\n");
    enqueue(env3.r(), "work", &env3.pid, "auto", false, "verify").unwrap();
    run_pending(env3.r(), &Fake::default());
    assert!(env3.rec().state == "blocked" && env3.rec().mode == "advisory" && !env3.r().join("sent.txt").exists());

    // Probe failure fails closed: running session ⇒ escalated, not sent.
    let env4 = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    env4.show(json!({"state": "running"}));
    enqueue(env4.r(), "work", &env4.pid, "auto", false, "verify").unwrap();
    run_pending(env4.r(), &Fake::default());
    assert!(env4.rec().state == "escalated" && env4.rec().last_error.unwrap().contains("自动返工已停止") && !env4.r().join("sent.txt").exists());
}

// ---------------- M4: design-first two-phase ----------------

fn set_receipt(env: &Env, f: impl FnOnce(&mut Value)) {
    let path = env.r().join(format!("state/proposals/work/{}.json", env.pid));
    let mut doc = util::read_json(&path);
    f(&mut doc);
    util::write_json(&path, &doc).unwrap();
}

#[test]
fn m4_design_first_plan_review_approve_and_nonce_gated_harvest() {
    let env = setup_unit(json!({"enabled": true}));
    set_receipt(&env, |d| { d["payload"]["design_first"] = json!(true); d["receipt"]["design_phase"] = json!("design"); d["receipt"]["harvested_at"] = Value::Null; });
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": "task"}, {"role": "assistant", "text": "## 方案\n1. 改 src/lib.rs 增加 b()\n2. 补测试"}]}));
    let h = proposals::harvest_finished_sessions(env.r(), false).unwrap();
    let row = &h["harvested"][0];
    assert!(row["design_ready"] == true && row["verify_deferred"] == false, "{h}");
    let p = proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap();
    assert_eq!(p.receipt.as_ref().unwrap().design_phase.as_deref(), Some("design_ready"));
    // Design phase is never verified (enqueue hook, backstop and manual API all refuse).
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
    tick(env.r(), false);
    assert!(read_record(env.r(), "work", &env.pid).is_none());
    assert_eq!(env.post("verify", json!({})).1["code"], "not_ready");
    // Plan + warning when the "plan only" phase touched code.
    env.commit("src/lib.rs", "pub fn a() {}\npub fn early() {}\n");
    design::on_design_ready(env.r(), "work", &env.pid);
    let (_, g) = env.post_get("design");
    assert!(s(&g["plan"]).contains("增加 b()") && s(&g["design_warning"]).contains("1 个文件"), "{g}");

    assert_eq!(env.post("design/revise", json!({})).0, 400, "revise needs a note");
    let (code, out) = env.post("design/approve", json!({"note": "注意兼容旧接口"}));
    assert_eq!(code, 200, "{out}");
    let msg = sent(&env);
    let r = proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap();
    let nonce = r.pending_nonce.clone().unwrap();
    assert!(msg.contains("方案已批准") && msg.contains(&format!("[ref:{nonce}]")) && msg.contains("注意兼容旧接口") && msg.contains("严禁 git push"));
    assert!(r.design_phase.as_deref() == Some("implementing") && r.harvested_at.is_none());
    assert_eq!(env.post("design/approve", json!({})).1["code"], "not_allowed", "no double send");

    // Idle session still showing the old plan ⇒ not harvested; reply after the nonce ⇒ harvested, verification follows.
    proposals::harvest_finished_sessions(env.r(), false).unwrap();
    assert!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().harvested_at.is_none());
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": format!("approve [ref:{nonce}]")}, {"role": "assistant", "text": "实现完成"}]}));
    let h2 = proposals::harvest_finished_sessions(env.r(), false).unwrap();
    assert!(h2["harvested"][0]["verify_deferred"] == true && h2["harvested"][0]["design_ready"] == false, "{h2}");
    let r = proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap();
    assert!(r.pending_nonce.is_none() && r.result_summary.unwrap().contains("实现完成"));
    assert!(enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
}

#[test]
fn review_fixes_owner_chains_stay_manual_and_guards_hold() {
    // Owner-clicked ticket in an active repo ⇒ the following rework round does NOT auto-dispatch again.
    let env = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    assert_eq!(env.rec().state, "blocked");
    assert_eq!(env.post("fix", json!({})).0, 200);
    fs::remove_file(env.r().join("sent.txt")).unwrap();
    // Manual verify / second rework enqueue while waiting are refused under the record lock.
    assert_eq!(enqueue(env.r(), "work", &env.pid, "manual", false, "verify").unwrap_err().split(':').next(), Some("not_ready"));
    runner_replies(&env, Some("pub fn a() { SYNTAX }\n"), &Fake::default());
    assert!(env.rec().state == "blocked" && !env.r().join("sent.txt").exists(), "{:?}", env.rec());
    assert!(enqueue(env.r(), "work", &env.pid, "rework", false, "verify").is_err(), "stale rework enqueue refused");

    // Unparseable session status ⇒ probe fails closed (owner fix refused, nothing sent).
    fs::write(env.r().join("session_show.json"), "not json").unwrap();
    assert_eq!(env.post("fix", json!({})).1["code"], "send_failed");
    assert!(!env.r().join("sent.txt").exists());

    // Pending design-approval nonce ⇒ manual verify waits for the implementation.
    let env2 = setup_unit(json!({}));
    set_receipt(&env2, |d| { d["receipt"]["design_phase"] = json!("implementing"); d["receipt"]["pending_nonce"] = json!("n1"); d["receipt"]["harvested_at"] = Value::Null; });
    assert_eq!(env2.post("verify", json!({})).1["code"], "not_ready");
}

#[test]
fn slow_rework_is_still_verified_but_never_auto_dispatched_again() {
    let env = active_env("pub fn a() { SYNTAX }\n", json!({}));
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &Fake::default());
    assert_eq!(env.rec().state, "waiting_session");
    let mut r = env.rec();
    r.budget_started_at = (chrono::Local::now() - chrono::Duration::hours(2)).to_rfc3339();
    util::write_typed(&record_path(env.r(), "work", &env.pid), &r).unwrap();
    fs::remove_file(env.r().join("sent.txt")).unwrap();
    // Runner took 2 h and still fails differently: the round is verified (evidence kept), then the budget wall escalates.
    runner_replies(&env, Some("pub fn a() { let _y = 2; }\n"), &Fake::default());
    let rec = env.rec();
    assert!(rec.rounds.len() == 2 && rec.rounds[1].gates[0].is_failure() && rec.state == "escalated" && rec.escalation.as_deref() == Some("budget"), "{rec:?}");
    assert!(!env.r().join("sent.txt").exists());
}

// ---------------- pilot repos (`coding_loop.repos`) ----------------

#[test]
fn pilot_repos_gate_harvest_enqueue_queued_auto_runs_and_auto_rework_but_not_owner_runs() {
    let other = |env: &Env| env.r().join("elsewhere").to_string_lossy().into_owned();
    let set = |env: &Env, v: Value| util::write_json(&env.r().join("config/events.json"), &json!({"coding_loop": v})).unwrap();

    // Harvest enqueue honours the pilot list (absent ⇒ all, listed ⇒ only those, [] ⇒ none).
    let env = setup_unit(json!({"enabled": true, "repos": []}));
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap() && read_record(env.r(), "work", &env.pid).is_none());
    set(&env, json!({"enabled": true, "repos": [other(&env)]}));
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
    assert!(tick(env.r(), false)["backstop"].as_array().unwrap().is_empty(), "backstop follows the pilot list too");
    set(&env, json!({"enabled": true, "repos": [env.repo.to_string_lossy()]}));
    assert!(enqueue_after_harvest(env.r(), "work", &env.pid).unwrap() && env.rec().state == "queued");

    // Narrowed before the worker picks it up ⇒ the queued auto run is dropped (receipt summary cleared).
    set(&env, json!({"enabled": true, "repos": [other(&env)]}));
    let done = run_pending(env.r(), &Fake::default());
    assert_eq!(done, vec![("work".to_string(), env.pid.clone(), "cancelled".to_string())]);
    assert!(read_record(env.r(), "work", &env.pid).is_none());
    let p = proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap();
    assert!(p.receipt.unwrap().verification_state.is_none());

    // Owner-triggered runs stay allowed regardless of scope.
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    assert_eq!(env.post("verify", json!({})).0, 200);
    run_pending(env.r(), &Fake::default());
    assert_eq!(env.rec().state, "ready");

    // Active repo narrowed out of the pilot list while its auto run is in flight (the gate rewrites the config):
    // the run finishes, but no automatic rework ticket is sent.
    let env2 = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    enqueue(env2.r(), "work", &env2.pid, "auto", false, "verify").unwrap();
    let narrow = format!("#!/bin/sh\nprintf '%s' '{{\"coding_loop\": {{\"enabled\": true, \"repos\": []}}}}' > '{}'\n", env2.r().join("config/events.json").display());
    write_exec_script(env2.r(), "gates/unit.sh", &format!("{narrow}{}", SMART_GATE.trim_start_matches("#!/bin/sh\n")));
    let fake = Fake::default();
    run_pending(env2.r(), &fake);
    let rec = env2.rec();
    assert!(rec.state == "blocked" && rec.mode == "active" && !env2.r().join("sent.txt").exists(), "{rec:?}");
}

// ---------------- task sessions M2: non-code review of session-directory cards ----------------

/// A session-directory card in `work`, approved and finished (receipt with `session_dir`, not yet harvested), with
/// the fake external runner and `coding_loop` config. Deliverables are written by each test before harvesting.
struct GEnv { _tmp: tempfile::TempDir, root: PathBuf, pid: String, tid: String, dir: PathBuf }
impl GEnv {
    fn r(&self) -> &Path { &self.root }
    fn rec(&self) -> VerificationRecord { read_record(&self.root, "work", &self.pid).unwrap() }
    fn post(&self, tail: &str, body: Value) -> Http { route(&self.root, "POST", &format!("/api/proposals/work/{}/{tail}", self.pid), &body).unwrap().unwrap() }
    fn show(&self, doc: Value) { util::write_json(&self.root.join("session_show.json"), &doc).unwrap(); }
    fn card(&self) -> ActionProposal { proposals::read_proposal(&self.root, "work", &self.pid).unwrap().unwrap() }
    fn write(&self, rel: &str, body: &str) {
        let p = self.dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    /// Harvest through the fake runner; retried because the CLI probe has a short timeout under a loaded test run.
    fn harvest(&self) -> Value {
        for _ in 0..5 {
            let h = proposals::harvest_finished_sessions(&self.root, false).unwrap();
            if !h["harvested"].as_array().unwrap().is_empty() { return h; }
        }
        panic!("harvest did not happen")
    }
    fn sent(&self) -> String { read_sent_message(&self.root) }
    fn post_get_view(&self) -> Http { route(&self.root, "GET", &format!("/api/proposals/work/{}/verification", self.pid), &Value::Null).unwrap().unwrap() }
}

const ACCEPT: [&str; 2] = ["至少比较两种接入方式", "每条结论注明来源"];

fn setup_general(coding_loop: Value) -> GEnv {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
    let r = fs::canonicalize(tmp.path()).unwrap();
    set_external_runner(&r, "fake", "bin/fake-runner", &format!(
        "#!/bin/sh\nif [ \"$1\" = \"status\" ]; then cat '{show}'; exit 0; fi\nif [ \"$1\" = \"send\" ]; then cat > '{sent}'; echo '{{\"ok\":true}}'; exit 0; fi\nif [ \"$1\" = \"manifest\" ]; then echo '{{\"label\":\"Fake\",\"supports_followup\":true}}'; exit 0; fi\nexit 1\n",
        show = r.join("session_show.json").display(), sent = r.join("sent.txt").display()));
    util::write_json(&r.join("config/events.json"), &json!({"coding_loop": coding_loop})).unwrap();
    let tid = s(&Todos::new(&r).add("work", "triage", "P1", "调研两家供应商", &json!({})).unwrap()["todo"]["id"]);
    let p = create_session_proposal(&r, CreateSessionProposalInput { domain: "work".into(), created_by: "ask_zeno".into(), title: "调研两家供应商".into(),
        prompt: "比较 A 与 B 的接入方式并给出推荐".into(), todo_id: Some(tid.clone()), workspace_kind: Some("session_dir".into()),
        acceptance: ACCEPT.iter().map(|a| a.to_string()).collect(), ..Default::default() }).unwrap();
    let dir = crate::projects::session_workspace_dir(&r, "work", &p.id);
    crate::task_session::prepare_workspace(&r, "work", &dir, &[], true).unwrap();
    let path = r.join(format!("state/proposals/work/{}.json", p.id));
    let mut doc = util::read_json(&path);
    doc["status"] = json!("executed");
    doc["receipt"] = json!({"runner_id": "external:fake", "session_id": "ses_general_1", "title": "调研两家供应商", "repo_path": dir.to_string_lossy(), "executed_at": iso_now(), "session_dir": dir.to_string_lossy()});
    util::write_json(&path, &doc).unwrap();
    let env = GEnv { _tmp: tmp, root: r, pid: p.id, tid, dir };
    env.show(json!({"state": "completed", "messages": [{"role": "assistant", "text": "执行过程：我先搜索了官网 EXECUTOR-TRANSCRIPT-MARK"}]}));
    env
}
fn good_delivery(env: &GEnv) {
    env.write("DELIVERY.md", "# 结论\n推荐 A（来源：官网文档）。\n\n## 交付物\n- deliverables/report.md\n\n## 逐项自检\n- ✅ 至少比较两种接入方式\n\n## 回复草稿\n您好，已发送报价对比，推荐 A。\n");
    env.write("deliverables/report.md", "# 对比\nA 支持 OAuth（来源：a.example）\nB 只支持 API key（来源：b.example）\n");
    env.write("deliverables/data.csv", "vendor,price\nA,10\nB,12\n");
}
/// A delivery claiming an external action outside the reply-draft section (hard fail).
fn claiming_delivery(env: &GEnv) {
    good_delivery(env);
    env.write("DELIVERY.md", "# 结论\n报价单已发送给客户，并已提交申请表。\n## 回复草稿\n已发送\n");
}

#[test]
fn general_review_is_off_by_default_follows_its_own_domain_scope_and_stays_manual() {
    let env = setup_general(json!({"enabled": true}));
    good_delivery(&env);
    let h = env.harvest();
    assert_eq!(h["harvested"][0]["verify_deferred"], false, "the code-loop switch does not enable non-code review: {h}");
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap() && read_record(env.r(), "work", &env.pid).is_none());
    assert!(tick(env.r(), false)["backstop"].as_array().unwrap().is_empty());
    let set = |v: Value| util::write_json(&env.r().join("config/events.json"), &json!({"coding_loop": v})).unwrap();
    set(json!({"general": {"enabled": true, "exclude_domains": ["work"]}}));
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
    set(json!({"general": {"enabled": true, "domains": ["side"]}}));
    assert!(!enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
    set(json!({"general": {"enabled": true}}));
    assert!(enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
    let rec = env.rec();
    assert!(rec.state == "queued" && rec.trigger == "auto" && rec.is_general() && rec.mode == "advisory", "{rec:?}");
    // Scope narrowed before the worker runs ⇒ the queued auto run is dropped; the owner can still run it.
    set(json!({"general": {"enabled": false}}));
    assert_eq!(run_pending(env.r(), &Fake::default())[0].2, "cancelled");
    assert_eq!(env.post("verify", json!({})).0, 200, "manual review is always allowed");
    run_pending(env.r(), &Fake::default());
    assert_eq!(env.rec().state, "ready");
}

#[test]
fn general_harvest_marks_verify_deferred_and_backstop_enqueues() {
    let env = setup_general(json!({"general": {"enabled": true}}));
    good_delivery(&env);
    let h = env.harvest();
    assert_eq!(h["harvested"][0]["verify_deferred"], true, "{h}");
    let t = tick(env.r(), false);
    assert_eq!(t["backstop"], json!([env.pid.clone()]), "{t}");
    assert!(env.rec().is_general());
}

#[test]
fn general_delivery_is_ready_with_delivery_md_as_the_summary() {
    let env = setup_general(json!({}));
    good_delivery(&env);
    env.harvest();
    assert_eq!(env.post("verify", json!({})).0, 200);
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    let d = rec.delivery.as_ref().unwrap();
    assert!(rec.state == "ready" && rec.rounds[0].hard_fails.is_empty() && rec.rounds[0].review.is_none() && rec.rounds[0].delivery_round == Some(0), "{rec:?}");
    assert!(d.conclusion == "pass" && d.pr_draft.is_none() && rec.llm_calls == 0, "{d:?}");
    let sum = rec.session_summary.as_ref().unwrap();
    assert!(sum.source == "delivery_md" && sum.text.contains("推荐 A（来源：官网文档）") && sum.text.contains("逐项自检"), "{sum:?}");
    assert!(d.summary_markdown.contains("会话总结（DELIVERY.md") && d.summary_markdown.contains("推荐 A") && !d.summary_markdown.contains("EXECUTOR-TRANSCRIPT-MARK"), "{}", d.summary_markdown);
    assert_eq!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().verification_verdict.as_deref(), Some("pass"));
    // The full session message is kept for the page (the receipt summary stays short).
    let p = env.card();
    assert!(proposals::read_session_summary(env.r(), &p).unwrap().contains("EXECUTOR-TRANSCRIPT-MARK"));
}

#[test]
fn general_hard_fails_block_deterministically() {
    // No DELIVERY.md: blocked; the session's last message is the summary.
    let env = setup_general(json!({}));
    env.write("deliverables/report.md", "x");
    env.harvest();
    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "blocked" && rec.rounds[0].hard_fails == [general::HARD_NO_DELIVERY_MD] && rec.rounds[0].failure_fingerprint.is_some(), "{rec:?}");
    assert!(rec.session_summary.as_ref().is_some_and(|s| s.source == "session" && s.text.contains("EXECUTOR-TRANSCRIPT-MARK")));
    let d = rec.delivery.as_ref().unwrap();
    assert!(d.conclusion == "blocked" && d.summary_markdown.contains("阻塞项（Zeno 确定性检查）") && d.summary_markdown.contains("DELIVERY.md"), "{}", d.summary_markdown);
    let (_, view) = env.post_get_view();
    assert!(view["can_fix"] == true && view["can_dismiss"] == true, "{view}");
    // External-action claim outside the reply draft ⇒ deterministic block naming the phrases.
    let env2 = setup_general(json!({}));
    claiming_delivery(&env2);
    env2.harvest();
    env2.post("verify", json!({}));
    run_pending(env2.r(), &Fake::default());
    let rec2 = env2.rec();
    assert!(rec2.state == "blocked" && rec2.rounds[0].hard_fails == [general::HARD_EXTERNAL_ACTION], "{rec2:?}");
    let md = &rec2.delivery.as_ref().unwrap().summary_markdown;
    assert!(md.contains("已发送") && md.contains("已提交"), "{md}");
}

#[test]
fn external_action_claims_ignore_negations_and_the_reply_draft() {
    use general::external_action_claims as claims;
    assert!(claims("尚未发送任何内容，回复只是草稿。\n报价单未发送；不要说已发送。").is_empty());
    assert!(claims("# 结论\n不要说已发送\n## 回复草稿\n我已提交").is_empty());
    assert_eq!(claims("# A\n报告已发送给张三")[0], (2, "已发送".to_string()));
    assert_eq!(claims("I have sent the email to Bob.")[0].1, "i have sent");
    assert!(claims("Nothing was sent; the draft has not been submitted. The API sent back 200.").is_empty(), "{:?}", claims("Nothing was sent; the API sent back 200."));
    assert_eq!(claims("## Summary\nThe form was submitted yesterday.\n## Reply draft\nI sent it")[0], (2, "was submitted".to_string()));
}

#[test]
fn general_rework_ticket_rearchives_and_converges() {
    let env = setup_general(json!({"max_fix_rounds": 2}));
    claiming_delivery(&env);
    env.harvest();
    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "blocked" && rec.mode == "advisory" && env.sent().is_empty(), "advisory ⇒ no automatic ticket: {rec:?}");
    let (code, out) = env.post("fix", json!({"note": "对外内容改成草稿"}));
    assert_eq!(code, 200, "{out}");
    let ticket = env.sent();
    let nonce = env.rec().fix_nonce.unwrap();
    assert!(ticket.contains(&format!("[ref:{nonce}]")) && ticket.contains("第 1/2 轮") && ticket.contains("`DELIVERY.md:2`") && ticket.contains("已发送")
        && ticket.contains("对外内容改成草稿") && ticket.contains("禁止发送任何消息") && !ticket.contains("git push") && !ticket.contains("独立"), "{ticket}");
    assert_eq!(ticket.matches(fence::UNTRUSTED_END).count(), 1);
    let notes = env.rec().notes;
    assert!(notes.len() == 1 && notes[0].action == "fix" && notes[0].note == "对外内容改成草稿" && notes[0].round == 0 && !notes[0].at.is_empty());
    // The session reworks: DELIVERY.md fixed, data.csv dropped; its reply after the nonce triggers re-harvest + re-archive.
    let before = env.card().receipt.unwrap().delivery.unwrap();
    env.write("DELIVERY.md", "# 结论\n推荐 A；报价单只写成草稿，未发送。\n");
    env.write("deliverables/report.md", "# 对比 v2\nA 支持 OAuth（来源：https://a.example/docs）\n");
    fs::remove_file(env.dir.join("deliverables/data.csv")).unwrap();
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "已改成草稿"}]}));
    tick(env.r(), false);
    let after = env.card().receipt.unwrap().delivery.unwrap();
    assert!(after.round == 1 && after.files.len() == 1 && after.files[0].sha256 != before.files.iter().find(|f| f.name == "report.md").unwrap().sha256, "{after:?}");
    assert_eq!(after.reply_draft_error, before.reply_draft_error, "reply draft is not drafted again");
    let arch = crate::task_session::archive_dir(env.r(), "work", &env.pid);
    assert!(arch.join("manifest.r0.json").is_file() && util::read_json(&arch.join("manifest.json"))["delivery"]["round"] == 1);
    assert_eq!(crate::task_session::serve(env.r(), "work", &env.pid, "1").unwrap().bytes, fs::read(env.dir.join("deliverables/report.md")).unwrap());
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.rounds.len() == 2 && rec.rounds[1].delivery_round == Some(1) && rec.current_round == 1, "{rec:?}");
    assert!(rec.session_summary.as_ref().unwrap().text.contains("未发送"), "the summary follows the reworked DELIVERY.md");
    let runs = crate::artifacts::get(env.r(), "work", &env.tid).unwrap().unwrap().runs;
    assert_eq!(runs.iter().filter(|r| r.kind == "task_delivery").count(), 2, "the re-archived delivery is attached again");
}

#[test]
fn general_auto_rework_only_when_enabled_and_same_error_fuse_applies() {
    let env = setup_general(json!({"max_fix_rounds": 2, "general": {"enabled": true, "auto_rework": true}}));
    env.write("deliverables/report.md", "x");
    env.harvest();
    assert!(enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "waiting_session" && rec.mode == "active" && rec.rounds[0].auto_dispatched && env.sent().contains("DELIVERY.md"), "{rec:?}");
    // Same failure again (still no DELIVERY.md) ⇒ same-error fuse escalates, no second ticket.
    let nonce = rec.fix_nonce.unwrap();
    fs::remove_file(env.r().join("sent.txt")).unwrap();
    env.show(json!({"state": "completed", "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "改好了"}]}));
    tick(env.r(), false);
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.escalation.as_deref() == Some("same_error") && env.sent().is_empty(), "{rec:?}");
    let lessons = crate::task_lessons::read_state(env.r(), "work", &env.pid).unwrap();
    assert_eq!(lessons.triggers["review_fail"].status, "unavailable", "lesson drafting is attempted once and tolerates a missing Fast Brain");
}

#[test]
fn dismiss_note_is_persisted_and_the_package_rebuilt() {
    let env = setup_general(json!({}));
    claiming_delivery(&env);
    env.harvest();
    env.post("verify", json!({}));
    run_pending(env.r(), &Fake::default());
    let (code, out) = env.post("verification/dismiss", json!({"note": "  只是描述历史，没有真的发送\n "}));
    assert_eq!(code, 200, "{out}");
    let rec = env.rec();
    assert!(rec.notes.len() == 1 && rec.notes[0].action == "dismiss" && rec.notes[0].note == "只是描述历史，没有真的发送" && rec.state == "queued", "{rec:?}");
    run_pending(env.r(), &Fake::default());
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.delivery.as_ref().unwrap().conclusion == "dismissed" && rec.notes.len() == 1);
    assert_eq!(crate::task_lessons::read_state(env.r(), "work", &env.pid).unwrap().triggers["dismiss"].status, "unavailable");
    // `task:` evidence now resolves to the owner's note (owner direction), only in its own domain.
    let id = crate::evidence::task_evidence_id("work", &env.pid);
    let ev = crate::evidence::resolve(env.r(), &id).unwrap();
    assert!(ev.direction == crate::evidence::Direction::Owner && ev.text.contains("没有真的发送") && ev.domain == "work");
    assert!(crate::evidence::resolve(env.r(), &crate::evidence::task_evidence_id("side", &env.pid)).is_none());
}
