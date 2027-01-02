//! The crews of `config/crews.json` (`docs/design/crews.md` §3): read, checked and written. What their members do is in
//! `crate::work::crews`. Writers hold `config.lock`.
use crate::{
    base::{events, http::{Http, error_tr}, util::{self, Lock, Result, clean, iso_now, redact_secrets, s}},
    data::{
        projects, records::{chat::ChatSession, crew::{Crew, Member, MemberKind, repo_name, same_name}}, session_store::{self, chat as store_chat}, todos::Todos,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

pub mod handover;
mod looks;
pub mod notes;
pub mod talk;

pub const FILE: &str = "config/crews.json";
const NAME_MAX_CHARS: usize = 20;
const DUTY_MAX_CHARS: usize = 2_000;
const BRIEF_MAX_CHARS: usize = 2_000;
const LOGO_MAX_CHARS: usize = 8_000;
const MAX_MEMBERS: usize = 8;
const MAX_REPOS: usize = 8;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File { crews: Vec<Crew> }

fn read(root: &Path) -> Result<Vec<Crew>> { Ok(util::read_typed::<File>(&root.join(FILE))?.unwrap_or_default().crews) }

fn write(root: &Path, crews: Vec<Crew>) -> Result<()> { util::write_typed(&root.join(FILE), &File { crews }) }

fn backup(root: &Path) -> Result<()> {
    let path = root.join(FILE);
    if path.is_file() { util::backup(root, "crews", &util::read(&path)?)?; }
    Ok(())
}

/// Every crew; none when the file cannot be read.
pub fn list(root: &Path) -> Vec<Crew> {
    read(root).unwrap_or_else(|e| { events::log_error(root, &format!("{FILE} not read: {}", events::redact(&e, 200))); vec![] })
}
pub fn get(root: &Path, id: &str) -> Option<Crew> { list(root).into_iter().find(|c| c.id == id) }
/// The text for a crew that was deleted or a member that was removed, as opposed to a file that cannot be read.
pub(crate) fn gone(root: &Path, id: &str, member: &str) -> Option<&'static str> {
    match read(root).ok()?.iter().find(|c| c.id == id) {
        None => Some("crew.blocked.deleted"),
        Some(c) => c.member(member).is_none().then_some("crew.blocked.removed"),
    }
}
/// The crew this chat topic leads.
pub fn of_chat(root: &Path, session: &str) -> Option<Crew> { list(root).into_iter().find(|c| !session.is_empty() && c.chat_session == session) }
/// The crew and member this child topic belongs to.
pub fn of_child(root: &Path, child: &str) -> Option<(Crew, Member)> {
    list(root).into_iter().find_map(|c| { let m = c.members.iter().find(|m| !child.is_empty() && m.child_id == child)?.clone(); Some((c, m)) })
}

/// Held while a member gets work, so that it only ever gets one child topic.
pub(crate) fn lock(root: &Path) -> Result<Lock> { Lock::acquire(root, "config.lock") }

/// Notes a member's child topic; the caller holds [`lock`].
pub(crate) fn set_child(root: &Path, crew: &str, member: &str, child: &str) -> Result<()> {
    let mut crews = read(root)?;
    let Some(m) = crews.iter_mut().find(|c| c.id == crew).and_then(|c| c.members.iter_mut().find(|m| m.id == member)) else { return Ok(()) };
    if m.child_id == child { return Ok(()); }
    m.child_id = child.into();
    write(root, crews)
}

/// Ids end up in file names.
fn valid_id(id: &str) -> bool { util::is_match(r"^[a-z0-9][a-z0-9_-]{0,31}$", id) }

fn free_id(crews: &[Crew], repo: &str) -> String {
    let slug: String = repo.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>()
        .split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(24).collect();
    let base = Some(slug.trim_matches('-').to_string()).filter(|b| valid_id(b)).unwrap_or_else(|| "crew".into());
    std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}"))).find(|id| crews.iter().all(|c| c.id != *id)).unwrap()
}

fn short(v: &Value, max: usize) -> Option<String> { Some(redact_secrets(&clean(&s(v)))).filter(|t| t.chars().count() <= max) }

fn long(v: &Value, max: usize) -> Option<String> { Some(redact_secrets(s(v).trim())).filter(|t| t.chars().count() <= max) }

/// The members as asked for; `Err`: the i18n key of what is wrong. Their child topics come from `old`, never from the
/// request.
fn members_of(raw: &[Value], old: &[Member]) -> std::result::Result<Vec<Member>, &'static str> {
    if raw.len() > MAX_MEMBERS { return Err("crew_members"); }
    let (mut out, mut seen) = (vec![], HashSet::new());
    for m in raw {
        let id = s(&m["id"]).trim().to_string();
        let Some(kind) = (match s(&m["kind"]).as_str() { "" => Some(MemberKind::Build), kind => MemberKind::parse(kind) }) else { return Err("crew_member") };
        let (name, duty, logo) = (short(&m["name"], NAME_MAX_CHARS), long(&m["duty"], DUTY_MAX_CHARS), short(&m["logo"], LOGO_MAX_CHARS));
        let (Some(name), Some(duty), Some(logo)) = (name.filter(|n| !n.is_empty()), duty, logo) else { return Err("crew_member") };
        if !valid_id(&id) || !seen.insert(id.clone()) { return Err("crew_member"); }
        let child_id = old.iter().find(|o| o.id == id).map(|o| o.child_id.clone()).unwrap_or_default();
        out.push(Member { id, name, kind, duty, logo, child_id });
    }
    Ok(out)
}

/// The other repositories of `crew` as asked for: registered ones of its own workspace, and every repository of a crew
/// has a name of its own. What it has already stays, registered or not. `Err`: the one that cannot be added.
fn other_repos(root: &Path, crew: &Crew, raw: &[Value]) -> std::result::Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for hint in raw.iter().map(|v| s(v).trim().to_string()) {
        let path = if crew.other_repos.contains(&hint) { Some(hint.clone()) } else {
            projects::resolve_allowed_repo(root, &crew.workspace, &hint).ok().filter(|r| r.is_git).map(|r| r.path)
        };
        let taken = |p: &str| std::iter::once(&crew.repo).chain(&out).any(|r| r == p || same_name(repo_name(r), repo_name(p)));
        match path { Some(p) if !taken(&p) && out.len() + 2 <= MAX_REPOS => out.push(p), _ => return Err(hint) }
    }
    Ok(out)
}

/// The names of the repositories that could be added to `crew`.
fn addable(root: &Path, crew: &Crew) -> String {
    let names: Vec<String> = projects::list_for_domain(root, &crew.workspace).unwrap_or_default().into_iter()
        .filter(|r| r.is_git && r.exists && !crew.repos().any(|own| own == r.path || same_name(repo_name(own), repo_name(&r.path)))).map(|r| r.name).collect();
    if names.is_empty() || crew.other_repos.len() + 1 >= MAX_REPOS { "-".into() } else { names.join(" / ") }
}

/// Creates a crew `{name?, workspace?, repo, other_repos?, logo?, brief?, members?}`, with the lead's chat topic, or
/// changes one (`{id, name?, logo?, brief?, other_repos?, members?}`: what is not given stays; the main repository of a
/// crew is fixed, the others are given as the whole list).
pub(crate) fn save(root: &Path, body: &Value) -> Result<std::result::Result<Crew, Http>> {
    let _config = lock(root)?;
    save_locked(root, body)
}

/// Changes only what `patch` names: `{name?, logo?, brief?, other_repos?, add_repos?: [name or path],
/// members?: [{id?, name?, duty?, kind?, logo?}], remove?: [id]}`. A member without an id is a new one. Returns
/// the crew and the ids of the new members.
pub(crate) fn amend(root: &Path, id: &str, patch: &Value) -> Result<std::result::Result<(Crew, Vec<String>), Http>> {
    let _config = lock(root)?;
    amend_locked(root, id, patch)
}

/// [`amend`] with what `was` was taught. `false`: its duty changed since it was read, and nothing is changed.
pub(crate) fn teach(root: &Path, id: &str, was: &Member, patch: &Value) -> Result<bool> {
    let _config = lock(root)?;
    let now = read(root)?.into_iter().find(|c| c.id == id).and_then(|c| c.member(&was.id).cloned());
    if now.is_some_and(|m| m.duty != was.duty || m.kind != was.kind) { return Ok(false); }
    amend_locked(root, id, patch)?.map(|_| true).map_err(|(_, body)| s(&body["error"]))
}

fn amend_locked(root: &Path, id: &str, patch: &Value) -> Result<std::result::Result<(Crew, Vec<String>), Http>> {
    let Some(crew) = read(root)?.into_iter().find(|c| c.id == id) else { return Ok(Err(error_tr(root, 404, "crew_not_found", &[]))) };
    let (mut members, mut added) = (crew.members.clone(), vec![]);
    for m in patch["members"].as_array().into_iter().flatten() {
        let wanted = s(&m["id"]).trim().to_string();
        let at = match members.iter().position(|x| x.id == wanted) {
            Some(at) => at,
            None if !wanted.is_empty() => return Ok(Err(error_tr(root, 400, "crew_member_missing", &[("id", &util::clip(&wanted, 40))]))),
            None => {
                // Never one that was used before: the work of a removed member is kept under its id.
                let id = format!("m-{}", util::sha256(format!("{id}|{}|{}|{}", iso_now(), members.len(), crate::data::mcp_binding::new_run_token()?), 8));
                added.push(id.clone());
                members.push(Member { id, ..Default::default() });
                members.len() - 1
            }
        };
        let (new, text) = (&mut members[at], |key: &str| m[key].as_str().map(str::to_string));
        if let Some(name) = text("name") { new.name = name; }
        if let Some(duty) = text("duty") { new.duty = duty; }
        if let Some(logo) = text("logo") { new.logo = logo; }
        if let Some(kind) = m["kind"].as_str().and_then(MemberKind::parse) { new.kind = kind; }
    }
    members.retain(|m| !patch["remove"].as_array().into_iter().flatten().any(|gone| *gone == m.id.as_str()));
    let mut body = json!({"id": id, "members": members});
    for key in ["name", "logo", "brief"] { if patch[key].is_string() { body[key] = patch[key].clone(); } }
    if patch["other_repos"].is_array() { body["other_repos"] = patch["other_repos"].clone(); }
    if let Some(more) = patch["add_repos"].as_array().filter(|a| !a.is_empty()) { body["other_repos"] = json!(crew.other_repos.iter().map(|r| json!(r)).chain(more.iter().cloned()).collect::<Vec<_>>()); }
    Ok(save_locked(root, &body)?.map(|crew| (crew, added)))
}

fn save_locked(root: &Path, body: &Value) -> Result<std::result::Result<Crew, Http>> {
    let refuse = |key: &str| Ok(Err(error_tr(root, 400, key, &[])));
    let mut crews = read(root)?;
    let id = s(&body["id"]).trim().to_string();
    let at = crews.iter().position(|c| c.id == id);
    let mut crew = match at {
        Some(at) => crews[at].clone(),
        None if !id.is_empty() => return Ok(Err(error_tr(root, 404, "crew_not_found", &[]))),
        None => {
            let hint = s(&body["repo"]).trim().to_string();
            let reg = Todos::new(root).registry()?;
            let found = match s(&body["workspace"]).trim() {
                "" => projects::resolve_registered_repo(root, &reg.default_domain().id, &hint),
                raw => match reg.resolve(raw) { Some(d) => projects::resolve_allowed_repo(root, &d, &hint).map(|r| (d, r)), None => return refuse("crew_repo") },
            };
            let Ok((workspace, repo)) = found else { return refuse("crew_repo") };
            if hint.is_empty() || !repo.is_git { return refuse("crew_repo"); }
            let chat_session = format!("s_{}", util::sha256(format!("crew|{}|{}|{}", repo.path, iso_now(), crate::data::mcp_binding::new_run_token()?), 12));
            Crew { id: free_id(&crews, &repo.name), name: clean(&repo.name).chars().take(NAME_MAX_CHARS).collect(), workspace, repo: repo.path, chat_session, ..Default::default() }
        }
    };
    if !body["name"].is_null() {
        match short(&body["name"], NAME_MAX_CHARS).filter(|n| !n.is_empty()) { Some(n) => crew.name = n, None => return refuse("crew_name") }
    }
    if !body["brief"].is_null() {
        match long(&body["brief"], BRIEF_MAX_CHARS) { Some(b) => crew.brief = b, None => return refuse("crew_brief") }
    }
    if !body["logo"].is_null() { match short(&body["logo"], LOGO_MAX_CHARS) { Some(l) => crew.logo = l, None => return refuse("crew_member") } }
    if let Some(raw) = body["other_repos"].as_array() {
        match other_repos(root, &crew, raw) {
            Ok(repos) => crew.other_repos = repos,
            Err(name) => return Ok(Err(error_tr(root, 400, "crew_repos", &[("name", &util::clip(&name, 200)), ("max", &MAX_REPOS.to_string()), ("names", &addable(root, &crew))]))),
        }
    }
    if let Some(raw) = body["members"].as_array() {
        match members_of(raw, &crew.members) { Ok(m) => crew.members = m, Err(key) => return refuse(key) }
    }
    looks::fill(&mut crew, &crews);
    // The topic first: a crew never points at a session that is not there.
    title_lead(root, &crew, at.map(|at| crews[at].name.as_str()))?;
    backup(root)?;
    let before = at.map(|at| std::mem::replace(&mut crews[at], crew.clone()));
    if before.is_none() { crews.push(crew.clone()); }
    write(root, crews)?;
    for gone in before.iter().flat_map(|c| &c.members).filter(|m| crew.member(&m.id).is_none()) {
        talk::forget(root, &crew.id, Some(&gone.id));
        notes::forget(root, &crew.id, &gone.id);
    }
    Ok(Ok(crew))
}

/// Creates the lead's topic (`old`: none yet), or renames it with the crew unless the owner gave it a title of its own.
fn title_lead(root: &Path, crew: &Crew, old: Option<&str>) -> Result<()> {
    session_store::write(root, |c| {
        let now = iso_now();
        let sess = match store_chat::header_on(c, &crew.chat_session)? {
            Some(s) if old != Some(s.title.as_str()) || s.title == crew.name => return Ok(()),
            Some(s) => ChatSession { title: crew.name.clone(), ..s },
            None => ChatSession { id: crew.chat_session.clone(), domain: crew.workspace.clone(), title: crew.name.clone(), created_at: now.clone(), updated_at: now, ..Default::default() },
        };
        store_chat::save_on(c, &sess, &[])
    })
}

/// Drops the crews `gone` picks; the file is backed up first. Their topics stay, as ordinary ones.
fn remove(root: &Path, gone: impl Fn(&Crew) -> bool) -> Result<bool> {
    if !root.join(FILE).is_file() { return Ok(false); }
    let _config = lock(root)?;
    let mut crews = read(root)?;
    let ids: Vec<String> = crews.extract_if(.., |c| gone(c)).map(|c| c.id).collect();
    if ids.is_empty() { return Ok(false); }
    backup(root)?;
    write(root, crews)?;
    for id in ids { talk::forget(root, &id, None); }
    Ok(true)
}

/// `POST /api/crews/delete {id}`
pub fn delete_api(root: &Path, body: &Value) -> Result<Http> {
    let id = s(&body["id"]).trim().to_string();
    Ok(if remove(root, |c| c.id == id)? { (200, json!({"ok": true, "id": id})) } else { error_tr(root, 404, "crew_not_found", &[]) })
}

/// The chat topic was deleted: a crew without its lead is none.
pub fn on_topic_deleted(root: &Path, session: &str) {
    if let Err(e) = remove(root, |c| c.chat_session == session) { events::log_error(root, &format!("Crew of a deleted topic not removed (session={session}): {}", events::redact(&e, 200))); }
}
