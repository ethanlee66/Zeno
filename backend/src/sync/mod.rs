//! Incremental collection with one process lock and bounded, isolated collector workers.
pub mod dingtalk;
pub mod feishu;
pub mod git;
pub mod mail;
pub mod plugin;
pub mod slack;
pub mod wechat;
pub mod wecom;
pub mod wecom_ws;

use crate::{sources::{self, Collector}, todos::Todos, util::{self, Lock, Result, s}, wechat_policy::migration as policy_migration};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::Instant};

pub const EXIT_BUSY: i32 = 75;
/// Seconds to wait for `state/locks/sync.lock` when `--lock-wait` is not given.
pub const DEFAULT_LOCK_WAIT: f64 = 30.0;

#[derive(Clone, Default)]
pub struct Options { pub only: String, pub lock_wait: Option<f64> }

pub(crate) fn obj(v: &Value) -> Value { if v.is_object() { v.clone() } else { json!({}) } }
pub(crate) fn arr(v: &Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }
pub(crate) fn cfg_i64(cfg: &Value, k: &str, def: i64) -> i64 { cfg.get(k).and_then(|v| s(v).parse().ok()).unwrap_or(def) }
pub(crate) fn cfg_bool(cfg: &Value, k: &str, def: bool) -> bool { cfg.get(k).and_then(Value::as_bool).unwrap_or(def) }
pub(crate) fn first_present(vs: &[&Value]) -> Value { vs.iter().find(|v| util::present(v)).copied().cloned().unwrap_or(Value::Null) }
pub(crate) fn retained_set(set: &IndexSet<String>, cap: usize) -> Value { json!(util::retained_tail(set.iter().cloned().collect(), cap)) }
pub(crate) fn merge_obj(dst: &mut Value, src: Value) {
    if let (Some(d), Some(s)) = (dst.as_object_mut(), src.as_object()) {
        for (k, v) in s { d.insert(k.clone(), v.clone()); }
    }
}

/// Shared stale-retaining snapshot state for API collectors (GitLab, CNB, GitHub, DingTalk).
pub(crate) struct CollectorState {
    pub path: PathBuf,
    pub previous: Value,
    pub prev_last_ok: Value,
    pub prev_stale_since: Value,
    pub errors: Vec<String>,
    pub stale_parts: Vec<String>,
}
impl CollectorState {
    pub fn load(path: PathBuf) -> Self {
        let previous = util::read_json(&path);
        let prev_last_ok = first_present(&[&previous["last_ok_at"]]);
        let prev_stale_since = first_present(&[&previous["stale_since"], &previous["last_ok_at"], &previous["synced_at"]]);
        Self { path, previous, prev_last_ok, prev_stale_since, errors: vec![], stale_parts: vec![] }
    }
    pub fn err_msg(st: u16, err: &str) -> String { if err.is_empty() { format!("HTTP {st}") } else { err.into() } }
    pub fn fail(&mut self, part: &str, msg: &str, stale: bool) {
        self.errors.push(format!("{part}: {msg}"));
        if stale { self.stale_parts.push(part.into()); }
    }
    pub fn save_missing(&self, extra_saved: Value, mut ret: Value) -> Result<Value> {
        let mut saved = obj(&self.previous);
        merge_obj(&mut saved, json!({"synced_at": util::iso_now(), "api_status": "credential_missing", "errors": ["credential_missing"]}));
        merge_obj(&mut saved, extra_saved);
        util::write_json(&self.path, &saved)?;
        merge_obj(&mut ret, json!({"status": "partial", "api_status": "credential_missing", "errors": ["credential_missing"]}));
        Ok(ret)
    }
    pub fn finalize(&self, mut saved: Value, mut ret: Value, stale_meta: bool) -> Result<Value> {
        let (now, stale) = (util::iso_now(), !self.stale_parts.is_empty());
        let api_status = if self.errors.is_empty() { "ok" } else { "partial" };
        let last_ok = if stale { self.prev_last_ok.clone() } else { json!(now) };
        let stale_since = if stale { self.prev_stale_since.clone() } else { Value::Null };
        merge_obj(&mut saved, json!({"synced_at": now, "api_status": api_status, "last_ok_at": last_ok, "stale": stale, "errors": self.errors}));
        if stale_meta { merge_obj(&mut saved, json!({"stale_since": stale_since, "stale_parts": self.stale_parts})); }
        util::write_json(&self.path, &saved)?;
        if ret.get("status").is_none() { ret["status"] = json!(api_status); }
        merge_obj(&mut ret, json!({"api_status": api_status, "errors": self.errors, "last_ok_at": last_ok}));
        if stale {
            ret["stale"] = json!(true);
            if stale_meta { merge_obj(&mut ret, json!({"stale_since": stale_since, "stale_parts": self.stale_parts})); }
        }
        Ok(ret)
    }
}

pub fn normalize_only(root: &Path, raw: &str) -> Result<String> {
    resolve_only(root, raw)?.ok_or_else(|| format!("unknown --only value: {raw}"))
}
/// `Ok(None)` means `raw` names no channel or domain (a caller error, not a sync failure). Several connections are
/// separated by commas and synced side by side.
pub fn resolve_only(root: &Path, raw: &str) -> Result<Option<String>> {
    let only = raw.trim().to_lowercase();
    if only.contains(',') {
        let (_, cols) = sources::load(root, &Todos::new(root).registry()?)?;
        return Ok(only.split(',').all(|id| cols.iter().any(|c| c.connection == id)).then_some(only));
    }
    if only.is_empty() || only == "all" { return Ok(Some("all".into())); }
    if sources::SYNC_KEYWORDS.contains(&only.as_str()) { return Ok(Some(only)); }
    let reg = Todos::new(root).registry()?;
    // Channel keywords and domains win; a connection id selects that one connection.
    let Some(domain) = reg.resolve(&only) else {
        return Ok(sources::load(root, &reg).ok().filter(|(_, cols)| cols.iter().any(|c| c.connection == only)).map(|_| only));
    };
    let (_, cols) = sources::load(root, &reg)?;
    Ok(Some(if cols.iter().any(|c| c.domain == domain && c.enabled()) { domain } else { "wechat".into() }))
}

/// Seconds callers give a `zeno-sync --only <only>` process: a WeChat collector plugin gets its own budget on top.
pub fn process_timeout(root: &Path, only: &str) -> f64 {
    let wechat = matches!(only, "all" | "wechat") && {
        let cfg = &util::read_json(&root.join("config/sources.json"))["wechat"];
        cfg["enabled"] == true && plugin::enabled(cfg)
    };
    120.0 + if wechat { plugin::SYNC_BUDGET_SECS } else { 0.0 }
}

fn state_object(root: &Path, rel: &str) -> Result<Value> {
    match util::read_json_opt(&root.join(rel))? {
        None => Ok(json!({})),
        Some(v) if v.is_object() => Ok(v),
        Some(_) => Err(format!("{rel}: 顶层必须是 JSON 对象，拒绝覆盖")),
    }
}

fn collect(root: &Path, col: &Collector, seen: &mut Value, cursors: &Value) -> Result<Value> {
    if !col.enabled() { return Ok(json!({"status": "disabled"})); }
    let out = root.join(col.out_rel());
    match col.kind.as_str() {
        "feishu" => feishu::sync(root, col, seen, &cursors[&col.source_key]),
        "wecom" => wecom::sync(root, &col.config, &out),
        "gitlab" => git::gitlab(root, &col.config, &out),
        // Extra connections never borrow this machine's gh / Git identity.
        "cnb" => git::cnb(root, &col.config, &out, col.primary),
        "github" => git::github(root, &col.config, &out, col.primary),
        "dingtalk" => dingtalk::sync(root, &col.config, &out),
        "mail" => mail::sync(root, col, seen, &cursors[&col.source_key]),
        "slack" => slack::sync(root, col),
        kind => Err(format!("unsupported collector: {kind}")),
    }
}

/// Collector-private seen sets are merged only after workers finish. No worker shares mutable state.
pub fn run(root: &Path, options: &Options) -> Result<Value> {
    let reg = Todos::new(root).registry()?;
    let (cfg, collectors) = sources::load(root, &reg)?;
    let only = normalize_only(root, &options.only)?;
    // First sync after an update, before the server start got to it (lock order: config.lock, then sync.lock).
    let config_lock = if policy_migration::check(root).is_err() { Some(Lock::acquire(root, "config.lock")?) } else { None };
    let Some(_lock) = Lock::wait(&root.join("state/locks/sync.lock"), options.lock_wait.unwrap_or(DEFAULT_LOCK_WAIT))? else {
        return Ok(json!({"ok": false, "busy": true}));
    };
    if config_lock.is_some() {
        // A failure is reported by the WeChat step, which refuses to run; the other sources are synced.
        for line in policy_migration::migrate_locked(root).unwrap_or_default() { eprintln!("zeno-sync: {line}"); }
    }
    drop(config_lock);
    let (started, stamp, day) = (Instant::now(), util::iso_now(), chrono::Local::now().format("%Y-%m-%d").to_string());
    let previous = state_object(root, "state/sync_status.json")?;
    let mut seen = state_object(root, "state/seen_ids.json")?;
    let (mut cursors, mut results) = (obj(&previous["cursors"]), json!({}));
    let by_domain = reg.domains.iter().any(|d| d.id == only);
    let selected: Vec<_> = collectors.iter().filter(|c| match only.as_str() {
        "all" => true,
        // `wechat` is synced below and is no collector kind.
        kind if sources::SYNC_KEYWORDS.contains(&kind) => c.kind == kind,
        _ if by_domain => c.domain == only, ids => ids.split(',').any(|id| c.connection == id),
    }).collect();
    for chunk in selected.chunks(6) {
        let outcomes = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk.iter().map(|col| {
                let (mut local_seen, cursors) = (seen.clone(), &cursors);
                scope.spawn(move || (col.source_key.clone(), collect(root, col, &mut local_seen, cursors).unwrap_or_else(|e| json!({"status": "error", "errors": [e]})), local_seen))
            }).collect();
            handles.into_iter().map(|h| h.join().map_err(|_| "collector worker panicked".into())).collect::<Result<Vec<_>>>()
        })?;
        let orig = seen.clone();
        for (key, res, local_seen) in outcomes {
            for (k, v) in local_seen.as_object().unwrap() { if orig.get(k) != Some(v) { seen[k] = v.clone(); } }
            results[key] = res;
        }
    }
    if matches!(only.as_str(), "all" | "wechat") {
        results["wechat"] = wechat::sync(root, &cfg["wechat"], &mut seen, &cursors["wechat_plugin"]).unwrap_or_else(|e| json!({"status": "error", "errors": [e]}));
        policy_migration::keep_notice(root, &previous["sources"]["wechat"], &cfg["wechat"], &mut results["wechat"]);
    }
    // Per source: a run of one connection leaves the others' last result (and its time) as it was.
    for res in results.as_object_mut().unwrap().values_mut().filter(|v| v.is_object()) { res["checked_at"] = json!(stamp); }
    let mut daily = if previous["day"] == day { obj(&previous["daily_increments"]) } else { json!({}) };
    for col in &selected {
        // Collectors with structured cursors (mail: per-folder UIDVALIDITY / last UID) return them as `cursor`; the
        // cursor stays out of `sources` and only replaces the stored one when present.
        if let Some(c) = results[&col.source_key].as_object_mut().and_then(|o| o.remove("cursor")).filter(Value::is_object) {
            cursors[&col.source_key] = c;
        }
        let res = &results[&col.source_key];
        if col.kind == "feishu" && res["status"] == "ok" && res["cursor_ok"] != false { cursors[&col.source_key] = json!(stamp); }
        if (matches!(col.kind.as_str(), "feishu" | "mail") || crate::chat_rows::of_kind(&col.kind).is_some()) && let Some(n) = res["new_count"].as_u64() {
            daily[&col.source_key] = json!(daily[&col.source_key].as_u64().unwrap_or(0) + n);
        }
    }
    // Present only when the page's messages are on disk; kept out of `sources` like the mail cursor.
    if let Some(c) = results.get_mut("wechat").and_then(Value::as_object_mut).and_then(|o| o.remove("plugin_cursor")).filter(Value::is_object) {
        cursors["wechat_plugin"] = c;
    }
    if results.get("wechat").is_some() { daily["wechat_buckets"] = obj(&results["wechat"]["today_buckets"]); }
    let merged = if only == "all" {
        results
    } else {
        let mut m = obj(&previous["sources"]);
        merge_obj(&mut m, results);
        m
    };
    let doc = json!({
        "day": day, "last_sync_at": stamp, "duration_seconds": (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        "schedule_hint": cfg.get("schedule_hint").cloned().unwrap_or(json!("")),
        "cursors": cursors, "daily_increments": daily, "sources": merged,
    });
    util::write_json(&root.join("state/seen_ids.json"), &seen)?;
    util::write_json(&root.join("state/sync_status.json"), &doc)?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wechat_opts() -> Options { Options { only: "wechat".into(), lock_wait: Some(0.0) } }

    #[test]
    fn busy_sync_does_not_touch_state_and_success_keeps_unselected_sources() {
        let root = util::test_root();
        util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": [], "wechat": {"enabled": false}})).unwrap();
        let prev = json!({"sources": {"other": {"status": "ok"}}, "cursors": {"other": "old"}});
        util::write_json(&root.path().join("state/sync_status.json"), &prev).unwrap();
        let lock = Lock::wait(&root.path().join("state/locks/sync.lock"), 0.0).unwrap().unwrap();
        assert_eq!(run(root.path(), &wechat_opts()).unwrap()["busy"], true);
        assert_eq!(util::read_json(&root.path().join("state/sync_status.json")), prev);
        drop(lock);
        let res = run(root.path(), &wechat_opts()).unwrap();
        assert_eq!((&res["sources"]["other"]["status"], &res["cursors"]["other"], &res["sources"]["wechat"]["status"]), (&json!("ok"), &json!("old"), &json!("disabled")));
        assert!(res["sources"]["other"]["checked_at"].is_null() && res["sources"]["wechat"]["checked_at"] == res["last_sync_at"], "only synced sources are stamped");
        // Full sync (`only = "all"`) drops stale entries that are no longer in config/sources.json.
        let full = run(root.path(), &Options { only: "all".into(), lock_wait: Some(0.0) }).unwrap();
        assert!(full["sources"].get("other").is_none() && full["sources"]["wechat"]["status"] == "disabled");
    }

    #[test]
    fn a_channel_keyword_syncs_the_connections_of_that_kind_only() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work"}, {"id": "personal", "is_default": true}]));
        util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "wechat": {"enabled": false}, "connections": [
            {"id": "work-slack", "kind": "slack", "workspace": "work", "enabled": true, "config": {"env_var": "ZENO_TEST_UNSET_SLACK_KEYWORD"}},
            {"id": "work-mail", "kind": "mail", "workspace": "work", "enabled": false, "config": {"accounts": [{"id": "a", "host": "h", "username": "u@example.com", "env_var": "ZENO_TEST_UNSET"}]}},
        ]})).unwrap();
        let run = |only: &str| run(root.path(), &Options { only: only.into(), lock_wait: Some(0.0) }).unwrap();
        let res = run("slack");
        assert_eq!((&res["sources"]["work_slack"]["api_status"], res["sources"].as_object().unwrap().len(), &res["daily_increments"]["work_slack"]), (&json!("credential_missing"), 1, &json!(0)));
        assert!(run("mail")["sources"].get("work_mail_a").is_some());
        assert_eq!(run("wechat")["sources"]["wechat"]["status"], "disabled");
    }

    #[test]
    fn corrupt_state_aborts_without_rewriting() {
        let root = util::test_root();
        util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": [], "wechat": {"enabled": false}})).unwrap();
        for rel in ["state/seen_ids.json", "state/sync_status.json"] {
            let path = root.path().join(rel);
            util::atomic_write(&path, b"{not json").unwrap();
            let err = run(root.path(), &wechat_opts()).unwrap_err();
            assert!(err.contains(rel.rsplit('/').next().unwrap()) && std::fs::read(&path).unwrap() == b"{not json");
            std::fs::remove_file(&path).unwrap();
        }
        assert!(run(root.path(), &wechat_opts()).unwrap()["sources"].is_object());
    }

    #[test]
    fn domain_without_collectors_syncs_wechat_not_all() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work"}, {"id": "personal", "is_default": true}]));
        util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": [{"id": "work-feishu", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "x"}}]})).unwrap();
        assert_eq!((normalize_only(root.path(), "personal").unwrap(), normalize_only(root.path(), "work").unwrap()), ("wechat".into(), "work".into()));
        assert!(normalize_only(root.path(), "nope").is_err());
        assert_eq!((normalize_only(root.path(), "mail").unwrap(), normalize_only(root.path(), "slack").unwrap()), ("mail".into(), "slack".into()));
        // A connection id selects that connection; domains keep winning.
        assert_eq!(normalize_only(root.path(), "work-feishu").unwrap(), "work-feishu");
        util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "personal-github", "kind": "github", "workspace": "personal", "enabled": true}, {"id": "gh-2", "kind": "github", "workspace": "personal", "primary": false}]})).unwrap();
        assert_eq!((normalize_only(root.path(), "work").unwrap(), normalize_only(root.path(), "GH-2").unwrap()), ("wechat".into(), "gh-2".into()));
        assert_eq!(normalize_only(root.path(), "personal-github,GH-2").unwrap(), "personal-github,gh-2");
        for bad in ["gh-2,nope", "gh-2,all", "gh-2,"] { assert!(normalize_only(root.path(), bad).is_err(), "{bad}"); }
        // A connection named like a workspace or a channel keyword could never be synced alone: the file is refused.
        for id in ["work", "mail"] {
            util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": [{"id": id, "kind": "github", "workspace": "personal", "enabled": true}]})).unwrap();
            assert!(run(root.path(), &Options { only: id.into(), lock_wait: Some(0.0) }).unwrap_err().contains("zeno-sync --only"), "{id}");
        }
    }
}
