//! The LAN listener: ends TLS itself with the pinned key and lets only private addresses in. Requests then take the same
//! way as those of the loopback listener.
use super::*;
use hyper::{server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{collections::HashMap, net::IpAddr};
use tokio_rustls::{TlsAcceptor, rustls::ServerConfig};

/// Enough for a few phones with their streams and downloads. A stranger who fills it cuts off the LAN, not the other listener.
const MAX_CONNECTIONS: usize = 64;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Between requests too. Longer than the phone keeps an idle connection (90 s), so it never sends into a closing one.
const HEADER_TIMEOUT: Duration = Duration::from_secs(120);
const FAILURE_WINDOW: Duration = Duration::from_secs(60);
const MAX_FAILURES: u32 = 30;

/// Failed handshakes and refused tokens per address within the current window.
struct Failures(Mutex<(Instant, HashMap<IpAddr, u32>)>);
impl Failures {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<IpAddr, u32>) -> T) -> T {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.0.elapsed() >= FAILURE_WINDOW { *state = (Instant::now(), HashMap::new()); }
        f(&mut state.1)
    }
    fn add(&self, ip: IpAddr) { self.with(|m| *m.entry(ip).or_default() += 1); }
    fn too_many(&self, ip: IpAddr) -> bool { self.with(|m| m.get(&ip).is_some_and(|n| *n >= MAX_FAILURES)) }
}

pub(super) async fn run(listener: TcpListener, tls: Arc<ServerConfig>, remote: RemoteApp, admit: fn(IpAddr) -> bool) {
    let acceptor = TlsAcceptor::from(tls);
    let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let failures = Arc::new(Failures(Mutex::new((Instant::now(), HashMap::new()))));
    let mut stop = remote.stop.clone();
    loop {
        let accepted = tokio::select! {
            // Also resolves when the supervisor is gone.
            _ = stop.wait_for(|s| *s) => return,
            _ = shutdown_signal() => return,
            a = listener.accept() => a,
        };
        let Ok((tcp, peer)) = accepted else {
            // E.g. no file descriptor left: the same error would come right back.
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let peer = peer.ip();
        if !admit(peer) || failures.too_many(peer) { continue; }
        let (Ok(permit), Ok(own)) = (connections.clone().try_acquire_owned(), tcp.local_addr()) else { continue };
        let _ = tcp.set_nodelay(true);
        let (acceptor, failures, mut stop) = (acceptor.clone(), failures.clone(), stop.clone());
        let remote = RemoteApp { lan: Some(own), ..remote.clone() };
        tokio::spawn(async move {
            let _permit = permit;
            let Ok(Ok(stream)) = timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await else { return failures.add(peer) };
            let service = service_fn(|request: hyper::Request<hyper::body::Incoming>| {
                let (remote, failures) = (remote.clone(), failures.clone());
                async move {
                    let response = handle(State(remote), request.map(Body::new)).await;
                    if response.status() == StatusCode::UNAUTHORIZED { failures.add(peer); }
                    Ok::<_, Infallible>(response)
                }
            });
            let conn = http1::Builder::new().timer(TokioTimer::new()).header_read_timeout(HEADER_TIMEOUT).serve_connection(TokioIo::new(stream), service);
            tokio::pin!(conn);
            tokio::select! {
                _ = &mut conn => {}
                _ = async { let _ = stop.wait_for(|s| *s).await; } => {
                    conn.as_mut().graceful_shutdown();
                    let _ = timeout(Duration::from_secs(1), conn).await;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpStream};
    use tokio_rustls::rustls::{self, ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned, client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature}, pki_types::{CertificateDer, ServerName, UnixTime}, server::ParsedCertificate};
    use zeno::{remote::policy::Scope, util};

    /// Trusts what a phone trusts: the key from the pairing code and nothing else.
    #[derive(Debug)]
    struct Pinned(String, Arc<CryptoProvider>);
    impl ServerCertVerifier for Pinned {
        fn verify_server_cert(&self, cert: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
            if tls::pin_of(&ParsedCertificate::try_from(cert)?.subject_public_key_info()) == self.0 { Ok(ServerCertVerified::assertion()) } else { Err(rustls::Error::General("other key".into())) }
        }
        fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> { verify_tls12_signature(m, c, d, &self.1.signature_verification_algorithms) }
        fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> { verify_tls13_signature(m, c, d, &self.1.signature_verification_algorithms) }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.1.signature_verification_algorithms.supported_schemes() }
    }

    #[allow(deprecated)] // As in `Identity::server_config`.
    fn connect(port: u16, pin: &str) -> StreamOwned<ClientConnection, TcpStream> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().unwrap()
            .dangerous().with_custom_certificate_verifier(Arc::new(Pinned(pin.into(), provider))).with_no_client_auth();
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        StreamOwned::new(ClientConnection::new(Arc::new(cfg), ServerName::try_from("192.168.1.23").unwrap()).unwrap(), tcp)
    }
    fn ask(port: u16, pin: &str, head: &str, body: &str) -> std::io::Result<String> {
        let mut conn = connect(port, pin);
        write!(conn, "{head}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
        let mut out = vec![];
        let read = conn.read_to_end(&mut out);
        if out.is_empty() { read?; }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_with_the_right_key_takes_the_same_way_as_over_the_private_network() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        util::write_json(&r.join("config/domains.json"), &json!({"version": 1, "domains": [{"id": "personal", "label": "Personal", "is_default": true}]})).unwrap();
        let on = |port: u16, enabled: bool| util::write_json(&config::path(r), &json!({"lan": {"enabled": enabled, "port": port}})).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        on(port, true);
        let key = tls::Identity::load_or_create(r).unwrap();
        let (stop, stopped) = watch::channel(false);
        let remote = RemoteApp::new(super::super::tests::test_app(r), Arc::default(), stopped);
        let server = tokio::spawn(run(listener, key.server_config().unwrap(), remote, |ip| ip.is_loopback()));
        let (_, token) = devices::pair(r, &devices::offer(r, &Scope::ALL).unwrap(), "Phone").unwrap();
        let pin = key.pin();
        let send = |line: &str, host: &str, extra: &str, body: &'static str| {
            let (pin, head) = (pin.clone(), format!("{line} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}{extra}"));
            async move { spawn_blocking(move || ask(port, &pin, &head, body)).await.unwrap() }
        };
        let own = format!("127.0.0.1:{port}");

        let added = send("POST /api/todos/add", &own, "", r#"{"domain":"personal","text":"From the phone","priority":"P1"}"#).await.unwrap();
        assert!(added.starts_with("HTTP/1.1 200"), "{added}");
        let audit = util::jsonl(&r.join("state/remote/audit.jsonl"));
        assert_eq!((&audit[0]["channel"], &audit[0]["path"]), (&json!("lan"), &json!("/api/todos/add")));
        let me = send("GET /api/remote/me", &own, "", "").await.unwrap();
        assert!(me.contains(&format!(r#""port":{port}"#)), "{me}");
        for (line, host, extra, want) in [
            ("POST /api/remote/lan/rotate-key", own.as_str(), "", "404"), ("GET /api/config", own.as_str(), "", "404"),
            ("GET /api/remote/me", "192.168.1.99:3724", "", "403"), ("GET /api/remote/me", "evil.example", "", "403"), ("GET /api/remote/me", "127.0.0.1", "", "403"),
            ("GET /api/remote/me", own.as_str(), "\r\nOrigin: https://127.0.0.1", "403"), ("GET /api/remote/me", own.as_str(), "\r\nX-Forwarded-For: 10.0.0.1", "403"),
        ] {
            let got = send(line, host, extra, "").await.unwrap();
            assert!(got.starts_with(&format!("HTTP/1.1 {want}")), "{line} {host} {extra}: {got}");
        }

        let plain = spawn_blocking(move || {
            let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
            tcp.write_all(b"GET /api/remote/me HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut out = vec![];
            let _ = tcp.read_to_end(&mut out);
            out
        }).await.unwrap();
        assert!(!plain.starts_with(b"HTTP/"), "no answer without TLS");
        let other = tls::Identity::rotate(r).unwrap().pin();
        assert!(spawn_blocking(move || ask(port, &other, "GET / HTTP/1.1", "")).await.unwrap().is_err(), "another key is refused");
        // Off means gone, also before the supervisor has noticed.
        on(port, false);
        assert!(send("GET /api/remote/me", &own, "", "").await.unwrap().starts_with("HTTP/1.1 404"));
        stop.send(true).unwrap();
        timeout(Duration::from_secs(2), server).await.expect("stops").unwrap();
    }

    #[test]
    fn an_address_with_many_failures_has_to_wait() {
        let failures = Failures(Mutex::new((Instant::now(), HashMap::new())));
        let (bad, good) = (IpAddr::from([10, 0, 0, 1]), IpAddr::from([10, 0, 0, 2]));
        for _ in 0..MAX_FAILURES { assert!(!failures.too_many(bad)); failures.add(bad); }
        assert!(failures.too_many(bad) && !failures.too_many(good));
        failures.0.lock().unwrap().0 -= FAILURE_WINDOW;
        assert!(!failures.too_many(bad));
    }
}
