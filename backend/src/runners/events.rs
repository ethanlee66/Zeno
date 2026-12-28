//! Real-time structured event stream for managed CLI task sessions (`agy`, `codex`, `opencode`).
//! Stores secret-redacted `SessionEvent` records (`session_store::runner`) as child stdout lines arrive, enabling live
//! progress summaries and a structured session detail inspector.
use super::{
    SessionMessage, SessionSnapshot, SessionState,
    managed_cli::{self, ManagedSessionMeta},
    trim_opt,
};
use crate::{
    brain::providers,
    session_store::runner as store,
    tool_args,
    util::{self, Result, first_str, first_text, iso_now, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const SESSION_ARGS: tool_args::Limits = tool_args::Limits { max_args: 12, text_chars: 600, nested_chars: 600, keep_line_breaks: true };
const MAX_SUMMARY_CHARS: usize = 1600;
const MAX_TEXT_CHARS: usize = 4000;
const TEXT_FLUSH_INTERVAL: Duration = Duration::from_millis(350);
const TEXT_FLUSH_BYTES: usize = 240;
/// Newest events a progress summary looks at.
const PROGRESS_EVENTS: usize = 1000;
const TAIL_PAGE: usize = 1000;
const TAIL_MESSAGES: usize = 200;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SessionEvent {
    pub seq: u64,
    pub turn: u32,
    pub ts: String,
    /// `turn_start` | `tool_start` | `tool_done` | `text` | `thinking` | `error` | `retry` | `turn_end` | `rewind`
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// `rewind`: the turns from this one on were removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_turn: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionProgress {
    pub step_count: usize,
    pub active_steps: usize,
    pub completed_steps: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_seconds: Option<u64>,
}

impl SessionEvent {
    /// Fills in how the turn ended (the `turn_end` event of [`SessionEventRecorder::close_turn`]).
    pub(super) fn with_outcome(mut self, ok: bool, error: Option<&str>) -> Self {
        self.ok = Some(ok);
        self.text = error.map(|e| redact_multiline(e, MAX_SUMMARY_CHARS)).filter(|e| !e.is_empty());
        self
    }
}

fn redact_multiline(raw: &str, max_chars: usize) -> String {
    let redacted = providers::redact_secrets(&util::redact_secret_patterns(raw));
    let trimmed = redacted.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        util::clip(trimmed, max_chars.saturating_sub(1))
    }
}

fn sanitize_args(args: &Value) -> Value { tool_args::sanitize(args, &SESSION_ARGS) }

fn non_empty_args(val: Value) -> Option<Value> {
    val.as_object().is_some_and(|m| !m.is_empty()).then_some(val)
}

pub type EventListener = Arc<dyn Fn(&SessionEvent) + Send + Sync>;

struct RecorderInner {
    root: PathBuf,
    session_id: String,
    runner_id: String,
    turn: u32,
    /// An event could not be stored; reported once per recorder.
    store_failed: bool,
    stdout_log: Option<File>,
    listener: Option<EventListener>,
    /// One more than the last `seq` seen: names steps without an id and numbers events that could not be stored. The
    /// real number comes from the store.
    next_seq: u64,
    turn_started: Instant,
    step_starts: HashMap<String, Instant>,
    started_with_args: HashMap<String, bool>,
    finished_steps: HashSet<String>,
    tool_events: usize,
    text_events: usize,
    text_buf: String,
    text_step_id: Option<String>,
    text_flushed_at: Instant,
    think_buf: String,
    think_step_id: Option<String>,
    think_flushed_at: Instant,
}

impl RecorderInner {
    /// Stores the event, then hands it to the listener. Runs under the recorder's lock, which keeps the order. A session
    /// without a row (not created yet, or deleted while its turn still runs) stores nothing; the listener still gets the event.
    fn emit(&mut self, mut ev: SessionEvent) {
        ev.turn = self.turn;
        if ev.ts.is_empty() {
            ev.ts = iso_now();
        }
        if ev.kind == "text" {
            self.text_events += 1;
        }
        if let Err(e) = store::append_event(&self.root, &self.session_id, &mut ev) {
            ev.seq = self.next_seq;
            if !self.store_failed {
                self.store_failed = true;
                crate::events::log_warn(&self.root, &format!("events of {} are not stored: {}", self.session_id, crate::events::redact(&e, 240)));
            }
        }
        self.next_seq = ev.seq + 1;
        if let Some(cb) = &self.listener {
            cb(&ev);
        }
    }

    fn close_turn(&mut self) -> SessionEvent {
        self.flush_thinking();
        self.flush_text();
        self.stdout_log = None;
        SessionEvent {
            turn: self.turn,
            ts: iso_now(),
            kind: "turn_end".into(),
            duration_ms: Some(self.turn_started.elapsed().as_millis() as u64),
            ..Default::default()
        }
    }

    fn flush_text(&mut self) {
        if self.text_buf.trim().is_empty() {
            self.text_buf.clear();
            return;
        }
        let chunk = std::mem::take(&mut self.text_buf);
        let cleaned = redact_multiline(&chunk, MAX_TEXT_CHARS);
        if !cleaned.is_empty() {
            let step_id = self.text_step_id.clone();
            self.emit(SessionEvent {
                kind: "text".into(),
                step_id,
                text: Some(cleaned),
                ..Default::default()
            });
        }
        self.text_flushed_at = Instant::now();
    }

    fn flush_thinking(&mut self) {
        if self.think_buf.trim().is_empty() {
            self.think_buf.clear();
            return;
        }
        let chunk = std::mem::take(&mut self.think_buf);
        let cleaned = redact_multiline(&chunk, MAX_TEXT_CHARS);
        if !cleaned.is_empty() {
            let step_id = self.think_step_id.clone();
            self.emit(SessionEvent {
                kind: "thinking".into(),
                step_id,
                text: Some(cleaned),
                ..Default::default()
            });
        }
        self.think_flushed_at = Instant::now();
    }

    fn push_text_delta(&mut self, step_id: Option<String>, delta: &str) {
        if delta.is_empty() {
            return;
        }
        if self.text_step_id != step_id && !self.text_buf.is_empty() {
            self.flush_text();
        }
        self.text_step_id = step_id;
        self.text_buf.push_str(delta);
        if self.text_buf.len() >= TEXT_FLUSH_BYTES || self.text_flushed_at.elapsed() >= TEXT_FLUSH_INTERVAL {
            if let Some(pos) = self.text_buf.rfind('\n') {
                let tail = self.text_buf.split_off(pos + 1);
                self.flush_text();
                self.text_buf = tail;
            } else if self.text_buf.len() >= MAX_TEXT_CHARS / 2 {
                self.flush_text();
            }
        }
    }

    fn push_thinking_delta(&mut self, step_id: Option<String>, delta: &str) {
        if delta.is_empty() {
            return;
        }
        if self.think_step_id != step_id && !self.think_buf.is_empty() {
            self.flush_thinking();
        }
        self.think_step_id = step_id;
        self.think_buf.push_str(delta);
        if self.think_buf.len() >= TEXT_FLUSH_BYTES || self.think_flushed_at.elapsed() >= TEXT_FLUSH_INTERVAL {
            if let Some(pos) = self.think_buf.rfind('\n') {
                let tail = self.think_buf.split_off(pos + 1);
                self.flush_thinking();
                self.think_buf = tail;
            } else if self.think_buf.len() >= MAX_TEXT_CHARS / 2 {
                self.flush_thinking();
            }
        }
    }

    fn record_tool_start(&mut self, step_id: String, name: String, arguments: Value) {
        self.flush_thinking();
        self.flush_text();
        let has_args = arguments.as_object().is_some_and(|m| !m.is_empty());
        let prev = self.started_with_args.get(&step_id).copied();
        if prev == Some(true) || (prev == Some(false) && !has_args) {
            return;
        }
        self.step_starts.entry(step_id.clone()).or_insert_with(Instant::now);
        self.started_with_args.insert(step_id.clone(), has_args);
        self.tool_events += 1;
        self.emit(SessionEvent {
            kind: "tool_start".into(),
            step_id: Some(step_id),
            name: Some(name),
            arguments: non_empty_args(arguments),
            ..Default::default()
        });
    }

    fn record_tool_done(&mut self, step_id: String, name: String, ok: bool, summary: String, arguments: Value) {
        if !self.finished_steps.insert(step_id.clone()) {
            return;
        }
        self.flush_thinking();
        self.flush_text();
        let duration_ms = self.step_starts.remove(&step_id).map(|t| t.elapsed().as_millis() as u64);
        let cleaned_summary = redact_multiline(&summary, MAX_SUMMARY_CHARS);
        self.tool_events += 1;
        self.emit(SessionEvent {
            kind: "tool_done".into(),
            step_id: Some(step_id),
            name: (!name.is_empty()).then_some(name),
            arguments: non_empty_args(arguments),
            summary: (!cleaned_summary.is_empty()).then_some(cleaned_summary),
            ok: Some(ok),
            duration_ms,
            ..Default::default()
        });
    }

    fn decode_line(&mut self, line: &str) {
        if let Some(f) = self.stdout_log.as_mut() {
            let _ = writeln!(f, "{line}");
        }
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            return;
        }
        let Ok(doc) = serde_json::from_str::<Value>(trimmed) else { return };
        match self.runner_id.as_str() {
            "agy" => self.decode_agy(&doc),
            "claude" => self.decode_claude(&doc),
            "codex" => self.decode_codex(&doc),
            "opencode" => self.decode_opencode(&doc),
            _ => {}
        }
    }

    fn decode_claude(&mut self, doc: &Value) {
        if !doc["parent_tool_use_id"].is_null() {
            return;
        }
        match doc["type"].as_str() {
            Some("stream_event") => {
                let ev = &doc["event"];
                match ev["type"].as_str() {
                    Some("content_block_start") if ev["content_block"]["type"] == "tool_use" => {
                        let name = s(&ev["content_block"]["name"]);
                        if !name.is_empty() {
                            let raw_id = s(&ev["content_block"]["id"]);
                            let id = if raw_id.is_empty() {
                                format!("claude-step-{}", self.next_seq)
                            } else {
                                raw_id
                            };
                            self.record_tool_start(id, name, sanitize_args(&ev["content_block"]["input"]));
                        }
                    }
                    Some("content_block_delta") if ev["delta"]["type"] == "text_delta" => {
                        let chunk = s(&ev["delta"]["text"]);
                        if !chunk.is_empty() {
                            self.push_text_delta(Some(format!("claude-turn-{}", self.turn)), &chunk);
                        }
                    }
                    Some("content_block_delta") if ev["delta"]["type"] == "thinking_delta" => {
                        let chunk = s(&ev["delta"]["thinking"]);
                        if !chunk.is_empty() {
                            self.push_thinking_delta(Some(format!("claude-think-{}", self.turn)), &chunk);
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                for block in doc["message"]["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("tool_use") => {
                            let id = s(&block["id"]);
                            let name = s(&block["name"]);
                            if !id.is_empty() && !name.is_empty() {
                                self.record_tool_start(id, name, sanitize_args(&block["input"]));
                            }
                        }
                        Some("thinking") => {
                            if let Some(t) = block["thinking"].as_str().filter(|t| !t.trim().is_empty()) {
                                self.push_thinking_delta(Some(format!("claude-think-{}", self.turn)), t);
                                self.flush_thinking();
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some("user") if doc["isReplay"] != true => {
                for block in doc["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_result" {
                        let id = s(&block["tool_use_id"]);
                        if !id.is_empty() {
                            let ok = block["is_error"] != true;
                            let summary = block["content"]
                                .as_str()
                                .map(str::to_string)
                                .or_else(|| {
                                    block["content"].as_array().map(|arr| {
                                        arr.iter()
                                            .filter_map(|b| b["text"].as_str())
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    })
                                })
                                .unwrap_or_default();
                            self.record_tool_done(id, String::new(), ok, summary, json!({}));
                        }
                    }
                }
            }
            Some("result") => {
                self.flush_thinking();
                self.flush_text();
            }
            _ => {}
        }
    }

    fn decode_agy(&mut self, doc: &Value) {
        match doc["event"].as_str() {
            Some("step_update") => {
                let su = &doc["step_update"];
                let step_type = s(&su["step_type"]);
                let state = s(&su["state"]);
                let step_index = su["step_index"].as_u64();
                let step_id = step_index.map(|i| format!("agy-step-{i}"));
                if step_type == "agent_response" {
                    let delta = s(&su["text_delta"]);
                    self.push_text_delta(step_id, &delta);
                    if state == "DONE" {
                        self.flush_text();
                    }
                } else if matches!(step_type.as_str(), "thinking" | "thought" | "reasoning") {
                    let delta = first_text(su, &["text_delta", "thought_delta", "text", "content"]).unwrap_or("");
                    self.push_thinking_delta(step_id, delta);
                    if state == "DONE" {
                        self.flush_thinking();
                    }
                } else if step_type == "tool" || su["subagent_info"].is_object() {
                    let id = step_id.unwrap_or_else(|| format!("agy-step-{}", self.next_seq));
                    let raw_name = [s(&su["tool_name"]), s(&su["tool_info"]["name"])]
                        .into_iter()
                        .find(|n| !n.is_empty())
                        .unwrap_or_else(|| {
                            if su["subagent_info"].is_object() { "invoke_subagent" } else { "tool" }.into()
                        });
                    let params = &su["tool_info"]["parameters"];
                    let (name, arguments) = if raw_name == "call_mcp_tool" {
                        let inner_tool = first_str(params, &["ToolName", "tool_name", "name"]).unwrap_or("");
                        let inner_srv = first_str(params, &["ServerName", "server_name", "server"]).unwrap_or("");
                        let inner_args = params.get("Arguments").or_else(|| params.get("arguments")).unwrap_or(params);
                        let resolved = if !inner_tool.is_empty() && (inner_srv.is_empty() || crate::legacy::MCP_SERVER_KEYS.contains(&inner_srv)) {
                            inner_tool.to_string()
                        } else if !inner_tool.is_empty() {
                            format!("mcp__{inner_srv}__{inner_tool}")
                        } else {
                            raw_name
                        };
                        (resolved, sanitize_args(inner_args))
                    } else {
                        (raw_name, tool_args::sanitize_agy_step(su, &SESSION_ARGS))
                    };
                    if matches!(state.as_str(), "ACTIVE" | "RUNNING" | "PENDING") {
                        self.record_tool_start(id, name, arguments);
                    } else if !state.is_empty() {
                        let err_val = &su["tool_info"]["error"];
                        let has_err = !err_val.is_null();
                        let ok = state == "DONE" && !has_err;
                        let summary = if has_err {
                            err_val["message"]
                                .as_str()
                                .or_else(|| err_val.as_str())
                                .unwrap_or("执行失败")
                                .to_string()
                        } else if !ok {
                            format!("状态：{state}")
                        } else {
                            su["tool_info"]["output"]
                                .as_str()
                                .map(str::to_string)
                                .or_else(|| {
                                    (!su["tool_info"]["output"].is_null())
                                        .then(|| serde_json::to_string(&su["tool_info"]["output"]).ok())
                                        .flatten()
                                })
                                .unwrap_or_default()
                        };
                        self.record_tool_done(id, name, ok, summary, arguments);
                    }
                }
            }
            Some("delta" | "assistant") => {
                if let Some(chunk) = first_text(doc, &["text", "delta", "content"]) {
                    self.push_text_delta(Some(format!("agy-turn-{}", self.turn)), chunk);
                }
            }
            Some("error") => {
                self.flush_thinking();
                self.flush_text();
                let msg = first_str(doc, &["error", "message"])
                    .or_else(|| first_str(&doc["error"], &["message"]))
                    .unwrap_or("执行器返回错误");
                self.emit(SessionEvent {
                    kind: "error".into(),
                    text: Some(redact_multiline(msg, MAX_SUMMARY_CHARS)),
                    ..Default::default()
                });
            }
            Some("result") => {
                self.flush_thinking();
                self.flush_text();
            }
            _ => {}
        }
    }

    fn decode_codex(&mut self, doc: &Value) {
        let ty = s(&doc["type"]);
        match ty.as_str() {
            "item.started" => {
                let item = &doc["item"];
                let item_type = s(&item["type"]);
                let id = first_str(item, &["id", "call_id"])
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("codex-item-{}", self.next_seq));
                match item_type.as_str() {
                    "command_execution" => {
                        let cmd = first_str(item, &["command"]).unwrap_or("");
                        self.record_tool_start(id, "run_command".into(), sanitize_args(&json!({"command": cmd})));
                    }
                    "file_change" | "patch" => {
                        let args = sanitize_args(item);
                        self.record_tool_start(id, "edit_file".into(), args);
                    }
                    "mcp_tool_call" => {
                        let name = first_str(item, &["tool", "name"]).unwrap_or("mcp_tool").to_string();
                        self.record_tool_start(id, name, sanitize_args(&item["arguments"]));
                    }
                    "web_search" => {
                        let q = first_str(item, &["query"]).unwrap_or("");
                        self.record_tool_start(id, "search_web".into(), sanitize_args(&json!({"query": q})));
                    }
                    _ => {}
                }
            }
            "item.completed" => {
                let item = &doc["item"];
                let item_type = s(&item["type"]);
                let id = first_str(item, &["id", "call_id"])
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("codex-item-{}", self.next_seq));
                match item_type.as_str() {
                    "command_execution" => {
                        let cmd = first_str(item, &["command"]).unwrap_or("");
                        let exit_code = item["exit_code"].as_i64();
                        let status = s(&item["status"]);
                        let ok = exit_code.map_or(status != "failed", |c| c == 0);
                        let out = first_str(item, &["aggregated_output", "output", "stdout"]).unwrap_or("");
                        let summary = if out.trim().is_empty() {
                            exit_code.map_or_else(String::new, |c| format!("exit {c}"))
                        } else {
                            out.to_string()
                        };
                        self.record_tool_done(id, "run_command".into(), ok, summary, sanitize_args(&json!({"command": cmd})));
                    }
                    "file_change" | "patch" => {
                        let ok = s(&item["status"]) != "failed";
                        let changes: Vec<String> = item["changes"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|c| {
                                let p = first_str(c, &["path", "file"])?;
                                let kind = first_str(c, &["kind", "action"]).unwrap_or("");
                                Some(if kind.is_empty() { p.to_string() } else { format!("{kind} {p}") })
                            })
                            .collect();
                        let summary = if changes.is_empty() {
                            first_str(item, &["summary", "status"]).unwrap_or("已更新文件").to_string()
                        } else {
                            changes.join("\n")
                        };
                        self.record_tool_done(id, "edit_file".into(), ok, summary, sanitize_args(item));
                    }
                    "mcp_tool_call" => {
                        let name = first_str(item, &["tool", "name"]).unwrap_or("mcp_tool").to_string();
                        let ok = item["error"].is_null() && s(&item["status"]) != "failed";
                        let summary = first_str(item, &["result", "output"])
                            .or_else(|| first_str(&item["error"], &["message"]))
                            .unwrap_or("")
                            .to_string();
                        self.record_tool_done(id, name, ok, summary, sanitize_args(&item["arguments"]));
                    }
                    "web_search" => {
                        let q = first_str(item, &["query"]).unwrap_or("");
                        let summary = first_str(item, &["summary", "result"]).unwrap_or("").to_string();
                        self.record_tool_done(id, "search_web".into(), true, summary, sanitize_args(&json!({"query": q})));
                    }
                    "reasoning" => {
                        if let Some(text) = first_str(item, &["text", "summary"]).map(str::trim).filter(|t| !t.is_empty()) {
                            self.emit(SessionEvent {
                                kind: "thinking".into(),
                                step_id: Some(id),
                                text: Some(redact_multiline(text, MAX_TEXT_CHARS)),
                                ..Default::default()
                            });
                        }
                    }
                    "" | "agent_message" | "message" => {
                        if let Some(text) = first_str(item, &["text", "content"]).map(str::trim).filter(|t| !t.is_empty()) {
                            self.emit(SessionEvent {
                                kind: "text".into(),
                                step_id: Some(id),
                                text: Some(redact_multiline(text, MAX_TEXT_CHARS)),
                                ..Default::default()
                            });
                        }
                    }
                    _ => {}
                }
            }
            "turn.failed" | "error" => {
                let msg = first_str(doc, &["message", "error"])
                    .or_else(|| first_str(&doc["error"], &["message"]))
                    .unwrap_or("执行失败");
                self.emit(SessionEvent {
                    kind: "error".into(),
                    text: Some(redact_multiline(msg, MAX_SUMMARY_CHARS)),
                    ..Default::default()
                });
            }
            _ => {}
        }
    }

    fn decode_opencode(&mut self, doc: &Value) {
        let ty = s(&doc["type"]);
        match ty.as_str() {
            "tool_use" | "tool" => {
                let part = if doc["part"].is_object() { &doc["part"] } else { doc };
                let id = first_str(part, &["callID", "call_id", "id"])
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("oc-tool-{}", self.next_seq));
                let name = first_str(part, &["tool", "name"]).unwrap_or("tool").to_string();
                let state_obj = if part["state"].is_object() { &part["state"] } else { part };
                let status = first_str(state_obj, &["status"]).unwrap_or("completed");
                let args = sanitize_args(&state_obj["input"]);
                if matches!(status, "pending" | "running" | "in_progress") {
                    self.record_tool_start(id, name, args);
                } else {
                    let ok = status != "error" && status != "failed";
                    let summary = first_str(state_obj, &["output", "error", "title"]).unwrap_or("").to_string();
                    self.record_tool_done(id, name, ok, summary, args);
                }
            }
            "text" => {
                if let Some(t) = first_str(&doc["part"], &["text"]).or_else(|| first_str(doc, &["text"])) {
                    let clean = redact_multiline(t, MAX_TEXT_CHARS);
                    if !clean.is_empty() {
                        self.emit(SessionEvent {
                            kind: "text".into(),
                            text: Some(clean),
                            ..Default::default()
                        });
                    }
                }
            }
            "reasoning" | "thinking" => {
                if let Some(t) = first_str(&doc["part"], &["text"]).or_else(|| first_str(doc, &["text"])) {
                    let clean = redact_multiline(t, MAX_TEXT_CHARS);
                    if !clean.is_empty() {
                        self.emit(SessionEvent {
                            kind: "thinking".into(),
                            text: Some(clean),
                            ..Default::default()
                        });
                    }
                }
            }
            "error" => {
                let msg = first_str(doc, &["message", "error"])
                    .or_else(|| first_str(&doc["error"], &["message", "name"]))
                    .unwrap_or("执行失败");
                self.emit(SessionEvent {
                    kind: "error".into(),
                    text: Some(redact_multiline(msg, MAX_SUMMARY_CHARS)),
                    ..Default::default()
                });
            }
            _ => {}
        }
    }
}

pub struct SessionEventRecorder {
    inner: Mutex<RecorderInner>,
}

impl SessionEventRecorder {
    pub fn new(root: &Path, session_id: &str, turn: u32, runner_id: &str, stdout_log: &Path) -> Self {
        Self::with_listener(root, session_id, turn, runner_id, stdout_log, None)
    }

    pub fn with_listener(
        root: &Path,
        session_id: &str,
        turn: u32,
        runner_id: &str,
        stdout_log: &Path,
        listener: Option<EventListener>,
    ) -> Self {
        if let Some(parent) = stdout_log.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let log_file = OpenOptions::new().create(true).write(true).truncate(true).open(stdout_log).ok();
        let now = Instant::now();
        Self {
            inner: Mutex::new(RecorderInner {
                root: root.to_path_buf(),
                session_id: session_id.to_string(),
                runner_id: runner_id.to_string(),
                turn,
                store_failed: false,
                stdout_log: log_file,
                listener,
                next_seq: store::last_seq(root, session_id).unwrap_or(0) + 1,
                turn_started: now,
                step_starts: HashMap::new(),
                started_with_args: HashMap::new(),
                finished_steps: HashSet::new(),
                tool_events: 0,
                text_events: 0,
                text_buf: String::new(),
                text_step_id: None,
                text_flushed_at: now,
                think_buf: String::new(),
                think_step_id: None,
                think_flushed_at: now,
            }),
        }
    }

    pub fn emit_turn_start(&self, prompt: &str) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let preview = redact_multiline(prompt, 400);
        g.emit(SessionEvent {
            kind: "turn_start".into(),
            text: (!preview.is_empty()).then_some(preview),
            ..Default::default()
        });
    }

    /// A message of the owner that joined the running turn.
    pub fn emit_steer(&self, text: &str) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.flush_thinking();
        g.flush_text();
        g.emit(SessionEvent { kind: "steer".into(), text: Some(redact_multiline(text, MAX_TEXT_CHARS)), ..Default::default() });
    }

    pub fn on_stdout_line(&self, line: &str) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.decode_line(line);
    }

    pub fn emit_text_delta(&self, delta: &str) {
        if delta.is_empty() { return; }
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let step = Some(format!("{}-turn-{}", g.runner_id, g.turn));
        g.push_text_delta(step, delta);
    }

    pub fn emit_thinking_delta(&self, delta: &str) {
        if delta.is_empty() { return; }
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let step = Some(format!("{}-think-{}", g.runner_id, g.turn));
        g.push_thinking_delta(step, delta);
    }

    pub fn emit_tool_start(&self, step_id: &str, name: &str, arguments: Value) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.record_tool_start(step_id.to_string(), name.to_string(), sanitize_args(&arguments));
    }

    pub fn emit_tool_done(&self, step_id: &str, name: &str, ok: bool, summary: &str, arguments: Value) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.record_tool_done(step_id.to_string(), name.to_string(), ok, summary.to_string(), sanitize_args(&arguments));
    }

    pub fn tool_event_count(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).tool_events
    }

    pub fn text_event_count(&self) -> usize {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.text_events + usize::from(!g.text_buf.trim().is_empty())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn emit_retry(
        &self,
        attempt: u32,
        max_retries: u32,
        reason: &str,
        resumed: bool,
        delay_ms: u64,
        summary: &str,
        detail: &str,
    ) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.flush_thinking();
        g.flush_text();
        let cleaned_summary = redact_multiline(summary, MAX_SUMMARY_CHARS);
        let cleaned_detail = redact_multiline(detail, MAX_SUMMARY_CHARS);
        g.emit(SessionEvent {
            kind: "retry".into(),
            name: (!reason.is_empty()).then(|| reason.to_string()),
            arguments: Some(json!({
                "attempt": attempt,
                "max_retries": max_retries,
                "reason": reason,
                "mode": if resumed { "resume" } else { "rerun" },
                "delay_ms": delay_ms,
            })),
            summary: (!cleaned_summary.is_empty()).then_some(cleaned_summary),
            text: (!cleaned_detail.is_empty()).then_some(cleaned_detail),
            ..Default::default()
        });
    }

    /// Ends the recording and returns its last event, not stored yet: the caller stores it together with the final
    /// message and state ([`SessionEvent::with_outcome`]).
    pub(super) fn close_turn(&self) -> SessionEvent {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).close_turn()
    }

    /// [`Self::close_turn`] that stores the event itself.
    pub fn finish_turn(&self, ok: bool, error: Option<&str>) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let end = g.close_turn().with_outcome(ok, error);
        g.emit(end);
    }
}

/// The newest `limit` events after `after_seq` (0: all of them), oldest first. A store error reads as no events; ask
/// [`store::last_events`] where that would be a wrong answer.
#[cfg(test)]
pub(crate) fn read_events(root: &Path, session_id: &str, after_seq: u64, limit: usize) -> Vec<SessionEvent> {
    if !super::valid_session_id(session_id) {
        return vec![];
    }
    store::last_events(root, session_id, after_seq, limit).unwrap_or_default()
}

fn compact_arg_hint(args: Option<&Value>) -> Option<String> {
    let obj = args?.as_object()?;
    for key in ["CommandLine", "command", "Path", "path", "file_path", "TargetFile", "AbsolutePath", "DirectoryPath", "query", "Query", "pattern", "Pattern", "url", "Url", "role", "Role"] {
        if let Some(v) = obj.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            let short = if key.to_ascii_lowercase().contains("path") || key == "TargetFile" {
                let parts: Vec<&str> = v.split('/').filter(|p| !p.is_empty()).collect();
                if parts.len() > 2 && v.len() > 36 {
                    format!("…/{}", parts[parts.len() - 2..].join("/"))
                } else {
                    v.to_string()
                }
            } else {
                util::clip(v, 80)
            };
            return Some(short);
        }
    }
    None
}

/// Incremental O(Δ) progress aggregator over `SessionEvent` batches, shared by single-shot [`summarize_progress`] and
/// long-lived SSE stream tailing ([`SessionTail`]).
#[derive(Clone, Debug, Default)]
pub struct ProgressAccumulator {
    seen: HashSet<String>,
    active: Vec<(String, Option<String>, Option<String>)>,
    completed: HashSet<String>,
    last_label: Option<String>,
    last_detail: Option<String>,
}

impl ProgressAccumulator {
    pub fn ingest(&mut self, events: &[SessionEvent]) {
        for ev in events {
            match ev.kind.as_str() {
                "turn_start" | "turn_end" => {
                    self.active.clear();
                }
                "tool_start" => {
                    let raw_id = ev.step_id.clone().unwrap_or_else(|| format!("seq-{}", ev.seq));
                    let id = format!("{}:{raw_id}", ev.turn);
                    self.seen.insert(id.clone());
                    let hint = compact_arg_hint(ev.arguments.as_ref());
                    if let Some(entry) = self.active.iter_mut().find(|(k, _, _)| k == &id) {
                        if ev.name.is_some() { entry.1 = ev.name.clone(); }
                        if hint.is_some() { entry.2 = hint.clone(); }
                    } else if !self.completed.contains(&id) {
                        self.active.push((id, ev.name.clone(), hint.clone()));
                    }
                    self.last_label = ev.name.clone();
                    self.last_detail = hint;
                }
                "tool_done" => {
                    let raw_id = ev.step_id.clone().unwrap_or_else(|| format!("seq-{}", ev.seq));
                    let id = format!("{}:{raw_id}", ev.turn);
                    self.seen.insert(id.clone());
                    self.completed.insert(id.clone());
                    self.active.retain(|(k, _, _)| k != &id);
                    if ev.name.is_some() {
                        self.last_label = ev.name.clone();
                    }
                    if let Some(hint) = compact_arg_hint(ev.arguments.as_ref()).or_else(|| ev.summary.as_deref().map(|s| util::clip(s, 80))) {
                        self.last_detail = Some(hint);
                    }
                }
                "thinking" => {
                    if self.active.is_empty() {
                        self.last_label = Some("thinking".into());
                        self.last_detail = ev.text.as_deref().map(|t| util::clip(t, 80));
                    }
                }
                "text" => {
                    if self.active.is_empty() {
                        self.last_label = Some("responding".into());
                        self.last_detail = ev.text.as_deref().map(|t| util::clip(t, 80));
                    }
                }
                "retry" => {
                    self.active.clear();
                    self.last_label = Some("retrying".into());
                    self.last_detail = ev.summary.as_deref().or(ev.text.as_deref()).map(|t| util::clip(t, 80));
                }
                _ => {}
            }
        }
    }

    pub fn snapshot(&self, meta: &ManagedSessionMeta) -> SessionProgress {
        let (current_label, current_detail) = if meta.state == SessionState::Running {
            if let Some((_, name, hint)) = self.active.last() {
                (name.clone(), hint.clone())
            } else {
                (self.last_label.clone(), self.last_detail.clone())
            }
        } else {
            (None, None)
        };

        let elapsed_seconds = chrono::DateTime::parse_from_rfc3339(&meta.started_at).ok().map(|start| {
            let end = if meta.state == SessionState::Running {
                chrono::Utc::now()
            } else {
                chrono::DateTime::parse_from_rfc3339(&meta.updated_at)
                    .map(|t| t.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now())
            };
            (end - start.with_timezone(&chrono::Utc)).num_seconds().max(0) as u64
        });

        SessionProgress {
            step_count: self.seen.len(),
            active_steps: if meta.state == SessionState::Running { self.active.len() } else { 0 },
            completed_steps: self.completed.len(),
            current_label,
            current_detail,
            started_at: trim_opt(Some(&meta.started_at)).map(str::to_string),
            elapsed_seconds,
        }
    }
}

/// Computes a lightweight progress summary for `SessionSnapshot` from the session's newest events + metadata. Steps count
/// over all turns, so the current turn alone would not do.
pub fn summarize_progress(root: &Path, meta: &ManagedSessionMeta) -> Result<SessionProgress> {
    let mut acc = ProgressAccumulator::default();
    acc.ingest(&store::last_events(root, &meta.session_id, 0, PROGRESS_EVENTS)?);
    Ok(acc.snapshot(meta))
}

/// What one live stream of a session has already read (`stream_session_events` of `zeno-server`).
#[derive(Default)]
pub struct SessionTail {
    rev: Option<i64>,
    seen_seq: u64,
    message_seq: i64,
    messages: Vec<SessionMessage>,
    progress: ProgressAccumulator,
}

pub struct TailRead {
    pub snapshot: SessionSnapshot,
    /// Every event since the last read (all of them on the first), oldest first.
    pub events: Vec<SessionEvent>,
    pub turn_count: u32,
}

impl SessionTail {
    /// False when nothing was written since the last [`Self::read`]; costs one small query. An error counts as a change,
    /// so that the read reports it.
    pub fn changed(&self, root: &Path, session_id: &str) -> bool {
        !store::rev(root, session_id).is_ok_and(|rev| rev == self.rev)
    }

    /// The order matters: `rev` first, so that a write during the read is seen next time; the state before events and
    /// messages, so that an ended turn always comes with its last ones.
    pub fn read(&mut self, root: &Path, session_id: &str) -> Result<TailRead> {
        self.rev = store::rev(root, session_id)?;
        let meta = managed_cli::poll_meta_only(root, session_id)?;
        let mut events = Vec::new();
        loop {
            let page = store::events_after(root, session_id, self.seen_seq, TAIL_PAGE)?;
            let Some(last) = page.last() else { break };
            self.seen_seq = last.seq;
            self.progress.ingest(&page);
            events.extend(page);
        }
        let rewound = events.iter().any(|e| e.kind == "rewind");
        if rewound {
            // The steps of the removed turns no longer count.
            self.progress = ProgressAccumulator::default();
            let kept: Vec<_> = store::last_events(root, session_id, 0, PROGRESS_EVENTS)?.into_iter().filter(|e| e.seq <= self.seen_seq).collect();
            self.progress.ingest(&kept);
        }
        let message_seq = store::last_message_seq(root, session_id)?;
        if rewound || message_seq != self.message_seq {
            self.messages = store::messages(root, session_id, Some(TAIL_MESSAGES))?;
            self.message_seq = message_seq;
        }
        let turn_count = meta.turn_count.max(1);
        let progress = self.progress.snapshot(&meta);
        Ok(TailRead { snapshot: managed_cli::snapshot(meta, self.messages.clone(), progress), events, turn_count })
    }
}
