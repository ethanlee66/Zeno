//! Keeping the main window short: older records become a rolling summary.
use super::{
    ChatRecord, ChatSession, MAIN_SESSION_ID, ROLE_SUBAGENT_REPORT, ROLLING_SUMMARY_MAX_CHARS,
    strip_choice_block, text::{clip, compact_ts_short, one_line},
};
use crate::{
    brain::{self, fast, providers}, events::{self, redact}, i18n::Locale, prompts,
    session_store::{self, chat as store_chat}, util::{self, iso_now},
};
use std::path::Path;

/// Main-session window, in `user` / `assistant` records (notices do not push the conversation out): compacted above
/// the trigger down to the recent ones.
pub(super) const MAIN_WINDOW_TRIGGER: usize = 36;
pub(super) const MAIN_KEEP_RECENT: usize = 20;
/// Hard ceiling of the window over all records, and what is kept once it is passed (a margin, because every compaction
/// drops the native session).
pub(super) const MAIN_MAX_RECORDS: usize = 120;
pub(super) const MAIN_KEEP_RECORDS: usize = 90;

pub(super) fn deterministic_digest_lines(loc: Locale, records: &[ChatRecord]) -> Vec<String> {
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

fn trim_summary_to_budget(text: &str, max_chars: usize) -> String {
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

fn merge_summary_deterministic(loc: Locale, existing: Option<&str>, dropped: &[ChatRecord]) -> String {
    let mut parts: Vec<String> = existing.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).into_iter().collect();
    let added = deterministic_digest_lines(loc, dropped);
    if !added.is_empty() { parts.push(added.join("\n")); }
    trim_summary_to_budget(&parts.join("\n"), ROLLING_SUMMARY_MAX_CHARS)
}

/// (system, user) messages that fold `digest` into the rolling summary.
pub(super) fn compact_messages(loc: Locale, existing: Option<&str>, digest: &str) -> (String, String) {
    let prompt = prompts::tr(loc, "chat.compact.user", &[("existing", existing.map(str::trim).unwrap_or(prompts::text(loc, "chat.none"))), ("digest", digest)]);
    (prompts::text(loc, "chat.compact.system").into(), prompt)
}

fn try_llm_compact_summary(root: &Path, existing: Option<&str>, dropped: &[ChatRecord]) -> Option<String> {
    let (_, cfg) = brain::load(root, &util::read_json(&root.join("config/events.json"))).ok()?;
    if !cfg.fast_brain.enabled || !fast::has_api_key(root, &cfg.fast_brain) { return None; }
    let loc = crate::runtime::locale(root);
    let digest = deterministic_digest_lines(loc, dropped).join("\n");
    if digest.is_empty() { return None; }
    let (sys, prompt) = compact_messages(loc, existing, &digest);
    let resp = fast::complete_chat(root, &cfg.fast_brain, &sys, &[fast::ChatTurnMessage::user(prompt)], &[]).ok()?;
    let cleaned = providers::redact_secrets(resp.text.trim());
    (!cleaned.is_empty()).then(|| trim_summary_to_budget(&cleaned, ROLLING_SUMMARY_MAX_CHARS))
}

fn apply_compaction_to(sess: &mut ChatSession, split: usize, summary: String) {
    sess.messages.drain(..split);
    sess.archived_count = sess.archived_count.saturating_add(split);
    if !summary.is_empty() { sess.rolling_summary = Some(summary); }
    sess.last_compacted_at = Some(iso_now());
    sess.native_session_id = None;
    sess.native_provider = None;
}

fn is_dialogue(rec: &ChatRecord) -> bool { matches!(rec.role.as_str(), "user" | "assistant") }
pub(super) fn dialogue_count(msgs: &[ChatRecord]) -> usize { msgs.iter().filter(|m| is_dialogue(m)).count() }

/// How many leading records the main-session window should drop now (0 = within its limits).
pub(super) fn main_split(msgs: &[ChatRecord]) -> usize {
    let by_dialogue = if dialogue_count(msgs) > MAIN_WINDOW_TRIGGER {
        msgs.iter().enumerate().rev().filter(|(_, m)| is_dialogue(m)).nth(MAIN_KEEP_RECENT - 1).map_or(0, |(i, _)| i)
    } else { 0 };
    let by_total = if msgs.len() > MAIN_MAX_RECORDS { msgs.len() - MAIN_KEEP_RECORDS } else { 0 };
    by_dialogue.max(by_total)
}

/// Compacts without a model: runs inside the save's transaction.
pub(super) fn compact_main_window(loc: Locale, sess: &mut ChatSession) {
    let split = main_split(&sess.messages);
    if split == 0 { return; }
    let summary = merge_summary_deterministic(loc, sess.rolling_summary.as_deref(), &sess.messages[..split]);
    apply_compaction_to(sess, split, summary);
}

type MainRecordKey = (String, String, Option<String>, Option<String>, String);

pub(super) fn main_record_key(rec: &ChatRecord) -> MainRecordKey {
    (rec.at.clone(), rec.role.clone(), rec.event_kind.clone(), rec.event_ref.clone(), util::sha256(&rec.content, 16))
}

/// Folds the overfull window into the summary, with a model when there is one; no transaction is open meanwhile.
pub(super) fn compact_main_outside_lock(root: &Path) -> bool {
    let Ok(Some(snapshot)) = store_chat::load(root, MAIN_SESSION_ID) else { return false };
    let split = main_split(&snapshot.messages);
    if split == 0 { return false; }
    let dropped = &snapshot.messages[..split];
    let last_key = main_record_key(&dropped[split - 1]);
    let existing = snapshot.rolling_summary.as_deref();
    let summary = try_llm_compact_summary(root, existing, dropped)
        .unwrap_or_else(|| merge_summary_deterministic(crate::runtime::locale(root), existing, dropped));
    apply_main_compaction(root, &snapshot, split, &last_key, summary)
}

pub(super) fn apply_main_compaction(root: &Path, snapshot: &ChatSession, split: usize, last_key: &MainRecordKey, summary: String) -> bool {
    let applied = session_store::write(root, |c| {
        let Some(mut latest) = store_chat::load_on(c, MAIN_SESSION_ID)? else { return Ok(false) };
        if split == 0 || latest.archived_count != snapshot.archived_count
            || latest.messages.len() < split || &main_record_key(&latest.messages[split - 1]) != last_key
        {
            return Ok(false);
        }
        apply_compaction_to(&mut latest, split, summary);
        store_chat::save_on(c, &latest, &[])?;
        Ok(true)
    });
    match applied {
        Ok(true) => return true,
        Ok(false) => events::log(root, "main session compaction skipped: session changed meanwhile"),
        Err(e) => events::log_error(root, &format!("main session compaction write failed: {}", redact(&e, 160))),
    }
    false
}
