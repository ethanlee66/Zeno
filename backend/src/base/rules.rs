//! Ordered WeChat routing, validation and optimistic atomic updates.
use crate::base::{config::{Domains, Pattern, Rules, ScopedRule}, util::{self, Result, s}};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub type Fielded<T> = std::result::Result<T, (String, String)>;

pub fn path(root: &Path) -> PathBuf { root.join("inbox/wechat/buckets.json") }
pub fn load(root: &Path) -> Result<Value> { Ok(util::read_json_opt(&path(root))?.unwrap_or_else(|| json!({}))) }
pub fn compile(raw: &Value) -> Result<Rules> { Rules::parse(raw).map_err(|e| format!("buckets.json 规则无效：{e}")) }
pub fn version(root: &Path) -> Result<String> { Ok(util::sha(util::read(&path(root))?, 16)) }

pub fn compile_with(raw: &Value, policy: &Path) -> Result<Rules> {
    let doc = util::read_json_opt(policy)?.unwrap_or(Value::Null);
    compile(raw)?.with_policy(&doc).map_err(|e| format!("微信隐私策略 deny_chats / mention_only_chats 无效：{e}"))
}
pub fn compile_for(root: &Path, raw: &Value) -> Result<Rules> {
    compile_with(raw, &crate::base::wechat_policy::policy_path(root)?)
}

fn ignored_result(msg: &Value, rules: &Rules) -> Result<Option<Value>> {
    Ok(rules.ignored(&s(&msg["chat_name"])).map_err(|e| e.to_string())?.map(|p| {
        json!({"ignored":true,"bucket":null,"domain":null,"matched_keyword":p.source,"matched_on":"ignore"})
    }))
}

fn first_match<'a>(patterns: &'a [Pattern], text: &str, lower: &str) -> Result<Option<&'a Pattern>> {
    for kw in patterns { if kw.matches_with_lower(text, lower).map_err(|e| e.to_string())? { return Ok(Some(kw)); } }
    Ok(None)
}

fn first_scoped<'a>(scoped: &'a [ScopedRule], chat: &str, chat_lower: &str, content: &str, content_lower: &str) -> Result<Option<&'a Pattern>> {
    for r in scoped {
        if first_match(&r.chat, chat, chat_lower)?.is_some() && let Some(kw) = first_match(&r.content, content, content_lower)? { return Ok(Some(kw)); }
    }
    Ok(None)
}

/// Canonical domain of a bucket's `domain` spelling (empty = the default domain).
pub fn resolve_domain(reg: &Domains, spelling: &str) -> Option<String> {
    if spelling.trim().is_empty() { Some(reg.default_domain().id.clone()) } else { reg.resolve(spelling) }
}

pub fn classify(root: &Path, msg: &Value, rules: &Rules, explicit: bool) -> Result<Value> {
    if let Some(ignored) = ignored_result(msg, rules)? { return Ok(ignored); }
    classify_with(&*crate::base::perf_cache::domains(root)?, msg, rules, explicit)
}

pub fn classify_with(reg: &Domains, msg: &Value, rules: &Rules, explicit: bool) -> Result<Value> {
    if let Some(ignored) = ignored_result(msg, rules)? { return Ok(ignored); }
    let (chat, content, fallback) = (s(&msg["chat_name"]), s(&msg["content"]), &reg.default_domain().id);
    let result = |name: &str, kw: Value, on: &str| {
        let dom = rules.buckets.iter().find(|b| b.name == name).map(|b| b.domain.as_str()).filter(|d| !d.is_empty()).unwrap_or(fallback);
        json!({"ignored":false,"bucket":name,"domain":dom,"matched_keyword":kw,"matched_on":on})
    };
    if explicit {
        let name = s(&msg["bucket"]);
        if rules.buckets.iter().any(|b| b.name == name) { return Ok(result(&name, Value::Null, "explicit")); }
    }
    let content_lower = if content.is_empty() { String::new() } else { content.to_lowercase() };
    if !chat.is_empty() {
        let chat_lower = chat.to_lowercase();
        for b in &rules.buckets {
            if let Some(kw) = first_match(&b.chat, &chat, &chat_lower)? { return Ok(result(&b.name, json!(kw.source), "chat")); }
        }
        if !content.is_empty() {
            for b in &rules.buckets {
                if let Some(kw) = first_scoped(&b.scoped, &chat, &chat_lower, &content, &content_lower)? { return Ok(result(&b.name, json!(kw.source), "scoped")); }
            }
        }
    }
    if !content.is_empty() {
        for b in &rules.buckets {
            if let Some(kw) = first_match(&b.content, &content, &content_lower)? { return Ok(result(&b.name, json!(kw.source), "content")); }
        }
    }
    Ok(result(&rules.default_bucket, Value::Null, "default"))
}

fn patterns(raw: &Value, where_: &str) -> Result<Value> {
    if raw.is_null() { return Ok(json!([])); }
    let values = raw.as_array().ok_or_else(|| format!("{where_} 必须是字符串数组"))?;
    if values.len() > 500 { return Err(format!("{where_} 最多 500 项")); }
    let mut out = vec![];
    for (i, v) in values.iter().enumerate() {
        let pat = v.as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("{where_}[{i}] 必须是非空字符串"))?;
        if pat.chars().count() > 200 { return Err(format!("{where_}[{i}] 过长（最多 200 字符）")); }
        if pat.strip_prefix("re:").is_some_and(|s| s.trim().is_empty()) { return Err(format!("{where_}[{i}] re: 正则不能为空")); }
        Pattern::compile(pat).map_err(|e| format!("{where_}[{i}] 正则无法编译: {}", e.code()))?;
        let val = json!(pat);
        if !out.contains(&val) { out.push(val); }
    }
    Ok(json!(out))
}

fn scoped_rules(raw: &Value, where_: &str) -> Result<Value> {
    if raw.is_null() { return Ok(json!([])); }
    let rules = raw.as_array().ok_or_else(|| format!("{where_} 必须是数组"))?;
    if rules.len() > 50 { return Err(format!("{where_} 最多 50 条")); }
    let mut out = vec![];
    for (i, rule) in rules.iter().enumerate() {
        if !rule.is_object() { return Err(format!("{where_}[{i}] 必须是对象")); }
        let chat = patterns(&rule["chat_keywords"], &format!("{where_}[{i}].chat_keywords"))?;
        let content = patterns(&rule["content_keywords"], &format!("{where_}[{i}].content_keywords"))?;
        if chat.as_array().is_none_or(Vec::is_empty) || content.as_array().is_none_or(Vec::is_empty) {
            return Err(format!("{where_}[{i}] 的 chat_keywords 与 content_keywords 均不能为空"));
        }
        out.push(json!({"chat_keywords": chat, "content_keywords": content}));
    }
    Ok(json!(out))
}

pub fn normalize(raw: &Value, reg: &Domains, strict: bool) -> Result<Value> {
    normalize_fields(raw, reg, strict, true).map_err(|(m, _)| m)
}

pub fn normalize_fields(raw: &Value, reg: &Domains, strict: bool, require_default: bool) -> Fielded<Value> {
    let top = |m: &str| (m.to_string(), String::new());
    if strict && !raw.is_object() { return Err(top("buckets 必须是对象")); }
    if strict && !raw["buckets"].is_null() && !raw["buckets"].is_object() { return Err(top("buckets.buckets 必须是对象")); }
    if strict && require_default && raw["buckets"].as_object().is_none_or(Map::is_empty) { return Err(top("buckets.buckets 必须是非空对象")); }
    let mut buckets = Map::new();
    for (name, b) in raw["buckets"].as_object().into_iter().flatten() {
        let name = name.trim();
        let valid = (|| -> Fielded<Value> {
            if name.is_empty() { return Err(top("微信分流规则名称不能为空")); }
            if buckets.contains_key(name) { return Err((format!("微信分流规则名称重复: {name}"), name.into())); }
            if !b.is_object() { return Err((format!("微信分流规则「{name}」必须是对象"), name.into())); }
            let domain = s(&b["domain"]).trim().to_string();
            if reg.resolve(&domain).is_none() {
                let valid: Vec<_> = reg.domains.iter().flat_map(|d| std::iter::once(d.id.as_str()).chain(d.aliases.iter().map(String::as_str))).collect();
                return Err((format!("微信分流规则「{name}」的工作区（domain）必须是 {} 之一", valid.join(" / ")), format!("{name}.domain")));
            }
            let mut bucket = json!({"domain": domain});
            for key in ["chat_keywords", "content_keywords"] {
                let at = format!("{name}.{key}");
                bucket[key] = patterns(&b[key], &at).map_err(|e| (e, at))?;
            }
            let at = format!("{name}.scoped_rules");
            let scoped = scoped_rules(&b["scoped_rules"], &at).map_err(|e| (e, at))?;
            if scoped.as_array().is_some_and(|a| !a.is_empty()) { bucket["scoped_rules"] = scoped; }
            Ok(bucket)
        })();
        match valid { Ok(v) => { buckets.insert(name.into(), v); } Err(e) if strict => return Err(e), _ => {} }
    }
    let ignore = match patterns(&raw["ignore_chats"], "ignore_chats") {
        Ok(p) => p,
        Err(e) if strict => return Err((e, "ignore_chats".into())),
        _ => json!(raw["ignore_chats"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>()),
    };
    let mut default = s(&raw["default_bucket"]).trim().to_string();
    if strict && require_default {
        if default.is_empty() { return Err(("default_bucket 不能为空".into(), "default_bucket".into())); }
        if !buckets.contains_key(&default) { return Err((format!("default_bucket「{default}」不存在于 buckets 中"), "default_bucket".into())); }
    } else if default.is_empty() && require_default { default = crate::base::config::FALLBACK_BUCKET.into(); }
    Ok(json!({"default_bucket": default, "ignore_chats": ignore, "buckets": buckets}))
}

pub fn sort_by_domain(doc: &Value, reg: &Domains) -> Value {
    let mut out = doc.clone();
    let Some(buckets) = doc["buckets"].as_object() else { return out; };
    let mut entries: Vec<_> = buckets.iter().collect();
    entries.sort_by_key(|(_, b)| resolve_domain(reg, &s(&b["domain"])).and_then(|id| reg.domains.iter().position(|d| d.id == id)).unwrap_or(usize::MAX));
    out["buckets"] = Value::Object(entries.into_iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    out
}

/// The default bucket rule: `preferred` when it routes to the default domain, else the first bucket that does, else a
/// new empty bucket for the default domain (appended to `buckets`).
pub fn pick_default(buckets: &mut Map<String, Value>, reg: &Domains, preferred: &str) -> String {
    let (default_id, preferred) = (&reg.default_domain().id, preferred.trim());
    let in_default = |b: &Value| resolve_domain(reg, &s(&b["domain"])).as_ref() == Some(default_id);
    if buckets.get(preferred).is_some_and(in_default) { return preferred.to_string(); }
    if let Some((name, _)) = buckets.iter().find(|(_, b)| in_default(b)) { return name.clone(); }
    let label = &reg.default_domain().label;
    let (mut name, mut n) = (label.clone(), 1);
    while buckets.contains_key(&name) {
        name = if n == 1 { format!("{label} 默认") } else { format!("{label} 默认{n}") };
        n += 1;
    }
    buckets.insert(name.clone(), json!({"domain": default_id, "chat_keywords": [], "content_keywords": []}));
    name
}

pub fn arrange(doc: &Value, reg: &Domains, preferred: &str) -> Value {
    let mut buckets = doc["buckets"].as_object().cloned().unwrap_or_default();
    let default = pick_default(&mut buckets, reg, preferred);
    let mut out = json!({"default_bucket": default});
    if doc["ignore_chats"].as_array().is_some_and(|a| !a.is_empty()) { out["ignore_chats"] = doc["ignore_chats"].clone(); }
    out["buckets"] = Value::Object(buckets);
    sort_by_domain(&out, reg)
}

pub fn also_matched(reg: &Domains, rules: &Rules, chat: &str, content: &str, primary: Option<&str>) -> Result<Vec<Value>> {
    let mut out = vec![];
    if chat.is_empty() { return Ok(out); }
    let chat_lower = chat.to_lowercase();
    let content_lower = if content.is_empty() { String::new() } else { content.to_lowercase() };
    for b in &rules.buckets {
        let Some(domain) = resolve_domain(reg, &b.domain) else { continue; };
        if primary == Some(domain.as_str()) { continue; }
        let mut hit = first_match(&b.chat, chat, &chat_lower)?.map(|p| p.source.clone());
        if hit.is_none() && !content.is_empty() { hit = first_scoped(&b.scoped, chat, &chat_lower, content, &content_lower)?.map(|p| p.source.clone()); }
        if let Some(kw) = hit { out.push(json!({"bucket": b.name, "domain": domain, "matched_keyword": kw})); }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{base::testkit::root_with_domains, data::todos::Todos};

    fn store(root: &Path, raw: &Value) -> Value {
        let reg = Todos::new(root).registry().unwrap();
        match normalize(raw, &reg, true) {
            Ok(n) => { util::write_json(&path(root), &arrange(&n, &reg, &s(&n["default_bucket"]))).unwrap(); json!({"ok":true}) }
            Err(e) => json!({"ok":false,"code":"invalid","error":e}),
        }
    }
    fn registry() -> Domains {
        Domains::parse(&json!({"domains":[{"id":"home","label":"Home","is_default":true},{"id":"work","label":"Work"},{"id":"side","label":"Side","aliases":["副业"]}]})).unwrap()
    }

    #[test]
    fn ordered_classification_and_conflicting_save() {
        let root = root_with_domains(json!([{"id":"personal","is_default":true}]));
        let raw = json!({"default_bucket":"rest","buckets":{"work":{"domain":"personal","chat_keywords":["work"],"content_keywords":["urgent"]},"rest":{"domain":"personal"}}});
        util::write_json(&root.path().join("config/wechat_policy.json"), &json!({"deny_chats":["ignore"]})).unwrap();
        let rules = compile_for(root.path(), &raw).unwrap();
        assert!(load(root.path()).unwrap() == json!({}) && store(root.path(), &raw)["ok"] == true && load(root.path()).unwrap()["default_bucket"] == "rest");
        for (msg, expected) in [
            (json!({"chat_name":"Ignore Work","bucket":"rest"}), "ignore"), (json!({"chat_name":"Work","bucket":"rest"}), "explicit"),
            (json!({"chat_name":"Work"}), "chat"), (json!({"content":"Urgent"}), "content"), (json!({}), "default"),
        ] { assert_eq!(classify(root.path(), &msg, &rules, true).unwrap()["matched_on"], expected); }
    }

    #[test]
    fn scoped_rules_need_chat_and_content_and_round_trip() {
        let root = root_with_domains(json!([{"id":"personal","is_default":true},{"id":"side"},{"id":"work"}]));
        let raw = json!({"default_bucket":"rest","buckets":{"work":{"domain":"work","chat_keywords":["team"],"content_keywords":["deploy"]},
            "side":{"domain":"side","chat_keywords":["side group"],"scoped_rules":[{"chat_keywords":["re:^tester$"],"content_keywords":["canvas","re:^sd\\d"]}]},
            "rest":{"domain":"personal"}}});
        let rules = compile(&raw).unwrap();
        let c = |chat, content| classify(root.path(), &json!({"chat_name":chat,"content":content}), &rules, false).unwrap();
        let (hit, sf) = (c("tester", "sd2 is slow"), c("tester", "canvas deploy"));
        assert_eq!((&hit["bucket"], &hit["matched_on"], &hit["domain"]), (&json!("side"), &json!("scoped"), &json!("side")));
        assert_eq!((&c("tester", "student verification")["bucket"], &c("someone else", "the canvas broke")["bucket"]), (&json!("rest"), &json!("rest")));
        assert_eq!((&c("team", "canvas")["matched_on"], &sf["bucket"], &sf["matched_on"], &c("other", "deploy")["matched_on"]), (&json!("chat"), &json!("side"), &json!("scoped"), &json!("content")));
        let reg = Todos::new(root.path()).registry().unwrap();
        assert_eq!(store(root.path(), &raw)["ok"], true);
        let stored = load(root.path()).unwrap();
        assert!(stored["buckets"]["side"]["scoped_rules"] == raw["buckets"]["side"]["scoped_rules"] && stored["buckets"]["work"].get("scoped_rules").is_none());
        assert_eq!(normalize(&stored, &reg, false).unwrap()["buckets"]["side"]["scoped_rules"], raw["buckets"]["side"]["scoped_rules"]);
        let mut bad = raw;
        bad["buckets"]["side"]["scoped_rules"] = json!([{"chat_keywords":["tester"]}]);
        assert_eq!(store(root.path(), &bad)["code"], "invalid");
    }

    #[test]
    fn arrange_sorts_by_domain_order_and_derives_the_default_bucket() {
        let reg = registry();
        let keys = |v: &Value| v["buckets"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        let out = arrange(&json!({"default_bucket":"s","buckets":{"s":{"domain":"副业"},"w1":{"domain":"work"},"h":{"domain":"home"},"w2":{"domain":"work"}}}), &reg, "s");
        assert!(keys(&out) == ["h", "w1", "w2", "s"] && out["default_bucket"] == "h" && out.get("ignore_chats").is_none());
        assert_eq!(arrange(&json!({"buckets":{"a":{"domain":"home"},"b":{"domain":""}}}), &reg, "b")["default_bucket"], "b");
        let out = arrange(&json!({"buckets":{"Home":{"domain":"work"}}}), &reg, "");
        assert_eq!((&out["default_bucket"], keys(&out), &out["buckets"]["Home 默认"]),
            (&json!("Home 默认"), vec!["Home 默认".into(), "Home".into()], &json!({"domain":"home","chat_keywords":[],"content_keywords":[]})));
        assert_eq!(normalize_fields(&json!({"buckets":{"x":{"domain":"home","chat_keywords":["re:("]}}}), &reg, true, false).unwrap_err().1, "x.chat_keywords");
        assert_eq!(normalize_fields(&json!({"buckets":{"x":{"domain":"nope"}}}), &reg, true, false).unwrap_err().1, "x.domain");
    }

    #[test]
    fn also_matched_lists_other_domains_that_claim_the_chat() {
        let reg = registry();
        let rules = compile(&json!({"default_bucket":"h","buckets":{"h":{"domain":"home"},"w":{"domain":"work","chat_keywords":["team"]},
            "w2":{"domain":"work","chat_keywords":["team a"]},"s":{"domain":"side","chat_keywords":["re:^team a$"]},
            "s2":{"domain":"side","scoped_rules":[{"chat_keywords":["team"],"content_keywords":["canvas"]}]}}})).unwrap();
        assert_eq!(also_matched(&reg, &rules, "Team A", "", Some("work")).unwrap(), vec![json!({"bucket":"s","domain":"side","matched_keyword":"re:^team a$"})]);
        assert_eq!(also_matched(&reg, &rules, "team b", "the canvas", Some("work")).unwrap(), vec![json!({"bucket":"s2","domain":"side","matched_keyword":"canvas"})]);
        assert!(also_matched(&reg, &rules, "other", "canvas", Some("home")).unwrap().is_empty());
    }

    #[test]
    fn stored_buckets_are_sorted_and_keep_the_default_in_the_default_domain() {
        let root = root_with_domains(json!([{"id":"home","is_default":true},{"id":"work"}]));
        assert_eq!(store(root.path(), &json!({"default_bucket":"w","buckets":{"w":{"domain":"work"},"h":{"domain":"home"}}}) )["ok"], true);
        let stored = load(root.path()).unwrap();
        assert_eq!((&stored["default_bucket"], stored["buckets"].as_object().unwrap().keys().next().unwrap().as_str()), (&json!("h"), "h"));
    }
}
