//! Task cards and task groups of replies written before Zeno dispatched work itself: read only, for display.
use super::ChatRecord;
use crate::{base::util, data::{card_store, records::card::ActionProposal, todos::Todos}};
use serde_json::{Value, json};
use std::{fs, path::Path};

/// Fences that drafted a card or a group.
const FENCES: &[&str] = &["```zeno_session_proposal", "```zeno-session-proposal", "```zeno_task_group", "```zeno-task-group"];

/// The reply without its card fences.
pub(super) fn strip(text: &str) -> String {
    if !FENCES.iter().any(|f| text.contains(f)) { return text.into(); }
    let mut inside = false;
    let kept: Vec<&str> = text.lines().filter(|line| {
        let line = line.trim();
        if inside { inside = line != "```"; return false; }
        inside = FENCES.contains(&line);
        !inside
    }).collect();
    kept.join("\n").trim().into()
}

/// `{group: {id, goal}, children, review}` of the group `gid`, in whichever workspace it was stored.
fn group(root: &Path, gid: &str) -> Option<Value> {
    if !gid.starts_with("g_") || !util::valid_store_id(gid) { return None; }
    let g = fs::read_dir(root.join("state/task_groups")).ok()?.flatten().map(|d| d.path().join(format!("{gid}.json")))
        .find(|p| p.is_file()).map(|p| util::read_json(&p))?;
    let card = |id: &Value| {
        let id = id.as_str()?;
        card_store::read_proposal(root, g["card_domains"][id].as_str().or(g["domain"].as_str())?, id).ok().flatten()
    };
    Some(json!({
        "group": {"id": gid, "goal": g["goal"]}, "review": card(&g["review_id"]),
        "children": g["children"].as_array().into_iter().flatten().filter_map(card).collect::<Vec<_>>(),
    }))
}

/// Prepares stored records for display: fences removed, cards (`proposals`) and groups (`task_groups`) as they are now.
pub(super) fn hydrate(root: &Path, domain: &str, msgs: &mut [Value], recs: &[ChatRecord]) {
    let mut doms = vec![domain.to_string()];
    if let Ok(reg) = Todos::new(root).registry() {
        doms.extend(reg.domains.into_iter().map(|d| d.id).filter(|d| d != domain));
    }
    doms.retain(|d| d != "all");
    for (msg, rec) in msgs.iter_mut().zip(recs) {
        if rec.role == "assistant" { msg["content"] = json!(strip(&rec.content)); }
        let cards: Vec<ActionProposal> = rec.proposal_ids.iter()
            .filter_map(|pid| doms.iter().find_map(|d| card_store::read_proposal(root, d, pid).ok().flatten())).collect();
        if !cards.is_empty() { msg["proposals"] = json!(cards); }
        let groups: Vec<Value> = rec.group_ids.iter().filter_map(|gid| group(root, gid)).collect();
        if !groups.is_empty() { msg["task_groups"] = json!(groups); }
    }
}
