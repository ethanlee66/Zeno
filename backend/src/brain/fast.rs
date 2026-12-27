//! Fast Brain HTTP/SSE LLM client (OpenAI-compatible, Anthropic, Gemini, Ollama) with Keychain secrets.
use super::{BrainConfig, FastBrainConfig};
use crate::{
    domain_map, events::{self, array, message_domain, redact}, overview, runtime,
    todos::Todos, usage::{self, TokenUsage, UsageRow}, util::{self, Result, s},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    io::{BufRead, BufReader},
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub const FAST_PROVIDERS: &[&str] = &["openai_compatible", "anthropic", "gemini", "ollama"];

#[derive(Clone, Debug, serde::Serialize)]
pub struct ChatToolDef { pub name: String, pub description: String, pub parameters: Value }

#[derive(Clone, Debug)]
pub struct ToolCall { pub id: String, pub name: String, pub arguments: Value }

/// An inline image on a user turn (sent natively: OpenAI `image_url` data URL, Anthropic `image`, Gemini `inlineData`).
#[derive(Clone, Debug, PartialEq)]
pub struct ImagePart { pub mime: String, pub data_base64: String }

#[derive(Clone, Debug)]
pub struct ChatTurnMessage {
    pub role: String, pub content: String, pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>, pub tool_name: Option<String>, pub images: Vec<ImagePart>,
}
impl ChatTurnMessage {
    pub fn user(text: impl Into<String>) -> Self {
        Self { role: "user".into(), content: text.into(), tool_calls: vec![], tool_call_id: None, tool_name: None, images: vec![] }
    }
    pub fn user_with_images(text: impl Into<String>, images: Vec<ImagePart>) -> Self { Self { images, ..Self::user(text) } }
    pub fn assistant(text: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self { role: "assistant".into(), content: text.into(), tool_calls, tool_call_id: None, tool_name: None, images: vec![] }
    }
    pub fn tool_result(id: impl Into<String>, name: impl Into<String>, content: impl Into<String>) -> Self {
        Self { role: "tool".into(), content: content.into(), tool_calls: vec![], tool_call_id: Some(id.into()), tool_name: Some(name.into()), images: vec![] }
    }
}

/// User-turn content per wire format; plain text stays a bare string (unchanged requests when there are no images).
fn openai_user_content(m: &ChatTurnMessage) -> Value {
    if m.images.is_empty() { return json!(m.content); }
    let mut parts: Vec<Value> = m.images.iter()
        .map(|i| json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", i.mime, i.data_base64)}})).collect();
    parts.push(json!({"type": "text", "text": m.content}));
    json!(parts)
}
fn anthropic_user_content(m: &ChatTurnMessage) -> Value {
    if m.images.is_empty() { return json!(m.content); }
    let mut blocks: Vec<Value> = m.images.iter()
        .map(|i| json!({"type": "image", "source": {"type": "base64", "media_type": i.mime, "data": i.data_base64}})).collect();
    blocks.push(json!({"type": "text", "text": m.content}));
    json!(blocks)
}
fn gemini_user_parts(m: &ChatTurnMessage) -> Value {
    let mut parts: Vec<Value> = m.images.iter().map(|i| json!({"inlineData": {"mimeType": i.mime, "data": i.data_base64}})).collect();
    parts.push(json!({"text": m.content}));
    json!(parts)
}

#[derive(Clone, Debug)]
pub struct FastChatResponse {
    pub text: String, pub tool_calls: Vec<ToolCall>, pub model: String,
    pub cancelled: bool, pub usage: TokenUsage,
}
impl FastChatResponse {
    fn cancelled(text: String, model: String, usage: TokenUsage) -> Self {
        Self { text, tool_calls: vec![], model, cancelled: true, usage }
    }
    fn finish(cancelled: bool, text: String, tool_calls: Vec<ToolCall>, model: String, usage: TokenUsage) -> Self {
        let usage = TokenUsage { calls: 1, ..usage };
        if cancelled { Self::cancelled(text, model, usage) } else { Self { text, tool_calls, model, cancelled: false, usage } }
    }
}

fn provider_defaults(provider: &str) -> (&'static str, &'static str) {
    match provider {
        "anthropic" => ("https://api.anthropic.com", "claude-3-5-haiku-latest"),
        "gemini" => ("https://generativelanguage.googleapis.com", "gemini-2.5-flash"),
        "ollama" => ("http://127.0.0.1:11434/v1", "qwen2.5:7b"),
        _ => ("https://api.openai.com/v1", "gpt-4o-mini"),
    }
}
pub fn default_base_url(provider: &str) -> &'static str { provider_defaults(provider).0 }
pub fn default_model(provider: &str) -> &'static str { provider_defaults(provider).1 }

pub fn effective_base_url(cfg: &FastBrainConfig) -> String {
    let raw = cfg.base_url.trim().trim_end_matches('/');
    if raw.is_empty() { default_base_url(&cfg.provider).into() } else { raw.into() }
}
pub fn effective_model(cfg: &FastBrainConfig) -> String {
    let raw = cfg.model.trim();
    if raw.is_empty() { default_model(&cfg.provider).into() } else { raw.into() }
}
pub fn is_valid_keychain_service(name: &str) -> bool {
    let t = name.trim();
    !t.is_empty() && t.len() <= 64 && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn resolve_api_key(root: &Path, cfg: &FastBrainConfig) -> Option<String> {
    for var in [cfg.env_var.trim(), "ZENO_FAST_LLM_API_KEY"] {
        if !var.is_empty() {
            if let Ok(val) = std::env::var(var) {
                if !val.trim().is_empty() { return Some(val.trim().into()); }
            }
        }
    }
    let service = if cfg.keychain_service.trim().is_empty() { "zeno-fast-llm-api-key" } else { cfg.keychain_service.trim() };
    (is_valid_keychain_service(service) && crate::platform::credential_store_supported()).then(|| util::keychain_get(root, service).ok()).flatten()
}

pub fn is_local_endpoint(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).ok().and_then(|u| u.host_str().map(str::to_lowercase))
        .is_some_and(|h| matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"))
}

pub fn has_api_key(root: &Path, cfg: &FastBrainConfig) -> bool {
    cfg.provider == "ollama" || is_local_endpoint(&effective_base_url(cfg)) || resolve_api_key(root, cfg).is_some()
}

pub fn save_keychain_key(root: &Path, service: &str, api_key: &str, clear: bool) -> Result<()> {
    let service = service.trim();
    if !is_valid_keychain_service(service) {
        return Err("keychain_service 格式无效（仅允许字母、数字、.、_、-，最多 64 位）".into());
    }
    if !crate::platform::credential_store_supported() {
        return Err("当前平台不支持系统凭据库；请通过环境变量配置 API Key".into());
    }
    if clear {
        return crate::platform::credential_delete(root, service);
    }
    let key = api_key.trim();
    if key.is_empty() { return Err("api_key 不能为空".into()); }
    if key.contains(['\n', '\r']) { return Err("api_key 不能包含换行符".into()); }
    crate::platform::credential_set(root, service, key)
}

pub fn overlay_llm_config(root: &Path, cfg: &mut BrainConfig) {
    if cfg.fast_brain.enabled { return; }
    if let Ok(Some(doc)) = util::read_json_opt(&root.join("config/llm.json")) {
        let target = if doc["fast_brain"].is_object() { &doc["fast_brain"] } else { &doc };
        if let Ok(parsed) = serde_json::from_value::<FastBrainConfig>(target.clone()) {
            if parsed.enabled { cfg.fast_brain = parsed; }
        }
    }
}

fn build_http_client(root: &Path, base_url: &str, timeout_secs: u64) -> Result<reqwest::blocking::Client> {
    let mut b = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs.clamp(10, 300)))
        .redirect(reqwest::redirect::Policy::none());
    if is_local_endpoint(base_url) {
        b = b.no_proxy();
    } else {
        let env = runtime::environment(root);
        if let Some(proxy) = runtime::env_get(&env, "HTTPS_PROXY").or_else(|| env.get("https_proxy").map(String::as_str)) {
            let excl = runtime::env_get(&env, "NO_PROXY").or_else(|| env.get("no_proxy").map(String::as_str));
            b = b.proxy(reqwest::Proxy::all(proxy).map_err(|e| e.to_string())?.no_proxy(excl.and_then(reqwest::NoProxy::from_string)));
        }
    }
    b.build().map_err(|e| e.to_string())
}

struct StreamReq<'a> {
    client: &'a reqwest::blocking::Client, base: &'a str, model: &'a str,
    api_key: Option<&'a str>, system: &'a str, messages: &'a [ChatTurnMessage], tools: &'a [ChatToolDef],
}

pub fn stream_chat<F: FnMut(&str)>(
    root: &Path, cfg: &FastBrainConfig, system: &str, messages: &[ChatTurnMessage], tools: &[ChatToolDef], on_delta: F,
) -> Result<FastChatResponse> {
    stream_chat_cancellable(root, cfg, system, messages, tools, on_delta, &|| false)
}

pub enum FastStreamDelta<'a> {
    Text(&'a str),
    Thinking(&'a str),
}

pub fn stream_chat_cancellable<F: FnMut(&str)>(
    root: &Path, cfg: &FastBrainConfig, system: &str, messages: &[ChatTurnMessage],
    tools: &[ChatToolDef], mut on_delta: F, cancel: &dyn Fn() -> bool,
) -> Result<FastChatResponse> {
    stream_chat_with_thinking(root, cfg, system, messages, tools, |ev| {
        if let FastStreamDelta::Text(t) = ev { on_delta(t); }
    }, cancel)
}

pub fn stream_chat_with_thinking<F: FnMut(FastStreamDelta<'_>)>(
    root: &Path, cfg: &FastBrainConfig, system: &str, messages: &[ChatTurnMessage],
    tools: &[ChatToolDef], mut on_event: F, cancel: &dyn Fn() -> bool,
) -> Result<FastChatResponse> {
    let (base, model) = (effective_base_url(cfg), effective_model(cfg));
    if cancel() { return Ok(FastChatResponse::cancelled(String::new(), model, TokenUsage::default())); }
    let api_key = resolve_api_key(root, cfg);
    if api_key.is_none() && cfg.provider != "ollama" && !is_local_endpoint(&base) {
        return Err(format!("未配置 Fast Brain API Key（请在「设置 → AI 引擎」写入钥匙串 {} 或设置环境变量 {}）", cfg.keychain_service, cfg.env_var));
    }
    let client = build_http_client(root, &base, cfg.timeout_seconds)?;
    let req = StreamReq { client: &client, base: &base, model: &model, api_key: api_key.as_deref(), system, messages, tools };
    match cfg.provider.as_str() {
        "anthropic" => stream_anthropic(&req, &mut on_event, cancel),
        "gemini" => stream_gemini(&req, &mut on_event, cancel),
        _ => stream_openai(&req, &mut on_event, cancel),
    }
}

pub fn complete_chat(
    root: &Path, cfg: &FastBrainConfig, system: &str, messages: &[ChatTurnMessage], tools: &[ChatToolDef],
) -> Result<FastChatResponse> {
    stream_chat(root, cfg, system, messages, tools, |_| {})
}

static STREAM_USAGE_DOWNGRADED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn rejects_request_shape(err_body: &str) -> bool {
    let b = err_body.to_ascii_lowercase();
    if ["rate", "overload", "context", "too long", "maximum", "quota"].iter().any(|k| b.contains(k)) { return false; }
    ["stream_options", "include_usage", "unknown", "unrecognized", "unexpected", "not permitted", "not allowed", "extra", "invalid", "unsupported"]
        .iter().any(|k| b.contains(k))
}

fn http_err(label: &str, status: reqwest::StatusCode, err_body: &str) -> String {
    format!("{label} HTTP {}: {}", status.as_u16(), redact(err_body, 220))
}

fn reqwest_err(label: &str, e: &reqwest::Error) -> String {
    let mut parts = vec![e.to_string()];
    let mut cur = std::error::Error::source(e);
    for _ in 0..3 {
        let Some(src) = cur else { break };
        let msg = src.to_string();
        if !msg.is_empty() && !parts.iter().any(|p| p.contains(&msg)) {
            parts.push(msg);
        }
        cur = src.source();
    }
    if e.is_timeout() && !parts.iter().any(|p| p.to_ascii_lowercase().contains("timed out")) {
        parts.push("operation timed out".into());
    }
    format!("{label} 请求失败：{}", redact(&parts.join(": "), 280))
}

fn post_sse(
    client: &reqwest::blocking::Client, endpoint: &str, headers: &[(&str, &str)], body: &Value, label: &str,
) -> Result<reqwest::blocking::Response> {
    let mut r = client.post(endpoint).header("Accept", "text/event-stream");
    for (k, v) in headers { r = r.header(*k, *v); }
    let resp = r.json(body).send().map_err(|e| reqwest_err(label, &e))?;
    if !resp.status().is_success() {
        let status = resp.status();
        return Err(http_err(label, status, &resp.text().unwrap_or_default()));
    }
    Ok(resp)
}

fn read_sse_json(
    resp: reqwest::blocking::Response, label: &str, cancel: &dyn Fn() -> bool, mut on_doc: impl FnMut(&Value) -> Result<()>,
) -> Result<bool> {
    for line in BufReader::new(resp).lines() {
        if cancel() { return Ok(true); }
        let line = line.map_err(|e| format!("读取 {label}SSE 流失败：{e}"))?;
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else { continue };
        if data.is_empty() || data == "[DONE]" { continue; }
        if let Ok(doc) = serde_json::from_str::<Value>(data) { on_doc(&doc)?; }
    }
    Ok(false)
}

fn finalize_tool_calls(partial: BTreeMap<usize, (String, String, String)>, id_prefix: &str) -> Vec<ToolCall> {
    partial.into_iter().filter(|(_, (_, name, _))| !name.is_empty()).map(|(idx, (id, name, args_str))| ToolCall {
        id: if id.is_empty() { format!("{id_prefix}_{idx}") } else { id },
        name,
        arguments: serde_json::from_str::<Value>(&args_str).unwrap_or_else(|_| json!({})),
    }).collect()
}

fn push_grouped_user_block(msgs: &mut Vec<Value>, field: &str, block: Value, matches_prev: impl Fn(&Value) -> bool) {
    if msgs.last().is_some_and(matches_prev) {
        msgs.last_mut().unwrap()[field].as_array_mut().unwrap().push(block);
    } else {
        msgs.push(json!({"role": "user", field: [block]}));
    }
}

fn stream_openai(req: &StreamReq<'_>, on_event: &mut dyn FnMut(FastStreamDelta<'_>), cancel: &dyn Fn() -> bool) -> Result<FastChatResponse> {
    let endpoint = if req.base.ends_with("/chat/completions") { req.base.into() } else { format!("{}/chat/completions", req.base) };
    let mut wire_msgs: Vec<Value> = (!req.system.trim().is_empty()).then(|| json!({"role": "system", "content": req.system})).into_iter().collect();
    for m in req.messages {
        wire_msgs.push(match m.role.as_str() {
            "assistant" if !m.tool_calls.is_empty() => json!({
                "role": "assistant", "content": if m.content.is_empty() { Value::Null } else { json!(m.content) },
                "tool_calls": m.tool_calls.iter().map(|tc| json!({
                    "id": tc.id, "type": "function",
                    "function": {"name": tc.name, "arguments": serde_json::to_string(&tc.arguments).unwrap_or_else(|_| "{}".into())}
                })).collect::<Vec<_>>(),
            }),
            "tool" => json!({"role": "tool", "tool_call_id": m.tool_call_id.as_deref().unwrap_or(""), "content": m.content}),
            "user" => json!({"role": "user", "content": openai_user_content(m)}),
            other => json!({"role": other, "content": m.content}),
        });
    }
    let mut body = json!({"model": req.model, "messages": wire_msgs, "stream": true});
    if !req.tools.is_empty() {
        body["tools"] = json!(req.tools.iter().map(|t| json!({
            "type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}
        })).collect::<Vec<_>>());
    }
    let want_usage = !STREAM_USAGE_DOWNGRADED.lock().is_ok_and(|s| s.contains(req.base));
    if want_usage { body["stream_options"] = json!({"include_usage": true}); }
    let send = |body: &Value| {
        let mut r = req.client.post(&endpoint).header("Accept", "text/event-stream").json(body);
        if let Some(k) = req.api_key.filter(|k| !k.is_empty()) { r = r.bearer_auth(k); }
        r.send().map_err(|e| reqwest_err("Fast Brain", &e))
    };
    let mut resp = send(&body)?;
    if !resp.status().is_success() {
        let (status, err_body) = (resp.status(), resp.text().unwrap_or_default());
        if !(want_usage && matches!(status.as_u16(), 400 | 422)) { return Err(http_err("Fast Brain", status, &err_body)); }
        if let Some(obj) = body.as_object_mut() { obj.remove("stream_options"); }
        match send(&body) {
            Ok(retry) if retry.status().is_success() => {
                if rejects_request_shape(&err_body) {
                    if let Ok(mut set) = STREAM_USAGE_DOWNGRADED.lock() { set.insert(req.base.into()); }
                }
                resp = retry;
            }
            _ => return Err(http_err("Fast Brain", status, &err_body)),
        }
    }
    let (mut full_text, mut resolved_model, mut usage) = (String::new(), req.model.to_string(), TokenUsage::default());
    let mut partial_tools: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let cancelled = read_sse_json(resp, "", cancel, |doc| {
        if let Some(m) = doc["model"].as_str().filter(|s| !s.is_empty()) { resolved_model = m.into(); }
        if let Some(err) = doc["error"]["message"].as_str().filter(|s| !s.is_empty()) { return Err(redact(err, 220)); }
        if doc["usage"].is_object() { usage = TokenUsage::from_openai(&doc["usage"]); }
        else if doc["choices"][0]["usage"].is_object() { usage = TokenUsage::from_openai(&doc["choices"][0]["usage"]); }
        let delta = &doc["choices"][0]["delta"];
        if let Some(think) = delta["reasoning_content"].as_str().or_else(|| delta["reasoning"].as_str()).filter(|s| !s.is_empty()) {
            on_event(FastStreamDelta::Thinking(think));
        }
        if let Some(txt) = delta["content"].as_str().filter(|s| !s.is_empty()) { full_text.push_str(txt); on_event(FastStreamDelta::Text(txt)); }
        for (pos, tc) in array(&delta["tool_calls"]).iter().enumerate() {
            let e = partial_tools.entry(tc["index"].as_u64().map(|n| n as usize).unwrap_or(pos)).or_default();
            if let Some(id) = tc["id"].as_str().filter(|s| !s.is_empty()) { e.0 = id.into(); }
            if let Some(name) = tc["function"]["name"].as_str().filter(|s| !s.is_empty()) { e.1.push_str(name); }
            if let Some(args) = tc["function"]["arguments"].as_str() { e.2.push_str(args); }
        }
        Ok(())
    })?;
    Ok(FastChatResponse::finish(cancelled, full_text, finalize_tool_calls(partial_tools, "call"), resolved_model, usage))
}

fn stream_anthropic(req: &StreamReq<'_>, on_event: &mut dyn FnMut(FastStreamDelta<'_>), cancel: &dyn Fn() -> bool) -> Result<FastChatResponse> {
    let endpoint = if req.base.ends_with("/v1/messages") { req.base.into() }
        else if req.base.ends_with("/v1") { format!("{}/messages", req.base) }
        else { format!("{}/v1/messages", req.base) };
    let mut wire_msgs: Vec<Value> = vec![];
    for m in req.messages {
        match m.role.as_str() {
            "assistant" if !m.tool_calls.is_empty() => {
                let mut blocks: Vec<Value> = (!m.content.is_empty()).then(|| json!({"type": "text", "text": m.content})).into_iter().collect();
                blocks.extend(m.tool_calls.iter().map(|tc| json!({"type": "tool_use", "id": tc.id, "name": tc.name, "input": tc.arguments})));
                wire_msgs.push(json!({"role": "assistant", "content": blocks}));
            }
            "tool" => push_grouped_user_block(
                &mut wire_msgs, "content",
                json!({"type": "tool_result", "tool_use_id": m.tool_call_id.as_deref().unwrap_or(""), "content": m.content}),
                |p| p["role"] == "user" && p["content"].is_array(),
            ),
            "assistant" => wire_msgs.push(json!({"role": "assistant", "content": m.content})),
            _ => wire_msgs.push(json!({"role": "user", "content": anthropic_user_content(m)})),
        }
    }
    let mut body = json!({"model": req.model, "max_tokens": 4096, "messages": wire_msgs, "stream": true});
    if !req.system.trim().is_empty() { body["system"] = json!(req.system); }
    if !req.tools.is_empty() {
        body["tools"] = json!(req.tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.parameters})).collect::<Vec<_>>());
    }
    let resp = post_sse(req.client, &endpoint, &[("x-api-key", req.api_key.unwrap_or("")), ("anthropic-version", "2023-06-01")], &body, "Anthropic")?;
    let (mut full_text, mut resolved_model, mut usage) = (String::new(), req.model.to_string(), TokenUsage::default());
    let mut blocks: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let cancelled = read_sse_json(resp, "Anthropic ", cancel, |doc| {
        match s(&doc["type"]).as_str() {
            "message_start" => {
                if let Some(m) = doc["message"]["model"].as_str().filter(|s| !s.is_empty()) { resolved_model = m.into(); }
                if doc["message"]["usage"].is_object() { usage = TokenUsage::from_anthropic(&doc["message"]["usage"]); }
            }
            "message_delta" => {
                for (k, slot) in [
                    ("output_tokens", &mut usage.output_tokens), ("input_tokens", &mut usage.input_tokens),
                    ("cache_read_input_tokens", &mut usage.cache_read_tokens), ("cache_creation_input_tokens", &mut usage.cache_write_tokens),
                ] {
                    if let Some(v) = doc["usage"][k].as_u64() { *slot = v; usage.metered = true; }
                }
            }
            "content_block_start" if doc["content_block"]["type"] == "tool_use" => {
                blocks.insert(doc["index"].as_u64().unwrap_or(0) as usize, (s(&doc["content_block"]["id"]), s(&doc["content_block"]["name"]), String::new()));
            }
            "content_block_delta" => {
                let (idx, d) = (doc["index"].as_u64().unwrap_or(0) as usize, &doc["delta"]);
                if d["type"] == "text_delta" {
                    if let Some(txt) = d["text"].as_str().filter(|s| !s.is_empty()) { full_text.push_str(txt); on_event(FastStreamDelta::Text(txt)); }
                } else if d["type"] == "thinking_delta" {
                    if let Some(think) = d["thinking"].as_str().filter(|s| !s.is_empty()) { on_event(FastStreamDelta::Thinking(think)); }
                } else if d["type"] == "input_json_delta" {
                    if let (Some(e), Some(part)) = (blocks.get_mut(&idx), d["partial_json"].as_str()) { e.2.push_str(part); }
                }
            }
            "error" => return Err(redact(&s(&doc["error"]["message"]), 220)),
            _ => {}
        }
        Ok(())
    })?;
    Ok(FastChatResponse::finish(cancelled, full_text, finalize_tool_calls(blocks, "ant"), resolved_model, usage))
}

fn stream_gemini(req: &StreamReq<'_>, on_event: &mut dyn FnMut(FastStreamDelta<'_>), cancel: &dyn Fn() -> bool) -> Result<FastChatResponse> {
    let prefix = if req.base.ends_with("/v1beta") { req.base.into() } else { format!("{}/v1beta", req.base) };
    let endpoint = format!("{prefix}/models/{}:streamGenerateContent?alt=sse", req.model);
    let mut contents: Vec<Value> = vec![];
    for m in req.messages {
        match m.role.as_str() {
            "assistant" => {
                let mut parts: Vec<Value> = (!m.content.is_empty()).then(|| json!({"text": m.content})).into_iter().collect();
                parts.extend(m.tool_calls.iter().map(|tc| json!({"functionCall": {"name": tc.name, "args": tc.arguments}})));
                contents.push(json!({"role": "model", "parts": parts}));
            }
            "tool" => {
                let parsed: Value = serde_json::from_str(&m.content).unwrap_or_else(|_| json!({"result": m.content}));
                push_grouped_user_block(
                    &mut contents, "parts",
                    json!({"functionResponse": {"name": m.tool_name.as_deref().unwrap_or("tool"), "response": parsed}}),
                    |p| p["role"] == "user" && p["parts"][0].get("functionResponse").is_some(),
                );
            }
            _ => contents.push(json!({"role": "user", "parts": gemini_user_parts(m)})),
        }
    }
    let mut body = json!({"contents": contents});
    if !req.system.trim().is_empty() { body["systemInstruction"] = json!({"parts": [{"text": req.system}]}); }
    if !req.tools.is_empty() {
        body["tools"] = json!([{"functionDeclarations": req.tools.iter().map(|t| json!({"name": t.name, "description": t.description, "parameters": t.parameters})).collect::<Vec<_>>()}]);
    }
    let resp = post_sse(req.client, &endpoint, &[("x-goog-api-key", req.api_key.unwrap_or(""))], &body, "Gemini")?;
    let (mut full_text, mut resolved_model, mut usage, mut tool_calls) = (String::new(), req.model.to_string(), TokenUsage::default(), vec![]);
    let cancelled = read_sse_json(resp, "Gemini ", cancel, |doc| {
        if let Some(err) = doc["error"]["message"].as_str().filter(|s| !s.is_empty()) { return Err(redact(err, 220)); }
        if doc["usageMetadata"].is_object() { usage = TokenUsage::from_gemini(&doc["usageMetadata"]); }
        if let Some(m) = doc["modelVersion"].as_str().filter(|s| !s.is_empty()) { resolved_model = m.into(); }
        for part in array(&doc["candidates"][0]["content"]["parts"]) {
            if part["thought"] == true {
                if let Some(think) = part["text"].as_str().filter(|s| !s.is_empty()) { on_event(FastStreamDelta::Thinking(think)); }
            } else if let Some(txt) = part["text"].as_str().filter(|s| !s.is_empty()) {
                full_text.push_str(txt); on_event(FastStreamDelta::Text(txt));
            }
            if part["functionCall"].is_object() {
                let name = s(&part["functionCall"]["name"]);
                if !name.is_empty() {
                    let args = if part["functionCall"]["args"].is_object() { part["functionCall"]["args"].clone() } else { json!({}) };
                    tool_calls.push(ToolCall { id: format!("gem_{}", tool_calls.len()), name, arguments: args });
                }
            }
        }
        Ok(())
    })?;
    Ok(FastChatResponse::finish(cancelled, full_text, tool_calls, resolved_model, usage))
}

pub fn test_connection(root: &Path, cfg: &FastBrainConfig) -> Value {
    let started = Instant::now();
    let dur = || (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    match complete_chat(root, cfg, "You are Zeno Fast Brain connectivity probe. Reply with one line starting with OK.", &[ChatTurnMessage::user("Reply OK")], &[]) {
        Ok(res) => {
            let duration = dur();
            usage::record(root, UsageRow {
                kind: "probe", domain: "probe", session: None, event_id: None, engine: "fast_brain",
                provider: &cfg.provider, model: &res.model, ok: true, duration_seconds: Some(duration), usage: &res.usage,
            });
            json!({"ok": true, "provider": cfg.provider, "model": res.model, "duration_seconds": duration, "summary": redact(&res.text, 240), "usage": res.usage})
        }
        Err(err) => json!({"ok": false, "provider": cfg.provider, "model": effective_model(cfg), "duration_seconds": dur(), "error": redact(&err, 240)}),
    }
}

/// (system, user) messages of the Fast Brain degraded triage.
fn fallback_messages(root: &Path, source: &str, domain: &str, summary: &Value, context_blocks: &[Value]) -> Result<(String, String)> {
    let loc = crate::runtime::locale(root);
    let user_msg = crate::prompts::tr(loc, "fast.fallback.user", &[
        ("source", source), ("domain", domain), ("summary", &serde_json::to_string(summary).unwrap_or_default()),
        ("map", &domain_map::render(root)?), ("context", &serde_json::to_string_pretty(&context_blocks).unwrap_or_default()),
    ]);
    Ok((crate::prompts::text(loc, "fast.fallback.system").into(), user_msg))
}

pub fn fallback_triage(root: &Path, cfg: &BrainConfig, domain: &str, source: &str, summary: &Value) -> Result<(String, String, TokenUsage)> {
    let fb = &cfg.fast_brain;
    if !fb.enabled || !fb.fallback_on_deep_failure { return Err("fast brain fallback disabled".into()); }
    if !has_api_key(root, fb) { return Err("fast brain API key not configured".into()); }
    let todos_store = Todos::new(root);
    let reg = todos_store.registry()?;
    let single = reg.resolve(domain);
    let recent_wechat = overview::wechat_rows(root, 24, 150);
    let mut context_blocks = vec![];
    for d in reg.domains.iter().filter(|d| single.as_deref().is_none_or(|id| d.id == id)) {
        let open_todos: Vec<Value> = todos_store.list(&d.id, false)?.into_iter().take(15)
            .map(|t| json!({"id": t.id, "priority": t.priority, "due": t.due, "text": t.text})).collect();
        let wechat_rows: Vec<Value> = recent_wechat.iter()
            .filter(|r| message_domain(&reg, &r["domain"]).as_deref() == Some(d.id.as_str()))
            .rev().take(15)
            .map(|r| json!({"id": r["id"], "chat": r["chat_name"], "sender": r["sender"], "content": s(&r["content"]).chars().take(160).collect::<String>()}))
            .collect();
        context_blocks.push(json!({"domain": d.id, "label": d.label, "isolation": d.isolation, "open_todos": open_todos, "recent_wechat": wechat_rows}));
    }
    let (sys, user_msg) = fallback_messages(root, source, domain, summary, &context_blocks)?;
    let res = complete_chat(root, fb, &sys, &[ChatTurnMessage::user(user_msg)], &[])?;
    events::log_warn(root, &format!("Fast Brain fallback succeeded (domain={domain}, source={source}, model={})", res.model));
    Ok((res.model, redact(&res.text, 240), res.usage))
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::io::{Read, Write};
    use std::time::Duration;

    pub fn canned_server(responses: Vec<(u16, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        canned_server_with_timeout(responses, crate::testkit::DEFAULT_ACCEPT_TIMEOUT)
    }

    pub fn canned_server_with_timeout(
        responses: Vec<(u16, String)>,
        accept_timeout: Duration,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut bodies = vec![];
            let expected = responses.len();
            for (idx, (status, body)) in responses.into_iter().enumerate() {
                let (mut conn, _) = match crate::testkit::accept_with_timeout(&listener, accept_timeout) {
                    Ok(Some(pair)) => pair,
                    Ok(None) => panic!(
                        "canned_server timed out after {accept_timeout:?} waiting for connection {}/{expected}",
                        idx + 1,
                    ),
                    Err(e) => panic!(
                        "canned_server accept failed on connection {}/{expected}: {e}",
                        idx + 1,
                    ),
                };
                conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let (mut buf, mut chunk, mut req_body) = (vec![], [0u8; 8192], String::new());
                while let Ok(n) = conn.read(&mut chunk) {
                    if n == 0 { break; }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end].lines().find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok())?
                        }).unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            req_body = String::from_utf8_lossy(&buf[end + 4..end + 4 + len]).into_owned();
                            break;
                        }
                    }
                }
                bodies.push(req_body);
                let ctype = if status == 200 { "text/event-stream" } else { "application/json" };
                let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
            bodies
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    pub fn sse(events: &[serde_json::Value]) -> String {
        let mut out: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
        if !events.iter().any(|e| e["choices"].as_array().is_some_and(|choices| choices.iter().any(|c| !c["finish_reason"].is_null()))) {
            let reason = if events.iter().any(|e| e["choices"].as_array().is_some_and(|choices| choices.iter().any(|c| c["delta"]["tool_calls"].is_array()))) { "tool_calls" } else { "stop" };
            out.push_str(&format!("data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"{reason}\"}}]}}\n\n"));
        }
        out.push_str("data: [DONE]\n\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{canned_server, sse};
    use super::*;

    fn fb(provider: &str, base: &str) -> FastBrainConfig {
        serde_json::from_value(json!({
            "enabled": true, "provider": provider, "base_url": base, "model": "m-req",
            "env_var": "ZENO_TEST_UNSET_KEY_VAR", "keychain_service": "zeno-test-none",
        })).unwrap()
    }

    #[test]
    fn stream_chat_reports_usage_per_provider() {
        let root = util::test_root();
        let body = sse(&[
            json!({"model": "gpt-x", "choices": [{"delta": {"content": "Hi"}}]}),
            json!({"model": "gpt-x", "choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 20, "prompt_tokens_details": {"cached_tokens": 60}}}),
        ]) + "data: [DONE]\n\n";
        let (base, srv) = canned_server(vec![(200, body)]);
        let res = complete_chat(root.path(), &fb("openai_compatible", &format!("{base}/v1")), "sys", &[ChatTurnMessage::user("q")], &[]).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&srv.join().unwrap()[0]).unwrap()["stream_options"]["include_usage"], true);
        assert_eq!((res.text.as_str(), res.usage.input_tokens, res.usage.cache_read_tokens, res.usage.output_tokens, res.usage.calls, res.usage.metered), ("Hi", 40, 60, 20, 1, true));

        let (base, srv) = canned_server(vec![(200, sse(&[
            json!({"type": "message_start", "message": {"model": "claude-x", "usage": {"input_tokens": 50, "output_tokens": 1, "cache_read_input_tokens": 7, "cache_creation_input_tokens": 3}}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "yo"}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 42}}),
        ]))]);
        let res = complete_chat(root.path(), &fb("anthropic", &base), "sys", &[ChatTurnMessage::user("q")], &[]).unwrap();
        srv.join().unwrap();
        assert_eq!((res.model.as_str(), res.usage.input_tokens, res.usage.output_tokens, res.usage.cache_read_tokens, res.usage.cache_write_tokens), ("claude-x", 50, 42, 7, 3));

        let (base, srv) = canned_server(vec![(200, sse(&[
            json!({"candidates": [{"content": {"parts": [{"text": "a"}]}}], "usageMetadata": {"promptTokenCount": 5}}),
            json!({"candidates": [{"content": {"parts": [{"text": "b"}]}}], "modelVersion": "gemini-x-001", "usageMetadata": {"promptTokenCount": 30, "cachedContentTokenCount": 10, "candidatesTokenCount": 4, "thoughtsTokenCount": 2}}),
        ]))]);
        let res = complete_chat(root.path(), &fb("gemini", &base), "sys", &[ChatTurnMessage::user("q")], &[]).unwrap();
        srv.join().unwrap();
        assert_eq!((res.text.as_str(), res.model.as_str(), res.usage.input_tokens, res.usage.cache_read_tokens, res.usage.output_tokens), ("ab", "gemini-x-001", 20, 10, 6));

        let (base, srv) = canned_server(vec![(200, sse(&[json!({"choices": [{"delta": {"content": "x"}}]})]))]);
        let res = complete_chat(root.path(), &fb("openai_compatible", &format!("{base}/v2")), "", &[ChatTurnMessage::user("q")], &[]).unwrap();
        srv.join().unwrap();
        assert!(!res.usage.metered && res.usage.calls == 1);
    }

    #[test]
    fn only_request_shape_rejections_remember_the_usage_downgrade() {
        for (body, want) in [
            (r#"{"error":"Unrecognized request argument supplied: stream_options"}"#, true),
            (r#"{"error":"invalid request body"}"#, true),
            (r#"{"error":"rate limit exceeded, invalid state"}"#, false),
            (r#"{"error":"server overloaded"}"#, false),
            (r#"{"error":"This model's maximum context length is 128000 tokens"}"#, false),
            (r#"{"error":"bad model"}"#, false),
        ] {
            assert_eq!(rejects_request_shape(body), want, "{body}");
        }
    }

    #[test]
    fn openai_stream_options_rejection_downgrades_once_per_base_url() {
        let root = util::test_root();
        let ok = sse(&[json!({"choices": [{"delta": {"content": "fine"}}]})]);
        for err_msg in [r#"{"error":{"message":"Unrecognized request argument supplied: stream_options"}}"#, r#"{"error":"invalid request body"}"#] {
            let (base, srv) = canned_server(vec![(400, err_msg.into()), (200, ok.clone()), (200, ok.clone())]);
            let cfg = fb("openai_compatible", &format!("{base}/v1"));
            for _ in 0..2 { assert_eq!(complete_chat(root.path(), &cfg, "", &[ChatTurnMessage::user("q")], &[]).unwrap().text, "fine"); }
            let reqs = srv.join().unwrap();
            assert_eq!(reqs.len(), 3);
            assert!(reqs[0].contains("stream_options") && !reqs[1].contains("stream_options") && !reqs[2].contains("stream_options"));
        }
        let (base, srv) = canned_server(vec![
            (400, r#"{"error":{"message":"bad model"}}"#.into()), (400, r#"{"error":{"message":"retry also bad"}}"#.into()),
            (400, r#"{"error":{"message":"bad model"}}"#.into()), (400, r#"{"error":{"message":"bad model"}}"#.into()),
        ]);
        let cfg = fb("openai_compatible", &format!("{base}/v1"));
        for _ in 0..2 {
            let err = complete_chat(root.path(), &cfg, "", &[ChatTurnMessage::user("q")], &[]).unwrap_err();
            assert!(err.contains("HTTP 400") && err.contains("bad model"), "{err}");
        }
        let reqs = srv.join().unwrap();
        assert_eq!(reqs.len(), 4);
        assert!(reqs[0].contains("stream_options") && !reqs[1].contains("stream_options") && reqs[2].contains("stream_options"));

        let (base, srv) = canned_server(vec![(500, r#"{"error":"boom"}"#.into())]);
        assert!(complete_chat(root.path(), &fb("openai_compatible", &format!("{base}/v1")), "", &[ChatTurnMessage::user("q")], &[]).unwrap_err().contains("HTTP 500"));
        assert_eq!(srv.join().unwrap().len(), 1);
    }

    #[test]
    fn user_images_are_sent_natively_per_provider() {
        let root = util::test_root();
        let img = ImagePart { mime: "image/png".into(), data_base64: "iVBORw0KGgo=".into() };
        let msgs = [ChatTurnMessage::user("earlier"), ChatTurnMessage::assistant("ok", vec![]), ChatTurnMessage::user_with_images("这是什么", vec![img.clone(), img])];
        let wire = |provider: &str, path: &str, reply: Value| {
            let (base, srv) = canned_server(vec![(200, sse(&[reply]))]);
            complete_chat(root.path(), &fb(provider, &format!("{base}{path}")), "sys", &msgs, &[]).unwrap();
            serde_json::from_str::<Value>(&srv.join().unwrap()[0]).unwrap()
        };

        let openai = wire("openai_compatible", "/v1", json!({"choices": [{"delta": {"content": "x"}}]}));
        let m = &openai["messages"];
        assert_eq!((&m[1]["content"], &m[2]["content"]), (&json!("earlier"), &json!("ok")), "text-only turns stay plain strings");
        assert_eq!(m[3]["content"], json!([
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgo="}},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgo="}},
            {"type": "text", "text": "这是什么"},
        ]));

        let anthropic = wire("anthropic", "", json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "x"}}));
        let m = &anthropic["messages"];
        assert_eq!(m[0]["content"], json!("earlier"));
        assert_eq!(m[2]["content"][0], json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo="}}));
        assert_eq!((m[2]["content"].as_array().unwrap().len(), &m[2]["content"][2]), (3, &json!({"type": "text", "text": "这是什么"})));

        let gemini = wire("gemini", "", json!({"candidates": [{"content": {"parts": [{"text": "x"}]}}]}));
        let c = &gemini["contents"];
        assert_eq!(c[0]["parts"], json!([{"text": "earlier"}]));
        assert_eq!(c[2]["parts"], json!([
            {"inlineData": {"mimeType": "image/png", "data": "iVBORw0KGgo="}},
            {"inlineData": {"mimeType": "image/png", "data": "iVBORw0KGgo="}},
            {"text": "这是什么"},
        ]));
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        let (sys, user) = fallback_messages(r, "prescreen_guard", "work", &serde_json::json!({"n": 1}), &[serde_json::json!({"domain": "work"})]).unwrap();
        snap("fast_fallback", &format!("{sys}\n=====\n{user}"), Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::prompts::{assert_en as en, en_root};
        let tmp = en_root();
        let r = tmp.path();
        let (sys, user) = fallback_messages(r, "prescreen_guard", "work", &serde_json::json!({"n": 1}), &[]).unwrap();
        en("fast_fallback", &format!("{sys}\n{user}"));
    }

    fn panic_message(err: Box<dyn std::any::Any + Send>) -> String {
        if let Some(s) = err.downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = err.downcast_ref::<String>() {
            s.clone()
        } else {
            String::new()
        }
    }

    #[test]
    fn canned_server_exits_promptly_when_no_client_connects() {
        use super::test_support::canned_server_with_timeout;
        let start = std::time::Instant::now();
        let (_base, srv) = canned_server_with_timeout(
            vec![(200, "ok".into())],
            std::time::Duration::from_millis(50),
        );
        let msg = panic_message(srv.join().expect_err("expected accept timeout failure"));
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "elapsed: {:?}", start.elapsed());
        assert!(msg.contains("timed out") && msg.contains("1/1"), "{msg}");
    }

    #[test]
    fn canned_server_exits_promptly_when_client_makes_fewer_requests_than_expected() {
        use super::test_support::canned_server_with_timeout;
        use std::io::{Read, Write};
        let (base, srv) = canned_server_with_timeout(
            vec![(200, "first".into()), (200, "second".into())],
            std::time::Duration::from_millis(60),
        );
        let addr = base.strip_prefix("http://").unwrap();
        let mut conn = std::net::TcpStream::connect(addr).unwrap();
        conn.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
        conn.write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\nhi").unwrap();
        let mut resp = String::new();
        conn.read_to_string(&mut resp).unwrap();
        assert!(resp.ends_with("first"), "{resp}");
        drop(conn);

        let start = std::time::Instant::now();
        let msg = panic_message(srv.join().expect_err("expected timeout on missing second request"));
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "elapsed: {:?}", start.elapsed());
        assert!(msg.contains("timed out") && msg.contains("2/2"), "{msg}");
    }
}
