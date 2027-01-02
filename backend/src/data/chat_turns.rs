//! Which chat turns may dispatch. Every interactive owner turn (console stream, queued
//! message or scheduled task, any engine, any chat permission mode) registers the nonce of its topic here while it runs, bound to
//! {session, run, workspace, to-do, origin}. The turn's `zeno-mcp` gets the nonce and [`url`] through its environment and posts them
//! back; Fast Brain passes its own in process. The model never supplies the binding, and a report turn, Feishu or a
//! webhook has no nonce, so none of them can dispatch. The one exception is the report turn of a crew's lead: it is
//! registered with [`TurnBinding::crew`] and only reaches the members of that crew, for the job it reports on.
use crate::data::{chat_permissions::ChatEventSink, records::crew::CrewTurn};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, OnceLock},
};

/// What a registered turn is bound to (taken from the turn itself, never from the model).
#[derive(Clone, Debug, Default)]
pub struct TurnBinding {
    pub session_id: String,
    pub run_id: String,
    /// The turn's domain, or `all`.
    pub domain: String,
    pub todo_id: Option<String>,
    /// `console` / `queue` / `schedule` …
    pub origin: String,
    /// The turn is the lead's of a crew (`crate::work::crews`).
    pub crew: Option<CrewTurn>,
}

/// `frames`: the `spawn` frames of the work sent off so far (stored on the turn's reply, `chat::finalize_turn`).
struct Entry { turn: TurnBinding, sink: Option<Arc<dyn ChatEventSink>>, frames: Vec<Value> }

fn registry() -> std::sync::MutexGuard<'static, HashMap<String, Entry>> {
    static REG: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    REG.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

static URL: OnceLock<String> = OnceLock::new();
/// The console's address (set once by the server); without it CLI turns get no dispatch channel.
pub fn set_url(url: String) { let _ = URL.set(url); }
pub fn url() -> Option<String> { URL.get().cloned() }

/// The nonce of a topic: the same for all its turns until the server restarts, so that a tool server which outlives a
/// turn goes on working. It only counts while an owner turn of the topic is registered.
pub fn nonce_of(session_id: &str) -> String {
    static SECRET: LazyLock<String> = LazyLock::new(|| crate::data::mcp_binding::new_run_token()
        .unwrap_or_else(|_| crate::base::util::sha256(format!("{:?}{}", std::time::Instant::now(), std::process::id()), 64)));
    crate::base::util::sha256(format!("{}|{}", *SECRET, session_id.trim()), 64)
}

/// Unregisters the turn when dropped (turn end, error or cancel alike).
pub struct TurnGuard { pub nonce: String, run_id: String }
impl Drop for TurnGuard {
    fn drop(&mut self) {
        let mut reg = registry();
        if reg.get(&self.nonce).is_some_and(|e| e.turn.run_id == self.run_id) { reg.remove(&self.nonce); }
    }
}

/// Registers an owner turn; `sink` receives its `spawn` frames (the run log).
pub fn register(turn: TurnBinding, sink: Option<Arc<dyn ChatEventSink>>) -> TurnGuard {
    let (nonce, run_id) = (nonce_of(&turn.session_id), turn.run_id.clone());
    registry().insert(nonce.clone(), Entry { turn, sink, frames: vec![] });
    TurnGuard { nonce, run_id }
}

pub fn binding(nonce: &str) -> Option<TurnBinding> { registry().get(nonce.trim()).map(|e| e.turn.clone()) }

/// `spawn` frames of the work the registered turn `nonce` sent off so far, in order.
pub fn frames(nonce: &str) -> Vec<Value> { registry().get(nonce).map(|e| e.frames.clone()).unwrap_or_default() }

pub(crate) fn push_frame(nonce: &str, frame: Value) {
    if let Some(e) = registry().get_mut(nonce.trim()) { e.frames.push(frame); }
}

/// Pushes a frame into the turn's run log (CLI engines, whose tool calls arrive over HTTP).
pub(crate) fn announce(nonce: &str, frame: Value) {
    let sink = registry().get(nonce.trim()).and_then(|e| e.sink.clone());
    if let Some(sink) = sink { sink.send("spawn", frame); }
}

/// Registered turns of `session` (tests).
#[cfg(test)]
pub(crate) fn registered_for(session: &str) -> usize { registry().values().filter(|e| e.turn.session_id == session).count() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_topic_keeps_its_nonce_which_only_counts_while_a_turn_runs() {
        let turn = |run: &str| TurnBinding { session_id: "s_nonce01".into(), run_id: run.into(), ..Default::default() };
        let first = register(turn("r1"), None);
        let nonce = first.nonce.clone();
        assert_eq!((nonce.as_str(), binding(&nonce).unwrap().run_id.as_str()), (nonce_of("s_nonce01").as_str(), "r1"));
        assert_ne!(nonce, nonce_of("s_nonce02"));
        // A late end of the turn before does not take the next one's permission.
        let second = register(turn("r2"), None);
        drop(first);
        assert_eq!(binding(&nonce).unwrap().run_id, "r2");
        drop(second);
        assert!(binding(&nonce).is_none());
    }
}
