//! Per-run path scope for single-domain patrol and focused-domain chat (design §10A).
//! Depends only on the domain registry, the project registry and the memory facade; providers render the lists
//! into their own permission syntax. Both validated CLIs (agy, claude) let the model read its working directory
//! by default and let deny beat allow, so `deny_read` is the real fence and `allow_read` covers paths outside it.
use crate::{todos::Todos, util::Result};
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
    for d in reg.domains.iter().filter(|d| d.id != id) {
        deny_read.extend([root.join(format!("todos/{}.md", d.id)), root.join(d.inbox.trim_end_matches('/'))]);
        deny_read.extend(todo_archives(root, &d.id));
        deny_read.extend(repos(&d.id, false));
        if let Some(other_note) = crate::notes::scoped_root_for_domain(root, &d.id) {
            deny_read.push(other_note);
        }
    }
    // Deny wins over allow in both CLIs: never deny an allowed path or one of its ancestors (shared repo roots).
    let canon = |p: &Path| crate::util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let allow_canon: Vec<PathBuf> = allow_read.iter().map(|a| canon(a)).collect();
    deny_read.retain(|d| {
        let dc = canon(d);
        !allow_read.iter().zip(&allow_canon).any(|(a, ac)| a.starts_with(d) || ac.starts_with(&dc))
    });

    let allow_write = [todo, inbox].into_iter().chain(own_repos).collect();
    Ok(Some(ScopePaths { domain: id, allow_read: expand(allow_read), deny_read: expand(deny_read), allow_write: expand(allow_write) }))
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
