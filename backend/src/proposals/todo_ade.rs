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
use std::{collections::BTreeMap, path::Path};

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

/// Files of the to-do's messages that `session` does not have yet. Only what is on this computer: the caller holds the
/// session's lock, and `brain::todo_cards` has fetched them before the card can be clicked.
fn later_source_inputs(root: &Path, domain: &str, todo_id: &str, session: &SessionProposalPayload) -> Result<Vec<InputRef>> {
    let Some(todo) = Todos::new(root).get(domain, todo_id)? else { return Ok(vec![]) };
    let known: Vec<InputRef> = session.inputs.iter().chain(&session.removed_inputs).cloned().collect();
    let local = |sid: &str| crate::attachments::inspect_local(root, sid, domain);
    Ok(task_session::collect_todo_attachments(root, domain, &todo.source_ids, &todo.full_text(), &known, local).0)
}

/// The message asks for another place than the one `session` works in.
fn workspace_changes(root: &Path, domain: &str, session: &SessionProposalPayload, kind: Option<&str>, repo: Option<&str>) -> bool {
    if session.is_session_dir() { return repo.is_some(); }
    kind == Some(SESSION_DIR) || repo.is_some_and(|repo| !same_repo_target(root, domain, &session.repo_path, repo))
}

/// The runner and model a new session starts with.
struct Engine {
    runner_id: Option<String>, provider: Option<String>, model: Option<String>, model_options: BTreeMap<String, String>,
    model_source: Option<&'static str>,
}

impl Engine {
    fn asked(body: &Value) -> Self {
        Self {
            runner_id: non_empty_value(&body["runner_id"]), provider: non_empty_value(&body["provider"]), model: non_empty_value(&body["model"]),
            model_options: parse_model_options_value(&body["model_options"]), model_source: body_model_source(body),
        }
    }

    /// Keys the message leaves out keep the session's values (options belong to a model, so not across models).
    fn keep(&mut self, session: &ActionProposal, body: &Value) {
        let (provider, model) = session_model(session);
        self.runner_id = session.receipt.as_ref().and_then(|r| non_empty_value(&json!(r.runner_id)));
        if body.get("model").is_none() { self.model = model.clone(); }
        if body.get("provider").is_none() { self.provider = provider; }
        if self.model.is_none() { self.provider = None; }
        if body.get("model_options").is_none() && self.model == model { self.model_options = session.payload.model_options.clone(); }
        self.model_source = self.model_source.or(Some(picked_source(self.model.is_some())));
    }
}

/// What a new session takes over from the to-do's earlier one.
#[derive(Default)]
struct Carried {
    /// Directory and branch of its worktree.
    worktree: Option<(String, Option<String>)>,
    /// Where it worked, unless the message names another place.
    repo: Option<String>,
    workspace_kind: Option<String>,
    /// What was said and done so far.
    note: Option<String>,
    /// Its files with those of the message, and the ones the owner had taken out. `None`: collected anew.
    inputs: Option<(Vec<InputRef>, Vec<InputRef>)>,
}

impl Carried {
    /// `added`: files that come with the message. `rewind_turn`: the turn the message replaces; 1 starts over.
    fn from(root: &Path, session: &ActionProposal, added: impl IntoIterator<Item = InputRef>, moves: bool, rewind_turn: Option<u32>) -> Self {
        let (payload, restart) = (&session.payload, rewind_turn == Some(1));
        let mut out = Self::default();
        if !moves && let Some(r) = &session.receipt {
            out.worktree = r.worktree_path.as_ref().filter(|p| Path::new(p).is_dir()).map(|p| (p.clone(), r.branch.clone()));
            if payload.is_session_dir() {
                out.workspace_kind = Some(SESSION_DIR.into());
            } else if !payload.repo_path.trim().is_empty() {
                out.repo = Some(payload.repo_path.clone());
            }
        }
        if restart {
            // Started over: the message brings its own files.
            let before = previous_session(root, &session.domain, session.todo_id.as_deref().unwrap_or_default(), &session.id);
            out.note = before.and_then(|p| collect_prior_ade_context(root, &p, None));
            return out;
        }
        // Exactly the files the session had: what the owner took out before the start stays out.
        let mut inputs: Vec<InputRef> = payload.inputs.iter().filter(|i| i.kind != task_session::INPUT_GROUP).cloned().collect();
        for i in added { if !inputs.iter().any(|x| x.same_source(&i)) { inputs.push(i); } }
        out.inputs = Some((inputs, payload.removed_inputs.clone()));
        out.note = collect_prior_ade_context(root, session, rewind_turn);
        out
    }
}

/// The message as the next turn of `session`; `later` goes along with its own files.
fn follow_up(root: &Path, session: &ActionProposal, body: &Value, later: &[InputRef], speaker: Speaker) -> Result<Http> {
    let mut follow = json!({"domain": session.domain, "id": session.id, "message": s(&body["message"])});
    for k in ["provider", "model", "model_options", "model_source", "suggestion", "rewind_turn"] {
        if let Some(v) = body.get(k) { follow[k] = v.clone(); }
    }
    let mut inputs = body.get("inputs").or_else(|| body.get("extra_inputs")).filter(|v| !v.is_null()).cloned();
    if !later.is_empty() && let Some(list) = inputs.get_or_insert_with(|| json!([])).as_array_mut() { list.extend(later.iter().map(|i| json!(i))); }
    if let Some(inputs) = inputs { follow["inputs"] = inputs; }
    followup_session_as(root, &follow, speaker)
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
    let rewind_turn = body["rewind_turn"].as_u64().and_then(|t| u32::try_from(t).ok());
    let restart = rewind_turn == Some(1);
    let rewound = reusable.clone().filter(|_| rewind_turn.is_some());
    let via = speaker.via(root, reusable.as_ref().and_then(|p| p.receipt.as_ref()).map(|r| r.session_id.as_str()), body, &msg);
    let mut engine = Engine::asked(body);
    let mut carried = Carried::default();

    if let Some(existing) = reusable {
        let cur_runner = existing.receipt.as_ref().map(|r| r.runner_id.as_str()).unwrap_or("");
        let runner_changed = engine.runner_id.as_deref().is_some_and(|rr| !cur_runner.is_empty() && rr != cur_runner);
        let moves = workspace_changes(root, &domain, &existing.payload, explicit_ws_kind.as_deref(), explicit_repo.as_deref());
        // An external session keeps the model it started with, so another one needs a new session (with carried context).
        let model_switched = !runner_changed && cur_runner.starts_with("external:") && model_changed(&existing, body);
        // A card's instruction may be about a picture that came after the session began. A turn sent again brings its own files.
        let later = if matches!(speaker, Speaker::Card) && rewind_turn.is_none() {
            later_source_inputs(root, &domain, &todo_id, &existing.payload)?
        } else {
            vec![]
        };
        if !restart && !runner_changed && !moves && !model_switched { return follow_up(root, &existing, body, &later, speaker); }
        if model_switched || restart && !runner_changed { engine.keep(&existing, body); }
        let own = body.get("inputs").filter(|v| v.is_array()).and_then(|v| task_session::parse_inputs(v, true).ok()).unwrap_or_default();
        carried = Carried::from(root, &existing, extra_inputs.iter().cloned().chain(later).chain(own), moves, rewind_turn);
    }

    let mut extra_details: Vec<String> = speaker.relay().map(|r| r.context.to_vec()).unwrap_or_default();
    extra_details.extend(carried.note);
    if let Ok(open_drafts) = crate::outbox::list_filtered(root, Some(&domain), Some("draft"), Some(&todo_id))
        && let Some(d) = open_drafts.first()
    {
        extra_details.push(format!("当前待发送回复草稿（渠道={}，收件人={}，ID={}）：{}", d.channel, d.to, d.id, d.text));
    }
    // Default Todo ADE turns without an explicit `repo` (and not continuing an existing repo session) to `session_dir`
    // lightweight chat so keyword collisions in todo titles never silently create git worktrees.
    let req_kind = explicit_ws_kind
        .or(carried.workspace_kind)
        .or_else(|| (explicit_repo.is_none() && carried.repo.is_none()).then(|| SESSION_DIR.into()));
    let repo_hint = if req_kind.as_deref() == Some(SESSION_DIR) {
        String::new()
    } else {
        explicit_repo.or(carried.repo).unwrap_or_default()
    };
    // When `carried.inputs` or `body["inputs"]` provides the full authoritative list, it replaces the drafted one below;
    // otherwise pass `extra_inputs` to `DraftInput` so auto-collected attachments merge with owner uploads.
    let draft_inputs = if carried.inputs.is_some() || body.get("inputs").is_some_and(Value::is_array) {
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
        provider: engine.provider, model: engine.model, model_options: engine.model_options, model_source: engine.model_source,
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
        if let Some(files) = carried.inputs {
            (proposal.payload.inputs, proposal.payload.removed_inputs) = files;
        } else if body["inputs"].is_array() {
            approve_payload.insert("inputs".into(), body["inputs"].clone());
        }
        proposal.payload.prompt = format!("{ade_lead}{}", proposal.payload.prompt);
        proposal.content_hash = compute_content_hash(&domain, &proposal.payload);
        save_proposal(root, &proposal)?;
    }

    let (reuse_wt_val, reuse_br_val) = match carried.worktree {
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
            "runner_id": engine.runner_id,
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
