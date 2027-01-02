//! The lead of a crew: what its turns may dispatch for, and what they are told each time (design §4.1, §6).
use super::{job_dir, job_ids, job_repos, name_in, of_crew, of_job, steps};
use crate::{
    base::{i18n::Locale, prompts, untrusted::line, util::{clip, redact_secrets}},
    data::{crews, records::{crew::{Crew, CrewTurn, MemberKind, Verdict, repo_name}, dispatch::{Dispatch, State}}},
    work::dispatch_records::{MAX_AUTO_STEPS, auto_steps},
};
use std::path::Path;

/// Jobs listed for the lead.
const JOBS_SHOWN: usize = 3;

/// Of the owner's message, what the members are told.
const ASKED_MAX_CHARS: usize = 2_000;

/// An owner's turn in the lead's topic. `said`: the message, which is only stored when the turn ends.
pub(crate) fn owner_turn(root: &Path, session: &str, said: &str) -> Option<CrewTurn> {
    let asked = || Some(clip(&redact_secrets(said.trim()), ASKED_MAX_CHARS)).filter(|t| !t.is_empty());
    crews::of_chat(root, session).map(|c| CrewTurn { crew_id: c.id, asked: asked(), ..Default::default() })
}
/// The turn that reports `items`, when they are steps of the crew this topic leads.
pub(crate) fn report_turn(root: &Path, session: &str, items: &[Dispatch]) -> Option<CrewTurn> {
    let step = items.iter().find_map(|d| d.crew.as_ref())?;
    let crew = crews::of_chat(root, session).filter(|c| c.id == step.crew_id)?;
    Some(CrewTurn { crew_id: crew.id, job_id: Some(step.job_id.clone()), auto: true, ..Default::default() })
}

pub(crate) fn state_text(loc: Locale, d: &Dispatch) -> String {
    let key = match (d.state, d.crew.as_ref().and_then(|c| c.verdict)) {
        (State::Completed, Some(Verdict::Pass)) => "crew.st.pass",
        (State::Completed, Some(Verdict::Fail)) => "crew.st.fail",
        (State::Completed, Some(Verdict::Missing)) => "crew.st.missing",
        (State::Waiting | State::Queued, _) => "crew.st.waiting",
        (State::Sending | State::Running, _) => "crew.st.running",
        (st, _) => return prompts::text(loc, &format!("subagent.st.{}", st.as_str())).into(),
    };
    prompts::text(loc, key).into()
}

fn job_line(root: &Path, loc: Locale, crew: &Crew, id: &str) -> String {
    let job = of_job(root, id);
    let shown: Vec<String> = steps(&job).into_iter().map(|(n, d)| {
        format!("{n} {} {}", name_in(root, crew, d), state_text(loc, d))
    }).collect();
    let back: Vec<String> = crew.members.iter().filter_map(|m| { let n = auto_steps(job.iter(), &m.id); (n > 0).then(|| format!("{} {n}/{MAX_AUTO_STEPS}", m.name)) }).collect();
    let back = if back.is_empty() { String::new() } else { prompts::tr(loc, "crew.job.back", &[("list", &back.join(", "))]) };
    let branches: Vec<String> = job_repos(root, &job).iter().map(|repo| {
        let branch = job_dir(root, &job, repo).ok().flatten().and_then(|d| d.branch).unwrap_or_else(|| "-".into());
        format!("{}`{}`", crew.repo_label(repo).map(|n| format!("{n} ")).unwrap_or_default(), line(&branch, 120))
    }).collect();
    let branches = if branches.is_empty() { "`-`".into() } else { branches.join(", ") };
    let about = job.first().map(|d| line(&d.message, 80)).unwrap_or_default();
    prompts::tr(loc, "crew.job.line", &[("id", id), ("branches", &branches), ("about", &about), ("steps", &shown.join(prompts::text(loc, "repo.sep"))), ("back", &back)])
}

/// The newest `count` jobs of the crew, newest last.
pub(crate) fn job_lines(root: &Path, loc: Locale, crew: &Crew, count: usize) -> Vec<String> {
    let all = of_crew(root, &crew.chat_session);
    job_ids(&all).into_iter().take(count).collect::<Vec<_>>().into_iter().rev().map(|id| job_line(root, loc, crew, id)).collect()
}

/// What a member of this kind does.
pub(crate) fn kind_text(loc: Locale, kind: MemberKind) -> &'static str { prompts::text(loc, &format!("crew.kind.{}", kind.as_str())) }

/// The repositories of the crew: the path of its only one, or the name and path of each.
pub(crate) fn repo_text(loc: Locale, crew: &Crew) -> String {
    if crew.other_repos.is_empty() { return format!("`{}`", crew.repo); }
    crew.repos().map(|r| prompts::tr(loc, "crew.repo.named", &[("name", repo_name(r)), ("path", r)])).collect::<Vec<_>>().join(prompts::text(loc, "crew.repo.sep"))
}
/// `key` for a crew with several repositories; empty for the others, which read nothing about it.
pub(crate) fn several(loc: Locale, crew: &Crew, key: &str) -> &'static str { if crew.other_repos.is_empty() { "" } else { prompts::text(loc, key) } }

/// The members with what each is responsible for.
pub(crate) fn member_lines(loc: Locale, crew: &Crew) -> String {
    if crew.members.is_empty() { return prompts::text(loc, "crew.members.none").into(); }
    crew.members.iter().map(|m| {
        prompts::tr(loc, "crew.member.line", &[("id", &m.id), ("name", &m.name), ("kind", kind_text(loc, m.kind)), ("duty", if m.duty.is_empty() { "-" } else { &m.duty })])
    }).collect::<Vec<_>>().join("\n")
}

/// What a turn in the lead's topic is told besides its message. It goes with the message, because an engine that resumes
/// its session does not get the system text again. `external`: the engine cannot dispatch.
pub(crate) fn block(root: &Path, loc: Locale, turn: &CrewTurn, external: bool) -> String {
    let Some(crew) = crews::get(root, &turn.crew_id) else { return String::new() };
    if external { return prompts::tr(loc, "crew.external", &[("crew", &crew.name)]); }
    let jobs = match &turn.job_id {
        Some(id) => vec![job_line(root, loc, &crew, id)],
        None => job_lines(root, loc, &crew, JOBS_SHOWN),
    };
    let brief = if crew.brief.is_empty() { String::new() } else { format!("\n{}", crew.brief) };
    prompts::render("chat_crew_lead", loc, &[
        ("crew", &crew.name), ("repos", &repo_text(loc, &crew)), ("repo_rule", several(loc, &crew, "crew.job.repos")), ("brief", &brief), ("members", &member_lines(loc, &crew)),
        ("job_rule", prompts::text(loc, if turn.auto { "crew.job.fixed" } else { "crew.job.choose" })),
        ("jobs", &if jobs.is_empty() { prompts::text(loc, "crew.job.none").to_string() } else { jobs.join("\n") }),
    ])
}
