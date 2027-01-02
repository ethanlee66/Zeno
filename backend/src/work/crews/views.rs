//! What the topic list shows of crews (design §8): `crew` on the lead's row, `member` on its members' rows.
use super::{of_crew, session, steps, unfinished};
use crate::{
    base::i18n,
    data::{
        crews, next_input::{VIA_OWNER, authorizes_release},
        records::{card::ActionProposal, crew::MemberRef, dispatch::{Dispatch, State}},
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
fn note(root: &Path, all: &[Dispatch], member: &str) -> Option<(String, bool)> {
    let job_id = &all.last()?.crew.as_ref()?.job_id;
    let job = || all.iter().filter(|d| d.crew.as_ref().is_some_and(|c| c.job_id == *job_id));
    let steps = steps(job());
    let (n, mine) = steps.iter().rev().find(|(_, d)| d.crew.as_ref().is_some_and(|c| c.member_id == member))?;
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

/// The newest job when it is done and can be handed over: every member's last step passed, it was reported, and nobody
/// changed anything since. `{member_id, domain, proposal_id, branch, sent}` of the last session that changed code;
/// `sent`: the owner asked it to push since, see [`sent`].
fn delivery(root: &Path, all: &[Dispatch]) -> Option<Value> {
    let job_id = &all.last()?.crew.as_ref()?.job_id;
    let job: Vec<&Dispatch> = all.iter().filter(|d| d.crew.as_ref().is_some_and(|c| c.job_id == *job_id)).collect();
    if job.iter().any(|d| unfinished(root, d)) { return None; }
    let last: BTreeMap<&str, &Dispatch> = steps(job).into_values().filter_map(|d| Some((d.crew.as_ref()?.member_id.as_str(), d))).collect();
    if last.values().any(|d| d.state != State::Completed || d.plan_only || failed(d)) { return None; }
    let mut built: Vec<&Dispatch> = last.into_values().filter(|d| d.crew.as_ref().is_some_and(|c| !c.check)).collect();
    built.sort_by_key(|d| d.crew.as_ref().map(|c| c.step));
    let as_reported = |d: &Dispatch, p: &ActionProposal| !p.is_running() && p.receipt.as_ref().is_some_and(|r| d.turn == Some(r.turn) && r.workspace_reclaimed_at.is_none());
    let last = built.pop()?;
    if !built.iter().all(|d| session(root, d).is_some_and(|p| as_reported(d, &p))) { return None; }
    let p = session(root, last)?;
    let sent = if as_reported(last, &p) { None } else { Some(sent(root, &p)?) };
    Some(json!({"member_id": last.crew.as_ref()?.member_id, "domain": p.domain, "proposal_id": p.id, "branch": p.receipt.and_then(|r| r.branch), "sent": sent}))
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
        row["crew"] = json!({"id": crew.id, "name": crew.name, "logo": crew.logo, "delivery": delivery(root, &all),
            "members": crew.members.iter().map(|m| json!({"id": m.id, "name": m.name, "logo": m.logo, "child_id": m.child_id})).collect::<Vec<_>>()});
        let Some(children) = row["children"].as_array_mut() else { continue };
        for child in children {
            let Some(m) = crew.members.iter().find(|m| !m.child_id.is_empty() && child["id"] == m.child_id.as_str()) else { continue };
            let (note, failed) = note(root, &all, &m.id).unzip();
            child["member"] = json!({"id": m.id, "name": m.name, "kind": m.kind, "note": note, "failed": failed == Some(true)});
        }
    }
}
