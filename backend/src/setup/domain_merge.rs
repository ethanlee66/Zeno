//! Merges a workspace back into another space, by default the default pool (design lightweight-workspaces.md §5.2,
//! contract docs/design/phase4-merge-api.md): `zeno-domains merge` and `POST /api/config/merge`.
//!
//! Everything keyed by the source workspace is rewritten or moved (todos keep their ids, snapshots and sync cursors
//! move to the new source keys, memory joins the target layer, per-domain state directories move); the only thing
//! kept for continuity is that the source's spellings become aliases of the target (append-only history such as usage
//! ledgers, logs and old message records keeps resolving). The work is one table of idempotent [`STEPS`]: a dry run
//! walks it without writing (the plan, plus every refusal), `apply` backs up every touched path to
//! `state/backups/domain-merge-<from>-<stamp>/`, writes a journal there, then runs the steps in order with
//! `config/domains.json` last. A rerun after a crash resumes from the journal; [`abandon`] gives an unfinished merge up.
use crate::base::{config::Domains, i18n::Locale, util::{self, Lock}};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeSet, HashSet}, fs, path::{Path, PathBuf}};

mod plan;
mod rows;
mod sessions;
mod steps;

pub use plan::{plan, references};
use plan::{Dry, dry, in_flight, new_run};
use steps::{
    step_buckets, step_crews, step_domains, step_events, step_hooks_bot, step_inbox, step_memory, step_memory_config, step_notes,
    step_personas, step_repos, step_search_index, step_session_queues, step_session_workspaces, step_skills,
    step_snapshots, step_sources, step_state_dirs, step_state_records, step_todo_archives, step_todos, step_views,
};

/// Per-domain state directories (`state/<dir>/<domain>/…`) moved to the target.
pub const STATE_DIRS: [&str; 8] = ["proposals", "verifications", "artifacts", "outbox", "attachments", "task_groups", "task_lessons", "deliverables"];
/// Values of these keys (at any depth) that name the source are rewritten in state records and moved snapshots
/// (`scope`: memory proposal drafts; `todo_domain`: task groups).
const DOMAIN_KEYS: [&str; 5] = ["domain", "workspace", "default_domain", "scope", "todo_domain"];
/// Maps (at any depth) whose values are domains: task groups' `card_domains` (card id → domain).
const DOMAIN_VALUE_MAPS: [&str; 1] = ["card_domains"];
const JOURNAL: &str = "journal.json";
/// Stand-in target of a [`references`] probe of the only space (never written anywhere).
const PROBE_TARGET: &str = "zeno-probe-target";

/// `--tag`: default (`#<label>` when the label is a valid tag), none, or an explicit label.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TagChoice { #[default] Default, None, Label(String) }

#[derive(Clone, Debug, Default)]
pub struct MergeArgs {
    pub from: String,
    /// Target space (`None` = the default domain).
    pub into: Option<String>,
    pub tag: TagChoice,
}

/// Why a merge cannot run. `code`: `invalid` (bad arguments), `not_found`, `refused` (precheck), `busy` (work in
/// flight), `write_failed`.
#[derive(Debug, Serialize)]
pub struct MergeError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")] pub reasons: Vec<String>,
}
impl MergeError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self { Self { code, message: message.into(), reasons: vec![] } }
}
impl From<String> for MergeError { fn from(m: String) -> Self { Self::new("write_failed", m) } }
impl std::fmt::Display for MergeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        for r in &self.reasons { write!(f, "\n  - {r}")?; }
        Ok(())
    }
}
type MResult<T> = std::result::Result<T, MergeError>;

/// One planned (or performed) action of a step: counts and relative paths, never config values.
#[derive(Clone, Debug, Serialize)]
pub struct Action { pub step: &'static str, pub summary: String, #[serde(skip_serializing_if = "Vec::is_empty")] pub paths: Vec<String> }

#[derive(Debug, Default, Serialize)]
pub struct MergePlan {
    pub from: String, pub into: String, pub from_label: String, pub into_label: String,
    pub tag: Option<String>,
    /// Spellings of `from` that become aliases of `into`.
    pub aliases: Vec<String>,
    pub actions: Vec<Action>,
    pub notices: Vec<String>,
    /// `true` when an interrupted merge is resumed from its journal.
    pub resume: bool,
}

#[derive(Debug, Serialize)]
pub struct MergeResult {
    #[serde(flatten)] pub plan: MergePlan,
    /// Backup + journal directory (relative to the data root).
    pub backup: String,
    pub steps_done: Vec<&'static str>,
}

/// What a plan freezes for apply / resume (stored in the journal).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Ctx {
    from: String, into: String, from_label: String, into_label: String,
    from_inbox: String, from_inbox_key: String, into_inbox: String,
    into_pool: bool,
    /// Lowercased spellings that resolved to `from` (id, labels, aliases, inbox basename).
    spellings: Vec<String>,
    /// Original-case spellings added to `into.aliases`.
    aliases: Vec<String>,
    tag: Option<String>,
    tag_note: Option<String>,
    stamp: String,
    old_domains: Value, new_domains: Value,
    old_default_bucket: String,
    /// New sources.json document, when it changes, and the hash of the file it was planned from.
    sources_doc: Option<Value>,
    sources_pre: String,
    sources_notes: Vec<String>,
    rekeys: Vec<Rekey>,
    /// Cards of `from` whose stored content hash was valid at plan time (re-derived after the move).
    valid_cards: Vec<String>,
    /// Task-session directories of THIS root's `from` cards (`session-workspaces/<from>/<name>/`): the parent is in the
    /// Zeno state dir and shared by every data root on the machine, so only these are moved.
    card_dirs: Vec<String>,
    /// Cards still pointing at the legacy shared scratch dir `session-workspaces/<from>/` itself (left as they are).
    legacy_scratch: Vec<String>,
}

/// A collector whose source key / snapshot directory / seen namespace changes.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Rekey { old_key: String, new_key: String, old_rel: String, new_rel: String, old_seen: Option<String>, new_seen: Option<String> }

/// `status`: `in_progress` (resumed by the next run), `done`, or `abandoned` (given up; kept for audit, never resumed).
#[derive(Serialize, Deserialize)]
struct Journal {
    version: u32, status: String, ctx: Ctx, done: Vec<String>, started_at: String,
    /// The step a live run has begun writing (cleared once it is done): only this one may meet its own partial output.
    #[serde(skip_serializing_if = "Option::is_none")] current: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] abandoned_at: Option<String>,
}

struct Run<'a> {
    root: &'a Path,
    ctx: Ctx,
    /// Post-merge registry.
    new: Domains,
    live: bool,
    /// An interrupted merge is being resumed (reported in the plan).
    resume: bool,
    /// The current step was started by an earlier, interrupted run: collisions with its own partial output are expected
    /// (no refusals; moved leftovers are archived). Every other step refuses as in a fresh plan.
    tolerant: bool,
    /// A [`references`] scan (never live): steps report only what is real use of the workspace, not files every
    /// workspace has (an empty memory skeleton, the per-domain WeChat summary, cursors keyed by domain).
    probe: bool,
    locale: Locale,
    actions: Vec<Action>,
    notices: Vec<String>,
    refusals: Vec<String>,
    /// Relative paths a live run will change, move or delete (backed up first).
    touched: BTreeSet<String>,
    /// `(old, new)` path prefixes of moved directories (relative and absolute spellings, most specific first): string
    /// values pointing into them are rewritten.
    paths: Vec<(String, String)>,
}

/// `reference`: whether something this step would migrate means the workspace is still in use, so deleting it (instead
/// of merging) is refused ([`references`]). Not for the registry itself, temporary views and the search index; not for
/// sources, snapshots, WeChat routing, local repositories and todos either, which the console save judges from the submitted lists and its
/// own counts.
pub struct Step { pub id: &'static str, run: fn(&mut Run) -> util::Result<()>, pub reference: bool }

/// Every store the merge rewrites, in execution order; `config/domains.json` is the last write. The completeness test
/// seeds one store per step id.
pub const STEPS: &[Step] = &[
    Step { id: "sources", run: step_sources, reference: false },
    Step { id: "snapshots", run: step_snapshots, reference: false },
    Step { id: "inbox", run: step_inbox, reference: true },
    Step { id: "buckets", run: step_buckets, reference: false },
    Step { id: "events", run: step_events, reference: true },
    Step { id: "memory_config", run: step_memory_config, reference: true },
    Step { id: "notes", run: step_notes, reference: true },
    Step { id: "personas", run: step_personas, reference: true },
    Step { id: "crews", run: step_crews, reference: true },
    Step { id: "skills", run: step_skills, reference: true },
    Step { id: "hooks_bot", run: step_hooks_bot, reference: true },
    Step { id: "repos", run: step_repos, reference: false },
    Step { id: "todos", run: step_todos, reference: false },
    Step { id: "todo_archives", run: step_todo_archives, reference: true },
    Step { id: "memory", run: step_memory, reference: true },
    Step { id: "state_dirs", run: step_state_dirs, reference: true },
    Step { id: "session_workspaces", run: step_session_workspaces, reference: true },
    Step { id: "session_queues", run: step_session_queues, reference: true },
    Step { id: "state_records", run: step_state_records, reference: true },
    Step { id: "views", run: step_views, reference: false },
    Step { id: "domains", run: step_domains, reference: false },
    Step { id: "search_index", run: step_search_index, reference: false },
];

fn tr(l: Locale, zh: String, en: String) -> String { if l == Locale::En { en } else { zh } }
fn rel_of(root: &Path, p: &Path) -> String { p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/") }
fn norm(raw: &str) -> String { raw.trim().to_lowercase() }

impl Run<'_> {
    fn is_from(&self, raw: &str) -> bool { !raw.trim().is_empty() && self.ctx.spellings.contains(&norm(raw)) }
    /// `raw` with a moved directory prefix replaced (`None` when it points into none).
    fn moved_path(&self, raw: &str) -> Option<String> {
        self.paths.iter().find_map(|(a, b)| {
            if raw == a.trim_end_matches('/') { return Some(b.trim_end_matches('/').to_string()); }
            raw.find(a.as_str()).filter(|&i| i == 0 || matches!(raw.as_bytes()[i - 1], b'/' | b' ' | b'`' | b'"' | b'(' | b'\'' | b':'))
                .map(|i| format!("{}{b}{}", &raw[..i], &raw[i + a.len()..]))
        })
    }
    fn act(&mut self, step: &'static str, summary: String, paths: Vec<String>) { self.actions.push(Action { step, summary, paths }); }
    fn t(&self, zh: String, en: String) -> String { tr(self.locale, zh, en) }
    fn touch(&mut self, rel: impl Into<String>) { self.touched.insert(rel.into()); }
    fn path(&self, rel: &str) -> PathBuf { self.root.join(rel) }
    fn read_json(&self, rel: &str) -> util::Result<Option<Value>> { util::read_json_opt(&self.path(rel)) }
    fn write_json(&self, rel: &str, v: &Value) -> util::Result<()> { util::write_json(&self.path(rel), v) }
    fn archive_dir(&self) -> PathBuf { self.root.join("state/archived-snapshots").join(&self.ctx.stamp).join(&self.ctx.from) }

    /// Rewrites `"domain"`-like values naming the source to the target, and source names inside `"domains"` lists.
    fn rewrite_values(&self, v: &mut Value) -> usize {
        let mut n = 0;
        match v {
            Value::Object(o) => for (k, val) in o.iter_mut() {
                if DOMAIN_KEYS.contains(&k.as_str()) && val.as_str().is_some_and(|x| self.is_from(x)) { *val = json!(self.ctx.into); n += 1; }
                else if DOMAIN_VALUE_MAPS.contains(&k.as_str()) && let Some(m) = val.as_object_mut() {
                    for x in m.values_mut().filter(|x| x.as_str().is_some_and(|x| self.is_from(x))) { *x = json!(self.ctx.into); n += 1; }
                }
                else if k == "domains" && let Some(list) = val.as_array_mut() && list.iter().any(|x| x.as_str().is_some_and(|x| self.is_from(x))) {
                    let mut out: Vec<Value> = vec![];
                    for x in list.drain(..) {
                        let x = if x.as_str().is_some_and(|x| self.is_from(x)) { n += 1; json!(self.ctx.into) } else { x };
                        if !out.contains(&x) { out.push(x); }
                    }
                    *list = out;
                } else { n += self.rewrite_values(val); }
            },
            Value::Array(a) => for x in a { n += self.rewrite_values(x); },
            Value::String(x) => if let Some(next) = self.moved_path(x) { *x = next; n += 1; },
            _ => {}
        }
        n
    }

    /// Renames object keys naming the source (`from` id or spelling) to the target id; the target's own entry wins.
    fn rename_keys(&self, o: &mut Map<String, Value>) -> usize {
        let keys: Vec<String> = o.keys().filter(|k| self.is_from(k)).cloned().collect();
        for k in &keys {
            let v = o.shift_remove(k).unwrap();
            match o.get_mut(&self.ctx.into) {
                None => { o.insert(self.ctx.into.clone(), v); }
                // Lists (learned habits) are joined; of two cursors the target's stays.
                Some(Value::Array(have)) => have.extend(v.as_array().cloned().unwrap_or_default()),
                Some(_) => {}
            }
        }
        keys.len()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Filesystem helpers
// ---------------------------------------------------------------------------------------------------------------

/// Moves `src` to `dst`, merging directories entry by entry; returns the `(src, dst)` pairs that collide (a file
/// on either side). With `live == false` nothing moves (conflicts are still reported).
fn move_merge(src: &Path, dst: &Path, live: bool, conflicts: &mut Vec<(PathBuf, PathBuf)>) -> util::Result<()> {
    let Ok(meta) = fs::symlink_metadata(src) else { return Ok(()) };
    if fs::symlink_metadata(dst).is_err() {
        if live {
            if let Some(p) = dst.parent() { fs::create_dir_all(p).map_err(|e| format!("create {}: {e}", p.display()))?; }
            fs::rename(src, dst).map_err(|e| format!("move {} → {}: {e}", src.display(), dst.display()))?;
        }
        return Ok(());
    }
    if meta.is_dir() && util::real_dir(dst) {
        for e in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() { move_merge(&e.path(), &dst.join(e.file_name()), live, conflicts)?; }
        if live { let _ = fs::remove_dir(src); }
        return Ok(());
    }
    conflicts.push((src.to_path_buf(), dst.to_path_buf()));
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path) -> util::Result<()> {
    let meta = fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if meta.is_dir() {
        fs::create_dir_all(dst).map_err(|e| e.to_string())?;
        for e in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() { copy_tree(&e.path(), &dst.join(e.file_name()))?; }
    } else if meta.is_file() {
        if let Some(p) = dst.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
        fs::copy(src, dst).map_err(|e| format!("backup {}: {e}", src.display()))?;
    }
    Ok(())
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(meta) = fs::symlink_metadata(dir) else { return };
    if meta.is_file() { out.push(dir.to_path_buf()); return; }
    if !meta.is_dir() { return; }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() { files_under(&e.path(), out); }
}

fn ext(p: &Path) -> &str { p.extension().and_then(|e| e.to_str()).unwrap_or("") }

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && ext(p) == "json").collect();
    v.sort();
    v
}

fn backups_root(root: &Path) -> PathBuf { root.join("state/backups") }

/// The journal embeds the planned sources.json (which may hold in-file secrets): owner-only permissions.
fn write_journal(path: &Path, j: &Journal) -> util::Result<()> { util::write_private_json(path, &serde_json::to_value(j).map_err(|e| e.to_string())?) }

/// The unfinished (`in_progress`) journal of a merge of `from` (any spelling it had) and its directory, if any.
fn find_journal(root: &Path, from: &str) -> Option<(PathBuf, Journal)> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(backups_root(root)).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("domain-merge-"))).collect();
    dirs.sort();
    dirs.into_iter().rev().find_map(|d| {
        let j: Journal = util::read_typed(&d.join(JOURNAL)).ok().flatten()?;
        (j.status == "in_progress" && j.ctx.spellings.contains(&norm(from))).then_some((d, j))
    })
}

/// Applies the merge (or resumes an interrupted one).
pub fn apply(root: &Path, args: &MergeArgs) -> MResult<MergeResult> { apply_until(root, args, None, &|| Ok(()), &|_| ()) }

/// [`apply`] running `check` once the config locks are held (the console's optimistic version check).
pub fn apply_checked(root: &Path, args: &MergeArgs, check: &dyn Fn() -> MResult<()>) -> MResult<MergeResult> { apply_until(root, args, None, check, &|_| ()) }

/// [`apply`] stopping after `stop_after` steps (tests simulate a crash with it); `before_step` runs before each pending
/// step (tests change a store between the plan and the step with it).
fn apply_until(root: &Path, args: &MergeArgs, stop_after: Option<usize>, check: &dyn Fn() -> MResult<()>, before_step: &dyn Fn(&str)) -> MResult<MergeResult> {
    let locale = crate::base::runtime::locale(root);
    // Lock order everywhere: config.lock, then buckets.lock; then sync and the todo files.
    let _config = Lock::acquire(root, "config.lock").map_err(MergeError::from)?;
    let _buckets = Lock::acquire(root, "buckets.lock").map_err(MergeError::from)?;
    check()?;
    let Dry { plan, ctx, touched, journal } = dry(root, args, locale)?;
    let _held = in_flight(root, &ctx, locale, true)?;
    let mut todos_locks = [&ctx.from, &ctx.into].iter().map(|d| Lock::acquire(root, &format!("todos-{d}.lock"))).collect::<util::Result<Vec<_>>>()?;
    let _notes = Lock::acquire(root, "notes-config.lock").map_err(MergeError::from)?;
    // A resume continues in its own directory; a fresh merge always gets a new one (`build_ctx` picks a free stamp).
    let (dir, mut journal) = journal.unwrap_or_else(|| (backups_root(root).join(format!("domain-merge-{}-{}", ctx.from, ctx.stamp)), Journal {
        version: 1, status: "in_progress".into(), ctx: ctx.clone(), done: vec![], started_at: util::iso_now(), current: None, abandoned_at: None,
    }));
    let jpath = dir.join(JOURNAL);
    // Back up first (a resumed run only adds what it has not saved yet), then record the journal.
    for rel in &touched {
        let (src, dst) = (root.join(rel), dir.join("files").join(rel));
        if fs::symlink_metadata(&src).is_ok() && fs::symlink_metadata(&dst).is_err() { copy_tree(&src, &dst)?; }
    }
    write_journal(&jpath, &journal)?;
    let mut run = new_run(root, ctx, true, plan.resume, locale)?;
    let mut steps_done: Vec<&'static str> = vec![];
    for (i, step) in STEPS.iter().enumerate() {
        if stop_after.is_some_and(|n| i >= n) { break; }
        if journal.done.iter().any(|d| d == step.id) { continue; }
        before_step(step.id);
        let failed = |e: String, journal: &Journal| {
            MergeError::new("write_failed", tr(locale,
                format!("步骤「{}」失败：{e}。已完成：{}；备份与日志在 {}，重新运行同一命令会从断点继续", step.id, journal.done.join("、"), rel_of(root, &dir)),
                format!("step '{}' failed: {e}. Done: {}; backup and journal in {}; rerun the same command to resume", step.id, journal.done.join(", "), rel_of(root, &dir))))
        };
        // Earlier steps (and the backup / journal) are written already: like any mid-run stop this is `write_failed`, with
        // the reasons in the message (the console shows only the message for it).
        let refused = |reasons: Vec<String>, journal: &Journal| {
            let list: String = reasons.iter().map(|r| format!("\n- {r}")).collect();
            MergeError::new("write_failed", tr(locale,
                format!("步骤「{}」写入前发现冲突（合并计划之后数据有变化），已停止，该步骤未写入。已完成：{}；备份与日志在 {}。解决下列问题后重新运行同一命令会从这一步继续：{list}", step.id, journal.done.join("、"), rel_of(root, &dir)),
                format!("step '{}' found a conflict before writing (data changed since the plan) and stopped without writing it. Done: {}; backup and journal in {}. Fix the following and rerun the same command to continue from this step:{list}", step.id, journal.done.join(", "), rel_of(root, &dir))))
        };
        run.tolerant = journal.current.as_deref() == Some(step.id);
        if !run.tolerant {
            // Re-check this step against the stores as they are now, without writing: a refusal stops here, before the
            // step writes anything (a step may refuse midway, e.g. a later snapshot dir, after moving earlier ones).
            let marks = (run.actions.len(), run.notices.len());
            run.live = false;
            let checked = (step.run)(&mut run);
            run.live = true;
            run.actions.truncate(marks.0);
            run.notices.truncate(marks.1);
            checked.map_err(|e| failed(e, &journal))?;
            if !run.refusals.is_empty() { return Err(refused(std::mem::take(&mut run.refusals), &journal)); }
        }
        journal.current = Some(step.id.into());
        write_journal(&jpath, &journal)?;
        (step.run)(&mut run).map_err(|e| failed(e, &journal))?;
        // Never mark a step done that left its store unmigrated.
        if !run.refusals.is_empty() { return Err(refused(std::mem::take(&mut run.refusals), &journal)); }
        journal.done.push(step.id.into());
        journal.current = None;
        write_journal(&jpath, &journal)?;
        steps_done.push(step.id);
    }
    // By id: a merge begun by an older version may list a step under a former name.
    if STEPS.iter().all(|st| journal.done.iter().any(|d| d == st.id)) {
        journal.status = "done".into();
        write_journal(&jpath, &journal)?;
        // `todos-<from>.lock` names a space that no longer exists: release it, then remove it unless someone else
        // grabbed it meanwhile (best effort; a leftover lock file is harmless).
        drop(todos_locks.remove(0));
        let name = format!("todos-{}.lock", run.ctx.from);
        if root.join("state/locks").join(&name).exists() && let Some(_l) = Lock::try_acquire(root, &name) {
            let _ = fs::remove_file(root.join("state/locks").join(&name));
        }
    }
    drop(todos_locks);
    let mut out = plan;
    out.actions = run.actions;
    out.notices.extend(run.notices);
    let mut seen = HashSet::new();
    out.notices.retain(|n| seen.insert(n.clone()));
    Ok(MergeResult { plan: out, backup: rel_of(root, &dir), steps_done })
}

/// An interrupted merge given up with [`abandon`].
#[derive(Debug, Serialize)]
pub struct Abandoned { pub from: String, pub into: String, pub backup: String, pub steps_done: Vec<String> }

/// Gives up the interrupted merge of `from` (any spelling it had, even once it left the registry): its journal is marked
/// `abandoned` (kept for audit) so no later run resumes it. Nothing is rolled back: steps already done stay done unless
/// the owner restores the files from the backup's `files/` first.
pub fn abandon(root: &Path, from: &str) -> MResult<Abandoned> {
    let locale = crate::base::runtime::locale(root);
    let _config = Lock::acquire(root, "config.lock").map_err(MergeError::from)?;
    let Some((dir, mut j)) = find_journal(root, from) else {
        return Err(MergeError::new("not_found", tr(locale, format!("「{from}」没有未完成的合并"), format!("no unfinished merge of '{from}'"))));
    };
    j.status = "abandoned".into();
    j.abandoned_at = Some(util::iso_now());
    write_journal(&dir.join(JOURNAL), &j)?;
    Ok(Abandoned { from: j.ctx.from, into: j.ctx.into, backup: rel_of(root, &dir), steps_done: j.done })
}

#[cfg(test)]
thread_local! { static REFERENCE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
/// Test hook: how many [`references`] scans ran on this thread (a save that removes nothing must not run one).
#[cfg(test)]
pub fn reference_scans() -> usize { REFERENCE_SCANS.with(|c| c.get()) }
#[cfg(test)]
fn count_reference_scan() { REFERENCE_SCANS.with(|c| c.set(c.get() + 1)); }
#[cfg(not(test))]
fn count_reference_scan() {}

#[cfg(test)]
mod tests;
