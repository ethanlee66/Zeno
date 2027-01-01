//! Enterprise WeChat (WeCom) AI Bot WebSocket long-connection stream (`zeno-event-router --mode wecom-stream`).
//!
//! Reads enabled `wecom` collectors from `config/sources.json` that have `stream_enabled: true` and `bot_id` set,
//! connects via `WsClient` (`wss://openws.work.weixin.qq.com`) and appends normalized callbacks to
//! `<inbox>/wecom/events-YYYY-MM-DD.jsonl`, which the next tick reads.
use super::{stream, *};
use crate::{base::{sources, websocket::{Frame, WsClient}}, data::todos::Todos, channels::sync::{git, wecom_ws}};
use std::{path::PathBuf, time::Instant};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);
/// If no server frame (pong, callback, or WS ping/pong) arrives within 3 heartbeat cycles, treat the TCP socket
/// as half-open (common after Windows sleep/wake) and force a reconnect.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(90);
const READ_POLL_TIMEOUT: Duration = Duration::from_secs(2);

fn heartbeat_stale(last_rx: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last_rx) >= HEARTBEAT_TIMEOUT
}

#[derive(Clone)]
pub(crate) struct Spec {
    pub connection: String,
    pub domain: String,
    pub bot_id: String,
    pub ws_url: String,
    pub config: Value,
    pub out: PathBuf,
}

pub(crate) fn specs(root: &Path) -> Result<Vec<Spec>> {
    let reg = Todos::new(root).registry()?;
    let (_, cols) = sources::load(root, &reg)?;
    Ok(cols.into_iter().filter(|c| c.kind == "wecom" && c.enabled() && c.config["stream_enabled"] == true).filter_map(|c| {
        let bot_id = s(&c.config["bot_id"]).trim().to_string();
        if bot_id.is_empty() { return None; }
        Some(Spec {
            connection: c.connection.clone(),
            domain: c.domain.clone(),
            bot_id,
            ws_url: wecom_ws::ws_url(&c.config),
            out: root.join(c.out_rel()),
            config: c.config,
        })
    }).collect())
}

fn worker(root: &Path, spec: &Spec) {
    let mut backoff = 3u64;
    let mut marked: Option<Instant> = None;
    while !runtime::cancelled() {
        let Some(secret) = git::token(root, &spec.config) else {
            log_warn(root, &format!("WeCom stream ({}): missing Bot Secret in Keychain/env; retrying in 60s", spec.domain));
            stream::wait_cancelable(60);
            continue;
        };
        let mut ws = match WsClient::connect(&spec.ws_url, READ_POLL_TIMEOUT) {
            Ok(w) => w,
            Err(e) => {
                log_warn(root, &format!("WeCom stream ({}) connect failed: {}; retry in {backoff}s", spec.domain, redact(&e, 180)));
                stream::wait_cancelable(backoff);
                backoff = (backoff * 2).min(600);
                continue;
            }
        };
        if let Err((e, kind)) = wecom_ws::subscribe(&mut ws, &spec.bot_id, &secret) {
            ws.send_close();
            let sleep_for = if kind == "auth" { backoff.max(60) } else { backoff };
            log_warn(root, &format!("WeCom stream ({}) subscribe failed ({kind}): {}; retry in {sleep_for}s", spec.domain, redact(&e, 180)));
            stream::wait_cancelable(sleep_for);
            backoff = (backoff * 2).min(600);
            continue;
        }
        log(root, &format!("WeCom stream ({}) subscribed (bot_id={})", spec.domain, util::clip(&spec.bot_id, 24)));
        let started = Instant::now();
        let mut last_ping = Instant::now();
        let mut last_rx = Instant::now();
        while !runtime::cancelled() {
            if heartbeat_stale(last_rx, Instant::now()) {
                log_warn(root, &format!("WeCom stream ({}) heartbeat timed out (no server response for {}s); reconnecting", spec.domain, HEARTBEAT_TIMEOUT.as_secs()));
                break;
            }
            if last_ping.elapsed() >= HEARTBEAT_INTERVAL {
                if let Err(e) = wecom_ws::send_heartbeat(&mut ws) {
                    log_warn(root, &format!("WeCom stream ({}) heartbeat failed: {}", spec.domain, redact(&e, 160)));
                    break;
                }
                last_ping = Instant::now();
            }
            match ws.read_frame() {
                Ok(Frame::Timeout) => continue,
                Ok(Frame::Ping(p)) => { last_rx = Instant::now(); let _ = ws.send_pong(&p); }
                Ok(Frame::Pong(_)) => { last_rx = Instant::now(); }
                Ok(Frame::Close) => {
                    log_warn(root, &format!("WeCom stream ({}) closed by server", spec.domain));
                    break;
                }
                Ok(Frame::Text(text)) => {
                    last_rx = Instant::now();
                    let Ok(raw) = serde_json::from_str::<Value>(text.trim()) else { continue };
                    let Some(record) = wecom_ws::normalize_callback(&raw) else { continue };
                    if let Err(e) = util::append_jsonl(&spec.out.join(format!("events-{}.jsonl", date())), std::slice::from_ref(&record)) {
                        log_error(root, &format!("WeCom event persistence failed: {}", redact(&e, 160)));
                        continue;
                    }
                    if record["source_tag"] != "event"
                        && marked.is_none_or(|t| t.elapsed().as_secs() >= tick::DIRTY_MARK_SECS as u64)
                    {
                        marked = Some(Instant::now());
                        if let Err(e) = tick::mark_sync_dirty(root, &spec.connection) {
                            log_warn(root, &format!("WeCom event not reported to triage: {}", redact(&e, 160)));
                        }
                    }
                }
                Err(e) => {
                    log_warn(root, &format!("WeCom stream ({}) read error: {}", spec.domain, redact(&e, 160)));
                    break;
                }
            }
        }
        ws.send_close();
        if runtime::cancelled() { break; }
        if started.elapsed().as_secs() >= 300 { backoff = 3; }
        log_warn(root, &format!("WeCom stream ({}) disconnected; retry in {backoff}s", spec.domain));
        stream::wait_cancelable(backoff);
        backoff = (backoff * 2).min(600);
    }
}

pub fn run(root: &Path) -> Result<Value> {
    let specs = specs(root)?;
    if specs.is_empty() { return Ok(json!({"ok": true, "streams": 0})); }
    std::thread::scope(|scope| for spec in &specs { scope.spawn(move || worker(root, spec)); });
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_selects_only_enabled_wecom_collectors_with_stream_and_bot_id() {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work", "is_default": true}, {"id": "side"}]));
        util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "work-wecom", "kind": "wecom", "workspace": "work", "enabled": true, "config": {"stream_enabled": true, "bot_id": "bot_work"}},
            {"id": "side-wecom", "kind": "wecom", "workspace": "side", "enabled": true, "config": {"stream_enabled": false, "bot_id": "bot_side"}}
        ]})).unwrap();
        let list = specs(root.path()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].connection.as_str(), list[0].domain.as_str(), list[0].bot_id.as_str()), ("work-wecom", "work", "bot_work"));
    }

    #[test]
    fn heartbeat_watchdog_flags_silent_half_open_connections() {
        let base = Instant::now();
        assert!(!heartbeat_stale(base, base + Duration::from_secs(89)));
        assert!(heartbeat_stale(base, base + Duration::from_secs(90)));
    }
}
