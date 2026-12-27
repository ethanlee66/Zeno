//! T3 Code CLI (`t3`) adapter implementing the `zeno-runner-v1` external plugin protocol, for the program
//! `zeno-runner-t3`. The model list is read from files T3 Code keeps for itself: see docs/design/t3-runner.md.

use crate::{
    events::redact,
    runners::{
        DefaultModelSelection, ModelCatalog, ModelEntry, ModelOptionDesc, ModelProviderEntry,
        RunnerCapabilities, SessionMessage, SessionSnapshot, SessionState, StartSessionRequest,
        parse_json_output, trim_opt, valid_git_ref, valid_model_token, valid_option_token,
        valid_session_id,
    },
    runtime,
    util::{self, Result, expand, first_str, s},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn push_flag(args: &mut Vec<String>, flag: &str, val: Option<&str>) {
    if let Some(v) = trim_opt(val) {
        args.extend([flag.into(), v.into()]);
    }
}

fn err_detail(out: &runtime::Output) -> &str {
    if out.stderr.trim().is_empty() {
        out.stdout.trim()
    } else {
        out.stderr.trim()
    }
}

fn runner_cfg(cfg: &Value) -> &Value {
    &cfg["task_runner"]["runners"]["t3"]
}

fn base_dir_arg(root: &Path) -> Option<String> {
    let cfg = runtime::config(root);
    trim_opt(Some(&s(&runner_cfg(&cfg)["base_dir"]))).map(|v| expand(v).to_string_lossy().into_owned())
}

fn worktree_root(root: &Path) -> PathBuf {
    if let Some(base) = base_dir_arg(root) {
        return PathBuf::from(base).join("worktrees");
    }
    if let Some(raw) = std::env::var("T3CODE_HOME")
        .ok()
        .as_deref()
        .and_then(|v| trim_opt(Some(v)))
    {
        return expand(raw).join("worktrees");
    }
    expand("~/.t3/worktrees")
}

fn base_args(root: &Path, head: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = head.iter().map(|s| (*s).into()).collect();
    push_flag(&mut args, "--base-dir", base_dir_arg(root).as_deref());
    args
}

pub fn find_t3_bin(root: &Path) -> Result<PathBuf> {
    let cfg = runtime::config(root);
    if let Some(raw) = trim_opt(Some(&s(&runner_cfg(&cfg)["bin"]))) {
        let p = expand(raw);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(format!("配置的 T3 CLI 路径不存在：{}", p.display()))
        };
    }
    runtime::cli_search_paths(root)
        .into_iter()
        .map(|d| d.join("t3"))
        .find(|p| p.is_file())
        .ok_or_else(|| {
            "未找到 t3 CLI（已检查 PATH 与 ~/.local/bin/t3），请安装 T3 Code CLI 或在 config/runtime.json 的 task_runner.runners.t3.bin 配置路径".into()
        })
}

fn run_t3_for_domain(
    root: &Path,
    sub_args: &[String],
    timeout: f64,
    stdin: Option<&str>,
    domain: Option<&str>,
) -> Result<runtime::Output> {
    let mut args = vec![find_t3_bin(root)?.to_string_lossy().into_owned()];
    args.extend_from_slice(sub_args);
    let (extra_env, base_strip) = crate::runners::session_env_and_strip_for(root, domain, None, None);
    let mut strip: Vec<&str> = base_strip.to_vec();
    strip.push("T3_ACP_*");
    Ok(runtime::run_with_env(
        root,
        &args,
        timeout,
        None,
        stdin,
        &extra_env,
        &strip,
    ))
}

fn run_t3(
    root: &Path,
    sub_args: &[String],
    timeout: f64,
    stdin: Option<&str>,
) -> Result<runtime::Output> {
    run_t3_for_domain(root, sub_args, timeout, stdin, None)
}

fn run_t3_ok(
    root: &Path,
    args: &[String],
    timeout: f64,
    label: &str,
    max_err: usize,
) -> Result<runtime::Output> {
    let out = run_t3(root, args, timeout, None)?;
    if out.code != 0 {
        return Err(format!("{label}：{}", redact(err_detail(&out), max_err)));
    }
    Ok(out)
}

fn looks_like_unregistered_project(stderr: &str, stdout: &str) -> bool {
    let c = format!("{stderr}\n{stdout}").to_lowercase();
    [
        "not a project",
        "project not found",
        "no project",
        "add the project",
        "t3 project add",
        "unknown project",
    ]
    .iter()
    .any(|p| c.contains(p))
}

fn build_start_args(
    root: &Path,
    req: &StartSessionRequest,
    effective_base: Option<&str>,
) -> Vec<String> {
    let mut args = base_args(root, &["thread", "start"]);
    push_flag(&mut args, "--title", Some(&req.title));
    if req.use_worktree {
        push_flag(&mut args, "--worktree", effective_base);
        push_flag(&mut args, "--branch", req.branch.as_deref());
    }
    if let Some(m) = trim_opt(req.model.as_deref()) {
        let has_prov = trim_opt(req.provider.as_deref()).is_some();
        if has_prov {
            push_flag(&mut args, "--provider", req.provider.as_deref());
        }
        push_flag(&mut args, "--model", Some(m));
        if has_prov {
            for (k, v) in &req.model_options {
                if valid_option_token(k.trim()) && valid_option_token(v.trim()) {
                    args.extend(["--option".into(), format!("{}={}", k.trim(), v.trim())]);
                }
            }
        }
    }
    args.extend(["--json".into(), req.workspace_path.clone(), "-".into()]);
    args
}

fn register_project(root: &Path, repo_path: &str, title: Option<&str>) -> Result<()> {
    let mut args = base_args(root, &["project", "add"]);
    push_flag(&mut args, "--title", title);
    args.push(repo_path.into());
    run_t3_ok(root, &args, 15.0, "t3 project add 失败", 240).map(|_| ())
}

pub fn manifest(root: &Path) -> Value {
    let caps = RunnerCapabilities {
        id: "external:t3".into(),
        label: "T3 Code".into(),
        manages_worktree: true,
        supports_followup: true,
        supports_model_catalog: true,
        supports_open_external: true,
        worktree_root: Some(worktree_root(root)),
    };
    let mut val = serde_json::to_value(caps).unwrap_or_else(|_| json!({}));
    val["protocol"] = json!("zeno-runner-v1");
    val
}

pub fn open_in_app(root: &Path, workspace_path: &str) -> Result<Value> {
    let mut args = base_args(root, &["app"]);
    args.push(workspace_path.into());
    run_t3_ok(root, &args, 10.0, "打开 T3 Code 桌面端失败", 240)?;
    Ok(json!({"ok": true, "workspace_path": workspace_path}))
}

fn pick_field(root: &Value, keys: &[&str]) -> Option<String> {
    first_str(root, keys)
        .or_else(|| first_str(&root["thread"], keys))
        .map(str::to_string)
}

pub fn start(root: &Path, req: &StartSessionRequest) -> Result<Value> {
    let prompt = req.prompt.trim();
    if prompt.is_empty() {
        return Err("任务 Prompt 不能为空".into());
    }
    let effective_base = req
        .use_worktree
        .then(|| {
            let base = trim_opt(req.base_ref.as_deref()).unwrap_or("HEAD");
            if !valid_git_ref(base) {
                return Err(format!("基线分支名格式无效：{base}"));
            }
            if let Some(br) = trim_opt(req.branch.as_deref()).filter(|b| !valid_git_ref(b)) {
                return Err(format!("新分支名格式无效：{br}"));
            }
            Ok(base.to_string())
        })
        .transpose()?;
    for (kind, val) in [("provider", &req.provider), ("model", &req.model)] {
        if let Some(v) = trim_opt(val.as_deref()).filter(|v| !valid_model_token(v)) {
            return Err(format!("T3 {kind} 格式无效：{v}"));
        }
    }
    for (k, v) in &req.model_options {
        if !valid_option_token(k) || !valid_option_token(v) {
            return Err(format!("T3 模型参数格式无效：{k}={v}"));
        }
    }
    let args = build_start_args(root, req, effective_base.as_deref());
    let mut out = run_t3_for_domain(root, &args, 25.0, Some(prompt), req.domain.as_deref())?;
    if out.code != 0 && looks_like_unregistered_project(&out.stderr, &out.stdout) {
        register_project(root, &req.workspace_path, req.project_title.as_deref())?;
        out = run_t3_for_domain(root, &args, 25.0, Some(prompt), req.domain.as_deref())?;
    }
    if out.code != 0 {
        return Err(format!(
            "t3 thread start 失败（exit {}）：{}",
            out.code,
            redact(err_detail(&out), 320)
        ));
    }

    let parsed =
        parse_json_output(&out.stdout).unwrap_or_else(|| json!({"raw_stdout": out.stdout.trim()}));
    let session_id = pick_field(&parsed, &["threadId", "thread_id", "id"])
        .or_else(|| {
            out.stdout
                .lines()
                .map(str::trim)
                .find(|l| valid_session_id(l))
                .map(str::to_string)
        })
        .ok_or_else(|| {
            format!(
                "t3 thread start 已返回成功但未解析到 session_id：{}",
                redact(out.stdout.trim(), 200)
            )
        })?;
    let opt_fb = |val: Option<&str>| trim_opt(val).map(str::to_string);
    let branch_out = first_str(&parsed, &["branch"])
        .map(str::to_string)
        .or_else(|| opt_fb(req.branch.as_deref()));
    let worktree_path = pick_field(&parsed, &["worktreePath", "worktree_path"]);
    let app_opened = req.open_app && open_in_app(root, &req.workspace_path).is_ok();
    Ok(json!({
        "session_id": session_id,
        "project_id": pick_field(&parsed, &["projectId", "project_id"]),
        "title": pick_field(&parsed, &["title"]).or_else(|| opt_fb(Some(&req.title))).unwrap_or_else(|| req.title.clone()),
        "link": pick_field(&parsed, &["link", "url"]),
        "worktree_path": worktree_path,
        "base_ref": effective_base,
        "branch": req.use_worktree.then_some(branch_out).flatten(),
        "provider": pick_field(&parsed, &["providerInstanceId", "provider"]).or_else(|| opt_fb(req.provider.as_deref())),
        "model": pick_field(&parsed, &["model"]).or_else(|| opt_fb(req.model.as_deref())),
        "app_opened": app_opened,
    }))
}

pub fn is_thread_active(t3_doc: &Value) -> bool {
    let t = if t3_doc["thread"].is_object() {
        &t3_doc["thread"]
    } else {
        t3_doc
    };
    !s(&t["activeRunId"]).trim().is_empty()
        || t["blockedOnThreadWait"] == true
        || t["pendingRequestCount"].as_u64().unwrap_or(0) > 0
        || matches!(
            s(&t["status"]).trim().to_ascii_lowercase().as_str(),
            "running" | "working" | "in_progress" | "executing" | "queued" | "pending" | "waiting" | "starting"
        )
}

pub fn status(root: &Path, session_id: &str, messages: usize) -> Result<Value> {
    let tid = session_id.trim();
    if !valid_session_id(tid) {
        return Err("session_id 格式无效".into());
    }
    let mut args = base_args(root, &["thread", "show"]);
    args.extend([
        "--messages".into(),
        messages.clamp(1, 20).to_string(),
        "--json".into(),
        tid.into(),
    ]);
    let out = run_t3_ok(root, &args, 15.0, "读取 T3 会话状态失败", 260)?;
    let doc =
        parse_json_output(&out.stdout).ok_or_else(|| "T3 返回的会话状态无法解析为 JSON".to_string())?;
    let t = if doc["thread"].is_object() {
        &doc["thread"]
    } else {
        &doc
    };
    let known = ["status", "id", "threadId"]
        .iter()
        .any(|k| !s(&t[*k]).trim().is_empty());
    if !known {
        return Err("T3 返回的会话状态缺少状态字段".into());
    }
    let state = if is_thread_active(&doc) {
        SessionState::Running
    } else {
        match s(&t["status"]).trim().to_ascii_lowercase().as_str() {
            "failed" | "error" => SessionState::Failed,
            "cancelled" | "canceled" | "aborted" => SessionState::Cancelled,
            "completed" | "done" => SessionState::Completed,
            _ => SessionState::Idle,
        }
    };
    let raw_msgs = doc["messages"]
        .as_array()
        .or_else(|| t["messages"].as_array());
    let mut msgs = Vec::new();
    for m in raw_msgs.into_iter().flatten() {
        let role = first_str(m, &["role"]).unwrap_or("assistant").to_string();
        let text = first_str(m, &["text", "content", "summary"])
            .unwrap_or("")
            .to_string();
        msgs.push(SessionMessage { role, text, ..Default::default() });
    }
    let snap = SessionSnapshot {
        state,
        started_at: first_str(t, &["createdAt", "created_at", "startedAt", "started_at"]).map(str::to_string),
        updated_at: first_str(t, &["updatedAt", "updated_at"]).map(str::to_string),
        messages: msgs,
        link: first_str(t, &["link", "url"]).map(str::to_string),
        provider: first_str(t, &["providerInstanceId", "provider"]).map(str::to_string),
        model: first_str(t, &["model"]).map(str::to_string),
        branch: first_str(t, &["branch"]).map(str::to_string),
        worktree_path: first_str(t, &["worktreePath", "worktree_path"]).map(str::to_string),
        error: first_str(t, &["error", "lastError"]).map(str::to_string),
        progress: None,
    };
    serde_json::to_value(snap).map_err(|e| e.to_string())
}

pub fn send(root: &Path, session_id: &str, message: &str) -> Result<Value> {
    let tid = session_id.trim();
    if !valid_session_id(tid) {
        return Err("session_id 格式无效".into());
    }
    let msg = message.trim();
    if msg.is_empty() {
        return Err("消息内容不能为空".into());
    }
    let bound_domain = crate::proposals::list(root, None, None, Some(tid))
        .ok()
        .and_then(|v| v["proposals"].as_array().and_then(|arr| arr.first()).and_then(|p| p["domain"].as_str()).map(str::to_string));
    let mut args = base_args(root, &["thread", "send"]);
    args.extend(["--json".into(), tid.into(), "-".into()]);
    let out = run_t3_for_domain(root, &args, 25.0, Some(msg), bound_domain.as_deref())?;
    if out.code != 0 {
        return Err(format!(
            "t3 thread send 失败（exit {}）：{}",
            out.code,
            redact(err_detail(&out), 320)
        ));
    }
    Ok(parse_json_output(&out.stdout)
        .unwrap_or_else(|| json!({"ok": true, "raw_stdout": redact(out.stdout.trim(), 200)})))
}

fn userdata_dir(root: &Path) -> PathBuf {
    let resolve = |p: PathBuf| {
        if p.join("settings.json").is_file() {
            p
        } else {
            p.join("userdata")
        }
    };
    if let Some(base) = base_dir_arg(root) {
        return resolve(PathBuf::from(base));
    }
    if let Some(raw) = std::env::var("T3CODE_HOME")
        .ok()
        .as_deref()
        .and_then(|v| trim_opt(Some(v)))
    {
        return resolve(expand(raw));
    }
    expand("~/.t3/userdata")
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct T3Settings {
    default_model_selection: Option<ModelSel>,
    fallback_model_selection: Option<ModelSel>,
    project_settings_overrides: Option<BTreeMap<String, Value>>,
    provider_instances: Option<BTreeMap<String, ProviderInst>>,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ModelSel {
    instance_id: Option<String>,
    model: Option<String>,
    options: Option<Vec<SelOpt>>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct SelOpt {
    id: Option<String>,
    value: Value,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ProviderInst {
    enabled: Option<bool>,
    driver: Option<String>,
    display_name: Option<String>,
    config: Value,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct OptDesc {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    options: Option<Vec<OptChoice>>,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct OptChoice {
    id: Option<String>,
    is_default: Option<bool>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct ModelRow {
    id: Option<String>,
    slug: Option<String>,
    name: Option<String>,
    display_name: Option<String>,
    status: Option<String>,
    visibility: Option<String>,
    profile: Option<String>,
}

/// One provider instance's snapshot, as T3 saves it after asking the provider.
#[derive(Default, Deserialize)]
#[serde(default)]
struct InstanceCache {
    driver: String,
    models: Vec<CacheModel>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct CacheModel {
    slug: String,
    name: Option<String>,
    capabilities: Option<CacheCapabilities>,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CacheCapabilities {
    option_descriptors: Option<Vec<OptDesc>>,
}

/// Models T3 itself lists for an instance (`<base>/caches/<instance id>.json`); empty when the file is missing,
/// unreadable, or another driver's. `caches` sits next to `userdata`, or next to `settings.json` in a flat base dir.
fn cached_models(userdata: &Path, instance_id: &str, driver: &str) -> Vec<ModelEntry> {
    if instance_id.is_empty() || !instance_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return vec![];
    }
    let base = userdata.parent().filter(|_| userdata.ends_with("userdata")).unwrap_or(userdata);
    let file = base.join("caches").join(format!("{instance_id}.json"));
    let cache: InstanceCache = util::read_typed(&file).ok().flatten().unwrap_or_default();
    let mut out = vec![];
    for m in cache.models.into_iter().filter(|_| cache.driver == driver) {
        let descs = m.capabilities.and_then(|c| c.option_descriptors).unwrap_or_default();
        push_model(&mut out, &m.slug, m.name.as_deref(), effort_option(descs));
    }
    out
}

fn push_model(
    list: &mut Vec<ModelEntry>,
    id: &str,
    label: Option<&str>,
    option: Option<ModelOptionDesc>,
) {
    let clean = id.trim();
    if clean.is_empty() || !valid_model_token(clean) {
        return;
    }
    let lbl = trim_opt(label);
    if let Some(existing) = list.iter_mut().find(|m| m.id == clean) {
        if let Some(l) = lbl.filter(|_| existing.label == existing.id) {
            existing.label = l.into();
        }
        if existing.option.is_none() {
            existing.option = option;
        }
        return;
    }
    list.push(ModelEntry {
        id: clean.into(),
        label: lbl.unwrap_or(clean).into(),
        option,
    });
}

fn default_option_for_driver(driver: &str, model_id: &str) -> Option<ModelOptionDesc> {
    const EFFORT: &[&str] = &["low", "medium", "high", "xhigh", "max"];
    let mk = |id: &str, label: &str, vals: &[&str], def: &str| ModelOptionDesc {
        id: id.into(),
        label: label.into(),
        values: vals.iter().map(|v| (*v).into()).collect(),
        default: Some(def.into()),
    };
    match driver {
        "codex" => Some(mk("reasoningEffort", "推理强度", EFFORT, "medium")),
        "claudeAgent" => Some(mk("effort", "推理强度", EFFORT, "medium")),
        "antigravity" if !model_id.to_ascii_lowercase().contains("orchestrator") => Some(mk(
            "thought_level",
            "思考深度",
            &["low", "medium", "high", "xhigh"],
            "high",
        )),
        _ => None,
    }
}

fn manifest_option_for_profile(mprov: &Value, profile: &str) -> Option<ModelOptionDesc> {
    let descs: Vec<OptDesc> = serde_json::from_value(
        mprov["profiles"][profile]["capabilities"]["optionDescriptors"].clone(),
    )
    .ok()?;
    effort_option(descs)
}

/// The select descriptor that sets the reasoning effort; others (context window, fast mode …) are not offered.
fn effort_option(descs: Vec<OptDesc>) -> Option<ModelOptionDesc> {
    for desc in descs {
        let id = trim_opt(desc.id.as_deref()).unwrap_or("");
        if desc.kind.as_deref() != Some("select")
            || !matches!(
                id,
                "effort" | "reasoningEffort" | "reasoning_effort" | "reasoning" | "thought_level" | "thinking"
            )
        {
            continue;
        }
        let (mut values, mut default) = (vec![], None);
        for opt in desc.options.iter().flatten() {
            if let Some(oid) = trim_opt(opt.id.as_deref()).filter(|o| valid_option_token(o)) {
                if opt.is_default == Some(true) {
                    default = Some(oid.to_string());
                }
                values.push(oid.to_string());
            }
        }
        if !values.is_empty() {
            return Some(ModelOptionDesc {
                id: id.into(),
                label: "推理强度".into(),
                values,
                default,
            });
        }
    }
    None
}

fn model_rows(v: &Value) -> Vec<ModelRow> {
    serde_json::from_value(v.clone()).unwrap_or_default()
}
fn parse_launch_flag<'a>(args_str: &'a str, flag: &str) -> Option<&'a str> {
    args_str
        .split_whitespace()
        .collect::<Vec<_>>()
        .windows(2)
        .find_map(|p| (p[0] == flag && !p[1].starts_with('-')).then_some(p[1]))
}
fn push_pi_models(out: &mut Vec<ModelEntry>, inst: &ProviderInst) {
    let args = first_str(&inst.config, &["launchArgs"]).unwrap_or("");
    if let (Some(p), Some(m)) = (
        parse_launch_flag(args, "--provider"),
        parse_launch_flag(args, "--model"),
    ) {
        push_model(
            out,
            &if m.contains('/') {
                m.into()
            } else {
                format!("{p}/{m}")
            },
            Some(m),
            None,
        );
    }
    if let Some(agent_dir) = parse_launch_flag(args, "--agent-dir") {
        for (prov_name, pv) in util::read_json(&expand(agent_dir).join("models.json"))["providers"]
            .as_object()
            .into_iter()
            .flatten()
        {
            for m in model_rows(&pv["models"]) {
                if let Some(mid) = trim_opt(m.id.as_deref()) {
                    let slug = if mid.contains('/') {
                        mid.into()
                    } else {
                        format!("{prov_name}/{mid}")
                    };
                    push_model(out, &slug, Some(trim_opt(m.name.as_deref()).unwrap_or(mid)), None);
                }
            }
        }
    }
}
fn push_codex_cache_models(out: &mut Vec<ModelEntry>) {
    for m in model_rows(&util::read_json(&expand("~/.codex/models_cache.json"))["models"]) {
        if m.visibility.as_deref() == Some("list")
            && let Some(slug) = trim_opt(m.slug.as_deref())
        {
            push_model(
                out,
                slug,
                Some(trim_opt(m.display_name.as_deref()).unwrap_or(slug)),
                default_option_for_driver("codex", slug),
            );
        }
    }
}
fn read_selection(sel: Option<&ModelSel>) -> Option<DefaultModelSelection> {
    let sel = sel?;
    let (provider, model) = (
        trim_opt(sel.instance_id.as_deref())?,
        trim_opt(sel.model.as_deref())?,
    );
    let mut options = BTreeMap::new();
    for item in sel.options.iter().flatten() {
        let (k, v) = (trim_opt(item.id.as_deref()).unwrap_or(""), s(&item.value));
        if valid_option_token(k) && valid_option_token(v.trim()) {
            options.insert(k.into(), v.trim().into());
        }
    }
    Some(DefaultModelSelection {
        provider: provider.into(),
        model: model.into(),
        options,
    })
}

pub fn list_models(root: &Path) -> ModelCatalog {
    let ud = userdata_dir(root);
    let settings: T3Settings = util::read_typed(&ud.join("settings.json"))
        .ok()
        .flatten()
        .unwrap_or_default();
    let manifest_root = util::read_json(&ud.join("model-manifest.json"));
    let manifest_providers = &manifest_root["manifest"]["providers"];

    let default_sel = read_selection(settings.default_model_selection.as_ref());
    let fallback_sel = read_selection(settings.fallback_model_selection.as_ref());
    let mut referenced: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for sel in [&default_sel, &fallback_sel].into_iter().flatten() {
        referenced
            .entry(sel.provider.clone())
            .or_default()
            .push(sel.model.clone());
    }
    for proj in settings
        .project_settings_overrides
        .iter()
        .flatten()
        .map(|(_, p)| p)
    {
        if let Some(sel) = read_selection(
            serde_json::from_value::<ModelSel>(proj["defaultModelSelection"].clone())
                .ok()
                .as_ref(),
        ) {
            referenced
                .entry(sel.provider)
                .or_default()
                .push(sel.model);
        }
    }
    let cfg = runtime::config(root);
    for (pid, list) in runner_cfg(&cfg)["models"].as_object().into_iter().flatten() {
        for item in list.as_array().into_iter().flatten() {
            if let Some(mid) = trim_opt(Some(&s(item))) {
                referenced.entry(pid.clone()).or_default().push(mid.into());
            }
        }
    }

    let mut providers_out: Vec<ModelProviderEntry> = vec![];
    for (instance_id, inst) in settings.provider_instances.into_iter().flatten() {
        let driver = trim_opt(inst.driver.as_deref())
            .unwrap_or(&instance_id)
            .to_string();
        if inst.enabled == Some(false) || driver == "grok" {
            continue;
        }
        let label = trim_opt(inst.display_name.as_deref())
            .unwrap_or(match driver.as_str() {
                "claudeAgent" | "claude" => "Claude",
                "codex" => "Codex",
                "antigravity" => "Antigravity",
                "cursor" => "Grok Build",
                "opencode" => "OpenCode",
                "pi" => "Pi",
                "kiro" => "Kiro",
                _ => &instance_id,
            })
            .to_string();
        let cached = cached_models(&ud, &instance_id, &driver);
        let mut models: Vec<ModelEntry> = vec![];
        for mid in referenced.get(&instance_id).into_iter().flatten() {
            match cached.iter().find(|m| m.id == *mid) {
                Some(m) => push_model(&mut models, mid, Some(&m.label), m.option.clone()),
                None => push_model(&mut models, mid, None, default_option_for_driver(&driver, mid)),
            }
        }
        let has_cache = !cached.is_empty();
        for m in cached {
            push_model(&mut models, &m.id, Some(&m.label), m.option);
        }
        match driver.as_str() {
            _ if has_cache => {}
            "codex" => push_codex_cache_models(&mut models),
            "pi" => push_pi_models(&mut models, &inst),
            "antigravity" => {
                for (slug, lbl) in [
                    ("gemini-4-neon", "Gemini 4 Neon"),
                    ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
                    ("gemini-4-carbon", "Gemini 4 Carbon"),
                    ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                    ("claude-opus-5-5", "Claude Opus 5.5"),
                    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
                ] {
                    push_model(
                        &mut models,
                        slug,
                        Some(lbl),
                        default_option_for_driver("antigravity", slug),
                    );
                }
            }
            "cursor" => push_model(&mut models, "default", Some("Auto"), None),
            _ => {}
        }
        let mprov = &manifest_providers[&driver];
        if !has_cache && mprov.is_object() {
            for m in model_rows(&mprov["models"])
                .into_iter()
                .filter(|m| m.status.as_deref() == Some("current"))
            {
                let Some(slug) = trim_opt(m.slug.as_deref()) else {
                    continue;
                };
                let opt = m
                    .profile
                    .as_deref()
                    .and_then(|p| manifest_option_for_profile(mprov, p))
                    .or_else(|| default_option_for_driver(&driver, slug));
                push_model(
                    &mut models,
                    slug,
                    Some(trim_opt(m.name.as_deref()).unwrap_or(slug)),
                    opt,
                );
            }
        }
        providers_out.push(ModelProviderEntry {
            id: instance_id,
            driver,
            label,
            models,
            default_option: None,
            runner_id: None,
        });
    }

    let def_provider = default_sel
        .as_ref()
        .map(|d| d.provider.as_str())
        .unwrap_or("");
    let rank = |id: &str| match id {
        x if !def_provider.is_empty() && x == def_provider => 0,
        "antigravity" => 1,
        "claudeAgent" => 2,
        "codex" => 3,
        "cursor" => 4,
        _ => 10,
    };
    providers_out.sort_by(|a, b| rank(&a.id).cmp(&rank(&b.id)).then_with(|| a.id.cmp(&b.id)));
    ModelCatalog {
        available: find_t3_bin(root).is_ok(),
        default: default_sel,
        providers: providers_out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select(id: &str, values: &[&str], default: &str) -> Value {
        let options: Vec<Value> = values.iter().map(|v| if *v == default { json!({"id": v, "label": v, "isDefault": true}) } else { json!({"id": v, "label": v}) }).collect();
        json!({"id": id, "label": id, "type": "select", "options": options, "currentValue": values[0]})
    }
    fn model(slug: &str, name: &str, descs: Value) -> Value {
        json!({"slug": slug, "name": name, "isCustom": false, "capabilities": {"optionDescriptors": descs}})
    }

    #[test]
    fn models_come_from_t3s_own_instance_snapshots() {
        let tmp = util::test_root();
        let r = tmp.path();
        let base = r.join("t3");
        util::write_json(&r.join("config/runtime.json"), &json!({"task_runner": {"runners": {"t3": {
            "bin": r.join("missing/t3"), "base_dir": base, "models": {"cursor": ["grok-4.7", "claude-x", "unlisted"], "antigravity": ["gemini-4-neon", "retired"]}}}}})).unwrap();
        let settings = json!({"providerInstances": {
            "cursor": {"enabled": true, "driver": "cursor"}, "antigravity": {"driver": "antigravity"}, "cursor_err": {"driver": "cursor"}, "cursor_bad": {"driver": "cursor"},
            "cursor_other": {"driver": "cursor"}, "cursor_off": {"enabled": false, "driver": "cursor"}, "../caches/cursor": {"driver": "cursor"},
        }});
        let boolean = |id: &str| json!({"id": id, "label": id, "type": "boolean", "currentValue": true});
        let grok = json!([select("contextWindow", &["256k", "500k"], "500k"), boolean("fastMode"), select("reasoning_effort", &["low", "high", "xhigh"], "high")]);
        let cursor = json!({"driver": "cursor", "displayName": "Grok Build", "enabled": true, "status": "ready", "models": [
            model("default", "Auto", json!([])), model("grok-4.7", "Grok 4.7", grok), model("gpt-x", "GPT X", json!([select("reasoning", &["none", "extra-high"], "")])),
            model("claude-x", "Claude X", json!([boolean("thinking"), select("contextWindow", &["1m"], "1m")])),
        ]});
        let neon = json!({"driver": "antigravity", "models": [model("gemini-4-neon", "Gemini Neon", json!([select("thought_level", &["low", "high"], "")]))]});
        let write = |dir: &Path| {
            for (id, doc) in [("cursor", &cursor), ("antigravity", &neon), ("cursor_off", &cursor), ("cursor_other", &neon), ("cursor_err", &json!({"driver": "cursor", "status": "error", "models": []}))] {
                util::write_json(&dir.join(format!("caches/{id}.json")), doc).unwrap();
            }
            std::fs::write(dir.join("caches/cursor_bad.json"), "{").unwrap();
        };
        let listed = || list_models(r).providers.into_iter().map(|p| (p.id, p.models.into_iter().map(|m| {
            let o = m.option.map(|o| format!("{}={}/{}", o.id, o.values.join(","), o.default.unwrap_or_default())).unwrap_or_default();
            format!("{}|{}|{o}", m.id, m.label)
        }).collect::<Vec<_>>())).collect::<BTreeMap<_, _>>();

        util::write_json(&base.join("userdata/settings.json"), &settings).unwrap();
        write(&base);
        let got = listed();
        assert_eq!(got["cursor"], ["grok-4.7|Grok 4.7|reasoning_effort=low,high,xhigh/high", "claude-x|Claude X|", "unlisted|unlisted|", "default|Auto|", "gpt-x|GPT X|reasoning=none,extra-high/"]);
        assert_eq!(got["antigravity"], ["gemini-4-neon|Gemini Neon|thought_level=low,high/", "retired|retired|thought_level=low,medium,high,xhigh/high"], "a referenced model takes the snapshot's option, not the guess");
        for id in ["cursor_err", "cursor_bad", "cursor_other", "../caches/cursor"] { assert_eq!(got[id], ["default|Auto|"], "{id} falls back"); }
        assert!(!got.contains_key("cursor_off"));

        // `settings.json` directly in the base dir: `caches` is its sibling there too.
        let flat = r.join("flat");
        util::write_json(&flat.join("settings.json"), &settings).unwrap();
        write(&flat);
        let mut rt = util::read_json(&r.join("config/runtime.json"));
        rt["task_runner"]["runners"]["t3"]["base_dir"] = json!(flat);
        util::write_json(&r.join("config/runtime.json"), &rt).unwrap();
        assert_eq!(listed(), got);
    }
}
