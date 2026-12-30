//! Keeping the main window short: older records become a rolling summary.
use super::{
    ChatRecord, ChatSession, MAIN_SESSION_ID,
};
use crate::{
    base::{events::{self, redact}, i18n::Locale, prompts, util},
    data::{
        chat_log::window::{ROLLING_SUMMARY_MAX_CHARS, apply_compaction_to, deterministic_digest_lines, main_split, merge_summary_deterministic, trim_summary_to_budget},
        session_store::{self, chat as store_chat},
    },
    engines::brain::{self, fast},
};
use std::path::Path;

/// (system, user) messages that fold `digest` into the rolling summary.
pub(super) fn compact_messages(loc: Locale, existing: Option<&str>, digest: &str) -> (String, String) {
    let prompt = prompts::tr(loc, "chat.compact.user", &[("existing", existing.map(str::trim).unwrap_or(prompts::text(loc, "chat.none"))), ("digest", digest)]);
    (prompts::text(loc, "chat.compact.system").into(), prompt)
}

fn try_llm_compact_summary(root: &Path, existing: Option<&str>, dropped: &[ChatRecord]) -> Option<String> {
    let (_, cfg) = brain::load(root, &util::read_json(&root.join("config/events.json"))).ok()?;
    if !cfg.fast_brain.enabled || !fast::has_api_key(root, &cfg.fast_brain) { return None; }
    let loc = crate::base::runtime::locale(root);
    let digest = deterministic_digest_lines(loc, dropped).join("\n");
    if digest.is_empty() { return None; }
    let (sys, prompt) = compact_messages(loc, existing, &digest);
    let resp = fast::complete_chat(root, &cfg.fast_brain, &sys, &[fast::ChatTurnMessage::user(prompt)], &[]).ok()?;
    let cleaned = util::redact_secrets(resp.text.trim());
    (!cleaned.is_empty()).then(|| trim_summary_to_budget(&cleaned, ROLLING_SUMMARY_MAX_CHARS))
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
        .unwrap_or_else(|| merge_summary_deterministic(crate::base::runtime::locale(root), existing, dropped));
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
