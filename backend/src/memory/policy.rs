//! Memory scope & write policy: scope resolution (registry aliases; the default normal pool is the global layer),
//! domain attribution of legacy global lines, proposal target gating, same-scope near-duplicate checks that never echo
//! text, and the code-computed origin (§4.2 / §4.3): evidence scope, origin derivation and the origin → kind matrix.
use super::facts::{self, Fact, FactKind, Origin, Scope};
use crate::{config::{Domains, Isolation}, evidence::{Direction, Evidence, Source}, todos::Todos, util::Result};
use std::path::Path;

/// The default pool (lightweight workspaces, owner decision 2026-12-20): the registry's default domain when its
/// isolation is `normal`. It has no memory layer of its own — its facts, people, projects and preferences live in the
/// global ("通用个人") layer. A strict default domain, and every other domain, keep their own domain file.
pub fn pool_domain(reg: &Domains) -> Option<String> {
    reg.domains.iter().find(|d| d.is_default && d.isolation == Isolation::Normal).map(|d| d.id.clone())
}

/// [`pool_domain`] of the data root's registry (`None` when the registry cannot be read).
pub fn pool_id(root: &Path) -> Option<String> { Todos::new(root).registry().ok().as_ref().and_then(pool_domain) }

/// Registry names a domain can be referred to by (id, label, short label, brief tag, aliases), lowercased. Names of
/// the pool attribute to the global layer (`attribute` / `decision_row_scope` never return the pool).
#[derive(Clone, Debug)]
pub struct DomainNames { pub id: String, names: Vec<String>, pool: bool }

impl DomainNames {
    pub fn new(id: &str, label: &str, extra: &[&str]) -> Self {
        let mut names: Vec<String> = std::iter::once(id).chain(std::iter::once(label)).chain(extra.iter().copied())
            .map(|n| n.trim().to_lowercase()).filter(|n| n.chars().count() >= 2).collect();
        names.sort();
        names.dedup();
        Self { id: id.into(), names, pool: false }
    }
    fn matches_in(&self, hay: &str) -> bool { self.names.iter().any(|n| contains_name(hay, n)) }
    fn is_named(&self, raw: &str) -> bool { let r = raw.trim().to_lowercase(); self.names.contains(&r) }
}

pub fn domain_names(root: &Path) -> Vec<DomainNames> {
    Todos::new(root).registry().map(|reg| {
        let pool = pool_domain(&reg);
        reg.domains.iter().map(|d| {
            let extra: Vec<&str> = [d.short_label.as_str(), d.brief_tag.as_str()].into_iter().chain(d.aliases.iter().map(String::as_str)).collect();
            DomainNames { pool: pool.as_deref() == Some(d.id.as_str()), ..DomainNames::new(&d.id, &d.label, &extra) }
        }).collect()
    }).unwrap_or_default()
}

fn contains_name(hay_lower: &str, name: &str) -> bool {
    if !name.is_ascii() { return hay_lower.contains(name); }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    hay_lower.match_indices(name).any(|(i, _)| {
        hay_lower[..i].chars().next_back().is_none_or(|c| !word(c)) && hay_lower[i + name.len()..].chars().next().is_none_or(|c| !word(c))
    })
}

/// Canonical domain a scope string names, the pool included (`None` for ``/`global`/`all`). Read paths use this:
/// the pool's sessions still see "their" memory, which is the global layer.
pub fn lookup_domain(root: &Path, raw: &str) -> Result<Option<String>> {
    match raw.trim() {
        "" | "global" | "all" => Ok(None),
        t => Todos::new(root).lookup(t)?.map(Some).ok_or_else(|| format!("unknown domain scope: {t}")),
    }
}

/// Memory write scope of a scope string: ``/`global`/`all` and the pool → Global; otherwise a registry id or alias →
/// canonical domain.
pub fn resolve_scope(root: &Path, raw: &str) -> Result<Scope> {
    Ok(match lookup_domain(root, raw)? {
        Some(id) if pool_id(root).as_deref() != Some(id.as_str()) => Scope::Domain(id),
        _ => Scope::Global,
    })
}

/// Whether a scope string names the pool (by id or alias).
pub fn is_pool(root: &Path, raw: &str) -> bool {
    lookup_domain(root, raw).ok().flatten().is_some_and(|id| pool_id(root).as_deref() == Some(id.as_str()))
}

/// Memory proposal `(scope, target)` of a domain's own background writers (nightly dream, checkup): the pool writes
/// the global `memory` file, every other domain its domain file.
pub fn write_target(root: &Path, domain: &str) -> (String, &'static str) {
    match resolve_scope(root, domain) {
        Ok(Scope::Domain(id)) => (id, "domain_memory"),
        _ => ("global".into(), "memory"),
    }
}

/// Domain a global-file line clearly belongs to: an explicit `[tag]` naming a registered domain, or a bold lead
/// (`**Acme · …**`) naming exactly one domain. Ambiguous or unmatched lines stay global (`None`).
pub fn attribute(names: &[DomainNames], tag: Option<&str>, text: &str) -> Option<String> {
    if let Some(tag) = tag.filter(|t| *t != "all") {
        return names.iter().find(|d| d.is_named(tag)).filter(|d| !d.pool).map(|d| d.id.clone());
    }
    let lead = text.trim_start().strip_prefix("**")?.split("**").next()?.to_lowercase();
    let mut hits = names.iter().filter(|d| d.matches_in(&lead));
    let first = hits.next()?;
    hits.next().is_none().then_some(first).filter(|d| !d.pool).map(|d| d.id.clone())
}

/// Whether a `[tag]` names the pool (such legacy tags are dropped: the pool is the global layer).
pub fn names_pool(names: &[DomainNames], tag: &str) -> bool { names.iter().any(|d| d.pool && d.is_named(tag)) }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowScope { Global, Domain(String), Unknown }

/// Scope of a decisions-table row from its 域 cell (`System`/empty/global → Global).
pub fn decision_row_scope(names: &[DomainNames], cell: &str) -> RowScope {
    let c = facts::strip_line_tokens(cell).trim().trim_matches('`').to_string();
    if c.is_empty() || ["system", "global", "all", "系统", "全局", "通用"].contains(&c.to_lowercase().as_str()) { return RowScope::Global; }
    match names.iter().find(|d| d.is_named(&c)) {
        Some(d) if d.pool => RowScope::Global,
        Some(d) => RowScope::Domain(d.id.clone()),
        None => RowScope::Unknown,
    }
}

/// Writers that may propose global memory by naming `global`: chat, the pool's nightly dream and todo workbench
/// (`todo_ade`) sessions.
pub const GLOBAL_PROPOSERS: [&str; 3] = ["chat", "dream", "todo_ade"];

/// Proposal target after policy: a domain scope always writes the domain file. A scope naming the pool (`pooled`) is
/// the global layer: its domain-memory target becomes `memory`, and whoever could propose into a domain may propose
/// into it. An explicit global scope (`memory` / `decisions` / `soul`) is accepted only from [`GLOBAL_PROPOSERS`].
pub fn proposal_target(scope: &Scope, requested: &str, created_by: &str, pooled: bool) -> Result<&'static str> {
    let requested = match requested.trim() {
        "" | "memory" => "memory", "decisions" => "decisions", "soul" => "soul", "domain_memory" => "domain_memory",
        _ => return Err("target 必须为 memory | decisions | soul | domain_memory".into()),
    };
    match scope {
        Scope::Domain(_) => Ok("domain_memory"),
        // Like a domain scope forcing its file: only global proposers may pick the persona / decisions via the pool.
        Scope::Global if pooled && (requested == "domain_memory" || !GLOBAL_PROPOSERS.contains(&created_by)) => Ok("memory"),
        Scope::Global if pooled => Ok(requested),
        Scope::Global if requested == "domain_memory" => Err("target=domain_memory 时必须指定单一明确域".into()),
        Scope::Global if !GLOBAL_PROPOSERS.contains(&created_by) => Err("全局记忆（memory / decisions / soul）只能由对话、默认主池的夜间整理或待办工作台提议；请指定单一域写入域记忆".into()),
        Scope::Global => Ok(requested),
    }
}

/// Near-duplicate among facts visible to `scope`: a domain sees itself + global; global sees only global.
pub fn duplicate_in<'a>(all: &'a [Fact], scope: &Scope, text: &str) -> Option<&'a Fact> {
    all.iter().find(|f| (f.domain == "all" || matches!(scope, Scope::Domain(d) if f.domain == *d)) && facts::near_duplicate(&f.text, text))
}

/// Rejects near-duplicates (entity pages included; trailing `kind:` / `until:` tokens ignored) without echoing the
/// existing fact text.
pub fn check_duplicate(root: &Path, scope: &Scope, text: &str) -> Result<()> {
    let mut all = super::files::load_all(root);
    all.extend(super::files::load_all_pages(root));
    match duplicate_in(&all, scope, facts::split_tokens(text).0) {
        None => Ok(()),
        Some(f) => Err(format!("已存在相似记忆（{}）", f.id.as_ref().map_or_else(|| f.source_file.clone(), |i| format!("mem:{i}")))),
    }
}

/// Evidence a proposal in `scope` may cite. A domain accepts its own raw records plus the owner's all-view chat
/// turns (owner words are not another domain's data; the text itself still passes domain_guard). Global accepts the
/// owner's own words from any view — owner-typed chat and session turns and decisions (by code-decided direction) — plus the
/// `pool`'s own raw records (WeChat / Feishu / mail / task cards of the default pool, whose memory is the global
/// layer). Webhook-relayed chat turns (inbound) and any other domain's raw records are never global evidence.
pub fn evidence_in_scope(scope: &Scope, ev: &Evidence, pool: Option<&str>) -> bool {
    match scope {
        Scope::Global if ev.source == Source::Chat && ev.direction == Direction::Inbound => false,
        Scope::Global => (matches!(ev.source, Source::Chat | Source::Decision | Source::Session) && matches!(ev.direction, Direction::Owner | Direction::Decision))
            || pool.is_some_and(|p| ev.domain == p),
        Scope::Domain(d) => ev.domain == *d || (ev.source == Source::Chat && ev.domain == "all"),
    }
}

/// Origin from code-decided directions (unresolvable evidence counts as inbound). The weakest evidence wins, so one
/// owner line cannot launder others' messages: any inbound (or none at all) → inbound; else any decision → decision;
/// only all-owner evidence → owner.
pub fn derive_origin(dirs: &[Direction]) -> Origin {
    if dirs.is_empty() || dirs.contains(&Direction::Inbound) { Origin::Inbound }
    else if dirs.contains(&Direction::Decision) { Origin::Decision }
    else { Origin::Owner }
}

/// Shortest excerpt accepted unless it is the whole evidence text (a one-character "好" proves nothing).
pub const MIN_EXCERPT_CHARS: usize = 8;

/// Whether `excerpt` quotes `text` (whitespace-normalized): a substring of at least `MIN_EXCERPT_CHARS` chars, or the
/// entire text.
pub fn quotes(text: &str, excerpt: &str) -> bool {
    let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let (text, quote) = (norm(text), norm(excerpt));
    !quote.is_empty() && text.contains(&quote) && (quote.chars().count() >= MIN_EXCERPT_CHARS || quote == text)
}

/// Extra evidence bar of a global target. The persona and the global decisions ledger need the owner's own words (at
/// least one owner evidence and nothing but owner / decision evidence). The global `memory` file holds the pool's
/// facts, so it takes the same §4.2 origin → kind matrix as a domain file (others' messages: people / projects /
/// facts / commitments, never preferences or rules).
pub fn check_global_evidence(target: &str, dirs: &[Direction]) -> Result<()> {
    if target == "memory" || (dirs.contains(&Direction::Owner) && derive_origin(dirs) != Origin::Inbound) { Ok(()) }
    else { Err("人格与全局决策只能依据主人本人的发言（可附拍板），不接受他人消息或无法核实的证据".into()) }
}

/// A chat focused on one domain may only propose into that domain or global (`focus` canonical id or `all`).
pub fn check_focus(scope: &Scope, focus: Option<&str>) -> Result<()> {
    match (scope, focus.map(str::trim)) {
        (Scope::Domain(d), Some(f)) if f != "all" && f != d => Err(format!("本会话聚焦域 `{f}`，不能提议写入域 `{d}`（严禁串域）")),
        _ => Ok(()),
    }
}

/// §4.2 origin → kind matrix. `decisions` = distinct decision evidences backing the op. Conflicts only flag a
/// question for the owner and are open to every origin; `legacy` never backs a new op.
pub fn check_origin(kind: FactKind, origin: Origin, decisions: usize, min_decisions: usize) -> Result<()> {
    let standing = matches!(kind, FactKind::Pref | FactKind::Rule);
    match origin {
        _ if kind == FactKind::Conflict => Ok(()),
        Origin::Owner => Ok(()),
        Origin::Decision if !standing => Err(format!("拍板记录只能提炼偏好 / 规则，不能生成 {}", kind.as_str())),
        Origin::Decision if decisions < min_decisions => Err(format!("拍板提炼规则需要至少 {min_decisions} 次同类拍板（当前 {decisions}）")),
        Origin::Decision => Ok(()),
        Origin::Inbound if standing => Err("他人消息不能生成偏好 / 规则（需主人本人在对话中表达或多次同类拍板）".into()),
        Origin::Inbound => Ok(()),
        Origin::Legacy => Err("旧记忆不能作为新条目的来源".into()),
    }
}

/// Changing (Replace / Archive) an existing line of `kind`: the owner's standing lines (pref / rule / commit) need the
/// same bar as creating a pref / rule — the owner, or a repeated decision pattern; inbound evidence may only change
/// person / project / fact (and conflict) lines.
pub fn check_change(kind: FactKind, origin: Origin, decisions: usize, min_decisions: usize) -> Result<()> {
    match (kind, origin) {
        (FactKind::Pref | FactKind::Rule | FactKind::Commit, Origin::Owner) => Ok(()),
        (FactKind::Pref | FactKind::Rule | FactKind::Commit, Origin::Decision) if decisions >= min_decisions => Ok(()),
        (FactKind::Pref | FactKind::Rule | FactKind::Commit, Origin::Decision) => Err(format!("拍板改动偏好 / 规则 / 承诺需要至少 {min_decisions} 次同类拍板（当前 {decisions}）")),
        (FactKind::Pref | FactKind::Rule | FactKind::Commit, _) => Err("他人消息不能改写或归档主人的偏好 / 规则 / 承诺（需主人本人表达或多次同类拍板）".into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<DomainNames> {
        vec![
            DomainNames::new("company", "Acme", &["acme", "公司"]),
            DomainNames::new("studio", "Studio", &["side", "副业"]),
            DomainNames::new("shop", "Shop", &["某电商"]),
            DomainNames::new("personal", "个人", &["私聊"]),
        ]
    }

    #[test]
    fn attribution_uses_bold_lead_or_tag_and_is_conservative() {
        let n = names();
        assert_eq!(attribute(&n, None, "**Acme · 数据看板（`demo-bi`）**：协作同事").as_deref(), Some("company"));
        assert_eq!(attribute(&n, None, "**公司主线（Acme）**：内网 GitLab").as_deref(), Some("company"));
        assert_eq!(attribute(&n, None, "**电商项目主线（Shop / 某电商）**：CNB").as_deref(), Some("shop"));
        assert_eq!(attribute(&n, None, "**个人 / 私聊域（`personal`，默认域）**：微信").as_deref(), Some("personal"));
        assert_eq!(attribute(&n, None, "**使用者**：主人"), None);
        assert_eq!(attribute(&n, None, "严格遵守三个严控工作域（Acme / Studio / Shop）之间的域间隔离"), None);
        assert_eq!(attribute(&n, None, "**Acme 与 Studio 的分工**"), None);
        assert_eq!(attribute(&n, None, "**inside 讨论**"), None);
        assert_eq!(attribute(&n, Some("side"), "任意文本").as_deref(), Some("studio"));
        assert_eq!(attribute(&n, Some("all"), "**Acme · x**").as_deref(), Some("company"));
        assert_eq!(attribute(&n, Some("work"), "x"), None);
        assert_eq!(decision_row_scope(&n, "System"), RowScope::Global);
        assert_eq!(decision_row_scope(&n, " side "), RowScope::Domain("studio".into()));
        assert_eq!(decision_row_scope(&n, "火星"), RowScope::Unknown);
    }

    #[test]
    fn proposal_target_forces_domain_and_limits_global_to_chat_dream_and_workbench() {
        let d = Scope::Domain("studio".into());
        for t in ["memory", "decisions", "soul", "domain_memory", ""] { assert_eq!(proposal_target(&d, t, "mcp", false).unwrap(), "domain_memory"); }
        assert!(proposal_target(&Scope::Global, "memory", "triage", false).is_err() && proposal_target(&Scope::Global, "memory", "mcp_agent", false).is_err());
        for by in GLOBAL_PROPOSERS { assert_eq!(proposal_target(&Scope::Global, "memory", by, false).unwrap(), "memory", "{by}"); }
        assert_eq!(proposal_target(&Scope::Global, "soul", "chat", false).unwrap(), "soul");
        assert!(proposal_target(&Scope::Global, "domain_memory", "chat", false).is_err() && proposal_target(&d, "bogus", "chat", false).is_err());
        // The pool is the global layer: its domain-memory target is `memory`, open to whoever could write a domain.
        assert_eq!(proposal_target(&Scope::Global, "domain_memory", "task_review", true).unwrap(), "memory");
        assert_eq!(proposal_target(&Scope::Global, "", "mcp_agent", true).unwrap(), "memory");
        assert_eq!(proposal_target(&Scope::Global, "soul", "mcp_agent", true).unwrap(), "memory", "the pool alias never opens the persona");
        assert_eq!(proposal_target(&Scope::Global, "soul", "chat", true).unwrap(), "soul");
    }

    #[test]
    fn pool_is_the_global_layer_for_scope_attribution_and_evidence() {
        let root = crate::testkit::root_with_domains(serde_json::json!([
            {"id": "personal", "label": "个人", "aliases": ["私聊"], "is_default": true},
            {"id": "company", "label": "Acme", "aliases": ["acme"], "isolation": "strict"},
            {"id": "side", "label": "Side", "isolation": "normal"}
        ]));
        let r = root.path();
        assert_eq!(pool_id(r).as_deref(), Some("personal"));
        assert_eq!(resolve_scope(r, "私聊").unwrap(), Scope::Global);
        assert_eq!(resolve_scope(r, "side").unwrap(), Scope::Domain("side".into()), "other normal domains keep their own file");
        assert_eq!(lookup_domain(r, "私聊").unwrap().as_deref(), Some("personal"));
        assert!(is_pool(r, "personal") && !is_pool(r, "global") && !is_pool(r, "company"));
        assert_eq!(write_target(r, "personal"), ("global".into(), "memory"));
        assert_eq!(write_target(r, "company"), ("company".into(), "domain_memory"));
        let n = domain_names(r);
        assert_eq!(attribute(&n, Some("私聊"), "x"), None);
        assert_eq!(attribute(&n, None, "**个人 · 作息**：早睡"), None);
        assert_eq!(attribute(&n, None, "**Acme · 看板**").as_deref(), Some("company"));
        assert_eq!(decision_row_scope(&n, "个人"), RowScope::Global);
        assert!(names_pool(&n, "personal") && !names_pool(&n, "company"));
        // A strict default domain is not a pool.
        let strict = crate::testkit::root_with_domains(serde_json::json!([{"id": "work", "label": "Work", "is_default": true, "isolation": "strict"}]));
        assert_eq!((pool_id(strict.path()), resolve_scope(strict.path(), "work").unwrap()), (None, Scope::Domain("work".into())));
        // Global evidence: owner words from any view + the pool's own raw records; never strict raw records.
        let ev = |source, domain: &str, direction| Evidence { id: "x".into(), source, domain: domain.into(), direction, ts: String::new(), text: String::new() };
        let pool = Some("personal");
        assert!(evidence_in_scope(&Scope::Global, &ev(Source::Wechat, "personal", Direction::Inbound), pool));
        assert!(evidence_in_scope(&Scope::Global, &ev(Source::Mail, "personal", Direction::Inbound), pool));
        assert!(!evidence_in_scope(&Scope::Global, &ev(Source::Wechat, "company", Direction::Owner), pool));
        assert!(!evidence_in_scope(&Scope::Global, &ev(Source::Feishu, "side", Direction::Owner), pool));
        assert!(!evidence_in_scope(&Scope::Global, &ev(Source::Wechat, "personal", Direction::Inbound), None));
        assert!(!evidence_in_scope(&Scope::Global, &ev(Source::Task, "company", Direction::Owner), pool), "a strict domain's task card is its own record");
        assert!(evidence_in_scope(&Scope::Global, &ev(Source::Task, "personal", Direction::Inbound), pool));
        assert!(!evidence_in_scope(&Scope::Global, &ev(Source::Chat, "personal", Direction::Inbound), pool), "webhook-relayed turns never");
    }

    #[test]
    fn origin_matrix_and_evidence_scope() {
        use FactKind::*;
        let min = 2;
        assert!(check_origin(Rule, Origin::Inbound, 0, min).is_err() && check_origin(Pref, Origin::Inbound, 0, min).is_err());
        for k in [Person, Project, Fact, Commit, Conflict] { assert!(check_origin(k, Origin::Inbound, 0, min).is_ok(), "{k:?}"); }
        for k in FactKind::ALL { assert!(check_origin(k, Origin::Owner, 0, min).is_ok()); }
        assert!(check_origin(Rule, Origin::Decision, 2, min).is_ok() && check_origin(Rule, Origin::Decision, 1, min).is_err());
        assert!(check_origin(Person, Origin::Decision, 5, min).is_err() && check_origin(Rule, Origin::Legacy, 9, min).is_err());
        let ev = |source, domain: &str| Evidence { id: "x".into(), source, domain: domain.into(), direction: Direction::Owner, ts: String::new(), text: String::new() };
        let sw = Scope::Domain("studio".into());
        assert!(evidence_in_scope(&sw, &ev(Source::Wechat, "studio"), None) && !evidence_in_scope(&sw, &ev(Source::Wechat, "company"), None));
        assert!(evidence_in_scope(&sw, &ev(Source::Chat, "all"), None) && !evidence_in_scope(&sw, &ev(Source::Chat, "company"), None));
        assert!(!evidence_in_scope(&sw, &ev(Source::Wechat, "all"), None) && !evidence_in_scope(&sw, &ev(Source::Wechat, "personal"), Some("personal")));
        assert!(evidence_in_scope(&Scope::Global, &ev(Source::Chat, "company"), None) && evidence_in_scope(&Scope::Global, &ev(Source::Decision, "studio"), None));
        assert!(!evidence_in_scope(&Scope::Global, &ev(Source::Feishu, "studio"), None) && !evidence_in_scope(&Scope::Global, &ev(Source::Wechat, "personal"), None));
        assert!(evidence_in_scope(&Scope::Global, &ev(Source::Session, "company"), None) && evidence_in_scope(&Scope::Domain("company".into()), &ev(Source::Session, "company"), None));
        assert!(!evidence_in_scope(&sw, &ev(Source::Session, "company"), None) && !evidence_in_scope(&sw, &ev(Source::Session, "all"), None), "a session's turns stay in its domain");
        assert!(!evidence_in_scope(&Scope::Global, &Evidence { direction: Direction::Inbound, ..ev(Source::Session, "company") }, None));
        let hook_turn = Evidence { direction: Direction::Inbound, ..ev(Source::Chat, "studio") };
        assert!(!evidence_in_scope(&Scope::Global, &hook_turn, None), "webhook-relayed chat turns are inbound: never global evidence");
    }

    #[test]
    fn weakest_evidence_decides_origin_and_short_excerpts_are_refused() {
        use Direction::*;
        // One owner line cannot launder others' messages; owner + decision is a decision.
        assert_eq!(derive_origin(&[Inbound, Owner]), Origin::Inbound);
        assert_eq!(derive_origin(&[Inbound, Decision]), Origin::Inbound);
        assert_eq!(derive_origin(&[Owner, Decision]), Origin::Decision);
        assert_eq!(derive_origin(&[Decision, Decision]), Origin::Decision);
        assert_eq!(derive_origin(&[Owner, Owner]), Origin::Owner);
        assert_eq!(derive_origin(&[]), Origin::Inbound);
        assert!(check_origin(FactKind::Rule, derive_origin(&[Owner, Inbound]), 0, 2).is_err(), "a rule mixed with inbound evidence is refused");
        // Persona / decisions: at least one owner evidence and nothing but owner / decision. Global `memory` takes the
        // origin → kind matrix instead (others' messages may back people / projects / facts there).
        for t in ["soul", "decisions"] {
            assert!(check_global_evidence(t, &[Owner]).is_ok() && check_global_evidence(t, &[Owner, Decision]).is_ok());
            assert!(check_global_evidence(t, &[]).is_err() && check_global_evidence(t, &[Decision]).is_err() && check_global_evidence(t, &[Owner, Inbound]).is_err());
        }
        assert!(check_global_evidence("memory", &[Inbound]).is_ok());
        // Excerpts: ≥ 8 chars of the text, or the entire (short) text.
        assert!(!quotes("好的，那就按这个方案推进吧", "好") && !quotes("好的，那就按这个方案推进吧", ""));
        assert!(quotes("好", " 好 ") && quotes("好的，那就按这个方案推进吧", "那就按这个方案推进"));
        assert!(!quotes("好的，那就按这个方案推进吧", "那就按这个方案推进啊"), "must still be a substring");
        // Changing standing lines needs the owner (or a decision pattern); inbound may change person / project / fact.
        use FactKind::*;
        for k in [Pref, Rule, Commit] {
            assert!(check_change(k, Origin::Inbound, 0, 2).is_err() && check_change(k, Origin::Owner, 0, 2).is_ok(), "{k:?}");
            assert!(check_change(k, Origin::Decision, 1, 2).is_err() && check_change(k, Origin::Decision, 2, 2).is_ok(), "{k:?}");
        }
        for k in [Person, Project, Fact, Conflict] { assert!(check_change(k, Origin::Inbound, 0, 2).is_ok(), "{k:?}"); }
        // A focused chat proposes into its own domain or global only.
        let sw = Scope::Domain("studio".into());
        assert!(check_focus(&sw, Some("company")).is_err() && check_focus(&sw, Some("studio")).is_ok() && check_focus(&sw, Some("all")).is_ok() && check_focus(&sw, None).is_ok());
        assert!(check_focus(&Scope::Global, Some("company")).is_ok());
    }

    #[test]
    fn duplicate_check_is_scoped_and_never_echoes_text() {
        let all: Vec<Fact> = [
            facts::parse("- 不喝咖啡只喝茶 `mem:0a0b0c0d` `kind:pref`", "g", "all"),
            facts::parse("- 报价统一走工单流程", "memory/domains/studio.md", "studio"),
        ].concat();
        let (sw, co) = (Scope::Domain("studio".into()), Scope::Domain("company".into()));
        assert!(duplicate_in(&all, &sw, "报价统一走工单流程").is_some() && duplicate_in(&all, &co, "报价统一走工单流程").is_none());
        assert!(duplicate_in(&all, &Scope::Global, "报价统一走工单流程").is_none() && duplicate_in(&all, &co, "不喝咖啡，只喝茶").is_some());
        let root = crate::util::test_root();
        crate::util::atomic_write(&root.path().join("memory/MEMORY.md"), "- 周末去爬山的秘密计划\n".as_bytes()).unwrap();
        let err = check_duplicate(root.path(), &Scope::Global, "周末去爬山的秘密计划").unwrap_err();
        assert!(err.starts_with("已存在相似记忆") && !err.contains("爬山"), "{err}");
        assert!(check_duplicate(root.path(), &Scope::Global, "周末去爬山的秘密计划 `kind:fact` `until:2099-01-01`").is_err(), "metadata tokens do not hide duplicates");
    }
}
