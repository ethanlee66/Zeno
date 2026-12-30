//! `GET|POST /api/coding-loop/config`: the console's editor for `config/events.json` → `coding_loop`. Only the
//! owner-facing keys are exposed; a save validates (no silent clamping), refuses stale `version`s and malformed
//! files, and merges the patch into the existing object so `_comment` and unexposed keys
//! (`allow_auto_detect_gates` …) survive untouched.
use crate::{
    base::{http::{Http, error_tr}, events, util::{self, Result}},
    data::records::coding_loop::{self, CodingLoopConfig},
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::Path};

/// Top-level keys of removed features: an older console may still send them (accepted, any value) and every save
/// drops them from the file; the parser ignores them when a file still holds one. `reviewer` / `max_llm_calls`: the
/// AI reviewer (removed 2026-12-15); from `enabled` on: the automatic review and rework.
const REMOVED_KEYS: &[&str] = &[
    "predispatch_timeout_secs", "reviewer", "max_llm_calls", "enabled", "mode", "domains", "exclude_domains", "repos", "max_concurrent",
    "max_fix_rounds", "budget_minutes", "gate_timeout_secs", "total_gate_timeout_secs", "notify_on_harvest",
];
/// The same for keys of `general`.
const REMOVED_GENERAL_KEYS: &[&str] = &["enabled", "domains", "exclude_domains", "auto_rework", "max_input_mb"];
/// The MB cap of `general` (range [`coding_loop::GENERAL_MB_RANGE`]).
const MAX_DELIVERY_MB: &str = "max_delivery_mb";
/// `queue` (dispatched work, `crate::work::dispatch::queue`): `max_running` within its range, `paused` boolean.
fn apply_queue(root: &Path, v: &Value, next: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let patch = v.as_object().ok_or_else(|| type_err(root, "queue", "object"))?;
    let mut q = next.get("queue").and_then(Value::as_object).cloned().unwrap_or_default();
    for (k, val) in patch {
        let key = format!("queue.{k}");
        match k.as_str() {
            "paused" => { q.insert(k.clone(), json!(val.as_bool().ok_or_else(|| type_err(root, &key, "boolean"))?)); }
            "max_running" => {
                let (lo, hi) = (crate::work::dispatch::queue::RUNNING_RANGE.0 as i64, crate::work::dispatch::queue::RUNNING_RANGE.1 as i64);
                let n = val.as_i64().filter(|_| val.is_i64() || val.is_u64()).ok_or_else(|| type_err(root, &key, "integer"))?;
                if n < lo || n > hi { return Err(range_err(root, &key, lo, hi)); }
                q.insert(k.clone(), json!(n));
            }
            _ => return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &key)])),
        }
    }
    next.insert("queue".into(), Value::Object(q));
    Ok(())
}

/// Stable hash of a subtree (object keys sorted, so key order in the file does not matter).
fn version(subtree: &Value) -> String {
    fn canon(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let sorted: BTreeMap<&String, Value> = m.iter().map(|(k, v)| (k, canon(v))).collect();
                Value::Object(sorted.into_iter().map(|(k, v)| (k.clone(), v)).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(canon).collect()),
            other => other.clone(),
        }
    }
    util::sha256(canon(subtree).to_string(), 16)
}

fn exposed(c: &CodingLoopConfig) -> Value {
    json!({
        "auto_draft_reply": c.auto_draft_reply,
        "general": c.general, "models": c.models, "models_by_runner": c.models_by_runner,
    })
}

/// `doc` is the whole `config/events.json` (`Null` when missing).
fn reply(root: &Path, doc: &Value) -> Result<Http> {
    let subtree = &doc["coding_loop"];
    let cfg = coding_loop::from_value(subtree);
    let mut limits = Map::new();
    limits.insert(format!("general.{MAX_DELIVERY_MB}"), json!({"min": coding_loop::GENERAL_MB_RANGE.0, "max": coding_loop::GENERAL_MB_RANGE.1}));
    limits.insert("queue.max_running".into(), json!({"min": crate::work::dispatch::queue::RUNNING_RANGE.0, "max": crate::work::dispatch::queue::RUNNING_RANGE.1}));
    let mut config = exposed(&cfg);
    config["queue"] = json!(crate::work::dispatch::queue::settings_from(subtree));
    Ok((200, json!({
        "ok": true, "config": config, "version": version(subtree),
        "stale_models": crate::engines::task_models::stale_keys(root, &cfg),
        "limits": limits, "queue_status": crate::work::dispatch::queue::status(root),
    })))
}

/// `GET /api/coding-loop/config`.
pub fn get_api(root: &Path) -> Result<Http> {
    match events::read_config_doc(root)? {
        Err(resp) => Ok(resp),
        Ok(doc) => reply(root, doc.as_ref().unwrap_or(&Value::Null)),
    }
}

fn type_err(root: &Path, key: &str, expected: &str) -> Http { error_tr(root, 400, "coding_loop_type", &[("key", key), ("expected", expected)]) }

fn range_err(root: &Path, key: &str, lo: i64, hi: i64) -> Http {
    error_tr(root, 400, "coding_loop_range", &[("key", key), ("min", &lo.to_string()), ("max", &hi.to_string())])
}

/// Validates the `general` sub-patch and merges it into the existing `general` object (unknown keys refused).
fn apply_general(root: &Path, v: &Value, next: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let patch = v.as_object().ok_or_else(|| type_err(root, "general", "object"))?;
    let mut g = next.get("general").and_then(Value::as_object).cloned().unwrap_or_default();
    for (gk, gv) in patch {
        let key = format!("general.{gk}");
        if gk == MAX_DELIVERY_MB {
            let (lo, hi) = (coding_loop::GENERAL_MB_RANGE.0 as i64, coding_loop::GENERAL_MB_RANGE.1 as i64);
            let n = gv.as_i64().filter(|_| gv.is_i64() || gv.is_u64()).ok_or_else(|| type_err(root, &key, "integer"))?;
            if n < lo || n > hi { return Err(range_err(root, &key, lo, hi)); }
            g.insert(gk.clone(), json!(n));
        } else if !REMOVED_GENERAL_KEYS.contains(&gk.as_str()) {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &key)]));
        }
    }
    next.insert("general".into(), Value::Object(g));
    Ok(())
}

/// Validates a model-row patch (design task-sessions.md §16) and merges it per key into `m`: `default` is `null`
/// (runner default) or `{provider, model, options?}`; `code` / `general` also accept `"runner_default"` (`null` ⇒
/// follow the global default). A provider / model the runner does not list is refused, so only live selections are
/// saved. `prefix` names the block in errors; `list` is asked for the runner's `(provider, model)` pairs only when a
/// model row is present.
fn merge_model_rows(
    root: &Path, prefix: &str, patch: &Map<String, Value>, m: &mut Map<String, Value>,
    list: &mut dyn FnMut() -> std::result::Result<Vec<(String, String)>, Http>,
) -> std::result::Result<(), Http> {
    let mut listed: Option<Vec<(String, String)>> = None;
    for (mk, mv) in patch {
        let key = format!("{prefix}.{mk}");
        let typed = mk == crate::engines::task_models::CODE || mk == crate::engines::task_models::GENERAL;
        if mk != "default" && !typed { return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &key)])); }
        if mv.is_null() { m.insert(mk.clone(), Value::Null); continue; }
        if typed && mv.as_str() == Some(coding_loop::RUNNER_DEFAULT_TOKEN) { m.insert(mk.clone(), json!(coding_loop::RUNNER_DEFAULT_TOKEN)); continue; }
        let expected = if typed { "{provider, model, options?} | \"runner_default\" | null" } else { "{provider, model, options?} | null" };
        let obj = mv.as_object().ok_or_else(|| type_err(root, &key, expected))?;
        if let Some(bad) = obj.keys().find(|k| !["provider", "model", "options"].contains(&k.as_str())) {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &format!("{key}.{bad}"))]));
        }
        let opts_ok = mv.get("options").is_none_or(|o| o.is_null() || o.as_object().is_some_and(|o| o.iter().all(|(k, v)| {
            v.as_str().is_some_and(|v| crate::data::records::runner::valid_option_token(v.trim())) && crate::data::records::runner::valid_option_token(k.trim())
        })));
        let sel = coding_loop::model_sel_from_value(mv).filter(|_| opts_ok).ok_or_else(|| type_err(root, &key, expected))?;
        if listed.is_none() { listed = Some(list()?); }
        if !crate::engines::task_models::is_available(listed.as_deref().unwrap_or_default(), &sel) {
            return Err(error_tr(root, 400, "coding_loop_model_unknown", &[("key", &key), ("provider", &sel.provider), ("model", &sel.model)]));
        }
        m.insert(mk.clone(), json!(sel));
    }
    Ok(())
}

/// The legacy flat `models` sub-patch, validated against the active runner's model list.
fn apply_models(root: &Path, v: &Value, next: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let patch = v.as_object().ok_or_else(|| type_err(root, "models", "object"))?;
    let mut m = next.get("models").and_then(Value::as_object).cloned().unwrap_or_default();
    merge_model_rows(root, "models", patch, &mut m, &mut || Ok(crate::engines::task_models::available(&crate::engines::runners::list_models(root))))?;
    next.insert("models".into(), Value::Object(m));
    Ok(())
}

/// `models_by_runner: {<runner id>: {default?, code?, general?}}`: each runner id must be registered; a missing entry
/// starts all-unset, rows merge per key like [`apply_models`] but are validated against that runner's own model list
/// (an unavailable runner refuses model rows), and every touched entry gets a fresh `updated_at`. A client echoing
/// `updated_at` back is ignored (the server stamps it).
fn apply_models_by_runner(root: &Path, v: &Value, next: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let patch = v.as_object().ok_or_else(|| type_err(root, "models_by_runner", "object"))?;
    let mut all = next.get("models_by_runner").and_then(Value::as_object).cloned().unwrap_or_default();
    for (rid, ev) in patch {
        if rid.trim() != rid || crate::engines::runners::registry::get_by_id(root, rid).is_none() {
            return Err(error_tr(root, 400, "coding_loop_unknown_runner", &[("runner", rid)]));
        }
        let prefix = format!("models_by_runner.{rid}");
        let mut rows = ev.as_object().ok_or_else(|| type_err(root, &prefix, "object"))?.clone();
        rows.remove("updated_at");
        let mut entry = all.get(rid).and_then(Value::as_object).cloned()
            .unwrap_or_else(|| ["default", crate::engines::task_models::CODE, crate::engines::task_models::GENERAL].iter().map(|k| (k.to_string(), Value::Null)).collect());
        merge_model_rows(root, &prefix, &rows, &mut entry, &mut || {
            let models = crate::engines::runners::list_models_for(root, Some(rid));
            if models["runner_available"] != true { return Err(error_tr(root, 400, "coding_loop_runner_unavailable", &[("runner", rid)])); }
            Ok(crate::engines::task_models::available(&models))
        })?;
        entry.insert("updated_at".into(), json!(util::iso_now()));
        all.insert(rid.clone(), Value::Object(entry));
    }
    next.insert("models_by_runner".into(), Value::Object(all));
    Ok(())
}

/// Validates `patch` and applies it onto `target` (the existing `coding_loop` object); errors leave it untouched.
fn apply(root: &Path, patch: &Value, target: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let Some(patch) = patch.as_object() else { return Err(error_tr(root, 400, "coding_loop_patch", &[])) };
    let mut next = target.clone();
    for (key, v) in patch {
        let k = key.as_str();
        if k == "auto_draft_reply" {
            next.insert(key.clone(), json!(v.as_bool().ok_or_else(|| type_err(root, k, "boolean"))?));
        } else if REMOVED_KEYS.contains(&k) {
            continue;
        } else if k == "queue" {
            apply_queue(root, v, &mut next)?;
        } else if k == "general" {
            apply_general(root, v, &mut next)?;
        } else if k == "models" {
            apply_models(root, v, &mut next)?;
        } else if k == "models_by_runner" {
            apply_models_by_runner(root, v, &mut next)?;
        } else {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", k)]));
        }
    }
    for k in REMOVED_KEYS { next.remove(*k); }
    if let Some(g) = next.get_mut("general").and_then(Value::as_object_mut) { for k in REMOVED_GENERAL_KEYS { g.remove(*k); } }
    *target = next;
    Ok(())
}

/// `POST /api/coding-loop/config` `{patch, version}`: 409 when `version` no longer matches the file.
pub fn save_api(root: &Path, body: &Value) -> Result<Http> {
    let lock = util::Lock::acquire(root, "events-config.lock")?;
    let current = match events::read_config_doc(root)? { Ok(d) => d, Err(resp) => return Ok(resp) };
    let current_doc = current.unwrap_or(Value::Null);
    if util::s(&body["version"]).trim() != version(&current_doc["coding_loop"]) {
        return Ok(error_tr(root, 409, "coding_loop_conflict", &[]));
    }
    let mut doc = match events::config_doc_for_write(root)? { Ok(d) => d, Err(resp) => return Ok(resp) };
    // A missing file was versioned as empty; the write then starts from the example's subtree (keeps its comments).
    let mut sub = current_doc["coding_loop"].as_object().or_else(|| doc["coding_loop"].as_object()).cloned().unwrap_or_default();
    if let Err(resp) = apply(root, &body["patch"], &mut sub) { return Ok(resp); }
    doc["coding_loop"] = Value::Object(sub);
    util::write_json(&root.join("config/events.json"), &doc)?;
    events::log(root, "Coding loop config saved from the console");
    drop(lock);
    // Un-pausing or raising `max_running` may free a slot right away.
    if body["patch"].get("queue").is_some() { crate::work::dispatch::queue::pump_async(root); }
    reply(root, &doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn env() -> (tempfile::TempDir, std::path::PathBuf) {
        let tmp = crate::base::testkit::root_with_domains(json!([{"id": "work", "label": "Work"}, {"id": "side", "label": "Side", "is_default": true}]));
        let r = fs::canonicalize(tmp.path()).unwrap();
        (tmp, r)
    }
    fn get(r: &Path) -> Value { let (code, v) = get_api(r).unwrap(); assert_eq!(code, 200, "{v}"); v }
    fn post(r: &Path, patch: Value, version: &str) -> Http { save_api(r, &json!({"patch": patch, "version": version})).unwrap() }

    #[test]
    fn get_and_save_merge_known_keys_and_keep_the_rest() {
        let (_tmp, r) = env();
        util::write_json(&r.join("config/events.json"), &json!({
            "schedules": {"x": 1}, "coding_loop": {"_comment": "keep me", "auto_draft_reply": true, "allow_auto_detect_gates": false, "custom": [1]},
        })).unwrap();
        let v = get(&r);
        assert_eq!(v["config"]["auto_draft_reply"], true);
        let (code, saved) = post(&r, json!({"auto_draft_reply": false}), v["version"].as_str().unwrap());
        assert_eq!((code, &saved["config"]["auto_draft_reply"]), (200, &json!(false)), "{saved}");
        let doc = util::read_json(&r.join("config/events.json"));
        let cl = &doc["coding_loop"];
        assert_eq!((&cl["_comment"], &cl["allow_auto_detect_gates"], &cl["custom"]), (&json!("keep me"), &json!(false), &json!([1])));
        assert_eq!((&doc["schedules"], &cl["auto_draft_reply"]), (&json!({"x": 1}), &json!(false)));
        assert!(fs::read_dir(r.join("state/backups")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("events-")));
        assert_eq!(saved["version"], get(&r)["version"]);
    }

    #[test]
    fn removed_keys_are_ignored_accepted_and_dropped() {
        let (_tmp, r) = env();
        let old = || {
            let mut cl: Map<String, Value> = REMOVED_KEYS.iter().map(|k| (k.to_string(), json!([1]))).collect();
            cl.insert("general".into(), REMOVED_GENERAL_KEYS.iter().map(|k| (k.to_string(), json!("x"))).collect::<Map<_, _>>().into());
            cl
        };
        let mut file = old();
        file["general"]["max_delivery_mb"] = json!(50);
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": file})).unwrap();
        let v = get(&r);
        for k in REMOVED_KEYS { assert!(v["config"].get(k).is_none() && v["limits"].get(k).is_none(), "{k}: {v}"); }
        assert_eq!(v["config"]["general"], json!({"max_delivery_mb": 50}));
        // An older console still saves; a save that names none of them drops them too.
        for patch in [Value::Object(old()), json!({"auto_draft_reply": true})] {
            util::write_json(&r.join("config/events.json"), &json!({"coding_loop": file})).unwrap();
            let (code, saved) = post(&r, patch.clone(), v["version"].as_str().unwrap());
            assert_eq!(code, 200, "{patch}: {saved}");
            let cl = util::read_json(&r.join("config/events.json"))["coding_loop"].clone();
            assert!(REMOVED_KEYS.iter().all(|k| cl.get(k).is_none()) && cl["general"] == json!({"max_delivery_mb": 50}), "{patch}: {cl}");
        }
    }

    #[test]
    fn stale_version_and_invalid_values_are_rejected_without_writing() {
        let (_tmp, r) = env();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_draft_reply": false}})).unwrap();
        let ver = get(&r)["version"].as_str().unwrap().to_string();
        let before = util::read_text(&r.join("config/events.json")).unwrap();
        assert_eq!(post(&r, json!({"auto_draft_reply": true}), "stale").0, 409);
        for (patch, code) in [
            (json!({"auto_draft_reply": "yes"}), "coding_loop_type"),
            (json!({"auto_mode": {"paused": true}}), "coding_loop_unknown_key"), (json!({"auto_draft": {}}), "coding_loop_unknown_key"),
            (json!([1]), "coding_loop_patch"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}");
            assert!(!body["error"].as_str().unwrap_or("").is_empty());
        }
        assert_eq!(util::read_text(&r.join("config/events.json")).unwrap(), before);
        // Key order does not change the version.
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"b": 1, "a": 2}})).unwrap();
        let v1 = get(&r)["version"].clone();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"a": 2, "b": 1}})).unwrap();
        assert_eq!(get(&r)["version"], v1);
    }

    #[test]
    fn general_section_is_exposed_validated_and_merged() {
        let (_tmp, r) = env();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_draft_reply": false, "general": {"_comment": "keep", "max_delivery_mb": 50}}})).unwrap();
        let v = get(&r);
        let g = &v["config"]["general"];
        assert_eq!(g["max_delivery_mb"], 50);
        assert_eq!(v["limits"]["general.max_delivery_mb"], json!({"min": 1, "max": 1024}));
        let before = util::read_text(&r.join("config/events.json")).unwrap();
        let ver = v["version"].as_str().unwrap().to_string();
        for (patch, code) in [
            (json!({"general": {"max_delivery_mb": 0}}), "coding_loop_range"),
            (json!({"general": {"max_delivery_mb": 2048}}), "coding_loop_range"), (json!({"general": {"max_delivery_mb": 1.5}}), "coding_loop_type"),
            (json!({"general": {"repos": []}}), "coding_loop_unknown_key"), (json!({"general": true}), "coding_loop_type"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}");
        }
        assert_eq!(util::read_text(&r.join("config/events.json")).unwrap(), before);
        let (code, saved) = post(&r, json!({"general": {"max_delivery_mb": 300}}), &ver);
        assert_eq!(code, 200, "{saved}");
        let g = &saved["config"]["general"];
        assert_eq!(g["max_delivery_mb"], 300);
        let cl = util::read_json(&r.join("config/events.json"))["coding_loop"].clone();
        assert_eq!((&cl["general"]["_comment"], &cl["auto_draft_reply"]), (&json!("keep"), &json!(false)), "unexposed general keys and siblings survive");
        assert_ne!(saved["version"].as_str().unwrap(), ver, "the version covers the general subtree");
        assert_eq!(post(&r, json!({"general": {"max_delivery_mb": 1}}), &ver).0, 409);
    }

    #[test]
    fn queue_limits_are_exposed_validated_and_merged() {
        let (_tmp, r) = env();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"queue": {"_comment": "keep", "max_running": 4, "paused": true}}})).unwrap();
        let v = get(&r);
        assert_eq!((&v["config"]["queue"], &v["limits"]["queue.max_running"]), (&json!({"max_running": 4, "paused": true}), &json!({"min": 1, "max": 10})));
        assert_eq!(v["queue_status"], json!({"waiting": 0, "running": 0}));
        let ver = v["version"].as_str().unwrap().to_string();
        for (patch, code) in [
            (json!({"queue": {"max_running": 0}}), "coding_loop_range"), (json!({"queue": {"max_running": 11}}), "coding_loop_range"), (json!({"queue": {"max_running": "3"}}), "coding_loop_type"),
            (json!({"queue": {"paused": 1}}), "coding_loop_type"), (json!({"queue": {"daily": 1}}), "coding_loop_unknown_key"), (json!({"queue": 3}), "coding_loop_type"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}");
        }
        let (code, saved) = post(&r, json!({"queue": {"paused": false}}), &ver);
        assert!(code == 200 && saved["config"]["queue"] == json!({"max_running": 4, "paused": false}), "{saved}");
        let s = crate::work::dispatch::queue::settings(&r);
        assert_eq!((s.max_running, s.paused), (4, false));
        assert_eq!(util::read_json(&r.join("config/events.json"))["coding_loop"]["queue"]["_comment"], "keep");
        assert_eq!(post(&r, json!({"queue": {"paused": true}}), &ver).0, 409, "the version covers the queue");
    }

    #[test]
    fn default_models_are_validated_against_runner_merged_cleared_and_versioned() {
        let (_tmp, r) = env();
        crate::base::testkit::fake_runner_models(&r);
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_draft_reply": false}})).unwrap();
        let v = get(&r);
        assert_eq!((&v["config"]["models"], &v["stale_models"]), (&json!({"default": null, "code": null, "general": null}), &json!([])));
        let ver = v["version"].as_str().unwrap().to_string();
        let before = util::read_text(&r.join("config/events.json")).unwrap();
        for (patch, code) in [
            (json!({"models": {"code": {"provider": "claudeAgent", "model": "claude-retired-1"}}}), "coding_loop_model_unknown"),
            (json!({"models": {"default": {"provider": "nope", "model": "gemini-4-neon"}}}), "coding_loop_model_unknown"),
            (json!({"models": {"default": "runner_default"}}), "coding_loop_type"), (json!({"models": {"general": "x"}}), "coding_loop_type"),
            (json!({"models": {"code": {"provider": "claudeAgent", "model": "claude-opus-5-5", "options": {"effort": 3}}}}), "coding_loop_type"),
            (json!({"models": {"code": {"provider": "claudeAgent", "model": "claude-opus-5-5", "extra": 1}}}), "coding_loop_unknown_key"),
            (json!({"models": {"review": null}}), "coding_loop_unknown_key"), (json!({"models": []}), "coding_loop_type"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}");
            assert!(!body["error"].as_str().unwrap_or("").is_empty());
        }
        let (status, body) = post(&r, json!({"models": {"code": {"provider": "claudeAgent", "model": "claude-retired-1"}}}), &ver);
        assert!(status == 400 && body["error"].as_str().unwrap().contains("claude-retired-1"), "readable: {body}");
        assert_eq!(util::read_text(&r.join("config/events.json")).unwrap(), before, "a refused patch writes nothing");
        let (code, saved) = post(&r, json!({"models": {"default": {"provider": "antigravity", "model": "gemini-4-neon", "options": {"thought_level": "high"}}, "code": {"provider": "claudeAgent", "model": "claude-opus-5-5"}, "general": "runner_default"}}), &ver);
        assert_eq!(code, 200, "{saved}");
        let m = &saved["config"]["models"];
        assert_eq!((&m["default"]["options"], &m["code"]["model"], &m["general"]), (&json!({"thought_level": "high"}), &json!("claude-opus-5-5"), &json!("runner_default")));
        assert_ne!(saved["version"].as_str().unwrap(), ver, "the version covers models");
        assert_eq!(post(&r, json!({"models": {"code": null}}), &ver).0, 409, "stale version");
        let (_, s2) = post(&r, json!({"models": {"code": null}}), saved["version"].as_str().unwrap());
        assert_eq!((&s2["config"]["models"]["code"], &s2["config"]["models"]["general"]), (&Value::Null, &json!("runner_default")), "null clears one row, the others merge");
        // A selection the runner stopped listing is flagged (and skipped when cards resolve).
        crate::base::testkit::set_task_models(&r, json!({"default": {"provider": "claudeAgent", "model": "claude-retired-1"}}));
        assert_eq!(get(&r)["stale_models"], json!(["default"]));
    }

    #[test]
    fn per_runner_models_are_validated_against_that_runner_merged_and_stamped() {
        let (_tmp, r) = env();
        crate::base::testkit::fake_runner_models(&r);
        // A second, unavailable external runner (its command is missing).
        let mut rt = util::read_json(&r.join("config/runtime.json"));
        rt["task_runner"]["external"]["gone"] = json!({"command": r.join("missing/runner").to_string_lossy()});
        util::write_json(&r.join("config/runtime.json"), &rt).unwrap();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"models": {"code": {"provider": "claudeAgent", "model": "claude-sonnet-5-5"}}}})).unwrap();
        let v = get(&r);
        assert_eq!((&v["config"]["models_by_runner"], &v["stale_models"]), (&json!({}), &json!([])));
        let ver = v["version"].as_str().unwrap().to_string();
        let before = util::read_text(&r.join("config/events.json")).unwrap();
        let opus = json!({"provider": "claudeAgent", "model": "claude-opus-5-5"});
        for (patch, code, needle) in [
            (json!({"models_by_runner": {"nope": {"code": null}}}), "coding_loop_unknown_runner", "nope"),
            (json!({"models_by_runner": {"external:nope": {"code": null}}}), "coding_loop_unknown_runner", "external:nope"),
            (json!({"models_by_runner": {"external:mock": {"code": {"provider": "claudeAgent", "model": "claude-retired-1"}}}}), "coding_loop_model_unknown", "models_by_runner.external:mock.code"),
            (json!({"models_by_runner": {"external:mock": {"review": null}}}), "coding_loop_unknown_key", "models_by_runner.external:mock.review"),
            (json!({"models_by_runner": {"external:mock": {"code": {"provider": "claudeAgent", "model": "claude-opus-5-5", "extra": 1}}}}), "coding_loop_unknown_key", "models_by_runner.external:mock.code.extra"),
            (json!({"models_by_runner": {"external:mock": {"default": "runner_default"}}}), "coding_loop_type", "models_by_runner.external:mock.default"),
            (json!({"models_by_runner": {"external:mock": true}}), "coding_loop_type", "models_by_runner.external:mock"),
            (json!({"models_by_runner": []}), "coding_loop_type", "models_by_runner"),
            (json!({"models_by_runner": {"external:gone": {"code": opus.clone()}}}), "coding_loop_runner_unavailable", "external:gone"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}: {body}");
            assert!(body["error"].as_str().unwrap_or("").contains(needle), "{patch}: {body}");
        }
        assert_eq!(util::read_text(&r.join("config/events.json")).unwrap(), before, "a refused patch writes nothing");

        // Null / runner_default rows need no model list: accepted for an unavailable runner and a built-in one.
        let (code, saved) = post(&r, json!({"models_by_runner": {"external:gone": {"code": "runner_default", "default": null}, "codex": {"general": "runner_default"}}}), &ver);
        assert_eq!(code, 200, "{saved}");
        let gone = &saved["config"]["models_by_runner"]["external:gone"];
        assert_eq!((&gone["default"], &gone["code"], &gone["general"]), (&Value::Null, &json!("runner_default"), &Value::Null));
        assert_eq!(saved["config"]["models_by_runner"]["codex"]["general"], "runner_default");

        // A missing entry starts all-unset; model rows are checked against that runner's list; updated_at is stamped.
        let ver = saved["version"].as_str().unwrap().to_string();
        let (code, saved) = post(&r, json!({"models_by_runner": {"external:mock": {"code": opus.clone(), "updated_at": "1999-01-01T00:00:00Z"}}}), &ver);
        assert_eq!(code, 200, "{saved}");
        let m = &saved["config"]["models_by_runner"]["external:mock"];
        assert_eq!((&m["default"], &m["code"], &m["general"]), (&Value::Null, &json!({"provider": "claudeAgent", "model": "claude-opus-5-5", "options": {}}), &Value::Null));
        let stamp = m["updated_at"].as_str().unwrap().to_string();
        assert!(chrono::DateTime::parse_from_rfc3339(&stamp).is_ok() && !stamp.starts_with("1999"), "server-stamped: {stamp}");
        let first_gone_stamp = saved["config"]["models_by_runner"]["external:gone"]["updated_at"].clone();
        assert!(first_gone_stamp.is_string());
        assert_eq!(saved["config"]["models"]["code"]["model"], "claude-sonnet-5-5", "the legacy block is untouched");

        // Per-key merge: other rows and other runners' entries survive.
        let (_, s2) = post(&r, json!({"models_by_runner": {"external:mock": {"general": "runner_default", "default": {"provider": "antigravity", "model": "gemini-4-neon", "options": {"thought_level": "high"}}}}}), saved["version"].as_str().unwrap());
        let m = &s2["config"]["models_by_runner"]["external:mock"];
        assert_eq!((&m["code"]["model"], &m["general"], &m["default"]["options"]), (&json!("claude-opus-5-5"), &json!("runner_default"), &json!({"thought_level": "high"})));
        assert_eq!(s2["config"]["models_by_runner"]["external:gone"]["updated_at"], first_gone_stamp, "untouched entries keep their stamp");
        let stored = util::read_json(&r.join("config/events.json"))["coding_loop"]["models_by_runner"]["external:mock"].clone();
        assert_eq!(stored["code"], json!({"provider": "claudeAgent", "model": "claude-opus-5-5", "options": {}}));
        assert!(stored["updated_at"].is_string());

        // stale_models follows the active runner's entry, not the (clean) legacy block.
        assert_eq!(get(&r)["stale_models"], json!([]));
        crate::base::testkit::set_runner_models(&r, "external:mock", json!({"code": {"provider": "claudeAgent", "model": "claude-retired-1"}}));
        assert_eq!(get(&r)["stale_models"], json!([crate::engines::task_models::CODE]));
    }

    #[test]
    fn malformed_file_is_refused_and_missing_file_starts_from_example() {
        let (_tmp, r) = env();
        let path = r.join("config/events.json");
        let _ = fs::remove_file(&path);
        let v = get(&r);
        assert_eq!(v["config"]["auto_draft_reply"], true);
        let (code, saved) = post(&r, json!({"auto_draft_reply": false}), v["version"].as_str().unwrap());
        assert_eq!((code, &saved["config"]["auto_draft_reply"]), (200, &json!(false)));
        let doc = util::read_json(&path);
        assert!(doc["schedules"].is_object() || doc["coding_loop"]["auto_draft_reply"] == false, "example skeleton kept");
        fs::write(&path, "{ broken").unwrap();
        assert_eq!(get_api(&r).unwrap().0, 422);
        let (code, body) = post(&r, json!({"auto_draft_reply": true}), v["version"].as_str().unwrap());
        assert_eq!((code, body["code"].as_str()), (422, Some("events_config_malformed")));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ broken");
    }
}
