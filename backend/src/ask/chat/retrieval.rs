//! Finding messages and notes that match the question.
use super::RETRIEVAL_MAX_CHARS;
use crate::data::chat_log::text::one_line;
use crate::{
    base::{config::Domains, events::{array, message_domain}, i18n::Locale, prompts, timestamps, util::{first_str, s}},
    data::todos::Todos,
    channels::{inbox_rows, sync::plugin},
};
use serde_json::{Value, json};
use std::path::Path;
#[cfg(test)]
use super::{SCANNED_DOMAINS, WECHAT_LOADS};

const RETRIEVAL_MAX_SNIPPETS: usize = 20;

pub(super) fn load_recent_wechat(root: &Path) -> Vec<Value> {
    #[cfg(test)]
    WECHAT_LOADS.with(|c| c.set(c.get() + 1));
    inbox_rows::wechat_rows(root, 168, 500).into_iter().rev().collect()
}

fn scored_domain_messages(root: &Path, reg: &Domains, wechat: &[Value], domain_id: &str, keywords: &[String], min_score: usize) -> Vec<(usize, Value)> {
    #[cfg(test)]
    SCANNED_DOMAINS.with(|d| d.borrow_mut().push(domain_id.into()));
    let lowered: Vec<String> = keywords.iter().map(|k| k.trim().to_lowercase()).filter(|k| !k.is_empty()).collect();
    if lowered.is_empty() || domain_id == "all" { return vec![]; }
    let (min_score, mut scored) = (min_score.max(1), vec![]);
    let mut push_hit = |channel: &str, ts_key: &str, with_chat_id: bool, r: &Value| {
        let hay = format!("{} {} {}", s(&r["chat_name"]), s(&r["sender"]), s(&r["content"])).to_lowercase();
        let sc = lowered.iter().filter(|k| hay.contains(k.as_str())).count();
        if sc >= min_score {
            let mut hit = json!({"domain": domain_id, "channel": channel, "id": r["id"], "timestamp": r[ts_key], "chat": r["chat_name"], "sender": r["sender"], "content": s(&r["content"])});
            if with_chat_id { hit["chat_id"] = r["chat_id"].clone(); }
            scored.push((sc, hit));
        }
    };
    for r in wechat.iter().filter(|r| message_domain(reg, &r["domain"]).is_some_and(|d| d == domain_id)) {
        push_hit("wechat", "timestamp", false, r);
    }
    if let Some(d) = reg.domains.iter().find(|d| d.id == domain_id) {
        for r in array(&inbox_rows::feishu(root, &d.inbox, 7)["window_messages"]) { push_hit("feishu", "create_time", true, r); }
        for (k, r) in crate::base::chat_rows::recent(root, &d.inbox, 168) { push_hit(k.kind, "create_time", true, &r); }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored
}

/// Messages from before Zeno collected them: the WeChat collector plugin's own search, if it has one.
fn source_domain_messages(root: &Path, domain_id: &str, keywords: &[String], limit: usize) -> Vec<Value> {
    let keyword = keywords.iter().map(|k| k.trim()).max_by_key(|k| k.chars().count()).unwrap_or_default();
    if keyword.is_empty() { return vec![]; }
    let since = timestamps::since_timestamp("30d").unwrap_or_default();
    let hits = plugin::search(root, domain_id, keyword, "", since, 40, 10.0).and_then(std::result::Result::ok).unwrap_or_default();
    hits.into_iter().take(limit).map(|mut m| { m["domain"] = json!(domain_id); m }).collect()
}

pub(super) fn search_domain_messages(root: &Path, reg: &Domains, wechat: &[Value], domain_id: &str, keywords: &[String], min_score: usize, limit: usize) -> Vec<Value> {
    let hits: Vec<Value> = scored_domain_messages(root, reg, wechat, domain_id, keywords, min_score).into_iter().take(limit).map(|(_, v)| v).collect();
    if hits.is_empty() { source_domain_messages(root, domain_id, keywords, limit) } else { hits }
}

pub(super) fn search_other_domains(root: &Path, reg: &Domains, wechat: &[Value], skip: &str, keywords: &[String], min_score: usize, limit: usize) -> Vec<Value> {
    if limit == 0 { return vec![]; }
    let mut scored: Vec<(usize, Value)> = reg.domains.iter().filter(|d| d.id != skip)
        .flat_map(|d| scored_domain_messages(root, reg, wechat, &d.id, keywords, min_score)).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, v)| v).collect()
}

pub(super) fn retrieval_keywords(message: &str) -> Vec<String> {
    crate::knowledge::memory::query_tokens(message).into_iter().filter(|k| k.chars().count() >= 2).take(24).collect()
}

#[cfg(test)]
pub(super) fn retrieval_block(root: &Path, domain: &str, user_msg: &str) -> String { retrieval_block_capped(root, domain, user_msg, RETRIEVAL_MAX_CHARS, false) }

/// `own_only`: a conversation started from outside gets nothing of other workspaces.
pub(super) fn retrieval_block_capped(root: &Path, domain: &str, user_msg: &str, max_chars: usize, own_only: bool) -> String {
    let (max_chars, keywords) = (max_chars.min(RETRIEVAL_MAX_CHARS), retrieval_keywords(user_msg));
    let Ok(reg) = Todos::new(root).registry() else { return String::new() };
    if keywords.is_empty() { return String::new(); }
    let loc = crate::base::runtime::locale(root);
    let colon = prompts::text(loc, "chat.colon");
    let (min_score, wechat) = (if keywords.len() >= 3 { 2 } else { 1 }, load_recent_wechat(root));
    let mut hits = if domain == "all" { vec![] } else { search_domain_messages(root, &reg, &wechat, domain, &keywords, min_score, RETRIEVAL_MAX_SNIPPETS) };
    let room = RETRIEVAL_MAX_SNIPPETS.saturating_sub(hits.len());
    if room > 0 && !own_only { hits.extend(search_other_domains(root, &reg, &wechat, domain, &keywords, min_score, room)); }
    let (mut lines, mut used) = (vec![], 0);
    for h in hits {
        let dom_id = s(&h["domain"]);
        let dom_label = reg.domains.iter().find(|d| d.id == dom_id).map(|d| d.label.as_str()).unwrap_or(&dom_id);
        let line = format!("- [{dom_label} · {}] {} {} / {} `{}`{colon}{}", first_str(&h, &["channel"]).unwrap_or("wechat"), s(&h["timestamp"]), first_str(&h, &["chat", "chat_name"]).unwrap_or(""), s(&h["sender"]), s(&h["id"]), one_line(&s(&h["content"]), 300));
        let len = line.chars().count();
        if used + len > max_chars { break; }
        used += len;
        lines.push(line);
    }
    if lines.is_empty() { return String::new(); }
    retrieval_section(loc, &lines)
}

pub(super) fn retrieval_section(loc: Locale, lines: &[String]) -> String {
    prompts::tr(loc, "chat.retrieval", &[("lines", &lines.join("\n"))])
}
