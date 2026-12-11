//! `config/events.json` → `coding_loop` (missing ⇒ disabled, advisory). Leaf module: `proposals` reads it only to
//! keep the harvest notification silent while a verification is pending (design §8 decision 4).
use crate::{todos::Todos, util::{self, s}};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

pub const HARD_MAX_FIX_ROUNDS: u32 = 3;

#[derive(Clone, Debug, Serialize)]
pub struct ReviewerConfig {
    pub engine: String,
    pub model: String,
    pub effort: String,
    pub cross_model_for_t3: bool,
    /// Model used for T3-tier reviews when `cross_model_for_t3` (falls back to `model`, then the brain's model).
    pub t3_model: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CodingLoopConfig {
    pub enabled: bool,
    pub mode: String,
    pub domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    pub max_concurrent: usize,
    pub max_fix_rounds: u32,
    pub budget_minutes: i64,
    pub max_llm_calls: u32,
    pub gate_timeout_secs: u64,
    pub total_gate_timeout_secs: u64,
    pub allow_auto_detect_gates: bool,
    pub reviewer: ReviewerConfig,
    pub notify_on_harvest: bool,
    pub auto_draft_reply: bool,
    /// Read-only pre-dispatch locating cap (design §4: 60 s).
    pub predispatch_timeout_secs: u64,
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(s).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}
fn str_or(v: &Value, default: &str) -> String { let t = s(v); if t.trim().is_empty() { default.into() } else { t.trim().into() } }

pub fn from_value(cfg: &Value) -> CodingLoopConfig {
    let r = &cfg["reviewer"];
    CodingLoopConfig {
        enabled: cfg["enabled"] == true,
        // M1+M2 ship advisory only; `active` is accepted (persisted) but behaves as advisory until M3.
        mode: if s(&cfg["mode"]).trim() == "active" { "active".into() } else { "advisory".into() },
        domains: str_list(&cfg["domains"]),
        exclude_domains: str_list(&cfg["exclude_domains"]),
        max_concurrent: cfg["max_concurrent"].as_u64().unwrap_or(1).clamp(1, 2) as usize,
        max_fix_rounds: cfg["max_fix_rounds"].as_u64().unwrap_or(2).clamp(1, HARD_MAX_FIX_ROUNDS as u64) as u32,
        budget_minutes: cfg["budget_minutes"].as_i64().unwrap_or(25).clamp(5, 120),
        max_llm_calls: cfg["max_llm_calls"].as_u64().unwrap_or(6).clamp(1, 20) as u32,
        gate_timeout_secs: cfg["gate_timeout_secs"].as_u64().unwrap_or(180).clamp(10, 1800),
        total_gate_timeout_secs: cfg["total_gate_timeout_secs"].as_u64().unwrap_or(420).clamp(10, 3600),
        allow_auto_detect_gates: cfg["allow_auto_detect_gates"].as_bool().unwrap_or(true),
        reviewer: ReviewerConfig {
            engine: str_or(&r["engine"], super::reviewer::ENGINE_READONLY),
            model: s(&r["model"]).trim().into(),
            effort: str_or(&r["effort"], "medium"),
            cross_model_for_t3: r["cross_model_for_t3"].as_bool().unwrap_or(true),
            t3_model: s(&r["t3_model"]).trim().into(),
        },
        notify_on_harvest: cfg["notify_on_harvest"] == true,
        auto_draft_reply: cfg["auto_draft_reply"].as_bool().unwrap_or(true),
        predispatch_timeout_secs: cfg["predispatch_timeout_secs"].as_u64().unwrap_or(60).clamp(30, 300),
    }
}

pub fn load(root: &Path) -> CodingLoopConfig { from_value(&util::read_json(&root.join("config/events.json"))["coding_loop"]) }

/// Whether harvest should auto-enqueue a verification for `domain` (enabled + domain filter).
pub fn auto_enabled_for(root: &Path, domain: &str) -> bool {
    let cfg = load(root);
    if !cfg.enabled { return false; }
    let Ok(reg) = Todos::new(root).registry() else { return false };
    let Some(id) = reg.resolve(domain.trim()) else { return false };
    let has = |list: &[String]| list.iter().any(|d| reg.resolve(d).as_deref() == Some(id.as_str()));
    if has(&cfg.exclude_domains) { return false; }
    cfg.domains.is_empty() || cfg.domains.iter().any(|d| d == "*") || has(&cfg.domains)
}

/// Harvest notification is suppressed while a verification follows (unless `notify_on_harvest`).
pub fn silent_harvest(root: &Path, domain: &str) -> bool { auto_enabled_for(root, domain) && !load(root).notify_on_harvest }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_disabled_advisory_and_clamped() {
        let d = from_value(&Value::Null);
        assert!(!d.enabled && d.mode == "advisory" && d.max_concurrent == 1 && d.max_fix_rounds == 2 && d.gate_timeout_secs == 180 && d.total_gate_timeout_secs == 420);
        assert_eq!((d.reviewer.engine.as_str(), d.budget_minutes, d.max_llm_calls), ("readonly", 25, 6));
        assert_eq!(from_value(&json!({"reviewer": {"engine": "agy_readonly"}})).reviewer.engine, "agy_readonly", "legacy alias kept");
        let c = from_value(&json!({"enabled": true, "mode": "active", "max_concurrent": 9, "max_fix_rounds": 7}));
        assert!(c.enabled && c.mode == "active" && c.max_concurrent == 2 && c.max_fix_rounds == HARD_MAX_FIX_ROUNDS);
        assert_eq!(from_value(&json!({"mode": "yolo"})).mode, "advisory");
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
}
