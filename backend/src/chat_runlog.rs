//! In-memory log of one running Ask Zeno turn: the single, ordered sink for its SSE frames (console stream, feishu
//! bot and queued turns alike). Frames get `seq` 1..n; any number of attachers replay from a `seq` and then follow
//! live until `done` / `error`. Attaching or detaching never affects the run. The log lives only while the run does.
use crate::chat_permissions::ChatEventSink;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};

/// Beyond this the oldest `delta` frames are trimmed (meta / tool / proposal / draft / permission / steer / terminal
/// frames are never dropped).
pub const LOG_CAP_BYTES: usize = 4 * 1024 * 1024;
/// Tool steps at which the one-time `heavy` frame is emitted.
pub const HEAVY_STEPS: usize = 15;

/// One SSE frame. `seq == 0` marks a frame that never entered a log (errors before the run started).
#[derive(Clone, Debug)]
pub struct Frame { pub seq: u64, pub event: String, pub data: Value, text: String }

impl Frame {
    fn build(seq: u64, event: &str, data: Value) -> Self {
        let text = if seq > 0 { format!("id: {seq}\nevent: {event}\ndata: {data}\n\n") } else { format!("event: {event}\ndata: {data}\n\n") };
        Self { seq, event: event.into(), data, text }
    }
    pub fn unlogged(event: &str, data: Value) -> Self { Self::build(0, event, data) }
    /// The frame as SSE text (`id:` line for logged frames).
    pub fn sse(&self) -> &str { &self.text }
}

/// Receives frames in order; returning `false` (receiver gone) unsubscribes it. Called under the log lock: must not block.
pub type Subscriber = Box<dyn Fn(&Frame) -> bool + Send>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step { pub id: String, pub name: String, pub summary: String }

/// What the finished turn asked of the owner (drives the queue dispatcher).
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// `done` / `error`, once the run ended.
    pub terminal: Option<String>,
    pub cancelled: bool,
    pub proposal: bool,
    pub draft: bool,
    pub permission: bool,
    pub choice: bool,
    /// Steer ids the engine consumed this turn, in order.
    pub delivered_steers: Vec<String>,
}

impl Outcome {
    pub fn needs_owner(&self) -> bool { self.proposal || self.draft || self.permission || self.choice }
}

#[derive(Default)]
struct Inner {
    frames: VecDeque<Frame>,
    bytes: usize,
    next_seq: u64,
    closed: bool,
    subs: Vec<Subscriber>,
    steps: Vec<Step>,
    heavy_sent: bool,
    outcome: Outcome,
    cancel_reason: Option<String>,
}

pub struct RunLog {
    pub run_id: String,
    pub session_id: String,
    pub domain: String,
    pub todo_id: Option<String>,
    /// `console` / `feishu_bot` / `queue` (`inbound_hook` for webhook turns).
    pub origin: String,
    pub started_at: String,
    /// `{text, attachments}` of the owner's message for this turn.
    pub user: Value,
    started: Instant,
    permission_url: Option<String>,
    inner: Mutex<Inner>,
}

pub struct RunLogInit { pub session_id: String, pub domain: String, pub todo_id: Option<String>, pub origin: String, pub user: Value, pub permission_url: Option<String> }

fn new_run_id() -> String {
    let hex = crate::mcp::binding::new_run_token().unwrap_or_else(|_| crate::util::sha256(format!("{:?}{}", Instant::now(), std::process::id()), 32));
    format!("r_{}", &hex[..16])
}

impl RunLog {
    /// A new log whose first frame is `run_started`.
    pub fn start(init: RunLogInit) -> Arc<Self> {
        let log = Arc::new(Self {
            run_id: new_run_id(), session_id: init.session_id, domain: init.domain, todo_id: init.todo_id, origin: init.origin,
            started_at: crate::util::iso_now(), user: init.user, started: Instant::now(), permission_url: init.permission_url,
            inner: Mutex::new(Inner { next_seq: 1, ..Default::default() }),
        });
        let started = json!({
            "run_id": log.run_id, "session_id": log.session_id, "domain": log.domain, "origin": log.origin,
            "started_at": log.started_at, "user": log.user,
        });
        log.push("run_started", started);
        log
    }

    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn elapsed_seconds(&self) -> f64 { (self.started.elapsed().as_secs_f64() * 10.0).round() / 10.0 }

    /// Appends a frame (stamped with its `seq`) and fans it out; returns the seq, or 0 once the run has ended.
    pub fn push(&self, event: &str, payload: Value) -> u64 {
        let mut g = self.lock();
        if g.closed { return 0; }
        self.note(&mut g, event, &payload);
        let seq = Self::append(&mut g, event, payload);
        if event == "tool" && g.steps.len() >= HEAVY_STEPS && !g.heavy_sent {
            g.heavy_sent = true;
            let heavy = json!({"steps": g.steps.len(), "elapsed_seconds": self.elapsed_seconds()});
            Self::append(&mut g, "heavy", heavy);
        }
        seq
    }

    fn note(&self, g: &mut Inner, event: &str, p: &Value) {
        let o = &mut g.outcome;
        match event {
            "proposal" => o.proposal = true,
            "draft" => o.draft = true,
            "permission_request" => o.permission = true,
            "steer" if p["status"] == "delivered" => o.delivered_steers.push(crate::util::s(&p["steer_id"])),
            "done" => {
                o.cancelled = p["cancelled"] == true;
                o.choice = crate::util::s(&p["full_text"]).contains("```zeno-choice");
                if p["proposals"].as_array().is_some_and(|a| !a.is_empty()) { o.proposal = true; }
                if p["drafts"].as_array().is_some_and(|a| !a.is_empty()) { o.draft = true; }
            }
            "tool" => {
                let id = crate::util::s(&p["id"]);
                let (name, summary) = (crate::util::s(&p["name"]), crate::util::s(&p["summary"]));
                match g.steps.iter_mut().find(|st| st.id == id) {
                    Some(st) => {
                        if st.name.is_empty() { st.name = name; }
                        if !summary.is_empty() { st.summary = summary; }
                    }
                    None if !id.is_empty() => g.steps.push(Step { id, name, summary }),
                    None => {}
                }
            }
            _ => {}
        }
    }

    fn append(g: &mut Inner, event: &str, mut payload: Value) -> u64 {
        let seq = g.next_seq;
        g.next_seq += 1;
        if let Some(obj) = payload.as_object_mut() { obj.insert("seq".into(), json!(seq)); }
        let frame = Frame::build(seq, event, payload);
        g.subs.retain(|sub| sub(&frame));
        g.bytes += frame.text.len();
        g.frames.push_back(frame);
        if g.bytes > LOG_CAP_BYTES { Self::trim(g); }
        if matches!(event, "done" | "error") {
            g.outcome.terminal = Some(event.into());
            g.closed = true;
            g.subs.clear();
        }
        seq
    }

    /// Drops the oldest delta frames down to ~3/4 of the cap (amortized; everything else is kept).
    fn trim(g: &mut Inner) {
        let mut excess = g.bytes.saturating_sub(LOG_CAP_BYTES * 3 / 4);
        let mut freed = 0;
        g.frames.retain(|f| {
            if excess == 0 || f.event != "delta" { return true; }
            excess = excess.saturating_sub(f.text.len());
            freed += f.text.len();
            false
        });
        g.bytes -= freed;
    }

    /// Replays frames with `seq > after_seq`, then follows live (unless the run already ended).
    pub fn attach(&self, after_seq: u64, sub: Subscriber) {
        let mut g = self.lock();
        for f in g.frames.iter().filter(|f| f.seq > after_seq) {
            if !sub(f) { return; }
        }
        if !g.closed { g.subs.push(sub); }
    }

    /// Ends the log without a terminal frame (drops every attacher).
    pub fn close(&self) {
        let mut g = self.lock();
        g.closed = true;
        g.subs.clear();
    }

    pub fn is_closed(&self) -> bool { self.lock().closed }
    pub fn steps(&self) -> Vec<Step> { self.lock().steps.clone() }
    pub fn outcome(&self) -> Outcome { self.lock().outcome.clone() }
    pub fn set_cancel_reason(&self, reason: Option<&str>) { self.lock().cancel_reason = reason.map(str::to_string); }
    pub fn cancel_reason(&self) -> Option<String> { self.lock().cancel_reason.clone() }

    /// `GET /api/chat/active` view.
    pub fn summary(&self) -> Value {
        json!({
            "run_id": self.run_id, "session_id": self.session_id, "domain": self.domain, "origin": self.origin,
            "started_at": self.started_at, "user": self.user, "steps": self.lock().steps.len(), "elapsed_seconds": self.elapsed_seconds(),
        })
    }
    #[cfg(test)]
    pub fn frames(&self) -> Vec<Frame> { self.lock().frames.iter().cloned().collect() }
}

/// Permission requests of a run are written into its log; the owner answers from any attached console.
impl ChatEventSink for RunLog {
    fn send(&self, event: &str, payload: Value) -> bool { self.push(event, payload) > 0 }
    fn is_closed(&self) -> bool { RunLog::is_closed(self) }
    fn permission_url(&self) -> Option<String> { self.permission_url.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn init() -> RunLogInit {
        RunLogInit { session_id: "s_log01".into(), domain: "personal".into(), todo_id: None, origin: "console".into(), user: json!({"text": "hi", "attachments": []}), permission_url: None }
    }
    fn log() -> Arc<RunLog> { RunLog::start(init()) }
    fn sub() -> (Subscriber, mpsc::Receiver<Frame>) {
        let (tx, rx) = mpsc::channel();
        (Box::new(move |f: &Frame| tx.send(f.clone()).is_ok()), rx)
    }

    #[test]
    fn replay_live_multiple_attachers_and_close_on_terminal() {
        let log = log();
        log.push("meta", json!({"engine": "x"}));
        let (a, ra) = sub();
        log.attach(0, a);
        let (b, rb) = sub();
        log.attach(1, b);
        log.push("delta", json!({"text": "hello"}));
        log.push("done", json!({"ok": true, "full_text": "hello"}));
        assert_eq!(log.push("delta", json!({"text": "late"})), 0, "nothing after the terminal frame");
        let got_a: Vec<(u64, String)> = ra.try_iter().map(|f| (f.seq, f.event)).collect();
        assert_eq!(got_a, vec![(1, "run_started".into()), (2, "meta".into()), (3, "delta".into()), (4, "done".into())]);
        let got_b: Vec<Frame> = rb.try_iter().collect();
        assert_eq!(got_b.iter().map(|f| f.seq).collect::<Vec<_>>(), vec![2, 3, 4]);
        assert_eq!(got_b[1].sse(), "id: 3\nevent: delta\ndata: {\"text\":\"hello\",\"seq\":3}\n\n");
        assert_eq!(got_b[1].data["seq"], 3);
        // Attaching after the end replays then closes (the sender is dropped right away).
        let (c, rc) = sub();
        log.attach(3, c);
        assert_eq!(rc.iter().map(|f| f.event).collect::<Vec<_>>(), vec!["done".to_string()]);
        assert_eq!(log.outcome().terminal.as_deref(), Some("done"));
    }

    #[test]
    fn detached_receivers_unsubscribe_without_affecting_the_run() {
        let log = log();
        let (a, ra) = sub();
        log.attach(0, a);
        drop(ra);
        assert!(log.push("delta", json!({"text": "x"})) > 0);
        assert!(log.lock().subs.is_empty());
    }

    #[test]
    fn heavy_fires_once_at_fifteen_tool_steps_and_steps_track_summaries() {
        let log = log();
        for i in 0..20 {
            log.push("tool", json!({"id": format!("t{i}"), "name": "Bash", "status": "running"}));
            log.push("tool", json!({"id": format!("t{i}"), "name": "Bash", "status": "done", "ok": true, "summary": format!("ran {i}")}));
        }
        let heavy: Vec<Frame> = log.frames().into_iter().filter(|f| f.event == "heavy").collect();
        assert_eq!(heavy.len(), 1);
        assert_eq!(heavy[0].data["steps"], 15);
        assert!(heavy[0].data["elapsed_seconds"].is_number() && heavy[0].data["seq"].is_number());
        let steps = log.steps();
        assert_eq!((steps.len(), steps[3].summary.as_str()), (20, "ran 3"));
        assert_eq!(log.summary()["steps"], 20);
    }

    #[test]
    fn a_permission_request_survives_detach_and_is_answered_after_reattach() {
        use crate::chat_permissions::Broker;
        use std::time::Duration;
        let log = RunLog::start(RunLogInit { permission_url: Some("http://127.0.0.1:1/api/chat/permission/request".into()), ..init() });
        let (a, ra) = sub();
        log.attach(0, a);
        let broker = Arc::new(Broker::new(Duration::from_secs(30)));
        let guard = broker.register_run("s_log01", Some(log.clone() as Arc<dyn ChatEventSink>), &[], &[]);
        let (b, body) = (broker.clone(), json!({"nonce": guard.nonce, "session": "s_log01", "tool_name": "Bash", "input": {"command": "ls"}, "tool_use_id": "tu1"}));
        let waiter = std::thread::spawn(move || b.request(&body));
        let start = Instant::now();
        while !broker.has_pending("s_log01") && start.elapsed() < Duration::from_secs(5) { std::thread::sleep(Duration::from_millis(10)); }
        drop(ra); // the browser went away
        std::thread::sleep(Duration::from_millis(700));
        assert!(broker.has_pending("s_log01"), "request still waiting");
        let (c, rc) = sub();
        log.attach(0, c);
        let req = rc.try_iter().find(|f| f.event == "permission_request").expect("replayed to the new attacher");
        assert_eq!(broker.decide(&json!({"session_id": "s_log01", "request_id": req.data["request_id"], "decision": "allow_once"})).0, 200);
        assert_eq!(waiter.join().unwrap()["behavior"], "allow");
        assert!(rc.recv_timeout(Duration::from_secs(2)).is_ok_and(|f| f.event == "permission_resolved"));
    }

    #[test]
    fn over_the_cap_only_old_deltas_are_trimmed() {
        let log = log();
        log.push("meta", json!({}));
        let chunk = "x".repeat(64 * 1024);
        for _ in 0..80 { log.push("delta", json!({"text": chunk})); }
        log.push("permission_request", json!({"request_id": "r"}));
        for _ in 0..10 { log.push("delta", json!({"text": chunk})); }
        let frames = log.frames();
        let bytes: usize = frames.iter().map(|f| f.sse().len()).sum();
        assert!(bytes <= LOG_CAP_BYTES, "{bytes}");
        for ev in ["run_started", "meta", "permission_request"] { assert!(frames.iter().any(|f| f.event == ev), "{ev}"); }
        assert!(frames.windows(2).all(|w| w[0].seq < w[1].seq));
        assert!(log.outcome().permission);
    }
}
