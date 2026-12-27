//! This computer's addresses in the local network, for the pairing code and for phones that lost track of a changed address.
use serde::Serialize;
use std::{net::{IpAddr, Ipv4Addr}, sync::OnceLock};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LanInterface { pub ip: String, pub interface: String, pub is_virtual: bool }

/// RFC 1918 only: no loopback, link-local or CGNAT (Tailscale) address, no public one.
pub fn is_private(ip: IpAddr) -> bool { matches!(ip, IpAddr::V4(v4) if v4.is_private()) }

/// A plain private IPv4 address in its usual form.
pub fn normalize_ip(raw: &str) -> Option<String> {
    raw.trim().parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private).map(|ip| ip.to_string())
}

fn is_virtual(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "utun", "awdl", "llw", "bridge", "br-", "docker", "veth", "virbr", "vmnet", "vboxnet", "tailscale", "wg", "tun", "tap",
        "zt", "podman", "cni", "flannel", "anpi", "gif", "stf", "ap", "p2p",
    ];
    let name = name.to_ascii_lowercase();
    PREFIXES.iter().any(|p| name.starts_with(p)) || ["vethernet", "hyper-v", "wsl", "tailscale", "virtual"].iter().any(|w| name.contains(w))
}

/// `lo`, `lo0`: a VPN may put private addresses there, but nobody else can reach them.
fn is_loopback(name: &str) -> bool { name.strip_prefix("lo").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())) }

/// The most likely one to reach a phone first.
fn rank(i: &LanInterface) -> (bool, u8, String) {
    let name = i.interface.to_ascii_lowercase();
    let by_name = if matches!(name.as_str(), "en0" | "wlan0" | "wi-fi" | "wifi") { 0 }
        else if name.starts_with("en") || name.starts_with("eth") || name.starts_with("wl") { 1 }
        else { 2 };
    (i.is_virtual, by_name, name)
}

pub fn candidates() -> Vec<LanInterface> {
    let mut out: Vec<LanInterface> = if_addrs::get_if_addrs().unwrap_or_default().into_iter()
        .filter(|i| is_private(i.ip()) && !is_loopback(&i.name))
        .map(|i| LanInterface { ip: i.ip().to_string(), is_virtual: is_virtual(&i.name), interface: i.name })
        .collect();
    out.sort_by_cached_key(rank);
    out
}

/// The address for the pairing code: the chosen one while this computer has it, or the best one when none is chosen.
pub fn address<'a>(chosen: &str, candidates: &'a [LanInterface]) -> Option<&'a str> {
    candidates.iter().find(|c| chosen.is_empty() || c.ip == chosen).map(|c| c.ip.as_str())
}

/// `My-Mac.fritz.box` → `my-mac.local`.
fn mdns_name(raw: &str) -> Option<String> {
    let label = raw.trim().split('.').next()?.to_ascii_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let label = label.trim_matches('-');
    (!label.is_empty() && label.len() <= 63 && label != "localhost").then(|| format!("{label}.local"))
}

/// The name under which a phone can look for this computer after its address changed.
pub fn hostname() -> Option<String> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(unix)]
        {
            let mut buf = [0u8; 256];
            // SAFETY: `gethostname` writes at most `buf.len()` bytes into `buf`.
            if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 { return None; }
            mdns_name(std::str::from_utf8(buf.split(|b| *b == 0).next()?).ok()?)
        }
        #[cfg(not(unix))]
        { mdns_name(&std::env::var("COMPUTERNAME").ok()?) }
    }).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_ipv4_addresses_count() {
        for ok in ["10.0.0.1", "172.16.0.1", "172.31.255.254", " 192.168.1.42 "] { assert_eq!(normalize_ip(ok).as_deref(), Some(ok.trim()), "{ok}"); }
        for bad in ["", "127.0.0.1", "169.254.1.1", "100.64.0.1", "172.32.0.1", "8.8.8.8", "::1", "fd12::1", "192.168.1.10:3724", "https://192.168.1.10", "my-mac.local"] {
            assert_eq!(normalize_ip(bad), None, "{bad}");
            assert!(bad.parse().map_or(true, |ip| !is_private(ip)), "{bad}");
        }
    }

    #[test]
    fn the_wifi_comes_first_and_a_chosen_address_must_exist() {
        let mut all: Vec<_> = [("bridge100", "192.168.64.1"), ("en7", "10.0.0.5"), ("en0", "192.168.1.23")]
            .map(|(name, ip)| LanInterface { ip: ip.into(), interface: name.into(), is_virtual: is_virtual(name) }).into();
        all.sort_by_cached_key(rank);
        assert_eq!(all.iter().map(|i| i.interface.as_str()).collect::<Vec<_>>(), ["en0", "en7", "bridge100"]);
        assert_eq!(address("", &all), Some("192.168.1.23"));
        assert_eq!(address("10.0.0.5", &all), Some("10.0.0.5"));
        assert_eq!(address("10.0.0.6", &all), None);
        assert_eq!(address("", &[]), None);
        assert!(is_loopback("lo0") && is_loopback("lo") && !is_loopback("Local Area Connection") && !is_loopback("en0"));
    }

    #[test]
    fn the_name_is_made_fit_for_the_local_network() {
        for (raw, want) in [("My-MacBook.local.", Some("my-macbook.local")), ("Studio_01", Some("studio-01.local")), ("pc.fritz.box", Some("pc.local")), ("localhost", None), ("", None)] {
            assert_eq!(mdns_name(raw).as_deref(), want, "{raw}");
        }
    }
}
