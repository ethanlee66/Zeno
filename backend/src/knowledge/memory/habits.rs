//! Learned habits (docs/design/owner-habits.md §3): how the owner wants agents to work in one workspace's Todo / task
//! sessions. The nightly habits pass learns, rewords and stops them without asking; the owner sees them on the memory
//! page and can undo any of them. They live in one file of their own, not in the memory files: they have a life cycle,
//! only sessions read them ([`super::session_agreements`]), and a workspace never sees another one's.
use super::{Reply, facts::{self, EvidenceRef}, reply_err};
use crate::{base::{timestamps, util::{self, Result, s}}, data::todos::Todos};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const FILE: &str = "state/memory/habits.json";
/// Active habits per workspace; the longest-standing one makes room.
pub const MAX_ACTIVE: usize = 8;
/// Stopped habits kept per workspace, so none of them is learned again.
const MAX_STOPPED: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Active,
    /// The owner took it back.
    Undone,
    /// The owner said the opposite.
    Contradicted,
    /// The owner kept asking although it had been reworded once.
    NoEffect,
    /// Made room for a newer one; may be learned again.
    Displaced,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Habit {
    pub id: String,
    pub text: String,
    pub state: State,
    /// Since when sessions get the current text (RFC 3339): only what the owner says later tells whether it works.
    pub since: String,
    /// Last change of `state`.
    pub changed_at: String,
    /// The owner's own words behind the current text.
    pub evidence: Vec<EvidenceRef>,
    pub rewrites: u32,
    /// Holds in every workspace: proposed to the owner as a global preference.
    pub wide: bool,
}

/// One checked change of the nightly pass. `was` is the text the model saw; a habit changed since is left alone.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Learn { text: String, evidence: Vec<EvidenceRef>, wide: bool },
    Reword { id: String, was: String, text: String, evidence: Vec<EvidenceRef> },
    Stop { id: String, was: String, state: State },
}

type Store = BTreeMap<String, Vec<Habit>>;

fn load(root: &Path) -> Result<Store> { Ok(util::read_typed(&root.join(FILE))?.unwrap_or_default()) }

/// Every habit of a canonical domain, also the stopped ones. An unreadable file counts as empty here; writers refuse it.
pub fn of(root: &Path, domain: &str) -> Vec<Habit> { load(root).unwrap_or_default().remove(domain).unwrap_or_default() }

pub fn active(root: &Path, domain: &str) -> Vec<Habit> { of(root, domain).into_iter().filter(|h| h.state == State::Active).collect() }

/// Texts that must not be learned again in this domain.
pub fn blocked(all: &[Habit]) -> Vec<String> {
    all.iter().filter(|h| !matches!(h.state, State::Active | State::Displaced)).map(|h| h.text.clone()).collect()
}

fn micros(ts: &str) -> Option<i64> { timestamps::parse(&json!(ts)).map(|t| t.micros) }

/// Whether `ts` is later than `since`; false when either cannot be read.
pub fn later(ts: &str, since: &str) -> bool { micros(ts).zip(micros(since)).is_some_and(|(a, b)| a > b) }

fn update<T>(root: &Path, domain: &str, f: impl FnOnce(&mut Vec<Habit>) -> T) -> Result<T> {
    let _lock = util::Lock::acquire(root, "memory-habits.lock")?;
    let mut store = load(root)?;
    let list = store.entry(domain.into()).or_default();
    let before = list.clone();
    let out = f(list);
    trim(list);
    if *list != before { util::write_typed(&root.join(FILE), &store)?; }
    Ok(out)
}

fn trim(list: &mut Vec<Habit>) {
    while list.iter().filter(|h| h.state == State::Active).count() > MAX_ACTIVE {
        // The list is in learning order, so ties keep the newer habit.
        let Some(oldest) = list.iter_mut().filter(|h| h.state == State::Active).min_by_key(|h| micros(&h.since)) else { break };
        (oldest.state, oldest.changed_at) = (State::Displaced, util::iso_now());
    }
    let stopped = list.iter().filter(|h| h.state != State::Active).count();
    let mut excess = stopped.saturating_sub(MAX_STOPPED);
    list.retain(|h| h.state == State::Active || excess == 0 || { excess -= 1; false });
}

/// Applies the changes of one night; returns how many took effect.
pub fn apply(root: &Path, domain: &str, changes: Vec<Change>) -> Result<usize> {
    if changes.is_empty() { return Ok(0); }
    let now = util::iso_now();
    update(root, domain, |list| changes.into_iter().filter(|c| step(list, c, &now)).count())
}

fn step(list: &mut Vec<Habit>, change: &Change, now: &str) -> bool {
    let find = |list: &mut Vec<Habit>, id: &str, was: &str| list.iter().position(|h| h.id == id && h.text == was && h.state == State::Active);
    match change {
        Change::Learn { text, evidence, wide } => {
            // The owner may have undone the same habit while the model was thinking.
            if list.iter().any(|h| h.state != State::Displaced && facts::near_duplicate(&h.text, text)) { return false; }
            list.retain(|h| !facts::near_duplicate(&h.text, text));
            list.push(Habit {
                id: util::sha256(format!("{text}|{now}"), 8), text: text.clone(), since: now.into(), changed_at: now.into(),
                evidence: evidence.clone(), wide: *wide, ..Default::default()
            });
            true
        }
        Change::Reword { id, was, text, evidence } => {
            let Some(i) = find(list, id, was) else { return false };
            let h = &mut list[i];
            (h.text, h.evidence, h.since, h.changed_at) = (text.clone(), evidence.clone(), now.into(), now.into());
            h.rewrites += 1;
            true
        }
        Change::Stop { id, was, state } => {
            let Some(i) = find(list, id, was) else { return false };
            (list[i].state, list[i].changed_at) = (*state, now.into());
            true
        }
    }
}

/// `GET /api/memory/habits`: the habits of every workspace that has any, newest first.
pub fn list_api(root: &Path) -> Result<Reply> {
    let mut store = load(root)?;
    let domains: Vec<Value> = Todos::new(root).registry()?.domains.iter().filter_map(|d| {
        let mut habits = store.remove(&d.id).filter(|h| !h.is_empty())?;
        habits.sort_by_key(|h| std::cmp::Reverse(micros(&h.changed_at)));
        Some(json!({"domain": d.id, "label": d.label, "habits": habits}))
    }).collect();
    Ok((200, json!({"ok": true, "max_active": MAX_ACTIVE, "domains": domains})))
}

/// `POST /api/memory/habits` `{domain, id, action: undo|restore}`: the owner takes a habit back, or an undone one up again.
pub fn edit_api(root: &Path, body: &Value) -> Result<Reply> {
    let Some(domain) = Todos::new(root).lookup(s(&body["domain"]).trim())? else { return Ok(reply_err(400, "未知域")) };
    let (from, to) = match s(&body["action"]).trim() {
        "undo" => (State::Active, State::Undone),
        "restore" => (State::Undone, State::Active),
        _ => return Ok(reply_err(400, "action 只支持 undo / restore")),
    };
    let id = s(&body["id"]);
    let done = update(root, &domain, |list| {
        let Some(h) = list.iter_mut().find(|h| h.id == id && h.state == from) else { return false };
        let now = util::iso_now();
        // Sessions started in between did not get it.
        if to == State::Active { h.since = now.clone(); }
        (h.state, h.changed_at) = (to, now);
        true
    })?;
    Ok(if done { (200, json!({"ok": true})) } else { reply_err(409, "这条习惯已经变化，请刷新后再试") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::evidence::tests::fixture;

    fn learn(text: &str) -> Change { Change::Learn { text: text.into(), evidence: vec![], wide: false } }
    fn texts(r: &Path, d: &str) -> Vec<String> { active(r, d).into_iter().map(|h| h.text).collect() }

    #[test]
    fn undo_blocks_a_habit_until_it_is_restored() {
        let root = fixture();
        let r = root.path();
        assert_eq!(apply(r, "work", vec![learn("先说结论"), learn("先说结论。"), learn("说明影响哪里")]).unwrap(), 2);
        let id = active(r, "work")[0].id.clone();
        let call = |domain: &str, id: &str, action: &str| edit_api(r, &json!({"domain": domain, "id": id, "action": action})).unwrap().0;
        assert_eq!((call("mars", &id, "undo"), call("work", &id, "drop"), call("personal", &id, "undo"), call("work", &id, "restore")), (400, 400, 409, 409));
        assert_eq!((call("work", &id, "undo"), call("work", &id, "undo")), (200, 409));
        assert_eq!((texts(r, "work"), blocked(&of(r, "work"))), (vec!["说明影响哪里".to_string()], vec!["先说结论".to_string()]));
        assert_eq!(apply(r, "work", vec![learn("先说结论"), Change::Stop { id: id.clone(), was: "先说结论".into(), state: State::NoEffect }]).unwrap(), 0, "an undone habit stays as the owner left it");
        assert_eq!(call("work", &id, "restore"), 200);
        assert_eq!((texts(r, "work").len(), blocked(&of(r, "work")).len(), texts(r, "personal").len()), (2, 0, 0));
        let (_, body) = list_api(r).unwrap();
        assert_eq!((body["domains"].as_array().unwrap().len(), body["domains"][0]["domain"].as_str(), body["domains"][0]["habits"][0]["state"].as_str()), (1, Some("work"), Some("active")));
    }

    #[test]
    fn a_ninth_habit_displaces_the_longest_standing_one_which_may_return() {
        let root = fixture();
        let r = root.path();
        let names = ["先说结论再展开", "列出改动的文件", "跑完测试再汇报", "说明线上影响范围", "给出一个推荐方案", "附上复现步骤", "不要使用表情符号", "指出没验证的部分", "用中文写提交说明"];
        apply(r, "work", names[..8].iter().map(|t| learn(t)).collect()).unwrap();
        assert_eq!(texts(r, "work").len(), MAX_ACTIVE);
        apply(r, "work", vec![learn(names[8])]).unwrap();
        assert_eq!(texts(r, "work"), names[1..].to_vec());
        assert!(blocked(&of(r, "work")).is_empty());
        apply(r, "work", vec![learn(names[0])]).unwrap();
        assert!(texts(r, "work").contains(&names[0].to_string()) && of(r, "work").iter().filter(|h| h.text == names[0]).count() == 1);
    }

    #[test]
    fn a_changed_or_unreadable_habit_is_left_alone() {
        let root = fixture();
        let r = root.path();
        apply(r, "work", vec![learn("先说结论")]).unwrap();
        let h = active(r, "work").remove(0);
        let reword = |was: &str| Change::Reword { id: h.id.clone(), was: was.into(), text: "第一句就说结论".into(), evidence: vec![] };
        assert_eq!((apply(r, "work", vec![reword("别的正文")]).unwrap(), apply(r, "work", vec![reword("先说结论")]).unwrap()), (0, 1));
        let now = active(r, "work").remove(0);
        assert_eq!((now.text.as_str(), now.rewrites, now.id == h.id), ("第一句就说结论", 1, true));
        assert!(later("2026-12-08T10:00:00+08:00", "2026-12-08T01:59:59Z") && !later("2026-12-08T10:00:00+08:00", "2026-12-08T02:00:00Z") && !later("", "2026-12-08"));
        util::atomic_write(&r.join(FILE), b"{broken").unwrap();
        assert!(apply(r, "work", vec![learn("说明影响哪里")]).is_err() && active(r, "work").is_empty());
        assert_eq!(util::read_text(&r.join(FILE)).unwrap(), "{broken");
    }
}
