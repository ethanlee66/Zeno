//! Per-todo AI pre-execution artifacts (`state/artifacts/<domain>/<todo_id>.json`).
use crate::{
    brain::{self, fast, providers, triage::extract_json_object, webhook},
    context::Context,
    events::{self, array, redact},
    sources,
    sync::git,
    todos::{Todo, Todos},
    usage::{self, UsageRow},
    util::{self, Lock, Result, s},
};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const KINDS: &[&str] = &["reply_draft", "code_analysis", "checklist", "summary", "verification_report", "task_delivery"];
const MAX_RUNS_PER_TODO: usize = 20;
const FALLBACK_PREEXEC_WAIT_SECS: u64 = 900;

fn preexec_running_window(root: &Path) -> i64 {
    let cfg = util::read_json(&root.join("config/events.json"));
    let timeout = brain::load(root, &cfg).map(|(_, c)| c.timeout_seconds).unwrap_or(FALLBACK_PREEXEC_WAIT_SECS);
    (timeout * 2 + 60) as i64
}

fn needs_code(text: &str) -> bool {
    let lower = text.to_lowercase();
    util::is_match(r"(?i)(?<![a-z0-9])(?:pr|mr)(?![a-z0-9])", text)
        || util::is_match(r"!\d+", text)
        || ["merge request", "code"].iter().any(|k| lower.contains(k))
        || ["代码", "定位", "排查"].iter().any(|k| text.contains(k))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactRun {
    pub run_id: String,
    pub kind: String,
    pub title: String,
    pub markdown: String,
    pub created_at: String,
    pub provider: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactDoc {
    pub todo_id: String,
    pub domain: String,
    pub status: String,
    pub updated_at: String,
    #[serde(default)]
    pub active_run_id: Option<String>,
    #[serde(default)]
    pub trigger_source: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub runs: Vec<ArtifactRun>,
}

pub fn valid_todo_id(id: &str) -> bool {
    let t = id.trim();
    !t.is_empty() && t.len() <= 64 && t != "." && t != ".."
        && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn artifact_path(root: &Path, domain: &str, todo_id: &str) -> PathBuf {
    root.join("state/artifacts").join(domain).join(format!("{todo_id}.json"))
}

fn read_doc(root: &Path, domain: &str, todo_id: &str) -> Result<Option<ArtifactDoc>> {
    let p = artifact_path(root, domain, todo_id);
    if !p.is_file() || std::fs::metadata(&p).map_or(true, |m| m.len() == 0) { return Ok(None); }
    util::read_typed(&p)
}

fn write_doc(root: &Path, doc: &mut ArtifactDoc) -> Result<()> {
    doc.runs = util::retained_tail(std::mem::take(&mut doc.runs), MAX_RUNS_PER_TODO);
    util::write_typed(&artifact_path(root, &doc.domain, &doc.todo_id), doc)
}

fn resolve_todo(root: &Path, domain: &str, todo_id: &str, must_exist: bool) -> Result<(String, String, Option<Todo>)> {
    let store = Todos::new(root);
    let domain = store.lookup(domain)?.ok_or_else(|| format!("unknown domain: {domain}"))?;
    let tid = todo_id.trim().to_string();
    if !valid_todo_id(&tid) { return Err("todo_id 格式无效".into()); }
    let todo = if must_exist {
        Some(store.get(&domain, &tid)?.ok_or_else(|| format!("todo_id {tid} 不属于域 {domain} 或不存在"))?)
    } else { None };
    Ok((domain, tid, todo))
}

pub fn get(root: &Path, domain: &str, todo_id: &str) -> Result<Option<ArtifactDoc>> {
    let (domain, tid, _) = resolve_todo(root, domain, todo_id, false)?;
    read_doc(root, &domain, &tid)
}

pub fn list(root: &Path, domain: Option<&str>, todo_id: Option<&str>) -> Result<Value> {
    let reg = Todos::new(root).registry()?;
    let todo_filter = todo_id.map(str::trim).filter(|s| !s.is_empty());
    if let Some(tid) = todo_filter {
        if !valid_todo_id(tid) { return Err("todo_id 格式无效".into()); }
    }
    let domains: Vec<String> = match domain.map(str::trim).filter(|s| !s.is_empty() && *s != "all") {
        Some(raw) => vec![reg.resolve(raw).ok_or_else(|| format!("unknown domain: {raw}"))?],
        None => reg.domains.iter().map(|d| d.id.clone()).collect(),
    };
    if domains.len() == 1 {
        if let Some(tid) = todo_filter {
            return Ok(json!({"ok": true, "domain": domains[0], "todo_id": tid, "artifact": read_doc(root, &domains[0], tid)?}));
        }
    }
    let mut items: Vec<ArtifactDoc> = domains.into_iter()
        .flat_map(|dom| util::load_json_dir::<ArtifactDoc>(&root.join("state/artifacts").join(dom)))
        .filter(|d| todo_filter.is_none_or(|t| t == d.todo_id))
        .collect();
    items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(json!({"ok": true, "artifacts": items}))
}

pub fn summary_map(root: &Path) -> Result<Value> {
    let reg = Todos::new(root).registry()?;
    let mut map = json!({});
    for d in &reg.domains {
        let mut dom_map = json!({});
        for doc in util::load_json_dir::<ArtifactDoc>(&root.join("state/artifacts").join(&d.id)) {
            let latest = doc.runs.last();
            dom_map[&doc.todo_id] = json!({
                "status": doc.status, "updated_at": doc.updated_at, "runs_count": doc.runs.len(),
                "latest_title": latest.map_or("", |r| r.title.as_str()),
                "latest_kind": latest.map_or("", |r| r.kind.as_str()),
                "last_error": doc.last_error,
            });
        }
        map[&d.id] = dom_map;
    }
    Ok(map)
}

pub fn attach(
    root: &Path, domain: &str, todo_id: &str, kind: &str, title: &str, markdown: &str, provider: &str,
) -> Result<Value> {
    let (domain, todo_id, _) = resolve_todo(root, domain, todo_id, true)?;
    let kind_norm = match kind.trim().to_lowercase() {
        k if k.is_empty() => "summary".into(),
        k if KINDS.contains(&k.as_str()) => k,
        k => return Err(format!("kind 无效：{k}（可选 {}）", KINDS.join(" / "))),
    };
    let clean_title = util::clean(title.trim());
    if clean_title.is_empty() { return Err("title 不能为空".into()); }
    let clean_md = providers::redact_secrets(markdown);
    if clean_md.is_empty() { return Err("markdown 不能为空".into()); }

    let now = util::iso_now();
    let run_id = format!("run_{}", util::sha256(format!("{domain}|{todo_id}|{now}|{clean_title}"), 10));
    let run = ArtifactRun {
        run_id: run_id.clone(), kind: kind_norm, title: clean_title, markdown: clean_md,
        created_at: now.clone(),
        provider: match provider.trim() { "" => "agent".into(), p => p.into() },
    };
    let _lock = Lock::acquire(root, &format!("artifact-{domain}-{todo_id}.lock"))?;
    let mut doc = read_doc(root, &domain, &todo_id)?.unwrap_or(ArtifactDoc {
        todo_id: todo_id.clone(), domain: domain.clone(), status: "ready".into(),
        updated_at: now.clone(), active_run_id: None, trigger_source: None, last_error: None, runs: vec![],
    });
    doc.status = "ready".into();
    doc.updated_at = now;
    doc.active_run_id = None;
    doc.last_error = None;
    doc.runs.push(run);
    write_doc(root, &mut doc)?;
    Ok(json!({"ok": true, "domain": domain, "todo_id": todo_id, "run_id": run_id, "artifact": doc}))
}

pub fn has_preexec_hint(bullets: &[String], details: &[String]) -> bool {
    const HINTS: &[&str] = &["AI 可预执行", "AI 预执行", "AI 预协助", "建议 & AI", "建议：", "建议:", "AI can pre-run", "AI assist:", "Suggestion"];
    bullets.iter().chain(details).any(|l| HINTS.iter().any(|h| l.contains(h)))
}

pub fn trigger_preexec(
    root: &Path, domain: &str, todo_id: &str, trigger_source: &str,
    instruction: Option<String>, preferred_kind: Option<String>,
) -> Result<Value> {
    let (domain, todo_id, todo) = resolve_todo(root, domain, todo_id, true)?;
    let todo = todo.unwrap();
    let now = util::iso_now();
    let run_id = format!("run_{}", util::sha256(format!("{domain}|{todo_id}|{now}|{trigger_source}"), 10));

    let doc = {
        let _lock = Lock::acquire(root, &format!("artifact-{domain}-{todo_id}.lock"))?;
        let existing = read_doc(root, &domain, &todo_id)?;
        if let Some(doc) = existing.as_ref().filter(|d| d.status == "running") {
            if let Some(ts) = events::parse_time(&json!(doc.updated_at)) {
                if (Local::now().fixed_offset() - ts).num_seconds() < preexec_running_window(root) {
                    return Ok(json!({"ok": true, "triggered": false, "already_running": true, "artifact": doc}));
                }
            }
        }
        let mut next = existing.unwrap_or(ArtifactDoc {
            todo_id: todo_id.clone(), domain: domain.clone(), status: "running".into(),
            updated_at: now.clone(), active_run_id: None, trigger_source: None, last_error: None, runs: vec![],
        });
        next.status = "running".into();
        next.updated_at = now;
        next.active_run_id = Some(run_id.clone());
        next.trigger_source = Some(trigger_source.into());
        next.last_error = None;
        write_doc(root, &mut next)?;
        next
    };

    let (root_buf, dom, src, rid) = (root.to_path_buf(), domain, trigger_source.to_string(), run_id.clone());
    std::thread::spawn(move || {
        if let Err(e) = run_preexec_worker(&root_buf, &dom, &todo, &src, &rid, instruction.as_deref(), preferred_kind.as_deref()) {
            mark_status(&root_buf, &dom, &todo.id, &rid, "failed", Some(redact(&e, 220)));
        }
    });
    Ok(json!({"ok": true, "triggered": true, "already_running": false, "run_id": run_id, "artifact": doc}))
}

fn gather_single_domain_context(root: &Path, domain: &str, todo: &Todo) -> (Vec<Value>, Vec<Value>) {
    let (mut ctx, day) = (Context::new(root), events::date());
    let msgs: Vec<Value> = todo.source_ids.iter().filter(|id| !id.starts_with("id:")).take(3)
        .filter_map(|sid| ctx.query(day.clone(), domain, sid).ok().filter(|(c, _)| *c == 200).map(|(_, doc)| json!({
            "source_id": sid, "message": doc["message"],
            "before": array(&doc["before"]).iter().rev().take(4).rev().cloned().collect::<Vec<_>>(),
            "after": array(&doc["after"]).iter().take(4).cloned().collect::<Vec<_>>(),
        })))
        .collect();
    let mut repos = vec![];
    if let Ok(reg) = Todos::new(root).registry() {
        if let Ok((_, cols)) = sources::load(root, &reg) {
            for col in cols.iter().filter(|c| c.domain == domain && c.enabled()) {
                repos.extend(git::roots(&col.config).into_iter().map(|r| json!({"collector": col.kind, "path": r})));
            }
        }
    }
    (msgs, repos)
}

fn mark_status(root: &Path, domain: &str, todo_id: &str, run_id: &str, status: &str, last_error: Option<String>) {
    let Ok(_lock) = Lock::acquire(root, &format!("artifact-{domain}-{todo_id}.lock")) else { return; };
    let Ok(Some(mut doc)) = read_doc(root, domain, todo_id) else { return; };
    if doc.active_run_id.as_deref() == Some(run_id) || doc.status == "running" {
        doc.status = status.into();
        doc.updated_at = util::iso_now();
        if status != "queued" { doc.active_run_id = None; }
        doc.last_error = last_error;
        let _ = write_doc(root, &mut doc);
    }
}

/// (system, user) messages of the Fast Brain read-only preexec.
fn fast_preexec_messages(root: &Path, domain: &str, todo: &Todo, msgs: &[Value], instruction: Option<&str>) -> (String, String) {
    let loc = crate::runtime::locale(root);
    let sys = crate::prompts::tr(loc, "preexec.fast.system", &[
        ("domain", domain), ("profile", &crate::memory::pinned_profile(root)), ("memory", &crate::memory::inject_preexec(root, domain)),
    ]);
    let user = format!(
        "todo_id: {}\npriority: {:?}\ntext: {}\ndetails: {}\ninstruction: {}\ncontext: {}",
        todo.id, todo.priority, todo.text, todo.details.join(" | "),
        instruction.unwrap_or(crate::prompts::text(loc, "preexec.fast.instruction")),
        serde_json::to_string_pretty(msgs).unwrap_or_else(|_| "[]".into()),
    );
    (sys, user)
}

fn run_fast_preexec(
    root: &Path, cfg: &brain::BrainConfig, domain: &str, todo: &Todo, msgs: &[Value], instruction: Option<&str>,
) -> Result<()> {
    let (sys, user) = fast_preexec_messages(root, domain, todo, msgs, instruction);
    let resp = fast::complete_chat(root, &cfg.fast_brain, &sys, &[fast::ChatTurnMessage::user(user)], &[])?;
    usage::record(root, UsageRow {
        kind: "preexec", domain, session: None, event_id: Some(&todo.id),
        engine: "fast_brain", provider: &cfg.fast_brain.provider, model: &resp.model,
        ok: true, duration_seconds: None, usage: &resp.usage,
    });
    let raw = resp.text.trim();
    let (kind, title, md) = match extract_json_object(raw) {
        Some(doc) => {
            let k = s(&doc["kind"]);
            let t = s(&doc["title"]);
            let m = s(&doc["markdown"]);
            (
                if KINDS.contains(&k.as_str()) { k } else { "summary".into() },
                if t.trim().is_empty() { "AI 预执行产出".into() } else { t },
                if m.trim().is_empty() { raw.into() } else { m },
            )
        }
        None => ("summary".into(), "AI 预执行产出".into(), raw.into()),
    };
    attach(root, domain, &todo.id, &kind, &title, &md, &format!("fast_brain:{}", resp.model))?;
    Ok(())
}

fn try_fast_fallback(
    root: &Path, cfg: &brain::BrainConfig, domain: &str, todo: &Todo, msgs: &[Value], instruction: Option<&str>,
) -> bool {
    cfg.fast_brain.enabled && cfg.fast_brain.fallback_on_deep_failure
        && fast::has_api_key(root, &cfg.fast_brain)
        && run_fast_preexec(root, cfg, domain, todo, msgs, instruction).is_ok()
}

fn run_preexec_worker(
    root: &Path, domain: &str, todo: &Todo, trigger_source: &str, run_id: &str,
    instruction: Option<&str>, preferred_kind: Option<&str>,
) -> Result<()> {
    let events_cfg = util::read_json(&root.join("config/events.json"));
    let (_, cfg) = brain::load(root, &events_cfg)?;
    let (msgs, repos) = gather_single_domain_context(root, domain, todo);
    let wants_code = matches!(preferred_kind, Some("code_analysis")) || needs_code(&todo.text);

    if cfg.fast_brain.enabled && fast::has_api_key(root, &cfg.fast_brain) && (!wants_code || cfg.mode == "disabled") {
        match run_fast_preexec(root, &cfg, domain, todo, &msgs, instruction) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let disabled = cfg.mode == "disabled";
                let log = if disabled { events::log_error } else { events::log_warn };
                log(root, &format!("Fast Brain preexec error (falling back if possible): {}", redact(&e, 140)));
                if disabled { return Err(e); }
            }
        }
    }

    match cfg.mode.as_str() {
        "local_cli" => {
            let prompt = brain::build_preexec_prompt(root, domain, todo, &msgs, &repos, instruction, preferred_kind)?;
            let _lock = Lock::wait(&root.join("state/locks/brain-run.lock"), cfg.timeout_seconds as f64)
                .map_err(|e| format!("Brain busy: 无法获取运行锁（{}）", redact(&e, 160)))?
                .ok_or_else(|| format!("Brain busy: 另一个 AI 任务仍在运行（已等待 {}s），请稍后重试", cfg.timeout_seconds))?;
            // Bound like a single-domain patrol: MCP tools stay inside `domain` and chat-only tools refuse.
            let binding = brain::RunBinding::acquire(root, &cfg, domain, None).map_err(|e| format!("无法写入 MCP 运行绑定：{}", redact(&e, 160)))?;
            let run = binding.execute(root, &cfg, &prompt, domain, None);
            if let Ok(res) = &run {
                let model = if res.resolved_model.is_empty() { brain::runner_label(&cfg) } else { res.resolved_model.clone() };
                usage::record(root, UsageRow {
                    kind: "preexec", domain, session: None, event_id: Some(&todo.id),
                    engine: "local_cli", provider: &cfg.provider, model: &model,
                    ok: res.ok, duration_seconds: Some(res.duration_seconds), usage: &res.usage,
                });
            }
            match run {
                Ok(res) if res.ok => {
                    let already = read_doc(root, domain, &todo.id).ok().flatten()
                        .is_some_and(|d| d.status == "ready" && d.active_run_id.is_none());
                    if !already {
                        let body = [!res.full_text.trim().is_empty(), !res.summary.trim().is_empty()];
                        let text = if body[0] { &res.full_text } else if body[1] { &res.summary } else { "预执行已完成（未返回文本内容）" };
                        let kind = preferred_kind.filter(|k| KINDS.contains(k)).unwrap_or("summary");
                        attach(root, domain, &todo.id, kind, "AI 预执行产出", text, &brain::runner_label(&cfg))?;
                    }
                    Ok(())
                }
                Ok(res) => {
                    if try_fast_fallback(root, &cfg, domain, todo, &msgs, instruction) { return Ok(()); }
                    Err(res.error.unwrap_or_else(|| format!("CLI exited with {}", res.exit_code)))
                }
                Err(e) => {
                    if try_fast_fallback(root, &cfg, domain, todo, &msgs, instruction) { return Ok(()); }
                    Err(e)
                }
            }
        }
        "webhook" => {
            let payload = json!({
                "todo_id": todo.id, "text": todo.text, "priority": todo.priority,
                "source_ids": todo.source_ids, "instruction": instruction, "run_id": run_id,
            });
            let res = webhook::send(root, &json!(cfg.webhook), &events_cfg, domain, trigger_source, &payload, Some(run_id), false);
            if res.ok {
                mark_status(root, domain, &todo.id, run_id, "queued", None);
                Ok(())
            } else if try_fast_fallback(root, &cfg, domain, todo, &msgs, instruction) {
                Ok(())
            } else {
                Err(res.error.unwrap_or_else(|| "Webhook 触发失败".into()))
            }
        }
        _ => Err("AI 引擎当前已停用且未配置 Fast Brain".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::write_exec_script;

    #[test]
    fn needs_code_matches_pr_mr_tokens_not_substrings() {
        for yes in ["看下PR合并", "Review pr #12", "跟进 MR", "merge request 待审", "处理 !42", "代码定位", "排查线上报错"] {
            assert!(needs_code(yes), "expected code task: {yes}");
        }
        for no in ["确认 price 报价", "prepare 周会材料", "Mrs. Wang 来访", "预约 primary 医生"] {
            assert!(!needs_code(no), "unexpected code task: {no}");
        }
    }

    #[test]
    fn attach_and_async_preexec_preserve_domain_isolation() {
        let root = util::test_root();
        let tid = s(&Todos::new(root.path()).add("personal", "active", "P1", "**Draft reply**", &json!({})).unwrap()["todo"]["id"]);
        let attached = attach(root.path(), "personal", &tid, "checklist", "排查清单", "- 第一步确认时间。\n- 第二步核对依赖。", "test-agent").unwrap();
        assert_eq!(attached["ok"], true);
        assert_eq!(summary_map(root.path()).unwrap()["personal"][&tid]["runs_count"], 1);

        let fake = write_exec_script(root.path(), "preexec-cli.sh",
            "#!/bin/sh\ncat >/dev/null\necho '{\"is_error\":false,\"result\":\"## 尽调清单\\n- 检查团队背景\",\"num_turns\":1}'\n");
        util::write_json(&root.path().join("config/brain.json"), &json!({
            "mode": "local_cli", "provider": "custom",
            "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"}
        })).unwrap();
        assert_eq!(trigger_preexec(root.path(), "personal", &tid, "manual_preexec", None, Some("checklist".into())).unwrap()["triggered"], true);

        let ready = (0..200).any(|_| {
            if get(root.path(), "personal", &tid).ok().flatten().is_some_and(|d| d.status == "ready" && d.runs.len() >= 2) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            false
        });
        assert!(ready, "async preexec should attach artifact run");
        let ledger = util::jsonl(&root.path().join(format!("state/usage/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        assert!(ledger.iter().any(|r| r["kind"] == "preexec" && r["engine"] == "local_cli" && r["domain"] == "personal" && r["event_id"] == tid.as_str()), "{ledger:?}");
    }

    #[test]
    fn local_cli_preexec_is_mcp_bound_to_its_domain() {
        let root = crate::testkit::root_work_personal();
        let r = root.path();
        let todo = Todos::new(r).get("personal", &s(&Todos::new(r).add("personal", "active", "P1", "整理周末安排", &json!({})).unwrap()["todo"]["id"])).unwrap().unwrap();
        let capture = r.join("captured_mcp.json");
        let fake = write_exec_script(r, "preexec-cli.sh", &format!(
            "#!/bin/sh\ncat >/dev/null\ncp \"$2\" \"{}\"\necho '{{\"is_error\":false,\"result\":\"ok\"}}'\n", capture.display()));
        util::write_json(&r.join("config/brain.json"), &json!({
            "mode": "local_cli", "provider": "custom", "permission_mode": "triage_safe",
            "custom": {"binary": fake.to_string_lossy(), "args": ["--mcp", "{mcp_config}"], "prompt_via": "stdin"}
        })).unwrap();
        run_preexec_worker(r, "personal", &todo, "manual_preexec", "run_1", None, None).unwrap();
        let args: Vec<String> = util::read_json(&capture)["mcpServers"]["zeno"]["args"].as_array().unwrap().iter().map(s).collect();
        let arg = |k: &str| args.iter().position(|a| a == k).map(|i| args[i + 1].clone()).unwrap_or_default();
        assert_eq!(arg("--bind-domain"), "personal");

        let mut api = crate::api::Api::new(r);
        api.mcp_binding = crate::mcp::binding::McpBinding::explicit(&arg("--bind-domain"), &arg("--bind-permission-mode"));
        let mut call = |name: &str, args: Value| crate::mcp::tools::call(&mut api, name, &args).unwrap();
        assert!(s(&call("zeno_propose_memory", json!({"scope": "personal", "target": "domain_memory", "content": "x"}))["error"]).contains("仅限对话"));
        assert!(s(&call("zeno_get_todos", json!({"domain": "company"}))["error"]).contains("严禁串域"));
        assert_eq!(call("zeno_get_todos", json!({"domain": "personal"}))["ok"], true);
        let att = call("zeno_attach_artifact", json!({"domain": "personal", "todo_id": todo.id, "kind": "summary", "title": "t", "markdown": "m"}));
        assert_eq!(att["ok"], true, "{att}");
    }

    #[test]
    fn fast_preexec_records_usage_row() {
        use crate::brain::fast::test_support::{canned_server, sse};
        let root = util::test_root();
        let tid = s(&Todos::new(root.path()).add("personal", "active", "P1", "**Draft reply**", &json!({})).unwrap()["todo"]["id"]);
        let todo = Todos::new(root.path()).get("personal", &tid).unwrap().unwrap();
        let reply = json!({"kind": "reply_draft", "title": "草稿", "markdown": "您好"}).to_string();
        let body = sse(&[
            json!({"model": "fb-1", "choices": [{"delta": {"content": reply}}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 30, "completion_tokens": 9}}),
        ]);
        let (base, server) = canned_server(vec![(200, body)]);
        util::write_json(&root.path().join("config/brain.json"), &json!({
            "mode": "disabled",
            "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("{base}/v1"), "model": "fb-1"},
        })).unwrap();
        let (_, cfg) = brain::load(root.path(), &json!({})).unwrap();
        run_fast_preexec(root.path(), &cfg, "personal", &todo, &[], None).unwrap();
        server.join().unwrap();
        assert_eq!(get(root.path(), "personal", &tid).unwrap().unwrap().status, "ready");
        let ledger = util::jsonl(&root.path().join(format!("state/usage/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        assert_eq!(ledger.len(), 1, "{ledger:?}");
        let r = &ledger[0];
        assert_eq!((&r["kind"], &r["engine"], &r["domain"], &r["event_id"], &r["input_tokens"], &r["output_tokens"]),
            (&json!("preexec"), &json!("fast_brain"), &json!("personal"), &json!(tid), &json!(30), &json!(9)));
        assert!(r.get("markdown").is_none() && r.get("title").is_none());
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        let todo = crate::todos::Todos::new(r).list("work", false).unwrap().into_iter().find(|t| t.text.contains("登录")).unwrap();
        let (sys, user) = fast_preexec_messages(r, "work", &todo, &[serde_json::json!({"id": "wx3:w1"})], None);
        snap("fast_preexec", &format!("{sys}\n=====\n{user}"), Some(r));
        snap("fast_preexec_instructed", &fast_preexec_messages(r, "work", &todo, &[], Some("列清单")).1, Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::prompts::{assert_en as en, en_root};
        let tmp = en_root();
        let r = tmp.path();
        let todo = crate::todos::Todos::new(r).list("work", false).unwrap().into_iter().find(|t| t.text.contains("login")).unwrap();
        let (sys, user) = fast_preexec_messages(r, "work", &todo, &[], None);
        en("fast_preexec", &format!("{sys}\n{user}"));
        assert!(sys.contains("\"kind\": \"reply_draft | code_analysis | checklist | summary\""));
    }
}
