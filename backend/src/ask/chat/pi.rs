//! Pi owns the model loop. This host never accepts a tool outside the current turn's grant.
use super::{
    FAST_HISTORY_RECORDS, HISTORY_MAX_CHARS, HISTORY_MSG_MAX_CHARS, MAX_TOOL_TURNS, history::history_window_indexed, receipts, rewind,
    tools::{chat_tools, execute_chat_tool, record_chat_usage, tool_def},
    turn::{
        TurnCtx, TurnError, TurnState, close_steers, deliver_steer, engine_owner_text, fast_document_blocks,
        fast_image_parts, fast_system_text, take_waiting_steers, upsert_tool_event,
        window_documents,
    },
};
use crate::{
    base::{
        events::redact, i18n::Locale, prompts::{self, steer_engine_text}, usage::TokenUsage,
        util::{self, first_str, s},
    },
    data::{chat_runs::SteerMode, chat_turns},
    engines::brain::fast,
    work::{dispatch::tools as dispatch_tools, scheduled},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap, io::{BufRead, BufReader, Write}, path::Path, process::{Child, Command, Stdio}, sync::mpsc,
    time::{Duration, Instant},
};

fn dispatch(
    root: &Path,
    ctx: &TurnCtx,
    spawn: Option<&chat_turns::TurnGuard>,
    st: &mut TurnState,
    emit: &mut dyn FnMut(&str, Value),
    tc: fast::ToolCall,
) -> Value {
    ctx.note_steer_tool(&tc.name);
    upsert_tool_event(
        &mut st.tools_used,
        &mut st.trace,
        emit,
        tc.id.clone(),
        tc.name.clone(),
        None,
        tc.arguments.clone(),
        None,
        None,
    );
    let out = if tc.name == dispatch_tools::DISPATCH {
        // In process, same path as the MCP tool; the frames go into this run's log.
        let items = tc.arguments["items"].as_array().cloned().unwrap_or_default();
        let nonce = spawn.map_or("", |g| g.nonce.as_str());
        dispatch_tools::answer(crate::work::dispatch::dispatch(root, nonce, &items).map(|done| {
            done.into_iter()
                .map(|o| {
                    if let Some(f) = o.frame {
                        emit("spawn", f);
                    }
                    o.result
                })
                .collect()
        }))
    } else if tc.name == dispatch_tools::CREW {
        crate::work::dispatch::change_crew(root, spawn.map_or("", |g| g.nonce.as_str()), &tc.arguments)
    } else if tc.name == scheduled::SCHEDULE {
        scheduled::run_tool(root, spawn.map_or("", |g| g.nonce.as_str()), &tc.arguments)
    } else {
        execute_chat_tool(root, &ctx.domain, &ctx.session_id, &tc.name, &tc.arguments)
    };
    let ok = out["ok"] == true;
    let summary = if ok {
        "已返回"
    } else {
        first_str(&out, &["error", "reason"]).unwrap_or("失败")
    }
    .into();
    upsert_tool_event(
        &mut st.tools_used,
        &mut st.trace,
        emit,
        tc.id.clone(),
        tc.name.clone(),
        Some((ok, summary)),
        tc.arguments.clone(),
        None,
        None,
    );
    json!({"ok":ok,"text":serde_json::to_string(&out).unwrap_or_else(|_| "{}".into())})
}

/// Sentence-level hold gate for streamed text: sentences are released at their boundary, except one saying that work
/// was sent off, which (with everything after it) waits for the turn's end, when it can be checked.
#[derive(Default)]
struct ClaimGate {
    open: String,
    held: Vec<(String, bool)>,
    /// Released whitespace not yet emitted: the stored reply is trimmed, so a trailing run only goes out once text
    /// follows it.
    ws: String,
}
impl ClaimGate {
    const BOUNDARY: [char; 6] = ['。', '！', '？', '\n', ';', '；'];
    fn push(&mut self, chunk: &str) -> String {
        self.open.push_str(chunk);
        let mut out = String::new();
        while let Some((i, c)) = self
            .open
            .char_indices()
            .find(|(_, c)| Self::BOUNDARY.contains(c))
        {
            let rest = self.open.split_off(i + c.len_utf8());
            let sentence = std::mem::replace(&mut self.open, rest);
            let claim = receipts::claims_dispatch(&sentence);
            if claim || !self.held.is_empty() {
                self.held.push((sentence, claim));
            } else {
                out.push_str(&sentence);
            }
        }
        out
    }
    fn claimed(&self) -> bool {
        self.held.iter().any(|(_, c)| *c) || receipts::claims_dispatch(&self.open)
    }
    /// Everything still held, minus unverified claims.
    fn finish(&mut self, keep_claims: bool) -> String {
        let tail = std::mem::take(&mut self.open);
        let claim = receipts::claims_dispatch(&tail);
        self.held.push((tail, claim));
        self.held
            .drain(..)
            .filter(|(_, c)| keep_claims || !c)
            .map(|(t, _)| t)
            .collect()
    }
}

/// `st.final_text` is the reply exactly as streamed: every released piece is appended there and emitted as a delta.
fn release(
    st: &mut TurnState,
    emit: &mut dyn FnMut(&str, Value),
    gate: &mut ClaimGate,
    text: &str,
) {
    let text = std::mem::take(&mut gate.ws) + &util::redact_secret_patterns(text);
    let text = if st.final_text.is_empty() {
        text.trim_start()
    } else {
        text.as_str()
    };
    let body = text.trim_end();
    gate.ws = text[body.len()..].to_owned();
    if !body.is_empty() {
        st.final_text.push_str(body);
        emit("delta", json!({"text": body}));
    }
}

/// The turn really sent work off, so its reply may say so. A report turn talks about what earlier turns sent.
fn verified(ctx: &TurnCtx, spawn: Option<&chat_turns::TurnGuard>) -> bool {
    ctx.followup.is_some() || spawn.is_some_and(|g| !chat_turns::frames(&g.nonce).is_empty())
}

/// A run that stops early keeps what was streamed: with text, the error is stored with it, like a failed CLI run.
fn fail(
    st: &mut TurnState,
    emit: &mut dyn FnMut(&str, Value),
    gate: &mut ClaimGate,
    keep_claims: bool,
    msg: String,
) -> std::result::Result<(), TurnError> {
    let out = gate.finish(keep_claims);
    release(st, emit, gate, &out);
    if st.final_text.trim().is_empty() {
        Err(TurnError::msg(msg))
    } else {
        st.error = Some(msg);
        Ok(())
    }
}

/// A localized note after the streamed reply.
fn release_note(
    st: &mut TurnState,
    emit: &mut dyn FnMut(&str, Value),
    gate: &mut ClaimGate,
    note: &str,
) {
    gate.ws.clear();
    let sep = if st.final_text.trim().is_empty() {
        ""
    } else {
        "\n\n"
    };
    release(st, emit, gate, &format!("{sep}{note}"));
}

/// The Pi failure text with the provider's own message (secrets and the key removed).
fn failure_text(loc: Locale, raw: &str, key: &str) -> String {
    let base = prompts::text(loc, "chat.pi.error");
    let raw = if key.len() >= 8 {
        raw.replace(key, "<redacted>")
    } else {
        raw.to_owned()
    };
    let detail = redact(&util::redact_secrets(&raw), 220);
    let detail = detail.trim();
    if detail.is_empty() {
        return base.into();
    }
    // pi-ai reports HTTP failures as "400: <body>".
    match detail
        .split_once(": ")
        .filter(|(code, _)| code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit()))
    {
        Some((code, body)) => format!("{base} HTTP {code}: {body}"),
        None => format!("{base} {detail}"),
    }
}

/// pi-ai API family and base URL (the SDKs append their own endpoint paths).
fn pi_endpoint(provider: &str, base: &str) -> (&'static str, String) {
    let base = base.trim_end_matches('/');
    match provider {
        "anthropic" => (
            "anthropic-messages",
            base.strip_suffix("/v1/messages")
                .or_else(|| base.strip_suffix("/v1"))
                .unwrap_or(base)
                .into(),
        ),
        "gemini" => {
            let last = base.rsplit('/').next().unwrap_or("");
            let versioned = last.strip_prefix('v').is_some_and(|v| {
                let rest = v.trim_start_matches(|c: char| c.is_ascii_digit());
                rest.len() < v.len()
                    && ["", "beta", "alpha"].iter().any(|tag| {
                        rest.strip_prefix(tag)
                            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
                            && (!tag.is_empty() || rest.is_empty())
                    })
            });
            (
                "google-generative-ai",
                if versioned {
                    base.into()
                } else {
                    format!("{base}/v1beta")
                },
            )
        }
        _ => (
            "openai-completions",
            base.strip_suffix("/chat/completions")
                .unwrap_or(base)
                .into(),
        ),
    }
}

pub(super) fn run(
    root: &Path,
    ctx: &TurnCtx,
    spawn: Option<&chat_turns::TurnGuard>,
    st: &mut TurnState,
    emit: &mut dyn FnMut(&str, Value),
) -> std::result::Result<(), TurnError> {
    let stop = || ctx.run_cancel.is_cancelled();
    let system = fast_system_text(ctx.loc, &ctx.system);
    st.engine_used = "fast_brain".into();
    st.model_used = fast::effective_model(&ctx.cfg.fast_brain);
    st.announced = true;
    emit(
        "meta",
        json!({"session_id": ctx.session_id, "domain": ctx.domain, "engine": "fast_brain", "model": st.model_used, "engine_pref": ctx.pref, "engine_notice": ctx.engine_notice, "persona": ctx.persona_json}),
    );

    let mut tools = chat_tools(ctx.loc);
    if spawn.is_some() {
        let report = ctx.crew.as_ref().is_some_and(|c| c.auto);
        tools.extend(dispatch_tools::turn_tools(root, ctx.loc, &ctx.session_id).into_iter().filter(|t| !(report && t.name == dispatch_tools::CREW)).map(tool_def));
        if !report { tools.push(tool_def(scheduled::tool(ctx.loc))); }
    }
    let (records, chars, per_message) = if ctx.rewound {
        (rewind::HISTORY_RECORDS, rewind::HISTORY_CHARS, rewind::HISTORY_MSG_CHARS)
    } else {
        (FAST_HISTORY_RECORDS, HISTORY_MAX_CHARS, HISTORY_MSG_MAX_CHARS)
    };
    let window = history_window_indexed(ctx.loc, &ctx.convo_messages, records, chars, per_message);
    let earlier_docs = window_documents(root, ctx, &window);
    // Plain text, like the other engines: what was sent off rides in `history_content`'s receipts line.
    let handover = ctx.handover.iter().map(|h| json!({"role": "user", "text": h.block}));
    let history: Vec<_> = handover
        .chain(window.into_iter().map(|(_, role, text)| json!({"role": role, "text": text})))
        .collect();
    let images: Vec<_> = fast_image_parts(&ctx.attachments)
        .map_err(TurnError::msg)?
        .into_iter()
        .map(|p| json!({"type":"image","mimeType":p.mime,"data":p.data_base64}))
        .collect();
    let doc_blocks = fast_document_blocks(ctx.loc, &ctx.attachments, &earlier_docs);
    let cfg = &ctx.cfg.fast_brain;
    let base = fast::effective_base_url(cfg);
    let local = fast::is_local_endpoint(&base);
    let key = match fast::resolve_api_key(root, cfg) {
        Some(key) => key,
        None if local || cfg.provider == "ollama" => "local".into(),
        None => return Err(TurnError::msg(prompts::text(ctx.loc, "chat.pi.key"))),
    };
    let (api, base) = pi_endpoint(&cfg.provider, &base);
    let timeout = Duration::from_secs(cfg.timeout_seconds.clamp(10, 300));
    let mut worker = Worker::start(root, local)
        .map_err(|_| TurnError::msg(prompts::text(ctx.loc, "chat.pi.start")))?;
    {
        let mut slot = ctx.steer();
        if matches!(slot.mode, SteerMode::Preparing) {
            slot.mode = SteerMode::Fast;
        }
    }
    let mut prompt = engine_owner_text(root, ctx, &doc_blocks);
    for (id, text) in take_waiting_steers(ctx, st, emit) {
        prompt.push_str(&format!("\n{}", steer_engine_text(ctx.loc, &text)));
        deliver_steer(&mut st.steers, emit, id, text, &st.final_text);
    }
    let mut gate = ClaimGate::default();
    let generic = || prompts::text(ctx.loc, "chat.pi.error").to_string();
    if worker.send(json!({"api":api,"provider":cfg.provider,"model":st.model_used,"base":base,"key":key,"timeout":timeout.as_millis(),"system":system,"history":history,"prompt":prompt,"images":images,"tools":tools})).is_err() {
        return fail(st, emit, &mut gate, verified(ctx, spawn), generic());
    }
    let mut turn = 0;
    let mut corrected = false;
    // Idle timeout: any frame or tool reply means the run is alive.
    let idle = timeout + Duration::from_secs(5);
    let mut deadline = Instant::now() + idle;
    let mut receipts = HashMap::<String, Value>::new();
    let mut ids = HashMap::<String, String>::new();
    let mut calls = 0;
    let mut turn_text = String::new();
    let mut streamed = false;
    loop {
        if stop() {
            let out = gate.finish(verified(ctx, spawn));
            release(st, emit, &mut gate, &out);
            st.cancelled = true;
            return Ok(());
        }
        if Instant::now() > deadline {
            return fail(st, emit, &mut gate, verified(ctx, spawn), generic());
        }
        let frame = match worker.rx.recv_timeout(Duration::from_millis(80)) {
            Ok(frame) => frame,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return fail(st, emit, &mut gate, verified(ctx, spawn), generic()),
        };
        deadline = Instant::now() + idle;
        if stop() {
            let out = gate.finish(verified(ctx, spawn));
            release(st, emit, &mut gate, &out);
            st.cancelled = true;
            return Ok(());
        }
        match frame["type"].as_str() {
            Some("thinking") => st.trace.push_thinking(&s(&frame["text"]), emit),
            Some("text") => {
                st.trace.flush_open_thought(emit, true);
                let text = s(&frame["text"]);
                streamed = true;
                turn_text.push_str(&text);
                let out = gate.push(&text);
                release(st, emit, &mut gate, &out);
            }
            Some("tool") => {
                let tc = fast::ToolCall {
                    id: s(&frame["id"]),
                    name: s(&frame["name"]),
                    arguments: frame["args"].clone(),
                };
                calls += 1;
                let signature = json!([tc.name, tc.arguments]).to_string();
                // The same call again gets the first answer: the work must not be sent twice, nor a task made twice.
                let receipt = matches!(tc.name.as_str(), dispatch_tools::DISPATCH | dispatch_tools::CREW)
                    || (tc.name == scheduled::SCHEDULE && tc.arguments["action"] == "create");
                let reply = if turn >= MAX_TOOL_TURNS {
                    json!({"ok":false,"text":"Tool denied: the tool budget for this turn is used up. Answer from the results above."})
                } else if calls > 32
                    || !tools.iter().any(|t| t.name == tc.name)
                    || !tc.arguments.is_object()
                    || ids.get(&tc.id).is_some_and(|old| old != &signature)
                {
                    json!({"ok":false,"text":"Tool denied: invalid call or duplicate ID"})
                } else if let Some(prev) = receipt.then(|| receipts.get(&signature)).flatten() {
                    prev.clone()
                } else {
                    ids.insert(tc.id.clone(), signature.clone());
                    let result = dispatch(root, ctx, spawn, st, emit, tc);
                    if receipt {
                        receipts.insert(signature, result.clone());
                    }
                    result
                };
                if worker.send(reply).is_err() {
                    return fail(st, emit, &mut gate, verified(ctx, spawn), generic());
                }
                deadline = Instant::now() + idle;
            }
            Some("turn") => {
                st.trace.flush_open_thought(emit, true);
                let ok = !matches!(frame["stop"].as_str(), Some("error" | "aborted"));
                let n = |k: &str| frame["usage"][k].as_u64().unwrap_or(0);
                let usage = TokenUsage {
                    input_tokens: n("input"),
                    output_tokens: n("output"),
                    cache_read_tokens: n("cacheRead"),
                    cache_write_tokens: n("cacheWrite"),
                    calls: 1,
                    metered: n("input") + n("output") + n("cacheRead") + n("cacheWrite") > 0,
                    ..Default::default()
                };
                st.usage_total.add(&usage);
                record_chat_usage(
                    root,
                    &ctx.domain,
                    &ctx.session_id,
                    "fast_brain",
                    &cfg.provider,
                    &st.model_used,
                    ok,
                    None,
                    &usage,
                );
                if !ok {
                    let raw = frame["error"]
                        .as_str()
                        .or(frame["status"].as_str())
                        .unwrap_or("");
                    return fail(st, emit, &mut gate, verified(ctx, spawn), failure_text(ctx.loc, raw, &key));
                }
                if !streamed {
                    let text = s(&frame["text"]);
                    turn_text.push_str(&text);
                    let out = gate.push(&text);
                    release(st, emit, &mut gate, &out);
                }
                let more = frame["tools"].as_u64().unwrap_or(0) > 0 && turn < MAX_TOOL_TURNS;
                let unverified = !more
                    && !verified(ctx, spawn)
                    && gate.claimed();
                let out = gate.finish(!unverified);
                release(st, emit, &mut gate, &out);
                let final_turn_text = std::mem::take(&mut turn_text);
                streamed = false;
                let mut messages = vec![];
                if unverified && !corrected && turn + 1 < MAX_TOOL_TURNS {
                    corrected = true;
                    // A user message, like the budget note below: pi-ai folds system ones into the head of the prompt.
                    messages.push(json!({"role":"user","content":prompts::text(ctx.loc,"chat.pi.correct"),"timestamp":chrono::Utc::now().timestamp_millis()}));
                } else if !more {
                    let _ = worker.send(json!({"end":true}));
                    if unverified {
                        release_note(
                            st,
                            emit,
                            &mut gate,
                            prompts::text(ctx.loc, "chat.pi.missing"),
                        );
                    } else if turn >= MAX_TOOL_TURNS && final_turn_text.trim().is_empty() {
                        release_note(
                            st,
                            emit,
                            &mut gate,
                            prompts::text(ctx.loc, "chat.pi.no_text"),
                        );
                    }
                    st.handled = true;
                    close_steers(ctx, st, emit, "deferred");
                    return Ok(());
                }
                for (id, text) in take_waiting_steers(ctx, st, emit) {
                    messages.push(json!({"role":"user","content":steer_engine_text(ctx.loc,&text),"timestamp":chrono::Utc::now().timestamp_millis()}));
                    deliver_steer(&mut st.steers, emit, id, text, &st.final_text);
                }
                turn += 1;
                // Tools stay declared on the last request (some models print raw tool markup without them); calls are
                // denied above and the model is told to answer. A user message, because pi-ai folds system ones into
                // the head of the prompt.
                if turn >= MAX_TOOL_TURNS {
                    messages.push(json!({"role":"user","content":prompts::text(ctx.loc,"chat.pi.budget"),"timestamp":chrono::Utc::now().timestamp_millis()}));
                }
                if worker
                    .send(json!({"end":false,"messages":messages}))
                    .is_err()
                {
                    return fail(st, emit, &mut gate, verified(ctx, spawn), generic());
                }
                deadline = Instant::now() + idle;
            }
            Some("error") => {
                let msg = failure_text(ctx.loc, frame["message"].as_str().unwrap_or(""), &key);
                return fail(st, emit, &mut gate, verified(ctx, spawn), msg);
            }
            _ => return fail(st, emit, &mut gate, verified(ctx, spawn), generic()),
        }
    }
}

struct Worker {
    child: Child,
    rx: mpsc::Receiver<Value>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Worker {
    fn start(root: &Path, local: bool) -> std::io::Result<Self> {
        let dir = crate::base::runtime::code_dir();
        let packaged = dir.join("bin/zeno-pi-worker.mjs");
        let script = if packaged.is_file() {
            packaged
        } else {
            dir.join("pi-worker/dist/zeno-pi-worker.mjs")
        };
        if !script.is_file() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        let mut cmd =
            Command::new(std::env::var_os("ZENO_PI_NODE").unwrap_or_else(|| "node".into()));
        cmd.env_clear();
        for (k, v) in crate::base::runtime::environment(root) {
            match k.to_ascii_uppercase().as_str() {
                "PATH"
                | "SYSTEMROOT"
                | "WINDIR"
                | "TEMP"
                | "TMP"
                | "HOME"
                | "USERPROFILE"
                | "VOLTA_HOME"
                | "NODE_EXTRA_CA_CERTS" => {
                    cmd.env(k, v);
                }
                "HTTP_PROXY" | "HTTPS_PROXY" | "NO_PROXY" if !local => {
                    cmd.env(k, v);
                }
                _ => {}
            }
        }
        // Newer Node honours NODE_USE_ENV_PROXY; the worker also installs an explicit proxy dispatcher for the fetch
        // the provider SDKs use, which 22.19 needs.
        cmd.env("ELECTRON_RUN_AS_NODE", "1")
            .env("NODE_USE_ENV_PROXY", "1");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(16);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                // Stray non-protocol output is skipped, never fatal.
                let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if tx.send(frame).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, rx })
    }
    fn send(&mut self, msg: Value) -> std::io::Result<()> {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{msg}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_gate_holds_dispatch_claims_until_the_turn_ends() {
        let mut gate = ClaimGate::default();
        assert_eq!(gate.push("先看待办。两件都已派"), "先看待办。");
        assert_eq!(gate.push("出了。请稍等\n后面"), "");
        assert!(gate.claimed());
        // Only the claim is dropped; what followed it is released in order.
        assert_eq!(gate.finish(false), "请稍等\n后面");
        assert_eq!(gate.push("没有问题；"), "没有问题；");
        gate.push("子话题已启动。尾");
        assert_eq!(gate.finish(true), "子话题已启动。尾");
        assert!(!gate.claimed());
    }

    #[test]
    fn pi_endpoint_maps_providers_and_normalizes_base_urls() {
        let cases = [
            (
                "openai_compatible",
                "https://api.deepseek.com/v1/chat/completions",
                "openai-completions",
                "https://api.deepseek.com/v1",
            ),
            (
                "openai_compatible",
                "https://api.deepseek.com/v1/",
                "openai-completions",
                "https://api.deepseek.com/v1",
            ),
            (
                "ollama",
                "http://127.0.0.1:11434/v1",
                "openai-completions",
                "http://127.0.0.1:11434/v1",
            ),
            (
                "gemini",
                "https://generativelanguage.googleapis.com",
                "google-generative-ai",
                "https://generativelanguage.googleapis.com/v1beta",
            ),
            (
                "gemini",
                "https://proxy.example/v1",
                "google-generative-ai",
                "https://proxy.example/v1",
            ),
            (
                "gemini",
                "https://proxy.example/v1beta",
                "google-generative-ai",
                "https://proxy.example/v1beta",
            ),
            (
                "gemini",
                "https://proxy.example/v1alpha2",
                "google-generative-ai",
                "https://proxy.example/v1alpha2",
            ),
            (
                "gemini",
                "https://proxy.example/vbeta",
                "google-generative-ai",
                "https://proxy.example/vbeta/v1beta",
            ),
            (
                "anthropic",
                "https://api.anthropic.com",
                "anthropic-messages",
                "https://api.anthropic.com",
            ),
            (
                "anthropic",
                "https://api.anthropic.com/v1",
                "anthropic-messages",
                "https://api.anthropic.com",
            ),
            (
                "anthropic",
                "https://api.anthropic.com/v1/messages",
                "anthropic-messages",
                "https://api.anthropic.com",
            ),
        ];
        for (provider, base, api, want) in cases {
            assert_eq!(
                pi_endpoint(provider, base),
                (api, want.to_string()),
                "{provider} {base}"
            );
        }
    }

    #[test]
    fn failure_text_keeps_the_provider_message_without_secrets() {
        let key = "pi-secret-ABCDEFGH1234";
        let msg = failure_text(
            Locale::En,
            &format!("400: {{\"message\":\"Model Not Exist\",\"key\":\"{key}\"}}"),
            key,
        );
        assert!(
            msg.starts_with(
                "Pi request interrupted. Check the model service and network. HTTP 400: "
            ) && msg.contains("Model Not Exist")
                && !msg.contains(key),
            "{msg}"
        );
        assert_eq!(
            failure_text(Locale::En, "", key),
            prompts::text(Locale::En, "chat.pi.error")
        );
        assert!(
            failure_text(Locale::En, "connect ECONNREFUSED", "local")
                .ends_with(" connect ECONNREFUSED")
        );
    }
}
