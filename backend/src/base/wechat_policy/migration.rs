//! One-time move of the WeChat privacy policy into `config/wechat_policy.json`, when Zeno lost its built-in WeChat
//! reader. Before that the policy shared a file with the reader's settings: `config/wxvault3.json`, or whatever
//! `wechat.wxvault3.config_file` of sources.json named. This is the only code that knows those names.
//!
//! Runs automatically at `zeno-server` start (`settings_migration::run`), at the start of a `zeno-sync` that comes
//! first, and by hand as `zeno-runtime migrate-wechat-policy [--apply]`.
//!
//! The policy holds the owner's blocklist, so it is never replaced by defaults:
//! - `wechat.wxvault3` in sources.json says that the old file is still the one in effect. It is dropped in one atomic
//!   write, after the new file is on disk; the old file is deleted last. A run that was cut short is simply repeated.
//! - Until then every reader refuses to work ([`ready`]) instead of reading a file that is not there.
//! - An old file that cannot be read stops the migration before anything is written.
use super::{POLICY_KEYS, REDACTION_MODES, path as new_path, policy_defaults, stricter_mode};
use crate::base::{i18n, util::{self, Lock, Result, s}};
use serde_json::{Map, Value, json};
use std::{fs, path::{Path, PathBuf}};

const SOURCES: &str = "config/sources.json";
/// Section of the removed reader in sources.json `wechat`; settings saves refuse it.
pub(crate) const OLD_SECTION: &str = "wxvault3";
const OLD_FILE: &str = "config/wxvault3.json";
const OLD_SEEN: &str = "wechat:vault";
const OLD_CURSORS: &str = "wechat_vault";
/// How long the server start waits for a running `zeno-sync`; that sync, or the next one, migrates otherwise.
const SYNC_LOCK_WAIT: f64 = if cfg!(test) { 0.2 } else { 5.0 };

/// Whether something is at `p`, readable or not (a dangling link counts).
fn present(p: &Path) -> bool { !matches!(fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound) }

/// `Ok` when `config/wechat_policy.json` is the policy in effect (or there never was one: the defaults apply).
/// `sources` is the parsed sources.json, null without the file. The new file counts only when sources.json no longer
/// points to the old one.
pub(crate) fn ready(root: &Path, sources: std::result::Result<&Value, String>) -> Result<()> {
    let (new, old) = (present(&new_path(root)), present(&root.join(OLD_FILE)));
    let finished = match sources {
        Ok(doc) => doc["wechat"].get(OLD_SECTION).is_none() && (new || !old),
        // Unreadable: it may name another policy file, unless the new one is all there is.
        Err(e) => if new && !old { true } else { return Err(e) },
    };
    if finished { return Ok(()); }
    let why = plan(root).err().map(|e| format!(" ({e})")).unwrap_or_default();
    Err(i18n::t(root, "policy.not_migrated", &[("why", &why)]))
}
/// [`ready`] for the sources.json on disk.
pub(crate) fn check(root: &Path) -> Result<()> {
    let doc = util::read_json_opt(&root.join(SOURCES)).map(Option::unwrap_or_default);
    ready(root, doc.as_ref().map_err(Clone::clone))
}

struct Plan {
    /// Backup name → original bytes.
    backups: Vec<(&'static str, Vec<u8>)>,
    policy: Option<Vec<u8>>,
    sources: Option<Vec<u8>>,
    remove: Vec<PathBuf>,
    /// Existing file whose permissions the new policy file takes over.
    mode_of: Option<PathBuf>,
    needs_plugin: bool,
    lines: Vec<String>,
}

fn dump(v: &Value) -> Vec<u8> { let mut b = serde_json::to_vec_pretty(v).unwrap(); b.push(b'\n'); b }
/// Missing → `None`; unreadable, malformed or not an object → an error (never the defaults).
fn load(path: &Path) -> Result<Option<Map<String, Value>>> {
    match util::read_json_opt(path)? {
        Some(Value::Object(o)) => Ok(Some(o)),
        Some(_) => Err(format!("{}: 顶层必须是 JSON 对象", path.display())),
        None if present(path) => Err(format!("{}: 无法读取", path.display())),
        None => Ok(None),
    }
}
/// The policy keys as they are written, defaults not filled in.
fn policy_only(doc: &Map<String, Value>) -> Map<String, Value> {
    doc.iter().filter(|(k, _)| k.as_str() == "_comment" || POLICY_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}
fn same_file(a: &Path, b: &Path) -> bool { a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b) }
fn in_config(root: &Path, file: &Path) -> bool {
    matches!((file.parent().map(fs::canonicalize), fs::canonicalize(root.join("config"))), (Some(Ok(dir)), Ok(config)) if dir.starts_with(&config))
}

/// `Ok(None)` = nothing to do. Reads only. Callers that write hold `config.lock` and `sync.lock`.
fn plan(root: &Path) -> Result<Option<Plan>> {
    let (new, default) = (new_path(root), root.join(OLD_FILE));
    let raw_sources = util::read(&root.join(SOURCES))?;
    let mut sources = load(&root.join(SOURCES))?.map_or(Value::Null, Value::Object);
    let section = sources.get_mut("wechat").and_then(Value::as_object_mut).and_then(|w| w.shift_remove(OLD_SECTION));
    if section.is_none() && !present(&default) { return Ok(None); }
    let mut out = Plan { backups: vec![], policy: None, sources: None, remove: vec![], mode_of: None, needs_plugin: false, lines: vec![] };

    let old = section.as_ref().and_then(|v| v["config_file"].as_str()).map(str::trim).filter(|p| !p.is_empty()).map_or_else(|| default.clone(), |raw| {
        let p = util::expand(raw);
        (if p.is_absolute() { p } else { root.join(p) }).components().collect()
    });
    let current = load(&new)?;
    // Without the section an earlier run got past its last decision (or there never was a section): a new file is complete.
    let old_doc = if section.is_none() && current.is_some() { None } else { load(&old)? };
    if old_doc.is_none() && current.is_none() && old != default {
        return Err(format!("wechat.{OLD_SECTION}.config_file 指向的隐私规则文件不存在：{}。请放回该文件；如果确实不需要它，请从 {SOURCES} 删除 config_file", old.display()));
    }
    let mut policy = policy_only(old_doc.as_ref().or(current.as_ref()).unwrap_or(&Map::new()));
    // Much older files could override the redaction here; the stricter mode wins.
    let mode = section.as_ref().map(|v| s(&v["redaction_mode"]).trim().to_lowercase()).unwrap_or_default();
    if REDACTION_MODES.contains(&mode.as_str()) {
        let saved = policy.get("redaction_mode").map(s).unwrap_or_default().trim().to_lowercase();
        let saved = if REDACTION_MODES.contains(&saved.as_str()) { saved } else { s(&policy_defaults()["redaction_mode"]) };
        if mode != saved && stricter_mode(&mode, &saved) == mode { policy.insert("redaction_mode".into(), json!(mode)); }
    }

    if old_doc.is_some() || (!policy.is_empty() && section.is_some()) {
        if current.as_ref() != Some(&policy) {
            if current.is_some() { out.backups.push(("wechat_policy.json", util::read(&new)?)); }
            out.policy = Some(dump(&Value::Object(policy)));
        }
        if old_doc.is_some() {
            out.lines.push(format!("微信隐私规则已移到 config/wechat_policy.json（原文件 {}）", old.display()));
            if !same_file(&old, &new) { out.backups.push(("old-policy.json", util::read(&old)?)); out.mode_of = Some(old.clone()); }
        }
    }
    if let Some(section) = &section {
        out.lines.push(format!("{SOURCES}: 已移除 wechat.{OLD_SECTION}（内置的微信读取功能已不存在）"));
        out.backups.push(("sources.json", raw_sources));
        out.sources = Some(dump(&sources));
        let wechat = &sources["wechat"];
        out.needs_plugin = section["enabled"] == true && wechat["enabled"] == true && wechat["plugin"]["enabled"] != true;
        if out.needs_plugin { out.lines.push(i18n::t(root, "policy.reader_removed", &[])); }
    }
    // A policy file outside config/ is the owner's own: copied, never deleted.
    if old_doc.is_some() && !same_file(&old, &new) {
        if in_config(root, &old) { out.remove.push(old.clone()); } else { out.lines.push(format!("  {} 不在 config/ 里，保留原处，但不再使用", old.display())); }
    }
    // A default file that was not the policy in effect: left behind by a run cut short, or unused beside `config_file`.
    if present(&default) && !out.remove.contains(&default) && !same_file(&default, &new) {
        out.backups.push(("unused-policy.json", util::read(&default)?));
        out.lines.push(format!("{OLD_FILE} 不是当前生效的规则文件，已移除"));
        out.remove.push(default);
    }
    Ok(Some(out))
}

/// Drops what the removed reader left in the sync state, and leaves the notice there. A file that cannot be read keeps
/// its leftovers: they are harmless and must not hold up the policy.
fn clean_state(root: &Path, dir: &Path, needs_plugin: bool) -> Result<Vec<String>> {
    let mut lines = vec![];
    for name in ["seen_ids.json", "sync_status.json"] {
        let file = root.join("state").join(name);
        let mut doc = match load(&file) {
            Ok(d) => Value::Object(d.unwrap_or_default()),
            Err(e) => { lines.push(format!("  同步状态未清理：{e}")); continue; }
        };
        let before = doc.clone();
        if let Some(o) = doc.as_object_mut() { o.shift_remove(OLD_SEEN); }
        if let Some(o) = doc.get_mut("cursors").and_then(Value::as_object_mut) { o.retain(|k, _| !k.starts_with(OLD_CURSORS)); }
        if needs_plugin && name == "sync_status.json" {
            if !doc["sources"].is_object() { doc["sources"] = json!({}); }
            if !doc["sources"]["wechat"].is_object() { doc["sources"]["wechat"] = json!({"status": "ok"}); }
            mark_needs_plugin(root, &mut doc["sources"]["wechat"]);
        }
        if doc == before { continue; }
        let raw = util::read(&file)?;
        if !raw.is_empty() { util::write_private(&dir.join(name), &raw)?; }
        util::atomic_write(&file, &dump(&doc))?;
    }
    Ok(lines)
}

const NEEDS_PLUGIN: &str = "needs_plugin";
/// Puts the notice that WeChat needs a collector plugin now on a WeChat sync result.
fn mark_needs_plugin(root: &Path, result: &mut Value) {
    result[NEEDS_PLUGIN] = json!(true);
    let text = json!(i18n::t(root, "policy.reader_removed", &[]));
    match result["warnings"].as_array_mut() {
        Some(list) => if !list.contains(&text) { list.push(text); },
        None => result["warnings"] = json!([text]),
    }
}
/// Repeats the notice of the previous sync result until a collector plugin is on or WeChat is off.
pub(crate) fn keep_notice(root: &Path, previous: &Value, wechat: &Value, result: &mut Value) {
    if previous[NEEDS_PLUGIN] == true && wechat["enabled"] == true && wechat["plugin"]["enabled"] != true { mark_needs_plugin(root, result); }
}

/// Writes a plan, in an order in which a stop at any point leaves the old policy in effect (readers refuse to work, the
/// next run starts over) or the new one complete: backups, new policy file, sync state, sources.json, old file.
fn write(root: &Path, plan: &Plan) -> Result<Vec<String>> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base = root.join("state/backups").join(format!("wechat-policy-{stamp}"));
    let dir = std::iter::once(base.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", base.display())))).find(|p| !p.exists()).unwrap();
    for (name, bytes) in &plan.backups { util::write_private(&dir.join(name), bytes)?; }
    if let Some(bytes) = &plan.policy {
        let new = new_path(root);
        let created = !present(&new);
        util::atomic_write(&new, bytes)?;
        #[cfg(unix)]
        if created && let Some(m) = plan.mode_of.as_ref().and_then(|p| fs::metadata(p).ok()) { let _ = fs::set_permissions(&new, m.permissions()); }
        #[cfg(not(unix))]
        let _ = (created, &plan.mode_of);
    }
    let mut lines = plan.lines.clone();
    if let Some(bytes) = &plan.sources {
        lines.extend(clean_state(root, &dir, plan.needs_plugin)?);
        util::atomic_write(&root.join(SOURCES), bytes)?;
    }
    for old in &plan.remove { fs::remove_file(old).map_err(|e| format!("{} 未能删除（已不再使用）：{e}", old.display()))?; }
    lines.push(format!("  原文件已备份到 {}", dir.display()));
    Ok(lines)
}

/// Migrates under already held `config.lock` and `sync.lock`: log lines, empty when there is nothing to do.
pub fn migrate_locked(root: &Path) -> Result<Vec<String>> { plan(root)?.map_or(Ok(vec![]), |p| write(root, &p)) }

/// [`migrate_locked`] for a caller that holds only `config.lock`. No sync may run meanwhile: one of the previous version
/// would look for the old file, and the sync state is rewritten.
pub fn migrate_waiting(root: &Path) -> Result<Vec<String>> {
    if plan(root)?.is_none() { return Ok(vec![]); }
    match Lock::wait(&root.join("state/locks/sync.lock"), SYNC_LOCK_WAIT)? {
        Some(_sync) => migrate_locked(root),
        None => Err("数据源同步正在进行，下一次同步开始时会自动继续".into()),
    }
}

/// `zeno-runtime migrate-wechat-policy`: prints the plan (dry-run by default); writes only when `apply`.
pub fn run(root: &Path, apply: bool) -> Result<String> {
    let _lock = Lock::acquire(root, "config.lock")?;
    if apply {
        let lines = migrate_waiting(root)?;
        return Ok(if lines.is_empty() { "无需迁移\n".into() } else { lines.join("\n") + "\n" });
    }
    Ok(plan(root)?.map_or_else(|| "无需迁移\n".into(), |p| p.lines.join("\n") + "\n（预演：未写入任何文件；确认后加 --apply 执行）\n"))
}

#[cfg(test)]
mod tests;
