//! The text a session starts with, and the plan and summary files it leaves behind.
use super::{ActionProposal, CREATED_BY_TODO_ADE, SessionProposalPayload, records::domain_dir, valid_proposal_id};
use crate::{
    brain::providers, i18n::Locale, projects::{self, ProjectRepo}, prompts, task_session::{self, SESSION_DIR}, util,
};
use std::path::{Path, PathBuf};

pub(super) const DESIGN_PLAN_MAX: usize = 8000;
/// `state/proposals/<domain>/<id>.summary.md`: the session's last assistant message (redacted), refreshed on
/// every harvest (not `*.json`, so listings never load it).
fn session_summary_path(root: &Path, domain: &str, id: &str) -> PathBuf { domain_dir(root, domain).join(format!("{id}.summary.md")) }
pub(super) fn write_session_summary(root: &Path, domain: &str, id: &str, text: Option<&str>) {
    let body = text.map(|t| providers::redact_secrets(t).trim().to_string()).unwrap_or_default();
    let _ = util::atomic_write(&session_summary_path(root, domain, id), body.as_bytes());
}
/// Full final message of the card's session (falls back to the short `result_summary` for cards harvested before
/// the summary file existed).
pub fn read_session_summary(root: &Path, doc: &ActionProposal) -> Option<String> {
    let full = valid_proposal_id(&doc.id).then(|| util::read_text(&session_summary_path(root, &doc.domain, &doc.id)).ok()).flatten();
    full.filter(|t| !t.trim().is_empty())
        .or_else(|| doc.receipt.as_ref().and_then(|r| r.result_summary.clone()).filter(|t| !t.trim().is_empty()))
}

/// `state/proposals/<domain>/<id>.design.md` (not `*.json`, so listings never load it).
pub(crate) fn design_plan_path(root: &Path, domain: &str, id: &str) -> PathBuf { domain_dir(root, domain).join(format!("{id}.design.md")) }
pub fn read_design_plan(root: &Path, domain: &str, id: &str) -> Option<String> {
    valid_proposal_id(id).then(|| util::read_text(&design_plan_path(root, domain, id)).ok()).flatten().filter(|t| !t.trim().is_empty())
}
pub(super) fn repo_requires_design(root: &Path, repo_path: &str) -> bool {
    // An unreadable policy counts as the stricter one.
    crate::projects::verify_config_for(root, repo_path).map_or(true, |c| c.is_some_and(|c| c.require_design_first))
}
/// Prompt actually sent to the runner (design §2.1): design-first header + the stored `[任务]` /
/// `[背景材料]` body, then (task-session cards) the `[参考资料]` block built at dispatch
/// (`reference`, §12; may be empty), `[验收清单]`, `[工作区约定]`, the hard rules of the final workspace kind and the
/// closing self-check (`checks`: the repository's check commands, also computed at dispatch; may be empty).
/// `external`: the session will run on a plugin (`runners::is_external`), which gets other closing rules.
/// Cards drafted before task sessions keep their baked prompt (they never get a reference block).
fn is_ade_light_chat(created_by: &str, p: &SessionProposalPayload) -> bool {
    created_by == CREATED_BY_TODO_ADE && p.is_session_dir() && p.acceptance.is_empty()
}

pub(super) fn dispatch_prompt_for_doc(root: &Path, doc: &ActionProposal, reference: &str, checks: &[String], ext_inputs_dir: Option<&Path>, raw_owner: Option<&str>, external: bool) -> String {
    let loc = crate::runtime::locale(root);
    let prompt_body = if doc.created_by == CREATED_BY_TODO_ADE {
        task_session::unredact_ade_lead(loc, &doc.domain, doc.todo_id.as_deref(), &doc.payload.prompt, raw_owner)
    } else { doc.payload.prompt.clone() };
    if !is_ade_light_chat(&doc.created_by, &doc.payload) {
        let mut p = doc.payload.clone();
        p.prompt = prompt_body;
        return dispatch_prompt_with_inputs(loc, &p, reference, checks, ext_inputs_dir, external);
    }
    let p = &doc.payload;
    let mut out = String::new();
    if p.design_first { out.push_str(prompts::text(loc, "session.design_first")); }
    out.push_str(&prompt_body);
    if p.task_session_version >= task_session::VERSION {
        out.push_str(reference);
        let dom_repos = projects::list_for_domain(root, &doc.domain).unwrap_or_default();
        out.push_str(&task_session::ade_chat_closing_sections_with_repos(loc, &p.inputs, &doc.domain, &dom_repos, ext_inputs_dir, external));
    }
    out
}

#[cfg(test)]
pub(super) fn dispatch_prompt_with(loc: Locale, p: &SessionProposalPayload, reference: &str, checks: &[String]) -> String {
    dispatch_prompt_with_inputs(loc, p, reference, checks, None, false)
}
pub(super) fn dispatch_prompt_with_inputs(
    loc: Locale,
    p: &SessionProposalPayload,
    reference: &str,
    checks: &[String],
    ext_inputs_dir: Option<&Path>,
    external: bool,
) -> String {
    let mut out = String::new();
    if p.design_first { out.push_str(prompts::text(loc, "session.design_first")); }
    out.push_str(&p.prompt);
    if p.task_session_version >= task_session::VERSION {
        out.push_str(reference);
        out.push_str(&task_session::closing_sections(loc, p.kind(), &p.acceptance, &p.inputs, checks, ext_inputs_dir, external));
    }
    out
}
/// The full prompt a task-session card would be dispatched with (same assembly for every entry point), without the
/// dispatch-time `[参考资料]` block and check-command list.
#[cfg(test)]
pub(crate) fn build_session_prompt(loc: Locale, p: &SessionProposalPayload) -> String { dispatch_prompt_with(loc, p, "", &[]) }

/// The `[参考资料]` block for a task-session card of `domain` (design §12): `memory::inject_session`, owner-approved
/// session skills matched on the title / task / checklist, and — only for an explicit `claudeAgent` / `codex`
/// provider — installed document skills asked for by the text or the input files, then the owner's working agreements
/// (`memory::session_agreements`). Empty for pre-task-session cards.
pub fn reference_block(root: &Path, domain: &str, p: &SessionProposalPayload) -> String {
    if p.task_session_version < task_session::VERSION { return String::new(); }
    let loc = crate::runtime::locale(root);
    let text = format!("{}\n{}\n{}", p.title, p.prompt, p.acceptance.join("\n"));
    let skills = crate::skills::session_skills_text(prompts::text(loc, "session.reference.skills"), &crate::skills::match_session_skills(root, domain, &text));
    let names: Vec<&str> = p.inputs.iter().map(|i| i.name.as_str()).collect();
    let local = crate::skills::local_skill_hints(p.provider.as_deref(), &text, &names, &crate::skills::skills_home());
    let reference = task_session::reference_section(loc, &crate::memory::inject_session(root, domain), &skills, &local);
    reference + &task_session::agreements_section(loc, &crate::memory::session_agreements(root, domain))
}
/// Check commands a code task session is asked to run in its closing self-check (`verify::policy::check_commands`):
/// task-session cards in a git repository only.
pub(super) fn session_check_commands(root: &Path, p: &SessionProposalPayload, repo: &ProjectRepo) -> Vec<String> {
    if p.task_session_version < task_session::VERSION || p.kind() == SESSION_DIR || !repo.is_git { return vec![]; }
    crate::verify::policy::check_commands(root, &repo.path)
}
