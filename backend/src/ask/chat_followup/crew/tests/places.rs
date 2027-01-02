//! Where the members of a crew work: several repositories in one job, and jobs that only look into something.
use super::*;
use crate::{data::records::scope::Scope, work::crews::{first_block, hold, job_dir, of_job}};

const ZH: i18n::Locale = i18n::Locale::ZhCn;

impl Env {
    fn amend(&self, patch: Value) -> (u16, Value) {
        let mut body = patch;
        body["id"] = json!(self.crew.id);
        crew_api::amend_api(&self.root, &body).unwrap()
    }
    /// The crew also works in `other`.
    fn two_repos(&self) { assert_eq!(self.amend(json!({"add_repos": ["other"]})).0, 200); }
    fn looker(&self) { assert_eq!(self.amend(json!({"members": [{"id": "frontend", "kind": "look"}]})).0, 200); }
    fn lead_row(&self) -> Value { chat::list_sessions(&self.root, None).unwrap()["sessions"].as_array().unwrap().iter().find(|x| x["id"] == self.lead()).unwrap().clone() }
    fn deliveries(&self) -> Value { self.lead_row()["crew"]["deliveries"].clone() }
    fn place(&self, d: &Dispatch) -> (String, String) { let rc = self.session(d).receipt.unwrap(); (rc.worktree_path.unwrap(), rc.branch.unwrap()) }
    fn ids(&self, job: Option<&str>, items: Vec<Value>) -> Vec<String> {
        let items: Vec<Value> = items.into_iter().map(|mut i| { if let Some(j) = job { i["job_id"] = json!(j); } i }).collect();
        self.turn(None, false, &items).iter().map(|o| { assert_eq!(o["state"], "waiting", "{o}"); s(&o["dispatch_id"]) }).collect()
    }
    fn job(&self, id: &str) -> String { self.rec(id).crew.unwrap().job_id }
    fn say(&self, d: &Dispatch, message: &str) -> (u16, Value) {
        sessions::send_api(&self.root, &json!({"domain": "work", "proposal_id": d.proposal_id, "message": message})).unwrap()
    }
    /// The owner's turn in the session of `d` ends.
    fn end_turn(&self, d: &Dispatch, reply: &str) {
        fs::write(self.root.join("reply"), json!(reply).to_string()).unwrap();
        fs::write(self.root.join("change"), "").unwrap();
        crate::tools::turn_host::run_worker(&self.root, d.runner_session_id.as_deref().unwrap()).unwrap();
        self.tick();
    }
}
fn within(member: &str, repo: &str) -> Value { let mut i = step(member); i["repo"] = json!(repo); i }
fn reason(out: &Value) -> String { assert_eq!(out["state"], "refused", "{out}"); s(&out["reason"]) }

#[test]
fn one_job_has_a_worktree_and_a_branch_in_every_repository_it_touches() {
    let e = env(); let r = e.r();
    e.two_repos();
    let (shop, other) = (e.crew.repo.clone(), e.crew.repo.replace("shop", "other"));
    let mut first = within("backend", "shop");
    first["message"] = json!(format!("改 {shop}/server/a.js，参考 {other}/web/b.js 和 {shop}-old/c.js"));
    let ids = e.ids(None, vec![first, within("backend", "other"), within("tester", "other"), step("backend"), within("backend", "shop")]);
    assert_eq!(e.rec(&ids[0]).message, format!("改 server/a.js，参考 other/web/b.js 和 {shop}-old/c.js"));
    let repos: Vec<String> = ids.iter().map(|id| e.rec(id).new.unwrap().repo.unwrap()).collect();
    assert_eq!(repos, [&shop, &other, &other, &other, &shop].map(String::as_str), "without one, where the member was last");
    let server = e.model(vec![says("都好了")]);
    let a = e.work("backend", "接口好了", Some("api.txt"));
    let b = e.work("backend", "页面好了", Some("page.txt"));
    let c = e.work("tester", "都好\nverdict: pass", None);
    let again_b = e.work("backend", "页面又改了", Some("page2.txt"));
    let again_a = e.work("backend", "接口又改了", Some("api2.txt"));
    server.join().unwrap();
    assert!(e.place(&a) != e.place(&b) && e.place(&b) == e.place(&c));
    assert!(a.proposal_id != b.proposal_id && b.proposal_id == again_b.proposal_id && a.proposal_id == again_a.proposal_id, "one session per repository");
    assert_eq!(store::child(r, &a.child_id).unwrap().target.proposal_id, a.proposal_id, "its topic shows the one it is in");
    for (d, file) in [(&a, "api2.txt"), (&b, "page2.txt")] { assert!(Path::new(&e.place(d).0).join(file).is_file(), "{file}"); }
    assert_eq!(again_a.verification.as_ref().unwrap().changed_files, ["api2.txt"]);
    // A new session knows nothing yet, whoever's it is; one that goes on gets what came since, from the other repository too.
    let (told, last) = (e.prompt(1), e.prompt(4));
    for part in ["这一步的仓库是 `other`", "只看不改", &e.place(&a).0, &e.place(&a).1, "后端 · shop", "接口好了"] { assert!(told.contains(part), "{part}: {told}"); }
    assert!(e.prompt(0).contains("这一步的仓库是 `shop`") && !e.prompt(0).contains("只看不改"), "{}", e.prompt(0));
    for part in ["页面好了", "测试 · other", "页面又改了", "这一步的仓库是 `shop`", &e.place(&b).0] { assert!(last.contains(part), "{part}: {last}"); }
    assert!(!last.contains("接口好了"), "{last}");
    // The lead reads which step and branch belongs where.
    let block = crews::lead::block(r, ZH, &crews::lead::owner_turn(r, e.lead(), "x").unwrap(), false);
    for part in [format!("`shop`（`{shop}`）、`other`"), format!("分支 shop `{}`, other `{}`", e.place(&a).1, e.place(&b).1), "2 后端 · other 已完成".into(), "\"repo\": \"仓库名\"".into()] { assert!(block.contains(&part), "{part}: {block}"); }

    // Each repository is pushed on its own, by the session that changed it last.
    let list = e.deliveries();
    let shown: Vec<Value> = list.as_array().unwrap().iter().map(|d| json!([d["repo"], d["proposal_id"], d["branch"], d["sent"]])).collect();
    assert_eq!(json!(shown), json!([["other", b.proposal_id, e.place(&b).1, null], ["shop", a.proposal_id, e.place(&a).1, null]]), "{list}");
    assert_eq!(e.say(&b, "请把这件活的改动推送到远端，并提一个 PR，不要合并。").0, 200);
    assert_eq!(store::child(r, &a.child_id).unwrap().target.proposal_id, b.proposal_id);
    let list = e.deliveries();
    assert!(list[0]["sent"]["running"] == true && list[1]["sent"].is_null(), "{list}");
    assert_eq!(e.lead_row()["children"].as_array().unwrap().iter().find(|c| c["id"] == json!(a.child_id)).unwrap()["state"], "running");
    assert_eq!(e.say(&a, "也推送").0, 409, "one at a time");
    e.end_turn(&b, "https://code.example.com/team/other/pull/3");
    let list = e.deliveries();
    assert!(list[0]["sent"] == json!({"running": false, "url": "https://code.example.com/team/other/pull/3"}) && list[1]["sent"].is_null(), "{list}");
    // Something else was done in one repository: only that one is not handed over any more.
    assert_eq!(e.say(&b, "页面再看一眼").0, 200);
    e.end_turn(&b, "看过了");
    let list = e.deliveries();
    assert!(list.as_array().unwrap().len() == 1 && list[0]["repo"] == "shop", "{list}");
    // While a step is open in one repository, the code in all of them is kept.
    let job = e.job(&ids[0]);
    e.ids(Some(&job), vec![within("backend", "shop")]);
    assert!([&a, &b].iter().all(|d| crews::job_open(r, d.proposal_id.as_deref().unwrap())));
    // Code that is gone in one repository does not stop the work in the other.
    e.work("backend", "好了", None);
    git(Path::new(&other), &["worktree", "remove", "--force", &e.place(&b).0]);
    assert!(reason(&e.turn(Some(&job), true, &[within("backend", "other")])[0]).contains("清理"));
    assert!(job_dir(r, &of_job(r, &job), &shop).unwrap().is_some());
}

#[test]
fn a_step_needs_a_repository_of_the_crew() {
    let e = env();
    let why = |item: Value| reason(&e.turn(None, false, &[item])[0]);
    assert!(why(within("backend", "other")).contains("可选：shop"), "the only one");
    assert_eq!(e.turn(None, false, &[within("backend", &e.crew.repo)])[0]["state"], "waiting");
    let tool = |name: &str| dispatch::tools::turn_tools(e.r(), ZH, e.lead()).into_iter().find(|t| t.name == name).unwrap().parameters;
    // Also with one repository: an engine that stays alive reads its tools only once.
    assert!(!tool(dispatch::tools::DISPATCH)["properties"]["items"]["items"]["properties"]["repo"].is_null());
    e.two_repos();
    let told = |names: bool| { let d = store::dispatches(e.r()).remove(0); assert_eq!(first_block(e.r(), ZH, &d).contains("这一步的仓库"), names); };
    told(true);
    assert_eq!(e.amend(json!({"other_repos": []})).0, 200);
    told(false);
    e.two_repos();
    let asked = why(step("backend"));
    assert!(asked.contains("repo") && asked.contains("shop / other"), "{asked}");
    assert!(why(within("backend", "blog")).contains("shop / other"));
}

#[test]
fn repositories_are_added_from_the_crews_own_workspace_and_removed_by_the_whole_list() {
    let e = env(); let r = e.r();
    let plain = r.join("code/plain");
    fs::create_dir_all(&plain).unwrap();
    let twin = r.join("code/twin/shop");
    fs::create_dir_all(&twin).unwrap();
    git(&twin, &["init", "-q", "-b", "main"]);
    let paths = [("work", "shop"), ("work", "other"), ("side", "blog"), ("work", "plain"), ("work", "twin/shop")];
    write_repos(r, json!(paths.map(|(ws, n)| json!({"workspace": ws, "name": n.replace('/', "-"), "path": r.join("code").join(n).to_string_lossy()}))));
    let refused = |repos: Value| {
        let (code, out) = e.amend(json!({"brief": "新的说明", "add_repos": repos}));
        assert!(code == 400 && config::get(r, &e.crew.id).unwrap() == e.crew, "nothing changes: {out}");
        s(&out["error"])
    };
    for bad in ["blog", "nowhere", "plain", "shop", "twin-shop", ""] { let why = refused(json!([bad])); assert!(why.ends_with("可以加的：other"), "{bad}: {why}"); }
    refused(json!(["other", "other"]));
    let (code, out) = e.amend(json!({"add_repos": ["other"]}));
    let other = r.join("code/other").to_string_lossy().into_owned();
    assert!(code == 200 && out["crew"]["repo"] == json!(e.crew.repo) && out["crew"]["other_repos"] == json!([other]), "{out}");
    // One that is not registered any more stays until it is removed.
    write_repos(r, json!([{"workspace": "work", "name": "shop", "path": e.crew.repo}]));
    assert_eq!(e.amend(json!({"other_repos": [other], "name": "商店"})).0, 200);
    let (code, out) = e.amend(json!({"other_repos": []}));
    assert!(code == 200 && out["crew"].get("other_repos").is_none(), "{out}");
}

#[test]
fn a_member_asked_directly_says_which_repository_it_needs_to_know() {
    let e = env(); let r = e.r();
    e.two_repos();
    let hears = |acceptance: Value, repo: Value| says(&json!({"reply": "马上做", "duty": null, "kind": null, "acceptance": acceptance, "repo": repo}).to_string());
    let server = e.model(vec![hears(json!(CHECKS), json!(null)), hears(json!(CHECKS), json!(null)), hears(json!(CHECKS), json!("other"))]);
    let talk = |text: &str| crate::ask::crew_talk::send_api(r, &json!({"id": e.crew.id, "member": "backend", "text": text})).unwrap().1;
    let out = talk("给列表加分页");
    assert!(out.get("child_id").is_none() && out["lines"][1]["text"] == "这件事是哪个仓库的？shop / other" && store::dispatches(r).is_empty(), "{out}");
    talk("前台那个");
    let out = talk("other");
    let asked = server.join().unwrap();
    assert!(asked[0].contains("`other`（") && asked[0].contains("\\\"repo\\\": null") && asked[2].contains("给列表加分页"), "{}", asked[0]);
    let d = store::dispatches(r).remove(0);
    assert!(out["child_id"] == json!(d.child_id) && d.message == "给列表加分页\n前台那个\nother" && d.new.unwrap().repo.unwrap().ends_with("/other"), "{out}");
    assert_eq!(out["lines"].as_array().unwrap().last().unwrap()["text"], "马上做", "the question is answered");
}

#[test]
fn a_lesson_names_the_repository_it_was_learned_in() {
    let e = env(); let r = e.r();
    let take = |text: String| crate::ask::crew_notes::take(r, &e.crew.id, &[json!({"member": "backend", "text": text})]).unwrap();
    e.two_repos();
    take(format!("迁移脚本在 {}/db 里运行", e.crew.repo));
    assert_eq!(config::notes::read(r, &e.crew.id, "backend").notes[0].text, "迁移脚本在 shop/db 里运行");
}

/// `frontend` only investigates here.
#[test]
fn a_job_that_only_looks_runs_beside_the_others_both_ways() {
    for look_first in [true, false] {
        let e = env();
        e.looker();
        let jobs = if look_first { [vec!["frontend"], vec!["backend", "tester"]] } else { [vec!["backend", "tester"], vec!["frontend"]] };
        let ids: Vec<Vec<String>> = jobs.iter().map(|m| e.owner(m)).collect();
        assert_eq!(e.busy().len(), 2, "look first: {look_first}");
        let (look, build) = if look_first { (&ids[0], &ids[1]) } else { (&ids[1], &ids[0]) };
        let d = e.rec(&look[0]);
        assert!(d.crew.as_ref().unwrap().look && e.place(&d) != e.place(&e.rec(&build[0])));
        let told = first_block(e.r(), ZH, &d);
        assert!(told.contains("只排查") && told.contains("文件:行号") && !told.contains("verdict") && !told.contains("提交到当前分支"), "{told}");
        // The next step of the ordinary job does not wait for it either, and a second question waits for who answers the first.
        let second = e.owner(&["frontend"]);
        assert_eq!(e.states(&second), [State::Waiting]);
        // Each row speaks of its own part, whichever job is newer.
        let row = e.lead_row();
        let note = |id: &str| row["children"].as_array().unwrap().iter().find(|c| c["member"]["id"] == id).unwrap()["member"]["note"].clone();
        assert_eq!((note("tester"), note("frontend")), (json!("等后端"), json!("排队中")), "{row}");
        let server = e.model(vec![says("原因是缓存"), says("都好了"), says("没有了")]);
        e.finish("backend", "好了", Some("one.txt"));
        assert_eq!(e.busy().len(), 2, "{:?}", e.busy());
        assert_eq!(e.states(&second), [State::Waiting], "the same member");
        let found = e.finish("frontend", "缓存没有清，见 server/cache.js:12", None);
        assert!(found.state == State::Completed && found.crew.as_ref().unwrap().verdict.is_none() && found.reported);
        assert_eq!(e.states(&second), [State::Running]);
        // What can be handed over is that of the last job that changed code.
        e.finish("tester", "都好\nverdict: pass", None);
        let list = e.deliveries();
        assert!(list.as_array().unwrap().len() == 1 && list[0]["member_id"] == "backend", "{list}");
        e.finish("frontend", "没有别的了", None);
        server.join().unwrap();
        assert_eq!(e.deliveries()[0]["member_id"], "backend");
    }
}

#[test]
fn what_is_found_out_goes_on_as_an_ordinary_job_in_the_same_code() {
    let e = env();
    e.looker();
    let look = e.owner(&["frontend"]);
    let other_job = e.owner(&["backend"]);
    let job = e.job(&look[0]);
    assert_eq!(e.busy().len(), 2);
    // The owner wants it fixed while it still looks: same worktree, so the fix waits, also for the other job.
    let fix = e.ids(Some(&job), vec![step("backend"), step("tester")]);
    let server = e.model(vec![says("那件好了"), says("查到了"), says("修好了")]);
    e.finish("backend", "那件好了", Some("other.txt"));
    assert_eq!(e.states(&other_job), [State::Completed]);
    assert_eq!(e.states(&fix), [State::Waiting; 2], "the look is still going on there");
    let found = e.finish("frontend", "缓存没有清", None);
    assert_eq!(e.states(&fix), [State::Running, State::Waiting], "no verdict is asked of it");
    let fixed = e.work("backend", "修好了", Some("fix.txt"));
    assert!(e.place(&fixed) == e.place(&found) && e.prompt(2).contains("缓存没有清"), "{}", e.prompt(2));
    assert!(e.deliveries() == json!([]), "not before the check");
    e.work("tester", "都好\nverdict: pass", None);
    server.join().unwrap();
    assert!(e.deliveries()[0]["proposal_id"] == json!(fixed.proposal_id) && e.deliveries().as_array().unwrap().len() == 1);
    // A later question hides neither the button nor what the others are told.
    e.owner(&["frontend"]);
    assert_eq!(e.deliveries()[0]["proposal_id"], json!(fixed.proposal_id));
}

#[test]
fn steps_of_a_job_keep_their_order_while_one_waits_for_its_member() {
    let e = env();
    e.looker();
    let server = e.model(vec![says("一"), says("二"), says("三")]);
    e.owner(&["frontend"]);
    // Its first step waits for the member alone; what the owner adds to the job must not overtake it.
    let first = e.owner(&["frontend", "tester"]);
    let job = e.job(&first[0]);
    let then = e.ids(Some(&job), vec![step("backend")]);
    assert_eq!((e.busy(), e.states(&first), e.states(&then)), (vec!["frontend".to_string()], vec![State::Waiting; 2], vec![State::Waiting]));
    e.work("frontend", "查完一件", None);
    assert_eq!(e.states(&first), [State::Running, State::Waiting]);
    e.work("frontend", "又查完一件", None);
    e.work("tester", "都好\nverdict: pass", None);
    e.work("backend", "好了", None);
    server.join().unwrap();
}

#[test]
fn the_owner_can_write_to_one_while_the_other_is_at_work() {
    let e = env(); let r = e.r();
    e.looker();
    let server = e.model(vec![says("查完了"), says("做完了")]);
    e.owner(&["frontend"]);
    let look = e.work("frontend", "查完了", None);
    e.owner(&["backend"]);
    let free = |d: &Dispatch| hold(r, &Scope::session("work", d.proposal_id.as_deref().unwrap())).is_ok();
    assert!(free(&look), "a build job is at work");
    assert_eq!(e.say(&look, "再看一处").0, 200);
    let build = e.finish("backend", "做完了", Some("one.txt"));
    server.join().unwrap();
    assert!(free(&build), "the owner's turn in a session that only looks");
    // And a step beside that turn: not for the same member.
    let (next, same) = (e.owner(&["backend"]), e.owner(&["frontend"]));
    assert_eq!((e.states(&next), e.states(&same)), (vec![State::Running], vec![State::Waiting]));
    assert!(!free(&build), "two ordinary jobs");
    let server = e.model(vec![says("好了"), says("好了")]);
    e.end_turn(&look, "看完了");
    assert_eq!(e.states(&same), [State::Running]);
    e.finish("backend", "好了", None);
    e.finish("frontend", "好了", None);
    server.join().unwrap();
}

#[test]
fn one_that_looks_is_never_asked_for_a_plan_and_learns_its_kind_from_the_owner() {
    let e = env(); let r = e.r();
    write_repos(r, json!([{"workspace": "work", "name": "shop", "path": e.crew.repo, "verify": {"require_design_first": true}}]));
    let server = e.model(vec![hears(json!("查线上问题"), json!("look"), json!(null)), says("查完了")]);
    let (code, out) = crate::ask::crew_talk::send_api(r, &json!({"id": e.crew.id, "member": "frontend", "text": "你只排查问题，不改代码"})).unwrap();
    assert!(code == 200 && config::get(r, &e.crew.id).unwrap().member("frontend").unwrap().kind == crate::data::records::crew::MemberKind::Look, "{out}");
    let mut item = step("frontend");
    item["plan_only"] = json!(true);
    let ids = e.ids(None, vec![item, step("backend")]);
    assert!(!e.rec(&ids[0]).plan_only);
    assert_eq!(e.work("frontend", "查完了", None).state, State::Completed);
    // It does not stand for the plan of the one that changes code.
    assert_eq!(e.work("backend", "方案：改一行", None).state, State::NeedsOwner);
    server.join().unwrap();
}
