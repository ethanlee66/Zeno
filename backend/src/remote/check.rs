//! End-to-end HTTPS precheck for remote access (console port only).
//! Strictly probes `https://<allowed_hosts[0]>/api/remote/me` with no redirects, no proxy and strict TLS verification
//! to confirm DNS, TLS certificate, Tailscale Serve forwarding and loopback listener reachability without SSRF.
use super::{config, listener, tailscale};
use crate::{http::Http, i18n, util::Result};
use serde_json::{Value, json};
use std::{error::Error as StdError, io::{self, Read}, net::{IpAddr, SocketAddr}, path::Path, time::Duration};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_BODY_BYTES: u64 = 16 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum ProbeOutcome {
    Reachable,
    Failed(&'static str),
}

/// Splits a validated `host` or `host:port` into `(dns_name, port)`.
fn split_host_port(host: &str) -> (&str, u16) {
    match host.rsplit_once(':') {
        Some((name, port)) => (name, port.parse::<u16>().unwrap_or(443)),
        None => (host, 443),
    }
}

/// Classifies the HTTP response from `/api/remote/me` (sent without `Authorization` and without `Origin`).
/// A genuine Zeno remote listener always answers `401 {"ok": false, "code": "unauthorized"}`.
fn classify_http_response(status: u16, body: &str) -> ProbeOutcome {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let code = parsed.as_ref().and_then(|v| v["code"].as_str()).unwrap_or("");
    let err = parsed.as_ref().and_then(|v| v["error"].as_str()).unwrap_or("").to_ascii_lowercase();
    match status {
        401 if parsed.as_ref().is_some_and(|v| v["ok"] == false) && code == "unauthorized" => ProbeOutcome::Reachable,
        403 if code == "forbidden_public" || err.contains("public entry") => ProbeOutcome::Failed("funnel_rejected"),
        403 if code == "forbidden_host" || err.contains("forbidden host") => ProbeOutcome::Failed("host_mismatch"),
        403 => ProbeOutcome::Failed("host_mismatch"),
        502..=504 => ProbeOutcome::Failed("serve_not_ready"),
        300..=399 => ProbeOutcome::Failed("unexpected_response"),
        _ => ProbeOutcome::Failed("unexpected_response"),
    }
}

/// Classifies a transport error chain into a user-actionable diagnostic code.
fn classify_error_text(lower_chain: &str, is_timeout: bool, is_redirect: bool, conn_refused: bool, serving_locally: bool) -> &'static str {
    if is_redirect { return "unexpected_response"; }
    if ["certificate", "unknown issuer", "invalid peer", "handshake", "webpki", "tls", "rustls", "ssl", "alert"]
        .iter()
        .any(|k| lower_chain.contains(k))
    {
        return "tls_error";
    }
    if ["failed to lookup address", "dns error", "no such host", "nodename nor servname", "name or service not known", "temporary failure in name resolution", "resolve"]
        .iter()
        .any(|k| lower_chain.contains(k))
    {
        return "dns_failed";
    }
    if conn_refused || lower_chain.contains("connection refused") {
        return "serve_not_ready";
    }
    if is_timeout || lower_chain.contains("timed out") {
        return if serving_locally { "proxy_interference" } else { "timeout" };
    }
    if serving_locally { "proxy_interference" } else { "serve_not_ready" }
}

fn classify_reqwest_error(err: &reqwest::Error, serving_locally: bool) -> &'static str {
    let mut chain = String::new();
    let mut conn_refused = false;
    let mut tls_hit = false;
    let mut cur: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(e) = cur {
        if !chain.is_empty() { chain.push(' '); }
        chain.push_str(&e.to_string().to_ascii_lowercase());
        if let Some(io_err) = e.downcast_ref::<io::Error>() && io_err.kind() == io::ErrorKind::ConnectionRefused {
            conn_refused = true;
        }
        if e.downcast_ref::<rustls::Error>().is_some() {
            tls_hit = true;
        }
        cur = e.source();
    }
    if tls_hit { return "tls_error"; }
    classify_error_text(&chain, err.is_timeout(), err.is_redirect(), conn_refused, serving_locally)
}

fn probe_once(url: &str, resolve_override: Option<(&str, SocketAddr)>, serving_locally: bool) -> ProbeOutcome {
    let mut builder = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT);
    if let Some((dns_name, addr)) = resolve_override {
        builder = builder.resolve(dns_name, addr);
    }
    let Ok(client) = builder.build() else { return ProbeOutcome::Failed("unexpected_response") };
    let resp = match client.get(url).send() {
        Ok(r) => r,
        Err(e) => return ProbeOutcome::Failed(classify_reqwest_error(&e, serving_locally)),
    };
    let status = resp.status().as_u16();
    let mut buf = Vec::new();
    let _ = resp.take(MAX_BODY_BYTES).read_to_end(&mut buf);
    let body = String::from_utf8_lossy(&buf);
    classify_http_response(status, &body)
}

fn result_body(root: &Path, host: &str, outcome: ProbeOutcome, via: &str) -> Http {
    match outcome {
        ProbeOutcome::Reachable => (200, json!({"ok": true, "reachable": true, "host": host, "via": via})),
        ProbeOutcome::Failed(code) => (200, json!({
            "ok": false,
            "reachable": false,
            "host": host,
            "code": code,
            "error": i18n::t(root, &format!("err.remote_check_{code}"), &[]),
        })),
    }
}

/// Runs the probe with injectable transport so tests can exercise every branch without hitting the network.
fn run_check<F>(root: &Path, host: &str, self_ips: &[IpAddr], serving_locally: bool, mut probe: F) -> Http
where
    F: FnMut(&str, Option<(&str, SocketAddr)>, bool) -> ProbeOutcome,
{
    let (dns_name, port) = split_host_port(host);
    let url = format!("https://{host}/api/remote/me");
    let first = probe(&url, None, serving_locally);
    if first == ProbeOutcome::Reachable {
        return result_body(root, host, first, "direct");
    }
    // Compatibility for owners who keep Tailscale client DNS disabled (`accept-dns=false`) on this machine:
    // re-test full TLS SNI + certificate verification + Serve forwarding directly against this machine's Tailnet IP.
    if first == ProbeOutcome::Failed("dns_failed") && !self_ips.is_empty() {
        let mut last = first;
        for &ip in self_ips {
            if !tailscale::is_tailscale_ip(ip) { continue; }
            let attempt = probe(&url, Some((dns_name, SocketAddr::new(ip, port))), serving_locally);
            if attempt == ProbeOutcome::Reachable {
                return result_body(root, host, attempt, "tailscale_ip");
            }
            last = attempt;
        }
        return result_body(root, host, last, "tailscale_ip");
    }
    result_body(root, host, first, "direct")
}

/// `POST /api/remote/check`, console port only. Never accepts a target URL from the caller.
pub fn check_api(root: &Path) -> Result<Http> {
    let Ok(cfg) = config::load(root) else {
        return Ok((200, json!({"ok": false, "reachable": false, "code": "remote_disabled", "error": i18n::t(root, "err.remote_check_remote_disabled", &[])})));
    };
    let Some(host) = cfg.allowed_hosts.first() else {
        return Ok((200, json!({"ok": false, "reachable": false, "code": "remote_disabled", "error": i18n::t(root, "err.remote_check_remote_disabled", &[])})));
    };
    if !cfg.enabled {
        return Ok((200, json!({"ok": false, "reachable": false, "code": "remote_disabled", "error": i18n::t(root, "err.remote_check_remote_disabled", &[])})));
    }
    let live = listener(root);
    if live.port != Some(cfg.port) {
        return Ok((200, json!({"ok": false, "reachable": false, "host": host, "code": "listener_not_ready", "error": i18n::t(root, "err.remote_check_listener_not_ready", &[])})));
    }
    let (self_ips, serving_locally) = tailscale::self_network_info(root, host, cfg.port);
    Ok(run_check(root, host, &self_ips, serving_locally, probe_once))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn http_responses_identify_real_zeno_and_rejection_reasons() {
        assert_eq!(classify_http_response(401, r#"{"ok":false,"code":"unauthorized","error":"..."}"#), ProbeOutcome::Reachable);
        assert_eq!(classify_http_response(401, r#"{"ok":false,"code":"other"}"#), ProbeOutcome::Failed("unexpected_response"));
        assert_eq!(classify_http_response(401, "<html>Proxy Auth</html>"), ProbeOutcome::Failed("unexpected_response"));
        assert_eq!(classify_http_response(403, r#"{"ok":false,"code":"forbidden_public","error":"public entry points are not accepted"}"#), ProbeOutcome::Failed("funnel_rejected"));
        assert_eq!(classify_http_response(403, r#"{"ok":false,"code":"forbidden_host","error":"forbidden host"}"#), ProbeOutcome::Failed("host_mismatch"));
        assert_eq!(classify_http_response(403, "forbidden"), ProbeOutcome::Failed("host_mismatch"));
        for st in [502, 503, 504] { assert_eq!(classify_http_response(st, ""), ProbeOutcome::Failed("serve_not_ready")); }
        for st in [200, 301, 302, 307, 404, 500] { assert_eq!(classify_http_response(st, "{}"), ProbeOutcome::Failed("unexpected_response")); }
    }

    #[test]
    fn transport_errors_are_classified_precisely() {
        assert_eq!(classify_error_text("invalid peer certificate: unknownissuer", false, false, false, true), "tls_error");
        assert_eq!(classify_error_text("dns error: failed to lookup address information", false, false, false, false), "dns_failed");
        assert_eq!(classify_error_text("tcp connect error", false, false, true, true), "serve_not_ready");
        assert_eq!(classify_error_text("operation timed out", true, false, false, false), "timeout");
        assert_eq!(classify_error_text("operation timed out", true, false, false, true), "proxy_interference");
        assert_eq!(classify_error_text("connection reset by peer", false, false, false, true), "proxy_interference");
        assert_eq!(classify_error_text("redirect policy", false, true, false, false), "unexpected_response");
    }

    #[test]
    fn dns_fallback_uses_only_validated_tailnet_ips() {
        let root = util::test_root();
        let host = "pc.example.ts.net";
        let tailnet_v4 = IpAddr::V4(Ipv4Addr::new(100, 100, 1, 2));
        let public_v4 = IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8));
        let tailnet_v6 = IpAddr::V6("fd7a:115c:a1e0::1".parse::<Ipv6Addr>().unwrap());
        let mut seen = vec![];
        let (st, v) = run_check(root.path(), host, &[public_v4, tailnet_v4, tailnet_v6], true, |url, ov, _| {
            seen.push((url.to_string(), ov.map(|(h, a)| (h.to_string(), a))));
            if ov.is_none() { ProbeOutcome::Failed("dns_failed") } else { ProbeOutcome::Reachable }
        });
        assert_eq!((st, &v["ok"], &v["reachable"], &v["via"]), (200, &json!(true), &json!(true), &json!("tailscale_ip")));
        // Public IP is skipped; only validated Tailnet IP is resolved and never leaked into response JSON.
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0], ("https://pc.example.ts.net/api/remote/me".into(), None));
        assert_eq!(seen[1], ("https://pc.example.ts.net/api/remote/me".into(), Some((host.into(), SocketAddr::new(tailnet_v4, 443)))));
        assert!(!v.to_string().contains("100.100.1.2"));
    }

    #[test]
    fn check_api_requires_enabled_config_and_live_listener() {
        let root = util::test_root();
        let r = root.path();
        assert_eq!(check_api(r).unwrap().1["code"], "remote_disabled");
        util::write_json(&config::path(r), &json!({"enabled": true, "port": 3723, "allowed_hosts": ["pc.example.ts.net"]})).unwrap();
        assert_eq!(check_api(r).unwrap().1["code"], "listener_not_ready");
    }
}
