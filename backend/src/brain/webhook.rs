//! Generic HTTP webhook dispatcher (optional runner mode; supports legacy key names).
use crate::{events::{self, redact}, runtime, util::{self, Result, s}};
use chrono::Local;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

fn unique_nonempty(candidates: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out = vec![];
    for c in candidates {
        let t = c.trim().to_string();
        if !t.is_empty() && !out.contains(&t) { out.push(t); }
    }
    out
}

pub fn resolve_url(root: &Path, brain_webhook: &Value, events_cfg: &Value) -> Option<String> {
    let env_vars = unique_nonempty([
        s(&brain_webhook["env_var"]), s(&events_cfg["webhook_env_var"]),
        "ZENO_WEBHOOK_URL".into(), "ZENO_T3_WEBHOOK_URL".into(),
    ]);
    // `legacy::env_var` also accepts the pre-rename spelling of a ZENO_* name.
    if let Some(val) = env_vars.iter().find_map(|var| crate::legacy::env_var(var)) { return Some(val.trim().into()); }
    unique_nonempty([
        s(&brain_webhook["keychain_service"]), s(&events_cfg["webhook_keychain_service"]),
        "zeno-webhook-url".into(), "zeno-t3-webhook-url".into(),
    ])
    .iter()
    .find_map(|svc| util::keychain_get(root, svc).ok())
}

pub fn has_configured_url(root: &Path, events_cfg: &Value) -> bool {
    let env_var = events_cfg["webhook_env_var"].as_str().unwrap_or("ZENO_T3_WEBHOOK_URL");
    if [env_var, "ZENO_WEBHOOK_URL"].iter().any(|v| crate::legacy::env_var(v).is_some()) {
        return true;
    }
    events_cfg["webhook_keychain_service"].as_str().is_some_and(|v| !v.trim().is_empty())
        && resolve_url(root, &json!({}), events_cfg).is_some()
}

pub struct WebhookResult {
    pub ok: bool,
    pub summary: String,
    pub error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn send(
    root: &Path,
    brain_webhook: &Value,
    events_cfg: &Value,
    domain: &str,
    source: &str,
    summary: &Value,
    id: Option<&str>,
    dry: bool,
) -> WebhookResult {
    let id = id.map(str::to_string).unwrap_or_else(|| {
        util::sha256(format!("{domain}|{source}|{}|{}", util::spaced_json(summary, true), Local::now().timestamp() / 30), 20)
    });
    let payload = json!({
        "event_id": id, "domain": domain, "source": source,
        "triggered_at": util::iso_now(), "summary": summary,
    });
    if dry {
        events::log(root, &format!("[DRY-RUN] Would POST webhook: {payload}"));
        return WebhookResult { ok: true, summary: format!("dry-run webhook ({domain})"), error: None };
    }
    let result = (|| -> Result<u16> {
        let url = resolve_url(root, brain_webhook, events_cfg).ok_or("webhook URL not configured")?;
        let mut builder = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15));
        let env = runtime::environment(root);
        if let Some(proxy) = env.get("HTTPS_PROXY").or_else(|| env.get("https_proxy")) {
            let excl = env.get("NO_PROXY").or_else(|| env.get("no_proxy"));
            builder = builder.proxy(
                reqwest::Proxy::all(proxy).map_err(|e| e.to_string())?
                    .no_proxy(excl.and_then(|v| reqwest::NoProxy::from_string(v))),
            );
        }
        let resp = builder.build().map_err(|e| e.to_string())?
            .post(url)
            .header("User-Agent", "zeno-event-router/1.0")
            .header("Accept", "application/json")
            .json(&payload)
            .send()
            .map_err(|e| e.to_string())?;
        let status = resp.status();
        if status.is_success() {
            Ok(status.as_u16())
        } else {
            let body: String = resp.text().unwrap_or_default().chars().take(300).collect();
            Err(format!("HTTP {}: {body}", status.as_u16()))
        }
    })();
    match result {
        Ok(code) => {
            events::log(root, &format!("Webhook dispatched -> HTTP {code} (domain={domain}, source={source}, event_id={id})"));
            WebhookResult { ok: true, summary: format!("HTTP {code}"), error: None }
        }
        Err(err) => {
            let clean = redact(&err, 160);
            events::log(root, &format!("Webhook failed (domain={domain}, source={source}, event_id={id}): {clean}"));
            WebhookResult { ok: false, summary: String::new(), error: Some(clean) }
        }
    }
}
