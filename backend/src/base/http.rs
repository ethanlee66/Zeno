//! What a JSON endpoint returns, and the shape of its errors.
use serde_json::{Value, json};

pub type Http = (u16, Value);

/// Generic machine code for an HTTP error status, used when the caller gives no specific `code`.
pub fn status_code(status: u16) -> &'static str {
    match status {
        400 => "bad_request", 401 => "unauthorized", 403 => "forbidden", 404 => "not_found", 405 => "method_not_allowed",
        408 => "timeout", 409 => "state_conflict", 413 => "payload_too_large", 415 => "unsupported_media_type",
        429 => "rate_limited", 501 => "not_implemented", 502 => "upstream_failed", 503 => "unavailable",
        500..=599 => "internal_error", _ => "error",
    }
}
/// `{"ok": false, "code": <generic by status>, "error": message}`; prefer [`error_code`] / [`error_tr`] for new code.
pub fn error(status: u16, message: impl Into<String>) -> Http { code_err(status, status_code(status), message.into()) }
pub fn error_code(status: u16, code: &str, msg: impl Into<Value>) -> Http { code_err(status, code, msg) }
/// Localized error: `code` is the stable machine code and also the catalog key (`err.<code>`).
pub fn error_tr(root: &std::path::Path, status: u16, code: &str, args: &[(&str, &str)]) -> Http {
    code_err(status, code, crate::base::i18n::t(root, &format!("err.{code}"), args))
}
fn code_err(status: u16, code: &str, msg: impl Into<Value>) -> Http { (status, json!({"ok": false, "code": code, "error": msg.into()})) }
