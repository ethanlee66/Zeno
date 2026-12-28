//! GitLab/CNB/GitHub read-only APIs and local git activity, including stale-data retention.
use super::{CollectorState, arr, cfg_bool, cfg_i64, first_present, merge_obj};
use crate::{runtime, util::{self, Result, s}};
use chrono::{Duration, Local};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, env, fs, path::Path, time::Duration as StdDuration};

pub fn roots(cfg: &Value) -> Vec<String> {
    let mut raw = if cfg["local_repo_roots"].is_string() { vec![cfg["local_repo_roots"].clone()] } else { arr(&cfg["local_repo_roots"]) };
    raw.push(cfg["local_repo_root"].clone());
    let mut out = vec![];
    for p in raw.iter().filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty())) {
        if !out.iter().any(|x| x == p) { out.push(p.into()); }
    }
    out
}

pub fn scan(root: &Path, roots: &[String], hours: i64) -> Vec<Value> {
    let (mut seen, mut out) = (HashSet::new(), vec![]);
    for raw in roots {
        let base = Path::new(raw);
        let candidates = if base.join(".git").exists() { vec![base.to_path_buf()] } else {
            let mut ps: Vec<_> = fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && p.join(".git").exists()).collect();
            ps.sort();
            ps
        };
        for repo in candidates {
            let Ok(real) = util::canonicalize(&repo) else { continue };
            if !seen.insert(real.clone()) { continue; }
            let call = |args: &[&str]| {
                let mut cmd = runtime::strings(&["git", "-C", &real.to_string_lossy()]);
                cmd.extend(runtime::strings(args));
                runtime::run(root, &cmd, 5.0, None, None).stdout
            };
            let branch = call(&["branch", "--show-current"]).trim().to_string();
            let remote = call(&["remote", "get-url", "origin"]).trim().to_string();
            let status = call(&["-c", "core.quotepath=false", "status", "--porcelain"]);
            let dirty: Vec<_> = status.lines().filter(|l| !l.trim().is_empty()).collect();
            let commits: Vec<_> = call(&["log", &format!("--since={hours} hours ago"), "--pretty=format:%h|%ad|%an|%s", "--date=short", "-n", "5"])
                .lines()
                .filter_map(|l| {
                    let p: Vec<_> = l.splitn(4, '|').collect();
                    (p.len() == 4).then(|| json!({"hash": p[0], "date": p[1], "author": p[2], "subject": p[3]}))
                })
                .collect();
            if !dirty.is_empty() || !commits.is_empty() || !matches!(branch.as_str(), "" | "main" | "master" | "dev") {
                out.push(json!({
                    "name": repo.file_name().unwrap_or_default().to_string_lossy(), "path": real, "branch": branch,
                    "remote": remote, "dirty_count": dirty.len(), "dirty_sample": dirty.iter().take(8).collect::<Vec<_>>(), "recent_commits": commits,
                }));
            }
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse((r["recent_commits"].as_array().is_some_and(|a| !a.is_empty()), r["dirty_count"].as_u64().unwrap_or(0))));
    out
}

fn local(root: &Path, cfg: &Value, out: &Path) -> Result<usize> {
    let repos = scan(root, &roots(cfg), cfg_i64(cfg, "recent_commit_hours", 72));
    util::write_json(&out.join("local_repos.json"), &json!({"synced_at": util::iso_now(), "active_repos_count": repos.len(), "repos": repos}))?;
    Ok(repos.len())
}

pub fn token(root: &Path, cfg: &Value) -> Option<String> {
    if let Some(v) = env::var(s(&cfg["env_var"]).trim()).ok().filter(|v| !v.trim().is_empty()) {
        return Some(v.trim().into());
    }
    let service = s(&cfg["keychain_service"]);
    (!service.trim().is_empty()).then(|| util::keychain_get(root, service.trim()).ok()).flatten()
}

pub struct Http { client: reqwest::blocking::Client }
impl Http {
    pub fn new(root: &Path, cfg: &Value) -> Result<Self> { Self::with_timeout(root, cfg, 12) }
    pub fn with_timeout(root: &Path, cfg: &Value, secs: u64) -> Result<Self> {
        let b = reqwest::blocking::Client::builder().timeout(StdDuration::from_secs(secs)).redirect(reqwest::redirect::Policy::none());
        let b = runtime::configure_http_proxy(b, root, cfg["no_proxy"] == true)?;
        Ok(Self { client: b.build().map_err(|e| e.to_string())? })
    }
    pub fn get(&self, url: &str, headers: &[(&str, String)], attempts: usize) -> (u16, Value, String) {
        let (mut status, mut error) = (0, String::new());
        for attempt in 0..attempts.max(1) {
            if attempt > 0 { std::thread::sleep(StdDuration::from_secs(if attempt == 1 { 1 } else { 3 })); }
            let resp = match headers.iter().fold(self.client.get(url), |r, (k, v)| r.header(*k, v)).send() {
                Ok(r) => r,
                Err(e) => { status = 0; error = e.to_string(); continue; }
            };
            status = resp.status().as_u16();
            if !(200..300).contains(&status) {
                error = format!("HTTP {status}");
                if status == 429 || status >= 500 { continue; }
                return (status, Value::Null, error);
            }
            return match resp.json() {
                Ok(v) => (status, v, String::new()),
                Err(e) => (status, Value::Null, format!("invalid JSON: {e}")),
            };
        }
        if attempts > 1 { error = format!("{error} (after {attempts} attempts)"); }
        (status, Value::Null, error)
    }
}

fn repos_from_cfg(cfg: &Value) -> Vec<String> {
    arr(&cfg["repos"]).iter().map(s).map(|v| cnb_repo(&v)).filter(|v| !v.is_empty()).collect()
}

fn save_missing_repo_api(cs: &CollectorState, local: usize, last_ok: Value) -> Result<Value> {
    cs.save_missing(
        json!({"stale": true, "stale_since": cs.prev_stale_since}),
        json!({
            "active_local_repos": local, "open_pulls": arr(&cs.previous["pulls"]).len(),
            "open_issues": arr(&cs.previous["issues"]).len(), "stale": true,
            "stale_since": cs.prev_stale_since, "last_ok_at": last_ok,
        }),
    )
}

pub fn gitlab(root: &Path, cfg: &Value, out: &Path) -> Result<Value> {
    if cfg["enabled"] != true { return Ok(json!({"status": "disabled"})); }
    let (local, client, tok) = (local(root, cfg, out)?, Http::new(root, cfg)?, token(root, cfg));
    gitlab_api(cfg, out, local, tok.as_deref(), &|url, h| client.get(url, h, 2))
}

const GITLAB_PARTS: [&str; 7] = ["todos", "assigned_mrs", "created_mrs", "recent_open_mrs", "assigned_issues", "recent_projects", "recent_events"];

fn gitlab_api(cfg: &Value, out: &Path, local: usize, token: Option<&str>, fetch: &impl Fn(&str, &[(&str, String)]) -> (u16, Value, String)) -> Result<Value> {
    let base = s(&cfg["base_url"]);
    let mut cs = CollectorState::load(out.join("gitlab_api.json"));
    let mut summary = json!({
        "synced_at": util::iso_now(), "base_url": base, "api_status": "token_not_configured",
        "todos": [], "assigned_mrs": [], "created_mrs": [], "recent_open_mrs": [], "recent_open_mrs_truncated": false,
        "assigned_issues": [], "recent_projects": [], "recent_events": [], "errors": [], "stale": false, "stale_parts": [],
    });
    let mut hard_user_fail = false;
    if let Some(tok) = token.filter(|_| !base.is_empty()) {
        let base = base.trim_end_matches('/');
        let headers = [("PRIVATE-TOKEN", tok.into())];
        let get = |path: &str| fetch(&format!("{base}/api/v4/{path}"), &headers);
        let (st, user, err) = get("user");
        if st == 200 && user.is_object() {
            summary["username"] = user["username"].clone();
            let (vs, ver, _) = get("version");
            if vs == 200 && ver.is_object() { summary["gitlab_version"] = ver["version"].clone(); }
            else if util::present(&cs.previous["gitlab_version"]) { summary["gitlab_version"] = cs.previous["gitlab_version"].clone(); }
            let mut fetch_part = |key: &str, path: &str, map: &mut dyn FnMut(&Value) -> Option<Value>| -> Vec<Value> {
                let (st, data, err) = get(path);
                if st == 200 && data.is_array() {
                    arr(&data).iter().filter(|v| v.is_object()).filter_map(map).collect()
                } else {
                    cs.fail(key, &CollectorState::err_msg(st, &err), true);
                    arr(&cs.previous[key])
                }
            };
            let mut project_names = HashMap::new();
            let projects = fetch_part("recent_projects", "projects?membership=true&order_by=last_activity_at&per_page=20", &mut |p| {
                (!p["id"].is_null()).then(|| {
                    project_names.insert(s(&p["id"]), s(&first_present(&[&p["path_with_namespace"], &p["name"]])));
                    json!({"id": p["id"], "path": p["path_with_namespace"], "last_activity_at": p["last_activity_at"], "url": p["web_url"]})
                })
            });
            if project_names.is_empty() {
                for p in projects.iter().filter(|v| v.is_object() && !v["id"].is_null()) {
                    let name = s(&first_present(&[&p["path"], &p["path_with_namespace"], &p["name"]]));
                    if !name.is_empty() { project_names.insert(s(&p["id"]), name); }
                }
            }
            summary["recent_projects"] = json!(projects);
            summary["todos"] = json!(fetch_part("todos", "todos?state=pending&per_page=30", &mut |t| {
                Some(json!({"id": t["id"], "action": t["action_name"], "project": t["project"]["path_with_namespace"], "title": t["target"]["title"], "url": t["target_url"]}))
            }));
            for (key, scope) in [("assigned_mrs", "assigned_to_me"), ("created_mrs", "created_by_me")] {
                summary[key] = json!(fetch_part(key, &format!("merge_requests?scope={scope}&state=opened&per_page=30"), &mut |m| {
                    Some(json!({"iid": m["iid"], "title": m["title"], "ref": m["references"]["full"], "updated_at": m["updated_at"], "url": m["web_url"]}))
                }));
            }
            summary["assigned_issues"] = json!(fetch_part("assigned_issues", "issues?scope=assigned_to_me&state=opened&per_page=30", &mut |i| {
                Some(json!({"iid": i["iid"], "title": i["title"], "updated_at": i["updated_at"], "url": i["web_url"]}))
            }));
            summary["recent_events"] = json!(fetch_part("recent_events", "events?per_page=20", &mut |e| {
                let project = if e["project_id"].is_null() { String::new() }
                    else { project_names.get(&s(&e["project_id"])).cloned().unwrap_or_else(|| format!("project#{}", e["project_id"])) };
                Some(json!({"created_at": e["created_at"], "action": e["action_name"], "project": project, "ref": s(&e["push_data"]["ref"]), "title": s(&first_present(&[&e["push_data"]["commit_title"], &e["target_title"]]))}))
            }));
            let cutoff = (Local::now() - Duration::days(30)).format("%Y-%m-%d").to_string();
            let (rst, rdata, rerr) = get("merge_requests?scope=all&state=opened&order_by=updated_at&per_page=15");
            let (recent_mrs, recent_mrs_truncated) = if rst == 200 && rdata.is_array() {
                let raw = arr(&rdata);
                let raw_objs: Vec<&Value> = raw.iter().filter(|v| v.is_object()).collect();
                let kept: Vec<Value> = raw_objs.iter()
                    .filter(|m| s(&m["updated_at"]).chars().take(10).collect::<String>() >= cutoff)
                    .map(|m| json!({
                        "iid": m["iid"], "title": m["title"], "author": m["author"]["username"],
                        "ref": m["references"]["full"], "updated_at": m["updated_at"], "url": m["web_url"],
                    })).collect();
                let truncated = raw_objs.len() >= 15 || kept.len() < raw_objs.len();
                (kept, truncated)
            } else {
                cs.fail("recent_open_mrs", &CollectorState::err_msg(rst, &rerr), true);
                (arr(&cs.previous["recent_open_mrs"]), cs.previous["recent_open_mrs_truncated"] == true)
            };
            summary["recent_open_mrs"] = json!(recent_mrs);
            summary["recent_open_mrs_truncated"] = json!(recent_mrs_truncated);
        } else {
            hard_user_fail = true;
            let user_err = if err.is_empty() { st.to_string() } else { err };
            for k in ["username", "gitlab_version", "recent_open_mrs_truncated"] { if util::present(&cs.previous[k]) { summary[k] = cs.previous[k].clone(); } }
            for part in GITLAB_PARTS { summary[part] = json!(arr(&cs.previous[part])); }
            merge_obj(&mut summary, json!({"api_status": format!("error: {user_err}"), "last_ok_at": cs.prev_last_ok, "stale": true, "stale_since": cs.prev_stale_since, "stale_parts": ["user"], "errors": [format!("user: {user_err}")]}));
            // Structured cause for health alerts: no HTTP response = network, rejected token = auth.
            match st { 0 => summary["error_kind"] = json!("network"), 401 | 403 => summary["error_kind"] = json!("auth"), _ => {} }
        }
    }
    let c = |k: &str| summary[k].as_array().map_or(0, Vec::len);
    let mut res = json!({
        "gitlab_version": summary.get("gitlab_version").cloned().unwrap_or(json!("")),
        "active_local_repos": local, "todos_count": c("todos"),
        "mrs_count": c("assigned_mrs") + c("created_mrs"), "recent_open_mrs_count": c("recent_open_mrs"),
        "issues_count": c("assigned_issues"), "recent_events_count": c("recent_events"),
    });
    if token.is_some() && !base.is_empty() && !hard_user_fail {
        return cs.finalize(summary, res, true);
    }
    util::write_json(&cs.path, &summary)?;
    let api_status = s(&summary["api_status"]);
    let status = if matches!(api_status.as_str(), "ok" | "token_not_configured") { "ok" } else { "partial" };
    merge_obj(&mut res, json!({"status": status, "api_status": api_status, "errors": summary["errors"], "last_ok_at": summary["last_ok_at"]}));
    if let Some(kind) = summary.get("error_kind") { res["error_kind"] = kind.clone(); }
    if summary["stale"] == true {
        merge_obj(&mut res, json!({"stale": true, "stale_since": summary["stale_since"], "stale_parts": summary["stale_parts"]}));
    }
    Ok(res)
}

pub fn cnb_urls(cfg: &Value) -> Result<(String, String)> {
    let raw = util::first_str(cfg, &["host"]).unwrap_or("https://cnb.cool");
    let url = reqwest::Url::parse(&if raw.contains("://") { raw.into() } else { format!("https://{raw}") }).map_err(|e| e.to_string())?;
    let api = util::first_str(cfg, &["api_base"]).map(|a| a.trim_end_matches('/').into())
        .unwrap_or_else(|| format!("{}://api.{}", url.scheme(), url.host_str().unwrap_or("cnb.cool")));
    Ok((url.origin().ascii_serialization(), api))
}

pub fn cnb_repo(raw: &str) -> String {
    let v = if raw.contains("://") { reqwest::Url::parse(raw.trim()).map(|u| u.path().to_string()).unwrap_or_default() } else { raw.trim().into() };
    v.trim_matches('/').trim_end_matches(".git").into()
}

fn cnb_password(root: &Path, cfg: &Value, repo: &str, host: &str) -> Option<String> {
    let url = reqwest::Url::parse(host).ok()?;
    let mut args = runtime::strings(&["git"]);
    if let Some(wd) = util::first_str(cfg, &["credential_workdir"]) { args.extend(runtime::strings(&["-C", wd])); }
    args.extend(runtime::strings(&["credential", "fill"]));
    let input = format!("protocol={}\nhost={}\npath={repo}\n\n", url.scheme(), &url[url::Position::BeforeHost..url::Position::AfterPort]);
    let out = runtime::run(root, &args, 8.0, None, Some(&input));
    (out.code == 0).then(|| out.stdout.lines().find_map(|l| l.strip_prefix("password=").map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))).flatten()
}

/// The stored credential, else (only with `machine_identity`, i.e. for a primary connection) this machine's Git
/// credential helper, asked for the first configured repo.
pub fn cnb_token(root: &Path, cfg: &Value, web: &str, machine_identity: bool) -> Option<String> {
    let repos = repos_from_cfg(cfg);
    let first = repos.first()?;
    token(root, cfg).or_else(|| machine_identity.then(|| cnb_password(root, cfg, first, web)).flatten())
}
pub fn cnb_headers(token: &str) -> [(&'static str, String); 2] {
    [("Accept", "application/vnd.cnb.api+json".into()), ("Authorization", format!("Bearer {token}"))]
}

pub fn cnb(root: &Path, cfg: &Value, out: &Path, machine_identity: bool) -> Result<Value> {
    if cfg["enabled"] != true { return Ok(json!({"status": "disabled"})); }
    let (local, repos, (web, api)) = (local(root, cfg, out)?, repos_from_cfg(cfg), cnb_urls(cfg)?);
    let tok = cnb_token(root, cfg, &web, machine_identity);
    let client = Http::new(root, cfg)?;
    cnb_api(out, local, &repos, &web, &api, tok.as_deref(), &|url, h| client.get(url, h, 3))
}

fn cnb_api(out: &Path, local: usize, repos: &[String], web: &str, api: &str, token: Option<&str>, fetch: &(impl Fn(&str, &[(&str, String)]) -> (u16, Value, String) + Sync)) -> Result<Value> {
    let mut cs = CollectorState::load(out.join("cnb_api.json"));
    if repos.is_empty() {
        util::write_json(&cs.path, &json!({"synced_at": util::iso_now(), "api_status": "no_repos", "pulls_count": 0, "issues_count": 0, "pulls": [], "issues": [], "errors": []}))?;
        return Ok(json!({"status": "ok", "api_status": "no_repos", "active_local_repos": local, "open_pulls": 0, "open_issues": 0, "errors": []}));
    }
    let Some(tok) = token else { return save_missing_repo_api(&cs, local, cs.previous["last_ok_at"].clone()); };
    let headers = cnb_headers(tok);
    let prev = &cs.previous;
    let worker = |repo: &str| {
        let (mut pulls, mut issues, mut errs, mut stales) = (vec![], vec![], vec![], vec![]);
        for kind in ["pulls", "issues"] {
            let (st, items, err) = fetch(&format!("{api}/{repo}/-/{kind}?state=open&page_size=20"), &headers);
            let target = if kind == "pulls" { &mut pulls } else { &mut issues };
            if st == 200 && items.is_array() {
                for item in arr(&items).iter().filter(|v| v.is_object()) {
                    let mut row = json!({
                        "repo": repo, "number": item["number"], "title": item["title"], "state": item["state"],
                        "author": s(&first_present(&[&item["author"]["nickname"], &item["author"]["username"]])),
                        "updated_at": s(&first_present(&[&item["updated_at"], &item["last_acted_at"]])),
                        "url": format!("{web}/{repo}/-/{kind}/{}", item["number"]),
                    });
                    if kind == "issues" {
                        row["priority"] = json!(s(&item["priority"]));
                        row["labels"] = json!(arr(&item["labels"]).iter().filter(|v| v.is_object()).map(|l| l.get("name").cloned().unwrap_or(json!(""))).collect::<Vec<_>>());
                    }
                    target.push(row);
                }
            } else if st != 404 {
                errs.push(format!("{repo} {kind}: {}", if err.is_empty() { st.to_string() } else { err }));
                stales.push(format!("{repo} {kind}"));
                target.extend(arr(&prev[kind]).into_iter().filter(|r| r["repo"] == repo));
            }
        }
        (pulls, issues, errs, stales)
    };
    let (mut pulls, mut issues) = (vec![], vec![]);
    for chunk in repos.chunks(6) {
        let results = std::thread::scope(|scope| {
            let hs: Vec<_> = chunk.iter().map(|r| { let w = &worker; scope.spawn(move || w(r)) }).collect();
            hs.into_iter().map(|h| h.join().map_err(|_| "CNB collector worker failed".into())).collect::<Result<Vec<_>>>()
        })?;
        for (p, i, e, s_parts) in results { pulls.extend(p); issues.extend(i); cs.errors.extend(e); cs.stale_parts.extend(s_parts); }
    }
    for list in [&mut pulls, &mut issues] { list.sort_by_key(|v| std::cmp::Reverse(s(&v["updated_at"]))); }
    let (pc, ic) = (pulls.len(), issues.len());
    cs.finalize(json!({"pulls_count": pc, "issues_count": ic, "pulls": pulls, "issues": issues}), json!({"active_local_repos": local, "open_pulls": pc, "open_issues": ic}), true)
}

/// The stored credential, else (only with `machine_identity`, i.e. for a primary connection) the local `gh` login.
pub fn github_token(root: &Path, cfg: &Value, machine_identity: bool) -> Option<String> {
    token(root, cfg).or_else(|| {
        if !machine_identity { return None; }
        let out = runtime::run(root, &runtime::strings(&["gh", "auth", "token"]), 5.0, None, None);
        (out.code == 0 && !out.stdout.trim().is_empty()).then(|| out.stdout.trim().into())
    })
}
pub fn github_headers(token: &str) -> [(&'static str, String); 3] {
    [("Accept", "application/vnd.github+json".into()), ("Authorization", format!("Bearer {token}")), ("User-Agent", "zeno-sync/1.0".into())]
}
pub fn github_api_base(cfg: &Value) -> String {
    util::first_str(cfg, &["api_base"]).map(|s| s.trim_end_matches('/').into()).unwrap_or_else(|| "https://api.github.com".into())
}

pub fn github(root: &Path, cfg: &Value, out: &Path, machine_identity: bool) -> Result<Value> {
    if cfg["enabled"] != true { return Ok(json!({"status": "disabled"})); }
    let (local, repos, api, tok, client) = (local(root, cfg, out)?, repos_from_cfg(cfg), github_api_base(cfg), github_token(root, cfg, machine_identity), Http::new(root, cfg)?);
    github_api(cfg, out, local, &repos, &api, tok.as_deref(), &|url, h| client.get(url, h, 2))
}

fn gh_item(repo: &str, i: &Value) -> Value {
    json!({"repo": repo, "number": i["number"], "title": i["title"], "state": i["state"], "updated_at": i["updated_at"], "html_url": i["html_url"], "author": s(&i["user"]["login"])})
}

fn github_api(cfg: &Value, out: &Path, local: usize, repos: &[String], api: &str, token: Option<&str>, fetch: &impl Fn(&str, &[(&str, String)]) -> (u16, Value, String)) -> Result<Value> {
    let mut cs = CollectorState::load(out.join("github_api.json"));
    let Some(tok) = token else { return save_missing_repo_api(&cs, local, cs.prev_last_ok.clone()); };
    let headers = github_headers(tok);
    let (mut pulls, mut issues, mut notifications) = (vec![], vec![], vec![]);
    if repos.is_empty() {
        let (st, items, err) = fetch(&format!("{api}/issues?filter=assigned&state=open&per_page=25"), &headers);
        if st == 200 && items.is_array() {
            for item in arr(&items) {
                let entry = gh_item(&s(&item["repository"]["full_name"]), &item);
                if item.get("pull_request").is_some_and(Value::is_object) { pulls.push(entry); } else { issues.push(entry); }
            }
        } else {
            cs.fail("issues", &CollectorState::err_msg(st, &err), true);
            pulls = arr(&cs.previous["pulls"]);
            issues = arr(&cs.previous["issues"]);
        }
    } else {
        for repo in repos {
            for kind in ["pulls", "issues"] {
                let (st, items, err) = fetch(&format!("{api}/repos/{repo}/{kind}?state=open&per_page=20"), &headers);
                let target = if kind == "pulls" { &mut pulls } else { &mut issues };
                if st == 200 && items.is_array() {
                    target.extend(arr(&items).iter().filter(|i| kind == "pulls" || !i.get("pull_request").is_some_and(Value::is_object)).map(|i| gh_item(repo, i)));
                } else {
                    cs.fail(&format!("{repo} {kind}"), &CollectorState::err_msg(st, &err), true);
                    target.extend(arr(&cs.previous[kind]).into_iter().filter(|r| r["repo"] == *repo));
                }
            }
        }
    }
    if cfg_bool(cfg, "collect_notifications", true) {
        let (st, items, err) = fetch(&format!("{api}/notifications?per_page=20"), &headers);
        if st == 200 && items.is_array() {
            notifications.extend(arr(&items).iter().map(|n| json!({
                "id": n["id"], "repo": s(&n["repository"]["full_name"]), "reason": s(&n["reason"]),
                "type": s(&n["subject"]["type"]), "title": s(&n["subject"]["title"]), "updated_at": s(&n["updated_at"]), "url": s(&n["subject"]["url"]),
            })));
        } else if st != 403 {
            cs.fail("notifications", &CollectorState::err_msg(st, &err), true);
            notifications = arr(&cs.previous["notifications"]);
        }
    }
    for list in [&mut pulls, &mut issues] { list.sort_by_key(|v| std::cmp::Reverse(s(&v["updated_at"]))); }
    let (pc, ic, nc) = (pulls.len(), issues.len(), notifications.len());
    cs.finalize(
        json!({"pulls_count": pc, "issues_count": ic, "notifications_count": nc, "pulls": pulls, "issues": issues, "notifications": notifications}),
        json!({"active_local_repos": local, "open_pulls": pc, "open_issues": ic, "notifications": nc}),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cnb_failures_keep_last_good_data_and_404_removes_closed_parts() {
        let tmp = tempfile::tempdir().unwrap();
        util::write_json(&tmp.path().join("cnb_api.json"), &json!({"last_ok_at": "yesterday", "pulls": [{"repo": "a/b", "number": 1}], "issues": [{"repo": "a/b", "number": 2}]})).unwrap();
        let repos = vec!["a/b".into()];
        let res = cnb_api(tmp.path(), 0, &repos, "https://fixture.invalid", "https://api.fixture.invalid", Some("synthetic"), &|url, _| {
            if url.contains("pulls") { (503, Value::Null, "HTTP 503".into()) } else { (404, Value::Null, "HTTP 404".into()) }
        }).unwrap();
        assert_eq!((&res["stale"], &res["open_pulls"], &res["open_issues"], &res["stale_since"]), (&json!(true), &json!(1), &json!(0), &json!("yesterday")));
        assert_eq!(cnb_api(tmp.path(), 0, &repos, "x", "x", None, &|_, _| panic!("must not fetch without a token")).unwrap()["open_pulls"], 1);
    }

    #[test]
    fn gitlab_partial_failure_marks_stale_and_preserves_previous_items() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path();
        util::write_json(&out.join("gitlab_api.json"), &json!({
            "last_ok_at": "2026-12-07T10:00:00+09:00", "username": "alice", "gitlab_version": "16.0.0",
            "todos": [{"id": 1, "action": "assigned", "project": "g/p", "title": "Review", "url": "u"}],
            "assigned_mrs": [{"iid": 42, "title": "Fix bug", "ref": "g/p!42", "updated_at": "t1", "url": "u"}],
            "created_mrs": [], "recent_open_mrs": [],
            "assigned_issues": [{"iid": 9, "title": "Bug", "updated_at": "t1", "url": "u"}],
            "recent_projects": [{"id": 7, "path": "g/p", "last_activity_at": "t1", "url": "u"}], "recent_events": []
        })).unwrap();
        let cfg = json!({"base_url": "https://gitlab.example.test"});
        let partial = gitlab_api(&cfg, out, 1, Some("tok"), &|url, _| {
            if url.ends_with("/user") { (200, json!({"username": "alice"}), String::new()) }
            else if url.ends_with("/version") { (200, json!({"version": "16.0.0"}), String::new()) }
            else if url.contains("scope=created_by_me") || url.contains("projects?") || url.contains("events?") { (200, json!([]), String::new()) }
            else { (500, Value::Null, "HTTP 500".into()) }
        }).unwrap();
        assert_eq!((&partial["status"], &partial["api_status"], &partial["stale"], &partial["mrs_count"], &partial["issues_count"], &partial["todos_count"], &partial["last_ok_at"]),
            (&json!("partial"), &json!("partial"), &json!(true), &json!(1), &json!(1), &json!(1), &json!("2026-12-07T10:00:00+09:00")));
        let saved = util::read_json(&out.join("gitlab_api.json"));
        assert!(saved["stale"] == true && saved["assigned_mrs"].as_array().unwrap().len() == 1 && saved["stale_parts"].as_array().unwrap().iter().any(|p| p == "assigned_mrs"));
        let down = gitlab_api(&cfg, out, 1, Some("tok"), &|_, _| (503, Value::Null, "HTTP 503".into())).unwrap();
        assert_eq!((&down["status"], &down["stale"], &down["mrs_count"], &down["issues_count"], &down["stale_parts"]), (&json!("partial"), &json!(true), &json!(1), &json!(1), &json!(["user"])));
        let saved_down = util::read_json(&out.join("gitlab_api.json"));
        assert_eq!((saved_down["assigned_mrs"].as_array().unwrap().len(), &saved_down["username"]), (1, &json!("alice")));
        assert!(down.get("error_kind").is_none(), "HTTP 503 has no structured cause");
    }

    #[test]
    fn gitlab_user_failure_reports_error_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = json!({"base_url": "https://gitlab.example.test"});
        let kind = |st: u16, err: &str| gitlab_api(&cfg, tmp.path(), 0, Some("tok"), &|_, _| (st, Value::Null, err.into())).unwrap()["error_kind"].clone();
        assert_eq!(kind(0, "error sending request for url (after 2 attempts)"), json!("network"));
        assert_eq!(kind(401, "HTTP 401"), json!("auth"));
        assert_eq!(kind(403, "HTTP 403"), json!("auth"));
        assert_eq!(kind(500, "HTTP 500"), Value::Null);
        assert_eq!(util::read_json(&tmp.path().join("gitlab_api.json"))["error_kind"], Value::Null, "saved snapshot is rebuilt each run");
    }

    #[test]
    fn gitlab_recent_open_mrs_records_ref_and_truncation() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = json!({"base_url": "https://gitlab.example.test"});
        let recent_ts = format!("{}T10:00:00Z", Local::now().format("%Y-%m-%d"));
        let old_ts = "2020-01-01T10:00:00Z";
        let mk = |iid: u64, ts: &str| json!({
            "iid": iid, "title": format!("MR {iid}"), "author": {"username": "dev"},
            "references": {"full": format!("group/cli!{iid}")}, "updated_at": ts,
            "web_url": format!("https://gitlab.example.test/group/cli/-/merge_requests/{iid}"),
        });
        let run = |items: Value| {
            gitlab_api(&cfg, tmp.path(), 0, Some("tok"), &|url, _| {
                if url.ends_with("/user") { (200, json!({"username": "me"}), String::new()) }
                else if url.ends_with("/version") { (200, json!({"version": "16.0.0"}), String::new()) }
                else if url.contains("scope=all&state=opened") { (200, items.clone(), String::new()) }
                else { (200, json!([]), String::new()) }
            }).unwrap();
            util::read_json(&tmp.path().join("gitlab_api.json"))
        };
        let small = run(json!([mk(3, &recent_ts)]));
        assert_eq!((&small["recent_open_mrs"][0]["ref"], &small["recent_open_mrs_truncated"]), (&json!("group/cli!3"), &json!(false)));
        let filtered = run(json!([mk(3, &recent_ts), mk(4, old_ts)]));
        assert_eq!((filtered["recent_open_mrs"].as_array().unwrap().len(), &filtered["recent_open_mrs_truncated"]), (1, &json!(true)));
        let full_page = run(json!((1..=15).map(|i| mk(i, &recent_ts)).collect::<Vec<_>>()));
        assert_eq!((full_page["recent_open_mrs"].as_array().unwrap().len(), &full_page["recent_open_mrs_truncated"]), (15, &json!(true)));
    }

    #[test]
    fn github_partial_failure_marks_stale_and_preserves_previous_items() {
        let tmp = tempfile::tempdir().unwrap();
        util::write_json(&tmp.path().join("github_api.json"), &json!({
            "last_ok_at": "2026-12-07T10:00:00+09:00",
            "pulls": [{"repo": "org/app", "number": 11, "title": "PR 11", "state": "open", "updated_at": "t1", "html_url": "u", "author": "a"}],
            "issues": [{"repo": "org/app", "number": 22, "title": "Issue 22", "state": "open", "updated_at": "t1", "html_url": "u", "author": "b"}], "notifications": []
        })).unwrap();
        let res = github_api(&json!({"collect_notifications": false}), tmp.path(), 0, &["org/app".into()], "https://api.github.invalid", Some("tok"), &|url, _| {
            if url.contains("/pulls") { (502, Value::Null, "HTTP 502".into()) } else { (200, json!([]), String::new()) }
        }).unwrap();
        assert_eq!((&res["status"], &res["stale"], &res["open_pulls"], &res["open_issues"], &res["last_ok_at"], &res["stale_parts"]),
            (&json!("partial"), &json!(true), &json!(1), &json!(0), &json!("2026-12-07T10:00:00+09:00"), &json!(["org/app pulls"])));
        let saved = util::read_json(&tmp.path().join("github_api.json"));
        assert_eq!((&saved["stale"], saved["pulls"].as_array().unwrap().len(), saved["issues"].as_array().unwrap().len()), (&json!(true), 1, 0));
    }
}
