//! `config/events.json` → `coding_loop` (missing ⇒ defaults): default models, size caps and switches of task sessions.
use crate::util::{self, s};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

/// Accepted range of `coding_loop.general.max_input_mb` / `max_delivery_mb` (parse clamps, the console validates).
pub const GENERAL_MB_RANGE: (u64, u64) = (1, 1024);

/// `coding_loop.general`: size caps of task-session input materials and archived deliverables.
#[derive(Clone, Debug, Serialize)]
pub struct GeneralConfig {
    pub max_input_mb: u64,
    pub max_delivery_mb: u64,
}

/// One saved runner model selection (`provider` = runner provider id; `options` like the card's `model_options`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelSel {
    pub provider: String,
    pub model: String,
    pub options: BTreeMap<String, String>,
}

/// A task-type row of `coding_loop.models`: follow the global default (`null`), use the runner's own default even
/// when a global default is set (`"runner_default"`), or a model.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(untagged)]
pub enum TypeModel {
    #[default]
    Inherit,
    RunnerDefault(&'static str),
    Model(ModelSel),
}

/// `coding_loop.models` (design task-sessions.md §16): default models written onto task-session cards that name
/// none. Everything unset ⇒ the active runner's own default (no model written).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelsConfig {
    /// Global default (`null` ⇒ runner default).
    pub default: Option<ModelSel>,
    /// Code tasks (`worktree` / `repo` workspaces).
    pub code: TypeModel,
    /// Non-code tasks (`session_dir` workspaces).
    pub general: TypeModel,
}

/// One `coding_loop.models_by_runner.<runner id>` entry: the runner's own default models (same rows as
/// [`ModelsConfig`]; missing keys ⇒ unset) plus when the console last saved it. Serialised in the stored shape
/// `{default, code, general, updated_at}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RunnerModels {
    #[serde(flatten)]
    pub models: ModelsConfig,
    pub updated_at: Option<String>,
}

/// The `coding_loop.models.<type>` token meaning "runner's own default, skip the global default".
pub const RUNNER_DEFAULT_TOKEN: &str = "runner_default";

#[derive(Clone, Debug, Serialize)]
pub struct CodingLoopConfig {
    pub allow_auto_detect_gates: bool,
    pub auto_draft_reply: bool,
    pub general: GeneralConfig,
    /// Legacy flat block: used for a runner that has no `models_by_runner` entry.
    pub models: ModelsConfig,
    /// Per-runner default models keyed by runner id (`codex`, `agy`, `external:t3` …); an entry is authoritative.
    pub models_by_runner: BTreeMap<String, RunnerModels>,
}

fn mb(v: &Value, default: u64) -> u64 { v.as_u64().unwrap_or(default).clamp(GENERAL_MB_RANGE.0, GENERAL_MB_RANGE.1) }

pub fn general_from_value(g: &Value) -> GeneralConfig {
    GeneralConfig {
        max_input_mb: mb(&g["max_input_mb"], 100),
        max_delivery_mb: mb(&g["max_delivery_mb"], 200),
    }
}

/// `{provider, model, options?}` with valid tokens, else `None` (option pairs with invalid tokens are dropped).
pub fn model_sel_from_value(v: &Value) -> Option<ModelSel> {
    let (provider, model) = (s(&v["provider"]).trim().to_string(), s(&v["model"]).trim().to_string());
    if !crate::runners::valid_model_token(&provider) || !crate::runners::valid_model_token(&model) { return None; }
    Some(ModelSel { provider, model, options: crate::proposals::parse_model_options_value(&v["options"]) })
}

pub fn models_from_value(v: &Value) -> ModelsConfig {
    let row = |r: &Value| if r.as_str().map(str::trim) == Some(RUNNER_DEFAULT_TOKEN) { TypeModel::RunnerDefault(RUNNER_DEFAULT_TOKEN) }
        else { model_sel_from_value(r).map_or(TypeModel::Inherit, TypeModel::Model) };
    ModelsConfig { default: model_sel_from_value(&v["default"]), code: row(&v["code"]), general: row(&v["general"]) }
}

/// `coding_loop.models_by_runner`: object entries only (other values and empty ids are ignored).
pub fn models_by_runner_from_value(v: &Value) -> BTreeMap<String, RunnerModels> {
    v.as_object().into_iter().flatten().filter(|(id, e)| !id.trim().is_empty() && e.is_object()).map(|(id, e)| {
        let at = s(&e["updated_at"]).trim().to_string();
        (id.clone(), RunnerModels { models: models_from_value(e), updated_at: (!at.is_empty()).then_some(at) })
    }).collect()
}

/// Effective default models for `runner_id`: its `models_by_runner` entry when present (authoritative, no per-key
/// fall-through), else the legacy `models` block (also for an empty id).
pub fn models_for(cfg: &CodingLoopConfig, runner_id: &str) -> ModelsConfig {
    cfg.models_by_runner.get(runner_id).map_or_else(|| cfg.models.clone(), |e| e.models.clone())
}

/// Config path of the block [`models_for`] reads (`coding_loop.models_by_runner.<id>` or `coding_loop.models`).
pub fn models_path(cfg: &CodingLoopConfig, runner_id: &str) -> String {
    if cfg.models_by_runner.contains_key(runner_id) { format!("coding_loop.models_by_runner.{runner_id}") } else { "coding_loop.models".into() }
}

pub fn from_value(cfg: &Value) -> CodingLoopConfig {
    CodingLoopConfig {
        allow_auto_detect_gates: cfg["allow_auto_detect_gates"].as_bool().unwrap_or(true),
        auto_draft_reply: cfg["auto_draft_reply"].as_bool().unwrap_or(true),
        general: general_from_value(&cfg["general"]),
        models: models_from_value(&cfg["models"]),
        models_by_runner: models_by_runner_from_value(&cfg["models_by_runner"]),
    }
}

pub fn load(root: &Path) -> CodingLoopConfig { from_value(&util::read_json(&root.join("config/events.json"))["coding_loop"]) }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_and_caps_are_clamped() {
        let d = from_value(&Value::Null);
        assert!(d.allow_auto_detect_gates && d.auto_draft_reply && (d.general.max_input_mb, d.general.max_delivery_mb) == (100, 200));
        let g = from_value(&json!({"enabled": true, "general": {"enabled": true, "max_input_mb": 0, "max_delivery_mb": 99999}})).general;
        assert_eq!((g.max_input_mb, g.max_delivery_mb), GENERAL_MB_RANGE);
    }
}
