//! Configuration editing with optimistic versions, reference checks, backups and rollback.
use crate::{
    base::{rules, sources::{self, Connection}, store::StoreError, util::{self, Result}, wechat_policy},
    data::projects,
};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

mod save;
mod validate;
mod views;

pub use save::{save, merge};
pub use validate::next_connection_id;
pub(crate) use validate::validate_domains;
pub use views::{connections_view, routing_view, Usage, usage, get};

const MASK: &str = "••••";
type Places = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

fn ver(b: &[u8]) -> String { if b.is_empty() { String::new() } else { util::sha(b, 16) } }
fn obj(v: &Value) -> Value { if v.is_object() { v.clone() } else { json!({}) } }
fn json_bytes(v: &Value) -> Vec<u8> { let mut b = serde_json::to_vec_pretty(v).unwrap(); b.push(b'\n'); b }
fn prefixed(p: &str, f: &str) -> String { if f.is_empty() { p.into() } else { format!("{p}.{f}") } }
fn norm_rel(raw: &str) -> String { raw.split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/") }
/// Order-sensitive content comparison (formatting ignored): serde_json maps compare order-insensitively.
fn same_json(a: &Value, b: &Value) -> bool { serde_json::to_string(a).ok() == serde_json::to_string(b).ok() }
fn conn_norm(conns: &[Connection]) -> Vec<Value> { conns.iter().map(sources::connection_json).collect() }

/// The file the console edits: the real config, or — before it exists — what the backend runs on instead: the
/// built-in single `personal` registry for domains (`builtin`), nothing for sources (`missing`).
fn effective(root: &Path, name: &str) -> Result<(&'static str, Vec<u8>)> {
    let primary = root.join(format!("config/{name}.json"));
    if primary.is_file() { return Ok(("file", util::read(&primary)?)); }
    if name == "domains" { return Ok(("builtin", json_bytes(&crate::base::config::builtin_domains(root)))); }
    Ok(("missing", vec![]))
}

pub fn versions(root: &Path) -> Result<Value> {
    Ok(json!({
        "domains": ver(&effective(root, "domains")?.1), "sources": ver(&effective(root, "sources")?.1),
        "buckets": ver(&util::read(&rules::path(root))?), "policy": ver(&util::read(&wechat_policy::path(root))?),
        "repos": ver(&util::read(&root.join(projects::REPOS_FILE))?),
    }))
}

fn document(bytes: &[u8], name: &str) -> Result<Value> {
    if bytes.is_empty() { return Ok(json!({})); }
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| format!("{name} 不是合法 JSON，请先手动修复该文件"))?;
    if !doc.is_object() { return Err(format!("{name} 顶层必须是对象，请先手动修复该文件")); }
    Ok(doc)
}

pub(crate) struct EditError { code: &'static str, pub(crate) message: String, pub(crate) field: Option<String> }
pub(crate) type EditResult<T> = std::result::Result<T, EditError>;
impl EditError {
    fn new(code: &'static str, message: impl Into<String>, field: Option<String>) -> Self { Self { code, message: message.into(), field } }
}
impl From<String> for EditError { fn from(m: String) -> Self { Self::new("invalid", m, None) } }
impl From<StoreError> for EditError {
    fn from(e: StoreError) -> Self {
        match e { StoreError::Config { field, message } => invalid(message, field), other => other.to_string().into() }
    }
}
fn invalid(message: impl Into<String>, field: impl Into<String>) -> EditError {
    EditError::new("invalid", message, Some(field.into()))
}

#[cfg(test)]
mod tests;
