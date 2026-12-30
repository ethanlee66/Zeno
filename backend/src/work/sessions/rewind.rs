//! `rewind_turn` of [`super::send_api`]: the owner changes a message that was already sent. Its turn and everything
//! after it are removed, and the session goes on with the new message. The first message starts the to-do over.
use super::{Scope, send_now, speaker_of};
use crate::{base::{http::{self, Http}, util::Result}, data::session_queue, work::proposals};
use serde_json::{Value, json};
use std::path::Path;

/// The caller holds the scope's dispatch lock. Nothing is removed unless the new message is on its way.
pub(super) fn send(root: &Path, scope: &Scope, body: &Value) -> Result<Http> {
    let refuse = |code: &str| Ok(http::error_tr(root, 409, code, &[]));
    let Some(turn) = body["rewind_turn"].as_u64().and_then(|t| u32::try_from(t).ok()).filter(|t| *t > 0) else { return refuse("rewind_conflict") };
    if scope.active(root).is_some() { return refuse("run_active"); }
    let Some(p) = scope.current_session(root)? else { return refuse("rewind_conflict") };
    // The console names the session it shows: another one may have taken over since.
    if body["proposal_id"].as_str().is_some_and(|id| !id.trim().is_empty() && id.trim() != p.id) { return refuse("rewind_conflict"); }
    if let Some(code) = proposals::rewind_refusal(root, &p, turn)? { return refuse(code); }
    let (code, mut out) = send_now(root, scope, body, speaker_of(root, scope, body))?;
    if let Some(o) = out.as_object_mut() { o.insert("queue".into(), json!(session_queue::load_queue(root, scope))); }
    Ok((code, out))
}

#[cfg(test)]
mod tests {
    use super::super::{queue, send_api};
    use super::*;
    use crate::{
        base::{testkit::{root_with_domains, write_exec_script}, util::{self, s}},
        data::{artifacts, card_store, session_store::runner as store, todos::Todos},
        engines::runners::{self, events::SessionTail, managed_cli},
    };
    use std::{fs, path::PathBuf};

    /// A to-do on a fake `claude` that logs its arguments and its prompt, and answers `答<n>`.
    struct Env { root: tempfile::TempDir, tid: String, log: PathBuf }

    impl Env {
        fn new() -> Self {
            let root = root_with_domains(json!([{"id": "work", "label": "Work"}, {"id": "personal", "label": "Personal", "is_default": true}]));
            let r = root.path();
            let (log, n) = (r.join("prompts.log"), r.join("n"));
            let script = format!("#!/bin/sh\nprintf '%s\\n' \"ARGS $*\" > '{0}'\ncat >> '{0}'\nprintf x >> '{1}'\n\
                printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"native-1\",\"result\":\"答%s\"}}\\n' \"$(wc -c < '{1}' | tr -d ' ')\"\n", log.display(), n.display());
            let bin = write_exec_script(r, "claude", &script);
            util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "claude", "runners": {"claude": {"binary": bin}}}})).unwrap();
            let tid = s(&Todos::new(r).add("work", "triage", "P1", "梳理对账链路", &json!({})).unwrap()["todo"]["id"]);
            Self { root, tid, log }
        }
        fn r(&self) -> &Path { self.root.path() }
        fn send(&self, extra: Value) -> Http {
            let mut body = json!({"domain": "work", "todo_id": self.tid});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            send_api(self.r(), &body).unwrap()
        }
        /// Sends and runs the turn; the session and the log of its CLI.
        fn turn(&self, extra: Value) -> (Value, String) {
            let (code, out) = self.send(extra);
            assert_eq!(code, 200, "{out}");
            assert_eq!(crate::tools::turn_host::run_worker(self.r(), &s(&out["proposal"]["receipt"]["session_id"])).unwrap()["ok"], true);
            (out["proposal"].clone(), fs::read_to_string(&self.log).unwrap())
        }
        fn view(&self, pid: &Value) -> Value { super::super::settle::session_events_api(self.r(), "work", pid.as_str().unwrap(), 0, 1000).unwrap().1 }
        fn listed(&self) -> Vec<String> {
            proposals::list(self.r(), Some("work"), Some(&self.tid), None).unwrap()["proposals"].as_array().unwrap().iter().map(|p| s(&p["id"])).collect()
        }
    }

    #[test]
    fn a_later_message_is_replaced_and_the_agent_starts_from_what_is_left() {
        let e = Env::new(); let r = e.r();
        let (p, _) = e.turn(json!({"message": "第一轮：查原因"}));
        let sid = s(&p["receipt"]["session_id"]);
        e.turn(json!({"message": "第二轮：错的方向"}));
        e.turn(json!({"message": "第三轮：接着错"}));
        let seen = e.view(&p["id"]);
        let marks: Vec<_> = seen["snapshot"]["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "user").map(|m| (m["turn"].clone(), m["editable"] == true)).collect();
        assert_eq!(marks, [(json!(1), true), (json!(2), true), (json!(3), true)]);
        assert!(store::messages(r, &sid, None).unwrap().iter().all(|m| !m.editable), "only the view is marked");
        let mut tail = SessionTail::default();
        tail.read(r, &sid).unwrap();
        let last = store::last_seq(r, &sid).unwrap();

        // Refused, nothing changed.
        for (body, code) in [(json!({"rewind_turn": 9}), "rewind_conflict"), (json!({"rewind_turn": 0}), "rewind_conflict"), (json!({"rewind_turn": 2, "proposal_id": "p_other0001"}), "rewind_conflict")] {
            let mut body = body;
            body["message"] = json!("改");
            let (status, out) = e.send(body);
            assert!(status == 409 && out["code"] == code, "{out}");
        }
        assert_eq!(e.send(json!({"message": " ", "rewind_turn": 2})).0, 400);
        assert_eq!((store::messages(r, &sid, None).unwrap().len(), store::last_seq(r, &sid).unwrap()), (6, last));

        let (code, out) = e.send(json!({"message": "第二轮：换个方向", "rewind_turn": 2}));
        assert!(code == 200 && out["mode"] == "followup" && out["queue"]["items"] == json!([]), "{out}");
        assert!(out["proposal"]["receipt"]["result_summary"].is_null() && out["proposal"]["receipt"]["turn"] == 3, "{out}");
        assert_eq!(e.send(json!({"message": "再改", "rewind_turn": 1})).1["code"], "run_active");
        let turns = r.join(format!("state/runner_sessions/{sid}/turns"));
        for t in [2, 3] { for ext in ["prompt", "display", "stdout.log"] { assert!(!turns.join(format!("turn-{t}.{ext}")).exists(), "{t}.{ext}"); } }
        let read = tail.read(r, &sid).unwrap();
        let cut = read.events.iter().find(|ev| ev.kind == "rewind").unwrap();
        assert!(cut.from_turn == Some(2) && cut.seq == last + 1, "{cut:?}");
        assert_eq!(read.snapshot.messages.iter().map(|m| (m.turn.unwrap(), m.text.as_str())).collect::<Vec<_>>(), [(1, "第一轮：查原因"), (1, "答1"), (4, "第二轮：换个方向")]);

        assert_eq!(crate::tools::turn_host::run_worker(r, &sid).unwrap()["ok"], true);
        let log = fs::read_to_string(&e.log).unwrap();
        assert!(!log.contains("--resume") && !log.contains("错的方向") && !log.contains("接着错"), "{log}");
        assert!(log.contains("第一轮：查原因") && log.contains("答1") && log.contains("换个方向"), "{log}");
        let evs = store::last_events(r, &sid, 0, 0).unwrap();
        assert!(evs.iter().all(|ev| ev.kind == "rewind" || matches!(ev.turn, 1 | 4)) && evs.windows(2).all(|w| w[1].seq > w[0].seq), "{evs:?}");
        // The next message resumes the new conversation.
        assert!(e.turn(json!({"message": "继续"})).1.contains("--resume native-1"));
        // Turn 2 is gone now.
        assert_eq!(e.send(json!({"message": "改", "rewind_turn": 2})).1["code"], "rewind_conflict");
    }

    #[test]
    fn the_first_message_starts_the_to_do_over_without_the_old_session() {
        let e = Env::new(); let r = e.r();
        let (old, _) = e.turn(json!({"message": "第一轮：错的任务", "provider": "claude", "model": "haiku"}));
        Todos::new(r).upsert_workbench_note("work", &e.tid, "旧会话的进展").unwrap();
        artifacts::attach(r, "work", &e.tid, "summary", "旧会话的结论", "旧会话的正文", "t").unwrap();
        e.turn(json!({"message": "第二轮"}));
        let (new, log) = e.turn(json!({"message": "第一轮：对的任务", "rewind_turn": 1}));
        assert!(new["id"] != old["id"] && new["payload"]["model"] == "haiku", "{new}");
        assert!(log.contains("对的任务") && log.contains("梳理对账链路"), "{log}");
        for gone in ["错的任务", "第二轮", "旧会话的进展", "旧会话的结论", "旧会话的正文", "答1", "--resume"] { assert!(!log.contains(gone), "{gone}: {log}"); }
        assert_eq!(e.listed(), [s(&new["id"])]);
        assert_eq!(proposals::todo_session_summaries(r, "work")[&e.tid]["proposal_id"], new["id"]);
        // Also when it is named, the old one is not continued.
        assert!(proposals::reusable_session(r, "work", &e.tid, old["id"].as_str()).unwrap().is_none());
        assert_eq!(e.turn(json!({"message": "继续"})).0["id"], new["id"]);
        assert!(e.view(&old["id"])["snapshot"]["messages"].as_array().unwrap().iter().all(|m| m.get("editable").is_none()));
    }

    #[test]
    fn a_removed_approval_brings_back_the_plan_phase_and_files_come_along() {
        let e = Env::new(); let r = e.r();
        let (p, _) = e.turn(json!({"message": "第一轮"}));
        let (pid, sid) = (s(&p["id"]), s(&p["receipt"]["session_id"]));
        let elsewhere = tempfile::tempdir().unwrap();
        let file = elsewhere.path().join("需求.txt");
        fs::write(&file, "x").unwrap();
        let inputs = json!([{"kind": "local_file", "path": file.to_string_lossy(), "name": "需求.txt"}]);
        e.turn(json!({"message": "先出方案", "inputs": inputs}));
        let go = crate::base::prompts::tr(crate::base::i18n::Locale::ZhCn, "design.approved", &[("nonce", "n1")]);
        managed_cli::send_followup_with_meta(r, &sid, &go, runners::FollowupMeta { via: Some(crate::data::next_input::VIA_ZENO), ..Default::default() }).unwrap();
        crate::tools::turn_host::run_worker(r, &sid).unwrap();
        card_store::update_proposal(r, "work", &pid, |p| { p.receipt.as_mut().unwrap().design_phase = Some("implementing".into()); true });
        assert_eq!(e.send(json!({"message": "改", "rewind_turn": 3})).1["code"], "rewind_unsupported", "the approval is not the owner's text");
        let (p, log) = e.turn(json!({"message": "先出另一个方案", "inputs": inputs, "rewind_turn": 2}));
        assert_eq!(p["receipt"]["design_phase"], "design");
        assert!(log.contains("需求.txt") && !log.contains("方案已批准 [ref:"), "{log}");
        let sent = managed_cli::read_messages(r, &sid, 2).remove(0);
        assert_eq!((sent.text.contains("另一个方案"), sent.inputs.len()), (true, 1));
    }

    #[test]
    fn another_runner_takes_over_from_the_replaced_message() {
        let e = Env::new(); let r = e.r();
        let (p, _) = e.turn(json!({"message": "第一轮：查原因"}));
        e.turn(json!({"message": "第二轮：错的方向"}));
        let log = r.join("other.log");
        crate::base::testkit::set_external_runner(r, "other", "other.sh", &format!("#!/bin/sh\ncase \"$1\" in\n  manifest) echo '{{\"protocol_version\":1,\"supports_followup\":true}}' ;;\n\
            status) echo '{{\"state\":\"completed\",\"messages\":[{{\"role\":\"user\",\"text\":\"q\"}},{{\"role\":\"assistant\",\"text\":\"ok\"}}]}}' ;;\n  start) cat > '{}'; echo '{{\"session_id\":\"ext-1\"}}' ;;\nesac\n", log.display()));
        let (code, out) = e.send(json!({"message": "第二轮：换个方向", "rewind_turn": 2, "runner_id": "external:other"}));
        assert!(code == 200 && out["mode"] == "started", "{out}");
        let started = fs::read_to_string(&log).unwrap();
        assert!(started.contains("第一轮：查原因") && started.contains("换个方向") && !started.contains("错的方向"), "{started}");
        let left = managed_cli::read_messages(r, &s(&p["receipt"]["session_id"]), 9);
        assert_eq!(left.iter().map(|m| m.turn.unwrap()).collect::<Vec<_>>(), [1, 1]);
        assert_eq!(e.listed().len(), 2);
        // The new one goes on, also when it began in the second the old one ended.
        for (id, created) in [(&p["id"], "2026-12-01T10:00:00+09:00"), (&out["proposal"]["id"], "2026-12-01T10:05:00+09:00")] {
            card_store::update_proposal(r, "work", id.as_str().unwrap(), |p| { (p.created_at, p.updated_at) = (created.into(), "2026-12-01T10:05:00+09:00".into()); true }).unwrap();
        }
        assert_eq!(Scope::todo("work", &e.tid).current_session(r).unwrap().unwrap().id, s(&out["proposal"]["id"]));
        // The new session keeps its own conversation: nothing there can be replaced.
        super::super::settle_finished_turn(r, &Scope::todo("work", &e.tid));
        assert_eq!(e.send(json!({"message": "改", "rewind_turn": 1})).1["code"], "rewind_unsupported");
        assert!(e.view(&out["proposal"]["id"])["snapshot"]["messages"].as_array().unwrap().iter().all(|m| m.get("editable").is_none()));
    }

    #[test]
    fn a_refused_start_keeps_the_old_session() {
        let e = Env::new(); let r = e.r();
        let (old, _) = e.turn(json!({"message": "第一轮"}));
        let (code, _) = e.send(json!({"message": "改", "rewind_turn": 1, "runner_id": "external:none"}));
        assert_ne!(code, 200);
        assert_eq!(e.listed(), [s(&old["id"])]);
        assert_eq!(managed_cli::read_messages(r, &s(&old["receipt"]["session_id"]), 9).len(), 2);
    }

    #[test]
    fn waiting_messages_are_edited_moved_and_sent_now() {
        let e = Env::new(); let r = e.r();
        let (_, out) = e.send(json!({"message": "第一轮"}));
        let sid = s(&out["proposal"]["receipt"]["session_id"]);
        for text in ["甲", "乙", "丙"] { assert_eq!(e.send(json!({"message": text, "model": "haiku", "provider": "claude"})).1["mode"], "queued"); }
        let scope = Scope::todo("work", &e.tid);
        let items = || crate::data::session_queue::load_queue(r, &scope).items;
        let texts = || items().into_iter().map(|i| i.text).collect::<Vec<_>>();
        let ids: Vec<String> = items().into_iter().map(|i| i.id).collect();
        let call = |f: fn(&Path, &Value) -> Result<Http>, id: &str, extra: Value| {
            let mut body = json!({"domain": "work", "todo_id": e.tid, "id": id});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            f(r, &body).unwrap()
        };
        let (code, out) = call(queue::update_api, &ids[1], json!({"message": "乙二"}));
        assert!(code == 200 && out["queue"]["items"][1]["id"] == json!(ids[1]) && out["queue"]["items"][1]["model"] == "haiku", "{out}");
        assert_eq!(call(queue::update_api, &ids[1], json!({"message": "乙二", "provider": "claude", "model": "opus"})).1["queue"]["items"][1]["model"], "opus");
        assert_eq!(call(queue::update_api, &ids[1], json!({"message": " "})).0, 400);
        assert_eq!(call(queue::move_api, &ids[2], json!({"to": 0})).0, 200);
        assert_eq!(texts(), ["丙", "甲", "乙二"]);
        for f in [queue::update_api, queue::move_api, queue::send_now_api] {
            let (code, out) = call(f, "qt_gone", json!({"to": 0, "message": "x"}));
            assert!(code == 404 && out["code"] == "not_found", "{out}");
        }

        let (code, out) = call(queue::send_now_api, &ids[1], json!({}));
        assert!(code == 200 && out["mode"] == "interrupted" && out["queue"]["paused"] == false, "{out}");
        assert_eq!((texts(), managed_cli::read_messages(r, &sid, 1)[0].text.as_str()), (vec!["丙".to_string(), "甲".into()], "乙二"));
        // The stopped turn reports its end late: the queue still goes on after the new one.
        queue::on_turn_settled(r, &scope, "cancelled");
        assert!(!crate::data::session_queue::load_queue(r, &scope).paused);
        // A message that cannot be sent stays where it was.
        let queue_file = r.join(format!("state/sessions/queues/todo__work__{}.json", e.tid));
        let mut stored = util::read_json(&queue_file);
        stored["items"][1]["payload"]["inputs"] = json!([{"kind": "local_file", "path": "/nope/missing.txt", "name": "missing.txt"}]);
        util::write_json(&queue_file, &stored).unwrap();
        assert_ne!(call(queue::send_now_api, &ids[0], json!({})).0, 200);
        assert_eq!(texts(), ["丙", "甲"]);
    }
}
