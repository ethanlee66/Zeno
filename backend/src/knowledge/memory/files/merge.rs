//! Merges a domain's memory into the global layer (the pool) or into another domain.
use super::{
    GLOBAL_ARCHIVE, GLOBAL_PAGES_DIR, MEMORY, Target, append_to_section, archive_append, archive_rel, domain_rel,
    file_lock, migrate::{FileChange, migrate_domain_file, render_diff}, page_paths, page_rel, pages_rel, read_pages,
    unique_id,
};
use crate::{base::util::{self, Result}, data::todos::Todos, knowledge::memory::facts::{self, Entity, FactKind, Meta}};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------------------------------------
// Pool merge (`zeno-runtime memory-merge-pool`, and automatically at `zeno-server` start): the pool's legacy domain
// memory joins the global layer and the legacy files go away
// ---------------------------------------------------------------------------------------------------------

/// What `memory-merge-pool` would do. `changes` are written (global files and their archive gain lines), `removes` are the legacy files, all deleted after the backup.
#[derive(Debug, Default)]
pub struct PoolMergePlan {
    /// Source domain whose legacy files are merged (the pool for `memory-merge-pool`).
    pub pool: String,
    /// Target domain for a merge into another domain's memory (`None` = the global layer).
    pub into: Option<String>,
    pub changes: Vec<FileChange>,
    pub removes: Vec<(String, String)>,
    pub moved: usize,
    pub duplicates: usize,
    pub pages_created: Vec<String>,
    pub pages_merged: Vec<String>,
}

/// One bullet of a legacy file: `(section, text, metadata as written)`.
type LegacyLine = (String, String, Meta);

/// A legacy document's bullets. Headings, notes and blank lines are dropped (the backup keeps them).
fn split_legacy(doc: &str) -> Vec<LegacyLine> {
    let (mut out, mut section, mut in_fence) = (vec![], String::new(), false);
    for line in doc.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; continue; }
        let body = (!in_fence).then(|| facts::bullet_body(t)).flatten().map(str::trim).filter(|b| !b.is_empty());
        let Some(body) = body else {
            if !in_fence && t.starts_with('#') { section = t.trim_start_matches('#').trim().into(); }
            continue;
        };
        let (b, meta) = facts::split_tokens(body);
        out.push((section.clone(), facts::split_tag(b).1.trim().to_string(), meta));
    }
    out
}

/// A moved line rendered with its id kept unless `used` already has it (then a fresh unique one); records the id.
fn settle(text: &str, mut meta: Meta, used: &mut Vec<String>) -> String {
    let id = match meta.id.take() { Some(i) if !used.contains(&i) => i, _ => unique_id(text, used) };
    used.push(id.clone());
    meta.id = Some(id);
    format!("- {text}{}", meta.suffix())
}

/// Plans merging the pool's legacy memory (`memory/domains/<pool>.md`, its `people/` / `projects/` pages and
/// `memory/archive/<pool>.md`) into the global layer without writing anything (see [`plan_domain_into_global`]).
/// Idempotent: a merged tree plans nothing.
pub fn plan_pool_merge(root: &Path, today: &str) -> Result<PoolMergePlan> {
    let reg = Todos::new(root).registry()?;
    plan_domain_into_global(root, &reg.default_domain().id, today)
}

/// Relative paths of a domain's legacy memory: main file, entity page directory, archive.
pub fn domain_memory_rels(id: &str) -> [String; 3] { [domain_rel(id), pages_rel(id), archive_rel(id)] }

/// Whether domain `id` holds memory of its own: a fact in its memory file or archive, or an entity page. An empty
/// skeleton is not memory; an unreadable file counts (callers refuse to drop it).
pub fn domain_has_memory(root: &Path, id: &str) -> bool {
    !page_paths(root, id).is_empty() || [domain_rel(id), archive_rel(id)].iter().any(|rel| {
        let p = root.join(rel);
        p.is_file() && util::read_text(&p).map_or(true, |text| !facts::parse(&text, rel, id).is_empty())
    })
}

/// Whether the pool still has a legacy memory file (main file, archive or entity page): a few `stat`s, the cheap check
/// before planning a merge.
pub fn pool_legacy_exists(root: &Path, pool: &str) -> bool {
    root.join(domain_rel(pool)).is_file() || root.join(archive_rel(pool)).is_file() || !page_paths(root, pool).is_empty()
}

/// [`plan_pool_merge`] for any source domain `pool` (a workspace merged into the pool joins the global layer the same
/// way). Facts are appended to `MEMORY.md` under their section
/// (near-duplicates of global lines skipped), pages move to `memory/people|projects/` (merged into an existing page of
/// the same key), archived lines join the global archive's `## memory` section. Every legacy file is removed.
///
pub fn plan_domain_into_global(root: &Path, pool: &str, today: &str) -> Result<PoolMergePlan> {
    let pool = pool.to_string();
    let mut plan = PoolMergePlan { pool: pool.clone(), ..Default::default() };
    let read = |rel: &str| -> Option<String> { let p = root.join(rel); p.is_file().then(|| util::read_text(&p).ok()).flatten() };
    let mem_before = read(MEMORY);
    let mut mem = mem_before.clone().unwrap_or_else(|| "# Zeno 长期记忆\n".into());
    let global_pages = read_pages(root, GLOBAL_PAGES_DIR);
    let mut used: Vec<String> = std::iter::once(mem.as_str()).chain(global_pages.iter().map(|(_, t)| t.as_str()))
        .flat_map(|d| facts::parse(d, "", "all")).filter_map(|f| f.id).collect();
    let mut existing: Vec<String> = std::iter::once(mem.as_str()).chain(global_pages.iter().map(|(_, t)| t.as_str()))
        .flat_map(|d| facts::parse(d, "", "all")).map(|f| f.text).collect();
    let grel = archive_rel(GLOBAL_ARCHIVE);
    let gbefore = read(&grel);
    let mut garch = gbefore.clone().unwrap_or_default();
    let mut archived = Archived::of(&garch);
    // Main legacy file: tokens filled first (as `memory-migrate` would), then each line moves under its section.
    let main_rel = domain_rel(&pool);
    if let Some(before) = read(&main_rel) {
        for (section, text, meta) in split_legacy(&migrate_domain_file(&before, today)) {
            if existing.iter().any(|e| facts::near_duplicate(e, &text)) { plan.duplicates += 1; continue; }
            let sec = if section.is_empty() { FactKind::Fact.section().to_string() } else { section };
            mem = append_to_section(&mem, &sec, &settle(&text, meta, &mut used));
            existing.push(text);
            plan.moved += 1;
        }
        plan.removes.push((main_rel, before));
    }
    if mem_before.as_deref() != Some(mem.as_str()) { plan.changes.push(FileChange { rel: MEMORY.into(), before: mem_before, after: mem }); }
    // Entity pages: same key under the global pages dir; an existing page gains the non-duplicate lines.
    for (key, before) in read_pages(root, &pages_rel(&pool)) {
        let rel = page_rel(&pages_rel(&pool), &key);
        let (title, summary) = facts::page_header(&before);
        let title = if title.is_empty() { key.clone() } else { title };
        let mut lines = vec![];
        for (_, text, meta) in split_legacy(&before) {
            if existing.iter().any(|e| facts::near_duplicate(e, &text)) { plan.duplicates += 1; continue; }
            lines.push(settle(&text, meta, &mut used));
            existing.push(text);
        }
        plan.moved += lines.len();
        let dest = page_rel(GLOBAL_PAGES_DIR, &key);
        match global_pages.iter().find(|(k, _)| *k == key) {
            Some((_, cur)) if !lines.is_empty() => {
                plan.changes.push(FileChange { rel: dest, before: Some(cur.clone()), after: format!("{}\n{}\n", cur.trim_end(), lines.join("\n")) });
                plan.pages_merged.push(key.clone());
            }
            Some(_) => {}
            None if lines.is_empty() => {}
            None => {
                plan.changes.push(FileChange { rel: dest, before: None, after: facts::new_page(&title, &summary, &lines) });
                plan.pages_created.push(key.clone());
            }
        }
        plan.removes.push((rel, before));
    }
    // Archived lines keep their `page:` token (pages keep their keys) and join the global archive's `memory` section.
    let arch_rel = archive_rel(&pool);
    // A workspace called `global` shares the global archive's path: nothing to move.
    if arch_rel != grel && let Some(before) = read(&arch_rel) {
        for (_, text, meta) in split_legacy(&before) {
            if archived.has(meta.id.as_deref(), &text) { plan.duplicates += 1; continue; }
            garch = archive_append(&Target::global(MEMORY), &garch, "memory", &settle(&text, meta, &mut used));
        }
        plan.removes.push((arch_rel, before));
    }
    if gbefore.as_deref().unwrap_or("") != garch { plan.changes.push(FileChange { rel: grel, before: gbefore, after: garch }); }
    Ok(plan)
}

/// Ids and texts already in the global archive (plus those this plan adds): a rerun after an interrupted apply (files
/// written, legacy files not yet removed) skips them instead of archiving them twice.
struct Archived { ids: Vec<String>, texts: Vec<String> }

impl Archived {
    fn of(doc: &str) -> Self {
        let facts = facts::parse(doc, "", "all");
        Self { ids: facts.iter().filter_map(|f| f.id.clone()).collect(), texts: facts.into_iter().map(|f| f.text).collect() }
    }
    /// Whether the line is archived already (same id, else same text); records it when not.
    fn has(&mut self, id: Option<&str>, text: &str) -> bool {
        if id.is_some_and(|i| self.ids.iter().any(|x| x == i)) || self.texts.iter().any(|t| t == text) { return true; }
        self.ids.extend(id.map(str::to_string));
        self.texts.push(text.to_string());
        false
    }
}

/// Plans merging domain `src`'s memory into another (non-pool) domain `dst`: lines of the main file join
/// `memory/domains/<dst>.md` under the same section (exact duplicates skipped), entity pages move to `dst`'s pages
/// (appended to a page of the same key), archived lines join `dst`'s archive. Every `src` file is removed.
pub fn plan_domain_into_domain(root: &Path, src: &str, dst: &str) -> Result<PoolMergePlan> {
    let mut plan = PoolMergePlan { pool: src.into(), into: Some(dst.into()), ..Default::default() };
    let read = |rel: &str| -> Option<String> { let p = root.join(rel); p.is_file().then(|| util::read_text(&p).ok()).flatten() };
    let merge_lines = |base: Option<String>, add: &str, title: &str, plan: &mut PoolMergePlan| -> Option<String> {
        let mut out = base.clone().unwrap_or_else(|| format!("# {title}\n"));
        let mut section = String::new();
        for line in add.replace("\r\n", "\n").lines() {
            let t = line.trim();
            if t.starts_with("## ") { section = t.trim_start_matches('#').trim().to_string(); continue; }
            // Titles and blank lines stay behind (in the backup); every other line moves, bullets or notes alike.
            if t.is_empty() || t.starts_with("# ") { continue; }
            if out.lines().any(|l| l.trim() == t) { plan.duplicates += 1; continue; }
            out = if section.is_empty() { format!("{}\n{t}\n", out.trim_end()) } else { append_to_section(&out, &section, t) };
            plan.moved += 1;
        }
        (base.as_deref() != Some(out.as_str())).then_some(out)
    };
    for (rel_src, rel_dst) in [(domain_rel(src), domain_rel(dst)), (archive_rel(src), archive_rel(dst))] {
        let Some(before) = read(&rel_src) else { continue };
        let cur = read(&rel_dst);
        if let Some(after) = merge_lines(cur.clone(), &before, dst, &mut plan) { plan.changes.push(FileChange { rel: rel_dst, before: cur, after }); }
        plan.removes.push((rel_src, before));
    }
    let dst_pages = read_pages(root, &pages_rel(dst));
    for (key, before) in read_pages(root, &pages_rel(src)) {
        let (rel, dest) = (page_rel(&pages_rel(src), &key), page_rel(&pages_rel(dst), &key));
        match dst_pages.iter().find(|(k, _)| *k == key) {
            Some((_, cur)) => {
                if let Some(after) = merge_lines(Some(cur.clone()), &before, &key, &mut plan) {
                    plan.changes.push(FileChange { rel: dest, before: Some(cur.clone()), after });
                    plan.pages_merged.push(key.clone());
                }
            }
            None => {
                plan.changes.push(FileChange { rel: dest, before: None, after: before.clone() });
                plan.pages_created.push(key.clone());
            }
        }
        plan.removes.push((rel, before));
    }
    Ok(plan)
}

impl PoolMergePlan {
    pub fn is_empty(&self) -> bool { self.changes.is_empty() && self.removes.is_empty() }

    /// One-line summary (counts only, no memory text): the server-start log line.
    pub fn summary(&self) -> String {
        format!(
            "主池 `{}` → 通用个人记忆层：迁入 {} 条（跳过重复 {} 条）；新建实体页 {}，合并实体页 {}；移除旧文件 {} 个",
            self.pool, self.moved, self.duplicates, self.pages_created.len(), self.pages_merged.len(), self.removes.len(),
        )
    }

    pub fn render(&self) -> String {
        if self.is_empty() { return format!("memory-merge-pool: 主池 `{}` 没有待合并的旧记忆文件\n", self.pool); }
        let mut out = format!("memory-merge-pool: {}\n\n", self.summary());
        for (rel, _) in &self.removes { out.push_str(&format!("移除（备份后）：{rel}\n")); }
        if !self.removes.is_empty() { out.push('\n'); }
        for c in &self.changes { out.push_str(&render_diff(c)); out.push('\n'); }
        out
    }
}

/// Backs up every touched or removed original to `state/backups/memory-merge-pool-<stamp>/` (same relative paths),
/// then writes and removes under the memory file locks of `MEMORY.md`, the archives and the legacy files,
/// aborting before any write when a file changed after planning. Returns the
/// backup directory.
pub fn apply_pool_merge(root: &Path, plan: &PoolMergePlan, stamp: &str) -> Result<PathBuf> {
    let mut rels = vec![MEMORY.to_string(), archive_rel(GLOBAL_ARCHIVE), domain_rel(&plan.pool), archive_rel(&plan.pool)];
    if let Some(into) = &plan.into { rels.extend([domain_rel(into), archive_rel(into)]); }
    // One lock per file (a second open of the same lock file in this process would wait on itself).
    let mut seen = vec![];
    rels.retain(|r| if seen.contains(r) { false } else { seen.push(r.clone()); true });
    let _locks = rels.iter().map(|rel| file_lock(root, rel)).collect::<Result<Vec<_>>>()?;
    let current = |rel: &str| -> Result<Option<String>> { let p = root.join(rel); if p.is_file() { util::read_text(&p).map(Some) } else { Ok(None) } };
    for c in &plan.changes { if current(&c.rel)? != c.before { return Err(format!("{} 在规划后被修改，已中止（未写入任何文件）", c.rel)); } }
    for (rel, before) in &plan.removes { if current(rel)?.as_deref() != Some(before.as_str()) { return Err(format!("{rel} 在规划后被修改，已中止（未写入任何文件）")); } }
    let backup = root.join("state/backups").join(format!("memory-merge-pool-{stamp}"));
    for (rel, before) in plan.changes.iter().filter_map(|c| c.before.as_ref().map(|b| (&c.rel, b))).chain(plan.removes.iter().map(|(r, b)| (r, b))) {
        util::atomic_write(&backup.join(rel), before.as_bytes())?;
    }
    for c in &plan.changes { util::atomic_write(&root.join(&c.rel), c.after.as_bytes())?; }
    for (rel, _) in &plan.removes { std::fs::remove_file(root.join(rel)).map_err(|e| format!("remove {rel}: {e}"))?; }
    // Emptied legacy page directories go too (never a directory that still holds anything).
    let dir = root.join(pages_rel(&plan.pool));
    for e in [Entity::Person, Entity::Project] { let _ = std::fs::remove_dir(dir.join(e.dir())); }
    let _ = std::fs::remove_dir(dir);
    Ok(backup)
}
