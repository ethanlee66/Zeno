//! Deterministic memory checkup (§4.1 W4, no LLM): per scope (global files + each registered domain file and its entity
//! pages) it reports expired, near-duplicate, source-less, stale and stale-conflict lines, over-budget domain files and
//! pages, unknown domain ids, lines still missing `mem:` ids, broken `[[page]]` links, orphan pages and duplicate
//! slugs. Lines without ids are first given one (metadata-only write, §3.3). Expired and duplicate domain lines become
//! `Archive` op drafts and an over-budget domain file `SplitEntity` drafts (人物 / 项目 lines grouped by name);
//! submitting them is the caller's job (memory never imports evolution). Reports carry ids, page keys and counts only,
//! never fact text.
use super::{config::{self, MemoryConfig}, facts::{self, Entity, Fact, FactKind, MemoryOp, Origin}, files::{self, Bundle}, review::{self, ReviewOp}};
use crate::{todos::Todos, util::{self, Result}};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const REPORT: &str = "state/memory/checkup.json";
pub const EXPIRED: &str = "expired";
pub const DUPLICATE: &str = "duplicate";
pub const MISSING_SOURCE: &str = "missing_source";
pub const OVER_BUDGET: &str = "over_budget";
pub const UNKNOWN_DOMAIN: &str = "unknown_domain";
pub const STALE_CONFLICT: &str = "stale_conflict";
pub const STALE: &str = "stale";
pub const MISSING_ID: &str = "missing_id";
pub const BROKEN_LINK: &str = "broken_link";
pub const ORPHAN_PAGE: &str = "orphan_page";
pub const PAGE_OVER_BUDGET: &str = "page_over_budget";
pub const DUPLICATE_SLUG: &str = "duplicate_slug";
/// A legacy pool memory file is still on disk (normally merged at `zeno-server` start). No reader uses it; run
/// `zeno-runtime memory-merge-pool --apply`.
pub const LEGACY_POOL: &str = "legacy_pool";
/// A single 人物 / 项目 line longer than this is worth its own page.
const SPLIT_SINGLE_CHARS: usize = 120;
/// Entity names longer than this (text before `：`) are not treated as names.
const NAME_MAX_CHARS: usize = 20;
const SUMMARY_CHARS: usize = 40;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    #[serde(rename = "type")] pub kind: String,
    /// `mem:` id of the line (absent for file-level issues).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub id: Option<String>,
    /// `memory` / `decisions` / `soul` / `domain_memory`.
    #[serde(default)] pub target: String,
    /// Metadata only (dates, sizes, ids, file names); never fact text.
    #[serde(default)] pub detail: String,
    /// Entity page key (`people/<slug>`) the issue is about.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub page: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScopeReport {
    /// `global` or a canonical domain id.
    pub scope: String,
    pub label: String,
    pub facts: usize,
    /// Domain file size (chars) and its budget; 0 for global.
    pub chars: usize,
    pub max_chars: usize,
    pub normalized_ids: usize,
    pub counts: BTreeMap<String, usize>,
    pub issues: Vec<Issue>,
}

/// An archive proposal produced from this report (filled in by the caller that submitted it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProposalRef { pub scope: String, pub proposal_id: String, pub ops: usize, pub status: String }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CheckupReport {
    pub generated_at: String,
    pub today: String,
    pub scopes: Vec<ScopeReport>,
    #[serde(default)] pub proposals: Vec<ProposalRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub errors: Vec<String>,
}

/// Ops for one domain: `Archive` for expired / duplicate lines, `SplitEntity` when the domain file is over budget. For
/// `scope == "global"` (target `memory`) only `SplitEntity` of the global 人物 / 项目 sections.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveDraft { pub scope: String, pub ops: Vec<ReviewOp> }

pub struct Checkup { pub report: CheckupReport, pub drafts: Vec<ArchiveDraft> }

fn issue(kind: &str, id: Option<&String>, target: &str, detail: String) -> Issue {
    Issue { kind: kind.into(), id: id.cloned(), target: target.into(), detail, page: None }
}

fn older_than(seen: Option<&str>, today: NaiveDate, days: u32) -> bool {
    seen.and_then(facts::parse_day).is_some_and(|d| (today - d).num_days() > i64::from(days))
}

/// Runs the checkup as of `today`. With `normalize`, lines missing `mem:` ids get one first (writes memory files);
/// without it nothing is written.
pub fn run(root: &Path, today: NaiveDate, normalize: bool) -> Result<Checkup> {
    let cfg = config::load(root);
    let reg = Todos::new(root).registry()?;
    let ids: Vec<String> = reg.domains.iter().map(|d| d.id.clone()).collect();
    let pool = super::policy::pool_domain(&reg);
    let mut report = CheckupReport { generated_at: util::iso_now(), today: today.format("%Y-%m-%d").to_string(), ..Default::default() };
    let mut drafts = vec![];
    // The pool has no domain file of its own (its memory is the global scope); a leftover legacy pool file is only
    // reported (no reader uses it).
    let scopes = std::iter::once((None, "全局".to_string()))
        .chain(reg.domains.iter().filter(|d| pool.as_deref() != Some(d.id.as_str())).map(|d| (Some(d.id.clone()), d.label.clone())));
    let mut global_splits: Vec<ReviewOp> = vec![];
    for (domain, label) in scopes {
        let mut sr = ScopeReport { scope: domain.clone().unwrap_or_else(|| "global".into()), label, ..Default::default() };
        let mut ops: Vec<ReviewOp> = vec![];
        for (target, t) in files::scope_targets(domain.as_deref()) {
            if normalize { sr.normalized_ids += files::normalize_ids(root, &t)?; }
            let b = files::read_bundle(root, &t);
            for d in &b.docs {
                let list = facts::parse(&d.text, &t.rel, domain.as_deref().unwrap_or("all"));
                sr.facts += list.len();
                let first = sr.issues.len();
                line_issues(&mut sr, &mut ops, &list, target, today, &cfg);
                for i in &mut sr.issues[first..] { i.page = d.page.clone(); }
            }
            if let Some(id) = domain.as_deref() {
                (sr.chars, sr.max_chars) = (b.main().chars().count(), cfg.budgets.domain_file_max_chars);
                if sr.chars > sr.max_chars {
                    let splits = split_ops(&b, id, &[], &cfg, &report.today);
                    sr.issues.push(issue(OVER_BUDGET, None, target, format!("{}/{} 字，建议拆分实体页（可拆 {} 组）", sr.chars, sr.max_chars, splits.len())));
                    ops.extend(splits);
                }
                page_issues(&mut sr, &b, target, cfg.budgets.entity_page_max_chars);
            } else {
                for f in files::load_all(root).iter().filter(|f| f.source_file == t.rel && f.domain != "all" && !ids.contains(&f.domain)) {
                    sr.issues.push(issue(UNKNOWN_DOMAIN, f.id.as_ref(), target, format!("域标记 {} 未注册", f.domain)));
                }
                if t.pages.is_some() {
                    // The global `memory` file holds the pool's people / projects: split them out the same way.
                    let main = b.main().chars().count();
                    if main > cfg.budgets.domain_file_max_chars {
                        // Lines attributed to a domain stay in `memory` (a global page would make them global).
                        let held = files::attributed_ids(root, None, b.main());
                        global_splits.extend(split_ops(&b, "all", &held, &cfg, &report.today));
                    }
                    page_issues(&mut sr, &b, target, cfg.budgets.entity_page_max_chars);
                }
            }
        }
        if domain.is_none() {
            for rel in files::unknown_domain_files(root, &ids) { sr.issues.push(issue(UNKNOWN_DOMAIN, None, "", format!("{rel} 不属于任何已注册域"))); }
            if let Some(p) = pool.as_deref().filter(|p| files::pool_legacy_exists(root, p)) {
                sr.issues.push(issue(LEGACY_POOL, None, "memory", format!("主池 {p} 仍有旧记忆文件（启动时合并未完成），这些内容不会被读取；运行 zeno-runtime memory-merge-pool --apply 合并")));
            }
        }
        for i in &sr.issues { *sr.counts.entry(i.kind.clone()).or_default() += 1; }
        match &domain {
            Some(d) if !ops.is_empty() => drafts.push(ArchiveDraft { scope: d.clone(), ops }),
            None if !global_splits.is_empty() => drafts.push(ArchiveDraft { scope: "global".into(), ops: std::mem::take(&mut global_splits) }),
            _ => {}
        }
        report.scopes.push(sr);
    }
    Ok(Checkup { report, drafts })
}

/// Per-line issues of one file (domain file, page or global file); expired / duplicate lines become archive ops.
fn line_issues(sr: &mut ScopeReport, archive: &mut Vec<ReviewOp>, list: &[Fact], target: &str, today: NaiveDate, cfg: &MemoryConfig) {
    let keys: Vec<facts::DupKey> = list.iter().map(|f| facts::DupKey::new(&f.text)).collect();
    let mut dup_of: Vec<Option<usize>> = vec![None; list.len()];
    for j in 0..list.len() {
        dup_of[j] = (0..j).find(|&i| dup_of[i].is_none() && keys[i].near(&keys[j]));
    }
    for (j, f) in list.iter().enumerate() {
        let id = f.id.as_ref();
        let archive_op = |reason: String| id.map(|id| ReviewOp { op: MemoryOp::Archive { id: id.clone(), base_text_hash: f.text_hash.clone(), reason, evidence: vec![] }, by: None });
        if f.expired(today) {
            let until = f.until.clone().unwrap_or_default();
            sr.issues.push(issue(EXPIRED, id, target, format!("until:{until}")));
            archive.extend(archive_op(format!("已过期（until:{until}）")));
        } else if f.kind != Some(FactKind::Conflict) && older_than(f.seen.as_deref(), today, cfg.checkup.stale_days) {
            sr.issues.push(issue(STALE, id, target, format!("seen:{}", f.seen.as_deref().unwrap_or(""))));
        }
        if let Some(i) = dup_of[j] {
            let of = list[i].id.as_ref().map_or_else(|| format!("第 {} 条", i + 1), |x| format!("mem:{x}"));
            sr.issues.push(issue(DUPLICATE, id, target, format!("与 {of} 重复")));
            if !f.expired(today) { archive.extend(archive_op(format!("与 {of} 重复"))); }
        }
        if matches!(f.origin, Some(Origin::Inbound | Origin::Decision)) && f.src.is_empty() {
            sr.issues.push(issue(MISSING_SOURCE, id, target, format!("by:{}", f.origin.map_or("", Origin::as_str))));
        }
        if f.kind == Some(FactKind::Conflict) && older_than(f.seen.as_deref(), today, cfg.checkup.conflict_stale_days) {
            sr.issues.push(issue(STALE_CONFLICT, id, target, format!("seen:{}", f.seen.as_deref().unwrap_or(""))));
        }
        if id.is_none() { sr.issues.push(issue(MISSING_ID, None, target, format!("第 {} 条", j + 1))); }
    }
}

/// Entity-page issues of a domain bundle: broken index links, orphan / over-budget pages, duplicate slugs.
fn page_issues(sr: &mut ScopeReport, b: &Bundle, target: &str, page_max: usize) {
    let links: Vec<(Option<String>, String)> = facts::parse(b.main(), "", "all").into_iter()
        .filter_map(|f| facts::page_link(&f.text).map(|(k, _)| (f.id.clone(), k.to_string()))).collect();
    let on_page = |kind: &str, key: &str, detail: String| Issue { page: Some(key.to_string()), ..issue(kind, None, target, detail) };
    for (id, key) in &links {
        if b.page(key).is_none() { sr.issues.push(Issue { page: Some(key.clone()), ..issue(BROKEN_LINK, id.as_ref(), target, format!("[[{key}]] 没有对应实体页")) }); }
    }
    for d in &b.docs[1..] {
        let Some(key) = d.page.as_deref() else { continue };
        let n = links.iter().filter(|(_, k)| k == key).count();
        if n == 0 { sr.issues.push(on_page(ORPHAN_PAGE, key, "域文件中没有指向该页的索引行".into())); }
        if n > 1 { sr.issues.push(on_page(DUPLICATE_SLUG, key, format!("{n} 条索引行指向同一实体页"))); }
        let chars = d.text.chars().count();
        if chars > page_max { sr.issues.push(on_page(PAGE_OVER_BUDGET, key, format!("{chars}/{page_max} 字"))); }
        if let Some(slug) = key.strip_prefix("projects/") && b.page(&format!("people/{slug}")).is_some() {
            sr.issues.push(on_page(DUPLICATE_SLUG, key, format!("与 people/{slug} 同名")));
        }
    }
}

/// Entity name of a 人物 / 项目 line: its leading `**bold**`, else the text before the first `：` / `:` (short only).
fn entity_name(text: &str) -> Option<String> {
    let t = text.trim();
    let name = match t.strip_prefix("**").and_then(|r| r.split_once("**")) {
        Some((bold, _)) => bold,
        None => t.split_once(['：', ':']).map(|(head, _)| head).filter(|h| h.chars().count() <= NAME_MAX_CHARS)?,
    };
    let name = name.trim().trim_end_matches(['：', ':']).trim();
    (!name.is_empty() && !name.contains("[[")).then(|| name.to_string())
}

/// One-line summary for an index line: the first moved line without its name lead, clipped.
fn summary_of(text: &str, name: &str) -> String {
    let t = text.trim();
    let rest = t.strip_prefix(&format!("**{name}**")).or_else(|| t.strip_prefix(name)).unwrap_or(t);
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || "：:，,、-—".contains(c));
    if rest.chars().count() > SUMMARY_CHARS { util::clip(rest, SUMMARY_CHARS - 1) } else { rest.to_string() }
}

/// `SplitEntity` drafts for an over-budget domain file: 人物 / 项目 lines (not standing kinds, conflicts or index lines)
/// grouped by entity name; groups of ≥2 lines or a single line over `SPLIT_SINGLE_CHARS`, largest first, each applied
/// to a working copy until the file is back within budget. Slugs are fixed now so the owner sees the page each op
/// creates. `held` lines (`files::attributed_ids`) are never grouped.
fn split_ops(b: &Bundle, domain: &str, held: &[(String, String)], cfg: &MemoryConfig, today: &str) -> Vec<ReviewOp> {
    let mut groups: Vec<(Entity, String, Vec<Fact>)> = vec![];
    for f in facts::parse(b.main(), "", domain).into_iter().filter(|f| !held.iter().any(|(h, _)| f.id.as_ref() == Some(h))) {
        let entity = match f.section.as_str() { s if s == FactKind::Person.section() => Entity::Person, s if s == FactKind::Project.section() => Entity::Project, _ => continue };
        if f.id.is_none() || !matches!(f.kind, None | Some(FactKind::Person | FactKind::Project | FactKind::Fact)) || facts::page_link(&f.text).is_some() { continue; }
        let Some(name) = entity_name(&f.text) else { continue };
        match groups.iter_mut().find(|(e, n, _)| *e == entity && *n == name) { Some(g) => g.2.push(f), None => groups.push((entity, name, vec![f])) }
    }
    let size = |g: &(Entity, String, Vec<Fact>)| g.2.iter().map(|f| f.text.chars().count()).sum::<usize>();
    groups.retain(|g| g.2.len() >= 2 || size(g) > SPLIT_SINGLE_CHARS);
    groups.sort_by_key(|g| std::cmp::Reverse(size(g)));
    let (mut work, mut out) = (b.clone(), vec![]);
    for (entity, title, lines) in groups {
        if work.main().chars().count() <= cfg.budgets.domain_file_max_chars { break; }
        let op = MemoryOp::SplitEntity {
            entity, slug: Some(review::resolve_slug(&work, entity, &title)), summary: summary_of(&lines[0].text, &title), title,
            ids: lines.iter().filter_map(|f| f.id.clone()).collect(), base_text_hashes: lines.iter().map(|f| f.text_hash.clone()).collect(),
        };
        let applied = review::Split::of(&op, held).is_some_and(|s| review::split(&mut work, &s, None, today, cfg.budgets.fact_max_chars).is_ok());
        if applied { out.push(ReviewOp { op, by: None }); }
    }
    out
}

pub fn save(root: &Path, report: &CheckupReport) -> Result<()> { util::write_typed(&root.join(REPORT), report) }

pub fn latest(root: &Path) -> Option<CheckupReport> { util::read_typed(&root.join(REPORT)).ok().flatten() }

impl CheckupReport {
    pub fn total_issues(&self) -> usize { self.scopes.iter().map(|s| s.issues.len()).sum() }

    /// Counts only (per scope, per issue type), e.g. for the housekeeping run output.
    pub fn summary(&self) -> Value {
        let scopes: serde_json::Map<String, Value> = self.scopes.iter().filter(|s| !s.counts.is_empty())
            .map(|s| (s.scope.clone(), json!(s.counts))).collect();
        json!({
            "total_issues": self.total_issues(), "issues_by_scope": scopes,
            "normalized_ids": self.scopes.iter().map(|s| s.normalized_ids).sum::<usize>(),
            "archive_proposals": self.proposals.len(), "archive_ops": self.proposals.iter().map(|p| p.ops).sum::<usize>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn day(s: &str) -> NaiveDate { facts::parse_day(s).unwrap() }

    fn fixture() -> tempfile::TempDir {
        let root = root_with_domains(json!([
            {"id": "personal", "label": "个人", "is_default": true},
            {"id": "work", "label": "Acme", "isolation": "strict"}
        ]));
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Acme 记忆\n\n## 人物\n\n\
            - 张三负责前端 `mem:0a000001` `kind:person` `by:inbound` `src:wx3:a` `seen:2026-12-01`\n\
            - 张三负责前端。 `mem:0a000002` `kind:person` `by:inbound` `src:wx3:b` `seen:2026-12-02`\n\
            - 李四负责后端 `mem:0a000003` `kind:person` `by:inbound` `seen:2026-12-02`\n\
            - 王五是外包 `kind:person` `by:owner` `seen:2026-12-03`\n\n## 项目\n\n\
            - 一期上线评审 `mem:0a000004` `kind:project` `by:owner` `seen:2026-11-01` `until:2026-11-30`\n\
            - 老项目归档 `mem:0a000005` `kind:project` `by:legacy` `seen:2026-01-01`\n\n## 冲突待定\n\n\
            - CONFLICT: 上线日不一致 `mem:0a000006` `kind:conflict` `by:inbound` `src:wx3:c` `seen:2026-11-01`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/MEMORY.md"), "# Zeno 长期记忆\n\n## 偏好\n- [mars] 火星域的旧事实 `mem:0b000001` `kind:fact` `by:legacy` `seen:2026-12-01`\n- 回复要简洁\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/domains/ghost.md"), b"- x\n").unwrap();
        util::atomic_write(&r.join("memory/archive/ghost.md"), b"- y\n").unwrap();
        root
    }

    fn ids_of(s: &ScopeReport, kind: &str) -> Vec<String> { s.issues.iter().filter(|i| i.kind == kind).map(|i| i.id.clone().unwrap_or_default()).collect() }

    #[test]
    fn detects_every_issue_type_and_drafts_archive_ops() {
        let root = fixture();
        let r = root.path();
        util::atomic_write(&r.join("config/memory.json"), br#"{"budgets": {"domain_file_max_chars": 100}}"#).unwrap();
        let before = files::load_all(r);
        let Checkup { report, drafts } = run(r, day("2026-12-09"), false).unwrap();
        assert_eq!(files::load_all(r), before, "a read-only run writes nothing");
        let (g, w) = (&report.scopes[0], report.scopes.iter().find(|s| s.scope == "work").unwrap());
        assert_eq!((g.scope.as_str(), w.label.as_str()), ("global", "Acme"));
        assert_eq!(ids_of(w, EXPIRED), vec!["0a000004"]);
        assert_eq!(ids_of(w, DUPLICATE), vec!["0a000002"]);
        assert_eq!(ids_of(w, MISSING_SOURCE), vec!["0a000003"]);
        assert_eq!(ids_of(w, STALE), vec!["0a000005"]);
        assert_eq!(ids_of(w, STALE_CONFLICT), vec!["0a000006"]);
        assert_eq!((w.counts[MISSING_ID], w.counts[OVER_BUDGET]), (1, 1));
        assert!(w.issues.iter().any(|i| i.kind == OVER_BUDGET && i.detail.contains("建议拆分实体页")));
        let unknown: Vec<_> = g.issues.iter().filter(|i| i.kind == UNKNOWN_DOMAIN).map(|i| i.detail.clone()).collect();
        assert_eq!(unknown.len(), 3, "{unknown:?}");
        assert!(unknown.iter().any(|d| d.contains("mars")) && unknown.iter().any(|d| d.contains("domains/ghost.md")) && unknown.iter().any(|d| d.contains("archive/ghost.md")));
        assert_eq!(g.counts[MISSING_ID], 1);
        // Expired + duplicate lines become archive ops for their domain only.
        assert_eq!(drafts.len(), 1);
        let ops: Vec<_> = drafts[0].ops.iter().map(|o| match &o.op { MemoryOp::Archive { id, .. } => id.clone(), _ => panic!() }).collect();
        assert_eq!((drafts[0].scope.as_str(), ops), ("work", vec!["0a000002".to_string(), "0a000004".into()]));
        // Nothing in the report or its summaries carries fact text.
        let blob = format!("{}{}", serde_json::to_string(&report).unwrap(), report.summary());
        for text in ["张三", "李四", "王五", "评审", "老项目", "上线日", "火星", "简洁"] { assert!(!blob.contains(text), "{text} leaked"); }
        assert_eq!(report.summary()["issues_by_scope"]["work"][EXPIRED], 1);
    }

    #[test]
    fn lazy_ids_only_add_tokens_and_are_idempotent() {
        let root = fixture();
        let r = root.path();
        let raw = |rel: &str| util::read_text(&r.join(rel)).unwrap();
        let (work0, mem0) = (raw("memory/domains/work.md"), raw("memory/MEMORY.md"));
        let first = run(r, day("2026-12-09"), true).unwrap().report;
        assert_eq!(first.scopes.iter().map(|s| s.normalized_ids).sum::<usize>(), 2);
        assert!(first.scopes.iter().all(|s| !s.counts.contains_key(MISSING_ID)));
        let (work1, mem1) = (raw("memory/domains/work.md"), raw("memory/MEMORY.md"));
        let wid = facts::mem_id("王五是外包");
        assert_eq!(work1, work0.replace("- 王五是外包 `kind:person`", &format!("- 王五是外包 `mem:{wid}` `kind:person`")));
        assert_eq!(mem1, mem0.replace("- 回复要简洁\n", &format!("- 回复要简洁 `mem:{}`\n", facts::mem_id("回复要简洁"))));
        assert!(std::fs::read_dir(r.join("state/backups")).unwrap().count() >= 2);
        let second = run(r, day("2026-12-09"), true).unwrap().report;
        assert_eq!(second.scopes.iter().map(|s| s.normalized_ids).sum::<usize>(), 0);
        assert_eq!((raw("memory/domains/work.md"), raw("memory/MEMORY.md")), (work1, mem1));
        // Colliding ids stay unique within a file.
        let (doc, n) = files::with_ids("- 同一句\n- 同一句\n");
        let ids: Vec<_> = facts::parse(&doc, "", "all").into_iter().map(|f| f.id.unwrap()).collect();
        assert!(n == 2 && ids[0] != ids[1]);
        save(r, &second).unwrap();
        assert_eq!(latest(r).unwrap(), second);
    }

    #[test]
    fn entity_page_issues_and_split_proposals_bring_the_file_back_within_budget() {
        let root = root_with_domains(json!([{"id": "personal", "label": "个人", "is_default": true}, {"id": "work", "label": "Acme", "isolation": "strict"}]));
        let r = root.path();
        util::atomic_write(&r.join("config/memory.json"), br#"{"budgets": {"domain_file_max_chars": 680, "entity_page_max_chars": 60}}"#).unwrap();
        let long = "细节".repeat(30);
        let line = |text: &str, id: &str, kind: &str| format!("- {text} `mem:{id}` `kind:{kind}` `by:owner` `seen:2026-12-01`\n");
        let mut doc = String::from("# Acme 记忆\n\n## 人物\n\n");
        doc += &line(&format!("**张三**：负责前端 {long}"), "0a000001", "person");
        doc += &line(&format!("**张三**：周三值班 {long}"), "0a000002", "person");
        doc += &line("王五：负责测试", "0a000003", "person");
        doc += &line("王五：周五请假", "0a000004", "person");
        doc += &line("赵六只出现一次", "0a000005", "person");
        doc += &line("[[people/ghost]] 幽灵：没有页面", "0a000006", "person");
        doc += &line("[[projects/orphan]] 项目甲", "0a000007", "project");
        doc += &line("[[projects/orphan]] 项目甲（重复索引）", "0a000008", "project");
        doc += "\n## 偏好与规则\n\n";
        doc += &line("**张三**：汇报先给结论", "0a000009", "pref");
        util::atomic_write(&r.join("memory/domains/work.md"), doc.as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/domains/work/projects/orphan.md"), "# 项目甲\n\n- 二期启动 `mem:0c000001` `kind:project`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/domains/work/people/orphan.md"), format!("# 孤儿\n\n- {long} `mem:0c000002` `kind:person`\n- 缺 ID 的一行\n").as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/domains/work/people/Bad Name.md"), b"- ignored\n").unwrap();

        let Checkup { report, drafts } = run(r, day("2026-12-09"), false).unwrap();
        let w = report.scopes.iter().find(|s| s.scope == "work").unwrap();
        let pages_of = |kind: &str| w.issues.iter().filter(|i| i.kind == kind).map(|i| i.page.clone().unwrap_or_default()).collect::<Vec<_>>();
        assert_eq!((ids_of(w, BROKEN_LINK), pages_of(BROKEN_LINK)), (vec!["0a000006".to_string()], vec!["people/ghost".to_string()]));
        assert_eq!(pages_of(ORPHAN_PAGE), vec!["people/orphan"]);
        assert_eq!(pages_of(PAGE_OVER_BUDGET), vec!["people/orphan"]);
        assert_eq!(pages_of(DUPLICATE_SLUG), vec!["projects/orphan", "projects/orphan"], "two index lines + a same-named people page");
        assert_eq!(pages_of(MISSING_ID), vec!["people/orphan"], "page lines get the per-line checks too");
        assert_eq!(w.counts[OVER_BUDGET], 1);
        assert_eq!(w.facts, 9 + 1 + 2);
        // Over budget → split ops: the big 张三 group first, then 王五 while still over; singles, links and prefs stay.
        let splits: Vec<(String, Vec<String>, Option<String>)> = drafts[0].ops.iter().filter_map(|o| match &o.op {
            MemoryOp::SplitEntity { title, ids, slug, entity: Entity::Person, .. } => Some((title.clone(), ids.clone(), slug.clone())),
            _ => None,
        }).collect();
        assert_eq!(splits.iter().map(|s| (s.0.as_str(), s.1.len())).collect::<Vec<_>>(), vec![("张三", 2), ("王五", 2)]);
        assert_eq!(splits[0].2, Some(facts::slugify("张三")));
        let blob = serde_json::to_string(&report).unwrap();
        for text in ["张三", "王五", "幽灵", "项目甲", "孤儿", "二期"] { assert!(!blob.contains(text), "{text} leaked"); }

        // Approving the splits shrinks the file under budget; a re-run proposes no further split and finds no new issue.
        let ops: Vec<(String, ReviewOp)> = drafts[0].ops.iter().filter(|o| matches!(o.op, MemoryOp::SplitEntity { .. })).cloned().enumerate().map(|(i, o)| (format!("s{i}"), o)).collect();
        let rep = review::apply(r, "work", "domain_memory", "", &ops).unwrap();
        assert!(rep.results.iter().all(|x| x.outcome == review::Outcome::Approved), "{rep:?}");
        let again = run(r, day("2026-12-09"), true).unwrap();
        let w2 = again.report.scopes.iter().find(|s| s.scope == "work").unwrap();
        assert!(w2.chars <= w2.max_chars && !w2.counts.contains_key(OVER_BUDGET), "{} > {}", w2.chars, w2.max_chars);
        assert!(again.drafts.iter().flat_map(|d| &d.ops).all(|o| !matches!(o.op, MemoryOp::SplitEntity { .. })));
        assert_eq!((w2.counts.get(ORPHAN_PAGE), w2.counts.get(BROKEN_LINK), w2.counts.get(MISSING_ID)), (Some(&1), Some(&1), None));
        assert_eq!(w2.normalized_ids, 1, "lazy ids reach page lines");
    }

    #[test]
    fn global_split_never_moves_lines_attributed_to_a_strict_workspace() {
        let root = root_with_domains(json!([{"id": "personal", "label": "个人", "is_default": true}, {"id": "lab", "label": "Lab", "isolation": "strict"}]));
        let r = root.path();
        util::atomic_write(&r.join("config/memory.json"), br#"{"budgets": {"domain_file_max_chars": 100}}"#).unwrap();
        let long = "细节".repeat(30);
        let line = |text: &str, id: &str| format!("- {text} `mem:{id}` `kind:person` `by:owner` `seen:2026-12-01`\n");
        let mut doc = String::from("# Zeno 长期记忆\n\n## 人物\n\n");
        doc += &line(&format!("[lab] **张三**：负责实验 {long}"), "0d000001");
        doc += &line(&format!("[lab] **张三**：周三值班 {long}"), "0d000002");
        doc += &line(&format!("**Lab · 李四**：负责采购 {long}"), "0d000003");
        doc += &line(&format!("**Lab · 李四**：周五请假 {long}"), "0d000004");
        doc += &line("**王五**：负责测试", "0d000005");
        doc += &line("[personal] **王五**：周五请假", "0d000006");
        util::atomic_write(&r.join("memory/MEMORY.md"), doc.as_bytes()).unwrap();

        // The checkup proposes only the global 王五 group (a pool tag is global); lab lines stay in MEMORY.md.
        let Checkup { drafts, .. } = run(r, day("2026-12-09"), false).unwrap();
        let global: Vec<Vec<String>> = drafts.iter().filter(|d| d.scope == "global").flat_map(|d| &d.ops).filter_map(|o| match &o.op {
            MemoryOp::SplitEntity { ids, .. } => Some(ids.clone()), _ => None,
        }).collect();
        assert_eq!(global, vec![vec!["0d000005".to_string(), "0d000006".to_string()]]);

        // A hand-made op (proposal or owner edit) cannot de-scope them either.
        let split = |ids: &[&str], title: &str| MemoryOp::SplitEntity {
            entity: Entity::Person, title: title.into(), slug: None, summary: String::new(), ids: ids.iter().map(|i| i.to_string()).collect(), base_text_hashes: vec![],
        };
        for (ids, title) in [(["0d000001", "0d000002"], "张三"), (["0d000003", "0d000004"], "Lab · 李四")] {
            assert!(review::prepare(r, &super::super::facts::Scope::Global, "memory", vec![split(&ids, title)]).unwrap_err().contains("lab"));
            let rep = review::apply(r, "global", "memory", "", &[("s0".into(), ReviewOp { op: split(&ids, title), by: None })]).unwrap();
            assert_eq!(rep.results[0].outcome, review::Outcome::Rejected, "{rep:?}");
            let (code, _) = super::super::edit_api(r, &json!({"scope": "global", "action": "split", "ids": ids, "title": title, "kind": "person"})).unwrap();
            assert_eq!(code, 400);
        }
        assert_eq!(util::read_text(&r.join("memory/MEMORY.md")).unwrap(), doc);
        assert!(!r.join("memory/people").exists());
    }
}
