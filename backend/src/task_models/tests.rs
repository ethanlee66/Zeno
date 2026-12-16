use super::*;
use crate::{
    proposals::{self, ActionProposal, CreateSessionProposalInput},
    task_session::WORKTREE,
    testkit::{fake_runner_models, root_with_domains, set_runner_models, set_task_models},
    todos::Todos,
    util::{self, s},
};
use std::fs;

const OPUS: &str = "claude-opus-5-5";
const SONNET: &str = "claude-sonnet-5-5";
const NEON: &str = "gemini-4-neon";

fn sel(p: &str, m: &str) -> ModelSel { ModelSel { provider: p.into(), model: m.into(), options: Default::default() } }

/// `work` with a registered git repo `svc` and a mock `zeno-runner-v1` external runner that logs start requests.
fn env() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
    let r = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir_all(r.join("code/svc/.git")).unwrap();
    fs::write(r.join("code/svc/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(r.join("config/projects.yaml"), format!("domains:\n  work:\n    active_projects:\n      - name: \"svc\"\n        path: \"{}\"\n        keywords: [\"svc\"]\n", r.join("code/svc").display())).unwrap();
    fake_runner_models(&r);
    (tmp, r)
}
fn standard_models(r: &Path) {
    set_task_models(r, json!({
        "default": {"provider": "antigravity", "model": NEON, "options": {"thought_level": "high"}},
        "code": {"provider": "claudeAgent", "model": OPUS, "options": {"effort": "high"}},
        "general": {"provider": "claudeAgent", "model": SONNET},
    }));
}
fn ask(kind: Option<&str>, title: &str) -> CreateSessionProposalInput {
    CreateSessionProposalInput {
        domain: "work".into(), created_by: "ask_zeno".into(), title: title.into(), prompt: format!("{title}：请处理"),
        repo_hint: if kind == Some(SESSION_DIR) { String::new() } else { "svc".into() }, workspace_kind: kind.map(str::to_string),
        acceptance: vec!["给出结论".into()], ..Default::default()
    }
}
fn model_of(p: &ActionProposal) -> (Option<&str>, Option<&str>, &str) { (p.payload.provider.as_deref(), p.payload.model.as_deref(), p.payload.model_source.as_str()) }
fn hash_ok(p: &ActionProposal) { assert_eq!(p.content_hash, proposals::compute_content_hash(&p.domain, &p.payload), "the stored hash covers the model"); }
fn approve(r: &Path, p: &ActionProposal, payload: Value) -> Value {
    let (code, body) = proposals::approve_session(r, &json!({"confirm": true, "domain": p.domain, "id": p.id, "expected_hash": p.content_hash, "payload": payload})).unwrap();
    assert_eq!(code, 200, "{body}");
    body
}
fn last_start(r: &Path) -> Value {
    let raw = fs::read_to_string(r.join("runner-start.jsonl")).unwrap_or_default();
    raw.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()).unwrap_or(Value::Null)
}

#[test]
fn resolution_order_is_explicit_type_global_then_runner() {
    let all = ModelsConfig { default: Some(sel("antigravity", NEON)), code: TypeModel::Model(sel("claudeAgent", OPUS)), general: TypeModel::Inherit };
    let (mut ok, mut stale) = (|_: &ModelSel| true, |_: &str, _: &ModelSel| panic!("nothing stale"));
    let run = |cfg: &ModelsConfig, kind: &str, explicit: Option<ModelSel>, ok: &mut dyn FnMut(&ModelSel) -> bool, stale: &mut dyn FnMut(&str, &ModelSel)| {
        let (m, src) = resolve_with(cfg, kind, explicit, ok, stale);
        (m.map(|m| m.model), src)
    };
    assert_eq!(run(&all, WORKTREE, Some(sel("codex", "gpt-5")), &mut ok, &mut stale), (Some("gpt-5".into()), EXPLICIT));
    assert_eq!(run(&all, WORKTREE, None, &mut ok, &mut stale), (Some(OPUS.into()), TYPE_DEFAULT));
    assert_eq!(run(&all, crate::task_session::REPO, None, &mut ok, &mut stale), (Some(OPUS.into()), TYPE_DEFAULT), "repo is a code task too");
    assert_eq!(run(&all, SESSION_DIR, None, &mut ok, &mut stale), (Some(NEON.into()), GLOBAL_DEFAULT), "unset type ⇒ global");
    let pinned = ModelsConfig { general: TypeModel::RunnerDefault(config::RUNNER_DEFAULT_TOKEN), ..all.clone() };
    assert_eq!(run(&pinned, SESSION_DIR, None, &mut ok, &mut stale), (None, RUNNER_DEFAULT), "runner_default skips the global default");
    assert_eq!(run(&ModelsConfig::default(), WORKTREE, None, &mut ok, &mut stale), (None, RUNNER_DEFAULT));
    assert_eq!(task_type(SESSION_DIR), GENERAL);
    assert_eq!(task_type(WORKTREE), CODE);
    // Parsing: tokens are validated, `"runner_default"` only means something on type rows.
    let parsed = config::models_from_value(&json!({"default": "runner_default", "code": "runner_default", "general": {"provider": "claudeAgent", "model": OPUS, "options": {"effort": "high", "bad key": "x"}}}));
    assert_eq!(parsed.default, None);
    assert_eq!(parsed.code, TypeModel::RunnerDefault(config::RUNNER_DEFAULT_TOKEN));
    assert_eq!(parsed.general, TypeModel::Model(ModelSel { options: [("effort".to_string(), "high".to_string())].into(), ..sel("claudeAgent", OPUS) }));
    assert_eq!(config::models_from_value(&json!({"code": {"provider": "-x y", "model": "m"}})).code, TypeModel::Inherit);
}

#[test]
fn stale_selections_fall_through_and_are_logged() {
    let (_tmp, r) = env();
    set_task_models(&r, json!({"default": {"provider": "claudeAgent", "model": SONNET}, "code": {"provider": "claudeAgent", "model": "claude-retired-1"}, "general": {"provider": "gone", "model": NEON}}));
    let (m, src) = resolve(&r, WORKTREE, None);
    assert_eq!((m.map(|m| m.model), src), (Some(SONNET.into()), GLOBAL_DEFAULT));
    assert!(util::read_text(&r.join("state/events.log")).unwrap().contains("coding_loop.models.code = claudeAgent/claude-retired-1"));
    set_task_models(&r, json!({"default": {"provider": "claudeAgent", "model": "claude-retired-1"}, "general": {"provider": "gone", "model": NEON}}));
    assert_eq!(resolve(&r, SESSION_DIR, None), (None, RUNNER_DEFAULT), "everything stale ⇒ runner default, no error");
    let card = proposals::create_session_proposal(&r, ask(Some(SESSION_DIR), "调研")).unwrap();
    assert_eq!(model_of(&card), (None, None, RUNNER_DEFAULT));
    assert_eq!(stale_keys(&r, &config::load(&r)), vec!["default", GENERAL]);
}

#[test]
fn ask_zeno_cards_get_the_type_default_before_hashing_and_explicit_models_win() {
    let (_tmp, r) = env();
    let plain = proposals::create_session_proposal(&r, ask(None, "修复 svc")).unwrap();
    assert_eq!(model_of(&plain), (None, None, RUNNER_DEFAULT));
    standard_models(&r);
    let code = proposals::create_session_proposal(&r, ask(None, "修复 svc 登录")).unwrap();
    assert_eq!((model_of(&code), code.payload.model_options.get("effort").map(String::as_str)), ((Some("claudeAgent"), Some(OPUS), TYPE_DEFAULT), Some("high")));
    hash_ok(&code);
    let mut unset = code.payload.clone();
    (unset.provider, unset.model) = (None, None);
    assert_ne!(code.content_hash, proposals::compute_content_hash("work", &unset));
    let general = proposals::create_session_proposal(&r, ask(Some(SESSION_DIR), "调研供应商")).unwrap();
    assert_eq!(model_of(&general), (Some("claudeAgent"), Some(SONNET), TYPE_DEFAULT));
    hash_ok(&general);
    let explicit = proposals::create_session_proposal(&r, CreateSessionProposalInput { provider: Some("antigravity".into()), model: Some(NEON.into()), ..ask(Some(SESSION_DIR), "大脑指定") }).unwrap();
    assert_eq!(model_of(&explicit), (Some("antigravity"), Some(NEON), EXPLICIT));
    set_task_models(&r, json!({"default": {"provider": "antigravity", "model": NEON}, "code": null, "general": "runner_default"}));
    let (g, c) = (proposals::create_session_proposal(&r, ask(Some(SESSION_DIR), "调研 2")).unwrap(), proposals::create_session_proposal(&r, ask(None, "修复 svc 2")).unwrap());
    assert_eq!((model_of(&g), model_of(&c)), ((None, None, RUNNER_DEFAULT), (Some("antigravity"), Some(NEON), GLOBAL_DEFAULT)));
}

#[test]
fn console_draft_and_background_triage_write_the_default() {
    let (_tmp, r) = env();
    standard_models(&r);
    let tid = s(&Todos::new(&r).add("work", "triage", "P1", "整理供应商资料", &json!({})).unwrap()["todo"]["id"]);
    let (code, out) = proposals::draft_for_todo(&r, &json!({"domain": "work", "todo_id": tid, "workspace_kind": "session_dir", "acceptance": ["列出要点"]})).unwrap();
    assert_eq!(code, 200, "{out}");
    let p: ActionProposal = serde_json::from_value(out["proposal"].clone()).unwrap();
    assert_eq!(model_of(&p), (Some("claudeAgent"), Some(SONNET), TYPE_DEFAULT));
    hash_ok(&p);
    let (_, out) = proposals::draft_for_todo(&r, &json!({"domain": "work", "title": "修 svc", "repo": "svc", "provider": "antigravity", "model": NEON})).unwrap();
    assert_eq!(out["proposal"]["payload"]["model_source"], EXPLICIT, "the owner's pick in the draft form");

    // Background triage (the `zeno_propose_task_session` MCP tool).
    util::write_json(&r.join("config/events.json"), &{
        let mut doc = util::read_json(&r.join("config/events.json"));
        doc["auto_session_proposals"] = json!({"enabled": true, "domains": ["work"], "notify": false});
        doc
    }).unwrap();
    let bound = crate::mcp::binding::BoundRun { domain: "work".into(), permission_mode: "triage_safe".into(), run_token: None, triage_event: None };
    let tid2 = s(&Todos::new(&r).add("work", "triage", "P1", "svc 登录超时", &json!({})).unwrap()["todo"]["id"]);
    let out = proposals::propose_auto_session(&r, Some(&bound), proposals::AutoProposeInput { domain: "work".into(), todo_id: tid2, repo: "svc".into(), summary: "svc 登录超时".into(), ..Default::default() }).unwrap();
    assert_eq!(out["created"], true, "{out}");
    let p = proposals::read_proposal(&r, "work", &s(&out["proposal_id"])).unwrap().unwrap();
    assert_eq!(model_of(&p), (Some("claudeAgent"), Some(OPUS), TYPE_DEFAULT));
    hash_ok(&p);
}

#[test]
fn group_children_and_review_card_resolve_by_their_type() {
    let (_tmp, r) = env();
    standard_models(&r);
    let (_, cards) = crate::task_groups::create(&r, crate::task_groups::CreateGroupInput {
        domain: "work".into(), goal: "上线前准备".into(), created_by: "ask_zeno".into(),
        tasks: vec![json!({"title": "修 svc", "prompt": "修复 svc 的超时", "repo": "svc", "acceptance": ["测试通过"]}), json!({"title": "调研", "prompt": "比较两家", "acceptance": ["给推荐"]})],
        review: Some(json!({"title": "审查", "acceptance": ["逐条核对"]})), ..Default::default()
    }).unwrap();
    let rows: Vec<_> = cards.iter().map(|c| { hash_ok(c); (c.payload.kind(), model_of(c)) }).collect();
    assert_eq!(rows, vec![
        (WORKTREE, (Some("claudeAgent"), Some(OPUS), TYPE_DEFAULT)),
        (SESSION_DIR, (Some("claudeAgent"), Some(SONNET), TYPE_DEFAULT)),
        (SESSION_DIR, (Some("claudeAgent"), Some(SONNET), TYPE_DEFAULT)),
    ]);
}

#[test]
fn workspace_switch_re_resolves_unless_the_owner_picked_a_model() {
    let (_tmp, r) = env();
    standard_models(&r);
    let p = proposals::create_session_proposal(&r, ask(None, "修 svc A")).unwrap();
    let out = approve(&r, &p, json!({"workspace_kind": "session_dir", "open_app": false}));
    let saved: ActionProposal = serde_json::from_value(out["proposal"].clone()).unwrap();
    assert_eq!((model_of(&saved), saved.payload.model_options.is_empty()), ((Some("claudeAgent"), Some(SONNET), TYPE_DEFAULT), true));
    hash_ok(&saved);
    let started = last_start(&r);
    assert_eq!((&started["provider"], &started["model"], started["model_options"].as_object().unwrap().is_empty()), (&json!("claudeAgent"), &json!(SONNET), true));

    let q = proposals::create_session_proposal(&r, ask(None, "修 svc B")).unwrap();
    let out = approve(&r, &q, json!({"workspace_kind": "session_dir", "provider": "antigravity", "model": NEON, "open_app": false}));
    assert_eq!((&out["proposal"]["payload"]["model"], &out["proposal"]["payload"]["model_source"]), (&json!(NEON), &json!(EXPLICIT)));
    let started = last_start(&r);
    assert_eq!((&started["provider"], &started["model"]), (&json!("antigravity"), &json!(NEON)));

    let e = proposals::create_session_proposal(&r, ask(None, "修 svc E")).unwrap();
    let out = approve(&r, &e, json!({"workspace_kind": "session_dir", "provider": "claudeAgent", "model": OPUS, "model_options": {"effort": "high"}, "open_app": false}));
    assert_eq!(out["proposal"]["payload"]["model"], SONNET);

    let x = proposals::create_session_proposal(&r, CreateSessionProposalInput { provider: Some("antigravity".into()), model: Some(NEON.into()), ..ask(None, "修 svc C") }).unwrap();
    assert_eq!(approve(&r, &x, json!({"workspace_kind": "session_dir", "open_app": false}))["proposal"]["payload"]["model"], NEON);

    let old = proposals::create_session_proposal(&r, ask(None, "修 svc D")).unwrap();
    let path = r.join(format!("state/proposals/work/{}.json", old.id));
    let mut doc = util::read_json(&path);
    for k in ["provider", "model", "model_source"] { doc["payload"].as_object_mut().unwrap().remove(k); }
    doc["payload"]["model_options"] = json!({});
    util::write_json(&path, &doc).unwrap();
    let old = proposals::read_proposal(&r, "work", &old.id).unwrap().unwrap();
    doc["content_hash"] = json!(proposals::compute_content_hash("work", &old.payload));
    util::write_json(&path, &doc).unwrap();
    let old = proposals::read_proposal(&r, "work", &old.id).unwrap().unwrap();
    assert_eq!((old.payload.model_source(), old.payload.model_source.as_str()), (RUNNER_DEFAULT, ""));
    let out = approve(&r, &old, json!({"workspace_kind": "session_dir", "open_app": false}));
    assert!(out["proposal"]["payload"]["model"].is_null(), "old cards are not back-filled: {}", out["proposal"]["payload"]);
}

#[test]
fn group_review_card_edits_re_resolve_too() {
    let (_tmp, r) = env();
    standard_models(&r);
    let p = proposals::create_session_proposal(&r, ask(Some(SESSION_DIR), "调研")).unwrap();
    let staged = proposals::stage_group_edits(&r, "work", &p.id, &p.content_hash, &json!({"repo_path": "svc", "workspace_kind": "worktree"})).unwrap().unwrap();
    assert_eq!(model_of(&staged), (Some("claudeAgent"), Some(OPUS), TYPE_DEFAULT));
    hash_ok(&staged);
}

#[test]
fn full_auto_start_uses_the_stored_model() {
    let (_tmp, r) = env();
    standard_models(&r);
    let mut doc = util::read_json(&r.join("config/events.json"));
    doc["coding_loop"]["auto_mode"] = json!({"domains": {"work": "auto"}});
    util::write_json(&r.join("config/events.json"), &doc).unwrap();
    let p = crate::auto_mode::on_card_created(&r, proposals::create_session_proposal(&r, ask(None, "修 svc 自动")).unwrap());
    let p = proposals::read_proposal(&r, "work", &p.id).unwrap().unwrap();
    assert_eq!((p.status.as_str(), p.approved_by.as_deref()), ("executed", Some("auto")), "{:?}", p.auto_note);
    let started = last_start(&r);
    assert_eq!((&started["provider"], &started["model"], &started["model_options"]["effort"]), (&json!("claudeAgent"), &json!(OPUS), &json!("high")));
}

#[test]
fn local_skill_hint_fires_with_a_claude_type_default_only() {
    let (_tmp, r) = env();
    let home = tempfile::tempdir().unwrap();
    util::atomic_write(&home.path().join(".claude/skills/pptx/SKILL.md"), b"x").unwrap();
    let hint = |p: &ActionProposal| {
        crate::skills::TEST_HOME.with(|h| *h.borrow_mut() = Some(home.path().into()));
        let block = proposals::reference_block(&r, "work", &p.payload);
        crate::skills::TEST_HOME.with(|h| *h.borrow_mut() = None);
        block.contains("`pptx`")
    };
    let pptx = |title: &str| CreateSessionProposalInput { prompt: "把调研结论做成 PPT 演示文稿".into(), ..ask(Some(SESSION_DIR), title) };
    assert!(!hint(&proposals::create_session_proposal(&r, pptx("无默认")).unwrap()), "runner default ⇒ no provider ⇒ no hint");
    set_task_models(&r, json!({"general": {"provider": "claudeAgent", "model": OPUS}}));
    let claude = proposals::create_session_proposal(&r, pptx("Claude 默认")).unwrap();
    assert!(claude.payload.model_source == TYPE_DEFAULT && hint(&claude));
    set_task_models(&r, json!({"general": {"provider": "antigravity", "model": NEON}}));
    assert!(!hint(&proposals::create_session_proposal(&r, pptx("Antigravity 默认")).unwrap()));
}

#[test]
fn models_api_previews_each_task_type() {
    let (_tmp, r) = env();
    set_task_models(&r, json!({"default": {"provider": "antigravity", "model": NEON}, "general": {"provider": "claudeAgent", "model": SONNET}}));
    let (code, out) = crate::runners::models_api(&r, None).unwrap();
    assert_eq!(code, 200);
    let d = &out["task_defaults"];
    assert_eq!((&d["code"]["model"], &d["code"]["source"], &d["general"]["model"], &d["general"]["source"]), (&json!(NEON), &json!(GLOBAL_DEFAULT), &json!(SONNET), &json!(TYPE_DEFAULT)));
    assert!(out["providers"].as_array().unwrap().iter().any(|p| p["id"] == "claudeAgent"));
}

const MOCK: &str = "external:mock";

#[test]
fn models_by_runner_parses_entries_and_serialises_in_the_stored_shape() {
    let cfg = config::from_value(&json!({"models": {"default": {"provider": "antigravity", "model": NEON}}, "models_by_runner": {
        "agy": {"code": {"provider": "agy", "model": NEON}, "general": "runner_default", "updated_at": "2026-12-15T10:00:00+08:00"},
        "external:t3": {}, "": {"code": {"provider": "agy", "model": NEON}}, "codex": "runner_default",
    }}));
    assert_eq!(cfg.models_by_runner.keys().collect::<Vec<_>>(), vec!["agy", "external:t3"], "non-object entries and empty ids are ignored");
    let agy = &cfg.models_by_runner["agy"];
    assert_eq!((agy.models.default.as_ref(), &agy.models.code, agy.updated_at.as_deref()), (None, &TypeModel::Model(sel("agy", NEON)), Some("2026-12-15T10:00:00+08:00")));
    assert_eq!(serde_json::to_value(agy).unwrap(), json!({"default": null, "code": {"provider": "agy", "model": NEON, "options": {}}, "general": "runner_default", "updated_at": "2026-12-15T10:00:00+08:00"}));
    assert_eq!(serde_json::to_value(&cfg.models_by_runner["external:t3"]).unwrap(), json!({"default": null, "code": null, "general": null, "updated_at": null}));
    assert_eq!(config::models_for(&cfg, "external:t3"), ModelsConfig::default(), "an empty entry is authoritative: no legacy fall-through");
    assert_eq!(config::models_for(&cfg, "codex"), cfg.models, "no entry ⇒ legacy block");
    assert_eq!(config::models_for(&cfg, ""), cfg.models, "empty runner id ⇒ legacy block");
    assert_eq!((config::models_path(&cfg, "agy"), config::models_path(&cfg, "codex")), ("coding_loop.models_by_runner.agy".to_string(), "coding_loop.models".to_string()));
}

#[test]
fn active_runner_entry_wins_over_legacy_without_per_key_fall_through() {
    let (_tmp, r) = env();
    standard_models(&r);
    set_runner_models(&r, MOCK, json!({"code": {"provider": "claudeAgent", "model": SONNET}, "updated_at": "2026-12-15T10:00:00+08:00"}));
    let (m, src) = resolve(&r, WORKTREE, None);
    assert_eq!((m.map(|m| m.model), src), (Some(SONNET.into()), TYPE_DEFAULT), "the entry's code row, not the legacy Opus");
    assert_eq!(resolve(&r, SESSION_DIR, None), (None, RUNNER_DEFAULT), "entry without general/default ⇒ runner default, legacy is not consulted");
    let card = proposals::create_session_proposal(&r, ask(None, "修 svc 每执行器")).unwrap();
    assert_eq!(model_of(&card), (Some("claudeAgent"), Some(SONNET), TYPE_DEFAULT));
    hash_ok(&card);
    let (code, out) = crate::runners::models_api(&r, None).unwrap();
    assert_eq!(code, 200);
    assert_eq!((&out["task_defaults"]["code"]["model"], &out["task_defaults"]["general"]["source"]), (&json!(SONNET), &json!(RUNNER_DEFAULT)));
}

#[test]
fn runner_without_entry_uses_the_legacy_block() {
    let (_tmp, r) = env();
    standard_models(&r);
    set_runner_models(&r, "agy", json!({"code": {"provider": "agy", "model": NEON}, "general": "runner_default"}));
    let (m, src) = resolve(&r, WORKTREE, None);
    assert_eq!((m.map(|m| m.model), src), (Some(OPUS.into()), TYPE_DEFAULT), "another runner's entry does not apply to the active mock runner");
    assert_eq!(resolve(&r, SESSION_DIR, None).0.map(|m| m.model), Some(SONNET.into()));
}

#[test]
fn preview_is_keyed_on_the_listed_runner_id() {
    let (_tmp, r) = env();
    standard_models(&r);
    set_runner_models(&r, "agy", json!({"default": {"provider": "agy", "model": "gemini-x"}, "general": "runner_default"}));
    let agy = json!({"runner_id": "agy", "providers": [{"id": "agy", "models": [{"id": "gemini-x"}]}]});
    let d = preview(&r, &agy);
    assert_eq!((&d["code"]["model"], &d["code"]["source"], &d["general"]["source"]), (&json!("gemini-x"), &json!(GLOBAL_DEFAULT), &json!(RUNNER_DEFAULT)));
    let legacy = json!({"runner_id": "", "providers": [{"id": "claudeAgent", "models": [{"id": OPUS}, {"id": SONNET}]}]});
    let d = preview(&r, &legacy);
    assert_eq!((&d["code"]["model"], &d["general"]["model"]), (&json!(OPUS), &json!(SONNET)), "empty runner id ⇒ legacy block");
    let (_, out) = crate::runners::models_api(&r, Some("external:mock")).unwrap();
    assert_eq!(out["task_defaults"]["code"]["model"], OPUS, "mock has no entry ⇒ legacy");
}

#[test]
fn stale_keys_and_skip_log_use_the_active_entry() {
    let (_tmp, r) = env();
    standard_models(&r);
    assert_eq!(stale_keys(&r, &config::load(&r)), Vec::<&str>::new());
    set_runner_models(&r, MOCK, json!({"default": {"provider": "antigravity", "model": "gemini-retired"}, "code": {"provider": "claudeAgent", "model": OPUS}}));
    assert_eq!(stale_keys(&r, &config::load(&r)), vec!["default"], "the legacy block is clean; the active entry is not");
    assert_eq!(resolve(&r, SESSION_DIR, None), (None, RUNNER_DEFAULT));
    assert!(util::read_text(&r.join("state/events.log")).unwrap().contains("coding_loop.models_by_runner.external:mock.default = antigravity/gemini-retired"));
}
