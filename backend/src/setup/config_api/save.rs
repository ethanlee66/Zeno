//! Writes a checked configuration: save with backup and rollback, snapshot moves, sync-state pruning, and workspace merge.
use super::{
    EditError, EditResult, Places, conn_norm, document, effective, invalid, json_bytes, obj, prefixed, same_json,
    validate::{bucket_order, build_connections, build_repos, build_routing, build_wechat, validate_domains}, ver,
    versions, views::{load_conns, repos_view, routing_view, source_views, usage_with},
};
use crate::{
    base::{
        config::Domains, rules, sources::{self, Connection}, util::{self, Lock, Result, s},
        wechat_policy::{self, Policy, merge_policy, policy_path},
    },
    data::{projects::{self, RepoEntry}, todos},
};
use chrono::Local;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::{collections::{BTreeSet, HashSet}, path::{Path, PathBuf}};

/// `true` when `saved` orders the buckets both documents share differently from `intended` (the submitted or stored
/// order): the domain-order sort changed which workspace wins for a chat several rules match.
fn reordered(intended: &[String], saved: &Value) -> bool {
    let saved = bucket_order(saved);
    let a: Vec<_> = intended.iter().filter(|n| saved.contains(n)).collect();
    let b: Vec<_> = saved.iter().filter(|n| intended.contains(n)).collect();
    a != b
}

/// One snapshot path moved aside by a connection save (undone in reverse when the save fails).
struct Moved { from: PathBuf, to: PathBuf }
fn undo_moves(moved: &[Moved]) { for m in moved.iter().rev() { let _ = std::fs::rename(&m.to, &m.from); } }

/// Collectors of connections that were deleted or changed workspace / primary whose source key is gone after the
/// save: their snapshot directories are archived and their sync state is stale.
fn stale_collectors(old: (&[Connection], &Domains), new: (&[Connection], &Domains)) -> Vec<sources::Collector> {
    let (Ok(old_cols), Ok(new_cols)) = (sources::collectors(old.0, old.1, ""), sources::collectors(new.0, new.1, "")) else { return vec![] };
    let changed: HashSet<&str> = old.0.iter().filter(|c| !new.0.iter().any(|n| n.id == c.id && n.workspace == c.workspace && n.primary == c.primary)).map(|c| c.id.as_str()).collect();
    let live: HashSet<&str> = new_cols.iter().map(|c| c.source_key.as_str()).collect();
    old_cols.into_iter().filter(|c| changed.contains(c.connection.as_str()) && !live.contains(c.source_key.as_str())).collect()
}

/// Moves the snapshot directories of `stale` collectors (see [`stale_collectors`]) to
/// `state/archived-snapshots/<stamp>/<old source_key>/`, so their data is never left readable in the old workspace.
/// A primary's directory keeps the sub-directories of extra connections (`<inbox>/<kind>/<id>`). The caller holds
/// `sync.lock`.
fn archive_snapshots(root: &Path, stale: &[sources::Collector], conns: (&[Connection], &[Connection]), stamp: &str) -> EditResult<Vec<Moved>> {
    let mut moved = vec![];
    let res = (|| -> std::io::Result<()> {
        for col in stale {
            let src = root.join(col.out_rel());
            if !src.is_dir() { continue; }
            let base = root.join("state/archived-snapshots").join(stamp).join(&col.source_key);
            let dest = std::iter::once(base.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", base.display())))).find(|p| !p.exists()).unwrap();
            let extras: HashSet<&str> = if col.primary && col.account.is_none() {
                conns.0.iter().chain(conns.1).filter(|c| !c.primary && c.workspace == col.domain && c.kind == col.kind).map(|c| c.id.as_str()).collect()
            } else { HashSet::new() };
            let keep: Vec<_> = std::fs::read_dir(&src)?.filter_map(|e| e.ok()).filter(|e| e.path().is_dir() && extras.contains(e.file_name().to_string_lossy().as_ref())).collect();
            if keep.is_empty() {
                std::fs::create_dir_all(dest.parent().unwrap())?;
                std::fs::rename(&src, &dest)?;
                moved.push(Moved { from: src, to: dest });
                continue;
            }
            std::fs::create_dir_all(&dest)?;
            for e in std::fs::read_dir(&src)?.filter_map(|e| e.ok()) {
                if extras.contains(e.file_name().to_string_lossy().as_ref()) && e.path().is_dir() { continue; }
                let to = dest.join(e.file_name());
                std::fs::rename(e.path(), &to)?;
                moved.push(Moved { from: e.path(), to });
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => Ok(moved),
        Err(e) => {
            undo_moves(&moved);
            Err(EditError::new("write_failed", format!("归档旧快照目录失败（{e}），未保存任何修改"), None))
        }
    }
}

const SYNC_STATE_SECTIONS: [&str; 3] = ["sources", "cursors", "daily_increments"];

/// Whether the sync status document holds an entry for any of `keys` (source keys).
fn stale_sync_keys(status: &Value, keys: &[&str]) -> bool {
    SYNC_STATE_SECTIONS.iter().any(|sec| status[*sec].as_object().is_some_and(|o| keys.iter().any(|k| o.contains_key(*k))))
}

/// Drops the entries of `keys` from `state/sync_status.json`'s per-source sections (the caller holds sync.lock).
fn prune_sync_status(path: &Path, keys: &[&str]) -> Result<()> {
    let Some(mut status) = util::read_json_opt(path)? else { return Ok(()) };
    for sec in SYNC_STATE_SECTIONS {
        if let Some(o) = status.get_mut(sec).and_then(Value::as_object_mut) { for k in keys { o.shift_remove(*k); } }
    }
    util::write_json(path, &status)
}

/// Refuses removing a workspace that any store still references ([`crate::setup::domain_merge::references`]): deleting would
/// strand that data, merging moves it. Runs only when a save removes workspaces (it walks the data root).
fn check_unreferenced(root: &Path, removed: &[&crate::base::config::Domain], old: &Domains) -> EditResult<()> {
    for d in removed {
        // The scan plans a merge into another existing space (which one does not matter for finding references; the
        // only space is probed against a stand-in).
        let into = std::iter::once(old.default_domain()).chain(&old.domains)
            .find(|o| o.id != d.id && !removed.iter().any(|r| r.id == o.id))
            .or_else(|| old.domains.iter().find(|o| o.id != d.id)).unwrap_or(d);
        let refs = crate::setup::domain_merge::references(root, &d.id, &into.id)
            .map_err(|e| EditError::new("invalid", format!("无法检查工作区「{}」是否仍被引用（{}），未删除", d.id, e.message), Some("domains".into())))?;
        if !refs.is_empty() {
            return Err(EditError::new("in_use", format!("工作区「{}」仍被以下数据引用，不能删除（删除不会迁移它们）：{}。请改用「合并到默认空间」把它整体并入另一个空间。", d.id, refs.join("；")), Some("domains".into())));
        }
    }
    Ok(())
}

/// Writes every file of `plan` (each backed up first); any failure — reading, backing up or writing a file — restores
/// the files already written, so a save is all or nothing.
pub(super) fn write_plan_with_rollback(root: &Path, plan: Vec<(&str, PathBuf, Vec<u8>)>) -> EditResult<()> {
    let mut written: Vec<(PathBuf, Vec<u8>)> = vec![];
    let fail = |written: &[(PathBuf, Vec<u8>)], path: &Path, err: String| {
        let rb_fail = written.iter().rev().fold(false, |acc, (p, old)| acc | if old.is_empty() {
            std::fs::remove_file(p).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).is_err()
        } else { util::atomic_write(p, old).is_err() });
        let tail = if rb_fail { "回滚未完成，请从 state/backups 恢复" } else { "已回滚" };
        EditError::new("write_failed", format!("写入 {} 失败（{err}），{tail}", path.file_name().unwrap_or_default().to_string_lossy()), None)
    };
    for (name, path, data) in plan {
        let prev = match util::read(&path) { Ok(p) => p, Err(err) => return Err(fail(&written, &path, err)) };
        let res = (|| -> Result<()> { if !prev.is_empty() { util::backup(root, name, &prev)?; } util::atomic_write(&path, &data) })();
        written.push((path.clone(), prev));
        if let Err(err) = res { return Err(fail(&written, &path, err)); }
    }
    Ok(())
}

/// How long a save that archives snapshots waits for a running sync before refusing.
const SYNC_LOCK_WAIT: f64 = if cfg!(test) { 0.2 } else { 5.0 };

pub fn save(root: &Path, payload: &Value) -> Result<(u16, Value)> {
    // Lock order everywhere: config.lock, then buckets.lock, then — only for a save that archives snapshots or prunes
    // sync state — state/locks/sync.lock with a bounded wait (`SYNC_LOCK_WAIT`). zeno-sync never waits for
    // config.lock or buckets.lock while it holds sync.lock, so this cannot deadlock; contention ends in a retryable 409 `in_use`.
    let _lock = Lock::acquire(root, "config.lock")?;
    let _buckets = Lock::acquire(root, "buckets.lock")?;
    match save_locked(root, payload) {
        Ok(value) => Ok((200, value)),
        Err(err) => {
            let status = match err.code { "conflict" | "in_use" | "confirm_required" => 409, "write_failed" => 500, _ => 400 };
            let mut value = json!({"ok": false, "code": err.code, "error": err.message, "versions": versions(root)?});
            if let Some(field) = err.field { value["field"] = json!(field); }
            Ok((status, value))
        }
    }
}

fn save_locked(root: &Path, payload: &Value) -> EditResult<Value> {
    if !payload.is_object() { return Err("请求体必须是 JSON 对象".to_string().into()); }
    let has = |k: &str| !payload[k].is_null();
    if has("sources") { return Err(invalid("sources 字段已移除：请用 connections 提交完整的连接列表", "sources")); }
    if has("buckets") { return Err(invalid("buckets 字段已移除：请用 wechat_routing 提交完整的微信分流规则列表", "buckets")); }
    let (hd, hw, hp, hc, hr, hg) = (has("domains"), has("wechat"), has("policy"), has("connections"), has("wechat_routing"), has("repos"));
    if !(hd || hw || hp || hc || hr || hg) { return Err("请至少提供 domains、connections、wechat、wechat_routing、policy 或 repos 之一".to_string().into()); }
    if !payload["expected_versions"].is_object() { return Err(invalid("expected_versions 必填（取自 GET /api/config 的 versions）", "expected_versions")); }
    let ((dk, db), (sk, sb)) = (effective(root, "domains")?, effective(root, "sources")?);
    let sdoc = document(&sb, "config/sources.json")?;
    // A file still in the old `domains` layout is never edited (it would read as "no connections" and be wiped).
    sources::reject_legacy(&sdoc, "config/sources.json", crate::base::runtime::locale(root)).map_err(|e| invalid(e, "sources"))?;
    // Not while the owner's rules still wait to be moved there: the move would overwrite what is saved now.
    if hp { policy_path(root).map_err(|e| invalid(e, "policy"))?; }
    let (policy_file_path, bucket_path, repos_path) = (wechat_policy::path(root), rules::path(root), root.join(projects::REPOS_FILE));
    let (bucket_bytes, policy_bytes, repos_bytes) = (util::read(&bucket_path)?, util::read(&policy_file_path)?, util::read(&repos_path)?);
    let cur = json!({"domains": ver(&db), "sources": ver(&sb), "buckets": ver(&bucket_bytes), "policy": ver(&policy_bytes), "repos": ver(&repos_bytes)});
    let policy_name = "wechat_policy.json";
    for (sec, present, file) in [("domains", hd, "domains.json"), ("sources", hw || hc, "sources.json"), ("buckets", hr, "buckets.json"), ("policy", hp, policy_name), ("repos", hg, "repos.json")] {
        if present {
            let exp = payload["expected_versions"][sec].as_str().ok_or_else(|| invalid(format!("expected_versions.{sec} 必填（取自 GET /api/config 的 versions）"), format!("expected_versions.{sec}")))?;
            if cur[sec] != exp { return Err(EditError::new("conflict", format!("{file} 已被其他人或进程修改，请刷新后重新编辑"), None)); }
        }
    }
    let ddoc = document(&db, "config/domains.json")?;
    let old = Domains::parse(&ddoc)?;
    let new = if hd { validate_domains(&payload["domains"], &old)? } else { Domains::parse(&json!({"domains": old.domains}))? };
    let changed = hd && json!(old.domains) != json!(new.domains);
    let removed: Vec<_> = old.domains.iter().filter(|d| !new.domains.iter().any(|n| n.id == d.id)).collect();
    let added: Vec<_> = new.domains.iter().filter(|d| !old.domains.iter().any(|o| o.id == d.id)).collect();
    let locale = crate::base::runtime::locale(root);
    let stored = load_conns(&sdoc, &old);
    // An unreadable file shows as `connections: []` in the console: saving the client's list would wipe it.
    if hc && let Err(e) = &stored {
        return Err(invalid(crate::base::prompts::tr(locale, "sources.err.unreadable_save", &[("error", e)]), "sources"));
    }
    if hd {
        // A new workspace spelling equal to a connection id that stays (the submitted list's explicit ids, else the
        // stored ones) would shadow that connection in `zeno-sync --only`. Spellings the domain already had are left to
        // the connection checks.
        let ids: Vec<String> = if hc {
            payload["connections"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).map(|i| i.trim().to_string()).collect()
        } else { stored.as_ref().map(|c| c.iter().map(|c| c.id.clone()).collect()).unwrap_or_default() };
        for (i, d) in new.domains.iter().enumerate() {
            for sp in sources::spellings(d) {
                let key = sp.trim().to_lowercase();
                if old.resolve(&key).as_deref() == Some(d.id.as_str()) || !ids.contains(&key) { continue; }
                return Err(invalid(format!("工作区「{}」的写法「{sp}」与连接 id「{key}」相同，`zeno-sync --only {key}` 将无法单独同步该连接；请换一个写法，或先给该连接改名", d.id), format!("domains[{i}]")));
            }
        }
    }
    // `stored` is readable whenever `hc` (refused above otherwise).
    let new_conns = if hc { Some(build_connections(&payload["connections"], stored.as_deref().unwrap_or_default(), &new, locale)?) } else { None };
    let conns_changed = new_conns.as_ref().is_some_and(|n| stored.as_ref().map_or(true, |s| conn_norm(s) != conn_norm(n)));
    let stored_repos = projects::load_repos(root, &old);
    let new_repos = match &stored_repos {
        _ if !hg => None,
        Err(e) => return Err(invalid(crate::base::prompts::tr(locale, "repos.err.unreadable_save", &[("error", e)]), "repos")),
        Ok(list) => Some(build_repos(&payload["repos"], list, &old, &new)?),
    };
    let repo_json = |list: &[RepoEntry]| Value::Array(list.iter().map(projects::entry_json).collect());
    let repos_changed = new_repos.as_ref().is_some_and(|n| stored_repos.as_ref().map_or(true, |o| !same_json(&repo_json(o), &repo_json(n))));
    let wechat = if hw { Some(build_wechat(root, &payload["wechat"], &sdoc["wechat"])?) } else { None };
    let old_buckets = if bucket_bytes.is_empty() { json!({}) } else { document(&bucket_bytes, "inbox/wechat/buckets.json")? };
    let old_default = s(&old_buckets["default_bucket"]).trim().to_string();
    // The order the caller meant (submitted list, else the stored file); saves sort by domain order.
    let mut intended = bucket_order(&old_buckets);
    let submitted = if hr {
        let (doc, names) = build_routing(&payload["wechat_routing"], &old_buckets, &new)?;
        intended = names;
        Some(doc)
    } else { None };
    let policy = if hp { Some(merge_policy(&document(&policy_bytes, policy_name)?, &payload["policy"]).map_err(|(m, k)| invalid(m, prefixed("policy", &k)))?) } else { None };

    // Reference counts (todos, routing, events, recent messages, spellings in use) only matter when a workspace or one
    // of its spellings goes away; every other save skips them (they query the message store under both locks).
    let drops_spelling = new.domains.iter().any(|d| old.domains.iter().find(|o| o.id == d.id).is_some_and(|prev| {
        let kept: HashSet<_> = sources::spellings(d).iter().map(|s| s.to_lowercase()).collect();
        sources::spellings(prev).iter().any(|sp| !kept.contains(&sp.to_lowercase()))
    }));
    let (usage, places) = if removed.is_empty() && !drops_spelling { (IndexMap::new(), Places::new()) } else { usage_with(root, &old, submitted.as_ref())? };
    for d in &removed {
        let src_use = match &new_conns {
            Some(conns) => conns.iter().any(|c| c.workspace == d.id),
            None => sk == "file" && stored.as_ref().map_or_else(
                |_| sources::workspace_keys(&sdoc).iter().any(|k| old.resolve(k).as_deref() == Some(d.id.as_str())),
                |c| c.iter().any(|c| c.workspace == d.id)),
        };
        // Judged on what the save leaves behind ([`build_repos`] refuses a submitted entry that still names `d`).
        if new_repos.is_none() && stored_repos.as_ref().map_err(|e| invalid(format!("无法检查工作区「{}」是否仍登记着本地仓库（{e}），未删除", d.id), "domains"))?.iter().any(|r| r.workspace == d.id) {
            return Err(EditError::new("in_use", format!("工作区「{}」仍登记着本地仓库（repos.json），不能删除。请先把这些仓库移到其他工作区或移除，或改用「合并到默认空间」把它整体并入另一个空间。", d.id), Some("domains".into())));
        }
        if usage[&d.id].in_use() || src_use {
            return Err(EditError::new("in_use", format!("域「{}」仍在使用中（待办、微信分流规则、数据源连接或近期消息），不能删除。请先清空/迁移这些引用后再删除，或改用「合并到默认空间」把它整体并入另一个空间；文件不会被自动删除。", d.id), Some("domains".into())));
        }
    }
    for (i, d) in new.domains.iter().enumerate() {
        let Some(prev) = old.domains.iter().find(|o| o.id == d.id) else { continue };
        let kept: HashSet<_> = sources::spellings(d).iter().map(|s| s.to_lowercase()).collect();
        for sp in sources::spellings(prev) {
            if kept.contains(&sp.to_lowercase()) { continue; }
            let mut locs: BTreeSet<String> = places.get(&d.id).into_iter().flat_map(|m| m.iter())
                .filter(|(k, _)| k.to_lowercase() == sp.to_lowercase()).flat_map(|(_, v)| v.iter().cloned()).collect();
            if hc && conns_changed { locs.remove("sources.json"); }
            if repos_changed { locs.remove("repos.json"); }
            if !locs.is_empty() {
                return Err(EditError::new("in_use", format!("域「{}」的写法「{sp}」仍被 {} 使用，不能移除或改名。如需改名，请把「{sp}」加入 aliases 保留。", d.id, locs.into_iter().collect::<Vec<_>>().join("、")), Some(format!("domains[{i}]"))));
            }
        }
    }
    let new_buckets = match submitted {
        Some(doc) => Some(doc),
        None if changed && !bucket_bytes.is_empty() => {
            let doc = rules::normalize_fields(&old_buckets, &new, true, false)
                .map_err(|(m, f)| invalid(format!("现有 buckets.json 无效，请先修复微信分流规则：{m}"), prefixed("buckets", &f)))?;
            Some(rules::arrange(&doc, &new, &old_default))
        }
        None => None,
    };
    let default_bucket_note = new_buckets.as_ref().map(|b| s(&b["default_bucket"])).filter(|d| *d != old_default).map(|d| {
        if old_default.is_empty() { format!("未命中会话改由微信分流规则「{d}」接收") } else { format!("接收未命中会话的微信分流规则将从「{old_default}」改为「{d}」") }
    });
    let (old_def, new_def) = (&old.default_domain().id, &new.default_domain().id);
    if old_def != new_def && payload["confirm_default_change"] != true {
        let mut note = default_bucket_note.as_ref().map(|n| format!("；{n}")).unwrap_or_default();
        // The new default space's own memory becomes the general memory layer: the next server start merges its old
        // own memory file into it (backed up) instead of reading both.
        if crate::knowledge::memory::pool_domain(&new).as_deref() == Some(new_def.as_str()) && crate::knowledge::memory::pool_legacy_exists(root, new_def) {
            let file = crate::knowledge::memory::domain_memory_rels(new_def).into_iter().next().unwrap_or_default();
            note.push_str(&format!("；「{new_def}」现有的专属记忆（{file}）将成为通用个人记忆，下次启动时自动并入（原文件先备份，切回默认域不会还原）"));
        }
        return Err(EditError::new("confirm_required", format!("默认域将从「{old_def}」改为「{new_def}」：之后未标注域的消息和手动记录都会归入「{new_def}」{note}。确认无误请勾选确认后再保存。"), Some("domains".into())));
    }
    let mut new_sdoc = sdoc.clone();
    if let Some(conns) = new_conns.as_ref().filter(|_| conns_changed) {
        new_sdoc = sources::to_doc(conns, sdoc.get("wechat"), sdoc.as_object().unwrap());
    }
    if let Some(wechat) = wechat && (wechat.as_object().is_some_and(|o| !o.is_empty()) || new_sdoc.get("wechat").is_some()) {
        new_sdoc["wechat"] = wechat;
    }
    if hw || hc || sk == "file" {
        sources::parse(&new_sdoc, &new, "sources.json").map_err(|e| invalid(format!("采集器配置无效：{e}"), "sources"))?;
    }
    let mut plan: Vec<(&str, PathBuf, Vec<u8>)> = vec![];
    // A builtin root keeps running without domains.json until its registry actually changes (sources-only saves
    // leave it absent).
    if changed {
        let mut doc = ddoc;
        doc.as_object_mut().unwrap().remove("domains");
        doc["domains"] = json!(new.domains);
        plan.push(("domains", root.join("config/domains.json"), json_bytes(&doc)));
    }
    let mut push_diff = |name: &'static str, path: PathBuf, doc: &Value, prev: &[u8]| {
        let bytes = json_bytes(doc);
        // An empty document over a missing file is a no-op too (empty lists on a zero-config root create nothing).
        let same = bytes == prev || (prev.is_empty() && doc.as_object().is_some_and(Map::is_empty))
            || (!prev.is_empty() && serde_json::from_slice::<Value>(prev).is_ok_and(|p| same_json(&p, doc)));
        if !same { plan.push((name, path, bytes)); }
    };
    if hw || hc {
        let path = root.join("config/sources.json");
        let prev = util::read(&path)?;
        push_diff("sources", path, &new_sdoc, &prev);
    }
    // Also when the stored file (written by an older version) was not in domain order: the console sends its list
    // already sorted, so the rewrite changes the stored match order even though it matches the submitted one.
    let stored_unsorted = bucket_order(&rules::sort_by_domain(&old_buckets, &new)) != bucket_order(&old_buckets);
    let routing_sorted = new_buckets.as_ref().is_some_and(|doc| reordered(&intended, doc) || (stored_unsorted && reordered(&bucket_order(&old_buckets), doc)));
    if let Some(doc) = &new_buckets { push_diff("buckets", bucket_path, doc, &bucket_bytes); }
    if let Some(doc) = &policy { push_diff("wechat_policy", policy_file_path, doc, &policy_bytes); }
    if let Some(list) = new_repos.as_ref().filter(|_| repos_changed) {
        let doc = projects::repos_doc(list, &document(&repos_bytes, "config/repos.json")?);
        plan.push(("repos", repos_path, json_bytes(&doc)));
    }
    let routing_sorted = routing_sorted && plan.iter().any(|(n, _, _)| *n == "buckets");
    plan.sort_by_key(|(name, _, _)| usize::from(if removed.is_empty() { *name != "domains" } else { *name == "domains" }));
    let old_conns = stored.unwrap_or_default();
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let stale = match &new_conns {
        Some(conns) if hc && conns_changed && plan.iter().any(|(n, _, _)| *n == "sources") => stale_collectors((&old_conns, &old), (conns, &new)),
        _ => vec![],
    };
    // Sync state (`state/sync_status.json` results, cursors, daily counts) of deleted connections is pruned. A moved
    // connection keeps its old entries, so moving it back resumes its cursor.
    let gone: Vec<&str> = stale.iter().filter(|c| new_conns.as_ref().is_some_and(|n| !n.iter().any(|n| n.id == c.connection))).map(|c| c.source_key.as_str()).collect();
    let status_path = root.join("state/sync_status.json");
    let prune = !gone.is_empty() && util::read_json_opt(&status_path).ok().flatten().is_some_and(|st| stale_sync_keys(&st, &gone));
    // Moving snapshot directories or rewriting the sync status under a running sync would race its writes: wait
    // briefly for it, else refuse.
    let _sync = if prune || stale.iter().any(|c| root.join(c.out_rel()).is_dir()) {
        match Lock::wait(&root.join("state/locks/sync.lock"), SYNC_LOCK_WAIT)? {
            Some(l) => Some(l),
            None => return Err(EditError::new("in_use", "数据源同步正在进行，请稍后再保存", None)),
        }
    } else { None };
    let moved = match &new_conns {
        Some(conns) if !stale.is_empty() => archive_snapshots(root, &stale, (&old_conns, conns), &stamp)?,
        _ => vec![],
    };
    // Every other store that names a removed workspace (notes, memory, coding-loop config, cards and
    // other state, …; the merge's list of stores, minus repos.json judged above). Checked after the snapshots of its deleted connections moved aside.
    if let Err(e) = check_unreferenced(root, &removed, &old) {
        undo_moves(&moved);
        return Err(e);
    }
    // What the files hold once the plan is written (the response falls back to these when a re-read fails).
    let planned = |name: &str, cur: &[u8]| plan.iter().find(|(n, _, _)| *n == name).map_or_else(|| ver(cur), |(_, _, b)| ver(b));
    let planned_versions = json!({"domains": planned("domains", &db), "sources": planned("sources", &sb), "buckets": planned("buckets", &bucket_bytes), "policy": planned("wechat_policy", &policy_bytes), "repos": planned("repos", &repos_bytes)});
    if let Err(e) = write_plan_with_rollback(root, plan) {
        undo_moves(&moved);
        return Err(e);
    }

    // Committed: from here on nothing fails the save (a retry would only meet a version conflict); problems are notices.
    let mut notices = vec![];
    let init_domains: Vec<_> = if dk != "file" { new.domains.iter().collect() } else { added };
    for d in init_domains {
        if let Err(e) = std::fs::create_dir_all(root.join(&d.inbox)) {
            notices.push(format!("已保存，但无法创建「{}」的收件目录 {}（{e}）：请检查该路径后手动创建", d.id, d.inbox));
        }
        let p = root.join(format!("todos/{}.md", d.id));
        if !p.exists() && let Err(e) = todos::Todos::new(root).template(&d.id).and_then(|t| util::atomic_write(&p, t.as_bytes())) {
            notices.push(format!("已保存，但无法创建待办文件 todos/{}.md（{e}）：首次添加待办时会自动创建", d.id));
        }
    }
    if changed { notices.push("已打开的 MCP / AI 会话需新开会话才能看到新的域列表".into()); }
    if let Some(note) = default_bucket_note { notices.push(format!("{note}（接收未命中会话的规则须属于默认工作区）")); }
    if routing_sorted {
        notices.push("微信分流规则已按工作区顺序重新排列（同一工作区内的顺序不变）：一个会话同时命中多个工作区的规则时，排在前面的工作区优先".into());
    }
    if !moved.is_empty() {
        notices.push(format!("已把被删除或换了工作区的连接的旧快照移到 state/archived-snapshots/{stamp}/，不再出现在原工作区"));
    }
    if prune && let Err(e) = prune_sync_status(&status_path, &gone) {
        notices.push(format!("已保存，但清理已删除连接的同步状态失败（{e}）：控制台可能仍显示它们的旧同步结果"));
    }
    let after = effective(root, "sources").and_then(|(_, b)| document(&b, "sources.json")).unwrap_or(new_sdoc);
    let after_policy = Policy::of_root(root).map(|p| p.public()).unwrap_or_else(|_| json!({}));
    let after_buckets = rules::load(root).unwrap_or_else(|_| new_buckets.unwrap_or(old_buckets));
    let mut out = json!({
        "ok": true, "versions": versions(root).unwrap_or(planned_versions), "domains": new.domains, "wechat": sources::mask(&obj(&after["wechat"])),
        "policy": after_policy, "notices": notices,
        "wechat_routing": routing_view(&after_buckets, &new),
        "repos": repos_view(&projects::load_repos(root, &new).unwrap_or_else(|_| new_repos.or(stored_repos.ok()).unwrap_or_default())),
    });
    source_views(&mut out, &after, &new);
    Ok(out)
}

/// `POST /api/config/merge` (docs/design/phase4-merge-api.md): merges a workspace into another space. Dry run unless
/// `dry_run: false`; an apply needs `expected_versions` (from `GET /api/config`) for domains, sources and buckets.
/// `abandon: true` gives up an interrupted merge of `from` instead (its journal is kept, never resumed).
pub fn merge(root: &Path, payload: &Value) -> Result<(u16, Value)> {
    use crate::setup::domain_merge::{self as dm, MergeArgs, MergeError, TagChoice};
    let fail = |e: MergeError| -> Result<(u16, Value)> {
        let status = match e.code { "invalid" => 400, "not_found" => 404, "conflict" | "refused" | "busy" => 409, _ => 500 };
        let mut v = json!({"ok": false, "code": e.code, "error": e.message, "versions": versions(root)?});
        if !e.reasons.is_empty() { v["reasons"] = json!(e.reasons); }
        Ok((status, v))
    };
    if !payload.is_object() { return fail(MergeError::new("invalid", "请求体必须是 JSON 对象")); }
    let from = s(&payload["from"]);
    if from.trim().is_empty() { return fail(MergeError::new("invalid", "from 必填")); }
    if payload["abandon"] == true {
        return match dm::abandon(root, &from) {
            Ok(a) => Ok((200, json!({"ok": true, "abandoned": a, "versions": versions(root)?}))),
            Err(e) => fail(e),
        };
    }
    let tag = match payload.get("tag") {
        None => TagChoice::Default,
        Some(Value::Null) => TagChoice::None,
        Some(Value::String(t)) => TagChoice::Label(t.clone()),
        Some(_) => return fail(MergeError::new("invalid", "tag 必须是字符串或 null")),
    };
    let args = MergeArgs { from, into: payload["into"].as_str().map(str::to_string), tag };
    if payload["dry_run"] != false {
        return match dm::plan(root, &args) {
            Ok(plan) => Ok((200, json!({"ok": true, "dry_run": true, "notices": plan.notices.clone(), "plan": plan, "versions": versions(root)?}))),
            Err(e) => fail(e),
        };
    }
    let expected = payload["expected_versions"].clone();
    if !expected.is_object() { return fail(MergeError::new("invalid", "expected_versions 必填（取自 GET /api/config 的 versions）")); }
    let check = || -> std::result::Result<(), MergeError> {
        let cur = versions(root).map_err(MergeError::from)?;
        for sec in ["domains", "sources", "buckets"] {
            let exp = expected[sec].as_str().ok_or_else(|| MergeError::new("invalid", format!("expected_versions.{sec} 必填（取自 GET /api/config 的 versions）")))?;
            if cur[sec] != exp { return Err(MergeError::new("conflict", "配置已被其他人或进程修改，请刷新后重试")); }
        }
        Ok(())
    };
    match dm::apply_checked(root, &args, &check) {
        Ok(res) => Ok((200, json!({"ok": true, "dry_run": false, "notices": res.plan.notices.clone(), "result": res, "versions": versions(root)?}))),
        Err(e) => fail(e),
    }
}
