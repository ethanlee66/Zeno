//! DingTalk enterprise internal app collector (OAuth accessToken, Stream gateway probe, and user todos).
use super::{CollectorState, cfg_bool, git};
use crate::base::util::{self, Result, arr, s};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn api_base(cfg: &Value) -> String {
    let raw = s(&cfg["api_base"]).trim().trim_end_matches('/').to_string();
    if raw.is_empty() { "https://api.dingtalk.com".into() } else { raw }
}

fn post_json(root: &Path, cfg: &Value, path: &str, token: Option<&str>, body: &Value) -> Result<(u16, Value)> {
    post_json_with_status(root, cfg, path, token, body).map_err(|(_, e)| e)
}

/// Like [`post_json`], but the error carries the HTTP status (0 = no HTTP response, i.e. a transport failure).
fn post_json_with_status(root: &Path, cfg: &Value, path: &str, token: Option<&str>, body: &Value) -> std::result::Result<(u16, Value), (u16, String)> {
    let builder = reqwest::blocking::Client::builder().timeout(Duration::from_secs(12));
    let builder = crate::base::runtime::configure_http_proxy(builder, root, cfg["no_proxy"] == true)
        .map_err(|e| (0, e))?;
    let client = builder.build().map_err(|e| (0, e.to_string()))?;
    let mut req = client.post(format!("{}{path}", api_base(cfg))).json(body);
    if let Some(tok) = token {
        req = req.header("x-acs-dingtalk-access-token", tok);
    }
    let resp = req.send().map_err(|e| (0, e.to_string()))?;
    let status = resp.status().as_u16();
    let data: Value = resp.json().map_err(|e| (status, if (200..300).contains(&status) { e.to_string() } else { format!("HTTP {status}") }))?;
    Ok((status, data))
}

fn api_err(status: u16, data: &Value) -> String {
    let msg = s(&data["message"]);
    if msg.is_empty() { format!("HTTP {status}") } else { msg }
}

pub fn fetch_access_token(root: &Path, cfg: &Value, client_id: &str, client_secret: &str) -> Result<String> {
    fetch_access_token_with_status(root, cfg, client_id, client_secret).map_err(|(_, e)| e)
}

/// Like [`fetch_access_token`], but the error carries the HTTP status (0 = no HTTP response: transport failure).
fn fetch_access_token_with_status(root: &Path, cfg: &Value, client_id: &str, client_secret: &str) -> std::result::Result<String, (u16, String)> {
    let (status, data) = post_json_with_status(root, cfg, "/v1.0/oauth2/accessToken", None, &json!({"appKey": client_id, "appSecret": client_secret}))?;
    let tok = s(&data["accessToken"]).trim().to_string();
    if (200..300).contains(&status) && !tok.is_empty() { Ok(tok) } else { Err((status, api_err(status, &data))) }
}

/// Collector result for a failed token request; `error_kind` is the structured cause health alerts use. No HTTP
/// response = network; 400 / 401 / 403 (bad app key / secret) = auth; anything else (429 rate limit, 5xx …) is left
/// unclassified.
fn token_failure(status: u16, e: String) -> Value {
    match status {
        0 => json!({"status": "error", "api_status": "error", "error_kind": "network", "errors": [e]}),
        400 | 401 | 403 => json!({"status": "error", "api_status": "auth_failed", "error_kind": "auth", "errors": [e]}),
        _ => json!({"status": "error", "api_status": "error", "errors": [e]}),
    }
}

pub fn probe_stream_gateway(root: &Path, cfg: &Value, client_id: &str, client_secret: &str) -> Result<bool> {
    let body = json!({
        "clientId": client_id,
        "clientSecret": client_secret,
        "subscriptions": [{"type": "EVENT", "topic": "*"}, {"type": "CALLBACK", "topic": "/v1.0/im/bot/messages/get"}],
    });
    let (status, data) = post_json(root, cfg, "/v1.0/gateway/connections/open", None, &body)?;
    if (200..300).contains(&status) && util::present(&data["endpoint"]) { Ok(true) } else { Err(api_err(status, &data)) }
}

fn fetch_todos(root: &Path, cfg: &Value, access_token: &str, union_id: &str) -> Result<Vec<Value>> {
    let (status, data) = post_json(root, cfg, &format!("/v1.0/todo/users/{union_id}/org/tasks/query"), Some(access_token), &json!({"isDone": false}))?;
    if !(200..300).contains(&status) {
        return Err(api_err(status, &data));
    }
    Ok(arr(&data["todoCards"])
        .into_iter()
        .map(|c| json!({
            "id": s(&c["taskId"]), "title": s(&c["subject"]), "due_time": c["dueTime"],
            "created_time": c["createdTime"], "is_done": c["isDone"] == true, "url": s(&c["detailUrl"]["pcUrl"]),
        }))
        .collect())
}

pub fn sync(root: &Path, cfg: &Value, out: &Path) -> Result<Value> {
    if cfg["enabled"] != true {
        return Ok(json!({"status": "disabled"}));
    }
    let client_id = s(&cfg["client_id"]).trim().to_string();
    if client_id.is_empty() {
        return Err("dingtalk collector missing `client_id`".into());
    }
    let mut cs = CollectorState::load(out.join("dingtalk_api.json"));
    let Some(secret) = git::token(root, cfg) else {
        return cs.save_missing(json!({}), json!({"todos_count": arr(&cs.previous["todos"]).len()}));
    };
    let access_token = match fetch_access_token_with_status(root, cfg, &client_id, &secret) {
        Ok(t) => t,
        Err((status, e)) => return Ok(token_failure(status, e)),
    };
    let stream_ready = cfg_bool(cfg, "stream_enabled", true)
        && probe_stream_gateway(root, cfg, &client_id, &secret).unwrap_or_else(|e| {
            cs.fail("stream_gateway", &e, false);
            false
        });
    let union_id = s(&cfg["union_id"]).trim().to_string();
    let todos = if !union_id.is_empty() && cfg_bool(cfg, "collect_todos", true) {
        fetch_todos(root, cfg, &access_token, &union_id).unwrap_or_else(|e| {
            cs.fail("todos", &e, true);
            arr(&cs.previous["todos"])
        })
    } else {
        vec![]
    };
    let mut events: Vec<Value> = util::jsonl_tail(&out.join("events.jsonl"), 50);
    events.reverse();
    let (tc, ec) = (todos.len(), events.len());
    cs.finalize(
        json!({"stream_ready": stream_ready, "todos_count": tc, "events_count": ec, "todos": todos, "events": events}),
        json!({"stream_ready": stream_ready, "todos_count": tc, "events_count": ec}),
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_reports_credential_missing_when_secret_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        let res = sync(tmp.path(), &json!({"enabled": true, "client_id": "ding_test"}), &out).unwrap();
        assert_eq!((&res["status"], &res["api_status"]), (&json!("partial"), &json!("credential_missing")));
        assert!(out.join("dingtalk_api.json").exists());
    }

    /// Serves one canned HTTP response on a loopback port and returns its base URL.
    fn serve_once(status: &str, body: &str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        std::thread::spawn(move || {
            let Ok(Some((mut sock, _))) = crate::base::testkit::accept_with_timeout(&listener, crate::base::testkit::DEFAULT_ACCEPT_TIMEOUT) else {
                return;
            };
            let _ = sock.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(resp.as_bytes());
        });
        format!("http://{addr}")
    }

    #[test]
    fn token_failures_report_structured_error_kind() {
        // Nothing listens on a freshly released loopback port: connection refused, no HTTP status.
        let root = tempfile::tempdir().unwrap();
        let closed = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); format!("http://{}", l.local_addr().unwrap()) };
        let (st, e) = fetch_access_token_with_status(root.path(), &json!({"api_base": closed, "no_proxy": true}), "id", "secret").unwrap_err();
        let res = token_failure(st, e);
        assert_eq!((st, &res["api_status"], &res["error_kind"]), (0, &json!("error"), &json!("network")));
        let rejected = serve_once("400 Bad Request", r#"{"code":"invalidClientIdOrSecret","message":"bad app secret"}"#);
        let (st, e) = fetch_access_token_with_status(root.path(), &json!({"api_base": rejected, "no_proxy": true}), "id", "secret").unwrap_err();
        let res = token_failure(st, e);
        assert_eq!((st, &res["api_status"], &res["error_kind"], &res["errors"]), (400, &json!("auth_failed"), &json!("auth"), &json!(["bad app secret"])));
        let html = serve_once("401 Unauthorized", "<html>nope</html>");
        assert_eq!(fetch_access_token_with_status(root.path(), &json!({"api_base": html, "no_proxy": true}), "id", "secret").unwrap_err(), (401, "HTTP 401".into()));
        assert_eq!((token_failure(503, "HTTP 503".into())["api_status"].clone(), token_failure(503, String::new()).get("error_kind")), (json!("error"), None));
        // Rate limiting / proxy / timeout 4xx are not credential problems.
        for st in [407, 408, 429] { assert_eq!((token_failure(st, String::new())["api_status"].clone(), token_failure(st, String::new()).get("error_kind")), (json!("error"), None)); }
    }
}
