//! Minimal RFC 6455 WebSocket client over rustls for Enterprise WeChat (WeCom) AI Bot long connections.
//!
//! Uses `wss://openws.work.weixin.qq.com` by default (loopback `ws://` allowed for local tests).
//! Credentials (`secret`) are sent only inside the TLS-encrypted `aibot_subscribe` frame and never logged.
use crate::{runtime, sync::mail::imap, util::{self, Result, s}};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const DEFAULT_WS_URL: &str = "wss://openws.work.weixin.qq.com";
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(10);
const COMPACT_THRESHOLD: usize = 4096;

pub fn ws_url(cfg: &Value) -> String {
    let raw = s(&cfg["ws_url"]).trim().to_string();
    if raw.is_empty() { DEFAULT_WS_URL.into() } else { raw }
}

pub enum Frame {
    Text(String),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close,
    Timeout,
}

enum Transport {
    Plain(TcpStream),
    Tls(Box<dyn imap::Io>),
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
    getrandom::fill(&mut b).map_err(|e| format!("random failed: {e}"))?;
    Ok(b)
}

fn req_id(prefix: &str) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let r = rand_bytes::<4>().map(u32::from_be_bytes).unwrap_or(0);
    format!("{prefix}_{nanos}_{r:08x}")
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
    /// Connects to a `wss://` (or loopback `ws://`) URL. Uses `CONNECT_TIMEOUT` for TCP, TLS handshake and HTTP
    /// Upgrade, then switches the socket read timeout to `read_timeout` for frame polling.
    pub fn connect(raw_url: &str, read_timeout: Duration) -> Result<Self> {
        let parsed = url::Url::parse(raw_url.trim()).map_err(|e| format!("invalid ws_url: {e}"))?;
        let scheme = parsed.scheme();
        let host = parsed.host_str().ok_or("ws_url missing host")?;
        let loopback = matches!(host, "127.0.0.1" | "localhost" | "::1");
        let tls = match scheme {
            "wss" => true,
            "ws" if loopback => false,
            _ => return Err("ws_url must use wss:// (ws:// is only allowed on loopback)".into()),
        };
        let port = parsed.port_or_known_default().ok_or("ws_url missing port")?;
        let addr = (host, port).to_socket_addrs().map_err(|e| format!("cannot resolve {host}: {e}"))?.next()
            .ok_or_else(|| format!("cannot resolve {host}"))?;
        let tcp = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .map_err(|e| format!("cannot connect to {host}:{port}: {e}"))?;
        tcp.set_read_timeout(Some(CONNECT_TIMEOUT)).and_then(|_| tcp.set_write_timeout(Some(CONNECT_TIMEOUT)))
            .map_err(|e| e.to_string())?;
        // Clone the OS socket handle so we can lower the read timeout after TLS + HTTP Upgrade complete.
        let sock_ctrl = tcp.try_clone().map_err(|e| e.to_string())?;
        let mut io = if tls {
            Transport::Tls(imap::tls_stream(host, tcp, &[b"http/1.1"])?)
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
            "GET {target} HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: zeno-wecom/1.0\r\n\r\n"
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

    /// Sends WeCom `aibot_subscribe` and waits up to `SUBSCRIBE_TIMEOUT` for the server acknowledgment,
    /// tolerating short poll timeouts and respecting `runtime::cancelled()`.
    pub fn subscribe(&mut self, bot_id: &str, secret: &str) -> std::result::Result<Value, (String, &'static str)> {
        let rid = req_id("sub");
        self.send_json(&json!({
            "cmd": "aibot_subscribe",
            "headers": {"req_id": rid},
            "body": {"bot_id": bot_id, "secret": secret},
        })).map_err(|e| (e, "network"))?;
        let deadline = Instant::now() + SUBSCRIBE_TIMEOUT;
        loop {
            if runtime::cancelled() {
                return Err(("cancelled".into(), "other"));
            }
            match self.read_frame().map_err(|e| (e, "network"))? {
                Frame::Ping(p) => { let _ = self.send_pong(&p); }
                Frame::Pong(_) => {}
                Frame::Close => return Err(("企业微信长连接在鉴权前断开，请核对 Bot ID 与 Secret".into(), "auth")),
                Frame::Timeout => {
                    if Instant::now() >= deadline {
                        return Err(("等待企业微信 aibot_subscribe 响应超时".into(), "network"));
                    }
                }
                Frame::Text(text) => {
                    let Ok(v) = serde_json::from_str::<Value>(&text) else {
                        return Err(("企业微信长连接返回了非 JSON 响应".into(), "other"));
                    };
                    let errcode = v.get("errcode").and_then(Value::as_i64)
                        .or_else(|| v["body"].get("errcode").and_then(Value::as_i64))
                        .unwrap_or(0);
                    if errcode == 0 { return Ok(v); }
                    let errmsg = {
                        let m = s(&v["errmsg"]);
                        if !m.is_empty() { m } else { s(&v["body"]["errmsg"]) }
                    };
                    let msg = if errmsg.is_empty() { format!("aibot_subscribe failed (errcode={errcode})") } else { format!("{errmsg} (errcode={errcode})") };
                    let kind = if matches!(errcode, 40001 | 40013 | 40014 | 40093 | 41001 | 42001 | 48002 | 60011 | 93008) || msg.to_lowercase().contains("secret") || msg.to_lowercase().contains("auth") || msg.to_lowercase().contains("invalid") {
                        "auth"
                    } else {
                        "other"
                    };
                    return Err((msg, kind));
                }
            }
        }
    }

    pub fn send_heartbeat(&mut self) -> Result<()> {
        self.send_json(&json!({"cmd": "ping", "headers": {"req_id": req_id("ping")}}))
    }
}

/// One-shot WebSocket subscribe probe for connection testing (connects, authenticates, closes cleanly).
pub fn probe(cfg: &Value, bot_id: &str, secret: &str) -> std::result::Result<Value, (String, &'static str)> {
    let url = ws_url(cfg);
    let mut ws = WsClient::connect(&url, Duration::from_secs(2)).map_err(|e| (e, "network"))?;
    let res = ws.subscribe(bot_id, secret);
    ws.send_close();
    res
}

fn extract_content(body: &Value) -> String {
    let msgtype = s(&body["msgtype"]).trim().to_lowercase();
    match msgtype.as_str() {
        "text" => s(&body["text"]["content"]),
        "mixed" => body["mixed"]["msg_item"].as_array().into_iter().flatten().filter_map(|item| {
            let t = s(&item["msgtype"]).to_lowercase();
            match t.as_str() {
                "text" => Some(s(&item["text"]["content"])),
                "image" => Some("[图片]".into()),
                _ => None,
            }
        }).filter(|x| !x.trim().is_empty()).collect::<Vec<_>>().join(" "),
        "image" => "[图片]".into(),
        "voice" => {
            let txt = s(&body["voice"]["content"]);
            if txt.trim().is_empty() { "[语音]".into() } else { txt }
        }
        "file" => {
            let name = s(&body["file"]["filename"]);
            if name.trim().is_empty() { "[文件]".into() } else { format!("[文件] {name}") }
        }
        "video" => "[视频]".into(),
        "markdown" => s(&body["markdown"]["content"]),
        _ => {
            let txt = s(&body["text"]["content"]);
            if !txt.trim().is_empty() { txt } else if !msgtype.is_empty() { format!("[{msgtype}]") } else { String::new() }
        }
    }
}

/// Normalizes a WeCom AI Bot WebSocket callback frame (`aibot_msg_callback` / `aibot_event_callback`) into a
/// Zeno event record. Heartbeats (`pong`) and subscribe acks return `None`.
pub fn normalize_callback(raw: &Value) -> Option<Value> {
    let cmd = s(&raw["cmd"]).trim().to_string();
    if !matches!(cmd.as_str(), "aibot_msg_callback" | "aibot_event_callback") { return None; }
    let body = if raw["body"].is_object() { &raw["body"] } else { raw };
    let req_id = s(&raw["headers"]["req_id"]);
    let sender_id = s(&body["from"]["userid"]);
    let sender_name = s(&body["from"]["name"]);
    let sender = if !sender_name.trim().is_empty() { sender_name } else { sender_id.clone() };
    let chat_type_raw = s(&body["chattype"]).trim().to_lowercase();
    let chat_type_alt = s(&body["chat_type"]).trim().to_lowercase();
    let is_group = matches!(chat_type_raw.as_str(), "group" | "2") || matches!(chat_type_alt.as_str(), "group" | "2");
    let chat_type = if is_group { "group" } else { "p2p" };
    let raw_chat = {
        let a = s(&body["chatid"]);
        if !a.trim().is_empty() { a } else { s(&body["chat_id"]) }
    };
    let chat_id = if !raw_chat.trim().is_empty() { raw_chat } else if !sender_id.is_empty() { format!("dm:{sender_id}") } else { "wecom_bot".into() };
    let create_time = body.get("create_time").filter(|v| util::present(v)).cloned().unwrap_or_else(|| json!(util::iso_now()));
    let received_at = util::iso_now();
    let aibotid = s(&body["aibotid"]);

    if cmd == "aibot_msg_callback" {
        let msgid = s(&body["msgid"]);
        let id = if !msgid.trim().is_empty() {
            format!("wecom:{msgid}")
        } else {
            format!("wecom:msg:{}", util::sha256(util::spaced_json(body, true), 16))
        };
        let content = extract_content(body);
        let source_tag = if is_group { "at_me" } else { "p2p" };
        Some(json!({
            "id": id,
            "cmd": cmd,
            "req_id": req_id,
            "aibotid": aibotid,
            "chat_id": chat_id,
            "chat_name": if is_group { format!("企微群 {chat_id}") } else { sender.clone() },
            "chat_type": chat_type,
            "sender": sender,
            "sender_id": sender_id,
            "msgtype": s(&body["msgtype"]),
            "source_tag": source_tag,
            "at_me": is_group,
            "direction": "in",
            "content": content,
            "create_time": create_time,
            "received_at": received_at,
        }))
    } else {
        let event_type = {
            let a = s(&body["event"]["eventtype"]);
            if !a.is_empty() { a } else { s(&body["event_type"]) }
        };
        let event_key = s(&body["template_card_event"]["event_key"]);
        let id = if !req_id.trim().is_empty() {
            format!("wecom:evt:{req_id}")
        } else {
            format!("wecom:evt:{}", util::sha256(util::spaced_json(body, true), 16))
        };
        let content = if !event_key.is_empty() { format!("[事件:{event_type}] {event_key}") } else { format!("[事件:{event_type}]") };
        Some(json!({
            "id": id,
            "cmd": cmd,
            "req_id": req_id,
            "aibotid": aibotid,
            "chat_id": chat_id,
            "chat_name": sender.clone(),
            "chat_type": chat_type,
            "sender": sender,
            "sender_id": sender_id,
            "event_type": event_type,
            "event_key": event_key,
            "source_tag": "event",
            "at_me": false,
            "direction": "in",
            "content": content,
            "create_time": create_time,
            "received_at": received_at,
        }))
    }
}

#[cfg(test)]
mod tests {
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

    fn mock_ws_server(frames: Vec<(bool, u8, Vec<u8>)>, delay_ms: u64) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok(Some((mut sock, _))) = crate::testkit::accept_with_timeout(&listener, crate::testkit::DEFAULT_ACCEPT_TIMEOUT) else {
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
    fn ws_probe_succeeds_and_classifies_auth_error() {
        let ok_url = mock_ws_server(vec![(true, 0x1, br#"{"headers":{"req_id":"1"},"errcode":0,"errmsg":"ok"}"#.to_vec())], 0);
        assert!(probe(&json!({"ws_url": ok_url}), "bot_1", "sec_1").is_ok());

        let bad_url = mock_ws_server(vec![(true, 0x1, br#"{"headers":{"req_id":"1"},"errcode":40001,"errmsg":"invalid secret"}"#.to_vec())], 0);
        let (msg, kind) = probe(&json!({"ws_url": bad_url}), "bot_1", "bad").unwrap_err();
        assert_eq!(kind, "auth");
        assert!(msg.contains("40001"));
    }

    #[test]
    fn ws_handles_interleaved_ping_mid_fragment_and_poll_timeout_during_subscribe() {
        // Interleaved Ping between text fragment 1 and continuation fragment 2, plus 150ms delay over a 50ms poll timeout.
        let url = mock_ws_server(vec![
            (false, 0x1, br#"{"errcode":0,"#.to_vec()),
            (true, 0x9, b"hb".to_vec()),
            (true, 0x0, br#""errmsg":"ok"}"#.to_vec()),
        ], 150);
        let mut ws = WsClient::connect(&url, Duration::from_millis(50)).unwrap();
        let ack = ws.subscribe("bot_1", "sec_1").unwrap();
        assert_eq!(ack["errmsg"], "ok");
        ws.send_close();
    }

    #[test]
    fn normalize_callback_handles_single_group_and_event() {
        let msg = normalize_callback(&json!({
            "cmd": "aibot_msg_callback",
            "headers": {"req_id": "req_1"},
            "body": {"msgid": "m100", "aibotid": "bot_1", "chattype": "group", "chatid": "wr_chat_1", "create_time": 1765000000, "from": {"userid": "zhangsan"}, "msgtype": "text", "text": {"content": "@Bot 帮我看下发布进度"}}
        })).unwrap();
        assert_eq!((&msg["id"], &msg["chat_type"], &msg["source_tag"], &msg["at_me"]), (&json!("wecom:m100"), &json!("group"), &json!("at_me"), &json!(true)));
        assert_eq!(msg["content"], "@Bot 帮我看下发布进度");

        let dm = normalize_callback(&json!({
            "cmd": "aibot_msg_callback",
            "headers": {"req_id": "req_2"},
            "body": {"msgid": "m101", "chattype": "single", "from": {"userid": "lisi"}, "msgtype": "mixed", "mixed": {"msg_item": [{"msgtype": "text", "text": {"content": "看图"}}, {"msgtype": "image"}]}}
        })).unwrap();
        assert_eq!((&dm["chat_type"], &dm["source_tag"], &dm["content"]), (&json!("p2p"), &json!("p2p"), &json!("看图 [图片]")));

        let evt = normalize_callback(&json!({
            "cmd": "aibot_event_callback",
            "headers": {"req_id": "req_3"},
            "body": {"event_type": "enter_chat", "from": {"userid": "wangwu"}}
        })).unwrap();
        assert_eq!((&evt["id"], &evt["source_tag"], &evt["event_type"]), (&json!("wecom:evt:req_3"), &json!("event"), &json!("enter_chat")));

        assert!(normalize_callback(&json!({"cmd": "pong"})).is_none());

        let long_body = "长文本验证ABC123_".repeat(320); // > 4000 chars
        let long_msg = normalize_callback(&json!({
            "cmd": "aibot_msg_callback",
            "headers": {"req_id": "req_long"},
            "body": {"msgid": "m_long", "chattype": "single", "from": {"userid": "lisi"}, "msgtype": "text", "text": {"content": long_body}}
        })).unwrap();
        assert_eq!(long_msg["content"].as_str(), Some(long_body.as_str()));
    }
}
