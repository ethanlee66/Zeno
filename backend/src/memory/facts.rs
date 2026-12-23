//! Pure memory line format: `Fact`, kinds/origins, line tokens (`mem:` `kind:` `by:` `src:` `seen:` `until:`),
//! legacy `- [domain] text（YYYY-MM-DD）` compatibility, normalization, near-duplicate detection and the
//! `MemoryOp` proposal payload (§3.4) and the entity-page format (`[[people/<slug>]]` links, page title / summary). No IO.
use crate::util;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const NEAR_DUP_JACCARD: f64 = 0.85;
const TOKEN_KEYS: &[&str] = &["mem", "kind", "by", "src", "seen", "until", "page"];
const SLUG_MAX: usize = 48;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope { Global, Domain(String) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FactKind { Person, Project, Pref, Rule, Commit, Fact, Conflict }

impl FactKind {
    pub const ALL: [FactKind; 7] = [Self::Person, Self::Project, Self::Pref, Self::Rule, Self::Commit, Self::Fact, Self::Conflict];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person", Self::Project => "project", Self::Pref => "pref", Self::Rule => "rule",
            Self::Commit => "commit", Self::Fact => "fact", Self::Conflict => "conflict",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> { Self::ALL.into_iter().find(|k| k.as_str() == raw) }
    /// Section heading used in domain files (`## 人物` …).
    pub fn section(self) -> &'static str {
        match self {
            Self::Person => "人物", Self::Project => "项目", Self::Pref | Self::Rule => "偏好与规则",
            Self::Commit => "长期承诺", Self::Fact => "事实", Self::Conflict => "冲突待定",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin { Owner, Decision, Inbound, Legacy }

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self { Self::Owner => "owner", Self::Decision => "decision", Self::Inbound => "inbound", Self::Legacy => "legacy" }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        [Self::Owner, Self::Decision, Self::Inbound, Self::Legacy].into_iter().find(|o| o.as_str() == raw)
    }
}

/// Entity page type (§3.1 layer ③): `people/<slug>.md` or `projects/<slug>.md` under the domain's directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Entity { Person, Project }

impl Entity {
    pub fn dir(self) -> &'static str { match self { Self::Person => "people", Self::Project => "projects" } }
    pub fn kind(self) -> FactKind { match self { Self::Person => FactKind::Person, Self::Project => FactKind::Project } }
    pub fn parse(raw: &str) -> Option<Self> { match raw.trim() { "person" | "people" => Some(Self::Person), "project" | "projects" => Some(Self::Project), _ => None } }
    pub fn of_key(key: &str) -> Option<Self> { key.split_once('/').and_then(|(d, _)| Self::parse(d)) }
}

/// Page slug: lowercase ASCII letters / digits / inner hyphens (no path separators or dots, so no traversal).
pub fn valid_slug(slug: &str) -> bool {
    let b = slug.as_bytes();
    (1..=SLUG_MAX).contains(&b.len()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b[0] != b'-' && b[b.len() - 1] != b'-'
}

/// Page key `people/<slug>` | `projects/<slug>`.
pub fn valid_page_key(key: &str) -> bool { key.split_once('/').is_some_and(|(d, slug)| Entity::parse(d).is_some_and(|e| e.dir() == d) && valid_slug(slug)) }

pub fn page_key(entity: Entity, slug: &str) -> String { format!("{}/{slug}", entity.dir()) }

/// Stable slug for a page title: kebab-case when the title is plain ASCII, else `p-<hash8>`.
pub fn slugify(title: &str) -> String {
    let t = title.trim();
    if t.is_ascii() {
        let kebab = t.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
        let kebab: String = kebab.chars().take(SLUG_MAX).collect::<String>().trim_end_matches('-').to_string();
        if kebab.len() >= 2 && valid_slug(&kebab) { return kebab; }
    }
    format!("p-{}", util::sha256(normalize(t), 8))
}

/// `[[people/<slug>]] rest` index-line link: `(key, rest)`.
pub fn page_link(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix("[[")?;
    let (key, after) = rest.split_once("]]")?;
    valid_page_key(key).then(|| (key, after.trim_start()))
}

/// Index-line text for a page: `[[key]] 标题：摘要`.
pub fn index_text(key: &str, title: &str, summary: &str) -> String {
    let summary = summary.trim();
    if summary.is_empty() { format!("[[{key}]] {}", title.trim()) } else { format!("[[{key}]] {}：{summary}", title.trim()) }
}

/// Title (`# ` heading) and optional summary (first `> ` line) of an entity page.
pub fn page_header(doc: &str) -> (String, String) {
    let title = doc.lines().map(str::trim).find_map(|l| l.strip_prefix("# ")).unwrap_or("").trim().to_string();
    let summary = doc.lines().map(str::trim).find_map(|l| l.strip_prefix('>')).unwrap_or("").trim().to_string();
    (title, summary)
}

/// A new entity page: `# 标题`, optional `> 摘要`, then the fact lines.
pub fn new_page(title: &str, summary: &str, lines: &[String]) -> String {
    let head = if summary.trim().is_empty() { format!("# {}\n", title.trim()) } else { format!("# {}\n\n> {}\n", title.trim(), summary.trim()) };
    format!("{head}\n{}\n", lines.join("\n"))
}

/// Evidence cited by an op: a raw-layer id plus a short quote of its (redacted) text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRef { pub src_id: String, #[serde(default)] pub excerpt: String }

/// One proposed change to a memory file. The origin (`by:`) is never part of the op: code derives it from evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MemoryOp {
    Append { kind: FactKind, text: String, #[serde(default, skip_serializing_if = "Option::is_none")] until: Option<String>, #[serde(default)] evidence: Vec<EvidenceRef> },
    /// Correct / soften a line; stale when the line's text hash no longer equals `base_text_hash`.
    Replace { id: String, base_text_hash: String, text: String, #[serde(default)] evidence: Vec<EvidenceRef>, #[serde(default)] reason: String },
    /// Move a line to the domain archive; stale on text change like `Replace`. Drafted archives cite evidence (it
    /// decides who may archive standing lines); the checkup's deterministic ones have none (omitted when empty, so
    /// their payload ids are unchanged).
    Archive { id: String, base_text_hash: String, #[serde(default)] reason: String, #[serde(default, skip_serializing_if = "Vec::is_empty")] evidence: Vec<EvidenceRef> },
    Conflict { ids: Vec<String>, text: String, #[serde(default)] evidence: Vec<EvidenceRef> },
    /// Metadata-only refresh (`seen` / `src`); never invalidated by, nor invalidates, text hashes.
    Touch { id: String, seen: String, #[serde(default)] add_src: Vec<String> },
    /// Move domain-file lines `ids` to the entity page `<entity dir>/<slug>` (created when missing) and leave one index
    /// line `[[key]] 标题：摘要` in their place. `base_text_hashes` (parallel to `ids`, optional) pin each line's text:
    /// the op is stale when any of them changed. `slug` absent → derived from `title` at apply time.
    SplitEntity {
        entity: Entity, title: String, #[serde(default, skip_serializing_if = "Option::is_none")] slug: Option<String>,
        ids: Vec<String>, #[serde(default)] base_text_hashes: Vec<String>, #[serde(default)] summary: String,
    },
}

impl MemoryOp {
    pub fn evidence(&self) -> &[EvidenceRef] {
        match self { Self::Append { evidence, .. } | Self::Replace { evidence, .. } | Self::Archive { evidence, .. } | Self::Conflict { evidence, .. } => evidence, _ => &[] }
    }
}

/// Line metadata carried by trailing backtick tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub id: Option<String>,
    pub kind: Option<FactKind>,
    pub origin: Option<Origin>,
    pub src: Vec<String>,
    pub seen: Option<String>,
    pub until: Option<String>,
    /// Entity page an archived line came from (archive files only), so a restore returns it there.
    pub page: Option<String>,
}

impl Meta {
    pub fn is_empty(&self) -> bool { *self == Meta::default() }
    /// Canonical token suffix (leading space included when non-empty).
    pub fn suffix(&self) -> String {
        let mut out = String::new();
        let mut push = |k: &str, v: &str| out.push_str(&format!(" `{k}:{v}`"));
        if let Some(v) = &self.id { push("mem", v); }
        if let Some(v) = self.kind { push("kind", v.as_str()); }
        if let Some(v) = self.origin { push("by", v.as_str()); }
        for v in &self.src { push("src", v); }
        if let Some(v) = &self.seen { push("seen", v); }
        if let Some(v) = &self.until { push("until", v); }
        if let Some(v) = &self.page { push("page", v); }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fact {
    pub id: Option<String>,
    /// `all` for global facts, canonical domain id otherwise.
    pub domain: String,
    pub kind: Option<FactKind>,
    pub origin: Option<Origin>,
    /// Body text with tokens stripped (legacy date suffix kept).
    pub text: String,
    pub src: Vec<String>,
    pub seen: Option<String>,
    pub until: Option<String>,
    pub section: String,
    pub source_file: String,
    /// Entity page key (`people/<slug>`) of a page line, or the page an archived line came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Recency date: `seen` or the last date found in the text.
    pub date: Option<String>,
    pub text_hash: String,
}

impl Fact {
    pub fn meta(&self) -> Meta {
        Meta { id: self.id.clone(), kind: self.kind, origin: self.origin, src: self.src.clone(), seen: self.seen.clone(), until: self.until.clone(), page: None }
    }
    /// Serialized bullet line in the §3.3 format.
    pub fn to_line(&self) -> String { format!("- {}{}", self.text.trim(), self.meta().suffix()) }
    pub fn expired(&self, today: NaiveDate) -> bool { self.until.as_deref().and_then(parse_day).is_some_and(|d| d < today) }
}

pub fn parse_day(raw: &str) -> Option<NaiveDate> { NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok() }

/// Deterministic 8-hex line id from the normalized body text.
pub fn mem_id(text: &str) -> String { util::sha256(normalize(text), 8) }

/// Hash over normalized text + kind only, so metadata refreshes never change it.
pub fn text_hash(text: &str, kind: Option<FactKind>) -> String {
    util::sha256(format!("{}|{}", kind.map_or("", FactKind::as_str), normalize(text)), 16)
}

fn valid_token_value(key: &str, v: &str) -> bool {
    if v.is_empty() || v.chars().any(|c| c.is_whitespace() || c == '`') { return false; }
    match key {
        "mem" => v.len() == 8 && v.bytes().all(|b| b.is_ascii_hexdigit()),
        "kind" => FactKind::parse(v).is_some(),
        "by" => Origin::parse(v).is_some(),
        "seen" | "until" => parse_day(v).is_some(),
        "page" => valid_page_key(v),
        _ => true,
    }
}

/// Splits trailing metadata tokens off a line body. Unknown or malformed trailing backtick spans stay in the text.
pub fn split_tokens(body: &str) -> (&str, Meta) {
    let mut rest = body.trim_end();
    let mut found: Vec<(&str, &str)> = vec![];
    while let Some(inner) = rest.strip_suffix('`') {
        let Some(open) = inner.rfind('`') else { break };
        let Some((key, value)) = inner[open + 1..].split_once(':') else { break };
        if !TOKEN_KEYS.contains(&key) || !valid_token_value(key, value) { break; }
        found.push((key, value));
        rest = inner[..open].trim_end();
    }
    found.reverse();
    let mut meta = Meta::default();
    for (key, value) in found {
        match key {
            "mem" => meta.id = Some(value.to_lowercase()),
            "kind" => meta.kind = FactKind::parse(value),
            "by" => meta.origin = Origin::parse(value),
            "src" => meta.src.push(value.into()),
            "seen" => meta.seen = Some(value.into()),
            "until" => meta.until = Some(value.into()),
            "page" => meta.page = Some(value.into()),
            _ => {}
        }
    }
    (rest, meta)
}

/// Removes trailing metadata tokens from a raw markdown line (bullets / table rows), keeping everything else.
pub fn strip_line_tokens(line: &str) -> String {
    let t = line.trim_end();
    if let Some(inner) = t.strip_suffix('|') && t.trim_start().starts_with('|') {
        let (body, meta) = split_tokens(inner);
        return if meta.is_empty() { t.into() } else { format!("{} |", body.trim_end()) };
    }
    split_tokens(t).0.to_string()
}

pub fn find_date(text: &str) -> Option<String> {
    let b = text.as_bytes();
    if b.len() < 10 { return None; }
    (0..=b.len() - 10).rev().find_map(|i| {
        let w = &b[i..i + 10];
        let shape = w.iter().enumerate().all(|(j, ch)| if matches!(j, 4 | 7) { *ch == b'-' } else { ch.is_ascii_digit() });
        let bounded = (i == 0 || !b[i - 1].is_ascii_digit()) && (i + 10 == b.len() || !b[i + 10].is_ascii_digit());
        (shape && bounded).then(|| std::str::from_utf8(w).ok()).flatten().filter(|d| parse_day(d).is_some()).map(str::to_string)
    })
}

/// Legacy trailing `（YYYY-MM-DD）` / `(YYYY-MM-DD)` stamp: returns (text without stamp, date).
pub fn split_legacy_date(text: &str) -> (&str, Option<String>) {
    let t = text.trim_end();
    for (open, close) in [("（", "）"), ("(", ")")] {
        if let Some(inner) = t.strip_suffix(close) && let Some(i) = inner.rfind(open) {
            let d = &inner[i + open.len()..];
            if d.len() == 10 && parse_day(d).is_some() { return (inner[..i].trim_end(), Some(d.into())); }
        }
    }
    (t, None)
}

/// Legacy `[domain]` tag at the start of a bullet body. `[x]` / `[ ]` checkboxes are dropped; links are not tags.
pub fn split_tag(body: &str) -> (Option<String>, &str) {
    let Some(rest) = body.strip_prefix('[') else { return (None, body); };
    let Some(end) = rest.find(']') else { return (None, body); };
    let (tag, after) = (&rest[..end], rest[end + 1..].trim_start());
    if tag.trim().is_empty() || tag.eq_ignore_ascii_case("x") { return (None, after); }
    if tag.len() > 32 || !util::valid_store_id(tag) || after.is_empty() || rest[end + 1..].starts_with('(') { return (None, body); }
    (Some(tag.to_lowercase()), after)
}

/// Text after a `- ` / `* ` / `+ ` bullet marker (untrimmed); `t` is an already-trimmed line.
pub fn bullet_body(t: &str) -> Option<&str> { t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")) }

/// Bullet or table-row body of a markdown line (`None` for headings, separators, prose).
pub fn line_body(t: &str) -> Option<String> {
    if let Some(rest) = bullet_body(t) { return Some(rest.trim().to_string()); }
    if t.starts_with('|') && t.len() > 1 {
        let cells: Vec<_> = t.trim_matches('|').split('|').map(str::trim).filter(|c| !c.is_empty()).collect();
        return (!cells.is_empty()).then(|| cells.join(" | "));
    }
    None
}

pub fn is_table_separator(t: &str) -> bool { t.starts_with('|') && t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) }

pub fn build_fact(text: &str, meta: Meta, domain: &str, section: &str, source_file: &str) -> Fact {
    let text = text.trim().to_string();
    let date = meta.seen.clone().or_else(|| find_date(&text));
    let text_hash = text_hash(&text, meta.kind);
    Fact {
        id: meta.id, domain: domain.into(), kind: meta.kind, origin: meta.origin, src: meta.src, seen: meta.seen, until: meta.until,
        section: section.into(), source_file: source_file.into(), page: meta.page, date, text_hash, text,
    }
}

/// Parses bullets and table rows (header rows dropped) outside code fences; tokens and legacy tags honored.
pub fn parse(markdown: &str, source_file: &str, file_domain: &str) -> Vec<Fact> {
    let (mut out, mut section, mut in_fence, mut prev_table) = (vec![], String::new(), false, None);
    for line in markdown.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") { in_fence = !in_fence; prev_table = None; continue; }
        if in_fence { continue; }
        let table_row = prev_table.take();
        if t.starts_with('#') { section = t.trim_start_matches('#').trim().into(); continue; }
        if is_table_separator(t) {
            if let Some(i) = table_row { out.truncate(i); }
            continue;
        }
        let Some(body) = line_body(t) else { continue };
        if t.starts_with('|') { prev_table = Some(out.len()); }
        let (body, meta) = split_tokens(&body);
        let (tag, text) = split_tag(body);
        let text = text.trim();
        if text.is_empty() { prev_table = None; continue; }
        out.push(build_fact(text, meta, tag.as_deref().unwrap_or(file_domain), &section, source_file));
    }
    out
}

pub fn normalize(text: &str) -> String {
    let mut t = text.trim();
    for (open, close) in [("（", "）"), ("(", ")")] {
        if let Some(s) = t.strip_suffix(close) && let Some(i) = s.rfind(open) && find_date(&s[i..]).is_some() { t = s[..i].trim_end(); }
    }
    t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// A text prepared for [`near_duplicate`], for callers comparing one text with many.
pub struct DupKey { norm: String, bigrams: BTreeSet<(char, char)> }

impl DupKey {
    pub fn new(text: &str) -> Self {
        let norm = normalize(text);
        let bigrams = norm.chars().collect::<Vec<_>>().windows(2).map(|w| (w[0], w[1])).collect();
        Self { norm, bigrams }
    }

    pub fn near(&self, other: &Self) -> bool {
        if self.norm.is_empty() || other.norm.is_empty() { return false; }
        if self.norm == other.norm { return true; }
        let union = self.bigrams.union(&other.bigrams).count();
        union > 0 && self.bigrams.intersection(&other.bigrams).count() as f64 / union as f64 >= NEAR_DUP_JACCARD
    }
}

pub fn near_duplicate(a: &str, b: &str) -> bool { DupKey::new(a).near(&DupKey::new(b)) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_trip_and_hash_ignores_metadata() {
        let line = "- 张三负责 X 系统前端 `mem:a1b2c3d4` `kind:person` `by:inbound` `src:om_1` `src:wx3:abc` `seen:2026-12-08` `until:2027-03-31`";
        let facts = parse(&format!("## 人物\n{line}\n"), "f.md", "studio");
        let f = &facts[0];
        assert_eq!((f.text.as_str(), f.id.as_deref(), f.kind, f.origin), ("张三负责 X 系统前端", Some("a1b2c3d4"), Some(FactKind::Person), Some(Origin::Inbound)));
        assert_eq!((f.src.clone(), f.seen.as_deref(), f.until.as_deref(), f.domain.as_str()), (vec!["om_1".to_string(), "wx3:abc".into()], Some("2026-12-08"), Some("2027-03-31"), "studio"));
        assert_eq!(f.to_line(), line);
        assert_eq!(parse(&format!("## 人物\n{}", f.to_line()), "f.md", "studio")[0], *f);
        let mut touched = f.clone();
        (touched.seen, touched.src) = (Some("2026-12-09".into()), vec![]);
        assert_eq!(text_hash(&touched.text, touched.kind), f.text_hash);
        assert_ne!(text_hash(&f.text, Some(FactKind::Fact)), f.text_hash);
        assert_eq!(strip_line_tokens(line), "- 张三负责 X 系统前端");
        assert_eq!(strip_line_tokens("| 2026-12-05 | System | 决定 `mem:0011aabb` `kind:rule` |"), "| 2026-12-05 | System | 决定 |");
    }

    #[test]
    fn legacy_lines_and_unknown_backticks_are_tolerated() {
        let facts = parse("## 偏好\n- [personal] 不喝咖啡（2026-12-07）\n- 关注 `demo-bi` 项目 `due:2026-12-01`\n- 坏 token `kind:alien`\n| 日期 | 域 |\n| --- | --- |\n| 2026-12-05 | System `mem:0011aabb` `kind:rule` |\n", "m.md", "all");
        assert_eq!((facts[0].domain.as_str(), facts[0].text.as_str(), facts[0].kind, facts[0].date.as_deref()), ("personal", "不喝咖啡（2026-12-07）", None, Some("2026-12-07")));
        assert_eq!(facts[1].text, "关注 `demo-bi` 项目 `due:2026-12-01`");
        assert_eq!(facts[2].text, "坏 token `kind:alien`");
        assert_eq!((facts[3].text.as_str(), facts[3].kind), ("2026-12-05 | System", Some(FactKind::Rule)));
        assert_eq!(facts.len(), 4);
        assert_eq!(split_legacy_date("事实（2026-12-01）"), ("事实", Some("2026-12-01".into())));
        assert_eq!(mem_id("不喝咖啡"), mem_id("**不喝咖啡**（2025-01-01）"));
    }

    #[test]
    fn until_expiry() {
        let f = parse("- 临时事项 `kind:fact` `until:2026-12-01`", "x", "all").remove(0);
        assert!(f.expired(parse_day("2026-12-02").unwrap()) && !f.expired(parse_day("2026-12-01").unwrap()));
    }

    #[test]
    fn near_duplicates_detected_by_normalized_equality_or_bigram_jaccard() {
        assert!(near_duplicate("不喝咖啡，只喝茶（2026-12-07）", "**不喝咖啡 只喝茶**") && near_duplicate("Prefers TEA over coffee", "prefers tea over coffee (2025-01-01)"));
        assert!(!near_duplicate("不喝咖啡", "不喝茶") && !near_duplicate("", "x"));
    }

    #[test]
    fn entity_page_format_slugs_links_and_page_token() {
        assert_eq!(slugify("Zhang San"), "zhang-san");
        assert_eq!(slugify("  Project X-2 "), "project-x-2");
        let cjk = slugify("张三");
        assert!(cjk.starts_with("p-") && cjk.len() == 10 && valid_slug(&cjk) && slugify("张三") == cjk);
        assert!(slugify("a").starts_with("p-"));
        assert_eq!(slugify("../../etc/passwd"), "etc-passwd", "path characters never survive into a slug");
        for bad in ["", "-a", "a-", "A", "a/b", "..", "a.b", "a b", &"x".repeat(49)] { assert!(!valid_slug(bad), "{bad}"); }
        assert!(valid_page_key("people/zhang-san") && valid_page_key("projects/p-0a1b2c3d"));
        for bad in ["people/../x", "people/", "person/x", "people/x/y", "../people/x", "people"] { assert!(!valid_page_key(bad), "{bad}"); }
        assert_eq!(Entity::of_key("projects/x"), Some(Entity::Project));
        let index = index_text("people/zhang-san", "张三", "负责前端");
        assert_eq!(index, "[[people/zhang-san]] 张三：负责前端");
        assert_eq!(page_link(&index), Some(("people/zhang-san", "张三：负责前端")));
        assert_eq!(page_link("[[people/../x]] y"), None);
        assert_eq!(split_tag(&index), (None, index.as_str()), "a link is not a legacy tag");
        let page = new_page("张三", "前端负责人", &["- a `mem:0a000001`".into(), "- b".into()]);
        assert_eq!(page, "# 张三\n\n> 前端负责人\n\n- a `mem:0a000001`\n- b\n");
        assert_eq!(page_header(&page), ("张三".into(), "前端负责人".into()));
        assert_eq!(page_header(&new_page("李四", "", &[])), ("李四".into(), String::new()));
        let facts = parse(&page, "p.md", "work");
        assert_eq!((facts.len(), facts[0].section.as_str()), (2, "张三"), "page lines sit under the page title");
        // The archive-only `page:` token round-trips and is validated like other tokens.
        let line = "- 王五负责测试 `mem:0a000002` `kind:person` `page:people/wang-wu`";
        let f = parse(line, "a.md", "work").remove(0);
        assert_eq!((f.text.as_str(), f.page.as_deref()), ("王五负责测试", Some("people/wang-wu")));
        assert_eq!(split_tokens("x `page:people/../etc`").0, "x `page:people/../etc`");
        let (_, meta) = split_tokens(line.trim_start_matches("- "));
        assert_eq!(format!("- 王五负责测试{}", meta.suffix()), line);
    }
}
