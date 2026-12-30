//! Whether a phone can reach this computer from outside: asks `https://<saved address>/api/remote/me` the way a phone does
//! (console port only). No target comes from the caller, redirects and proxies are off, and the certificate must be valid.
use super::{listener, tailscale};
use crate::base::{http::Http, i18n, remote_config::{self, Channel}, util::Result};
use serde_json::{Value, json};
use std::{error::Error as StdError, io::Read, net::{IpAddr, SocketAddr}, path::Path, time::Duration};

/// Long enough for the first request after forwarding was set up, which waits for Tailscale to get the certificate.
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY_BYTES: u64 = 16 * 1024;

/// What a public entry in front of the tunnel port says on its own; everything else means the same as over the private network.
fn classify_edge(status: u16, body: &str) -> Option<&'static str> {
    let code = serde_json::from_str::<Value>(body).ok().and_then(|v| Some(v["code"].as_str()?.to_string()));
    match (status, code.as_deref()) {
        (403, Some("forbidden_tunnel")) => Some("tunnel_provider"),
        // Cloudflare answers 520 to 530 when it cannot reach the tunnel or what is behind it.
        (502..=504 | 520..=530, _) => Some("tunnel_not_ready"),
        // Access, a firewall rule or a challenge page.
        (300..=399 | 403, None) => Some("edge_blocked"),
        _ => None,
    }
}

/// A remote listener answers a request without a token with `401 {"ok": false, "code": "unauthorized"}`.
fn classify_reply(status: u16, body: &str) -> std::result::Result<(), &'static str> {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    match (status, body["code"].as_str()) {
        (401, Some("unauthorized")) if body["ok"] == false => Ok(()),
        (403, Some("forbidden_public")) => Err("funnel_rejected"),
        (403, Some("forbidden_host")) => Err("host_mismatch"),
        (502..=504, _) => Err("serve_not_ready"),
        _ => Err("unexpected_response"),
    }
}

/// `chain`: the lowercase error texts without the URL, whose host name could contain any of these words.
fn classify_failure(chain: &str, timed_out: bool, own: bool) -> &'static str {
    let has = |words: &[&str]| words.iter().any(|w| chain.contains(w));
    if timed_out { "timeout" }
    else if has(&["dns error", "failed to lookup address"]) { "dns_failed" }
    else if has(&["certificate", "alert"]) { "tls_error" }
    else if !own || has(&["connection refused"]) { "serve_not_ready" }
    // The address is this computer's own and something is listening, yet the connection was cut.
    else { "proxy_interference" }
}

/// `own_ip`: this computer's tailnet address when `host` is its own name. The name is then not looked up here, because
/// phones resolve it on their own, while Tailscale DNS may be off on this computer or a proxy may answer with a fake address.
fn probe(host: &str, own_ip: Option<IpAddr>) -> std::result::Result<(u16, String), &'static str> {
    let mut client = reqwest::blocking::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(TIMEOUT);
    // reqwest takes the port from the URL.
    if let Some(ip) = own_ip { client = client.resolve(host.split(':').next().unwrap_or(host), SocketAddr::new(ip, 0)); }
    let reply = client.build().and_then(|c| c.get(format!("https://{host}/api/remote/me")).send()).map_err(|e| {
        let (timed_out, e) = (e.is_timeout(), e.without_url());
        let (mut chain, mut cause) = (String::new(), Some(&e as &dyn StdError));
        while let Some(e) = cause {
            chain.push_str(&format!("{e} ").to_ascii_lowercase());
            cause = e.source();
        }
        classify_failure(&chain, timed_out, own_ip.is_some())
    })?;
    let (status, mut body) = (reply.status().as_u16(), vec![]);
    let _ = reply.take(MAX_BODY_BYTES).read_to_end(&mut body);
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

fn check(root: &Path) -> std::result::Result<(), &'static str> {
    let cfg = remote_config::load(root).ok().filter(|c| c.enabled).ok_or("remote_disabled")?;
    if listener(root, Channel::Remote).port != Some(cfg.port) { return Err("listener_not_ready"); }
    let host = &cfg.allowed_hosts[0];
    probe(host, tailscale::own_ip(root, host)).and_then(|(status, body)| classify_reply(status, &body))
}

/// The name is looked up as usual: a proxy on this computer that answers with a fake address also forwards the connection,
/// and whoever answers has to prove the name with a valid certificate.
fn check_tunnel(root: &Path) -> std::result::Result<(), &'static str> {
    let cfg = remote_config::load(root).ok().filter(|c| c.tunnel.enabled).ok_or("remote_disabled")?;
    if listener(root, Channel::Tunnel).port != Some(cfg.tunnel.port) { return Err("listener_not_ready"); }
    let reply = probe(&cfg.tunnel.host, None);
    reply.and_then(|(status, body)| classify_edge(status, &body).map_or_else(|| classify_reply(status, &body), Err)).map_err(tunnel_reason)
}

/// Reasons whose text is about Tailscale, for an address that has nothing to do with it.
fn tunnel_reason(code: &'static str) -> &'static str {
    match code {
        "dns_failed" => "tunnel_dns_failed",
        "tls_error" => "tunnel_tls_error",
        "timeout" | "serve_not_ready" => "tunnel_not_ready",
        "host_mismatch" => "tunnel_host_mismatch",
        "unexpected_response" => "tunnel_unexpected_response",
        other => other,
    }
}

/// `POST /api/remote/check {channel?}`, console port only.
pub fn check_api(root: &Path, body: &Value) -> Result<Http> {
    let result = if body["channel"] == Channel::Tunnel.name() { check_tunnel(root) } else { check(root) };
    Ok((200, match result {
        Ok(()) => json!({"ok": true}),
        Err(code) => json!({"ok": false, "code": code, "error": i18n::t(root, &format!("err.remote_check_{code}"), &[])}),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::util;

    #[test]
    fn only_the_remote_listener_counts_as_reached() {
        assert_eq!(classify_reply(401, r#"{"ok":false,"code":"unauthorized","error":"..."}"#), Ok(()));
        for (status, body, want) in [
            (401, r#"{"ok":false,"code":"other"}"#, "unexpected_response"), (401, "<html>Proxy Auth</html>", "unexpected_response"),
            (403, r#"{"ok":false,"code":"forbidden_public"}"#, "funnel_rejected"), (403, r#"{"ok":false,"code":"forbidden_host"}"#, "host_mismatch"),
            (403, "forbidden", "unexpected_response"), (502, "", "serve_not_ready"), (503, "", "serve_not_ready"), (504, "", "serve_not_ready"),
            (200, "{}", "unexpected_response"), (302, "", "unexpected_response"), (404, "{}", "unexpected_response"), (500, "", "unexpected_response"),
        ] { assert_eq!(classify_reply(status, body), Err(want), "{status} {body}"); }
    }

    #[test]
    fn a_public_entry_names_what_stands_in_the_way() {
        for (status, body, want) in [
            (403, r#"{"ok":false,"code":"forbidden_tunnel"}"#, Some("tunnel_provider")), (530, "error code: 1033", Some("tunnel_not_ready")), (502, "", Some("tunnel_not_ready")),
            (403, "<html>Access</html>", Some("edge_blocked")), (302, "", Some("edge_blocked")),
            (401, r#"{"ok":false,"code":"unauthorized"}"#, None), (403, r#"{"ok":false,"code":"forbidden_host"}"#, None), (200, "<html>", None),
        ] { assert_eq!(classify_edge(status, body), want, "{status} {body}"); }
        // Every reason has a text of its own.
        let root = util::test_root();
        for code in ["dns_failed", "tls_error", "timeout", "serve_not_ready", "host_mismatch", "unexpected_response", "tunnel_provider", "edge_blocked"] {
            let key = format!("err.remote_check_{}", tunnel_reason(code));
            assert_ne!(i18n::t(root.path(), &key, &[]), key);
        }
    }

    #[test]
    fn failures_name_their_cause() {
        for (chain, timed_out, own, want) in [
            ("invalid peer certificate: unknownissuer", false, true, "tls_error"),
            ("received fatal alert: internalerror", false, true, "tls_error"),
            ("dns error failed to lookup address information", false, false, "dns_failed"),
            ("tcp connect error connection refused (os error 61)", false, true, "serve_not_ready"),
            // The certificate of a new address may still be on its way.
            ("client error (connect) operation timed out", true, true, "timeout"),
            ("connection reset by peer", false, true, "proxy_interference"),
            ("connection reset by peer", false, false, "serve_not_ready"),
        ] { assert_eq!(classify_failure(chain, timed_out, own), want, "{chain}"); }
    }

    #[test]
    fn the_own_address_is_asked_without_a_lookup() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // The words of a certificate error in the name do not count.
        let host = format!("certificate-alert.invalid:{}", server.local_addr().unwrap().port());
        let ask = || probe(&host, Some("127.0.0.1".parse().unwrap()));
        let cut = std::thread::spawn(move || {
            let conn = crate::base::testkit::accept_with_timeout(&server, crate::base::testkit::DEFAULT_ACCEPT_TIMEOUT)
                .unwrap()
                .expect("remote::check test server timed out waiting for connection");
            drop(conn);
        });
        assert_eq!(ask(), Err("proxy_interference"));
        cut.join().unwrap();
        assert_eq!(ask(), Err("serve_not_ready"));
    }

    #[test]
    fn nothing_is_asked_before_the_listener_runs() {
        let root = util::test_root();
        let r = root.path();
        let check_api = |body: Value| super::check_api(r, &body).unwrap().1;
        assert_eq!((&check_api(json!({}))["code"], &check_api(json!({"channel": "tunnel"}))["code"]), (&json!("remote_disabled"), &json!("remote_disabled")));
        util::write_json(&remote_config::path(r), &json!({"enabled": true, "port": 3723, "allowed_hosts": ["pc.example.ts.net"], "tunnel": {"enabled": true, "host": "zeno.example.com"}})).unwrap();
        for body in [json!({}), json!({"channel": "tunnel"})] { assert_eq!(check_api(body)["code"], "listener_not_ready"); }
    }
}
