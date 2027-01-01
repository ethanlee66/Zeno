//! Enterprise WeChat (WeCom) AI Bot long connections over [`crate::base::websocket`].
//!
//! Uses `wss://openws.work.weixin.qq.com` by default (loopback `ws://` allowed for local tests).
//! Credentials (`secret`) are sent only inside the TLS-encrypted `aibot_subscribe` frame and never logged.
use crate::base::{platform, runtime, util::{self, Result, s}, websocket::{Frame, WsClient}};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_WS_URL: &str = "wss://openws.work.weixin.qq.com";
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(10);

pub fn ws_url(cfg: &Value) -> String {
    let raw = s(&cfg["ws_url"]).trim().to_string();
    if raw.is_empty() { DEFAULT_WS_URL.into() } else { raw }
}

fn req_id(prefix: &str) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut r = [0u8; 4];
    let _ = platform::random_bytes(&mut r);
    format!("{prefix}_{nanos}_{:08x}", u32::from_be_bytes(r))
}

/// Sends WeCom `aibot_subscribe` and waits up to `SUBSCRIBE_TIMEOUT` for the server acknowledgment,
/// tolerating short poll timeouts and respecting `runtime::cancelled()`.
pub fn subscribe(ws: &mut WsClient, bot_id: &str, secret: &str) -> std::result::Result<Value, (String, &'static str)> {
    let rid = req_id("sub");
    ws.send_json(&json!({
        "cmd": "aibot_subscribe",
        "headers": {"req_id": rid},
        "body": {"bot_id": bot_id, "secret": secret},
    })).map_err(|e| (e, "network"))?;
    let deadline = Instant::now() + SUBSCRIBE_TIMEOUT;
    loop {
        if runtime::cancelled() {
            return Err(("cancelled".into(), "other"));
        }
        match ws.read_frame().map_err(|e| (e, "network"))? {
            Frame::Ping(p) => { let _ = ws.send_pong(&p); }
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
                // Ignore interleaved server callbacks or heartbeats that arrive before the subscribe ack.
                if matches!(s(&v["cmd"]).trim(), "aibot_msg_callback" | "aibot_event_callback" | "pong") {
                    if Instant::now() >= deadline {
                        return Err(("等待企业微信 aibot_subscribe 响应超时".into(), "network"));
                    }
                    continue;
                }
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

pub fn send_heartbeat(ws: &mut WsClient) -> Result<()> {
    ws.send_json(&json!({"cmd": "ping", "headers": {"req_id": req_id("ping")}}))
}

/// One-shot WebSocket subscribe probe for connection testing (connects, authenticates, closes cleanly).
pub fn probe(cfg: &Value, bot_id: &str, secret: &str) -> std::result::Result<Value, (String, &'static str)> {
    let url = ws_url(cfg);
    let mut ws = WsClient::connect(&url, Duration::from_secs(2)).map_err(|e| (e, "network"))?;
    let res = subscribe(&mut ws, bot_id, secret);
    ws.send_close();
    res
}

fn extract_body_text(body: &Value) -> String {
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

fn extract_content(body: &Value) -> String {
    let main = extract_body_text(body);
    if body["quote"].is_object() {
        let quoted = extract_body_text(&body["quote"]);
        let q = quoted.trim();
        if !q.is_empty() {
            return if main.trim().is_empty() { format!("[引用] {q}") } else { format!("[引用] {q}\n{main}") };
        }
    }
    main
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
    use crate::base::websocket::testing::mock_ws_server;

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
        let ack = subscribe(&mut ws, "bot_1", "sec_1").unwrap();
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

        let quoted_msg = normalize_callback(&json!({
            "cmd": "aibot_msg_callback",
            "headers": {"req_id": "req_quote"},
            "body": {
                "msgid": "m_q1", "chattype": "group", "chatid": "wr_1", "from": {"userid": "zhangsan"},
                "msgtype": "text", "text": {"content": "@Bot 帮我跟进这个"},
                "quote": {"msgtype": "text", "text": {"content": "本周五前需要完成灰度发布"}}
            }
        })).unwrap();
        assert_eq!(quoted_msg["content"], "[引用] 本周五前需要完成灰度发布\n@Bot 帮我跟进这个");
    }

    #[test]
    fn subscribe_skips_interleaved_pong_before_ack() {
        let url = mock_ws_server(vec![
            (true, 0x1, br#"{"cmd":"pong","headers":{"req_id":"p1"}}"#.to_vec()),
            (true, 0x1, br#"{"headers":{"req_id":"1"},"errcode":40001,"errmsg":"invalid secret"}"#.to_vec()),
        ], 0);
        let (msg, kind) = probe(&json!({"ws_url": url}), "bot_1", "bad").unwrap_err();
        assert_eq!(kind, "auth");
        assert!(msg.contains("40001"));
    }
}
