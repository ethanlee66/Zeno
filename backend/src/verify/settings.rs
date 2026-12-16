//! `GET|POST /api/coding-loop/config`: the console's editor for `config/events.json` → `coding_loop`. Only the
//! owner-facing keys are exposed; a save validates (no silent clamping), refuses stale `version`s and malformed
//! files, and merges the patch into the existing object so `_comment` and unexposed keys (`mode`, gate timeouts …)
//! survive untouched. The `auto_draft` block maps to the sibling `auto_session_proposals` object
//! (triage auto-drafting of task-session cards, code and non-code alike); `version` covers both subtrees.
use super::config::{self, CodingLoopConfig, HARD_MAX_FIX_ROUNDS};
use crate::{api::{Http, error_tr}, events, projects, todos::Todos, util::{self, Result}};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::Path};

/// Integer keys the console may set, with their accepted inclusive ranges (same bounds `from_value` clamps to).
const RANGES: &[(&str, i64, i64)] = &[
    ("max_fix_rounds", 1, HARD_MAX_FIX_ROUNDS as i64), ("budget_minutes", 5, 120),
];
/// Top-level keys of removed features: an older console may still send them (accepted, any value) and every save
/// drops them from the file; the parser ignores them when a file still holds one. `reviewer` / `max_llm_calls`:
/// the zero-context AI reviewer was removed (2026-12-15); the budget is time-only.
const REMOVED_KEYS: &[&str] = &["predispatch_timeout_secs", "reviewer", "max_llm_calls"];
const BOOLS: &[&str] = &["enabled", "notify_on_harvest", "auto_draft_reply"];
/// `general` (non-code task review) keys: booleans and MB caps (range [`config::GENERAL_MB_RANGE`]).
const GENERAL_BOOLS: &[&str] = &["enabled", "auto_rework"];
const GENERAL_MB: &[&str] = &["max_input_mb", "max_delivery_mb"];
/// `auto_mode` (full-auto, design task-sessions.md §15) integer keys with their ranges. The removed daily quota keys
/// ([`crate::auto_mode::REMOVED_KEYS`]) are refused with a readable 400.
const AUTO_RANGES: &[(&str, (u64, u64))] = &[("max_running", crate::auto_mode::RUNNING_RANGE)];

/// `auto_draft` (→ `auto_session_proposals`) integer keys with their ranges (the parser's clamp bounds). The removed
/// daily-cap keys ([`crate::proposals::AUTO_SESSION_REMOVED_KEYS`]) are accepted and dropped so an older console still saves.
const DRAFT_RANGES: &[(&str, (i64, i64))] = &[("expire_days", crate::proposals::AUTO_SESSION_EXPIRE_RANGE)];
const DRAFT_BOOLS: &[&str] = &["enabled", "notify"];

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

/// Version of everything the endpoint edits: `coding_loop` plus `auto_session_proposals` (`Null` doc ⇒ missing file).
fn doc_version(doc: &Value) -> String {
    version(&json!({"coding_loop": doc["coding_loop"], "auto_session_proposals": doc["auto_session_proposals"]}))
}

/// `auto_session_proposals` as the console edits it (`domains` empty or containing `*` ⇒ `["*"]`, every domain).
fn exposed_auto_draft(v: &Value) -> Value {
    let c = crate::proposals::auto_session_from_value(v);
    let domains = if c.domains.is_empty() || c.domains.iter().any(|d| d == "*") { vec!["*".to_string()] } else { c.domains };
    json!({
        "enabled": c.enabled, "domains": domains, "exclude_domains": c.exclude_domains,
        "expire_days": c.expire_days, "notify": c.notify,
    })
}

fn exposed(c: &CodingLoopConfig) -> Value {
    json!({
        "enabled": c.enabled, "domains": c.domains, "exclude_domains": c.exclude_domains, "repos": c.repos,
        "max_fix_rounds": c.max_fix_rounds, "budget_minutes": c.budget_minutes,
        "notify_on_harvest": c.notify_on_harvest, "auto_draft_reply": c.auto_draft_reply,
        "general": c.general, "models": c.models, "models_by_runner": c.models_by_runner,
    })
}

/// Registered repositories (`projects.yaml` + collector git roots), deduplicated by canonical path, for `domain`
/// (empty / `all` ⇒ every domain). Pilot repos that are no longer registered are still listed so they can be removed.
fn repos(root: &Path, domain: &str, cfg: &CodingLoopConfig) -> Result<Vec<Value>> {
    let reg = Todos::new(root).registry()?;
    let only = match domain.trim() {
        "" | "all" | "*" => None,
        d => Some(reg.resolve(d).ok_or_else(|| format!("unknown domain: {d}"))?),
    };
    let mut rows: Vec<(String, String, Vec<String>)> = vec![];
    for (dom, list) in projects::list_by_domain(root)? {
        if only.as_ref().is_some_and(|o| *o != dom) { continue; }
        for r in list {
            let path = config::canonical_repo(&r.path);
            match rows.iter_mut().find(|row| row.0 == path) {
                Some(row) => if !row.2.contains(&dom) { row.2.push(dom.clone()) },
                None => rows.push((path, r.name, vec![dom.clone()])),
            }
        }
    }
    for p in cfg.repos.iter().flatten() {
        if !rows.iter().any(|row| &row.0 == p) {
            let name = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone());
            rows.push((p.clone(), name, vec![]));
        }
    }
    Ok(rows.into_iter().map(|(path, name, domains)| {
        let auto_rework = projects::verify_config_for(root, &path).is_some_and(|v| v.mode.as_deref() == Some("active"));
        json!({"path": path, "name": name, "domains": domains, "auto_rework": auto_rework})
    }).collect())
}

/// `doc` is the whole `config/events.json` (`Null` when missing).
fn reply(root: &Path, doc: &Value, domain: &str) -> Result<Http> {
    let subtree = &doc["coding_loop"];
    let cfg = config::from_value(subtree);
    let mut limits: Map<String, Value> = RANGES.iter().map(|(k, lo, hi)| (k.to_string(), json!({"min": lo, "max": hi}))).collect();
    for k in GENERAL_MB { limits.insert(format!("general.{k}"), json!({"min": config::GENERAL_MB_RANGE.0, "max": config::GENERAL_MB_RANGE.1})); }
    for (k, (lo, hi)) in AUTO_RANGES { limits.insert(format!("auto_mode.{k}"), json!({"min": lo, "max": hi})); }
    for (k, (lo, hi)) in DRAFT_RANGES { limits.insert(format!("auto_draft.{k}"), json!({"min": lo, "max": hi})); }
    let mut config = exposed(&cfg);
    config["auto_mode"] = json!(crate::auto_mode::from_value(&subtree["auto_mode"]));
    config["auto_draft"] = exposed_auto_draft(&doc["auto_session_proposals"]);
    Ok((200, json!({
        "ok": true, "config": config, "version": doc_version(doc),
        "stale_models": crate::task_models::stale_keys(root, &cfg),
        "limits": limits, "repos": repos(root, domain, &cfg)?, "auto_status": crate::auto_mode::status(root),
    })))
}

/// `GET /api/coding-loop/config?domain=`.
pub fn get_api(root: &Path, domain: &str) -> Result<Http> {
    match events::read_config_doc(root)? {
        Err(resp) => Ok(resp),
        Ok(doc) => reply(root, doc.as_ref().unwrap_or(&Value::Null), domain),
    }
}

fn type_err(root: &Path, key: &str, expected: &str) -> Http { error_tr(root, 400, "coding_loop_type", &[("key", key), ("expected", expected)]) }

/// Domain list: ids resolved through the registry (labels / aliases accepted), `*` only where `wildcard`.
fn domain_list(root: &Path, key: &str, v: &Value, wildcard: bool) -> std::result::Result<Vec<String>, Http> {
    let reg = Todos::new(root).registry().map_err(|e| crate::api::error(500, e))?;
    let mut out: Vec<String> = vec![];
    for item in v.as_array().ok_or_else(|| type_err(root, key, "string[]"))? {
        let raw = item.as_str().ok_or_else(|| type_err(root, key, "string[]"))?.trim();
        let id = if wildcard && raw == "*" { "*".to_string() } else {
            reg.resolve(raw).ok_or_else(|| error_tr(root, 400, "coding_loop_unknown_domain", &[("domain", raw)]))?
        };
        if !out.contains(&id) { out.push(id); }
    }
    if out.iter().any(|d| d == "*") { out = vec!["*".into()]; }
    Ok(out)
}

fn range_err(root: &Path, key: &str, lo: i64, hi: i64) -> Http {
    error_tr(root, 400, "coding_loop_range", &[("key", key), ("min", &lo.to_string()), ("max", &hi.to_string())])
}

/// Validates the `general` sub-patch and merges it into the existing `general` object (unknown keys refused).
fn apply_general(root: &Path, v: &Value, next: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let patch = v.as_object().ok_or_else(|| type_err(root, "general", "object"))?;
    let mut g = next.get("general").and_then(Value::as_object).cloned().unwrap_or_default();
    for (gk, gv) in patch {
        let key = format!("general.{gk}");
        if GENERAL_BOOLS.contains(&gk.as_str()) {
            g.insert(gk.clone(), json!(gv.as_bool().ok_or_else(|| type_err(root, &key, "boolean"))?));
        } else if GENERAL_MB.contains(&gk.as_str()) {
            let (lo, hi) = (config::GENERAL_MB_RANGE.0 as i64, config::GENERAL_MB_RANGE.1 as i64);
            let n = gv.as_i64().filter(|_| gv.is_i64() || gv.is_u64()).ok_or_else(|| type_err(root, &key, "integer"))?;
            if n < lo || n > hi { return Err(range_err(root, &key, lo, hi)); }
            g.insert(gk.clone(), json!(n));
        } else if gk == "domains" || gk == "exclude_domains" {
            g.insert(gk.clone(), json!(domain_list(root, &key, gv, gk == "domains")?));
        } else {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &key)]));
        }
    }
    next.insert("general".into(), Value::Object(g));
    Ok(())
}

/// Validates the `auto_mode` sub-patch and merges it: `domains` entries (`{domain: "manual" | "auto"}`, ids resolved
/// through the registry) are merged per domain; counters within their ranges; `paused` boolean.
fn apply_auto_mode(root: &Path, v: &Value, next: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let patch = v.as_object().ok_or_else(|| type_err(root, "auto_mode", "object"))?;
    let mut a = next.get("auto_mode").and_then(Value::as_object).cloned().unwrap_or_default();
    for (ak, av) in patch {
        let key = format!("auto_mode.{ak}");
        if crate::auto_mode::REMOVED_KEYS.contains(&ak.as_str()) {
            return Err(error_tr(root, 400, "auto_mode_removed_key", &[("key", &key)]));
        } else if ak == "paused" {
            a.insert(ak.clone(), json!(av.as_bool().ok_or_else(|| type_err(root, &key, "boolean"))?));
        } else if let Some((_, (lo, hi))) = AUTO_RANGES.iter().find(|(name, _)| name == ak) {
            let n = av.as_i64().filter(|_| av.is_i64() || av.is_u64()).ok_or_else(|| type_err(root, &key, "integer"))?;
            if n < *lo as i64 || n > *hi as i64 { return Err(range_err(root, &key, *lo as i64, *hi as i64)); }
            a.insert(ak.clone(), json!(n));
        } else if ak == "domains" {
            let reg = Todos::new(root).registry().map_err(|e| crate::api::error(500, e))?;
            let mut doms = a.get("domains").and_then(Value::as_object).cloned().unwrap_or_default();
            for (raw, mode) in av.as_object().ok_or_else(|| type_err(root, &key, "object"))? {
                let id = reg.resolve(raw.trim()).ok_or_else(|| error_tr(root, 400, "coding_loop_unknown_domain", &[("domain", raw.trim())]))?;
                let m = mode.as_str().map(str::trim).filter(|m| [crate::auto_mode::MANUAL, crate::auto_mode::AUTO].contains(m))
                    .ok_or_else(|| error_tr(root, 400, "auto_mode_value", &[("key", &format!("{key}.{id}"))]))?;
                doms.insert(id, json!(m));
            }
            a.insert("domains".into(), Value::Object(doms));
        } else {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &key)]));
        }
    }
    // Any accepted auto_mode save drops the removed quota keys a pre-correction file may still hold.
    for k in crate::auto_mode::REMOVED_KEYS { a.remove(*k); }
    next.insert("auto_mode".into(), Value::Object(a));
    Ok(())
}

/// Validates the `auto_draft` patch and merges it into `target` (the existing `auto_session_proposals` object): booleans,
/// counters within the parser's bounds, `domains` (`*` allowed) and `exclude_domains` resolved through the registry.
/// The removed daily-cap keys are accepted (any value) and dropped from the file.
fn apply_auto_draft(root: &Path, v: &Value, target: &mut Map<String, Value>) -> std::result::Result<(), Http> {
    let patch = v.as_object().ok_or_else(|| type_err(root, "auto_draft", "object"))?;
    let mut next = target.clone();
    for (dk, dv) in patch {
        let key = format!("auto_draft.{dk}");
        if crate::proposals::AUTO_SESSION_REMOVED_KEYS.contains(&dk.as_str()) {
            continue;
        } else if DRAFT_BOOLS.contains(&dk.as_str()) {
            next.insert(dk.clone(), json!(dv.as_bool().ok_or_else(|| type_err(root, &key, "boolean"))?));
        } else if let Some((_, (lo, hi))) = DRAFT_RANGES.iter().find(|(name, _)| name == dk) {
            let n = dv.as_i64().filter(|_| dv.is_i64() || dv.is_u64()).ok_or_else(|| type_err(root, &key, "integer"))?;
            if n < *lo || n > *hi { return Err(range_err(root, &key, *lo, *hi)); }
            next.insert(dk.clone(), json!(n));
        } else if dk == "domains" || dk == "exclude_domains" {
            next.insert(dk.clone(), json!(domain_list(root, &key, dv, dk == "domains")?));
        } else {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &key)]));
        }
    }
    for k in crate::proposals::AUTO_SESSION_REMOVED_KEYS { next.remove(*k); }
    *target = next;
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
        let typed = mk == crate::task_models::CODE || mk == crate::task_models::GENERAL;
        if mk != "default" && !typed { return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &key)])); }
        if mv.is_null() { m.insert(mk.clone(), Value::Null); continue; }
        if typed && mv.as_str() == Some(config::RUNNER_DEFAULT_TOKEN) { m.insert(mk.clone(), json!(config::RUNNER_DEFAULT_TOKEN)); continue; }
        let expected = if typed { "{provider, model, options?} | \"runner_default\" | null" } else { "{provider, model, options?} | null" };
        let obj = mv.as_object().ok_or_else(|| type_err(root, &key, expected))?;
        if let Some(bad) = obj.keys().find(|k| !["provider", "model", "options"].contains(&k.as_str())) {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", &format!("{key}.{bad}"))]));
        }
        let opts_ok = mv.get("options").is_none_or(|o| o.is_null() || o.as_object().is_some_and(|o| o.iter().all(|(k, v)| {
            v.as_str().is_some_and(|v| crate::runners::valid_option_token(v.trim())) && crate::runners::valid_option_token(k.trim())
        })));
        let sel = config::model_sel_from_value(mv).filter(|_| opts_ok).ok_or_else(|| type_err(root, &key, expected))?;
        if listed.is_none() { listed = Some(list()?); }
        if !crate::task_models::is_available(listed.as_deref().unwrap_or_default(), &sel) {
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
    merge_model_rows(root, "models", patch, &mut m, &mut || Ok(crate::task_models::available(&crate::runners::list_models(root))))?;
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
        if rid.trim() != rid || crate::runners::registry::get_by_id(root, rid).is_none() {
            return Err(error_tr(root, 400, "coding_loop_unknown_runner", &[("runner", rid)]));
        }
        let prefix = format!("models_by_runner.{rid}");
        let mut rows = ev.as_object().ok_or_else(|| type_err(root, &prefix, "object"))?.clone();
        rows.remove("updated_at");
        let mut entry = all.get(rid).and_then(Value::as_object).cloned()
            .unwrap_or_else(|| ["default", crate::task_models::CODE, crate::task_models::GENERAL].iter().map(|k| (k.to_string(), Value::Null)).collect());
        merge_model_rows(root, &prefix, &rows, &mut entry, &mut || {
            let models = crate::runners::list_models_for(root, Some(rid));
            if models["runner_available"] != true { return Err(error_tr(root, 400, "coding_loop_runner_unavailable", &[("runner", rid)])); }
            Ok(crate::task_models::available(&models))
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
        if BOOLS.contains(&k) {
            next.insert(key.clone(), json!(v.as_bool().ok_or_else(|| type_err(root, k, "boolean"))?));
        } else if let Some((_, lo, hi)) = RANGES.iter().find(|(name, ..)| *name == k) {
            let n = v.as_i64().filter(|_| v.is_i64() || v.is_u64()).ok_or_else(|| type_err(root, k, "integer"))?;
            if n < *lo || n > *hi { return Err(range_err(root, k, *lo, *hi)); }
            next.insert(key.clone(), json!(n));
        } else if REMOVED_KEYS.contains(&k) {
            continue;
        } else if k == "domains" || k == "exclude_domains" {
            next.insert(key.clone(), json!(domain_list(root, k, v, k == "domains")?));
        } else if k == "repos" {
            if v.is_null() { next.remove("repos"); continue; }
            let mut out: Vec<String> = vec![];
            for item in v.as_array().ok_or_else(|| type_err(root, k, "string[] | null"))? {
                let raw = item.as_str().ok_or_else(|| type_err(root, k, "string[] | null"))?.trim();
                if !util::expand(raw).is_absolute() { return Err(error_tr(root, 400, "coding_loop_repo_path", &[("path", raw)])); }
                let p = config::canonical_repo(raw);
                if !out.contains(&p) { out.push(p); }
            }
            next.insert(key.clone(), json!(out));
        } else if k == "general" {
            apply_general(root, v, &mut next)?;
        } else if k == "auto_mode" {
            apply_auto_mode(root, v, &mut next)?;
        } else if k == "models" {
            apply_models(root, v, &mut next)?;
        } else if k == "models_by_runner" {
            apply_models_by_runner(root, v, &mut next)?;
        } else {
            return Err(error_tr(root, 400, "coding_loop_unknown_key", &[("key", k)]));
        }
    }
    for k in REMOVED_KEYS { next.remove(*k); }
    *target = next;
    Ok(())
}

/// `POST /api/coding-loop/config` `{patch, version}`: 409 when `version` no longer matches the file.
pub fn save_api(root: &Path, body: &Value) -> Result<Http> {
    let lock = util::Lock::acquire(root, "events-config.lock")?;
    let current = match events::read_config_doc(root)? { Ok(d) => d, Err(resp) => return Ok(resp) };
    let current_doc = current.unwrap_or(Value::Null);
    if util::s(&body["version"]).trim() != doc_version(&current_doc) {
        return Ok(error_tr(root, 409, "coding_loop_conflict", &[]));
    }
    // `auto_draft` targets the sibling `auto_session_proposals`; the rest of the patch is `coding_loop`.
    let mut patch = body["patch"].clone();
    let draft_patch = patch.as_object_mut().and_then(|p| p.remove("auto_draft"));
    let mut doc = match events::config_doc_for_write(root)? { Ok(d) => d, Err(resp) => return Ok(resp) };
    // A missing file was versioned as empty; the write then starts from the example's subtrees (keeps their comments).
    let existing = |key: &str| current_doc[key].as_object().cloned().or_else(|| doc[key].as_object().cloned()).unwrap_or_default();
    let mut sub = existing("coding_loop");
    let mut draft = existing("auto_session_proposals");
    if let Err(resp) = apply(root, &patch, &mut sub) { return Ok(resp); }
    if let Some(dp) = &draft_patch {
        if let Err(resp) = apply_auto_draft(root, dp, &mut draft) { return Ok(resp); }
        doc["auto_session_proposals"] = Value::Object(draft);
    }
    doc["coding_loop"] = Value::Object(sub);
    util::write_json(&root.join("config/events.json"), &doc)?;
    events::log(root, "Coding loop config saved from the console");
    drop(lock);
    // Un-pausing or raising `max_running` may free a slot for the auto queue right away.
    if body["patch"].get("auto_mode").is_some() { crate::auto_mode::pump(root); }
    reply(root, &doc, util::s(&body["domain"]).as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn env() -> (tempfile::TempDir, std::path::PathBuf) {
        let tmp = crate::testkit::root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
        let r = fs::canonicalize(tmp.path()).unwrap();
        (tmp, r)
    }
    fn get(r: &Path) -> Value { let (code, v) = get_api(r, "").unwrap(); assert_eq!(code, 200, "{v}"); v }
    fn post(r: &Path, patch: Value, version: &str) -> Http { save_api(r, &json!({"patch": patch, "version": version})).unwrap() }

    #[test]
    fn get_and_save_merge_known_keys_and_keep_the_rest() {
        let (_tmp, r) = env();
        let repo = r.join("svc");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(r.join("config/projects.yaml"), format!("domains:\n  work:\n    active_projects:\n      - name: \"svc\"\n        path: \"{}\"\n        verify:\n          mode: \"active\"\n", repo.display())).unwrap();
        util::write_json(&r.join("config/events.json"), &json!({
            "schedules": {"x": 1}, "coding_loop": {"_comment": "keep me", "enabled": false, "mode": "advisory", "custom": [1],
                "gate_timeout_secs": 99},
        })).unwrap();
        let v = get(&r);
        assert_eq!((&v["config"]["repos"], &v["limits"]["max_fix_rounds"]["max"]), (&Value::Null, &json!(3)));
        let row = &v["repos"][0];
        assert_eq!((&row["name"], &row["domains"], &row["auto_rework"]), (&json!("svc"), &json!(["work"]), &json!(true)));
        assert_eq!(get_api(&r, "side").unwrap().1["repos"], json!([]), "domain filter");

        let (code, saved) = post(&r, json!({"enabled": true, "domains": ["Work"], "exclude_domains": [], "repos": [format!("{}/", repo.display())],
            "max_fix_rounds": 3, "notify_on_harvest": true}), v["version"].as_str().unwrap());
        assert_eq!(code, 200, "{saved}");
        assert_eq!((&saved["config"]["domains"], &saved["config"]["repos"]), (&json!(["work"]), &json!([repo.to_string_lossy()])));
        let doc = util::read_json(&r.join("config/events.json"));
        let cl = &doc["coding_loop"];
        assert_eq!((&cl["_comment"], &cl["mode"], &cl["custom"], &cl["gate_timeout_secs"]), (&json!("keep me"), &json!("advisory"), &json!([1]), &json!(99)));
        assert_eq!((&doc["schedules"], &cl["enabled"], &cl["max_fix_rounds"]), (&json!({"x": 1}), &json!(true), &json!(3)));
        assert!(fs::read_dir(r.join("state/backups")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("events-")));
        assert_eq!(saved["version"], get(&r)["version"]);

        // `repos: null` removes the key (⇒ every repo); `[]` keeps it as "none".
        let (_, s2) = post(&r, json!({"repos": []}), saved["version"].as_str().unwrap());
        assert_eq!(s2["config"]["repos"], json!([]));
        let (_, s3) = post(&r, json!({"repos": null}), s2["version"].as_str().unwrap());
        assert!(s3["config"]["repos"].is_null() && util::read_json(&r.join("config/events.json"))["coding_loop"].get("repos").is_none());
    }

    #[test]
    fn removed_predispatch_timeout_is_ignored_accepted_and_dropped() {
        let (_tmp, r) = env();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"enabled": false, "predispatch_timeout_secs": 90}})).unwrap();
        let v = get(&r);
        assert!(v["config"].get("predispatch_timeout_secs").is_none() && v["limits"].get("predispatch_timeout_secs").is_none(), "{v}");
        let (code, saved) = post(&r, json!({"enabled": true, "predispatch_timeout_secs": 60}), v["version"].as_str().unwrap());
        assert_eq!(code, 200, "an older console still saves: {saved}");
        let cl = util::read_json(&r.join("config/events.json"))["coding_loop"].clone();
        assert!(cl["enabled"] == true && cl.get("predispatch_timeout_secs").is_none(), "a save drops the removed key: {cl}");
    }

    #[test]
    fn removed_reviewer_and_llm_budget_are_ignored_accepted_and_dropped() {
        let (_tmp, r) = env();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"enabled": false, "max_llm_calls": 6,
            "reviewer": {"engine": "readonly", "model": "m1", "effort": "medium"}, "budget_minutes": 30}})).unwrap();
        let v = get(&r);
        for k in ["reviewer", "max_llm_calls"] {
            assert!(v["config"].get(k).is_none() && v["limits"].get(k).is_none(), "{k}: {v}");
        }
        assert!(v.get("efforts").is_none() && v["config"]["budget_minutes"] == 30, "{v}");
        let (code, saved) = post(&r, json!({"enabled": true, "max_llm_calls": 2.5, "reviewer": {"effort": "max", "engine": "x"}}), v["version"].as_str().unwrap());
        assert_eq!(code, 200, "an older console still saves: {saved}");
        let cl = util::read_json(&r.join("config/events.json"))["coding_loop"].clone();
        assert!(cl["enabled"] == true && cl["budget_minutes"] == 30 && cl.get("reviewer").is_none() && cl.get("max_llm_calls").is_none(), "a save drops the removed keys: {cl}");
    }

    #[test]
    fn stale_version_and_invalid_values_are_rejected_without_writing() {
        let (_tmp, r) = env();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"enabled": false}})).unwrap();
        let ver = get(&r)["version"].as_str().unwrap().to_string();
        let before = util::read_text(&r.join("config/events.json")).unwrap();
        assert_eq!(post(&r, json!({"enabled": true}), "stale").0, 409);
        for (patch, code) in [
            (json!({"max_fix_rounds": 9}), "coding_loop_range"), (json!({"budget_minutes": 1}), "coding_loop_range"),
            (json!({"budget_minutes": 2.5}), "coding_loop_type"), (json!({"enabled": "yes"}), "coding_loop_type"),
            (json!({"domains": ["nope"]}), "coding_loop_unknown_domain"), (json!({"exclude_domains": ["*"]}), "coding_loop_unknown_domain"),
            (json!({"mode": "active"}), "coding_loop_unknown_key"), (json!({"repos": ["relative/path"]}), "coding_loop_repo_path"),
            (json!({"repos": "all"}), "coding_loop_type"), (json!([1]), "coding_loop_patch"),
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
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"enabled": true, "general": {"_comment": "keep", "max_input_mb": 50}}})).unwrap();
        let v = get(&r);
        let g = &v["config"]["general"];
        assert_eq!((&g["enabled"], &g["auto_rework"], &g["domains"], &g["max_input_mb"], &g["max_delivery_mb"]), (&json!(false), &json!(false), &json!(["*"]), &json!(50), &json!(200)));
        assert_eq!(v["limits"]["general.max_delivery_mb"], json!({"min": 1, "max": 1024}));
        let before = util::read_text(&r.join("config/events.json")).unwrap();
        let ver = v["version"].as_str().unwrap().to_string();
        for (patch, code) in [
            (json!({"general": {"enabled": "yes"}}), "coding_loop_type"), (json!({"general": {"max_input_mb": 0}}), "coding_loop_range"),
            (json!({"general": {"max_delivery_mb": 2048}}), "coding_loop_range"), (json!({"general": {"max_input_mb": 1.5}}), "coding_loop_type"),
            (json!({"general": {"domains": ["nope"]}}), "coding_loop_unknown_domain"), (json!({"general": {"exclude_domains": ["*"]}}), "coding_loop_unknown_domain"),
            (json!({"general": {"repos": []}}), "coding_loop_unknown_key"), (json!({"general": true}), "coding_loop_type"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}");
        }
        assert_eq!(util::read_text(&r.join("config/events.json")).unwrap(), before);
        let (code, saved) = post(&r, json!({"general": {"enabled": true, "auto_rework": true, "domains": ["Work"], "max_delivery_mb": 300}}), &ver);
        assert_eq!(code, 200, "{saved}");
        let g = &saved["config"]["general"];
        assert_eq!((&g["enabled"], &g["auto_rework"], &g["domains"], &g["max_input_mb"], &g["max_delivery_mb"]), (&json!(true), &json!(true), &json!(["work"]), &json!(50), &json!(300)));
        let cl = util::read_json(&r.join("config/events.json"))["coding_loop"].clone();
        assert_eq!((&cl["general"]["_comment"], &cl["enabled"]), (&json!("keep"), &json!(true)), "unexposed general keys and siblings survive");
        assert_ne!(saved["version"].as_str().unwrap(), ver, "the version covers the general subtree");
        assert_eq!(post(&r, json!({"general": {"enabled": false}}), &ver).0, 409);
        assert!(config::general_enabled_for(&r, "work") && !config::general_enabled_for(&r, "side"));
    }

    #[test]
    fn auto_mode_is_exposed_validated_merged_and_versioned() {
        let (_tmp, r) = env();
        // A pre-correction file still holding the removed daily quota keys: read, ignored, not exposed.
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_mode": {"_comment": "keep", "domains": {"side": "auto"}, "daily_cards": 1, "daily_groups": 1}}})).unwrap();
        let v = get(&r);
        let a = &v["config"]["auto_mode"];
        assert_eq!((&a["domains"], &a["max_running"], &a["paused"]), (&json!({"side": "auto"}), &json!(3), &json!(false)));
        assert!(a.get("daily_cards").is_none() && a.get("daily_groups").is_none(), "{a}");
        assert_eq!(v["limits"]["auto_mode.max_running"], json!({"min": 1, "max": 10}));
        assert!(v["limits"].get("auto_mode.daily_cards").is_none() && v["auto_status"].get("today").is_none());
        assert!(v["auto_status"]["queued"] == 0 && v["auto_status"]["running"] == 0, "{}", v["auto_status"]);
        let before = util::read_text(&r.join("config/events.json")).unwrap();
        let ver = v["version"].as_str().unwrap().to_string();
        for (patch, code) in [
            (json!({"auto_mode": {"daily_cards": 3}}), "auto_mode_removed_key"), (json!({"auto_mode": {"max_running": 2, "daily_groups": 3}}), "auto_mode_removed_key"),
            (json!({"auto_mode": {"max_running": 0}}), "coding_loop_range"), (json!({"auto_mode": {"max_running": 11}}), "coding_loop_range"), (json!({"auto_mode": {"max_running": 2.5}}), "coding_loop_type"),
            (json!({"auto_mode": {"paused": "yes"}}), "coding_loop_type"), (json!({"auto_mode": {"domains": {"nope": "auto"}}}), "coding_loop_unknown_domain"),
            (json!({"auto_mode": {"domains": {"work": "always"}}}), "auto_mode_value"), (json!({"auto_mode": {"domains": ["work"]}}), "coding_loop_type"),
            (json!({"auto_mode": {"budget": 1}}), "coding_loop_unknown_key"), (json!({"auto_mode": true}), "coding_loop_type"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}");
            assert!(!body["error"].as_str().unwrap_or("").is_empty());
        }
        assert_eq!(util::read_text(&r.join("config/events.json")).unwrap(), before, "a refused patch writes nothing");
        let (status, body) = post(&r, json!({"auto_mode": {"daily_cards": 3}}), &ver);
        let msg = body["error"].as_str().unwrap();
        assert!(status == 400 && msg.contains("auto_mode.daily_cards") && msg.contains("max_running"), "readable: {body}");
        let (code, saved) = post(&r, json!({"auto_mode": {"domains": {"Work": "auto"}, "max_running": 1, "paused": true}}), &ver);
        assert_eq!(code, 200, "{saved}");
        let a = &saved["config"]["auto_mode"];
        assert_eq!((&a["domains"], &a["max_running"], &a["paused"]), (&json!({"side": "auto", "work": "auto"}), &json!(1), &json!(true)), "labels resolve, entries merge per domain");
        let stored = util::read_json(&r.join("config/events.json"))["coding_loop"]["auto_mode"].clone();
        assert_eq!(stored["_comment"], "keep");
        assert!(stored.get("daily_cards").is_none() && stored.get("daily_groups").is_none(), "a save drops the removed keys: {stored}");
        assert_ne!(saved["version"].as_str().unwrap(), ver, "the version covers auto_mode");
        assert_eq!(post(&r, json!({"auto_mode": {"paused": false}}), &ver).0, 409, "stale version");
        let (_, s2) = post(&r, json!({"auto_mode": {"domains": {"side": "manual"}}}), saved["version"].as_str().unwrap());
        assert_eq!(s2["config"]["auto_mode"]["domains"], json!({"side": "manual", "work": "auto"}));
        let cfg = crate::auto_mode::load(&r);
        assert!(cfg.is_auto("work") && !cfg.is_auto("side") && cfg.paused);
    }

    #[test]
    fn default_models_are_validated_against_runner_merged_cleared_and_versioned() {
        let (_tmp, r) = env();
        crate::testkit::fake_runner_models(&r);
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"enabled": false}})).unwrap();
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
        crate::testkit::set_task_models(&r, json!({"default": {"provider": "claudeAgent", "model": "claude-retired-1"}}));
        assert_eq!(get(&r)["stale_models"], json!(["default"]));
    }

    #[test]
    fn per_runner_models_are_validated_against_that_runner_merged_and_stamped() {
        let (_tmp, r) = env();
        crate::testkit::fake_runner_models(&r);
        // A second, unavailable external runner (its command is missing).
        let mut rt = util::read_json(&r.join("config/runtime.json"));
        rt["task_runner"]["external"]["gone"] = json!({"command": r.join("missing/runner").to_string_lossy()});
        util::write_json(&r.join("config/runtime.json"), &rt).unwrap();
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"enabled": false, "models": {"code": {"provider": "claudeAgent", "model": "claude-sonnet-5-5"}}}})).unwrap();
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
        crate::testkit::set_runner_models(&r, "external:mock", json!({"code": {"provider": "claudeAgent", "model": "claude-retired-1"}}));
        assert_eq!(get(&r)["stale_models"], json!([crate::task_models::CODE]));
    }

    #[test]
    fn auto_draft_maps_to_auto_session_proposals_validated_merged_and_versioned() {
        let (_tmp, r) = env();
        let path = r.join("config/events.json");
        util::write_json(&path, &json!({"coding_loop": {"enabled": false},
            "auto_session_proposals": {"_comment": "keep", "enabled": true, "domains": [], "custom": [1], "max_general_per_day": 80}})).unwrap();
        let v = get(&r);
        assert_eq!(v["config"]["auto_draft"], json!({"enabled": true, "domains": ["*"], "exclude_domains": [], "expire_days": 7, "notify": true}),
            "defaults, `[]` ⇒ every domain, the removed daily caps are not returned");
        assert_eq!((&v["limits"]["auto_draft.max_per_day"], &v["limits"]["auto_draft.expire_days"]), (&Value::Null, &json!({"min": 0, "max": 365})));
        let ver = v["version"].as_str().unwrap().to_string();
        let before = util::read_text(&path).unwrap();
        for (patch, code) in [
            (json!({"auto_draft": {"expire_days": 366}}), "coding_loop_range"), (json!({"auto_draft": {"expire_days": 1.5}}), "coding_loop_type"),
            (json!({"auto_draft": {"expire_days": "3"}}), "coding_loop_type"), (json!({"auto_draft": {"enabled": "yes"}}), "coding_loop_type"),
            (json!({"auto_draft": {"notify": 1}}), "coding_loop_type"), (json!({"auto_draft": {"domains": ["nope"]}}), "coding_loop_unknown_domain"),
            (json!({"auto_draft": {"exclude_domains": ["*"]}}), "coding_loop_unknown_domain"), (json!({"auto_draft": {"domains": "work"}}), "coding_loop_type"),
            (json!({"auto_draft": {"custom": 2}}), "coding_loop_unknown_key"), (json!({"auto_draft": true}), "coding_loop_type"),
            // A valid coding_loop key next to an invalid auto_draft one writes nothing either.
            (json!({"enabled": true, "auto_draft": {"expire_days": 999}}), "coding_loop_range"),
        ] {
            let (status, body) = post(&r, patch.clone(), &ver);
            assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{patch}");
            assert!(!body["error"].as_str().unwrap_or("").is_empty());
        }
        let (_, body) = post(&r, json!({"auto_draft": {"expire_days": 400}}), &ver);
        assert!(body["error"].as_str().unwrap().contains("auto_draft.expire_days"), "readable: {body}");
        assert_eq!(util::read_text(&path).unwrap(), before, "a refused patch writes nothing");

        // An older console still sends the removed daily caps (any value): accepted, then dropped from the file.
        let (code, saved) = post(&r, json!({"auto_draft": {"enabled": false, "domains": ["Work"], "exclude_domains": ["side"], "max_per_day": 99,
            "max_general_per_day": "3", "expire_days": 0, "notify": false}}), &ver);
        assert_eq!(code, 200, "{saved}");
        assert_eq!(saved["config"]["auto_draft"], json!({"enabled": false, "domains": ["work"], "exclude_domains": ["side"], "expire_days": 0, "notify": false}));
        let doc = util::read_json(&path);
        let at = &doc["auto_session_proposals"];
        assert_eq!((&at["_comment"], &at["custom"], &doc["coding_loop"]), (&json!("keep"), &json!([1]), &json!({"enabled": false})), "unexposed keys and coding_loop survive");
        assert!(at.get("max_per_day").is_none() && at.get("max_general_per_day").is_none(), "removed keys dropped: {at}");
        assert_ne!(saved["version"].as_str().unwrap(), ver, "the version covers auto_session_proposals");
        assert_eq!(post(&r, json!({"auto_draft": {"enabled": true}}), &ver).0, 409, "stale version");
        let cur = saved["version"].as_str().unwrap().to_string();
        // A hand edit of only `auto_session_proposals` also invalidates the console's version.
        let mut doc = util::read_json(&path);
        doc["auto_session_proposals"]["max_per_day"] = json!(4);
        util::write_json(&path, &doc).unwrap();
        assert_eq!(post(&r, json!({"enabled": true}), &cur).0, 409);
        // `*` collapses the list; a coding_loop-only patch leaves auto_session_proposals untouched.
        let (_, s2) = post(&r, json!({"auto_draft": {"domains": ["work", "*"]}}), get(&r)["version"].as_str().unwrap());
        assert_eq!(s2["config"]["auto_draft"]["domains"], json!(["*"]));
        let at_before = util::read_json(&path)["auto_session_proposals"].clone();
        let (code, _) = post(&r, json!({"enabled": true}), s2["version"].as_str().unwrap());
        assert_eq!((code, &util::read_json(&path)["auto_session_proposals"]), (200, &at_before));
        let cfg = crate::proposals::auto_session_config(&r);
        assert!(!cfg.enabled && cfg.expire_days == 0 && cfg.exclude_domains == ["side"]);
    }

    #[test]
    fn malformed_file_is_refused_and_missing_file_starts_from_example() {
        let (_tmp, r) = env();
        let path = r.join("config/events.json");
        let _ = fs::remove_file(&path);
        let v = get(&r);
        assert_eq!(v["config"]["enabled"], false);
        let (code, saved) = post(&r, json!({"enabled": true}), v["version"].as_str().unwrap());
        assert_eq!((code, &saved["config"]["enabled"]), (200, &json!(true)));
        let doc = util::read_json(&path);
        assert!(doc["schedules"].is_object() || doc["coding_loop"]["enabled"] == true, "example skeleton kept");
        fs::write(&path, "{ broken").unwrap();
        assert_eq!(get_api(&r, "").unwrap().0, 422);
        let (code, body) = post(&r, json!({"enabled": false}), v["version"].as_str().unwrap());
        assert_eq!((code, body["code"].as_str()), (422, Some("events_config_malformed")));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ broken");
    }
}
