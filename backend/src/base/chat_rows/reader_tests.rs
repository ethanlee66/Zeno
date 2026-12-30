//! Every reader handles a source that writes the shared rows, with Slack as the example.
use super::*;
use crate::{
    base::{events, testkit::{root_with_domains, write_exec_script}},
    data::{api_context::Api, outbox, todos::{self, Todos}, triage_ledger},
    knowledge::search,
    channels::attachments,
    engines::task_session,
    server::router,
};
use serde_json::json;

const AT_ME: &str = "slack:T01ABC-C02XYZ-1766712345-123456";
const P2P: &str = "slack:T01ABC-D03QRS-1766712346-000100";
const EXTRA: &str = "slack:T09ZZZ-C07AAA-1766712347-000200";
const SIDE: &str = "slack:T05SID-D01SID-1766712348-000300";

fn at(minutes_ago: i64) -> String { (Local::now() - Duration::minutes(minutes_ago)).to_rfc3339() }
fn row(id: &str, tag: &str, ago: i64, content: &str) -> Value {
    let chat = id.split('-').nth(1).unwrap();
    let group = !chat.starts_with('D');
    json!({"id": id, "source_tag": tag, "chat_id": chat, "chat_name": if group { "#release" } else { "Bob Lee" }, "chat_type": if group { "group" } else { "p2p" },
        "sender": "Bob Lee", "sender_id": "U1", "sender_type": "user", "direction": "in", "at_me": tag == TAG_AT_ME, "create_time": at(ago), "content": content, "emoji_only": content.starts_with(':')})
}
fn own(id: &str, ago: i64, content: &str) -> Value {
    let mut r = row(id, TAG_P2P, ago, content);
    (r["direction"], r["sender"]) = (json!("out"), json!("Me"));
    r
}
fn put(r: &Path, dir: &str, rows: &[Value]) { util::append_jsonl(&r.join(dir).join(format!("{}.jsonl", Local::now().format("%Y-%m-%d"))), rows).unwrap(); }

/// `work` with a primary and an extra connection, `side` with its own.
fn root() -> tempfile::TempDir {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "is_default": true}, {"id": "side", "label": "Side"}]));
    let conn = |id: &str, ws: &str, primary: bool| json!({"id": id, "kind": "slack", "workspace": ws, "enabled": true, "primary": primary, "config": {}});
    util::write_json(&tmp.path().join("config/sources.json"), &json!({"version": 2, "connections": [conn("sl", "work", true), conn("sl-client", "work", false), conn("sl-side", "side", true)]})).unwrap();
    put(tmp.path(), "inbox/work/slack", &[
        row(AT_ME, TAG_AT_ME, 30, "please approve the rollout"), row(P2P, TAG_P2P, 20, "lunch tomorrow at noon?"),
        row("slack:T01ABC-C02XYZ-1766712344-000001", TAG_CONTEXT, 31, "background chatter nobody asked about"),
        row("slack:T01ABC-C02XYZ-1766712349-000001", TAG_WATCH, 10, ":tada: :+1:"),
        own("slack:T01ABC-D03QRS-1766712350-000001", 5, "I will send the numbers tonight"),
    ]);
    put(tmp.path(), "inbox/work/slack/sl-client", &[row(EXTRA, TAG_WATCH, 25, "contract draft is ready for review")]);
    put(tmp.path(), "inbox/side/slack", &[row(SIDE, TAG_P2P, 15, "side project secret")]);
    tmp
}

#[test]
fn messages_travel_from_disk_to_the_todo_and_back_inside_their_workspace() {
    let tmp = root();
    let r = tmp.path();
    let mut batches = std::collections::BTreeMap::new();
    let opts = router::Options { mode: "prescreen".into(), force: true, skip_sync: true, ..Default::default() };
    router::guards::Guard::new(r, &json!({}), &opts).prescreen_with(&mut |d, _, v, _| { batches.insert(d.to_string(), v.clone()); true }).unwrap();
    let ids = |v: &Value| v["message_ids"].as_array().unwrap().iter().map(s).collect::<Vec<_>>();
    assert_eq!(ids(&batches["work"]), [AT_ME, P2P, "slack:T01ABC-D03QRS-1766712350-000001", EXTRA], "neither context nor emoji-only rows");
    assert_eq!((&batches["work"]["signals"], &batches["work"]["channels"]), (&json!(["slack_at_me", "slack_delta", "slack_p2p"]), &json!(["slack"])));
    assert_eq!(ids(&batches["side"]), [SIDE]);

    let log = r.join("prompt.log");
    let reply = json!({"adds": [{"title": "Approve the rollout", "sec": "active", "msg": 1}], "summary": "ok"}).to_string();
    let result = json!({"event": "result", "result": {"conversation_id": "c1", "status": "SUCCESS", "num_turns": 1, "response": reply, "usage": {"input_tokens": 1, "output_tokens": 1}}});
    let bin = write_exec_script(r, "fake-agy.sh", &format!("#!/bin/sh\ncat >> \"{}\"\necho '{{\"event\":\"init\",\"conversation_id\":\"c1\",\"init\":{{\"model\":\"gemini-4-hydrogen\"}}}}'\ncat <<'EOF'\n{result}\nEOF\n", log.display()));
    let cfg = crate::engines::brain::BrainConfig { provider: "agy".into(), model: "gemini-4-hydrogen-medium".into(), effort: "medium".into(), triage_effort: "low".into(), binary: bin.to_string_lossy().into_owned(), ..Default::default() };
    assert!(crate::intake::triage::single_shot::run_domain_triage(r, &cfg, "work", "prescreen_guard", &json!({}), "evt_rows").unwrap().ok);
    let prompt = util::read_text(&log).unwrap();
    for text in ["please approve the rollout", "lunch tomorrow at noon?", "contract draft is ready for review", "I will send the numbers tonight"] { assert_eq!(prompt.matches(text).count(), 1, "{text}\n{prompt}"); }
    for text in ["background chatter", ":tada:", "side project secret"] { assert!(!prompt.contains(text), "{text}"); }
    assert!(triage_ledger::reviewed_ids(r, "work").contains(EXTRA));

    let todo = Todos::new(r).list("work", false).unwrap().remove(0);
    assert!(todo.details.iter().any(|d| d.contains("Slack · `#release` · Bob Lee")), "{:?}", todo.details);
    assert_eq!(todo.source_ids, [AT_ME], "the id keeps its case");
    assert!(crate::data::todos::converted_for_domain(r, "work").unwrap().contains(AT_ME));
    let mut ctx = crate::base::context::Context::new(r);
    let (st, doc) = ctx.query(events::date(), "work", &todo.source_ids[0]).unwrap();
    assert_eq!((st, &doc["message"]["content"], &doc["before"][0]["content"]), (200, &json!("please approve the rollout"), &json!("background chatter nobody asked about")));
    assert_eq!(ctx.query(events::date(), "side", AT_ME).unwrap().0, 403);

    let hits = |domain: &str, query: &str, channel: Option<&str>| search::query_history(r, &search::HistoryQuery { domain: domain.into(), query: query.into(), channel: channel.map(Into::into), limit: 10, ..Default::default() }).unwrap();
    assert_eq!(hits("work", "contract draft", Some("slack")).len(), 1);
    assert_eq!(hits("work", "background chatter", None).len(), 1, "context rows can be found");
    assert!(hits("side", "contract draft", None).is_empty() && hits("work", "side project", None).is_empty());
    assert!(hits("work", "contract draft", Some("feishu")).is_empty());
    let found = search::lookup_source_id(r, EXTRA).unwrap();
    assert!(found.len() == 1 && (found[0].domain.as_str(), found[0].channel.as_str(), found[0].chat_id.as_str()) == ("work", "slack", "C07AAA"), "{found:?}");
    assert_eq!(todos::source_ids(&hits("work", "contract draft", None)[0].doc_id), [EXTRA], "a pasted search result names one message");
    assert_eq!(search::recent_in_chat(r, "work", "#release", 10).unwrap().len(), 4);
}

#[test]
fn todo_text_recognises_every_kind() {
    for k in KINDS {
        let id = format!("{}:T01-C02_x-1766712345-123456", k.kind);
        assert_eq!(todos::source_ids(&format!("来源：{} · `{id}`，见 {id}。", k.label)), [id.as_str()]);
        assert_eq!(todos::source_ids(&format!("x{id}")), Vec::<String>::new());
        let tmp = root();
        let store = Todos::new(tmp.path());
        store.add("work", "triage", "P1", "**Task**", &json!({"children": [format!("Source: `{id}`")]})).unwrap();
        assert!(crate::data::todos::converted_for_domain(tmp.path(), "work").unwrap().contains(&id));
        assert_eq!(store.add("work", "triage", "P1", "**Same**", &json!({"dedupe_id": id})).unwrap()["already_exists"], true);
        assert!(outbox::channels().contains(&k.kind) && search::channels().contains(&k.kind));
    }
}

#[test]
fn inbox_lists_every_connection_and_records_what_it_served() {
    let tmp = root();
    let r = tmp.path();
    util::write_json(&r.join("inbox/work/slack/latest.json"), &json!({"api_status": "ok", "warnings": ["search:read is missing"], "synced_at": "t1"})).unwrap();
    util::write_json(&r.join("inbox/work/slack/sl-client/latest.json"), &json!({"api_status": "auth_failed", "errors": ["token revoked"]})).unwrap();
    let mut api = Api::new(r);
    api.mcp_actor.triage_event = "evt_inbox".into();
    let mut call = |args: Value| {
        let resp = crate::tools::mcp::handle(&mut api, &json!({"id": 1, "method": "tools/call", "params": {"name": "zeno_get_inbox", "arguments": args}})).unwrap();
        serde_json::from_str::<Value>(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let all = call(json!({"domain": "work", "only_unreviewed": true}));
    let (main, extra) = (&all["collectors"]["slack"], &all["collectors"]["connections"]["sl-client"]);
    let ids = |v: &Value| v["messages"].as_array().unwrap().iter().map(|m| s(&m["id"])).collect::<Vec<_>>();
    assert_eq!((ids(main).len(), ids(main)[0].as_str(), ids(extra)), (4, AT_ME, vec![EXTRA.to_string()]), "oldest first, no context rows");
    assert_eq!((&main["api_status"], &main["warnings"][0], &main["synced_at"], &extra["api_status"], &extra["errors"][0], &extra["kind"]),
        (&json!("ok"), &json!("search:read is missing"), &json!("t1"), &json!("auth_failed"), &json!("token revoked"), &json!("slack")));
    assert!(!all.to_string().contains("side project"));
    let served = util::read_json(&r.join(triage_ledger::SERVED_FILE))["evt_inbox"]["ids"].clone();
    assert!(served.as_object().unwrap().len() == 5 && served[EXTRA] == "work" && served[AT_ME] == "work", "{served}");
    let few = call(json!({"domain": "work", "limit": 1}));
    assert_eq!((&few["collectors"]["slack"]["remaining"], &few["collectors"]["slack"]["truncated"], &few["remaining_count"]), (&json!(3), &json!(true), &json!(3)));
}

#[test]
fn drafts_take_channel_recipient_and_tone_from_the_message() {
    let tmp = root();
    let r = tmp.path();
    // Own words in a group are the last choice for a private chat.
    let mut group = own("slack:T01ABC-C02XYZ-1766712360-000001", 1, "team, deploying in five minutes");
    group["chat_name"] = json!("#release");
    put(r, "inbox/work/slack", &[group, own("slack:T01ABC-D09OTH-1766712361-000001", 60, "sure, call you later"), own("slack:T01ABC-D03QRS-1766712362-000001", 90, ":thumbsup:")]);
    put(r, "inbox/side/slack", &[own("slack:T05SID-D01SID-1766712363-000001", 2, "side words stay there")]);
    search::sync_index(r).unwrap();
    let sample = crate::knowledge::reply_voice::sample(r, "work", "slack", "", &search::lookup_source_id(r, P2P).unwrap()).unwrap();
    assert_eq!(sample.turns, [vec!["I will send the numbers tonight".to_string()], vec!["sure, call you later".into()], vec!["team, deploying in five minutes".into()]]);

    let store = Todos::new(r);
    let id = s(&store.add("work", "active", "P1", "**Lunch**", &json!({"children": [format!("Source: `{P2P}`")]})).unwrap()["todo"]["id"]);
    assert_eq!(outbox::infer_todo_draft_defaults(r, "work", &id), ("slack".into(), "Bob Lee".into(), vec![P2P.to_string()]));
    let draft = outbox::create(r, outbox::NewDraft { domain: "work".into(), channel: "slack".into(), to: "Bob Lee".into(), text: "Noon works".into(), ..Default::default() }).unwrap();
    assert_eq!(draft.channel, "slack");
    assert!(task_session::reply_target(r, "side", &[P2P.into()]).is_none());
    assert_eq!(task_session::reply_target(r, "work", &["dec:x".into(), P2P.into()]), Some(("Bob Lee".into(), "slack".into(), vec![P2P.into()])));
}

#[test]
fn attachments_stay_silent_and_the_domain_map_names_the_files() {
    let tmp = root();
    let r = tmp.path();
    assert_eq!(attachments::kind_of(P2P), None);
    assert!(attachments::sibling_sources(r, "work", &[P2P.into()], "see the screenshot", &[]).is_empty());
    let listed = attachments::list(r, "work", P2P);
    assert!(listed.items.is_empty() && listed.unavailable.is_empty());
    let (inputs, notes) = task_session::source_attachment_inputs(&[P2P.into()], &[], |_| panic!("nothing to collect"));
    assert!(inputs.is_empty() && notes.is_empty());
    let map = crate::data::domain_map::render(r).unwrap();
    assert!(map.contains("`inbox/work/slack/<YYYY-MM-DD>.jsonl`") && map.contains("`inbox/work/slack/sl-client/<YYYY-MM-DD>.jsonl`"), "{map}");
}

#[test]
fn recent_messages_of_every_connection_come_newest_first() {
    let tmp = root();
    let r = tmp.path();
    let order: Vec<String> = recent(r, "inbox/work", 24).iter().map(|(_, m)| s(&m["id"])).collect();
    assert_eq!((order.len(), order[0].as_str(), order[5].as_str()), (6, "slack:T01ABC-D03QRS-1766712350-000001", "slack:T01ABC-C02XYZ-1766712344-000001"));
    assert_eq!((count(r, "inbox/work", 7), count(r, "inbox/side", 7)), (5, 1));
}
