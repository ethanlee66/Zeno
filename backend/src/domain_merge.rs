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
use crate::{
    config::{Domains, Isolation},
    i18n::Locale,
    memory, rules, sources::{self, Connection},
    todos,
    util::{self, Lock, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeSet, HashSet}, fs, path::{Path, PathBuf}};

/// Per-domain state directories (`state/<dir>/<domain>/…`) moved to the target. `sessions/todos` holds per-todo
/// session records written by the task runner (`state/sessions/todos/<domain>/<todo_id>.json`).
pub const STATE_DIRS: [&str; 9] = ["proposals", "verifications", "artifacts", "outbox", "attachments", "task_groups", "task_lessons", "deliverables", "sessions/todos"];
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
    /// Required to merge an `isolation: strict` workspace.
    pub allow_strict: bool,
}

/// Why a merge cannot run. `code`: `invalid` (bad arguments), `not_found`, `refused` (precheck), `busy` (work in
/// flight), `confirm_required` (strict without `allow_strict`; `visibility` lists what would become visible),
/// `write_failed`.
#[derive(Debug, Serialize)]
pub struct MergeError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")] pub reasons: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")] pub visibility: Vec<String>,
}
impl MergeError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self { Self { code, message: message.into(), reasons: vec![], visibility: vec![] } }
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
    pub strict: bool,
    pub tag: Option<String>,
    /// Spellings of `from` that become aliases of `into`.
    pub aliases: Vec<String>,
    pub actions: Vec<Action>,
    /// For a strict source: what becomes visible to the pool and (memory) to every other session.
    pub visibility: Vec<String>,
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
    strict: bool, into_pool: bool,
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
    visibility: Vec<String>,
    refusals: Vec<String>,
    /// Relative paths a live run will change, move or delete (backed up first).
    touched: BTreeSet<String>,
    /// `(old, new)` path prefixes of moved directories (relative and absolute spellings, most specific first): string
    /// values pointing into them are rewritten.
    paths: Vec<(String, String)>,
}

/// `reference`: whether something this step would migrate means the workspace is still in use, so deleting it (instead
/// of merging) is refused ([`references`]). Not for the registry itself, temporary views and the search index; not for
/// sources, snapshots, WeChat routing and todos either, which the console save judges from the submitted lists and its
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
    Step { id: "skills", run: step_skills, reference: true },
    Step { id: "hooks_bot", run: step_hooks_bot, reference: true },
    Step { id: "guard_terms", run: step_guard_terms, reference: true },
    Step { id: "projects", run: step_projects, reference: true },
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
            if !o.contains_key(&self.ctx.into) { o.insert(self.ctx.into.clone(), v); }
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

/// Every `.json` / `.jsonl` file under each of `dirs` whose domain values or stored paths name the source, with its
/// rewritten bytes (each file parsed once). Nothing is written: callers touch the paths (plan / backup) and, live,
/// write the bytes.
fn tree_rewrites(run: &Run, dirs: &[&Path]) -> util::Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut files = vec![];
    for d in dirs { files_under(d, &mut files); }
    let mut out = vec![];
    for f in files.into_iter().filter(|f| matches!(ext(f), "json" | "jsonl")) {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        let next = if ext(&f) == "json" {
            let Ok(mut v) = serde_json::from_str::<Value>(&text) else { continue };
            if run.rewrite_values(&mut v) == 0 { continue; }
            let mut b = serde_json::to_vec_pretty(&v).map_err(|e| e.to_string())?;
            b.push(b'\n');
            b
        } else {
            let (mut n, mut lines) = (0, vec![]);
            for line in text.lines() {
                let mut v = serde_json::from_str::<Value>(line).unwrap_or(Value::Null);
                if !v.is_null() && run.rewrite_values(&mut v) > 0 { n += 1; lines.push(serde_json::to_string(&v).map_err(|e| e.to_string())?); }
                else { lines.push(line.to_string()); }
            }
            if n == 0 { continue; }
            format!("{}\n", lines.join("\n")).into_bytes()
        };
        out.push((f, next));
    }
    Ok(out)
}

/// Rewrites the records under `src` (the source's folder, moved into `dst` by a live run) and `dst` (the target's own
/// files, rewritten in place) that name the source. The plan scans both so every file the live run rewrites (scanning
/// `dst` only, after the move) is touched and backed up first; returns how many files were (or would be) rewritten.
fn rewrite_records(run: &mut Run, src: &Path, dst: &Path) -> util::Result<usize> {
    let hits = if run.live { tree_rewrites(run, &[dst])? } else { tree_rewrites(run, &[src, dst])? };
    for (p, _) in &hits { let rel = rel_of(run.root, p); run.touch(rel); }
    let n = hits.len();
    if run.live { for (p, next) in hits { util::atomic_write(&p, &next)?; } }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------------------------
// Plan / precheck
// ---------------------------------------------------------------------------------------------------------------

fn spellings_of(reg: &Domains, id: &str) -> (Vec<String>, Vec<String>) {
    let d = reg.domains.iter().find(|d| d.id == id).unwrap();
    let mut cands: Vec<String> = sources::spellings(d);
    if !d.inbox_key.is_empty() { cands.push(d.inbox_key.clone()); }
    let (mut lower, mut orig) = (vec![], vec![]);
    for c in cands {
        let resolves = reg.resolve(&c).as_deref() == Some(id) || (c == d.inbox_key && reg.resolve(&c).is_none());
        if resolves && !lower.contains(&norm(&c)) { lower.push(norm(&c)); orig.push(c.trim().to_string()); }
    }
    (lower, orig)
}

fn domains_doc(root: &Path) -> MResult<Value> {
    match util::read_json_opt(&root.join("config/domains.json")).map_err(MergeError::from)? {
        Some(v) => Ok(v),
        None => Ok(crate::config::builtin_domains(root)),
    }
}

/// Builds the frozen context: resolves the spaces, the post-merge registry and the sources.json rewrite.
/// `probe` ([`references`]): the source may be the default and the target strict (nothing is written), and sources are
/// not planned (the console save judges connections from its own submitted list).
fn build_ctx(root: &Path, args: &MergeArgs, locale: Locale, probe: bool) -> MResult<(Ctx, Vec<String>)> {
    let t = |zh: String, en: String| tr(locale, zh, en);
    let old_doc = domains_doc(root)?;
    let old = Domains::parse(&old_doc).map_err(|e| MergeError::new("invalid", e.to_string()))?;
    let from = old.resolve(&args.from).ok_or_else(|| MergeError::new("not_found", t(format!("未知工作区：{}", args.from), format!("unknown workspace: {}", args.from))))?;
    let mut into = match args.into.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => old.resolve(raw).ok_or_else(|| MergeError::new("not_found", t(format!("未知目标空间：{raw}"), format!("unknown target space: {raw}"))))?,
        None => old.default_domain().id.clone(),
    };
    let (f, i) = (old.domains.iter().find(|d| d.id == from).unwrap(), old.domains.iter().find(|d| d.id == into).unwrap());
    // A probe of the only space has no other space to merge into: it is planned against a stand-in default.
    let stand_in = probe && from == into;
    if stand_in { into = PROBE_TARGET.into(); }
    let (into_label, into_inbox) = if stand_in { (PROBE_TARGET.to_string(), format!("inbox/.{PROBE_TARGET}")) } else { (i.label.clone(), i.inbox.trim_end_matches('/').to_string()) };
    let mut refusals = vec![];
    if from == into {
        let raw = args.from.trim();
        if norm(raw) != from { return Err(MergeError::new("invalid", t(format!("「{raw}」已是「{into}」的写法（可能已合并过）"), format!("'{raw}' already is a spelling of '{into}' (merged before?)")))); }
        return Err(MergeError::new("invalid", t(format!("来源与目标相同（{from}）"), format!("source and target are the same ({from})"))));
    }
    if f.is_default && !probe { return Err(MergeError::new("invalid", t(format!("「{from}」是默认空间，不能合并出去；先把别的空间设为默认"), format!("'{from}' is the default space and cannot be merged away; make another space the default first")))); }
    if i.isolation != Isolation::Normal && !probe {
        return Err(MergeError::new("invalid", t(format!("目标「{into}」是严格隔离工作区，只能合并进 normal 空间"), format!("target '{into}' is a strict workspace; merge only into a normal space"))));
    }
    // Case-insensitive (APFS / NTFS): the source's inbox tree is moved and removed, so no other space's may sit in or around it.
    let overlaps = |a: &str, b: &str| { let (a, b) = (a.trim_end_matches('/').to_lowercase(), b.trim_end_matches('/').to_lowercase()); Path::new(&a).starts_with(&b) || Path::new(&b).starts_with(&a) };
    if overlaps(&f.inbox, &into_inbox) { refusals.push(t(format!("来源与目标的 inbox_dir 重合或嵌套（{} / {}）", f.inbox, i.inbox), format!("the inbox_dir of source and target overlap ({} / {})", f.inbox, i.inbox))); }
    for o in old.domains.iter().filter(|o| o.id != from && o.id != into && overlaps(&f.inbox, &o.inbox)) {
        refusals.push(t(format!("「{from}」的 inbox_dir 与「{}」的重合或嵌套（{} / {}）", o.id, f.inbox, o.inbox), format!("the inbox_dir of '{from}' overlaps the one of '{}' ({} / {})", o.id, f.inbox, o.inbox)));
    }
    let (spellings, orig) = spellings_of(&old, &from);
    // New registry: `from` gone; every spelling that resolved to it becomes an alias of `into`.
    let mut new_doc = old_doc.clone();
    let mut aliases = vec![];
    {
        let list = new_doc["domains"].as_array_mut().unwrap();
        list.retain(|d| d["id"] != json!(from));
        if stand_in { list.push(json!({"id": PROBE_TARGET, "label": PROBE_TARGET, "is_default": true, "inbox_dir": into_inbox})); }
        let target = list.iter_mut().find(|d| d["id"] == json!(into)).unwrap();
        // A probe may remove the default (the console save names another default): keep the registry valid.
        if probe && f.is_default { target["is_default"] = json!(true); }
        let mut cur: Vec<Value> = target["aliases"].as_array().cloned().unwrap_or_default();
        for sp in &orig {
            if old.resolve(sp).as_deref() == Some(into.as_str()) { continue; }
            if cur.iter().any(|a| a.as_str().is_some_and(|a| norm(a) == norm(sp))) { continue; }
            cur.push(json!(sp));
            aliases.push(sp.clone());
        }
        target["aliases"] = Value::Array(cur);
    }
    let new = Domains::parse(&new_doc).map_err(|e| MergeError::new("refused", t(format!("合并后的域配置无效：{e}"), format!("the merged domain registry is invalid: {e}"))))?;
    for sp in &spellings {
        if new.message_domain(sp).as_deref() != Some(into.as_str()) {
            refusals.push(t(format!("写法「{sp}」合并后不会解析到「{into}」"), format!("spelling '{sp}' would not resolve to '{into}' after the merge")));
        }
    }
    let tag = match &args.tag {
        TagChoice::None => (None, None),
        TagChoice::Label(l) => {
            let l = l.trim().trim_start_matches(['#', '＃']).to_string();
            if !todos::valid_tag(&l) { return Err(MergeError::new("invalid", t(format!("标签「{l}」无效（1–32 个字母/数字/中文/_-/，至少含一个字母）"), format!("invalid tag '{l}' (1–32 letters / digits / CJK / _ - /, at least one letter)")))); }
            (Some(l), None)
        }
        TagChoice::Default => match todos::tag_from_label(&f.label) {
            Some(tag) => (Some(tag), None),
            None => (None, Some(t(format!("名称「{}」不能转成 #标签，迁入的待办不加标签（可用 --tag 指定）", f.label), format!("label '{}' is not a valid #tag; moved todos get no tag (use --tag)", f.label)))),
        },
    };
    let old_default_bucket = s(&rules::load(root).map_err(MergeError::from)?["default_bucket"]).trim().to_string();
    // The backup / journal directory is named after the stamp: never one an earlier (e.g. abandoned) merge used.
    let now = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let stamp = std::iter::once(now.clone()).chain((2..).map(|n| format!("{now}-{n}")))
        .find(|st| fs::symlink_metadata(backups_root(root).join(format!("domain-merge-{from}-{st}"))).is_err()).unwrap();
    let mut ctx = Ctx {
        from: from.clone(), into: into.clone(), from_label: f.label.clone(), into_label,
        from_inbox: f.inbox.trim_end_matches('/').into(), from_inbox_key: f.inbox_key.clone(), into_inbox,
        strict: f.isolation == Isolation::Strict, into_pool: memory::pool_domain(&new).as_deref() == Some(into.as_str()),
        spellings, aliases, tag: tag.0, tag_note: tag.1, stamp,
        old_domains: old_doc, new_domains: new_doc, old_default_bucket, sources_doc: None, sources_pre: String::new(), sources_notes: vec![], rekeys: vec![],
        card_dirs: vec![], legacy_scratch: vec![],
        valid_cards: json_files(&root.join("state/proposals").join(&from)).into_iter().filter_map(|p| {
            let doc = util::read_json(&p);
            let payload = serde_json::from_value::<crate::proposals::SessionProposalPayload>(doc["payload"].clone()).ok()?;
            (crate::proposals::compute_content_hash(&s(&doc["domain"]), &payload) == s(&doc["content_hash"])).then(|| s(&doc["id"]))
        }).collect(),
    };
    if !probe { plan_sources(root, &mut ctx, &old, &new, locale, &mut refusals)?; }
    (ctx.card_dirs, ctx.legacy_scratch) = card_dirs(root, &ctx);
    Ok((ctx, refusals))
}

/// Computes the sources.json rewrite and the collector re-keys (refusals: a second feishu / wecom, colliding mail
/// accounts, an invalid result).
fn plan_sources(root: &Path, ctx: &mut Ctx, old: &Domains, new: &Domains, locale: Locale, refusals: &mut Vec<String>) -> MResult<()> {
    let t = |zh: String, en: String| tr(locale, zh, en);
    let doc = sources::read_doc(root).map_err(|e| MergeError::new("refused", e))?;
    let conns = sources::connections(&doc, old, "sources.json").map_err(|e| MergeError::new("refused", e))?;
    if !conns.iter().any(|c| c.workspace == ctx.from) { return Ok(()); }
    let (from, into) = (ctx.from.clone(), ctx.into.clone());
    let mut out: Vec<Connection> = conns.iter().filter(|c| c.workspace != from).cloned().collect();
    for c in conns.iter().filter(|c| c.workspace == from) {
        let mut next = c.clone();
        next.workspace = into.clone();
        let target_has = |kind: &str, out: &[Connection]| out.iter().any(|o| o.workspace == into && o.kind == kind && o.primary);
        match c.kind.as_str() {
            "feishu" | "wecom" if target_has(&c.kind, &out) => {
                let k = sources::default_label(&c.kind, locale);
                refusals.push(t(format!("「{into}」已有{k}连接，「{from}」的{k}连接（{}）无法并入：一个空间只能有一个；请先删除其中一个", c.id),
                    format!("'{into}' already has a {k} connection; '{from}''s {k} connection ({}) cannot join it (one per space): delete one first", c.id)));
                continue;
            }
            "mail" if target_has("mail", &out) => {
                let target = out.iter_mut().find(|o| o.workspace == into && o.kind == "mail").unwrap();
                let taken: HashSet<String> = target.config["accounts"].as_array().into_iter().flatten().map(|a| s(&a["id"])).collect();
                let mut moved = vec![];
                for acct in c.config["accounts"].as_array().into_iter().flatten() {
                    let id = s(&acct["id"]);
                    if taken.contains(&id) {
                        refusals.push(t(format!("邮箱账号 id「{id}」在「{from}」和「{into}」中重复，请先给其中一个改名"), format!("mail account id '{id}' exists in both '{from}' and '{into}'; rename one first")));
                        continue;
                    }
                    let mut a = acct.clone();
                    if let Some(o) = a.as_object_mut() { o.shift_remove("enabled"); }
                    if sources::no_explicit_credential(&a) { a["keychain_service"] = json!(sources::mail_keychain_service(&from, &id)); }
                    if !c.enabled || acct["enabled"] == false { a["enabled"] = json!(false); }
                    moved.push(a);
                }
                if !target.enabled && c.enabled && !moved.is_empty() {
                    ctx.sources_notes.push(t(format!("「{into}」的邮件连接未启用：迁入的邮箱账号要启用该连接后才会同步"), format!("the mail connection of '{into}' is disabled: moved mailboxes sync only once it is enabled")));
                }
                let list = target.config["accounts"].as_array_mut();
                match list { Some(l) => l.extend(moved), None => target.config["accounts"] = json!(moved) }
                ctx.sources_notes.push(t(format!("邮件连接 {} 的账号并入 {}（凭据名保持不变）", c.id, target.id), format!("mailboxes of mail connection {} join {} (credential names kept)", c.id, target.id)));
                continue;
            }
            kind if sources::MULTI_INSTANCE.contains(&kind) && c.primary && target_has(kind, &out) => {
                next.primary = false;
                ctx.sources_notes.push(t(format!("连接 {} 在「{into}」中成为额外连接（主连接保持不变）", c.id), format!("connection {} becomes an extra connection in '{into}' (its primary stays)", c.id)));
            }
            _ => {}
        }
        sources::pin_default_credentials(c, &mut next);
        if next.config != c.config { ctx.sources_notes.push(t(format!("连接 {} 已固定原凭据名（Keychain / 环境变量），无需重新输入", c.id), format!("connection {} pins its old credential names (Keychain / env); nothing to re-enter", c.id))); }
        out.push(next);
    }
    // Keep the file order: replace each connection in place, dropping merged mail connections.
    let mut ordered: Vec<Connection> = vec![];
    for c in &conns { if let Some(n) = out.iter().find(|o| o.id == c.id) { ordered.push(n.clone()); } }
    let new_doc = sources::to_doc(&ordered, doc.get("wechat"), doc.as_object().unwrap());
    let checked = sources::connections(&new_doc, new, "sources.json").and_then(|c| sources::collectors(&c, new, "sources.json"));
    let new_cols = match checked {
        Ok(cols) => cols,
        Err(e) => { if refusals.is_empty() { refusals.push(t(format!("合并后的 sources.json 无效：{e}"), format!("the merged sources.json is invalid: {e}"))); } return Ok(()); }
    };
    let old_cols = sources::collectors(&conns, old, "sources.json").map_err(|e| MergeError::new("refused", e))?;
    for oc in old_cols.iter().filter(|c| c.domain == from) {
        let nc = new_cols.iter().find(|n| if oc.kind == "mail" { n.kind == "mail" && n.domain == into && n.account == oc.account } else { n.connection == oc.connection });
        let Some(nc) = nc else { continue };
        let seen = |c: &sources::Collector| (c.kind == "mail").then(|| crate::sync::mail::seen_key(c));
        ctx.rekeys.push(Rekey {
            old_key: oc.source_key.clone(), new_key: nc.source_key.clone(),
            old_rel: oc.out_rel().to_string_lossy().replace('\\', "/"), new_rel: nc.out_rel().to_string_lossy().replace('\\', "/"),
            old_seen: seen(oc), new_seen: seen(nc),
        });
    }
    // Deepest first: extras live inside their primary's directory.
    ctx.rekeys.sort_by_key(|r| std::cmp::Reverse(r.old_rel.matches('/').count()));
    ctx.sources_doc = Some(new_doc);
    ctx.sources_pre = util::sha(util::read(&root.join("config/sources.json")).map_err(MergeError::from)?, 16);
    Ok(())
}

/// `session-workspaces/<from>` spelled raw and canonical.
fn ws_from_dirs(root: &Path, id: &str) -> Vec<PathBuf> {
    let ws = crate::projects::workspace_root(root);
    let mut out = vec![ws.join(id)];
    if let Ok(c) = util::canonicalize(&ws) && c != ws { out.push(c.join(id)); }
    out
}

/// This root's card directories under the shared `session-workspaces/<from>/`: every `from` card's id, plus any
/// directory this root's `from` records (cards, verifications, deliveries, runner sessions, chats, merge hints) point
/// into. Also the cards pointing at the legacy scratch dir itself.
fn card_dirs(root: &Path, ctx: &Ctx) -> (Vec<String>, Vec<String>) {
    let bases = ws_from_dirs(root, &ctx.from);
    let is_from = |raw: &str| !raw.trim().is_empty() && ctx.spellings.contains(&norm(raw));
    let (mut dirs, mut legacy): (BTreeSet<String>, BTreeSet<String>) = (BTreeSet::new(), BTreeSet::new());
    fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v { Value::String(x) => out.push(x), Value::Array(a) => a.iter().for_each(|x| strings(x, out)), Value::Object(o) => o.values().for_each(|x| strings(x, out)), _ => {} }
    }
    let mut docs: Vec<(Value, Option<String>)> = vec![];
    for p in json_files(&root.join("state/proposals").join(&ctx.from)) {
        let v = util::read_json(&p);
        let id = s(&v["id"]);
        if crate::proposals::valid_proposal_id(&id) { dirs.insert(id.clone()); }
        docs.push((v, Some(id)));
    }
    for d in ["state/verifications", "state/task_lessons"] { for p in json_files(&root.join(d).join(&ctx.from)) { docs.push((util::read_json(&p), None)); } }
    let mut deliveries = vec![];
    files_under(&root.join("state/deliverables").join(&ctx.from), &mut deliveries);
    for p in deliveries.iter().filter(|p| ext(p) == "json") { docs.push((util::read_json(p), None)); }
    for e in fs::read_dir(root.join("state/runner_sessions")).into_iter().flatten().flatten() {
        let v = util::read_json(&e.path().join("meta.json"));
        if is_from(&s(&v["domain"])) { docs.push((v, None)); }
    }
    for p in json_files(&root.join("state/chat_sessions")) {
        let v = util::read_json(&p);
        if is_from(&s(&v["domain"])) { docs.push((v, None)); }
    }
    docs.push((util::read_json(&root.join("state/merge_hints.json")), None));
    for (v, card) in &docs {
        let mut list = vec![];
        strings(v, &mut list);
        for x in list {
            for b in &bases {
                let b = b.to_string_lossy();
                let Some(rest) = x.strip_prefix(b.as_ref()) else { continue };
                match rest.trim_start_matches('/').split('/').next().filter(|n| !n.is_empty()) {
                    Some(name) if rest.starts_with('/') && name != "." && name != ".." => { dirs.insert(name.to_string()); }
                    None if rest.is_empty() || rest == "/" => { if let Some(c) = card { legacy.insert(c.clone()); } }
                    _ => {}
                }
            }
        }
    }
    (dirs.into_iter().collect(), legacy.into_iter().collect())
}

fn in_flight(root: &Path, ctx: &Ctx, locale: Locale, hold: bool) -> MResult<Vec<Lock>> {
    let t = |zh: String, en: String| tr(locale, zh, en);
    let is_from = |raw: &str| !raw.trim().is_empty() && ctx.spellings.contains(&norm(raw));
    let mut busy = vec![];
    let mut held = vec![];
    match Lock::wait(&root.join("state/locks/sync.lock"), 0.0).map_err(MergeError::from)? {
        Some(l) => if hold { held.push(l) },
        None => busy.push(t("数据源同步正在进行（sync.lock）".into(), "a source sync is running (sync.lock)".into())),
    }
    for p in json_files(&root.join("state/chat_sessions")) {
        let v = util::read_json(&p);
        if !is_from(&s(&v["domain"])) { continue; }
        let sid = p.file_stem().unwrap().to_string_lossy().into_owned();
        match Lock::wait(&root.join("state/locks").join(format!("chat-{sid}.lock")), 0.0).map_err(MergeError::from)? {
            Some(l) => if hold { held.push(l) },
            None => busy.push(t(format!("对话 {sid} 正在运行"), format!("chat session {sid} is running"))),
        }
    }
    for p in json_files(&root.join("state/chat_queue")) {
        if util::read_json(&p)["items"].as_array().into_iter().flatten().any(|i| is_from(&s(&i["domain"]))) {
            busy.push(t(format!("对话 {} 还有排队消息", p.file_stem().unwrap().to_string_lossy()), format!("chat session {} has queued messages", p.file_stem().unwrap().to_string_lossy())));
        }
    }
    for p in json_files(&root.join("state/sessions/queues")) {
        let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
        let dom = stem.strip_prefix("todo__").and_then(|r| r.split_once("__")).map(|(d, _)| d.to_string()).unwrap_or_default();
        if is_from(&dom) && util::read_json(&p)["items"].as_array().is_some_and(|a| !a.is_empty()) {
            busy.push(t(format!("待办会话 {stem} 还有排队轮次"), format!("todo session {stem} has queued turns")));
        }
    }
    for e in fs::read_dir(root.join("state/runner_sessions")).into_iter().flatten().flatten() {
        let meta = util::read_json(&e.path().join("meta.json"));
        if meta["state"] == "running" && is_from(&s(&meta["domain"])) {
            busy.push(t(format!("任务会话 {} 正在运行", e.file_name().to_string_lossy()), format!("task session {} is running", e.file_name().to_string_lossy())));
        }
    }
    for p in json_files(&root.join("state/proposals").join(&ctx.from)) {
        let v = util::read_json(&p);
        if v["status"] == "executing" || v["receipt"]["session_status"] == "running" {
            busy.push(t(format!("任务卡 {} 的会话正在执行", s(&v["id"])), format!("the session of card {} is executing", s(&v["id"]))));
        }
    }
    // Task groups being approved or settled (`state/locks/task-group-<store domain>-<gid>.lock`): `from`'s own, and any
    // other group with a card or the linked todo in `from` (cross-workspace groups live under `all/`).
    for e in fs::read_dir(root.join("state/task_groups")).into_iter().flatten().flatten() {
        let store = e.file_name().to_string_lossy().into_owned();
        for p in json_files(&e.path()) {
            let g = util::read_json(&p);
            let mine = store == ctx.from || is_from(&s(&g["todo_domain"])) || g["card_domains"].as_object().is_some_and(|m| m.values().any(|d| is_from(&s(d))));
            if !mine { continue; }
            let gid = p.file_stem().unwrap().to_string_lossy().into_owned();
            match Lock::wait(&root.join("state/locks").join(format!("task-group-{store}-{gid}.lock")), 0.0).map_err(MergeError::from)? {
                Some(l) => if hold { held.push(l) },
                None => busy.push(t(format!("任务组 {gid} 正在批准或汇总"), format!("task group {gid} is being approved or summarized"))),
            }
        }
    }
    if util::read_json(&root.join("state/auto_queue.json"))["entries"].as_array().into_iter().flatten().any(|e| is_from(&s(&e["domain"]))) {
        busy.push(t("全自动队列里还有该工作区的任务卡".into(), "the full-auto queue still holds cards of this workspace".into()));
    }
    if !busy.is_empty() {
        let mut e = MergeError::new("busy", t(format!("「{}」还有进行中的工作，请等它们结束（或停止）后再合并", ctx.from), format!("'{}' still has work in flight; wait for it (or stop it) and retry", ctx.from)));
        e.reasons = busy;
        return Err(e);
    }
    Ok(held)
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && ext(p) == "json").collect();
    v.sort();
    v
}

fn backups_root(root: &Path) -> PathBuf { root.join("state/backups") }

/// The journal embeds the planned sources.json (which may hold in-file secrets): owner-only permissions.
fn write_journal(path: &Path, j: &Journal) -> util::Result<()> { util::write_private_json(path, &serde_json::to_value(j).map_err(|e| e.to_string())?) }

/// A resumed merge runs with the options it was planned with: different `--into` / `--tag` are refused.
fn check_resume_args(root: &Path, args: &MergeArgs, ctx: &Ctx, locale: Locale) -> MResult<()> {
    let into_ok = args.into.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_none_or(|raw| {
        norm(raw) == ctx.into || domains_doc(root).ok().and_then(|d| Domains::parse(&d).ok()).and_then(|r| r.resolve(raw)).as_deref() == Some(ctx.into.as_str())
    });
    let tag_ok = match &args.tag {
        TagChoice::Default => true,
        TagChoice::None => ctx.tag.is_none(),
        TagChoice::Label(l) => ctx.tag.as_deref() == Some(l.trim().trim_start_matches(['#', '＃'])),
    };
    if into_ok && tag_ok { return Ok(()); }
    Err(MergeError::new("invalid", tr(locale,
        format!("「{}」有一次未完成的合并（并入「{}」，标签 {}）：请用相同的选项重新运行以完成它", ctx.from, ctx.into, ctx.tag.as_deref().unwrap_or("无")),
        format!("an unfinished merge of '{}' exists (into '{}', tag {}): rerun with the same options to finish it", ctx.from, ctx.into, ctx.tag.as_deref().unwrap_or("none")))))
}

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

fn new_run(root: &Path, ctx: Ctx, live: bool, resume: bool, locale: Locale) -> MResult<Run<'_>> {
    let new = Domains::parse(&ctx.new_domains).map_err(|e| MergeError::new("invalid", e.to_string()))?;
    let paths = moved_prefixes(root, &ctx);
    Ok(Run { root, ctx, new, live, resume, tolerant: false, probe: false, locale, actions: vec![], notices: vec![], visibility: vec![], refusals: vec![], touched: BTreeSet::new(), paths })
}

/// Old → new prefixes of every directory the merge moves: snapshot re-keys first (most specific), then the inbox, the
/// per-domain state directories and the task-session directories, each relative and absolute (raw and canonical root).
fn moved_prefixes(root: &Path, ctx: &Ctx) -> Vec<(String, String)> {
    let mut rel: Vec<(String, String)> = ctx.rekeys.iter().filter(|r| r.old_rel != r.new_rel).map(|r| (format!("{}/", r.old_rel), format!("{}/", r.new_rel))).collect();
    rel.push((format!("{}/", ctx.from_inbox), format!("{}/", ctx.into_inbox)));
    rel.extend(STATE_DIRS.iter().map(|d| (format!("state/{d}/{}/", ctx.from), format!("state/{d}/{}/", ctx.into))));
    let mut roots = vec![root.to_path_buf()];
    if let Ok(c) = util::canonicalize(root) && c != root { roots.push(c); }
    let abs = |base: &Path, r: &str| format!("{}/", base.join(r.trim_end_matches('/')).to_string_lossy());
    let mut out: Vec<(String, String)> = vec![];
    for base in &roots { out.extend(rel.iter().map(|(a, b)| (abs(base, a), abs(base, b)))); }
    // Only this root's card directories (the shared `<from>/` scratch dir itself and foreign entries stay put).
    let ws = crate::projects::workspace_root(root);
    let mut wss = vec![ws.clone()];
    if let Ok(c) = util::canonicalize(&ws) && c != ws { wss.push(c); }
    for w in wss {
        for name in &ctx.card_dirs { out.push((abs(&w.join(&ctx.from), name), abs(&w.join(&ctx.into), name))); }
    }
    out.extend(rel);
    out
}

fn plan_of(run: Run) -> MergePlan {
    let mut notices = run.ctx.sources_notes.clone();
    notices.extend(run.ctx.tag_note.clone());
    notices.extend(run.notices);
    let mut seen = HashSet::new();
    notices.retain(|n| seen.insert(n.clone()));
    MergePlan {
        from: run.ctx.from, into: run.ctx.into, from_label: run.ctx.from_label, into_label: run.ctx.into_label, strict: run.ctx.strict,
        tag: run.ctx.tag, aliases: run.ctx.aliases, actions: run.actions, visibility: if run.ctx.strict { run.visibility } else { vec![] },
        notices, resume: run.resume,
    }
}

/// Plan-time safety net: any path under the data root named after the source (a spelling or its inbox basename, as a
/// whole component or a file stem) that no step handles is listed as an unknown store, so new stores are never
/// silently left behind. Skips backups / archives / locks, append-only logs and WeChat message history.
fn sweep_unknown(run: &mut Run) {
    for f in unknown_stores(run) {
        let n = run.t(format!("未知存储，未迁移：{f}"), format!("unknown store, not migrated: {f}"));
        run.notices.push(n);
    }
}

/// The paths [`sweep_unknown`] reports (relative). A probe skips directories without any file.
fn unknown_stores(run: &Run) -> Vec<String> {
    fn walk(run: &Run, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            let rel = rel_of(run.root, &p);
            if ["state/backups", "state/archived-snapshots", "state/locks", "state/search.db", "state/views"].iter().any(|x| rel == *x || rel.starts_with(&format!("{x}/"))) { continue; }
            let is_dir = util::real_dir(&p);
            if !is_dir && ((rel.starts_with("state/") && (rel.ends_with(".jsonl") || rel.ends_with(".log"))) || (rel.starts_with("inbox/wechat/") && rel != "inbox/wechat/buckets.json")) { continue; }
            let handled = run.touched.iter().any(|t| rel == *t || rel.starts_with(&format!("{t}/")));
            if handled { continue; }
            let name = e.file_name().to_string_lossy().to_lowercase();
            let stem = name.split('.').next().unwrap_or("").to_string();
            if run.ctx.spellings.contains(&name) || run.ctx.spellings.contains(&stem) {
                let empty = run.probe && is_dir && { let mut files = vec![]; files_under(&p, &mut files); files.is_empty() };
                if !empty { out.push(rel); }
                continue;
            }
            if is_dir { walk(run, &p, out); }
        }
    }
    let mut found = vec![];
    walk(run, run.root, &mut found);
    // The task-session root (inside the data root only in tests) is handled by `session_workspaces`, per card.
    let ws = rel_of(run.root, &crate::projects::workspace_root(run.root));
    found.retain(|f| f != &ws && !f.starts_with(&format!("{ws}/")));
    found
}

/// Where workspace `id` is still referenced, one owner-facing line per store (empty = nothing but the registry entry and
/// files every workspace has). The single list of stores is the merge's own: a dry, never-writing walk of [`STEPS`]
/// marked `reference` (as if merging into `into`, another existing space), plus every unknown store named after it.
/// Used to refuse deleting a workspace that should be merged instead; expensive (walks the data root), so callers run
/// it only when a workspace is actually removed. Refusals of the merge itself (clashes with `into`) are ignored.
pub fn references(root: &Path, id: &str, into: &str) -> MResult<Vec<String>> {
    count_reference_scan();
    let locale = crate::runtime::locale(root);
    let args = MergeArgs { from: id.into(), into: Some(into.into()), tag: TagChoice::None, allow_strict: true };
    let (ctx, _) = build_ctx(root, &args, locale, true)?;
    let mut run = new_run(root, ctx, false, false, locale)?;
    run.probe = true;
    // A step that cannot migrate something (a clash with the stand-in target) refuses instead of acting: that store is
    // still referenced too.
    let mut clashes = vec![];
    for step in STEPS {
        (step.run)(&mut run)?;
        let refused = std::mem::take(&mut run.refusals);
        if step.reference { clashes.extend(refused); }
    }
    let mut out: Vec<String> = run.actions.iter().filter(|a| STEPS.iter().any(|s| s.id == a.step && s.reference)).map(|a| a.summary.clone()).collect();
    out.extend(clashes);
    for f in unknown_stores(&run) { out.push(run.t(format!("{f}（未知存储）"), format!("{f} (unknown store)"))); }
    Ok(out)
}

/// What [`dry`] found: the plan, the frozen context, the paths a live run touches, and the journal (with its directory)
/// of the interrupted merge it resumes.
struct Dry { plan: MergePlan, ctx: Ctx, touched: BTreeSet<String>, journal: Option<(PathBuf, Journal)> }

/// Dry run: every refusal, then the plan. Writes nothing. A resumed merge (its in-progress journal) keeps its frozen
/// plan and options, and is checked like a fresh one for every step not done yet: work in flight, refusals (only the
/// step an interrupted run had begun tolerates its own partial output) and the strict confirmation.
fn dry(root: &Path, args: &MergeArgs, locale: Locale) -> MResult<Dry> {
    let journal = find_journal(root, &args.from);
    let (ctx, mut refusals) = match &journal {
        Some((_, j)) => { check_resume_args(root, args, &j.ctx, locale)?; (j.ctx.clone(), vec![]) }
        None => build_ctx(root, args, locale, false)?,
    };
    in_flight(root, &ctx, locale, false)?;
    let mut run = new_run(root, ctx.clone(), false, journal.is_some(), locale)?;
    for step in STEPS {
        if let Some((_, j)) = &journal && j.done.iter().any(|d| d == step.id) { continue; }
        run.tolerant = journal.as_ref().is_some_and(|(_, j)| j.current.as_deref() == Some(step.id));
        (step.run)(&mut run)?;
    }
    run.tolerant = false;
    if journal.is_none() { sweep_unknown(&mut run); }
    refusals.append(&mut run.refusals);
    if !refusals.is_empty() {
        let mut e = MergeError::new("refused", tr(locale, format!("不能合并「{}」：", ctx.from), format!("cannot merge '{}':", ctx.from)));
        e.reasons = refusals;
        return Err(e);
    }
    if ctx.strict && !args.allow_strict {
        let mut e = MergeError::new("confirm_required", tr(locale,
            format!("「{}」是严格隔离工作区：合并后以下内容对默认空间（记忆对所有会话）可见。确认请加 --allow-strict / allow_strict: true", ctx.from),
            format!("'{}' is a strict workspace: after the merge the following becomes visible to the default space (memory to every session). Confirm with --allow-strict / allow_strict: true", ctx.from)));
        e.visibility = run.visibility.clone();
        return Err(e);
    }
    let touched = std::mem::take(&mut run.touched);
    Ok(Dry { plan: plan_of(run), ctx, touched, journal })
}

/// Dry run: the full plan (actions, visibility of a strict source, notices) or why the merge cannot run.
pub fn plan(root: &Path, args: &MergeArgs) -> MResult<MergePlan> {
    let locale = crate::runtime::locale(root);
    dry(root, args, locale).map(|d| d.plan)
}

/// Applies the merge (or resumes an interrupted one).
pub fn apply(root: &Path, args: &MergeArgs) -> MResult<MergeResult> { apply_until(root, args, None, &|| Ok(()), &|_| ()) }

/// [`apply`] running `check` once the config locks are held (the console's optimistic version check).
pub fn apply_checked(root: &Path, args: &MergeArgs, check: &dyn Fn() -> MResult<()>) -> MResult<MergeResult> { apply_until(root, args, None, check, &|_| ()) }

/// [`apply`] stopping after `stop_after` steps (tests simulate a crash with it); `before_step` runs before each pending
/// step (tests change a store between the plan and the step with it).
fn apply_until(root: &Path, args: &MergeArgs, stop_after: Option<usize>, check: &dyn Fn() -> MResult<()>, before_step: &dyn Fn(&str)) -> MResult<MergeResult> {
    let locale = crate::runtime::locale(root);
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
            let marks = (run.actions.len(), run.notices.len(), run.visibility.len());
            run.live = false;
            let checked = (step.run)(&mut run);
            run.live = true;
            run.actions.truncate(marks.0);
            run.notices.truncate(marks.1);
            run.visibility.truncate(marks.2);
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
    if journal.done.len() == STEPS.len() {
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
    let locale = crate::runtime::locale(root);
    let _config = Lock::acquire(root, "config.lock").map_err(MergeError::from)?;
    let Some((dir, mut j)) = find_journal(root, from) else {
        return Err(MergeError::new("not_found", tr(locale, format!("「{from}」没有未完成的合并"), format!("no unfinished merge of '{from}'"))));
    };
    j.status = "abandoned".into();
    j.abandoned_at = Some(util::iso_now());
    write_journal(&dir.join(JOURNAL), &j)?;
    Ok(Abandoned { from: j.ctx.from, into: j.ctx.into, backup: rel_of(root, &dir), steps_done: j.done })
}

// ---------------------------------------------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------------------------------------------

fn step_sources(run: &mut Run) -> util::Result<()> {
    let Some(doc) = run.ctx.sources_doc.clone() else { return Ok(()) };
    let cur = run.read_json("config/sources.json")?.unwrap_or_default();
    if cur == doc { return Ok(()); }
    // A resumed merge never overwrites edits made since it was planned.
    if util::sha(util::read(&run.path("config/sources.json"))?, 16) != run.ctx.sources_pre {
        return Err(run.t("config/sources.json 在合并开始后被修改过，已停止：请恢复备份中的版本或手动完成该步骤后重试".into(),
            "config/sources.json changed after the merge started; stopped: restore the backed-up copy or finish this step by hand, then rerun".into()));
    }
    run.touch("config/sources.json");
    let n = cur["connections"].as_array().into_iter().flatten().filter(|c| run.is_from(&s(&c["workspace"]))).count();
    let summary = run.t(format!("{n} 个数据源连接改到「{}」", run.ctx.into), format!("{n} source connection(s) move to '{}'", run.ctx.into));
    run.act("sources", summary, vec!["config/sources.json".into()]);
    if cur["connections"].as_array().into_iter().flatten().any(|c| c["kind"] == "feishu" && run.is_from(&s(&c["workspace"]))) {
        let n = run.t("飞书实时事件进程（feishu-events）需重启才能识别连接的变更".into(), "restart feishu-events to pick up the moved Feishu connection".into());
        run.notices.push(n);
    }
    if run.ctx.strict {
        let v = run.t(format!("{n} 个数据源连接以后同步到「{}」", run.ctx.into), format!("{n} source connection(s) sync into '{}' from now on", run.ctx.into));
        run.visibility.push(v);
    }
    if run.live { run.write_json("config/sources.json", &doc)?; }
    Ok(())
}

fn step_snapshots(run: &mut Run) -> util::Result<()> {
    let rekeys = run.ctx.rekeys.clone();
    if rekeys.is_empty() { return Ok(()); }
    let mut moved = vec![];
    for r in &rekeys {
        if r.old_rel == r.new_rel { continue; }
        let (src, dst) = (run.path(&r.old_rel), run.path(&r.new_rel));
        if fs::symlink_metadata(&src).is_err() { continue; }
        let mut conflicts = vec![];
        move_merge(&src, &dst, false, &mut conflicts)?;
        // An extra's directory sits inside its primary's: it was (or will be) moved by its own re-key first.
        let extras: Vec<&Rekey> = rekeys.iter().filter(|o| o.old_rel.starts_with(&format!("{}/", r.old_rel))).collect();
        conflicts.retain(|(a, _)| !extras.iter().any(|e| a.starts_with(run.path(&e.old_rel))));
        if !conflicts.is_empty() && !run.tolerant {
            let c = rel_of(run.root, &conflicts[0].1);
            run.refusals.push(run.t(format!("快照目录冲突：{c} 已存在"), format!("snapshot path conflict: {c} already exists")));
            continue;
        }
        run.touch(r.old_rel.clone());
        moved.push(format!("{} → {}", r.old_rel, r.new_rel));
        if run.live {
            let mut conflicts = vec![];
            move_merge(&src, &dst, true, &mut conflicts)?;
            for (a, _) in conflicts { archive_path(run, &a)?; }
        }
    }
    if !moved.is_empty() {
        let s = run.t(format!("移动 {} 个快照目录（历史仍可检索）", moved.len()), format!("move {} snapshot dir(s) (history stays searchable)", moved.len()));
        run.act("snapshots", s, moved);
    }
    // Sync state: cursors / per-source results / daily counts keyed by source key; mail seen sets by namespace.
    let mut status = run.read_json("state/sync_status.json")?.unwrap_or_default();
    let mut n = 0;
    for sec in ["cursors", "sources", "daily_increments"] {
        let Some(o) = status.get_mut(sec).and_then(Value::as_object_mut) else { continue };
        for r in &rekeys {
            if let Some(v) = o.shift_remove(&r.old_key) { if !o.contains_key(&r.new_key) { o.insert(r.new_key.clone(), v); } n += 1; }
        }
    }
    if n > 0 {
        run.touch("state/sync_status.json");
        let s = run.t(format!("同步游标与状态改到新的 source key（{n} 项）"), format!("re-key {n} sync cursor / status entries"));
        run.act("snapshots", s, vec!["state/sync_status.json".into()]);
        if run.live { run.write_json("state/sync_status.json", &status)?; }
    }
    let mut seen = run.read_json("state/seen_ids.json")?.unwrap_or_default();
    let mut m = 0;
    if let Some(o) = seen.as_object_mut() {
        for r in &rekeys {
            let (Some(a), Some(b)) = (&r.old_seen, &r.new_seen) else { continue };
            if a == b { continue; }
            if let Some(v) = o.shift_remove(a) { if !o.contains_key(b) { o.insert(b.clone(), v); } m += 1; }
        }
    }
    if m > 0 {
        run.touch("state/seen_ids.json");
        let s = run.t(format!("邮件去重记录改到新命名空间（{m} 项）"), format!("re-key {m} mail seen set(s)"));
        run.act("snapshots", s, vec!["state/seen_ids.json".into()]);
        if run.live { run.write_json("state/seen_ids.json", &seen)?; }
    }
    Ok(())
}

/// Moves `abs` (a leftover that cannot join the target) to `state/archived-snapshots/<stamp>/<from>/<rel>`.
fn archive_path(run: &mut Run, abs: &Path) -> util::Result<String> {
    let dest = run.archive_dir().join(rel_of(run.root, abs));
    let dest = std::iter::once(dest.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", dest.display())))).find(|p| fs::symlink_metadata(p).is_err()).unwrap();
    if run.live {
        fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::rename(abs, &dest).map_err(|e| format!("archive {}: {e}", abs.display()))?;
    }
    let r = rel_of(run.root, &dest);
    let n = run.t(format!("无法并入的文件已移到 {r}"), format!("a file that could not be merged was moved to {r}"));
    run.notices.push(n);
    Ok(r)
}

fn step_inbox(run: &mut Run) -> util::Result<()> {
    let (src, dst) = (run.path(&run.ctx.from_inbox), run.path(&run.ctx.into_inbox));
    if util::real_dir(&src) {
        let mut files = vec![];
        files_under(&src, &mut files);
        // Every workspace has the per-domain WeChat summary (rewritten by each sync): not a reference of its own.
        if run.probe { files.retain(|f| !bookkeeping(f) && (f.parent() != Some(src.as_path()) || f.file_name().is_none_or(|n| n != "wechat_today.json"))); }
        let count = files.len();
        run.touch(run.ctx.from_inbox.clone());
        if count > 0 || run.live {
            let s = run.t(format!("{} 中其余 {count} 个文件并入 {}", run.ctx.from_inbox, run.ctx.into_inbox), format!("move the other {count} file(s) of {} into {}", run.ctx.from_inbox, run.ctx.into_inbox));
            run.act("inbox", s, vec![run.ctx.from_inbox.clone()]);
            if run.ctx.strict {
                let v = run.t(format!("收件快照 {count} 个文件（{}）", run.ctx.from_inbox), format!("{count} inbox snapshot file(s) ({})", run.ctx.from_inbox));
                run.visibility.push(v);
            }
        }
        for e in fs::read_dir(&src).into_iter().flatten().flatten() {
            let name = e.file_name();
            // Rewritten by every WeChat sync for each domain; the target has its own.
            if name == "wechat_today.json" { if run.live { fs::remove_file(e.path()).map_err(|e| e.to_string())?; } continue; }
            let mut conflicts = vec![];
            move_merge(&e.path(), &dst.join(&name), run.live, &mut conflicts)?;
            for (a, _) in conflicts { archive_path(run, &a)?; }
        }
        if run.live {
            let mut left = vec![];
            files_under(&src, &mut left);
            if left.is_empty() { fs::remove_dir_all(&src).map_err(|e| e.to_string())?; } else { for f in left { archive_path(run, &f)?; } let _ = fs::remove_dir_all(&src); }
        }
    }
    // Moved snapshots still name the source in their `domain` field (feishu: inbox key, mail: id). A probe counted
    // those files above already.
    if run.probe { return Ok(()); }
    let n = rewrite_records(run, &src, &dst)?;
    if n > 0 {
        let s = run.t(format!("改写 {n} 个快照文件里的工作区标记"), format!("rewrite the workspace field of {n} snapshot file(s)"));
        run.act("inbox", s, vec![]);
    }
    Ok(())
}

fn step_buckets(run: &mut Run) -> util::Result<()> {
    let path = rules::path(run.root);
    let Some(doc) = util::read_json_opt(&path)? else { return Ok(()) };
    let n = doc["buckets"].as_object().into_iter().flatten().filter(|(_, b)| run.is_from(&s(&b["domain"]))).count();
    if n == 0 { return Ok(()); }
    let mut next = doc.clone();
    for (_, b) in next["buckets"].as_object_mut().into_iter().flatten() {
        if run.is_from(&s(&b["domain"])) { b["domain"] = json!(run.ctx.into); }
    }
    let norm_doc = rules::normalize_fields(&next, &run.new, true, false).map_err(|(m, f)| format!("buckets.json ({f}): {m}"))?;
    let arranged = rules::arrange(&norm_doc, &run.new, &run.ctx.old_default_bucket);
    run.touch("inbox/wechat/buckets.json");
    let s = run.t(format!("{n} 条微信分流规则改到「{}」（按工作区顺序重排）", run.ctx.into), format!("{n} WeChat routing rule(s) move to '{}' (re-sorted by workspace order)", run.ctx.into));
    run.act("buckets", s, vec!["inbox/wechat/buckets.json".into()]);
    if run.ctx.strict {
        let v = run.t(format!("{n} 条微信分流规则的会话以后进入「{}」", run.ctx.into), format!("chats of {n} WeChat routing rule(s) land in '{}' from now on", run.ctx.into));
        run.visibility.push(v);
    }
    if run.live { util::write_json(&path, &arranged)?; }
    Ok(())
}

/// Removes the source from an include list (`domains`); a list that would become empty (= every domain) names the
/// target instead. Returns whether it changed.
fn drop_from_include(run: &Run, list: &mut Value, notes: &mut Vec<String>, what: &str) -> bool {
    let Some(a) = list.as_array_mut() else { return false };
    if !a.iter().any(|x| x.as_str().is_some_and(|x| run.is_from(x))) { return false; }
    a.retain(|x| !x.as_str().is_some_and(|x| run.is_from(x)));
    if a.is_empty() {
        a.push(json!(run.ctx.into));
        notes.push(run.t(format!("{what}：只列了「{}」，改为「{}」（空列表会变成所有空间）", run.ctx.from, run.ctx.into), format!("{what}: listed only '{}', now lists '{}' (an empty list would mean every space)", run.ctx.from, run.ctx.into)));
    } else {
        notes.push(run.t(format!("{what}：移除「{}」（其事项并入「{}」后按「{}」的设置处理）", run.ctx.from, run.ctx.into, run.ctx.into), format!("{what}: removed '{}' (its items follow '{}''s setting now)", run.ctx.from, run.ctx.into)));
    }
    true
}
fn drop_from_exclude(run: &Run, list: &mut Value, notes: &mut Vec<String>, what: &str) -> bool {
    let Some(a) = list.as_array_mut() else { return false };
    if !a.iter().any(|x| x.as_str().is_some_and(|x| run.is_from(x))) { return false; }
    a.retain(|x| !x.as_str().is_some_and(|x| run.is_from(x)));
    notes.push(run.t(format!("{what}：移除排除项「{}」（否则会排除整个「{}」）；迁入的事项按「{}」的设置处理", run.ctx.from, run.ctx.into, run.ctx.into), format!("{what}: removed the exclusion of '{}' (it would exclude all of '{}'); moved items follow '{}''s setting", run.ctx.from, run.ctx.into, run.ctx.into)));
    true
}

fn step_events(run: &mut Run) -> util::Result<()> {
    let Some(mut doc) = run.read_json("config/events.json")? else { return Ok(()) };
    let mut notes = vec![];
    let mut changed = false;
    let mut streams = 0;
    for st in doc["feishu_streams"].as_array_mut().into_iter().flatten() {
        if run.is_from(&s(&st["domain"])) { st["domain"] = json!(run.ctx.into); streams += 1; }
    }
    if streams > 0 {
        changed = true;
        notes.push(run.t(format!("{streams} 个飞书事件流改到「{}」，需重启 feishu-events", run.ctx.into), format!("{streams} Feishu stream(s) move to '{}'; restart feishu-events", run.ctx.into)));
    }
    if let Some(map) = doc.pointer_mut("/coding_loop/auto_mode/domains").and_then(Value::as_object_mut) {
        let keys: Vec<String> = map.keys().filter(|k| run.is_from(k)).cloned().collect();
        for k in keys {
            let was_auto = map.shift_remove(&k).is_some_and(|v| v == "auto");
            changed = true;
            let into_auto = map.get(&run.ctx.into).is_some_and(|v| v == "auto");
            if was_auto && !into_auto {
                notes.push(run.t(format!("「{}」原为全自动，「{}」是手动：迁入的待办以后按手动处理", run.ctx.from, run.ctx.into), format!("'{}' was full-auto but '{}' is manual: moved todos are manual from now on", run.ctx.from, run.ctx.into)));
            }
        }
    }
    for (ptr, what) in [("/coding_loop", "coding_loop"), ("/coding_loop/general", "coding_loop.general"), ("/auto_session_proposals", "auto_session_proposals")] {
        let Some(sec) = doc.pointer_mut(ptr) else { continue };
        let mut inc = sec["domains"].take();
        if drop_from_include(run, &mut inc, &mut notes, &format!("{what}.domains")) { changed = true; }
        if !inc.is_null() { sec["domains"] = inc; }
        let mut exc = sec["exclude_domains"].take();
        if drop_from_exclude(run, &mut exc, &mut notes, &format!("{what}.exclude_domains")) { changed = true; }
        if !exc.is_null() { sec["exclude_domains"] = exc; }
    }
    if !changed { return Ok(()); }
    run.touch("config/events.json");
    let s = run.t("改写 events.json 中的工作区引用".into(), "rewrite workspace references in events.json".into());
    run.act("events", s, vec!["config/events.json".into()]);
    run.notices.extend(notes);
    if run.live { run.write_json("config/events.json", &doc)?; }
    Ok(())
}

fn step_memory_config(run: &mut Run) -> util::Result<()> {
    let Some(mut doc) = run.read_json("config/memory.json")? else { return Ok(()) };
    let mut notes = vec![];
    let Some(sec) = doc.get_mut("dreaming") else { return Ok(()) };
    let mut list = sec["domains"].take();
    let changed = drop_from_include(run, &mut list, &mut notes, "memory.dreaming.domains");
    if !list.is_null() { sec["domains"] = list; }
    if !changed { return Ok(()); }
    run.touch("config/memory.json");
    let s = run.t("改写 memory.json 的做梦范围".into(), "rewrite the dreaming scope in memory.json".into());
    run.act("memory_config", s, vec!["config/memory.json".into()]);
    run.notices.extend(notes);
    if run.live { run.write_json("config/memory.json", &doc)?; }
    Ok(())
}

fn step_notes(run: &mut Run) -> util::Result<()> {
    let Some(mut doc) = run.read_json("config/notes.json")? else { return Ok(()) };
    let Some(map) = doc.get_mut("domains").and_then(Value::as_object_mut) else { return Ok(()) };
    let keys: Vec<String> = map.keys().filter(|k| run.is_from(k)).cloned().collect();
    if keys.is_empty() { return Ok(()); }
    let into = run.ctx.into.clone();
    if map.contains_key(&into) || map.keys().any(|k| k != &into && run.new.resolve(k).as_deref() == Some(into.as_str()) && !run.is_from(k)) {
        // One atomic write: never a partial output of its own, so a resumed run refuses too.
        let r = run.t(format!("「{}」和「{into}」都配置了 Obsidian Vault，请先删除其中一个", run.ctx.from), format!("both '{}' and '{into}' have an Obsidian vault configured; remove one first", run.ctx.from));
        run.refusals.push(r);
        return Ok(());
    }
    for k in keys { let v = map.shift_remove(&k).unwrap(); map.insert(into.clone(), v); }
    run.touch("config/notes.json");
    let s = run.t(format!("Obsidian Vault 配置改到「{into}」"), format!("the Obsidian vault configuration moves to '{into}'"));
    run.act("notes", s, vec!["config/notes.json".into()]);
    if run.ctx.strict { let v = run.t("Obsidian Vault（笔记目录）".into(), "the Obsidian vault (notes directory)".into()); run.visibility.push(v); }
    if run.live { run.write_json("config/notes.json", &doc)?; }
    Ok(())
}

/// Rewrites one JSON config file with [`Run::rewrite_values`].
fn rewrite_config(run: &mut Run, step: &'static str, rel: &str) -> util::Result<()> {
    let Some(mut doc) = run.read_json(rel)? else { return Ok(()) };
    let n = run.rewrite_values(&mut doc);
    if n == 0 { return Ok(()); }
    run.touch(rel);
    let s = run.t(format!("改写 {rel} 中 {n} 处工作区引用"), format!("rewrite {n} workspace reference(s) in {rel}"));
    run.act(step, s, vec![rel.into()]);
    if run.live { run.write_json(rel, &doc)?; }
    Ok(())
}

fn step_personas(run: &mut Run) -> util::Result<()> { rewrite_config(run, "personas", "config/personas.json") }

fn step_hooks_bot(run: &mut Run) -> util::Result<()> {
    rewrite_config(run, "hooks_bot", "config/hooks.json")?;
    rewrite_config(run, "hooks_bot", "config/bot.json")
}

/// Rewrites the `domains:` of a skill's front matter (inline `[a, b]` or a block list).
fn rewrite_skill(run: &Run, text: &str) -> Option<String> {
    let body = text.strip_prefix("---\n")?;
    let end = body.find("\n---")?;
    let (fm, rest) = (&body[..end], &body[end..]);
    let mut out = vec![];
    let (mut changed, mut in_list, mut have_into) = (false, false, false);
    for line in fm.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("domains:") {
            let v = v.trim();
            in_list = v.is_empty();
            if !in_list {
                let inner = v.trim_start_matches('[').trim_end_matches(']');
                let mut items: Vec<String> = vec![];
                for p in inner.split(',').map(|p| p.trim().trim_matches(['"', '\'']).trim().to_string()).filter(|p| !p.is_empty()) {
                    let p = if run.is_from(&p) { changed = true; run.ctx.into.clone() } else { p };
                    if !items.contains(&p) { items.push(p); }
                }
                out.push(format!("domains: [{}]", items.join(", ")));
                continue;
            }
            out.push(line.to_string());
            continue;
        }
        if in_list && let Some(item) = t.strip_prefix("- ") {
            let item = item.trim().trim_matches(['"', '\'']).trim();
            if item == run.ctx.into { have_into = true; }
            if run.is_from(item) {
                changed = true;
                if have_into { continue; }
                have_into = true;
                out.push(line.replacen(item, &run.ctx.into, 1));
                continue;
            }
        } else if !t.is_empty() { in_list = false; }
        out.push(line.to_string());
    }
    changed.then(|| format!("---\n{}{rest}", out.join("\n")))
}

fn step_skills(run: &mut Run) -> util::Result<()> {
    let mut hits = vec![];
    for e in fs::read_dir(run.path("skills/local")).into_iter().flatten().flatten() {
        let p = e.path().join("SKILL.md");
        let Ok(text) = fs::read_to_string(&p) else { continue };
        if let Some(next) = rewrite_skill(run, &text.replace("\r\n", "\n")) { hits.push((p, next)); }
    }
    if hits.is_empty() { return Ok(()); }
    let rels: Vec<String> = hits.iter().map(|(p, _)| rel_of(run.root, p)).collect();
    for r in &rels { run.touch(r.clone()); }
    let s = run.t(format!("{} 个本地技能的适用空间改为「{}」", hits.len(), run.ctx.into), format!("{} local skill(s) now apply to '{}'", hits.len(), run.ctx.into));
    run.act("skills", s, rels);
    if run.live { for (p, next) in hits { util::atomic_write(&p, next.as_bytes())?; } }
    Ok(())
}

fn step_guard_terms(run: &mut Run) -> util::Result<()> {
    let rel = crate::domain_guard::CONFIG_FILE;
    let Some(mut doc) = run.read_json(rel)? else { return Ok(()) };
    let Some(map) = doc.get_mut("extra_terms").and_then(Value::as_object_mut) else { return Ok(()) };
    let keys: Vec<String> = map.keys().filter(|k| run.is_from(k)).cloned().collect();
    if keys.is_empty() { return Ok(()); }
    let n: usize = keys.iter().map(|k| map[k].as_array().map_or(0, Vec::len)).sum();
    for k in keys { map.shift_remove(&k); }
    run.touch(rel);
    let s = run.t(format!("删除「{}」的 {n} 个额外隔离标识词（normal 空间不做标识拦截）", run.ctx.from), format!("drop {n} extra guard term(s) of '{}' (normal spaces are not guarded)", run.ctx.from));
    run.act("guard_terms", s, vec![rel.into()]);
    if run.live { run.write_json(rel, &doc)?; }
    Ok(())
}

/// Text-level rename / merge of the source's key under `domains:` in projects.yaml (keeps comments). JSON-form files
/// are rewritten as JSON.
fn step_projects(run: &mut Run) -> util::Result<()> {
    let rel = "config/projects.yaml";
    let text = util::read_text(&run.path(rel))?;
    if text.trim().is_empty() { return Ok(()); }
    let into = run.ctx.into.clone();
    let next = if let Ok(mut doc) = serde_json::from_str::<Value>(&text) {
        let Some(map) = doc.get_mut("domains").and_then(Value::as_object_mut) else { return Ok(()) };
        let keys: Vec<String> = map.keys().filter(|k| run.is_from(k)).cloned().collect();
        if keys.is_empty() { return Ok(()); }
        for k in keys {
            let v = map.shift_remove(&k).unwrap();
            match map.get_mut(&into) {
                Some(t) => { let add = v["active_projects"].as_array().cloned().unwrap_or_default(); match t["active_projects"].as_array_mut() { Some(a) => a.extend(add), None => t["active_projects"] = json!(add) } }
                None => { map.insert(into.clone(), v); }
            }
        }
        format!("{}\n", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?)
    } else {
        let before = crate::projects::entry_counts(&text);
        let count = |m: &std::collections::HashMap<String, usize>, f: &dyn Fn(&str) -> bool| m.iter().filter(|(k, _)| f(k)).map(|(_, v)| *v).sum::<usize>();
        let is_from = |k: &str| run.is_from(k);
        let is_into = |k: &str| k == into;
        if count(&before, &is_from) == 0 && !text.lines().any(|l| l.trim().split('#').next().unwrap_or("").trim().strip_suffix(':').is_some_and(|k| run.is_from(k.trim().trim_matches(['"', '\'']))) && l.starts_with(' ')) { return Ok(()); }
        // Checked with the production parser: nothing of the source left, every entry kept under the target.
        let merged = merge_projects_yaml(run, &text).filter(|t| {
            let after = crate::projects::entry_counts(t);
            count(&after, &is_from) == 0 && count(&after, &is_into) == count(&before, &is_into) + count(&before, &is_from)
                && !t.lines().any(|l| l.starts_with(' ') && l.trim().split('#').next().unwrap_or("").trim().strip_suffix(':').is_some_and(|k| run.is_from(k.trim().trim_matches(['"', '\'']))))
        });
        match merged {
            Some(t) => t,
            None => {
                // One atomic write: never a partial output of its own, so a resumed run refuses too.
                let r = run.t("config/projects.yaml 无法自动合并（格式不常见），请先手动把该工作区的仓库移到目标空间下".into(), "config/projects.yaml cannot be merged automatically (unusual layout); move the workspace's repositories under the target by hand first".into());
                run.refusals.push(r);
                return Ok(());
            }
        }
    };
    run.touch(rel);
    let s = run.t(format!("projects.yaml 中「{}」的仓库并入「{into}」", run.ctx.from), format!("repositories of '{}' in projects.yaml join '{into}'", run.ctx.from));
    run.act("projects", s, vec![rel.into()]);
    if run.ctx.strict { let v = run.t("projects.yaml 中登记的仓库（路径、关键词）".into(), "repositories listed in projects.yaml (paths, keywords)".into()); run.visibility.push(v); }
    if run.live { util::atomic_write(&run.path(rel), next.as_bytes())?; }
    Ok(())
}

fn merge_projects_yaml(run: &Run, text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let doms = lines.iter().position(|l| l.trim_end() == "domains:" && indent(l) == 0)?;
    // Domain keys: the first indentation level under `domains:`.
    let key_indent = lines[doms + 1..].iter().find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).map(|l| indent(l))?;
    // `family:` or `family:  # comment`.
    let key_of = |l: &str| -> Option<String> {
        let body = l.split(" #").next().unwrap_or(l);
        (indent(l) == key_indent && !l.trim_start().starts_with('#')).then(|| body.trim().strip_suffix(':').map(|k| k.trim().trim_matches(['"', '\'']).to_string())).flatten()
    };
    let end_of = |start: usize| (start + 1..lines.len()).find(|&j| !lines[j].trim().is_empty() && !lines[j].trim_start().starts_with('#') && indent(lines[j]) <= key_indent).unwrap_or(lines.len());
    let from_at = (doms + 1..lines.len()).find(|&i| key_of(lines[i]).is_some_and(|k| run.is_from(&k)))?;
    let into_at = (doms + 1..lines.len()).find(|&i| key_of(lines[i]).as_deref() == Some(run.ctx.into.as_str()));
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    match into_at {
        None => { out[from_at] = format!("{}{}:", " ".repeat(key_indent), run.ctx.into); }
        Some(into_at) => {
            let (fe, ie) = (end_of(from_at), end_of(into_at));
            // Entries of the source's `active_projects:` (lines below it), appended to the target's block.
            // A block without `active_projects:` contributes nothing (only comments / unknown keys, kept in the backup).
            let ap = (from_at + 1..fe).find(|&j| lines[j].split(" #").next().unwrap_or("").trim() == "active_projects:");
            let mut entries: Vec<String> = ap.map(|ap| lines[ap + 1..fe].iter().map(|l| l.to_string()).collect()).unwrap_or_default();
            while entries.last().is_some_and(|l| l.trim().is_empty()) { entries.pop(); }
            let has_ap = (into_at + 1..ie).any(|j| lines[j].split(" #").next().unwrap_or("").trim() == "active_projects:");
            let mut insert_at = ie;
            while insert_at > into_at + 1 && lines[insert_at - 1].trim().is_empty() { insert_at -= 1; }
            let mut block = vec![];
            if !has_ap && !entries.is_empty() { block.push(format!("{}active_projects:", " ".repeat(key_indent + 2))); }
            block.extend(entries);
            // Remove the source block first (it may come before the target), then insert.
            let (a, b) = (from_at, fe);
            let insert_at = if insert_at > a { insert_at - (b - a) } else { insert_at };
            out.drain(a..b);
            out.splice(insert_at..insert_at, block);
        }
    }
    Some(format!("{}\n", out.join("\n").trim_end()))
}

fn step_todos(run: &mut Run) -> util::Result<()> {
    let (from, into) = (run.ctx.from.clone(), run.ctx.into.clone());
    let (src_rel, dst_rel) = (format!("todos/{from}.md"), format!("todos/{into}.md"));
    let src = util::read_text(&run.path(&src_rel))?;
    if !run.path(&src_rel).is_file() { return Ok(()); }
    let todos = todos::Todos::new(run.root);
    let dst = match util::read_text(&run.path(&dst_rel))? { t if t.trim().is_empty() => todos.template(&into)?, t => t };
    let m = todos::merge_into(&from, &src, &into, &dst, run.ctx.tag.as_deref(), run.locale)?;
    if !m.already.is_empty() && !run.tolerant {
        let r = run.t(format!("待办 id 冲突（{}）：「{into}」已有同 id 的待办", m.already.join(", ")), format!("todo id collision ({}): '{into}' already has todos with these ids", m.already.join(", ")));
        run.refusals.push(r);
        return Ok(());
    }
    run.touch(src_rel.clone());
    run.touch(dst_rel.clone());
    let tag = run.ctx.tag.as_ref().map(|t| format!(" #{t}")).unwrap_or_default();
    let s = run.t(format!("{} 条待办并入 {dst_rel}（id 不变；{} 条未完成，{} 条加标签{tag}）", m.moved_ids.len(), m.open, m.tagged),
        format!("{} todo(s) join {dst_rel} (ids unchanged; {} open, {} tagged{tag})", m.moved_ids.len(), m.open, m.tagged));
    run.act("todos", s, vec![src_rel.clone(), dst_rel.clone()]);
    if run.ctx.strict {
        let v = run.t(format!("待办 {} 条（其中未完成 {} 条）", m.moved_ids.len(), m.open), format!("{} todo(s) ({} open)", m.moved_ids.len(), m.open));
        run.visibility.push(v);
    }
    if run.live {
        if m.text != dst || !run.path(&dst_rel).is_file() { util::atomic_write(&run.path(&dst_rel), m.text.as_bytes())?; }
        fs::remove_file(run.path(&src_rel)).map_err(|e| format!("remove {src_rel}: {e}"))?;
    }
    Ok(())
}

fn step_todo_archives(run: &mut Run) -> util::Result<()> {
    let from = run.ctx.from.clone();
    let re = format!(r"^{}-\d{{4}}-\d{{2}}\.md$", fancy_regex::escape(&from));
    let re = fancy_regex::Regex::new(&re).map_err(|e| e.to_string())?;
    let mut hits = vec![];
    for e in fs::read_dir(run.path("todos/archive")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if re.is_match(&name).unwrap_or(false) { hits.push(name); }
    }
    hits.sort();
    if hits.is_empty() { return Ok(()); }
    let mut paths = vec![];
    for name in &hits {
        let month = &name[from.len() + 1..];
        let (src, dst) = (format!("todos/archive/{name}"), format!("todos/archive/{}-{month}", run.ctx.into));
        run.touch(src.clone());
        run.touch(dst.clone());
        paths.push(format!("{src} → {dst}"));
        if !run.live { continue; }
        let (sp, dp) = (run.path(&src), run.path(&dst));
        if !dp.is_file() { fs::rename(&sp, &dp).map_err(|e| e.to_string())?; continue; }
        let body: String = util::read_text(&sp)?.lines().skip_while(|l| l.starts_with("# ") || l.trim().is_empty()).collect::<Vec<_>>().join("\n");
        let mut cur = util::read_text(&dp)?;
        if !body.trim().is_empty() && !cur.trim_end().ends_with(body.trim_end()) {
            if !cur.ends_with('\n') { cur.push('\n'); }
            cur.push_str(&format!("{}\n", body.trim_end()));
            util::atomic_write(&dp, cur.as_bytes())?;
        }
        fs::remove_file(&sp).map_err(|e| e.to_string())?;
    }
    let s = run.t(format!("{} 个待办归档月份并入「{}」", hits.len(), run.ctx.into), format!("{} todo archive month(s) join '{}'", hits.len(), run.ctx.into));
    run.act("todo_archives", s, paths);
    Ok(())
}

fn step_memory(run: &mut Run) -> util::Result<()> {
    let (from, into) = (run.ctx.from.clone(), run.ctx.into.clone());
    let rels = memory::domain_memory_rels(&from);
    if !rels.iter().any(|r| fs::symlink_metadata(run.path(r)).is_ok()) { return Ok(()); }
    if run.probe {
        // An empty skeleton is not memory; any fact, archived line or entity page is.
        for r in &rels { run.touch(r.clone()); }
        if memory::domain_has_memory(run.root, &from) {
            let s = run.t(format!("工作区记忆（{}）", rels[0]), format!("workspace memory ({})", rels[0]));
            run.act("memory", s, rels.to_vec());
        }
        return Ok(());
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let root = run.root;
    // Judged as after the merge: the source's own markers no longer count (it stops being a strict workspace).
    // Fails closed: when the guard cannot run, nothing joins the global layer unchecked (the step stops).
    let locale = run.locale;
    let guard = |text: &str| match crate::domain_guard::check(root, "global", &[text]) {
        Ok(hits) => Ok(hits.into_iter().filter(|h| h.domain != from).collect::<Vec<_>>()),
        Err(e) => Err(tr(locale, format!("域隔离检查无法运行，已停止（不会把未检查的记忆写入通用层）：{e}"), format!("the domain guard check could not run; stopped (no memory joins the global layer unchecked): {e}"))),
    };
    let plan = if run.ctx.into_pool { memory::plan_domain_into_global(root, &from, &today, &guard)? } else { memory::plan_domain_into_domain(root, &from, &into)? };
    for r in &rels { run.touch(r.clone()); }
    for c in &plan.changes { run.touch(c.rel.clone()); }
    let target = if run.ctx.into_pool { run.t("通用个人记忆层".into(), "the global memory layer".into()) } else { memory::domain_memory_rels(&into)[0].clone() };
    // Lines naming other strict workspaces never join the global layer: one workspace named → its memory; several → the
    // global memory archive (`memory::plan_domain_into_global`).
    let one = plan.held.iter().filter(|h| h.workspace().is_some()).count();
    let many = plan.held.len() - one;
    let s = run.t(format!("记忆迁入{target}：{} 条（跳过重复 {}），新建实体页 {}，合并实体页 {}；含其他严格工作区标识的行：{one} 条转入该工作区记忆，{many} 条（含多个工作区标识）移到记忆归档",
        plan.moved, plan.duplicates, plan.pages_created.len(), plan.pages_merged.len()),
        format!("memory joins {target}: {} line(s) (skipping {} duplicate(s)), {} new page(s), {} merged page(s); lines naming other strict workspaces: {one} moved to that workspace's memory, {many} (naming several) moved to the memory archive",
        plan.moved, plan.duplicates, plan.pages_created.len(), plan.pages_merged.len()));
    run.act("memory", s, plan.changes.iter().map(|c| c.rel.clone()).collect());
    if run.ctx.strict && run.ctx.into_pool {
        let v = run.t(format!("记忆 {} 条进入通用层（注入所有会话，含其他严格工作区）；实体页 {} 个", plan.moved, plan.pages_created.len() + plan.pages_merged.len()),
            format!("{} memory line(s) join the global layer (injected into every session, other strict workspaces included); {} entity page(s)", plan.moved, plan.pages_created.len() + plan.pages_merged.len()));
        run.visibility.push(v);
        if one > 0 {
            let v = run.t(format!("记忆 {one} 条（含其他严格工作区标识）转入那个工作区的记忆，对其会话可见"),
                format!("{one} memory line(s) naming another strict workspace move into that workspace's memory (visible to its sessions)"));
            run.visibility.push(v);
        }
    }
    if !run.live { return Ok(()); }
    if !plan.is_empty() { memory::apply_pool_merge(root, &plan, &run.ctx.stamp)?; }
    // Anything still left under the source's memory paths (e.g. a page file with an invalid name) is preserved in the
    // archive, never dropped.
    for r in rels {
        let p = run.path(&r);
        let mut left = vec![];
        files_under(&p, &mut left);
        for f in left { archive_path(run, &f)?; }
        if util::real_dir(&p) { let _ = fs::remove_dir_all(&p); }
    }
    Ok(())
}

fn step_state_dirs(run: &mut Run) -> util::Result<()> {
    let (from, into) = (run.ctx.from.clone(), run.ctx.into.clone());
    for dir in STATE_DIRS {
        let (src, dst) = (run.path(&format!("state/{dir}/{from}")), run.path(&format!("state/{dir}/{into}")));
        if run.probe {
            // Only records count; the directory itself and its bookkeeping files are not use of the workspace.
            let mut files = vec![];
            files_under(&src, &mut files);
            run.touch(format!("state/{dir}/{from}"));
            let records = files.iter().filter(|f| !bookkeeping(f)).count();
            if records > 0 {
                let s = run.t(format!("state/{dir}/{from} 中的 {records} 条记录"), format!("{records} record(s) in state/{dir}/{from}"));
                run.act("state_dirs", s, vec![format!("state/{dir}/{from}")]);
            }
            continue;
        }
        if util::real_dir(&src) {
            let mut conflicts = vec![];
            move_merge(&src, &dst, false, &mut conflicts)?;
            // Fixed-name entries every domain has (indexes, OS junk, locks) merge by rule; only records collide.
            let (fixed, records): (Vec<_>, Vec<_>) = conflicts.into_iter().partition(|(a, b)| fixed_rule(dir, a, b).is_some());
            if !records.is_empty() && !run.tolerant {
                let names: Vec<String> = records.iter().take(3).map(|(a, _)| rel_of(run.root, a)).collect();
                let r = run.t(format!("state/{dir} 中有同名记录：{}", names.join("、")), format!("state/{dir} holds records with the same names: {}", names.join(", ")));
                run.refusals.push(r);
                continue;
            }
            let mut files = vec![];
            files_under(&src, &mut files);
            run.touch(format!("state/{dir}/{from}"));
            for (_, b) in &fixed { run.touch(rel_of(run.root, b)); }
            let s = run.t(format!("state/{dir}/{from} 的 {} 个文件移到 state/{dir}/{into}（{} 个固定名文件按规则合并）", files.len(), fixed.len()),
                format!("move {} file(s) of state/{dir}/{from} to state/{dir}/{into} ({} fixed-name file(s) merged by rule)", files.len(), fixed.len()));
            run.act("state_dirs", s, vec![format!("state/{dir}/{from}")]);
            if run.live {
                let mut conflicts = vec![];
                move_merge(&src, &dst, true, &mut conflicts)?;
                for (a, b) in conflicts {
                    match fixed_rule(dir, &a, &b) {
                        Some(rule) => merge_fixed(rule, &a, &b)?,
                        None => { archive_path(run, &a)?; }
                    }
                }
                if util::real_dir(&src) { let _ = fs::remove_dir_all(&src); }
            }
        }
        // Records inside (and the target's own records pointing into moved folders) still name the source.
        rewrite_records(run, &src, &dst)?;
    }
    if run.live { rehash_proposals(run)?; }
    Ok(())
}

/// How a same-named non-record entry of a per-domain state directory merges (directories always merge recursively in
/// [`move_merge`]; only file pairs get here).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fixed {
    /// `proposals/<dom>/auto_seen.idx` (`{todo_ids, source_ids}` dedup tombstones): union of both lists, target first,
    /// capped like the writer (`proposals::AUTO_SEEN_CAP`, newest kept).
    SeenUnion,
    /// `proposals/<dom>/auto_guard.idx` (`{date}` = runaway-guard notice sent that day): the later date wins.
    NewestDate,
    /// OS junk (`.DS_Store`, `Thumbs.db`, `._*`), lock files, and byte-identical files: the target's stays, the
    /// source's is dropped (backed up).
    DropSource,
}

fn fixed_rule(dir: &str, src: &Path, dst: &Path) -> Option<Fixed> {
    let name = src.file_name()?.to_string_lossy();
    if !src.is_file() || !dst.is_file() { return None; }
    // The same file on both sides (e.g. one message's attachment saved in both domains): nothing to merge.
    if fs::metadata(src).ok()?.len() == fs::metadata(dst).ok()?.len() && fs::read(src).ok() == fs::read(dst).ok() { return Some(Fixed::DropSource); }
    match (dir, name.as_ref()) {
        ("proposals", "auto_seen.idx") => Some(Fixed::SeenUnion),
        ("proposals", "auto_guard.idx") => Some(Fixed::NewestDate),
        (_, n) if os_junk_or_lock(n) => Some(Fixed::DropSource),
        _ => None,
    }
}

/// OS junk (`.DS_Store`, `Thumbs.db`, `._*`) and lock files: never data of their own.
fn os_junk_or_lock(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") || name.starts_with("._") || name.ends_with(".lock")
}

/// Files a [`references`] probe ignores: OS junk, locks, and the fixed-name bookkeeping every domain gets in a per-domain
/// state directory (`proposals/<dom>/auto_seen.idx`, `auto_guard.idx`).
fn bookkeeping(f: &Path) -> bool {
    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    os_junk_or_lock(&name) || matches!(name.as_str(), "auto_seen.idx" | "auto_guard.idx")
}

fn merge_fixed(rule: Fixed, src: &Path, dst: &Path) -> util::Result<()> {
    match rule {
        Fixed::SeenUnion => {
            let (a, b) = (util::read_json(dst), util::read_json(src));
            let mut out = a.clone();
            for k in ["todo_ids", "source_ids"] {
                let mut list: Vec<Value> = a[k].as_array().cloned().unwrap_or_default();
                for v in b[k].as_array().into_iter().flatten() { if !list.contains(v) { list.push(v.clone()); } }
                out[k] = json!(util::retained_tail(list, crate::proposals::AUTO_SEEN_CAP));
            }
            util::write_json(dst, &out)?;
        }
        Fixed::NewestDate => {
            let (a, b) = (util::read_json(dst), util::read_json(src));
            if s(&b["date"]) > s(&a["date"]) { util::write_json(dst, &b)?; }
        }
        Fixed::DropSource => {}
    }
    fs::remove_file(src).map_err(|e| format!("remove {}: {e}", src.display()))
}

/// A card's content hash covers its domain and directory: re-derive it for moved cards whose hash was valid.
fn rehash_proposals(run: &Run) -> util::Result<()> {
    for p in json_files(&run.path(&format!("state/proposals/{}", run.ctx.into))) {
        let Ok(Some(mut doc)) = util::read_json_opt(&p) else { continue };
        if !run.ctx.valid_cards.contains(&s(&doc["id"])) || s(&doc["domain"]) != run.ctx.into { continue; }
        let Ok(payload) = serde_json::from_value::<crate::proposals::SessionProposalPayload>(doc["payload"].clone()) else { continue };
        let hash = crate::proposals::compute_content_hash(&run.ctx.into, &payload);
        if s(&doc["content_hash"]) == hash { continue; }
        doc["content_hash"] = json!(hash);
        util::write_json(&p, &doc)?;
    }
    Ok(())
}

/// Task-session directories (`<state dir>/session-workspaces/<domain>/<card>/`, outside the data root in production):
/// every caller derives a card's directory from its domain, so this root's card directories move with the cards. The
/// `<from>/` parent is shared by every data root on the machine: only the directories listed in the plan move, nothing
/// else there is touched, and `<from>/` is removed only when it ends up empty. Pure renames (not copied to the backup);
/// recorded paths in cards, runner sessions and chats are rewritten by the record steps.
fn step_session_workspaces(run: &mut Run) -> util::Result<()> {
    let base = crate::projects::workspace_root(run.root);
    let (src, dst) = (base.join(&run.ctx.from), base.join(&run.ctx.into));
    if !run.ctx.legacy_scratch.is_empty() {
        let n = run.t(format!("{} 张卡片指向旧的共享临时目录 {}，保持不变", run.ctx.legacy_scratch.len(), src.display()),
            format!("{} card(s) point at the legacy shared scratch dir {}; left as they are", run.ctx.legacy_scratch.len(), src.display()));
        run.notices.push(n);
    }
    let names: Vec<String> = run.ctx.card_dirs.iter().filter(|n| util::real_dir(&src.join(n))).cloned().collect();
    if names.is_empty() { return Ok(()); }
    let conflicts: Vec<&String> = names.iter().filter(|n| fs::symlink_metadata(dst.join(n)).is_ok()).collect();
    if !conflicts.is_empty() {
        if run.tolerant { return Err(format!("task-session directory conflict: {}", dst.join(conflicts[0]).display())); }
        let list: Vec<&str> = conflicts.iter().take(3).map(|n| n.as_str()).collect();
        let r = run.t(format!("任务会话目录同名：{}", list.join("、")), format!("task-session directories with the same names: {}", list.join(", ")));
        run.refusals.push(r);
        return Ok(());
    }
    let s = run.t(format!("{} 个任务会话目录移到 {}（改名，不复制到备份）", names.len(), dst.display()), format!("move {} task-session director(ies) to {} (renamed, not copied to the backup)", names.len(), dst.display()));
    run.act("session_workspaces", s, names.clone());
    let note = run.t("「发回返工」续接合并前的任务会话时，部分 CLI（按工作目录保存会话）会开新会话".into(),
        "sending a pre-merge task session back for rework may start a fresh CLI session (some CLIs key sessions by working directory)".into());
    run.notices.push(note);
    if run.live {
        fs::create_dir_all(&dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
        for n in &names { fs::rename(src.join(n), dst.join(n)).map_err(|e| format!("move {}: {e}", src.join(n).display()))?; }
        // Never remove_dir_all: other data roots may own entries here.
        let _ = fs::remove_dir(&src);
    }
    Ok(())
}

fn step_session_queues(run: &mut Run) -> util::Result<()> {
    let dir = run.path("state/sessions/queues");
    let mut moves = vec![];
    for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((dom, rest)) = name.strip_prefix("todo__").and_then(|r| r.split_once("__")) else { continue };
        if !run.is_from(dom) { continue; }
        moves.push((name.clone(), format!("todo__{}__{rest}", run.ctx.into)));
    }
    if moves.is_empty() { return Ok(()); }
    for (a, b) in &moves {
        if dir.join(b).exists() && !run.tolerant {
            let r = run.t(format!("待办会话队列文件冲突：{b}"), format!("todo session queue file conflict: {b}"));
            run.refusals.push(r);
        }
        run.touch(format!("state/sessions/queues/{a}"));
    }
    let s = run.t(format!("{} 个待办会话队列文件改名到「{}」", moves.len(), run.ctx.into), format!("rename {} todo session queue file(s) to '{}'", moves.len(), run.ctx.into));
    run.act("session_queues", s, moves.iter().map(|(a, b)| format!("{a} → {b}")).collect());
    if !run.live { return Ok(()); }
    for (a, b) in moves {
        if b.ends_with(".lock") { let _ = fs::remove_file(dir.join(&a)); continue; }
        fs::rename(dir.join(&a), dir.join(&b)).map_err(|e| e.to_string())?;
        if b.ends_with(".json") && let Ok(Some(mut v)) = util::read_json_opt(&dir.join(&b)) && run.rewrite_values(&mut v) > 0 { util::write_json(&dir.join(&b), &v)?; }
    }
    Ok(())
}

/// Top-level `state/*.json` stores plus per-record directories: `domain` values rewritten; maps keyed by domain
/// (dream cursors, coalescing state) re-keyed.
fn step_state_records(run: &mut Run) -> util::Result<()> {
    let mut files: Vec<PathBuf> = json_files(&run.path("state"));
    for d in ["state/chat_sessions", "state/chat_queue", "state/chat_pending", "state/memory", "state/evolution"] { files.extend(json_files(&run.path(d))); }
    // Task groups of every store domain (`all/` = cross-workspace; another workspace's group may link a todo of `from`).
    for e in fs::read_dir(run.path("state/task_groups")).into_iter().flatten().flatten() { files.extend(json_files(&e.path())); }
    for e in fs::read_dir(run.path("state/runner_sessions")).into_iter().flatten().flatten() { files.push(e.path().join("meta.json")); }
    let keyed = ["state/memory/dream_cursor.json", "state/notes_export.json"];
    let keyed_ptr = [("state/brain_state.json", "/last_run_by_domain"), ("state/brain_state.json", "/last_event_id_by_domain")];
    let mut changed = vec![];
    for f in files.iter().filter(|f| f.is_file()) {
        let rel = rel_of(run.root, f);
        let Ok(Some(mut v)) = util::read_json_opt(f) else { continue };
        let mut n = run.rewrite_values(&mut v);
        // Per-domain cursors (dreaming, patrol, notes export) are bookkeeping, not use of the workspace.
        if !run.probe {
            if keyed.contains(&rel.as_str()) && let Some(o) = v.as_object_mut() { n += run.rename_keys(o); }
            for (r, ptr) in keyed_ptr { if r == rel && let Some(o) = v.pointer_mut(ptr).and_then(Value::as_object_mut) { n += run.rename_keys(o); } }
        }
        if rel == "state/merge_hints.json" { n += rekey_prefixed(run, &mut v); }
        if n == 0 { continue; }
        run.touch(rel.clone());
        changed.push(rel);
        if run.live { util::write_json(f, &v)?; }
    }
    if !changed.is_empty() {
        let s = run.t(format!("改写 {} 个状态文件中的工作区引用（对话、任务会话、队列、游标…）", changed.len()), format!("rewrite workspace references in {} state file(s) (chats, task sessions, queues, cursors…)", changed.len()));
        run.act("state_records", s, changed);
    }
    Ok(())
}

/// `state/merge_hints.json` keys sessions as `<domain>/<card>`.
fn rekey_prefixed(run: &Run, v: &mut Value) -> usize {
    let mut n = 0;
    match v {
        Value::Object(o) => {
            let keys: Vec<String> = o.keys().filter(|k| k.split_once('/').is_some_and(|(d, _)| run.is_from(d))).cloned().collect();
            for k in keys {
                let val = o.shift_remove(&k).unwrap();
                let nk = format!("{}/{}", run.ctx.into, k.split_once('/').unwrap().1);
                if !o.contains_key(&nk) { o.insert(nk, val); }
                n += 1;
            }
            for (_, x) in o.iter_mut() { n += rekey_prefixed(run, x); }
        }
        Value::Array(a) => for x in a { n += rekey_prefixed(run, x); },
        _ => {}
    }
    n
}

fn step_views(run: &mut Run) -> util::Result<()> {
    let rel = format!("state/views/{}", run.ctx.from);
    if fs::symlink_metadata(run.path(&rel)).is_err() { return Ok(()); }
    let s = run.t(format!("删除临时视图 {rel}"), format!("delete the temporary views {rel}"));
    run.act("views", s, vec![rel.clone()]);
    // Views hold only symlinks into the data root: nothing to back up.
    if run.live { crate::platform::remove_view_dir(&run.path(&rel)).map_err(|e| e.to_string())?; }
    Ok(())
}

fn step_domains(run: &mut Run) -> util::Result<()> {
    run.touch("config/domains.json");
    let s = run.t(format!("从 domains.json 移除「{}」，其写法（{}）成为「{}」的别名", run.ctx.from, run.ctx.aliases.join("、"), run.ctx.into),
        format!("remove '{}' from domains.json; its spellings ({}) become aliases of '{}'", run.ctx.from, run.ctx.aliases.join(", "), run.ctx.into));
    run.act("domains", s, vec!["config/domains.json".into()]);
    if run.ctx.strict {
        let v = run.t(format!("「{}」的名称、别名、群聊关键词与仓库名不再是隔离标识（域隔离拦截不再针对它们）", run.ctx.from_label),
            format!("the names, aliases, chat keywords and repository names of '{}' stop being isolation markers (the domain guard no longer blocks them)", run.ctx.from_label));
        run.visibility.push(v);
    }
    let n = run.t("已打开的 MCP / AI 会话需新开会话才能看到新的空间列表".into(), "open MCP / AI sessions see the new space list only in a new session".into());
    run.notices.push(n);
    // Background processes resolve the registry per run (event router) or once at start (feishu-events): a run already
    // in progress, or a stream process not yet restarted, can still write the old workspace's files.
    let n = run.t("命令行合并前请先退出 Zeno（或停止其后台服务）；控制台合并后请重启后台服务，避免仍按旧空间列表运行的进程再写回旧工作区".into(),
        "quit Zeno (or stop its background services) before a CLI merge; after a console merge restart the background services, so no process still running on the old space list writes the old workspace again".into());
    run.notices.push(n);
    if !run.live { return Ok(()); }
    // Transform the current file (a resumed merge keeps edits made since the plan): drop `from`, add the aliases.
    let mut doc = run.read_json("config/domains.json")?.unwrap_or_else(|| run.ctx.old_domains.clone());
    let Some(list) = doc["domains"].as_array_mut() else { return Err("config/domains.json: `domains` missing".into()) };
    list.retain(|d| d["id"] != json!(run.ctx.from));
    let target = list.iter_mut().find(|d| d["id"] == json!(run.ctx.into)).ok_or_else(|| format!("config/domains.json: '{}' missing", run.ctx.into))?;
    let mut aliases = target["aliases"].as_array().cloned().unwrap_or_default();
    for a in &run.ctx.aliases { if !aliases.iter().any(|x| x.as_str().is_some_and(|x| norm(x) == norm(a))) { aliases.push(json!(a)); } }
    target["aliases"] = Value::Array(aliases);
    Domains::parse(&doc).map_err(|e| format!("config/domains.json: {e}"))?;
    run.write_json("config/domains.json", &doc)?;
    Ok(())
}

fn step_search_index(run: &mut Run) -> util::Result<()> {
    if !run.live { return Ok(()); }
    if let Err(e) = crate::search::sync_index(run.root) {
        let n = run.t(format!("检索索引稍后自动重建（{e}）"), format!("the search index will be rebuilt later ({e})"));
        run.notices.push(n);
    }
    Ok(())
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
