//! Minimal HTTP/1.1 client over one kept-alive rustls connection, for EWS.
//!
//! NTLM authenticates the *connection*, so the type 1 → 401 challenge → type 3 exchange must happen on a single
//! TCP connection and only works over HTTP/1.1 (not HTTP/2). A pooled client cannot promise that, so this client
//! owns exactly one connection: ALPN is pinned to `http/1.1`, every request of a handshake goes over the same
//! socket, and a dropped keep-alive connection is reopened (and re-authenticated) once. Only `POST` is
//! implemented. Credentials never appear in errors.
use super::ntlm;
use crate::base::{tls::Io, util::Result};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::io::{Read, Write};

/// Defensible transport-memory ceiling for a single EWS HTTP response (~192 MiB decoded base64 attachment).
const MAX_BODY: usize = 256 * 1024 * 1024;
const MAX_HEADER: usize = 64 * 1024;

pub enum Auth {
    Ntlm(ntlm::Credentials),
    /// Precomputed `Basic …` header value (HTTPS only).
    Basic(String),
}

impl Auth {
    pub fn basic(user: &str, secret: &str) -> Self { Self::Basic(format!("Basic {}", B64.encode(format!("{user}:{secret}")))) }
}

pub type Connector = Box<dyn FnMut() -> Result<Box<dyn Io>> + Send>;

#[derive(Debug, Default)]
pub struct Response { pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub close: bool }

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> { self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()) }
    /// Every `name` header value split at commas (`WWW-Authenticate: Negotiate, NTLM` or one header per scheme).
    pub fn header_items(&self, name: &str) -> Vec<String> {
        self.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).flat_map(|(_, v)| v.split(',').map(|x| x.trim().to_string())).filter(|x| !x.is_empty()).collect()
    }
}

/// Transport failures may be retried on a fresh connection; protocol / auth failures may not.
enum Fail { Io(String), Fatal(String) }

struct Conn { io: Box<dyn Io>, buf: Vec<u8>, pos: usize, authed: bool }

impl Conn {
    fn fill(&mut self) -> std::result::Result<(), Fail> {
        if self.pos > 0 && self.pos == self.buf.len() { self.buf.clear(); self.pos = 0; }
        let mut chunk = [0u8; 32 * 1024];
        let n = self.io.read(&mut chunk).map_err(|e| Fail::Io(format!("HTTP read failed: {e}")))?;
        if n == 0 { return Err(Fail::Io("HTTP connection closed by server".into())); }
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(())
    }

    fn line(&mut self) -> std::result::Result<String, Fail> {
        loop {
            if let Some(i) = self.buf[self.pos..].windows(2).position(|w| w == b"\r\n") {
                let l = String::from_utf8_lossy(&self.buf[self.pos..self.pos + i]).into_owned();
                self.pos += i + 2;
                return Ok(l);
            }
            if self.buf.len() - self.pos > MAX_HEADER { return Err(Fail::Fatal("HTTP header line too long".into())); }
            self.fill()?;
        }
    }

    fn take(&mut self, n: usize) -> std::result::Result<Vec<u8>, Fail> {
        while self.buf.len() - self.pos < n { self.fill()?; }
        let out = self.buf[self.pos..self.pos + n].to_vec();
        self.pos += n;
        Ok(out)
    }

    fn read_response(&mut self) -> std::result::Result<Response, Fail> {
        let mut resp = Response::default();
        loop {
            let status = self.line()?;
            let mut parts = status.splitn(3, ' ');
            let version = parts.next().unwrap_or("");
            if !version.starts_with("HTTP/1.") { return Err(Fail::Fatal(format!("unexpected HTTP status line: {}", crate::base::util::clip(&status, 80)))); }
            resp.status = parts.next().and_then(|c| c.parse().ok()).ok_or_else(|| Fail::Fatal("malformed HTTP status".into()))?;
            resp.close = version == "HTTP/1.0";
            resp.headers.clear();
            let mut total = 0;
            loop {
                let l = self.line()?;
                if l.is_empty() { break; }
                total += l.len();
                if total > MAX_HEADER { return Err(Fail::Fatal("HTTP headers too large".into())); }
                if let Some((k, v)) = l.split_once(':') { resp.headers.push((k.trim().to_string(), v.trim().to_string())); }
            }
            if resp.status >= 200 || resp.status == 101 { break; }
            // 1xx interim responses carry no body.
        }
        if let Some(c) = resp.header("Connection") {
            let c = c.to_ascii_lowercase();
            if c.contains("close") { resp.close = true; } else if c.contains("keep-alive") { resp.close = false; }
        }
        let chunked = resp.header("Transfer-Encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked"));
        if resp.status == 204 || resp.status == 304 {
        } else if chunked {
            loop {
                let size_line = self.line()?;
                let n = usize::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| Fail::Fatal("malformed HTTP chunk".into()))?;
                if n == 0 {
                    while !self.line()?.is_empty() {}
                    break;
                }
                if resp.body.len() + n > MAX_BODY { return Err(Fail::Fatal("HTTP response too large".into())); }
                let chunk = self.take(n)?;
                resp.body.extend_from_slice(&chunk);
                self.take(2)?;
            }
        } else if let Some(n) = resp.header("Content-Length").and_then(|v| v.trim().parse::<usize>().ok()) {
            if n > MAX_BODY { return Err(Fail::Fatal("HTTP response too large".into())); }
            resp.body = self.take(n)?;
        } else {
            // No framing: body runs to EOF and the connection cannot be reused.
            resp.close = true;
            loop {
                match self.fill() {
                    Ok(()) => if self.buf.len() - self.pos > MAX_BODY { return Err(Fail::Fatal("HTTP response too large".into())); },
                    Err(Fail::Io(_)) => break,
                    Err(e) => return Err(e),
                }
            }
            resp.body = self.buf[self.pos..].to_vec();
            self.pos = self.buf.len();
        }
        Ok(resp)
    }

    fn send(&mut self, head: &str, auth: Option<&str>, body: &[u8]) -> std::result::Result<(), Fail> {
        let mut req = head.to_string();
        if let Some(a) = auth { req.push_str("Authorization: "); req.push_str(a); req.push_str("\r\n"); }
        req.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        let mut bytes = req.into_bytes();
        bytes.extend_from_slice(body);
        self.io.write_all(&bytes).and_then(|_| self.io.flush()).map_err(|e| Fail::Io(format!("HTTP write failed: {e}")))
    }
}

/// One HTTP/1.1 endpoint with connection-bound NTLM (or Basic) authentication.
pub struct Client {
    host_header: String,
    path: String,
    auth: Auth,
    connector: Connector,
    conn: Option<Conn>,
    /// Connections opened so far (tests assert the NTLM handshake does not reconnect).
    pub connections: usize,
}

pub const AUTH_FAILED: &str = "EWS authentication failed";

impl Client {
    pub fn new(host_header: String, path: String, auth: Auth, connector: Connector) -> Self {
        Self { host_header, path, auth, connector, conn: None, connections: 0 }
    }

    pub fn close(&mut self) { self.conn = None; }

    /// POSTs `body` (`Content-Type: text/xml`), authenticating the connection first when needed. A reused
    /// connection that turns out to be closed is reopened once.
    pub fn post(&mut self, body: &[u8]) -> Result<Response> {
        for attempt in 0..2 {
            let reused = self.conn.is_some();
            if !reused {
                let io = (self.connector)()?;
                self.connections += 1;
                self.conn = Some(Conn { io, buf: Vec::with_capacity(16 * 1024), pos: 0, authed: false });
            }
            match self.exchange(body) {
                Ok(resp) => {
                    if resp.close { self.conn = None; }
                    return Ok(resp);
                }
                Err(Fail::Io(_)) if reused && attempt == 0 => { self.conn = None; }
                Err(Fail::Io(e) | Fail::Fatal(e)) => { self.conn = None; return Err(e); }
            }
        }
        Err("HTTP request failed".into())
    }

    fn exchange(&mut self, body: &[u8]) -> std::result::Result<Response, Fail> {
        let head = format!("POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Zeno\r\nContent-Type: text/xml; charset=utf-8\r\nAccept: text/xml\r\nConnection: keep-alive\r\n", self.path, self.host_header);
        let conn = self.conn.as_mut().expect("connection opened");
        let cred = match &self.auth {
            Auth::Basic(h) => {
                conn.send(&head, Some(h), body)?;
                let resp = conn.read_response()?;
                if resp.status == 401 { return Err(Fail::Fatal(format!("{AUTH_FAILED} (HTTP 401, Basic)"))); }
                return Ok(resp);
            }
            Auth::Ntlm(c) => c,
        };
        if conn.authed {
            conn.send(&head, None, body)?;
            let resp = conn.read_response()?;
            if resp.status != 401 { return Ok(resp); }
            // The server dropped the connection's authentication: handshake again on the same socket.
            conn.authed = false;
            if resp.close { return Err(Fail::Io("connection closed after 401".into())); }
        }
        conn.send(&head, Some(&format!("NTLM {}", B64.encode(ntlm::negotiate()))), body)?;
        let resp = conn.read_response()?;
        if resp.status != 401 { conn.authed = true; return Ok(resp); }
        let offered = resp.header_items("WWW-Authenticate");
        let token = offered.iter().find_map(|v| {
            let (scheme, tok) = v.split_once(' ')?;
            scheme.eq_ignore_ascii_case("NTLM").then(|| tok.trim().to_string()).filter(|t| !t.is_empty())
        });
        let Some(token) = token else {
            let schemes: Vec<&str> = offered.iter().filter_map(|v| v.split_whitespace().next()).collect();
            return Err(Fail::Fatal(format!("{AUTH_FAILED}: server did not return an NTLM challenge (offers: {})", schemes.join(", "))));
        };
        if resp.close { return Err(Fail::Fatal("EWS server closed the connection during the NTLM handshake (needs HTTP/1.1 keep-alive)".into())); }
        let challenge = B64.decode(token.as_bytes()).map_err(|_| Fail::Fatal("invalid NTLM challenge encoding".into()))
            .and_then(|b| ntlm::parse_challenge(&b).map_err(Fail::Fatal))?;
        let t3 = ntlm::authenticate(cred, &challenge, ntlm::random_challenge(), ntlm::filetime_now());
        conn.send(&head, Some(&format!("NTLM {}", B64.encode(t3))), body)?;
        let resp = conn.read_response()?;
        if resp.status == 401 { return Err(Fail::Fatal(format!("{AUTH_FAILED} (HTTP 401 after NTLM)"))); }
        conn.authed = true;
        Ok(resp)
    }
}

/// Production connector: TCP (20 s timeouts) + rustls with ALPN `http/1.1`.
pub fn tls_connector(host: String, port: u16) -> Connector {
    Box::new(move || crate::base::tls::tls_stream(&host, super::imap::tcp_connect(&host, port)?, &[b"http/1.1"]))
}
