//! One-way pinning of todo ids changed by `#tag` parsing. A todo without an explicit `id:` or a source id hashes its
//! body; since `#tag` labels exist the tags are left out of that hash, while before they were part of it, so a todo
//! with tag-like text (`#fff`, `讨论 #周会`) got a new id on upgrade and its state (sessions, cards, task groups,
//! artifacts, `auto_seen` tombstones…) still names the old one. This module is the only code that knows the old hash.
//!
//! A line is pinned (`` `id:<old>` `` appended, the format of every explicit id) when its old id differs from its
//! current id, something under `state/` names the old id, and nothing names the current one — a todo tagged after
//! the upgrade already has state under its current id and is left alone. A current id that is another line's old id
//! belongs to that line, so it does not count as in use. Pins that would not parse back to the old id (another line
//! already holds it) are dropped and reported. Runs at `zeno-server` start (`settings_migration::run`) and by hand as
//! `zeno-runtime todo-ids-pin [--apply]`; idempotent (a pinned line keeps its id under both hashes).
use crate::{base::util::{self, Result, first, sha}, data::{session_store, todos::{self, Todo, Todos, TASK}}};
use chrono::Local;
use std::{collections::{BTreeMap, HashMap, HashSet}, fs, path::{Path, PathBuf}};

/// Top-level `state/` entries never scanned for references: copies, lock files, the derived search index, and the
/// conversation database, whose rows are read instead ([`referenced`]).
const SKIP_DIRS: [&str; 6] = ["backups", "locks", "search.db", "zeno.db", "zeno.db-wal", "zeno.db-shm"];
/// `state/` directories of user files (attachments): only their paths are scanned, not their bytes.
const NAMES_ONLY: [&str; 2] = ["attachments", "chat_attachments"];

/// The id hash of a task line before `#tag` labels (tags included in the normalized body).
fn old_ids(domain: &str, lines: &[String], items: &[Todo]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    items.iter().map(|t| {
        let line = &lines[t.line - 1];
        let body = first(TASK, line).map_or("", |m| &line[m.end..]);
        let base = match (t.source_ids.first().and_then(|s| s.strip_prefix("id:")), t.source_ids.iter().find(|s| !s.starts_with("id:"))) {
            (Some(explicit), _) => explicit.to_string(),
            (None, Some(src)) => sha(format!("{domain}|{src}"), 10),
            (None, None) => sha(format!("{domain}|{}", todos::normalize_core(body)), 10),
        };
        let n = seen.entry(base.clone()).or_insert(0);
        *n += 1;
        if *n > 1 { format!("{base}-{n}") } else { base }
    }).collect()
}

/// A todo file whose old and current ids differ somewhere.
struct File { domain: String, before: Vec<u8>, lines: Vec<String>, items: Vec<Todo>, old: Vec<String>, cands: Vec<usize> }

fn load(root: &Path) -> Result<Vec<File>> {
    let store = Todos::new(root);
    let now = Local::now().fixed_offset();
    let mut out = vec![];
    for d in store.registry()?.domains {
        let path = store.path(&d.id);
        if !path.is_file() { continue; }
        let before = util::read(&path)?;
        let lines = util::lines(&String::from_utf8_lossy(&before));
        let items = todos::parse(&d.id, &lines, now);
        let old = old_ids(&d.id, &lines, &items);
        let cands: Vec<usize> = (0..items.len()).filter(|&i| old[i] != items[i].id).collect();
        if !cands.is_empty() { out.push(File { domain: d.id, before, lines, items, old, cands }); }
    }
    Ok(out)
}

/// Adds every id of `ids` named in `text` (as a whole token: `<id>` or `<id>-<n>`, between non-alphanumerics).
fn scan(text: &[u8], ids: &HashSet<String>, found: &mut HashSet<String>) {
    let (n, mut i) = (text.len(), 0);
    while i < n {
        if !text[i].is_ascii_alphanumeric() { i += 1; continue; }
        let start = i;
        while i < n && text[i].is_ascii_alphanumeric() { i += 1; }
        if i - start != 10 { continue; }
        let mut end = i;
        if i + 1 < n && text[i] == b'-' && text[i + 1].is_ascii_digit() {
            let mut j = i + 1;
            while j < n && text[j].is_ascii_digit() { j += 1; }
            if j == n || !text[j].is_ascii_alphanumeric() { end = j; i = j; }
        }
        if let Ok(tok) = std::str::from_utf8(&text[start..end]) && ids.contains(tok) { found.insert(tok.to_string()); }
    }
}

fn walk(dir: &Path, rel: &str, names_only: bool, ids: &HashSet<String>, found: &mut HashSet<String>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(kind) = e.file_type() else { continue };
        let top = rel.is_empty();
        if top && SKIP_DIRS.contains(&name.as_str()) { continue; }
        if name.ends_with(".lock") || name.ends_with(".log") { continue; }
        let path = if top { name.clone() } else { format!("{rel}/{name}") };
        scan(path.as_bytes(), ids, found);
        if kind.is_dir() {
            walk(&e.path(), &path, names_only || (top && NAMES_ONLY.contains(&name.as_str())), ids, found);
        } else if kind.is_file() && !names_only && let Ok(bytes) = fs::read(e.path()) {
            scan(&bytes, ids, found);
        }
    }
}

/// The ids of `ids` that something under `state/` names (file names or contents) or a stored conversation does.
/// Conversations that cannot be read are an error: ids must not be judged unused without them.
fn referenced(root: &Path, ids: &HashSet<String>) -> Result<HashSet<String>> {
    let mut found = HashSet::new();
    if ids.is_empty() { return Ok(found); }
    session_store::read(root, |c| session_store::raw::each_text(c, |text| scan(text.as_bytes(), ids, &mut found)))?;
    walk(&root.join("state"), "", false, ids, &mut found);
    Ok(found)
}

fn explicit(t: &Todo) -> bool { t.source_ids.first().is_some_and(|s| s.starts_with("id:")) }

fn patched(lines: &[String], items: &[Todo], pins: &BTreeMap<usize, String>) -> Vec<String> {
    let mut out = lines.to_vec();
    for (&i, id) in pins {
        let at = items[i].line - 1;
        let body_at = first(TASK, &out[at]).map_or(out[at].len(), |m| m.end);
        out[at] = todos::stamp_task(&out[at], body_at, id, None);
    }
    out
}

/// What pinning does to one todo file: the lines to pin (line, current id, pinned id) and the new text.
struct FilePlan { domain: String, before: Vec<u8>, text: String, pins: Vec<(usize, String, String)>, unresolved: usize, stats: Stats }

/// Why changed ids were left alone (dry-run report).
#[derive(Default, Clone, Copy)]
struct Stats { changed: usize, unreferenced: usize, in_use: usize, owned: usize }

/// The pins of every todo file, how many referenced old ids could not be restored, and the skip counts.
pub struct Plan { files: Vec<FilePlan>, unresolved: Vec<(String, usize)>, stats: Stats }

fn plan_for(f: File, refs: &HashSet<String>) -> Option<FilePlan> {
    let owner: HashMap<&str, usize> = f.old.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
    let in_use = |i: usize| refs.contains(&f.items[i].id) && owner.get(f.items[i].id.as_str()).is_none_or(|&j| j == i);
    // An old id another line already holds explicitly (a title re-added after an earlier pin) was never this line's.
    let owned = |i: usize| f.items.iter().enumerate().any(|(j, t)| j != i && explicit(t) && t.id == f.old[i]);
    let mut stats = Stats { changed: f.cands.len(), ..Stats::default() };
    let mut pins: BTreeMap<usize, String> = BTreeMap::new();
    for &i in &f.cands {
        if !refs.contains(&f.old[i]) { stats.unreferenced += 1; } else if in_use(i) { stats.in_use += 1; } else if owned(i) { stats.owned += 1; } else { pins.insert(i, f.old[i].clone()); }
    }
    let wanted: HashSet<usize> = pins.keys().copied().collect();
    let now = Local::now().fixed_offset();
    let lines = loop {
        let lines = patched(&f.lines, &f.items, &pins);
        let after = todos::parse(&f.domain, &lines, now);
        // Pinning only appends a token, so the task list keeps its order; anything else aborts the file.
        if after.len() != f.items.len() { pins.clear(); break f.lines.clone(); }
        let n = pins.len();
        pins.retain(|&i, id| after[i].id == *id);
        if pins.len() < n { continue; }
        // A pin may move an unpinned line of the same hash: fine unless that line's current id is in use. Then a line
        // without an explicit id is pinned to its current id; an explicit one loses to the pins that took its id.
        let Some(j) = (0..after.len()).find(|&j| !pins.contains_key(&j) && after[j].id != f.items[j].id && (explicit(&f.items[j]) || refs.contains(&f.items[j].id))) else { break lines };
        if !explicit(&f.items[j]) { pins.insert(j, f.items[j].id.clone()); continue; }
        let n = pins.len();
        pins.retain(|&i, _| after[i].id != f.items[j].id);
        if pins.len() == n { pins.clear(); }
    };
    let unresolved = wanted.iter().filter(|i| !pins.contains_key(i)).count();
    if pins.is_empty() && unresolved == 0 { return Some(FilePlan { domain: f.domain, before: f.before, text: String::new(), pins: vec![], unresolved, stats }); }
    Some(FilePlan {
        text: format!("{}\n", lines.join("\n")),
        pins: pins.iter().map(|(&i, id)| (f.items[i].line, f.items[i].id.clone(), id.clone())).collect(),
        domain: f.domain, before: f.before, unresolved, stats,
    })
}

/// Plans the pins of every workspace's todo file (reads only; `state/` is scanned only when some id changed). Besides
/// the old and current ids of changed lines, the scan looks for the current id of every line without an explicit id
/// in those files: a pin can move such a line.
pub fn plan(root: &Path) -> Result<Plan> {
    let files = load(root)?;
    let ids: HashSet<String> = files.iter().flat_map(|f| {
        f.cands.iter().map(|&i| f.old[i].clone()).chain(f.items.iter().filter(|t| !explicit(t)).map(|t| t.id.clone()))
    }).collect();
    let refs = referenced(root, &ids)?;
    let plans: Vec<FilePlan> = files.into_iter().filter_map(|f| plan_for(f, &refs)).collect();
    let unresolved = plans.iter().filter(|p| p.unresolved > 0).map(|p| (p.domain.clone(), p.unresolved)).collect();
    let stats = plans.iter().fold(Stats::default(), |a, p| Stats {
        changed: a.changed + p.stats.changed, unreferenced: a.unreferenced + p.stats.unreferenced, in_use: a.in_use + p.stats.in_use, owned: a.owned + p.stats.owned,
    });
    Ok(Plan { files: plans.into_iter().filter(|p| !p.pins.is_empty()).collect(), unresolved, stats })
}

impl Plan {
    pub fn is_empty(&self) -> bool { self.files.is_empty() && self.unresolved.is_empty() }
    /// Todo lines whose id the `#tag` hash changed (pinned or not).
    pub fn changed(&self) -> usize { self.stats.changed }
    pub fn pinned(&self) -> usize { self.files.iter().map(|f| f.pins.len()).sum() }

    /// Counts per file (never todo text).
    fn summary(&self, detail: bool) -> Vec<String> {
        let mut out = vec![];
        for f in &self.files {
            out.push(format!("todos/{}.md: {} 条待办固定旧 id", f.domain, f.pins.len()));
            if detail { for (line, new, old) in &f.pins { out.push(format!("  第 {line} 行：{new} → id:{old}")); } }
        }
        for (dom, n) in &self.unresolved {
            out.push(format!("todos/{dom}.md: {n} 条待办的旧 id 已被另一行占用，无法固定（需手动处理）"));
        }
        let s = self.stats;
        if detail && s.changed > 0 {
            out.push(format!("id 因标签改变的待办 {} 条：旧 id 无引用 {} 条，新 id 已在用 {} 条，旧 id 已被另一行显式占用 {} 条（均保持不变）", s.changed, s.unreferenced, s.in_use, s.owned));
        }
        out
    }

    /// Backs each changed todo file up to `state/backups/todo-ids-pin-<stamp>/<domain>.md`, then writes it under its
    /// lock. Fails without writing a file that changed since planning.
    fn write(&self, root: &Path) -> Result<Option<PathBuf>> {
        if self.files.is_empty() { return Ok(None); }
        let base = root.join("state/backups").join(format!("todo-ids-pin-{}", Local::now().format("%Y%m%d-%H%M%S")));
        let dir = std::iter::once(base.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", base.display())))).find(|p| !p.exists()).unwrap();
        let store = Todos::new(root);
        for f in &self.files {
            store.rewrite_locked(&f.domain, |now| {
                if now != f.before { return Err(format!("todos/{}.md changed while migrating; nothing was written to it, try again", f.domain)); }
                util::atomic_write(&dir.join(format!("{}.md", f.domain)), &f.before)?;
                Ok(Some(f.text.clone()))
            })?;
        }
        Ok(Some(dir))
    }
}

/// Server start: applies the pins; log lines (counts only), empty when nothing to do.
/// Marker written after the start-up pass succeeds. Todos created after the upgrade cannot have state under a
/// pre-`#tag` id, so one pass is enough: without the marker every start would rescan `state/` for as long as any
/// tagged todo lacks an explicit id. The manual command ignores it.
const DONE_MARKER: &str = "state/migrations/todo-ids-pin.done";

pub fn migrate(root: &Path) -> Result<Vec<String>> {
    let marker = root.join(DONE_MARKER);
    if marker.is_file() { return Ok(vec![]); }
    let plan = plan(root)?;
    let mut out = if plan.is_empty() { vec![] } else { plan.summary(false) };
    if !plan.is_empty() && let Some(dir) = plan.write(root)? { out.push(format!("  原文件已备份到 {}", dir.display())); }
    util::atomic_write(&marker, util::iso_now().as_bytes())?;
    Ok(out)
}

/// `zeno-runtime todo-ids-pin`: prints the plan (dry-run by default); writes only when `apply`.
pub fn run(root: &Path, apply: bool) -> Result<String> {
    let plan = plan(root)?;
    let mut out = if plan.is_empty() { "待办 id：无需固定\n".to_string() } else { String::new() };
    for line in plan.summary(true) { out.push_str(&line); out.push('\n'); }
    if apply {
        if let Some(dir) = plan.write(root)? { out.push_str(&format!("已写入；原文件备份于 {}\n", dir.display())); }
    } else if plan.pinned() > 0 {
        out.push_str("（预演：未写入任何文件；确认后加 --apply 执行）\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::testkit::root_with_domains;
    use serde_json::json;

    fn setup(md: &str) -> tempfile::TempDir {
        let dir = root_with_domains(json!([{"id": "home", "label": "Home", "is_default": true}]));
        util::atomic_write(&dir.path().join("todos/home.md"), md.as_bytes()).unwrap();
        dir
    }
    fn old(norm: &str) -> String { sha(format!("home|{norm}"), 10) }
    fn reference(root: &Path, rel: &str, body: &str) { util::atomic_write(&root.join("state").join(rel), body.as_bytes()).unwrap(); }
    fn ids(root: &Path) -> Vec<String> { Todos::new(root).list("home", true).unwrap().into_iter().map(|t| t.id).collect() }
    fn backups(root: &Path) -> usize {
        fs::read_dir(root.join("state/backups")).map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("todo-ids-pin-")).count()).unwrap_or(0)
    }
    const HEAD: &str = "# Home\n\n## 🔴 待确认\n";

    #[test]
    fn pins_the_pre_tag_id_of_a_referenced_todo_once() {
        let md = format!("{HEAD}- [ ] `[P1]` **改主题色** #fff\n- [ ] 讨论 #周会 安排\n- [ ] 没有引用 #tag\n- [ ] 普通待办\n");
        let dir = setup(&md);
        let r = dir.path();
        let (a, b) = (old("改主题色 #fff"), old("讨论 #周会 安排"));
        reference(r, &format!("sessions/todos/home/{a}.json"), "{}");
        reference(r, "proposals/home/auto_seen.idx", &format!("{{\"todo_ids\":[\"{b}\"],\"source_ids\":[]}}"));
        let before = ids(r);
        assert!(!before.contains(&a) && !before.contains(&b), "upgrade changed both ids");

        let dry = run(r, false).unwrap();
        assert!(dry.contains("2 条") && !dry.contains("改主题色") && !dry.contains("周会"), "{dry}");
        assert_eq!(fs::read_to_string(r.join("todos/home.md")).unwrap(), md, "dry run writes nothing");

        let log = migrate(r).unwrap();
        assert!(log[0].contains("2 条") && log.iter().all(|l| !l.contains("改主题色")), "{log:?}");
        let after = ids(r);
        assert_eq!((&after[0], &after[1]), (&a, &b));
        assert_eq!((&after[2], &after[3]), (&before[2], &before[3]), "unreferenced / untagged todos keep their id");
        let text = fs::read_to_string(r.join("todos/home.md")).unwrap();
        assert!(text.contains(&format!("**改主题色** #fff `id:{a}`")) && text.contains(&format!("讨论 #周会 安排 `id:{b}`")), "{text}");
        assert_eq!(Todos::new(r).list("home", true).unwrap()[0].tags, ["fff"]);
        assert_eq!(backups(r), 1);

        assert!(migrate(r).unwrap().is_empty() && run(r, true).unwrap().contains("无需固定"), "idempotent");
        assert_eq!(backups(r), 1);
    }

    #[test]
    fn leaves_todos_whose_new_id_is_already_in_use() {
        let dir = setup(&format!("{HEAD}- [ ] 买菜 #家庭\n"));
        let r = dir.path();
        let new = ids(r)[0].clone();
        reference(r, "proposals/home/c1.json", &format!("{{\"todo_id\":\"{}\"}}", old("买菜 #家庭")));
        reference(r, "task_groups/home/g1.json", &format!("{{\"todo_id\":\"{new}\"}}"));
        assert!(migrate(r).unwrap().is_empty());
        assert_eq!(ids(r), [new]);
    }

    #[test]
    fn ignores_backups_logs_and_attachment_bytes() {
        let dir = setup(&format!("{HEAD}- [ ] 买菜 #家庭\n"));
        let r = dir.path();
        let o = old("买菜 #家庭");
        reference(r, "backups/x.json", &o);
        reference(r, "events.log", &o);
        reference(r, "attachments/house/a/file.txt", &o);
        assert!(migrate(r).unwrap().is_empty());
        reference(r, &format!("attachments/home/{o}/file.txt"), "x");
        assert_eq!(plan(r).unwrap().pinned(), 1, "an attachment folder named after the id is a reference");
    }

    #[test]
    fn a_todo_named_only_in_a_conversation_is_pinned() {
        let dir = setup(&format!("{HEAD}- [ ] 买菜 #家庭\n- [ ] 讨论 #周会 安排\n- [ ] 没有引用 #tag\n"));
        let r = dir.path();
        let (a, b) = (old("买菜 #家庭"), old("讨论 #周会 安排"));
        session_store::seed_chat(r, json!({"id": "s_0001", "messages": [{"role": "assistant", "content": format!("见待办 {a}。")}]}));
        session_store::seed_runner(r, "rs-agy-1", json!({"state": "completed"}), vec![], vec![json!({"kind": "tool_start", "arguments": {"todo_id": b}})]);
        assert_eq!(plan(r).unwrap().pinned(), 2);
        // Unreadable conversations are not "no reference".
        let db = session_store::db_path(r);
        for f in ["", "-wal", "-shm"] { let _ = fs::remove_file(format!("{}{f}", db.display())); }
        fs::write(&db, "not a database".repeat(400)).unwrap();
        assert!(migrate(r).is_err());
        assert!(!r.join(DONE_MARKER).exists());
    }

    #[test]
    fn collision_pins_both_lines_back_to_their_own_ids() {
        // Before tags: distinct ids H' (tagged) and H; now both hash H and the tagged line (first) took B's id H.
        let dir = setup(&format!("{HEAD}- [ ] 买菜 #x\n- [ ] 买菜\n"));
        let r = dir.path();
        let (ha, hb) = (old("买菜 #x"), old("买菜"));
        assert_eq!(ids(r), [hb.clone(), format!("{hb}-2")]);
        reference(r, &format!("artifacts/home/{ha}.json"), "{}");
        reference(r, &format!("sessions/todos/home/{hb}.json"), "{}");
        migrate(r).unwrap();
        assert_eq!(ids(r), [ha, hb]);
    }

    #[test]
    fn a_twin_holding_the_old_id_is_reported_not_unwound() {
        // `买菜 #x` without state above `买菜` with state under H (added after the upgrade, or both from before): the
        // tagged line now hashes to H first, so `买菜` cannot get H back without taking it from a line that has it.
        let dir = setup(&format!("{HEAD}- [ ] 买菜 #x\n- [ ] 买菜\n"));
        let r = dir.path();
        let hb = old("买菜");
        reference(r, &format!("sessions/todos/home/{hb}.json"), "{}");
        let before = fs::read_to_string(r.join("todos/home.md")).unwrap();
        let log = migrate(r).unwrap();
        assert!(log.len() == 1 && log[0].contains("无法固定"), "{log:?}");
        assert_eq!(fs::read_to_string(r.join("todos/home.md")).unwrap(), before);
        assert_eq!(backups(r), 0);
    }

    #[test]
    fn a_re_added_title_never_takes_a_pinned_lines_id() {
        // The same title added again (above) after an earlier run pinned the original: its old hash is the pinned id.
        let o = old("讨论 #周会 安排");
        let dir = setup(&format!("{HEAD}- [ ] 讨论 #周会 安排\n- [ ] 讨论 #周会 安排 `id:{o}`\n"));
        let r = dir.path();
        reference(r, &format!("sessions/todos/home/{o}.json"), "{}");
        let before = ids(r);
        let log = migrate(r).unwrap();
        assert!(log.iter().all(|l| !l.contains("固定旧 id")), "{log:?}");
        assert_eq!(ids(r), before);
        assert_eq!(before[1], o);
    }

    #[test]
    fn a_shifted_twin_with_state_keeps_its_current_id() {
        // `买菜 #x` (state under its old id) above `买菜` (state already under its current `H-2`): pinning the first
        // would move the second to H, so the second is pinned to `H-2`.
        let dir = setup(&format!("{HEAD}- [ ] 买菜 #x\n- [ ] 买菜\n"));
        let r = dir.path();
        let (ha, hb) = (old("买菜 #x"), old("买菜"));
        reference(r, &format!("artifacts/home/{ha}.json"), "{}");
        reference(r, &format!("sessions/todos/home/{hb}-2.json"), "{}");
        migrate(r).unwrap();
        assert_eq!(ids(r), [ha, format!("{hb}-2")]);
        assert!(migrate(r).unwrap().is_empty());
    }

    #[test]
    fn scan_matches_whole_ids_and_suffixes() {
        let ids: HashSet<String> = ["0123456789", "abcdefabcd-2", "abcdefabcd"].map(String::from).into();
        let mut found = HashSet::new();
        scan(b"x/abcdefabcd-2.json \"10123456789\" personal-0123456789x", &ids, &mut found);
        assert_eq!(found, HashSet::from(["abcdefabcd-2".to_string()]));
        scan(b"[\"0123456789\"] abcdefabcd-review", &ids, &mut found);
        assert_eq!(found.len(), 3);
    }
}
