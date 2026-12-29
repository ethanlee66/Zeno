//! Default models for task-session cards (design `task-sessions.md` §16): a card that names no model gets the
//! default of its task type (`worktree` / `repo` ⇒ code, `session_dir` ⇒ non-code), else the global default, else
//! none (the active runner's own default). Configured per runner in `config/events.json` →
//! `coding_loop.models_by_runner.<runner id>` (authoritative when present), else the legacy flat `coding_loop.models`;
//! a saved selection whose provider / model the runner no longer lists is skipped (falls through) and logged, never
//! an error.
use crate::{
    events,
    task_session::SESSION_DIR,
    verify::config::{self, CodingLoopConfig, ModelSel, ModelsConfig, TypeModel},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub const EXPLICIT: &str = "explicit";
pub const TYPE_DEFAULT: &str = "type_default";
pub const GLOBAL_DEFAULT: &str = "global_default";
pub const RUNNER_DEFAULT: &str = "runner_default";
pub const CODE: &str = "code";
pub const GENERAL: &str = "general";

/// Task type of a workspace kind: `session_dir` ⇒ `general`, anything else (worktree / repo) ⇒ `code`.
pub fn task_type(workspace_kind: &str) -> &'static str { if workspace_kind == SESSION_DIR { GENERAL } else { CODE } }

/// `(provider instance id, model id)` pairs the active runner currently lists (`runners::list_models`).
pub fn available(models: &Value) -> Vec<(String, String)> {
    models["providers"].as_array().into_iter().flatten().flat_map(|p| {
        let pid = crate::util::s(&p["id"]);
        p["models"].as_array().into_iter().flatten().map(move |m| (pid.clone(), crate::util::s(&m["id"])))
    }).collect()
}
pub fn is_available(list: &[(String, String)], sel: &ModelSel) -> bool { list.iter().any(|(p, m)| *p == sel.provider && *m == sel.model) }

/// Resolution against an explicit config and availability check (`stale` receives each skipped selection).
pub fn resolve_with(cfg: &ModelsConfig, workspace_kind: &str, explicit: Option<ModelSel>, ok: &mut dyn FnMut(&ModelSel) -> bool, stale: &mut dyn FnMut(&str, &ModelSel)) -> (Option<ModelSel>, &'static str) {
    if let Some(sel) = explicit { return (Some(sel), EXPLICIT); }
    let ty = task_type(workspace_kind);
    match if ty == CODE { &cfg.code } else { &cfg.general } {
        TypeModel::RunnerDefault(_) => return (None, RUNNER_DEFAULT),
        TypeModel::Model(sel) if ok(sel) => return (Some(sel.clone()), TYPE_DEFAULT),
        TypeModel::Model(sel) => stale(ty, sel),
        TypeModel::Inherit => {}
    }
    match &cfg.default {
        Some(sel) if ok(sel) => (Some(sel.clone()), GLOBAL_DEFAULT),
        Some(sel) => { stale("default", sel); (None, RUNNER_DEFAULT) }
        None => (None, RUNNER_DEFAULT),
    }
}

/// Model for a card of `workspace_kind`: `explicit` → type default → global default → none (runner default), with the
/// source recorded on the card. Defaults come from the active runner's effective config ([`effective`]); the runner's
/// model list is read only when a default is configured.
pub fn resolve(root: &Path, workspace_kind: &str, explicit: Option<ModelSel>) -> (Option<ModelSel>, &'static str) {
    if let Some(sel) = explicit { return (Some(sel), EXPLICIT); }
    let (cfg, path) = effective(root, &config::load(root));
    let mut list: Option<Vec<(String, String)>> = None;
    resolve_with(&cfg, workspace_kind, None,
        &mut |sel| is_available(list.get_or_insert_with(|| available(&crate::runners::list_models(root))), sel),
        &mut |key, sel| events::log_warn(root, &format!("Task model default skipped: {path}.{key} = {}/{} is no longer listed by the active runner", sel.provider, sel.model)))
}

/// [`resolve`] without an explicit model against an already fetched model list (`runners::list_models_for`): the
/// defaults are those of the runner it describes (`runner_id`; empty ⇒ the legacy block).
pub fn resolve_listed(root: &Path, workspace_kind: &str, models: &Value) -> (Option<ModelSel>, &'static str) {
    let cfg = config::models_for(&config::load(root), crate::util::s(&models["runner_id"]).trim());
    let list = available(models);
    resolve_with(&cfg, workspace_kind, None, &mut |s| is_available(&list, s), &mut |_, _| {})
}

/// The default `runner_id` was given for itself, whether or not it is the active runner. `None`: it has none, or one it
/// no longer lists.
pub fn resolve_own(root: &Path, runner_id: &str, workspace_kind: &str) -> Option<ModelSel> {
    let models = config::load(root).models_by_runner.remove(runner_id)?.models;
    let mut list: Option<Vec<(String, String)>> = None;
    resolve_with(&models, workspace_kind, None,
        &mut |sel| is_available(list.get_or_insert_with(|| available(&crate::runners::list_models_for(root, Some(runner_id)))), sel),
        &mut |_, _| {}).0
}

/// Whether the active runner has a default for this task type: its own row or the global one, stale or not.
pub fn configured(root: &Path, workspace_kind: &str) -> bool {
    let (cfg, _) = effective(root, &config::load(root));
    cfg.default.is_some() || *(if task_type(workspace_kind) == CODE { &cfg.code } else { &cfg.general }) != TypeModel::Inherit
}

/// The active runner's default models and their config path: its `models_by_runner` entry, else the legacy block.
/// The active runner is only looked up when some runner has an entry.
pub fn effective(root: &Path, cfg: &CodingLoopConfig) -> (ModelsConfig, String) {
    let rid = if cfg.models_by_runner.is_empty() { String::new() } else { crate::runners::active_runner_id(root) };
    (config::models_for(cfg, &rid), config::models_path(cfg, &rid))
}

/// The selection a card stores: `(provider, model, model_options)` of an explicit or resolved model.
pub fn parts(sel: Option<ModelSel>) -> (Option<String>, Option<String>, BTreeMap<String, String>) {
    match sel { Some(s) => (Some(s.provider), Some(s.model), s.options), None => (None, None, BTreeMap::new()) }
}

/// What a card of each task type would get right now (`{code, general}` → `{provider, model, options, source}`),
/// for the console card's preview when the owner switches the workspace ([`resolve_listed`]).
pub fn preview(root: &Path, models: &Value) -> Value {
    let row = |kind: &str| {
        let (sel, source) = resolve_listed(root, kind, models);
        let sel = sel.unwrap_or_default();
        json!({"provider": sel.provider, "model": sel.model, "options": sel.options, "source": source})
    };
    json!({CODE: row(crate::task_session::WORKTREE), GENERAL: row(SESSION_DIR)})
}

/// Keys of the active runner's effective default models ([`effective`]) whose saved selection that runner no longer
/// lists (the console flags them).
pub fn stale_keys(root: &Path, cfg: &CodingLoopConfig) -> Vec<&'static str> {
    let (cfg, _) = effective(root, cfg);
    let rows: [(&'static str, Option<&ModelSel>); 3] = [
        ("default", cfg.default.as_ref()),
        (CODE, match &cfg.code { TypeModel::Model(s) => Some(s), _ => None }),
        (GENERAL, match &cfg.general { TypeModel::Model(s) => Some(s), _ => None }),
    ];
    if rows.iter().all(|(_, s)| s.is_none()) { return vec![]; }
    let list = available(&crate::runners::list_models(root));
    rows.into_iter().filter(|(_, s)| s.is_some_and(|s| !is_available(&list, s))).map(|(k, _)| k).collect()
}

#[cfg(test)]
mod tests;
