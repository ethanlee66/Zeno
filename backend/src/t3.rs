//! Official T3 Code CLI (`t3`) executor for starting, inspecting, and opening coding threads.
//! Only invoked after explicit user approval through `proposals.rs`.
use crate::{
    api::Http, brain::providers, events::redact, runtime,
    util::{self, Result, expand, first_str, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

const T3_STRIP_ENV: &[&str] = &[
    "ELECTRON_RUN_AS_NODE", "CLAUDECODE", "GEMINI_HOME", "CODEX_THREAD_ID",
    "CLAUDE_CODE_*", "ANTIGRAVITY_*", "AGY_*", "CODEX_SANDBOX*", "T3_ACP_*",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StartThreadRequest {
    pub repo_path: String,
    pub project_title: Option<String>,
    pub title: String,
    pub prompt: String,
    pub use_worktree: bool,
    pub base_ref: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub model_options: BTreeMap<String, String>,
    pub open_app: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartThreadResult {
    pub thread_id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub link: Option<String>,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub app_opened: bool,
    pub raw: Value,
}

fn trim_opt(raw: Option<&str>) -> Option<&str> { raw.map(str::trim).filter(|v| !v.is_empty()) }
fn push_flag(args: &mut Vec<String>, flag: &str, val: Option<&str>) {
    if let Some(v) = trim_opt(val) { args.extend([flag.into(), v.into()]); }
}
fn err_detail(out: &runtime::Output) -> &str {
    if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() }
}
fn base_dir_arg(root: &Path) -> Option<String> {
    trim_opt(Some(&s(&runtime::config(root)["t3_base_dir"]))).map(|v| expand(v).to_string_lossy().into_owned())
}
fn base_args(root: &Path, head: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = head.iter().map(|s| (*s).into()).collect();
    push_flag(&mut args, "--base-dir", base_dir_arg(root).as_deref());
    args
}
fn run_t3(root: &Path, sub_args: &[String], timeout: f64, stdin: Option<&str>) -> Result<runtime::Output> {
    let mut args = vec![find_t3_bin(root)?.to_string_lossy().into_owned()];
    args.extend_from_slice(sub_args);
    Ok(runtime::run_with_env(root, &args, timeout, None, stdin, &BTreeMap::new(), T3_STRIP_ENV))
}
fn run_t3_ok(root: &Path, args: &[String], timeout: f64, label: &str, max_err: usize) -> Result<runtime::Output> {
    let out = run_t3(root, args, timeout, None)?;
    if out.code != 0 { return Err(format!("{label}：{}", redact(err_detail(&out), max_err))); }
    Ok(out)
}

pub fn find_t3_bin(root: &Path) -> Result<PathBuf> {
    let configured = s(&runtime::config(root)["t3_bin"]);
    if let Some(raw) = trim_opt(Some(&configured)) {
        let p = expand(raw);
        return if p.is_file() { Ok(p) } else { Err(format!("config/runtime.json 配置的 t3_bin 不存在：{}", p.display())) };
    }
    runtime::cli_search_paths(root).into_iter().map(|d| d.join("t3")).find(|p| p.is_file()).ok_or_else(|| {
        "未找到 t3 CLI（已检查 PATH 与 ~/.local/bin/t3），请先安装 T3 Code CLI 或在 config/runtime.json 配置 t3_bin".into()
    })
}

fn check_token(raw: &str, min: usize, max: usize, ok: impl Fn(u8) -> bool) -> bool {
    let t = raw.trim();
    t.len() >= min && t.len() <= max && !t.starts_with('-') && t.bytes().all(ok)
}
pub fn valid_thread_id(id: &str) -> bool { check_token(id, 4, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':')) }
pub fn valid_git_ref(raw: &str) -> bool {
    let t = raw.trim();
    check_token(t, 1, 120, |b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
        && !t.starts_with('/') && !t.ends_with('/') && !t.contains("..") && !t.contains("//")
}
pub fn valid_model_token(raw: &str) -> bool {
    check_token(raw, 1, 128, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'[' | b']'))
}
pub fn valid_option_token(raw: &str) -> bool { check_token(raw, 1, 64, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) }

fn parse_json_output(stdout: &str) -> Option<Value> {
    let t = stdout.trim();
    if t.is_empty() { return None; }
    serde_json::from_str(t).ok().or_else(|| t.lines().rev().map(str::trim).find_map(|l| {
        ((l.starts_with('{') && l.ends_with('}')) || (l.starts_with('[') && l.ends_with(']')))
            .then(|| serde_json::from_str(l).ok()).flatten()
    }))
}
fn looks_like_unregistered_project(stderr: &str, stdout: &str) -> bool {
    let c = format!("{stderr}\n{stdout}").to_lowercase();
    ["not a project", "project not found", "no project", "add the project", "t3 project add", "unknown project"]
        .iter().any(|p| c.contains(p))
}
fn build_start_args(root: &Path, req: &StartThreadRequest, effective_base: Option<&str>) -> Vec<String> {
    let mut args = base_args(root, &["thread", "start"]);
    push_flag(&mut args, "--title", Some(&req.title));
    if req.use_worktree {
        push_flag(&mut args, "--worktree", effective_base);
        push_flag(&mut args, "--branch", req.branch.as_deref());
    }
    if let Some(m) = trim_opt(req.model.as_deref()) {
        let has_prov = trim_opt(req.provider.as_deref()).is_some();
        if has_prov { push_flag(&mut args, "--provider", req.provider.as_deref()); }
        push_flag(&mut args, "--model", Some(m));
        if has_prov {
            for (k, v) in &req.model_options {
                if valid_option_token(k.trim()) && valid_option_token(v.trim()) {
                    args.extend(["--option".into(), format!("{}={}", k.trim(), v.trim())]);
                }
            }
        }
    }
    args.extend(["--json".into(), req.repo_path.clone(), "-".into()]);
    args
}

pub fn register_project(root: &Path, repo_path: &str, title: Option<&str>) -> Result<()> {
    let mut args = base_args(root, &["project", "add"]);
    push_flag(&mut args, "--title", title);
    args.push(repo_path.into());
    run_t3_ok(root, &args, 15.0, "t3 project add 失败", 240).map(|_| ())
}
pub fn open_in_app(root: &Path, repo_path: &str) -> Result<Value> {
    let mut args = base_args(root, &["app"]);
    args.push(repo_path.into());
    run_t3_ok(root, &args, 10.0, "打开 T3 Code 桌面端失败", 240)?;
    Ok(json!({"ok": true, "repo_path": repo_path}))
}
fn pick_field(root: &Value, keys: &[&str]) -> Option<String> {
    first_str(root, keys).or_else(|| first_str(&root["thread"], keys)).map(str::to_string)
}

pub fn start_thread(root: &Path, req: &StartThreadRequest) -> Result<StartThreadResult> {
    let clean_prompt = providers::redact_secrets(req.prompt.trim());
    if clean_prompt.is_empty() { return Err("任务 Prompt 不能为空".into()); }
    let effective_base = req.use_worktree.then(|| {
        let base = trim_opt(req.base_ref.as_deref()).unwrap_or("HEAD");
        if !valid_git_ref(base) { return Err(format!("基线分支名格式无效：{base}")); }
        if let Some(br) = trim_opt(req.branch.as_deref()).filter(|b| !valid_git_ref(b)) {
            return Err(format!("新分支名格式无效：{br}"));
        }
        Ok(base.to_string())
    }).transpose()?;
    for (kind, val) in [("provider", &req.provider), ("model", &req.model)] {
        if let Some(v) = trim_opt(val.as_deref()).filter(|v| !valid_model_token(v)) { return Err(format!("T3 {kind} 格式无效：{v}")); }
    }
    for (k, v) in &req.model_options {
        if !valid_option_token(k) || !valid_option_token(v) { return Err(format!("T3 模型参数格式无效：{k}={v}")); }
    }
    let args = build_start_args(root, req, effective_base.as_deref());
    let mut out = run_t3(root, &args, 25.0, Some(&clean_prompt))?;
    if out.code != 0 && looks_like_unregistered_project(&out.stderr, &out.stdout) {
        register_project(root, &req.repo_path, req.project_title.as_deref())?;
        out = run_t3(root, &args, 25.0, Some(&clean_prompt))?;
    }
    if out.code != 0 { return Err(format!("t3 thread start 失败（exit {}）：{}", out.code, redact(err_detail(&out), 320))); }

    let parsed = parse_json_output(&out.stdout).unwrap_or_else(|| json!({"raw_stdout": out.stdout.trim()}));
    let thread_id = pick_field(&parsed, &["threadId", "thread_id", "id"])
        .or_else(|| out.stdout.lines().map(str::trim).find(|l| valid_thread_id(l)).map(str::to_string))
        .ok_or_else(|| format!("t3 thread start 已返回成功但未解析到 thread_id：{}", redact(out.stdout.trim(), 200)))?;
    let opt_fb = |val: Option<&str>| trim_opt(val).map(str::to_string);
    let branch_out = first_str(&parsed, &["branch"]).map(str::to_string).or_else(|| opt_fb(req.branch.as_deref()));
    Ok(StartThreadResult {
        thread_id, project_id: pick_field(&parsed, &["projectId", "project_id"]),
        title: pick_field(&parsed, &["title"]).or_else(|| opt_fb(Some(&req.title))).unwrap_or_else(|| req.title.clone()),
        link: pick_field(&parsed, &["link", "url"]), worktree: effective_base,
        branch: req.use_worktree.then_some(branch_out).flatten(),
        provider: pick_field(&parsed, &["providerInstanceId", "provider"]).or_else(|| opt_fb(req.provider.as_deref())),
        model: pick_field(&parsed, &["model"]).or_else(|| opt_fb(req.model.as_deref())),
        app_opened: req.open_app && open_in_app(root, &req.repo_path).is_ok(), raw: parsed,
    })
}

pub fn thread_status(root: &Path, thread_id: &str, messages: usize) -> Result<Value> {
    thread_status_with_timeout(root, thread_id, messages, 15.0)
}
pub fn thread_status_with_timeout(root: &Path, thread_id: &str, messages: usize, timeout_secs: f64) -> Result<Value> {
    let tid = thread_id.trim();
    if !valid_thread_id(tid) { return Err("thread_id 格式无效".into()); }
    let mut args = base_args(root, &["thread", "show"]);
    args.extend(["--messages".into(), messages.clamp(1, 20).to_string(), "--json".into(), tid.into()]);
    let out = run_t3_ok(root, &args, timeout_secs, "读取 T3 会话状态失败", 260)?;
    Ok(parse_json_output(&out.stdout).unwrap_or_else(|| json!({"raw_stdout": out.stdout.trim()})))
}
pub(crate) fn build_send_args(root: &Path, thread_id: &str) -> Vec<String> {
    let mut args = base_args(root, &["thread", "send"]);
    args.extend(["--json".into(), thread_id.trim().into(), "-".into()]);
    args
}
/// Sends a follow-up message (via stdin) to an existing T3 thread — the owner-clicked coding-loop rework ticket.
/// Reuses the T3 env strip and a bounded timeout; the text is redacted before it leaves the process.
pub fn send_message(root: &Path, thread_id: &str, message: &str) -> Result<Value> {
    let tid = thread_id.trim();
    if !valid_thread_id(tid) { return Err("thread_id 格式无效".into()); }
    let clean = providers::redact_secrets(message.trim());
    if clean.is_empty() { return Err("消息内容不能为空".into()); }
    let out = run_t3(root, &build_send_args(root, tid), 25.0, Some(&clean))?;
    if out.code != 0 { return Err(format!("t3 thread send 失败（exit {}）：{}", out.code, redact(err_detail(&out), 320))); }
    Ok(parse_json_output(&out.stdout).unwrap_or_else(|| json!({"raw_stdout": redact(out.stdout.trim(), 200)})))
}

/// Fail-closed idle check before an automatic or owner follow-up: requires a parsed thread object with a status
/// or id (an unparseable / unexpected reply is an error, never "idle").
pub fn probe_idle(root: &Path, thread_id: &str) -> Result<bool> {
    let doc = thread_status_with_timeout(root, thread_id, 1, 6.0)?;
    let t = if doc["thread"].is_object() { &doc["thread"] } else { &doc };
    let known = ["status", "id", "threadId"].iter().any(|k| !s(&t[*k]).trim().is_empty());
    if !known { return Err("T3 返回的会话状态无法解析".into()); }
    Ok(!is_thread_active(&doc))
}

/// A follow-up (rework ticket / design approval) carrying `nonce` has been answered: the thread is idle and a
/// non-user message follows the user message that contains the nonce. If the nonce scrolled out of the fetched
/// window, an idle thread ≥ 10 minutes after `sent_at` counts as answered.
pub fn replied_after_nonce(t3_doc: &Value, nonce: &str, sent_at: &str) -> bool {
    if is_thread_active(t3_doc) || nonce.trim().is_empty() { return false; }
    let msgs: Vec<&Value> = t3_doc["messages"].as_array().or_else(|| t3_doc["thread"]["messages"].as_array()).into_iter().flatten().collect();
    let text = |m: &Value| first_str(m, &["text", "content", "summary"]).unwrap_or("").to_string();
    let is_user = |m: &Value| s(&m["role"]).trim().eq_ignore_ascii_case("user");
    match msgs.iter().rposition(|m| is_user(m) && text(m).contains(nonce)) {
        Some(i) => msgs[i + 1..].iter().any(|m| !is_user(m) && !text(m).trim().is_empty()),
        None => !msgs.is_empty() && chrono::DateTime::parse_from_rfc3339(sent_at)
            .is_ok_and(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_minutes() >= 10),
    }
}

/// Returns true when a `t3 thread show --json` payload represents a live, still-running session.
pub fn is_thread_active(t3_doc: &Value) -> bool {
    let t = if t3_doc["thread"].is_object() { &t3_doc["thread"] } else { t3_doc };
    !s(&t["activeRunId"]).trim().is_empty()
        || t["blockedOnThreadWait"] == true
        || t["pendingRequestCount"].as_u64().unwrap_or(0) > 0
        || matches!(
            s(&t["status"]).trim().to_ascii_lowercase().as_str(),
            "running" | "working" | "in_progress" | "executing" | "queued" | "pending" | "waiting" | "starting"
        )
}
fn userdata_dir(root: &Path) -> PathBuf {
    let resolve = |p: PathBuf| if p.join("settings.json").is_file() { p } else { p.join("userdata") };
    if let Some(base) = base_dir_arg(root) { return resolve(PathBuf::from(base)); }
    if let Some(raw) = std::env::var("T3CODE_HOME").ok().as_deref().and_then(|v| trim_opt(Some(v))) {
        return resolve(expand(raw));
    }
    expand("~/.t3/userdata")
}

#[derive(Clone, Debug, Serialize)]
struct T3ModelOptionDesc { id: String, label: String, values: Vec<String>, default: Option<String> }
#[derive(Clone, Debug, Serialize)]
struct T3ModelEntry { id: String, label: String, #[serde(skip_serializing_if = "Option::is_none")] option: Option<T3ModelOptionDesc> }
#[derive(Default, Deserialize)] #[serde(default, rename_all = "camelCase")]
struct T3Settings { default_model_selection: Option<ModelSel>, fallback_model_selection: Option<ModelSel>, project_settings_overrides: Option<BTreeMap<String, Value>>, provider_instances: Option<BTreeMap<String, ProviderInst>> }
#[derive(Default, Deserialize)] #[serde(default, rename_all = "camelCase")]
struct ModelSel { instance_id: Option<String>, model: Option<String>, options: Option<Vec<SelOpt>> }
#[derive(Default, Deserialize)] #[serde(default)]
struct SelOpt { id: Option<String>, value: Value }
#[derive(Default, Deserialize)] #[serde(default, rename_all = "camelCase")]
struct ProviderInst { enabled: Option<bool>, driver: Option<String>, display_name: Option<String>, config: Value }
#[derive(Default, Deserialize)] #[serde(default)]
struct OptDesc { #[serde(rename = "type")] kind: Option<String>, id: Option<String>, options: Option<Vec<OptChoice>> }
#[derive(Default, Deserialize)] #[serde(default, rename_all = "camelCase")]
struct OptChoice { id: Option<String>, is_default: Option<bool> }
#[derive(Default, Deserialize)] #[serde(default)]
struct ModelRow { id: Option<String>, slug: Option<String>, name: Option<String>, display_name: Option<String>, status: Option<String>, visibility: Option<String>, profile: Option<String> }

fn push_model(list: &mut Vec<T3ModelEntry>, id: &str, label: Option<&str>, option: Option<T3ModelOptionDesc>) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) { return; }
    let lbl = trim_opt(label);
    if let Some(existing) = list.iter_mut().find(|m| m.id == clean) {
        if let Some(l) = lbl.filter(|_| existing.label == existing.id) { existing.label = l.into(); }
        if existing.option.is_none() { existing.option = option; }
        return;
    }
    list.push(T3ModelEntry { id: clean.into(), label: lbl.unwrap_or(clean).into(), option });
}
fn default_option_for_driver(driver: &str, model_id: &str) -> Option<T3ModelOptionDesc> {
    const EFFORT: &[&str] = &["low", "medium", "high", "xhigh", "max"];
    let mk = |id: &str, label: &str, vals: &[&str], def: &str| T3ModelOptionDesc {
        id: id.into(), label: label.into(), values: vals.iter().map(|v| (*v).into()).collect(), default: Some(def.into()),
    };
    match driver {
        "codex" => Some(mk("reasoningEffort", "推理强度", EFFORT, "medium")),
        "claudeAgent" => Some(mk("effort", "推理强度", EFFORT, "medium")),
        "antigravity" if !model_id.to_ascii_lowercase().contains("orchestrator") => Some(mk("thought_level", "思考深度", &["low", "medium", "high", "xhigh"], "high")),
        _ => None,
    }
}
fn manifest_option_for_profile(mprov: &Value, profile: &str) -> Option<T3ModelOptionDesc> {
    let descs: Vec<OptDesc> = serde_json::from_value(mprov["profiles"][profile]["capabilities"]["optionDescriptors"].clone()).ok()?;
    for desc in descs {
        let id = trim_opt(desc.id.as_deref()).unwrap_or("");
        if desc.kind.as_deref() != Some("select") || !matches!(id, "effort" | "reasoningEffort" | "thought_level" | "reasoning_effort" | "thinking") { continue; }
        let (mut values, mut default) = (vec![], None);
        for opt in desc.options.iter().flatten() {
            if let Some(oid) = trim_opt(opt.id.as_deref()).filter(|o| valid_option_token(o)) {
                if opt.is_default == Some(true) { default = Some(oid.to_string()); }
                values.push(oid.to_string());
            }
        }
        if !values.is_empty() { return Some(T3ModelOptionDesc { id: id.into(), label: "推理强度".into(), values, default }); }
    }
    None
}

fn model_rows(v: &Value) -> Vec<ModelRow> { serde_json::from_value(v.clone()).unwrap_or_default() }
fn parse_launch_flag<'a>(args_str: &'a str, flag: &str) -> Option<&'a str> {
    args_str.split_whitespace().collect::<Vec<_>>().windows(2).find_map(|p| (p[0] == flag && !p[1].starts_with('-')).then_some(p[1]))
}
fn push_pi_models(out: &mut Vec<T3ModelEntry>, inst: &ProviderInst) {
    let args = first_str(&inst.config, &["launchArgs"]).unwrap_or("");
    if let (Some(p), Some(m)) = (parse_launch_flag(args, "--provider"), parse_launch_flag(args, "--model")) {
        push_model(out, &if m.contains('/') { m.into() } else { format!("{p}/{m}") }, Some(m), None);
    }
    if let Some(agent_dir) = parse_launch_flag(args, "--agent-dir") {
        for (prov_name, pv) in util::read_json(&expand(agent_dir).join("models.json"))["providers"].as_object().into_iter().flatten() {
            for m in model_rows(&pv["models"]) {
                if let Some(mid) = trim_opt(m.id.as_deref()) {
                    let slug = if mid.contains('/') { mid.into() } else { format!("{prov_name}/{mid}") };
                    push_model(out, &slug, Some(trim_opt(m.name.as_deref()).unwrap_or(mid)), None);
                }
            }
        }
    }
}
fn push_codex_cache_models(out: &mut Vec<T3ModelEntry>) {
    for m in model_rows(&util::read_json(&expand("~/.codex/models_cache.json"))["models"]) {
        if m.visibility.as_deref() == Some("list") && let Some(slug) = trim_opt(m.slug.as_deref()) {
            push_model(out, slug, Some(trim_opt(m.display_name.as_deref()).unwrap_or(slug)), default_option_for_driver("codex", slug));
        }
    }
}
fn read_selection(sel: Option<&ModelSel>) -> Option<(String, String, BTreeMap<String, String>)> {
    let sel = sel?;
    let (instance_id, model) = (trim_opt(sel.instance_id.as_deref())?, trim_opt(sel.model.as_deref())?);
    let mut options = BTreeMap::new();
    for item in sel.options.iter().flatten() {
        let (k, v) = (trim_opt(item.id.as_deref()).unwrap_or(""), s(&item.value));
        if valid_option_token(k) && valid_option_token(v.trim()) { options.insert(k.into(), v.trim().into()); }
    }
    Some((instance_id.into(), model.into(), options))
}

/// Discovers enabled T3 Code provider instances, their available models, and the default model selection
/// from local T3 Code userdata (`settings.json` + `model-manifest.json` + local provider caches).
pub fn list_models(root: &Path) -> Value {
    let ud = userdata_dir(root);
    let settings: T3Settings = util::read_typed(&ud.join("settings.json")).ok().flatten().unwrap_or_default();
    let manifest_root = util::read_json(&ud.join("model-manifest.json"));
    let manifest_providers = &manifest_root["manifest"]["providers"];

    let default_sel = read_selection(settings.default_model_selection.as_ref());
    let fallback_sel = read_selection(settings.fallback_model_selection.as_ref());
    let mut referenced: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (pid, mid, _) in [&default_sel, &fallback_sel].into_iter().flatten() {
        referenced.entry(pid.clone()).or_default().push(mid.clone());
    }
    for proj in settings.project_settings_overrides.iter().flatten().map(|(_, p)| p) {
        if let Some((pid, mid, _)) = read_selection(serde_json::from_value::<ModelSel>(proj["defaultModelSelection"].clone()).ok().as_ref()) {
            referenced.entry(pid).or_default().push(mid);
        }
    }
    for (pid, list) in runtime::config(root)["t3_models"].as_object().into_iter().flatten() {
        for item in list.as_array().into_iter().flatten() {
            if let Some(mid) = trim_opt(Some(&s(item))) { referenced.entry(pid.clone()).or_default().push(mid.into()); }
        }
    }

    let mut providers_out: Vec<Value> = vec![];
    for (instance_id, inst) in settings.provider_instances.into_iter().flatten() {
        let driver = trim_opt(inst.driver.as_deref()).unwrap_or(&instance_id).to_string();
        if inst.enabled == Some(false) || driver == "grok" { continue; }
        let label = trim_opt(inst.display_name.as_deref()).unwrap_or(match driver.as_str() {
            "claudeAgent" | "claude" => "Claude", "codex" => "Codex", "antigravity" => "Antigravity",
            "cursor" => "Grok Build", "opencode" => "OpenCode", "pi" => "Pi", "kiro" => "Kiro", _ => &instance_id,
        }).to_string();
        let mut models: Vec<T3ModelEntry> = vec![];
        for mid in referenced.get(&instance_id).into_iter().flatten() {
            push_model(&mut models, mid, None, default_option_for_driver(&driver, mid));
        }
        match driver.as_str() {
            "codex" => push_codex_cache_models(&mut models),
            "pi" => push_pi_models(&mut models, &inst),
            "antigravity" => for (slug, lbl) in [
                ("gemini-4-neon", "Gemini 4 Neon"), ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
                ("gemini-4-carbon", "Gemini 4 Carbon"), ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                ("claude-opus-5-5", "Claude Opus 5.5"), ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
            ] { push_model(&mut models, slug, Some(lbl), default_option_for_driver("antigravity", slug)); },
            "cursor" => push_model(&mut models, "default", Some("Auto"), None),
            _ => {}
        }
        let mprov = &manifest_providers[&driver];
        if mprov.is_object() {
            for m in model_rows(&mprov["models"]).into_iter().filter(|m| m.status.as_deref() == Some("current")) {
                let Some(slug) = trim_opt(m.slug.as_deref()) else { continue };
                let opt = m.profile.as_deref().and_then(|p| manifest_option_for_profile(mprov, p)).or_else(|| default_option_for_driver(&driver, slug));
                push_model(&mut models, slug, Some(trim_opt(m.name.as_deref()).unwrap_or(slug)), opt);
            }
        }
        providers_out.push(json!({"id": instance_id, "driver": driver, "label": label, "models": models}));
    }

    let def_provider = default_sel.as_ref().map(|d| d.0.as_str()).unwrap_or("");
    let rank = |id: &str| match id {
        x if !def_provider.is_empty() && x == def_provider => 0,
        "antigravity" => 1, "claudeAgent" => 2, "codex" => 3, "cursor" => 4, _ => 10,
    };
    providers_out.sort_by(|a, b| {
        let (ia, ib) = (s(&a["id"]), s(&b["id"]));
        rank(&ia).cmp(&rank(&ib)).then_with(|| ia.cmp(&ib))
    });
    json!({
        "ok": true, "t3_available": find_t3_bin(root).is_ok(),
        "default": default_sel.map(|(provider, model, options)| json!({"provider": provider, "model": model, "options": options})),
        "providers": providers_out,
    })
}

/// `GET /api/proposals/t3/models`: T3's models plus `task_defaults` — what a card of each task type gets when it
/// names no model (design task-sessions.md §16), so the console card can preview a re-resolution.
pub fn models_api(root: &Path) -> Result<Http> {
    let mut out = list_models(root);
    out["task_defaults"] = crate::task_models::preview(root, &out);
    Ok((200, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_refs_and_thread_ids() {
        assert!(valid_git_ref("origin/main") && valid_git_ref("zeno/fix-billing_1"));
        assert!(!valid_git_ref("-evil") && !valid_git_ref("a..b") && !valid_git_ref("feat name"));
        assert!(valid_thread_id("d3702c8b-bdbd-4762-8d32-5f46bd7294e9") && !valid_thread_id("--help"));
    }

    #[test]
    fn builds_worktree_start_args_cleanly() {
        let tmp = crate::util::test_root();
        let r = StartThreadRequest {
            repo_path: "/tmp/repo".into(), project_title: Some("repo".into()), title: "修复计费超时".into(),
            prompt: "hello".into(), use_worktree: true, base_ref: Some("origin/main".into()),
            branch: Some("zeno/fix-billing".into()), ..Default::default()
        };
        assert_eq!(
            build_start_args(tmp.path(), &r, Some("origin/main")),
            vec!["thread", "start", "--title", "修复计费超时", "--worktree", "origin/main", "--branch", "zeno/fix-billing", "--json", "/tmp/repo", "-"]
        );
    }

    #[test]
    fn builds_model_and_option_args_and_detects_active_threads() {
        let tmp = crate::util::test_root();
        let r = StartThreadRequest {
            repo_path: "/tmp/repo".into(), title: "Test".into(), prompt: "hello".into(),
            provider: Some("claudeAgent".into()), model: Some("claude-opus-5-5".into()),
            model_options: BTreeMap::from([("effort".into(), "high".into())]), ..Default::default()
        };
        assert_eq!(
            build_start_args(tmp.path(), &r, None),
            vec!["thread", "start", "--title", "Test", "--provider", "claudeAgent", "--model", "claude-opus-5-5", "--option", "effort=high", "--json", "/tmp/repo", "-"]
        );
        for (doc, exp) in [
            (json!({"thread": {"status": "running", "activeRunId": "run:1"}}), true),
            (json!({"thread": {"status": "completed", "activeRunId": "run:2"}}), true),
            (json!({"thread": {"status": "idle", "pendingRequestCount": 1}}), true),
            (json!({"thread": {"status": "completed", "activeRunId": null, "pendingRequestCount": 0}}), false),
            (json!({"thread": {"status": "failed", "activeRunId": null}}), false),
        ] { assert_eq!(is_thread_active(&doc), exp); }
    }

    #[test]
    fn send_message_pipes_redacted_text_via_stdin_and_validates_ids() {
        let tmp = crate::util::test_root();
        let r = tmp.path();
        let (cap_args, cap_in) = (r.join("args.txt"), r.join("stdin.txt"));
        let bin = crate::testkit::write_exec_script(r, "fake-t3-send.sh", &format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > '{}'\necho '{{\"ok\":true,\"messageId\":\"m1\"}}'\n", cap_args.display(), cap_in.display()));
        crate::util::write_json(&r.join("config/runtime.json"), &json!({"t3_bin": bin.to_string_lossy()})).unwrap();
        let out = send_message(r, "thr-12345678", "请修复 B1。token=sk-abcdefghijklmnopqrstuvwxyz0123").unwrap();
        assert_eq!(out["messageId"], "m1");
        assert_eq!(std::fs::read_to_string(&cap_args).unwrap(), "thread\nsend\n--json\nthr-12345678\n-\n");
        let sent = std::fs::read_to_string(&cap_in).unwrap();
        assert!(sent.contains("请修复 B1") && !sent.contains("abcdefghijklmnop"));
        assert!(send_message(r, "--help", "x").is_err() && send_message(r, "thr-12345678", "  ").is_err());
        let fail = crate::testkit::write_exec_script(r, "fake-t3-fail.sh", "#!/bin/sh\ncat >/dev/null\necho 'thread not found' >&2\nexit 4\n");
        crate::util::write_json(&r.join("config/runtime.json"), &json!({"t3_bin": fail.to_string_lossy()})).unwrap();
        assert!(send_message(r, "thr-12345678", "x").unwrap_err().contains("exit 4"));
    }
}
