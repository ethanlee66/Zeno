//! The card of a to-do for the console and the phone.
use crate::{base::{http::{self, Http}, util::Result}, data::{outbox, todo_card, todos::{Todo, Todos}}};
use serde_json::json;
use std::path::Path;

fn target(root: &Path, domain: &str, todo_id: &str) -> Result<std::result::Result<(String, Todo), Http>> {
    let store = Todos::new(root);
    let Some(domain) = store.lookup(domain.trim())? else { return Ok(Err(http::error(400, "domain 必须为单一明确域"))) };
    Ok(match store.get(&domain, todo_id.trim())? {
        Some(todo) => Ok((domain, todo)),
        None => Err(http::error(404, format!("todo_id {} 不属于域 {domain}", todo_id.trim()))),
    })
}

/// The draft a card shows: the to-do's newest one the owner did not discard.
fn draft_of(root: &Path, domain: &str, todo_id: &str) -> Result<Option<outbox::Draft>> {
    Ok(outbox::list_filtered(root, Some(domain), None, Some(todo_id))?.into_iter().find(|d| d.status != "discarded"))
}

/// `GET /api/todos/card?domain=&todo_id=` → `{ok, card}`; `card.draft` is the reply draft when there is one.
pub fn card_api(root: &Path, domain: &str, todo_id: &str) -> Result<Http> {
    let (domain, todo) = match target(root, domain, todo_id)? { Ok(t) => t, Err(e) => return Ok(e) };
    let Some(card) = todo_card::load(root, &domain)?.cards.remove(&todo.id).and_then(|e| e.card) else { return Ok((200, json!({"ok": true, "card": null}))) };
    let mut view = json!(card);
    if let Some(d) = draft_of(root, &domain, &todo.id)? { view["draft"] = json!({"id": d.id, "text": d.text, "to": d.to, "channel": d.channel, "status": d.status}); }
    Ok((200, json!({"ok": true, "card": view})))
}
