//! TLS client connections over rustls (webpki roots, ring), shared by the mail clients and [`crate::base::websocket`].
use crate::base::util::Result;
use std::{io::{Read, Write}, net::TcpStream, sync::Arc};

/// A connected byte stream, plain or TLS.
pub trait Io: Read + Write + Send {}
impl<T: Read + Write + Send> Io for T {}

fn tls_config(alpn: &[&[u8]]) -> Arc<rustls::ClientConfig> {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    // ring (already used by reqwest) keeps the build free of native toolchains; aws-lc-rs would add PQ key exchange.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions()
        .expect("ring supports the default TLS versions").with_root_certificates(roots).with_no_client_auth();
    cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Arc::new(cfg)
}

/// TLS over an established TCP stream (webpki roots, ring); `alpn` pins the application protocol (`http/1.1` for EWS and WebSocket).
pub fn tls_stream(host: &str, tcp: TcpStream, alpn: &[&[u8]]) -> Result<Box<dyn Io>> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| format!("invalid host name: {host}"))?;
    let conn = rustls::ClientConnection::new(tls_config(alpn), name).map_err(|e| format!("TLS setup failed: {e}"))?;
    let mut tls = rustls::StreamOwned::new(conn, tcp);
    while tls.conn.is_handshaking() {
        tls.conn.complete_io(&mut tls.sock).map_err(|e| format!("TLS handshake failed: {e}"))?;
    }
    Ok(Box::new(tls))
}
