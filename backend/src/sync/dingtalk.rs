//! DingTalk enterprise internal app collector (OAuth accessToken, Stream gateway probe, and user todos).
use super::{CollectorState, arr, cfg_bool, git};
use crate::util::{self, Result, s};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn api_base(cfg: &Value) -> String {
    let raw = s(&cfg["api_base"]).trim().trim_end_matches('/').to_string();
    if raw.is_empty() { "https://api.dingtalk.com".into() } else { raw }
}

fn post_json(cfg: &Value, path: &str, token: Option<&str>, body: &Value) -> Result<(u16, Value)> {
    let mut builder = reqwest::blocking::Client::builder().timeout(Duration::from_secs(12));
    if cfg["no_proxy"] == true {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|e| e.to_string())?;
    let mut req = client.post(format!("{}{path}", api_base(cfg))).json(body);
    if let Some(tok) = token {
        req = req.header("x-acs-dingtalk-access-token", tok);
    }
    let resp = req.send().map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let data: Value = resp.json().map_err(|e| e.to_string())?;
    Ok((status, data))
}

fn api_err(status: u16, data: &Value) -> String {
    let msg = s(&data["message"]);
    if msg.is_empty() { format!("HTTP {status}") } else { msg }
}

pub fn fetch_access_token(cfg: &Value, client_id: &str, client_secret: &str) -> Result<String> {
    let (status, data) = post_json(cfg, "/v1.0/oauth2/accessToken", None, &json!({"appKey": client_id, "appSecret": client_secret}))?;
    let tok = s(&data["accessToken"]).trim().to_string();
    if (200..300).contains(&status) && !tok.is_empty() { Ok(tok) } else { Err(api_err(status, &data)) }
}

pub fn probe_stream_gateway(cfg: &Value, client_id: &str, client_secret: &str) -> Result<bool> {
    let body = json!({
        "clientId": client_id,
        "clientSecret": client_secret,
        "subscriptions": [{"type": "EVENT", "topic": "*"}, {"type": "CALLBACK", "topic": "/v1.0/im/bot/messages/get"}],
    });
    let (status, data) = post_json(cfg, "/v1.0/gateway/connections/open", None, &body)?;
    if (200..300).contains(&status) && util::present(&data["endpoint"]) { Ok(true) } else { Err(api_err(status, &data)) }
}

fn fetch_todos(cfg: &Value, access_token: &str, union_id: &str) -> Result<Vec<Value>> {
    let (status, data) = post_json(cfg, &format!("/v1.0/todo/users/{union_id}/org/tasks/query"), Some(access_token), &json!({"isDone": false}))?;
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
    let access_token = match fetch_access_token(cfg, &client_id, &secret) {
        Ok(t) => t,
        Err(e) => return Ok(json!({"status": "error", "api_status": "auth_failed", "errors": [e]})),
    };
    let stream_ready = cfg_bool(cfg, "stream_enabled", true)
        && probe_stream_gateway(cfg, &client_id, &secret).unwrap_or_else(|e| {
            cs.fail("stream_gateway", &e, false);
            false
        });
    let union_id = s(&cfg["union_id"]).trim().to_string();
    let todos = if !union_id.is_empty() && cfg_bool(cfg, "collect_todos", true) {
        fetch_todos(cfg, &access_token, &union_id).unwrap_or_else(|e| {
            cs.fail("todos", &e, true);
            arr(&cs.previous["todos"])
        })
    } else {
        vec![]
    };
    let events: Vec<Value> = util::jsonl(&out.join("events.jsonl")).into_iter().rev().take(50).collect();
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
}
