//! Domain of a new task session that names none, sent off from the all view
//! (`docs/design/task-sessions.md` §14): the linked todo's domain, else the domain of a registered repository the
//! card targets, else the domain whose marker terms (names, chat keywords, repositories) occur most often in the card's
//! text, else the registry's default domain. Inference only picks where the session is filed.
use crate::{
    base::{config::{Domains, Rules}, files::{self, Files, Signature}, i18n, sources, util::{Result, s}},
    data::{projects, todos::Todos},
};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}};

const SOURCES: [&str; 5] = ["config/domains.json", "inbox/wechat/buckets.json", "config/sources.json", projects::REPOS_FILE, "config/events.json"];
/// Words too common to say where something belongs.
const STOPLIST: &str = "\
公司 报价 售前 商务沟通 客户 项目 需求 群 团队 测试 反馈 todo 代理咨询 内部 合作 对接 \
工作 个人 私聊 副业 生活 家庭 朋友 同事 技术 产品 运营 开发 研发 会议 通知 \
github gitlab cnb.cool side work home main personal company team project client";


/// An inferred domain and the owner-facing reason (runtime locale).
#[derive(Clone, Debug, PartialEq)]
pub struct Picked { pub domain: String, pub reason: String }

/// Domain of todo `tid`: the first domain (registry order) that holds a todo with that id.
pub fn todo_domain(root: &Path, tid: &str) -> Result<Option<String>> {
    let tid = tid.trim();
    if tid.is_empty() { return Ok(None); }
    let store = Todos::new(root);
    for d in store.registry()?.domains {
        if store.get(&d.id, tid)?.is_some() { return Ok(Some(d.id)); }
    }
    Ok(None)
}

/// Infers a domain from (in order) the linked todo, the target repository and the texts' marker terms; falls back
/// to the default domain. `texts` are tried in groups: the first group with a unique winner decides.
pub fn infer(root: &Path, todo_id: Option<&str>, repo: &str, texts: &[&[&str]]) -> Result<Picked> {
    let reg = Todos::new(root).registry()?;
    let label = |id: &str| reg.domains.iter().find(|d| d.id == id).map(|d| d.label.clone()).unwrap_or_else(|| id.to_string());
    if let Some(tid) = todo_id.map(str::trim).filter(|t| !t.is_empty()) && let Some(d) = todo_domain(root, tid)? {
        return Ok(Picked { reason: i18n::t(root, "domain_pick.todo", &[("todo", tid), ("label", &label(&d))]), domain: d });
    }
    if let Some(d) = projects::registered_repo_domain(root, repo)? {
        return Ok(Picked { reason: i18n::t(root, "domain_pick.repo", &[("repo", repo.trim()), ("label", &label(&d))]), domain: d });
    }
    for group in texts {
        if let Some((d, terms)) = by_terms(root, group)? {
            let terms = terms.into_iter().take(3).collect::<Vec<_>>().join(" / ");
            return Ok(Picked { reason: i18n::t(root, "domain_pick.terms", &[("terms", &terms), ("label", &label(&d))]), domain: d });
        }
    }
    let d = reg.default_domain().id.clone();
    Ok(Picked { reason: i18n::t(root, "domain_pick.default", &[("label", &label(&d))]), domain: d })
}

#[derive(Clone, Debug)]
struct Marker { term: String, key: String }
/// Marker terms per workspace, registry order.
type Markers = Vec<(String, Vec<Marker>)>;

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
        for r in col.config["repos"].as_array().into_iter().flatten() { push_remote(list, &crate::channels::sync::git::cnb_repo(&s(r))); }
        if col.kind == "gitlab" && let Ok(u) = reqwest::Url::parse(s(&col.config["base_url"]).trim()) {
            let host = &u[url::Position::BeforeHost..url::Position::AfterPort];
            if !host.is_empty() { list.push((host.into(), "repo")); }
        }
        for g in col.config["groups"].as_array().into_iter().flatten() { push_remote(list, &s(g)); }
    }
    Ok(out)
}

fn build(root: &Path) -> Result<Markers> {
    let reg = Todos::new(root).registry()?;
    let self_aliases: Vec<_> = crate::data::triage_ledger::self_aliases(root).iter().map(|a| key(a)).filter(|a| !a.is_empty()).collect();
    let stop: HashSet<&str> = STOPLIST.split_ascii_whitespace().collect();
    let mut terms = raw_terms(root, &reg)?;
    Ok(reg.domains.iter().map(|d| {
        let (mut seen, mut kept) = (HashSet::new(), vec![]);
        for (term, kind) in terms.remove(&d.id).unwrap_or_default() {
            let term = term.trim().to_string();
            let k = key(&term);
            if k.is_empty() || !long_enough(&term, kind) || stop.contains(k.as_str())
                || self_aliases.iter().any(|a| k.contains(a.as_str())) || !seen.insert(k.clone())
            { continue; }
            kept.push(Marker { term, key: k });
        }
        (d.id.clone(), kept)
    }).collect())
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

/// The domain whose marker terms (labels, aliases, chat keywords, repo names) occur most often in `texts`, with the
/// matched terms. `None` when nothing matches or the best score is shared by several domains.
pub fn by_terms(root: &Path, texts: &[&str]) -> Result<Option<(String, Vec<String>)>> {
    let m = markers(root)?;
    let lowered: Vec<_> = texts.iter().filter(|t| !t.trim().is_empty()).map(|t| t.to_lowercase()).collect();
    if lowered.is_empty() { return Ok(None); }
    let mut scored: Vec<(String, Vec<String>)> = m.iter().map(|(dom, list)| {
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::base::{testkit::root_with_domains, util};
    use serde_json::json;

    pub(crate) fn marker_root() -> tempfile::TempDir {
        let root = root_with_domains(json!([
            {"id":"work","label":"Acme","aliases":["公司","acmecorp"],"work":true},
            {"id":"side","label":"Sidekick","aliases":["sk"],"work":true},
            {"id":"fam","label":"Family"},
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
        crate::base::testkit::write_repos(r, serde_json::json!([
            {"workspace": "side", "name": "side-api", "path": "/nonexistent/zeno-test/side-api", "cnb_repo": "orgx/side/sideapi"},
            {"workspace": "work", "name": "acme-portal", "path": "/nonexistent/zeno-test/acme-portal"},
        ]));
        root
    }

    #[test]
    fn todo_then_repo_then_markers_then_default() {
        let root = marker_root();
        let r = root.path();
        let tid = crate::base::util::s(&Todos::new(r).add("fam", "active", "P2", "订周末的营地", &json!({})).unwrap()["todo"]["id"]);
        let p = infer(r, Some(&tid), "side-api", &[&["Acme 的报表"]]).unwrap();
        assert_eq!(p.domain, "fam");
        assert!(p.reason.contains("Family"), "{}", p.reason);
        assert_eq!(infer(r, None, "side-api", &[&["Acme 的报表"]]).unwrap().domain, "side");
        let p = infer(r, None, "", &[&["整理王大锤发来的 Acme 报表"]]).unwrap();
        assert!(p.domain == "work" && p.reason.contains("Acme"), "{p:?}");
        // A tie (one term each) falls through to the next text group, then to the default domain.
        assert_eq!(infer(r, None, "", &[&["Acme 和 Sidekick"], &["徒步小分队"]]).unwrap().domain, "fam");
        assert_eq!(infer(r, None, "", &[&["Acme 和 Sidekick"]]).unwrap().domain, "personal");
        assert_eq!(infer(r, None, "/nonexistent/elsewhere", &[&["写一首诗"]]).unwrap().domain, "personal");
    }
}
