//! Deterministic gates (design §3.3): argv-only execution (never `sh -c`) in the verified worktree, credential env
//! stripped, per-gate + total timeouts, output captured to a file (so a timed-out run keeps its evidence), redacted
//! head/tail extraction and a full redacted log under `state/verifications/<domain>/logs/`.
use super::policy::GatePlan;
use crate::{runtime, util};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap, fs, os::unix::process::{CommandExt, ExitStatusExt}, path::Path,
    process::{Command, Stdio}, time::{Duration, Instant},
};

const HEAD_LINES: usize = 20;
const TAIL_LINES: usize = 80;
const TAIL_MAX_BYTES: usize = 6 * 1024;
const RAW_READ_MAX: u64 = 8 * 1024 * 1024;
/// Exact names stripped from every gate environment (in addition to the pattern rules below).
const STRIP_EXACT: &[&str] = &[
    "ELECTRON_RUN_AS_NODE", "CLAUDECODE", "GEMINI_HOME", "CODEX_THREAD_ID", "ZENO_ROOT", "ZENO_SUPERVISOR_URL",
    "ZENO_SUPERVISOR_TOKEN", "SSH_AUTH_SOCK", "GPG_AGENT_INFO", "LARK_CLI_NO_PROXY_WARN",
];
const STRIP_PREFIXES: &[&str] = &["CLAUDE_CODE_", "ANTIGRAVITY_", "AGY_", "CODEX_SANDBOX", "T3_ACP_", "AWS_", "LARK_", "WX_", "FEISHU_", "ZENO_", crate::legacy::LEGACY_ENV_PREFIX];
const STRIP_CONTAINS: &[&str] = &["TOKEN", "SECRET", "KEY", "COOKIE", "PASSWORD", "PASSWD", "CREDENTIAL", "AUTH", "_PAT", "DSN", "KUBECONFIG", "DATABASE_URL"];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GateResult {
    pub name: String,
    pub cmd: Vec<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub passed: bool,
    pub timed_out: bool,
    pub skipped: bool,
    pub skip_reason: Option<String>,
    /// `passed` | `failed` | `timed_out` | `inconclusive` | `skipped`. Only `failed` blocks delivery.
    pub status: String,
    pub summary: String,
    pub tail_log: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_file: Option<String>,
}
impl GateResult {
    pub fn is_failure(&self) -> bool { self.status == "failed" }
    pub fn is_inconclusive(&self) -> bool { matches!(self.status.as_str(), "timed_out" | "inconclusive") }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PausedGate { pub name: String, pub cmd: Vec<String>, pub reason: String }

/// Env-var names that must never reach a gate (credentials, Zeno/agent internals, credentialed proxies).
pub fn should_strip(name: &str, value: &str) -> bool {
    let up = name.to_ascii_uppercase();
    STRIP_EXACT.contains(&up.as_str()) || STRIP_PREFIXES.iter().any(|p| up.starts_with(p)) || STRIP_CONTAINS.iter().any(|c| up.contains(c))
        || (value.contains("://") && value.contains('@'))
}
pub fn gate_env(root: &Path) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = runtime::environment(root).into_iter().filter(|(k, v)| !should_strip(k, v)).collect();
    let path = runtime::cli_search_paths(root).into_iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join(":");
    env.insert("PATH".into(), path);
    for (k, v) in [("CI", "true"), ("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never"), ("NO_COLOR", "1"), ("CARGO_TERM_COLOR", "never"), ("FORCE_COLOR", "0")] {
        env.insert(k.into(), v.into());
    }
    env
}

/// Head + tail lines (≤ 6 KB) of already-redacted output.
pub fn head_tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let joined = if lines.len() <= HEAD_LINES + TAIL_LINES { lines.join("\n") } else {
        format!("{}\n… （省略 {} 行）…\n{}", lines[..HEAD_LINES].join("\n"), lines.len() - HEAD_LINES - TAIL_LINES, lines[lines.len() - TAIL_LINES..].join("\n"))
    };
    if joined.len() <= TAIL_MAX_BYTES { return joined; }
    let mut cut = joined.len() - TAIL_MAX_BYTES;
    while !joined.is_char_boundary(cut) { cut += 1; }
    format!("…{}", &joined[cut..])
}
/// Best-effort one-line result summary (test-runner totals, else the last error-ish line).
pub fn summarize(text: &str, status: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let pick = lines.iter().rev().find(|l| util::is_match(r"(?i)(test result:|tests?:\s|\d+\s+(passed|failed)|passed;|failing|error(\[|:)|failed)", l));
    let base = pick.or(lines.last()).map(|l| util::clip(l, 200)).unwrap_or_default();
    match (status, base.is_empty()) { ("passed", true) => "退出码 0".into(), (_, true) => status.into(), _ => base }
}

fn read_capped(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut buf = vec![];
    if len > RAW_READ_MAX {
        let mut head = vec![0u8; 64 * 1024];
        let n = f.read(&mut head).unwrap_or(0);
        buf.extend_from_slice(&head[..n]);
        buf.extend_from_slice(b"\n... (log truncated) ...\n");
        let _ = f.seek(SeekFrom::End(-((RAW_READ_MAX / 2) as i64)));
    }
    let _ = f.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Runs one argv command with stdout+stderr into `raw_log`. Returns (exit code, timed_out, spawn error).
fn exec(wt: &Path, cmd: &[String], env: &BTreeMap<String, String>, timeout: Duration, raw_log: &Path) -> (Option<i32>, bool, Option<String>) {
    let file = match fs::File::create(raw_log) { Ok(f) => f, Err(e) => return (None, false, Some(format!("无法创建日志文件：{e}"))) };
    let Ok(err_file) = file.try_clone() else { return (None, false, Some("无法复制日志句柄".into())) };
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).current_dir(wt).env_clear().envs(env).stdin(Stdio::null()).stdout(Stdio::from(file)).stderr(Stdio::from(err_file)).process_group(0);
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return (Some(if e.kind() == std::io::ErrorKind::NotFound { 127 } else { 126 }), false, Some(format!("无法启动 `{}`：{e}", cmd[0]))),
    };
    let mut group = runtime::ChildGroup::track(child.id());
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => { group.disarm(); return (Some(st.code().unwrap_or_else(|| -st.signal().unwrap_or(1))), false, None); }
            Ok(None) if start.elapsed() >= timeout || runtime::cancelled() => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return (None, false, Some(e.to_string())),
        }
    }
    group.signal(libc::SIGTERM);
    let grace = Instant::now();
    while grace.elapsed() < Duration::from_secs(3) && matches!(child.try_wait(), Ok(None)) { std::thread::sleep(Duration::from_millis(50)); }
    group.signal(libc::SIGKILL);
    let _ = child.wait();
    group.disarm();
    (None, true, None)
}

fn result(p: &GatePlan, status: &str) -> GateResult {
    GateResult { name: p.name.clone(), cmd: p.cmd.clone(), source: p.source.clone(), status: status.into(), passed: status == "passed", ..Default::default() }
}

/// Runs the plan in order within `total_budget_secs`. Paused gates are returned separately and never executed.
pub fn run_all(root: &Path, wt: &Path, plans: &[GatePlan], total_budget_secs: u64, log_dir: &Path, log_prefix: &str) -> (Vec<GateResult>, Vec<PausedGate>) {
    let (mut results, mut paused) = (vec![], vec![]);
    let env = gate_env(root);
    let _ = fs::create_dir_all(log_dir);
    let started = Instant::now();
    for (i, p) in plans.iter().enumerate() {
        if let Some(reason) = &p.paused { paused.push(PausedGate { name: p.name.clone(), cmd: p.cmd.clone(), reason: reason.clone() }); continue; }
        if let Some(reason) = &p.skip {
            results.push(GateResult { skipped: true, skip_reason: Some(reason.clone()), summary: reason.clone(), ..result(p, "inconclusive") });
            continue;
        }
        let remaining = total_budget_secs.saturating_sub(started.elapsed().as_secs());
        if remaining < 5 {
            let why = format!("总门禁预算 {total_budget_secs}s 已耗尽，未运行");
            results.push(GateResult { skipped: true, skip_reason: Some(why.clone()), summary: why, ..result(p, "skipped") });
            continue;
        }
        if p.cmd.is_empty() || p.cmd[0].trim().is_empty() { continue; }
        let secs = p.timeout_secs.clamp(1, remaining);
        // Unredacted output lives only in an OS temp file that is deleted on drop (never under state/).
        let Ok(raw_log) = tempfile::Builder::new().prefix("zeno-gate-").suffix(".log").tempfile() else { continue };
        let t0 = Instant::now();
        let (code, timed_out, spawn_err) = exec(wt, &p.cmd, &env, Duration::from_secs(secs), raw_log.path());
        let duration_ms = t0.elapsed().as_millis() as u64;
        // Pattern redaction without the 64 KB truncation of `redact_secrets`, so the failing tail survives.
        let mut text = util::redact_secret_patterns(&read_capped(raw_log.path()));
        drop(raw_log);
        if let Some(e) = &spawn_err { text = format!("{text}\n{}", util::redact_secret_patterns(e)).trim().to_string(); }
        let status = if timed_out { "timed_out" } else if code == Some(0) { "passed" } else if matches!(code, None | Some(126 | 127)) { "inconclusive" } else { "failed" };
        let log_name = format!("{log_prefix}-g{i}.log");
        let log_file = util::atomic_write(&log_dir.join(&log_name), text.as_bytes()).is_ok().then_some(log_name);
        let summary = match status {
            "timed_out" => format!("超时（>{secs}s）已终止：{}", summarize(&text, status)),
            "inconclusive" => format!("命令无法执行（退出码 {}），结论不确定：{}", code.map_or("?".into(), |c| c.to_string()), summarize(&text, status)),
            _ => summarize(&text, status),
        };
        results.push(GateResult {
            exit_code: code, duration_ms, timed_out, summary: util::clip(&summary, 240), tail_log: head_tail(&text), log_file, ..result(p, status)
        });
    }
    (results, paused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::write_exec_script;

    fn plan(name: &str, cmd: &[&str], timeout: u64) -> GatePlan {
        GatePlan { name: name.into(), cmd: cmd.iter().map(|s| s.to_string()).collect(), timeout_secs: timeout, source: "config".into(), ..Default::default() }
    }

    #[test]
    fn strips_credential_env_names() {
        for (k, v, exp) in [
            ("GITHUB_TOKEN", "x", true), ("OPENAI_API_KEY", "x", true), ("AWS_REGION", "x", true), ("LARK_PROFILE", "x", true),
            ("MY_SECRET_THING", "x", true), ("ZENO_ROOT", "/r", true), ("HTTPS_PROXY", "http://u:p@h:1", true),
            ("HTTPS_PROXY", "http://h:1", false), ("PATH", "/bin", false), ("HOME", "/h", false), ("LANG", "C", false),
            ("GITHUB_PAT", "x", true), ("SENTRY_DSN", "x", true), ("REDIS_URL", "redis://u:p@h", true), ("STRIPE_KEY", "x", true), ("KUBECONFIG", "/k", true),
        ] { assert_eq!(should_strip(k, v), exp, "{k}"); }
    }

    #[test]
    fn runs_argv_gates_with_timeouts_redaction_and_scrubbed_env() {
        let tmp = util::test_root();
        let (r, wt, logs) = (tmp.path(), tmp.path().join("wt"), tmp.path().join("logs"));
        fs::create_dir_all(&wt).unwrap();
        let ok = write_exec_script(&wt, "ok.sh", "#!/bin/sh\necho \"cwd=$(pwd)\"\necho \"tok=${ZENO_TEST_SECRET_TOKEN:-unset} ci=$CI\"\necho 'test result: ok. 3 passed; 0 failed'\n");
        let bad = write_exec_script(&wt, "bad.sh", "#!/bin/sh\nfor i in $(seq 1 6000); do echo padding line $i to exceed sixty four kilobytes; done\necho 'api_key=sk-abcdefghijklmnopqrstuvwxyz0123456789' >&2\necho 'error: 1 failed' >&2\nexit 3\n");
        let slow = write_exec_script(&wt, "slow.sh", "#!/bin/sh\necho started-before-timeout\nsleep 60\n");
        unsafe { std::env::set_var("ZENO_TEST_SECRET_TOKEN", "do-not-leak") };
        let plans = vec![
            plan("ok", &[&ok.to_string_lossy()], 20), plan("bad", &[&bad.to_string_lossy()], 20), plan("slow", &[&slow.to_string_lossy()], 8),
            plan("missing", &["/nonexistent/zeno-gate"], 5), GatePlan { paused: Some("modified".into()), ..plan("poisoned", &["./x.sh"], 5) },
            GatePlan { skip: Some("依赖未安装".into()), ..plan("deps", &["pnpm", "test"], 5) },
            plan("injection", &["/bin/echo", "$(touch pwned)", ";", "rm", "-rf", "/"], 5),
        ];
        let (res, paused) = run_all(r, &wt, &plans, 60, &logs, "p1-r1");
        unsafe { std::env::remove_var("ZENO_TEST_SECRET_TOKEN") };
        let by = |n: &str| res.iter().find(|g| g.name == n).unwrap().clone();
        let okr = by("ok");
        assert!(okr.passed && okr.status == "passed" && okr.summary.contains("3 passed") && okr.tail_log.contains("tok=unset ci=true"), "{okr:?}");
        assert!(okr.tail_log.contains(&format!("cwd={}", fs::canonicalize(&wt).unwrap().display())) || okr.tail_log.contains(&format!("cwd={}", wt.display())));
        let badr = by("bad");
        assert!(badr.is_failure() && badr.exit_code == Some(3) && badr.summary.contains("1 failed") && !badr.tail_log.contains("abcdefghijklmnop") && badr.tail_log.contains("省略"));
        assert!(badr.tail_log.len() <= TAIL_MAX_BYTES + 8);
        let full = fs::read_to_string(logs.join(badr.log_file.unwrap())).unwrap();
        assert!(full.len() > 64_000 && full.contains("line 1 ") && full.contains("line 6000") && full.contains("1 failed") && !full.contains("abcdefghijklmnop"), "tail must survive large logs");
        assert!(fs::read_dir(&logs).unwrap().flatten().all(|e| e.path().extension().is_some_and(|x| x == "log")), "no raw logs under state");
        let slowr = by("slow");
        assert!(slowr.timed_out && slowr.status == "timed_out" && slowr.is_inconclusive() && !slowr.is_failure() && slowr.tail_log.contains("started-before-timeout") && slowr.duration_ms < 20_000);
        assert!(by("missing").status == "inconclusive" && by("missing").exit_code == Some(127));
        assert!(by("deps").skipped && by("deps").status == "inconclusive");
        assert!(by("injection").passed && !wt.join("pwned").exists());
        assert_eq!(paused, vec![PausedGate { name: "poisoned".into(), cmd: vec!["./x.sh".into()], reason: "modified".into() }]);
        assert!(!res.iter().any(|g| g.name == "poisoned"));
        // Total budget exhausted ⇒ remaining gates are skipped (not failures).
        let (res2, _) = run_all(r, &wt, &[plan("a", &[&slow.to_string_lossy()], 30), plan("b", &[&ok.to_string_lossy()], 30)], 6, &logs, "p1-r2");
        assert!(res2[0].timed_out && res2[1].status == "skipped" && !res2[1].is_failure());
    }
}
