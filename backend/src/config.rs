//! Domain aliases and ordered chat rules. Configuration never comes from query parameters.
use crate::{files::Files, store::StoreError};
use fancy_regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, path::{Component, Path, PathBuf}};

/// Longest `reply_style` of a domain, in characters.
pub const MAX_REPLY_STYLE_CHARS: usize = 300;
pub const RESERVED: [&str; 7] = ["all", "feishu", "manual", "noise", "other", "todo", "wechat"];
/// Built-in name of the catch-all WeChat bucket, used when `inbox/wechat/buckets.json` sets no
/// `default_bucket` (override it there). Existing snapshots tagged with this name keep working.
pub const FALLBACK_BUCKET: &str = "私聊";
/// `default_bucket` of a buckets.json document, or [`FALLBACK_BUCKET`] when unset.
pub fn default_bucket_name(raw: &Value) -> String {
    raw["default_bucket"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(FALLBACK_BUCKET).into()
}
/// Built-in copy of `config/<name>.example.json`. Examples are code, not data: they ship inside the binary and are
/// never read from the data root (which may live outside the checkout).
pub fn example(name: &str) -> Option<&'static str> {
    Some(match name {
        "brain" => include_str!("../../config/brain.example.json"),
        "events" => include_str!("../../config/events.example.json"),
        _ => return None,
    })
}
/// Built-in registry of a data root without `config/domains.json`: one default `personal` pool (isolation normal),
/// labelled in the root's locale. The file is only written once the owner customises it or adds a second domain.
pub fn builtin_domains(root: &Path) -> Value {
    let label = match crate::runtime::locale(root) { crate::i18n::Locale::ZhCn => "个人", crate::i18n::Locale::En => "Personal" };
    serde_json::json!({"version": 1, "domains": [{
        "id": "personal", "label": label, "color": "#d97706", "inbox_dir": "inbox/personal", "isolation": "normal",
        "work": false, "is_default": true, "calendar": true, "description": "",
    }]})
}
pub const WATCHED: [&str; 3] = ["config/domains.json", "inbox/wechat/buckets.json", "config/sources.json"];

fn invalid(field: impl Into<String>, message: impl Into<String>) -> StoreError {
    StoreError::Config { field: field.into(), message: message.into() }
}

fn field<'a>(raw: &'a Value, key: &str, at: &str) -> Result<Option<&'a str>, StoreError> {
    match &raw[key] {
        Value::Null => Ok(None),
        Value::String(s) if !s.trim().is_empty() => Ok(Some(s.trim())),
        _ => Err(invalid(format!("{at}.{key}"), match key {
            "label" | "short_label" | "brief_tag" => "名称不能为空字符串（留空请删除该字段或传 null）".into(),
            _ => format!("{key} 必须是非空字符串"),
        })),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Isolation { Normal, Strict }

#[derive(Debug, Clone, Serialize)]
pub struct Domain {
    pub id: String, pub label: String, pub short_label: String, pub brief_tag: String,
    pub color: String, pub aliases: Vec<String>,
    #[serde(rename = "inbox_dir")] pub inbox: String,
    pub isolation: Isolation, pub work: bool, pub is_default: bool, pub description: String,
    /// Owner's system calendar (`zeno_calendar_events`) is readable from runs bound to this domain.
    /// When no domain sets `calendar: true`, only the default domain gets it.
    #[serde(skip_serializing_if = "std::ops::Not::not")] pub calendar: bool,
    /// Owner's requirement for messages drafted from this workspace (`draft_compose`); empty = none, and then not written.
    #[serde(skip_serializing_if = "String::is_empty")] pub reply_style: String,
    #[serde(skip)] pub inbox_key: String,
}

#[derive(Clone)]
pub struct Domains { pub domains: Vec<Domain>, aliases: HashMap<String, String> }

impl Domains {
    pub fn load(root: &Path, files: &mut Files) -> Result<Self, StoreError> {
        let raw = match files.read(&root.join("config/domains.json")) {
            Ok(raw) if raw.is_null() => return Self::parse(&builtin_domains(root)),
            Ok(raw) => raw,
            Err(StoreError::Json) => return Err(invalid("config/domains.json", "config/domains.json 不是合法 JSON，请先手动修复该文件")),
            Err(e) => return Err(e),
        };
        Self::parse(&raw)
    }

    pub fn parse(raw: &Value) -> Result<Self, StoreError> {
        let list = raw["domains"].as_array().filter(|v| !v.is_empty())
            .ok_or_else(|| invalid("domains", "domains 必须是非空数组（至少保留一个域）"))?;
        let (mut domains, mut aliases, mut labels, mut ids, mut defaults) =
            (Vec::new(), HashMap::<String, String>::new(), Vec::new(), HashSet::new(), vec![]);
        for (i, raw) in list.iter().enumerate() {
            let at = format!("domains[{i}]");
            if !raw.is_object() { return Err(invalid(&at, format!("第 {} 个域必须是对象", i + 1))); }
            let id = raw["id"].as_str().unwrap_or("");
            if id.is_empty() || id.len() > 32 || !id.as_bytes()[0].is_ascii_lowercase()
                || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                return Err(invalid(format!("{at}.id"), format!("域 ID「{id}」不合法：须以小写字母开头，只含小写字母、数字和连字符，最长 32 位")));
            }
            if RESERVED.contains(&id) { return Err(invalid(format!("{at}.id"), format!("域 ID「{id}」是保留字，请换一个"))); }
            if !ids.insert(id) { return Err(invalid(format!("{at}.id"), format!("域 ID「{id}」重复"))); }
            for k in ["is_default", "work", "calendar"] {
                if !raw[k].is_null() && !raw[k].is_boolean() { return Err(invalid(format!("{at}.{k}"), format!("{k} 必须是 true 或 false"))); }
            }
            if raw["is_default"] == true { defaults.push(i); }
            let label = field(raw, "label", &at)?.unwrap_or(id);
            let short = field(raw, "short_label", &at)?.unwrap_or(label);
            let brief = field(raw, "brief_tag", &at)?.unwrap_or(short);
            let color = field(raw, "color", &at)?.unwrap_or("#64748b");
            if color.len() != 7 || !color.starts_with('#') || !color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) {
                return Err(invalid(format!("{at}.color"), "颜色必须是 #rrggbb 形式（如 #2563eb）"));
            }
            let isolation = match field(raw, "isolation", &at)?.unwrap_or("normal") {
                "normal" => Isolation::Normal, "strict" => Isolation::Strict,
                _ => return Err(invalid(format!("{at}.isolation"), "isolation 必须是 normal 或 strict")),
            };
            if !raw["description"].is_null() && !raw["description"].is_string() {
                return Err(invalid(format!("{at}.description"), "description 必须是字符串"));
            }
            let reply_style = match &raw["reply_style"] {
                Value::Null => String::new(),
                Value::String(v) => v.replace("\r\n", "\n").trim().to_string(),
                _ => return Err(invalid(format!("{at}.reply_style"), "reply_style 必须是字符串")),
            };
            if reply_style.chars().count() > MAX_REPLY_STYLE_CHARS {
                return Err(invalid(format!("{at}.reply_style"), format!("回复要求超过 {MAX_REPLY_STYLE_CHARS} 字")));
            }
            let inbox = field(raw, "inbox_dir", &at)?.map_or_else(|| format!("inbox/{id}"), str::to_string);
            let path = Path::new(&inbox);
            if path.is_absolute() || path.components().any(|p| p == Component::ParentDir) {
                return Err(invalid(format!("{at}.inbox_dir"), format!("inbox_dir「{inbox}」必须是 Zeno 根目录下的相对路径，且不能包含 ..")));
            }
            // `inbox/<name>[/…]`, never `inbox/` itself or the WeChat history dir: merges and deletes move / remove it.
            let parts: Vec<_> = path.components().collect();
            let normal = |c: &Component| matches!(c, Component::Normal(_));
            if parts.len() < 2 || !parts.iter().all(normal) || parts[0].as_os_str() != "inbox" || parts[1].as_os_str().eq_ignore_ascii_case("wechat") {
                return Err(invalid(format!("{at}.inbox_dir"), format!("inbox_dir「{inbox}」必须位于 inbox/ 之下（如 inbox/{id}），且不能是 inbox/wechat")));
            }
            let inbox_key = path.file_name().and_then(|p| p.to_str()).unwrap_or("").to_string();
            let mut pub_aliases: Vec<&str> = Vec::new();
            if !raw["aliases"].is_null() {
                let bad = || invalid(format!("{at}.aliases"), "aliases 必须是非空字符串组成的数组");
                for a in raw["aliases"].as_array().ok_or_else(bad)? {
                    let a = a.as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(bad)?;
                    if !pub_aliases.contains(&a) { pub_aliases.push(a); }
                }
            }
            for sp in [id, brief, short].into_iter().chain(pub_aliases.iter().copied()) {
                let key = sp.trim().to_lowercase();
                if let Some(owner) = aliases.get(&key).filter(|o| *o != id) {
                    return Err(invalid(&at, format!("写法「{sp}」同时指向域「{owner}」和「{id}」（ID / 别名 / 简报标签冲突）")));
                }
                aliases.insert(key, id.into());
            }
            labels.push((label, id));
            domains.push(Domain {
                id: id.into(), label: label.into(), short_label: short.into(), brief_tag: brief.into(),
                color: color.into(), aliases: pub_aliases.iter().map(|a| (*a).into()).collect(),
                inbox, isolation, work: raw["work"] == true, is_default: raw["is_default"] == true,
                calendar: raw["calendar"] == true,
                description: raw["description"].as_str().unwrap_or("").trim().into(), reply_style, inbox_key,
            });
        }
        if defaults.len() != 1 {
            return Err(invalid(format!("domains[{}].is_default", defaults.get(1).copied().unwrap_or(0)),
                format!("必须恰好有一个默认域（is_default），当前 {} 个", defaults.len())));
        }
        for (label, id) in labels { aliases.entry(label.trim().to_lowercase()).or_insert_with(|| id.into()); }
        Ok(Self { domains, aliases })
    }

    pub fn default_domain(&self) -> &Domain { self.domains.iter().find(|d| d.is_default).unwrap() }
    /// Whether runs bound to `id` may read the owner's calendar: domains flagged `calendar: true`,
    /// or the default domain when none is flagged.
    pub fn calendar_allowed(&self, id: &str) -> bool {
        if self.domains.iter().any(|d| d.calendar) { self.domains.iter().any(|d| d.calendar && d.id == id) }
        else { self.default_domain().id == id }
    }
    pub fn resolve(&self, raw: &str) -> Option<String> { self.aliases.get(&raw.trim().to_lowercase()).cloned() }
    /// Whether `id` (canonical) is an `isolation: strict` workspace.
    pub fn is_strict(&self, id: &str) -> bool { self.domains.iter().any(|d| d.id == id && d.isolation == Isolation::Strict) }
    /// Domain of a collected message's `domain` field (id / alias / inbox key); empty → the default domain.
    pub fn message_domain(&self, raw: &str) -> Option<String> {
        if raw.is_empty() { return Some(self.default_domain().id.clone()); }
        self.resolve(raw).or_else(|| self.domains.iter().find(|d| d.inbox_key == raw).map(|d| d.id.clone()))
    }
}

enum Matcher { Literal(String), Regex(Box<Regex>) }
pub struct Pattern { pub source: String, matcher: Matcher }

impl Pattern {
    pub fn compile(value: &str) -> Result<Option<Self>, StoreError> {
        let value = value.trim();
        if value.is_empty() { return Ok(None); }
        let matcher = match value.strip_prefix("re:") {
            Some(pat) => Matcher::Regex(Box::new(Regex::new(&format!("(?i){pat}")).map_err(|_| StoreError::UnsupportedRule)?)),
            None => Matcher::Literal(value.to_lowercase()),
        };
        Ok(Some(Self { source: value.into(), matcher }))
    }

    pub fn matches(&self, value: &str) -> Result<bool, StoreError> {
        match &self.matcher {
            Matcher::Literal(pat) => Ok(value.to_lowercase().contains(pat)),
            Matcher::Regex(pat) => pat.is_match(value).map_err(|_| StoreError::UnsupportedRule),
        }
    }

    pub fn matches_with_lower(&self, value: &str, lower: &str) -> Result<bool, StoreError> {
        match &self.matcher {
            Matcher::Literal(pat) => Ok(lower.contains(pat)),
            Matcher::Regex(pat) => pat.is_match(value).map_err(|_| StoreError::UnsupportedRule),
        }
    }
}

pub struct ScopedRule { pub chat: Vec<Pattern>, pub content: Vec<Pattern> }
pub struct Bucket { pub name: String, pub domain: String, pub chat: Vec<Pattern>, pub content: Vec<Pattern>, pub scoped: Vec<ScopedRule> }

#[derive(Default)]
pub struct Rules {
    pub ignored: Vec<Pattern>, pub denied: Vec<Pattern>, pub mention_only: Vec<Pattern>,
    pub buckets: Vec<Bucket>, pub default_bucket: String,
}

fn patterns(v: &Value) -> Result<Vec<Pattern>, StoreError> {
    if v.is_null() { return Ok(vec![]); }
    let mut out = vec![];
    for p in v.as_array().ok_or(StoreError::UnsupportedRule)? {
        if let Some(p) = Pattern::compile(p.as_str().ok_or(StoreError::UnsupportedRule)?)? { out.push(p); }
    }
    Ok(out)
}

fn first_match_lower<'a>(pats: &'a [Pattern], text: &str, lower: &str) -> Result<Option<&'a Pattern>, StoreError> {
    for p in pats { if p.matches_with_lower(text, lower)? { return Ok(Some(p)); } }
    Ok(None)
}

impl Rules {
    pub fn parse(raw: &Value) -> Result<Self, StoreError> {
        if !raw.is_null() && !raw.is_object() { return Err(StoreError::UnsupportedRule); }
        let mut buckets = Vec::new();
        if !raw["buckets"].is_null() {
            for (name, b) in raw["buckets"].as_object().ok_or(StoreError::UnsupportedRule)? {
                let domain = match &b["domain"] { Value::Null => "", Value::String(s) => s, _ => return Err(StoreError::UnsupportedRule) };
                let mut scoped = vec![];
                if !b["scoped_rules"].is_null() {
                    for r in b["scoped_rules"].as_array().ok_or(StoreError::UnsupportedRule)? {
                        if !r.is_object() { return Err(StoreError::UnsupportedRule); }
                        scoped.push(ScopedRule { chat: patterns(&r["chat_keywords"])?, content: patterns(&r["content_keywords"])? });
                    }
                }
                buckets.push(Bucket {
                    name: name.clone(), domain: domain.into(),
                    chat: patterns(&b["chat_keywords"])?, content: patterns(&b["content_keywords"])?, scoped,
                });
            }
        }
        Ok(Self {
            ignored: patterns(&raw["ignore_chats"])?, denied: vec![], mention_only: vec![], buckets,
            default_bucket: default_bucket_name(raw),
        })
    }

    pub fn with_policy(mut self, policy: &Value) -> Result<Self, StoreError> {
        if !policy.is_null() && !policy.is_object() { return Err(StoreError::UnsupportedRule); }
        let defaults = crate::wechat_policy::policy_defaults();
        let list = |k: &str| patterns(if policy.get(k).is_some_and(|v| !v.is_null()) { &policy[k] } else { &defaults[k] });
        self.denied = list("deny_chats")?;
        self.mention_only = list("mention_only_chats")?;
        Ok(self)
    }

    pub fn load(root: &Path, files: &mut Files) -> Result<Self, StoreError> {
        let rules = Self::parse(&*files.read(&root.join("inbox/wechat/buckets.json"))?)?;
        let path = policy_path(root, files)?;
        let policy = files.read(&path)?;
        rules.with_policy(&policy)
    }

    pub fn ignored(&self, chat: &str) -> Result<Option<&Pattern>, StoreError> {
        let lower = chat.to_lowercase();
        self.ignored_lower(chat, &lower)
    }

    fn ignored_lower(&self, chat: &str, lower: &str) -> Result<Option<&Pattern>, StoreError> {
        if let Some(p) = first_match_lower(&self.ignored, chat, lower)? { return Ok(Some(p)); }
        if let Some(p) = first_match_lower(&self.denied, chat, lower)? {
            return Ok(if first_match_lower(&self.mention_only, chat, lower)?.is_some() { None } else { Some(p) });
        }
        Ok(None)
    }

    pub fn chat_bucket(&self, chat: &str) -> Result<Option<(&Bucket, &Pattern)>, StoreError> {
        let lower = chat.to_lowercase();
        self.chat_bucket_lower(chat, &lower)
    }

    fn chat_bucket_lower(&self, chat: &str, lower: &str) -> Result<Option<(&Bucket, &Pattern)>, StoreError> {
        for b in &self.buckets { if let Some(p) = first_match_lower(&b.chat, chat, lower)? { return Ok(Some((b, p))); } }
        Ok(None)
    }

    pub fn domain(&self, chat: &str) -> Result<Option<String>, StoreError> {
        if chat.is_empty() { return Ok(Some(String::new())); }
        let lower = chat.to_lowercase();
        if self.ignored_lower(chat, &lower)?.is_some() { return Ok(None); }
        Ok(Some(self.chat_bucket_lower(chat, &lower)?.map_or_else(String::new, |(b, _)| b.domain.clone())))
    }
}

/// [`crate::wechat_policy::policy_path`] through the file cache.
pub fn policy_path(root: &Path, files: &mut Files) -> Result<PathBuf, StoreError> {
    let sources = files.read(&root.join("config/sources.json"));
    crate::wechat_policy::migration::ready(root, sources.as_deref().map_err(|e| format!("config/sources.json: {e}")))
        .map_err(|message| invalid("wechat", message))?;
    Ok(crate::wechat_policy::path(root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::atomic_write;
    use serde_json::json;

    #[test]
    fn patterns_domains_and_policy_precedence() {
        for (raw, text, exp) in [
            (r"re:DEMO\s*STUDIO", "demo studio 设计群", true), (r"re:SideProject.*(合作|对接)", "sideproject 对接群", true),
            (r"re:\bdmo\s*\d+", "DMO 12", true), (r"re:\bdmo\s*\d+", "admo 12", false),
            (r"re:^Acme.*(项目|研发|测试)", "ACME 研发", true), (r"re:^Acme.*(项目|研发|测试)", "x Acme 研发", false),
            (r"re:^DMO\s*\d+.*(商务|对接|服务|咨询|SaaS|需求)", "DMO3 商务群", true),
            (r"re:^DMO\s*\d+.*(商务|对接|服务|咨询|SaaS|需求)", "dmo 7 saas", true),
            (r"re:示例科技.*(合作|对接|售前|客户)", "示例科技客户群", true),
        ] { assert_eq!(Pattern::compile(raw).unwrap().unwrap().matches(text).unwrap(), exp); }
        for lit in ["二手群", "会员群", "店长", "技术交流群", "熟客群", "福利群", "租户群", "租房", "美团外卖", "补货通知"] {
            let p = Pattern::compile(lit).unwrap().unwrap();
            assert!(p.matches(&format!("某{lit}1")).unwrap() && !p.matches("无关").unwrap());
        }
        assert!(Pattern::compile("  ").unwrap().is_none() && Pattern::compile("re:(").is_err());

        for (doc, exp) in [
            (json!({"domains":[]}), "domains"),
            (json!({"domains":[{"id":"Bad","is_default":true}]}), "domains[0].id"),
            (json!({"domains":[{"id":"all","is_default":true}]}), "domains[0].id"),
            (json!({"domains":[{"id":"a","is_default":true,"color":"red"}]}), "domains[0].color"),
            (json!({"domains":[{"id":"a","is_default":true,"label":" "}]}), "domains[0].label"),
            (json!({"domains":[{"id":"a","is_default":true},{"id":"b","aliases":["A"]}]}), "domains[1]"),
            (json!({"domains":[{"id":"a","is_default":true},{"id":"b","is_default":true}]}), "domains[1].is_default"),
            (json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"."}]}), "domains[0].inbox_dir"),
            (json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"state"}]}), "domains[0].inbox_dir"),
            (json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"inbox"}]}), "domains[0].inbox_dir"),
            (json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"inbox/"}]}), "domains[0].inbox_dir"),
            (json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"./inbox/a"}]}), "domains[0].inbox_dir"),
            (json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"inbox/wechat"}]}), "domains[0].inbox_dir"),
            (json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"inbox/WeChat/a"}]}), "domains[0].inbox_dir"),
        ] { assert!(matches!(Domains::parse(&doc), Err(StoreError::Config { field, .. }) if field == exp)); }
        let reg = Domains::parse(&json!({"domains":[{"id":"a","is_default":true,"inbox_dir":"inbox/lab/"},{"id":"b","inbox_dir":"inbox/x/studio"}]})).unwrap();
        assert_eq!((reg.domains[0].inbox.as_str(), reg.domains[0].inbox_key.as_str(), reg.domains[1].inbox.as_str()), ("inbox/lab/", "lab", "inbox/x/studio"));
        let reg = Domains::parse(&json!({"domains":[{"id":"a","label":"Alpha","aliases":["Side"],"is_default":true}]})).unwrap();
        assert_eq!((reg.resolve(" side ").as_deref(), reg.resolve("alpha").as_deref(), reg.resolve("b")), (Some("a"), Some("a"), None));

        let root = tempfile::tempdir().unwrap();
        let mut files = Files::default();
        atomic_write(&root.path().join("config/domains.example.json"), br#"{"domains":[{"id":"a","is_default":true}]}"#).unwrap();
        // No domains.json: the built-in single `personal` pool (normal isolation, default), not the stray example.
        let reg = Domains::load(root.path(), &mut files).unwrap();
        assert_eq!((reg.domains.len(), reg.default_domain().id.as_str(), reg.domains[0].isolation, reg.domains[0].label.as_str()), (1, "personal", Isolation::Normal, "个人"));
        assert!(reg.domains[0].calendar && !reg.domains[0].work && reg.domains[0].inbox == "inbox/personal");
        atomic_write(&root.path().join("inbox/wechat/buckets.example.json"), br#"{"buckets":{"x":{"domain":"a"}}}"#).unwrap();
        atomic_write(&root.path().join("config/wechat_policy.example.json"), br#"{"deny_chats":["x"]}"#).unwrap();
        let rules = Rules::load(root.path(), &mut files).unwrap();
        assert!(rules.ignored.is_empty() && rules.buckets.is_empty() && rules.ignored("x").unwrap().is_none() && rules.ignored("微信团队").unwrap().is_some());
        atomic_write(&root.path().join("inbox/wechat/buckets.json"), b"{").unwrap();
        assert!(Rules::load(root.path(), &mut files).is_err());

        atomic_write(&root.path().join("inbox/wechat/buckets.json"), br#"{"ignore_chats":["legacy"],"buckets":{"w":{"domain":"a","chat_keywords":["family"]}}}"#).unwrap();
        atomic_write(&root.path().join("config/wechat_policy.json"), br#"{"deny_chats":["re:^family","boss"],"mention_only_chats":["boss"]}"#).unwrap();
        let rules = Rules::load(root.path(), &mut files).unwrap();
        assert_eq!((rules.domain("Family group").unwrap(), rules.domain("legacy chat").unwrap(), rules.domain("boss").unwrap(), rules.domain("my family").unwrap()),
            (None, None, Some(String::new()), Some("a".into())));
        assert!(rules.ignored("微信团队").unwrap().is_none());
    }
}
