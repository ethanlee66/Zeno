//! Scheduled tasks (`state/scheduled_tasks.json`): a request of the owner and when to run it, each with a chat topic of
//! its own that every run adds to. Here are the records, their file and the time of the next run;
//! `crate::work::scheduled` checks and changes them for the owner, `crate::ask::scheduled` runs them.
//!
//! Times are wall-clock times of the home time zone, turned into an instant with the offset that applies on that day.
use crate::{
    base::{tz, util::{self, Lock, Result}},
    data::records::chat::EnginePref,
};
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, SecondsFormat, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Held for every read-modify-write of the file, by whichever process.
pub const LOCK: &str = "scheduled-tasks.lock";
pub const INTERVAL_MINUTES: std::ops::RangeInclusive<u32> = 5..=10_080;

/// When a task runs. `time`: `HH:MM`; `at`: `YYYY-MM-DDTHH:MM`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Repeat {
    Once { at: String },
    /// ISO weekdays, 1 = Monday.
    Weekly { days: Vec<u32>, time: String },
    /// A month without that day runs on its last one.
    Monthly { day: u32, time: String },
    Interval { minutes: u32 },
}

fn clock(raw: &str) -> Option<NaiveTime> { NaiveTime::parse_from_str(raw, "%H:%M").ok().filter(|_| raw.len() == 5) }
fn wall(raw: &str) -> Option<NaiveDateTime> { NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M").ok().filter(|_| raw.len() == 16) }

impl Repeat {
    pub fn valid(&self) -> bool {
        match self {
            Self::Once { at } => wall(at).is_some(),
            Self::Weekly { days, time } => !days.is_empty() && days.iter().enumerate().all(|(i, d)| (1..=7).contains(d) && !days[..i].contains(d)) && clock(time).is_some(),
            Self::Monthly { day, time } => (1..=31).contains(day) && clock(time).is_some(),
            Self::Interval { minutes } => INTERVAL_MINUTES.contains(minutes),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState { #[default] Running, Done, Failed, Stopped }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LastRun {
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    pub state: RunState,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScheduledTask {
    pub id: String,
    pub title: String,
    pub prompt: String,
    /// A workspace, or `all`.
    pub domain: String,
    pub repeat: Repeat,
    /// `None`: the default engine.
    #[serde(default)]
    pub engine: Option<EnginePref>,
    pub enabled: bool,
    /// The task's topic. It exists once the task has run, and again after the next run when it was deleted.
    pub session_id: String,
    /// Set exactly while the task is enabled.
    #[serde(default, with = "stamp")]
    pub next_at: Option<DateTime<FixedOffset>>,
    #[serde(default)]
    pub last_run: Option<LastRun>,
    pub created_at: String,
    /// The owner's last change; a run is none.
    pub updated_at: String,
}

mod stamp {
    use super::{DateTime, Deserialize, FixedOffset, SecondsFormat};
    pub fn serialize<S: serde::Serializer>(at: &Option<DateTime<FixedOffset>>, s: S) -> Result<S::Ok, S::Error> {
        match at { Some(at) => s.serialize_some(&at.to_rfc3339_opts(SecondsFormat::Secs, false)), None => s.serialize_none() }
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<DateTime<FixedOffset>>, D::Error> {
        Option::<String>::deserialize(d)?.map(|raw| DateTime::parse_from_rfc3339(&raw).map_err(serde::de::Error::custom)).transpose()
    }
}

impl ScheduledTask {
    pub fn due(&self, now: DateTime<Utc>) -> bool { self.enabled && self.next_at.is_some_and(|at| at <= now) }
    /// The run planned for `planned` has begun or never will: on to the next one. Left alone when the owner has changed
    /// the time meanwhile, or it has moved on already.
    fn advance(&mut self, root: &Path, planned: DateTime<FixedOffset>, now: DateTime<Utc>) {
        if self.next_at != Some(planned) { return; }
        self.next_at = next_after(root, &self.repeat, planned.to_utc(), now);
        self.enabled = self.next_at.is_some();
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Stored { tasks: Vec<ScheduledTask> }

fn path(root: &Path) -> PathBuf { root.join("state/scheduled_tasks.json") }

/// An unreadable file is an error, never an empty list.
pub fn list(root: &Path) -> Result<Vec<ScheduledTask>> { Ok(util::read_typed::<Stored>(&path(root))?.unwrap_or_default().tasks) }

/// Changes the list under its lock; written only when `f` changed it.
pub fn update<T>(root: &Path, f: impl FnOnce(&mut Vec<ScheduledTask>) -> T) -> Result<T> {
    let _lock = Lock::acquire(root, LOCK)?;
    let old = Stored { tasks: list(root)? };
    let mut new = old.clone();
    let out = f(&mut new.tasks);
    if new != old { util::write_typed(&path(root), &new)?; }
    Ok(out)
}

fn change(root: &Path, id: &str, f: impl FnOnce(&mut ScheduledTask)) -> Result<()> {
    // Deleted meanwhile: it stays deleted.
    update(root, |tasks| if let Some(t) = tasks.iter_mut().find(|t| t.id == id) { f(t); })
}

/// A run of `id` has begun. `planned`: the time it was due, `None` when the owner started it.
pub fn run_started(root: &Path, id: &str, planned: Option<DateTime<FixedOffset>>, now: DateTime<Utc>) -> Result<()> {
    change(root, id, |t| {
        t.last_run = Some(LastRun { started_at: util::iso_now(), ..Default::default() });
        if let Some(at) = planned { t.advance(root, at, now); }
    })
}

/// How that run ended, also when it never began.
pub fn run_ended(root: &Path, id: &str, planned: Option<DateTime<FixedOffset>>, now: DateTime<Utc>, state: RunState, error: Option<String>) -> Result<()> {
    change(root, id, |t| {
        let begun = t.last_run.take().filter(|r| r.state == RunState::Running).map(|r| r.started_at);
        t.last_run = Some(LastRun { started_at: begun.unwrap_or_else(util::iso_now), finished_at: Some(util::iso_now()), state, error });
        if let Some(at) = planned { t.advance(root, at, now); }
    })
}

/// Runs the last process did not finish have failed with `error` (server start).
pub fn fail_interrupted(root: &Path, error: &str) -> Result<()> {
    update(root, |tasks| for r in tasks.iter_mut().filter_map(|t| t.last_run.as_mut()).filter(|r| r.state == RunState::Running) {
        (r.state, r.finished_at, r.error) = (RunState::Failed, Some(util::iso_now()), Some(error.into()));
    })
}

/// The instant at which the home time zone's clocks show `local`. A time they skip counts as the same moment after
/// the change; of a time they show twice it is one.
fn at_home(root: &Path, local: NaiveDateTime) -> DateTime<FixedOffset> {
    let with = |guess: i64| {
        let at = (local - Duration::seconds(tz::home_offset(root, guess).local_minus_utc().into())).and_utc();
        at.with_timezone(&tz::home_offset(root, at.timestamp()))
    };
    let first = with(local.and_utc().timestamp());
    if first.naive_local() == local { return first; }
    let second = with(first.timestamp());
    if second.naive_local() == local { second } else { first.max(second) }
}

fn last_day(year: i32, month: u32) -> u32 {
    (28..=31).rev().find(|d| NaiveDate::from_ymd_opt(year, month, *d).is_some()).unwrap_or(28)
}

/// The first run after `after`; `None` when there is none. `anchor`: what an interval counts from, the save or the
/// planned time before, so that late runs do not shift it. Times that were missed are skipped.
pub fn next_after(root: &Path, repeat: &Repeat, anchor: DateTime<Utc>, after: DateTime<Utc>) -> Option<DateTime<FixedOffset>> {
    let today = after.with_timezone(&tz::home_offset(root, after.timestamp())).date_naive();
    let first = |days: &mut dyn Iterator<Item = NaiveDate>, time: &str| {
        let time = clock(time)?;
        days.map(|d| at_home(root, d.and_time(time))).find(|at| *at > after)
    };
    match repeat {
        Repeat::Once { at } => Some(at_home(root, wall(at)?)).filter(|at| *at > after),
        Repeat::Weekly { days, time } => first(&mut (0..=8).map(|n| today + Duration::days(n)).filter(|d| days.contains(&d.weekday().number_from_monday())), time),
        Repeat::Monthly { day, time } => first(&mut (0..=2).filter_map(|n| {
            let month = today.year() * 12 + today.month0() as i32 + n;
            let (y, m) = (month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
            NaiveDate::from_ymd_opt(y, m, (*day).min(last_day(y, m)))
        }), time),
        Repeat::Interval { minutes } => {
            let (step, from) = (i64::from((*minutes).max(1)) * 60, anchor.with_nanosecond(0)?);
            let gone = (after - from).num_seconds().max(0) / step;
            let at = from + Duration::seconds(step * (gone + 1));
            Some(at.with_timezone(&tz::home_offset(root, at.timestamp())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn zone(name: &str) -> tempfile::TempDir {
        let root = util::test_root();
        util::write_json(&root.path().join("config/runtime.json"), &json!({"home_timezone": name})).unwrap();
        root
    }
    fn utc(raw: &str) -> DateTime<Utc> { DateTime::parse_from_rfc3339(raw).unwrap().to_utc() }
    fn next(root: &Path, repeat: serde_json::Value, after: &str) -> Option<String> {
        let repeat: Repeat = serde_json::from_value(repeat).unwrap();
        assert!(repeat.valid(), "{repeat:?}");
        next_after(root, &repeat, utc(after), utc(after)).map(|at| at.to_rfc3339())
    }

    #[test]
    fn each_kind_gives_the_first_time_after_now() {
        let tmp = zone("+08:00");
        let at = |repeat: serde_json::Value, after: &str| next(tmp.path(), repeat, after);
        let weekly = |days: &[u32]| json!({"kind": "weekly", "days": days, "time": "09:00"});
        // 2027-01-04 is a Monday.
        for (days, after, want) in [
            (&[1][..], "2027-01-04T08:59:00+08:00", "2027-01-04T09:00:00+08:00"), (&[1], "2027-01-04T09:00:00+08:00", "2027-01-11T09:00:00+08:00"),
            (&[1, 2, 3, 4, 5, 6, 7], "2027-01-04T23:00:00+08:00", "2027-01-05T09:00:00+08:00"), (&[3, 7], "2027-01-06T10:00:00+08:00", "2027-01-10T09:00:00+08:00"),
            // Still Sunday in UTC, Monday at home.
            (&[1], "2027-01-03T17:00:00Z", "2027-01-04T09:00:00+08:00"),
        ] { assert_eq!(at(weekly(days), after).as_deref(), Some(want), "{days:?} {after}"); }
        let monthly = |day: u32| json!({"kind": "monthly", "day": day, "time": "09:00"});
        for (day, after, want) in [
            (31, "2027-01-31T10:00:00+08:00", "2027-02-28T09:00:00+08:00"), (31, "2027-02-28T09:00:00+08:00", "2027-03-31T09:00:00+08:00"),
            (30, "2028-02-01T00:00:00+08:00", "2028-02-29T09:00:00+08:00"), (5, "2027-12-05T09:00:00+08:00", "2028-01-05T09:00:00+08:00"),
        ] { assert_eq!(at(monthly(day), after).as_deref(), Some(want), "{day} {after}"); }
        let once = json!({"kind": "once", "at": "2027-01-04T09:00"});
        assert_eq!(at(once.clone(), "2027-01-04T08:00:00+08:00").as_deref(), Some("2027-01-04T09:00:00+08:00"));
        assert_eq!(at(once, "2027-01-04T09:00:00+08:00"), None);
    }

    #[test]
    fn an_interval_keeps_its_beat_and_skips_what_was_missed() {
        let tmp = zone("+08:00");
        let at = |anchor: &str, after: &str| next_after(tmp.path(), &Repeat::Interval { minutes: 60 }, utc(anchor), utc(after)).unwrap().to_rfc3339();
        assert_eq!(at("2027-01-04T09:00:00+08:00", "2027-01-04T09:00:12+08:00"), "2027-01-04T10:00:00+08:00");
        assert_eq!(at("2027-01-04T09:00:00+08:00", "2027-01-06T11:30:00+08:00"), "2027-01-06T12:00:00+08:00");
        assert_eq!(at("2027-01-04T09:00:00+08:00", "2027-01-04T10:00:00+08:00"), "2027-01-04T11:00:00+08:00");
    }

    #[test]
    fn a_clock_change_moves_the_instant_and_not_the_clock_time() {
        if !Path::new("/usr/share/zoneinfo/America/New_York").is_file() { return; }
        let daily = |time: &str| json!({"kind": "weekly", "days": [1, 2, 3, 4, 5, 6, 7], "time": time});
        let ny = zone("America/New_York");
        let at = |time: &str, after: &str| next(ny.path(), daily(time), after).unwrap();
        assert_eq!(at("09:00", "2027-03-13T12:00:00-05:00"), "2027-03-14T09:00:00-04:00");
        assert_eq!(at("09:00", "2027-11-06T12:00:00-04:00"), "2027-11-07T09:00:00-05:00");
        // 02:30 does not exist on that day; 01:30 comes twice on the other and runs once.
        assert_eq!(at("02:30", "2027-03-13T12:00:00-05:00"), "2027-03-14T03:30:00-04:00");
        let twice = at("01:30", "2027-11-06T12:00:00-04:00");
        assert!(twice.starts_with("2027-11-07T01:30:00") && at("01:30", &twice).starts_with("2027-11-08T01:30:00"), "{twice}");
        // East of Greenwich the first guess falls on the other side of the change.
        let berlin = zone("Europe/Berlin");
        assert_eq!(next(berlin.path(), daily("02:30"), "2027-03-27T12:00:00+01:00").unwrap(), "2027-03-28T03:30:00+02:00");
        assert_eq!(next(berlin.path(), daily("09:00"), "2027-03-27T12:00:00+01:00").unwrap(), "2027-03-28T09:00:00+02:00");
    }

    #[test]
    fn wrong_times_are_told_apart() {
        for bad in [
            json!({"kind": "once", "at": "2027-02-30T09:00"}), json!({"kind": "once", "at": "2027-01-04"}), json!({"kind": "weekly", "days": [], "time": "09:00"}),
            json!({"kind": "weekly", "days": [0], "time": "09:00"}), json!({"kind": "weekly", "days": [1, 1], "time": "09:00"}), json!({"kind": "weekly", "days": [1], "time": "24:00"}),
            json!({"kind": "weekly", "days": [1], "time": "9:00"}), json!({"kind": "monthly", "day": 32, "time": "09:00"}), json!({"kind": "interval", "minutes": 4}), json!({"kind": "interval", "minutes": 10_081}),
        ] { assert!(!serde_json::from_value::<Repeat>(bad.clone()).unwrap().valid(), "{bad}"); }
    }

    #[test]
    fn a_damaged_file_is_neither_empty_nor_overwritten() {
        let tmp = util::test_root();
        let r = tmp.path();
        assert!(list(r).unwrap().is_empty());
        std::fs::create_dir_all(r.join("state")).unwrap();
        for text in ["{\"tasks\": [", "{\"tasks\": [{\"id\": \"st_1\"}]}", "{}"] {
            std::fs::write(path(r), text).unwrap();
            assert!(list(r).is_err() && update(r, |tasks| tasks.clear()).is_err(), "{text}");
            assert_eq!(std::fs::read_to_string(path(r)).unwrap(), text);
        }
    }
}
