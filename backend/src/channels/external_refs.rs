//! Shared external work-item index used by MCP `zeno_get_inbox`, single-shot triage and the catch-up guard.
//!
//! Keeping open-set indexing, multi-instance health folding, and page-limit truncation guards in one
//! place guarantees that single-shot triage (`[外部已关:...]`) and MCP (`external_ref_status`) can
//! never drift apart. A snapshot only proves an item open; an item missing from it is merely a candidate that
//! [`ExternalTracker::statuses`] asks about live (`external_live`): `closed`, `open`, or `unverified`.

use crate::{
    base::{events::array, sources::Collector, feishu_ids::is_human_peer_name, util::{self, s}},
    data::todos::{Todo, normalize_external_ref},
    channels::external_live::{self, LiveState},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub fn doc_healthy(doc: &Value) -> bool {
    doc.is_object() && s(&doc["api_status"]) == "ok" && doc["stale"] != true && array(&doc["errors"]).is_empty()
}

fn ref_status(ext_ref: &str, state: &str, source: &str, title: Option<&str>) -> Value {
    let mut v = json!({"ref": ext_ref, "state": state, "source": source});
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) { v["title"] = json!(t); }
    v
}

fn eval_state(ext_ref: &str, src: &str, open: Option<&str>, enabled: bool, healthy: bool, truncated: bool) -> Value {
    if let Some(t) = open { return ref_status(ext_ref, "open", src, Some(t)); }
    let st = if !enabled { "untracked_source" } else if !healthy { "unknown_stale" } else if truncated { "truncated_open_list" } else { "not_in_open_list" };
    ref_status(ext_ref, st, src, None)
}

fn first_non_empty(obj: &Value, keys: &[&str]) -> String {
    keys.iter().map(|k| s(&obj[*k]).trim().to_string()).find(|v| !v.is_empty()).unwrap_or_default()
}

fn opt_url(item: &Value) -> Option<&str> {
    item.get("url").and_then(Value::as_str).map(str::trim).filter(|u| !u.is_empty())
}

/// `<prefix><id>` from the first non-empty of `keys`.
fn id_ref(item: &Value, keys: &[&str], prefix: &str) -> Option<String> {
    let id = first_non_empty(item, keys);
    (!id.is_empty()).then(|| normalize_external_ref(&format!("{prefix}{id}"))).flatten()
}
const TASK_ID_KEYS: &[&str] = &["guid", "id", "task_id"];

fn forge_ref(item: &Value, kind: &str, sub: &str) -> Option<String> {
    let (repo, num) = (crate::channels::sync::git::cnb_repo(&s(&item["repo"])), s(&item["number"]).trim().to_string());
    (!repo.is_empty() && !num.is_empty()).then(|| normalize_external_ref(&format!("{kind}:{sub}:{repo}#{num}"))).flatten()
}

fn stamp_refs(items: Vec<Value>, open: &mut BTreeMap<String, String>, f: impl Fn(&Value) -> Option<(String, String, bool)>) -> Vec<Value> {
    items.into_iter().map(|mut item| {
        if let Some((ref_id, title, is_open)) = f(&item) {
            item["ref_id"] = json!(ref_id);
            if is_open { open.insert(ref_id.to_ascii_lowercase(), title); }
        }
        item
    }).collect()
}

fn gitlab_ref_id(item: &Value, kind: &str, sep: char) -> Option<String> {
    let try_ref = || (kind == "mr").then(|| s(&item["ref"]).trim().to_string()).filter(|r| !r.is_empty()).and_then(|r| normalize_external_ref(&format!("gitlab:mr:{r}")));
    let try_url = || opt_url(item).and_then(normalize_external_ref);
    let try_iid = || {
        let iid = s(&item["iid"]).trim().to_string();
        (!iid.is_empty() && iid.bytes().all(|b| b.is_ascii_digit())).then(|| format!("gitlab:{kind}:{sep}{iid}"))
    };
    try_ref().or_else(try_url).or_else(try_iid)
}

#[derive(Default)]
struct SourceState { enabled: bool, healthy: bool, truncated: bool, open: BTreeMap<String, String> }
impl SourceState {
    /// Folds another instance of the same kind in (extra connections): open sets union; an enabled instance's health
    /// and truncation only ever make the combined state less certain. Merging into the default is assignment.
    fn merge(&mut self, o: SourceState) {
        self.open.extend(o.open);
        if !self.enabled { (self.enabled, self.healthy, self.truncated) = (o.enabled, o.healthy, o.truncated); }
        else if o.enabled { self.healthy &= o.healthy; self.truncated |= o.truncated; }
    }
    fn check(&self, ext_ref: &str, src: &str, lower: &str) -> Value {
        eval_state(ext_ref, src, self.open.get(lower).map(String::as_str), self.enabled, self.healthy, self.truncated)
    }
}

#[derive(Default)]
struct GitLabKind { truncated: bool, open: BTreeMap<String, String>, iids: BTreeMap<String, String>, no_repo_iids: BTreeMap<String, String> }
impl GitLabKind {
    fn index(&mut self, item: &mut Value, ref_id: String, sep: char, kind_prefix: &str, no_repo_prefix: &str) {
        item["ref_id"] = json!(ref_id);
        let (title, lower, iid) = (s(&item["title"]), ref_id.to_ascii_lowercase(), s(&item["iid"]).trim().to_string());
        let iid_key = if iid.is_empty() { lower.rsplit_once(sep).map(|(_, n)| format!("{sep}{n}")).unwrap_or_default() } else { format!("{sep}{iid}") };
        if !iid_key.is_empty() {
            self.iids.insert(iid_key.clone(), title.clone());
            if lower.starts_with(no_repo_prefix) { self.no_repo_iids.insert(iid_key, title.clone()); }
        }
        // Also index the URL-normalized ref when present so subpath GitLab URLs and `references.full` both match.
        if let Some(url_ref) = opt_url(item).and_then(normalize_external_ref) {
            let ul = url_ref.to_ascii_lowercase();
            if ul.starts_with(kind_prefix) { self.open.entry(ul).or_insert_with(|| title.clone()); }
        }
        self.open.insert(lower, title);
    }
    fn check(&self, ext_ref: &str, lower: &str, rest: &str, sep: char, enabled: bool, healthy: bool) -> Value {
        let open = rest.rsplit_once(sep).and_then(|(repo, num)| {
            let k = format!("{sep}{num}");
            if repo.is_empty() { self.iids.get(&k) } else { self.open.get(lower).or_else(|| self.no_repo_iids.get(&k)) }
        });
        eval_state(ext_ref, "gitlab", open.map(String::as_str), enabled, healthy, self.truncated)
    }
}

#[derive(Default)]
struct RepoForge {
    enabled: bool, healthy: bool, monitored: BTreeSet<String>, assigned_truncated: Option<bool>,
    truncated_pulls: BTreeSet<String>, truncated_issues: BTreeSet<String>, open: BTreeMap<String, String>,
}
impl RepoForge {
    /// Same folding rule as [`SourceState::merge`]; an enabled instance without a repo list monitors every repo.
    fn merge(&mut self, o: RepoForge) {
        self.open.extend(o.open);
        self.truncated_pulls.extend(o.truncated_pulls);
        self.truncated_issues.extend(o.truncated_issues);
        if !self.enabled {
            (self.enabled, self.healthy, self.monitored, self.assigned_truncated) = (o.enabled, o.healthy, o.monitored, o.assigned_truncated);
        } else if o.enabled {
            self.healthy &= o.healthy;
            if self.monitored.is_empty() || o.monitored.is_empty() { self.monitored.clear(); } else { self.monitored.extend(o.monitored); }
            // `Some` (no repo list) overrides per-repo truncation in `check`; when only one side has it, any
            // truncation seen anywhere counts so a per-repo cut is never read as "not in the open list".
            let any_repo_cut = !self.truncated_pulls.is_empty() || !self.truncated_issues.is_empty();
            self.assigned_truncated = match (self.assigned_truncated, o.assigned_truncated) {
                (None, None) => None,
                (Some(a), Some(b)) => Some(a || b),
                (Some(t), None) | (None, Some(t)) => Some(t || any_repo_cut),
            };
        }
    }
    fn check(&self, ext_ref: &str, src: &str, lower: &str, rest: &str, is_pr: bool) -> Value {
        let repo = rest.rsplit_once('#').map_or("", |(r, _)| r);
        let in_scope = self.enabled && (self.monitored.is_empty() || self.monitored.contains(repo));
        let trunc = self.assigned_truncated.unwrap_or_else(|| (if is_pr { &self.truncated_pulls } else { &self.truncated_issues }).contains(repo));
        eval_state(ext_ref, src, self.open.get(lower).map(String::as_str), in_scope, self.healthy, trunc)
    }
}

#[derive(Default)]
pub struct ExternalTracker {
    feishu: SourceState, wecom_todos: SourceState, wecom_approvals: SourceState, dingtalk: SourceState, gitlab_todos: SourceState,
    gitlab_mrs: GitLabKind, gitlab_issues: GitLabKind, cnb: RepoForge, github: RepoForge,
    local_commits: Vec<(String, String)>,
}

impl ExternalTracker {
    /// Loads and ingests the snapshot of every connection in `cols` (one domain's enabled ones).
    pub fn load(root: &Path, cols: &[&Collector]) -> Self {
        let mut tracker = Self::default();
        for col in cols {
            let doc = collector_doc(root, col);
            match col.kind.as_str() {
                "feishu" => { tracker.ingest_feishu(&col.config, &doc); }
                "wecom" => { tracker.ingest_wecom(&col.config, &doc); }
                "dingtalk" => { tracker.ingest_dingtalk(&col.config, &doc); }
                "gitlab" => tracker.ingest_gitlab(&doc, None),
                "cnb" | "github" => tracker.ingest_forge(&col.kind, &col.config, &doc, None),
                _ => {}
            }
        }
        tracker
    }

    pub fn ingest_feishu(&mut self, cfg: &Value, latest: &Value) -> Vec<Value> {
        let (errs, warns, en) = (array(&latest["errors"]), array(&latest["warnings"]), cfg["collect_tasks"] == true);
        let mut state = SourceState {
            enabled: en,
            truncated: warns.iter().any(|w| s(w).starts_with("tasks:") && s(w).contains("has_more")),
            healthy: en && !s(&latest["synced_at"]).trim().is_empty() && !errs.iter().any(|e| s(e).starts_with("tasks:")),
            open: BTreeMap::new(),
        };
        let tasks = stamp_refs(array(&latest["tasks"]).to_vec(), &mut state.open, |t| {
            id_ref(t, TASK_ID_KEYS, "feishu:task:").map(|rid| (rid, first_non_empty(t, &["summary", "title"]), true))
        });
        self.feishu.merge(state);
        tasks
    }

    pub fn ingest_wecom(&mut self, cfg: &Value, doc: &Value) -> (Vec<Value>, Vec<Value>) {
        let healthy = doc_healthy(doc);
        let cap = cfg.get("max_items_per_sync").and_then(Value::as_i64).unwrap_or(50).clamp(1, 200) as usize;
        let todo_en = cfg.get("collect_todos").and_then(Value::as_bool).unwrap_or(true);
        let raw_todos = array(&doc["todos"]).to_vec();
        let mut todo_state = SourceState { enabled: todo_en, healthy: todo_en && healthy, truncated: raw_todos.len() >= cap, open: BTreeMap::new() };
        let wc_todos = stamp_refs(raw_todos, &mut todo_state.open, |it| {
            id_ref(it, &["id"], "wecom:todo:").map(|rid| (rid, s(&it["title"]), it["is_done"] != true))
        });
        self.wecom_todos.merge(todo_state);

        let app_en = cfg["collect_approvals"] == true;
        let raw_apps = array(&doc["approvals"]).to_vec();
        let mut app_state = SourceState { enabled: app_en, healthy: app_en && healthy, truncated: raw_apps.len() >= cap, open: BTreeMap::new() };
        let wc_approvals = stamp_refs(raw_apps, &mut app_state.open, |it| {
            id_ref(it, &["id"], "wecom:approval:").map(|rid| (rid, s(&it["title"]), it["is_done"] != true))
        });
        self.wecom_approvals.merge(app_state);
        (wc_todos, wc_approvals)
    }

    pub fn ingest_dingtalk(&mut self, cfg: &Value, doc: &Value) -> Vec<Value> {
        let en = !s(&cfg["union_id"]).trim().is_empty() && cfg.get("collect_todos").and_then(Value::as_bool).unwrap_or(true);
        let mut state = SourceState { enabled: en, healthy: en && doc_healthy(doc), truncated: false, open: BTreeMap::new() };
        let dt_todos = stamp_refs(array(&doc["todos"]).to_vec(), &mut state.open, |it| {
            id_ref(it, &["id"], "dingtalk:todo:").map(|rid| (rid, s(&it["title"]), it["is_done"] != true))
        });
        self.dingtalk.merge(state);
        dt_todos
    }

    pub fn ingest_local_repos(&mut self, repos_doc: &Value) -> Vec<Value> {
        let mut all = array(&repos_doc["repos"]).to_vec();
        for repo in &mut all {
            let (name, lower) = (s(&repo["name"]).trim().to_string(), s(&repo["name"]).trim().to_ascii_lowercase());
            if let Some(commits) = repo.get_mut("recent_commits").and_then(Value::as_array_mut) {
                for c in commits {
                    let hash = s(&c["hash"]).trim().to_ascii_lowercase();
                    if hash.len() >= 7 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                        c["ref_id"] = json!(if name.is_empty() { format!("commit:{hash}") } else { format!("commit:{name}@{hash}") });
                        self.local_commits.push((lower.clone(), hash));
                    }
                }
            }
        }
        all.into_iter().take(12).collect()
    }

    pub fn ingest_gitlab(&mut self, doc: &Value, mut out: Option<&mut Value>) {
        // Missing snapshot for an enabled collector counts as enabled + unhealthy so it poisons multi-instance
        // health instead of silently skipping the instance.
        let enabled = !(doc.is_object() && s(&doc["api_status"]) == "token_not_configured");
        let raw_todos = array(&doc["todos"]).to_vec();
        let mut todos = SourceState { enabled, healthy: enabled && doc_healthy(doc), truncated: raw_todos.len() >= 30, open: BTreeMap::new() };
        let stamped_todos = stamp_refs(raw_todos, &mut todos.open, |t| {
            id_ref(t, &["id"], "gitlab:todo:").map(|rid| (rid, s(&t["title"]), true))
        });
        if let Some(o) = out.as_deref_mut() { o["todos"] = json!(stamped_todos); }
        self.gitlab_todos.merge(todos);

        let mut mr_lens = [0usize; 3];
        for (idx, field) in ["assigned_mrs", "created_mrs", "recent_open_mrs"].iter().enumerate() {
            let mut list = array(&doc[*field]).to_vec();
            mr_lens[idx] = list.len();
            for m in &mut list {
                if let Some(rid) = gitlab_ref_id(m, "mr", '!') {
                    self.gitlab_mrs.index(m, rid, '!', "gitlab:mr:", "gitlab:mr:!");
                }
            }
            if idx < 2 {
                if let Some(o) = out.as_deref_mut() { o[*field] = json!(list); }
            }
        }
        self.gitlab_mrs.truncated |= mr_lens[0] >= 30 || mr_lens[1] >= 30 || mr_lens[2] >= 15 || doc["recent_open_mrs_truncated"] == true;

        let mut issues = array(&doc["assigned_issues"]).to_vec();
        self.gitlab_issues.truncated |= issues.len() >= 30;
        for i in &mut issues {
            if let Some(rid) = gitlab_ref_id(i, "issue", '#') {
                self.gitlab_issues.index(i, rid, '#', "gitlab:issue:", "gitlab:issue:#");
            }
        }
        if let Some(o) = out { o["assigned_issues"] = json!(issues); }
    }

    pub fn ingest_forge(&mut self, kind: &str, cfg: &Value, doc: &Value, out: Option<&mut Value>) {
        let monitored: BTreeSet<String> = array(&cfg["repos"]).iter().map(|v| crate::channels::sync::git::cnb_repo(&s(v)).to_ascii_lowercase()).filter(|v| !v.is_empty()).collect();
        let mut open = BTreeMap::new();
        let mut stamp_items = |raw: Vec<Value>, sub: &str| -> (Vec<Value>, BTreeSet<String>) {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            let stamped = raw.into_iter().map(|mut item| {
                let repo = crate::channels::sync::git::cnb_repo(&s(&item["repo"]));
                if !repo.is_empty() { *counts.entry(repo.to_ascii_lowercase()).or_insert(0) += 1; }
                if let Some(rid) = forge_ref(&item, kind, sub) {
                    item["ref_id"] = json!(rid);
                    open.insert(rid.to_ascii_lowercase(), s(&item["title"]));
                }
                item
            }).collect();
            (stamped, counts.into_iter().filter(|(_, c)| *c >= 20).map(|(r, _)| r).collect())
        };
        let (pulls, truncated_pulls) = stamp_items(array(&doc["pulls"]).to_vec(), "pr");
        let (issues, truncated_issues) = stamp_items(array(&doc["issues"]).to_vec(), "issue");
        let total_assigned = pulls.len() + issues.len();
        if let Some(o) = out {
            o["open_pulls"] = json!(pulls);
            o["open_issues"] = json!(issues.into_iter().take(20).collect::<Vec<_>>());
        }
        let enabled = if kind == "cnb" {
            !(doc.is_object() && s(&doc["api_status"]) == "no_repos") && (!monitored.is_empty() || doc.is_object())
        } else {
            true
        };
        let forge = RepoForge {
            enabled, healthy: enabled && doc_healthy(doc),
            assigned_truncated: (kind != "cnb" && monitored.is_empty()).then_some(total_assigned >= 25),
            monitored, truncated_pulls, truncated_issues, open,
        };
        if kind == "cnb" { self.cnb.merge(forge); } else { self.github.merge(forge); }
    }

    /// Final `external_ref_status` entry per ref of the open to-dos. Refs missing from a healthy snapshot are looked up
    /// live in `cols`, except those only on rejected or snoozed to-dos.
    pub fn statuses(&self, root: &Path, cols: &[&Collector], todos: &[Todo]) -> BTreeMap<String, Value> {
        let (mut out, mut ask) = (BTreeMap::new(), vec![]);
        for t in todos.iter().filter(|t| !t.done) {
            for r in &t.external_refs {
                let st = out.entry(r.clone()).or_insert_with(|| self.check(r));
                if is_candidate(st) && !t.rejected && !t.snoozed && !ask.contains(r) { ask.push(r.clone()); }
            }
        }
        let live = external_live::lookup(root, cols, &ask);
        for (r, st) in out.iter_mut().filter(|(_, st)| is_candidate(st)) {
            let found = live.get(&r.to_ascii_lowercase()).cloned().unwrap_or_default();
            let state = match found.state { LiveState::Open => "open", LiveState::Closed => "closed", LiveState::Unknown => "unverified" };
            *st = ref_status(r, state, &s(&st["source"]), found.title.as_deref());
        }
        out
    }

    /// Snapshot-only state; [`Self::statuses`] resolves the two candidate states before anything leaves this module.
    fn check(&self, ext_ref: &str) -> Value {
        let lower = ext_ref.to_ascii_lowercase();
        if let Some(r) = lower.strip_prefix("cnb:pr:").or_else(|| lower.strip_prefix("cnb:issue:")) {
            return self.cnb.check(ext_ref, "cnb", &lower, r, lower.starts_with("cnb:pr:"));
        }
        if let Some(r) = lower.strip_prefix("github:pr:").or_else(|| lower.strip_prefix("github:issue:")) {
            return self.github.check(ext_ref, "github", &lower, r, lower.starts_with("github:pr:"));
        }
        let (gl_en, gl_ok) = (self.gitlab_todos.enabled, self.gitlab_todos.healthy);
        if let Some(r) = lower.strip_prefix("gitlab:mr:") { return self.gitlab_mrs.check(ext_ref, &lower, r, '!', gl_en, gl_ok); }
        if let Some(r) = lower.strip_prefix("gitlab:issue:") { return self.gitlab_issues.check(ext_ref, &lower, r, '#', gl_en, gl_ok); }
        if lower.starts_with("gitlab:todo:") { return self.gitlab_todos.check(ext_ref, "gitlab", &lower); }
        if lower.starts_with("feishu:task:") { return self.feishu.check(ext_ref, "feishu", &lower); }
        if lower.starts_with("wecom:todo:") { return self.wecom_todos.check(ext_ref, "wecom", &lower); }
        if lower.starts_with("wecom:approval:") { return self.wecom_approvals.check(ext_ref, "wecom", &lower); }
        if lower.starts_with("dingtalk:todo:") { return self.dingtalk.check(ext_ref, "dingtalk", &lower); }
        if let Some(r) = lower.strip_prefix("commit:") {
            let (want_repo, want_sha) = r.rsplit_once('@').map_or((None, r), |(rp, sha)| (Some(rp), sha));
            let seen = self.local_commits.iter().any(|(rp, sha)| want_repo.is_none_or(|w| w == rp || rp.ends_with(&format!("/{w}"))) && (sha.starts_with(want_sha) || want_sha.starts_with(sha)));
            return ref_status(ext_ref, if seen { "local_commit_seen" } else { "recorded" }, "git", None);
        }
        ref_status(ext_ref, "recorded", "deploy", None)
    }
}

fn is_candidate(status: &Value) -> bool { status["state"] == "not_in_open_list" || status["state"] == "truncated_open_list" }

/// A connection's snapshot document (`latest.json`, or `<kind>_api.json`).
pub fn collector_doc(root: &Path, col: &Collector) -> Value {
    let dir = root.join(col.out_rel());
    util::read_json(&dir.join(if matches!(col.kind.as_str(), "feishu" | "mail") || crate::base::chat_rows::of_kind(&col.kind).is_some() { "latest.json".into() } else { format!("{}_api.json", col.kind) }))
}

/// One open item of a snapshot that may become a to-do. All text is third-party data.
#[derive(Clone, Debug, Default)]
pub struct SnapshotItem {
    /// The external ref, or the message id of a flagged Feishu message.
    pub id: String,
    pub flag: bool,
    /// What it is, when the channel does not already say so (`MR`, `Issue`, a GitLab to-do's action …).
    pub what: String,
    pub title: String, pub url: String,
    /// Repo path, or the chat of a flagged message.
    pub place: String,
    pub author: String, pub at: String,
}

/// The open items of one snapshot: work assigned to or waiting for the owner, the PR / issue lists of CNB and GitHub,
/// and messages the owner flagged. MRs the owner opened are left out.
pub fn snapshot_items(kind: &str, doc: &Value) -> Vec<SnapshotItem> {
    let mut out = vec![];
    let mut push = |field: &str, what: &str, id: &dyn Fn(&Value) -> Option<String>| {
        for it in array(&doc[field]).iter().filter(|v| v["is_done"] != true && s(&v["status"]) != "done") {
            let Some(id) = id(it) else { continue };
            let repo = id.splitn(3, ':').nth(2).and_then(|r| r.rsplit_once(['#', '!'])).map(|(r, _)| r.to_string()).unwrap_or_default();
            out.push(SnapshotItem {
                what: if field == "todos" && kind == "gitlab" { s(&it["action"]) } else { what.into() },
                title: first_non_empty(it, &["title", "summary"]), url: first_non_empty(it, &["url", "html_url"]),
                place: if repo.is_empty() { s(&it["project"]) } else { repo },
                author: first_non_empty(it, &["author", "creator", "applicant"]), id, ..Default::default()
            });
        }
    };
    match kind {
        "cnb" | "github" => {
            push("pulls", "PR", &|v| forge_ref(v, kind, "pr"));
            push("issues", "Issue", &|v| forge_ref(v, kind, "issue"));
        }
        "gitlab" => {
            push("todos", "", &|v| id_ref(v, &["id"], "gitlab:todo:"));
            push("assigned_mrs", "MR", &|v| gitlab_ref_id(v, "mr", '!'));
            push("assigned_issues", "Issue", &|v| gitlab_ref_id(v, "issue", '#'));
        }
        "dingtalk" => push("todos", "", &|v| id_ref(v, &["id"], "dingtalk:todo:")),
        "wecom" => {
            push("todos", "", &|v| id_ref(v, &["id"], "wecom:todo:"));
            push("approvals", "approval", &|v| id_ref(v, &["id"], "wecom:approval:"));
        }
        "feishu" => {
            push("tasks", "", &|v| id_ref(v, TASK_ID_KEYS, "feishu:task:"));
            for f in array(&doc["flags"]) {
                // A flag whose message was not delivered with it says nothing yet; it counts as new once it does.
                let (id, content) = (["item_id", "message_id", "id"].iter().map(|k| s(&f[*k])).find(|v| v.starts_with("om_")), s(&f["content"]));
                let Some(id) = id.filter(|_| !content.trim().is_empty()) else { continue };
                let sender = if f["sender"].is_object() { s(&f["sender"]["name"]) } else { s(&f["sender"]) };
                out.push(SnapshotItem {
                    id, flag: true, title: content, place: s(&f["chat_name"]), author: if is_human_peer_name(&sender) { sender } else { String::new() },
                    at: s(&f["create_time"]), ..Default::default()
                });
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_merge_never_turns_a_per_repo_cut_into_not_in_open_list() {
        let listed = RepoForge { enabled: true, healthy: true, monitored: ["a/b".to_string()].into(), truncated_pulls: ["a/b".to_string()].into(), ..Default::default() };
        let unlisted = RepoForge { enabled: true, healthy: true, assigned_truncated: Some(false), ..Default::default() };
        let mut merged = RepoForge::default();
        merged.merge(listed);
        merged.merge(unlisted);
        assert_eq!(merged.check("github:pr:a/b#9", "github", "github:pr:a/b#9", "a/b#9", true)["state"], "truncated_open_list");
        // Merging into the default is plain assignment (single-instance behaviour unchanged).
        let mut one = RepoForge::default();
        one.merge(RepoForge { enabled: true, healthy: true, assigned_truncated: Some(false), truncated_pulls: ["x/y".to_string()].into(), ..Default::default() });
        assert_eq!(one.check("github:pr:x/y#1", "github", "github:pr:x/y#1", "x/y#1", true)["state"], "not_in_open_list");
    }

    #[test]
    fn gitlab_recent_open_mrs_prevents_false_closure_and_respects_truncation() {
        let mut tr = ExternalTracker::default();
        tr.ingest_gitlab(&json!({
            "api_status": "ok", "stale": false, "errors": [],
            "todos": [], "assigned_mrs": [], "created_mrs": [], "assigned_issues": [],
            "recent_open_mrs": [
                {"iid": 3, "title": "CLI feat", "author": "teammate", "url": "https://gitlab.example/group/cli/-/merge_requests/3"},
                {"iid": 4, "title": "CLI fix", "author": "teammate", "url": "https://gitlab.example/group/cli/-/merge_requests/4"},
            ],
        }), None);
        assert_eq!(tr.check("gitlab:mr:group/cli!3")["state"], "open");
        assert_eq!(tr.check("gitlab:mr:group/cli!4")["state"], "open");
        assert_eq!(tr.check("gitlab:mr:group/cli!9")["state"], "not_in_open_list");

        // 15 items in recent_open_mrs hits per_page=15 -> missing MRs must read as truncated, not closed.
        let mut cut = ExternalTracker::default();
        let fifteen: Vec<Value> = (1..=15).map(|i| json!({"iid": i, "title": format!("MR {i}"), "url": format!("https://gitlab.example/group/repo/-/merge_requests/{i}")})).collect();
        cut.ingest_gitlab(&json!({"api_status": "ok", "stale": false, "errors": [], "todos": [], "assigned_mrs": [], "created_mrs": [], "assigned_issues": [], "recent_open_mrs": fifteen}), None);
        assert_eq!(cut.check("gitlab:mr:group/repo!1")["state"], "open");
        assert_eq!(cut.check("gitlab:mr:group/repo!99")["state"], "truncated_open_list");

        // Explicit truncation flag (e.g. >30d open MRs filtered out by sync) also prevents false closure.
        let mut filtered = ExternalTracker::default();
        filtered.ingest_gitlab(&json!({"api_status": "ok", "stale": false, "errors": [], "todos": [], "assigned_mrs": [], "created_mrs": [], "assigned_issues": [], "recent_open_mrs": [], "recent_open_mrs_truncated": true}), None);
        assert_eq!(filtered.check("gitlab:mr:group/repo!99")["state"], "truncated_open_list");
    }

    #[test]
    fn missing_snapshot_on_second_instance_poisons_multi_instance_health() {
        let mut tr = ExternalTracker::default();
        tr.ingest_gitlab(&json!({"api_status": "ok", "stale": false, "errors": [], "todos": [], "assigned_mrs": [], "created_mrs": [], "recent_open_mrs": [], "assigned_issues": []}), None);
        assert_eq!(tr.check("gitlab:mr:g/p!9")["state"], "not_in_open_list");
        tr.ingest_gitlab(&Value::Null, None);
        assert_eq!(tr.check("gitlab:mr:g/p!9")["state"], "unknown_stale");
    }

    #[test]
    fn statuses_resolve_candidates_live_and_skip_inactive_todos() {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work", "is_default": true}]));
        let store = crate::data::todos::Todos::new(root.path());
        let add = |title: &str, r: &str| s(&store.add("work", "active", "", title, &json!({"children": [format!("关联：`{r}`")]})).unwrap()["todo"]["id"]);
        add("a", "github:pr:a/b#1"); add("b", "github:pr:a/b#2"); add("c", "github:pr:a/b#3"); add("d", "github:pr:a/b#4"); add("w", "wecom:todo:td_1");
        for (title, r, change) in [("e", "github:pr:a/b#5", json!({"snooze": "2099-01-01"})), ("f", "github:pr:a/b#6", json!({"rejected": true})), ("g", "github:pr:a/b#7", json!({"done": true}))] {
            assert_eq!(store.update("work", &add(title, r), &change).unwrap()["ok"], true);
        }
        let mut tr = ExternalTracker::default();
        tr.ingest_forge("github", &json!({}), &json!({"api_status": "ok", "pulls": [{"repo": "a/b", "number": 1, "title": "One"}], "issues": []}), None);
        tr.ingest_wecom(&json!({}), &json!({"api_status": "ok", "todos": [], "approvals": []}));
        external_live::set_test_live(&[("github:pr:a/b#1", LiveState::Closed), ("github:pr:a/b#2", LiveState::Closed), ("github:pr:a/b#3", LiveState::Open), ("github:pr:a/b#5", LiveState::Closed), ("wecom:todo:td_1", LiveState::Closed)]);
        external_live::take_test_asked();
        let st = tr.statuses(root.path(), &[], &store.list("work", true).unwrap());
        let got: Vec<_> = st.iter().map(|(r, v)| format!("{} {}", r.rsplit(':').next().unwrap(), s(&v["state"]))).collect();
        let asked: BTreeSet<_> = external_live::take_test_asked().into_iter().collect();
        external_live::set_test_live(&[]);
        assert_eq!(got, ["a/b#1 open", "a/b#2 closed", "a/b#3 open", "a/b#4 unverified", "a/b#5 unverified", "td_1 unverified"]);
        assert_eq!(asked, ["github:pr:a/b#2", "github:pr:a/b#3", "github:pr:a/b#4"].map(String::from).into());
    }

    #[test]
    fn snapshot_items_keep_open_work_of_every_kind() {
        let ids = |kind: &str, doc: Value| snapshot_items(kind, &doc).into_iter().map(|i| i.id).collect::<Vec<_>>();
        let gl = json!({"todos": [{"id": 5, "action": "review_requested", "project": "g/p", "title": "T"}], "assigned_mrs": [{"iid": 3, "ref": "g/p!3"}],
            "created_mrs": [{"iid": 4, "ref": "g/p!4"}], "assigned_issues": [{"iid": 6, "url": "https://gitlab.example/g/p/-/issues/6"}]});
        assert_eq!(ids("gitlab", gl.clone()), ["gitlab:todo:5", "gitlab:mr:g/p!3", "gitlab:issue:g/p#6"]);
        let todo = &snapshot_items("gitlab", &gl)[0];
        assert_eq!((todo.what.as_str(), todo.place.as_str(), todo.title.as_str()), ("review_requested", "g/p", "T"));
        assert_eq!(ids("github", json!({"pulls": [{"repo": "a/b", "number": 1}], "issues": [{"repo": "a/b", "number": 2}]})), ["github:pr:a/b#1", "github:issue:a/b#2"]);
        assert_eq!(ids("wecom", json!({"todos": [{"id": "td_1"}, {"id": "td_2", "is_done": true}], "approvals": [{"id": "sp_1", "status": "1"}]})), ["wecom:todo:td_1", "wecom:approval:sp_1"]);
        assert_eq!(ids("dingtalk", json!({"todos": [{"id": "dt_1", "is_done": false}]})), ["dingtalk:todo:dt_1"]);
        assert_eq!(ids("feishu", json!({"tasks": [{"guid": "task_1"}], "flags": [{"item_id": "om_1", "content": "hi"}, {"item_id": "om_2"}, {"item_id": "omt_3", "content": "x"}]})), ["feishu:task:task_1", "om_1"]);
    }
}
