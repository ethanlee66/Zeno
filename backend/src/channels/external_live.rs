//! Live single-item lookup of linked external work items (MR / PR / issue / to-do / task) by number.
//!
//! The only thing in Zeno that may call an external item closed: a collector snapshot is hours old and lists only a
//! page of the items assigned to the owner, so absence from it proves nothing. Anything but a clear answer is `Unknown`.
use crate::{
    base::{events::{self, array}, sources::Collector, util::{Result, s}},
    data::todos::normalize_external_ref,
    channels::sync::git::{self, Http},
};
use serde_json::Value;
use std::{collections::{BTreeMap, HashSet}, path::Path, sync::{OnceLock, atomic::{AtomicBool, Ordering}}};

const TIMEOUT_SECS: u64 = 6;
const MAX_REFS: usize = 30;
const PARALLEL: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveState { Open, Closed, #[default] Unknown }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Live { pub state: LiveState, pub title: Option<String> }

/// What one connection said about one ref.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    Open(Option<String>), Closed(Option<String>),
    /// HTTP 404: this connection does not have the item, so another one may answer for it.
    Missing,
    /// Missing token, network / HTTP error or an unexpected value: nothing can be concluded.
    Failed,
}

/// Network, CLI and credential access, replaced in tests.
trait Fetch: Sync {
    fn token(&self, col: &Collector) -> Option<String>;
    fn get(&self, col: &Collector, url: &str, headers: &[(&str, String)]) -> (u16, Value);
    fn feishu_task(&self, col: &Collector, guid: &str) -> Result<Value>;
}

struct RealFetch<'a> { root: &'a Path, http: BTreeMap<String, Http> }
impl Fetch for RealFetch<'_> {
    fn token(&self, col: &Collector) -> Option<String> {
        let (root, cfg) = (self.root, &col.config);
        match col.kind.as_str() {
            "gitlab" => git::token(root, cfg),
            "github" => git::github_token(root, cfg, col.primary),
            "cnb" => git::cnb_token(root, cfg, &git::cnb_urls(cfg).ok()?.0, col.primary),
            _ => None,
        }
    }
    fn get(&self, col: &Collector, url: &str, headers: &[(&str, String)]) -> (u16, Value) {
        self.http.get(&col.source_key).map_or((0, Value::Null), |h| { let (st, v, _) = h.get(url, headers, 1); (st, v) })
    }
    fn feishu_task(&self, col: &Collector, guid: &str) -> Result<Value> {
        let args = crate::base::runtime::strings(&["task", "tasks", "get", "--task-guid", guid, "--format", "json"]);
        crate::channels::sync::feishu::call(self.root, &s(&col.config["profile"]), &args, TIMEOUT_SECS)
    }
}

/// One connection for the duration of a run: its token is resolved once, and after a network failure it is not asked again.
struct Conn<'a> { col: &'a Collector, token: Option<String>, down: AtomicBool, done_todos: OnceLock<(u16, Value)> }

/// Collector kind that can answer for a ref (`None`: no lookup exists, e.g. WeCom and DingTalk).
fn kind_of(lower: &str) -> Option<&'static str> {
    [("gitlab:", "gitlab"), ("github:", "github"), ("cnb:", "cnb"), ("feishu:task:", "feishu")].into_iter().find(|(p, _)| lower.starts_with(p)).map(|(_, k)| k)
}

fn title_of(v: &Value) -> Option<String> { Some(s(v).trim().to_string()).filter(|t| !t.is_empty()) }

fn by_state(status: u16, item: &Value, open: &[&str], closed: &[&str]) -> Answer {
    let state = s(&item["state"]);
    match status {
        404 => Answer::Missing,
        200 if open.contains(&state.as_str()) => Answer::Open(title_of(&item["title"])),
        200 if closed.contains(&state.as_str()) => Answer::Closed(title_of(&item["title"])),
        _ => Answer::Failed,
    }
}

/// `norm` is already normalised, so its parts hold only `[A-Za-z0-9_.-]`, `/` between non-dot segments, and digits.
fn ask(conn: &Conn, norm: &str, fetch: &dyn Fetch) -> Answer {
    let (col, mut it) = (conn.col, norm.splitn(3, ':'));
    let (_, sub, rest) = (it.next(), it.next().unwrap_or(""), it.next().unwrap_or(""));
    if col.kind == "feishu" {
        let Ok(data) = fetch.feishu_task(col, rest) else { return Answer::Failed };
        let title = title_of(&data["task"]["summary"]);
        return match s(&data["task"]["status"]).as_str() { "todo" => Answer::Open(title), "done" => Answer::Closed(title), _ => Answer::Failed };
    }
    let Some(token) = conn.token.as_deref().filter(|_| !conn.down.load(Ordering::Relaxed)) else { return Answer::Failed };
    let get = |url: &str, headers: &[(&str, String)]| {
        let (status, v) = fetch.get(col, url, headers);
        if status == 0 { conn.down.store(true, Ordering::Relaxed); }
        (status, v)
    };
    let (repo, num) = rest.rsplit_once(['#', '!']).unwrap_or(("", rest));
    match col.kind.as_str() {
        "gitlab" => {
            let base = s(&col.config["base_url"]);
            if base.trim().is_empty() { return Answer::Failed; }
            let (api, headers) = (format!("{}/api/v4", base.trim().trim_end_matches('/')), [("PRIVATE-TOKEN", token.to_string())]);
            if sub == "todo" {
                // No single-item endpoint. Ids are per instance, so "not in the done list" must never let another
                // instance's equal id decide: it is a failure, not a miss.
                let (st, done) = conn.done_todos.get_or_init(|| get(&format!("{api}/todos?state=done&per_page=100"), &headers));
                let hit = array(done).iter().find(|t| *st == 200 && s(&t["id"]) == num);
                return hit.map_or(Answer::Failed, |t| Answer::Closed(title_of(&t["target"]["title"])));
            }
            let (part, open, closed): (_, &[&str], &[&str]) = if sub == "mr" { ("merge_requests", &["opened", "locked"], &["merged", "closed"]) } else { ("issues", &["opened"], &["closed"]) };
            let (st, v) = get(&format!("{api}/projects/{}/{part}/{num}", repo.replace('/', "%2F")), &headers);
            by_state(st, &v, open, closed)
        }
        "github" => {
            let (st, v) = get(&format!("{}/repos/{repo}/issues/{num}", git::github_api_base(&col.config)), &git::github_headers(token));
            by_state(st, &v, &["open"], &["closed"])
        }
        "cnb" => {
            let Ok((_, api)) = git::cnb_urls(&col.config) else { return Answer::Failed };
            let (st, v) = get(&format!("{api}/{repo}/-/{}/{num}", if sub == "pr" { "pulls" } else { "issues" }), &git::cnb_headers(token));
            by_state(st, &v, &["open"], &["closed"])
        }
        _ => Answer::Failed,
    }
}

/// Several connections of one kind: any open wins, then any failure blocks a conclusion, then any closed counts.
fn combine(answers: Vec<Answer>) -> Live {
    let (mut closed, mut failed) = (None, false);
    for a in answers {
        match a {
            Answer::Open(title) => return Live { state: LiveState::Open, title },
            Answer::Closed(title) => closed = closed.or(Some(title)),
            Answer::Failed => failed = true,
            Answer::Missing => {}
        }
    }
    match closed { Some(title) if !failed => Live { state: LiveState::Closed, title }, _ => Live::default() }
}

/// Refs that can be looked up, normalised again (they reach URLs and a CLI) and de-duplicated by lower case.
fn askable(refs: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    refs.iter().filter_map(|r| normalize_external_ref(r)).filter(|r| {
        let l = r.to_ascii_lowercase();
        kind_of(&l).is_some() && !["gitlab:mr:!", "gitlab:issue:#", "feishu:task:-"].iter().any(|p| l.starts_with(p)) && seen.insert(l)
    }).collect()
}

fn lookup_with(root: &Path, cols: &[&Collector], refs: &[String], fetch: &dyn Fetch) -> BTreeMap<String, Live> {
    let mut refs = askable(refs);
    if refs.len() > MAX_REFS {
        events::log(root, &format!("External status: {} linked items to check, only the first {MAX_REFS} looked up this run", refs.len()));
        refs.truncate(MAX_REFS);
    }
    let kinds: HashSet<_> = refs.iter().filter_map(|r| kind_of(&r.to_ascii_lowercase())).collect();
    let conns: Vec<Conn> = cols.iter().filter(|c| kinds.contains(c.kind.as_str()))
        .map(|&col| Conn { col, token: if col.kind == "feishu" { None } else { fetch.token(col) }, down: AtomicBool::new(false), done_todos: OnceLock::new() }).collect();
    let one = |r: &String| {
        let kind = kind_of(&r.to_ascii_lowercase());
        combine(conns.iter().filter(|c| Some(c.col.kind.as_str()) == kind).map(|c| ask(c, r, fetch)).collect())
    };
    let mut out = BTreeMap::new();
    for chunk in refs.chunks(PARALLEL) {
        let results: Vec<Live> = std::thread::scope(|scope| {
            let hs: Vec<_> = chunk.iter().map(|r| { let one = &one; scope.spawn(move || one(r)) }).collect();
            hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        out.extend(chunk.iter().map(|r| r.to_ascii_lowercase()).zip(results));
    }
    out
}

/// Asks the enabled connections in `cols` (one domain's) about `refs`. Keyed by lower-cased ref; a missing key is `Unknown`.
pub fn lookup(root: &Path, cols: &[&Collector], refs: &[String]) -> BTreeMap<String, Live> {
    #[cfg(test)]
    if let Some(fake) = test_lookup(refs) { return fake; }
    if askable(refs).is_empty() { return BTreeMap::new(); }
    let http = cols.iter().filter(|c| matches!(c.kind.as_str(), "gitlab" | "github" | "cnb"))
        .filter_map(|c| Some((c.source_key.clone(), Http::with_timeout(root, &c.config, TIMEOUT_SECS).ok()?))).collect();
    lookup_with(root, cols, refs, &RealFetch { root, http })
}

#[cfg(test)]
thread_local! {
    static TEST_LIVE: std::cell::RefCell<BTreeMap<String, LiveState>> = const { std::cell::RefCell::new(BTreeMap::new()) };
    static TEST_ASKED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) };
}
/// Tests never reach the network: every ref is `Unknown` unless [`set_test_live`] says otherwise on this thread.
#[cfg(test)]
fn test_lookup(refs: &[String]) -> Option<BTreeMap<String, Live>> {
    let refs = askable(refs);
    TEST_ASKED.with(|a| a.borrow_mut().extend(refs.iter().cloned()));
    Some(TEST_LIVE.with(|m| refs.iter().map(|r| r.to_ascii_lowercase()).filter_map(|r| Some((r.clone(), Live { state: *m.borrow().get(&r)?, title: None }))).collect()))
}
#[cfg(test)]
pub fn set_test_live(states: &[(&str, LiveState)]) { TEST_LIVE.with(|m| *m.borrow_mut() = states.iter().map(|(r, st)| (r.to_ascii_lowercase(), *st)).collect()); }
/// The refs looked up on this thread since the last call.
#[cfg(test)]
pub fn take_test_asked() -> Vec<String> { TEST_ASKED.with(|a| a.take()) }

#[cfg(test)]
mod tests {
    use super::*;
    use LiveState::*;
    use serde_json::json;

    /// `(connection, url or task guid)` -> `(status, body)`; anything not listed is a network failure.
    #[derive(Default)]
    struct Fake { tokens: Vec<&'static str>, replies: Vec<(&'static str, String, u16, Value)>, asked: std::sync::Mutex<Vec<String>>, token_calls: std::sync::atomic::AtomicUsize }
    impl Fake {
        fn find(&self, col: &Collector, key: &str) -> (u16, Value) {
            self.asked.lock().unwrap().push(format!("{} {key}", col.connection));
            self.replies.iter().find(|(c, k, _, _)| *c == col.connection && k == key).map_or((0, Value::Null), |(_, _, st, v)| (*st, v.clone()))
        }
    }
    impl Fetch for Fake {
        fn token(&self, col: &Collector) -> Option<String> {
            self.token_calls.fetch_add(1, Ordering::Relaxed);
            self.tokens.contains(&col.connection.as_str()).then(|| "synthetic".into())
        }
        fn get(&self, col: &Collector, url: &str, headers: &[(&str, String)]) -> (u16, Value) {
            assert!(headers.iter().any(|(_, v)| v.contains("synthetic")));
            self.find(col, url)
        }
        fn feishu_task(&self, col: &Collector, guid: &str) -> Result<Value> {
            match self.find(col, guid) { (200, v) => Ok(v), _ => Err("not found".into()) }
        }
    }
    fn col(id: &str, kind: &str, config: Value) -> Collector {
        Collector { domain: "work".into(), kind: kind.into(), config, source_key: id.into(), inbox: "inbox/work".into(), inbox_key: "work".into(), account: None, connection: id.into(), primary: true, label: String::new() }
    }
    fn run(cols: &[Collector], refs: &[&str], fake: &Fake) -> Vec<LiveState> {
        let out = lookup_with(crate::base::util::test_root().path(), &cols.iter().collect::<Vec<_>>(), &refs.iter().map(|r| r.to_string()).collect::<Vec<_>>(), fake);
        refs.iter().map(|r| out.get(&r.to_ascii_lowercase()).map_or(Unknown, |l| l.state)).collect()
    }

    #[test]
    fn every_platform_maps_only_clear_answers() {
        let cols = [
            col("gl", "gitlab", json!({"base_url": "https://gl.invalid/"})), col("gh", "github", json!({})),
            col("cnb", "cnb", json!({"repos": ["a/b"], "api_base": "https://api.cnb.invalid"})), col("fs", "feishu", json!({"profile": "p"})),
            col("wc", "wecom", json!({})), col("dt", "dingtalk", json!({})),
        ];
        let (gl, gh, cnb) = ("https://gl.invalid/api/v4", "https://api.github.com/repos", "https://api.cnb.invalid");
        let st = |v: &str| json!({"state": v, "title": "T"});
        for (conn, r, key, cases) in [
            ("gl", "gitlab:mr:group/sub/cli!3", format!("{gl}/projects/group%2Fsub%2Fcli/merge_requests/3"), vec![(st("opened"), Open), (st("locked"), Open), (st("merged"), Closed), (st("closed"), Closed), (st("odd"), Unknown), (json!([]), Unknown)]),
            ("gl", "gitlab:issue:g/p#4", format!("{gl}/projects/g%2Fp/issues/4"), vec![(st("opened"), Open), (st("closed"), Closed), (st("merged"), Unknown)]),
            ("gl", "gitlab:todo:55", format!("{gl}/todos?state=done&per_page=100"), vec![(json!([{"id": 55}]), Closed), (json!([{"id": 5}]), Unknown), (json!({}), Unknown)]),
            ("gh", "github:pr:a/b#1", format!("{gh}/a/b/issues/1"), vec![(st("open"), Open), (st("closed"), Closed), (st(""), Unknown)]),
            ("gh", "github:issue:a/b#2", format!("{gh}/a/b/issues/2"), vec![(st("open"), Open), (st("closed"), Closed)]),
            ("cnb", "cnb:pr:a/b#1", format!("{cnb}/a/b/-/pulls/1"), vec![(st("open"), Open), (st("closed"), Closed), (st("merged"), Unknown)]),
            ("cnb", "cnb:issue:a/b#2", format!("{cnb}/a/b/-/issues/2"), vec![(st("open"), Open), (st("closed"), Closed)]),
            ("fs", "feishu:task:Task_1234", "Task_1234".to_string(), vec![(json!({"task": {"status": "todo"}}), Open), (json!({"task": {"status": "done", "summary": "T"}}), Closed), (json!({"task": {}}), Unknown)]),
        ] {
            let with = |status: u16, body: Value| Fake { tokens: vec!["gl", "gh", "cnb"], replies: vec![(conn, key.clone(), status, body)], ..Default::default() };
            for (body, want) in cases {
                let fake = with(200, body.clone());
                assert_eq!(run(&cols, &[r], &fake), [want], "{r} {body}");
                assert_eq!(*fake.asked.lock().unwrap(), [format!("{conn} {key}")]);
            }
            for status in [0, 301, 401, 404, 500] { assert_eq!(run(&cols, &[r], &with(status, st("closed"))), [Unknown], "{r} HTTP {status}"); }
        }
        // No lookup exists, or the ref cannot be placed: nothing is asked.
        let none = Fake { tokens: vec!["gl", "gh", "cnb"], ..Default::default() };
        let odd = ["wecom:todo:td_1", "wecom:approval:sp_1", "dingtalk:todo:dt_1", "gitlab:mr:!3", "gitlab:issue:#3", "commit:a1b2c3d", "deploy:v1", "gitlab:mr:../x!1", "github:pr:a/..#1", "feishu:task:--help"];
        assert!(run(&cols, &odd, &none).iter().all(|s| *s == Unknown) && none.asked.lock().unwrap().is_empty());
        assert_eq!(none.token_calls.load(Ordering::Relaxed), 0, "no credential is read when nothing can be asked");
    }

    #[test]
    fn several_connections_need_every_answer_to_agree() {
        let cols = [col("a", "github", json!({})), col("b", "github", json!({}))];
        let url = "https://api.github.com/repos/o/r/issues/1".to_string();
        let ask = |tokens: &[&'static str], a: (u16, &str), b: (u16, &str)| run(&cols, &["github:pr:o/r#1"], &Fake {
            tokens: tokens.to_vec(), replies: vec![("a", url.clone(), a.0, json!({"state": a.1})), ("b", url.clone(), b.0, json!({"state": b.1}))], ..Default::default()
        })[0];
        let both = ["a", "b"];
        assert_eq!(ask(&both, (200, "closed"), (404, "")), Closed);
        assert_eq!(ask(&both, (200, "closed"), (200, "open")), Open);
        assert_eq!(ask(&both, (401, ""), (200, "open")), Open);
        assert_eq!(ask(&both, (200, "closed"), (401, "")), Unknown);
        assert_eq!(ask(&both, (200, "closed"), (0, "")), Unknown);
        assert_eq!(ask(&both, (404, ""), (404, "")), Unknown);
        assert_eq!(ask(&["a"], (200, "closed"), (200, "closed")), Unknown, "a missing token is not an answer");
        // Two GitLab instances number their to-dos independently.
        let gl = [col("a", "gitlab", json!({"base_url": "https://a.invalid"})), col("b", "gitlab", json!({"base_url": "https://b.invalid"}))];
        let todos = |c: &'static str, v: Value| (c, format!("https://{c}.invalid/api/v4/todos?state=done&per_page=100"), 200, v);
        assert_eq!(run(&gl, &["gitlab:todo:7"], &Fake { tokens: both.to_vec(), replies: vec![todos("a", json!([])), todos("b", json!([{"id": 7}]))], ..Default::default() }), [Unknown]);
    }

    #[test]
    fn refs_are_deduplicated_and_capped_and_tokens_read_once() {
        let cols = [col("gh", "github", json!({}))];
        let refs: Vec<String> = (1..=40).map(|i| format!("github:pr:o/r#{i}")).chain(["GitHub:PR:O/R#1".to_string()]).collect();
        let replies = (1..=40).map(|i| ("gh", format!("https://api.github.com/repos/o/r/issues/{i}"), 200, json!({"state": "closed"}))).collect();
        let fake = Fake { tokens: vec!["gh"], replies, ..Default::default() };
        let got = run(&cols, &refs.iter().map(String::as_str).collect::<Vec<_>>(), &fake);
        assert_eq!((got[29], got[30], got[40]), (Closed, Unknown, Closed));
        assert_eq!((fake.asked.lock().unwrap().len(), fake.token_calls.load(Ordering::Relaxed)), (MAX_REFS, 1));
        // A connection that cannot be reached is not asked again.
        let down = Fake { tokens: vec!["gh"], ..Default::default() };
        run(&cols, &refs.iter().map(String::as_str).collect::<Vec<_>>(), &down);
        assert!(down.asked.lock().unwrap().len() <= PARALLEL);
    }
}
