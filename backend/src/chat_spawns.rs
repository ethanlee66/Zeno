//! Ask Zeno chat sub-agents (`docs/design/chat-subagents.md` §2): `zeno_spawn_agent` drafts a task-session card and
//! queues it to start at once, without the owner's approval.
//!
//! Trusted binding (§2.2): every interactive owner turn (console stream or queued message, any engine, any chat
//! permission mode) registers a random nonce → {session, run, domain, todo, origin} here; the turn's `zeno-mcp` gets
//! the nonce and [`spawn_url`] through its environment and POSTs them back (`POST /api/chat/spawn`). Fast Brain calls
//! [`spawn`] in process with its own nonce. Everything but the task itself (session, run, domain, todo) comes from
//! the registry entry, never from the model; an unknown or ended nonce is refused.
//!
//! A spawn is refused (the model drafts a card instead) when the per-turn cap (5) is reached, full-auto is paused,
//! the active runner does not allow sub-agents (`runners::spawn_allowed`), the domain is not unique in the all view
//! (§2.3), or the card would not be eligible for an unattended start (`auto_mode::ineligible`; the card is discarded). Otherwise the card
//! (`created_by: ask_zeno_spawn`, `spawn: {chat_session, run_id}`) enters the auto queue as a `spawn` entry and the
//! pump starts it off the tool call (`max_running` applies). The run log gets a `spawn` frame, never a `proposal` one:
//! a sub-agent does not wait for the owner.
use crate::{
    api::Http,
    chat_permissions::ChatEventSink,
    i18n, projects,
    proposals::{self, ActionProposal, CREATED_BY_SPAWN, CreateSessionProposalInput, SpawnRef},
    task_session,
    todos::Todos,
    util::{Lock, Result, first_str, s},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

pub const ENV_SPAWN_NONCE: &str = "ZENO_CHAT_SPAWN_NONCE";
pub const ENV_SPAWN_URL: &str = "ZENO_CHAT_SPAWN_URL";
/// Sub-agents one owner turn may start (same as a task group's children).
pub const MAX_PER_TURN: usize = 5;
/// Acceptance statements a sub-agent card needs.
pub const ACCEPTANCE_RANGE: (usize, usize) = (3, 7);
/// Serializes spawns (per-turn counts stay exact under parallel tool calls).
const SPAWN_LOCK: &str = "chat-spawn.lock";

/// What a registered turn is bound to (taken from the turn itself, never from the model).
#[derive(Clone, Debug, Default)]
pub struct TurnBinding {
    pub session_id: String,
    pub run_id: String,
    /// The turn's domain, or `all`.
    pub domain: String,
    pub todo_id: Option<String>,
    /// `console` / `queue` …
    pub origin: String,
}

/// `frames`: the `spawn` frames of the sub-agents queued so far (stored on the turn's reply, `chat::finalize_turn`).
struct Entry { turn: TurnBinding, spawned: usize, sink: Option<Arc<dyn ChatEventSink>>, frames: Vec<Value> }

fn registry() -> &'static Mutex<HashMap<String, Entry>> {
    static REG: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    REG.get_or_init(Default::default)
}
fn reg() -> std::sync::MutexGuard<'static, HashMap<String, Entry>> { registry().lock().unwrap_or_else(|e| e.into_inner()) }

static SPAWN_URL: OnceLock<String> = OnceLock::new();
/// The console's spawn endpoint (set once by the server); without it CLI turns get no spawn channel.
pub fn set_spawn_url(url: String) { let _ = SPAWN_URL.set(url); }
pub fn spawn_url() -> Option<String> { SPAWN_URL.get().cloned() }

/// Unregisters the turn when dropped (turn end, error or cancel alike).
pub struct SpawnGuard { pub nonce: String }
impl Drop for SpawnGuard { fn drop(&mut self) { reg().remove(&self.nonce); } }

/// Registers an owner turn; `sink` receives its `spawn` frames (the run log).
pub fn register(turn: TurnBinding, sink: Option<Arc<dyn ChatEventSink>>) -> SpawnGuard {
    let nonce = crate::mcp::binding::new_run_token()
        .unwrap_or_else(|_| crate::util::sha256(format!("{:?}{}{}", std::time::Instant::now(), std::process::id(), turn.run_id), 32));
    reg().insert(nonce.clone(), Entry { turn, spawned: 0, sink, frames: vec![] });
    SpawnGuard { nonce }
}

pub fn is_registered(nonce: &str) -> bool { reg().contains_key(nonce) }

/// `spawn` frames of the sub-agents the registered turn `nonce` queued so far, in order.
pub fn spawned_frames(nonce: &str) -> Vec<Value> { reg().get(nonce).map(|e| e.frames.clone()).unwrap_or_default() }

/// Registered turns of `session` (tests).
#[cfg(test)]
pub(crate) fn registered_for(session: &str) -> usize { reg().values().filter(|e| e.turn.session_id == session).count() }

/// Domain of a sub-agent (§2.3): the turn's own domain; in the all view only one the server can pin down (the
/// repository is registered to exactly one domain, the turn's todo lives in exactly one domain, and they agree).
fn resolve_domain(root: &Path, turn: &TurnBinding, repo: &str) -> Option<String> {
    if turn.domain != "all" { return Some(turn.domain.clone()); }
    let store = Todos::new(root);
    let mut found = BTreeSet::new();
    if !repo.is_empty() {
        let ds = projects::registered_repo_domains(root, repo).ok()?;
        if ds.len() > 1 { return None; }
        found.extend(ds);
    }
    if let Some(tid) = turn.todo_id.as_deref().filter(|t| !t.trim().is_empty()) {
        let ds: Vec<String> = store.registry().ok()?.domains.iter().filter(|d| store.get(&d.id, tid).ok().flatten().is_some()).map(|d| d.id.clone()).collect();
        if ds.len() > 1 { return None; }
        found.extend(ds);
    }
    (found.len() == 1).then(|| found.into_iter().next()).flatten()
}

/// Result of one `zeno_spawn_agent` call: the tool result and, when queued, the `spawn` frame for the run log.
pub struct Spawned { pub result: Value, pub frame: Option<Value> }

fn refused(reason: String) -> Spawned {
    Spawned { result: json!({"ok": false, "proposal_id": null, "state": "refused", "reason": reason}), frame: None }
}

/// `zeno_spawn_agent` for the registered turn `nonce`; `args` = {title, prompt, acceptance, repo?, context?,
/// attachments?} (anything else, `domain` included, is ignored).
pub fn spawn(root: &Path, nonce: &str, args: &Value) -> Spawned {
    let t = |key: &str, a: &[(&str, &str)]| i18n::t(root, &format!("spawn.refused.{key}"), a);
    let Ok(_lock) = Lock::acquire(root, SPAWN_LOCK) else { return refused(t("queue", &[("error", "lock")])) };
    let Some((turn, spawned)) = reg().get(nonce.trim()).map(|e| (e.turn.clone(), e.spawned)) else { return refused(t("unknown_run", &[])) };
    if spawned >= MAX_PER_TURN { return refused(t("turn_limit", &[("max", &MAX_PER_TURN.to_string())])); }
    if crate::auto_mode::load(root).paused { return refused(t("paused", &[])); }
    if let Err(why) = crate::runners::spawn_allowed(root) { return refused(why); }

    let (title, prompt) = (s(&args["title"]).trim().to_string(), s(&args["prompt"]).trim().to_string());
    if title.is_empty() || prompt.is_empty() { return refused(t("invalid", &[("error", "title / prompt")])); }
    let acceptance = task_session::clean_acceptance(&args["acceptance"]);
    if acceptance.len() < ACCEPTANCE_RANGE.0 {
        return refused(t("acceptance", &[("min", &ACCEPTANCE_RANGE.0.to_string()), ("max", &ACCEPTANCE_RANGE.1.to_string())]));
    }
    let repo = first_str(args, &["repo", "repo_path", "repo_name"]).unwrap_or("").trim().to_string();
    let Some(domain) = resolve_domain(root, &turn, &repo) else { return refused(t("domain", &[])) };
    let store = Todos::new(root);
    let todo_id = turn.todo_id.clone().filter(|tid| store.get(&domain, tid).ok().flatten().is_some());
    let wanted: Vec<String> = args["attachments"].as_array().into_iter().flatten().map(s).collect();
    let inputs = match task_session::chat_refs(root, &turn.session_id, &wanted) {
        Ok(i) => i,
        Err(e) => return refused(t("invalid", &[("error", &crate::events::redact(&e, 160))])),
    };
    let background = task_session::context_chunk(crate::runtime::locale(root), &s(&args["context"])).into_iter().collect();
    let card = proposals::create_session_proposal(root, CreateSessionProposalInput {
        domain, todo_id, session_id: Some(turn.session_id.clone()), created_by: CREATED_BY_SPAWN.into(),
        // No repository: the card's own session directory (never a keyword-matched repository).
        workspace_kind: repo.is_empty().then(|| task_session::SESSION_DIR.to_string()),
        // Git repositories always run in a worktree (the main checkout is never a sub-agent target).
        use_worktree: (!repo.is_empty()).then_some(true),
        repo_hint: repo, title, prompt, acceptance, background, inputs,
        reason: i18n::t(root, "spawn.reason", &[]),
        spawn: Some(SpawnRef { chat_session: turn.session_id.clone(), run_id: turn.run_id.clone(), ..Default::default() }),
        ..Default::default()
    });
    let card = match card {
        Ok(c) => c,
        Err(e) => return refused(t("invalid", &[("error", &crate::events::redact(&e, 200))])),
    };
    let discard = |why: String| { proposals::discard_proposal(root, &card.domain, &card.id); refused(why) };
    if let Some(code) = crate::auto_mode::ineligible(root, &card) {
        return discard(t("ineligible", &[("why", &i18n::t(root, &format!("auto.note.{code}"), &[]))]));
    }
    match crate::auto_mode::enqueue_spawn(root, &card) {
        Ok(true) => {}
        Ok(false) => return discard(t("queue", &[("error", "not pending")])),
        Err(e) => return discard(t("queue", &[("error", &crate::events::redact(&e, 160))])),
    }
    if let Some(e) = reg().get_mut(nonce.trim()) { e.spawned += 1; }
    // Watched for its batch's follow-up turn (§3.2).
    crate::chat_followup::track(root, &card);
    crate::events::log(root, &format!("Ask Zeno sub-agent queued (domain={}, proposal_id={}, session={}, run={})", card.domain, card.id, turn.session_id, turn.run_id));
    crate::chat::record_chat_action(root, &turn.session_id, &card.domain, card.todo_id.as_deref().unwrap_or(""), &card.payload.title, "spawn", "zeno_spawn_agent");
    drop(_lock);
    // Started off the tool call (workspace preparation and the runner start are slow); `max_running` applies.
    crate::auto_mode::pump_async(root);
    let card = proposals::read_proposal(root, &card.domain, &card.id).ok().flatten().unwrap_or(card);
    let frame = frame(&card, &turn.run_id);
    if let Some(e) = reg().get_mut(nonce.trim()) { e.frames.push(frame.clone()); }
    Spawned { frame: Some(frame), result: json!({"ok": true, "proposal_id": card.id, "state": "queued", "domain": card.domain}) }
}

/// The run log's `spawn` frame.
fn frame(card: &ActionProposal, run_id: &str) -> Value {
    json!({"proposal_id": card.id, "domain": card.domain, "title": card.payload.title, "state": "queued", "status": card.status, "run_id": run_id})
}

/// `POST /api/chat/spawn {nonce, title, prompt, acceptance, repo?, context?, attachments?}` (loopback only, from the
/// turn's `zeno-mcp`): [`spawn`], with the `spawn` frame pushed into the turn's run log.
pub fn spawn_api(root: &Path, body: &Value) -> Result<Http> {
    let nonce = s(&body["nonce"]).trim().to_string();
    let out = spawn(root, &nonce, body);
    if let Some(f) = out.frame {
        let sink = reg().get(&nonce).and_then(|e| e.sink.clone());
        if let Some(sink) = sink { sink.send("spawn", f); }
    }
    Ok((200, out.result))
}

#[cfg(test)]
mod tests;
