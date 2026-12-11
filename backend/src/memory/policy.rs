//! Memory scope & write policy: scope resolution (registry aliases), domain attribution of legacy global lines,
//! proposal target gating (global only from chat), same-scope near-duplicate checks that never echo text, and the
//! code-computed origin (§4.2 / §4.3): evidence scope, origin derivation and the origin → kind matrix.
use super::facts::{self, Fact, FactKind, Origin, Scope};
use crate::{evidence::{Direction, Evidence, Source}, todos::Todos, util::Result};
use std::path::Path;

/// Registry names a domain can be referred to by (id, label, short label, brief tag, aliases), lowercased.
#[derive(Clone, Debug)]
pub struct DomainNames { pub id: String, names: Vec<String> }

impl DomainNames {
    pub fn new(id: &str, label: &str, extra: &[&str]) -> Self {
        let mut names: Vec<String> = std::iter::once(id).chain(std::iter::once(label)).chain(extra.iter().copied())
            .map(|n| n.trim().to_lowercase()).filter(|n| n.chars().count() >= 2).collect();
        names.sort();
        names.dedup();
        Self { id: id.into(), names }
    }
    fn matches_in(&self, hay: &str) -> bool { self.names.iter().any(|n| contains_name(hay, n)) }
    fn is_named(&self, raw: &str) -> bool { let r = raw.trim().to_lowercase(); self.names.contains(&r) }
}

pub fn domain_names(root: &Path) -> Vec<DomainNames> {
    Todos::new(root).registry().map(|reg| reg.domains.iter().map(|d| {
        let extra: Vec<&str> = [d.short_label.as_str(), d.brief_tag.as_str()].into_iter().chain(d.aliases.iter().map(String::as_str)).collect();
        DomainNames::new(&d.id, &d.label, &extra)
    }).collect()).unwrap_or_default()
}

fn contains_name(hay_lower: &str, name: &str) -> bool {
    if !name.is_ascii() { return hay_lower.contains(name); }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    hay_lower.match_indices(name).any(|(i, _)| {
        hay_lower[..i].chars().next_back().is_none_or(|c| !word(c)) && hay_lower[i + name.len()..].chars().next().is_none_or(|c| !word(c))
    })
}

/// Resolves a scope string: ``/`global`/`all` → Global; otherwise a registry id or alias → canonical domain.
pub fn resolve_scope(root: &Path, raw: &str) -> Result<Scope> {
    match raw.trim() {
        "" | "global" | "all" => Ok(Scope::Global),
        t => Todos::new(root).lookup(t)?.map(Scope::Domain).ok_or_else(|| format!("unknown domain scope: {t}")),
    }
}

/// Domain a global-file line clearly belongs to: an explicit `[tag]` naming a registered domain, or a bold lead
/// (`**Acme · …**`) naming exactly one domain. Ambiguous or unmatched lines stay global (`None`).
pub fn attribute(names: &[DomainNames], tag: Option<&str>, text: &str) -> Option<String> {
    if let Some(tag) = tag.filter(|t| *t != "all") {
        return names.iter().find(|d| d.is_named(tag)).map(|d| d.id.clone());
    }
    let lead = text.trim_start().strip_prefix("**")?.split("**").next()?.to_lowercase();
    let mut hits = names.iter().filter(|d| d.matches_in(&lead));
    let first = hits.next()?;
    hits.next().is_none().then(|| first.id.clone())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowScope { Global, Domain(String), Unknown }

/// Scope of a decisions-table row from its 域 cell (`System`/empty/global → Global).
pub fn decision_row_scope(names: &[DomainNames], cell: &str) -> RowScope {
    let c = facts::strip_line_tokens(cell).trim().trim_matches('`').to_string();
    if c.is_empty() || ["system", "global", "all", "系统", "全局", "通用"].contains(&c.to_lowercase().as_str()) { return RowScope::Global; }
    names.iter().find(|d| d.is_named(&c)).map_or(RowScope::Unknown, |d| RowScope::Domain(d.id.clone()))
}

/// Proposal target after policy: a domain scope always writes the domain file; global targets
/// (`memory` / `decisions` / `soul`) are only accepted from chat.
pub fn proposal_target(scope: &Scope, requested: &str, created_by: &str) -> Result<&'static str> {
    let requested = match requested.trim() {
        "" | "memory" => "memory", "decisions" => "decisions", "soul" => "soul", "domain_memory" => "domain_memory",
        _ => return Err("target 必须为 memory | decisions | soul | domain_memory".into()),
    };
    match scope {
        Scope::Domain(_) => Ok("domain_memory"),
        Scope::Global if requested == "domain_memory" => Err("target=domain_memory 时必须指定单一明确域".into()),
        Scope::Global if created_by != "chat" => Err("全局记忆（memory / decisions / soul）只能由对话提议；请指定单一域写入域记忆".into()),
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
/// turns (owner words are not another domain's data; the text itself still passes domain_guard). Global content is
/// owner-authored only, so it accepts owner-typed chat turns and decisions (by code-decided direction: webhook-relayed
/// chat turns are inbound) but never raw WeChat / Feishu messages.
pub fn evidence_in_scope(scope: &Scope, ev: &Evidence) -> bool {
    match scope {
        Scope::Global => matches!(ev.source, Source::Chat | Source::Decision) && matches!(ev.direction, Direction::Owner | Direction::Decision),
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

/// Global content needs the owner's own words: at least one owner evidence and nothing but owner / decision evidence.
pub fn check_global_evidence(dirs: &[Direction]) -> Result<()> {
    if dirs.contains(&Direction::Owner) && derive_origin(dirs) != Origin::Inbound { Ok(()) }
    else { Err("全局记忆只能依据主人本人的发言（可附拍板），不接受他人消息或无法核实的证据".into()) }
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
    fn proposal_target_forces_domain_and_limits_global_to_chat() {
        let d = Scope::Domain("studio".into());
        for t in ["memory", "decisions", "soul", "domain_memory", ""] { assert_eq!(proposal_target(&d, t, "mcp").unwrap(), "domain_memory"); }
        assert!(proposal_target(&Scope::Global, "memory", "triage").is_err() && proposal_target(&Scope::Global, "memory", "dream").is_err());
        assert_eq!(proposal_target(&Scope::Global, "soul", "chat").unwrap(), "soul");
        assert!(proposal_target(&Scope::Global, "domain_memory", "chat").is_err() && proposal_target(&d, "bogus", "chat").is_err());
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
        assert!(evidence_in_scope(&sw, &ev(Source::Wechat, "studio")) && !evidence_in_scope(&sw, &ev(Source::Wechat, "company")));
        assert!(evidence_in_scope(&sw, &ev(Source::Chat, "all")) && !evidence_in_scope(&sw, &ev(Source::Chat, "company")));
        assert!(!evidence_in_scope(&sw, &ev(Source::Wechat, "all")));
        assert!(evidence_in_scope(&Scope::Global, &ev(Source::Chat, "company")) && evidence_in_scope(&Scope::Global, &ev(Source::Decision, "studio")));
        assert!(!evidence_in_scope(&Scope::Global, &ev(Source::Feishu, "studio")) && !evidence_in_scope(&Scope::Global, &ev(Source::Wechat, "personal")));
        let hook_turn = Evidence { direction: Direction::Inbound, ..ev(Source::Chat, "studio") };
        assert!(!evidence_in_scope(&Scope::Global, &hook_turn), "webhook-relayed chat turns are inbound: never global evidence");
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
        // Global: at least one owner evidence and nothing but owner / decision.
        assert!(check_global_evidence(&[Owner]).is_ok() && check_global_evidence(&[Owner, Decision]).is_ok());
        assert!(check_global_evidence(&[]).is_err() && check_global_evidence(&[Decision]).is_err() && check_global_evidence(&[Owner, Inbound]).is_err());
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
        crate::util::atomic_write(&root.path().join("memory/domains/personal.md"), "- 周末去爬山的秘密计划\n".as_bytes()).unwrap();
        let err = check_duplicate(root.path(), &Scope::Domain("personal".into()), "周末去爬山的秘密计划").unwrap_err();
        assert!(err.starts_with("已存在相似记忆") && !err.contains("爬山"), "{err}");
        assert!(check_duplicate(root.path(), &Scope::Domain("personal".into()), "周末去爬山的秘密计划 `kind:fact` `until:2099-01-01`").is_err(), "metadata tokens do not hide duplicates");
    }
}
