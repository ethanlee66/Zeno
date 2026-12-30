//! What a chat message from a paired device needs on top of the shared handlers: it is sent only once, and the device
//! hears that its reply has ended even if it left in the meantime. Send ids live in memory only.
use crate::data::attention::{self, Event};
use crate::{base::util::s, data::chat_runlog::Subscriber};
use std::{cell::{Cell, RefCell}, collections::VecDeque, path::PathBuf, sync::{Arc, Mutex, MutexGuard}};

const MAX_SENDS: usize = 512;

pub fn valid_send_id(id: &str) -> bool { (8..=64).contains(&id.len()) && crate::base::util::valid_store_id(id) }

/// The latest (device id, send id) pairs that were handed on.
#[derive(Default)]
pub struct Sends(Mutex<VecDeque<(String, String)>>);
impl Sends {
    fn lock(&self) -> MutexGuard<'_, VecDeque<(String, String)>> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }
    /// `None`: this device already sent it.
    pub fn claim(self: &Arc<Self>, device_id: &str, send_id: &str) -> Option<Claim> {
        let key = (device_id.to_string(), send_id.to_string());
        let mut sent = self.lock();
        if sent.contains(&key) { return None; }
        if sent.len() >= MAX_SENDS { sent.pop_front(); }
        sent.push_back(key.clone());
        Some(Claim { sends: self.clone(), key })
    }
}

#[derive(Clone)]
pub struct Claim { sends: Arc<Sends>, key: (String, String) }
impl Claim {
    /// The message did not go through: the same id may try again.
    pub fn forget(&self) { self.sends.lock().retain(|k| *k != self.key); }
}

/// Request extension of a `POST /api/chat/ask` that came from a device.
#[derive(Clone)]
pub struct DeviceAsk { pub root: PathBuf, pub claim: Option<Claim> }
impl DeviceAsk {
    /// Wraps the device's own subscriber so that it stays on the run log until the turn ends, also once the device is
    /// gone. Then `chat_reply` is recorded, unless the owner stopped the turn.
    pub fn follow(self, device: Subscriber) -> Subscriber {
        let (turn, connected) = (RefCell::new(None::<(String, String)>), Cell::new(true));
        Box::new(move |f| {
            match f.event.as_str() {
                "run_started" => *turn.borrow_mut() = Some((s(&f.data["domain"]), s(&f.data["session_id"]))),
                // Refused before the turn started (e.g. `session_busy`): inside a 200 stream, but nothing was sent.
                "error" if f.seq == 0 => if let Some(c) = &self.claim { c.forget(); },
                "done" | "error" if f.data["cancelled"] != true => if let Some((domain, sid)) = turn.take() {
                    // On a thread of its own: subscribers run under the log lock and must not wait for a file.
                    let root = self.root.clone();
                    std::thread::spawn(move || attention::emit(&root, Event::new("chat_reply", &domain, &sid).in_session(&sid)));
                },
                _ => {}
            }
            if connected.get() { connected.set(device(f)); }
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{data::chat_runlog::{Frame, RunLog, RunLogInit}, server::remote::test_support::enabled_root};
    use serde_json::{Value, json};
    use std::{path::Path, time::Duration};

    #[test]
    fn a_send_is_claimed_once_per_device_and_the_oldest_is_dropped() {
        for id in ["12345678", "aZ_-0000", &"x".repeat(64)] { assert!(valid_send_id(id), "{id}"); }
        for id in ["", "1234567", &"x".repeat(65), "1234 678", "1234/678", "1234.678", "消息消息消息"] { assert!(!valid_send_id(id), "{id}"); }
        let sends = Arc::new(Sends::default());
        let first = sends.claim("dev_a", "send-000").unwrap();
        assert!(sends.claim("dev_a", "send-000").is_none() && sends.claim("dev_b", "send-000").is_some());
        first.forget();
        assert!(sends.claim("dev_a", "send-000").is_some() && sends.claim("dev_b", "send-000").is_none(), "only its own");
        for i in 1..MAX_SENDS { assert!(sends.claim("dev_a", &format!("send-{i:03}")).is_some()); }
        assert_eq!(sends.lock().len(), MAX_SENDS);
        assert!(sends.claim("dev_a", "send-000").is_none() && sends.claim("dev_b", "send-000").is_some(), "the oldest made room");
    }

    fn run() -> Arc<RunLog> {
        RunLog::start(RunLogInit { session_id: "s_phone01".into(), domain: "personal".into(), todo_id: None, origin: "console".into(), user: json!({"text": "MARKER"}), permission_url: None })
    }
    fn rows(root: &Path) -> Vec<Value> { crate::base::util::read_json(&attention::path(root))["events"].as_array().cloned().unwrap_or_default() }
    fn wait_rows(root: &Path, n: usize) -> Vec<Value> {
        for _ in 0..200 { if rows(root).len() >= n { break; } std::thread::sleep(Duration::from_millis(10)); }
        rows(root)
    }

    #[test]
    fn the_end_of_a_turn_is_recorded_without_the_device_but_not_a_stop() {
        let root = enabled_root();
        let r = root.path();
        let ask = || DeviceAsk { root: r.into(), claim: None };
        // Stopped first, so that a wrong event would be in front of the others.
        let stopped = run();
        stopped.attach(0, ask().follow(Box::new(|_| true)));
        stopped.push("done", json!({"ok": true, "cancelled": true}));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!attention::path(r).exists());
        for (i, end) in ["done", "error"].into_iter().enumerate() {
            let log = run();
            let seen = Arc::new(Mutex::new(0));
            let n = seen.clone();
            log.attach(0, ask().follow(Box::new(move |_| { *n.lock().unwrap() += 1; false })));
            log.push("delta", json!({"text": "MARKER"}));
            log.push(end, json!({"full_text": "MARKER"}));
            assert_eq!(*seen.lock().unwrap(), 1, "a device that left gets nothing more");
            let row = wait_rows(r, i + 1).pop().unwrap();
            assert_eq!((&row["type"], &row["domain"], &row["ref_id"], &row["session_id"]), (&json!("chat_reply"), &json!("personal"), &json!("s_phone01"), &json!("s_phone01")), "{end}");
        }
        assert!(rows(r).len() == 2 && !crate::base::util::read_text(&attention::path(r)).unwrap().contains("MARKER"));
    }

    #[test]
    fn a_turn_that_never_started_may_be_sent_again() {
        let root = enabled_root();
        let sends = Arc::new(Sends::default());
        let sub = DeviceAsk { root: root.path().into(), claim: sends.claim("dev_a", "send-000") }.follow(Box::new(|_| true));
        sub(&Frame::unlogged("error", json!({"code": "session_busy"})));
        assert!(sends.claim("dev_a", "send-000").is_some());
        std::thread::sleep(Duration::from_millis(100));
        assert!(!attention::path(root.path()).exists());
    }
}
