//! Remote listener for paired devices (design remote-access.md): its own loopback port, off by default. A private
//! network such as Tailscale Serve terminates TLS and forwards to it; every request passes host, token and allowlist
//! checks here before it reaches the shared `dispatch`. Messages and new to-dos can carry a send id, so a retry after a lost
//! connection is not a second message; streams are kept alive for the phone's read timeout. The console port keeps its own, unchanged checks.
use super::*;
use axum::http::StatusCode;
use flate2::{Compression, write::GzEncoder};
use std::io::Write;
use tokio::{sync::{OwnedSemaphorePermit, watch}, task::{JoinHandle, spawn_blocking}, time::{Instant, MissedTickBehavior, interval_at}};
use zeno::remote::{self, Listener, chat::{Claim, DeviceAsk, Sends, valid_send_id}, config::{self, RemoteConfig}, devices::{self, PairError}, events, policy};

const MAX_CONCURRENT: usize = 32;
const MAX_STREAMS: usize = 16;
const PAIR_BODY_LIMIT: usize = 8 * 1024;
/// Same as the shared handlers.
const JSON_BODY_LIMIT: usize = 2_000_000;
/// Mobile uplinks over high-RTT relays need more than a few seconds for larger JSON bodies.
const JSON_BODY_TIMEOUT_SECS: u64 = 30;
/// An upload over a slow mobile connection takes longer than one from the console.
const UPLOAD_BODY_TIMEOUT_SECS: u64 = 120;
const GZIP_MIN_BYTES: usize = 512;
const GZIP_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Desktop-only `/api/overview` fields the mobile client ignores (hundreds of KB of console telemetry/channel state).
const OVERVIEW_CONSOLE_KEYS: [&str; 12] = ["event_state", "channels", "converted_message_ids", "brain", "health", "sync_status", "events_config", "schedules", "daemons", "daemons_error", "sources_error", "merge_hints"];
/// Large proposal receipt fields only shown in the desktop console; mobile reads `session_id`, `design_phase`, `delivery`, and `workspace_reclaimed_at`.
const RECEIPT_CONSOLE_KEYS: [&str; 2] = ["reference_block", "result_summary"];
const SEND_ID_HEADER: &str = "x-zeno-send-id";
/// Messages that are refused as a repeat when the device sends the same `SEND_ID_HEADER` again.
const SEND_PATHS: [&str; 6] = ["/api/chat/ask", "/api/chat/steer", "/api/chat/queue", "/api/sessions/send", "/api/proposals/session/followup", "/api/todos/add"];
/// Chunks buffered for a slow device before its stream stops reading from the source.
const STREAM_BUFFER: usize = 32;
/// A device that takes nothing for this long is dropped (it can reattach), so the source cannot queue without limit.
const STREAM_STALL: Duration = Duration::from_secs(60);
/// A stream without news for this long gets a comment, so the device does not take a silent tool step for a dead connection.
const KEEP_ALIVE: Duration = Duration::from_secs(25);
const SUPERVISE_EVERY: Duration = Duration::from_secs(2);
/// A public entry point (Funnel, Cloudflare) is out of scope: only a private network may forward here.
const PUBLIC_ENTRY_HEADERS: [&str; 3] = ["tailscale-funnel-request", "cf-ray", "cf-connecting-ip"];
/// Endpoints that answer with a stream; a stream permit is taken first, so a refusal never leaves a started run behind.
const STREAM_PATHS: [&str; 4] = ["/api/chat/ask", "/api/chat/attach", "/api/proposals/session/stream", "/api/remote/events"];

#[derive(Clone)]
struct RemoteApp { app: App, permits: Arc<Semaphore>, streams: Arc<Semaphore>, sends: Arc<Sends>, stop: watch::Receiver<bool> }
impl RemoteApp {
    fn new(app: App, stop: watch::Receiver<bool>) -> Self { Self { app, permits: Arc::new(Semaphore::new(MAX_CONCURRENT)), streams: Arc::new(Semaphore::new(MAX_STREAMS)), sends: Arc::default(), stop } }
}

async fn handle(State(remote): State<RemoteApp>, request: Request) -> Response {
    // In a task of its own: a device that hangs up early cannot skip the audit line of what it started.
    tokio::spawn(serve(remote, request)).await.unwrap_or_else(|_| error(500, "remote request failed"))
}

async fn serve(remote: RemoteApp, request: Request) -> Response {
    let (method, path, root) = (request.method().clone(), request.uri().path().to_string(), remote.app.api.root.clone());
    let mut device_id = String::new();
    let response = answer(&remote, request, &mut device_id).await;
    if method == Method::POST {
        let status = response.status().as_u16();
        let _ = spawn_blocking(move || remote::audit(&root, &device_id, "POST", &path, status)).await;
    }
    response
}

fn check_headers(headers: &HeaderMap, cfg: &RemoteConfig) -> Result<(), Response> {
    if [header::HOST, header::AUTHORIZATION, header::CONTENT_TYPE, header::ORIGIN].iter().any(|n| headers.get_all(n).iter().count() > 1) {
        return Err(error(400, "duplicate request header"));
    }
    if !headers.get(header::HOST).and_then(|v| v.to_str().ok()).is_some_and(|h| config::host_ok(cfg, h)) { return Err(error(403, "forbidden host")); }
    // No browser client exists, so there is no origin to trust.
    if headers.contains_key(header::ORIGIN) { return Err(error(403, "forbidden origin")); }
    if PUBLIC_ENTRY_HEADERS.iter().any(|h| headers.contains_key(*h)) { return Err(error(403, "public entry points are not accepted")); }
    Ok(())
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let (scheme, token) = headers.get(header::AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then(|| token.to_string())
}

async fn answer(remote: &RemoteApp, mut request: Request, device_id: &mut String) -> Response {
    let root = remote.app.api.root.clone();
    // Read per request: a connection kept open from before remote access was switched off gets nothing.
    let r = root.clone();
    let Ok(Ok(cfg)) = spawn_blocking(move || config::load(&r)).await else { return error(404, "not found") };
    if !cfg.enabled { return error(404, "not found"); }
    if let Err(r) = check_headers(request.headers(), &cfg) { return r; }
    let Ok(_permit) = remote.permits.clone().try_acquire_owned() else { return busy(503, "remote_busy", "server busy", 5) };
    let want_gzip = accepts_gzip(request.headers());
    let (method, path) = (request.method().clone(), request.uri().path().to_string());
    if method == Method::POST && path == "/api/remote/pair" { return pair(root, request, device_id).await; }

    let Some(token) = bearer(request.headers()) else { return error_tr(&root, 401, "unauthorized") };
    request.headers_mut().remove(header::AUTHORIZATION);
    let r = root.clone();
    let Ok(Some(device)) = spawn_blocking(move || devices::authenticate(&r, &token)).await else { return error_tr(&root, 401, "unauthorized") };
    *device_id = device.id.clone();
    let Some(scope) = policy::required_scope(method.as_str(), &path) else { return error(404, "not found") };
    if !device.scopes.contains(&scope) { return error_tr(&root, 403, "scope_required"); }
    let stream_permit = if STREAM_PATHS.contains(&path.as_str()) {
        let Ok(p) = remote.streams.clone().try_acquire_owned() else { return busy(503, "streams_busy", "too many open streams", 5) };
        Some(p)
    } else { None };

    let response = match path.as_str() {
        "/api/remote/me" => json_response(200, json!({"ok": true, "device": {"id": device.id, "name": device.name, "scopes": device.scopes},
            "version": env!("CARGO_PKG_VERSION"), "server_time": zeno::util::iso_now()})),
        "/api/remote/events" => {
            let after = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "after").map(|(_, v)| v.into_owned()).unwrap_or_default();
            let (tx, rx) = mpsc::unbounded_channel();
            tokio::spawn(stream_events(root.clone(), after, tx));
            sse_response(rx)
        }
        "/api/proposals/session/approve" | "/api/task_groups/approve" => match exact_approval(&root, &path, request).await {
            Ok(request) => dispatch(&remote.app, request).await,
            Err(r) => return r,
        },
        p if policy::is_plan_approval(p) => match exact_approval(&root, p, request).await {
            Ok(request) => dispatch(&remote.app, request).await,
            Err(r) => return r,
        },
        p if method == Method::POST && SEND_PATHS.contains(&p) => match plain_message(&root, request).await {
            Ok(request) => send_once(remote, &device.id, request).await,
            Err(r) => r,
        },
        p if method == Method::POST && upload_session(p).is_some() => match buffered(request, CHAT_UPLOAD_BODY_LIMIT, UPLOAD_BODY_TIMEOUT_SECS).await {
            Ok(request) => dispatch(&remote.app, request).await,
            Err(r) if r.status() == 413 => invalid_attachment(413, &zeno::i18n::t(&root, "err.attachment_too_large", &[])),
            Err(r) => r,
        },
        _ => dispatch(&remote.app, request).await,
    };
    if !response.headers().get(header::CONTENT_TYPE).is_some_and(|v| v.as_bytes().starts_with(b"text/event-stream")) {
        let response = if method == Method::GET { slim_response(&path, response).await } else { response };
        return if want_gzip { maybe_gzip(response).await } else { response };
    }
    // Only STREAM_PATHS stream; anything else would run unsupervised, so it is refused.
    let Some(permit) = stream_permit else { return error(500, "unexpected stream") };
    supervised_stream(root, device.id, permit, remote.stop.clone(), response)
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    let (mut explicit, mut wildcard) = (None, None);
    for raw in headers.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()) {
        for item in raw.split(',') {
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or("").trim();
            if coding.is_empty() { continue; }
            let q = parts.find_map(|p| {
                let (k, v) = p.split_once('=')?;
                k.trim().eq_ignore_ascii_case("q").then(|| v.trim().parse::<f32>().ok())?
            }).unwrap_or(1.0);
            if coding.eq_ignore_ascii_case("gzip") { explicit = Some(q > 0.0); }
            else if coding == "*" { wildcard = Some(q > 0.0); }
        }
    }
    explicit.or(wildcard).unwrap_or(false)
}

fn is_compressible_type(headers: &HeaderMap) -> bool {
    let Some(ct) = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) else { return false };
    let mime = ct.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("application/json")
        || mime.eq_ignore_ascii_case("image/svg+xml")
        || (mime.len() >= 5 && mime[..5].eq_ignore_ascii_case("text/") && !mime.eq_ignore_ascii_case("text/event-stream"))
}

fn strip_proposal_receipt(item: &mut Value) {
    if let Some(receipt) = item.get_mut("receipt").and_then(Value::as_object_mut) {
        for key in RECEIPT_CONSOLE_KEYS { receipt.remove(key); }
    }
}

fn strip_group_receipts(group: &mut Value) {
    if let Some(children) = group.get_mut("children").and_then(Value::as_array_mut) {
        for item in children { strip_proposal_receipt(item); }
    }
    if let Some(review) = group.get_mut("review") { strip_proposal_receipt(review); }
}

/// Drops desktop-console-only payload bloat on the remote listener while keeping every field mobile uses.
async fn slim_response(path: &str, response: Response) -> Response {
    if response.status() != StatusCode::OK
        || !matches!(path, "/api/overview" | "/api/proposals" | "/api/task_groups")
        || !response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|ct| ct.starts_with("application/json"))
    {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, GZIP_MAX_BYTES).await else { return error(500, "remote response failed") };
    let Ok(mut doc) = serde_json::from_slice::<Value>(&bytes) else { return Response::from_parts(parts, Body::from(bytes)) };
    match path {
        "/api/overview" => if let Some(obj) = doc.as_object_mut() {
            for key in OVERVIEW_CONSOLE_KEYS { obj.remove(key); }
        },
        "/api/proposals" => if let Some(list) = doc.get_mut("proposals").and_then(Value::as_array_mut) {
            for item in list { strip_proposal_receipt(item); }
        },
        "/api/task_groups" => {
            if let Some(groups) = doc.get_mut("groups").and_then(Value::as_array_mut) {
                for g in groups { strip_group_receipts(g); }
            }
            strip_group_receipts(&mut doc);
        }
        _ => {}
    }
    let out = serde_json::to_vec(&doc).unwrap_or_else(|_| bytes.to_vec());
    parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(out.len()));
    Response::from_parts(parts, Body::from(out))
}

async fn maybe_gzip(response: Response) -> Response {
    let status = response.status();
    if matches!(status, StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED)
        || response.headers().contains_key(header::CONTENT_ENCODING)
        || response.headers().contains_key(header::CONTENT_DISPOSITION)
        || !is_compressible_type(response.headers())
    {
        return response;
    }
    if response.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<usize>().ok()).is_some_and(|n| !(GZIP_MIN_BYTES..=GZIP_MAX_BYTES).contains(&n)) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, GZIP_MAX_BYTES).await else { return error(500, "remote response failed") };
    if bytes.len() < GZIP_MIN_BYTES { return Response::from_parts(parts, Body::from(bytes)); }
    let mut encoder = GzEncoder::new(Vec::with_capacity(bytes.len() / 3), Compression::fast());
    if encoder.write_all(&bytes).is_ok()
        && let Ok(compressed) = encoder.finish()
        && compressed.len() < bytes.len()
    {
        parts.headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(compressed.len()));
        let has_vary = parts.headers.get_all(header::VARY).iter().filter_map(|v| v.to_str().ok()).any(|v| v.split(',').any(|p| p.trim().eq_ignore_ascii_case("accept-encoding")));
        if !has_vary { parts.headers.append(header::VARY, HeaderValue::from_static("Accept-Encoding")); }
        return Response::from_parts(parts, Body::from(compressed));
    }
    Response::from_parts(parts, Body::from(bytes))
}

/// The request with its body already received.
async fn buffered(request: Request, limit: usize, secs: u64) -> Result<Request, Response> {
    let (parts, body) = request.into_parts();
    let bytes = read_body(Request::new(body), limit, secs).await?;
    Ok(Request::from_parts(parts, Body::from(bytes)))
}

/// The request with its body received, and that body.
async fn json_doc(request: Request) -> Result<(Request, Value), Response> {
    let (parts, body) = request.into_parts();
    let bytes = read_body(Request::new(body), JSON_BODY_LIMIT, JSON_BODY_TIMEOUT_SECS).await?;
    let doc = serde_json::from_slice::<Value>(&bytes).ok().filter(Value::is_object).ok_or_else(|| error(400, "invalid JSON body"))?;
    Ok((Request::from_parts(parts, Body::from(bytes)), doc))
}
fn only_keys(v: &Value, allowed: &[&str]) -> bool { v.as_object().is_some_and(|m| m.keys().all(|k| allowed.contains(&k.as_str()))) }

/// Hands a message on, but a send id only once per device. The id is taken when the whole body is here and given back
/// when the message was refused, so a repeat is `already_sent` only if the first one is on its way.
async fn send_once(remote: &RemoteApp, device_id: &str, mut request: Request) -> Response {
    let (root, asks) = (&remote.app.api.root, request.uri().path() == "/api/chat/ask");
    let mut ids = request.headers().get_all(SEND_ID_HEADER).iter();
    let send_id = match (ids.next(), ids.next()) {
        (None, _) => None,
        (Some(v), None) if v.to_str().is_ok_and(valid_send_id) => v.to_str().ok().map(str::to_string),
        _ => return error_tr(root, 400, "invalid_send_id"),
    };
    let mut claim: Option<Claim> = None;
    if let Some(id) = send_id {
        request = match buffered(request, if asks { CHAT_ASK_BODY_LIMIT } else { JSON_BODY_LIMIT }, JSON_BODY_TIMEOUT_SECS).await { Ok(r) => r, Err(r) => return r };
        claim = remote.sends.claim(device_id, &id);
        if claim.is_none() { return error_tr(root, 409, "already_sent"); }
    }
    if asks { request.extensions_mut().insert(DeviceAsk { root: root.clone(), claim: claim.clone() }); }
    let response = dispatch(&remote.app, request).await;
    let Some(claim) = claim else { return response };
    let (refused, response) = if asks { (!response.status().is_success(), response) } else { refusal(response).await };
    if refused { claim.forget(); }
    response
}

/// Whether a JSON answer says no: by its status, or by `ok: false` in a 200.
async fn refusal(response: Response) -> (bool, Response) {
    if !response.status().is_success() { return (true, response); }
    let (parts, body) = response.into_parts();
    // The body is a finished string in memory, so there is nothing to limit.
    let bytes = to_bytes(body, usize::MAX).await.unwrap_or_default();
    let refused = serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v["ok"] == false);
    (refused, Response::from_parts(parts, Body::from(bytes)))
}

/// What a message to a task session may say from a device. The shared handlers also take files by path and a folder or
/// repository to work in, which the console offers; a device sends text, picks a model and refers to its own uploads.
const SEND_FIELDS: [&str; 14] = ["domain", "todo_id", "proposal_id", "message", "interrupt", "suggestion", "design_first", "follow_default", "runner_id", "provider", "model", "model_options", "inputs", "extra_inputs"];
const FOLLOWUP_FIELDS: [&str; 9] = ["domain", "id", "message", "suggestion", "provider", "model", "model_options", "inputs", "extra_inputs"];
fn is_upload(input: &Value) -> bool { only_keys(input, &["session", "id"]) && input["session"].is_string() && input["id"].is_string() }

async fn plain_message(root: &std::path::Path, request: Request) -> Result<Request, Response> {
    let allowed: &[&str] = match request.uri().path() {
        "/api/sessions/send" => &SEND_FIELDS,
        "/api/proposals/session/followup" => &FOLLOWUP_FIELDS,
        _ => return Ok(request),
    };
    let (request, doc) = json_doc(request).await?;
    let uploads_only = ["inputs", "extra_inputs"].iter().all(|k| doc[*k].is_null() || doc[*k].as_array().is_some_and(|list| list.iter().all(is_upload)));
    if only_keys(&doc, allowed) && uploads_only { Ok(request) } else { Err(error_tr(root, 400, "remote_send_fields")) }
}

async fn pair(root: PathBuf, request: Request, device_id: &mut String) -> Response {
    let ct = request.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim();
    if !ct.eq_ignore_ascii_case("application/json") { return error(415, "Content-Type must be application/json"); }
    let body = match read_json_obj(request, PAIR_BODY_LIMIT, false).await { Ok(v) => v, Err(r) => return r };
    let r = root.clone();
    let paired = spawn_blocking(move || devices::pair(&r, body["secret"].as_str().unwrap_or(""), body["name"].as_str().unwrap_or(""))).await;
    match paired {
        Ok(Ok((device, token))) => {
            *device_id = device.id.clone();
            json_response(200, json!({"ok": true, "token": token, "device": {"id": device.id, "name": device.name, "scopes": device.scopes}}))
        }
        Ok(Err(PairError::RateLimited)) => {
            let mut r = error_tr(&root, 429, "rate_limited");
            r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(60));
            r
        }
        Ok(Err(PairError::Invalid)) => error_tr(&root, 401, "pairing_invalid"),
        Ok(Err(PairError::Store(e))) => {
            zeno::events::log_error(&root, &format!("remote pairing failed: {e}"));
            error_tr(&root, 500, "pairing_failed")
        }
        Err(_) => error_tr(&root, 500, "pairing_failed"),
    }
}

/// What an approval may say besides naming the card. Everything else changes the task (prompt, folder, runner) or speaks
/// for the owner (`owner_text` can unlock `git push`), so it would void the hash check.
const APPROVE_FIELDS: [&str; 7] = ["domain", "id", "gid", "confirm", "expected_hash", "expected_hashes", "payload"];
const APPROVE_OPTIONS: [&str; 2] = ["open_app", "move_todo_to_active"];
fn changes_task(doc: &Value) -> bool {
    !only_keys(doc, &APPROVE_FIELDS) || !(doc["payload"].is_null() || only_keys(&doc["payload"], &APPROVE_OPTIONS))
}

/// A device approves exactly the version it displayed: the content hash the console may omit is required here, and the
/// edits the console may send along are refused.
async fn exact_approval(root: &std::path::Path, path: &str, request: Request) -> Result<Request, Response> {
    let (request, doc) = json_doc(request).await?;
    let given = if path == "/api/task_groups/approve" { doc["expected_hashes"].as_object().is_some_and(|m| !m.is_empty()) }
        else { doc["expected_hash"].as_str().is_some_and(|h| !h.trim().is_empty()) };
    if !given { return Err(error_tr(root, 400, "expected_hash_required")); }
    if changes_task(&doc) { return Err(error_tr(root, 400, "remote_approval_edits")); }
    Ok(request)
}

struct Chunks(mpsc::Receiver<Result<Bytes, Infallible>>);
impl futures_core::Stream for Chunks {
    type Item = Result<Bytes, Infallible>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> { self.0.poll_recv(cx) }
}

/// Passes a stream through while its device stays paired. It ends within about a second of a revocation, and at once
/// when the listener stops; when the device goes away the source body is dropped, which unsubscribes it. Every source
/// sends whole SSE frames as its chunks, so a keep-alive comment between two chunks never lands inside a frame.
fn supervised_stream(root: PathBuf, device_id: String, permit: OwnedSemaphorePermit, mut stop: watch::Receiver<bool>, response: Response) -> Response {
    let (parts, body) = response.into_parts();
    let (tx, rx) = mpsc::channel(STREAM_BUFFER);
    tokio::spawn(async move {
        let _permit = permit;
        let mut source = body.into_data_stream();
        let mut check = interval_at(Instant::now() + Duration::from_secs(1), Duration::from_secs(1));
        check.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut pending: Option<(Bytes, Instant)> = None;
        let mut forwarded = Instant::now();
        loop {
            tokio::select! {
                biased;
                _ = tx.closed() => return,
                _ = async { let _ = stop.wait_for(|s| *s).await; } => return,
                _ = check.tick() => {
                    if pending.as_ref().is_some_and(|(_, since)| since.elapsed() > STREAM_STALL) { return; }
                    let (r, id) = (root.clone(), device_id.clone());
                    if !matches!(timeout(Duration::from_secs(5), spawn_blocking(move || devices::still_valid(&r, &id))).await, Ok(Ok(true))) { return; }
                }
                slot = tx.reserve(), if pending.is_some() => match (slot, pending.take()) {
                    (Ok(slot), Some((bytes, _))) => { slot.send(Ok(bytes)); forwarded = Instant::now(); }
                    _ => return,
                },
                chunk = std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut source), cx)), if pending.is_none() => match chunk {
                    Some(Ok(bytes)) => pending = Some((bytes, Instant::now())),
                    _ => return,
                },
                _ = tokio::time::sleep_until(forwarded + KEEP_ALIVE), if pending.is_none() => pending = Some((Bytes::from_static(b": ping\n\n"), Instant::now())),
            }
        }
    });
    Response::from_parts(parts, Body::from_stream(Chunks(rx)))
}

/// `GET /api/remote/events?after=<cursor>`: missed events first, then new ones as they are recorded.
/// `supervised_stream` keeps it alive while there are none.
async fn stream_events(root: PathBuf, mut cursor: String, tx: mpsc::UnboundedSender<Result<String, Infallible>>) {
    let path = events::path(&root);
    if tx.send(Ok(": ping\n\n".into())).is_err() { return; }
    let (mut stamp, mut first, mut quiet) = (None, true, 0u32);
    while !tx.is_closed() {
        let reread = quiet >= 25;
        // Taken before the read: a write in between is seen on the next tick. Every 25 s it reads regardless, for
        // file systems whose timestamps are too coarse to tell two writes apart.
        let seen = file_stamp(&path);
        let mut sent = false;
        if first || reread || seen != stamp {
            let (r, after) = (root.clone(), cursor.clone());
            if let Ok(Ok(batch)) = spawn_blocking(move || events::read_after(&r, &after)).await {
                (first, stamp) = (false, seen);
                let mut frames: Vec<String> = batch.events.iter().map(|e| format!("id: {}\nevent: attention\ndata: {}\n\n", events::cursor(&batch.epoch, e.seq), json!(e))).collect();
                if batch.reset { frames.insert(0, format!("id: {0}\nevent: reset\ndata: {1}\n\n", batch.cursor, json!({"cursor": batch.cursor}))); }
                cursor = batch.cursor;
                for f in frames { sent = true; if tx.send(Ok(f)).is_err() { return; } }
            }
        }
        quiet = if sent || reread { 0 } else { quiet + 1 };
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

struct Running { port: u16, stop: watch::Sender<bool>, task: JoinHandle<()> }

/// Keeps the listener in line with `config/remote.json`, without a restart. Dropping the future stops the listener.
pub async fn supervise(app: App) { supervise_every(app, SUPERVISE_EVERY).await }

async fn supervise_every(app: App, every: Duration) {
    let (mut running, mut logged) = (None, None);
    while !zeno::runtime::cancelled() {
        let state = reconcile(&app, &mut running).await;
        if state.error != logged {
            if let Some(e) = &state.error { zeno::events::log_error(&app.api.root, &format!("remote listener off: {e}")); }
            logged = state.error.clone();
        }
        remote::set_listener(&app.api.root, state);
        tokio::time::sleep(every).await;
    }
}

async fn reconcile(app: &App, running: &mut Option<Running>) -> Listener {
    let root = app.api.root.clone();
    let r = root.clone();
    let loaded = spawn_blocking(move || {
        let cfg = config::load(&r);
        if !cfg.as_ref().is_ok_and(|c| c.enabled) { remote::on_disabled(&r); }
        cfg
    }).await.unwrap_or_else(|_| Err("config check failed".into()));
    let (want, error) = match loaded { Ok(c) => (c.enabled.then_some(c.port), None), Err(e) => (None, Some(e)) };
    if running.as_ref().is_some_and(|l| want != Some(l.port) || l.task.is_finished()) && let Some(old) = running.take() {
        let _ = old.stop.send(true);
    }
    let Some(port) = want else { return Listener { port: None, error } };
    if running.is_none() {
        let listener = match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => return Listener { port: None, error: Some(format!("bind 127.0.0.1:{port} failed: {e}")) },
        };
        let (stop, mut stopped) = watch::channel(false);
        let router = Router::new().fallback(handle).with_state(RemoteApp::new(app.clone(), stopped.clone()));
        let task = tokio::spawn(async move {
            // `stopped` also resolves when the supervisor is gone.
            let end = async move { tokio::select! { _ = stopped.wait_for(|s| *s) => {}, _ = shutdown_signal() => {} } };
            if let Err(e) = axum::serve(listener, router).with_graceful_shutdown(end).await { zeno::events::log_error(&root, &format!("remote listener stopped: {e}")); }
        });
        println!("Zeno remote listener on http://127.0.0.1:{port}");
        *running = Some(Running { port, stop, task });
    }
    Listener { port: Some(port), error: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpStream};
    use zeno::{remote::policy::Scope, util};

    const HOST: &str = "pc.example.ts.net";
    const JSON: (&str, &str) = ("content-type", "application/json");

    struct Rig { dir: tempfile::TempDir, remote: RemoteApp, _stop: watch::Sender<bool> }
    impl Rig {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            util::write_json(&dir.path().join("config/domains.json"), &json!({"version": 1, "domains": [{"id": "personal", "label": "Personal", "is_default": true}]})).unwrap();
            set_config(dir.path(), true, 3723);
            let (stop, stopped) = watch::channel(false);
            let remote = RemoteApp::new(test_app(dir.path()), stopped);
            Self { dir, remote, _stop: stop }
        }
        fn root(&self) -> &std::path::Path { self.dir.path() }
        async fn send(&self, r: Request) -> Response { handle(State(self.remote.clone()), r).await }
        async fn call(&self, m: Method, path: &str, token: &str, body: &str) -> Response { self.send(req(m, path, token, body)).await }
        /// Pairs over the two real endpoints: console for the offer, remote listener for the token.
        async fn pair(&self, scopes: Value) -> (String, String) {
            let (secret, _) = self.offer(scopes).await;
            let doc = json_of(self.redeem(&secret).await, 200).await;
            (doc["device"]["id"].as_str().unwrap().into(), doc["token"].as_str().unwrap().into())
        }
        async fn offer(&self, scopes: Value) -> (String, Value) {
            let doc = json_of(self.console(Method::POST, "/api/remote/pairing", &json!({"scopes": scopes}).to_string()).await, 200).await;
            (doc["pair_uri"].as_str().unwrap().split_once('#').unwrap().1.into(), doc)
        }
        async fn redeem(&self, secret: &str) -> Response {
            self.send(raw(Method::POST, "/api/remote/pair", &[("host", HOST), JSON], &json!({"secret": secret, "name": "Phone"}).to_string())).await
        }
        async fn console(&self, m: Method, path: &str, body: &str) -> Response { route(&self.remote.app, raw(m, path, &[("host", "127.0.0.1:3721"), JSON], body)).await }
    }
    fn test_app(root: &std::path::Path) -> App {
        App { api: Api::new(root), context: Arc::new(Mutex::new(Context::new(root))), web: root.join("web/dist"), port: 3721, permits: Arc::new(Semaphore::new(8)), chat_permits: Arc::new(Semaphore::new(2)) }
    }
    fn set_config(root: &std::path::Path, enabled: bool, port: u16) {
        util::write_json(&config::path(root), &json!({"enabled": enabled, "port": port, "allowed_hosts": [HOST]})).unwrap();
    }
    fn raw(m: Method, path: &str, headers: &[(&str, &str)], body: &str) -> Request {
        let mut b = Request::builder().method(m).uri(path);
        for (k, v) in headers { b = b.header(*k, *v); }
        b.body(Body::from(body.to_string())).unwrap()
    }
    fn req(m: Method, path: &str, token: &str, body: &str) -> Request {
        // What Tailscale Serve adds is ignored.
        raw(m, path, &[("host", HOST), ("authorization", &format!("Bearer {token}")), JSON, ("x-forwarded-for", "100.64.0.2"), ("x-forwarded-host", "evil.example"), ("x-forwarded-proto", "https")], body)
    }
    async fn json_of(r: Response, status: u16) -> Value {
        let got = r.status().as_u16();
        let text = String::from_utf8(to_bytes(r.into_body(), 1 << 22).await.unwrap().to_vec()).unwrap();
        assert_eq!(got, status, "{text}");
        serde_json::from_str(&text).unwrap()
    }
    async fn next_chunk(body: &mut axum::body::BodyDataStream, secs: u64) -> Option<String> {
        let next = std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut *body), cx));
        timeout(Duration::from_secs(secs), next).await.expect("stream neither sent nor ended").map(|b| String::from_utf8(b.unwrap().to_vec()).unwrap())
    }
    /// Reads until `want` shows up.
    async fn read_until(body: &mut axum::body::BodyDataStream, want: &str) -> String {
        let mut text = String::new();
        while !text.contains(want) { text += &next_chunk(body, 10).await.unwrap_or_else(|| panic!("ended before {want}: {text}")); }
        text
    }
    async fn drain(body: &mut axum::body::BodyDataStream) { while next_chunk(body, 5).await.is_some() {} }

    /// An engine that says one line, then waits until the returned file exists.
    #[cfg(unix)]
    fn fake_engine(r: &std::path::Path) -> PathBuf {
        let (gate, fake) = (r.join("gate"), r.join("fake-agy.sh"));
        let delta = json!({"event": "step_update", "step_update": {"step_index": 1, "state": "DONE", "step_type": "agent_response", "text_delta": "Looking.\n"}});
        let result = json!({"event": "result", "result": {"status": "SUCCESS", "response": "Looking."}});
        std::fs::write(&fake, format!("#!/bin/sh\nIFS= read -r line\nprintf '%s\\n' '{delta}'\nwhile [ ! -f '{}' ]; do sleep 0.05; done\nprintf '%s\\n' '{result}'\n", gate.display())).unwrap();
        zeno::platform::set_executable(&fake);
        util::write_json(&r.join("config/brain.json"), &json!({"mode": "local_cli", "provider": "agy", "binary": fake})).unwrap();
        gate
    }

    #[tokio::test]
    async fn requests_that_did_not_come_through_the_private_network_are_refused() {
        let rig = Rig::new();
        let (_, token) = rig.pair(Value::Null).await;
        let auth = format!("Bearer {token}");
        let get = |headers: &[(&str, &str)]| raw(Method::GET, "/api/remote/me", headers, "");
        assert_eq!(rig.send(get(&[("host", HOST), ("authorization", &auth)])).await.status(), 200);
        assert_eq!(rig.send(get(&[("host", "PC.example.ts.net:443"), ("authorization", &auth), ("x-forwarded-for", "1.2.3.4"), ("forwarded", "for=1.2.3.4")])).await.status(), 200);
        for host in ["127.0.0.1:3723", "127.0.0.1", "localhost:3723", "[::1]:3723", "evil.example", "pc.example.ts.net:3723", ""] {
            assert_eq!(rig.send(get(&[("host", host), ("authorization", &auth)])).await.status(), 403, "{host}");
        }
        assert_eq!(rig.send(get(&[("authorization", &auth)])).await.status(), 403, "no host");
        for (extra, want) in [(("origin", "https://pc.example.ts.net"), 403), (("origin", "http://127.0.0.1:3721"), 403), (("origin", "null"), 403), (("tailscale-funnel-request", "?1"), 403), (("cf-ray", "x"), 403), (("cf-connecting-ip", "1.2.3.4"), 403),
            (("host", HOST), 400), (("authorization", &auth), 400)] {
            assert_eq!(rig.send(get(&[("host", HOST), ("authorization", &auth), extra])).await.status().as_u16(), want, "{}", extra.0);
        }
        assert_eq!(rig.send(get(&[("host", HOST), ("authorization", &auth), JSON, ("content-type", "text/plain")])).await.status(), 400);
        assert_eq!(rig.send(get(&[("host", HOST), ("authorization", &auth), ("origin", "a"), ("origin", "b")])).await.status(), 400);
        let res = rig.send(get(&[("host", HOST), ("authorization", &auth)])).await;
        assert!(res.headers().keys().all(|k| !k.as_str().starts_with("access-control")));
        // Off (or broken) means gone, also for a connection that is still open.
        set_config(rig.root(), false, 3723);
        assert_eq!(rig.send(get(&[("host", HOST), ("authorization", &auth)])).await.status(), 404);
        std::fs::write(config::path(rig.root()), "{").unwrap();
        assert_eq!(rig.send(get(&[("host", HOST), ("authorization", &auth)])).await.status(), 404);
    }

    #[tokio::test]
    async fn only_a_live_token_in_the_header_gets_in() {
        let rig = Rig::new();
        let (id, token) = rig.pair(Value::Null).await;
        let with = |auth: &str, path: &str| raw(Method::GET, path, &[("host", HOST), ("authorization", auth)], "");
        let me = json_of(rig.send(with(&format!("bearer {token}"), "/api/remote/me")).await, 200).await;
        assert!(me["device"] == json!({"id": id, "name": "Phone", "scopes": ["read", "operate", "approve"]}) && me["version"] == env!("CARGO_PKG_VERSION") && me["server_time"].is_string(), "{me}");
        for auth in ["", "Bearer", "Bearer ", "Bearer zrt_00", &format!("Basic {token}"), &token, &format!("Bearer {token}x"), &format!("Bearer  {token}")] {
            let doc = json_of(rig.send(with(auth, "/api/remote/me")).await, 401).await;
            assert_eq!(doc["code"], "unauthorized", "{auth}");
        }
        for path in [format!("/api/remote/me?token={token}"), format!("/api/remote/me?access_token={token}"), format!("/api/remote/events?authorization=Bearer%20{token}")] {
            assert_eq!(rig.send(raw(Method::GET, &path, &[("host", HOST)], "")).await.status(), 401, "{path}");
        }
        let file = rig.root().join("state/remote/devices.json");
        let mut doc = util::read_json(&file);
        doc["devices"][0]["last_used_at"] = json!("2020-01-01T00:00:00+00:00");
        util::write_json(&file, &doc).unwrap();
        assert_eq!(rig.call(Method::GET, "/api/remote/me", &token, "").await.status(), 401, "expired");
        let (id, token) = rig.pair(Value::Null).await;
        assert_eq!(rig.call(Method::GET, "/api/overview", &token, "").await.status(), 200);
        json_of(rig.console(Method::POST, "/api/remote/devices/revoke", &json!({"id": id}).to_string()).await, 200).await;
        assert_eq!(rig.call(Method::GET, "/api/overview", &token, "").await.status(), 401, "revoked");
    }

    #[tokio::test]
    async fn pairing_over_http_is_single_use_and_rate_limited() {
        let rig = Rig::new();
        let (secret, _) = rig.offer(json!(["read"])).await;
        let post = |headers: &[(&str, &str)], body: &str| raw(Method::POST, "/api/remote/pair", headers, body);
        assert_eq!(rig.send(post(&[("host", HOST), ("content-type", "text/plain")], "{}")).await.status(), 415);
        assert_eq!(rig.send(post(&[("host", HOST), JSON], "[]")).await.status(), 400);
        assert_eq!(rig.send(post(&[("host", HOST), JSON], &format!("{{\"secret\":\"{}\"}}", "x".repeat(9000)))).await.status(), 413);
        assert_eq!(rig.send(post(&[("host", HOST), JSON, ("origin", "https://pc.example.ts.net")], "{}")).await.status(), 403);
        let wrong = json_of(rig.redeem("nope").await, 401).await;
        let doc = json_of(rig.redeem(&secret).await, 200).await;
        assert_eq!(doc["device"]["scopes"], json!(["read"]));
        let used = json_of(rig.redeem(&secret).await, 401).await;
        assert!(wrong == used && used["code"] == "pairing_invalid", "wrong and used secrets look the same");
        for _ in 0..7 { assert_eq!(rig.redeem("nope").await.status(), 401); }
        let limited = rig.redeem("nope").await;
        assert!(limited.headers().contains_key(header::RETRY_AFTER));
        assert_eq!(json_of(limited, 429).await["code"], "rate_limited");
    }

    #[tokio::test]
    async fn everything_outside_the_allowlist_is_not_found_even_with_every_scope() {
        let rig = Rig::new();
        let (_, token) = rig.pair(Value::Null).await;
        for (m, p) in [(Method::POST, "/mcp"), (Method::GET, "/mcp"), (Method::GET, "/"), (Method::GET, "/index.html"), (Method::GET, "/api/config"), (Method::POST, "/api/config"), (Method::POST, "/api/chat/permission/request"),
            (Method::POST, "/api/chat/spawn"), (Method::GET, "/api/remote"), (Method::GET, "/api/remote/tailscale"), (Method::POST, "/api/remote/config"), (Method::POST, "/api/remote/pairing"), (Method::POST, "/api/remote/pairing/cancel"), (Method::POST, "/api/remote/devices/revoke"),
            (Method::GET, "/api/remote/pair"), (Method::GET, "/api/files/raw"), (Method::GET, "/api/health"), (Method::POST, "/api/hooks/ci-alerts"), (Method::GET, "//api/overview"), (Method::GET, "/api/overview/"), (Method::GET, "/api/%6fverview"),
            (Method::HEAD, "/api/overview"), (Method::OPTIONS, "/api/overview"), (Method::PUT, "/api/settings/locale"), (Method::POST, "/api/settings/locale"), (Method::PUT, "/api/settings/appearance"), (Method::POST, "/api/settings/appearance"), (Method::DELETE, "/api/overview"), (Method::GET, "/api/deliverables/personal/p_1/..%2f1")] {
            assert_eq!(rig.call(m.clone(), p, &token, "{}").await.status(), 404, "{m} {p}");
        }
        // The device endpoints exist on the remote listener only.
        for (m, p) in [(Method::GET, "/api/remote/me"), (Method::GET, "/api/remote/events"), (Method::POST, "/api/remote/pair")] { assert_eq!(rig.console(m, p, "{}").await.status(), 404, "{p}"); }
    }

    #[tokio::test]
    async fn scopes_gate_what_a_device_may_do() {
        let rig = Rig::new();
        let (_, reader) = rig.pair(json!(["read"])).await;
        let (_, operator) = rig.pair(json!(["operate"])).await;
        assert_eq!(rig.call(Method::GET, "/api/overview", &reader, "").await.status(), 200);
        let operate = ["/api/todos/add", "/api/todos/update", "/api/todos/toggle", "/api/chat/ask", "/api/chat/steer", "/api/chat/cancel", "/api/chat/queue", "/api/chat/queue/remove", "/api/chat/queue/resume",
            "/api/proposals/session/followup", "/api/proposals/session/stop", "/api/sessions/send", "/api/sessions/queue/remove", "/api/sessions/queue/resume"];
        let approve = ["/api/proposals/personal/p_none0001/design/approve", "/api/proposals/personal/p_none0001/design/revise", "/api/proposals/session/approve", "/api/proposals/session/reject", "/api/task_groups/approve", "/api/task_groups/reject", "/api/chat/permission/decide"];
        for p in operate.iter().chain(&approve) { assert_eq!(json_of(rig.call(Method::POST, p, &reader, "{}").await, 403).await["code"], "scope_required", "{p}"); }
        for p in approve { assert_eq!(rig.call(Method::POST, p, &operator, "{}").await.status(), 403, "{p}"); }
        let added = json_of(rig.call(Method::POST, "/api/todos/add", &operator, r#"{"domain":"personal","text":"From the phone","priority":"P1"}"#).await, 200).await;
        assert_eq!(added["ok"], true);
        let audit = util::jsonl(&rig.root().join("state/remote/audit.jsonl"));
        let last = audit.last().unwrap();
        assert!(last["path"] == "/api/todos/add" && last["status"] == 200 && last["device_id"].as_str().unwrap().starts_with("dev_") && last.as_object().unwrap().len() == 5, "{last}");
        assert!(audit.iter().any(|a| a["status"] == 403));
    }

    #[tokio::test]
    async fn approvals_need_the_hash_of_what_was_displayed() {
        let rig = Rig::new();
        let (_, token) = rig.pair(json!(["approve"])).await;
        for (p, body, want) in [
            ("/api/proposals/session/approve", r#"{"domain":"personal","id":"p_none0001","confirm":true}"#, "expected_hash_required"), ("/api/proposals/session/approve", r#"{"expected_hash":"  "}"#, "expected_hash_required"),
            ("/api/proposals/session/approve", r#"{"expected_hash":null}"#, "expected_hash_required"), ("/api/proposals/session/approve", "[]", "bad_request"),
            ("/api/proposals/personal/p_none0001/design/approve", "{}", "expected_hash_required"), ("/api/proposals/personal/p_none0001/design/approve", r#"{"expected_hash":"x","note":"push it"}"#, "remote_approval_edits"),
            ("/api/task_groups/approve", r#"{"expected_hash":"x"}"#, "expected_hash_required"), ("/api/task_groups/approve", r#"{"expected_hashes":{}}"#, "expected_hash_required"), ("/api/task_groups/approve", r#"{"expected_hashes":["x"]}"#, "expected_hash_required"),
        ] { assert_eq!(json_of(rig.call(Method::POST, p, &token, body).await, 400).await["code"], want, "{p} {body}"); }
        // Nothing that changes the task, or speaks for the owner, comes along with an approval.
        for extra in [json!({"payload": {"prompt": "other"}}), json!({"payload": {"repo_path": "/tmp"}}), json!({"payload": {"open_app": false, "model": null}}), json!({"payload": "x"}), json!({"prompt": "other"}),
            json!({"runner_id": "external:x"}), json!({"owner_text": "push it"}), json!({"reuse_worktree_path": "/tmp"}), json!({"payloads": {"p_1": {"prompt": "other"}}})] {
            for (p, mut body) in [("/api/proposals/session/approve", json!({"domain": "personal", "id": "p_none0001", "confirm": true, "expected_hash": "x"})), ("/api/task_groups/approve", json!({"domain": "personal", "gid": "g_none0001", "confirm": true, "expected_hashes": {"p_1": "x"}}))] {
                for (k, v) in extra.as_object().unwrap() { body[k] = v.clone(); }
                assert_eq!(json_of(rig.call(Method::POST, p, &token, &body.to_string()).await, 400).await["code"], "remote_approval_edits", "{p} {extra}");
            }
        }
        // With a hash the request goes on to the shared handler.
        for body in [r#"{"domain":"personal","id":"p_none0001","confirm":true,"expected_hash":"x"}"#, r#"{"domain":"personal","id":"p_none0001","confirm":true,"expected_hash":"x","payload":{"open_app":false,"move_todo_to_active":true}}"#] {
            assert_eq!(rig.call(Method::POST, "/api/proposals/session/approve", &token, body).await.status(), 404);
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn phone_and_console_approving_one_card_start_one_session() {
        let rig = Rig::new();
        let r = rig.root();
        let starts = r.join("starts.log");
        let script = r.join("runner.sh");
        std::fs::write(&script, format!("#!/bin/sh\ncmd=\"$1\"; shift\ncase \"$cmd\" in\n  manifest) echo '{{\"protocol_version\":1,\"manages_worktree\":true,\"supports_followup\":true}}' ;;\n  start) cat > /dev/null; echo start >> '{}'; sleep 0.3; echo '{{\"session_id\":\"sess-12345678\",\"title\":\"t\"}}' ;;\n  status) echo '{{\"state\":\"running\"}}' ;;\n  *) echo '{{\"ok\":true}}' ;;\nesac\n", starts.display())).unwrap();
        zeno::platform::set_executable(&script);
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "external:stub", "external": {"stub": {"command": script, "label": "Stub"}}}})).unwrap();
        let card = zeno::proposals::create_session_proposal(r, zeno::proposals::CreateSessionProposalInput { domain: "personal".into(), title: "Compare two offers".into(), prompt: "Compare them".into(), ..Default::default() }).unwrap();
        let (_, token) = rig.pair(json!(["approve"])).await;
        let body = json!({"domain": "personal", "id": card.id, "confirm": true, "expected_hash": card.content_hash}).to_string();
        let (a, b) = tokio::join!(rig.console(Method::POST, "/api/proposals/session/approve", &body), rig.call(Method::POST, "/api/proposals/session/approve", &token, &body));
        let mut codes = [a.status().as_u16(), b.status().as_u16()];
        codes.sort();
        assert_eq!(codes, [200, 409]);
        assert_eq!(std::fs::read_to_string(&starts).unwrap(), "start\n");
        let rows = events::read_after(r, "").unwrap();
        assert!(rows.cursor.ends_with("-1"), "settled once: {}", rows.cursor);
    }

    #[tokio::test]
    async fn the_event_stream_resumes_resets_and_ends_with_the_pairing() {
        let rig = Rig::new();
        let r = rig.root();
        let (id, token) = rig.pair(json!(["read"])).await;
        let open = |after: &str| rig.call(Method::GET, Box::leak(format!("/api/remote/events?after={after}").into_boxed_str()), &token, "");
        let res = open("").await;
        assert_eq!((res.status().as_u16(), res.headers()[header::CONTENT_TYPE].to_str().unwrap()), (200, "text/event-stream; charset=utf-8"));
        let mut live = res.into_body().into_data_stream();
        let head = read_until(&mut live, "event: reset").await;
        let start = events::read_after(r, "").unwrap().cursor;
        assert_eq!(head, format!(": ping\n\nid: {start}\nevent: reset\ndata: {{\"cursor\":\"{start}\"}}\n\n"));
        events::emit(r, events::Event::new("session_finished", "personal", "p_1"));
        let text = read_until(&mut live, "p_1").await;
        let epoch = start.split_once('-').unwrap().0;
        assert!(text.starts_with(&format!("id: {epoch}-1\nevent: attention\ndata: {{\"seq\":1,\"type\":\"session_finished\",\"domain\":\"personal\",\"ref_id\":\"p_1\",")), "{text}");
        // A reconnect with the last cursor gets only what was missed.
        events::emit(r, events::Event::new("session_finished", "personal", "p_2"));
        let mut again = open(&format!("{epoch}-1")).await.into_body().into_data_stream();
        let missed = read_until(&mut again, "p_2").await;
        assert!(!missed.contains("reset") && !missed.contains("p_1"), "{missed}");
        drop(again);
        // A new epoch while connected resets the stream.
        std::fs::write(events::path(r), "damaged").unwrap();
        read_until(&mut live, "event: reset").await;
        let started = std::time::Instant::now();
        json_of(rig.console(Method::POST, "/api/remote/devices/revoke", &json!({"id": id}).to_string()).await, 200).await;
        drain(&mut live).await;
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        // Both streams gave their permit back.
        for _ in 0..40 { if rig.remote.streams.available_permits() == MAX_STREAMS { return; } tokio::time::sleep(Duration::from_millis(50)).await; }
        panic!("stream permits leaked");
    }

    #[tokio::test]
    async fn open_streams_are_limited() {
        let rig = Rig::new();
        let (_, token) = rig.pair(json!(["read"])).await;
        let mut open = vec![];
        for _ in 0..MAX_STREAMS { open.push(rig.call(Method::GET, "/api/remote/events", &token, "").await); }
        assert!(open.iter().all(|r| r.status() == 200));
        assert_eq!(json_of(rig.call(Method::GET, "/api/remote/events", &token, "").await, 503).await["code"], "streams_busy");
        assert_eq!(rig.call(Method::GET, "/api/overview", &token, "").await.status(), 200, "other requests go on");
        open.clear();
        for _ in 0..100 { if rig.call(Method::GET, "/api/remote/events", &token, "").await.status() == 200 { return; } tokio::time::sleep(Duration::from_millis(50)).await; }
        panic!("permits not returned");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn revoking_ends_an_open_chat_stream_but_not_the_run() {
        let rig = Rig::new();
        let r = rig.root();
        let gate = fake_engine(r);
        let (id, token) = rig.pair(json!(["operate"])).await;
        let ask = rig.call(Method::POST, "/api/chat/ask", &token, r#"{"domain":"personal","message":"hello","session_id":"s_remote01"}"#).await;
        assert_eq!(ask.status(), 200);
        let mut asked = ask.into_body().into_data_stream();
        read_until(&mut asked, "event: delta").await;
        let attach = rig.call(Method::POST, "/api/chat/attach", &token, r#"{"session_id":"s_remote01"}"#).await;
        let mut attached = attach.into_body().into_data_stream();
        read_until(&mut attached, "event: run_started").await;
        let started = std::time::Instant::now();
        json_of(rig.console(Method::POST, "/api/remote/devices/revoke", &json!({"id": id}).to_string()).await, 200).await;
        drain(&mut asked).await;
        drain(&mut attached).await;
        assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
        let active = || async { json_of(rig.console(Method::GET, "/api/chat/active?session_id=s_remote01", "").await, 200).await["run"].clone() };
        assert!(!active().await.is_null(), "the run goes on for the console");
        std::fs::write(&gate, "go").unwrap();
        for _ in 0..200 { if active().await.is_null() { return; } tokio::time::sleep(Duration::from_millis(50)).await; }
        panic!("run did not finish");
    }

    #[tokio::test(start_paused = true)]
    async fn silent_streams_are_kept_alive_and_stalled_devices_dropped() {
        let rig = Rig::new();
        let (id, _) = rig.pair(json!(["read"])).await;
        let open = || {
            let (tx, rx) = mpsc::unbounded_channel();
            let permit = rig.remote.streams.clone().try_acquire_owned().unwrap();
            (tx, supervised_stream(rig.root().into(), id.clone(), permit, rig.remote.stop.clone(), sse_response(rx)).into_body().into_data_stream())
        };
        let (tx, mut body) = open();
        let start = Instant::now();
        tokio::time::sleep(Duration::from_secs(20)).await;
        tx.send(Ok("event: a\ndata: {}\n\n".into())).unwrap();
        assert_eq!(next_chunk(&mut body, 1).await.unwrap(), "event: a\ndata: {}\n\n", "a frame arrives as one chunk");
        for at in [45, 70] {
            assert_eq!(next_chunk(&mut body, 30).await.unwrap(), ": ping\n\n");
            assert_eq!(start.elapsed().as_secs(), at, "25 s after the last chunk");
        }
        drop(tx);
        assert!(next_chunk(&mut body, 1).await.is_none());
        // This device reads nothing: once its buffer is full it has 60 s.
        let (tx, _body) = open();
        for _ in 0..STREAM_BUFFER + 5 { tx.send(Ok("event: a\ndata: {}\n\n".into())).unwrap(); }
        tokio::time::sleep(Duration::from_secs(58)).await;
        assert!(!tx.is_closed());
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(tx.is_closed(), "dropped, keep-alive or not");
    }

    fn with_send_id(mut r: Request, id: &str) -> Request { r.headers_mut().append(SEND_ID_HEADER, HeaderValue::from_str(id).unwrap()); r }

    #[tokio::test]
    async fn a_message_with_a_send_id_goes_out_once() {
        let rig = Rig::new();
        let ((_, token), (_, other)) = (rig.pair(json!(["operate"])).await, rig.pair(json!(["operate"])).await);
        let send = |path: &str, token: &str, id: &str, body: &str| rig.send(with_send_id(req(Method::POST, path, token, body), id));
        for p in SEND_PATHS {
            for id in ["", "short", "has space", "dots.dots", &"x".repeat(65)] { assert_eq!(json_of(send(p, &token, id, "{}").await, 400).await["code"], "invalid_send_id", "{p} {id}"); }
        }
        let twice = with_send_id(with_send_id(req(Method::POST, "/api/chat/queue", &token, "{}"), "send-0001"), "send-0002");
        assert_eq!(json_of(rig.send(twice).await, 400).await["code"], "invalid_send_id");
        // A held queue, so nothing here starts a turn.
        util::write_json(&rig.root().join("state/chat_queue/s_sends01.json"), &json!({"version": 1, "paused": true, "items": [{"id": "q_1", "text": "first", "domain": "personal", "created_at": "2026-12-24T00:00:00+00:00"}]})).unwrap();
        // A refusal gives the id back: a steer without a run becomes a queued message under the same id.
        for _ in 0..2 { assert_eq!(json_of(send("/api/chat/steer", &token, "send-0001", r#"{"session_id":"s_sends01","message":"hi"}"#).await, 409).await["code"], "no_active_run"); }
        for _ in 0..2 { assert_eq!(send("/api/chat/queue", &token, "send-0001", "[").await.status(), 400); }
        let body = r#"{"session_id":"s_sends01","domain":"personal","text":"hi"}"#;
        json_of(send("/api/chat/queue", &token, "send-0001", body).await, 200).await;
        for p in SEND_PATHS {
            let body = if p.starts_with("/api/chat/") { body } else { "{}" };
            let doc = json_of(send(p, &token, "send-0001", body).await, 409).await;
            assert!(doc["ok"] == false && doc["code"] == "already_sent", "{p} {doc}");
        }
        // Another device, no id, and the console (which ignores the header) are separate.
        json_of(send("/api/chat/queue", &other, "send-0001", body).await, 200).await;
        for _ in 0..2 { json_of(rig.call(Method::POST, "/api/chat/queue", &token, body).await, 200).await; }
        for _ in 0..2 { json_of(route(&rig.remote.app, with_send_id(raw(Method::POST, "/api/chat/queue", &[("host", "127.0.0.1:3721"), JSON], body), "send-0001")).await, 200).await; }
        let queue = json_of(rig.console(Method::GET, "/api/chat/queue?session_id=s_sends01", "").await, 200).await;
        assert_eq!(queue["queue"]["items"].as_array().unwrap().len(), 7, "{queue}");
    }

    /// A runner whose `start` waits for the file `gate` and fails while `broken` exists; `started` and `sent` log its calls.
    #[cfg(unix)]
    fn fake_runner(r: &std::path::Path) {
        let script = r.join("runner.sh");
        let at = r.display();
        std::fs::write(&script, format!("#!/bin/sh\ncmd=\"$1\"\ncase \"$cmd\" in\n  manifest) echo '{{\"protocol_version\":1,\"manages_worktree\":true,\"supports_followup\":true}}' ;;\n  start) cat > /dev/null; echo start >> '{at}/started'; while [ ! -f '{at}/gate' ]; do sleep 0.05; done; [ -f '{at}/broken' ] && exit 1; echo '{{\"session_id\":\"sess-12345678\",\"title\":\"t\"}}' ;;\n  send) cat > /dev/null; echo send >> '{at}/sent'; echo '{{\"ok\":true}}' ;;\n  status) if [ -f '{at}/busy' ]; then echo '{{\"state\":\"running\"}}'; else echo '{{\"state\":\"completed\"}}'; fi ;;\n  *) echo '{{\"ok\":true}}' ;;\nesac\n")).unwrap();
        zeno::platform::set_executable(&script);
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"active": "external:stub", "external": {"stub": {"command": script, "label": "Stub"}}}})).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn todo_and_session_messages_with_a_send_id_run_once() {
        let rig = Rig::new();
        let r = rig.root();
        fake_runner(r);
        let lines = |f: &str| util::read_text(&r.join(f)).unwrap_or_default().lines().count();
        let (_, token) = rig.pair(json!(["operate"])).await;
        let send = |path: &str, id: &str, body: &Value| rig.send(with_send_id(req(Method::POST, path, &token, &body.to_string()), id));

        // A refused to-do may be corrected under the same id; the accepted one is added once.
        assert_eq!(send("/api/todos/add", "send-todo", &json!({"domain": "personal", "text": "x", "priority": "P9"})).await.status(), 400);
        let todo = json!({"domain": "personal", "text": "Compare two offers", "priority": "P1"});
        let added = json_of(send("/api/todos/add", "send-todo", &todo).await, 200).await;
        assert_eq!(json_of(send("/api/todos/add", "send-todo", &todo).await, 409).await["code"], "already_sent");
        assert_eq!(zeno::todos::Todos::new(r).list("personal", true).unwrap().len(), 1);

        // A start that fails gives the id back. While a start is still running, a repeat does not wait and does not run.
        let start = json!({"domain": "personal", "todo_id": added["todo"]["id"], "message": "Compare them"});
        for f in ["gate", "broken", "busy"] { std::fs::write(r.join(f), "").unwrap(); }
        assert_eq!(send("/api/sessions/send", "send-start", &json!({"domain": "personal", "todo_id": "none", "message": "x"})).await.status(), 404);
        assert_eq!(json_of(send("/api/sessions/send", "send-start", &start).await, 500).await["ok"], false);
        for f in ["gate", "broken"] { std::fs::remove_file(r.join(f)).unwrap(); }
        let repeats = async {
            for _ in 0..200 { if lines("started") == 2 { break; } tokio::time::sleep(Duration::from_millis(50)).await; }
            for _ in 0..2 { assert_eq!(json_of(send("/api/sessions/send", "send-start", &start).await, 409).await["code"], "already_sent"); }
            std::fs::write(r.join("gate"), "").unwrap();
        };
        let (first, ()) = tokio::join!(send("/api/sessions/send", "send-start", &start), repeats);
        let started = json_of(first, 200).await;
        assert_eq!((&started["ok"], &started["mode"]), (&json!(true), &json!("started")));
        assert_eq!(json_of(send("/api/sessions/send", "send-start", &start).await, 409).await["code"], "already_sent");
        assert_eq!(lines("started"), 2, "the failed one and this one");

        // While it runs, messages queue: each id once, and an id refused by a full queue stays free.
        for i in 0..10 { for want in [200, 409] { assert_eq!(send("/api/sessions/send", &format!("send-queue-{i}"), &start).await.status().as_u16(), want, "{i}"); } }
        for _ in 0..2 { assert_eq!(json_of(send("/api/sessions/send", "send-queue-full", &start).await, 409).await["code"], "queue_full"); }
        let place = json!({"domain": "personal", "todo_id": added["todo"]["id"]});
        let queue = json_of(rig.console(Method::GET, &format!("/api/sessions/queue?domain=personal&todo_id={}", added["todo"]["id"].as_str().unwrap()), "").await, 200).await;
        let mut gone = place.clone();
        gone["id"] = queue["queue"]["items"][0]["id"].clone();
        assert_eq!(queue["queue"]["items"].as_array().unwrap().len(), 10);
        json_of(rig.call(Method::POST, "/api/sessions/queue/remove", &token, &gone.to_string()).await, 200).await;
        assert_eq!(json_of(send("/api/sessions/send", "send-queue-full", &start).await, 200).await["mode"], "queued");

        // The follow-up endpoint of a card: an empty message is refused, the corrected one goes out once.
        std::fs::remove_file(r.join("busy")).unwrap();
        let mut follow = json!({"domain": "personal", "id": started["proposal"]["id"], "message": " "});
        assert_eq!(send("/api/proposals/session/followup", "send-follow", &follow).await.status(), 400);
        follow["message"] = json!("And the price?");
        let before = lines("sent");
        json_of(send("/api/proposals/session/followup", "send-follow", &follow).await, 200).await;
        assert_eq!(json_of(send("/api/proposals/session/followup", "send-follow", &follow).await, 409).await["code"], "already_sent");
        assert_eq!(lines("sent"), before + 1);
    }

    #[tokio::test]
    async fn an_answer_that_says_no_counts_as_refused_whatever_its_status() {
        for (status, body, want) in [(200, json!({"ok": true}), false), (200, json!({"ok": false, "error": "x"}), true), (400, json!({"ok": false}), true), (500, json!({"ok": true}), true)] {
            let (refused, response) = refusal(json_response(status, body.clone())).await;
            assert_eq!((refused, json_of(response, status).await), (want, body));
        }
    }

    #[tokio::test]
    async fn a_device_cannot_attach_local_files_or_pick_a_folder() {
        let rig = Rig::new();
        let r = rig.root();
        let (_, token) = rig.pair(json!(["operate"])).await;
        let id = json_of(rig.call(Method::POST, "/api/todos/add", &token, r#"{"domain":"personal","text":"Compare","priority":"P1"}"#).await, 200).await["todo"]["id"].clone();
        let outside = tempfile::tempdir().unwrap();
        let file = outside.path().join("private.txt");
        std::fs::write(&file, "MARKER").unwrap();
        let (send, followup) = ("/api/sessions/send", "/api/proposals/session/followup");
        let body = |path: &str, extra: &Value| {
            let mut b = if path == send { json!({"domain": "personal", "todo_id": id, "message": "hi"}) } else { json!({"domain": "personal", "id": "p_none0001", "message": "hi"}) };
            for (k, v) in extra.as_object().unwrap() { b[k] = v.clone(); }
            b.to_string()
        };
        let upload = json!({"session": "s_phone01", "id": "0123456789abcdef.png"});
        for extra in [json!({"inputs": [{"path": file}]}), json!({"inputs": [{"kind": "local_file", "path": file}]}), json!({"extra_inputs": [{"path": file}]}), json!({"inputs": [upload], "extra_inputs": [{"path": file}]}), json!({"inputs": [upload, {"path": file}]}),
            json!({"inputs": [{"session": "s_phone01", "id": "0123456789abcdef.png", "path": file}]}), json!({"inputs": [{"session": "s_phone01", "id": "0123456789abcdef.png", "kind": "local_file"}]}), json!({"inputs": [{"session": ["s"], "id": "x"}]}),
            json!({"inputs": [{"source_id": "mail:1", "attachment_id": "x"}]}), json!({"inputs": [{"group": "g_1", "proposal": "p_none0001", "index": 1}]}), json!({"inputs": {"path": file}}), json!({"inputs": "x"}), json!({"inputs": ["x"]}),
            json!({"repo": outside.path()}), json!({"repo": "svc"}), json!({"repo_path": outside.path()}), json!({"workspace_kind": "repo"}), json!({"use_worktree": true}), json!({"base_ref": "main"}), json!({"branch": "x"}), json!({"attachment_picks": []}),
            json!({"reuse_worktree_path": outside.path()}), json!({"payload": {"repo_path": outside.path()}}), json!({"display_prompt": "x"}), json!({"model_source": "type_default"})] {
            for p in [send, followup] {
                for _ in 0..2 {
                    let r = rig.send(with_send_id(req(Method::POST, p, &token, &body(p, &extra)), "send-0001")).await;
                    assert_eq!(json_of(r, 400).await["code"], "remote_send_fields", "{p} {extra}");
                }
            }
        }
        assert!(!r.join("state/proposals").exists() && !r.join("state/sessions/queues").exists(), "nothing was started or queued");
        // What stays goes on to the shared handler, which knows neither this upload nor this card.
        for (p, extra, want) in [(followup, json!({"inputs": [upload], "model": null}), 404), (followup, json!({"suggestion": true, "inputs": null, "extra_inputs": [upload]}), 404), (send, json!({"todo_id": "none", "interrupt": true, "inputs": [upload], "runner_id": "claude", "follow_default": true}), 404)] {
            assert_eq!(rig.call(Method::POST, p, &token, &body(p, &extra)).await.status().as_u16(), want, "{p} {extra}");
        }
        for p in [send, followup] { assert_eq!(rig.call(Method::POST, p, &token, "[]").await.status(), 400); }
        // The console may still name a file: here only the card is missing.
        assert_eq!(rig.console(Method::POST, followup, &body(followup, &json!({"inputs": [{"path": file}]}))).await.status(), 404);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_phone_that_left_hears_of_its_reply_and_finds_the_new_run() {
        let rig = Rig::new();
        let r = rig.root();
        let gate = fake_engine(r);
        let (_, token) = rig.pair(json!(["operate"])).await;
        let ask = |id: &'static str| rig.send(with_send_id(req(Method::POST, "/api/chat/ask", &token, r#"{"domain":"personal","message":"MARKER hello","session_id":"s_phone01"}"#), id));
        let active = || async { json_of(rig.console(Method::GET, "/api/chat/active?session_id=s_phone01", "").await, 200).await["run"].clone() };
        let idle = || async { for _ in 0..200 { if active().await.is_null() && !zeno::chat::session_running("s_phone01") { return; } tokio::time::sleep(Duration::from_millis(50)).await; } panic!("run did not finish"); };
        let rows = || events::read_after(r, &format!("{}-0", events::read_after(r, "").unwrap().epoch)).unwrap().events;
        let mut asked = ask("send-0001").await.into_body().into_data_stream();
        read_until(&mut asked, "event: delta").await;
        drop(asked);
        assert_eq!(json_of(ask("send-0001").await, 409).await["code"], "already_sent");
        // Busy is told inside the stream; that message was not sent, so its id stays free.
        for _ in 0..2 { read_until(&mut ask("send-0002").await.into_body().into_data_stream(), "session_busy").await; }
        // Same run: continue after `after_seq`. Another run: from its start.
        let run = active().await["run_id"].as_str().unwrap().to_string();
        for (extra, first) in [(json!({}), "id: 2\n"), (json!({"run_id": run}), "id: 2\n"), (json!({"run_id": null}), "id: 2\n"), (json!({"run_id": "r_earlier"}), "id: 1\nevent: run_started\n")] {
            let mut body = json!({"session_id": "s_phone01", "after_seq": 1});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let mut stream = rig.call(Method::POST, "/api/chat/attach", &token, &body.to_string()).await.into_body().into_data_stream();
            let got = next_chunk(&mut stream, 5).await.unwrap();
            assert!(got.starts_with(first), "{extra}: {got}");
        }
        assert!(rows().is_empty(), "not before the end");
        std::fs::write(&gate, "go").unwrap();
        idle().await;
        for _ in 0..100 { if !rows().is_empty() { break; } tokio::time::sleep(Duration::from_millis(20)).await; }
        let got = rows();
        assert!(got.len() == 1 && got[0].kind == "chat_reply" && got[0].domain == "personal" && got[0].ref_id == "s_phone01" && got[0].session_id.as_deref() == Some("s_phone01"), "{got:?}");
        // A turn the owner stops, and one from the console, are not announced.
        std::fs::remove_file(&gate).unwrap();
        let mut asked = ask("send-0002").await.into_body().into_data_stream();
        read_until(&mut asked, "event: delta").await;
        json_of(rig.call(Method::POST, "/api/chat/cancel", &token, r#"{"session_id":"s_phone01"}"#).await, 200).await;
        read_until(&mut asked, "\"cancelled\":true").await;
        idle().await;
        std::fs::write(&gate, "go").unwrap();
        let mut console = rig.console(Method::POST, "/api/chat/ask", r#"{"domain":"personal","message":"hello","session_id":"s_phone01"}"#).await.into_body().into_data_stream();
        read_until(&mut console, "event: done").await;
        idle().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(rows().len(), 1);
        for file in ["events.json", "audit.jsonl"] {
            let text = util::read_text(&r.join("state/remote").join(file)).unwrap();
            assert!(!text.contains("MARKER") && !text.contains("send-000"), "{file}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn attachments_upload_over_a_slow_connection_and_download() {
        let rig = Rig::new();
        let ((_, reader), (_, token)) = (rig.pair(json!(["read"])).await, rig.pair(json!(["read", "operate"])).await);
        let path = "/api/chat/attachments/s_phone01?name=notes.txt";
        // The body arrives after `secs`.
        let upload = |token: &str, secs: u64, bytes: Vec<u8>| {
            let (tx, rx) = mpsc::channel(1);
            tokio::spawn(async move { tokio::time::sleep(Duration::from_secs(secs)).await; let _ = tx.send(Ok(Bytes::from(bytes))).await; });
            let mut r = raw(Method::POST, path, &[("host", HOST), ("authorization", &format!("Bearer {token}")), ("content-type", "application/octet-stream")], "");
            *r.body_mut() = Body::from_stream(Chunks(rx));
            r
        };
        let doc = json_of(rig.send(upload(&token, 110, b"from the phone".to_vec())).await, 200).await;
        let id = doc["attachment"]["id"].as_str().unwrap();
        assert!(doc["ok"] == true && doc["attachment"]["name"] == "notes.txt", "{doc}");
        assert_eq!(rig.send(upload(&token, 130, b"x".to_vec())).await.status(), 408);
        let mut console = upload(&token, 110, b"x".to_vec());
        console.headers_mut().insert(header::HOST, HeaderValue::from_static("127.0.0.1:3721"));
        assert_eq!(route(&rig.remote.app, console).await.status(), 408, "the console keeps its limit");
        assert_eq!(json_of(rig.send(upload(&token, 0, vec![b'a'; CHAT_UPLOAD_BODY_LIMIT + 1])).await, 413).await["code"], "invalid_attachment");
        assert_eq!(json_of(rig.send(upload(&reader, 0, b"x".to_vec())).await, 403).await["code"], "scope_required");
        assert_eq!(rig.call(Method::POST, path, &token, "{}").await.status(), 415);
        let got = rig.call(Method::GET, &format!("/api/chat/attachments/s_phone01/{id}"), &reader, "").await;
        assert_eq!(got.status(), 200);
        assert_eq!(&to_bytes(got.into_body(), 1 << 20).await.unwrap()[..], b"from the phone");
        assert_eq!(rig.call(Method::GET, &format!("/api/chat/attachments/s_phone01/{id}.meta.json"), &reader, "").await.status(), 404);
        assert_eq!(rig.call(Method::GET, "/api/chat/main/history", &reader, "").await.status(), 200);
    }

    #[tokio::test]
    async fn secrets_appear_only_in_the_two_responses_that_hand_them_out() {
        let rig = Rig::new();
        let marker = "MARKER-private-text";
        let (secret, _) = rig.offer(Value::Null).await;
        let mut seen = vec![rig.console(Method::GET, "/api/remote", "").await];
        seen.push(rig.redeem("wrong").await);
        let doc = json_of(rig.redeem(&secret).await, 200).await;
        let token = doc["token"].as_str().unwrap().to_string();
        assert!(!doc.to_string().contains(&secret));
        seen.push(rig.redeem(&secret).await);
        seen.push(rig.console(Method::GET, "/api/remote", "").await);
        seen.push(rig.call(Method::GET, "/api/remote/me", &token, "").await);
        seen.push(rig.call(Method::POST, &format!("/{token}?t={token}"), &token, &json!({"secret": secret}).to_string()).await);
        seen.push(rig.call(Method::POST, "/api/proposals/session/approve", &token, &json!({"note": marker, "token": token}).to_string()).await);
        let added = rig.call(Method::POST, &format!("/api/todos/add?t={token}"), &token, &json!({"domain": "personal", "priority": "P1", "text": marker}).to_string()).await;
        assert_eq!(added.status(), 200);
        for r in seen {
            let text = String::from_utf8(to_bytes(r.into_body(), 1 << 22).await.unwrap().to_vec()).unwrap();
            assert!(!text.contains(&token) && !text.contains(&secret) && !text.contains(marker), "{text}");
        }
        // No file of the root holds either secret; nothing under state/remote or in the logs holds message text.
        let (mut dirs, mut files) = (vec![rig.root().to_path_buf()], 0);
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() { dirs.push(p); continue; }
                let text = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned();
                files += 1;
                assert!(!text.contains(&token) && !text.contains(&secret), "{}", p.display());
                if p.starts_with(rig.root().join("state/remote")) || p.extension().is_some_and(|x| x == "log") { assert!(!text.contains(marker), "{}", p.display()); }
            }
        }
        assert!(files > 3 && rig.root().join("state/remote/audit.jsonl").exists());
        assert_eq!(devices::list(rig.root()).unwrap()[0].scopes, Scope::ALL);
    }

    async fn wait_connect(port: u16, up: bool) {
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).await.is_ok() == up { return; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("port {port}: expected listening = {up}");
    }
    async fn free_port() -> u16 { TcpListener::bind(("127.0.0.1", 0)).await.unwrap().local_addr().unwrap().port() }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_listener_follows_the_settings_without_a_restart() {
        let rig = Rig::new();
        let r = rig.root();
        set_config(r, false, 3723);
        let supervisor = tokio::spawn(supervise_every(rig.remote.app.clone(), Duration::from_millis(50)));
        let port = free_port().await;
        let save = |enabled: bool, port: u16| { let body = json!({"enabled": enabled, "port": port, "allowed_hosts": [HOST]}).to_string(); let rig = &rig; async move { json_of(rig.console(Method::POST, "/api/remote/config", &body).await, 200).await } };
        let status = || async { json_of(rig.console(Method::GET, "/api/remote", "").await, 200).await["listener"].clone() };
        wait_connect(port, false).await;
        save(true, port).await;
        wait_connect(port, true).await;
        let (_, token) = rig.pair(json!(["read"])).await;
        let mut conn = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        conn.write_all(format!("GET /api/remote/events HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: Bearer {token}\r\n\r\n").as_bytes()).await.unwrap();
        let (mut text, mut buf) = (String::new(), [0u8; 4096]);
        while !text.contains("event: reset") {
            let n = timeout(Duration::from_secs(5), conn.read(&mut buf)).await.unwrap().unwrap();
            assert!(n > 0, "{text}");
            text += &String::from_utf8_lossy(&buf[..n]);
        }
        assert!(text.starts_with("HTTP/1.1 200"), "{text}");
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(status().await, json!({"listening": true, "port": port}));
        save(false, port).await;
        let mut rest = vec![];
        timeout(Duration::from_secs(4), conn.read_to_end(&mut rest)).await.expect("the stream ends with the listener").unwrap();
        wait_connect(port, false).await;
        // A port in use is reported and retried; an invalid config stops a running listener.
        let holder = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let taken = holder.local_addr().unwrap().port();
        save(true, taken).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let st = status().await;
        assert!(st["listening"] == false && st["error"].as_str().unwrap().contains("bind 127.0.0.1"), "{st}");
        assert_eq!(util::read_text(&r.join("state/events.log")).unwrap().matches("remote listener off").count(), 1, "logged once");
        drop(holder);
        for _ in 0..100 { if status().await["listening"] == true { break; } tokio::time::sleep(Duration::from_millis(50)).await; }
        assert_eq!(status().await, json!({"listening": true, "port": taken}));
        std::fs::write(config::path(r), "{").unwrap();
        wait_connect(taken, false).await;
        supervisor.abort();
    }

    #[tokio::test]
    async fn remote_responses_gzip_and_strip_console_only_bloat() {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let rig = Rig::new();
        let (_, token) = rig.pair(json!(["read"])).await;
        // Seed a proposal with large console-only receipt fields and ensure mobile-required fields survive.
        let card = zeno::proposals::create_session_proposal(rig.root(), zeno::proposals::CreateSessionProposalInput {
            domain: "personal".into(), title: "Weak network test".into(), prompt: "x".repeat(1200), ..Default::default()
        }).unwrap();
        let p_path = rig.root().join("state/proposals/personal").join(format!("{}.json", card.id));
        let mut raw_card = util::read_json(&p_path);
        raw_card["receipt"] = json!({
            "session_id": "s_keep",
            "design_phase": "design_ready",
            "workspace_reclaimed_at": "",
            "delivery": {"files": [{"index": 1, "name": "report.md", "size": 42, "stored": true}]},
            "reference_block": "R".repeat(4000),
            "result_summary": "S".repeat(2000),
        });
        util::write_json(&p_path, &raw_card).unwrap();

        // 1. Gzipped `/api/proposals`: compressed, Vary header set, console receipt blobs stripped, mobile fields intact.
        let gzip_req = raw(Method::GET, "/api/proposals?session_live=1", &[("host", HOST), ("authorization", &format!("Bearer {token}")), ("accept-encoding", "br, gzip")], "");
        let res = rig.send(gzip_req).await;
        assert_eq!(res.status(), 200);
        assert_eq!(res.headers().get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()), Some("gzip"));
        assert!(res.headers().get(header::VARY).and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("Accept-Encoding")));
        let compressed = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        let mut decoded = String::new();
        GzDecoder::new(&compressed[..]).read_to_string(&mut decoded).unwrap();
        assert!(compressed.len() < decoded.len(), "gzipped {} should be smaller than {}", compressed.len(), decoded.len());
        let doc: Value = serde_json::from_str(&decoded).unwrap();
        let item = &doc["proposals"][0];
        assert_eq!(item["content_hash"], card.content_hash);
        assert_eq!(item["receipt"]["session_id"], "s_keep");
        assert_eq!(item["receipt"]["design_phase"], "design_ready");
        assert!(item["receipt"].get("reference_block").is_none());
        assert!(item["receipt"].get("result_summary").is_none());

        // 2. `gzip;q=0` or omitted Accept-Encoding stays plain JSON.
        let no_gzip = raw(Method::GET, "/api/proposals?session_live=1", &[("host", HOST), ("authorization", &format!("Bearer {token}")), ("accept-encoding", "gzip;q=0")], "");
        let plain = rig.send(no_gzip).await;
        assert_eq!(plain.status(), 200);
        assert!(plain.headers().get(header::CONTENT_ENCODING).is_none());

        // 3. `/api/overview` drops console-only telemetry on remote port, while console port still gets full overview.
        let remote_ov = json_of(rig.call(Method::GET, "/api/overview", &token, "").await, 200).await;
        assert!(remote_ov.get("todos").is_some() && remote_ov.get("todo_versions").is_some() && remote_ov.get("todo_workbenches").is_some());
        for hidden in ["event_state", "channels", "converted_message_ids", "brain", "daemons"] {
            assert!(remote_ov.get(hidden).is_none(), "remote overview should omit {hidden}");
        }
        let console_ov = json_of(rig.console(Method::GET, "/api/overview", "").await, 200).await;
        assert!(console_ov.get("channels").is_some() && console_ov.get("event_state").is_some());

        // 4. SSE streams are never gzipped even when the client advertises gzip.
        let sse_req = raw(Method::GET, "/api/remote/events", &[("host", HOST), ("authorization", &format!("Bearer {token}")), ("accept-encoding", "gzip")], "");
        let sse = rig.send(sse_req).await;
        assert_eq!(sse.status(), 200);
        assert!(sse.headers().get(header::CONTENT_ENCODING).is_none());
    }
}
