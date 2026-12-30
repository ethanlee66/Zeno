//! `state/slack/<connection>.json`: how far each conversation and thread has been read. Written after the rows, so a
//! crash in between only repeats work.
use crate::base::util::{self, s};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// A Slack message time as (seconds, microseconds). Slack writes it as `1766712345.123456`; a float would lose digits,
/// and [`Ts::raw`] gives back exactly the text it was read from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Ts(pub i64, pub u32);

impl Ts {
    pub fn parse(raw: &str) -> Option<Self> {
        let (secs, micros) = raw.split_once('.')?;
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        (digits(secs) && digits(micros) && micros.len() == 6).then(|| Some(Self(secs.parse().ok()?, micros.parse().ok()?)))?
    }
    pub fn raw(self) -> String { format!("{}.{:06}", self.0, self.1) }
    pub fn next(self) -> Self { if self.1 >= 999_999 { Self(self.0 + 1, 0) } else { Self(self.0, self.1 + 1) } }
}
impl From<String> for Ts { fn from(raw: String) -> Self { Self::parse(&raw).unwrap_or_default() } }
impl From<Ts> for String { fn from(ts: Ts) -> Self { ts.raw() } }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Im, Mpim, #[default] Channel }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Conv {
    pub kind: Kind,
    pub name: String,
    /// The other person of a 1:1 conversation.
    pub user: String,
    /// In the owner's own conversation list; anything else is known from a search hit and read only when hinted.
    pub listed: bool,
    pub cursor: Ts,
    /// Newest message search has shown here; ahead of `cursor` = read soon.
    pub hint: Ts,
    /// A read was cut off by a limit; it goes first next time.
    pub resume: bool,
    /// Unix seconds: last read, newest message, and when Slack said it cannot be read.
    pub checked: i64,
    pub active: i64,
    pub gone: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Thread {
    pub channel: String,
    pub ts: Ts,
    pub last: Ts,
    /// Newest reply known to exist; ahead of `last` = there is something to read.
    pub news: Ts,
    /// The owner started it, wrote in it or was named in it.
    pub mine: bool,
    /// Its earlier messages were dealt with; from now on only replies after `last` are read.
    pub seen: bool,
    pub checked: i64,
    pub active: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct User {
    /// Empty when Slack does not know the id.
    pub name: String,
    /// All names Slack has for the person, for `exclude_channels`.
    pub names: Vec<String>,
    pub app: bool,
    pub at: i64,
}
impl User {
    /// From Slack's description of a person or bot.
    pub fn new(u: &Value, at: i64) -> Self {
        let names: Vec<String> = [&u["profile"]["display_name"], &u["real_name"], &u["profile"]["real_name"], &u["name"]].into_iter().map(|n| util::clean(&s(n))).filter(|n| !n.is_empty()).collect();
        Self { name: names.first().cloned().unwrap_or_default(), names, app: u["is_bot"] == true, at }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub team: String,
    pub user: String,
    /// Nothing older than this is ever new: the first sync minus its look-back.
    pub since: Ts,
    pub listed_at: i64,
    /// When the member list was last read.
    pub members_at: i64,
    pub convs: BTreeMap<String, Conv>,
    /// Keyed `<channel>/<parent ts>`.
    pub threads: BTreeMap<String, Thread>,
    pub users: BTreeMap<String, User>,
    /// Rate-limited methods and the Unix second they may be used again.
    pub paused: BTreeMap<String, i64>,
}

pub fn thread_key(channel: &str, ts: Ts) -> String { format!("{channel}/{}", ts.raw()) }
