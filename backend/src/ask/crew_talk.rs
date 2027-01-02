//! The owner talks to a member of a crew (`docs/design/crews.md` §7). What it is responsible for is said here and counts
//! at once; there is no form for it. A message that is work goes to the member as a job of its own, in the owner's words.
//! Once the member has a session, the owner writes to that, and only what it teaches is taken from it ([`learn`]).
use crate::{
    base::{http::{Http, error_tr}, prompts, untrusted, usage::{self, UsageRow}, util::{self, Lock, Result, redact_secrets, s}},
    data::{
        chat_turns::TurnBinding, crews::{self, talk}, records::{crew::{Crew, CrewTurn, Member, MemberKind}, scope::Scope}, session_store::dispatch::Records,
    },
    engines::brain::{self, oneshot},
    work::{dispatch, dispatch_records as store},
};
use serde_json::{Value, json};
use std::path::Path;

const TEXT_MAX_CHARS: usize = dispatch::MESSAGE_MAX_CHARS;
const TIMEOUT_SECONDS: u64 = 90;
/// Earlier messages the model reads again.
const TOLD_AGAIN: usize = 12;
/// A duty that changes while the model reads a message makes it read again, this often in all.
const TRIES: usize = 3;

/// What the model made of a message.
struct Heard { reply: String, patch: Option<Value>, acceptance: Vec<String> }

fn find(root: &Path, crew: &str, member: &str) -> Option<(Crew, Member)> {
    let crew = crews::get(root, crew.trim())?;
    let m = crew.member(member.trim())?.clone();
    Some((crew, m))
}

/// `GET /api/crews/talk?id=&member=` → `{lines: [{at, owner, text}]}`
pub fn read_api(root: &Path, crew: &str, member: &str) -> Result<Http> {
    let Some((crew, m)) = find(root, crew, member) else { return Ok(error_tr(root, 404, "crew_not_found", &[])) };
    Ok((200, json!({"ok": true, "lines": talk::read(root, &crew.id, &m.id)})))
}

/// `POST /api/crews/talk {id, member, text}` → `{crew, lines, child_id?}`; `child_id`: the work started there. An error
/// changes nothing, so the message can be sent again.
pub fn send_api(root: &Path, body: &Value) -> Result<Http> {
    let text = redact_secrets(s(&body["text"]).trim());
    if text.is_empty() || text.chars().count() > TEXT_MAX_CHARS { return Ok(error_tr(root, 400, "crew_talk_text", &[])); }
    let Some((crew, m)) = find(root, &s(&body["id"]), &s(&body["member"])) else { return Ok(error_tr(root, 404, "crew_not_found", &[])) };
    let _turn = turn(root, &crew, &m)?;
    let failed = |why: &str| Ok(error_tr(root, 502, "crew_talk", &[("error", &util::clip(&redact_secrets(why), 200))]));
    let heard = match take_in(root, &crew.id, &m.id, &text) { Ok(h) => h, Err(e) => return failed(&e) };
    let (mut reply, mut child) = (heard.reply, None);
    if !heard.acceptance.is_empty() {
        match start(root, &crew, &m, &text, &heard.acceptance) { Ok(id) => child = Some(id), Err(why) => reply = why }
    }
    // What started work is in the session it started.
    if child.is_none() {
        let _config = crews::lock(root)?;
        talk::add(root, &crew.id, &m.id, &text, &reply)?;
    }
    let mut out = json!({"ok": true, "crew": crews::get(root, &crew.id), "lines": talk::read(root, &crew.id, &m.id)});
    if let Some(id) = child { out["child_id"] = json!(id); }
    Ok((200, out))
}

/// The owner wrote to a session: when it is a crew member's, what that says about its duty is kept. In the background,
/// as the message itself is on its way already.
pub fn learn_async(root: &Path, body: &Value) {
    let (text, Ok(Ok(scope))) = (redact_secrets(s(&body["message"]).trim()), Scope::from_body(root, body)) else { return };
    if text.is_empty() || text.chars().count() > TEXT_MAX_CHARS { return; }
    let Some(step) = scope.proposal_id().and_then(|pid| store::records(root, Records::OfSession(pid)).pop()).and_then(|d| d.crew) else { return };
    let root = root.to_path_buf();
    std::thread::spawn(move || if let Err(e) = learn(&root, &step.crew_id, &step.member_id, &text) {
        crate::base::events::log_error(&root, &format!("Crew member's duty not read from a message (crew={}): {}", step.crew_id, crate::base::events::redact(&e, 160)));
    });
}

fn learn(root: &Path, crew: &str, member: &str, text: &str) -> Result<()> {
    let Some((crew, m)) = find(root, crew, member) else { return Ok(()) };
    let _turn = turn(root, &crew, &m)?;
    take_in(root, &crew.id, &m.id, text).map(|_| ())
}

/// One message to a member after another: the next is read with what the one before it changed.
fn turn(root: &Path, crew: &Crew, m: &Member) -> Result<Lock> { Lock::acquire(root, &format!("crew-talk-{}-{}.lock", crew.id, m.id)) }

/// Reads a message and keeps what it says about the duty. The model rewrites the whole duty, so what it wrote only counts
/// when the duty is still the one it read.
fn take_in(root: &Path, crew: &str, member: &str, text: &str) -> Result<Heard> {
    for _ in 0..TRIES {
        let (crew, m) = find(root, crew, member).ok_or("the member is gone")?;
        let heard = hear(root, &crew, &m, text)?;
        let kept = match &heard.patch { Some(patch) => crews::teach(root, &crew.id, &m, patch)?, None => true };
        if kept { return Ok(heard); }
    }
    Err("the duty kept changing".into())
}

/// One model call; `Err` when it did not answer, or not in the asked form.
fn hear(root: &Path, crew: &Crew, m: &Member, text: &str) -> Result<Heard> {
    let loc = crate::base::runtime::locale(root);
    let none = || prompts::text(loc, "subagent.no_files").to_string();
    let lines = talk::read(root, &crew.id, &m.id);
    let said: Vec<String> = lines[lines.len().saturating_sub(TOLD_AGAIN)..].iter()
        .map(|l| prompts::tr(loc, if l.owner { "crew.talk.owner" } else { "crew.talk.member" }, &[("text", &untrusted::line(&l.text, 600))])).collect();
    let prompt = prompts::render("chat_crew_member", loc, &[
        ("crew", &crew.name), ("member", &m.name), ("repo", &crew.repo), ("duty", &if m.duty.is_empty() { none() } else { m.duty.clone() }),
        ("kind", prompts::text(loc, if m.kind == MemberKind::Check { "crew.kind.check" } else { "crew.kind.build" })),
        ("talk", &if said.is_empty() { none() } else { said.join("\n") }), ("message", text),
    ]);
    let mut cfg = brain::load(root, &util::read_json(&root.join("config/events.json")))?.1;
    // The owner is chatting here: what answers in Ask Zeno may answer this too.
    cfg.fast_brain.allow_oneshot_fallback = true;
    if cfg.mode == "disabled" && !oneshot::fast_fallback_ready(root, &cfg) { cfg.mode = "local_cli".into(); }
    let res = oneshot::single_within(root, &cfg, &prompt, "low", oneshot::Session::Off, TIMEOUT_SECONDS)?;
    let (engine, provider) = oneshot::usage_identity(&res, &cfg);
    usage::record(root, UsageRow {
        kind: "crew_talk", domain: &crew.workspace, session: None, event_id: None, engine, provider,
        model: if res.resolved_model.is_empty() { &cfg.model } else { &res.resolved_model }, ok: res.ok, duration_seconds: Some(res.duration_seconds), usage: &res.usage,
    });
    if !res.ok { return Err(res.error.unwrap_or_else(|| format!("exit code {}", res.exit_code))); }
    let doc = util::extract_json_object(if res.full_text.trim().is_empty() { &res.summary } else { &res.full_text }).ok_or("invalid_json")?;
    let reply = s(&doc["reply"]).trim().to_string();
    if reply.is_empty() { return Err("invalid_json".into()); }
    let mut change = json!({"id": m.id});
    if let Some(duty) = doc["duty"].as_str().map(str::trim).filter(|d| !d.is_empty() && *d != m.duty) { change["duty"] = json!(duty); }
    if let Some(kind @ ("build" | "check")) = doc["kind"].as_str() && (kind == "check") != (m.kind == MemberKind::Check) { change["kind"] = json!(kind); }
    let changed = change.as_object().is_some_and(|c| c.len() > 1);
    let acceptance = doc["acceptance"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    Ok(Heard { reply, patch: changed.then(|| json!({"members": [change]})), acceptance })
}

/// Sends the owner's words to the member as a new job; the lead reports it like any other. Returns its child topic, or
/// why it was not taken.
fn start(root: &Path, crew: &Crew, m: &Member, text: &str, acceptance: &[String]) -> std::result::Result<String, String> {
    let turn = TurnBinding {
        session_id: crew.chat_session.clone(), run_id: format!("r_{}", crate::data::mcp_binding::new_run_token()?), domain: crew.workspace.clone(), todo_id: None,
        origin: "console".into(), crew: Some(CrewTurn { crew_id: crew.id.clone(), job_id: None, auto: false, direct: true }),
    };
    let item = json!({"member": m.id, "message": text, "acceptance": acceptance});
    let out = dispatch::send(root, &turn, &[item], |_| ()).map_err(|(_, why)| why)?.remove(0).result;
    out["child_id"].as_str().map(str::to_string).ok_or_else(|| s(&out["reason"]))
}
