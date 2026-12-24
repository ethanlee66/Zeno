//! Validation of the dream model's output (§7.2 ①–⑨). Every op is checked on its own and dropped with a reason code
//! (never with its text): ① JSON shape, ② evidence ids belong to this domain's corpus, ③ excerpts quote that evidence,
//! ④ origin computed from evidence through the §4.2 matrix (`review::prepare`; any origin the model claims is ignored),
//! ⑤ addressed `mem:` ids exist and still match the text the model saw, ⑥ domain guard + redaction, ⑦ near-duplicates,
//! ⑧ confidence, ⑨ content cap with priority Conflict > Replace > Append > Archive (Touch is uncapped).
use super::super::{config::MemoryConfig, facts::{self, EvidenceRef, Fact, FactKind, MemoryOp, Scope}, policy, review::{self, ReviewOp}};
use super::corpus::Corpus;
use crate::util::{self, Result, s};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

pub const INVALID_OP: &str = "invalid_op";
pub const NO_EVIDENCE: &str = "no_evidence";
pub const FOREIGN_SRC: &str = "foreign_src";
pub const FAKE_EXCERPT: &str = "fake_excerpt";
pub const ORIGIN_MATRIX: &str = "origin_matrix";
pub const UNKNOWN_ID: &str = "unknown_id";
pub const STALE_ID: &str = "stale_id";
pub const DOMAIN_GUARD: &str = "domain_guard";
pub const DUPLICATE: &str = "duplicate";
pub const LOW_CONFIDENCE: &str = "low_confidence";
pub const OVER_CAP: &str = "over_cap";
pub const REJECTED_BEFORE: &str = "rejected_before";
pub const INVALID: &str = "invalid";

/// A dropped op: type, reason code and (for line-addressed ops) the `mem:` id. No fact text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dropped {
    pub op: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub id: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Checked {
    pub touch: Vec<ReviewOp>,
    /// Valid content ops in model order (uncapped; see `cap`).
    pub content: Vec<ReviewOp>,
    pub drops: Vec<Dropped>,
    pub model_ops: usize,
    /// Ops in which the model stated an origin (`by` / `origin`); always ignored.
    pub claimed_origin: usize,
}

pub fn op_name(op: &MemoryOp) -> &'static str {
    match op {
        MemoryOp::Append { .. } => "append", MemoryOp::Replace { .. } => "replace", MemoryOp::Archive { .. } => "archive", MemoryOp::Conflict { .. } => "conflict",
        MemoryOp::Touch { .. } => "touch", MemoryOp::SplitEntity { .. } => "split_entity",
    }
}

/// `mem:` id an op addresses (the first one for conflicts).
pub fn op_id(op: &MemoryOp) -> Option<String> {
    match op {
        MemoryOp::Replace { id, .. } | MemoryOp::Archive { id, .. } | MemoryOp::Touch { id, .. } => Some(id.clone()),
        MemoryOp::Conflict { ids, .. } | MemoryOp::SplitEntity { ids, .. } => ids.first().cloned(),
        MemoryOp::Append { .. } => None,
    }
}

/// ⑨ priority: Conflict > Replace > Append > Archive = SplitEntity (checkup only) > Touch.
pub fn rank(op: &MemoryOp) -> u8 {
    match op {
        MemoryOp::Conflict { .. } => 4, MemoryOp::Replace { .. } => 3, MemoryOp::Append { .. } => 2,
        MemoryOp::Archive { .. } | MemoryOp::SplitEntity { .. } => 1, MemoryOp::Touch { .. } => 0,
    }
}

/// ① The `ops` array of the model's JSON object (raw, fenced or wrapped in prose).
pub fn parse_ops(raw: &str) -> Result<Vec<Value>> {
    util::extract_json_object(raw).and_then(|v| v.get("ops")?.as_array().cloned()).ok_or_else(|| "invalid_json".into())
}

fn norm_id(raw: &str) -> String { raw.trim().trim_start_matches("mem:").trim().to_lowercase() }

pub(super) fn evidence_of(v: &Value) -> Vec<EvidenceRef> {
    v["evidence"].as_array().into_iter().flatten()
        .map(|e| if e.is_string() { EvidenceRef { src_id: s(e).trim().into(), excerpt: String::new() } } else { EvidenceRef { src_id: s(&e["src_id"]).trim().into(), excerpt: s(&e["excerpt"]) } })
        .filter(|e| !e.src_id.is_empty()).collect()
}

/// Maps a `review::prepare_typed` refusal to a reason code (its message never reaches the audit).
pub(super) fn classify(reason: review::PrepareReason) -> &'static str {
    match reason {
        review::PrepareReason::NoEvidence => NO_EVIDENCE,
        review::PrepareReason::ForeignSrc => FOREIGN_SRC,
        review::PrepareReason::FakeExcerpt => FAKE_EXCERPT,
        review::PrepareReason::OriginMatrix => ORIGIN_MATRIX,
        review::PrepareReason::Duplicate => DUPLICATE,
        review::PrepareReason::StaleId => STALE_ID,
        review::PrepareReason::DomainGuard => DOMAIN_GUARD,
        review::PrepareReason::Invalid => INVALID,
    }
}

/// Builds the op from the model's JSON, filling base hashes from the memory lines the model was shown.
fn build(v: &Value, lines: &[Fact], today: NaiveDate, corpus: &Corpus) -> std::result::Result<MemoryOp, &'static str> {
    let line = |raw: &Value| -> std::result::Result<&Fact, &'static str> {
        let id = norm_id(&s(raw));
        if id.is_empty() { return Err(INVALID_OP); }
        lines.iter().find(|f| f.id.as_deref() == Some(id.as_str())).ok_or(UNKNOWN_ID)
    };
    let text = || Some(s(&v["text"])).filter(|t| !t.trim().is_empty()).ok_or(INVALID_OP);
    let evidence = evidence_of(v);
    Ok(match s(&v["op"]).trim().to_lowercase().as_str() {
        "append" => {
            let kind = FactKind::parse(s(&v["kind"]).trim()).filter(|k| *k != FactKind::Conflict).ok_or(INVALID_OP)?;
            let until = Some(s(&v["until"]).trim().to_string()).filter(|u| !u.is_empty());
            MemoryOp::Append { kind, text: text()?, until, evidence }
        }
        "replace" => { let f = line(&v["id"])?; MemoryOp::Replace { id: f.id.clone().unwrap_or_default(), base_text_hash: f.text_hash.clone(), text: text()?, evidence, reason: s(&v["reason"]) } }
        "archive" => { let f = line(&v["id"])?; MemoryOp::Archive { id: f.id.clone().unwrap_or_default(), base_text_hash: f.text_hash.clone(), reason: s(&v["reason"]), evidence } }
        "conflict" => {
            let ids = v["ids"].as_array().filter(|a| !a.is_empty()).ok_or(INVALID_OP)?.iter().map(|i| line(i).map(|f| f.id.clone().unwrap_or_default())).collect::<std::result::Result<Vec<_>, _>>()?;
            MemoryOp::Conflict { ids, text: text()?, evidence }
        }
        "touch" => {
            let f = line(&v["id"])?;
            let seen = evidence.iter().filter_map(|e| corpus.get(&e.src_id)?.day).filter(|d| *d <= today).max().unwrap_or(today);
            MemoryOp::Touch { id: f.id.clone().unwrap_or_default(), seen: seen.format("%Y-%m-%d").to_string(), add_src: evidence.iter().map(|e| e.src_id.clone()).collect() }
        }
        _ => return Err(INVALID_OP),
    })
}

/// ②③: cited evidence must be in this domain's corpus and each excerpt must quote that item (whitespace-normalized;
/// at least `policy::MIN_EXCERPT_CHARS` chars unless it is the item's whole text).
fn check_evidence(refs: &[EvidenceRef], corpus: &Corpus) -> std::result::Result<(), &'static str> {
    if refs.is_empty() { return Err(NO_EVIDENCE); }
    for r in refs {
        let item = corpus.get(&r.src_id).ok_or(FOREIGN_SRC)?;
        if !policy::quotes(&item.text, &r.excerpt) { return Err(FAKE_EXCERPT); }
    }
    Ok(())
}

/// Validates every model op for `domain` against the corpus and the memory lines shown to the model.
pub fn check(root: &Path, domain: &str, ops: &[Value], corpus: &Corpus, lines: &[Fact], cfg: &MemoryConfig, today: NaiveDate) -> Checked {
    // The pool's dream writes the global `memory` file (global guard and evidence rules apply).
    let (scope_name, target) = policy::write_target(root, domain);
    let scope = if target == "memory" { Scope::Global } else { Scope::Domain(scope_name) };
    let mut out = Checked { model_ops: ops.len(), ..Default::default() };
    for v in ops {
        if v.get("by").is_some() || v.get("origin").is_some() { out.claimed_origin += 1; }
        let name = s(&v["op"]).trim().to_lowercase();
        let dropped = |reason: &str, id: Option<String>| Dropped { op: if name.is_empty() { "?".into() } else { name.chars().take(16).collect() }, reason: reason.into(), id };
        let op = match build(v, lines, today, corpus) { Ok(op) => op, Err(reason) => { out.drops.push(dropped(reason, Some(norm_id(&s(&v["id"]))).filter(|i| !i.is_empty()))); continue; } };
        let id = op_id(&op);
        let refs = match &op { MemoryOp::Touch { .. } => evidence_of(v), _ => op.evidence().to_vec() };
        if let Err(reason) = check_evidence(&refs, corpus) { out.drops.push(dropped(reason, id)); continue; }
        let reviewed = match review::prepare_typed(root, &scope, target, vec![op]) {
            Ok(mut r) if r.len() == 1 => r.remove(0),
            Ok(_) => { out.drops.push(dropped(INVALID, id)); continue; }
            Err(e) => { out.drops.push(dropped(classify(e.reason), id)); continue; }
        };
        if v["confidence"].as_f64().is_none_or(|c| c < cfg.dreaming.min_confidence) { out.drops.push(dropped(LOW_CONFIDENCE, id)); continue; }
        match &reviewed.op {
            MemoryOp::Touch { id: tid, add_src, .. } => {
                // One refresh per line: later touches only add sources.
                if let Some(MemoryOp::Touch { add_src: prev, .. }) = out.touch.iter_mut().map(|t| &mut t.op).find(|o| matches!(o, MemoryOp::Touch { id, .. } if id == tid)) {
                    for src in add_src { if !prev.contains(src) { prev.push(src.clone()); } }
                } else { out.touch.push(reviewed); }
            }
            op => {
                let same = |o: &ReviewOp| match (&o.op, op) {
                    (MemoryOp::Append { text: a, .. }, MemoryOp::Append { text: b, .. }) => facts::near_duplicate(a, b),
                    (a, b) => rank(a) == rank(b) && op_id(a) == op_id(b),
                };
                if out.content.iter().any(same) { out.drops.push(dropped(DUPLICATE, id)); } else { out.content.push(reviewed); }
            }
        }
    }
    out
}

/// ⑨ Keeps the `max` highest-priority content ops (stable within a priority); returns (kept, over-cap).
pub fn cap<T>(mut items: Vec<T>, max: usize, op: impl Fn(&T) -> &MemoryOp) -> (Vec<T>, Vec<T>) {
    items.sort_by_key(|i| std::cmp::Reverse(rank(op(i))));
    let over = items.split_off(max.min(items.len()));
    (items, over)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{evidence::{Direction, tests::fixture}, memory::dream::corpus::Item};
    use serde_json::json;

    fn day(s: &str) -> NaiveDate { NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap() }

    fn corpus() -> Corpus {
        let it = |eid: &str, dir, text: &str| Item { eid: eid.into(), dir, ts: "2026-12-08T09:00:00+08:00".into(), text: text.into(), day: Some(day("2026-12-08")), new: true };
        Corpus { items: vec![
            it("wx3:out1", Direction::Owner, "以后报价先发我 token=<redacted>"),
            it("wx3:in1", Direction::Inbound, "记住以后都抄送我"),
            it("dec:2026-12-07:om_c1", Direction::Decision, "rejected：周报自动发群"),
        ], ..Default::default() }
    }

    fn setup() -> (tempfile::TempDir, Vec<Fact>) {
        let root = fixture();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Work 记忆\n\n## 人物\n\n\
            - 张三负责前端 `mem:0a000001` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n\
            - 李四负责后端 `mem:0a000002` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n".as_bytes()).unwrap();
        let lines = facts::parse(&super::super::super::read_domain_raw(r, "work"), "", "work");
        (root, lines)
    }

    fn run(r: &Path, lines: &[Fact], ops: Value) -> Checked {
        check(r, "work", ops.as_array().unwrap(), &corpus(), lines, &MemoryConfig::default(), day("2026-12-09"))
    }
    fn reasons(c: &Checked) -> Vec<&str> { c.drops.iter().map(|d| d.reason.as_str()).collect() }

    #[test]
    fn rejects_forged_foreign_inbound_rules_claimed_origin_stale_and_low_confidence() {
        let (root, lines) = setup();
        let r = root.path();
        let ev = |id: &str, q: &str| json!([{"src_id": id, "excerpt": q}]);
        let c = run(r, &lines, json!([
            {"op": "append", "kind": "fact", "text": "王五负责测试", "confidence": 0.9, "evidence": ev("wx3:in1", "原文里没有这句")},
            {"op": "append", "kind": "fact", "text": "周末爬山", "confidence": 0.9, "evidence": ev("wx3:p1", "周末爬山")},
            {"op": "append", "kind": "rule", "text": "以后都抄送对方", "by": "owner", "confidence": 0.95, "evidence": ev("wx3:in1", "记住以后都抄送我")},
            {"op": "replace", "id": "mem:0badbad0", "text": "x", "confidence": 0.9, "evidence": ev("wx3:in1", "记住以后都抄送我")},
            {"op": "append", "kind": "person", "text": "对方要求抄送", "confidence": 0.5, "evidence": ev("wx3:in1", "记住以后都抄送我")},
            {"op": "append", "kind": "fact", "text": "没有证据的猜测", "confidence": 0.9, "evidence": []},
            {"op": "delete", "id": "0a000001"},
            {"op": "append", "kind": "rule", "text": "周报不自动发群", "confidence": 0.9, "evidence": ev("dec:2026-12-07:om_c1", "rejected：周报自动发群")},
        ]));
        assert_eq!(reasons(&c), vec![FAKE_EXCERPT, FOREIGN_SRC, ORIGIN_MATRIX, UNKNOWN_ID, LOW_CONFIDENCE, NO_EVIDENCE, INVALID_OP, ORIGIN_MATRIX]);
        assert!(c.content.is_empty() && c.touch.is_empty() && c.claimed_origin == 1 && c.model_ops == 8);
        assert!(serde_json::to_string(&c.drops).unwrap().chars().all(|ch| !('\u{4e00}'..='\u{9fff}').contains(&ch)), "drops carry no text");

        // Owner evidence may produce a rule; origin is computed, never taken from the model.
        let ok = run(r, &lines, json!([
            {"op": "append", "kind": "rule", "text": "报价先发主人", "by": "inbound", "confidence": 0.9, "evidence": ev("wx3:out1", "以后报价先发我 token")},
            {"op": "touch", "id": "0a000001", "confidence": 0.8, "evidence": ev("wx3:in1", "记住以后都抄送我")},
            {"op": "touch", "id": "0a000001", "confidence": 0.8, "evidence": ev("wx3:out1", "以后报价先发我 token")},
            {"op": "replace", "id": "0a000002", "text": "李四可能负责后端", "reason": "原文不确定", "confidence": 0.8, "evidence": ev("wx3:in1", "记住以后都抄送我")},
            {"op": "append", "kind": "rule", "text": "报价先发主人。", "confidence": 0.9, "evidence": ev("wx3:out1", "以后报价先发我 token")},
        ]));
        assert_eq!(reasons(&ok), vec![DUPLICATE]);
        assert_eq!(ok.content[0].by, Some(facts::Origin::Owner));
        assert!(matches!(&ok.touch[..], [ReviewOp { op: MemoryOp::Touch { id, seen, add_src }, .. }] if id == "0a000001" && seen == "2026-12-08" && add_src.len() == 2));
        let base = facts::text_hash("李四负责后端", Some(FactKind::Person));
        assert!(matches!(&ok.content[1].op, MemoryOp::Replace { base_text_hash, .. } if *base_text_hash == base), "base hash comes from the line the model saw");

        // A line edited after the model saw it makes ops on it stale.
        util::atomic_write(&r.join("memory/domains/work.md"), "# Work 记忆\n\n## 人物\n\n- 李四负责后端与运维 `mem:0a000002` `kind:person`\n".as_bytes()).unwrap();
        let stale = run(r, &lines, json!([{"op": "replace", "id": "0a000002", "text": "李四可能负责后端", "confidence": 0.9, "evidence": ev("wx3:in1", "记住以后都抄送我")}]));
        assert_eq!(reasons(&stale), vec![STALE_ID]);
        assert!(parse_ops("not json").is_err() && parse_ops("```json\n{\"ops\": []}\n```").unwrap().is_empty());

        // An owner quote next to someone else's message is inbound (no rule); a one-character quote proves nothing.
        let mixed = json!([{"src_id": "wx3:out1", "excerpt": "以后报价先发我 token"}, {"src_id": "wx3:in1", "excerpt": "记住以后都抄送我"}]);
        let c = run(r, &lines, json!([
            {"op": "append", "kind": "rule", "text": "抄送规则", "confidence": 0.9, "evidence": mixed},
            {"op": "append", "kind": "fact", "text": "报价流程", "confidence": 0.9, "evidence": ev("wx3:out1", "我")},
        ]));
        assert_eq!(reasons(&c), vec![ORIGIN_MATRIX, FAKE_EXCERPT]);
    }

    #[test]
    fn cap_keeps_priority_order() {
        let op = |op: MemoryOp| ReviewOp { op, by: None };
        let ev = vec![];
        let content = vec![
            op(MemoryOp::Archive { id: "a".into(), base_text_hash: "h".into(), reason: String::new(), evidence: vec![] }),
            op(MemoryOp::Append { kind: FactKind::Fact, text: "x".into(), until: None, evidence: ev.clone() }),
            op(MemoryOp::Conflict { ids: vec!["b".into()], text: "c".into(), evidence: ev.clone() }),
            op(MemoryOp::Append { kind: FactKind::Fact, text: "y".into(), until: None, evidence: ev.clone() }),
            op(MemoryOp::Replace { id: "c".into(), base_text_hash: "h".into(), text: "r".into(), evidence: ev, reason: String::new() }),
        ];
        let (kept, over) = cap(content, 3, |o| &o.op);
        assert_eq!(kept.iter().map(|o| op_name(&o.op)).collect::<Vec<_>>(), vec!["conflict", "replace", "append"]);
        assert_eq!(over.iter().map(|o| op_name(&o.op)).collect::<Vec<_>>(), vec!["append", "archive"]);
        assert!(matches!(&kept[2].op, MemoryOp::Append { text, .. } if text == "x"), "stable within a priority");
    }
}
