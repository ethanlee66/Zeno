//! What the topic list shows of crews (design §8): `crew` on the lead's row, `member` on its members' rows.
use super::{is_apart, job_ids, job_in, newest_ordinary, of_crew, repo_of, session, steps, unfinished};
use crate::{
    base::i18n,
    data::{
        crews, next_input::{VIA_OWNER, authorizes_release},
        records::{card::ActionProposal, crew::{CrewStep, Member, MemberKind, MemberRef, repo_name}, dispatch::{Dispatch, State}},
    },
    engines::runners::managed_cli,
    work::dispatch_records::auto_steps,
};
use fancy_regex::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::LazyLock};

/// The member a record is a step of.
pub(crate) fn member_of(root: &Path, d: &Dispatch) -> Option<MemberRef> {
    let step = d.crew.as_ref()?;
    Some(MemberRef { id: step.member_id.clone(), name: super::name(root, d), failed: failed(d) })
}

fn failed(d: &Dispatch) -> bool { d.state == State::Completed && d.crew.as_ref().is_some_and(|c| !c.passed()) }

/// A short note on the member's part of the newest job, and whether that did not pass; the row's state says the rest.
/// What only looks into something goes on beside that job: who does that is spoken of in its own newest one.
fn note(root: &Path, all: &[Dispatch], m: &Member) -> Option<(String, bool)> {
    let member = m.id.as_str();
    let is_mine = |d: &Dispatch| d.crew.as_ref().is_some_and(|c| c.member_id == member);
    let own = job_ids(all).into_iter().find(|id| job_in(all, id).any(is_mine))?;
    let job_id = if m.kind == MemberKind::Look || is_apart(job_in(all, own)) { own } else { newest_ordinary(all)? };
    let job = || job_in(all, job_id);
    let steps = steps(job());
    let (n, mine) = steps.iter().rev().find(|(_, d)| is_mine(d))?;
    if mine.state == State::Waiting {
        let before = steps.range(..*n).map(|(_, d)| d).rfind(|d| d.run_id == mine.run_id && (!d.state.ended() || d.state == State::NeedsOwner));
        let text = match before {
            Some(d) => i18n::t(root, "crew.note.after", &[("member", &super::name(root, d))]),
            None => i18n::t(root, "crew.note.queued", &[]),
        };
        return Some((text, false));
    }
    if failed(mine) { return Some((i18n::t(root, "crew.note.not_passed", &[]), true)); }
    // Work in its session after the step is the owner's, as a push is.
    if mine.state.ended() { return None; }
    let back = auto_steps(job(), member);
    (back > 0).then(|| (i18n::t(root, "crew.note.back", &[("n", &back.to_string())]), false))
}

/// The newest job that changes code, when it is done and can be handed over: the last step of every member in every
/// repository passed and was reported. One [`delivery`] per repository where nobody changed anything since.
fn deliveries(root: &Path, all: &[Dispatch]) -> Option<Vec<Value>> {
    let job: Vec<&Dispatch> = job_in(all, newest_ordinary(all)?).collect();
    if job.iter().any(|d| unfinished(root, d)) { return None; }
    let last: BTreeMap<(String, &str), &Dispatch> = steps(job).into_values().filter_map(|d| Some(((repo_of(root, d), d.crew.as_ref()?.member_id.as_str()), d))).collect();
    if last.values().any(|d| d.state != State::Completed || d.plan_only || failed(d)) { return None; }
    let mut built: Vec<(String, &Dispatch)> = last.into_iter().filter(|(_, d)| d.crew.as_ref().is_some_and(CrewStep::builds)).map(|((repo, _), d)| (repo, d)).collect();
    built.sort_by_key(|(_, d)| d.crew.as_ref().map(|c| c.step));
    Some(built.iter().enumerate().filter(|(i, (repo, _))| built[i + 1..].iter().all(|(later, _)| later != repo)).filter_map(|(i, (repo, newest))| {
        let earlier = built[..i].iter().filter(|(r, _)| r == repo).map(|(_, d)| *d);
        delivery(root, repo, earlier, newest)
    }).collect())
}

/// What is handed over of one repository: `{repo, member_id, domain, proposal_id, branch, sent}` of `newest`, the last
/// session that changed its code. `sent`: the owner asked it to push since, see [`sent`]. `None` when one of its
/// sessions did anything else since its report, or its copy is gone.
fn delivery<'a>(root: &Path, repo: &str, mut earlier: impl Iterator<Item = &'a Dispatch>, newest: &Dispatch) -> Option<Value> {
    let as_reported = |d: &Dispatch, p: &ActionProposal| !p.is_running() && p.receipt.as_ref().is_some_and(|r| d.turn == Some(r.turn) && r.workspace_reclaimed_at.is_none());
    if !earlier.all(|d| session(root, d).is_some_and(|p| as_reported(d, &p))) { return None; }
    let p = session(root, newest)?;
    let sent = if as_reported(newest, &p) { None } else { Some(sent(root, &p)?) };
    Some(json!({"repo": repo_name(repo), "member_id": newest.crew.as_ref()?.member_id, "domain": p.domain, "proposal_id": p.id, "branch": p.receipt.and_then(|r| r.branch), "sent": sent}))
}

static PR_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://[^\s<>()\[\]`\x22']+/(?:pull|pulls|merge_requests)/\d+").expect("pull request address"));

/// What came of the owner's words to push, when they are the last thing said in session `p`: `{running, url}`.
fn sent(root: &Path, p: &ActionProposal) -> Option<Value> {
    let said = managed_cli::read_messages(root, &p.receipt.as_ref()?.session_id, 2);
    let (at, _) = said.iter().enumerate().rfind(|(_, m)| m.role == "user").filter(|(_, m)| m.via.as_deref() == Some(VIA_OWNER) && authorizes_release(&m.text))?;
    let url = said[at..].iter().rfind(|m| m.role == "assistant").and_then(|m| PR_URL.find_iter(&m.text).filter_map(Result::ok).last()).map(|m| m.as_str().to_string());
    Some(json!({"running": p.is_running(), "url": url}))
}

/// Adds `crew` and `member` to the rows of `GET /api/chat/sessions`; nothing changes without crews.
pub(crate) fn annotate(root: &Path, rows: &mut [Value]) {
    for crew in crews::list(root) {
        let Some(row) = rows.iter_mut().find(|r| r["id"] == crew.chat_session.as_str()) else { continue };
        let all = of_crew(root, &crew.chat_session);
        row["crew"] = json!({"id": crew.id, "name": crew.name, "logo": crew.logo, "deliveries": deliveries(root, &all).unwrap_or_default(),
            "members": crew.members.iter().map(|m| json!({"id": m.id, "name": m.name, "logo": m.logo, "child_id": m.child_id})).collect::<Vec<_>>()});
        let Some(children) = row["children"].as_array_mut() else { continue };
        for child in children {
            let Some(m) = crew.members.iter().find(|m| !m.child_id.is_empty() && child["id"] == m.child_id.as_str()) else { continue };
            let (note, failed) = note(root, &all, m).unzip();
            child["member"] = json!({"id": m.id, "name": m.name, "kind": m.kind, "note": note, "failed": failed == Some(true)});
        }
    }
}
