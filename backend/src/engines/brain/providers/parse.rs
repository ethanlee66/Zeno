//! Structured CLI output: run results, usage, and the live events of a streaming chat.
use super::CHAT_PERMISSION_PROMPT_TOOL;
use crate::base::{events::redact, tool_args, usage::TokenUsage, util::{self, redact_secrets, s}};
use serde_json::{Value, json};

pub use crate::base::usage::ContextUsage;

pub struct CliRunResult {
    pub ok: bool, pub exit_code: i32, pub duration_seconds: f64, pub resolved_model: String,
    pub conversation_id: String, pub num_turns: Option<u64>, pub cost_usd: Option<f64>,
    pub usage: TokenUsage, pub context_usage: Option<ContextUsage>, pub summary: String, pub full_text: String, pub error: Option<String>,
    pub error_code: Option<String>,
    pub command_preview: String, pub cancelled: bool,
    /// Usage-accounting engine: `local_cli`, or `fast_brain` for a Fast Brain single shot (`brain::oneshot`).
    pub engine: &'static str,
}
impl CliRunResult {
    pub(crate) fn from_parsed(p: ParsedOutput, exit_code: i32, duration_seconds: f64, command_preview: String, cancelled: bool) -> Self {
        Self {
            ok: p.ok, exit_code, duration_seconds, resolved_model: p.resolved_model,
            conversation_id: p.conversation_id, num_turns: p.num_turns, cost_usd: p.cost_usd,
            usage: p.usage, context_usage: None, summary: p.summary, full_text: p.full_text, error: p.error, error_code: p.error_code, command_preview, cancelled,
            engine: "local_cli",
        }
    }
}

pub struct ParsedOutput {
    pub ok: bool, pub summary: String, pub full_text: String, pub error: Option<String>,
    pub error_code: Option<String>,
    pub resolved_model: String, pub conversation_id: String, pub num_turns: Option<u64>,
    pub cost_usd: Option<f64>, pub usage: TokenUsage,
}

struct ParseMeta {
    resolved_model: String, conversation_id: String, num_turns: Option<u64>, cost_usd: Option<f64>, usage: TokenUsage,
}
impl ParseMeta {
    fn set_cid(&mut self, v: &Value) { let c = s(v); if !c.is_empty() { self.conversation_id = c; } }
    fn ok(self, body: &str) -> ParsedOutput { self.ok_with(redact(body, 280), body) }
    fn ok_with(self, summary: String, body: &str) -> ParsedOutput {
        ParsedOutput {
            ok: true, summary, full_text: redact_secrets(body), error: None, error_code: None,
            resolved_model: self.resolved_model, conversation_id: self.conversation_id,
            num_turns: self.num_turns, cost_usd: self.cost_usd, usage: self.usage,
        }
    }
    fn err(self, msg: &str) -> ParsedOutput { self.err_raw(redact(msg, 240)) }
    fn err_raw(self, error: String) -> ParsedOutput {
        ParsedOutput {
            ok: false, summary: String::new(), full_text: String::new(), error: Some(error), error_code: None,
            resolved_model: self.resolved_model, conversation_id: self.conversation_id,
            num_turns: self.num_turns, cost_usd: self.cost_usd, usage: self.usage,
        }
    }
    fn err_coded(self, code: &str, error: String) -> ParsedOutput {
        ParsedOutput { error_code: Some(code.into()), ..self.err_raw(error) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChatStreamEvent {
    TextDelta(String),
    ThinkingDelta(String),
    MessageBreak,
    BlockEnd,
    ToolStart { id: String, name: String, arguments: Value },
    ToolDone { id: String, name: String, ok: bool, summary: String, arguments: Value },
    /// claude consumed an injected user message (its `--replay-user-messages` echo carries the uuid we sent).
    SteerAck(String),
}

/// Limits of the tool arguments stored with an Ask Zeno reply.
pub(crate) const CHAT_ARGS: tool_args::Limits = tool_args::Limits { max_args: 10, text_chars: 240, nested_chars: 200, keep_line_breaks: false };

fn sanitize_tool_output(raw: &str, max_chars: usize) -> String {
    let redacted = redact_secrets(&util::redact_secret_patterns(raw));
    let trimmed = redacted.trim();
    if trimmed.chars().count() <= max_chars { trimmed.to_string() }
    else { util::clip(trimmed, max_chars.saturating_sub(1)) }
}

fn claude_tool_result_summary(content: &Value) -> String {
    if let Some(text) = content.as_str() { return sanitize_tool_output(text, 800); }
    let Some(arr) = content.as_array() else { return String::new() };
    let joined = arr.iter().filter_map(|i| i.get("text").and_then(Value::as_str).or_else(|| i.as_str())).collect::<Vec<_>>().join("\n");
    sanitize_tool_output(&joined, 800)
}

fn unwrap_agy_mcp_call(name: String, su: &Value) -> (String, Value) {
    let params = &su["tool_info"]["parameters"];
    if name == "call_mcp_tool" {
        let tool_name = [s(&params["ToolName"]), s(&params["tool_name"])]
            .into_iter().find(|n| !n.trim().is_empty()).unwrap_or_default();
        if !tool_name.is_empty() {
            let server = [s(&params["ServerName"]), s(&params["server_name"])]
                .into_iter().find(|n| !n.trim().is_empty()).unwrap_or_default();
            let resolved = if !server.is_empty() && !tool_name.starts_with("mcp__") {
                format!("mcp__{}__{}", server.trim(), tool_name.trim())
            } else {
                tool_name.trim().to_string()
            };
            let raw_args = params.get("Arguments").or_else(|| params.get("arguments"));
            let parsed_args = match raw_args {
                Some(Value::String(text)) => serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!({})),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => json!({}),
            };
            return (resolved, tool_args::sanitize(&parsed_args, &CHAT_ARGS));
        }
    }
    (name, tool_args::sanitize_agy_step(su, &CHAT_ARGS))
}

#[derive(Default)]
pub(crate) struct StreamLineDecoder {
    agy_last_text_step: Option<u64>,
    claude_saw_thinking_delta: bool,
}

impl StreamLineDecoder {
    pub(crate) fn decode(&mut self, provider: &str, line: &str) -> (Vec<ChatStreamEvent>, bool) {
        if provider != "claude" && provider != "agy" { return (vec![], true); }
        let trimmed = line.trim();
        if trimmed.is_empty() { return (vec![], true); }
        let Ok(doc) = serde_json::from_str::<Value>(trimmed) else {
            return (vec![], !trimmed.starts_with('{'));
        };
        if provider == "agy" { self.decode_agy(&doc) } else { self.decode_claude(&doc) }
    }

    fn decode_agy(&mut self, doc: &Value) -> (Vec<ChatStreamEvent>, bool) {
        match doc["event"].as_str() {
            Some("init" | "result") => (vec![], true),
            Some("step_update") => {
                let mut events = vec![];
                let su = &doc["step_update"];
                let (step_type, state, step_index) = (s(&su["step_type"]), s(&su["state"]), su["step_index"].as_u64());
                if step_type == "agent_response" {
                    let delta = s(&su["text_delta"]);
                    if !delta.is_empty() {
                        if let Some(idx) = step_index {
                            if self.agy_last_text_step.is_some_and(|p| p != idx) {
                                events.push(ChatStreamEvent::MessageBreak);
                            }
                            self.agy_last_text_step = Some(idx);
                        }
                        events.push(ChatStreamEvent::TextDelta(delta));
                    }
                    if state == "DONE" { events.push(ChatStreamEvent::BlockEnd); }
                } else if matches!(step_type.as_str(), "thinking" | "thought" | "reasoning") {
                    let delta = crate::base::util::first_str(su, &["text_delta", "thought_delta", "text", "content"]).unwrap_or("");
                    if !delta.is_empty() {
                        events.push(ChatStreamEvent::ThinkingDelta(delta.to_string()));
                    }
                    if state == "DONE" { events.push(ChatStreamEvent::BlockEnd); }
                } else if step_type == "tool" || su["subagent_info"].is_object() {
                    let id = step_index.map_or_else(|| "agy-step".into(), |i| format!("agy-step-{i}"));
                    let raw_name = [s(&su["tool_name"]), s(&su["tool_info"]["name"])].into_iter()
                        .find(|n| !n.is_empty())
                        .unwrap_or_else(|| if su["subagent_info"].is_object() { "invoke_subagent" } else { "tool" }.into());
                    let (name, arguments) = unwrap_agy_mcp_call(raw_name, su);
                    if name != CHAT_PERMISSION_PROMPT_TOOL {
                        if state == "ACTIVE" {
                            events.extend([ChatStreamEvent::BlockEnd, ChatStreamEvent::ToolStart { id, name, arguments }]);
                        } else if !state.is_empty() {
                            let err_val = &su["tool_info"]["error"];
                            let has_err = !err_val.is_null();
                            let ok = state == "DONE" && !has_err;
                            let summary = if has_err {
                                err_val["message"].as_str().or_else(|| err_val.as_str())
                                    .map(|m| tool_args::compact(m, 180)).filter(|m| !m.is_empty())
                                    .unwrap_or_else(|| "执行失败".into())
                            } else if !ok {
                                format!("状态：{state}")
                            } else {
                                su["tool_info"]["output"].as_str().map(|o| sanitize_tool_output(o, 800))
                                    .filter(|o| !o.is_empty()).unwrap_or_else(|| "已返回".into())
                            };
                            events.push(ChatStreamEvent::ToolDone { id, name, ok, summary, arguments });
                        }
                    }
                }
                (events, false)
            }
            _ => (vec![], true),
        }
    }

    fn decode_claude(&mut self, doc: &Value) -> (Vec<ChatStreamEvent>, bool) {
        let is_main = doc["parent_tool_use_id"].is_null();
        match doc["type"].as_str() {
            Some("stream_event") => {
                let mut events = vec![];
                let ev = &doc["event"];
                if is_main {
                    match ev["type"].as_str() {
                        Some("message_start") => {
                            self.claude_saw_thinking_delta = false;
                            events.push(ChatStreamEvent::MessageBreak);
                        }
                        Some("content_block_stop" | "message_stop") => events.push(ChatStreamEvent::BlockEnd),
                        Some("content_block_start") if ev["content_block"]["type"] == "tool_use" => {
                            events.push(ChatStreamEvent::BlockEnd);
                            let name = s(&ev["content_block"]["name"]);
                            if !name.is_empty() && name != CHAT_PERMISSION_PROMPT_TOOL {
                                let raw_id = s(&ev["content_block"]["id"]);
                                let id = if raw_id.is_empty() { format!("claude-block-{}", ev["index"].as_u64().unwrap_or(0)) } else { raw_id };
                                events.push(ChatStreamEvent::ToolStart { id, name, arguments: tool_args::sanitize(&ev["content_block"]["input"], &CHAT_ARGS) });
                            }
                        }
                        Some("content_block_delta") if ev["delta"]["type"] == "text_delta" => {
                            let text = s(&ev["delta"]["text"]);
                            if !text.is_empty() { events.push(ChatStreamEvent::TextDelta(text)); }
                        }
                        Some("content_block_delta") if ev["delta"]["type"] == "thinking_delta" => {
                            let text = s(&ev["delta"]["thinking"]);
                            if !text.is_empty() {
                                self.claude_saw_thinking_delta = true;
                                events.push(ChatStreamEvent::ThinkingDelta(text));
                            }
                        }
                        _ => {}
                    }
                }
                (events, false)
            }
            Some("assistant") => {
                let mut events = vec![];
                if is_main {
                    for block in crate::base::events::array(&doc["message"]["content"]) {
                        if block["type"] == "tool_use" {
                            let (id, name) = (s(&block["id"]), s(&block["name"]));
                            if !id.is_empty() && !name.is_empty() && name != CHAT_PERMISSION_PROMPT_TOOL {
                                events.push(ChatStreamEvent::ToolStart { id, name, arguments: tool_args::sanitize(&block["input"], &CHAT_ARGS) });
                            }
                        } else if block["type"] == "thinking" && !self.claude_saw_thinking_delta {
                            if let Some(t) = block["thinking"].as_str().filter(|t| !t.trim().is_empty()) {
                                events.push(ChatStreamEvent::ThinkingDelta(t.to_string()));
                                events.push(ChatStreamEvent::BlockEnd);
                            }
                        }
                    }
                }
                (events, false)
            }
            Some("user") if doc["isReplay"] == true => {
                let id = s(&doc["uuid"]);
                (if is_main && !id.is_empty() { vec![ChatStreamEvent::SteerAck(id)] } else { vec![] }, false)
            }
            Some("user") => {
                let mut events = vec![];
                if is_main {
                    for block in crate::base::events::array(&doc["message"]["content"]) {
                        if block["type"] == "tool_result" {
                            let id = s(&block["tool_use_id"]);
                            if !id.is_empty() {
                                let ok = block["is_error"] != true;
                                let raw = claude_tool_result_summary(&block["content"]);
                                let summary = if !raw.is_empty() { raw } else if ok { "已返回".into() } else { "执行失败".into() };
                                events.push(ChatStreamEvent::ToolDone { id, name: String::new(), ok, summary, arguments: Value::Null });
                            }
                        }
                    }
                }
                (events, false)
            }
            Some("system") => (vec![], false),
            _ => (vec![], true),
        }
    }
}

#[cfg(test)]
pub fn stream_line_event(provider: &str, line: &str) -> (Vec<ChatStreamEvent>, bool) {
    StreamLineDecoder::default().decode(provider, line)
}

fn is_claude_stream_line(doc: &Value) -> bool {
    matches!(doc["type"].as_str(), Some("system" | "stream_event" | "assistant" | "user"))
}

/// Every `result` line in order: a chat run that absorbed a late steer answers it in a follow-up turn with its own
/// `result` (`modelUsage` / `total_cost_usd` are cumulative, so the last one carries the run's usage).
fn claude_result_docs(stdout: &str) -> Vec<Value> {
    stdout.lines().map(str::trim)
        .filter(|l| l.starts_with('{') && l.contains("\"result\""))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|doc| doc["type"] == "result")
        .collect()
}

fn claude_result_doc(stdout: &str) -> Option<Value> {
    claude_result_docs(stdout).pop().or_else(|| parse_last_json(stdout).filter(|doc| !is_claude_stream_line(doc)))
}

pub(crate) fn cli_usage(provider: &str, stdout: &str) -> TokenUsage {
    let mut usage = match provider {
        "claude" => claude_result_doc(stdout).map(|d| TokenUsage::from_claude_cli(&d)).unwrap_or_default(),
        "codex" => TokenUsage::from_codex_stdout(stdout),
        "agy" => {
            let mut found = TokenUsage::default();
            for line in stdout.lines() {
                if let Ok(ev) = serde_json::from_str::<Value>(line.trim()) {
                    for doc in [&ev, &ev["result"]] {
                        let u = TokenUsage::from_any(doc);
                        if u.metered { found = u; }
                    }
                }
            }
            found
        }
        _ => parse_last_json(stdout).map(|d| TokenUsage::from_any(&d)).unwrap_or_default(),
    };
    usage.calls = 1;
    usage
}

pub fn parse_output_full(provider: &str, code: i32, stdout: &str, stderr: &str) -> ParsedOutput {
    let mut meta = ParseMeta {
        resolved_model: String::new(), conversation_id: String::new(),
        num_turns: None, cost_usd: None, usage: cli_usage(provider, stdout),
    };
    let first_nonempty = |candidates: &[&str], fallback: String| -> String {
        candidates.iter().find(|s| !s.trim().is_empty()).map(|s| (*s).to_string()).unwrap_or(fallback)
    };

    if provider == "claude" {
        let result_doc = claude_result_doc(stdout);
        if result_doc.is_none() && stdout.lines().any(|l| serde_json::from_str::<Value>(l.trim()).is_ok_and(|d| is_claude_stream_line(&d))) {
            let err = first_nonempty(&[stderr], format!("claude 未返回最终结果（exit code {code}）"));
            return meta.err(&err);
        }
        if let Some(doc) = result_doc {
            let docs = claude_result_docs(stdout);
            let (is_error, mut result_text) = (doc["is_error"] == true, s(&doc["result"]));
            if docs.len() > 1 && !is_error {
                result_text = docs.iter().filter(|d| d["is_error"] != true).map(|d| s(&d["result"]))
                    .filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n\n");
            }
            if !is_error && result_text.trim().is_empty() && doc.get("structured_output").is_some_and(|v| !v.is_null()) {
                result_text = serde_json::to_string(&doc["structured_output"]).unwrap_or_default();
            }
            if is_error && result_text.trim().is_empty() && let Some(errs) = doc["errors"].as_array() {
                let joined: Vec<&str> = errs.iter().filter_map(Value::as_str).map(str::trim)
                    .filter(|e| !e.is_empty() && !e.starts_with("[ede_diagnostic]")).collect();
                if !joined.is_empty() { result_text = joined.join("；"); }
            }
            meta.num_turns = if docs.len() > 1 { Some(docs.iter().filter_map(|d| d["num_turns"].as_u64()).sum()) } else { doc["num_turns"].as_u64() };
            meta.cost_usd = doc["total_cost_usd"].as_f64();
            meta.set_cid(&doc["session_id"]);
            if let Some((name, _)) = doc["modelUsage"].as_object()
                .and_then(|m| m.iter().max_by_key(|(_, u)| u["outputTokens"].as_u64().unwrap_or(0)))
            {
                meta.resolved_model = name.clone();
            }
            let denials = doc["permission_denials"].as_array().map_or(0, Vec::len);
            if code == 0 && !is_error {
                let mut note = redact(&result_text, 280);
                if denials > 0 { note = format!("{note} (permission_denials={denials})"); }
                return meta.ok_with(note, &result_text);
            }
            return meta.err(&first_nonempty(&[&result_text, stderr], format!("claude exited with code {code}")));
        }
    } else if provider == "codex" {
        let (mut last_message, mut last_error) = (String::new(), String::new());
        for line in stdout.lines() {
            if let Ok(ev) = serde_json::from_str::<Value>(line.trim()) {
                match s(&ev["type"]).as_str() {
                    // Only the agent's own messages: reasoning / command / tool items also carry `text`.
                    "item.completed" if ev["item"]["type"] == "agent_message" => { let t = s(&ev["item"]["text"]); if !t.trim().is_empty() { last_message = t; } }
                    "error" | "turn.failed" => {
                        let m = first_nonempty(&[&s(&ev["message"]), &s(&ev["error"]["message"])], String::new());
                        if !m.is_empty() { last_error = m; }
                    }
                    _ => {}
                }
            }
        }
        if code == 0 && last_error.is_empty() { return meta.ok(if last_message.is_empty() { stdout } else { &last_message }); }
        return meta.err(&first_nonempty(&[&last_error, stderr], format!("codex exited with code {code}")));
    } else if provider == "agy" {
        let mut final_result: Option<Value> = None;
        for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
            let Ok(ev) = serde_json::from_str::<Value>(line) else { continue };
            match s(&ev["event"]).as_str() {
                "init" => {
                    let m = s(&ev["init"]["model"]);
                    if !m.is_empty() { meta.resolved_model = m; }
                    meta.set_cid(&ev["conversation_id"]);
                    if meta.conversation_id.is_empty() { meta.set_cid(&ev["init"]["conversation_id"]); }
                }
                "result" if ev["result"].is_object() => {
                    meta.set_cid(&ev["result"]["conversation_id"]);
                    if meta.conversation_id.is_empty() { meta.set_cid(&ev["conversation_id"]); }
                    final_result = Some(ev["result"].clone());
                }
                _ if ev["status"].is_string() && (ev.get("response").is_some() || ev.get("error").is_some()) => { meta.set_cid(&ev["conversation_id"]); final_result = Some(ev); }
                _ => {}
            }
        }
        if let Some(doc) = final_result {
            let (status, response, err_field, finished_reason) = (
                s(&doc["status"]),
                s(&doc["response"]),
                s(&doc["error"]),
                s(&doc["finished_reason"]),
            );
            meta.num_turns = doc["num_turns"].as_u64();
            if finished_reason.eq_ignore_ascii_case("print_timeout") || stderr.contains("reason\":\"print_timeout\"") {
                return meta.err_raw("单轮对话执行已达超时上限，已产生的上下文已保留，可直接继续发送消息接着处理。".into());
            }
            if code == 0 && status == "SUCCESS" && err_field.is_empty() {
                if response.trim().is_empty() {
                    let denied = super::agy::extract_denied_actions(&doc["denied_actions"]);
                    if !denied.is_empty() {
                        return meta.err_coded(
                            "permission_denied",
                            format!(
                                "Antigravity 未生成回复（权限被拒：{}）。后台工具可能被权限拒绝或执行已中断；请检查聊天权限设置，或切换引擎重试。",
                                denied.join("、")
                            ),
                        );
                    }
                }
                return meta.ok(&response);
            }
            let status_err = if !status.is_empty() && status != "SUCCESS" { format!("agy status={status}") } else { String::new() };
            return meta.err(&first_nonempty(&[&err_field, stderr, &status_err], format!("agy exited with code {code}")));
        }
        return meta.err_raw(if stderr.trim().is_empty() { format!("Antigravity 未返回最终结果（exit code {code}）") } else { redact(stderr, 240) });
    } else if let Some(doc) = parse_last_json(stdout) {
        let is_error = doc["is_error"] == true || doc["ok"] == false;
        let text = [s(&doc["result"]), s(&doc["text"]), s(&doc["message"])].into_iter().find(|v| !v.trim().is_empty()).unwrap_or_default();
        let err_field = s(&doc["error"]);
        if code == 0 && !is_error && err_field.is_empty() { return meta.ok(if text.is_empty() { stdout } else { &text }); }
        return meta.err(&first_nonempty(&[&err_field, &text, stderr], format!("{provider} exited with code {code}")));
    }
    if code == 0 { meta.ok(stdout) } else { meta.err(&first_nonempty(&[stderr, stdout], format!("{provider} exited with code {code}"))) }
}

#[cfg(test)]
pub fn parse_output(provider: &str, code: i32, stdout: &str, stderr: &str) -> (bool, String, Option<String>, String, Option<u64>, Option<f64>) {
    let p = parse_output_full(provider, code, stdout, stderr);
    (p.ok, p.summary, p.error, p.resolved_model, p.num_turns, p.cost_usd)
}

fn parse_last_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() { return None; }
    let parse_obj = |s: &str| serde_json::from_str::<Value>(s).ok().filter(Value::is_object);
    if let Some(doc) = parse_obj(trimmed) { return Some(doc); }
    trimmed.lines().rev().map(str::trim)
        .filter(|l| l.starts_with('{') && l.ends_with('}'))
        .find_map(parse_obj)
}
