//! HTTP endpoints of crews, for the console only.
use crate::{
    base::{http::{Http, error_tr}, util::{Result, s}},
    data::{crews::{self, handover, notes}, records::crew::Crew, session_store::chat as store_chat},
    work::dispatch_records as store,
};
pub use crews::delete_api;
use serde_json::{Value, json};
use std::path::Path;

/// `GET /api/crews` → `{crews: [Crew]}`, as in `config/crews.json`.
pub fn list_api(root: &Path) -> Result<Http> { Ok((200, json!({"ok": true, "crews": crews::list(root)}))) }

/// `POST /api/crews/save` `{name?, workspace?, repo, logo?, brief?, members?}` creates a crew and its lead's topic; with
/// `id` it changes one. → `{crew}`
pub fn save_api(root: &Path, body: &Value) -> Result<Http> {
    let crew = match crews::save(root, body)? { Ok(crew) => crew, Err(http) => return Ok(http) };
    name_topics(root, &crew);
    Ok((200, json!({"ok": true, "crew": crew})))
}

/// `POST /api/crews/amend {id, …}` → `{crew, added}`: [`crews::amend`]
pub fn amend_api(root: &Path, body: &Value) -> Result<Http> {
    let (crew, added) = match crews::amend(root, s(&body["id"]).trim(), body)? { Ok(done) => done, Err(http) => return Ok(http) };
    name_topics(root, &crew);
    Ok((200, json!({"ok": true, "crew": crew, "added": added})))
}

/// `GET /api/crews/notes?id=&member=` → `{notes: [{id, at, text}]}`: what the member learned, oldest first.
pub fn notes_api(root: &Path, id: &str, member: &str) -> Result<Http> {
    let (id, member) = (id.trim(), member.trim());
    if crews::get(root, id).is_none_or(|c| c.member(member).is_none()) { return Ok(error_tr(root, 404, "crew_not_found", &[])); }
    Ok((200, json!({"ok": true, "notes": notes::read(root, id, member).notes})))
}

/// `POST /api/crews/notes/forget {id, member, note}` → `{notes}`; it is not learned again.
pub fn forget_note_api(root: &Path, body: &Value) -> Result<Http> {
    let [id, member, note] = ["id", "member", "note"].map(|key| s(&body[key]).trim().to_string());
    if crews::get(root, &id).is_none_or(|c| c.member(&member).is_none()) { return Ok(error_tr(root, 404, "crew_not_found", &[])); }
    Ok((200, json!({"ok": true, "notes": notes::remove(root, &id, &member, &note)?})))
}

/// `GET /api/crews/handover?id=` → `{handover: {at, text} | null}`: what the lead goes on with in a fresh session.
pub fn handover_api(root: &Path, id: &str) -> Result<Http> {
    let Some(crew) = crews::get(root, id.trim()) else { return Ok(error_tr(root, 404, "crew_not_found", &[])) };
    let found = store_chat::load(root, &crew.chat_session)?.and_then(|lead| handover::valid(root, &crew.id, &lead));
    Ok((200, json!({"ok": true, "handover": found.map(|(h, _)| json!({"at": h.at, "text": h.text}))})))
}

/// The members' topics are called like them.
fn name_topics(root: &Path, crew: &Crew) {
    for m in crew.members.iter().filter(|m| !m.child_id.is_empty()) {
        store::update_child(root, &m.child_id, |c| { let changed = c.title != m.name; c.title = m.name.clone(); changed });
    }
}

/// [`crews::amend`], for what the owner says in a chat: it counts at once. `Err`: why not, in the owner's language.
pub(crate) fn amend(root: &Path, id: &str, patch: &Value) -> std::result::Result<(Crew, Vec<String>), String> {
    let (crew, added) = crews::amend(root, id, patch)?.map_err(|(_, body)| s(&body["error"]))?;
    name_topics(root, &crew);
    Ok((crew, added))
}
