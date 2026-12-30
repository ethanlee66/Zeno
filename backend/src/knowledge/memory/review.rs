//! Memory proposal payload (§3.4 / §4): `prepare` turns drafted `MemoryOp`s into reviewed ops (evidence resolved
//! through `crate::data::evidence`, origin computed by code, origin → kind matrix, evidence scope, size, redaction,
//! domain guard, duplicates); `apply` writes approved ops to one memory file and its entity pages under the domain lock
//! with a backup, deciding each op individually (stale when the line it was based on changed). Line-addressed ops find
//! their `mem:` id anywhere in the bundle (domain file + pages); `SplitEntity` moves lines to a page. Knows nothing
//! about proposals or approval UX.
use super::{config, facts::{self, Entity, EvidenceRef, FactKind, MemoryOp, Meta, Origin, Scope}, files::{self, Bundle, Doc}, policy};
use crate::{base::util::{self, Result}, data::evidence::{self, Direction, Source}};
use serde::{Deserialize, Serialize};
use std::path::Path;

const EXCERPT_CHARS: usize = 80;
/// Refusal of an op that adds content without any resolvable evidence (mapped to `no_evidence` by dream validation).
pub const NO_EVIDENCE: &str = "新增或归档记忆至少需要一条可在原始记录中找到的本作用域证据";
/// User turns auto-attached as evidence to a chat proposal.
pub const AUTO_CHAT_TURNS: usize = 3;
const CONFLICT_SECTION: &str = "冲突待定";
/// Sources an index line keeps from the lines it replaces.
const INDEX_MAX_SRC: usize = 5;

/// An op after `prepare`: `by` is the code-computed origin (`None` for metadata-only ops and the checkup's
/// deterministic archives).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewOp { pub op: MemoryOp, #[serde(default, skip_serializing_if = "Option::is_none")] pub by: Option<Origin> }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome { Approved, Stale, Rejected }

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OpResult { pub op_id: String, pub outcome: Outcome, pub note: String }

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApplyReport { pub path: String, pub results: Vec<OpResult> }

fn scope_label(scope: &Scope) -> &str { match scope { Scope::Global => "global", Scope::Domain(d) => d } }
fn collapse_ws(s: &str) -> String { s.split_whitespace().collect::<Vec<_>>().join(" ") }
fn today() -> String { chrono::Local::now().format("%Y-%m-%d").to_string() }
fn excerpt_of(text: &str) -> String { util::clip(&collapse_ws(text), EXCERPT_CHARS) }

/// Structured refusal category from `prepare_typed` (used by dream validation without parsing display text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepareReason {
    NoEvidence,
    ForeignSrc,
    FakeExcerpt,
    OriginMatrix,
    Duplicate,
    StaleId,
    Invalid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrepareError {
    pub reason: PrepareReason,
    pub message: String,
}
impl PrepareError {
    fn new(reason: PrepareReason, message: impl Into<String>) -> Self { Self { reason, message: message.into() } }
}

/// An evidence id that must resolve and belong to `scope`.
fn resolve_in_scope_typed(root: &Path, scope: &Scope, id: &str) -> std::result::Result<evidence::Evidence, PrepareError> {
    let ev = evidence::resolve(root, id).ok_or_else(|| PrepareError::new(PrepareReason::Invalid, format!("证据 {id} 无法在原始记录中找到")))?;
    if !policy::evidence_in_scope(scope, &ev) {
        return Err(PrepareError::new(PrepareReason::ForeignSrc, format!("证据 {id} 不能作为全局记忆的依据")));
    }
    Ok(ev)
}

fn resolve_in_scope(root: &Path, scope: &Scope, id: &str) -> Result<evidence::Evidence> {
    resolve_in_scope_typed(root, scope, id).map_err(|e| e.message)
}

/// Caller-cited evidence ids (e.g. from a model), validated strictly: each must resolve, belong to `scope`, and chat
/// turns must come from the current `session` (no session → no chat evidence). Task-session turns are cited by the
/// nightly habits pass only: an agent must not read another session's words back through an excerpt. `only`: the one
/// workspace a conversation started from outside may cite from, for the same reason.
pub fn cited_evidence(root: &Path, scope: &Scope, ids: &[String], session: Option<&str>, only: Option<&str>) -> Result<Vec<EvidenceRef>> {
    let mut out: Vec<EvidenceRef> = vec![];
    for id in ids.iter().map(|i| i.trim()).filter(|i| !i.is_empty()) {
        let foreign_chat = Source::of(id) == Some(Source::Chat) && session.is_none_or(|s| !id.starts_with(&format!("chat:{s}:")));
        if foreign_chat || Source::of(id) == Some(Source::Session) {
            return Err(format!("证据 {id} 不是本次对话的主人发言"));
        }
        let ev = resolve_in_scope(root, scope, id)?;
        if only.is_some_and(|d| d != ev.domain) { return Err(format!("证据 {id} 不在本次对话的工作区")); }
        if !out.iter().any(|e| e.src_id == ev.id) { out.push(EvidenceRef { excerpt: excerpt_of(&ev.text), src_id: ev.id }); }
    }
    Ok(out)
}

/// Code-attached evidence for a chat proposal: the session's most recent user turns that `scope` may cite.
pub fn chat_evidence(root: &Path, scope: &Scope, session: &str) -> Vec<EvidenceRef> {
    evidence::recent_chat_turns(root, session, AUTO_CHAT_TURNS * 4).into_iter()
        .filter_map(|id| evidence::resolve(root, &id))
        .filter(|ev| policy::evidence_in_scope(scope, ev))
        .take(AUTO_CHAT_TURNS)
        .map(|ev| EvidenceRef { excerpt: excerpt_of(&ev.text), src_id: ev.id }).collect()
}

/// What an op's evidence proves: the code-computed origin, distinct decision evidences, and how many resolved.
struct Proof { by: Origin, decisions: usize, resolved: usize }

/// Resolves each cited evidence (filling / verifying excerpts) and computes the origin. Unresolvable evidence counts
/// as inbound; resolvable evidence outside `scope` is refused. The global persona / decisions additionally need the
/// owner's own words (`policy::check_global_evidence`).
fn resolve_evidence(root: &Path, scope: &Scope, target: &str, refs: &mut [EvidenceRef]) -> std::result::Result<Proof, PrepareError> {
    let (mut dirs, mut decisions, mut resolved) = (vec![], vec![], 0);
    for r in refs.iter_mut() {
        match evidence::resolve(root, &r.src_id) {
            Some(ev) => {
                if !policy::evidence_in_scope(scope, &ev) {
                    return Err(PrepareError::new(PrepareReason::ForeignSrc, format!("证据 {} 不能作为全局记忆的依据", r.src_id)));
                }
                // Code-filled excerpts (`excerpt_of`, possibly clipped) are accepted as they are.
                if r.excerpt.trim().is_empty() { r.excerpt = excerpt_of(&ev.text); }
                else if r.excerpt != excerpt_of(&ev.text) && !policy::quotes(&ev.text, &r.excerpt) {
                    return Err(PrepareError::new(PrepareReason::FakeExcerpt, format!("证据 {} 的引文不是原文片段（至少 {} 字，或完整原文）", r.src_id, policy::MIN_EXCERPT_CHARS)));
                }
                if ev.direction == Direction::Decision && !decisions.contains(&ev.id) { decisions.push(ev.id.clone()); }
                dirs.push(ev.direction);
                resolved += 1;
            }
            None => { r.excerpt.clear(); dirs.push(Direction::Inbound); }
        }
    }
    if *scope == Scope::Global {
        policy::check_global_evidence(target, &dirs).map_err(|e| PrepareError::new(PrepareReason::OriginMatrix, e))?;
    }
    Ok(Proof { by: policy::derive_origin(&dirs), decisions: decisions.len(), resolved })
}

fn check_text(text: &str, max: usize) -> std::result::Result<String, PrepareError> {
    clean_text(text, max).map_err(|e| PrepareError::new(PrepareReason::Invalid, e))
}

/// Whitespace-collapsed, redacted, non-empty fact text within `max` chars.
pub(super) fn clean_text(text: &str, max: usize) -> Result<String> {
    let text = util::redact_secret_patterns(&collapse_ws(text));
    if text.is_empty() { return Err("记忆正文不能为空".into()); }
    if text.chars().count() > max { return Err(format!("单条记忆不能超过 {max} 字")); }
    Ok(text)
}

/// A bullet line addressed by its `mem:` id. `text` is without its legacy `[tag]`, which `tag` keeps as written (a
/// global-file line's tag scopes it to a domain, so every rewrite puts it back: `tagged`).
pub(super) struct LineRef { pub idx: usize, pub indent: String, pub tag: Option<String>, pub text: String, pub meta: Meta }

impl LineRef {
    /// `text` (this line's or a replacement) behind the line's `[tag]`.
    pub fn tagged(&self, text: &str) -> String { self.tag.as_ref().map_or_else(|| text.to_string(), |t| format!("{t} {}", text.trim())) }
}

pub(super) fn editable_ids(doc: &str) -> std::collections::HashSet<String> {
    let mut ids = std::collections::HashSet::new();
    let mut in_fence = false;
    for line in doc.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; continue; }
        let Some(body) = facts::bullet_body(t).filter(|_| !in_fence) else { continue };
        let (_, meta) = facts::split_tokens(body.trim());
        if let Some(id) = meta.id { ids.insert(id); }
    }
    ids
}

pub(super) fn find_line(doc: &str, id: &str) -> Option<LineRef> {
    let mut in_fence = false;
    for (idx, line) in doc.lines().enumerate() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; continue; }
        let Some(body) = facts::bullet_body(t).filter(|_| !in_fence) else { continue };
        let (b, meta) = facts::split_tokens(body.trim());
        if meta.id.as_deref() != Some(id) { continue; }
        let b = b.trim();
        let (tag, rest) = facts::split_tag(b);
        let tag = tag.map(|_| b[..b.len() - rest.len()].trim_end().to_string());
        return Some(LineRef { idx, indent: line.chars().take_while(|c| c.is_whitespace()).collect(), tag, text: rest.trim().to_string(), meta });
    }
    None
}

/// A line addressed by its `mem:` id anywhere in a bundle: `(doc index, line)`.
pub(super) fn find_in(b: &Bundle, id: &str) -> Option<(usize, LineRef)> {
    b.docs.iter().enumerate().find_map(|(i, d)| find_line(&d.text, id).map(|l| (i, l)))
}

fn line_hash(l: &LineRef) -> String { facts::text_hash(&l.text, l.meta.kind) }

fn based_line(b: &Bundle, id: &str, base_text_hash: &str) -> std::result::Result<(usize, LineRef), String> {
    let (di, line) = find_in(b, id).ok_or_else(|| format!("条目 mem:{id} 已不存在"))?;
    if line_hash(&line) != base_text_hash { return Err(format!("条目 mem:{id} 的正文已变化")); }
    Ok((di, line))
}

/// A `SplitEntity` request (from a proposal op or an owner edit). `held`: main-file lines that may not move
/// (`files::attributed_ids` — domain-attributed lines of the global file), as `(mem id, domain)`.
pub(super) struct Split<'a> {
    pub entity: Entity, pub title: &'a str, pub slug: Option<&'a str>, pub ids: &'a [String], pub hashes: &'a [String], pub summary: &'a str,
    pub held: &'a [(String, String)],
}

impl<'a> Split<'a> {
    pub fn of(op: &'a MemoryOp, held: &'a [(String, String)]) -> Option<Self> {
        match op {
            MemoryOp::SplitEntity { entity, title, slug, ids, base_text_hashes, summary } =>
                Some(Self { entity: *entity, title, slug: slug.as_deref(), ids, hashes: base_text_hashes, summary, held }),
            _ => None,
        }
    }
}

/// Page key for `title`: the page of this entity type already titled `title`, else the first free slug (unique across
/// both entity directories of the domain).
pub(super) fn resolve_slug(b: &Bundle, entity: Entity, title: &str) -> String {
    let base = facts::slugify(title);
    let taken = |slug: &str, e: Entity| b.page(&facts::page_key(e, slug)).is_some();
    let other = if entity == Entity::Person { Entity::Project } else { Entity::Person };
    for n in 1.. {
        let slug = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        if let Some(i) = b.page(&facts::page_key(entity, &slug)) && facts::page_header(&b.docs[i].text).0 == title.trim() { return slug; }
        if !taken(&slug, entity) && !taken(&slug, other) { return slug; }
    }
    unreachable!()
}

/// Origin of an index line: owner when every moved line is the owner's, inbound when any came from others, else legacy.
fn index_origin(lines: &[LineRef]) -> Origin {
    if lines.iter().all(|l| l.meta.origin == Some(Origin::Owner)) { Origin::Owner }
    else if lines.iter().any(|l| l.meta.origin == Some(Origin::Inbound)) { Origin::Inbound }
    else { Origin::Legacy }
}

/// Moves `s.ids` from the domain file to the entity page (created when missing) and puts one index line where the
/// first of them was, unless an index line for that page already exists. Lines already on that page are skipped, so a
/// re-run is stale rather than a second move. Standing kinds (pref / rule / commit), conflicts and index lines stay in
/// the domain file (they are always injected). `origin` overrides the index line's derived origin. Returns the page key.
pub(super) fn split(b: &mut Bundle, s: &Split, origin: Option<Origin>, today: &str, max: usize) -> std::result::Result<String, (Outcome, String)> {
    let rejected = |e: String| (Outcome::Rejected, e);
    let stale = |e: String| (Outcome::Stale, e);
    let title = collapse_ws(s.title);
    if title.is_empty() || title.chars().count() > 60 || title.contains("[[") { return Err(rejected("实体页标题不能为空、不超过 60 字".into())); }
    if s.ids.is_empty() { return Err(rejected("拆分至少需要一条 mem: 条目".into())); }
    if !s.hashes.is_empty() && s.hashes.len() != s.ids.len() { return Err(rejected("base_text_hashes 必须与 ids 一一对应".into())); }
    let key = match s.slug.map(str::trim).filter(|x| !x.is_empty()) {
        Some(slug) if !facts::valid_slug(slug) => return Err(rejected(format!("无效的 slug：{slug}（只允许小写字母、数字与连字符）"))),
        Some(slug) => {
            let other = if s.entity == Entity::Person { Entity::Project } else { Entity::Person };
            if b.page(&facts::page_key(other, slug)).is_some() { return Err(rejected(format!("slug {slug} 已被另一类实体页使用"))); }
            facts::page_key(s.entity, slug)
        }
        None => facts::page_key(s.entity, &resolve_slug(b, s.entity, &title)),
    };
    let mut moving: Vec<LineRef> = vec![];
    for (i, id) in s.ids.iter().enumerate() {
        let (di, line) = find_in(b, id).ok_or_else(|| stale(format!("条目 mem:{id} 已不存在")))?;
        if b.docs[di].page.as_deref() == Some(key.as_str()) { continue; }
        if di != 0 { return Err(stale(format!("条目 mem:{id} 已在其他实体页"))); }
        if let Some((_, d)) = s.held.iter().find(|(h, _)| h == id) { return Err(rejected(format!("条目 mem:{id} 属于域 {d}，须留在全局 memory（移到全局实体页会对所有会话可见）"))); }
        if s.hashes.get(i).is_some_and(|h| *h != line_hash(&line)) { return Err(stale(format!("条目 mem:{id} 的正文已变化"))); }
        if matches!(line.meta.kind, Some(FactKind::Pref | FactKind::Rule | FactKind::Commit | FactKind::Conflict)) { return Err(rejected(format!("条目 mem:{id} 是偏好 / 规则 / 承诺 / 冲突，须留在域文件"))); }
        if facts::page_link(&line.text).is_some() { return Err(rejected(format!("条目 mem:{id} 是实体页索引行"))); }
        if !moving.iter().any(|l| l.idx == line.idx) { moving.push(line); }
    }
    if moving.is_empty() { return Err(stale("条目已在该实体页".into())); }
    let summary = collapse_ws(s.summary);
    let lines: Vec<String> = moving.iter().map(|l| render("", &l.text, &l.meta)).collect();
    match b.page(&key) {
        Some(pi) => { let d = &mut b.docs[pi]; d.text = format!("{}\n{}\n", d.text.trim_end(), lines.join("\n")); }
        None => b.docs.push(Doc { page: Some(key.clone()), text: facts::new_page(&title, &summary, &lines) }),
    }
    let has_index = facts::parse(b.main(), "", "all").iter().any(|f| facts::page_link(&f.text).is_some_and(|(k, _)| k == key));
    let index = (!has_index).then(|| {
        let room = max.saturating_sub(facts::index_text(&key, &title, "").chars().count() + 1);
        let text = facts::index_text(&key, &title, &if summary.chars().count() > room { util::clip(&summary, room.saturating_sub(1)) } else { summary.clone() });
        let mut src: Vec<String> = vec![];
        for x in moving.iter().flat_map(|l| l.meta.src.iter()) { if !src.contains(x) && src.len() < INDEX_MAX_SRC { src.push(x.clone()); } }
        let seen = moving.iter().filter_map(|l| l.meta.seen.clone()).max().unwrap_or_else(|| today.into());
        let meta = Meta { id: Some(files::unique_id(&text, &b.ids())), kind: Some(s.entity.kind()), origin: Some(origin.unwrap_or_else(|| index_origin(&moving))), src, seen: Some(seen), until: None, page: None };
        render(&moving[0].indent, &text, &meta)
    });
    let mut main: Vec<String> = b.main().lines().map(str::to_string).collect();
    let mut idxs: Vec<usize> = moving.iter().map(|l| l.idx).collect();
    idxs.sort_unstable();
    for (n, i) in idxs.iter().enumerate().rev() {
        match (&index, n) { (Some(line), 0) => main[*i] = line.clone(), _ => { main.remove(*i); } }
    }
    b.docs[0].text = format!("{}\n", main.join("\n").trim_end());
    Ok(key)
}

pub(super) fn render(indent: &str, text: &str, meta: &Meta) -> String { format!("{indent}- {}{}", text.trim(), meta.suffix()) }

pub(super) fn set_line(doc: &str, idx: usize, new: Option<&str>) -> String {
    let mut lines: Vec<&str> = doc.lines().collect();
    match new { Some(l) => lines[idx] = l, None => { lines.remove(idx); } }
    format!("{}\n", lines.join("\n").trim_end())
}

fn add_src(meta: &mut Meta, ids: impl IntoIterator<Item = String>) {
    for id in ids { if !meta.src.contains(&id) { meta.src.push(id); } }
}

/// Validates drafted ops for `scope` / `target` and computes each op's origin from its evidence (any `by` a model
/// claims is not part of the op and is never read). Line-addressed ops must match the target file as it is now.
pub fn prepare(root: &Path, scope: &Scope, target: &str, ops: Vec<MemoryOp>) -> Result<Vec<ReviewOp>> {
    prepare_typed(root, scope, target, ops).map_err(|e| e.message)
}

/// Same as `prepare`, returning a structured `PrepareReason` alongside the human message.
pub fn prepare_typed(root: &Path, scope: &Scope, target: &str, ops: Vec<MemoryOp>) -> std::result::Result<Vec<ReviewOp>, PrepareError> {
    let cfg = config::load(root);
    let (max, min_dec) = (cfg.budgets.fact_max_chars, cfg.policy.pattern_min_decisions as usize);
    let t = files::resolve_target(root, target, scope_label(scope)).map_err(|e| PrepareError::new(PrepareReason::Invalid, e))?;
    let doc = files::read_bundle(root, &t);
    let mut out = vec![];
    for mut op in ops {
        let by = match &mut op {
            MemoryOp::Append { kind, text, until, evidence } => {
                if *kind == FactKind::Conflict { return Err(PrepareError::new(PrepareReason::Invalid, "冲突条目请使用 Conflict 操作")); }
                *text = check_text(text, max)?;
                if let Some(u) = until.as_deref() && facts::parse_day(u).is_none() { return Err(PrepareError::new(PrepareReason::Invalid, "until 必须为 YYYY-MM-DD")); }
                policy::check_duplicate(root, scope, text).map_err(|e| PrepareError::new(PrepareReason::Duplicate, e))?;
                let p = resolve_evidence(root, scope, target, evidence)?;
                if p.resolved == 0 { return Err(PrepareError::new(PrepareReason::NoEvidence, NO_EVIDENCE)); }
                policy::check_origin(*kind, p.by, p.decisions, min_dec).map_err(|e| PrepareError::new(PrepareReason::OriginMatrix, e))?;
                Some(p.by)
            }
            MemoryOp::Replace { id, base_text_hash, text, evidence, .. } => {
                let (_, line) = based_line(&doc, id, base_text_hash).map_err(|e| PrepareError::new(PrepareReason::StaleId, e))?;
                *text = check_text(text, max)?;
                let p = resolve_evidence(root, scope, target, evidence)?;
                let kind = line.meta.kind.unwrap_or(FactKind::Fact);
                policy::check_origin(kind, p.by, p.decisions, min_dec).map_err(|e| PrepareError::new(PrepareReason::OriginMatrix, e))?;
                policy::check_change(kind, p.by, p.decisions, min_dec).map_err(|e| PrepareError::new(PrepareReason::OriginMatrix, e))?;
                Some(p.by)
            }
            MemoryOp::Archive { id, base_text_hash, evidence, .. } => {
                if t.pages.is_none() { return Err(PrepareError::new(PrepareReason::Invalid, "全局人格与决策不支持归档，请主人直接编辑")); }
                let (_, line) = based_line(&doc, id, base_text_hash).map_err(|e| PrepareError::new(PrepareReason::StaleId, e))?;
                // Drafted archives are evidence-backed; the checkup's deterministic archives never pass through here.
                let p = resolve_evidence(root, scope, target, evidence)?;
                if p.resolved == 0 { return Err(PrepareError::new(PrepareReason::NoEvidence, NO_EVIDENCE)); }
                policy::check_change(line.meta.kind.unwrap_or(FactKind::Fact), p.by, p.decisions, min_dec).map_err(|e| PrepareError::new(PrepareReason::OriginMatrix, e))?;
                Some(p.by)
            }
            MemoryOp::Conflict { ids, text, evidence } => {
                if ids.is_empty() { return Err(PrepareError::new(PrepareReason::Invalid, "Conflict 必须引用至少一条 mem: 条目")); }
                if let Some(missing) = ids.iter().find(|i| find_in(&doc, i).is_none()) { return Err(PrepareError::new(PrepareReason::StaleId, format!("条目 mem:{missing} 不存在"))); }
                *text = check_text(text, max)?;
                Some(resolve_evidence(root, scope, target, evidence)?.by)
            }
            MemoryOp::Touch { id, seen, add_src } => {
                if find_in(&doc, id).is_none() { return Err(PrepareError::new(PrepareReason::StaleId, format!("条目 mem:{id} 不存在"))); }
                if facts::parse_day(seen).is_none() { return Err(PrepareError::new(PrepareReason::Invalid, "seen 必须为 YYYY-MM-DD")); }
                // Same bar as the other ops' evidence: resolvable and in scope (owner chat turns included).
                for src in add_src.iter() { resolve_in_scope_typed(root, scope, src)?; }
                None
            }
            MemoryOp::SplitEntity { title, summary, .. } => {
                if t.pages.is_none() { return Err(PrepareError::new(PrepareReason::Invalid, "全局人格与决策没有实体页")); }
                *title = check_text(title, max)?;
                if !summary.trim().is_empty() { *summary = check_text(summary, max)?; }
                let split_op = op.clone();
                let held = files::attributed_ids(root, t.domain.as_deref(), doc.main());
                let s = Split::of(&split_op, &held).ok_or_else(|| PrepareError::new(PrepareReason::Invalid, "invalid split"))?;
                split(&mut doc.clone(), &s, None, &today(), max).map_err(|(outcome, e)| PrepareError::new(
                    if outcome == Outcome::Stale { PrepareReason::StaleId } else { PrepareReason::Invalid },
                    e,
                ))?;
                None
            }
        };
        out.push(ReviewOp { op, by });
    }
    Ok(out)
}

/// Text `op` writes (new lines, a split's page title / summary). `Archive` / `Touch` only move or annotate existing
/// lines, so they write none (archiving is how a leaking line gets out).
pub fn written_texts(op: &MemoryOp) -> Vec<&str> {
    match op {
        MemoryOp::Append { text, .. } | MemoryOp::Replace { text, .. } | MemoryOp::Conflict { text, .. } => vec![text.as_str()],
        MemoryOp::SplitEntity { title, summary, .. } => vec![title.as_str(), summary.as_str()],
        MemoryOp::Archive { .. } | MemoryOp::Touch { .. } => vec![],
    }
}

/// A pre-ops proposal (`- [scope] text（date）` content) as one Append op. Its origin cannot be recovered, so it is
/// written as `by:legacy` (the owner reviewed the exact text when approving).
pub fn legacy_op(content: &str) -> ReviewOp {
    let body = content.lines().filter_map(|l| facts::bullet_body(l.trim()).or(Some(l.trim()))).find(|b| !b.trim().is_empty()).unwrap_or("");
    let (b, meta) = facts::split_tokens(body.trim());
    let (text, _) = facts::split_legacy_date(facts::split_tag(b).1);
    let op = MemoryOp::Append { kind: meta.kind.unwrap_or(FactKind::Fact), text: text.trim().into(), until: meta.until, evidence: vec![] };
    ReviewOp { op, by: Some(Origin::Legacy) }
}

/// One-line human preview of an op (proposal content, cards, main-session events).
pub fn preview(r: &ReviewOp) -> String {
    let by = r.by.map(|o| format!(" `by:{}`", o.as_str())).unwrap_or_default();
    match &r.op {
        MemoryOp::Append { kind, text, until, .. } => {
            format!("- {text} `kind:{}`{}{by}", kind.as_str(), until.as_deref().map(|u| format!(" `until:{u}`")).unwrap_or_default())
        }
        MemoryOp::Replace { id, text, .. } => format!("- 改写 mem:{id} → {text}{by}"),
        MemoryOp::Archive { id, reason, .. } => format!("- 归档 mem:{id}{}", if reason.is_empty() { String::new() } else { format!("（{reason}）") }),
        MemoryOp::Conflict { ids, text, .. } => format!("- 冲突待定：{text}（涉及 {}）{by}", ids.iter().map(|i| format!("mem:{i}")).collect::<Vec<_>>().join("、")),
        MemoryOp::Touch { id, seen, .. } => format!("- 刷新 mem:{id}（seen {seen}）"),
        MemoryOp::SplitEntity { entity, title, ids, .. } => format!("- 拆分实体页「{title}」（{}）：移出 {} 条（{}）",
            if *entity == Entity::Person { "人物" } else { "项目" }, ids.len(), ids.iter().map(|i| format!("mem:{i}")).collect::<Vec<_>>().join("、")),
    }
}

fn decision_count(r: &ReviewOp) -> usize { r.op.evidence().iter().filter(|e| Source::of(&e.src_id) == Some(Source::Decision)).count() }

/// Re-checks the stored origin against the matrix (defence against an edited proposal file).
fn recheck(r: &ReviewOp, kind: FactKind, min_dec: usize) -> std::result::Result<(), String> {
    match r.by {
        Some(Origin::Legacy) if matches!(r.op, MemoryOp::Append { .. }) => Ok(()),
        by => policy::check_origin(kind, by.unwrap_or(Origin::Inbound), decision_count(r), min_dec),
    }
}

/// `file_domain`: the domain file's id (`None` for global files, which keep the proposal's section); `pages`: the file
/// has entity pages (domain files and the global `memory` file), which also makes its lines archivable.
struct Ctx<'a> { root: &'a Path, scope: &'a Scope, file_domain: Option<&'a str>, pages: bool, section: &'a str, today: &'a str, min_dec: usize, max: usize }

/// Applies one op to the bundle; archived lines (with their page recorded) are collected in `archived`.
fn apply_one(c: &Ctx, b: &mut Bundle, archived: &mut Vec<String>, r: &ReviewOp) -> std::result::Result<(), (Outcome, String)> {
    let stale = |e: String| (Outcome::Stale, e);
    let rejected = |e: String| (Outcome::Rejected, e);
    let src_of = |ev: &[EvidenceRef]| ev.iter().map(|e| e.src_id.clone()).collect::<Vec<_>>();
    match &r.op {
        MemoryOp::Append { kind, text, until, evidence } => {
            recheck(r, *kind, c.min_dec).map_err(rejected)?;
            if policy::check_duplicate(c.root, c.scope, text).is_err() || b.facts(c.file_domain.unwrap_or("all")).iter().any(|f| facts::near_duplicate(&f.text, text)) {
                return Err(stale("已存在相似记忆".into()));
            }
            let meta = Meta { id: Some(facts::mem_id(text)), kind: Some(*kind), origin: r.by, src: src_of(evidence), seen: Some(c.today.into()), until: until.clone(), page: None };
            let sec = if c.file_domain.is_some() || c.section.trim().is_empty() { kind.section() } else { c.section.trim() };
            b.docs[0].text = files::append_to_section(b.main(), sec, &render("", text, &meta));
        }
        MemoryOp::Replace { id, base_text_hash, text, evidence, .. } => {
            let (di, line) = based_line(b, id, base_text_hash).map_err(stale)?;
            let kind = line.meta.kind.unwrap_or(FactKind::Fact);
            recheck(r, kind, c.min_dec).map_err(rejected)?;
            policy::check_change(kind, r.by.unwrap_or(Origin::Inbound), decision_count(r), c.min_dec).map_err(rejected)?;
            let mut meta = line.meta.clone();
            meta.origin = r.by;
            add_src(&mut meta, src_of(evidence));
            meta.seen = Some(c.today.into());
            b.docs[di].text = set_line(&b.docs[di].text, line.idx, Some(&render(&line.indent, &line.tagged(text), &meta)));
        }
        MemoryOp::Archive { id, base_text_hash, .. } => {
            if !c.pages { return Err(rejected("全局人格与决策不支持归档".into())); }
            let (di, line) = based_line(b, id, base_text_hash).map_err(stale)?;
            // `by: None` = the checkup's deterministic archive (expired / duplicate); drafted archives carry an origin.
            if let Some(by) = r.by { policy::check_change(line.meta.kind.unwrap_or(FactKind::Fact), by, decision_count(r), c.min_dec).map_err(rejected)?; }
            archived.push(render("", &line.tagged(&line.text), &Meta { page: b.docs[di].page.clone(), ..line.meta.clone() }));
            b.docs[di].text = set_line(&b.docs[di].text, line.idx, None);
        }
        MemoryOp::Conflict { ids, text, evidence } => {
            if let Some(missing) = ids.iter().find(|i| find_in(b, i).is_none()) { return Err(stale(format!("条目 mem:{missing} 已不存在"))); }
            let meta = Meta { id: Some(facts::mem_id(text)), kind: Some(FactKind::Conflict), origin: r.by, src: src_of(evidence), seen: Some(c.today.into()), until: None, page: None };
            b.docs[0].text = files::append_to_section(b.main(), CONFLICT_SECTION, &render("", text, &meta));
        }
        MemoryOp::Touch { id, seen, add_src: ids } => {
            let (di, line) = find_in(b, id).ok_or_else(|| stale(format!("条目 mem:{id} 已不存在")))?;
            let mut meta = line.meta.clone();
            if meta.seen.as_deref().is_none_or(|s| s < seen.as_str()) { meta.seen = Some(seen.clone()); }
            add_src(&mut meta, ids.iter().cloned());
            b.docs[di].text = set_line(&b.docs[di].text, line.idx, Some(&render(&line.indent, &line.tagged(&line.text), &meta)));
        }
        MemoryOp::SplitEntity { .. } => {
            if !c.pages { return Err(rejected("全局人格与决策没有实体页".into())); }
            let held = files::attributed_ids(c.root, c.file_domain, b.main());
            let s = Split::of(&r.op, &held).ok_or_else(|| rejected("invalid split".into()))?;
            split(b, &s, None, c.today, c.max)?;
        }
    }
    Ok(())
}

/// Applies approved ops (`(op_id, op)`) to the scope/target file and its entity pages in order. Each op is decided on
/// its own: a stale op (its line changed or vanished, or a near-duplicate now exists) is skipped without blocking the
/// others.
pub fn apply(root: &Path, scope: &str, target: &str, section: &str, ops: &[(String, ReviewOp)]) -> Result<ApplyReport> {
    let t = files::resolve_target(root, target, scope)?;
    let mem_scope = policy::resolve_scope(root, scope)?;
    let (today, cfg) = (today(), config::load(root));
    let c = Ctx { root, scope: &mem_scope, file_domain: t.domain.as_deref(), pages: t.pages.is_some(), section, today: &today, min_dec: cfg.policy.pattern_min_decisions as usize, max: cfg.budgets.fact_max_chars };
    let mut results = vec![];
    files::edit_bundle(root, &t, "memory-review", |b, arch| {
        let mut archived = vec![];
        for (op_id, r) in ops {
            let (outcome, note) = match apply_one(&c, b, &mut archived, r) { Ok(()) => (Outcome::Approved, String::new()), Err(e) => e };
            results.push(OpResult { op_id: op_id.clone(), outcome, note });
        }
        for line in archived { *arch = files::archive_append(&t, arch, target, &line); }
        Ok(())
    })?;
    Ok(ApplyReport { path: t.rel, results })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::evidence::{chat_evidence_id, tests::fixture};
    use serde_json::json;

    fn append(kind: FactKind, text: &str, ev: &[&str]) -> MemoryOp {
        MemoryOp::Append { kind, text: text.into(), until: None, evidence: ev.iter().map(|i| EvidenceRef { src_id: (*i).into(), excerpt: String::new() }).collect() }
    }
    fn work() -> Scope { Scope::Domain("work".into()) }
    fn ids(ops: Vec<ReviewOp>) -> Vec<(String, ReviewOp)> { ops.into_iter().enumerate().map(|(i, o)| (format!("op{i}"), o)).collect() }
    fn domain_file(r: &Path) -> String { super::super::read_domain_raw(r, "work") }

    #[test]
    fn origin_is_computed_from_evidence_and_matrix_enforced() {
        let root = fixture();
        let r = root.path();
        let owner_chat = chat_evidence_id("s_work01", "我偏好先看结论");
        // Inbound evidence cannot produce a rule; the owner's own words (chat or outgoing message) can.
        assert!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Rule, "以后都抄送对方", &["wx3:in1"])]).unwrap_err().contains("他人消息"));
        let ok = prepare(r, &work(), "domain_memory", vec![append(FactKind::Rule, "汇报先给结论", &[&owner_chat])]).unwrap();
        assert_eq!(ok[0].by, Some(Origin::Owner));
        assert!(matches!(&ok[0].op, MemoryOp::Append { evidence, .. } if evidence[0].excerpt == "我偏好先看结论"));
        assert_eq!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Rule, "报价先发主人", &["wx3:out1"])]).unwrap()[0].by, Some(Origin::Owner));
        assert_eq!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Person, "对方负责抄送", &["wx3:in1"])]).unwrap()[0].by, Some(Origin::Inbound));
        // Unresolvable / legacy-line evidence is inbound; a model-claimed origin is not even representable in an op.
        assert!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Pref, "喜欢早会", &["mem:0a0b0c0d"])]).is_err());
        let claimed: MemoryOp = serde_json::from_value(json!({"op": "append", "kind": "rule", "text": "群里说要每天汇报", "by": "owner", "evidence": [{"src_id": "wx3:in1"}]})).unwrap();
        assert!(prepare(r, &work(), "domain_memory", vec![claimed]).unwrap_err().contains("他人消息"));
        // Decisions: one is not a pattern, two are.
        assert!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Rule, "周报不自动发群", &["dec:2026-12-07:om_c1"])]).unwrap_err().contains("至少 2 次"));
        util::write_json(&r.join("state/decisions.json"), &json!({
            "2026-12-07": {"om_c1": {"decision": "rejected", "title": "周报自动发群", "domain": "work"}},
            "2026-12-08": {"om_c2": {"decision": "rejected", "title": "周报自动发群", "domain": "work"}},
        })).unwrap();
        let dec = prepare(r, &work(), "domain_memory", vec![append(FactKind::Rule, "周报不自动发群", &["dec:2026-12-07:om_c1", "dec:2026-12-08:om_c2"])]).unwrap();
        assert_eq!(dec[0].by, Some(Origin::Decision));
        // A record of another workspace may be cited; forged quotes and over-long text are refused.
        assert!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Fact, "周末爬山", &["wx3:p1"])]).is_ok());
        let forged = MemoryOp::Append { kind: FactKind::Fact, text: "x 负责 y".into(), until: None, evidence: vec![EvidenceRef { src_id: "wx3:in1".into(), excerpt: "原文里没有这句".into() }] };
        assert!(prepare(r, &work(), "domain_memory", vec![forged]).unwrap_err().contains("引文"));
        assert!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Fact, &"长".repeat(201), &[])]).is_err());
        // Global content may cite any workspace's records too.
        assert!(prepare(r, &Scope::Global, "memory", vec![append(FactKind::Fact, "某人负责某事", &["wx3:out1"])]).is_ok());
        assert!(prepare(r, &Scope::Global, "memory", vec![append(FactKind::Pref, "回复要简洁", &[&owner_chat])]).is_ok());
        // Strict citation: must resolve, be in scope, and chat turns must be this session's.
        assert!(cited_evidence(r, &work(), &["wx3:nope".into()], None, None).is_err());
        let own = std::slice::from_ref(&owner_chat);
        assert!(cited_evidence(r, &work(), own, None, None).is_err() && cited_evidence(r, &work(), own, Some("s_other"), None).is_err());
        assert_eq!(cited_evidence(r, &work(), &[owner_chat.clone(), "wx3:in1".into()], Some("s_work01"), None).unwrap().len(), 2);
        let cite = |id: &str| cited_evidence(r, &work(), &[id.into()], Some("hook-work-1"), Some("work"));
        assert!(cite("wx3:in1").is_ok() && cite("wx3:p1").unwrap_err().contains("不在本次对话的工作区"), "a chat started from outside cites its own workspace only");
        assert_eq!(chat_evidence(r, &work(), "s_work01")[0].src_id, owner_chat);
        assert_eq!(chat_evidence(r, &Scope::Domain("personal".into()), "s_work01").len(), 1, "what the owner said counts for every workspace");
    }

    #[test]
    fn apply_writes_tokens_and_decides_each_op() {
        let root = fixture();
        let r = root.path();
        let owner_chat = chat_evidence_id("s_work01", "我偏好先看结论");
        let ops = prepare(r, &work(), "domain_memory", vec![append(FactKind::Pref, "汇报先给结论", &[&owner_chat]), append(FactKind::Person, "张三负责前端", &["wx3:in1"])]).unwrap();
        let rep = apply(r, "work", "domain_memory", "", &ids(ops)).unwrap();
        assert_eq!(rep.path, "memory/domains/work.md");
        assert!(rep.results.iter().all(|x| x.outcome == Outcome::Approved), "{rep:?}");
        let file = domain_file(r);
        let today = today();
        assert!(file.starts_with("# Work 记忆\n"), "{file}");
        assert!(file.contains(&format!("## 偏好与规则\n\n- 汇报先给结论 `mem:{}` `kind:pref` `by:owner` `src:{owner_chat}` `seen:{today}`", facts::mem_id("汇报先给结论"))), "{file}");
        assert!(file.contains("## 人物\n\n- 张三负责前端 `mem:") && file.contains("`kind:person` `by:inbound` `src:wx3:in1`"));
        // Re-approving the same Append is stale (duplicate), not a second line.
        let again = prepare(r, &work(), "domain_memory", vec![append(FactKind::Person, "王五负责后端", &["wx3:in1"])]).unwrap();
        let mut dup = again.clone();
        if let MemoryOp::Append { text, .. } = &mut dup[0].op { *text = "张三负责前端".into(); }
        assert_eq!(apply(r, "work", "domain_memory", "", &ids(dup)).unwrap().results[0].outcome, Outcome::Stale);

        // Replace / Archive pinned to the text hash; Touch does not invalidate them.
        let id = facts::mem_id("张三负责前端");
        let base = facts::text_hash("张三负责前端", Some(FactKind::Person));
        let replace = prepare(r, &work(), "domain_memory", vec![MemoryOp::Replace { id: id.clone(), base_text_hash: base.clone(), text: "张三负责前端与测试".into(), evidence: vec![], reason: "补充".into() }]).unwrap();
        let touch = prepare(r, &work(), "domain_memory", vec![MemoryOp::Touch { id: id.clone(), seen: "2099-01-01".into(), add_src: vec!["wx3:out1".into()] }]).unwrap();
        assert_eq!(apply(r, "work", "domain_memory", "", &ids(touch)).unwrap().results[0].outcome, Outcome::Approved);
        assert!(domain_file(r).contains("`src:wx3:in1` `src:wx3:out1` `seen:2099-01-01`"));
        let rep = apply(r, "work", "domain_memory", "", &ids(replace.clone())).unwrap();
        assert_eq!(rep.results[0].outcome, Outcome::Approved, "{rep:?}");
        assert!(domain_file(r).contains(&format!("- 张三负责前端与测试 `mem:{id}` `kind:person` `by:inbound`")));
        // The same Replace again is stale: its base text changed underneath it.
        assert_eq!(apply(r, "work", "domain_memory", "", &ids(replace)).unwrap().results[0].outcome, Outcome::Stale);

        // Archive moves the line into memory/archive/<domain>.md; a stale archive op does not block a fresh one.
        let new_base = facts::text_hash("张三负责前端与测试", Some(FactKind::Person));
        let pref_id = facts::mem_id("汇报先给结论");
        let archive = vec![
            ReviewOp { op: MemoryOp::Archive { id: id.clone(), base_text_hash: base, reason: "旧".into(), evidence: vec![] }, by: None },
            ReviewOp { op: MemoryOp::Archive { id: id.clone(), base_text_hash: new_base, reason: "离职".into(), evidence: vec![] }, by: None },
        ];
        let rep = apply(r, "work", "domain_memory", "", &ids(archive)).unwrap();
        assert_eq!(rep.results.iter().map(|x| x.outcome).collect::<Vec<_>>(), vec![Outcome::Stale, Outcome::Approved]);
        assert!(!domain_file(r).contains("张三") && domain_file(r).contains(&pref_id));
        let arch = util::read_text(&r.join("memory/archive/work.md")).unwrap();
        assert!(arch.starts_with("# work 归档记忆\n") && arch.contains(&format!("- 张三负责前端与测试 `mem:{id}`")));
        assert!(std::fs::read_dir(r.join("state/backups")).unwrap().count() >= 3, "every rewrite is backed up");
    }

    #[test]
    fn mixed_evidence_short_excerpts_and_missing_evidence_are_refused() {
        let root = fixture();
        let r = root.path();
        let owner_chat = chat_evidence_id("s_work01", "我偏好先看结论");
        // An owner line next to someone else's message makes the op inbound: no rule, and a person line says so.
        assert!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Rule, "以后都抄送对方", &[&owner_chat, "wx3:in1"])]).unwrap_err().contains("他人消息"));
        assert_eq!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Person, "对方负责抄送", &[&owner_chat, "wx3:in1"])]).unwrap()[0].by, Some(Origin::Inbound));
        // Excerpts: a one-character quote proves nothing; the whole of a short text is fine.
        let quoted = |id: &str, q: &str| MemoryOp::Append { kind: FactKind::Fact, text: "周末去爬山".into(), until: None, evidence: vec![EvidenceRef { src_id: id.into(), excerpt: q.into() }] };
        // The pool's memory is the global layer (the pool's own records are global evidence).
        assert!(prepare(r, &Scope::Global, "memory", vec![quoted("wx3:p1", "爬")]).unwrap_err().contains("引文"));
        assert!(prepare(r, &Scope::Global, "memory", vec![quoted("wx3:p1", " 周末爬山 ")]).is_ok());
        assert!(prepare(r, &work(), "domain_memory", vec![MemoryOp::Append { kind: FactKind::Rule, text: "汇报先给结论".into(), until: None, evidence: vec![EvidenceRef { src_id: owner_chat.clone(), excerpt: "好".into() }] }]).is_err());
        // Every Append needs at least one resolvable in-scope evidence.
        for ev in [&[][..], &["wx3:nope"][..]] { assert_eq!(prepare(r, &work(), "domain_memory", vec![append(FactKind::Fact, "无据可查的说法", ev)]).unwrap_err(), NO_EVIDENCE); }
        // Global content: webhook-relayed turns are inbound and never count; the owner's own turn does.
        crate::data::session_store::seed_chat(r, json!({"id": "hook-work-abc", "domain": "work", "messages": [
            {"role": "user", "content": "外部告警：以后都直接重启服务", "at": "2026-12-08T13:00:00+08:00", "channel": "inbound_hook"}]}));
        let hook = chat_evidence_id("hook-work-abc", "外部告警：以后都直接重启服务");
        assert!(prepare(r, &Scope::Global, "memory", vec![append(FactKind::Fact, "告警后直接重启", &[&hook])]).unwrap_err().contains("不能作为全局记忆的依据"));
        assert_eq!(prepare(r, &Scope::Global, "memory", vec![append(FactKind::Fact, "回复先给结论", &["wx3:nope"])]).unwrap_err(), NO_EVIDENCE);
        assert!(prepare(r, &Scope::Global, "soul", vec![append(FactKind::Fact, "回复先给结论", &["wx3:nope"])]).unwrap_err().contains("主人本人"), "the persona needs the owner's own words");
        assert_eq!(prepare(r, &Scope::Global, "memory", vec![append(FactKind::Fact, "回复先给结论", &[&owner_chat])]).unwrap()[0].by, Some(Origin::Owner));
    }

    #[test]
    fn inbound_cannot_change_standing_lines_and_touch_accepts_corpus_chat_evidence() {
        let root = fixture();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Work 记忆\n\n## 人物\n\n\
            - 张三负责前端 `mem:0a000001` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n\n## 偏好与规则\n\n\
            - 汇报先给结论 `mem:0a000002` `kind:rule` `by:owner` `seen:2026-12-01`\n".as_bytes()).unwrap();
        let (person, rule) = (facts::text_hash("张三负责前端", Some(FactKind::Person)), facts::text_hash("汇报先给结论", Some(FactKind::Rule)));
        let ev = |id: &str| vec![EvidenceRef { src_id: id.into(), excerpt: String::new() }];
        let archive = |id: &str, base: &str, src: &str| MemoryOp::Archive { id: id.into(), base_text_hash: base.into(), reason: String::new(), evidence: ev(src) };
        let owner_chat = chat_evidence_id("s_work01", "我偏好先看结论");
        // Inbound evidence may archive a person line, never the owner's rule; the owner's own words may.
        assert!(prepare(r, &work(), "domain_memory", vec![archive("0a000002", &rule, "wx3:in1")]).unwrap_err().contains("他人消息"));
        let replace = MemoryOp::Replace { id: "0a000002".into(), base_text_hash: rule.clone(), text: "汇报不必先给结论".into(), evidence: ev("wx3:in1"), reason: String::new() };
        assert!(prepare(r, &work(), "domain_memory", vec![replace]).unwrap_err().contains("他人消息"));
        assert_eq!(prepare(r, &work(), "domain_memory", vec![archive("0a000001", &person, "wx3:in1")]).unwrap()[0].by, Some(Origin::Inbound));
        assert_eq!(prepare(r, &work(), "domain_memory", vec![archive("0a000002", &rule, &owner_chat)]).unwrap()[0].by, Some(Origin::Owner));
        let bare = MemoryOp::Archive { id: "0a000002".into(), base_text_hash: rule.clone(), reason: String::new(), evidence: vec![] };
        assert_eq!(prepare(r, &work(), "domain_memory", vec![bare.clone()]).unwrap_err(), NO_EVIDENCE);
        // At apply time an edited proposal claiming an inbound archive of the rule is refused; the checkup's
        // deterministic archive (no origin) still applies.
        let forged = ReviewOp { op: archive("0a000002", &rule, "wx3:in1"), by: Some(Origin::Inbound) };
        assert_eq!(apply(r, "work", "domain_memory", "", &ids(vec![forged])).unwrap().results[0].outcome, Outcome::Rejected);
        // Touch: an owner chat turn of this domain (as the dream corpus carries it) is valid evidence.
        let touch = MemoryOp::Touch { id: "0a000001".into(), seen: "2026-12-08".into(), add_src: vec![owner_chat.clone()] };
        assert!(prepare(r, &work(), "domain_memory", vec![touch]).is_ok());
        assert!(prepare(r, &work(), "domain_memory", vec![MemoryOp::Touch { id: "0a000001".into(), seen: "2026-12-08".into(), add_src: vec!["wx3:p1".into()] }]).is_ok());
        assert_eq!(apply(r, "work", "domain_memory", "", &ids(vec![ReviewOp { op: bare, by: None }])).unwrap().results[0].outcome, Outcome::Approved);
        assert!(!domain_file(r).contains("汇报先给结论"));
    }

    #[test]
    fn legacy_content_becomes_one_append_and_preview_is_readable() {
        let l = legacy_op("- [all] 不喝咖啡；只喝茶 `kind:pref`");
        assert_eq!(l, ReviewOp { op: MemoryOp::Append { kind: FactKind::Pref, text: "不喝咖啡；只喝茶".into(), until: None, evidence: vec![] }, by: Some(Origin::Legacy) });
        assert_eq!(preview(&l), "- 不喝咖啡；只喝茶 `kind:pref` `by:legacy`");
        assert_eq!(legacy_op("- [personal] 周末爬山（2026-12-01）").op, MemoryOp::Append { kind: FactKind::Fact, text: "周末爬山".into(), until: None, evidence: vec![] });
    }

    fn split_op(ids: &[&str], hashes: Vec<String>) -> MemoryOp {
        MemoryOp::SplitEntity { entity: Entity::Person, title: "张三".into(), slug: None, ids: ids.iter().map(|i| i.to_string()).collect(), base_text_hashes: hashes, summary: "负责前端".into() }
    }

    #[test]
    fn split_moves_lines_to_a_page_and_ops_address_pages() {
        let root = fixture();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Work 记忆\n\n## 人物\n\n\
            - 李四负责后端 `mem:0a000003` `kind:person` `by:owner` `seen:2026-12-01`\n\
            - **张三**：负责前端 `mem:0a000001` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n\
            - **张三**：周三值班 `mem:0a000002` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-02`\n\n## 偏好与规则\n\n\
            - 汇报先给结论 `mem:0a000004` `kind:pref` `by:owner` `seen:2026-12-01`\n".as_bytes()).unwrap();
        let hash = |t: &str| facts::text_hash(t, Some(FactKind::Person));
        let hashes = vec![hash("**张三**：负责前端"), hash("**张三**：周三值班")];
        // Standing kinds stay in the domain file; a changed line makes the op stale.
        assert!(prepare(r, &work(), "domain_memory", vec![split_op(&["0a000004"], vec![])]).unwrap_err().contains("须留在域文件"));
        assert!(prepare(r, &work(), "domain_memory", vec![split_op(&["0a000001"], vec!["0".repeat(16)])]).unwrap_err().contains("已变化"));
        let ops = prepare(r, &work(), "domain_memory", vec![split_op(&["0a000001", "0a000002"], hashes.clone())]).unwrap();
        assert_eq!(preview(&ops[0]), "- 拆分实体页「张三」（人物）：移出 2 条（mem:0a000001、mem:0a000002）");
        let before = domain_file(r);
        assert_eq!(apply(r, "work", "domain_memory", "", &ids(ops.clone())).unwrap().results[0].outcome, Outcome::Approved);
        let key = format!("people/{}", facts::slugify("张三"));
        let page_path = r.join(format!("memory/domains/work/{key}.md"));
        let page = util::read_text(&page_path).unwrap();
        assert_eq!(page, format!("# 张三\n\n> 负责前端\n\n{}\n{}\n", before.lines().nth(5).unwrap().trim(), before.lines().nth(6).unwrap().trim()), "lines move verbatim");
        let file = domain_file(r);
        let index = format!("- [[{key}]] 张三：负责前端 `mem:");
        assert!(file.contains(&format!("## 人物\n\n- 李四负责后端 `mem:0a000003` `kind:person` `by:owner` `seen:2026-12-01`\n{index}")), "{file}");
        assert!(file.contains("`kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-02`") && !file.contains("周三值班") && file.contains("汇报先给结论"), "{file}");
        // Re-running the same split is stale and writes nothing.
        let rep = apply(r, "work", "domain_memory", "", &ids(ops)).unwrap();
        assert_eq!((rep.results[0].outcome, domain_file(r), util::read_text(&page_path).unwrap()), (Outcome::Stale, file.clone(), page.clone()));

        // Replace / Touch / Archive find lines on the page; the archived line records its page.
        let touch = prepare(r, &work(), "domain_memory", vec![MemoryOp::Touch { id: "0a000002".into(), seen: "2099-01-01".into(), add_src: vec![] }]).unwrap();
        let replace = prepare(r, &work(), "domain_memory", vec![MemoryOp::Replace { id: "0a000001".into(), base_text_hash: hashes[0].clone(), text: "**张三**：负责前端与测试".into(), evidence: vec![], reason: String::new() }]).unwrap();
        let rep = apply(r, "work", "domain_memory", "", &ids([touch, replace].concat())).unwrap();
        assert!(rep.results.iter().all(|x| x.outcome == Outcome::Approved), "{rep:?}");
        let page = util::read_text(&page_path).unwrap();
        assert!(page.contains("- **张三**：负责前端与测试 `mem:0a000001`") && page.contains("`seen:2099-01-01`") && domain_file(r) == file);
        let archive = vec![ReviewOp { op: MemoryOp::Archive { id: "0a000002".into(), base_text_hash: hashes[1].clone(), reason: String::new(), evidence: vec![] }, by: None }];
        assert_eq!(apply(r, "work", "domain_memory", "", &ids(archive)).unwrap().results[0].outcome, Outcome::Approved);
        assert!(!util::read_text(&page_path).unwrap().contains("周三值班"));
        let arch = util::read_text(&r.join("memory/archive/work.md")).unwrap();
        assert!(arch.contains(&format!("- **张三**：周三值班 `mem:0a000002` `kind:person` `by:inbound` `src:wx3:in1` `seen:2099-01-01` `page:{key}`")), "{arch}");
        // Conflicts may cite page lines; the conflict itself lands in the domain file.
        let conflict = prepare(r, &work(), "domain_memory", vec![MemoryOp::Conflict { ids: vec!["0a000001".into()], text: "CONFLICT: 张三职责待确认".into(), evidence: vec![] }]).unwrap();
        apply(r, "work", "domain_memory", "", &ids(conflict)).unwrap();
        assert!(domain_file(r).contains("## 冲突待定\n\n- CONFLICT: 张三职责待确认"));
        // A line already on another page cannot be split again.
        let other = MemoryOp::SplitEntity { entity: Entity::Project, title: "前端".into(), slug: Some("fe".into()), ids: vec!["0a000001".into()], base_text_hashes: vec![], summary: String::new() };
        assert!(prepare(r, &work(), "domain_memory", vec![other]).unwrap_err().contains("其他实体页"));
    }
}
