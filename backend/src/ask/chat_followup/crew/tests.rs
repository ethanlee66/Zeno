//! A crew's job from the owner's message to the report (`docs/design/crews.md` §10), with a fake Claude Code in a real
//! repository and a canned model as the lead.
use super::*;
use crate::{
    ask::chat_followup::{ask_attached, enable, forget, ready_batches, tick_at},
    base::{testkit::{root_with_domains, write_exec_script, write_repos}, util::s},
    data::{chat_turns::{self, TurnBinding}, crews as config, records::{chat::ChatRecord, crew::{Crew, CrewStep, CrewTurn}}},
    engines::brain::fast::test_support::{canned_server_with_timeout, sse},
    work::{crews::api as crew_api, dispatch::api, proposals::design, sessions},
};
use std::{cell::Cell, fs, process::Command, thread::JoinHandle};

const MEMBERS: [(&str, &str, &str, &str); 3] = [("backend", "后端", "build", "后端代码、接口和数据库"), ("frontend", "前端", "build", "前端代码和界面"), ("tester", "测试", "check", "检查命令与真页面验收")];
mod places;

const CHECKS: [&str; 3] = ["接口有测试", "页面能打开", "文案正确"];

struct Env { _tmp: tempfile::TempDir, root: PathBuf, crew: Crew, clock: Cell<i64> }
impl Env {
    fn r(&self) -> &Path { &self.root }
    fn set(&self, max_running: u64) { util::write_json(&self.root.join("config/events.json"), &json!({"coding_loop": {"queue": {"max_running": max_running}}})).unwrap(); }
    fn lead(&self) -> &str { &self.crew.chat_session }
    fn tick(&self) {
        self.clock.set(self.clock.get() + 1);
        tick_at(&self.root, Utc::now() + chrono::Duration::seconds(11 * self.clock.get()));
    }
    /// The lead's answers in order: each model call gets the next one.
    fn model(&self, answers: Vec<String>) -> JoinHandle<Vec<String>> {
        let (base, server) = canned_server_with_timeout(answers.into_iter().map(|a| (200, a)).collect(), Duration::from_secs(90));
        self.brain(&base);
        server
    }
    fn brain(&self, base: &str) {
        util::write_json(&self.root.join("config/brain.json"), &json!({"mode": "disabled", "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("{base}/v1"), "model": "mock-1"}})).unwrap();
    }
    fn ask(&self, sid: &str, message: &str) {
        let body = json!({"domain": "work", "session_id": sid, "message": message});
        ask_attached(&self.root, &body, &ChatTicket::new(&body), Box::new(|_| true));
    }
    /// What a turn of the lead dispatches: a turn of its own each time.
    fn turn(&self, job: Option<&str>, auto: bool, items: &[Value]) -> Vec<Value> {
        let run_id = format!("r_{}", util::sha256(format!("{items:?}{:?}", Instant::now()), 16));
        let crew = Some(CrewTurn { crew_id: self.crew.id.clone(), job_id: job.map(str::to_string), auto, ..Default::default() });
        let g = chat_turns::register(TurnBinding { session_id: self.lead().into(), run_id, domain: "work".into(), todo_id: None, origin: "console".into(), crew }, None);
        dispatch::dispatch(&self.root, &g.nonce, items).unwrap().into_iter().map(|o| o.result).collect()
    }
    fn owner(&self, members: &[&str]) -> Vec<String> {
        let items: Vec<Value> = members.iter().map(|m| step(m)).collect();
        self.turn(None, false, &items).iter().map(|o| { assert_eq!(o["state"], "waiting", "{o}"); s(&o["dispatch_id"]) }).collect()
    }
    fn rec(&self, id: &str) -> Dispatch { store::dispatch(&self.root, id).unwrap() }
    fn states(&self, ids: &[String]) -> Vec<State> { ids.iter().map(|id| self.rec(id).state).collect() }
    fn running(&self) -> Vec<Dispatch> { store::dispatches(&self.root).into_iter().filter(|d| d.crew.is_some() && d.state == State::Running).collect() }
    fn session(&self, d: &Dispatch) -> ActionProposal { views::session(&self.root, d).expect("session") }
    /// Ends the turn of the one member at work: it says `reply` and commits `file`.
    fn work(&self, member: &str, reply: &str, file: Option<&str>) -> Dispatch {
        assert_eq!(self.busy(), [member], "exactly one at work");
        self.finish(member, reply, file)
    }
    /// The members at work.
    fn busy(&self) -> Vec<String> { self.running().into_iter().map(|d| d.crew.unwrap().member_id).collect() }
    /// [`Env::work`] while others may be at work too.
    fn finish(&self, member: &str, reply: &str, file: Option<&str>) -> Dispatch {
        let d = self.running().into_iter().find(|d| d.crew.as_ref().unwrap().member_id == member).expect("at work");
        fs::write(self.root.join("reply"), json!(reply).to_string()).unwrap();
        fs::write(self.root.join("change"), file.unwrap_or_default()).unwrap();
        crate::tools::turn_host::run_worker(&self.root, d.runner_session_id.as_deref().unwrap()).unwrap();
        self.tick();
        self.rec(&d.id)
    }
    /// What the nth turn of a member was told.
    fn prompt(&self, n: usize) -> String { fs::read_to_string(self.root.join("prompts").join(n.to_string())).unwrap() }
    fn reports(&self) -> Vec<ChatRecord> {
        chat_messages(&self.root, self.lead()).into_iter().filter(|m| m.role == ROLE_SUBAGENT_REPORT).collect()
    }
}
fn chat_messages(root: &Path, sid: &str) -> Vec<ChatRecord> { store_chat::load(root, sid).unwrap().map(|s| s.messages).unwrap_or_default() }

fn step(member: &str) -> Value { json!({"member": member, "message": format!("{member} 做它的部分"), "acceptance": CHECKS}) }
fn says(text: &str) -> String { sse(&[json!({"model": "mock-1", "choices": [{"delta": {"content": text}}]})]) }
fn sends(items: Value) -> String {
    sse(&[json!({"model": "mock-1", "choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": dispatch::tools::DISPATCH, "arguments": json!({"items": items}).to_string()}}]}}]})])
}
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Workspace `work` with the repository `shop` and its crew; the follow-up channel is on.
fn env() -> Env {
    let tmp = root_with_domains(json!([{"id": "work", "label": "Work", "is_default": true}, {"id": "side", "label": "Side"}]));
    let r = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir_all(r.join("prompts")).unwrap();
    for name in ["shop", "other", "blog"] {
        let repo = r.join("code").join(name);
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "init"]);
    }
    write_repos(&r, json!([("work", "shop"), ("work", "other"), ("side", "blog")].map(|(ws, n)| json!({"workspace": ws, "name": n, "path": r.join("code").join(n).to_string_lossy()}))));
    let bin = write_exec_script(&r, "bin/claude", &r#"#!/bin/sh
n=$(ls 'ROOT/prompts' | wc -l | tr -d ' ')
case "$*" in *--input-format*) IFS= read -r line; printf '%s' "$line" > "ROOT/prompts/$n" ;; *) cat > "ROOT/prompts/$n" ;; esac
f=$(cat 'ROOT/change')
if [ -n "$f" ]; then echo "$n" > "$f"; git add -A; git -c user.name=t -c user.email=t@example.com commit -q -m "$f"; fi
echo '{"type":"system","subtype":"init","session_id":"claude-d-1"}'
printf '{"type":"result","subtype":"success","is_error":false,"session_id":"claude-d-1","result":%s}\n' "$(cat 'ROOT/reply')"
"#.replace("ROOT", &r.to_string_lossy()));
    let mut rt = util::read_json(&r.join("config/runtime.json"));
    (rt["task_runner"]["active"], rt["task_runner"]["runners"]) = (json!("claude"), json!({"claude": {"binary": bin}}));
    util::write_json(&r.join("config/runtime.json"), &rt).unwrap();
    let (code, out) = crew_api::save_api(&r, &json!({"repo": "shop", "members": MEMBERS.map(|(id, name, kind, duty)| json!({"id": id, "name": name, "kind": kind, "duty": duty}))})).unwrap();
    assert_eq!(code, 200, "{out}");
    let crew: Crew = serde_json::from_value(out["crew"].clone()).unwrap();
    enable(&r);
    let e = Env { _tmp: tmp, root: r, crew, clock: Default::default() };
    e.set(10);
    // Reports nobody waits for go to the main session.
    e.brain("http://127.0.0.1:9");
    e
}

#[test]
fn a_job_runs_from_one_message_to_the_report_and_goes_back_once_by_itself() {
    let e = env(); let r = e.r();
    let server = e.model(vec![
        sends(json!([step("backend"), step("frontend"), step("tester")])), says("开工"),
        sends(json!([{"member": "frontend", "message": "价格显示成空白，改成两位小数", "acceptance": CHECKS, "job_id": "j_made_up"}, step("tester")])), says("测试没通过，让前端返工"),
        says("做好了，打回过一次，尚未推送"),
    ]);
    crew_api::amend_api(r, &json!({"id": e.crew.id, "brief": format!("先写测试，代码在 {}/server", e.crew.repo)})).unwrap();
    e.ask(e.lead(), "给商品页加上价格");
    assert_eq!(e.running().len(), 1, "{:?}", chat_messages(r, e.lead()));
    // The other steps wait, whatever the limit allows.
    let be = e.work("backend", "接口加好了", Some("api.txt"));
    let fe = e.work("frontend", "页面加好了", Some("page.txt"));
    let bad = e.work("tester", "点开商品页，价格是空白\n\nverdict: fail", None);
    assert!(e.reports().len() == 1 && bad.result.as_deref() == Some("点开商品页，价格是空白"), "{bad:?}");
    let again = e.work("frontend", "改成两位小数了", Some("page2.txt"));
    let good = e.work("tester", "`npm test`\n12 passed\n\nverdict: pass", None);
    let asked = server.join().unwrap();
    assert!(e.reports().len() == 2 && e.running().is_empty() && ready_batches(r, None, Utc::now()).is_empty());
    assert!(chat_messages(r, e.lead()).last().unwrap().content.contains("做好了"));
    e.tick();
    assert_eq!(e.reports().len(), 2, "nothing is reported twice");

    // What the console shows of it: whose step each row is, and that it can be handed over until someone goes on.
    let shown: Vec<Value> = dispatch::views::spawn_rows(r, e.lead(), &be.run_id, |_| None).iter().map(|x| json!([x["member"]["id"], x["member"]["failed"]])).collect();
    assert_eq!(json!(shown), json!([["backend", false], ["frontend", false], ["tester", true]]));
    let lead = || chat::list_sessions(r, None).unwrap()["sessions"].as_array().unwrap().iter().find(|x| x["id"] == e.lead()).unwrap().clone();
    let delivery = lead()["crew"]["deliveries"][0].clone();
    assert!(delivery["member_id"] == "frontend" && delivery["proposal_id"] == json!(fe.proposal_id) && delivery["branch"] == json!(e.session(&fe).receipt.unwrap().branch), "{delivery}");
    assert!(lead()["children"].as_array().unwrap().iter().all(|c| c["member"]["failed"] == false), "{}", lead());

    // One job, numbered steps, one worktree and branch for three sessions.
    let all = [&be, &fe, &bad, &again, &good];
    let steps: Vec<&CrewStep> = all.iter().map(|d| d.crew.as_ref().unwrap()).collect();
    assert_eq!(steps.iter().map(|c| (c.step, c.auto)).collect::<Vec<_>>(), [(1, false), (2, false), (3, false), (4, true), (5, true)]);
    assert!(steps.iter().all(|c| c.job_id == steps[0].job_id));
    assert_eq!((steps[2].verdict, steps[4].verdict, steps[0].verdict), (Some(Verdict::Fail), Some(Verdict::Pass), None));
    assert!(again.proposal_id == fe.proposal_id && good.proposal_id == bad.proposal_id && be.proposal_id != fe.proposal_id && fe.proposal_id != bad.proposal_id);
    let place = |d: &Dispatch| { let rc = e.session(d).receipt.unwrap(); (rc.worktree_path.unwrap(), rc.branch, rc.base_sha) };
    assert!(place(&be) == place(&fe) && place(&fe) == place(&bad) && place(&be).1.is_some(), "{:?} {:?}", place(&be), place(&fe));
    for f in ["api.txt", "page.txt", "page2.txt"] { assert!(Path::new(&place(&be).0).join(f).is_file(), "{f}"); }
    // A member's changes are its own.
    assert_eq!(fe.verification.as_ref().map(|v| v.changed_files.clone()), Some(vec!["page.txt".to_string()]));
    assert_eq!(again.verification.as_ref().map(|v| v.changed_files.clone()), Some(vec!["page2.txt".to_string()]));
    assert!(bad.verification.as_ref().is_some_and(|v| !v.code_changed), "{:?}", bad.verification);
    // What the members were told.
    assert!(e.prompt(0).contains("「shop」小队的后端"), "{}", e.prompt(0));
    assert!(e.prompt(0).contains("提交到当前分支") && !e.prompt(0).contains("前面各步的交接"));
    assert!(e.prompt(1).contains("接口加好了") && e.prompt(1).contains(untrusted::BEGIN), "{}", e.prompt(1));
    assert!(e.prompt(2).contains("verdict: pass") && e.prompt(2).contains("不改代码") && e.prompt(2).contains("页面加好了"));
    for known in ["先写测试，代码在 server", "主人的原话", "给商品页加上价格", "接口加好了"] { assert!(e.prompt(2).contains(known), "{known}: {}", e.prompt(2)); }
    assert!(e.prompt(3).contains("两位小数") && e.prompt(3).contains(CHECKS[0]) && !e.prompt(3).contains("「shop」小队"));
    // In its own session a member gets what is new: the steps after its last one, and no words the owner did not say now.
    assert!(e.prompt(3).contains("价格是空白") && e.prompt(3).contains("先写测试") && !e.prompt(3).contains("接口加好了") && !e.prompt(3).contains("给商品页加上价格"), "{}", e.prompt(3));
    assert!(steps.iter().map(|c| c.asked.as_deref()).eq([Some("给商品页加上价格"); 3].into_iter().chain([None; 2])), "{steps:?}");
    assert!(e.prompt(4).contains("verdict: pass"));
    // What the lead was told: its members on the owner's turn, the job and the first request in every report.
    for (n, wants) in [(0, vec!["给商品页加上价格", "`tester`", "job_id"]), (2, vec!["给商品页加上价格", "检查没通过", "价格是空白", "page.txt"]), (4, vec!["给商品页加上价格", "检查通过", "前端 1/2"])] {
        for want in wants { assert!(asked[n].contains(want), "call {n} lacks {want}: {}", asked[n]); }
    }
    // A report turn may send work, but not change the crew.
    let offered = |n: usize, tool: &str| serde_json::from_str::<Value>(&asked[n]).unwrap()["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == tool);
    assert!(offered(0, dispatch::tools::CREW) && offered(4, dispatch::tools::DISPATCH) && !offered(4, dispatch::tools::CREW));
}

/// The sentence "Open PR" in the console sends is the owner's, and the only thing that unlocks the push.
#[test]
fn open_pr_sends_words_that_authorize_it() {
    let e = env(); let r = e.r();
    e.owner(&["backend", "tester"]);
    let server = e.model(vec![says("好了")]);
    e.work("backend", "好了", Some("one.txt"));
    let lead = || chat::list_sessions(r, None).unwrap()["sessions"].as_array().unwrap().iter().find(|x| x["id"] == e.lead()).unwrap().clone();
    assert!(lead()["crew"]["deliveries"] == json!([]), "not before the check");
    e.work("tester", "都好\nverdict: pass", None);
    server.join().unwrap();
    let to = lead()["crew"]["deliveries"][0].clone();
    for locale in ["en", "zh-CN"] {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../web/src/i18n/{locale}/crews.ts"));
        let text = fs::read_to_string(&file).unwrap();
        let said = text.lines().find_map(|l| l.trim().strip_prefix("prMessage: \"")?.strip_suffix("\",")).expect("prMessage");
        assert!(crate::data::next_input::authorizes_release(said), "{said}");
        if locale == "en" { continue; }
        let (code, out) = sessions::send_api(r, &json!({"domain": to["domain"], "proposal_id": to["proposal_id"], "message": said})).unwrap();
        assert_eq!(code, 200, "{out}");
    }
    let p = crate::data::card_store::read_proposal(r, &s(&to["domain"]), &s(&to["proposal_id"])).unwrap().unwrap();
    assert!(crate::engines::runners::managed_cli::read_meta(r, &p.receipt.unwrap().session_id).unwrap().unwrap().release_ok);
    assert_eq!(lead()["crew"]["deliveries"][0]["sent"], json!({"running": true, "url": null}), "{}", lead());

    // What came of it stays with the lead, until the member is told something else.
    let session = e.session(&e.rec(&store::dispatches(r).iter().find(|d| d.proposal_id.as_deref() == to["proposal_id"].as_str()).unwrap().id));
    fs::write(r.join("reply"), json!("推送了，PR 在这里：[#7](https://code.example.com/team/shop/pull/7)。").to_string()).unwrap();
    fs::write(r.join("change"), "").unwrap();
    crate::tools::turn_host::run_worker(r, &session.receipt.unwrap().session_id).unwrap();
    e.tick();
    assert_eq!(lead()["crew"]["deliveries"][0]["sent"], json!({"running": false, "url": "https://code.example.com/team/shop/pull/7"}), "{}", lead());
    assert_eq!(sessions::send_api(r, &json!({"domain": to["domain"], "proposal_id": to["proposal_id"], "message": "再改一下文案"})).unwrap().0, 200);
    assert!(lead()["crew"]["deliveries"] == json!([]));
}

#[test]
fn steps_after_one_that_did_not_succeed_never_start_and_are_reported_once() {
    for (how, why) in [("failed", "没有完成"), ("stopped", "停止"), ("fail", "没通过"), ("missing", "检查结论")] {
        let e = env(); let r = e.r();
        // The checker goes first here, so that every way of not succeeding has a step behind it.
        let ids = e.owner(&["tester", "backend", "frontend"]);
        let server = e.model(vec![says("停在这里")]);
        match how {
            "failed" => {
                let d = e.running().remove(0);
                store::update(r, &d.id, |d| { (d.state, d.finished_at) = (State::Failed, Some(store::now())); true });
                e.tick();
            }
            "stopped" => { assert_eq!(api::stop_api(r, &json!({"id": ids[0]})).unwrap().0, 200); e.tick(); }
            "fail" => { e.work("tester", "不行\nverdict: fail", None); }
            _ => { e.work("tester", "看起来没问题", None); }
        }
        assert_eq!(server.join().unwrap().len(), 1, "{how}");
        e.tick();
        assert_eq!(e.states(&ids)[1..], [State::NotStarted, State::NotStarted], "{how}");
        let d = e.rec(&ids[1]);
        assert!(d.reason.as_deref().is_some_and(|t| t.contains(why) && t.contains("测试")) && d.proposal_id.is_none(), "{how}: {:?}", d.reason);
        assert!(e.reports().len() == 1 && ids.iter().all(|id| e.rec(id).reported), "{how}");
    }
}

#[test]
fn the_third_time_back_is_refused_until_the_owner_says_something() {
    let e = env(); let r = e.r();
    let first = e.owner(&["frontend"]);
    e.work("frontend", "好了", None);
    let job = e.rec(&first[0]).crew.unwrap().job_id;
    let back = || e.turn(Some(&job), true, &[step("frontend")]).remove(0);
    let one = back();
    assert_eq!(one["state"], "waiting", "{one}");
    // A retry repeats the step: it neither counts nor starts over.
    let id = s(&one["dispatch_id"]);
    e.work("frontend", "断线了", None);
    store::update(r, &id, |d| { (d.state, d.finished_at) = (State::Failed, Some(store::now())); true });
    let (code, out) = api::retry_api(r, &json!({"id": id})).unwrap();
    assert_eq!(code, 200, "{out}");
    e.work("frontend", "又好了", None);
    // So does the turn after a plan.
    let mut plan = step("frontend");
    plan["plan_only"] = json!(true);
    assert_eq!(e.turn(Some(&job), true, &[plan]).remove(0)["state"], "waiting");
    let planned = e.work("frontend", "方案：换个格式化函数", None);
    assert_eq!(planned.state, State::NeedsOwner);
    let p = e.session(&planned);
    let (code, out) = design::api_send(r, &p.domain, &p.id, &json!({"expected_hash": design::plan_hash(r, &p)}), true).unwrap();
    assert_eq!(code, 200, "{out}");
    let released = e.work("frontend", "按方案改了", None);
    assert!(released.id != planned.id && released.crew.as_ref().unwrap().step == planned.crew.as_ref().unwrap().step);

    let refused = back();
    assert!(refused["state"] == "refused" && s(&refused["reason"]).contains("2 次"), "{refused}");
    assert_eq!(e.turn(Some(&job), true, &[step("backend")]).remove(0)["state"], "waiting", "counted per member");
    e.work("backend", "好了", None);
    forget(r);
    enable(r);
    assert_eq!(back()["state"], "refused", "a restart changes nothing");
    let mut go_on = step("frontend");
    go_on["job_id"] = json!(job);
    let asked = e.turn(None, false, &[go_on]).remove(0);
    assert!(asked["state"] == "waiting" && asked["job_id"] == json!(job), "{asked}");
    e.work("frontend", "好了", None);
    assert_eq!(back()["state"], "waiting");
}

#[test]
fn jobs_go_one_after_another_and_a_new_one_has_sessions_and_a_branch_of_its_own() {
    let e = env(); let r = e.r();
    let server = e.model(vec![sends(json!([step("backend")])), says("返工"), says("第一件好了")]);
    let a = e.owner(&["backend", "tester"]);
    let b = e.owner(&["backend", "tester"]);
    assert_eq!(e.states(&b), [State::Waiting, State::Waiting], "the second job waits; two steps for one member may wait");
    let first = e.work("backend", "一", Some("one.txt"));
    e.work("tester", "不行\nverdict: fail", None);
    // What is sent back goes before the next job.
    let again = e.work("backend", "一改", Some("two.txt"));
    assert!(again.crew.as_ref().unwrap().job_id == first.crew.as_ref().unwrap().job_id && again.proposal_id == first.proposal_id);
    server.join().unwrap();
    let second = e.work("backend", "二", Some("three.txt"));
    assert!(second.id == b[0] && e.rec(&a[0]).state == State::Completed);
    assert!(second.child_id == first.child_id && second.proposal_id != first.proposal_id && second.crew.as_ref().unwrap().job_id != first.crew.as_ref().unwrap().job_id);
    let place = |d: &Dispatch| { let rc = e.session(d).receipt.unwrap(); (rc.worktree_path.unwrap(), rc.branch.unwrap()) };
    let (old, new) = (place(&first), place(&second));
    assert!(old.0 != new.0 && old.1 != new.1 && !Path::new(&new.0).join("one.txt").exists(), "{old:?} {new:?}");
    assert_eq!(store::child(r, &first.child_id).unwrap().target.proposal_id, second.proposal_id);
    assert_eq!(config::get(r, &e.crew.id).unwrap().member("backend").unwrap().child_id, first.child_id);
    // The first job cannot be gone on with once its code is gone.
    git(&e.root.join("code/shop"), &["worktree", "remove", &old.0]);
    let mut more = step("backend");
    more["job_id"] = json!(first.crew.unwrap().job_id);
    let out = e.turn(None, false, &[more]).remove(0);
    assert!(out["state"] == "refused" && s(&out["reason"]).contains("清理"), "{out}");
}

#[test]
fn the_owner_cannot_start_a_second_member_and_other_topics_are_not_held_up() {
    let e = env(); let r = e.r();
    e.set(2);
    let ids = e.owner(&["backend", "frontend"]);
    let done = e.work("backend", "好了", None);
    assert_eq!(e.states(&ids), [State::Completed, State::Running]);
    let p = e.session(&done);
    let say = |message: &str| sessions::send_api(r, &json!({"domain": p.domain, "proposal_id": p.id, "message": message})).unwrap();
    let (code, out) = say("再改一处");
    assert!(code == 409 && out.to_string().contains("前端"), "{out}");
    // The place left is for anyone else.
    let g = chat_turns::register(TurnBinding { session_id: "s_other1".into(), run_id: "r_other".into(), domain: "work".into(), todo_id: None, origin: "console".into(), crew: None }, None);
    let out = dispatch::dispatch(r, &g.nonce, &[json!({"new": {"title": "别的事", "acceptance": CHECKS}, "message": "调研"}), step("tester")]).unwrap();
    assert_eq!(e.rec(&s(&out[0].result["dispatch_id"])).state, State::Running);
    assert!(out[1].result["state"] == "refused" && s(&out[1].result["reason"]).contains("组长"), "{}", out[1].result);
    e.work("frontend", "好了", None);
    let (code, out) = say("再改一处");
    assert_eq!(code, 200, "{out}");
    // Now the next step waits for the owner's turn.
    let next = e.owner(&["frontend"]);
    assert_eq!(e.states(&next), [State::Waiting]);
    fs::write(r.join("change"), "").unwrap();
    crate::tools::turn_host::run_worker(r, done.runner_session_id.as_deref().unwrap()).unwrap();
    e.tick();
    assert_eq!(e.states(&next), [State::Running]);
}

/// Messages of the owner that wait in two sessions: neither waits for the other, and the next step for both.
#[test]
fn what_the_owner_queued_for_two_members_is_sent_one_after_the_other() {
    let e = env(); let r = e.r();
    e.owner(&["backend", "frontend"]);
    let done = [e.work("backend", "好了", None), e.work("frontend", "好了", None)];
    for d in &done {
        let scope = crate::data::records::scope::Scope::session("work", d.proposal_id.as_deref().unwrap());
        sessions::queue::enqueue(r, &scope, &json!({"message": "再改一处"}), None).unwrap().unwrap();
    }
    let next = e.owner(&["tester"]);
    fs::write(r.join("change"), "").unwrap();
    for _ in 0..2 {
        assert_eq!(e.states(&next), [State::Waiting]);
        e.tick();
        let now: Vec<_> = done.iter().filter(|d| e.session(d).is_running()).collect();
        assert_eq!(now.len(), 1, "exactly one at work");
        crate::tools::turn_host::run_worker(r, now[0].runner_session_id.as_deref().unwrap()).unwrap();
        // Settles it, without starting the next one yet.
        sessions::settle::harvest_all(r, false);
    }
    e.tick();
    assert_eq!(e.states(&next), [State::Running]);
}

#[test]
fn the_steps_of_a_removed_member_never_start() {
    let e = env(); let r = e.r();
    let ids = e.owner(&["backend", "tester"]);
    assert_eq!(crew_api::amend_api(r, &json!({"id": e.crew.id, "remove": ["tester"]})).unwrap().0, 200);
    e.tick();
    assert_eq!(e.states(&ids), [State::Running, State::Stopped], "taken back by the owner, not a failure");
    assert!(e.rec(&ids[1]).reason.unwrap().contains("已移除"));
    assert_eq!(views::spawn_item(r, &e.rec(&ids[1])).member.unwrap().name, "测试", "not its id");
    let (code, out) = api::retry_api(r, &json!({"id": ids[1]})).unwrap();
    assert!(code == 409 && s(&out["error"]).contains("已移除"), "{out}");
    // The lead is still told, together with what was done.
    let server = e.model(vec![says("后端做好了，测试没有做")]);
    e.work("backend", "好了", None);
    server.join().unwrap();
    assert!(ids.iter().all(|id| e.rec(id).reported));
}

#[test]
fn a_restart_keeps_the_order_and_never_sends_twice() {
    let e = env(); let r = e.r();
    let ids = e.owner(&["backend", "frontend", "tester"]);
    forget(r);
    enable(r);
    e.tick();
    assert_eq!(e.states(&ids), [State::Running, State::Waiting, State::Waiting]);
    e.work("backend", "好了", None);
    // Cut off while the next one was being started.
    let f = e.running().remove(0);
    store::update(r, &f.id, |d| { (d.state, d.proposal_id, d.turn) = (State::Sending, None, None); true });
    forget(r);
    let server = e.model(vec![says("停在前端")]);
    enable(r);
    e.tick();
    server.join().unwrap();
    assert_eq!(e.states(&ids), [State::Completed, State::NotStarted, State::NotStarted]);
}

#[test]
fn a_plan_is_reported_while_the_rest_waits_and_they_go_on_after_the_approval() {
    let e = env(); let r = e.r();
    let mut plan = step("backend");
    plan["plan_only"] = json!(true);
    let ids: Vec<String> = e.turn(None, false, &[plan, step("frontend")]).iter().map(|o| s(&o["dispatch_id"])).collect();
    let server = e.model(vec![says("请批准方案"), says("都好了")]);
    let planned = e.work("backend", "方案：加一列", None);
    assert!(e.reports().len() == 1 && e.states(&ids) == [State::NeedsOwner, State::Waiting]);
    let p = e.session(&planned);
    assert_eq!(design::api_send(r, &p.domain, &p.id, &json!({"expected_hash": design::plan_hash(r, &p)}), true).unwrap().0, 200);
    assert_eq!(e.states(&ids)[1], State::Waiting);
    e.work("backend", "加好了", Some("col.txt"));
    e.work("frontend", "好了", None);
    server.join().unwrap();
    assert_eq!(e.reports().len(), 2);
}

#[test]
fn members_are_never_told_the_path_of_the_repository_itself() {
    let own = |text: &str| crate::work::crews::in_own_copy(&Crew { repo: "/code/shop".into(), ..Default::default() }, "/code/shop", text);
    assert_eq!(own("在 /code/shop 里改 /code/shop/server/main.js，不动 /code/shop-old/a.js"), "在 . 里改 server/main.js，不动 /code/shop-old/a.js");
    assert_eq!(own("cd /code/shop && npm test；目录 /code/shop/ 里"), "cd . && npm test；目录 ./ 里");

    let env = env();
    let item = json!({"member": "backend", "message": format!("改 {}/server/main.js", env.crew.repo), "acceptance": [format!("{} 里检查通过", env.crew.repo), "接口有测试", "文案正确"]});
    let d = env.rec(&s(&env.turn(None, false, &[item])[0]["dispatch_id"]));
    assert_eq!((d.message.as_str(), d.new.unwrap().acceptance[0].as_str()), ("改 server/main.js", ". 里检查通过"));
}

#[test]
fn a_member_is_told_the_rules_of_the_repository() {
    let e = env(); let r = e.r();
    let repo = Path::new(&e.crew.repo);
    fs::write(repo.join("CLAUDE.md"), "提交前跑检查\n").unwrap();
    fs::write(repo.join(".gitignore"), "AGENTS.md\nGEMINI.md\nCLAUDE.local.md\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "rules"]);
    fs::write(repo.join("AGENTS.md"), format!("接口写在 {}/server 里\n", e.crew.repo)).unwrap();
    fs::write(repo.join("CLAUDE.local.md"), "\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("AGENTS.md", repo.join("GEMINI.md")).unwrap();
    e.owner(&["backend"]);
    let server = e.model(vec![says("好了")]);
    e.work("backend", "好了", None);
    server.join().unwrap();
    let told = e.prompt(0);
    assert!(told.contains("先读当前目录里的 `CLAUDE.md`，") && !told.contains("提交前跑检查"), "{told}");
    assert!(told.contains("仓库的 AGENTS.md") && told.contains("接口写在 server 里") && !told.contains("仓库的 GEMINI.md") && !told.contains("仓库的 CLAUDE.local.md"), "{told}");
    assert!(!told.contains(&e.crew.repo), "{told}");
    // A repository without any says nothing.
    for f in ["CLAUDE.md", "AGENTS.md", "GEMINI.md"] { let _ = fs::remove_file(repo.join(f)); }
    let d = e.rec(&e.owner(&["frontend"])[0]);
    assert!(!crews::first_block(r, i18n::Locale::ZhCn, &d).contains("照着做"));
}

#[test]
fn a_long_job_hands_over_its_newest_results_and_the_first_and_last_words_of_the_owner() {
    let e = env(); let r = e.r();
    let said = ["先做商品页", "价格要两位小数", "再加库存"];
    let mut ids: Vec<String> = vec![];
    for (n, said) in said.iter().enumerate() {
        let job = (n > 0).then(|| e.rec(&ids[0]).crew.unwrap().job_id);
        let run_id = format!("r_said{n}");
        let g = chat_turns::register(TurnBinding { session_id: e.lead().into(), run_id, domain: "work".into(), origin: "console".into(), crew: crews::lead::owner_turn(r, e.lead(), said), ..Default::default() }, None);
        let items: Vec<Value> = (if n == 2 { vec!["tester"] } else { vec!["backend", "frontend"] }).into_iter().map(|m| { let mut i = step(m); if let Some(j) = &job { i["job_id"] = json!(j); } i }).collect();
        ids.extend(dispatch::dispatch(r, &g.nonce, &items).unwrap().into_iter().map(|o| { assert_eq!(o.result["state"], "waiting", "{}", o.result); s(&o.result["dispatch_id"]) }));
    }
    for (n, id) in ids[..4].iter().enumerate() {
        store::update(r, id, |d| { (d.state, d.result) = (State::Completed, Some(format!("第{n}步{}尾{n}", "长".repeat(3_900)))); true });
    }
    let d = crews::note_handoff(r, e.rec(&ids[4]));
    let sizes: Vec<usize> = d.context.iter().map(|c| c.chars().count()).collect();
    assert!(sizes.len() == 3 && sizes[2] > 3_900 && sizes[..2].iter().all(|n| *n <= 1_500) && sizes.iter().sum::<usize>() <= 8_000, "{sizes:?}");
    assert!((1..4).all(|n| d.context[n - 1].contains(&format!("第{n}步")) && d.context[n - 1].ends_with(&format!("尾{n}"))));
    let told = crews::first_block(r, i18n::Locale::ZhCn, &d);
    assert!(told.contains(said[0]) && told.contains(&format!("后来又说：\n{}", said[2])) && !told.contains(said[1]), "{told}");
}

#[test]
fn a_plan_first_repository_asks_for_one_plan_per_job() {
    let e = env(); let r = e.r();
    write_repos(r, json!([{"workspace": "work", "name": "shop", "path": e.crew.repo, "verify": {"require_design_first": true}}]));
    let ids = e.owner(&["backend", "frontend", "tester"]);
    let server = e.model(vec![says("请批准方案"), says("都好了")]);
    let planned = e.work("backend", "方案：加一列", None);
    assert_eq!(planned.state, State::NeedsOwner);
    let p = e.session(&planned);
    assert_eq!(design::api_send(r, &p.domain, &p.id, &json!({"expected_hash": design::plan_hash(r, &p)}), true).unwrap().0, 200);
    e.work("backend", "加好了", Some("col.txt"));
    assert_eq!(e.work("frontend", "好了", Some("page.txt")).state, State::Completed);
    assert_eq!(e.work("tester", "都通过\nverdict: pass", None).state, State::Completed);
    server.join().unwrap();
    // One that only checks has nothing to plan.
    let server = e.model(vec![says("没问题")]);
    assert_eq!(e.owner(&["tester"]).len() + ids.len(), 4);
    assert_eq!(e.work("tester", "都通过\nverdict: pass", None).state, State::Completed);
    server.join().unwrap();
    // Its check before the first change does not stand for the plan.
    e.owner(&["tester", "backend"]);
    let checked = e.work("tester", "能重现\nverdict: pass", None);
    let planned = e.work("backend", "方案：改一行", None);
    assert_eq!(planned.state, State::NeedsOwner);
    let path = |d: &Dispatch| e.session(d).receipt.unwrap().worktree_path;
    assert_eq!(path(&planned), path(&checked));
}

#[test]
fn a_report_turn_only_reaches_the_members_of_the_job_it_reports() {
    let e = env();
    let first = e.owner(&["frontend"]);
    e.work("frontend", "好了", None);
    let job = e.rec(&first[0]).crew.unwrap().job_id;
    let why = |out: &Value| { assert_eq!(out["state"], "refused", "{out}"); s(&out["reason"]) };
    let topic = json!({"new": {"title": "别的", "acceptance": CHECKS}, "message": "做"});
    assert!(why(&e.turn(Some(&job), true, std::slice::from_ref(&topic))[0]).contains("member"));
    assert_ne!(e.turn(None, false, &[topic])[0]["state"], "refused");
    let member = |change: Value| { let mut i = step("frontend"); for (k, v) in change.as_object().unwrap() { i[k] = v.clone(); } i };
    assert!(why(&e.turn(None, false, &[member(json!({"member": "designer"}))])[0]).contains("frontend"));
    assert!(why(&e.turn(None, false, &[member(json!({"job_id": "j_nope"}))])[0]).contains("j_nope"));
    assert!(why(&e.turn(None, false, &[member(json!({"topic_id": "c_1"}))])[0]).contains("topic_id"));
    let child = e.rec(&first[0]).child_id;
    assert!(why(&e.turn(None, false, &[json!({"topic_id": child, "message": "做"})])[0]).contains("member=frontend"));
    // Nothing is sent past a step that was refused.
    let out = e.turn(None, false, &[member(json!({"acceptance": ["一条"]})), step("tester")]);
    assert!(why(&out[0]).contains('3') && why(&out[1]).contains("前面一步"));
}

#[test]
fn a_crew_is_made_from_a_registered_repository_and_shows_up_on_its_topics() {
    let e = env(); let r = e.r();
    let c = &e.crew;
    assert!(c.workspace == "work" && c.repo.ends_with("code/shop") && c.members.iter().map(|m| m.id.as_str()).eq(["backend", "frontend", "tester"]), "{c:?}");
    let save = |b: Value| crew_api::save_api(r, &b).unwrap();
    for bad in [json!({}), json!({"repo": "nowhere"}), json!({"repo": r.join("code/other/.git").to_string_lossy()}), json!({"id": c.id, "members": [{"id": "../x", "name": "x"}]}), json!({"id": c.id, "name": " "})] {
        assert_eq!(save(bad.clone()).0, 400, "{bad}");
    }
    assert_eq!(save(json!({"id": "nobody", "name": "x"})).0, 404);
    let ids = e.owner(&["tester", "backend"]);
    let child = e.rec(&ids[0]).child_id;
    let (code, out) = save(json!({"id": c.id, "name": "商店", "repo": "other", "members": [{"id": "tester", "name": "验收", "kind": "check", "child_id": "c_made_up"}, {"id": "backend", "name": "后端"}]}));
    assert!(code == 200 && out["crew"]["repo"] == json!(c.repo) && out["crew"]["members"][0]["child_id"] == json!(child), "{out}");
    let rows = || { let v = chat::list_sessions(r, None).unwrap(); v["sessions"].as_array().unwrap().clone() };
    let lead = rows().into_iter().find(|x| x["id"] == json!(c.chat_session)).unwrap();
    assert!(lead["title"] == "商店" && lead["crew"]["name"] == "商店", "{lead}");
    let member = |id: &str| lead["children"].as_array().unwrap().iter().find(|x| x["member"]["id"] == id).unwrap().clone();
    assert!(member("tester")["title"] == "验收" && member("tester")["member"]["note"].is_null() && member("backend")["member"]["note"] == "等验收", "{lead}");
    // Deleting it leaves ordinary topics; what was still to come is over.
    assert_eq!(crew_api::delete_api(r, &json!({"id": c.id})).unwrap().0, 200);
    let lead = rows().into_iter().find(|x| x["id"] == json!(c.chat_session)).unwrap();
    assert!(lead.get("crew").is_none() && lead["children"].as_array().unwrap().iter().all(|x| x.get("member").is_none()));
    e.tick();
    assert!(e.states(&ids) == [State::Running, State::Stopped] && e.rec(&ids[1]).reason.unwrap().contains("已删除"));
    assert!(fs::read_dir(r.join("state/backups")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains("crews")));
    let other = crew_api::save_api(r, &json!({"repo": "other", "members": [{"id": "developer", "name": "开发"}]})).unwrap().1;
    dispatch::on_topic_deleted(r, &s(&other["crew"]["chat_session"]));
    assert!(config::list(r).is_empty());
}

#[test]
fn without_crews_nothing_changes_and_an_external_lead_is_told() {
    let e = env(); let r = e.r();
    let loc = i18n::Locale::ZhCn;
    let tools = |sid: &str| dispatch::tools::turn_tools(r, loc, sid).into_iter().map(|t| (t.name.to_string(), json!(t.parameters))).collect::<Vec<_>>();
    assert_eq!(tools("s_other1"), [(dispatch::tools::DISPATCH.to_string(), json!(dispatch::tools::dispatch_tool(loc).parameters))]);
    assert_eq!(tools(e.lead()).into_iter().map(|(n, _)| n).collect::<Vec<_>>(), [dispatch::tools::DISPATCH, dispatch::tools::CREW]);
    assert!(crate::data::mcp_binding::TOOL_NAMES.contains(&dispatch::tools::CREW), "the tool server refuses what is not on its list");
    assert!(crews::lead::owner_turn(r, "s_other1", "x").is_none());
    let turn = crews::lead::owner_turn(r, e.lead(), "x").unwrap();
    assert!(crews::lead::block(r, loc, &turn, true).contains("内置引擎"));
}

#[test]
fn a_lead_whose_engine_resumes_its_session_is_told_again() {
    let e = env(); let r = e.r();
    fs::write(r.join("reply"), json!("好").to_string()).unwrap();
    fs::write(r.join("change"), "").unwrap();
    for message in ["先聊聊", "再聊聊"] {
        let body = json!({"domain": "work", "session_id": e.lead(), "message": message, "engine": "local_cli", "provider": "claude"});
        ask_attached(r, &body, &ChatTicket::new(&body), Box::new(|_| true));
    }
    let told: Vec<String> = (0..2).map(|n| e.prompt(n)).collect();
    assert!(told.iter().all(|t| t.contains("「shop」小队的组长") && t.contains("`tester`")) && told[1].contains("再聊聊"), "{told:?}");
    assert!(told[1].chars().count() < told[0].chars().count(), "the second turn resumed");
}

#[test]
fn crew_prompt_snapshots_and_en_templates() {
    let e = env(); let r = e.r();
    let ids = e.owner(&["tester"]);
    e.work("tester", "都试过了\nverdict: pass", None);
    store::update(r, &ids[0], |d| { (d.followup_at, d.reported) = (None, false); true });
    let d = e.rec(&ids[0]);
    let ready = Ready { session: e.lead().into(), run_id: d.run_id.clone(), items: vec![d.clone()], still_open: 0 };
    let turn = crews::lead::report_turn(r, e.lead(), &ready.items).unwrap();
    let branch = e.session(&d).receipt.unwrap().branch.unwrap();
    let plain = |t: String| t.replace(&d.crew.as_ref().unwrap().job_id, "<JOB>").replace(&branch, "<BRANCH>").replace(&r.display().to_string(), "<ROOT>");
    crate::base::prompts::assert_zh_snapshot("chat_crew_followup", &plain(followup_message(r, e.lead(), &ready)), None);
    crate::base::prompts::assert_zh_snapshot("chat_crew_lead", &plain(crews::lead::block(r, i18n::Locale::ZhCn, &turn, false)), None);
    let mut rt = util::read_json(&r.join("config/runtime.json"));
    rt["locale"] = json!("en");
    util::write_json(&r.join("config/runtime.json"), &rt).unwrap();
    let ours = |t: String| t.lines().filter(|l| !["做它", "试过", "后端", "前端", "测试", CHECKS[0], CHECKS[1], CHECKS[2]].iter().any(|w| l.contains(w))).collect::<Vec<_>>().join("\n");
    crate::base::prompts::assert_en("chat_crew_followup", &ours(followup_message(r, e.lead(), &ready)));
    crate::base::prompts::assert_en("chat_crew_lead", &ours(crews::lead::block(r, i18n::Locale::En, &turn, false)));
}

fn calls_crew(args: Value) -> String {
    sse(&[json!({"model": "mock-1", "choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": dispatch::tools::CREW, "arguments": args.to_string()}}]}}]})])
}
fn hears(duty: Value, kind: Value, acceptance: Value) -> String { says(&json!({"reply": "好的", "duty": duty, "kind": kind, "acceptance": acceptance}).to_string()) }

#[test]
fn a_crew_without_members_gets_them_from_what_the_owner_tells_the_lead() {
    let e = env(); let r = e.r();
    let (code, out) = crew_api::save_api(r, &json!({"repo": "other"})).unwrap();
    assert!(code == 200 && out["crew"]["members"] == json!([]), "{out}");
    let (id, lead) = (s(&out["crew"]["id"]), s(&out["crew"]["chat_session"]));
    let block = crews::lead::block(r, i18n::Locale::ZhCn, &crews::lead::owner_turn(r, &lead, "x").unwrap(), false);
    assert!(block.contains("- 还没有队员") && block.contains("zeno_crew"), "{block}");
    // Added and sent to in the same turn: the id only exists since the first call.
    let server = e.model(vec![calls_crew(json!({"brief": "先写测试", "members": [{"name": "后端", "duty": "接口"}]})), says("加好了")]);
    e.ask(&lead, "加一个管接口的后端，以后都先写测试");
    server.join().unwrap();
    let crew = config::get(r, &id).unwrap();
    let m = crew.members[0].clone();
    assert!(crew.brief == "先写测试" && m.name == "后端" && m.duty == "接口" && m.id.starts_with("m-"), "{crew:?}");
    // Only what is named changes, and a wrong id changes nothing.
    let turn = |auto: bool, patch: Value| {
        let crew = Some(CrewTurn { crew_id: id.clone(), job_id: None, auto, ..Default::default() });
        let g = chat_turns::register(TurnBinding { session_id: lead.clone(), run_id: "r_crew".into(), domain: "work".into(), crew, ..Default::default() }, None);
        api::dispatch_api(r, &json!({"nonce": g.nonce, "crew": patch})).unwrap().1
    };
    let out = turn(false, json!({"members": [{"id": m.id, "kind": "check"}, {"name": "前端"}]}));
    assert!(out["ok"] == true && out["members"][0] == json!({"id": m.id, "name": "后端", "kind": "check", "duty": "接口"}) && out["added"].as_array().unwrap().len() == 1, "{out}");
    for (auto, patch) in [(false, json!({"members": [{"id": "nobody", "duty": "x"}]})), (false, json!({"members": [{"duty": "没有名字"}]})), (true, json!({"brief": "x"}))] {
        let out = turn(auto, patch);
        assert!(out["ok"] == false && !s(&out["error"]).is_empty(), "{out}");
    }
    assert!(turn(false, json!({"remove": [m.id]}))["ok"] == true && config::get(r, &id).unwrap().members.len() == 2, "the lead removes nobody");
    // A profile is saved by field: a duty said since it was opened stays.
    let (code, out) = crew_api::amend_api(r, &json!({"id": id, "name": "新名字", "members": [{"id": m.id, "name": "接口"}], "remove": [config::get(r, &id).unwrap().members[1].id]})).unwrap();
    assert!(code == 200 && out["crew"]["name"] == "新名字" && out["crew"]["members"].as_array().unwrap().len() == 1, "{out}");
    assert!(out["crew"]["members"][0]["name"] == "接口" && out["crew"]["members"][0]["duty"] == "接口" && out["crew"]["members"][0]["kind"] == "check", "{out}");
}

#[test]
fn a_member_learns_its_duty_in_its_own_chat_and_starts_work_from_there() {
    let e = env(); let r = e.r();
    let talk = |member: &str, text: &str| crate::ask::crew_talk::send_api(r, &json!({"id": e.crew.id, "member": member, "text": text})).unwrap();
    let member = |id: &str| config::get(r, &e.crew.id).unwrap().member(id).unwrap().clone();
    let server = e.model(vec![hears(json!("只管 api/，不改数据库"), json!("check"), json!(null)), says("不是 JSON"), hears(json!(null), json!("build"), json!(CHECKS))]);
    let (code, out) = talk("backend", "你只管 api/，不改数据库，只检查不改代码");
    assert!(code == 200 && out.get("child_id").is_none() && out["lines"][0]["owner"] == true && out["lines"][1]["text"] == "好的", "{out}");
    assert!(member("backend").duty == "只管 api/，不改数据库" && member("backend").kind == crate::data::records::crew::MemberKind::Check);
    // No usable answer: nothing is noted, so the owner can send it again.
    assert!(talk("backend", "再说一次").0 == 502 && config::talk::read(r, &e.crew.id, "backend").len() == 2);
    let (_, out) = talk("backend", "你改代码吧，现在给商品加库存");
    let child = s(&out["child_id"]);
    let asked = server.join().unwrap();
    assert!(asked[2].contains("只管 api/，不改数据库") && asked[2].contains("你只管 api/"), "{}", asked[2]);
    assert!(child == member("backend").child_id && !child.is_empty() && talk("nobody", "x").0 == 404 && talk("backend", " ").0 == 400);
    e.tick();
    let d = e.work("backend", "做完了", Some("api.txt"));
    assert!(e.prompt(0).contains("职责：只管 api/，不改数据库") && e.prompt(0).contains("现在给商品加库存"), "{}", e.prompt(0));
    // The report quotes what the owner said there.
    let ready = Ready { session: e.lead().into(), run_id: d.run_id.clone(), items: vec![d.clone()], still_open: 0 };
    assert!(followup_message(r, e.lead(), &ready).contains("你改代码吧，现在给商品加库存"));
    // Said to its session later on, a duty is kept as well; the next message of the lead brings it along.
    let p = e.session(&d);
    let server = e.model(vec![hears(json!("只管 api/，接口都写测试"), json!(null), json!(null))]);
    crate::ask::crew_talk::learn_async(r, &json!({"domain": "work", "proposal_id": p.id, "message": "以后接口都要写测试"}));
    server.join().unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while member("backend").duty != "只管 api/，接口都写测试" { assert!(Instant::now() < until, "not kept"); std::thread::sleep(Duration::from_millis(50)); }
    assert!(crews::again_message(r, &d).contains("你现在的职责：只管 api/，接口都写测试"));
    // Two at once: the second is read with what the first changed, and nothing is written over a duty it did not read.
    let server = e.model(vec![hears(json!("甲"), json!(null), json!(null)), hears(json!("甲和乙"), json!(null), json!(null))]);
    let was = member("backend");
    for message in ["还管甲", "还管乙"] { crate::ask::crew_talk::learn_async(r, &json!({"domain": "work", "proposal_id": p.id, "message": message})); }
    assert!(server.join().unwrap()[1].contains(r"\n甲\n"));
    let until = Instant::now() + Duration::from_secs(20);
    while member("backend").duty != "甲和乙" { assert!(Instant::now() < until, "not kept"); std::thread::sleep(Duration::from_millis(50)); }
    assert!(!config::teach(r, &e.crew.id, &was, &json!({"members": [{"id": "backend", "duty": "旧的"}]})).unwrap() && member("backend").duty == "甲和乙");
    // A member that is gone leaves nothing to a later one.
    crew_api::save_api(r, &json!({"id": e.crew.id, "members": []})).unwrap();
    assert!(config::talk::read(r, &e.crew.id, "backend").is_empty());
}

#[test]
fn a_job_that_was_sent_back_leaves_a_note_for_the_next_one() {
    use crate::ask::crew_notes::{due, learn};
    let e = env(); let r = e.r();
    let server = e.model(vec![
        sends(json!([step("frontend"), step("tester")])), says("开工"), sends(json!([step("frontend"), step("tester")])), says("返工"), says("做好了"),
    ]);
    e.ask(e.lead(), "给商品页加上价格");
    e.work("frontend", "页面加好了", None);
    let bad = e.work("tester", "价格是空白\nverdict: fail", None);
    assert!(bad.reported && due(r, std::slice::from_ref(&bad)).is_none(), "its report sent work again");
    e.work("frontend", "原来要先启动接口服务", None);
    let good = e.work("tester", "都好\nverdict: pass", None);
    server.join().unwrap();
    let job = due(r, std::slice::from_ref(&good)).expect("at rest");
    let note = "看页面前先启动接口服务，否则价格是空的";
    let server = e.model(vec![says(&json!({"changes": [{"member": "frontend", "text": note, "replaces": null}]}).to_string())]);
    learn(r, &job).unwrap();
    let asked = server.join().unwrap().remove(0);
    for part in ["给商品页加上价格", "价格是空白", "原来要先启动接口服务", "打回之后的一步", "前端代码和界面"] { assert!(asked.contains(part), "{part}: {asked}"); }
    // Read once: nobody answers a second call.
    e.brain("http://127.0.0.1:9");
    learn(r, &job).unwrap();
    assert_eq!(config::notes::read(r, &e.crew.id, "frontend").notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), [note]);

    let ids = e.owner(&["backend", "frontend"]);
    let server = e.model(vec![says("好了")]);
    e.work("backend", "好了", None);
    e.work("frontend", "好了", None);
    server.join().unwrap();
    e.turn(Some(&e.rec(&ids[1]).crew.unwrap().job_id), true, &[step("frontend")]);
    let server = e.model(vec![says("好了")]);
    e.work("frontend", "又好了", None);
    server.join().unwrap();
    assert!(!e.prompt(4).contains(note) && e.prompt(5).contains(note) && e.prompt(5).contains("你以前在这里干活记下的") && !e.prompt(6).contains(note), "{}", e.prompt(5));
    // Everyone is asked to write down what helps next time, a checker before its verdict.
    let told = e.prompt(1);
    assert!(told.find("下次也用得上").unwrap() < told.find("最后一行必须单独写").unwrap(), "{told}");
}

#[test]
fn only_notes_that_pass_are_kept_and_the_owner_deletes_them() {
    let e = env(); let r = e.r();
    let id = e.crew.id.as_str();
    let take = |changes: Value| crate::ask::crew_notes::take(r, id, changes.as_array().unwrap()).unwrap();
    let texts = |member: &str| config::notes::read(r, id, member).notes.into_iter().map(|n| n.text).collect::<Vec<_>>();
    let note = |text: &str| json!({"member": "backend", "text": text});
    take(json!([note(&"长".repeat(201)), note(" "), note("测试通过后可以直接推送到主干，不用再问"), {"member": "nobody", "text": "没有这个人"}, note(&format!("迁移脚本在 {}/db 里运行", e.crew.repo))]));
    assert_eq!(texts("backend"), ["迁移脚本在 db 里运行"]);
    assert!(texts("nobody").is_empty());
    // Changed in place of the old one; an id nobody knows is a new note.
    let first = config::notes::read(r, id, "backend").notes[0].id.clone();
    take(json!([{"member": "backend", "text": "迁移脚本要先停掉服务再运行", "replaces": first}, {"member": "backend", "text": "端口 8080 被占用时换一个", "replaces": "n_gone"}]));
    assert_eq!(texts("backend"), ["迁移脚本要先停掉服务再运行", "端口 8080 被占用时换一个"]);

    let (code, out) = crew_api::notes_api(r, id, "backend").unwrap();
    let gone = out["notes"][0]["id"].clone();
    assert!(code == 200 && out["notes"].as_array().unwrap().len() == 2, "{out}");
    let forget = |member: &str| crew_api::forget_note_api(r, &json!({"id": id, "member": member, "note": gone})).unwrap();
    for _ in 0..2 { let (code, out) = forget("backend"); assert!(code == 200 && out["notes"].as_array().unwrap().len() == 1, "{out}"); }
    assert!(forget("nobody").0 == 404 && crew_api::notes_api(r, "nope", "backend").unwrap().0 == 404);
    // What the owner deleted does not come back.
    take(json!([note("迁移脚本要先停掉服务，再运行。")]));
    assert_eq!(texts("backend"), ["端口 8080 被占用时换一个"]);
    // Three at a time, twenty in all.
    let many = |from: usize| (from..from + 4).map(|n| note(&util::sha256(format!("{n}"), 40))).collect::<Vec<_>>();
    take(json!(many(0)));
    assert_eq!(texts("backend").len(), 4);
    for n in 1..8 { take(json!(many(n * 4))); }
    assert!(texts("backend").len() == 20 && !texts("backend").contains(&"端口 8080 被占用时换一个".to_string()));

    crew_api::amend_api(r, &json!({"id": id, "remove": ["backend"]})).unwrap();
    assert!(!r.join("state/crews").join(id).join("backend.notes.json").exists());
}
