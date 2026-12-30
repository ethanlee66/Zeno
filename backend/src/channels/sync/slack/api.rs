//! Slack Web API client: GET, read methods only. Slack answers most failures with HTTP 200 and `ok: false`.
use crate::base::{runtime, util::{Result, s}};
use serde_json::Value;
use std::{path::Path, time::Duration};

/// Everything this source may call; any other method is refused before a request is made.
pub const METHODS: [&str; 7] = ["auth.test", "users.conversations", "conversations.history", "conversations.replies", "users.info", "users.list", "search.messages"];
const DEFAULT_RETRY_SECS: i64 = 30;

#[derive(Clone, Debug)]
pub enum Outcome {
    /// The answer and, when Slack sent the header, the scopes granted to the token.
    Ok(Value, Option<Vec<String>>),
    /// Slack's error code (`http_<status>` / `invalid_response` without one) and the scope it asked for, if any.
    Refused { code: String, needed: String },
    /// Seconds to wait before this method may be called again.
    Limited(i64),
    /// No HTTP response.
    Transport(String),
}

pub trait Api {
    fn get(&self, method: &str, params: &[(&str, String)]) -> Outcome;
}

pub struct Client { http: reqwest::blocking::Client, base: String, token: String }

impl Client {
    pub fn new(root: &Path, cfg: &Value, token: &str) -> Result<Self> {
        let b = reqwest::blocking::Client::builder().timeout(Duration::from_secs(12)).redirect(reqwest::redirect::Policy::none());
        let b = runtime::configure_http_proxy(b, root, cfg["no_proxy"] == true)?;
        let base = s(&cfg["api_base"]).trim().trim_end_matches('/').to_string();
        Ok(Self {
            http: b.build().map_err(|e| e.to_string())?,
            base: if base.is_empty() { "https://slack.com/api".into() } else { base },
            token: token.trim().into(),
        })
    }
}

impl Api for Client {
    fn get(&self, method: &str, params: &[(&str, String)]) -> Outcome {
        if !METHODS.contains(&method) { return Outcome::Refused { code: "method_not_allowed_by_zeno".into(), needed: String::new() }; }
        let resp = match self.http.get(format!("{}/{method}", self.base)).bearer_auth(&self.token).query(params).send() {
            Ok(r) => r,
            Err(e) => return Outcome::Transport(e.without_url().to_string()),
        };
        let status = resp.status().as_u16();
        let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let retry = header("retry-after").and_then(|v| v.trim().parse().ok()).unwrap_or(DEFAULT_RETRY_SECS).clamp(1, 3600);
        let scopes = header("x-oauth-scopes").map(|v| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect());
        if status == 429 { return Outcome::Limited(retry); }
        let body: Value = match resp.json() {
            Ok(v) => v,
            Err(e) if e.is_timeout() => return Outcome::Transport(e.without_url().to_string()),
            Err(_) => Value::Null,
        };
        let refused = |code: String| Outcome::Refused { code, needed: s(&body["needed"]) };
        match s(&body["error"]) {
            _ if body["ok"] == true && (200..300).contains(&status) => Outcome::Ok(body, scopes),
            e if e == "ratelimited" => Outcome::Limited(retry),
            e if !e.is_empty() => refused(e),
            _ if (200..300).contains(&status) => refused("invalid_response".into()),
            _ => refused(format!("http_{status}")),
        }
    }
}
