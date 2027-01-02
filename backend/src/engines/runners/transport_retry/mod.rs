//! Centralized transient transport error classifier and automatic turn continuation for managed CLI runners.
//!
//! Only explicitly retryable network / transport / transient upstream 5xx errors trigger automatic retry (up to
//! [`MAX_TRANSPORT_RETRIES`] times). Non-retryable errors (429 rate limits, auth/login failures, account/region
//! restrictions, quota exhaustion, 4xx invalid parameters, missing models, CLI turn timeouts, user cancellation) are
//! excluded before checking retryable patterns.
use super::{
    SessionState,
    events::SessionEventRecorder,
    managed_cli::TurnOutput,
    trim_opt,
};
use crate::{
    base::{events::{self, redact}, i18n::Locale, runtime, usage::TokenUsage, util::{Result, iso_now}},
    data::{records::runner::ManagedSessionMeta, session_store::runner as store},
};
use fancy_regex::Regex;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    thread,
    time::{Duration, Instant},
};

pub const MAX_TRANSPORT_RETRIES: u32 = 2;
const STDERR_INSPECT_BYTES: u64 = 4096;

#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub backoff: [Duration; 2],
    pub cancel_poll: Duration,
}

impl RetryPolicy {
    pub fn default_for_runtime() -> Self {
        if cfg!(test) {
            Self {
                max_retries: MAX_TRANSPORT_RETRIES,
                backoff: [Duration::from_millis(20), Duration::from_millis(40)],
                cancel_poll: Duration::from_millis(10),
            }
        } else {
            Self {
                max_retries: MAX_TRANSPORT_RETRIES,
                backoff: [Duration::from_secs(2), Duration::from_secs(4)],
                cancel_poll: Duration::from_millis(50),
            }
        }
    }

    pub fn backoff_for_retry(&self, retry_num: u32) -> Duration {
        let idx = retry_num.saturating_sub(1) as usize;
        self.backoff[idx.min(self.backoff.len() - 1)]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RetryOptions {
    /// Whether the underlying runner supports native `--resume` / `--session` continuation using `native_session_id`.
    pub supports_native_resume: bool,
    /// When retrying without a native session, also require zero emitted text events (used for live chat streaming).
    pub require_no_text_for_rerun: bool,
    pub policy: RetryPolicy,
}

impl RetryOptions {
    pub fn worker(supports_native_resume: bool) -> Self {
        Self {
            supports_native_resume,
            require_no_text_for_rerun: false,
            policy: RetryPolicy::default_for_runtime(),
        }
    }

    pub fn chat() -> Self {
        Self {
            supports_native_resume: true,
            require_no_text_for_rerun: true,
            policy: RetryPolicy::default_for_runtime(),
        }
    }
}

// ---------------------------------------------------------------------------
// Centralized transport error classifier (denylist first, allowlist second)
// ---------------------------------------------------------------------------

static NON_RETRYABLE_RULES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // User cancellation / stop
        r"(?i)(?:\b(?:user[\s_-]*(?:cancell?ed|stopped|aborted)|cancell?ed(?:\s+by\s+user)?|aborted\s+by\s+user|operation\s+(?:was\s+)?cancell?ed|request\s+cancell?ed)\b|用户(?:主动)?(?:停止|取消|中止|中断)|已取消|已停止)",
        // Rate limit / HTTP 429
        r#"(?i)(?:\b(?:http(?:/\d(?:\.\d)?)?\s*|status(?:\s*code)?\s*[:=]?\s*|code\s*[:=]?\s*|error(?:\s*code)?\s*[:=]?\s*|api\s+error:\s*)429\b|\b429\s*(?:[:,\)]|too\s+many\s+requests|rate[\s_-]*limit)|"(?:status|code)"\s*:\s*429\b|\btoo\s+many\s+requests\b|\brate[\s_-]*limit(?:ed|ing|_exceeded|_error)?\b|\brequests?\s+per\s+(?:minute|second|day)\b|\b(?:rpm|tpm)\s+limit\b|限流|请求过于频繁|频率受限|速率限制)"#,
        // Authentication / login / credentials / permission (HTTP 401, 403)
        r#"(?i)(?:\b(?:http(?:/\d(?:\.\d)?)?\s*|status(?:\s*code)?\s*[:=]?\s*|code\s*[:=]?\s*|error(?:\s*code)?\s*[:=]?\s*|api\s+error:\s*)(?:401|403)\b|\b(?:401\s+unauthorized|403\s+forbidden)\b|"(?:status|code)"\s*:\s*(?:401|403)\b|\bunauthorized\b|\bforbidden\b|\bauthentication[\s_-]*(?:failed|error|required|invalid)\b|\bauth[\s_-]*(?:failed|error|expired|invalid|required)\b|\binvalid[\s_-]*(?:api[\s_-]*key|token|credentials?|auth|bearer)\b|\bexpired[\s_-]*(?:token|session|credentials?|login|api[\s_-]*key)\b|\bnot\s+logged\s+in\b|\blogin\s+(?:required|expired|failed)\b|\bsign\s+in\s+required\b|\bplease\s+(?:log\s*in|sign\s*in|authenticate)\b|\bmissing\s+(?:api[\s_-]*key|credentials?)\b|\bpermission[\s_-]*denied\b|\baccess[\s_-]*denied\b|\bapi[\s_-]*key\b.{0,40}\b(?:invalid|missing|expired|revoked|not\s+configured|incorrect)\b|未配置.*api\s*key|登录(?:已)?(?:失效|过期)|认证(?:失败|失效)|未登录|权限(?:被)?拒绝|无交互权限被自动拒绝)"#,
        // Account / region / geo / policy restrictions
        r"(?i)(?:\baccount[\s_-]*(?:suspended|disabled|banned|locked|restricted|terminated|deactivated|blocked)\b|\b(?:region|country|territory|location|geo)[\s_-]*(?:not[\s_-]*supported|restricted|blocked|unavailable)\b|\bnot\s+available\s+in\s+your\s+(?:region|country|location)\b|\bunsupported[\s_-]*(?:country|region|territory|location)\b|\bterms\s+of\s+service\b|\bpolicy\s+violation\b|\bcontent[\s_-]*policy\b|\bsafety[\s_-]*filter\b|账号(?:受限|被封|已禁用|停用)|地区(?:受限|不支持|不可用))",
        // Quota / billing / credit exhaustion (HTTP 402)
        r#"(?i)(?:\b(?:http(?:/\d(?:\.\d)?)?\s*|status(?:\s*code)?\s*[:=]?\s*|code\s*[:=]?\s*|api\s+error:\s*)402\b|"(?:status|code)"\s*:\s*402\b|\binsufficient[\s_-]*(?:quota|credits?|balance|funds)\b|\bquota[\s_-]*(?:exceeded|exhausted|reached|limit)\b|\busage[\s_-]*limit[\s_-]*(?:reached|exceeded)\b|\bcredit[\s_-]*(?:balance|limit)\b|\bbilling[\s_-]*(?:error|limit|hard[\s_-]*limit|disabled|inactive)\b|\bpayment[\s_-]*required\b|\bout\s+of\s+(?:credits?|quota)\b|\bexceeded\s+your\s+current\s+quota\b|\bplan\s+limit\b|额度(?:用尽|不足|已满|超限)|余额不足|配额(?:用尽|不足|超限))"#,
        // Client request / parameter / model / context errors (HTTP 400, 404, 413, 422)
        r#"(?i)(?:\b(?:http(?:/\d(?:\.\d)?)?\s*|status(?:\s*code)?\s*[:=]?\s*|code\s*[:=]?\s*|error(?:\s*code)?\s*[:=]?\s*|api\s+error:\s*)(?:400|404|413|422)\b|\b(?:400\s+bad\s+request|404\s+not\s+found|422\s+unprocessable)\b|"(?:status|code)"\s*:\s*(?:400|404|413|422)\b|\bbad[\s_-]*request\b|\binvalid[\s_-]*(?:request(?:_error)?|argument|param(?:eter)?s?|payload|schema|json|input|model|option|flag)\b|\bunknown[\s_-]*(?:model|flag|option|parameter|argument)\b|\bmodel[\s_-]*(?:not[\s_-]*found|does\s+not\s+exist|unavailable|not[\s_-]*supported|is\s+not\s+available)\b|\bmodel\b.{0,48}\b(?:not\s+found|does\s+not\s+exist|not\s+supported)\b|\bcontext[\s_-]*(?:length|window)[\s_-]*(?:exceeded|limit)\b|\bmaximum\s+context\s+length\b|\bprompt\s+is\s+too\s+long\b|\btoken\s+limit\s+exceeded\b|\bunsupported[\s_-]*(?:model|parameter|media|file)\b|\bunprocessable\s+entity\b|参数错误|无效参数|模型不存在|不支持的模型|未找到\s*(?:claude|codex|agy|opencode)\s*cli|暂不支持只读)"#,
        // CLI turn-duration timeout (distinct from network ETIMEDOUT)
        r"(?i)(?:单轮执行触发了\s*cli\s*超时中断|单轮对话执行已达超时上限|\bprint_timeout\b)",
    ]
    .into_iter()
    .map(|pat| Regex::new(pat).expect("valid non-retryable transport regex"))
    .collect()
});

static RETRYABLE_RULES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        (
            "socket_error",
            r"(?i)\b(?:econnreset|econnrefused|econnaborted|etimedout|epipe|esockettimedout|eai_again|enetunreach|ehostunreach|err_socket_closed|err_stream_premature_close|und_err_socket|und_err_connect_timeout|und_err_headers_timeout|und_err_body_timeout)\b",
        ),
        (
            "connection_dropped",
            r"(?i)(?:\bsocket\s+hang\s+up\b|\bconnection\s+(?:dropped|lost|reset|closed|refused|aborted|timed?\s*out|terminated|interrupted|broken)\b|\bconnection\s+was\s+closed\b|\breset\s+by\s+peer\b|\bbroken\s+pipe\b|\bunexpected\s+eof\b|\bpremature\s+close\b|\bpeer\s+closed\s+connection\b|\bremote\s+host\s+closed\b|\bserver\s+closed\s+connection\b|\btls\s+handshake\s+(?:eof|timed?\s*out)\b|\btcp\s+connect\s+error\b|\b(?:operation|request|connect)\s+timed?\s*out\b)",
        ),
        (
            "stream_error",
            r"(?i)(?:\bstream\s+(?:disconnected|error|closed|reset|aborted|interrupted|ended\s+unexpectedly|terminated)\b|读取.*sse\s*流失败|sse\s*流(?:断开|中断|异常))",
        ),
        (
            "network_error",
            r"(?i)(?:\bfetch\s+failed\b|\bfailed\s+to\s+fetch\b|\bnetwork\s+(?:error|timeout|timed?\s*out|failure|unreachable|changed|disconnected|connection\s+(?:lost|reset|closed))\b|\berr_network\b)",
        ),
        (
            "http_5xx",
            r#"(?i)(?:\b(?:http(?:/\d(?:\.\d)?)?\s*|status(?:\s*code)?\s*[:=]?\s*|code\s*[:=]?\s*|error(?:\s*code)?\s*[:=]?\s*|api\s+error:\s*|response\s+status\s+)(?:500|502|503|504|529)\b|\b(?:500\s+internal\s+server\s+error|502\s+bad\s+gateway|503\s+service\s+(?:temporarily\s+)?unavailable|504\s+gateway\s+time[\s-]*out|529\s+(?:overloaded|site\s+is\s+overloaded))\b|"(?:status|code)"\s*:\s*(?:500|502|503|504|529)\b|\bbad\s+gateway\b|\bgateway\s+time[\s-]*out\b|\bservice\s+(?:temporarily\s+)?unavailable\b|\binternal\s+server\s+error\b|\bupstream\s+(?:connect\s+error|reset|timed?\s*out|error|unavailable)\b|\bproxy\s+(?:error|timed?\s*out|connect)\b)"#,
        ),
        (
            "overloaded",
            r#"(?i)(?:\boverloaded_error\b|\b(?:server|api|service|model|system|upstream|backend|endpoint|provider|cluster|capacity|site)\s+(?:is\s+)?(?:currently\s+|temporarily\s+)?overloaded\b|\btemporarily\s+overloaded\b|\b529\b.{0,24}\boverloaded\b|\boverloaded\b.{0,24}\b(?:try\s+again|retry|later|529)\b|"(?:error|type|message|reason)"\s*:\s*"overloaded"|(?:^|[:：]\s*)overloaded\s*[.!]?$)"#,
        ),
    ]
    .into_iter()
    .map(|(tag, pat)| (tag, Regex::new(pat).expect("valid retryable transport regex")))
    .collect()
});

fn matches_non_retryable(text: &str) -> bool {
    NON_RETRYABLE_RULES
        .iter()
        .any(|re| re.is_match(text).unwrap_or(false))
}

fn match_retryable_tag(text: &str) -> Option<&'static str> {
    RETRYABLE_RULES
        .iter()
        .find_map(|(tag, re)| re.is_match(text).unwrap_or(false).then_some(*tag))
}

/// Classifies a single error string, returning a short retry reason tag if and only if it is an explicitly retryable
/// transient transport failure (and does not match any non-retryable exclusion rule).
pub fn classify_retryable_transport_error(err: &str) -> Option<&'static str> {
    let trimmed = err.trim();
    if trimmed.is_empty() || matches_non_retryable(trimmed) {
        return None;
    }
    match_retryable_tag(trimmed)
}

pub fn is_retryable_transport_error(err: &str) -> bool {
    classify_retryable_transport_error(err).is_some()
}

/// Classifies a turn failure using both the reported error message and an optional stderr tail (so long tracebacks
/// whose transport exception appears at the end are still classified accurately, while any exclusion in either source
/// blocks retrying).
pub fn classify_attempt_failure(err: &str, stderr_tail: &str) -> Option<&'static str> {
    let e = err.trim();
    let s = stderr_tail.trim();
    if (e.is_empty() && s.is_empty()) || matches_non_retryable(e) || (!s.is_empty() && matches_non_retryable(s)) {
        return None;
    }
    match_retryable_tag(e).or_else(|| (!s.is_empty()).then(|| match_retryable_tag(s)).flatten())
}

/// Short internal continuation prompt sent over native `--resume` when retrying a transport-interrupted turn.
pub fn continuation_prompt(locale: Locale) -> &'static str {
    match locale {
        Locale::En => "The previous attempt was interrupted by a transient network/transport error. Continue the unfinished steps from the current state without repeating completed work.",
        Locale::ZhCn => "上一次请求因瞬时网络/传输中断而中止，请基于当前已有进度继续完成未完成的步骤，无需重复已完成的工作。",
    }
}

/// Combines partial assistant text produced before a transport drop with the resumed continuation's output without
/// duplicating overlapping text and while keeping any trailing `zeno-next` block at the very end.
pub fn merge_resumed_text(prev: &str, next: &str) -> String {
    let prev_clean = crate::data::next_input::extract(prev).0;
    let prev_trimmed = prev_clean.trim();
    let next_trimmed = next.trim();
    if prev_trimmed.is_empty() {
        return next_trimmed.to_string();
    }
    if next_trimmed.is_empty() {
        return prev_trimmed.to_string();
    }
    let next_body = crate::data::next_input::extract(next_trimmed).0;
    let next_body_trimmed = next_body.trim();
    if next_body_trimmed.contains(prev_trimmed) {
        return next_trimmed.to_string();
    }
    if !next_body_trimmed.is_empty() && prev_trimmed.contains(next_body_trimmed) && next_body_trimmed == next_trimmed {
        return prev_trimmed.to_string();
    }
    format!("{prev_trimmed}\n\n{next_trimmed}")
}

pub fn format_retry_status(locale: Locale, attempt: u32, max_retries: u32, reason: &str, resumed: bool, delay: Duration) -> String {
    let secs = delay.as_secs_f64();
    match locale {
        Locale::En => {
            let mode = if resumed { "resuming native session" } else { "re-running cleanly" };
            if secs >= 1.0 {
                format!("Transient transport error ({reason}); retrying {attempt}/{max_retries} in {:.0}s ({mode})", secs.round())
            } else {
                format!("Transient transport error ({reason}); retrying {attempt}/{max_retries} ({mode})")
            }
        }
        Locale::ZhCn => {
            let mode = if resumed { "复用原生会话续跑" } else { "安全重入重跑" };
            if secs >= 1.0 {
                format!("检测到瞬时网络传输异常（{reason}），{:.0} 秒后自动续跑第 {attempt}/{max_retries} 次（{mode}）", secs.round())
            } else {
                format!("检测到瞬时网络传输异常（{reason}），正在自动续跑第 {attempt}/{max_retries} 次（{mode}）")
            }
        }
    }
}

pub fn format_retry_exhausted_error(locale: Locale, base: &str, retries_done: u32, exhausted: bool) -> String {
    if retries_done == 0 {
        return base.to_string();
    }
    match locale {
        Locale::En => {
            if exhausted {
                format!("{base} (transient transport error; failed after {retries_done} automatic retries)")
            } else {
                format!("{base} (failed after {retries_done} automatic retries)")
            }
        }
        Locale::ZhCn => {
            if exhausted {
                format!("{base}（网络传输异常，已自动重试 {retries_done} 次仍失败）")
            } else {
                format!("{base}（已自动重试 {retries_done} 次仍失败）")
            }
        }
    }
}

/// Sleeps for `delay` while polling `is_cancelled` every `poll` interval. Returns `true` immediately if cancelled.
pub fn sleep_with_cancel(delay: Duration, poll: Duration, is_cancelled: impl Fn() -> bool) -> bool {
    if is_cancelled() {
        return true;
    }
    if delay.is_zero() {
        return false;
    }
    let step = poll.max(Duration::from_millis(5));
    let deadline = Instant::now() + delay;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return is_cancelled();
        }
        thread::sleep((deadline - now).min(step));
        if is_cancelled() {
            return true;
        }
    }
}

fn read_tail(path: &Path, max_bytes: u64) -> String {
    let Ok(mut f) = File::open(path) else { return String::new() };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return String::new() };
    if len > max_bytes {
        let _ = f.seek(SeekFrom::Start(len - max_bytes));
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

fn retry_stderr_path(base: &Path, retry_num: u32) -> PathBuf {
    let name = base.file_name().and_then(|n| n.to_str()).unwrap_or("stderr.log");
    base.with_file_name(format!("{name}.retry-{retry_num}"))
}

/// Collects ONLY the stderr emitted by the current attempt, and (on retries) appends it to the canonical `stderr_log`
/// under a delimiter so prior failure logs are preserved without ever cross-reading an earlier attempt's stderr.
fn collect_attempt_stderr(
    canonical: Option<&Path>,
    attempt_path: Option<&Path>,
    retry_num: u32,
    max_retries: u32,
) -> String {
    let Some(base) = canonical else { return String::new() };
    if retry_num == 0 {
        return read_tail(base, STDERR_INSPECT_BYTES);
    }
    let Some(per_attempt) = attempt_path else { return String::new() };
    let tail = read_tail(per_attempt, STDERR_INSPECT_BYTES);
    if let Ok(full) = fs::read_to_string(per_attempt)
        && !full.trim().is_empty()
    {
        if let Some(parent) = base.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(base) {
            let _ = writeln!(f, "\n--- retry {retry_num}/{max_retries} stderr ---");
            let _ = f.write_all(full.as_bytes());
            if !full.ends_with('\n') {
                let _ = writeln!(f);
            }
        }
    }
    let _ = fs::remove_file(per_attempt);
    tail
}

pub struct RetryRunOutcome {
    pub result: Result<TurnOutput>,
    pub native_session_id: Option<String>,
    pub assistant_text: Option<String>,
    pub usage: TokenUsage,
    pub resolved_model: Option<String>,
    pub retries_done: u32,
    pub cancelled: bool,
}

/// Runs a managed turn attempt with automatic continuation on retryable transient transport errors.
/// Preserves workspace isolation, `push_lock_env` (`meta.release_ok`), prior failure logs, stop signal responsiveness,
/// and clean user messages (internal continuation prompts are never persisted as user messages).
#[allow(clippy::too_many_arguments)]
pub fn execute_turn_with_retry<F, C>(
    root: &Path,
    meta: &ManagedSessionMeta,
    turn: u32,
    initial_prompt: &str,
    stderr_log: Option<&Path>,
    recorder: &Arc<SessionEventRecorder>,
    opts: RetryOptions,
    is_cancelled: C,
    mut run_attempt: F,
) -> RetryRunOutcome
where
    F: FnMut(&ManagedSessionMeta, &str, Option<&Path>) -> Result<TurnOutput>,
    C: Fn() -> bool,
{
    let locale = runtime::locale(root);
    let mut attempt_meta = meta.clone();
    let mut attempt_prompt = initial_prompt.to_string();
    let mut total_usage = TokenUsage::default();
    let mut resolved_model: Option<String> = None;
    let mut accumulated_text: Option<String> = None;
    let mut retries_done: u32 = 0;
    let mut next_is_resumed = false;

    loop {
        if is_cancelled() {
            return RetryRunOutcome {
                result: Ok(TurnOutput {
                    ok: false,
                    cancelled: true,
                    native_session_id: attempt_meta.native_session_id.clone(),
                    assistant_text: accumulated_text.clone(),
                    error: None,
                    usage: total_usage.clone(),
                    context_usage: None,
                    resolved_model: resolved_model.clone(),
                }),
                native_session_id: attempt_meta.native_session_id,
                assistant_text: accumulated_text,
                usage: total_usage,
                resolved_model,
                retries_done,
                cancelled: true,
            };
        }

        let attempt_stderr_buf = stderr_log.map(|base| {
            if retries_done == 0 {
                base.to_path_buf()
            } else {
                let p = retry_stderr_path(base, retries_done);
                let _ = fs::remove_file(&p);
                p
            }
        });
        let attempt_stderr = attempt_stderr_buf.as_deref();

        let mut res = run_attempt(&attempt_meta, &attempt_prompt, attempt_stderr);
        let stderr_tail = collect_attempt_stderr(stderr_log, attempt_stderr, retries_done, opts.policy.max_retries);

        if let Ok(ref out) = res {
            total_usage.add(&out.usage);
            if let Some(m) = trim_opt(out.resolved_model.as_deref()) {
                resolved_model = Some(m.to_string());
            }
            if let Some(nsid) = trim_opt(out.native_session_id.as_deref()) {
                attempt_meta.native_session_id = Some(nsid.to_string());
            }
            if let Some(t) = trim_opt(out.assistant_text.as_deref()) {
                accumulated_text = Some(match (&accumulated_text, next_is_resumed) {
                    (Some(prev), true) => merge_resumed_text(prev, t),
                    _ => t.to_string(),
                });
            }
        }

        let cancelled = is_cancelled() || res.as_ref().is_ok_and(|o| o.cancelled);
        if cancelled {
            let final_text = accumulated_text.clone().or_else(|| {
                res.as_ref().ok().and_then(|o| o.assistant_text.clone())
            });
            return RetryRunOutcome {
                result: Ok(TurnOutput {
                    ok: false,
                    cancelled: true,
                    native_session_id: attempt_meta.native_session_id.clone(),
                    assistant_text: final_text.clone(),
                    error: None,
                    usage: total_usage.clone(),
                    context_usage: res.ok().and_then(|o| o.context_usage),
                    resolved_model: resolved_model.clone(),
                }),
                native_session_id: attempt_meta.native_session_id,
                assistant_text: final_text,
                usage: total_usage,
                resolved_model,
                retries_done,
                cancelled: true,
            };
        }

        if let Ok(ref mut out) = res
            && out.ok
        {
            out.usage = total_usage.clone();
            if out.native_session_id.is_none() {
                out.native_session_id = attempt_meta.native_session_id.clone();
            }
            if out.resolved_model.is_none() {
                out.resolved_model = resolved_model.clone();
            }
            if next_is_resumed {
                out.assistant_text = accumulated_text.clone().or_else(|| out.assistant_text.clone());
            }
            let text = out.assistant_text.clone();
            return RetryRunOutcome {
                result: res,
                native_session_id: attempt_meta.native_session_id,
                assistant_text: text,
                usage: total_usage,
                resolved_model,
                retries_done,
                cancelled: false,
            };
        }

        let err_str = match &res {
            Ok(out) => out.error.as_deref().unwrap_or(""),
            Err(e) => e.as_str(),
        };
        let retry_reason = classify_attempt_failure(err_str, &stderr_tail);
        let resumable_id = opts
            .supports_native_resume
            .then(|| trim_opt(attempt_meta.native_session_id.as_deref()).map(str::to_string))
            .flatten();
        let safe_without_native = recorder.tool_event_count() == 0
            && (!opts.require_no_text_for_rerun || recorder.text_event_count() == 0);
        let can_reenter = resumable_id.is_some() || safe_without_native;

        if let Some(reason) = retry_reason
            && retries_done < opts.policy.max_retries
            && can_reenter
        {
            retries_done += 1;
            let delay = opts.policy.backoff_for_retry(retries_done);
            let resumed = resumable_id.is_some();

            // Persist any newly learned native_session_id before waiting so a mid-backoff stop retains it.
            if let Some(ref nsid) = resumable_id
                && meta.native_session_id.as_deref() != Some(nsid.as_str())
            {
                let _ = store::update_meta(root, &meta.session_id, |m| {
                    if m.state == SessionState::Running && m.turn_count.max(1) == turn {
                        m.native_session_id = Some(nsid.clone());
                        m.updated_at = iso_now();
                    }
                    Ok(())
                });
            }

            let summary = format_retry_status(locale, retries_done, opts.policy.max_retries, reason, resumed, delay);
            let detail = {
                let snippet = redact(err_str, 240);
                if snippet.is_empty() { summary.clone() } else { format!("{summary}：{snippet}") }
            };
            recorder.emit_retry(
                retries_done,
                opts.policy.max_retries,
                reason,
                resumed,
                delay.as_millis() as u64,
                &summary,
                &detail,
            );
            events::log_warn(
                root,
                &format!(
                    "managed turn retry {}/{} for {} (runner={}, reason={}, mode={}): {}",
                    retries_done,
                    opts.policy.max_retries,
                    meta.session_id,
                    meta.runner_id,
                    reason,
                    if resumed { "resume" } else { "rerun" },
                    redact(err_str, 200),
                ),
            );

            if sleep_with_cancel(delay, opts.policy.cancel_poll, &is_cancelled) {
                return RetryRunOutcome {
                    result: Ok(TurnOutput {
                        ok: false,
                        cancelled: true,
                        native_session_id: attempt_meta.native_session_id.clone(),
                        assistant_text: accumulated_text.clone(),
                        error: None,
                        usage: total_usage.clone(),
                        context_usage: None,
                        resolved_model: resolved_model.clone(),
                    }),
                    native_session_id: attempt_meta.native_session_id,
                    assistant_text: accumulated_text,
                    usage: total_usage,
                    resolved_model,
                    retries_done,
                    cancelled: true,
                };
            }

            next_is_resumed = resumed;
            if !resumed {
                accumulated_text = None;
            }
            attempt_prompt = if resumed {
                continuation_prompt(locale).to_string()
            } else {
                initial_prompt.to_string()
            };
            continue;
        }

        // Terminal failure: attach retry count note if any automatic retry ran.
        let exhausted = retries_done >= opts.policy.max_retries && retry_reason.is_some();
        match &mut res {
            Ok(out) => {
                out.usage = total_usage.clone();
                if out.native_session_id.is_none() {
                    out.native_session_id = attempt_meta.native_session_id.clone();
                }
                if out.resolved_model.is_none() {
                    out.resolved_model = resolved_model.clone();
                }
                if retries_done > 0 {
                    let base = out.error.take().unwrap_or_else(|| "执行器返回失败".into());
                    out.error = Some(format_retry_exhausted_error(locale, &base, retries_done, exhausted));
                }
            }
            Err(e) => {
                if retries_done > 0 {
                    *e = format_retry_exhausted_error(locale, e, retries_done, exhausted);
                }
            }
        }
        let final_text = accumulated_text.or_else(|| {
            res.as_ref().ok().and_then(|o| o.assistant_text.clone())
        });
        return RetryRunOutcome {
            result: res,
            native_session_id: attempt_meta.native_session_id,
            assistant_text: final_text,
            usage: total_usage,
            resolved_model,
            retries_done,
            cancelled: false,
        };
    }
}

#[cfg(test)]
mod tests;
