//! Which engine and model answer a chat, and whether that choice is allowed.
use super::EnginePref;
use crate::{
    base::{events::redact, http::Http, util::{self, Result, s}},
    data::records::{coding_loop::{ModelSel, model_sel_from_value}, task::SESSION_DIR},
    engines::{
        brain::{self, fast, providers::{self, agy}},
        runners::{self, ModelCatalog, external::external_entries, registry}, task_models,
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub(super) const ENGINE_INVALID: &str = "引擎选择无效";

fn effort_blocked(provider: &str, model: &str) -> bool {
    provider == "agy" && (model.is_empty() || model.to_lowercase().contains("orchestrator"))
}

/// Id of the runner behind an engine choice when it can answer a chat turn now. Never probes models.
fn chat_runner_id(root: &Path, cfg: &brain::BrainConfig, engine: &str, provider: &str) -> Option<String> {
    let ready = match engine {
        "fast_brain" if provider.is_empty() || provider == cfg.fast_brain.provider =>
            return (cfg.fast_brain.enabled && fast::has_api_key(root, &cfg.fast_brain)).then(|| "fast".into()),
        "local_cli" if runners::is_external(provider) => registry::get_by_id(root, provider)?.is_available(root).is_ok(),
        "local_cli" => providers::chat_binary(root, cfg, provider).is_some(),
        _ => false,
    };
    ready.then(|| provider.into())
}

fn fast_pref(cfg: &brain::BrainConfig) -> EnginePref {
    EnginePref { engine: "fast_brain".into(), provider: cfg.fast_brain.provider.clone(), model: fast::effective_model(&cfg.fast_brain), ..Default::default() }
}

/// Trimmed `(model, effort)`; an old agy id's effort suffix becomes the effort.
fn normalized(provider: &str, model: &str, effort: &str) -> (String, String) {
    if provider == "agy" { agy::normalize_selection(model, effort) } else { (model.trim().into(), effort.trim().into()) }
}

fn cli_pref(provider: &str, instance: &str, model: &str, effort: &str) -> EnginePref {
    let (model, mut effort) = normalized(provider, model, effort);
    if effort_blocked(provider, &model) { effort.clear(); }
    EnginePref { engine: "local_cli".into(), provider: provider.into(), model, effort, instance: instance.into() }
}

/// A runner with a selected model; the instance only counts for an external one.
fn runner_pref(runner_id: &str, sel: &ModelSel) -> EnginePref {
    let instance = if runners::is_external(runner_id) { sel.provider.as_str() } else { "" };
    cli_pref(runner_id, instance, &sel.model, sel.options.values().next().map_or("", String::as_str))
}

/// The default engine: what a new non-code todo session gets (`selected` = `task_models` for `SESSION_DIR`), unless an
/// external runner is the active one. That one does the work and does not answer: it has none of Zeno's tools, so it
/// could not even hand the work out. Then, when no such default is configured and when the active runner cannot chat:
/// Fast Brain → brain.json CLI → first available.
pub(super) fn default_pref(root: &Path, cfg: &brain::BrainConfig, selected: impl FnOnce() -> Option<ModelSel>) -> Option<EnginePref> {
    let active = runners::active_runner_id(root);
    let works_only = runners::is_external(&active);
    if !works_only {
        let selected = selected();
        if selected.is_some() || task_models::configured(root, SESSION_DIR) {
            if active == "fast" {
                if chat_runner_id(root, cfg, "fast_brain", "").is_some() { return Some(fast_pref(cfg)); }
            } else if chat_runner_id(root, cfg, "local_cli", &active).is_some() {
                return Some(runner_pref(&active, &selected.unwrap_or_default()));
            }
        }
    }
    // The model the owner chose for that CLI goes before the one for background triage.
    let own_default = |id: &str| works_only.then(|| task_models::resolve_own(root, id, SESSION_DIR)).flatten().map(|sel| runner_pref(id, &sel));
    if chat_runner_id(root, cfg, "fast_brain", "").is_some() { return Some(fast_pref(cfg)); }
    if cfg.mode == "local_cli" && chat_runner_id(root, cfg, "local_cli", &cfg.provider).is_some() {
        return Some(own_default(&cfg.provider).unwrap_or_else(|| {
            let efforts = providers::spec(&cfg.provider).map_or(&[][..], |sp| sp.efforts);
            let effort = if cfg.provider == "agy" { agy::lower_effort(&cfg.effort, efforts) } else { cfg.effort.trim().into() };
            cli_pref(&cfg.provider, "", &cfg.model, if efforts.contains(&effort.as_str()) { &effort } else { "" })
        }));
    }
    let externals = external_entries(root).into_keys().map(|name| format!("external:{name}"));
    providers::CHAT_PROVIDERS.iter().map(|id| id.to_string()).chain(externals)
        .find(|id| chat_runner_id(root, cfg, "local_cli", id).is_some())
        .map(|id| own_default(&id).unwrap_or_else(|| cli_pref(&id, "", "", "")))
}

/// Checks a requested or stored choice against its own runner's catalog; no other runner is probed.
pub(super) fn validate_pref(root: &Path, cfg: &brain::BrainConfig, pref: &EnginePref) -> std::result::Result<EnginePref, String> {
    let (engine, provider) = (pref.engine.trim(), pref.provider.trim());
    let rid = chat_runner_id(root, cfg, engine, provider)
        .ok_or_else(|| format!("{ENGINE_INVALID}：{} 当前不可用于对话", if provider.is_empty() { engine } else { provider }))?;
    let needs_catalog = !pref.model.trim().is_empty() || (runners::is_external(&rid) && !pref.instance.trim().is_empty());
    let cat = registry::get_by_id(root, &rid).filter(|_| needs_catalog).map(|r| r.list_models(root)).unwrap_or_default();
    let mut out = check_selection(&cat, &rid, pref)?;
    out.engine = engine.into();
    if rid == "fast" { out.provider = cfg.fast_brain.provider.clone(); }
    Ok(out)
}

pub(super) fn check_selection(cat: &ModelCatalog, rid: &str, pref: &EnginePref) -> std::result::Result<EnginePref, String> {
    let external = runners::is_external(rid);
    let label = match rid { "fast" => "Fast Brain", id => providers::spec(id).map_or(id, |sp| sp.label) };
    let (model, mut effort) = normalized(rid, &pref.model, &pref.effort);
    let mut instance = if external { pref.instance.trim().to_string() } else { String::new() };
    let mut efforts: Vec<String> = providers::spec(rid).map(|sp| crate::base::runtime::strings(sp.efforts)).unwrap_or_default();
    if !model.is_empty() || !instance.is_empty() {
        let (p, entry) = cat.providers.iter().filter(|p| instance.is_empty() || p.id == instance)
            .find_map(|p| if model.is_empty() { Some((p, None)) } else { p.models.iter().find(|m| m.id == model).map(|m| (p, Some(m))) })
            .ok_or_else(|| format!("{ENGINE_INVALID}：{label} 不支持模型 {}", if model.is_empty() { &instance } else { &model }))?;
        efforts = entry.and_then(|m| m.option.as_ref()).map(|o| o.values.clone()).unwrap_or_default();
        if external { instance = p.id.clone(); }
    }
    if !effort.is_empty() {
        if effort_blocked(rid, &model) || (!model.is_empty() && efforts.is_empty()) { return Err(format!("{ENGINE_INVALID}：该模型不支持单独设置推理强度")); }
        if rid == "agy" { effort = agy::lower_effort(&effort, &efforts); }
        if !efforts.contains(&effort) { return Err(format!("{ENGINE_INVALID}：{label} 不支持推理强度 {effort}")); }
    }
    Ok(EnginePref { engine: String::new(), provider: rid.into(), model, effort, instance })
}

/// The effort under the option id the external runner's catalog names for the model; both common ids when it names none.
pub(super) fn external_effort_options(cat: &ModelCatalog, pref: &EnginePref) -> BTreeMap<String, String> {
    if pref.effort.trim().is_empty() { return BTreeMap::new(); }
    let id = cat.providers.iter().filter(|p| pref.instance.is_empty() || p.id == pref.instance)
        .find_map(|p| p.models.iter().find(|m| m.id == pref.model)).and_then(|m| m.option.as_ref()).map(|o| o.id.as_str()).filter(|id| !id.is_empty());
    id.map_or_else(|| vec!["effort", "reasoningEffort"], |id| vec![id]).into_iter().map(|k| (k.into(), pref.effort.clone())).collect()
}

/// `{"engine": "default"}`: drop the session's own choice and follow the shared default.
pub(super) fn follows_default(body: &Value) -> bool { s(&body["engine"]).trim() == "default" }

pub(super) fn requested_pref(body: &Value) -> Option<EnginePref> {
    if ["engine", "provider", "model", "effort", "instance"].iter().all(|k| body[*k].is_null()) {
        return None;
    }
    let get = |k: &str| s(&body[k]).trim().to_string();
    let engine = match get("engine") { e if e.is_empty() => "local_cli".into(), e => e };
    Some(EnginePref { engine, provider: get("provider"), model: get("model"), effort: get("effort"), instance: get("instance") })
}

pub(super) fn chat_cli_config(cfg: &brain::BrainConfig, pref: &EnginePref) -> brain::BrainConfig {
    let mut run = cfg.clone();
    if run.provider != pref.provider { run.binary.clear(); }
    run.mode = "local_cli".into();
    run.provider = pref.provider.clone();
    run.model = pref.model.clone();
    run.effort = pref.effort.clone();
    run.extra_args.clear();
    // Interactive console turns run without a wall-clock cap (`0` = until completion or manual Stop);
    // `brain.timeout_seconds` is the background-triage budget, and external channels apply `EXTERNAL_CHAT_TIMEOUT_SECONDS`.
    run.timeout_seconds = 0;
    run
}

/// `GET /api/chat/engines`: `default` and `catalog` for Ask Zeno. While an external runner is the active one, `tasks`
/// (`{default, all_providers}`) says what a session gets instead.
pub fn engines(root: &Path) -> Result<Http> {
    let (_, cfg) = match brain::load(root, &util::read_json(&root.join("config/events.json"))) {
        Ok(loaded) => loaded,
        Err(e) => return Ok(crate::base::http::error(500, redact(&e, 200))),
    };
    let (catalog, for_tasks) = task_models::chat_models(root);
    let selected = || task_models::resolve_listed(root, SESSION_DIR, &catalog).0;
    let mut out = json!({"ok": true, "default": default_pref(root, &cfg, selected), "chat_permission_mode": cfg.chat_permission_mode});
    if let Some(all_providers) = for_tasks {
        let sel = selected().or_else(|| model_sel_from_value(&catalog["default"])).unwrap_or_default();
        out["tasks"] = json!({"default": runner_pref(&s(&catalog["runner_id"]), &sel), "all_providers": all_providers});
    }
    out["catalog"] = catalog;
    Ok((200, out))
}
