//! The lead of a crew moves to a fresh engine session by itself (`docs/design/crews.md` §4.6). Its chat never ends, and
//! an engine session that is resumed for ever makes every model call longer. Once it is long, one model call writes what
//! the lead has to know (`crate::data::crews::handover`); its next turn starts a new session with that and the messages
//! since. The chat itself is not touched, so a turn that runs meanwhile just finishes in the old session.
use super::{chat, crew_talk::answer};
use crate::{
    base::{events, prompts, untrusted, usage::ContextUsage, util::{Lock, Result, clip, iso_now, redact_secrets, s}},
    data::{crews::{self, handover::{self, Handover}}, records::{chat::ChatSession, crew::Crew}, session_store::chat as store_chat},
    work::crews as work,
};
use std::path::Path;

/// A session this long is replaced, or at 60% of a smaller window.
const LIMIT_TOKENS: u64 = 120_000;
const TEXT_MAX_CHARS: usize = 4_000;
const TALK_MAX_CHARS: usize = 60_000;
const MESSAGE_MAX_CHARS: usize = 8_000;
const JOBS: usize = 10;
const TIMEOUT_SECONDS: u64 = 180;

/// A lead's topic whose handover is due.
struct Due {
    crew: Crew,
    lead: ChatSession,
    old: Option<Handover>,
    /// Messages the old one covers.
    covered: usize,
}

/// A turn of `session` ended, or its report landed. In the background; what goes wrong is only logged, and the lead goes
/// on in its old session until the next try.
pub(super) fn after_turn(root: &Path, session: &str) {
    // Tests call `write` themselves: their model has an answer for every call they expect.
    if cfg!(test) || due(root, session).is_none() { return; }
    let (root, session) = (root.to_path_buf(), session.to_string());
    std::thread::spawn(move || if let Err(e) = write(&root, &session) {
        events::log_error(&root, &format!("No handover for a crew's lead (session={session}): {}", events::redact(&e, 160)));
    });
}

fn write(root: &Path, session: &str) -> Result<()> {
    let Some(_alone) = Lock::try_acquire(root, &format!("crew-handover-{session}.lock")) else { return Ok(()) };
    let Some(due) = due(root, session) else { return Ok(()) };
    let doc = answer(root, "crew_handover", &due.crew.workspace, &prompt(root, &due), TIMEOUT_SECONDS)?;
    keep(root, &due, &s(&doc["handover"]))
}

fn due(root: &Path, session: &str) -> Option<Due> {
    let crew = crews::of_chat(root, session)?;
    let lead = store_chat::load(root, session).ok().flatten()?;
    let (old, covered) = handover::valid(root, &crew.id, &lead).map_or((None, 0), |(h, n)| (Some(h), n));
    let since = &lead.messages[covered..];
    let last = since.iter().rfind(|m| m.role == "assistant" && !m.cancelled && m.error.is_none())?;
    let due = if last.engine.as_deref() == Some("fast_brain") {
        // It has no session and only sees the newest messages.
        since.iter().filter(|m| m.role != "system_event").count() > chat::FAST_HISTORY_RECORDS
    } else {
        let native = lead.native_session_id.as_deref().map(str::trim).filter(|id| !id.is_empty())?;
        old.as_ref().is_none_or(|h| h.replaces != native)
            && last.context_usage.as_ref().is_some_and(|u| is_long(u, || work::at_rest(root, &work::of_crew(root, session))))
    };
    due.then_some(Due { crew, lead, old, covered })
}

/// A session is replaced between two jobs, unless it gets twice as long as it should be, or nearly full.
fn is_long(u: &ContextUsage, at_rest: impl FnOnce() -> bool) -> bool {
    let within = |percent: u64, tokens: u64| if u.max_tokens > 0 { tokens.min(u.max_tokens / 100 * percent) } else { tokens };
    let limit = within(60, LIMIT_TOKENS);
    u.total_tokens >= within(85, 2 * limit) || u.total_tokens >= limit && at_rest()
}

fn prompt(root: &Path, due: &Due) -> String {
    let loc = crate::base::runtime::locale(root);
    let none = |t: String| if t.is_empty() { prompts::text(loc, "subagent.no_files").to_string() } else { t };
    let data = |t: &str| none(untrusted::text(redact_secrets(t).trim()));
    prompts::render("chat_crew_handover", loc, &[
        ("crew", &due.crew.name), ("brief", &none(due.crew.brief.clone())), ("members", &work::lead::member_lines(loc, &due.crew)),
        ("begin", untrusted::BEGIN), ("end", untrusted::END),
        ("jobs", &data(&work::lead::job_lines(root, loc, &due.crew, JOBS).join("\n"))),
        ("old", &data(due.old.as_ref().map_or("", |h| &h.text))),
        ("talk", &data(&chat::transcript(loc, &due.lead.messages[due.covered..], MESSAGE_MAX_CHARS, TALK_MAX_CHARS))),
    ])
}

/// Keeps what the model wrote, unless the crew was deleted meanwhile.
fn keep(root: &Path, due: &Due, text: &str) -> Result<()> {
    let text = clip(redact_secrets(text).trim(), TEXT_MAX_CHARS - 1);
    let Some(last) = due.lead.messages.last().filter(|_| !text.is_empty()) else { return Err("empty answer".into()) };
    let _config = crews::lock(root)?;
    if crews::get(root, &due.crew.id).is_none_or(|c| c.chat_session != due.lead.id) { return Ok(()); }
    let upto = (due.lead.archived_count + due.lead.messages.len()) as i64;
    handover::write(root, &due.crew.id, &Handover {
        at: iso_now(), upto, upto_at: last.at.clone(), replaces: due.lead.native_session_id.clone().unwrap_or_default(), text,
    })?;
    events::log(root, &format!("Crew's lead gets a fresh session (crew={}, upto={upto})", due.crew.id));
    Ok(())
}

#[cfg(test)]
mod tests;
