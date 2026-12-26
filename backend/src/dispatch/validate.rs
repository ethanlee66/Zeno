//! What Ask Zeno may dispatch, and where a new topic goes (design §7.2, §7.3). There is no approval step behind this:
//! whatever is not refused here runs.
use super::{store::{self, Dispatch, NewTopic, State, Target}, turns::TurnBinding};
use crate::{
    brain::providers::redact_secrets,
    config::Domains,
    domain_guard, events, i18n, projects,
    proposals::ActionProposal,
    runners,
    sessions::Scope,
    task_session,
    todos::{Todo, Todos},
    util::{self, Result, clip, first_str, s},
};
use serde_json::{Value, json};
use std::path::Path;

pub const MESSAGE_MAX_CHARS: usize = 2_000;
/// Acceptance statements a new topic needs.
pub const ACCEPTANCE_RANGE: (usize, usize) = (3, 7);
pub const TITLE_MAX_CHARS: usize = 60;

/// Why an item is refused; `candidates` are the workspaces to choose from when that is the question.
#[derive(Debug)]
pub(super) struct Refused { pub reason: String, pub candidates: Vec<Value> }
impl From<String> for Refused { fn from(reason: String) -> Self { Self { reason, candidates: vec![] } } }

pub(super) type Checked<T> = std::result::Result<T, Refused>;

/// An item that may be stored: the record still lacks ids, batch number and topic.
pub(super) struct Accepted { pub target: Target, pub title: String, pub record: Dispatch }

pub(super) fn text(root: &Path, key: &str, args: &[(&str, &str)]) -> String { i18n::t(root, &format!("dispatch.refused.{key}"), args) }
fn invalid(root: &Path, error: &str) -> Refused { text(root, "invalid", &[("error", &events::redact(error, 200))]).into() }

pub(super) fn todo_title(todo: &Todo) -> String { clip(&util::clean(&todo.text.replace("**", "")), TITLE_MAX_CHARS) }

/// The runner that takes the message (`None`: the active one) accepts dispatched work.
pub(super) fn runner_refusal(root: &Path, runner: Option<&str>) -> Option<String> {
    let id = runner.map(str::trim).filter(|r| !r.is_empty()).map_or_else(|| runners::active_runner_id(root), str::to_string);
    if !runners::allow_spawn(root, &id) { return Some(text(root, "runner", &[("runner", &id)])); }
    let e = runners::check_runner_available(root, &id).err()?;
    Some(text(root, "runner_unavailable", &[("runner", &id), ("error", &events::redact(&e, 160))]))
}

fn runner_of(p: &ActionProposal) -> Option<&str> { p.receipt.as_ref().map(|r| r.runner_id.as_str()) }

/// What has to hold when an item is accepted and again when its turn comes: the to-do is open, the session can be
/// continued, the runner accepts the work. `None` scope: a new topic.
pub(super) fn target_refusal(root: &Path, scope: Option<&Scope>) -> Option<String> {
    let current = match scope.map(|s| s.current_session(root)) {
        None => return runner_refusal(root, None),
        Some(Ok(p)) => p,
        Some(Err(e)) => return Some(invalid(root, &e).reason),
    };
    match scope? {
        Scope::Todo { domain, todo_id } => match Todos::new(root).get(domain, todo_id) {
            Ok(Some(t)) if !t.done && !t.rejected => {}
            Ok(Some(_)) => return Some(text(root, "todo_closed", &[])),
            Ok(None) => return Some(text(root, "todo_missing", &[("id", todo_id)])),
            Err(e) => return Some(invalid(root, &e).reason),
        },
        Scope::Session { .. } => match current.as_ref() {
            Some(p) if p.receipt.as_ref().is_some_and(|r| r.workspace_reclaimed_at.is_some()) => return Some(text(root, "reclaimed", &[])),
            Some(p) if p.status == "executed" && p.receipt.is_some() => {}
            _ => return Some(text(root, "no_session", &[])),
        },
    }
    runner_refusal(root, current.as_ref().and_then(runner_of))
}

/// The one workspace that has the to-do.
pub(super) fn find_todo(root: &Path, id: &str) -> Checked<(String, Todo)> {
    let store = Todos::new(root);
    let reg = store.registry().map_err(|e| invalid(root, &e))?;
    let mut found: Vec<(String, Todo)> = reg.domains.iter().filter_map(|d| Some((d.id.clone(), store.get(&d.id, id).ok().flatten()?))).collect();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(text(root, "todo_missing", &[("id", id)]).into()),
        _ => Err(text(root, "todo_ambiguous", &[("id", id)]).into()),
    }
}

/// The open to-do the turn is linked to.
fn open_todo_of(root: &Path, turn: &TurnBinding) -> Option<String> {
    let id = turn.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
    find_todo(root, id).ok().filter(|(_, t)| !t.done && !t.rejected).map(|_| id.to_string())
}

/// The message as it is stored: redacted, 1 to [`MESSAGE_MAX_CHARS`] characters.
fn message_of(root: &Path, item: &Value) -> Checked<String> {
    let message = redact_secrets(s(&item["message"]).trim());
    if message.is_empty() { return Err(text(root, "message", &[]).into()); }
    if message.chars().count() > MESSAGE_MAX_CHARS { return Err(text(root, "message_long", &[("max", &MESSAGE_MAX_CHARS.to_string())]).into()); }
    Ok(message)
}

pub(super) fn guard(root: &Path, domain: &str, texts: &[&str]) -> Checked<()> {
    domain_guard::enforce(root, "zeno_dispatch", domain, texts).map_err(Refused::from)
}

pub(super) fn check(root: &Path, turn: &TurnBinding, item: &Value) -> Checked<Accepted> {
    let id = |key: &str| Some(s(&item[key]).trim().to_string()).filter(|v| !v.is_empty());
    let (todo_id, topic_id, new) = (id("todo_id"), id("topic_id"), item.get("new").filter(|v| v.is_object()));
    if [todo_id.is_some(), topic_id.is_some(), new.is_some()].iter().filter(|x| **x).count() != 1 { return Err(text(root, "one_target", &[]).into()); }
    let record = Dispatch { message: message_of(root, item)?, plan_only: item["plan_only"] == true, state: State::Waiting, ..Default::default() };
    if let Some(new) = new { return check_new(root, turn, new, record); }

    let (scope, title) = if let Some(tid) = todo_id {
        let (domain, todo) = find_todo(root, &tid)?;
        (Scope::todo(&domain, &tid), todo_title(&todo))
    } else {
        let child = topic_id.and_then(|id| store::child(root, &id)).filter(|c| c.parent_chat == turn.session_id)
            .ok_or_else(|| Refused::from(text(root, "topic_missing", &[])))?;
        // Its first message has not started, or never could: there is no session to talk to.
        let scope = child.target.scope().ok_or_else(|| Refused::from(text(root, "no_session", &[])))?;
        (scope, child.title)
    };
    if turn.domain != "all" && scope.domain() != turn.domain { return Err(text(root, "focus", &[("workspace", &label(root, &turn.domain))]).into()); }
    if let Some(why) = target_refusal(root, Some(&scope)) { return Err(why.into()); }
    guard(root, scope.domain(), &[&record.message])?;
    Ok(Accepted { target: Target::of(&scope), title, record })
}

fn check_new(root: &Path, turn: &TurnBinding, new: &Value, mut record: Dispatch) -> Checked<Accepted> {
    if let Some(tid) = open_todo_of(root, turn) { return Err(text(root, "use_todo", &[("id", &tid)]).into()); }
    if let Some(why) = target_refusal(root, None) { return Err(why.into()); }
    let title = clip(&redact_secrets(&util::clean(&s(&new["title"]))), TITLE_MAX_CHARS);
    if title.is_empty() { return Err(text(root, "title", &[]).into()); }
    let acceptance = task_session::clean_acceptance(&new["acceptance"]);
    if acceptance.len() < ACCEPTANCE_RANGE.0 {
        return Err(text(root, "acceptance", &[("min", &ACCEPTANCE_RANGE.0.to_string()), ("max", &ACCEPTANCE_RANGE.1.to_string())]).into());
    }
    let context = redact_secrets(s(&new["context"]).trim());
    let hint = first_str(new, &["repo", "repo_path", "repo_name"]).unwrap_or("").trim().to_string();
    let mut texts = vec![title.as_str(), record.message.as_str(), context.as_str(), hint.as_str()];
    texts.extend(acceptance.iter().map(String::as_str));
    let domain = pick_workspace(root, turn, &hint, s(&new["domain"]).trim(), &texts)?;
    guard(root, &domain, &texts)?;
    let mut topic = NewTopic { acceptance: acceptance.clone(), ..Default::default() };
    if !hint.is_empty() { (topic.repo, topic.folder) = working_dir(&projects::resolve_any_repo(root, &domain, &hint).map_err(|e| invalid(root, &e))?); }
    let wanted: Vec<String> = new["attachments"].as_array().into_iter().flatten().map(s).collect();
    // Resolved now, so a wrong name comes back to the model instead of failing the start later.
    record.inputs = task_session::chat_refs(root, &turn.session_id, &wanted)
        .and_then(|refs| task_session::resolve_inputs(root, &domain, &refs)).map_err(|e| invalid(root, &e))?;
    if !context.is_empty() { record.context = vec![context.clone()]; }
    record.new = Some(topic);
    Ok(Accepted { target: Target { domain, ..Default::default() }, title: title.clone(), record })
}

/// `(git repository, folder)`: a folder inside a repository counts as that repository, whose main checkout must not be
/// worked in; the folder then only names the part of it that is meant.
fn working_dir(repo: &projects::ProjectRepo) -> (Option<String>, Option<String>) {
    if repo.is_git { return (Some(repo.path.clone()), None); }
    let dir = Path::new(&repo.path);
    match dir.ancestors().skip(1).find(|p| p.join(".git").exists()) {
        Some(top) => (Some(top.to_string_lossy().into_owned()), dir.strip_prefix(top).ok().map(|r| r.to_string_lossy().into_owned())),
        None => (None, Some(repo.path.clone())),
    }
}

fn label(root: &Path, domain: &str) -> String {
    Todos::new(root).registry().ok().and_then(|r| r.domains.into_iter().find(|d| d.id == domain).map(|d| d.label)).unwrap_or_else(|| domain.into())
}

fn conflict(root: &Path, reg: &Domains, ids: &[&str]) -> Refused {
    let mut seen: Vec<&str> = vec![];
    for id in ids { if !seen.contains(id) { seen.push(id); } }
    let options: Vec<(String, String)> = seen.iter().map(|id| (id.to_string(), reg.domains.iter().find(|d| d.id == **id).map_or(id.to_string(), |d| d.label.clone()))).collect();
    let names = options.iter().map(|(id, l)| format!("{l} ({id})")).collect::<Vec<_>>().join(" / ");
    Refused { reason: text(root, "workspace_conflict", &[("candidates", &names)]), candidates: options.into_iter().map(|(id, label)| json!({"domain": id, "label": label})).collect() }
}

/// The workspace of a new topic, first answer wins: the focused one, the one that owns the repository, the model's,
/// the one the texts name, the default. Answers that contradict each other are the owner's to settle.
fn pick_workspace(root: &Path, turn: &TurnBinding, repo: &str, asked: &str, texts: &[&str]) -> Checked<String> {
    let err = |e: String| invalid(root, &e);
    let reg = Todos::new(root).registry().map_err(err)?;
    let focus = (turn.domain != "all").then_some(turn.domain.as_str());
    let asked = match asked {
        "" | "all" => None,
        raw => Some(reg.resolve(raw).ok_or_else(|| invalid(root, &format!("domain: {raw}")))?),
    };
    let mut owners = projects::registered_repo_domains(root, repo).map_err(err)?;
    // Not registered itself, but inside a strict workspace's directories.
    if owners.is_empty() { owners.extend(projects::strict_owner_of(root, repo).map_err(err)?); }
    let owned_by = |d: &str| owners.is_empty() || owners.iter().any(|o| o == d);
    let all = |extra: &[&str]| -> Refused {
        let mut ids: Vec<&str> = extra.to_vec();
        ids.extend(owners.iter().map(String::as_str));
        conflict(root, &reg, &ids)
    };
    if let Some(f) = focus {
        if !owned_by(f) || asked.as_deref().is_some_and(|a| a != f) {
            let mut extra = vec![f];
            extra.extend(asked.as_deref());
            return Err(all(&extra));
        }
        return Ok(f.to_string());
    }
    if let Some(a) = asked.as_deref() { return if owned_by(a) { Ok(a.to_string()) } else { Err(all(&[a])) }; }
    if let [only] = owners.as_slice() { return Ok(only.clone()); }
    let guess: Result<Option<String>> = domain_guard::infer_domain(root, texts).map(|hit| hit.map(|(d, _)| d));
    let picked = guess.map_err(err)?.unwrap_or_else(|| reg.default_domain().id.clone());
    if owned_by(&picked) { Ok(picked) } else { Err(all(&[])) }
}
