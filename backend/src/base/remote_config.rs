//! `config/remote.json`: which of the remote listeners run, on which ports, and for which host names.
use crate::base::util::{self, Result};
use serde::{Deserialize, Serialize};
use std::{net::Ipv4Addr, path::{Path, PathBuf}, sync::atomic::{AtomicU16, Ordering}};

pub const DEFAULT_PORT: u16 = 3723;
pub const DEFAULT_LAN_PORT: u16 = 3724;
pub const DEFAULT_TUNNEL_PORT: u16 = 3725;
const DEFAULT_CONSOLE_PORT: u16 = 3721;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanConfig {
    pub enabled: bool,
    pub port: u16,
    /// The address for the pairing code; empty: chosen automatically. The listener is open on all of them.
    pub host: String,
}
impl Default for LanConfig {
    fn default() -> Self { Self { enabled: false, port: DEFAULT_LAN_PORT, host: String::new() } }
}

/// Who ends TLS in front of the tunnel port, and so which header names the caller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelProvider { #[default] Cloudflare, SelfHostedProxy }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunnelConfig {
    pub enabled: bool,
    pub provider: TunnelProvider,
    pub port: u16,
    /// The public name phones ask for.
    pub host: String,
}
impl Default for TunnelConfig {
    fn default() -> Self { Self { enabled: false, provider: TunnelProvider::default(), port: DEFAULT_TUNNEL_PORT, host: String::new() } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteConfig {
    pub enabled: bool,
    pub port: u16,
    pub allowed_hosts: Vec<String>,
    pub lan: LanConfig,
    pub tunnel: TunnelConfig,
}
impl Default for RemoteConfig {
    fn default() -> Self { Self { enabled: false, port: DEFAULT_PORT, allowed_hosts: vec![], lan: LanConfig::default(), tunnel: TunnelConfig::default() } }
}
impl RemoteConfig {
    pub fn on(&self, channel: Channel) -> bool {
        match channel { Channel::Remote => self.enabled, Channel::Lan => self.lan.enabled, Channel::Tunnel => self.tunnel.enabled }
    }
    pub fn any_enabled(&self) -> bool { self.enabled || self.lan.enabled || self.tunnel.enabled }
}

/// Why a config was refused: `code` is the stable machine code and the catalog key (`err.<code>`).
#[derive(Debug, PartialEq)]
pub struct Invalid { pub code: &'static str, pub value: String }

static CONSOLE_PORT: AtomicU16 = AtomicU16::new(0);
/// The port this process serves the console on; other processes leave it unknown.
pub fn set_console_port(port: u16) { CONSOLE_PORT.store(port, Ordering::Relaxed); }
fn console_port() -> u16 { match CONSOLE_PORT.load(Ordering::Relaxed) { 0 => DEFAULT_CONSOLE_PORT, p => p } }

pub fn path(root: &Path) -> PathBuf { root.join("config/remote.json") }

/// The stored settings before validation (missing file → defaults), so the console can show what needs fixing.
pub(crate) fn read_raw(root: &Path) -> Result<RemoteConfig> {
    let malformed = |e: String| crate::base::i18n::t(root, "err.remote_config_malformed", &[("error", &e)]);
    match util::read_json_opt(&path(root)).map_err(malformed)? {
        None => Ok(RemoteConfig::default()),
        Some(v) if v.is_object() => serde_json::from_value(v).map_err(|e| malformed(e.to_string())),
        Some(_) => Err(malformed("not a JSON object".into())),
    }
}

/// The validated settings. Every caller treats an error as "remote access is off".
pub fn load(root: &Path) -> Result<RemoteConfig> {
    validate(root, read_raw(root)?).map_err(|e| crate::base::i18n::t(root, &format!("err.{}", e.code), &[("value", &e.value)]))
}
/// Whether phones can get in at all.
pub fn enabled(root: &Path) -> bool { load(root).is_ok_and(|c| c.any_enabled()) }

/// `host` or `host:port` in its stored form; `None` unless it is a public-style DNS name.
fn normalize_host(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let (name, port) = match lower.split_once(':') { Some((n, p)) => (n, Some(p)), None => (lower.as_str(), None) };
    if let Some(p) = port && (p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().ok().is_none_or(|n| n == 0)) { return None; }
    let name = name.strip_suffix('.').unwrap_or(name);
    let labels: Vec<&str> = name.split('.').collect();
    let label_ok = |l: &&str| (1..=63).contains(&l.len()) && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if labels.len() < 2 || name.len() > 253 || !labels.iter().all(label_ok) { return None; }
    // A numeric (or hex) last label makes it an IPv4 address in every URL parser.
    let last = labels[labels.len() - 1];
    if last.bytes().all(|b| b.is_ascii_digit()) || last.strip_prefix("0x").is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) { return None; }
    if last == "localhost" || last == "localdomain" { return None; }
    Some(port.map_or_else(|| name.to_string(), |p| format!("{name}:{p}")))
}

pub fn validate(root: &Path, mut cfg: RemoteConfig) -> std::result::Result<RemoteConfig, Invalid> {
    let mut hosts: Vec<String> = vec![];
    for raw in &cfg.allowed_hosts {
        let host = normalize_host(raw).ok_or_else(|| Invalid { code: "remote_host_invalid", value: util::clip(raw, 80) })?;
        if !hosts.contains(&host) { hosts.push(host); }
    }
    cfg.allowed_hosts = hosts;
    if !cfg.lan.host.is_empty() {
        cfg.lan.host = normalize_ip(&cfg.lan.host).ok_or_else(|| Invalid { code: "remote_lan_host_invalid", value: util::clip(cfg.lan.host.trim(), 80) })?;
    }
    if !cfg.tunnel.host.is_empty() {
        // These names never lead here over the internet.
        cfg.tunnel.host = normalize_host(&cfg.tunnel.host).filter(|h| ![".ts.net", ".local"].iter().any(|end| h.split(':').next().is_some_and(|n| n.ends_with(end))))
            .ok_or_else(|| Invalid { code: "remote_tunnel_host_invalid", value: util::clip(cfg.tunnel.host.trim(), 80) })?;
    }
    let hooks_port = crate::base::hooks_config::listener_port(root);
    if cfg.enabled {
        let invalid = |code| Err(Invalid { code, value: cfg.port.to_string() });
        if cfg.port < 1024 { return invalid("remote_port_invalid"); }
        if cfg.port == console_port() || hooks_port == Some(cfg.port) { return invalid("remote_port_conflict"); }
        if cfg.allowed_hosts.is_empty() { return invalid("remote_hosts_required"); }
    }
    if cfg.lan.enabled {
        let invalid = |code| Err(Invalid { code, value: cfg.lan.port.to_string() });
        if cfg.lan.port < 1024 { return invalid("remote_lan_port_invalid"); }
        if cfg.lan.port == console_port() || hooks_port == Some(cfg.lan.port) || cfg.lan.port == cfg.port {
            return invalid("remote_lan_port_conflict");
        }
    }
    if cfg.tunnel.enabled {
        let invalid = |code| Err(Invalid { code, value: cfg.tunnel.port.to_string() });
        if cfg.tunnel.port < 1024 { return invalid("remote_tunnel_port_invalid"); }
        if [console_port(), cfg.port, cfg.lan.port].contains(&cfg.tunnel.port) || hooks_port == Some(cfg.tunnel.port) { return invalid("remote_tunnel_port_conflict"); }
        if cfg.tunnel.host.is_empty() { return invalid("remote_tunnel_host_required"); }
    }
    Ok(cfg)
}

/// Whether a `Host` header names `host`, one of the validated names here. Loopback names are never among those.
pub fn same_host(host: &str, host_header: &str) -> bool {
    let asked = host_header.to_ascii_lowercase();
    !host.is_empty() && (asked == host || asked.strip_suffix(":443") == Some(host))
}
/// The HTTPS address phones use (empty without a host).
pub fn base_url(cfg: &RemoteConfig) -> String { cfg.allowed_hosts.first().map(|h| format!("https://{h}")).unwrap_or_default() }

/// The ways a phone gets in: over a private network that forwards to the loopback port, directly in the same LAN, or over a public address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel { Remote, Lan, Tunnel }

impl Channel {
    pub fn name(self) -> &'static str { match self { Self::Remote => "remote", Self::Lan => "lan", Self::Tunnel => "tunnel" } }
}

/// A plain private IPv4 address in its usual form.
pub fn normalize_ip(raw: &str) -> Option<String> {
    raw.trim().parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private).map(|ip| ip.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg(port: u16, hosts: &[&str]) -> RemoteConfig {
        RemoteConfig { enabled: true, port, allowed_hosts: hosts.iter().map(|h| (*h).into()).collect(), ..RemoteConfig::default() }
    }

    #[test]
    fn hosts_are_normalized_dns_names_only() {
        for (raw, want) in [(" My-PC.Example.ts.net. ", "my-pc.example.ts.net"), ("a.b:8443", "a.b:8443"), ("a.b.:443", "a.b:443"), ("1a.example", "1a.example")] {
            assert_eq!(normalize_host(raw).as_deref(), Some(want), "{raw}");
        }
        for raw in ["", "pc", "https://a.b", "a.b/x", "*.a.b", "a..b", "-a.b", "a-.b", "a_b.c", "a.b:", "a.b:0", "a.b:70000", "a.b:+1", "a.b:1:2", "user@a.b", "a b.c", "机.example",
            "localhost", "app.localhost", "localhost.localdomain", "127.0.0.1", "127.1", "100.64.1.2", "1.0x7f", "[::1]", "::1", "fd7a:115c::1"] {
            assert_eq!(normalize_host(raw), None, "{raw}");
        }
    }

    #[test]
    fn validation_and_host_matching() {
        let root = util::test_root();
        let code = |c| validate(root.path(), c).unwrap_err().code;
        assert_eq!((code(cfg(80, &["a.b"])), code(cfg(3721, &["a.b"])), code(cfg(3723, &[])), code(cfg(3723, &["x"]))),
            ("remote_port_invalid", "remote_port_conflict", "remote_hosts_required", "remote_host_invalid"));
        assert_eq!(code(RemoteConfig { enabled: false, ..cfg(3723, &["127.0.0.1"]) }), "remote_host_invalid");
        assert!(validate(root.path(), RemoteConfig { enabled: false, ..cfg(80, &[]) }).is_ok());
        util::write_json(&root.path().join("config/hooks.json"), &json!({"listener": {"port": 3723}})).unwrap();
        assert_eq!(code(cfg(3723, &["a.b"])), "remote_port_conflict");
        let c = validate(root.path(), cfg(3725, &["PC.example", "pc.example", "b.example:8443"])).unwrap();
        assert_eq!((c.allowed_hosts.len(), base_url(&c).as_str()), (2, "https://pc.example"));
        let host_ok = |asked: &str| c.allowed_hosts.iter().any(|h| same_host(h, asked));
        for ok in ["pc.example", "PC.example:443", "b.example:8443"] { assert!(host_ok(ok), "{ok}"); }
        for bad in ["", "pc.example:3725", "pc.example.", "b.example", "x.pc.example", "127.0.0.1", "localhost:3725", "[::1]"] { assert!(!host_ok(bad), "{bad}"); }
        // Without the private network no host name is needed.
        let lan = |enabled, port, host: &str| RemoteConfig { lan: LanConfig { enabled, port, host: host.into() }, ..RemoteConfig::default() };
        let validated = validate(root.path(), lan(true, 3724, " 192.168.1.23 ")).unwrap();
        assert!(validated.lan.host == "192.168.1.23" && validated.any_enabled());
        assert_eq!(code(lan(true, 80, "")), "remote_lan_port_invalid");
        for taken in [3721, 3723] { assert_eq!(code(lan(true, taken, "")), "remote_lan_port_conflict"); }
        for (enabled, host) in [(false, "8.8.8.8"), (true, "100.64.0.1")] { assert_eq!(code(lan(enabled, 3724, host)), "remote_lan_host_invalid"); }
        let tunnel = |port, host: &str| RemoteConfig { tunnel: TunnelConfig { enabled: true, port, host: host.into(), ..TunnelConfig::default() }, ..RemoteConfig::default() };
        assert_eq!(validate(root.path(), tunnel(3725, "Zeno.Example.com.")).unwrap().tunnel.host, "zeno.example.com");
        for taken in [3721, 3723, 3724] { assert_eq!(code(tunnel(taken, "a.b")), "remote_tunnel_port_conflict"); }
        for bad in ["pc.example.ts.net", "pc.example.ts.net:8443", "mac.local", "1.2.3.4", "*.a.b"] { assert_eq!(code(tunnel(3725, bad)), "remote_tunnel_host_invalid", "{bad}"); }
        assert_eq!((code(tunnel(3725, "")), code(tunnel(80, "a.b"))), ("remote_tunnel_host_required", "remote_tunnel_port_invalid"));
    }

    #[test]
    fn a_missing_file_is_off_and_a_bad_one_fails_closed() {
        let root = util::test_root();
        let r = root.path();
        assert_eq!(load(r).unwrap(), RemoteConfig::default());
        for text in ["{", "[]", "[true, 3724, [\"a.b\"]]", r#"{"enabled": "yes"}"#, r#"{"enabled": true, "port": 99999, "allowed_hosts": ["a.b"]}"#, r#"{"enabled": true}"#] {
            util::atomic_write(&path(r), text.as_bytes()).unwrap();
            assert!(load(r).is_err() && !enabled(r), "{text}");
        }
        let example: RemoteConfig = serde_json::from_str(include_str!("../../../config/remote.example.json")).unwrap();
        assert!(!example.enabled && !example.lan.enabled && !example.tunnel.enabled && validate(r, RemoteConfig { enabled: true, ..example }).is_ok());
    }
}
