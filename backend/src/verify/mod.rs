//! Task-session configuration, repository self-check policy, git status helpers, and design-first plan endpoints.
pub mod config;
pub mod design;
pub mod evidence;
pub mod git_snap;
pub mod policy;
pub mod settings;

use crate::{
    http::Http, proposals, todos::Todos,
    util::{self, Result, iso_now},
};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn err(status: u16, code: &str, msg: impl Into<String>) -> Http {
    (status, json!({"ok": false, "code": code, "error": msg.into()}))
}

fn minutes_since(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_minutes())
        .unwrap_or(0)
}

fn short_nonce() -> String {
    util::sha256(format!("{}|{}|{:?}", iso_now(), std::process::id(), std::time::Instant::now()), 10)
}

pub(crate) fn runner_opt(runner_id: &str) -> Option<&str> {
    let s = runner_id.trim();
    (!s.is_empty()).then_some(s)
}

/// Routes `/api/proposals/:domain/:id/design[/approve|/revise]`; `None` = not a design path.
pub fn route(root: &Path, method: &str, path: &str, body: &Value) -> Option<Result<Http>> {
    let rest = path.strip_prefix("/api/proposals/")?;
    let segs: Vec<&str> = rest.split('/').collect();
    let (raw_dom, pid, tail) = match segs.as_slice() {
        [d, i, "design"] => (*d, *i, "design"),
        [d, i, "design", "approve"] => (*d, *i, "design_approve"),
        [d, i, "design", "revise"] => (*d, *i, "design_revise"),
        _ => return None,
    };
    Some((|| {
        if !proposals::valid_proposal_id(pid) {
            return Ok(err(400, "invalid", "proposal id 格式无效"));
        }
        let Some(domain) = (!matches!(raw_dom.trim(), "" | "all"))
            .then(|| Todos::new(root).lookup(raw_dom))
            .transpose()?
            .flatten()
        else {
            return Ok(err(400, "invalid_domain", "domain 必须为单一明确域"));
        };
        match (method, tail) {
            ("GET", "design") => design::api_get(root, &domain, pid),
            ("POST", "design_approve") => design::api_send(root, &domain, pid, body, true),
            ("POST", "design_revise") => design::api_send(root, &domain, pid, body, false),
            _ => Ok(err(405, "method_not_allowed", "method not allowed")),
        }
    })())
}
