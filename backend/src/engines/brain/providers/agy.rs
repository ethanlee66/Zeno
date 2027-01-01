//! The Antigravity CLI: its executable, model list, effort levels and denied actions.
use super::{EFFORTS, model_list::{CliModel, ModelList}, resolve_binary};
use crate::{
    base::{runtime, util::{Result, expand, first_str, s, trim_opt}},
    data::records::runner::{RUNNER_STRIP_ENV, valid_model_token},
};
use serde_json::Value;
use std::{collections::BTreeMap, path::{Path, PathBuf}};

pub(crate) fn runner_cfg(root: &Path) -> Value {
    runtime::config(root)["task_runner"]["runners"]["agy"].clone()
}

pub fn find_binary(root: &Path) -> Result<PathBuf> {
    let cfg = runner_cfg(root);
    let configured = s(&cfg["binary"]);
    if let Some(raw) = trim_opt(Some(&configured)) {
        return resolve_binary(root, raw)
            .ok_or_else(|| format!("config/runtime.json 配置的 agy binary 不存在：{}", expand(raw).display()));
    }
    resolve_binary(root, "agy")
        .ok_or_else(|| "未找到 agy CLI（已检查 PATH 与常用目录），请先安装 Antigravity CLI，或在「设置 → 常规 → 网络与快捷键」补充额外 PATH，或在 config/runtime.json 配置 task_runner.runners.agy.binary".into())
}

/// `agy models` takes about 11 seconds.
const MODEL_PROBE_TIMEOUT_SECS: f64 = 30.0;

pub(crate) static MODELS: ModelList = ModelList::new("state/runner_models/agy.json", probe_cli_models);

fn effort_rank(effort: &str) -> Option<usize> { EFFORTS.iter().position(|e| *e == effort) }

/// Efforts of a model as `agy models` listed them (none = no effort setting). A model it did not list, or a legacy
/// cache saved before efforts were probed (`!efforts_probed` and no model carries efforts), gets the usual ones; no
/// agy model takes `max`.
pub(crate) fn efforts_of_probed(listed: &[CliModel], efforts_probed: bool, model: &str) -> Vec<String> {
    if model.to_ascii_lowercase().contains("orchestrator") { return vec![]; }
    let reported = efforts_probed || listed.iter().any(|m| !m.efforts.is_empty());
    listed.iter().find(|m| reported && m.id == model)
        .map_or_else(|| runtime::strings(&["low", "medium", "high", "xhigh"]), |m| m.efforts.clone())
}

pub(crate) fn efforts_of(listed: &[CliModel], model: &str) -> Vec<String> {
    efforts_of_probed(listed, false, model)
}

/// `effort`, or the highest supported one below it; a value that is no effort at all stays as it is.
pub fn lower_effort<S: AsRef<str>>(effort: &str, supported: &[S]) -> String {
    let effort = effort.trim().to_ascii_lowercase();
    let rank = effort_rank(&effort);
    supported.iter().map(AsRef::as_ref).filter(|e| effort_rank(e).is_some_and(|r| Some(r) <= rank))
        .max_by_key(|e| effort_rank(e)).map(str::to_string).unwrap_or(effort)
}

/// Effort to launch `model` (without suffix) with, going by the last known list; empty when it takes none.
pub(crate) fn launch_effort(root: &Path, bin: &Path, model: &str, effort: &str) -> String {
    let (listed, probed) = MODELS.known_probed(root, bin);
    let supported = efforts_of_probed(&listed, probed, model);
    if supported.is_empty() { String::new() } else { lower_effort(effort, &supported) }
}

/// Detects `agy` rejecting `--effort` for the requested model (single-tier model, uncached catalog, or an older CLI
/// build that only accepts effort-suffixed model IDs).
pub(crate) fn effort_unsupported_error(stderr: &str, stdout: &str) -> bool {
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    combined.contains("is not supported for model") && combined.contains("--effort")
}

/// Builds fallback argv after `agy` rejects `--effort`: if `listed` shows the model has that effort variant (e.g.
/// `gemini-4-neon-high`), tries `--model <family>-<effort>` without `--effort`; otherwise drops `--effort`.
pub(crate) fn retry_args_without_unsupported_effort(args: &[String], listed: &[CliModel]) -> Option<Vec<String>> {
    let effort_idx = args.iter().position(|a| a == "--effort")?;
    let effort_val = args.get(effort_idx + 1).map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let model_idx = args.iter().position(|a| a == "--model");
    let model_val = model_idx.and_then(|i| args.get(i + 1)).map(|s| s.trim()).unwrap_or("");
    let use_suffixed = !model_val.is_empty()
        && !effort_val.is_empty()
        && split_effort(model_val).is_none()
        && listed.iter().any(|m| m.id == model_val && m.efforts.iter().any(|e| e.eq_ignore_ascii_case(&effort_val)));

    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if i == effort_idx {
            i += 2;
            continue;
        }
        if use_suffixed && Some(i) == model_idx && i + 1 < args.len() {
            out.push(args[i].clone());
            out.push(format!("{model_val}-{effort_val}"));
            i += 2;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    Some(out)
}

/// Splits an effort-suffixed id (`gemini-4-neon-high`) into family and effort.
fn split_effort(model: &str) -> Option<(&str, &str)> {
    model.rsplit_once('-').filter(|(base, suf)| !base.is_empty() && matches!(*suf, "low" | "medium" | "high" | "xhigh" | "max" | "none"))
}

/// `(family, effort)` of a stored or requested selection: an effort suffix moves out of the model id, an explicit
/// effort wins over it. `--effort` has no `none`, so that suffix is dropped.
pub fn normalize_selection(model: &str, effort: &str) -> (String, String) {
    let (model, effort) = (model.trim(), effort.trim());
    let Some((family, suffix)) = split_effort(model) else { return (model.into(), effort.into()) };
    let suffix = if suffix == "none" { "" } else { suffix };
    (family.into(), if effort.is_empty() { suffix } else { effort }.into())
}

/// `agy models` output (`<id>\t<label>` per line, or bare ids) as deduplicated model families
/// with the efforts each one has a line for.
pub(crate) fn parse_cli_models(stdout: &str) -> Vec<CliModel> {
    let mut out: Vec<CliModel> = vec![];
    for line in stdout.lines() {
        let line = line.trim().trim_start_matches(['*', '-', '•', ' ']);
        let (head, label) = line.split_once('\t').map_or((line, ""), |(id, l)| (id, l.trim()));
        let token = head.split_whitespace().next().unwrap_or("");
        if !valid_model_token(token) || !(token.contains('-') || token.contains('/')) || token.eq_ignore_ascii_case("fetching") { continue; }
        let (id, effort, label) = match split_effort(token) {
            Some((family, effort)) => (family, effort, label.strip_suffix(')').and_then(|l| l.rsplit_once(" ("))
                .filter(|(_, paren)| paren.eq_ignore_ascii_case(effort)).map_or(label, |(base, _)| base)),
            None => (token, "", label),
        };
        let at = out.iter().position(|m| m.id == id).unwrap_or_else(|| {
            out.push(CliModel { id: id.into(), label: label.into(), ..Default::default() });
            out.len() - 1
        });
        let efforts = &mut out[at].efforts;
        if !matches!(effort, "" | "none") && !efforts.iter().any(|e| e == effort) { efforts.push(effort.into()); }
    }
    for m in &mut out { m.efforts.sort_by_key(|e| effort_rank(e)); }
    out
}

pub(crate) fn probe_cli_models(root: &Path, bin: &Path) -> Vec<CliModel> {
    let args = vec![bin.to_string_lossy().into_owned(), "models".into()];
    let out = runtime::run_with_env(root, &args, MODEL_PROBE_TIMEOUT_SECS, None, None, &BTreeMap::new(), RUNNER_STRIP_ENV);
    if out.code == 0 { parse_cli_models(&out.stdout) } else { vec![] }
}

pub(crate) fn extract_denied_actions(val: &Value) -> Vec<String> {
    let mut out = vec![];
    for item in val.as_array().into_iter().flatten() {
        let label = if let Some(raw) = item.as_str() {
            raw.trim().to_string()
        } else {
            let display = first_str(item, &["display_name", "displayName", "tool", "name"]).map(str::trim).unwrap_or("");
            let action = first_str(item, &["action", "permission", "kind"]).map(str::trim).unwrap_or("");
            match (display.is_empty(), action.is_empty()) {
                (false, false) if !display.eq_ignore_ascii_case(action) => format!("{display} ({action})"),
                (false, _) => display.to_string(),
                (true, false) => action.to_string(),
                (true, true) => String::new(),
            }
        };
        if !label.is_empty() && !out.contains(&label) {
            out.push(label);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_moves_the_effort_suffix_out_of_the_model() {
        for (model, effort, want) in [
            ("gemini-4-neon-medium", "", ("gemini-4-neon", "medium")), ("gemini-4-neon-medium", "high", ("gemini-4-neon", "high")),
            ("gemini-4-neon", "low", ("gemini-4-neon", "low")), ("gemini-pro-orchestrator-neon", "", ("gemini-pro-orchestrator-neon", "")),
            ("gemini-4-neon-none", "", ("gemini-4-neon", "")), ("", "", ("", "")),
        ] {
            assert_eq!(normalize_selection(model, effort), (want.0.to_string(), want.1.to_string()), "{model}/{effort}");
        }
    }

    #[test]
    fn probed_single_tier_models_report_no_efforts_and_retry_drops_or_suffixes_effort() {
        let single_tier = vec![CliModel { id: "gemini-4-neon".into(), label: "Gemini Neon".into(), efforts: vec![], default_effort: None }];
        assert!(efforts_of_probed(&single_tier, true, "gemini-4-neon").is_empty());
        assert!(!efforts_of_probed(&single_tier, false, "gemini-4-neon").is_empty(), "legacy cache keeps fallback");

        let base_args = runtime::strings(&["agy", "--model", "gemini-4-neon", "--effort", "high", "--sandbox"]);
        assert!(effort_unsupported_error(
            r#"invalid model selection (--model "gemini-4-neon" --effort "high"): --effort is not supported for model "gemini-4-neon""#,
            "",
        ));
        assert!(!effort_unsupported_error("authentication required", ""));

        // When listed has no effort variants for the model, drop `--effort` completely.
        assert_eq!(
            retry_args_without_unsupported_effort(&base_args, &single_tier),
            Some(runtime::strings(&["agy", "--model", "gemini-4-neon", "--sandbox"])),
        );

        // When listed knows the suffixed variant, try `--model <family>-<effort>` without `--effort`.
        let with_efforts = vec![CliModel {
            id: "gemini-4-neon".into(),
            label: "Gemini Neon".into(),
            efforts: runtime::strings(&["low", "high"]),
            default_effort: None,
        }];
        assert_eq!(
            retry_args_without_unsupported_effort(&base_args, &with_efforts),
            Some(runtime::strings(&["agy", "--model", "gemini-4-neon-high", "--sandbox"])),
        );
        assert_eq!(retry_args_without_unsupported_effort(&runtime::strings(&["agy", "--model", "gemini-4-neon"]), &with_efforts), None);
    }
}
