use super::*;
use crate::{
    base::{testkit::root_work_personal, util},
    data::{api_context::Api, card_store, git_tools::tests::{g, repo_with_worktree}, todos::Todos},
    work::proposals,
};
use std::{fs, path::PathBuf, process::Command};

struct Env { tmp: tempfile::TempDir, todo: String, repo: PathBuf, wt: PathBuf, base: String }
impl Env {
    /// A to-do in `personal`, and a repository whose branch `zeno/fix` is checked out in a worktree.
    fn new() -> Self {
        let tmp = root_work_personal();
        let (repo, wt, base) = repo_with_worktree(tmp.path(), "zeno/fix");
        let todo = todo(tmp.path(), "personal");
        Self { todo, repo: fs::canonicalize(repo).unwrap(), wt, base, tmp }
    }
    fn r(&self) -> &Path { self.tmp.path() }
    fn session(&self, kind: &str, receipt: Value) -> String { session(self.r(), "personal", &self.todo, kind, receipt) }
    /// The usual session: started from `base_ref` in the worktree.
    fn worktree_session(&self, base_ref: &str) -> String {
        self.session("worktree", json!({"repo_path": self.repo, "worktree_path": self.wt, "branch": "zeno/fix", "worktree": base_ref, "base_sha": self.base, "executed_at": "2026-12-01T00:00:00+00:00"}))
    }
    fn get(&self) -> Vec<Value> {
        let (st, v) = get_api(self.r(), "personal", &self.todo, "").unwrap();
        assert_eq!(st, 200, "{v}");
        v["repos"].as_array().unwrap().clone()
    }
    fn one(&self) -> Value { let mut v = self.get(); assert_eq!(v.len(), 1, "{v:?}"); v.remove(0) }
    fn file(&self, repo: &Value, path: &str) -> Http { file(self.r(), "personal", &self.todo, repo, path) }
    fn hunks(&self, path: &str) -> Value { let (st, v) = self.file(&self.one(), path); assert_eq!(st, 200, "{v}"); v["hunks"].clone() }
}
/// Asks for a file the way the console does: with what the list said about it.
fn file(root: &Path, domain: &str, todo: &str, repo: &Value, path: &str) -> Http {
    let old = repo["files"].as_array().unwrap().iter().find(|f| f["path"] == path).map(|f| s(&f["old_path"])).unwrap_or_default();
    file_api(root, domain, todo, "", &FileQuery { repo: &s(&repo["id"]), base: &s(&repo["base"]), end: &s(&repo["end"]), path, old_path: &old }).unwrap()
}
fn todo(root: &Path, domain: &str) -> String { s(&Todos::new(root).add(domain, "active", "P1", "Fix the export", &json!({})).unwrap()["todo"]["id"]) }
fn session(root: &Path, domain: &str, todo: &str, kind: &str, receipt: Value) -> String {
    let n = card_store::read_domain_proposals(root, domain).len();
    let card = proposals::create_session_proposal(root, proposals::CreateSessionProposalInput {
        domain: domain.into(), todo_id: Some(todo.into()), title: format!("Fix {n}"), prompt: format!("Fix it {n}"), ..Default::default()
    }).unwrap();
    let path = crate::data::card_store::design_plan_path(root, domain, &card.id).with_file_name(format!("{}.json", card.id));
    let mut doc = util::read_json(&path);
    (doc["status"], doc["payload"]["workspace_kind"], doc["receipt"]) = (json!("executed"), json!(kind), receipt);
    util::write_json(&path, &doc).unwrap();
    card.id
}
fn commit(dir: &Path, file: &str, text: &str) -> String {
    fs::write(dir.join(file), text).unwrap();
    g(dir, &["add", "-A"]);
    g(dir, &["commit", "-q", "-m", file]);
    g(dir, &["rev-parse", "HEAD"])
}
fn names(repo: &Value) -> Vec<String> { repo["files"].as_array().unwrap().iter().map(|f| s(&f["path"])).collect() }
fn entry(repo: &Value, path: &str) -> Value { repo["files"].as_array().unwrap().iter().find(|f| f["path"] == path).unwrap_or_else(|| panic!("{path}: {repo}")).clone() }
fn code(h: Http) -> (u16, String) { (h.0, s(&h.1["code"])) }

#[test]
fn the_answer_says_whether_a_turn_is_at_work() {
    let e = Env::new();
    let id = e.worktree_session("main");
    let running = |todo: &str, card: &str| get_api(e.r(), "personal", todo, card).unwrap().1["running"].clone();
    assert_eq!((running(&e.todo, ""), running("", &id)), (json!(false), json!(false)));
    let path = crate::data::card_store::design_plan_path(e.r(), "personal", &id).with_file_name(format!("{id}.json"));
    let mut doc = util::read_json(&path);
    doc["status"] = json!("executing");
    util::write_json(&path, &doc).unwrap();
    assert_eq!((running(&e.todo, ""), running("", &id)), (json!(true), json!(true)));
}

#[test]
fn a_branch_that_merged_main_shows_only_its_own_files() {
    let e = Env::new();
    e.worktree_session("main");
    assert!(e.get().is_empty(), "nothing changed yet");
    commit(&e.wt, "own.txt", "mine\n");
    commit(&e.repo, "theirs.txt", "a\nb\n");
    g(&e.wt, &["merge", "-q", "--no-edit", "main"]);
    let v = e.one();
    assert_eq!(names(&v), ["own.txt"]);
    assert_eq!(v["id"], util::sha256(e.wt.to_string_lossy().as_bytes(), 16));
    assert_eq!([&v["name"], &v["branch"], &v["target"], &v["path"]], [&json!("repo"), &json!("zeno/fix"), &json!("main"), &json!(e.wt)]);
    assert_eq!((v["isolated"].clone(), v["merged"].clone(), v["removed"].clone(), v["error"].clone()), (json!(true), json!(false), json!(false), Value::Null));
    assert_eq!((v["additions"].clone(), v["deletions"].clone(), v["total_files"].clone(), v["uncommitted"].clone()), (json!(1), json!(0), json!(1), json!(0)));
    assert_eq!((v["base"].clone(), v["end"].clone()), (json!(g(&e.repo, &["rev-parse", "main"])), Value::Null));
}

#[test]
fn the_nearest_target_wins_and_the_own_upstream_is_no_target() {
    let e = Env::new();
    // The remote copy of main stays behind; the branch then takes in the newer local main.
    g(&e.repo, &["update-ref", "refs/remotes/origin/main", &e.base]);
    e.worktree_session("origin/main");
    commit(&e.repo, "theirs.txt", "a\n");
    g(&e.wt, &["merge", "-q", "main"]);
    commit(&e.wt, "own.txt", "mine\n");
    assert_eq!(names(&e.one()), ["own.txt"]);

    // The other way round: the branch follows a newer origin/main.
    let far = commit(&e.wt, "far.txt", "x\n");
    g(&e.repo, &["update-ref", "refs/remotes/origin/main", &far]);
    commit(&e.wt, "last.txt", "x\n");
    assert_eq!(names(&e.one()), ["last.txt"]);

    // Pushed under its own name: that is not a merge.
    let e = Env::new();
    let pushed = commit(&e.wt, "own.txt", "mine\n");
    g(&e.repo, &["update-ref", "refs/remotes/origin/zeno/fix", &pushed]);
    e.worktree_session("origin/zeno/fix");
    let v = e.one();
    assert_eq!((names(&v), v["target"].clone()), (vec!["own.txt".into()], json!("main")));
}

#[test]
fn head_as_base_ref_uses_the_main_branch_or_the_recorded_commit() {
    let e = Env::new();
    e.worktree_session("HEAD");
    commit(&e.wt, "own.txt", "mine\n");
    assert_eq!(e.one()["target"], "main");
    // No branch to merge into: the commit it started from.
    g(&e.repo, &["branch", "-m", "main", "trunk"]);
    let v = e.one();
    assert_eq!((names(&v), v["target"].clone()), (vec!["own.txt".into()], Value::Null));
}

#[test]
fn without_any_starting_point_the_repository_reports_no_base() {
    let e = Env::new();
    g(&e.repo, &["branch", "-m", "main", "trunk"]);
    g(&e.wt, &["checkout", "-q", "--detach"]);
    e.session("worktree", json!({"repo_path": e.repo, "worktree_path": e.wt}));
    assert_eq!((e.one()["error"].clone(), e.one()["branch"].clone()), (json!("no_base"), Value::Null));
}

#[test]
fn merged_work_needs_commits_that_are_all_in_the_target() {
    let e = Env::new();
    e.worktree_session("main");
    commit(&e.wt, "own.txt", "mine\n");
    g(&e.repo, &["merge", "-q", "zeno/fix"]);
    let v = e.one();
    assert_eq!((v["merged"].clone(), v["removed"].clone(), v["files"].clone(), v["target"].clone()), (json!(true), json!(false), json!([]), json!("main")));
    fs::write(e.wt.join("own.txt"), "again\n").unwrap();
    let v = e.one();
    assert_eq!((v["merged"].clone(), names(&v)), (json!(false), vec!["own.txt".to_string()]));
}

#[test]
fn a_removed_worktree_is_listed_only_when_its_work_is_merged() {
    let e = Env::new();
    e.worktree_session("main");
    commit(&e.wt, "own.txt", "mine\n");
    g(&e.repo, &["worktree", "remove", "--force", &e.wt.to_string_lossy()]);
    assert!(e.get().is_empty());
    g(&e.repo, &["merge", "-q", "zeno/fix"]);
    let v = e.one();
    assert_eq!((v["merged"].clone(), v["removed"].clone(), v["branch"].clone(), v["files"].clone()), (json!(true), json!(true), json!("zeno/fix"), json!([])));
    assert_eq!(code(e.file(&json!({"id": v["id"], "base": e.base, "files": []}), "own.txt")), (404, "changes_repo_not_found".into()));
    assert_eq!(code(open_api(e.r(), &json!({"domain": "personal", "todo_id": e.todo, "repo": v["id"], "app": "folder"})).unwrap()), (404, "changes_repo_not_found".into()));

    // The branch is gone too: the commit recorded at harvest tells.
    let e = Env::new();
    let head = commit(&e.wt, "own.txt", "mine\n");
    e.session("worktree", json!({"repo_path": e.repo, "worktree_path": e.wt, "branch": "zeno/fix", "worktree": "main", "base_sha": e.base, "head_sha": head}));
    g(&e.repo, &["worktree", "remove", "--force", &e.wt.to_string_lossy()]);
    g(&e.repo, &["merge", "-q", "zeno/fix"]);
    g(&e.repo, &["branch", "-D", "zeno/fix"]);
    assert_eq!(e.one()["removed"], true);
}

#[test]
fn a_session_in_the_repository_itself_leaves_out_later_commits() {
    let e = Env::new();
    commit(&e.repo, "own.txt", "mine\n");
    let receipt = |harvested: Value| json!({"repo_path": e.repo, "base_sha": e.base, "harvested_at": harvested, "executed_at": "2026-12-01T00:00:00+00:00"});
    let id = e.session("repo", receipt(json!(util::iso_now())));
    fs::write(e.repo.join("loose.txt"), "x\n").unwrap();
    let v = e.one();
    assert_eq!((names(&v), v["isolated"].clone(), v["target"].clone(), v["branch"].clone()), (vec!["loose.txt".into(), "own.txt".into()], json!(false), Value::Null, json!("main")));
    assert_eq!(v["uncommitted"], 1);
    commit(&e.repo, "later.txt", "owner\n");
    let amended = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "--amend", "--no-edit"])
        .env("GIT_COMMITTER_DATE", "2090-01-01T00:00:00+00:00").current_dir(&e.repo).status().unwrap();
    assert!(amended.success());
    let v = e.one();
    assert_eq!((names(&v), v["uncommitted"].clone()), (vec!["own.txt".to_string()], json!(0)));
    assert_eq!(e.hunks("own.txt")[0]["lines"], json!([["+", "mine"]]));

    // Running again: up to now.
    let path = crate::data::card_store::design_plan_path(e.r(), "personal", &id).with_file_name(format!("{id}.json"));
    let mut doc = util::read_json(&path);
    doc["receipt"]["harvested_at"] = Value::Null;
    util::write_json(&path, &doc).unwrap();
    assert_eq!(e.one()["total_files"], 3);
    // An old record without a start: the owner's loose files are not blamed on it.
    doc["receipt"] = receipt(json!("2095-01-01T00:00:00+00:00"));
    doc["receipt"]["base_sha"] = Value::Null;
    util::write_json(&path, &doc).unwrap();
    assert!(e.get().is_empty());
    // While it runs, a base that is not behind HEAD counts as HEAD.
    doc["receipt"] = receipt(Value::Null);
    doc["receipt"]["base_sha"] = json!(commit(&e.wt, "elsewhere.txt", "x\n"));
    util::write_json(&path, &doc).unwrap();
    assert!(e.get().is_empty());
}

#[test]
fn several_repositories_and_records_are_listed_once_each() {
    let e = Env::new();
    fs::create_dir_all(e.r().join("second")).unwrap();
    let (repo2, wt2, base2) = repo_with_worktree(&e.r().join("second"), "zeno/two");
    commit(&e.wt, "one.txt", "1\n");
    commit(&wt2, "two.txt", "2\n");
    e.worktree_session("main");
    let attached = |repo: &Path, wt: &Path, branch: &str| json!({"repo_path": repo, "worktree_path": wt, "branch": branch, "base_ref": "main"});
    e.session("worktree", json!({"repo_path": repo2, "worktree_path": wt2, "branch": "zeno/two", "worktree": "main", "base_sha": base2, "executed_at": "2026-12-02T00:00:00+00:00",
        "attached_worktrees": [attached(&e.repo, &e.wt, "zeno/fix"), attached(&repo2, &wt2, "zeno/two")]}));
    // A session directory has no code of its own.
    e.session("session_dir", json!({"repo_path": e.r(), "executed_at": "2026-12-03T00:00:00+00:00"}));
    let v = e.get();
    assert_eq!(v.iter().map(names).collect::<Vec<_>>(), [["two.txt"], ["one.txt"]]);
    // The attached one has no recorded commit: the branch's creation tells that there was work.
    g(&e.repo, &["merge", "-q", "zeno/fix"]);
    assert_eq!(e.get()[1]["merged"], true);
    // One broken repository does not hide the other.
    fs::write(wt2.join(".git"), "gitdir: /nowhere\n").unwrap();
    let v = e.get();
    assert_eq!((v[0]["error"].clone(), v[1]["error"].clone()), (json!("git_failed"), Value::Null));
    assert_eq!(code(e.file(&json!({"id": v[0]["id"], "base": base2, "files": []}), "two.txt")), (500, "changes_git_failed".into()));
}

#[test]
fn every_kind_of_change_is_listed_with_its_view() {
    let e = Env::new();
    e.worktree_session("main");
    let body: String = (0..30).map(|i| format!("line {i}\n")).collect();
    commit(&e.repo, "old name.txt", &body);
    g(&e.wt, &["merge", "-q", "main"]);
    g(&e.wt, &["mv", "old name.txt", "new name.txt"]);
    fs::write(e.wt.join("new name.txt"), body.replace("line 20\n", "line twenty\n")).unwrap();
    fs::remove_file(e.wt.join("README.md")).unwrap();
    commit(&e.wt, "Cargo.lock", "a\n");
    fs::write(e.wt.join("src/lib.rs"), "pub fn a() {}\n\npub fn b() {}").unwrap();
    fs::create_dir_all(e.wt.join("新 dir")).unwrap();
    fs::write(e.wt.join("新 dir/n*.txt"), format!("one\r\n{}\nlast", "字".repeat(2001))).unwrap();
    fs::write(e.wt.join("bin.dat"), b"a\0b").unwrap();
    fs::write(e.wt.join("app.min.js"), "x\n").unwrap();
    fs::write(e.wt.join("many.txt"), "x\n".repeat(2001)).unwrap();
    fs::write(e.wt.join("huge.txt"), "x".repeat(1_000_001)).unwrap();
    fs::write(e.wt.join("latin.txt"), b"caf\xe9\n").unwrap();
    fs::write(e.wt.join("empty.txt"), "").unwrap();
    let v = e.one();
    let mut sorted = names(&v);
    sorted.sort();
    assert_eq!((names(&v), v["total_files"].clone(), v["uncommitted"].clone()), (sorted, json!(11), json!(8)));
    let row = |p: &str| { let f = entry(&v, p); json!([f["status"], f["additions"], f["deletions"], f["uncommitted"], f["view"]]) };
    assert_eq!(row("new name.txt"), json!(["renamed", 1, 1, false, "text"]));
    assert_eq!(entry(&v, "new name.txt")["old_path"], "old name.txt");
    assert_eq!(row("README.md"), json!(["deleted", 0, 1, false, "text"]));
    assert_eq!(row("Cargo.lock"), json!(["added", 1, 0, false, "generated"]));
    assert_eq!(row("src/lib.rs"), json!(["modified", 2, 0, true, "text"]));
    assert_eq!(row("新 dir/n*.txt"), json!(["added", 3, 0, true, "text"]));
    assert_eq!(row("bin.dat"), json!(["added", null, null, true, "binary"]));
    assert_eq!(row("app.min.js"), json!(["added", 1, 0, true, "generated"]));
    assert_eq!(row("many.txt"), json!(["added", 2001, 0, true, "large"]));
    assert_eq!(row("huge.txt"), json!(["added", null, null, true, "large"]));

    let h = e.hunks("new name.txt");
    assert_eq!((h.as_array().unwrap().len(), h[0]["old_start"].clone(), h[0]["heading"].clone()), (1, json!(18), json!("line 16")));
    assert_eq!(h[0]["lines"], json!([[" ", "line 17"], [" ", "line 18"], [" ", "line 19"], ["-", "line 20"], ["+", "line twenty"], [" ", "line 21"], [" ", "line 22"], [" ", "line 23"]]));
    assert_eq!(e.hunks("src/lib.rs"), json!([{"old_start": 1, "new_start": 1, "heading": "", "lines": [[" ", "pub fn a() {}"], ["+", ""], ["+", "pub fn b() {}"]]}]));
    assert_eq!(e.hunks("README.md")[0]["lines"], json!([["-", "hi"]]));
    let untracked = json!([{"old_start": 0, "new_start": 1, "heading": "", "lines": [["+", "one"], ["+", format!("{}…", "字".repeat(2000))], ["+", "last"]]}]);
    assert_eq!(e.hunks("新 dir/n*.txt"), untracked);
    assert_eq!((e.hunks("latin.txt")[0]["lines"].clone(), e.hunks("empty.txt")), (json!([["+", "caf\u{fffd}"]]), json!([])));
    // Committed, the same file reads the same.
    g(&e.wt, &["add", "-A"]);
    g(&e.wt, &["commit", "-q", "-m", "all"]);
    assert_eq!(e.hunks("新 dir/n*.txt"), untracked);
    let v = e.one();
    for p in ["bin.dat", "Cargo.lock", "many.txt"] { assert_eq!(code(e.file(&v, p)), (409, "changes_not_text".into()), "{p}"); }
}

#[test]
fn a_stamp_changes_with_the_content_and_a_diff_belongs_to_its_list() {
    let e = Env::new();
    e.worktree_session("main");
    let stamp = |p: &str| s(&entry(&e.one(), p)["stamp"]);
    commit(&e.wt, "own.txt", "one\n");
    let committed = stamp("own.txt");
    assert_eq!(stamp("own.txt"), committed);
    let list = e.one();
    fs::write(e.wt.join("own.txt"), "two\n").unwrap();
    assert_ne!(stamp("own.txt"), committed, "the numbers are the same");
    // main moves on and takes the branch in: the list on screen still reads.
    g(&e.repo, &["merge", "-q", "zeno/fix"]);
    assert_eq!(e.file(&list, "own.txt").1["hunks"][0]["lines"], json!([["+", "two"]]));
    // A rename undone after the list was read: the new name reads as a new file.
    let old = json!({"id": list["id"], "base": e.base, "files": [{"path": "own.txt", "old_path": "README.md"}]});
    fs::remove_file(e.wt.join("README.md")).unwrap();
    assert_eq!(e.file(&old, "own.txt").1["hunks"][0]["lines"], json!([["+", "two"]]));
}

#[test]
fn long_lists_are_cut_but_counted() {
    let e = Env::new();
    e.worktree_session("main");
    for i in 0..510 { fs::write(e.wt.join(format!("f{i:04}")), "x\n").unwrap(); }
    let v = e.one();
    assert_eq!((names(&v).len(), v["total_files"].clone(), v["additions"].clone(), v["uncommitted"].clone()), (500, json!(510), json!(510), json!(510)));
}

#[test]
fn only_listed_files_are_read() {
    let e = Env::new();
    e.worktree_session("main");
    fs::write(e.r().join("secret.txt"), "k\n").unwrap();
    fs::write(e.wt.join("ok.txt"), "x\n").unwrap();
    let repo = e.one();
    let secret = e.r().join("secret.txt").to_string_lossy().into_owned();
    for p in ["README.md", "../secret.txt", "", ".git", &secret, "src"] { assert_eq!(code(e.file(&repo, p)), (404, "changes_file_not_found".into()), "{p}"); }
    // A folder is no file, also when something in it changed; and only commits can be compared with.
    fs::write(e.wt.join("src/lib.rs"), "changed\n").unwrap();
    assert_eq!(code(e.file(&repo, "src")), (404, "changes_file_not_found".into()));
    for base in ["", "main", "--output=x"] { assert_eq!(code(e.file(&json!({"id": repo["id"], "base": base, "files": []}), "ok.txt")), (400, "changes_range".into())); }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, e.wt.join("leak")).unwrap();
        for uncommitted in [true, false] {
            assert_eq!(entry(&e.one(), "leak")["view"], "link");
            assert_eq!(code(e.file(&repo, "leak")), (409, "changes_not_text".into()));
            if uncommitted { g(&e.wt, &["add", "-A"]); g(&e.wt, &["commit", "-q", "-m", "link"]); }
        }
    }
}

#[cfg(unix)]
#[test]
fn programs_named_by_the_repository_are_not_run() {
    let e = Env::new();
    e.worktree_session("main");
    let ran = e.r().join("ran");
    let hook = crate::base::testkit::write_exec_script(e.r(), "bin/hook", &format!("#!/bin/sh\necho x >> '{}'\n", ran.display()));
    fs::write(e.wt.join(".gitattributes"), "*.rs diff=own\n").unwrap();
    fs::write(e.wt.join("src/lib.rs"), "changed\n").unwrap();
    for key in ["core.fsmonitor", "diff.external", "diff.own.textconv", "diff.own.command"] { g(&e.repo, &["config", key, &hook.to_string_lossy()]); }
    assert_eq!(e.hunks("src/lib.rs")[0]["lines"], json!([["-", "pub fn a() {}"], ["+", "changed"]]));
    assert!(!ran.exists());
}

#[test]
fn other_workspaces_and_todos_are_refused() {
    let e = Env::new();
    let card = e.worktree_session("main");
    commit(&e.wt, "own.txt", "mine\n");
    let repo = e.one();
    let (id, base) = (s(&repo["id"]), s(&repo["base"]));
    let get = |d: &str, t: &str, p: &str| get_api(e.r(), d, t, p).unwrap();
    for d in ["", "all", "nope"] { assert_eq!(get(d, &e.todo, "").0, 400, "{d}"); }
    assert_eq!((get("company", &e.todo, "").0, get("company", "", &card).0, get("personal", "../x", "").0, get("personal", "", "../x").0), (404, 404, 400, 400));
    assert_eq!(get("personal", "", &card).1["repos"][0]["id"], json!(id));
    let other = todo(e.r(), "personal");
    assert_eq!(get("personal", &other, "").1["repos"], json!([]));
    assert_eq!(code(file(e.r(), "personal", &other, &repo, "own.txt")), (404, "changes_repo_not_found".into()));
    let theirs = todo(e.r(), "company");
    session(e.r(), "company", &theirs, "session_dir", json!({"repo_path": e.r()}));
    assert_eq!(code(file(e.r(), "company", &theirs, &repo, "own.txt")), (404, "changes_repo_not_found".into()));
    // The same through the routes.
    let q = |more: &[(&str, &str)]| [("domain", "personal"), ("todo_id", e.todo.as_str())].iter().chain(more).map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    let mut api = Api::new(e.r());
    assert_eq!(api.get("/api/sessions/changes", &q(&[])).unwrap().1["apps"].as_array().unwrap().last().unwrap()["id"], "folder");
    assert_eq!(api.get("/api/sessions/changes/file", &q(&[("repo", &id), ("base", &base), ("path", "own.txt")])).unwrap().0, 200);
    // Nothing is launched for an app that is not offered or a repository that is not the to-do's.
    let mut open = |todo: &str, repo: &str, app: &str| code(api.post("/api/sessions/changes/open", &json!({"domain": "personal", "todo_id": todo, "repo": repo, "app": app})).unwrap());
    assert_eq!(open(&e.todo, &id, "/bin/sh"), (400, "changes_app_unknown".into()));
    assert_eq!(open(&e.todo, "0000000000000000", "folder"), (404, "changes_repo_not_found".into()));
    assert_eq!(open(&other, &id, "folder"), (404, "changes_repo_not_found".into()));
}
