//! Tool-call arguments as the console shows and stores them: secrets removed, long values cut. Shared by the Ask Zeno
//! stream decoder (`brain::providers`) and the session event recorder (`runners::events`).
use crate::base::util::{self, s};
use serde_json::{Map, Value, json};

pub(crate) struct Limits {
    pub max_args: usize,
    pub text_chars: usize,
    /// For arrays and objects, which are kept as JSON text.
    pub nested_chars: usize,
    pub keep_line_breaks: bool,
}

/// Step lists of progress updates (`steps` / `todos`): the console shows them as a checklist, so keep them whole.
const MAX_PLAN_CHARS: usize = 6000;

/// One line without secrets, at most `max_chars` long.
pub(crate) fn compact(raw: &str, max_chars: usize) -> String { cut(&util::clean(&util::redact_secret_patterns(raw)), max_chars) }

fn cut(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars { text.into() } else { util::clip(text, max_chars.saturating_sub(1)) }
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    ["token", "secret", "password", "passwd", "api_key", "apikey", "auth", "cookie", "credential"].iter().any(|k| lower.contains(k))
}

pub(crate) fn sanitize(args: &Value, limits: &Limits) -> Value {
    let Some(map) = args.as_object() else { return json!({}) };
    let clean = |key: &str, value: &Value| match value {
        _ if is_sensitive_key(key) => json!("<redacted>"),
        Value::String(text) if limits.keep_line_breaks => json!(cut(util::redact_secret_patterns(text).trim(), limits.text_chars)),
        Value::String(text) => json!(compact(text, limits.text_chars)),
        Value::Array(_) | Value::Object(_) => {
            let max = if matches!(key, "steps" | "todos") { MAX_PLAN_CHARS } else { limits.nested_chars };
            json!(compact(&value.to_string(), max))
        }
        Value::Bool(_) | Value::Number(_) | Value::Null => value.clone(),
    };
    let kept = map.iter().filter(|(_, v)| !v.is_null()).take(limits.max_args);
    Value::Object(kept.map(|(k, v)| (k.clone(), clean(k, v))).collect::<Map<_, _>>())
}

/// Arguments of an agy step, with the roles and types of the sub-agents it starts.
pub(crate) fn sanitize_agy_step(step: &Value, limits: &Limits) -> Value {
    let mut args = sanitize(&step["tool_info"]["parameters"], limits);
    let (Some(agents), Some(out)) = (step["subagent_info"]["subagents"].as_array(), args.as_object_mut()) else { return args };
    let joined = |keys: &[&str], max_chars: usize| {
        let names = agents.iter().filter_map(|a| keys.iter().map(|k| s(&a[*k])).find(|v| !v.is_empty()));
        names.map(|v| compact(&v, max_chars)).collect::<Vec<_>>().join(", ")
    };
    for (key, alias, text) in [("role", "Role", joined(&["role", "type_name"], 80)), ("type", "TypeName", joined(&["type_name"], 48))] {
        if !text.is_empty() && !out.contains_key(key) && !out.contains_key(alias) {
            out.insert(key.into(), json!(text));
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Limits = Limits { max_args: 10, text_chars: 20, nested_chars: 20, keep_line_breaks: false };

    #[test]
    fn long_values_are_cut_but_step_lists_stay_readable() {
        let steps: Vec<Value> = (0..40).map(|i| json!({"title": format!("Step number {i} with a long title"), "status": "pending"})).collect();
        let args = sanitize(&json!({"steps": steps, "todos": steps, "files": steps, "text": "a\nb".repeat(20), "n": 3, "gone": null, "api_key": "k"}), &SMALL);
        for key in ["steps", "todos"] {
            let kept: Vec<Value> = serde_json::from_str(args[key].as_str().unwrap()).unwrap();
            assert_eq!(kept.len(), 40, "{key}");
        }
        assert!(s(&args["files"]).chars().count() <= 20 && s(&args["text"]).chars().count() <= 20, "{args}");
        assert_eq!((&args["n"], &args["api_key"], args.get("gone")), (&json!(3), &json!("<redacted>"), None));
    }

    #[test]
    fn line_breaks_are_kept_only_where_asked() {
        let args = json!({"command": " a\nb "});
        assert_eq!(sanitize(&args, &SMALL)["command"], "a b");
        assert_eq!(sanitize(&args, &Limits { keep_line_breaks: true, ..SMALL })["command"], "a\nb");
    }
}
