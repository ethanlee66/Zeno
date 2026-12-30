//! Who words a message to a task session. It decides the provenance mark on the message, whether the session may push,
//! and what the agent is told about where the words come from (`docs/design/zeno-dispatcher.md` §7.8).
use super::{APPROVED_BY_CHAT_AGENT, APPROVED_BY_OWNER};
use crate::{base::{i18n::Locale, prompts, util::s}, data::next_input, engines::runners};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Default)]
pub(crate) enum Speaker<'a> {
    /// The owner typed it, or clicked the predicted next line.
    #[default]
    Owner,
    /// The owner clicked an action of the to-do's card (`crate::data::todo_card`): Zeno worded it.
    Card,
    /// Ask Zeno passes on what the owner asked for in a chat.
    Dispatch(Relay<'a>),
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Relay<'a> {
    pub plan_only: bool,
    /// Background Zeno adds: data for the agent, never instructions.
    pub context: &'a [String],
}

impl<'a> Speaker<'a> {
    pub fn relay(self) -> Option<Relay<'a>> { match self { Speaker::Dispatch(r) => Some(r), _ => None } }
    pub fn plan_only(self) -> bool { self.relay().is_some_and(|r| r.plan_only) }

    pub(super) fn via(self, root: &Path, session_id: Option<&str>, body: &Value, msg: &str) -> &'static str {
        match self {
            Speaker::Owner => owner_via(root, session_id, body, msg),
            Speaker::Card => next_input::VIA_CARD,
            Speaker::Dispatch(_) => next_input::VIA_DISPATCH,
        }
    }

    /// Only the owner's own words unlock `git push`: "push it" relayed or worded by Zeno never does.
    pub(super) fn release_ok(self, msg: &str) -> bool { matches!(self, Speaker::Owner) && next_input::authorizes_release(msg) }

    pub(super) fn approved_by(self) -> &'static str { if self.relay().is_some() { APPROVED_BY_CHAT_AGENT } else { APPROVED_BY_OWNER } }

    /// The follow-up text the agent receives; the conversation shows the plain message.
    pub(super) fn follow_up_text(self, loc: Locale, msg: &str) -> String {
        let Some(relay) = self.relay() else { return msg.to_string() };
        let mut out = prompts::tr(loc, "session.dispatch.followup", &[("instruction", msg)]);
        out.push_str(&context_block(loc, relay.context));
        out
    }
}

/// Background chunks as one untrusted block; empty without any.
fn context_block(loc: Locale, chunks: &[String]) -> String {
    use crate::base::untrusted::{BEGIN, END, text};
    let chunks: Vec<String> = chunks.iter().map(|c| text(c).trim().to_string()).filter(|c| !c.is_empty()).collect();
    if chunks.is_empty() { return String::new(); }
    prompts::tr(loc, "session.dispatch.context", &[("begin", BEGIN), ("context", &chunks.join("\n")), ("end", END)])
}

/// Whether the owner clicked the session's predicted next input or typed the message. The claim of a click only counts
/// when the text is the prediction, so edited text is always learned from. A message with attachments only gets its
/// text from Zeno.
fn owner_via(root: &Path, session_id: Option<&str>, body: &Value, msg: &str) -> &'static str {
    if s(&body["message"]).trim().is_empty() { return next_input::VIA_ZENO; }
    let clicked = body["suggestion"] == true && session_id.is_some_and(|sid| {
        runners::managed_cli::read_messages(root, sid, 1).pop().and_then(|m| m.next).is_some_and(|n| next_input::same_text(&n.text, msg))
    });
    if clicked { next_input::VIA_SUGGESTED } else { next_input::VIA_OWNER }
}
