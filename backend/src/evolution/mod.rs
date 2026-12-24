//! Proposal-driven memory & skill evolution. AI / rhythms only create pending proposals (`registry`); explicit owner
//! approval applies them: memory ops through `memory::review::apply` (each op decided on its own, partial approval
//! allowed), skills as backed-up writes to `skills/local/`. This layer owns notifications (main session events, Feishu
//! cards) and the `/api/evolution/*` handlers.
pub mod registry;

use crate::{api::Http, bot, chat::{self, MainEventInput}, memory::{self, FactKind, MemoryOp, Scope, review::{self, Outcome, ReviewOp}}, skills, todos::Todos, util::{self, Lock, Result, s}};
use registry::{Draft, Merge, OP_APPROVED, OP_PENDING, OP_REJECTED, OP_STALE, ProposalOp, STATUS_APPROVED, STATUS_PENDING, STATUS_REJECTED, Submitted, has_frontmatter, sanitize_title};
use serde_json::{Value, json};
use std::path::Path;

pub use registry::{EvolutionProposal, KIND_MEMORY_UPDATE, KIND_NOTE_EDIT, KIND_SKILL_EVOLUTION, list_all, read, valid_id};

#[derive(Clone, Debug, Default)]
pub struct ProposeMemoryInput {
    pub scope: String, pub target: String, pub section: String, pub title: String,
    /// One fact line; trailing `kind:` / `until:` tokens are still honoured when the params are absent.
    pub content: String, pub reason: String, pub created_by: String,
    pub kind: Option<String>, pub until: Option<String>,
    /// Caller-cited evidence: each id must resolve and belong to the scope (chat turns: the current session only).
    pub evidence_ids: Vec<String>,
    /// Ask Zeno session driving this proposal (set by code, never by the model): its recent user turns are attached.
    pub chat_session: Option<String>,
    /// Focused domain of the driving chat (canonical id or `all`; set by code). Absent → taken from the session file.
    pub focus: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ProposeSkillInput {
    pub scope: String, pub action: String, pub skill_id: String, pub title: String,
    pub content: String, pub reason: String, pub evidence_ids: Vec<String>, pub created_by: String,
}

#[derive(Clone, Debug)]
pub struct ProposeNoteEditInput {
    pub domain: String, pub path: String, pub mode: String, pub title: String,
    pub content: String, pub reason: String, pub created_by: String,
}

fn validate_skill_content(scope: &str, skill_id: &str, content: &str) -> Result<()> {
    if !has_frontmatter(content) { return Ok(()); }
    let parsed = skills::parse_skill_markdown("", "", true, content.trim())
        .ok_or("Skill 内容为空或 frontmatter 无法解析")?;
    if parsed.id != skill_id {
        let got = if parsed.id.is_empty() { "缺失/无效" } else { parsed.id.as_str() };
        return Err(format!("Skill frontmatter 的 id（{got}）必须与提案目标 skill_id（{skill_id}）一致"));
    }
    if scope != "global" && let Some(bad) = parsed.domains.iter().find(|d| d.as_str() != scope) {
        return Err(format!("Skill frontmatter 的 domains 含越界域「{bad}」：单域提案（{scope}）只能写 domains: [{scope}]"));
    }
    Ok(())
}

fn resolve_scope(root: &Path, raw: &str) -> Result<String> {
    match raw.trim() {
        "" | "global" | "all" => Ok("global".into()),
        t => Todos::new(root).lookup(t)?.ok_or_else(|| format!("unknown domain scope: {t}")),
    }
}

fn notify_created(root: &Path, doc: &EvolutionProposal) {
    let label = match doc.kind.as_str() {
        KIND_MEMORY_UPDATE => "记忆更新提案",
        KIND_NOTE_EDIT => "笔记修改提案",
        _ => "Skill 进化提案",
    };
    let _ = chat::append_main_event(root, MainEventInput {
        kind: "evolution_proposal".into(),
        domain: (doc.scope != "global").then(|| doc.scope.clone()),
        ref_id: Some(doc.id.clone()),
        title: format!("{label} · {}", doc.title),
        body: format!("{}\n\n{}\n（待审批：可在控制台「设置 → 记忆与技能」或飞书卡片一键批准）",
            doc.reason, doc.content.chars().take(240).collect::<String>()),
        proposal_ids: vec![],
    });
    bot::push_evolution_proposal(root, doc);
}

/// Submits a draft and notifies on creation; a merge only posts a main-session note (the original card stays, and its
/// one-click hash no longer matches, so it cannot approve the merged content). Also returns the ids of new ops that
/// did not fit a capped merge (`registry::submit`).
fn submit(root: &Path, draft: Draft, merge: Option<Merge>) -> Result<(EvolutionProposal, Submitted, Vec<String>)> {
    let (doc, how, deferred) = registry::submit(root, draft, merge)?;
    match how {
        Submitted::Created => notify_created(root, &doc),
        Submitted::Merged => { let _ = chat::append_main_event(root, MainEventInput {
            kind: "evolution_proposal".into(), domain: (doc.scope != "global").then(|| doc.scope.clone()),
            ref_id: Some(format!("{}:{}", doc.id, doc.content_hash)), title: format!("记忆提案新增条目 · {}", doc.title),
            body: format!("现共 {} 条待审，请在控制台逐条审阅。", doc.ops.len()), proposal_ids: vec![],
        }); }
        Submitted::Duplicate => {}
    }
    Ok((doc, how, deferred))
}

/// Memory op priority for capped merges (Conflict > Replace > Append > Archive > Touch).
fn memory_rank(payload: &Value) -> u8 { serde_json::from_value::<ReviewOp>(payload.clone()).map_or(0, |r| memory::dream::validate::rank(&r.op)) }

/// Submits reviewed memory ops (from `memory::review::prepare`) as one proposal. `merge_cap` merges them into the
/// pending proposal of the same scope / target / creator, keeping at most that many pending ops by memory priority
/// (used by nightly consolidation and the weekly checkup to avoid piling up). Also returns the payload ids
/// (`registry::op_id`) of `ops` that did not fit (not proposed this time).
#[allow(clippy::too_many_arguments)]
pub fn submit_memory_ops(
    root: &Path, scope: &str, target: &str, section: &str, title: &str, reason: &str, created_by: &str, ops: &[ReviewOp], merge_cap: Option<usize>,
) -> Result<(EvolutionProposal, Submitted, Vec<String>)> {
    let mut evidence_ids: Vec<String> = vec![];
    for id in ops.iter().flat_map(|o| o.op.evidence().iter().map(|e| e.src_id.clone())) { if !evidence_ids.contains(&id) { evidence_ids.push(id); } }
    let ops = ops.iter().map(|o| Ok(ProposalOp::new(serde_json::to_value(o).map_err(|e| e.to_string())?, review::preview(o)))).collect::<Result<Vec<_>>>()?;
    submit(root, Draft {
        kind: KIND_MEMORY_UPDATE.into(), scope: scope.into(), target: target.into(), section_or_skill: section.into(), title: title.into(),
        content: String::new(), reason: reason.into(), evidence_ids, created_by: created_by.into(), ops,
    }, merge_cap.map(|cap| Merge { cap, rank: memory_rank }))
}

/// Pool memory migration, proposals part: pending memory proposals naming the default pool's old domain memory become
/// global `memory` proposals (see `registry::retarget_pool_memory`). Returns their ids (dry run unless `apply`).
pub fn retarget_pool_memory_proposals(root: &Path, apply: bool) -> Result<Vec<String>> {
    registry::retarget_pool_memory(root, &|scope| memory::is_pool(root, scope), apply)
}

const CHECKUP_CREATOR: &str = "checkup";
/// Ops one pending checkup proposal may accumulate across weekly runs (merging beyond it drops the newest).
const CHECKUP_MAX_OPS: usize = 30;

/// Runs the memory checkup (W4). With `write`: ids are normalized, each domain's expired / duplicate lines (archive) and
/// over-budget entity groups (split into entity pages) are submitted as one proposal (merged into that domain's pending checkup proposal) and the report is saved. Archive ops the
/// owner already rejected in an earlier checkup proposal are not proposed again (unless the line changes).
pub fn run_memory_checkup(root: &Path, write: bool) -> Result<memory::CheckupReport> {
    let memory::checkup::Checkup { mut report, drafts } = memory::checkup::run(root, chrono::Local::now().date_naive(), write)?;
    if !write { return Ok(report); }
    let rejected: Vec<String> = list_all(root, None).into_iter().filter(|p| p.created_by == CHECKUP_CREATOR)
        .flat_map(|p| p.ops).filter(|o| o.status == OP_REJECTED).map(|o| o.id).collect();
    for mut d in drafts {
        d.ops.retain(|o| serde_json::to_value(o).is_ok_and(|v| !rejected.contains(&registry::op_id(&v))));
        if d.ops.is_empty() { continue; }
        let target = if d.scope == "global" { "memory" } else { "domain_memory" };
        let submitted = submit_memory_ops(root, &d.scope, target, "", "记忆体检：建议归档过期 / 重复条目或拆分实体页",
            "周度体检发现已过期或重复的条目（归档后不再注入，仍可检索并在记忆面板恢复），或域记忆超预算（把同一人物 / 项目的多条记忆拆到实体页，域文件只留一条索引）。",
            CHECKUP_CREATOR, &d.ops, Some(CHECKUP_MAX_OPS));
        match submitted {
            Ok((doc, how, _)) => report.proposals.push(memory::checkup::ProposalRef {
                scope: d.scope, ops: doc.ops.iter().filter(|o| o.status == OP_PENDING).count(), proposal_id: doc.id,
                status: match how { Submitted::Created => "created", Submitted::Merged => "merged", Submitted::Duplicate => "unchanged" }.into(),
            }),
            Err(e) => report.errors.push(format!("{}: {e}", d.scope)),
        }
    }
    memory::checkup::save(root, &report)?;
    Ok(report)
}

/// `POST /api/memory/checkup/run`: runs the checkup now and returns the saved report.
pub fn checkup_run_api(root: &Path) -> Result<Http> {
    Ok(match run_memory_checkup(root, true) {
        Ok(report) => (200, json!({"ok": true, "report": report})),
        Err(e) => crate::api::error(500, e),
    })
}

/// Fact text, kind and expiry from the input: params win over trailing `kind:` / `until:` tokens; default kind `fact`.
fn fact_parts(input: &ProposeMemoryInput) -> Result<(String, FactKind, Option<String>)> {
    let joined = fact_body(&input.content);
    let (body, meta) = memory::split_tokens(&joined);
    let text = memory::split_legacy_date(body).0.trim().to_string();
    let kind = match input.kind.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => FactKind::parse(k).ok_or_else(|| format!("kind 必须为 {} 之一", FactKind::ALL.map(FactKind::as_str).join(" | ")))?,
        None => meta.kind.unwrap_or(FactKind::Fact),
    };
    let until = input.until.as_deref().map(str::trim).filter(|u| !u.is_empty()).map(str::to_string).or(meta.until);
    Ok((text, kind, until))
}

/// Chat / MCP / workbench memory proposal: one Append op. Domain-scoped proposals always target that domain's memory
/// file. The default pool has no domain file: a proposal naming it is a global `memory` proposal (stored as
/// `global`). Explicit global targets (`memory` / `decisions` / `soul`) come only from chat, the pool's dream or todo
/// workbench sessions; never from a webhook-driven session; and must pass the global domain guard. A session focused on
/// (or bound to) one domain may only propose into it (or global). Evidence is the caller-cited ids plus the chat
/// session's recent user turns; the origin (`by:`) is computed from it by code.
pub fn propose_memory(root: &Path, input: ProposeMemoryInput) -> Result<(EvolutionProposal, bool)> {
    let mem_scope = memory::resolve_scope(root, &input.scope)?;
    let target = memory::proposal_target(&mem_scope, &input.target, &input.created_by, memory::is_pool(root, &input.scope))?.to_string();
    let session = input.chat_session.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let meta = session.and_then(|s| crate::evidence::chat_session_meta(root, s));
    let webhook = session.is_some_and(|s| s.starts_with("hook-")) || meta.as_ref().is_some_and(|m| m.webhook);
    if webhook && mem_scope == Scope::Global { return Err("Webhook 触发的会话不能提议全局记忆（memory / decisions / soul）".into()); }
    let focus = input.focus.as_deref().map(str::trim).filter(|f| !f.is_empty()).map(str::to_string).or_else(|| meta.map(|m| m.domain));
    memory::check_focus(&mem_scope, focus.as_deref())?;
    let scope = match &mem_scope { Scope::Global => "global".to_string(), Scope::Domain(d) => d.clone() };
    let (text, kind, until) = fact_parts(&input)?;
    if text.is_empty() { return Err("content 不能为空".into()); }
    let section: String = match input.section.trim() { "" => kind.section().into(), s => s.into() };
    let title = match sanitize_title(&input.title) { t if t.is_empty() => sanitize_title(&format!("更新 {section}")), t => t };
    // The fact text itself is guarded, redacted and duplicate-checked by `review::prepare`.
    crate::domain_guard::enforce(root, "memory", &scope, &[&title, &section])?;
    let mut evidence = review::cited_evidence(root, &mem_scope, &input.evidence_ids, session)?;
    for e in session.map(|s| review::chat_evidence(root, &mem_scope, s)).unwrap_or_default() {
        if !evidence.iter().any(|x| x.src_id == e.src_id) { evidence.push(e); }
    }
    let ops = review::prepare(root, &mem_scope, &target, vec![MemoryOp::Append { kind, text, until, evidence }])?;
    let (doc, how, _) = submit_memory_ops(root, &scope, &target, &section, &title, &input.reason, &input.created_by, &ops, None)?;
    Ok((doc, how == Submitted::Duplicate))
}

pub fn propose_skill(root: &Path, input: ProposeSkillInput) -> Result<(EvolutionProposal, bool)> {
    let scope = resolve_scope(root, &input.scope)?;
    let action = input.action.trim().to_string();
    if !matches!(action.as_str(), "create" | "update" | "rule_hint") {
        return Err("action 必须为 create | update | rule_hint".into());
    }
    let skill_id = input.skill_id.trim().to_lowercase();
    if !skills::valid_skill_id(&skill_id) {
        return Err("skill_id 格式无效（2-48 位小写字母、数字、- 或 _）".into());
    }
    let content = input.content.trim().to_string();
    if content.is_empty() { return Err("content 不能为空".into()); }
    validate_skill_content(&scope, &skill_id, &content)?;
    let title = match sanitize_title(&input.title) { t if t.is_empty() => format!("Skill: {skill_id}"), t => t };
    if input.created_by != "feedback_loop" {
        crate::domain_guard::enforce(root, "skill", &scope, &[&title, &content])?;
    }
    let (doc, how, _) = submit(root, Draft {
        kind: KIND_SKILL_EVOLUTION.into(), scope, target: action, section_or_skill: skill_id, title, content,
        reason: input.reason, evidence_ids: input.evidence_ids, created_by: input.created_by, ops: vec![],
    }, None)?;
    Ok((doc, how == Submitted::Duplicate))
}

/// Proposes editing (`append` or `replace`) an existing note in a domain's Obsidian vault.
/// Always requires explicit owner approval; stores the base file hash + unified diff in `ops[0].payload`.
pub fn propose_note_edit(root: &Path, input: ProposeNoteEditInput) -> Result<(EvolutionProposal, bool)> {
    let (domain, payload) = crate::notes::prepare_edit_payload(root, &input.domain, &input.path, &input.mode, &input.content)?;
    let title = if input.title.trim().is_empty() {
        format!("{} · {}", if payload.mode == "append" { "追加笔记" } else { "改写笔记" }, payload.path)
    } else {
        input.title.trim().chars().take(80).collect()
    };
    let summary = payload.diff.clone();
    let op = ProposalOp::new(serde_json::to_value(&payload).map_err(|e| e.to_string())?, summary);
    let (doc, how, _) = submit(root, Draft {
        kind: KIND_NOTE_EDIT.into(),
        scope: domain,
        target: payload.mode,
        section_or_skill: payload.path,
        title,
        content: payload.diff,
        reason: input.reason,
        evidence_ids: vec![],
        created_by: input.created_by,
        ops: vec![op],
    }, None)?;
    Ok((doc, how == Submitted::Duplicate))
}

fn fact_body(raw: &str) -> String {
    let parts: Vec<_> = raw.lines().filter_map(|l| {
        let t = l.trim();
        let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")).unwrap_or(t).trim();
        let stripped = t.strip_prefix('[').and_then(|r| {
            let end = r.find(']')?;
            ((1..=32).contains(&end) && !r[end + 1..].starts_with('(') && util::valid_store_id(&r[..end]))
                .then(|| r[end + 1..].trim_start())
        }).unwrap_or(t);
        let c = stripped.trim().trim_end_matches(['，', ',', '；', ';', '、']);
        (!c.is_empty()).then(|| c.to_string())
    }).collect();
    parts.join("；").trim_end().into()
}

fn apply_skill(root: &Path, doc: &EvolutionProposal) -> Result<String> {
    if !skills::valid_skill_id(&doc.section_or_skill) { return Err("skill_id 格式无效".into()); }
    let rel = format!("skills/local/{}/SKILL.md", doc.section_or_skill);
    let _tlock = Lock::acquire(root, &format!("evolution-target-{}.lock", util::sha256(&rel, 16)))?;
    let path = root.join(&rel);
    validate_skill_content(&doc.scope, &doc.section_or_skill, &doc.content)?;
    if path.is_file() && let Ok(b) = util::read(&path) { let _ = util::backup(root, "evolution-skill", &b); }
    let body = doc.content.trim();
    let next = if has_frontmatter(body) { format!("{body}\n") } else {
        let doms = if doc.scope == "global" { "[\"*\"]".into() } else { format!("[\"{}\"]", doc.scope) };
        let mode = if doc.target == "rule_hint" { "triage" } else { "all" };
        format!("---\nid: {}\ntitle: {}\ndomains: {doms}\nmode: {mode}\n---\n\n{body}\n", doc.section_or_skill, sanitize_title(&doc.title))
    };
    util::atomic_write(&path, next.as_bytes())?;
    Ok(rel)
}

fn err_doc(code: u16, msg: impl Into<String>, doc: &EvolutionProposal) -> Http {
    (code, json!({"ok": false, "error": msg.into(), "proposal": doc}))
}

fn load_locked(root: &Path, body: &Value) -> Result<std::result::Result<(Lock, EvolutionProposal), Http>> {
    let id = s(&body["id"]).trim().to_string();
    if !valid_id(&id) { return Ok(Err(crate::api::error(400, "proposal id 格式无效"))); }
    Ok(registry::load_locked(root, &id)?.ok_or((404, json!({"ok": false, "error": "提案不存在"}))))
}

/// Indices of the ops a request targets: `op_ids` (each must exist and still be pending) or, when absent, every
/// pending op.
fn selected_ops(doc: &EvolutionProposal, body: &Value) -> std::result::Result<Vec<usize>, Http> {
    let Some(raw) = body.get("op_ids").filter(|v| !v.is_null()) else {
        return Ok(doc.ops.iter().enumerate().filter(|(_, o)| o.status == OP_PENDING).map(|(i, _)| i).collect());
    };
    let ids: Vec<String> = raw.as_array().ok_or_else(|| err_doc(400, "op_ids 必须为字符串数组", doc))?.iter().map(s).collect();
    if ids.is_empty() { return Err(err_doc(400, "op_ids 不能为空数组", doc)); }
    ids.iter().map(|id| {
        let i = doc.ops.iter().position(|o| o.id == *id).ok_or_else(|| err_doc(400, format!("提案中没有条目 {id}"), doc))?;
        if doc.ops[i].status != OP_PENDING { return Err(err_doc(409, format!("条目 {id} 已处理（{}）", doc.ops[i].status), doc)); }
        Ok(i)
    }).collect()
}

pub fn list_api(root: &Path, status: Option<&str>) -> Result<Http> {
    Ok((200, json!({"ok": true, "proposals": list_all(root, status)})))
}

/// Approves a proposal (body: `id`, `confirm: true`, the reviewed `content_hash`, optional `op_ids` for memory ops;
/// absent = every pending op). Memory ops are applied one by one: stale ones are marked and skipped.
pub fn approve_api(root: &Path, body: &Value) -> Result<Http> {
    if body["confirm"] != true { return Ok(crate::api::error(400, "必须显式传入 confirm: true")); }
    let (lock, mut doc) = match load_locked(root, body)? { Ok(p) => p, Err(h) => return Ok(h) };
    if doc.status != STATUS_PENDING {
        return Ok(err_doc(409, format!("提案状态为 {}，无法重复批准", doc.status), &doc));
    }
    let expected = s(&body["content_hash"]).trim().to_string();
    if expected.is_empty() { return Ok(crate::api::error(400, "必须传入审阅时看到的 content_hash")); }
    if !registry::intact(&doc) {
        return Ok(err_doc(409, "提案内容与其哈希不一致（文件被改动或为旧版提案），请驳回后重新生成", &doc));
    }
    if expected != doc.content_hash { return Ok(err_doc(409, "提案内容已变化，请刷新后再批准", &doc)); }
    let (applied_rel, results) = match doc.kind.as_str() {
        KIND_MEMORY_UPDATE => match approve_memory(root, &mut doc, body)? {
            Ok(r) => {
                // The default pool's Obsidian memory view mirrors its part of the global layer.
                let view = if doc.scope == "global" { memory::pool_id(root) } else { Some(doc.scope.clone()) };
                if let Some(d) = view { let _ = crate::notes::sync_domain_memory_view(root, &d); }
                r
            }
            Err(h) => return Ok(h),
        },
        KIND_SKILL_EVOLUTION => match apply_skill(root, &doc) {
            Ok(rel) => { doc.status = STATUS_APPROVED.into(); (rel, vec![]) }
            Err(e) => return Ok(err_doc(400, e, &doc)),
        },
        KIND_NOTE_EDIT => {
            let Some(op) = doc.ops.first() else {
                return Ok(err_doc(400, "笔记修改提案缺少变更载荷", &doc));
            };
            match crate::notes::apply_approved_edit(root, &doc.scope, &op.payload) {
                Ok(rel) => {
                    doc.ops[0].status = OP_APPROVED.into();
                    doc.status = STATUS_APPROVED.into();
                    let _ = crate::search::sync_index_force_notes(root);
                    (rel, vec![])
                }
                Err(crate::notes::NoteEditError::Stale(e)) => {
                    doc.ops[0].status = OP_STALE.into();
                    doc.ops[0].note = e.clone();
                    doc.status = STATUS_REJECTED.into();
                    doc.updated_at = util::iso_now();
                    let _ = registry::save(root, &doc);
                    return Ok(err_doc(409, e, &doc));
                }
                Err(crate::notes::NoteEditError::Other(e)) => {
                    return Ok(err_doc(400, e, &doc));
                }
            }
        }
        other => return Ok(err_doc(400, format!("未知 evolution kind: {other}"), &doc)),
    };
    let now = util::iso_now();
    (doc.applied_path, doc.applied_at, doc.updated_at) = (Some(applied_rel.clone()), Some(now.clone()), now);
    registry::save(root, &doc)?;
    drop(lock);
    let _ = chat::append_main_event(root, MainEventInput {
        kind: "evolution_applied".into(), domain: (doc.scope != "global").then(|| doc.scope.clone()),
        ref_id: Some(format!("applied:{}:{}", doc.id, doc.updated_at)), title: format!("已批准落盘 · {}", doc.title),
        body: format!("已写入 `{applied_rel}`"), proposal_ids: vec![],
    });
    Ok((200, json!({"ok": true, "proposal": doc, "applied_path": applied_rel, "results": results})))
}

/// Applies the selected memory ops; `Err(http)` when nothing could be written (the doc is still saved with any
/// stale / rejected marks so the console shows why).
fn approve_memory(root: &Path, doc: &mut EvolutionProposal, body: &Value) -> Result<std::result::Result<(String, Vec<review::OpResult>), Http>> {
    if doc.scope != "global" && doc.target != "domain_memory" { return Ok(Err(err_doc(400, "域提案只能写入该域记忆", doc))); }
    let legacy = doc.ops.is_empty();
    let picked: Vec<(String, ReviewOp)> = if legacy {
        vec![("legacy".into(), review::legacy_op(&doc.content))]
    } else {
        let idx = match selected_ops(doc, body) { Ok(i) => i, Err(h) => return Ok(Err(h)) };
        let mut out = vec![];
        for i in idx {
            match serde_json::from_value::<ReviewOp>(doc.ops[i].payload.clone()) {
                Ok(op) => out.push((doc.ops[i].id.clone(), op)),
                Err(e) => return Ok(Err(err_doc(409, format!("条目 {} 无法解析：{e}", doc.ops[i].id), doc))),
            }
        }
        out
    };
    // Global targets are guarded again at approval: the strict term list may have changed since the draft. Only the
    // selected ops are checked; a hit (or a guard that cannot run) refuses the whole request and marks nothing.
    if doc.scope == "global" {
        let section = doc.section_or_skill.clone();
        let texts: Vec<&str> = picked.iter().flat_map(|(_, r)| review::written_texts(&r.op)).chain(std::iter::once(section.as_str())).collect();
        match crate::domain_guard::check(root, "global", &texts) {
            Err(e) => return Ok(Err(err_doc(400, e, doc))),
            Ok(hits) if !hits.is_empty() => {
                crate::domain_guard::log_refusal(root, "memory_approve", "global", &hits);
                let msg = crate::i18n::t(root, "err.memory_approve_guard", &[("hits", &crate::domain_guard::describe_hits(root, &hits))]);
                return Ok(Err(err_doc(409, msg, doc)));
            }
            Ok(_) => {}
        }
    }
    let report = match review::apply(root, &doc.scope, &doc.target, &doc.section_or_skill, &picked) {
        Ok(r) => r,
        Err(e) => return Ok(Err(err_doc(400, e, doc))),
    };
    let applied = report.results.iter().any(|r| r.outcome == Outcome::Approved);
    if legacy {
        if !applied { return Ok(Err(err_doc(409, report.results.first().map_or_else(String::new, |r| r.note.clone()), doc))); }
        doc.status = STATUS_APPROVED.into();
    } else {
        for r in &report.results {
            let Some(op) = doc.ops.iter_mut().find(|o| o.id == r.op_id) else { continue };
            op.status = match r.outcome { Outcome::Approved => OP_APPROVED, Outcome::Stale => OP_STALE, Outcome::Rejected => OP_REJECTED }.into();
            op.note = r.note.clone();
        }
        registry::settle(doc);
        if !applied {
            doc.updated_at = util::iso_now();
            registry::save(root, doc)?;
            let notes = report.results.iter().map(|r| r.note.as_str()).collect::<Vec<_>>().join("；");
            return Ok(Err(err_doc(409, format!("所选条目均未写入：{notes}"), doc)));
        }
    }
    Ok(Ok((report.path, report.results)))
}

/// Rejects a pending proposal, or only the given `op_ids` of a memory proposal (absent = every pending op).
pub fn reject_api(root: &Path, body: &Value) -> Result<Http> {
    let (_lock, mut doc) = match load_locked(root, body)? { Ok(p) => p, Err(h) => return Ok(h) };
    if doc.status == STATUS_PENDING {
        if doc.ops.is_empty() {
            doc.status = STATUS_REJECTED.into();
        } else {
            let idx = match selected_ops(&doc, body) { Ok(i) => i, Err(h) => return Ok(h) };
            for i in idx { doc.ops[i].status = OP_REJECTED.into(); }
            registry::settle(&mut doc);
        }
        doc.updated_at = util::iso_now();
        registry::save(root, &doc)?;
    }
    Ok((200, json!({"ok": true, "proposal": doc})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use registry::{MAX_EVOLUTION_PROPOSALS, STATUS_PARTIAL, dir, rehash, save};
    use std::fs;

    /// All-view desktop chat whose owner turn backs the test proposals.
    const OWNER: &str = "s_owner01";
    const OWNER_TEXT: &str = "这是主人在对话里亲口交代的话";
    fn owned(root: tempfile::TempDir) -> tempfile::TempDir { crate::evidence::tests::owner_turn(root.path(), OWNER, OWNER_TEXT); root }
    /// Default pool `personal` plus a strict `work` domain (which keeps its own domain file).
    fn work_root() -> tempfile::TempDir {
        owned(crate::testkit::root_with_domains(json!([
            {"id": "personal", "label": "Personal", "is_default": true},
            {"id": "work", "label": "Work", "isolation": "strict"}
        ])))
    }
    fn mem_in(scope: &str, target: &str, content: &str) -> ProposeMemoryInput {
        ProposeMemoryInput { scope: scope.into(), target: target.into(), content: content.into(), created_by: "chat".into(), chat_session: Some(OWNER.into()), ..Default::default() }
    }
    fn skill_in(scope: &str, id: &str, title: &str, content: &str) -> ProposeSkillInput {
        ProposeSkillInput {
            scope: scope.into(), action: "create".into(), skill_id: id.into(), title: title.into(),
            content: content.into(), reason: "".into(), evidence_ids: vec![], created_by: "test".into(),
        }
    }
    fn approve_ok(r: &Path, p: &EvolutionProposal) -> Http {
        approve_api(r, &json!({"id": p.id, "confirm": true, "content_hash": p.content_hash})).unwrap()
    }
    fn append(kind: FactKind, text: &str) -> MemoryOp {
        MemoryOp::Append { kind, text: text.into(), until: None, evidence: vec![memory::EvidenceRef { src_id: crate::evidence::chat_evidence_id(OWNER, OWNER_TEXT), excerpt: String::new() }] }
    }

    #[test]
    fn memory_and_skill_proposals_require_approval_and_write_safely() {
        let root = owned(util::test_root());
        let mut inp = mem_in("personal", "domain_memory", "- 周末偏好浅烘手冲豆");
        inp.title = "咖啡偏好".into();
        let (mem, dup) = propose_memory(root.path(), inp).unwrap();
        let global = || util::read_text(&root.path().join(memory::target_rel(root.path(), "memory", "global").unwrap())).unwrap_or_default();
        assert!(!dup && mem.status == "pending_approval" && global().is_empty());
        // The default pool has no domain memory: its proposal is a global `memory` proposal.
        assert_eq!((mem.scope.as_str(), mem.target.as_str()), ("global", "memory"));
        assert_eq!((mem.ops.len(), mem.content.as_str()), (1, "- 周末偏好浅烘手冲豆 `kind:fact` `by:owner`"));
        assert_eq!((approve_api(root.path(), &json!({"id": mem.id})).unwrap().0, approve_ok(root.path(), &mem).0), (400, 200));
        let written = global();
        assert!(written.contains("## 事实\n\n- 周末偏好浅烘手冲豆 `mem:") && written.contains("`kind:fact` `by:owner`"), "{written}");
        assert!(!root.path().join("memory/domains/personal.md").exists(), "no pool domain file is ever created");
        let done = read(root.path(), &mem.id).unwrap().unwrap();
        assert_eq!((done.status.as_str(), done.ops[0].status.as_str()), ("approved", "approved"));

        let (sk, _) = propose_skill(root.path(), skill_in("personal", "weekly-budget", "周度预算核对",
            "---\nid: weekly-budget\ntitle: 周度预算核对\ndomains: [personal]\ntriggers: [预算, 记账]\nmode: chat\n---\n核对本周账单并提醒大额支出。")).unwrap();
        assert_eq!(approve_ok(root.path(), &sk).0, 200);
        let hits = skills::match_skills(root.path(), "personal", "chat", "看看这周预算", 2);
        assert!(hits.len() == 1 && hits[0].id == "weekly-budget");
    }

    #[test]
    fn chat_proposals_attach_session_turns_and_origin_gates_kinds() {
        let root = owned(util::test_root());
        let r = root.path();
        util::write_json(&r.join("state/chat_sessions/s_chat01.json"), &json!({"id": "s_chat01", "domain": "personal", "messages": [
            {"role": "user", "content": "我不喝咖啡，只喝茶", "at": "2026-12-08T10:00:00+08:00"},
            {"role": "assistant", "content": "好的", "at": "2026-12-08T10:00:01+08:00"},
        ]})).unwrap();
        let pref = |session: Option<&str>| propose_memory(r, ProposeMemoryInput { kind: Some("pref".into()), chat_session: session.map(str::to_string), ..mem_in("personal", "domain_memory", "主人不喝咖啡只喝茶") });
        assert_eq!(pref(None).unwrap_err(), review::NO_EVIDENCE, "no session → no evidence → nothing to propose");
        let _turn = crate::evidence::begin_chat_turn(r, "s_chat01", "personal", "desktop", "记一下我的偏好").unwrap();
        let (p, _) = pref(Some("s_chat01")).unwrap();
        let op: ReviewOp = serde_json::from_value(p.ops[0].payload.clone()).unwrap();
        assert_eq!(op.by, Some(memory::Origin::Owner));
        let srcs: Vec<&str> = op.op.evidence().iter().map(|e| e.src_id.as_str()).collect();
        assert_eq!(srcs, vec![crate::evidence::chat_evidence_id("s_chat01", "记一下我的偏好"), crate::evidence::chat_evidence_id("s_chat01", "我不喝咖啡，只喝茶")]);
        assert_eq!(p.evidence_ids.len(), 2);
        assert_eq!(op.op.evidence()[1].excerpt, "我不喝咖啡，只喝茶");
        assert!(p.content.contains("`kind:pref` `by:owner`"));
        // Kind / until params win over trailing tokens; tokens still work for robustness.
        let (t, _) = propose_memory(r, ProposeMemoryInput { until: Some("2099-01-31".into()), ..mem_in("personal", "domain_memory", "体检复查安排在月底 `kind:commit`") }).unwrap();
        assert!(t.content.starts_with("- 体检复查安排在月底 `kind:commit` `until:2099-01-31`"), "{}", t.content);
        assert!(propose_memory(r, ProposeMemoryInput { kind: Some("alien".into()), ..mem_in("personal", "domain_memory", "x") }).unwrap_err().contains("kind 必须为"));
        // Cited ids must resolve and belong to the scope.
        assert!(propose_memory(r, ProposeMemoryInput { evidence_ids: vec!["wx3:missing".into()], ..mem_in("personal", "domain_memory", "某人负责某事") }).unwrap_err().contains("无法在原始记录中找到"));
    }

    #[test]
    fn memory_proposals_write_v2_lines_and_reject_near_duplicates() {
        let root = owned(util::test_root());
        let (p, _) = propose_memory(root.path(), mem_in("global", "memory", "- [company] 不喝咖啡，\n  只喝茶（2026-12-01）")).unwrap();
        assert!(matches!(&serde_json::from_value::<ReviewOp>(p.ops[0].payload.clone()).unwrap().op, MemoryOp::Append { text, .. } if text == "不喝咖啡；只喝茶"));
        assert_eq!(approve_ok(root.path(), &p).0, 200);
        let mem = util::read_text(&root.path().join("memory/MEMORY.md")).unwrap();
        assert!(mem.starts_with("# Zeno 长期记忆\n") && mem.contains("- 不喝咖啡；只喝茶 `mem:") && mem.contains("`kind:fact` `by:owner` `src:chat:s_owner01:"), "{mem}");
        assert!(memory::relevant(root.path(), None, "不喝咖啡 只喝茶", 3).iter().any(|f| f.domain == "all"));
        assert!(propose_memory(root.path(), mem_in("global", "memory", "**不喝咖啡 只喝茶**（2025-01-01）")).unwrap_err().starts_with("已存在相似记忆（mem:"));
        assert!(propose_memory(root.path(), mem_in("personal", "domain_memory", "不喝咖啡；只喝茶")).is_err());
    }

    #[test]
    fn memory_and_skill_proposals_respect_domain_markers() {
        let root = owned(crate::domain_guard::tests::guard_root());
        let r = root.path();
        let err = propose_memory(r, mem_in("global", "memory", "Acme 发版放在周三晚上")).unwrap_err();
        assert!(err.contains("scope") && err.contains("`work`"));
        assert!(propose_memory(r, mem_in("work", "domain_memory", "Acme 发版放在周三晚上")).is_ok());
        assert!(propose_memory(r, mem_in("work", "domain_memory", "Sidekick 的底价规则")).unwrap_err().contains("Sidekick"));
        let mut titled = mem_in("personal", "memory", "周三发版");
        titled.title = "徒步小分队约定".into();
        assert!(propose_memory(r, titled).unwrap_err().contains("徒步小分队"));
        let sk = |by: &str| ProposeSkillInput { created_by: by.into(), ..skill_in("work", "tuning", "", "---\nid: tuning\ndomains: [work]\n---\n参考 Sidekick 群的规则") };
        assert!(propose_skill(r, sk("chat")).unwrap_err().contains("Sidekick") && propose_skill(r, sk("feedback_loop")).is_ok());
        assert_eq!(util::jsonl(&r.join("state/domain_guard.jsonl")).len(), 4);
    }

    #[test]
    fn global_approval_reruns_the_domain_guard() {
        let root = owned(crate::domain_guard::tests::guard_root());
        let r = root.path();
        let global = || util::read_text(&r.join(memory::target_rel(r, "memory", "global").unwrap())).unwrap_or_default();
        let (p, _) = propose_memory(r, mem_in("global", "memory", "周三晚上统一发版")).unwrap();
        // The strict term list grows after drafting: the owner's click is refused, nothing is written, the doc stays pending.
        util::write_json(&r.join(crate::domain_guard::CONFIG_FILE), &json!({"extra_terms": {"side": ["统一发版"]}})).unwrap();
        let (code, body) = approve_ok(r, &p);
        let err = body["error"].as_str().unwrap_or_default();
        assert!(code == 409 && err.contains("Sidekick") && err.contains("统一发版"), "{code} {body}");
        assert!(!global().contains("统一发版"));
        let still = read(r, &p.id).unwrap().unwrap();
        assert!(still.status == STATUS_PENDING && still.ops.iter().all(|o| o.status == OP_PENDING));
        assert!(util::jsonl(&r.join("state/domain_guard.jsonl")).iter().any(|row| row["artifact"] == "memory_approve" && row["term"] == "统一发版"));
        // A guard that cannot run refuses too (fail closed).
        std::fs::write(r.join(crate::domain_guard::CONFIG_FILE), "{").unwrap();
        let (code, body) = approve_ok(r, &p);
        assert!(code == 400 && body["error"].as_str().is_some_and(|e| e.contains(crate::domain_guard::CONFIG_FILE)), "{code} {body}");
        // Fixed and clean again: approves.
        std::fs::remove_file(r.join(crate::domain_guard::CONFIG_FILE)).unwrap();
        assert_eq!(approve_ok(r, &p).0, 200);
        assert!(global().contains("周三晚上统一发版"));
        // Domain-scoped proposals are not re-checked against the global layer.
        let (d, _) = propose_memory(r, mem_in("work", "domain_memory", "Acme 周会改到周四")).unwrap();
        assert_eq!(approve_ok(r, &d).0, 200);
    }

    #[test]
    fn approve_requires_client_hash_and_untampered_doc() {
        let root = owned(util::test_root());
        let (p, _) = propose_memory(root.path(), mem_in("global", "memory", "- 原始内容")).unwrap();
        assert_eq!(approve_api(root.path(), &json!({"id": p.id, "confirm": true})).unwrap().0, 400);
        assert_eq!(approve_api(root.path(), &json!({"id": p.id, "confirm": true, "content_hash": "deadbeef"})).unwrap().0, 409);
        let mut tampered = read(root.path(), &p.id).unwrap().unwrap();
        tampered.ops[0].payload["op"]["text"] = json!("被篡改的内容");
        save(root.path(), &tampered).unwrap();
        assert!(approve_ok(root.path(), &p).0 == 409 && !root.path().join("memory/MEMORY.md").exists());
        // Re-hashing the payload is not enough: op ids are bound to their payloads too.
        rehash(&mut tampered);
        save(root.path(), &tampered).unwrap();
        assert_eq!(approve_ok(root.path(), &tampered).0, 409);
    }

    #[test]
    fn per_op_approval_partial_stale_and_reject() {
        let root = work_root();
        let r = root.path();
        let scope = Scope::Domain("work".into());
        let ops = review::prepare(r, &scope, "domain_memory", vec![append(FactKind::Person, "张三是邻居"), append(FactKind::Fact, "小区周三停水"), append(FactKind::Project, "装修项目年底完工")]).unwrap();
        let (p, how, _) = submit_memory_ops(r, "work", "domain_memory", "", "三条", "", "dream", &ops, Some(3)).unwrap();
        assert_eq!((how, p.ops.len()), (Submitted::Created, 3));
        let hash = p.content_hash.clone();
        let call = |op_ids: Value| approve_api(r, &json!({"id": p.id, "confirm": true, "content_hash": hash, "op_ids": op_ids})).unwrap();
        assert_eq!(call(json!(["nope"])).0, 400);
        assert_eq!(call(json!([])).0, 400);
        let (code, out) = call(json!([p.ops[0].id]));
        assert_eq!((code, out["proposal"]["status"].as_str()), (200, Some("pending_approval")));
        let file = memory::read_domain_raw(r, "work");
        assert!(file.contains("张三是邻居") && !file.contains("停水") && !file.contains("装修"), "only the ticked op is written");
        assert_eq!(call(json!([p.ops[0].id])).0, 409, "already approved");
        // Owner rejects one op; the last op goes stale because a near-duplicate appeared meanwhile.
        assert_eq!(reject_api(r, &json!({"id": p.id, "op_ids": [p.ops[1].id]})).unwrap().0, 200);
        util::atomic_write(&r.join("memory/domains/work.md"), format!("{file}\n- 装修项目年底完工\n").as_bytes()).unwrap();
        let (code, out) = call(Value::Null);
        assert_eq!(code, 409, "{out}");
        let doc = read(r, &p.id).unwrap().unwrap();
        assert_eq!(doc.ops.iter().map(|o| o.status.as_str()).collect::<Vec<_>>(), vec!["approved", "rejected", "stale"]);
        assert_eq!(doc.status, STATUS_PARTIAL);
        assert!(doc.ops[2].note.contains("相似"));
        assert_eq!(list_api(r, None).unwrap().1["proposals"][0]["ops"][0]["payload"]["op"]["kind"], "person");
    }

    #[test]
    fn stale_replace_after_text_change_and_touch_keeps_it_valid() {
        let root = work_root();
        let r = root.path();
        let scope = Scope::Domain("work".into());
        util::atomic_write(&r.join("memory/domains/work.md"), "# P\n\n## 人物\n\n- 李四是同学 `mem:0a0b0c0d` `kind:person` `by:legacy` `seen:2026-01-01`\n".as_bytes()).unwrap();
        let base = memory::FactKind::Person;
        let hash = crate::util::sha256(format!("{}|{}", base.as_str(), "李四是同学"), 16);
        let replace = review::prepare(r, &scope, "domain_memory", vec![MemoryOp::Replace { id: "0a0b0c0d".into(), base_text_hash: hash.clone(), text: "李四是大学同学".into(), evidence: vec![], reason: "".into() }]).unwrap();
        let touch = review::prepare(r, &scope, "domain_memory", vec![MemoryOp::Touch { id: "0a0b0c0d".into(), seen: "2026-12-08".into(), add_src: vec![] }]).unwrap();
        let (pr, _, _) = submit_memory_ops(r, "work", "domain_memory", "", "改写", "", "dream", &replace, None).unwrap();
        let (pt, _, _) = submit_memory_ops(r, "work", "domain_memory", "", "刷新", "", "dream_touch", &touch, None).unwrap();
        assert_eq!(approve_ok(r, &pt).0, 200);
        assert!(memory::read_domain_raw(r, "work").contains("`seen:2026-12-08`"));
        assert_eq!(approve_ok(r, &pr).0, 200, "metadata refresh does not stale a pending Replace");
        assert!(memory::read_domain_raw(r, "work").contains("- 李四是大学同学 `mem:0a0b0c0d` `kind:person` `by:inbound`"));
        let (again, _, _) = submit_memory_ops(r, "work", "domain_memory", "", "改写", "", "dream2", &replace, None).unwrap();
        let (code, _) = approve_ok(r, &again);
        let doc = read(r, &again.id).unwrap().unwrap();
        assert_eq!((code, doc.ops[0].status.as_str(), doc.status.as_str()), (409, "stale", "rejected"));
        assert!(doc.ops[0].note.contains("正文已变化"));
    }

    #[test]
    fn legacy_single_content_proposals_still_approve() {
        let root = owned(util::test_root());
        let r = root.path();
        let mut doc: EvolutionProposal = serde_json::from_value(json!({
            "id": "evo_legacy0001", "kind": KIND_MEMORY_UPDATE, "scope": "global", "title": "旧提案", "reason": "", "target": "memory",
            "section_or_skill": "日常沉淀", "content": "- [all] 喜欢简洁回复 `kind:pref`", "status": "pending_approval",
            "content_hash": "", "created_by": "chat", "created_at": "2026-12-01T00:00:00+08:00", "updated_at": "2026-12-01T00:00:00+08:00"
        })).unwrap();
        rehash(&mut doc);
        save(r, &doc).unwrap();
        assert_eq!(approve_ok(r, &doc).0, 200);
        let mem = util::read_text(&r.join("memory/MEMORY.md")).unwrap();
        assert!(mem.contains("## 日常沉淀\n\n- 喜欢简洁回复 `mem:") && mem.contains("`kind:pref` `by:legacy`"), "{mem}");
        assert_eq!(read(r, &doc.id).unwrap().unwrap().status, "approved");
        let mut rej = doc.clone();
        (rej.id, rej.content) = ("evo_legacy0002".into(), "- [all] 另一条".into());
        rehash(&mut rej);
        save(r, &rej).unwrap();
        assert_eq!(reject_api(r, &json!({"id": rej.id})).unwrap().1["proposal"]["status"], "rejected");
    }

    #[test]
    fn skill_frontmatter_must_match_id_and_scope() {
        let root = owned(util::test_root());
        for bad in ["---\nid: other\ndomains: [personal]\n---\nbody", "---\nid: budget\ndomains: [\"*\"]\n---\nbody",
            "---\nid: budget\n---\nbody", "---\nid: budget\ndomains: [personal]\nbody"] {
            assert!(propose_skill(root.path(), skill_in("personal", "budget", "", bad)).is_err());
        }
        let (ok, _) = propose_skill(root.path(), skill_in("personal", "budget", "", "---\nid: budget\ndomains: [personal]\n---\nbody")).unwrap();
        assert!(propose_skill(root.path(), skill_in("global", "shared", "", "---\nid: shared\ndomains: [\"*\"]\n---\nbody")).is_ok());
        let mut doc = read(root.path(), &ok.id).unwrap().unwrap();
        doc.content = "---\nid: budget\ndomains: [personal, work]\n---\nbody".into();
        rehash(&mut doc);
        save(root.path(), &doc).unwrap();
        assert!(approve_ok(root.path(), &doc).0 == 400 && !root.path().join("skills/local/budget/SKILL.md").exists());
    }

    #[test]
    fn generated_frontmatter_title_is_single_line_and_bound_to_hash() {
        let root = owned(util::test_root());
        let (p, _) = propose_skill(root.path(), skill_in("personal", "notes", "标题\ndomains: [\"*\"]\r\nx", "记录要点")).unwrap();
        assert!(!p.title.contains('\n') && !p.title.contains('\r'));
        let mut edited = p.clone();
        edited.title = "另一个标题".into();
        rehash(&mut edited);
        assert!(edited.content_hash != p.content_hash && approve_ok(root.path(), &p).0 == 200);
        let written = util::read_text(&root.path().join("skills/local/notes/SKILL.md")).unwrap();
        assert_eq!(written.lines().take_while(|l| !l.is_empty()).filter(|l| l.starts_with("domains:")).count(), 1);
        assert!(written.contains("domains: [\"personal\"]"));
    }

    #[test]
    fn concurrent_approvals_to_same_target_keep_all_updates() {
        let root = owned(util::test_root());
        let docs: Vec<_> = (0..6).map(|i| propose_memory(root.path(), mem_in("global", "memory", &format!("- 并发条目 {i}"))).unwrap().0).collect();
        std::thread::scope(|s| {
            for doc in &docs { let r = root.path(); s.spawn(move || assert_eq!(approve_ok(r, doc).0, 200)); }
        });
        let mem = util::read_text(&root.path().join("memory/MEMORY.md")).unwrap();
        for i in 0..6 { assert!(mem.contains(&format!("并发条目 {i}")), "{mem}"); }
    }

    #[test]
    fn domain_scoped_proposals_force_domain_file_and_global_is_chat_only() {
        let root = owned(crate::testkit::root_with_domains(json!([
            {"id": "personal", "label": "Personal", "is_default": true},
            {"id": "studio", "label": "Studio", "aliases": ["side"], "isolation": "strict"}
        ])));
        let r = root.path();
        for t in ["memory", "decisions", "soul"] {
            let (p, _) = propose_memory(r, mem_in("side", t, &format!("报价规则 {t}"))).unwrap();
            assert_eq!((p.scope.as_str(), p.target.as_str()), ("studio", "domain_memory"));
        }
        let (p, _) = propose_memory(r, mem_in("studio", "memory", "售前统一走工单")).unwrap();
        assert!(approve_ok(r, &p).0 == 200 && memory::read_domain_raw(r, "studio").contains("售前统一走工单") && !r.join("memory/MEMORY.md").exists());
        let non_chat = |by: &str, t: &str| propose_memory(r, ProposeMemoryInput { created_by: by.into(), ..mem_in("global", t, "全局偏好：先结论") });
        for by in ["mcp", "mcp_agent", "triage", "feedback_loop"] { assert!(non_chat(by, "memory").unwrap_err().contains("只能由对话"), "{by}"); }
        for by in ["dream", "todo_ade"] { assert!(non_chat(by, "decisions").is_ok(), "{by} may propose global"); }
        let (soul, _) = non_chat("chat", "soul").unwrap();
        assert!(soul.target == "soul" && approve_ok(r, &soul).0 == 200 && util::read_text(&r.join("memory/SOUL.md")).unwrap().contains("全局偏好：先结论"));
        // Global and pool proposals pass the global guard: no strict domain's markers.
        for scope in ["global", "personal"] {
            let err = propose_memory(r, mem_in(scope, "memory", "Studio 的报价一律不打折")).unwrap_err();
            assert!(err.contains("域隔离") && err.contains("`studio`"), "{scope}: {err}");
        }
        // Near-dup rejection never echoes the existing text; a domain sees its own lines and the global layer, global
        // never sees a domain's lines; the pool's proposals are global ones.
        util::atomic_write(&r.join("memory/MEMORY.md"), "- 私密的周末约会安排\n".as_bytes()).unwrap();
        let err = propose_memory(r, mem_in("studio", "domain_memory", "私密的周末约会安排")).unwrap_err();
        assert!(err.starts_with("已存在相似记忆") && !err.contains("约会"), "{err}");
        let err = propose_memory(r, mem_in("personal", "domain_memory", "私密的周末约会安排")).unwrap_err();
        assert!(err.starts_with("已存在相似记忆") && !err.contains("约会"), "{err}");
        assert!(propose_memory(r, mem_in("global", "memory", "售前统一走工单")).is_ok(), "a strict domain's line is not global");
        let mut forged = read(r, &p.id).unwrap().unwrap();
        (forged.id, forged.status, forged.target) = ("evo_forged01".into(), "pending_approval".into(), "memory".into());
        forged.ops[0].status = OP_PENDING.into();
        rehash(&mut forged);
        save(r, &forged).unwrap();
        assert_eq!(approve_ok(r, &forged).0, 400);
    }

    #[test]
    fn checkup_archive_proposals_merge_per_domain_and_apply() {
        let root = work_root();
        let r = root.path();
        let path = r.join("memory/domains/work.md");
        util::atomic_write(&path, "# P\n\n## 事实\n\n- 旧的临时安排 `kind:fact` `by:owner` `seen:2026-01-02` `until:2026-01-31`\n- 周三停水 `kind:fact` `by:owner` `seen:2099-01-01`\n- 周三停水。 `kind:fact` `by:owner` `seen:2099-01-01`\n".as_bytes()).unwrap();
        let first = run_memory_checkup(r, true).unwrap();
        assert_eq!(first.proposals.len(), 1);
        let p = &first.proposals[0];
        assert_eq!((p.scope.as_str(), p.ops, p.status.as_str()), ("work", 2, "created"));
        let doc = read(r, &p.proposal_id).unwrap().unwrap();
        assert_eq!((doc.created_by.as_str(), doc.target.as_str()), ("checkup", "domain_memory"));
        assert!(doc.ops.iter().all(|o| o.payload["op"]["op"] == "archive"));
        // A later run adds only new findings to the same pending proposal; an unchanged run creates nothing.
        let text = util::read_text(&path).unwrap();
        util::atomic_write(&path, format!("{text}- 另一个过期事项 `kind:fact` `by:owner` `seen:2026-01-02` `until:2026-02-01`\n").as_bytes()).unwrap();
        let second = run_memory_checkup(r, true).unwrap();
        assert_eq!((second.proposals[0].proposal_id.as_str(), second.proposals[0].ops, second.proposals[0].status.as_str()), (p.proposal_id.as_str(), 3, "merged"));
        assert_eq!(run_memory_checkup(r, true).unwrap().proposals[0].status, "unchanged");
        assert_eq!(list_all(r, Some(STATUS_PENDING)).len(), 1);
        assert_eq!(memory::checkup::latest(r).unwrap().proposals[0].status, "unchanged");
        // The owner rejects one op and approves the rest: archived lines leave, the kept duplicate stays, and the
        // rejected op is not proposed again next week.
        let doc = read(r, &p.proposal_id).unwrap().unwrap();
        assert_eq!(reject_api(r, &json!({"id": doc.id, "op_ids": [doc.ops[2].id]})).unwrap().0, 200);
        assert_eq!(approve_ok(r, &read(r, &p.proposal_id).unwrap().unwrap()).0, 200);
        let left = memory::read_domain_raw(r, "work");
        assert!(!left.contains("临时安排") && left.contains("过期事项") && left.matches("停水").count() == 1, "{left}");
        let again = run_memory_checkup(r, true).unwrap();
        assert!(again.proposals.is_empty() && again.scopes.iter().any(|s| s.counts.get("expired") == Some(&1)), "still reported, not re-proposed");
    }

    #[test]
    fn pool_inbound_facts_join_global_and_entity_pages_but_never_as_preferences() {
        // evidence fixture: strict `work` + default pool `personal` (alias `me`) with WeChat `wx3:p1` from someone else.
        let root = crate::evidence::tests::fixture();
        let r = root.path();
        let inbound = |kind: &str, by: &str, scope: &str| propose_memory(r, ProposeMemoryInput {
            scope: scope.into(), target: "domain_memory".into(), content: "**老王**：周末一起去爬山".into(), kind: Some(kind.into()),
            created_by: by.into(), evidence_ids: vec!["wx3:p1".into()], ..Default::default()
        });
        assert!(inbound("pref", "mcp_agent", "me").unwrap_err().contains("他人消息"), "others' messages never make preferences");
        assert!(inbound("person", "mcp_agent", "work").unwrap_err().contains("严禁串域"), "pool records are not a strict domain's evidence");
        let (p, _) = inbound("person", "mcp_agent", "me").unwrap();
        assert_eq!((p.scope.as_str(), p.target.as_str(), p.ops[0].payload["by"].as_str()), ("global", "memory", Some("inbound")));
        assert_eq!(approve_ok(r, &p).0, 200);
        let mem = memory::target_rel(r, "memory", "global").unwrap();
        let text = p.ops[0].payload["op"]["text"].as_str().unwrap().to_string();
        let line = memory::list_facts(r, &Scope::Global, false).into_iter().find(|f| f.text == text && f.target == "memory").unwrap();
        assert!(util::read_text(&r.join(&mem)).unwrap().contains("## 人物"));
        // The owner splits the person into a global entity page under memory/people/.
        let (code, out) = memory::edit_api(r, &json!({"scope": "global", "action": "split", "ids": [line.id], "title": "老王", "kind": "person", "slug": "lao-wang"})).unwrap();
        assert_eq!((code, out["id"].as_str()), (200, Some("people/lao-wang")), "{out}");
        assert!(util::read_text(&r.join("memory/people/lao-wang.md")).unwrap().contains("周末一起去爬山"));
        assert_eq!(memory::list_pages(r, "personal")[0].key, "people/lao-wang");
        let strict = memory::inject_chat(r, "work", "老王 爬山");
        assert!(strict.relevant.contains("周末一起去爬山"), "the global layer (pages included) reaches strict sessions: {strict:?}");
    }

    #[test]
    fn pending_pool_domain_proposals_are_migrated_to_global_memory() {
        let root = work_root();
        let r = root.path();
        let ops = review::prepare(r, &Scope::Global, "memory", vec![append(FactKind::Fact, "周三晚上固定打羽毛球")]).unwrap();
        // Drafted before the pool joined the global layer: scope = the pool, target = its domain memory. Readers accept
        // only the new shape, so it cannot be approved until the migration rewrites it.
        let (old, _, _) = submit_memory_ops(r, "personal", "domain_memory", "", "旧提案", "", "dream", &ops, None).unwrap();
        let refused = approve_api(r, &json!({"id": old.id, "confirm": true, "content_hash": old.content_hash}));
        assert!(refused.as_ref().map_or(true, |h| h.0 != 200), "{refused:?}");
        let ops2 = review::prepare(r, &Scope::Global, "memory", vec![append(FactKind::Fact, "周四晚上去游泳馆")]).unwrap();
        let (settled, _, _) = submit_memory_ops(r, "personal", "domain_memory", "", "旧提案 2", "", "dream", &ops2, None).unwrap();
        let mut settled = read(r, &settled.id).unwrap().unwrap();
        settled.status = STATUS_REJECTED.into();
        save(r, &settled).unwrap();
        // A proposal edited after it was drafted (hash mismatch) is never re-signed by the migration.
        let ops3 = review::prepare(r, &Scope::Global, "memory", vec![append(FactKind::Fact, "周五晚上去看电影")]).unwrap();
        let (tampered, _, _) = submit_memory_ops(r, "personal", "domain_memory", "", "旧提案 3", "", "dream", &ops3, None).unwrap();
        let mut tampered = read(r, &tampered.id).unwrap().unwrap();
        tampered.ops[0].payload["op"]["text"] = json!("被改过的内容");
        save(r, &tampered).unwrap();
        assert_eq!(retarget_pool_memory_proposals(r, false).unwrap(), vec![old.id.clone()], "dry run lists pending intact ones only");
        assert_eq!(read(r, &old.id).unwrap().unwrap().target, "domain_memory");
        assert_eq!(retarget_pool_memory_proposals(r, true).unwrap(), vec![old.id.clone()]);
        let p = read(r, &old.id).unwrap().unwrap();
        assert!((p.scope.as_str(), p.target.as_str()) == ("global", "memory") && registry::intact(&p));
        assert!(fs::read_dir(r.join("state/backups")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(&format!("evolution-{}-", old.id))));
        assert!(retarget_pool_memory_proposals(r, true).unwrap().is_empty(), "idempotent");
        assert_eq!(read(r, &tampered.id).unwrap().unwrap().target, "domain_memory");
        assert_eq!(approve_ok(r, &p).0, 200);
        assert!(util::read_text(&r.join(memory::target_rel(r, "memory", "global").unwrap())).unwrap().contains("周三晚上固定打羽毛球 `mem:"));
        assert!(!r.join("memory/domains/personal.md").exists());
    }

    #[test]
    fn prune_never_deletes_pending_proposals() {
        let root = owned(util::test_root());
        let (pending, _) = propose_memory(root.path(), mem_in("global", "memory", "- 待审批")).unwrap();
        let mut old = read(root.path(), &pending.id).unwrap().unwrap();
        old.updated_at = "2000-01-01T00:00:00+08:00".into();
        save(root.path(), &old).unwrap();
        for i in 0..(MAX_EVOLUTION_PROPOSALS + 5) {
            let mut d = old.clone();
            (d.id, d.status, d.updated_at) = (format!("evo_settled{i:04}"), "rejected".into(), format!("2001-01-01T00:00:{:02}+08:00", i % 60));
            save(root.path(), &d).unwrap();
        }
        assert!(read(root.path(), &pending.id).unwrap().is_some());
        assert_eq!(fs::read_dir(dir(root.path())).unwrap().count(), MAX_EVOLUTION_PROPOSALS);
    }
}
