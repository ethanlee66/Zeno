//! Slack collector: read-only, with the owner's own user token. Spec: `docs/design/slack-source.md`.
pub mod api;
mod collect;
mod normalize;
mod state;
#[cfg(test)]
mod tests;

use super::{git, merge_obj};
use crate::base::{chat_rows, sources::Collector, util::{self, Result, s}};
use api::{Api, Client, Outcome};
use collect::{Me, Run, Settings, is_auth_error};
use serde_json::{Value, json};
use state::State;
use std::path::Path;

/// User scopes the app needs; the manifest behind `setup_url` in `assets/collector-schema.json` asks for exactly these.
pub const SCOPES: [&str; 10] = [
    "channels:read", "groups:read", "im:read", "mpim:read", "channels:history", "groups:history", "im:history", "mpim:history", "users:read", SEARCH_SCOPE,
];
/// The only scope Slack can be read without: it just makes mentions turn up sooner.
pub const SEARCH_SCOPE: &str = "search:read";
pub const BOT_TOKEN_ERROR: &str = "this is not a User OAuth Token; use the one that starts with xoxp- (OAuth & Permissions)";

/// Bot and app-level tokens cannot read the owner's messages.
pub fn wrong_token_kind(token: &str) -> bool { ["xoxb-", "xapp-"].iter().any(|p| token.trim().starts_with(p)) }

pub struct Identity {
    pub team_id: String, pub team: String, pub user_id: String, pub user: String, pub url: String,
    /// Scopes of [`SCOPES`] the token lacks; empty when Slack did not say.
    pub missing: Vec<&'static str>,
}
impl Identity {
    /// The missing scopes nothing can be collected without.
    pub fn missing_required(&self) -> Vec<&'static str> { self.missing.iter().copied().filter(|m| *m != SEARCH_SCOPE).collect() }
}

#[derive(Debug)]
pub enum CheckError { Auth(String), Limited(i64), Network(String), Other(String) }

/// `auth.test`: whose token this is and what it may do.
pub fn identify(api: &dyn Api) -> std::result::Result<Identity, CheckError> {
    let (v, scopes) = match api.get("auth.test", &[]) {
        Outcome::Ok(v, scopes) => (v, scopes),
        Outcome::Refused { code, .. } if is_auth_error(&code) => return Err(CheckError::Auth(code)),
        Outcome::Refused { code, .. } => return Err(CheckError::Other(code)),
        Outcome::Limited(secs) => return Err(CheckError::Limited(secs)),
        Outcome::Transport(e) => return Err(CheckError::Network(util::clip(&e, 160))),
    };
    if util::present(&v["bot_id"]) { return Err(CheckError::Auth(BOT_TOKEN_ERROR.into())); }
    let id = Identity {
        team_id: s(&v["team_id"]), team: s(&v["team"]), user_id: s(&v["user_id"]), user: s(&v["user"]), url: s(&v["url"]),
        missing: scopes.map(|has| SCOPES.into_iter().filter(|n| !has.iter().any(|h| h == n)).collect()).unwrap_or_default(),
    };
    if id.team_id.is_empty() || id.user_id.is_empty() { return Err(CheckError::Other("invalid_response".into())); }
    Ok(id)
}

pub fn state_path(root: &Path, connection: &str) -> std::path::PathBuf { root.join("state/slack").join(format!("{connection}.json")) }

pub fn sync(root: &Path, col: &Collector) -> Result<Value> {
    if !col.enabled() { return Ok(json!({"status": "disabled"})); }
    let Some(token) = git::token(root, &col.config) else {
        return finish(root, col, None, json!({"status": "partial", "api_status": "credential_missing", "errors": ["credential_missing"]}));
    };
    if wrong_token_kind(&token) { return finish(root, col, None, auth_failed(BOT_TOKEN_ERROR.into())); }
    sync_with(root, col, &Client::new(root, &col.config, &token)?, chrono::Local::now().timestamp())
}

fn auth_failed(msg: String) -> Value { json!({"status": "error", "api_status": "auth_failed", "error_kind": "auth", "errors": [msg]}) }

/// [`sync`] against any API at Unix second `now`; tests use a made-up Slack.
fn sync_with(root: &Path, col: &Collector, api: &dyn Api, now: i64) -> Result<Value> {
    let id = match identify(api) {
        Ok(id) => id,
        Err(e) => {
            let res = match e {
                CheckError::Auth(e) => auth_failed(format!("auth.test: {e}")),
                CheckError::Network(e) => json!({"status": "error", "api_status": "error", "error_kind": "network", "errors": [format!("auth.test: {e}")]}),
                CheckError::Other(e) => json!({"status": "error", "api_status": "error", "errors": [format!("auth.test: {e}")]}),
                // Nothing is lost by trying again at the next sync, so this is no failure.
                CheckError::Limited(secs) => json!({"status": "ok", "api_status": "ok", "warnings": [format!("auth.test: rate limited by Slack for {secs} s")]}),
            };
            return finish(root, col, None, res);
        }
    };
    let required = id.missing_required();
    if !required.is_empty() { return finish(root, col, Some(&id), auth_failed(format!("missing_scope ({}); reinstall the Slack app with these scopes", required.join(", ")))); }

    let path = state_path(root, &col.connection);
    let (state, corrupt) = match util::read_typed::<State>(&path) { Ok(v) => (v.unwrap_or_default(), None), Err(e) => (State::default(), Some(e)) };
    // Cursors, ids and names mean nothing in another workspace or for another person.
    let state = if state.team == id.team_id && state.user == id.user_id { state } else { State { team: id.team_id.clone(), user: id.user_id.clone(), ..State::default() } };
    let me = Me { id: id.user_id.clone(), handle: id.user.clone(), url: id.url.clone() };
    let mut run = Run::new(api, Settings::new(&col.config), me, state, now);
    run.collect();

    let out = root.join(col.out_rel());
    let rows = run.rows(&out);
    // Rows first: after a crash in between, the ids in the day files keep them from being written twice.
    let day = chrono::DateTime::from_timestamp(now, 0).ok_or("invalid time")?.with_timezone(&chrono::Local).format("%Y-%m-%d");
    util::append_jsonl(&out.join(format!("{day}.jsonl")), &rows)?;
    util::write_private_json(&path, &serde_json::to_value(&run.state).map_err(|e| e.to_string())?)?;

    let mut warnings = std::mem::take(&mut run.warnings);
    if let Some(e) = corrupt { warnings.push(format!("state file unreadable, started over: {e}")); }
    let mut res = json!({
        "status": "ok", "api_status": "ok", "errors": run.errors, "warnings": warnings,
        "new_count": rows.iter().filter(|r| !chat_rows::is_context(r)).count(),
        "conversations_count": run.conversations(), "pending_conversations": run.pending(),
    });
    if let Some(e) = &run.auth { merge_obj(&mut res, auth_failed(e.clone())); }
    else if let Some(e) = &run.network {
        let errors: Vec<&String> = std::iter::once(e).chain(&run.errors).collect();
        merge_obj(&mut res, json!({"status": "partial", "api_status": "partial", "error_kind": "network", "errors": errors}));
    }
    else if !run.errors.is_empty() { merge_obj(&mut res, json!({"status": "partial", "api_status": "partial"})); }
    finish(root, col, Some(&id), res)
}

/// Writes `latest.json` (status only, no messages) and completes the sync result.
fn finish(root: &Path, col: &Collector, id: Option<&Identity>, mut res: Value) -> Result<Value> {
    for k in ["errors", "warnings"] { if !res[k].is_array() { res[k] = json!([]); } }
    if res["new_count"].is_null() { res["new_count"] = json!(0); }
    let path = root.join(col.out_rel()).join("latest.json");
    let previous = util::read_json(&path);
    let (team, user) = id.map_or_else(|| (previous["team"].clone(), previous["user"].clone()), |id| (json!(id.team), json!(id.user)));
    util::write_private_json(&path, &json!({
        "synced_at": util::iso_now(), "team": team, "user": user, "api_status": res["api_status"], "errors": res["errors"], "warnings": res["warnings"],
    }))?;
    Ok(res)
}
