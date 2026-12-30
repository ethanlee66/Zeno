//! `fetch` (docs/design/collector-plugins.md §3.4): asks the plugin for the file or image of one collected message. What
//! it answers is checked here, `attachments` stores it.
use super::{host::Host, intake::still_allowed};
use crate::{base::{timestamps, util::s}, data::attachment_store::{self as att, Located, Match}};
use serde_json::{Value, json};
use std::path::Path;

const FETCH_SECS: f64 = 30.0;
const MAX_FILES: usize = 5;

/// `Several`: the owner picks, best guess first.
pub(crate) enum Fetched { One(Located, Match), Several(Vec<Located>), Missing(&'static str, u64) }

/// Whether the plugin in use can be asked for the file of this row: one of its own messages, or one with an `attachment`.
pub(crate) fn can_fetch(root: &Path, row: &Value) -> bool {
    (row["source"] == "plugin" || row["attachment"].is_object()) && Host::capable(root, "fetch").is_some()
}
/// Whether the privacy policy still allows it; asked before the program starts.
pub(crate) fn may_fetch(root: &Path, row: &Value) -> bool { still_allowed(root, row) }

/// One plain name inside the working directory: no folder, drive or stream.
fn plain_name(name: &str) -> bool { !matches!(name, "" | "." | "..") && name.len() <= 255 && !name.contains(['/', '\\', ':']) && !name.contains(char::is_control) }

/// Lets the plugin copy the attachment of message `sid` into `dir`. A failing plugin counts as `not_found`.
pub(crate) fn fetch(root: &Path, row: &Value, sid: &str, dir: &Path) -> Fetched {
    let missing = Fetched::Missing(att::REASON_NOT_FOUND, 0);
    let Some(Ok(host)) = Host::capable(root, "fetch") else { return missing };
    let input = json!({
        "attachment": if row["attachment"].is_object() { row["attachment"].clone() } else { json!({}) },
        "id": sid.split_once(':').map_or(sid, |(_, id)| id), "chat_id": s(&row["chat_username"]),
        "timestamp": timestamps::parse(&row["timestamp"]).map_or(0, |t| t.micros.div_euclid(1_000_000)),
        "max_bytes": att::MAX_FILE_BYTES, "max_files": MAX_FILES,
    }).to_string();
    let Ok(answer) = host.call_in(dir, "fetch", FETCH_SECS, Some(&input)) else { return missing };
    let Some(files) = answer["files"].as_array() else { return missing };
    if files.is_empty() {
        let reason = [att::REASON_TOO_LARGE, att::REASON_UNSUPPORTED].into_iter().find(|r| answer["reason"] == *r).unwrap_or(att::REASON_NOT_FOUND);
        return Fetched::Missing(reason, answer["size"].as_u64().unwrap_or(0));
    }
    // Links, folders and files that are too large are refused when they are read.
    let mut found: Vec<Located> = files.iter().take(MAX_FILES).filter_map(|f| {
        let path = f["path"].as_str().filter(|p| plain_name(p))?;
        Some(Located { name: s(&f["name"]).trim().into(), path: dir.join(path), modified: f["modified"].as_i64().unwrap_or(0) })
    }).collect();
    let matched = match answer["match"].as_str() {
        _ if files.len() > 1 => None,
        Some(att::MATCH_EXACT) => Some(Match::exact()),
        Some(att::MATCH_SIZE_TIME) => Some(Match { kind: att::MATCH_SIZE_TIME.into(), confidence: 0.9, ..Match::default() }),
        _ => None,
    };
    match (matched, found.pop()) {
        (_, None) => missing,
        (Some(m), Some(file)) => Fetched::One(file, m),
        (None, Some(last)) => { found.push(last); Fetched::Several(found) }
    }
}
