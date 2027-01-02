//! In-memory approval broker for Ask Zeno chat tool calls.
//!
//! Streaming chat runs register a random per-run nonce (passed via private per-run MCP config).
//! `mcp__zeno__permission_prompt` posts pending tool calls to the console server, which emits
//! `permission_request` SSE events (into the run's log) and long-polls until decided, timed out, stopped, or the
//! run ended. A browser disconnect does not abort a request: the owner can reattach and decide before it expires.
use crate::{base::util::{first_str, s}, data::attention::{self, Event}};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

pub const NON_INTERACTIVE_MESSAGE: &str = "需要在控制台流式对话中审批";
pub const PERMISSION_TIMEOUT: Duration = Duration::from_secs(300);
pub const ENV_RUN_NONCE: &str = "ZENO_CHAT_RUN_NONCE";
pub const ENV_PERMISSION_URL: &str = "ZENO_CHAT_PERMISSION_URL";

pub trait ChatEventSink: Send + Sync {
    fn send(&self, event: &str, payload: Value) -> bool;
    fn is_closed(&self) -> bool;
    fn permission_url(&self) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SessionRule { Bash(String), EditInRepo, WebHost(String), WebSearch }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision { AllowOnce, AllowSession, Deny }

impl Decision {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() { "allow_once" => Some(Self::AllowOnce), "allow_session" => Some(Self::AllowSession), "deny" => Some(Self::Deny), _ => None }
    }
    fn as_str(self) -> &'static str {
        match self { Self::AllowOnce => "allow_once", Self::AllowSession => "allow_session", Self::Deny => "deny" }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RequestBody { nonce: Option<String>, session: Option<String>, tool_name: Option<String>, input: Value, tool_use_id: Option<String> }

#[derive(Default, Deserialize)]
#[serde(default)]
struct DecideBody {
    session_id: Option<String>,
    request_id: Option<String>,
    decision: Option<String>,
    answers: Option<Value>,
}

struct Run {
    session: String,
    sink: Option<Arc<dyn ChatEventSink>>,
    work_dirs: Vec<PathBuf>,
    secrets: Vec<String>,
    seen_tool_use: HashSet<String>,
    cancel: Option<Arc<AtomicBool>>,
    /// Data root and domain for the attention events of remote devices (`RunGuard::announce_in`).
    remote: Option<(PathBuf, String)>,
}

/// `shown` is the `permission_request` payload, so a device that missed the stream can still list the request.
struct Pending {
    nonce: String,
    session: String,
    tool_use_id: String,
    is_ask_question: bool,
    allow_session_available: bool,
    cancelled: bool,
    decision: Option<Decision>,
    answers: Option<Value>,
    shown: Value,
    since: Instant,
}

#[derive(Default)]
struct State { runs: HashMap<String, Run>, pending: HashMap<String, Pending>, rules: HashMap<String, Vec<SessionRule>> }

pub struct Broker { state: Mutex<State>, cv: Condvar, timeout: Duration }

pub fn broker() -> Arc<Broker> {
    static BROKER: OnceLock<Arc<Broker>> = OnceLock::new();
    BROKER.get_or_init(|| Arc::new(Broker::new(PERMISSION_TIMEOUT))).clone()
}

pub struct RunGuard { broker: Arc<Broker>, pub nonce: String }
impl RunGuard {
    /// Tool approvals of this run are also announced to paired devices (`crate::data::attention`).
    pub fn announce_in(self, root: &Path, domain: &str) -> Self {
        if let Some(run) = self.broker.state.lock().unwrap().runs.get_mut(&self.nonce) { run.remote = Some((root.into(), domain.into())); }
        self
    }
}
impl Drop for RunGuard { fn drop(&mut self) { self.broker.end_run(&self.nonce); } }

fn random_hex() -> String {
    crate::data::mcp_binding::new_run_token().unwrap_or_else(|_| crate::base::util::sha256(format!("{:?}{}", Instant::now(), std::process::id()).as_bytes(), 32))
}

fn allow(input: &Value) -> Value { json!({"behavior": "allow", "updatedInput": input}) }
fn deny(message: &str) -> Value { json!({"behavior": "deny", "message": message}) }

pub fn has_shell_metachar(cmd: &str) -> bool {
    cmd.chars().any(|c| matches!(c, ';' | '|' | '&' | '$' | '(' | ')' | '>' | '<' | '`' | '\n' | '\r'))
}

fn url_host(raw: &str) -> String {
    url::Url::parse(raw).or_else(|_| url::Url::parse(&format!("http://{raw}"))).ok()
        .and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).trim_end_matches('.').to_lowercase()))
        .unwrap_or_default()
}

fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c { Component::ParentDir => { out.pop(); } Component::CurDir => {} other => out.push(other) }
    }
    out
}

fn resolve_path(raw: &str, base: Option<&Path>) -> PathBuf {
    let expanded = crate::base::util::expand(raw.trim());
    let abs = lexical(&if expanded.is_absolute() { expanded } else { base.map(|b| b.join(&expanded)).unwrap_or(expanded) });
    let (mut existing, mut rest) = (abs.as_path(), vec![]);
    loop {
        if let Ok(c) = crate::base::util::canonicalize(existing) { return rest.iter().rev().fold(c, |acc, part| acc.join(part)); }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => { rest.push(name); existing = parent; }
            _ => return abs,
        }
    }
}

pub fn is_secret_path(path: &Path, patterns: &[String]) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    patterns.iter().any(|raw| {
        let p = raw.trim();
        if let Some(rest) = p.strip_prefix("**/") {
            return rest.strip_suffix('*').map_or_else(|| name == rest, |prefix| name.starts_with(prefix));
        }
        let base = p.trim_end_matches("/**");
        path.starts_with(resolve_path(base, None)) || path.starts_with(lexical(&crate::base::util::expand(base)))
    })
}

struct Classified { title: &'static str, full_input: String, rule: Option<SessionRule>, rule_label: &'static str }

fn classify(tool: &str, input: &Value, work_dirs: &[PathBuf], secrets: &[String]) -> Classified {
    let base = work_dirs.first().map(PathBuf::as_path);
    let item = |title, full_input, rule, rule_label| Classified { title, full_input, rule, rule_label };
    match tool {
        "Bash" => {
            let cmd = s(&input["command"]);
            let rule = (!has_shell_metachar(&cmd) && !cmd.trim().is_empty()).then(|| SessionRule::Bash(cmd.clone()));
            item("运行命令", cmd, rule, "本次对话允许此命令")
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let path = resolve_path(first_str(input, &["file_path", "notebook_path"]).unwrap_or(""), base);
            let ok = work_dirs.iter().any(|d| path.starts_with(d)) && !is_secret_path(&path, secrets);
            item("修改文件", path.to_string_lossy().into_owned(), ok.then_some(SessionRule::EditInRepo), "本次对话允许修改仓库内文件")
        }
        "Read" | "Glob" | "Grep" => {
            let mut full = resolve_path(first_str(input, &["file_path", "path"]).unwrap_or(""), base).to_string_lossy().into_owned();
            let pattern = s(&input["pattern"]);
            if tool != "Read" && !pattern.is_empty() { full = format!("{full}  ({pattern})"); }
            item("读取文件", full, None, "")
        }
        "WebFetch" => {
            let url = s(&input["url"]);
            let host = url_host(&url);
            item("访问网页", url, (!host.is_empty()).then_some(SessionRule::WebHost(host)), "本次对话允许此网站")
        }
        "WebSearch" => item("联网搜索", s(&input["query"]), Some(SessionRule::WebSearch), "本次对话允许联网搜索"),
        "AskUserQuestion" => item("需要你的选择", String::new(), None, ""),
        other => item("调用工具", format!("{other} {}", serde_json::to_string(input).unwrap_or_default()), None, ""),
    }
}

impl Broker {
    pub fn new(timeout: Duration) -> Self { Self { state: Mutex::new(State::default()), cv: Condvar::new(), timeout } }

    #[cfg(test)]
    pub(crate) fn register_run(self: &Arc<Self>, session: &str, sink: Option<Arc<dyn ChatEventSink>>, work_dirs: &[PathBuf], secrets: &[String]) -> RunGuard {
        self.register_run_with_cancel(session, sink, work_dirs, secrets, None)
    }

    pub fn register_run_with_cancel(
        self: &Arc<Self>, session: &str, sink: Option<Arc<dyn ChatEventSink>>,
        work_dirs: &[PathBuf], secrets: &[String], cancel: Option<Arc<AtomicBool>>,
    ) -> RunGuard {
        let nonce = random_hex();
        let work_dirs = work_dirs.iter().map(|d| crate::base::util::canonicalize(d).unwrap_or_else(|_| d.clone())).collect();
        self.state.lock().unwrap().runs.insert(
            nonce.clone(),
            Run { session: session.into(), sink, work_dirs, secrets: secrets.to_vec(), seen_tool_use: HashSet::new(), cancel, remote: None },
        );
        RunGuard { broker: self.clone(), nonce }
    }

    /// A tool call of this chat session is waiting for the owner's decision.
    pub fn has_pending(&self, session: &str) -> bool {
        self.state.lock().unwrap().pending.values().any(|p| p.session == session && p.decision.is_none())
    }

    /// Every announced tool call of `root` that waits for the owner, oldest first, with the time it has left.
    pub fn list_pending(&self, root: &Path) -> Value {
        let st = self.state.lock().unwrap();
        let mut waiting: Vec<(&Pending, &str)> = st.pending.values().filter(|p| p.decision.is_none() && p.since.elapsed() < self.timeout)
            .filter_map(|p| st.runs.get(&p.nonce)?.remote.as_ref().filter(|(r, _)| r == root).map(|(_, domain)| (p, domain.as_str()))).collect();
        waiting.sort_by_key(|(p, _)| p.since);
        waiting.into_iter().map(|(p, domain)| {
            let mut row = p.shown.clone();
            (row["session_id"], row["domain"]) = (json!(p.session), json!(domain));
            row["expires_in_seconds"] = json!(self.timeout.saturating_sub(p.since.elapsed()).as_secs());
            row
        }).collect()
    }

    pub fn end_run(&self, nonce: &str) {
        self.state.lock().unwrap().runs.remove(nonce);
        self.cv.notify_all();
    }

    /// Expires a pending approval when the CLI cancels the underlying `can_use_tool` control request.
    pub fn cancel_tool_use(&self, nonce: &str, tool_use_id: &str) {
        if nonce.is_empty() || tool_use_id.is_empty() { return; }
        let mut st = self.state.lock().unwrap();
        let mut changed = false;
        for p in st.pending.values_mut() {
            if p.nonce == nonce && p.tool_use_id == tool_use_id && p.decision.is_none() {
                p.cancelled = true;
                changed = true;
            }
        }
        drop(st);
        if changed { self.cv.notify_all(); }
    }

    pub fn request(&self, body: &Value) -> Value {
        let req: RequestBody = serde_json::from_value(body.clone()).unwrap_or_default();
        let (nonce, session, tool) = (req.nonce.unwrap_or_default(), req.session.unwrap_or_default(), req.tool_name.unwrap_or_default());
        let input = if req.input.is_object() { req.input } else { json!({}) };
        let tool_use_id = req.tool_use_id.unwrap_or_default().trim().to_string();

        let mut st = self.state.lock().unwrap();
        let Some(run) = st.runs.get_mut(&nonce) else { return deny("未知或已结束的对话运行") };
        if run.session != session { return deny("会话不匹配"); }
        if tool_use_id.is_empty() || !run.seen_tool_use.insert(tool_use_id.clone()) { return deny("重复或无效的工具调用 ID"); }
        let c = classify(&tool, &input, &run.work_dirs, &run.secrets);
        let (sink, cancel, remote) = (run.sink.clone(), run.cancel.clone(), run.remote.clone());
        if c.rule.as_ref().is_some_and(|rule| st.rules.get(&session).is_some_and(|r| r.contains(rule))) {
            return allow(&input);
        }
        let Some(sink) = sink else { return deny(NON_INTERACTIVE_MESSAGE) };
        let request_id = random_hex();
        let mut shown = json!({
            "request_id": request_id, "tool": tool, "title": c.title, "full_input": c.full_input,
            "allow_session_available": c.rule.is_some(), "allow_session_label": c.rule_label, "expires_in_seconds": self.timeout.as_secs(),
        });
        let is_ask_question = tool == "AskUserQuestion" && input["questions"].as_array().is_some_and(|a| !a.is_empty());
        if is_ask_question {
            shown["kind"] = json!("ask_user_question");
            shown["questions"] = input["questions"].clone();
        }
        st.pending.insert(request_id.clone(), Pending {
            nonce: nonce.clone(), session: session.clone(), tool_use_id, is_ask_question,
            allow_session_available: c.rule.is_some(), cancelled: false,
            decision: None, answers: None, shown: shown.clone(), since: Instant::now(),
        });
        drop(st);

        let sent = sink.send("permission_request", shown);
        if let Some((root, domain)) = &remote { attention::emit(root, Event::new("chat_permission", domain, &request_id).in_session(&session)); }
        let (started, mut st) = (Instant::now(), self.state.lock().unwrap());
        let outcome = loop {
            if !sent { break Err("对话连接已断开"); }
            if let Some(p) = st.pending.get(&request_id) {
                if let Some(d) = p.decision { break Ok(d); }
                if p.cancelled { break Err("工具调用已取消"); }
            }
            if !st.runs.contains_key(&nonce) { break Err("对话已结束"); }
            if cancel.as_ref().is_some_and(|f| f.load(Ordering::Relaxed)) { break Err("主人已停止本次对话"); }
            let elapsed = started.elapsed();
            if elapsed >= self.timeout { break Err("超时未审批，已自动拒绝"); }
            st = self.cv.wait_timeout(st, (self.timeout - elapsed).min(Duration::from_millis(500))).unwrap().0;
        };
        let answers = st.pending.remove(&request_id).and_then(|p| p.answers);
        if outcome == Ok(Decision::AllowSession) && let Some(rule) = c.rule {
            let rules = st.rules.entry(session.clone()).or_default();
            if !rules.contains(&rule) { rules.push(rule); }
        }
        drop(st);
        let (status, answer) = match outcome {
            Ok(Decision::Deny) => {
                let msg = if is_ask_question { "主人跳过了此问题" } else { "主人拒绝了此操作" };
                ("deny", deny(msg))
            }
            Ok(d) => {
                let mut updated = input.clone();
                if is_ask_question && let Some(ans) = answers.filter(Value::is_object) && let Some(obj) = updated.as_object_mut() {
                    obj.insert("answers".into(), ans);
                }
                (d.as_str(), allow(&updated))
            }
            Err(reason) => ("expired", deny(reason)),
        };
        sink.send("permission_resolved", json!({"request_id": request_id, "decision": status}));
        if let Some((root, domain)) = &remote { attention::emit(root, Event::resolved("chat_permission", domain, &request_id).in_session(&session)); }
        answer
    }

    pub fn decide(&self, body: &Value) -> (u16, Value) {
        let err = |code, msg| (code, json!({"ok": false, "error": msg}));
        let req: DecideBody = serde_json::from_value(body.clone()).unwrap_or_default();
        let (session, request_id) = (req.session_id.unwrap_or_default(), req.request_id.unwrap_or_default());
        let Some(decision) = Decision::parse(&req.decision.unwrap_or_default()) else { return err(400, "decision 必须为 allow_once / allow_session / deny") };
        let mut guard = self.state.lock().unwrap();
        let st = &mut *guard;
        let Some(p) = st.pending.get_mut(&request_id) else { return err(404, "审批请求不存在或已处理") };
        if p.session != session || !st.runs.contains_key(&p.nonce) { return err(403, "会话不匹配或对话已结束"); }
        if p.decision.is_some() { return err(409, "该审批请求已处理"); }
        if decision == Decision::AllowSession && !p.allow_session_available { return err(400, "该操作不支持「本次对话允许」"); }
        if p.is_ask_question && decision == Decision::AllowOnce {
            let has_answers = req.answers.as_ref().and_then(Value::as_object).is_some_and(|m| !m.is_empty());
            if !has_answers { return err(400, "请先选择或填写回答后再提交"); }
        }
        p.decision = Some(decision);
        p.answers = req.answers.filter(Value::is_object);
        drop(guard);
        self.cv.notify_all();
        (200, json!({"ok": true, "request_id": request_id, "decision": decision.as_str()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct TestSink { events: Mutex<Vec<(String, Value)>>, closed: AtomicBool }
    impl ChatEventSink for TestSink {
        fn send(&self, event: &str, payload: Value) -> bool { self.events.lock().unwrap().push((event.into(), payload)); !self.closed.load(Ordering::SeqCst) }
        fn is_closed(&self) -> bool { self.closed.load(Ordering::SeqCst) }
        fn permission_url(&self) -> Option<String> { Some("http://127.0.0.1:1/api/chat/permission/request".into()) }
    }

    fn secrets() -> Vec<String> { crate::engines::brain::providers::CHAT_SECRET_PATHS.iter().map(|p| (*p).into()).collect() }
    fn req(nonce: &str, tool: &str, input: Value, id: &str) -> Value { json!({"nonce": nonce, "session": "s1", "tool_name": tool, "input": input, "tool_use_id": id}) }
    fn has_resolved(sink: &TestSink, d: &str) -> bool { sink.events.lock().unwrap().iter().any(|(e, v)| e == "permission_resolved" && v["decision"] == d) }

    fn setup(timeout_ms: u64) -> (Arc<Broker>, Arc<TestSink>, RunGuard, tempfile::TempDir) {
        let (dir, broker, sink) = (tempfile::tempdir().unwrap(), Arc::new(Broker::new(Duration::from_millis(timeout_ms))), Arc::new(TestSink::default()));
        let guard = broker.register_run("s1", Some(sink.clone() as Arc<dyn ChatEventSink>), &[dir.path().to_path_buf()], &secrets());
        (broker, sink, guard, dir)
    }

    fn wait_request(sink: &TestSink, from: usize) -> Value {
        for _ in 0..200 {
            if let Some((_, v)) = sink.events.lock().unwrap()[from..].iter().find(|(e, _)| e == "permission_request") { return v.clone(); }
            std::thread::sleep(Duration::from_millis(10));
        }
        Value::Null
    }

    fn ask(broker: &Arc<Broker>, sink: &Arc<TestSink>, body: Value, decision: Option<&str>) -> (Value, Value) {
        let (before, b) = (sink.events.lock().unwrap().len(), broker.clone());
        let h = std::thread::spawn(move || b.request(&body));
        let ev = wait_request(sink, before);
        if let Some(d) = decision {
            let (code, out) = broker.decide(&json!({"session_id": "s1", "request_id": ev["request_id"], "decision": d}));
            assert_eq!(code, 200, "{out}");
        }
        (h.join().unwrap(), ev)
    }

    fn spawn_then(broker: &Arc<Broker>, body: Value, trigger: impl FnOnce()) -> Value {
        let b = broker.clone();
        let h = std::thread::spawn(move || b.request(&body));
        std::thread::sleep(Duration::from_millis(80));
        trigger();
        h.join().unwrap()
    }

    #[test]
    fn unknown_nonce_duplicates_and_single_use_ids_are_rejected() {
        let (broker, sink, guard, _dir) = setup(2000);
        assert_eq!(broker.request(&req("bogus", "Bash", json!({"command": "ls"}), "t1"))["behavior"], "deny");
        let mut wrong = req(&guard.nonce, "Bash", json!({"command": "ls"}), "t0");
        wrong["session"] = json!("other");
        assert_eq!(broker.request(&wrong)["behavior"], "deny");

        let (out, ev) = ask(&broker, &sink, req(&guard.nonce, "Bash", json!({"command": "git status"}), "t1"), Some("allow_once"));
        assert_eq!((&out["behavior"], &out["updatedInput"]["command"], &ev["full_input"], &ev["title"]), (&json!("allow"), &json!("git status"), &json!("git status"), &json!("运行命令")));
        assert_eq!(broker.decide(&json!({"session_id": "s1", "request_id": ev["request_id"], "decision": "allow_once"})).0, 404);
        assert_eq!(broker.request(&req(&guard.nonce, "Bash", json!({"command": "git status"}), "t1"))["behavior"], "deny");
        assert!(has_resolved(&sink, "allow_once"));
    }

    #[test]
    fn session_rules_follow_the_safety_limits() {
        let (broker, sink, guard, dir) = setup(2000);
        let n = guard.nonce.clone();
        let (out, ev) = ask(&broker, &sink, req(&n, "Bash", json!({"command": "cargo test"}), "a1"), Some("allow_session"));
        assert_eq!((&out["behavior"], &ev["allow_session_available"]), (&json!("allow"), &json!(true)));
        assert_eq!(broker.request(&req(&n, "Bash", json!({"command": "cargo test"}), "a2"))["behavior"], "allow");
        assert_eq!(ask(&broker, &sink, req(&n, "Bash", json!({"command": "cargo test --release"}), "a3"), Some("deny")).0["behavior"], "deny");
        let (out, ev) = ask(&broker, &sink, req(&n, "Bash", json!({"command": "cargo test; rm -rf x"}), "a4"), Some("allow_once"));
        assert_eq!((&out["behavior"], &ev["allow_session_available"]), (&json!("allow"), &json!(false)));
        let (before, b, body) = (sink.events.lock().unwrap().len(), broker.clone(), req(&n, "Bash", json!({"command": "echo $(id)"}), "a5"));
        let h = std::thread::spawn(move || b.request(&body));
        let rid = wait_request(&sink, before)["request_id"].clone();
        assert_eq!(broker.decide(&json!({"session_id": "s1", "request_id": rid, "decision": "allow_session"})).0, 400);
        broker.decide(&json!({"session_id": "s1", "request_id": rid, "decision": "deny"}));
        h.join().unwrap();

        let (_, ev) = ask(&broker, &sink, req(&n, "Read", json!({"file_path": "~/.ssh/id_ed25519"}), "b1"), Some("allow_once"));
        assert_eq!((&ev["allow_session_available"], &ev["title"]), (&json!(false), &json!("读取文件")));
        assert_eq!(ask(&broker, &sink, req(&n, "Edit", json!({"file_path": dir.path().join("src/lib.rs")}), "c1"), Some("allow_session")).1["allow_session_available"], true);
        assert_eq!(broker.request(&req(&n, "Write", json!({"file_path": dir.path().join("b.txt")}), "c2"))["behavior"], "allow");
        for (tool, path, id) in [("Edit", dir.path().join(".env"), "c3"), ("Write", PathBuf::from("/tmp/zeno-outside.txt"), "c4")] {
            assert_eq!(ask(&broker, &sink, req(&n, tool, json!({"file_path": path}), id), Some("deny")).1["allow_session_available"], false);
        }

        assert_eq!(ask(&broker, &sink, req(&n, "WebFetch", json!({"url": "https://docs.example.com/a"}), "d1"), Some("allow_session")).1["allow_session_label"], "本次对话允许此网站");
        assert_eq!(broker.request(&req(&n, "WebFetch", json!({"url": "https://DOCS.example.com:443/b?q"}), "d2"))["behavior"], "allow");
        assert_eq!(ask(&broker, &sink, req(&n, "WebFetch", json!({"url": "https://evil.example.net/"}), "d3"), Some("deny")).0["behavior"], "deny");

        let other = broker.register_run("s2", Some(sink.clone() as Arc<dyn ChatEventSink>), &[], &[]);
        let mut body = req(&other.nonce, "Bash", json!({"command": "cargo test"}), "e1");
        body["session"] = json!("s2");
        assert_eq!(spawn_then(&broker, body, || drop(other))["behavior"], "deny");
    }

    #[test]
    fn timeout_run_end_disconnect_stop_and_non_interactive_deny() {
        let (broker, sink, guard, _dir) = setup(150);
        let (out, _) = ask(&broker, &sink, req(&guard.nonce, "WebSearch", json!({"query": "x"}), "t1"), None);
        assert!(out["behavior"] == "deny" && s(&out["message"]).contains("超时") && has_resolved(&sink, "expired"));

        let (broker, _s, guard, _dir) = setup(5000);
        let out = spawn_then(&broker, req(&guard.nonce, "Bash", json!({"command": "ls"}), "t2"), || drop(guard));
        assert!(out["behavior"] == "deny" && s(&out["message"]).contains("已结束"));

        // A closed sink (browser gone) no longer aborts the request: it waits for a decision from a reattached console.
        let (broker, sink2, guard, _dir) = setup(5000);
        let (before, b, body) = (sink2.events.lock().unwrap().len(), broker.clone(), req(&guard.nonce, "Bash", json!({"command": "ls"}), "t3"));
        let h = std::thread::spawn(move || b.request(&body));
        let rid = wait_request(&sink2, before)["request_id"].clone();
        sink2.closed.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(600));
        assert!(broker.has_pending("s1"), "still waiting after the disconnect");
        assert_eq!(broker.decide(&json!({"session_id": "s1", "request_id": rid, "decision": "allow_once"})).0, 200);
        assert_eq!(h.join().unwrap()["behavior"], "allow");

        let broker = Arc::new(Broker::new(Duration::from_secs(5)));
        let quiet = broker.register_run("s1", None, &[], &[]);
        let out = broker.request(&req(&quiet.nonce, "Bash", json!({"command": "ls"}), "t4"));
        assert_eq!((&out["behavior"], &out["message"]), (&json!("deny"), &json!(NON_INTERACTIVE_MESSAGE)));

        let (broker, sink, cancel) = (Arc::new(Broker::new(Duration::from_secs(60))), Arc::new(TestSink::default()), Arc::new(AtomicBool::new(false)));
        let guard = broker.register_run_with_cancel("s1", Some(sink.clone() as Arc<dyn ChatEventSink>), &[], &[], Some(cancel.clone()));
        let started = Instant::now();
        let out = spawn_then(&broker, req(&guard.nonce, "Bash", json!({"command": "ls"}), "t1"), || cancel.store(true, Ordering::SeqCst));
        assert!(out["behavior"] == "deny" && s(&out["message"]).contains("停止") && started.elapsed() < Duration::from_secs(3) && has_resolved(&sink, "expired"));
    }

    #[test]
    fn helpers_detect_metachars_hosts_and_secrets() {
        for bad in ["a;b", "a | b", "a && b", "echo $(x)", "a > f", "a < f", "`x`", "a\nb", "$HOME"] { assert!(has_shell_metachar(bad), "{bad}"); }
        assert!(!has_shell_metachar("git log --oneline -n 5"));
        assert_eq!(url_host("https://user@Docs.Example.com:8443/x"), "docs.example.com");
        let (pats, home) = (secrets(), crate::base::util::expand("~"));
        for (path, want) in [(home.join(".ssh/id_rsa"), true), (PathBuf::from("/w/repo/.env.local"), true), (PathBuf::from("/w/repo/sub/.netrc"), true), (PathBuf::from("/w/repo/src/env.rs"), false)] {
            assert_eq!(is_secret_path(&path, &pats), want, "{path:?}");
        }
    }

    #[test]
    fn ask_user_question_and_cancel_tool_use_round_trip() {
        let (broker, sink, guard, _dir) = setup(2000);
        let q_input = json!({
            "questions": [{
                "question": "Pick DB",
                "options": [{"label": "SQLite"}, {"label": "Postgres"}],
                "multiSelect": false
            }]
        });
        let (before, b) = (sink.events.lock().unwrap().len(), broker.clone());
        let body = req(&guard.nonce, "AskUserQuestion", q_input, "q1");
        let h = std::thread::spawn(move || b.request(&body));
        let ev = wait_request(&sink, before);
        assert_eq!((&ev["kind"], &ev["questions"][0]["question"]), (&json!("ask_user_question"), &json!("Pick DB")));
        // Bare allow_once without answers (e.g. from older mobile client) is rejected.
        assert_eq!(broker.decide(&json!({"session_id": "s1", "request_id": ev["request_id"], "decision": "allow_once"})).0, 400);
        let (code, _) = broker.decide(&json!({
            "session_id": "s1", "request_id": ev["request_id"], "decision": "allow_once",
            "answers": {"Pick DB": "SQLite"},
        }));
        assert_eq!(code, 200);
        let out = h.join().unwrap();
        assert_eq!((&out["behavior"], &out["updatedInput"]["answers"]["Pick DB"]), (&json!("allow"), &json!("SQLite")));

        let (before, b) = (sink.events.lock().unwrap().len(), broker.clone());
        let body = req(&guard.nonce, "Bash", json!({"command": "ls"}), "c1");
        let h = std::thread::spawn(move || b.request(&body));
        let _ev = wait_request(&sink, before);
        broker.cancel_tool_use(&guard.nonce, "c1");
        let out = h.join().unwrap();
        assert!(out["behavior"] == "deny" && s(&out["message"]).contains("取消") && has_resolved(&sink, "expired"));
    }
}
