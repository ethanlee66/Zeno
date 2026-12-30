//! Nightly memory consolidation ("dreaming", §7): for one domain, collect its raw records since the cursor
//! (`corpus`), fold in the deterministic checkup's archive drafts, ask the injected model once with the domain's memory
//! and evidence, and validate every returned op (`validate`). The result is split into metadata-only `touch` ops
//! (auto-applied by the caller when `auto_touch`) and capped `content` ops (proposed by the caller). The model call
//! is injected so this module never depends on brain / evolution; the caller applies, submits, then commits the
//! cursor and the audit row. [`habits`] is the second pass over what the owner typed into task sessions. Audit rows hold counts, op types, ids and reason codes only — never fact or message text.
pub mod corpus;
pub mod habits;
pub mod validate;

use super::{checkup, config::MemoryConfig, facts::{self, Fact, MemoryOp}, files, review::ReviewOp};
use crate::{base::{i18n::Locale, prompts, util::{self, Result}}, data::todos::Todos};
use chrono::NaiveDate;
use corpus::{Corpus, DomainCursor};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, path::Path, time::Instant};
use validate::Dropped;

/// Error prefix the model callback returns when the brain cannot run a sandboxed single shot (mirrors the brain's
/// one-shot constant; asserted equal in the orchestrator's tests).
pub const UNSUPPORTED: &str = "unsupported_provider";
const CURSOR: &str = "state/memory/dream_cursor.json";
const RUNS: &str = "state/memory/dream_runs.jsonl";
/// Audit rows kept when the log is compacted.
const RUNS_KEEP: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode { Off, Shadow, Propose }

impl Mode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() { "off" => Some(Self::Off), "shadow" => Some(Self::Shadow), "propose" => Some(Self::Propose), _ => None }
    }
    pub fn as_str(self) -> &'static str { match self { Self::Off => "off", Self::Shadow => "shadow", Self::Propose => "propose" } }
}

/// Run outcome codes (`RunRecord.status`).
pub const STATUS_OK: &str = "ok";
pub const STATUS_SKIPPED: &str = "skipped";
pub const STATUS_FAILED: &str = "failed";

/// An op as recorded in the audit: type, addressed id, and whether it came from the model or the checkup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpRef {
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub id: Option<String>,
    pub source: String,
}

/// One audit row (`state/memory/dream_runs.jsonl`). No fact or message text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRecord {
    pub at: String,
    pub domain: String,
    pub mode: String,
    /// `schedule` / `manual`.
    pub trigger: String,
    /// `ok` / `skipped` / `failed`.
    pub status: String,
    /// Skip / failure / deferral code: `off`, `no_new_evidence`, `unsupported_provider`, `llm_error`, `invalid_json`,
    /// `submit_failed`, `deferred_cap` (new ops did not fit the unreviewed proposal; cursor kept) …
    #[serde(skip_serializing_if = "String::is_empty")] pub reason: String,
    pub since: String,
    pub evidence: usize,
    pub new_evidence: usize,
    pub history: usize,
    pub dropped_evidence: usize,
    pub corpus_chars: usize,
    pub model_ops: usize,
    pub claimed_origin_ignored: usize,
    pub touch: Vec<OpRef>,
    pub touch_applied: usize,
    /// Content ops proposed (in shadow mode: the ops that would have been proposed).
    pub content: Vec<OpRef>,
    pub checkup_archives: usize,
    pub drops: Vec<Dropped>,
    #[serde(skip_serializing_if = "Option::is_none")] pub proposal_id: Option<String>,
    /// `created` / `merged` / `unchanged`.
    #[serde(skip_serializing_if = "Option::is_none")] pub proposal_status: Option<String>,
    pub cursor_advanced: bool,
    pub duration_ms: u64,
    pub llm_ms: u64,
    /// The habits pass of the same night (absent when the domain has no owner-typed session turns).
    #[serde(skip_serializing_if = "Option::is_none")] pub habits: Option<habits::HabitsRecord>,
}

/// What one domain's run produced. The caller applies `touch`, proposes `content`, then calls `commit_cursor` and `append_run`.
#[derive(Clone, Debug, Default)]
pub struct DreamOutcome {
    pub touch: Vec<ReviewOp>,
    pub content: Vec<ReviewOp>,
    /// Cursor to store when the caller's application succeeded (`None`: leave the cursor where it is).
    pub cursor: Option<DomainCursor>,
    pub record: RunRecord,
}

fn ms(t: Instant) -> u64 { t.elapsed().as_millis() as u64 }
fn today() -> NaiveDate { chrono::Local::now().date_naive() }

fn op_ref(op: &MemoryOp, source: &str) -> OpRef { OpRef { op: validate::op_name(op).into(), id: validate::op_id(op), source: source.into() } }

pub fn load_cursors(root: &Path) -> BTreeMap<String, DomainCursor> { util::read_typed(&root.join(CURSOR)).ok().flatten().unwrap_or_default() }

fn save_cursor(root: &Path, domain: &str, cursor: &DomainCursor) -> Result<()> {
    let _lock = util::Lock::acquire(root, "memory-dream-cursor.lock")?;
    let mut all = load_cursors(root);
    all.insert(domain.into(), cursor.clone());
    util::write_typed(&root.join(CURSOR), &all)
}

/// Appends one audit row (the log is compacted when it grows past twice `RUNS_KEEP`).
pub fn append_run(root: &Path, record: &RunRecord) -> Result<()> {
    let path = root.join(RUNS);
    let _lock = util::Lock::acquire(root, "memory-dream-runs.lock")?;
    util::append_jsonl(&path, &[serde_json::to_value(record).map_err(|e| e.to_string())?])?;
    let rows = util::jsonl(&path);
    if rows.len() > RUNS_KEEP * 2 {
        let keep: Vec<String> = rows[rows.len() - RUNS_KEEP..].iter().map(|r| r.to_string()).collect();
        util::atomic_write(&path, format!("{}\n", keep.join("\n")).as_bytes())?;
    }
    Ok(())
}

/// Most recent audit rows, newest first.
pub fn recent_runs(root: &Path, limit: usize) -> Vec<RunRecord> {
    let mut rows: Vec<RunRecord> = util::jsonl(&root.join(RUNS)).into_iter().filter_map(|r| serde_json::from_value(r).ok()).collect();
    rows.reverse();
    rows.truncate(limit);
    rows
}

/// Stores the cursor when the outcome carries one and `advance`.
pub fn commit_cursor(root: &Path, domain: &str, outcome: &mut DreamOutcome, advance: bool) -> Result<()> {
    if advance && let Some(c) = &outcome.cursor {
        save_cursor(root, domain, c)?;
        outcome.record.cursor_advanced = true;
    }
    Ok(())
}

/// Memory lines shown to the model: the domain file, then its entity pages' lines (page key set); only lines with a
/// `mem:` id are addressable. The pool's memory is the global `memory` file (lines attributed to another domain are
/// never shown) with the global entity pages.
fn domain_lines(root: &Path, domain: &str) -> Vec<Fact> {
    if super::policy::pool_id(root).as_deref() == Some(domain) { return files::global_memory_lines(root); }
    let mut lines = facts::parse(&super::read_domain_raw(root, domain), "", domain);
    lines.extend(files::load_pages(root, domain));
    lines
}

/// Domain-file lines, then each entity page's lines under a `### 实体页「标题」` heading.
fn render_lines(loc: Locale, lines: &[Fact], today: NaiveDate) -> String {
    if lines.is_empty() { return prompts::text(loc, "dream.none").into(); }
    let mut out: Vec<String> = vec![];
    let mut page: Option<&str> = None;
    for f in lines {
        if f.page.is_some() && f.page.as_deref() != page {
            page = f.page.as_deref();
            out.push(prompts::tr(loc, "dream.page", &[("title", &f.section), ("page", page.unwrap_or(""))]));
        }
        out.push(render_line(loc, f, today));
    }
    out.join("\n")
}

fn render_line(loc: Locale, f: &Fact, today: NaiveDate) -> String {
    let mut meta = vec![];
    if let Some(o) = f.origin { meta.push(format!("by:{}", o.as_str())); }
    if let Some(sn) = &f.seen { meta.push(format!("seen:{sn}")); }
    if let Some(u) = &f.until { meta.push(format!("until:{u}{}", if f.expired(today) { prompts::text(loc, "dream.expired") } else { "" })); }
    let id = f.id.as_deref().map_or_else(|| prompts::text(loc, "dream.no_id").to_string(), |i| format!("mem:{i}"));
    let meta = if meta.is_empty() { String::new() } else { prompts::tr(loc, "dream.meta", &[("meta", &meta.join(prompts::text(loc, "dream.meta_sep")))]) };
    format!("- {id} [{}] {}{meta}", f.kind.unwrap_or(facts::FactKind::Fact).as_str(), f.text)
}

fn jsonl_block(items: &[corpus::Item]) -> String {
    items.iter().map(|i| json!({"eid": i.eid, "dir": i.dir, "ts": i.ts, "text": i.text}).to_string()).collect::<Vec<_>>().join("\n")
}

/// The single prompt: purpose, data-not-instructions, this domain's memory with ids, its evidence, rules and schema.
pub fn build_prompt(root: &Path, domain: &str, lines: &[Fact], corpus: &Corpus, today: NaiveDate) -> String {
    let label = Todos::new(root).registry().ok().and_then(|r| r.domains.iter().find(|d| d.id == domain).map(|d| d.label.clone())).unwrap_or_else(|| domain.into());
    let loc = crate::base::runtime::locale(root);
    let history = if corpus.history.is_empty() { String::new() } else { prompts::tr(loc, "dream.history", &[("items", &jsonl_block(&corpus.history))]) };
    let pooled = super::policy::pool_id(root).as_deref() == Some(domain);
    prompts::render("memory_dream_prompt", loc, &[
        ("label", &label), ("domain", domain), ("today", &today.to_string()),
        ("scope_note", if pooled { prompts::text(loc, "dream.pool_note") } else { "" }),
        ("purpose", prompts::get("memory_purpose", loc).trim()), ("data_rule", prompts::get("memory_data_not_instructions", loc).trim()),
        ("rules", prompts::get("memory_dream", loc).trim()), ("memory", &render_lines(loc, lines, today)),
        ("evidence", &jsonl_block(&corpus.items)), ("history", &history),
    ])
}

/// The checkup's archive drafts for `domain` (its split drafts stay with the weekly checkup).
fn checkup_archives(root: &Path, domain: &str, today: NaiveDate) -> Vec<ReviewOp> {
    checkup::run(root, today, false).map(|c| c.drafts.into_iter().filter(|d| d.scope == domain).flat_map(|d| d.ops)
        .filter(|o| matches!(o.op, MemoryOp::Archive { .. })).collect()).unwrap_or_default()
}

/// Runs consolidation for one canonical `domain` in `cfg.dreaming.mode`. `llm` gets the prompt and returns the model
/// text (an error starting with `UNSUPPORTED` degrades to checkup-only). Writes nothing except, in `propose` mode,
/// lazy `mem:` ids on the domain file (metadata only, so the model can address every line).
pub fn run_domain(root: &Path, domain: &str, cfg: &MemoryConfig, trigger: &str, llm: &mut dyn FnMut(&str) -> Result<String>) -> DreamOutcome {
    let started = Instant::now();
    let mode = Mode::parse(&cfg.dreaming.mode).unwrap_or(Mode::Propose);
    let mut out = DreamOutcome { record: RunRecord { at: util::iso_now(), domain: domain.into(), mode: mode.as_str().into(), trigger: trigger.into(), status: STATUS_OK.into(), ..Default::default() }, ..Default::default() };
    let finish = |mut out: DreamOutcome, status: &str, reason: &str| {
        (out.record.status, out.record.reason, out.record.duration_ms) = (status.into(), reason.into(), ms(started));
        out
    };
    if mode == Mode::Off { return finish(out, STATUS_SKIPPED, "off"); }
    let today = today();
    let cursor = load_cursors(root).remove(domain);
    let corpus = corpus::collect(root, domain, cursor.as_ref(), &cfg.dreaming, today);
    let r = &mut out.record;
    (r.since, r.evidence, r.new_evidence, r.history, r.dropped_evidence, r.corpus_chars) = (
        corpus.since.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(), corpus.items.len(), corpus.new_count(), corpus.history.len(), corpus.dropped, corpus.chars,
    );
    if corpus.new_count() == 0 { return finish(out, STATUS_SKIPPED, "no_new_evidence"); }
    let (scope, target) = super::policy::write_target(root, domain);
    if mode == Mode::Propose && let Ok(t) = files::resolve_target(root, target, &scope) { let _ = files::normalize_ids(root, &t); }
    let archives = checkup_archives(root, domain, today);
    out.record.checkup_archives = archives.len();
    let lines = domain_lines(root, domain);
    let llm_started = Instant::now();
    let reply = llm(&build_prompt(root, domain, &lines, &corpus, today));
    out.record.llm_ms = ms(llm_started);
    let checked = match reply {
        Err(e) if e.starts_with(UNSUPPORTED) => {
            // No sandboxed model: deterministic checkup only; the evidence stays unconsumed.
            set_content(&mut out, archives.into_iter().map(|a| (a, "checkup")).collect(), cfg.dreaming.max_ops_per_domain);
            return finish(out, STATUS_SKIPPED, UNSUPPORTED);
        }
        Err(_) => return finish(out, STATUS_FAILED, "llm_error"),
        Ok(text) => match validate::parse_ops(&text) {
            Err(_) => return finish(out, STATUS_FAILED, "invalid_json"),
            Ok(ops) => validate::check(root, domain, &ops, &corpus, &lines, cfg, today),
        },
    };
    out.record.model_ops = checked.model_ops;
    out.record.claimed_origin_ignored = checked.claimed_origin;
    out.record.drops = checked.drops;
    // Checkup archives join the model's ops unless the model already archives the same line.
    let mut tagged: Vec<(ReviewOp, &str)> = checked.content.into_iter().map(|o| (o, "model")).collect();
    for a in archives {
        if !tagged.iter().any(|(c, _)| matches!(c.op, MemoryOp::Archive { .. }) && validate::op_id(&c.op) == validate::op_id(&a.op)) { tagged.push((a, "checkup")); }
    }
    set_content(&mut out, tagged, cfg.dreaming.max_ops_per_domain);
    out.record.touch = checked.touch.iter().map(|o| op_ref(&o.op, "model")).collect();
    out.touch = checked.touch;
    out.cursor = Some(corpus.next_cursor(today));
    finish(out, STATUS_OK, "")
}

/// ⑨ Keeps the `max` highest-priority content ops (tagged `model` / `checkup`) and records kept and over-cap ops.
fn set_content(out: &mut DreamOutcome, tagged: Vec<(ReviewOp, &str)>, max: usize) {
    let (kept, over) = validate::cap(tagged, max, |(o, _)| &o.op);
    out.record.drops.extend(over.iter().map(|(o, _)| Dropped { op: validate::op_name(&o.op).into(), reason: validate::OVER_CAP.into(), id: validate::op_id(&o.op) }));
    out.record.content = kept.iter().map(|(o, src)| op_ref(&o.op, src)).collect();
    out.content = kept.into_iter().map(|(o, _)| o).collect();
}

/// `GET /api/memory/dreams?limit=`: recent audit rows (newest first) plus the cursor per domain.
pub fn dreams_api(root: &Path, limit: usize) -> super::Reply {
    let cursors: BTreeMap<String, serde_json::Value> = load_cursors(root).into_iter().map(|(d, c)| (d, json!({"through": c.through, "last_run_at": c.last_run_at}))).collect();
    let cfg = super::load_config(root).dreaming;
    (200, json!({"ok": true, "runs": recent_runs(root, limit.clamp(1, 200)), "cursors": cursors, "mode": cfg.mode, "time": cfg.time}))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{data::evidence::tests::fixture, knowledge::memory::facts::FactKind};
    use serde_json::Value;

    /// A domain file with two addressable lines, an expired one (checkup archive draft), and fresh work evidence.
    pub(crate) fn dream_root() -> tempfile::TempDir {
        let root = fixture();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Work 记忆\n\n## 人物\n\n\
            - 张三负责前端 `mem:0a000001` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n\
            - 李四负责后端 `mem:0a000002` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n\n## 项目\n\n\
            - 一期上线评审 `mem:0a000003` `kind:project` `by:owner` `seen:2026-11-01` `until:2026-11-30`\n".as_bytes()).unwrap();
        // Evidence must fall inside the first-run window (today - 2 days).
        let now = chrono::Local::now();
        util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", now.format("%Y-%m-%d"))), &[
            serde_json::json!({"id": "wx3:new1", "domain": "work", "direction": "in", "timestamp": now.to_rfc3339(), "content": "王五下周起负责测试，张三还在负责前端"}),
            serde_json::json!({"id": "wx3:own1", "domain": "work", "direction": "out", "timestamp": now.to_rfc3339(), "content": "以后周报都先发我过目"}),
        ]).unwrap();
        root
    }

    pub(crate) fn model_reply() -> String {
        serde_json::json!({"ops": [
            {"op": "append", "kind": "person", "text": "王五负责测试", "confidence": 0.9, "evidence": [{"src_id": "wx3:new1", "excerpt": "王五下周起负责测试"}]},
            {"op": "append", "kind": "rule", "text": "周报先发主人过目", "confidence": 0.85, "evidence": [{"src_id": "wx3:own1", "excerpt": "以后周报都先发我过目"}]},
            {"op": "touch", "id": "mem:0a000001", "confidence": 0.9, "evidence": [{"src_id": "wx3:new1", "excerpt": "张三还在负责前端"}]},
            {"op": "conflict", "ids": ["0a000002"], "text": "CONFLICT: 后端负责人待确认", "confidence": 0.75, "evidence": [{"src_id": "wx3:new1", "excerpt": "王五下周起负责测试"}]},
            {"op": "append", "kind": "fact", "text": "伪造引文", "confidence": 0.9, "evidence": [{"src_id": "wx3:new1", "excerpt": "根本没有这句话"}]},
        ]}).to_string()
    }

    fn cfg(mode: &str) -> MemoryConfig { MemoryConfig { dreaming: super::super::config::Dreaming { mode: mode.into(), ..Default::default() }, ..Default::default() } }

    #[test]
    fn run_domain_validates_caps_with_priority_and_folds_checkup_archives() {
        let root = dream_root();
        let r = root.path();
        let mut prompt = String::new();
        let out = run_domain(r, "work", &cfg("propose"), "manual", &mut |p| { prompt = p.into(); Ok(model_reply()) });
        assert_eq!((out.record.status.as_str(), out.record.model_ops, out.record.checkup_archives), (STATUS_OK, 5, 1));
        // Prompt: this domain's memory with ids + its evidence; never other domains' records.
        assert!(prompt.contains("mem:0a000001") && prompt.contains("wx3:new1") && prompt.contains("\"dir\":\"owner\""));
        assert!(!prompt.contains("wx3:p1") && !prompt.contains("周末爬山") && !prompt.contains("全局视角的话"));
        // Cap 3 in priority order: conflict > append(s); the checkup archive is over cap.
        let kinds: Vec<&str> = out.content.iter().map(|o| validate::op_name(&o.op)).collect();
        assert_eq!(kinds, vec!["conflict", "append", "append"]);
        assert!(out.content.iter().any(|o| matches!(&o.op, MemoryOp::Append { kind: FactKind::Rule, .. }) && o.by == Some(facts::Origin::Owner)));
        let reasons: Vec<(&str, &str)> = out.record.drops.iter().map(|d| (d.op.as_str(), d.reason.as_str())).collect();
        assert_eq!(reasons, vec![("append", validate::FAKE_EXCERPT), ("archive", validate::OVER_CAP)]);
        assert_eq!(out.touch.len(), 1);
        assert!(out.cursor.is_some() && !out.record.cursor_advanced);
        let row = serde_json::to_string(&out.record).unwrap();
        for text in ["王五", "张三", "周报", "后端", "伪造", "评审"] { assert!(!row.contains(text), "{text} leaked into audit"); }
    }

    #[test]
    fn failures_and_degrades_leave_the_cursor_alone() {
        let root = dream_root();
        let r = root.path();
        let bad = run_domain(r, "work", &cfg("propose"), "schedule", &mut |_| Ok("抱歉，我无法完成".into()));
        assert_eq!((bad.record.status.as_str(), bad.record.reason.as_str(), bad.cursor.is_none(), bad.content.is_empty()), (STATUS_FAILED, "invalid_json", true, true));
        let err = run_domain(r, "work", &cfg("propose"), "schedule", &mut |_| Err("timeout".into()));
        assert_eq!((err.record.reason.as_str(), err.cursor.is_none()), ("llm_error", true));
        let unsupported = run_domain(r, "work", &cfg("propose"), "schedule", &mut |_| Err(format!("{UNSUPPORTED}: local_cli / claude")));
        assert_eq!((unsupported.record.status.as_str(), unsupported.record.reason.as_str()), (STATUS_SKIPPED, UNSUPPORTED));
        assert!(unsupported.cursor.is_none() && unsupported.touch.is_empty());
        assert_eq!(unsupported.content.iter().map(|o| validate::op_name(&o.op)).collect::<Vec<_>>(), vec!["archive"], "checkup only");
        let mut called = false;
        let off = run_domain(r, "work", &cfg("off"), "schedule", &mut |_| { called = true; Ok(String::new()) });
        assert_eq!((off.record.reason.as_str(), called), ("off", false));
        // No new evidence since the cursor → skipped without calling the model.
        let mut ok = run_domain(r, "work", &cfg("propose"), "schedule", &mut |_| Ok("{\"ops\": []}".into()));
        commit_cursor(r, "work", &mut ok, true).unwrap();
        append_run(r, &ok.record).unwrap();
        assert!(ok.record.cursor_advanced);
        let again = run_domain(r, "work", &cfg("propose"), "schedule", &mut |_| { called = true; Ok(String::new()) });
        assert_eq!((again.record.reason.as_str(), called), ("no_new_evidence", false));
        let rows = recent_runs(r, 10);
        assert_eq!(rows.len(), 1);
        let (code, body): (u16, Value) = dreams_api(r, 5);
        assert_eq!((code, body["runs"].as_array().map(Vec::len), body["mode"].as_str()), (200, Some(1), Some("propose")));
        assert!(body["cursors"]["work"]["through"].is_string());
    }

    #[test]
    fn entity_page_lines_are_shown_to_the_model_and_addressable() {
        let root = dream_root();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work/people/wang-wu.md"), "# 王五\n\n- 王五负责测试 `mem:0a000009` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n- 王五没有 ID 的一行\n".as_bytes()).unwrap();
        let mut prompt = String::new();
        let reply = serde_json::json!({"ops": [
            {"op": "touch", "id": "mem:0a000009", "confidence": 0.9, "evidence": [{"src_id": "wx3:new1", "excerpt": "王五下周起负责测试"}]},
            {"op": "replace", "id": "0a000009", "text": "王五下周起负责测试", "confidence": 0.9, "evidence": [{"src_id": "wx3:new1", "excerpt": "王五下周起负责测试"}]},
        ]}).to_string();
        let out = run_domain(r, "work", &cfg("propose"), "manual", &mut |p| { prompt = p.into(); Ok(reply.clone()) });
        assert!(prompt.contains("### 实体页「王五」（people/wang-wu）\n- mem:0a000009 [person] 王五负责测试"), "{prompt}");
        assert!(!prompt.contains("无 ID，不可引用"), "lazy ids reach page lines before the prompt is built");
        assert!(prompt.find("mem:0a000001").unwrap() < prompt.find("实体页「王五」").unwrap(), "domain file first, pages after");
        assert!(matches!(&out.touch[..], [ReviewOp { op: MemoryOp::Touch { id, .. }, .. }] if id == "0a000009"), "{:?}", out.record.drops);
        assert!(out.content.iter().any(|o| matches!(&o.op, MemoryOp::Replace { id, .. } if id == "0a000009")), "{:?}", out.record.drops);
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::{base::prompts::assert_zh_snapshot as snap, data::evidence::Direction};
        let root = dream_root();
        let r = root.path();
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let it = |eid: &str, dir, text: &str| corpus::Item { eid: eid.into(), dir, ts: "2026-12-08T09:00:00+08:00".into(), text: text.into(), day: Some(today), new: true };
        let corpus = Corpus { items: vec![it("wx3:in1", Direction::Inbound, "王五负责测试")], history: vec![it("dec:1", Direction::Decision, "rejected：周报自动发群")], ..Default::default() };
        snap("dream", &build_prompt(r, "work", &domain_lines(r, "work"), &corpus, today), Some(r));
        snap("dream_empty", &build_prompt(r, "work", &[], &Corpus::default(), today), Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::{base::prompts::{assert_en as en, en_root}, data::evidence::Direction};
        let tmp = en_root();
        let r = tmp.path();
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let it = |eid: &str, dir, text: &str| corpus::Item { eid: eid.into(), dir, ts: "2026-12-08T09:00:00+08:00".into(), text: text.into(), day: Some(today), new: true };
        let corpus = Corpus { items: vec![it("wx3:in1", Direction::Inbound, "Carol now owns QA")], history: vec![it("dec:1", Direction::Decision, "rejected: auto weekly report")], ..Default::default() };
        let p = build_prompt(r, "work", &domain_lines(r, "work"), &corpus, today);
        en("dream", &p);
        assert!(p.contains("<<<EVIDENCE\n") && p.contains("<<<DECISIONS\n") && p.contains("{\"ops\": []}") && p.contains("\"op\": \"conflict\""), "{p}");
        en("dream_empty", &build_prompt(r, "work", &[], &Corpus::default(), today));
    }
}
