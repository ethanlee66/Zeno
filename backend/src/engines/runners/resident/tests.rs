use super::*;
use crate::{base::util, data::records::runner::ManagedSessionMeta};
use serde_json::json;
use std::sync::mpsc;

fn meta(state: &str, pid: Option<u32>) -> ManagedSessionMeta {
    serde_json::from_value(json!({
        "session_id": "rs-codex-1-001", "runner_id": "codex", "title": "t", "workspace_path": "", "state": state,
        "active_pid": pid, "turn_count": 1, "started_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    })).unwrap()
}

#[test]
fn a_panicking_worker_thread_closes_its_turn() {
    let dir = util::test_root();
    let state_after = |pid: Option<u32>| {
        crate::data::session_store::seed_runner(dir.path(), "rs-codex-1-001", json!(meta("running", pid)), vec![], vec![]);
        run_guarded(dir.path(), "rs-codex-1-001", || panic!("boom"));
        managed_cli::read_meta(dir.path(), "rs-codex-1-001").unwrap().unwrap().state.as_str()
    };
    assert_eq!(state_after(Some(std::process::id())), "failed");
    assert_eq!(state_after(None), "running", "a follow-up that waits for its worker is not ours to close");
}

#[test]
fn a_session_has_one_worker_at_a_time() {
    let first = WorkerSlot::enter("rs-one");
    let _other = WorkerSlot::enter("rs-two");
    let (tx, rx) = mpsc::channel();
    let next = thread::spawn(move || {
        let _slot = WorkerSlot::enter("rs-one");
        tx.send(()).unwrap();
    });
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    drop(first);
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    next.join().unwrap();
}

#[test]
fn only_the_plain_push_lock_can_share_a_process() {
    let dir = util::test_root();
    let mut m = meta("running", None);
    let mut env = crate::data::next_input::push_lock_env(dir.path(), &[]);
    assert_eq!(Profile::for_turn(dir.path(), &m, &env), Some(Profile::PushLocked));
    env.insert("GIT_CONFIG_KEY_1".into(), "remote.origin.pushurl".into());
    assert_eq!(Profile::for_turn(dir.path(), &m, &env), None);
    m.release_ok = true;
    assert_eq!(Profile::for_turn(dir.path(), &m, &env), Some(Profile::Standard));
}
