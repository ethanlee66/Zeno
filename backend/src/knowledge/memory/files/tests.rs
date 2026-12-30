use super::*;
use super::migrate::migrate_global;
use crate::knowledge::memory::facts::Origin;
use crate::base::testkit::root_with_domains;
use serde_json::json;

fn fixture() -> tempfile::TempDir {
    let root = root_with_domains(json!([
        {"id": "family", "label": "家庭"},
        {"id": "personal", "label": "个人", "aliases": ["私聊"], "is_default": true},
        {"id": "company", "label": "Acme", "aliases": ["acme", "公司"], "work": true},
        {"id": "studio", "label": "Studio", "aliases": ["side", "副业"], "work": true}
    ]));
    let r = root.path();
    util::atomic_write(&r.join(MEMORY), "# Long-Term Memory\n\n> 说明\n\n## 基本档案\n- **使用者**：测试主人\n- **公司主线（Acme）**：内网 GitLab\n- **副业创业主线（Studio）**：CNB\n\n## 偏好与习惯\n- 汇报采用精炼清单。\n- 严格遵守 Acme / Studio 的隔离\n- [side] 报价走工单（2026-12-01）\n\n## 关键项目与协作人物备忘\n- **Acme · 看板**：协作同事甲、乙。\n- **家庭 · 纪念日**：12 月 20 日\n".as_bytes()).unwrap();
    util::atomic_write(&r.join(DECISIONS), "# Decisions\n\n| 日期 | 域 | 决策内容 | 背景 / 备注 |\n| :--- | :--- | :--- | :--- |\n| 2026-12-03 | System | 建立统一工作区 | 分目录 |\n| 2026-12-04 | Studio | 报价不打折 | 合伙人定 |\n".as_bytes()).unwrap();
    root
}

#[test]
fn migration_dry_run_apply_and_idempotency() {
    let root = fixture();
    let r = root.path();
    let plan = plan_migration(r, "2026-12-08").unwrap();
    assert!(!r.join(DOMAINS_DIR).exists(), "dry-run must not write");
    let get = |rel: &str| plan.changes.iter().find(|c| c.rel == rel).unwrap().after.clone();
    let mem = get(MEMORY);
    assert!(mem.contains("- **使用者**：测试主人 `mem:") && mem.contains("`kind:fact` `by:legacy` `seen:2026-12-08`"));
    assert!(mem.contains("- 汇报采用精炼清单。 `mem:") && mem.contains("`kind:pref`") && mem.contains("严格遵守 Acme / Studio 的隔离 `mem:"));
    assert!(!mem.contains("公司主线") && !mem.contains("报价") && !mem.contains("看板") && !mem.contains("纪念日"));
    let company = get(&domain_rel("company"));
    assert!(company.starts_with("# Acme 记忆\n") && company.contains("## 基本档案\n\n- **公司主线（Acme）**：内网 GitLab `mem:") && company.contains("## 项目\n\n- **Acme · 看板**"));
    let studio = get(&domain_rel("studio"));
    assert!(studio.contains("- 报价走工单 `mem:") && studio.contains("`seen:2026-12-01`") && studio.contains("- 报价不打折；合伙人定 `mem:") && studio.contains("`kind:rule` `by:legacy` `seen:2026-12-04`"));
    assert!(get(&domain_rel("family")).contains("纪念日"));
    // Every registered domain without a file gets a skeleton, even with nothing moved in — except the pool, whose
    // memory is the global layer.
    assert!(!plan.changes.iter().any(|c| c.rel == domain_rel("personal")), "no skeleton is ever created for the pool");
    assert!(company.contains("## 人物\n\n## 项目\n\n- **Acme · 看板**") && company.contains("## 长期承诺\n\n## 基本档案\n\n- **公司主线"));
    // A section emptied by the move is dropped; sections that keep content stay.
    assert!(!mem.contains("## 关键项目与协作人物备忘") && mem.contains("## 基本档案\n- **使用者**") && mem.contains("## 偏好与习惯"));
    let dec = get(DECISIONS);
    assert!(dec.contains("| 2026-12-03 | System | 建立统一工作区 | 分目录 `mem:") && dec.contains("`seen:2026-12-03` |") && !dec.contains("报价不打折"));
    let diff = plan.render();
    assert!(diff.contains("--- a/memory/MEMORY.md") && diff.contains("--- /dev/null\n+++ b/memory/domains/company.md") && diff.contains("-- **公司主线（Acme）**"));

    let backup = apply_migration(r, &plan, "test").unwrap();
    assert!(util::read_text(&backup.join(MEMORY)).unwrap().contains("公司主线") && !backup.join(domain_rel("company")).exists());
    assert_eq!(read_rel(r, MEMORY), mem);
    let again = plan_migration(r, "2026-12-09").unwrap();
    assert!(again.changes.is_empty(), "{}", again.render());

    let facts = load_all(r);
    let f = facts.iter().find(|f| f.text.starts_with("报价不打折")).unwrap();
    assert_eq!((f.domain.as_str(), f.kind, f.origin), ("studio", Some(FactKind::Rule), Some(Origin::Legacy)));
}

#[test]
fn only_sections_emptied_by_this_run_are_dropped() {
    let n = vec![DomainNames::new("company", "Acme", &[])];
    let raw = "# M\n\n## 原本就空\n\n## 全部迁出\n- **Acme · a**\n- **Acme · b**\n\n## 有说明\n> 备注\n- **Acme · c**\n\n## 部分迁出\n- **Acme · d**\n- 全局事实\n";
    let (out, moved) = migrate_global(raw, &n, "2026-12-08", false);
    assert_eq!(moved.len(), 4);
    assert!(out.contains("## 原本就空\n\n## 有说明\n> 备注\n\n## 部分迁出\n- 全局事实 `mem:") && !out.contains("全部迁出"), "{out}");
    assert_eq!(migrate_global(&out, &n, "2026-12-08", false).0, out);
}

#[test]
fn global_views_drop_domain_lines() {
    let root = fixture();
    let r = root.path();
    let mem = global_memory_text(r).unwrap();
    assert!(mem.contains("测试主人") && mem.contains("汇报采用精炼清单") && mem.contains("## 关键项目"));
    assert!(!mem.contains("公司主线") && !mem.contains("报价") && !mem.contains("看板") && !mem.contains("纪念日"));
    let dec = global_decisions_text(r).unwrap();
    assert!(dec.contains("| 日期 | 域 |") && dec.contains("建立统一工作区") && !dec.contains("报价不打折"));
    apply_migration(r, &plan_migration(r, "2026-12-08").unwrap(), "t").unwrap();
    let (mem, dec) = (global_memory_text(r).unwrap(), global_decisions_text(r).unwrap());
    assert!(!mem.contains("`mem:") && !dec.contains("`mem:") && dec.contains("| 2026-12-03 | System | 建立统一工作区 | 分目录 |"));
    assert_eq!(global_section(r, "基本档案"), "- **使用者**：测试主人");
}

#[test]
fn target_and_index_paths() {
    let root = fixture();
    let r = root.path();
    assert_eq!(target_rel(r, "domain_memory", "side").unwrap(), "memory/domains/studio.md");
    assert!(target_rel(r, "domain_memory", "global").is_err() && target_rel(r, "x", "global").is_err());
    assert_eq!(target_rel(r, "soul", "global").unwrap(), SOUL);
    util::atomic_write(&r.join(archive_rel("studio")), b"- old\n").unwrap();
    util::atomic_write(&r.join(domain_rel("company")), b"- x\n").unwrap();
    util::atomic_write(&r.join(page_rel(&pages_rel("studio"), "people/zhang-san")), b"# Zhang San\n- x\n").unwrap();
    util::atomic_write(&r.join(page_rel(&pages_rel("studio"), "projects/p-0a0b0c0d")), b"# x\n").unwrap();
    util::atomic_write(&r.join(format!("{DOMAINS_DIR}/studio/people/Bad Name.md")), b"- not a page\n").unwrap();
    let idx = index_files(r, &["company".into(), "studio".into()]);
    let doms: Vec<_> = idx.iter().map(|(p, d)| (p.strip_prefix(r).unwrap().to_string_lossy().into_owned(), d.clone())).collect();
    assert_eq!(doms, vec![
        (domain_rel("company"), "company".into()), (archive_rel("studio"), "studio".into()),
        (page_rel(&pages_rel("studio"), "people/zhang-san"), "studio".into()), (page_rel(&pages_rel("studio"), "projects/p-0a0b0c0d"), "studio".into()),
        (MEMORY.into(), "all".into()), (DECISIONS.into(), "all".into()),
    ], "entity pages are indexed under their domain; invalid page names are skipped");
    assert!(load_all_pages(r).iter().all(|f| f.domain == "studio" && f.page.as_deref() == Some("people/zhang-san") && f.section == "Zhang San"));
    assert!(load_all(r).iter().all(|f| f.page.is_none()), "pages are not part of the always-loaded set");
}

#[test]
fn scoped_paths_cover_own_page_dir_and_deny_other_domains_pages() {
    let root = fixture();
    let r = root.path();
    let ids: Vec<String> = ["family", "personal", "company", "studio"].map(String::from).to_vec();
    for (id, key) in [("company", "people/a"), ("studio", "projects/b"), ("ghost", "people/c")] { util::atomic_write(&r.join(page_rel(&pages_rel(id), key)), b"# t\n").unwrap(); }
    let (readable, denied) = scoped_read_paths(r, "company", &ids);
    let page = r.join(page_rel(&pages_rel("company"), "people/a"));
    assert!(readable.iter().any(|p| page.starts_with(p) && p.ends_with("domains/company")), "{readable:?}");
    assert!(!denied.iter().any(|p| page.starts_with(p)), "own pages are never denied");
    for other in ["studio", "family", "ghost"] {
        let dir = r.join(pages_rel(other));
        assert!(denied.contains(&dir), "{other} page dir must be denied: {denied:?}");
    }
    let studio_page = r.join(page_rel(&pages_rel("studio"), "projects/b"));
    assert!(!readable.iter().any(|p| studio_page.starts_with(p)));
}

#[test]
fn sessions_read_the_global_layer_but_not_the_pools_legacy_files() {
    let root = fixture();
    let r = root.path();
    let ids: Vec<String> = ["family", "personal", "company", "studio"].map(String::from).to_vec();
    util::atomic_write(&r.join(page_rel(GLOBAL_PAGES_DIR, "people/lao-wang")), b"# Lao Wang\n").unwrap();
    util::atomic_write(&r.join(domain_rel("personal")), b"- legacy\n").unwrap();
    let (readable, denied) = scoped_read_paths(r, "company", &ids);
    let page = r.join(page_rel(GLOBAL_PAGES_DIR, "people/lao-wang"));
    assert!(readable.iter().any(|p| page.starts_with(p)) && !denied.iter().any(|p| page.starts_with(p)), "{readable:?}");
    assert!(readable.contains(&r.join("memory/projects")) && readable.contains(&r.join(MEMORY)));
    assert!(denied.contains(&r.join(domain_rel("personal"))), "unmerged legacy lines never passed the global guard");
    let (own, denied) = scoped_read_paths(r, "personal", &ids);
    assert!(!own.contains(&r.join(domain_rel("personal"))) && denied.contains(&r.join(domain_rel("personal"))) && own.contains(&r.join("memory/people")), "the pool reads the global layer only");
}

#[test]
fn leftover_pool_files_are_never_read_and_pool_tags_stay_global() {
    let root = fixture();
    let r = root.path();
    util::atomic_write(&r.join(domain_rel("personal")), "# 个人 记忆\n\n## 人物\n\n- 老王是邻居 `mem:0c000001` `kind:person`\n\n## 偏好与规则\n\n- 周末不安排工作 `mem:0c000005` `kind:pref`\n".as_bytes()).unwrap();
    util::atomic_write(&r.join(page_rel(&pages_rel("personal"), "people/lao-wang")), "# 老王\n\n- **老王**：住城东 `mem:0c000003` `kind:person`\n".as_bytes()).unwrap();
    let legacy = |f: &Fact| ["老王", "周末不安排"].iter().any(|t| f.text.contains(t));
    assert!(!load_all(r).iter().chain(load_all_pages(r).iter()).chain(load_pages(r, "personal").iter()).any(legacy), "no reader sees a leftover pool file");
    assert!(!index_files(r, &["personal".into(), "company".into()]).iter().any(|(p, _)| p.starts_with(r.join(DOMAINS_DIR))));
    let chat = crate::knowledge::memory::inject_chat(r, "personal", "老王 周末");
    assert!(![&chat.pinned, &chat.standing, &chat.relevant].iter().any(|t| t.contains("老王") || t.contains("周末不安排")), "{chat:?}");
    assert!(!crate::knowledge::memory::list_facts(r, &Scope::Global, true).iter().chain(crate::knowledge::memory::list_facts(r, &Scope::Domain("personal".into()), false).iter()).any(|f| f.text.contains("老王")));
    // The checkup tells the owner the file is not read and how to merge it.
    let ck = crate::knowledge::memory::checkup::run(r, chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), false).unwrap();
    assert!(ck.report.scopes[0].issues.iter().any(|i| i.kind == crate::knowledge::memory::checkup::LEGACY_POOL && i.detail.contains("memory-merge-pool --apply")), "{:?}", ck.report.scopes[0].issues);
    // `- [personal]` tags in MEMORY.md are global (the pool is the global layer); attributing a bold lead to the pool
    // is too. These are global-file lines, not the legacy file.
    util::atomic_write(&r.join(MEMORY), "## 偏好\n- [私聊] 喜欢喝茶\n- **个人 · 作息**：早睡\n".as_bytes()).unwrap();
    let g = load_all(r);
    assert!(g.iter().filter(|f| f.source_file == MEMORY).all(|f| f.domain == "all"), "{g:?}");
    assert!(global_memory_text(r).unwrap().contains("喜欢喝茶") && global_memory_text(r).unwrap().contains("早睡"));
}

#[test]
fn merge_pool_routes_every_line_and_removes_the_legacy_files() {
    let root = fixture();
    let r = root.path();
    let legacy = "# 个人 记忆\n\n## 人物\n\n- [[people/lao-wang]] 老王：邻居 `mem:0c000001` `kind:person` `by:owner` `seen:2026-12-01`\n- Acme 的同事周五聚餐 `mem:0c000002` `kind:fact`\n- Acme 和 Studio 合办年会 `mem:0c000006` `kind:fact`\n\n## 偏好与规则\n\n- 周末不安排工作 `kind:pref` `by:owner`\n- 汇报采用精炼清单\n";
    util::atomic_write(&r.join(domain_rel("personal")), legacy.as_bytes()).unwrap();
    util::atomic_write(&r.join(page_rel(&pages_rel("personal"), "people/lao-wang")), "# 老王\n\n> 邻居\n\n- **老王**：住城东 `mem:0c000003` `kind:person`\n- 老王在 Studio 兼职 `mem:0c000007` `kind:person`\n".as_bytes()).unwrap();
    util::atomic_write(&r.join(page_rel(GLOBAL_PAGES_DIR, "people/lao-wang")), "# 老王\n\n- **老王**：爱下棋 `mem:0d000001` `kind:person`\n".as_bytes()).unwrap();
    util::atomic_write(&r.join(archive_rel("personal")), "# personal 归档记忆\n- 旧的健身卡 `mem:0c000004` `kind:fact`\n- Studio 旧报价单 `mem:0c000008` `kind:fact`\n".as_bytes()).unwrap();
    let company = "# Acme 记忆\n\n## 人物\n\n- 已有同事甲 `mem:0e000001` `kind:person`\n";
    util::atomic_write(&r.join(domain_rel("company")), company.as_bytes()).unwrap();
    let mem_before = read_rel(r, MEMORY);
    let plan = plan_pool_merge(r, "2026-12-20").unwrap();
    // Dry run: nothing written.
    assert_eq!((read_rel(r, MEMORY), read_rel(r, &domain_rel("personal"))), (mem_before.clone(), legacy.to_string()));
    assert_eq!((plan.moved, plan.duplicates, plan.removes.len()), (6, 1, 3), "{}", plan.render());
    assert!(!plan.summary().contains("Acme") && !plan.summary().contains("老王"), "the summary carries counts only");

    let backup = apply_pool_merge(r, &plan, "test").unwrap();
    let mem = read_rel(r, MEMORY);
    assert!(mem.contains("## 人物\n\n- [[people/lao-wang]] 老王：邻居 `mem:0c000001`") && mem.contains("- 周末不安排工作 `mem:") && mem.contains("- Acme 的同事周五聚餐 `mem:0c000002`") && mem.contains("- Acme 和 Studio 合办年会 `mem:0c000006`"), "{mem}");
    assert_eq!(mem.matches("汇报采用精炼清单").count(), 1, "near-duplicates of global lines are skipped");
    let page = read_rel(r, &page_rel(GLOBAL_PAGES_DIR, "people/lao-wang"));
    assert!(page.contains("爱下棋") && page.contains("住城东") && page.contains("- 老王在 Studio 兼职 `mem:0c000007`"), "{page}");
    let ck = crate::knowledge::memory::checkup::run(r, chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), false).unwrap();
    let issues: Vec<&str> = ck.report.scopes.iter().flat_map(|s| s.issues.iter().map(|i| i.kind.as_str())).collect();
    assert!(!issues.iter().any(|k| [crate::knowledge::memory::checkup::ORPHAN_PAGE, crate::knowledge::memory::checkup::BROKEN_LINK, crate::knowledge::memory::checkup::LEGACY_POOL].contains(k)), "{issues:?}");
    let garch = read_rel(r, &archive_rel(GLOBAL_ARCHIVE));
    assert!(garch.contains("## memory\n\n- 旧的健身卡 `mem:0c000004`") && garch.contains("- Studio 旧报价单 `mem:0c000008`"), "an archived line stays archived: {garch}");
    // Every legacy file is gone (backed up first).
    assert!(!r.join(domain_rel("personal")).exists() && !r.join(archive_rel("personal")).exists() && !r.join(pages_rel("personal")).exists());
    assert_eq!(util::read_text(&backup.join(domain_rel("personal"))).unwrap(), legacy);
    assert!(backup.join(page_rel(&pages_rel("personal"), "people/lao-wang")).is_file() && backup.join(MEMORY).is_file());
    assert!(backup.starts_with(r.join("state/backups")));
    assert_eq!(read_rel(r, &domain_rel("company")), company, "no other workspace is written");
    // Idempotent: nothing left to plan.
    let again = plan_pool_merge(r, "2026-12-21").unwrap();
    assert!(again.is_empty() && !pool_legacy_exists(r, "personal"), "{}", again.render());
}

#[test]
fn interrupted_pool_merge_rerun_never_duplicates_the_global_archive() {
    let root = fixture();
    let r = root.path();
    let legacy = [
        (domain_rel("personal"), "## 人物\n\n- Acme 和 Studio 合办年会 `mem:0c000006` `kind:fact`\n- 周末不安排工作 `kind:pref` `by:owner`\n"),
        (archive_rel("personal"), "# personal 归档记忆\n- 旧的健身卡 `mem:0c000004` `kind:fact`\n- 旧的会员卡 `kind:fact`\n"),
    ];
    for (rel, text) in &legacy { util::atomic_write(&r.join(rel), text.as_bytes()).unwrap(); }
    let backup = apply_pool_merge(r, &plan_pool_merge(r, "2026-12-20").unwrap(), "first").unwrap();
    let once = read_rel(r, &archive_rel(GLOBAL_ARCHIVE));
    assert!(once.contains("旧的健身卡") && once.contains("旧的会员卡"), "{once}");
    // Interrupted after the writes, before the legacy files were removed: they are back, the rerun skips what is there.
    for (rel, _) in &legacy { util::atomic_write(&r.join(rel), &std::fs::read(backup.join(rel)).unwrap()).unwrap(); }
    let again = plan_pool_merge(r, "2026-12-21").unwrap();
    assert!(!again.changes.iter().any(|c| c.rel == archive_rel(GLOBAL_ARCHIVE)), "{}", again.render());
    apply_pool_merge(r, &again, "second").unwrap();
    let garch = read_rel(r, &archive_rel(GLOBAL_ARCHIVE));
    for text in ["旧的健身卡", "旧的会员卡"] { assert_eq!(garch.matches(text).count(), 1, "{text}: {garch}"); }
    for text in ["周末不安排工作", "合办年会"] { assert_eq!(read_rel(r, MEMORY).matches(text).count(), 1, "{text}"); }
    assert!(!pool_legacy_exists(r, "personal"));
}

#[test]
fn backups_name_their_file_and_rotate_per_file() {
    let root = fixture();
    let r = root.path();
    let edit = |domain: &str, n: usize| {
        let t = resolve_target(r, "domain_memory", domain).unwrap();
        edit_bundle(r, &t, "memory-review", |b, _| { b.docs[0].text = format!("{}- 第 {n} 条\n", b.docs[0].text); Ok(()) }).unwrap();
    };
    edit("family", 0);
    edit("family", 1);
    for n in 0..25 { edit("studio", n); }
    let names: Vec<String> = std::fs::read_dir(r.join("state/backups")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let count = |prefix: &str| names.iter().filter(|n| n.starts_with(prefix)).count();
    assert_eq!(count("memory-review-memory-domains-studio.md-"), 20, "{names:?}");
    assert_eq!(count("memory-review-memory-domains-family.md-"), 1, "another file's backup survives nightly writes elsewhere");
    assert_eq!(backup_name("memory-owner", &page_rel(&pages_rel("studio"), "people/zhang-san")), "memory-owner-memory-domains-studio-people-zhang-san.md");
}

#[test]
fn a_pool_called_global_keeps_the_global_archive() {
    let root = crate::base::testkit::root_with_domains(serde_json::json!([{"id": "global", "label": "Global", "is_default": true}]));
    util::atomic_write(&root.path().join(archive_rel(GLOBAL_ARCHIVE)), "## memory\n- 旧事实 `mem:0000aaaa` `kind:fact`\n".as_bytes()).unwrap();
    let plan = plan_pool_merge(root.path(), "2026-12-29").unwrap();
    assert!(plan.removes.is_empty() && plan.changes.iter().all(|c| c.rel == MEMORY), "{:?}", plan.removes);
}
