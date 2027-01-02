//! What a member of a crew is told (`docs/design/crews.md` §4.4): its place in the crew, the crew's rules, the owner's own
//! words, the rules of the repository, what it learned in earlier jobs, and what the steps before it handed over.
use super::{in_own_copy, job_dir, job_repos, lead, member_session, name_in, of_job, repo_of, steps};
use crate::{
    base::{i18n::Locale, prompts, untrusted, util::{clip, clip_middle, redact_secrets}},
    data::{crews, git_tools, records::{crew::{Crew, CrewStep, repo_name}, dispatch::Dispatch}},
    work::dispatch_records as store,
};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

/// A result is at most 4,000 characters; the newest one is handed over whole, older ones up to this.
const OLDER_RESULT_MAX_CHARS: usize = 1_500;
const HANDOFF_MAX_CHARS: usize = 8_000;
/// Where a repository keeps its rules for agents.
const RULE_FILES: [&str; 4] = ["AGENTS.md", "CLAUDE.md", "CLAUDE.local.md", "GEMINI.md"];
const RULE_FILE_MAX_CHARS: usize = 4_000;
const RULES_MAX_CHARS: usize = 6_000;

/// What the steps before `d` in the job handed over, oldest first; data for the next one, not instructions. A member
/// that goes on in its session knows what came before its own last step.
fn handoff(root: &Path, d: &Dispatch) -> Vec<String> {
    let Some(step) = &d.crew else { return vec![] };
    let (loc, crew) = (crate::base::runtime::locale(root), crews::get(root, &step.crew_id).unwrap_or_default());
    let (job, repo) = (of_job(root, &step.job_id), repo_of(root, d));
    let known = member_session(root, &job, &step.member_id, &repo, &d.id).and_then(|_| {
        job.iter().filter(|x| x.proposal_id.is_some() && repo_of(root, x) == repo).filter_map(|x| x.crew.as_ref()).filter(|c| c.member_id == step.member_id && c.step < step.step).map(|c| c.step).max()
    });
    let (mut out, mut left) = (vec![], HANDOFF_MAX_CHARS);
    for (_, x) in steps(&job).into_iter().rev().filter(|(n, _)| *n < step.step && known.is_none_or(|k| *n > k)) {
        let Some(result) = x.result.as_deref() else { continue };
        let text = redact_secrets(&prompts::tr(loc, "crew.handoff", &[("member", &name_in(root, &crew, x)), ("state", &lead::state_text(loc, x)), ("result", result.trim())]));
        let text = if out.is_empty() { text } else { clip_middle(&text, OLDER_RESULT_MAX_CHARS) };
        let Some(rest) = left.checked_sub(text.chars().count()) else { break };
        left = rest;
        out.push(text);
    }
    out.reverse();
    out
}

/// Notes on a step about to start what was handed over to it ([`Dispatch::context`]).
pub(crate) fn note_handoff(root: &Path, d: Dispatch) -> Dispatch {
    if d.crew.is_none() { return d; }
    let context = handoff(root, &d);
    store::update(root, &d.id, |x| { x.context = context; true }).unwrap_or(d)
}

/// What the owner told this member to always do (design §7); empty while that is nothing.
fn duty<'a>(crew: &'a Crew, step: &CrewStep) -> &'a str { crew.member(&step.member_id).map_or("", |m| &m.duty) }

/// The rules of the whole crew; empty without any.
fn brief(loc: Locale, crew: &Crew, repo: &str) -> String {
    if crew.brief.trim().is_empty() { return String::new(); }
    prompts::tr(loc, "crew.member.brief", &[("brief", in_own_copy(crew, repo, &crew.brief).trim())])
}

/// A text that is not about one step: with several repositories the paths of each start with its name.
pub(crate) fn with_names(crew: &Crew, text: &str) -> String { in_own_copy(crew, if crew.other_repos.is_empty() { &crew.repo } else { "" }, text) }

/// Which repository the step is for, and where the job's code in the others is; empty while the crew only has one.
fn places(root: &Path, loc: Locale, crew: &Crew, step: &CrewStep, repo: &str) -> String {
    let Some(own) = crew.repo_label(repo) else { return String::new() };
    let job = of_job(root, &step.job_id);
    let others: String = job_repos(root, &job).iter().filter(|r| *r != repo).filter_map(|r| {
        let dir = job_dir(root, &job, r).ok().flatten()?;
        Some(format!("\n- {}", prompts::tr(loc, "crew.member.other_repo", &[("name", repo_name(r)), ("path", &dir.path), ("branch", dir.branch.as_deref().unwrap_or("-"))])))
    }).collect();
    let others = if others.is_empty() { others } else { format!("{}{others}", prompts::text(loc, "crew.member.other_repos")) };
    prompts::tr(loc, "crew.member.repo", &[("repo", own), ("only", if step.builds() { prompts::text(loc, "crew.member.repo.only") } else { "" }), ("others", &others)])
}

/// What the owner said of these steps (of one job), oldest first.
pub(crate) fn owner_said(job: &[Dispatch]) -> Vec<String> {
    let mut said = BTreeMap::new();
    // The first record of a step has it: the turn after a plan has a message of its own.
    for x in job {
        if let Some(c) = &x.crew { said.entry(c.step).or_insert(if c.direct { Some(&x.message) } else { c.asked.as_ref() }); }
    }
    let mut said: Vec<String> = said.into_values().flatten().cloned().collect();
    said.dedup();
    said
}

/// What the owner said of the job up to this step: the message that started it, and the newest one.
fn said_so_far(root: &Path, crew: &Crew, repo: &str, d: &Dispatch, step: &CrewStep) -> Vec<String> {
    let mut job = of_job(root, &step.job_id);
    job.retain(|x| x.crew.as_ref().is_some_and(|c| c.step <= step.step));
    let mut said: Vec<String> = owner_said(&job).iter().map(|t| in_own_copy(crew, repo, t)).collect();
    if said.len() > 2 { said.drain(1..said.len() - 1); }
    said.dedup();
    said.retain(|t| *t != d.message);
    said
}
fn owner_words(loc: Locale, said: &[String]) -> String {
    let Some((first, later)) = said.split_first() else { return String::new() };
    let later: String = later.iter().map(|t| prompts::tr(loc, "crew.member.owner.later", &[("text", t)])).collect();
    prompts::tr(loc, "crew.member.owner", &[("text", &format!("{first}{later}"))])
}

/// The rules of the repository: the files the member finds in its copy by name, the text of those git does not track,
/// because a worktree lacks them.
fn repo_rules(root: &Path, loc: Locale, crew: &Crew, repo: &str) -> String {
    let dir = Path::new(repo);
    let listed = git_tools::git(root, dir, &[&["ls-files", "--"][..], &RULE_FILES[..]].concat()).unwrap_or_default();
    let text_of = |file: &str| fs::read_to_string(dir.join(file)).ok().filter(|t| !t.trim().is_empty());
    let real = |file: &str| crate::base::util::canonicalize(dir.join(file)).ok();
    let is_link = |file: &str| dir.join(file).is_symlink();
    let (tracked, mut rest): (Vec<&str>, Vec<&str>) = RULE_FILES.into_iter().filter(|f| text_of(f).is_some()).partition(|f| listed.lines().any(|l| l == *f));
    // A link that only names another of these files comes after it.
    rest.sort_by_key(|f| is_link(f));
    let mut out = String::new();
    if !tracked.is_empty() {
        let files = tracked.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ");
        out.push_str(&prompts::tr(loc, "crew.member.rules", &[("files", &files)]));
    }
    let mut covered: Vec<PathBuf> = tracked.iter().filter_map(|f| real(f)).collect();
    let mut left = RULES_MAX_CHARS;
    for file in rest {
        let path = real(file);
        if left == 0 || is_link(file) && path.as_ref().is_some_and(|p| covered.contains(p)) { continue; }
        let Some(text) = text_of(file) else { continue };
        let text = clip(&in_own_copy(crew, repo, redact_secrets(&text).trim()), RULE_FILE_MAX_CHARS.min(left));
        left = left.saturating_sub(text.chars().count());
        out.push_str(&prompts::tr(loc, "crew.member.rules.text", &[("file", file), ("text", &text)]));
        covered.extend(path);
    }
    out
}

/// What the member learned in earlier jobs; empty without any.
fn learned(root: &Path, loc: Locale, crew: &str, member: &str) -> String {
    let notes = crews::notes::read(root, crew, member).notes;
    if notes.is_empty() { return String::new(); }
    let list = notes.iter().map(|n| format!("- {}", untrusted::line(&n.text, crews::notes::TEXT_MAX_CHARS))).collect::<Vec<_>>().join("\n");
    prompts::tr(loc, "crew.member.notes", &[("begin", untrusted::BEGIN), ("text", &list), ("end", untrusted::END)])
}

/// What a member is told besides its instruction when its session starts (design §4.4). Empty for other work.
pub(crate) fn first_block(root: &Path, loc: Locale, d: &Dispatch) -> String {
    let Some(step) = &d.crew else { return String::new() };
    let Some(crew) = crews::get(root, &step.crew_id) else { return String::new() };
    let repo = repo_of(root, d);
    let mut out = prompts::tr(loc, "crew.member", &[("crew", &crew.name), ("member", crew.name_of(&step.member_id)), ("duty", Some(in_own_copy(&crew, &repo, duty(&crew, step))).filter(|t| !t.is_empty()).as_deref().unwrap_or("-"))]);
    out.push_str(&places(root, loc, &crew, step, &repo));
    // Before the verdict line is asked for: that one stays the last.
    out.push_str(prompts::text(loc, "crew.member.teach"));
    out.push_str(prompts::text(loc, if step.check { "crew.member.check" } else if step.look { "crew.member.look" } else { "crew.member.build" }));
    out.push_str(&brief(loc, &crew, &repo));
    out.push_str(&owner_words(loc, &said_so_far(root, &crew, &repo, d, step)));
    out.push_str(&repo_rules(root, loc, &crew, &repo));
    out.push_str(&learned(root, loc, &step.crew_id, &step.member_id));
    if !d.context.is_empty() {
        out.push_str(&prompts::tr(loc, "crew.member.handoff", &[("begin", untrusted::BEGIN), ("text", untrusted::text(&d.context.join("\n\n")).trim()), ("end", untrusted::END)]));
    }
    out
}

/// The message of a step that goes on in the member's session: the checklist and, for a checker, the verdict line come
/// with it, as only the first turn has them from the card. What was handed over goes along as its context.
pub(crate) fn again_message(root: &Path, d: &Dispatch) -> String {
    let Some(step) = &d.crew else { return d.message.clone() };
    let loc = crate::base::runtime::locale(root);
    let (crew, repo) = (crews::get(root, &step.crew_id).unwrap_or_default(), repo_of(root, d));
    let list = d.new.iter().flat_map(|n| &n.acceptance).map(|a| format!("- {a}")).collect::<Vec<_>>().join("\n");
    let mut out = d.message.clone();
    let add = |out: &mut String, block: String| if !block.is_empty() { out.push('\n'); out.push_str(block.trim_end()); };
    if !list.is_empty() { out.push_str(&prompts::tr(loc, "crew.again.acceptance", &[("list", &list)])); }
    let asked: Vec<String> = step.asked.iter().map(|t| in_own_copy(&crew, &repo, t)).filter(|t| *t != d.message).collect();
    add(&mut out, owner_words(loc, &asked));
    // All of it may have changed since the session started.
    add(&mut out, places(root, loc, &crew, step, &repo));
    add(&mut out, brief(loc, &crew, &repo));
    let duty = in_own_copy(&crew, &repo, duty(&crew, step));
    if !duty.is_empty() { out.push_str(&prompts::tr(loc, "crew.again.duty", &[("duty", &duty)])); }
    if step.check { out.push_str(prompts::text(loc, "crew.again.check")); }
    if step.look { out.push_str(prompts::text(loc, "crew.again.look")); }
    out
}
