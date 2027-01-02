//! The earlier dialogue as text, within its budget.
use super::{
    ChatRecord, ChatSession, ROLE_SUBAGENT_REPORT, old_cards, receipts,
};
use crate::{
    base::{i18n::Locale, prompts, util},
    data::{chat_attachments, chat_log::{text::{clip, compact_ts_short, one_line}, window::ROLLING_SUMMARY_MAX_CHARS}},
};
use serde_json::{Value, json};

/// Keeps ~60% head + ~40% tail so a long reply's closing next-steps / questions survive the clip.
pub(super) fn clip_middle(text: &str, max: usize, marker: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max { return text.into(); }
    let budget = max.saturating_sub(marker.chars().count());
    let (head, tail) = (budget * 3 / 5, budget - budget * 3 / 5);
    format!("{}{marker}{}", chars[..head].iter().collect::<String>(), chars[chars.len() - tail..].iter().collect::<String>())
}

/// Interrupted turns carry their tool trail into history so the next turn knows which steps may already have taken effect.
/// Past attachments appear as `[图片：<name>]` / `[文件：<name>]` markers; past images are not granted to later runs
/// (documents in the window are re-delivered separately, see `window_documents`).
pub(super) fn history_content(loc: Locale, m: &ChatRecord) -> String {
    if m.steer { return format!("{}{}", prompts::text(loc, "chat.steer_prefix"), m.content); }
    // The digest quotes session-written delivery notes: replayed as an untrusted block.
    if m.role == ROLE_SUBAGENT_REPORT {
        let block = format!("{}\n{}\n{}", crate::base::untrusted::BEGIN, crate::base::untrusted::text(&m.content).trim_end(), crate::base::untrusted::END);
        return prompts::tr(loc, "chat.subagent_report", &[("text", &block)]);
    }
    let content = if m.attachments.is_empty() { m.content.clone() } else {
        [m.content.trim(), &chat_attachments::history_marker(loc, &m.attachments)].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n")
    };
    let mut content = content;
    if m.role == "assistant" {
        content = old_cards::strip(&content);
        let sent: Vec<_> = m.spawns.iter().filter(|s| s.dispatch_id.is_some()).map(|s| json!({"topic_id": s.child_id, "todo_id": s.todo_id, "title": s.title})).collect();
        if !sent.is_empty() || receipts::claims_dispatch(&content) {
            content.push_str(&format!("\n[{}: {}]", prompts::text(loc, "chat.receipts"), json!({"zeno_dispatch": sent})));
        }
    }
    if m.error.is_none() || m.tool_calls.is_empty() { return content; }
    let lines: Vec<String> = m.tool_calls[m.tool_calls.len().saturating_sub(12)..].iter().map(|tc| {
        let label = match tc.status.as_str() {
            st @ ("complete" | "interrupted" | "error" | "pending") => prompts::text(loc, &format!("chat.tool.{st}")),
            other => other,
        };
        let preview = tc.arguments.as_object().and_then(|o| o.values().find_map(Value::as_str).map(str::to_string)).unwrap_or_else(|| tc.arguments.to_string());
        prompts::tr(loc, "chat.tool.line", &[("name", &tc.name), ("status", label), ("preview", &one_line(&util::redact_secrets(&preview), 160))])
    }).collect();
    prompts::tr(loc, "chat.tool.interrupted_trail", &[("content", &content), ("lines", &lines.join("\n"))])
}

#[cfg(test)]
pub(super) fn history_window(msgs: &[ChatRecord], max_msgs: usize, max_chars: usize, per_msg: usize) -> Vec<(String, String)> {
    history_window_indexed(Locale::ZhCn, msgs, max_msgs, max_chars, per_msg).into_iter().map(|(_, r, c)| (r, c)).collect()
}

/// `history_window` plus each entry's index into `msgs` (to find the records, e.g. their documents, in the window).
pub(super) fn history_window_indexed(loc: Locale, msgs: &[ChatRecord], max_msgs: usize, max_chars: usize, per_msg: usize) -> Vec<(usize, String, String)> {
    let cut = prompts::text(loc, "chat.history_cut");
    let (per_msg, mut out, mut used) = (per_msg.min(max_chars), vec![], 0);
    // The latest message is what "继续" refers to, so it gets up to twice the per-message budget.
    let latest_budget = (per_msg * 2).min(max_chars / 2).max(per_msg);
    for (i, m) in msgs.iter().rev().take(max_msgs).enumerate() {
        let idx = msgs.len() - 1 - i;
        let full = history_content(loc, m);
        let content = clip_middle(&full, if i == 0 { latest_budget } else { per_msg }, cut);
        let len = content.chars().count();
        if used + len > max_chars {
            let left = max_chars - used;
            if left >= 200 { out.push((idx, m.role.clone(), clip_middle(&full, left, cut))); }
            break;
        }
        used += len;
        out.push((idx, m.role.clone(), content));
    }
    out.reverse();
    // A window starts at an owner message or a report (the follow-up reply answers the report).
    while out.first().is_some_and(|(_, role, _)| role != "user" && role != ROLE_SUBAGENT_REPORT) { out.remove(0); }
    if out.is_empty() && max_chars / 2 >= 200 {
        let start = msgs.len().saturating_sub(max_msgs);
        if let Some(i) = msgs[start..].iter().rposition(|m| m.role == "user") {
            out = msgs[start + i..].iter().enumerate().take(2).map(|(k, m)| (start + i + k, m.role.clone(), clip_middle(&history_content(loc, m), max_chars / 2, cut))).collect();
        }
    }
    out
}

/// The newest of `msgs` as an engine reads them, at most `max_chars` in all.
pub(crate) fn transcript(loc: Locale, msgs: &[ChatRecord], per_msg: usize, max_chars: usize) -> String {
    let cut = prompts::text(loc, "chat.history_cut");
    let (mut out, mut used) = (vec![], 0);
    for m in msgs.iter().rev().filter(|m| m.role != "system_event") {
        let entry = format!("{}: {}", m.role, clip_middle(&history_content(loc, m), per_msg, cut));
        used += entry.chars().count() + 2;
        if used > max_chars { break; }
        out.push(entry);
    }
    out.reverse();
    out.join("\n\n")
}

pub(super) fn main_record_in_scope(rec: &ChatRecord, scope: Option<&str>) -> bool { scope.is_none_or(|d| rec.event_domain.as_deref() == Some(d)) }

pub(super) fn main_context_block(loc: Locale, session: &ChatSession, scope: Option<&str>) -> String {
    let mut sections = vec![];
    if let Some(summary) = session.rolling_summary.as_deref().map(str::trim).filter(|s| !s.is_empty() && scope.is_none()) {
        sections.push(prompts::tr(loc, "chat.main.summary", &[("summary", &clip(summary, ROLLING_SUMMARY_MAX_CHARS, "…"))]));
    }
    let mut events: Vec<String> = session.messages.iter().rev()
        .filter(|m| m.role == "system_event" && main_record_in_scope(m, scope)).take(8)
        .map(|m| {
            let dom = m.event_domain.as_deref().map(|d| format!(" · {d}")).unwrap_or_default();
            format!("- [{} · {}{dom}] {}", compact_ts_short(&m.at), m.event_kind.as_deref().unwrap_or("event"), one_line(&m.content, 180))
        })
        .collect();
    if !events.is_empty() {
        events.reverse();
        sections.push(prompts::tr(loc, "chat.main.events", &[("events", &events.join("\n"))]));
    }
    sections.join("\n\n")
}

/// Sections of a chat turn's system text, slowest-changing first.
pub(super) struct SystemParts { pub(super) stable: String, pub(super) dynamic: String, pub(super) persona: String, pub(super) main_context: String, pub(super) relevant_memory: String, pub(super) skills: String }

/// Joins the system text so the parts that survive across turns form the longest shared prefix (prompt caching):
/// stable rules → domain snapshot → persona → main-session summary / events, then the per-query parts (relevant
/// memory, matched skills) last. Fast Brain and local CLI runs both use this text.
pub(super) fn join_system_text(p: SystemParts) -> String {
    [p.stable, p.dynamic, p.persona, p.main_context, p.relevant_memory, p.skills]
        .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n")
}

pub(super) fn relevant_memory_block(loc: Locale, mem: &crate::knowledge::memory::ChatMemory) -> String {
    if mem.relevant.is_empty() { String::new() } else { prompts::tr(loc, "chat.relevant_memory", &[("memory", &mem.relevant)]) }
}

pub(super) fn persona_block(loc: Locale, p: &crate::data::personas::Persona) -> String {
    prompts::tr(loc, "chat.persona", &[("label", &p.label), ("id", &p.id), ("prompt", &p.prompt_fragment)])
}
