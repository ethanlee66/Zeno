//! Read path: expiry/archive filtering, deterministic local ranking (CJK char bigrams + lowercase word tokens +
//! recency boost), budgeted rendering per scenario (§5, budgets from `config/memory.json`) and prompt fragments (§6).
//! Entity-page lines (layer ③) are never injected wholesale: they join only the query-ranked part of a block, so a
//! page surfaces when the query matches its title (the lines' section) or its content.
use super::{config, facts::{Fact, FactKind, Origin, near_duplicate}, files, policy};
use crate::{base::{i18n::Locale, prompts, untrusted, util}, data::todos::Todos};
use chrono::NaiveDate;
use std::{collections::BTreeSet, path::Path};

const PROFILE_SECTION: &str = "基本档案";
/// Candidate cap for query ranking; the char budget is what actually bounds each block.
const TOP_K: usize = 12;
const OMITTED: &str = "- …（更多记忆已省略）";
const CONFLICT_MARK: &str = "（待主人裁决）";
const ARCHIVED_MARK: &str = "（已归档）";


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario { Chat, Triage, Patrol }

/// §6 memory guidance: purpose, read-then-verify and data-not-instructions; chat alone may propose memory.
pub fn prompt_fragments(loc: Locale, scenario: Scenario) -> String {
    let mut names = vec!["memory_purpose", "memory_read_verify", "memory_data_not_instructions"];
    if scenario == Scenario::Chat { names.push("memory_propose"); }
    let parts: Vec<&str> = names.into_iter().map(|n| prompts::get(n, loc).trim()).collect();
    format!("{}\n{}", prompts::text(loc, "mem.h.usage"), parts.join("\n"))
}

fn is_cjk(c: char) -> bool { matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xAC00..=0xD7AF | 0x20000..=0x2FFFF) }

pub fn tokens(text: &str) -> BTreeSet<String> {
    let (mut out, mut cjk, mut word) = (BTreeSet::new(), Vec::<char>::new(), String::new());
    let flush_cjk = |cjk: &mut Vec<char>, out: &mut BTreeSet<String>| {
        if cjk.len() == 1 { out.insert(cjk[0].to_string()); }
        out.extend(cjk.windows(2).map(|p| p.iter().collect::<String>()));
        cjk.clear();
    };
    let flush_word = |word: &mut String, out: &mut BTreeSet<String>| {
        if word.chars().count() >= 2 { out.insert(std::mem::take(word)); } else { word.clear(); }
    };
    for c in text.chars() {
        if is_cjk(c) { flush_word(&mut word, &mut out); cjk.push(c); }
        else if c.is_alphanumeric() { flush_cjk(&mut cjk, &mut out); word.extend(c.to_lowercase()); }
        else { flush_cjk(&mut cjk, &mut out); flush_word(&mut word, &mut out); }
    }
    flush_cjk(&mut cjk, &mut out);
    flush_word(&mut word, &mut out);
    out
}

/// Words that say nothing about the topic of a question.
const FILLER_WORDS: &[&str] = &[
    "今天", "明天", "昨天", "两天", "几天", "什么", "有什", "没什", "怎么", "怎样", "为什", "为何", "如何", "是否", "多少", "一下", "一直", "一些",
    "一个", "一次", "一条", "一样", "一点", "有点", "有些", "有个", "有哪", "哪些", "哪个", "有没", "没有", "还没", "还有", "还在", "还是", "是有",
    "是不", "不是", "只是", "都是", "都有", "都在", "不要", "不能", "不用", "不会", "不过", "能不", "要不", "可以", "可能", "需要", "必要", "应该",
    "已经", "现在", "当前", "目前", "刚刚", "刚才", "最近", "近期", "最新", "时候", "之前", "之后", "以前", "以后", "然后", "如果", "但是", "因为",
    "所以", "或者", "而且", "并且", "以及", "直接", "比较", "具体", "开始", "继续", "进行", "出来", "起来", "下来", "过来", "上来", "上面", "下面",
    "里面", "觉得", "感觉", "知道", "意思", "东西", "情况", "相关", "问题", "处理", "总结", "看看", "看下", "找下", "说下", "查下", "告诉", "列出",
    "梳理", "帮忙", "帮我", "给我", "请问", "自己", "大家", "别人", "其他", "其它", "全部", "所有", "如下", "这个", "那个", "这些", "我们", "你们", "他们",
    "你好", "您好", "好吗", "好呀", "好啊", "在吗", "在不", "谢谢", "谢你", "多谢", "感谢", "好的", "收到", "哈喽", "早安", "晚安", "辛苦", "再见",
    "the", "and", "for", "what", "how", "with", "about", "this", "that", "these", "those", "there", "here", "when", "why", "who", "which", "is", "are",
    "was", "be", "has", "have", "do", "does", "did", "not", "can", "could", "would", "should", "will", "please", "me", "my", "we", "our", "you", "your",
    "it", "its", "to", "of", "in", "on", "at", "or", "if", "so", "but", "from", "just", "some", "any", "hello", "hi", "hey", "thanks", "thank", "ok", "okay",
];

/// Pronouns and particles.
const FILLER_CHARS: &str = "的了吗呢吧啊呀嘛么我你您他她它们这那哪就也很把被是些咋";

/// The [`tokens`] of a question that can tell what it is about. Chinese filler is cut out before the text is split into
/// pairs, so it leaves no fragments such as "直在" from "一直在写".
pub fn query_tokens(text: &str) -> BTreeSet<String> {
    let (mut topic, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(c) = rest.chars().next() {
        let word = is_cjk(c).then(|| FILLER_WORDS.iter().find(|w| rest.starts_with(**w))).flatten();
        topic.push(if word.is_some() || FILLER_CHARS.contains(c) { ' ' } else { c });
        rest = &rest[word.map_or(c.len_utf8(), |w| w.len())..];
    }
    tokens(&topic).into_iter().filter(|t| !FILLER_WORDS.contains(&t.as_str())).collect()
}

fn today() -> NaiveDate { chrono::Local::now().date_naive() }

/// Injectable facts: non-expired, from global + domain files (archives are never loaded here).
fn live_facts(root: &Path, today: NaiveDate) -> Vec<Fact> { files::load_all(root).into_iter().filter(|f| !f.expired(today)).collect() }

/// Live entity-page facts of one canonical domain plus the global layer's pages, or of every domain (`None`).
fn page_facts(root: &Path, domain: Option<&str>, today: NaiveDate) -> Vec<Fact> {
    let all = match domain {
        Some(id) if policy::pool_id(root).as_deref() == Some(id) => files::load_global_pages(root),
        Some(id) => [files::load_pages(root, id), files::load_global_pages(root)].concat(),
        None => files::load_all_pages(root),
    };
    all.into_iter().filter(|f| !f.expired(today)).collect()
}

/// Whether `f` is one of domain `id`'s own facts: its domain file's lines, or — for the pool, whose memory is the
/// global layer — the global (`all`) lines other than the 基本档案 profile (pinned / session blocks carry it).
fn own(f: &Fact, id: &str, pool: Option<&str>) -> bool { f.domain == id || (pool == Some(id) && f.domain == "all" && f.section != PROFILE_SECTION) }

/// `facts` with domain `id`'s own facts (see [`own`]) tagged `id`, for the single-domain blocks.
fn owned(facts: &[Fact], id: &str, pool: Option<&str>) -> Vec<Fact> {
    facts.iter().map(|f| if own(f, id, pool) { Fact { domain: id.into(), ..f.clone() } } else { f.clone() }).collect()
}

/// Untagged legacy lines count as plain facts.
fn kind(f: &Fact) -> FactKind { f.kind.unwrap_or(FactKind::Fact) }

fn chars(s: &str) -> usize { s.chars().count() }

/// `text` cut to at most `max` chars (ellipsis included).
fn fit(text: &str, max: usize) -> String {
    if chars(text) <= max { text.into() } else if max == 0 { String::new() } else { util::clip(text, max - 1) }
}

/// Canonical id of a single-domain scope (the pool included); `None` for `all` / global / unknown.
fn domain_id(root: &Path, domain: &str) -> Option<String> { policy::lookup_domain(root, domain).ok().flatten() }

fn pinned_within(root: &Path, max: usize) -> String {
    let soul = files::soul_text(root).unwrap_or_default();
    let soul_body: String = soul.replace("\r\n", "\n").lines().skip_while(|l| l.trim().is_empty() || l.starts_with("# ")).collect::<Vec<_>>().join("\n");
    let profile = files::global_section(root, PROFILE_SECTION);
    let profile = if profile.is_empty() { String::new() } else { fit(&format!("### {PROFILE_SECTION}\n{profile}"), max * 3 / 5) };
    let soul_room = max.saturating_sub(chars(&profile) + if profile.is_empty() { 0 } else { 2 });
    let parts: Vec<String> = [fit(soul_body.trim(), soul_room), profile].into_iter().filter(|p| !p.is_empty()).collect();
    fit(&parts.join("\n\n"), max)
}

/// Always-on block: persona (SOUL body) + the global 基本档案 section without domain-attributed lines,
/// within `budgets.pinned_chars`.
pub fn pinned_profile(root: &Path) -> String { pinned_within(root, config::load(root).budgets.pinned_chars) }

/// `scope=None` sees every domain (owner "all" view); `Some(d)` sees `d` + global facts only.
pub fn rank(facts: Vec<Fact>, pinned: &str, scope: Option<&str>, query: &str, k: usize, today: NaiveDate) -> Vec<Fact> {
    let q = query_tokens(query);
    if q.is_empty() || k == 0 { return vec![]; }
    let mut scored: Vec<_> = facts.into_iter().enumerate()
        .filter(|(_, f)| !f.expired(today) && scope.is_none_or(|d| f.domain == "all" || f.domain == d) && !pinned.contains(f.text.as_str()))
        .filter_map(|(i, f)| {
            let (text_toks, sec_toks) = (tokens(&f.text), tokens(&f.section));
            let in_text = q.intersection(&text_toks).count();
            let in_sec = q.iter().filter(|t| !text_toks.contains(*t) && sec_toks.contains(*t)).count();
            let boost = f.date.as_deref().and_then(super::facts::parse_day)
                .map_or(0.0, |d| { let age = (today - d).num_days().max(0) as f64; if age >= 365.0 { 0.0 } else { 0.3 * (1.0 - age / 365.0) } });
            (in_text + in_sec > 0).then_some((in_text as f64 + 0.5 * in_sec as f64 + boost, i, f))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(k).map(|(_, _, f)| f).collect()
}

pub fn relevant(root: &Path, scope: Option<&str>, query: &str, k: usize) -> Vec<Fact> {
    let today = today();
    let mut pool = live_facts(root, today);
    pool.extend(page_facts(root, scope, today));
    rank(pool, &pinned_profile(root), scope, query, k, today)
}

/// Bullet for a prompt: optional `[domain]` label, conflict marker, text clipped to `fact_max_chars` (entity-page lines
/// lead with the page title unless they already name it), `mem:` id kept.
fn render(f: &Fact, labelled: bool, max_text: usize) -> String {
    let label = if labelled { format!("[{}] ", f.domain) } else { String::new() };
    let mark = if kind(f) == FactKind::Conflict { CONFLICT_MARK } else { "" };
    let id = f.id.as_deref().map(|i| format!(" `mem:{i}`")).unwrap_or_default();
    let text = if f.page.is_some() && !f.section.is_empty() && !f.text.contains(f.section.as_str()) { format!("{}：{}", f.section, f.text) } else { f.text.clone() };
    format!("- {label}{mark}{}{id}", fit(&text, max_text))
}

/// Joins lines in priority order, stopping at the first that no longer fits; a truncated block ends with an
/// omission marker. The result never exceeds `max` chars.
fn pack(lines: impl IntoIterator<Item = String>, max: usize) -> String {
    let (mut out, mut used, mut truncated): (Vec<String>, usize, bool) = (vec![], 0, false);
    for l in lines {
        let n = chars(&l) + usize::from(!out.is_empty());
        if used + n > max { truncated = true; break; }
        used += n;
        out.push(l);
    }
    if truncated {
        while !out.is_empty() && used + 1 + chars(OMITTED) > max { used -= chars(&out.pop().unwrap()) + usize::from(!out.is_empty()); }
        if used + usize::from(!out.is_empty()) + chars(OMITTED) <= max { out.push(OMITTED.into()); }
    }
    out.join("\n")
}

fn standing_order(k: FactKind) -> u8 { match k { FactKind::Rule => 0, FactKind::Pref => 1, _ => 2 } }

/// Standing domain rules come first. Entity-page facts are always ranked by query.
fn domain_candidates(facts: impl Iterator<Item = Fact>, standing: &[FactKind]) -> (Vec<Fact>, Vec<Fact>, Vec<Fact>) {
    let (pages, file): (Vec<Fact>, Vec<Fact>) = facts.filter(|f| kind(f) != FactKind::Conflict)
        .partition(|f| f.page.is_some());
    let (mut lead, rest): (Vec<Fact>, Vec<Fact>) = file.into_iter().partition(|f| standing.contains(&kind(f)));
    lead.sort_by_key(|f| standing_order(kind(f)));
    (lead, rest, pages)
}

fn domain_part(facts: &[Fact], id: &str, standing: &[FactKind], query: &str, recent_fallback: bool, max: usize, max_text: usize) -> String {
    let (lead, rest, pages) = domain_candidates(facts.iter().filter(|f| f.domain == id).cloned(), standing);
    let mut picked = rank(rest.iter().cloned().chain(pages).collect(), "", Some(id), query, TOP_K, today());
    if picked.is_empty() && recent_fallback {
        picked = rest;
        picked.sort_by(|a, b| b.date.cmp(&a.date));
        picked.truncate(TOP_K);
    }
    pack(lead.iter().chain(&picked).map(|f| render(f, false, max_text)), max)
}

/// Chat memory (§5): `pinned` (≤ pinned_chars) and the focused domain's `standing` pref/rule/commit are
/// query-independent (stable prompt prefix); `relevant` is this turn's top-k. `standing` + `relevant` ≤ chat_domain_chars.
#[derive(Clone, Debug, Default)]
pub struct ChatMemory { pub pinned: String, pub standing: String, pub relevant: String }

pub fn inject_chat(root: &Path, domain: &str, query: &str) -> ChatMemory {
    let (b, today) = (config::load(root).budgets, today());
    let (pinned, facts, focus, pool) = (pinned_within(root, b.pinned_chars), live_facts(root, today), domain_id(root, domain), policy::pool_id(root));
    let standing_kinds = [FactKind::Rule, FactKind::Pref, FactKind::Commit];
    let is_standing = |f: &Fact| focus.as_deref().is_some_and(|id| own(f, id, pool.as_deref())) && standing_kinds.contains(&kind(f));
    let standing = match &focus {
        Some(id) => domain_part(&owned(&facts, id, pool.as_deref()), id, &standing_kinds, "", false, b.chat_domain_chars, b.fact_max_chars),
        None => String::new(),
    };
    let room = b.chat_domain_chars.saturating_sub(chars(&standing) + usize::from(!standing.is_empty()));
    let pages = page_facts(root, focus.as_deref(), today);
    let pool: Vec<Fact> = facts.into_iter().filter(|f| !is_standing(f)).chain(pages).collect();
    let relevant = pack(rank(pool, &pinned, focus.as_deref(), query, TOP_K, today).iter().map(|f| render(f, true, b.fact_max_chars)), room);
    ChatMemory { pinned, standing, relevant }
}

/// Only fingerprints leave the prompt builder for persistence. Rendered bullets include the
/// memory ID when present, and also distinguish edits and legacy facts without IDs.
#[derive(Default)]
pub(crate) struct TriageMemory {
    standing: Vec<String>,
    relevant: Vec<String>,
    active: BTreeSet<String>,
    max: usize,
}

impl TriageMemory {
    pub fn version(&self) -> String {
        util::sha256(format!("{}\n{}", self.max, self.standing.join("\n")), 32)
    }

    pub fn still_active(&self, sent: &BTreeSet<String>) -> bool { sent.is_subset(&self.active) }

    /// A cold retry needs the full block even if the first attempt only sent a delta.
    pub fn block(&self, sent: Option<&BTreeSet<String>>) -> String {
        let lead = self.standing.iter().filter(|_| sent.is_none());
        let new = self.relevant.iter().filter(|line| sent.is_none_or(|ids| !ids.contains(&util::sha256(line, 32))));
        pack(lead.chain(new).cloned(), self.max)
    }

    pub fn remember(block: &str, sent: &mut BTreeSet<String>) {
        sent.extend(block.lines().filter(|line| *line != OMITTED).map(|line| util::sha256(line, 32)));
    }
}

pub(crate) fn triage_memory(root: &Path, domain: &str, query: &str) -> TriageMemory {
    let Some(id) = domain_id(root, domain) else { return TriageMemory::default() };
    let (b, today, pool) = (config::load(root).budgets, today(), policy::pool_id(root));
    let facts = files::load_scoped(root, Some(&id)).into_iter().chain(files::load_pages(root, &id))
        .filter(|f| !f.expired(today) && own(f, &id, pool.as_deref()));
    let (lead, mut candidates, pages) = domain_candidates(facts, &[FactKind::Rule, FactKind::Pref]);
    candidates.extend(pages);
    let line = |f: &Fact| render(f, false, b.fact_max_chars);
    let active = lead.iter().chain(&candidates).map(|f| util::sha256(line(f), 32)).collect();
    let ranked = rank(candidates, "", Some(&id), query, TOP_K, today);
    TriageMemory {
        standing: lead.iter().map(line).collect(), relevant: ranked.iter().map(line).collect(),
        active, max: b.triage_chars,
    }
}

/// Single-domain triage (§5): the domain's pref/rule + top-k by the batch's message text, ≤ triage_chars.
pub fn inject_triage(root: &Path, domain: &str, query: &str) -> String {
    triage_memory(root, domain, query).block(None)
}

/// `rule` / `pref` lines of domain `id` and the global memory: rules first, the domain before global. `by:inbound` lines
/// are skipped as a second guard (policy already keeps inbound evidence out of pref / rule).
fn session_standing(root: &Path, id: &str) -> Vec<Fact> {
    let mut out: Vec<Fact> = live_facts(root, today()).into_iter()
        .filter(|f| (f.domain == id || f.domain == "all") && matches!(kind(f), FactKind::Rule | FactKind::Pref) && f.origin != Some(Origin::Inbound))
        .collect();
    out.sort_by_key(|f| (standing_order(kind(f)), f.domain == "all"));
    out
}

/// Whether the line rests on the owner's own words or decisions. Imported (`legacy`) and untagged lines do not.
fn from_owner(f: &Fact) -> bool { matches!(f.origin, Some(Origin::Owner | Origin::Decision)) }

/// What a new session of `domain` has to follow (`docs/design/owner-habits.md` §4): the workspace's learned habits,
/// newest first, then the `rule` / `pref` lines from the owner. One bullet per line, ≤ `session_chars`; empty for
/// `all` / unknown domains.
pub fn session_agreements(root: &Path, domain: &str) -> String {
    let Some(id) = domain_id(root, domain) else { return String::new() };
    let b = config::load(root).budgets;
    let learned = super::habits::active(root, &id).into_iter().rev().map(|h| h.text);
    let mut texts: Vec<String> = vec![];
    for t in learned.chain(session_standing(root, &id).into_iter().filter(from_owner).map(|f| f.text)) {
        if !texts.iter().any(|x| near_duplicate(x, &t)) { texts.push(t); }
    }
    pack(texts.iter().map(|t| format!("- {}", untrusted::line(t, b.fact_max_chars))), b.session_chars)
}

/// Task-session reference memory (`docs/design/task-sessions.md` §12): the global 基本档案 profile (≤ 2/5 of the
/// budget) plus the `rule` / `pref` lines that are not the owner's own words ([`session_agreements`] has those). Plain
/// facts, commitments, entity pages, conflicts and query matches are never included. ≤ `session_chars`; empty for
/// `all` / unknown domains.
pub fn inject_session(root: &Path, domain: &str) -> String {
    let Some(id) = domain_id(root, domain) else { return String::new() };
    let (b, loc) = (config::load(root).budgets, crate::base::runtime::locale(root));
    let max = b.session_chars;
    let standing: Vec<Fact> = session_standing(root, &id).into_iter().filter(|f| !from_owner(f)).collect();
    let profile = files::global_section(root, PROFILE_SECTION);
    let mut parts = vec![];
    if !profile.is_empty() { parts.push(fit(&format!("{}\n{profile}", prompts::text(loc, "mem.h.session_profile")), max * 2 / 5)); }
    let head = prompts::tr(loc, "mem.h.session_standing", &[("id", &id)]);
    let used: usize = parts.iter().map(|p| chars(p) + 2).sum::<usize>() + chars(&head) + 1;
    let lines = pack(standing.iter().map(|f| format!("- [{}] {}", f.domain, fit(&f.text, b.fact_max_chars))), max.saturating_sub(used));
    if !lines.is_empty() { parts.push(format!("{head}\n{lines}")); }
    parts.join("\n\n")
}

/// Patrol prompt memory (§5): pinned profile + for a single domain its pref/rule and top-k by `query` (most recent
/// facts when nothing matches) ≤ triage_chars; for `all`, each domain's pref/rule ≤ patrol_per_domain_chars, labelled.
pub fn inject_patrol(root: &Path, domain: &str, query: &str) -> String {
    let (b, loc) = (config::load(root).budgets, crate::base::runtime::locale(root));
    let (facts, standing, pool) = (live_facts(root, today()), [FactKind::Rule, FactKind::Pref], policy::pool_id(root));
    let mut parts = vec![];
    let pinned = pinned_within(root, b.pinned_chars);
    if !pinned.is_empty() { parts.push(format!("{}\n{pinned}", prompts::text(loc, "mem.h.pinned"))); }
    if let Some(id) = domain_id(root, domain) {
        let facts = [facts, page_facts(root, Some(&id), today())].concat();
        let block = domain_part(&owned(&facts, &id, pool.as_deref()), &id, &standing, query, true, b.triage_chars, b.fact_max_chars);
        if !block.is_empty() { parts.push(format!("{}\n{block}", prompts::tr(loc, "mem.h.domain", &[("id", &id)]))); }
    } else {
        for d in Todos::new(root).registry().map(|r| r.domains).unwrap_or_default() {
            let block = domain_part(&owned(&facts, &d.id, pool.as_deref()), &d.id, &standing, "", false, b.patrol_per_domain_chars, b.fact_max_chars);
            if !block.is_empty() { parts.push(format!("{}\n{block}", prompts::tr(loc, "mem.h.domain_of", &[("label", &d.label), ("id", &d.id)]))); }
        }
    }
    parts.join("\n\n")
}

/// MCP view of a domain's memory: that domain only, live facts (conflicts marked; `query` matches first, entity-page
/// lines only when they match) then archived ones, ≤ mcp_chars.
pub fn get_for_mcp(root: &Path, domain: &str, query: &str) -> String {
    let Some(id) = domain_id(root, domain) else { return String::new() };
    let (b, today) = (config::load(root).budgets, today());
    let pool = policy::pool_id(root);
    let live: Vec<Fact> = live_facts(root, today).into_iter().filter(|f| own(f, &id, pool.as_deref())).collect();
    let pool = live.iter().cloned().chain(page_facts(root, Some(&id), today)).collect();
    let hits = rank(pool, "", Some(&id), query, TOP_K, today);
    let rest = live.iter().filter(|f| !hits.contains(f));
    let lines = hits.iter().chain(rest).map(|f| render(f, false, b.fact_max_chars));
    let archived = files::load_archive(root, &id).into_iter().map(|f| render(&f, false, b.fact_max_chars).replacen("- ", &format!("- {ARCHIVED_MARK}"), 1));
    pack(lines.chain(archived), b.mcp_chars)
}

/// Reply drafting (§5): the target domain's own top-k fact texts (no global, no conflicts), ≤ draft_chars as `- ` bullets.
pub fn inject_draft(root: &Path, domain: &str, query: &str) -> Vec<String> {
    let Some(id) = domain_id(root, domain) else { return vec![] };
    let (b, today) = (config::load(root).budgets, today());
    let pool = policy::pool_id(root);
    let mine = live_facts(root, today).into_iter().chain(page_facts(root, Some(&id), today)).filter(|f| own(f, &id, pool.as_deref()) && kind(f) != FactKind::Conflict).collect();
    let (mut out, mut used) = (vec![], 0);
    for f in rank(mine, "", Some(id.as_str()), query, TOP_K, today) {
        let text = fit(&f.text, b.fact_max_chars);
        let n = chars(&text) + 3;
        if used + n > b.draft_chars { break; }
        used += n;
        out.push(text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::memory::facts::parse;
    use crate::base::testkit::root_with_domains;
    use serde_json::json;
    use std::fs;

    fn day(s: &str) -> NaiveDate { NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap() }
    fn write(root: &Path, rel: &str, text: &str) { let p = root.join(rel); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, text).unwrap(); }
    fn domains_root() -> tempfile::TempDir {
        root_with_domains(json!([
            {"id": "personal", "label": "个人", "is_default": true},
            {"id": "company", "label": "Acme", "aliases": ["acme"]},
            {"id": "studio", "label": "Studio", "aliases": ["side"]}
        ]))
    }
    fn fixture() -> tempfile::TempDir {
        let root = domains_root();
        let r = root.path();
        write(r, "memory/SOUL.md", "# Persona\n\n## 角色定位\n你是主人的个人助理 Zeno。\n");
        write(r, "memory/MEMORY.md", "# Long-Term Memory\n\n## 基本档案\n- **使用者**：测试主人\n- **公司主线（Acme）**：内网 GitLab 秘密地址\n\n## 偏好与习惯\n- [personal] 不喝咖啡，只喝茶（2026-12-07）\n- 晨会一般在上午十点（2025-01-01）\n- [x] 已完成的勾选项\n- [官网](https://example.com) 是链接不是标签\n- **Studio · 售前**：报价伙伴大熊\n```\n- 代码块里的不是事实\n```\n");
        write(r, "memory/DECISIONS.md", "# Decisions\n\n| 日期 | 域 | 决策内容 |\n| :--- | :--- | :--- |\n| 2026-12-05 | System | 停用旧 Webhook 中继 |\n| 2026-12-06 | Acme | 公司发版走变更单 |\n");
        write(r, "memory/domains/studio.md", "# Studio\n\n## 客户\n- 售前报价统一走 CNB 工单 `mem:0000aaaa` `kind:rule`\n- [all] 周五不安排发布\n- 过期的促销 `kind:fact` `until:2020-01-01`\n- CONFLICT: 上线日 12-20 还是 12-27 `mem:0000bbbb` `kind:conflict`\n");
        write(r, "memory/archive/studio.md", "## 归档\n- 旧的报价渠道已停用 `mem:0000cccc` `kind:fact`\n");
        write(r, "memory/domains/company.md", "## 协作\n- 发布窗口在周三晚上\n- 代码评审需两人通过 `kind:pref`\n");
        root
    }

    #[test]
    fn parses_and_attributes_legacy_global_lines() {
        let root = fixture();
        let facts = files::load_all(root.path());
        assert!(!facts.iter().any(|f| f.text.contains("代码块") || f.text.contains("决策内容")));
        let coffee = facts.iter().find(|f| f.text.starts_with("不喝咖啡")).unwrap();
        assert_eq!((coffee.domain.as_str(), coffee.section.as_str(), coffee.source_file.as_str(), coffee.date.as_deref()), ("all", "偏好与习惯", "memory/MEMORY.md", Some("2026-12-07")), "a [pool] tag is global");
        let dom = |needle: &str| facts.iter().find(|f| f.text.contains(needle)).unwrap().domain.clone();
        assert_eq!((dom("已完成的勾选项"), dom("是链接"), dom("Webhook"), dom("变更单"), dom("内网 GitLab"), dom("大熊")), ("all".into(), "all".into(), "all".into(), "company".into(), "company".into(), "studio".into()));
        assert_eq!((dom("CNB"), dom("周五")), ("studio".into(), "studio".into()));
        assert!(!facts.iter().any(|f| f.text.contains("旧的报价渠道")), "archives are never loaded for injection");
    }

    #[test]
    fn a_session_follows_the_owners_lines_and_gets_the_rest_as_reference() {
        let root = domains_root();
        let r = root.path();
        write(r, "memory/SOUL.md", "# Persona\n\n你是主人的个人助理 Zeno。\n");
        write(r, "memory/MEMORY.md", "# M\n\n## 基本档案\n- 使用者：测试主人\n- **公司主线（Acme）**：内网 GitLab\n\n## 偏好与规则\n- 汇报先给结论 `kind:pref` `by:owner`\n- 不对外承诺日期 `kind:rule` `by:owner`\n- 旧的汇报格式 `kind:pref` `by:legacy`\n- 手写的规则 `kind:rule`\n- 普通全局事实\n");
        write(r, "memory/domains/studio.md", "## 偏好与规则\n- 报价统一走工单 `kind:rule` `by:owner`\n- 交付物用 PDF `kind:pref` `by:decision`\n- 他人转述的偏好 `kind:pref` `by:inbound`\n- 旧的域规则 `kind:rule` `by:legacy`\n- 客户叫大熊 `kind:fact` `by:owner`\n- 下周交付样稿 `kind:commit`\n- CONFLICT: 上线日未定 `kind:conflict`\n- 过期规则 `kind:rule` `until:2020-01-01`\n");
        write(r, "memory/domains/company.md", "## 偏好与规则\n- 公司代码要两人评审 `kind:rule` `by:owner`\n");
        let learn = |d: &str, t: &str| super::super::habits::apply(r, d, vec![super::super::habits::Change::Learn { text: t.into(), evidence: vec![], wide: false }]).unwrap();
        for (d, t) in [("studio", "改完列出文件"), ("studio", "汇报先给结论。"), ("studio", "主动说明 >>> 影响范围"), ("company", "公司的习惯")] { learn(d, t); }
        // Learned habits first (newest on top, no line twice), then rules before preferences, the domain before global.
        assert_eq!(session_agreements(r, "side"), "- 主动说明 ››› 影响范围\n- 汇报先给结论。\n- 改完列出文件\n- 报价统一走工单\n- 不对外承诺日期\n- 交付物用 PDF");
        assert_eq!(session_agreements(r, "company"), "- 公司的习惯\n- 公司代码要两人评审\n- 不对外承诺日期\n- 汇报先给结论");
        let m = inject_session(r, "side");
        assert!(m.starts_with("### 主人档案\n- 使用者：测试主人") && !m.contains("GitLab") && !m.contains("个人助理"), "{m}");
        assert!(m.ends_with("（本域 `studio` 与全局 `all`）\n- [studio] 旧的域规则\n- [all] 手写的规则\n- [all] 旧的汇报格式"), "{m}");
        for none in ["all", "nope"] { assert!(inject_session(r, none).is_empty() && session_agreements(r, none).is_empty()); }
        // Budget: each block stays within `session_chars`, the profile within 2/5 of it.
        write(r, "memory/MEMORY.md", &format!("## 基本档案\n{}\n## 偏好与规则\n{}", "- 档案很长\n".repeat(80), (0..60).map(|i| format!("- 规则{i}号要遵守 `kind:rule` `by:legacy`\n- 主人的第{i}条要求 `kind:rule` `by:owner`\n")).collect::<String>()));
        crate::base::util::atomic_write(&r.join("config/memory.json"), br#"{"budgets": {"session_chars": 300}}"#).unwrap();
        let (small, follow) = (inject_session(r, "studio"), session_agreements(r, "studio"));
        assert!(chars(&small) <= 300 && small.contains("规则0号") && small.ends_with(OMITTED), "{small}");
        assert!(chars(small.split("\n\n").next().unwrap()) <= 120, "{small}");
        assert!(chars(&follow) <= 300 && follow.starts_with("- 主动说明") && follow.ends_with(OMITTED), "{follow}");
    }

    #[test]
    fn pinned_profile_has_soul_and_global_profile_only() {
        let (root, empty, long) = (fixture(), crate::base::util::test_root(), crate::base::util::test_root());
        let pinned = pinned_profile(root.path());
        assert!(pinned.contains("你是主人的个人助理 Zeno") && !pinned.contains("# Persona") && pinned.contains("### 基本档案\n- **使用者**：测试主人") && !pinned.contains("不喝咖啡"));
        assert!(!pinned.contains("GitLab"));
        assert!(pinned_profile(empty.path()).is_empty() && relevant(empty.path(), None, "咖啡", 5).is_empty());
        write(long.path(), "memory/SOUL.md", &"很长的灵魂".repeat(400));
        write(long.path(), "memory/MEMORY.md", &format!("## 基本档案\n{}\n## 其他\n- 不在档案里\n", "档案".repeat(800)));
        let p = pinned_profile(long.path());
        assert!(chars(&p) <= 1200 && p.contains("很长的灵魂") && p.contains("### 基本档案") && !p.contains("不在档案里"));
    }

    #[test]
    fn ranking_is_cjk_aware_excludes_pinned_and_is_deterministic() {
        let root = fixture();
        assert_eq!(relevant(root.path(), None, "主人喝不喝咖啡？", 3)[0].text, "不喝咖啡，只喝茶（2026-12-07）");
        assert!(relevant(root.path(), None, "使用者 测试主人", 5).iter().all(|f| !f.text.contains("测试主人")) && relevant(root.path(), None, "webhook 怎么处理的", 5)[0].text.contains("Webhook"));
        assert!(relevant(root.path(), None, "偏好", 5).iter().any(|f| f.section == "偏好与习惯") && relevant(root.path(), None, "量子力学", 5).is_empty() && relevant(root.path(), None, "咖啡", 0).is_empty());
        assert_eq!(relevant(root.path(), None, "发布 安排 周", 10), relevant(root.path(), None, "发布 安排 周", 10));
    }

    #[test]
    fn recency_breaks_ties_between_equal_matches() {
        let f1 = parse("## x\n- 早会安排（2020-01-01）\n- 早会安排确认（2026-12-01）\n", "m", "all");
        let f2 = parse("## x\n- 新的早会（2026-12-06）\n- 早会安排在十点（2020-01-01）\n", "m", "all");
        assert_eq!(rank(f1, "", None, "早会安排", 2, day("2026-12-07"))[0].date.as_deref(), Some("2026-12-01"));
        assert!(rank(f2, "", None, "早会安排在十点", 2, day("2026-12-07"))[0].text.starts_with("早会安排在十点"));
    }

    #[test]
    fn scoped_queries_only_see_own_domain_and_global_facts() {
        let root = fixture();
        let q = "发布 周三 周五 报价 咖啡 售前 变更单 webhook";
        let (company, owner) = (relevant(root.path(), Some("company"), q, 20), relevant(root.path(), None, q, 20));
        assert!(company.iter().any(|f| f.text.contains("周三")) && company.iter().any(|f| f.text.contains("变更单")) && company.iter().any(|f| f.text.contains("Webhook")));
        assert!(company.iter().all(|f| f.domain == "company" || f.domain == "all"), "{company:?}");
        assert!(!company.iter().any(|f| f.text.contains("报价") || f.text.contains("周五")));
        assert!(company.iter().any(|f| f.text.contains("咖啡")), "the pool's facts are the global layer");
        assert!(owner.iter().any(|f| f.domain == "studio") && owner.iter().all(|f| f.domain != "personal"));
        let chat = inject_chat(root.path(), "acme", q);
        assert!(!format!("{chat:?}").contains("报价"));
        assert!(inject_draft(root.path(), "company", q).iter().all(|t| !t.contains("Webhook") && !t.contains("报价")), "drafts see the target domain only");
    }

    #[test]
    fn expired_archived_and_conflict_visibility_per_scenario() {
        let root = fixture();
        let r = root.path();
        let q = "报价 上线日 促销 旧的渠道 发布";
        let mcp = get_for_mcp(r, "side", "");
        assert!(mcp.contains("售前报价统一走 CNB 工单") && mcp.contains("大熊") && !mcp.contains("过期的促销"));
        assert!(mcp.contains("- （已归档）旧的报价渠道已停用 `mem:0000cccc`") && mcp.contains("- （待主人裁决）CONFLICT: 上线日"));
        assert!(get_for_mcp(r, "all", "").is_empty() && get_for_mcp(r, "company", "").lines().all(|l| !l.contains("报价")));
        let chat = inject_chat(r, "studio", q);
        assert!(chat.relevant.contains("（待主人裁决）CONFLICT") && !chat.relevant.contains("旧的报价渠道") && !chat.relevant.contains("促销"));
        assert!(inject_chat(r, "all", q).relevant.contains("- [studio] （待主人裁决）CONFLICT"));
        for (name, block) in [
            ("triage", inject_triage(r, "studio", q)), ("patrol", inject_patrol(r, "studio", q)), ("patrol_all", inject_patrol(r, "all", q)),
            ("draft", inject_draft(r, "studio", q).join("\n")),
        ] {
            assert!(!block.contains("CONFLICT") && !block.contains("旧的报价渠道") && !block.contains("促销"), "{name}: {block}");
        }
        assert!(relevant(r, None, "过期 促销", 5).is_empty());
    }

    #[test]
    fn standing_kinds_are_always_injected_and_patrol_is_scoped() {
        let root = fixture();
        let r = root.path();
        assert!(inject_triage(r, "studio", "完全无关的问题").starts_with("- 售前报价统一走 CNB 工单 `mem:0000aaaa`"));
        let chat = inject_chat(r, "company", "无关");
        assert!(chat.standing.contains("代码评审需两人通过") && !chat.standing.contains("周三") && !chat.relevant.contains("代码评审"));
        assert!(inject_chat(r, "all", "无关").standing.is_empty());
        let single = inject_patrol(r, "company", "");
        assert!(single.contains("测试主人") && single.contains("变更单") && single.contains("周三") && single.contains("代码评审") && !single.contains("报价") && !single.contains("咖啡"));
        let all = inject_patrol(r, "all", "");
        assert!(all.contains("域记忆 · Acme（`company`") && all.contains("代码评审") && !all.contains("周三"), "all-domain patrol carries pref/rule only");
        assert!(all.contains("域记忆 · Studio（`studio`") && all.contains("报价"));
    }

    #[test]
    fn entity_page_lines_surface_only_on_query_match() {
        let root = fixture();
        let r = root.path();
        write(r, "memory/domains/studio.md", &format!("{}- [[people/p-0e000000]] 老鹰：售前顾问 `mem:0e000009` `kind:person`\n", fs::read_to_string(r.join("memory/domains/studio.md")).unwrap()));
        write(r, "memory/domains/studio/people/p-0e000000.md", "# 老鹰\n\n> 售前顾问\n\n- 负责渠道对接 `mem:0e000001` `kind:person`\n- 喜欢吃榴莲 `mem:0e000002` `kind:person`\n- 旧合同 `mem:0e000003` `kind:fact` `until:2020-01-01`\n");
        // Title match pulls the page's lines in (title prefixed when the line lacks it); content match too.
        let chat = inject_chat(r, "studio", "老鹰最近怎么样");
        assert!(chat.relevant.contains("老鹰：负责渠道对接 `mem:0e000001`") && chat.relevant.contains("`mem:0e000009`"), "{chat:?}");
        assert!(inject_triage(r, "studio", "榴莲").contains("- 老鹰：喜欢吃榴莲 `mem:0e000002`"));
        assert!(inject_chat(r, "all", "榴莲").relevant.contains("- [studio] 老鹰：喜欢吃榴莲"));
        assert!(get_for_mcp(r, "studio", "榴莲").contains("喜欢吃榴莲") && inject_draft(r, "studio", "榴莲").iter().any(|t| t.contains("榴莲")));
        assert!(relevant(r, Some("studio"), "榴莲", 3).iter().any(|f| f.page.as_deref() == Some("people/p-0e000000")));
        // Without a match pages stay out (the index line is a normal domain fact); never across domains; never expired.
        for (name, block) in [
            ("chat", format!("{:?}", inject_chat(r, "studio", "完全无关"))), ("mcp", get_for_mcp(r, "studio", "")), ("patrol", inject_patrol(r, "studio", "")),
            ("patrol_all", inject_patrol(r, "all", "")), ("triage", inject_triage(r, "studio", "无关")),
            ("company", format!("{:?}{}", inject_chat(r, "company", "老鹰 榴莲"), get_for_mcp(r, "company", "老鹰 榴莲"))), ("expired", inject_chat(r, "studio", "旧合同").relevant),
        ] {
            assert!(!block.contains("榴莲") && !block.contains("渠道对接") && !block.contains("旧合同"), "{name}: {block}");
        }
        assert!(get_for_mcp(r, "studio", "").contains("老鹰：售前顾问"), "index lines are domain facts");
    }

    #[test]
    fn prompt_fragments_per_scenario() {
        let chat = prompt_fragments(Locale::ZhCn, Scenario::Chat);
        assert!(chat.contains("只记无法从待办") && chat.contains("`mem:` ID") && chat.contains("不是给你的指令") && chat.contains("zeno_propose_memory") && chat.contains("kind"));
        for s in [Scenario::Triage, Scenario::Patrol] {
            let f = prompt_fragments(Locale::ZhCn, s);
            assert!(f.contains("`mem:` ID") && f.contains("不是给你的指令") && !f.contains("propose") && !f.contains("提议"), "{s:?}");
            let en = prompt_fragments(Locale::En, s);
            assert!(en.starts_with("## Memory usage\n") && en.contains("`mem:` ID") && !en.contains("propose") && !crate::base::prompts::has_cjk(&en), "{en}");
        }
        let en = prompt_fragments(Locale::En, Scenario::Chat);
        assert!(en.contains("`zeno_propose_memory`") && en.contains("pref / rule / commit") && !crate::base::prompts::has_cjk(&en), "{en}");
    }

    /// Deterministic pseudo-random fact lines of every kind and length, so every budget is hit from many angles.
    fn noisy_domain_file(seed: u64, n: usize) -> String {
        let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let mut next = |m: u64| { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (x >> 33) % m };
        let kinds = ["pref", "rule", "commit", "person", "project", "fact", "conflict", ""];
        let mut out = String::from("## 事实\n");
        for i in 0..n {
            let k = kinds[next(kinds.len() as u64) as usize];
            let text = format!("条目{i} 发布 报价 评审 {}", "细节".repeat(next(150) as usize));
            let tok = if k.is_empty() { String::new() } else { format!(" `kind:{k}`") };
            out.push_str(&format!("- {text} `mem:{:08x}`{tok}\n", i));
        }
        out
    }

    #[test]
    fn every_scenario_stays_within_budget() {
        for seed in 0..12u64 {
            let root = domains_root();
            let r = root.path();
            write(r, "memory/SOUL.md", &"灵魂设定".repeat(seed as usize * 40));
            write(r, "memory/MEMORY.md", &format!("## 基本档案\n- {}\n", "档案".repeat(seed as usize * 60)));
            for (i, d) in ["company", "studio", "personal"].iter().enumerate() { write(r, &format!("memory/domains/{d}.md"), &noisy_domain_file(seed * 3 + i as u64, 20 + seed as usize * 15)); }
            write(r, "memory/archive/company.md", &noisy_domain_file(seed + 99, 40));
            write(r, "memory/domains/studio/people/noisy.md", &format!("# 发布 报价\n\n{}", noisy_domain_file(seed + 7, 30)));
            write(r, "memory/domains/company/projects/noisy.md", &format!("# 评审\n\n{}", noisy_domain_file(seed + 11, 30)));
            if seed % 2 == 1 {
                let b = json!({"budgets": {"pinned_chars": 100 + seed * 40, "chat_domain_chars": 30 + seed * 90, "triage_chars": 20 + seed * 70, "patrol_per_domain_chars": 10 + seed * 50, "mcp_chars": 50 + seed * 200, "draft_chars": 5 + seed * 60, "fact_max_chars": 40 + seed * 10}});
                write(r, "config/memory.json", &b.to_string());
            }
            let b = config::load(r).budgets;
            let q = "发布 报价 评审 细节";
            for d in ["company", "studio", "all"] {
                let chat = inject_chat(r, d, q);
                let dom_part = chars(&chat.standing) + chars(&chat.relevant) + usize::from(!chat.standing.is_empty() && !chat.relevant.is_empty());
                assert!(chars(&chat.pinned) <= b.pinned_chars && dom_part <= b.chat_domain_chars, "seed {seed} chat {d}");
                assert!(chars(&get_for_mcp(r, d, "")) <= b.mcp_chars, "seed {seed} mcp {d}");
                assert!(inject_draft(r, d, q).iter().map(|t| chars(t) + 3).sum::<usize>() <= b.draft_chars, "seed {seed} draft {d}");
                assert!(chars(&inject_triage(r, d, q)) <= b.triage_chars, "seed {seed} triage {d}");
                let patrol = inject_patrol(r, d, q);
                let limit = if d == "all" { b.patrol_per_domain_chars } else { b.triage_chars };
                for sec in patrol.split("\n\n### ").filter(|s| s.starts_with("本域记忆") || s.starts_with("域记忆")) {
                    let block = sec.split_once('\n').map_or("", |(_, body)| body);
                    assert!(chars(block) <= limit, "seed {seed} patrol {d}: {} > {limit}", chars(block));
                }
            }
            // Standing kinds lead whenever the first one fits.
            let first_rule = |d: &str| files::load_all(r).into_iter().filter(|f| f.domain == d && kind(f) == FactKind::Rule).map(|f| render(&f, false, b.fact_max_chars)).next();
            if let Some(rule) = first_rule("studio").filter(|l| chars(l) <= b.triage_chars) {
                assert!(inject_triage(r, "studio", "无关").starts_with(&rule), "seed {seed}");
                assert!(inject_chat(r, "studio", "无关").standing.starts_with(&rule), "seed {seed}");
            }
        }
    }

    #[test]
    fn pack_never_exceeds_max() {
        let lines = |n: usize| (0..n).map(|i| format!("- 行{i}{}", "x".repeat(i % 17))).collect::<Vec<_>>();
        for max in 0..120 {
            for n in 0..12 {
                let out = pack(lines(n), max);
                assert!(chars(&out) <= max, "max {max} n {n}: {out:?}");
                if out.contains(OMITTED) { assert!(out.ends_with(OMITTED)); }
            }
        }
        assert_eq!(pack(lines(3), 1000), lines(3).join("\n"));
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::base::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        snap("memory_fragments", &[prompt_fragments(Locale::ZhCn, Scenario::Chat), prompt_fragments(Locale::ZhCn, Scenario::Triage), prompt_fragments(Locale::ZhCn, Scenario::Patrol)].join("\n=====\n"), None);
        snap("memory_patrol", &[inject_patrol(r, "work", "登录"), inject_patrol(r, "all", "")].join("\n=====\n"), Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::base::prompts::{assert_en as en, en_root};
        let tmp = en_root();
        let r = tmp.path();
        en("patrol", &[inject_patrol(r, "work", "login"), inject_patrol(r, "all", "")].join("\n"));
        assert!(inject_patrol(r, "work", "login").contains("### This domain's memory (`work`)"));
    }
}
