//! Domain-isolated Markdown todo storage, with stable IDs and cross-process atomic writes.
use crate::{config::Domains, files::Files, i18n::{Locale, tr}, util::{self, Lock, Result, clean, first, matches, replace, s, sha}};
use chrono::{DateTime, Duration, FixedOffset, Local, NaiveDate, Timelike};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::PathBuf};

pub const TASK: &str = r"^(\s*)- \[( |x|X)\]\s";
const HEADING: &str = r"^##\s+(.+)$";
const ID: &str = r"`?(?<![A-Za-z0-9_])id\s*[:：]\s*([A-Za-z0-9][A-Za-z0-9_.\-]*)`?";
pub const SOURCE: &str = r"(?<![A-Za-z0-9_])(wx[34]:[0-9]+|om_[0-9a-z]+|mail:[0-9a-f]{12}(?![0-9A-Za-z_])|wecom:(?!todo:|approval:)[A-Za-z0-9_\-.]+|(?:dingtalk|dt):(?!todo:)[A-Za-z0-9_\-.]+)";
const EXTERNAL_REF_TOKEN: &str = r"(?i)(?<![A-Za-z0-9_/:])(cnb:(?:pr|issue):[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*#[0-9]+|gitlab:mr:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*)?![0-9]+|gitlab:issue:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*)?#[0-9]+|gitlab:todo:[0-9]+|github:(?:pr|issue):[A-Za-z0-9_.\-]+/[A-Za-z0-9_.\-]+#[0-9]+|feishu:task:[A-Za-z0-9_\-]{4,128}|wecom:(?:todo|approval):[A-Za-z0-9_\-]{2,128}|dingtalk:todo:[A-Za-z0-9_\-]{2,128}|commit:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*@)?[0-9a-fA-F]{7,40}|deploy:[A-Za-z0-9][A-Za-z0-9_.\-:/]{0,119})(?![A-Za-z0-9_])";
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
const WORKBENCH_PREFIXES: &[&str] = &["工作台进展（", "工作台进展(", "Workbench ("];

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

// `#tag` labels on the task line (design lightweight-workspaces.md §4.2). Parsed from the task body only, never
// from child lines (`关联：…#12`, `链接：url#frag`); `text` / `raw` keep them verbatim.
const TAG_MAX: usize = 32;
const TAG_URL: &str = r"https?://\S+";
fn is_hash(c: char) -> bool { c == '#' || c == '＃' }
fn tag_char(c: char) -> bool { c.is_alphanumeric() || matches!(c, '_' | '-' | '/') }
/// Characters allowed right before a bare `#` (besides the start of the body): whitespace, emphasis markers and
/// opening brackets / CJK or ASCII separators. Word chars, `&` (`&#39;`), `/`, `.` and `#` never are.
fn tag_lead(c: char) -> bool { c.is_whitespace() || "*~>([{（【「『《〈“‘\"'，、。；：！？,;:!".contains(c) }
fn cjk_punct(c: char) -> bool { matches!(c, '\u{2010}'..='\u{206F}' | '\u{3000}'..='\u{303F}' | '\u{FE30}'..='\u{FE4F}' | '\u{FF00}'..='\u{FFEF}') }
/// Characters that may end a tag (besides the end of the body). A second `#` never does (`#话题#` is not a tag).
fn tag_end(c: char) -> bool { !is_hash(c) && (c.is_whitespace() || c == '`' || c.is_ascii_punctuation() || cjk_punct(c)) }

/// A tag label (without `#`): 1..=32 letters / digits / CJK / `_` / `-` / `/`, starting with a letter or digit and
/// containing at least one letter (so `#12`, `#3-1` and `#_` stay issue numbers / noise).
pub fn valid_tag(label: &str) -> bool {
    let n = label.chars().count();
    (1..=TAG_MAX).contains(&n) && label.chars().all(tag_char)
        && label.chars().next().is_some_and(char::is_alphanumeric) && label.chars().any(char::is_alphabetic)
}

/// Turns a workspace label ("小满", "Side Project") into a tag label (spaces become `-`); `None` when impossible.
pub fn tag_from_label(label: &str) -> Option<String> {
    let tag = label.split_whitespace().collect::<Vec<_>>().join("-");
    valid_tag(&tag).then_some(tag)
}

/// `(start, end, label)` byte spans of the tags in a task body; the span covers the `#` (or the backticks of the
/// explicit `` `#tag` `` form). URLs and other code spans are skipped.
fn tag_spans(body: &str) -> Vec<(usize, usize, String)> {
    let urls: Vec<(usize, usize)> = matches(TAG_URL, body).into_iter().map(|m| (m.start, m.end)).collect();
    let in_url = |i: usize| urls.iter().any(|&(a, b)| a <= i && i < b);
    let mut code: Vec<(usize, usize)> = vec![];
    let mut out = vec![];
    let ticks: Vec<usize> = body.match_indices('`').map(|(i, _)| i).filter(|&i| !in_url(i)).collect();
    for pair in ticks.chunks_exact(2) {
        let (a, b) = (pair[0], pair[1]);
        code.push((a, b + 1));
        let inner = &body[a + 1..b];
        if let Some(label) = inner.strip_prefix('#').or_else(|| inner.strip_prefix('＃')) && valid_tag(label) {
            out.push((a, b + 1, label.to_string()));
        }
    }
    let masked = |i: usize| in_url(i) || code.iter().any(|&(a, b)| a <= i && i < b);
    let chars: Vec<(usize, char)> = body.char_indices().collect();
    for (k, &(i, c)) in chars.iter().enumerate() {
        if !is_hash(c) || masked(i) { continue; }
        let prev = k.checked_sub(1).map(|p| chars[p].1);
        if prev.is_some_and(|p| !tag_lead(p)) { continue; }
        if prev == Some('(') && k >= 2 && chars[k - 2].1 == ']' { continue; } // `[text](#anchor)`
        let run = chars[k + 1..].iter().take_while(|(_, ch)| tag_char(*ch)).count();
        let next = chars.get(k + 1 + run).map(|&(_, ch)| ch);
        if next.is_some_and(|n| !tag_end(n)) { continue; }
        let end = chars.get(k + 1 + run).map_or(body.len(), |&(j, _)| j);
        let label = &body[i + c.len_utf8()..end];
        if valid_tag(label) { out.push((i, end, label.to_string())); }
    }
    out.sort_by_key(|t| t.0);
    out
}

/// Tag labels of a task body, deduped case-insensitively (first spelling and order kept).
pub fn parse_tags(body: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (_, _, tag) in tag_spans(body) {
        if !out.iter().any(|e| e.to_lowercase() == tag.to_lowercase()) { out.push(tag); }
    }
    out
}

/// The body without its tags (and the whitespace right before each), so ids and similarity ignore them.
fn strip_tags(body: &str) -> String {
    remove_spans(body, tag_spans(body).into_iter().map(|(a, b, _)| (body[..a].trim_end().len(), b)).collect())
}

/// Display text without the tags ([`display`] of the body with each tag removed, plus the whitespace on one side, or
/// the brackets of `（#tag）`). `None` when the body has no tag to remove, or nothing readable would be left (a body
/// that is only tags keeps showing them). A tag that is a link's whole label (`[#tag](url)`) stays.
fn display_untagged(body: &str) -> Option<String> {
    let mut cut: Vec<(usize, usize)> = vec![];
    for (mut a, mut b, _) in tag_spans(body) {
        if body[..a].ends_with('[') && body[b..].starts_with("](") { continue; }
        if let (Some(o), Some(c)) = (body[..a].chars().next_back(), body[b..].chars().next()) && matches!((o, c), ('(' | '（', ')' | '）')) {
            (a, b) = (a - o.len_utf8(), b + c.len_utf8());
        }
        let before = body[..a].len() - body[..a].trim_end().len();
        if before > 0 { a -= before; } else { b += body[b..].len() - body[b..].trim_start().len(); }
        match cut.last_mut() { Some(last) if a <= last.1 => last.1 = last.1.max(b), _ => cut.push((a, b)) }
    }
    if cut.is_empty() { return None; }
    let text = display(&remove_spans(body, cut));
    text.chars().any(char::is_alphanumeric).then_some(text)
}

fn normalize_id(body: &str) -> String { normalize_core(&strip_tags(body)) }
/// [`normalize_id`] without the tag stripping: tokens, `[NEW]` / priority markers, backticks and bold removed.
pub(crate) fn normalize_core(body: &str) -> String {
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
    for (prefix, min) in [("feishu:task:", 4), ("wecom:todo:", 2), ("wecom:approval:", 2), ("dingtalk:todo:", 2)] {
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

/// Extracts non-PR/MR HTTP(S) URLs from message text (stripping trailing punctuation) so triage can preserve
/// document / page links on the created todo without truncating them.
pub fn plain_urls(text: &str) -> Vec<String> {
    let mut out = vec![];
    for m in matches(EXTERNAL_REF_URL, text) {
        let u = m.groups[0].trim().trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']).to_string();
        if u.len() > 10 && url_to_external_ref(&u).is_none() && !out.contains(&u) {
            out.push(u);
        }
    }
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
    /// `#tag` labels of the task line ([`parse_tags`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// `text` without its tags, for display next to the tag chips ([`display_untagged`]; omitted when there is
    /// nothing to remove or nothing readable would be left: show `text` then).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_untagged: Option<String>,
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
            source_ids: sources, external_refs: ext_refs, tags: parse_tags(body), text_untagged: display_untagged(body), details: children.clone(), children,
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
    let chars = |s: &str| strip_tokens(&strip_tags(s)).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<Vec<_>>();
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

/// Result of [`merge_into`]: the target file text and what moved.
#[derive(Debug, Default)]
pub struct TodoMerge {
    pub text: String,
    /// Ids of the moved tasks (nested sub-tasks included), unchanged by the move.
    pub moved_ids: Vec<String>,
    /// Moved tasks that are still open (not done / rejected), and how many of them got the tag.
    pub open: usize, pub tagged: usize,
    /// Tasks skipped because the target already holds their id (a resumed merge).
    pub already: Vec<String>,
}

pub(crate) fn stamp_task(line: &str, body_at: usize, id: &str, tag: Option<&str>) -> String {
    let body = &line[body_at..];
    let mut out = line.trim_end().to_string();
    if let Some(tag) = tag && !parse_tags(body).iter().any(|t| t.to_lowercase() == tag.to_lowercase()) { out.push_str(&format!(" #{tag}")); }
    if first(ID, body).is_none() { out.push_str(&format!(" `id:{id}`")); }
    out
}

/// Appends every task of `src_text` (the todo file of `src_dom`) to the same section of `dst_text` (the file of
/// `dst_dom`, never empty: pass a template for a new file), matching sections by emoji. Each moved task line without
/// an explicit `id:` gets one, so its id (derived from `src_dom`) survives the move; open top-level tasks also get
/// `#tag` when given. Tasks above the first heading go to 🔴, sections without a known emoji are appended verbatim
/// at the end. Tasks whose id `dst_text` already holds are skipped (reported in `already`). Fails when a moved id
/// would not parse back unchanged.
pub fn merge_into(src_dom: &str, src_text: &str, dst_dom: &str, dst_text: &str, tag: Option<&str>, locale: Locale) -> Result<TodoMerge> {
    let now = Local::now().fixed_offset();
    let src = util::lines(src_text);
    let mut dst = util::lines(dst_text.trim_end_matches('\n'));
    let dst_ids: HashSet<String> = parse_in(dst_dom, &dst, now, locale).into_iter().map(|t| t.id).collect();
    let items: HashMap<usize, Todo> = parse_in(src_dom, &src, now, locale).into_iter().map(|t| (t.line - 1, t)).collect();
    let mut out = TodoMerge::default();
    // (target section: known key or a verbatim heading line, lines in file order)
    let mut chunks: Vec<(std::result::Result<&'static str, String>, Vec<String>)> = vec![];
    let (mut target, mut seen_heading, mut skip_to) = (Ok("triage"), false, None::<usize>);
    for (i, line) in src.iter().enumerate() {
        if skip_to.is_some_and(|end| i <= end) { continue; }
        if let Some(h) = first(HEADING, line) {
            seen_heading = true;
            let title = h.groups[1].trim().to_string();
            target = SECTIONS.iter().find(|(_, e, _)| title.starts_with(e)).map(|(k, _, _)| *k).ok_or_else(|| line.clone());
            continue;
        }
        let t = line.trim();
        if !seen_heading && (t.starts_with("# ") || t.starts_with('>') || t.is_empty()) { continue; }
        if t.starts_with("# ") { continue; }
        if util::is_match(r"^\s*-\s*（[^）]*）\s*$", line) || util::is_match(r"^-\s*\([^()]*\)\s*$", line) { continue; }
        let text = match (items.get(&i), first(TASK, line)) {
            (Some(item), Some(task)) => {
                if dst_ids.contains(&item.id) {
                    out.already.push(item.id.clone());
                    skip_to = Some(item.end_line - 1);
                    continue;
                }
                let open = !item.done && !item.rejected;
                let top = indent(line) == 0;
                if top && open { out.open += 1; }
                let tag = tag.filter(|_| top && open);
                if tag.is_some_and(|t| !parse_tags(&line[task.end..]).iter().any(|x| x.to_lowercase() == t.to_lowercase())) { out.tagged += 1; }
                out.moved_ids.push(item.id.clone());
                stamp_task(line, task.end, &item.id, tag)
            }
            _ => line.clone(),
        };
        match chunks.last_mut() {
            Some((k, lines)) if *k == target => lines.push(text),
            _ => chunks.push((target.clone(), vec![text])),
        }
    }
    for (key, mut block) in chunks {
        while block.first().is_some_and(|l| l.trim().is_empty()) { block.remove(0); }
        while block.last().is_some_and(|l| l.trim().is_empty()) { block.pop(); }
        if block.is_empty() { continue; }
        match key {
            Ok(key) => {
                let h = ensure_section_heading(&mut dst, key, locale).ok_or("todo section missing")?;
                insert(&mut dst, h, block, false);
            }
            Err(heading) => {
                if dst.last().is_some_and(|l| !l.trim().is_empty()) { dst.push(String::new()); }
                dst.push(heading);
                dst.extend(block);
            }
        }
    }
    let after: HashSet<String> = parse_in(dst_dom, &dst, now, locale).into_iter().map(|t| t.id).collect();
    if let Some(lost) = out.moved_ids.iter().find(|id| !after.contains(*id)) { return Err(format!("todo id {lost} would change in the merged file")); }
    out.text = format!("{}\n", dst.join("\n"));
    Ok(out)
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
    /// Rewrites `todos/<dom>.md` under its lock: `f` gets the current bytes and returns the new text, or `None` to
    /// leave the file untouched. `Ok(false)` when the file is missing or `f` returned `None`.
    pub(crate) fn rewrite_locked(&self, dom: &str, f: impl FnOnce(&[u8]) -> Result<Option<String>>) -> Result<bool> {
        let _lock = Lock::acquire(&self.root, &format!("todos-{dom}.lock"))?;
        let path = self.path(dom);
        if !path.is_file() { return Ok(false); }
        let Some(text) = f(&util::read(&path)?)? else { return Ok(false) };
        util::atomic_write(&path, text.as_bytes())?;
        Ok(true)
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
    /// Idempotently writes or refreshes one workbench summary child line on `id` so global reviews see the latest draft / ADE outcome.
    pub fn upsert_workbench_note(&self, domain: &str, id: &str, note: &str) -> Result<bool> {
        let cleaned = util::clip(&clean(note), 260);
        if cleaned.is_empty() { return Ok(false); }
        let Some(dom) = self.lookup(domain)? else { return Ok(false); };
        let stamp = Local::now().format("%m-%d %H:%M").to_string();
        let entry = match self.locale() {
            Locale::En => format!("Workbench ({stamp}): {cleaned}"),
            Locale::ZhCn => format!("工作台进展（{stamp}）：{cleaned}"),
        };
        self.mutate_locked(&dom, false, |lines, _| {
            let Some(item) = self.parse_lines(&dom, lines, Local::now().fixed_offset()).into_iter().find(|i| i.id == id) else {
                return Ok(false);
            };
            let idx = item.line - 1;
            let Some(task) = first(TASK, &lines[idx]) else { return Ok(false); };
            let child_line = format!("{}  - {entry}", task.groups[1]);
            let existing = (item.line..item.end_line.min(lines.len())).find(|&li| {
                let trimmed = lines[li].trim_start();
                let body = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).unwrap_or("");
                WORKBENCH_PREFIXES.iter().any(|p| body.starts_with(p))
            });
            if let Some(li) = existing {
                lines[li] = child_line;
            } else {
                let insert_at = item.end_line.min(lines.len());
                lines.insert(insert_at, child_line);
            }
            self.write(&dom, lines)?;
            Ok(true)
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
            let now = Local::now().fixed_offset();
            let before: HashSet<String> = self.parse_lines(&dom, lines, now).into_iter().map(|t| t.id).collect();
            let pos = if let Some(h) = ensure_section_heading(lines, section, self.locale()).or_else(|| heading(lines, "triage")) { insert(lines, h, block, true) }
            else { let p = lines.len(); lines.extend(block); p };
            // A new line whose derived id equals an existing one (same title, or differing only by #tags) would take that
            // id — and its session / card state — while the existing line slides to `-2`: pin the new one to a fresh id.
            let after = self.parse_lines(&dom, lines, now);
            if after.iter().find(|t| t.line == pos + 1).is_some_and(|t| before.contains(&t.id)) {
                let taken: HashSet<String> = before.iter().cloned().chain(after.iter().map(|t| t.id.clone())).collect();
                // Outside the `<hash>-<n>` namespace the parser gives unpinned twins, so a hand-added twin can't collide.
                let base = after.iter().find(|t| t.line == pos + 1).map(|t| t.id.clone()).unwrap_or_default();
                let fresh = (1..).map(|n| sha(format!("{dom}|{base}|pin|{n}"), 10)).find(|c| !taken.contains(c)).unwrap();
                lines[pos] = stamp_task(&lines[pos], "- [ ] ".len(), &fresh, None);
            }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> DateTime<FixedOffset> { token_dt(s).unwrap().0 }

    #[test]
    fn mail_source_ids_are_recognized_exactly() {
        assert_eq!(source_ids("来源：邮件 · `报价` · `mail:0123456789ab` · `wx3:1`"), ["mail:0123456789ab", "wx3:1"]);
        assert!(source_ids("mail:0123456789abc gmail:0123456789ab mail:0123ABCD89ab mail:short").is_empty());
    }

    #[test]
    fn tags_parse_only_real_labels() {
        let cases: &[(&str, &[&str])] = &[
            ("**买菜** #家庭", &["家庭"]),
            ("**买菜 #家庭**", &["家庭"]),
            ("#start of body", &["start"]),
            ("a #Side-Project and #side-project", &["Side-Project"]),
            ("x #a/b, #v2。#c_d！", &["a/b", "v2", "c_d"]),
            ("（#小满）、#工作 (#Work)", &["小满", "工作", "Work"]),
            ("full-width ＃标签 too", &["标签"]),
            ("explicit `#tag` form", &["tag"]),
            ("explicit `＃标签`", &["标签"]),
            ("**修复** `#tag`#x", &["tag"]),
            ("a #tag. b #tag2:", &["tag", "tag2"]),
            ("tag in quotes \"#q\" “#引号”", &["q", "引号"]),
            // Collisions that must never become tags.
            ("fix repo#12 and project#7", &[]),
            ("learn C# and F#", &[]),
            ("issue #12 and #3", &[]),
            ("#12-3 #_ #/ #-x", &[]),
            ("## heading # space", &[]),
            ("emoji #️⃣ keycap", &[]),
            ("#话题# double-hash", &[]),
            ("#a#b", &[]),
            ("entity &#39; &#x27;", &[]),
            ("see https://x.com/a#frag and http://y.cn/#/route", &[]),
            ("path/#frag a.b#c", &[]),
            ("code `foo #bar` and `#bad tag`", &[]),
            ("gitlab:issue:#12 github:pr:a/b#12 cnb:pr:o/r#3", &[]),
            ("[见上](#section)", &[]),
            ("#tag😀", &[]),
            ("买菜#家庭", &[]),
            ("#abcdefghijklmnopqrstuvwxyz0123456", &[]),
            ("#abcdefghijklmnopqrstuvwxyz012345", &["abcdefghijklmnopqrstuvwxyz012345"]),
        ];
        for (body, want) in cases { assert_eq!(parse_tags(body), *want, "{body}"); }
        for label in ["家庭", "Side-Project", "a/b", "v2", "小满", "x_1", "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二"] {
            assert!(valid_tag(label), "{label}");
            assert_eq!(parse_tags(&format!("**t** #{label}")), [label], "{label}");
            assert_eq!(parse_tags(&format!("**t** `#{label}`")), [label], "{label}");
        }
        for bad in ["", "12", "_a", "-a", "a b", "a#b", "a.b", &"x".repeat(33)] { assert!(!valid_tag(bad), "{bad}"); }
        assert_eq!(tag_from_label("Side Project").as_deref(), Some("Side-Project"));
        assert_eq!(tag_from_label(" 小满 ").as_deref(), Some("小满"));
        assert_eq!((tag_from_label("R&D"), tag_from_label("2026"), tag_from_label("")), (None, None, None));
    }

    #[test]
    fn text_untagged_drops_tags_with_the_backend_grammar() {
        let now = dt("2026-12-04 12:00");
        let cases: &[(&str, Option<&str>)] = &[
            ("`[P1]` **买菜** #家庭 `due:2026-12-05`", Some("**买菜**")),
            ("**#家庭 买菜**", Some("**买菜**")),
            ("**买菜 #家庭 回家**", Some("**买菜 回家**")),
            ("（#小满）买菜 (#Work)", Some("买菜")),
            ("买菜 `#周末` #a #b", Some("买菜")),
            ("code `foo #bar` and #x", Some("code `foo #bar` and")),
            ("see https://x.com/a#frag #x", Some("see https://x.com/a#frag")),
            // A body that is only tags keeps its text; a tag that is a link's whole label stays.
            ("#家庭", None),
            ("**#家庭** `#周末`", None),
            ("[#家庭](https://x)", None),
            ("买菜 [#家庭](https://x) #y", Some("买菜 [#家庭](https://x)")),
            ("no tags C# repo#12", None),
        ];
        for (body, want) in cases {
            let it = parse("personal", &util::lines(&format!("- [ ] {body}\n")), now).remove(0);
            assert_eq!(it.text_untagged.as_deref(), *want, "{body}");
            assert_eq!(serde_json::to_value(&it).unwrap().get("text_untagged").is_some(), want.is_some(), "{body}");
        }
    }

    #[test]
    fn tags_do_not_change_ids_text_or_similarity() {
        let now = dt("2026-12-04 12:00");
        let md = "## 🔴 待确认\n- [ ] `[NEW][P1]` **买菜**\n## 🟡 进行中\n- [ ] `[P1]` **买菜** #家庭 `#周末`\n  - 关联：`github:pr:a/b#12` · 链接：https://x.com/a#frag\n";
        let it = parse("personal", &util::lines(md), now);
        assert_eq!((it[0].tags.len(), it[1].tags.as_slice()), (0, &["家庭".to_string(), "周末".to_string()][..]));
        assert_eq!(it[1].id, format!("{}-2", it[0].id), "same title with / without tags → same id hash");
        assert_eq!((it[1].text.as_str(), it[1].raw.as_str()), ("**买菜** #家庭 `#周末`", "`[P1]` **买菜** #家庭 `#周末`"));
        assert_eq!(normalize_title("**买菜 #家庭**"), normalize_title("**买菜**"));
        assert_eq!(bigram_overlap_pct("**买菜** #家庭 #周末 #采购", "**买菜**"), 100);
        assert!(serde_json::to_value(&it[0]).unwrap().get("tags").is_none());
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
    fn adding_a_same_title_todo_never_takes_an_existing_id() {
        let dir = util::test_root();
        let todos = Todos::new(dir.path());
        let id_of = |v: Value| s(&v["todo"]["id"]);
        let first = id_of(todos.add("personal", "triage", "", "买菜", &json!({})).unwrap());
        // Differs only by a tag (tags are not hashed), then an exact duplicate: both go on top of the section.
        let tagged = id_of(todos.add("personal", "triage", "", "买菜 #周末", &json!({})).unwrap());
        let dup = id_of(todos.add("personal", "triage", "", "买菜", &json!({})).unwrap());
        let ids: Vec<String> = todos.list("personal", false).unwrap().into_iter().map(|t| t.id).collect();
        assert!(ids.contains(&first) && ids.contains(&tagged) && ids.contains(&dup), "{ids:?}");
        assert!(tagged != first && dup != first && dup != tagged, "{first} {tagged} {dup}");
        let text = util::read_text(&todos.path("personal")).unwrap();
        assert!(text.contains(&format!("`id:{tagged}`")) && text.contains(&format!("`id:{dup}`")) && !text.contains(&format!("`id:{first}`")), "{text}");
        // Pins never look like positional twins (`<hash>-<n>`), so a twin added by hand below keeps a unique id.
        assert!(!tagged.contains('-') && !dup.contains('-'), "{tagged} {dup}");
        let mut lines = util::lines(&text);
        let at = lines.iter().position(|l| l.ends_with("买菜") && !l.contains("id:")).unwrap();
        lines.insert(at + 1, "- [ ] 买菜".into());
        util::atomic_write(&todos.path("personal"), lines.join("\n").as_bytes()).unwrap();
        let ids: Vec<String> = todos.list("personal", false).unwrap().into_iter().map(|t| t.id).collect();
        assert!(ids.contains(&first) && ids.len() == 4 && ids.iter().collect::<HashSet<_>>().len() == 4, "{ids:?}");
        // A done same-title todo (a recurring task) keeps its id too.
        let done_line = todos.list("personal", false).unwrap().into_iter().find(|t| t.id == first).unwrap().line;
        assert_eq!(todos.complete_match("personal", "买菜", Some(done_line)).unwrap()["ok"], true);
        assert!(todos.list("personal", true).unwrap().iter().any(|t| t.id == first && t.done));
        let again = id_of(todos.add("personal", "triage", "", "买菜", &json!({})).unwrap());
        let all: Vec<String> = todos.list("personal", true).unwrap().into_iter().map(|t| t.id).collect();
        assert!(all.iter().collect::<HashSet<_>>().len() == all.len() && !ids.contains(&again), "{all:?}");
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
        assert!(todos.decisions("2026-12-05").is_err() && std::fs::read(&dpath).unwrap() == b"{broken");
        util::write_json(&dpath, &json!({"2026-12-05": {"k": {"decision": "approved"}}})).unwrap();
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
