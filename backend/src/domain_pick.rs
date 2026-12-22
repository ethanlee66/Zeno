//! Domain of a task-session card or a task-group child drafted in the all view without an explicit domain
//! (`docs/design/task-sessions.md` §14): the linked todo's domain, else the domain of a registered repository the
//! card targets, else the domain whose marker terms (the domain guard's term list) occur most often in the card's
//! text, else the registry's default domain. Inference only picks where a card is filed; approval stays the gate.
use crate::{domain_guard, i18n, projects, todos::Todos, util::Result};
use std::path::Path;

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
        if let Some((d, terms)) = domain_guard::infer_domain(root, group)? {
            let terms = terms.into_iter().take(3).collect::<Vec<_>>().join(" / ");
            return Ok(Picked { reason: i18n::t(root, "domain_pick.terms", &[("terms", &terms), ("label", &label(&d))]), domain: d });
        }
    }
    let d = reg.default_domain().id.clone();
    Ok(Picked { reason: i18n::t(root, "domain_pick.default", &[("label", &label(&d))]), domain: d })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn todo_then_repo_then_markers_then_default() {
        let root = domain_guard::tests::guard_root();
        let r = root.path();
        let tid = crate::util::s(&Todos::new(r).add("fam", "active", "P2", "订周末的营地", &json!({})).unwrap()["todo"]["id"]);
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
