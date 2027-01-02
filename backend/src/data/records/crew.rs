//! Crews as stored (`docs/design/crews.md` §3): the definition in `config/crews.json`, and what a dispatch record knows
//! about its place in a crew's job.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberKind {
    /// Changes code.
    #[default]
    Build,
    /// Only checks, and has to end with a verdict ([`split_verdict`]).
    Check,
    /// Only finds out: reads, runs things and answers, without changing code.
    Look,
}

impl MemberKind {
    pub fn as_str(self) -> &'static str { match self { Self::Build => "build", Self::Check => "check", Self::Look => "look" } }
    pub fn parse(text: &str) -> Option<Self> { [Self::Build, Self::Check, Self::Look].into_iter().find(|k| k.as_str() == text) }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub kind: MemberKind,
    pub duty: String,
    pub logo: String,
    /// Its child topic, written by the server when it gets its first work.
    pub child_id: String,
}

/// A lead (the chat topic `chat_session`) with its members, for one repository or a few that belong together.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crew {
    pub id: String,
    pub name: String,
    pub workspace: String,
    /// The main repository; it stays.
    pub repo: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_repos: Vec<String>,
    pub chat_session: String,
    pub logo: String,
    pub brief: String,
    pub members: Vec<Member>,
}

impl Crew {
    pub fn member(&self, id: &str) -> Option<&Member> { self.members.iter().find(|m| m.id == id) }
    /// The member's name; its id once it was removed from the crew.
    pub fn name_of<'a>(&'a self, id: &'a str) -> &'a str { self.member(id).map_or(id, |m| m.name.as_str()) }
    /// The paths of its repositories, the main one first.
    pub fn repos(&self) -> impl Iterator<Item = &str> { std::iter::once(&self.repo).chain(&self.other_repos).map(String::as_str) }
    /// The repository called `hint`, or at that path.
    pub fn find_repo(&self, hint: &str) -> Option<&str> { self.repos().find(|r| *r == hint || same_name(repo_name(r), hint)) }
    /// What to call `repo` in front of who works in it; `None` while the crew only has that one.
    pub fn repo_label<'a>(&self, repo: &'a str) -> Option<&'a str> { (!self.other_repos.is_empty() || repo != self.repo).then(|| repo_name(repo)) }
    pub fn repo_names(&self) -> String { self.repos().map(repo_name).collect::<Vec<_>>().join(" / ") }
}

/// A repository is called like its directory.
pub fn repo_name(path: &str) -> &str { path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path) }
/// Some file systems do not tell upper from lower case.
pub fn same_name(a: &str, b: &str) -> bool { a.to_lowercase() == b.to_lowercase() }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    /// The line is not there. Counts as not passed.
    Missing,
}

/// The place of a dispatch in a crew's job. A plan's approval and a retry repeat the step: same numbers, a new record.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrewStep {
    pub crew_id: String,
    pub member_id: String,
    pub job_id: String,
    /// Number within the job, from 1.
    pub step: usize,
    /// Sent off by the lead's report turn, not by a turn of the owner.
    pub auto: bool,
    /// The owner asked the member itself, in these words (`crate::ask::crew_talk`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    /// What the owner said to the lead in the turn that sent this, redacted and clipped; the instruction is the lead's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked: Option<String>,
    /// The member was a [`MemberKind::Check`] when it got the work.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub check: bool,
    /// The member was a [`MemberKind::Look`] then.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub look: bool,
    /// HEAD of the shared worktree before the turn: what changed since is this member's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// It was read for what the members can learn from it (`crate::ask::crew_notes`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub noted: bool,
}

impl CrewStep {
    /// The same step once more, before its turn.
    pub fn again(&self) -> Self { Self { base: None, verdict: None, noted: false, ..self.clone() } }
    /// It was sent to change code.
    pub fn builds(&self) -> bool { !self.check && !self.look }
    pub fn passed(&self) -> bool { !matches!(self.verdict, Some(Verdict::Fail | Verdict::Missing)) }
}

/// Whose step a piece of work is, for the console.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemberRef {
    pub id: String,
    pub name: String,
    /// It ended, and was not passed ([`CrewStep::passed`]).
    pub failed: bool,
}

/// What a lead's turn may dispatch for (`data::chat_turns`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CrewTurn {
    pub crew_id: String,
    /// The job a report turn reports on; an owner's turn is not tied to one.
    pub job_id: Option<String>,
    pub auto: bool,
    /// [`CrewStep::direct`]
    pub direct: bool,
    /// [`CrewStep::asked`]
    pub asked: Option<String>,
}

/// The `verdict: pass|fail` in the last line with text, and the text without it.
pub fn split_verdict(text: &str) -> (Verdict, String) {
    let body = text.trim_end();
    let (rest, last) = body.rsplit_once('\n').unwrap_or(("", body));
    let plain = last.trim().trim_matches(['*', '`', ' ']).to_ascii_lowercase();
    let verdict = match plain.strip_prefix("verdict:").map(|v| v.trim_matches(['*', '`', ' ', '.'])) {
        Some("pass") => Verdict::Pass,
        Some("fail") => Verdict::Fail,
        _ => return (Verdict::Missing, text.to_string()),
    };
    (verdict, rest.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_line_is_a_verdict() {
        assert_eq!(split_verdict("跑了 12 项，全部通过\n\nverdict: pass\n\n"), (Verdict::Pass, "跑了 12 项，全部通过".into()));
        assert_eq!(split_verdict("**Verdict: FAIL**"), (Verdict::Fail, String::new()));
        for text in ["verdict: pass\n还有一条没看", "verdict: maybe", "通过", ""] { assert_eq!(split_verdict(text), (Verdict::Missing, text.into())); }
    }
}
