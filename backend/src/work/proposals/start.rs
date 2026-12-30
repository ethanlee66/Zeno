//! Starting the session of a record, or dropping the record.
use super::{
    APPROVED_BY_OWNER, KIND_TASK_SESSION, SessionExecutionReceipt, compute_content_hash,
    create::validate_session_params, harvest::attach_session_artifact, model::SessionParams,
    prompt::{dispatch_prompt_for_doc, session_check_commands}, proposal_lock, read_proposal,
    records::{conflict, non_empty_value, not_found, resolve_proposal_target}, reference_block,
    save_proposal, valid_proposal_id,
};
use crate::{
    base::{events::redact, http::Http, util::{Result, clip, iso_now, s}},
    data::{
        card_store::proposal_path, next_input, projects, records::{card::CREATED_BY_AUTO_TRIAGE, task}, todos::Todos,
    },
    engines::{runners::{self, StartSessionRequest}, task_session},
};
use serde_json::{Value, json};
use std::{fs, path::Path};

/// Removes a record whose session could not be started.
pub(crate) fn discard_proposal(root: &Path, domain: &str, id: &str) {
    if !valid_proposal_id(id) { return; }
    let Ok(_lock) = proposal_lock(root, domain, id) else { return };
    let path = proposal_path(root, domain, id);
    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(path.with_extension("design.md"));
}

#[cfg(test)]
pub(crate) fn start_as_owner(root: &Path, body: &Value) -> Result<Http> { start_record(root, body, APPROVED_BY_OWNER) }

/// Starts the session of a record just created (`{domain, id, expected_hash?, runner_id?, payload?, …}`); `by`: who
/// asked for it. The workspace and the inputs are prepared here, not before.
pub(crate) fn start_record(root: &Path, body: &Value, by: &str) -> Result<Http> {
    let (domain, id) = match resolve_proposal_target(root, &s(&body["domain"]), &s(&body["id"]))? {
        Ok(t) => t, Err(resp) => return Ok(resp),
    };
    let _lock = proposal_lock(root, &domain, &id)?;
    let Some(mut doc) = read_proposal(root, &domain, &id)? else { return Ok(not_found()); };
    if doc.kind != KIND_TASK_SESSION { return Ok(crate::base::http::error(400, "该提案类型不支持任务会话执行")); }
    match doc.status.as_str() {
        "executed" => return Ok(conflict("already_executed", "该提案已创建任务会话，请勿重复提交", &doc)),
        "executing" => return Ok(conflict("executing", "该提案正在执行中，请稍候", &doc)),
        "rejected" | "expired" => return Ok(crate::base::http::error(400, "该卡片已失效，不能启动")),
        _ => {}
    }
    let expected_hash = s(&body["expected_hash"]).trim().to_string();
    if !expected_hash.is_empty() && expected_hash != doc.content_hash {
        return Ok(conflict("hash_mismatch", "提案内容已变化，请刷新后重新确认", &doc));
    }

    let overrides = if body["payload"].is_object() { &body["payload"] } else { body };
    let params: SessionParams = serde_json::from_value(overrides.clone()).unwrap_or_default();
    let repo = match validate_session_params(root, &domain, &id, &mut doc.payload, params) {
        Ok(r) => r, Err(e) => return Ok(crate::base::http::error(400, e)),
    };
    // Session directory + inputs are created only now, never at draft time (design §2.3).
    // Code / worktree cards with attachments also get a read-only external `inputs/` sidecar directory outside the
    // repository so screenshots, logs and documents reach the runner without polluting `git status`.
    // A card that runs in a plain folder of the owner keeps that cwd, but its inputs and deliverables live in the
    // card's own directory: nothing is created in the owner's folder.
    let own_dir = projects::session_workspace_dir(root, &domain, &id);
    let (session_dir, ext_inputs_dir) = if doc.payload.is_session_dir() {
        match task_session::prepare_workspace(root, &domain, &own_dir, &doc.payload.inputs) {
            Ok(inputs) => {
                doc.payload.inputs = inputs;
                let ext = (Path::new(&repo.path) != own_dir).then(|| own_dir.join(task_session::INPUTS_DIR));
                // The runners find the card's directory through this path, so it exists even without inputs.
                if let Some(dir) = &ext && let Err(e) = fs::create_dir_all(dir) { return Ok(crate::base::http::error(400, format!("无法创建 inputs 目录：{e}"))); }
                (Some(own_dir.to_string_lossy().into_owned()), ext)
            }
            Err(e) => return Ok(crate::base::http::error(400, e)),
        }
    } else if doc.payload.task_session_version >= task::VERSION && !doc.payload.inputs.is_empty() {
        let sidecar = own_dir.join(task_session::INPUTS_DIR);
        match task_session::prepare_inputs_dir(root, &domain, &sidecar, &doc.payload.inputs, true) {
            Ok(inputs) => {
                let dir = (!inputs.is_empty()).then_some(sidecar);
                doc.payload.inputs = inputs;
                (None, dir)
            }
            Err(e) => return Ok(crate::base::http::error(400, e)),
        }
    } else { (None, None) };
    doc.content_hash = compute_content_hash(&domain, &doc.payload);
    doc.status = "executing".into();
    doc.last_error = None;
    doc.updated_at = iso_now();
    save_proposal(root, &doc)?;

    let reference = reference_block(root, &domain, &doc.payload);
    let checks = session_check_commands(root, &doc.payload, &repo);
    let runner_id = non_empty_value(&body["runner_id"]).unwrap_or_else(|| runners::active_runner_id(root));
    let reuse_wt = non_empty_value(&body["reuse_worktree_path"])
        .filter(|p| Path::new(p).is_dir());
    let reuse_br = non_empty_value(&body["reuse_branch"]);
    let inputs_dir_str = ext_inputs_dir.as_ref().map(|p| p.to_string_lossy().into_owned());
    // Turn 1 of a workbench session is the owner's own text (`owner_text`); a card only counts as the owner's words when
    // the owner started it and triage did not draft it.
    let owner_text = non_empty_value(&body["owner_text"]);
    let (via, release_ok) = match owner_text.as_deref() {
        Some(text) => {
            let via = non_empty_value(&body["via"]).unwrap_or_else(|| next_input::VIA_OWNER.into());
            // Words Zeno relays or wrote never unlock a push, whatever they say.
            let release_ok = ![next_input::VIA_DISPATCH, next_input::VIA_CARD].contains(&via.as_str()) && next_input::authorizes_release(text);
            (via, release_ok)
        }
        None => {
            let owners_card = by == APPROVED_BY_OWNER && doc.created_by != CREATED_BY_AUTO_TRIAGE;
            (next_input::VIA_ZENO.into(), owners_card && next_input::card_authorizes_release(&doc.payload.title, &doc.payload.prompt))
        }
    };
    let req = StartSessionRequest {
        workspace_path: reuse_wt.clone().unwrap_or_else(|| repo.path.clone()),
        repo_path: Some(repo.path.clone()),
        project_title: Some(if session_dir.is_some() { format!("{} · {}", repo.name, clip(&doc.payload.title, 40)) } else { repo.name.clone() }),
        title: doc.payload.title.clone(),
        prompt: dispatch_prompt_for_doc(root, &doc, &reference, &checks, ext_inputs_dir.as_deref(), owner_text.as_deref(), runners::is_external(&runner_id)),
        workspace_kind: doc.payload.workspace_kind.clone(),
        design_only: false,
        use_worktree: if reuse_wt.is_some() { false } else { doc.payload.use_worktree },
        base_ref: doc.payload.base_ref.clone(),
        branch: reuse_br.clone().or_else(|| doc.payload.branch.clone()),
        provider: doc.payload.provider.clone(),
        model: doc.payload.model.clone(),
        model_options: doc.payload.model_options.clone(),
        open_app: doc.payload.open_app,
        domain: Some(domain.clone()),
        todo_id: doc.todo_id.clone(),
        proposal_id: Some(id.clone()),
        display_prompt: non_empty_value(&body["display_prompt"]),
        inputs_dir: inputs_dir_str.clone(),
        turn_inputs: doc.payload.inputs.clone(),
        via: Some(via),
        release_ok: release_ok && !doc.payload.design_first,
    };
    let design_base = super::design::start_mark(root, &doc, &repo.path, req.branch.as_deref());
    match runners::start_session(root, Some(&runner_id), &req) {
        Ok(res) => {
            let (store, mut todo_moved, mut updated_todo) = (Todos::new(root), false, Value::Null);
            if let Some(tid) = doc.todo_id.as_deref().filter(|_| doc.payload.move_todo_to_active)
                && store.get(&domain, tid).ok().flatten().is_some_and(|c| c.done || c.rejected || c.snooze.is_some() || c.section_key != Some("active"))
                && let Ok(ch) = store.update(&domain, tid, &json!({"done": false, "rejected": false, "snooze": Value::Null, "move_to_section": "active"}))
                && ch["ok"] == true
            {
                todo_moved = true;
                updated_todo = ch["todo"].clone();
            }
            let now = iso_now();
            // Non-worktree git sessions pin the repo HEAD at start, so verification never diffs HEAD against itself.
            let base_sha = res.base_ref.as_deref().or(repo.is_git.then_some("HEAD")).and_then(|b| crate::data::git_tools::rev_parse(root, Path::new(&repo.path), b));
            doc.status = "executed".into();
            doc.updated_at = now.clone();
            doc.last_error = None;
            doc.approved_by = Some(by.into());
            doc.receipt = Some(SessionExecutionReceipt {
                runner_id: res.runner_id, session_id: res.session_id, project_id: res.project_id, title: res.title, link: res.link,
                repo_path: repo.path, worktree: res.base_ref, branch: res.branch.or(reuse_br), provider: res.provider,
                model: res.model, todo_moved, app_opened: res.app_opened, executed_at: now, base_sha,
                worktree_path: res.worktree_path.or(reuse_wt),
                design_phase: doc.payload.design_first.then(|| "design".into()), design_base, session_dir,
                inputs_dir: inputs_dir_str,
                reference_block: (!reference.is_empty()).then_some(reference), ..Default::default()
            });
            attach_session_artifact(root, &doc, None);
            save_proposal(root, &doc)?;
            Ok((200, json!({"ok": true, "proposal": doc, "todo_moved": todo_moved, "todo": updated_todo})))
        }
        Err(err) => {
            let safe_err = redact(&err, 360);
            doc.status = "failed".into();
            doc.updated_at = iso_now();
            doc.last_error = Some(safe_err.clone());
            let _ = save_proposal(root, &doc);
            Ok((500, json!({"ok": false, "error": safe_err, "proposal": doc})))
        }
    }
}
