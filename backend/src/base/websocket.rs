//! Minimal RFC 6455 WebSocket client: `wss://` over rustls, plain `ws://` on loopback only.
use crate::base::{platform, tls, util::{self, Result}};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const COMPACT_THRESHOLD: usize = 4096;

pub enum Frame {
    Text(String),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close,
    Timeout,
}

enum Transport {
    Plain(TcpStream),
    Tls(Box<dyn tls::Io>),
}
impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self { Self::Plain(s) => s.read(buf), Self::Tls(s) => s.read(buf) }
    }
}
impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self { Self::Plain(s) => s.write(buf), Self::Tls(s) => s.write(buf) }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self { Self::Plain(s) => s.flush(), Self::Tls(s) => s.flush() }
    }
}

pub struct WsClient {
    io: Transport,
    buf: Vec<u8>,
    buf_pos: usize,
}

fn rand_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    platform::random_bytes(&mut b)?;
    Ok(b)
}

fn connect_any(host: &str, port: u16, addrs: &[std::net::SocketAddr], timeout: Duration) -> Result<TcpStream> {
    if addrs.is_empty() {
        return Err(format!("cannot resolve {host}"));
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(addr, timeout) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => last_err = Some(e),
        }
    }
    Err(format!("cannot connect to {host}:{port}: {}", last_err.unwrap()))
}

fn expected_accept(key: &str) -> String {
    let mut h = Sha1::new();
    h.update(key.as_bytes());
    h.update(WS_GUID.as_bytes());
    B64.encode(h.finalize())
}

fn read_http_head(io: &mut Transport, leftovers: &mut Vec<u8>) -> Result<String> {
    let mut raw = Vec::with_capacity(512);
    let mut tmp = [0u8; 1024];
    loop {
        let n = io.read(&mut tmp).map_err(|e| format!("WebSocket handshake read failed: {e}"))?;
        if n == 0 { return Err("WebSocket server closed during handshake".into()); }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..pos]).into_owned();
            leftovers.extend_from_slice(&raw[pos + 4..]);
            return Ok(head);
        }
        if raw.len() > 16 * 1024 { return Err("WebSocket handshake response header too large".into()); }
    }
}

impl WsClient {
    /// [`Self::connect_within`] with the usual `CONNECT_TIMEOUT`.
    pub fn connect(raw_url: &str, read_timeout: Duration) -> Result<Self> {
        Self::connect_within(raw_url, CONNECT_TIMEOUT, read_timeout)
    }

    /// Connects to a `wss://` (or loopback `ws://`) URL. Uses `connect_timeout` for each step of TCP, TLS handshake and
    /// HTTP Upgrade, then switches the socket read timeout to `read_timeout` for frame polling.
    pub fn connect_within(raw_url: &str, connect_timeout: Duration, read_timeout: Duration) -> Result<Self> {
        let parsed = url::Url::parse(raw_url.trim()).map_err(|e| format!("invalid ws_url: {e}"))?;
        let scheme = parsed.scheme();
        let host = parsed.host_str().ok_or("ws_url missing host")?;
        let loopback = matches!(host, "127.0.0.1" | "localhost" | "::1");
        let secure = match scheme {
            "wss" => true,
            "ws" if loopback => false,
            _ => return Err("ws_url must use wss:// (ws:// is only allowed on loopback)".into()),
        };
        let port = parsed.port_or_known_default().ok_or("ws_url missing port")?;
        let addrs: Vec<std::net::SocketAddr> = (host, port)
            .to_socket_addrs()
            .map_err(|e| format!("cannot resolve {host}: {e}"))?
            .collect();
        let tcp = connect_any(host, port, &addrs, connect_timeout)?;
        tcp.set_read_timeout(Some(connect_timeout)).and_then(|_| tcp.set_write_timeout(Some(connect_timeout)))
            .map_err(|e| e.to_string())?;
        // Clone the OS socket handle so we can lower the read timeout after TLS + HTTP Upgrade complete.
        let sock_ctrl = tcp.try_clone().map_err(|e| e.to_string())?;
        let mut io = if secure {
            Transport::Tls(tls::tls_stream(host, tcp, &[b"http/1.1"])?)
        } else {
            Transport::Plain(tcp)
        };
        let key = B64.encode(rand_bytes::<16>()?);
        let path_q = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };
        let target = if path_q.is_empty() { "/" } else { path_q.as_str() };
        let host_hdr = match parsed.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_string(),
        };
        let req = format!(
            "GET {target} HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: zeno/1.0\r\n\r\n"
        );
        io.write_all(req.as_bytes()).and_then(|_| io.flush()).map_err(|e| format!("WebSocket handshake write failed: {e}"))?;
        let mut leftovers = Vec::new();
        let head = read_http_head(&mut io, &mut leftovers)?;
        let mut lines = head.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        if !status_line.contains(" 101") {
            return Err(format!("WebSocket upgrade rejected: {}", util::clip(status_line, 120)));
        }
        let want_accept = expected_accept(&key);
        let accept_ok = lines.any(|l| {
            l.split_once(':').is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == want_accept)
        });
        if !accept_ok { return Err("WebSocket server returned invalid Sec-WebSocket-Accept".into()); }
        sock_ctrl.set_read_timeout(Some(read_timeout)).map_err(|e| e.to_string())?;
        Ok(Self { io, buf: leftovers, buf_pos: 0 })
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        let mask = rand_bytes::<4>()?;
        let mut out = Vec::with_capacity(payload.len() + 14);
        out.push(0x80 | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            out.push(0x80 | (len as u8));
        } else if len <= 0xffff {
            out.push(0x80 | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.push(0x80 | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        out.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() { out.push(b ^ mask[i & 3]); }
        self.io.write_all(&out).and_then(|_| self.io.flush()).map_err(|e| format!("WebSocket write failed: {e}"))
    }

    pub fn send_json(&mut self, value: &Value) -> Result<()> {
        let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
        self.send_frame(0x1, text.as_bytes())
    }

    pub fn send_pong(&mut self, payload: &[u8]) -> Result<()> { self.send_frame(0xA, payload) }
    pub fn send_close(&mut self) { let _ = self.send_frame(0x8, &[]); }

    fn buffered_len(&self) -> usize { self.buf.len().saturating_sub(self.buf_pos) }

    fn compact_if_needed(&mut self) {
        if self.buf_pos == self.buf.len() {
            self.buf.clear();
            self.buf_pos = 0;
        } else if self.buf_pos >= COMPACT_THRESHOLD {
            self.buf.drain(..self.buf_pos);
            self.buf_pos = 0;
        }
    }

    fn read_exact_timeout(&mut self, need: usize, allow_timeout_at_start: bool) -> std::result::Result<Option<Vec<u8>>, String> {
        while self.buffered_len() < need {
            let mut tmp = [0u8; 4096];
            match self.io.read(&mut tmp) {
                Ok(0) => return Err("WebSocket connection closed".into()),
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    if allow_timeout_at_start && self.buffered_len() == 0 { return Ok(None); }
                    return Err("WebSocket read timed out".into());
                }
                Err(e) => return Err(format!("WebSocket read failed: {e}")),
            }
        }
        let end = self.buf_pos + need;
        let slice = self.buf[self.buf_pos..end].to_vec();
        self.buf_pos = end;
        self.compact_if_needed();
        Ok(Some(slice))
    }

    pub fn read_frame(&mut self) -> Result<Frame> {
        let mut msg_buf = Vec::<u8>::new();
        let mut in_text = false;
        loop {
            let Some(hdr) = self.read_exact_timeout(2, !in_text)? else { return Ok(Frame::Timeout); };
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0f;
            let masked = (hdr[1] & 0x80) != 0;
            let len7 = (hdr[1] & 0x7f) as u64;
            let len = match len7 {
                0..=125 => len7 as usize,
                126 => {
                    let b = self.read_exact_timeout(2, false)?.unwrap();
                    u16::from_be_bytes([b[0], b[1]]) as usize
                }
                _ => {
                    let b = self.read_exact_timeout(8, false)?.unwrap();
                    let n = u64::from_be_bytes(b.try_into().unwrap());
                    if n > MAX_FRAME_BYTES as u64 { return Err("WebSocket frame exceeds limit".into()); }
                    n as usize
                }
            };
            if msg_buf.len() + len > MAX_FRAME_BYTES { return Err("WebSocket message exceeds limit".into()); }
            let mask_key = if masked { self.read_exact_timeout(4, false)? } else { None };
            let mut payload = if len > 0 { self.read_exact_timeout(len, false)?.unwrap() } else { vec![] };
            if let Some(m) = mask_key {
                for (i, b) in payload.iter_mut().enumerate() { *b ^= m[i & 3]; }
            }
            match opcode {
                0x8 => return Ok(Frame::Close),
                // RFC 6455 §5.4: control frames may be injected mid-fragment; reply Pong inline so we don't drop msg_buf.
                0x9 if in_text => { let _ = self.send_pong(&payload); }
                0xA if in_text => {}
                0x9 => return Ok(Frame::Ping(payload)),
                0xA => return Ok(Frame::Pong(payload)),
                0x1 => {
                    msg_buf.extend_from_slice(&payload);
                    if fin {
                        return Ok(Frame::Text(String::from_utf8_lossy(&msg_buf).into_owned()));
                    }
                    in_text = true;
                }
                0x0 if in_text => {
                    msg_buf.extend_from_slice(&payload);
                    if fin {
                        return Ok(Frame::Text(String::from_utf8_lossy(&msg_buf).into_owned()));
                    }
                }
                _ => if fin && !in_text { return Ok(Frame::Timeout); },
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::net::TcpListener;

    fn write_server_frame(sock: &mut TcpStream, fin: bool, opcode: u8, payload: &[u8]) {
        let mut frame = vec![(if fin { 0x80 } else { 0 }) | (opcode & 0x0f)];
        if payload.len() < 126 {
            frame.push(payload.len() as u8);
        } else {
            frame.push(126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(payload);
        sock.write_all(&frame).unwrap();
    }

    /// Accepts one client, reads one frame from it, waits `delay_ms` and sends `frames` (fin, opcode, payload).
    pub(crate) fn mock_ws_server(frames: Vec<(bool, u8, Vec<u8>)>, delay_ms: u64) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok(Some((mut sock, _))) = crate::base::testkit::accept_with_timeout(&listener, crate::base::testkit::DEFAULT_ACCEPT_TIMEOUT) else {
                return;
            };
            let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
            let mut req = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                let Ok(n) = sock.read(&mut tmp) else { return };
                if n == 0 { return; }
                req.extend_from_slice(&tmp[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") { break; }
            }
            let head = String::from_utf8_lossy(&req);
            let key = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("sec-websocket-key")).map(|(_, v)| v.trim().to_string())).unwrap();
            let resp = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", expected_accept(&key));
            sock.write_all(resp.as_bytes()).unwrap();
            let mut hdr = [0u8; 2];
            let _ = sock.read_exact(&mut hdr);
            let len7 = (hdr[1] & 0x7f) as usize;
            let len = if len7 == 126 { let mut b = [0u8; 2]; sock.read_exact(&mut b).unwrap(); u16::from_be_bytes(b) as usize } else { len7 };
            let mut mask = [0u8; 4];
            let _ = sock.read_exact(&mut mask);
            let mut payload = vec![0u8; len];
            let _ = sock.read_exact(&mut payload);
            if delay_ms > 0 { std::thread::sleep(Duration::from_millis(delay_ms)); }
            for (fin, op, body) in frames { write_server_frame(&mut sock, fin, op, &body); }
            let _ = sock.flush();
            std::thread::sleep(Duration::from_millis(50));
        });
        format!("ws://{addr}")
    }

    #[test]
    fn a_ping_between_two_fragments_and_quiet_polls_lose_no_text() {
        let url = mock_ws_server(vec![(false, 0x1, b"one ".to_vec()), (true, 0x9, b"hb".to_vec()), (true, 0x0, b"two".to_vec())], 150);
        let mut ws = WsClient::connect(&url, Duration::from_millis(50)).unwrap();
        ws.send_json(&serde_json::json!({"hello": 1})).unwrap();
        let mut quiet = 0;
        let text = loop {
            match ws.read_frame().unwrap() {
                Frame::Timeout => quiet += 1,
                Frame::Text(text) => break text,
                _ => panic!("only a quiet poll or the text"),
            }
        };
        assert!(quiet > 0 && text == "one two", "{quiet} {text}");
        ws.send_close();
    }

    #[test]
    fn connect_any_falls_back_to_next_address_when_first_fails() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let good = listener.local_addr().unwrap();
        // Bind and immediately drop a second port to obtain a refused loopback address as the first candidate.
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let tcp = connect_any("localhost", good.port(), &[closed, good], Duration::from_secs(2)).unwrap();
        assert_eq!(tcp.peer_addr().unwrap(), good);
    }
}
