//! Creating the record of a task session: which repository it is for, and which options are allowed.
use super::{
    ActionProposal, CreateSessionProposalInput, KIND_TASK_SESSION, SessionProposalPayload, compute_content_hash,
    model::SessionParams, parse_model_options_value, prompt::repo_requires_design, proposal_lock,
    records::{non_empty_str, non_empty_value}, save_proposal,
};
use crate::{
    base::util::{self, Result, iso_now, s},
    data::{
        artifacts, git_tools, projects::{self, ProjectRepo},
        records::{card::sanitize_model_options, runner, task::{self, AttachmentNote, InputRef, SESSION_DIR}},
        todos::Todos,
    },
    engines::{task_models, task_session},
};
use serde_json::Value;
use std::{path::Path, sync::atomic::{AtomicU64, Ordering}};

static PROPOSAL_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn suggest_branch_name(title: &str, todo_id: Option<&str>, fallback_seed: &str) -> String {
    let (mut slug, mut prev_dash) = (String::new(), false);
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() { slug.push(ch.to_ascii_lowercase()); prev_dash = false; }
        else if matches!(ch, ' ' | '-' | '_' | '/' | ':' | '.' | '·') && !prev_dash && !slug.is_empty() { slug.push('-'); prev_dash = true; }
        if slug.len() >= 28 { break; }
    }
    let slug = slug.trim_matches('-');
    if slug.len() >= 4 {
        if let Some(short) = non_empty_str(todo_id).map(|t| t.chars().filter(|c| c.is_ascii_alphanumeric()).take(6).collect::<String>()).filter(|s| !s.is_empty()) {
            return format!("zeno/{slug}-{short}");
        }
        return format!("zeno/{slug}");
    }
    if let Some(short) = non_empty_str(todo_id).map(|t| t.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(12).collect::<String>()).filter(|s| !s.is_empty()) {
        return format!("zeno/todo-{short}");
    }
    format!("zeno/task-{}", util::sha256(fallback_seed, 8))
}

fn sanitize_optional_branch(raw: Option<&str>) -> Option<String> {
    non_empty_str(raw).filter(|c| git_tools::valid_git_ref(c)).map(str::to_string)
}

/// Where a card runs: a registered / custom directory, or the card's own session directory.
enum Target { Repo(ProjectRepo), SessionDir }

/// The directory a card names; none named ⇒ its own session directory. Never guessed from the words of the task: that
/// bound errands to whatever repository shared a syllable with them.
fn resolve_target(root: &Path, dom_id: &str, repo_hint: &str, kind: Option<&str>) -> Result<Target> {
    if repo_hint.trim().is_empty() || kind.and_then(task::normalize_kind) == Some(SESSION_DIR) || projects::is_legacy_scratch(root, dom_id, repo_hint) { return Ok(Target::SessionDir); }
    Ok(Target::Repo(projects::resolve_any_repo(root, dom_id, repo_hint)?))
}

fn session_label(root: &Path) -> String { crate::base::i18n::t(root, "session.dir_label", &[]) }
pub(super) fn kind_of(repo: &ProjectRepo, use_worktree: bool) -> &'static str {
    if !repo.is_git { SESSION_DIR } else if use_worktree { task::WORKTREE } else { task::REPO }
}

/// Default worktree base ref for `repo`: prefers `repo.default_branch` (typically `origin/main`),
/// except when the matching local branch is strictly ahead of `origin/<branch>` (unpushed local commits,
/// e.g. right after a local merge) — in which case it uses the local branch so follow-up work builds on top of it.
pub(crate) fn default_worktree_base_ref(root: &Path, repo: &ProjectRepo) -> String {
    let Some(base) = repo.default_branch.as_deref() else { return "HEAD".into() };
    if let Some(local) = base.strip_prefix("origin/") {
        let repo_path = Path::new(&repo.path);
        let remote_ref = format!("refs/remotes/{base}");
        let local_ref = format!("refs/heads/{local}");
        if let (Some(r_sha), Some(l_sha)) = (
            crate::data::git_tools::rev_parse(root, repo_path, &remote_ref),
            crate::data::git_tools::rev_parse(root, repo_path, &local_ref),
        ) && r_sha != l_sha
            && crate::data::git_tools::git_out(root, repo_path, &["merge-base", "--is-ancestor", &r_sha, &l_sha], 5.0).code == 0
        {
            return local.to_string();
        }
    }
    base.to_string()
}

pub(super) fn validate_session_params(root: &Path, domain: &str, id: &str, payload: &mut SessionProposalPayload, p: SessionParams) -> Result<ProjectRepo> {
    let v1 = payload.task_session_version >= task::VERSION;
    let explicit = non_empty_str(p.repo_path.as_deref()).or_else(|| non_empty_str(p.repo_name.as_deref()));
    let hint = explicit.unwrap_or(&payload.repo_path).to_string();
    let kind_req = p.workspace_kind.as_deref().and_then(task::normalize_kind);
    let card_dir = projects::session_workspace_dir(root, domain, id);
    let to_session = v1 && (kind_req == Some(SESSION_DIR) || (explicit.is_none() && payload.kind() == SESSION_DIR && Path::new(&payload.repo_path) == card_dir)
        || Path::new(hint.trim()) == card_dir || projects::is_legacy_scratch(root, domain, &hint));
    if to_session && matches!(kind_req, Some(k) if k != SESSION_DIR) { return Err("worktree / repo 形态需要选择一个 Git 仓库".into()); }
    let repo = if to_session { projects::session_repo(root, domain, id, &session_label(root)) } else { projects::resolve_any_repo(root, domain, &hint)? };
    let title = non_empty_str(p.title.as_deref()).map(util::clean).unwrap_or_else(|| payload.title.clone());
    let prompt = non_empty_str(p.prompt.as_deref()).map(util::redact_secrets).unwrap_or_else(|| payload.prompt.clone());
    if title.is_empty() || prompt.is_empty() { return Err("标题与任务 Prompt 不能为空".into()); }

    // Switching a session-directory card to a repository defaults to a worktree, like a fresh draft.
    let default_wt = if payload.kind() == SESSION_DIR { true } else { payload.use_worktree };
    let use_worktree = p.use_worktree.or(kind_req.map(|k| k == task::WORKTREE)).unwrap_or(default_wt) && repo.is_git;
    let base_ref = use_worktree.then(|| {
        let c = non_empty_str(p.base_ref.as_deref()).map(str::to_string)
            .or_else(|| payload.base_ref.clone().filter(|_| repo.path == payload.repo_path))
            .unwrap_or_else(|| default_worktree_base_ref(root, &repo));
        if git_tools::valid_git_ref(&c) { Ok(c) } else { Err(format!("基线分支格式无效：{c}")) }
    }).transpose()?;
    let branch = if use_worktree {
        let c = non_empty_str(p.branch.as_deref()).map(str::to_string).or_else(|| payload.branch.clone())
            .or_else(|| v1.then(|| suggest_branch_name(&title, None, id)));
        if let Some(b) = c.as_deref().filter(|b| !git_tools::valid_git_ref(b)) { return Err(format!("新分支名格式无效：{b}")); }
        c
    } else { None };

    let mut provider = p.provider.as_ref().map(non_empty_value).unwrap_or_else(|| payload.provider.clone());
    let mut model = p.model.as_ref().map(non_empty_value).unwrap_or_else(|| payload.model.clone());
    for (kind, val) in [("provider", &provider), ("model", &model)] {
        if let Some(v) = val.as_deref().filter(|v| !runner::valid_model_token(v)) { return Err(format!("执行器 {kind} 格式无效：{v}")); }
    }
    if provider.is_some() && model.is_none() { return Err("指定执行器 provider 时必须同时选择模型".into()); }
    let mut model_options = p.model_options.as_ref().map(parse_model_options_value).unwrap_or_else(|| sanitize_model_options(&payload.model_options));
    // Design §16: a model the owner picks on the card sticks (`explicit`); otherwise moving the card to the other
    // task type (code ⇄ non-code) re-resolves its default. Cards drafted before default models are never re-resolved.
    let new_kind = kind_of(&repo, use_worktree);
    let mut model_source = payload.model_source.clone();
    if (&provider, &model, &model_options) != (&payload.provider, &payload.model, &payload.model_options) {
        model_source = task::EXPLICIT.into();
    } else if !model_source.is_empty() && model_source != task::EXPLICIT && task_models::task_type(new_kind) != task_models::task_type(payload.kind()) {
        let (sel, source) = task_models::resolve(root, new_kind, None);
        (provider, model, model_options) = task_models::parts(sel);
        model_source = source.into();
    }
    let acceptance = p.acceptance.as_ref().map(task_session::clean_acceptance).unwrap_or_else(|| payload.acceptance.clone());
    let (inputs, source_attachments) = apply_input_edits(root, domain, payload, p.inputs.as_ref(), p.attachment_picks.as_ref())?;
    let mut removed_inputs = payload.removed_inputs.clone();
    removed_inputs.extend(payload.inputs.iter().filter(|old| old.auto && !inputs.iter().any(|i| i.same_source(old))).cloned());

    *payload = SessionProposalPayload {
        repo_name: repo.name.clone(), repo_path: repo.path.clone(), title, prompt, use_worktree, base_ref, branch,
        provider, model, model_options,
        open_app: p.open_app.unwrap_or(payload.open_app),
        move_todo_to_active: p.move_todo_to_active.unwrap_or(payload.move_todo_to_active),
        reason: payload.reason.clone(),
        design_first: p.design_first.unwrap_or(payload.design_first) || !p.design_settled && repo_requires_design(root, &repo.path),
        workspace_kind: new_kind.into(), acceptance, inputs, task_session_version: payload.task_session_version,
        source_attachments, removed_inputs, model_source,
    };
    Ok(repo)
}

/// Approval-time input edits: the owner's `inputs` list (removals; source attachments keep their `auto` flag when
/// they were auto-added) plus `attachment_picks` for pending ambiguous attachments (the pick must be one of the
/// note's candidates; the note then leaves `source_attachments`). Re-resolves everything against the caps.
fn apply_input_edits(root: &Path, domain: &str, payload: &SessionProposalPayload, inputs: Option<&Value>, picks: Option<&Value>) -> Result<(Vec<InputRef>, Vec<AttachmentNote>)> {
    let mut refs = match inputs {
        Some(v) => task_session::parse_inputs(v, true)?.into_iter().map(|mut r| {
            r.auto = payload.inputs.iter().any(|old| old.auto && old.same_source(&r));
            r
        }).collect(),
        None => payload.inputs.clone(),
    };
    let mut notes = payload.source_attachments.clone();
    for pick in picks.and_then(Value::as_array).into_iter().flatten() {
        let (key, aid) = (s(&pick["key"]).trim().to_string(), s(&pick["attachment_id"]).trim().to_string());
        let Some(i) = notes.iter().position(|n| n.key == key && n.status == task_session::NOTE_PENDING) else { return Err("待选择的附件不存在或已处理".into()) };
        if !notes[i].candidates.iter().any(|c| c.attachment_id == aid) { return Err("所选附件不在候选列表中".into()); }
        let mut r = InputRef::source_attachment(&notes[i].source_id, &aid);
        r.auto = true;
        if !refs.iter().any(|x| x.same_source(&r)) { refs.push(r); }
        notes.remove(i);
    }
    Ok((task_session::resolve_inputs(root, domain, &refs)?, notes))
}

pub fn create_session_proposal(root: &Path, input: CreateSessionProposalInput) -> Result<ActionProposal> {
    let raw_dom = input.domain.trim();
    if raw_dom.is_empty() || raw_dom == "all" { return Err("「全部」视角禁止创建任务会话卡片，请先指定明确的单域".into()); }
    let store = Todos::new(root);
    let Some(domain) = store.lookup(raw_dom)? else { return Err(format!("unknown domain: {raw_dom}")); };
    let todo_id = non_empty_str(input.todo_id.as_deref()).map(str::to_string);
    let (mut todo_sources, mut todo_text): (Vec<String>, String) = (vec![], String::new());
    if let Some(tid) = todo_id.as_deref() {
        if !artifacts::valid_todo_id(tid) { return Err("todo_id 格式无效".into()); }
        let Some(todo) = store.get(&domain, tid)? else { return Err(format!("todo_id {tid} 不属于域 {domain} 或不存在")) };
        todo_text = todo.full_text();
        todo_sources = todo.source_ids;
    }
    let clean_title = util::clean(input.title.trim());
    if clean_title.is_empty() { return Err("会话标题不能为空".into()); }
    let task = util::redact_secrets(input.prompt.trim());
    if task.is_empty() { return Err("任务 Prompt 不能为空".into()); }
    let mut inputs = task_session::resolve_inputs(root, &domain, &input.inputs)?;
    // Drafted from a todo: its source messages' collected attachments become third-party inputs (design §11.4).
    let source_attachments = if todo_id.is_some() {
        let mut sids = todo_sources;
        for sid in &input.source_ids { if !sids.contains(sid) { sids.push(sid.clone()); } }
        let text = format!("{todo_text}\n{clean_title}\n{task}");
        let (auto, notes) = task_session::collect_todo_attachments(
            root, &domain, &sids, &text, &inputs, |sid| crate::channels::attachments::reference(root, sid, &domain),
        );
        inputs.extend(auto);
        notes
    } else { vec![] };

    let target = resolve_target(root, &domain, &input.repo_hint, input.workspace_kind.as_deref())?;
    let (now, seq) = (iso_now(), PROPOSAL_SEQ.fetch_add(1, Ordering::Relaxed));
    let id = format!("p_{}", util::sha256(format!("{domain}|{now}|{seq}|{clean_title}|{}", input.repo_hint.trim()), 12));
    let repo = match target {
        Target::Repo(r) => r,
        Target::SessionDir => projects::session_repo(root, &domain, &id, &session_label(root)),
    };
    let kind_req = input.workspace_kind.as_deref().and_then(task::normalize_kind);
    let use_worktree = repo.is_git && input.use_worktree.or(kind_req.map(|k| k == task::WORKTREE)).unwrap_or(true);
    let base_ref = use_worktree.then(|| {
        sanitize_optional_branch(input.base_ref.as_deref()).unwrap_or_else(|| default_worktree_base_ref(root, &repo))
    });
    let branch = use_worktree.then(|| sanitize_optional_branch(input.branch.as_deref()).unwrap_or_else(|| suggest_branch_name(&clean_title, todo_id.as_deref(), &id)));
    let kind = kind_of(&repo, use_worktree);
    let reason = if !input.reason.trim().is_empty() {
        util::clean(input.reason.trim())
    } else if kind == SESSION_DIR {
        "将在独立的会话目录中启动任务会话。".to_string()
    } else {
        format!("将派发到 `{}` 仓库并启动任务会话。", repo.name)
    };

    let loc = crate::base::runtime::locale(root);
    let design_first = input.design_first.unwrap_or(false) || (repo.is_git && !input.design_settled && repo_requires_design(root, &repo.path));
    // Design §16: a model named by the owner / brain wins; else the task type's default, then the global one.
    let (provider, model) = (non_empty_str(input.provider.as_deref()).map(str::to_string), non_empty_str(input.model.as_deref()).map(str::to_string));
    let (provider, model, model_options, model_source) = if provider.is_some() || model.is_some() || input.model_source.is_some() {
        (provider, model, sanitize_model_options(&input.model_options), input.model_source.unwrap_or(task::EXPLICIT))
    } else {
        let (sel, source) = task_models::resolve(root, kind, None);
        let (p, m, o) = task_models::parts(sel);
        (p, m, o, source)
    };
    let payload = SessionProposalPayload {
        repo_name: repo.name, repo_path: repo.path, title: clean_title, use_worktree, base_ref, branch,
        prompt: util::redact_secrets(&task_session::session_body(loc, &task, &input.background)),
        provider, model, model_options, model_source: model_source.into(),
        open_app: input.open_app.unwrap_or(true), move_todo_to_active: input.move_todo_to_active.unwrap_or(true), reason,
        design_first,
        workspace_kind: kind.into(), acceptance: task_session::clean_acceptance_list(&input.acceptance), inputs,
        task_session_version: task::VERSION, source_attachments, removed_inputs: vec![],
    };
    let content_hash = compute_content_hash(&domain, &payload);
    let doc = ActionProposal {
        id, kind: KIND_TASK_SESSION.into(), domain, todo_id,
        session_id: non_empty_str(input.session_id.as_deref()).map(str::to_string),
        status: "pending_approval".into(), content_hash,
        created_by: non_empty_str(Some(&input.created_by)).unwrap_or("ask_zeno").into(),
        created_at: now.clone(), updated_at: now, payload, receipt: None, last_error: None,
        source_ids: input.source_ids.iter().filter_map(|v| non_empty_str(Some(v)).map(str::to_string)).collect(),
        ..Default::default()
    };
    let _lock = proposal_lock(root, &doc.domain, &doc.id)?;
    save_proposal(root, &doc)?;
    Ok(doc)
}
