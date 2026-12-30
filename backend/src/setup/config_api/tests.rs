use super::*;
use super::{save::write_plan_with_rollback, validate::build_routing};
use crate::base::{config::Domains, util::{Lock, s}};
use std::path::PathBuf;
const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/config/domains.json");
fn setup() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    util::atomic_write(&dir.path().join("config/domains.json"), FIXTURE).unwrap();
    dir
}
fn keys(v: &Value) -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() }
fn write_j(r: &Path, rel: &str, v: Value) { util::write_json(&r.join(rel), &v).unwrap(); }
fn sv(r: &Path, v: Value) -> (u16, Value) { save(r, &v).unwrap() }

#[test]
fn config_versions_masking_and_backup_preserve_secrets() {
    let dir = setup();
    let r = dir.path();
    let orig = get(r).unwrap();
    let p = json!({"expected_versions":orig["versions"],"connections":[{"kind":"feishu","workspace":"side","enabled":true,"config":{"profile":"work","private_token":"keep-me","custom":{"x":1}}}]});
    let (c, saved) = sv(r, p.clone());
    assert_eq!((c, saved["connections"][0]["config"]["private_token"].as_str()), (200, Some(MASK)), "{saved}");
    assert_eq!(sv(r, p).0, 409);
    let mut list = saved["connections"].clone();
    list[0]["enabled"] = json!(false);
    assert_eq!(sv(r, json!({"expected_versions":saved["versions"],"connections":list})).0, 200);
    let disk = util::read_json(&r.join("config/sources.json"));
    let feishu = &disk["connections"][0]["config"];
    assert_eq!((&disk["connections"][0]["id"], feishu["private_token"].as_str(), feishu["custom"]["x"].as_i64()), (&json!("nova-feishu"), Some("keep-me"), Some(1)));
    assert_eq!(std::fs::read_dir(r.join("state/backups")).unwrap().count(), 1);
}

#[test]
fn mail_accounts_are_validated_as_object_list() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let acct = |id: &str| json!({"id": id, "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-x"});
    let save_mail = |accounts: Value| sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "mail", "workspace": "side", "enabled": true, "config": {"accounts": accounts}}]}));
    let (c, out) = save_mail(json!([acct("a"), acct("a")]));
    assert_eq!((c, out["field"].as_str()), (400, Some("connections[0].config.accounts[1].id")), "{out}");
    assert_eq!(save_mail(json!([acct("Bad Id")])).0, 400);
    assert_eq!(save_mail(json!("nope")).0, 400);
    let (c, out) = save_mail(json!([acct("a"), acct("b")]));
    assert_eq!(c, 200, "{out}");
    assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"][0]["config"]["accounts"].as_array().unwrap().len(), 2);
}

#[test]
fn mail_account_passwords_are_never_persisted() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let mut a = json!({"id": "a", "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-nova-a"});
    a["password"] = json!("hunter2-example");
    a["token"] = json!(MASK);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "mail", "workspace": "side", "enabled": true, "config": {"accounts": [a]}}]}));
    assert_eq!(c, 200, "{out}");
    let raw = std::fs::read_to_string(r.join("config/sources.json")).unwrap();
    assert!(!raw.contains("hunter2-example") && !raw.contains("password") && !raw.contains(MASK), "{raw}");
    assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"][0]["config"]["accounts"][0]["keychain_service"], "zeno-mail-nova-a");
    assert!(!out.to_string().contains("hunter2-example"));
}

#[test]
fn referenced_domains_and_aliases_cannot_be_removed() {
    let dir = setup();
    let r = dir.path();
    util::atomic_write(&r.join("inbox/wechat/buckets.json"), br#"{"buckets":{"Work":{"domain":"side"}}}"#).unwrap();
    let cfg = get(r).unwrap();
    let (mut d1, mut d2) = (cfg["domains"].clone(), cfg["domains"].clone());
    d1.as_array_mut().unwrap().retain(|d| d["id"] != "nova");
    d2[1]["aliases"] = json!([]);
    for d in [d1, d2] {
        let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
        assert_eq!((c, out["code"].as_str()), (409, Some("in_use")));
    }
    assert_eq!(get(r).unwrap()["versions"], cfg["versions"]);
}

#[test]
fn default_confirmation_new_domain_and_wechat_partial_merge() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let mut d = cfg["domains"].clone();
    (d[2]["is_default"], d[0]["is_default"]) = (json!(false), json!(true));
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
    assert_eq!((c, out["code"].as_str()), (409, Some("confirm_required")));
    d.as_array_mut().unwrap().push(json!({"id":"lab","label":"Lab","inbox_dir":"inbox/lab"}));
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"confirm_default_change":true,"wechat":{"enabled":true,"queue_dir":"q"}}));
    assert!(c == 200 && r.join("todos/lab.md").is_file() && r.join("inbox/lab").is_dir() && out["wechat"]["queue_dir"] == "q");
    assert!(!sources::WECHAT_SCHEMA.to_string().contains("redaction_mode"));
    // Settings of the removed built-in reader (an old browser tab) are refused, not stored.
    let (c, out) = sv(r, json!({"expected_versions":out["versions"],"wechat":{"enabled":false,"wxvault3":{"enabled":true}}}));
    assert_eq!((c, out["field"].as_str()), (400, Some("wechat.wxvault3")), "{out}");
    assert_eq!(get(r).unwrap()["wechat"], json!({"enabled": true, "queue_dir": "q"}));
}

#[test]
fn collector_plugin_settings_are_checked_and_merged() {
    let dir = setup();
    let r = dir.path();
    let save = |plugin: Value| sv(r, json!({"expected_versions": get(r).unwrap()["versions"], "wechat": {"plugin": plugin}}));
    let refused = |plugin: Value, field: &str| { let (c, out) = save(plugin); assert_eq!((c, out["field"].as_str()), (400, Some(field)), "{out}"); };
    refused(json!({"enabled": true}), "wechat.plugin.enabled");
    // Stands in for an installed package.
    util::write_json(&r.join("state/plugins/wechat-app/current.json"), &json!({"dir": "abc-1", "command": "run"})).unwrap();
    util::atomic_write(&r.join("state/plugins/wechat-app/abc-1/run"), b"x").unwrap();
    let nine: Value = (0..9).map(|n| (format!("k{n}"), json!("v"))).collect::<serde_json::Map<_, _>>().into();
    for bad in [json!("--a"), json!(["a"]), nine, json!({"Account": "me"}), json!({"a_b": "me"}), json!({"account": 1}), json!({"account": null}), json!({"account": "a\nb"}), json!({"account": "x".repeat(1001)})] {
        refused(json!({"options": bad}), "wechat.plugin.options");
    }
    for (key, bad) in [("lookback_hours_initial", 721), ("lookback_hours_initial", 0), ("max_messages_per_sync", 2001)] { refused(json!({key: bad}), &format!("wechat.plugin.{key}")); }
    refused(json!("x"), "wechat.plugin");
    let (c, out) = save(json!({"enabled": true, "options": {"account": "me", "data-dir": "/a b"}, "max_messages_per_sync": 2000}));
    assert_eq!(c, 200, "{out}");
    // A later save patches single keys, `options` as a whole.
    let (c, out) = save(json!({"max_messages_per_sync": 50, "options": {"data-dir": "/b"}}));
    assert_eq!((c, &out["wechat"]["plugin"]), (200, &json!({"enabled": true, "options": {"data-dir": "/b"}, "max_messages_per_sync": 50})), "{out}");
    let (c, out) = save(json!({"options": null}));
    assert_eq!((c, &out["wechat"]["plugin"]), (200, &json!({"enabled": true, "max_messages_per_sync": 50})), "{out}");
    // The program went missing: other settings can still be saved, switching on cannot.
    std::fs::remove_dir_all(r.join("state/plugins")).unwrap();
    assert_eq!(save(json!({"max_messages_per_sync": 60})).0, 200);
    refused(json!({"enabled": true}), "wechat.plugin.enabled");
    assert_eq!(save(json!({"enabled": false})).0, 200);
}

#[test]
fn deleting_a_workspace_is_refused_while_any_store_references_it() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let mut d = cfg["domains"].clone();
    d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden"}));
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
    assert_eq!(c, 200, "{out}");
    // What an unused workspace accumulates at runtime: the todo template and inbox (from the save), an empty memory
    // skeleton, the per-domain WeChat summary, a temporary view.
    let mem = crate::knowledge::memory::domain_memory_rels("garden")[0].clone();
    util::atomic_write(&r.join(&mem), b"# Garden\n\n## People\n").unwrap();
    util::atomic_write(&r.join("inbox/garden/wechat_today.json"), br#"{"domain":"garden","items":[]}"#).unwrap();
    std::fs::create_dir_all(r.join("state/views/garden/run-1")).unwrap();
    // Only events.json still names it: refused, pointing at the merge.
    write_j(r, "config/events.json", json!({"coding_loop": {"exclude_domains": ["garden"]}}));
    let without = || { let mut d = out["domains"].clone(); d.as_array_mut().unwrap().pop(); d };
    let scans = crate::setup::domain_merge::reference_scans();
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": without()}));
    assert_eq!((c, &res["code"]), (409, &json!("in_use")), "{res}");
    assert!(s(&res["error"]).contains("events.json") && s(&res["error"]).contains("合并到默认空间"), "{res}");
    assert_eq!(crate::setup::domain_merge::reference_scans(), scans + 1);
    assert!(crate::data::todos::Todos::new(r).registry().unwrap().resolve("garden").is_some());
    // A save that removes nothing never runs the reference scan.
    let mut relabel = out["domains"].clone();
    relabel[3]["label"] = json!("Garden 2");
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": relabel}));
    assert_eq!(c, 200, "{res}");
    assert_eq!(crate::setup::domain_merge::reference_scans(), scans + 1);
    // Unreferenced: deleted (its files stay on disk).
    write_j(r, "config/events.json", json!({"coding_loop": {"exclude_domains": []}}));
    let mut d = res["domains"].clone();
    d.as_array_mut().unwrap().pop();
    let (c, res) = sv(r, json!({"expected_versions": res["versions"], "domains": d}));
    assert_eq!(c, 200, "{res}");
    assert!(crate::data::todos::Todos::new(r).registry().unwrap().resolve("garden").is_none() && r.join("todos/garden.md").is_file());
}

#[test]
fn a_workspace_and_its_connections_can_be_deleted_in_one_save() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let mut d = cfg["domains"].clone();
    d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden"}));
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d, "connections": [gh(Some("garden-github"), Some("garden"))]}));
    assert_eq!(c, 200, "{out}");
    // It synced once: snapshots in its inbox and sync state keyed by its source key.
    util::atomic_write(&r.join("inbox/garden/github/github_api.json"), br#"{"repos":[]}"#).unwrap();
    write_j(r, "state/sync_status.json", json!({"sources": {"garden_github": {"status": "ok", "new_count": 0}}, "cursors": {}, "daily_increments": {}}));
    let mut d = out["domains"].clone();
    d.as_array_mut().unwrap().pop();
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": d, "connections": []}));
    assert_eq!(c, 200, "{res}");
    assert!(!r.join("inbox/garden/github").exists() && util::read_json(&r.join("state/sync_status.json"))["sources"] == json!({}));
    // Dropping the default space while another existing one becomes the default is checked the same way.
    let mut d = res["domains"].clone();
    let list = d.as_array_mut().unwrap();
    list[0]["is_default"] = json!(true);
    list.pop();
    let (c, res) = sv(r, json!({"expected_versions": res["versions"], "domains": d, "confirm_default_change": true}));
    assert_eq!(c, 200, "{res}");
    assert_eq!(crate::data::todos::Todos::new(r).registry().unwrap().default_domain().id, "company");
}

fn repo_paths(v: &Value) -> Vec<(String, String)> { v["repos"].as_array().unwrap().iter().map(|e| (s(&e["workspace"]), s(&e["path"]))).collect() }

#[test]
fn repos_round_trip_keeping_server_owned_keys() {
    let dir = setup();
    let r = dir.path();
    let real = r.join("code/svc");
    std::fs::create_dir_all(real.join(".git")).unwrap();
    let real = real.to_string_lossy().into_owned();
    // A zero-config root: an empty list creates no file.
    let cfg = get(r).unwrap();
    assert_eq!((&cfg["repos"], &cfg["versions"]["repos"]), (&json!([]), &json!("")));
    assert_eq!(sv(r, json!({"expected_versions": cfg["versions"], "repos": []})).0, 200);
    assert!(!r.join("config/repos.json").exists());
    let verify = json!({"min_tier": "t1", "gates": [{"name": "unit", "cmd": ["make", "test"]}]});
    write_j(r, "config/repos.json", json!({"version": 1, "note": "mine", "repos": [
        {"workspace": "side", "path": real, "keywords": ["api"], "verify": verify, "owner_note": "keep"},
        {"path": "~/no/such/dir", "name": "gone", "cnb_repo": "org/x", "edit_mode": "direct"},
    ]}));
    let before = std::fs::read(r.join("config/repos.json")).unwrap();
    let cfg = get(r).unwrap();
    assert_eq!(cfg["repos"][0], json!({"workspace": "nova", "name": "svc", "path": real, "stored_path": real, "keywords": ["api"], "about": "", "cnb_repo": null, "edit_mode": null, "has_verify": true, "exists": true, "is_git": true}));
    assert_eq!(cfg["repos"][1], json!({"workspace": cfg["repos"][1]["workspace"], "name": "gone", "path": "~/no/such/dir", "stored_path": "~/no/such/dir", "keywords": [], "about": "", "cnb_repo": "org/x", "edit_mode": "direct", "has_verify": false, "exists": false, "is_git": false}));
    // The unchanged list writes nothing (read-only facts in it are ignored).
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": cfg["repos"]}));
    assert_eq!((c, &out["repos"], &out["versions"]), (200, &cfg["repos"], &cfg["versions"]), "{out}");
    assert_eq!(std::fs::read(r.join("config/repos.json")).unwrap(), before);
    // Moving the entry to another workspace and path keeps `verify` and unknown keys; a new entry has none.
    let mut list = cfg["repos"].clone();
    list[0]["workspace"] = json!("company");
    list[0]["path"] = json!("/opt/moved");
    list.as_array_mut().unwrap().push(json!({"workspace": "side", "name": "", "path": "/opt/new", "keywords": [" a ", ""], "cnb_repo": "", "edit_mode": null}));
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": list}));
    assert_eq!(c, 200, "{out}");
    let disk = util::read_json(&r.join("config/repos.json"));
    assert_eq!(disk["note"], "mine");
    assert_eq!(disk["repos"][0], json!({"workspace": "company", "name": "svc", "path": "/opt/moved", "keywords": ["api"], "verify": verify, "owner_note": "keep"}));
    assert_eq!(disk["repos"][2], json!({"workspace": "nova", "path": "/opt/new", "keywords": ["a"]}));
    assert!(std::fs::read_dir(r.join("state/backups")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("repos-")));
    // The old version conflicts.
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": []}));
    assert_eq!((c, &out["code"]), (409, &json!("conflict")), "{out}");
    let (c, out) = sv(r, json!({"expected_versions": {}, "repos": []}));
    assert_eq!((c, &out["field"]), (400, &json!("expected_versions.repos")));
}

#[test]
fn repos_saves_are_validated_by_field() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let bad = |list: Value| { let (c, v) = sv(r, json!({"expected_versions": cfg["versions"], "repos": list})); assert_eq!(c, 400, "{v}"); s(&v["field"]) };
    assert_eq!(bad(json!({})), "repos");
    assert_eq!(bad(json!([{"workspace": "company", "path": " "}])), "repos[0].path");
    assert_eq!(bad(json!([{"workspace": "company", "path": "rel/dir"}])), "repos[0].path");
    assert_eq!(bad(json!([{"workspace": "company", "path": "/a"}, {"workspace": "nope", "path": "/b"}])), "repos[1].workspace");
    assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "edit_mode": "yolo"}])), "repos[0].edit_mode");
    assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "keywords": [1]}])), "repos[0].keywords");
    assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "stored_path": "/zzz"}])), "repos[0].stored_path");
    assert_eq!(bad(json!([{"workspace": "company", "path": "/a", "verify": null}])), "repos[0].verify");
    assert_eq!(bad(json!([{"workspace": "company", "path": "/a"}, {"workspace": "company", "path": "/a"}])), "repos[1].path");
    assert!(!r.join("config/repos.json").exists());
    // Workspaces may share a directory.
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": [{"workspace": "company", "path": "/a"}, {"workspace": "nova", "path": "/a"}]}));
    assert_eq!(c, 200, "{out}");
}

#[test]
fn an_unreadable_repo_list_is_never_overwritten() {
    let dir = setup();
    let r = dir.path();
    for (rel, raw) in [("config/repos.json", "{oops"), ("config/repos.json", r#"{"repos":[{"workspace":"nope","path":"/a"}]}"#), ("config/projects.yaml", "work:\n  - path: /a\n")] {
        let _ = std::fs::remove_file(r.join("config/repos.json"));
        util::atomic_write(&r.join(rel), raw.as_bytes()).unwrap();
        let cfg = get(r).unwrap();
        assert!(cfg["repos_error"].is_string() && cfg["repos"] == json!([]), "{cfg}");
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "repos": []}));
        assert_eq!((c, &out["field"]), (400, &json!("repos")), "{out}");
        // Whether a workspace still has repositories cannot be told: it is not deleted.
        let mut d = cfg["domains"].clone();
        d.as_array_mut().unwrap().retain(|x| x["id"] != "nova");
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
        assert_eq!(c, 400, "{out}");
        assert_eq!(std::fs::read_to_string(r.join(rel)).unwrap(), raw);
    }
}

#[test]
fn a_workspace_can_be_deleted_with_its_repositories_in_one_save() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let full = { let mut d = cfg["domains"].clone(); d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden", "aliases": ["yard"]})); d };
    let repo = |ws: &str| json!([{"workspace": ws, "name": "site", "path": "/opt/site"}]);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": full, "repos": repo("yard")}));
    assert_eq!((c, repo_paths(&out)), (200, vec![("garden".into(), "/opt/site".into())]), "{out}");
    // The registry entry counts whether the list is submitted unchanged or not at all.
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": cfg["domains"]}));
    assert!((c, &res["code"]) == (409, &json!("in_use")) && s(&res["error"]).contains("repos.json"), "{res}");
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": cfg["domains"], "repos": out["repos"]}));
    assert_eq!((c, &res["code"], &res["field"]), (409, &json!("in_use"), &json!("repos[0].workspace")), "{res}");
    // Moved in the same save: deleted.
    let mut list = out["repos"].clone();
    list[0]["workspace"] = json!("company");
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": cfg["domains"], "repos": list}));
    assert_eq!((c, repo_paths(&res)), (200, vec![("company".into(), "/opt/site".into())]), "{res}");
    assert!(crate::data::todos::Todos::new(r).registry().unwrap().resolve("garden").is_none());
    // Removed in the same save: deleted too. An alias repos.json is written with cannot be dropped meanwhile.
    crate::base::testkit::write_repos(r, json!([{"workspace": "yard", "path": "/opt/site"}]));
    write_j(r, "config/domains.json", json!({"domains": full}));
    let v = versions(r).unwrap();
    let mut d = full.clone();
    d.as_array_mut().unwrap().last_mut().unwrap()["aliases"] = json!([]);
    let (c, res) = sv(r, json!({"expected_versions": v, "domains": d}));
    assert!(c == 409 && s(&res["error"]).contains("repos.json"), "{res}");
    let (c, res) = sv(r, json!({"expected_versions": v, "domains": cfg["domains"], "repos": []}));
    assert_eq!((c, &res["repos"]), (200, &json!([])), "{res}");
}

#[test]
fn feishu_streams_are_validated_and_move_with_their_connection() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let conn = |ws: &str, streams: Value| json!([{"id": "chat-feed", "kind": "feishu", "workspace": ws, "enabled": true, "config": {"profile": "p", "streams": streams}}]);
    let bad = |st: Value| { let (c, v) = sv(r, json!({"expected_versions": cfg["versions"], "connections": conn("side", st)})); assert_eq!(c, 400, "{v}"); s(&v["field"]) };
    assert_eq!(bad(json!(["x"])), "connections[0].config.streams");
    assert_eq!(bad(json!([{"event_key": "Bad Key"}])), "connections[0].config.streams[0].event_key");
    assert_eq!(bad(json!([{"event_key": "im.a"}, {"event_key": "im.a"}])), "connections[0].config.streams[1].event_key");
    assert_eq!(bad(json!([{"event_key": "im.a", "as": "root"}])), "connections[0].config.streams[0].as");
    let streams = json!([{"event_key": "im.message.receive_v1", "as": "bot", "enabled": true, "note": "n"}]);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": conn("side", streams.clone())}));
    assert_eq!(c, 200, "{out}");
    let mut list = out["connections"].clone();
    list[0]["workspace"] = json!("company");
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!(c, 200, "{out}");
    // feishu-events reloads by itself: no restart notice.
    assert!(!out["notices"].to_string().contains("feishu-events"), "{out}");
    assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"][0]["config"]["streams"], streams);
    let reg = crate::data::todos::Todos::new(r).registry().unwrap();
    assert_eq!(crate::base::events::feishu_stream_rows(r, &reg)[0]["domain"], "company");
}

#[test]
fn a_failed_read_mid_plan_rolls_back_files_already_written() {
    let dir = setup();
    let r = dir.path();
    let (first, blocked) = (r.join("config/first.json"), r.join("config/blocked.json"));
    util::atomic_write(&first, b"old").unwrap();
    std::fs::create_dir_all(&blocked).unwrap();
    let plan = vec![("first", first.clone(), b"new".to_vec()), ("blocked", blocked, b"x".to_vec())];
    let err = write_plan_with_rollback(r, plan).expect_err("a directory cannot be read as a file");
    assert_eq!(err.code, "write_failed");
    assert_eq!(std::fs::read(&first).unwrap(), b"old", "the file written before the failure is restored");
}

#[test]
fn errors_after_the_config_is_written_are_notices_not_failures() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    // The new workspace's inbox path is taken by a file: its folder cannot be created once domains.json is written.
    util::atomic_write(&r.join("inbox/garden"), b"not a folder").unwrap();
    let mut d = cfg["domains"].clone();
    d.as_array_mut().unwrap().push(json!({"id": "garden", "label": "Garden"}));
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d}));
    assert_eq!(c, 200, "the save is committed: {out}");
    assert!(out["notices"].to_string().contains("inbox/garden"), "{out}");
    assert!(crate::data::todos::Todos::new(r).registry().unwrap().resolve("garden").is_some() && r.join("todos/garden.md").is_file());
    // The returned versions are current: once the path is fixed, the next save is not a conflict.
    std::fs::remove_file(r.join("inbox/garden")).unwrap();
    let mut d = out["domains"].clone();
    d[3]["label"] = json!("Garden 2");
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "domains": d}));
    assert_eq!(c, 200, "{out}");
}

#[test]
fn builtin_registry_is_editable_and_only_a_change_creates_domains_json() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    // An empty data root edits the built-in `personal` pool; a stray example file in the root is ignored (examples are code).
    util::atomic_write(&r.join("config/domains.example.json"), FIXTURE).unwrap();
    let cfg = get(r).unwrap();
    assert_eq!((cfg["domains_source"].as_str(), cfg["sources_source"].as_str()), (Some("builtin"), Some("missing")));
    assert_eq!((cfg["domains"].as_array().unwrap().len(), &cfg["domains"][0]["id"], &cfg["connections"]), (1, &json!("personal"), &json!([])));
    assert!(!cfg["versions"]["domains"].as_str().unwrap().is_empty() && crate::data::todos::Todos::new(r).registry().is_ok());
    // A sources-only save keeps the root on the built-in registry but seeds the default domain's files.
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"connections":[{"kind":"cnb","enabled":false,"config":{}}]}));
    assert_eq!(c, 200, "{out}");
    assert!(!r.join("config/domains.json").exists() && r.join("config/sources.json").is_file());
    assert!(r.join("todos/personal.md").is_file() && r.join("inbox/personal").is_dir());
    let cfg = get(r).unwrap();
    assert_eq!((cfg["domains_source"].as_str(), cfg["sources_source"].as_str()), (Some("builtin"), Some("file")));
    // Adding a second domain writes domains.json with both, personal still the default.
    let mut d = cfg["domains"].clone();
    d.as_array_mut().unwrap().push(json!({"id":"work","label":"Work"}));
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
    assert_eq!(c, 200, "{out}");
    assert!(r.join("config/domains.json").is_file() && get(r).unwrap()["domains_source"] == "file");
    let reg = crate::data::todos::Todos::new(r).registry().unwrap();
    assert_eq!((reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), reg.default_domain().id.as_str()), (vec!["personal", "work"], "personal"));
    assert!(r.join("todos/work.md").is_file() && r.join("inbox/work").is_dir());
}

#[test]
fn domain_errors_from_the_shared_validator_name_the_field() {
    let dir = setup();
    let cfg = get(dir.path()).unwrap();
    for (k, v, f) in [("color", json!("blue"), "domains[1].color"), ("id", json!("Bad"), "domains[1].id"), ("aliases", json!(["公司"]), "domains[1]"), ("label", json!(""), "domains[1].label")] {
        let mut d = cfg["domains"].clone();
        d[1][k] = v;
        let (c, out) = sv(dir.path(), json!({"expected_versions":cfg["versions"],"domains":d}));
        assert_eq!((c, out["field"].as_str()), (400, Some(f)), "{out}");
    }
}

#[test]
fn combined_routing_and_policy_save_validates_first_and_checks_each_version() {
    let dir = setup();
    let r = dir.path();
    write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket":"私聊","ignore_chats":["legacy"],"buckets":{"Nova":{"domain":"side","chat_keywords":["nova"]},"私聊":{"domain":"personal"}}}));
    write_j(r, "config/wechat_policy.json", json!({"deny_chats":["noise"],"key_file":"/private/key.json","redaction_mode":"standard"}));
    let cfg = get(r).unwrap();
    assert_eq!(keys(&cfg["versions"]), ["domains", "sources", "buckets", "policy", "repos"]);
    assert!(cfg.get("buckets").is_none() && routing_names(&cfg) == ["Nova", "私聊"]);
    assert!(cfg["policy"]["deny_chats"] == json!(["noise"]) && keys(&cfg["policy"]).len() == 7 && !cfg["policy"].to_string().contains("/private/key.json"));
    let b = json!([{"bucket":"Nova","workspace":"nova","chat_keywords":["nova"]},{"workspace":"公司","chat_keywords":["globex"]},{"bucket":"私聊","workspace":"personal","is_default":true}]);
    let p = json!({"deny_chats":["noise","more"],"redaction_mode":"strict"});
    let body = |v: &Value, b: &Value, p: &Value| json!({"expected_versions":v,"wechat_routing":b,"policy":p});
    for (sec, file) in [("buckets", "buckets.json"), ("policy", "wechat_policy.json")] {
        let (mut stale, mut miss) = (cfg["versions"].clone(), cfg["versions"].clone());
        stale[sec] = json!("stale");
        miss.as_object_mut().unwrap().remove(sec);
        let (c, out) = sv(r, body(&stale, &b, &p));
        assert!(c == 409 && out["code"] == "conflict" && out["error"].as_str().unwrap().contains(file), "{out}");
        let (c, out) = sv(r, body(&miss, &b, &p));
        assert_eq!((c, out["field"].clone()), (400, json!(format!("expected_versions.{sec}"))));
    }
    let mut bad_b = b.clone();
    bad_b[0]["chat_keywords"] = json!(["re:("]);
    for (bk, pk, f) in [(&bad_b, &p, "wechat_routing[0].chat_keywords"), (&b, &json!({"deny_chats":"x"}), "policy.deny_chats"), (&b, &json!({"key_file":"/elsewhere"}), "policy.key_file"), (&b, &json!({"redaction_mode":"loud"}), "policy.redaction_mode")] {
        let (c, out) = sv(r, body(&cfg["versions"], bk, pk));
        assert_eq!((c, out["field"].as_str()), (400, Some(f)), "{out}");
    }
    assert_eq!(get(r).unwrap()["versions"], cfg["versions"]);
    let (c, out) = sv(r, body(&cfg["versions"], &b, &p));
    assert!(c == 200 && out.get("buckets").is_none() && routing_names(&out) == ["公司（Globex）", "Nova", "私聊"] && routing_default(&out) == "私聊", "{out}");
    assert!(out["policy"]["deny_chats"] == json!(["noise", "more"]) && out["policy"]["redaction_mode"] == "strict" && out["versions"] == get(r).unwrap()["versions"]);
    assert!(util::read_json(&r.join("config/wechat_policy.json"))["key_file"] == "/private/key.json" && util::read_json(&rules::path(r))["ignore_chats"] == json!(["legacy"]));
    // Nothing is saved over rules that still wait in their former place.
    write_j(r, "config/sources.json", json!({"version": 2, "connections": [], "wechat": {"wxvault3": {"config_file": "gone.json"}}}));
    let cfg = get(r).unwrap();
    assert!(cfg["policy"] == json!({}) && cfg["policy_error"].as_str().unwrap().contains("wechat_policy.json"), "{cfg}");
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"policy":{"ignore_filehelper":true}}));
    assert_eq!((c, out["field"].as_str()), (400, Some("policy")), "{out}");
}

#[test]
fn deleting_a_domain_succeeds_when_its_buckets_move_in_the_same_request() {
    let dir = setup();
    let r = dir.path();
    write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket":"私聊","buckets":{"私聊":{"domain":"personal"},"Nova":{"domain":"nova","chat_keywords":["nova"]}}}));
    let cfg = get(r).unwrap();
    let mut d = cfg["domains"].clone();
    d.as_array_mut().unwrap().retain(|x| x["id"] != "nova");
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
    assert_eq!((c, out["code"].as_str()), (409, Some("in_use")));
    let mut b = cfg["wechat_routing"].clone();
    assert_eq!(s(&b[1]["bucket"]), "Nova");
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"wechat_routing":b}));
    assert_eq!((c, out["field"].as_str()), (400, Some("wechat_routing[1].workspace")), "{out}");
    b[1]["workspace"] = json!("company");
    assert_eq!(sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"wechat_routing":b})).0, 200);
    assert_eq!(keys(&util::read_json(&rules::path(r))["buckets"]), ["Nova", "私聊"]);
    assert!(Domains::parse(&util::read_json(&r.join("config/domains.json"))).unwrap().resolve("nova").is_none());
}

#[test]
fn domain_changes_resort_buckets_and_rederive_the_default_bucket() {
    let dir = setup();
    let r = dir.path();
    write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket":"私聊","buckets":{"私聊":{"domain":"personal"},"Work":{"domain":"company"}}}));
    let cfg = get(r).unwrap();
    let mut d = cfg["domains"].clone();
    (d[2]["is_default"], d[0]["is_default"]) = (json!(false), json!(true));
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
    assert!(c == 409 && out["error"].as_str().unwrap().contains("接收未命中会话的微信分流规则将从「私聊」改为「Work」"), "{out}");
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d,"confirm_default_change":true}));
    // The stored file was not in domain order: the domain save sorts it and says so.
    assert!(c == 200 && out["notices"].to_string().contains("「Work」") && out["notices"].to_string().contains("重新排列"), "{out}");
    let disk = util::read_json(&rules::path(r));
    assert!(disk["default_bucket"] == "Work" && keys(&disk["buckets"]) == ["Work", "私聊"]);
    let mut d = out["domains"].clone();
    (d[0]["is_default"], d[1]["is_default"]) = (json!(false), json!(true));
    let (c, out) = sv(r, json!({"expected_versions":out["versions"],"domains":d,"confirm_default_change":true}));
    assert!(c == 200 && routing_default(&out) == "副业（Nova）" && routing_names(&out) == ["Work", "副业（Nova）", "私聊"]);
}

#[test]
fn default_change_warns_that_the_new_pool_memory_file_joins_global_memory() {
    let dir = setup();
    let r = dir.path();
    util::atomic_write(&r.join("memory/domains/company.md"), "## 偏好\n- 周会在周一\n".as_bytes()).unwrap();
    let cfg = get(r).unwrap();
    let mut d = cfg["domains"].clone();
    (d[2]["is_default"], d[0]["is_default"]) = (json!(false), json!(true));
    let (c, out) = sv(r, json!({"expected_versions":cfg["versions"],"domains":d}));
    assert!(c == 409 && out["error"].as_str().unwrap().contains("memory/domains/company.md") && out["error"].as_str().unwrap().contains("下次启动时自动并入"), "{out}");
}

/// Bucket names of a GET / POST response's `wechat_routing`, in order, and the one marked `is_default`.
fn routing_names(v: &Value) -> Vec<String> { v["wechat_routing"].as_array().unwrap().iter().map(|e| s(&e["bucket"])).collect() }
fn routing_default(v: &Value) -> String {
    v["wechat_routing"].as_array().unwrap().iter().find(|e| e["is_default"] == true).map(|e| s(&e["bucket"])).unwrap_or_default()
}

fn conn_ids(v: &Value) -> Vec<(String, String, bool)> {
    v["connections"].as_array().unwrap().iter().map(|c| (s(&c["id"]), s(&c["workspace"]), c["primary"] == true)).collect()
}
fn gh(id: Option<&str>, ws: Option<&str>) -> Value {
    let mut c = json!({"kind": "github", "enabled": true, "config": {"repos": ["acme/core"]}});
    if let Some(id) = id { c["id"] = json!(id); }
    if let Some(ws) = ws { c["workspace"] = json!(ws); }
    c
}

#[test]
fn get_reports_connections_and_routing() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    assert_eq!((&cfg["connections"], &cfg["wechat_routing"], cfg.get("sources")), (&json!([]), &json!([]), None));
    assert_eq!(cfg["multi_instance_kinds"], json!(["github", "gitlab", "cnb", "dingtalk", "slack"]));
    write_j(r, "config/sources.json", json!({"version": 2, "connections": [{"id": "nova-feishu", "kind": "feishu", "workspace": "side", "enabled": true, "config": {"profile": "p", "private_token": "keep"}}]}));
    write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "buckets": {"Nova": {"domain": "副业", "chat_keywords": ["nova"]}, "私聊": {"domain": "personal"}, "Globex": {"domain": "company", "scoped_rules": [{"chat_keywords": ["a"], "content_keywords": ["b"]}]}}}));
    let cfg = get(r).unwrap();
    assert_eq!(cfg["connections"], json!([{"id": "nova-feishu", "kind": "feishu", "label": "飞书", "enabled": true, "workspace": "nova", "primary": true,
        "config": {"profile": "p", "private_token": MASK}, "source_key": "side_feishu", "out_rel": "inbox/side/feishu"}]));
    // File order is kept (not registry order); aliases resolve to the canonical workspace.
    let routing = cfg["wechat_routing"].as_array().unwrap();
    assert_eq!(routing.iter().map(|e| (s(&e["bucket"]), s(&e["workspace"]), e["is_default"] == true)).collect::<Vec<_>>(),
        [("Nova".into(), "nova".into(), false), ("私聊".into(), "personal".into(), true), ("Globex".into(), "company".into(), false)]);
    assert_eq!((&routing[0]["scoped_rules"], &routing[2]["scoped_rules"][0]["content_keywords"]), (&json!([]), &json!(["b"])));
}

#[test]
fn connections_save_keeps_other_keys_and_secrets_by_id() {
    let dir = setup();
    let r = dir.path();
    write_j(r, "config/sources.json", json!({"_comment": "keep", "version": 2, "connections": [{"id": "nova-github", "kind": "github", "label": "GitHub", "enabled": true,
        "workspace": "side", "primary": true, "config": {"repos": ["a/b"], "private_token": "keep-me"}}], "wechat": {"enabled": true}}));
    let cfg = get(r).unwrap();
    let mut list = cfg["connections"].clone();
    list.as_array_mut().unwrap().extend([gh(None, Some("副业")), gh(None, None), json!({"kind": "cnb", "enabled": false, "config": {"private_token": MASK}})]);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": list}));
    assert_eq!(c, 200, "{out}");
    // Ids are generated per (workspace, kind); the second github of `nova` is an extra; omitted workspace = default.
    assert_eq!(conn_ids(&out), [("nova-github".into(), "nova".into(), true), ("nova-github-2".into(), "nova".into(), false),
        ("personal-github".into(), "personal".into(), true), ("personal-cnb".into(), "personal".into(), true)]);
    assert_eq!((&out["connections"][1]["source_key"], &out["connections"][1]["out_rel"]),
        (&json!("side_github_nova-github-2"), &json!("inbox/side/github/nova-github-2")));
    let disk = util::read_json(&r.join("config/sources.json"));
    assert_eq!(keys(&disk), ["version", "_comment", "connections", "wechat"]);
    assert_eq!((&disk["connections"][0]["config"]["private_token"], &disk["wechat"]), (&json!("keep-me"), &json!({"enabled": true})));
    assert!(disk["connections"][3]["config"].get("private_token").is_none() && !std::fs::read_to_string(r.join("config/sources.json")).unwrap().contains(MASK));
    // Same list again (as the console echoes it) writes nothing.
    let before = std::fs::read(r.join("config/sources.json")).unwrap();
    let (c, again) = sv(r, json!({"expected_versions": out["versions"], "connections": out["connections"]}));
    assert_eq!((c, std::fs::read(r.join("config/sources.json")).unwrap() == before, &again["versions"]), (200, true, &out["versions"]));
    assert_eq!(std::fs::read_dir(r.join("state/backups")).unwrap().count(), 1);
}

#[test]
fn connections_save_validates_ids_workspaces_and_multi_instance_limits() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let bad = |list: Value| { let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": list})); assert_eq!(c, 400, "{out}"); (s(&out["field"]), s(&out["error"])) };
    assert_eq!(bad(json!([gh(None, Some("nope"))])).0, "connections[0].workspace");
    assert_eq!(bad(json!([gh(Some("Bad_Id"), None)])).0, "connections[0].id");
    assert_eq!(bad(json!([gh(Some("x"), None), gh(Some("x"), Some("company"))])).0, "connections[1].id");
    assert_eq!(bad(json!([{"kind": "feishu", "config": {}}, {"kind": "feishu", "config": {}}])).0, "connections[1]");
    let (f, e) = bad(json!([{"kind": "mail", "config": {}}, {"kind": "mail", "config": {}}]));
    assert!(f == "connections[1]" && e.contains("accounts"), "{e}");
    assert_eq!(bad(json!([{"kind": "wecom", "primary": false, "config": {}}])).0, "connections[0]");
    let mut two = gh(None, None); two["primary"] = json!(true);
    assert_eq!(bad(json!([two.clone(), two])).0, "connections[1].primary");
    assert_eq!(bad(json!([{"kind": "gitlab", "enabled": true, "config": {}}])).0, "connections[0].config.base_url");
    assert_eq!(bad(json!([{"kind": "carrier-pigeon", "config": {}}])).0, "connections[0].kind");
    // Mail passwords are stripped; mail accounts are validated as today.
    let acct = json!({"id": "a", "host": "imap.example.com", "username": "you@example.com", "keychain_service": "zeno-mail-x", "password": "hunter2-example"});
    assert_eq!(bad(json!([{"kind": "mail", "enabled": true, "config": {"accounts": [acct, acct]}}])).0, "connections[0].config.accounts[1].id");
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "mail", "enabled": true, "config": {"accounts": [acct]}}]}));
    assert_eq!(c, 200, "{out}");
    assert!(!std::fs::read_to_string(r.join("config/sources.json")).unwrap().contains("hunter2"));
    // The removed `sources` map and `buckets` document are refused, never ignored.
    let before = (std::fs::read(r.join("config/sources.json")).unwrap(), util::read(&rules::path(r)).unwrap());
    for (extra, field) in [(json!({"sources": {}}), "sources"), (json!({"connections": [], "sources": {}}), "sources"),
                           (json!({"buckets": {"buckets": {}}}), "buckets"), (json!({"wechat_routing": [], "buckets": {}}), "buckets")] {
        let mut p = extra.clone();
        p["expected_versions"] = out["versions"].clone();
        let (c, res) = sv(r, p);
        assert_eq!((c, res["code"].as_str(), res["field"].as_str()), (400, Some("invalid"), Some(field)), "{res}");
    }
    assert_eq!((std::fs::read(r.join("config/sources.json")).unwrap(), util::read(&rules::path(r)).unwrap()), before);
    // A kind change on an existing id is refused.
    let mut list = out["connections"].clone();
    list[0]["kind"] = json!("cnb");
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!((c, res["field"].as_str()), (400, Some("connections[0].kind")), "{res}");
}

#[test]
fn empty_lists_on_a_zero_config_root_create_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [], "wechat_routing": []}));
    assert_eq!(c, 200, "{out}");
    assert!(!r.join("config/sources.json").exists() && !rules::path(r).exists());
    assert_eq!((&out["versions"], &out["connections"]), (&cfg["versions"], &json!([])));
}

#[test]
fn primary_of_a_connection_that_stays_is_never_reassigned() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
    let mut list = out["connections"].clone();
    (list[0]["primary"], list[1]["primary"]) = (json!(false), json!(true));
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!((c, res["field"].as_str()), (400, Some("connections[0].primary")), "{res}");
    // Omitting `primary` keeps the stored value.
    let mut list = out["connections"].clone();
    list.as_array_mut().unwrap().iter_mut().for_each(|c| { c.as_object_mut().unwrap().remove("primary"); });
    list.as_array_mut().unwrap().reverse();
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!(c, 200, "{res}");
    assert_eq!(conn_ids(&res), [("oss".into(), "company".into(), false), ("main".into(), "company".into(), true)]);
}

#[test]
fn archiving_snapshots_waits_for_a_running_sync() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
    util::atomic_write(&r.join("inbox/company/github/oss/prs.json"), b"oss").unwrap();
    let sources_before = std::fs::read(r.join("config/sources.json")).unwrap();
    let delete_oss = json!({"expected_versions": out["versions"], "connections": [out["connections"][0].clone()]});
    // A sync holds sync.lock: the save would move its snapshot directory away under it, so it is refused (retryable).
    let sync = Lock::wait(&r.join("state/locks/sync.lock"), 0.0).unwrap().unwrap();
    let (c, res) = sv(r, delete_oss.clone());
    assert_eq!((c, &res["code"]), (409, &json!("in_use")), "{res}");
    assert!(s(&res["error"]).contains("数据源同步正在进行"), "{res}");
    assert!(r.join("inbox/company/github/oss/prs.json").is_file() && std::fs::read(r.join("config/sources.json")).unwrap() == sources_before);
    // A save that archives nothing does not wait for the sync.
    let mut relabel = out["connections"].clone();
    relabel[0]["label"] = json!("Main GitHub");
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "connections": relabel}));
    assert_eq!(c, 200, "{res}");
    drop(sync);
    let mut retry = delete_oss;
    retry["expected_versions"] = res["versions"].clone();
    retry["connections"] = json!([res["connections"][0].clone()]);
    let (c, res) = sv(r, retry);
    assert_eq!(c, 200, "{res}");
    assert!(!r.join("inbox/company/github/oss").exists());
}

#[test]
fn deleting_a_connection_prunes_its_sync_state() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
    // `oss` never synced successfully (no snapshot directory), but left sync state behind.
    let entry = json!({"company_github": {"status": "ok"}, "company_github_oss": {"status": "error"}, "wechat": {"status": "ok"}});
    write_j(r, "state/sync_status.json", json!({"day": "2026-12-21", "sources": entry, "cursors": {"company_github_oss": "2026-12-20T00:00:00", "wechat_plugin": "x"}, "daily_increments": {"company_github_oss": 3, "wechat_buckets": {}}}));
    let delete_oss = json!({"expected_versions": out["versions"], "connections": [out["connections"][0].clone()]});
    // Pruning rewrites a file the sync writes: it waits for sync.lock too.
    let sync = Lock::wait(&r.join("state/locks/sync.lock"), 0.0).unwrap().unwrap();
    assert_eq!(sv(r, delete_oss.clone()).0, 409);
    drop(sync);
    let (c, res) = sv(r, delete_oss);
    assert_eq!(c, 200, "{res}");
    let st = util::read_json(&r.join("state/sync_status.json"));
    assert_eq!(st["sources"], json!({"company_github": {"status": "ok"}, "wechat": {"status": "ok"}}), "{st}");
    assert_eq!((&st["cursors"], &st["daily_increments"]), (&json!({"wechat_plugin": "x"}), &json!({"wechat_buckets": {}})), "{st}");
    assert_eq!(st["day"], "2026-12-21");
}

#[test]
fn moving_or_deleting_a_connection_archives_its_snapshots_but_not_extras() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
    assert_eq!(conn_ids(&out), [("main".into(), "company".into(), true), ("oss".into(), "company".into(), false)]);
    for (rel, body) in [("inbox/company/github/prs.json", "main"), ("inbox/company/github/oss/prs.json", "oss")] { util::atomic_write(&r.join(rel), body.as_bytes()).unwrap(); }
    // Move the primary to `nova`: its files leave inbox/company/github, the extra's sub-directory stays.
    let mut list = out["connections"].clone();
    list[0]["workspace"] = json!("nova");
    list[0].as_object_mut().unwrap().remove("primary");
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!(c, 200, "{out}");
    assert_eq!(conn_ids(&out)[0], ("main".into(), "nova".into(), true));
    assert!(out["notices"].to_string().contains("archived-snapshots"), "{out}");
    let archive = std::fs::read_dir(r.join("state/archived-snapshots")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_to_string(archive.join("company_github/prs.json")).unwrap(), "main");
    assert!(!r.join("inbox/company/github/prs.json").exists() && r.join("inbox/company/github/oss/prs.json").is_file());
    // Deleting the extra archives its own directory.
    let list = json!([out["connections"][0].clone()]);
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!(c, 200, "{out}");
    assert!(!r.join("inbox/company/github/oss").exists());
    let found: Vec<_> = std::fs::read_dir(r.join("state/archived-snapshots")).unwrap().flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap()).map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(found.contains(&"company_github_oss".to_string()), "{found:?}");
}

/// Credential names each collector resolves to: its explicit names when it has any, else the defaults for where
/// it is now.
fn resolved_names(r: &Path) -> BTreeMap<String, (Option<String>, Option<String>)> {
    let reg = crate::data::todos::Todos::new(r).registry().unwrap();
    let (_, cols) = sources::load(r, &reg).unwrap();
    let name = |cfg: &Value, k: &str| Some(s(&cfg[k]).trim().to_string()).filter(|v| !v.is_empty());
    cols.iter().map(|c| (format!("{}/{}", c.connection, c.account.clone().unwrap_or_default()),
        if sources::no_explicit_credential(&c.config) { (c.default_keychain_service(), c.default_env_var()) }
        else { (name(&c.config, "keychain_service"), name(&c.config, "env_var")) })).collect()
}

#[test]
fn moving_a_connection_pins_its_default_credential_names() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let mail = json!({"kind": "mail", "id": "box", "workspace": "company", "enabled": true, "config": {"accounts": [
        {"id": "old", "enabled": false, "host": "imap.example.com", "username": "a@example.com"},
        {"id": "w", "host": "imap.example.com", "username": "w@example.com", "keychain_service": "custom-mail"}]}});
    let mut named = gh(Some("named"), Some("company"));
    named["config"]["keychain_service"] = json!("my-own-token");
    named["primary"] = json!(false);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company")), named, mail]}));
    assert_eq!(c, 200, "{out}");
    let before = resolved_names(r);
    assert_eq!(before["main/"], (Some("zeno-company-github-token".into()), Some("ZENO_COMPANY_GITHUB_TOKEN".into())));
    assert_eq!(before["box/old"].0.as_deref(), Some("zeno-mail-company-old"));
    // Move everything to `nova` (the primary stays primary there, the extras stay extras).
    let mut list = out["connections"].clone();
    for c in list.as_array_mut().unwrap() { c["workspace"] = json!("nova"); }
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!(c, 200, "{out}");
    assert_eq!(resolved_names(r), before);
    let disk = util::read_json(&r.join("config/sources.json"));
    assert_eq!((&disk["connections"][1]["config"]["keychain_service"], &disk["connections"][1]["config"]["env_var"]),
        (&json!("zeno-company-github-oss-token"), &json!("ZENO_COMPANY_GITHUB_OSS_TOKEN")));
    // Explicit names are untouched (no env var is invented next to them).
    assert!(disk["connections"][2]["config"]["keychain_service"] == "my-own-token" && disk["connections"][2]["config"].get("env_var").is_none());
    assert!(disk["connections"][3]["config"]["accounts"][1]["keychain_service"] == "custom-mail" && disk["connections"][3]["config"]["accounts"][1].get("env_var").is_none());
    // The echo of the moved list writes nothing.
    let bytes = std::fs::read(r.join("config/sources.json")).unwrap();
    let (c, _) = sv(r, json!({"expected_versions": out["versions"], "connections": out["connections"]}));
    assert!(c == 200 && std::fs::read(r.join("config/sources.json")).unwrap() == bytes);
}

#[test]
fn clearing_explicit_credential_names_sticks_unless_the_connection_moves() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let named = |id: &str| { let mut c = gh(Some(id), Some("company")); c["config"]["keychain_service"] = json!(format!("{id}-svc")); c["config"]["env_var"] = json!("MY_TOKEN"); c };
    let mut extra = named("moving");
    extra["primary"] = json!(false);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [named("stay"), extra]}));
    assert_eq!(c, 200, "{out}");
    // The console sends every connection's full config: a name it omits was cleared by the owner.
    let mut list = out["connections"].clone();
    for c in list.as_array_mut().unwrap() {
        let o = c["config"].as_object_mut().unwrap();
        o.remove("keychain_service");
        o.remove("env_var");
    }
    list[1]["workspace"] = json!("nova");
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!(c, 200, "{out}");
    let disk = util::read_json(&r.join("config/sources.json"));
    let stay = &disk["connections"][0]["config"];
    assert!(stay.get("keychain_service").is_none() && stay.get("env_var").is_none(), "unmoved connection keeps its names cleared: {stay}");
    // A moved connection still pins what it resolved before (its explicit names), so its token keeps working.
    let moved = &disk["connections"][1]["config"];
    assert_eq!((&moved["keychain_service"], &moved["env_var"]), (&json!("moving-svc"), &json!("MY_TOKEN")), "{moved}");
}

#[test]
fn old_layout_is_refused_by_get_and_every_save() {
    let dir = setup();
    let r = dir.path();
    let raw = b"{\"domains\":{\"side\":{\"feishu\":{\"enabled\":true,\"profile\":\"p\",\"private_token\":\"keep\"}}}}";
    util::atomic_write(&r.join("config/sources.json"), raw).unwrap();
    write_j(r, "config/runtime.json", json!({"locale": "zh-CN"}));
    crate::base::runtime::forget_locale(r);
    let cfg = get(r).unwrap();
    assert!(s(&cfg["sources_error"]).contains("仍是旧的") && s(&cfg["sources_error"]).contains("zeno-runtime migrate-sources --apply") && cfg["connections"] == json!([]), "{cfg}");
    // Never read as "no connections": a connections save (even an empty list), a domain edit, a WeChat edit and
    // the removed `sources` map are all refused, and the file stays byte-identical.
    let mut d = cfg["domains"].clone();
    d[0]["label"] = json!("Globex Inc");
    for body in [json!({"connections": []}), json!({"connections": [gh(None, Some("company"))]}), json!({"domains": d}),
                 json!({"wechat": {"enabled": false}}), json!({"wechat_routing": []}), json!({"sources": {}})] {
        let mut p = body.clone();
        p["expected_versions"] = cfg["versions"].clone();
        let (c, res) = sv(r, p);
        assert!(c == 400 && res["field"] == "sources" && (body.get("sources").is_some() || s(&res["error"]).contains("migrate-sources")), "{body} → {res}");
    }
    assert_eq!(std::fs::read(r.join("config/sources.json")).unwrap(), raw);
    assert!(!r.join("state/backups").exists());
}

#[test]
fn an_invalid_sources_file_is_never_overwritten_by_a_connections_save() {
    let dir = setup();
    let r = dir.path();
    // Two valid connections and one whose workspace does not exist: GET shows `connections: []`.
    let raw = serde_json::to_vec_pretty(&json!({"version": 2, "connections": [
        {"id": "lab-github", "kind": "github", "workspace": "company", "enabled": true, "config": {"repos": ["acme/core"]}},
        {"id": "studio-feishu", "kind": "feishu", "workspace": "side", "enabled": true, "config": {"profile": "p", "private_token": "keep"}},
        {"id": "ghost-cnb", "kind": "cnb", "workspace": "ghost", "config": {}}]})).unwrap();
    util::atomic_write(&r.join("config/sources.json"), &raw).unwrap();
    let cfg = get(r).unwrap();
    assert!(cfg["connections"] == json!([]) && s(&cfg["sources_error"]).contains("ghost"), "{cfg}");
    // Adding one connection to that (empty) list would delete the others: refused, naming the parse error.
    let (c, res) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(None, Some("company"))]}));
    assert_eq!((c, res["code"].as_str(), res["field"].as_str()), (400, Some("invalid"), Some("sources")), "{res}");
    assert!(s(&res["error"]).contains("ghost") && s(&res["error"]).contains("config/sources.json"), "{res}");
    // A WeChat-only save is already refused by the final validation.
    let (c, res) = sv(r, json!({"expected_versions": cfg["versions"], "wechat": {"enabled": false}}));
    assert_eq!((c, res["field"].as_str()), (400, Some("sources")), "{res}");
    assert_eq!(std::fs::read(r.join("config/sources.json")).unwrap(), raw);
    assert!(!r.join("state/backups").exists());
}

#[test]
fn connection_ids_never_shadow_sync_keywords_or_workspaces() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    // Explicit ids equal to a sync keyword or a workspace id / alias / label, or ending in `-`, are refused.
    for id in ["mail", "all", "wecom", "company", "globex", "side", "nova", "gh-"] {
        let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some(id), Some("company"))]}));
        assert_eq!((c, out["field"].as_str()), (400, Some("connections[0].id")), "{id} → {out}");
        assert!(id == "gh-" || s(&out["error"]).contains("zeno-sync --only"), "{id} → {out}");
    }
    // A generated id skips a name that resolves to a workspace (`lab`'s alias here).
    let mut d = cfg["domains"].clone();
    d.as_array_mut().unwrap().push(json!({"id": "lab", "label": "Lab", "aliases": ["personal-github"]}));
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d, "connections": [gh(None, None), gh(Some("lab-github"), Some("lab"))]}));
    assert_eq!(c, 200, "{out}");
    assert_eq!(conn_ids(&out), [("personal-github-2".into(), "personal".into(), true), ("lab-github".into(), "lab".into(), true)]);
    // A new workspace spelling equal to an existing connection id is refused on the domain (alone or with the
    // connections echoed back), and nothing is written.
    let before = (std::fs::read(r.join("config/domains.json")).unwrap(), std::fs::read(r.join("config/sources.json")).unwrap());
    let mut d = out["domains"].clone();
    d[1]["aliases"] = json!(["side", "副业", "lab-github"]);
    for extra in [json!({}), json!({"connections": out["connections"]})] {
        let mut p = json!({"expected_versions": out["versions"], "domains": d});
        for (k, v) in extra.as_object().unwrap() { p[k] = v.clone(); }
        let (c, res) = sv(r, p);
        assert_eq!((c, res["code"].as_str(), res["field"].as_str()), (400, Some("invalid"), Some("domains[1]")), "{res}");
        assert!(s(&res["error"]).contains("lab-github"), "{res}");
    }
    let mut d = out["domains"].clone();
    d.as_array_mut().unwrap().push(json!({"id": "studio", "label": "lab-github"}));
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": d}));
    assert_eq!((c, res["field"].as_str()), (400, Some("domains[4]")), "{res}");
    assert_eq!((std::fs::read(r.join("config/domains.json")).unwrap(), std::fs::read(r.join("config/sources.json")).unwrap()), before);
}

#[test]
fn new_connections_get_the_root_locale_default_labels() {
    let dir = setup();
    let r = dir.path();
    write_j(r, "config/runtime.json", json!({"locale": "en"}));
    crate::base::runtime::forget_locale(r);
    let cfg = get(r).unwrap();
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [{"kind": "feishu", "workspace": "side", "config": {}}, {"kind": "dingtalk", "workspace": "company", "config": {}}]}));
    assert_eq!(c, 200, "{out}");
    let disk = util::read_json(&r.join("config/sources.json"));
    assert_eq!((&disk["connections"][0]["label"], &disk["connections"][1]["label"]), (&json!("Feishu"), &json!("DingTalk")));
}

#[test]
fn a_domain_used_only_by_an_extra_connection_cannot_be_removed() {
    let dir = setup();
    let r = dir.path();
    let cfg = get(r).unwrap();
    let (_, out) = sv(r, json!({"expected_versions": cfg["versions"], "connections": [gh(Some("main"), Some("company")), gh(Some("oss"), Some("company"))]}));
    let mut list = out["connections"].clone();
    list.as_array_mut().unwrap().remove(0);
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": list}));
    assert_eq!((c, conn_ids(&out)), (200, vec![("oss".into(), "company".into(), false)]), "{out}");
    let mut d = out["domains"].clone();
    d.as_array_mut().unwrap().retain(|x| x["id"] != "company");
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "domains": d}));
    assert_eq!((c, res["code"].as_str()), (409, Some("in_use")), "{res}");
}

#[test]
fn saves_that_do_not_touch_sources_leave_the_file_byte_identical() {
    let dir = setup();
    let r = dir.path();
    let raw = b"{\"version\":2,\"connections\":[{\"id\":\"nova-github\",\"kind\":\"github\",\"workspace\":\"side\",\"config\":{}}],\"wechat\":{\"enabled\":false}}";
    util::atomic_write(&r.join("config/sources.json"), raw).unwrap();
    let cfg = get(r).unwrap();
    let mut d = cfg["domains"].clone();
    d[0]["label"] = json!("Globex Inc");
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "domains": d, "wechat_routing": [{"workspace": "company", "chat_keywords": ["globex"]}]}));
    assert_eq!(c, 200, "{out}");
    // An unchanged connections list (as the console echoes it) also writes nothing.
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "connections": out["connections"], "wechat": {"enabled": false}}));
    assert_eq!(c, 200, "{out}");
    assert_eq!(std::fs::read(r.join("config/sources.json")).unwrap(), raw);
}

#[test]
fn reply_style_round_trips_and_is_not_written_when_unset() {
    let dir = setup();
    let r = dir.path();
    let file = || std::fs::read(r.join("config/domains.json")).unwrap();
    let save = |f: &dyn Fn(&mut Value)| {
        let cfg = get(r).unwrap();
        let mut d = cfg["domains"].clone();
        f(&mut d);
        sv(r, json!({"expected_versions": cfg["versions"], "domains": d}))
    };
    // Normalize the hand-written fixture once; setting and clearing the field then restores the same bytes.
    assert_eq!(save(&|d| d[0]["label"] = json!("Globex Inc")).0, 200);
    let plain = file();
    assert!(!String::from_utf8_lossy(&plain).contains("reply_style") && get(r).unwrap()["domains"][0].get("reply_style").is_none());
    let (c, out) = save(&|d| d[0]["reply_style"] = json!("  对客户客气一点\r\n不用感叹号 \n"));
    assert_eq!((c, &out["domains"][0]["reply_style"]), (200, &json!("对客户客气一点\n不用感叹号")), "{out}");
    // Kept by a save about something else.
    let description = get(r).unwrap()["domains"][1]["description"].clone();
    assert_eq!(save(&|d| d[1]["description"] = json!("x")).0, 200);
    assert_eq!(get(r).unwrap()["domains"][0]["reply_style"], "对客户客气一点\n不用感叹号");
    assert_eq!(save(&|d| d[1]["description"] = description.clone()).0, 200);
    for bad in [json!("长".repeat(crate::base::config::MAX_REPLY_STYLE_CHARS + 1)), json!(["x"])] {
        let (c, out) = save(&|d| d[0]["reply_style"] = bad.clone());
        assert_eq!((c, &out["field"]), (400, &json!("domains[0].reply_style")), "{out}");
    }
    assert_eq!(save(&|d| d[0]["reply_style"] = json!(" ")).0, 200);
    assert_eq!(file(), plain);
}

const PARITY_CHATS: &[(&str, &str)] = &[("Nova 群", ""), ("tester", "sd2 is slow"), ("tester", "canvas"), ("Globex 研发", "deploy"), ("someone", "nova launch"),
    ("someone", ""), ("", "urgent"), ("家人", "晚饭"), ("legacy noise", "x")];
fn parity(r: &Path, chats: &[(String, String)]) -> usize {
    let reg = crate::data::todos::Todos::new(r).registry().unwrap();
    let bytes = std::fs::read(rules::path(r)).unwrap();
    let old: Value = serde_json::from_slice(&bytes).unwrap();
    let view = routing_view(&old, &reg);
    // Rebuilding from the view gives the same document (and so the same bytes when it was written by Zeno).
    let rebuilt = build_routing(&view, &old, &reg).ok().unwrap().0;
    assert!(same_json(&rebuilt, &old));
    // Force the slow path too: a changed-then-restored list must classify identically.
    let mut moved = view.clone();
    moved.as_array_mut().unwrap().iter_mut().for_each(|e| { e.as_object_mut().unwrap().remove("is_default"); });
    let slow = build_routing(&json!(moved), &json!({"ignore_chats": old["ignore_chats"].clone(), "default_bucket": old["default_bucket"].clone(), "buckets": {}}), &reg).ok().unwrap().0;
    let (a, b) = (rules::compile(&old).unwrap(), rules::compile(&slow).unwrap());
    for (chat, content) in chats {
        let msg = json!({"chat_name": chat, "content": content});
        let (x, y) = (rules::classify(r, &msg, &a, false).unwrap(), rules::classify(r, &msg, &b, false).unwrap());
        let dom = |v: &Value| rules::resolve_domain(&reg, &s(&v["domain"]));
        assert_eq!((dom(&x), &x["ignored"]), (dom(&y), &y["ignored"]), "{chat}/{content}");
    }
    view.as_array().unwrap().len()
}

#[test]
fn wechat_routing_round_trips_and_classifies_like_buckets() {
    let dir = setup();
    let r = dir.path();
    write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "ignore_chats": ["legacy"], "x_note": "keep",
        "buckets": {"Globex": {"domain": "公司", "chat_keywords": ["globex"], "content_keywords": ["urgent"]},
                    "Nova": {"domain": "nova", "chat_keywords": ["nova"], "scoped_rules": [{"chat_keywords": ["re:^tester$"], "content_keywords": ["re:^sd\\d"]}]},
                    "私聊": {"domain": "personal"}}}));
    let chats: Vec<_> = PARITY_CHATS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(parity(r, &chats), 3);
    // The save path: unchanged → no write; a new rule gets a unique name from the workspace label; buckets are
    // stably sorted by workspace (registry order), the list order kept within a workspace, and the reorder noticed.
    let cfg = get(r).unwrap();
    let before = std::fs::read(rules::path(r)).unwrap();
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": cfg["wechat_routing"]}));
    assert_eq!((c, std::fs::read(rules::path(r)).unwrap() == before), (200, true), "{out}");
    let mut list = cfg["wechat_routing"].as_array().unwrap().clone();
    list.insert(0, json!({"workspace": "nova", "chat_keywords": ["studio"]}));
    list.push(json!({"workspace": "副业", "content_keywords": ["canvas"]}));
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": list}));
    assert_eq!(c, 200, "{out}");
    let disk = util::read_json(&rules::path(r));
    assert_eq!(keys(&disk["buckets"]), ["Globex", "副业（Nova）", "Nova", "副业（Nova） 2", "私聊"]);
    assert!(out["notices"].to_string().contains("按工作区顺序重新排列"), "{out}");
    assert_eq!((&disk["ignore_chats"], &disk["x_note"], &disk["default_bucket"], &disk["buckets"]["Globex"]["domain"]), (&json!(["legacy"]), &json!("keep"), &json!("私聊"), &json!("公司")));
    assert_eq!(out["wechat_routing"].as_array().unwrap().iter().filter(|e| e["is_default"] == true).map(|e| s(&e["bucket"])).collect::<Vec<_>>(), ["私聊"]);
    // A default outside the default workspace falls back to the default rule; two defaults are an error.
    let mut list = out["wechat_routing"].as_array().unwrap().clone();
    list.iter_mut().for_each(|e| e["is_default"] = json!(e["bucket"] == "Nova"));
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list.clone()}));
    assert_eq!((c, &util::read_json(&rules::path(r))["default_bucket"]), (200, &json!("私聊")), "{out}");
    list[3]["is_default"] = json!(true);
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list.clone()}));
    assert_eq!((c, res["field"].as_str()), (400, Some("wechat_routing[3].is_default")), "{res}");
    list[2]["is_default"] = json!(false);
    list[2]["chat_keywords"] = json!(["re:("]);
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list.clone()}));
    assert_eq!((c, res["field"].as_str()), (400, Some("wechat_routing[2].chat_keywords")), "{res}");
    list[2]["workspace"] = json!("nope");
    let (c, res) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list}));
    assert_eq!((c, res["field"].as_str()), (400, Some("wechat_routing[2].workspace")), "{res}");
    // Without any rule for the default workspace, a default bucket is created.
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": [{"workspace": "company", "chat_keywords": ["globex"]}]}));
    assert_eq!(c, 200, "{out}");
    let disk = util::read_json(&rules::path(r));
    assert_eq!((keys(&disk["buckets"]), &disk["default_bucket"]), (vec!["公司（Globex）".to_string(), "个人 / 私聊".into()], &json!("个人 / 私聊")));
}

#[test]
fn wechat_routing_saves_keep_domain_order_and_echoes_of_an_unsorted_file_write_nothing() {
    let dir = setup();
    let r = dir.path();
    // Written by the old behaviour (list order kept): personal before company.
    write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "buckets": {
        "私聊": {"domain": "personal", "chat_keywords": ["team"]}, "Globex": {"domain": "company", "chat_keywords": ["team a"]}}}));
    let before = std::fs::read(rules::path(r)).unwrap();
    let cfg = get(r).unwrap();
    // GET shows file order (what classification does); echoing it writes nothing and never re-sorts.
    assert_eq!(cfg["wechat_routing"].as_array().unwrap().iter().map(|e| s(&e["bucket"])).collect::<Vec<_>>(), ["私聊", "Globex"]);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": cfg["wechat_routing"]}));
    assert!(c == 200 && std::fs::read(rules::path(r)).unwrap() == before && !out["notices"].to_string().contains("重新排列"), "{out}");
    // A real edit writes domain order and says so.
    let mut list = cfg["wechat_routing"].as_array().unwrap().clone();
    list[1]["chat_keywords"] = json!(["team a", "globex"]);
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": list}));
    assert!(c == 200 && out["notices"].to_string().contains("重新排列"), "{out}");
    assert_eq!(keys(&util::read_json(&rules::path(r))["buckets"]), ["Globex", "私聊"]);
    // The console's way: it sends the list of an unsorted file already sorted by workspace; still noticed.
    write_j(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "buckets": {
        "私聊": {"domain": "personal", "chat_keywords": ["team"]}, "Globex": {"domain": "company", "chat_keywords": ["team a"]}}}));
    let cfg = get(r).unwrap();
    let mut list = cfg["wechat_routing"].as_array().unwrap().clone();
    list.reverse();
    let (c, out) = sv(r, json!({"expected_versions": cfg["versions"], "wechat_routing": list}));
    assert!(c == 200 && out["notices"].to_string().contains("重新排列"), "{out}");
    assert_eq!(keys(&util::read_json(&rules::path(r))["buckets"]), ["Globex", "私聊"]);
    // Already in domain order: a save neither reorders nor notices.
    let mut list = out["wechat_routing"].as_array().unwrap().clone();
    list[0]["chat_keywords"] = json!(["globex"]);
    let (c, out) = sv(r, json!({"expected_versions": out["versions"], "wechat_routing": list}));
    assert!(c == 200 && !out["notices"].to_string().contains("重新排列"), "{out}");
}

/// Parity on a temp copy of a data root's config (read-only source, no network):
/// `ZENO_PARITY_ROOT=<root> cargo test parity_on_a_real_root -- --ignored --nocapture`.
#[test]
#[ignore]
fn parity_on_a_real_root() {
    let Ok(src) = std::env::var("ZENO_PARITY_ROOT").map(PathBuf::from) else { return };
    let dir = tempfile::tempdir().unwrap();
    for rel in ["config/domains.json", "config/sources.json", "inbox/wechat/buckets.json"] {
        if src.join(rel).is_file() { util::atomic_write(&dir.path().join(rel), &std::fs::read(src.join(rel)).unwrap()).unwrap(); }
    }
    // The console echoing both unchanged lists writes nothing.
    let (sources_before, buckets_before) = (util::read(&dir.path().join("config/sources.json")).unwrap(), std::fs::read(rules::path(dir.path())).unwrap());
    let cfg = get(dir.path()).unwrap();
    let (c, out) = save(dir.path(), &json!({"expected_versions": cfg["versions"], "connections": cfg["connections"], "wechat_routing": cfg["wechat_routing"]})).unwrap();
    assert_eq!(c, 200, "{}", out["error"]);
    assert!(util::read(&dir.path().join("config/sources.json")).unwrap() == sources_before && std::fs::read(rules::path(dir.path())).unwrap() == buckets_before);
    assert!(!dir.path().join("state/backups").exists());
    let raw = util::read_json(&dir.path().join("inbox/wechat/buckets.json"));
    // Samples: every keyword as a chat name and as content, plus neutral text.
    let mut chats: Vec<(String, String)> = vec![("".into(), "".into()), ("zzz".into(), "zzz".into())];
    for b in raw["buckets"].as_object().unwrap().values() {
        for k in ["chat_keywords", "content_keywords"] {
            for kw in b[k].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|k| !k.starts_with("re:")) {
                chats.push((kw.into(), "".into()));
                chats.push(("zzz".into(), kw.into()));
            }
        }
        for sr in b["scoped_rules"].as_array().into_iter().flatten() {
            let first = |k: &str| sr[k].as_array().and_then(|a| a.iter().filter_map(Value::as_str).find(|k| !k.starts_with("re:"))).unwrap_or("").to_string();
            chats.push((first("chat_keywords"), first("content_keywords")));
        }
    }
    let n = parity(dir.path(), &chats);
    let same_bytes = json_bytes(&raw) == std::fs::read(dir.path().join("inbox/wechat/buckets.json")).unwrap();
    println!("parity: {n} routing entries, {} sample chats, file is Zeno-formatted: {same_bytes}, {} connections echoed unchanged", chats.len(), cfg["connections"].as_array().map_or(0, Vec::len));
}
