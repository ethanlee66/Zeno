//! Default models for task-session cards (design `task-sessions.md` §16): a card that names no model gets the
//! default of its task type (`worktree` / `repo` ⇒ code, `session_dir` ⇒ non-code), else the global default, else
//! none (the active runner's own default). Configured per runner in `config/events.json` →
//! `coding_loop.models_by_runner.<runner id>` (authoritative when present), else the legacy flat `coding_loop.models`;
//! a saved selection whose provider / model the runner no longer lists is skipped (falls through) and logged, never
//! an error. The model lists the pickers show ([`models_api`], [`chat_models`]) are put together here too.
use crate::{
    base::{events, http::Http, util::{Result, s, trim_opt}},
    data::records::{coding_loop::{self, CodingLoopConfig, ModelSel, ModelsConfig, TypeModel}, task::{EXPLICIT, RUNNER_DEFAULT, SESSION_DIR}},
    engines::runners::{self, ModelProviderEntry, TaskRunner, is_external, registry},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub const TYPE_DEFAULT: &str = "type_default";
pub const GLOBAL_DEFAULT: &str = "global_default";
pub const CODE: &str = "code";
pub const GENERAL: &str = "general";

/// Task type of a workspace kind: `session_dir` ⇒ `general`, anything else (worktree / repo) ⇒ `code`.
pub fn task_type(workspace_kind: &str) -> &'static str { if workspace_kind == SESSION_DIR { GENERAL } else { CODE } }

/// `(provider instance id, model id)` pairs the active runner currently lists (`runners::list_models`).
pub fn available(models: &Value) -> Vec<(String, String)> {
    models["providers"].as_array().into_iter().flatten().flat_map(|p| {
        let pid = crate::base::util::s(&p["id"]);
        p["models"].as_array().into_iter().flatten().map(move |m| (pid.clone(), crate::base::util::s(&m["id"])))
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
    let (cfg, path) = effective(root, &coding_loop::load(root));
    let mut list: Option<Vec<(String, String)>> = None;
    resolve_with(&cfg, workspace_kind, None,
        &mut |sel| is_available(list.get_or_insert_with(|| available(&crate::engines::runners::list_models(root))), sel),
        &mut |key, sel| events::log_warn(root, &format!("Task model default skipped: {path}.{key} = {}/{} is no longer listed by the active runner", sel.provider, sel.model)))
}

/// [`resolve`] without an explicit model against an already fetched model list (`runners::list_models_for`): the
/// defaults are those of the runner it describes (`runner_id`; empty ⇒ the legacy block).
pub fn resolve_listed(root: &Path, workspace_kind: &str, models: &Value) -> (Option<ModelSel>, &'static str) {
    let cfg = coding_loop::models_for(&coding_loop::load(root), crate::base::util::s(&models["runner_id"]).trim());
    let list = available(models);
    resolve_with(&cfg, workspace_kind, None, &mut |s| is_available(&list, s), &mut |_, _| {})
}

/// The default `runner_id` was given for itself, whether or not it is the active runner. `None`: it has none, or one it
/// no longer lists.
pub fn resolve_own(root: &Path, runner_id: &str, workspace_kind: &str) -> Option<ModelSel> {
    let models = coding_loop::load(root).models_by_runner.remove(runner_id)?.models;
    let mut list: Option<Vec<(String, String)>> = None;
    resolve_with(&models, workspace_kind, None,
        &mut |sel| is_available(list.get_or_insert_with(|| available(&crate::engines::runners::list_models_for(root, Some(runner_id)))), sel),
        &mut |_, _| {}).0
}

/// Whether the active runner has a default for this task type: its own row or the global one, stale or not.
pub fn configured(root: &Path, workspace_kind: &str) -> bool {
    let (cfg, _) = effective(root, &coding_loop::load(root));
    cfg.default.is_some() || *(if task_type(workspace_kind) == CODE { &cfg.code } else { &cfg.general }) != TypeModel::Inherit
}

/// The active runner's default models and their config path: its `models_by_runner` entry, else the legacy block.
/// The active runner is only looked up when some runner has an entry.
pub fn effective(root: &Path, cfg: &CodingLoopConfig) -> (ModelsConfig, String) {
    let rid = if cfg.models_by_runner.is_empty() { String::new() } else { crate::engines::runners::active_runner_id(root) };
    (coding_loop::models_for(cfg, &rid), coding_loop::models_path(cfg, &rid))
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
    json!({CODE: row(crate::data::records::task::WORKTREE), GENERAL: row(SESSION_DIR)})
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
    let list = available(&crate::engines::runners::list_models(root));
    rows.into_iter().filter(|(_, s)| s.is_some_and(|s| !is_available(&list, s))).map(|(k, _)| k).collect()
}

// ---- model lists for the pickers ----

fn models_doc(root: &Path, runner_id: Option<&str>) -> Value {
    let mut out = runners::list_models_for(root, runner_id);
    out["task_defaults"] = preview(root, &out);
    out["runners"] = registry::summary_list(root);
    out
}

pub fn models_api(root: &Path, runner_id: Option<&str>) -> Result<Http> {
    let mut out = models_doc(root, runner_id);
    if trim_opt(runner_id).is_none() { out["all_providers"] = json!(merged_providers(provider_lists(root, &out))); }
    Ok((200, out))
}

/// The list of [`models_api`] for choosing what answers in Ask Zeno: a program Zeno runs itself comes before the same
/// one behind a plugin, which has none of Zeno's tools. The second value is the usual order, when that is another one.
pub fn chat_models(root: &Path) -> (Value, Option<Vec<ModelProviderEntry>>) {
    let mut out = models_doc(root, None);
    let mut lists = provider_lists(root, &out);
    let for_tasks = is_external(&s(&out["runner_id"])).then(|| merged_providers(lists.clone()));
    lists.sort_by_key(|(runner_id, _)| is_external(runner_id));
    out["all_providers"] = json!(merged_providers(lists));
    (out, for_tasks)
}

/// The providers of every available runner by runner id: the active one (`active`, from [`runners::list_models_for`]) first.
fn provider_lists(root: &Path, active: &Value) -> Vec<(String, Vec<ModelProviderEntry>)> {
    let active_id = s(&active["runner_id"]);
    let others: Vec<Box<dyn TaskRunner>> = registry::all(root).into_iter().filter(|r| r.id() != active_id).collect();
    let probed: Vec<(String, Vec<ModelProviderEntry>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = others
            .iter()
            .map(|runner| {
                scope.spawn(move || {
                    if runner.is_available(root).is_err() {
                        return None;
                    }
                    let cat = runner.list_models(root);
                    cat.available.then(|| (runner.id().to_string(), cat.providers))
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    let own = serde_json::from_value(active["providers"].clone()).unwrap_or_default();
    std::iter::once((active_id, own)).chain(probed).collect()
}

/// One list for a model picker: a provider whose driver an earlier runner offers is left out.
fn merged_providers(lists: Vec<(String, Vec<ModelProviderEntry>)>) -> Vec<ModelProviderEntry> {
    let driver = |p: &ModelProviderEntry| match p.driver.trim().to_ascii_lowercase().as_str() {
        "antigravity" => "agy".to_string(),
        "claudeagent" => "claude".to_string(),
        other => other.to_string(),
    };
    let mut offered: Vec<String> = vec![];
    let mut out = vec![];
    for (runner_id, mut providers) in lists {
        providers.retain(|p| !offered.contains(&driver(p)));
        offered.extend(providers.iter().map(driver));
        for p in &mut providers {
            if !runner_id.is_empty() { p.runner_id.get_or_insert_with(|| runner_id.clone()); }
        }
        out.extend(providers);
    }
    out
}

#[cfg(test)]
mod tests;
