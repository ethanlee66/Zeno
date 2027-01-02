//! HTTP endpoints of crews, for the console only.
use crate::{
    base::{http::Http, util::{Result, s}},
    data::{crews, records::crew::Crew},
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
