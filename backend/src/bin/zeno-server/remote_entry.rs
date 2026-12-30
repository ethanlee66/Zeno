//! The ways in, and what each demands of a request before anything else is looked at.
use super::*;
use std::{collections::HashMap, net::{IpAddr, Ipv6Addr}};

/// A public entry point (Funnel, Cloudflare) is out of scope for the private network's port.
const PUBLIC_ENTRY_HEADERS: [&str; 3] = ["tailscale-funnel-request", "cf-ray", "cf-connecting-ip"];
const FAILURE_WINDOW: Duration = Duration::from_secs(60);
const MAX_FAILURES: u32 = 30;
/// Beyond this many addresses within a window new ones are no longer counted; the secrets themselves cannot be guessed.
const MAX_ADDRESSES: usize = 4096;

/// Where a connection came in. `Lan`: this computer's end of it, and the phone's.
#[derive(Clone, Copy)]
pub(super) enum Entry { Remote, Lan { own: SocketAddr, peer: IpAddr }, Tunnel }
impl Entry {
    pub(super) fn channel(self) -> Channel {
        match self { Self::Remote => Channel::Remote, Self::Lan { .. } => Channel::Lan, Self::Tunnel => Channel::Tunnel }
    }

    /// Whether the request may go on, and the caller's address where it is known.
    pub(super) fn admit(self, headers: &HeaderMap, cfg: &RemoteConfig) -> Result<Option<IpAddr>, Response> {
        if [header::HOST, header::AUTHORIZATION, header::CONTENT_TYPE, header::ORIGIN].iter().any(|n| headers.get_all(n).iter().count() > 1) {
            return Err(error(400, "duplicate request header"));
        }
        let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
        let host_ok = match self {
            Self::Remote => cfg.allowed_hosts.iter().any(|h| remote_config::same_host(h, host)),
            // Directly over the LAN a phone asks for the very address it reached.
            Self::Lan { own, .. } => host == own.to_string(),
            Self::Tunnel => remote_config::same_host(&cfg.tunnel.host, host),
        };
        if !host_ok { return Err(json_response(403, json!({"ok": false, "code": "forbidden_host", "error": "forbidden host"}))); }
        // No browser client exists, so there is no origin to trust.
        if headers.contains_key(header::ORIGIN) { return Err(error(403, "forbidden origin")); }
        let refuse = |names: &[&str]| if names.iter().any(|h| headers.contains_key(*h)) {
            Err(json_response(403, json!({"ok": false, "code": "forbidden_public", "error": "public entry points are not accepted"})))
        } else { Ok(()) };
        match self {
            Self::Remote => refuse(&PUBLIC_ENTRY_HEADERS).map(|()| None),
            // Nothing may stand in between.
            Self::Lan { peer, .. } => refuse(&FORWARDING_HEADERS).map(|()| Some(peer)),
            Self::Tunnel => tunnel_caller(headers, cfg.tunnel.provider).map(Some)
                .ok_or_else(|| json_response(403, json!({"ok": false, "code": "forbidden_tunnel", "error": "the caller's address is missing"}))),
        }
    }
}

/// The caller as named by the one who ends TLS in front of us. Never from `X-Forwarded-For`, which the caller can start.
fn tunnel_caller(headers: &HeaderMap, provider: TunnelProvider) -> Option<IpAddr> {
    let name = match provider { TunnelProvider::Cloudflare => "cf-connecting-ip", TunnelProvider::SelfHostedProxy => "x-real-ip" };
    let mut values = headers.get_all(name).iter();
    let (value, None) = (values.next()?, values.next()) else { return None };
    value.to_str().ok()?.trim().parse().ok()
}

/// Refused secrets and tokens, and failed handshakes, per address within the current window.
pub(super) struct Failures(Mutex<(Instant, HashMap<IpAddr, u32>)>);
impl Default for Failures {
    fn default() -> Self { Self(Mutex::new((Instant::now(), HashMap::new()))) }
}
impl Failures {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<IpAddr, u32>) -> T) -> T {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.0.elapsed() >= FAILURE_WINDOW { *state = (Instant::now(), HashMap::new()); }
        f(&mut state.1)
    }
    pub(super) fn add(&self, ip: IpAddr) {
        let ip = network(ip);
        self.with(|m| if m.len() < MAX_ADDRESSES || m.contains_key(&ip) { *m.entry(ip).or_default() += 1; });
    }
    pub(super) fn too_many(&self, ip: IpAddr) -> bool { self.with(|m| m.get(&network(ip)).is_some_and(|n| *n >= MAX_FAILURES)) }
}

/// An IPv6 connection usually owns a whole /64, so its addresses count as one.
fn network(ip: IpAddr) -> IpAddr {
    match ip { IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) >> 64 << 64)), v4 => v4 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::{json_of, raw, test_app};
    use zeno::{base::util, server::remote::policy::Scope};

    const HOST: &str = "zeno.example.com";

    fn set_tunnel(root: &std::path::Path, enabled: bool, provider: &str) {
        util::write_json(&remote_config::path(root), &json!({"tunnel": {"enabled": enabled, "provider": provider, "port": 3725, "host": HOST}})).unwrap();
    }

    #[tokio::test]
    async fn the_tunnel_needs_the_callers_address_and_opens_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        util::write_json(&r.join("config/domains.json"), &json!({"version": 1, "domains": [{"id": "personal", "label": "Personal", "is_default": true}]})).unwrap();
        set_tunnel(r, true, "cloudflare");
        let (_stop, stopped) = watch::channel(false);
        let remote = RemoteApp::new(test_app(r), Entry::Tunnel, Arc::default(), stopped);
        let (_, token) = devices::pair(r, &devices::offer(r, &Scope::ALL).unwrap(), "Phone").unwrap();
        let auth = format!("Bearer {token}");
        let send = |m: Method, path: &str, extra: &[(&str, &str)], body: &str| {
            let base = [("host", HOST), ("authorization", auth.as_str()), ("content-type", "application/json")];
            // A later header of the same name stands in for the usual one.
            let headers: Vec<_> = base.iter().filter(|(k, _)| !extra.iter().any(|(n, _)| n == k)).chain(extra).copied().collect();
            handle(State(remote.clone()), raw(m, path, &headers, body))
        };
        let from = ("cf-connecting-ip", "203.0.113.10");
        let me = "/api/remote/me";

        assert_eq!(send(Method::GET, me, &[from, ("x-forwarded-for", "127.0.0.1")], "").await.status(), 200);
        for (extra, code) in [
            (vec![], "forbidden_tunnel"), (vec![("x-real-ip", "203.0.113.10")], "forbidden_tunnel"), (vec![("cf-connecting-ip", "nobody")], "forbidden_tunnel"),
            (vec![from, from], "forbidden_tunnel"), (vec![from, ("host", "127.0.0.1:3725")], "forbidden_host"), (vec![from, ("host", "pc.example.ts.net")], "forbidden_host"),
        ] { assert_eq!(json_of(send(Method::GET, me, &extra, "").await, 403).await["code"], code, "{extra:?}"); }
        assert_eq!(send(Method::GET, me, &[from, ("origin", "https://zeno.example.com")], "").await.status(), 403);
        for path in ["/", "/mcp", "/api/config", "/api/remote", "/api/remote/tailscale"] { assert_eq!(send(Method::GET, path, &[from], "").await.status(), 404, "{path}"); }

        assert_eq!(send(Method::POST, "/api/todos/add", &[from], r#"{"domain":"personal","text":"On the way","priority":"P1"}"#).await.status(), 200);
        assert_eq!(util::jsonl(&r.join("state/remote/audit.jsonl")).last().unwrap()["channel"], "tunnel");

        // Whoever keeps failing has to wait, whatever they send; others do not notice.
        let stranger = ("cf-connecting-ip", "198.51.100.7");
        for _ in 0..MAX_FAILURES { assert_eq!(send(Method::GET, me, &[stranger, ("authorization", "Bearer zrt_no")], "").await.status(), 401); }
        let refused = send(Method::GET, me, &[stranger], "").await;
        assert!(refused.status() == 429 && refused.headers().contains_key(header::RETRY_AFTER));
        assert_eq!(send(Method::GET, me, &[from], "").await.status(), 200);

        set_tunnel(r, true, "self_hosted_proxy");
        assert_eq!(send(Method::GET, me, &[from], "").await.status(), 403);
        assert_eq!(send(Method::GET, me, &[("x-real-ip", "2001:db8::1")], "").await.status(), 200);
        set_tunnel(r, false, "cloudflare");
        assert_eq!(send(Method::GET, me, &[from], "").await.status(), 404);
    }

    #[test]
    fn an_address_with_many_failures_has_to_wait() {
        let failures = Failures::default();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for _ in 0..MAX_FAILURES { assert!(!failures.too_many(ip("10.0.0.1"))); failures.add(ip("10.0.0.1")); }
        assert!(failures.too_many(ip("10.0.0.1")) && !failures.too_many(ip("10.0.0.2")));
        for n in 0..MAX_FAILURES { failures.add(ip(&format!("2001:db8:1:2::{n:x}"))); }
        assert!(failures.too_many(ip("2001:db8:1:2:ffff::1")) && !failures.too_many(ip("2001:db8:1:3::1")));
        failures.0.lock().unwrap().0 -= FAILURE_WINDOW;
        assert!(!failures.too_many(ip("10.0.0.1")));
    }
}
