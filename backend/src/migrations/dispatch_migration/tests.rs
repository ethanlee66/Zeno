use super::*;
use crate::{
    base::testkit::root_with_domains,
    data::{
        card_store::{read_proposal, update_proposal},
        records::{card::{CREATED_BY_DISPATCH, ChatFollowupRef, SessionExecutionReceipt, SpawnRef}, dispatch::State},
    },
    work::{dispatch_records as store, proposals::{self, CreateSessionProposalInput}},
};
use std::collections::BTreeMap;

struct Env { _tmp: tempfile::TempDir, root: PathBuf }
impl Env {
    fn r(&self) -> &Path { &self.root }
    /// An old card, changed by `f` after it was created.
    fn card(&self, title: &str, f: impl FnOnce(&mut ActionProposal)) -> String {
        let p = proposals::create_session_proposal(self.r(), CreateSessionProposalInput {
            domain: "work".into(), created_by: "ask_zeno".into(), title: title.into(), prompt: "p".into(), workspace_kind: Some("session_dir".into()), ..Default::default()
        }).unwrap();
        update_proposal(self.r(), "work", &p.id, |d| { f(d); true });
        p.id
    }
    fn status(&self, id: &str) -> String { read_proposal(self.r(), "work", id).unwrap().unwrap().status }
    fn events(&self) -> Value { util::read_json(&self.root.join(EVENTS)) }
    /// Every file below the root except locks: path → bytes.
    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut dirs = vec![self.root.clone()];
        while let Some(dir) = dirs.pop() {
            for p in files(&dir) {
                if p.is_dir() { dirs.push(p); } else if p.extension().is_none_or(|e| e != "lock") { out.insert(p.strip_prefix(&self.root).unwrap().to_string_lossy().into_owned(), fs::read(&p).unwrap()); }
            }
        }
        out
    }
}
fn started(d: &mut ActionProposal, session: &str) {
    d.status = "executed".into();
    d.receipt = Some(SessionExecutionReceipt { runner_id: "external:stub".into(), session_id: session.into(), executed_at: util::iso_now(), ..Default::default() });
}
fn ended(d: &mut ActionProposal, session: &str) { started(d, session); d.receipt.as_mut().unwrap().harvested_at = Some(util::iso_now()); }
fn spawn(run: &str) -> Option<SpawnRef> { Some(SpawnRef { chat_session: "s_mig00001".into(), run_id: run.into(), ..Default::default() }) }

const TODO: &str = "# Work\n\n## 🟡 进行中\n- [ ] `[P1]` **交付报告** #周报 `status:awaiting_confirmation`\n  - 说明里提到 `status:awaiting_confirmation` 的写法\n- [ ] 第二件 `due:2026-12-30` `status: Awaiting_Confirmation` `id:fixed-one`\n- [ ] 普通待办\n\n## ✅ 已完成\n- [x] 作废 `status:rejected`\n";

fn env() -> Env {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work"}, {"id": "side", "label": "Side", "is_default": true}]));
    Env { root: fs::canonicalize(tmp.path()).unwrap(), _tmp: tmp }
}
/// A root as an earlier version left it: `(env, pending card, running spawn, its finished sibling, running card)`.
fn old_root() -> (Env, String, String, String, String) {
    let e = env();
    let w = |rel: &str, v: Value| util::write_json(&e.root.join(rel), &v).unwrap();
    let pending = e.card("还没批准", |d| { d.auto_state = Some("queued".into()); });
    let running = e.card("旧子任务", |d| { started(d, "sess-run"); d.spawn = spawn("r_old1"); });
    let sibling = e.card("同批已完成", |d| { ended(d, "sess-done"); d.spawn = spawn("r_old1"); });
    let card = e.card("从卡片启动", |d| { started(d, "sess-card"); d.chat_followup = Some(ChatFollowupRef { chat_session: "s_mig00001".into(), ..Default::default() }); });
    w("state/task_groups/work/g_1.json", json!({"id": "g_1", "domain": "work", "status": "running", "children": [running], "goal": "g"}));
    w("state/task_groups/all/g_2.json", json!({"id": "g_2", "domain": "all", "status": "done"}));
    w("state/task_groups/all/g_3.json", json!({"id": "g_3", "domain": "all", "status": "pending"}));
    w(EVENTS, json!({"triage": {"x": 1}, "coding_loop": {"enabled": true, "auto_mode": {"domains": {"work": "auto"}, "max_running": 5, "paused": true}}, "auto_session_proposals": {"enabled": true}}));
    for f in ["state/auto_queue.json", "state/auto_refresh.json", "state/proposals/work/auto_seen.idx", "state/proposals/side/auto_guard.idx"] { w(f, json!({})); }
    util::atomic_write(&e.root.join("todos/work.md"), TODO.as_bytes()).unwrap();
    (e, pending, running, sibling, card)
}

#[test]
fn a_dry_run_writes_nothing_and_names_no_content() {
    let (e, ..) = old_root();
    let before = e.snapshot();
    let out = run(e.r(), false).unwrap();
    assert_eq!(e.snapshot(), before);
    assert!(out.contains("预演") && out.contains("todos/work.md：2 条"), "{out}");
    for private in ["还没批准", "旧子任务", "交付报告", "s_mig00001"] { assert!(!out.contains(private), "{out}"); }
    assert_eq!(run(env().r(), false).unwrap(), "派活：无需迁移\n");
}

#[test]
fn migrates_once_and_a_second_run_changes_nothing() {
    let (e, pending, running, sibling, card) = old_root();
    let r = e.r();
    let originals = e.snapshot();
    let log = migrate(r).unwrap();
    assert!(log.iter().any(|l| l.contains("备份")) && !log.join("\n").contains("交付报告"), "{log:?}");

    assert_eq!([&pending, &running, &sibling, &card].map(|id| e.status(id)), ["expired", "executed", "executed", "executed"]);
    let group = |rel: &str| s(&util::read_json(&r.join("state/task_groups").join(rel))["status"]);
    assert_eq!((group("work/g_1.json"), group("all/g_2.json"), group("all/g_3.json")), ("cancelled".into(), "done".into(), "cancelled".into()));
    assert_eq!(e.events(), json!({"triage": {"x": 1}, "coding_loop": {"enabled": true, "queue": {"max_running": 5, "paused": true}}}));
    let settings = dispatch::queue::settings(r);
    assert!(settings.max_running == 5 && settings.paused);
    for f in ["state/auto_queue.json", "state/auto_refresh.json", "state/proposals/work/auto_seen.idx", "state/proposals/side/auto_guard.idx"] { assert!(!r.join(f).exists(), "{f}"); }
    // Only the token goes (it never counted for a to-do's id, so sessions still find theirs); text that merely mentions
    // it stays, and the to-dos stay open.
    let md = fs::read_to_string(r.join("todos/work.md")).unwrap();
    assert_eq!(md, TODO.replacen(" `status:awaiting_confirmation`", "", 1).replace(" `status: Awaiting_Confirmation`", ""));
    let todos = Todos::new(r).list("work", true).unwrap();
    assert_eq!(todos.iter().map(|t| t.done).collect::<Vec<_>>(), [false, false, false, true]);
    assert_eq!(todos[0].id, util::sha(format!("work|{}", crate::data::todos::normalize_core("`[P1]` **交付报告** ")), 10));

    // The running ones report through a record now, the finished sibling together with its batch.
    let recs = store::dispatches(r);
    let of = |id: &str| recs.iter().find(|d| d.proposal_id.as_deref() == Some(id)).unwrap_or_else(|| panic!("{id}: {recs:?}"));
    assert!(recs.len() == 3 && recs.iter().all(|d| d.state == State::Running && d.chat_session == "s_mig00001"), "{recs:?}");
    assert!(of(&running).run_id == "r_old1" && of(&sibling).run_id == "r_old1" && of(&card).run_id != "r_old1");
    assert_eq!(store::children(r).len(), 3);

    // Every changed file is in the backup as it was.
    let dir = files(&r.join("state/backups")).into_iter().find(|p| p.file_name().unwrap().to_string_lossy().starts_with("dispatch-")).unwrap();
    for f in [EVENTS, "todos/work.md", "state/task_groups/work/g_1.json", "state/auto_queue.json", &format!("state/proposals/work/{pending}.json"), &format!("state/proposals/work/{running}.json")] {
        assert_eq!(fs::read(dir.join(f)).ok().as_ref(), originals.get(f), "{f}");
    }
    let after = e.snapshot();
    assert_eq!(migrate(r).unwrap(), Vec::<String>::new());
    assert_eq!(run(r, true).unwrap(), "派活：无需迁移\n");
    assert_eq!(e.snapshot(), after);
}

#[test]
fn a_cut_off_run_is_completed_and_newer_values_win() {
    let (e, pending, ..) = old_root();
    let r = e.r();
    // Planned, then the owner's file changed and part of the work was done by someone else.
    let plan = plan(r).unwrap();
    util::write_json(&r.join(EVENTS), &json!({"coding_loop": {"queue": {"max_running": 2}, "auto_mode": {"max_running": 5, "paused": "yes"}}})).unwrap();
    fs::write(r.join("todos/work.md"), "# Work\n\n## 🟡 进行中\n- [ ] 新写的一条\n").unwrap();
    fs::remove_file(r.join("state/auto_queue.json")).unwrap();
    update_proposal(r, "work", &pending, |d| { started(d, "sess-late"); true });
    plan.apply(r).unwrap();
    assert_eq!(e.events()["coding_loop"], json!({"queue": {"max_running": 2}}), "a value set since then is kept, a broken one is not carried over");
    assert!(fs::read_to_string(r.join("todos/work.md")).unwrap().contains("新写的一条"));
    assert_eq!(e.status(&pending), "executed", "a card started meanwhile is left alone");
    assert!(migrate(r).unwrap().is_empty());
}

#[test]
fn an_unreadable_settings_file_stops_it_before_the_first_write() {
    let (e, ..) = old_root();
    fs::write(e.root.join(EVENTS), "{ not json").unwrap();
    let before = e.snapshot();
    assert!(migrate(e.r()).unwrap_err().contains(EVENTS));
    assert_eq!(e.snapshot(), before);
}

#[test]
fn reported_old_finished_and_zenos_own_sessions_are_left_alone() {
    let e = env();
    let r = e.r();
    e.card("已汇报", |d| { started(d, "a"); d.spawn = spawn("r_1").map(|x| SpawnRef { followup_at: Some(util::iso_now()), ..x }); });
    e.card("早已结束", |d| { ended(d, "b"); d.spawn = spawn("r_2"); });
    e.card("很久没有动静", |d| { started(d, "c"); d.spawn = spawn("r_3"); d.receipt.as_mut().unwrap().executed_at = "2020-01-01T00:00:00+00:00".into(); });
    e.card("主人自己启动", |d| started(d, "d"));
    let own = e.card("Zeno 正在启动", |d| d.created_by = CREATED_BY_DISPATCH.into());
    assert!(migrate(r).unwrap().is_empty() && store::dispatches(r).is_empty());
    assert_eq!(e.status(&own), "pending_approval");
}

#[test]
fn a_paired_phone_withdraws_the_notice_of_an_expired_card() {
    use crate::data::attention::read_after;
    let e = env();
    let r = e.r();
    util::write_json(&r.join("config/remote.json"), &json!({"enabled": true, "port": 3724, "allowed_hosts": ["mac.example.ts.net"]})).unwrap();
    let pending = e.card("还没批准", |_| {});
    let cursor = read_after(r, "").unwrap().cursor;
    migrate(r).unwrap();
    let rows = read_after(r, &cursor).unwrap().events;
    assert!(rows.len() == 1 && rows[0].kind == "resolved" && rows[0].resolves.as_deref() == Some("session_proposal") && rows[0].ref_id == pending);
}
