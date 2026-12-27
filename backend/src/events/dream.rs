//! Nightly memory consolidation rhythm (`memory-dream`, §7): per domain, runs `memory::dream` with the brain's
//! sandboxed single shot, auto-applies validated `Touch` ops (W6, when `dreaming.auto_touch`), submits content ops as
//! one capped `dream` proposal per domain (merged into its pending one), then commits the cursor and the audit row.
//! Holds only `state/locks/memory-dream.lock` — never `router.lock` — so triage keeps running. Domains are processed
//! one by one and a failing domain does not affect the others. `shadow` writes the audit only; `off` does nothing.
//! After each domain's fact pass the habits pass (`dream::habits`) learns what the owner keeps telling task-session
//! agents. Habits of the workspace apply without asking; extending one to every workspace is a proposal. Either pass
//! may fail without affecting the other. Last, `repo_learning` keeps the list of local repositories current.
use super::*;
use crate::{
    http::Http,
    brain::{self, oneshot},
    evolution::{self, registry::{self, Submitted}},
    memory::{self, FactKind, MemoryOp, dream::{self, DreamOutcome, Mode, habits::{self, HabitsOutcome, Known}}, habits as learned, review::{self, Outcome, ReviewOp}},
    todos::Todos,
    usage::{self, UsageRow},
};
use std::path::PathBuf;

const LOCK: &str = "state/locks/memory-dream.lock";
const CREATOR: &str = "dream";
/// Earlier proposals whose rejected ops are not proposed again.
const REJECT_MEMORY_CREATORS: &[&str] = &["dream", "checkup"];
const TITLE: &str = "夜间记忆整理：待审条目";
const REASON: &str = "夜间整理依据本域原始记录核验记忆：新增、改正、冲突与归档建议（每条附原文证据，来源由系统判定）。";
const HABITS_CREATOR: &str = "habits";
const HABITS_TITLE: &str = "学到的习惯：是否用于所有工作区";
const HABITS_REASON: &str = "这些习惯已在学到它们的工作区生效。批准后，所有工作区的新会话都会照做；驳回则只留在原工作区。";
const STATE_KEY: &str = "last_memory_dream_at";
/// Audit reason when new ops did not fit the pending proposal and the cursor was kept.
const DEFERRED_CAP: &str = "deferred_cap";

/// Model callback: `(domain, prompt) -> text`.
pub type Llm<'a> = dyn FnMut(&str, &str) -> Result<String> + 'a;

#[derive(Clone, Debug, Default)]
pub struct Request { pub domain: Option<String>, pub mode_override: Option<Mode>, pub trigger: &'static str }

/// The brain's sandboxed single shot with usage accounting (`UNSUPPORTED` without a sandboxed engine, see `oneshot::plan`).
pub fn brain_llm(root: PathBuf, events_cfg: &Value) -> impl FnMut(&str, &str) -> Result<String> + use<> {
    let cfg = brain::load(&root, events_cfg).map(|(_, c)| c);
    move |domain, prompt| {
        let cfg = cfg.as_ref().map_err(Clone::clone)?;
        let res = oneshot::run(&root, cfg, prompt)?;
        let model = if res.resolved_model.is_empty() { cfg.model.clone() } else { res.resolved_model.clone() };
        let (engine, provider) = oneshot::usage_identity(&res, cfg);
        usage::record(&root, UsageRow {
            kind: "memory_dream", domain, session: None, event_id: None, engine, provider,
            model: &model, ok: res.ok, duration_seconds: Some(res.duration_seconds), usage: &res.usage,
        });
        oneshot::text_of(res)
    }
}

fn target_domains(root: &Path, req: &Request, wanted: &[String]) -> Result<Vec<String>> {
    let store = Todos::new(root);
    if let Some(d) = req.domain.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        return Ok(vec![store.lookup(d)?.ok_or_else(|| format!("未知域：{d}"))?]);
    }
    let all: Vec<String> = store.registry()?.domains.iter().map(|d| d.id.clone()).collect();
    if wanted.iter().any(|w| w.trim() == "*") { return Ok(all); }
    let picked: Vec<String> = wanted.iter().filter_map(|w| store.lookup(w).ok().flatten()).collect();
    Ok(all.into_iter().filter(|d| picked.contains(d)).collect())
}

fn rejected_before(root: &Path) -> Vec<String> {
    evolution::list_all(root, None).into_iter().filter(|p| REJECT_MEMORY_CREATORS.contains(&p.created_by.as_str()))
        .flat_map(|p| p.ops).filter(|o| o.status == registry::OP_REJECTED).map(|o| o.id).collect()
}

fn payload_id(op: &ReviewOp) -> String { serde_json::to_value(op).map(|v| registry::op_id(&v)).unwrap_or_default() }

/// Applies one domain's propose-mode outcome. Returns whether the cursor may advance: nothing failed and every new
/// content op made it into the (capped) pending proposal. When the owner has not reviewed and the proposal is full,
/// ops that do not fit are deferred (`deferred_cap`): the cursor stays so their evidence is re-read next time (the
/// window stays bounded by `lookback_days_max` and the corpus char cap).
fn apply(root: &Path, domain: &str, cfg: &memory::MemoryConfig, out: &mut DreamOutcome, rejected: &[String]) -> bool {
    // The pool's consolidation proposes into the global `memory` file; every other domain into its own file.
    let (scope, target) = memory::write_target(root, domain);
    let rec = &mut out.record;
    let mut touch = std::mem::take(&mut out.touch);
    if cfg.dreaming.auto_touch && !touch.is_empty() {
        let ops: Vec<(String, ReviewOp)> = touch.drain(..).enumerate().map(|(i, o)| (format!("touch{i}"), o)).collect();
        match review::apply(root, &scope, target, "", &ops) {
            Ok(rep) => rec.touch_applied = rep.results.iter().filter(|r| r.outcome == Outcome::Approved).count(),
            Err(e) => { log_error(root, &format!("Memory dream touch failed ({domain}): {}", redact(&e, 160))); (rec.status, rec.reason) = (dream::STATUS_FAILED.into(), "touch_failed".into()); return false; }
        }
    }
    // Ops the owner already rejected in an earlier dream / checkup proposal are not proposed again (`record.content`
    // lists the same ops in the same order).
    let (mut content, mut listed, mut evidenced) = (vec![], vec![], vec![]);
    for (op, r) in std::mem::take(&mut out.content).into_iter().zip(std::mem::take(&mut rec.content)) {
        if rejected.contains(&payload_id(&op)) {
            rec.drops.push(dream::validate::Dropped { op: r.op, reason: dream::validate::REJECTED_BEFORE.into(), id: r.id });
        } else {
            if r.source == "model" { evidenced.push(payload_id(&op)); }
            content.push(op);
            listed.push(r);
        }
    }
    rec.content = listed;
    let cap = cfg.dreaming.max_ops_per_domain + touch.len();
    evidenced.extend(touch.iter().map(payload_id));
    content.extend(touch);
    if content.is_empty() { return true; }
    match evolution::submit_memory_ops(root, &scope, target, "", TITLE, REASON, CREATOR, &content, Some(cap)) {
        Ok((doc, how, deferred)) => {
            rec.proposal_id = Some(doc.id);
            rec.proposal_status = Some(match how { Submitted::Created => "created", Submitted::Merged => "merged", Submitted::Duplicate => "unchanged" }.into());
            // Only evidence-backed (model) ops hold the cursor; deterministic checkup archives come back every run.
            let held = deferred.iter().any(|id| evidenced.contains(id));
            if held { rec.reason = DEFERRED_CAP.into(); }
            !held
        }
        Err(e) => { log_error(root, &format!("Memory dream proposal failed ({domain}): {}", redact(&e, 160))); (rec.status, rec.reason) = (dream::STATUS_FAILED.into(), "submit_failed".into()); false }
    }
}

fn pref_texts(p: &evolution::EvolutionProposal, status: &str) -> Vec<String> {
    p.ops.iter().filter(|o| o.status == status).filter_map(|o| match serde_json::from_value(o.payload.clone()) {
        Ok(ReviewOp { op: MemoryOp::Append { kind: FactKind::Pref | FactKind::Rule, text, .. }, .. }) => Some(text),
        _ => None,
    }).collect()
}

/// Pref / rule texts other creators proposed that wait for the owner or were turned down, in `domain`'s own scope and
/// the global one: another workspace's proposals never reach this domain's prompt. Turning down a habit for every
/// workspace does not stop another workspace from learning it.
fn known_habits(root: &Path, domain: &str) -> Known {
    let (scope, _) = memory::write_target(root, domain);
    let mut known = Known::default();
    for p in evolution::list_all(root, None).iter().filter(|p| p.kind == registry::KIND_MEMORY_UPDATE && p.created_by != HABITS_CREATOR && (p.scope == scope || p.scope == "global")) {
        known.pending.extend(pref_texts(p, registry::OP_PENDING));
        if REJECT_MEMORY_CREATORS.contains(&p.created_by.as_str()) { known.rejected.extend(pref_texts(p, registry::OP_REJECTED)); }
    }
    known
}

/// Asks the owner whether habits that hold everywhere should apply in every workspace, once per habit. What does not
/// fit the waiting proposal is asked on a later night.
fn promote_habits(root: &Path, domain: &str, rec: &mut habits::HabitsRecord) {
    let asked: Vec<String> = evolution::list_all(root, None).iter().filter(|p| p.created_by == HABITS_CREATOR)
        .flat_map(|p| [registry::OP_PENDING, registry::OP_REJECTED].map(|st| pref_texts(p, st)).concat()).collect();
    let ops: Vec<ReviewOp> = learned::active(root, domain).iter().filter(|h| h.wide && !asked.iter().any(|t| memory::near_duplicate(t, &h.text)))
        .filter_map(|h| habits::promotion(root, h)).collect();
    if ops.is_empty() { return; }
    match evolution::submit_memory_ops(root, "global", "memory", "", HABITS_TITLE, HABITS_REASON, HABITS_CREATOR, &ops, Some(habits::MAX_PER_RUN)) {
        Ok((doc, ..)) => rec.proposal_id = Some(doc.id),
        Err(e) => log_error(root, &format!("Memory habits proposal failed ({domain}): {}", redact(&e, 160))),
    }
}

/// Applies the night's changes, then moves the cursor; when applying fails the same turns are read again next time.
fn apply_habits(root: &Path, domain: &str, out: &mut HabitsOutcome) {
    let failed = |what: &str, e: &str| log_error(root, &format!("Memory habits {what} failed ({domain}): {}", redact(e, 160)));
    if let Err(e) = learned::apply(root, domain, std::mem::take(&mut out.changes)) {
        failed("update", &e);
        (out.record.status, out.record.reason) = (dream::STATUS_FAILED.into(), "apply_failed".into());
        return;
    }
    if let Some(c) = &out.cursor {
        match habits::save_cursor(root, domain, c) { Ok(()) => out.record.cursor_advanced = true, Err(e) => failed("cursor", &e) }
    }
    promote_habits(root, domain, &mut out.record);
}

/// Runs consolidation while holding the dream lock. Domains run one after another; each gets its own audit row.
pub fn run_locked(root: &Path, req: &Request, llm: &mut Llm, _lock: util::Lock) -> Result<Value> {
    let mut cfg = memory::load_config(root);
    if let Some(m) = req.mode_override { cfg.dreaming.mode = m.as_str().into(); }
    let mode = Mode::parse(&cfg.dreaming.mode).unwrap_or(Mode::Propose);
    if mode == Mode::Off { return Ok(json!({"ok": true, "mode": "off", "skipped": "off", "domains": []})); }
    let domains = target_domains(root, req, &cfg.dreaming.domains)?;
    crate::evidence::conversations_readable(root)?;
    // Repositories first: what is added tonight gets its line in the same run.
    let registered = if mode == Mode::Propose && req.domain.is_none() { crate::repo_learning::register(root) } else { Ok(0) };
    if let Err(e) = &registered { log_error(root, &format!("Registering repositories failed: {}", redact(e, 160))); }
    let rejected = if mode == Mode::Propose { rejected_before(root) } else { vec![] };
    let mut rows = vec![];
    for d in &domains {
        let mut out = dream::run_domain(root, d, &cfg, req.trigger, &mut |p| llm(d, p));
        let advance = mode == Mode::Propose && apply(root, d, &cfg, &mut out, &rejected);
        let logged = |res: Result<()>| if let Err(e) = res { log_error(root, &format!("Memory dream audit failed ({d}): {}", redact(&e, 160))); };
        // Before the second model call, so an interrupted habits pass cannot undo the fact pass.
        logged(dream::commit_cursor(root, d, &mut out, advance));
        let mut learned = habits::run(root, d, &cfg, &known_habits(root, d), &mut |p| llm(d, p));
        if mode == Mode::Propose { apply_habits(root, d, &mut learned); }
        out.record.habits = (learned.record.turns > 0).then_some(learned.record);
        logged(dream::append_run(root, &out.record));
        let described = if mode == Mode::Propose { crate::repo_learning::describe(root, d, &mut |p| llm(d, p)) } else { Ok(0) };
        if let Err(e) = &described { log_error(root, &format!("Describing repositories failed ({d}): {}", redact(e, 160))); }
        let r = &out.record;
        rows.push(json!({
            "domain": d, "status": r.status, "reason": r.reason, "evidence": r.evidence, "new_evidence": r.new_evidence,
            "touch_applied": r.touch_applied, "content": r.content.len(), "dropped": r.drops.len(), "proposal_id": r.proposal_id,
            "habits": r.habits, "repos_described": described.unwrap_or(0),
        }));
    }
    Ok(json!({"ok": true, "mode": mode.as_str(), "trigger": req.trigger, "repos_added": registered.unwrap_or(0), "domains": rows}))
}

pub fn run_with(root: &Path, req: &Request, llm: &mut Llm) -> Result<Value> {
    let Some(lock) = util::Lock::wait(&root.join(LOCK), 0.0)? else { return Ok(json!({"ok": false, "busy": true, "rhythm": "memory_dream"})) };
    run_locked(root, req, llm, lock)
}

/// `zeno-event-router --mode memory-dream` (desktop scheduler, `dreaming.time`). `--dry-run` runs in shadow mode.
pub fn run(root: &Path, events_cfg: &Value, options: &Options) -> Result<Value> {
    let req = Request { domain: None, mode_override: options.dry_run.then_some(Mode::Shadow), trigger: "schedule" };
    let mut llm = brain_llm(root.to_path_buf(), events_cfg);
    let res = run_with(root, &req, &mut llm)?;
    if res["ok"] == true && !options.dry_run {
        let _ = update_state(root, |st| { st[STATE_KEY] = json!(iso(Local::now().fixed_offset())); });
    }
    Ok(res)
}

/// `POST /api/memory/dream/run` `{domain?, mode_override?: "shadow"}`: validates, takes the dream lock, and runs in a
/// background thread (a model call per domain can take minutes); the result lands in `GET /api/memory/dreams`.
pub fn run_api(root: &Path, body: &Value) -> Result<Http> {
    let mode_override = match s(&body["mode_override"]).trim() {
        "" => None,
        "shadow" => Some(Mode::Shadow),
        other => return Ok(crate::http::error(400, format!("mode_override 只支持 shadow（收到 {other}）"))),
    };
    let domain = Some(s(&body["domain"])).filter(|d| !d.trim().is_empty());
    let req = Request { domain, mode_override, trigger: "manual" };
    let cfg = memory::load_config(root);
    let mode = mode_override.map_or(cfg.dreaming.mode.clone(), |m| m.as_str().into());
    if mode == "off" { return Ok(crate::http::error(400, "夜间整理已关闭（dreaming.mode=off）；可传 mode_override=shadow 预览")); }
    let domains = match target_domains(root, &req, &cfg.dreaming.domains) { Ok(d) => d, Err(e) => return Ok(crate::http::error(400, e)) };
    let Some(lock) = util::Lock::wait(&root.join(LOCK), 0.0)? else { return Ok(crate::http::error(409, "夜间整理正在运行，请稍后查看整理记录")) };
    let events_cfg = util::read_json(&root.join("config/events.json"));
    let root_buf = root.to_path_buf();
    std::thread::spawn(move || {
        let mut llm = brain_llm(root_buf.clone(), &events_cfg);
        if let Err(e) = run_locked(&root_buf, &req, &mut llm, lock) { log_error(&root_buf, &format!("Memory dream failed: {}", redact(&e, 160))); }
    });
    Ok((202, json!({"ok": true, "started": true, "async": true, "domains": domains, "mode": mode})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{evolution::list_all, memory::{MemoryOp, dream::tests::{dream_root, model_reply}}};

    fn manual(domain: &str, shadow: bool) -> Request { Request { domain: Some(domain.into()), mode_override: shadow.then_some(Mode::Shadow), trigger: "manual" } }
    fn file(r: &Path) -> String { memory::read_domain_raw(r, "work") }
    fn today_msg(r: &Path, id: &str, content: &str) {
        let domain = if id.starts_with("wx3:p") { "personal" } else { "work" };
        util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", Local::now().format("%Y-%m-%d"))),
            &[json!({"id": id, "domain": domain, "direction": "in", "timestamp": Local::now().to_rfc3339(), "content": content})]).unwrap();
    }

    #[test]
    fn propose_mode_auto_touches_proposes_capped_ops_and_advances_cursor_without_router_lock() {
        let root = dream_root();
        let r = root.path();
        // Triage holds router.lock the whole time: dreaming must neither need nor block on it.
        let _router = util::Lock::wait(&r.join("state/locks/router.lock"), 0.0).unwrap().unwrap();
        let mut calls = vec![];
        let res = run_with(r, &manual("work", false), &mut |d, _| { calls.push(d.to_string()); Ok(model_reply()) }).unwrap();
        assert_eq!((res["ok"].as_bool(), calls), (Some(true), vec!["work".to_string()]));
        assert!(file(r).contains("`src:wx3:in1` `src:wx3:new1` `seen:"), "touch applied: {}", file(r));
        let pending = list_all(r, Some("pending_approval"));
        assert_eq!(pending.len(), 1);
        let p = &pending[0];
        assert_eq!((p.created_by.as_str(), p.scope.as_str(), p.ops.len()), ("dream", "work", 3));
        let row = &dream::recent_runs(r, 1)[0];
        assert_eq!((row.touch_applied, row.proposal_id.as_deref(), row.cursor_advanced), (1, Some(p.id.as_str()), true));

        // A later run with only a Touch applies it and proposes nothing; the pending conflict still approves.
        today_msg(r, "wx3:new2", "李四今天还在处理后端接口");
        let touch2 = json!({"ops": [{"op": "touch", "id": "0a000002", "confidence": 0.9, "evidence": [{"src_id": "wx3:new2", "excerpt": "李四今天还在处理后端接口"}]}]}).to_string();
        run_with(r, &manual("work", false), &mut |_, _| Ok(touch2.clone())).unwrap();
        assert!(file(r).contains("`src:wx3:new2`"));
        let doc = evolution::read(r, &p.id).unwrap().unwrap();
        let conflict = doc.ops.iter().find(|o| o.payload["op"]["op"] == "conflict").unwrap();
        let (code, body) = evolution::approve_api(r, &json!({"id": doc.id, "confirm": true, "content_hash": doc.content_hash, "op_ids": [conflict.id]})).unwrap();
        assert_eq!((code, body["results"][0]["outcome"].as_str()), (200, Some("approved")), "{body}");
        assert!(file(r).contains("## 冲突待定"));
    }

    #[test]
    fn the_pools_dream_proposes_into_global_memory_and_never_sees_strict_lines() {
        let root = dream_root();
        let r = root.path();
        util::write_json(&r.join(crate::domain_guard::CONFIG_FILE), &json!({"extra_terms": {"work": ["蓝鲸"]}})).unwrap();
        let mem = memory::target_rel(r, "memory", "global").unwrap();
        util::atomic_write(&r.join(&mem), "# M\n\n## 人物\n\n- 老王是邻居 `mem:0b000001` `kind:person` `by:owner` `seen:2026-12-01`\n- **Work · 机密**：内部代号蓝鲸 `mem:0b000002` `kind:fact`\n".as_bytes()).unwrap();
        today_msg(r, "wx3:pnew", "老王下周搬去城东住，蓝鲸那边也知道");
        let ev = json!([{"src_id": "wx3:pnew", "excerpt": "老王下周搬去城东住"}]);
        let reply = json!({"ops": [
            {"op": "append", "kind": "person", "text": "老王下周搬去城东", "confidence": 0.9, "evidence": ev},
            {"op": "append", "kind": "pref", "text": "周末都去城东逛逛", "confidence": 0.9, "evidence": ev},
            {"op": "append", "kind": "fact", "text": "蓝鲸项目也知道老王搬家", "confidence": 0.9, "evidence": ev},
        ]}).to_string();
        let mut prompt = String::new();
        run_with(r, &manual("personal", false), &mut |_, p| { prompt = p.into(); Ok(reply.clone()) }).unwrap();
        assert!(prompt.contains("mem:0b000001") && prompt.contains("默认主池") && !prompt.contains("内部代号"), "{prompt}");
        let pending = list_all(r, Some("pending_approval"));
        assert_eq!(pending.len(), 1);
        let p = &pending[0];
        assert_eq!((p.created_by.as_str(), p.scope.as_str(), p.target.as_str(), p.ops.len()), ("dream", "global", "memory", 1));
        let row = &dream::recent_runs(r, 1)[0];
        let reasons: Vec<&str> = row.drops.iter().map(|d| d.reason.as_str()).collect();
        assert!(reasons.contains(&dream::validate::ORIGIN_MATRIX) && reasons.contains(&dream::validate::DOMAIN_GUARD), "{reasons:?}");
        assert!(row.domain == "personal" && dream::load_cursors(r).contains_key("personal"), "cursor and audit stay keyed by the pool");
        assert_eq!(evolution::approve_api(r, &json!({"id": p.id, "confirm": true, "content_hash": p.content_hash})).unwrap().0, 200);
        assert!(util::read_text(&r.join(&mem)).unwrap().contains("- 老王下周搬去城东 `mem:") && !r.join("memory/domains/personal.md").exists());
        // A strict domain's dream still writes only its own file.
        run_with(r, &manual("work", false), &mut |_, _| Ok(model_reply())).unwrap();
        assert!(list_all(r, Some("pending_approval")).iter().any(|p| p.scope == "work" && p.target == "domain_memory"));
    }

    #[test]
    fn merges_into_the_pending_dream_proposal_by_priority_and_skips_rejected_ops() {
        let root = dream_root();
        let r = root.path();
        run_with(r, &manual("work", false), &mut |_, _| Ok(model_reply())).unwrap();
        let first = list_all(r, Some("pending_approval"))[0].clone();
        // Owner rejects one append; a later run re-proposing it skips it, and a new Replace outranks the Appends.
        let rejected = first.ops.iter().find(|o| o.payload["op"]["kind"] == "person").unwrap().id.clone();
        evolution::reject_api(r, &json!({"id": first.id, "op_ids": [rejected]})).unwrap();
        today_msg(r, "wx3:new3", "张三下月转岗去做产品");
        let reply = json!({"ops": [
            {"op": "append", "kind": "person", "text": "王五负责测试", "confidence": 0.9, "evidence": [{"src_id": "wx3:new1", "excerpt": "王五下周起负责测试"}]},
            {"op": "replace", "id": "0a000001", "text": "张三下月转岗做产品", "reason": "转岗", "confidence": 0.9, "evidence": [{"src_id": "wx3:new3", "excerpt": "张三下月转岗去做产品"}]},
        ]}).to_string();
        run_with(r, &manual("work", false), &mut |_, _| Ok(reply.clone())).unwrap();
        let pending = list_all(r, Some("pending_approval"));
        assert_eq!(pending.len(), 1, "merged, not a second proposal");
        let merged = &pending[0];
        assert_eq!(merged.id, first.id);
        let kinds: Vec<String> = merged.ops.iter().map(|o| format!("{}:{}", o.payload["op"]["op"].as_str().unwrap(), o.status)).collect();
        assert_eq!(kinds, vec!["conflict:pending", "append:rejected", "append:pending", "replace:pending"], "decided ops stay and do not count toward the cap");
        let row = &dream::recent_runs(r, 1)[0];
        assert!(row.drops.iter().any(|d| d.reason == dream::validate::REJECTED_BEFORE), "{:?}", row.drops);
        assert_eq!(row.proposal_status.as_deref(), Some("merged"));

        // An auto-applied Touch on the same line does not make the pending Replace stale.
        today_msg(r, "wx3:new4", "张三这周仍在负责前端");
        let touch = json!({"ops": [{"op": "touch", "id": "0a000001", "confidence": 0.9, "evidence": [{"src_id": "wx3:new4", "excerpt": "张三这周仍在负责前端"}]}]}).to_string();
        run_with(r, &manual("work", false), &mut |_, _| Ok(touch.clone())).unwrap();
        assert!(file(r).contains("`src:wx3:new4`"));
        let doc = evolution::read(r, &first.id).unwrap().unwrap();
        let replace = doc.ops.iter().find(|o| o.payload["op"]["op"] == "replace").unwrap();
        let (code, body) = evolution::approve_api(r, &json!({"id": doc.id, "confirm": true, "content_hash": doc.content_hash, "op_ids": [replace.id]})).unwrap();
        assert_eq!((code, body["results"][0]["outcome"].as_str()), (200, Some("approved")), "{body}");
        assert!(file(r).contains("张三下月转岗做产品"));
    }

    #[test]
    fn ops_that_do_not_fit_an_unreviewed_proposal_keep_the_cursor() {
        let root = dream_root();
        let r = root.path();
        run_with(r, &manual("work", false), &mut |_, _| Ok(model_reply())).unwrap();
        let first = list_all(r, Some("pending_approval"))[0].clone();
        assert_eq!(first.ops.len(), 3, "the pending proposal is at the cap");
        let cursor = dream::load_cursors(r).remove("work").unwrap();
        // The owner has not reviewed; a new equal-priority Append cannot fit (older pending ops keep their place).
        today_msg(r, "wx3:new5", "赵六从下周开始负责运维值班");
        let reply = json!({"ops": [{"op": "append", "kind": "person", "text": "赵六负责运维值班", "confidence": 0.9, "evidence": [{"src_id": "wx3:new5", "excerpt": "赵六从下周开始负责运维值班"}]}]}).to_string();
        for _ in 0..2 {
            run_with(r, &manual("work", false), &mut |_, _| Ok(reply.clone())).unwrap();
            let row = &dream::recent_runs(r, 1)[0];
            assert_eq!((row.reason.as_str(), row.cursor_advanced, row.new_evidence), (DEFERRED_CAP, false, 1), "the deferred evidence is re-read next time");
            assert_eq!(dream::load_cursors(r)["work"], cursor);
            assert_eq!(evolution::read(r, &first.id).unwrap().unwrap().ops.len(), 3);
        }
        // A stuck review never widens the window past lookback_days_max.
        let cfg = memory::load_config(r).dreaming;
        let today = Local::now().date_naive();
        let stale = memory::dream::corpus::DomainCursor { through: "2020-01-01".into(), ..Default::default() };
        assert_eq!(memory::dream::corpus::since(Some(&stale), &cfg, today), today - chrono::Duration::days(i64::from(cfg.lookback_days_max)));
        // Once the owner decides an op, the deferred one fits and the cursor moves on.
        evolution::reject_api(r, &json!({"id": first.id, "op_ids": [first.ops[2].id]})).unwrap();
        run_with(r, &manual("work", false), &mut |_, _| Ok(reply.clone())).unwrap();
        let row = &dream::recent_runs(r, 1)[0];
        assert_eq!((row.reason.as_str(), row.cursor_advanced, row.proposal_status.as_deref()), ("", true, Some("merged")));
    }

    #[test]
    fn shadow_writes_audit_only_and_failures_keep_the_cursor() {
        let root = dream_root();
        let r = root.path();
        let before = file(r);
        let res = run_with(r, &manual("work", true), &mut |_, _| Ok(model_reply())).unwrap();
        assert_eq!(res["mode"], "shadow");
        assert_eq!(file(r), before, "no touch, no lazy ids");
        assert!(list_all(r, None).is_empty() && dream::load_cursors(r).is_empty());
        let row = &dream::recent_runs(r, 1)[0];
        assert_eq!((row.mode.as_str(), row.content.len(), row.touch.len(), row.touch_applied, row.cursor_advanced), ("shadow", 3, 1, 0, false));
        // Invalid JSON: nothing proposed, cursor unchanged; the next run sees the same evidence as new.
        run_with(r, &manual("work", false), &mut |_, _| Ok("今晚没有发现".into())).unwrap();
        assert!(dream::load_cursors(r).is_empty() && list_all(r, None).is_empty());
        assert_eq!(dream::recent_runs(r, 1)[0].reason, "invalid_json");
        // One failing domain does not stop the others.
        today_msg(r, "wx3:p9", "周六去看展");
        util::write_json(&r.join("config/memory.json"), &json!({"dreaming": {"domains": ["work", "personal"]}})).unwrap();
        let all = Request { trigger: "schedule", ..Default::default() };
        let res = run_with(r, &all, &mut |d, _| if d == "work" { Err("boom".into()) } else { Ok("{\"ops\": []}".into()) }).unwrap();
        let st: Vec<(String, String)> = res["domains"].as_array().unwrap().iter().map(|d| (s(&d["domain"]), s(&d["status"]))).collect();
        assert_eq!(st, vec![("work".into(), "failed".into()), ("personal".into(), "ok".into())]);
        assert!(dream::load_cursors(r).contains_key("personal") && !dream::load_cursors(r).contains_key("work"));
    }

    #[test]
    fn unsupported_provider_degrades_to_checkup_only_and_lock_and_api_validate() {
        assert_eq!(dream::UNSUPPORTED, oneshot::UNSUPPORTED);
        let root = dream_root();
        let r = root.path();
        // opencode has no sandboxed single shot (and Fast Brain fallback is off by default).
        util::write_json(&r.join("config/brain.json"), &json!({"provider": "opencode"})).unwrap();
        let mut llm = brain_llm(r.to_path_buf(), &json!({}));
        run_with(r, &manual("work", false), &mut llm).unwrap();
        let row = &dream::recent_runs(r, 1)[0];
        assert_eq!((row.status.as_str(), row.reason.as_str(), row.cursor_advanced), ("skipped", "unsupported_provider", false));
        let p = &list_all(r, Some("pending_approval"))[0];
        assert!(p.ops.iter().all(|o| o.payload["op"]["op"] == "archive"), "checkup archive only");
        assert!(matches!(serde_json::from_value::<ReviewOp>(p.ops[0].payload.clone()).unwrap().op, MemoryOp::Archive { .. }));

        let held = util::Lock::wait(&r.join(LOCK), 0.0).unwrap().unwrap();
        assert_eq!(run_with(r, &manual("work", false), &mut |_, _| unreachable!()).unwrap()["busy"], true);
        assert_eq!(run_api(r, &json!({"domain": "work"})).unwrap().0, 409);
        drop(held);
        assert_eq!(run_api(r, &json!({"domain": "mars"})).unwrap().0, 400);
        assert_eq!(run_api(r, &json!({"mode_override": "propose"})).unwrap().0, 400);
        util::write_json(&r.join("config/memory.json"), &json!({"dreaming": {"mode": "off"}})).unwrap();
        assert_eq!(run_api(r, &json!({})).unwrap().0, 400);
        assert_eq!(run_with(r, &Request { trigger: "schedule", ..Default::default() }, &mut |_, _| unreachable!()).unwrap()["skipped"], "off");
    }

    #[test]
    fn router_mode_records_last_run_and_dry_run_is_shadow() {
        let root = dream_root();
        let r = root.path();
        let opts = |dry_run| Options { mode: "memory-dream".into(), dry_run, ..Default::default() };
        let dry = super::super::run(r, &opts(true)).unwrap();
        assert_eq!((dry["ok"].as_bool(), dry["mode"].as_str()), (Some(true), Some("shadow")));
        assert!(!r.join("state/event_state.json").exists() && list_all(r, None).is_empty());
        let live = super::super::run(r, &opts(false)).unwrap();
        assert_eq!((live["ok"].as_bool(), live["trigger"].as_str()), (Some(true), Some("schedule")));
        assert!(util::read_json(&r.join("state/event_state.json"))[STATE_KEY].is_string(), "the supervisor reads last_memory_dream_at");
    }

    fn typed(r: &Path, sid: &str, texts: &[&str]) {
        let say = |(i, text): (usize, &&str)| json!({"role": "user", "text": text, "turn": i + 1, "via": "owner", "at": format!("2026-12-08T09:{i:02}:00+08:00")});
        crate::evidence::tests::runner_session(r, sid, "work", json!({}), &texts.iter().enumerate().map(say).collect::<Vec<_>>());
    }
    /// Three typed answers of each of two kinds over two `work` sessions.
    fn typed_sessions(r: &Path) {
        typed(r, "rs-agy-1", &["说人话，先告诉我结论", "改完告诉我影响哪里"]);
        typed(r, "rs-agy-2", &["先告诉我结论，再说细节", "这次的改动影响哪里？", "太长了，先告诉我结论", "还影响哪里？一起说"]);
    }
    fn habits_reply() -> String {
        let ev = |turns: [(&str, &str); 3]| turns.iter().map(|(id, x)| json!({"src_id": format!("sess:rs-agy-{id}"), "excerpt": x})).collect::<Vec<_>>();
        json!({"ops": [
            {"op": "append", "scope": "global", "text": "先用一两句人话说结论", "confidence": 0.9, "evidence": ev([("1:1", "说人话，先告诉我结论"), ("2:1", "先告诉我结论，再说细节"), ("2:3", "太长了，先告诉我结论")])},
            {"op": "append", "scope": "domain", "text": "每次改动后主动说明影响范围", "confidence": 0.9, "evidence": ev([("1:2", "改完告诉我影响哪里"), ("2:2", "这次的改动影响哪里？"), ("2:4", "还影响哪里？一起说")])},
        ]}).to_string()
    }
    /// Answers the fact prompt with `fact` and the habits prompt (recognized by its records block) with `habit`.
    fn passes(p: &str, fact: Result<String>, habit: Result<String>) -> Result<String> { if p.contains("<<<TURNS") { habit } else { fact } }

    #[test]
    fn a_habit_applies_in_its_workspace_at_once_and_everywhere_only_with_the_owner() {
        let root = dream_root();
        let r = root.path();
        typed_sessions(r);
        let night = |reply: String| { run_with(r, &manual("work", false), &mut |_, p| passes(p, Ok("{\"ops\": []}".into()), Ok(reply.clone()))).unwrap(); dream::recent_runs(r, 1).remove(0).habits.unwrap() };
        let row = night(habits_reply());
        assert_eq!((row.status.as_str(), row.turns, row.learned, row.cursor_advanced), ("ok", 6, 2, true), "{row:?}");
        let gets = |d: &str, t: &str| memory::session_agreements(r, d).contains(&format!("- {t}"));
        assert!(gets("work", "先用一两句人话说结论") && gets("work", "每次改动后主动说明影响范围") && memory::session_agreements(r, "personal").is_empty());
        assert!(!file(r).contains("结论"), "habits are not memory lines");

        // Only the habit that holds everywhere is asked, once.
        let asked = || list_all(r, None).into_iter().filter(|p| p.created_by == HABITS_CREATOR).collect::<Vec<_>>();
        let doc = asked().remove(0);
        assert_eq!((asked().len(), doc.scope.as_str(), doc.target.as_str(), doc.ops.len(), row.proposal_id.as_deref()), (1, "global", "memory", 1, Some(doc.id.as_str())));
        assert_eq!((known_habits(r, "work").pending.len(), known_habits(r, "personal").pending.len()), (0, 0), "waiting for one workspace's habit does not stop another from learning it");
        typed(r, "rs-agy-3", &["继续排查登录"]);
        let row = night(habits_reply());
        assert_eq!((row.learned, row.drops.iter().map(|d| d.reason.as_str()).collect::<Vec<_>>(), asked().len(), row.proposal_id), (0, vec![habits::NOTHING_NEW; 2], 1, None));
        assert_eq!(evolution::approve_api(r, &json!({"id": doc.id, "confirm": true, "content_hash": doc.content_hash})).unwrap().0, 200);
        assert!(gets("personal", "先用一两句人话说结论") && !gets("personal", "每次改动后"));
        assert_eq!(memory::session_agreements(r, "work").matches("说结论").count(), 1, "not twice where it was learned");
    }

    #[test]
    fn a_habit_turned_down_for_every_workspace_stays_in_its_own() {
        let root = dream_root();
        let r = root.path();
        typed_sessions(r);
        let night = || { run_with(r, &manual("work", false), &mut |_, p| passes(p, Ok("{\"ops\": []}".into()), Ok(habits_reply()))).unwrap(); };
        night();
        let id = list_all(r, None).into_iter().find(|p| p.created_by == HABITS_CREATOR).unwrap().id;
        evolution::reject_api(r, &json!({"id": id})).unwrap();
        night();
        assert_eq!(list_all(r, Some("pending_approval")).into_iter().filter(|p| p.created_by == HABITS_CREATOR).count(), 0);
        assert!(memory::session_agreements(r, "work").contains("说结论") && memory::session_agreements(r, "personal").is_empty() && known_habits(r, "personal").rejected.is_empty());
    }

    #[test]
    fn habits_and_facts_do_not_affect_each_other() {
        // The fact pass proposes and records exactly the same with and without typed sessions.
        let facts = |typed: bool, habit: Result<String>| {
            let root = dream_root();
            let r = root.path();
            if typed { typed_sessions(r); }
            let mut prompt = String::new();
            run_with(r, &manual("work", false), &mut |_, p| { if !p.contains("<<<TURNS") { prompt = p.into(); } passes(p, Ok(model_reply()), habit.clone()) }).unwrap();
            let row = dream::recent_runs(r, 1).remove(0);
            let ops: Vec<String> = list_all(r, None).into_iter().filter(|p| p.created_by == CREATOR).flat_map(|p| p.ops).map(|o| o.summary).collect();
            // Message times and the run's own time differ between the two roots.
            let prompt = prompt.lines().filter(|l| !l.starts_with("{\"")).collect::<Vec<_>>().join("\n");
            (row.habits.clone(), (prompt, ops, row.status, row.evidence, row.content, row.touch_applied, row.drops, row.cursor_advanced))
        };
        let (none, plain) = facts(false, Err("unused".into()));
        let (failed, with) = facts(true, Err("timeout".into()));
        assert!(none.is_none() && plain == with, "{plain:?}\n{with:?}");
        assert_eq!(failed.map(|h| (h.status, h.reason, h.cursor_advanced)), Some(("failed".into(), "llm_error".into(), false)));

        // A failing fact pass leaves the habits alone; shadow proposes nothing and keeps the cursor.
        let root = dream_root();
        let r = root.path();
        typed_sessions(r);
        let night = |shadow: bool| { run_with(r, &manual("work", shadow), &mut |_, p| passes(p, Err("boom".into()), Ok(habits_reply()))).unwrap(); dream::recent_runs(r, 1).remove(0) };
        let row = night(true);
        let h = row.habits.unwrap();
        assert_eq!((h.learned, h.proposal_id, h.cursor_advanced), (2, None, false));
        assert!(list_all(r, None).is_empty() && learned::of(r, "work").is_empty() && habits::load_cursors(r).is_empty());
        let row = night(false);
        assert_eq!((row.status.as_str(), row.cursor_advanced, row.habits.unwrap().cursor_advanced), ("failed", false, true));
        assert!(habits::load_cursors(r).contains_key("work") && !dream::load_cursors(r).contains_key("work"));
        let log = util::read_text(&r.join("state/memory/dream_runs.jsonl")).unwrap();
        assert!(!log.contains("结论") && !log.contains("影响"), "no text in the audit: {log}");
    }
}
