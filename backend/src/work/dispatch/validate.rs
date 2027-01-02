//! What Ask Zeno may dispatch, and where a new topic goes (design §7.2, §7.3). There is no approval step behind this:
//! whatever is not refused here runs.
use super::store;
pub(super) use crate::work::dispatch_records::refused as text;
use crate::{
    base::{config::Domains, util::{self, Result, clip, first_str, redact_secrets, s}},
    data::{
        chat_turns::TurnBinding, crews as crew_config, projects, records::{crew::{Crew, CrewStep, CrewTurn, MemberKind}, dispatch::{Dispatch, NewTopic, State, Target}, scope::Scope},
        session_store::dispatch::Records, todos::{Todo, Todos},
    },
    engines::task_session,
    work::{crews, domain_pick, sessions::dispatched::{invalid_text, target_refusal}},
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

fn invalid(root: &Path, error: &str) -> Refused { invalid_text(root, error).into() }

pub(super) fn todo_title(todo: &Todo) -> String { clip(&util::clean(&todo.text.replace("**", "")), TITLE_MAX_CHARS) }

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

pub(super) fn check(root: &Path, turn: &TurnBinding, item: &Value) -> Checked<Accepted> {
    let id = |key: &str| Some(s(&item[key]).trim().to_string()).filter(|v| !v.is_empty());
    let (todo_id, topic_id, new) = (id("todo_id"), id("topic_id"), item.get("new").filter(|v| v.is_object()));
    if let Some(member) = id("member") {
        let Some(crew) = &turn.crew else { return Err(text(root, "not_lead", &[]).into()) };
        if todo_id.is_some() || topic_id.is_some() || new.is_some() { return Err(text(root, "one_member", &[]).into()); }
        return check_member(root, turn, crew, &member, item);
    }
    // Nobody reads along in a report turn: it only reaches the crew.
    if turn.crew.as_ref().is_some_and(|c| c.auto) { return Err(text(root, "member_only", &[]).into()); }
    if [todo_id.is_some(), topic_id.is_some(), new.is_some()].iter().filter(|x| **x).count() != 1 { return Err(text(root, "one_target", &[]).into()); }
    let record = Dispatch { message: message_of(root, item)?, plan_only: item["plan_only"] == true, state: State::Waiting, ..Default::default() };
    if let Some(new) = new { return check_new(root, turn, new, record); }

    let (scope, title) = if let Some(tid) = todo_id {
        let (domain, todo) = find_todo(root, &tid)?;
        (Scope::todo(&domain, &tid), todo_title(&todo))
    } else {
        let child = topic_id.and_then(|id| store::child(root, &id)).filter(|c| c.parent_chat == turn.session_id)
            .ok_or_else(|| Refused::from(text(root, "topic_missing", &[])))?;
        if let Some((_, m)) = crew_config::of_child(root, &child.id) { return Err(text(root, "use_member", &[("id", &m.id)]).into()); }
        // Its first message has not started, or never could: there is no session to talk to.
        let scope = child.target.scope().ok_or_else(|| Refused::from(text(root, "no_session", &[])))?;
        (scope, child.title)
    };
    if let Some(why) = target_refusal(root, Some(&scope)) { return Err(why.into()); }
    Ok(Accepted { target: Target::of(&scope), title, record })
}

fn acceptance_of(root: &Path, raw: &Value, key: &str) -> Checked<Vec<String>> {
    let list = task_session::clean_acceptance(raw);
    if list.len() >= ACCEPTANCE_RANGE.0 { return Ok(list); }
    Err(text(root, key, &[("min", &ACCEPTANCE_RANGE.0.to_string()), ("max", &ACCEPTANCE_RANGE.1.to_string())]).into())
}

/// The repository of a step: the one named, the one this member last had in the job, or the crew's only one.
fn repo_for(root: &Path, crew: &Crew, job: &[Dispatch], member: &str, named: &str) -> Checked<String> {
    let refuse = |key: &str| Err(text(root, key, &[("id", &clip(named, 100)), ("repos", &crew.repo_names())]).into());
    if !named.is_empty() { return crew.find_repo(named).map(str::to_string).map_or_else(|| refuse("repo_missing"), Ok); }
    let last = crews::steps(job).into_values().rev().filter(|d| d.crew.as_ref().is_some_and(|c| c.member_id == member)).map(|d| crews::repo_of(root, d)).find(|r| crew.repos().any(|own| own == r));
    match last {
        Some(repo) => Ok(repo),
        None if crew.other_repos.is_empty() => Ok(crew.repo.clone()),
        None => refuse("repo_needed"),
    }
}

/// A step for a member of the crew the topic leads. Everything one turn sends belongs to one job: the one being
/// reported, the one the owner goes on with (`job_id`), or a new one.
fn check_member(root: &Path, turn: &TurnBinding, lead: &CrewTurn, member: &str, item: &Value) -> Checked<Accepted> {
    let crew = crew_config::get(root, &lead.crew_id).filter(|c| c.chat_session == turn.session_id).ok_or_else(|| Refused::from(text(root, "not_lead", &[])))?;
    let Some(m) = crew.member(member) else {
        let ids = crew.members.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(" / ");
        return Err(text(root, "member_missing", &[("id", member), ("members", &ids)]).into());
    };
    let message = message_of(root, item)?;
    let acceptance = acceptance_of(root, &item["acceptance"], "member_acceptance")?;
    let sent = store::records(root, Records::Batch(&turn.session_id, &turn.run_id)).into_iter().find_map(|d| d.crew).map(|c| c.job_id);
    let asked = Some(s(&item["job_id"]).trim().to_string()).filter(|j| !j.is_empty());
    let job_id = match (&lead.job_id, sent, asked) {
        (Some(fixed), ..) => fixed.clone(),
        (None, Some(sent), asked) => if asked.is_none_or(|a| a == sent) { sent } else { return Err(text(root, "one_job", &[("id", &sent)]).into()) },
        (None, None, Some(asked)) => asked,
        (None, None, None) => format!("j_{}", util::sha256(format!("{}|{}", turn.session_id, turn.run_id), 12)),
    };
    let job = crews::of_job(root, &job_id);
    let is_new = lead.job_id.is_none() && item["job_id"].as_str().is_none_or(|j| j.trim().is_empty());
    if !is_new && job.is_empty() || job.iter().any(|d| d.crew.as_ref().is_some_and(|c| c.crew_id != crew.id)) {
        return Err(text(root, "job_missing", &[("id", &job_id)]).into());
    }
    let repo = repo_for(root, &crew, &job, &m.id, s(&item["repo"]).trim())?;
    let own = |t: &str| crews::in_own_copy(&crew, &repo, t);
    crews::job_dir(root, &job, &repo).map_err(Refused::from)?;
    let session = crews::member_session(root, &job, &m.id, &repo, "").map(|pid| Scope::session(&crew.workspace, &pid));
    if let Some(why) = target_refusal(root, session.as_ref()) { return Err(why.into()); }
    Ok(Accepted {
        target: Target { domain: crew.workspace.clone(), ..Default::default() }, title: m.name.clone(),
        record: Dispatch {
            // Who changes nothing has nothing to plan.
            message: own(&message), plan_only: item["plan_only"] == true && m.kind == MemberKind::Build, state: State::Waiting, child_id: m.child_id.clone(),
            new: Some(NewTopic { repo: Some(repo.clone()), acceptance: acceptance.iter().map(|a| own(a)).collect(), ..Default::default() }),
            crew: Some(CrewStep {
                crew_id: crew.id.clone(), member_id: m.id.clone(), job_id, auto: lead.auto, direct: lead.direct, asked: lead.asked.clone(),
                check: m.kind == MemberKind::Check, look: m.kind == MemberKind::Look, ..Default::default()
            }),
            ..Default::default()
        },
    })
}

fn check_new(root: &Path, turn: &TurnBinding, new: &Value, mut record: Dispatch) -> Checked<Accepted> {
    if let Some(tid) = open_todo_of(root, turn) { return Err(text(root, "use_todo", &[("id", &tid)]).into()); }
    if let Some(why) = target_refusal(root, None) { return Err(why.into()); }
    let title = clip(&redact_secrets(&util::clean(&s(&new["title"]))), TITLE_MAX_CHARS);
    if title.is_empty() { return Err(text(root, "title", &[]).into()); }
    let acceptance = acceptance_of(root, &new["acceptance"], "acceptance")?;
    let context = redact_secrets(s(&new["context"]).trim());
    let hint = first_str(new, &["repo", "repo_path", "repo_name"]).unwrap_or("").trim().to_string();
    let mut texts = vec![title.as_str(), record.message.as_str(), context.as_str(), hint.as_str()];
    texts.extend(acceptance.iter().map(String::as_str));
    let domain = pick_workspace(root, turn, &hint, s(&new["domain"]).trim(), &texts)?;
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

fn conflict(root: &Path, reg: &Domains, ids: &[String]) -> Refused {
    let options: Vec<(&String, String)> = ids.iter().map(|id| (id, reg.domains.iter().find(|d| d.id == *id).map_or(id.clone(), |d| d.label.clone()))).collect();
    let names = options.iter().map(|(id, l)| format!("{l} ({id})")).collect::<Vec<_>>().join(" / ");
    Refused { reason: text(root, "workspace_conflict", &[("candidates", &names)]), candidates: options.into_iter().map(|(id, label)| json!({"domain": id, "label": label})).collect() }
}

/// The workspace of a new topic, first answer wins: the model's, the one that owns the repository, the one the
/// conversation belongs to, the one the texts name, the default. A repository several workspaces list is the owner's to
/// settle when none of the later answers is one of them.
fn pick_workspace(root: &Path, turn: &TurnBinding, repo: &str, asked: &str, texts: &[&str]) -> Checked<String> {
    let err = |e: String| invalid(root, &e);
    let reg = Todos::new(root).registry().map_err(err)?;
    let focus = (turn.domain != "all").then_some(turn.domain.as_str());
    let asked = match asked {
        "" | "all" => None,
        raw => Some(reg.resolve(raw).ok_or_else(|| invalid(root, &format!("domain: {raw}")))?),
    };
    let mut owners = projects::registered_repo_domains(root, repo).map_err(err)?;
    // Not registered itself, but inside a workspace's directories.
    if owners.is_empty() { owners = projects::owners_of(root, repo).map_err(err)?; }
    if let Some(a) = asked { return Ok(a); }
    if let [only] = owners.as_slice() { return Ok(only.clone()); }
    let owned_by = |d: &str| owners.is_empty() || owners.iter().any(|o| o == d);
    if let Some(f) = focus.filter(|f| owned_by(f)) { return Ok(f.to_string()); }
    let guess: Result<Option<String>> = domain_pick::by_terms(root, texts).map(|hit| hit.map(|(d, _)| d));
    let picked = guess.map_err(err)?.unwrap_or_else(|| reg.default_domain().id.clone());
    if owned_by(&picked) { Ok(picked) } else { Err(conflict(root, &reg, &owners)) }
}
