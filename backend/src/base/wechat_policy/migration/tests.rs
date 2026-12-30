use super::{*, super::{Policy, policy_path}};
use crate::base::{store::{Operation, Request, Store}, testkit::root_with_domains};

const NEW: &str = "config/wechat_policy.json";

/// A data root with this sources.json `wechat` section.
fn root(wechat: Value) -> tempfile::TempDir {
    let dir = root_with_domains(json!([{"id": "home", "is_default": true}, {"id": "work"}]));
    put(dir.path(), SOURCES, &json!({"version": 2, "connections": [], "keep": 1, "wechat": wechat}));
    dir
}
fn put(r: &Path, rel: &str, v: &Value) { util::write_json(&r.join(rel), v).unwrap(); }
fn get(r: &Path, rel: &str) -> Value { util::read_json_opt(&r.join(rel)).unwrap().unwrap_or(Value::Null) }
fn denied(r: &Path) -> Vec<String> { Policy::of_root(r).unwrap().patterns("deny_chats") }
fn backup_dirs(r: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(r.join("state/backups")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("wechat-policy-")).collect();
    v.sort();
    v
}
fn old_policy() -> Value { json!({"_comment": "mine", "key_file": "/k.json", "data_dir": "/d", "deny_chats": ["Casino"], "mention_only_chats": ["Noisy"], "redaction_mode": "strict", "ignore_filehelper": true}) }
fn moved() -> Value { json!({"_comment": "mine", "deny_chats": ["Casino"], "mention_only_chats": ["Noisy"], "redaction_mode": "strict", "ignore_filehelper": true}) }

#[test]
fn the_default_file_moves_once_with_everything_backed_up() {
    let dir = root(json!({"enabled": true, "wxvault3": {"enabled": false, "config_file": OLD_FILE}, "plugin": {"enabled": true}}));
    let r = dir.path();
    put(r, OLD_FILE, &old_policy());
    put(r, "state/seen_ids.json", &json!({"wechat:vault": ["wx3:1"], "wechat:plugin": ["wx3:2"]}));
    put(r, "state/sync_status.json", &json!({"cursors": {"wechat_vault": "x", "wechat_vault_backlog": true, "wechat_plugin": {"cursor": {}}}, "sources": {"wechat": {"status": "ok"}}}));
    let before = get(r, SOURCES);
    // Every reader waits for the move instead of applying the defaults.
    let e = Policy::of_root(r).err().unwrap();
    assert!(e.contains(NEW) && !e.contains("Casino"), "{e}");
    assert!(policy_path(r).is_err() && crate::base::rules::compile_for(r, &json!({})).is_err() && crate::base::config::Rules::load(r, &mut Default::default()).is_err());
    assert!(crate::channels::attachments::collection_blocked(r) && crate::channels::wechat_api::get_rules(r).is_err());

    assert!(run(r, false).unwrap().contains("预演") && r.join(OLD_FILE).is_file() && !r.join(NEW).exists(), "a dry run writes nothing");
    let lines = migrate_waiting(r).unwrap();
    assert!(!lines.is_empty() && !lines.join("").contains("Casino"), "{lines:?}");
    assert_eq!((get(r, NEW), r.join(OLD_FILE).exists()), (moved(), false));
    assert_eq!(get(r, SOURCES), json!({"version": 2, "connections": [], "keep": 1, "wechat": {"enabled": true, "plugin": {"enabled": true}}}));
    assert_eq!(get(r, "state/seen_ids.json"), json!({"wechat:plugin": ["wx3:2"]}));
    assert_eq!(get(r, "state/sync_status.json"), json!({"cursors": {"wechat_plugin": {"cursor": {}}}, "sources": {"wechat": {"status": "ok"}}}), "a plugin is on: no notice");
    let b = &backup_dirs(r)[0];
    assert_eq!((util::read_json(&b.join("old-policy.json")), util::read_json(&b.join("sources.json"))), (old_policy(), before));
    assert!(b.join("seen_ids.json").is_file() && b.join("sync_status.json").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(b.join("old-policy.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(denied(r), ["Casino"]);
    assert!(crate::channels::attachments::collection_blocked(r), "strict redaction still applies");

    // Later edits stay: a second run finds nothing to do.
    put(r, NEW, &json!({"deny_chats": ["Casino", "Later"]}));
    assert!(migrate_waiting(r).unwrap().is_empty() && run(r, true).unwrap().contains("无需迁移") && backup_dirs(r).len() == 1);
    assert_eq!(denied(r), ["Casino", "Later"]);
}

#[test]
fn a_custom_file_is_deleted_only_inside_config() {
    // Relative, in config/. The unused default file goes as well and never counts.
    let dir = root(json!({"wxvault3": {"config_file": " config/private/mine.json "}}));
    let r = dir.path();
    put(r, "config/private/mine.json", &old_policy());
    put(r, OLD_FILE, &json!({"deny_chats": ["Stale"]}));
    migrate_waiting(r).unwrap();
    assert_eq!((get(r, NEW), r.join("config/private/mine.json").exists(), r.join(OLD_FILE).exists()), (moved(), false, false));
    assert_eq!(util::read_json(&backup_dirs(r)[0].join("unused-policy.json"))["deny_chats"][0], "Stale");
    assert!(migrate_waiting(r).unwrap().is_empty());

    // Absolute and outside the data root; relative, but outside config/ (also through `..`).
    let outside = tempfile::tempdir().unwrap();
    for (named, file) in [(s(&json!(outside.path().join("p.json"))), Some(outside.path().join("p.json"))), ("private/p.json".into(), None), ("config/../private/p.json".into(), None)] {
        let dir = root(json!({"wxvault3": {"config_file": named}}));
        let r = dir.path();
        let file = file.unwrap_or_else(|| r.join("private/p.json"));
        fs::create_dir_all(r.join("config")).unwrap();
        util::write_json(&file, &old_policy()).unwrap();
        let lines = migrate_waiting(r).unwrap();
        assert!(lines.iter().any(|l| l.contains("保留原处")), "{lines:?}");
        assert_eq!((util::read_json(&file), denied(r)), (old_policy(), vec!["Casino".to_string()]), "{named}");
        assert!(migrate_waiting(r).unwrap().is_empty(), "{named}");
    }
}

/// A `config_file` that already names the new file: its other keys go, the file stays.
#[test]
fn a_custom_file_that_is_the_new_file_is_kept() {
    for named in [NEW, "config/./wechat_policy.json"] {
        let dir = root(json!({"wxvault3": {"config_file": named}}));
        let r = dir.path();
        put(r, NEW, &old_policy());
        assert!(policy_path(r).is_err());
        migrate_waiting(r).unwrap();
        assert_eq!((get(r, NEW), denied(r)), (moved(), vec!["Casino".to_string()]), "{named}");
        assert_eq!(util::read_json(&backup_dirs(r)[0].join("wechat_policy.json")), old_policy());
        assert!(migrate_waiting(r).unwrap().is_empty());
    }
}

#[test]
fn without_an_old_file_the_defaults_stay_unless_it_was_named() {
    for section in [json!({}), json!({"config_file": OLD_FILE}), json!({"enabled": true}), Value::Null] {
        let dir = root(json!({"enabled": true, "wxvault3": section}));
        let r = dir.path();
        assert!(policy_path(r).is_err());
        migrate_waiting(r).unwrap();
        assert!(!r.join(NEW).exists() && get(r, SOURCES)["wechat"] == json!({"enabled": true}) && denied(r).contains(&"微信团队".to_string()), "{section}");
    }
    // Nothing ever configured: nothing to do, and nobody waits.
    let dir = root(json!({"enabled": true}));
    assert!(migrate_waiting(dir.path()).unwrap().is_empty() && policy_path(dir.path()).is_ok() && backup_dirs(dir.path()).is_empty());
    // The owner's own file is gone (say, on a disk that is not mounted): it may hold a blocklist.
    let dir = root(json!({"wxvault3": {"config_file": "/nonexistent-zeno-test/p.json"}}));
    let r = dir.path();
    let e = migrate_waiting(r).unwrap_err();
    assert!(e.contains("/nonexistent-zeno-test/p.json") && Policy::of_root(r).err().unwrap().contains("/nonexistent-zeno-test/p.json"), "{e}");
    assert!(get(r, SOURCES)["wechat"]["wxvault3"].is_object() && backup_dirs(r).is_empty());
}

#[test]
fn an_unreadable_file_stops_everything_and_never_means_defaults() {
    let dir = root(json!({"enabled": true, "wxvault3": {"enabled": true}}));
    let r = dir.path();
    let sources = util::read(&r.join(SOURCES)).unwrap();
    for bad in ["{\"deny_chats\": [\"Casino\"", "[]", "", "null"] {
        fs::write(r.join(OLD_FILE), bad).unwrap();
        // A new file cut off from its migration does not count either.
        for new in [None, Some(json!({"deny_chats": []}))] {
            let _ = fs::remove_file(r.join(NEW));
            if let Some(v) = &new { put(r, NEW, v); }
            let e = migrate_waiting(r).unwrap_err();
            assert!(e.contains("wxvault3.json") && !e.contains("Casino") && Policy::of_root(r).is_err(), "{bad}: {e}");
            assert!(crate::migrations::settings_migration::run(r).unwrap().warnings.iter().any(|w| w.contains("wxvault3.json")));
            assert_eq!((fs::read(r.join(OLD_FILE)).unwrap(), util::read(&r.join(SOURCES)).unwrap(), get(r, NEW)), (bad.as_bytes().to_vec(), sources.clone(), new.unwrap_or_default()), "{bad}");
        }
    }
    assert!(backup_dirs(r).is_empty());
    #[cfg(unix)]
    {
        // A dangling link is not "no file".
        fs::remove_file(r.join(OLD_FILE)).unwrap();
        let _ = fs::remove_file(r.join(NEW));
        std::os::unix::fs::symlink(r.join("gone.json"), r.join(OLD_FILE)).unwrap();
        assert!(migrate_waiting(r).is_err() && Policy::of_root(r).is_err());
        fs::remove_file(r.join(OLD_FILE)).unwrap();
    }
    // Unreadable sources.json: it might name another policy, unless the new file is all there is.
    fs::write(r.join(SOURCES), "{").unwrap();
    let _ = fs::remove_file(r.join(NEW));
    assert!(policy_path(r).is_err() && migrate_waiting(r).is_err());
    put(r, NEW, &json!({"deny_chats": ["Casino"]}));
    assert_eq!(denied(r), ["Casino"]);
    put(r, OLD_FILE, &old_policy());
    assert!(policy_path(r).is_err());
}

/// Stopped after each write: the old policy is still in effect (and readers wait), or the new one is complete.
#[test]
fn a_run_cut_short_is_repeated_from_the_old_file() {
    let section = json!({"enabled": true, "wxvault3": {"enabled": false}});
    // After the new file, before sources.json: the old file wins, also when it was edited since.
    for half in [moved(), json!({"deny_chats": []})] {
        let dir = root(section.clone());
        let r = dir.path();
        put(r, OLD_FILE, &old_policy());
        put(r, NEW, &half);
        assert!(policy_path(r).is_err());
        migrate_waiting(r).unwrap();
        assert_eq!((get(r, NEW), r.join(OLD_FILE).exists()), (moved(), false));
        assert_eq!(util::read_json(&backup_dirs(r)[0].join("old-policy.json")), old_policy());
        if half != moved() { assert_eq!(util::read_json(&backup_dirs(r)[0].join("wechat_policy.json")), half); }
    }
    // After sources.json, before the old file was deleted: the new file is in effect and stays as it is.
    let dir = root(json!({"enabled": true}));
    let r = dir.path();
    put(r, OLD_FILE, &old_policy());
    put(r, NEW, &json!({"deny_chats": ["Casino", "Later"]}));
    assert_eq!(denied(r), ["Casino", "Later"]);
    let lines = migrate_waiting(r).unwrap();
    assert!(lines[0].contains("不是当前生效的规则文件"), "{lines:?}");
    assert_eq!((denied(r), r.join(OLD_FILE).exists()), (vec!["Casino".to_string(), "Later".into()], false));
    assert_eq!(util::read_json(&backup_dirs(r)[0].join("unused-policy.json")), old_policy());
    // The same, but the new file broke: the old one is kept.
    put(r, OLD_FILE, &old_policy());
    fs::write(r.join(NEW), "{").unwrap();
    assert!(migrate_waiting(r).is_err() && r.join(OLD_FILE).is_file() && Policy::of_root(r).is_err());
    // A root that never had the section (its old file came from the settings page).
    fs::remove_file(r.join(NEW)).unwrap();
    assert!(policy_path(r).is_err());
    migrate_waiting(r).unwrap();
    assert_eq!((get(r, NEW), r.join(OLD_FILE).exists()), (moved(), false));
    // An old sources.json restored from a backup, the old file already deleted: the new rules stay.
    put(r, SOURCES, &json!({"version": 2, "connections": [], "wechat": section}));
    assert!(policy_path(r).is_err());
    migrate_waiting(r).unwrap();
    assert_eq!((get(r, NEW), policy_path(r).is_ok()), (moved(), true));
}

/// A write that fails leaves the old policy in effect.
#[cfg(unix)]
#[test]
fn a_failing_write_keeps_the_old_policy_in_effect() {
    let dir = root(json!({"enabled": true, "wxvault3": {"enabled": false}}));
    let r = dir.path();
    put(r, OLD_FILE, &old_policy());
    put(r, "state/seen_ids.json", &json!({"wechat:vault": ["wx3:1"]}));
    // Nothing can be put where the new file belongs.
    fs::create_dir_all(r.join(NEW).join("x")).unwrap();
    assert!(migrate_waiting(r).is_err() && policy_path(r).is_err());
    assert_eq!((get(r, OLD_FILE), get(r, SOURCES)["wechat"]["wxvault3"].is_object()), (old_policy(), true));
    fs::remove_dir_all(r.join(NEW)).unwrap();
    migrate_waiting(r).unwrap();
    assert_eq!((get(r, NEW), get(r, "state/seen_ids.json")), (moved(), json!({})));
}

#[test]
fn the_stricter_redaction_of_a_much_older_file_wins() {
    for (saved, over, want) in [(Some("standard"), "strict", Some("strict")), (Some("strict"), "none", Some("strict")), (None, "none", None), (None, "strict", Some("strict")), (Some("none"), "loud", Some("none"))] {
        let dir = root(json!({"wxvault3": {"redaction_mode": over}}));
        let r = dir.path();
        put(r, OLD_FILE, &saved.map_or_else(|| json!({"deny_chats": ["Casino"]}), |m| json!({"deny_chats": ["Casino"], "redaction_mode": m})));
        migrate_waiting(r).unwrap();
        assert_eq!((get(r, NEW)["redaction_mode"].as_str(), denied(r)), (want, vec!["Casino".to_string()]), "{saved:?} {over}");
    }
    let dir = root(json!({"wxvault3": {"redaction_mode": "strict"}}));
    migrate_waiting(dir.path()).unwrap();
    assert_eq!(get(dir.path(), NEW), json!({"redaction_mode": "strict"}));
}

#[test]
fn a_running_sync_is_waited_for_and_the_next_one_migrates() {
    let dir = root(json!({"enabled": true, "wxvault3": {"enabled": true}}));
    let r = dir.path();
    put(r, OLD_FILE, &json!({"deny_chats": ["Casino"]}));
    let sync = Lock::wait(&r.join("state/locks/sync.lock"), 0.0).unwrap().unwrap();
    assert!(migrate_waiting(r).unwrap_err().contains("同步") && r.join(OLD_FILE).is_file() && !r.join(NEW).exists());
    drop(sync);
    let queue = |id: &str| put(r, "inbox/wechat/queue/q.json", &json!([{"id": format!("{id}1"), "chat_name": "Casino", "content": "spin"}, {"id": format!("{id}2"), "chat_name": "Team", "content": "plan"}]));
    let sync = || crate::channels::sync::run(r, &crate::channels::sync::Options { only: "wechat".into(), lock_wait: Some(0.0) }).unwrap()["sources"]["wechat"].clone();
    queue("a");
    let res = sync();
    assert_eq!((&res["status"], &res["new_count"], get(r, NEW), r.join(OLD_FILE).exists()), (&json!("ok"), &json!(1), json!({"deny_chats": ["Casino"]}), false), "{res}");
    let rows = util::jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", chrono::Local::now().format("%Y-%m-%d"))));
    assert!(rows.len() == 1 && rows[0]["chat_name"] == "Team");

    // The built-in reader was on: the notice stays on the source until a plugin takes over, and does not make it fail.
    let notice = json!([i18n::t(r, "policy.reader_removed", &[])]);
    assert_eq!(res["warnings"], notice);
    queue("b");
    assert_eq!((sync()["warnings"].clone(), get(r, "state/sync_status.json")["sources"]["wechat"]["status"].clone()), (notice, json!("ok")));
    put(r, SOURCES, &json!({"version": 2, "connections": [], "wechat": {"enabled": false}}));
    assert!(sync().get("warnings").is_none());
    put(r, SOURCES, &json!({"version": 2, "connections": [], "wechat": {"enabled": true}}));
    assert!(sync().get("warnings").is_none(), "once gone it does not come back");
}

/// What was collected before a chat was blocked stays hidden in search and in the message views.
#[test]
fn search_and_message_views_apply_the_moved_policy() {
    let dir = root(json!({"enabled": true, "wxvault3": {"enabled": true}}));
    let r = dir.path();
    put(r, OLD_FILE, &json!({"deny_chats": ["Casino"]}));
    let row = |id: &str, chat: &str| json!({"id": id, "domain": "work", "chat_name": chat, "sender": "A", "direction": "in", "timestamp": util::iso_now(), "content": "rollout plan", "source": "wxvault3"});
    util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", chrono::Local::now().format("%Y-%m-%d"))), &[row("wx3:1", "Team"), row("wx3:2", "Casino")]).unwrap();
    let search = || crate::tools::mcp::handle(&mut crate::data::api_context::Api::new(r), &json!({"id": 1, "method": "tools/call", "params": {"name": "zeno_search_wechat", "arguments": {"domain": "work", "keyword": "rollout"}}})).unwrap().to_string();
    let request = || Request { day: chrono::Local::now().format("%Y-%m-%d").to_string(), days: 1, operation: Operation::All };
    // One store all along, as in a running server: what it cached must not outlive the move.
    let mut store = Store::new(r);
    let mut view = || store.handle(request()).to_string();
    for out in [search(), view()] { assert!(!out.contains("rollout plan"), "not before the move: {out}"); }
    assert!(crate::channels::attachments::collection_blocked(r), "no attachment is fetched either");
    crate::migrations::settings_migration::run(r).unwrap();
    for out in [search(), view()] { assert!(out.contains("wx3:1") && !out.contains("Casino"), "{out}"); }
    assert!(!crate::channels::attachments::collection_blocked(r));
}
