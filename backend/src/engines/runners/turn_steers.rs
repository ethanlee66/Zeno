//! Owner messages that join the running turn of a task session: from the session's stored queue to the engine
//! (`crate::work::sessions::steer` decides which ones may).
use super::{events::SessionEventRecorder, managed_cli, resident::Steers};
use crate::{
    base::{events, prompts::{self, steer_engine_text}, runtime, util::s},
    data::{
        card_store, chat_attachments::reply_images, next_input::{VIA_CARD, VIA_OWNER},
        records::{runner::{ManagedSessionMeta, SessionState}, scope::Scope}, session_queue,
        session_store::runner as store, todo_card,
    },
};
use std::{collections::HashMap, path::Path};

/// The mark of messages meant for the turn that runs now.
pub(crate) fn turn_key(meta: &ManagedSessionMeta) -> String { format!("{}#{}", meta.session_id, meta.turn_count.max(1)) }

/// The messages for one running turn, handed to its engine.
pub struct TurnSteers<'a> {
    root: &'a Path,
    meta: &'a ManagedSessionMeta,
    recorder: &'a SessionEventRecorder,
    scope: Option<Scope>,
    /// What the queue file looked like when it was read last: the engines ask many times a second.
    stamp: session_queue::Stamp,
    taken: HashMap<String, session_queue::QueuedTurnItem>,
}

impl<'a> TurnSteers<'a> {
    pub fn new(root: &'a Path, meta: &'a ManagedSessionMeta, recorder: &'a SessionEventRecorder) -> Self {
        Self { root, meta, recorder, scope: Scope::of_meta(meta).filter(|_| !meta.is_chat()), stamp: None, taken: HashMap::new() }
    }

    /// What the engine gets. A plan that is not approved yet stays one, whatever the owner adds.
    fn engine_text(&self, item: &session_queue::QueuedTurnItem) -> String {
        let loc = runtime::locale(self.root);
        let planning = self.scope.as_ref().zip(self.meta.proposal_id.as_deref())
            .and_then(|(scope, id)| card_store::read_proposal(self.root, scope.domain(), id).ok().flatten())
            .is_some_and(|p| p.is_planning());
        let rule = if planning { prompts::text(loc, "session.plan_only") } else { "" };
        steer_engine_text(loc, &format!("{rule}{}", s(&item.payload["message"]).trim()))
    }

    /// False when the turn was closed meanwhile, or a newer one replaced it: then the message is sent after it.
    fn store(&self, scope: &Scope, item: &session_queue::QueuedTurnItem, answered: Option<&str>) -> crate::base::util::Result<bool> {
        let turn = self.meta.turn_count.max(1);
        let via = if todo_card::worded_by_zeno(self.root, scope, &item.payload) { VIA_CARD } else { VIA_OWNER };
        let mut answer = answered.and_then(|text| managed_cli::new_message("assistant", text, turn, &[], None));
        if let Some(m) = answer.as_mut() { m.images = reply_images::capture(self.root, &self.meta.session_id, &m.text); }
        let mut said = managed_cli::new_message("user", &item.text, turn, &[], Some(via));
        if let Some(m) = said.as_mut() { m.steer = true; }
        let stored = store::update(self.root, &self.meta.session_id, None, |tx| {
            if tx.meta.turn_count.max(1) != turn || tx.meta.state != SessionState::Running { return Ok(false); }
            for m in answer.iter().chain(&said) { tx.push_message(m)?; }
            Ok(true)
        })?;
        Ok(stored.unwrap_or(false))
    }
}

impl Steers for TurnSteers<'_> {
    fn waiting(&mut self) -> Vec<(String, String)> {
        let Some(scope) = &self.scope else { return vec![] };
        let stamp = session_queue::stamp(self.root, scope);
        if stamp == self.stamp { return vec![]; }
        self.stamp = stamp;
        let mut out = vec![];
        for item in session_queue::marked(self.root, scope, &turn_key(self.meta)) {
            if self.taken.contains_key(&item.id) { continue; }
            out.push((item.id.clone(), self.engine_text(&item)));
            self.taken.insert(item.id.clone(), item);
        }
        out
    }

    fn delivered(&mut self, id: &str, answered: Option<&str>) {
        let (Some(scope), Some(item)) = (&self.scope, self.taken.get(id)) else { return };
        match self.store(scope, item, answered) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => events::log_warn(self.root, &format!("a message that joined {} is not stored: {}", self.meta.session_id, events::redact(&e, 240))),
        }
        if let Err(e) = session_queue::take(self.root, scope, id) { events::log_warn(self.root, &format!("a message that joined {} stays queued: {e}", self.meta.session_id)); }
        self.recorder.emit_steer(&item.text);
    }

    fn refused(&mut self, id: &str) {
        if let Some(scope) = &self.scope { session_queue::unmark(self.root, scope, id); }
    }
}
