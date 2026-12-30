//! Message cards of open to-dos (docs/design/todo-card.md): the records, one file per workspace
//! (`state/todo_cards/<domain>.json`). The to-do's markdown never knows about its card; `triage::todo_cards` writes them.
use crate::{base::{http::{self, Http}, util::{self, Lock, Result}}, data::{next_input, records::scope::Scope}};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::{Path, PathBuf}};

const DIR: &str = "state/todo_cards";
/// Format of the files. Cards of another one are dropped: they are written again anyway.
const VERSION: u32 = 2;
/// Started actions whose wording is remembered per to-do.
const MAX_SENT: usize = 30;

/// Who asked, where and when: the card's first line, taken from the source message.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lead {
    pub sender: String, pub chat_name: String, pub chat_type: String, pub time: String, pub message_id: String,
    #[serde(skip_serializing_if = "Option::is_none")] pub chat_url: Option<String>,
}

/// Something Zeno can do next in the to-do's session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Action {
    /// Made from the wording, so a click on a card that was rewritten meanwhile never starts something else.
    pub id: String,
    /// What the button says.
    pub text: String,
    /// What a click sends: the whole instruction, with the repository and files to start from.
    pub prompt: String,
    /// The repository it is about, by name, and the files in it that matter.
    #[serde(skip_serializing_if = "Option::is_none")] pub repo: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")] pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub used_at: Option<String>,
}

/// The owner's own answer in the original chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Replied { pub text: String, pub message_id: String, pub at: String }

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
    pub written_at: String,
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
    /// When the newest message to the owner was sent: only what they write after it can answer it.
    pub asked: String,
    /// The source message is the owner's own, so nobody waits for a reply.
    pub own: bool,
    /// What the card was written from ([`crate::intake::triage::todo_cards`]); another value makes it outdated.
    pub basis: String,
    /// What the last attempt was made with, how many there were with it, and when that one started (Unix seconds).
    pub tried: String,
    pub attempts: u32,
    pub tried_at: i64,
    /// The [`Self::basis`] the files of the to-do's messages were last fetched for.
    #[serde(skip_serializing_if = "String::is_empty")] pub fetched: String,
    /// The instructions the owner started, also of earlier cards: sent again, they are still Zeno's words.
    #[serde(skip_serializing_if = "Vec::is_empty")] pub sent: Vec<String>,
    /// Hash of the reply draft written for the card: another one means somebody changed it.
    #[serde(skip_serializing_if = "String::is_empty")] pub draft: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cards {
    #[serde(default)] version: u32,
    #[serde(default)] pub cards: BTreeMap<String, Entry>,
}
impl Default for Cards { fn default() -> Self { Self { version: VERSION, cards: BTreeMap::new() } } }

pub fn path(root: &Path, domain: &str) -> PathBuf { root.join(DIR).join(format!("{domain}.json")) }

pub fn load(root: &Path, domain: &str) -> Result<Cards> {
    let doc: Option<Cards> = util::read_typed(&path(root, domain))?;
    Ok(doc.filter(|d| d.version == VERSION).unwrap_or_default())
}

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

/// Every instruction Zeno worded for the to-do: what its card offers now, and what the owner started before.
pub fn worded(root: &Path, domain: &str, todo_id: &str) -> Result<Vec<String>> {
    let Some(e) = load(root, domain)?.cards.remove(todo_id) else { return Ok(vec![]) };
    Ok(e.card.into_iter().flat_map(|c| c.actions).map(|a| a.prompt).chain(e.sent).collect())
}

/// Whether Zeno worded the message `body` sends to the to-do. The text decides, so an action stays Zeno's words when it is
/// queued, retried or sent again, and becomes the owner's once they change it. With unreadable cards it counts as Zeno's:
/// that unlocks nothing.
pub fn worded_by_zeno(root: &Path, scope: &Scope, body: &Value) -> bool {
    let Scope::Todo { domain, todo_id } = scope else { return false };
    let message = util::s(&body["message"]);
    worded(root, domain, todo_id).map_or(true, |all| all.iter().any(|t| next_input::same_text(t, &message)))
}

/// An action, marked used before it is sent, so a double click starts one turn.
pub fn claim_action(root: &Path, domain: &str, todo_id: &str, action: &str) -> Result<std::result::Result<Action, Http>> {
    update(root, domain, |doc| {
        let Some(e) = doc.cards.get_mut(todo_id) else { return Err(http::error_tr(root, 404, "card_action_not_found", &[])) };
        match e.card.as_mut().and_then(|c| c.actions.iter_mut().find(|a| a.id == action)) {
            None => Err(http::error_tr(root, 404, "card_action_not_found", &[])),
            Some(a) if a.used_at.is_some() => Err(http::error_tr(root, 409, "card_action_used", &[])),
            Some(a) => {
                a.used_at = Some(util::iso_now());
                e.sent.push(a.prompt.clone());
                e.sent = util::retained_tail(std::mem::take(&mut e.sent), MAX_SENT);
                Ok(a.clone())
            }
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
