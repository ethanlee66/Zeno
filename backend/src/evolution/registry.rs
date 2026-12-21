//! Evolution proposal registry (`state/evolution/<id>.json`): persistence, content hashing, per-op ids and statuses,
//! the stored-proposal cap and pending dedupe / merge. Payload-agnostic: ops are opaque JSON with a one-line summary;
//! it never interprets them and sends no notifications (`evolution/mod.rs` does).
use crate::util::{self, Lock, Result, s};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}, sync::atomic::{AtomicU64, Ordering}};

pub const KIND_MEMORY_UPDATE: &str = "memory_update";
pub const KIND_SKILL_EVOLUTION: &str = "skill_evolution";
pub const KIND_NOTE_EDIT: &str = "note_edit";
pub const STATUS_PENDING: &str = "pending_approval";
pub const STATUS_APPROVED: &str = "approved";
pub const STATUS_REJECTED: &str = "rejected";
pub const STATUS_PARTIAL: &str = "partially_approved";
pub const OP_PENDING: &str = "pending";
pub const OP_APPROVED: &str = "approved";
pub const OP_REJECTED: &str = "rejected";
pub const OP_STALE: &str = "stale";
pub(super) const MAX_EVOLUTION_PROPOSALS: usize = 120;
static EVO_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvolutionProposal {
    pub id: String,
    pub kind: String,
    pub scope: String,
    pub title: String,
    pub reason: String,
    pub target: String,
    pub section_or_skill: String,
    #[serde(default = "util::default_true")] pub local_only: bool,
    /// Skill body, legacy memory line, or (when `ops` is set) the op summaries one per line.
    pub content: String,
    #[serde(default)] pub evidence_ids: Vec<String>,
    /// `pending_approval` while any op is pending; then `approved` / `rejected` / `partially_approved`.
    pub status: String,
    pub content_hash: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub applied_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub applied_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub ops: Vec<ProposalOp>,
}

/// One independently approvable change. `id` is a hash of `payload`; `status` is pending / approved / rejected / stale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProposalOp {
    pub id: String,
    pub status: String,
    #[serde(default)] pub summary: String,
    pub payload: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub note: String,
}

impl ProposalOp {
    pub fn new(payload: Value, summary: String) -> Self { Self { id: op_id(&payload), status: OP_PENDING.into(), summary, payload, note: String::new() } }
}

pub fn op_id(payload: &Value) -> String { util::sha256(payload.to_string(), 12) }

/// A proposal to submit (ids, statuses and timestamps are assigned here).
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub kind: String, pub scope: String, pub target: String, pub section_or_skill: String, pub title: String,
    pub content: String, pub reason: String, pub evidence_ids: Vec<String>, pub created_by: String, pub ops: Vec<ProposalOp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submitted { Created, Duplicate, Merged }

/// Merge policy for op-based drafts: the merged proposal holds at most `cap` pending ops (decided ops do not count and
/// are never dropped); over the cap, pending ops with the lowest `rank` are dropped, and at equal rank the newest go
/// first, so ops already waiting for the owner keep their place over a later run's equal-priority ops.
#[derive(Clone, Copy, Debug)]
pub struct Merge { pub cap: usize, pub rank: fn(&Value) -> u8 }

impl Merge {
    /// Equal ranks: existing ops win, extra new ops are dropped.
    pub fn plain(cap: usize) -> Self { Self { cap, rank: |_| 0 } }
}

pub(super) fn dir(root: &Path) -> PathBuf { root.join("state/evolution") }
fn proposal_path(root: &Path, id: &str) -> PathBuf { dir(root).join(format!("{id}.json")) }
pub(super) fn has_frontmatter(content: &str) -> bool { content.trim().starts_with("---\n") }

pub fn valid_id(id: &str) -> bool {
    let t = id.trim();
    (4..=64).contains(&t.len()) && util::valid_store_id(t)
}

pub(super) fn sanitize_title(raw: &str) -> String {
    let flat: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    flat.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
}

/// Hash the owner confirms when approving. With ops it covers every op payload (not statuses / summaries); legacy
/// proposals keep the content-based hash. Skill bodies without frontmatter also bind the title (it becomes frontmatter).
fn compute_hash(d: &EvolutionProposal) -> String {
    let mut m = json!({"kind": d.kind, "scope": d.scope, "target": d.target, "section_or_skill": d.section_or_skill});
    if d.ops.is_empty() { m["content"] = json!(d.content.trim()); } else { m["ops"] = json!(d.ops.iter().map(|o| &o.payload).collect::<Vec<_>>()); }
    if d.kind == KIND_SKILL_EVOLUTION && !has_frontmatter(&d.content) { m["title"] = json!(sanitize_title(&d.title)); }
    util::sha256(m.to_string(), 24)
}

/// Stored hash and op ids still match the payload (the file was not edited after it was proposed).
pub fn intact(d: &EvolutionProposal) -> bool { compute_hash(d) == d.content_hash && d.ops.iter().all(|o| o.id == op_id(&o.payload)) }

#[cfg(test)]
pub(super) fn rehash(d: &mut EvolutionProposal) { d.content_hash = compute_hash(d); }

fn refresh_derived(d: &mut EvolutionProposal) {
    if !d.ops.is_empty() { d.content = d.ops.iter().map(|o| o.summary.as_str()).collect::<Vec<_>>().join("\n"); }
    d.content_hash = compute_hash(d);
}

pub fn read(root: &Path, id: &str) -> Result<Option<EvolutionProposal>> {
    if !valid_id(id) { return Ok(None); }
    let p = proposal_path(root, id);
    if !p.is_file() || fs::metadata(&p).map_or(true, |m| m.len() == 0) { return Ok(None); }
    util::read_typed(&p)
}

/// Writes one proposal, then prunes the oldest settled ones beyond the cap (pending proposals are never pruned).
pub fn save(root: &Path, doc: &EvolutionProposal) -> Result<()> {
    util::write_typed(&proposal_path(root, &doc.id), doc)?;
    let Ok(entries) = fs::read_dir(dir(root)) else { return Ok(()); };
    let all: Vec<_> = entries.flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json") && p.is_file())
        .map(|p| { let d = util::read_json(&p); (s(&d["updated_at"]), d["status"] == STATUS_PENDING || !d.is_object(), p) })
        .collect();
    if all.len() > MAX_EVOLUTION_PROPOSALS {
        let drop_n = all.len() - MAX_EVOLUTION_PROPOSALS;
        let mut settled: Vec<_> = all.into_iter().filter(|(_, pending, _)| !pending).collect();
        settled.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, _, p) in settled.into_iter().take(drop_n) { let _ = fs::remove_file(p); }
    }
    Ok(())
}

pub fn list_all(root: &Path, status_filter: Option<&str>) -> Vec<EvolutionProposal> {
    let mut out: Vec<EvolutionProposal> = util::load_json_dir::<EvolutionProposal>(&dir(root))
        .into_iter()
        .filter(|d| valid_id(&d.id) && status_filter.is_none_or(|st| st.is_empty() || d.status == st))
        .collect();
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

/// Stores a new pending proposal. An identical pending proposal (same hash) is returned instead. With `merge`, an
/// op-based draft is merged into the pending proposal of the same kind / scope / target / creator: unseen ops are
/// appended and the pending ops are cut back to the cap by `Merge::rank` (see `Merge`). Also returns the ids of the
/// draft's unseen ops that did not make it in (the caller must not treat their evidence as consumed).
pub fn submit(root: &Path, draft: Draft, merge: Option<Merge>) -> Result<(EvolutionProposal, Submitted, Vec<String>)> {
    let now = util::iso_now();
    let mut doc = EvolutionProposal {
        id: String::new(), kind: draft.kind, scope: draft.scope, title: draft.title, reason: draft.reason.trim().chars().take(280).collect(),
        target: draft.target, section_or_skill: draft.section_or_skill, local_only: true, content: draft.content, evidence_ids: draft.evidence_ids,
        status: STATUS_PENDING.into(), content_hash: String::new(), created_by: draft.created_by, created_at: now.clone(), updated_at: now.clone(),
        applied_path: None, applied_at: None, ops: draft.ops,
    };
    refresh_derived(&mut doc);
    let _lock = Lock::acquire(root, "evolution-create.lock")?;
    let pending = list_all(root, Some(STATUS_PENDING));
    if let Some(ex) = pending.iter().find(|p| p.content_hash == doc.content_hash) { return Ok((ex.clone(), Submitted::Duplicate, vec![])); }
    let same_source = |p: &EvolutionProposal| (&p.kind, &p.scope, &p.target, &p.created_by) == (&doc.kind, &doc.scope, &doc.target, &doc.created_by) && !p.ops.is_empty();
    if let Some(merge) = merge.filter(|_| !doc.ops.is_empty())
        && let Some(found) = pending.iter().find(|p| same_source(p))
        && let Some((_plock, mut ex)) = load_locked(root, &found.id)?
        && ex.status == STATUS_PENDING
    {
        let before: Vec<String> = ex.ops.iter().map(|o| o.id.clone()).collect();
        let fresh: Vec<ProposalOp> = doc.ops.into_iter().filter(|o| !before.contains(&o.id)).collect();
        let fresh_ids: Vec<String> = fresh.iter().map(|o| o.id.clone()).collect();
        ex.ops.extend(fresh);
        while ex.ops.iter().filter(|o| o.status == OP_PENDING).count() > merge.cap {
            let victim = ex.ops.iter().enumerate().filter(|(_, o)| o.status == OP_PENDING)
                .min_by_key(|(i, o)| ((merge.rank)(&o.payload), std::cmp::Reverse(*i))).map(|(i, _)| i);
            match victim { Some(i) => { ex.ops.remove(i); } None => break }
        }
        let deferred: Vec<String> = fresh_ids.into_iter().filter(|id| !ex.ops.iter().any(|o| o.id == *id)).collect();
        if ex.ops.iter().map(|o| &o.id).eq(before.iter()) { return Ok((ex, Submitted::Duplicate, deferred)); }
        for id in doc.evidence_ids { if !ex.evidence_ids.contains(&id) { ex.evidence_ids.push(id); } }
        ex.updated_at = now;
        refresh_derived(&mut ex);
        save(root, &ex)?;
        return Ok((ex, Submitted::Merged, deferred));
    }
    doc.id = format!("evo_{}", util::sha256(format!("{}|{now}|{}", doc.content_hash, EVO_SEQ.fetch_add(1, Ordering::Relaxed)), 12));
    save(root, &doc)?;
    Ok((doc, Submitted::Created, vec![]))
}

/// Overall status from op statuses: pending while any op is pending, else approved / rejected / partially_approved.
pub fn settle(d: &mut EvolutionProposal) {
    if d.ops.is_empty() || d.ops.iter().any(|o| o.status == OP_PENDING) { return; }
    let approved = d.ops.iter().filter(|o| o.status == OP_APPROVED).count();
    d.status = match approved { 0 => STATUS_REJECTED, n if n == d.ops.len() => STATUS_APPROVED, _ => STATUS_PARTIAL }.into();
}

/// Per-proposal lock + current document; `None` when the proposal does not exist.
pub fn load_locked(root: &Path, id: &str) -> Result<Option<(Lock, EvolutionProposal)>> {
    let lock = Lock::acquire(root, &format!("evolution-{id}.lock"))?;
    Ok(read(root, id)?.map(|d| (lock, d)))
}

/// Pending memory proposals whose `scope` names the default pool (`is_pool`) with target `domain_memory` — drafted
/// before the pool's memory became the global layer — as ids; with `apply` each becomes a global `memory` proposal
/// (hash refreshed; the original is backed up to `state/backups/evolution-<id>-*.json` first). Only intact proposals:
/// one whose file no longer matches its hash stays as it is (approval refuses it), never re-signed here. Part of the
/// pool memory migration.
pub fn retarget_pool_memory(root: &Path, is_pool: &dyn Fn(&str) -> bool, apply: bool) -> Result<Vec<String>> {
    let mut out = vec![];
    for p in list_all(root, Some(STATUS_PENDING)) {
        if p.kind != KIND_MEMORY_UPDATE || p.target != "domain_memory" || !is_pool(&p.scope) || !intact(&p) { continue; }
        out.push(p.id.clone());
        if !apply { continue; }
        let Some((_lock, mut d)) = load_locked(root, &p.id)? else { continue };
        if d.status != STATUS_PENDING || d.target != "domain_memory" || !intact(&d) { continue; }
        util::backup(root, &format!("evolution-{}", d.id), &serde_json::to_vec_pretty(&d).map_err(|e| e.to_string())?)?;
        (d.scope, d.target) = ("global".into(), "memory".into());
        refresh_derived(&mut d);
        save(root, &d)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(text: &str) -> ProposalOp { ProposalOp::new(json!({"text": text}), format!("- {text}")) }
    fn draft(ops: Vec<ProposalOp>) -> Draft {
        Draft { kind: KIND_MEMORY_UPDATE.into(), scope: "work".into(), target: "domain_memory".into(), created_by: "dream".into(), ops, ..Default::default() }
    }

    #[test]
    fn pending_merge_dedupe_cap_and_settle() {
        let root = util::test_root();
        let r = root.path();
        let m3 = Some(Merge::plain(3));
        let (a, how, _) = submit(r, draft(vec![op("a")]), m3).unwrap();
        assert_eq!((how, a.content.as_str(), a.status.as_str()), (Submitted::Created, "- a", STATUS_PENDING));
        assert!(intact(&a));
        assert_eq!(submit(r, draft(vec![op("a")]), m3).unwrap().1, Submitted::Duplicate);
        let (m, how, _) = submit(r, draft(vec![op("a"), op("b"), op("c"), op("d")]), m3).unwrap();
        assert_eq!((how, m.id.as_str()), (Submitted::Merged, a.id.as_str()));
        assert_eq!(m.ops.iter().map(|o| o.summary.as_str()).collect::<Vec<_>>(), vec!["- a", "- b", "- c"], "cap keeps existing ops first");
        assert!(intact(&m) && m.content_hash != a.content_hash && m.content == "- a\n- b\n- c");
        assert_eq!(submit(r, draft(vec![op("e")]), m3).unwrap().1, Submitted::Duplicate, "full proposal takes no more ops");
        // Without merge, or for another scope / creator, a new proposal is created.
        assert_eq!(submit(r, draft(vec![op("e")]), None).unwrap().1, Submitted::Created);
        assert_eq!(submit(r, Draft { created_by: "chat".into(), ..draft(vec![op("f")]) }, m3).unwrap().1, Submitted::Created);
        assert_eq!(list_all(r, Some(STATUS_PENDING)).len(), 3);

        let mut d = read(r, &a.id).unwrap().unwrap();
        d.ops[0].status = OP_APPROVED.into();
        settle(&mut d);
        assert_eq!(d.status, STATUS_PENDING);
        (d.ops[1].status, d.ops[2].status) = (OP_STALE.into(), OP_REJECTED.into());
        settle(&mut d);
        assert_eq!(d.status, STATUS_PARTIAL);
        d.ops[0].status = OP_REJECTED.into();
        settle(&mut d);
        assert_eq!(d.status, STATUS_REJECTED);
        d.ops[1].payload = json!({"text": "tampered"});
        assert!(!intact(&d));
    }

    #[test]
    fn ranked_merge_evicts_lowest_priority_pending_ops() {
        let root = util::test_root();
        let r = root.path();
        let ranked = Some(Merge { cap: 3, rank: |v| v["rank"].as_u64().unwrap_or(0) as u8 });
        let rop = |t: &str, rank: u8| ProposalOp::new(json!({"text": t, "rank": rank}), format!("- {t}"));
        let (p, _, _) = submit(r, draft(vec![rop("low1", 1), rop("mid", 2), rop("low2", 1)]), ranked).unwrap();
        let mut decided = read(r, &p.id).unwrap().unwrap();
        decided.ops[0].status = OP_APPROVED.into();
        save(r, &decided).unwrap();
        let (m, how, deferred) = submit(r, draft(vec![rop("high", 4), rop("low3", 1)]), ranked).unwrap();
        assert_eq!((how, deferred.len()), (Submitted::Merged, 1));
        // The cap counts pending ops only (the approved one is free); at equal rank the older pending op stays.
        assert_eq!(m.ops.iter().map(|o| o.summary.as_str()).collect::<Vec<_>>(), vec!["- low1", "- mid", "- low2", "- high"], "decided ops stay; lowest / newest pending go first");
        assert!(intact(&m));
        let (_, how, deferred) = submit(r, draft(vec![rop("low4", 1)]), ranked).unwrap();
        assert_eq!((how, deferred), (Submitted::Duplicate, vec![rop("low4", 1).id]), "a new op outranked by everything is dropped and reported");
        let (_, _, deferred) = submit(r, draft(vec![rop("mid", 2)]), ranked).unwrap();
        assert!(deferred.is_empty(), "an op already waiting is not a deferred one");
    }
}
