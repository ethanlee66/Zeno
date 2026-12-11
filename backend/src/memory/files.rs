//! Memory file IO. Path constants live only here (not `pub`): callers go through functions so no other
//! module can hard-code a memory path. Also hosts the one-shot `memory-migrate` planner.
use super::{facts::{self, Entity, Fact, FactKind, Meta, Origin, Scope}, policy::{self, DomainNames, RowScope}};
use crate::{todos::Todos, util::{self, Lock, Result}};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

const SOUL: &str = "memory/SOUL.md";
const MEMORY: &str = "memory/MEMORY.md";
const DECISIONS: &str = "memory/DECISIONS.md";
const DOMAINS_DIR: &str = "memory/domains";
const ARCHIVE_DIR: &str = "memory/archive";
/// Archive of owner-archived global lines (`memory/archive/global.md`), one `## <target>` section per global file.
const GLOBAL_ARCHIVE: &str = "global";

fn domain_rel(id: &str) -> String { format!("{DOMAINS_DIR}/{id}.md") }
/// Entity page directory of a domain (`memory/domains/<id>/`), holding `people/` and `projects/`.
fn pages_rel(id: &str) -> String { format!("{DOMAINS_DIR}/{id}") }
/// `key` must satisfy `facts::valid_page_key` (checked by every caller that writes).
fn page_rel(id: &str, key: &str) -> String { format!("{DOMAINS_DIR}/{id}/{key}.md") }
fn archive_rel(id: &str) -> String { format!("{ARCHIVE_DIR}/{id}.md") }
fn read_rel(root: &Path, rel: &str) -> String { util::read_text(&root.join(rel)).unwrap_or_default() }

/// Persona file with line metadata tokens stripped (lines gain `mem:` ids from owner edits / checkup).
/// Starter memory files for a new data root (from the embedded `memory/*.example.md`), as (relative path, text).
pub fn starter_files() -> [(&'static str, &'static str); 3] {
    [
        (SOUL, include_str!("../../../memory/SOUL.example.md")),
        (MEMORY, include_str!("../../../memory/MEMORY.example.md")),
        (DECISIONS, include_str!("../../../memory/DECISIONS.example.md")),
    ]
}

pub fn soul_text(root: &Path) -> Result<String> {
    let raw = util::read_text(&root.join(SOUL))?;
    let mut out: Vec<String> = raw.replace("\r\n", "\n").lines().map(facts::strip_line_tokens).collect();
    if raw.ends_with('\n') { out.push(String::new()); }
    Ok(out.join("\n"))
}

/// Raw domain memory file (alias-resolved); empty for `all`/unknown domains.
pub fn read_domain_raw(root: &Path, domain: &str) -> String {
    match policy::resolve_scope(root, domain) {
        Ok(Scope::Domain(id)) => read_rel(root, &domain_rel(&id)),
        _ => String::new(),
    }
}

/// Relative file a memory proposal target writes to (`memory` / `decisions` / `soul` / `domain_memory`).
pub fn target_rel(root: &Path, target: &str, scope: &str) -> Result<String> {
    match target {
        "memory" => Ok(MEMORY.into()),
        "decisions" => Ok(DECISIONS.into()),
        "soul" => Ok(SOUL.into()),
        "domain_memory" => match policy::resolve_scope(root, scope)? {
            Scope::Global => Err("domain_memory 必须绑定单一明确域".into()),
            Scope::Domain(id) => Ok(domain_rel(&id)),
        },
        other => Err(format!("未知 memory target: {other}")),
    }
}

/// A resolved write target: file and owning domain (`None` for global files; domain files use kind sections).
pub(super) struct Target { pub rel: String, pub domain: Option<String> }

impl Target {
    /// Archive file paired with this target: the domain archive, or the shared global archive.
    fn archive_rel(&self) -> String { archive_rel(self.domain.as_deref().unwrap_or(GLOBAL_ARCHIVE)) }
}

pub(super) fn resolve_target(root: &Path, target: &str, scope: &str) -> Result<Target> {
    let rel = target_rel(root, target, scope)?;
    let domain = match policy::resolve_scope(root, scope)? { Scope::Domain(id) if target == "domain_memory" => Some(id), _ => None };
    Ok(Target { rel, domain })
}

pub(super) fn read_target(root: &Path, t: &Target) -> String { read_rel(root, &t.rel) }

/// Initial text of a memory file created by an approval (domain files get the §3.2 skeleton).
fn initial_text(root: &Path, t: &Target) -> String {
    match (t.rel.as_str(), &t.domain) {
        (MEMORY, _) => "# Zeno 长期记忆\n".into(),
        (DECISIONS, _) => "# 关键决策记录\n".into(),
        (SOUL, _) => "# Zeno 人格与红线\n".into(),
        (_, Some(id)) => {
            let label = Todos::new(root).registry().ok().and_then(|r| r.domains.iter().find(|d| d.id == *id).map(|d| d.label.clone())).unwrap_or_else(|| id.clone());
            domain_skeleton(&label)
        }
        _ => String::new(),
    }
}

/// One file of a bundle: the main memory file (`page: None`) or an entity page (`people/<slug>` …).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Doc { pub page: Option<String>, pub text: String }

/// A memory file together with its entity pages (§3.1 layer ③; global files have none). Every `mem:` id operation
/// addresses the whole bundle; `docs[0]` is the main file, pages follow sorted by key.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Bundle { pub docs: Vec<Doc> }

impl Bundle {
    pub fn main(&self) -> &str { &self.docs[0].text }
    pub fn page(&self, key: &str) -> Option<usize> { self.docs.iter().position(|d| d.page.as_deref() == Some(key)) }
    /// Every `mem:` id in the bundle.
    pub fn ids(&self) -> Vec<String> { self.docs.iter().flat_map(|d| facts::parse(&d.text, "", "all")).filter_map(|f| f.id).collect() }
    /// Parsed lines of every doc (page lines carry their page key; their section is the page title).
    pub fn facts(&self, domain: &str) -> Vec<Fact> {
        self.docs.iter().flat_map(|d| facts::parse(&d.text, "", domain).into_iter().map(|mut f| { f.page = d.page.clone(); f })).collect()
    }
    /// Gives every id-less bullet in every doc an id unique across the bundle; returns how many were added.
    pub fn with_ids(&mut self) -> usize {
        let mut used = self.ids();
        self.docs.iter_mut().map(|d| { let (text, n) = with_ids_in(&d.text, &mut used); d.text = text; n }).sum()
    }
}

/// Entity pages of a canonical domain on disk as `(key, path)`, sorted by key. Files whose names are not valid slugs
/// are ignored (never addressed, never written).
pub(super) fn page_paths(root: &Path, id: &str) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    for e in [Entity::Person, Entity::Project] {
        for p in std::fs::read_dir(root.join(pages_rel(id)).join(e.dir())).into_iter().flatten().flatten().map(|e| e.path()) {
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            if p.is_file() && p.extension().is_some_and(|x| x == "md") && facts::valid_slug(stem) { out.push((facts::page_key(e, stem), p)); }
        }
    }
    out.sort();
    out
}

fn read_pages(root: &Path, id: &str) -> Vec<(String, String)> {
    page_paths(root, id).into_iter().map(|(k, p)| (k, util::read_text(&p).unwrap_or_default())).collect()
}

/// Unlocked read of a target's bundle (main file text is empty when missing).
pub(super) fn read_bundle(root: &Path, t: &Target) -> Bundle {
    let pages = t.domain.as_deref().map(|id| read_pages(root, id)).unwrap_or_default();
    Bundle { docs: std::iter::once(Doc { page: None, text: read_target(root, t) }).chain(pages.into_iter().map(|(k, text)| Doc { page: Some(k), text })).collect() }
}

/// Single writer per domain (P5): the main file's lock covers its entity pages and is taken with the archive's lock,
/// so an edit of the whole bundle plus archive is one locked read-modify-write. `f` receives the bundle (a missing main
/// file starts as its skeleton) and the archive text. Every changed original is backed up first; files that gain text
/// are written before those that lose it, so an interrupted move duplicates a line instead of losing it. Pages emptied
/// by an edit are kept (checkup reports them).
pub(super) fn edit_bundle(root: &Path, t: &Target, label: &str, f: impl FnOnce(&mut Bundle, &mut String) -> Result<()>) -> Result<()> {
    let arel = t.archive_rel();
    let (_lock, _alock) = (file_lock(root, &t.rel)?, file_lock(root, &arel)?);
    let read = |rel: &str| -> Result<Option<String>> { let p = root.join(rel); if p.is_file() { util::read_text(&p).map(Some) } else { Ok(None) } };
    let main_before = read(&t.rel)?;
    let pages = t.domain.as_deref().map(|id| read_pages(root, id)).unwrap_or_default();
    let start_main = main_before.clone().unwrap_or_else(|| initial_text(root, t));
    let mut b = Bundle { docs: std::iter::once(Doc { page: None, text: start_main.clone() }).chain(pages.iter().map(|(k, text)| Doc { page: Some(k.clone()), text: text.clone() })).collect() };
    let arch_before = read(&arel)?;
    let mut arch = arch_before.clone().unwrap_or_default();
    f(&mut b, &mut arch)?;
    if b.docs.first().is_none_or(|d| d.page.is_some()) { return Err("记忆文件缺失".into()); }
    // (rel, original on disk, text handed to `f`, text after `f`)
    let mut changes = vec![(t.rel.clone(), main_before, start_main, std::mem::take(&mut b.docs[0].text))];
    for d in b.docs.drain(1..) {
        let (Some(id), Some(key)) = (t.domain.as_deref(), d.page) else { return Err("全局记忆没有实体页".into()) };
        if !facts::valid_page_key(&key) { return Err(format!("无效的实体页：{key}")); }
        let before = pages.iter().find(|(k, _)| *k == key).map(|(_, x)| x.clone());
        changes.push((page_rel(id, &key), before.clone(), before.unwrap_or_default(), d.text));
    }
    changes.push((arel, arch_before.clone(), arch_before.unwrap_or_default(), arch));
    let mut writes = vec![];
    for (rel, before, start, after) in changes {
        if after == start { continue; }
        if let Some(b) = &before { util::backup(root, &backup_name(label, &rel), b.as_bytes())?; }
        writes.push((after.len() >= before.as_deref().map_or(0, str::len), rel, after));
    }
    writes.sort_by_key(|w| !w.0);
    for (_, rel, text) in writes { util::atomic_write(&root.join(rel), text.as_bytes())?; }
    Ok(())
}

/// Backup name of one memory file: `<label>-<sanitized relative path>` (e.g. `memory-review-memory-domains-studio.md`),
/// so every backup says which file it holds and `util::backup` keeps the newest 20 per file — nightly writes to one
/// domain never rotate away another file's backups.
fn backup_name(label: &str, rel: &str) -> String {
    let path: String = rel.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') { c } else { '-' }).collect();
    format!("{label}-{path}")
}

fn file_lock(root: &Path, rel: &str) -> Result<Lock> { Lock::acquire(root, &format!("memory-file-{}.lock", util::sha256(rel, 16))) }

/// Appends an archived line: domain archives are flat lists under a title; the global archive groups lines under
/// `## <target>` so a restore knows which global file the line came from.
pub(super) fn archive_append(t: &Target, archive: &str, target: &str, line: &str) -> String {
    let base = if archive.trim().is_empty() { format!("# {} 归档记忆\n", t.domain.as_deref().unwrap_or(GLOBAL_ARCHIVE)) } else { archive.to_string() };
    if t.domain.is_some() { format!("{}\n{line}\n", base.trim_end()) } else { append_to_section(&base, target, line) }
}

/// Adds a `mem:` id to every bullet that lacks one, touching nothing else on the line (§3.3 lazy ids). Ids derive
/// from the text and are made unique within the document. Returns the new text and how many lines gained an id.
#[cfg(test)]
pub(super) fn with_ids(doc: &str) -> (String, usize) {
    let mut used: Vec<String> = facts::parse(doc, "", "all").into_iter().filter_map(|f| f.id).collect();
    with_ids_in(doc, &mut used)
}

/// `with_ids` with ids also kept unique against (and added to) `used`.
fn with_ids_in(doc: &str, used: &mut Vec<String>) -> (String, usize) {
    let (mut out, mut added, mut in_fence) = (vec![], 0, false);
    for line in doc.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; }
        let parts = (!in_fence).then(|| facts::bullet_body(t)).flatten().map(|body| facts::split_tokens(body.trim()));
        match parts {
            Some((b, mut meta)) if meta.id.is_none() && !facts::split_tag(b).1.trim().is_empty() => {
                let id = unique_id(facts::split_tag(b).1, used);
                used.push(id.clone());
                meta.id = Some(id);
                let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
                out.push(format!("{indent}{} {b}{}", &t[..1], meta.suffix()));
                added += 1;
            }
            _ => out.push(line.to_string()),
        }
    }
    if added == 0 { return (doc.to_string(), 0); }
    (format!("{}\n", out.join("\n").trim_end()), added)
}

/// Deterministic `mem:` id for `text` that is not in `used` (a counter is mixed in on collision).
pub(super) fn unique_id(text: &str, used: &[String]) -> String {
    let base = facts::mem_id(text);
    (0..).map(|n| if n == 0 { base.clone() } else { facts::mem_id(&format!("{text}#{n}")) }).find(|id| !used.contains(id)).unwrap_or(base)
}

/// Lazy id normalization of one existing memory file and its entity pages (metadata-only write under the lock, with a
/// backup).
pub(super) fn normalize_ids(root: &Path, t: &Target) -> Result<usize> {
    if !root.join(&t.rel).is_file() && t.domain.as_deref().is_none_or(|id| page_paths(root, id).is_empty()) { return Ok(0); }
    let mut added = 0;
    edit_bundle(root, t, "memory-ids", |b, _| { added = b.with_ids(); Ok(()) })?;
    Ok(added)
}

/// Every memory file the owner can browse and checkup inspects: global files (`memory` / `decisions` / `soul`) for
/// `None`, or the domain file. `id` must be canonical.
pub(super) fn scope_targets(domain: Option<&str>) -> Vec<(&'static str, Target)> {
    match domain {
        None => [("memory", MEMORY), ("decisions", DECISIONS), ("soul", SOUL)].into_iter()
            .map(|(name, rel)| (name, Target { rel: rel.into(), domain: None })).collect(),
        Some(id) => vec![("domain_memory", Target { rel: domain_rel(id), domain: Some(id.into()) })],
    }
}

/// A scope's archive text and its lines as `(target, fact)`: domain archives map to `domain_memory`; global archive
/// sections name their file (unknown sections fall back to `memory`).
pub(super) fn archived_facts(root: &Path, domain: Option<&str>) -> (String, Vec<(&'static str, Fact)>) {
    let rel = archive_rel(domain.unwrap_or(GLOBAL_ARCHIVE));
    let doc = read_rel(root, &rel);
    let list = facts::parse(&doc, &rel, domain.unwrap_or("all")).into_iter().map(|f| {
        let target = match (domain, f.section.as_str()) { (Some(_), _) => "domain_memory", (None, "decisions") => "decisions", (None, "soul") => "soul", _ => "memory" };
        (target, f)
    }).collect();
    (doc, list)
}

/// Memory / archive files on disk named after an id that is not a registered domain (relative paths).
pub(super) fn unknown_domain_files(root: &Path, ids: &[String]) -> Vec<String> {
    let mut out = vec![];
    for dir in [DOMAINS_DIR, ARCHIVE_DIR] {
        for p in std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().map(|e| e.path()) {
            let (Some(stem), Some(name)) = (p.file_stem().and_then(|s| s.to_str()), p.file_name().and_then(|s| s.to_str())) else { continue };
            let known = ids.iter().any(|i| i == stem) || (dir == ARCHIVE_DIR && stem == GLOBAL_ARCHIVE);
            if p.is_file() && name.ends_with(".md") && !stem.ends_with(".example") && !known { out.push(format!("{dir}/{name}")); }
            if p.is_dir() && dir == DOMAINS_DIR && !ids.iter().any(|i| i == name) { out.push(format!("{dir}/{name}/")); }
        }
    }
    out.sort();
    out
}

fn copy_dir(from: &Path, to: &Path) -> Result<usize> {
    let mut n = 0;
    for e in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let (p, ty) = (e.path(), e.file_type().map_err(|e| e.to_string())?);
        if ty.is_dir() { n += copy_dir(&p, &to.join(e.file_name()))?; }
        else if ty.is_file() { util::atomic_write(&to.join(e.file_name()), &util::read(&p)?)?; n += 1; }
    }
    Ok(n)
}

/// Copies every memory file (global files, domain files with their entity pages, archives) from `root` into the
/// scratch root `dest`, so proposed ops can be tried without touching the real files. Symlinks are skipped.
pub(super) fn copy_tree(root: &Path, dest: &Path) -> Result<usize> {
    let mut n = 0;
    for rel in [SOUL, MEMORY, DECISIONS] {
        let p = root.join(rel);
        if p.is_file() { util::atomic_write(&dest.join(rel), &util::read(&p)?)?; n += 1; }
    }
    for rel in [DOMAINS_DIR, ARCHIVE_DIR] { n += copy_dir(&root.join(rel), &dest.join(rel))?; }
    Ok(n)
}

/// Search-index inputs: `(path, domain)`; global files as `all`, domain files, their entity pages and archives under
/// their id.
pub fn index_files(root: &Path, domain_ids: &[String]) -> Vec<(PathBuf, String)> {
    let mut out = vec![];
    for id in domain_ids {
        for rel in [domain_rel(id), archive_rel(id)] {
            let p = root.join(rel);
            if p.is_file() { out.push((p, id.clone())); }
        }
        out.extend(page_paths(root, id).into_iter().map(|(_, p)| (p, id.clone())));
    }
    for rel in [MEMORY, DECISIONS] {
        let p = root.join(rel);
        if p.is_file() { out.push((p, "all".into())); }
    }
    out
}

/// Column index of the 域 cell in the first decisions-table header (defaults to 1).
fn decisions_domain_col(markdown: &str) -> usize {
    markdown.lines().map(str::trim).find(|l| l.starts_with('|') && !facts::is_table_separator(l))
        .and_then(|h| table_cells(h).iter().position(|c| c.trim() == "域")).unwrap_or(1)
}

fn table_cells(row: &str) -> Vec<String> {
    let t = row.trim();
    let inner = t.strip_prefix('|').unwrap_or(t);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').map(|c| c.trim().to_string()).collect()
}

/// Re-scopes a global-file bullet: attributed domain, else its legacy tag, else `all`.
fn attribute_fact(names: &[DomainNames], f: &mut Fact) {
    let tag = (f.domain != "all").then(|| f.domain.clone());
    f.domain = policy::attribute(names, tag.as_deref(), &f.text).or(tag).unwrap_or_else(|| "all".into());
}

fn global_facts(root: &Path, names: &[DomainNames]) -> Vec<Fact> {
    let mut out = facts::parse(&read_rel(root, MEMORY), MEMORY, "all");
    out.iter_mut().for_each(|f| attribute_fact(names, f));
    let dec = read_rel(root, DECISIONS);
    let col = decisions_domain_col(&dec);
    for mut f in facts::parse(&dec, DECISIONS, "all") {
        let cells: Vec<&str> = f.text.split(" | ").collect();
        if cells.len() > 1 {
            f.domain = match policy::decision_row_scope(names, cells.get(col).copied().unwrap_or("")) {
                RowScope::Global => "all".into(), RowScope::Domain(d) => d, RowScope::Unknown => "?".into(),
            };
        } else {
            attribute_fact(names, &mut f);
        }
        out.push(f);
    }
    out
}

/// All injectable facts: global files (lines attributed to a domain are re-scoped to it) + `domains/<id>.md`.
/// Facts inside a domain file always belong to that domain, whatever their legacy tag says.
pub fn load_all(root: &Path) -> Vec<Fact> {
    let names = policy::domain_names(root);
    let mut out = global_facts(root, &names);
    let mut domain_files: Vec<_> = std::fs::read_dir(root.join(DOMAINS_DIR)).into_iter().flatten().flatten()
        .map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
        .filter_map(|p| { let id = p.file_stem()?.to_str()?.to_string(); (!id.ends_with(".example")).then_some(id) })
        .collect();
    domain_files.sort();
    for id in domain_files {
        let rel = domain_rel(&id);
        out.extend(facts::parse(&read_rel(root, &rel), &rel, &id).into_iter().map(|mut f| { f.domain = id.clone(); f }));
    }
    out
}

/// Entity-page facts of one canonical domain (page key set, section = page title). Retrieved by query relevance only.
pub(super) fn load_pages(root: &Path, id: &str) -> Vec<Fact> {
    read_pages(root, id).into_iter().flat_map(|(key, text)| {
        let rel = page_rel(id, &key);
        facts::parse(&text, &rel, id).into_iter().map(move |mut f| { (f.domain, f.page) = (id.to_string(), Some(key.clone())); f })
    }).collect()
}

/// Entity-page facts of every domain directory on disk.
pub(super) fn load_all_pages(root: &Path) -> Vec<Fact> {
    let mut ids: Vec<String> = std::fs::read_dir(root.join(DOMAINS_DIR)).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_dir()).filter_map(|p| p.file_name()?.to_str().map(str::to_string)).collect();
    ids.sort();
    ids.iter().flat_map(|id| load_pages(root, id)).collect()
}

/// Archived facts of one canonical domain (`memory/archive/<id>.md`); never injected, only shown to MCP.
pub(super) fn load_archive(root: &Path, id: &str) -> Vec<Fact> {
    let rel = archive_rel(id);
    facts::parse(&read_rel(root, &rel), &rel, id).into_iter().map(|mut f| { f.domain = id.into(); f }).collect()
}

/// Global memory with every line attributed to a domain removed and tokens stripped (MCP `rules/memory`).
pub fn global_memory_text(root: &Path) -> Result<String> {
    let raw = util::read_text(&root.join(MEMORY))?;
    let names = policy::domain_names(root);
    let mut out = vec![];
    for line in raw.replace("\r\n", "\n").lines() {
        match facts::bullet_body(line.trim()) {
            Some(body) if is_domain_line(&names, body.trim()) => {}
            Some(_) => out.push(facts::strip_line_tokens(line)),
            None => out.push(line.to_string()),
        }
    }
    Ok(format!("{}\n", out.join("\n").trim_end()))
}

/// Memory paths for a single-domain CLI run (§10A): `(readable, denied)`. Readable = global profile files plus
/// the domain's own file, entity dir and archive; denied = every other domain's file/dir/archive (registered ids and
/// any leftover entries on disk) plus the cross-domain decisions ledger. `domain_id` must already be canonical.
pub fn scoped_read_paths(root: &Path, domain_id: &str, all_ids: &[String]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let own = |id: &str| [domain_rel(id), format!("{DOMAINS_DIR}/{id}"), archive_rel(id)];
    let readable = [SOUL.to_string(), MEMORY.to_string()].into_iter().chain(own(domain_id)).map(|r| root.join(r)).collect();
    let mut denied: Vec<PathBuf> = vec![root.join(DECISIONS)];
    for id in all_ids.iter().filter(|id| *id != domain_id) { denied.extend(own(id).into_iter().map(|r| root.join(r))); }
    for dir in [DOMAINS_DIR, ARCHIVE_DIR] {
        for p in std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().map(|e| e.path()) {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem != domain_id && !denied.contains(&p) { denied.push(p); }
        }
    }
    (readable, denied)
}

/// Decisions limited to header + rows whose 域 is System/empty/global (MCP `rules/decisions`).
pub fn global_decisions_text(root: &Path) -> Result<String> {
    let raw = util::read_text(&root.join(DECISIONS))?;
    let names = policy::domain_names(root);
    let col = decisions_domain_col(&raw);
    let (mut out, mut header_done) = (vec![], false);
    for line in raw.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if t.starts_with('|') {
            let sep = facts::is_table_separator(t);
            header_done |= sep;
            if sep || !header_done { out.push(line.to_string()); }
            else if policy::decision_row_scope(&names, table_cells(t).get(col).map_or("", String::as_str)) == RowScope::Global { out.push(facts::strip_line_tokens(line)); }
        } else if let Some(body) = facts::line_body(t) {
            if !is_domain_line(&names, &body) { out.push(facts::strip_line_tokens(line)); }
        } else {
            out.push(line.to_string());
        }
    }
    Ok(format!("{}\n", out.join("\n").trim_end()))
}

/// A global-file bullet that belongs to a domain (attributed, or tagged with any non-`all` tag).
fn is_domain_line(names: &[DomainNames], body: &str) -> bool {
    let (b, _) = facts::split_tokens(body);
    let (tag, text) = facts::split_tag(b);
    policy::attribute(names, tag.as_deref(), text).is_some() || tag.as_deref().is_some_and(|x| x != "all")
}

/// Profile section of the global memory with domain-attributed lines removed and tokens stripped.
pub(super) fn global_section(root: &Path, heading: &str) -> String {
    let names = policy::domain_names(root);
    let (norm, mut lines, mut inside) = (read_rel(root, MEMORY).replace("\r\n", "\n"), vec![], false);
    for line in norm.lines() {
        let t = line.trim();
        let level = t.chars().take_while(|c| *c == '#').count();
        if level > 0 && t[level..].starts_with(' ') {
            if inside && level <= 2 { break; }
            if t[level..].trim() == heading { inside = true; continue; }
        }
        if !inside { continue; }
        if facts::bullet_body(t).is_some_and(|body| is_domain_line(&names, body.trim())) { continue; }
        lines.push(facts::strip_line_tokens(line));
    }
    lines.join("\n").trim().into()
}

// ---------------------------------------------------------------------------------------------------------
// Migration (`zeno-runtime memory-migrate`)
// ---------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct FileChange { pub rel: String, pub before: Option<String>, pub after: String }

#[derive(Debug, Default)]
pub struct MigrationPlan { pub changes: Vec<FileChange>, pub moved: BTreeMap<String, usize> }

fn guess_kind(section: &str) -> FactKind {
    let has = |ks: &[&str]| ks.iter().any(|k| section.contains(k));
    if has(&["偏好", "习惯"]) { FactKind::Pref }
    else if has(&["规则", "约定", "决策", "决定"]) { FactKind::Rule }
    else if has(&["承诺"]) { FactKind::Commit }
    else if has(&["项目"]) { FactKind::Project }
    else if has(&["人物", "协作", "同事"]) { FactKind::Person }
    else { FactKind::Fact }
}

fn complete(meta: &Meta) -> bool { meta.id.is_some() && meta.kind.is_some() && meta.origin.is_some() && meta.seen.is_some() }

fn fill(mut meta: Meta, text: &str, kind: FactKind, seen: Option<String>, today: &str) -> Meta {
    meta.id = meta.id.or_else(|| Some(facts::mem_id(text)));
    meta.kind = meta.kind.or(Some(kind));
    meta.origin = meta.origin.or(Some(Origin::Legacy));
    meta.seen = meta.seen.or(seen).or_else(|| Some(today.into()));
    meta
}

struct Moved { domain: String, section: &'static str, line: String, text: String, id: String }

/// Rewrites one bullet (tokens added) or returns it as a move to a domain file. `names=None` means the
/// bullet is already in a domain file: nothing moves and any legacy tag is dropped.
fn migrate_bullet(line: &str, body: &str, section: &str, names: Option<&[DomainNames]>, today: &str, file_kind: Option<FactKind>) -> (Option<String>, Option<Moved>) {
    let (b, meta) = facts::split_tokens(body);
    let (tag, tagged_text) = facts::split_tag(b);
    let checkbox = tag.is_none() && tagged_text != b;
    if checkbox { return (Some(line.into()), None); }
    let target = names.and_then(|n| policy::attribute(n, tag.as_deref(), tagged_text));
    let drop_tag = names.is_none() || tag.as_deref().is_none_or(|t| t == "all" || target.is_some());
    let (text, legacy_date) = facts::split_legacy_date(if drop_tag { tagged_text } else { b });
    let kind = file_kind.unwrap_or_else(|| guess_kind(section));
    match target {
        Some(domain) => {
            let meta = fill(meta, text, kind, legacy_date, today);
            let section = if section == "基本档案" { "基本档案" } else { meta.kind.unwrap_or(kind).section() };
            let id = meta.id.clone().unwrap_or_default();
            (None, Some(Moved { domain, section, line: format!("- {}{}", text.trim(), meta.suffix()), text: text.into(), id }))
        }
        None if complete(&meta) && tag.is_none() && legacy_date.is_none() => (Some(line.into()), None),
        None => {
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            let meta = fill(meta, text, kind, legacy_date, today);
            (Some(format!("{indent}- {}{}", text.trim(), meta.suffix())), None)
        }
    }
}

fn migrate_global(raw: &str, names: &[DomainNames], today: &str, is_decisions: bool) -> (String, Vec<Moved>) {
    let (mut out, mut moved, mut section, mut in_fence) = (vec![], vec![], String::new(), false);
    let col = decisions_domain_col(raw);
    let (mut date_col, mut header_seen, mut in_table_body) = (None, false, false);
    // (heading index in `out`, moved count when the section started)
    let mut open: Option<(usize, usize)> = None;
    for line in raw.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; out.push(line.to_string()); continue; }
        if in_fence { out.push(line.to_string()); continue; }
        if t.starts_with('#') {
            drop_if_emptied(&mut out, open, moved.len());
            open = Some((out.len(), moved.len()));
            section = t.trim_start_matches('#').trim().into(); in_table_body = false; out.push(line.to_string()); continue;
        }
        if t.starts_with('|') {
            if facts::is_table_separator(t) { in_table_body = header_seen; out.push(line.to_string()); continue; }
            if !in_table_body {
                header_seen = true;
                date_col = table_cells(t).iter().position(|c| c == "日期");
                out.push(line.to_string());
                continue;
            }
            let cells = table_cells(t);
            let row_text = cells.iter().filter(|c| !c.is_empty()).cloned().collect::<Vec<_>>().join(" | ");
            let (row_body, meta) = facts::split_tokens(&row_text);
            let date = date_col.and_then(|i| cells.get(i)).filter(|d| facts::parse_day(d).is_some()).cloned();
            let dom_cell = cells.get(col).map_or(String::new(), |c| facts::strip_line_tokens(c));
            let kind = if is_decisions { FactKind::Rule } else { guess_kind(&section) };
            match policy::decision_row_scope(names, &dom_cell) {
                RowScope::Domain(d) if is_decisions => {
                    let content: Vec<String> = cells.iter().enumerate()
                        .filter(|(i, c)| Some(*i) != date_col && *i != col && !facts::strip_line_tokens(c).trim().is_empty())
                        .map(|(_, c)| facts::split_tokens(c).0.trim().to_string()).collect();
                    let text = content.join("；");
                    let meta = fill(meta, &text, kind, date, today);
                    let id = meta.id.clone().unwrap_or_default();
                    moved.push(Moved { domain: d, section: kind.section(), line: format!("- {text}{}", meta.suffix()), text, id });
                }
                _ if complete(&meta) => out.push(line.to_string()),
                _ => {
                    let meta = fill(meta, row_body, kind, date, today);
                    let stripped = facts::strip_line_tokens(line);
                    let base = stripped.trim_end().strip_suffix('|').unwrap_or(stripped.trim_end()).trim_end();
                    out.push(format!("{base}{} |", meta.suffix()));
                }
            }
            continue;
        }
        in_table_body = false;
        match facts::bullet_body(t).map(str::trim).filter(|b| !b.is_empty()) {
            Some(body) => {
                let (keep, mv) = migrate_bullet(line, body, &section, Some(names), today, is_decisions.then_some(FactKind::Rule));
                out.extend(keep);
                moved.extend(mv);
            }
            None => out.push(line.to_string()),
        }
    }
    drop_if_emptied(&mut out, open, moved.len());
    (format!("{}\n", out.join("\n").trim_end()), moved)
}

/// Drops a `## ` section whose lines all moved out in this run (only blank lines remain after its heading).
/// Sections that were already empty, or still hold any content, are kept.
fn drop_if_emptied(out: &mut Vec<String>, open: Option<(usize, usize)>, moved_now: usize) {
    let Some((h, moved_at_start)) = open else { return };
    if moved_now > moved_at_start && out[h].trim_start().starts_with("## ") && out[h + 1..].iter().all(|l| l.trim().is_empty()) {
        out.truncate(h);
    }
}

/// Skeleton for a registered domain that has no memory file yet (sections match `FactKind::section`).
fn domain_skeleton(label: &str) -> String {
    let secs = [FactKind::Person, FactKind::Project, FactKind::Rule, FactKind::Commit].map(|k| format!("## {}\n", k.section()));
    format!("# {label} 记忆\n\n{}", secs.join("\n"))
}

/// Appends `line` at the end of `## heading` (creating the section at the end when missing).
pub(super) fn append_to_section(existing: &str, heading: &str, line: &str) -> String {
    let h2 = format!("## {heading}");
    let lines: Vec<&str> = existing.lines().collect();
    if let Some(h) = lines.iter().position(|l| l.trim() == h2) {
        let end = lines.iter().enumerate().skip(h + 1).find(|(_, l)| l.trim_start().starts_with("## ")).map_or(lines.len(), |(i, _)| i);
        let mut out: Vec<&str> = lines[..end].to_vec();
        while out.last().is_some_and(|l| l.trim().is_empty()) { out.pop(); }
        if out.len() == h + 1 { out.push(""); }
        out.push(line);
        if end < lines.len() { out.push(""); out.extend_from_slice(&lines[end..]); }
        return format!("{}\n", out.join("\n"));
    }
    format!("{}\n\n{h2}\n\n{line}\n", existing.trim_end())
}

/// Plans the v2 migration without writing anything. Idempotent: planning on a migrated tree yields no changes.
pub fn plan_migration(root: &Path, today: &str) -> Result<MigrationPlan> {
    let reg = Todos::new(root).registry()?;
    let names = policy::domain_names(root);
    let mut plan = MigrationPlan::default();
    let mut moves: Vec<Moved> = vec![];
    for (rel, is_dec) in [(MEMORY, false), (DECISIONS, true)] {
        let path = root.join(rel);
        if !path.is_file() { continue; }
        let before = util::read_text(&path)?;
        let (after, mv) = migrate_global(&before, &names, today, is_dec);
        moves.extend(mv);
        if after != before { plan.changes.push(FileChange { rel: rel.into(), before: Some(before), after }); }
    }
    for d in &reg.domains {
        let rel = domain_rel(&d.id);
        let path = root.join(&rel);
        let mine: Vec<&Moved> = moves.iter().filter(|m| m.domain == d.id).collect();
        let before = if path.is_file() { Some(util::read_text(&path)?) } else { None };
        let base = before.clone().unwrap_or_else(|| domain_skeleton(&d.label));
        let mut after = migrate_domain_file(&base, today);
        let mut existing = facts::parse(&after, &rel, &d.id);
        let mut count = 0;
        for m in mine {
            if existing.iter().any(|f| f.id.as_deref() == Some(m.id.as_str()) || facts::near_duplicate(&f.text, &m.text)) { continue; }
            after = append_to_section(&after, m.section, &m.line);
            existing = facts::parse(&after, &rel, &d.id);
            count += 1;
        }
        if count > 0 { plan.moved.insert(d.id.clone(), count); }
        if before.as_deref() != Some(after.as_str()) { plan.changes.push(FileChange { rel, before, after }); }
    }
    Ok(plan)
}

/// Domain-file lines only gain tokens; nothing moves out of a domain file.
fn migrate_domain_file(raw: &str, today: &str) -> String {
    let (mut out, mut section, mut in_fence) = (vec![], String::new(), false);
    for line in raw.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; out.push(line.to_string()); continue; }
        if in_fence { out.push(line.to_string()); continue; }
        if t.starts_with('#') { section = t.trim_start_matches('#').trim().into(); out.push(line.to_string()); continue; }
        match facts::bullet_body(t).map(str::trim).filter(|b| !b.is_empty()) {
            Some(body) => out.extend(migrate_bullet(line, body, &section, None, today, None).0),
            None => out.push(line.to_string()),
        }
    }
    format!("{}\n", out.join("\n").trim_end())
}

/// Line diff (LCS) in unified style, whole file as one hunk.
pub fn render_diff(change: &FileChange) -> String {
    let a: Vec<&str> = change.before.as_deref().map_or(vec![], |b| b.lines().collect());
    let b: Vec<&str> = change.after.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() { for j in (0..m).rev() { dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) }; } }
    let from = if change.before.is_some() { format!("a/{}", change.rel) } else { "/dev/null".into() };
    let mut out = format!("--- {from}\n+++ b/{}\n@@ -1,{n} +1,{m} @@\n", change.rel);
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] { out.push_str(&format!(" {}\n", a[i])); i += 1; j += 1; }
        else if i < n && (j == m || dp[i + 1][j] >= dp[i][j + 1]) { out.push_str(&format!("-{}\n", a[i])); i += 1; }
        else { out.push_str(&format!("+{}\n", b[j])); j += 1; }
    }
    out
}

impl MigrationPlan {
    pub fn render(&self) -> String {
        if self.changes.is_empty() { return "memory-migrate: 无需变更（已是 v2 格式）\n".into(); }
        let moved = self.moved.iter().map(|(d, n)| format!("{d}={n}")).collect::<Vec<_>>().join(", ");
        let mut out = format!("memory-migrate: {} 个文件将变更；迁入域文件：{}\n\n", self.changes.len(), if moved.is_empty() { "无".into() } else { moved });
        for c in &self.changes { out.push_str(&render_diff(c)); out.push('\n'); }
        out
    }
}

/// Backs up every touched original to `state/backups/memory-<stamp>/` then writes atomically.
pub fn apply_migration(root: &Path, plan: &MigrationPlan, stamp: &str) -> Result<PathBuf> {
    let _lock = Lock::acquire(root, "memory-migrate.lock")?;
    let backup = root.join("state/backups").join(format!("memory-{stamp}"));
    for c in &plan.changes {
        if let Some(before) = &c.before { util::atomic_write(&backup.join(&c.rel), before.as_bytes())?; }
    }
    for c in &plan.changes {
        let path = root.join(&c.rel);
        let current = if path.is_file() { Some(util::read_text(&path)?) } else { None };
        if current != c.before { return Err(format!("{} 在规划后被修改，已中止（未写入后续文件）", c.rel)); }
        util::atomic_write(&root.join(&c.rel), c.after.as_bytes())?;
    }
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;
    use serde_json::json;

    fn fixture() -> tempfile::TempDir {
        let root = root_with_domains(json!([
            {"id": "family", "label": "家庭", "isolation": "strict"},
            {"id": "personal", "label": "个人", "aliases": ["私聊"], "is_default": true},
            {"id": "company", "label": "Acme", "aliases": ["acme", "公司"], "isolation": "strict", "work": true},
            {"id": "studio", "label": "Studio", "aliases": ["side", "副业"], "isolation": "strict", "work": true}
        ]));
        let r = root.path();
        util::atomic_write(&r.join(MEMORY), "# Long-Term Memory\n\n> 说明\n\n## 基本档案\n- **使用者**：测试主人\n- **公司主线（Acme）**：内网 GitLab\n- **副业创业主线（Studio）**：CNB\n\n## 偏好与习惯\n- 汇报采用精炼清单。\n- 严格遵守 Acme / Studio 的隔离\n- [side] 报价走工单（2026-12-01）\n\n## 关键项目与协作人物备忘\n- **Acme · 看板**：协作同事甲、乙。\n- **家庭 · 纪念日**：12 月 20 日\n".as_bytes()).unwrap();
        util::atomic_write(&r.join(DECISIONS), "# Decisions\n\n| 日期 | 域 | 决策内容 | 背景 / 备注 |\n| :--- | :--- | :--- | :--- |\n| 2026-12-03 | System | 建立统一工作区 | 分目录 |\n| 2026-12-04 | Studio | 报价不打折 | 合伙人定 |\n".as_bytes()).unwrap();
        root
    }

    #[test]
    fn migration_dry_run_apply_and_idempotency() {
        let root = fixture();
        let r = root.path();
        let plan = plan_migration(r, "2026-12-08").unwrap();
        assert!(!r.join(DOMAINS_DIR).exists(), "dry-run must not write");
        let get = |rel: &str| plan.changes.iter().find(|c| c.rel == rel).unwrap().after.clone();
        let mem = get(MEMORY);
        assert!(mem.contains("- **使用者**：测试主人 `mem:") && mem.contains("`kind:fact` `by:legacy` `seen:2026-12-08`"));
        assert!(mem.contains("- 汇报采用精炼清单。 `mem:") && mem.contains("`kind:pref`") && mem.contains("严格遵守 Acme / Studio 的隔离 `mem:"));
        assert!(!mem.contains("公司主线") && !mem.contains("报价") && !mem.contains("看板") && !mem.contains("纪念日"));
        let company = get(&domain_rel("company"));
        assert!(company.starts_with("# Acme 记忆\n") && company.contains("## 基本档案\n\n- **公司主线（Acme）**：内网 GitLab `mem:") && company.contains("## 项目\n\n- **Acme · 看板**"));
        let studio = get(&domain_rel("studio"));
        assert!(studio.contains("- 报价走工单 `mem:") && studio.contains("`seen:2026-12-01`") && studio.contains("- 报价不打折；合伙人定 `mem:") && studio.contains("`kind:rule` `by:legacy` `seen:2026-12-04`"));
        assert!(get(&domain_rel("family")).contains("纪念日"));
        // Every registered domain without a file gets a skeleton, even with nothing moved in.
        assert_eq!(get(&domain_rel("personal")), "# 个人 记忆\n\n## 人物\n\n## 项目\n\n## 偏好与规则\n\n## 长期承诺\n");
        assert!(company.contains("## 人物\n\n## 项目\n\n- **Acme · 看板**") && company.contains("## 长期承诺\n\n## 基本档案\n\n- **公司主线"));
        // A section emptied by the move is dropped; sections that keep content stay.
        assert!(!mem.contains("## 关键项目与协作人物备忘") && mem.contains("## 基本档案\n- **使用者**") && mem.contains("## 偏好与习惯"));
        let dec = get(DECISIONS);
        assert!(dec.contains("| 2026-12-03 | System | 建立统一工作区 | 分目录 `mem:") && dec.contains("`seen:2026-12-03` |") && !dec.contains("报价不打折"));
        let diff = plan.render();
        assert!(diff.contains("--- a/memory/MEMORY.md") && diff.contains("--- /dev/null\n+++ b/memory/domains/company.md") && diff.contains("-- **公司主线（Acme）**"));

        let backup = apply_migration(r, &plan, "test").unwrap();
        assert!(util::read_text(&backup.join(MEMORY)).unwrap().contains("公司主线") && !backup.join(domain_rel("company")).exists());
        assert_eq!(read_rel(r, MEMORY), mem);
        let again = plan_migration(r, "2026-12-09").unwrap();
        assert!(again.changes.is_empty(), "{}", again.render());

        let facts = load_all(r);
        let f = facts.iter().find(|f| f.text.starts_with("报价不打折")).unwrap();
        assert_eq!((f.domain.as_str(), f.kind, f.origin), ("studio", Some(FactKind::Rule), Some(Origin::Legacy)));
    }

    #[test]
    fn only_sections_emptied_by_this_run_are_dropped() {
        let n = vec![DomainNames::new("company", "Acme", &[])];
        let raw = "# M\n\n## 原本就空\n\n## 全部迁出\n- **Acme · a**\n- **Acme · b**\n\n## 有说明\n> 备注\n- **Acme · c**\n\n## 部分迁出\n- **Acme · d**\n- 全局事实\n";
        let (out, moved) = migrate_global(raw, &n, "2026-12-08", false);
        assert_eq!(moved.len(), 4);
        assert!(out.contains("## 原本就空\n\n## 有说明\n> 备注\n\n## 部分迁出\n- 全局事实 `mem:") && !out.contains("全部迁出"), "{out}");
        assert_eq!(migrate_global(&out, &n, "2026-12-08", false).0, out);
    }

    #[test]
    fn global_views_drop_domain_lines() {
        let root = fixture();
        let r = root.path();
        let mem = global_memory_text(r).unwrap();
        assert!(mem.contains("测试主人") && mem.contains("汇报采用精炼清单") && mem.contains("## 关键项目"));
        assert!(!mem.contains("公司主线") && !mem.contains("报价") && !mem.contains("看板") && !mem.contains("纪念日"));
        let dec = global_decisions_text(r).unwrap();
        assert!(dec.contains("| 日期 | 域 |") && dec.contains("建立统一工作区") && !dec.contains("报价不打折"));
        apply_migration(r, &plan_migration(r, "2026-12-08").unwrap(), "t").unwrap();
        let (mem, dec) = (global_memory_text(r).unwrap(), global_decisions_text(r).unwrap());
        assert!(!mem.contains("`mem:") && !dec.contains("`mem:") && dec.contains("| 2026-12-03 | System | 建立统一工作区 | 分目录 |"));
        assert_eq!(global_section(r, "基本档案"), "- **使用者**：测试主人");
    }

    #[test]
    fn target_and_index_paths() {
        let root = fixture();
        let r = root.path();
        assert_eq!(target_rel(r, "domain_memory", "side").unwrap(), "memory/domains/studio.md");
        assert!(target_rel(r, "domain_memory", "global").is_err() && target_rel(r, "x", "global").is_err());
        assert_eq!(target_rel(r, "soul", "global").unwrap(), SOUL);
        util::atomic_write(&r.join(archive_rel("studio")), b"- old\n").unwrap();
        util::atomic_write(&r.join(domain_rel("company")), b"- x\n").unwrap();
        util::atomic_write(&r.join(page_rel("studio", "people/zhang-san")), b"# Zhang San\n- x\n").unwrap();
        util::atomic_write(&r.join(page_rel("studio", "projects/p-0a0b0c0d")), b"# x\n").unwrap();
        util::atomic_write(&r.join(format!("{DOMAINS_DIR}/studio/people/Bad Name.md")), b"- not a page\n").unwrap();
        let idx = index_files(r, &["company".into(), "studio".into()]);
        let doms: Vec<_> = idx.iter().map(|(p, d)| (p.strip_prefix(r).unwrap().to_string_lossy().into_owned(), d.clone())).collect();
        assert_eq!(doms, vec![
            (domain_rel("company"), "company".into()), (archive_rel("studio"), "studio".into()),
            (page_rel("studio", "people/zhang-san"), "studio".into()), (page_rel("studio", "projects/p-0a0b0c0d"), "studio".into()),
            (MEMORY.into(), "all".into()), (DECISIONS.into(), "all".into()),
        ], "entity pages are indexed under their domain; invalid page names are skipped");
        assert!(load_all_pages(r).iter().all(|f| f.domain == "studio" && f.page.as_deref() == Some("people/zhang-san") && f.section == "Zhang San"));
        assert!(load_all(r).iter().all(|f| f.page.is_none()), "pages are not part of the always-loaded set");
    }

    #[test]
    fn scoped_paths_cover_own_page_dir_and_deny_other_domains_pages() {
        let root = fixture();
        let r = root.path();
        let ids: Vec<String> = ["family", "personal", "company", "studio"].map(String::from).to_vec();
        for (id, key) in [("company", "people/a"), ("studio", "projects/b"), ("ghost", "people/c")] { util::atomic_write(&r.join(page_rel(id, key)), b"# t\n").unwrap(); }
        let (readable, denied) = scoped_read_paths(r, "company", &ids);
        let page = r.join(page_rel("company", "people/a"));
        assert!(readable.iter().any(|p| page.starts_with(p) && p.ends_with("domains/company")), "{readable:?}");
        assert!(!denied.iter().any(|p| page.starts_with(p)), "own pages are never denied");
        for other in ["studio", "family", "ghost"] {
            let dir = r.join(pages_rel(other));
            assert!(denied.contains(&dir), "{other} page dir must be denied: {denied:?}");
        }
        let studio_page = r.join(page_rel("studio", "projects/b"));
        assert!(!readable.iter().any(|p| studio_page.starts_with(p)));
    }

    #[test]
    fn backups_name_their_file_and_rotate_per_file() {
        let root = fixture();
        let r = root.path();
        let edit = |domain: &str, n: usize| {
            let t = resolve_target(r, "domain_memory", domain).unwrap();
            edit_bundle(r, &t, "memory-review", |b, _| { b.docs[0].text = format!("{}- 第 {n} 条\n", b.docs[0].text); Ok(()) }).unwrap();
        };
        edit("personal", 0);
        edit("personal", 1);
        for n in 0..25 { edit("studio", n); }
        let names: Vec<String> = std::fs::read_dir(r.join("state/backups")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let count = |prefix: &str| names.iter().filter(|n| n.starts_with(prefix)).count();
        assert_eq!(count("memory-review-memory-domains-studio.md-"), 20, "{names:?}");
        assert_eq!(count("memory-review-memory-domains-personal.md-"), 1, "another file's backup survives nightly writes elsewhere");
        assert_eq!(backup_name("memory-owner", &page_rel("studio", "people/zhang-san")), "memory-owner-memory-domains-studio-people-zhang-san.md");
    }
}
