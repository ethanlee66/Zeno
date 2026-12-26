use super::*;
use serde_json::json;

fn chat(id: &str, n: usize) -> RawChat {
    RawChat {
        id: id.into(), header: json!({"id": id, "domain": "all", "title": "t", "unknown": {"kept": 1.50}}), window_start: 1,
        messages: (0..n).map(|i| json!({"role": "user", "content": format!("第 {i} 条\n"), "at": "2026-12-08T10:00:00+08:00"})).collect(),
    }
}

/// Earlier releases can corrupt a WAL database written by several processes (sqlite.org/wal.html, "WAL-reset bug").
#[test]
fn bundled_sqlite_has_the_wal_reset_fix() {
    assert!(rusqlite::version_number() >= MIN_SQLITE, "bundled SQLite {} is too old", rusqlite::version());
}

#[test]
fn reading_creates_nothing_and_rows_come_back_as_stored() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    assert_eq!(read(r, chat_ids).unwrap(), Vec::<String>::new());
    assert!(!db_path(r).exists());

    let c = chat("s_0001", 3);
    write(r, |t| put_chat(t, &c)).unwrap();
    assert_eq!(read(r, |t| get_chat(t, "s_0001")).unwrap(), Some(c));
    let s = RawRunner { session_id: "rs-1".into(), meta: json!({"session_id": "rs-1", "x": null}), messages: vec![json!({"role": "user", "text": "a"})], events: vec![json!({"seq": 4, "kind": "text"}), json!({"seq": 7, "kind": "error"})] };
    write(r, |t| put_runner(t, &s)).unwrap();
    assert_eq!(read(r, |t| get_runner(t, "rs-1")).unwrap(), Some(s));
    #[cfg(unix)]
    for f in ["zeno.db", "zeno.db-wal"] {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(r.join("state").join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{f}");
    }
}

#[test]
fn a_failed_write_leaves_nothing_and_deleting_a_session_takes_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let res: Result<()> = write(r, |t| { put_chat(t, &chat("s_0001", 2))?; Err("stop".into()) });
    assert_eq!(res.unwrap_err(), "stop");
    assert!(read(r, chat_ids).unwrap().is_empty());
    write(r, |t| put_chat(t, &chat("s_0001", 2))).unwrap();
    write(r, |t| t.execute("DELETE FROM chat_sessions", []).map_err(sql_err)).unwrap();
    assert_eq!(read(r, |t| t.query_row("SELECT count(*) FROM chat_messages", [], |x| x.get::<_, i64>(0)).map_err(sql_err)).unwrap(), 0);
}

#[test]
fn a_database_of_a_newer_zeno_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(r, |t| put_chat(t, &chat("s_0001", 1))).unwrap();
    POOL.lock().unwrap().remove(r);
    Connection::open(db_path(r)).unwrap().execute_batch("PRAGMA user_version=99;").unwrap();
    assert!(read(r, chat_ids).unwrap_err().contains("更新版本"));
}

/// The database of the version before the dispatch tables: it gets them, and keeps what it holds.
#[test]
fn an_older_database_gets_the_missing_tables() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let c = chat("s_0001", 2);
    write(r, |t| put_chat(t, &c)).unwrap();
    POOL.lock().unwrap().remove(r);
    Connection::open(db_path(r)).unwrap().execute_batch("DROP TABLE chat_children; DROP TABLE dispatches; PRAGMA user_version=1;").unwrap();
    seed_row(r, "dispatches", json!({"id": "d_1", "state": "waiting"}));
    assert_eq!(read(r, |t| raw::rows(t, "dispatches")).unwrap(), vec![("d_1".to_string(), json!({"id": "d_1", "state": "waiting"}))]);
    assert_eq!(read(r, |t| get_chat(t, "s_0001")).unwrap(), Some(c));
}

#[test]
fn parallel_writers_lose_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(r, |t| put_chat(t, &chat("main", 0))).unwrap();
    std::thread::scope(|s| {
        for w in 0..8 {
            s.spawn(move || for i in 0..25 {
                write(r, |t| t.execute(
                    "INSERT INTO chat_messages(session_id, seq, payload) SELECT 'main', coalesce(max(seq), 0) + 1, ?1 FROM chat_messages WHERE session_id='main'",
                    [json!({"role": "user", "content": format!("{w}-{i}")}).to_string()]).map_err(sql_err)).unwrap();
            });
        }
    });
    let (n, last): (i64, i64) = read(r, |t| t.query_row("SELECT count(*), max(seq) FROM chat_messages", [], |x| Ok((x.get(0)?, x.get(1)?))).map_err(sql_err)).unwrap();
    assert_eq!((n, last), (200, 200));
}
