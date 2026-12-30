//! One-way migration to dispatched work (`docs/design/zeno-dispatcher.md` §13.2): cards waiting for an approval, task
//! groups and full-auto mode are gone.
//!
//! 1. Sessions started from a chat that still run get a dispatch record, so their results return to that chat.
//! 2. `config/events.json`: `coding_loop.auto_mode.{max_running, paused}` → `coding_loop.queue`; `auto_mode` and
//!    `auto_session_proposals` are dropped.
//! 3. Cards never started → `expired`; unfinished task groups → `cancelled` (members already running go on).
//! 4. `` `status:awaiting_confirmation` `` leaves the todo files; those todos stay open.
//! 5. The queue and bookkeeping files of the removed features are deleted.
//!
//! Runs at `zeno-server` start (`settings_migration::run`), before anything new can start, and by hand as
//! `zeno-runtime dispatch-migrate [--apply]`. Everything is planned first (an unreadable file stops it before the
//! first write) and every file is copied to one backup directory before any of them changes. Each step then takes the
//! same locks as normal writers, looks at the file again and leaves alone what no longer needs it: a run that was cut
//! off is completed by the next one, and a later run finds nothing.
use crate::{
    base::util::{self, Lock, Result, rx, s},
    data::{card_store, records::card::{ActionProposal, CREATED_BY_DISPATCH, KIND_TASK_SESSION}, todos::{self, Todos}},
    work::dispatch,
};
use serde_json::{Value, json};
use std::{collections::HashSet, fs, path::{Path, PathBuf}};

const EVENTS: &str = "config/events.json";
const AWAITING: &str = r"(?i)[ \t]*`?(?<![A-Za-z0-9_])status\s*[:：]\s*awaiting_confirmation(?![A-Za-z0-9_])`?";

/// What there is to do; paths are relative to the root.
#[derive(Default)]
pub struct Plan {
    /// Running sessions to follow, `(workspace, id)`.
    follow: Vec<(String, String)>,
    expire: Vec<(String, String)>,
    groups: Vec<String>,
    events: bool,
    /// `(workspace, todos marked)`.
    todos: Vec<(String, usize)>,
    remove: Vec<String>,
}

/// A card nobody started. One Zeno is starting itself belongs to its dispatch record (`dispatch::queue::recover`).
fn waiting(p: &ActionProposal) -> bool {
    p.kind == KIND_TASK_SESSION && p.status == "pending_approval" && p.created_by != CREATED_BY_DISPATCH
}
fn unfinished(group: &Value) -> bool { matches!(s(&group["status"]).as_str(), "pending" | "running" | "partial" | "summarizing") }

/// The old settings moved to where they are read now; `None` when there are none.
fn new_events(bytes: &[u8]) -> Result<Option<Value>> {
    if bytes.is_empty() { return Ok(None); }
    let mut doc: Value = serde_json::from_slice(bytes).map_err(|_| format!("{EVENTS} 不是合法 JSON，请先手动修复"))?;
    let Some(top) = doc.as_object_mut() else { return Err(format!("{EVENTS} 不是 JSON 对象，请先手动修复")) };
    let mut changed = top.remove("auto_session_proposals").is_some();
    if let Some(cl) = top.get_mut("coding_loop").and_then(Value::as_object_mut) && let Some(old) = cl.remove("auto_mode") {
        changed = true;
        let queue = cl.entry("queue").or_insert_with(|| json!({}));
        for (key, ok) in [("max_running", old["max_running"].is_u64()), ("paused", old["paused"].is_boolean())] {
            if ok && queue.is_object() && queue[key].is_null() { queue[key] = old[key].clone(); }
        }
    }
    Ok(changed.then_some(doc))
}

/// The file without the token on its task lines, and how many lines had it.
fn without_token(text: &str) -> (String, usize) {
    let mut n = 0;
    let out = text.split_inclusive('\n').map(|line| {
        if !line.to_ascii_lowercase().contains("awaiting") || !rx(todos::TASK).is_match(line).unwrap_or(false) { return line.to_string(); }
        let new = util::replace(AWAITING, line, "");
        n += usize::from(new != line);
        new
    }).collect();
    (out, n)
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    out.sort();
    out
}

pub fn plan(root: &Path) -> Result<Plan> {
    let mut plan = Plan { events: new_events(&util::read(&root.join(EVENTS))?)?.is_some(), ..Plan::default() };
    let rel = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned();
    let store = Todos::new(root);
    let mut started: Vec<(ActionProposal, (String, String))> = vec![];
    for d in store.registry()?.domains {
        for p in card_store::read_domain_proposals(root, &d.id) {
            if waiting(&p) { plan.expire.push((d.id.clone(), p.id.clone())); }
            else if let Some(batch) = dispatch::unreported(root, &p) { started.push((p, batch)); }
        }
        let (_, n) = without_token(&String::from_utf8_lossy(&util::read(&store.path(&d.id))?));
        if n > 0 { plan.todos.push((d.id.clone(), n)); }
        plan.remove.extend(["auto_seen.idx", "auto_guard.idx"].map(|f| format!("state/proposals/{}/{f}", d.id)));
    }
    // What ended already is only worth telling together with the rest of its batch.
    let live: HashSet<(String, String)> = started.iter().filter(|(p, _)| dispatch::queue::is_running(p)).map(|(_, b)| b.clone()).collect();
    plan.follow = started.into_iter().filter(|(_, b)| live.contains(b)).map(|(p, _)| (p.domain, p.id)).collect();
    for dir in files(&root.join("state/task_groups")) {
        plan.groups.extend(files(&dir).iter().filter(|p| p.extension().is_some_and(|e| e == "json") && unfinished(&util::read_json(p))).map(|p| rel(p)));
    }
    plan.remove.extend(["state/auto_queue.json", "state/auto_refresh.json"].map(String::from));
    plan.remove.retain(|f| root.join(f).is_file());
    Ok(plan)
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        !self.events && [self.follow.len(), self.expire.len(), self.groups.len(), self.todos.len(), self.remove.len()] == [0; 5]
    }

    /// Counts and workspace ids only, never a title or a text.
    fn summary(&self) -> Vec<String> {
        let mut out = vec![];
        let mut line = |n: usize, text: &str| if n > 0 { out.push(text.replace("{n}", &n.to_string())); };
        line(self.follow.len(), "{n} 个从对话启动、还没汇报的任务会话改由派活记录跟踪，结果回到原对话");
        line(usize::from(self.events), "config/events.json：max_running / paused 移到 coding_loop.queue，删除 auto_mode 与 auto_session_proposals");
        line(self.expire.len(), "{n} 张未启动的任务卡片标为已过期");
        line(self.groups.len(), "{n} 个未结束的任务组标为已取消（已启动的成员照常跑完）");
        for (d, n) in &self.todos { line(*n, &format!("todos/{d}.md：{{n}} 条待办去掉“等待确认”标记，保持未完成")); }
        line(self.remove.len(), "删除 {n} 个旧的排队与去重文件");
        out
    }

    /// Copies every file about to change to `state/backups/dispatch-<stamp>/`, under its own relative path.
    fn back_up(&self, root: &Path) -> Result<PathBuf> {
        let base = root.join("state/backups").join(format!("dispatch-{}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        let dir = std::iter::once(base.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", base.display())))).find(|p| !p.exists()).unwrap();
        let cards = self.expire.iter().chain(&self.follow).map(|(d, id)| format!("state/proposals/{d}/{id}.json"));
        let store = Todos::new(root);
        let todos = self.todos.iter().filter_map(|(d, _)| store.path(d).strip_prefix(root).ok().map(|p| p.to_string_lossy().into_owned()));
        for f in cards.chain(todos).chain(self.groups.iter().cloned()).chain(self.remove.iter().cloned()).chain(self.events.then(|| EVENTS.to_string())) {
            util::atomic_write(&dir.join(&f), &util::read(&root.join(&f))?)?;
        }
        Ok(dir)
    }

    fn apply(&self, root: &Path) -> Result<()> {
        for (d, id) in &self.follow {
            if let Some(p) = card_store::read_proposal(root, d, id)? { dispatch::adopt(root, &p); }
        }
        if self.events {
            let _lock = Lock::acquire(root, "events-config.lock")?;
            if let Some(doc) = new_events(&util::read(&root.join(EVENTS))?)? { util::write_json(&root.join(EVENTS), &doc)?; }
        }
        for (d, id) in &self.expire {
            let mut hit = false;
            card_store::update_proposal(root, d, id, |p| {
                hit = waiting(p);
                if hit { p.status = "expired".into(); }
                hit
            });
            // A phone still shows the notice that asked for the approval.
            if hit { crate::data::attention::emit(root, crate::data::attention::Event::resolved("session_proposal", d, id)); }
        }
        for f in &self.groups {
            let path = root.join(f);
            let mut group = util::read_json(&path);
            if unfinished(&group) { group["status"] = json!("cancelled"); util::write_json(&path, &group)?; }
        }
        for (d, _) in &self.todos {
            Todos::new(root).rewrite_locked(d, |now| {
                let (text, n) = without_token(std::str::from_utf8(now).map_err(|_| format!("todos/{d}.md 不是 UTF-8 文本"))?);
                Ok((n > 0).then_some(text))
            })?;
        }
        for f in &self.remove {
            if let Err(e) = fs::remove_file(root.join(f)) && e.kind() != std::io::ErrorKind::NotFound { return Err(format!("remove {f}: {e}")); }
        }
        Ok(())
    }
}

/// Server start: plans, backs up and applies; the log lines, none when there was nothing to do.
pub fn migrate(root: &Path) -> Result<Vec<String>> {
    let plan = plan(root)?;
    if plan.is_empty() { return Ok(vec![]); }
    let dir = plan.back_up(root)?;
    plan.apply(root)?;
    let mut out = plan.summary();
    out.push(format!("  原文件已备份到 {}", dir.display()));
    Ok(out)
}

/// `zeno-runtime dispatch-migrate`: prints the plan (dry-run by default); writes only when `apply`.
pub fn run(root: &Path, apply: bool) -> Result<String> {
    let mut lines = if apply { migrate(root)? } else { plan(root)?.summary() };
    if lines.is_empty() { lines.push("派活：无需迁移".into()); } else if !apply { lines.push("（预演：未写入任何文件；确认后加 --apply 执行）".into()); }
    Ok(lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests;
