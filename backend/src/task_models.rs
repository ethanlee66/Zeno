//! Default models for task-session cards (design `task-sessions.md` §16): a card that names no model gets the
//! default of its task type (`worktree` / `repo` ⇒ code, `session_dir` ⇒ non-code), else the global default, else
//! none (the active runner's own default). Configured in `config/events.json` → `coding_loop.models`; a saved
//! selection whose provider / model the runner no longer lists is skipped (falls through) and logged, never an error.
use crate::{
    events,
    task_session::SESSION_DIR,
    verify::config::{self, ModelSel, ModelsConfig, TypeModel},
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
/// source recorded on the card. The runner's model list is read only when a default is configured.
pub fn resolve(root: &Path, workspace_kind: &str, explicit: Option<ModelSel>) -> (Option<ModelSel>, &'static str) {
    let cfg = config::load(root).models;
    let mut list: Option<Vec<(String, String)>> = None;
    resolve_with(&cfg, workspace_kind, explicit,
        &mut |sel| is_available(list.get_or_insert_with(|| available(&crate::runners::list_models(root))), sel),
        &mut |key, sel| events::log(root, &format!("Task model default skipped: coding_loop.models.{key} = {}/{} is no longer listed by the active runner", sel.provider, sel.model)))
}

/// The selection a card stores: `(provider, model, model_options)` of an explicit or resolved model.
pub fn parts(sel: Option<ModelSel>) -> (Option<String>, Option<String>, BTreeMap<String, String>) {
    match sel { Some(s) => (Some(s.provider), Some(s.model), s.options), None => (None, None, BTreeMap::new()) }
}

/// What a card of each task type would get right now (`{code, general}` → `{provider, model, options, source}`),
/// for the console card's preview when the owner switches the workspace. `models` is `runners::list_models`.
pub fn preview(root: &Path, models: &Value) -> Value {
    let cfg = config::load(root).models;
    let list = available(models);
    let row = |kind: &str| {
        let (sel, source) = resolve_with(&cfg, kind, None, &mut |s| is_available(&list, s), &mut |_, _| {});
        let sel = sel.unwrap_or_default();
        json!({"provider": sel.provider, "model": sel.model, "options": sel.options, "source": source})
    };
    json!({CODE: row(crate::task_session::WORKTREE), GENERAL: row(SESSION_DIR)})
}

/// Keys of `coding_loop.models` whose saved selection the active runner no longer lists (the console flags them).
pub fn stale_keys(root: &Path, cfg: &ModelsConfig) -> Vec<&'static str> {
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
