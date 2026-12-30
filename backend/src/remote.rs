//! Remote access for paired devices (design remote-access.md): settings, devices, attention events, chat messages and
//! the route policy, plus the management endpoints of the console port. The listener itself is `bin/zeno-server/remote.rs`.
//! Tokens and pairing secrets are returned once by the call that creates them and never logged or stored.
pub mod chat;
pub mod check;
pub mod config;
pub mod devices;
pub mod events;
pub mod lan;
pub mod policy;
pub mod tailscale;
pub mod tls;

use crate::{http::{Http, error_code, error_tr}, util::{self, Lock, Result, s}};
use config::{LanConfig, RemoteConfig};
use policy::Scope;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

const CONFIG_LOCK: &str = "remote-config.lock";
const MAX_AUDIT_BYTES: u64 = 5 * 1024 * 1024;
/// Audit lines per minute for requests of no known device, so a flood cannot push the real history out.
const MAX_ANONYMOUS_AUDITS: u32 = 20;

/// The ways a phone gets in: over a private network that forwards to the loopback port, directly in the same LAN, or over a public address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel { Remote, Lan, Tunnel }
impl Channel {
    pub fn name(self) -> &'static str { match self { Self::Remote => "remote", Self::Lan => "lan", Self::Tunnel => "tunnel" } }
}

/// What the listener supervisor of this process last reported.
#[derive(Clone, Default)]
pub struct Listener { pub port: Option<u16>, pub error: Option<String> }
impl Listener {
    fn view(self) -> Value {
        let mut out = json!({"listening": self.port.is_some(), "port": self.port});
        if let Some(e) = self.error { out["error"] = json!(e); }
        out
    }
}
static LISTENERS: LazyLock<Mutex<HashMap<(PathBuf, Channel), Listener>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
pub fn set_listener(root: &Path, channel: Channel, state: Listener) { LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).insert((root.into(), channel), state); }
fn listener(root: &Path, channel: Channel) -> Listener { LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).get(&(root.into(), channel)).cloned().unwrap_or_default() }

/// Where to download the phone app: known to release builds, and to the desktop app's children through `ZENO_UPDATE_REPO`.
fn apk_release_url() -> Option<String> {
    let repo = std::env::var("ZENO_UPDATE_REPO").ok().or_else(|| option_env!("ZENO_RELEASE_REPO").map(Into::into))?;
    let (owner, name) = repo.trim().split_once('/')?;
    let ok = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    (ok(owner) && ok(name)).then(|| format!("https://github.com/{owner}/{name}/releases/latest"))
}

/// Remote access is off (setting, or a config that no longer validates): no pairing, and older cursors must reset.
pub fn on_disabled(root: &Path) {
    devices::cancel_offer(root);
    if events::path(root).exists() && let Err(e) = events::clear(root) { crate::events::log_error(root, &format!("remote events not cleared: {e}")); }
}

/// One line per remote write in `state/remote/audit.jsonl`: who, which endpoint, channel, outcome. Never the query or body, and
/// a path outside the allowlist is not copied (a confused client may have put anything in it).
pub fn audit(root: &Path, channel: Channel, device_id: &str, method: &str, path: &str, status: u16) {
    static STATE: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if device_id.is_empty() {
        let (since, n) = state.filter(|(at, _)| at.elapsed() < Duration::from_secs(60)).unwrap_or((Instant::now(), 0));
        *state = Some((since, n + 1));
        if n >= MAX_ANONYMOUS_AUDITS { return; }
    }
    let known = path == "/api/remote/pair" || policy::required_scope(method, path).is_some();
    let row = json!({
        "ts": util::iso_now(),
        "device_id": device_id,
        "channel": channel.name(),
        "method": method,
        "path": if known { path } else { "(other)" },
        "status": status
    });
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

/// What the console shows about direct connections in the LAN.
fn lan_view(root: &Path, cfg: &LanConfig) -> Value {
    let candidates = lan::candidates();
    let mut out = listener(root, Channel::Lan).view();
    out["address"] = json!(lan::address(&cfg.host, &candidates));
    out["candidates"] = json!(candidates);
    match tls::Identity::load(root) {
        Ok(id) => out["fingerprint"] = json!(id.map(|i| i.fingerprint())),
        Err(e) => out["error"] = json!(e),
    }
    out
}

pub fn status_api(root: &Path) -> Result<Http> {
    let valid = config::load(root);
    let cfg = valid.clone().or_else(|_| config::read_raw(root)).unwrap_or_default();
    let mut out = json!({
        "ok": true, "listener": listener(root, Channel::Remote).view(), "lan": lan_view(root, &cfg.lan), "tunnel": listener(root, Channel::Tunnel).view(), "config": cfg,
        "devices": [],
        "pairing": devices::pending_offer(root).map(|(secs, scopes)| json!({"expires_in_seconds": secs, "scopes": scopes})),
    });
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

/// One part of the settings as sent, or as `stored` when it was not.
fn part<T: DeserializeOwned>(body: &Value, name: &str, stored: T, bad_port: &'static str) -> std::result::Result<T, config::Invalid> {
    let Some(v) = body.get(name) else { return Ok(stored) };
    if v["port"].as_u64().is_some_and(|p| p > u16::MAX.into()) { return Err(config::Invalid { code: bad_port, value: s(&v["port"]) }); }
    serde_json::from_value(v.clone()).ok().filter(|_| v.is_object()).ok_or_else(|| config::Invalid { code: "remote_config_object", value: String::new() })
}

/// `POST /api/remote/config {enabled, port, allowed_hosts, lan?, tunnel?}`; the listeners follow within seconds, without a restart.
pub fn save_config_api(root: &Path, body: &Value) -> Result<Http> {
    let hosts = body["allowed_hosts"].as_array().and_then(|a| a.iter().map(|h| h.as_str().map(str::to_string)).collect::<Option<Vec<_>>>());
    let (Some(enabled), Some(allowed_hosts), true) = (body["enabled"].as_bool(), hosts, body["port"].is_number()) else { return Ok(error_tr(root, 400, "remote_config_object", &[])) };
    let Some(port) = body["port"].as_u64().and_then(|p| u16::try_from(p).ok()) else { return Ok(error_tr(root, 400, "remote_port_invalid", &[("value", &s(&body["port"]))])) };
    let stored = config::read_raw(root).unwrap_or_default();
    let valid = part(body, "lan", stored.lan, "remote_lan_port_invalid").and_then(|lan| {
        let tunnel = part(body, "tunnel", stored.tunnel, "remote_tunnel_port_invalid")?;
        config::validate(root, RemoteConfig { enabled, port, allowed_hosts, lan, tunnel })
    });
    let cfg = match valid { Ok(c) => c, Err(e) => return Ok(error_tr(root, 400, e.code, &[("value", &e.value)])) };
    {
        let _lock = Lock::acquire(root, CONFIG_LOCK)?;
        let path = config::path(root);
        if let Ok(bytes) = util::read(&path) && !bytes.is_empty() { let _ = util::backup(root, "remote", &bytes); }
        util::write_typed(&path, &cfg)?;
        if !cfg.any_enabled() { on_disabled(root); }
    }
    status_api(root)
}

/// `POST /api/remote/lan/rotate-key {revoke_devices?}`: every phone has to scan a new code to use the LAN again.
pub fn rotate_lan_key_api(root: &Path, body: &Value) -> Result<Http> {
    let _lock = Lock::acquire(root, CONFIG_LOCK)?;
    if let Err(e) = tls::Identity::rotate(root) {
        crate::events::log_error(root, &e);
        return Ok(error_tr(root, 500, "remote_lan_key_failed", &[]));
    }
    // An open pairing code holds the old key.
    devices::cancel_offer(root);
    if body["revoke_devices"] == true && let Err(e) = devices::revoke_all(root) {
        crate::events::log_error(root, &format!("remote devices not revoked: {e}"));
        return Ok(error_tr(root, 500, "remote_devices_unreadable", &[]));
    }
    status_api(root)
}

/// `u`: address behind the private network. `t`: public address. `l`, `p`, `lh`: address, key and `.local` name in the LAN.
fn pair_uri(remote: Option<&str>, tunnel: Option<&str>, lan: Option<(&str, &str)>, secret: &str) -> String {
    const UNRESERVED: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
    let name = lan.and_then(|_| lan::hostname());
    let query: Vec<String> = [("u", remote), ("t", tunnel), ("l", lan.map(|l| l.0)), ("p", lan.map(|l| l.1)), ("lh", name.as_deref())].into_iter()
        .filter_map(|(k, v)| Some(format!("{k}={}", percent_encoding::utf8_percent_encode(v?, UNRESERVED)))).collect();
    format!("zeno://pair?{}#{secret}", query.join("&"))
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
        Ok(c) if c.any_enabled() => c,
        Ok(_) => return Ok(error_tr(root, 400, "remote_disabled", &[])),
        Err(e) => return Ok(error_code(400, "remote_disabled", e)),
    };
    let remote = cfg.enabled.then(|| config::base_url(&cfg));
    let address = if cfg.lan.enabled { lan::address(&cfg.lan.host, &lan::candidates()).map(|ip| format!("https://{ip}:{}", cfg.lan.port)) } else { None };
    let tunnel = cfg.tunnel.enabled.then(|| format!("https://{}", cfg.tunnel.host));
    if remote.is_none() && tunnel.is_none() && address.is_none() { return Ok(error_tr(root, 400, "remote_lan_no_address", &[])); }
    let identity = match address.is_some().then(|| tls::Identity::load_or_create(root)).transpose() {
        Ok(id) => id,
        Err(e) => {
            crate::events::log_error(root, &e);
            return Ok(error_tr(root, 500, "remote_lan_key_failed", &[]));
        }
    };
    // Anyone who sees a code with a public address can use it from anywhere.
    let ttl = if tunnel.is_some() { devices::PUBLIC_OFFER_TTL } else { devices::OFFER_TTL };
    let secret = devices::offer_for(root, &scopes, ttl)?;
    let pin = identity.map(|i| i.pin());
    let uri = pair_uri(remote.as_deref(), tunnel.as_deref(), address.as_deref().zip(pin.as_deref()), &secret);
    Ok((200, json!({"ok": true, "pair_uri": uri, "expires_in_seconds": ttl.as_secs(), "scopes": scopes})))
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
    use crate::api_context::Api;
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
    fn the_pairing_code_names_each_way_that_is_on() {
        let (u, l) = ("https://pc.example.ts.net", ("https://192.168.1.23:3724", "PIN"));
        let (ue, le) = ("u=https%3A%2F%2Fpc.example.ts.net", "l=https%3A%2F%2F192.168.1.23%3A3724&p=PIN");
        let name = lan::hostname().map(|h| format!("&lh={h}")).unwrap_or_default();
        assert_eq!(pair_uri(Some(u), None, None, "s"), format!("zeno://pair?{ue}#s"));
        assert_eq!(pair_uri(None, None, Some(l), "s"), format!("zeno://pair?{le}{name}#s"));
        assert_eq!(pair_uri(Some(u), Some("https://zeno.example.com"), Some(l), "s"), format!("zeno://pair?{ue}&t=https%3A%2F%2Fzeno.example.com&{le}{name}#s"));
    }

    #[test]
    fn a_public_address_can_stand_alone_and_its_code_ends_sooner() {
        let root = util::test_root();
        let mut api = Api::new(root.path());
        let body = |tunnel: Value| json!({"enabled": false, "port": 3723, "allowed_hosts": [], "tunnel": tunnel});
        for (tunnel, code) in [
            (json!([]), "remote_config_object"), (json!({"provider": "other"}), "remote_config_object"), (json!({"enabled": true, "port": 70000}), "remote_tunnel_port_invalid"),
            (json!({"enabled": true}), "remote_tunnel_host_required"), (json!({"enabled": true, "host": "pc.example.ts.net"}), "remote_tunnel_host_invalid"),
        ] { assert_eq!(api.post("/api/remote/config", &body(tunnel.clone())).unwrap().1["code"], code, "{tunnel}"); }
        let v = api.post("/api/remote/config", &body(json!({"enabled": true, "host": "Zeno.example.com"}))).unwrap().1;
        assert_eq!(v["config"]["tunnel"], json!({"enabled": true, "provider": "cloudflare", "port": 3725, "host": "zeno.example.com"}));
        let v = api.post("/api/remote/pairing", &json!({})).unwrap().1;
        assert!(v["pair_uri"].as_str().unwrap().starts_with("zeno://pair?t=https%3A%2F%2Fzeno.example.com#") && v["expires_in_seconds"] == 300, "{v}");
    }

    #[test]
    fn lan_settings_work_without_a_remote_address_and_the_key_can_be_replaced() {
        let root = util::test_root();
        let r = root.path();
        let mut api = Api::new(r);
        let body = |lan: Value| json!({"enabled": false, "port": 3723, "allowed_hosts": [], "lan": lan});
        for (lan, code) in [
            (json!([]), "remote_config_object"), (json!({"enabled": 1}), "remote_config_object"), (json!({"enabled": true, "port": 70000}), "remote_lan_port_invalid"),
            (json!({"enabled": true, "port": 3723}), "remote_lan_port_conflict"), (json!({"enabled": true, "host": "8.8.8.8"}), "remote_lan_host_invalid"),
        ] { assert_eq!(api.post("/api/remote/config", &body(lan.clone())).unwrap().1["code"], code, "{lan}"); }
        let v = api.post("/api/remote/config", &body(json!({"enabled": true}))).unwrap().1;
        assert_eq!((&v["config"]["lan"], &v["lan"]["listening"], &v["lan"]["fingerprint"]), (&json!({"enabled": true, "port": 3724, "host": ""}), &json!(false), &Value::Null));
        // Settings sent without the LAN part leave it alone.
        let v = api.post("/api/remote/config", &json!({"enabled": false, "port": 3723, "allowed_hosts": []})).unwrap().1;
        assert_eq!(v["config"]["lan"]["enabled"], true);

        let (_, token) = paired(r, &[]);
        devices::offer(r, &[]).unwrap();
        let first = api.post("/api/remote/lan/rotate-key", &json!({})).unwrap().1["lan"]["fingerprint"].clone();
        assert!(first.is_string() && devices::pending_offer(r).is_none() && devices::authenticate(r, &token).is_some());
        let second = api.post("/api/remote/lan/rotate-key", &json!({"revoke_devices": true})).unwrap().1["lan"]["fingerprint"].clone();
        assert!(second.is_string() && second != first && devices::authenticate(r, &token).is_none());
        // An address this computer does not have is not put into a code.
        api.post("/api/remote/config", &body(json!({"enabled": true, "host": "10.255.255.254"}))).unwrap();
        assert_eq!(api.post("/api/remote/pairing", &json!({})).unwrap().1["code"], "remote_lan_no_address");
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
        audit(r, Channel::Remote, "dev_1", "POST", "/api/todos/add", 200);
        audit(r, Channel::Remote, "dev_1", "POST", "/zrt_oops", 404);
        let rows = util::jsonl(&file);
        assert_eq!((rows.len(), &rows[0]["path"], &rows[1]["path"], &rows[0]["status"]), (2, &json!("/api/todos/add"), &json!("(other)"), &json!(200)));
        std::fs::File::options().write(true).open(&file).unwrap().set_len(MAX_AUDIT_BYTES + 1).unwrap();
        audit(r, Channel::Remote, "dev_1", "POST", "/api/todos/add", 200);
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
