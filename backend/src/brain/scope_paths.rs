//! Per-run path scope for single-domain patrol and focused-domain chat (design §10A).
//! Depends only on the domain registry, the project registry and the memory facade; providers render the lists
//! into their own permission syntax. Both validated CLIs (agy, claude) let the model read its working directory
//! by default and let deny beat allow, so `deny_read` is the real fence and `allow_read` covers paths outside it.
use crate::{config::Isolation, todos::Todos, util::Result};
use std::{fs, path::{Path, PathBuf}, time::{Duration, SystemTime}};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopePaths { pub domain: String, pub allow_read: Vec<PathBuf>, pub deny_read: Vec<PathBuf>, pub allow_write: Vec<PathBuf> }

const SHARED_READ: &[&str] = &["CLAUDE.md", "CLAUDE.local.md", "config"];
/// All-domain data served per domain via MCP instead: raw WeChat snapshot and runtime state (decisions, sessions).
/// `briefs` holds all-domain briefs written by older versions (the feature was removed); it stays denied so a
/// single-domain run never reads another domain's history from it.
const ALWAYS_DENY: &[&str] = &["inbox/wechat", "state", "briefs"];

/// Scope for a single-domain patrol or focused chat. `None` for cross-domain runs (all / probe), which keep repo-wide
/// access; unknown domains are an error (fail closed). Aliases resolve to the canonical id.
///
/// Isolation-aware (lightweight workspaces §3.2): a `strict` domain is fenced off from every other domain; a `normal`
/// domain may also read the other `normal` domains' todos, inbox, repos and Obsidian roots, but every `strict` domain's
/// paths stay denied and win over any allow (a repo registered in both a normal and a strict domain is denied).
pub fn for_run(root: &Path, domain: &str) -> Result<Option<ScopePaths>> {
    if matches!(domain.trim(), "" | "all" | "global" | "probe") { return Ok(None); }
    let reg = Todos::new(root).registry()?;
    let own = reg.resolve(domain).and_then(|id| reg.domains.iter().find(|d| d.id == id)).ok_or_else(|| format!("unknown domain: {domain}"))?;
    let id = own.id.clone();
    let ids: Vec<String> = reg.domains.iter().map(|d| d.id.clone()).collect();
    let repos = |d: &str, existing: bool| -> Vec<PathBuf> {
        crate::projects::list_for_domain(root, d).unwrap_or_default().into_iter()
            .filter(|r| !existing || r.exists).map(|r| PathBuf::from(r.path)).collect()
    };
    let (mem_read, mem_deny) = crate::memory::scoped_read_paths(root, &id, &ids);
    let (todo, inbox) = (root.join(format!("todos/{id}.md")), root.join(own.inbox.trim_end_matches('/')));
    let strict = own.isolation == Isolation::Strict;

    let mut allow_read: Vec<PathBuf> = SHARED_READ.iter().map(|r| root.join(r)).collect();
    allow_read.extend([todo.clone(), inbox.clone()]);
    allow_read.extend(mem_read);
    let own_repos = repos(&id, true);
    allow_read.extend(own_repos.iter().cloned());
    if let Some(note_root) = crate::notes::scoped_root_for_domain(root, &id).filter(|p| p.exists()) {
        allow_read.push(note_root);
    }

    let mut deny_read: Vec<PathBuf> = ALWAYS_DENY.iter().map(|r| root.join(r)).collect();
    deny_read.extend(mem_deny);
    // `hard` denies (other strict domains, seen from a normal session) are never pruned and fence the allow lists.
    // A strict domain's code paths are exactly what `projects::strict_owner_of` reports it owns (scan roots of disabled
    // connections included); unreadable sources fail the run closed.
    let owned = if reg.domains.iter().any(|d| d.id != id && d.isolation == Isolation::Strict) {
        crate::projects::strict_owned_paths(root, &reg)?
    } else { vec![] };
    let mut hard: Vec<PathBuf> = vec![];
    for d in reg.domains.iter().filter(|d| d.id != id) {
        let code = match owned.iter().find(|(o, _)| *o == d.id) { Some((_, p)) => p.clone(), None => repos(&d.id, false) };
        let paths = domain_paths(root, &d.id, &d.inbox, code);
        if strict { deny_read.extend(paths); }
        else if d.isolation == Isolation::Strict { hard.extend(paths); }
        else {
            // Another normal domain: readable (todos with their archives, inbox, existing repos, existing vault).
            allow_read.extend([root.join(format!("todos/{}.md", d.id)), root.join(d.inbox.trim_end_matches('/'))]);
            allow_read.extend(todo_archives(root, &d.id));
            allow_read.extend(repos(&d.id, true));
            allow_read.extend(crate::notes::scoped_root_for_domain(root, &d.id).filter(|p| p.exists()));
        }
    }
    // Deny wins over allow in both CLIs: never deny an allowed path or one of its ancestors (shared repo roots).
    let canon = |p: &Path| crate::util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let hard_canon: Vec<PathBuf> = hard.iter().map(|h| canon(h)).collect();
    let fenced = |p: &PathBuf| {
        let pc = canon(p);
        hard.iter().zip(&hard_canon).any(|(h, hc)| p.starts_with(h) || pc.starts_with(hc))
    };
    allow_read.retain(|a| !fenced(a));
    let allow_canon: Vec<PathBuf> = allow_read.iter().map(|a| canon(a)).collect();
    deny_read.retain(|d| {
        let dc = canon(d);
        !allow_read.iter().zip(&allow_canon).any(|(a, ac)| a.starts_with(d) || ac.starts_with(&dc))
    });
    deny_read.extend(hard.iter().cloned());

    let allow_write = [todo, inbox].into_iter().chain(own_repos).filter(|p| !fenced(p)).collect();
    Ok(Some(ScopePaths { domain: id, allow_read: expand(allow_read), deny_read: expand(deny_read), allow_write: expand(allow_write) }))
}

/// Another domain's private paths: todo file, inbox, todo archives, registered repos (existing or not) and vault root.
fn domain_paths(root: &Path, id: &str, inbox: &str, repos: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = vec![root.join(format!("todos/{id}.md")), root.join(inbox.trim_end_matches('/'))];
    out.extend(todo_archives(root, id));
    out.extend(repos);
    out.extend(crate::notes::scoped_root_for_domain(root, id));
    out
}

/// `todos/archive/<id>-YYYY-MM.md` files (exact id match, so `a` never claims `a-b`'s archives).
fn todo_archives(root: &Path, id: &str) -> Vec<PathBuf> {
    let prefix = format!("{id}-");
    fs::read_dir(root.join("todos/archive")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| {
        p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(&prefix))
            .is_some_and(|rest| crate::util::is_match(r"^\d{4}-\d{2}\.md$", rest))
    }).collect()
}

/// Dedupes and adds the canonical spelling of each path (e.g. `/tmp` vs `/private/tmp`) so rules match either.
fn expand(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for p in paths {
        let canon = crate::util::canonicalize(&p).ok().filter(|c| *c != p);
        for q in std::iter::once(p).chain(canon) { if !out.contains(&q) { out.push(q); } }
    }
    out
}

/// Read-only working-directory view for providers without path-level permissions (codex / opencode / custom):
/// a fresh per-run dir under `state/views/<domain>/` with symlinks to the allowed paths only (repo-relative layout;
/// out-of-repo repositories under `repos/<name>`). Removed on drop. This scopes what the CLI sees from its cwd;
/// it is not an enforcement boundary (absolute paths stay readable unless the CLI's own sandbox blocks them).
pub struct ViewDir(PathBuf);
impl ViewDir { pub fn path(&self) -> &Path { &self.0 } }
impl Drop for ViewDir { fn drop(&mut self) { let _ = crate::platform::remove_view_dir(&self.0); } }

pub fn build_view(root: &Path, scope: &ScopePaths) -> Result<ViewDir> {
    let base = root.join("state/views").join(&scope.domain);
    fs::create_dir_all(&base).map_err(|e| format!("create view dir: {e}"))?;
    let day_ago = SystemTime::now() - Duration::from_secs(86_400);
    for stale in fs::read_dir(&base).into_iter().flatten().flatten() {
        if stale.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < day_ago) { let _ = crate::platform::remove_view_dir(&stale.path()); }
    }
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let view = ViewDir(base.join(format!("run-{}-{nanos}", std::process::id())));
    fs::create_dir_all(view.path()).map_err(|e| format!("create view dir: {e}"))?;
    let canon_root = crate::util::canonicalize(root).ok();
    for target in scope.allow_read.iter().filter(|p| p.exists()) {
        let rel = target.strip_prefix(root).ok().or_else(|| canon_root.as_deref().and_then(|c| target.strip_prefix(c).ok()));
        let link = match rel {
            Some(rel) => view.path().join(rel),
            None => view.path().join("repos").join(target.file_name().unwrap_or(target.as_os_str())),
        };
        // Skip duplicates (canonical spellings) and anything nested under an already-linked directory.
        if link.symlink_metadata().is_ok() || link.ancestors().skip(1).take_while(|a| *a != view.path()).any(|a| a.is_symlink()) { continue; }
        if let Some(parent) = link.parent() { fs::create_dir_all(parent).map_err(|e| format!("create view dir: {e}"))?; }
        crate::platform::link_view_entry(target, &link).map_err(|e| format!("link view entry: {e}"))?;
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testkit::root_with_domains, util};
    use serde_json::json;

    fn fixture() -> tempfile::TempDir {
        let root = root_with_domains(json!([
            {"id": "company", "label": "公司", "isolation": "strict", "inbox_dir": "inbox/company"},
            {"id": "studio", "label": "Studio", "isolation": "strict", "inbox_dir": "inbox/side", "aliases": ["side"]},
            {"id": "personal", "label": "个人", "is_default": true}
        ]));
        let r = root.path();
        for (rel, body) in [
            ("todos/company.md", "A"), ("todos/studio.md", "B"), ("todos/archive/company-2026-11.md", "A"),
            ("todos/archive/studio-2026-11.md", "B"), ("inbox/company/x.json", "{}"), ("inbox/side/x.json", "{}"),
            ("memory/domains/company.md", "A"), ("memory/domains/studio.md", "B"), ("memory/archive/studio.md", "B"),
            ("memory/domains/company/people/a.md", "A"), ("memory/domains/studio/projects/b.md", "B"),
            ("repos/studio-api/README", "B"), ("repos/acme-app/README", "A"),
        ] { util::atomic_write(&r.join(rel), body.as_bytes()).unwrap(); }
        util::atomic_write(&r.join("config/projects.yaml"), format!(
            "domains:\n  company:\n    active_projects:\n      - name: \"acme-app\"\n        path: \"{}\"\n  side:\n    active_projects:\n      - name: \"studio-api\"\n        path: \"{}\"\n",
            r.join("repos/acme-app").display(), r.join("repos/studio-api").display()).as_bytes()).unwrap();
        root
    }

    fn has(list: &[PathBuf], rel: &str) -> bool { list.iter().any(|p| p.ends_with(rel)) }

    #[test]
    fn single_domain_scope_allows_own_paths_and_denies_other_domains() {
        let root = fixture();
        let r = root.path();
        let sc = for_run(r, "side").unwrap().unwrap();
        assert_eq!(sc.domain, "studio");
        for want in ["todos/studio.md", "inbox/side", "memory/domains/studio.md", "memory/domains/studio", "memory/archive/studio.md", "repos/studio-api", "config", "CLAUDE.md"] {
            assert!(has(&sc.allow_read, want), "allow missing {want}");
        }
        for other in ["todos/company.md", "inbox/company", "memory/domains/company.md", "repos/acme-app", "state", "inbox/wechat", "briefs"] {
            assert!(!has(&sc.allow_read, other), "allow leaks {other}");
        }
        for want in ["todos/company.md", "inbox/company", "memory/domains/company.md", "memory/domains/company", "todos/archive/company-2026-11.md", "repos/acme-app", "inbox/wechat", "state", "briefs"] {
            assert!(has(&sc.deny_read, want), "deny missing {want}");
        }
        assert!(!sc.deny_read.iter().any(|d| sc.allow_read.iter().any(|a| a.starts_with(d))), "deny would shadow an allowed path");
        assert!(!has(&sc.deny_read, "todos/archive/studio-2026-11.md") && !sc.allow_read.contains(&r.to_path_buf()));
        assert!(sc.allow_write.iter().all(|p| ["todos/studio.md", "inbox/side", "repos/studio-api"].iter().any(|w| p.ends_with(w))));
        assert_eq!(for_run(r, "studio").unwrap().unwrap().domain, "studio");
    }

    /// `company` strict, `personal` (default) and `family` normal. `shared-lib` is registered under `family` AND
    /// `company`, `dual-own` under `personal` AND `company`; strict must win for both.
    fn mixed_fixture() -> tempfile::TempDir {
        let root = root_with_domains(json!([
            {"id": "company", "label": "公司", "isolation": "strict", "inbox_dir": "inbox/company"},
            {"id": "personal", "label": "个人", "is_default": true, "inbox_dir": "inbox/personal"},
            {"id": "family", "label": "家庭", "isolation": "normal", "inbox_dir": "inbox/family"}
        ]));
        let r = root.path();
        for (rel, body) in [
            ("todos/company.md", "A"), ("todos/personal.md", "P"), ("todos/family.md", "F"),
            ("todos/archive/company-2026-11.md", "A"), ("todos/archive/family-2026-11.md", "F"),
            ("inbox/company/x.json", "{}"), ("inbox/personal/x.json", "{}"), ("inbox/family/x.json", "{}"),
            ("memory/domains/company.md", "A"), ("memory/domains/family.md", "F"), ("memory/domains/company/people/a.md", "A"),
            ("repos/acme-app/README", "A"), ("repos/home-wiki/README", "F"), ("repos/shared-lib/README", "S"), ("repos/dual-own/README", "D"),
        ] { util::atomic_write(&r.join(rel), body.as_bytes()).unwrap(); }
        let line = |n: &str| format!("      - name: \"{n}\"\n        path: \"{}\"\n", r.join("repos").join(n).display());
        util::atomic_write(&r.join("config/projects.yaml"), format!(
            "domains:\n  company:\n    active_projects:\n{}{}{}  family:\n    active_projects:\n{}{}  personal:\n    active_projects:\n{}",
            line("acme-app"), line("shared-lib"), line("dual-own"), line("home-wiki"), line("shared-lib"), line("dual-own")).as_bytes()).unwrap();
        root
    }

    fn assert_no_shadowing(sc: &ScopePaths) {
        assert!(!sc.deny_read.iter().any(|d| sc.allow_read.iter().any(|a| a.starts_with(d))), "deny would shadow an allowed path");
    }

    #[test]
    fn normal_session_reads_other_normal_domains_but_never_strict_ones() {
        let root = mixed_fixture();
        let sc = for_run(root.path(), "personal").unwrap().unwrap();
        for want in ["todos/personal.md", "inbox/personal", "todos/family.md", "inbox/family", "todos/archive/family-2026-11.md", "repos/home-wiki", "config"] {
            assert!(has(&sc.allow_read, want), "allow missing {want}");
        }
        for strict in ["todos/company.md", "inbox/company", "todos/archive/company-2026-11.md", "repos/acme-app", "memory/domains/company.md", "memory/domains/company"] {
            assert!(has(&sc.deny_read, strict), "deny missing {strict}");
            assert!(!has(&sc.allow_read, strict), "allow leaks {strict}");
        }
        // Other normal domains' domain memory stays denied (conservative); raw / runtime data as before.
        for want in ["memory/domains/family.md", "inbox/wechat", "state", "briefs"] { assert!(has(&sc.deny_read, want), "deny missing {want}"); }
        assert!(!has(&sc.deny_read, "todos/family.md") && !has(&sc.deny_read, "repos/home-wiki"));
        assert!(sc.allow_write.iter().all(|p| ["todos/personal.md", "inbox/personal"].iter().any(|w| p.ends_with(w))), "{:?}", sc.allow_write);
        assert_no_shadowing(&sc);
        // The other normal domain sees personal the same way.
        let fam = for_run(root.path(), "family").unwrap().unwrap();
        assert!(has(&fam.allow_read, "todos/personal.md") && has(&fam.deny_read, "todos/company.md") && !has(&fam.allow_read, "repos/acme-app"));
    }

    #[test]
    fn repo_registered_in_normal_and_strict_domain_stays_denied_to_normal_sessions() {
        let root = mixed_fixture();
        for (dom, label) in [("personal", "own"), ("family", "other")] {
            let sc = for_run(root.path(), dom).unwrap().unwrap();
            for repo in ["repos/shared-lib", "repos/dual-own"] {
                assert!(has(&sc.deny_read, repo), "{dom}: {repo} must be denied");
                assert!(!has(&sc.allow_read, repo), "{dom}: {repo} must not be readable");
                assert!(!has(&sc.allow_write, repo), "{dom} ({label}): {repo} must not be writable");
            }
            assert_no_shadowing(&sc);
        }
        // The strict owner keeps reading and writing its repos, including the dual-registered ones.
        let co = for_run(root.path(), "company").unwrap().unwrap();
        for repo in ["repos/acme-app", "repos/shared-lib", "repos/dual-own"] { assert!(has(&co.allow_read, repo) && has(&co.allow_write, repo), "{repo}"); }
        for other in ["todos/personal.md", "todos/family.md", "inbox/family", "repos/home-wiki", "memory/domains/family.md", "todos/archive/family-2026-11.md"] {
            assert!(has(&co.deny_read, other) && !has(&co.allow_read, other), "strict session must deny {other}");
        }
        assert_no_shadowing(&co);
    }

    #[test]
    fn strict_scan_roots_are_hard_denied_and_unreadable_sources_fail_closed() {
        let root = root_with_domains(json!([
            {"id": "lab", "label": "Lab", "isolation": "strict", "inbox_dir": "inbox/lab"},
            {"id": "pool", "label": "Pool", "is_default": true, "inbox_dir": "inbox/pool"},
            {"id": "garden", "label": "Garden", "inbox_dir": "inbox/garden"}
        ]));
        let r = root.path();
        // `lab-scan/` is the scan root of a disabled strict connection: a non-git notes folder and a repo under it, and a
        // repo registered to the normal `garden` that happens to sit inside it.
        for d in ["lab-scan/notes", "lab-scan/lab-app/.git", "lab-scan/garden-site/.git"] { fs::create_dir_all(r.join(d)).unwrap(); }
        util::atomic_write(&r.join("config/projects.yaml"), format!(
            "domains:\n  garden:\n    active_projects:\n      - name: garden-site\n        path: \"{}\"\n", r.join("lab-scan/garden-site").display()).as_bytes()).unwrap();
        util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "lab-github", "kind": "github", "workspace": "lab", "enabled": false, "config": {"local_repo_roots": [r.join("lab-scan").to_string_lossy()]}}
        ]})).unwrap();
        for dom in ["pool", "garden"] {
            let sc = for_run(r, dom).unwrap().unwrap();
            assert!(has(&sc.deny_read, "lab-scan"), "{dom}: strict scan root must be denied");
            // Strict wins: a normal registration inside a strict scan root is fenced off too.
            for p in ["lab-scan", "lab-scan/garden-site", "lab-scan/lab-app"] {
                assert!(!sc.allow_read.iter().chain(&sc.allow_write).any(|a| a.ends_with(p)), "{dom}: {p} leaks");
            }
            assert_no_shadowing(&sc);
        }
        // The same paths `projects::strict_owner_of` reports as owned by `lab`.
        assert_eq!(crate::projects::strict_owner_of(r, &r.join("lab-scan/notes").to_string_lossy()).unwrap().as_deref(), Some("lab"));
        // sources.json unreadable: a normal session with a strict neighbour cannot be fenced, so it fails closed.
        fs::write(r.join("config/sources.json"), "{ not json").unwrap();
        assert!(for_run(r, "pool").is_err());
    }

    #[test]
    fn normal_session_vault_access_follows_isolation() {
        let root = mixed_fixture();
        let vaults = tempfile::tempdir().unwrap();
        for v in ["Main/Personal", "Main/Work", "FamilyVault"] { fs::create_dir_all(vaults.path().join(v)).unwrap(); }
        let mut cfg = crate::notes::NotesConfig::default();
        for (dom, dir) in [("personal", "Main/Personal"), ("company", "Main/Work"), ("family", "FamilyVault")] {
            cfg.domains.insert(dom.into(), crate::notes::DomainNotesConfig { enabled: true, root_dir: vaults.path().join(dir).to_string_lossy().into(), ..Default::default() });
        }
        crate::notes::config::save(root.path(), &cfg).unwrap();
        let sc = for_run(root.path(), "personal").unwrap().unwrap();
        assert!(has(&sc.allow_read, "Main/Personal") && has(&sc.allow_read, "FamilyVault"));
        assert!(has(&sc.deny_read, "Main/Work") && !has(&sc.allow_read, "Main/Work"));
        assert!(!has(&sc.allow_write, "FamilyVault") && !has(&sc.allow_write, "Main/Personal"), "vaults stay read-only");
        let co = for_run(root.path(), "company").unwrap().unwrap();
        assert!(has(&co.allow_read, "Main/Work") && has(&co.deny_read, "Main/Personal") && has(&co.deny_read, "FamilyVault"));
    }

    #[test]
    fn cross_domain_runs_are_unscoped_and_unknown_domains_fail_closed() {
        let root = fixture();
        for d in ["all", "", "probe"] { assert!(for_run(root.path(), d).unwrap().is_none()); }
        assert!(for_run(root.path(), "nope").is_err());
    }

    #[test]
    fn view_dir_links_only_allowed_paths_and_cleans_up() {
        let root = fixture();
        let r = root.path();
        let sc = for_run(r, "company").unwrap().unwrap();
        let view = build_view(r, &sc).unwrap();
        let v = view.path().to_path_buf();
        assert!(v.starts_with(r.join("state/views/company")));
        assert_eq!(fs::read_to_string(v.join("todos/company.md")).unwrap(), "A");
        assert!(v.join("inbox/company/x.json").is_file() && v.join("config/domains.json").is_file());
        assert_eq!(fs::read_to_string(v.join("memory/domains/company/people/a.md")).unwrap(), "A", "own entity pages are visible");
        for leak in ["todos/studio.md", "inbox/side", "memory/domains/studio.md", "memory/domains/studio/projects/b.md", "state"] { assert!(!v.join(leak).exists(), "{leak}"); }
        drop(view);
        assert!(!v.exists());
    }

    #[test]
    fn single_domain_scope_isolates_obsidian_vaults_read_only() {
        let root = fixture();
        let vaults = tempfile::tempdir().unwrap();
        let work_v = vaults.path().join("CompanyVault");
        let studio_v = vaults.path().join("StudioVault");
        fs::create_dir_all(&work_v).unwrap();
        fs::create_dir_all(&studio_v).unwrap();
        let mut cfg = crate::notes::NotesConfig::default();
        cfg.domains.insert("company".into(), crate::notes::DomainNotesConfig { enabled: true, root_dir: work_v.to_string_lossy().into(), ..Default::default() });
        cfg.domains.insert("studio".into(), crate::notes::DomainNotesConfig { enabled: true, root_dir: studio_v.to_string_lossy().into(), ..Default::default() });
        crate::notes::config::save(root.path(), &cfg).unwrap();

        let sc = for_run(root.path(), "studio").unwrap().unwrap();
        assert!(has(&sc.allow_read, "StudioVault"));
        assert!(!has(&sc.allow_write, "StudioVault"), "vault must be read-only for CLI path scopes");
        assert!(has(&sc.deny_read, "CompanyVault"));
        assert!(!has(&sc.allow_read, "CompanyVault"));
    }
}
