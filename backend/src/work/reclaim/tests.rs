use super::*;
use crate::data::{card_store::read_proposal, records::card::ActionProposal};
#[cfg(unix)]
use crate::engines::task_session;
use std::process::Command;

fn git_cmd(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git").arg("-C").arg(dir).args(args)
        .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output().unwrap()
}
fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_cmd(dir, args);
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}
fn git_ok(dir: &Path, args: &[&str]) -> bool { git_cmd(dir, args).status.success() }
fn commit(dir: &Path, file: &str, body: &str, msg: &str) {
    fs::write(dir.join(file), body).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", msg]);
}
fn ago(days: i64) -> String { (Utc::now() - chrono::Duration::days(days)).to_rfc3339() }

/// Stubbed runner probe: `th-live` runs, `th-gone` cannot be answered, anything else is idle.
fn live_stub(_: &Path, _: Option<&str>, sid: &str) -> Option<bool> {
    match sid { "th-live" => Some(true), "th-gone" => None, _ => Some(false) }
}

struct Fx { root: tempfile::TempDir, base: tempfile::TempDir, repo: PathBuf, wt_root: PathBuf }
impl Fx {
    fn new() -> Self {
        let root = util::test_root();
        util::write_json(&root.path().join("config/domains.json"), &json!({"version":1,"domains":[
            {"id":"personal","label":"Personal","is_default":true,"color":"#d97706"},
            {"id":"work","label":"Work","color":"#2563eb"}]})).unwrap();
        let base = tempfile::tempdir().unwrap();
        let repo = canonical(base.path()).join("app");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join(".gitignore"), "*.log\ntarget/\n").unwrap();
        commit(&repo, "a.txt", "a\n", "init");
        let wt_root = canonical(base.path()).join("managed-wt/app");
        fs::create_dir_all(&wt_root).unwrap();
        Fx { root, base, repo, wt_root }
    }
    fn r(&self) -> &Path { self.root.path() }
    fn ctx(&self) -> Ctx { Ctx { worktree_roots: vec![self.base.path().join("managed-wt")], live: live_stub } }
    fn wt(&self, dir: &str, branch: &str) -> PathBuf {
        let p = self.wt_root.join(dir);
        git(&self.repo, &["worktree", "add", "-q", "-b", branch, &p.to_string_lossy(), "main"]);
        p
    }
    /// Worktree with one commit, merged into `main` with a merge commit.
    fn merged(&self, dir: &str, branch: &str) -> PathBuf {
        let p = self.wt(dir, branch);
        commit(&p, &format!("{}.txt", branch.replace('/', "_")), "x\n", branch);
        git(&self.repo, &["merge", "-q", "--no-edit", branch]);
        p
    }
    fn receipt(&self, domain: &str, id: &str, branch: &str, session_id: &str) {
        util::write_json(&self.r().join(format!("state/proposals/{domain}/{id}.json")), &json!({
            "id": id, "kind": KIND_TASK_SESSION, "domain": domain, "todo_id": format!("todo-{id}"), "status": "executed",
            "payload": {"title": format!("Card {id}"), "repo_path": self.repo},
            "receipt": {"session_id": session_id, "repo_path": self.repo, "worktree": "main", "branch": branch,
                        "executed_at": ago(5), "harvested_at": ago(4)},
        })).unwrap();
    }
    fn head(&self, p: &Path) -> String { git(p, &["rev-parse", "HEAD"]) }
    fn item(&self, p: &Path) -> Value { json!({"kind": "worktree", "repo_path": self.repo, "path": p, "head": self.head(p)}) }
    fn preview(&self, items: Value, domain: &str) -> Value {
        let (code, v) = preview(self.r(), &json!({"items": items, "domain": domain}), &self.ctx()).unwrap();
        assert_eq!(code, 200, "{v}");
        v
    }
    fn exec(&self, items: Value, domain: &str) -> (u16, Value) { execute(self.r(), &json!({"items": items, "domain": domain}), &self.ctx()).unwrap() }
    fn inv(&self, domain: Option<&str>) -> worktrees::Inventory {
        let opts = worktrees::Options { worktree_roots: vec![self.base.path().join("managed-wt")], refresh: false, spawn_sizes: false, live: live_stub };
        worktrees::inventory(self.r(), domain, &opts).unwrap()
    }
    fn proposal(&self, domain: &str, id: &str) -> ActionProposal { read_proposal(self.r(), domain, id).unwrap().unwrap() }
    /// Session-directory card whose directory exists under the test workspace root.
    #[cfg(unix)]
    fn session(&self, domain: &str, id: &str, harvested_days_ago: i64, thread: &str) -> PathBuf {
        let dir = projects::session_workspace_dir(self.r(), domain, id);
        fs::create_dir_all(dir.join("deliverables")).unwrap();
        fs::write(dir.join("deliverables/report.md"), "r\n").unwrap();
        fs::write(dir.join("DELIVERY.md"), "done\n").unwrap();
        self.session_doc(domain, id, harvested_days_ago, thread, &dir);
        dir
    }
    #[cfg(unix)]
    fn session_doc(&self, domain: &str, id: &str, harvested_days_ago: i64, session_id: &str, recorded: &Path) {
        let at = ago(harvested_days_ago);
        util::write_json(&self.r().join(format!("state/proposals/{domain}/{id}.json")), &json!({
            "id": id, "kind": KIND_TASK_SESSION, "domain": domain, "status": "executed",
            "payload": {"title": format!("Task {id}"), "repo_path": recorded, "workspace_kind": "session_dir", "task_session_version": 1},
            "receipt": {"session_id": session_id, "repo_path": recorded, "executed_at": ago(10), "harvested_at": at,
                        "session_dir": recorded, "delivery": {"delivery_md": true, "archived_at": at}},
        })).unwrap();
    }
}
fn find<'a>(inv: &'a worktrees::Inventory, dir: &str) -> &'a worktrees::Worktree { inv.worktrees.iter().find(|w| w.path.ends_with(dir)).unwrap() }
fn reasons(out: &Value) -> Vec<String> {
    out["results"].as_array().unwrap().iter().map(|r| r["skipped_reason"].as_str().unwrap_or("ok").to_string()).collect()
}

#[test]
fn reclaims_merged_clean_worktree_with_archive_ref_and_log() {
    let f = Fx::new();
    let a = f.merged("feat-a-0123456789abcdef", "feat/a");
    fs::create_dir_all(a.join("target")).unwrap();
    fs::write(a.join("target/big.bin"), vec![0u8; 4096]).unwrap();
    fs::write(a.join("debug.log"), "x").unwrap();
    f.receipt("personal", "pa01", "feat/a", "th-idle");
    let head = f.head(&a);

    let inv = f.inv(None);
    let w = find(&inv, "feat-a-0123456789abcdef");
    assert!(w.reclaimable && !w.confirmable && w.reclaim_blockers.is_empty(), "{:?}", w.reclaim_blockers);
    assert_eq!(inv.totals.reclaimable, 1);

    let pv = f.preview(json!([f.item(&a)]), "personal");
    let row = &pv["items"][0];
    assert!(row["ok"] == true && row["needs_confirm"] == false, "{row}");
    assert_eq!(row["ignored"]["count"], 2);
    let ignored: Vec<&str> = row["ignored"]["entries"].as_array().unwrap().iter().map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(ignored, vec!["target/", "debug.log"]);
    assert!(row["ignored"]["total_bytes"].as_u64().unwrap() >= 4097);
    assert!(row["archive_ref"].as_str().unwrap().starts_with("refs/zeno/archive/feat-a-"));
    let ops: Vec<&str> = row["steps"].as_array().unwrap().iter().map(|s| s["op"].as_str().unwrap()).collect();
    assert_eq!(ops, vec!["archive_ref", "worktree_remove", "branch_delete"]);
    assert!(a.exists(), "preview must not touch anything");

    let (code, out) = f.exec(json!([f.item(&a)]), "personal");
    assert_eq!(code, 200, "{out}");
    let res = &out["results"][0];
    assert!(res["ok"] == true && res["branch_deleted"] == true, "{res}");
    let aref = res["archive_ref"].as_str().unwrap();
    assert!(!a.exists());
    assert_eq!(git(&f.repo, &["rev-parse", aref]), head);
    assert!(!git_ok(&f.repo, &["rev-parse", "--verify", "--quiet", "refs/heads/feat/a"]));
    assert!(git_ok(&f.repo, &["cat-file", "-e", &format!("{head}^{{commit}}")]));
    assert!(git(&f.repo, &["worktree", "list", "--porcelain"]).lines().all(|l| !l.contains("feat-a")));
    assert!(f.proposal("personal", "pa01").receipt.unwrap().workspace_reclaimed_at.is_some());
    let inv = f.inv(None);
    assert!(inv.worktrees.is_empty() && inv.missing.is_empty(), "reclaimed receipts are not reported missing");

    // Log: one line, visible in its domain only.
    assert_eq!(util::jsonl(&f.r().join(LOG_FILE)).len(), 1);
    let (_, l) = log(f.r(), "personal", 10).unwrap();
    assert!(l["entries"].as_array().unwrap().len() == 1 && l["entries"][0]["archive_ref"] == aref, "{l}");
    assert!(log(f.r(), "work", 10).unwrap().1["entries"].as_array().unwrap().is_empty());

    // The restore hint brings the work back on the same branch.
    let hint = res["restore_hint"].as_str().unwrap();
    assert!(hint.contains("worktree add -b 'feat/a'"), "{hint}");
    assert!(Command::new("sh").arg("-c").arg(hint).status().unwrap().success());
    assert_eq!(f.head(&a), head);
}

#[test]
fn skips_everything_that_is_not_safe() {
    let f = Fx::new();
    let dirty = f.merged("dirty-0123456789abcdef", "feat/d");
    fs::write(dirty.join("a.txt"), "changed\n").unwrap();
    f.receipt("personal", "pd01", "feat/d", "th-idle");
    let untracked = f.merged("untracked-0123456789abcdef", "feat/u");
    fs::write(untracked.join("new.txt"), "n\n").unwrap();
    f.receipt("personal", "pu01", "feat/u", "th-idle");
    let unmerged = f.wt("nm-0123456789abcdef", "feat/n");
    commit(&unmerged, "n.txt", "n\n", "n");
    f.receipt("personal", "pn01", "feat/n", "th-idle");
    let changed = f.merged("hc-0123456789abcdef", "feat/h");
    f.receipt("personal", "ph01", "feat/h", "th-idle");
    let locked = f.merged("lk-0123456789abcdef", "feat/l");
    git(&f.repo, &["worktree", "lock", &locked.to_string_lossy()]);
    f.receipt("personal", "pl01", "feat/l", "th-idle");
    let outside = canonical(f.base.path()).join("elsewhere");
    git(&f.repo, &["worktree", "add", "-q", "-b", "feat/o", &outside.to_string_lossy(), "main"]);
    f.receipt("personal", "po01", "feat/o", "th-idle");
    let guessed = f.merged("zeno-long-task-name-abc-fedcba9876543210", "session/renamed");
    f.receipt("personal", "pg01", "zeno/long-task-name-abcdef12", "th-idle");
    let unlinked = f.merged("sess-51219ba5-28da221cdd5db5e7", "session/other");
    let live = f.merged("live-0123456789abcdef", "feat/live");
    f.receipt("personal", "pv01", "feat/live", "th-live");
    let unknown = f.merged("unk-0123456789abcdef", "feat/unk");
    f.receipt("personal", "pk01", "feat/unk", "th-gone");
    let mut doc: Value = util::read_json(&f.r().join("state/proposals/personal/pk01.json"));
    doc["receipt"]["harvested_at"] = Value::Null;
    util::write_json(&f.r().join("state/proposals/personal/pk01.json"), &doc).unwrap();

    let mut wrong_head = f.item(&changed);
    wrong_head["head"] = json!("0".repeat(40));
    let main_item = json!({"kind": "worktree", "repo_path": f.repo, "path": f.repo, "head": f.head(&f.repo)});
    let items = json!([f.item(&dirty), f.item(&untracked), f.item(&unmerged), wrong_head, f.item(&locked), main_item, f.item(&outside),
                       f.item(&guessed), f.item(&unlinked), f.item(&live), f.item(&unknown), {"kind": "bogus"}]);
    let expected = vec!["dirty", "dirty", "not_merged", "head_changed", "locked", "main", "outside_worktree_root", "needs_confirm", "needs_confirm",
                        "live_session", "session_unknown", "invalid_item"];

    // Inventory agrees with the execution checks (soft blockers are confirmable).
    let inv = f.inv(None);
    assert_eq!(find(&inv, "dirty-0123456789abcdef").reclaim_blockers, vec!["dirty"]);
    assert_eq!(find(&inv, "nm-0123456789abcdef").reclaim_blockers, vec!["not_merged"]);
    assert_eq!(find(&inv, "lk-0123456789abcdef").reclaim_blockers, vec!["locked"]);
    assert_eq!(find(&inv, "elsewhere").reclaim_blockers, vec!["outside_worktree_root"]);
    let g = find(&inv, "zeno-long-task-name-abc-fedcba9876543210");
    assert!(g.confirmable && !g.reclaimable && g.reclaim_blockers == vec!["guessed_match"]);
    assert_eq!(find(&inv, "sess-51219ba5-28da221cdd5db5e7").reclaim_blockers, vec!["unlinked"]);
    assert_eq!(find(&inv, "live-0123456789abcdef").reclaim_blockers, vec!["live_session"]);
    assert_eq!(find(&inv, "unk-0123456789abcdef").reclaim_blockers, vec!["session_unknown"]);
    assert_eq!(inv.totals.reclaimable, 1, "only the wrong-head item (still merged and clean) is reclaimable as listed");

    let pv = f.preview(items.clone(), "all");
    let pv_reasons: Vec<&str> = pv["items"].as_array().unwrap().iter().map(|r| r["skipped_reason"].as_str().unwrap_or(if r["needs_confirm"] == true { "needs_confirm" } else { "ok" })).collect();
    assert_eq!(pv_reasons, expected);

    let (code, out) = f.exec(items, "all");
    assert_eq!(code, 200);
    assert_eq!(reasons(&out), expected);
    for p in [&dirty, &untracked, &unmerged, &changed, &locked, &outside, &guessed, &unlinked, &live, &unknown] { assert!(p.exists(), "{}", p.display()); }
    assert!(git_ok(&f.repo, &["rev-parse", "--verify", "--quiet", "refs/heads/feat/d"]));
    assert!(git(&f.repo, &["for-each-ref", "refs/zeno/"]).is_empty(), "skipped items write no archive refs");

    // Domain scope: unlinked worktrees and other domains are out of scope even with a confirmation.
    let mut unl = f.item(&unlinked);
    unl["confirm_guess"] = json!(true);
    assert_eq!(reasons(&f.exec(json!([unl.clone()]), "personal").1), vec!["out_of_scope"]);
    assert_eq!(reasons(&f.exec(json!([f.item(&dirty)]), "work").1), vec!["out_of_scope"]);
    // Confirmed guesses go through in their scope.
    let mut g = f.item(&guessed);
    g["confirm_guess"] = json!(true);
    let (_, out) = f.exec(json!([g, unl]), "all");
    assert_eq!(reasons(&out), vec!["ok", "ok"]);
    assert!(!guessed.exists() && !unlinked.exists());
    assert!(out["results"][1]["archive_ref"].as_str().unwrap().starts_with("refs/zeno/archive/session-other-"));
}

/// The members of a crew work one after another in the worktree of the first.
#[test]
fn a_shared_worktree_is_kept_while_any_session_needs_it_and_all_are_marked_afterwards() {
    let f = Fx::new();
    let wt = f.merged("app-shared", "zeno/shared");
    for (id, sid, at) in [("p_00000000000a", "th-a", 6), ("p_00000000000b", "th-live", 5), ("p_00000000000c", "th-c", 4)] {
        f.receipt("work", id, "zeno/shared", sid);
        crate::data::card_store::update_proposal(f.r(), "work", id, |p| {
            let r = p.receipt.as_mut().unwrap();
            (r.worktree_path, r.executed_at) = (Some(wt.to_string_lossy().into_owned()), ago(at));
            true
        }).unwrap();
    }
    let blocked = |want: &str| {
        let inv = f.inv(None);
        let row = find(&inv, "app-shared");
        assert!(!row.reclaimable && row.reclaim_blockers == ["live_session"] && row.linked.as_ref().unwrap().proposal_id == "p_00000000000c", "{row:?}");
        assert_eq!(reasons(&f.exec(json!([f.item(&wt)]), "all").1), [want]);
        assert!(wt.is_dir());
    };
    blocked("live_session");
    let idle = |id: &str, sid: &str| { crate::data::card_store::update_proposal(f.r(), "work", id, |p| { p.receipt.as_mut().unwrap().session_id = sid.into(); true }).unwrap(); };
    idle("p_00000000000b", "th-b");
    // No session runs, but the job has a step to come.
    let step = crate::data::records::crew::CrewStep { crew_id: "shop".into(), member_id: "backend".into(), job_id: "j_1".into(), ..Default::default() };
    let insert = |state, pid: Option<&str>| {
        let d = crate::data::records::dispatch::Dispatch { state, proposal_id: pid.map(str::to_string), chat_session: "s_lead01".into(), run_id: "r_1".into(), crew: Some(step.clone()), ..Default::default() };
        let target = crate::data::records::dispatch::Target { domain: "work".into(), ..Default::default() };
        crate::work::dispatch_records::insert(f.r(), &target, "后端", d, Default::default()).unwrap_or_else(|_| panic!("insert")).1.id
    };
    use crate::data::records::dispatch::State;
    insert(State::Completed, Some("p_00000000000a"));
    let next = insert(State::Waiting, None);
    blocked("live_session");
    crate::work::dispatch_records::update(f.r(), &next, |d| { d.state = State::Stopped; true });
    let (_, out) = f.exec(json!([f.item(&wt)]), "all");
    assert!(reasons(&out) == ["ok"] && !wt.exists(), "{out}");
    for id in ["p_00000000000a", "p_00000000000b", "p_00000000000c"] { assert!(f.proposal("work", id).receipt.unwrap().workspace_reclaimed_at.is_some(), "{id}"); }
}

#[test]
fn squash_merged_branch_is_reclaimed_with_force_delete() {
    let f = Fx::new();
    let g = f.wt("squash-g-0123456789abcdef", "feat/g");
    commit(&g, "g.txt", "g\n", "feat g");
    commit(&f.repo, "g.txt", "g\n", "squash g");
    f.receipt("work", "wg01", "feat/g", "th-idle");
    let head = f.head(&g);
    let (_, out) = f.exec(json!([f.item(&g)]), "work");
    assert_eq!(reasons(&out), vec!["ok"]);
    assert!(out["results"][0]["branch_deleted"] == true);
    assert!(!git_ok(&f.repo, &["rev-parse", "--verify", "--quiet", "refs/heads/feat/g"]));
    assert_eq!(git(&f.repo, &["rev-parse", out["results"][0]["archive_ref"].as_str().unwrap()]), head);
}

#[test]
fn detached_worktree_gets_a_named_archive_ref_and_keeps_its_branch() {
    let f = Fx::new();
    let a = f.merged("det-0123456789abcdef", "feat/det");
    git(&a, &["checkout", "-q", "--detach"]);
    f.receipt("personal", "pt01", "feat/det", "th-idle");
    // `feat/det` itself is still a branch, checked out nowhere after the detach: this worktree is linked by path.
    let mut doc: Value = util::read_json(&f.r().join("state/proposals/personal/pt01.json"));
    doc["receipt"]["worktree_path"] = json!(a);
    util::write_json(&f.r().join("state/proposals/personal/pt01.json"), &doc).unwrap();
    let head = f.head(&a);
    let (_, out) = f.exec(json!([f.item(&a)]), "personal");
    assert_eq!(reasons(&out), vec!["ok"]);
    let aref = out["results"][0]["archive_ref"].as_str().unwrap();
    assert!(aref.starts_with(&format!("refs/zeno/archive/detached-{}-", &head[..8])), "{aref}");
    assert!(git_ok(&f.repo, &["rev-parse", "--verify", "--quiet", "refs/heads/feat/det"]), "detached worktree: no branch to delete");
}

#[test]
fn archive_ref_names_are_valid_refs() {
    let head = "0123456789abcdef0123456789abcdef01234567";
    for b in [Some("feat/a b..c"), Some("-x/.lock"), Some("中文/分支"), Some("@{x}"), None] {
        let name = archive_ref_name(b, head, Path::new("/tmp/x"));
        assert!(Command::new("git").args(["check-ref-format", &name]).status().unwrap().success(), "{name}");
    }
    assert!(protected_branch("main", None) && protected_branch("develop", Some("origin/develop")) && !protected_branch("feat/a", Some("origin/main")));
}

#[cfg(unix)]
#[test]
fn session_dirs_reclaim_and_reject_path_escapes() {
    let f = Fx::new();
    let r = f.r();
    let ok = f.session("personal", "ps01", 4, "th-idle");
    let archived = task_session::archive_dir(r, "personal", "ps01");
    fs::create_dir_all(&archived).unwrap();
    fs::write(archived.join("report.md"), "r\n").unwrap();
    // A symlink inside the session directory must be removed, not followed.
    let keep = canonical(f.base.path()).join("keep");
    fs::create_dir_all(&keep).unwrap();
    fs::write(keep.join("precious.txt"), "p\n").unwrap();
    std::os::unix::fs::symlink(&keep, ok.join("deliverables/link")).unwrap();
    f.session("personal", "ps02", 0, "th-idle");
    f.session("personal", "ps05", 4, "th-live");
    f.session("work", "ws01", 4, "th-idle");
    // The card directory itself is a symlink to somewhere else.
    let outside = canonical(f.base.path()).join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("data.txt"), "d\n").unwrap();
    let link = projects::session_workspace_dir(r, "personal", "ps03");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    f.session_doc("personal", "ps03", 4, "th-idle", &link);
    // The receipt points at an owner directory, not the card's own directory.
    let owner = canonical(f.base.path()).join("owner-dir");
    fs::create_dir_all(&owner).unwrap();
    fs::create_dir_all(projects::session_workspace_dir(r, "personal", "ps04")).unwrap();
    f.session_doc("personal", "ps04", 4, "th-idle", &owner);

    let inv = f.inv(Some("personal"));
    let by_id = |id: &str| inv.session_dirs.iter().find(|d| d.proposal_id == id).unwrap();
    assert!(by_id("ps01").reclaimable && by_id("ps01").title == "Task ps01");
    assert_eq!(by_id("ps02").reclaim_blockers, vec!["too_recent"]);
    assert_eq!(by_id("ps03").reclaim_blockers, vec!["symlink"]);
    assert_eq!(by_id("ps05").reclaim_blockers, vec!["live_session"]);
    assert!(inv.session_dirs.iter().all(|d| d.domain == "personal" && d.proposal_id != "ps04"), "owner directories are not listed");

    let sd = |d: &str, id: &str| json!({"kind": "session_dir", "domain": d, "proposal_id": id});
    let pv = f.preview(json!([sd("personal", "ps01")]), "personal");
    assert!(pv["items"][0]["ok"] == true && pv["items"][0]["steps"][0]["op"] == "remove_dir", "{pv}");
    let items = json!([sd("personal", "ps01"), sd("personal", "ps02"), sd("personal", "ps03"), sd("personal", "ps04"), sd("personal", "ps05"),
                       sd("work", "ws01"), sd("personal", "../personal/ps01"), sd("personal", "ps01/.."), sd("nope", "ps01")]);
    let (_, out) = f.exec(items, "personal");
    assert_eq!(reasons(&out), vec!["ok", "too_recent", "symlink", "not_session_workspace", "live_session", "out_of_scope",
                                   "invalid_item", "invalid_item", "invalid_item"]);
    assert!(!ok.exists());
    assert!(keep.join("precious.txt").exists() && outside.join("data.txt").exists() && owner.exists() && link.exists());
    assert!(archived.join("report.md").exists(), "archived deliverables stay");
    assert!(f.proposal("personal", "ps01").receipt.unwrap().workspace_reclaimed_at.is_some());
    assert_eq!(reasons(&f.exec(json!([sd("personal", "ps01")]), "personal").1), vec!["already_reclaimed"]);
    assert!(f.inv(Some("personal")).session_dirs.iter().all(|d| d.proposal_id != "ps01"));
}

#[test]
fn prunes_stale_records_and_lists_strays() {
    let f = Fx::new();
    let gone = f.wt("gone-0123456789abcdef", "feat/gone");
    f.receipt("personal", "pp01", "feat/gone", "th-idle");
    fs::remove_dir_all(&gone).unwrap();
    let kept = f.wt("kept-0123456789abcdef", "feat/kept");
    let stray = f.wt_root.join("stray-0123456789abcdef");
    fs::create_dir_all(&stray).unwrap();
    fs::write(stray.join("f.txt"), "s\n").unwrap();

    let inv = f.inv(None);
    assert_eq!(inv.prunable.len(), 1);
    assert_eq!(inv.prunable[0].paths.len(), 1);
    assert_eq!(find(&inv, "gone-0123456789abcdef").reclaim_blockers, vec!["prunable"]);
    assert_eq!(inv.strays.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(), vec![canonical(&stray).to_string_lossy()]);
    assert!(inv.strays.iter().all(|s| !s.path.ends_with("kept-0123456789abcdef")));
    assert!(f.inv(Some("personal")).strays.is_empty(), "strays are listed in the all-domain scope only");
    assert_eq!(f.inv(Some("personal")).prunable.len(), 1);

    let prune = json!([{"kind": "prune", "repo_path": f.repo}]);
    assert_eq!(f.preview(prune.clone(), "personal")["items"][0]["steps"][0]["count"], 1);
    assert_eq!(reasons(&f.exec(prune.clone(), "work").1), vec!["out_of_scope"]);
    let (_, out) = f.exec(prune.clone(), "personal");
    assert!(out["results"][0]["ok"] == true && out["results"][0]["pruned"] == 1, "{out}");
    assert!(!git(&f.repo, &["worktree", "list", "--porcelain"]).contains("gone-0123456789abcdef"));
    assert!(kept.exists() && stray.exists());
    assert_eq!(reasons(&f.exec(prune, "personal").1), vec!["nothing_to_prune"]);
}

#[test]
fn concurrent_reclaims_are_refused() {
    let f = Fx::new();
    let a = f.merged("feat-a-0123456789abcdef", "feat/a");
    f.receipt("personal", "pa01", "feat/a", "th-idle");
    let held = Lock::try_acquire(f.r(), LOCK_NAME).unwrap();
    let (code, out) = f.exec(json!([f.item(&a)]), "personal");
    assert_eq!((code, out["code"].as_str()), (409, Some("reclaim_busy")));
    assert!(a.exists() && !f.r().join(LOG_FILE).exists());
    drop(held);
    assert_eq!(reasons(&f.exec(json!([f.item(&a)]), "personal").1), vec!["ok"]);
}

#[test]
fn rejects_bad_requests() {
    let f = Fx::new();
    assert_eq!(preview(f.r(), &json!({"items": []}), &f.ctx()).unwrap().0, 400);
    assert_eq!(execute(f.r(), &json!({"items": [{"kind": "prune", "repo_path": "/x"}], "domain": "nope"}), &f.ctx()).unwrap().0, 400);
    let (_, out) = f.exec(json!([{"kind": "worktree", "repo_path": f.repo, "path": "/tmp", "head": "abc"}]), "all");
    assert_eq!(reasons(&out), vec!["invalid_item"]);
}
