//! Full-auto mode per domain (`docs/design/task-sessions.md` §15). In a domain switched to `auto`, task-session cards
//! and task groups drafted by triage, Ask Zeno or a bot channel start without waiting for approval: they enter one
//! global queue (`state/auto_queue.json`) that starts cards while fewer than `max_running` task sessions run, through
//! the owner's own start path (`proposals::approve_auto`: same checks, content hash recomputed from the stored card).
//! Auto-started cards are always reviewed with at most two automatic rework rounds; a passing delivery marks the
//! linked todo `status:awaiting_confirmation` — it is never marked done for the owner. External writes stay drafts.
//!
//! Eligibility (§15.1 #5): the card's own domain is `auto`, the queue is not paused, and the target is the card's own
//! session directory or a directory registered to that very domain. Cross-domain targets / groups, the main checkout
//! (`workspace_kind: repo`), unregistered paths and inferred domains stay manual with a note on the card.
//! No daily quota (owner correction 2026-12-12, §15.1 #1–2): every eligible card / group of an `auto` domain is
//! queued; `max_running` (concurrent task sessions, manual ones included) is the only throttle. A group's children
//! queue one by one in order. Pre-correction `daily_cards` / `daily_groups` keys in `events.json` are ignored.
//!
//! Held for attachments (§15.4): a queued card whose WeChat files are not downloaded yet (`not_found` notes) or whose
//! ambiguous attachments are not picked stays `queued` with `waiting_inputs` set; the dequeue skips it (later cards
//! start meanwhile, it takes no running slot), the owner is notified once, the reminders tick re-collects its misses
//! and starts it once everything arrived. No timeout; the owner may start it by hand without the files.
//!
//! Chat sub-agents (design chat-subagents.md §2.5) share this queue and `max_running`: their entries (`spawn`) sit
//! ahead of the auto-triage ones, are never parked because their domain is manual, and start through
//! `proposals::approve_spawn` (`approved_by: "chat_agent"`: no forced review, no "auto started" notification).
//!
//! Locks: `auto-queue.lock` (queue file; taken before any proposal lock), `auto-pump.lock` (one dequeuer at a time;
//! held across starts, never waited for). Audit: `state/auto_runs.jsonl`.
use crate::{
    api::Http, chat, events, i18n,
    proposals::{self, APPROVED_BY_AUTO, ActionProposal, KIND_TASK_SESSION, WaitingInputs},
    projects, task_groups::{self, TaskGroup}, task_session, todos::Todos,
    util::{self, Lock, Result, clip, iso_now, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub const MANUAL: &str = "manual";
pub const AUTO: &str = "auto";
/// Automatic rework rounds of an auto-started card (owner decision §15.1 #4).
pub const MAX_FIX_ROUNDS: u32 = 2;
/// Accepted range of `max_running` (parse clamps, the console validates).
pub const RUNNING_RANGE: (u64, u64) = (1, 10);
/// Removed daily-quota keys: ignored when read, refused (400) when the console tries to save them.
pub const REMOVED_KEYS: &[&str] = &["daily_cards", "daily_groups"];
const DEFAULT_RUNNING: u64 = 3;
const QUEUE_PATH: &str = "state/auto_queue.json";
const RUNS_LOG: &str = "state/auto_runs.jsonl";
/// Card id → last attachment refresh (rotation, so cards whose files never arrive do not starve the others).
const REFRESH_PATH: &str = "state/auto_refresh.json";
const QUEUE_LOCK: &str = "auto-queue.lock";
const PUMP_LOCK: &str = "auto-pump.lock";
const MAX_STARTS_PER_PUMP: usize = 20;
/// Cards whose WeChat misses one reminders tick re-collects (oldest first, §15.4).
const MAX_REFRESH_PER_TICK: usize = 3;

/// `config/events.json` → `coding_loop.auto_mode` (missing ⇒ every domain manual).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct AutoModeConfig {
    /// Domain id → `manual` | `auto` (absent ⇒ manual).
    pub domains: BTreeMap<String, String>,
    /// Auto-started task sessions executing at once (manual sessions count toward it); the rest wait in the queue.
    pub max_running: u32,
    /// Global pause: nothing is queued or dequeued; running sessions are not touched.
    pub paused: bool,
}

impl AutoModeConfig {
    pub fn is_auto(&self, domain: &str) -> bool { self.domains.get(domain).is_some_and(|m| m == AUTO) }
    fn any_auto(&self) -> bool { self.domains.values().any(|m| m == AUTO) }
}

fn ranged(v: &Value, default: u64, range: (u64, u64)) -> u32 { v.as_u64().unwrap_or(default).clamp(range.0, range.1) as u32 }

pub fn from_value(v: &Value) -> AutoModeConfig {
    AutoModeConfig {
        domains: v["domains"].as_object().into_iter().flatten()
            .map(|(k, m)| (k.trim().to_string(), if m == AUTO { AUTO } else { MANUAL }.to_string()))
            .filter(|(k, _)| !k.is_empty()).collect(),
        max_running: ranged(&v["max_running"], DEFAULT_RUNNING, RUNNING_RANGE),
        paused: v["paused"] == true,
    }
}

pub fn load(root: &Path) -> AutoModeConfig { from_value(&util::read_json(&root.join("config/events.json"))["coding_loop"]["auto_mode"]) }

// ---------------------------------------------------------------------------
// Queue store
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub domain: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub queued_at: String,
    /// A chat sub-agent card (`crate::chat_spawns`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spawn: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct QueueDoc {
    /// FIFO of cards waiting for a free slot (persisted: survives restarts).
    /// (Pre-correction files also hold `day` / `counts` of the removed daily quota: ignored, dropped on next write.)
    pub entries: Vec<Entry>,
}

impl QueueDoc {
    /// Appends `e` unless its card is already queued; a chat sub-agent entry goes after the other sub-agent entries,
    /// ahead of every auto-triage one.
    fn push(&mut self, e: Entry) {
        if self.entries.iter().any(|x| x.id == e.id) { return; }
        let at = if e.spawn { self.entries.iter().position(|x| !x.spawn).unwrap_or(self.entries.len()) } else { self.entries.len() };
        self.entries.insert(at, e);
    }
}

pub fn read_queue(root: &Path) -> QueueDoc { util::read_typed(&root.join(QUEUE_PATH)).ok().flatten().unwrap_or_default() }

/// Locked read-modify-write of the queue (always saved).
fn with_queue<T>(root: &Path, f: impl FnOnce(&mut QueueDoc) -> T) -> Result<T> {
    let _lock = Lock::acquire(root, QUEUE_LOCK)?;
    let mut q = read_queue(root);
    let out = f(&mut q);
    util::write_typed(&root.join(QUEUE_PATH), &q)?;
    Ok(out)
}

fn audit(root: &Path, event: &str, domain: &str, id: &str, extra: Value) {
    let mut row = json!({"ts": iso_now(), "event": event, "domain": domain, "proposal_id": id});
    if let (Some(o), Some(e)) = (row.as_object_mut(), extra.as_object()) { o.extend(e.iter().map(|(k, v)| (k.clone(), v.clone()))); }
    let _ = util::append_jsonl(&root.join(RUNS_LOG), &[row]);
}

// ---------------------------------------------------------------------------
// Card state
// ---------------------------------------------------------------------------

/// Started by full-auto mode and not stopped by the owner: forced review + automatic rework (design §15.2 step 3).
pub fn forces_review(p: &ActionProposal) -> bool {
    p.approved_by.as_deref() == Some(APPROVED_BY_AUTO) && p.auto_state.as_deref() != Some("stopped")
}
/// [`forces_review`] for a stored card.
pub fn forces_review_for(root: &Path, domain: &str, pid: &str) -> bool {
    proposals::read_proposal(root, domain, pid).ok().flatten().is_some_and(|p| forces_review(&p))
}
/// Queued or started by full-auto mode (and not stopped).
pub fn is_tracked(p: &ActionProposal) -> bool { matches!(p.auto_state.as_deref(), Some("queued" | "started")) }
/// Still waiting in the auto queue (a task-group join must not treat it as "never started").
pub fn is_queued(p: &ActionProposal) -> bool { p.status == "pending_approval" && p.auto_state.as_deref() == Some("queued") }

fn note(root: &Path, key: &str, args: &[(&str, &str)]) -> String { i18n::t(root, &format!("auto.note.{key}"), args) }

/// Marks a still-pending card `auto_state: queued`; the stored card, `None` when it is not pending (or unreadable).
fn mark_queued(root: &Path, domain: &str, id: &str, now: &str) -> Option<ActionProposal> {
    proposals::update_proposal(root, domain, id, |doc| {
        if doc.status != "pending_approval" { return false; }
        (doc.auto_state, doc.queued_at, doc.auto_note) = (Some("queued".into()), Some(now.to_string()), None);
        true
    })
}

/// Leaves a card to the owner with an owner-facing note (`auto_state: manual`).
fn mark_manual(root: &Path, p: &ActionProposal, text: &str) -> ActionProposal {
    proposals::update_proposal(root, &p.domain, &p.id, |doc| {
        if doc.status != "pending_approval" { return false; }
        (doc.auto_state, doc.auto_note, doc.waiting_inputs) = (Some(MANUAL.into()), Some(text.to_string()), None);
        true
    }).unwrap_or_else(|| p.clone())
}

/// Files `p` still waits for (§15.4): (WeChat files to open, ambiguous attachments to pick); both empty ⇒ not held.
pub fn waiting_for(p: &ActionProposal) -> (Vec<String>, Vec<String>) { task_session::waiting_files(&p.payload.inputs, &p.payload.source_attachments) }
fn is_held(p: &ActionProposal) -> bool { let (f, k) = waiting_for(p); !f.is_empty() || !k.is_empty() }

/// Brings a card's `waiting_inputs` in line with its notes: set while a queued card waits (first time: audit + one
/// notification), cleared otherwise. Returns the stored card.
fn sync_hold(root: &Path, domain: &str, id: &str) -> Option<ActionProposal> {
    let mut newly = false;
    let doc = proposals::update_proposal(root, domain, id, |doc| {
        let (files, picks) = waiting_for(doc);
        let want = is_queued(doc) && !(files.is_empty() && picks.is_empty());
        match (want, doc.waiting_inputs.as_mut()) {
            (false, None) => false,
            (false, Some(_)) => { doc.waiting_inputs = None; true }
            (true, Some(w)) if w.files == files && w.picks == picks => false,
            (true, Some(w)) => { (w.files, w.picks) = (files, picks); true }
            (true, None) => {
                newly = true;
                doc.waiting_inputs = Some(WaitingInputs { files, picks, since: iso_now() });
                true
            }
        }
    })?;
    if newly {
        let w = doc.waiting_inputs.clone().unwrap_or_default();
        audit(root, "waiting_inputs", domain, id, json!({"files": w.files.len(), "picks": w.picks.len()}));
        notify_waiting(root, &doc);
    }
    Some(doc)
}

/// Why `p` may not auto-start (an `auto.note.<code>` key), `None` when it may (§15.1 #5).
pub fn ineligible(root: &Path, p: &ActionProposal) -> Option<&'static str> {
    if p.kind != KIND_TASK_SESSION || p.status != "pending_approval" { return Some("not_pending"); }
    if p.auto_stopped_at.is_some() { return Some("stopped"); }
    if p.payload.task_session_version < task_session::VERSION { return Some("legacy"); }
    if p.inferred_domain { return Some("inferred_domain"); }
    let path = p.payload.repo_path.as_str();
    let own_dir = Path::new(path) == projects::session_workspace_dir(root, &p.domain, &p.id);
    match p.payload.kind() {
        task_session::SESSION_DIR if own_dir => None,
        task_session::REPO => Some("main_checkout"),
        _ if projects::registered_in_domain(root, &p.domain, path) => None,
        _ if projects::registered_repo_domain(root, path).ok().flatten().is_some_and(|d| d != p.domain) => Some("cross_domain"),
        _ => Some("unregistered_target"),
    }
}

// ---------------------------------------------------------------------------
// Creation hooks
// ---------------------------------------------------------------------------

/// Single card just drafted (triage, Ask Zeno, a bot channel, hand-off): queue it when its domain is `auto` and it
/// is eligible (no daily quota: `max_running` is the only throttle), then try to start it. Returns the card as stored
/// afterwards. Group members are handled by [`on_group_created`]. Idempotent.
pub fn on_card_created(root: &Path, p: ActionProposal) -> ActionProposal {
    if p.group_id.is_some() || p.spawn.is_some() || p.status != "pending_approval" || p.auto_state.is_some() { return p; }
    let cfg = load(root);
    if cfg.paused || !cfg.is_auto(&p.domain) { return p; }
    if let Some(why) = ineligible(root, &p) {
        audit(root, "manual", &p.domain, &p.id, json!({"reason": why}));
        return mark_manual(root, &p, &note(root, why, &[]));
    }
    let queued = with_queue(root, |q| {
        let now = iso_now();
        if mark_queued(root, &p.domain, &p.id, &now).is_some_and(|d| d.auto_state.as_deref() == Some("queued")) {
            q.push(Entry { domain: p.domain.clone(), id: p.id.clone(), group_id: None, queued_at: now, spawn: false });
        }
    });
    match queued {
        Ok(()) => {
            audit(root, "queued", &p.domain, &p.id, json!({}));
            sync_hold(root, &p.domain, &p.id);
            pump(root);
        }
        Err(e) => events::log_error(root, &format!("Auto mode: queueing failed (domain={}, proposal_id={}): {}", p.domain, p.id, events::redact(&e, 160))),
    }
    proposals::read_proposal(root, &p.domain, &p.id).ok().flatten().unwrap_or(p)
}

/// Task group just drafted: in an `auto` domain (single-domain group, every card eligible)
/// the group is approved by `auto` — its review card staged as with the owner's approval — and its children queue in
/// order. Otherwise the cards get a note and the group waits for the owner. Idempotent (only `pending` groups).
pub fn on_group_created(root: &Path, g: &TaskGroup) {
    if g.status != "pending" { return; }
    let cfg = load(root);
    if cfg.paused || !cfg.any_auto() { return; }
    let cards: Vec<ActionProposal> = g.children.iter().chain(g.review_id.iter())
        .filter_map(|id| proposals::read_proposal(root, g.card_domain(id), id).ok().flatten()).collect();
    let leave = |key: &str, args: &[(&str, &str)]| {
        let text = note(root, key, args);
        for c in &cards { mark_manual(root, c, &text); }
        audit(root, "group_manual", &g.domain, "", json!({"group_id": g.id, "reason": key}));
    };
    let Some(domain) = g.single_domain() else {
        if g.card_domains.values().any(|d| cfg.is_auto(d)) { leave("cross_domain_group", &[]); }
        return;
    };
    if !cfg.is_auto(domain) { return; }
    if cards.iter().any(|c| ineligible(root, c).is_some()) { return leave("group_member", &[]); }
    let now = iso_now();
    let children: Vec<&ActionProposal> = cards.iter().filter(|c| g.children.contains(&c.id)).collect();
    // Marked before the group turns `running`, so a concurrent join never sees a "never started" child.
    let marked = with_queue(root, |_| { for c in &children { mark_queued(root, &c.domain, &c.id, &now); } });
    if let Err(e) = marked {
        return events::log_error(root, &format!("Auto mode: group queueing failed (group_id={}): {}", g.id, events::redact(&e, 160)));
    }
    if !task_groups::auto_approve(root, &g.domain, &g.id) {
        // The owner (or another process) decided the group meanwhile: undo the queued marks.
        for c in &children {
            proposals::update_proposal(root, &c.domain, &c.id, |doc| {
                if doc.auto_state.as_deref() != Some("queued") { return false; }
                (doc.auto_state, doc.queued_at) = (None, None);
                true
            });
        }
        return;
    }
    let _ = with_queue(root, |q| {
        for c in &children { q.push(Entry { domain: c.domain.clone(), id: c.id.clone(), group_id: Some(g.id.clone()), queued_at: now.clone(), spawn: false }); }
    });
    audit(root, "group_queued", domain, "", json!({"group_id": g.id, "children": g.children}));
    for c in &children { sync_hold(root, &c.domain, &c.id); }
    pump(root);
}

/// Chat sub-agent card just drafted and found eligible (`crate::chat_spawns`): queued as a `spawn` entry whatever the
/// domain's mode. Returns whether it is queued now. The caller starts the pump (off the tool call).
pub fn enqueue_spawn(root: &Path, p: &ActionProposal) -> Result<bool> {
    let queued = with_queue(root, |q| {
        let now = iso_now();
        let ok = mark_queued(root, &p.domain, &p.id, &now).is_some_and(|d| d.auto_state.as_deref() == Some("queued"));
        if ok { q.push(Entry { domain: p.domain.clone(), id: p.id.clone(), group_id: None, queued_at: now, spawn: true }); }
        ok
    })?;
    if queued {
        audit(root, "queued", &p.domain, &p.id, json!({"spawn": true}));
        sync_hold(root, &p.domain, &p.id);
    }
    Ok(queued)
}

/// [`pump`] on a background thread (synchronous in tests).
pub fn pump_async(root: &Path) {
    if cfg!(test) { pump(root); return; }
    let r = root.to_path_buf();
    std::thread::spawn(move || { pump(&r); });
}

// ---------------------------------------------------------------------------
// Dequeue
// ---------------------------------------------------------------------------

fn recent(at: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|t| chrono::Utc::now().signed_duration_since(t) <= chrono::Duration::days(proposals::SESSION_LIVE_WINDOW_DAYS))
}

/// Running task sessions in every domain (manual and auto alike), from persisted state only: a start in progress
/// (`executing`), an executed session not harvested yet, or a rework round the coding loop is waiting for.
pub fn running_count(root: &Path) -> usize {
    let Ok(reg) = Todos::new(root).registry() else { return 0 };
    reg.domains.iter().flat_map(|d| proposals::read_domain_proposals(root, &d.id)).filter(is_running).count()
}
pub fn is_running(p: &ActionProposal) -> bool {
    if p.kind != KIND_TASK_SESSION { return false; }
    if p.status == "executing" { return true; }
    p.status == "executed" && p.receipt.as_ref().is_some_and(|r| r.harvested_at.is_none() && recent(&r.executed_at))
}

/// Next entry to start, or `None` (paused, no free slot, nothing startable). Drops entries whose card left the queue
/// (started or rejected by the owner, stopped) and parks those whose domain went back to manual (chat sub-agent
/// entries excepted). Cards held for their attachments (§15.4) keep their place but are skipped: the first entry that
/// is not held starts, chat sub-agents first.
fn pop_next(root: &Path, cfg: &AutoModeConfig) -> Option<Entry> {
    with_queue(root, |q| {
        let (mut keep, mut ready, mut ready_spawn): (Vec<Entry>, Option<usize>, Option<usize>) = (vec![], None, None);
        for e in std::mem::take(&mut q.entries) {
            let Some(p) = proposals::read_proposal(root, &e.domain, &e.id).ok().flatten() else { continue };
            if !is_queued(&p) { continue; }
            if !e.spawn && !cfg.is_auto(&e.domain) {
                mark_manual(root, &p, &note(root, "domain_manual", &[]));
                audit(root, "dropped", &e.domain, &e.id, json!({"reason": "domain_manual"}));
                continue;
            }
            if p.waiting_inputs.is_none() && !is_held(&p) {
                let slot = if e.spawn { &mut ready_spawn } else { &mut ready };
                if slot.is_none() { *slot = Some(keep.len()); }
            }
            keep.push(e);
        }
        q.entries = keep;
        let i = ready_spawn.or(ready)?;
        if running_count(root) >= cfg.max_running as usize { return None; }
        Some(q.entries.remove(i))
    }).ok().flatten()
}

/// Starts queued cards while fewer than `max_running` sessions run (reminders tick, after each harvest, after a
/// card / group was queued). Never waits: another process already dequeuing makes this a no-op. Returns started ids.
pub fn pump(root: &Path) -> Vec<String> {
    // Without an available task runner nothing could start: cards stay queued until one is available again.
    if !crate::runners::is_available(root) { return vec![]; }
    let Some(_pump) = Lock::try_acquire(root, PUMP_LOCK) else { return vec![] };
    let mut started = vec![];
    while started.len() < MAX_STARTS_PER_PUMP {
        let cfg = load(root);
        if cfg.paused { break; }
        let Some(e) = pop_next(root, &cfg) else { break };
        if start(root, &e) { started.push(e.id); }
    }
    started
}

fn start(root: &Path, e: &Entry) -> bool {
    // The owner may have switched the active runner since the sub-agent was queued: the runner gate is re-checked.
    let res = if !e.spawn { proposals::approve_auto(root, &e.domain, &e.id) }
        else if let Err(why) = crate::runners::spawn_allowed(root) { Ok((403, json!({"ok": false, "error": why}))) }
        else { proposals::approve_spawn(root, &e.domain, &e.id) };
    let card = proposals::read_proposal(root, &e.domain, &e.id).ok().flatten();
    let (ok, why) = match &res {
        Ok((200, _)) => (card.as_ref().is_some_and(|c| c.status == "executed"), String::new()),
        Ok((_, out)) => (false, events::redact(&s(&out["error"]), 200)),
        Err(err) => (false, events::redact(err, 200)),
    };
    let gid = json!(e.group_id);
    if ok {
        audit(root, "started", &e.domain, &e.id, json!({"group_id": gid, "spawn": e.spawn}));
        events::log(root, &format!("Auto mode: task session started (domain={}, proposal_id={}, spawn={})", e.domain, e.id, e.spawn));
        // A chat sub-agent shows up in its chat reply; only full-auto starts notify.
        if let Some(c) = card.as_ref().filter(|_| !e.spawn) { notify_started(root, c); }
    } else {
        audit(root, "start_failed", &e.domain, &e.id, json!({"group_id": gid, "error": why, "spawn": e.spawn}));
        events::log_error(root, &format!("Auto mode: start refused (domain={}, proposal_id={}): {why}", e.domain, e.id));
        // A refused start (hash mismatch, invalid target …) leaves the card to the owner; a failed start keeps its error.
        if let Some(c) = card.as_ref() {
            if c.status == "pending_approval" { mark_manual(root, c, &note(root, "start_refused", &[("error", &why)])); }
            else if c.status == "failed" {
                proposals::update_proposal(root, &c.domain, &c.id, |doc| { doc.auto_state = Some(MANUAL.into()); true });
            }
        }
    }
    if let Some(g) = e.group_id.as_deref() { task_groups::record_auto_start(root, &e.domain, g, &e.id, ok, &why); }
    ok
}

/// One notification per auto start: desktop, main session (the event carries the card, whose console view has the
/// stop button) and Feishu (a card with a stop button; the bot's domain gate applies).
fn notify_started(root: &Path, p: &ActionProposal) {
    let label = crate::bot::domain_label(root, &p.domain);
    let title = i18n::t(root, "auto.started.title", &[("repo", &p.payload.repo_name)]);
    let body = format!("{}\n{}", clip(&util::clean(&p.payload.title), 120), i18n::t(root, "auto.started.body", &[]));
    if !cfg!(test) {
        events::notify(root, &format!("{label}：{}", clip(&util::clean(&p.payload.title), 60)), &i18n::t(root, "auto.started.notify_title", &[]), &i18n::t(root, "auto.started.sub", &[]));
    }
    let _ = chat::append_main_event(root, chat::MainEventInput {
        kind: "auto_start".into(), domain: Some(p.domain.clone()), ref_id: Some(p.id.clone()), title, body, proposal_ids: vec![p.id.clone()],
    });
    crate::bot::push_auto_started(root, p, &label);
}

/// One notification when a queued card becomes held for its attachments (§15.4): desktop, main session and Feishu
/// (the bot's domain gate applies), naming the files to open in WeChat / to pick on the card.
fn notify_waiting(root: &Path, p: &ActionProposal) {
    let Some(w) = p.waiting_inputs.as_ref() else { return };
    let card = clip(&util::clean(&p.payload.title), 60);
    let (sep, mut parts) = (i18n::t(root, "auto.waiting.sep", &[]), Vec::<String>::new());
    if !w.files.is_empty() { parts.push(i18n::t(root, "auto.waiting.open", &[("files", &w.files.join(&sep))])); }
    if !w.picks.is_empty() { parts.push(i18n::t(root, "auto.waiting.pick", &[("files", &w.picks.join(&sep))])); }
    let text = i18n::t(root, "auto.waiting.text", &[("card", &card), ("what", &parts.join(i18n::t(root, "auto.waiting.join", &[]).as_str()))]);
    let label = crate::bot::domain_label(root, &p.domain);
    if !cfg!(test) {
        events::notify(root, &format!("{label}：{card}"), &i18n::t(root, "auto.waiting.notify_title", &[]), &clip(&text, 120));
    }
    let _ = chat::append_main_event(root, chat::MainEventInput {
        kind: "auto_waiting".into(), domain: Some(p.domain.clone()), ref_id: Some(p.id.clone()),
        title: i18n::t(root, "auto.waiting.title", &[("repo", &p.payload.repo_name)]), body: text.clone(), proposal_ids: vec![p.id.clone()],
    });
    crate::bot::push_auto_waiting(root, p, &label, &text);
}

/// Cards whose attachments the tick re-collects: held queued cards and pending cards (manual ones too) with WeChat
/// misses. Held cards first, then the least recently refreshed, oldest first.
fn refresh_candidates(root: &Path) -> Vec<ActionProposal> {
    let Ok(reg) = Todos::new(root).registry() else { return vec![] };
    let last: BTreeMap<String, String> = util::read_typed(&root.join(REFRESH_PATH)).ok().flatten().unwrap_or_default();
    let mut out: Vec<ActionProposal> = reg.domains.iter().flat_map(|d| proposals::read_domain_proposals(root, &d.id))
        .filter(|p| p.kind == KIND_TASK_SESSION && p.status == "pending_approval")
        .filter(|p| p.waiting_inputs.is_some() || p.payload.source_attachments.iter().any(task_session::is_wechat_miss))
        .collect();
    let key = |p: &ActionProposal| (p.waiting_inputs.is_none(), last.get(&p.id).cloned().unwrap_or_default(), p.created_at.clone(), p.id.clone());
    out.sort_by_key(key);
    out
}

/// Records this tick's refreshes; entries of cards that no longer wait are dropped.
fn record_refresh(root: &Path, candidates: &[ActionProposal], refreshed: &[String]) {
    let path = root.join(REFRESH_PATH);
    let mut last: BTreeMap<String, String> = util::read_typed(&path).ok().flatten().unwrap_or_default();
    last.retain(|id, _| candidates.iter().any(|p| p.id == *id));
    let now = iso_now();
    for id in refreshed { last.insert(id.clone(), now.clone()); }
    let _ = util::write_typed(&path, &last);
}

/// Re-collects one card's WeChat misses (`reference` = [`crate::attachments::reference`] outside tests) and merges
/// the result into the stored card (inputs, notes, content hash), then updates its hold. Returns the stored card.
pub fn refresh_card(root: &Path, domain: &str, id: &str, reference: impl Fn(&str) -> Result<crate::attachments::SourceAttachments>) -> Option<ActionProposal> {
    let p = proposals::read_proposal(root, domain, id).ok().flatten()?;
    // Collection (WeChat container reads, store writes) happens outside the card lock; the merge re-reads the card.
    let mut fetched: BTreeMap<String, crate::attachments::SourceAttachments> = BTreeMap::new();
    for n in p.payload.source_attachments.iter().filter(|n| task_session::is_wechat_miss(n)) {
        if fetched.contains_key(&n.source_id) { continue; }
        if let Ok(got) = reference(&n.source_id) { fetched.insert(n.source_id.clone(), got); }
    }
    let lookup = |sid: &str| fetched.get(sid).cloned().ok_or_else(|| "not fetched".to_string());
    proposals::update_proposal(root, domain, id, |doc| {
        if doc.status != "pending_approval" { return false; }
        if !task_session::merge_refreshed(root, &mut doc.payload.inputs, &mut doc.payload.source_attachments, lookup) { return false; }
        doc.content_hash = proposals::compute_content_hash(&doc.domain, &doc.payload);
        doc.updated_at = iso_now();
        true
    })?;
    let before = p.waiting_inputs.is_some();
    let after = sync_hold(root, domain, id)?;
    if before && after.waiting_inputs.is_none() && is_queued(&after) {
        audit(root, "inputs_arrived", domain, id, json!({}));
        events::log(root, &format!("Auto mode: awaited attachments arrived (domain={domain}, proposal_id={id})"));
    }
    Some(after)
}

/// Reminders tick: re-collect the attachments of a few waiting cards (§15.4), then start what fits.
pub fn tick(root: &Path) -> Value {
    tick_with(root, |domain, sid| crate::attachments::reference(root, sid, domain))
}

/// [`tick`] with the collector injected (tests).
pub fn tick_with(root: &Path, reference: impl Fn(&str, &str) -> Result<crate::attachments::SourceAttachments>) -> Value {
    let candidates = refresh_candidates(root);
    let mut refreshed: Vec<String> = vec![];
    for p in candidates.iter().take(MAX_REFRESH_PER_TICK) {
        if refresh_card(root, &p.domain, &p.id, |sid| reference(&p.domain, sid)).is_some() { refreshed.push(p.id.clone()); }
    }
    if !candidates.is_empty() || root.join(REFRESH_PATH).exists() { record_refresh(root, &candidates, &refreshed); }
    let started = pump(root);
    json!({"started": started, "queued": read_queue(root).entries.len(), "refreshed": refreshed.len()})
}

// ---------------------------------------------------------------------------
// Review outcome
// ---------------------------------------------------------------------------

/// End of an auto-started card's review (`verify::finish_with_delivery`, or a harvest whose review could not be
/// queued): `ready` ⇒ the linked todo waits for the owner's confirmation; a stop after the rework rounds is audited
/// (the verdict notification already went out; card and todo stay for the owner).
pub fn after_review(root: &Path, p: &ActionProposal, state: &str) {
    if !forces_review(p) { return; }
    match state {
        "ready" => mark_awaiting(root, p),
        other => audit(root, "review_stopped", &p.domain, &p.id, json!({"state": other})),
    }
}

/// Marks the card's open todo `status:awaiting_confirmation` (never done).
pub fn mark_awaiting(root: &Path, p: &ActionProposal) {
    let Some(tid) = p.todo_id.as_deref().filter(|t| !t.trim().is_empty()) else { return audit(root, "passed", &p.domain, &p.id, json!({"todo": false})) };
    let store = Todos::new(root);
    if store.get(&p.domain, tid).ok().flatten().is_none_or(|t| t.done || t.rejected) { return; }
    let ok = store.update(&p.domain, tid, &json!({"awaiting_confirmation": true})).is_ok_and(|r| r["ok"] == true);
    audit(root, "awaiting_confirmation", &p.domain, &p.id, json!({"todo_id": tid, "ok": ok}));
}

// ---------------------------------------------------------------------------
// Owner actions (HTTP)
// ---------------------------------------------------------------------------

fn target(root: &Path, body: &Value) -> Result<std::result::Result<(String, String), Http>> {
    let raw = s(&body["domain"]).trim().to_string();
    let id = s(&body["id"]).trim().to_string();
    if !proposals::valid_proposal_id(&id) { return Ok(Err(crate::api::error(400, "proposal id 格式无效"))); }
    if raw.is_empty() || raw == "all" { return Ok(Err(crate::api::error(400, "domain 必须为单一明确域"))); }
    Ok(Todos::new(root).lookup(&raw)?.map(|d| (d, id)).ok_or_else(|| crate::api::error(400, format!("unknown domain: {raw}"))))
}

/// Stops full-auto for one card: removed from the queue, no further automatic rework, and the card is manual from
/// now on (a running session is not interrupted). Returns the stored card, or `None` when it is not auto-tracked.
pub fn stop_card(root: &Path, domain: &str, id: &str) -> Result<Option<ActionProposal>> {
    let stopped = with_queue(root, |q| {
        q.entries.retain(|e| e.id != id);
        proposals::update_proposal(root, domain, id, |doc| {
            if !is_tracked(doc) { return false; }
            (doc.auto_state, doc.auto_stopped_at, doc.waiting_inputs) = (Some("stopped".into()), Some(iso_now()), None);
            true
        }).filter(|d| d.auto_state.as_deref() == Some("stopped"))
    })?;
    if let Some(p) = stopped.as_ref() {
        audit(root, "stopped", domain, id, json!({"group_id": p.group_id}));
        events::log(root, &format!("Auto mode: stopped by the owner (domain={domain}, proposal_id={id})"));
        // A stopped queued child is a never-started child: its group may be complete now.
        if p.group_id.is_some() { task_groups::check_join(root, domain, id); }
    }
    Ok(stopped)
}

/// `POST /api/auto_mode/stop {domain, id}`.
pub fn stop_api(root: &Path, body: &Value) -> Result<Http> {
    let (domain, id) = match target(root, body)? { Ok(t) => t, Err(r) => return Ok(r) };
    let Some(p) = proposals::read_proposal(root, &domain, &id)? else { return Ok((404, json!({"ok": false, "code": "not_found", "error": "审批提案不存在"}))) };
    if p.auto_state.as_deref() == Some("stopped") { return Ok((200, json!({"ok": true, "proposal": p}))); }
    match stop_card(root, &domain, &id)? {
        Some(p) => Ok((200, json!({"ok": true, "proposal": p}))),
        None => Ok(crate::api::error_tr(root, 409, "auto_not_tracked", &[])),
    }
}

/// `POST /api/auto_mode/send_back {domain, todo_id, note?, action: "rework" | "manual"}` (打回) for a todo waiting for
/// confirmation: `rework` sends the owner's note back to the latest auto-started session through the coding loop's
/// rework ticket; `manual` stops full-auto for that card. Both clear the todo's awaiting marker.
pub fn send_back_api(root: &Path, body: &Value) -> Result<Http> {
    let raw = s(&body["domain"]).trim().to_string();
    let Some(domain) = (!matches!(raw.as_str(), "" | "all")).then(|| Todos::new(root).lookup(&raw)).transpose()?.flatten() else {
        return Ok(crate::api::error(400, "domain 必须为单一明确域"));
    };
    let tid = s(&body["todo_id"]).trim().to_string();
    let store = Todos::new(root);
    if !crate::artifacts::valid_todo_id(&tid) || store.get(&domain, &tid)?.is_none() { return Ok((404, json!({"ok": false, "code": "not_found", "error": "待办不存在"}))); }
    let mut cards: Vec<ActionProposal> = proposals::read_domain_proposals(root, &domain).into_iter()
        .filter(|p| p.todo_id.as_deref() == Some(tid.as_str()) && p.status == "executed" && p.approved_by.as_deref() == Some(APPROVED_BY_AUTO)).collect();
    cards.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let Some(card) = cards.into_iter().next() else { return Ok(crate::api::error_tr(root, 404, "auto_no_card", &[])) };
    let note = proposals::feedback_text(&body["note"]);
    let resp = match s(&body["action"]).trim() {
        "rework" => {
            let msg = if note.trim().is_empty() {
                "主人发回返工：请在原工作目录补充修改并重新汇总结果。".into()
            } else {
                format!("主人发回返工：{note}")
            };
            proposals::followup_session_as(root, &json!({"domain": domain, "id": card.id, "message": msg}), false)?
        }
        "manual" => {
            let p = stop_card(root, &domain, &card.id)?.or_else(|| proposals::read_proposal(root, &domain, &card.id).ok().flatten());
            let (base, text) = (self::note(root, "sent_back_manual", &[]), note.trim());
            let auto_note = if text.is_empty() { base } else { format!("{base} · {text}") };
            let p = proposals::update_proposal(root, &domain, &card.id, |doc| { doc.auto_note = Some(auto_note.clone()); true }).or(p);
            (200, json!({"ok": true, "proposal": p}))
        }
        other => return Ok(crate::api::error_tr(root, 400, "auto_send_back_action", &[("value", other)])),
    };
    if resp.0 == 200 {
        let _ = store.update(&domain, &tid, &json!({"awaiting_confirmation": false}));
        audit(root, "sent_back", &domain, &card.id, json!({"todo_id": tid, "action": s(&body["action"])}));
    }
    Ok(resp)
}

/// Queue snapshot for the console: counts and the queued cards (oldest first).
pub fn status(root: &Path) -> Value {
    let cfg = load(root);
    let q = read_queue(root);
    let queue: Vec<Value> = q.entries.iter().filter_map(|e| {
        let p = proposals::read_proposal(root, &e.domain, &e.id).ok().flatten().filter(is_queued)?;
        Some(json!({"domain": e.domain, "id": e.id, "title": p.payload.title, "group_id": e.group_id, "queued_at": e.queued_at, "waiting_inputs": p.waiting_inputs, "spawn": e.spawn}))
    }).collect();
    let waiting = queue.iter().filter(|q| !q["waiting_inputs"].is_null()).count();
    json!({"paused": cfg.paused, "max_running": cfg.max_running, "running": running_count(root), "queued": queue.len(), "waiting": waiting, "queue": queue})
}

/// `GET /api/auto_mode/status`.
pub fn status_api(root: &Path) -> Result<Http> {
    let mut v = status(root);
    v["ok"] = json!(true);
    Ok((200, v))
}

#[cfg(test)]
mod tests;
