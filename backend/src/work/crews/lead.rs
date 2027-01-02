//! The lead of a crew: what its turns may dispatch for, and what they are told each time (design §4.1, §6).
use super::{of_crew, of_job, steps};
use crate::{
    base::{i18n::Locale, prompts, untrusted::line},
    data::{crews, records::{crew::{Crew, CrewTurn, MemberKind, Verdict}, dispatch::{Dispatch, State}}},
    work::dispatch_records::{MAX_AUTO_STEPS, auto_steps},
};
use std::{collections::BTreeSet, path::Path};

/// Jobs listed for the lead, newest last.
const JOBS_SHOWN: usize = 3;

/// An owner's turn in the lead's topic.
pub(crate) fn owner_turn(root: &Path, session: &str) -> Option<CrewTurn> {
    crews::of_chat(root, session).map(|c| CrewTurn { crew_id: c.id, job_id: None, auto: false, direct: false })
}
/// The turn that reports `items`, when they are steps of the crew this topic leads.
pub(crate) fn report_turn(root: &Path, session: &str, items: &[Dispatch]) -> Option<CrewTurn> {
    let step = items.iter().find_map(|d| d.crew.as_ref())?;
    let crew = crews::of_chat(root, session).filter(|c| c.id == step.crew_id)?;
    Some(CrewTurn { crew_id: crew.id, job_id: Some(step.job_id.clone()), auto: true, direct: false })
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
        let member = d.crew.as_ref().map_or("", |c| crew.name_of(&c.member_id));
        format!("{n} {member} {}", state_text(loc, d))
    }).collect();
    let back: Vec<String> = crew.members.iter().filter_map(|m| { let n = auto_steps(job.iter(), &m.id); (n > 0).then(|| format!("{} {n}/{MAX_AUTO_STEPS}", m.name)) }).collect();
    let back = if back.is_empty() { String::new() } else { prompts::tr(loc, "crew.job.back", &[("list", &back.join(", "))]) };
    let branch = super::job_dir(root, &job).ok().flatten().and_then(|d| d.branch).unwrap_or_else(|| "-".into());
    let about = job.first().map(|d| line(&d.message, 80)).unwrap_or_default();
    prompts::tr(loc, "crew.job.line", &[("id", id), ("branch", &line(&branch, 120)), ("about", &about), ("steps", &shown.join(prompts::text(loc, "repo.sep"))), ("back", &back)])
}

/// What a turn in the lead's topic is told besides its message. It goes with the message, because an engine that resumes
/// its session does not get the system text again. `external`: the engine cannot dispatch.
pub(crate) fn block(root: &Path, loc: Locale, turn: &CrewTurn, external: bool) -> String {
    let Some(crew) = crews::get(root, &turn.crew_id) else { return String::new() };
    if external { return prompts::tr(loc, "crew.external", &[("crew", &crew.name)]); }
    let members: Vec<String> = crew.members.iter().map(|m| {
        let kind = prompts::text(loc, if m.kind == MemberKind::Check { "crew.kind.check" } else { "crew.kind.build" });
        prompts::tr(loc, "crew.member.line", &[("id", &m.id), ("name", &m.name), ("kind", kind), ("duty", if m.duty.is_empty() { "-" } else { &m.duty })])
    }).collect();
    let jobs = match &turn.job_id {
        Some(id) => vec![id.clone()],
        None => {
            let (mut seen, mut ids) = (BTreeSet::new(), vec![]);
            for id in of_crew(root, &crew.chat_session).iter().rev().filter_map(|d| d.crew.as_ref()).map(|c| c.job_id.clone()) { if seen.insert(id.clone()) { ids.push(id); } }
            ids.truncate(JOBS_SHOWN);
            ids.reverse();
            ids
        }
    };
    let jobs: Vec<String> = jobs.iter().map(|id| job_line(root, loc, &crew, id)).collect();
    let brief = if crew.brief.is_empty() { String::new() } else { format!("\n{}", crew.brief) };
    prompts::render("chat_crew_lead", loc, &[
        ("crew", &crew.name), ("repo", &crew.repo), ("brief", &brief), ("members", &if members.is_empty() { prompts::text(loc, "crew.members.none").to_string() } else { members.join("\n") }),
        ("job_rule", prompts::text(loc, if turn.auto { "crew.job.fixed" } else { "crew.job.choose" })),
        ("jobs", &if jobs.is_empty() { prompts::text(loc, "crew.job.none").to_string() } else { jobs.join("\n") }),
    ])
}
