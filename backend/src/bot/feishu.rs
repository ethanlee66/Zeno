//! Feishu private assistant Bot transport (`lark-cli` long-lived WebSocket + interactive cards).
//! Strictly restricted to 1:1 private chat (`p2p`) with `owner_open_id`.
use crate::{i18n::{Locale, tr}, runtime::locale};
use super::{BotConfig, BotTransport, cards, domain_allowed, restricted_domain};
use crate::{
    chat::{self, ChatTicket, MAIN_SESSION_ID, MainEventInput},
    events::{self, redact}, proposals::{self, ActionProposal},
    runtime::{self, ChildGroup}, todos::Todos, tz, util::{self, Lock, Result, s},
};
use chrono::{Duration as ChronoDuration, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque, io::{BufRead, BufReader, Read},
    path::{Path, PathBuf}, process::Stdio,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant},
};

const MAX_SEEN_IDS: usize = 600;
const CONSUMERS_FILE: &str = "state/bot_consumers.json";

pub struct FeishuTransport { root: PathBuf, profile: String }

impl FeishuTransport {
    pub fn new(root: &Path, profile: impl Into<String>) -> Self { Self { root: root.to_path_buf(), profile: profile.into() } }

    fn run_lark(&self, args: &[&str], stdin: Option<&str>, timeout_secs: f64) -> Result<Value> {
        let mut cmd = vec!["lark-cli".to_string()];
        let prof = self.profile.trim();
        if !prof.is_empty() { cmd.extend(["--profile".into(), prof.into()]); }
        cmd.extend(args.iter().map(|a| (*a).into()));
        let out = runtime::run(&self.root, &cmd, timeout_secs, None, stdin);
        let stdout = out.stdout.trim();
        let parsed: Value = serde_json::from_str(stdout).unwrap_or_else(|_| json!({}));
        if out.code != 0 || parsed["ok"] == false {
            let err = [s(&parsed["error"]["message"]), s(&parsed["error"]), out.stderr.trim().into(), stdout.into()]
                .into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| format!("lark-cli exited with code {}", out.code));
            return Err(redact(&err, 240));
        }
        Ok(parsed)
    }

    fn send_interactive(&self, subcmd: &str, id_flag: &str, id_val: &str, card: &Value, idem: Option<&str>) -> Result<Option<String>> {
        let card_str = serde_json::to_string(card).map_err(|e| e.to_string())?;
        let key = idem.map(str::trim).filter(|k| !k.is_empty()).map(|k| k.chars().take(48).collect::<String>());
        let mut args = vec!["im", subcmd, "--as", "bot", id_flag, id_val, "--msg-type", "interactive", "--content", "-"];
        if let Some(ref k) = key { args.extend(["--idempotency-key", k.as_str()]); }
        let id = pick(&self.run_lark(&args, Some(&card_str), 25.0)?, &["/data/message_id", "/message_id", "/data/id", "/id"]);
        Ok((!id.is_empty()).then_some(id))
    }

    fn post_json(&self, args: &[&str], body: &Value) -> Result<()> {
        self.run_lark(args, Some(&serde_json::to_string(body).map_err(|e| e.to_string())?), 20.0)?;
        Ok(())
    }
}

impl BotTransport for FeishuTransport {
    fn send_card(&self, owner_open_id: &str, card: &Value, idem: Option<&str>) -> Result<Option<String>> {
        self.send_interactive("+messages-send", "--user-id", owner_open_id, card, idem)
    }
    fn reply_card(&self, message_id: &str, card: &Value, idem: Option<&str>) -> Result<Option<String>> {
        self.send_interactive("+messages-reply", "--message-id", message_id, card, idem)
    }
    fn patch_card(&self, message_id: &str, card: &Value) -> Result<()> {
        let card_str = serde_json::to_string(card).map_err(|e| e.to_string())?;
        self.post_json(&["im", "messages", "patch", "--as", "bot", "--message-id", message_id, "--data", "-"], &json!({"content": card_str}))
    }
    fn update_card_by_token(&self, token: &str, card: &Value) -> Result<()> {
        self.post_json(&["api", "POST", "/open-apis/interactive/v1/card/update", "--as", "bot", "--data", "-"], &json!({"token": token, "card": card}))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthorizedMessage {
    pub message_id: String,
    pub chat_id: String,
    pub sender_id: String,
    pub text: String,
    /// Image / file / sticker / card etc. (anything without plain `text`): never forwarded to the AI.
    pub non_text: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthorizedCardAction {
    pub event_id: String,
    pub message_id: String,
    pub chat_id: String,
    pub operator_id: String,
    pub token: String,
    pub action_tag: String,
    pub action_value: Value,
}

fn pick(v: &Value, ptrs: &[&str]) -> String {
    ptrs.iter().filter_map(|p| v.pointer(p).map(s)).map(|t| t.trim().to_string()).find(|t| !t.is_empty()).unwrap_or_default()
}

fn owner_id(cfg: &BotConfig) -> Option<&str> {
    let owner = cfg.feishu.owner_open_id.trim();
    owner.starts_with("ou_").then_some(owner)
}

/// Extracts plain text from `content`; JSON objects without non-empty `text` yield `None`.
fn parse_text_content(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(trimmed) {
            return obj.get("text").map(s).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        }
    }
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Strictly validates an incoming `im.message.receive_v1` event (human sender, p2p chat, exact owner).
pub fn authorize_message(cfg: &BotConfig, raw: &Value) -> Option<AuthorizedMessage> {
    let owner = owner_id(cfg)?;
    if matches!(pick(raw, &["/sender_type", "/event/sender/sender_type"]).as_str(), "bot" | "app")
        || pick(raw, &["/chat_type", "/event/message/chat_type"]) != "p2p" { return None; }
    let sender_id = pick(raw, &["/sender_id", "/event/sender/sender_id/open_id"]);
    let message_id = pick(raw, &["/message_id", "/id", "/event/message/message_id"]);
    if sender_id != owner || message_id.is_empty() { return None; }
    let chat_id = pick(raw, &["/chat_id", "/event/message/chat_id"]);
    let msg_type = pick(raw, &["/message_type", "/msg_type", "/event/message/message_type"]);
    let parsed = parse_text_content(&pick(raw, &["/content", "/event/message/content"]));
    let non_text = (!msg_type.is_empty() && msg_type != "text") || parsed.is_none();
    Some(AuthorizedMessage { message_id, chat_id, sender_id, non_text, text: if non_text { String::new() } else { parsed.unwrap_or_default() } })
}

/// Strictly validates an incoming `card.action.trigger` event (`operator_id == owner_open_id`).
pub fn authorize_card_action(cfg: &BotConfig, raw: &Value) -> Option<AuthorizedCardAction> {
    let owner = owner_id(cfg)?;
    let operator_id = pick(raw, &["/operator_id", "/event/operator/open_id", "/operator/open_id"]);
    if operator_id != owner { return None; }
    let val_raw = if !raw["action_value"].is_null() { &raw["action_value"] } else { &raw["event"]["action"]["value"] };
    let action_value = match val_raw {
        Value::String(text) => serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!({})),
        Value::Object(_) => val_raw.clone(),
        _ => json!({}),
    };
    Some(AuthorizedCardAction {
        event_id: pick(raw, &["/event_id", "/header/event_id"]),
        message_id: pick(raw, &["/message_id", "/event/context/open_message_id"]),
        chat_id: pick(raw, &["/chat_id", "/event/context/open_chat_id"]),
        operator_id, token: pick(raw, &["/token", "/event/token"]),
        action_tag: pick(raw, &["/action_tag", "/event/action/tag"]), action_value,
    })
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct SeenState { ids: Vec<String>, updated_at: String }

/// Records every non-empty key; returns `false` (duplicate) when ANY of them was seen before.
fn mark_seen_all(root: &Path, keys: &[String]) -> bool {
    let keys: Vec<&str> = keys.iter().map(|k| k.trim()).filter(|k| !k.is_empty()).collect();
    if keys.is_empty() { return true; }
    let Ok(_lock) = Lock::acquire(root, "bot-seen.lock") else { return true };
    let path = root.join("state/bot_seen.json");
    let mut state: SeenState = util::read_typed(&path).ok().flatten().unwrap_or_default();
    let fresh = !keys.iter().any(|k| state.ids.iter().any(|v| v == k));
    for k in keys {
        if !state.ids.iter().any(|v| v == k) { state.ids.push(k.to_string()); }
    }
    state.ids = util::retained_tail(state.ids, MAX_SEEN_IDS);
    state.updated_at = util::iso_now();
    let _ = util::write_typed(&path, &state);
    fresh
}

/// Dedup keys for a card callback: event id plus click identity (token, or message + act + target).
fn card_action_dedup_keys(act: &AuthorizedCardAction) -> Vec<String> {
    let mut keys = vec![];
    if !act.event_id.is_empty() { keys.push(format!("card:{}", act.event_id)); }
    if !act.token.is_empty() {
        keys.push(format!("card-tok:{}", util::sha256(&act.token, 24)));
    } else {
        let target = pick(&act.action_value, &["/id", "/todo_id"]);
        keys.push(format!("card-act:{}|{}|{target}", act.message_id, s(&act.action_value["act"])));
    }
    keys
}

fn read_bot_state(root: &Path) -> Value {
    util::read_json_opt(&root.join("state/bot_state.json")).ok().flatten().unwrap_or_else(|| json!({}))
}

fn write_bot_state(root: &Path, mutate: impl FnOnce(&mut Value)) {
    let Ok(_lock) = Lock::acquire(root, "bot-state.lock") else { return };
    let mut state = read_bot_state(root);
    if !state.is_object() { state = json!({}); }
    mutate(&mut state);
    state["updated_at"] = json!(util::iso_now());
    let _ = util::write_json(&root.join("state/bot_state.json"), &state);
}

fn current_focus_domain(root: &Path, cfg: &BotConfig) -> String {
    if let Some(only) = restricted_domain(root, cfg) { return only; }
    let saved = s(&read_bot_state(root)["focus_domain"]).trim().to_string();
    if !saved.is_empty() { return saved; }
    Some(cfg.feishu.default_domain.trim()).filter(|d| !d.is_empty()).unwrap_or("all").into()
}

fn domain_label(root: &Path, domain: &str) -> String {
    if domain == "all" { tr(locale(root), "bot.all_domains", &[]) } else { super::domain_label(root, domain) }
}

fn pending_session_proposals(root: &Path) -> Vec<ActionProposal> {
    // `list`'s second filter is todo_id, not status: filter status here.
    let Ok(val) = proposals::list(root, None, None, None) else { return vec![] };
    serde_json::from_value::<Vec<ActionProposal>>(val["proposals"].clone())
        .unwrap_or_default().into_iter().filter(|p| p.status == "pending_approval" && p.group_id.is_none()).collect()
}

fn format_status_summary(root: &Path, focus: &str, only: Option<&str>) -> String {
    let store = Todos::new(root);
    let loc = locale(root);
    let Ok(reg) = store.registry() else { return tr(loc, "bot.registry_unreadable", &[]) };
    let mut lines = vec![tr(loc, "bot.status.focus", &[("domain", &domain_label(root, focus))])];
    for d in reg.domains.iter().filter(|d| only.is_none_or(|o| o == d.id)) {
        let open = store.list(&d.id, false).unwrap_or_default();
        let overdue = open.iter().filter(|t| t.overdue).count();
        let p0 = open.iter().filter(|t| t.priority.as_deref() == Some("P0")).count();
        lines.push(tr(loc, "bot.status.domain_line", &[("label", &d.label), ("id", &d.id), ("open", &open.len().to_string()), ("p0", &p0.to_string()), ("overdue", &overdue.to_string())]));
    }
    let pending = pending_session_proposals(root).iter().filter(|p| only.is_none_or(|o| o == p.domain)).count();
    lines.push(tr(loc, "bot.status.pending_sessions", &[("n", &pending.to_string())]));
    lines.join("\n")
}

fn format_today_summary(root: &Path, only: Option<&str>) -> String {
    let store = Todos::new(root);
    let loc = locale(root);
    let Ok(reg) = store.registry() else { return tr(loc, "bot.todos_unreadable", &[]) };
    let (mut triage, mut active) = (vec![], vec![]);
    for d in reg.domains.iter().filter(|d| only.is_none_or(|o| o == d.id)) {
        for t in store.list(&d.id, false).unwrap_or_default() {
            let prio = t.priority.as_deref().unwrap_or("P2");
            let due = t.due.as_deref().map(|v| tr(loc, "bot.today.due", &[("due", v)])).unwrap_or_default();
            let row = format!("- [{}] `{prio}` {}{due}", d.short_label, util::clean(&t.text).chars().take(60).collect::<String>());
            if t.section_key == Some("triage") { triage.push(row); }
            else if t.section_key == Some("active") || t.overdue || prio == "P0" { active.push(row); }
        }
    }
    let fmt_list = |key: &str, rows: Vec<String>| tr(loc, "bot.today.list", &[
        ("title", &tr(loc, key, &[])), ("n", &rows.len().to_string()), ("rows", &rows.into_iter().take(8).collect::<Vec<_>>().join("\n")),
    ]);
    let mut sections = vec![if triage.is_empty() { tr(loc, "bot.today.triage_empty", &[]) } else { fmt_list("bot.today.triage", triage) }];
    if !active.is_empty() { sections.push(fmt_list("bot.today.active", active)); }
    let pending = pending_session_proposals(root).iter().filter(|p| only.is_none_or(|o| o == p.domain)).count();
    if pending > 0 { sections.push(tr(loc, "bot.today.pending_sessions", &[("n", &pending.to_string())])); }
    sections.join("\n\n")
}

fn help_markdown(root: &Path) -> String {
    let domains = Todos::new(root).registry()
        .map(|r| r.domains.into_iter().map(|d| format!("`{}`({})", d.id, d.short_label)).collect::<Vec<_>>().join(if locale(root) == Locale::En { ", " } else { "、" }))
        .unwrap_or_default();
    tr(locale(root), "bot.help", &[("domains", &domains)])
}

fn log_delivery_failure(root: &Path, what: &str, err: &str) {
    events::log_error(root, &format!("Feishu bot {what} failed: {}", redact(err, 180)));
}
fn reply_logged(root: &Path, transport: &dyn BotTransport, msg_id: &str, card: &Value, what: &str) -> Option<String> {
    transport.reply_card(msg_id, card, None).map_err(|e| log_delivery_failure(root, what, &e)).ok().flatten()
}
fn send_logged(root: &Path, transport: &dyn BotTransport, target: &str, card: &Value, what: &str) {
    if let Err(e) = transport.send_card(target, card, None) { log_delivery_failure(root, what, &e); }
}

/// Handles a single authorized owner message using `transport`.
pub fn handle_owner_message(root: &Path, cfg: &BotConfig, transport: &dyn BotTransport, msg: &AuthorizedMessage) {
    let loc = locale(root);
    let t = |key: &str| tr(loc, key, &[]);
    let reply = |card: &Value, what: &str| reply_logged(root, transport, &msg.message_id, card, what);
    let reply_md = |title: &str, body: &str, what: &str| { reply(&cards::reply_card(loc, title, None, body, None), what); };
    if msg.non_text {
        return reply_md(&t("bot.title"), &t("bot.text_only"), "non-text hint reply");
    }
    let text = crate::legacy::bot_command(msg.text.trim());
    if text.is_empty() { return; }
    write_bot_state(root, |st| {
        st["last_message_at"] = json!(util::iso_now());
        st["messages_handled"] = json!(st["messages_handled"].as_u64().unwrap_or(0) + 1);
    });
    let only = restricted_domain(root, cfg);
    if only.as_deref() == Some("") {
        return events::log_error(root, "Feishu bot ignored a message: allow_all_domains=false but default_domain cannot be resolved");
    }

    let send_batch = |batch: Vec<Value>, title: &str, empty: &str, tag: &str| {
        if batch.is_empty() { return reply_md(title, empty, &format!("{tag} reply")); }
        for card in batch.into_iter().take(5) { send_logged(root, transport, &cfg.feishu.owner_open_id, &card, &format!("{tag} card push")); }
    };
    match text {
        "/help" | "帮助" => return reply_md(&t("bot.help.title"), &help_markdown(root), "/help reply"),
        "/status" => return reply_md(&t("bot.status.title"), &format_status_summary(root, &current_focus_domain(root, cfg), only.as_deref()), "/status reply"),
        "/today" => return reply_md(&t("bot.today.title"), &format_today_summary(root, only.as_deref()), "/today reply"),
        "/tasks" => {
            let list = pending_session_proposals(root).into_iter()
                .filter(|p| domain_allowed(root, cfg, Some(&p.domain)))
                .map(|p| cards::session_proposal_card(loc, &p, &domain_label(root, &p.domain), None)).collect();
            return send_batch(list, &t("bot.sessions.batch_title"), &t("bot.sessions.batch_empty"), "/tasks");
        }
        "/evo" => {
            let list = crate::evolution::list_all(root, Some("pending_approval")).into_iter()
                .filter(|p| domain_allowed(root, cfg, Some(&p.scope)))
                .map(|p| cards::evolution_proposal_card(loc, &p, None)).collect();
            return send_batch(list, &t("bot.evo.batch_title"), &t("bot.evo.batch_empty"), "/evo");
        }
        _ => {}
    }

    let (mut focus_domain, mut prompt_text) = (current_focus_domain(root, cfg), text.to_string());
    if let Some(rest) = text.strip_prefix("/domain") {
        let mut parts = rest.trim().splitn(2, char::is_whitespace);
        let (target_raw, tail) = (parts.next().unwrap_or("").trim(), parts.next().unwrap_or("").trim());
        let resolved = if target_raw.is_empty() || target_raw == "all" { Some("all".into()) } else { Todos::new(root).lookup(target_raw).ok().flatten() };
        let Some(dom) = resolved else {
            reply(&cards::error_card(loc, &tr(loc, "bot.domain.unknown", &[("domain", target_raw)])), "/domain error reply");
            return;
        };
        if let Some(ref only_dom) = only {
            if &dom != only_dom {
                reply(&cards::error_card(loc, &tr(loc, "bot.domain.restricted", &[("label", &domain_label(root, only_dom)), ("id", only_dom)])), "/domain restricted reply");
                return;
            }
        }
        focus_domain = dom.clone();
        if tail.is_empty() {
            write_bot_state(root, |st| st["focus_domain"] = json!(dom));
            return reply_md(&t("bot.domain.switched.title"), &tr(loc, "bot.domain.switched", &[("label", &domain_label(root, &focus_domain))]), "/domain reply");
        }
        prompt_text = tail.to_string();
    }
    if let Some(only_dom) = only { focus_domain = only_dom; }

    let dom_label = domain_label(root, &focus_domain);
    let placeholder_id = reply(&cards::thinking_card(loc, &dom_label), "thinking placeholder reply");
    let mut body = json!({"session_id": MAIN_SESSION_ID, "domain": focus_domain, "message": prompt_text, "channel": "feishu_bot", "stream": false});
    if let Some(ov) = cfg.feishu.engine_override.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        if ov == "fast_brain" { body["engine"] = json!("fast_brain"); }
        else { body["engine"] = json!("local_cli"); body["provider"] = json!(ov); }
    }
    let ticket = ChatTicket::new(&body);
    let (status, resp) = chat::ask_sync_ticketed(root, &body, &ticket).unwrap_or_else(|e| (500, json!({"ok": false, "error": e})));
    let final_card = if status == 200 && resp["ok"] == true {
        let answer = chat::strip_choice_block(&s(&resp["full_text"]));
        let (model, persona) = (s(&resp["model"]), s(&resp["persona"]["label"]));
        let subtitle = if persona.is_empty() { dom_label.clone() } else { format!("{persona} · {dom_label}") };
        let dur = resp["duration_seconds"].as_f64().unwrap_or(0.0);
        let footer = if model.is_empty() { tr(loc, "bot.footer", &[("sub", &subtitle)]) }
            else { tr(loc, "bot.footer_model", &[("sub", &subtitle), ("model", &model), ("dur", &format!("{dur:.1}"))]) };
        cards::reply_card(loc, "Zeno", Some(&subtitle), &answer, Some(&footer))
    } else {
        cards::error_card(loc, &action_error(&resp, &t("bot.reply_failed")))
    };

    let patched = placeholder_id.as_deref().is_some_and(|mid| {
        transport.patch_card(mid, &final_card).map_err(|e| log_delivery_failure(root, "final answer patch", &e)).is_ok()
    });
    if !patched { reply(&final_card, "final answer reply"); }
    for raw_p in resp["proposals"].as_array().into_iter().flatten() {
        if let Ok(p) = serde_json::from_value::<ActionProposal>(raw_p.clone()) {
            if p.status == "pending_approval" && domain_allowed(root, cfg, Some(&p.domain)) {
                send_logged(root, transport, &cfg.feishu.owner_open_id, &cards::session_proposal_card(loc, &p, &domain_label(root, &p.domain), None), "task proposal push");
            }
        }
    }
    // Task groups are approved as a whole in the console: Feishu only gets an informational card.
    for v in resp["task_groups"].as_array().into_iter().flatten() {
        let (Ok(g), Ok(children)) = (serde_json::from_value::<crate::task_groups::TaskGroup>(v["group"].clone()), serde_json::from_value::<Vec<ActionProposal>>(v["children"].clone())) else { continue };
        if domain_allowed(root, cfg, g.single_domain()) {
            send_logged(root, transport, &cfg.feishu.owner_open_id, &cards::task_group_card(loc, &g, &super::group_label(root, &g), &children, None), "task group push");
        }
    }
}

struct CardCtx<'a> { root: &'a Path, transport: &'a dyn BotTransport, act: &'a AuthorizedCardAction }

impl CardCtx<'_> {
    fn update(&self, card: &Value) {
        if !self.act.token.is_empty() {
            match self.transport.update_card_by_token(&self.act.token, card) {
                Ok(()) => return,
                Err(e) => log_delivery_failure(self.root, "card update by token", &e),
            }
        }
        if !self.act.message_id.is_empty() {
            if let Err(e) = self.transport.patch_card(&self.act.message_id, card) { log_delivery_failure(self.root, "card patch", &e); }
        } else if self.act.token.is_empty() {
            log_delivery_failure(self.root, "card update", "no callback token or message id");
        }
    }

    fn finish_proposal<T>(&self, op: (bool, &str), res: Result<(u16, Value)>, updated: Option<T>, render: impl FnOnce(&T) -> (String, Value), on_ok: impl FnOnce(&T)) {
        let (is_reject, label) = op;
        let loc = locale(self.root);
        let (code, resp) = res.unwrap_or_else(|e| (500, json!({"ok": false, "error": e})));
        let ok = code == 200 && resp["ok"] == true;
        let Some(item) = updated else {
            let msg = if !is_reject && ok { tr(loc, "bot.approved_unreadable", &[]) }
                else { format!("{label}{}{}", if loc == Locale::En { ": " } else { "：" }, action_error(&resp, &tr(loc, "bot.proposal_missing", &[]))) };
            return self.update(&cards::error_card(loc, &msg));
        };
        let (status, mut card) = render(&item);
        if is_reject && (!ok || status != "rejected") {
            card = cards::with_notice(card, &tr(loc, "bot.reject_noop", &[("status", &status), ("error", &action_error(&resp, &tr(loc, "bot.reject_not_allowed", &[])))]));
        } else if !is_reject && !ok {
            card = cards::with_notice(card, &tr(loc, "bot.approve_failed", &[("error", &action_error(&resp, label))]));
        }
        self.update(&card);
        if !is_reject && ok { on_ok(&item); }
    }
}

fn action_error(resp: &Value, fallback: &str) -> String {
    let err = s(&resp["error"]);
    if err.is_empty() { fallback.to_string() } else { err }
}

/// Domain an incoming card action would act on, taken from stored target where possible.
fn card_action_domains(root: &Path, kind: &str, value: &Value) -> Vec<Option<String>> {
    let id = s(&value["id"]);
    match kind {
        "session_approve" | "session_reject" | "auto_stop" => {
            let domain = s(&value["domain"]);
            vec![Some(domain.clone()), proposals::read_proposal(root, &domain, &id).ok().flatten().map(|p| p.domain)]
        }
        "evo_approve" | "evo_reject" => vec![crate::evolution::read(root, &id).ok().flatten().map(|p| p.scope)],
        "todo_done" | "todo_snooze_1h" => vec![Some(s(&value["domain"]))],
        _ => vec![None],
    }
}

fn handle_todo_card_action(ctx: &CardCtx<'_>, snooze: bool) {
    let v = &ctx.act.action_value;
    let (domain, todo_id, msg, rkind) = (s(&v["domain"]), s(&v["todo_id"]), s(&v["message"]), s(&v["kind"]));
    let label = { let l = s(&v["domain_label"]); if l.is_empty() { domain_label(ctx.root, &domain) } else { l } };
    let loc = locale(ctx.root);
    let (patch, ok_note, err_prefix) = if snooze {
        let now = Local::now().fixed_offset();
        let target = (now.with_timezone(&tz::display_offset(ctx.root, now.timestamp())) + ChronoDuration::hours(1))
            .format("%Y-%m-%dT%H:%M").to_string();
        (json!({"snooze": target}), tr(loc, "bot.snoozed", &[("target", &target)]), tr(loc, "bot.snooze_failed", &[]))
    } else {
        (json!({"done": true}), tr(loc, "bot.done", &[]), tr(loc, "bot.update_failed", &[]))
    };
    let colon = if loc == Locale::En { ": " } else { "：" };
    let note = match Todos::new(ctx.root).update(&domain, &todo_id, &patch) {
        Ok(r) if r["ok"] == true => ok_note,
        Ok(r) => format!("{err_prefix}{colon}{}", s(&r["error"])),
        Err(e) => format!("{err_prefix}{colon}{}", redact(&e, 120)),
    };
    ctx.update(&cards::reminder_card(loc, &domain, &label, &todo_id, &rkind, &msg, Some(&note)));
}

/// Handles an authorized interactive card callback button click.
pub fn handle_card_action(root: &Path, cfg: &BotConfig, transport: &dyn BotTransport, act: &AuthorizedCardAction) {
    let kind = crate::legacy::bot_card_action(&s(&act.action_value["act"])).to_string();
    if kind.is_empty() { return; }
    let ctx = CardCtx { root, transport, act };
    let pinned = restricted_domain(root, cfg);
    if pinned.as_deref() == Some("") {
        return events::log_error(root, &format!("Feishu bot ignored card action {kind}: default_domain cannot be resolved"));
    }
    if let Some(only) = pinned {
        if !card_action_domains(root, &kind, &act.action_value).iter().all(|d| domain_allowed(root, cfg, d.as_deref())) {
            events::log_warn(root, &format!("Feishu bot refused cross-domain card action {kind} (restricted to {only})"));
            let loc = locale(root);
            return ctx.update(&cards::error_card(loc, &tr(loc, "bot.card_restricted", &[("domain", &domain_label(root, &only))])));
        }
    }
    write_bot_state(root, |st| {
        st["last_action_at"] = json!(util::iso_now());
        st["actions_handled"] = json!(st["actions_handled"].as_u64().unwrap_or(0) + 1);
    });

    let v = &act.action_value;
    match kind.as_str() {
        "session_approve" | "session_reject" => {
            let (domain, id, is_reject) = (s(&v["domain"]), s(&v["id"]), kind == "session_reject");
            let res = if is_reject { proposals::reject(root, &json!({"domain": domain, "id": id})) }
                else { proposals::approve_session(root, &json!({"domain": domain, "id": id, "confirm": true, "expected_hash": s(&v["hash"])})) };
            let (label, updated) = (domain_label(root, &domain), proposals::read_proposal(root, &domain, &id).ok().flatten());
            ctx.finish_proposal(
                (is_reject, &tr(locale(root), if is_reject { "bot.session_reject_failed" } else { "bot.session_approve_failed" }, &[])), res, updated,
                |p| (p.status.clone(), cards::session_proposal_card(locale(root), p, &label, None)),
                |p| {
                    let _ = chat::append_main_event(root, MainEventInput {
                        kind: "bot_action".into(), domain: Some(domain.clone()), ref_id: Some(format!("session-approve:{id}")),
                        title: format!("已在飞书批准启动任务会话 · {}", p.payload.repo_name), body: format!("任务：{}", p.payload.title), proposal_ids: vec![id.clone()],
                    });
                },
            );
        }
        "evo_approve" | "evo_reject" => {
            let (id, is_reject) = (s(&v["id"]), kind == "evo_reject");
            let res = if is_reject { crate::evolution::reject_api(root, &json!({"id": id})) }
                else {
                    // One-click approval carries the single op it showed; a proposal that has since grown more ops
                    // fails the hash check instead of approving content the card never displayed.
                    let mut body = json!({"id": id, "confirm": true, "content_hash": s(&v["hash"])});
                    if v["op_ids"].is_array() { body["op_ids"] = v["op_ids"].clone(); }
                    crate::evolution::approve_api(root, &body)
                };
            let updated = crate::evolution::read(root, &id).ok().flatten();
            ctx.finish_proposal(
                (is_reject, &tr(locale(root), if is_reject { "bot.evo_reject_failed" } else { "bot.evo_approve_failed" }, &[])), res, updated,
                |p| (p.status.clone(), cards::evolution_proposal_card(locale(root), p, None)), |_| {},
            );
        }
        "auto_stop" => {
            let (domain, id, loc) = (s(&v["domain"]), s(&v["id"]), locale(root));
            let res = crate::auto_mode::stop_api(root, &json!({"domain": domain, "id": id}));
            let note = match &res {
                Ok((200, _)) => tr(loc, "bot.auto_stopped", &[]),
                Ok((_, out)) => format!("{}{}", tr(loc, "bot.auto_stop_failed", &[]), action_error(out, "")),
                Err(e) => format!("{}{}", tr(loc, "bot.auto_stop_failed", &[]), redact(e, 120)),
            };
            if let Some(p) = proposals::read_proposal(root, &domain, &id).ok().flatten() {
                ctx.update(&cards::auto_started_card(loc, &p, &domain_label(root, &domain), Some(&note)));
            }
        }
        "todo_done" => handle_todo_card_action(&ctx, false),
        "todo_snooze_1h" => handle_todo_card_action(&ctx, true),
        _ => {}
    }
}

fn stopping(stop: &AtomicBool) -> bool { runtime::cancelled() || stop.load(Ordering::Relaxed) }

fn wait_backoff(seconds: u64, stop: &AtomicBool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !stopping(stop) && Instant::now() < end { std::thread::sleep(Duration::from_millis(100)); }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct ConsumersFile { profile: String, pids: Vec<u32>, updated_at: String }

/// Live `lark-cli event consume` children mirrored to `state/bot_consumers.json` for crash reaping.
struct ConsumerRegistry { root: PathBuf, profile: String, live: Mutex<Vec<(u32, Arc<ChildGroup>)>> }

impl ConsumerRegistry {
    fn new(root: &Path, profile: &str) -> Self {
        Self { root: root.to_path_buf(), profile: profile.into(), live: Mutex::new(vec![]) }
    }
    fn persist(&self, live: &[(u32, Arc<ChildGroup>)]) {
        let pids: Vec<u32> = live.iter().map(|(pid, _)| *pid).collect();
        let doc = ConsumersFile { profile: self.profile.clone(), pids, updated_at: util::iso_now() };
        let _ = util::write_typed(&self.root.join(CONSUMERS_FILE), &doc);
    }
    fn register(&self, pid: u32, group: Arc<ChildGroup>) {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        live.push((pid, group));
        self.persist(&live);
    }
    /// Must be called before the child is reaped so `stop_all` never signals a recycled pgid.
    fn unregister(&self, pid: u32) {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        live.retain(|(p, _)| *p != pid);
        self.persist(&live);
    }
    fn stop_all(&self) {
        let snapshot: Vec<Arc<ChildGroup>> = self.live.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(_, g)| Arc::clone(g)).collect();
        for g in &snapshot { g.terminate_graceful(); }
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.live.lock().unwrap_or_else(|e| e.into_inner()).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let remaining: Vec<Arc<ChildGroup>> = self.live.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(_, g)| Arc::clone(g)).collect();
        for g in &remaining { g.kill_force(); }
    }
    fn clear_file(&self) { let _ = std::fs::remove_file(self.root.join(CONSUMERS_FILE)); }
}

/// True only for a `lark-cli … event consume …` command line running under exactly `profile`.
#[cfg_attr(not(unix), allow(dead_code))]
fn is_bot_consumer_cmdline(cmdline: &str, profile: &str) -> bool {
    let profile = profile.trim();
    if profile.is_empty() { return false; }
    let tokens: Vec<&str> = cmdline.split_whitespace().collect();
    tokens.iter().any(|t| t.contains("lark-cli"))
        && tokens.windows(2).any(|w| w == ["event", "consume"])
        && tokens.windows(2).any(|w| w == ["--profile", profile])
}

#[cfg(unix)]
fn ps_lookup(pid: u32) -> Option<(i32, String)> {
    let out = std::process::Command::new("ps").args(["-o", "pgid=,command=", "-p", &pid.to_string()])
        .stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (pgid, cmd) = text.lines().find(|l| !l.trim().is_empty())?.trim().split_once(char::is_whitespace)?;
    Some((pgid.trim().parse().ok()?, cmd.trim().to_string()))
}

#[cfg(unix)]
fn signal_verified_consumer(pid: u32, profile: &str, signal: i32) -> bool {
    let Some((pgid, cmd)) = ps_lookup(pid) else { return false };
    if !is_bot_consumer_cmdline(&cmd, profile) { return false; }
    let target = if pgid == pid as i32 { -(pid as i32) } else { pid as i32 };
    unsafe { libc::kill(target, signal); }
    true
}

/// Kills orphaned consumers recorded by a previous (crashed) bot process under the same bot profile.
fn reap_stale_consumers(root: &Path) {
    let path = root.join(CONSUMERS_FILE);
    #[cfg(unix)]
    {
        let Some(doc) = util::read_typed::<ConsumersFile>(&path).ok().flatten() else { return };
        let killed: Vec<u32> = doc.pids.into_iter()
            .filter(|&p| p > 1 && p <= i32::MAX as u32 && signal_verified_consumer(p, &doc.profile, libc::SIGTERM))
            .collect();
        if !killed.is_empty() {
            std::thread::sleep(Duration::from_millis(500));
            killed.iter().for_each(|&pid| { signal_verified_consumer(pid, &doc.profile, libc::SIGKILL); });
            events::log(root, &format!("Feishu bot reaped {} stale lark-cli consumer(s)", killed.len()));
        }
    }
    let _ = std::fs::remove_file(path);
}

fn spawn_event_consumer(root: &Path, profile: &str, event_key: &'static str, tx: mpsc::SyncSender<Value>, stop: &AtomicBool, registry: &ConsumerRegistry) {
    let mut backoff = 3u64;
    while !stopping(stop) {
        let env_map = runtime::environment(root);
        let mut cmd = crate::platform::command("lark-cli", runtime::env_get(&env_map, "PATH"));
        if !profile.trim().is_empty() { cmd.args(["--profile", profile.trim()]); }
        cmd.args(["event", "consume", event_key, "--as", "bot"]).envs(env_map)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::platform::configure_child(&mut cmd);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                events::log_warn(root, &format!("Feishu bot consumer {event_key} spawn failed: {}", redact(&e.to_string(), 160)));
                wait_backoff(backoff, stop);
                backoff = (backoff * 2).min(300);
                continue;
            }
        };
        let (pid, started) = (child.id(), Instant::now());
        let group = Arc::new(ChildGroup::track_child(&child));
        registry.register(pid, Arc::clone(&group));
        let stderr = child.stderr.take().unwrap();
        let err_thread = std::thread::spawn(move || {
            let (mut reader, mut tail, mut buf) = (BufReader::new(stderr), VecDeque::with_capacity(4096), [0u8; 1024]);
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 { break; }
                tail.extend(&buf[..n]);
                while tail.len() > 4096 { tail.pop_front(); }
            }
            String::from_utf8_lossy(&tail.into_iter().collect::<Vec<u8>>()).into_owned()
        });
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        while !stopping(stop) {
            let mut line = String::new();
            match reader.by_ref().take(2 * 1024 * 1024 + 1).read_line(&mut line) {
                Ok(0) | Err(_) => break,
                _ if line.len() > 2 * 1024 * 1024 => break,
                _ => {}
            }
            if let Ok(raw) = serde_json::from_str::<Value>(line.trim()) {
                if raw.is_object() && tx.try_send(raw).is_err() {
                    events::log_warn(root, &format!("Feishu bot queue full; dropped {event_key}"));
                }
            }
        }
        drop(child.stdin.take());
        registry.unregister(pid);
        drop(group);
        let (status, stderr_tail) = (child.wait().ok(), err_thread.join().unwrap_or_default());
        if stopping(stop) { break; }
        if started.elapsed().as_secs() >= 300 { backoff = 3; }
        events::log_warn(root, &format!("Feishu bot consumer {event_key} exited ({status:?}); retry in {backoff}s. {}", redact(&stderr_tail, 200)));
        wait_backoff(backoff, stop);
        backoff = (backoff * 2).min(300);
    }
}

fn event_handler_loop(root: &Path, profile: &str, rx: mpsc::Receiver<Value>, stop: &AtomicBool, on_event: impl Fn(&BotConfig, &dyn BotTransport, &Value)) {
    let transport = FeishuTransport::new(root, profile);
    while !stopping(stop) {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(raw) => {
                let live = super::load_config(root);
                if live.enabled && live.feishu.profile.trim() == profile { on_event(&live, &transport, &raw); }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Long-running Feishu private assistant Bot loop (`zeno-event-router --mode feishu-bot`).
pub fn run_daemon(root: &Path, cfg: &BotConfig, dry: bool) -> Result<Value> {
    if !cfg.enabled { return Ok(json!({"ok": true, "enabled": false, "reason": "bot disabled"})); }
    if cfg.feishu.profile.trim().is_empty() || owner_id(cfg).is_none() {
        return Err("config/bot.json 缺少有效的 feishu.profile 或 owner_open_id (ou_...)".into());
    }
    if dry {
        return Ok(json!({"ok": true, "dry_run": true, "provider": "feishu", "profile": cfg.feishu.profile, "owner_open_id": cfg.feishu.owner_open_id, "allow_all_domains": cfg.feishu.allow_all_domains}));
    }
    let Some(_singleton) = Lock::try_acquire(root, "feishu-bot.lock") else {
        events::log_warn(root, "Feishu private bot: another instance already holds feishu-bot.lock; not consuming");
        return Ok(json!({"ok": true, "skipped": true, "reason": "another feishu-bot instance is running"}));
    };
    reap_stale_consumers(root);

    let profile = cfg.feishu.profile.trim().to_string();
    events::log(root, &format!("Feishu private bot starting (profile={profile})"));
    write_bot_state(root, |st| { st["started_at"] = json!(util::iso_now()); st["profile"] = json!(profile); });

    let ((msg_tx, msg_rx), (card_tx, card_rx)) = (mpsc::sync_channel::<Value>(64), mpsc::sync_channel::<Value>(64));
    let (stop, registry) = (AtomicBool::new(false), ConsumerRegistry::new(root, &profile));
    let mut exit_reason = "cancelled";

    std::thread::scope(|scope| {
        let (stop, registry, profile) = (&stop, &registry, profile.as_str());
        scope.spawn(move || spawn_event_consumer(root, profile, "im.message.receive_v1", msg_tx, stop, registry));
        scope.spawn(move || spawn_event_consumer(root, profile, "card.action.trigger", card_tx, stop, registry));
        // Separate handler threads: a minutes-long chat turn must not block approve/reject clicks.
        scope.spawn(move || event_handler_loop(root, profile, msg_rx, stop, |c, tr, raw| {
            if let Some(a) = authorize_message(c, raw).filter(|a| mark_seen_all(root, &[format!("msg:{}", a.message_id)])) {
                handle_owner_message(root, c, tr, &a);
            }
        }));
        scope.spawn(move || event_handler_loop(root, profile, card_rx, stop, |c, tr, raw| {
            if let Some(a) = authorize_card_action(c, raw).filter(|a| mark_seen_all(root, &card_action_dedup_keys(a))) {
                handle_card_action(root, c, tr, &a);
            }
        }));
        while !runtime::cancelled() {
            std::thread::sleep(Duration::from_secs(1));
            let live = super::load_config(root);
            if !live.enabled { exit_reason = "bot disabled"; break; }
            if live.feishu.profile.trim() != profile { exit_reason = "profile changed; restart to apply"; break; }
            if super::profile_conflict(root, profile).is_some() { exit_reason = "profile now conflicts with a domain collector"; break; }
        }
        stop.store(true, Ordering::Relaxed);
        registry.stop_all();
    });
    registry.clear_file();
    let log = if exit_reason.contains("conflicts") { events::log_error } else { events::log };
    log(root, &format!("Feishu private bot stopped: {exit_reason}"));
    Ok(json!({"ok": true, "stopped": true, "reason": exit_reason}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bot::FeishuBotConfig, testkit};

    #[derive(Default)]
    struct MockTransport {
        sent: Mutex<Vec<(String, Value)>>,
        replied: Mutex<Vec<(String, Value)>>,
        patched: Mutex<Vec<(String, Value)>>,
        token_updated: Mutex<Vec<(String, Value)>>,
    }
    impl BotTransport for MockTransport {
        fn send_card(&self, t: &str, c: &Value, _: Option<&str>) -> Result<Option<String>> { self.sent.lock().unwrap().push((t.into(), c.clone())); Ok(Some("om_sent_1".into())) }
        fn reply_card(&self, m: &str, c: &Value, _: Option<&str>) -> Result<Option<String>> { self.replied.lock().unwrap().push((m.into(), c.clone())); Ok(Some("om_reply_1".into())) }
        fn patch_card(&self, m: &str, c: &Value) -> Result<()> { self.patched.lock().unwrap().push((m.into(), c.clone())); Ok(()) }
        fn update_card_by_token(&self, tok: &str, c: &Value) -> Result<()> { self.token_updated.lock().unwrap().push((tok.into(), c.clone())); Ok(()) }
    }

    fn test_cfg() -> BotConfig {
        BotConfig { enabled: true, provider: "feishu".into(), feishu: FeishuBotConfig {
            profile: "personal_bot".into(), owner_open_id: "ou_owner123".into(),
            push_events: vec!["due_soon_15m".into(), "session_proposal".into()], ..Default::default()
        }}
    }
    fn restricted_cfg() -> BotConfig {
        let mut cfg = test_cfg();
        cfg.feishu.allow_all_domains = false;
        cfg.feishu.default_domain = "work".into();
        cfg
    }
    fn owner_msg(id: &str, text: &str) -> AuthorizedMessage {
        AuthorizedMessage { message_id: id.into(), chat_id: "oc_1".into(), sender_id: "ou_owner123".into(), text: text.into(), non_text: false }
    }
    fn card_act(ev: &str, tok: &str, val: Value) -> AuthorizedCardAction {
        AuthorizedCardAction {
            event_id: ev.into(), message_id: "om_card".into(), chat_id: "oc_1".into(),
            operator_id: "ou_owner123".into(), token: tok.into(), action_tag: "button".into(), action_value: val,
        }
    }
    fn two_domain_root() -> tempfile::TempDir {
        testkit::root_with_domains(json!([
            {"id": "personal", "label": "Personal", "is_default": true, "color": "#d97706"},
            {"id": "work", "label": "Work", "color": "#2563eb"}
        ]))
    }
    fn write_session(r: &Path, p: &ActionProposal) { util::write_typed(&r.join(format!("state/proposals/{}/{}.json", p.domain, p.id)), p).unwrap(); }
    fn write_evo(r: &Path, doc: &crate::evolution::EvolutionProposal) { util::write_typed(&r.join(format!("state/evolution/{}.json", doc.id)), doc).unwrap(); }
    fn propose_mem(r: &Path, scope: &str, target: &str, content: &str) -> crate::evolution::EvolutionProposal {
        crate::evidence::tests::owner_turn(r, "s_owner01", "这是主人在对话里亲口交代的话");
        crate::evolution::propose_memory(r, crate::evolution::ProposeMemoryInput {
            scope: scope.into(), target: target.into(), section: "s".into(), title: "t".into(),
            content: content.into(), created_by: "chat".into(), chat_session: Some("s_owner01".into()), ..Default::default()
        }).unwrap().0
    }

    #[test]
    fn authorize_message_rejects_groups_bots_and_non_owners() {
        let cfg = test_cfg();
        assert_eq!(authorize_message(&cfg, &json!({"chat_type": "p2p", "chat_id": "oc_1", "sender_type": "user", "sender_id": "ou_owner123", "message_id": "om_1", "content": "你好"})), Some(owner_msg("om_1", "你好")));
        for bad in [
            json!({"chat_type": "group", "sender_type": "user", "sender_id": "ou_owner123", "message_id": "om_2", "content": "你好"}),
            json!({"chat_type": "p2p", "sender_type": "user", "sender_id": "ou_stranger", "message_id": "om_3", "content": "你好"}),
            json!({"chat_type": "p2p", "sender_type": "bot", "sender_id": "ou_owner123", "message_id": "om_4", "content": "echo"}),
        ] { assert!(authorize_message(&cfg, &bad).is_none()); }
    }

    #[test]
    fn authorize_card_action_parses_json_string_and_enforces_owner() {
        let cfg = test_cfg();
        let ok = authorize_card_action(&cfg, &json!({"event_id": "ev_1", "message_id": "om_card_1", "chat_id": "oc_1", "operator_id": "ou_owner123", "token": "tok_abc", "action_tag": "button", "action_value": "{\"act\":\"session_reject\",\"domain\":\"work\",\"id\":\"prop_1\"}"})).unwrap();
        assert_eq!((ok.action_value["act"].as_str(), ok.action_value["id"].as_str()), (Some("session_reject"), Some("prop_1")));
        assert!(authorize_card_action(&cfg, &json!({"event_id": "ev_2", "operator_id": "ou_other", "action_value": "{\"act\":\"session_approve\"}"})).is_none());
    }

    #[test]
    fn slash_commands_and_card_todo_done_work_offline() {
        let root = util::test_root();
        let todo_id = s(&Todos::new(root.path()).add("personal", "triage", "P1", "买咖啡豆", &json!({})).unwrap()["todo"]["id"]);
        let (cfg, tr) = (test_cfg(), MockTransport::default());
        handle_owner_message(root.path(), &cfg, &tr, &owner_msg("om_today", "/today"));
        assert!(tr.replied.lock().unwrap()[0].1.to_string().contains("买咖啡豆"));
        handle_card_action(root.path(), &cfg, &tr, &card_act("ev_done", "tok_done", json!({"act": "todo_done", "domain": "personal", "todo_id": todo_id, "kind": "soon_15m", "message": "买咖啡豆", "domain_label": "个人"})));
        assert!(tr.token_updated.lock().unwrap()[0].1.to_string().contains("已标记完成"));
        assert!(Todos::new(root.path()).get("personal", &todo_id).unwrap().unwrap().done);
    }

    #[test]
    fn non_text_messages_get_a_hint_instead_of_raw_json() {
        let cfg = test_cfg();
        let img = authorize_message(&cfg, &json!({"chat_type": "p2p", "sender_type": "user", "sender_id": "ou_owner123", "message_id": "om_img", "message_type": "image", "content": "{\"image_key\":\"img_v2_xxx\"}"})).unwrap();
        assert!(img.non_text && img.text.is_empty());
        assert!(authorize_message(&cfg, &json!({"chat_type": "p2p", "sender_type": "user", "sender_id": "ou_owner123", "message_id": "om_f", "content": "{\"file_key\":\"f\"}"})).unwrap().non_text);
        let txt = authorize_message(&cfg, &json!({"chat_type": "p2p", "sender_type": "user", "sender_id": "ou_owner123", "message_id": "om_t", "message_type": "text", "content": "{\"text\":\"hi\"}"})).unwrap();
        assert!(!txt.non_text && txt.text == "hi");
        let (root, tr) = (util::test_root(), MockTransport::default());
        handle_owner_message(root.path(), &cfg, &tr, &img);
        let body = tr.replied.lock().unwrap()[0].1.to_string();
        assert!(body.contains("目前仅支持文字消息") && !body.contains("img_v2_xxx"));
    }

    #[test]
    fn restricted_bot_is_pinned_to_default_domain() {
        let root = two_domain_root();
        Todos::new(root.path()).add("personal", "triage", "P1", "私人事项甲", &json!({})).unwrap();
        Todos::new(root.path()).add("work", "triage", "P1", "工作事项乙", &json!({})).unwrap();
        let mut cfg = restricted_cfg();
        assert_eq!(restricted_domain(root.path(), &cfg).as_deref(), Some("work"));
        write_bot_state(root.path(), |st| st["focus_domain"] = json!("personal"));
        assert_eq!(current_focus_domain(root.path(), &cfg), "work");
        cfg.feishu.default_domain = "all".into();
        assert_eq!(restricted_domain(root.path(), &cfg).as_deref(), Some("personal"));
        cfg.feishu.default_domain = "work".into();
        let tr = MockTransport::default();
        for (i, cmd) in ["/domain personal", "/domain all", "/domain work", "/today", "/status"].into_iter().enumerate() {
            handle_owner_message(root.path(), &cfg, &tr, &owner_msg(&format!("om_{i}"), cmd));
        }
        let replies: Vec<String> = tr.replied.lock().unwrap().iter().map(|(_, c)| c.to_string()).collect();
        assert_eq!(replies.len(), 5);
        assert!(replies[0].contains("仅允许域") && replies[1].contains("仅允许域") && replies[2].contains("已切换聚焦域"));
        assert!(replies[3].contains("工作事项乙") && !replies[3].contains("私人事项甲"));
        assert!(replies[4].contains("`work`") && !replies[4].contains("`personal`"));
    }

    #[test]
    fn card_dedup_uses_event_id_and_click_identity() {
        let root = util::test_root();
        let check = |ev: &str, tok: &str| mark_seen_all(root.path(), &card_action_dedup_keys(&card_act(ev, tok, json!({"act": "evo_approve", "id": "evo_1"}))));
        for (ev, tok, fresh) in [("ev_1", "tok_1", true), ("ev_1", "tok_1", false), ("ev_2", "tok_1", false), ("ev_3", "tok_2", true), ("ev_4", "", true), ("ev_5", "", false)] {
            assert_eq!(check(ev, tok), fresh);
        }
    }

    #[test]
    fn stale_consumer_matching_is_strict() {
        for (cmd, prof, want) in [
            ("/opt/homebrew/bin/lark-cli --profile personal_bot event consume card.action.trigger --as bot", "personal_bot", true),
            ("node /usr/local/lib/node_modules/lark-cli/bin/run --profile personal_bot event consume im.message.receive_v1 --as bot", "personal_bot", true),
            ("lark-cli --profile acme event consume im.message.receive_v1 --as bot", "personal_bot", false),
            ("lark-cli --profile personal_bot_2 event consume x --as bot", "personal_bot", false),
            ("lark-cli --profile personal_bot im +messages-send", "personal_bot", false),
            ("vim --profile personal_bot event consume", "personal_bot", false),
            ("lark-cli event consume x", "", false),
        ] { assert_eq!(is_bot_consumer_cmdline(cmd, prof), want, "{cmd}"); }
        let root = util::test_root();
        util::write_json(&root.path().join(CONSUMERS_FILE), &json!({"profile": "personal_bot", "pids": [std::process::id()]})).unwrap();
        reap_stale_consumers(root.path());
        assert!(!root.path().join(CONSUMERS_FILE).exists());
    }

    #[test]
    fn restricted_tasks_and_evo_commands_list_only_pinned_domain() {
        let root = two_domain_root();
        let (r, cfg, tr) = (root.path(), restricted_cfg(), MockTransport::default());
        write_session(r, &crate::bot::tests::sample_session("personal", "prop_p1"));
        for scope in ["personal", "global"] { write_evo(r, &crate::bot::tests::sample_evo(scope)); }
        handle_owner_message(r, &cfg, &tr, &owner_msg("om_ses", "/tasks"));
        handle_owner_message(r, &cfg, &tr, &owner_msg("om_evo", "/evo"));
        assert!(tr.sent.lock().unwrap().is_empty());
        assert!(tr.replied.lock().unwrap()[0].1.to_string().contains("当前没有待审批的任务会话"));
        assert!(tr.replied.lock().unwrap()[1].1.to_string().contains("当前没有待审批的进化提案"));
        write_session(r, &crate::bot::tests::sample_session("work", "prop_w1"));
        write_evo(r, &crate::bot::tests::sample_evo("work"));
        handle_owner_message(r, &cfg, &tr, &owner_msg("om_sesb", "/tasks"));
        handle_owner_message(r, &cfg, &tr, &owner_msg("om_evob", "/evo"));
        let sent = tr.sent.lock().unwrap();
        let all = serde_json::to_string(&*sent).unwrap();
        assert_eq!(sent.len(), 2, "{all}");
        assert!(all.contains("work task") && all.contains("work memo") && !all.contains("personal") && !all.contains("global memo"));
        let open = MockTransport::default();
        handle_owner_message(r, &test_cfg(), &open, &owner_msg("om_sesc", "/tasks"));
        assert_eq!(open.sent.lock().unwrap().len(), 2);
    }

    #[test]
    fn restricted_card_actions_refuse_cross_domain_targets() {
        let root = two_domain_root();
        let (r, cfg, tr) = (root.path(), restricted_cfg(), MockTransport::default());
        let personal_todo = s(&Todos::new(r).add("personal", "triage", "P1", "私人事项", &json!({})).unwrap()["todo"]["id"]);
        write_session(r, &crate::bot::tests::sample_session("personal", "prop_p1"));
        let evo_p = propose_mem(r, "personal", "domain_memory", "- 私人记忆");
        let evo_g = propose_mem(r, "global", "memory", "- 全局记忆");
        for (i, v) in [
            json!({"act": "todo_done", "domain": "personal", "todo_id": personal_todo}),
            json!({"act": "todo_snooze_1h", "domain": "personal", "todo_id": personal_todo}),
            json!({"act": "session_reject", "domain": "personal", "id": "prop_p1"}),
            json!({"act": "session_approve", "domain": "work", "id": "prop_p1", "hash": "h"}),
            json!({"act": "evo_approve", "id": evo_p.id, "hash": evo_p.content_hash}),
            json!({"act": "evo_reject", "id": evo_g.id}),
        ].into_iter().enumerate() {
            handle_card_action(r, &cfg, &tr, &card_act(&format!("ev_x{i}"), &format!("tok_x{i}"), v));
        }
        let ups = tr.token_updated.lock().unwrap();
        assert_eq!(ups.len(), 6);
        assert!(ups.iter().all(|(_, card)| card.to_string().contains("已关闭跨域访问")));
        assert!(!Todos::new(r).get("personal", &personal_todo).unwrap().unwrap().done);
        assert_eq!(proposals::read_proposal(r, "personal", "prop_p1").unwrap().unwrap().status, "pending_approval");
        assert_eq!(crate::evolution::read(r, &evo_p.id).unwrap().unwrap().status, "pending_approval");
        assert_eq!(crate::evolution::read(r, &evo_g.id).unwrap().unwrap().status, "pending_approval");
    }

    #[test]
    fn unresolvable_pin_sends_nothing() {
        let root = two_domain_root();
        let (r, mut cfg, tr) = (root.path(), restricted_cfg(), MockTransport::default());
        cfg.feishu.default_domain = "ghost".into();
        write_session(r, &crate::bot::tests::sample_session("work", "prop_w1"));
        for text in ["/tasks", "/evo", "/today", "/status", "/help", "你好"] {
            handle_owner_message(r, &cfg, &tr, &owner_msg(&format!("om_{text}"), text));
        }
        handle_card_action(r, &cfg, &tr, &card_act("ev_g", "tok_g", json!({"act": "session_reject", "domain": "work", "id": "prop_w1"})));
        assert!(tr.sent.lock().unwrap().is_empty() && tr.replied.lock().unwrap().is_empty() && tr.patched.lock().unwrap().is_empty() && tr.token_updated.lock().unwrap().is_empty());
        assert_eq!(proposals::read_proposal(r, "work", "prop_w1").unwrap().unwrap().status, "pending_approval");
    }

    #[test]
    fn session_card_approve_checks_the_content_hash() {
        // The card carries the hash it was rendered with; a card edited afterwards must not be approved from Feishu.
        let root = two_domain_root();
        let (r, cfg, tr) = (root.path(), test_cfg(), MockTransport::default());
        write_session(r, &crate::bot::tests::sample_session("work", "prop_h1"));
        handle_card_action(r, &cfg, &tr, &card_act("ev_h1", "tok_h1", json!({"act": "session_approve", "domain": "work", "id": "prop_h1", "hash": "stale"})));
        assert_eq!(proposals::read_proposal(r, "work", "prop_h1").unwrap().unwrap().status, "pending_approval");
        // Refused for the hash, not for some later step (e.g. a missing runner binary).
        let card = tr.token_updated.lock().unwrap().last().unwrap().1.to_string();
        assert!(card.contains("提案内容已变化"), "{card}");
    }

    #[test]
    fn legacy_t3_card_actions_and_command_still_work() {
        // Cards pushed before the T3 runner extraction carry `t3_approve` / `t3_reject`; `/t3` is now `/tasks`.
        let root = two_domain_root();
        let (r, cfg, tr) = (root.path(), test_cfg(), MockTransport::default());
        write_session(r, &crate::bot::tests::sample_session("work", "prop_l1"));
        handle_owner_message(r, &cfg, &tr, &owner_msg("om_legacy_t3", "/t3"));
        assert_eq!(tr.sent.lock().unwrap().len(), 1, "{:?}", tr.replied.lock().unwrap());
        handle_card_action(r, &cfg, &tr, &card_act("ev_l1", "tok_l1", json!({"act": "t3_approve", "domain": "work", "id": "prop_l1", "hash": "stale"})));
        let card = tr.token_updated.lock().unwrap().last().unwrap().1.to_string();
        assert!(card.contains("提案内容已变化"), "{card}");
        handle_card_action(r, &cfg, &tr, &card_act("ev_l2", "tok_l2", json!({"act": "t3_reject", "domain": "work", "id": "prop_l1"})));
        assert_eq!(proposals::read_proposal(r, "work", "prop_l1").unwrap().unwrap().status, "rejected");
        // Restricted bots still refuse a cross-domain legacy action.
        let restricted = MockTransport::default();
        write_session(r, &crate::bot::tests::sample_session("personal", "prop_l2"));
        handle_card_action(r, &restricted_cfg(), &restricted, &card_act("ev_l3", "tok_l3", json!({"act": "t3_reject", "domain": "personal", "id": "prop_l2"})));
        assert_eq!(proposals::read_proposal(r, "personal", "prop_l2").unwrap().unwrap().status, "pending_approval");
    }

    #[test]
    fn evolution_card_actions_report_real_outcome() {
        let root = util::test_root();
        let p = propose_mem(root.path(), "global", "memory", "- 内容");
        let (cfg, tr) = (test_cfg(), MockTransport::default());
        handle_card_action(root.path(), &cfg, &tr, &card_act("ev_t1", "t1", json!({"act": "evo_approve", "id": p.id, "hash": "wrong"})));
        let c1 = tr.token_updated.lock().unwrap().last().unwrap().1.to_string();
        assert!(c1.contains("批准失败") && c1.contains("待你审批"), "{c1}");
        assert_eq!(crate::evolution::approve_api(root.path(), &json!({"id": p.id, "confirm": true, "content_hash": p.content_hash})).unwrap().0, 200);
        handle_card_action(root.path(), &cfg, &tr, &card_act("ev_t2", "t2", json!({"act": "evo_reject", "id": p.id})));
        let c2 = tr.token_updated.lock().unwrap().last().unwrap().1.to_string();
        assert!(c2.contains("驳回未生效") && c2.contains("approved") && !c2.contains("已驳回"), "{c2}");
        // The single-op card's own button value (hash + op_ids) approves in one click.
        let q = propose_mem(root.path(), "personal", "domain_memory", "- 卡片一键批准的条目");
        let card = crate::bot::cards::evolution_proposal_card(crate::i18n::Locale::ZhCn, &q, None);
        let value = card.to_string();
        let btn = serde_json::from_str::<Value>(&value).unwrap();
        let approve = btn["body"]["elements"].as_array().unwrap().iter().flat_map(|e| e["columns"].as_array().cloned().unwrap_or_default())
            .map(|c| c["elements"][0]["value"].clone()).find(|v| v["act"] == "evo_approve").unwrap();
        assert_eq!(approve["op_ids"], json!([q.ops[0].id]));
        handle_card_action(root.path(), &cfg, &tr, &card_act("ev_sess", "sess", approve));
        assert_eq!(crate::evolution::read(root.path(), &q.id).unwrap().unwrap().status, "approved");
        let global = crate::memory::target_rel(root.path(), "memory", "global").unwrap();
        assert!(util::read_text(&root.path().join(global)).unwrap().contains("卡片一键批准的条目"), "the pool's memory is global");
    }
}
