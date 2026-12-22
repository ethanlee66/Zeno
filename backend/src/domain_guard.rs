//! Cross-domain marker guard for artifacts leaving the all-domain main session.
//! Every `isolation: strict` domain gets identity-grade marker terms (labels, aliases, WeChat
//! chat keywords, repo names/remotes, `config/domain_guard.json` extras). Refusals log to
//! `state/domain_guard.jsonl` (term and domains only, never content).
use crate::{config::{Domains, Isolation, Rules}, files::{self, Files, Signature}, projects, sources, todos::Todos, util::{self, Result, s}};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}};

pub const CONFIG_FILE: &str = "config/domain_guard.json";
const LOG_FILE: &str = "state/domain_guard.jsonl";
const SOURCES: [&str; 6] = [
    "config/domains.json", "inbox/wechat/buckets.json", "config/sources.json",
    projects::REPOS_FILE, "config/events.json", CONFIG_FILE,
];
const STOPLIST: &str = "\
公司 报价 售前 商务沟通 客户 项目 需求 群 团队 测试 反馈 todo 代理咨询 内部 合作 对接 \
工作 个人 私聊 副业 生活 家庭 朋友 同事 技术 产品 运营 开发 研发 会议 通知 \
github gitlab cnb.cool side work home main personal company team project client";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit { pub domain: String, pub term: String, pub kind: String }

#[derive(Clone, Debug)]
struct Marker { term: String, key: String, kind: &'static str }

#[derive(Default)]
struct Markers {
    strict: Vec<(String, Vec<Marker>)>,
    /// Same filtered terms for every domain (strict or not): scored by [`infer_domain`].
    all: Vec<(String, Vec<Marker>)>,
    raw: HashMap<String, HashSet<String>>,
    labels: HashMap<String, String>,
}

type CacheEntry = (Vec<Option<Signature>>, Arc<Markers>);
static CACHE: LazyLock<Mutex<HashMap<PathBuf, CacheEntry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(term: &str) -> String { term.trim().to_lowercase() }

fn long_enough(term: &str, kind: &str) -> bool {
    let min = match (term.is_ascii(), matches!(kind, "label" | "alias")) { (true, true) => 3, (true, false) => 4, (false, true) => 2, (false, false) => 3 };
    term.chars().filter(|c| !c.is_whitespace()).count() >= min
}

fn markers(root: &Path) -> Result<Arc<Markers>> {
    let sigs: Vec<_> = SOURCES.iter().map(|rel| files::signature(&root.join(rel)).ok().flatten()).collect();
    if let Some((cached, m)) = CACHE.lock().unwrap().get(root) && *cached == sigs { return Ok(Arc::clone(m)); }
    let built = Arc::new(build(root)?);
    CACHE.lock().unwrap().insert(root.to_path_buf(), (sigs, Arc::clone(&built)));
    Ok(built)
}

fn push_remote(list: &mut Vec<(String, &'static str)>, remote: &str) {
    let r = remote.trim().trim_matches('/');
    if r.is_empty() { return; }
    list.push((r.into(), "repo"));
    if let Some((org, _)) = r.split_once('/') { list.push((org.into(), "repo")); }
}

/// `Err` when the repository list is unreadable: every guard caller then fails closed instead of losing its terms.
fn raw_terms(root: &Path, reg: &Domains) -> Result<HashMap<String, Vec<(String, &'static str)>>> {
    let mut out: HashMap<String, Vec<(String, &'static str)>> = HashMap::new();
    for d in &reg.domains {
        let list = out.entry(d.id.clone()).or_default();
        list.extend([&d.label, &d.short_label, &d.brief_tag].into_iter().map(|t| (t.clone(), "label")));
        list.extend(d.aliases.iter().map(|a| (a.clone(), "alias")));
    }
    if let Ok(raw) = Files::default().read(&root.join("inbox/wechat/buckets.json")) && let Ok(rules) = Rules::parse(&raw) {
        for b in &rules.buckets {
            let dom = if b.domain.trim().is_empty() { Some(reg.default_domain().id.clone()) } else { reg.resolve(&b.domain) };
            if let Some(dom) = dom {
                out.entry(dom).or_default().extend(b.chat.iter().filter(|p| !p.source.starts_with("re:")).map(|p| (p.source.clone(), "chat_keyword")));
            }
        }
    }
    for (dom, repos) in projects::list_by_domain(root)? {
        let list = out.entry(dom).or_default();
        for r in repos {
            list.push((r.name, "repo"));
            if let Some(dir) = Path::new(&r.path).file_name().and_then(|n| n.to_str()) { list.push((dir.into(), "repo")); }
            if let Some(rem) = r.cnb_repo.as_deref() { push_remote(list, rem); }
        }
    }
    for col in sources::load(root, reg).into_iter().flat_map(|(_, c)| c) {
        let list = out.entry(col.domain).or_default();
        for r in col.config["repos"].as_array().into_iter().flatten() { push_remote(list, &crate::sync::git::cnb_repo(&s(r))); }
        if col.kind == "gitlab" && let Ok(u) = reqwest::Url::parse(s(&col.config["base_url"]).trim()) {
            let host = &u[url::Position::BeforeHost..url::Position::AfterPort];
            if !host.is_empty() { list.push((host.into(), "repo")); }
        }
        for g in col.config["groups"].as_array().into_iter().flatten() { push_remote(list, &s(g)); }
    }
    Ok(out)
}

/// `config/domain_guard.json`: missing = no tuning; present but unreadable, not JSON or not the documented shape
/// (`extra_terms`: object of string arrays, `allow_terms`: string array) = `Err`, so every guard caller fails closed
/// instead of silently losing the extra terms.
fn read_config(root: &Path) -> Result<Value> {
    let bad = |e: String| crate::i18n::t(root, "err.domain_guard_config_malformed", &[("file", CONFIG_FILE), ("error", &e)]);
    let raw = match std::fs::read(root.join(CONFIG_FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(bad(e.to_string())),
    };
    let cfg: Value = serde_json::from_slice(&raw).map_err(|e| bad(e.to_string()))?;
    let strings = |v: &Value| v.as_array().is_some_and(|a| a.iter().all(Value::is_string));
    if !cfg.is_object() { return Err(bad("not a JSON object".into())); }
    if let Some(x) = cfg.get("extra_terms") && !x.as_object().is_some_and(|m| m.values().all(strings)) {
        return Err(bad("extra_terms must be an object of string arrays".into()));
    }
    if let Some(x) = cfg.get("allow_terms") && !strings(x) { return Err(bad("allow_terms must be an array of strings".into())); }
    Ok(cfg)
}

fn build(root: &Path) -> Result<Markers> {
    let reg = Todos::new(root).registry()?;
    let self_aliases: Vec<_> = crate::triage_ledger::self_aliases(root).iter().map(|a| key(a)).filter(|a| !a.is_empty()).collect();
    let cfg = read_config(root)?;
    let allow: HashSet<_> = cfg["allow_terms"].as_array().into_iter().flatten().map(|v| key(&s(v))).filter(|v| !v.is_empty()).collect();
    let stop: HashSet<&str> = STOPLIST.split_ascii_whitespace().collect();
    let mut terms = raw_terms(root, &reg)?;
    for (raw_dom, list) in cfg["extra_terms"].as_object().into_iter().flatten() {
        if let Some(dom) = reg.resolve(raw_dom) {
            terms.entry(dom).or_default().extend(list.as_array().into_iter().flatten().map(|t| (s(t), "extra")));
        }
    }
    let mut out = Markers::default();
    for d in &reg.domains {
        out.labels.insert(d.id.clone(), d.label.clone());
        let list = terms.remove(&d.id).unwrap_or_default();
        out.raw.insert(d.id.clone(), list.iter().filter(|(_, k)| *k != "extra").map(|(t, _)| key(t)).collect());
        let (mut seen, mut kept) = (HashSet::new(), vec![]);
        for (term, kind) in list {
            let term = term.trim().to_string();
            let k = key(&term);
            if k.is_empty() || allow.contains(&k) || (kind != "extra" && !long_enough(&term, kind))
                || stop.contains(k.as_str()) || self_aliases.iter().any(|a| k.contains(a.as_str())) || !seen.insert(k.clone())
            { continue; }
            kept.push(Marker { term, key: k, kind });
        }
        if d.isolation == Isolation::Strict { out.strict.push((d.id.clone(), kept.clone())); }
        out.all.push((d.id.clone(), kept));
    }
    Ok(out)
}

fn contains_term(text_lower: &str, m: &Marker) -> bool {
    if !m.key.is_ascii() { return text_lower.contains(&m.key); }
    let (bytes, mut from) = (text_lower.as_bytes(), 0);
    while let Some(pos) = text_lower[from..].find(&m.key) {
        let (start, end) = (from + pos, from + pos + m.key.len());
        if (start == 0 || !bytes[start - 1].is_ascii_alphanumeric()) && (end >= bytes.len() || !bytes[end].is_ascii_alphanumeric()) {
            return true;
        }
        from = start + 1;
        while !text_lower.is_char_boundary(from) { from += 1; }
    }
    false
}

fn resolve_target(root: &Path, target: &str) -> Result<Option<String>> {
    let t = target.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("all") || t.eq_ignore_ascii_case("global") { return Ok(None); }
    Todos::new(root).lookup(t)?.map(Some).ok_or_else(|| format!("未知域：{t}"))
}

pub fn check(root: &Path, target_domain: &str, texts: &[&str]) -> Result<Vec<Hit>> {
    let (target, m) = (resolve_target(root, target_domain)?, markers(root)?);
    let lowered: Vec<_> = texts.iter().filter(|t| !t.trim().is_empty()).map(|t| t.to_lowercase()).collect();
    if lowered.is_empty() { return Ok(vec![]); }
    let empty = HashSet::new();
    let target_raw = target.as_deref().and_then(|t| m.raw.get(t)).unwrap_or(&empty);
    let mut hits = vec![];
    for (domain, list) in &m.strict {
        if target.as_deref() == Some(domain.as_str()) { continue; }
        for mk in list.iter().filter(|mk| !target_raw.contains(&mk.key) && lowered.iter().any(|t| contains_term(t, mk))) {
            hits.push(Hit { domain: domain.clone(), term: mk.term.clone(), kind: mk.kind.into() });
        }
    }
    Ok(hits)
}

/// Domain whose marker terms (labels, aliases, chat keywords, repo names, extras — the guard's own term list, for
/// every domain) occur most often in `texts`, with the matched terms. `None` when nothing matches or the best score
/// is shared by several domains. Used to pick a card's domain in the all view, never to refuse anything.
pub fn infer_domain(root: &Path, texts: &[&str]) -> Result<Option<(String, Vec<String>)>> {
    let m = markers(root)?;
    let lowered: Vec<_> = texts.iter().filter(|t| !t.trim().is_empty()).map(|t| t.to_lowercase()).collect();
    if lowered.is_empty() { return Ok(None); }
    let mut scored: Vec<(String, Vec<String>)> = m.all.iter().map(|(dom, list)| {
        (dom.clone(), list.iter().filter(|mk| lowered.iter().any(|t| contains_term(t, mk))).map(|mk| mk.term.clone()).collect())
    }).filter(|(_, hits): &(String, Vec<String>)| !hits.is_empty()).collect();
    scored.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
    Ok(match scored.as_slice() {
        [] => None,
        [only] => Some(only.clone()),
        [a, b, ..] if a.1.len() > b.1.len() => Some(a.clone()),
        _ => None,
    })
}

pub fn refusal_message(root: &Path, target_domain: &str, hits: &[Hit]) -> String {
    let m = markers(root).ok();
    let what = hits.iter().take(3).map(|h| {
        let label = m.as_ref().and_then(|m| m.labels.get(&h.domain)).unwrap_or(&h.domain);
        format!("「{label}」域的标识「{}」", h.term)
    }).collect::<Vec<_>>().join("、");
    if resolve_target(root, target_domain).ok().flatten().is_none() {
        let scope = hits.first().map_or("", |h| h.domain.as_str());
        format!("已拦截（域隔离）：内容包含{what}。全局记忆会注入每个域的上下文，不能含严格隔离域的信息；请把 scope 设为 `{scope}` 后重新提议，不要把其他域的信息带入全局。")
    } else {
        format!("已拦截（域隔离）：内容包含{what}，不能出现在「{target_domain}」域的产物里。请删去与该域相关的信息后重写，不要换同义词重试，也不要把其他域的信息带入本域。")
    }
}

/// Owner-facing list of the first hits, in the root's locale: each matched term with its workspace's label.
pub fn describe_hits(root: &Path, hits: &[Hit]) -> String {
    let m = markers(root).ok();
    let sep = if crate::runtime::locale(root) == crate::i18n::Locale::En { ", " } else { "、" };
    hits.iter().take(3).map(|h| {
        let label = m.as_ref().and_then(|m| m.labels.get(&h.domain)).unwrap_or(&h.domain);
        crate::i18n::t(root, "guard.hit", &[("label", label), ("term", &h.term)])
    }).collect::<Vec<_>>().join(sep)
}

/// Refusal for a call from an Ask Zeno topic fenced to the strict workspace `workspace` (focused on it or auto-bound
/// to it, design lightweight-workspaces §3.1–3.2) that targets `domain` (canonical, or `all`). Shared by the MCP tools
/// and the in-process Fast Brain chat tools.
pub(crate) fn topic_fence_refusal(workspace: &str, domain: &str) -> String {
    if domain == "all" {
        return format!("当前话题已聚焦隔离工作区 `{workspace}`，不能跨全部域查询（domain=all，严禁串域）。省略 domain 即为 `{workspace}`；其他域请另开一个新话题或切换话题聚焦后再处理。");
    }
    format!("当前话题已聚焦隔离工作区 `{workspace}`，不能访问域 `{domain}`（严禁串域）。请另开一个新话题或切换话题聚焦后再处理 `{domain}`。")
}

pub(crate) fn log_refusal(root: &Path, artifact: &str, target_domain: &str, hits: &[Hit]) {
    let ts = util::iso_now();
    let rows: Vec<Value> = hits.iter().map(|h| json!({"ts": ts, "artifact": artifact, "target": target_domain, "hit_domain": h.domain, "term": h.term, "kind": h.kind})).collect();
    let _ = util::append_jsonl(&root.join(LOG_FILE), &rows);
}

pub fn enforce(root: &Path, artifact: &str, target_domain: &str, texts: &[&str]) -> Result<()> {
    let hits = check(root, target_domain, texts)?;
    if hits.is_empty() { return Ok(()); }
    log_refusal(root, artifact, target_domain, &hits);
    Err(refusal_message(root, target_domain, &hits))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    pub(crate) fn guard_root() -> tempfile::TempDir {
        let root = root_with_domains(json!([
            {"id":"work","label":"Acme","aliases":["公司","acmecorp"],"isolation":"strict","work":true},
            {"id":"side","label":"Sidekick","aliases":["sk"],"isolation":"strict","work":true},
            {"id":"fam","label":"Family","isolation":"strict"},
            {"id":"personal","label":"Personal","aliases":["私聊"],"is_default":true}
        ]));
        let r = root.path();
        util::write_json(&r.join("inbox/wechat/buckets.json"), &json!({"default_bucket":"私聊","buckets":{
            "W":{"domain":"work","chat_keywords":["Acme","数字化转型部","王大锤","李四","Owner老友群","re:^ACME\\d+"]},
            "S":{"domain":"side","chat_keywords":["报价","售前","Sidekick","汕尾小分队","AI2"],"scoped_rules":[{"chat_keywords":["隐藏范围词"],"content_keywords":["x"]}]},
            "F":{"domain":"fam","chat_keywords":["徒步小分队"]}
        }})).unwrap();
        util::write_json(&r.join("config/events.json"), &json!({"triage_prescreen":{"self_aliases":["Owner"]}})).unwrap();
        util::write_json(&r.join("config/sources.json"), &json!({"version":2,"connections":[{"id":"side-cnb","kind":"cnb","workspace":"side","config":{"repos":["orgx/side/side-engine"]}}]})).unwrap();
        crate::testkit::write_repos(r, serde_json::json!([
            {"workspace": "side", "name": "side-api", "path": "/nonexistent/zeno-test/side-api", "cnb_repo": "orgx/side/sideapi"},
            {"workspace": "work", "name": "acme-portal", "path": "/nonexistent/zeno-test/acme-portal"},
        ]));
        root
    }

    fn terms(hits: &[Hit]) -> Vec<String> { hits.iter().map(|h| h.term.clone()).collect() }

    #[test]
    fn foreign_strict_markers_are_refused_and_target_terms_allowed() {
        let root = guard_root();
        let r = root.path();
        let hits = check(r, "work", &["好的，Sidekick 那边的报价我晚点发"]).unwrap();
        assert_eq!((terms(&hits), hits[0].domain.as_str()), (vec!["Sidekick".into()], "side"));
        assert!(check(r, "work", &["Acme 数字化转型部 王大锤 acme-portal"]).unwrap().is_empty() && check(r, "side", &["sidekick side-api"]).unwrap().is_empty());
        let hits = check(r, "work", &["改一下 side-api 和 orgx/side/side-engine"]).unwrap();
        assert!(terms(&hits).contains(&"side-api".into()) && terms(&hits).contains(&"orgx/side/side-engine".into()) && hits.iter().all(|h| h.kind == "repo" && h.domain == "side"));
        assert_eq!(terms(&check(r, "side", &["ACME的事"]).unwrap()), vec!["Acme"]);
        assert!(check(r, "side", &["acmeish acme2 xacme"]).unwrap().is_empty());
        assert_eq!(terms(&check(r, "side", &["去数字化转型部开会"]).unwrap()), vec!["数字化转型部"]);
        let mut got = terms(&check(r, "personal", &["acme 的 王大锤 说徒步小分队"]).unwrap());
        got.sort();
        assert!(got == vec!["Acme", "徒步小分队", "王大锤"] && check(r, "all", &["Family"]).unwrap().len() == 1 && check(r, "nope", &["x"]).is_err());
    }

    #[test]
    fn stoplist_short_alias_and_regex_terms_are_ignored() {
        let root = guard_root();
        let text = "公司报价售前 李四 sk AI2 Owner老友群 ACME12 隐藏范围词";
        for dom in ["side", "work"] { assert!(check(root.path(), dom, &[text]).unwrap().is_empty()); }
        assert!(check(root.path(), "personal", &["李四 sk"]).unwrap().is_empty());
    }

    #[test]
    fn short_domain_labels_and_aliases_are_identity_markers() {
        let root = root_with_domains(json!([
            {"id":"company","label":"Acme","aliases":["公司","co"],"isolation":"strict","work":true},
            {"id":"studio","label":"Studio","aliases":["工作室","side"],"isolation":"strict","work":true},
            {"id":"personal","label":"个人","is_default":true}
        ]));
        let r = root.path();
        assert_eq!(terms(&check(r, "personal", &["顺便问下 acme 那边和工作室的进度"]).unwrap()), vec!["Acme", "工作室"]);
        assert!(check(r, "personal", &["公司 side co 的安排"]).unwrap().is_empty() && check(r, "company", &["Acme 内部周会"]).unwrap().is_empty());
    }

    #[test]
    fn allow_and_extra_terms_from_config() {
        let root = guard_root();
        let r = root.path();
        assert!(check(r, "personal", &["Sidekick"]).unwrap().len() == 1 && check(r, "personal", &["SK 项目"]).unwrap().is_empty());
        util::write_json(&r.join(CONFIG_FILE), &json!({"extra_terms":{"side":["SK"]},"allow_terms":["sidekick"]})).unwrap();
        let hits = check(r, "personal", &["SK 项目"]).unwrap();
        assert!(check(r, "personal", &["Sidekick"]).unwrap().is_empty() && (hits[0].term.as_str(), hits[0].kind.as_str()) == ("SK", "extra"));
    }

    #[test]
    fn malformed_config_fails_closed_until_fixed() {
        let root = guard_root();
        let r = root.path();
        // Missing file: no extra terms, no error. A valid file is cached; breaking it is noticed (never stale terms).
        assert!(check(r, "personal", &["SK 项目"]).unwrap().is_empty());
        util::write_json(&r.join(CONFIG_FILE), &json!({"extra_terms":{"side":["SK"]}})).unwrap();
        assert_eq!(check(r, "personal", &["SK 项目"]).unwrap().len(), 1);
        for bad in ["{\"extra_terms\": {\"side\": [\"SK\"]", "[1, 2]", "{\"extra_terms\": [\"SK\"]}", "{\"extra_terms\": {\"side\": \"SK\"}}",
            "{\"extra_terms\": {\"side\": [1]}}", "{\"allow_terms\": \"sk\"}"] {
            std::fs::write(r.join(CONFIG_FILE), bad).unwrap();
            for err in [check(r, "personal", &["无关内容"]).unwrap_err(), enforce(r, "draft", "personal", &["无关内容"]).unwrap_err(),
                infer_domain(r, &["无关内容"]).unwrap_err()] {
                assert!(err.contains(CONFIG_FILE) && err.contains("无法解析"), "{bad}: {err}");
            }
        }
        // Comment keys of the shipped example are fine; fixing the file restores the guard.
        std::fs::write(r.join(CONFIG_FILE), include_str!("../../config/domain_guard.example.json")).unwrap();
        assert!(check(r, "personal", &["无关内容"]).unwrap().is_empty());
        util::write_json(&r.join(CONFIG_FILE), &json!({"_comment": "x", "extra_terms":{"side":["SK"], "unknown_ws": ["zz"]}, "allow_terms": []})).unwrap();
        assert_eq!(check(r, "personal", &["SK 项目"]).unwrap().len(), 1);
    }

    #[test]
    fn enforce_logs_refusals_without_content() {
        let root = guard_root();
        let r = root.path();
        assert!(enforce(r, "draft", "work", &["无关内容"]).is_ok() && !r.join(LOG_FILE).exists());
        let err = enforce(r, "draft", "work", &["秘密内容：Sidekick 的底价"]).unwrap_err();
        assert!(err.contains("Sidekick") && err.contains("不要换同义词") && !err.contains("底价"));
        let rows = util::jsonl(&r.join(LOG_FILE));
        assert_eq!((rows.len(), &rows[0]["artifact"], &rows[0]["target"], &rows[0]["hit_domain"], &rows[0]["term"]),
            (1, &json!("draft"), &json!("work"), &json!("side"), &json!("Sidekick")));
        assert!(!util::read_text(&r.join(LOG_FILE)).unwrap().contains("底价"));
        let global = enforce(r, "memory", "global", &["Acme 发版放周三"]).unwrap_err();
        assert!(global.contains("scope") && global.contains("`work`"));
    }
}
