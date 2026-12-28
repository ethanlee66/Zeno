//! HTTP API for reading, saving (with optimistic versions & backups), and probing AI Brain settings.
use super::{BrainConfig, FastBrainConfig, fast, load, probe, providers, recent_runs, running_status, validate};
use crate::{http::Http, util::{self, Lock, Result, s}};
use serde_json::{Value, json};
use std::path::Path;

fn file_version(path: &Path) -> String {
    if path.is_file() { util::config_version(path) } else { String::new() }
}

fn load_current(root: &Path) -> Result<(&'static str, BrainConfig)> {
    load(root, &util::read_json(&root.join("config/events.json")))
}

/// The settings an AI run depends on. A new field counts unless it is listed here as unrelated to whether runs succeed.
fn engine_settings(cfg: &BrainConfig) -> Value {
    let mut v = json!(cfg);
    if let Some(o) = v.as_object_mut() {
        for k in ["chat_permission_mode", "coalesce_window_seconds", "triage_reuse_session", "fast_brain"] { o.remove(k); }
    }
    v
}

fn invalid_resp(msg: String) -> Http {
    (400, json!({"ok": false, "code": "invalid", "error": msg}))
}

pub fn get(root: &Path) -> Result<Http> {
    let (source, cfg) = load_current(root)?;
    let fast_providers: Vec<Value> = [
        ("openai_compatible", "OpenAI 兼容"), ("anthropic", "Anthropic"),
        ("gemini", "Gemini API"), ("ollama", "Ollama (本机)"),
    ].into_iter().map(|(id, label)| json!({
        "id": id, "label": label,
        "default_base_url": fast::default_base_url(id), "default_model": fast::default_model(id),
    })).collect();
    Ok((200, json!({
        "ok": true, "source": source, "version": file_version(&root.join("config/brain.json")),
        "config": cfg, "providers": providers::discover(root, &cfg),
        "running": running_status(root), "recent_runs": recent_runs(root, 20),
        "fast_key_configured": fast::has_api_key(root, &cfg.fast_brain),
        "schema": {
            "modes": [
                {"id": "local_cli", "label": "本地 CLI（推荐）", "hint": "直接调用本机 Claude / Codex / Agy / OpenCode 等 CLI，完全脱离外部中继"},
                {"id": "webhook", "label": "通用 Webhook", "hint": "将增量事件 POST 到自定义 Webhook（兼容旧工作流）"},
                {"id": "disabled", "label": "仅采集（暂停自动分拣）", "hint": "只运行本地同步与提醒，不自动唤醒 AI"}
            ],
            "permission_modes": [
                {"id": "triage_safe", "label": "安全分拣模式（推荐）", "hint": "只开放只读文件能力与本地 zeno-mcp，禁用任意 Shell 执行，杜绝误发消息"},
                {"id": "workspace_auto", "label": "工作区自动模式", "hint": "允许在工作区内直接编辑文件（适合需要修改本地文档的 CLI）"}
            ],
            "chat_permission_modes": [
                {"id": "sandbox", "label": "工作区沙箱（默认）", "hint": "在已授权工作区与按需分支槽位内免弹窗直跑（读代码、拉隔离分支改代码、跑构建与测试）；硬性封锁密钥路径与 Zeno 核心控制文件"},
                {"id": "review", "label": "逐项确认", "hint": "Claude 对需要授权的操作逐项审批；Antigravity 等后台执行器仅放行只读与 Zeno MCP"},
                {"id": "full_access", "label": "全权限", "hint": "对话执行器可直接读写文件、运行命令和联网，不再逐项审批；仍受系统和 CLI 自身策略约束，不改变后台分拣或 Fast Brain 的工具范围"}
            ],
            "efforts": [
                {"id": "", "label": "跟随 CLI 默认"}, {"id": "low", "label": "低（快 / 省额度）"},
                {"id": "medium", "label": "中（日常均衡）"}, {"id": "high", "label": "高（复杂推理）"},
                {"id": "xhigh", "label": "极高"}, {"id": "max", "label": "最大"}
            ],
            "fast_providers": fast_providers
        }
    })))
}

pub fn save(root: &Path, body: &Value) -> Result<Http> {
    let raw = if body["config"].is_object() { &body["config"] } else { body };
    let mut cfg = match validate(raw) { Ok(c) => c, Err(m) => return Ok(invalid_resp(m)) };
    let path = root.join("config/brain.json");
    let _lock = Lock::acquire(root, "brain-config.lock")?;
    let current = file_version(&path);
    let expected = s(&body["expected_version"]).trim().to_string();
    if !expected.is_empty() && expected != current {
        let (_, latest) = get(root)?;
        return Ok((409, json!({
            "ok": false, "code": "conflict", "error": "AI 引擎配置已被其他窗口修改，请刷新后重试",
            "version": current, "config": latest["config"],
        })));
    }
    let mut prev_cfg = None;
    if path.is_file() {
        let (_, prev) = load_current(root)?;
        if raw.get("chat_permission_mode").is_none() { cfg.chat_permission_mode = prev.chat_permission_mode; }
        if raw.get("single_shot_triage").is_none() { cfg.single_shot_triage = prev.single_shot_triage; }
        if raw.get("triage_effort").is_none() { cfg.triage_effort = prev.triage_effort.clone(); }
        if raw.get("triage_reuse_session").is_none() { cfg.triage_reuse_session = prev.triage_reuse_session; }
        util::backup(root, "brain", &util::read(&path)?)?;
        prev_cfg = Some(prev);
    }
    util::write_json(&path, &json!(cfg))?;
    let engine_changed = prev_cfg.as_ref().is_none_or(|p| engine_settings(p) != engine_settings(&cfg));
    let _ = crate::events::health::on_brain_config_saved(root, engine_changed);
    Ok((200, json!({
        "ok": true, "source": "file", "version": file_version(&path), "config": cfg,
        "providers": providers::discover(root, &cfg),
        "fast_key_configured": fast::has_api_key(root, &cfg.fast_brain),
    })))
}

pub fn save_fast_key(root: &Path, body: &Value) -> Result<Http> {
    let (_, cfg) = load_current(root)?;
    let req = s(&body["keychain_service"]).trim().to_string();
    let service = if req.is_empty() { cfg.fast_brain.keychain_service.clone() } else { req };
    match fast::save_keychain_key(root, &service, &s(&body["api_key"]), body["clear"] == true) {
        Ok(()) => {
            let probe_cfg = FastBrainConfig { keychain_service: service.clone(), ..cfg.fast_brain };
            Ok((200, json!({"ok": true, "keychain_service": service, "key_configured": fast::has_api_key(root, &probe_cfg)})))
        }
        Err(err) => Ok((400, json!({"ok": false, "error": err}))),
    }
}

pub fn test_fast(root: &Path, body: &Value) -> Result<Http> {
    let fb: FastBrainConfig = if body["fast_brain"].is_object() {
        if body["fast_brain"].get("api_key").is_some_and(util::present) {
            return Ok((400, json!({"ok": false, "error": "禁止传入明文 api_key，请先写入钥匙串"})));
        }
        match validate(&json!({"fast_brain": body["fast_brain"]})) { Ok(c) => c.fast_brain, Err(m) => return Ok(invalid_resp(m)) }
    } else if body["config"].is_object() {
        match validate(&body["config"]) { Ok(c) => c.fast_brain, Err(m) => return Ok(invalid_resp(m)) }
    } else {
        load_current(root)?.1.fast_brain
    };
    Ok((200, fast::test_connection(root, &fb)))
}

pub fn test(root: &Path, body: &Value) -> Result<Http> {
    let saved = load_current(root).map(|(_, c)| c);
    let cfg = if body["config"].is_object() {
        match validate(&body["config"]) { Ok(c) => c, Err(m) => return Ok(invalid_resp(m)) }
    } else {
        saved.clone()?
    };
    let res = probe(root, &cfg);
    // An unsaved draft says nothing about the engine background runs use.
    if res["ok"] == true && cfg.mode == "local_cli" && saved.is_ok_and(|p| engine_settings(&p) == engine_settings(&cfg)) {
        let events_cfg = util::read_json(&root.join("config/events.json"));
        let _ = crate::events::health::update(root, &events_cfg, Some(true), None, None, false);
    }
    Ok((200, res))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_permissions_round_trip_and_legacy_saves_preserve_them() {
        let root = util::test_root();
        crate::testkit::hide_builtin_clis(root.path());
        let (_, init) = get(root.path()).unwrap();
        assert_eq!((&init["config"]["chat_permission_mode"], &init["schema"]["chat_permission_modes"][0]["id"], &init["schema"]["chat_permission_modes"][2]["id"]), (&json!("full_access"), &json!("sandbox"), &json!("full_access")));
        for bad in [json!("auto"), json!(true), Value::Null] {
            assert_eq!(save(root.path(), &json!({"config": {"chat_permission_mode": bad}})).unwrap().0, 400);
            assert!(!root.path().join("config/brain.json").exists());
        }
        let (code, sb) = save(root.path(), &json!({"config": {"chat_permission_mode": "sandbox", "permission_mode": "triage_safe"}})).unwrap();
        assert_eq!((code, &sb["config"]["chat_permission_mode"]), (200, &json!("sandbox")));
        let (code, saved) = save(root.path(), &json!({"expected_version": sb["version"], "config": {"chat_permission_mode": "full_access", "permission_mode": "triage_safe"}})).unwrap();
        assert_eq!(code, 200);
        let (_, loaded) = get(root.path()).unwrap();
        assert_eq!((&loaded["config"]["chat_permission_mode"], &loaded["config"]["permission_mode"]), (&json!("full_access"), &json!("triage_safe")));
        assert_eq!(crate::chat::engines(root.path()).unwrap().1["chat_permission_mode"], "full_access");

        let (code, legacy) = save(root.path(), &json!({"expected_version": saved["version"], "config": {"effort": "high"}})).unwrap();
        assert_eq!((code, &legacy["config"]["chat_permission_mode"]), (200, &json!("full_access")));
        assert_eq!(save(root.path(), &json!({"expected_version": saved["version"], "config": {"chat_permission_mode": "review"}})).unwrap().0, 409);
        let (code, rev) = save(root.path(), &json!({"expected_version": legacy["version"], "config": {"chat_permission_mode": "review"}})).unwrap();
        assert_eq!((code, &rev["config"]["chat_permission_mode"]), (200, &json!("review")));
    }

    #[test]
    fn brain_api_saves_validates_and_detects_version_conflicts() {
        let root = util::test_root();
        let (code, init) = get(root.path()).unwrap();
        assert_eq!((code, &init["ok"]), (200, &json!(true)));
        let v0 = s(&init["version"]);
        let (code, bad) = save(root.path(), &json!({"config": {"mode": "bogus"}, "expected_version": v0})).unwrap();
        assert_eq!((code, &bad["code"]), (400, &json!("invalid")));
        let (code, saved) = save(root.path(), &json!({"config": {"mode": "local_cli", "provider": "claude", "effort": "low", "permission_mode": "triage_safe", "timeout_seconds": 240, "coalesce_window_seconds": 120}, "expected_version": v0})).unwrap();
        assert_eq!((code, &saved["ok"]), (200, &json!(true)));
        assert!(!s(&saved["version"]).is_empty());
        let (code, conflict) = save(root.path(), &json!({"config": {"mode": "disabled"}, "expected_version": "stale"})).unwrap();
        assert_eq!((code, &conflict["code"]), (409, &json!("conflict")));
    }

    #[test]
    fn saving_engine_change_or_passing_probe_clears_brain_failing_alert() {
        let root = util::test_root();
        let fake = crate::testkit::write_exec_script(root.path(), "ok-cli.sh", "#!/bin/sh\ncat >/dev/null\necho '{\"is_error\":false,\"result\":\"OK personal\",\"num_turns\":1}'\n");
        let base_cfg = json!({
            "mode": "local_cli", "provider": "custom",
            "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"},
        });
        assert_eq!(save(root.path(), &json!({"config": base_cfg})).unwrap().0, 200);
        // Trigger a brain_failing alert.
        crate::events::health::update(root.path(), &json!({}), Some(false), Some("timeout"), None, false).unwrap();
        let alerted = crate::events::health::update(root.path(), &json!({}), Some(false), Some("timeout"), None, false).unwrap();
        assert_eq!(alerted["alerts"].as_array().unwrap().len(), 1);
        // Passing probe on the saved config clears the alert and records last_ok_at.
        let (code, res) = test(root.path(), &json!({})).unwrap();
        assert_eq!((code, &res["ok"]), (200, &json!(true)));
        let h = util::read_json(&root.path().join("state/health.json"));
        assert!(h["alerts"].as_array().unwrap().is_empty() && h["brain"]["consecutive_failures"] == 0 && h["brain"]["last_ok_at"].is_string());

        // Trigger again, then change timeout_seconds and save: alert clears immediately.
        crate::events::health::update(root.path(), &json!({}), Some(false), Some("timeout"), None, false).unwrap();
        crate::events::health::update(root.path(), &json!({}), Some(false), Some("timeout"), None, false).unwrap();
        assert_eq!(util::read_json(&root.path().join("state/health.json"))["alerts"].as_array().unwrap().len(), 1);
        let mut updated = base_cfg.clone();
        updated["timeout_seconds"] = json!(600);
        assert_eq!(save(root.path(), &json!({"config": updated})).unwrap().0, 200);
        let h2 = util::read_json(&root.path().join("state/health.json"));
        assert!(h2["alerts"].as_array().unwrap().is_empty() && h2["brain"]["consecutive_failures"] == 0);
    }

    #[test]
    fn testing_an_unsaved_draft_keeps_the_alert_and_a_new_triage_effort_clears_it() {
        let root = util::test_root();
        let r = root.path();
        let script = |name: &str, body: &str| crate::testkit::write_exec_script(r, name, &format!("#!/bin/sh\ncat >/dev/null\n{body}\n"));
        let (bad, good) = (script("bad.sh", "exit 1"), script("good.sh", "echo '{\"is_error\":false,\"result\":\"OK personal\",\"num_turns\":1}'"));
        let config = |bin: &Path, effort: &str| json!({"mode": "local_cli", "provider": "custom", "triage_effort": effort,
            "custom": {"binary": bin.to_string_lossy(), "args": [], "prompt_via": "stdin"}});
        let alerts = || util::read_json(&r.join("state/health.json"))["alerts"].as_array().unwrap().len();
        assert_eq!(save(r, &json!({"config": config(&bad, "low")})).unwrap().0, 200);
        for _ in 0..2 { crate::events::health::update(r, &json!({}), Some(false), Some("boom"), None, false).unwrap(); }
        assert_eq!((test(r, &json!({"config": config(&good, "low")})).unwrap().1["ok"].clone(), alerts()), (json!(true), 1));
        assert_eq!(save(r, &json!({"config": config(&bad, "medium")})).unwrap().0, 200);
        assert_eq!(alerts(), 0);
    }
}
