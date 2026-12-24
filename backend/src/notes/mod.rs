//! Local Obsidian vault integration (per-domain isolated Markdown notes):
//! - `config`: `config/notes.json` validation & domain isolation checks
//! - `fs`: frontmatter parsing/generation, safe reads, non-overwriting inbox writes, diffed approved edits
//! - `export`: one-way read-only projection of Zeno's domain memory into `<vault>/_ZenoMemory/`
pub mod config;
pub mod export;
pub mod fs;

use crate::{api::Http, todos::Todos, util::{self, Result, s}};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub use config::{DomainNotesConfig, NotesConfig, enabled_domains, for_domain, load as load_config, scoped_root_for_domain};
pub use export::{sync_all_memory_views, sync_domain_memory_view};
pub use fs::{
    DEFAULT_READ_CHARS, FrontmatterMeta, NoteDocument, NoteEditPayload, NoteEntry, SaveNoteRequest, SaveNoteResult,
    NoteEditError, apply_approved_edit, compute_unified_diff, export_task_delivery, list_notes, obsidian_uri, parse_frontmatter,
    prepare_edit_payload, read_note, save_new_note, validate_rel_path,
};

/// Returns all indexable note files across enabled domains as `(abs_path, domain, rel_path)`.
pub fn index_files(root: &Path) -> Vec<(PathBuf, String, String)> {
    let mut out = vec![];
    for (dom, cfg) in config::enabled_domains(root) {
        if !cfg.index_for_search { continue; }
        let Some(expanded) = cfg.expanded_root() else { continue; };
        let Ok(canon) = crate::util::canonicalize(&expanded) else { continue; };
        if !canon.is_dir() { continue; }
        for (abs, rel, _, _) in fs::walk_vault_md(&canon, &cfg.exclude_dirs) {
            out.push((abs, dom.clone(), rel));
        }
    }
    out
}

/// Searches indexed notes in `search.db` (`channel = "notes"`) with obsidian URIs attached.
pub fn search_notes(root: &Path, domain: &str, query: &str, tag: Option<&str>, limit: usize) -> Result<Vec<Value>> {
    let q = query.trim();
    if q.is_empty() { return Ok(vec![]); }
    let hits = crate::search::query_history(root, &crate::search::HistoryQuery {
        domain: domain.into(),
        query: q.into(),
        channel: Some("notes".into()),
        since: None,
        limit: limit.clamp(1, 40),
    })?;
    let cfg = load_config(root);
    let tag_filter = tag.map(|t| t.trim().trim_start_matches('#').to_lowercase()).filter(|t| !t.is_empty());
    let mut out = vec![];
    for h in hits {
        let rel = h.source_file.strip_prefix(&format!("notes:{}:", h.domain)).unwrap_or(&h.sender).to_string();
        if let Some(ref want_tag) = tag_filter {
            let title_l = h.title.to_lowercase();
            let snip_l = h.snippet.to_lowercase();
            if !title_l.contains(&format!("#{want_tag}")) && !snip_l.contains(&format!("#{want_tag}")) {
                continue;
            }
        }
        let uri = cfg.domains.get(&h.domain).and_then(|c| obsidian_uri(c, &rel));
        out.push(json!({
            "domain": h.domain,
            "path": rel,
            "title": h.title,
            "updated": h.ts,
            "snippet": h.snippet,
            "obsidian_uri": uri,
        }));
    }
    Ok(out)
}

/// `GET /api/notes/config`: returns per-domain Obsidian config plus runtime status (dir exists, note count, last memory export).
pub fn config_get_api(root: &Path) -> Result<Http> {
    let cfg = load_config(root);
    let discovered = config::discover_obsidian_vaults(root);
    let reg = Todos::new(root).registry()?;
    let exported = export::last_export_map(root);
    let mut status = serde_json::Map::new();
    for d in &reg.domains {
        if let Some(c) = cfg.domains.get(&d.id) {
            let expanded = c.expanded_root();
            let exists = expanded.as_ref().is_some_and(|p| p.is_dir());
            let note_count = if c.enabled && exists {
                expanded.as_ref()
                    .and_then(|p| crate::util::canonicalize(p).ok())
                    .map(|canon| fs::walk_vault_md(&canon, &c.exclude_dirs).len())
                    .unwrap_or(0)
            } else { 0 };
            status.insert(d.id.clone(), json!({
                "enabled": c.enabled,
                "exists": exists,
                "note_count": note_count,
                "effective_vault_name": c.effective_vault_name(),
                "last_memory_export_at": exported.get(&d.id).and_then(Value::as_str),
            }));
        } else {
            status.insert(d.id.clone(), json!({
                "enabled": false, "exists": false, "note_count": 0, "effective_vault_name": null, "last_memory_export_at": null,
            }));
        }
    }
    Ok((200, json!({"ok": true, "config": cfg, "status": status, "discovered_vaults": discovered})))
}

/// `PUT /api/notes/config` (and `POST` alias): validates, saves, refreshes search index and exports enabled memory views.
pub fn config_save_api(root: &Path, body: &Value) -> Result<Http> {
    let raw = if body.get("config").is_some_and(Value::is_object) { &body["config"] } else { body };
    let parsed: NotesConfig = match serde_json::from_value(raw.clone()) {
        Ok(c) => c,
        Err(e) => return Ok(crate::api::error(400, format!("配置格式无效：{e}"))),
    };
    let saved = match config::save(root, &parsed) {
        Ok(s) => s,
        Err(e) => return Ok(crate::api::error(400, e)),
    };
    let _ = crate::search::sync_index_force_notes(root);
    let mut export_errors = vec![];
    for res in export::sync_all_memory_views(root) {
        if let Err(e) = res { export_errors.push(e); }
    }
    let (_, mut payload) = config_get_api(root)?;
    payload["config"] = json!(saved);
    if !export_errors.is_empty() { payload["export_warnings"] = json!(export_errors); }
    Ok((200, payload))
}

/// `GET /api/notes/list?domain=<d>&q=<q>&limit=50`
pub fn list_api(root: &Path, domain: &str, q: Option<&str>, limit: usize) -> Result<Http> {
    match list_notes(root, domain, q, limit) {
        Ok(notes) => Ok((200, json!({"ok": true, "domain": domain, "count": notes.len(), "notes": notes}))),
        Err(e) => Ok(crate::api::error(400, e)),
    }
}

/// `GET /api/notes/search?domain=<d>&q=<q>&tag=<t>&limit=20`
pub fn search_api(root: &Path, domain: &str, q: &str, tag: Option<&str>, limit: usize) -> Result<Http> {
    let dom = if domain.trim().is_empty() { "all" } else { domain.trim() };
    match search_notes(root, dom, q, tag, limit) {
        Ok(hits) => Ok((200, json!({"ok": true, "domain": dom, "query": q.trim(), "count": hits.len(), "hits": hits}))),
        Err(e) => Ok(crate::api::error(400, e)),
    }
}

/// `GET /api/notes/read?domain=<d>&path=<rel>&max_chars=...`
pub fn read_api(root: &Path, domain: &str, path: &str, max_chars: usize) -> Result<Http> {
    match read_note(root, domain, path, max_chars) {
        Ok(doc) => Ok((200, json!({"ok": true, "note": doc}))),
        Err(e) => Ok(crate::api::error(400, e)),
    }
}

/// `POST /api/notes/save`: owner-triggered save from Ask Zeno reply, Todo artifact, or Task Session delivery.
pub fn save_api(root: &Path, body: &Value) -> Result<Http> {
    let domain = s(&body["domain"]).trim().to_string();
    if domain.is_empty() { return Ok(crate::api::error(400, "domain 不能为空")); }
    let subdir = util::first_str(body, &["subdir"]).map(str::to_string);
    let tags: Vec<String> = body["tags"].as_array()
        .into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();

    // Shortcut: export a harvested task session card (`proposal_id` set).
    if let Some(pid) = util::first_str(body, &["proposal_id"]) {
        let include_files = body["include_files"] != false;
        return match export_task_delivery(root, &domain, pid, subdir, tags, include_files) {
            Ok(v) => {
                let _ = crate::search::sync_index_force_notes(root);
                Ok((200, v))
            }
            Err(e) => Ok(crate::api::error(400, e)),
        };
    }

    let req = SaveNoteRequest {
        domain,
        title: s(&body["title"]),
        content: s(&body["content"]),
        subdir,
        tags,
        source_kind: util::first_str(body, &["source_kind"]).unwrap_or("manual").into(),
        todo_id: util::first_str(body, &["todo_id"]).map(str::to_string),
        source_ids: body["source_ids"].as_array()
            .into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        actor: "owner".into(),
    };
    match save_new_note(root, req) {
        Ok(res) => {
            let _ = crate::search::sync_index_force_notes(root);
            Ok((200, json!({
                "ok": true,
                "domain": res.domain,
                "path": res.path,
                "abs_path": res.abs_path,
                "title": res.title,
                "obsidian_uri": res.obsidian_uri,
                "warnings": res.warnings,
            })))
        }
        Err(e) => Ok(crate::api::error(400, e)),
    }
}

/// `POST /api/notes/export-memory`: manual trigger for one domain or all enabled domains.
pub fn export_memory_api(root: &Path, body: &Value) -> Result<Http> {
    if let Some(dom) = util::first_str(body, &["domain"]).filter(|d| *d != "all") {
        return match export::sync_domain_memory_view(root, dom) {
            Ok(Some(sum)) => Ok((200, json!({"ok": true, "exported": [sum]}))),
            Ok(None) => Ok(crate::api::error(400, "该域未启用 Obsidian 只读记忆视图")),
            Err(e) => Ok(crate::api::error(400, e)),
        };
    }
    let mut exported = vec![];
    let mut errors = vec![];
    for res in export::sync_all_memory_views(root) {
        match res {
            Ok(s) => exported.push(s),
            Err(e) => errors.push(e),
        }
    }
    Ok((200, json!({"ok": errors.is_empty(), "exported": exported, "errors": errors})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn two_domain_root() -> (tempfile::TempDir, tempfile::TempDir) {
        let zeno = root_with_domains(json!([
            {"id": "work", "label": "工作", "isolation": "strict", "inbox_dir": "inbox/work"},
            {"id": "personal", "label": "个人", "is_default": true}
        ]));
        let vaults = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vaults.path().join("Work")).unwrap();
        std::fs::create_dir_all(vaults.path().join("Personal")).unwrap();
        (zeno, vaults)
    }

    fn enable_vaults(zeno: &Path, vaults: &Path) {
        let mut cfg = NotesConfig::default();
        cfg.domains.insert("work".into(), DomainNotesConfig {
            enabled: true, root_dir: vaults.join("Work").to_string_lossy().into(), vault_name: "Work".into(), ..Default::default()
        });
        cfg.domains.insert("personal".into(), DomainNotesConfig {
            enabled: true, root_dir: vaults.join("Personal").to_string_lossy().into(), vault_name: "Personal".into(), export_memory_view: true, ..Default::default()
        });
        config::save(zeno, &cfg).unwrap();
    }

    #[test]
    fn config_enforces_domain_isolation_and_refuses_zeno_root() {
        let (zeno, vaults) = two_domain_root();
        let r = zeno.path();
        // Overlapping / nested directories across domains are refused.
        let mut overlap = NotesConfig::default();
        overlap.domains.insert("work".into(), DomainNotesConfig { enabled: true, root_dir: vaults.path().to_string_lossy().into(), ..Default::default() });
        overlap.domains.insert("personal".into(), DomainNotesConfig { enabled: true, root_dir: vaults.path().join("Personal").to_string_lossy().into(), ..Default::default() });
        assert!(config::save(r, &overlap).unwrap_err().contains("重合或嵌套"));

        // Pointing at Zeno data root is refused.
        let mut in_zeno = NotesConfig::default();
        in_zeno.domains.insert("personal".into(), DomainNotesConfig { enabled: true, root_dir: r.join("notes").to_string_lossy().into(), ..Default::default() });
        assert!(config::save(r, &in_zeno).unwrap_err().contains("Zeno 数据目录"));

        // Independent per-domain vaults succeed.
        enable_vaults(r, vaults.path());
        assert_eq!(config::enabled_domains(r).len(), 2);
    }

    #[test]
    fn save_new_note_never_overwrites_redacts_and_guards_domains() {
        let (zeno, vaults) = two_domain_root();
        let r = zeno.path();
        util::write_json(&r.join("config/domain_guard.json"), &json!({"extra_terms": {"work": ["AcmeCorp"]}})).unwrap();
        enable_vaults(r, vaults.path());

        let fake_secret = "sk-abcdefghijklmnopqrstuv";
        let first = save_new_note(r, SaveNoteRequest {
            domain: "personal".into(), title: "旅行计划".into(),
            content: format!("带护照，密钥 token={fake_secret} 不要外泄"),
            actor: "ai".into(), source_kind: "chat_tool".into(), ..Default::default()
        }).unwrap();
        assert!(first.path.starts_with("Inbox/Zeno/"));
        assert!(first.obsidian_uri.as_deref().unwrap().starts_with("obsidian://open?vault=Personal&file="));
        let disk1 = util::read_text(Path::new(&first.abs_path)).unwrap();
        assert!(disk1.contains("<redacted>") && !disk1.contains(fake_secret), "{disk1}");
        assert!(disk1.contains("domain: personal") && disk1.contains("created_by: zeno"));

        // Saving same title again produces `-2.md` instead of overwriting.
        let second = save_new_note(r, SaveNoteRequest {
            domain: "personal".into(), title: "旅行计划".into(),
            content: "第二版补充".into(), actor: "ai".into(), ..Default::default()
        }).unwrap();
        assert_ne!(first.path, second.path);
        assert!(second.path.ends_with("-2.md"), "{}", second.path);

        // AI write containing strict work marker into personal vault is hard-blocked.
        let leak = save_new_note(r, SaveNoteRequest {
            domain: "personal".into(), title: "笔记".into(),
            content: "关于 AcmeCorp 的内部架构".into(), actor: "ai".into(), ..Default::default()
        });
        assert!(leak.is_err(), "AI cross-domain leak must be blocked");

        // Owner UI write succeeds with warning instead of blocking.
        let owner_res = save_new_note(r, SaveNoteRequest {
            domain: "personal".into(), title: "个人备忘".into(),
            content: "提一句 AcmeCorp".into(), actor: "owner".into(), ..Default::default()
        }).unwrap();
        assert!(!owner_res.warnings.is_empty());

        // A malformed guard config refuses both (never a silent "no warnings").
        std::fs::write(r.join(crate::domain_guard::CONFIG_FILE), "{").unwrap();
        for actor in ["owner", "ai"] {
            let err = save_new_note(r, SaveNoteRequest { domain: "personal".into(), title: "备忘".into(), content: "无关内容".into(), actor: actor.into(), ..Default::default() }).unwrap_err();
            assert!(err.contains(crate::domain_guard::CONFIG_FILE), "{actor}: {err}");
        }
    }

    #[test]
    fn approved_edit_checks_hash_and_backs_up_original() {
        let (zeno, vaults) = two_domain_root();
        let r = zeno.path();
        enable_vaults(r, vaults.path());
        let note = vaults.path().join("Personal/Projects/Plan.md");
        util::atomic_write(&note, b"# Plan\n\n- Step 1\n").unwrap();

        let (dom, payload) = prepare_edit_payload(r, "personal", "Projects/Plan.md", "append", "- Step 2").unwrap();
        assert_eq!(dom, "personal");
        assert!(payload.diff.contains("+- Step 2"), "{}", payload.diff);

        // Apply succeeds and backs up original.
        let val = json!(payload);
        let rel = apply_approved_edit(r, "personal", &val).unwrap();
        assert_eq!(rel, "Projects/Plan.md");
        assert!(util::read_text(&note).unwrap().contains("- Step 2"));
        assert!(std::fs::read_dir(r.join("state/backups")).unwrap().count() >= 1);

        // Re-applying with stale base_hash fails without clobbering.
        assert!(matches!(apply_approved_edit(r, "personal", &val), Err(NoteEditError::Stale(_))));
    }

    #[test]
    fn memory_view_exports_clean_readonly_mirror() {
        let (zeno, vaults) = two_domain_root();
        let r = zeno.path();
        enable_vaults(r, vaults.path());
        // The pool's memory view mirrors its part of the global layer.
        util::atomic_write(&r.join("memory/MEMORY.md"),
            "# 长期记忆\n\n## 偏好与规则\n\n- 周末喜欢去图书馆 `mem:a1b2c3d4` `kind:pref` `by:owner` `seen:2026-12-10`\n".as_bytes()).unwrap();
        let sum = sync_domain_memory_view(r, "personal").unwrap().unwrap();
        assert!(sum.files_written >= 2);
        let mem_md = util::read_text(&vaults.path().join("Personal/_ZenoMemory/Memory.md")).unwrap();
        assert!(mem_md.contains("周末喜欢去图书馆") && !mem_md.contains("mem:a1b2c3d4") && mem_md.contains("READ-ONLY MIRROR"), "{mem_md}");
        // Vault walker skips `_ZenoMemory` so search never double-indexes memory.
        let walked = fs::walk_vault_md(&std::fs::canonicalize(vaults.path().join("Personal")).unwrap(), &[]);
        assert!(walked.is_empty(), "expected _ZenoMemory skipped, got {walked:?}");
    }

    fn three_space_root() -> (tempfile::TempDir, tempfile::TempDir) {
        let zeno = root_with_domains(json!([
            {"id": "work", "label": "工作", "isolation": "strict", "inbox_dir": "inbox/work"},
            {"id": "personal", "label": "个人", "is_default": true},
            {"id": "family", "label": "家庭", "isolation": "normal", "inbox_dir": "inbox/family"}
        ]));
        let vaults = tempfile::tempdir().unwrap();
        for d in ["Main/.obsidian", "Main/Work", "Main/Personal"] { std::fs::create_dir_all(vaults.path().join(d)).unwrap(); }
        (zeno, vaults)
    }

    fn vault(dir: &Path, export: bool) -> DomainNotesConfig {
        DomainNotesConfig { enabled: true, root_dir: dir.to_string_lossy().into(), export_memory_view: export, ..Default::default() }
    }

    #[test]
    fn overlap_check_applies_only_when_a_strict_space_is_involved() {
        let (zeno, vaults) = three_space_root();
        let (r, main) = (zeno.path(), vaults.path().join("Main"));
        // Two normal spaces may share one vault root, or nest.
        let mut shared = NotesConfig::default();
        shared.domains.insert("personal".into(), vault(&main, false));
        shared.domains.insert("family".into(), vault(&main, false));
        config::save(r, &shared).unwrap();
        shared.domains.insert("family".into(), vault(&main.join("Personal"), false));
        config::save(r, &shared).unwrap();
        assert_eq!(config::enabled_domains(r).len(), 2);

        // A strict space may not share the root with (or nest in / around) a normal one.
        for (work_dir, personal_dir) in [(main.clone(), main.clone()), (main.join("Work"), main.clone()), (main.clone(), main.join("Personal"))] {
            let mut bad = NotesConfig::default();
            bad.domains.insert("work".into(), vault(&work_dir, false));
            bad.domains.insert("personal".into(), vault(&personal_dir, false));
            let err = config::save(r, &bad).unwrap_err();
            assert!(err.contains("重合或嵌套") && err.contains("严格隔离的域「work」"), "{err}");
        }

        // Sibling subfolders of one vault pass: the strict space gets its own directory.
        let mut siblings = NotesConfig::default();
        siblings.domains.insert("work".into(), vault(&main.join("Work"), false));
        siblings.domains.insert("personal".into(), vault(&main.join("Personal"), false));
        siblings.domains.insert("family".into(), vault(&main.join("Personal"), false));
        config::save(r, &siblings).unwrap();
        assert_eq!(config::enabled_domains(r).len(), 3);
    }

    #[test]
    fn subfolder_roots_link_into_the_enclosing_obsidian_vault() {
        let (_zeno, vaults) = three_space_root();
        let main = vaults.path().join("Main");
        let sub = vault(&main.join("Work"), false);
        assert_eq!(sub.vault_base().unwrap(), main);
        assert_eq!(sub.effective_vault_name().as_deref(), Some("Main"));
        assert_eq!(obsidian_uri(&sub, "Inbox/Zeno/Plan A.md").as_deref(), Some("obsidian://open?vault=Main&file=Work%2FInbox%2FZeno%2FPlan%20A"));
        assert_eq!(obsidian_uri(&sub, ""), None);
        // Explicit vault_name only renames; the subfolder prefix stays.
        let named = DomainNotesConfig { vault_name: "My Vault".into(), ..sub.clone() };
        assert_eq!(obsidian_uri(&named, "x.md").as_deref(), Some("obsidian://open?vault=My%20Vault&file=Work%2Fx"));
        // `.obsidian` in root_dir itself, or nowhere: unchanged behaviour (root basename, path relative to root).
        let at_root = vault(&main, false);
        assert_eq!(obsidian_uri(&at_root, "x.md").as_deref(), Some("obsidian://open?vault=Main&file=x"));
        let plain = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(plain.path().join("Loose")).unwrap();
        let loose = vault(&plain.path().join("Loose"), false);
        assert_eq!((loose.vault_base().unwrap(), loose.effective_vault_name().unwrap()), (plain.path().join("Loose"), "Loose".to_string()));
        assert_eq!(obsidian_uri(&loose, "x.md").as_deref(), Some("obsidian://open?vault=Loose&file=x"));
    }

    #[test]
    fn shared_vault_memory_views_use_per_domain_subfolders() {
        let (zeno, vaults) = three_space_root();
        let (r, main) = (zeno.path(), vaults.path().join("Main/Personal"));
        let mut cfg = NotesConfig::default();
        cfg.domains.insert("personal".into(), vault(&main, true));
        cfg.domains.insert("family".into(), vault(&main, true));
        config::save(r, &cfg).unwrap();
        util::atomic_write(&r.join("memory/MEMORY.md"), "# 长期记忆\n\n## 偏好\n\n- 喜欢图书馆 `mem:a1b2c3d4` `kind:pref` `by:owner`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/domains/family.md"), "# 家庭 记忆\n\n## 偏好\n\n- 周日家庭聚餐 `mem:b1b2c3d4` `kind:pref` `by:owner`\n".as_bytes()).unwrap();
        let sums = sync_all_memory_views(r);
        assert!(sums.iter().all(Result::is_ok), "{:?}", sums.iter().filter_map(|s| s.as_ref().err()).collect::<Vec<_>>());
        let view = main.join(config::MEMORY_VIEW_DIR);
        let (p, f) = (util::read_text(&view.join("personal/Memory.md")).unwrap(), util::read_text(&view.join("family/Memory.md")).unwrap());
        assert!(p.contains("喜欢图书馆") && !p.contains("周日家庭聚餐") && f.contains("周日家庭聚餐") && !f.contains("喜欢图书馆"));
        assert!(util::read_text(&view.join("family/README.md")).unwrap().contains("[[Personal/_ZenoMemory/family/Memory|Memory]]"));
        assert!(!view.join("Memory.md").exists(), "shared vault must not get a flat mirror");
        // Both spaces write the same `Inbox/Zeno/` of the shared vault without clobbering each other.
        let save = |dom: &str| save_new_note(r, SaveNoteRequest { domain: dom.into(), title: "同名".into(), content: dom.into(), actor: "owner".into(), ..Default::default() }).unwrap();
        let (a, b) = (save("personal"), save("family"));
        assert_ne!(a.abs_path, b.abs_path);
        assert!(a.obsidian_uri.unwrap().contains("file=Personal%2FInbox%2FZeno%2F"));
    }
}
