//! Domain-isolated Markdown todo storage, with stable IDs and cross-process atomic writes.
use crate::{config::Domains, files::Files, i18n::{Locale, tr}, util::{self, Lock, Result, clean, first, matches, replace, s, sha}};
use chrono::{DateTime, Duration, FixedOffset, Local, NaiveDate, Timelike};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::PathBuf};

pub const TASK: &str = r"^(\s*)- \[( |x|X)\]\s";
const HEADING: &str = r"^##\s+(.+)$";
const ID: &str = r"`?(?<![A-Za-z0-9_])id\s*[:：]\s*([A-Za-z0-9][A-Za-z0-9_.\-]*)`?";
pub const SOURCE: &str = r"(?<![A-Za-z0-9_])(wx3:[0-9]+|om_[0-9a-z]+|mail:[0-9a-f]{12}(?![0-9A-Za-z_]))";
const EXTERNAL_REF_TOKEN: &str = r"(?i)(?<![A-Za-z0-9_/:])(cnb:(?:pr|issue):[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*#[0-9]+|gitlab:mr:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*)?![0-9]+|gitlab:issue:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*)?#[0-9]+|gitlab:todo:[0-9]+|github:(?:pr|issue):[A-Za-z0-9_.\-]+/[A-Za-z0-9_.\-]+#[0-9]+|feishu:task:[A-Za-z0-9_\-]{4,128}|dingtalk:todo:[A-Za-z0-9_\-]{2,128}|commit:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*@)?[0-9a-fA-F]{7,40}|deploy:[A-Za-z0-9][A-Za-z0-9_.\-:/]{0,119})(?![A-Za-z0-9_])";
const EXTERNAL_REF_URL: &str = r"https?://[A-Za-z0-9\-._~:/?#@!$&*+,;=%]+";
/// (key, emoji, i18n key of the heading). Sections are matched by emoji only, so headings in any language (or
/// hand-edited ones) keep working; the localized title is used only when a file or missing heading is created.
const SECTIONS: [(&str, &str, &str); 4] = [
    ("triage", "🔴", "todo.h.triage"),
    ("active", "🟡", "todo.h.active"),
    ("later", "🟢", "todo.h.later"),
    ("done", "✅", "todo.h.done"),
];
/// `status:` token values (output contract, never translated). `awaiting_confirmation`: a full-auto task session
/// delivered and passed review; the owner confirms before the todo is marked done (design task-sessions.md §15).
const STATUS_VALUES: [&str; 2] = ["rejected", AWAITING_CONFIRMATION];
pub const AWAITING_CONFIRMATION: &str = "awaiting_confirmation";
/// `> 最后更新：` header line written by the template, in every spelling (refreshed in place, never translated).
const LAST_UPDATED: [&str; 2] = ["> 最后更新：", "> Last updated: "];
const WORK_ITEM_PREFIXES: &[&str] = &[
    "cnb:pr:", "cnb:issue:", "gitlab:mr:", "gitlab:issue:", "gitlab:todo:",
    "github:pr:", "github:issue:", "feishu:task:", "dingtalk:todo:",
];

fn token_dt(raw: &str) -> Option<(DateTime<FixedOffset>, bool)> {
    let m = first(r"^(\d{4}-\d{2}-\d{2})(?:(?:T|\s+)(\d{1,2}:\d{2}))?$", raw.trim())?;
    let timed = !m.groups[2].is_empty();
    let norm = if timed { format!("{}T{}", m.groups[1], m.groups[2]) } else { m.groups[1].clone() };
    let ts = crate::timestamps::parse(&json!(norm))?;
    Some((DateTime::parse_from_rfc3339(&ts.iso).ok()?, timed))
}

#[derive(Clone)]
struct Token { start: usize, end: usize, kind: String, value: String }

fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = vec![];
    for pattern in [
        r"`\s*(?<![A-Za-z0-9_])(due|snooze|status)\s*[:：]\s*([^`]+?)\s*`",
        r"(?<![A-Za-z0-9_])(due|snooze|status)\s*[:：]\s*(\d{4}-\d{2}-\d{2}(?:T\d{1,2}:\d{2})?|[A-Za-z_]+)(?![\w:])",
    ] {
        for m in matches(pattern, text) {
            if out.iter().any(|t| t.start <= m.start && m.start < t.end) { continue; }
            let (kind, value) = (m.groups[1].to_lowercase(), m.groups[2].trim().to_string());
            if (kind == "status" && STATUS_VALUES.iter().any(|v| value.eq_ignore_ascii_case(v))) || (kind != "status" && token_dt(&value).is_some()) {
                out.push(Token { start: m.start, end: m.end, kind, value });
            }
        }
    }
    out.sort_by_key(|t| t.start);
    out
}

fn remove_spans(text: &str, mut spans: Vec<(usize, usize)>) -> String {
    let mut out = text.to_string();
    spans.sort();
    for (a, b) in spans.into_iter().rev() { out.replace_range(a..b, ""); }
    out
}
fn strip_tokens(text: &str) -> String {
    replace(ID, &remove_spans(text, tokens(text).iter().map(|t| (t.start, t.end)).collect()), "")
}
fn set_token(text: &str, kind: &str, value: Option<&str>) -> String {
    let spans = tokens(text).iter().filter(|t| t.kind == kind)
        .map(|t| (t.start - usize::from(text[..t.start].ends_with(' ')), t.end)).collect();
    let out = remove_spans(text, spans);
    match value { Some(v) => format!("{} `{kind}:{v}`", out.trim_end()), None => out.trim_end().to_string() }
}

pub fn canonical_dt(raw: &Value, kind: &str) -> Result<String> {
    let raw = s(raw);
    let raw = raw.trim();
    if raw.is_empty() { return Err(format!("{kind} 不能为空字符串（传 null 以移除）")); }
    let parsed = token_dt(raw).or_else(|| {
        if raw.chars().all(|c| c.is_ascii_digit()) { return None; }
        let ts = crate::timestamps::parse(&json!(raw))?;
        Some((DateTime::from_timestamp_micros(ts.micros)?.with_timezone(&Local).fixed_offset(), true))
    });
    let (mut dt, mut timed) = parsed.ok_or_else(|| format!("{kind} 格式无效：{raw}（应为 YYYY-MM-DD 或 YYYY-MM-DDTHH:MM）"))?;
    if kind == "snooze" && !timed { dt = dt.with_hour(9).unwrap(); timed = true; }
    Ok(dt.format(if timed { "%Y-%m-%dT%H:%M" } else { "%Y-%m-%d" }).to_string())
}

fn normalize_id(body: &str) -> String {
    let mut text = strip_tokens(body);
    for p in [r"`?\[NEW\]`?", r"(?<![A-Za-z0-9])NEW(?![A-Za-z0-9])", r"\[P[0-3]\]", r"(?<![A-Za-z0-9])P[0-3](?![0-9A-Za-z])"] {
        text = replace(p, &text, " ");
    }
    clean(&replace(r"\[\s*\]", &text.replace('`', "").replace("**", ""), " "))
}
pub fn normalize_title(text: &str) -> String { normalize_id(&replace(r"`?\[[^\]]*·[^\]]*\]`?", text, " ")) }
fn display(body: &str) -> String {
    let mut text = strip_tokens(body);
    for p in [r"`\[NEW\](\[P[0-3]\])?`", r"`\[P[0-3]\]`", r"`P[0-3]`", r"\[NEW\]", r"^\s*\[P[0-3]\]"] { text = replace(p, &text, " "); }
    replace(r"\s{2,}", &replace(r"^\s*``\s*", &text, ""), " ").trim().into()
}
fn priority(body: &str) -> Option<String> {
    if let Some(lead) = first(r"^\s*(?:(?:`[^`]*`|\[[^\]]*\])\s*)+", body) {
        if let Some(m) = first(r"(?<![A-Za-z0-9])P([0-3])(?![0-9])", &lead.groups[0]) { return Some(format!("P{}", m.groups[1])); }
    }
    first(r"`\[?P([0-3])\]?`|\[P([0-3])\]", body).map(|m| format!("P{}", if m.groups[1].is_empty() { &m.groups[2] } else { &m.groups[1] }))
}
fn indent(line: &str) -> usize { line.len() - line.trim_start_matches([' ', '\t']).len() }
pub fn source_ids(text: &str) -> Vec<String> {
    let mut out = vec![];
    for m in matches(SOURCE, text) { if !out.contains(&m.groups[1]) { out.push(m.groups[1].clone()); } }
    out
}

fn all_digits(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) }
fn id_chars(s: &str, min: usize, max: usize) -> bool { (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) }
fn push_ci_unique(out: &mut Vec<String>, val: String) { if !out.iter().any(|e| e.eq_ignore_ascii_case(&val)) { out.push(val); } }
fn pr_or_issue(seg: &str) -> Option<&'static str> { match seg { "pulls" | "pull" => Some("pr"), "issues" | "issue" => Some("issue"), _ => None } }
fn clean_repo_path(raw: &str) -> Option<String> {
    let p = raw.trim().trim_matches('/');
    let p = p.strip_suffix(".git").unwrap_or(p).trim_matches('/');
    let ok = !p.is_empty() && p.split('/').all(|s| !s.is_empty() && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')));
    ok.then(|| p.to_string())
}

fn url_to_external_ref(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim().trim_end_matches(['.', ',', ';', ':', '!', '?']);
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") { return None; }
    let url = reqwest::Url::parse(trimmed).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = url.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    if host == "cnb.cool" || host.ends_with(".cnb.cool") {
        let dash = segs.iter().position(|&s| s == "-")?;
        let (kind, num) = (pr_or_issue(segs.get(dash + 1)?)?, segs.get(dash + 2).copied().filter(|n| all_digits(n))?);
        return (dash >= 1).then(|| clean_repo_path(&segs[..dash].join("/"))).flatten().map(|r| format!("cnb:{kind}:{r}#{num}"));
    }
    if host == "github.com" || host == "www.github.com" {
        let (kind, num) = (pr_or_issue(segs.get(2)?)?, segs.get(3).copied().filter(|n| all_digits(n))?);
        let repo = clean_repo_path(&format!("{}/{}", segs[0], segs[1]))?;
        return repo.contains('/').then(|| format!("github:{kind}:{repo}#{num}"));
    }
    for (seg, kind, sep, need_hint) in [("merge_requests", "mr", '!', false), ("issues", "issue", '#', true)] {
        if let Some(pos) = segs.iter().position(|&s| s == seg) {
            if pos >= 1 && (!need_hint || (pos >= 2 && segs[pos - 1] == "-") || host.contains("gitlab")) && segs.get(pos + 1).is_some_and(|n| all_digits(n)) {
                let end = if segs[pos - 1] == "-" { pos - 1 } else { pos };
                if end >= 1 { return Some(format!("gitlab:{kind}:{}{sep}{}", clean_repo_path(&segs[..end].join("/"))?, segs[pos + 1])); }
            }
        }
    }
    None
}

pub fn normalize_external_ref(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('`').trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) { return None; }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") { return url_to_external_ref(trimmed); }
    let trimmed = trimmed.trim_end_matches(['.', ',', ';', ':']);
    let m = first(EXTERNAL_REF_TOKEN, trimmed)?;
    if m.start != 0 || m.end != trimmed.len() { return None; }
    let (token, lower) = (&m.groups[1], m.groups[1].to_ascii_lowercase());
    for (prefix, sep, allow_empty, need_slash) in [
        ("cnb:pr:", '#', false, false), ("cnb:issue:", '#', false, false),
        ("github:pr:", '#', false, true), ("github:issue:", '#', false, true),
        ("gitlab:mr:", '!', true, false), ("gitlab:issue:", '#', true, false),
    ] {
        if lower.starts_with(prefix) {
            let (repo_raw, num) = token[prefix.len()..].rsplit_once(sep)?;
            if !all_digits(num) { return None; }
            if repo_raw.is_empty() { return allow_empty.then(|| format!("{prefix}{sep}{num}")); }
            let repo = clean_repo_path(repo_raw)?;
            return (!need_slash || repo.contains('/')).then(|| format!("{prefix}{repo}{sep}{num}"));
        }
    }
    if lower.starts_with("gitlab:todo:") {
        let id = &token["gitlab:todo:".len()..];
        return all_digits(id).then(|| format!("gitlab:todo:{id}"));
    }
    for (prefix, min) in [("feishu:task:", 4), ("dingtalk:todo:", 2)] {
        if lower.starts_with(prefix) {
            let id = &token[prefix.len()..];
            return id_chars(id, min, 128).then(|| format!("{prefix}{id}"));
        }
    }
    if lower.starts_with("commit:") {
        let rest = &token["commit:".len()..];
        let (repo, sha_raw) = match rest.rsplit_once('@') { Some((r, s)) => (Some(clean_repo_path(r)?), s), None => (None, rest) };
        let sha_l = sha_raw.to_ascii_lowercase();
        let ok = (7..=40).contains(&sha_l.len()) && sha_l.bytes().all(|b| b.is_ascii_hexdigit());
        return ok.then(|| repo.map_or_else(|| format!("commit:{sha_l}"), |r| format!("commit:{r}@{sha_l}")));
    }
    if lower.starts_with("deploy:") {
        let id = token["deploy:".len()..].trim_end_matches(['.', ',', ';', ':']);
        let ok = !id.is_empty() && id.len() <= 120 && id.as_bytes()[0].is_ascii_alphanumeric()
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b':' | b'/'));
        return ok.then(|| format!("deploy:{id}"));
    }
    None
}

pub fn external_refs(text: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = matches(EXTERNAL_REF_TOKEN, text).into_iter()
        .filter_map(|m| normalize_external_ref(&m.groups[1]).map(|n| (m.start, n)))
        .chain(matches(EXTERNAL_REF_URL, text).into_iter().filter_map(|m| url_to_external_ref(&m.groups[0]).map(|n| (m.start, n))))
        .collect();
    found.sort_by_key(|(pos, _)| *pos);
    let mut out = vec![];
    for (_, norm) in found { push_ci_unique(&mut out, norm); }
    out
}

pub fn is_work_item_ref(norm_ref: &str) -> bool {
    let l = norm_ref.to_ascii_lowercase();
    WORK_ITEM_PREFIXES.iter().any(|p| l.starts_with(p))
}
pub fn format_external_refs_child(refs: &[String]) -> Option<String> {
    (!refs.is_empty()).then(|| format!("关联：{}", refs.iter().map(|r| format!("`{r}`")).collect::<Vec<_>>().join(" · ")))
}
fn max_date_by<'a>(texts: impl Iterator<Item = &'a str>, pattern: &'static str) -> Option<NaiveDate> {
    texts.flat_map(|t| matches(pattern, t)).filter_map(|m| NaiveDate::parse_from_str(&m.groups[1], "%Y-%m-%d").ok()).max()
}
pub fn latest_date_in_todo(todo: &Todo) -> Option<NaiveDate> {
    max_date_by(todo.details.iter().map(String::as_str), r"(?:闭环|完成|重开)[（(](\d{4}-\d{2}-\d{2})[）)]")
        .or_else(|| max_date_by(std::iter::once(todo.raw.as_str()).chain(todo.details.iter().map(String::as_str)), r"(?<!\d)(\d{4}-\d{2}-\d{2})(?!\d)"))
}

#[derive(Serialize, Clone, Debug)]
pub struct Todo {
    pub id: String,
    pub domain: String,
    pub line: usize,
    pub end_line: usize,
    pub section: String,
    pub section_key: Option<&'static str>,
    pub done: bool,
    pub rejected: bool,
    /// `status:awaiting_confirmation`: delivered by an auto-started task session, waiting for the owner's confirmation.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub awaiting_confirmation: bool,
    pub priority: Option<String>,
    pub is_new: bool,
    pub text: String,
    pub raw: String,
    pub due: Option<String>,
    pub due_has_time: bool,
    pub snooze: Option<String>,
    pub snoozed: bool,
    pub overdue: bool,
    pub source_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub external_refs: Vec<String>,
    pub children: Vec<String>,
    pub details: Vec<String>,
}

pub fn parse(domain: &str, lines: &[String], now: DateTime<FixedOffset>) -> Vec<Todo> { parse_in(domain, lines, now, Locale::ZhCn) }

/// [`parse`] with tasks above the first heading reported under the localized "ungrouped" section name.
pub fn parse_in(domain: &str, lines: &[String], now: DateTime<FixedOffset>, locale: Locale) -> Vec<Todo> {
    let (mut out, mut section, mut section_key) = (vec![], tr(locale, "todo.ungrouped", &[]), None);
    for (i, line) in lines.iter().enumerate() {
        if let Some(h) = first(HEADING, line) {
            section = h.groups[1].trim().into();
            section_key = SECTIONS.iter().find(|(_, e, _)| section.starts_with(e)).map(|(k, _, _)| *k);
            continue;
        }
        let Some(task) = first(TASK, line) else { continue; };
        let mut end = i;
        for (j, next) in lines.iter().enumerate().skip(i + 1) {
            if next.trim().is_empty() { continue; }
            if indent(next) > indent(line) && first(HEADING, next).is_none() { end = j; } else { break; }
        }
        let child_lines: Vec<_> = lines[i + 1..=end].iter().filter(|s| !s.trim().is_empty()).collect();
        let body = &line[task.end..];
        let done = task.groups[2].eq_ignore_ascii_case("x");
        let meta: HashMap<_, _> = tokens(body).into_iter().map(|t| (t.kind, t.value)).collect();
        let due = meta.get("due").and_then(|s| token_dt(s));
        let snooze = meta.get("snooze").and_then(|s| token_dt(s)).map(|(d, t)| if t { d } else { d.with_hour(9).unwrap() });
        let explicit = first(ID, body).map(|m| m.groups[1].clone());
        let (mut sources, mut ext_refs) = (explicit.as_ref().map(|s| vec![format!("id:{s}")]).unwrap_or_default(), vec![]);
        for text in std::iter::once(body).chain(child_lines.iter().map(|s| s.as_str())) {
            for id in source_ids(text) { if !sources.contains(&id) { sources.push(id); } }
            for er in external_refs(text) { push_ci_unique(&mut ext_refs, er); }
        }
        let id = explicit.unwrap_or_else(|| sha(format!("{domain}|{}", sources.iter().find(|s| !s.starts_with("id:")).cloned().unwrap_or_else(|| normalize_id(body))), 10));
        let children: Vec<String> = child_lines.iter().map(|s| s.trim().into()).collect();
        let rejected = meta.get("status").is_some_and(|s| s.eq_ignore_ascii_case("rejected"));
        let awaiting_confirmation = !done && meta.get("status").is_some_and(|s| s.eq_ignore_ascii_case(AWAITING_CONFIRMATION));
        out.push(Todo {
            id, domain: domain.into(), line: i + 1, end_line: end + 1, section: section.clone(), section_key, done, rejected, awaiting_confirmation,
            priority: priority(body), is_new: body.contains("[NEW]"), text: display(body), raw: body.trim().into(),
            due: due.map(|(d, _)| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)), due_has_time: due.is_some_and(|(_, t)| t),
            snooze: snooze.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)), snoozed: snooze.is_some_and(|d| d > now),
            overdue: !done && due.is_some_and(|(d, t)| now >= if t { d } else { d + Duration::days(1) }),
            source_ids: sources, external_refs: ext_refs, details: children.clone(), children,
        });
    }
    let mut seen = HashMap::new();
    for item in &mut out {
        let count = seen.entry(item.id.clone()).or_insert(0usize);
        *count += 1;
        if *count > 1 { item.id = format!("{}-{count}", item.id); }
    }
    out
}

fn fail(code: &str, error: impl Into<String>, version: &str) -> Value { json!({"ok": false, "code": code, "error": error.into(), "version": version}) }
fn heading(lines: &[String], key: &str) -> Option<usize> {
    let emoji = SECTIONS.iter().find(|(k, _, _)| *k == key)?.1;
    lines.iter().position(|s| first(HEADING, s).is_some_and(|m| m.groups[1].trim().starts_with(emoji)))
}
fn ensure_section_heading(lines: &mut Vec<String>, key: &str, locale: Locale) -> Option<usize> {
    if let Some(h) = heading(lines, key) { return Some(h); }
    let rank = SECTIONS.iter().position(|(k, _, _)| *k == key)?;
    let title = tr(locale, SECTIONS[rank].2, &[]);
    let before = SECTIONS[rank + 1..].iter().filter_map(|(k, _, _)| heading(lines, k)).min();
    Some(if let Some(pos) = before {
        let pad = usize::from(pos > 0 && !lines[pos - 1].trim().is_empty());
        if pad == 1 { lines.insert(pos, String::new()); }
        lines.insert(pos + pad, title);
        lines.insert(pos + pad + 1, String::new());
        pos + pad
    } else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) { lines.push(String::new()); }
        lines.push(title);
        lines.len() - 1
    })
}
fn bigram_overlap_pct(a: &str, b: &str) -> i32 {
    let chars = |s: &str| strip_tokens(s).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<Vec<_>>();
    let (ca, cb) = (chars(a), chars(b));
    if ca.len() < 2 || cb.len() < 2 { return if !ca.is_empty() && ca == cb { 100 } else { 0 }; }
    let (sa, sb): (HashSet<_>, HashSet<_>) = (ca.windows(2).map(|w| (w[0], w[1])).collect(), cb.windows(2).map(|w| (w[0], w[1])).collect());
    let denom = sa.len().min(sb.len());
    if denom == 0 { 0 } else { ((sa.iter().filter(|g| sb.contains(g)).count() * 100) / denom) as i32 }
}
fn section_end(lines: &[String], h: usize) -> usize { (h + 1..lines.len()).find(|&i| lines[i].starts_with('#')).unwrap_or(lines.len()) }
fn insert(lines: &mut Vec<String>, h: usize, block: Vec<String>, at_top: bool) -> usize {
    for i in (h + 1..section_end(lines, h)).rev() {
        // Placeholder bullets: `- （无）` style (any indent, as before) or a top-level `- (none)` style line.
        if util::is_match(r"^\s*-\s*（[^）]*）\s*$", &lines[i]) || util::is_match(r"^-\s*\([^()]*\)\s*$", &lines[i]) { lines.remove(i); }
    }
    let pos = if at_top { h + 1 } else { (h + 1..section_end(lines, h)).rev().find(|&i| !lines[i].trim().is_empty()).map_or(h + 1, |i| i + 1) };
    lines.splice(pos..pos, block);
    pos
}

#[derive(Clone)]
pub struct Todos { pub root: PathBuf }
impl Todos {
    pub fn new(root: impl Into<PathBuf>) -> Self { Self { root: root.into() } }
    pub fn registry(&self) -> Result<Domains> { Domains::load(&self.root, &mut Files::default()).map_err(|e| e.to_string()) }
    pub fn resolve(&self, domain: &str) -> Result<String> { self.lookup(domain)?.ok_or_else(|| format!("unknown domain: {domain}")) }
    pub fn lookup(&self, domain: &str) -> Result<Option<String>> { Ok(self.registry()?.resolve(domain)) }
    pub fn path(&self, domain: &str) -> PathBuf { self.root.join("todos").join(format!("{domain}.md")) }
    pub fn version(&self, domain: &str) -> Result<String> { Ok(sha(util::read(&self.path(&self.resolve(domain)?))?, 16)) }
    fn locale(&self) -> Locale { crate::runtime::locale(&self.root) }
    fn parse_lines(&self, dom: &str, lines: &[String], now: DateTime<FixedOffset>) -> Vec<Todo> { parse_in(dom, lines, now, self.locale()) }
    pub fn list(&self, domain: &str, include_done: bool) -> Result<Vec<Todo>> {
        let dom = self.resolve(domain)?;
        let (lines, _) = self.read(&dom)?;
        Ok(self.parse_lines(&dom, &lines, Local::now().fixed_offset()).into_iter().filter(|v| include_done || !v.done).collect())
    }
    pub fn get(&self, domain: &str, id: &str) -> Result<Option<Todo>> { Ok(self.list(domain, true)?.into_iter().find(|i| i.id == id)) }
    pub fn find_sources(&self, domain: &str, ids: &[String]) -> Result<Option<Todo>> { self.find_best_source(domain, ids, "", "") }
    pub fn find_best_source(&self, domain: &str, ids: &[String], title: &str, extra_text: &str) -> Result<Option<Todo>> {
        if ids.is_empty() { return Ok(None); }
        let target_ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let list = self.list(domain, true)?;
        let mut freq: HashMap<&str, usize> = HashMap::new();
        for todo in &list {
            for sid in todo.source_ids.iter().map(String::as_str).collect::<HashSet<_>>() { *freq.entry(sid).or_insert(0) += 1; }
        }
        let target_due = first(r"(?i)due\s*[:：]\s*(\d{4}-\d{2}-\d{2})", extra_text)
            .or_else(|| first(r"(?i)due\s*[:：]\s*(\d{4}-\d{2}-\d{2})", title)).map(|m| m.groups[1].clone());
        let mut best: Option<(i32, usize)> = None;
        for (idx, todo) in list.iter().enumerate() {
            let hits: Vec<&str> = todo.source_ids.iter().map(String::as_str).collect::<HashSet<_>>().into_iter().filter(|sid| target_ids.contains(sid)).collect();
            if hits.is_empty() { continue; }
            let exclusive = hits.iter().filter(|&&sid| freq.get(sid).copied().unwrap_or(0) == 1).count() as i32;
            let mut score = exclusive * 1000 + hits.len() as i32 * 100;
            if let (Some(want), Some(td)) = (target_due.as_deref(), todo.due.as_deref().and_then(|d| d.get(..10))) { score += if td == want { 250 } else { -150 }; }
            if !title.trim().is_empty() { score += bigram_overlap_pct(title, &todo.text); }
            if !todo.done && !todo.rejected { score += 5; }
            if best.is_none_or(|(bs, _)| score > bs) { best = Some((score, idx)); }
        }
        Ok(best.map(|(_, idx)| list.into_iter().nth(idx).unwrap()))
    }
    fn read(&self, domain: &str) -> Result<(Vec<String>, String)> {
        let data = util::read(&self.path(domain))?;
        Ok((util::lines(&String::from_utf8_lossy(&data)), sha(data, 16)))
    }
    fn write(&self, domain: &str, lines: &mut [String]) -> Result<String> {
        for line in lines.iter_mut().take(10) {
            if let Some(prefix) = LAST_UPDATED.iter().find(|p| line.starts_with(**p)) { *line = format!("{prefix}{}", Local::now().format("%Y-%m-%d %H:%M")); break; }
        }
        let data = format!("{}\n", lines.join("\n"));
        util::atomic_write(&self.path(domain), data.as_bytes())?;
        Ok(sha(data, 16))
    }
    fn mutate_locked<T>(&self, dom: &str, create: bool, f: impl FnOnce(&mut Vec<String>, &str) -> Result<T>) -> Result<T> {
        let _lock = Lock::acquire(&self.root, &format!("todos-{dom}.lock"))?;
        if create && !self.path(dom).exists() { util::atomic_write(&self.path(dom), self.template(dom)?.as_bytes())?; }
        let (mut lines, version) = self.read(dom)?;
        f(&mut lines, &version)
    }
    pub fn template(&self, domain: &str) -> Result<String> {
        let reg = self.registry()?;
        let label = reg.domains.iter().find(|d| d.id == domain).map(|d| d.label.clone()).unwrap_or_else(|| domain.into());
        let l = self.locale();
        let args = [("label", label.as_str()), ("domain", domain)];
        let sections: Vec<String> = SECTIONS.iter().map(|(_, _, k)| tr(l, k, &[])).collect();
        Ok(format!("{}\n\n{}\n{}{}\n\n{}\n", tr(l, "todo.file_title", &args), tr(l, "todo.file_scope", &args),
            LAST_UPDATED[usize::from(l == Locale::En)], Local::now().format("%Y-%m-%d %H:%M"), sections.join("\n\n")))
    }
    fn apply_update_locked(&self, dom: &str, lines: &mut Vec<String>, item: &Todo, changes: &Value, version: &str) -> Result<Value> {
        let mut edits = vec![];
        for key in ["due", "snooze"] {
            if let Some(v) = changes.get(key) {
                let value = if v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()) { None }
                else { match canonical_dt(v, key) { Ok(v) => Some(v), Err(e) => return Ok(fail("invalid", e, version)) } };
                edits.push((key, value));
            }
        }
        let move_to = changes.get("move_to_section").and_then(Value::as_str);
        if let Some(key) = move_to { if !SECTIONS.iter().any(|(k, _, _)| *k == key) { return Ok(fail("invalid", format!("unknown section: {key}"), version)); } }
        let mut append_children: Vec<String> = changes.get("append_children").and_then(Value::as_array)
            .into_iter().flatten().map(|r| clean(&s(r))).filter(|c| !c.is_empty()).collect();
        let mut add_ext_refs: Vec<String> = vec![];
        if let Some(arr) = changes.get("add_external_refs").and_then(Value::as_array) {
            for raw in arr {
                let raw_s = s(raw);
                let Some(norm) = normalize_external_ref(&raw_s) else { return Ok(fail("invalid", format!("invalid external_ref: {}", raw_s.trim()), version)); };
                let exists = item.external_refs.iter().chain(&add_ext_refs).any(|e| e.eq_ignore_ascii_case(&norm))
                    || append_children.iter().flat_map(|c| external_refs(c)).any(|e| e.eq_ignore_ascii_case(&norm));
                if !exists { add_ext_refs.push(norm); }
            }
        }
        if let Some(line) = format_external_refs_child(&add_ext_refs) { append_children.push(line); }
        let idx = item.line - 1;
        let task = first(TASK, &lines[idx]).unwrap();
        let (mut body, mut mark) = (lines[idx][task.end..].to_string(), task.groups[2].clone());
        let done = if changes["toggle"] == true { Some(!item.done) } else { changes["done"].as_bool() };
        let rejected = changes["rejected"].as_bool();
        let awaiting = changes["awaiting_confirmation"].as_bool();
        if edits.is_empty() && done.is_none() && rejected.is_none() && awaiting.is_none() && move_to.is_none() && append_children.is_empty() {
            return Ok(json!({"ok": true, "todo": item, "version": version}));
        }
        if done == Some(true) || rejected == Some(true) { mark = "x".into(); } else if done == Some(false) { mark = " ".into(); }
        for (key, value) in edits { body = set_token(&body, key, value.as_deref()); }
        if rejected == Some(true) { body = set_token(&body, "status", Some("rejected")); }
        else if item.rejected && (rejected == Some(false) || (done == Some(false) && rejected.is_none())) { body = set_token(&body, "status", None); }
        // Awaiting confirmation only marks an open todo: closing it (or an explicit `false`) clears the marker.
        else if awaiting == Some(true) && !item.rejected && done != Some(true) && !(item.done && done.is_none()) { body = set_token(&body, "status", Some(AWAITING_CONFIRMATION)); }
        else if item.awaiting_confirmation && (awaiting == Some(false) || done == Some(true)) { body = set_token(&body, "status", None); }
        if !append_children.is_empty() && append_children.iter().any(|c| !source_ids(c).is_empty()) && first(ID, &body).is_none() && item.source_ids.iter().all(|sid| sid.starts_with("id:")) {
            body = format!("{} `id:{}`", body.trim_end(), item.id);
        }
        lines[idx] = format!("{}- [{mark}] {}", task.groups[1], body.trim_start());
        if !append_children.is_empty() {
            let insert_at = item.end_line.min(lines.len());
            lines.splice(insert_at..insert_at, append_children.iter().map(|c| format!("{}  - {c}", task.groups[1])));
        }
        if let Some(key) = move_to.filter(|&k| item.section_key != Some(k)) {
            if ensure_section_heading(lines, key, self.locale()).is_none() { return Ok(fail("invalid", format!("section heading not found: {key}"), version)); }
            let (cur_idx, cur_end) = self.parse_lines(dom, lines, Local::now().fixed_offset()).into_iter().find(|i| i.id == item.id).map_or((idx, item.end_line), |c| (c.line - 1, c.end_line));
            let mut block: Vec<_> = lines.drain(cur_idx..cur_end).collect();
            let base = indent(&block[0]);
            if base > 0 { for b in &mut block { *b = if indent(b) >= base { b[base..].into() } else { b.trim_start().into() }; } }
            let h = heading(lines, key).unwrap();
            insert(lines, h, block, key == "done");
        }
        let version = self.write(dom, lines)?;
        let todo = self.parse_lines(dom, lines, Local::now().fixed_offset()).into_iter().find(|i| i.id == item.id);
        Ok(json!({"ok": true, "todo": todo, "version": version}))
    }
    pub fn update(&self, domain: &str, id: &str, changes: &Value) -> Result<Value> {
        let Some(dom) = self.lookup(domain)? else { return Ok(fail("invalid", format!("unknown domain: {domain}"), "")); };
        self.mutate_locked(&dom, false, |lines, version| {
            let expected = s(&changes["version"]);
            if !expected.is_empty() && expected != version { return Ok(fail("conflict", "待办文件已被其他进程修改，请刷新后重试", version)); }
            let Some(item) = self.parse_lines(&dom, lines, Local::now().fixed_offset()).into_iter().find(|i| i.id == id) else {
                return Ok(fail("not_found", format!("todo id not found: {id}"), version));
            };
            self.apply_update_locked(&dom, lines, &item, changes, version)
        })
    }
    pub fn add(&self, domain: &str, section: &str, priority: &str, text: &str, options: &Value) -> Result<Value> {
        let Some(dom) = self.lookup(domain)? else { return Ok(fail("invalid", "invalid todo domain", "")); };
        let text = clean(text);
        if text.is_empty() { return Ok(fail("invalid", "empty text", "")); }
        if !SECTIONS.iter().any(|(k, _, _)| *k == section) { return Ok(fail("invalid", format!("unknown section: {section}"), "")); }
        let prio = priority.trim().to_uppercase();
        let tag = match prio.as_str() { "" => "`[NEW]` ".to_string(), "P0" | "P1" | "P2" | "P3" => format!("`[NEW][{prio}]` "), _ => return Ok(fail("invalid", format!("unknown priority: {prio}"), "")) };
        let mut main = format!("- [ ] {tag}{text}");
        if !s(&options["due"]).is_empty() {
            match canonical_dt(&options["due"], "due") { Ok(v) => main = set_token(&main, "due", Some(&v)), Err(e) => return Ok(fail("invalid", e, "")) }
        }
        let mut block = vec![main];
        if let Some(children) = options["children"].as_array() {
            block.extend(children.iter().map(|c| clean(&s(c))).filter(|c| !c.is_empty()).map(|c| format!("  - {c}")));
        }
        self.mutate_locked(&dom, true, |lines, version| {
            let dedupe = s(&options["dedupe_id"]);
            if !dedupe.is_empty() && lines.join("\n").contains(&format!("`{dedupe}`")) {
                let todo = self.parse_lines(&dom, lines, Local::now().fixed_offset()).into_iter().find(|i| i.source_ids.contains(&dedupe));
                return Ok(json!({"ok": true, "already_exists": true, "todo": todo, "version": version}));
            }
            if dedupe.is_empty() {
                let work_refs: Vec<String> = options.get("dedupe_refs").and_then(Value::as_array).into_iter().flatten()
                    .filter_map(|v| normalize_external_ref(&s(v))).filter(|r| is_work_item_ref(r)).collect();
                if !work_refs.is_empty() {
                    if let Some(existing) = self.parse_lines(&dom, lines, Local::now().fixed_offset()).into_iter().find(|t| !t.done && !t.rejected && t.external_refs.iter().any(|er| work_refs.iter().any(|wr| wr.eq_ignore_ascii_case(er)))) {
                        return Ok(json!({"ok": true, "already_exists": true, "todo": existing, "version": version}));
                    }
                }
            }
            let pos = if let Some(h) = ensure_section_heading(lines, section, self.locale()).or_else(|| heading(lines, "triage")) { insert(lines, h, block, true) }
            else { let p = lines.len(); lines.extend(block); p };
            let version = self.write(&dom, lines)?;
            let todo = self.parse_lines(&dom, lines, Local::now().fixed_offset()).into_iter().find(|i| i.line == pos + 1);
            Ok(json!({"ok": true, "already_exists": false, "line": pos + 1, "todo": todo, "version": version}))
        })
    }
    pub fn complete_match(&self, domain: &str, text: &str, line: Option<usize>) -> Result<Value> { self.complete_match_with(domain, text, line, &json!({})) }
    pub fn complete_match_with(&self, domain: &str, text: &str, line: Option<usize>, extra_changes: &Value) -> Result<Value> {
        let Some(dom) = self.lookup(domain)? else { return Ok(fail("invalid", "invalid todo domain", "")); };
        if text.trim().is_empty() { return Ok(fail("invalid", "match_text 必填：需提供目标待办中的关键字，用于在勾选前校验目标行", "")); }
        self.mutate_locked(&dom, false, |lines, version| {
            let needle = text.trim().to_lowercase();
            let target = if let Some(line) = line.filter(|l| *l > 0) {
                if line > lines.len() { return Ok(fail("invalid", format!("line {line} 超出范围（文件共 {} 行）", lines.len()), version)); }
                let (cand, preview) = (&lines[line - 1], lines[line - 1].chars().take(120).collect::<String>());
                if first(TASK, cand).is_none_or(|m| m.groups[2] != " ") { return Ok(fail("invalid", format!("line {line} 不是未完成待办行：{preview}"), version)); }
                if !cand.to_lowercase().contains(&needle) { return Ok(fail("invalid", format!("line {line} 不包含 match_text，拒绝勾选（行号可能已变化，请重新 zeno_get_todos）：{preview}"), version)); }
                line - 1
            } else {
                let hits: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| first(TASK, l).is_some_and(|m| m.groups[2] == " ") && l.to_lowercase().contains(&needle)).map(|(i, _)| i).collect();
                if hits.len() > 1 {
                    let mut v = fail("invalid", "match_text 命中多条未完成待办，请同时提供 line/id 或更精确的 match_text", version);
                    v["candidates"] = json!(hits.iter().take(10).map(|i| json!({"line": i + 1, "text": lines[*i].chars().take(160).collect::<String>()})).collect::<Vec<_>>());
                    return Ok(v);
                }
                let Some(&i) = hits.first() else { return Ok(fail("not_found", "未找到匹配的未完成待办行（请提供正确的 match_text，可选 line）", version)); };
                i
            };
            let Some(item) = self.parse_lines(&dom, lines, Local::now().fixed_offset()).into_iter().find(|i| i.line == target + 1) else {
                return Ok(fail("not_found", "未找到匹配的待办记录", version));
            };
            let mut changes = if extra_changes.is_object() { extra_changes.clone() } else { json!({}) };
            changes["done"] = json!(true);
            let updated = self.apply_update_locked(&dom, lines, &item, &changes, version)?;
            if updated["ok"] != true { return Ok(updated); }
            let new_line = updated["todo"]["line"].as_u64().unwrap_or((target + 1) as u64) as usize;
            let updated_line = lines.get(new_line.saturating_sub(1)).cloned().unwrap_or_default();
            Ok(json!({"ok": true, "domain": dom, "line": new_line, "updated_line": updated_line, "todo": updated["todo"], "version": updated["version"]}))
        })
    }
    pub fn archive_old_completed(&self, domain: &str, keep_days: i64, now: DateTime<FixedOffset>) -> Result<usize> {
        let Some(dom) = self.lookup(domain)? else { return Ok(0); };
        self.mutate_locked(&dom, false, |lines, _| {
            if lines.is_empty() { return Ok(0); }
            let cutoff = now.date_naive() - Duration::days(keep_days.max(1));
            let mut to_archive = vec![];
            for item in self.parse_lines(&dom, lines, now) {
                if item.section_key != Some("done") || (!item.done && !item.rejected) { continue; }
                let (start, end) = (item.line.saturating_sub(1), item.end_line.saturating_sub(1).min(lines.len().saturating_sub(1)));
                if start > end || start >= lines.len() { continue; }
                let block = lines[start..=end].to_vec();
                if let Some(d) = max_date_by(block.iter().map(String::as_str), r"(?<!\d)(\d{4}-\d{2}-\d{2})(?!\d)").filter(|d| *d < cutoff) {
                    to_archive.push((start, end, d.format("%Y-%m").to_string(), block));
                }
            }
            if to_archive.is_empty() { return Ok(0); }
            let mut by_month: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (_, _, ym, block) in &to_archive { by_month.entry(ym.clone()).or_default().extend(block.iter().cloned()); }
            for (ym, block_lines) in by_month {
                let arch_path = self.root.join("todos/archive").join(format!("{dom}-{ym}.md"));
                let mut existing = if arch_path.is_file() { util::read_text(&arch_path)? } else { format!("{}\n\n", tr(self.locale(), "todo.archive_title", &[("domain", dom.as_str()), ("month", ym.as_str())])) };
                if !existing.ends_with('\n') { existing.push('\n'); }
                existing.push_str(&block_lines.join("\n"));
                existing.push('\n');
                util::atomic_write(&arch_path, existing.as_bytes())?;
            }
            let count = to_archive.len();
            for (start, end, _, _) in to_archive.into_iter().rev() { lines.drain(start..=end); }
            self.write(&dom, lines)?;
            Ok(count)
        })
    }
    fn decision_doc(&self) -> Result<Value> {
        let path = self.root.join("state/decisions.json");
        match util::read_json_opt(&path)? {
            None => Ok(json!({})),
            Some(doc) if doc.is_object() => Ok(doc),
            Some(_) => Err(format!("{}: 顶层必须是 JSON 对象", path.display())),
        }
    }
    pub fn decision_history(&self) -> Result<Value> { self.decision_doc() }
    pub fn decisions(&self, date: &str) -> Result<Value> { Ok(self.decision_doc()?.get(date).filter(|v| v.is_object()).cloned().unwrap_or(json!({}))) }
    pub fn record_decision(&self, date: &str, key: &str, decision: &str, title: &str, domain: Option<&str>, todo_id: Option<&str>) -> Result<Value> {
        if !["approved", "rejected", "later"].contains(&decision) { return Err(format!("invalid decision: {decision}")); }
        let domain = domain.map(|d| self.resolve(d)).transpose()?;
        let rec = json!({"decision": decision, "at": Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false), "title": title, "domain": domain, "todo_id": todo_id});
        let _lock = Lock::acquire(&self.root, "decisions.lock")?;
        let path = self.root.join("state/decisions.json");
        let mut doc = self.decision_doc()?;
        if !doc[date].is_object() { doc[date] = json!({}); }
        doc[date][key] = rec.clone();
        let mut keys: Vec<_> = doc.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        for old in keys.iter().take(keys.len().saturating_sub(30)) { doc.as_object_mut().unwrap().remove(old); }
        util::write_json(&path, &doc)?;
        Ok(rec)
    }
}

pub fn resolve_decision_from_doc(doc: &Value, date: &str, key: &str, domain: Option<&str>, matched: Option<&Todo>) -> Value {
    let dom_ok = |rec: &Value| rec.is_object() && match (domain, rec["domain"].as_str()) { (Some(d), Some(rd)) => d == rd, _ => true };
    let key_ok = |rec: &Value| dom_ok(rec) && match (matched, rec["todo_id"].as_str().filter(|s| !s.is_empty())) { (Some(t), Some(rt)) => rt == t.id, _ => true };
    let legacy_key = key.split_once("|t:").map(|(id, _)| id);
    let legacy_ok = |rec: &Value| dom_ok(rec) && rec["todo_id"].as_str().filter(|s| !s.is_empty()).is_none_or(|rt| matched.is_some_and(|t| t.id == rt));
    let by_todo = |map: &serde_json::Map<String, Value>, extra: &dyn Fn(&Value) -> bool| -> Option<Value> {
        let todo = matched?;
        map.values().find(|v| dom_ok(v) && v["todo_id"].as_str() == Some(todo.id.as_str()) && extra(v)).cloned()
    };
    if let Some(day) = doc.get(date).and_then(Value::as_object) {
        if let Some(rec) = day.get(key).filter(|v| key_ok(v)).cloned()
            .or_else(|| by_todo(day, &|_| true))
            .or_else(|| legacy_key.and_then(|k| day.get(k)).filter(|v| legacy_ok(v)).cloned())
        { return rec; }
    }
    let Some(obj) = doc.as_object() else { return Value::Null; };
    let mut earlier: Vec<&str> = obj.keys().map(String::as_str).filter(|d| *d < date).collect();
    earlier.sort_unstable();
    let can_inherit = |rec: &Value| match rec["decision"].as_str() {
        Some("approved") => !matched.is_some_and(|t| t.rejected),
        Some("rejected") => !matched.is_some_and(|t| !t.done && !t.rejected),
        _ => false,
    };
    for d in earlier.into_iter().rev() {
        let Some(day) = obj.get(d).and_then(Value::as_object) else { continue; };
        if let Some(mut rec) = by_todo(day, &can_inherit)
            .or_else(|| day.get(key).filter(|v| key_ok(v) && can_inherit(v)).cloned())
            .or_else(|| legacy_key.and_then(|k| day.get(k)).filter(|v| legacy_ok(v) && can_inherit(v)).cloned())
        { rec["inherited_from"] = json!(d); return rec; }
    }
    Value::Null
}

pub fn decision_key(item: &Value) -> String {
    let mut parts = vec![s(&item["title"]), s(&item["text"])];
    for key in ["bullets", "children"] { if let Some(a) = item[key].as_array() { parts.extend(a.iter().map(s)); } }
    for p in parts { if let Some(m) = first(SOURCE, &p) { return m.groups[1].clone(); } }
    format!("t:{}", sha(normalize_title(&s(&item["title"])), 10))
}

pub fn decision_keys(items: &[Value]) -> Vec<String> {
    let base: Vec<String> = items.iter().map(decision_key).collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for k in &base { *counts.entry(k.as_str()).or_default() += 1; }
    base.iter().zip(items).map(|(k, item)| {
        if !k.starts_with("t:") && counts.get(k.as_str()).copied().unwrap_or(0) > 1 {
            format!("{k}|t:{}", sha(normalize_title(&s(&item["title"])), 10))
        } else { k.clone() }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> DateTime<FixedOffset> { token_dt(s).unwrap().0 }

    #[test]
    fn mail_source_ids_are_recognized_exactly() {
        assert_eq!(source_ids("来源：邮件 · `报价` · `mail:0123456789ab` · `wx3:1`"), ["mail:0123456789ab", "wx3:1"]);
        assert!(source_ids("mail:0123456789abc gmail:0123456789ab mail:0123ABCD89ab mail:short").is_empty());
        assert_eq!(decision_key(&json!({"title": "x", "bullets": ["`mail:0123456789ab`"]})), "mail:0123456789ab");
    }

    #[test]
    fn decision_keys_and_lookup_rules() {
        let items = vec![
            json!({"title":"周六看场地","bullets":["来源：`wx3:111`"]}),
            json!({"title":"周日试菜","bullets":["来源：`wx3:111`"]}),
            json!({"title":"独立事项","bullets":["来源：`wx3:222`"]}),
            json!({"title":"无来源事项","bullets":[]}),
        ];
        let keys = decision_keys(&items);
        let rev = decision_keys(&items.iter().rev().cloned().collect::<Vec<_>>());
        assert!(keys[2] == "wx3:222" && keys[3].starts_with("t:") && keys[0].starts_with("wx3:111|t:") && keys[1].starts_with("wx3:111|t:") && keys[0] != keys[1]);
        assert_eq!((&rev[3], &rev[2]), (&keys[0], &keys[1]));

        let doc = json!({"2026-12-06":{"wx3:1":{"decision":"approved","domain":"personal","todo_id":"aaa"}}});
        assert_eq!(resolve_decision_from_doc(&doc, "2026-12-06", "wx3:1", Some("personal"), None)["decision"], "approved");
        assert!(resolve_decision_from_doc(&doc, "2026-12-06", "wx3:1", Some("company"), None).is_null());

        let todo = parse("personal", &util::lines("# P\n- [ ] 周六看场地 `wx3:111`\n"), dt("2026-12-06 12:00")).remove(0);
        let r = |d: &Value, dom: &str| resolve_decision_from_doc(d, "2026-12-06", "wx3:111|t:abcdef0123", Some(dom), Some(&todo));
        let leg = json!({"2026-12-06":{"wx3:111":{"decision":"later","domain":"personal","todo_id":null}}});
        assert!(r(&leg, "personal")["decision"] == "later" && r(&leg, "company").is_null());
        assert!(r(&json!({"2026-12-06":{"wx3:111":{"decision":"later","domain":"personal","todo_id":"zzz"}}}), "personal").is_null());
        assert_eq!(r(&json!({"2026-12-06":{"wx3:111":{"decision":"later","domain":"personal","todo_id":todo.id}}}), "personal")["decision"], "later");
        let inh = r(&json!({"2026-12-04":{"wx3:111":{"decision":"approved"}}}), "personal");
        assert_eq!((&inh["decision"], &inh["inherited_from"]), (&json!("approved"), &json!("2026-12-04")));
        assert!(resolve_decision_from_doc(&leg, "2026-12-06", "wx3:9", Some("personal"), None).is_null());
    }

    #[test]
    fn parse_markdown_ids_tokens_sections_and_flags() {
        let now = dt("2026-12-04 12:00");
        let md = concat!(
            "# 公司待办（Globex）\n\n> 最后更新：2026-12-01 00:00\n\n",
            "## 🔴 待确认（Triage — 由 Zeno 自动采集，等你点头）\n",
            "- [ ] `[NEW][P1]` **回复王五**：提供原图。\n  - 来源：飞书群（`om_abc123`）\n  - AI 预协助：检索素材\n",
            "- [ ] `[P2]` **无来源事项** due：2026-12-03\n- [ ] `[P2]` **无来源事项二** `due: 2026-12-10 14:30`\n",
            "- [ ] `[P2]` **重复标题**\n- [ ] `[P2]` **重复标题**\n- [ ] `[P3]` **显式 id** `id:my-slug` `snooze：2026-12-05`\n\n",
            "## 🟡 进行中 / 今日重点\n- （确认上方待办后移入此处）\n- [ ] `[P2]` **部署测试环境**\n\n## 🟢 后续排期\n- （暂无）\n\n## ✅ 近期已完成\n- [x] `P0` **已完成** `status:rejected`\n"
        );
        let it = parse("company", &util::lines(md), now);
        assert_eq!(it.len(), 8);
        assert_eq!((it[0].id.as_str(), it[0].line, it[0].end_line, it[0].section_key, it[0].priority.as_deref(), it[0].is_new, it[0].children.len()), ("085b690504", 6, 8, Some("triage"), Some("P1"), true, 2));
        assert_eq!((it[0].text.as_str(), it[0].source_ids.as_slice()), ("**回复王五**：提供原图。", &["om_abc123".to_string()][..]));
        assert_eq!((it[1].id.as_str(), &it[1].due.as_deref().unwrap()[..19], it[1].due_has_time, it[1].overdue), ("7acca3557c", "2026-12-03T00:00:00", false, true));
        assert_eq!((it[2].id.as_str(), &it[2].due.as_deref().unwrap()[..19], it[2].due_has_time, it[2].overdue), ("479bd6973a", "2026-12-10T14:30:00", true, false));
        assert_eq!((it[3].id.as_str(), it[4].id.as_str()), ("64482040ba", "64482040ba-2"));
        assert_eq!((it[5].id.as_str(), &it[5].snooze.as_deref().unwrap()[..19], it[5].snoozed, it[5].source_ids.as_slice()), ("my-slug", "2026-12-05T09:00:00", true, &["id:my-slug".to_string()][..]));
        assert_eq!((it[6].section_key, it[6].children.is_empty(), it[7].id.as_str(), it[7].section_key, it[7].done, it[7].rejected, it[7].priority.as_deref()), (Some("active"), true, "f43fe12ec0", Some("done"), true, true, Some("P0")));
        assert_eq!(parse("personal", &util::lines("## 🔴 待确认\n- [ ] `[NEW][P1]` **转账**\n  - 来源：`wx3:1000000000000000001`\n"), now)[0].id, "fd166a38ac");
    }

    #[test]
    fn mutations_conflicts_spacing_errors_and_concurrency() {
        let dir = util::test_root();
        let todos = Todos::new(dir.path());
        for (dom, sec, prio) in [("personal", "next", "P1"), ("personal", "triage", "P9"), ("unknown", "triage", "P1")] {
            assert_eq!(todos.add(dom, sec, prio, "x", &json!({})).unwrap()["code"], "invalid");
        }
        assert!(!todos.path("personal").exists());
        assert_eq!(todos.add("personal", "later", "", "later item", &json!({})).unwrap()["todo"]["section_key"], "later");

        let first = todos.add("personal", "triage", "P1", "**Task** due：2026-12-03", &json!({"children":["来源 `wx3:42`"]})).unwrap();
        let id = s(&first["todo"]["id"]);
        assert_eq!((&first["todo"]["source_ids"], id.as_str()), (&json!(["wx3:42"]), sha("personal|wx3:42", 10).as_str()));
        let old = todos.version("personal").unwrap();
        let upd = todos.update("personal", &id, &json!({"due":"2026-12-24T18:00","snooze":"2026-12-06","rejected":true,"move_to_section":"active"})).unwrap();
        assert_eq!((&upd["todo"]["id"], &upd["todo"]["section_key"], &upd["todo"]["rejected"]), (&json!(id), &json!("active"), &json!(true)));
        assert_eq!(todos.update("personal", &id, &json!({"version":old,"done":false})).unwrap()["code"], "conflict");
        let re = todos.update("personal", &id, &json!({"done":false,"snooze":null})).unwrap();
        assert!(re["todo"]["rejected"] == false && re["todo"]["snooze"].is_null());
        assert_eq!(todos.add("personal", "triage", "P1", "dup", &json!({"dedupe_id":"wx3:42"})).unwrap()["already_exists"], true);

        let line = "**A  B**  keep `snooze:2026-12-06T09:00` mid `status:rejected`  tail `due:2026-12-03`";
        assert_eq!(set_token(line, "due", Some("2026-12-24")), "**A  B**  keep `snooze:2026-12-06T09:00` mid `status:rejected`  tail `due:2026-12-24`");
        assert_eq!(set_token(line, "snooze", None), "**A  B**  keep mid `status:rejected`  tail `due:2026-12-03`");
        let id2 = s(&todos.add("personal", "triage", "P1", "x", &json!({"due":"2026-12-03","children":["`wx3:7`"]})).unwrap()["todo"]["id"]);
        let (mut lines, _) = todos.read("personal").unwrap();
        let idx = lines.iter().position(|l| l.contains("`due:2026-12-03`")).unwrap();
        lines[idx] = lines[idx].replace(" x ", " two  spaces   here ");
        util::atomic_write(&todos.path("personal"), format!("{}\n", lines.join("\n")).as_bytes()).unwrap();
        let cl = todos.update("personal", &id2, &json!({"due":"","snooze":"2026-12-06"})).unwrap();
        assert!(cl["todo"]["due"].is_null() && s(&cl["todo"]["raw"]).contains("two  spaces   here `snooze:2026-12-06T09:00`"));

        // Corrupt decision / domain files are errors, never silently overwritten.
        let dpath = dir.path().join("state/decisions.json");
        util::atomic_write(&dpath, b"{broken").unwrap();
        assert!(todos.record_decision("2026-12-05", "k", "approved", "t", None, None).is_err() && todos.decisions("2026-12-05").is_err() && std::fs::read(&dpath).unwrap() == b"{broken");
        std::fs::remove_file(&dpath).unwrap();
        todos.record_decision("2026-12-05", "k", "approved", "t", None, None).unwrap();
        assert_eq!(todos.decisions("2026-12-05").unwrap()["k"]["decision"], "approved");

        let dir2 = util::test_root();
        let store = Todos::new(dir2.path());
        let threads: Vec<_> = (0..4).map(|i| { let s = store.clone(); std::thread::spawn(move || { for j in 0..15 { assert_eq!(s.add("personal", "triage", "P1", &format!("T {i}-{j}"), &json!({})).unwrap()["ok"], true); } }) }).collect();
        for t in threads { t.join().unwrap(); }
        assert_eq!(store.list("personal", true).unwrap().len(), 60);
        util::atomic_write(&dir.path().join("config/domains.json"), b"{broken").unwrap();
        assert!(todos.add("personal", "triage", "P1", "x", &json!({})).is_err() && todos.update("personal", "x", &json!({})).is_err());
    }

    #[test]
    fn english_todo_files_parse_add_and_complete() {
        let dir = util::test_root();
        let store = Todos::new(dir.path());
        util::write_json(&dir.path().join("config/runtime.json"), &json!({"locale": "en"})).unwrap();
        // New file → English template; sources written as `Source:`; English placeholders are dropped on insert.
        let added = store.add("personal", "triage", "P1", "**Reply to landlord**", &json!({"children": ["Source: WeChat · `Landlord` · `wx3:501`"], "due": "2026-12-20"})).unwrap();
        let md = util::read_text(&store.path("personal")).unwrap();
        assert!(md.starts_with("# Personal todos\n\n> Domain isolation: only items of the \"Personal\" domain (`personal`).\n> Last updated: "), "{md}");
        assert!(md.contains("## 🔴 Needs decision (Triage — collected by Zeno, awaiting your OK)\n- [ ] `[NEW][P1]` **Reply to landlord** `due:2026-12-20`\n  - Source: WeChat · `Landlord` · `wx3:501`\n"), "{md}");
        assert!(md.contains("## 🟡 In progress / Today") && md.contains("## 🟢 Later") && md.contains("## ✅ Recently done / Auto-filtered") && !md.contains("待"), "{md}");
        assert_eq!((&added["todo"]["section_key"], &added["todo"]["source_ids"]), (&json!("triage"), &json!(["wx3:501"])));
        let lines: Vec<String> = util::lines(&md).into_iter().map(|l| if l.starts_with("## 🟢") { format!("{l}\n- (none)") } else { l }).collect();
        util::atomic_write(&store.path("personal"), format!("{}\n", lines.join("\n")).as_bytes()).unwrap();
        store.add("personal", "later", "P2", "Dentist", &json!({})).unwrap();
        let md = util::read_text(&store.path("personal")).unwrap();
        assert!(md.contains("## 🟢 Later\n- [ ] `[NEW][P2]` Dentist\n") && !md.contains("(none)"), "{md}");
        // Completing by match text moves it to the done section; ids are stable and language-independent.
        let id = s(&added["todo"]["id"]);
        assert_eq!(id, sha("personal|wx3:501", 10));
        let done = store.complete_match_with("personal", "Reply to landlord", None, &json!({"move_to_section": "done"})).unwrap();
        assert_eq!((&done["ok"], &done["todo"]["id"], &done["todo"]["section_key"], &done["todo"]["section"]), (&json!(true), &json!(id), &json!("done"), &json!("✅ Recently done / Auto-filtered")));
        // Ungrouped fallback is localized; a hand-written English file parses by emoji like a Chinese one.
        let it = parse_in("work", &util::lines("- [ ] loose item\n## 🟡 Doing\n- [ ] **Ship it** `om_7`\n  - Source: Feishu · `om_7`\n"), dt("2026-12-04 12:00"), Locale::En);
        assert_eq!((it[0].section.as_str(), it[0].section_key, it[1].section_key, it[1].id.as_str()), ("Ungrouped", None, Some("active"), sha("work|om_7", 10).as_str()));
    }

    #[test]
    fn locale_switch_never_rewrites_existing_headings() {
        let dir = util::test_root();
        let store = Todos::new(dir.path());
        util::atomic_write(&store.path("personal"), "# 个人待办\n\n> 最后更新：2026-12-01 00:00\n\n## 🔴 待确认\n- （暂无）\n".as_bytes()).unwrap();
        util::write_json(&dir.path().join("config/runtime.json"), &json!({"locale": "en"})).unwrap();
        store.add("personal", "triage", "P1", "**A**", &json!({})).unwrap();
        store.add("personal", "active", "P1", "**B**", &json!({})).unwrap();
        let md = util::read_text(&store.path("personal")).unwrap();
        assert!(md.starts_with("# 个人待办\n\n> 最后更新：") && md.contains("## 🔴 待确认\n- [ ] `[NEW][P1]` **A**") && !md.contains("（暂无）"), "{md}");
        assert!(md.contains("## 🟡 In progress / Today\n- [ ] `[NEW][P1]` **B**"), "missing section is created in the current locale: {md}");
    }

    #[test]
    fn find_best_source_missing_heading_done_reopen_external_refs_and_archive() {
        for (raw, want) in [
            ("https://cnb.cool/Org/My-Repo/-/pulls/12?tab=files#diff", Some("cnb:pr:Org/My-Repo#12")),
            ("https://cnb.cool/org/sub/repo/-/issues/34", Some("cnb:issue:org/sub/repo#34")),
            ("http://10.0.0.5:8080/group/proj/-/merge_requests/42#note_1", Some("gitlab:mr:group/proj!42")),
            ("GitLab:MR:!42", Some("gitlab:mr:!42")),
            ("https://gitlab.example.com/group/proj/-/issues/88", Some("gitlab:issue:group/proj#88")),
            ("gitlab:todo:901", Some("gitlab:todo:901")),
            ("https://github.com/octo/repo/pull/55/commits", Some("github:pr:octo/repo#55")),
            ("https://github.com/octo/repo/issues/66", Some("github:issue:octo/repo#66")),
            ("`feishu:task:abc-123_XYZ`", Some("feishu:task:abc-123_XYZ")),
            ("dingtalk:todo:dt_9988", Some("dingtalk:todo:dt_9988")),
            ("commit:zeno@A1B2C3D", Some("commit:zeno@a1b2c3d")),
            ("deploy:prod-20261207-1.", Some("deploy:prod-20261207-1")),
            ("not a ref", None), ("commit:abc", None), ("cnb:pr:org/repo#12 extra", None),
        ] { assert_eq!(normalize_external_ref(raw).as_deref(), want, "{raw}"); }
        assert_eq!(external_refs("见 https://cnb.cool/org/repo/-/pulls/12 与 `commit:A1B2C3D`，以及 `cnb:pr:org/repo#12` 和 `deploy:v1.2.3`。"), vec!["cnb:pr:org/repo#12", "commit:a1b2c3d", "deploy:v1.2.3"]);
        assert!(is_work_item_ref("cnb:pr:org/repo#12") && !is_work_item_ref("commit:a1b2c3d") && !is_work_item_ref("deploy:v1.2.3"));

        let dir = util::test_root();
        let store = Todos::new(dir.path());
        util::atomic_write(&store.path("personal"), concat!(
            "# 个人待办\n\n## 🔴 待确认\n",
            "- [ ] `[NEW][P2]` **12月25日与「小林」签租房合同** `due:2026-12-25`\n  - 背景：已回复「好」（wx3:1000000000000000011）。\n  - 来源：微信 · `wx3:1000000000000000012`\n",
            "- [ ] `[NEW][P2]` **12月20日陪「小林」看房选户型** `due:2026-12-20`\n  - 背景：已回复「好」（wx3:1000000000000000011）。\n  - 来源：微信 · `wx3:1000000000000000013`\n",
            "- [ ] `[P1]` **修补证书配置**\n\n## 🟡 进行中\n- [ ] `P1` 活跃任务 2026-11-01\n\n## ✅ 近期已完成\n- [x] `P1` 旧已完成任务 2026-11-20\n  - 备注行\n- [x] `P2` 新已完成任务 2026-12-06\n"
        ).as_bytes()).unwrap();

        for ids in [vec!["wx3:1000000000000000011".into(), "wx3:1000000000000000013".into()], vec!["wx3:1000000000000000011".into()]] {
            let m = store.find_best_source("personal", &ids, "12月20日陪「小林」看房选户型", "（`due:2026-12-20`）").unwrap().unwrap();
            assert!(m.text.contains("12月20日") && m.due.as_deref().unwrap_or("").starts_with("2026-12-20"));
        }
        assert_eq!(store.add("personal", "later", "P2", "下周复诊", &json!({"due":"2026-12-13"})).unwrap()["todo"]["section_key"], "later");
        let orig = store.list("personal", false).unwrap().into_iter().find(|t| t.text.contains("修补证书配置")).unwrap();
        assert_eq!(store.update("personal", &orig.id, &json!({"move_to_section":"later"})).unwrap()["todo"]["section_key"], "later");
        let closed = store.update("personal", &orig.id, &json!({"done":true,"move_to_section":"done","append_children":["闭环（2026-12-07）：已解决（`wx3:999`）"]})).unwrap();
        assert_eq!((&closed["todo"]["id"], &closed["todo"]["section_key"]), (&json!(orig.id), &json!("done")));
        let md = util::read_text(&store.path("personal")).unwrap();
        assert!(md.find("修补证书配置").unwrap() < md.find("旧已完成任务").unwrap());
        let re = store.update("personal", &orig.id, &json!({"done":false,"move_to_section":"active","append_children":["重开（2026-12-07）：客户反馈复发（`wx3:1000`）"]})).unwrap();
        let det = re["todo"]["details"].as_array().unwrap();
        assert!(re["todo"]["id"] == orig.id && det.len() == 2 && s(&det[0]).contains("wx3:999") && s(&det[1]).contains("wx3:1000"));

        let added = store.add("personal", "active", "P1", "跟进登录超时 PR", &json!({"children":["关联：`cnb:pr:org/repo#12` · `commit:a1b2c3d`"],"dedupe_refs":["cnb:pr:org/repo#12","commit:a1b2c3d"]})).unwrap();
        let pid = s(&added["todo"]["id"]);
        assert_eq!(added["todo"]["external_refs"], json!(["cnb:pr:org/repo#12", "commit:a1b2c3d"]));
        let dup = store.add("personal", "triage", "P1", "重复 PR", &json!({"dedupe_refs":["https://cnb.cool/org/repo/-/pulls/12"]})).unwrap();
        assert_eq!((&dup["already_exists"], &dup["todo"]["id"]), (&json!(true), &json!(pid)));
        assert_eq!(store.add("personal", "triage", "P2", "同提交发布", &json!({"dedupe_refs":["commit:a1b2c3d"]})).unwrap()["already_exists"], false);
        let upd = store.update("personal", &pid, &json!({"add_external_refs":["cnb:pr:org/repo#12","deploy:prod-1"]})).unwrap();
        assert_eq!(upd["todo"]["external_refs"], json!(["cnb:pr:org/repo#12", "commit:a1b2c3d", "deploy:prod-1"]));
        assert_eq!(store.update("personal", &pid, &json!({"add_external_refs":["deploy:prod-1"]})).unwrap()["todo"]["details"], upd["todo"]["details"]);
        store.update("personal", &pid, &json!({"done":true,"move_to_section":"done","append_children":["说明：最早反馈 2026-11-01","闭环（2026-12-06）：PR 已合并"]})).unwrap();
        assert_eq!(latest_date_in_todo(&store.get("personal", &pid).unwrap().unwrap()), NaiveDate::from_ymd_opt(2026, 12, 6));
        assert_eq!(store.add("personal", "triage", "P1", "同 PR 新跟进", &json!({"dedupe_refs":["cnb:pr:org/repo#12"]})).unwrap()["already_exists"], false);

        assert_eq!(store.archive_old_completed("personal", 3, DateTime::parse_from_rfc3339("2026-12-07T22:30:00+08:00").unwrap()).unwrap(), 1);
        let (rem, arch) = (util::read_text(&store.path("personal")).unwrap(), util::read_text(&dir.path().join("todos/archive/personal-2026-11.md")).unwrap());
        assert!(rem.contains("活跃任务") && rem.contains("新已完成任务") && !rem.contains("旧已完成任务") && arch.contains("旧已完成任务") && arch.contains("备注行"));
    }

    #[test]
    fn awaiting_confirmation_token_round_trips_and_clears_when_closed() {
        let tmp = crate::testkit::root_with_domains(json!([{"id": "work", "label": "W", "is_default": true}]));
        let store = Todos::new(tmp.path());
        let id = s(&store.add("work", "active", "P1", "写报告", &json!({})).unwrap()["todo"]["id"]);
        let on = store.update("work", &id, &json!({"awaiting_confirmation": true})).unwrap();
        assert!(on["todo"]["awaiting_confirmation"] == true && s(&on["todo"]["raw"]).ends_with("`status:awaiting_confirmation`"), "{on}");
        assert_eq!(on["todo"]["text"], "写报告", "the token is not part of the display text");
        let off = store.update("work", &id, &json!({"awaiting_confirmation": false})).unwrap();
        assert!(off["todo"].get("awaiting_confirmation").is_none() && !s(&off["todo"]["raw"]).contains("status:"));
        store.update("work", &id, &json!({"awaiting_confirmation": true})).unwrap();
        let rej = store.update("work", &id, &json!({"rejected": true})).unwrap();
        assert!(rej["todo"]["rejected"] == true && rej["todo"].get("awaiting_confirmation").is_none() && s(&rej["todo"]["raw"]).contains("`status:rejected`"));
        let closed = store.update("work", &id, &json!({"awaiting_confirmation": true})).unwrap();
        assert!(closed["todo"].get("awaiting_confirmation").is_none(), "never on a closed todo");
        // Hand-written lines in either spelling parse; a done line never awaits.
        let it = parse("work", &["- [ ] 交付 `status: awaiting_confirmation`".into(), "- [x] 已完成 `status:awaiting_confirmation`".into()], Local::now().fixed_offset());
        assert!(it[0].awaiting_confirmation && !it[0].rejected && it[0].text == "交付" && !it[1].awaiting_confirmation);
    }
}
