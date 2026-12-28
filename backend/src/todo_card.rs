//! Message cards of open to-dos (docs/design/todo-card.md): the records, one file per workspace
//! (`state/todo_cards/<domain>.json`). The to-do's markdown never knows about its card; `brain::todo_cards` writes them.
use crate::{http::{self, Http}, util::{self, Lock, Result}};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

const DIR: &str = "state/todo_cards";
/// Rated cards the writer learns from.
const MAX_RATED: usize = 10;

/// Who asked, where and when: the card's first line, taken from the source message.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lead {
    pub sender: String, pub chat_name: String, pub chat_type: String, pub time: String, pub message_id: String,
    #[serde(skip_serializing_if = "Option::is_none")] pub chat_url: Option<String>,
}

/// Something Zeno can do next in the to-do's session. A click sends `text` as it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Action {
    pub id: String, pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")] pub used_at: Option<String>,
}

/// The owner's own answer in the original chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Replied { pub text: String, pub message_id: String, pub at: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vote { Up, Down }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason { NotATodo, BadActions, BadReply, WrongFacts }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feedback {
    pub vote: Vote,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub reason: Option<Reason>,
    pub at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    pub todo_id: String,
    pub lead: Lead,
    /// Continues the lead line.
    pub body: String,
    pub actions: Vec<Action>,
    #[serde(skip_serializing_if = "Option::is_none")] pub reply_points: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub draft_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub replied: Option<Replied>,
    #[serde(skip_serializing_if = "Option::is_none")] pub feedback: Option<Feedback>,
}

/// A to-do's card and what is needed to write it and to notice the owner's reply; only [`Card`] leaves the backend.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub card: Option<Card>,
    /// Grows with every change, so the console knows when to read the card again.
    pub rev: u64,
    /// Id of the chat the source message is in; empty when unknown.
    pub chat: String,
    /// A direct chat: whatever the owner writes next there answers the message.
    pub direct: bool,
    /// The source message is the owner's own, so nobody waits for a reply.
    pub own: bool,
    /// Attempts to write the card, and when the last one started (Unix seconds).
    pub attempts: u32,
    pub tried_at: i64,
}

/// A card the owner rated, kept after its to-do is gone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rated {
    pub todo_id: String, pub vote: Vote,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub reason: Option<Reason>,
    /// The part of the card the rating is about.
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cards { pub cards: BTreeMap<String, Entry>, pub rated: Vec<Rated> }

impl Cards {
    /// Replaces the to-do's rating; `None` takes it back.
    pub fn rate(&mut self, todo_id: &str, rated: Option<Rated>) {
        self.rated.retain(|r| r.todo_id != todo_id);
        self.rated.extend(rated);
        self.rated = util::retained_tail(std::mem::take(&mut self.rated), MAX_RATED);
    }
}

pub fn path(root: &Path, domain: &str) -> PathBuf { root.join(DIR).join(format!("{domain}.json")) }

pub fn load(root: &Path, domain: &str) -> Result<Cards> { Ok(util::read_typed(&path(root, domain))?.unwrap_or_default()) }

fn lock(root: &Path) -> Result<Lock> { Lock::wait(&root.join("state/locks/todo-cards.lock"), 5.0)?.ok_or_else(|| "todo cards busy".into()) }

/// Locked read-modify-write of a workspace's cards. An unreadable file is an error, never overwritten.
pub fn update<T>(root: &Path, domain: &str, f: impl FnOnce(&mut Cards) -> T) -> Result<T> {
    let _lock = lock(root)?;
    let before = load(root, domain)?;
    let mut doc = before.clone();
    let out = f(&mut doc);
    if doc != before {
        for (id, e) in &mut doc.cards { if before.cards.get(id) != Some(&*e) { e.rev += 1; } }
        util::write_typed(&path(root, domain), &doc)?;
    }
    Ok(out)
}

/// Removes the cards of workspaces that no longer exist.
pub fn keep_domains(root: &Path, domains: &[&str]) {
    for file in std::fs::read_dir(root.join(DIR)).into_iter().flatten().flatten().map(|e| e.path()) {
        let gone = file.extension().is_some_and(|x| x == "json") && !file.file_stem().and_then(|s| s.to_str()).is_some_and(|d| domains.contains(&d));
        if gone { let _ = std::fs::remove_file(file); }
    }
}

/// What the to-do's card offers to do.
pub fn actions(root: &Path, domain: &str, todo_id: &str) -> Result<Vec<Action>> {
    Ok(load(root, domain)?.cards.remove(todo_id).and_then(|e| e.card).map(|c| c.actions).unwrap_or_default())
}

/// The text of an action, marked used before it is sent, so a double click starts one turn.
pub fn claim_action(root: &Path, domain: &str, todo_id: &str, action: &str) -> Result<std::result::Result<String, Http>> {
    update(root, domain, |doc| {
        let found = doc.cards.get_mut(todo_id).and_then(|e| e.card.as_mut()).and_then(|c| c.actions.iter_mut().find(|a| a.id == action));
        match found {
            None => Err(http::error_tr(root, 404, "card_action_not_found", &[])),
            Some(a) if a.used_at.is_some() => Err(http::error_tr(root, 409, "card_action_used", &[])),
            Some(a) => { a.used_at = Some(util::iso_now()); Ok(a.text.clone()) }
        }
    })
}

/// Takes the mark of [`claim_action`] back: the text was not sent, or was taken out of the queue.
pub fn release_action(root: &Path, domain: &str, todo_id: &str, action: &str) -> Result<()> {
    update(root, domain, |doc| {
        let found = doc.cards.get_mut(todo_id).and_then(|e| e.card.as_mut()).and_then(|c| c.actions.iter_mut().find(|a| a.id == action));
        if let Some(a) = found { a.used_at = None; }
    })
}
