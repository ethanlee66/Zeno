//! What the members of a crew learn from a job (`docs/design/crews.md` §4.5). Once the job is at rest, one model call
//! reads what its steps said and keeps what a member can use again in other jobs (`crate::data::crews::notes`). Nobody
//! confirms it, so the checks here are strict; the owner sees the notes in the member's profile and can delete them.
use super::crew_talk::{TIMEOUT_SECONDS, answer};
use crate::{
    base::{events, prompts, untrusted, util::{self, Result, clip_middle, redact_secrets, s}},
    data::{crews::{self, notes::{self, Note, TEXT_MAX_CHARS}}, records::{crew::Crew, dispatch::Dispatch}},
    knowledge::memory::{dream::habits::loosens_release, near_duplicate},
    work::{crews as work, dispatch_records as store},
};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

/// New texts one job may give a member.
const NEW_PER_MEMBER: usize = 3;
const RESULT_MAX_CHARS: usize = 2_000;
const TOLD_MAX_CHARS: usize = 600;
/// Of the owner's messages about the job, the newest ones.
const SAID: usize = 6;

/// The steps of `items` were reported: when that was the last of their job, the members learn from it. In the
/// background; what goes wrong is only logged.
pub(super) fn learn_async(root: &Path, items: &[Dispatch]) {
    let Some(job) = due(root, items) else { return };
    // Tests call `learn` themselves: their model has an answer for every call they expect.
    if cfg!(test) { return; }
    let root = root.to_path_buf();
    std::thread::spawn(move || if let Err(e) = learn(&root, &job) { events::log_error(&root, &format!("Nothing learned from a crew's job (job={job}): {}", events::redact(&e, 160))); });
}

/// The job of these steps, when it is at rest. A report that sent work again left steps waiting.
pub(super) fn due(root: &Path, items: &[Dispatch]) -> Option<String> {
    let job = items.iter().find_map(|d| d.crew.as_ref())?.job_id.clone();
    work::at_rest(root, &work::of_job(root, &job)).then_some(job)
}

/// Reads the steps of `job` that were not read before. They count as read from now on, whatever comes of the call.
pub(super) fn learn(root: &Path, job: &str) -> Result<()> {
    let all = work::of_job(root, job);
    let new: Vec<Dispatch> = all.iter().filter(|d| d.state.ended()).filter_map(|d| store::update(root, &d.id, |d| {
        d.crew.as_mut().is_some_and(|c| !std::mem::replace(&mut c.noted, true))
    })).filter(|d| d.result.as_deref().is_some_and(|t| !t.trim().is_empty())).collect();
    let Some(crew) = new.first().and_then(|d| crews::get(root, &d.crew.as_ref()?.crew_id)) else { return Ok(()) };
    let doc = answer(root, "crew_notes", &crew.workspace, &prompt(root, &crew, &all, &new), TIMEOUT_SECONDS)?;
    take(root, &crew.id, doc["changes"].as_array().ok_or("invalid_json")?)
}

fn prompt(root: &Path, crew: &Crew, job: &[Dispatch], new: &[Dispatch]) -> String {
    let loc = crate::base::runtime::locale(root);
    let none = |t: String| if t.is_empty() { prompts::text(loc, "subagent.no_files").to_string() } else { t };
    let told = |t: &str| untrusted::line(&redact_secrets(t), TOLD_MAX_CHARS);
    let (mut members, mut known, mut removed) = (vec![], vec![], vec![]);
    for m in &crew.members {
        members.push(prompts::tr(loc, "crew.member.line", &[("id", &m.id), ("name", &m.name), ("kind", work::lead::kind_text(loc, m.kind)), ("duty", &none(told(&m.duty)))]));
        let all = notes::read(root, &crew.id, &m.id);
        known.extend(all.notes.iter().map(|n| format!("- `{}` `{}` {}", m.id, n.id, told(&n.text))));
        removed.extend(all.removed.iter().map(|t| format!("- `{}` {}", m.id, told(t))));
    }
    let said: Vec<String> = work::owner_said(job).iter().map(|t| work::with_names(crew, t)).collect();
    let said: Vec<String> = said[said.len().saturating_sub(SAID)..].iter().map(|t| format!("- {}", told(t))).collect();
    let steps: Vec<String> = new.iter().filter_map(|d| {
        let c = d.crew.as_ref()?;
        let result = clip_middle(redact_secrets(d.result.as_deref()?).trim(), RESULT_MAX_CHARS);
        Some(prompts::tr(loc, "crew.notes.step", &[
            ("n", &c.step.to_string()), ("id", &c.member_id), ("name", &work::name_in(root, crew, d)), ("state", &work::lead::state_text(loc, d)),
            ("back", if c.auto { prompts::text(loc, "crew.notes.back") } else { "" }), ("message", &told(&d.message)), ("result", &untrusted::text(&result)),
        ]))
    }).collect();
    prompts::render("chat_crew_notes", loc, &[
        ("crew", &crew.name), ("members", &members.join("\n")), ("brief", &none(told(&crew.brief))), ("said", &none(said.join("\n"))),
        ("begin", untrusted::BEGIN), ("end", untrusted::END), ("notes", &none(known.join("\n"))), ("removed", &none(removed.join("\n"))), ("steps", &steps.join("\n\n")),
        ("repo_rule", work::lead::several(loc, crew, "crew.notes.repo")),
    ])
}

/// A lesson as it is kept; `None` when it may not be.
fn checked(crew: &Crew, raw: &str) -> Option<String> {
    let text = util::clean(&work::with_names(crew, &redact_secrets(raw)));
    (!text.is_empty() && text.chars().count() <= TEXT_MAX_CHARS && !loosens_release(&text)).then_some(text)
}

/// Keeps what the model answered, as far as it passes. Written over the notes as they are now: the owner may have
/// deleted one, or removed the member, while the model was reading.
pub(super) fn take(root: &Path, crew: &str, changes: &[Value]) -> Result<()> {
    let _config = crews::lock(root)?;
    let Some(crew) = crews::get(root, crew) else { return Ok(()) };
    let mut given: HashMap<&str, usize> = HashMap::new();
    for change in changes {
        let Some(m) = change["member"].as_str().and_then(|id| crew.member(id.trim())) else { continue };
        let mut all = notes::read(root, &crew.id, &m.id);
        let named = |key: &str| all.notes.iter().position(|n| Some(n.id.as_str()) == change[key].as_str().map(str::trim));
        if let Some(text) = checked(&crew, &s(&change["text"])) {
            let (old, n) = (named("replaces"), given.entry(&m.id).or_default());
            let has = all.notes.iter().enumerate().filter(|(i, _)| Some(*i) != old).map(|(_, n)| n.text.as_str()).chain(all.removed.iter().map(String::as_str)).any(|t| near_duplicate(t, &text));
            if has || *n == NEW_PER_MEMBER { continue; }
            *n += 1;
            if let Some(i) = old { all.notes.remove(i); }
            all.notes.push(Note::new(&text));
        } else if let Some(i) = named("remove") {
            all.notes.remove(i);
        } else {
            continue;
        }
        notes::write(root, &crew.id, &m.id, all)?;
    }
    events::log(root, &format!("Crew's job read for lessons (crew={}, changes={}, new={})", crew.id, changes.len(), given.values().sum::<usize>()));
    Ok(())
}
