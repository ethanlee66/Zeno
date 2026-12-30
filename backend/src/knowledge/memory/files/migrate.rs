//! The one-shot `memory-migrate` planner: tagged lines, and domain lines moved out of the global files.
use super::{DECISIONS, MEMORY, append_to_section, decisions_domain_col, domain_rel, domain_skeleton, table_cells};
use crate::{
    base::util::{self, Lock, Result},
    data::todos::Todos,
    knowledge::memory::{facts::{self, FactKind, Meta, Origin}, policy::{self, DomainNames, RowScope}},
};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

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

pub(super) struct Moved { domain: String, section: &'static str, line: String, text: String, id: String }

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

pub(super) fn migrate_global(raw: &str, names: &[DomainNames], today: &str, is_decisions: bool) -> (String, Vec<Moved>) {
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
pub(super) fn migrate_domain_file(raw: &str, today: &str) -> String {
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
