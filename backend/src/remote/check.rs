//! Whether a phone can reach this computer: asks `https://<allowed_hosts[0]>/api/remote/me` the way a phone does (console
//! port only). No target comes from the caller, redirects and proxies are off, and the certificate must be valid.
use super::{Channel, config, listener, tailscale};
use crate::{http::Http, i18n, util::Result};
use serde_json::{Value, json};
use std::{error::Error as StdError, io::Read, net::{IpAddr, SocketAddr}, path::Path, time::Duration};

/// Long enough for the first request after forwarding was set up, which waits for Tailscale to get the certificate.
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY_BYTES: u64 = 16 * 1024;

/// The remote listener answers a request without a token with `401 {"ok": false, "code": "unauthorized"}`.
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
fn probe(host: &str, own_ip: Option<IpAddr>) -> std::result::Result<(), &'static str> {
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
    classify_reply(status, &String::from_utf8_lossy(&body))
}

fn check(root: &Path) -> std::result::Result<(), &'static str> {
    let cfg = config::load(root).ok().filter(|c| c.enabled).ok_or("remote_disabled")?;
    if listener(root, Channel::Remote).port != Some(cfg.port) { return Err("listener_not_ready"); }
    let host = &cfg.allowed_hosts[0];
    probe(host, tailscale::own_ip(root, host))
}

/// `POST /api/remote/check`, console port only.
pub fn check_api(root: &Path) -> Result<Http> {
    Ok((200, match check(root) {
        Ok(()) => json!({"ok": true}),
        Err(code) => json!({"ok": false, "code": code, "error": i18n::t(root, &format!("err.remote_check_{code}"), &[])}),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;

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
        let cut = std::thread::spawn(move || drop(server.accept().unwrap()));
        assert_eq!(ask(), Err("proxy_interference"));
        cut.join().unwrap();
        assert_eq!(ask(), Err("serve_not_ready"));
    }

    #[test]
    fn nothing_is_asked_before_the_listener_runs() {
        let root = util::test_root();
        let r = root.path();
        assert_eq!(check_api(r).unwrap().1["code"], "remote_disabled");
        util::write_json(&config::path(r), &json!({"enabled": true, "port": 3723, "allowed_hosts": ["pc.example.ts.net"]})).unwrap();
        assert_eq!(check_api(r).unwrap().1["code"], "listener_not_ready");
    }
}
