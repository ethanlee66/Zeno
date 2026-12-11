//! End-to-end coding-loop tests: real temp git repo + worktree, fake `t3` CLI, injected fake model engines.
use super::*;
use crate::{proposals::{CreateT3ProposalInput, create_t3_proposal}, testkit::{root_with_domains, write_exec_script}};
use git_snap::tests::{g, repo_with_worktree};
use std::cell::RefCell;

const PASS: &str = r#"{"verdict":"pass","confidence":0.9,"spec_checks":[{"requirement":"新增 b()","status":"met","evidence":"src/lib.rs:2"}],"verified_claims":["unit 门禁通过"],"unverified_gaps":[],"blocking_issues":[],"advisory_notes":[]}"#;
const BLOCK_B1: &str = r#"{"verdict":"block","confidence":0.7,"blocking_issues":[{"id":"B1","category":"bug","severity":"high","file":"src/lib.rs","line":1,"title":"疑似越界","evidence":"x","fix_hint":"y"}]}"#;

#[derive(Default)]
struct Fake { replies: RefCell<Vec<String>>, prompts: RefCell<Vec<String>>, on_review: Option<Box<dyn Fn()>> }
impl Fake {
    fn with(replies: &[&str]) -> Self { Self { replies: RefCell::new(replies.iter().map(|s| s.to_string()).collect()), ..Default::default() } }
}
impl Engines for Fake {
    fn review(&self, _: &Path, _: &Path, _: &str, _: &CodingLoopConfig, prompt: &str, _: u64) -> Result<String> {
        self.prompts.borrow_mut().push(prompt.into());
        if let Some(h) = &self.on_review { h(); }
        let mut r = self.replies.borrow_mut();
        if r.is_empty() { Err("fake reviewer exhausted".into()) } else { Ok(r.remove(0)) }
    }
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
    fn show(&self, doc: Value) { util::write_json(&self.root.join("t3_show.json"), &doc).unwrap(); }
    fn commit(&self, file: &str, body: &str) { fs::write(self.wt.join(file), body).unwrap(); g(&self.wt, &["add", "-A"]); g(&self.wt, &["commit", "-q", "-m", "wip"]); }
}

/// `gate_cmd` is the configured gate argv (JSON array literal).
fn setup(gate_cmd: &str, coding_loop: Value) -> Env {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
    let r = fs::canonicalize(tmp.path()).unwrap();
    let (repo, wt, base) = repo_with_worktree(&r, "zeno/fix-a");
    write_exec_script(&r, "gates/unit.sh", "#!/bin/sh\nif grep -q 'pub fn b' src/lib.rs; then echo 'test result: ok. 1 passed; 0 failed'; else echo 'error: missing fn b (1 failed)' >&2; exit 1; fi\n");
    fs::write(r.join("config/projects.yaml"), format!("domains:\n  work:\n    active_projects:\n      - name: \"svc\"\n        path: \"{}\"\n        verify:\n          gates:\n            - name: unit\n              cmd: {gate_cmd}\n", repo.display())).unwrap();
    let t3 = write_exec_script(&r, "bin/t3", &format!("#!/bin/sh\nif [ \"$2\" = \"show\" ]; then cat '{show}'; exit 0; fi\nif [ \"$2\" = \"send\" ]; then cat > '{sent}'; echo '{{\"ok\":true}}'; exit 0; fi\nexit 1\n",
        show = r.join("t3_show.json").display(), sent = r.join("sent.txt").display()));
    util::write_json(&r.join("config/runtime.json"), &json!({"t3_bin": t3.to_string_lossy()})).unwrap();
    util::write_json(&r.join("config/events.json"), &json!({"coding_loop": coding_loop})).unwrap();
    let tid = s(&Todos::new(&r).add("work", "triage", "P1", "给 svc 增加 b()", &json!({})).unwrap()["todo"]["id"]);
    let p = create_t3_proposal(&r, CreateT3ProposalInput { domain: "work".into(), created_by: "ask_zeno".into(), repo_hint: "svc".into(), title: "增加 b()".into(), prompt: "请新增 pub fn b()".into(), todo_id: Some(tid), branch: Some("zeno/fix-a".into()), base_ref: Some("main".into()), ..Default::default() }).unwrap();
    let path = r.join(format!("state/proposals/work/{}.json", p.id));
    let mut doc = util::read_json(&path);
    doc["status"] = json!("executed");
    doc["receipt"] = json!({"thread_id": "thr_verify_1", "title": "增加 b()", "repo_path": repo.to_string_lossy(), "worktree": "main", "branch": "zeno/fix-a", "base_sha": base, "executed_at": iso_now(), "harvested_at": iso_now(), "t3_status": "completed", "result_summary": "已完成，测试全部通过"});
    util::write_json(&path, &doc).unwrap();
    let env = Env { _tmp: tmp, root: r, repo, wt, pid: p.id };
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "assistant", "text": "done"}]}));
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
    let fake = Fake::with(&[PASS]);
    let (code, body) = env.post("verify", json!({}));
    assert_eq!((code, body["queued"].as_bool(), body["verification"]["state"].as_str()), (200, Some(true), Some("queued")));
    assert_eq!(env.post("verify", json!({})).0, 200, "re-queue is idempotent");
    run_pending(env.r(), &fake);
    let t0 = env.rec();
    let d = t0.delivery.as_ref().unwrap();
    assert!(t0.state == "ready" && t0.risk_tier.as_deref() == Some("T0") && d.conclusion == "no_diff" && d.pr_draft.is_none() && fake.prompts.borrow().is_empty());
    assert!(d.summary_markdown.contains("已完成，测试全部通过") && t0.worktree_path.as_deref() == Some(env.wt.to_str().unwrap()));

    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    assert_eq!(env.post("verify", json!({})).0, 200);
    run_pending(env.r(), &fake);
    let rec = env.rec();
    let (last, d) = (rec.rounds.last().unwrap(), rec.delivery.as_ref().unwrap());
    assert!(rec.state == "ready" && rec.risk_tier.as_deref() == Some("T1") && d.conclusion == "pass", "{rec:?}");
    assert!(last.gates.len() == 1 && last.gates[0].passed && last.gates[0].summary.contains("1 passed") && last.diff.total_files == 1);
    let pr = d.pr_draft.as_ref().unwrap();
    assert!(pr.head == "zeno/fix-a" && pr.base == "main" && pr.body.contains("unit"));
    assert!(d.reply_draft_error.as_deref().unwrap().contains("来源消息") && rec.llm_calls == 1);
    let prompt = fake.prompts.borrow()[0].clone();
    assert!(prompt.contains("pub fn b()") && prompt.contains("unit `") && prompt.contains("执行者自述") && prompt.contains(reviewer::UNTRUSTED_BEGIN));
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
    let fake = Fake::with(&[PASS]);
    env.post("verify", json!({}));
    run_pending(env.r(), &fake);
    let rec = env.rec();
    let last = rec.rounds.last().unwrap();
    assert!(rec.state == "blocked" && last.gates[0].is_failure() && last.review.is_none() && last.failure_fingerprint.is_some() && fake.prompts.borrow().is_empty());
    assert!(rec.delivery.as_ref().unwrap().conclusion == "blocked" && rec.delivery.as_ref().unwrap().pr_draft.is_none());
    let (_, view) = env.get();
    assert!(view["can_fix"] == true && view["can_dismiss"] == true);

    // Thread still running ⇒ refuse to dispatch.
    env.show(json!({"thread": {"status": "running", "activeRunId": "run:1"}}));
    assert_eq!(env.post("fix", json!({})).1["code"], "not_ready");
    env.show(json!({"thread": {"status": "completed"}, "messages": []}));
    let (code, out) = env.post("fix", json!({"note": "注意保持 a() 不变"}));
    assert_eq!((code, out["verification"]["state"].as_str(), out["verification"]["current_round"].as_u64()), (200, Some("waiting_t3"), Some(1)), "{out}");
    let sent = fs::read_to_string(env.r().join("sent.txt")).unwrap();
    let nonce = env.rec().fix_nonce.unwrap();
    assert!(sent.contains(&format!("[ref:{nonce}]")) && sent.contains("missing fn b") && sent.contains("注意保持 a() 不变") && sent.contains("严禁 git push"));
    assert_eq!(env.post("verify", json!({})).1["code"], "not_ready");
    assert_eq!(env.post("fix", json!({})).1["code"], "fix_not_allowed");

    // Old idle thread without a reply after the ticket ⇒ not finished yet.
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "assistant", "text": "old"}, {"role": "user", "text": format!("ticket [ref:{nonce}]")}]}));
    tick(env.r(), false);
    assert_eq!(env.rec().state, "waiting_t3");
    // Reply after the ticket ⇒ re-harvest + next round, still failing with the same fingerprint ⇒ same-error fuse.
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "user", "text": format!("ticket [ref:{nonce}]")}, {"role": "assistant", "text": "已修复（其实没有）"}]}));
    let t = tick(env.r(), false);
    assert_eq!(t["rework_harvested"].as_array().unwrap().len(), 1, "{t}");
    assert_eq!(env.rec().state, "queued");
    assert!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().result_summary.unwrap().contains("其实没有"));
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.rounds.len() == 2 && rec.rounds[1].round == 1 && rec.last_error.as_deref().unwrap().contains("同错熔断"), "{rec:?}");

    // Owner continues after escalation; this time the code is fixed ⇒ passes on round 2.
    env.show(json!({"thread": {"status": "completed"}, "messages": []}));
    assert_eq!(env.post("fix", json!({})).0, 200);
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let nonce = env.rec().fix_nonce.unwrap();
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "done"}]}));
    tick(env.r(), false);
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.current_round == 2 && rec.rounds.iter().map(|r| r.round).collect::<Vec<_>>() == [0, 1, 2]);
    assert_eq!(fix_block_reason(&VerificationRecord { state: "blocked".into(), thread_id: "thr_verify_1".into(), current_round: 3, ..rec.clone() }).unwrap(), "已达返工硬上限 3 轮");
}

#[test]
fn round_cap_escalates_and_failed_send_restores_state() {
    let env = setup_unit(json!({"max_fix_rounds": 1}));
    env.commit("src/lib.rs", "pub fn a() { let _ = 1; }\n");
    let fake = Fake::default();
    env.post("verify", json!({}));
    run_pending(env.r(), &fake);
    assert_eq!(env.rec().state, "blocked");
    // Broken T3 CLI ⇒ send fails ⇒ state restored, nothing advanced.
    let good = util::read_json(&env.r().join("config/runtime.json"));
    let bad = write_exec_script(env.r(), "bin/t3-bad", "#!/bin/sh\nif [ \"$2\" = \"show\" ]; then echo '{\"thread\":{\"status\":\"completed\"}}'; exit 0; fi\ncat >/dev/null; echo boom >&2; exit 9\n");
    util::write_json(&env.r().join("config/runtime.json"), &json!({"t3_bin": bad.to_string_lossy()})).unwrap();
    let (code, out) = env.post("fix", json!({}));
    assert!(code == 502 && out["code"] == "send_failed");
    let rec = env.rec();
    assert!(rec.state == "blocked" && rec.current_round == 0 && rec.last_error.unwrap().contains("exit 9"));
    util::write_json(&env.r().join("config/runtime.json"), &good).unwrap();
    assert_eq!(env.post("fix", json!({})).0, 200);
    let nonce = env.rec().fix_nonce.unwrap();
    env.commit("src/lib.rs", "pub fn a() { let _ = 2; }\n");
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "x"}]}));
    tick(env.r(), false);
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.last_error.unwrap().contains("返工上限"));
}

#[test]
fn poisoned_gate_pauses_until_trusted_then_t3_review_refutes_blockers() {
    let env = setup("[\"./check.sh\"]", json!({}));
    // check.sh exists on main (committed) and is modified by this diff.
    fs::write(env.repo.join("check.sh"), "#!/bin/sh\nexit 0\n").unwrap();
    g(&env.repo, &["add", "-A"]);
    g(&env.repo, &["commit", "-q", "-m", "gate"]);
    g(&env.wt, &["merge", "-q", "--ff-only", "main"]);
    let base = g(&env.wt, &["rev-parse", "HEAD"]);
    let path = env.r().join(format!("state/proposals/work/{}.json", env.pid));
    let mut doc = util::read_json(&path);
    doc["receipt"]["base_sha"] = json!(base);
    util::write_json(&path, &doc).unwrap();
    fs::write(env.wt.join("check.sh"), "#!/bin/sh\necho trusted-run\nexit 0\n").unwrap();
    fs::set_permissions(env.wt.join("check.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");

    let fake = Fake::with(&[BLOCK_B1, r#"{"results":[{"id":"B1","reachable":false,"already_guarded":true,"failure_scenario":"","confirmed":false}]}"#]);
    env.post("verify", json!({}));
    run_pending(env.r(), &fake);
    let rec = env.rec();
    let last = rec.rounds.last().unwrap();
    assert!(rec.state == "blocked" && rec.risk_tier.as_deref() == Some("T3") && last.paused_gates.len() == 1 && last.gates.is_empty() && fake.prompts.borrow().is_empty(), "{rec:?}");
    let (_, view) = env.get();
    assert!(view["can_fix"] == false && s(&view["fix_block_reason"]).contains("信任"));

    assert_eq!(env.post("verify", json!({"trust_modified_scripts": true})).0, 200);
    run_pending(env.r(), &fake);
    let rec = env.rec();
    let last = rec.rounds.last().unwrap();
    let v = last.review.as_ref().unwrap();
    assert!(rec.state == "ready" && last.gates[0].passed && last.gates[0].tail_log.contains("trusted-run") && v.verdict == "pass_with_notes" && v.refuted == ["B1"] && rec.llm_calls == 2, "{rec:?}");
    assert!(fake.prompts.borrow()[1].contains("证伪"));

    // Trust is bound to that diff: a new change pauses the gate again.
    fs::write(env.wt.join("check.sh"), "#!/bin/sh\necho changed-again\n").unwrap();
    env.commit("check.sh", "#!/bin/sh\necho changed-again\n");
    env.post("verify", json!({}));
    run_pending(env.r(), &fake);
    assert!(env.rec().state == "blocked" && !env.rec().rounds.last().unwrap().paused_gates.is_empty());
}

#[test]
fn mid_run_change_errors_and_stale_runs_recover_and_dismiss_delivers() {
    let env = setup_unit(json!({}));
    env.commit("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let wt = env.wt.clone();
    let fake = Fake { on_review: Some(Box::new(move || fs::write(wt.join("late.txt"), "x").unwrap())), ..Fake::with(&[PASS]) };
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
    for (st, needle) in [("running_gates", "中断"), ("dispatching_fix", "不会自动重发")] {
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
    assert!(route(r, "GET", "/api/proposals/t3/status", &Value::Null).is_none() && route(r, "GET", "/api/proposals", &Value::Null).is_none());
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
    let msgs = |m: Value| json!({"thread": {"status": "completed"}, "messages": m});
    assert!(!t3::replied_after_nonce(&json!({"thread": {"status": "running", "activeRunId": "r"}}), "n1", old));
    assert!(!t3::replied_after_nonce(&msgs(json!([{"role": "user", "text": "x [ref:n1]"}])), "n1", old));
    assert!(t3::replied_after_nonce(&msgs(json!([{"role": "user", "text": "x [ref:n1]"}, {"role": "assistant", "text": "ok"}])), "n1", &now));
    assert!(!t3::replied_after_nonce(&msgs(json!([{"role": "assistant", "text": "older reply"}])), "n1", &now), "nonce absent and too soon");
    assert!(t3::replied_after_nonce(&msgs(json!([{"role": "assistant", "text": "many later"}])), "n1", old), "nonce scrolled out long ago");
}

// ---------------- M3: active-mode bounded auto rework ----------------

const SMART_GATE: &str = "#!/bin/sh\nif grep -q SYNTAX src/lib.rs; then echo 'error[E0425]: cannot find value `SYNTAX` in this scope' >&2; exit 101; fi\nif ! grep -q 'pub fn b' src/lib.rs; then echo 'test result: FAILED. 0 passed; 1 failed (missing b)' >&2; exit 101; fi\necho 'test result: ok. 1 passed; 0 failed'\n";

/// Active repo (per-repo opt-in) with the smart gate; returns env after an `auto` run of round 0.
fn active_env(lib: &str, coding_loop: Value) -> Env {
    let env = setup_unit(coding_loop);
    write_exec_script(env.r(), "gates/unit.sh", SMART_GATE);
    let yaml = util::read_text(&env.r().join("config/projects.yaml")).unwrap();
    fs::write(env.r().join("config/projects.yaml"), format!("{yaml}          mode: \"active\"\n")).unwrap();
    env.commit("src/lib.rs", lib);
    env
}
fn sent(env: &Env) -> String { fs::read_to_string(env.r().join("sent.txt")).unwrap_or_default() }
/// Simulates T3 finishing the rework: optional fix commit, then a reply after the ticket nonce, then one tick + run.
fn t3_replies(env: &Env, fix: Option<&str>, fake: &Fake) {
    if let Some(body) = fix { env.commit("src/lib.rs", body); }
    let nonce = env.rec().fix_nonce.unwrap();
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "user", "text": format!("[ref:{nonce}]")}, {"role": "assistant", "text": "已修复"}]}));
    tick(env.r(), false);
    run_pending(env.r(), fake);
}

#[test]
fn m3_compile_error_converges_in_one_auto_round() {
    let env = active_env("pub fn a() { SYNTAX }\npub fn b() {}\n", json!({}));
    let fake = Fake::with(&[PASS]);
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &fake);
    let rec = env.rec();
    assert!(rec.state == "waiting_t3" && rec.mode == "active" && rec.current_round == 1 && rec.rounds[0].auto_dispatched, "{rec:?}");
    assert!(sent(&env).contains("E0425") && sent(&env).contains("严禁 git push"));
    let calls_before = rec.llm_calls;
    t3_replies(&env, Some("pub fn a() {}\npub fn b() {}\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.rounds.len() == 2 && rec.delivery.as_ref().unwrap().conclusion == "pass", "{rec:?}");
    assert_eq!(rec.llm_calls, calls_before + 1, "auto rounds never reset the cumulative budget");
    let m = metrics::summary(env.r(), 7);
    assert_eq!((m["total"]["rework"]["converged"].as_u64(), m["total"]["first_pass"]["passed"].as_u64()), (Some(1), Some(0)));
}

#[test]
fn m3_unit_test_error_converges_in_two_auto_rounds() {
    let env = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    let fake = Fake::with(&[PASS]);
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &fake);
    assert!(env.rec().state == "waiting_t3" && sent(&env).contains("missing b"));
    // Round 1: T3 introduces a different (compile) failure ⇒ new fingerprint ⇒ second auto round.
    t3_replies(&env, Some("pub fn a() { SYNTAX }\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "waiting_t3" && rec.current_round == 2 && sent(&env).contains("第 2/2 轮"), "{rec:?}");
    t3_replies(&env, Some("pub fn a() {}\npub fn b() {}\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "ready" && rec.rounds.iter().map(|r| r.round).collect::<Vec<_>>() == [0, 1, 2]);
}

#[test]
fn m3_stuck_loop_trips_same_error_fuse_after_one_auto_round() {
    let env = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    let fake = Fake::default();
    enqueue(env.r(), "work", &env.pid, "auto", false, "verify").unwrap();
    run_pending(env.r(), &fake);
    assert_eq!(env.rec().state, "waiting_t3");
    fs::remove_file(env.r().join("sent.txt")).unwrap();
    t3_replies(&env, Some("pub fn a() { let _spin = 1; }\n"), &fake);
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
    t3_replies(&env, Some("pub fn a() { SYNTAX }\n"), &fake);
    let rec = env.rec();
    assert!(rec.state == "escalated" && rec.escalation.as_deref() == Some("spread") && rec.rounds[1].spread_alert.is_some() && !env.r().join("sent.txt").exists(), "{rec:?}");
    assert!(rec.delivery.as_ref().unwrap().warnings.iter().any(|w| w.contains("扩散")));

    // Owner-triggered re-run in an active repo never auto-dispatches.
    let env2 = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    env2.post("verify", json!({}));
    run_pending(env2.r(), &Fake::default());
    assert!(env2.rec().state == "blocked" && !env2.r().join("sent.txt").exists());

    // A repo without `mode: active` stays advisory even for auto runs.
    let env3 = setup_unit(json!({"mode": "active"}));
    env3.commit("src/lib.rs", "pub fn a() { let _x = 0; }\n");
    enqueue(env3.r(), "work", &env3.pid, "auto", false, "verify").unwrap();
    run_pending(env3.r(), &Fake::default());
    assert!(env3.rec().state == "blocked" && env3.rec().mode == "advisory" && !env3.r().join("sent.txt").exists());

    // Probe failure fails closed: running thread ⇒ escalated, not sent.
    let env4 = active_env("pub fn a() { let _x = 0; }\n", json!({}));
    env4.show(json!({"thread": {"status": "running", "activeRunId": "r1"}}));
    enqueue(env4.r(), "work", &env4.pid, "auto", false, "verify").unwrap();
    run_pending(env4.r(), &Fake::default());
    assert!(env4.rec().state == "escalated" && env4.rec().last_error.unwrap().contains("自动返工已停止") && !env4.r().join("sent.txt").exists());
}

// ---------------- M4: design-first two-phase + pre-dispatch ----------------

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
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "user", "text": "task"}, {"role": "assistant", "text": "## 方案\n1. 改 src/lib.rs 增加 b()\n2. 补测试"}]}));
    let h = proposals::harvest_finished_t3(env.r(), false).unwrap();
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

    // Idle thread still showing the old plan ⇒ not harvested; reply after the nonce ⇒ harvested, verification follows.
    proposals::harvest_finished_t3(env.r(), false).unwrap();
    assert!(proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap().harvested_at.is_none());
    env.show(json!({"thread": {"status": "completed"}, "messages": [{"role": "user", "text": format!("approve [ref:{nonce}]")}, {"role": "assistant", "text": "实现完成"}]}));
    let h2 = proposals::harvest_finished_t3(env.r(), false).unwrap();
    assert!(h2["harvested"][0]["verify_deferred"] == true && h2["harvested"][0]["design_ready"] == false, "{h2}");
    let r = proposals::read_proposal(env.r(), "work", &env.pid).unwrap().unwrap().receipt.unwrap();
    assert!(r.pending_nonce.is_none() && r.result_summary.unwrap().contains("实现完成"));
    assert!(enqueue_after_harvest(env.r(), "work", &env.pid).unwrap());
}

#[test]
fn m4_predispatch_locates_files_hashes_them_and_skips_non_git() {
    let env = setup_unit(json!({}));
    // A fresh pending card on the same repo.
    let p = create_t3_proposal(env.r(), CreateT3ProposalInput { domain: "work".into(), created_by: "ask_zeno".into(), repo_hint: "svc".into(), title: "加 b()".into(), prompt: "新增 b".into(), ..Default::default() }).unwrap();
    let url = |tail: &str| format!("/api/proposals/work/{}/{tail}", p.id);
    let (code, out) = route(env.r(), "POST", &url("predispatch"), &json!({})).unwrap().unwrap();
    assert!(code == 200 && out["proposal"]["predispatch"]["status"] == "queued");
    assert_eq!(route(env.r(), "POST", &url("predispatch"), &json!({})).unwrap().unwrap().1["code"], "busy");
    let fake = Fake::with(&[r#"{"readiness":"ready","summary":"改 lib.rs","candidate_files":[{"path":"src/lib.rs","reason":"入口"},{"path":"../x","reason":"bad"}],"ambiguities":[]}"#]);
    run_pending(env.r(), &fake);
    let got = proposals::read_proposal(env.r(), "work", &p.id).unwrap().unwrap();
    let pd = got.predispatch.as_ref().unwrap();
    assert!(pd.status == "ready" && got.payload.context_files == ["src/lib.rs"] && got.content_hash != p.content_hash, "{got:?}");
    assert!(fake.prompts.borrow()[0].contains("只读代码定位员") && fake.prompts.borrow()[0].contains("src/lib.rs"));
    // Clarify only when needs_clarification.
    assert_eq!(route(env.r(), "POST", &url("predispatch/clarify"), &json!({})).unwrap().unwrap().1["code"], "not_allowed");
    let fake2 = Fake::with(&[r#"{"readiness":"needs_clarification","summary":"不清楚","candidate_files":[],"ambiguities":["b() 返回什么？"]}"#]);
    route(env.r(), "POST", &url("predispatch"), &json!({})).unwrap().unwrap();
    run_pending(env.r(), &fake2);
    let got = proposals::read_proposal(env.r(), "work", &p.id).unwrap().unwrap();
    assert!(got.predispatch.as_ref().unwrap().status == "needs_clarification" && got.payload.context_files.is_empty());
    let (_, c) = predispatch::clarify_with(env.r(), "work", &p.id, &fake2).unwrap();
    assert!(s(&c["error"]).contains("来源消息"), "no local source message ⇒ explained, nothing composed");

    // Non-git target ⇒ skipped immediately.
    let plain = env.r().join("plain");
    fs::create_dir_all(&plain).unwrap();
    let q = create_t3_proposal(env.r(), CreateT3ProposalInput { domain: "work".into(), created_by: "ask_zeno".into(), repo_hint: plain.to_string_lossy().into(), title: "写文档".into(), prompt: "x".into(), ..Default::default() }).unwrap();
    let (_, o) = route(env.r(), "POST", &format!("/api/proposals/work/{}/predispatch", q.id), &json!({})).unwrap().unwrap();
    assert_eq!(o["proposal"]["predispatch"]["status"], "skipped");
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
    t3_replies(&env, Some("pub fn a() { SYNTAX }\n"), &Fake::default());
    assert!(env.rec().state == "blocked" && !env.r().join("sent.txt").exists(), "{:?}", env.rec());
    assert!(enqueue(env.r(), "work", &env.pid, "rework", false, "verify").is_err(), "stale rework enqueue refused");

    // Unparseable thread status ⇒ probe fails closed (owner fix refused, nothing sent).
    fs::write(env.r().join("t3_show.json"), "not json").unwrap();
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
    assert_eq!(env.rec().state, "waiting_t3");
    let mut r = env.rec();
    r.budget_started_at = (chrono::Local::now() - chrono::Duration::hours(2)).to_rfc3339();
    util::write_typed(&record_path(env.r(), "work", &env.pid), &r).unwrap();
    fs::remove_file(env.r().join("sent.txt")).unwrap();
    // T3 took 2 h and still fails differently: the round is verified (evidence kept), then the budget wall escalates.
    t3_replies(&env, Some("pub fn a() { let _y = 2; }\n"), &Fake::default());
    let rec = env.rec();
    assert!(rec.rounds.len() == 2 && rec.rounds[1].gates[0].is_failure() && rec.state == "escalated" && rec.escalation.as_deref() == Some("budget"), "{rec:?}");
    assert!(!env.r().join("sent.txt").exists());
}
