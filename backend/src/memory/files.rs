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
/// Entity pages of the global layer (`memory/people/*.md`, `memory/projects/*.md`): the pool's people and projects.
const GLOBAL_PAGES_DIR: &str = "memory";
/// Archive of owner-archived global lines (`memory/archive/global.md`), one `## <target>` section per global file.
const GLOBAL_ARCHIVE: &str = "global";

fn domain_rel(id: &str) -> String { format!("{DOMAINS_DIR}/{id}.md") }
/// Entity page directory of a domain (`memory/domains/<id>/`), holding `people/` and `projects/`.
fn pages_rel(id: &str) -> String { format!("{DOMAINS_DIR}/{id}") }
/// `key` must satisfy `facts::valid_page_key` (checked by every caller that writes). `dir` is a pages directory
/// (`pages_rel(id)` or `GLOBAL_PAGES_DIR`).
fn page_rel(dir: &str, key: &str) -> String { format!("{dir}/{key}.md") }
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

/// Raw domain memory file (alias-resolved); empty for `all`/unknown domains and the pool (whose memory is global).
pub fn read_domain_raw(root: &Path, domain: &str) -> String {
    match policy::resolve_scope(root, domain) {
        Ok(Scope::Domain(id)) => read_rel(root, &domain_rel(&id)),
        _ => String::new(),
    }
}

/// Relative file a memory proposal target writes to (`memory` / `decisions` / `soul` / `domain_memory`). The pool has
/// no `domain_memory` (its memory is the global `memory` file).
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

/// A resolved write target: file, owning domain (`None` for global files; domain files use kind sections) and the
/// entity pages directory of its bundle (domain files and the global `memory` file have pages; decisions / soul none).
pub(super) struct Target { pub rel: String, pub domain: Option<String>, pub pages: Option<String> }

impl Target {
    /// Archive file paired with this target: the domain archive, or the shared global archive.
    fn archive_rel(&self) -> String { archive_rel(self.domain.as_deref().unwrap_or(GLOBAL_ARCHIVE)) }
    fn domain(id: &str) -> Self { Self { rel: domain_rel(id), domain: Some(id.into()), pages: Some(pages_rel(id)) } }
    fn global(rel: &str) -> Self { Self { rel: rel.into(), domain: None, pages: (rel == MEMORY).then(|| GLOBAL_PAGES_DIR.into()) } }
}

pub(super) fn resolve_target(root: &Path, target: &str, scope: &str) -> Result<Target> {
    let rel = target_rel(root, target, scope)?;
    Ok(match policy::resolve_scope(root, scope)? { Scope::Domain(id) if target == "domain_memory" => Target::domain(&id), _ => Target::global(&rel) })
}

pub(super) fn read_target(root: &Path, t: &Target) -> String { read_rel(root, &t.rel) }

/// Initial text of a memory file created by an approval (domain files get the §3.2 skeleton; the pool never has a
/// domain target, so it never gets one).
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

/// A memory file together with its entity pages (§3.1 layer ③; of global files only `memory` has them, under
/// `memory/people|projects/`). Every `mem:` id operation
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

/// Entity pages under a pages directory (`pages_rel(id)` / `GLOBAL_PAGES_DIR`) on disk as `(key, path)`, sorted by
/// key. Files whose names are not valid slugs are ignored (never addressed, never written).
fn page_paths_in(root: &Path, dir: &str) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    for e in [Entity::Person, Entity::Project] {
        for p in std::fs::read_dir(root.join(dir).join(e.dir())).into_iter().flatten().flatten().map(|e| e.path()) {
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            if p.is_file() && p.extension().is_some_and(|x| x == "md") && facts::valid_slug(stem) { out.push((facts::page_key(e, stem), p)); }
        }
    }
    out.sort();
    out
}

/// Entity pages of a canonical domain (`memory/domains/<id>/`).
pub(super) fn page_paths(root: &Path, id: &str) -> Vec<(String, PathBuf)> { page_paths_in(root, &pages_rel(id)) }

fn read_pages(root: &Path, dir: &str) -> Vec<(String, String)> {
    page_paths_in(root, dir).into_iter().map(|(k, p)| (k, util::read_text(&p).unwrap_or_default())).collect()
}

/// Unlocked read of a target's bundle (main file text is empty when missing).
pub(super) fn read_bundle(root: &Path, t: &Target) -> Bundle {
    let pages = t.pages.as_deref().map(|dir| read_pages(root, dir)).unwrap_or_default();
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
    let pages = t.pages.as_deref().map(|dir| read_pages(root, dir)).unwrap_or_default();
    let start_main = main_before.clone().unwrap_or_else(|| initial_text(root, t));
    let mut b = Bundle { docs: std::iter::once(Doc { page: None, text: start_main.clone() }).chain(pages.iter().map(|(k, text)| Doc { page: Some(k.clone()), text: text.clone() })).collect() };
    let arch_before = read(&arel)?;
    let mut arch = arch_before.clone().unwrap_or_default();
    f(&mut b, &mut arch)?;
    if b.docs.first().is_none_or(|d| d.page.is_some()) { return Err("记忆文件缺失".into()); }
    // (rel, original on disk, text handed to `f`, text after `f`)
    let mut changes = vec![(t.rel.clone(), main_before, start_main, std::mem::take(&mut b.docs[0].text))];
    for d in b.docs.drain(1..) {
        let (Some(dir), Some(key)) = (t.pages.as_deref(), d.page) else { return Err("该记忆文件没有实体页".into()) };
        if !facts::valid_page_key(&key) { return Err(format!("无效的实体页：{key}")); }
        let before = pages.iter().find(|(k, _)| *k == key).map(|(_, x)| x.clone());
        changes.push((page_rel(dir, &key), before.clone(), before.unwrap_or_default(), d.text));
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
    if !root.join(&t.rel).is_file() && t.pages.as_deref().is_none_or(|dir| page_paths_in(root, dir).is_empty()) { return Ok(0); }
    let mut added = 0;
    edit_bundle(root, t, "memory-ids", |b, _| { added = b.with_ids(); Ok(()) })?;
    Ok(added)
}

/// Every memory file the owner can browse and checkup inspects: global files (`memory` with the global entity pages,
/// `decisions`, `soul`) for `None`, or the domain file. `id` must be canonical.
pub(super) fn scope_targets(domain: Option<&str>) -> Vec<(&'static str, Target)> {
    match domain {
        None => [("memory", MEMORY), ("decisions", DECISIONS), ("soul", SOUL)].into_iter().map(|(name, rel)| (name, Target::global(rel))).collect(),
        Some(id) => vec![("domain_memory", Target::domain(id))],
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
    for e in [Entity::Person, Entity::Project] { let rel = format!("{GLOBAL_PAGES_DIR}/{}", e.dir()); n += copy_dir(&root.join(&rel), &dest.join(&rel))?; }
    Ok(n)
}

/// Search-index inputs: `(path, domain)`; global files and the global entity pages as `all`, domain files, their
/// entity pages and archives under their id. The pool has no domain files: a leftover legacy pool file (not yet
/// merged by `memory-merge-pool`) is ignored like every other reader ignores it.
pub fn index_files(root: &Path, domain_ids: &[String]) -> Vec<(PathBuf, String)> {
    let pool = policy::pool_id(root);
    let mut out = vec![];
    for id in domain_ids.iter().filter(|id| pool.as_deref() != Some(id.as_str())) {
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
    out.extend(page_paths_in(root, GLOBAL_PAGES_DIR).into_iter().map(|(_, p)| (p, "all".into())));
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

/// Re-scopes a global-file bullet: attributed domain, else its legacy tag, else `all` (a tag naming the pool is
/// global).
fn attribute_fact(names: &[DomainNames], f: &mut Fact) {
    let tag = (f.domain != "all" && !policy::names_pool(names, &f.domain)).then(|| f.domain.clone());
    f.domain = policy::attribute(names, tag.as_deref(), &f.text).or(tag).unwrap_or_else(|| "all".into());
}

/// Lines of a global file's main text attributed to a domain (`attribute_fact`) as `(mem id, domain)`; empty for a
/// domain file (`file_domain` set), whose lines all belong to it. They must stay in the global file, which re-scopes
/// them at read time: on a global entity page they would be read as `all`.
pub(super) fn attributed_ids(root: &Path, file_domain: Option<&str>, main: &str) -> Vec<(String, String)> {
    if file_domain.is_some() { return vec![]; }
    let names = policy::domain_names(root);
    facts::parse(main, "", "all").into_iter().filter_map(|mut f| { attribute_fact(&names, &mut f); (f.domain != "all").then_some((f.id?, f.domain)) }).collect()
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
/// Facts inside a domain file always belong to that domain, whatever their legacy tag says. The pool has no domain
/// file: a leftover `memory/domains/<pool>.md` is not read (`memory-merge-pool` merges it; the checkup reports it).
pub fn load_all(root: &Path) -> Vec<Fact> {
    let names = policy::domain_names(root);
    let pool = policy::pool_id(root);
    let mut out = global_facts(root, &names);
    let mut domain_files: Vec<_> = std::fs::read_dir(root.join(DOMAINS_DIR)).into_iter().flatten().flatten()
        .map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
        .filter_map(|p| { let id = p.file_stem()?.to_str()?.to_string(); (!id.ends_with(".example") && pool.as_deref() != Some(id.as_str())).then_some(id) })
        .collect();
    domain_files.sort();
    for id in domain_files {
        let rel = domain_rel(&id);
        out.extend(facts::parse(&read_rel(root, &rel), &rel, &id).into_iter().map(|mut f| { f.domain = id.clone(); f }));
    }
    out
}

/// Entity-page facts under a pages directory, scoped to `domain` (page key set, section = page title).
fn load_pages_in(root: &Path, dir: &str, domain: &str) -> Vec<Fact> {
    read_pages(root, dir).into_iter().flat_map(|(key, text)| {
        let rel = page_rel(dir, &key);
        facts::parse(&text, &rel, domain).into_iter().map(move |mut f| { (f.domain, f.page) = (domain.to_string(), Some(key.clone())); f })
    }).collect()
}

/// Entity-page facts of the global layer (`memory/people|projects/`, domain `all`).
pub(super) fn load_global_pages(root: &Path) -> Vec<Fact> { load_pages_in(root, GLOBAL_PAGES_DIR, "all") }

/// Entity-page facts of one canonical domain (page key set, section = page title). Retrieved by query relevance only.
/// The pool's pages are the global ones.
pub(super) fn load_pages(root: &Path, id: &str) -> Vec<Fact> {
    if policy::pool_id(root).as_deref() == Some(id) { return load_global_pages(root); }
    load_pages_in(root, &pages_rel(id), id)
}

/// Entity-page facts of every domain directory on disk (never the pool's: it has none) plus the global layer's pages.
pub(super) fn load_all_pages(root: &Path) -> Vec<Fact> {
    let pool = policy::pool_id(root);
    let mut ids: Vec<String> = std::fs::read_dir(root.join(DOMAINS_DIR)).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_dir()).filter_map(|p| p.file_name()?.to_str().map(str::to_string)).filter(|id| pool.as_deref() != Some(id.as_str())).collect();
    ids.sort();
    let mut out = load_global_pages(root);
    out.extend(ids.iter().flat_map(|id| load_pages_in(root, &pages_rel(id), id)));
    out
}

/// Global `memory` lines the pool's own writers (nightly dream) may see and address: `MEMORY.md` lines not attributed
/// to any domain, then the global entity pages' lines (page key set). Lines attributed to a strict domain never reach
/// the pool's prompt.
pub(super) fn global_memory_lines(root: &Path) -> Vec<Fact> {
    let names = policy::domain_names(root);
    let mut out = facts::parse(&read_rel(root, MEMORY), MEMORY, "all");
    out.iter_mut().for_each(|f| attribute_fact(&names, f));
    out.retain(|f| f.domain == "all");
    out.extend(load_pages_in(root, GLOBAL_PAGES_DIR, "all"));
    out
}

/// Archived facts of one canonical domain (`memory/archive/<id>.md`); never injected, only shown to MCP. The pool has
/// no archive of its own (its lines archive into the global archive): a leftover legacy pool archive is not read.
pub(super) fn load_archive(root: &Path, id: &str) -> Vec<Fact> {
    if policy::pool_id(root).as_deref() == Some(id) { return vec![]; }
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

/// Memory paths for a single-domain CLI run (§10A): `(readable, denied)`. Readable = the global layer (profile
/// files and the global entity pages `memory/people|projects/`, read-only) plus the domain's own file, entity dir and
/// archive; denied = every other domain's file/dir/archive (registered ids and any leftover entries on disk) plus the
/// cross-domain decisions ledger. The pool has no domain files (its memory is the global layer): a leftover legacy
/// pool file (not yet merged; it never passed the global guard) is denied to every session, the pool's included.
/// `domain_id` must already be canonical.
pub fn scoped_read_paths(root: &Path, domain_id: &str, all_ids: &[String]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let own = |id: &str| [domain_rel(id), format!("{DOMAINS_DIR}/{id}"), archive_rel(id)];
    let is_pool = policy::pool_id(root).as_deref() == Some(domain_id);
    let global = [SOUL.to_string(), MEMORY.to_string()].into_iter().chain([Entity::Person, Entity::Project].map(|e| format!("{GLOBAL_PAGES_DIR}/{}", e.dir())));
    let readable = global.chain(own(domain_id).into_iter().filter(|_| !is_pool)).map(|r| root.join(r)).collect();
    let mut denied: Vec<PathBuf> = vec![root.join(DECISIONS)];
    for id in all_ids.iter().filter(|id| *id != domain_id || is_pool) { denied.extend(own(id).into_iter().map(|r| root.join(r))); }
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

/// A global-file bullet that belongs to a domain (attributed, or tagged with any non-`all` tag other than the pool).
fn is_domain_line(names: &[DomainNames], body: &str) -> bool {
    let (b, _) = facts::split_tokens(body);
    let (tag, text) = facts::split_tag(b);
    policy::attribute(names, tag.as_deref(), text).is_some() || tag.as_deref().is_some_and(|x| x != "all" && !policy::names_pool(names, x))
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
    let pool_tag = names.zip(tag.as_deref()).is_some_and(|(n, t)| policy::names_pool(n, t));
    let drop_tag = names.is_none() || pool_tag || tag.as_deref().is_none_or(|t| t == "all" || target.is_some());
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

/// Plans the v2 migration without writing anything. Idempotent: planning on a migrated tree yields no changes. The
/// pool never gets a domain file (its lines stay global; legacy pool files are `memory-merge-pool`'s job).
pub fn plan_migration(root: &Path, today: &str) -> Result<MigrationPlan> {
    let reg = Todos::new(root).registry()?;
    let pool = policy::pool_domain(&reg);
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
    for d in reg.domains.iter().filter(|d| pool.as_deref() != Some(d.id.as_str())) {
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

// ---------------------------------------------------------------------------------------------------------
// Pool merge (`zeno-runtime memory-merge-pool`, and automatically at `zeno-server` start): the pool's legacy domain
// memory joins the global layer and the legacy files go away
// ---------------------------------------------------------------------------------------------------------

/// A legacy line that names strict workspaces (`domains`: distinct ids, sorted; `term`: one marker found) and so cannot
/// join the global layer. Naming exactly one workspace it moves into that workspace's memory; naming several it is
/// archived (see [`plan_domain_into_global`]).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldLine { pub rel: String, pub id: Option<String>, pub domains: Vec<String>, pub term: String }

impl HeldLine {
    /// The one strict workspace the line moves to (`None`: it names several and is archived).
    pub fn workspace(&self) -> Option<&str> { match self.domains.as_slice() { [one] => Some(one.as_str()), _ => None } }
}

/// What `memory-merge-pool` would do. `changes` are written (global files gain lines; strict workspaces gain held
/// lines; archives gain archived ones), `removes` are the legacy files, all deleted after the backup.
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
    pub held: Vec<HeldLine>,
}

/// One bullet of a legacy file: `(section, text, metadata as written)`.
type LegacyLine = (String, String, Meta);

/// A legacy line naming strict workspaces, with where it was: on entity page `page` (`(key, title, summary)`) or in the
/// archive (`archived`), else in the main file under `section`.
struct Held { line: HeldLine, section: String, text: String, meta: Meta, page: Option<(String, String, String)>, archived: bool }

/// Splits a legacy document's bullets into lines that may join the global layer and lines carrying a strict marker
/// (`Held`, located in the main file; callers set `page` / `archived`). Headings, notes and blank lines are dropped
/// (the backup keeps them).
fn split_legacy(guard: Guard<'_>, rel: &str, doc: &str) -> Result<(Vec<LegacyLine>, Vec<Held>)> {
    let (mut moving, mut held, mut section, mut in_fence) = (vec![], vec![], String::new(), false);
    for line in doc.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; continue; }
        let body = (!in_fence).then(|| facts::bullet_body(t)).flatten().map(str::trim).filter(|b| !b.is_empty());
        let Some(body) = body else {
            if !in_fence && t.starts_with('#') { section = t.trim_start_matches('#').trim().into(); }
            continue;
        };
        let (b, meta) = facts::split_tokens(body);
        let text = facts::split_tag(b).1.trim().to_string();
        let hits = guard(&text)?;
        let Some(first) = hits.first() else { moving.push((section.clone(), text, meta)); continue };
        let mut domains: Vec<String> = hits.iter().map(|h| h.domain.clone()).collect();
        domains.sort();
        domains.dedup();
        let line = HeldLine { rel: rel.into(), id: meta.id.clone(), domains, term: first.term.clone() };
        held.push(Held { line, section: section.clone(), text, meta, page: None, archived: false });
    }
    Ok((moving, held))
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
    let Some(pool) = policy::pool_domain(&reg) else { return Err("默认域不是 normal 主池（isolation 为 strict），无需合并".into()) };
    plan_domain_into_global(root, &pool, today, &|text: &str| crate::domain_guard::check(root, "global", &[text]).map_err(|e| format!("域隔离检查无法运行，已停止（不会把未检查的内容写入通用记忆）：{e}")))
}

/// Strict-marker check of one line about to join the global layer (`domain_guard::check(root, "global", …)`, or a
/// caller's variant that already sees a pending registry change). An error aborts the plan (fail closed).
pub type Guard<'a> = &'a dyn Fn(&str) -> Result<Vec<crate::domain_guard::Hit>>;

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

/// Files of one strict workspace receiving held lines: `(before, after)` of its main file, entity pages and archive,
/// plus every id and live text in them (ids stay unique, duplicates are skipped).
struct Dest { main: (Option<String>, String), main_start: String, pages: Vec<(String, Option<String>, String)>, archive: (Option<String>, String), ids: Vec<String>, texts: Vec<String> }

impl Dest {
    fn read(root: &Path, id: &str, label: &str) -> Self {
        let read = |rel: &str| -> Option<String> { let p = root.join(rel); p.is_file().then(|| util::read_text(&p).ok()).flatten() };
        let main = read(&domain_rel(id));
        let pages: Vec<(String, Option<String>, String)> = read_pages(root, &pages_rel(id)).into_iter().map(|(k, t)| (k, Some(t.clone()), t)).collect();
        let archive = read(&archive_rel(id));
        let main_text = main.clone().unwrap_or_else(|| domain_skeleton(label));
        let live: Vec<Fact> = std::iter::once(main_text.as_str()).chain(pages.iter().map(|p| p.2.as_str())).flat_map(|d| facts::parse(d, "", id)).collect();
        let ids = live.iter().filter_map(|f| f.id.clone()).chain(facts::parse(archive.as_deref().unwrap_or(""), "", id).into_iter().filter_map(|f| f.id)).collect();
        Self { texts: live.into_iter().map(|f| f.text).collect(), ids, main: (main, main_text.clone()), main_start: main_text, pages, archive: (archive.clone(), archive.unwrap_or_default()) }
    }
}

/// [`plan_pool_merge`] for any source domain `pool` (a workspace merged into the pool joins the global layer the same
/// way); `guard` decides which lines name strict workspaces. Facts are appended to `MEMORY.md` under their section
/// (near-duplicates of global lines skipped), pages move to `memory/people|projects/` (merged into an existing page of
/// the same key), archived lines join the global archive's `## memory` section. Every legacy file is removed.
///
/// Lines naming strict workspaces (guard hits) never join the global layer, which every session reads. Their home is
/// deterministic, so the legacy files always go away:
/// - naming exactly one strict workspace W: into W's memory where the line was — a main-file line under the same
///   section of `memory/domains/<W>.md` (created from the skeleton when missing), a page line on W's page of the same
///   key, an archived line in W's archive; ids and metadata are kept (a fresh id only when W already uses it) and lines
///   W already has are skipped as duplicates;
/// - naming several: into the global archive (`## memory`, after a `>` note naming the workspaces), which is never
///   injected; restoring it into global memory is refused by the domain guard (the owner can write it again in one
///   workspace's memory).
pub fn plan_domain_into_global(root: &Path, pool: &str, today: &str, guard: Guard<'_>) -> Result<PoolMergePlan> {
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
    let mut held: Vec<Held> = vec![];
    // Main legacy file: tokens filled first (as `memory-migrate` would), then each line moves under its section.
    let main_rel = domain_rel(&pool);
    if let Some(before) = read(&main_rel) {
        let (moving, h) = split_legacy(guard, &main_rel, &migrate_domain_file(&before, today))?;
        for (section, text, meta) in moving {
            if existing.iter().any(|e| facts::near_duplicate(e, &text)) { plan.duplicates += 1; continue; }
            let sec = if section.is_empty() { FactKind::Fact.section().to_string() } else { section };
            mem = append_to_section(&mem, &sec, &settle(&text, meta, &mut used));
            existing.push(text);
            plan.moved += 1;
        }
        held.extend(h);
        plan.removes.push((main_rel, before));
    }
    if mem_before.as_deref() != Some(mem.as_str()) { plan.changes.push(FileChange { rel: MEMORY.into(), before: mem_before, after: mem }); }
    // Entity pages: same key under the global pages dir; an existing page gains the non-duplicate lines.
    for (key, before) in read_pages(root, &pages_rel(&pool)) {
        let rel = page_rel(&pages_rel(&pool), &key);
        let (moving, h) = split_legacy(guard, &rel, &before)?;
        let (title, summary) = facts::page_header(&before);
        let title = if title.is_empty() { key.clone() } else { title };
        let mut lines = vec![];
        for (_, text, meta) in moving {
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
        held.extend(h.into_iter().map(|x| Held { page: Some((key.clone(), title.clone(), summary.clone())), ..x }));
        plan.removes.push((rel, before));
    }
    // Archived lines keep their `page:` token (pages keep their keys) and join the global archive's `memory` section.
    let arch_rel = archive_rel(&pool);
    if let Some(before) = read(&arch_rel) {
        let (moving, h) = split_legacy(guard, &arch_rel, &before)?;
        for (_, text, meta) in moving {
            if archived.has(meta.id.as_deref(), &text) { plan.duplicates += 1; continue; }
            garch = archive_append(&Target::global(MEMORY), &garch, "memory", &settle(&text, meta, &mut used));
        }
        held.extend(h.into_iter().map(|x| Held { archived: true, ..x }));
        plan.removes.push((arch_rel, before));
    }
    route_held(root, today, &held, (&mut garch, &mut archived), &mut used, &mut plan);
    if gbefore.as_deref().unwrap_or("") != garch { plan.changes.push(FileChange { rel: grel, before: gbefore, after: garch }); }
    plan.held = held.into_iter().map(|h| h.line).collect();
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

/// Gives every held line its home (see [`plan_domain_into_global`]): one change per touched file of each workspace;
/// lines naming several workspaces are appended to `garch` (the global archive text) unless it has them already.
fn route_held(root: &Path, today: &str, held: &[Held], (garch, archived): (&mut String, &mut Archived), used: &mut Vec<String>, plan: &mut PoolMergePlan) {
    let reg = Todos::new(root).registry().ok();
    let label = |id: &str| reg.as_ref().and_then(|r| r.domains.iter().find(|d| d.id == id)).map_or_else(|| id.to_string(), |d| d.label.clone());
    let mut dests: BTreeMap<String, Dest> = BTreeMap::new();
    for h in held {
        let Some(w) = h.line.workspace() else {
            if archived.has(h.meta.id.as_deref(), &h.text) { plan.duplicates += 1; continue; }
            let mut meta = h.meta.clone();
            if let Some((key, _, _)) = &h.page { meta.page = Some(key.clone()); }
            let note = format!("> {today} 主池旧记忆迁移：下一条同时含多个隔离工作区（{}）的标识，归档于此，不注入任何会话", h.line.domains.join("、"));
            let t = Target::global(MEMORY);
            *garch = archive_append(&t, garch, "memory", &note);
            *garch = archive_append(&t, garch, "memory", &settle(&h.text, meta, used));
            continue;
        };
        let d = dests.entry(w.to_string()).or_insert_with(|| Dest::read(root, w, &label(w)));
        let dup = if h.archived { h.meta.id.as_ref().is_some_and(|i| d.ids.contains(i)) } else { d.texts.iter().any(|t| facts::near_duplicate(t, &h.text)) };
        if dup { plan.duplicates += 1; continue; }
        let line = settle(&h.text, h.meta.clone(), &mut d.ids);
        match (&h.page, h.archived) {
            (_, true) => d.archive.1 = archive_append(&Target::domain(w), &d.archive.1, "domain_memory", &line),
            (Some((key, title, summary)), false) => {
                match d.pages.iter_mut().find(|p| p.0 == *key) {
                    Some(p) => p.2 = format!("{}\n{line}\n", p.2.trim_end()),
                    None => d.pages.push((key.clone(), None, facts::new_page(title, summary, &[line]))),
                }
                // A page W's main file does not link yet gets an index line (as a split writes), so it is not orphaned.
                let linked = facts::parse(&d.main.1, "", w).iter().any(|f| facts::page_link(&f.text).is_some_and(|(k, _)| k == key));
                if let (false, Some(entity)) = (linked, Entity::of_key(key)) {
                    let text = facts::index_text(key, title, summary);
                    let meta = Meta { id: None, kind: Some(entity.kind()), origin: Some(Origin::Legacy), src: vec![], seen: Some(today.into()), until: None, page: None };
                    d.main.1 = append_to_section(&d.main.1, entity.kind().section(), &settle(&text, meta, &mut d.ids));
                }
            }
            (None, false) => {
                let sec = if h.section.is_empty() { FactKind::Fact.section() } else { h.section.as_str() };
                d.main.1 = append_to_section(&d.main.1, sec, &line);
            }
        }
        if !h.archived { d.texts.push(h.text.clone()); }
    }
    for (w, d) in dests {
        // A skeleton nothing was added to is not written.
        let main = if d.main.1 == d.main_start { (d.main.0.clone(), d.main.0.unwrap_or_default()) } else { d.main };
        let files = std::iter::once((domain_rel(&w), main)).chain(d.pages.into_iter().map(|(k, b, a)| (page_rel(&pages_rel(&w), &k), (b, a))))
            .chain(std::iter::once((archive_rel(&w), d.archive)));
        for (rel, (before, after)) in files {
            if before.as_deref().unwrap_or("") != after { plan.changes.push(FileChange { rel, before, after }); }
        }
    }
}

/// Plans merging domain `src`'s memory into another (normal, non-pool) domain `dst`: lines of the main file join
/// `memory/domains/<dst>.md` under the same section (exact duplicates skipped), entity pages move to `dst`'s pages
/// (appended to a page of the same key), archived lines join `dst`'s archive. Nothing is held back (domain memory
/// is not injected into other domains). Every `src` file is removed.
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

    /// Lines naming strict workspaces: `(moved into one workspace, archived)`.
    fn held_counts(&self) -> (usize, usize) { let one = self.held.iter().filter(|h| h.workspace().is_some()).count(); (one, self.held.len() - one) }

    /// One-line summary (counts only, no memory text): the server-start log line.
    pub fn summary(&self) -> String {
        let (one, many) = self.held_counts();
        format!(
            "主池 `{}` → 通用个人记忆层：迁入 {} 条（跳过重复 {} 条）；新建实体页 {}，合并实体页 {}；含隔离工作区标识的行：转入该工作区 {} 条，含多个工作区标识归档 {} 条；移除旧文件 {} 个",
            self.pool, self.moved, self.duplicates, self.pages_created.len(), self.pages_merged.len(), one, many, self.removes.len(),
        )
    }

    pub fn render(&self) -> String {
        if self.is_empty() { return format!("memory-merge-pool: 主池 `{}` 没有待合并的旧记忆文件\n", self.pool); }
        let mut out = format!("memory-merge-pool: {}\n\n", self.summary());
        for h in &self.held {
            let id = h.id.as_deref().map(|i| format!("mem:{i}")).unwrap_or_default();
            match h.workspace() {
                Some(w) => out.push_str(&format!("  转入「{w}」（含域标识「{}」）：{} {id}\n", h.term, h.rel)),
                None => out.push_str(&format!("  归档（同时含 {} 的标识）：{} {id}\n", h.domains.join("、"), h.rel)),
            }
        }
        if !self.held.is_empty() { out.push('\n'); }
        for (rel, _) in &self.removes { out.push_str(&format!("移除（备份后）：{rel}\n")); }
        if !self.removes.is_empty() { out.push('\n'); }
        for c in &self.changes { out.push_str(&render_diff(c)); out.push('\n'); }
        out
    }
}

/// Backs up every touched or removed original to `state/backups/memory-merge-pool-<stamp>/` (same relative paths),
/// then writes and removes under the memory file locks of `MEMORY.md`, the archives, the legacy files and every
/// workspace file receiving held lines, aborting before any write when a file changed after planning. Returns the
/// backup directory.
pub fn apply_pool_merge(root: &Path, plan: &PoolMergePlan, stamp: &str) -> Result<PathBuf> {
    let mut rels = vec![MEMORY.to_string(), archive_rel(GLOBAL_ARCHIVE), domain_rel(&plan.pool), archive_rel(&plan.pool)];
    if let Some(into) = &plan.into { rels.extend([domain_rel(into), archive_rel(into)]); }
    for w in plan.held.iter().filter_map(HeldLine::workspace) { rels.extend([domain_rel(w), archive_rel(w)]); }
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
        // Every registered domain without a file gets a skeleton, even with nothing moved in — except the pool, whose
        // memory is the global layer.
        assert!(!plan.changes.iter().any(|c| c.rel == domain_rel("personal")), "no skeleton is ever created for the pool");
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
        util::atomic_write(&r.join(page_rel(&pages_rel("studio"), "people/zhang-san")), b"# Zhang San\n- x\n").unwrap();
        util::atomic_write(&r.join(page_rel(&pages_rel("studio"), "projects/p-0a0b0c0d")), b"# x\n").unwrap();
        util::atomic_write(&r.join(format!("{DOMAINS_DIR}/studio/people/Bad Name.md")), b"- not a page\n").unwrap();
        let idx = index_files(r, &["company".into(), "studio".into()]);
        let doms: Vec<_> = idx.iter().map(|(p, d)| (p.strip_prefix(r).unwrap().to_string_lossy().into_owned(), d.clone())).collect();
        assert_eq!(doms, vec![
            (domain_rel("company"), "company".into()), (archive_rel("studio"), "studio".into()),
            (page_rel(&pages_rel("studio"), "people/zhang-san"), "studio".into()), (page_rel(&pages_rel("studio"), "projects/p-0a0b0c0d"), "studio".into()),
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
        for (id, key) in [("company", "people/a"), ("studio", "projects/b"), ("ghost", "people/c")] { util::atomic_write(&r.join(page_rel(&pages_rel(id), key)), b"# t\n").unwrap(); }
        let (readable, denied) = scoped_read_paths(r, "company", &ids);
        let page = r.join(page_rel(&pages_rel("company"), "people/a"));
        assert!(readable.iter().any(|p| page.starts_with(p) && p.ends_with("domains/company")), "{readable:?}");
        assert!(!denied.iter().any(|p| page.starts_with(p)), "own pages are never denied");
        for other in ["studio", "family", "ghost"] {
            let dir = r.join(pages_rel(other));
            assert!(denied.contains(&dir), "{other} page dir must be denied: {denied:?}");
        }
        let studio_page = r.join(page_rel(&pages_rel("studio"), "projects/b"));
        assert!(!readable.iter().any(|p| studio_page.starts_with(p)));
    }

    #[test]
    fn strict_sessions_read_the_global_layer_but_not_the_pools_legacy_files() {
        let root = fixture();
        let r = root.path();
        let ids: Vec<String> = ["family", "personal", "company", "studio"].map(String::from).to_vec();
        util::atomic_write(&r.join(page_rel(GLOBAL_PAGES_DIR, "people/lao-wang")), b"# Lao Wang\n").unwrap();
        util::atomic_write(&r.join(domain_rel("personal")), b"- legacy\n").unwrap();
        let (readable, denied) = scoped_read_paths(r, "company", &ids);
        let page = r.join(page_rel(GLOBAL_PAGES_DIR, "people/lao-wang"));
        assert!(readable.iter().any(|p| page.starts_with(p)) && !denied.iter().any(|p| page.starts_with(p)), "{readable:?}");
        assert!(readable.contains(&r.join("memory/projects")) && readable.contains(&r.join(MEMORY)));
        assert!(denied.contains(&r.join(domain_rel("personal"))), "unmerged legacy lines never passed the global guard");
        let (own, denied) = scoped_read_paths(r, "personal", &ids);
        assert!(!own.contains(&r.join(domain_rel("personal"))) && denied.contains(&r.join(domain_rel("personal"))) && own.contains(&r.join("memory/people")), "the pool reads the global layer only");
    }

    #[test]
    fn leftover_pool_files_are_never_read_and_pool_tags_stay_global() {
        let root = fixture();
        let r = root.path();
        util::atomic_write(&r.join(domain_rel("personal")), "# 个人 记忆\n\n## 人物\n\n- 老王是邻居 `mem:0c000001` `kind:person`\n\n## 偏好与规则\n\n- 周末不安排工作 `mem:0c000005` `kind:pref`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join(page_rel(&pages_rel("personal"), "people/lao-wang")), "# 老王\n\n- **老王**：住城东 `mem:0c000003` `kind:person`\n".as_bytes()).unwrap();
        let legacy = |f: &Fact| ["老王", "周末不安排"].iter().any(|t| f.text.contains(t));
        assert!(!load_all(r).iter().chain(load_all_pages(r).iter()).chain(load_pages(r, "personal").iter()).any(legacy), "no reader sees a leftover pool file");
        assert!(!index_files(r, &["personal".into(), "company".into()]).iter().any(|(p, _)| p.starts_with(r.join(DOMAINS_DIR))));
        let chat = crate::memory::inject_chat(r, "personal", "老王 周末");
        assert!(![&chat.pinned, &chat.standing, &chat.relevant].iter().any(|t| t.contains("老王") || t.contains("周末不安排")), "{chat:?}");
        assert!(!crate::memory::list_facts(r, &Scope::Global, true).iter().chain(crate::memory::list_facts(r, &Scope::Domain("personal".into()), false).iter()).any(|f| f.text.contains("老王")));
        // The checkup tells the owner the file is not read and how to merge it.
        let ck = crate::memory::checkup::run(r, chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), false).unwrap();
        assert!(ck.report.scopes[0].issues.iter().any(|i| i.kind == crate::memory::checkup::LEGACY_POOL && i.detail.contains("memory-merge-pool --apply")), "{:?}", ck.report.scopes[0].issues);
        // `- [personal]` tags in MEMORY.md are global (the pool is the global layer); attributing a bold lead to the pool
        // is too. These are global-file lines, not the legacy file.
        util::atomic_write(&r.join(MEMORY), "## 偏好\n- [私聊] 喜欢喝茶\n- **个人 · 作息**：早睡\n".as_bytes()).unwrap();
        let g = load_all(r);
        assert!(g.iter().filter(|f| f.source_file == MEMORY).all(|f| f.domain == "all"), "{g:?}");
        assert!(global_memory_text(r).unwrap().contains("喜欢喝茶") && global_memory_text(r).unwrap().contains("早睡"));
    }

    #[test]
    fn merge_pool_routes_every_line_and_removes_the_legacy_files() {
        let root = fixture();
        let r = root.path();
        let legacy = "# 个人 记忆\n\n## 人物\n\n- [[people/lao-wang]] 老王：邻居 `mem:0c000001` `kind:person` `by:owner` `seen:2026-12-01`\n- Acme 的同事周五聚餐 `mem:0c000002` `kind:fact`\n- Acme 和 Studio 合办年会 `mem:0c000006` `kind:fact`\n\n## 偏好与规则\n\n- 周末不安排工作 `kind:pref` `by:owner`\n- 汇报采用精炼清单\n";
        util::atomic_write(&r.join(domain_rel("personal")), legacy.as_bytes()).unwrap();
        util::atomic_write(&r.join(page_rel(&pages_rel("personal"), "people/lao-wang")), "# 老王\n\n> 邻居\n\n- **老王**：住城东 `mem:0c000003` `kind:person`\n- 老王在 Studio 兼职 `mem:0c000007` `kind:person`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join(page_rel(GLOBAL_PAGES_DIR, "people/lao-wang")), "# 老王\n\n- **老王**：爱下棋 `mem:0d000001` `kind:person`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join(archive_rel("personal")), "# personal 归档记忆\n- 旧的健身卡 `mem:0c000004` `kind:fact`\n- Studio 旧报价单 `mem:0c000008` `kind:fact`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join(domain_rel("company")), "# Acme 记忆\n\n## 人物\n\n- 已有同事甲 `mem:0e000001` `kind:person`\n".as_bytes()).unwrap();
        let mem_before = read_rel(r, MEMORY);
        let plan = plan_pool_merge(r, "2026-12-20").unwrap();
        // Dry run: nothing written.
        assert_eq!((read_rel(r, MEMORY), read_rel(r, &domain_rel("personal"))), (mem_before.clone(), legacy.to_string()));
        assert!(!r.join(domain_rel("studio")).exists() && !r.join(archive_rel("studio")).exists());
        assert_eq!((plan.moved, plan.duplicates, plan.held.len()), (3, 1, 4), "{}", plan.render());
        let held: Vec<(Option<&str>, Option<&str>)> = plan.held.iter().map(|h| (h.workspace(), h.id.as_deref())).collect();
        assert_eq!(held, vec![(Some("company"), Some("0c000002")), (None, Some("0c000006")), (Some("studio"), Some("0c000007")), (Some("studio"), Some("0c000008"))]);
        assert_eq!(plan.held[1].domains, vec!["company".to_string(), "studio".to_string()]);
        let text = plan.render();
        assert!(text.contains("转入「company」") && text.contains("归档（同时含 company、studio 的标识）") && plan.removes.len() == 3, "{text}");
        assert!(!plan.summary().contains("Acme") && !plan.summary().contains("老王"), "the summary carries counts only");

        let backup = apply_pool_merge(r, &plan, "test").unwrap();
        let mem = read_rel(r, MEMORY);
        assert!(mem.contains("## 人物\n\n- [[people/lao-wang]] 老王：邻居 `mem:0c000001`") && mem.contains("- 周末不安排工作 `mem:") && !mem.contains("Acme 的同事") && !mem.contains("合办年会"), "{mem}");
        assert_eq!(mem.matches("汇报采用精炼清单").count(), 1, "near-duplicates of global lines are skipped");
        let page = read_rel(r, &page_rel(GLOBAL_PAGES_DIR, "people/lao-wang"));
        assert!(page.contains("爱下棋") && page.contains("住城东") && !page.contains("Studio"), "{page}");
        // One strict workspace named: the line moves into it, where it was, with its id and metadata.
        assert!(read_rel(r, &domain_rel("company")).contains("## 人物\n\n- 已有同事甲 `mem:0e000001` `kind:person`\n- Acme 的同事周五聚餐 `mem:0c000002` `kind:fact`"));
        let studio_page = read_rel(r, &page_rel(&pages_rel("studio"), "people/lao-wang"));
        assert!(studio_page.starts_with("# 老王\n\n> 邻居\n") && studio_page.contains("- 老王在 Studio 兼职 `mem:0c000007` `kind:person`"), "{studio_page}");
        assert!(read_rel(r, &domain_rel("studio")).contains("## 人物\n\n- [[people/lao-wang]] 老王：邻居 `mem:"), "a new page gets its index line");
        let ck = crate::memory::checkup::run(r, chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), false).unwrap();
        let issues: Vec<&str> = ck.report.scopes.iter().flat_map(|s| s.issues.iter().map(|i| i.kind.as_str())).collect();
        assert!(!issues.iter().any(|k| [crate::memory::checkup::ORPHAN_PAGE, crate::memory::checkup::BROKEN_LINK, crate::memory::checkup::LEGACY_POOL].contains(k)), "{issues:?}");
        assert!(read_rel(r, &archive_rel("studio")).contains("- Studio 旧报价单 `mem:0c000008` `kind:fact`"), "an archived line stays archived");
        // Several named: the global archive, with a note; never injected.
        let garch = read_rel(r, &archive_rel(GLOBAL_ARCHIVE));
        assert!(garch.contains("## memory\n\n- 旧的健身卡 `mem:0c000004`") && garch.contains("company、studio") && garch.contains("- Acme 和 Studio 合办年会 `mem:0c000006`"), "{garch}");
        assert!(!load_all(r).iter().any(|f| f.text.contains("合办年会")));
        // Every legacy file is gone (backed up first).
        assert!(!r.join(domain_rel("personal")).exists() && !r.join(archive_rel("personal")).exists() && !r.join(pages_rel("personal")).exists());
        assert_eq!(util::read_text(&backup.join(domain_rel("personal"))).unwrap(), legacy);
        assert!(backup.join(page_rel(&pages_rel("personal"), "people/lao-wang")).is_file() && backup.join(MEMORY).is_file() && backup.join(domain_rel("company")).is_file());
        assert!(backup.starts_with(r.join("state/backups")));
        let facts = load_all(r);
        assert_eq!(facts.iter().find(|f| f.text.contains("周五聚餐")).map(|f| f.domain.as_str()), Some("company"));
        // Idempotent: nothing left to plan.
        let again = plan_pool_merge(r, "2026-12-21").unwrap();
        assert!(again.is_empty() && again.held.is_empty() && !pool_legacy_exists(r, "personal"), "{}", again.render());
    }

    #[test]
    fn interrupted_pool_merge_rerun_never_duplicates_the_global_archive() {
        let root = fixture();
        let r = root.path();
        let legacy = [
            (domain_rel("personal"), "## 人物\n\n- Acme 和 Studio 合办年会 `mem:0c000006` `kind:fact`\n- 周末不安排工作 `kind:pref` `by:owner`\n"),
            (archive_rel("personal"), "# personal 归档记忆\n- 旧的健身卡 `mem:0c000004` `kind:fact`\n- 旧的会员卡 `kind:fact`\n"),
        ];
        for (rel, text) in &legacy { util::atomic_write(&r.join(rel), text.as_bytes()).unwrap(); }
        let backup = apply_pool_merge(r, &plan_pool_merge(r, "2026-12-20").unwrap(), "first").unwrap();
        let once = read_rel(r, &archive_rel(GLOBAL_ARCHIVE));
        assert!(once.contains("旧的健身卡") && once.contains("旧的会员卡") && once.contains("合办年会"), "{once}");
        // Interrupted after the writes, before the legacy files were removed: they are back, the rerun skips what is there.
        for (rel, _) in &legacy { util::atomic_write(&r.join(rel), &std::fs::read(backup.join(rel)).unwrap()).unwrap(); }
        let again = plan_pool_merge(r, "2026-12-21").unwrap();
        assert!(!again.changes.iter().any(|c| c.rel == archive_rel(GLOBAL_ARCHIVE)), "{}", again.render());
        apply_pool_merge(r, &again, "second").unwrap();
        let garch = read_rel(r, &archive_rel(GLOBAL_ARCHIVE));
        for text in ["旧的健身卡", "旧的会员卡", "合办年会", "主池旧记忆迁移"] { assert_eq!(garch.matches(text).count(), 1, "{text}: {garch}"); }
        assert_eq!(read_rel(r, MEMORY).matches("周末不安排工作").count(), 1);
        assert!(!pool_legacy_exists(r, "personal"));
    }

    #[test]
    fn merge_pool_fails_closed_when_the_guard_cannot_run() {
        let root = fixture();
        let r = root.path();
        util::atomic_write(&r.join(domain_rel("personal")), b"## x\n- a line\n").unwrap();
        let e = plan_domain_into_global(r, "personal", "2026-12-20", &|_: &str| Err("boom".into())).unwrap_err();
        assert_eq!(e, "boom");
    }

    #[test]
    fn backups_name_their_file_and_rotate_per_file() {
        let root = fixture();
        let r = root.path();
        let edit = |domain: &str, n: usize| {
            let t = resolve_target(r, "domain_memory", domain).unwrap();
            edit_bundle(r, &t, "memory-review", |b, _| { b.docs[0].text = format!("{}- 第 {n} 条\n", b.docs[0].text); Ok(()) }).unwrap();
        };
        edit("family", 0);
        edit("family", 1);
        for n in 0..25 { edit("studio", n); }
        let names: Vec<String> = std::fs::read_dir(r.join("state/backups")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let count = |prefix: &str| names.iter().filter(|n| n.starts_with(prefix)).count();
        assert_eq!(count("memory-review-memory-domains-studio.md-"), 20, "{names:?}");
        assert_eq!(count("memory-review-memory-domains-family.md-"), 1, "another file's backup survives nightly writes elsewhere");
        assert_eq!(backup_name("memory-owner", &page_rel(&pages_rel("studio"), "people/zhang-san")), "memory-owner-memory-domains-studio-people-zhang-san.md");
    }
}
