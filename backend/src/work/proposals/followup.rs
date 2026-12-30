//! After the start: open, attach files, send another message, stop, and attach the worktree.
use super::{
    ActionProposal, KIND_TASK_SESSION, Speaker, compute_content_hash, harvest::{archive_delivery, attach_delivery},
    message_model::{body_model_source, model_changed, picked_source}, parse_model_options_value, proposal_lock, read_domain_proposals, read_proposal,
    records::{
        SESSION_LIVE_CACHE, non_empty_str, non_empty_value, not_found, resolve_proposal_target, resolve_single_domain,
        runner_opt,
    },
    save_proposal, valid_proposal_id,
};
use crate::{
    base::{events::redact, http::Http, i18n::Locale, prompts, util::{self, Result, iso_now, s}},
    data::{artifacts, projects, records::{runner::{self, AttachedWorktree}, task::{self, InputRef}}, todos::Todos},
    engines::{runners, task_session},
    work::dispatch_records,
};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::Instant};

pub fn open_session(root: &Path, body: &Value) -> Result<Http> {
    let domain = match resolve_single_domain(root, &s(&body["domain"]), "domain 必须为单一明确域")? { Ok(d) => d, Err(r) => return Ok(r) };
    let id = s(&body["id"]).trim().to_string();
    let (runner_id, session_id, workspace_path) = if valid_proposal_id(&id) {
        let Some(doc) = read_proposal(root, &domain, &id)? else { return Ok(not_found()); };
        let rid = doc.receipt.as_ref().map(|r| r.runner_id.clone()).unwrap_or_default();
        let sid = doc.receipt.as_ref().map(|r| r.session_id.clone()).unwrap_or_default();
        let raw_path = doc.receipt.as_ref()
            .and_then(|r| r.worktree_path.as_deref().or(Some(r.repo_path.as_str())))
            .unwrap_or(&doc.payload.repo_path);
        let path = projects::resolve_any_repo(root, &domain, raw_path)?.path;
        (rid, sid, path)
    } else {
        (s(&body["runner_id"]).trim().to_string(), s(&body["session_id"]).trim().to_string(), projects::resolve_any_repo(root, &domain, s(&body["repo_path"]).trim())?.path)
    };
    match runners::open_external(root, runner_opt(&runner_id), &session_id, Path::new(&workspace_path)) {
        Ok(v) => Ok((200, v)),
        Err(e) => Ok(crate::base::http::error(500, e)),
    }
}

/// The card's `inputs/` directory and whether it is inside the session's cwd (the card runs in its own directory).
fn proposal_inputs_dir(root: &Path, domain: &str, id: &str, doc: &ActionProposal) -> (PathBuf, bool) {
    let own = projects::session_workspace_dir(root, domain, id);
    if doc.payload.is_session_dir() && Path::new(&doc.payload.repo_path) == own { return (own.join(task_session::INPUTS_DIR), true); }
    let dir = doc.receipt.as_ref()
        .and_then(|r| r.inputs_dir.as_deref())
        .map(PathBuf::from)
        .unwrap_or_else(|| own.join(task_session::INPUTS_DIR));
    (dir, false)
}

pub(super) fn format_display_with_uploads(loc: Locale, base_msg: &str, upload_names: &[String]) -> String {
    if upload_names.is_empty() {
        return base_msg.to_string();
    }
    let tag = match loc {
        Locale::En => format!("[Attachments: {}]", upload_names.join(", ")),
        Locale::ZhCn => format!("[附件：{}]", upload_names.join("、")),
    };
    if base_msg.trim().is_empty() { tag } else { format!("{base_msg}\n{tag}") }
}

/// `GET /api/todos/attachments?domain=<d>&todo_id=<tid>&refresh=<0|1>`: lists auto-collected source attachments,
/// ambiguous/unavailable attachment notes, and any unconsumed workbench uploads for `todo_id`.
/// When `refresh == false` (passive UI selection), uses fast local-only inspection without spawning `lark-cli`;
/// when `refresh == true` (owner clicked re-check), runs full [`crate::channels::attachments::reference`].
pub fn todo_attachments_api(root: &Path, raw_domain: &str, raw_todo_id: &str, refresh: bool) -> Result<Http> {
    let domain = match resolve_single_domain(root, raw_domain, "domain 必须为单一明确域")? {
        Ok(d) => d,
        Err(r) => return Ok(r),
    };
    let todo_id = raw_todo_id.trim();
    if !artifacts::valid_todo_id(todo_id) {
        return Ok(crate::base::http::error(400, "todo_id 格式无效"));
    }
    let Some(todo) = Todos::new(root).get(&domain, todo_id)? else {
        return Ok(crate::base::http::error(404, format!("todo_id {todo_id} 不属于域 {domain}")));
    };
    let mut inputs: Vec<InputRef> = Vec::new();
    let upload_sid = format!("upload:{todo_id}");
    let uploaded_items = crate::channels::attachments::list(root, &domain, &upload_sid).items;
    if !uploaded_items.is_empty() {
        let used_uploads: std::collections::HashSet<String> = read_domain_proposals(root, &domain)
            .into_iter()
            .filter(|p| {
                p.kind == KIND_TASK_SESSION
                    && p.todo_id.as_deref() == Some(todo_id)
                    && matches!(p.status.as_str(), "executing" | "executed")
            })
            .flat_map(|p| p.payload.inputs.into_iter())
            .filter(|i| i.source_kind == crate::channels::attachments::KIND_UPLOAD)
            .map(|i| i.attachment_id)
            .collect();
        for meta in uploaded_items {
            if used_uploads.contains(&meta.sha256) {
                continue;
            }
            if let Ok(mut resolved) = task_session::resolve_inputs(root, &domain, &[InputRef::source_attachment(&upload_sid, &meta.sha256)]) {
                inputs.append(&mut resolved);
            }
        }
    }

    let refresh_err = std::cell::RefCell::new(None::<String>);
    let (auto, notes) = task_session::collect_todo_attachments(
        root,
        &domain,
        &todo.source_ids,
        &todo.full_text(),
        &inputs,
        |sid| {
            if refresh {
                match crate::channels::attachments::reference_force(root, sid, &domain) {
                    Ok(v) => Ok(v),
                    Err(e) => {
                        let mut slot = refresh_err.borrow_mut();
                        if slot.is_none() { *slot = Some(redact(&e, 200)); }
                        crate::channels::attachments::inspect_local(root, sid, &domain)
                    }
                }
            } else {
                crate::channels::attachments::inspect_local(root, sid, &domain)
            }
        },
    );
    inputs.extend(auto);

    let mut payload = json!({
        "ok": true,
        "domain": domain,
        "todo_id": todo_id,
        "inputs": inputs,
        "source_attachments": notes,
    });
    if let Some(err) = refresh_err.into_inner() {
        payload["refresh_error"] = json!(err);
    }
    Ok((200, payload))
}

/// `POST /api/todos/attachments/remove` `{domain, todo_id | proposal_id, attachment_id}`: deletes an upload no message used yet.
pub fn todo_remove_upload_api(root: &Path, body: &Value) -> Result<Http> {
    let domain = match resolve_single_domain(root, &s(&body["domain"]), "domain 必须为单一明确域")? {
        Ok(d) => d,
        Err(r) => return Ok(r),
    };
    let Some(owner) = non_empty_value(&body["todo_id"]).or_else(|| non_empty_value(&body["proposal_id"])) else {
        return Ok(crate::base::http::error(400, "缺少 todo_id 或 proposal_id"));
    };
    let attachment_id = s(&body["attachment_id"]).trim().to_string();
    if !crate::channels::attachments::valid_attachment_id(&attachment_id) {
        return Ok(crate::base::http::error(400, "attachment_id 格式无效"));
    }
    let in_use = read_domain_proposals(root, &domain).into_iter().any(|p| {
        p.kind == KIND_TASK_SESSION
            && p.todo_id.as_ref().unwrap_or(&p.id) == &owner
            && matches!(p.status.as_str(), "executing" | "executed")
            && p.payload.inputs.iter().any(|i| i.attachment_id == attachment_id)
    });
    if in_use {
        return Ok((200, json!({"ok": true, "removed": false, "in_use": true})));
    }
    match crate::channels::attachments::remove_upload(root, &domain, &owner, &attachment_id) {
        Ok(removed) => Ok((200, json!({"ok": true, "removed": removed}))),
        Err(e) => Ok(crate::base::http::error(400, e)),
    }
}

#[cfg(test)]
pub(crate) fn followup_session(root: &Path, body: &Value) -> Result<Http> { followup_session_as(root, body, Speaker::Owner) }

/// `{domain, id, message, inputs?}`: appends a multi-turn owner message to an executed
/// task session (`agy --resume`, `codex exec resume`, `opencode --session`, or `external` `send`).
/// `suggestion: true` marks a click on the predicted next input.
/// `speaker`: who worded the message. A session whose plan is not approved yet only gets another
/// plan-only turn, whoever writes and whatever they write: `verify::design` is the one way to approve a plan.
pub(crate) fn followup_session_as(root: &Path, body: &Value, speaker: Speaker) -> Result<Http> {
    let (domain, id) = match resolve_proposal_target(root, &s(&body["domain"]), &s(&body["id"]))? {
        Ok(t) => t,
        Err(resp) => return Ok(resp),
    };
    let raw_inputs_val = body.get("inputs").or_else(|| body.get("extra_inputs")).filter(|v| !v.is_null());
    let extra_inputs = match raw_inputs_val {
        Some(v) => match task_session::parse_inputs(v, true) {
            Ok(list) => list,
            Err(e) => return Ok(crate::base::http::error(400, e)),
        },
        None => vec![],
    };
    let loc = crate::base::runtime::locale(root);
    let mut msg = s(&body["message"]).trim().to_string();
    if msg.is_empty() {
        if extra_inputs.is_empty() {
            return Ok(crate::base::http::error(400, "消息内容不能为空"));
        }
        msg = match loc {
            Locale::En => "Please inspect the newly attached files or screenshots and continue.".into(),
            Locale::ZhCn => "请查看本轮附上的截图或文件并继续处理。".into(),
        };
    }
    let _lock = proposal_lock(root, &domain, &id)?;
    let Some(mut doc) = read_proposal(root, &domain, &id)? else { return Ok(not_found()); };
    if doc.kind != KIND_TASK_SESSION || doc.status != "executed" {
        return Ok(crate::base::http::error(400, "只有已启动的任务会话才能发送后续指令"));
    }
    let (runner_id, session_id, reclaimed) = match doc.receipt.as_ref() {
        Some(r) => (r.runner_id.clone(), r.session_id.clone(), r.workspace_reclaimed_at.is_some()),
        None => return Ok(crate::base::http::error(400, "任务会话缺少执行凭据")),
    };
    if reclaimed {
        return Ok(crate::base::http::error(400, "该会话的工作目录已回收，请重新发起新一轮会话"));
    }
    let mut new_inputs_dir: Option<String> = None;
    let mut runner_msg = speaker.follow_up_text(loc, &msg);
    let rewind_turn = body["rewind_turn"].as_u64().and_then(|t| u32::try_from(t).ok());
    let unapproved = match rewind_turn { Some(from) => super::rewind::takes_back_approval(root, &doc, from)?, None => false };
    let plan_only = speaker.plan_only() || unapproved || doc.is_planning();
    if plan_only { runner_msg.insert_str(0, prompts::text(loc, "session.plan_only")); }
    let design_base = plan_only.then(|| super::design::plan_base(root, &doc)).flatten();
    let mut added_names: Vec<String> = Vec::new();
    let mut added_refs: Vec<InputRef> = Vec::new();
    if !extra_inputs.is_empty() {
        let earlier = doc.payload.inputs.clone();
        let (inputs_dir, in_cwd) = proposal_inputs_dir(root, &domain, &id, &doc);
        let (combined, added_paths) = match task_session::append_inputs_to_dir(
            root, &domain, &inputs_dir, &earlier, &extra_inputs, !in_cwd,
        ) {
            Ok(v) => v,
            Err(e) => return Ok(crate::base::http::error(400, e)),
        };
        if !added_paths.is_empty() {
            doc.payload.inputs = combined;
            doc.content_hash = compute_content_hash(&domain, &doc.payload);
            if !in_cwd {
                let dir_str = inputs_dir.to_string_lossy().into_owned();
                let _ = runners::managed_cli::update_session_inputs_dir(root, &session_id, &dir_str);
                new_inputs_dir = Some(dir_str);
            }
        }
        // Named although it is there already: a file of the replaced message, and one the owner sends once more.
        (added_refs, added_names) = task_session::find_inputs(root, &domain, &doc.payload.inputs, &extra_inputs).into_iter()
            .filter(|(i, _)| rewind_turn.is_some() || i.is_owner_file() || !earlier.iter().any(|x| x.same_source(i)))
            .unzip();
        if !added_names.is_empty() {
            let listed = task_session::format_input_prompt_lines(
                &added_names,
                (!in_cwd).then_some(inputs_dir.as_path()),
                "",
            );
            runner_msg.push_str(&prompts::tr(loc, "session.followup_inputs", &[("inputs", &listed)]));
        }
    }
    // Only Zeno's own CLI sessions can change model between turns; a card never claims a model its session does not run.
    let managed = runners::managed_cli::read_meta(root, &session_id)?.is_some();
    let changed = model_changed(&doc, body);
    let next_provider = body.get("provider").filter(|_| managed).map(|v| non_empty_value(v).filter(|p| runner::valid_model_token(p)));
    let next_model = body.get("model").filter(|_| managed).and_then(|v| {
        if v.is_null() { return Some(None); }
        v.as_str().map(|raw| {
            let clean = raw.trim();
            (!clean.is_empty() && runner::valid_model_token(clean)).then(|| clean.to_string())
        })
    });
    let next_opts = body.get("model_options").filter(|v| managed && v.is_object()).map(parse_model_options_value);
    let next_source = body_model_source(body).filter(|_| managed || !changed)
        .or_else(|| (managed && changed).then(|| picked_source(next_model.as_ref().map_or(doc.payload.model.is_some(), Option::is_some))));
    if next_model.is_some() || next_opts.is_some() {
        let _ = runners::managed_cli::update_session_model(root, &session_id, next_model.clone(), next_opts.clone());
    }
    let display_msg = format_display_with_uploads(loc, &msg, &added_names);
    let sent = match runners::send_followup_with_meta(
        root,
        runner_opt(&runner_id),
        &session_id,
        &runner_msg,
        runners::FollowupMeta {
            display: Some(&display_msg),
            inputs: &added_refs,
            via: Some(speaker.via(root, Some(&session_id), body, &msg)),
            release_ok: !plan_only && speaker.release_ok(&msg), plan_only, rewind_turn,
        },
    ) {
        Ok(v) => v,
        Err(e) => return Ok(crate::base::http::error(400, redact(&e, 320))),
    };
    if rewind_turn.is_some() { super::rewind::forget_result(root, &mut doc); }
    let now = iso_now();
    doc.updated_at = now;
    if let Some(ref np) = next_provider {
        doc.payload.provider = np.clone();
    }
    if let Some(ref nm) = next_model {
        doc.payload.model = nm.clone();
    }
    if let Some(source) = next_source {
        doc.payload.model_source = source.into();
    }
    if let Some(ref no) = next_opts {
        doc.payload.model_options = no.clone();
    }
    if let Some(r) = doc.receipt.as_mut() {
        if let Some(np) = next_provider {
            r.provider = np;
        }
        if let Some(nm) = next_model {
            r.model = nm;
        }
        if let Some(dir) = new_inputs_dir {
            r.inputs_dir = Some(dir);
        }
        r.session_status = Some("running".into());
        r.harvested_at = None;
        r.finished_at = None;
        r.pending_nonce = None;
        r.nonce_sent_at = None;
        r.turn += 1;
        if plan_only {
            (r.design_phase, r.design_warning, r.design_base) = (Some("design".into()), None, design_base);
        }
    }
    save_proposal(root, &doc)?;
    if let Some(r) = doc.receipt.as_ref() && let Ok(mut cache) = SESSION_LIVE_CACHE.lock() {
        cache.insert((root.to_path_buf(), r.runner_id.clone(), r.session_id.clone()), (Instant::now(), true));
    }
    let mut prop_json = json!(doc);
    prop_json["session_active"] = json!(true);
    Ok((200, json!({"ok": true, "mode": "followup", "proposal": prop_json, "result": sent})))
}

/// A session whose turn was stopped, and what its runner answered.
pub(crate) struct Stopped { pub card: ActionProposal, pub result: Value }

/// `{domain, id}` (`crate::work::sessions::stop_api`): stops an in-flight task session turn cleanly without destroying
/// its workspace or native resume handle so follow-up turns can steer immediately.
pub(crate) fn stop_session(root: &Path, body: &Value) -> Result<std::result::Result<Stopped, Http>> {
    let (domain, id) = match resolve_proposal_target(root, &s(&body["domain"]), &s(&body["id"]))? {
        Ok(t) => t,
        Err(resp) => return Ok(Err(resp)),
    };
    let (runner_id, session_id) = {
        let _lock = proposal_lock(root, &domain, &id)?;
        let Some(doc) = read_proposal(root, &domain, &id)? else { return Ok(Err(not_found())); };
        if doc.kind != KIND_TASK_SESSION || !matches!(doc.status.as_str(), "executing" | "executed") {
            return Ok(Err(crate::base::http::error(400, "只有运行中的任务会话才能停止")));
        }
        match doc.receipt.as_ref() {
            Some(r) => (r.runner_id.clone(), r.session_id.clone()),
            None => return Ok(Err(crate::base::http::error(400, "任务会话仍在初始化，请稍后重试"))),
        }
    };
    let stop_res = match runners::stop_session(root, runner_opt(&runner_id), &session_id) {
        Ok(v) => v,
        Err(e) => return Ok(Err(crate::base::http::error(400, redact(&e, 320)))),
    };
    let _lock = proposal_lock(root, &domain, &id)?;
    let Some(mut doc) = read_proposal(root, &domain, &id)? else { return Ok(Err(not_found())); };
    let now = iso_now();
    doc.status = "executed".into();
    doc.updated_at = now.clone();
    let mut delivery_md = None;
    if let Some(r) = doc.receipt.as_mut() {
        // Files written before the stop are archived like a finished turn's, unless the harvest just did that (or the
        // session was only planning). An earlier reply draft stays linked; a stopped turn never drafts one.
        if r.harvested_at.is_none() && !matches!(r.design_phase.as_deref(), Some("design" | "design_ready")) {
            let (draft_id, draft_err) = r.delivery.as_ref().map(|d| (d.reply_draft_id.clone(), d.reply_draft_error.clone())).unwrap_or_default();
            delivery_md = archive_delivery(root, &domain, &id, r, true);
            if let Some(d) = r.delivery.as_mut() { (d.reply_draft_id, d.reply_draft_error) = (draft_id, draft_err); }
        }
        r.session_status = Some("cancelled".into());
        r.finished_at = Some(now.clone());
        r.harvested_at = Some(now);
        r.pending_nonce = None;
        r.nonce_sent_at = None;
    }
    save_proposal(root, &doc)?;
    drop(_lock);
    dispatch_records::hooks::on_stopped(root, &doc);
    if let Some(md) = &delivery_md { attach_delivery(root, &mut doc, md.as_deref(), None, false); }
    if let Ok(mut cache) = SESSION_LIVE_CACHE.lock() {
        cache.insert((root.to_path_buf(), runner_id, session_id), (Instant::now(), false));
    }
    Ok(Ok(Stopped { card: doc, result: stop_res }))
}

/// Binds an on-demand repository worktree (or direct-edit repository) onto an executing/executed task-session proposal
/// so live SSE snapshots, follow-up turns, harvest git SHA pinning, verification, merge watch, and worktree reclaim
/// track the attached repository and branch without restarting the session.
pub fn attach_proposal_worktree(
    root: &Path,
    domain: &str,
    proposal_id: &str,
    repo: &projects::ProjectRepo,
    worktree_path: Option<&str>,
    branch: Option<&str>,
    base_ref: Option<&str>,
) -> Result<()> {
    if !valid_proposal_id(proposal_id) {
        return Err("proposal_id 格式无效".into());
    }
    let _lock = proposal_lock(root, domain, proposal_id)?;
    let Some(mut doc) = read_proposal(root, domain, proposal_id)? else {
        return Ok(());
    };
    if doc.kind != KIND_TASK_SESSION {
        return Ok(());
    }
    if let Some(wt) = non_empty_str(worktree_path) {
        doc.payload.repo_name = repo.name.clone();
        doc.payload.repo_path = repo.path.clone();
        doc.payload.workspace_kind = task::WORKTREE.into();
        doc.payload.use_worktree = true;
        doc.payload.branch = non_empty_str(branch).map(str::to_string);
        doc.payload.base_ref = non_empty_str(base_ref).map(str::to_string);
        if let Some(r) = doc.receipt.as_mut() {
            if !r.repo_path.trim().is_empty()
                && let Some(prev_wt) = non_empty_str(r.worktree_path.as_deref()).map(str::to_string)
            {
                let prev_canon = util::canonicalize(Path::new(&prev_wt)).unwrap_or_else(|_| PathBuf::from(&prev_wt));
                let already = r.attached_worktrees.iter().any(|item| {
                    let c = util::canonicalize(Path::new(&item.worktree_path))
                        .unwrap_or_else(|_| PathBuf::from(&item.worktree_path));
                    c == prev_canon
                });
                if !already {
                    r.attached_worktrees.push(AttachedWorktree {
                        repo_path: r.repo_path.clone(),
                        worktree_path: prev_wt,
                        branch: r.branch.clone(),
                        base_ref: r.worktree.clone(),
                    });
                }
            }
            let repo_canon = util::canonicalize(Path::new(&repo.path)).unwrap_or_else(|_| PathBuf::from(&repo.path));
            let clean_br = non_empty_str(branch).map(str::to_string);
            let clean_base = non_empty_str(base_ref).map(str::to_string);
            if let Some(slot) = r.attached_worktrees.iter_mut().find(|item| {
                let c = util::canonicalize(Path::new(&item.repo_path)).unwrap_or_else(|_| PathBuf::from(&item.repo_path));
                c == repo_canon
            }) {
                slot.repo_path = repo.path.clone();
                slot.worktree_path = wt.to_string();
                if clean_br.is_some() { slot.branch = clean_br.clone(); }
                if clean_base.is_some() { slot.base_ref = clean_base.clone(); }
            } else {
                r.attached_worktrees.push(AttachedWorktree {
                    repo_path: repo.path.clone(),
                    worktree_path: wt.to_string(),
                    branch: clean_br.clone(),
                    base_ref: clean_base.clone(),
                });
            }
            r.repo_path = repo.path.clone();
            r.worktree_path = Some(wt.to_string());
            r.branch = clean_br;
            r.worktree = clean_base.clone();
            r.base_sha = clean_base
                .as_deref()
                .or(repo.is_git.then_some("HEAD"))
                .and_then(|b| crate::data::git_tools::rev_parse(root, Path::new(&repo.path), b));
            if r.inputs_dir.is_none()
                && let Some(sdir) = r.session_dir.as_deref()
            {
                let in_dir = Path::new(sdir).join(task_session::INPUTS_DIR);
                if in_dir.is_dir() {
                    r.inputs_dir = Some(in_dir.to_string_lossy().into_owned());
                }
            }
        }
    } else if doc.receipt.as_ref().and_then(|r| non_empty_str(r.worktree_path.as_deref())).is_none()
        && !doc.payload.use_worktree
    {
        // Only record a `direct` directory as the primary workspace when no git worktree is already attached!
        doc.payload.repo_name = repo.name.clone();
        doc.payload.repo_path = repo.path.clone();
        doc.payload.workspace_kind = task::REPO.into();
        doc.payload.use_worktree = false;
        if let Some(r) = doc.receipt.as_mut() {
            // Preparing the same repository again keeps the commit the session started from.
            let started = r.base_sha.take().filter(|_| r.repo_path == repo.path);
            r.repo_path = repo.path.clone();
            r.worktree_path = None;
            r.branch = None;
            r.worktree = None;
            r.base_sha = started.or_else(|| crate::data::git_tools::rev_parse(root, Path::new(repo.is_git.then_some(&repo.path)?), "HEAD"));
        }
    }
    doc.content_hash = compute_content_hash(domain, &doc.payload);
    doc.updated_at = iso_now();
    save_proposal(root, &doc)?;
    Ok(())
}

/// Result of staging extra inputs onto a task-session proposal's `inputs/` directory.
pub struct AttachedInputs {
    pub inputs_dir: PathBuf,
    pub in_cwd: bool,
    pub matched: Vec<(InputRef, String)>,
}

/// Copies `extra` inputs into a task-session proposal's `inputs/` directory (preserving existing files and
/// updating `payload.inputs` / `receipt.inputs_dir`).
pub fn attach_proposal_inputs(
    root: &Path,
    domain: &str,
    proposal_id: &str,
    extra: &[InputRef],
) -> Result<Option<AttachedInputs>> {
    if !valid_proposal_id(proposal_id) {
        return Err("proposal_id 格式无效".into());
    }
    let _lock = proposal_lock(root, domain, proposal_id)?;
    let Some(mut doc) = read_proposal(root, domain, proposal_id)? else {
        return Ok(None);
    };
    if doc.kind != KIND_TASK_SESSION {
        return Ok(None);
    }
    let (inputs_dir, in_cwd) = proposal_inputs_dir(root, domain, proposal_id, &doc);
    let (combined, added_paths) = task_session::append_inputs_to_dir(
        root,
        domain,
        &inputs_dir,
        &doc.payload.inputs,
        extra,
        !in_cwd,
    )?;
    if !added_paths.is_empty() {
        doc.payload.inputs = combined;
        doc.content_hash = compute_content_hash(domain, &doc.payload);
        doc.updated_at = iso_now();
        if !in_cwd {
            let dir_str = inputs_dir.to_string_lossy().into_owned();
            if let Some(r) = doc.receipt.as_mut() {
                r.inputs_dir = Some(dir_str.clone());
                let _ = runners::managed_cli::update_session_inputs_dir(root, &r.session_id, &dir_str);
            }
        }
        save_proposal(root, &doc)?;
    }
    let matched = task_session::find_inputs(root, domain, &doc.payload.inputs, extra);
    Ok(Some(AttachedInputs { inputs_dir, in_cwd, matched }))
}

/// Test convenience wrapper around `crate::work::sessions::send_api`.
#[cfg(test)]
pub fn todo_ade_send(root: &Path, body: &Value) -> Result<Http> {
    crate::work::sessions::send_api(root, body)
}
