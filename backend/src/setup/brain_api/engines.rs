//! The engine list of the settings page: which CLIs are installed, their version, and the models each one reports.
use crate::{
    base::runtime,
    engines::{
        brain::{BrainConfig, providers::{CATALOG, EFFORTS, ProviderSpec, STRIPPED_ENV, agy, cli_env, resolve_binary}},
        runners::model_cache,
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

fn probe_version(root: &Path, binary: &Path) -> String {
    crate::base::perf_cache::cli_version_cached(binary, || {
        let extra = cli_env(root);
        let out = runtime::run_with_env(
            root, &[binary.to_string_lossy().into_owned(), "--version".into()],
            2.5, Some(root), None, &extra, STRIPPED_ENV,
        );
        let raw = if !out.stdout.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
        raw.lines().next().map(|l| l.trim().chars().take(80).collect()).unwrap_or_default()
    })
}

struct ProviderModels {
    models: Vec<String>,
    labels: BTreeMap<String, String>,
    efforts: BTreeMap<String, Vec<String>>,
}

fn filter_brain_efforts(efforts: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for e in efforts {
        let clean = e.trim().to_ascii_lowercase();
        if !clean.is_empty() && EFFORTS.contains(&clean.as_str()) && !out.contains(&clean) {
            out.push(clean);
        }
    }
    out
}

fn push_unique_model(models: &mut Vec<String>, id: &str) {
    let clean = id.trim();
    if !clean.is_empty() && !models.iter().any(|m| m == clean) {
        models.push(clean.to_string());
    }
}

fn discover_provider_models(root: &Path, p: &ProviderSpec, found: Option<&Path>, cfg: &BrainConfig) -> ProviderModels {
    let is_dynamic_cli = matches!(p.id, "agy" | "claude" | "codex");
    let (listed, efforts_probed) = if p.id == "agy" {
        found.map(|bin| agy::MODELS.discover_probed(root, bin)).unwrap_or_default()
    } else if is_dynamic_cli {
        (found.map(|bin| model_cache::discover_provider(root, p.id, bin)).unwrap_or_default(), false)
    } else {
        (vec![], false)
    };

    let has_reported_efforts = listed.iter().any(|m| !m.efforts.is_empty());
    let mut models = vec![String::new()];
    let mut labels = BTreeMap::new();
    let mut efforts = BTreeMap::new();

    for m in &listed {
        let id = m.id.trim();
        if id.is_empty() { continue; }
        push_unique_model(&mut models, id);
        let label = m.label.trim();
        if !label.is_empty() && label != id {
            labels.entry(id.to_string()).or_insert_with(|| label.to_string());
        }
        if p.id == "agy" {
            efforts.entry(id.to_string()).or_insert_with(|| filter_brain_efforts(&agy::efforts_of_probed(&listed, efforts_probed, id)));
        } else if has_reported_efforts {
            efforts.entry(id.to_string()).or_insert_with(|| filter_brain_efforts(&m.efforts));
        }
    }

    if models.len() == 1 {
        for &m in p.models {
            push_unique_model(&mut models, m);
            if p.id == "agy" && !m.is_empty() && agy::efforts_of(&[], m).is_empty() {
                efforts.insert(m.to_string(), vec![]);
            }
        }
    }

    // Keep the active provider's saved model listed (normalized for agy) so legacy suffixed ids,
    // prior static aliases, or models saved before the cache warms echo cleanly without duplicates.
    if is_dynamic_cli && p.id == cfg.provider {
        let saved_raw = cfg.model.trim();
        if !saved_raw.is_empty() {
            let saved = if p.id == "agy" { agy::normalize_selection(saved_raw, "").0 } else { saved_raw.to_string() };
            if !saved.is_empty() && !models.iter().any(|m| m == &saved) {
                models.push(saved.clone());
                if p.id == "agy" && agy::efforts_of_probed(&listed, efforts_probed, &saved).is_empty() {
                    efforts.insert(saved, vec![]);
                }
            }
        }
    }

    ProviderModels { models, labels, efforts }
}

pub fn discover(root: &Path, cfg: &BrainConfig) -> Vec<Value> {
    let (custom_bin, override_bin, active_provider) = (cfg.custom.binary.trim(), cfg.binary.trim(), cfg.provider.as_str());
    std::thread::scope(|scope| {
        let handles: Vec<_> = CATALOG.iter().map(|p| scope.spawn(move || {
            let query = if p.id == "custom" { custom_bin }
                else if p.id == active_provider && !override_bin.is_empty() { override_bin }
                else { p.default_binary };
            let found = resolve_binary(root, query);
            let version = found.as_ref().map(|path| probe_version(root, path)).unwrap_or_default();
            let discovered = discover_provider_models(root, p, found.as_deref(), cfg);
            let mut entry = json!({
                "id": p.id, "label": p.label, "description": p.description, "default_binary": p.default_binary,
                "installed": found.is_some(),
                "binary_path": found.map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                "version": version, "models": discovered.models, "efforts": p.efforts,
                "supports_mcp_auto": p.supports_mcp_auto, "note": p.note,
            });
            if !discovered.labels.is_empty() {
                entry["model_labels"] = json!(discovered.labels);
            }
            if !discovered.efforts.is_empty() {
                entry["model_efforts"] = json!(discovered.efforts);
            }
            entry
        })).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::{testkit::write_exec_script, util};

    fn strs(v: &Value) -> Vec<String> { v.as_array().unwrap().iter().filter_map(|x| x.as_str().map(str::to_string)).collect() }

    #[test]
    fn discover_uses_dynamic_model_caches_falls_back_and_keeps_legacy_saved_models() {
        let root = util::test_root();
        let r = root.path();
        crate::base::testkit::hide_builtin_clis(r);
        let stub = |name: &str| write_exec_script(r, name, "#!/bin/sh\necho '1.0.0'\n");
        let agy_stub = stub("agy");
        let _ = (stub("claude"), stub("codex"));
        let bin_dir = agy_stub.parent().unwrap().to_string_lossy().into_owned();
        util::write_json(&r.join("config/runtime.json"), &json!({"extra_path": [bin_dir]})).unwrap();
        let (agy_bin, claude_bin, codex_bin) = (
            resolve_binary(r, "agy").unwrap(),
            resolve_binary(r, "claude").unwrap(),
            resolve_binary(r, "codex").unwrap(),
        );

        let find_prov = |cfg: &BrainConfig, id: &str| -> Value {
            discover(r, cfg).into_iter().find(|p| p["id"] == id).unwrap()
        };

        // 1. Empty caches fall back to static presets (with "" first) and keep saved dynamic models when unknown.
        let fallback_cfg = BrainConfig { provider: "agy".into(), model: "gemini-helium".into(), ..Default::default() };
        let agy_fb = find_prov(&fallback_cfg, "agy");
        let agy_fb_models = strs(&agy_fb["models"]);
        assert_eq!(agy_fb_models.first().map(String::as_str), Some(""));
        assert!(agy_fb_models.contains(&"gemini-4-neon".to_string()));
        assert!(agy_fb_models.contains(&"gemini-helium".to_string()), "saved model kept while cache is empty: {agy_fb_models:?}");
        assert_eq!(agy_fb["model_efforts"]["gemini-pro-orchestrator-neon"], json!([]));
        assert_eq!(strs(&find_prov(&fallback_cfg, "claude")["models"]), vec!["", "sonnet", "opus", "haiku"]);
        assert_eq!(strs(&find_prov(&fallback_cfg, "codex")["models"]), vec!["", "gpt-5.4", "gpt-5.3-codex", "o3"]);

        // 2. Populated runner caches are served non-blockingly with labels and brain-valid per-model efforts.
        util::write_json(&r.join("state/runner_models/agy.json"), &json!({
            "binary": agy_bin, "at": 1,
            "models": [
                {"id": "gemini-4-neon", "label": "Gemini Neon", "efforts": ["low", "medium", "high", "xhigh"]},
                {"id": "gemini-4-carbon", "label": "Gemini Carbon", "efforts": ["low", "medium", "high"]},
                {"id": "gemini-helium", "label": "Gemini Helium", "efforts": ["low", "medium", "high", "xhigh"]},
                {"id": "gemini-4-hydrogen", "label": "Gemini Hydrogen", "efforts": ["low", "medium", "high", "xhigh"]},
                {"id": "gemini-pro-orchestrator", "label": "Orchestrator (Carbon)"},
                {"id": "claude-opus-5-5", "label": "Claude Opus 5.5", "efforts": ["low", "medium", "high"]},
            ],
        })).unwrap();
        util::write_json(&r.join("state/runner_models/claude.json"), &json!({
            "binary": claude_bin, "at": 1,
            "models": [
                {"id": "claude-opus-5-6", "label": "Claude Opus 5.6", "efforts": ["low", "medium", "high", "xhigh", "max"]},
                {"id": "claude-haiku-4-5-20251001", "label": "Claude Haiku 4.5"},
            ],
        })).unwrap();
        util::write_json(&r.join("state/runner_models/codex.json"), &json!({
            "binary": codex_bin, "at": 1,
            "models": [
                {"id": "gpt-5.6-sol", "label": "gpt-5.6-sol", "efforts": ["low", "medium", "high", "xhigh", "max", "ultra"]},
                {"id": "grok-4.3", "label": "Grok 4.3", "efforts": ["none", "high"]},
            ],
        })).unwrap();

        // 3a. Legacy suffixed agy model whose family is in the dynamic list does not duplicate or appear raw.
        let legacy_in_list = BrainConfig { provider: "agy".into(), model: "gemini-4-hydrogen-medium".into(), ..Default::default() };
        let agy = find_prov(&legacy_in_list, "agy");
        assert_eq!(strs(&agy["models"]), vec![
            "", "gemini-4-neon", "gemini-4-carbon", "gemini-helium", "gemini-4-hydrogen",
            "gemini-pro-orchestrator", "claude-opus-5-5",
        ]);
        assert_eq!(agy["model_labels"]["gemini-helium"], json!("Gemini Helium"));
        assert_eq!(agy["model_labels"]["gemini-pro-orchestrator"], json!("Orchestrator (Carbon)"));
        assert_eq!(agy["model_labels"]["claude-opus-5-5"], json!("Claude Opus 5.5"));
        assert_eq!(agy["model_efforts"]["gemini-4-carbon"], json!(["low", "medium", "high"]));
        assert_eq!(agy["model_efforts"]["gemini-pro-orchestrator"], json!([]));

        let claude = find_prov(&legacy_in_list, "claude");
        assert_eq!(strs(&claude["models"]), vec!["", "claude-opus-5-6", "claude-haiku-4-5-20251001"]);
        assert_eq!(claude["model_efforts"]["claude-opus-5-6"], json!(["low", "medium", "high", "xhigh", "max"]));
        assert_eq!(claude["model_efforts"]["claude-haiku-4-5-20251001"], json!([]));

        let codex = find_prov(&legacy_in_list, "codex");
        assert_eq!(strs(&codex["models"]), vec!["", "gpt-5.6-sol", "grok-4.3"]);
        assert!(codex["model_labels"].get("gpt-5.6-sol").is_none(), "label equal to id is omitted");
        assert_eq!(codex["model_labels"]["grok-4.3"], json!("Grok 4.3"));
        assert_eq!(codex["model_efforts"]["gpt-5.6-sol"], json!(["low", "medium", "high", "xhigh", "max"]));
        assert_eq!(codex["model_efforts"]["grok-4.3"], json!(["high"]));

        // 3b. Legacy suffixed agy model NOT in dynamic list is preserved once under its normalized family id.
        let legacy_missing = BrainConfig { provider: "agy".into(), model: "gemini-3-legacy-medium".into(), ..Default::default() };
        let agy_missing = strs(&find_prov(&legacy_missing, "agy")["models"]);
        assert!(agy_missing.contains(&"gemini-3-legacy".to_string()) && !agy_missing.contains(&"gemini-3-legacy-medium".to_string()), "{agy_missing:?}");

        // 3c. Saved static alias on claude stays listed alongside dynamic models; opencode keeps custom input behavior.
        let claude_alias = BrainConfig { provider: "claude".into(), model: "opus".into(), ..Default::default() };
        assert_eq!(strs(&find_prov(&claude_alias, "claude")["models"]), vec!["", "claude-opus-5-6", "claude-haiku-4-5-20251001", "opus"]);
        let opencode_cfg = BrainConfig { provider: "opencode".into(), model: "anthropic/claude-sonnet-4".into(), ..Default::default() };
        assert_eq!(strs(&find_prov(&opencode_cfg, "opencode")["models"]), vec![""]);
    }
}
