use super::super::{SCHEMA, VERSION, chat_ids, prepare, read, runner_ids, write};
use super::*;
use rusqlite::TransactionBehavior;
use std::collections::BTreeMap;

fn put(r: &Path, rel: &str, text: &str) { util::atomic_write(&r.join(rel), text.as_bytes()).unwrap(); }
fn rec(content: &str, at: &str) -> Value { json!({"role": "user", "content": content, "at": at}) }
fn jsonl(rows: &[Value]) -> String { rows.iter().map(|v| format!("{v}\n")).collect() }
fn chat_file(id: &str, messages: &[Value]) -> String {
    json!({"id": id, "domain": "all", "title": "t", "created_at": "2026-11-01T00:00:00+08:00", "updated_at": "2026-12-01T00:00:00+08:00", "messages": messages}).to_string()
}
fn chat(r: &Path, id: &str) -> Option<RawChat> { read(r, |c| get_chat(c, id)).unwrap() }
fn runner(r: &Path, id: &str) -> Option<RawRunner> { read(r, |c| get_runner(c, id)).unwrap() }
fn contents(c: &RawChat) -> Vec<String> { c.messages.iter().map(|m| s(&m["content"])).collect() }

/// Every old session file with its bytes.
fn old_files(r: &Path) -> BTreeMap<String, Vec<u8>> { find(r).unwrap().all().map(|f| (f.clone(), fs::read(r.join(f)).unwrap())).collect() }

const MSG_AT: &str = "2026-12-02T10:00:00+08:00";

/// One chat, the main session (two messages only in the archive, one in both, one only in the window) and one runner
/// session, with what else lay around in these folders.
fn seed(r: &Path) {
    put(r, "state/chat_sessions/s_0001.json", r#"{"id":"s_0001","domain":"work","title":"t","created_at":"a","updated_at":"b","later":{"price":1.50},"messages":[
        {"role":"user","content":"问","at":"1","later":1.50},{"role":"assistant","content":"答","at":"1"}]}"#);
    let (m0, m1, m2, m3) = (rec("零", "2026-11-30T10:00:00+08:00"), rec("一", "2026-12-01T10:00:00+08:00"), rec("二", MSG_AT), rec("三", MSG_AT));
    let mut newer = m2.clone();
    newer["proposal_ids"] = json!(["p_1"]);
    let mut main: Value = serde_json::from_str(&chat_file("main", &[newer, m3])).unwrap();
    main["archived_count"] = json!(9);
    put(r, "state/chat_sessions/main.json", &main.to_string());
    put(r, "state/chat/main-2026-11.jsonl", &jsonl(&[m0]));
    put(r, "state/chat/main-2026-12.jsonl", &jsonl(&[m1.clone(), m2, m1]));
    put(r, "state/runner_sessions/rs-agy-1/meta.json", &json!({"session_id": "rs-agy-1", "state": "completed", "updated_at": "2026-12-02", "later": [1]}).to_string());
    put(r, "state/runner_sessions/rs-agy-1/messages.jsonl", &jsonl(&[json!({"role": "user", "text": "做"}), json!({"role": "assistant", "text": "好"})]));
    put(r, "state/runner_sessions/rs-agy-1/events.jsonl", &jsonl(&[1, 2, 2, 3].map(|seq| json!({"seq": seq, "kind": "text", "text": "x"}))));
    put(r, "state/runner_sessions/rs-agy-1/turns/turn-1.prompt", "做");
    put(r, "state/runner_sessions/rs-agy-1/meta.lock", "");
    put(r, "state/chat_sessions/.zeno-abc.tmp", "{");
    put(r, "state/chat_sessions/s_empty.json", "");
    put(r, "state/sessions/todos/home/a.json", "{}");
}

/// [`prepare`] up to the commit.
fn take_in(r: &Path) -> (Connection, Sources) {
    let mut conn = connect(&db_path(r), Kind::Full).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
    tx.execute_batch(SCHEMA).unwrap();
    let stored = import_files(r, &tx).unwrap();
    tx.execute_batch(&format!("PRAGMA user_version={VERSION};")).unwrap();
    tx.commit().unwrap();
    (conn, stored)
}

#[test]
fn moves_every_session_and_removes_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    seed(r);
    assert!(pending(r));
    let sources = old_files(r).len();
    // The first read does it.
    assert_eq!(read(r, chat_ids).unwrap(), ["main", "s_0001"]);

    let c = chat(r, "s_0001").unwrap();
    assert_eq!((c.header["later"].to_string(), c.messages[0]["later"].to_string()), (r#"{"price":1.50}"#.into(), "1.50".into()));
    assert_eq!((contents(&c), c.window_start, c.header.get("messages")), (vec!["问".to_string(), "答".into()], 1, None));

    let main = chat(r, "main").unwrap();
    assert_eq!((contents(&main).concat().as_str(), main.window_start), ("零一二三", 3));
    assert_eq!((&main.messages[2]["proposal_ids"], main.header.get("archived_count")), (&json!(["p_1"]), None), "the window copy wins");

    let run = runner(r, "rs-agy-1").unwrap();
    assert_eq!((&run.meta["later"], run.messages.len()), (&json!([1]), 2));
    assert_eq!(run.events.iter().map(|e| e["seq"].as_i64().unwrap()).collect::<Vec<_>>(), [1, 2, 3, 4], "a repeated number shifts what follows");

    assert!(old_files(r).is_empty() && !pending(r));
    for gone in [CHATS, MAIN_ARCHIVE, DEAD_DIR, "state/runner_sessions/rs-agy-1/meta.lock"] { assert!(!r.join(gone).exists(), "{gone}"); }
    assert!(r.join("state/runner_sessions/rs-agy-1/turns/turn-1.prompt").is_file());
    let recorded: i64 = read(r, |c| c.query_row("SELECT count(*) FROM imports", [], |x| x.get(0)).map_err(sql_err)).unwrap();
    assert_eq!(recorded as usize, sources);
}

#[test]
fn nothing_to_move() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    // A session that keeps only its `turns/`.
    put(r, "state/runner_sessions/rs-agy-1/turns/turn-1.prompt", "做");
    assert!(!pending(r));
    prepare(r).unwrap();
    assert!(read(r, chat_ids).unwrap().is_empty() && read(r, runner_ids).unwrap().is_empty());
    assert!(r.join("state/runner_sessions/rs-agy-1/turns/turn-1.prompt").is_file());
}

#[test]
fn parts_of_a_session_are_enough() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    put(r, "state/chat/main-2026-12.jsonl", &jsonl(&[rec("一", "1"), rec("二", "2")]));
    put(r, "state/runner_sessions/rs-agy-2/messages.jsonl", &jsonl(&[json!({"role": "user", "text": "做"})]));
    prepare(r).unwrap();
    let main = chat(r, "main").unwrap();
    assert_eq!((contents(&main).concat().as_str(), main.window_start, &main.header["domain"]), ("一二", 3, &json!("all")));
    let run = runner(r, "rs-agy-2").unwrap();
    assert_eq!((run.meta, run.messages.len()), (json!({"session_id": "rs-agy-2"}), 1));
}

#[test]
fn a_damaged_file_stops_the_move_and_nothing_changes() {
    for (rel, text, line) in [
        ("state/chat_sessions/s_0001.json", "{\"id\": \"s_0001\", \"title\": \"机密", ""),
        ("state/chat_sessions/s_0002.json", "{\"id\": \"s_0002\", \"title\": [\"机密\"]}", ""),
        ("state/chat_sessions/s_0003.json", "{\"id\": \"s_0003\", \"messages\": [{\"role\": \"user\"}, [\"机密\"]]}", "第 2 条"),
        ("state/chat/main-2026-12.jsonl", "{\"role\": \"机密\n{\"role\":\"user\",\"content\":\"x\",\"at\":\"1\"}\n", "第 1 行"),
        ("state/runner_sessions/rs-agy-1/meta.json", "[\"机密\"]", ""),
        ("state/runner_sessions/rs-agy-1/messages.jsonl", "{}\n机密\n{}\n", "第 2 行"),
        // Complete, so not a line cut off while it was written.
        ("state/runner_sessions/rs-agy-1/events.jsonl", "{\"seq\":1}\n{\"seq\":2,\n", "第 2 行"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        seed(r);
        put(r, rel, text);
        let before = old_files(r);
        let e = prepare(r).unwrap_err();
        assert!(e.starts_with("数据升级失败") && e.contains(rel) && e.contains(line) && !e.contains("机密"), "{rel}: {e}");
        assert!(read(r, chat_ids).unwrap_err().contains(rel), "{rel}: an error, not an empty list");
        assert_eq!(old_files(r), before, "{rel}");
        let tables: i64 = Connection::open(db_path(r)).unwrap().query_row("SELECT count(*) FROM sqlite_master", [], |x| x.get(0)).unwrap();
        assert_eq!(tables, 0, "{rel}: rolled back");
        // Repaired: the same data moves.
        fs::remove_file(r.join(rel)).unwrap();
        prepare(r).unwrap();
        assert!(old_files(r).is_empty(), "{rel}");
    }
}

#[test]
fn an_unfinished_last_line_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    put(r, "state/chat/main-2026-12.jsonl", &format!("{}{{\"role\": \"us", jsonl(&[rec("一", "1")])));
    put(r, "state/runner_sessions/rs-agy-1/messages.jsonl", "{\"role\": \"user\", \"text\": \"a\"}\n{\"role\": \"user\", \"text\": \"b\"}");
    put(r, "state/runner_sessions/rs-agy-1/events.jsonl", "{\"seq\": 1}\n\n{\"se");
    prepare(r).unwrap();
    assert_eq!(chat(r, "main").unwrap().messages.len(), 1);
    let run = runner(r, "rs-agy-1").unwrap();
    assert_eq!((run.messages.len(), run.events.len()), (2, 1), "a complete last line counts without its line end");
    assert!(old_files(r).is_empty());
}

#[test]
fn files_left_by_a_crash_are_removed_without_a_second_import() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    seed(r);
    drop(take_in(r));
    assert!(pending(r) && !old_files(r).is_empty());
    // Used before the next start: one chat deleted, another one edited and longer.
    write(r, |c| c.execute("DELETE FROM chat_sessions WHERE id='s_0001'", []).map_err(sql_err)).unwrap();
    let mut main = chat(r, "main").unwrap();
    main.messages[3]["proposal_ids"] = json!(["p_2"]);
    main.messages.push(rec("四", "5"));
    main.header["title"] = json!("新");
    write(r, |c| put_chat(c, &main)).unwrap();
    prepare(r).unwrap();
    assert!(old_files(r).is_empty() && !pending(r));
    assert_eq!(chat(r, "s_0001"), None, "a deleted chat does not come back");
    assert_eq!(chat(r, "main").unwrap(), main);
}

#[test]
fn files_of_an_older_process_add_only_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    seed(r);
    prepare(r).unwrap();
    write(r, |c| c.execute("DELETE FROM chat_sessions WHERE id='s_0001'", []).map_err(sql_err)).unwrap();
    // The old process still knew the session as it was before the import.
    put(r, "state/chat_sessions/s_0001.json", &chat_file("s_0001", &[rec("还在写", "9")]));
    put(r, "state/chat_sessions/s_0009.json", &chat_file("s_0009", &[rec("新会话", "9")]));
    put(r, "state/chat/main-2026-12.jsonl", &jsonl(&[rec("一", "2026-12-01T10:00:00+08:00"), rec("四", "2026-12-03T10:00:00+08:00")]));
    let meta = |state: &str, at: &str| json!({"session_id": "rs-agy-1", "state": state, "updated_at": at}).to_string();
    put(r, "state/runner_sessions/rs-agy-1/meta.json", &meta("cancelled", "2026-12-03"));
    put(r, "state/runner_sessions/rs-agy-1/messages.jsonl", &jsonl(&[json!({"role": "user", "text": "做"}), json!({"role": "assistant", "text": "好"}), json!({"role": "user", "text": "做"})]));
    put(r, "state/runner_sessions/rs-agy-1/events.jsonl", &jsonl(&[json!({"seq": 3, "kind": "text", "text": "x"}), json!({"seq": 4, "kind": "turn_end"})]));
    prepare(r).unwrap();

    assert_eq!(read(r, chat_ids).unwrap(), ["main", "s_0009"], "deleted stays deleted");
    let main = chat(r, "main").unwrap();
    assert_eq!((contents(&main).concat().as_str(), main.window_start), ("零一二三四", 3));
    let run = runner(r, "rs-agy-1").unwrap();
    assert_eq!((&run.meta["state"], run.messages.len()), (&json!("cancelled"), 3), "a repeated message is not taken for a copy");
    assert_eq!((run.events.len(), &run.events[4]), (5, &json!({"seq": 5, "kind": "turn_end"})));
    assert!(old_files(r).is_empty());

    // An older meta does not replace a newer one.
    put(r, "state/runner_sessions/rs-agy-1/meta.json", &meta("running", "2026-12-01"));
    prepare(r).unwrap();
    assert_eq!(runner(r, "rs-agy-1").unwrap(), run);
}

#[test]
fn a_difference_after_the_commit_keeps_every_file() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    seed(r);
    let before = old_files(r);
    let (conn, stored) = take_in(r);
    conn.execute("UPDATE chat_messages SET payload='{\"role\":\"user\",\"content\":\"改\",\"at\":\"1\"}' WHERE session_id='s_0001' AND seq=1", []).unwrap();
    finish(r, &conn, &stored);
    assert_eq!(old_files(r), before);
    assert!(r.join("state/chat_sessions/.zeno-abc.tmp").exists() && r.join(DEAD_DIR).exists());
    // Neither does the next start, which still opens the database.
    prepare(r).unwrap();
    assert_eq!(old_files(r), before);
    assert_eq!(read(r, chat_ids).unwrap().len(), 2);
}

#[cfg(unix)]
#[test]
fn a_task_of_the_old_version_is_cancelled_and_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    seed(r);
    let meta = "state/runner_sessions/rs-agy-1/meta.json";
    let with = |state: &str| json!({"session_id": "rs-agy-1", "state": state, "active_pid": std::os::unix::process::parent_id(), "turn_count": 3}).to_string();
    put(r, meta, &with("running"));
    let before = old_files(r);
    let e = prepare(r).unwrap_err();
    assert!(e.starts_with("数据升级失败") && e.contains("rs-agy-1"), "{e}");
    assert!(r.join("state/runner_sessions/rs-agy-1/turns/turn-3.cancel").is_file());
    assert_eq!(old_files(r), before);
    // It saw the file and stopped.
    put(r, meta, &with("cancelled"));
    prepare(r).unwrap();
    assert_eq!(runner(r, "rs-agy-1").unwrap().meta["state"], "cancelled");
}
