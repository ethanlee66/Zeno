//! Native HTTP API, MCP transport and static console. No interpreter or compatibility worker.
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, header},
    response::Response,
};
use chrono::{Local, SecondsFormat};
use clap::{CommandFactory, FromArgMatches, Parser};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    convert::Infallible,
    io,
    path::{Component, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context as TaskContext, Poll},
    time::Duration,
};
use tokio::{net::TcpListener, sync::{Semaphore, mpsc}, time::timeout};
use zeno::{api::Api, chat_runlog::{Frame, Subscriber}, context::Context, hooks, plugin_package::{Kind, MAX_ZIP_BYTES}, runners::package, sync::plugin};

struct SseStream(mpsc::UnboundedReceiver<Result<String, Infallible>>);
impl futures_core::Stream for SseStream {
    type Item = Result<String, Infallible>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> { self.0.poll_recv(cx) }
}
/// A run-log subscriber feeding one SSE response; once the browser is gone it unsubscribes (the run continues).
fn sse_channel() -> (Subscriber, mpsc::UnboundedReceiver<Result<String, Infallible>>) {
    let (tx, rx) = mpsc::unbounded_channel::<Result<String, Infallible>>();
    (Box::new(move |f: &Frame| tx.send(Ok(f.sse().to_string())).is_ok()), rx)
}
fn sse_response(rx: mpsc::UnboundedReceiver<Result<String, Infallible>>) -> Response {
    Response::builder().status(200)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache").header("X-Accel-Buffering", "no")
        .body(Body::from_stream(SseStream(rx))).unwrap()
}

fn sse_frame(event: &str, id: Option<u64>, data: &Value) -> String {
    match id {
        Some(seq) => format!("id: {seq}\nevent: {event}\ndata: {data}\n\n"),
        None => format!("event: {event}\ndata: {data}\n\n"),
    }
}

fn file_stamp(path: &std::path::Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

struct StreamPollTick {
    snap: zeno::runners::SessionSnapshot,
    events: Vec<zeno::runners::events::SessionEvent>,
    turn_count: u32,
    next_offset: u64,
    msg_stamp: Option<(u64, std::time::SystemTime)>,
    messages: Vec<zeno::runners::SessionMessage>,
    progress_acc: zeno::runners::events::ProgressAccumulator,
}

async fn stream_session_events(
    root: PathBuf,
    target: zeno::proposals::SessionStreamTarget,
    initial_after_seq: u64,
    tx: mpsc::UnboundedSender<Result<String, Infallible>>,
) {
    let mut last_seq = initial_after_seq;
    let mut events_offset: u64 = 0;
    let mut last_events_stamp: Option<(u64, std::time::SystemTime)> = None;
    let mut last_meta_stamp: Option<(u64, std::time::SystemTime)> = None;
    let mut last_messages_stamp: Option<(u64, std::time::SystemTime)> = None;
    let mut cached_messages: Vec<zeno::runners::SessionMessage> = Vec::new();
    let mut progress_acc = zeno::runners::events::ProgressAccumulator::default();
    let mut last_snap_sig = String::new();
    let mut idle_ticks: u32 = 0;
    let mut ticks_since_liveness: u32 = 0;
    let poll_interval = if target.managed { Duration::from_millis(250) } else { Duration::from_secs(3) };
    let ping_every: u32 = if target.managed { 60 } else { 5 };
    let events_file = zeno::runners::events::events_path(&root, &target.session_id);
    let meta_file = zeno::runners::managed_cli::session_dir(&root, &target.session_id).join("meta.json");
    let messages_file = zeno::runners::managed_cli::messages_path(&root, &target.session_id);

    loop {
        if tx.is_closed() { break; }

        // Fast stat-only gate for managed CLI sessions: when events.jsonl, meta.json, and messages.jsonl
        // are all unchanged since the previous tick, skip file reads and JSON parsing (re-check PID liveness every ~5s).
        if target.managed && !last_snap_sig.is_empty() {
            let ev_st = file_stamp(&events_file);
            let mt_st = file_stamp(&meta_file);
            let msg_st = file_stamp(&messages_file);
            ticks_since_liveness += 1;
            if ev_st == last_events_stamp
                && mt_st == last_meta_stamp
                && msg_st == last_messages_stamp
                && ticks_since_liveness < 20
            {
                idle_ticks += 1;
                if idle_ticks >= ping_every {
                    idle_ticks = 0;
                    if tx.send(Ok(": ping\n\n".into())).is_err() { return; }
                }
                tokio::time::sleep(poll_interval).await;
                continue;
            }
            ticks_since_liveness = 0;
        }

        let (r, dom, pid, sid, rid, managed, after, cur_offset, prev_msg_stamp, prev_msgs, mut acc) = (
            root.clone(),
            target.domain.clone(),
            target.id.clone(),
            target.session_id.clone(),
            target.runner_id.clone(),
            target.managed,
            last_seq,
            events_offset,
            last_messages_stamp,
            cached_messages,
            progress_acc,
        );
        let polled = tokio::task::spawn_blocking(move || -> std::result::Result<StreamPollTick, String> {
            if managed {
                let msg_path = zeno::runners::managed_cli::messages_path(&r, &sid);
                let ev_path = zeno::runners::events::events_path(&r, &sid);
                let ev_len = std::fs::metadata(&ev_path).map(|m| m.len()).unwrap_or(0);
                let start_offset = if cur_offset > ev_len {
                    acc.reset();
                    0
                } else {
                    cur_offset
                };
                let (new_events, next_offset) = zeno::runners::events::read_events_from_offset(&r, &sid, start_offset, 0, 0);
                acc.ingest(&new_events);
                let mut outbound_events: Vec<_> = new_events.into_iter().filter(|e| e.seq > after).collect();
                if outbound_events.len() > 500 {
                    outbound_events = outbound_events.split_off(outbound_events.len() - 500);
                }
                let meta = zeno::runners::managed_cli::poll_meta_only(&r, &sid)?;
                let turn_count = meta.turn_count.max(1);
                let progress = acc.snapshot(&meta);
                let cur_msg_stamp = file_stamp(&msg_path);
                let msgs = if cur_msg_stamp != prev_msg_stamp || (prev_msgs.is_empty() && cur_msg_stamp.is_some()) {
                    zeno::runners::managed_cli::read_messages(&r, &sid, 200)
                } else {
                    prev_msgs
                };
                let resolved_wt = meta.effective_worktree_path();
                let snap = zeno::runners::SessionSnapshot {
                    state: meta.state,
                    started_at: Some(meta.started_at),
                    updated_at: Some(meta.updated_at),
                    messages: msgs.clone(),
                    link: None,
                    provider: meta.provider,
                    model: meta.model,
                    branch: meta.branch,
                    worktree_path: resolved_wt,
                    error: meta.error,
                    progress: Some(progress),
                };
                if !zeno::runners::is_active(&snap) {
                    zeno::proposals::harvest_stream_completion(&r, &dom, &pid, &snap);
                }
                Ok(StreamPollTick {
                    snap,
                    events: outbound_events,
                    turn_count,
                    next_offset,
                    msg_stamp: cur_msg_stamp,
                    messages: msgs,
                    progress_acc: acc,
                })
            } else {
                let r_opt = (!rid.trim().is_empty()).then_some(rid.as_str());
                let snap = zeno::runners::poll_status(&r, r_opt, &sid, 200, 15.0)?;
                if !zeno::runners::is_active(&snap) {
                    zeno::proposals::harvest_stream_completion(&r, &dom, &pid, &snap);
                }
                let tc = (snap.messages.iter().filter(|m| m.role == "user").count() as u32).max(1);
                Ok(StreamPollTick {
                    snap,
                    events: vec![],
                    turn_count: tc,
                    next_offset: cur_offset,
                    msg_stamp: None,
                    messages: vec![],
                    progress_acc: acc,
                })
            }
        }).await;

        let Ok(Ok(tick)) = polled else {
            let msg: String = match polled {
                Ok(Err(e)) => e,
                _ => "读取会话详情失败".into(),
            };
            let _ = tx.send(Ok(sse_frame("error", None, &json!({"ok": false, "error": msg}))));
            break;
        };

        let StreamPollTick { snap, events, turn_count, next_offset, msg_stamp, messages: next_msgs, progress_acc: next_acc } = tick;
        events_offset = next_offset;
        last_messages_stamp = msg_stamp;
        cached_messages = next_msgs;
        progress_acc = next_acc;
        if target.managed {
            last_events_stamp = file_stamp(&events_file);
            last_meta_stamp = file_stamp(&meta_file);
        }

        let mut sent_any = false;
        for ev in events {
            if ev.seq > last_seq { last_seq = ev.seq; }
            if let Ok(val) = serde_json::to_value(&ev) {
                if tx.send(Ok(sse_frame("session_event", Some(ev.seq), &val))).is_err() { return; }
                sent_any = true;
            }
        }

        let snap_sig = format!(
            "{}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{}|{:?}|{:?}",
            snap.state.as_str(),
            snap.updated_at,
            snap.error,
            snap.branch,
            snap.worktree_path,
            snap.messages.len(),
            snap.progress.as_ref().map_or(0, |p| p.step_count),
            snap.progress.as_ref().map_or(0, |p| p.active_steps),
            snap.progress.as_ref().map_or(0, |p| p.completed_steps),
            snap.progress.as_ref().and_then(|p| p.current_label.as_deref()),
            snap.progress.as_ref().and_then(|p| p.current_detail.as_deref()),
        );
        if snap_sig != last_snap_sig {
            last_snap_sig = snap_sig;
            let payload = json!({
                "session_id": target.session_id,
                "runner_id": target.runner_id,
                "supports_events": target.managed,
                "turn_count": turn_count,
                "snapshot": snap,
            });
            if tx.send(Ok(sse_frame("snapshot", None, &payload))).is_err() { return; }
            sent_any = true;
        }

        if !zeno::runners::is_active(&snap) {
            let _ = tx.send(Ok(sse_frame("done", None, &json!({"state": snap.state.as_str(), "last_seq": last_seq}))));
            break;
        }

        if sent_any {
            idle_ticks = 0;
        } else {
            idle_ticks += 1;
            if idle_ticks >= ping_every {
                idle_ticks = 0;
                if tx.send(Ok(": ping\n\n".into())).is_err() { return; }
            }
        }

        tokio::time::sleep(poll_interval).await;
    }
}

#[derive(Clone)]
struct App { web: PathBuf, port: u16, context: Arc<Mutex<Context>>, api: Api, permits: Arc<Semaphore>, chat_permits: Arc<Semaphore> }
#[derive(Clone)]
struct HooksApp { root: PathBuf, permits: Arc<Semaphore> }

const CHAT_PERMIT_WAIT: Duration = Duration::from_secs(5);
const HOOKS_MAX_CONCURRENT: usize = 8;
const HOOKS_BODY_TIMEOUT_SECS: u64 = 3;
const HOOKS_BODY_LIMIT: usize = 1_000_000;
/// Up to 4 images × 5MB as base64 (~27MB) plus the message text.
const CHAT_ASK_BODY_LIMIT: usize = 30_000_000;
/// Raw document / image upload body (documents ≤ 20MB, images ≤ 5MB; the rest is headroom).
const CHAT_UPLOAD_BODY_LIMIT: usize = 25 * 1024 * 1024;
const CHAT_UPLOAD_BODY_TIMEOUT_SECS: u64 = 60;
const FORWARDING_HEADERS: [&str; 7] = [
    "x-forwarded-for", "x-forwarded-host", "forwarded", "x-real-ip", "cf-connecting-ip", "cf-ray", "tailscale-funnel-request",
];

fn json_response(status: u16, value: Value) -> Response {
    Response::builder().status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(value.to_string())).unwrap()
}
fn error(status: u16, message: &str) -> Response { json_response(status, json!({"ok": false, "code": zeno::api::status_code(status), "error": message})) }
fn error_tr(root: &std::path::Path, status: u16, code: &str) -> Response { let (st, v) = zeno::api::error_tr(root, status, code, &[]); json_response(st, v) }
fn busy(status: u16, code: &str, message: &str, retry_after: u32) -> Response {
    let mut r = json_response(status, json!({"ok": false, "code": code, "error": message}));
    r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
    r
}
fn invalid_attachment(status: u16, message: &str) -> Response {
    json_response(status, json!({"ok": false, "code": "invalid_attachment", "error": message}))
}
/// `POST /api/chat/attachments/<session_id>` → the session id (the GET route has a second `/<id>` segment).
fn upload_session(path: &str) -> Option<&str> { path.strip_prefix("/api/chat/attachments/").filter(|rest| !rest.is_empty() && !rest.contains('/')) }
/// Plugin packages, where the zip is the body: what the package extends, and whether it gets installed.
fn plugin_upload(path: &str) -> Option<(Kind, bool)> {
    match path {
        "/api/wechat/plugin/inspect" => Some((Kind::Collector, false)),
        "/api/wechat/plugin/install" => Some((Kind::Collector, true)),
        "/api/runners/plugin/inspect" => Some((Kind::Runner, false)),
        "/api/runners/plugin/install" => Some((Kind::Runner, true)),
        _ => None,
    }
}
/// RFC 5987 / 6266 `<mode>; filename*=UTF-8''…` (attr-chars kept, everything else percent-encoded).
fn content_disposition_mode(mode: &str, name: &str) -> String {
    const ATTR: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'!').remove(b'#').remove(b'$').remove(b'&').remove(b'+').remove(b'-').remove(b'.').remove(b'^').remove(b'_').remove(b'`').remove(b'|').remove(b'~');
    format!("{mode}; filename*=UTF-8''{}", percent_encoding::utf8_percent_encode(name, ATTR))
}
fn content_disposition(name: &str) -> String { content_disposition_mode("attachment", name) }
fn allowed_origin(origin: &str, port: u16) -> bool {
    [port, 5173].into_iter().any(|p| ["127.0.0.1", "localhost"].into_iter().any(|h| origin == format!("http://{h}:{p}")))
}
fn collect_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    headers.iter().filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().to_lowercase(), s.to_string()))).collect()
}
async fn read_body(request: Request, limit: usize, secs: u64) -> Result<Bytes, Response> {
    match timeout(Duration::from_secs(secs), to_bytes(request.into_body(), limit)).await {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(_)) => Err(error(413, "request body too large")),
        Err(_) => Err(error(408, "request body timeout")),
    }
}
async fn read_json_obj(request: Request, limit: usize, allow_non_obj: bool) -> Result<Value, Response> {
    let bytes = read_body(request, limit, 10).await?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) if v.is_object() => Ok(v),
        Ok(_) if allow_non_obj => Ok(json!({})),
        _ => Err(error(400, "invalid JSON body")),
    }
}
async fn run_blocking<F>(f: F, err_msg: &'static str, expose_err: bool) -> Response
where F: FnOnce() -> Result<(u16, Value), String> + Send + 'static {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok((status, value))) => json_response(status, value),
        Ok(Err(err)) => error(500, if expose_err { &err } else { err_msg }),
        Err(_) => error(500, err_msg),
    }
}
async fn shutdown_signal() {
    while !zeno::runtime::cancelled() { tokio::time::sleep(Duration::from_millis(50)).await; }
}

fn cors(response: &mut Response, headers: &HeaderMap, port: u16) {
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::trim).filter(|o| allowed_origin(o, port)) {
        let out = response.headers_mut();
        out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_str(origin).unwrap());
        out.insert(header::VARY, HeaderValue::from_static("Origin"));
        out.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, PUT, OPTIONS"));
        out.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Content-Type, Accept, Mcp-Session-Id, MCP-Protocol-Version"));
    }
}

fn guard(headers: &HeaderMap, port: u16) -> Result<(), Response> {
    if [header::HOST, header::ORIGIN, header::CONTENT_TYPE].iter().any(|n| headers.get_all(n).iter().count() > 1) {
        return Err(error(400, "duplicate request header"));
    }
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").trim().to_lowercase();
    if !["127.0.0.1", "localhost", "[::1]"].iter().any(|h| host == *h || host == format!("{h}:{port}")) {
        return Err(error(403, "forbidden host"));
    }
    if headers.get(header::ORIGIN).is_some_and(|o| !o.to_str().is_ok_and(|s| allowed_origin(s.trim(), port))) {
        return Err(error(403, "forbidden origin"));
    }
    Ok(())
}

fn reject_forwarded(headers: &HeaderMap) -> Result<(), Response> {
    if FORWARDING_HEADERS.iter().any(|h| headers.contains_key(*h)) {
        return Err(error(403, "proxied requests are not accepted on the console port; point tunnels at the hooks listener"));
    }
    Ok(())
}

async fn static_file(app: &App, path: &str) -> Response {
    let Ok(path) = percent_encoding::percent_decode_str(path).decode_utf8() else { return error(400, "invalid path encoding"); };
    let rel = match path.trim_start_matches('/') { "" => "index.html", r => r };
    if PathBuf::from(rel).components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return error(403, "forbidden");
    }
    let Ok(base) = tokio::fs::canonicalize(&app.web).await else {
        return error(503, "web/dist not built yet. Run: cd web && pnpm install && pnpm build");
    };
    let candidate = base.join(rel);
    let target = match tokio::fs::canonicalize(&candidate).await {
        Ok(t) if !t.starts_with(&base) => return error(403, "forbidden"),
        Ok(t) if t.is_file() => t,
        _ => {
            let ext = candidate.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if rel.starts_with("assets/") || ["js", "mjs", "css", "map", "json", "png", "jpg", "jpeg", "gif", "svg", "ico", "webp", "woff", "woff2", "ttf"].contains(&ext.as_str()) {
                return json_response(404, json!({"ok": false, "code": "not_found", "error": format!("asset not found: /{rel}")}));
            }
            match tokio::fs::canonicalize(base.join("index.html")).await {
                Ok(idx) if idx.starts_with(&base) => idx,
                Ok(_) => return error(403, "forbidden"),
                Err(_) => return error(503, "web index unavailable"),
            }
        }
    };
    let Ok(bytes) = tokio::fs::read(&target).await else { return error(503, "asset unavailable"); };
    let mime = mime_guess::from_path(&target).first_or_octet_stream();
    let ct = if mime.type_() == "text" { format!("{mime}; charset=utf-8") } else { mime.to_string() };
    let mut r = Response::builder().header(header::CONTENT_TYPE, ct);
    if target.file_name().is_some_and(|n| n == "index.html") { r = r.header(header::CACHE_CONTROL, "no-cache"); }
    else if rel.starts_with("assets/") { r = r.header(header::CACHE_CONTROL, "public, max-age=31536000, immutable"); }
    r.body(Body::from(bytes)).unwrap()
}

fn is_hook_path(path: &str) -> bool { path.starts_with("/api/hooks/") && path != "/api/hooks/secret" }

async fn dispatch_inbound_hook(root: PathBuf, hook_id: String, request: Request, timeout_secs: u64, check_host: Option<String>, expose_err: bool) -> Response {
    let header_map = collect_headers(request.headers());
    let bytes = match read_body(request, HOOKS_BODY_LIMIT, timeout_secs).await { Ok(b) => b, Err(r) => return r };
    run_blocking(move || {
        if let Some(host) = check_host && !hooks::listener_host_ok(&root, &host) {
            return Ok((403, json!({"ok": false, "error": "forbidden host"})));
        }
        hooks::handle_inbound(&root, &hook_id, &header_map, &bytes)
    }, "inbound hook failed", expose_err).await
}

/// 415 for a POST whose Content-Type does not match the endpoint.
fn post_content_type_error(path: &str, ct: &str) -> Option<Response> {
    // Raw uploads use application/octet-stream: like application/json it is not a CORS-simple type, so a
    // cross-site page cannot send it without a preflight (and `guard` already rejected foreign origins).
    let is_raw_upload = upload_session(path).is_some() || path == "/api/todos/attachments/upload" || plugin_upload(path).is_some();
    let want = if is_raw_upload { "application/octet-stream" } else { "application/json" };
    (!ct.eq_ignore_ascii_case(want)).then(|| error(415, &format!("Content-Type must be {want}")))
}

async fn route(app: &App, request: Request) -> Response {
    let is_inbound_hook = request.method() == Method::POST && is_hook_path(request.uri().path());
    if let Err(r) = reject_forwarded(request.headers()).and_then(|()| guard(request.headers(), app.port)) { return r; }
    let path = request.uri().path();
    let exempt = path == "/api/chat/cancel" || path == "/api/wechat/routing/suggest/cancel" || path == "/api/chat/steer" || path == "/api/chat/attach" || path.starts_with("/api/chat/permission/") || path == "/api/chat/spawn" || path == "/api/proposals/session/stream";
    let _permit = if exempt { None } else {
        let Ok(p) = app.permits.clone().try_acquire_owned() else { return error(503, "server busy"); };
        Some(p)
    };
    let (native_get, native_post, native_put) = (request.method() == Method::GET, request.method() == Method::POST, request.method() == Method::PUT);
    match *request.method() {
        Method::OPTIONS => return Response::builder().status(204).body(Body::empty()).unwrap(),
        Method::HEAD => return Response::builder().header(header::CONTENT_TYPE, "text/html; charset=utf-8").body(Body::empty()).unwrap(),
        Method::PUT => {
            let ct = request.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim();
            if !ct.eq_ignore_ascii_case("application/json") { return error(415, "Content-Type must be application/json"); }
        }
        Method::POST => {
            let ct = request.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim();
            if let Some(rejected) = post_content_type_error(path, ct) { return rejected; }
        }
        Method::GET => {
            if path == "/api/health" {
                return json_response(200, json!({"ok": true, "time": Local::now().to_rfc3339_opts(SecondsFormat::Secs, false)}));
            }
            if path == "/mcp" {
                return Response::builder().status(405).header(header::ALLOW, "POST, OPTIONS").body(Body::empty()).unwrap();
            }
            if path == "/api/proposals/session/stream" {
                let params: Vec<_> = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
                let first = |k| params.iter().find(|(p, v)| p == k && !v.is_empty()).map(|(_, v)| v.clone()).unwrap_or_default();
                let (domain, id) = (first("domain"), first("id"));
                let after_seq = first("after_seq").trim().parse::<u64>().unwrap_or(0);
                let root = app.api.root.clone();
                let target = match tokio::task::spawn_blocking(move || zeno::proposals::resolve_session_stream_target(&root, &domain, &id)).await {
                    Ok(Ok(Ok(t))) => t,
                    Ok(Ok(Err((code, body)))) => return json_response(code, body),
                    _ => return error(500, "failed to load session stream"),
                };
                let (tx, rx) = mpsc::unbounded_channel::<Result<String, Infallible>>();
                let root = app.api.root.clone();
                tokio::spawn(async move {
                    stream_session_events(root, target, after_seq, tx).await;
                });
                return sse_response(rx);
            }
            if path == "/api/message/context" {
                let params: Vec<_> = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
                let first = |k| params.iter().find(|(p, v)| p == k && !v.is_empty()).map(|(_, v)| v.clone()).unwrap_or_default();
                let (domain, id, state) = (first("domain"), first("id"), app.clone());
                return run_blocking(move || {
                    state.context.lock().unwrap_or_else(|e| e.into_inner())
                        .query(Local::now().format("%Y-%m-%d").to_string(), &domain, &id).map_err(|e| e.code().to_string())
                }, "message query failed", true).await;
            }
            if let Some(rest) = path.strip_prefix("/api/chat/attachments/") {
                let (root, rest) = (app.api.root.clone(), rest.to_string());
                return match tokio::task::spawn_blocking(move || zeno::chat_attachments::serve(&root, &rest)).await {
                    Ok(Ok(served)) => {
                        let mut r = Response::builder().header(header::CONTENT_TYPE, served.mime)
                            .header(header::CACHE_CONTROL, "private, max-age=31536000, immutable")
                            .header("X-Content-Type-Options", "nosniff");
                        // Documents are downloads only: never rendered inline, sandboxed even if opened.
                        if let Some(name) = &served.download_name {
                            r = r.header(header::CONTENT_DISPOSITION, content_disposition(name)).header(header::CONTENT_SECURITY_POLICY, "sandbox");
                        }
                        r.body(Body::from(served.bytes)).unwrap()
                    }
                    Ok(Err(400)) => error(400, "invalid attachment path"),
                    _ => error(404, "attachment not found"),
                };
            }
            if path == "/api/files/raw" {
                let params: Vec<_> = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
                let root = app.api.root.clone();
                return match tokio::task::spawn_blocking(move || zeno::file_preview::serve_raw(&root, &params)).await {
                    Ok(Ok(served)) => {
                        let mut r = Response::builder()
                            .header(header::CONTENT_TYPE, served.mime)
                            .header(header::CACHE_CONTROL, "private, no-store")
                            .header("X-Content-Type-Options", "nosniff");
                        if served.inline {
                            r = r.header(header::CONTENT_DISPOSITION, content_disposition_mode("inline", &served.name));
                        } else {
                            r = r
                                .header(header::CONTENT_DISPOSITION, content_disposition(&served.name))
                                .header(header::CONTENT_SECURITY_POLICY, "sandbox");
                        }
                        r.body(Body::from(served.bytes)).unwrap()
                    }
                    Ok(Err((400, msg))) => error(400, msg),
                    _ => error(404, "file not found"),
                };
            }
            if let Some(rest) = path.strip_prefix("/api/deliverables/") {
                // `/api/deliverables/<domain>/<proposal_id>/<index>`: manifest entries by index only, always a download.
                let (root, rest) = (app.api.root.clone(), rest.to_string());
                return match tokio::task::spawn_blocking(move || zeno::task_session::serve_path(&root, &rest)).await {
                    Ok(Ok(served)) => Response::builder().header(header::CONTENT_TYPE, served.mime)
                        .header(header::CACHE_CONTROL, "private, no-store")
                        .header("X-Content-Type-Options", "nosniff")
                        .header(header::CONTENT_DISPOSITION, content_disposition(&served.name))
                        .header(header::CONTENT_SECURITY_POLICY, "sandbox")
                        .body(Body::from(served.bytes)).unwrap(),
                    _ => error(404, "deliverable not found"),
                };
            }
            if !path.starts_with("/api/") { return static_file(app, path).await; }
        }
        _ => return error(501, "unsupported method"),
    }
    if is_inbound_hook {
        return dispatch_inbound_hook(app.api.root.clone(), path.trim_start_matches("/api/hooks/").to_string(), request, 10, None, true).await;
    }
    if native_post && path == "/mcp" {
        let bytes = match read_body(request, 4_000_000, 10).await { Ok(b) => b, Err(r) => return r };
        let Ok(message) = serde_json::from_slice::<Value>(&bytes) else {
            return json_response(400, zeno::mcp::error(Value::Null, -32700, "Parse error"));
        };
        if !message.is_object() && !message.is_array() {
            return json_response(400, zeno::mcp::error(Value::Null, -32600, "Invalid Request"));
        }
        let mut api = app.api.clone();
        return match tokio::task::spawn_blocking(move || zeno::mcp::handle(&mut api, &message)).await {
            Ok(Some(v)) => json_response(200, v),
            Ok(None) => Response::builder().status(202).body(Body::empty()).unwrap(),
            Err(_) => error(500, "MCP operation failed; check state before retrying"),
        };
    }
    if native_post && path == "/api/todos/attachments/upload" {
        let params: Vec<_> = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
        let first = |k| params.iter().find(|(p, v)| p == k && !v.is_empty()).map(|(_, v)| v.clone()).unwrap_or_default();
        let (domain, todo_id, name) = (first("domain"), first("todo_id"), first("name"));
        let bytes = match timeout(Duration::from_secs(CHAT_UPLOAD_BODY_TIMEOUT_SECS), to_bytes(request.into_body(), CHAT_UPLOAD_BODY_LIMIT)).await {
            Ok(Ok(b)) => b,
            Ok(Err(_)) => return invalid_attachment(413, &zeno::i18n::t(&app.api.root, "err.attachment_too_large", &[])),
            Err(_) => return error(408, "request body timeout"),
        };
        let root = app.api.root.clone();
        return match tokio::task::spawn_blocking(move || -> std::result::Result<zeno::task_session::InputRef, String> {
            let trimmed_dom = domain.trim();
            if trimmed_dom.is_empty() || trimmed_dom == "all" {
                return Err("domain 必须为单一明确域".into());
            }
            let store = zeno::todos::Todos::new(&root);
            let Some(dom) = store.lookup(trimmed_dom)? else {
                return Err(format!("unknown domain: {trimmed_dom}"));
            };
            let meta = zeno::attachments::store_upload(&root, &dom, &todo_id, &name, &bytes)?;
            let r = zeno::task_session::InputRef::source_attachment(&meta.source_id, &meta.sha256);
            let mut resolved = zeno::task_session::resolve_inputs(&root, &dom, &[r])?;
            resolved.pop().ok_or_else(|| "无法解析上传附件".into())
        }).await {
            Ok(Ok(inp)) => json_response(200, json!({"ok": true, "input": inp})),
            Ok(Err(e)) => invalid_attachment(400, &e),
            Err(_) => error(500, "attachment upload failed"),
        };
    }
    if native_post && let Some((kind, installs)) = plugin_upload(path) {
        let confirmed = installs.then(|| form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "sha256").map(|(_, v)| v.into_owned()).unwrap_or_default());
        let bytes = match timeout(Duration::from_secs(CHAT_UPLOAD_BODY_TIMEOUT_SECS), to_bytes(request.into_body(), MAX_ZIP_BYTES)).await {
            Ok(Ok(b)) => b,
            Ok(Err(_)) => return error(413, &zeno::i18n::t(&app.api.root, "plugin.zip_too_large", &[])),
            Err(_) => return error(408, "request body timeout"),
        };
        let root = app.api.root.clone();
        return run_blocking(move || match (kind, confirmed) {
            (Kind::Collector, Some(sha)) => plugin::install_api(&root, &bytes, &sha),
            (Kind::Collector, None) => plugin::inspect_api(&root, &bytes),
            (Kind::Runner, Some(sha)) => package::install_api(&root, &bytes, &sha),
            (Kind::Runner, None) => package::inspect_api(&root, &bytes),
        },
            "plugin installation failed; check its state before retrying", true).await;
    }
    if native_post && let Some(sid) = upload_session(path) {
        let sid = percent_encoding::percent_decode_str(sid).decode_utf8_lossy().into_owned();
        let name = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "name").map(|(_, v)| v.into_owned()).unwrap_or_default();
        let bytes = match timeout(Duration::from_secs(CHAT_UPLOAD_BODY_TIMEOUT_SECS), to_bytes(request.into_body(), CHAT_UPLOAD_BODY_LIMIT)).await {
            Ok(Ok(b)) => b,
            Ok(Err(_)) => return invalid_attachment(413, &zeno::i18n::t(&app.api.root, "err.attachment_too_large", &[])),
            Err(_) => return error(408, "request body timeout"),
        };
        let root = app.api.root.clone();
        return match tokio::task::spawn_blocking(move || zeno::chat_attachments::upload(&root, &sid, &name, &bytes)).await {
            Ok(Ok(up)) => {
                let mut att = json!(up.meta);
                if let Some(n) = up.text_chars { att["text_chars"] = json!(n); }
                if let Some(note) = up.note { att["note"] = json!(note); }
                json_response(200, json!({"ok": true, "attachment": att}))
            }
            Ok(Err(e)) => invalid_attachment(400, &e),
            Err(_) => error(500, "attachment upload failed"),
        };
    }
    if native_post && path == "/api/chat/ask" {
        let body = match read_json_obj(request, CHAT_ASK_BODY_LIMIT, false).await { Ok(v) => v, Err(r) => return r };
        let ticket = zeno::chat::ChatTicket::new(&body);
        let chat_permit = match timeout(CHAT_PERMIT_WAIT, app.chat_permits.clone().acquire_owned()).await {
            Ok(Ok(p)) => p,
            _ => return busy(429, "chat_busy", &zeno::i18n::t(&app.api.root, "err.chat_busy", &[]), 5),
        };
        let root = app.api.root.clone();
        if body["stream"] == false {
            return run_blocking(move || { let _p = chat_permit; zeno::chat::ask_sync_ticketed(&root, &body, &ticket) }, "chat operation failed", true).await;
        }
        // Start the run and attach this response to its log from seq 0.
        let (sub, rx) = sse_channel();
        tokio::task::spawn_blocking(move || {
            let _p = chat_permit;
            zeno::chat::ask_attached(&root, &body, &ticket, sub);
        });
        return sse_response(rx);
    }
    if native_post && path == "/api/chat/attach" {
        let body = match read_json_obj(request, 100_000, false).await { Ok(v) => v, Err(r) => return r };
        let sid = body["session_id"].as_str().unwrap_or("").trim().to_string();
        if !zeno::chat::valid_session_id(&sid) { return error_tr(&app.api.root, 400, "invalid_session_id"); }
        let after_seq = body["after_seq"].as_u64().unwrap_or(0);
        let (sub, rx) = sse_channel();
        match zeno::chat::run_log(&sid) {
            Some(log) => log.attach(after_seq, sub),
            None => { sub(&Frame::unlogged("error", json!({"ok": false, "code": "no_active_run", "error": zeno::i18n::t(&app.api.root, "err.no_active_run", &[])}))); }
        }
        return sse_response(rx);
    }
    if native_get || native_post || native_put {
        let (path, query) = (path.to_string(), form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).into_owned().collect::<Vec<_>>());
        let body = if native_get { json!({}) } else { match read_json_obj(request, 2_000_000, true).await { Ok(v) => v, Err(r) => return r } };
        let mut api = app.api.clone();
        return run_blocking(move || if native_get { api.get(&path, &query) } else if native_put { api.put(&path, &body) } else { api.post(&path, &body) },
            "native API operation failed; check state before retrying", true).await;
    }
    error(404, "not found")
}

async fn handle(State(app): State<App>, request: Request) -> Response {
    let (headers, head) = (request.headers().clone(), request.method() == Method::HEAD);
    let mut response = route(&app, request).await;
    cors(&mut response, &headers, app.port);
    if head { *response.body_mut() = Body::empty(); }
    response
}

fn hooks_listener_target(method: &Method, path: &str) -> Option<String> {
    if method != Method::POST { return None; }
    let id = path.strip_prefix("/api/hooks/")?;
    (id != "secret" && hooks::valid_hook_id(id)).then(|| id.to_string())
}

async fn hooks_handle(State(app): State<HooksApp>, request: Request) -> Response {
    let Some(hook_id) = hooks_listener_target(request.method(), request.uri().path()) else { return error(404, "not found"); };
    if request.headers().contains_key(header::ORIGIN) { return error(403, "forbidden origin"); }
    let Ok(_permit) = app.permits.clone().try_acquire_owned() else { return busy(503, "hooks_busy", "server busy", 5); };
    let host = request.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    dispatch_inbound_hook(app.root.clone(), hook_id, request, HOOKS_BODY_TIMEOUT_SECS, Some(host), false).await
}

fn hooks_router(root: PathBuf) -> Router {
    Router::new().fallback(hooks_handle).with_state(HooksApp { root, permits: Arc::new(Semaphore::new(HOOKS_MAX_CONCURRENT)) })
}

fn spawn_hooks_listener(root: PathBuf, port: u16) {
    tokio::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => { zeno::events::log_error(&root, &format!("hooks listener bind 127.0.0.1:{port} failed: {e}")); return; }
        };
        println!("Zeno hooks listener on http://127.0.0.1:{port}/api/hooks/<id>");
        if let Err(e) = axum::serve(listener, hooks_router(root.clone())).with_graceful_shutdown(shutdown_signal()).await {
            zeno::events::log_error(&root, &format!("hooks listener stopped: {e}"));
        }
    });
}

#[derive(Parser)]
#[command(about = "Zeno native local API and MCP server")]
struct Args {
    #[arg(long, default_value = "127.0.0.1")] host: String,
    #[arg(long, default_value_t = 3721)] port: u16,
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::legacy::default_root())] root: PathBuf,
    #[arg(long)] web_dist: Option<PathBuf>,
    /// Explore with fictional data in a throwaway root ($TMPDIR/zeno-demo); collectors off, AI auto-triage paused.
    #[arg(long)] demo: bool,
    /// With --demo: wipe and re-seed the demo root.
    #[arg(long, requires = "demo")] reset: bool,
    /// With --demo: data language, en or zh-CN (default: system locale).
    #[arg(long, requires = "demo")] locale: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let matches = Args::command().get_matches();
    let args = Args::from_arg_matches(&matches)?;
    let root_source = zeno::legacy::root_source(&matches, "root");
    zeno::runtime::install_signal_cleanup().map_err(io::Error::other)?;
    let web = args.web_dist.clone().unwrap_or_else(|| zeno::runtime::code_dir().join("web/dist"));
    let root = if args.demo {
        let locale = match args.locale.as_deref() {
            Some(raw) => zeno::i18n::Locale::parse(raw).ok_or_else(|| io::Error::other(format!("--locale must be en or zh-CN, got {raw}")))?,
            None => zeno::runtime::system_default_locale(),
        };
        let root = zeno::demo::prepare(&zeno::demo::default_dir(), locale, args.reset).map_err(io::Error::other)?;
        zeno::root_init::ensure_skeleton(&root).map_err(io::Error::other)?;
        println!("Demo mode ({}): fictional data in {} — collectors off, AI auto-triage paused. Re-seed with --demo --reset.", locale.as_str(), root.display());
        root
    } else {
        zeno::root_init::ensure_skeleton(&args.root).map_err(io::Error::other)?;
        zeno::util::canonicalize(&args.root)?
    };
    eprintln!("zeno-server: data root {} (source: {}), code dir {}", root.display(), if args.demo { "demo" } else { root_source }, zeno::runtime::code_dir().display());
    zeno::root_init::refresh_managed_files(&root);
    zeno::mcp::binding::clear_stale_run_binding(&root);
    match zeno::settings_migration::run(&root) {
        Ok(plan) => {
            for line in &plan.log { println!("settings migration: {line}"); }
            for line in &plan.warnings { zeno::events::eprint("warn", &format!("settings migration warning: {line}")); }
        }
        Err(e) => zeno::events::eprint("error", &format!("settings migration skipped: {e}")),
    }
    zeno::runners::model_cache::warm(&root);
    let listener = TcpListener::bind((args.host.as_str(), args.port)).await?;
    let port = listener.local_addr()?.port();
    zeno::chat::set_permission_url(format!("http://127.0.0.1:{port}/api/chat/permission/request"));
    zeno::chat_spawns::set_spawn_url(format!("http://127.0.0.1:{port}/api/chat/spawn"));
    let held = zeno::chat_queue::pause_all_on_startup(&root);
    if held > 0 { println!("Ask Zeno queue: {held} session queue(s) paused after restart"); }
    // Chat sub-agents: harvest finished ones and run their follow-up turns (index rebuilt from the cards on disk).
    zeno::chat_followup::start_watcher(root.clone());
    let app = App {
        api: Api::new(&root), context: Arc::new(Mutex::new(Context::new(&root))),
        web, port,
        permits: Arc::new(Semaphore::new(64)), chat_permits: zeno::chat::chat_permits(),
    };
    println!("Zeno Console (Rust) listening on http://{}:{port}", args.host);
    match hooks::listener_port(&root) {
        Some(p) if p != port => spawn_hooks_listener(root.clone(), p),
        Some(p) => zeno::events::log_warn(&root, &format!("hooks listener disabled: port {p} is the console port")),
        None => {}
    }
    axum::serve(listener, Router::new().fallback(handle).with_state(app)).with_graceful_shutdown(shutdown_signal()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeno::util::s;
    fn test_app(root: &std::path::Path) -> App {
        App { api: Api::new(root), context: Arc::new(Mutex::new(Context::new(root))), web: root.join("web/dist"), port: 3721, permits: Arc::new(Semaphore::new(4)), chat_permits: Arc::new(Semaphore::new(1)) }
    }
    fn req(m: Method, path: &str, host: &str, headers: &[(&str, &str)], body: &'static str) -> Request {
        let mut b = Request::builder().method(m).uri(path).header(header::HOST, host);
        for (k, v) in headers { b = b.header(*k, *v); }
        b.body(Body::from(body)).unwrap()
    }

    #[tokio::test]
    async fn main_router_rejects_tunnel_forwarding_headers() {
        let root = tempfile::tempdir().unwrap();
        let app = test_app(root.path());
        assert_eq!(route(&app, req(Method::GET, "/api/health", "127.0.0.1:3721", &[], "")).await.status(), 200);
        for name in FORWARDING_HEADERS {
            assert_eq!(route(&app, req(Method::GET, "/api/health", "127.0.0.1:3721", &[(name, "1.2.3.4")], "")).await.status(), 403, "{name}");
        }
        assert_eq!(route(&app, req(Method::POST, "/api/hooks/ci-alerts", "zeno.example.ts.net", &[("content-type", "application/json")], "{}")).await.status(), 403);
    }

    #[tokio::test]
    async fn chat_attachments_are_served_by_id_with_traversal_rejected() {
        let root = tempfile::tempdir().unwrap();
        let png: &[u8] = b"\x89PNG\r\n\x1a\n0000IHDR";
        let dir = root.path().join("state/chat_attachments/s_abc123");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("0123456789abcdef.png"), png).unwrap();
        std::fs::write(root.path().join("state/secret.png"), png).unwrap();
        let app = test_app(root.path());
        let get = |p: &str| req(Method::GET, p, "127.0.0.1:3721", &[], "");
        let ok = route(&app, get("/api/chat/attachments/s_abc123/0123456789abcdef.png")).await;
        assert_eq!((ok.status().as_u16(), ok.headers()[header::CONTENT_TYPE].to_str().unwrap()), (200, "image/png"));
        assert_eq!(to_bytes(ok.into_body(), 1 << 20).await.unwrap().as_ref(), png);
        for (p, code) in [
            ("/api/chat/attachments/s_other1/0123456789abcdef.png", 404), ("/api/chat/attachments/s_abc123/fedcba9876543210.png", 404),
            ("/api/chat/attachments/s_abc123/../secret.png", 400), ("/api/chat/attachments/s_abc123/%2e%2e%2fsecret.png", 400),
            ("/api/chat/attachments/..%2f..%2fstate/0123456789abcdef.png", 400), ("/api/chat/attachments/s_abc123", 400),
        ] {
            assert_eq!(route(&app, get(p)).await.status().as_u16(), code, "{p}");
        }
        assert_eq!(route(&app, req(Method::GET, "/api/chat/attachments/s_abc123/0123456789abcdef.png", "evil.example", &[], "")).await.status(), 403);
    }

    #[tokio::test]
    async fn deliverables_are_downloads_by_index_within_their_domain_only() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        zeno::util::write_json(&r.join("config/domains.json"), &json!({"version": 1, "domains": [{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]})).unwrap();
        let (pid, body) = ("p_dl00000001", "<h1>report</h1>".as_bytes());
        let sha = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(body));
        zeno::util::write_json(&r.join(format!("state/proposals/work/{pid}.json")), &json!({"id": pid, "kind": "task_session", "domain": "work", "status": "executed",
            "payload": {"title": "t", "prompt": "p"}, "receipt": {"runner_id": "codex", "session_id": "ses_1", "delivery": {"delivery_md": true, "files": [
                {"index": 1, "name": "sub/report.html", "size": body.len(), "sha256": sha, "stored": true}, {"index": 2, "name": "big.bin", "size": 9, "stored": false}]}}})).unwrap();
        let files = r.join(format!("state/deliverables/work/{pid}/files"));
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("1"), body).unwrap();
        std::fs::write(files.join("2"), b"123456789").unwrap();
        let app = test_app(r);
        let get = |p: String| req(Method::GET, Box::leak(p.into_boxed_str()), "127.0.0.1:3721", &[], "");
        let ok = route(&app, get(format!("/api/deliverables/work/{pid}/1"))).await;
        let h = ok.headers();
        assert_eq!((ok.status().as_u16(), h[header::CONTENT_TYPE].to_str().unwrap(), h[header::CONTENT_SECURITY_POLICY].to_str().unwrap()), (200, "text/html", "sandbox"));
        assert_eq!(h[header::CONTENT_DISPOSITION].to_str().unwrap(), "attachment; filename*=UTF-8''sub_report.html");
        assert_eq!(to_bytes(ok.into_body(), 1 << 20).await.unwrap().as_ref(), body);
        for p in [format!("/api/deliverables/side/{pid}/1"), format!("/api/deliverables/work/{pid}/2"), format!("/api/deliverables/work/{pid}/report.html"),
            format!("/api/deliverables/work/{pid}/..%2f1"), format!("/api/deliverables/work/{pid}"), format!("/api/deliverables/all/{pid}/1")] {
            assert_eq!(route(&app, get(p.clone())).await.status().as_u16(), 404, "{p}");
        }
        std::fs::write(files.join("1"), b"tampered").unwrap();
        assert_eq!(route(&app, get(format!("/api/deliverables/work/{pid}/1"))).await.status().as_u16(), 404, "content must match the manifest");
    }

    fn upload_req(path: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Request {
        let mut b = Request::builder().method(Method::POST).uri(path).header(header::HOST, "127.0.0.1:3721");
        for (k, v) in headers { b = b.header(*k, *v); }
        b.body(Body::from(body)).unwrap()
    }
    async fn body_json(r: Response) -> Value { serde_json::from_slice(&to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap() }

    #[tokio::test]
    async fn chat_uploads_store_documents_and_serve_them_as_sandboxed_downloads() {
        let root = tempfile::tempdir().unwrap();
        let app = test_app(root.path());
        let octet = [("content-type", "application/octet-stream"), ("origin", "http://127.0.0.1:3721")];
        let name = percent_encoding::utf8_percent_encode("季度 报告.md", percent_encoding::NON_ALPHANUMERIC).to_string();
        let res = route(&app, upload_req(&format!("/api/chat/attachments/s_abc123?name={name}"), &octet, "# 标题\n<script>alert(1)</script>".as_bytes().to_vec())).await;
        assert_eq!(res.status(), 200);
        let doc = body_json(res).await;
        let att = &doc["attachment"];
        assert_eq!((&doc["ok"], &att["name"], &att["kind"], &att["mime"], &att["text_chars"]), (&json!(true), &json!("季度 报告.md"), &json!("file"), &json!("text/markdown"), &json!(30)));
        assert!(att.get("note").is_none());
        let id = att["id"].as_str().unwrap().to_string();

        let got = route(&app, req(Method::GET, &format!("/api/chat/attachments/s_abc123/{id}"), "127.0.0.1:3721", &[], "")).await;
        let h = got.headers();
        assert_eq!((h[header::CONTENT_TYPE].to_str().unwrap(), h[header::CONTENT_SECURITY_POLICY].to_str().unwrap(), h["x-content-type-options"].to_str().unwrap()), ("application/octet-stream", "sandbox", "nosniff"));
        assert_eq!(h[header::CONTENT_DISPOSITION].to_str().unwrap(), "attachment; filename*=UTF-8''%E5%AD%A3%E5%BA%A6%20%E6%8A%A5%E5%91%8A.md");
        for side in [".meta.json", ".extracted.txt"] {
            assert_eq!(route(&app, req(Method::GET, &format!("/api/chat/attachments/s_abc123/{id}{side}"), "127.0.0.1:3721", &[], "")).await.status(), 400, "{side}");
        }
        // Images keep their inline image response.
        let png = b"\x89PNG\r\n\x1a\n0000IHDR".to_vec();
        let img = body_json(route(&app, upload_req("/api/chat/attachments/s_abc123?name=a.png", &octet, png)).await).await;
        assert_eq!(img["attachment"]["kind"], json!("image"));
        assert!(img["attachment"].get("text_chars").is_none());
        let got = route(&app, req(Method::GET, &format!("/api/chat/attachments/s_abc123/{}", s(&img["attachment"]["id"])), "127.0.0.1:3721", &[], "")).await;
        assert!(got.headers()[header::CONTENT_TYPE] == "image/png" && got.headers().get(header::CONTENT_DISPOSITION).is_none());

        let ole = [&[0xD0u8, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1][..], &[0u8; 32]].concat();
        for (path, body, want) in [
            ("/api/chat/attachments/s_abc123?name=old.doc", ole, "另存为"),
            ("/api/chat/attachments/s_abc123?name=bin.txt", b"\x7fELF\0\0\x01".to_vec(), "二进制"),
            ("/api/chat/attachments/..%2fx?name=a.txt", b"hi".to_vec(), "会话"),
            ("/api/chat/attachments/s_abc123?name=a.txt", vec![], "为空"),
        ] {
            let res = route(&app, upload_req(path, &octet, body)).await;
            assert_eq!(res.status(), 400, "{path}");
            let err = body_json(res).await;
            assert!(err["code"] == "invalid_attachment" && s(&err["error"]).contains(want), "{path}: {err}");
        }
        let res = route(&app, upload_req("/api/chat/attachments/s_abc123?name=big.txt", &octet, vec![b'a'; CHAT_UPLOAD_BODY_LIMIT + 1])).await;
        assert_eq!(res.status(), 413);
        assert_eq!(body_json(res).await["code"], json!("invalid_attachment"));
        // Cross-origin / foreign host / non-octet-stream uploads never reach the handler.
        let ok_body = || b"hi".to_vec();
        assert_eq!(route(&app, upload_req("/api/chat/attachments/s_abc123?name=a.txt", &[("content-type", "application/octet-stream"), ("origin", "http://evil.example")], ok_body())).await.status(), 403);
        assert_eq!(route(&app, upload_req("/api/chat/attachments/s_abc123?name=a.txt", &[("content-type", "text/plain")], ok_body())).await.status(), 415);
        assert_eq!(route(&app, upload_req("/api/chat/attachments/s_abc123?name=a.txt", &[("content-type", "application/json")], ok_body())).await.status(), 415);
        let mut foreign = upload_req("/api/chat/attachments/s_abc123?name=a.txt", &[("content-type", "application/octet-stream")], ok_body());
        foreign.headers_mut().insert(header::HOST, HeaderValue::from_static("evil.example"));
        assert_eq!(route(&app, foreign).await.status(), 403);
        assert_eq!(std::fs::read_dir(root.path().join("state/chat_attachments/s_abc123")).unwrap().count(), 5, "md + 2 sidecars, png + meta");
    }

    /// A plugin package for this computer around one shell script.
    fn plugin_zip(protocol: &str, script: &str) -> Vec<u8> {
        use std::io::Write;
        let doc = json!({"protocol": protocol, "channel": "wechat", "id": "demo", "label": "Demo", "version": "1.0", "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
            "command": "run.sh", "files": [{"path": "run.sh", "sha256": zeno::util::sha256(script, 64), "executable": true}]});
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (name, text) in [("plugin.json", doc.to_string()), ("run.sh", script.to_string())] {
            w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(text.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    /// Only same-origin octet-stream bodies of a sane size reach the package check.
    async fn assert_raw_plugin_upload(app: &App, paths: &[&str], zip: &[u8]) {
        let octet = [("content-type", "application/octet-stream"), ("origin", "http://127.0.0.1:3721")];
        for path in paths {
            for ct in ["application/json", "application/x-www-form-urlencoded", "multipart/form-data; boundary=x", "text/plain", "application/zip"] {
                assert_eq!(route(app, upload_req(path, &[("content-type", ct)], zip.to_vec())).await.status(), 415, "{path} {ct}");
            }
            assert_eq!(route(app, upload_req(path, &[octet[0], ("origin", "http://evil.example")], zip.to_vec())).await.status(), 403);
            let mut foreign = upload_req(path, &octet[..1], zip.to_vec());
            foreign.headers_mut().insert(header::HOST, HeaderValue::from_static("evil.example"));
            assert_eq!(route(app, foreign).await.status(), 403);
            let res = route(app, upload_req(path, &octet, vec![0; MAX_ZIP_BYTES + 1])).await;
            assert_eq!(res.status(), 413);
            let doc = body_json(res).await;
            assert!(doc["ok"] == false && s(&doc["error"]).contains("64 MB"), "{doc}");
            let res = route(app, upload_req(path, &octet, b"no zip".to_vec())).await;
            assert_eq!(res.status(), 400);
            assert!(body_json(res).await["error"].is_string());
        }
    }

    #[tokio::test]
    async fn collector_plugin_packages_are_raw_uploads() {
        let root = tempfile::tempdir().unwrap();
        let app = test_app(root.path());
        let octet = [("content-type", "application/octet-stream"), ("origin", "http://127.0.0.1:3721")];
        let zip = plugin_zip("zeno-collector-v1", "#!/bin/sh\ncase \"$1\" in\nmanifest) echo '{\"protocol\":\"zeno-collector-v1\",\"channel\":\"wechat\",\"id\":\"demo\",\"version\":\"1.0\"}' ;;\n*) echo '{\"state\":\"ready\"}' ;;\nesac\n");
        let (inspect, install) = ("/api/wechat/plugin/inspect", format!("/api/wechat/plugin/install?sha256={}", zeno::util::sha256(&zip, 64)));
        assert_raw_plugin_upload(&app, &[inspect, &install], &zip).await;
        assert!(!root.path().join("state/plugins/wechat-app").exists());
        let res = route(&app, upload_req(inspect, &octet, zip.clone())).await;
        assert_eq!(res.status(), 200);
        let doc = body_json(res).await;
        assert_eq!((&doc["ok"], &doc["package"]["label"], &doc["package"]["size"], &doc["installed"]), (&json!(true), &json!("Demo"), &json!(zip.len()), &Value::Null));
        // Without the confirmed checksum nothing is installed.
        assert_eq!(route(&app, upload_req("/api/wechat/plugin/install", &octet, zip.clone())).await.status(), 400);
        #[cfg(unix)]
        {
            let res = route(&app, upload_req(&install, &octet, zip)).await;
            assert_eq!(res.status(), 200);
            let doc = body_json(res).await;
            assert_eq!((&doc["installed"]["id"], &doc["check"]["state"]), (&json!("demo"), &json!("ready")), "{doc}");
            let got = body_json(route(&app, req(Method::GET, "/api/wechat/plugin", "127.0.0.1:3721", &[], "")).await).await;
            assert_eq!(got["installed"], doc["installed"]);
        }
    }

    #[tokio::test]
    async fn runner_plugin_packages_are_raw_uploads() {
        let root = tempfile::tempdir().unwrap();
        let app = test_app(root.path());
        let octet = [("content-type", "application/octet-stream"), ("origin", "http://127.0.0.1:3721")];
        let json_ct = [("content-type", "application/json"), ("origin", "http://127.0.0.1:3721")];
        let zip = plugin_zip("zeno-runner-v1", "#!/bin/sh\necho '{\"protocol\":\"zeno-runner-v1\",\"id\":\"external:demo\",\"label\":\"Demo\"}'\n");
        let (inspect, install, uninstall) = ("/api/runners/plugin/inspect", format!("/api/runners/plugin/install?sha256={}", zeno::util::sha256(&zip, 64)), "/api/runners/plugin/uninstall");
        assert_raw_plugin_upload(&app, &[inspect, &install], &zip).await;
        let doc = body_json(route(&app, upload_req(inspect, &octet, zip.clone())).await).await;
        assert_eq!((&doc["ok"], &doc["package"]["id"], &doc["package"]["size"], &doc["installed"]), (&json!(true), &json!("demo"), &json!(zip.len()), &Value::Null));
        assert_eq!(route(&app, upload_req("/api/runners/plugin/install", &octet, zip.clone())).await.status(), 400);
        assert!(!root.path().join("state/plugins/runners").exists());
        let remove = |headers: &[(&str, &str)]| req(Method::POST, uninstall, "127.0.0.1:3721", headers, r#"{"id":"demo"}"#);
        assert_eq!(route(&app, remove(&[("content-type", "application/json"), ("origin", "http://evil.example")])).await.status(), 403);
        assert_eq!(route(&app, remove(&[("content-type", "text/plain")])).await.status(), 415);
        assert_eq!(route(&app, remove(&json_ct)).await.status(), 400, "nothing installed");
        #[cfg(unix)]
        {
            let res = route(&app, upload_req(&install, &octet, zip)).await;
            assert_eq!(res.status(), 200);
            let mut doc = body_json(res).await;
            assert_eq!(doc.as_object_mut().unwrap().remove("installed_id"), Some(json!("external:demo")));
            assert_eq!(doc, body_json(route(&app, req(Method::GET, "/api/runners", "127.0.0.1:3721", &[], "")).await).await);
            assert!(doc["external"]["demo"]["command"] == "plugin:demo" && doc["active"] != "external:demo", "{doc}");
            let res = route(&app, remove(&json_ct)).await;
            assert_eq!(res.status(), 200);
            assert_eq!(body_json(res).await["external"], json!({}));
        }
    }

    #[tokio::test]
    async fn locale_route_supports_put_json_only_and_cors_allows_put() {
        let root = tempfile::tempdir().unwrap();
        zeno::util::write_json(&root.path().join("config/domains.json"), &json!({"version": 1, "domains": [{"id": "personal", "label": "Personal", "is_default": true}]})).unwrap();
        let app = test_app(root.path());
        let json_ct = [("content-type", "application/json")];
        let got = body_json(route(&app, req(Method::GET, "/api/settings/locale", "127.0.0.1:3721", &[], "")).await).await;
        assert!(got["ok"] == true && got["locale"].is_string() && got["source"].is_string(), "{got}");
        let put = route(&app, req(Method::PUT, "/api/settings/locale", "127.0.0.1:3721", &json_ct, r#"{"locale":"en"}"#)).await;
        assert_eq!(put.status(), 200);
        assert_eq!(body_json(put).await, json!({"ok": true, "locale": "en", "source": "config"}));
        let bad = route(&app, req(Method::PUT, "/api/settings/locale", "127.0.0.1:3721", &json_ct, r#"{"locale":"xx"}"#)).await;
        assert_eq!(bad.status(), 400);
        assert_eq!(body_json(bad).await["code"], "invalid_locale");
        assert_eq!(route(&app, req(Method::PUT, "/api/settings/locale", "127.0.0.1:3721", &[("content-type", "text/plain")], r#"{"locale":"en"}"#)).await.status(), 415);
        assert_eq!(route(&app, req(Method::PUT, "/api/settings/locale", "127.0.0.1:3721", &[("content-type", "application/json"), ("origin", "http://evil.example")], "{}")).await.status(), 403);
        // Runs a local command: foreign origins and hosts and CORS-simple bodies never reach it.
        let probe = "/api/wechat/plugin/test";
        for (host, headers, status) in [
            ("127.0.0.1:3721", vec![("content-type", "application/json"), ("origin", "http://evil.example")], 403),
            ("evil.example", vec![("content-type", "application/json")], 403), ("127.0.0.1:3721", vec![("content-type", "text/plain")], 415),
            ("127.0.0.1:3721", vec![("content-type", "application/json"), ("origin", "http://127.0.0.1:3721")], 200),
        ] { assert_eq!(route(&app, req(Method::POST, probe, host, &headers, "{}")).await.status(), status); }
        let missing = body_json(route(&app, req(Method::DELETE, "/api/settings/locale", "127.0.0.1:3721", &[], "")).await).await;
        assert_eq!((&missing["code"], &missing["error"]), (&json!("not_implemented"), &json!("unsupported method")));
        let mut res = json_response(200, json!({}));
        let mut h = HeaderMap::new();
        h.insert(header::ORIGIN, HeaderValue::from_static("http://127.0.0.1:5173"));
        cors(&mut res, &h, 3721);
        assert!(res.headers()[header::ACCESS_CONTROL_ALLOW_METHODS].to_str().unwrap().contains("PUT"));
    }

    #[tokio::test]
    async fn chat_steer_route_is_json_only_origin_checked_and_409s_without_a_run() {
        let root = tempfile::tempdir().unwrap();
        let app = test_app(root.path());
        let body = r#"{"session_id":"s_route01","message":"补充一句"}"#;
        let post = |headers: &[(&str, &str)]| req(Method::POST, "/api/chat/steer", "127.0.0.1:3721", headers, body);
        let res = route(&app, post(&[("content-type", "application/json"), ("origin", "http://127.0.0.1:3721")])).await;
        assert_eq!(res.status(), 409);
        let doc = body_json(res).await;
        assert!(doc["ok"] == false && doc["code"] == "no_active_run", "{doc}");
        assert_eq!(route(&app, post(&[("content-type", "application/json"), ("origin", "http://evil.example")])).await.status(), 403);
        assert_eq!(route(&app, post(&[("content-type", "text/plain")])).await.status(), 415);
        let bad = req(Method::POST, "/api/chat/steer", "127.0.0.1:3721", &[("content-type", "application/json")], r#"{"session_id":"s_route01","message":"x","attachment_ids":["0123456789abcdef.png"]}"#);
        assert_eq!(body_json(route(&app, bad).await).await["code"], "has_attachments");
    }

    #[tokio::test]
    async fn cancelling_a_wechat_suggestion_works_while_the_server_is_busy() {
        let root = tempfile::tempdir().unwrap();
        let app = App { permits: Arc::new(Semaphore::new(0)), ..test_app(root.path()) };
        let post = |path: &str| req(Method::POST, path, "127.0.0.1:3721", &[("content-type", "application/json")], r#"{"run_id":"r1"}"#);
        assert_eq!(route(&app, post("/api/wechat/routing/suggest")).await.status(), 503);
        let res = route(&app, post("/api/wechat/routing/suggest/cancel")).await;
        assert_eq!(res.status(), 200);
        assert_eq!(body_json(res).await, json!({"ok": true, "cancelled": false}));
    }

    #[tokio::test]
    async fn chat_attach_and_active_routes_validate_and_report_no_run() {
        let root = tempfile::tempdir().unwrap();
        let app = test_app(root.path());
        let json_ct = [("content-type", "application/json"), ("origin", "http://127.0.0.1:3721")];
        let res = route(&app, req(Method::POST, "/api/chat/attach", "127.0.0.1:3721", &json_ct, r#"{"session_id":"s_none01"}"#)).await;
        assert_eq!((res.status().as_u16(), res.headers()[header::CONTENT_TYPE].to_str().unwrap()), (200, "text/event-stream; charset=utf-8"));
        let text = String::from_utf8(to_bytes(res.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
        assert!(text.starts_with("event: error\ndata: ") && text.contains("\"no_active_run\""), "{text}");
        assert_eq!(route(&app, req(Method::POST, "/api/chat/attach", "127.0.0.1:3721", &json_ct, r#"{"session_id":"../x"}"#)).await.status(), 400);
        assert_eq!(route(&app, req(Method::POST, "/api/chat/attach", "127.0.0.1:3721", &[("content-type", "application/json"), ("origin", "http://evil.example")], r#"{"session_id":"s_none01"}"#)).await.status(), 403);
        assert_eq!(route(&app, req(Method::POST, "/api/chat/attach", "127.0.0.1:3721", &[("content-type", "text/plain")], r#"{"session_id":"s_none01"}"#)).await.status(), 415);
        let active = body_json(route(&app, req(Method::GET, "/api/chat/active?session_id=s_none01", "127.0.0.1:3721", &[], "")).await).await;
        assert!(active["ok"] == true && active["run"].is_null(), "{active}");
        let queue = body_json(route(&app, req(Method::GET, "/api/chat/queue?session_id=s_none01", "127.0.0.1:3721", &[], "")).await).await;
        assert_eq!(queue, json!({"ok": true, "queue": {"items": [], "paused": false}}));
        let bad = body_json(route(&app, req(Method::POST, "/api/chat/handoff_session", "127.0.0.1:3721", &json_ct, r#"{"session_id":"s_none01","domain":"all"}"#)).await).await;
        assert_eq!(bad["code"], "domain_required");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn chat_ask_stream_and_attach_replay_the_same_run_log() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        std::fs::create_dir_all(r.join("config")).unwrap();
        std::fs::write(r.join("config/domains.json"), r#"{"version":1,"domains":[{"id":"personal","label":"Personal","is_default":true}]}"#).unwrap();
        let gate = r.join("gate");
        let delta = json!({"event": "step_update", "step_update": {"step_index": 1, "state": "DONE", "step_type": "agent_response", "text_delta": "在看。\n"}});
        let result = json!({"event": "result", "result": {"status": "SUCCESS", "response": "在看。"}});
        let script = format!("#!/bin/sh\nIFS= read -r line\nprintf '%s\\n' '{delta}'\nwhile [ ! -f '{}' ]; do sleep 0.05; done\nprintf '%s\\n' '{result}'\n", gate.display());
        let fake = r.join("fake-agy.sh");
        std::fs::write(&fake, script).unwrap();
        zeno::platform::set_executable(&fake);
        std::fs::write(r.join("config/brain.json"), json!({"mode": "local_cli", "provider": "agy", "binary": fake}).to_string()).unwrap();
        let app = test_app(r);
        let json_ct = [("content-type", "application/json")];
        let ask = route(&app, req(Method::POST, "/api/chat/ask", "127.0.0.1:3721", &json_ct, r#"{"domain":"personal","message":"你好","session_id":"s_srv001"}"#)).await;
        let ask_body = tokio::spawn(async move { to_bytes(ask.into_body(), 1 << 22).await.unwrap() });
        let mut run = Value::Null;
        for _ in 0..200 {
            run = body_json(route(&app, req(Method::GET, "/api/chat/active?session_id=s_srv001", "127.0.0.1:3721", &[], "")).await).await["run"].clone();
            if !run.is_null() { break; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(run["origin"] == "console" && run["user"]["text"] == "你好", "{run}");
        let attach = route(&app, req(Method::POST, "/api/chat/attach", "127.0.0.1:3721", &json_ct, r#"{"session_id":"s_srv001","after_seq":1}"#)).await;
        let attach_body = tokio::spawn(async move { to_bytes(attach.into_body(), 1 << 22).await.unwrap() });
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::fs::write(&gate, "go").unwrap();
        let (ask_text, attach_text) = (String::from_utf8(ask_body.await.unwrap().to_vec()).unwrap(), String::from_utf8(attach_body.await.unwrap().to_vec()).unwrap());
        assert!(ask_text.starts_with("id: 1\nevent: run_started\n") && ask_text.contains("event: done\n"), "{ask_text}");
        assert!(attach_text.starts_with("id: 2\n") && attach_text.trim_end().ends_with('}') && attach_text.contains("event: done\n"), "{attach_text}");
        let ids = |t: &str| t.lines().filter_map(|l| l.strip_prefix("id: ")).map(|n| n.parse::<u64>().unwrap()).collect::<Vec<_>>();
        assert_eq!(ids(&attach_text), ids(&ask_text)[1..].to_vec());
    }

    #[test]
    fn hooks_listener_only_routes_post_hook_ids() {
        assert_eq!(hooks_listener_target(&Method::POST, "/api/hooks/ci-alerts").as_deref(), Some("ci-alerts"));
        for (m, p) in [(Method::GET, "/api/hooks/ci-alerts"), (Method::POST, "/api/hooks/secret"), (Method::POST, "/api/hooks"), (Method::POST, "/api/hooks/"), (Method::POST, "/api/hooks/a/b"), (Method::POST, "/api/hooks/../config"), (Method::POST, "/api/chat/ask"), (Method::POST, "/mcp"), (Method::POST, "/api/config"), (Method::GET, "/")] {
            assert!(hooks_listener_target(&m, p).is_none(), "{m} {p}");
        }
    }

    #[tokio::test]
    async fn files_preview_and_raw_http_routes_enforce_magic_byte_inline_safety_and_domain_scope() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        zeno::util::write_json(
            &r.join("config/domains.json"),
            &json!({"domains": [{"id": "work", "inbox_dir": "inbox/work"}, {"id": "side", "inbox_dir": "inbox/side", "is_default": true}]}),
        )
        .unwrap();
        zeno::util::write_json(&r.join("config/wechat_policy.json"), &json!({"redaction_mode": "standard"})).unwrap();

        let png = b"\x89PNG\r\n\x1a\n0000IHDR";
        let img = zeno::attachments::store_bytes(r, "work", "om_f1", "feishu", "截图.png", png, zeno::attachments::Match::exact()).unwrap();
        let html_spoof = zeno::attachments::store_bytes(r, "work", "om_f2", "feishu", "trap.png", b"<script>alert(1)</script>", zeno::attachments::Match::exact()).unwrap();

        let app = test_app(r);
        let inline_img = route(
            &app,
            req(
                Method::GET,
                &format!("/api/files/raw?kind=source_attachment&domain=work&source_id=om_f1&attachment_id={}&inline=1", img.sha256),
                "127.0.0.1:3721",
                &[],
                "",
            ),
        )
        .await;
        assert_eq!(inline_img.status(), 200);
        assert_eq!(inline_img.headers()[header::CONTENT_TYPE].to_str().unwrap(), "image/png");
        assert!(inline_img.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("inline;"));

        let spoof_res = route(
            &app,
            req(
                Method::GET,
                &format!("/api/files/raw?kind=source_attachment&domain=work&source_id=om_f2&attachment_id={}&inline=1", html_spoof.sha256),
                "127.0.0.1:3721",
                &[],
                "",
            ),
        )
        .await;
        assert_eq!(spoof_res.status(), 200);
        assert_eq!(spoof_res.headers()[header::CONTENT_TYPE].to_str().unwrap(), "application/octet-stream");
        assert_eq!(spoof_res.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap(), "sandbox");
        assert!(spoof_res.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment;"));

        // Cross-domain is 404.
        let cross = route(
            &app,
            req(
                Method::GET,
                &format!("/api/files/preview?kind=source_attachment&domain=side&source_id=om_f1&attachment_id={}", img.sha256),
                "127.0.0.1:3721",
                &[],
                "",
            ),
        )
        .await;
        assert_eq!(cross.status(), 404);
    }

    #[tokio::test]
    async fn hooks_router_404s_everything_but_hook_posts() {
        let root = tempfile::tempdir().unwrap();
        let state = || State(HooksApp { root: root.path().to_path_buf(), permits: Arc::new(Semaphore::new(HOOKS_MAX_CONCURRENT)) });
        for (m, p) in [(Method::POST, "/mcp"), (Method::POST, "/api/chat/ask"), (Method::GET, "/api/health"), (Method::POST, "/api/hooks/secret")] {
            assert_eq!(hooks_handle(state(), req(m.clone(), p, "127.0.0.1:3722", &[], "{}")).await.status(), 404, "{m} {p}");
        }
        assert_eq!(hooks_handle(state(), req(Method::POST, "/api/hooks/ci-alerts", "zeno.example.ts.net", &[("x-forwarded-for", "1.2.3.4")], "{}")).await.status(), 404);
    }
}
