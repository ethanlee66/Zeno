use super::*;
use crate::{
    ask::chat::ask_sync,
    base::{testkit::{root_with_domains, write_exec_script}, util},
    data::{records::{chat::ChatRecord, crew::CrewStep, dispatch::{Dispatch, State}}, session_store::{self, dispatch as rows}},
    engines::brain::fast::test_support::{canned_server, sse},
    work::crews::api,
};
use serde_json::{Value, json};
use std::{fs, sync::{Mutex, MutexGuard}};

const LEAD: &str = "s_lead01";
const LONG: ContextUsage = ContextUsage { total_tokens: 130_000, max_tokens: 1_000_000, percentage: 13, auto_compact_threshold: None };

/// Workspace `work` with a crew whose lead is a fake Claude Code: each new session of it gets the next number. One test
/// at a time: a turn claims its topic in the whole process.
fn root() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "is_default": true}]));
    let r = tmp.path();
    util::write_json(&r.join(crews::FILE), &json!({"crews": [{"id": "shop", "name": "Shop", "workspace": "work", "repo": "/code/shop", "chat_session": LEAD, "members": [{"id": "lead", "name": "后端", "duty": "接口"}]}]})).unwrap();
    store_chat::replace(r, &ChatSession { id: LEAD.into(), domain: "work".into(), title: "Shop".into(), ..Default::default() });
    write_exec_script(r, "claude.sh", &r#"#!/bin/sh
{ printf '%s\n' "$@"; head -n 1; } > 'ROOT/run'
case "$*" in *--resume*) ;; *) echo x >> 'ROOT/sessions' ;; esac
printf '{"type":"result","subtype":"success","is_error":false,"session_id":"claude-%s","result":"答复"}\n' "$(wc -l < 'ROOT/sessions' | tr -d ' ')"
"#.replace("ROOT", &r.to_string_lossy()));
    on_claude(r);
    (alone, tmp)
}
fn brain(r: &Path, cfg: Value) { util::write_json(&r.join("config/brain.json"), &cfg).unwrap(); }
fn on_claude(r: &Path) { brain(r, json!({"mode": "local_cli", "provider": "claude", "binary": r.join("claude.sh")})); }
fn on_fast_brain(r: &Path, base: &str) { brain(r, json!({"mode": "disabled", "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("{base}/v1"), "model": "mock-1"}})); }

fn lead(r: &Path) -> ChatSession { store_chat::load(r, LEAD).unwrap().unwrap() }
fn change(r: &Path, f: impl FnOnce(&mut ChatSession)) { let mut sess = lead(r); f(&mut sess); store_chat::replace(r, &sess); }
/// The newest reply as if the engine had reported this.
fn reported(r: &Path, usage: ContextUsage) { change(r, |s| s.messages.last_mut().unwrap().context_usage = Some(usage)); }
/// What the engine was started with for this message.
fn ask(r: &Path, extra: Value) -> String {
    let mut body = json!({"domain": "work", "session_id": LEAD});
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let (code, out) = ask_sync(r, &body).unwrap();
    assert_eq!(code, 200, "{out}");
    fs::read_to_string(r.join("run")).unwrap()
}
fn say(r: &Path, text: &str) -> String { ask(r, json!({"message": text})) }
fn says(text: &str) -> (u16, String) { (200, sse(&[json!({"model": "mock-1", "choices": [{"delta": {"content": text}}]})])) }
fn talked(n: usize) -> Vec<ChatRecord> {
    (1..=n).map(|i| ChatRecord { role: if i % 2 == 1 { "user" } else { "assistant" }.into(), content: format!("旧消息{i:02}"), at: format!("2026-12-01T08:{i:02}:00+08:00"), ..Default::default() }).collect()
}
fn stored(r: &Path) -> Option<Handover> { handover::valid(r, "shop", &lead(r)).map(|(h, _)| h) }

#[test]
fn a_long_session_is_replaced_once_with_the_handover_and_what_came_after_it() {
    let (_alone, tmp) = root(); let r = tmp.path();
    change(r, |s| s.messages = talked(20));
    assert!(!say(r, "先加导出").contains("--resume"));
    reported(r, LONG);
    let due_now = due(r, LEAD).expect("long, and nothing in work");
    let asked = prompt(r, &due_now);
    assert!(["旧消息01", "先加导出", "`lead` 后端", "没说过就写没说过"].iter().all(|t| asked.contains(t)), "{asked}");
    // A turn while it is written still goes on in the old session.
    assert!(say(r, "写交接时说的话").contains("--resume\nclaude-1"));
    keep(r, &due_now, "主人要导出 CSV").unwrap();
    assert_eq!(stored(r).map(|h| (h.upto, h.replaces)), Some((22, "claude-1".into())));
    reported(r, LONG);
    assert!(due(r, LEAD).is_none(), "this session has its handover");

    let run = say(r, "继续");
    assert!(!run.contains("--resume") && run.contains("主人要导出 CSV") && run.contains("没有任何推送、合并或发布的许可"), "{run}");
    assert!(run.contains("写交接时说的话") && run.contains("先加导出") && !run.contains("旧消息12"), "{run}");
    let run = say(r, "然后呢");
    assert!(run.contains("--resume\nclaude-2") && !run.contains("主人要导出 CSV"), "{run}");
    // Whenever the engine has to start anew it is told again.
    change(r, |s| s.native_session_id = None);
    assert!(say(r, "再来").contains("主人要导出 CSV"));

    let (code, out) = api::handover_api(r, "shop").unwrap();
    assert!(code == 200 && out["handover"]["text"] == "主人要导出 CSV", "{out}");
    assert_eq!(api::handover_api(r, "nope").unwrap().0, 404);

    // The owner goes back to a message it covers: what it tells no longer holds. Messages are told apart by the
    // second they were sent in.
    std::thread::sleep(std::time::Duration::from_millis(1_100));
    let first = json!({"seq": 21, "created_at": lead(r).messages[20].at});
    let run = ask(r, json!({"message": "改成导出 Excel", "rewind": first}));
    assert!(!run.contains("主人要导出 CSV") && run.contains("旧消息20") && stored(r).is_none(), "{run}");
    assert!(api::handover_api(r, "shop").unwrap().1["handover"].is_null());
}

#[test]
fn a_handover_is_due_between_jobs_or_when_it_cannot_wait() {
    let (_alone, tmp) = root(); let r = tmp.path();
    let usage = |total_tokens, max_tokens| ContextUsage { total_tokens, max_tokens, ..Default::default() };
    let is_due = || due(r, LEAD).is_some();
    say(r, "你好");
    assert!(!is_due(), "the engine said nothing");
    for (used, fits, want) in [(119_999, 0, false), (120_000, 0, true), (119_999, 200_000, false), (59_999, 100_000, false), (60_000, 100_000, true)] {
        reported(r, usage(used, fits));
        assert_eq!(is_due(), want, "{used} of {fits}");
    }
    let job = Dispatch { id: "d_1".into(), chat_session: LEAD.into(), state: State::Running, crew: Some(CrewStep { crew_id: "shop".into(), member_id: "lead".into(), job_id: "j_1".into(), step: 1, ..Default::default() }), ..Default::default() };
    session_store::write(r, |c| rows::put_record_on(c, &job)).unwrap();
    for (used, fits, want) in [(239_999, 0, false), (240_000, 0, true), (169_999, 200_000, false), (170_000, 200_000, true)] {
        reported(r, usage(used, fits));
        assert_eq!(is_due(), want, "{used} of {fits} while a member is at work");
    }
    // A turn that failed says nothing about the session.
    change(r, |s| s.messages.last_mut().unwrap().error = Some("x".into()));
    assert!(!is_due());
    change(r, |s| { s.messages.last_mut().unwrap().error = None; s.native_session_id = None; });
    assert!(!is_due(), "no session to replace");
    // An ordinary chat never gets one.
    let plain = ChatSession { id: "s_plain01".into(), native_session_id: Some("x".into()), messages: vec![ChatRecord { context_usage: Some(usage(900_000, 0)), ..talked(2).remove(1) }], ..lead(r) };
    store_chat::replace(r, &plain);
    assert!(due(r, "s_plain01").is_none());
}

#[test]
fn fast_brain_gets_a_handover_for_what_it_no_longer_sees() {
    let (_alone, tmp) = root(); let r = tmp.path();
    let fast = |n: usize| talked(n).into_iter().map(|m| ChatRecord { engine: (m.role == "assistant").then(|| "fast_brain".into()), ..m }).collect::<Vec<_>>();
    change(r, |s| s.messages = fast(12));
    assert!(due(r, LEAD).is_none());
    change(r, |s| s.messages = fast(14));
    let (base, server) = canned_server(vec![says(&json!({"handover": format!("长{}", "话".repeat(4_100))}).to_string())]);
    on_fast_brain(r, &base);
    write(r, LEAD).unwrap();
    assert!(server.join().unwrap()[0].contains("旧消息01"));
    let kept = stored(r).unwrap();
    assert!(kept.text.chars().count() == TEXT_MAX_CHARS && kept.replaces.is_empty() && due(r, LEAD).is_none(), "{kept:?}");

    let (base, server) = canned_server(vec![says("好")]);
    on_fast_brain(r, &base);
    assert_eq!(ask_sync(r, &json!({"domain": "work", "session_id": LEAD, "message": "继续"})).unwrap().0, 200);
    let sent: Value = serde_json::from_str(&server.join().unwrap()[0]).unwrap();
    let sent = sent["messages"].as_array().unwrap();
    assert!(sent[1].to_string().contains("长话话") && sent[2].to_string().contains("旧消息03") && sent.len() == 15, "{sent:?}");

    // Removing the member with this id leaves it; deleting the crew does not.
    let file = r.join("state/crews/shop/lead.handover.json");
    crews::amend(r, "shop", &json!({"remove": ["lead"]})).unwrap().unwrap();
    assert!(file.is_file());
    let late = Due { crew: crews::get(r, "shop").unwrap(), lead: lead(r), old: None, covered: 0 };
    crews::delete_api(r, &json!({"id": "shop"})).unwrap();
    keep(r, &late, "晚了").unwrap();
    assert!(!file.exists());
}
