//! Remote access for paired devices (design remote-access.md): settings, devices, attention events, chat messages and
//! the route policy, plus the management endpoints of the console port. The listener itself is `bin/zeno-server/remote.rs`.
//! Tokens and pairing secrets are returned once by the call that creates them and never logged or stored.
pub mod chat;
pub mod check;
pub mod config;
pub mod devices;
pub mod events;
pub mod policy;
pub mod tailscale;

use crate::{http::{Http, error_code, error_tr}, util::{self, Lock, Result, s}};
use config::RemoteConfig;
use policy::Scope;
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

const CONFIG_LOCK: &str = "remote-config.lock";
const MAX_AUDIT_BYTES: u64 = 5 * 1024 * 1024;
/// Audit lines per minute for requests of no known device, so a flood cannot push the real history out.
const MAX_ANONYMOUS_AUDITS: u32 = 20;

/// What the listener supervisor of this process last reported.
#[derive(Clone, Default)]
pub struct Listener { pub port: Option<u16>, pub error: Option<String> }
static LISTENERS: LazyLock<Mutex<HashMap<PathBuf, Listener>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
pub fn set_listener(root: &Path, state: Listener) { LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).insert(root.into(), state); }
pub(super) fn listener(root: &Path) -> Listener { LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).get(root).cloned().unwrap_or_default() }

/// Public GitHub Releases URL for Android APK when `ZENO_UPDATE_REPO` (runtime) or `ZENO_RELEASE_REPO` (compile-time) is set.
fn apk_release_url() -> Option<String> {
    let raw = std::env::var("ZENO_UPDATE_REPO").ok().filter(|v| !v.trim().is_empty())
        .or_else(|| option_env!("ZENO_RELEASE_REPO").map(str::to_string))?;
    let trimmed = raw.trim();
    let (owner, name) = trimmed.split_once('/')?;
    let part_ok = |p: &str| !p.is_empty() && !p.contains("..") && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    (part_ok(owner) && part_ok(name) && !name.contains('/')).then(|| format!("https://github.com/{owner}/{name}/releases/latest"))
}

/// Remote access is off (setting, or a config that no longer validates): no pairing, and older cursors must reset.
pub fn on_disabled(root: &Path) {
    devices::cancel_offer(root);
    if events::path(root).exists() && let Err(e) = events::clear(root) { crate::events::log_error(root, &format!("remote events not cleared: {e}")); }
}

/// One line per remote write in `state/remote/audit.jsonl`: who, which endpoint, outcome. Never the query or body, and
/// a path outside the allowlist is not copied (a confused client may have put anything in it).
pub fn audit(root: &Path, device_id: &str, method: &str, path: &str, status: u16) {
    static STATE: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if device_id.is_empty() {
        let (since, n) = state.filter(|(at, _)| at.elapsed() < Duration::from_secs(60)).unwrap_or((Instant::now(), 0));
        *state = Some((since, n + 1));
        if n >= MAX_ANONYMOUS_AUDITS { return; }
    }
    let known = path == "/api/remote/pair" || policy::required_scope(method, path).is_some();
    let row = json!({"ts": util::iso_now(), "device_id": device_id, "method": method, "path": if known { path } else { "(other)" }, "status": status});
    let file = root.join("state/remote/audit.jsonl");
    let res = (|| -> Result<()> {
        let dir = root.join("state/remote");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        crate::platform::set_private_dir(&dir);
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_AUDIT_BYTES) { std::fs::rename(&file, file.with_extension("jsonl.1")).map_err(|e| e.to_string())?; }
        util::append_jsonl(&file, &[row])
    })();
    if let Err(e) = res { crate::events::log_error(root, &format!("remote audit line not written: {e}")); }
}

pub fn status_api(root: &Path) -> Result<Http> {
    let valid = config::load(root);
    let live = listener(root);
    let mut out = json!({
        "ok": true, "config": valid.clone().or_else(|_| config::read_raw(root)).unwrap_or_default(),
        "listener": {"listening": live.port.is_some(), "port": live.port}, "devices": [],
        "pairing": devices::pending_offer(root).map(|(secs, scopes)| json!({"expires_in_seconds": secs, "scopes": scopes})),
    });
    if let Some(e) = live.error { out["listener"]["error"] = json!(e); }
    if let Some(url) = apk_release_url() { out["apk_release_url"] = json!(url); }
    match valid {
        Ok(cfg) => if !cfg.allowed_hosts.is_empty() { out["base_url"] = json!(config::base_url(&cfg)); },
        Err(e) => out["config_error"] = json!(e),
    }
    match devices::list(root) {
        Ok(list) => out["devices"] = list.iter().map(devices::Device::view).collect(),
        Err(_) => out["devices_error"] = json!(crate::i18n::t(root, "err.remote_devices_unreadable", &[])),
    }
    Ok((200, out))
}

/// `POST /api/remote/config {enabled, port, allowed_hosts}`; the listener follows within seconds, without a restart.
pub fn save_config_api(root: &Path, body: &Value) -> Result<Http> {
    let hosts = body["allowed_hosts"].as_array().and_then(|a| a.iter().map(|h| h.as_str().map(str::to_string)).collect::<Option<Vec<_>>>());
    let (Some(enabled), Some(allowed_hosts), true) = (body["enabled"].as_bool(), hosts, body["port"].is_number()) else { return Ok(error_tr(root, 400, "remote_config_object", &[])) };
    let Some(port) = body["port"].as_u64().and_then(|p| u16::try_from(p).ok()) else { return Ok(error_tr(root, 400, "remote_port_invalid", &[("value", &s(&body["port"]))])) };
    let cfg = match config::validate(root, RemoteConfig { enabled, port, allowed_hosts }) {
        Ok(c) => c, Err(e) => return Ok(error_tr(root, 400, e.code, &[("value", &e.value)])),
    };
    {
        let _lock = Lock::acquire(root, CONFIG_LOCK)?;
        let path = config::path(root);
        if let Ok(bytes) = util::read(&path) && !bytes.is_empty() { let _ = util::backup(root, "remote", &bytes); }
        util::write_typed(&path, &cfg)?;
        if !cfg.enabled { on_disabled(root); }
    }
    status_api(root)
}

/// `POST /api/remote/pairing {scopes?}`: the only response that ever carries the pairing secret.
pub fn create_pairing_api(root: &Path, body: &Value) -> Result<Http> {
    let scopes = match &body["scopes"] {
        Value::Null => Scope::ALL.to_vec(),
        v => {
            let bad = |v: &Value| Ok(error_tr(root, 400, "remote_scope_invalid", &[("value", &util::clip(&s(v), 40))]));
            let Some(list) = v.as_array() else { return bad(v) };
            let mut out = vec![];
            for x in list { match x.as_str().and_then(Scope::parse) { Some(sc) => out.push(sc), None => return bad(x) } }
            devices::normalize_scopes(&out)
        }
    };
    let _lock = Lock::acquire(root, CONFIG_LOCK)?;
    let cfg = match config::load(root) {
        Ok(c) if c.enabled => c,
        Ok(_) => return Ok(error_tr(root, 400, "remote_disabled", &[])),
        Err(e) => return Ok(error_code(400, "remote_disabled", e)),
    };
    let base = config::base_url(&cfg);
    let secret = devices::offer(root, &scopes)?;
    const UNRESERVED: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
    let uri = format!("zeno://pair?u={}#{secret}", percent_encoding::utf8_percent_encode(&base, UNRESERVED));
    Ok((200, json!({"ok": true, "pair_uri": uri, "base_url": base, "expires_in_seconds": devices::OFFER_TTL.as_secs(), "scopes": scopes})))
}

pub fn cancel_pairing_api(root: &Path) -> Result<Http> {
    devices::cancel_offer(root);
    Ok((200, json!({"ok": true})))
}

pub fn revoke_device_api(root: &Path, body: &Value) -> Result<Http> {
    Ok(match devices::revoke(root, s(&body["id"]).trim()) {
        Ok(true) => (200, json!({"ok": true})),
        Ok(false) => error_tr(root, 404, "remote_device_not_found", &[]),
        Err(e) => {
            crate::events::log_error(root, &format!("remote device not revoked: {e}"));
            error_tr(root, 500, "remote_devices_unreadable", &[])
        }
    })
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    pub fn enabled_root() -> tempfile::TempDir {
        let root = util::test_root();
        util::write_json(&config::path(root.path()), &json!({"enabled": true, "port": 3723, "allowed_hosts": ["pc.example.ts.net"]})).unwrap();
        root
    }
    pub fn paired(root: &Path, scopes: &[Scope]) -> (devices::Device, String) {
        let secret = devices::offer(root, scopes).unwrap();
        devices::pair(root, &secret, "Test phone").unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Api;
    use test_support::{enabled_root, paired};

    #[test]
    fn settings_are_validated_backed_up_and_switch_everything_off() {
        let root = util::test_root();
        let r = root.path();
        let mut api = Api::new(r);
        let v = api.get("/api/remote", &[]).unwrap().1;
        assert_eq!((&v["config"]["enabled"], &v["config"]["port"], &v["listener"], &v["devices"], &v["pairing"]), (&json!(false), &json!(3723), &json!({"listening": false, "port": null}), &json!([]), &Value::Null));
        for (body, code) in [
            (json!({}), "remote_config_object"), (json!({"enabled": true, "port": 3723, "allowed_hosts": [1]}), "remote_config_object"),
            (json!({"enabled": true, "port": 3723, "allowed_hosts": []}), "remote_hosts_required"), (json!({"enabled": true, "port": 70000, "allowed_hosts": ["a.b"]}), "remote_port_invalid"),
            (json!({"enabled": true, "port": 3721, "allowed_hosts": ["a.b"]}), "remote_port_conflict"), (json!({"enabled": false, "port": 3723, "allowed_hosts": ["http://a.b"]}), "remote_host_invalid"),
        ] {
            let (st, v) = api.post("/api/remote/config", &body).unwrap();
            assert_eq!((st, v["code"].as_str()), (400, Some(code)), "{body}");
        }
        assert!(!config::path(r).exists());
        assert_eq!(api.post("/api/remote/pairing", &json!({})).unwrap().1["code"], "remote_disabled");
        let on = json!({"enabled": true, "port": 3723, "allowed_hosts": ["PC.example.ts.net."]});
        let (st, v) = api.post("/api/remote/config", &on).unwrap();
        assert_eq!((st, &v["base_url"], &v["config"]["allowed_hosts"][0]), (200, &json!("https://pc.example.ts.net"), &json!("pc.example.ts.net")));
        for bad in [json!(["root"]), json!("read"), json!([1])] { assert_eq!(api.post("/api/remote/pairing", &json!({"scopes": bad})).unwrap().1["code"], "remote_scope_invalid"); }
        let (_, v) = api.post("/api/remote/pairing", &json!({"scopes": ["approve"]})).unwrap();
        let (head, secret) = v["pair_uri"].as_str().unwrap().split_once('#').unwrap();
        assert_eq!((head, secret.len(), &v["scopes"], &v["expires_in_seconds"]), ("zeno://pair?u=https%3A%2F%2Fpc.example.ts.net", 64, &json!(["read", "approve"]), &json!(600)));
        let status = api.get("/api/remote", &[]).unwrap().1;
        assert!(status["pairing"]["expires_in_seconds"].as_u64().unwrap() > 590 && !status.to_string().contains(secret));
        events::emit(r, events::Event::new("reminder_due", "personal", "t"));
        assert!(events::path(r).exists());
        let old = events::read_after(r, "").unwrap().cursor;
        let mut off = on.clone();
        off["enabled"] = json!(false);
        assert_eq!(api.post("/api/remote/config", &off).unwrap().1["pairing"], Value::Null);
        assert!(!events::path(r).exists() && devices::pair(r, secret, "x").is_err());
        assert_eq!(api.post("/api/remote/config", &on).unwrap().0, 200);
        assert!(events::read_after(r, &old).unwrap().reset && devices::pair(r, secret, "x").is_err());
        assert_eq!(std::fs::read_dir(r.join("state/backups")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("remote-")).count(), 2);
        // A file broken by hand is reported and off.
        std::fs::write(config::path(r), "{").unwrap();
        let v = api.get("/api/remote", &[]).unwrap().1;
        assert!(v["config"]["enabled"] == false && v["config_error"].is_string() && v.get("base_url").is_none());
        for p in ["/api/remote/me", "/api/remote/events", "/api/remote/pair"] { assert_eq!((api.get(p, &[]).unwrap().0, api.post(p, &json!({})).unwrap().0), (404, 404), "{p}"); }
    }

    #[test]
    fn devices_are_listed_without_hashes_and_revoked() {
        let root = enabled_root();
        let r = root.path();
        let mut api = Api::new(r);
        let (d, token) = paired(r, &[]);
        let v = api.get("/api/remote", &[]).unwrap().1;
        assert_eq!((&v["devices"][0]["id"], &v["devices"][0]["expired"]), (&json!(d.id), &json!(false)));
        assert!(!v.to_string().contains("sha256") && !v.to_string().contains(&util::sha256(&token, 64)));
        assert_eq!(api.post("/api/remote/devices/revoke", &json!({"id": d.id})).unwrap().0, 200);
        assert_eq!(api.post("/api/remote/devices/revoke", &json!({"id": d.id})).unwrap().1["code"], "remote_device_not_found");
        assert!(devices::authenticate(r, &token).is_none());
    }

    #[test]
    fn the_audit_file_rotates_and_hides_unknown_paths() {
        let root = util::test_root();
        let (r, file) = (root.path(), root.path().join("state/remote/audit.jsonl"));
        audit(r, "dev_1", "POST", "/api/todos/add", 200);
        audit(r, "dev_1", "POST", "/zrt_oops", 404);
        let rows = util::jsonl(&file);
        assert_eq!((rows.len(), &rows[0]["path"], &rows[1]["path"], &rows[0]["status"]), (2, &json!("/api/todos/add"), &json!("(other)"), &json!(200)));
        std::fs::File::options().write(true).open(&file).unwrap().set_len(MAX_AUDIT_BYTES + 1).unwrap();
        audit(r, "dev_1", "POST", "/api/todos/add", 200);
        assert_eq!((util::jsonl(&file).len(), std::fs::metadata(r.join("state/remote/audit.jsonl.1")).unwrap().len()), (1, MAX_AUDIT_BYTES + 1));
    }

    #[test]
    fn waiting_tool_approvals_are_announced_and_settled() {
        use crate::chat_permissions::{Broker, ChatEventSink};
        use std::sync::Arc;
        struct Sink;
        impl ChatEventSink for Sink {
            fn send(&self, _: &str, _: Value) -> bool { true }
            fn is_closed(&self) -> bool { false }
            fn permission_url(&self) -> Option<String> { None }
        }
        let root = enabled_root();
        let r = root.path();
        let broker = Arc::new(Broker::new(Duration::from_millis(1500)));
        let guard = broker.register_run("s1", Some(Arc::new(Sink)), &[], &[]).announce_in(r, "personal");
        let quiet = broker.register_run("s1", None, &[], &[]).announce_in(r, "personal");
        let ask = |nonce: &str, id: &str| broker.request(&json!({"nonce": nonce, "session": "s1", "tool_name": "Bash", "input": {"command": "echo MARKER"}, "tool_use_id": id}));
        assert_eq!(ask(&quiet.nonce, "q")["behavior"], "deny");
        assert!(!events::path(r).exists(), "a run nobody can answer is not announced");
        let start = events::read_after(r, "").unwrap().cursor;
        std::thread::scope(|sc| {
            let h = sc.spawn(|| ask(&guard.nonce, "a"));
            let id = (0..100).find_map(|_| { std::thread::sleep(Duration::from_millis(10)); events::read_after(r, &start).unwrap().events.first().map(|e| e.ref_id.clone()) }).unwrap();
            let waiting = broker.list_pending(r);
            assert_eq!((waiting.as_array().unwrap().len(), &waiting[0]["request_id"], &waiting[0]["session_id"], &waiting[0]["domain"], &waiting[0]["full_input"]), (1, &json!(id), &json!("s1"), &json!("personal"), &json!("echo MARKER")));
            assert!(waiting[0]["expires_in_seconds"].as_u64().unwrap() <= 1 && !waiting.to_string().contains(&guard.nonce), "the time left, not the full time; the run's nonce stays inside");
            assert_eq!(broker.list_pending(Path::new("/elsewhere")), json!([]));
            assert_eq!(broker.decide(&json!({"session_id": "s1", "request_id": id, "decision": "allow_session"})).0, 200);
            assert_eq!(broker.list_pending(r), json!([]), "decided");
            assert_eq!(h.join().unwrap()["behavior"], "allow");
        });
        assert_eq!(ask(&guard.nonce, "b")["behavior"], "allow", "a session rule asks nobody");
        broker.request(&json!({"nonce": guard.nonce, "session": "s1", "tool_name": "Read", "input": {}, "tool_use_id": "c"}));
        let rows = events::read_after(r, &start).unwrap().events;
        let brief: Vec<_> = rows.iter().map(|e| (e.kind.as_str(), e.resolves.as_deref(), e.domain.as_str(), e.session_id.as_deref())).collect();
        let (asked, done) = (("chat_permission", None, "personal", Some("s1")), ("resolved", Some("chat_permission"), "personal", Some("s1")));
        assert_eq!(brief, [asked, done, asked, done], "decided, then timed out");
        assert!(rows[0].ref_id == rows[1].ref_id && rows[2].ref_id == rows[3].ref_id && !util::read_text(&events::path(r)).unwrap().contains("MARKER"));
    }
}
