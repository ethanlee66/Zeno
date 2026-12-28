//! The to-do workbench's send path: a message to a to-do continues its session, or starts one (a light session-directory
//! chat by default, a git worktree when the owner picked a repository), carrying the earlier dialogue and attachments when
//! the runner, model or workspace changes. `crate::sessions` serializes the calls and queues messages behind a running turn.
use super::{
    ActionProposal, KIND_TASK_SESSION, SessionProposalPayload, Speaker, compute_content_hash, create::kind_of, discard_proposal, draft,
    followup::format_display_with_uploads, followup_session_as,
    message_model::{body_model_source, model_changed, picked_source, session_model}, parse_model_options_value,
    proposal_lock, read_domain_proposals, read_proposal, read_session_summary,
    records::{non_empty_value, resolve_single_domain, runner_opt}, save_proposal, start_record, update_proposal,
};
use crate::{
    artifacts, brain::providers, http::Http, i18n::Locale, projects, prompts, runners, task_models,
    task_session::{self, InputRef, SESSION_DIR}, todos::Todos, util::{self, Result, clip, s},
};
use serde_json::{Value, json};
use std::path::Path;

/// What the owner (or Zeno) typed, without the lead text sent along to the runner.
pub(crate) fn instruction_of(raw: &str) -> String {
    let t = raw.trim();
    for marker in ["的当前指令：\n", "):\n"] {
        if (t.starts_with("主人针对本条待办") || t.starts_with("Owner instruction for this todo"))
            && let Some(pos) = t.find(marker)
        {
            let body = &t[pos + marker.len()..];
            let cut = body.find("\n\n（提示：当前会话已挂载")
                .or_else(|| body.find("\n\n(Note: `zeno-mcp` is bound"))
                .unwrap_or(body.len());
            return body[..cut].trim().to_string();
        }
    }
    t.to_string()
}

/// `before`: only the turns before this one.
fn collect_prior_ade_context(root: &Path, existing: &ActionProposal, before: Option<u32>) -> Option<String> {
    let r = existing.receipt.as_ref()?;
    let cur_runner = if r.runner_id.is_empty() { "session" } else { r.runner_id.as_str() };
    if let Ok(mut snap) = runners::poll_status(root, runner_opt(&r.runner_id), &r.session_id, if before.is_some() { 200 } else { 12 }, 3.0)
        && !snap.messages.is_empty()
    {
        if let Some(n) = before { snap.messages.retain(|m| m.turn.is_some_and(|t| t < n)); }
        let mut lines = Vec::new();
        for m in snap.messages.iter().rev().take(8).collect::<Vec<_>>().into_iter().rev() {
            let role = if m.role.eq_ignore_ascii_case("user") { "主人" } else { "助手" };
            let text = if role == "主人" { instruction_of(&m.text) } else { m.text.trim().to_string() };
            let clean = clip(&util::clean(&text), 380);
            if !clean.is_empty() {
                lines.push(format!("- {role}：{clean}"));
            }
        }
        if !lines.is_empty() {
            return Some(format!("前序工作台对话记录（{cur_runner}）：\n{}", clip(&lines.join("\n"), 2200)));
        }
    }
    if before.is_some() { return None; }
    read_session_summary(root, existing)
        .or_else(|| r.result_summary.clone())
        .filter(|s| !s.trim().is_empty())
        .map(|sum| format!("上一轮（{cur_runner}）执行摘要：{}", clip(sum.trim(), 900)))
}

fn same_repo_target(root: &Path, domain: &str, existing_repo_path: &str, requested_repo: &str) -> bool {
    let norm = |p: &Path| util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let cur = norm(Path::new(existing_repo_path.trim()));
    if let Ok(resolved) = projects::resolve_any_repo(root, domain, requested_repo.trim()) {
        return norm(Path::new(&resolved.path)) == cur;
    }
    norm(Path::new(requested_repo.trim())) == cur
}

fn is_reusable(p: &ActionProposal, todo_id: &str) -> bool {
    p.kind == KIND_TASK_SESSION
        && p.todo_id.as_deref() == Some(todo_id)
        && p.status == "executed"
        && p.replaced_by.is_none()
        && p.receipt.as_ref().is_some_and(|r| r.workspace_reclaimed_at.is_none())
}

/// The latest (or named) started session of a todo whose workspace still exists: what a workbench message continues.
pub(crate) fn reusable_session(root: &Path, domain: &str, todo_id: &str, proposal_id: Option<&str>) -> Result<Option<ActionProposal>> {
    if let Some(pid) = proposal_id { return Ok(read_proposal(root, domain, pid)?.filter(|p| is_reusable(p, todo_id))); }
    Ok(read_domain_proposals(root, domain).into_iter().filter(|p| is_reusable(p, todo_id)).max_by(|a, b| a.updated_at.cmp(&b.updated_at)))
}

/// The todo's latest session in `repo`, also when it has been elsewhere since: its unmerged work is there.
fn session_in_repo(root: &Path, domain: &str, todo_id: &str, repo: &str) -> Option<ActionProposal> {
    read_domain_proposals(root, domain).into_iter()
        .filter(|p| is_reusable(p, todo_id) && !p.payload.is_session_dir() && same_repo_target(root, domain, &p.payload.repo_path, repo))
        .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
}

/// The session the to-do had before `pid`.
fn previous_session(root: &Path, domain: &str, todo_id: &str, pid: &str) -> Option<ActionProposal> {
    let mut earlier: Vec<_> = read_domain_proposals(root, domain).into_iter()
        .filter(|p| p.id != pid && p.kind == KIND_TASK_SESSION && p.todo_id.as_deref() == Some(todo_id) && p.status == "executed" && p.replaced_by.is_none()).collect();
    earlier.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    earlier.into_iter().next()
}

/// Files of the to-do's messages that `session` does not have yet: they came later, or could not be fetched before.
fn later_source_inputs(root: &Path, domain: &str, todo_id: &str, session: &SessionProposalPayload) -> Result<Vec<InputRef>> {
    let Some(todo) = Todos::new(root).get(domain, todo_id)? else { return Ok(vec![]) };
    let known: Vec<InputRef> = session.inputs.iter().chain(&session.removed_inputs).cloned().collect();
    let text = format!("{}\n{}", todo.text, todo.details.join("\n"));
    let reference = |sid: &str| crate::attachments::reference(root, sid, domain);
    Ok(task_session::collect_todo_attachments(root, domain, &todo.source_ids, &text, &known, reference).0)
}

/// Session `new` took the place of `old`'s turns from `turn` on.
fn leave_turns(root: &Path, old: &ActionProposal, turn: u32, new: &str) {
    if turn > 1 && let Some(r) = &old.receipt
        && let Err(e) = runners::rewind::cut_session(root, &r.session_id, turn)
    {
        crate::events::log_error(root, &format!("replaced turns of {} are still shown: {}", r.session_id, crate::events::redact(&e, 200)));
    }
    update_proposal(root, &old.domain, &old.id, |p| {
        if turn == 1 { p.replaced_by = Some(new.into()); } else { super::rewind::forget_result(root, p); }
        true
    });
}

/// Replaces `follow_default: true` with the default of the message's target workspace on the active runner
/// (`runner_id` / `provider` / `model` / `model_options` + internal `model_source`), so a queued message keeps it.
pub(crate) fn with_default_model(root: &Path, domain: &str, todo_id: &str, body: &Value) -> Result<Value> {
    let mut out = body.clone();
    let Some(obj) = out.as_object_mut() else { return Ok(out) };
    obj.shift_remove("model_source");
    if obj.shift_remove("follow_default") != Some(json!(true)) { return Ok(out); }
    let asked = non_empty_value(&body["workspace_kind"]).and_then(|k| task_session::normalize_kind(&k));
    let kind = if asked == Some(SESSION_DIR) { SESSION_DIR }
        else if let Some(repo) = non_empty_value(&body["repo"]) {
            projects::resolve_any_repo(root, domain, &repo).map_or(task_session::REPO, |r| kind_of(&r, body["use_worktree"] != false))
        } else {
            reusable_session(root, domain, todo_id, non_empty_value(&body["proposal_id"]).as_deref())?.map(|p| p.payload.kind()).or(asked).unwrap_or(SESSION_DIR)
        };
    let (sel, source) = task_models::resolve(root, kind, None);
    let (provider, model, options) = task_models::parts(sel);
    for (k, v) in [("runner_id", json!(runners::active_runner_id(root))), ("provider", json!(provider)), ("model", json!(model)), ("model_options", json!(options)), ("model_source", json!(source))] {
        obj.insert(k.into(), v);
    }
    Ok(out)
}

/// Todo workbench repo choice across workspaces (design lightweight-workspaces §3.1): never refused (the owner picked
/// the repo; approval is the gate), only flagged when a strict todo targets another strict workspace's repo, or a
/// default-pool / normal todo targets a strict workspace's repo. `code`: `cross_strict` / `pool_to_strict` /
/// `ambiguous_owner` / `owner_unknown` (repos.json / sources.json unreadable); the console renders its own localized notice, `message` is the server-locale fallback.
pub(super) fn workspace_warning(root: &Path, loc: Locale, todo_domain: &str, repo_path: &str) -> Option<Value> {
    let reg = Todos::new(root).registry().ok()?;
    let todo_strict = reg.domains.iter().any(|d| d.id == todo_domain && d.isolation == crate::config::Isolation::Strict);
    // Ownership that cannot be determined (repos.json / sources.json unreadable) is flagged on its own, never read as "no owner".
    let unknown = projects::strict_owned_paths(root, &reg).is_err();
    let (code, owner) = match projects::strict_owner_of(root, repo_path) {
        _ if unknown => ("owner_unknown", String::new()),
        Ok(Some(w)) if w == todo_domain => return None,
        Ok(Some(w)) => (if todo_strict { "cross_strict" } else { "pool_to_strict" }, w),
        Ok(None) => return None,
        Err(_) => ("ambiguous_owner", String::new()),
    };
    let message = match (loc, code) {
        (Locale::En, "cross_strict") => format!("This todo belongs to isolated workspace `{todo_domain}`, but the repository belongs to isolated workspace `{owner}`. Started anyway; mind cross-workspace leaks."),
        (Locale::En, "pool_to_strict") => format!("The repository belongs to isolated workspace `{owner}` while this todo is in `{todo_domain}`. Started anyway; consider moving the todo to `{owner}`."),
        (Locale::En, "owner_unknown") => "Could not tell whether the repository belongs to an isolated workspace (the repository list or the source configuration is unreadable). Started anyway; mind cross-workspace leaks.".into(),
        (Locale::En, _) => "The repository is registered to several isolated workspaces. Started anyway; mind cross-workspace leaks.".into(),
        (_, "cross_strict") => format!("该待办属于隔离工作区「{todo_domain}」，所选仓库却属于隔离工作区「{owner}」。已照常启动，请留意跨工作区串域。"),
        (_, "pool_to_strict") => format!("所选仓库属于隔离工作区「{owner}」，该待办位于「{todo_domain}」。已照常启动，建议把待办归入「{owner}」。"),
        (_, "owner_unknown") => "本地仓库登记或数据源配置无法读取，无法判定所选仓库是否属于隔离工作区。已照常启动，请留意跨工作区串域。".into(),
        _ => "所选仓库同时登记在多个隔离工作区名下。已照常启动，请留意跨工作区串域。".into(),
    };
    Some(json!({"code": code, "todo_domain": todo_domain, "repo_workspace": owner, "repo_path": repo_path, "message": message}))
}

/// Direct start/follow-up dispatcher invoked when `(domain, todo_id)` has no active turn (or after an explicit
/// `interrupt: true` stop or queue pop). Continues the todo's active/executed
/// runner session via [`followup_session_as`] when one exists (and neither runner nor workspace mode changed),
/// else starts a lightweight Todo chat (`session_dir`, zero git worktree overhead by default) or escalates cleanly
/// to a git repository worktree carrying prior dialogue context and attachments.
pub fn todo_ade_send_direct(root: &Path, body: &Value) -> Result<Http> { todo_ade_send_as(root, body, Speaker::Owner) }

/// [`todo_ade_send_direct`] for a message worded by `speaker`.
pub(crate) fn todo_ade_send_as(root: &Path, body: &Value, speaker: Speaker) -> Result<Http> {
    let domain = match resolve_single_domain(root, &s(&body["domain"]), "domain 必须为单一明确域")? {
        Ok(d) => d,
        Err(r) => return Ok(r),
    };
    let todo_id = s(&body["todo_id"]).trim().to_string();
    if !artifacts::valid_todo_id(&todo_id) {
        return Ok(crate::http::error(400, "todo_id 格式无效"));
    }
    let store = Todos::new(root);
    if store.get(&domain, &todo_id)?.is_none() {
        return Ok(crate::http::error(404, format!("todo_id {todo_id} 不属于域 {domain}")));
    }
    let extra_inputs = match body.get("extra_inputs").filter(|v| !v.is_null()) {
        Some(v) => match task_session::parse_inputs(v, true) {
            Ok(list) => list,
            Err(e) => return Ok(crate::http::error(400, e)),
        },
        None => vec![],
    };
    let has_body_inputs = body.get("inputs").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
        || !extra_inputs.is_empty();
    let loc = crate::runtime::locale(root);
    let mut msg = s(&body["message"]).trim().to_string();
    if msg.is_empty() {
        if !has_body_inputs {
            return Ok(crate::http::error(400, "消息内容不能为空"));
        }
        msg = match loc {
            Locale::En => "Please inspect the attached files or screenshots and handle this todo.".into(),
            Locale::ZhCn => "请查看我附上的截图或文件并处理本条待办。".into(),
        };
    }

    let mut prev_worktree_reuse: Option<(String, Option<String>)> = None;
    let mut prev_repo_hint: Option<String> = None;
    let mut prev_ws_kind: Option<String> = None;
    let mut prev_summary_note: Option<String> = None;
    let mut prev_exact_inputs: Option<Vec<InputRef>> = None;
    let mut prev_removed_inputs: Vec<InputRef> = vec![];

    let explicit_pid = non_empty_value(&body["proposal_id"]);
    let explicit_ws_kind = non_empty_value(&body["workspace_kind"]);
    let explicit_repo = non_empty_value(&body["repo"]);
    // Only the instruction of a card stands on its own, so only that goes back to an earlier session.
    let earlier = explicit_repo.as_deref().filter(|_| explicit_pid.is_none() && matches!(speaker, Speaker::Card))
        .and_then(|repo| session_in_repo(root, &domain, &todo_id, repo));
    let reusable = match earlier {
        Some(p) => Some(p),
        None => reusable_session(root, &domain, &todo_id, explicit_pid.as_deref())?,
    };
    let mut workspace_switched = false;
    let rewind_turn = body["rewind_turn"].as_u64().and_then(|t| u32::try_from(t).ok());
    let restart = rewind_turn == Some(1);
    let rewound = reusable.clone().filter(|_| rewind_turn.is_some());
    let mut runner_id = non_empty_value(&body["runner_id"]);
    let (mut provider, mut model) = (non_empty_value(&body["provider"]), non_empty_value(&body["model"]));
    let mut model_options = parse_model_options_value(&body["model_options"]);
    let mut model_source = body_model_source(body);

    let via = speaker.via(root, reusable.as_ref().and_then(|p| p.receipt.as_ref()).map(|r| r.session_id.as_str()), body, &msg);

    if let Some(existing) = reusable {
        let req_runner = non_empty_value(&body["runner_id"]);
        let cur_runner = existing.receipt.as_ref().map(|r| r.runner_id.as_str()).unwrap_or("");
        let runner_changed = req_runner.as_deref().is_some_and(|rr| !cur_runner.is_empty() && rr != cur_runner);
        let ws_changed = if existing.payload.is_session_dir() {
            explicit_repo.is_some()
        } else if explicit_ws_kind.as_deref() == Some(SESSION_DIR) {
            true
        } else if let Some(rp) = explicit_repo.as_deref() {
            !same_repo_target(root, &domain, &existing.payload.repo_path, rp)
        } else {
            false
        };
        // An external session keeps the model it started with, so another one needs a new session (with carried context).
        let model_switched = !runner_changed && cur_runner.starts_with("external:") && model_changed(&existing, body);
        // A card's instruction may be about a picture that came after the session began. A turn sent again brings its own files.
        let later = if matches!(speaker, Speaker::Card) && rewind_turn.is_none() {
            later_source_inputs(root, &domain, &todo_id, &existing.payload)?
        } else {
            vec![]
        };
        if !restart && !runner_changed && !ws_changed && !model_switched {
            let mut follow_body = json!({"domain": domain, "id": existing.id, "message": s(&body["message"])});
            for k in ["provider", "model", "model_options", "model_source", "suggestion", "rewind_turn"] {
                if let Some(v) = body.get(k) { follow_body[k] = v.clone(); }
            }
            let mut inputs = body.get("inputs").or_else(|| body.get("extra_inputs")).filter(|v| !v.is_null()).cloned();
            if !later.is_empty() {
                let list = inputs.get_or_insert_with(|| json!([]));
                if let Some(list) = list.as_array_mut() { list.extend(later.iter().map(|i| json!(i))); }
            }
            if let Some(inputs) = inputs { follow_body["inputs"] = inputs; }
            return followup_session_as(root, &follow_body, speaker);
        }
        if model_switched || restart && !runner_changed {
            // Keys the message leaves out keep the session's values (options belong to a model, so not across models).
            let (cur_provider, cur_model) = session_model(&existing);
            runner_id = non_empty_value(&json!(cur_runner));
            if body.get("model").is_none() { model = cur_model.clone(); }
            if body.get("provider").is_none() { provider = cur_provider; }
            if model.is_none() { provider = None; }
            if body.get("model_options").is_none() && model == cur_model { model_options = existing.payload.model_options.clone(); }
            model_source = model_source.or(Some(picked_source(model.is_some())));
        }
        workspace_switched = ws_changed;
        // Switching runners or escalating/changing workspace mid-thread: preserve the previous session's exact input
        // selection (honoring any Turn-1 removals of auto source attachments) plus any new Turn-N uploads.
        let mut carried: Vec<InputRef> = existing.payload.inputs.iter().filter(|i| i.kind != task_session::INPUT_GROUP).cloned().collect();
        for ext in extra_inputs.iter().chain(&later) {
            if !carried.iter().any(|x| x.same_source(ext)) {
                carried.push(ext.clone());
            }
        }
        if let Some(arr) = body.get("inputs").filter(|v| v.is_array())
            && let Ok(parsed) = task_session::parse_inputs(arr, true)
        {
            for ext in parsed {
                if !carried.iter().any(|x| x.same_source(&ext)) {
                    carried.push(ext);
                }
            }
        }
        // Started over: the message brings its own files.
        if !restart {
            prev_exact_inputs = Some(carried);
            prev_removed_inputs = existing.payload.removed_inputs.clone();
        }
        if let Some(r) = existing.receipt.as_ref() {
            if !ws_changed && let Some(wt) = r.worktree_path.as_deref().filter(|p| Path::new(p).is_dir()) {
                prev_worktree_reuse = Some((wt.to_string(), r.branch.clone()));
            }
            if !ws_changed {
                if existing.payload.is_session_dir() {
                    prev_ws_kind = Some(SESSION_DIR.into());
                } else if !existing.payload.repo_path.trim().is_empty() {
                    prev_repo_hint = Some(existing.payload.repo_path.clone());
                }
            }
        }
        prev_summary_note = if restart {
            previous_session(root, &domain, &todo_id, &existing.id).and_then(|p| collect_prior_ade_context(root, &p, None))
        } else {
            collect_prior_ade_context(root, &existing, rewind_turn)
        };
    }

    let mut extra_details: Vec<String> = speaker.relay().map(|r| r.context.to_vec()).unwrap_or_default();
    if let Some(note) = prev_summary_note {
        extra_details.push(note);
    }
    if let Ok(open_drafts) = crate::outbox::list_filtered(root, Some(&domain), Some("draft"), Some(&todo_id))
        && let Some(d) = open_drafts.first()
    {
        extra_details.push(format!("当前待发送回复草稿（渠道={}，收件人={}，ID={}）：{}", d.channel, d.to, d.id, d.text));
    }
    // Default Todo ADE turns without an explicit `repo` (and not continuing an existing repo session) to `session_dir`
    // lightweight chat so keyword collisions in todo titles never silently create git worktrees.
    let req_kind = explicit_ws_kind
        .or(if workspace_switched { None } else { prev_ws_kind })
        .or_else(|| (explicit_repo.is_none() && (workspace_switched || prev_repo_hint.is_none())).then(|| SESSION_DIR.into()));
    let repo_hint = if req_kind.as_deref() == Some(SESSION_DIR) {
        String::new()
    } else {
        explicit_repo.or(if workspace_switched { None } else { prev_repo_hint }).unwrap_or_default()
    };
    // When `prev_exact_inputs` or `body["inputs"]` provides the full authoritative list, it replaces the drafted one below;
    // otherwise pass `extra_inputs` to `DraftInput` so auto-collected attachments merge with owner uploads.
    let draft_inputs = if prev_exact_inputs.is_some() || body.get("inputs").is_some_and(Value::is_array) {
        vec![]
    } else {
        extra_inputs
    };
    let input = draft::DraftInput {
        domain: domain.clone(),
        todo_id: todo_id.clone(),
        details: extra_details,
        repo_hint,
        use_worktree: body["use_worktree"].as_bool(),
        base_ref: non_empty_value(&body["base_ref"]),
        branch: non_empty_value(&body["branch"]),
        provider, model, model_options, model_source,
        design_first: body["design_first"] == true || speaker.plan_only() || restart && rewound.as_ref().is_some_and(|p| p.payload.design_first),
        workspace_kind: req_kind,
        inputs: draft_inputs,
        restart_from: rewound.as_ref().filter(|_| restart).map(|p| p.created_at.clone()),
    };
    let mut proposal = match draft::draft_proposal(root, input)? {
        Ok(p) => p,
        Err((code, err)) => return Ok(crate::http::error(code, err)),
    };

    let redacted_msg = providers::redact_secrets(&msg);
    let ade_lead = prompts::tr(
        loc,
        if speaker.relay().is_some() { "session.ade.lead_dispatch" } else { "session.ade.lead" },
        &[("domain", &domain), ("todo_id", &todo_id), ("instruction", &redacted_msg)],
    );
    let mut approve_payload = serde_json::Map::new();
    {
        let _lock = proposal_lock(root, &domain, &proposal.id)?;
        if let Some(carried) = prev_exact_inputs {
            (proposal.payload.inputs, proposal.payload.removed_inputs) = (carried, prev_removed_inputs);
        } else if body["inputs"].is_array() {
            approve_payload.insert("inputs".into(), body["inputs"].clone());
        }
        proposal.payload.prompt = format!("{ade_lead}{}", proposal.payload.prompt);
        proposal.content_hash = compute_content_hash(&domain, &proposal.payload);
        save_proposal(root, &proposal)?;
    }

    let (reuse_wt_val, reuse_br_val) = match prev_worktree_reuse {
        Some((wt, br)) => (json!(wt), json!(br)),
        None => (Value::Null, Value::Null),
    };
    if let Some(picks) = body.get("attachment_picks").filter(|v| v.is_array()) {
        approve_payload.insert("attachment_picks".into(), picks.clone());
    }
    // Include owner-uploaded attachment names in the visible timeline message when present.
    let upload_names_for_display: Vec<String> = if let Some(inp_val) = approve_payload.get("inputs") {
        task_session::parse_inputs(inp_val, true)
            .ok()
            .and_then(|list| task_session::resolve_inputs(root, &domain, &list).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|i| i.source_kind == crate::attachments::KIND_UPLOAD)
            .map(|i| i.name)
            .collect()
    } else {
        proposal.payload.inputs.iter()
            .filter(|i| i.source_kind == crate::attachments::KIND_UPLOAD)
            .map(|i| i.name.clone())
            .collect()
    };
    let display_prompt = format_display_with_uploads(loc, &msg, &upload_names_for_display);
    let (code, mut resp) = start_record(
        root,
        &json!({
            "domain": domain,
            "id": proposal.id,
            "expected_hash": proposal.content_hash,
            "runner_id": runner_id,
            "display_prompt": display_prompt,
            "owner_text": msg,
            "via": via,
            "reuse_worktree_path": reuse_wt_val,
            "reuse_branch": reuse_br_val,
            "payload": Value::Object(approve_payload),
        }),
        speaker.approved_by(),
    )?;
    if code != 200 || resp["ok"] != true {
        discard_proposal(root, &domain, &proposal.id);
        return Ok((code, json!({"ok": false, "error": resp["error"]})));
    }
    if let (Some(old), Some(turn)) = (&rewound, rewind_turn) { leave_turns(root, old, turn, &proposal.id); }
    let warning = (!proposal.payload.is_session_dir())
        .then(|| workspace_warning(root, loc, &domain, &proposal.payload.repo_path))
        .flatten();
    if let Some(obj) = resp.as_object_mut() {
        obj.insert("mode".into(), json!("started"));
        if let Some(w) = warning { obj.insert("workspace_warning".into(), w); }
        if let Some(p_obj) = obj.get_mut("proposal").and_then(Value::as_object_mut) {
            p_obj.insert("session_active".into(), json!(true));
        }
    }
    Ok((200, resp))
}
