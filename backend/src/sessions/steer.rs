//! Owner messages that join the running turn of a task session instead of waiting for its end.
//!
//! The queue is the mailbox, because the turn may run in another process: such a message waits at the front, marked with
//! the turn it is meant for ([`queue::QueuedTurnItem::steer`]), and leaves the queue only once the engine took it. So
//! nothing gets lost: when the turn ends, is stopped or dies first, the message is simply the next one.
use super::{Scope, meta_scope, queue, speaker_of};
use crate::{
    card_store, chat_attachments::reply_images,
    events,
    next_input::{self, VIA_CARD, VIA_OWNER},
    prompts::{self, steer_engine_text},
    proposals::{self, Speaker},
    records::runner::{ManagedSessionMeta, SessionState},
    runners::{events::SessionEventRecorder, managed_cli, resident::Steers},
    runtime,
    session_store::runner as store,
    util::s,
    verify,
};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

/// Runners that can take a message while they work.
const RUNNERS: &[&str] = &["claude", "codex", "fast"];

fn turn_key(meta: &ManagedSessionMeta) -> String { format!("{}#{}", meta.session_id, meta.turn_count.max(1)) }

fn running(root: &Path, session_id: &str) -> Option<ManagedSessionMeta> {
    store::meta(root, session_id).ok().flatten().filter(|m| m.state == SessionState::Running)
}

/// The mark of messages meant for the turn that runs in `scope` now.
pub(super) fn live_key(root: &Path, scope: &Scope) -> Option<String> {
    let (_, _, session_id) = scope.active(root)?;
    running(root, &session_id).as_ref().map(turn_key)
}

/// The mark `body` gets when it can join the running turn, or why it has to wait (a code the console explains).
pub(super) fn target(root: &Path, scope: &Scope, body: &Value) -> Result<String, &'static str> {
    let (proposal_id, _, session_id) = scope.active(root).ok_or("idle")?;
    let meta = running(root, &session_id).filter(|m| RUNNERS.contains(&m.runner_id.as_str())).ok_or("unsupported")?;
    let doc = card_store::read_proposal(root, scope.domain(), &proposal_id).ok().flatten().ok_or("unsupported")?;
    let message = s(&body["message"]);
    let has_files = ["inputs", "extra_inputs"].iter().any(|k| body[*k].as_array().is_some_and(|a| !a.is_empty()));
    if has_files || message.trim().is_empty() { return Err("has_attachments"); }
    let runner = s(&body["runner_id"]);
    let other_runner = !runner.trim().is_empty() && runner.trim() != meta.runner_id;
    let other_place = ["repo", "workspace_kind"].iter().any(|k| !s(&body[*k]).trim().is_empty());
    if other_place || other_runner || proposals::model_changed(&doc, body) { return Err("new_settings"); }
    // Whether a turn may push is decided when it starts.
    if !meta.release_ok && matches!(speaker_of(root, scope, body), Speaker::Owner) && next_input::authorizes_release(&message) { return Err("release"); }
    Ok(turn_key(&meta))
}

/// The messages for one running turn, handed to its engine.
pub struct TurnSteers<'a> {
    root: &'a Path,
    meta: &'a ManagedSessionMeta,
    recorder: &'a SessionEventRecorder,
    scope: Option<Scope>,
    /// What the queue file looked like when it was read last: the engines ask many times a second.
    stamp: queue::Stamp,
    taken: HashMap<String, queue::QueuedTurnItem>,
}

impl<'a> TurnSteers<'a> {
    pub fn new(root: &'a Path, meta: &'a ManagedSessionMeta, recorder: &'a SessionEventRecorder) -> Self {
        Self { root, meta, recorder, scope: meta_scope(meta).filter(|_| !meta.is_chat()), stamp: None, taken: HashMap::new() }
    }

    /// What the engine gets. A plan that is not approved yet stays one, whatever the owner adds.
    fn engine_text(&self, item: &queue::QueuedTurnItem) -> String {
        let loc = runtime::locale(self.root);
        let planning = self.scope.as_ref().zip(self.meta.proposal_id.as_deref())
            .and_then(|(scope, id)| card_store::read_proposal(self.root, scope.domain(), id).ok().flatten())
            .is_some_and(|p| verify::design::blocks_verification(&p));
        let rule = if planning { prompts::text(loc, "session.plan_only") } else { "" };
        steer_engine_text(loc, &format!("{rule}{}", s(&item.payload["message"]).trim()))
    }

    /// False when the turn was closed meanwhile, or a newer one replaced it: then the message is sent after it.
    fn store(&self, scope: &Scope, item: &queue::QueuedTurnItem, answered: Option<&str>) -> crate::util::Result<bool> {
        let turn = self.meta.turn_count.max(1);
        let via = if matches!(speaker_of(self.root, scope, &item.payload), Speaker::Card) { VIA_CARD } else { VIA_OWNER };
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
        let stamp = queue::stamp(self.root, scope);
        if stamp == self.stamp { return vec![]; }
        self.stamp = stamp;
        let mut out = vec![];
        for item in queue::marked(self.root, scope, &turn_key(self.meta)) {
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
        if let Err(e) = queue::take(self.root, scope, id) { events::log_warn(self.root, &format!("a message that joined {} stays queued: {e}", self.meta.session_id)); }
        self.recorder.emit_steer(&item.text);
    }

    fn refused(&mut self, id: &str) {
        if let Some(scope) = &self.scope { queue::unmark(self.root, scope, id); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        brain::fast::test_support::{canned_server, sse},
        runners::{events::read_events, run_worker},
        sessions::send_api,
        testkit::root_with_domains,
        todos::Todos,
        util,
    };
    use serde_json::json;

    fn text_reply(text: &str) -> (u16, String) { (200, sse(&[json!({"model": "m", "choices": [{"delta": {"content": text}}]})]) + "data: [DONE]\n\n") }

    /// A to-do whose session runs on Fast Brain; `replies` are the engine's answers in order.
    fn fixture(replies: Vec<(u16, String)>) -> (tempfile::TempDir, String, std::thread::JoinHandle<Vec<String>>) {
        let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "is_default": true}]));
        let (base, server) = canned_server(replies);
        util::write_json(&tmp.path().join("config/brain.json"), &json!({"mode": "local_cli", "provider": "claude",
            "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("{base}/v1"), "model": "m"}})).unwrap();
        let tid = s(&Todos::new(tmp.path()).add("work", "triage", "P1", "核对对账差异", &json!({})).unwrap()["todo"]["id"]);
        (tmp, tid, server)
    }

    #[test]
    fn a_message_joins_the_running_turn() {
        let (tmp, tid, server) = fixture(vec![text_reply("差异来自汇率，已按月列出"), text_reply("好")]);
        let r = tmp.path();
        let scope = Scope::todo("work", &tid);
        let send = |fields: Value| {
            let mut body = json!({"domain": "work", "todo_id": tid, "runner_id": "fast"});
            body.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            send_api(r, &body).unwrap()
        };
        let sid = s(&send(json!({"message": "查原因"})).1["proposal"]["receipt"]["session_id"]);
        assert_eq!(send(json!({"message": "之后再写周报"})).1["mode"], "queued");
        let (code, steered) = send(json!({"message": "按月列出 token=abcdef123456", "steer": true}));
        assert_eq!((code, steered["mode"].as_str(), steered["queue"]["items"][0]["steering"].as_bool()), (200, Some("steered"), Some(true)), "{steered}");

        // On its way it can no longer be changed, and what waits cannot overtake it.
        let item = |at: usize, more: Value| {
            let mut body = json!({"domain": "work", "todo_id": tid, "id": queue::load_queue(r, &scope).items[at].id});
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            body
        };
        assert_eq!(queue::remove_api(r, &item(0, json!({}))).unwrap().0, 409);
        assert_eq!(queue::update_api(r, &item(0, json!({"message": "x"}))).unwrap().0, 409);
        assert_eq!(queue::move_api(r, &item(0, json!({"to": 1}))).unwrap().0, 409);
        assert_eq!(queue::move_api(r, &item(1, json!({"to": 0}))).unwrap().1["queue"]["items"][1]["text"], "之后再写周报");

        // Only messages that change nothing about the turn can join it.
        let refused = |fields: Value| {
            let out = send(fields).1;
            let id = out["queue"]["items"].as_array().unwrap().last().unwrap()["id"].clone();
            queue::remove_api(r, &json!({"domain": "work", "todo_id": tid, "id": id})).unwrap();
            (s(&out["mode"]), s(&out["steer_refused"]))
        };
        let queued = |why: &str| ("queued".to_string(), why.to_string());
        assert_eq!(refused(json!({"message": "然后推送到 main", "steer": true})), queued("release"));
        assert_eq!(refused(json!({"message": "换个模型", "model": "other", "steer": true})), queued("new_settings"));
        assert_eq!(target(r, &scope, &json!({"message": "看图", "inputs": [{}]})), Err("has_attachments"));

        assert_eq!(run_worker(r, &sid).unwrap()["ok"], true);
        let said = |turn: u32| managed_cli::read_messages(r, &sid, 50).into_iter().filter(|m| m.turn == Some(turn)).map(|m| (m.role, m.steer, m.via)).collect::<Vec<_>>();
        let own = |steer: bool| ("user".to_string(), steer, Some("owner".to_string()));
        assert_eq!(said(1), [own(false), own(true), ("assistant".into(), false, None)]);
        assert_eq!(said(2), [own(false)], "the queued message is the next turn");
        let events = read_events(r, &sid, 0, 100);
        let steer = events.iter().find(|e| e.kind == "steer").unwrap();
        assert!(steer.turn == 1 && steer.text.as_deref().is_some_and(|t| t.starts_with("按月列出") && !t.contains("abcdef123456")), "{steer:?}");

        run_worker(r, &sid).unwrap();
        let asked = server.join().unwrap();
        assert!(asked[0].contains("（主人在你回复过程中补充）\\n按月列出 token=abcdef123456") && !asked[0].contains("周报"), "{}", asked[0]);
        assert!(asked[1].contains("（主人在你回复过程中补充）\\n按月列出") && asked[1].contains("周报"), "{}", asked[1]);
    }

    #[test]
    fn a_message_the_turn_did_not_take_is_the_next_one() {
        let (tmp, tid, server) = fixture(vec![text_reply("一"), text_reply("二")]);
        let r = tmp.path();
        let scope = Scope::todo("work", &tid);
        let body = |message: &str| json!({"domain": "work", "todo_id": tid, "runner_id": "fast", "message": message});
        let sid = s(&send_api(r, &body("查原因")).unwrap().1["proposal"]["receipt"]["session_id"]);
        for text in ["排队一", "排队二"] { send_api(r, &body(text)).unwrap(); }
        let id = queue::load_queue(r, &scope).items[1].id.clone();
        let (_, now) = queue::send_now_api(r, &json!({"domain": "work", "todo_id": tid, "id": id})).unwrap();
        assert_eq!((now["mode"].as_str(), now["queue"]["items"][0]["text"].as_str()), (Some("steered"), Some("排队二")), "{now}");

        // Stopped before it was taken: it waits in front, and may be changed again.
        let proposal = s(&json!(scope.current_session(r).unwrap().unwrap().id));
        proposals::stop_session_api(r, &json!({"domain": "work", "id": proposal})).unwrap();
        let left = queue::load_queue(r, &scope);
        assert!(left.paused && left.items.iter().all(|it| !it.steering), "{left:?}");
        assert_eq!(left.items.iter().map(|it| it.text.as_str()).collect::<Vec<_>>(), ["排队二", "排队一"]);
        queue::resume_api(r, &json!({"domain": "work", "todo_id": tid})).unwrap();
        for _ in 0..2 { run_worker(r, &sid).unwrap(); }
        let texts: Vec<_> = managed_cli::read_messages(r, &sid, 50).into_iter().filter(|m| m.role == "user").map(|m| (m.text, m.steer)).collect();
        assert_eq!(texts, [("查原因".to_string(), false), ("排队二".into(), false), ("排队一".into(), false)]);
        server.join().unwrap();
    }
}
