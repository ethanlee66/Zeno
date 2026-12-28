//! The one composing step behind every reply draft (docs/design/reply-voice.md): Ask Zeno (`zeno_draft_reply`), to-do
//! sessions (`zeno_save_todo_draft`), deliveries (`task_session::draft_reply`) and to-do cards (`brain::todo_cards`).
//! Fresh tool-less sandboxed single shot (the configured brain's `Need::Text` engine, see `brain::oneshot::plan`) with
//! target-domain context only: the points, the owner's own messages as tone reference ([`crate::reply_voice`]) and the
//! messages being answered. The output is checked against its sources and guarded by [`crate::domain_guard`].
use crate::{
    brain::{self, BrainConfig, providers},
    domain_guard::{self, Hit},
    events, i18n::Locale, memory, outbox, prompts,
    reply_voice::{self, Level, Voice, VoiceInfo},
    search,
    todos::Todos,
    usage::{self, UsageRow},
    util::{self, Result},
};
use std::{collections::HashSet, path::Path, sync::Mutex, thread::JoinHandle, time::Instant};

/// Total time for one draft, including the second attempt after a failed fact check.
pub const COMPOSE_TIMEOUT_SECONDS: u64 = 90;
/// A second attempt only starts with at least this much of the budget left.
const MIN_RETRY_SECONDS: u64 = 20;
const COMPOSE_EFFORT: &str = "low";
const MAX_SOURCES: usize = 6;
const RECENT_PER_CHAT: usize = 8;
const MAX_RECENT: usize = 10;
const MSG_CHARS: usize = 400;
pub const MAX_STYLE_CHARS: usize = 300;

fn clip_clean(text: &str, max: usize) -> String { util::clip(&util::clean(text), max) }
fn msg_text(m: &search::IndexedMessage) -> String { clip_clean(&providers::redact_secrets(&m.body), MSG_CHARS) }
fn msg_line(m: &search::IndexedMessage) -> String { format!("- [{}] {} / {}: {}", m.ts, m.chat, m.sender, msg_text(m)) }

/// One message to write.
struct Job<'a> {
    /// Resolved draft: canonical domain, clean recipient. Its `text` is never read here.
    draft: &'a outbox::NewDraft,
    /// Everything the message has to say.
    points: &'a str,
    /// How the owner wants it written this time.
    style: &'a str,
    /// Source ids taken from the to-do rather than named by the caller: foreign ones are skipped, not refused.
    inferred_sources: bool,
}

enum Fail {
    /// Domain isolation: the request itself is not allowed, so nothing may be saved.
    Refused(String),
    /// No usable text came back.
    Failed(String),
}
impl From<String> for Fail { fn from(e: String) -> Self { Fail::Failed(e) } }

#[derive(Default)]
struct DomainContext {
    sources: Vec<search::IndexedMessage>,
    recent: Vec<search::IndexedMessage>,
    todo: Option<String>,
    facts: Vec<String>,
    reply_style: String,
    voice: Voice,
}

fn resolve_sources(root: &Path, job: &Job) -> std::result::Result<Vec<search::IndexedMessage>, Fail> {
    let (domain, mut out) = (&job.draft.domain, vec![]);
    for sid in &job.draft.source_ids {
        let rows = search::lookup_source_id(root, sid)?;
        if let Some(own) = rows.iter().find(|r| r.domain == *domain) {
            if out.len() < MAX_SOURCES { out.push(own.clone()); }
        } else if let Some(foreign) = rows.first().filter(|_| !job.inferred_sources) {
            domain_guard::log_refusal(root, "draft_source", domain, &[Hit { domain: foreign.domain.clone(), term: sid.clone(), kind: "source_id".into() }]);
            return Err(Fail::Refused(format!("已拦截（域隔离）：source_id {sid} 属于其他域，不能用于「{domain}」域的回复草稿。请只传本域消息的 ID，不要把其他域的信息带入本域。")));
        }
    }
    Ok(out)
}

fn gather(root: &Path, job: &Job) -> std::result::Result<DomainContext, Fail> {
    let _ = search::sync_index(root);
    let (draft, domain) = (job.draft, job.draft.domain.as_str());
    let sources = resolve_sources(root, job)?;
    let mut seen: Vec<String> = sources.iter().map(|m| m.doc_id.clone()).collect();
    let mut recent = vec![];
    for chat in sources.iter().map(|m| m.chat.as_str()).chain([draft.to.as_str()]).filter(|c| !c.trim().is_empty()) {
        for m in search::recent_in_chat(root, domain, chat, RECENT_PER_CHAT)? {
            if m.domain == domain && !seen.contains(&m.doc_id) { seen.push(m.doc_id.clone()); recent.push(m); }
        }
    }
    recent.sort_by(|a, b| a.ts.cmp(&b.ts));
    let recent = util::retained_tail(recent, MAX_RECENT);
    let todo = draft.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty())
        .map(|tid| Todos::new(root).get(domain, tid)).transpose()?.flatten()
        .map(|t| clip_clean(&providers::redact_secrets(&t.text), 300));
    let query = std::iter::once(job.points).chain(sources.iter().map(|m| m.body.as_str())).collect::<Vec<_>>().join("\n");
    let facts = memory::inject_draft(root, domain, &query).iter().map(|f| clip_clean(&providers::redact_secrets(f), 200)).collect();
    // No samples only costs tone, never the draft.
    let voice = reply_voice::sample(root, domain, &draft.channel, &draft.to, &sources)
        .inspect_err(|e| events::log_warn(root, &format!("Reply voice samples unavailable (domain={domain}): {}", events::redact(e, 160)))).unwrap_or_default();
    Ok(DomainContext { sources, recent, todo, facts, reply_style: String::new(), voice })
}

/// Samples block: one turn per line. Bubbles and line breaks both become `⏎`.
fn voice_block(loc: Locale, voice: &Voice) -> String {
    let t = |key: &str| prompts::text(loc, key);
    let mut out = String::new();
    if let Some(f) = voice.facts {
        out.push_str(&prompts::tr(loc, "draft.voice.facts", &[
            ("median", &f.median_chars.to_string()), ("long", &f.long_chars.to_string()), ("split", &f.split_pct.to_string()), ("stop", &f.full_stop_pct.to_string()),
        ]));
    }
    if voice.turns.is_empty() { return out; }
    out.push_str(t("draft.h.voice"));
    if voice.level == Level::Mixed { out.push_str(&prompts::tr(loc, "draft.voice.mixed", &[("n", &voice.own_turns.to_string())])); }
    for turn in &voice.turns {
        let line = turn.iter().flat_map(|b| b.lines()).map(|l| util::clean(&providers::redact_secrets(l))).collect::<Vec<_>>().join(" ⏎ ");
        out.push_str(&format!("- {line}\n"));
    }
    out
}

fn build_prompt(loc: Locale, domain_label: &str, job: &Job, ctx: &DomainContext) -> String {
    let t = |key: &str| prompts::text(loc, key);
    let channel = match job.draft.channel.as_str() {
        "wechat" => t("draft.channel.wechat").to_string(), "feishu" => t("draft.channel.feishu").into(),
        c => crate::chat_rows::of_kind(c).map(|k| format!("{} ", k.label)).unwrap_or_default(),
    };
    let mut p = prompts::tr(loc, "draft.head", &[
        ("to", &clip_clean(&job.draft.to, 100)), ("channel", &channel), ("domain_label", domain_label), ("intent", &providers::redact_secrets(job.points)),
    ]);
    for (key, text) in [("draft.style", job.style), ("draft.reply_style", ctx.reply_style.as_str())] {
        if !text.is_empty() { p.push_str(&prompts::tr(loc, key, &[("text", &providers::redact_secrets(text))])); }
    }
    p.push_str(&voice_block(loc, &ctx.voice));
    for (title, msgs) in [(t("draft.h.sources"), &ctx.sources), (t("draft.h.recent"), &ctx.recent)] {
        if !msgs.is_empty() {
            p.push_str(&format!("\n{title}\n"));
            for m in msgs { p.push_str(&msg_line(m)); p.push('\n'); }
        }
    }
    if let Some(todo) = &ctx.todo { p.push_str(&prompts::tr(loc, "draft.todo", &[("todo", todo)])); }
    if !ctx.facts.is_empty() {
        p.push_str(t("draft.h.memory"));
        for f in &ctx.facts { p.push_str(&format!("- {f}\n")); }
    }
    p
}

fn clean_output(raw: &str) -> String {
    let mut t = raw.trim();
    if let Some(inner) = t.strip_prefix("```") {
        let inner = inner.split_once('\n').map_or("", |(_, r)| r);
        t = inner.trim_end().strip_suffix("```").unwrap_or(inner).trim();
    }
    for (o, c) in [("“", "”"), ("\"", "\""), ("「", "」")] {
        if t.chars().count() > 2 && let Some(inner) = t.strip_prefix(o).and_then(|x| x.strip_suffix(c)) && !inner.contains(o) {
            t = inner.trim();
        }
    }
    t.to_string()
}

const LINK: &str = r"(?i)(?:https?://|www\.)[a-z0-9\-._~:/?#@!$&'()*+,;=%\[\]]+|\b[a-z0-9][a-z0-9\-]*(?:\.[a-z0-9\-]+)*\.(?:com|cn|net|org|io|dev|app|ai|co|me|cc|top|xyz)\b(?:/[a-z0-9\-._~:/?#@!$&'()*+,;=%]*)?";
fn link_key(raw: &str) -> String {
    let l = raw.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']).to_lowercase();
    let l = l.strip_prefix("https://").or_else(|| l.strip_prefix("http://")).unwrap_or(&l);
    l.trim_end_matches('/').to_string()
}

/// Full-width digits, letters and signs as ASCII, thousands separators dropped.
fn half_width(text: &str) -> String {
    let t: String = text.chars().map(|c| match c {
        '\u{ff10}'..='\u{ff19}' | '\u{ff21}'..='\u{ff3a}' | '\u{ff41}'..='\u{ff5a}' | '％' | '．' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        _ => c,
    }).collect();
    util::replace(r"(?<=\d),(?=(?:\d{3},)*\d{3}(?!\d))", &t, "")
}
/// A number without leading zeros or an all-zero fraction (`05` → `5`, `299.00` → `299`); other tokens unchanged.
fn plain(token: &str) -> String {
    let int = match token.split_once('.') { Some((i, f)) if f.bytes().all(|b| b == b'0') => i, _ => token };
    if int.is_empty() || !int.bytes().all(|b| b.is_ascii_digit()) { return token.into(); }
    let t = int.trim_start_matches('0');
    if t.is_empty() { "0".into() } else { t.into() }
}
/// Words, numbers, percentages and ids of an already half-width text.
fn tokens(text: &str) -> Vec<String> {
    util::matches(r"([A-Za-z0-9]+(?:\.[A-Za-z0-9]+)*)(?:\s?(%))?", text).into_iter().map(|h| format!("{}{}", h.groups[1].to_lowercase(), h.groups[2])).collect()
}
fn is_number(token: &str) -> bool { util::is_match(r"^\d+(?:\.\d+)*$", token) }

/// Links, numbers and ids a text may use.
#[derive(Default)]
struct Evidence {
    links: HashSet<String>,
    /// Tokens as written.
    whole: HashSet<String>,
    /// Numbers standing alone.
    bare: HashSet<String>,
    /// Every number, also inside an id, a unit or a percentage.
    parts: HashSet<String>,
    redacted: bool,
}

impl Evidence {
    fn add(&mut self, text: &str) {
        self.redacted |= text.contains("<redacted>");
        self.links.extend(util::matches(LINK, text).iter().map(|h| link_key(&h.groups[0])));
        for t in tokens(&half_width(text)) {
            for n in util::matches(r"\d+(?:\.\d+)*", &t) { self.parts.insert(plain(&n.groups[0])); }
            if is_number(&t) { self.bare.insert(plain(&t)); }
            self.whole.insert(t);
        }
    }

    fn knows(&self, token: &str) -> bool {
        let digits = token.bytes().filter(u8::is_ascii_digit).count();
        if digits == 0 || self.whole.contains(token) || token.bytes().filter(u8::is_ascii_digit).all(|b| b == b'0') { return true; }
        if let Some(n) = token.strip_suffix('%') { return self.whole.contains(&format!("{}%", plain(n))); }
        if is_number(token) { return digits < 2 || self.parts.contains(&plain(token)); }
        // `30s`, `10kg`: the number counts, its unit may be written differently.
        if let Some(h) = util::first(r"^(\d+(?:\.\d+)?)[a-z]{1,4}$", token) { return h.groups[1].len() < 2 || self.parts.contains(&plain(&h.groups[1])); }
        // `PR123` for "PR 123"; another prefix than the one in an id is a different id.
        if let Some(h) = util::first(r"^[a-z]+(\d+(?:\.\d+)*)$", token) && self.bare.contains(&plain(&h.groups[1])) { return true; }
        digits < 2 && token.len() < 3
    }

    /// Links and numbers of `output` found nowhere in the evidence.
    fn unsupported(&self, output: &str) -> Vec<String> {
        let mut out: Vec<String> = util::matches(LINK, output).into_iter().map(|h| h.groups[0].clone()).filter(|l| !self.links.contains(&link_key(l))).collect();
        out.extend(tokens(&half_width(&util::replace(LINK, output, " "))).into_iter().filter(|t| !self.knows(t)));
        if !self.redacted && output.contains("<redacted>") { out.push("<redacted>".into()); }
        let mut seen = HashSet::new();
        out.retain(|t| seen.insert(t.clone()));
        out
    }
}

/// Facts the draft may state. The owner's sampled messages are left out on purpose: they only show tone.
fn evidence(job: &Job, ctx: &DomainContext) -> Evidence {
    let mut e = Evidence::default();
    // The owner's own instructions may name a number or link to include, too.
    for text in [job.points, job.style, &ctx.reply_style, &job.draft.to].into_iter().chain(ctx.todo.as_deref()).chain(ctx.facts.iter().map(String::as_str)) { e.add(text); }
    for m in ctx.sources.iter().chain(&ctx.recent) {
        for text in [&msg_text(m), &m.chat, &m.sender] { e.add(text); }
    }
    e
}

fn retry_budget(elapsed_seconds: u64) -> Option<u64> { Some(COMPOSE_TIMEOUT_SECONDS.saturating_sub(elapsed_seconds)).filter(|left| *left >= MIN_RETRY_SECONDS) }

/// One usage row per model call: a retry counts too, also when its text is not used.
fn record_usage(root: &Path, domain: &str, cfg: &BrainConfig, res: &providers::CliRunResult) {
    let (engine, provider) = brain::oneshot::usage_identity(res, cfg);
    let model = if res.resolved_model.is_empty() { &cfg.model } else { &res.resolved_model };
    usage::record(root, UsageRow {
        kind: "reply_draft", domain, session: None, event_id: None, engine, provider, model, ok: res.ok,
        duration_seconds: Some(res.duration_seconds), usage: &res.usage,
    });
}

/// Writes one message. Every input is guarded before the model runs, the output after it.
fn compose_text(root: &Path, job: &Job, cfg: &BrainConfig) -> std::result::Result<(String, Option<VoiceInfo>), Fail> {
    let domain = job.draft.domain.as_str();
    domain_guard::enforce(root, "draft_intent", domain, &[&job.draft.to, job.points, job.style]).map_err(Fail::Refused)?;
    let mut ctx = gather(root, job)?;
    let info = Todos::new(root).registry()?.domains.into_iter().find(|d| d.id == domain);
    let label = info.map_or_else(|| domain.to_string(), |d| { ctx.reply_style = d.reply_style; d.label });
    let loc = crate::runtime::locale(root);
    let (base, facts, started) = (build_prompt(loc, &label, job, &ctx), evidence(job, &ctx), Instant::now());
    let (mut prompt, mut budget) = (base.clone(), COMPOSE_TIMEOUT_SECONDS);
    loop {
        let shot = BrainConfig { timeout_seconds: budget, ..cfg.clone() };
        let res = brain::oneshot::single_within(root, &shot, &prompt, COMPOSE_EFFORT, brain::oneshot::Session::Off, budget)?;
        record_usage(root, domain, cfg, &res);
        if !res.ok { return Err(Fail::Failed(res.error.unwrap_or_else(|| format!("exit code {}", res.exit_code)))); }
        let text = clean_output(if res.full_text.trim().is_empty() { &res.summary } else { &res.full_text });
        if text.is_empty() { return Err(Fail::Failed("模型未返回正文".into())); }
        let unknown = facts.unsupported(&text);
        if unknown.is_empty() {
            if text.chars().count() > outbox::MAX_TEXT_CHARS { return Err(Fail::Failed(format!("正文超过 {} 字", outbox::MAX_TEXT_CHARS))); }
            domain_guard::enforce(root, "draft_output", domain, &[&text])?;
            return Ok((text, ctx.voice.info()));
        }
        let names = util::clip(&unknown.join(" , "), 300);
        let left = retry_budget(started.elapsed().as_secs()).filter(|_| prompt == base);
        let Some(left) = left else { return Err(Fail::Failed(format!("正文里有要点和上下文中没有的数字或链接：{names}"))) };
        prompt.push_str(&prompts::tr(loc, "draft.retry", &[("tokens", &names)]));
        budget = left;
    }
}

fn brain_config(root: &Path) -> Result<BrainConfig> { Ok(brain::load(root, &util::read_json(&root.join("config/events.json")))?.1) }

fn clean_style(style: &str) -> Result<String> {
    let style = style.trim();
    if style.chars().count() > MAX_STYLE_CHARS { return Err(format!("style 超过 {MAX_STYLE_CHARS} 字")); }
    Ok(style.into())
}

/// Ask Zeno: `input.intent` holds only the points, so a failure is an error and nothing is saved.
pub fn compose_isolated(root: &Path, input: outbox::NewDraft, style: &str) -> Result<outbox::Draft> {
    compose_with(root, input, style, &brain_config(root)?)
}

pub(crate) fn compose_with(root: &Path, mut input: outbox::NewDraft, style: &str, cfg: &BrainConfig) -> Result<outbox::Draft> {
    input.domain = outbox::resolve_domain(root, &input.domain)?;
    input.to = util::clean(&input.to);
    if input.to.is_empty() { return Err("to 不能为空".into()); }
    if input.to.chars().count() > outbox::MAX_TO_CHARS { return Err(format!("to 超过 {} 字", outbox::MAX_TO_CHARS)); }
    input.channel = crate::api::choice(&input.channel, "channel", &outbox::channels(), "other")?.to_string();
    input.intent = input.intent.trim().to_string();
    if input.intent.is_empty() { return Err("intent 不能为空：请传回复要点".into()); }
    if input.intent.chars().count() > outbox::MAX_TEXT_CHARS { return Err(format!("intent 超过 {} 字", outbox::MAX_TEXT_CHARS)); }
    let style = clean_style(style)?;
    let (text, voice) = compose_text(root, &Job { draft: &input, points: &input.intent, style: &style, inferred_sources: false }, cfg)
        .map_err(|e| match e { Fail::Refused(e) => e, Fail::Failed(e) => format!("隔离拟稿失败（未存草稿）：{e}") })?;
    (input.text, input.voice) = (text, voice);
    outbox::create(root, input)
}

/// To-do sessions: `input.text` is the full content. It is rewritten in the owner's voice, saved as it is when `exact`
/// (no model call), and also saved as it is, marked `unvoiced`, when rewriting fails. Bad arguments and domain
/// isolation are refused before the model runs.
pub fn compose_for_todo(root: &Path, input: outbox::NewDraft, style: &str, exact: bool) -> Result<outbox::Draft> {
    compose_for_todo_with(root, input, style, exact, || brain_config(root))
}

pub(crate) fn compose_for_todo_with(root: &Path, input: outbox::NewDraft, style: &str, exact: bool, cfg: impl FnOnce() -> Result<BrainConfig>) -> Result<outbox::Draft> {
    let (style, inferred_sources) = (clean_style(style)?, input.source_ids.is_empty());
    let mut draft = outbox::resolve_for_todo(root, input)?;
    if exact { return outbox::upsert_for_todo(root, draft); }
    let points = if draft.intent.is_empty() || draft.text.contains(&draft.intent) { draft.text.clone() } else { format!("{}\n\n{}", draft.text, draft.intent) };
    let res = cfg().map_err(Fail::Failed)
        .and_then(|cfg| compose_text(root, &Job { draft: &draft, points: &points, style: &style, inferred_sources }, &cfg));
    match res {
        Ok((text, voice)) => (draft.text, draft.voice) = (text, voice),
        Err(Fail::Refused(e)) => return Err(e),
        Err(Fail::Failed(e)) => {
            events::log_warn(root, &format!("Reply draft kept as written, rewriting failed (domain={}): {}", draft.domain, events::redact(&e, 200)));
            draft.unvoiced = true;
        }
    }
    outbox::upsert_for_todo(root, draft)
}

/// The reply on a to-do's card (`brain::todo_cards`): `input.text` holds only the points, so nothing is saved when
/// writing fails. `old` gets the new text instead of a second draft. `None`: the to-do got a draft in the meantime, or
/// `old` was touched; both stay as they are.
pub(crate) fn compose_for_card(root: &Path, input: outbox::NewDraft, old: Option<&outbox::Draft>, cfg: &BrainConfig) -> Result<Option<outbox::Draft>> {
    let mut draft = outbox::resolve_for_todo(root, input)?;
    let points = std::mem::take(&mut draft.text);
    let (text, voice) = compose_text(root, &Job { draft: &draft, points: &points, style: "", inferred_sources: true }, cfg)
        .map_err(|e| match e { Fail::Refused(e) | Fail::Failed(e) => e })?;
    if let Some(old) = old { return outbox::revoice(root, old, &text, voice); }
    if !outbox::list_filtered(root, Some(&draft.domain), None, draft.todo_id.as_deref())?.is_empty() { return Ok(None); }
    (draft.intent, draft.text, draft.voice) = (points, text, voice);
    outbox::create_unnoted(root, draft).map(Some)
}

/// Links and numbers in `text` that none of `known` contains.
pub(crate) fn unknown_facts(known: &[&str], text: &str) -> Vec<String> {
    let mut e = Evidence::default();
    for k in known { e.add(k); }
    e.unsupported(text)
}

static BACKGROUND: Mutex<Vec<JoinHandle<()>>> = Mutex::new(vec![]);
/// Background rewrites run one after another: a harvest can finish several sessions at once.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Rewrites an already saved draft (stored `unvoiced`) without holding up the caller; see [`rewrite_saved`].
pub fn rewrite_in_background(root: &Path, draft: outbox::Draft) {
    // Unit tests harvest deliveries without a stub engine: never reach for the CLI installed on this machine.
    if cfg!(test) { return; }
    let root = root.to_path_buf();
    let handle = std::thread::spawn(move || {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = brain_config(&root).and_then(|cfg| rewrite_saved(&root, &draft, &cfg)) {
            events::log_warn(&root, &format!("Delivery reply draft kept as written (domain={}, draft={}): {}", draft.domain, draft.id, events::redact(&e, 200)));
        }
    });
    let mut running = BACKGROUND.lock().unwrap_or_else(|e| e.into_inner());
    running.retain(|h| !h.is_finished());
    running.push(handle);
}

/// Waits for the background rewrites; a short-lived process calls it before it exits.
pub fn finish_background() {
    let running = std::mem::take(&mut *BACKGROUND.lock().unwrap_or_else(|e| e.into_inner()));
    for h in running { let _ = h.join(); }
}

/// Rewrites a saved draft in the owner's voice. A draft the owner (or a session) touched meanwhile stays as it is:
/// `None`.
pub(crate) fn rewrite_saved(root: &Path, draft: &outbox::Draft, cfg: &BrainConfig) -> Result<Option<outbox::Draft>> {
    let job = outbox::NewDraft {
        domain: draft.domain.clone(), channel: draft.channel.clone(), to: draft.to.clone(), todo_id: draft.todo_id.clone(),
        source_ids: draft.source_ids.clone(), ..Default::default()
    };
    let (text, voice) = compose_text(root, &Job { draft: &job, points: &draft.text, style: "", inferred_sources: true }, cfg)
        .map_err(|e| match e { Fail::Refused(e) | Fail::Failed(e) => e })?;
    outbox::revoice(root, draft, &text, voice)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testkit::write_exec_script;
    use serde_json::json;

    pub(crate) fn fake_agy(dir: &Path, reply: &str, fail: bool) -> BrainConfig {
        let body = if fail { "echo 'boom' >&2\nexit 3\n".to_string() } else {
            let res = json!({"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","num_turns":1,"response":reply,"usage":{"input_tokens":10,"output_tokens":5,"thinking_tokens":0,"cache_read_tokens":0}}});
            format!("echo '{{\"event\":\"init\",\"conversation_id\":\"c1\",\"init\":{{\"model\":\"m\"}}}}'\necho '{}'\n", res.to_string().replace('\'', "'\\''"))
        };
        let script = write_exec_script(dir, if fail { "fake-agy-fail.sh" } else { "fake-agy.sh" },
            &format!("#!/bin/sh\ncat >> '{}'\n{body}", dir.join("prompt.log").display()));
        BrainConfig { provider: "agy".into(), binary: script.to_string_lossy().into_owned(), ..BrainConfig::default() }
    }

    fn usage_rows(r: &Path) -> Vec<serde_json::Value> {
        std::fs::read_dir(r.join("state/usage")).into_iter().flatten().flatten().flat_map(|f| util::jsonl(&f.path())).filter(|v| v["kind"] == "reply_draft").collect()
    }

    fn root_with_data() -> tempfile::TempDir {
        let root = domain_guard::tests::guard_root();
        let (r, now) = (root.path(), util::iso_now());
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[
            json!({"id":"wx3:w1","domain":"work","chat_name":"研发群","sender":"王大锤","timestamp":now,"content":"接口文档今天能给吗"}),
            json!({"id":"wx3:w0","domain":"work","chat_name":"研发群","sender":"赵六","timestamp":"2026-12-07T09:00:00+08:00","content":"上周的联调排期定了"}),
            json!({"id":"wx3:s1","domain":"side","chat_name":"侧群","sender":"钱七","timestamp":now,"content":"侧业务绝密底价"}),
        ]).unwrap();
        util::atomic_write(&r.join("memory/MEMORY.md"), "# M\n\n## 基本档案\n- 主人全局档案绝密行\n\n## 日常沉淀\n- [all] 全局事实接口偏好\n- [side] 侧业务接口事实\n- [work] 工作接口文档周五前交付\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/SOUL.md"), "# Soul\n灵魂绝密风格\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/domains/side.md"), "- 侧业务文件接口事实\n".as_bytes()).unwrap();
        root
    }

    fn input(domain: &str, intent: &str, sources: &[&str]) -> outbox::NewDraft {
        outbox::NewDraft {
            domain: domain.into(), channel: "wechat".into(), to: "王大锤".into(), text: "主会话原文不应被存".into(),
            intent: intent.into(), todo_id: None, source_ids: sources.iter().map(|s| (*s).into()).collect(), ..Default::default()
        }
    }

    #[test]
    fn claude_brain_composes_with_its_own_text_shot_not_agy() {
        let root = root_with_data();
        let r = root.path();
        let log = r.join("claude.log");
        let reply = json!({"type": "result", "is_error": false, "result": "好的，今天发你", "session_id": "s"}).to_string();
        let fake = write_exec_script(r, "fake-claude.sh", &format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> '{l}'; done\ncat >> '{l}'\ncat <<'EOF'\n{reply}\nEOF\n", l = log.display()));
        // Decoy agy: the old code forced the agy binary for non-agy brains; nothing may run it now.
        let agy_marker = r.join("agy-ran");
        write_exec_script(r, "bin/agy", &format!("#!/bin/sh\ntouch '{}'\n", agy_marker.display()));
        let cfg = BrainConfig { provider: "claude".into(), binary: fake.to_string_lossy().into(), model: "sonnet".into(), extra_args: vec!["--add-dir=/secret".into()], ..BrainConfig::default() };
        let d = compose_with(r, input("work", "接口文档今天给他", &["wx3:w1"]), "", &cfg).unwrap();
        assert_eq!(d.text, "好的，今天发你");
        let seen = util::read_text(&log).unwrap();
        assert!(seen.contains("--tools\n\n") && seen.contains("--model\nsonnet") && seen.contains("接口文档今天能给吗"), "{seen}");
        assert!(!seen.contains("/secret") && !seen.contains("stream-json") && !seen.contains("\"event\":\"user\""), "claude stdin is the raw prompt; extra args dropped");
        assert!(!agy_marker.exists());
        // A provider without a sandbox refuses instead of silently falling back to agy.
        let err = compose_with(r, input("work", "回复", &[]), "", &BrainConfig { provider: "opencode".into(), ..BrainConfig::default() }).unwrap_err();
        assert!(err.contains("未存草稿") && err.contains(crate::brain::oneshot::UNSUPPORTED) && !agy_marker.exists(), "{err}");
    }

    #[test]
    fn isolated_prompt_refusals_failures_and_cleanup() {
        let root = root_with_data();
        let r = root.path();
        let d = compose_with(r, input("work", "接口文档今天下班前给他", &["wx3:w1", "wx3:unknown"]), "", &fake_agy(r, "好的，接口文档今天下班前发你", false)).unwrap();
        assert_eq!((d.text.as_str(), d.intent.as_str(), d.domain.as_str()), ("好的，接口文档今天下班前发你", "接口文档今天下班前给他", "work"));
        let prompt = util::read_text(&r.join("prompt.log")).unwrap();
        for ok in ["接口文档今天能给吗", "上周的联调排期定了", "工作接口文档周五前交付"] { assert!(prompt.contains(ok)); }
        for leak in ["侧业务绝密底价", "侧业务接口事实", "侧业务文件接口事实", "全局事实接口偏好", "主人全局档案绝密行", "灵魂绝密风格", "主会话原文不应被存"] { assert!(!prompt.contains(leak)); }
        assert_eq!(outbox::list(r, Some("work"), None).unwrap().len(), 1);
        let used = usage_rows(r);
        assert_eq!((used.len(), &used[0]["domain"], &used[0]["provider"], &used[0]["input_tokens"], &used[0]["output_tokens"]), (1, &json!("work"), &json!("agy"), &json!(10), &json!(5)));

        let root2 = root_with_data();
        let r2 = root2.path();
        let ok_cfg = fake_agy(r2, "好的", false);
        assert!(compose_with(r2, input("work", "回复一下", &["wx3:s1"]), "", &ok_cfg).unwrap_err().contains("wx3:s1"));
        assert!(compose_with(r2, input("work", "顺便提一下 Sidekick 的进展", &[]), "", &ok_cfg).unwrap_err().contains("Sidekick"));
        assert!(!r2.join("prompt.log").exists());
        assert!(compose_with(r2, input("work", "说好的", &[]), "", &fake_agy(r2, "好的，Sidekick 那边也一起处理", false)).unwrap_err().contains("Sidekick"));
        assert_eq!(util::jsonl(&r2.join("state/domain_guard.jsonl")).iter().map(|v| util::s(&v["artifact"])).collect::<Vec<_>>(), ["draft_source", "draft_intent", "draft_output"]);
        let fail = fake_agy(r2, "", true);
        assert!(compose_with(r2, input("work", "回复一下", &["wx3:w1"]), "", &fail).unwrap_err().contains("未存草稿"));
        for bad in [compose_with(r2, input("work", "回复", &[]), "", &fake_agy(r2, "   ", false)), compose_with(r2, input("work", "  ", &[]), "", &fail), compose_with(r2, input("all", "x", &[]), "", &fail)] { assert!(bad.is_err()); }
        assert!(outbox::list(r2, None, None).unwrap().is_empty());
        for (raw, exp) in [("```\n好的\n```", "好的"), ("```text\n好的\n```", "好的"), ("“好的，周五见”", "好的，周五见"), ("  好的  ", "好的"), ("“A”和“B”", "“A”和“B”")] { assert_eq!(clean_output(raw), exp); }
    }

    fn job<'a>(draft: &'a outbox::NewDraft, points: &'a str, style: &'a str) -> Job<'a> { Job { draft, points, style, inferred_sources: false } }
    fn sampled(turns: &[&[&str]]) -> Voice {
        Voice {
            level: Level::Mixed, chat: "研发群".into(), own_turns: 1, turns: turns.iter().map(|t| t.iter().map(|b| b.to_string()).collect()).collect(),
            facts: Some(reply_voice::Facts { median_chars: 8, long_chars: 21, split_pct: 40, full_stop_pct: 3 }),
        }
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        let msg = |body: &str| search::IndexedMessage { ts: "2026-12-05 10:00".into(), chat: "研发群".into(), sender: "王大锤".into(), body: body.into(), doc_id: String::new(), chat_type: String::new(), domain: "work".into(), channel: "wechat".into(), direction: "in".into(), chat_id: String::new() };
        let ctx = DomainContext {
            sources: vec![msg("接口文档今天能给吗")], recent: vec![msg("上周的联调排期定了")], todo: Some("整理接口文档".into()), facts: vec!["接口文档周五前交付".into()],
            reply_style: "对领导正式一点".into(), voice: sampled(&[&["在的", "我看下\n晚点给你"], &["行，那就这么定"]]),
        };
        let p = build_prompt(Locale::ZhCn, "工作", &job(&input("work", "", &["wx3:w1"]), "今天下班前给", "短一点"), &ctx);
        snap("draft_compose", &p, Some(r));
        // Order: points, this time's request, workspace requirement, habits, samples, messages, to-do, memory.
        let at: Vec<usize> = ["今天下班前给", "短一点", "对领导正式一点", "8 字左右", "- 在的 ⏎ 我看下 ⏎ 晚点给你", "接口文档今天能给吗", "上周的联调排期定了", "整理接口文档", "接口文档周五前交付"].iter().map(|n| p.find(n).unwrap_or_else(|| panic!("{n}: {p}"))).collect();
        assert!(at.is_sorted(), "{at:?}");
        let feishu = outbox::NewDraft { channel: "feishu".into(), ..input("work", "", &[]) };
        snap("draft_compose_bare", &build_prompt(Locale::ZhCn, "工作", &job(&feishu, "收到", ""), &DomainContext::default()), Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::prompts::assert_en as en;
        let msg = |body: &str| search::IndexedMessage { ts: "2026-12-05 10:00".into(), chat: "dev".into(), sender: "Bob".into(), body: body.into(), doc_id: String::new(), chat_type: String::new(), domain: "work".into(), channel: "wechat".into(), direction: "in".into(), chat_id: String::new() };
        let ctx = DomainContext {
            sources: vec![msg("docs today?")], recent: vec![msg("schedule set")], todo: Some("write docs".into()), facts: vec!["docs due Friday".into()],
            reply_style: "keep it formal".into(), voice: sampled(&[&["yep", "on it"], &["sounds good to me"]]),
        };
        let draft = outbox::NewDraft { to: "Bob".into(), ..input("work", "", &["wx3:w1"]) };
        let p = build_prompt(Locale::En, "Work", &job(&draft, "today before 6pm", "shorter"), &ctx);
        en("draft_compose", &p);
        assert!(p.contains("Write a WeChat message to \"Bob\"") && p.contains("## Original messages to reply to\n- [2026-12-05 10:00] dev / Bob: docs today?") && p.contains("- yep ⏎ on it\n"), "{p}");
        let mail = outbox::NewDraft { channel: "other".into(), ..draft };
        assert!(build_prompt(Locale::En, "Work", &job(&mail, "x", ""), &DomainContext::default()).starts_with("Write a message to \"Bob\""));
    }

    /// Fake agy answering with `replies` in turn (the last one repeats); every prompt is appended to `prompt.log`.
    pub(crate) fn fake_replies(dir: &Path, replies: &[&str]) -> BrainConfig {
        let cases: String = replies.iter().enumerate().map(|(i, text)| {
            let res = json!({"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","num_turns":1,"response":text,"usage":{}}});
            format!("  {}) cat <<'EOF'\n{res}\nEOF\n  ;;\n", if i + 1 == replies.len() { "*".to_string() } else { (i + 1).to_string() })
        }).collect();
        let script = write_exec_script(dir, "fake-seq.sh", &format!(
            "#!/bin/sh\ncd '{}'\ncat >> prompt.log\necho x >> calls.log\nn=$(wc -l < calls.log | tr -d ' ')\ncase \"$n\" in\n{cases}esac\n", dir.display()));
        BrainConfig { provider: "agy".into(), binary: script.to_string_lossy().into_owned(), ..BrainConfig::default() }
    }
    pub(crate) fn calls(r: &Path) -> usize { util::read_text(&r.join("calls.log")).map_or(0, |t| t.lines().count()) }
    fn todo_input(r: &Path, text: &str) -> outbox::NewDraft {
        let tid = util::s(&Todos::new(r).add("work", "triage", "P1", "回复接口排期", &json!({})).unwrap()["todo"]["id"]);
        outbox::NewDraft { text: text.into(), intent: String::new(), todo_id: Some(tid), ..input("work", "", &[]) }
    }
    fn for_todo(r: &Path, d: outbox::NewDraft, cfg: &BrainConfig) -> Result<outbox::Draft> { compose_for_todo_with(r, d, "短一点", false, || Ok(cfg.clone())) }

    #[test]
    fn fact_check_names_only_unsupported_numbers_and_links() {
        let check = |src: &str, out: &str| { let mut e = Evidence::default(); e.add(src); e.unsupported(out) };
        for (src, out) in [
            ("报价 12,800 元，优惠 15%", "一共１２８００，便宜 15 %"), ("2026-01-05 09:00 开会", "1月5号 9:00 见"), ("版本 v2.3.1 修复 PR #482", "发了 2.3.1，看 PR482"),
            ("约 30 秒，1.5 万", "30s 左右，1.5万"), ("见 https://docs.example.com/a/1?x=2", "看这个 https://docs.example.com/a/1?x=2。"), ("299 元", "299.00"), ("三个人", "3 个人，P1"),
        ] { assert!(check(src, out).is_empty(), "{src} / {out}: {:?}", check(src, out)); }
        for (src, out, bad) in [
            ("今天给", "明天 18 点给", "18"), ("涨了 20 个", "涨了 20%", "20%"), ("一共 1200", "一共 120", "120"), ("单号 A1024", "单号 B1024", "b1024"), ("版本 2.3", "版本 2.4", "2.4"),
            ("看文档", "看 https://made.example.com/up", "https://made.example.com/up"), ("看 https://a.example.com/x", "看 https://a.example.com/y", "https://a.example.com/y"), ("看文档", "看 made-up.com/pay", "made-up.com/pay"),
            ("看文档", "看 https://a.example.com/<redacted>", "<redacted>"),
        ] { assert!(check(src, out).contains(&bad.to_string()), "{src} / {out}: {:?}", check(src, out)); }
        assert_eq!((retry_budget(0), retry_budget(70), retry_budget(71), retry_budget(200)), (Some(90), Some(20), None, None));
    }

    #[test]
    fn todo_drafts_are_rewritten_retried_and_fall_back_flagged() {
        use crate::reply_voice::tests::{chatter, seed, wx};
        // Only an old sample (not among the recent messages) says 7788: an invented number like any other, so the text is written again.
        let root = root_with_data(); let r = root.path();
        let mut rows = chatter("work", "王大锤", "wx_chui", 16, "我晚点看看");
        rows.push(wx("old", "work", "王大锤", "wx_chui", 90_000, true, "房号 7788 哈"));
        seed(r, &rows);
        util::write_json(&r.join("config/domains.json"), &{ let mut d = util::read_json(&r.join("config/domains.json")); d["domains"][0]["reply_style"] = json!("对客户客气一点"); d }).unwrap();
        let cfg = fake_replies(r, &["今天 18:30 给你，房号 7788", "今天 18:30 给你\n辛苦等下"]);
        let d = for_todo(r, todo_input(r, "接口文档今天 18:30 发出"), &cfg).unwrap();
        assert_eq!((d.text.as_str(), d.unvoiced, calls(r)), ("今天 18:30 给你\n辛苦等下", false, 2));
        assert_eq!(usage_rows(r).len(), 2, "the rejected first attempt counts too");
        assert_eq!(d.voice, Some(VoiceInfo { level: Level::Person, chat: "王大锤".into(), turns: 17 }));
        let prompt = util::read_text(&r.join("prompt.log")).unwrap();
        assert!(["接口文档今天 18:30 发出", "短一点", "对客户客气一点", "房号 7788 哈", "都找不到：7788"].iter().all(|n| prompt.contains(n)), "{prompt}");

        // Wrong twice, then a failing engine: the agent's own text is kept and flagged; an owner edit clears the flag.
        for fail in [false, true] {
            let root = root_with_data(); let r = root.path();
            let cfg = if fail { fake_agy(r, "", true) } else { fake_replies(r, &["明天 99 点", "后天 98 点"]) };
            let d = for_todo(r, todo_input(r, "接口文档今天发出"), &cfg).unwrap();
            assert_eq!((d.text.as_str(), d.unvoiced, d.voice.is_none(), calls(r)), ("接口文档今天发出", true, true, if fail { 0 } else { 2 }));
            assert!(!outbox::update_text(r, &d.id, "今天发").unwrap().unvoiced);
        }
    }

    #[test]
    fn exact_is_verbatim_and_refusals_come_before_the_model() {
        let root = root_with_data(); let r = root.path();
        let base = todo_input(r, "原话 77 一字不改");
        let d = compose_for_todo_with(r, base.clone(), "", true, || panic!("no engine needed")).unwrap();
        assert_eq!((d.text.as_str(), d.unvoiced, d.voice), ("原话 77 一字不改", false, None));
        assert!(usage_rows(r).is_empty(), "no model call, no usage");
        let cfg = fake_replies(r, &["好的"]);
        let with = |f: &dyn Fn(&mut outbox::NewDraft)| { let mut d = base.clone(); f(&mut d); for_todo(r, d, &cfg) };
        assert!(with(&|d| d.text = "Sidekick 也一起".into()).unwrap_err().contains("Sidekick"));
        assert!(with(&|d| d.source_ids = vec!["wx3:s1".into()]).unwrap_err().contains("wx3:s1"));
        assert!(with(&|d| d.todo_id = Some("t_missing".into())).is_err() && with(&|d| d.text = " ".into()).is_err());
        assert!(compose_for_todo_with(r, base.clone(), &"长".repeat(MAX_STYLE_CHARS + 1), false, || Ok(cfg.clone())).is_err());
        assert_eq!(calls(r), 0, "refused before any model call");
        assert_eq!(outbox::list(r, None, None).unwrap()[0].text, "原话 77 一字不改");
        // A rewrite naming another workspace is dropped; the guarded original is saved instead.
        std::fs::write(r.join("calls.log"), "").unwrap();
        let d = for_todo(r, base.clone(), &fake_replies(r, &["原话，Sidekick 也是"])).unwrap();
        assert_eq!((d.text.as_str(), d.unvoiced), ("原话 77 一字不改", true));
    }

    #[test]
    fn delivery_drafts_follow_the_owner_switch() {
        let root = root_with_data(); let r = root.path();
        let deliver = || crate::task_session::draft_reply(r, "work", Some("t_abc123"), &["wx3:w1".into()], "# 结论\n完成\n\n## 回复草稿\n文档今日发出\n");
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_draft_reply": false}})).unwrap();
        assert_eq!(deliver(), (None, None));
        assert!(outbox::list(r, None, None).unwrap().is_empty());
        util::write_json(&r.join("config/events.json"), &json!({"coding_loop": {"auto_draft_reply": true}})).unwrap();
        let (id, error) = deliver();
        assert_eq!(error, None);
        let saved = outbox::list(r, Some("work"), None).unwrap();
        assert_eq!((saved.len(), saved[0].id.as_str()), (1, id.unwrap().as_str()));
        assert!(saved[0].unvoiced && saved[0].text == "文档今日发出");
    }

    #[test]
    fn background_rewrite_never_touches_a_changed_draft() {
        let root = root_with_data(); let r = root.path();
        let cfg = fake_replies(r, &["今天发你哈"]);
        let saved = || outbox::create(r, outbox::NewDraft { text: "文档今日发出".into(), unvoiced: true, ..input("work", "", &["wx3:w1"]) }).unwrap();
        let now = |id: &str| outbox::list(r, Some("work"), None).unwrap().into_iter().find(|d| d.id == id).unwrap();
        let d = saved();
        assert_eq!(rewrite_saved(r, &d, &cfg).unwrap().unwrap().text, "今天发你哈");
        assert!(!now(&d.id).unvoiced);
        let edited = saved();
        outbox::update_text(r, &edited.id, "主人改过的").unwrap();
        let copied = saved();
        outbox::update_status(r, &copied.id, "copied").unwrap();
        let discarded = saved();
        outbox::update_status(r, &discarded.id, "discarded").unwrap();
        for (d, text) in [(edited, "主人改过的"), (copied, "文档今日发出"), (discarded, "文档今日发出")] {
            assert_eq!(rewrite_saved(r, &d, &cfg).unwrap(), None);
            assert_eq!(now(&d.id).text, text);
        }
        let failed = saved();
        assert!(rewrite_saved(r, &failed, &fake_agy(r, "", true)).is_err() && now(&failed.id).unvoiced);
    }
}
