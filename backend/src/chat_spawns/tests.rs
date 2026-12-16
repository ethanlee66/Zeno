use super::*;
use crate::{auto_mode, chat, chat_runlog::{RunLog, RunLogInit}, testkit::root_with_domains, util};
use std::{fs, path::PathBuf};

struct Env { _tmp: tempfile::TempDir, root: PathBuf }
impl Env {
    fn r(&self) -> &Path { &self.root }
    fn card(&self, dom: &str, id: &str) -> ActionProposal { proposals::read_proposal(&self.root, dom, id).unwrap().unwrap() }
    fn starts(&self) -> usize { fs::read_dir(self.root.join("starts")).map(|d| d.count()).unwrap_or(0) }
    fn set_auto(&self, auto_mode: Value) {
        let mut doc = util::read_json(&self.root.join("config/events.json"));
        doc["coding_loop"]["auto_mode"] = auto_mode;
        util::write_json(&self.root.join("config/events.json"), &doc).unwrap();
    }
    fn allow(&self, on: bool) {
        let path = self.root.join("config/runtime.json");
        let mut doc = util::read_json(&path);
        doc["task_runner"]["external"]["stub"]["allow_spawn"] = json!(on);
        util::write_json(&path, &doc).unwrap();
    }
    fn turn(&self, domain: &str, todo: Option<&str>) -> (SpawnGuard, String) {
        let run_id = format!("r_{}", crate::util::sha256(format!("{domain}{:?}", std::time::Instant::now()), 8));
        let g = register(TurnBinding { session_id: "s_spawn01".into(), run_id: run_id.clone(), domain: domain.into(), todo_id: todo.map(str::to_string), origin: "console".into() }, None);
        (g, run_id)
    }
    fn main_events(&self, kind: &str) -> usize {
        chat::read_session(&self.root, chat::MAIN_SESSION_ID).unwrap().map(|s| s.messages).unwrap_or_default().iter()
            .filter(|m| m.event_kind.as_deref() == Some(kind)).count()
    }
}

fn task(title: &str) -> Value { json!({"title": title, "prompt": format!("{title}：调研并给出推荐"), "acceptance": ["给出推荐", "注明来源", "列出风险"]}) }
fn state(out: &Spawned) -> String { s(&out.result["state"]) }

/// `work` (strict) and `side` (default), both manual; registered git repos `svc` (work), `sidesvc` (side) and `dup`
/// (both); a fake external runner (`start` records a file) that allows sub-agents.
fn env() -> Env {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "is_default": true}]));
    let r = fs::canonicalize(tmp.path()).unwrap();
    for d in ["starts", "repos/svc/.git", "repos/sidesvc/.git", "repos/dup/.git", "repos/loose/.git"] { fs::create_dir_all(r.join(d)).unwrap(); }
    fs::write(r.join("config/projects.yaml"), format!(
        "domains:\n  work:\n    active_projects:\n      - name: \"svc\"\n        path: \"{svc}\"\n      - name: \"dup\"\n        path: \"{dup}\"\n  side:\n    active_projects:\n      - name: \"sidesvc\"\n        path: \"{side}\"\n      - name: \"dup\"\n        path: \"{dup}\"\n",
        svc = r.join("repos/svc").display(), side = r.join("repos/sidesvc").display(), dup = r.join("repos/dup").display())).unwrap();
    crate::testkit::set_external_runner(&r, "stub", "bin/runner", &format!(
        "#!/bin/sh\ncase \"$1\" in\n  manifest) echo '{{\"protocol_version\":1,\"manages_worktree\":true,\"supports_followup\":true}}'; exit 0 ;;\n  status) echo '{{\"state\":\"running\"}}'; exit 0 ;;\n  start) n=$(ls '{starts}' | wc -l | tr -d ' '); cat > '{starts}'/start-$(printf %03d $n).txt; echo \"{{\\\"session_id\\\":\\\"sess-$$-$n\\\"}}\"; exit 0 ;;\n  *) exit 1 ;;\nesac\n",
        starts = r.join("starts").display()));
    util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_mode": {"domains": {}}}})).unwrap();
    let e = Env { _tmp: tmp, root: r };
    e.allow(true);
    e
}

#[test]
fn forged_and_ended_nonces_are_refused_and_the_registry_follows_the_turn() {
    let e = env(); let r = e.r();
    let forged = spawn(r, "not-a-registered-nonce", &task("伪造"));
    assert!(state(&forged) == "refused" && forged.result["proposal_id"].is_null() && forged.frame.is_none());
    let (g, _) = e.turn("work", None);
    let nonce = g.nonce.clone();
    assert!(is_registered(&nonce));
    drop(g);
    assert!(!is_registered(&nonce), "unregistered when the turn ends");
    let late = spawn(r, &nonce, &task("回合已结束"));
    assert_eq!(state(&late), "refused");
    assert_eq!(s(&late.result["reason"]), i18n::t(r, "spawn.refused.unknown_run", &[]));
    // Over HTTP too, and nothing was drafted.
    let (code, out) = spawn_api(r, &json!({"nonce": nonce, "title": "x", "prompt": "y", "acceptance": ["a", "b", "c"]})).unwrap();
    assert!(code == 200 && out["state"] == "refused");
    assert!(proposals::read_domain_proposals(r, "work").is_empty() && e.starts() == 0);
}

#[test]
fn a_spawn_in_a_manual_domain_queues_and_starts_as_chat_agent_without_full_auto_side_effects() {
    let e = env(); let r = e.r();
    let (g, run_id) = e.turn("work", None);
    // The model cannot pick a domain: `domain` is ignored.
    let mut args = task("调研供应商");
    args["domain"] = json!("side");
    let out = spawn(r, &g.nonce, &args);
    assert_eq!(state(&out), "queued", "{}", out.result);
    let id = s(&out.result["proposal_id"]);
    let card = e.card("work", &id);
    assert_eq!(card.created_by, CREATED_BY_SPAWN);
    assert_eq!(card.spawn, Some(SpawnRef { chat_session: "s_spawn01".into(), run_id: run_id.clone(), ..Default::default() }));
    assert!(card.status == "executed" && card.approved_by.as_deref() == Some(proposals::APPROVED_BY_CHAT_AGENT) && card.auto_state.as_deref() == Some("started"), "{card:?}");
    assert!(card.payload.is_session_dir(), "no repo ⇒ its own session directory");
    assert!(!auto_mode::forces_review(&card), "no forced review for chat sub-agents");
    assert_eq!(e.main_events("auto_start"), 0, "no full-auto start notification");
    assert_eq!(e.starts(), 1);
    let f = out.frame.unwrap();
    assert!(f["proposal_id"] == json!(id) && f["run_id"] == json!(run_id) && f["state"] == "queued" && f["title"] == "调研供应商", "{f}");
    // A registered repo of the turn's domain: forced into a worktree.
    let mut code = task("修复 svc");
    code["repo"] = json!("svc");
    let out = spawn(r, &g.nonce, &code);
    let card = e.card("work", &s(&out.result["proposal_id"]));
    assert!(card.payload.use_worktree && card.payload.kind() == task_session::WORKTREE, "{card:?}");
}

#[test]
fn ineligible_targets_bad_arguments_paused_queue_and_disallowed_runners_are_refused_without_cards() {
    let e = env(); let r = e.r();
    let (g, _) = e.turn("work", None);
    let refused_with = |args: Value, key: &str| {
        let out = spawn(r, &g.nonce, &args);
        assert_eq!(state(&out), "refused", "{key}: {}", out.result);
        assert!(s(&out.result["reason"]).starts_with(&i18n::t(r, &format!("spawn.refused.{key}"), &[]).chars().take(4).collect::<String>()), "{key}: {}", out.result);
    };
    // Another domain's repository / an unregistered directory: drafted, refused, discarded.
    for repo in ["sidesvc", &r.join("repos/loose").to_string_lossy()] {
        let mut a = task("改别处");
        a["repo"] = json!(repo);
        refused_with(a, "ineligible");
    }
    refused_with(json!({"title": "x", "prompt": "y", "acceptance": ["只有一条"]}), "acceptance");
    refused_with(json!({"title": "", "prompt": "y", "acceptance": ["a", "b", "c"]}), "invalid");
    e.set_auto(json!({"domains": {}, "paused": true}));
    refused_with(task("暂停"), "paused");
    e.set_auto(json!({"domains": {}}));
    e.allow(false);
    refused_with(task("执行器未允许"), "runner");
    assert!(proposals::read_domain_proposals(r, "work").is_empty() && proposals::read_domain_proposals(r, "side").is_empty(), "no orphan cards");
    assert!(auto_mode::read_queue(r).entries.is_empty() && e.starts() == 0);
}

#[test]
fn all_view_domain_comes_from_a_unique_repository_or_the_turns_todo() {
    let e = env(); let r = e.r();
    let (g, _) = e.turn("all", None);
    let with_repo = |repo: &str| { let mut a = task("改代码"); a["repo"] = json!(repo); spawn(r, &g.nonce, &a) };
    let out = with_repo("sidesvc");
    assert_eq!(state(&out), "queued", "{}", out.result);
    assert_eq!(out.result["domain"], "side");
    assert!(!e.card("side", &s(&out.result["proposal_id"])).inferred_domain);
    for (out, why) in [(with_repo("dup"), "registered in two domains"), (spawn(r, &g.nonce, &task("无仓库")), "no repository, no todo")] {
        assert!(state(&out) == "refused" && s(&out.result["reason"]) == i18n::t(r, "spawn.refused.domain", &[]), "{why}: {}", out.result);
    }
    let tid = s(&Todos::new(r).add("work", "triage", "P1", "整理供应商", &json!({})).unwrap()["todo"]["id"]);
    let (g2, _) = e.turn("all", Some(&tid));
    let out = spawn(r, &g2.nonce, &task("按待办调研"));
    assert!(state(&out) == "queued" && out.result["domain"] == "work", "{}", out.result);
    assert_eq!(e.card("work", &s(&out.result["proposal_id"])).todo_id.as_deref(), Some(tid.as_str()));
    // The todo and the repository disagree: ambiguous.
    let mut a = task("矛盾");
    a["repo"] = json!("sidesvc");
    assert_eq!(state(&spawn(r, &g2.nonce, &a)), "refused");
}

#[test]
fn per_turn_cap() {
    let e = env(); let r = e.r();
    e.set_auto(json!({"domains": {}, "max_running": 10}));
    let (g, _) = e.turn("work", None);
    for i in 0..MAX_PER_TURN { assert_eq!(state(&spawn(r, &g.nonce, &task(&format!("子任务{i}")))), "queued"); }
    let over = spawn(r, &g.nonce, &task("第六个"));
    assert_eq!(s(&over.result["reason"]), i18n::t(r, "spawn.refused.turn_limit", &[("max", "5")]));
    // A new turn gets its own budget with no daily cap.
    let (g2, _) = e.turn("side", None);
    assert_eq!(state(&spawn(r, &g2.nonce, &task("新回合第一个"))), "queued");
    // Refused spawns never count: 6 cards in all.
    assert_eq!(proposals::read_domain_proposals(r, "work").len() + proposals::read_domain_proposals(r, "side").len(), 6);
}

#[test]
fn spawn_entries_respect_max_running_go_first_and_stay_queued_in_manual_domains() {
    let e = env(); let r = e.r();
    // `side` is full-auto with max_running 1; an auto card fills the slot and another waits.
    e.set_auto(json!({"domains": {"side": "auto"}, "max_running": 1}));
    let draft = |title: &str| auto_mode::on_card_created(r, proposals::create_session_proposal(r, CreateSessionProposalInput {
        domain: "side".into(), created_by: "ask_zeno".into(), title: title.into(), prompt: "做事".into(), workspace_kind: Some("session_dir".into()), ..Default::default()
    }).unwrap());
    let running = draft("自动一");
    let waiting = draft("自动二");
    assert!(running.status == "executed" && waiting.auto_state.as_deref() == Some("queued"));
    let (g, _) = e.turn("work", None);
    let a = spawn(r, &g.nonce, &task("子任务甲"));
    let b = spawn(r, &g.nonce, &task("子任务乙"));
    let (a, b) = (s(&a.result["proposal_id"]), s(&b.result["proposal_id"]));
    assert!(e.card("work", &a).status == "pending_approval" && e.card("work", &b).auto_state.as_deref() == Some("queued"), "no free slot");
    let order: Vec<String> = auto_mode::read_queue(r).entries.iter().map(|x| x.id.clone()).collect();
    assert_eq!(order, vec![a.clone(), b.clone(), waiting.id.clone()], "sub-agents ahead of auto-triage entries");
    // `work` is manual: the pump keeps the sub-agent entries (never parked as domain_manual).
    assert!(auto_mode::pump(r).is_empty());
    assert_eq!(auto_mode::read_queue(r).entries.len(), 3);
    assert!(e.card("work", &a).auto_note.is_none());
    // Slot freed ⇒ the first sub-agent starts, one at a time.
    proposals::update_proposal(r, "side", &running.id, |d| { d.receipt.as_mut().unwrap().harvested_at = Some(crate::util::iso_now()); true }).unwrap();
    assert_eq!(auto_mode::pump(r), vec![a.clone()]);
    assert_eq!(e.card("work", &a).approved_by.as_deref(), Some(proposals::APPROVED_BY_CHAT_AGENT));
    // The runner gate is checked again at start.
    proposals::update_proposal(r, "work", &a, |d| { d.receipt.as_mut().unwrap().harvested_at = Some(crate::util::iso_now()); true }).unwrap();
    e.allow(false);
    assert_eq!(auto_mode::pump(r), vec![waiting.id.clone()], "the refused sub-agent is skipped; full-auto entries still flow");
    let refused = e.card("work", &b);
    assert!(refused.status == "pending_approval" && refused.auto_state.as_deref() == Some(auto_mode::MANUAL), "{refused:?}");
}

#[test]
fn spawn_frames_reach_the_run_log_without_making_the_turn_wait_for_the_owner() {
    let e = env(); let r = e.r();
    let log = RunLog::start(RunLogInit { session_id: "s_spawn01".into(), domain: "work".into(), todo_id: None, origin: "console".into(), user: json!({"text": "派"}), permission_url: None });
    let g = register(TurnBinding { session_id: "s_spawn01".into(), run_id: log.run_id.clone(), domain: "work".into(), todo_id: None, origin: "console".into() }, Some(log.clone() as Arc<dyn ChatEventSink>));
    let mut body = task("经 HTTP 派出");
    body["nonce"] = json!(g.nonce);
    let (code, out) = spawn_api(r, &body).unwrap();
    assert!(code == 200 && out["state"] == "queued", "{out}");
    let f = log.frames().into_iter().find(|f| f.event == "spawn").expect("spawn frame");
    assert!(f.data["proposal_id"] == out["proposal_id"] && f.data["run_id"] == json!(log.run_id));
    assert!(!log.frames().iter().any(|f| f.event == "proposal"));
    log.push("done", json!({"ok": true, "full_text": "已派出", "proposals": []}));
    assert!(!log.outcome().needs_owner(), "a sub-agent does not wait for the owner");
    // Nor does its card hold the session's message queue.
    let card = e.card("work", &s(&out["proposal_id"]));
    assert_eq!(card.session_id.as_deref(), Some("s_spawn01"));
    let pending = proposals::update_proposal(r, "work", &card.id, |d| { d.status = "pending_approval".into(); true }).unwrap();
    assert!(pending.spawn.is_some() && !crate::chat_queue::session_pending(r, "s_spawn01"));
    proposals::update_proposal(r, "work", &card.id, |d| { d.spawn = None; true }).unwrap();
    assert!(crate::chat_queue::session_pending(r, "s_spawn01"), "an ordinary pending card still does");
}
