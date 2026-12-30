//! `search` (docs/design/collector-plugins.md §3.5): looks through everything the source holds. The results take the same
//! way as collected messages, but nothing is stored.
use super::{host::Host, intake::{Intake, Row}};
use crate::{base::{rules, util::Result, wechat_policy::Policy}, data::todos::Todos};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::{cmp::Reverse, path::Path};

/// Matches asked for, whatever the caller wants to see: the plugin knows neither workspaces nor the privacy lists, so
/// with a small number busy denied chats would push the wanted messages out.
const ASKED: usize = 1000;
/// What a result shows of a message: neither the chat's id nor what the plugin needs to find an attachment.
const FIELDS: [&str; 8] = ["id", "timestamp", "chat_name", "chat_type", "sender", "direction", "content", "at_me"];

/// The newest `limit` messages of `domain` with `keyword` in chats matching `chat` (one of them may be empty), newest
/// first, or in chronological order without a keyword. `None`: the plugin is off or cannot search. The error must not
/// reach an agent.
pub fn search(root: &Path, domain: &str, keyword: &str, chat: &str, since_ts: i64, limit: usize, timeout_secs: f64) -> Option<Result<Vec<Value>>> {
    let host = Host::capable(root, "search")?.map_err(|f| f.text());
    Some(host.and_then(|host| run(root, &host, domain, (keyword.trim(), chat.trim(), since_ts), limit, timeout_secs)))
}

fn run(root: &Path, host: &Host, domain: &str, (keyword, chat, since): (&str, &str, i64), limit: usize, secs: f64) -> Result<Vec<Value>> {
    // Before the program runs: without a readable policy nothing may be looked at.
    let (policy, reg) = (Policy::of_root(root)?, Todos::new(root).registry()?);
    let compiled = rules::compile_with(&rules::load(root)?, &policy.path)?;
    let intake = Intake::new(root, &policy, &reg, &compiled, host.id_prefix);
    let input = json!({"keyword": keyword, "chat": chat, "since": since, "limit": ASKED}).to_string();
    let answer = host.call("search", secs, Some(&input)).map_err(|f| f.text())?;
    let rows = answer["messages"].as_array().ok_or_else(|| host.tr("plugin.bad_search", &[]).text())?;
    let (needle, mut seen, mut kept) = (keyword.to_lowercase(), IndexSet::new(), vec![]);
    for m in rows.iter().take(ASKED) {
        let Row::Kept(item) = intake.row(m, &seen)? else { continue };
        // Redaction may have removed the keyword; a match would tell what it hides.
        let has = |k: &str| item[k].as_str().is_some_and(|t| t.to_lowercase().contains(&needle));
        if item["domain"] != domain || !(has("content") || has("chat_name")) { continue; }
        seen.insert(crate::base::util::s(&item["id"]));
        kept.push((m["timestamp"].as_i64().unwrap_or(0), item));
    }
    kept.sort_by_key(|(at, _)| Reverse(*at));
    kept.truncate(limit);
    if keyword.is_empty() { kept.reverse(); }
    Ok(kept.into_iter().map(|(_, item)| FIELDS.iter().map(|k| (k.to_string(), item[*k].clone())).collect::<serde_json::Map<_, _>>().into()).collect())
}
