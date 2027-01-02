//! How a batch of a crew's steps reports (`docs/design/crews.md` §6). Its report turn may send more work to the members
//! (`crate::work::crews::lead::report_turn`), which is a batch of its own and reports again.
use super::*;
use crate::{data::records::crew::Verdict, work::crews};

pub(super) fn is_crew(items: &[Dispatch]) -> bool { items.iter().any(|d| d.crew.is_some()) }

/// Whether a batch reports now: when all of it has ended, or when a plan waits for the owner and everything still open
/// waits for that. There is no partial report.
pub(super) fn ready(batch: &[Dispatch], ended: &[Dispatch]) -> bool {
    let mut open = batch.iter().filter(|d| !d.state.ended()).peekable();
    open.peek().is_none() || ended.iter().any(|d| d.state == State::NeedsOwner) && open.all(|d| d.state == State::Waiting)
}

/// The turn whose message started the job of these steps: later ones only say what to do about it.
pub(super) fn first_run(root: &Path, items: &[Dispatch]) -> Option<String> {
    let step = items.iter().find_map(|d| d.crew.as_ref())?;
    crews::of_job(root, &step.job_id).into_iter().next().map(|d| d.run_id)
}

/// What the owner asked a member for directly (`crate::ask::crew_talk`): no turn of the lead has those words.
pub(super) fn asked(root: &Path, items: &[Dispatch]) -> Option<String> {
    let step = items.iter().find_map(|d| d.crew.as_ref())?;
    crews::of_job(root, &step.job_id).into_iter().next().map(|d| d.message)
}

/// What came out of a check; `None` for other steps.
pub(super) fn verdict(loc: i18n::Locale, d: &Dispatch) -> Option<String> {
    d.crew.as_ref()?.verdict.map(|_| crews::lead::state_text(loc, d))
}

/// A check that says it passed, with nothing to show that anything ran.
pub(super) fn unproven(d: &Dispatch, v: Option<&Verification>) -> bool {
    d.crew.as_ref().is_some_and(|c| c.verdict == Some(Verdict::Pass)) && v.is_none_or(|v| !v.verified)
}

#[cfg(test)]
mod tests;
