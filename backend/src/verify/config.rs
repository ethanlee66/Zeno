//! `config/events.json` → `coding_loop` (missing ⇒ disabled, advisory). Leaf module: `proposals` reads it only to
//! keep the harvest notification silent while a verification is pending (design §8 decision 4).
use crate::{todos::Todos, util::{self, s}};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

pub const HARD_MAX_FIX_ROUNDS: u32 = 3;
/// Accepted range of `coding_loop.general.max_input_mb` / `max_delivery_mb` (parse clamps, the console validates).
pub const GENERAL_MB_RANGE: (u64, u64) = (1, 1024);

/// `coding_loop.general`: non-code (session-directory) task review (design `task-sessions.md` §3.5). Its domain scope
/// is independent of the code loop's; the `repos` pilot list never applies here.
#[derive(Clone, Debug, Serialize)]
pub struct GeneralConfig {
    /// Automatic review after harvest (manual review from the card is always allowed).
    pub enabled: bool,
    pub domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    /// Send the rework ticket automatically after a failed automatic review (else the owner clicks "send back").
    pub auto_rework: bool,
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
    pub enabled: bool,
    pub mode: String,
    pub domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    pub max_concurrent: usize,
    pub max_fix_rounds: u32,
    /// Time budget of verification + automatic rework (the only budget wall since the AI reviewer was removed).
    pub budget_minutes: i64,
    pub gate_timeout_secs: u64,
    pub total_gate_timeout_secs: u64,
    pub allow_auto_detect_gates: bool,
    pub notify_on_harvest: bool,
    pub auto_draft_reply: bool,
    /// Pilot repositories (canonical paths): `None` (key absent) ⇒ every repo, `Some([])` ⇒ none.
    pub repos: Option<Vec<String>>,
    pub general: GeneralConfig,
    /// Legacy flat block: used for a runner that has no `models_by_runner` entry.
    pub models: ModelsConfig,
    /// Per-runner default models keyed by runner id (`codex`, `agy`, `external:t3` …); an entry is authoritative.
    pub models_by_runner: BTreeMap<String, RunnerModels>,
}

/// Canonical form used to store and compare repository paths (`~` expanded, symlinks resolved when it exists).
pub fn canonical_repo(raw: &str) -> String {
    let p = util::expand(raw.trim());
    util::canonicalize(&p).unwrap_or(p).to_string_lossy().into_owned()
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(s).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn mb(v: &Value, default: u64) -> u64 { v.as_u64().unwrap_or(default).clamp(GENERAL_MB_RANGE.0, GENERAL_MB_RANGE.1) }

pub fn general_from_value(g: &Value) -> GeneralConfig {
    GeneralConfig {
        enabled: g["enabled"] == true,
        domains: if g.get("domains").is_some_and(Value::is_array) { str_list(&g["domains"]) } else { vec!["*".into()] },
        exclude_domains: str_list(&g["exclude_domains"]),
        auto_rework: g["auto_rework"] == true,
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
    // `reviewer` and `max_llm_calls` (removed with the AI reviewer, 2026-12-15) are ignored when a file still holds them.
    CodingLoopConfig {
        enabled: cfg["enabled"] == true,
        // M1+M2 ship advisory only; `active` is accepted (persisted) but behaves as advisory until M3.
        mode: if s(&cfg["mode"]).trim() == "active" { "active".into() } else { "advisory".into() },
        domains: str_list(&cfg["domains"]),
        exclude_domains: str_list(&cfg["exclude_domains"]),
        max_concurrent: cfg["max_concurrent"].as_u64().unwrap_or(1).clamp(1, 2) as usize,
        max_fix_rounds: cfg["max_fix_rounds"].as_u64().unwrap_or(2).clamp(1, HARD_MAX_FIX_ROUNDS as u64) as u32,
        budget_minutes: cfg["budget_minutes"].as_i64().unwrap_or(25).clamp(5, 120),
        gate_timeout_secs: cfg["gate_timeout_secs"].as_u64().unwrap_or(180).clamp(10, 1800),
        total_gate_timeout_secs: cfg["total_gate_timeout_secs"].as_u64().unwrap_or(420).clamp(10, 3600),
        allow_auto_detect_gates: cfg["allow_auto_detect_gates"].as_bool().unwrap_or(true),
        notify_on_harvest: cfg["notify_on_harvest"] == true,
        auto_draft_reply: cfg["auto_draft_reply"].as_bool().unwrap_or(true),
        repos: cfg.get("repos").filter(|v| !v.is_null()).map(|v| {
            let mut out: Vec<String> = vec![];
            for p in str_list(v).iter().map(|p| canonical_repo(p)) { if !out.contains(&p) { out.push(p); } }
            out
        }),
        general: general_from_value(&cfg["general"]),
        models: models_from_value(&cfg["models"]),
        models_by_runner: models_by_runner_from_value(&cfg["models_by_runner"]),
    }
}

pub fn load(root: &Path) -> CodingLoopConfig { from_value(&util::read_json(&root.join("config/events.json"))["coding_loop"]) }

/// Domain filter shared by the code loop and the non-code review: empty or `*` ⇒ every domain, minus excludes.
fn domain_in_scope(root: &Path, domain: &str, domains: &[String], exclude: &[String]) -> bool {
    let Ok(reg) = Todos::new(root).registry() else { return false };
    let Some(id) = reg.resolve(domain.trim()) else { return false };
    let has = |list: &[String]| list.iter().any(|d| reg.resolve(d).as_deref() == Some(id.as_str()));
    if has(exclude) { return false; }
    domains.is_empty() || domains.iter().any(|d| d == "*") || has(domains)
}

/// Whether harvest should auto-enqueue a verification for `domain` (enabled + domain filter).
pub fn auto_enabled_for(root: &Path, domain: &str) -> bool {
    let cfg = load(root);
    cfg.enabled && domain_in_scope(root, domain, &cfg.domains, &cfg.exclude_domains)
}

/// Automatic non-code review for session-directory cards of `domain` (`general.enabled` + its own domain filter).
pub fn general_enabled_for(root: &Path, domain: &str) -> bool {
    let g = load(root).general;
    g.enabled && domain_in_scope(root, domain, &g.domains, &g.exclude_domains)
}

/// Session-directory harvest notice is suppressed while an automatic review follows (unless `notify_on_harvest`).
pub fn general_silent_harvest(root: &Path, domain: &str) -> bool {
    general_enabled_for(root, domain) && !load(root).notify_on_harvest
}

/// Whether `repo_path` is inside the pilot set (`repos` absent ⇒ every repo).
pub fn repo_allowed(cfg: &CodingLoopConfig, repo_path: &str) -> bool {
    match &cfg.repos {
        None => true,
        Some(list) => !repo_path.trim().is_empty() && list.contains(&canonical_repo(repo_path)),
    }
}

/// Automatic coding-loop work (harvest enqueue, queued auto run, auto rework) for this domain + repository.
/// Owner-triggered runs from the console never consult this.
pub fn auto_enabled_for_repo(root: &Path, domain: &str, repo_path: &str) -> bool {
    auto_enabled_for(root, domain) && repo_allowed(&load(root), repo_path)
}

/// Harvest notification is suppressed while a verification follows (unless `notify_on_harvest`).
pub fn silent_harvest(root: &Path, domain: &str, repo_path: &str) -> bool {
    auto_enabled_for_repo(root, domain, repo_path) && !load(root).notify_on_harvest
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_disabled_advisory_and_clamped() {
        let d = from_value(&Value::Null);
        assert!(!d.enabled && d.mode == "advisory" && d.max_concurrent == 1 && d.max_fix_rounds == 2 && d.gate_timeout_secs == 180 && d.total_gate_timeout_secs == 420);
        assert_eq!(d.budget_minutes, 25);
        // Keys of the removed AI reviewer still parse (ignored).
        let legacy = from_value(&json!({"reviewer": {"engine": "agy_readonly", "effort": "high"}, "max_llm_calls": 3, "budget_minutes": 30}));
        assert_eq!(legacy.budget_minutes, 30);
        assert!(serde_json::to_value(&legacy).unwrap().get("reviewer").is_none());
        let c = from_value(&json!({"enabled": true, "mode": "active", "max_concurrent": 9, "max_fix_rounds": 7}));
        assert!(c.enabled && c.mode == "active" && c.max_concurrent == 2 && c.max_fix_rounds == HARD_MAX_FIX_ROUNDS);
        assert_eq!(from_value(&json!({"mode": "yolo"})).mode, "advisory");
    }

    #[test]
    fn general_section_defaults_off_and_clamps() {
        let d = from_value(&Value::Null).general;
        assert!(!d.enabled && !d.auto_rework && d.domains == ["*"] && d.exclude_domains.is_empty() && (d.max_input_mb, d.max_delivery_mb) == (100, 200));
        let g = from_value(&json!({"general": {"enabled": true, "auto_rework": true, "domains": [], "exclude_domains": ["side"], "max_input_mb": 0, "max_delivery_mb": 99999}})).general;
        assert!(g.enabled && g.auto_rework && g.domains.is_empty() && g.exclude_domains == ["side"] && (g.max_input_mb, g.max_delivery_mb) == (1, 1024));
        let tmp = crate::testkit::root_with_domains(json!([{"id": "work", "label": "W", "isolation": "strict"}, {"id": "side", "label": "S", "is_default": true}]));
        let r = tmp.path();
        let set = |v: Value| util::write_json(&r.join("config/events.json"), &json!({"coding_loop": v})).unwrap();
        set(json!({"enabled": true}));
        assert!(auto_enabled_for(r, "work") && !general_enabled_for(r, "work"), "the code loop switch does not turn on non-code review");
        set(json!({"general": {"enabled": true, "exclude_domains": ["side"]}}));
        assert!(!auto_enabled_for(r, "work") && general_enabled_for(r, "work") && !general_enabled_for(r, "side"));
        assert!(general_silent_harvest(r, "work") && !general_silent_harvest(r, "side"));
        set(json!({"notify_on_harvest": true, "general": {"enabled": true, "domains": ["side"]}}));
        assert!(!general_enabled_for(r, "work") && general_enabled_for(r, "side") && !general_silent_harvest(r, "side"));
    }

    #[test]
    fn domain_filter_honors_wildcard_and_excludes() {
        let tmp = crate::testkit::root_with_domains(json!([{"id": "work", "label": "W", "isolation": "strict"}, {"id": "side", "label": "S", "is_default": true}]));
        let r = tmp.path();
        let set = |v: Value| util::write_json(&r.join("config/events.json"), &json!({"coding_loop": v})).unwrap();
        assert!(!auto_enabled_for(r, "work"));
        set(json!({"enabled": true, "domains": ["*"], "exclude_domains": ["side"]}));
        assert!(auto_enabled_for(r, "work") && !auto_enabled_for(r, "side") && !auto_enabled_for(r, "nope"));
        set(json!({"enabled": true, "domains": ["side"]}));
        assert!(!auto_enabled_for(r, "work") && auto_enabled_for(r, "side"));
    }

    #[cfg(unix)]
    #[test]
    fn repos_absent_means_all_empty_means_none_and_paths_are_canonical() {
        use std::fs;
        let tmp = crate::testkit::root_with_domains(json!([{"id": "work", "label": "W", "is_default": true}]));
        let r = fs::canonicalize(tmp.path()).unwrap();
        let (a, b) = (r.join("repo-a"), r.join("repo-b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let link = r.join("link-a");
        std::os::unix::fs::symlink(&a, &link).unwrap();
        let (a_s, b_s, link_s) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned(), link.to_string_lossy().into_owned());
        let all = from_value(&json!({"enabled": true}));
        assert!(all.repos.is_none() && repo_allowed(&all, &a_s) && repo_allowed(&all, &b_s));
        assert!(from_value(&json!({"repos": null})).repos.is_none(), "explicit null behaves as absent");
        let none = from_value(&json!({"repos": []}));
        assert!(none.repos == Some(vec![]) && !repo_allowed(&none, &a_s));
        let some = from_value(&json!({"repos": [link_s.clone(), format!("{a_s}/")]}));
        assert_eq!(some.repos, Some(vec![a_s.clone()]), "symlink + trailing slash collapse to one canonical path");
        assert!(repo_allowed(&some, &link_s) && repo_allowed(&some, &a_s) && !repo_allowed(&some, &b_s) && !repo_allowed(&some, ""));
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"enabled": true, "repos": [a_s]}})).unwrap();
        assert!(auto_enabled_for_repo(&r, "work", &link_s) && !auto_enabled_for_repo(&r, "work", &b_s));
        assert!(silent_harvest(&r, "work", &link_s) && !silent_harvest(&r, "work", &b_s));
    }
}
