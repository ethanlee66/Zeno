//! Pre-dispatch triage (design §4.1, M4): owner-clicked, read-only locating on a pending task card before any code is
//! written. Runs in the background worker (≤ 60 s, read-only single shot of the configured brain in the target repo),
//! validates every candidate path against the repo, and on `ready` stores the paths in `payload.context_files` (hashed, shown on the card,
//! appended to the session prompt only on approval). `needs_clarification` offers an on-demand isolated clarify draft.
use super::{Engines, RealEngines, config, delivery, err, reviewer::{UNTRUSTED_BEGIN, UNTRUSTED_END, fence}};
use crate::{
    api::Http, events, outbox,
    proposals::{self, ActionProposal, KIND_TASK_SESSION, PreDispatch, PreDispatchFile},
    todos::Todos, util::{self, Result, clip, iso_now, s},
};
use serde_json::json;
use std::path::Path;

const MAX_FILES: usize = 5;
const MAX_AMBIGUITIES: usize = 2;
const STALE_MINUTES: i64 = 10;
const LISTING_LINES: usize = 300;

fn pending_session(p: &ActionProposal) -> bool { p.kind == KIND_TASK_SESSION && p.status == "pending_approval" }

/// `POST /api/proposals/:domain/:id/predispatch` — queue (non-git targets are skipped immediately).
pub fn api_queue(root: &Path, domain: &str, pid: &str) -> Result<Http> {
    let Some(p) = proposals::read_proposal(root, domain, pid)? else { return Ok(err(404, "not_found", "审批提案不存在")) };
    if !pending_session(&p) { return Ok(err(409, "not_allowed", "仅待审批的任务会话卡片可以先定位")); }
    if p.predispatch.as_ref().is_some_and(|d| matches!(d.status.as_str(), "queued" | "running")) {
        return Ok(err(409, "busy", "预定位正在进行中"));
    }
    let repo = Path::new(&p.payload.repo_path);
    let is_git = repo.join(".git").exists();
    let updated = proposals::update_proposal(root, domain, pid, |doc| {
        if !pending_session(doc) { return false; }
        doc.predispatch = Some(PreDispatch {
            status: if is_git { "queued" } else { "skipped" }.into(), repo_path: doc.payload.repo_path.clone(),
            summary: if is_git { String::new() } else { "目标不是 Git 代码仓库（临时工作区/普通目录），无需预定位".into() },
            queued_at: Some(iso_now()), ..Default::default()
        });
        true
    }).ok_or("审批提案不存在")?;
    if is_git { super::kick(root); }
    Ok((200, json!({"ok": true, "proposal": updated})))
}

pub(crate) fn queued(root: &Path) -> Vec<ActionProposal> {
    let mut out: Vec<ActionProposal> = super::all_domains(root).iter().flat_map(|d| proposals::read_domain_proposals(root, d))
        .filter(|p| pending_session(p) && p.predispatch.as_ref().is_some_and(|d| d.status == "queued")).collect();
    out.sort_by(|a, b| a.predispatch.as_ref().and_then(|d| d.queued_at.clone()).cmp(&b.predispatch.as_ref().and_then(|d| d.queued_at.clone())));
    out
}

/// Recovers `running` entries whose worker died (tick housekeeping).
pub(crate) fn recover_stale(root: &Path) -> usize {
    let mut n = 0;
    for d in super::all_domains(root) {
        for p in proposals::read_domain_proposals(root, &d) {
            let Some(pd) = p.predispatch.as_ref().filter(|x| x.status == "running") else { continue };
            if super::minutes_since(pd.queued_at.as_deref().unwrap_or("")) < STALE_MINUTES { continue; }
            proposals::update_proposal(root, &d, &p.id, |doc| {
                let Some(x) = doc.predispatch.as_mut().filter(|x| x.status == "running") else { return false };
                (x.status, x.error) = ("error".into(), Some("预定位进程中断，可重新点击「先定位」".into()));
                true
            });
            n += 1;
        }
    }
    n
}

fn build_prompt(root: &Path, p: &ActionProposal) -> String {
    let loc = crate::runtime::locale(root);
    let mut task = crate::prompts::tr(loc, "predispatch.title", &[("title", &p.payload.title)]);
    if let Some(t) = p.todo_id.as_deref().and_then(|tid| Todos::new(root).get(&p.domain, tid).ok().flatten()) {
        task.push_str(&crate::prompts::tr(loc, "predispatch.todo", &[("text", &util::clean(&t.text.replace("**", "")))]));
        for d in t.details.iter().take(6) { task.push_str(&format!("- {}\n", clip(d, 200))); }
    }
    task.push_str(&crate::prompts::tr(loc, "predispatch.brief", &[("prompt", &clip(&p.payload.prompt, 2000))]));
    let listing = crate::merge_watch::git_out(root, Path::new(&p.payload.repo_path), &["ls-files"], 10.0).stdout;
    let listing: String = listing.lines().take(LISTING_LINES).collect::<Vec<_>>().join("\n");
    crate::prompts::render("predispatch_agent", loc, &[
        ("max_files", &MAX_FILES.to_string()), ("max_ambiguities", &MAX_AMBIGUITIES.to_string()), ("listing_lines", &LISTING_LINES.to_string()),
        ("begin", UNTRUSTED_BEGIN), ("end", UNTRUSTED_END), ("task", &fence(&task)), ("listing", &fence(&listing)),
    ])
}

/// Strict validation: readiness enum; paths must be safe repo files (strict charset); caps; redaction.
pub fn parse_result(raw: &str, repo: &Path) -> Result<PreDispatch> {
    let v = util::extract_json_object(raw).ok_or("预定位结果未包含 JSON 对象")?;
    let mut readiness = s(&v["readiness"]).trim().to_ascii_lowercase();
    if !matches!(readiness.as_str(), "ready" | "needs_clarification") { return Err(format!("预定位结果 readiness 无效：{}", clip(&readiness, 40))); }
    let mut files = vec![];
    for f in v["candidate_files"].as_array().into_iter().flatten() {
        let path = s(&f["path"]).trim().trim_start_matches("./").to_string();
        if files.len() < MAX_FILES && proposals::valid_context_path(&path) && super::git_snap::safe_regular_file(repo, &path).is_some()
            && !files.iter().any(|x: &PreDispatchFile| x.path == path)
        {
            files.push(PreDispatchFile { path, reason: clip(&crate::brain::providers::redact_secrets(s(&f["reason"]).trim()), 120) });
        }
    }
    let ambiguities: Vec<String> = v["ambiguities"].as_array().into_iter().flatten().map(|a| clip(&crate::brain::providers::redact_secrets(s(a).trim()), 200))
        .filter(|a| !a.is_empty()).take(MAX_AMBIGUITIES).collect();
    if readiness == "needs_clarification" && ambiguities.is_empty() { readiness = "ready".into(); }
    Ok(PreDispatch {
        status: readiness, summary: clip(&crate::brain::providers::redact_secrets(s(&v["summary"]).trim()), 200),
        candidate_files: files, ambiguities, checked_at: Some(iso_now()), ..Default::default()
    })
}

/// Worker step: claim the oldest queued entry, run it outside any lock, store the result if still applicable.
pub fn process_next(root: &Path, eng: &dyn Engines) -> bool {
    let cfg = config::load(root);
    for cand in queued(root) {
        let Some(claimed) = proposals::update_proposal(root, &cand.domain, &cand.id, |doc| {
            let Some(x) = doc.predispatch.as_mut().filter(|x| x.status == "queued") else { return false };
            (x.status, x.queued_at) = ("running".into(), Some(iso_now()));
            true
        }).filter(|d| d.predispatch.as_ref().is_some_and(|x| x.status == "running")) else { continue };
        let repo_path = claimed.payload.repo_path.clone();
        let outcome = eng.review(root, Path::new(&repo_path), "T1", &cfg, &build_prompt(root, &claimed), cfg.predispatch_timeout_secs)
            .and_then(|raw| parse_result(&raw, Path::new(&repo_path)));
        proposals::update_proposal(root, &claimed.domain, &claimed.id, |doc| {
            if !pending_session(doc) || doc.payload.repo_path != repo_path || doc.predispatch.as_ref().is_none_or(|x| x.status != "running") { return false; }
            let mut res = match &outcome {
                Ok(r) => r.clone(),
                Err(e) => PreDispatch { status: "error".into(), error: Some(events::redact(e, 240)), checked_at: Some(iso_now()), ..Default::default() },
            };
            (res.repo_path, res.queued_at) = (repo_path.clone(), doc.predispatch.as_ref().and_then(|x| x.queued_at.clone()));
            doc.payload.context_files = if res.status == "ready" { res.candidate_files.iter().map(|f| f.path.clone()).collect() } else { vec![] };
            doc.content_hash = proposals::compute_content_hash(&doc.domain, &doc.payload);
            doc.updated_at = iso_now();
            doc.predispatch = Some(res);
            true
        });
        events::log(root, &format!("Pre-dispatch finished (domain={}, proposal_id={}, ok={})", claimed.domain, claimed.id, outcome.is_ok()));
        return true;
    }
    false
}

/// `POST …/predispatch/clarify` — on-demand isolated clarify draft (draft_compose + domain_guard in/out).
pub fn api_clarify(root: &Path, domain: &str, pid: &str) -> Result<Http> { clarify_with(root, domain, pid, &RealEngines) }
pub(crate) fn clarify_with(root: &Path, domain: &str, pid: &str, eng: &dyn Engines) -> Result<Http> {
    let Some(p) = proposals::read_proposal(root, domain, pid)? else { return Ok(err(404, "not_found", "审批提案不存在")) };
    let Some(pd) = p.predispatch.as_ref().filter(|x| x.status == "needs_clarification") else {
        return Ok(err(409, "not_allowed", "仅在预定位结论为「待澄清」时可生成反问草稿"));
    };
    let target = p.todo_id.as_deref().and_then(|tid| delivery::reply_target(root, domain, &p.source_ids).map(|t| (tid.to_string(), t)));
    let (draft_id, text, error) = match target {
        None => (None, None, Some("未关联可定位的本域来源消息，无法生成反问草稿".to_string())),
        Some((tid, (to, channel, sids))) => {
            let questions: String = pd.ambiguities.iter().enumerate().map(|(i, a)| format!("{}. {a}\n", i + 1)).collect();
            let intent = format!("在动手修改之前，先礼貌简洁地向对方确认以下问题；不要承诺完成时间，不要提及内部工具：\n{questions}");
            match eng.compose(root, outbox::NewDraft { domain: domain.into(), channel, to, text: String::new(), intent, todo_id: Some(tid), source_ids: sids }) {
                Ok(d) => (Some(d.id), Some(d.text), None),
                Err(e) => (None, None, Some(events::redact(&e, 240))),
            }
        }
    };
    let updated = proposals::update_proposal(root, domain, pid, |doc| {
        let Some(x) = doc.predispatch.as_mut().filter(|x| x.status == "needs_clarification") else { return false };
        (x.clarify_draft_id, x.clarify_draft_text, x.clarify_error) = (draft_id.clone(), text.clone(), error.clone());
        true
    });
    Ok((200, json!({"ok": error.is_none(), "proposal": updated, "error": error})))
}

pub fn has_queued(root: &Path) -> bool { !queued(root).is_empty() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_validates_paths_enums_and_caps() {
        let tmp = util::test_root();
        let repo = tmp.path();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/auth.rs"), "x").unwrap();
        std::fs::write(repo.join("README.md"), "x").unwrap();
        let raw = r#"{"readiness":"ready","summary":"在 auth.rs","candidate_files":[{"path":"./src/auth.rs","reason":"登录逻辑 token=sk-abcdefghijklmnopqrstuvwxyz0123"},{"path":"../etc/passwd","reason":"x"},{"path":"/etc/hosts","reason":"x"},{"path":"src/missing.rs","reason":"x"},{"path":"README.md`; rm -rf /","reason":"x"},{"path":"README.md","reason":"文档"},{"path":"src/auth.rs","reason":"dup"}],"ambiguities":[]}"#;
        let r = parse_result(raw, repo).unwrap();
        assert_eq!(r.candidate_files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["src/auth.rs", "README.md"]);
        assert!(r.status == "ready" && !r.candidate_files[0].reason.contains("abcdefghijklmnop"));
        let q = parse_result(r#"{"readiness":"needs_clarification","ambiguities":["a","b","c"]}"#, repo).unwrap();
        assert!(q.status == "needs_clarification" && q.ambiguities.len() == 2);
        assert_eq!(parse_result(r#"{"readiness":"needs_clarification","ambiguities":[]}"#, repo).unwrap().status, "ready");
        assert!(parse_result(r#"{"readiness":"maybe"}"#, repo).is_err() && parse_result("nope", repo).is_err());
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        let tid = Todos::new(r).list("work", false).unwrap()[0].id.clone();
        let mut p = ActionProposal { domain: "work".into(), todo_id: Some(tid), ..Default::default() };
        p.payload.title = "修复登录".into();
        p.payload.prompt = "## 任务目标\n修复登录".into();
        p.payload.repo_path = r.join("code/work-api").display().to_string();
        snap("predispatch", &build_prompt(r, &p), Some(r));
    }

    #[test]
    fn en_prompts() {
        let tmp = crate::prompts::en_root();
        let r = tmp.path();
        let tid = Todos::new(r).list("work", false).unwrap()[0].id.clone();
        let mut p = ActionProposal { domain: "work".into(), todo_id: Some(tid), ..Default::default() };
        p.payload.title = "Fix login".into();
        p.payload.prompt = "## Goal\nFix login".into();
        let out = build_prompt(r, &p);
        crate::prompts::assert_en("predispatch", &out);
        assert!(out.contains("\"readiness\":\"ready|needs_clarification\"") && out.contains("at most 5 candidate_files") && out.contains("first 300 lines"));
    }
}
