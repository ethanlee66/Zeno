//! The record files of a workspace: paths, locks, reading and writing, and the lists built from them.
use super::{ActionProposal, KIND_TASK_SESSION, SESSION_LIVE_WINDOW_DAYS, SessionProposalPayload, cache};
use crate::{http::Http, runners, task_session, todos::Todos, util::{self, Lock, Result, iso_now, s}};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap}, fs, path::{Path, PathBuf}, sync::{LazyLock, Mutex}, time::{Duration, Instant},
};

const MAX_PROPOSALS_PER_DOMAIN: usize = 80;
const SESSION_LIVE_TTL: Duration = Duration::from_secs(20);

type LiveCache = HashMap<(PathBuf, String, String), (Instant, bool)>;
type ProposalDirStamp = Vec<(String, u64, Option<std::time::SystemTime>, u64)>;
type SummaryCache = HashMap<PathBuf, (ProposalDirStamp, BTreeMap<String, Value>)>;

pub(super) static SESSION_LIVE_CACHE: LazyLock<Mutex<LiveCache>> = LazyLock::new(Default::default);
static TODO_SUMMARY_CACHE: LazyLock<Mutex<SummaryCache>> = LazyLock::new(Default::default);

pub(super) fn non_empty_str(raw: Option<&str>) -> Option<&str> { raw.map(str::trim).filter(|v| !v.is_empty()) }
pub(super) fn non_empty_value(v: &Value) -> Option<String> { non_empty_str(Some(&s(v))).map(str::to_string) }
pub(super) fn runner_opt(runner_id: &str) -> Option<&str> { non_empty_str(Some(runner_id)) }
pub(super) fn domain_dir(root: &Path, domain: &str) -> PathBuf { root.join("state/proposals").join(domain) }
pub(super) fn proposal_path(root: &Path, domain: &str, id: &str) -> PathBuf { domain_dir(root, domain).join(format!("{id}.json")) }
pub(crate) fn proposal_lock(root: &Path, domain: &str, id: &str) -> Result<Lock> { Lock::acquire(root, &format!("proposal-{domain}-{id}.lock")) }
pub(crate) fn read_domain_proposals(root: &Path, domain: &str) -> Vec<ActionProposal> { cache::load_domain_proposals_cached(&domain_dir(root, domain)) }
/// The order of sessions by their last change. A session often ends in the same second as the one that takes over begins:
/// then the newer one is the later.
pub(crate) fn by_time(a: &ActionProposal, b: &ActionProposal) -> std::cmp::Ordering { (&a.updated_at, &a.created_at).cmp(&(&b.updated_at, &b.created_at)) }
/// `a` (else `b`, when `a` does not parse) is at or after `cutoff`: the periodic harvest's live window.
pub(crate) fn is_recent(a: &str, b: &str, cutoff: chrono::DateTime<chrono::Utc>) -> bool {
    [a, b].into_iter().find_map(|r| chrono::DateTime::parse_from_rfc3339(r).ok()).is_some_and(|at| at >= cutoff)
}
pub(super) fn not_found() -> Http { (404, json!({"ok": false, "code": "not_found", "error": "审批提案不存在"})) }
pub(super) fn conflict(code: &str, error: &str, doc: &ActionProposal) -> Http { (409, json!({"ok": false, "code": code, "error": error, "proposal": doc})) }
pub(super) fn resolve_single_domain(root: &Path, raw: &str, empty_err: &str) -> Result<std::result::Result<String, Http>> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "all" { return Ok(Err(crate::http::error(400, empty_err))); }
    Ok(Todos::new(root).lookup(raw)?.ok_or_else(|| crate::http::error(400, format!("unknown domain: {raw}"))))
}
pub(super) fn resolve_proposal_target(root: &Path, domain: &str, id: &str) -> Result<std::result::Result<(String, String), Http>> {
    let id = id.trim();
    if !valid_proposal_id(id) { return Ok(Err(crate::http::error(400, "proposal id 格式无效"))); }
    Ok(resolve_single_domain(root, domain, "domain 必须为单一明确域")?.map(|dom| (dom, id.to_string())))
}

pub fn valid_proposal_id(id: &str) -> bool { let t = id.trim(); t.len() >= 4 && t.len() <= 64 && util::valid_store_id(t) }
pub fn compute_content_hash(domain: &str, payload: &SessionProposalPayload) -> String {
    let mut material = json!({
        "domain": domain, "repo_path": payload.repo_path, "title": payload.title, "prompt": payload.prompt,
        "use_worktree": payload.use_worktree, "base_ref": payload.base_ref, "branch": payload.branch,
        "provider": payload.provider, "model": payload.model, "model_options": payload.model_options,
    });
    // Hashed only when set, so cards drafted before these fields keep their hash.
    if payload.design_first { material["design_first"] = json!(true); }
    if payload.task_session_version > 0 {
        material["task_session"] = json!([payload.task_session_version, payload.kind()]);
        if !payload.acceptance.is_empty() { material["acceptance"] = json!(payload.acceptance); }
        if !payload.inputs.is_empty() {
            material["inputs"] = json!(payload.inputs.iter().map(|i| match i.kind.as_str() {
                task_session::INPUT_SOURCE => json!([&i.kind, &i.source_id, &i.attachment_id, &i.path]),
                _ => json!([&i.kind, &i.session, &i.id, &i.path]),
            }).collect::<Vec<_>>());
        }
    }
    let material = material.to_string();
    util::sha256(material, 24)
}
fn filter_opts<'a>(it: impl Iterator<Item = (&'a str, String)>) -> BTreeMap<String, String> {
    it.filter_map(|(k, v)| {
        let (kt, vt) = (k.trim(), v.trim());
        (runners::valid_option_token(kt) && runners::valid_option_token(vt)).then(|| (kt.into(), vt.into()))
    }).collect()
}
pub(super) fn sanitize_model_options(raw: &BTreeMap<String, String>) -> BTreeMap<String, String> { filter_opts(raw.iter().map(|(k, v)| (k.as_str(), v.clone()))) }
pub(crate) fn parse_model_options_value(v: &Value) -> BTreeMap<String, String> { filter_opts(v.as_object().into_iter().flatten().map(|(k, val)| (k.as_str(), s(val)))) }

pub fn read_proposal(root: &Path, domain: &str, id: &str) -> Result<Option<ActionProposal>> {
    if !valid_proposal_id(id) { return Ok(None); }
    Ok(util::read_typed::<ActionProposal>(&proposal_path(root, domain, id))?.map(|mut p| { p.payload.normalize(); p }))
}
pub(crate) fn save_proposal(root: &Path, doc: &ActionProposal) -> Result<()> {
    util::write_typed(&proposal_path(root, &doc.domain, &doc.id), doc)?;
    prune_domain_proposals(root, &doc.domain);
    Ok(())
}
/// Locked read-modify-write of one proposal (`f` returns whether to save).
pub(crate) fn update_proposal(root: &Path, domain: &str, id: &str, f: impl FnOnce(&mut ActionProposal) -> bool) -> Option<ActionProposal> {
    with_locked_proposal(root, domain, id, false, f)
}
pub(super) fn with_locked_proposal(root: &Path, domain: &str, id: &str, non_blocking: bool, f: impl FnOnce(&mut ActionProposal) -> bool) -> Option<ActionProposal> {
    let name = format!("proposal-{domain}-{id}.lock");
    let _lock = if non_blocking { Lock::try_acquire(root, &name)? } else { Lock::acquire(root, &name).ok()? };
    let mut fresh = read_proposal(root, domain, id).ok()??;
    if f(&mut fresh) { let _ = save_proposal(root, &fresh); }
    Some(fresh)
}
fn prune_domain_proposals(root: &Path, domain: &str) {
    let paths: Vec<PathBuf> = fs::read_dir(domain_dir(root, domain)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json") && p.is_file()).collect();
    if paths.len() <= MAX_PROPOSALS_PER_DOMAIN { return; }
    // Sessions listed under a chat topic stay readable for as long as the topic lists them, and take no place here.
    let Ok(listed) = crate::dispatch::listed_targets(root, domain) else { return };
    let mut entries: Vec<(bool, String, PathBuf)> = paths.into_iter().map(|p| (util::read_json(&p), p))
        .filter(|(d, _)| !listed.contains(&s(&d["id"])) && !listed.contains(&s(&d["todo_id"])))
        .map(|(d, p)| (d["status"] == "pending_approval" || d["status"] == "executing", s(&d["updated_at"]), p)).collect();
    if entries.len() <= MAX_PROPOSALS_PER_DOMAIN { return; }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, _, path) in entries.iter().take(entries.len() - MAX_PROPOSALS_PER_DOMAIN) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("design.md"));
    }
}

pub fn list(root: &Path, domain: Option<&str>, todo_id: Option<&str>, session_id: Option<&str>) -> Result<Value> {
    let reg = Todos::new(root).registry()?;
    let target_domains: Vec<String> = match domain.map(str::trim).filter(|s| !s.is_empty() && *s != "all") {
        Some(raw) => vec![reg.resolve(raw).ok_or_else(|| format!("unknown domain: {raw}"))?],
        None => reg.domains.iter().map(|d| d.id.clone()).collect(),
    };
    let (todo_filter, sess_filter) = (non_empty_str(todo_id), non_empty_str(session_id));

    let mut items = vec![];
    for dom in target_domains {
        for mut doc in read_domain_proposals(root, &dom) {
            if doc.status == "executing" && let Some(fresh) = with_locked_proposal(root, &dom, &doc.id.clone(), true, |f| {
                if f.status != "executing" { return false; }
                f.status = "failed".into();
                f.updated_at = iso_now();
                f.last_error = Some("创建任务会话时服务被中断（可能是重启）。请确认执行器是否已生成会话，再决定重试或取消。".into());
                true
            }) {
                doc = fresh;
            }
            if doc.replaced_by.is_some() { continue; }
            if todo_filter.is_some_and(|t| doc.todo_id.as_deref() != Some(t)) || sess_filter.is_some_and(|sid| doc.session_id.as_deref() != Some(sid)) {
                continue;
            }
            items.push(doc);
        }
    }
    items.sort_by(|a, b| by_time(b, a));
    Ok(json!({ "ok": true, "proposals": items }))
}

fn session_live(root: &Path, runner_id: &str, session_id: &str) -> bool {
    let key = (root.to_path_buf(), runner_id.to_string(), session_id.to_string());
    if let Some(active) = SESSION_LIVE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key)
        .filter(|(at, _)| at.elapsed() < SESSION_LIVE_TTL).map(|(_, a)| *a)
    {
        return active;
    }
    let active = runners::poll_status(root, runner_opt(runner_id), session_id, 1, 5.0)
        .map(|snap| runners::is_active(&snap))
        .unwrap_or(false);
    SESSION_LIVE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (Instant::now(), active));
    active
}

/// Adds `session_active: bool` to each recently executed proposal in a `list()` payload, probing sessions in parallel.
pub fn annotate_session_live(root: &Path, listing: &mut Value) {
    let Some(items) = listing["proposals"].as_array_mut() else { return };
    let cutoff = chrono::Utc::now() - chrono::Duration::days(SESSION_LIVE_WINDOW_DAYS);
    let (mut harvested_indices, mut targets) = (vec![], vec![]);
    for (i, p) in items.iter().enumerate() {
        let receipt = &p["receipt"];
        let sid = s(&receipt["session_id"]).trim().to_string();
        let rid = s(&receipt["runner_id"]).trim().to_string();
        if p["status"] != "executed" || !runners::valid_session_id(&sid) || !is_recent(&s(&receipt["executed_at"]), &s(&p["updated_at"]), cutoff) {
            continue;
        }
        if receipt["harvested_at"].as_str().is_some_and(|v| !v.trim().is_empty()) { harvested_indices.push(i); }
        else { targets.push((i, rid, sid)); }
    }
    let results: Vec<(usize, bool)> = std::thread::scope(|scope| {
        let handles: Vec<_> = targets.iter().map(|(i, rid, sid)| scope.spawn(move || (*i, session_live(root, rid, sid)))).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for i in harvested_indices { items[i]["session_active"] = json!(false); }
    for (i, active) in results { items[i]["session_active"] = json!(active); }
}

/// What a phone does not show of a card stays here: the background text, and all of the result but its first line.
pub fn slim_for_phone(item: &mut Value) {
    let Some(receipt) = item["receipt"].as_object_mut() else { return };
    receipt.remove("reference_block");
    if let Some(summary) = receipt.get_mut("result_summary").filter(|v| v.is_string()) { *summary = json!(opening_line(&s(summary))); }
}
/// The first line that says something; a heading only when there is nothing else.
fn opening_line(text: &str) -> String {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("```"));
    let line = lines.clone().find(|l| !l.starts_with('#')).or_else(|| lines.next()).unwrap_or_default();
    util::clip(line.trim_start_matches('#').trim(), 200)
}

fn proposal_dir_stamp(dir: &Path) -> Option<ProposalDirStamp> {
    let rd = fs::read_dir(dir).ok()?;
    let mut entries: ProposalDirStamp = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            if !name.ends_with(".json") { return None; }
            let md = e.metadata().ok()?;
            #[cfg(unix)]
            let ino = {
                use std::os::unix::fs::MetadataExt;
                md.ino()
            };
            #[cfg(not(unix))]
            let ino = 0u64;
            Some((name, md.len(), md.modified().ok(), ino))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Some(entries)
}

/// Lightweight map of `todo_id -> { proposal_id, status, runner_id, session_id, provider, model, ... }` for MCP todo listing
/// and `/api/overview`, backed by an mtime + inode directory-signature cache so unchanged proposal files are not re-parsed.
pub fn todo_session_summaries(root: &Path, domain: &str) -> BTreeMap<String, Value> {
    let dir = domain_dir(root, domain);
    let stamp = match proposal_dir_stamp(&dir) {
        Some(st) if !st.is_empty() => st,
        _ => return BTreeMap::new(),
    };
    if let Ok(cache) = TODO_SUMMARY_CACHE.lock()
        && let Some((prev_stamp, cached)) = cache.get(&dir)
        && prev_stamp == &stamp
    {
        return cached.clone();
    }
    let mut list = read_domain_proposals(root, domain);
    list.sort_by(|a, b| by_time(b, a));
    let mut map = BTreeMap::new();
    for p in list {
        if p.kind != KIND_TASK_SESSION || p.replaced_by.is_some()
            || matches!(p.status.as_str(), "rejected" | "expired" | "pending_approval")
        {
            continue;
        }
        let Some(tid) = non_empty_str(p.todo_id.as_deref()) else { continue };
        map.entry(tid.to_string()).or_insert_with(|| {
            let r = p.receipt.as_ref();
            let effective_status = r.and_then(|r| r.session_status.clone()).or_else(|| {
                if p.status == "executing" || (p.status == "executed" && r.is_some_and(|r| r.harvested_at.is_none())) {
                    Some("running".into())
                } else {
                    None
                }
            });
            json!({
                "proposal_id": p.id, "status": p.status,
                "runner_id": r.and_then(|r| non_empty_str(Some(&r.runner_id)).map(str::to_string)),
                "session_id": r.map(|r| r.session_id.clone()),
                "provider": r.and_then(|r| r.provider.clone()).or(p.payload.provider.clone()),
                "model": r.and_then(|r| r.model.clone()).or(p.payload.model.clone()),
                "session_status": effective_status, "finished_at": r.and_then(|r| r.finished_at.clone()),
                "result_summary": r.and_then(|r| r.result_summary.clone()),
                "harvested": r.is_some_and(|r| r.harvested_at.is_some()),
                "external_refs": r.map(|r| r.external_refs.clone()).unwrap_or_default(),
            })
        });
    }
    if let Ok(mut cache) = TODO_SUMMARY_CACHE.lock() {
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(dir, (stamp, map.clone()));
    }
    map
}
