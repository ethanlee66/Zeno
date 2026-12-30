//! The window of the main session: when it is overfull and how older records become a summary without a model.
use crate::{
    base::{i18n::Locale, prompts, util::{self, iso_now}},
    data::{
        chat_log::text::{clip, compact_ts_short, one_line, strip_choice_block},
        records::chat::{ChatRecord, ChatSession, ROLE_SUBAGENT_REPORT},
    },
};

/// Main-session window, in `user` / `assistant` records (notices do not push the conversation out): compacted above
/// the trigger down to the recent ones.
pub(crate) const MAIN_WINDOW_TRIGGER: usize = 36;
pub(crate) const MAIN_KEEP_RECENT: usize = 20;

/// Hard ceiling of the window over all records, and what is kept once it is passed (a margin, because every compaction
/// drops the native session).
pub(crate) const MAIN_MAX_RECORDS: usize = 120;
pub(crate) const MAIN_KEEP_RECORDS: usize = 90;

pub(crate) fn deterministic_digest_lines(loc: Locale, records: &[ChatRecord]) -> Vec<String> {
    let t = |key: &str| prompts::text(loc, key);
    records.iter().filter_map(|rec| {
        let mut snippet = one_line(&util::redact_secret_patterns(&strip_choice_block(&rec.content)), 110);
        let files = rec.attachments.iter().filter(|a| a.is_file()).count();
        let images = rec.attachments.len() - files;
        if images > 0 { snippet = format!("{snippet} {}", prompts::tr(loc, "chat.digest.images", &[("n", &images.to_string())])).trim_start().to_string(); }
        if files > 0 { snippet = format!("{snippet} {}", prompts::tr(loc, "chat.digest.files", &[("n", &files.to_string())])).trim_start().to_string(); }
        if snippet.is_empty() { return None; }
        let prefix = match rec.role.as_str() {
            "user" => t("chat.digest.user"), "assistant" => t("chat.digest.assistant"),
            "system_event" => rec.event_kind.as_deref().unwrap_or(t("chat.digest.event")),
            ROLE_SUBAGENT_REPORT => t("chat.digest.subagents"),
            other => other,
        };
        Some(prompts::tr(loc, "chat.digest.line", &[("ts", &compact_ts_short(&rec.at)), ("prefix", prefix), ("text", &snippet)]))
    }).collect()
}

pub(crate) fn trim_summary_to_budget(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars { return trimmed.into(); }
    let (mut kept, mut used) = (vec![], 0);
    for line in trimmed.lines().rev().map(str::trim).filter(|l| !l.is_empty()) {
        let len = line.chars().count() + 1;
        if used + len > max_chars && !kept.is_empty() { break; }
        used += len;
        kept.push(line);
    }
    kept.reverse();
    clip(&kept.join("\n"), max_chars, "…")
}

pub(crate) fn merge_summary_deterministic(loc: Locale, existing: Option<&str>, dropped: &[ChatRecord]) -> String {
    let mut parts: Vec<String> = existing.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).into_iter().collect();
    let added = deterministic_digest_lines(loc, dropped);
    if !added.is_empty() { parts.push(added.join("\n")); }
    trim_summary_to_budget(&parts.join("\n"), ROLLING_SUMMARY_MAX_CHARS)
}

pub(crate) fn apply_compaction_to(sess: &mut ChatSession, split: usize, summary: String) {
    sess.messages.drain(..split);
    sess.archived_count = sess.archived_count.saturating_add(split);
    if !summary.is_empty() { sess.rolling_summary = Some(summary); }
    sess.last_compacted_at = Some(iso_now());
    sess.native_session_id = None;
    sess.native_provider = None;
}

fn is_dialogue(rec: &ChatRecord) -> bool { matches!(rec.role.as_str(), "user" | "assistant") }

pub(crate) fn dialogue_count(msgs: &[ChatRecord]) -> usize { msgs.iter().filter(|m| is_dialogue(m)).count() }

/// How many leading records the main-session window should drop now (0 = within its limits).
pub(crate) fn main_split(msgs: &[ChatRecord]) -> usize {
    let by_dialogue = if dialogue_count(msgs) > MAIN_WINDOW_TRIGGER {
        msgs.iter().enumerate().rev().filter(|(_, m)| is_dialogue(m)).nth(MAIN_KEEP_RECENT - 1).map_or(0, |(i, _)| i)
    } else { 0 };
    let by_total = if msgs.len() > MAIN_MAX_RECORDS { msgs.len() - MAIN_KEEP_RECORDS } else { 0 };
    by_dialogue.max(by_total)
}

/// Compacts without a model: runs inside the save's transaction.
pub(crate) fn compact_main_window(loc: Locale, sess: &mut ChatSession) {
    let split = main_split(&sess.messages);
    if split == 0 { return; }
    let summary = merge_summary_deterministic(loc, sess.rolling_summary.as_deref(), &sess.messages[..split]);
    apply_compaction_to(sess, split, summary);
}

pub(crate) const ROLLING_SUMMARY_MAX_CHARS: usize = 2400;
