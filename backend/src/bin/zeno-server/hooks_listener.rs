//! The inbound hooks port: takes `POST /api/hooks/<id>` and nothing else, so a tunnel can point at it safely.
use super::*;

pub(super) const HOOKS_MAX_CONCURRENT: usize = 8;

#[derive(Clone)]
pub(super) struct HooksApp { pub(super) root: PathBuf, pub(super) permits: Arc<Semaphore> }

pub(super) fn hooks_listener_target(method: &Method, path: &str) -> Option<String> {
    if method != Method::POST { return None; }
    let id = path.strip_prefix("/api/hooks/")?;
    (id != "secret" && hooks::valid_hook_id(id)).then(|| id.to_string())
}

pub(super) async fn hooks_handle(State(app): State<HooksApp>, request: Request) -> Response {
    let Some(hook_id) = hooks_listener_target(request.method(), request.uri().path()) else { return error(404, "not found"); };
    if request.headers().contains_key(header::ORIGIN) { return error(403, "forbidden origin"); }
    let Ok(_permit) = app.permits.clone().try_acquire_owned() else { return busy(503, "hooks_busy", "server busy", 5); };
    let host = request.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    dispatch_inbound_hook(app.root.clone(), hook_id, request, HOOKS_BODY_TIMEOUT_SECS, Some(host), false).await
}

fn hooks_router(root: PathBuf) -> Router {
    Router::new().fallback(hooks_handle).with_state(HooksApp { root, permits: Arc::new(Semaphore::new(HOOKS_MAX_CONCURRENT)) })
}

pub(super) fn spawn(root: PathBuf, port: u16) {
    tokio::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => { zeno::base::events::log_error(&root, &format!("hooks listener bind 127.0.0.1:{port} failed: {e}")); return; }
        };
        println!("Zeno hooks listener on http://127.0.0.1:{port}/api/hooks/<id>");
        if let Err(e) = axum::serve(listener, hooks_router(root.clone())).with_graceful_shutdown(shutdown_signal()).await {
            zeno::base::events::log_error(&root, &format!("hooks listener stopped: {e}"));
        }
    });
}
