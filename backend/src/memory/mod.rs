//! Memory layer (L2): domain-scoped facts, write policy, file IO, budgeted retrieval, proposal review (`review`), the
//! deterministic checkup (`checkup`), nightly consolidation (`dream`, model injected by the caller) and offline
//! evaluation building blocks (`eval`). Callers outside this module use only this facade; memory file paths are private
//! to `files.rs`. Also hosts owner direct edits (W2) and the `/api/memory/*` handlers that need no proposals. Never
//! imports brain / evolution / chat.
pub mod checkup;
mod config;
pub mod dream;
pub mod eval;
pub(crate) mod facts;
mod files;
pub mod habits;
mod policy;
mod retrieve;
pub mod review;

pub use facts::{Entity, EvidenceRef, Fact, FactKind, MemoryOp, Origin, Scope, near_duplicate, split_legacy_date, split_tokens};
pub use checkup::{ArchiveDraft, CheckupReport};
pub use files::{global_decisions_text, global_memory_text, index_files, read_domain_raw, scoped_read_paths, soul_text, starter_files, target_rel};
/// Building blocks of `domain_merge` (a workspace merged into another space).
pub use files::{domain_has_memory, pool_legacy_exists, Guard, HeldLine, PoolMergePlan, apply_pool_merge, domain_memory_rels, plan_domain_into_domain, plan_domain_into_global};
pub use policy::{check_duplicate, check_focus, is_pool, pool_domain, pool_id, proposal_target, resolve_scope, write_target};
pub use config::{MemoryConfig, load as load_config};
pub(crate) use retrieve::{TriageMemory, triage_memory};
pub use retrieve::{ChatMemory, Scenario, get_for_mcp, inject_chat, inject_draft, inject_patrol, inject_session, inject_triage, pinned_profile, prompt_fragments, relevant, session_agreements, tokens};

use crate::{domain_guard, todos::Todos, util::{Result, s}};
use facts::Meta;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

/// `(status, body)` like `crate::http::Http`, without depending on the API layer.
pub type Reply = (u16, Value);

fn reply_err(code: u16, msg: impl Into<String>) -> Reply { (code, json!({"ok": false, "error": msg.into()})) }
fn today() -> String { chrono::Local::now().format("%Y-%m-%d").to_string() }
fn scope_name(scope: &Scope) -> &str { match scope { Scope::Global => "global", Scope::Domain(d) => d } }

/// One memory line as shown in the console (metadata only; paths stay private).
#[derive(Clone, Debug, Serialize)]
pub struct FactView {
    pub id: Option<String>,
    /// `memory` / `decisions` / `soul` for global lines, `domain_memory` for domain lines.
    pub target: &'static str,
    pub text: String,
    pub kind: Option<FactKind>,
    pub by: Option<Origin>,
    pub src: Vec<String>,
    pub seen: Option<String>,
    pub until: Option<String>,
    pub section: String,
    pub archived: bool,
    pub conflict: bool,
    pub expired: bool,
    /// A bullet addressable by its `mem:` id (table rows and id-less lines are read-only until normalized).
    pub editable: bool,
    /// Entity page the line lives on (`people/<slug>`); for archived lines, the page it was archived from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Page an index line links to (`[[people/<slug>]] …`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

fn view_with_editable(target: &'static str, f: Fact, archived: bool, editable_set: &std::collections::HashSet<String>, today: chrono::NaiveDate) -> FactView {
    let editable = f.id.as_deref().is_some_and(|id| editable_set.contains(id));
    let link = facts::page_link(&f.text).map(|(k, _)| k.to_string());
    FactView {
        expired: f.expired(today), conflict: f.kind == Some(FactKind::Conflict), editable, archived, target, link,
        id: f.id, text: f.text, kind: f.kind, by: f.origin, src: f.src, seen: f.seen, until: f.until, section: f.section, page: f.page,
    }
}

/// One entity page of a domain as shown in the console (no paths).
#[derive(Clone, Debug, Serialize)]
pub struct PageView {
    pub key: String,
    pub entity: Entity,
    pub title: String,
    pub summary: String,
    pub facts: usize,
    pub chars: usize,
    /// Some index line in the domain file links to it.
    pub linked: bool,
}

/// Entity pages of a canonical domain; the pool's (and `global`'s) are the global layer's `memory/people|projects/`.
pub fn list_pages(root: &Path, domain: &str) -> Vec<PageView> {
    let global = domain == "global" || pool_id(root).as_deref() == Some(domain);
    let Some((_, t)) = files::scope_targets((!global).then_some(domain)).into_iter().next() else { return vec![] };
    let b = files::read_bundle(root, &t);
    let links: Vec<String> = facts::parse(b.main(), "", domain).iter().filter_map(|f| facts::page_link(&f.text).map(|(k, _)| k.to_string())).collect();
    b.docs[1..].iter().filter_map(|d| {
        let key = d.page.clone()?;
        let (title, summary) = facts::page_header(&d.text);
        Some(PageView { entity: Entity::of_key(&key)?, linked: links.contains(&key), facts: facts::parse(&d.text, "", domain).len(), chars: d.text.chars().count(), title, summary, key })
    }).collect()
}

/// Every line of a scope's memory files (global: MEMORY with the global entity pages, DECISIONS, SOUL; domain: its
/// file then its entity pages), optionally with archived lines. `Scope::Domain(<pool>)` (e.g. the pool's Obsidian
/// view) lists the pool's part of the global layer: `memory` lines not attributed to another domain and the global
/// entity pages.
pub fn list_facts(root: &Path, scope: &Scope, include_archived: bool) -> Vec<FactView> {
    let today = chrono::Local::now().date_naive();
    let empty_set = std::collections::HashSet::new();
    if let Scope::Domain(d) = scope && pool_id(root).as_deref() == Some(d.as_str()) {
        return files::global_memory_lines(root).into_iter().map(|f| view_with_editable("memory", f, false, &empty_set, today)).collect();
    }
    let domain = match scope { Scope::Global => None, Scope::Domain(d) => Some(d.as_str()) };
    let mut out = vec![];
    for (target, t) in files::scope_targets(domain) {
        for d in files::read_bundle(root, &t).docs {
            let editable_set = review::editable_ids(&d.text);
            out.extend(facts::parse(&d.text, &t.rel, domain.unwrap_or("all")).into_iter().map(|mut f| {
                f.page = d.page.clone();
                view_with_editable(target, f, false, &editable_set, today)
            }));
        }
    }
    if include_archived {
        let (doc, archived) = files::archived_facts(root, domain);
        let editable_set = review::editable_ids(&doc);
        out.extend(archived.into_iter().map(|(target, f)| view_with_editable(target, f, true, &editable_set, today)));
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditAction { #[default] Append, Replace, Archive, Restore, Split }

/// Owner direct edit (W2) request. `target` picks the global file (`memory` default / `decisions` / `soul`) and is
/// ignored for domain scopes. For `Replace`, absent fields keep their value; `until: Some("")` clears the expiry.
/// `Split` (domain scopes only) moves `ids` to the entity page `title` (`kind` = person | project, `text` = optional
/// summary, `slug` optional) and leaves one index line.
#[derive(Clone, Debug, Default)]
pub struct OwnerEdit {
    pub scope: String, pub target: String, pub action: EditAction, pub id: Option<String>,
    pub text: Option<String>, pub kind: Option<String>, pub until: Option<String>, pub section: Option<String>,
    pub ids: Vec<String>, pub title: Option<String>, pub slug: Option<String>,
}


/// `id`: the line written / moved (for `Split`, the entity page key).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EditOutcome { pub id: String, pub warnings: Vec<String> }

fn parse_kind(raw: Option<&str>) -> Result<Option<FactKind>> {
    match raw.map(str::trim).filter(|k| !k.is_empty()) {
        None => Ok(None),
        Some(k) => FactKind::parse(k).map(Some).ok_or_else(|| format!("kind 必须为 {} 之一", FactKind::ALL.map(FactKind::as_str).join(" | "))),
    }
}

fn parse_until(raw: &str) -> Result<Option<String>> {
    match raw.trim() {
        "" => Ok(None),
        u if facts::parse_day(u).is_some() => Ok(Some(u.into())),
        _ => Err("until 必须为 YYYY-MM-DD".into()),
    }
}

/// Domain-guard hits on owner text become warnings: the owner may write anything, but should know. A guard that
/// cannot run (e.g. a malformed `config/domain_guard.json`) refuses the edit (fail closed).
fn guard_warnings(root: &Path, scope: &str, text: &str) -> Result<Vec<String>> {
    let hits = domain_guard::check(root, scope, &[text])?;
    let reg = Todos::new(root).registry().ok();
    Ok(hits.iter().map(|h| {
        let label = reg.as_ref().and_then(|r| r.domains.iter().find(|d| d.id == h.domain)).map_or(h.domain.as_str(), |d| d.label.as_str());
        format!("内容含「{label}」域的标识「{}」，已按主人直改写入；请确认没有串域", h.term)
    }).collect())
}

/// A line restored into a global file must pass the global guard like any other global write (e.g. a line the pool
/// merge archived because it names several strict workspaces). `scoped`: it lands in the main `MEMORY.md` /
/// `DECISIONS.md`, whose readers re-scope a line to the workspace its `[tag]` or bold lead names (`policy::attribute`),
/// so it is checked as that workspace's; on a global entity page or in the persona it is read by every session and
/// checked as global. A hit or a guard that cannot run refuses.
fn guard_restore(root: &Path, line: &review::LineRef, scoped: bool) -> Result<()> {
    let tag = line.tag.as_deref().map(|t| t.trim().trim_start_matches('[').trim_end_matches(']').to_lowercase());
    let attributed = scoped.then(|| policy::attribute(&policy::domain_names(root), tag.as_deref(), &line.text)).flatten();
    let target = attributed.unwrap_or_else(|| "global".into());
    let hits = domain_guard::check(root, &target, &[&line.text])?;
    if hits.is_empty() { return Ok(()); }
    domain_guard::log_refusal(root, "memory_restore", &target, &hits);
    Err(crate::i18n::t(root, "err.memory_restore_guard", &[("hits", &domain_guard::describe_hits(root, &hits))]))
}

/// Owner direct edit (W2): no proposal and no origin matrix (the owner is the source, `by:owner`); the file and its
/// archive are locked and backed up before writing, and id-less lines in the file gain ids on the way (§3.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerEditError {
    NotFound(String),
    Invalid(String),
}
impl OwnerEditError {
    #[cfg(test)]
    pub fn message(&self) -> &str { match self { Self::NotFound(s) | Self::Invalid(s) => s } }
}
impl From<String> for OwnerEditError {
    fn from(s: String) -> Self { Self::Invalid(s) }
}
impl From<&str> for OwnerEditError {
    fn from(s: &str) -> Self { Self::Invalid(s.into()) }
}

pub fn owner_edit(root: &Path, e: &OwnerEdit) -> std::result::Result<EditOutcome, OwnerEditError> {
    let scope = resolve_scope(root, &e.scope)?;
    let target = match &scope {
        Scope::Domain(_) => "domain_memory",
        Scope::Global => match e.target.trim() { "" | "memory" => "memory", "decisions" => "decisions", "soul" => "soul", t => return Err(OwnerEditError::Invalid(format!("target 必须为 memory | decisions | soul（收到 {t}）"))) },
    };
    let t = files::resolve_target(root, target, scope_name(&scope))?;
    let max = load_config(root).budgets.fact_max_chars;
    let section = e.section.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let need_id = || e.id.as_deref().map(str::trim).filter(|i| !i.is_empty()).map(str::to_lowercase).ok_or_else(|| OwnerEditError::Invalid("id 不能为空".into()));
    let (today, mut warnings) = (today(), vec![]);
    let mut out_id = String::new();
    let missing = |id: &str| format!("条目 mem:{id} 不存在");
    let mut not_found = false;
    match e.action {
        EditAction::Append => {
            let text = review::clean_text(e.text.as_deref().unwrap_or(""), max)?;
            let kind = parse_kind(e.kind.as_deref())?.unwrap_or(FactKind::Fact);
            let until = parse_until(e.until.as_deref().unwrap_or(""))?;
            check_duplicate(root, &scope, &text)?;
            warnings = guard_warnings(root, scope_name(&scope), &text)?;
            files::edit_bundle(root, &t, "memory-owner", |b, _| {
                b.with_ids();
                out_id = files::unique_id(&text, &b.ids());
                let meta = Meta { id: Some(out_id.clone()), kind: Some(kind), origin: Some(Origin::Owner), src: vec![], seen: Some(today.clone()), until, page: None };
                let sec = section.unwrap_or(kind.section());
                b.docs[0].text = files::append_to_section(b.main(), sec, &review::render("", &text, &meta));
                Ok(())
            })?;
        }
        EditAction::Replace => {
            let id = need_id()?;
            let text = e.text.as_deref().map(|x| review::clean_text(x, max)).transpose()?;
            let kind = parse_kind(e.kind.as_deref())?;
            let until = e.until.as_deref().map(parse_until).transpose()?;
            if let Some(x) = &text { warnings = guard_warnings(root, scope_name(&scope), x)?; }
            files::edit_bundle(root, &t, "memory-owner", |b, _| {
                b.with_ids();
                let Some((di, line)) = review::find_in(b, &id) else { not_found = true; return Err(missing(&id)); };
                let mut meta = line.meta.clone();
                (meta.origin, meta.seen) = (Some(Origin::Owner), Some(today.clone()));
                if let Some(k) = kind { meta.kind = Some(k); }
                if let Some(u) = until { meta.until = u; }
                let body = line.tagged(text.as_deref().unwrap_or(&line.text));
                b.docs[di].text = review::set_line(&b.docs[di].text, line.idx, Some(&review::render(&line.indent, &body, &meta)));
                Ok(())
            }).map_err(|err| if not_found { OwnerEditError::NotFound(err) } else { OwnerEditError::Invalid(err) })?;
            out_id = id;
        }
        EditAction::Archive => {
            let id = need_id()?;
            files::edit_bundle(root, &t, "memory-owner", |b, arch| {
                b.with_ids();
                let Some((di, line)) = review::find_in(b, &id) else { not_found = true; return Err(missing(&id)); };
                let archived = review::render("", &line.tagged(&line.text), &Meta { page: b.docs[di].page.clone(), ..line.meta.clone() });
                b.docs[di].text = review::set_line(&b.docs[di].text, line.idx, None);
                *arch = files::archive_append(&t, arch, target, &archived);
                Ok(())
            }).map_err(|err| if not_found { OwnerEditError::NotFound(err) } else { OwnerEditError::Invalid(err) })?;
            out_id = id;
        }
        EditAction::Restore => {
            let id = need_id()?;
            files::edit_bundle(root, &t, "memory-owner", |b, arch| {
                b.with_ids();
                if review::find_in(b, &id).is_some() { return Err(format!("条目 mem:{id} 已在记忆中")); }
                let Some(mut line) = review::find_line(arch, &id) else { not_found = true; return Err(format!("归档中没有条目 mem:{id}")); };
                // Lines archived from an entity page go back to that page while it exists, else to the domain file.
                let page = line.meta.page.take().and_then(|k| b.page(&k));
                if scope == Scope::Global { guard_restore(root, &line, page.is_none() && target != "soul")?; }
                match page {
                    Some(pi) => { let d = &mut b.docs[pi]; d.text = format!("{}\n{}\n", d.text.trim_end(), review::render("", &line.tagged(&line.text), &line.meta)); }
                    None => {
                        let sec = section.unwrap_or(line.meta.kind.unwrap_or(FactKind::Fact).section());
                        b.docs[0].text = files::append_to_section(b.main(), sec, &review::render("", &line.tagged(&line.text), &line.meta));
                    }
                }
                *arch = review::set_line(arch, line.idx, None);
                Ok(())
            }).map_err(|err| if not_found { OwnerEditError::NotFound(err) } else { OwnerEditError::Invalid(err) })?;
            out_id = id;
        }
        EditAction::Split => {
            if t.pages.is_none() { return Err("全局人格与决策没有实体页，拆分只适用于域记忆与全局 memory".into()); }
            let entity = e.kind.as_deref().and_then(Entity::parse).ok_or("拆分需要 kind = person | project")?;
            let title = review::clean_text(e.title.as_deref().unwrap_or(""), max)?;
            let summary = e.text.as_deref().map(|x| x.trim()).filter(|x| !x.is_empty()).map(|x| review::clean_text(x, max)).transpose()?.unwrap_or_default();
            let ids: Vec<String> = e.ids.iter().map(|i| i.trim().trim_start_matches("mem:").to_lowercase()).filter(|i| !i.is_empty()).collect();
            warnings = guard_warnings(root, scope_name(&scope), &format!("{title} {summary}"))?;
            files::edit_bundle(root, &t, "memory-owner", |b, _| {
                b.with_ids();
                if let Some(id) = ids.iter().find(|id| review::find_in(b, id).is_none()) { not_found = true; return Err(missing(id)); }
                let held = files::attributed_ids(root, t.domain.as_deref(), b.main());
                let s = review::Split { entity, title: &title, slug: e.slug.as_deref(), ids: &ids, hashes: &[], summary: &summary, held: &held };
                out_id = review::split(b, &s, Some(Origin::Owner), &today, max).map_err(|(_, err)| err)?;
                Ok(())
            }).map_err(|err| if not_found { OwnerEditError::NotFound(err) } else { OwnerEditError::Invalid(err) })?;
        }
    }
    Ok(EditOutcome { id: out_id, warnings })
}

/// `GET /api/memory/facts?domain=<id|global>&include_archived=1`.
pub fn facts_api(root: &Path, domain: &str, include_archived: bool) -> Result<Reply> {
    if domain.trim().is_empty() { return Ok(reply_err(400, "domain 不能为空（域 ID 或 global）")); }
    let scope = match resolve_scope(root, domain) { Ok(sc) => sc, Err(e) => return Ok(reply_err(400, e)) };
    let b = load_config(root).budgets;
    let chars = match &scope { Scope::Domain(d) => read_domain_raw(root, d).chars().count(), Scope::Global => 0 };
    let pages = list_pages(root, scope_name(&scope));
    Ok((200, json!({
        "ok": true, "scope": scope_name(&scope), "facts": list_facts(root, &scope, include_archived),
        "chars": chars, "max_chars": b.domain_file_max_chars, "pages": pages, "page_max_chars": b.entity_page_max_chars,
    })))
}

/// `POST /api/memory/edit` `{scope, target?, action: append|replace|archive|restore|split, id?, text?, kind?, until?,
/// section?}`; `split` takes `{ids: [...], title, kind: person|project, text?: summary, slug?}`.
pub fn edit_api(root: &Path, body: &Value) -> Result<Reply> {
    let action = match s(&body["action"]).trim() {
        "append" => EditAction::Append, "replace" => EditAction::Replace, "archive" => EditAction::Archive, "restore" => EditAction::Restore,
        "split" => EditAction::Split,
        _ => return Ok(reply_err(400, "action 必须为 append | replace | archive | restore | split")),
    };
    let opt = |k: &str| body.get(k).filter(|v| !v.is_null()).map(s);
    let edit = OwnerEdit {
        scope: s(&body["scope"]), target: s(&body["target"]), action, id: opt("id"),
        text: opt("text"), kind: opt("kind"), until: opt("until"), section: opt("section"),
        ids: body["ids"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default(), title: opt("title"), slug: opt("slug"),
    };
    if edit.scope.trim().is_empty() { return Ok(reply_err(400, "scope 不能为空（域 ID 或 global）")); }
    if action == EditAction::Split && edit.ids.is_empty() { return Ok(reply_err(400, "ids 不能为空")); }
    if !matches!(action, EditAction::Append | EditAction::Split) && edit.id.as_deref().is_none_or(|i| i.trim().is_empty()) { return Ok(reply_err(400, "id 不能为空")); }
    Ok(match owner_edit(root, &edit) {
        Ok(out) => (200, json!({"ok": true, "id": out.id, "warnings": out.warnings})),
        Err(OwnerEditError::NotFound(e)) => reply_err(404, e),
        Err(OwnerEditError::Invalid(e)) => reply_err(400, e),
    })
}

/// `GET /api/memory/checkup`: the latest saved report (`null` before the first run).
pub fn checkup_api(root: &Path) -> Result<Reply> {
    Ok((200, json!({"ok": true, "report": checkup::latest(root), "weekly_enabled": load_config(root).checkup.weekly})))
}

/// `GET /api/memory/config`: the effective config (defaults filled in) and whether `config/memory.json` exists.
pub fn config_api(root: &Path) -> Result<Reply> {
    Ok((200, json!({"ok": true, "config": load_config(root), "file_exists": root.join("config/memory.json").is_file(), "dream_modes": config::DREAM_MODES})))
}

/// `POST /api/memory/config` `{config: {section: {key: value}}}` (or the patch itself): known keys only, validated,
/// written atomically (the file is created when missing).
pub fn config_save_api(root: &Path, body: &Value) -> Result<Reply> {
    let patch = if body["config"].is_object() { &body["config"] } else { body };
    Ok(match config::save(root, patch) {
        Ok(cfg) => (200, json!({"ok": true, "config": cfg})),
        Err(e) => reply_err(400, e),
    })
}

/// `zeno-runtime memory-merge-pool`: merges the default pool's legacy domain memory into the global layer (lines naming
/// strict workspaces go to that workspace or the archive, see `files::plan_domain_into_global`) and removes the
/// legacy files. Returns the rendered plan (dry-run by default); writes only when `apply`, after backing up every
/// touched file. `zeno-server` runs the same merge at start ([`merge_pool_at_start`]).
pub fn merge_pool(root: &Path, apply: bool) -> Result<String> {
    let now = chrono::Local::now();
    let plan = files::plan_pool_merge(root, &now.format("%Y-%m-%d").to_string())?;
    let mut out = plan.render();
    if !apply && !plan.is_empty() { out.push_str("（预演：未写入任何文件；确认后加 --apply 执行）\n"); }
    if apply && !plan.is_empty() {
        let backup = files::apply_pool_merge(root, &plan, &now.format("%Y%m%d-%H%M%S").to_string())?;
        out.push_str(&format!("已写入；原文件备份于 {}\n", backup.display()));
    }
    Ok(out)
}

/// Server-start pool merge: a no-op (the registry plus a few `stat`s, no log line) without a pool or without legacy
/// pool files; otherwise plans and applies [`merge_pool`]'s merge (backup under `state/backups/memory-merge-pool-*`)
/// and returns log lines with counts only — never memory text. A registry that does not load is an error (the caller
/// warns), never a silent "no pool".
pub fn merge_pool_at_start(root: &Path) -> Result<Vec<String>> {
    let Some(pool) = pool_domain(&Todos::new(root).registry()?) else { return Ok(vec![]) };
    if !files::pool_legacy_exists(root, &pool) { return Ok(vec![]); }
    let now = chrono::Local::now();
    let plan = files::plan_pool_merge(root, &now.format("%Y-%m-%d").to_string())?;
    if plan.is_empty() { return Ok(vec![]); }
    let backup = files::apply_pool_merge(root, &plan, &now.format("%Y%m%d-%H%M%S").to_string())?;
    Ok(vec![plan.summary(), format!("  原文件已备份到 {}", backup.display())])
}

/// `zeno-runtime memory-migrate`: returns the rendered diff; writes (with backup) only when `apply`.
pub fn migrate(root: &Path, apply: bool) -> Result<String> {
    let now = chrono::Local::now();
    let plan = files::plan_migration(root, &now.format("%Y-%m-%d").to_string())?;
    let mut out = plan.render();
    if apply && !plan.changes.is_empty() {
        let backup = files::apply_migration(root, &plan, &now.format("%Y%m%d-%H%M%S").to_string())?;
        out.push_str(&format!("已写入；原文件备份于 {}\n", backup.display()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;
    use std::path::Path;

    fn edit(scope: &str, target: &str, action: EditAction, id: Option<&str>, text: Option<&str>) -> OwnerEdit {
        OwnerEdit { scope: scope.into(), target: target.into(), action, id: id.map(str::to_string), text: text.map(str::to_string), ..Default::default() }
    }
    fn backups(r: &Path) -> usize {
        std::fs::read_dir(r.join("state/backups")).map_or(0, |d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("memory-owner-")).count())
    }

    #[test]
    fn rewriting_a_global_line_keeps_its_workspace_tag() {
        use review::{Outcome, ReviewOp};
        let root = crate::testkit::root_with_domains(json!([{"id": "personal", "label": "个人", "is_default": true}, {"id": "lab", "label": "Lab", "isolation": "strict"}]));
        let r = root.path();
        let id = "0d000001";
        util::atomic_write(&r.join("memory/MEMORY.md"), format!("# Zeno 长期记忆\n\n## 人物\n\n- [lab] **张三**：负责实验 `mem:{id}` `kind:person` `by:owner` `seen:2026-12-01`\n").as_bytes()).unwrap();
        let scope_of = || files::load_all(r).into_iter().find(|f| f.id.as_deref() == Some(id)).map(|f| (f.domain, f.text));
        let file = || util::read_text(&r.join("memory/MEMORY.md")).unwrap();
        let apply = |op: MemoryOp| review::apply(r, "global", "memory", "", &[("op".into(), ReviewOp { op, by: Some(Origin::Owner) })]).unwrap().results[0].outcome;
        let hash = || facts::text_hash(&scope_of().unwrap().1, Some(FactKind::Person));

        // Review: Touch and Replace.
        assert_eq!(apply(MemoryOp::Touch { id: id.into(), seen: "2026-12-20".into(), add_src: vec![] }), Outcome::Approved);
        assert_eq!(scope_of(), Some(("lab".into(), "**张三**：负责实验".into())), "touch: {}", file());
        assert_eq!(apply(MemoryOp::Replace { id: id.into(), base_text_hash: hash(), text: "**张三**：负责实验与采购".into(), evidence: vec![], reason: String::new() }), Outcome::Approved);
        assert_eq!(scope_of(), Some(("lab".into(), "**张三**：负责实验与采购".into())), "replace: {}", file());
        // Owner edits: Replace, then Archive → Restore.
        owner_edit(r, &edit("global", "memory", EditAction::Replace, Some(id), Some("**张三**：负责实验室采购"))).unwrap();
        assert_eq!(scope_of(), Some(("lab".into(), "**张三**：负责实验室采购".into())), "owner replace: {}", file());
        owner_edit(r, &edit("global", "memory", EditAction::Archive, Some(id), None)).unwrap();
        assert_eq!(scope_of(), None);
        owner_edit(r, &edit("global", "memory", EditAction::Restore, Some(id), None)).unwrap();
        assert_eq!(scope_of(), Some(("lab".into(), "**张三**：负责实验室采购".into())), "restore: {}", file());
        assert!(file().contains("- [lab] **张三**：负责实验室采购 `mem:0d000001`"), "{}", file());
    }

    #[test]
    fn owner_edit_append_replace_archive_restore_with_backups() {
        let root = domain_guard::tests::guard_root();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Acme 记忆\n\n## 人物\n\n- 手写的一行\n".as_bytes()).unwrap();
        let file = || read_domain_raw(r, "work");
        let out = owner_edit(r, &OwnerEdit { kind: Some("person".into()), until: Some("2099-01-31".into()), ..edit("work", "", EditAction::Append, None, Some("张三  负责前端")) }).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert!(file().contains(&format!("- 张三 负责前端 `mem:{}` `kind:person` `by:owner` `seen:{}` `until:2099-01-31`", out.id, today())), "{}", file());
        assert!(file().contains(&format!("- 手写的一行 `mem:{}`", facts::mem_id("手写的一行"))), "id-less lines gain ids on write");
        assert_eq!(backups(r), 1, "the first write backs up the original");
        assert!(owner_edit(r, &edit("work", "", EditAction::Append, None, Some("张三负责前端"))).unwrap_err().message().starts_with("已存在相似记忆"));

        let replaced = owner_edit(r, &OwnerEdit { until: Some(String::new()), ..edit("work", "", EditAction::Replace, Some(&out.id), Some("张三负责前端与测试")) }).unwrap();
        assert_eq!(replaced.id, out.id);
        assert!(file().contains(&format!("- 张三负责前端与测试 `mem:{}` `kind:person` `by:owner` `seen:", out.id)) && !file().contains("until:"));
        assert!(matches!(owner_edit(r, &edit("work", "", EditAction::Replace, Some("0badbad0"), Some("x"))), Err(OwnerEditError::NotFound(_))));

        owner_edit(r, &edit("work", "", EditAction::Archive, Some(&out.id), None)).unwrap();
        assert!(!file().contains("张三"));
        let listed = list_facts(r, &Scope::Domain("work".into()), true);
        let a = listed.iter().find(|f| f.id.as_deref() == Some(out.id.as_str())).unwrap();
        assert!(a.archived && a.editable && a.target == "domain_memory" && a.by == Some(Origin::Owner));
        assert!(list_facts(r, &Scope::Domain("work".into()), false).iter().all(|f| !f.archived));
        owner_edit(r, &edit("work", "", EditAction::Restore, Some(&out.id), None)).unwrap();
        assert!(file().contains("## 人物\n\n- 手写的一行") && file().contains(&format!("张三负责前端与测试 `mem:{}`", out.id)));
        assert!(!util::read_text(&r.join("memory/archive/work.md")).unwrap().contains("张三"));
        assert!(owner_edit(r, &edit("work", "", EditAction::Restore, Some(&out.id), None)).unwrap_err().message().contains("已在记忆中"));
        assert!(backups(r) >= 4);
    }

    #[test]
    fn owner_global_edits_warn_on_domain_markers_and_archive_by_file() {
        let root = domain_guard::tests::guard_root();
        let r = root.path();
        let out = owner_edit(r, &edit("global", "memory", EditAction::Append, None, Some("Acme 发版放在周三晚上"))).unwrap();
        assert!(out.warnings.len() == 1 && out.warnings[0].contains("Acme"), "{:?}", out.warnings);
        assert!(util::read_text(&r.join("memory/MEMORY.md")).unwrap().contains("Acme 发版放在周三晚上 `mem:"));
        let soul = owner_edit(r, &OwnerEdit { section: Some("红线".into()), ..edit("global", "soul", EditAction::Append, None, Some("绝不外发凭据")) }).unwrap();
        assert!(soul.warnings.is_empty());
        let soul = (soul, soul_text(r).unwrap());
        assert!(soul.1.contains("## 红线\n\n- 绝不外发凭据\n") && !soul.1.contains("mem:"), "{}", soul.1);
        let soul = soul.0;
        owner_edit(r, &edit("global", "soul", EditAction::Archive, Some(&soul.id), None)).unwrap();
        let arch = util::read_text(&r.join("memory/archive/global.md")).unwrap();
        assert!(arch.contains("## soul\n\n- 绝不外发凭据 `mem:"), "{arch}");
        let g = list_facts(r, &Scope::Global, true);
        assert!(g.iter().any(|f| f.archived && f.target == "soul") && g.iter().any(|f| !f.archived && f.target == "memory"));
        owner_edit(r, &edit("global", "soul", EditAction::Restore, Some(&soul.id), None)).unwrap();
        assert!(soul_text(r).unwrap().contains("绝不外发凭据"));
        assert!(owner_edit(r, &edit("global", "bogus", EditAction::Append, None, Some("x"))).unwrap_err().message().contains("target"));
        assert!(owner_edit(r, &edit("mars", "", EditAction::Append, None, Some("x"))).is_err());
    }

    #[test]
    fn restoring_into_global_memory_runs_the_domain_guard() {
        let root = domain_guard::tests::guard_root();
        let r = root.path();
        // The pool merge archives a line naming two strict workspaces in the global archive.
        util::atomic_write(&r.join(domain_memory_rels("personal")[0].as_str()), "## 事实\n\n- Acme 和 Sidekick 合办年会 `mem:0f000001`\n- 周末不安排工作 `mem:0f000002`\n".as_bytes()).unwrap();
        let plan = files::plan_pool_merge(r, "2026-12-21").unwrap();
        files::apply_pool_merge(r, &plan, "test").unwrap();
        let (mem, garch) = (|| util::read_text(&r.join(target_rel(r, "memory", "global").unwrap())).unwrap(), || util::read_text(&r.join("memory/archive/global.md")).unwrap_or_default());
        assert!(garch().contains("合办年会 `mem:0f000001`") && !mem().contains("合办年会"), "{}", garch());
        let err = owner_edit(r, &edit("global", "memory", EditAction::Restore, Some("0f000001"), None)).unwrap_err();
        assert!(err.message().contains("Acme") && err.message().contains("Sidekick"), "{err:?}");
        assert!(garch().contains("合办年会 `mem:0f000001`") && !mem().contains("合办年会"), "nothing moved");
        assert_eq!(edit_api(r, &json!({"scope": "global", "action": "restore", "id": "0f000001"})).unwrap().0, 400);
        // A clean archived line restores; a guard that cannot run refuses.
        owner_edit(r, &edit("global", "memory", EditAction::Archive, Some("0f000002"), None)).unwrap();
        std::fs::write(r.join(domain_guard::CONFIG_FILE), "{").unwrap();
        assert!(owner_edit(r, &edit("global", "memory", EditAction::Restore, Some("0f000002"), None)).unwrap_err().message().contains(domain_guard::CONFIG_FILE));
        std::fs::remove_file(r.join(domain_guard::CONFIG_FILE)).unwrap();
        owner_edit(r, &edit("global", "memory", EditAction::Restore, Some("0f000002"), None)).unwrap();
        assert!(mem().contains("周末不安排工作 `mem:0f000002`"));
        // A bold lead scopes a line to its workspace only in the main MEMORY.md: restored onto a global entity page or
        // into the persona it would be read by every session, so it is checked as global there.
        util::atomic_write(&r.join("memory/people/lao-zhang.md"), "# 老张\n\n- 邻居 `mem:0f000009` `kind:person`\n".as_bytes()).unwrap();
        let arch = format!("{}\n## memory\n\n- **Acme** 的老张周五值班 `mem:0f000003` `kind:person` `page:people/lao-zhang`\n\n## soul\n\n- **Acme** 内部口径先报结论 `mem:0f000004` `kind:pref`\n", garch().trim_end());
        util::atomic_write(&r.join("memory/archive/global.md"), arch.as_bytes()).unwrap();
        assert!(owner_edit(r, &edit("global", "memory", EditAction::Restore, Some("0f000003"), None)).unwrap_err().message().contains("Acme"));
        assert!(owner_edit(r, &edit("global", "soul", EditAction::Restore, Some("0f000004"), None)).unwrap_err().message().contains("Acme"));
        assert!(!util::read_text(&r.join("memory/people/lao-zhang.md")).unwrap().contains("值班"));
        // In the main file the same bold lead scopes the line to `work`, as reads do: checked as work's, so restored.
        owner_edit(r, &edit("global", "memory", EditAction::Restore, Some("0f000004"), None)).unwrap();
        assert!(mem().contains("**Acme** 内部口径先报结论"));
        // Restoring into a workspace's own memory is not a global write: unaffected.
        let out = owner_edit(r, &edit("work", "", EditAction::Append, None, Some("Sidekick 的人来 Acme 开会"))).unwrap();
        owner_edit(r, &edit("work", "", EditAction::Archive, Some(&out.id), None)).unwrap();
        owner_edit(r, &edit("work", "", EditAction::Restore, Some(&out.id), None)).unwrap();
    }

    #[test]
    fn api_handlers_validate_scope_action_and_id() {
        let root = domain_guard::tests::guard_root();
        let r = root.path();
        assert_eq!(facts_api(r, "", false).unwrap().0, 400);
        assert_eq!(facts_api(r, "mars", false).unwrap().0, 400);
        assert_eq!(facts_api(r, "sk", false).unwrap().1["scope"], "side", "aliases resolve");
        let post = |b: Value| edit_api(r, &b).unwrap();
        assert_eq!(post(json!({"scope": "work", "action": "delete"})).0, 400);
        assert_eq!(post(json!({"scope": "", "action": "append", "text": "x"})).0, 400);
        assert_eq!(post(json!({"scope": "mars", "action": "append", "text": "x"})).0, 400);
        assert_eq!(post(json!({"scope": "work", "action": "archive"})).0, 400);
        assert_eq!(post(json!({"scope": "work", "action": "archive", "id": "0badbad0"})).0, 404);
        assert_eq!(post(json!({"scope": "work", "action": "append", "text": "x", "until": "明天"})).0, 400);
        let (code, out) = post(json!({"scope": "work", "action": "append", "text": "李四负责后端", "kind": "person"}));
        assert_eq!((code, out["warnings"].as_array().map(Vec::len)), (200, Some(0)));
        let (_, listed) = facts_api(r, "work", false).unwrap();
        assert_eq!((listed["facts"][0]["id"].as_str(), listed["facts"][0]["kind"].as_str(), listed["facts"][0]["by"].as_str()), (out["id"].as_str(), Some("person"), Some("owner")));
        assert_eq!(checkup_api(r).unwrap().1["report"], Value::Null);
        // A malformed guard config refuses the owner's edit (fail closed) instead of dropping the warnings.
        std::fs::write(r.join(domain_guard::CONFIG_FILE), "{").unwrap();
        let (code, out) = post(json!({"scope": "work", "action": "append", "text": "王五负责测试", "kind": "person"}));
        assert!(code == 400 && out["error"].as_str().is_some_and(|e| e.contains(domain_guard::CONFIG_FILE)), "{out}");
    }

    #[test]
    fn owner_split_restore_to_page_and_facts_payload() {
        let root = domain_guard::tests::guard_root();
        let r = root.path();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Acme 记忆\n\n## 人物\n\n- **张三**：负责前端\n- **张三**：周三值班\n- 李四负责后端\n\n## 偏好与规则\n\n- 汇报先给结论 `kind:pref`\n".as_bytes()).unwrap();
        let post = |b: Value| edit_api(r, &b).unwrap();
        let (a, b) = (facts::mem_id("**张三**：负责前端"), facts::mem_id("**张三**：周三值班"));
        assert_eq!(post(json!({"scope": "work", "action": "split", "title": "张三", "kind": "person"})).0, 400, "ids required");
        assert_eq!(post(json!({"scope": "work", "action": "split", "ids": [a], "title": "张三", "kind": "fact"})).0, 400);
        assert_eq!(post(json!({"scope": "work", "action": "split", "ids": [a], "title": "张三", "kind": "person", "slug": "../x"})).0, 400);
        assert_eq!(post(json!({"scope": "global", "action": "split", "ids": [a], "title": "张三", "kind": "person"})).0, 404, "global memory has pages too; the id is not there");
        assert_eq!(post(json!({"scope": "global", "target": "soul", "action": "split", "ids": [a], "title": "张三", "kind": "person"})).0, 400, "the persona has no pages");
        assert_eq!(post(json!({"scope": "work", "action": "split", "ids": [facts::mem_id("汇报先给结论")], "title": "x", "kind": "person"})).0, 400);
        let (code, out) = post(json!({"scope": "work", "action": "split", "ids": [format!("mem:{a}"), b], "title": "张三", "kind": "person", "text": "前端负责人", "slug": "zhang-san"}));
        assert_eq!((code, out["id"].as_str()), (200, Some("people/zhang-san")), "{out}");
        let file = read_domain_raw(r, "work");
        assert!(file.contains("- [[people/zhang-san]] 张三：前端负责人 `mem:") && file.contains("`kind:person` `by:owner`") && !file.contains("周三值班"), "{file}");
        assert!(file.contains(&format!("- 李四负责后端 `mem:{}`", facts::mem_id("李四负责后端"))), "id-less lines gain ids on the way");
        let (_, listed) = facts_api(r, "work", false).unwrap();
        assert_eq!(listed["pages"], json!([{"key": "people/zhang-san", "entity": "person", "title": "张三", "summary": "前端负责人", "facts": 2, "chars": listed["pages"][0]["chars"], "linked": true}]));
        assert!(listed["page_max_chars"].as_u64() == Some(3000));
        let on_page: Vec<&Value> = listed["facts"].as_array().unwrap().iter().filter(|f| f["page"] == "people/zhang-san").collect();
        assert!(on_page.len() == 2 && on_page.iter().all(|f| f["editable"] == true && f["section"] == "张三"));
        assert!(listed["facts"].as_array().unwrap().iter().any(|f| f["link"] == "people/zhang-san"));
        // Owner edits address page lines; archive / restore round-trips back onto the page.
        assert_eq!(post(json!({"scope": "work", "action": "replace", "id": b, "text": "**张三**：周四值班"})).0, 200);
        assert_eq!(post(json!({"scope": "work", "action": "archive", "id": b})).0, 200);
        let page = || util::read_text(&r.join("memory/domains/work/people/zhang-san.md")).unwrap();
        assert!(!page().contains("周四值班") && util::read_text(&r.join("memory/archive/work.md")).unwrap().contains("`page:people/zhang-san`"));
        assert!(list_facts(r, &Scope::Domain("work".into()), true).iter().any(|f| f.archived && f.page.as_deref() == Some("people/zhang-san")));
        assert_eq!(post(json!({"scope": "work", "action": "restore", "id": b})).0, 200);
        assert!(page().contains(&format!("- **张三**：周四值班 `mem:{b}`")) && !page().contains("page:") && !read_domain_raw(r, "work").contains("周四值班"));
        // A restore whose page is gone falls back to the domain file.
        assert_eq!(post(json!({"scope": "work", "action": "archive", "id": b})).0, 200);
        std::fs::remove_file(r.join("memory/domains/work/people/zhang-san.md")).unwrap();
        assert_eq!(post(json!({"scope": "work", "action": "restore", "id": b})).0, 200);
        assert!(read_domain_raw(r, "work").contains("## 人物") && read_domain_raw(r, "work").contains("周四值班"));
    }

    fn rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { rs_files(&p, out); } else if p.extension().is_some_and(|x| x == "rs") { out.push(p); }
        }
    }

    /// Outside `src/memory/`, production code must not name memory files or join the memory dir:
    /// paths are private to `memory::files`, so bypassing the facade means hard-coding them.
    #[test]
    fn memory_paths_only_reachable_through_facade() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![];
        rs_files(&src, &mut files);
        let banned = ["\"SOUL.md\"", "\"MEMORY.md\"", "\"DECISIONS.md\"", "memory/domains", "join(\"memory\")", "SOUL.md", "MEMORY.md", "DECISIONS.md"];
        let mut hits = vec![];
        for f in files.iter().filter(|f| !f.starts_with(src.join("memory")) && !f.ends_with("tests.rs")) {
            let text = std::fs::read_to_string(f).unwrap();
            let prod = text.split("#[cfg(test)]").next().unwrap_or("");
            for b in banned.iter().filter(|b| prod.contains(**b)) { hits.push(format!("{}: {b}", f.strip_prefix(&src).unwrap().display())); }
        }
        assert!(hits.is_empty(), "memory paths outside memory/: {hits:#?}");
        // §2.1: the memory layer sits below brain / evolution / chat (the dream model call is injected).
        let mut layer = vec![];
        for f in files.iter().filter(|f| f.starts_with(src.join("memory"))) {
            let text = std::fs::read_to_string(f).unwrap();
            let prod = text.split("#[cfg(test)]").next().unwrap_or("");
            let upper = ["brain", "evolution", "chat", "bot"];
            for b in upper.map(|m| format!("crate::{m}")) {
                if prod.contains(&b) { layer.push(format!("{}: {b}", f.strip_prefix(&src).unwrap().display())); }
            }
            for line in prod.lines().map(str::trim).filter(|l| l.starts_with("use crate::")) {
                if line.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|tok| upper.contains(&tok)) {
                    layer.push(format!("{}: {line}", f.strip_prefix(&src).unwrap().display()));
                }
            }
        }
        assert!(layer.is_empty(), "memory must not depend on upper layers: {layer:#?}");
    }

    #[test]
    fn config_api_reads_defaults_and_rejects_unknown_keys() {
        let root = crate::util::test_root();
        let r = root.path();
        let (code, body) = config_api(r).unwrap();
        assert_eq!((code, body["config"]["dreaming"]["time"].as_str(), body["file_exists"].as_bool()), (200, Some("23:30"), Some(false)));
        assert_eq!(config_save_api(r, &json!({"config": {"dreaming": {"mode": "loud"}}})).unwrap().0, 400);
        assert_eq!(config_save_api(r, &json!({"config": {"dreaming": {"bogus": 1}}})).unwrap().0, 400);
        let (code, saved) = config_save_api(r, &json!({"config": {"dreaming": {"mode": "off", "auto_touch": false}}})).unwrap();
        assert_eq!((code, saved["config"]["dreaming"]["mode"].as_str(), saved["config"]["dreaming"]["auto_touch"].as_bool()), (200, Some("off"), Some(false)));
        assert_eq!(config_api(r).unwrap().1["file_exists"], true);
    }
}
