//! `config/memory.json` (§8): injection budgets, dreaming / checkup switches and write-policy thresholds.
//! Every key is optional; a missing or invalid file yields the defaults. `save` (console 记忆设置) accepts known keys
//! only, validates types and ranges, and writes atomically.
use serde::{Deserialize, Serialize};
use crate::base::util::{self, Result};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Budgets {
    pub pinned_chars: usize,
    pub chat_domain_chars: usize,
    pub triage_chars: usize,
    pub patrol_per_domain_chars: usize,
    pub mcp_chars: usize,
    pub draft_chars: usize,
    /// Task-session reference block (`inject_session`): domain + global pref / rule lines and the 基本档案 profile.
    pub session_chars: usize,
    pub domain_file_max_chars: usize,
    /// Entity page size above which checkup flags the page (§3.1 layer ③).
    pub entity_page_max_chars: usize,
    pub fact_max_chars: usize,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            pinned_chars: 1200, chat_domain_chars: 1800, triage_chars: 1200, patrol_per_domain_chars: 600,
            mcp_chars: 3000, draft_chars: 800, session_chars: 1500, domain_file_max_chars: 6000, entity_page_max_chars: 3000, fact_max_chars: 200,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dreaming {
    /// `off` | `shadow` | `propose`.
    pub mode: String,
    pub time: String,
    pub max_ops_per_domain: usize,
    pub min_confidence: f64,
    pub auto_touch: bool,
    pub first_run_lookback_days: u32,
    pub lookback_days_max: u32,
    pub corpus_max_chars: usize,
    pub domains: Vec<String>,
}

impl Default for Dreaming {
    fn default() -> Self {
        Self {
            mode: "propose".into(), time: "23:30".into(), max_ops_per_domain: 3, min_confidence: 0.7, auto_touch: true,
            first_run_lookback_days: 2, lookback_days_max: 7, corpus_max_chars: 12000, domains: vec!["*".into()],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkup { pub weekly: bool, pub stale_days: u32, pub conflict_stale_days: u32 }

impl Default for Checkup {
    fn default() -> Self { Self { weekly: true, stale_days: 90, conflict_stale_days: 14 } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy { pub allow_ai_global_writes: bool, pub global_write_sources: Vec<String>, pub pattern_min_decisions: u32 }

impl Default for Policy {
    fn default() -> Self { Self { allow_ai_global_writes: true, global_write_sources: vec!["chat".into()], pattern_min_decisions: 2 } }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig { pub budgets: Budgets, pub dreaming: Dreaming, pub checkup: Checkup, pub policy: Policy }

const PATH: &str = "config/memory.json";
/// `dreaming.mode` values.
pub const DREAM_MODES: [&str; 3] = ["off", "shadow", "propose"];

pub fn load(root: &Path) -> MemoryConfig {
    serde_json::from_value(util::read_json(&root.join(PATH))).unwrap_or_default()
}

fn in_range<T: PartialOrd + std::fmt::Display>(key: &str, v: T, min: T, max: T) -> Result<()> {
    if v >= min && v <= max { Ok(()) } else { Err(format!("{key} 必须在 {min} 到 {max} 之间")) }
}

/// Zero-padded `HH:MM` (the desktop scheduler only matches this exact shape).
fn valid_hhmm(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() == 5 && b[2] == b':' && [0, 1, 3, 4].iter().all(|&i| b[i].is_ascii_digit())
        && raw[..2].parse::<u32>().is_ok_and(|h| h < 24) && raw[3..].parse::<u32>().is_ok_and(|m| m < 60)
}

impl MemoryConfig {
    /// Range / enum checks beyond the JSON types.
    pub fn validate(&self) -> Result<()> {
        let b = &self.budgets;
        for (k, v) in [("pinned_chars", b.pinned_chars), ("chat_domain_chars", b.chat_domain_chars), ("triage_chars", b.triage_chars),
            ("patrol_per_domain_chars", b.patrol_per_domain_chars), ("mcp_chars", b.mcp_chars), ("draft_chars", b.draft_chars),
            ("session_chars", b.session_chars), ("domain_file_max_chars", b.domain_file_max_chars), ("entity_page_max_chars", b.entity_page_max_chars)] {
            in_range(&format!("budgets.{k}"), v, 100, 50_000)?;
        }
        in_range("budgets.fact_max_chars", b.fact_max_chars, 20, 1000)?;
        let d = &self.dreaming;
        if !DREAM_MODES.contains(&d.mode.as_str()) { return Err(format!("dreaming.mode 必须为 {} 之一", DREAM_MODES.join(" | "))); }
        if !valid_hhmm(&d.time) { return Err("dreaming.time 必须为 HH:MM（如 23:30）".into()); }
        in_range("dreaming.max_ops_per_domain", d.max_ops_per_domain, 1, 10)?;
        in_range("dreaming.min_confidence", d.min_confidence, 0.0, 1.0)?;
        in_range("dreaming.first_run_lookback_days", d.first_run_lookback_days, 1, 30)?;
        in_range("dreaming.lookback_days_max", d.lookback_days_max, d.first_run_lookback_days.max(1), 30)?;
        in_range("dreaming.corpus_max_chars", d.corpus_max_chars, 1000, 60_000)?;
        if d.domains.is_empty() || d.domains.iter().any(|x| x.trim().is_empty()) { return Err("dreaming.domains 必须是非空的域 ID 列表（\"*\" 表示全部）".into()); }
        in_range("checkup.stale_days", self.checkup.stale_days, 1, 3650)?;
        in_range("checkup.conflict_stale_days", self.checkup.conflict_stale_days, 1, 365)?;
        in_range("policy.pattern_min_decisions", self.policy.pattern_min_decisions, 1, 20)?;
        Ok(())
    }
}

/// A patch value has the same JSON shape as the default (integers stay non-negative integers, lists of strings).
fn same_shape(default: &Value, v: &Value) -> bool {
    match default {
        Value::Bool(_) => v.is_boolean(),
        Value::String(_) => v.is_string(),
        Value::Number(n) if n.is_u64() => v.is_u64(),
        Value::Number(_) => v.is_number(),
        Value::Array(_) => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        _ => false,
    }
}

/// Merges `patch` (`{section: {key: value}}`, known keys only) into `config/memory.json` (created when missing; other
/// keys such as `_comment` are kept), validates the result and writes it atomically after a backup.
pub fn save(root: &Path, patch: &Value) -> Result<MemoryConfig> {
    let obj = patch.as_object().ok_or("配置必须是 JSON 对象")?;
    let defaults = serde_json::to_value(MemoryConfig::default()).map_err(|e| e.to_string())?;
    let _lock = util::Lock::acquire(root, "memory-config.lock")?;
    let path = root.join(PATH);
    let before = if path.is_file() { Some(util::read(&path)?) } else { None };
    let mut doc = before.as_deref().and_then(|b| serde_json::from_slice::<Value>(b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    for (section, fields) in obj {
        let def = defaults.get(section).filter(|v| v.is_object()).ok_or_else(|| format!("未知配置段：{section}"))?;
        let fields = fields.as_object().ok_or_else(|| format!("{section} 必须是对象"))?;
        for (key, v) in fields {
            let d = def.get(key).ok_or_else(|| format!("未知配置项：{section}.{key}"))?;
            if !same_shape(d, v) { return Err(format!("{section}.{key} 类型无效")); }
            if !doc[section].is_object() { doc[section] = json!({}); }
            doc[section][key] = v.clone();
        }
    }
    let cfg: MemoryConfig = serde_json::from_value(doc.clone()).map_err(|e| format!("配置无效：{e}"))?;
    cfg.validate()?;
    if let Some(b) = &before { util::backup(root, "memory-config", b)?; }
    util::write_json(&path, &doc)?;
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_partial_override_and_invalid_file() {
        let root = crate::base::util::test_root();
        let r = root.path();
        assert_eq!(load(r), MemoryConfig::default());
        assert_eq!((load(r).budgets.chat_domain_chars, load(r).dreaming.mode.as_str(), load(r).policy.pattern_min_decisions), (1800, "propose", 2));
        crate::base::util::atomic_write(&r.join("config/memory.json"), br#"{"_comment": "x", "budgets": {"triage_chars": 400}, "dreaming": {"mode": "shadow"}}"#).unwrap();
        let cfg = load(r);
        assert_eq!((cfg.budgets.triage_chars, cfg.budgets.mcp_chars, cfg.dreaming.mode.as_str(), cfg.dreaming.max_ops_per_domain), (400, 3000, "shadow", 3));
        crate::base::util::atomic_write(&r.join("config/memory.json"), br#"{"budgets": {"triage_chars": "lots"}}"#).unwrap();
        assert_eq!(load(r), MemoryConfig::default());
        let example: MemoryConfig = serde_json::from_str(include_str!("../../../../config/memory.example.json")).unwrap();
        assert_eq!(example, MemoryConfig::default(), "example file documents the defaults");
        assert!(MemoryConfig::default().validate().is_ok());
    }

    #[test]
    fn save_accepts_known_keys_only_and_validates() {
        let root = crate::base::util::test_root();
        let r = root.path();
        let saved = save(r, &json!({"dreaming": {"mode": "shadow", "time": "23:45", "min_confidence": 0.8}})).unwrap();
        assert_eq!((saved.dreaming.mode.as_str(), saved.dreaming.time.as_str(), saved.dreaming.max_ops_per_domain), ("shadow", "23:45", 3));
        assert_eq!(load(r), saved, "created the file with only the patched keys");
        assert_eq!(util::read_json(&r.join(PATH)), json!({"dreaming": {"mode": "shadow", "time": "23:45", "min_confidence": 0.8}}));
        for bad in [
            json!({"dreaming": {"mode": "auto"}}), json!({"dreaming": {"time": "7:30"}}), json!({"dreaming": {"time": "24:00"}}),
            json!({"dreaming": {"max_ops_per_domain": 0}}), json!({"dreaming": {"max_ops_per_domain": -1}}), json!({"dreaming": {"min_confidence": 1.5}}),
            json!({"dreaming": {"auto_touch": "yes"}}), json!({"dreaming": {"surprise": 1}}), json!({"secrets": {"x": 1}}), json!({"dreaming": 3}),
            json!({"dreaming": {"first_run_lookback_days": 9, "lookback_days_max": 7}}), json!({"dreaming": {"domains": []}}), json!([1]),
        ] {
            assert!(save(r, &bad).is_err(), "{bad}");
        }
        assert_eq!(load(r), saved, "rejected patches write nothing");
        crate::base::util::atomic_write(&r.join(PATH), br#"{"_comment": "keep me", "checkup": {"weekly": true}}"#).unwrap();
        save(r, &json!({"checkup": {"weekly": false}, "budgets": {"mcp_chars": 2000}})).unwrap();
        let doc = util::read_json(&r.join(PATH));
        assert_eq!((&doc["_comment"], &doc["checkup"]["weekly"], &doc["budgets"]["mcp_chars"]), (&json!("keep me"), &json!(false), &json!(2000)));
        assert!(r.join("state/backups").is_dir());
    }
}
