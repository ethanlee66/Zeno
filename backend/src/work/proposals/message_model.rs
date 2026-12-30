//! Which model a message to a session asks for, compared with the one the session runs.
use super::{ActionProposal, parse_model_options_value, records::{non_empty_str, non_empty_value}};
use crate::{base::util::s, data::records::task, engines::task_models};
use serde_json::Value;

/// `(provider, model)` a session runs: the receipt, else the card.
pub(super) fn session_model(doc: &ActionProposal) -> (Option<String>, Option<String>) {
    let r = doc.receipt.as_ref();
    let pick = |receipt: Option<&String>, card: Option<&String>| non_empty_str(receipt.map(String::as_str)).or_else(|| non_empty_str(card.map(String::as_str))).map(str::to_string);
    (pick(r.and_then(|r| r.provider.as_ref()), doc.payload.provider.as_ref()), pick(r.and_then(|r| r.model.as_ref()), doc.payload.model.as_ref()))
}

/// Whether a message names another provider / model / options than its session runs. Absent keys are unchanged; the
/// console sends back what the receipt (else the card) shows, and only the first model option.
pub(crate) fn model_changed(doc: &ActionProposal, body: &Value) -> bool {
    let (provider, model) = session_model(doc);
    let differs = |key: &str, current: &Option<String>, card: &Option<String>| body.get(key).map(non_empty_value).is_some_and(|v| v != *current && v != *card);
    differs("provider", &provider, &doc.payload.provider) || differs("model", &model, &doc.payload.model)
        || body.get("model_options").filter(|v| v.is_object()).map(parse_model_options_value)
            .is_some_and(|o| o != doc.payload.model_options && !o.iter().eq(doc.payload.model_options.iter().take(1)))
}

pub(super) fn picked_source(has_model: bool) -> &'static str { if has_model { task::EXPLICIT } else { task::RUNNER_DEFAULT } }
/// The source [`super::with_default_model`] resolved for this message, if it did.
pub(super) fn body_model_source(body: &Value) -> Option<&'static str> {
    let raw = s(&body["model_source"]);
    [task_models::TYPE_DEFAULT, task_models::GLOBAL_DEFAULT, task::RUNNER_DEFAULT].into_iter().find(|k| *k == raw)
}
