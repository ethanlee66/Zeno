//! Structured brief schema, domain-isolated merging, canonical Markdown rendering,
//! and backward-compatible parsing of legacy Markdown briefs.
use crate::{
    config::{Domain, Domains},
    i18n::{self, Locale, tr},
    sources, todos,
    util::{self, Result, first, replace, s},
};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// v3 adds `lang` (the locale the Markdown twin was rendered in) and makes the JSON the source of the
/// approve / reject queue (`briefs::triage_items`). v2 sidecars are still read (as zh-CN).
pub const SCHEMA_VERSION: u32 = 3;
/// Oldest sidecar version `briefs::load_structured` still trusts.
pub const MIN_SIDECAR_VERSION: u32 = 2;

fn default_version() -> u32 { SCHEMA_VERSION }
fn default_daily() -> String { "daily".into() }
fn default_ok() -> String { "ok".into() }
fn default_neutral() -> String { "neutral".into() }
fn default_info() -> String { "info".into() }
fn default_quiet() -> String { "quiet".into() }
fn default_stalled() -> String { "stalled".into() }

macro_rules! brief_structs {
    ($(pub struct $name:ident { $($body:tt)* })+) => {$(
        #[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
        #[serde(default)]
        pub struct $name { $($body)* }
    )+};
}

brief_structs! {
    pub struct BriefStats {
        pub pending_triage: Option<u32>,
        pub new_todos: Option<u32>,
        pub closed_todos: Option<u32>,
        pub filtered_noise: Option<u32>,
        pub noise_ratio: String,
    }
    pub struct BriefFocusItem {
        pub domain: Option<String>,
        pub priority: String,
        pub title: String,
        pub reason: String,
        pub source_ids: Vec<String>,
    }
    pub struct BriefSourceStatus {
        pub domain: Option<String>,
        pub label: String,
        #[serde(default = "default_ok")] pub status: String,
        pub delta: String,
        pub detail: String,
    }
    pub struct BriefTriageEntry {
        pub domain: Option<String>,
        pub priority: String,
        pub title: String,
        pub status_tag: String,
        pub due: String,
        pub background: String,
        pub suggestion: String,
        pub ai_preexec: String,
        pub source_label: String,
        pub source_ids: Vec<String>,
    }
    pub struct BriefMetric {
        pub label: String,
        pub value: String,
        #[serde(default = "default_neutral")] pub tone: String,
    }
    pub struct BriefHighlight {
        #[serde(default = "default_info")] pub kind: String,
        pub title: String,
        pub detail: String,
        pub chat: String,
        pub time: String,
        pub due: String,
        pub source_ids: Vec<String>,
    }
    pub struct BriefFilteredGroup {
        pub chat: String,
        pub count: u32,
        pub reason: String,
        pub time_range: String,
        pub source_ids: Vec<String>,
    }
    pub struct BriefFilteredNoise {
        pub count: u32,
        pub summary: String,
        pub groups: Vec<BriefFilteredGroup>,
    }
    pub struct BriefDomainSection {
        pub domain: Option<String>,
        pub label: String,
        #[serde(default = "default_quiet")] pub status: String,
        pub summary: String,
        pub metrics: Vec<BriefMetric>,
        pub highlights: Vec<BriefHighlight>,
        pub filtered: Option<BriefFilteredNoise>,
    }
    pub struct BriefAiAction {
        pub domain: Option<String>,
        pub title: String,
        pub detail: String,
    }
    pub struct BriefFyiItem {
        pub domain: Option<String>,
        pub topic: String,
        pub summary: String,
        pub owner: String,
        pub chat: String,
        pub time: String,
        pub outcome: String,
        pub source_ids: Vec<String>,
    }
    pub struct BriefRadarItem {
        pub domain: Option<String>,
        #[serde(default = "default_stalled")] pub kind: String,
        pub title: String,
        pub detail: String,
        pub counterpart: String,
        pub badge: String,
        pub source_ids: Vec<String>,
    }
    pub struct BriefHorizonItem {
        pub date: String,
        pub time: String,
        pub domain: Option<String>,
        pub title: String,
        pub note: String,
        pub source_ids: Vec<String>,
    }
    pub struct BriefEngineeringItem {
        pub domain: Option<String>,
        pub label: String,
        #[serde(default = "default_ok")] pub status: String,
        pub summary: String,
        pub metrics: Vec<BriefMetric>,
        pub notes: Vec<String>,
    }
    pub struct BriefStructured {
        #[serde(default = "default_version")] pub version: u32,
        #[serde(default = "default_daily")] pub kind: String,
        /// `zh-CN` / `en`: language of the rendered Markdown; empty (≤ v2 / inferred) means zh-CN.
        pub lang: String,
        pub title: String,
        pub generated_at: String,
        pub headline: String,
        pub takeaways: Vec<String>,
        pub stats: BriefStats,
        pub focus: Vec<BriefFocusItem>,
        pub sources: Vec<BriefSourceStatus>,
        pub fyi: Vec<BriefFyiItem>,
        pub radar: Vec<BriefRadarItem>,
        pub horizon: Vec<BriefHorizonItem>,
        pub engineering: Vec<BriefEngineeringItem>,
        pub triage: Vec<BriefTriageEntry>,
        pub domains: Vec<BriefDomainSection>,
        pub ai_ready: Vec<BriefAiAction>,
        pub inferred: bool,
        #[serde(skip_serializing_if = "Option::is_none")] pub md_sha256: Option<String>,
    }
}

trait HasDomain {
    fn domain(&self) -> Option<&str>;
    fn set_domain(&mut self, id: String);
}
macro_rules! impl_has_domain {
    ($($ty:ty),+) => {$(impl HasDomain for $ty {
        fn domain(&self) -> Option<&str> { self.domain.as_deref() }
        fn set_domain(&mut self, id: String) { self.domain = Some(id); }
    })+};
}
impl_has_domain!(
    BriefDomainSection, BriefTriageEntry, BriefFocusItem, BriefAiAction, BriefSourceStatus,
    BriefFyiItem, BriefRadarItem, BriefHorizonItem, BriefEngineeringItem
);

/// Locale a brief is rendered in (`lang`; empty or unknown → zh-CN, the pre-v3 language).
pub fn doc_locale(doc: &BriefStructured) -> Locale { Locale::parse(&doc.lang).unwrap_or(Locale::ZhCn) }

fn trim(s: &mut String) { let t = s.trim(); if t.len() != s.len() { *s = t.into(); } }
fn trim_all(fields: &mut [&mut String]) { for f in fields { trim(f); } }
fn clean_vec(v: &mut Vec<String>) { v.iter_mut().for_each(trim); v.retain(|s| !s.is_empty()); }
fn dedup_ids(ids: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    ids.into_iter().map(|r| r.trim().trim_matches('`').to_string()).filter(|t| !t.is_empty() && seen.insert(t.clone())).collect()
}
fn clean_ids(ids: &mut Vec<String>) { *ids = dedup_ids(std::mem::take(ids)); }
fn has_overlap(a: &[String], b: &[String]) -> bool { !a.is_empty() && b.iter().any(|id| a.contains(id)) }
fn find_domain<'a>(reg: &'a Domains, id: &str) -> Option<&'a Domain> { reg.domains.iter().find(|d| d.id == id) }
fn domain_label<'a>(reg: &'a Domains, id: &'a str) -> &'a str { find_domain(reg, id).map_or(id, |d| d.label.as_str()) }
fn domain_brief_tag<'a>(reg: &'a Domains, id: &'a str) -> &'a str { find_domain(reg, id).map_or(id, |d| d.brief_tag.as_str()) }
fn is_work_domain(reg: &Domains, id: Option<&str>) -> bool { id.and_then(|id| find_domain(reg, id)).is_some_and(|d| d.work) }

fn map_ci<'a>(raw: &str, table: &[(&[&str], &'a str)], fallback: &'a str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    table.iter().find(|(keys, _)| keys.contains(&low.as_str())).map_or(fallback, |(_, v)| *v).into()
}
fn normalize_priority(raw: &str) -> String {
    let up = raw.trim().to_ascii_uppercase();
    if matches!(up.as_str(), "P0" | "P1" | "P2" | "P3") { up } else { String::new() }
}
fn prio_rank(p: &str) -> u8 { match p { "P0" => 0, "P1" => 1, "P2" => 2, "P3" => 3, _ => 4 } }
fn normalize_source_status(raw: &str) -> String {
    map_ci(raw, &[(&["warn", "warning", "degraded", "timeout"], "warn"), (&["error", "err", "fail", "failed", "offline"], "error")], "ok")
}
fn normalize_domain_status(raw: &str, highlights: &[BriefHighlight], has_triage: bool) -> String {
    let fb = if has_triage || highlights.iter().any(|h| matches!(h.kind.as_str(), "new" | "risk")) { "attention" } else if !highlights.is_empty() { "active" } else { "quiet" };
    map_ci(raw, &[(&["quiet", "idle", "clear"], "quiet"), (&["active", "normal"], "active"), (&["attention", "alert", "warn"], "attention")], fb)
}
fn normalize_metrics(metrics: &mut Vec<BriefMetric>) {
    for m in metrics.iter_mut() {
        trim_all(&mut [&mut m.label, &mut m.value]);
        m.tone = map_ci(&m.tone, &[(&["ok", "good", "success"], "ok"), (&["warn", "warning"], "warn"), (&["error", "danger"], "error")], "neutral");
    }
    metrics.retain(|m| !m.label.is_empty() || !m.value.is_empty());
}

fn match_domain_in_text(reg: &Domains, text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() { return None; }
    if let Some(exact) = reg.resolve(trimmed) { return Some(exact); }
    let lowered = trimmed.to_lowercase();
    let mut cands: Vec<_> = reg.domains.iter().flat_map(|dom| {
        sources::spellings(dom).into_iter().filter_map(|sp| {
            let c = sp.trim();
            (c.chars().count() >= 2).then(|| (c.len(), c.to_lowercase(), dom.id.clone()))
        })
    }).collect();
    cands.sort_by(|a, b| b.0.cmp(&a.0));
    cands.into_iter().find(|(_, sp, _)| lowered.contains(sp)).map(|(_, _, id)| id)
}

fn resolve_domain_field(reg: &Domains, domain: Option<&str>, label_hint: &str) -> Option<String> {
    if let Some(t) = domain.map(str::trim).filter(|s| !s.is_empty())
        && let Some(id) = reg.resolve(t).or_else(|| match_domain_in_text(reg, t))
    { return Some(id); }
    (!label_hint.trim().is_empty()).then(|| match_domain_in_text(reg, label_hint)).flatten()
}

fn recompute_stats(doc: &mut BriefStructured) {
    let count_kind = |k: &str| doc.domains.iter().flat_map(|d| &d.highlights).filter(|h| h.kind == k).count() as u32;
    doc.stats.pending_triage.get_or_insert(doc.triage.len() as u32);
    doc.stats.new_todos.get_or_insert_with(|| count_kind("new"));
    doc.stats.closed_todos.get_or_insert_with(|| count_kind("closed"));
    doc.stats.filtered_noise.get_or_insert_with(|| doc.domains.iter().filter_map(|d| d.filtered.as_ref()).map(|f| f.count).sum());
    trim(&mut doc.stats.noise_ratio);
    if doc.stats.noise_ratio.is_empty() {
        let filtered = doc.stats.filtered_noise.unwrap_or(0);
        let total = doc.stats.new_todos.unwrap_or(0) + doc.stats.pending_triage.unwrap_or(0) + filtered;
        if total > 0 && filtered > 0 { doc.stats.noise_ratio = format!("{}%", ((filtered as f64 / total as f64) * 100.0).round() as u32); }
    }
}

fn normalize_doc(reg: &Domains, mut doc: BriefStructured, date: &str) -> BriefStructured {
    let res = |d: &mut Option<String>, hint: &str| *d = resolve_domain_field(reg, d.as_deref(), hint);
    doc.version = SCHEMA_VERSION;
    let l = Locale::parse(&doc.lang).unwrap_or(Locale::ZhCn);
    doc.lang = l.as_str().into();
    let kind_fb = if date.starts_with("weekly-") { "weekly" } else { "daily" };
    doc.kind = map_ci(&doc.kind, &[(&["morning", "morning_brief", "morning-brief"], "morning"), (&["evening", "evening_wrapup", "evening-wrapup"], "evening"), (&["weekly", "weekly_review", "weekly-review"], "weekly"), (&["daily"], "daily")], kind_fb);
    trim_all(&mut [&mut doc.title, &mut doc.generated_at, &mut doc.headline]);
    if doc.title.is_empty() { doc.title = default_title(l, &doc.kind, date); }
    if doc.generated_at.is_empty() { doc.generated_at = Local::now().format("%Y-%m-%d %H:%M (%:z)").to_string(); }
    clean_vec(&mut doc.takeaways);

    for f in &mut doc.focus {
        res(&mut f.domain, &f.title);
        f.priority = normalize_priority(&f.priority);
        trim_all(&mut [&mut f.title, &mut f.reason]);
        clean_ids(&mut f.source_ids);
    }
    doc.focus.retain(|f| !f.title.is_empty());
    for src in &mut doc.sources {
        trim_all(&mut [&mut src.label, &mut src.delta, &mut src.detail]);
        res(&mut src.domain, &src.label);
        src.status = normalize_source_status(&src.status);
    }
    doc.sources.retain(|s| !s.label.is_empty());
    for t in &mut doc.triage {
        res(&mut t.domain, &t.title);
        t.priority = normalize_priority(&t.priority);
        trim_all(&mut [&mut t.title, &mut t.status_tag, &mut t.due, &mut t.background, &mut t.suggestion, &mut t.ai_preexec, &mut t.source_label]);
        if t.source_ids.is_empty() { t.source_ids = todos::source_ids(&format!("{}\n{}\n{}", t.title, t.background, t.source_label)); }
        clean_ids(&mut t.source_ids);
    }
    doc.triage.retain(|t| !t.title.is_empty());
    for d in &mut doc.domains {
        res(&mut d.domain, &d.label);
        trim_all(&mut [&mut d.label, &mut d.summary]);
        if d.label.is_empty() && let Some(id) = d.domain.as_deref() { d.label = domain_label(reg, id).into(); }
        normalize_metrics(&mut d.metrics);
        for h in &mut d.highlights {
            h.kind = map_ci(&h.kind, &[(&["new", "added"], "new"), (&["progress", "update"], "progress"), (&["closed", "done", "archived"], "closed"), (&["risk", "warn", "alert", "overdue"], "risk"), (&["open", "existing"], "open")], "info");
            trim_all(&mut [&mut h.title, &mut h.detail, &mut h.chat, &mut h.time, &mut h.due]);
            clean_ids(&mut h.source_ids);
        }
        d.highlights.retain(|h| !h.title.is_empty() || !h.detail.is_empty());
        if let Some(ref mut filt) = d.filtered {
            trim(&mut filt.summary);
            for g in &mut filt.groups { trim_all(&mut [&mut g.chat, &mut g.reason, &mut g.time_range]); clean_ids(&mut g.source_ids); }
            filt.groups.retain(|g| !g.chat.is_empty() || !g.reason.is_empty() || g.count > 0);
            if filt.count == 0 && !filt.groups.is_empty() { filt.count = filt.groups.iter().map(|g| g.count).sum(); }
            if filt.count == 0 && filt.groups.is_empty() && filt.summary.is_empty() { d.filtered = None; }
        }
        let has_triage = d.domain.as_deref().is_some_and(|did| doc.triage.iter().any(|t| t.domain.as_deref() == Some(did)));
        d.status = normalize_domain_status(&d.status, &d.highlights, has_triage);
        if d.summary.is_empty() && d.highlights.is_empty() {
            d.summary = match d.filtered.as_ref().map_or(0, |f| f.count) { 0 => tr(l, "brief.domain_clear", &[]), n => tr(l, "brief.domain_filtered", &[("n", &n.to_string())]) };
        }
    }
    doc.domains.retain(|d| !d.label.is_empty());
    for a in &mut doc.ai_ready { res(&mut a.domain, &format!("{} {}", a.title, a.detail)); trim_all(&mut [&mut a.title, &mut a.detail]); }
    doc.ai_ready.retain(|a| !a.title.is_empty() || !a.detail.is_empty());
    for fyi in &mut doc.fyi {
        res(&mut fyi.domain, &format!("{} {}", fyi.topic, fyi.summary));
        trim_all(&mut [&mut fyi.topic, &mut fyi.summary, &mut fyi.owner, &mut fyi.chat, &mut fyi.time, &mut fyi.outcome]);
        if fyi.outcome.is_empty() { fyi.outcome = tr(l, "brief.fyi_outcome", &[]); }
        clean_ids(&mut fyi.source_ids);
    }
    doc.fyi.retain(|f| !f.topic.is_empty() || !f.summary.is_empty());
    for r in &mut doc.radar {
        res(&mut r.domain, &format!("{} {}", r.title, r.detail));
        r.kind = map_ci(&r.kind, &[(&["waiting", "waiting_other", "blocked"], "waiting_other"), (&["overdue", "expired"], "overdue"), (&["system", "source", "infra"], "system")], "stalled");
        trim_all(&mut [&mut r.title, &mut r.detail, &mut r.counterpart, &mut r.badge]);
        clean_ids(&mut r.source_ids);
    }
    doc.radar.retain(|r| !r.title.is_empty());
    for h in &mut doc.horizon {
        trim_all(&mut [&mut h.date, &mut h.time, &mut h.title, &mut h.note]);
        if let Some((d, t)) = h.date.split_once('T') {
            let tp: String = t.chars().take(5).collect();
            h.date = d.into();
            if h.time.is_empty() { h.time = tp; }
        }
        res(&mut h.domain, &h.title);
        clean_ids(&mut h.source_ids);
    }
    doc.horizon.retain(|h| !h.date.is_empty() && !h.title.is_empty());
    doc.horizon.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.time.cmp(&b.time)));
    for eng in &mut doc.engineering {
        trim_all(&mut [&mut eng.label, &mut eng.summary]);
        res(&mut eng.domain, &eng.label);
        eng.status = normalize_source_status(&eng.status);
        normalize_metrics(&mut eng.metrics);
        clean_vec(&mut eng.notes);
    }
    doc.engineering.retain(|e| !e.label.is_empty() || !e.summary.is_empty());
    recompute_stats(&mut doc);
    doc
}

/// Default brief title for `kind` (`weekly` or anything else = daily) in `locale`.
pub fn default_title(locale: Locale, kind: &str, date: &str) -> String {
    tr(locale, if kind == "weekly" { "brief.title.weekly" } else { "brief.title.daily" }, &[("date", date)])
}

/// Validate and normalize an incoming structured brief JSON object.
pub fn validate_and_normalize(reg: &Domains, raw: &Value, date: &str) -> Result<BriefStructured> {
    if !raw.is_object() { return Err("structured 必须为 JSON 对象".into()); }
    let mut doc: BriefStructured = serde_json::from_value(raw.clone()).map_err(|e| format!("structured 简报格式无效：{e}"))?;
    doc.inferred = false;
    Ok(normalize_doc(reg, doc, date))
}

fn check_domain_items<T: HasDomain>(items: &[T], reg: &Domains, target: &str, field: &str) -> Result<()> {
    for item in items {
        if let Some(t) = item.domain().map(str::trim).filter(|s| !s.is_empty())
            && reg.resolve(t).or_else(|| match_domain_in_text(reg, t)).as_deref() != Some(target)
        { return Err(format!("严禁串域：merge_domain=\"{target}\" 时，{field} 不能指向其它域（{t}）")); }
    }
    Ok(())
}

fn replace_domain_items<T: HasDomain>(existing: &mut Vec<T>, incoming: Vec<T>, domain_id: &str) {
    existing.retain(|x| x.domain() != Some(domain_id));
    existing.extend(incoming.into_iter().map(|mut x| { x.set_domain(domain_id.into()); x }));
}

/// Merge a single-domain structured update into an existing daily brief without touching other domains.
pub fn merge_domain(mut existing: BriefStructured, incoming: BriefStructured, domain_id: &str, reg: &Domains) -> Result<BriefStructured> {
    macro_rules! guard_dom { ($($f:ident),+) => { $(check_domain_items(&incoming.$f, reg, domain_id, concat!(stringify!($f), "[].domain"))?;)+ }; }
    macro_rules! replace_dom { ($($f:ident),+) => { $(replace_domain_items(&mut existing.$f, incoming.$f, domain_id);)+ }; }
    guard_dom!(domains, triage, focus, ai_ready, sources, fyi, radar, horizon, engineering);
    for d in incoming.domains.iter().filter(|d| d.domain.is_none()) {
        if match_domain_in_text(reg, &d.label).is_some_and(|inf| inf != domain_id) {
            return Err(format!("严禁串域：merge_domain=\"{domain_id}\" 时，domains[].label 不能属于其它域（{}）", d.label));
        }
    }
    let dom_rank = |d: Option<&str>| d.and_then(|id| reg.domains.iter().position(|x| x.id == id)).unwrap_or(usize::MAX);
    replace_dom!(domains, triage, focus, ai_ready, fyi, radar, horizon, engineering);
    for d in &mut existing.domains {
        if d.domain.as_deref() == Some(domain_id) && d.label.is_empty() { d.label = domain_label(reg, domain_id).into(); }
    }
    existing.domains.sort_by_key(|d| dom_rank(d.domain.as_deref()));
    existing.triage.sort_by_key(|t| prio_rank(&normalize_priority(&t.priority)));
    existing.horizon.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.time.cmp(&b.time)));
    existing.engineering.sort_by_key(|e| dom_rank(e.domain.as_deref()));
    if !incoming.sources.is_empty() {
        existing.sources.retain(|old| old.domain.as_deref() != Some(domain_id) || incoming.sources.iter().any(|inc| inc.label.eq_ignore_ascii_case(&old.label)));
    }
    for mut inc_src in incoming.sources {
        inc_src.domain = Some(domain_id.into());
        if let Some(pos) = existing.sources.iter().position(|old| old.label.eq_ignore_ascii_case(&inc_src.label) && old.domain.as_deref().is_none_or(|d| d == domain_id)) {
            existing.sources[pos] = inc_src;
        } else { existing.sources.push(inc_src); }
    }
    if existing.takeaways.is_empty() && !incoming.takeaways.is_empty() { existing.takeaways = incoming.takeaways; }
    if !incoming.generated_at.trim().is_empty() { existing.generated_at = incoming.generated_at; }
    if existing.title.trim().is_empty() && !incoming.title.trim().is_empty() { existing.title = incoming.title; }
    if existing.headline.trim().is_empty() && !incoming.headline.trim().is_empty() { existing.headline = incoming.headline; }
    existing.inferred = false;
    existing.stats = BriefStats::default();
    recompute_stats(&mut existing);
    Ok(existing)
}

fn kind_label(l: Locale, k: &str) -> String {
    let key = match k { "new" | "progress" | "closed" | "risk" | "open" => k, _ => "info" };
    tr(l, &format!("brief.kind.{key}"), &[])
}
fn domain_heading(l: Locale, label: &str) -> String {
    match l {
        Locale::ZhCn if label.ends_with("重点") || label.ends_with("汇总") => label.into(),
        Locale::En if label.to_lowercase().ends_with("highlights") => label.into(),
        _ => tr(l, if label.is_ascii() { "brief.h.domain_ascii" } else { "brief.h.domain" }, &[("label", label)]),
    }
}
fn fmt_tag(reg: &Domains, l: Locale, dom: Option<&str>) -> String { dom.map_or_else(|| tr(l, "brief.tag.general", &[]), |id| domain_brief_tag(reg, id).into()) }
fn fmt_sources(ids: &[String]) -> String { ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(" / ") }
fn fmt_dash(s: &str) -> String { if s.is_empty() { String::new() } else { format!(" — {s}") } }
fn fmt_paren(l: Locale, s: &str) -> String { if s.is_empty() { String::new() } else { tr(l, "brief.paren", &[("text", s)]) } }
fn fmt_meta(l: Locale, parts: &[String]) -> String { if parts.is_empty() { String::new() } else { fmt_paren(l, &parts.join(" · ")) } }
fn join_pair(a: &str, sep: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) { (true, _) => b.into(), (_, true) => a.into(), _ => format!("{a}{sep}{b}") }
}
fn fmt_metrics(l: Locale, metrics: &[BriefMetric]) -> String {
    let ms = metrics.iter().map(|m| join_pair(&m.label, " ", &if m.value.is_empty() { String::new() } else { format!("`{}`", m.value) })).collect::<Vec<_>>().join(" · ");
    fmt_paren(l, &ms)
}

/// Numbered lines (plus `   - **field**：…` bullets) of the needs-decision section, exactly as `render_markdown`
/// writes them. `briefs::triage_items` re-parses these for v3 sidecars, so queue keys never depend on headings.
pub fn render_triage_lines(doc: &BriefStructured, reg: &Domains, l: Locale) -> Vec<String> {
    let mut lines = Vec::new();
    for (idx, it) in doc.triage.iter().enumerate() {
        let prio = if it.priority.is_empty() { "P1" } else { &it.priority };
        lines.push(format!("{}. **`[{} · {prio}]` {}{}**", idx + 1, fmt_tag(reg, l, it.domain.as_deref()), it.title, fmt_paren(l, &it.status_tag)));
        let mut bg = it.background.clone();
        if !it.due.is_empty() && !bg.contains(&format!("due:{}", it.due)) {
            bg = if bg.is_empty() { format!("`due:{}`", it.due) } else { format!("{bg}{}", fmt_paren(l, &format!("`due:{}`", it.due))) };
        }
        let ids = fmt_sources(&it.source_ids);
        let src_line = if it.source_label.is_empty() { ids } else { format!("{}{}", it.source_label, fmt_paren(l, &ids)) };
        for (k, v) in [("brief.f.background", bg), ("brief.f.source", src_line), ("brief.f.suggestion", it.suggestion.clone()), ("brief.f.ai_preexec", it.ai_preexec.clone())] {
            if !v.is_empty() { lines.push(tr(l, "brief.field", &[("label", &tr(l, k, &[])), ("text", &v)])); }
        }
    }
    lines
}

/// Render a structured brief into clean canonical Markdown compatible with `briefs::parse()` and `chat::filter_brief_for_domain()`.
/// zh-CN output is byte-identical to the pre-i18n renderer.
pub fn render_markdown(doc: &BriefStructured, reg: &Domains, l: Locale) -> String {
    let t = |key: &str| tr(l, key, &[]);
    let tt = |key: &str, text: &str| tr(l, key, &[("text", text)]);
    let mut lines: Vec<String> = vec![format!("# {}", doc.title), String::new(), tt("brief.meta.generated", &doc.generated_at)];
    let sec = |lines: &mut Vec<String>, h: &str| { lines.push(String::new()); lines.push(format!("## {h}")); };
    if !doc.headline.trim().is_empty() { lines.push(tt("brief.meta.headline", doc.headline.trim())); }
    if !doc.sources.is_empty() {
        let items: Vec<_> = doc.sources.iter().map(|src| {
            let icon = t(match src.status.as_str() { "error" => "brief.src.error", "warn" => "brief.src.warn", _ => "brief.src.ok" });
            let note = if !src.delta.is_empty() { &src.delta } else { &src.detail };
            format!("{} `{icon}{}`", src.label, if note.is_empty() { String::new() } else { format!(" ({note})") })
        }).collect();
        lines.push(tt("brief.meta.sources", &items.join(" · ")));
    }
    lines.extend([String::new(), "---".into()]);
    if !doc.takeaways.is_empty() {
        sec(&mut lines, &t("brief.h.takeaways"));
        lines.extend(doc.takeaways.iter().map(|t| format!("- {t}")));
    }
    if !doc.focus.is_empty() {
        sec(&mut lines, &t("brief.h.focus"));
        lines.push(String::new());
        for (idx, it) in doc.focus.iter().enumerate() {
            let prio = if it.priority.is_empty() { "P1" } else { &it.priority };
            lines.push(format!("{}. **`[{} · {prio}]` {}**{}", idx + 1, fmt_tag(reg, l, it.domain.as_deref()), it.title, fmt_dash(&it.reason)));
        }
    }
    sec(&mut lines, &t("brief.h.triage"));
    lines.push(String::new());
    if doc.triage.is_empty() { lines.push(t("brief.triage_empty")); } else { lines.extend(render_triage_lines(doc, reg, l)); }
    lines.extend([String::new(), "---".into()]);
    if !doc.fyi.is_empty() {
        sec(&mut lines, &t("brief.h.fyi"));
        for it in &doc.fyi {
            let mut meta: Vec<String> = [&it.outcome, &it.owner].into_iter().filter(|s| !s.is_empty()).cloned().collect();
            if !it.chat.is_empty() { meta.push(format!("`{}`", it.chat)); }
            if !it.time.is_empty() { meta.push(it.time.clone()); }
            if !it.source_ids.is_empty() { meta.push(fmt_sources(&it.source_ids)); }
            lines.push(format!("- `[{}]` **{}**{}{}", fmt_tag(reg, l, it.domain.as_deref()), it.topic, fmt_dash(&it.summary), fmt_meta(l, &meta)));
        }
    }
    if !doc.radar.is_empty() {
        sec(&mut lines, &t("brief.h.radar"));
        for r in &doc.radar {
            let badge = if !r.badge.is_empty() { r.badge.clone() } else { t(match r.kind.as_str() { "waiting_other" => "brief.badge.waiting_other", "overdue" => "brief.badge.overdue", "system" => "brief.badge.system", _ => "brief.badge.stalled" }) };
            lines.push(format!("- `[{} · {badge}]` **{}**{}{}", fmt_tag(reg, l, r.domain.as_deref()), r.title, fmt_dash(&r.detail), fmt_paren(l, &fmt_sources(&r.source_ids))));
        }
    }
    if !doc.horizon.is_empty() {
        sec(&mut lines, &t("brief.h.horizon"));
        for h in &doc.horizon {
            lines.push(format!("- `{}` `[{}]` **{}**{}{}", join_pair(&h.date, " ", &h.time), fmt_tag(reg, l, h.domain.as_deref()), h.title, fmt_dash(&h.note), fmt_paren(l, &fmt_sources(&h.source_ids))));
        }
    }
    if !doc.engineering.is_empty() {
        sec(&mut lines, &t("brief.h.engineering"));
        for e in &doc.engineering { lines.push(format!("- **{}**{}{}", e.label, fmt_metrics(l, &e.metrics), fmt_dash(&e.summary))); }
    }
    for dom in &doc.domains {
        sec(&mut lines, &domain_heading(l, &dom.label));
        let metric_tail = fmt_metrics(l, &dom.metrics);
        if !dom.summary.is_empty() || !metric_tail.is_empty() { lines.push(tt("brief.situation", &format!("{}{metric_tail}", dom.summary))); }
        for h in &dom.highlights {
            let mut meta = Vec::new();
            if !h.chat.is_empty() { meta.push(format!("`{}`", h.chat)); }
            if !h.time.is_empty() { meta.push(h.time.clone()); }
            if !h.due.is_empty() { meta.push(format!("`due:{}`", h.due)); }
            if !h.source_ids.is_empty() { meta.push(fmt_sources(&h.source_ids)); }
            lines.push(tr(l, "brief.highlight", &[("kind", &kind_label(l, &h.kind)), ("text", &format!("{}{}", join_pair(&h.title, " — ", &h.detail), fmt_meta(l, &meta)))]));
        }
        if let Some(ref filt) = dom.filtered {
            let preview = if !filt.groups.is_empty() {
                filt.groups.iter().take(5).map(|g| format!("`{}`{}{}", g.chat, if g.count > 0 { tr(l, "brief.n_msgs", &[("n", &g.count.to_string())]) } else { String::new() }, fmt_paren(l, &g.reason))).collect::<Vec<_>>().join(&t("brief.list_sep"))
            } else { filt.summary.clone() };
            if filt.count > 0 || !preview.is_empty() { lines.push(tr(l, "brief.filtered", &[("n", &filt.count.to_string()), ("text", &preview)])); }
        }
    }
    if !doc.ai_ready.is_empty() {
        sec(&mut lines, &t("brief.h.ai_ready"));
        for a in &doc.ai_ready {
            let prefix = a.domain.as_deref().map(|id| format!("`[{}]` ", domain_brief_tag(reg, id))).unwrap_or_default();
            let colon = if l == Locale::En { ": " } else { "：" };
            let body = if a.title.is_empty() || a.detail.is_empty() { join_pair(&a.title, "", &a.detail) } else { format!("**{}**{colon}{}", a.title, a.detail) };
            lines.push(format!("- {prefix}{body}"));
        }
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// Backward-compatible parser for legacy Markdown briefs (e.g. briefs/2026-12-05.md)
// ---------------------------------------------------------------------------

fn split_top_level(input: &str, sep: char) -> Vec<String> {
    let (mut out, mut start, mut in_bt, mut depth) = (Vec::new(), 0usize, false, 0usize);
    for (idx, ch) in input.char_indices() {
        if ch == '`' { in_bt = !in_bt; continue; }
        if in_bt { continue; }
        match ch {
            '(' | '（' | '[' | '【' | '「' => depth += 1,
            ')' | '）' | ']' | '】' | '」' => depth = depth.saturating_sub(1),
            c if c == sep && depth == 0 => {
                let p = input[start..idx].trim();
                if !p.is_empty() { out.push(p.into()); }
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    if !input[start..].trim().is_empty() { out.push(input[start..].trim().into()); }
    out
}

fn strip_markdown_decor(raw: &str) -> String { util::clean(&replace(r"\*\*([^*]+?)\*\*", raw, "$1").replace('`', "")) }
fn split_dash(text: &str) -> (String, String) { text.split_once(" — ").map(|(a, b)| (a.trim().into(), b.trim().into())).unwrap_or_else(|| (text.into(), String::new())) }
fn extract_due_token(text: &str) -> Option<String> { first(r"`?due\s*[:：]\s*(\d{4}-\d{2}-\d{2}(?:T\d{1,2}:\d{2})?)`?", text).map(|m| m.groups[1].clone()) }
fn strip_tokens_for_display(text: &str) -> String {
    let mut out = replace(r"`?(?:wx3:\d+|om_[0-9a-z]+|mail:[0-9a-f]{12})`?(?:\s*[–—\-/·•]\s*`?(?:wx3:\d+|om_[0-9a-z]+|mail:[0-9a-f]{12})`?)+(?:\s*等)?", text, "");
    for (pat, rep) in [
        (r"`?(?:wx3:\d+|om_[0-9a-z]+|mail:[0-9a-f]{12})`?(?:\s*等)?", ""), (r"`?due\s*[:：]\s*\d{4}-\d{2}-\d{2}(?:T\d{1,2}:\d{2})?`?", ""),
        (r"(?:\s*[·•]\s*){2,}", " · "), (r"\s*[·•/]\s*(?=[）)]|$)", ""), (r"([（(])\s*[·•/,、–—\-]+\s*", "$1"),
        (r"\s+([）)])", "$1"), (r"[（(]\s*[·•/,、]?\s*[）)]", ""), (r"\s*[·•]\s*([，。；、])", "$1"),
    ] { out = replace(pat, &out, rep); }
    util::clean(&out)
}
fn extract_source_ids_and_clean(text: &str) -> (Vec<String>, Option<String>, String) {
    (todos::source_ids(text), extract_due_token(text), strip_tokens_for_display(text).trim_end_matches(['。', '；', '，', '、']).trim().into())
}
fn strip_tag_and_clean(line: &str) -> (Vec<String>, String) {
    let (ids, _, clean) = extract_source_ids_and_clean(&replace(r"`?\[[^\]]+\]`?\s*", line, ""));
    (ids, strip_markdown_decor(&clean))
}
fn resolve_bracket_domain(reg: &Domains, text: &str) -> Option<String> {
    first(r"`?\[([^\]]+)\]`?", text).and_then(|m| resolve_domain_field(reg, Some(&m.groups[1]), text)).or_else(|| match_domain_in_text(reg, text))
}
fn extract_time_range(s: &str) -> String { first(r"(\d{1,2}:\d{2}(?:[–\-]\d{1,2}:\d{2})?)", s).map(|m| m.groups[1].clone()).unwrap_or_default() }
fn extract_chat_name(s: &str) -> String { first(r"(?:私聊|飞书群|微信群|群)\s*「?([^「」\s（(]{2,24})」?", s).map(|m| m.groups[1].trim().into()).unwrap_or_default() }
fn first_match_label<'a>(text: &str, rules: &[(&'static str, &'a str)], fb: &'a str) -> &'a str { rules.iter().find(|(p, _)| util::is_match(p, text)).map_or(fb, |(_, l)| *l) }
fn infer_status(text: &str, warn_pat: &'static str) -> &'static str {
    if util::is_match(r"失败|异常|离线|错误|不可达|✕", text) { "error" } else if util::is_match(warn_pat, text) { "warn" } else { "ok" }
}
fn strip_api_noise(s: &str) -> String { replace(r"(?:api_status|API)\s*=\s*ok\s*[/·]?\s*", s, "").trim().into() }
fn join_opts(parts: impl IntoIterator<Item = Option<String>>) -> Option<String> { let v: Vec<_> = parts.into_iter().flatten().collect(); (!v.is_empty()).then(|| v.join(" · ")) }
fn metric(label: &str, value: impl Into<String>, tone: &str) -> BriefMetric { BriefMetric { label: label.into(), value: value.into(), tone: tone.into() } }
fn parse_cnb_summary(text: &str) -> Option<String> {
    let pr = first(r"Open PR\s*(?:维持\s*)?([\d→]+)", text).map(|m| format!("PR {}", m.groups[1]));
    let issue = first(r"(?:Open Issue\s*(?:维持\s*)?|(\d+)\s*Issue)\s*(\d+)?", text).and_then(|m| {
        let n = if !m.groups[2].is_empty() { &m.groups[2] } else { &m.groups[1] };
        (!n.is_empty()).then(|| format!("Issue {n}"))
    });
    join_opts([pr, issue])
}
fn parse_gitlab_summary(text: &str) -> Option<String> {
    join_opts([first(r"(?:待办|个人)?\s*MR\s*(\d+)", text).map(|m| format!("MR {}", m.groups[1])), first(r"Todo\s*(\d+)", text).map(|m| format!("Todo {}", m.groups[1]))])
}

fn parse_sources_line(reg: &Domains, line: &str) -> Vec<BriefSourceStatus> {
    let body = line.trim().trim_start_matches('>').trim().trim_start_matches("数据源状态").trim_start_matches("Sources").trim_start_matches(['：', ':']).trim();
    split_top_level(body, '·').into_iter().filter_map(|part| {
        let (label_raw, rest_raw) = part.find('`').or_else(|| part.find(['●', '◐', '✕', '('])).map_or((part.as_str(), ""), |i| (&part[..i], &part[i..]));
        let label = strip_markdown_decor(label_raw);
        if label.is_empty() { return None; }
        let rest_clean = strip_markdown_decor(rest_raw);
        let status = infer_status(&rest_clean, r"超时|降级|◐|警告|延迟");
        let inner = first(r"\((.+)\)\s*$", &rest_clean).map(|m| m.groups[1].trim().to_string()).unwrap_or_else(|| {
            rest_clean.trim_start_matches(['●', '◐', '✕']).replace("正常", "").replace("在线", "").trim().to_string()
        });
        let (delta, detail) = (summarize_source_delta(&label, status, &inner), strip_api_noise(&inner));
        Some(BriefSourceStatus { domain: match_domain_in_text(reg, &label), label, status: status.into(), delta, detail: if detail.is_empty() { rest_clean } else { detail } })
    }).collect()
}

fn summarize_source_delta(label: &str, status: &str, inner: &str) -> String {
    if inner.is_empty() { return match status { "warn" => "注意", "error" => "异常", _ => "正常" }.into(); }
    if status == "warn" && inner.contains("本地") { return first(r"(\d+)\s*本地", inner).map_or_else(|| "超时".into(), |m| format!("超时 · {} 库", m.groups[1])); }
    if label.contains("微信") {
        let inc = first(r"增量\s*([+\-]?\d+)\s*条?", inner).map(|m| m.groups[1].clone())
            .or_else(|| first(r"今日\s*(\d+)\s*条", inner).map(|m| format!("今日 {}", m.groups[1])))
            .or_else(|| first(r"较\s*\S+\s*([+\-]\d+)", inner).map(|m| m.groups[1].clone()));
        if let Some(s) = join_opts([inc, first(r"过滤\s*(\d+%)\s*噪音", inner).map(|m| format!("降噪 {}", m.groups[1]))]) { return s; }
    }
    if (label.contains("CNB") || inner.contains("Open PR")) && let Some(s) = parse_cnb_summary(inner) { return s; }
    if (label.contains("GitLab") || inner.contains("待办 MR") || inner.contains("Todo")) && let Some(s) = parse_gitlab_summary(inner) { return s; }
    if let Some(m) = first(r"(?:新增\s*)?([+\-]\d+)(?:\s*新提醒)?", inner) { return m.groups[1].clone(); }
    strip_api_noise(inner).chars().take(24).collect()
}

fn parse_triage_entries(reg: &Domains, triage_items: &[Value]) -> Vec<BriefTriageEntry> {
    triage_items.iter().map(|item| {
        let domain = item["domain"].as_str().and_then(|d| reg.resolve(d)).or_else(|| resolve_domain_field(reg, None, &s(&item["domain_tag"])));
        let raw_title = strip_markdown_decor(&s(&item["title"]));
        let (mut title, mut status_tag) = (raw_title.clone(), String::new());
        if let Some(m) = first(r"[（(]([^（）()]{2,28})[）)]\s*$", &raw_title)
            && util::is_match(r"进行中|待闭环|进展|新增|行程|待确认|待回复|待补充|已批准|未勾选|回传|提醒", m.groups[1].trim())
        { (status_tag, title) = (m.groups[1].trim().into(), raw_title[..m.start].trim().into()); }
        let (mut bg, mut src, mut sug, mut ai, mut due) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), String::new());
        let mut all_ids: Vec<String> = item["source_ids"].as_array().into_iter().flatten().map(s).collect();
        for raw_b in item["bullets"].as_array().into_iter().flatten() {
            let b_raw = s(raw_b);
            let b_plain = b_raw.trim().trim_start_matches("- ").trim();
            let (ids, maybe_due, cleaned) = extract_source_ids_and_clean(b_plain);
            all_ids.extend(ids);
            if due.is_empty() && let Some(d) = maybe_due { due = d; }
            let routes: [(&[&str], &mut Vec<String>); 4] = [
                (&["建议 & AI 预执行（只读）", "建议 & AI 预执行", "建议", "Suggestion"], &mut sug),
                (&["AI 已预执行（只读）", "AI 可预执行", "AI 预协助", "AI can pre-run", "AI assist"], &mut ai), (&["来源", "Source"], &mut src), (&["背景", "Context"], &mut bg),
            ];
            if let Some((rest, target)) = routes.into_iter().find_map(|(ps, t)| strip_label_prefix(b_plain, ps).map(|r| (r, t))) {
                target.push(strip_markdown_decor(&extract_source_ids_and_clean(rest).2));
            } else if !cleaned.is_empty() { bg.push(strip_markdown_decor(&cleaned)); }
        }
        BriefTriageEntry {
            domain, priority: normalize_priority(&s(&item["priority"])), title, status_tag, due,
            background: bg.join(" "), suggestion: sug.join(" "), ai_preexec: ai.join(" "),
            source_label: src.join(" · "), source_ids: dedup_ids(all_ids),
        }
    }).collect()
}

fn strip_label_prefix<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let trimmed = text.trim();
    prefixes.iter().find_map(|p| {
        let rest = trimmed.strip_prefix("**").and_then(|s| s.strip_prefix(p)).and_then(|s| s.strip_prefix("**")).or_else(|| trimmed.strip_prefix(p))?;
        rest.strip_prefix('：').or_else(|| rest.strip_prefix(':')).map(str::trim)
    })
}
fn split_bold_label(text: &str) -> (Option<String>, String) {
    let trimmed = text.trim();
    for pat in [r"^\*\*(.+?)\*\*\s*[：:]\s*(.*)$", r"^([^：:\n]{2,32})[：:]\s+(.+)$"] {
        if let Some(m) = first(pat, trimmed) { return (Some(m.groups[1].trim().into()), m.groups[2].trim().into()); }
    }
    (None, trimmed.into())
}
fn is_channel_label(label: &str) -> bool { let l = label.to_lowercase(); ["飞书", "gitlab", "cnb", "微信", "本地仓库"].iter().any(|k| l.contains(k)) }
fn is_quiet_channel_body(body: &str) -> bool {
    let b = strip_markdown_decor(body);
    let quiet = util::is_match(r"无新增|无新消息|保持清零|无新提交|无新变动|无未闭环|无新增或指派给你的变更|无待办|Open PR\s*0\s*/\s*Open Issue\s*0", &b);
    let stripped = replace(r"(?:无|0\s*)新增(?:或指派给你的变更|待办|提交)?|无新消息|无新提交|无未闭环(?:待办)?", &b, "");
    quiet && !util::is_match(r"新增|已合并|已关闭|推送了|未提交变更|超时|失败|异常|已移入|已勾选|待确认|进行中|\bP[0-3]\b|提炼出", &stripped)
}

fn extract_channel_metrics(label: &str, body: &str) -> Vec<BriefMetric> {
    let (l, plain_label, plain_body) = (label.to_lowercase(), strip_markdown_decor(label), strip_markdown_decor(body));
    let mut metrics = Vec::new();
    if l.contains("飞书") {
        let delta = first(r"([+\-]\d+)", &format!("{plain_label} {plain_body}")).map_or_else(|| "正常".into(), |m| m.groups[1].clone());
        let tone = if plain_body.contains("异常") || plain_body.contains("失败") { "error" } else if delta.starts_with('+') && delta != "+0" { "warn" } else { "ok" };
        metrics.push(metric("飞书", delta, tone));
    } else if l.contains("gitlab") || l.contains("本地仓库") || l.contains("cnb") {
        if l.contains("gitlab") {
            let val = if plain_body.contains("超时") { "超时".into() } else { parse_gitlab_summary(&plain_body).unwrap_or_else(|| "正常".into()) };
            metrics.push(metric("GitLab", val.clone(), if val == "超时" { "warn" } else { "ok" }));
        } else if l.contains("cnb") && let Some(s) = parse_cnb_summary(&plain_body) {
            metrics.push(metric("CNB", s, "ok"));
        }
        if let Some(hit) = first(r"本地(?:\s*活跃仓库\s*)?(\d+)\s*(?:个)?(?:活跃)?仓库", &plain_body) {
            metrics.push(metric("本地仓库", format!("{} 库", hit.groups[1]), "neutral"));
        } else if !l.contains("cnb") && plain_body.contains("本地仓库") && plain_body.contains("无新提交") {
            metrics.push(metric("本地仓库", "无新提交", "neutral"));
        }
    } else if l.contains("微信") {
        let full = format!("{plain_label} {plain_body}");
        let mut parts: Vec<String> = first(r"(?:本轮)?(?:增量|新增)\s*([+\-]?\d+)\s*条?", &full)
            .or_else(|| first(r"本轮\s+[^（）()]*?(?:增量|新增)\s*([+\-]?\d+)\s*条?", &full))
            .map(|m| format!("本轮 {}", m.groups[1]))
            .or_else(|| first(r"今日\s*([+\-]?\d+)(?:\s*条)?", &full).map(|m| format!("今日 {}", m.groups[1])))
            .into_iter().collect();
        if plain_body.contains("清零") || (plain_body.contains("无新增") && parts.is_empty()) { parts.push("0 待办".into()); }
        if !parts.is_empty() { metrics.push(metric("微信", parts.join(" · "), "neutral")); }
    }
    metrics
}

fn split_circled_or_semicolon(text: &str) -> (String, Vec<String>) {
    let is_circled = |c: char| "①②③④⑤⑥⑦⑧⑨⑩".contains(c);
    if let Some(pos) = text.find(is_circled) {
        let preamble = text[..pos].trim().trim_end_matches(['：', ':']).trim().into();
        let mut items: Vec<String> = text[pos..].split(is_circled).map(|s| s.trim().trim_end_matches(['；', ';', '：', ':']).trim().to_string()).filter(|s| !s.is_empty()).collect();
        if let Some(last) = items.last_mut() { *last = last.trim_end_matches('。').trim().into(); }
        if !items.is_empty() { return (preamble, items); }
    }
    let parts = split_top_level(text, '；');
    (String::new(), if parts.len() > 1 { parts } else { vec![text.into()] })
}

fn strip_trailing_parens(s: &str) -> (String, String) {
    let trimmed = s.trim();
    if !matches!(trimmed.chars().last(), Some(')' | '）')) { return (trimmed.into(), String::new()); }
    let mut depth = 0usize;
    for (idx, ch) in trimmed.char_indices().rev() {
        match ch {
            ')' | '）' => depth += 1,
            '(' | '（' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let mut inner = trimmed[idx..].chars();
                    inner.next(); inner.next_back();
                    return (trimmed[..idx].trim().into(), inner.as_str().trim().into());
                }
            }
            _ => {}
        }
    }
    (trimmed.into(), String::new())
}

fn strip_chat_prefix(s: &str) -> &str { s.trim().trim_start_matches("私聊 ").trim_start_matches("群聊 ").trim_start_matches("群 ").trim() }

fn parse_filtered_groups(body: &str, declared_total: u32) -> Vec<BriefFilteredGroup> {
    let cands: Vec<String> = split_top_level(body, '；').into_iter().flat_map(|s| split_top_level(&s, '、')).collect();
    let multi = cands.iter().filter(|c| util::is_match(r"\d+\s*条", c)).count() >= 2;
    let mut groups = Vec::new();
    for chunk in if multi { cands } else { vec![body.trim().into()] } {
        let (ids, _, clean_chunk) = extract_source_ids_and_clean(&chunk);
        let bt = first(r"^(?:(?:私聊|群聊|群)\s+)?`([^`]+)`\s*(.*)$", clean_chunk.trim()).map(|m| (m.groups[1].trim().to_string(), m.groups[2].trim().to_string()));
        let plain = strip_markdown_decor(&clean_chunk);
        if plain.is_empty() { continue; }
        let time_range = extract_time_range(&plain);
        let count_in = |a: &str, b: &str| first(r"(\d+)\s*条", a).or_else(|| first(r"(\d+)\s*条", b)).and_then(|m| m.groups[1].parse::<u32>().ok()).unwrap_or(0);
        let strip_time = |s: &str| if time_range.is_empty() { s.to_string() } else { s.replace(&time_range, "").trim_start_matches([' ', '·', '，']).into() };
        let (chat, count, reason) = if let Some((bt_chat, after_bt)) = bt {
            let ap = strip_markdown_decor(&after_bt);
            let (head, tail) = strip_trailing_parens(&ap);
            let r = if !tail.is_empty() { tail } else if let Some(m) = first(r"^中\s+(.+)$", &ap) { m.groups[1].trim().into() } else { replace(r"^(?:私聊|群聊)?\s*\d+\s*条\s*", &head, "").trim().into() };
            (bt_chat, count_in(&head, &ap), r)
        } else {
            let (head, tail) = strip_trailing_parens(&plain);
            let count = count_in(&head, &plain);
            let hnc = replace(r"(?:私聊|群聊)?\s*\d+\s*条\s*$", &head, "").trim().to_string();
            if let Some(m) = first(r"^(?:私聊|群)?\s*(.+?)\s+中\s+(.+)$", &hnc) {
                let c = if time_range.is_empty() { m.groups[1].trim().into() } else { m.groups[1].replace(&time_range, "").trim().into() };
                (c, count, format!("{}{}", m.groups[2].trim(), fmt_paren(Locale::ZhCn, &tail)))
            } else {
                let (c, guess) = (strip_chat_prefix(&hnc).to_string(), first(r"`([^`]+)`", &clean_chunk).map(|m| m.groups[1].trim().to_string()).unwrap_or_default());
                if tail.is_empty() && !multi && !guess.is_empty() {
                    return vec![BriefFilteredGroup { chat: guess, count: if count > 0 { count } else { declared_total }, reason: strip_time(&plain).trim_end_matches(['。', '；']).trim().into(), time_range, source_ids: ids.into_iter().take(3).collect() }];
                }
                let r = if tail.is_empty() && !multi { strip_time(&plain) } else { tail };
                let out_c = if c.is_empty() || (!multi && c.chars().count() > 24) { if guess.is_empty() { "已过滤消息".into() } else { guess } } else { c };
                (out_c, count, r)
            }
        };
        let chat_clean = strip_chat_prefix(&chat);
        let mut reason_clean = strip_time(&reason);
        if count > 0 { reason_clean = replace(r"^\d+\s*条(?:\s*[·•,，]\s*)?", &reason_clean, "").trim().into(); }
        groups.push(BriefFilteredGroup {
            chat: if chat_clean.is_empty() { "其他会话".into() } else { chat_clean.into() }, count,
            reason: reason_clean.trim_end_matches(['。', '；']).trim().into(), time_range, source_ids: ids.into_iter().take(3).collect(),
        });
    }
    if declared_total > 0 {
        let sum_known: u32 = groups.iter().map(|g| g.count).sum();
        let zeros: Vec<usize> = groups.iter().enumerate().filter(|(_, g)| g.count == 0).map(|(i, _)| i).collect();
        if zeros.len() == 1 && declared_total > sum_known { groups[zeros[0]].count = declared_total - sum_known; }
    }
    groups
}

fn merge_filtered_group(existing: &mut Vec<BriefFilteredGroup>, incoming: BriefFilteredGroup) {
    if let Some(found) = existing.iter_mut().find(|g| g.chat.eq_ignore_ascii_case(&incoming.chat)) {
        found.count = found.count.saturating_add(incoming.count);
        if !incoming.reason.is_empty() && !found.reason.contains(&incoming.reason) {
            if found.reason.is_empty() { found.reason = incoming.reason; }
            else if found.reason.chars().count() < 60 { found.reason = format!("{}；{}", found.reason, incoming.reason); }
        }
        if found.time_range.is_empty() { found.time_range = incoming.time_range; }
        for id in incoming.source_ids { if found.source_ids.len() < 3 && !found.source_ids.contains(&id) { found.source_ids.push(id); } }
    } else { existing.push(incoming); }
}

fn build_highlight(kind: &str, raw_item: &str) -> BriefHighlight {
    let (ids, due, cleaned) = extract_source_ids_and_clean(raw_item);
    let plain = strip_markdown_decor(&cleaned);
    let (time, chat) = (extract_time_range(&plain), extract_chat_name(&plain));
    let (title, detail) = if plain.contains(" — ") { split_dash(&plain) }
        else if let Some(m) = first(r"^([^：:\n]{6,36})(?:：\s*|:\s+)(.{6,})$", &plain) { (m.groups[1].trim().into(), m.groups[2].trim().into()) }
        else { (plain, String::new()) };
    BriefHighlight { kind: kind.into(), title, detail, chat, time, due: due.unwrap_or_default(), source_ids: ids }
}

#[derive(Default)]
struct DomainAcc { highlights: Vec<BriefHighlight>, filtered_count: u32, filtered_groups: Vec<BriefFilteredGroup>, filtered_summaries: Vec<String> }

fn classify_domain_bullet(label_opt: Option<&str>, body: &str, acc: &mut DomainAcc) {
    let full_label = strip_markdown_decor(label_opt.unwrap_or(""));
    if util::is_match(r"自动过滤|已过滤|已自动过滤|重采回流去重", &full_label)
        || (!full_label.contains("新增") && util::is_match(r"已自动过滤|自动过滤.*不打扰|已自动降噪", body))
    {
        let declared = first(r"(\d+)\s*条", &full_label).and_then(|m| m.groups[1].parse::<u32>().ok()).unwrap_or(0);
        acc.filtered_count = acc.filtered_count.saturating_add(declared);
        let parsed = parse_filtered_groups(body, declared);
        if parsed.is_empty() {
            let plain = strip_markdown_decor(&extract_source_ids_and_clean(body).2);
            if !plain.is_empty() { acc.filtered_summaries.push(plain); }
        } else { for g in parsed { merge_filtered_group(&mut acc.filtered_groups, g); } }
        return;
    }
    let kind = first_match_label(&full_label, &[(r"新增待办", "new"), (r"归档|闭环|已完成", "closed"), (r"进展", "progress"), (r"既有待办", "open"), (r"风险|阻塞|超时|告警", "risk")], "info");
    let (preamble, parts) = split_circled_or_semicolon(if body.trim().is_empty() { &full_label } else { body });
    let inherited_chat = if preamble.is_empty() { String::new() } else { extract_chat_name(&strip_markdown_decor(&extract_source_ids_and_clean(&preamble).2)) };
    for part in parts {
        let mut h = build_highlight(kind, &part);
        if h.chat.is_empty() && !inherited_chat.is_empty() { h.chat = inherited_chat.clone(); }
        if h.title.is_empty() && !full_label.is_empty() { h.title = full_label.clone(); }
        if !h.title.is_empty() || !h.detail.is_empty() { acc.highlights.push(h); }
    }
}

fn parse_section_line(sec: &str, line: &str, trimmed: &str, reg: &Domains, doc: &mut BriefStructured) {
    match sec {
        "takeaways" => { let p = strip_markdown_decor(line); if !p.is_empty() { doc.takeaways.push(p); } }
        "focus" => {
            let stripped = replace(r"^\d+\.\s*", trimmed, "").trim().to_string();
            let prio = first(r"\b(P[0-3])\b", &stripped).map(|m| m.groups[1].clone()).unwrap_or_default();
            let (ids, plain) = strip_tag_and_clean(&stripped);
            let (title, reason) = split_dash(&plain);
            if !title.is_empty() { doc.focus.push(BriefFocusItem { domain: match_domain_in_text(reg, &stripped), priority: prio, title, reason, source_ids: ids }); }
        }
        "fyi" => {
            let (ids, plain) = strip_tag_and_clean(line);
            let (head, tail) = strip_trailing_parens(&plain);
            let (topic, summary) = split_dash(&head);
            let (mut outcome, mut owner, mut time) = ("业务动态".to_string(), String::new(), String::new());
            for seg in split_top_level(&tail, '·') {
                if util::is_match(r"已闭环|团队处理|已完成|协作进展|业务动态", &seg) { outcome = seg; }
                else if util::is_match(r"^\d{1,2}:\d{2}", &seg) { time = seg; }
                else if owner.is_empty() && seg.chars().count() <= 12 { owner = seg; }
            }
            if !topic.is_empty() { doc.fyi.push(BriefFyiItem { domain: resolve_bracket_domain(reg, line), topic, summary, owner, chat: String::new(), time, outcome, source_ids: ids }); }
        }
        "radar" => {
            let tag_inner = first(r"`?\[([^\]]+)\]`?", line).map(|m| m.groups[1].clone()).unwrap_or_default();
            let (mut dom, mut badge) = (None, String::new());
            for seg in split_top_level(&tag_inner, '·') {
                if let Some(d) = reg.resolve(seg.trim()) { dom = Some(d); } else if !seg.trim().is_empty() { badge = seg.trim().into(); }
            }
            let kind = first_match_label(&badge, &[(r"对方", "waiting_other"), (r"逾期", "overdue"), (r"系统|渠道", "system")], "stalled");
            let (ids, plain) = strip_tag_and_clean(line);
            let (title, detail) = split_dash(&plain);
            if !title.is_empty() { doc.radar.push(BriefRadarItem { domain: dom.or_else(|| match_domain_in_text(reg, line)), kind: kind.into(), title, detail, counterpart: String::new(), badge, source_ids: ids }); }
        }
        "horizon" => if let Some(m) = first(r"^`?(\d{4}-\d{2}-\d{2})(?:\s+(\d{1,2}:\d{2}))?`?\s*(.+)$", line) {
            let (ids, plain) = strip_tag_and_clean(&m.groups[3]);
            let (title, note) = split_dash(&plain);
            if !title.is_empty() { doc.horizon.push(BriefHorizonItem { date: m.groups[1].clone(), time: m.groups[2].clone(), domain: resolve_bracket_domain(reg, &m.groups[3]), title, note, source_ids: ids }); }
        },
        "engineering" => {
            let (label_head, paren_m, sum_raw) = if let Some(m) = first(r"^\*\*([^*]+)\*\*\s*(.*)$", line) {
                let (raw_h, rest) = (strip_markdown_decor(&m.groups[1]), m.groups[2].trim());
                if let Some(pm) = first(r"^[（(]([^）)]+)[）)]\s*(.*)$", rest) { (raw_h, pm.groups[1].clone(), pm.groups[2].clone()) }
                else { let (ch, ip) = strip_trailing_parens(&raw_h); (ch, ip, rest.into()) }
            } else {
                let (lbl, body) = split_bold_label(line);
                let (ch, ip) = strip_trailing_parens(&strip_markdown_decor(lbl.as_deref().unwrap_or(line)));
                (ch, ip, body)
            };
            let plain_body = strip_markdown_decor(&sum_raw);
            let status = infer_status(&plain_body, r"超时|未提交");
            let tone = if status == "warn" { "warn" } else { "ok" };
            let metrics = split_top_level(&strip_markdown_decor(&paren_m), '·').into_iter().filter_map(|seg| seg.trim().split_once(' ').map(|(k, v)| metric(k.trim(), v.trim(), tone))).collect();
            if !label_head.is_empty() {
                doc.engineering.push(BriefEngineeringItem { domain: match_domain_in_text(reg, &label_head), label: label_head, status: status.into(), summary: plain_body.trim_start_matches(['—', ' ']).trim().into(), metrics, notes: Vec::new() });
            }
        }
        "ai_ready" => {
            let (_, plain) = strip_tag_and_clean(line);
            if !plain.is_empty() { doc.ai_ready.push(BriefAiAction { domain: match_domain_in_text(reg, line), title: String::new(), detail: plain }); }
        }
        _ => {}
    }
}

/// Best-effort conversion of legacy Markdown briefs (`briefs/YYYY-MM-DD.md`) into `BriefStructured`.
pub fn parse_legacy_markdown(reg: &Domains, raw: &str, date: &str, triage_items: &[Value]) -> BriefStructured {
    let mut doc = BriefStructured { version: SCHEMA_VERSION, kind: if date.starts_with("weekly-") { "weekly".into() } else { "daily".into() }, inferred: true, ..BriefStructured::default() };
    struct RawBullet { text: String, children: Vec<String> }
    type DomainBullets = (Option<String>, String, Vec<RawBullet>);
    let (mut sec, mut domain_bullets): (&str, Vec<DomainBullets>) = ("none", Vec::new());

    for line in util::lines(raw) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" { continue; }
        if doc.title.is_empty() && let Some(t) = trimmed.strip_prefix("# ") { doc.title = t.trim().into(); continue; }
        if sec == "none" && let Some(meta) = trimmed.strip_prefix("> ").map(str::trim) {
            if let Some(rest) = strip_label_prefix(meta, &["生成时间", "Generated"]) { doc.generated_at = rest.into(); }
            else if let Some(rest) = strip_label_prefix(meta, &["今日定调", "今日概览", "摘要", "Headline"]) { doc.headline = strip_markdown_decor(rest); }
            else if meta.starts_with("数据源状态") || meta.starts_with("Sources") { doc.sources = parse_sources_line(reg, meta); }
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("## ").map(str::trim) {
            sec = if i18n::is_needs_decision_heading(heading) { "triage" } else { first_match_label(heading, &[
                (r"核心判断|(?i:key takeaways)", "takeaways"), (r"聚焦|(?i:top 3)", "focus"), (r"团队与业务知情|FYI", "fyi"),
                (r"风险与等待雷达|雷达|(?i:radar)", "radar"), (r"近期时间轴|时间轴|(?i:timeline)", "horizon"), (r"工程与代码脉搏|工程脉搏|(?i:engineering pulse)", "engineering"),
                (r"AI 可立即接手|AI 接手|(?i:AI can take over)", "ai_ready"),
            ], "domain") };
            if sec == "domain" {
                let dom_id = match_domain_in_text(reg, heading);
                let label = dom_id.as_deref().map(|id| domain_label(reg, id).into()).unwrap_or_else(|| heading.trim_end_matches("重点").trim_end_matches("汇总").trim_end_matches(" highlights").trim().into());
                domain_bullets.push((dom_id, label, Vec::new()));
            }
            continue;
        }
        let bullet = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).map_or(trimmed, str::trim);
        if sec == "domain" {
            if let Some(last_sec) = domain_bullets.last_mut() {
                if util::is_match(r"^\s{2,}[-*]\s+", &line) && let Some(parent) = last_sec.2.last_mut() {
                    parent.children.push(replace(r"^\s+[-*]\s+", &line, "").trim().into());
                } else { last_sec.2.push(RawBullet { text: bullet.into(), children: Vec::new() }); }
            }
        } else if !matches!(sec, "none" | "triage") { parse_section_line(sec, bullet, trimmed, reg, &mut doc); }
    }

    doc.triage = parse_triage_entries(reg, triage_items);
    let mut raw_eng_channels = Vec::new();
    for (dom_id, label, bullets) in domain_bullets {
        let (mut metrics, mut acc) = (Vec::new(), DomainAcc::default());
        for b in bullets {
            let (lbl_opt, body) = split_bold_label(&b.text);
            if let Some(ref lbl) = lbl_opt && is_channel_label(lbl) {
                let low = lbl.to_lowercase();
                if low.contains("gitlab") || low.contains("cnb") || low.contains("本地仓库") { raw_eng_channels.push((dom_id.clone(), lbl.clone(), body.clone())); }
                metrics.extend(extract_channel_metrics(lbl, &body));
                if b.children.is_empty() && !body.is_empty() && !is_quiet_channel_body(&body) { classify_domain_bullet(Some(lbl), &body, &mut acc); }
            } else { classify_domain_bullet(lbl_opt.as_deref(), &body, &mut acc); }
            for child in &b.children { let (cl, cb) = split_bold_label(child); classify_domain_bullet(cl.as_deref(), &cb, &mut acc); }
        }
        let mut seen = BTreeSet::new();
        metrics.retain(|m| seen.insert(m.label.clone()));
        if acc.filtered_count == 0 { acc.filtered_count = acc.filtered_groups.iter().map(|g| g.count).sum(); }
        let filtered = (acc.filtered_count > 0 || !acc.filtered_groups.is_empty() || !acc.filtered_summaries.is_empty()).then(|| {
            BriefFilteredNoise { count: acc.filtered_count, summary: acc.filtered_summaries.join("；"), groups: acc.filtered_groups }
        });
        let has_triage = dom_id.as_deref().is_some_and(|did| doc.triage.iter().any(|t| t.domain.as_deref() == Some(did)));
        let status = normalize_domain_status("", &acc.highlights, has_triage);
        let summary = if acc.highlights.is_empty() {
            match filtered.as_ref().map_or(0, |f| f.count) { 0 => "全渠道正常，暂无新增或待办".into(), n => format!("无新增待办，已自动过滤 {n} 条噪音") }
        } else {
            let segs: Vec<_> = [("new", "新增"), ("progress", "进展"), ("closed", "已闭环"), ("open", "既有待办")].into_iter()
                .filter_map(|(k, name)| { let n = acc.highlights.iter().filter(|h| h.kind == k).count(); (n > 0).then(|| format!("{name} {n} 项")) }).collect();
            if segs.is_empty() { format!("{} 条动态", acc.highlights.len()) } else { segs.join(" · ") }
        };
        doc.domains.push(BriefDomainSection { domain: dom_id, label, status, summary, metrics, highlights: acc.highlights, filtered });
    }
    if doc.title.is_empty() { doc.title = default_title(Locale::ZhCn, "daily", date); }
    if doc.generated_at.is_empty() { doc.generated_at = date.into(); }
    if doc.fyi.is_empty() { doc.fyi = synthesize_fyi(reg, &doc); }
    if doc.radar.is_empty() { doc.radar = synthesize_radar(&doc, date); }
    if doc.horizon.is_empty() { doc.horizon = synthesize_horizon(&doc, date); }
    if doc.engineering.is_empty() { doc.engineering = synthesize_engineering(reg, &doc, &raw_eng_channels); }
    recompute_stats(&mut doc);
    if doc.headline.is_empty() || doc.takeaways.is_empty() { synthesize_executive_summary(reg, &mut doc); }
    doc
}

fn extract_owner_from_text(text: &str) -> String {
    if let Some(m) = first(r"由\s*([^\s，,。；、（）()]{2,8}?)(?:与[^\s，,。；、（）()]{2,8}?)?(?:全程答复|接手|修复|解决)", text) { return m.groups[1].trim().into(); }
    if let Some(m) = first(r"([^\s，,。；、（）()]{2,6}?)\s*(?:已接手|已修复|已解决|已认领|与客户跟进|分享|提议)", text) {
        let c = m.groups[1].trim().trim_start_matches('「').trim();
        if !c.is_empty() && !util::is_match(r"^(?:团队|同事|客户|群友|双方|对方|你|已|本轮)", c) { return c.into(); }
    }
    String::new()
}

fn clean_fyi_chat(dom_id: Option<&str>, raw_chat: &str, text: &str, reg: &Domains) -> String {
    let c = raw_chat.trim();
    if !c.is_empty() && !c.starts_with('@') && c != "已过滤消息" { return c.into(); }
    if let Some(m) = first(r"(\d{1,2}:\d{2}(?:[–\-]\d{1,2}:\d{2})?)\s+([^\s@，,]{2,12})", text) {
        let who = m.groups[2].trim();
        if who != "与" && !who.starts_with('@') { return who.into(); }
    }
    dom_id.map(|id| domain_brief_tag(reg, id).into()).unwrap_or_default()
}

fn synthesize_fyi(reg: &Domains, doc: &BriefStructured) -> Vec<BriefFyiItem> {
    let mut out: Vec<BriefFyiItem> = Vec::new();
    for d in &doc.domains {
        let is_work = is_work_domain(reg, d.domain.as_deref());
        for h in &d.highlights {
            let full = join_pair(&h.title, " — ", &h.detail);
            if !(util::is_match(r"转.*协助|已接手|已解决|已修复|全程答复|已认领|已全部合并|推送了新提交|团队他人已闭环", &full) || (is_work && h.kind == "closed")) { continue; }
            let outcome = first_match_label(&full, &[(r"他人已闭环|已解决|已修复|已接手.*闭环|转.*闭环", "他人已闭环"), (r"合并|推送|勾选|已完成|移入", "已完成")], "团队处理");
            let topic = if h.chat.is_empty() { h.title.clone() } else { format!("{}：{}", h.chat, h.title.chars().take(42).collect::<String>()) };
            out.push(BriefFyiItem {
                domain: d.domain.clone(), topic, summary: if h.title.chars().count() > 42 { full.clone() } else { h.detail.clone() },
                owner: extract_owner_from_text(&full), chat: clean_fyi_chat(d.domain.as_deref(), &h.chat, &full, reg),
                time: h.time.clone(), outcome: outcome.into(), source_ids: h.source_ids.clone(),
            });
        }
        for g in d.filtered.iter().flat_map(|f| &f.groups) {
            let combined = format!("{} {}", g.chat, g.reason);
            let chatter = util::is_match(r"纯表情|纯图片|寒暄|调侃|闲聊|八卦|晒.*图|通话记录|纯备忘|重采回流|午间菜单|安全提醒转发|扫码.*闭环|链接并回「1」", &combined);
            if (chatter && !util::is_match(r"分享.*文档|飞书\s*wiki|需求评审|建.*群", &combined))
                || !util::is_match(r"已解决|已修复|全程答复|跟进优化|已认领|他人已闭环|已确认\s*OK|切换.*观察|分享.*文档|飞书\s*wiki|需求评审|提议.*建.*群", &combined)
            { continue; }
            let outcome = first_match_label(&combined, &[(r"他人已闭环|已解决|已修复|已确认\s*OK", "他人已闭环"), (r"分享.*文档|飞书\s*wiki|需求评审|建.*群", "协作进展")], "团队处理");
            let chat = clean_fyi_chat(d.domain.as_deref(), &g.chat, &g.reason, reg);
            let topic = if chat.is_empty() { g.reason.chars().take(42).collect() } else { format!("{chat}：{}", g.reason.chars().take(36).collect::<String>()) };
            if !out.iter().any(|e| e.domain == d.domain && (has_overlap(&e.source_ids, &g.source_ids) || e.topic == topic)) {
                out.push(BriefFyiItem { domain: d.domain.clone(), topic, summary: g.reason.clone(), owner: extract_owner_from_text(&g.reason), chat, time: g.time_range.clone(), outcome: outcome.into(), source_ids: g.source_ids.clone() });
            }
        }
    }
    out.truncate(8);
    out
}

fn extract_counterpart(text: &str) -> String { first(r"「([^」]{2,12})」", text).map(|m| m.groups[1].clone()).unwrap_or_default() }
fn is_overdue_due(due: &str, brief_date: &str) -> bool { !due.is_empty() && due.get(..10).is_some_and(|d| d < brief_date) }

fn synthesize_radar(doc: &BriefStructured, brief_date: &str) -> Vec<BriefRadarItem> {
    let mut out: Vec<BriefRadarItem> = Vec::new();
    let mut push_unique = |item: BriefRadarItem| {
        if !out.iter().any(|e| has_overlap(&e.source_ids, &item.source_ids) || (e.domain == item.domain && e.title == item.title)) { out.push(item); }
    };
    for t in &doc.triage {
        let blob = format!("{} {} {}", t.title, t.status_tag, t.background);
        let (kind, badge) = if util::is_match(r"待对方|球在对方|待.*回传|待.*提供|正代询|对方尚未|等对方", &blob) {
            ("waiting_other", if t.status_tag.contains('待') { t.status_tag.split('·').next_back().unwrap_or("球在对方侧").trim().into() } else { "球在对方侧".into() })
        } else if blob.contains("逾期") || is_overdue_due(&t.due, brief_date) { ("overdue", "已逾期".into()) }
        else if util::is_match(r"跨.*日|仍未|未闭环|未勾选|挂起", &blob) { ("stalled", first(r"(跨[^·\s（）()]{1,4}日未闭环|跨[^·\s（）()]{1,4}日)", &blob).map_or_else(|| "跨日未闭环".into(), |m| m.groups[1].clone())) }
        else { continue };
        push_unique(BriefRadarItem { domain: t.domain.clone(), kind: kind.into(), title: t.title.clone(), detail: t.background.clone(), counterpart: extract_counterpart(&t.title), badge, source_ids: t.source_ids.clone() });
    }
    for d in &doc.domains {
        for h in d.highlights.iter().filter(|h| h.kind != "closed") {
            let blob = format!("{} {}", h.title, h.detail);
            let (kind, badge) = if util::is_match(r"待对方|球在对方|仍待对方|待.*回传", &blob) { ("waiting_other", "球在对方侧".into()) }
                else if is_overdue_due(&h.due, brief_date) { ("overdue", format!("原定 {}", h.due)) }
                else if blob.contains("未提交变更") || h.kind == "risk" { ("stalled", "本地未收口".into()) }
                else { continue };
            push_unique(BriefRadarItem { domain: d.domain.clone(), kind: kind.into(), title: h.title.clone(), detail: h.detail.clone(), counterpart: extract_counterpart(&blob), badge, source_ids: h.source_ids.clone() });
        }
    }
    for src in doc.sources.iter().filter(|s| matches!(s.status.as_str(), "warn" | "error")) {
        push_unique(BriefRadarItem {
            domain: src.domain.clone(), kind: "system".into(), title: format!("{} {}", src.label, src.delta).trim().into(), detail: src.detail.clone(),
            counterpart: String::new(), badge: if src.status == "error" { "渠道异常" } else { "注意/超时" }.into(), source_ids: Vec::new(),
        });
    }
    out
}

fn split_due_date_time(raw: &str) -> (String, String) {
    let t = raw.trim();
    t.split_once('T').map(|(d, tm)| (d.into(), tm.chars().take(5).collect())).unwrap_or_else(|| (t.chars().take(10).collect(), String::new()))
}

fn synthesize_horizon(doc: &BriefStructured, brief_date: &str) -> Vec<BriefHorizonItem> {
    let mut out: Vec<BriefHorizonItem> = Vec::new();
    let is_upcoming = |d: &str| !d.is_empty() && (brief_date.is_empty() || d >= brief_date);
    let pick_time = |t: String, title: &str| if !t.is_empty() { t } else { first(r"\b(\d{1,2}:\d{2})\b", title).map(|m| m.groups[1].clone()).unwrap_or_default() };
    for d in &doc.domains {
        for h in d.highlights.iter().filter(|h| h.kind != "closed" && !h.due.is_empty()) {
            let (h_date, h_time) = split_due_date_time(&h.due);
            if !is_upcoming(&h_date) { continue; }
            let clean = replace(r"\s*[（(]P[0-3][）)]\s*$", &h.title, "").trim().to_string();
            if !out.iter().any(|e| e.domain == d.domain && e.date == h_date && e.title == clean) {
                out.push(BriefHorizonItem { date: h_date, time: pick_time(h_time, &h.title), domain: d.domain.clone(), title: clean, note: h.detail.clone(), source_ids: h.source_ids.clone() });
            }
        }
    }
    for t in doc.triage.iter().filter(|t| !t.due.is_empty()) {
        let (t_date, t_time) = split_due_date_time(&t.due);
        if !is_upcoming(&t_date) { continue; }
        if !out.iter().any(|e| e.domain == t.domain && e.date == t_date && (has_overlap(&e.source_ids, &t.source_ids) || t.title.contains(&e.title))) {
            let clean = replace(r"^(?:明日|明早|今天|今日|本周[一二三四五六日天]|下周[一二三四五六日天])(?:[（(][^）)]*[）)])?\s*", &t.title, "").trim().to_string();
            out.push(BriefHorizonItem { date: t_date, time: pick_time(t_time, &t.title), domain: t.domain.clone(), title: if clean.is_empty() { t.title.clone() } else { clean }, note: t.status_tag.clone(), source_ids: t.source_ids.clone() });
        }
    }
    out.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.time.cmp(&b.time)));
    out
}

fn synthesize_engineering(reg: &Domains, doc: &BriefStructured, raw_eng: &[(Option<String>, String, String)]) -> Vec<BriefEngineeringItem> {
    let mut out: Vec<BriefEngineeringItem> = Vec::new();
    for (dom_id, raw_lbl, raw_body) in raw_eng {
        let (dom_tag, plain_lbl, plain_body) = (dom_id.as_deref().map(|id| domain_brief_tag(reg, id)).unwrap_or(""), strip_markdown_decor(raw_lbl), strip_markdown_decor(raw_body));
        let label = if dom_tag.is_empty() || plain_lbl.starts_with(dom_tag) { plain_lbl } else if plain_lbl.contains("GitLab") { format!("{dom_tag} GitLab") } else if plain_lbl.contains("CNB") { format!("{dom_tag} CNB") } else { format!("{dom_tag} {plain_lbl}") };
        let cleaned = replace(r"api_status\s*=\s*\w+\s*[，,/·]?\s*|API\s*=\s*ok\s*[/·]?\s*|stale\s*=\s*false\s*[，,/·]?\s*|\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b", &plain_body, "");
        let cleaned = replace(r"^(?:[●◐✕]\s*|正常\s*|在线\s*)+", &util::clean(&cleaned), "").trim().to_string();
        let notes = if !is_quiet_channel_body(raw_body) && !cleaned.is_empty() { vec![cleaned.clone()] } else { Vec::new() };
        let summary = notes.first().cloned().unwrap_or_else(|| first(r"(本地\s*(?:\S+\s*)?\d*\s*仓库[^，,。）)]*)", &cleaned).map_or_else(|| "无新提交或指派变更".into(), |m| m.groups[1].trim().into()));
        out.push(BriefEngineeringItem { domain: dom_id.clone(), label, status: infer_status(&plain_body, r"超时|未提交变更").into(), summary, metrics: extract_channel_metrics(raw_lbl, raw_body), notes });
    }
    for src in &doc.sources {
        let low = src.label.to_lowercase();
        if !(low.contains("gitlab") || low.contains("cnb")) || out.iter().any(|e| e.domain == src.domain) { continue; }
        let m_lbl = if low.contains("gitlab") { "GitLab" } else { "CNB" };
        out.push(BriefEngineeringItem {
            domain: src.domain.clone(), label: src.label.clone(), status: src.status.clone(),
            summary: if src.detail.is_empty() { src.delta.clone() } else { src.detail.clone() },
            metrics: if src.delta.is_empty() { Vec::new() } else { vec![metric(m_lbl, &src.delta, if src.status == "warn" { "warn" } else { "ok" })] },
            notes: Vec::new(),
        });
    }
    out
}

fn synthesize_executive_summary(reg: &Domains, doc: &mut BriefStructured) {
    let work_domains: Vec<_> = doc.domains.iter().filter(|d| is_work_domain(reg, d.domain.as_deref())).collect();
    let work_active = work_domains.iter().flat_map(|d| &d.highlights).filter(|h| matches!(h.kind.as_str(), "new" | "risk")).count()
        + doc.triage.iter().filter(|t| is_work_domain(reg, t.domain.as_deref())).count();
    if doc.headline.is_empty() {
        let mut clauses = Vec::new();
        if !work_domains.is_empty() { clauses.push(if work_active == 0 { "工作域整体平稳无新增待办".into() } else { format!("工作域有 {work_active} 项需关注") }); }
        if !doc.fyi.is_empty() { clauses.push(format!("{} 条团队/业务知情", doc.fyi.len())); }
        if !doc.radar.is_empty() { clauses.push(format!("{} 项风险与等待雷达", doc.radar.len())); }
        if !doc.horizon.is_empty() { clauses.push(format!("未来 {} 个关键日程节点", doc.horizon.len())); }
        if clauses.is_empty() && let Some(f) = doc.stats.filtered_noise.filter(|&n| n > 0) { clauses.push(format!("全线静默，已自动过滤 {f} 条噪音")); }
        doc.headline = clauses.join("；");
    }
    if doc.takeaways.is_empty() {
        let mut tk = Vec::new();
        if !work_domains.is_empty() && work_active == 0 {
            let names: Vec<_> = work_domains.iter().filter_map(|d| d.domain.as_deref()).map(|id| domain_brief_tag(reg, id)).collect();
            if !names.is_empty() { tk.push(format!("{} 保持低打扰运行，近期客户/协作事务均已由团队或个人即时闭环。", names.join(" / "))); }
        }
        if !doc.radar.is_empty() {
            let wait_n = doc.radar.iter().filter(|r| r.kind == "waiting_other").count();
            tk.push(format!("风险雷达关注 {} 项（跨日/逾期/系统 {} 项，等待对方推进 {} 项）。", doc.radar.len(), doc.radar.len() - wait_n, wait_n));
        }
        if let Some(h) = doc.horizon.first() { tk.push(format!("下一节点：{} {}（共 {} 个后续日程）。", h.date, h.title, doc.horizon.len())); }
        doc.takeaways = tk;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{briefs, testkit::root_with_domains};
    use serde_json::json;

    fn test_domains() -> Domains {
        Domains::parse(&json!({"domains": [
            {"id": "company", "label": "公司（Acme）", "short_label": "Acme", "brief_tag": "Acme", "aliases": ["acme", "公司"], "isolation": "strict", "work": true, "color": "#2563eb"},
            {"id": "side", "label": "副业（Demo）", "short_label": "Demo", "brief_tag": "Demo", "aliases": ["sidegig", "副业"], "isolation": "strict", "work": true, "color": "#059669"},
            {"id": "shop", "label": "Shop", "short_label": "Shop", "brief_tag": "Shop", "aliases": ["某电商"], "isolation": "strict", "work": true, "color": "#7c3aed"},
            {"id": "personal", "label": "个人", "short_label": "个人", "brief_tag": "个人", "aliases": ["private"], "is_default": true, "isolation": "normal", "work": false, "color": "#d97706"}
        ]})).unwrap()
    }

    #[test]
    fn structured_round_trip_preserves_triage_and_sources() {
        let reg = test_domains();
        let raw = json!({
            "kind": "daily", "title": "Zeno 每日简报 — 2026-12-06", "headline": "工作域整体清零，个人域聚焦周日看场地与搬家准备",
            "takeaways": ["工作域（Acme/Demo）本轮无新增待拍板事项", "个人域 1 项等待回复进展中，未来 20 天有 2 个关键日程"],
            "sources": [{"domain": "company", "label": "Acme 飞书", "status": "ok", "delta": "+0"}, {"label": "微信", "status": "ok", "delta": "+12"}],
            "fyi": [{"domain": "side", "topic": "客户充值失败已转交闭环", "summary": "小王已定位为微信内置浏览器兼容性问题", "owner": "小王", "chat": "示例内部技术支持", "time": "17:51", "outcome": "已闭环", "source_ids": ["wx3:901"]}],
            "radar": [{"domain": "personal", "kind": "waiting", "title": "李雷代付待回传金额", "detail": "14:27 已确认，仍待对方发来具体金额", "counterpart": "李雷", "badge": "等金额", "source_ids": ["wx3:902"]}],
            "horizon": [{"date": "2026-12-20", "domain": "personal", "title": "看房预约", "note": "小林同步日程", "source_ids": ["wx3:333"]}],
            "engineering": [{"domain": "company", "label": "Acme GitLab & 本地 29 仓", "status": "ok", "summary": "待办 MR 0 / 团队 Open 1", "metrics": [{"label": "待办 MR", "value": "0", "tone": "ok"}], "notes": ["本地 29 仓库无新提交"]}],
            "triage": [{"domain": "personal", "priority": "p1", "title": "确认周日看场地时间", "status_tag": "今日行程", "due": "2026-12-06", "background": "周日安排陪看场地与项目评估", "suggestion": "上午出发前确认地址", "source_label": "微信私聊 小林", "source_ids": ["wx3:111", "wx3:222"]}],
            "domains": [{"domain": "company", "status": "quiet", "metrics": [{"label": "飞书", "value": "+0", "tone": "ok"}]}, {"domain": "personal", "highlights": [{"kind": "new", "title": "看房日程", "due": "2026-12-20", "source_ids": ["wx3:333"]}]}],
            "ai_ready": [{"domain": "personal", "title": "尽调清单", "detail": "起草子元项目评估问题清单"}]
        });
        let doc = validate_and_normalize(&reg, &raw, "2026-12-06").unwrap();
        assert_eq!((doc.version, doc.triage[0].priority.as_str(), doc.stats.pending_triage, doc.stats.new_todos), (SCHEMA_VERSION, "P1", Some(1), Some(1)));
        assert_eq!((doc.takeaways.len(), doc.fyi.len(), doc.radar.len(), doc.horizon.len(), doc.engineering.len()), (2, 1, 1, 1, 1));
        let md = render_markdown(&doc, &reg, Locale::ZhCn);
        for exp in ["> 今日定调：工作域整体清零", "## 核心判断", "## 团队与业务知情（FYI）", "## 风险与等待雷达", "## 近期时间轴", "## 工程与代码脉搏", "## 【待确认】", "**`[个人 · P1]` 确认周日看场地时间（今日行程）**"] {
            assert!(md.contains(exp), "missing {exp}");
        }
        let root = root_with_domains(json!([{"id": "company", "label": "公司（Acme）", "short_label": "Acme", "brief_tag": "Acme", "aliases": ["acme"]}, {"id": "side", "label": "副业（Demo）", "short_label": "Demo", "brief_tag": "Demo"}, {"id": "personal", "label": "个人", "short_label": "个人", "brief_tag": "个人", "is_default": true}]));
        let parsed = briefs::parse(root.path(), &md, "2026-12-06").unwrap();
        assert_eq!((parsed.len(), &parsed[0]["domain"], &parsed[0]["priority"], &parsed[0]["source_ids"]), (1, &json!("personal"), &json!("P1"), &json!(["wx3:111", "wx3:222"])));
        let r = parse_legacy_markdown(&reg, &md, "2026-12-06", &parsed);
        assert_eq!((r.takeaways.len(), r.fyi.len(), r.radar.len(), r.horizon.len(), r.engineering.len()), (2, 1, 1, 1, 1));
        assert_eq!((r.fyi[0].topic.as_str(), r.radar[0].title.as_str(), r.horizon[0].date.as_str(), r.engineering[0].label.as_str()), ("客户充值失败已转交闭环", "李雷代付待回传金额", "2026-12-20", "Acme GitLab & 本地 29 仓"));
    }

    #[test]
    fn english_brief_renders_english_and_round_trips() {
        let reg = Domains::parse(&json!({"domains": [
            {"id": "work", "label": "Work", "brief_tag": "Work", "isolation": "strict", "work": true},
            {"id": "personal", "label": "Personal", "brief_tag": "Personal", "is_default": true}
        ]})).unwrap();
        let raw = json!({
            "lang": "en-US", "headline": "Work is quiet; one personal decision", "takeaways": ["Release window locked", "Landlord awaits a reply"],
            "sources": [{"domain": "work", "label": "Work GitLab", "status": "warn", "delta": "timeout"}],
            "fyi": [{"domain": "work", "topic": "Release notes sent", "owner": "Alice", "time": "17:51", "source_ids": ["om_9"]}],
            "radar": [{"domain": "personal", "kind": "waiting", "title": "Deposit amount from landlord", "source_ids": ["wx3:902"]}],
            "horizon": [{"date": "2026-12-20", "domain": "personal", "title": "Flat viewing", "source_ids": ["wx3:333"]}],
            "engineering": [{"domain": "work", "label": "Work GitLab", "summary": "MR 0 / Issue 1", "metrics": [{"label": "MR", "value": "0"}]}],
            "triage": [{"domain": "personal", "priority": "P1", "title": "Reply to landlord", "status_tag": "today", "due": "2026-12-06", "background": "Viewing on Sunday", "suggestion": "Confirm the address", "source_label": "WeChat DM", "source_ids": ["wx3:111"]}],
            "domains": [{"domain": "work", "status": "quiet"}, {"domain": "personal", "highlights": [{"kind": "new", "title": "Flat viewing", "due": "2026-12-20", "source_ids": ["wx3:333"]}], "filtered": {"count": 3, "groups": [{"chat": "Chit-chat", "count": 3, "reason": "small talk"}]}}],
            "ai_ready": [{"domain": "personal", "title": "Checklist", "detail": "Draft viewing questions"}]
        });
        let doc = validate_and_normalize(&reg, &raw, "2026-12-06").unwrap();
        assert_eq!((doc.lang.as_str(), doc.title.as_str(), doc.domains[0].summary.as_str()), ("en", "Zeno daily brief — 2026-12-06", "No new activity; todos are clear"));
        let md = render_markdown(&doc, &reg, doc_locale(&doc));
        for exp in [
            "> Headline: Work is quiet", "> Sources: Work GitLab `◐ Warning (timeout)`", "## Key takeaways", "## Needs decision (by urgency and risk)",
            "1. **`[Personal · P1]` Reply to landlord (today)**", "   - **Context**: Viewing on Sunday (`due:2026-12-06`)", "   - **Source**: WeChat DM (`wx3:111`)",
            "## Team & business FYI", "## Risk & waiting radar", "`[Personal · Ball in their court]`", "## Upcoming timeline", "## Engineering pulse",
            "## Work highlights", "## Personal highlights", "- **New todo**: Flat viewing", "- **Auto-filtered (3)**: `Chit-chat` ×3 (small talk)",
            "## AI can take over now", "**Checklist**: Draft viewing questions",
        ] { assert!(md.contains(exp), "missing {exp}\n{md}"); }
        assert!(!md.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || "（）：【】".contains(c)), "no CJK in an en brief:\n{md}");
        // Markdown route (legacy parser + queue) still understands the English brief.
        let root = root_with_domains(json!([{"id": "work", "label": "Work", "brief_tag": "Work"}, {"id": "personal", "label": "Personal", "brief_tag": "Personal", "is_default": true}]));
        let parsed = briefs::parse(root.path(), &md, "2026-12-06").unwrap();
        assert_eq!((parsed.len(), &parsed[0]["domain"], &parsed[0]["title"], &parsed[0]["source_ids"]), (1, &json!("personal"), &json!("Reply to landlord (today)"), &json!(["wx3:111"])));
        let r = parse_legacy_markdown(&reg, &md, "2026-12-06", &parsed);
        assert_eq!((r.headline.as_str(), r.takeaways.len(), r.fyi.len(), r.radar.len(), r.horizon.len(), r.engineering.len(), r.ai_ready.len()), ("Work is quiet; one personal decision", 2, 1, 1, 1, 1, 1));
        assert_eq!((r.triage[0].background.as_str(), r.triage[0].suggestion.as_str(), r.domains.iter().filter_map(|d| d.domain.as_deref()).collect::<Vec<_>>()), ("Viewing on Sunday", "Confirm the address", vec!["work", "personal"]));
    }

    #[test]
    fn merge_domain_preserves_other_domains_and_blocks_cross_domain() {
        let reg = test_domains();
        let norm = |v: Value| validate_and_normalize(&reg, &v, "2026-12-06").unwrap();
        let existing = norm(json!({
            "sources": [{"domain": "company", "label": "Acme 飞书", "status": "ok", "delta": "+0"}],
            "fyi": [{"domain": "company", "topic": "周会纪要已发送", "owner": "张三"}],
            "radar": [{"domain": "company", "kind": "waiting", "title": "法务审批反馈"}],
            "horizon": [{"date": "2026-12-10", "domain": "company", "title": "发版窗口"}],
            "engineering": [{"domain": "company", "label": "Acme GitLab", "status": "ok", "summary": "待办 MR 0"}],
            "triage": [{"domain": "company", "priority": "P1", "title": "公司事项", "source_ids": ["om_1"]}],
            "domains": [{"domain": "company", "status": "attention", "highlights": [{"kind": "new", "title": "公司任务"}]}]
        }));
        for (k, v) in [("triage", json!([{"domain": "company", "priority": "P0", "title": "越界"}])), ("fyi", json!([{"domain": "company", "topic": "越界 FYI"}])), ("radar", json!([{"domain": "company", "kind": "risk", "title": "越界 Radar"}])), ("horizon", json!([{"date": "2026-12-08", "domain": "company", "title": "越界 Horizon"}])), ("engineering", json!([{"domain": "company", "label": "越界 Repo"}]))] {
            let mut p = json!({"domains": [{"domain": "personal", "status": "quiet"}]});
            p[k] = v;
            assert!(merge_domain(existing.clone(), norm(p), "personal", &reg).is_err());
        }
        let valid = norm(json!({
            "sources": [{"label": "微信", "status": "ok", "delta": "+5"}], "fyi": [{"domain": "personal", "topic": "物业通知周六停水检修", "outcome": "已知悉"}],
            "radar": [{"domain": "personal", "kind": "waiting", "title": "等医院检查报告"}], "horizon": [{"date": "2026-12-09", "domain": "personal", "title": "牙科复诊"}],
            "triage": [{"domain": "personal", "priority": "P0", "title": "个人紧急", "source_ids": ["wx3:777"]}],
            "domains": [{"domain": "personal", "status": "attention", "highlights": [{"kind": "new", "title": "个人新事"}]}]
        }));
        let m = merge_domain(existing, valid, "personal", &reg).unwrap();
        assert_eq!((m.domains[0].domain.as_deref(), m.domains[1].domain.as_deref(), m.triage[0].title.as_str(), m.triage[1].title.as_str()), (Some("company"), Some("personal"), "个人紧急", "公司事项"));
        assert_eq!((m.fyi.len(), m.radar.len(), m.horizon.len(), m.engineering.len(), m.horizon[0].date.as_str(), m.horizon[1].date.as_str()), (2, 2, 2, 1, "2026-12-09", "2026-12-10"));
    }

    #[test]
    fn merge_domain_sources_and_headline_never_clobber_other_domains() {
        let reg = test_domains();
        let norm = |v: Value| validate_and_normalize(&reg, &v, "2026-12-06").unwrap();
        let existing = norm(json!({"headline": "全局定调", "takeaways": ["全局要点"], "sources": [{"domain": "company", "label": "微信", "status": "ok", "delta": "+1"}, {"label": "飞书", "status": "ok", "delta": "+2"}, {"domain": "personal", "label": "邮件", "status": "ok", "delta": "+3"}]}));
        let patch = norm(json!({"headline": "个人域定调", "takeaways": ["个人要点"], "sources": [{"label": "微信", "status": "ok", "delta": "+5"}, {"label": "飞书", "status": "ok", "delta": "+6"}, {"label": "邮件", "status": "ok", "delta": "+7"}], "domains": [{"domain": "personal", "status": "quiet"}]}));
        let m = merge_domain(existing, patch, "personal", &reg).unwrap();
        assert_eq!((m.headline.as_str(), m.takeaways.as_slice()), ("全局定调", &["全局要点".to_string()][..]));
        let find = |dom: Option<&str>, lbl: &str| m.sources.iter().find(|s| s.domain.as_deref() == dom && s.label == lbl).map(|s| s.delta.as_str());
        assert_eq!((find(Some("company"), "微信"), find(Some("personal"), "微信"), find(None, "飞书"), find(Some("personal"), "飞书"), find(Some("personal"), "邮件"), m.sources.len()), (Some("+1"), Some("+5"), None, Some("+6"), Some("+7"), 4));
        let rep = merge_domain(m.clone(), norm(json!({"sources": [{"label": "微信", "status": "ok", "delta": "+9"}]})), "personal", &reg).unwrap();
        assert_eq!(rep.sources.iter().map(|s| (s.domain.as_deref(), s.label.as_str())).collect::<Vec<_>>(), vec![(Some("company"), "微信"), (Some("personal"), "微信")]);
        assert_eq!(merge_domain(m, norm(json!({"domains": [{"domain": "personal", "status": "quiet"}]})), "personal", &reg).unwrap().sources.len(), 4);
        let filled = merge_domain(norm(json!({})), norm(json!({"headline": "个人域定调", "takeaways": ["个人要点"]})), "personal", &reg).unwrap();
        assert_eq!((filled.headline.as_str(), filled.takeaways.as_slice()), ("个人域定调", &["个人要点".to_string()][..]));
    }

    #[test]
    fn legacy_markdown_parser_extracts_sources_quiet_domains_and_collapsed_noise() {
        let reg = test_domains();
        let md = r#"# Zeno 每日简报 — 2026-12-05（晚间增量分拣）

> 生成时间：2026-12-05 23:49 (+09:00)
> 数据源状态：Acme 飞书 `● 正常 (新增 +0 / 窗口 0)` · Acme GitLab `● 正常 (API=ok / 待办 MR 0 · 团队近 30 天 Open 1 / Todo 0 / 本地 29 仓库无新增)` · Demo CNB `● 正常 (Open PR 15 / Open Issue 20)` · 副业飞书 `● 正常 (+0)` · Shop CNB `● 正常 (Open PR 0 / Open Issue 0 / 本地 1 仓库)` · 微信 `本地快照 ● 在线 (本轮 23:49 个人域增量 +81 条：小林 5→3 新增待办，其余 78 条已过滤/闭环)`

---

## 【待确认】（按紧急度与风险排序）

1. **`[个人 · P1]` 明日陪「小林」看场地（明日行程）**
   - **背景**：12-04 敲定周日安排（对应 `due:2026-12-06`）。
   - **来源**：微信私聊 `小林`（`wx3:1000000000000000001` / `wx3:1000000000000000002`）
   - **建议 & AI 预执行（只读）**：建议今晚确认出发时间。

---

## 公司（Acme）重点
- **飞书（`acme`）**：本轮无新增（`+0`）；当前待办保持清零。
- **GitLab & 本地仓库**：`● 正常`（内网 `10.0.0.8:8088` API 已恢复可达，`api_status=ok`，待办 MR 0 / 团队近 30 天 Open 1 / Todo 0；本地 29 仓库无新增提交），无新增待办。
- **微信（`Acme` 桶，今日 `+0`）**：无新消息。

## 副业（Demo）重点
- **CNB & 本地仓库**：`● 正常`（`api_status=ok`，Open PR 维持 **15** / Open Issue 维持 **20**，本地 10 仓库无新提交），本轮无新增或指派给你的变更。
- **飞书（`cli_0000example0000`）**：`● 正常`（`+0`），无新消息或待办。
- **微信（本轮增量 `+1` 条 → 自动过滤，0 新增待办；当前待办保持清零）**：
  - **本轮自动过滤（1 条）**：22:01 `Demo01 商务沟通群` 中 `赵六` 回复纯表情（`wx3:1000000000000000003`），无行动项已过滤。
  - **前序已转交闭环（9 条）**：17:51–18:07 `示例内部技术支持` 报单客户 `138****0000` 充值失败已由小王接手闭环（`wx3:1000000000000000004`–`wx3:1000000000000000005`）。

## 个人重点
- **微信（本轮 23:15–23:48 新增 `+81` 条 → 新增 3 条待办、0 归档待办，过滤 78 条）**：
  - **本轮新增待办（3 条，合并自 5 条）**：私聊 `小林` 发来看房日程：① 12-20 看房（`due:2026-12-20` · `wx3:571`）；② 12-25 签约（`due:2026-12-25` · `wx3:835`）。
  - **本轮自动过滤（76 条，含群聊与私聊）**：`老周（羽毛球群友）` 私聊 42 条（23:38–23:48 调侃、聚会，无行动项 · `wx3:581`–`wx3:878`）、`示例读书会` 19 条（23:18–23:41 讨论 · `wx3:110`–`wx3:249`）、`示例内测群（9.01）` 15 条（23:15–23:19 扫码闭环 · `wx3:252`–`wx3:217`）。
  - **前序自动过滤（11 条，22:56–23:09）**：`示例内测群（9.01）` 6 条（23:00–23:03 询问 · `wx3:176`–`wx3:171`）、`示例读书会` 5 条（22:56 文档 · `wx3:447`–`wx3:879`）。
  - **前序进展更新（1 条）**：`李雷` 代付待办（`due:2026-12-04`）已补充 14:27 你引用回复「好」（`wx3:460`），仍待对方回传金额。
  - **其余既有待办**：知识入库（`wx3:335`）；医院复诊（`due:2026-12-13` · `wx3:557`）。

## AI 可立即接手（只读 / 本地草稿）
- 点头后我可先为明日「示例投资项目评估」起草一页核心评估问题清单；
"#;
        let triage = vec![json!({"index": 1, "domain": "personal", "domain_tag": "个人", "priority": "P1", "title": "明日陪「小林」看场地（明日行程）", "bullets": ["**背景**：12-04 敲定周日安排（对应 `due:2026-12-06`）。", "**来源**：微信私聊 `小林`（`wx3:1000000000000000001` / `wx3:1000000000000000002`）", "**建议 & AI 预执行（只读）**：建议今晚确认出发时间。"], "source_ids": ["wx3:1000000000000000001", "wx3:1000000000000000002"]})];
        let p = parse_legacy_markdown(&reg, md, "2026-12-05", &triage);
        assert_eq!((p.sources.len(), p.sources[1].label.as_str(), p.sources[5].domain.as_deref()), (6, "Acme GitLab", None));
        assert!(!p.sources[1].detail.contains("API=ok") && !p.triage[0].source_label.contains("wx3:"));
        assert_eq!((p.triage.len(), p.triage[0].status_tag.as_str(), p.triage[0].due.as_str()), (1, "明日行程", "2026-12-06"));
        let (company, side, personal) = (&p.domains[0], &p.domains[1], &p.domains[2]);
        assert_eq!((company.domain.as_deref(), company.status.as_str(), company.highlights.is_empty()), (Some("company"), "quiet", true));
        assert!(!company.metrics.iter().any(|m| m.value.contains("10.0.0")));
        assert_eq!((side.highlights.len(), side.highlights[0].kind.as_str(), side.filtered.as_ref().unwrap().count), (1, "closed", 1));
        assert!(side.highlights[0].title.contains("138****0000") && !side.highlights[0].title.contains("wx3:"));
        assert_eq!((personal.status.as_str(), personal.highlights.iter().filter(|h| h.kind == "new").count(), personal.highlights.iter().filter(|h| h.kind == "open").count()), ("attention", 2, 2));
        assert!(personal.highlights.iter().find(|h| h.kind == "progress").unwrap().title.contains("14:27"));
        let filt = personal.filtered.as_ref().unwrap();
        assert_eq!((filt.count, filt.groups.len(), filt.groups.iter().find(|g| g.chat == "示例内测群（9.01）").unwrap().count), (87, 3, 21));
        assert!(!p.headline.is_empty() && !p.takeaways.is_empty() && !p.ai_ready.is_empty());
        assert!(p.fyi.iter().any(|f| f.domain.as_deref() == Some("side") && f.summary.contains("138****0000") && !f.summary.contains("wx3:")));
        assert!(p.radar.iter().any(|r| r.title.contains("李雷") || r.detail.contains("李雷")));
        let h_dates: Vec<&str> = p.horizon.iter().map(|h| h.date.as_str()).collect();
        for d in ["2026-12-06", "2026-12-13", "2026-12-20", "2026-12-25"] { assert!(h_dates.contains(&d)); }
        assert!(!h_dates.contains(&"2026-12-04") && !p.horizon.iter().any(|h| h.title.contains("138****0000") || h.title.contains("李雷")));
        assert!(p.engineering.len() >= 2 && !p.engineering.iter().any(|e| e.summary.contains("10.0.0.8") || e.summary.contains("API=ok")));
    }
}
