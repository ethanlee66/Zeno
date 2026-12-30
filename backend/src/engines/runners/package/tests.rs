use super::*;
use crate::{base::doc_extract::test_zip, channels::sync::merge_obj};

const OK: &str = r#"echo '{"protocol":"zeno-runner-v1","id":"external:my-agent","label":"My agent","supports_followup":true}'"#;

/// A package whose program answers every call with `body`; `patch` overrides `plugin.json` fields.
fn zip(body: &str, patch: Value) -> Vec<u8> {
    let script = format!("#!/bin/sh\n{body}\n");
    let mut doc = json!({"protocol": RUNNER_PROTOCOL, "id": "my-agent", "label": "My agent", "version": "1.0", "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "command": "bin/run.sh", "files": [{"path": "bin/run.sh", "sha256": util::sha256(&script, 64), "executable": true}]});
    merge_obj(&mut doc, patch);
    test_zip::build(&[("plugin.json", doc.to_string().as_bytes()), ("bin/run.sh", script.as_bytes())], true)
}
fn runtime_json(root: &Path) -> Value { runtime::config(root) }
fn configure(root: &Path, task_runner: Value) { util::write_json(&root.join("config/runtime.json"), &json!({"locale": "en", "task_runner": task_runner})).unwrap(); }
fn refused(res: Http) -> String { assert!(res.0 == 400 && res.1["ok"] == false, "{res:?}"); s(&res.1["error"]) }

#[test]
fn packages_of_the_wrong_kind_are_sent_to_their_own_place() {
    let root = util::test_root();
    let r = root.path();
    let got = refused(inspect_api(r, &zip(OK, json!({"protocol": "zeno-collector-v1", "channel": "wechat"}))).unwrap());
    assert_eq!(got, i18n::t(r, "plugin.is_collector", &[]));
    for patch in [json!({"options": [{"key": "a", "label": "A", "type": "text"}]}), json!({"options": {}})] { assert!(refused(inspect_api(r, &zip(OK, patch)).unwrap()).contains("options")); }
    assert!(refused(inspect_api(r, &zip(OK, json!({"protocol": "zeno-runner-v2"}))).unwrap()).contains("zeno-runner-v2"));
    assert_eq!(inspect_api(r, &zip(OK, json!({"options": []}))).unwrap().0, 200);
}

#[test]
fn plugin_ids_never_lead_out_of_the_folder() {
    let root = util::test_root();
    let r = root.path();
    util::write_json(&r.join("state/plugins/current.json"), &json!({"dir": "x", "command": "run"})).unwrap();
    util::atomic_write(&r.join("state/plugins/x/run"), b"x").unwrap();
    for id in ["..", "../runners", "", "/tmp", "A"] {
        assert!(program(r, id).is_err() && data_dir(r, id).is_err() && uninstall(r, id).is_err(), "{id}");
    }
}

#[test]
fn a_hand_written_entry_is_no_package() {
    let root = util::test_root();
    let r = root.path();
    configure(r, json!({"active": "codex", "external": {"my-agent": {"command": "/no/such/tool", "label": "Mine"}, "gone": {"command": "plugin:gone", "label": "Gone"}}}));
    let (_, v) = inspect_api(r, &zip(OK, json!({}))).unwrap();
    assert_eq!(v["installed"], json!({"id": "my-agent", "label": "Mine", "version": "", "manual": true}));
    assert!(!r.join(RUNNERS_DIR).exists());
    assert_eq!(refused(uninstall_api(r, &json!({"id": "my-agent"})).unwrap()), i18n::t(r, "runner_plugin.not_package", &[("id", "my-agent")]));
    let (_, doc) = registry::get_api(r).unwrap();
    let row = |id: &str| doc["runners"].as_array().unwrap().iter().find(|x| x["id"] == id).cloned().unwrap();
    // Unavailable rows carry the configured label.
    assert_eq!((&row("external:my-agent")["label"], &row("external:my-agent")["package"], &row("codex")["package"]), (&json!("Mine"), &Value::Null, &Value::Null));
    // A package without files stays recognisable and removable.
    let gone = row("external:gone");
    assert_eq!((&gone["available"], &gone["label"], &gone["package"]["id"], &gone["error"]), (&json!(false), &json!("Gone"), &json!("gone"), &json!(files_missing(r, "gone"))));
    assert_eq!(uninstall_api(r, &json!({"id": "gone"})).unwrap().0, 200);
    assert_eq!(runtime_json(r)["task_runner"]["external"].as_object().unwrap().len(), 1);
}

#[cfg(unix)]
mod installing {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn put(root: &Path, zip: &[u8]) -> Http { install_api(root, zip, &util::sha256(zip, 64)).unwrap() }
    fn app(root: &Path) -> PathBuf { root.join(RUNNERS_DIR).join("my-agent") }
    fn versions(root: &Path) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(app(root)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != "data" && n != CURRENT).collect();
        v.sort();
        v
    }
    fn row(doc: &Value) -> Value { doc["runners"].as_array().unwrap().iter().find(|x| x["id"] == "external:my-agent").cloned().unwrap() }

    #[test]
    fn a_package_becomes_a_runner_without_becoming_the_default() {
        let root = util::test_root();
        let r = root.path();
        util::write_json(&r.join("config/runtime.json"), &json!({"locale": "en", "extra_path": ["/x"], "task_runner": {"runners": {"codex": {"allow_spawn": false}}}})).unwrap();
        let default = registry::active_id(r);
        let pkg = zip(OK, json!({}));
        let (st, doc) = put(r, &pkg);
        assert_eq!((st, &doc["installed_id"], &doc["active"]), (200, &json!("external:my-agent"), &json!(default)), "{doc}");
        let row = row(&doc);
        assert_eq!((&row["available"], &row["allow_spawn"], &row["capabilities"]["supports_followup"], &row["package"]["version"], &row["package"]["sha256"]),
            (&json!(true), &json!(false), &json!(true), &json!("1.0"), &json!(util::sha256(&pkg, 64))));
        assert!(row["package"]["installed_at"].as_str().is_some_and(|t| !t.is_empty()));
        assert_eq!(runtime_json(r), json!({"locale": "en", "extra_path": ["/x"], "task_runner": {"active": default, "runners": {"codex": {"allow_spawn": false}},
            "external": {"my-agent": {"label": "My agent", "command": "plugin:my-agent"}}}}));
        assert!(program(r, "my-agent").unwrap().starts_with(app(r)));
        let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(r.join(RUNNERS_DIR)), mode(app(r)), mode(app(r).join("data")), mode(app(r).join(&versions(r)[0]))), (0o700, 0o700, 0o700, 0o700));
        let (_, v) = inspect_api(r, &pkg).unwrap();
        assert_eq!(v["installed"], json!({"id": "my-agent", "label": "My agent", "version": "1.0", "manual": false}));
        // A console that saves the list it loaded keeps the package.
        let (_, saved) = registry::put_api(r, &json!({"active": "external:my-agent", "external": doc["external"]})).unwrap();
        assert_eq!((&saved["active"], &super::installing::row(&saved)["package"]), (&json!("external:my-agent"), &row["package"]));
    }

    #[test]
    fn upgrades_keep_what_the_owner_set_up_and_one_previous_version() {
        let root = util::test_root();
        let r = root.path();
        // A hand-written command is taken over the same way.
        configure(r, json!({"active": "external:my-agent", "external": {"my-agent": {"command": "/old/tool", "label": "Old", "args": ["--fast"], "env": {"TONE": "calm"}, "start_timeout_secs": 33, "allow_spawn": true, "note": "mine"}}}));
        let body = format!(r#"printf '%s ' "$@" "$TONE" > "$ZENO_PLUGIN_STATE_DIR/seen"; {OK}"#);
        assert_eq!(put(r, &zip(&body, json!({}))).0, 200);
        assert_eq!(util::read_text(&app(r).join("data/seen")).unwrap(), "--fast manifest calm ");
        let entry = json!({"command": "plugin:my-agent", "label": "My agent", "args": ["--fast"], "env": {"TONE": "calm"}, "start_timeout_secs": 33, "allow_spawn": true, "note": "mine"});
        assert_eq!(runtime_json(r)["task_runner"], json!({"active": "external:my-agent", "external": {"my-agent": entry}}));
        fs::write(app(r).join("data/kept"), "1").unwrap();
        let first = versions(r);
        assert_eq!(put(r, &zip(OK, json!({"version": "2.0", "label": "Newer"}))).0, 200);
        assert!(versions(r).len() == 2 && versions(r).contains(&first[0]));
        let (_, doc) = put(r, &zip(OK, json!({"version": "3.0"})));
        assert!(versions(r).len() == 2 && !versions(r).contains(&first[0]) && app(r).join("data/kept").exists());
        assert_eq!((&row(&doc)["package"]["version"], &row(&doc)["allow_spawn"], &runtime_json(r)["task_runner"]["external"]["my-agent"]), (&json!("3.0"), &json!(true), &entry));
    }

    #[test]
    fn a_refused_package_changes_nothing() {
        let root = util::test_root();
        let r = root.path();
        configure(r, json!({"active": "codex"}));
        let secret = "sk-abcdefghijklmnopqrstuvwxyz0123";
        let broken = [("exit 3", format!("echo 'key {secret}' >&2; exit 3")), ("JSON", "echo hi".into()), ("protocol", r#"echo '{"id":"my-agent"}'"#.into()),
            ("id", r#"echo '{"protocol":"zeno-runner-v1","id":"external:other"}'"#.into())];
        let refuse_all = || for (why, body) in &broken {
            let e = refused(put(r, &zip(body, json!({"version": "9"}))));
            assert!(e.contains(why) && !e.contains(secret), "{why}: {e}");
        };
        let config = util::read_text(&r.join("config/runtime.json")).unwrap();
        refuse_all();
        let good = zip(r#"echo '{"protocol":"zeno-runner-v1"}'"#, json!({}));
        assert_eq!(refused(install_api(r, &good, &util::sha256("other", 64)).unwrap()), i18n::t(r, "plugin.not_confirmed", &[]));
        assert!(!app(r).exists() && util::read_text(&r.join("config/runtime.json")).unwrap() == config);
        // A config that cannot be changed: the first install is undone, ...
        fs::write(r.join("config/runtime.json"), "{broken").unwrap();
        refused(put(r, &good));
        assert!(!app(r).exists() && util::read_text(&r.join("config/runtime.json")).unwrap() == "{broken");
        fs::write(r.join("config/runtime.json"), &config).unwrap();
        assert_eq!(put(r, &good).0, 200);
        let state = || (versions(r), util::read_text(&app(r).join(CURRENT)).unwrap());
        let (before, config) = (state(), util::read_text(&r.join("config/runtime.json")).unwrap());
        refuse_all();
        assert!(state() == before && util::read_text(&r.join("config/runtime.json")).unwrap() == config);
        // ... an upgrade leaves the previous version in use.
        fs::write(r.join("config/runtime.json"), "{broken").unwrap();
        refused(put(r, &zip(OK, json!({"version": "9"}))));
        assert!(state() == before && program(r, "my-agent").is_ok());
    }

    #[test]
    fn uninstalling_needs_another_default_and_removes_everything() {
        let root = util::test_root();
        let r = root.path();
        configure(r, json!({"active": "codex"}));
        put(r, &zip(OK, json!({})));
        let set_active = |id: &str| { let mut doc = runtime_json(r); doc["task_runner"]["active"] = json!(id); util::write_json(&r.join("config/runtime.json"), &doc).unwrap(); };
        let remove = || uninstall_api(r, &json!({"id": "my-agent"})).unwrap();
        // Named, and implied by an empty setting.
        for id in ["external:my-agent", ""] {
            set_active(id);
            assert_eq!(refused(remove()), i18n::t(r, "runner_plugin.uninstall_active", &[("id", "my-agent")]));
        }
        set_active("codex");
        // Files that cannot be deleted leave the runner listed.
        let lock_dir = |mode: u32| fs::set_permissions(app(r), fs::Permissions::from_mode(mode)).unwrap();
        lock_dir(0o500);
        refused(remove());
        assert_eq!(runtime_json(r)["task_runner"]["external"]["my-agent"]["command"], "plugin:my-agent");
        lock_dir(0o700);
        let (st, doc) = remove();
        assert_eq!((st, &doc["external"], app(r).exists(), &doc["active"]), (200, &json!({}), false, &json!("codex")));
        refused(remove());
    }
}
