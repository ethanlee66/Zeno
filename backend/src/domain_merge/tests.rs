use super::*;
use crate::{session_store::{self as store, seed_chat, seed_row, seed_runner}, testkit::root_with_domains, todos::Todos};
use std::collections::{BTreeMap, HashMap};

const FROM: &str = "family";
/// Every spelling of the source (id, label, short label / brief tag, alias, inbox basename), lowercased.
const SPELLINGS: [&str; 5] = ["family", "家庭", "家", "fam", "house"];

fn fixture() -> tempfile::TempDir {
    root_with_domains(json!([
        {"id": "personal", "label": "个人", "is_default": true, "inbox_dir": "inbox/personal"},
        {"id": "family", "label": "家庭", "brief_tag": "家", "aliases": ["fam"], "isolation": "strict", "inbox_dir": "inbox/house"},
        {"id": "work", "label": "Acme", "aliases": ["acme"], "isolation": "strict", "work": true}
    ]))
}

/// Memory paths come from the facade (`memory_paths_only_reachable_through_facade`).
fn mem_rel(id: &str) -> String { memory::domain_memory_rels(id)[0].clone() }
fn mem_pages(id: &str) -> String { memory::domain_memory_rels(id)[1].clone() }
fn global_rel() -> String { memory::target_rel(Path::new("."), "memory", "").unwrap() }

fn w(r: &Path, rel: &str, v: Value) { util::write_json(&r.join(rel), &v).unwrap(); }
fn t(r: &Path, rel: &str, text: &str) { util::atomic_write(&r.join(rel), text.as_bytes()).unwrap(); }

fn mail_acct(id: &str) -> Value { json!({"id": id, "provider": "imap", "host": "imap.example.com", "username": "u@example.com", "auth": "password", "env_var": format!("MAIL_{id}")}) }

/// Seeds the store that `step` rewrites (one arm per step of [`STEPS`], so a new step fails here until seeded).
fn seed(step: &str, r: &Path) {
    match step {
        "sources" => w(r, "config/sources.json", json!({"version": 2, "connections": [
            {"id": "personal-github", "kind": "github", "enabled": true, "workspace": "personal", "config": {"repos": ["me/blog"]}},
            {"id": "personal-mail", "kind": "mail", "enabled": true, "workspace": "personal", "config": {"accounts": [mail_acct("main")]}},
            {"id": "family-github", "kind": "github", "enabled": true, "workspace": "family", "config": {"repos": ["kid/homework"]}},
            {"id": "family-dt2", "kind": "dingtalk", "enabled": false, "primary": false, "workspace": "fam", "config": {}},
            {"id": "family-feishu", "kind": "feishu", "enabled": false, "workspace": "family", "config": {"profile": "fam", "streams": [{"event_key": "im.message.receive_v1", "as": "bot", "enabled": true}]}},
            {"id": "family-mail", "kind": "mail", "enabled": true, "workspace": "family", "config": {"accounts": [mail_acct("mbox2")]}},
        ], "wechat": {"enabled": false}})),
        "snapshots" => {
            t(r, "inbox/house/github/repos.json", r#"{"domain": "family", "items": []}"#);
            t(r, "inbox/house/dingtalk/family-dt2/msgs.json", r#"{"domain": "house"}"#);
            t(r, "inbox/house/mail/mbox2/2026-12-20.json", r#"{"domain": "family", "account": "mbox2", "messages": [{"id": "mail:000000000001"}]}"#);
            t(r, "inbox/house/feishu/2026-12-20.jsonl", "{\"id\": \"om_1\", \"domain\": \"house\"}\n{\"id\": \"om_2\", \"domain\": \"house\"}\n");
            w(r, "state/sync_status.json", json!({"day": "2026-12-20", "cursors": {"house_feishu": "2026-12-20T10:00:00+08:00", "house_mail_mbox2": {"uidvalidity": 1, "last_uid": 9}, "personal_mail_main": {"uidvalidity": 2}},
                "sources": {"house_github": {"status": "ok"}, "house_dingtalk_family-dt2": {"status": "disabled"}}, "daily_increments": {"house_feishu": 3}}));
            w(r, "state/seen_ids.json", json!({"mail:family:mbox2": ["mail:000000000001"], "feishu:fam": ["om_1"]}));
        }
        "inbox" => {
            t(r, "inbox/house/wechat_today.json", r#"{"domain": "house", "items": []}"#);
            t(r, "inbox/house/notes.md", "家庭笔记\n");
            t(r, "inbox/house/hooks/events-2026-12-20.jsonl", "{\"hook_id\": \"h1\", \"domain\": \"family\"}\n");
            t(r, "inbox/house/clash.txt", "from\n");
            t(r, "inbox/personal/clash.txt", "into\n");
        }
        "buckets" => w(r, "inbox/wechat/buckets.json", json!({"default_bucket": "私聊", "buckets": {
            "家庭群": {"domain": "fam", "chat_keywords": ["家人群"]}, "工作群": {"domain": "work", "chat_keywords": ["acme"]}, "私聊": {"domain": "personal"}}})),
        "events" => w(r, "config/events.json", json!({
            "coding_loop": {"domains": ["family", "work"], "exclude_domains": ["family"],
                "general": {"domains": ["family"], "exclude_domains": []}}})),
        "memory_config" => w(r, "config/memory.json", json!({"dreaming": {"domains": ["family"]}})),
        "notes" => w(r, "config/notes.json", json!({"version": 1, "domains": {"family": {"enabled": false, "root_dir": "", "vault_name": "Home"}}})),
        "personas" => w(r, "config/personas.json", json!({"default_persona": "zeno", "personas": [{"id": "homey", "label": "Homey", "domains": ["family", "personal"]}]})),
        "skills" => t(r, "skills/local/kid-skill/SKILL.md", "---\nid: kid-skill\ndomains: [family, work]\n---\nbody\n"),
        "hooks_bot" => {
            w(r, "config/hooks.json", json!({"rules": [{"id": "ci", "domain": "fam", "secret_env": "X"}]}));
            w(r, "config/bot.json", json!({"feishu": {"default_domain": "family"}}));
        }
        "guard_terms" => w(r, "config/domain_guard.json", json!({"extra_terms": {"family": ["小宝"], "work": ["Acme内网"]}})),
        "repos" => w(r, "config/repos.json", json!({"version": 1, "repos": [
            {"workspace": "personal", "name": "blog", "path": "/tmp/blog"}, {"workspace": "fam", "name": "photos", "path": "/tmp/photos", "keywords": ["相册"]}]})),
        "todos" => {
            t(r, "todos/personal.md", "# 个人 待办\n\n> 最后更新：2026-12-20 10:00\n\n## 🔴 待分拣\n- （无）\n\n## 🟡 进行中\n- [ ] 写周报\n\n## 🟢 稍后\n\n## ✅ 已完成\n- [x] 交水费 2026-12-01\n");
            t(r, "todos/family.md", "# 家庭 待办\n\n> 最后更新：2026-12-20 10:00\n\n## 🔴 待分拣\n- [ ] `[NEW][P1]` 订周末餐厅 `due:2026-12-27`\n  - 来源：wx3:123\n\n## 🟡 进行中\n- [ ] 孩子报名钢琴课 #已有标签\n  - [ ] 比较三家机构\n- [ ] 修水龙头 `id:fixed-tap`\n\n## 🟢 稍后\n- [ ] 整理相册\n\n## ✅ 已完成\n- [x] 买牛奶 2026-12-10\n");
        }
        "todo_archives" => {
            t(r, "todos/archive/family-2026-10.md", "# family 2026-10 归档\n\n- [x] 十月旧事 2026-10-02\n");
            t(r, "todos/archive/family-2026-11.md", "# family 2026-11 归档\n\n- [x] 十一月旧事 2026-11-02\n");
            t(r, "todos/archive/personal-2026-11.md", "# personal 2026-11 归档\n\n- [x] 个人旧事 2026-11-03\n");
        }
        "memory" => {
            t(r, &global_rel(), "# Zeno 长期记忆\n\n## 事实\n- 主人喜欢简洁\n");
            t(r, &mem_rel("family"), "# 家庭 记忆\n\n## 事实\n- 家庭 周日聚餐\n- 孩子学钢琴\n- Acme 年会带家属\n");
            t(r, &format!("{}/people/mom.md", mem_pages("family")), "# 妈妈\n\n- 生日在三月\n");
            t(r, "memory/archive/family.md", "# family 归档记忆\n- 旧的家庭安排\n");
        }
        "state_dirs" => {
            let payload = crate::proposals::SessionProposalPayload {
                repo_path: crate::projects::session_workspace_dir(r, "family", "p_aaaaaaaaaaaa").to_string_lossy().into_owned(), ..Default::default()
            };
            w(r, "state/proposals/family/p_aaaaaaaaaaaa.json", json!({"id": "p_aaaaaaaaaaaa", "kind": "task_session", "domain": "family", "status": "pending_approval",
                "content_hash": crate::proposals::compute_content_hash("family", &payload), "payload": payload}));
            w(r, "state/verifications/family/p_aaaaaaaaaaaa.json", json!({"proposal_id": "p_aaaaaaaaaaaa", "domain": "family"}));
            w(r, "state/artifacts/family/abc123.json", json!({"todo_id": "abc123", "domain": "family", "runs": []}));
            w(r, "state/outbox/family/d1.json", json!({"id": "d1", "domain": "family", "channel": "wechat"}));
            w(r, "state/attachments/family/abcd/manifest.json", json!({"domain": "family"}));
            w(r, "state/task_groups/family/g_1.json", json!({"id": "g_1", "domain": "family", "card_domains": {"p_aaaaaaaaaaaa": "family"}}));
            w(r, "state/task_lessons/family/p_aaaaaaaaaaaa.json", json!({"domain": "family"}));
            t(r, "state/deliverables/family/p_aaaaaaaaaaaa/DELIVERY.md", "done\n");
            // Fixed-name entries both sides have: merged by rule, never a conflict.
            t(r, "state/verifications/family/logs/p_aaaaaaaaaaaa-gate.log", "ok\n");
            t(r, "state/verifications/personal/logs/p_cccccccccccc-gate.log", "ok\n");
            t(r, "state/attachments/family/.DS_Store", "x");
            t(r, "state/attachments/personal/.DS_Store", "y");
            t(r, "state/attachments/family/same0000/a.png", "PNG");
            t(r, "state/attachments/personal/same0000/a.png", "PNG");
        }
        "session_workspaces" => {
            let dir = crate::projects::session_workspace_dir(r, "family", "p_aaaaaaaaaaaa");
            t(r, &rel_of(r, &dir.join("DELIVERY.md")), "draft\n");
            seed_runner(r, "sess1", json!({"state": "completed", "domain": "family", "todo_id": "abc123",
                "workspace_path": dir.to_string_lossy(), "inputs_dir": dir.join("inputs").to_string_lossy()}), vec![json!({"role": "user", "text": "hi"})], vec![json!({"kind": "turn_start"})]);
        }
        "session_queues" => {
            w(r, "state/sessions/queues/todo__family__abc123.json", json!({"paused": false, "items": []}));
            t(r, "state/sessions/queues/todo__family__abc123.lock", "");
            w(r, "state/sessions/queues/session__family__p_fam01.json", json!({"paused": false, "items": []}));
        }
        "state_records" => {
            seed_chat(r, json!({"id": "s_fam00001", "domain": "family", "messages": [{"role": "user", "content": "hi",
                "attachments": [{"path": "state/attachments/family/abcd/manifest.json"}, {"path": r.join("inbox/house/notes.md").to_string_lossy()}]}]}));
            w(r, "state/chat_pending/s_fam00001.json", json!({"domain": "family", "items": []}));
            w(r, "state/evolution/e_1.json", json!({"id": "e_1", "kind": "memory_update", "scope": "family", "target": "domain_memory"}));
            w(r, "state/notes_export.json", json!({"family": "2026-12-20T10:00:00+08:00"}));
            w(r, "state/chat_queue/s_fam00001.json", json!({"items": [], "paused": false}));
            seed_row(r, "chat_children", json!({"id": "c_fam01", "target": {"domain": "family", "proposal_id": "p_fam01"}, "parent_chat": "s_fam00001", "title": "Trip"}));
            seed_row(r, "dispatches", json!({"id": "d_fam01", "child_id": "c_fam01", "message": "Plan it", "chat_session": "s_fam00001", "state": "completed"}));
            w(r, "state/triage_reviewed.json", json!({"items": [{"id": "wx3:1", "domain": "fam"}]}));
            w(r, "state/decisions.json", json!({"2026-12-20": {"wx3:9": {"decision": "rejected", "domain": "家庭"}}}));
            w(r, "state/memory/dream_cursor.json", json!({"family": {"last": "2026-12-19"}, "personal": {"last": "2026-12-18"}}));
            w(r, "state/memory/habits_cursor.json", json!({"family": {"seen": {"rs-agy-1": 3}, "last_run_at": "2026-12-19"}}));
            w(r, "state/memory/habits.json", json!({"family": [{"id": "h1", "text": "先说结论"}], "personal": [{"id": "h2", "text": "说明影响"}]}));
            w(r, "state/brain_state.json", json!({"last_run_by_domain": {"family": "2026-12-20T10:00:00+08:00"}, "last_event_id_by_domain": {"family": "e1"}}));
            w(r, "state/merge_hints.json", json!({"sessions": {"family/p_aaaaaaaaaaaa": {"repo": "/tmp/x", "commits": []}}}));
            // Task groups spanning workspaces (`state/task_groups/all/`) and a group of another workspace linked to a
            // todo of the source: the card / todo domains are stored under keys of their own.
            w(r, "state/task_groups/all/g_2.json", json!({"id": "g_2", "domain": "all", "status": "running", "todo_id": "abc123", "todo_domain": "fam",
                "children": ["p_aaaaaaaaaaaa", "p_dddddddddddd"], "card_domains": {"p_aaaaaaaaaaaa": "family", "p_dddddddddddd": "work"}}));
            w(r, "state/task_groups/work/g_3.json", json!({"id": "g_3", "domain": "work", "todo_id": "abc123", "todo_domain": "家庭",
                "children": ["p_eeeeeeeeeeee"], "card_domains": {"p_eeeeeeeeeeee": "work"}}));
        }
        "views" => t(r, "state/views/family/run-1/marker", "x"),
        "domains" | "search_index" => {}
        other => panic!("step `{other}` has no seed in the completeness fixture"),
    }
}

fn seeded() -> tempfile::TempDir {
    let root = fixture();
    for st in STEPS { seed(st.id, root.path()); }
    root
}

fn args(from: &str) -> MergeArgs { MergeArgs { from: from.into(), allow_strict: true, ..Default::default() } }

/// Paths that keep history by design: backups / archives, locks, the search db, append-only logs and WeChat message
/// history (aliases resolve it).
fn excluded(rel: &str) -> bool {
    ["state/backups/", "state/archived-snapshots/", "state/locks/", "state/search.db"].iter().any(|p| rel.starts_with(p))
        || (rel.starts_with("state/") && (rel.ends_with(".jsonl") || rel.ends_with(".log")))
        || (rel.starts_with("inbox/wechat/") && rel != "inbox/wechat/buckets.json")
}

/// Every file below the root. The conversation database is compared by content (its files change on every read): one
/// entry per session.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = vec![];
    files_under(root, &mut files);
    let mut out: BTreeMap<String, Vec<u8>> = files.into_iter().map(|f| (rel_of(root, &f), f)).filter(|(r, _)| !r.starts_with("state/locks/") && !r.starts_with(store::DB_FILE))
        .filter_map(|(r, f)| match fs::read(&f) {
            Ok(bytes) => Some((r, bytes)),
            // Gone since the listing, like the `-wal` file of the search index when its last connection closes.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => panic!("{r}: {e}"),
        }).collect();
    store::read(root, |c| {
        for id in store::chat_ids(c)? { let x = store::get_chat(c, &id)?.unwrap(); out.insert(format!("{}/chat/{id}.json", store::DB_FILE), json!([x.header, x.messages]).to_string().into_bytes()); }
        for id in store::runner_ids(c)? { let x = store::get_runner(c, &id)?.unwrap(); out.insert(format!("{}/task/{id}.json", store::DB_FILE), json!([x.meta, x.messages, x.events]).to_string().into_bytes()); }
        Ok(())
    }).unwrap();
    out
}

fn chat(r: &Path, id: &str) -> store::RawChat { store::read(r, |c| store::get_chat(c, id)).unwrap().unwrap() }
fn runner(r: &Path, id: &str) -> store::RawRunner { store::read(r, |c| store::get_runner(c, id)).unwrap().unwrap() }

/// Directory prefixes the merge moves away: no stored string may still point into them.
const OLD_PREFIXES: [&str; 11] = ["inbox/house/", "session-workspaces/family/", "state/proposals/family/", "state/verifications/family/", "state/artifacts/family/",
    "state/outbox/family/", "state/attachments/family/", "state/task_groups/family/", "state/task_lessons/family/", "state/deliverables/family/", "inbox/house\""];

/// `(file, key)` pairs under `state/` whose value may still equal a spelling of the source (none so far).
const STATE_VALUE_ALLOW: [(&str, &str); 0] = [];

fn named(v: &Value, hits: &mut Vec<String>, at: &str) { named_at(v, hits, at, "") }

/// Under `state/` any string value equal to a spelling of the source is a leftover, whatever its key (a domain stored
/// under a key no step knows about, like a task group's `card_domains`); elsewhere only the known keys are checked
/// (config files legitimately hold labels, e.g. a vault named "Home").
fn named_at(v: &Value, hits: &mut Vec<String>, at: &str, key: &str) {
    match v {
        Value::String(x) => {
            if OLD_PREFIXES.iter().any(|p| x.contains(p) || x.ends_with(p.trim_end_matches('/'))) { hits.push(format!("{at}: path {x}")); }
            if at.starts_with("state/") && SPELLINGS.contains(&norm(x).as_str()) && !STATE_VALUE_ALLOW.iter().any(|(f, k)| *f == at && *k == key) {
                hits.push(format!("{at}: value {key}={x}"));
            }
        }
        Value::Object(o) => for (k, x) in o {
            if SPELLINGS.contains(&norm(k).as_str()) { hits.push(format!("{at}: key {k}")); }
            if DOMAIN_KEYS.contains(&k.as_str()) && x.as_str().is_some_and(|x| SPELLINGS.contains(&norm(x).as_str())) { hits.push(format!("{at}: {k}={x}")); }
            named_at(x, hits, at, k);
        },
        Value::Array(a) => for x in a { named_at(x, hits, at, key); },
        _ => {}
    }
}

fn leftovers(root: &Path) -> Vec<String> {
    let mut hits = vec![];
    for (rel, bytes) in tree(root).into_iter().filter(|(r, _)| !excluded(r)) {
        let comps: Vec<&str> = rel.split('/').collect();
        if comps.iter().any(|c| SPELLINGS.contains(c) || c.strip_suffix(".md").is_some_and(|c| SPELLINGS.contains(&c)) || c.strip_suffix(".json").is_some_and(|c| SPELLINGS.contains(&c))) {
            hits.push(format!("path {rel}"));
        }
        let text = String::from_utf8_lossy(&bytes);
        if rel.ends_with(".json") { if let Ok(v) = serde_json::from_str::<Value>(&text) { named(&v, &mut hits, &rel); } }
        if rel.ends_with(".jsonl") { for l in text.lines() { if let Ok(v) = serde_json::from_str::<Value>(l) { named(&v, &mut hits, &rel); } } }
    }
    hits
}

/// Credential names each collector resolves to: explicit names, else the defaults (keyed by connection / account).
fn resolved(root: &Path) -> BTreeMap<String, (Option<String>, Option<String>)> {
    let reg = Todos::new(root).registry().unwrap();
    let (_, cols) = sources::load(root, &reg).unwrap();
    cols.iter().map(|c| {
        let name = |k: &str| Some(s(&c.config[k])).filter(|v| !v.is_empty());
        let key = match &c.account { Some(a) => format!("mail:{a}"), None => c.connection.clone() };
        let names = if sources::no_explicit_credential(&c.config) { (c.default_keychain_service(), c.default_env_var()) } else { (name("keychain_service"), name("env_var")) };
        (key, names)
    }).collect()
}

fn todo_ids(root: &Path, dom: &str) -> Vec<(String, bool, Vec<String>)> {
    Todos::new(root).list(dom, true).unwrap().into_iter().map(|t| (t.id, t.done, t.tags)).collect()
}

#[test]
fn completeness_every_store_is_moved_or_rewritten() {
    let root = seeded();
    let r = root.path();
    let before_ids = todo_ids(r, FROM);
    let creds_before = resolved(r);
    assert!(!leftovers(r).is_empty());
    let res = apply(r, &args(FROM)).unwrap();
    assert_eq!(res.steps_done.len(), STEPS.len(), "{:?}", res.steps_done);
    let left = leftovers(r);
    assert!(left.is_empty(), "{left:#?}");
    // Registry: `family` gone, every spelling resolves to the pool.
    let reg = Todos::new(r).registry().unwrap();
    assert!(reg.domains.iter().all(|d| d.id != FROM));
    for sp in SPELLINGS { assert_eq!(reg.message_domain(sp).as_deref(), Some("personal"), "{sp}"); }
    // Todos: ids unchanged, tags only on open top-level ones.
    let after: HashMap<String, (bool, Vec<String>)> = todo_ids(r, "personal").into_iter().map(|(i, d, t)| (i, (d, t))).collect();
    for (id, done, _) in &before_ids { assert!(after.contains_key(id), "{id} lost"); assert_eq!(after[id].0, *done); }
    let text = fs::read_to_string(r.join("todos/personal.md")).unwrap();
    assert!(text.contains("订周末餐厅 `due:2026-12-27` #家庭") && text.contains("整理相册 #家庭") && text.contains("修水龙头 `id:fixed-tap` #家庭"), "{text}");
    assert!(text.contains("买牛奶 2026-12-10 `id:") && !text.contains("买牛奶 2026-12-10 #"), "{text}");
    assert!(text.contains("孩子报名钢琴课 #已有标签 #家庭") && text.contains("  - [ ] 比较三家机构 `id:"), "{text}");
    assert!(!r.join("todos/family.md").exists());
    // Sources: cursors / seen / snapshots follow the new source keys; credential names resolve as before.
    let status = util::read_json(&r.join("state/sync_status.json"));
    assert_eq!(status["cursors"]["personal_feishu"], "2026-12-20T10:00:00+08:00");
    assert_eq!(status["cursors"]["personal_mail_mbox2"]["last_uid"], 9);
    assert_eq!(status["sources"]["personal_github_family-github"]["status"], "ok");
    assert_eq!(status["sources"]["personal_dingtalk_family-dt2"]["status"], "disabled");
    assert_eq!(status["daily_increments"]["personal_feishu"], 3);
    assert_eq!(util::read_json(&r.join("state/seen_ids.json"))["mail:personal:mbox2"][0], "mail:000000000001");
    for rel in ["inbox/personal/github/family-github/repos.json", "inbox/personal/dingtalk/family-dt2/msgs.json", "inbox/personal/mail/mbox2/2026-12-20.json",
        "inbox/personal/feishu/2026-12-20.jsonl", "inbox/personal/notes.md", "inbox/personal/hooks/events-2026-12-20.jsonl"] {
        assert!(r.join(rel).is_file(), "{rel}");
    }
    assert_eq!(fs::read_to_string(r.join("inbox/personal/clash.txt")).unwrap(), "into\n");
    assert!(!r.join("inbox/house").exists());
    let creds_after = resolved(r);
    for (k, v) in &creds_before { assert_eq!(creds_after.get(k), Some(v), "{k}"); }
    let sdoc = util::read_json(&r.join("config/sources.json"));
    assert_eq!(sdoc["connections"].as_array().unwrap().len(), 5, "family-mail merged into personal-mail");
    // The Feishu connection keeps its realtime streams.
    let streams = crate::events::stream::public_rows(r, &reg);
    assert_eq!((streams.len(), &streams[0]["domain"], &streams[0]["profile"]), (1, &json!("personal"), &json!("fam")));
    let gh = sdoc["connections"].as_array().unwrap().iter().find(|c| c["id"] == "family-github").unwrap();
    assert_eq!((gh["workspace"].as_str(), gh["primary"].as_bool()), (Some("personal"), Some(false)));
    // Memory: lines join the global layer (the source's own label no longer holds them back); a line naming
    // another strict workspace moves into that workspace's memory, never the global layer.
    let mem = fs::read_to_string(r.join(global_rel())).unwrap();
    assert!(mem.contains("孩子学钢琴") && mem.contains("家庭 周日聚餐") && !mem.contains("Acme 年会"), "{mem}");
    assert!(r.join("memory/people/mom.md").is_file());
    let work = fs::read_to_string(r.join(mem_rel("work"))).unwrap();
    assert!(work.contains("## 事实\n\n- Acme 年会带家属 `mem:"), "{work}");
    assert!(!r.join(mem_rel(FROM)).exists() && !r.join(mem_pages(FROM)).exists());
    let mut archived = vec![];
    files_under(&r.join("state/archived-snapshots"), &mut archived);
    assert!(archived.iter().any(|p| fs::read_to_string(p).unwrap_or_default() == "from\n"));
    // Config rewrites.
    let ev = util::read_json(&r.join("config/events.json"));
    assert_eq!(ev["coding_loop"]["domains"], json!(["work"]));
    assert_eq!(ev["coding_loop"]["general"]["domains"], json!(["personal"]));
    assert_eq!(ev["coding_loop"]["exclude_domains"], json!([]));
    assert_eq!(util::read_json(&r.join("config/memory.json"))["dreaming"]["domains"], json!(["personal"]));
    assert!(util::read_json(&r.join("config/notes.json"))["domains"]["personal"].is_object());
    assert_eq!(util::read_json(&r.join("config/personas.json"))["personas"][0]["domains"], json!(["personal"]));
    assert!(fs::read_to_string(r.join("skills/local/kid-skill/SKILL.md")).unwrap().contains("domains: [personal, work]"));
    assert!(util::read_json(&r.join("config/domain_guard.json"))["extra_terms"].get("family").is_none());
    assert_eq!(util::read_json(&r.join("config/repos.json"))["repos"], json!([{"workspace": "personal", "name": "blog", "path": "/tmp/blog"}, {"workspace": "personal", "name": "photos", "path": "/tmp/photos", "keywords": ["相册"]}]));
    let repos = crate::projects::list_by_domain(r).unwrap();
    assert_eq!(repos.iter().find(|(d, _)| d == "personal").map(|(_, v)| v.len()), Some(2));
    let buckets = util::read_json(&r.join("inbox/wechat/buckets.json"));
    assert_eq!(buckets["buckets"]["家庭群"]["domain"], "personal");
    assert_eq!(fs::read_to_string(r.join("todos/archive/personal-2026-10.md")).unwrap(), "# family 2026-10 归档\n\n- [x] 十月旧事 2026-10-02\n");
    let nov = fs::read_to_string(r.join("todos/archive/personal-2026-11.md")).unwrap();
    assert!(nov.contains("个人旧事") && nov.contains("十一月旧事"), "{nov}");
    // State: records moved, card hash re-derived for the new domain, queue renamed, cursors re-keyed.
    let card = util::read_json(&r.join("state/proposals/personal/p_aaaaaaaaaaaa.json"));
    let payload: crate::proposals::SessionProposalPayload = serde_json::from_value(card["payload"].clone()).unwrap();
    assert_eq!(s(&card["content_hash"]), crate::proposals::compute_content_hash("personal", &payload));
    assert!(r.join("state/sessions/queues/todo__personal__abc123.json").is_file() && r.join("state/sessions/queues/session__personal__p_fam01.json").is_file());
    assert_eq!(crate::dispatch::store::child(r, "c_fam01").unwrap().target.scope(), Some(Scope::session("personal", "p_fam01")));
    let mut saved = vec![];
    files_under(&r.join("state/backups"), &mut saved);
    assert!(saved.iter().any(|p| p.ends_with("sessions/chat_children/c_fam01.json")), "saved before it is rewritten");
    assert!(r.join("state/verifications/personal/logs/p_aaaaaaaaaaaa-gate.log").is_file() && r.join("state/verifications/personal/logs/p_cccccccccccc-gate.log").is_file());
    assert_eq!(fs::read_to_string(r.join("state/attachments/personal/.DS_Store")).unwrap(), "y");
    assert_eq!(util::read_json(&r.join("state/memory/dream_cursor.json"))["personal"]["last"], "2026-12-18");
    assert_eq!(util::read_json(&r.join("state/memory/habits_cursor.json")), json!({"personal": {"seen": {"rs-agy-1": 3}, "last_run_at": "2026-12-19"}}));
    assert_eq!(util::read_json(&r.join("state/memory/habits.json")), json!({"personal": [{"id": "h2", "text": "说明影响"}, {"id": "h1", "text": "先说结论"}]}));
    assert!(util::read_json(&r.join("state/merge_hints.json"))["sessions"]["personal/p_aaaaaaaaaaaa"].is_object());
    assert!(!r.join("state/views/family").exists());
    // Task groups find their cards and todo again (cross-workspace, moved and other-workspace groups).
    let group = |rel: &str| util::read_json(&r.join("state/task_groups").join(rel));
    let g2 = group("all/g_2.json");
    assert_eq!((s(&g2["card_domains"]["p_aaaaaaaaaaaa"]), s(&g2["card_domains"]["p_dddddddddddd"]), s(&g2["todo_domain"])), ("personal".into(), "work".into(), "personal".into()));
    assert!(crate::proposals::read_proposal(r, "personal", "p_aaaaaaaaaaaa").unwrap().is_some());
    assert_eq!(group("personal/g_1.json")["card_domains"]["p_aaaaaaaaaaaa"], "personal");
    assert_eq!(group("work/g_3.json")["todo_domain"], "personal");
    let card_dir = crate::projects::session_workspace_dir(r, "personal", "p_aaaaaaaaaaaa");
    assert!(card_dir.join("DELIVERY.md").is_file() && s(&card["payload"]["repo_path"]) == card_dir.to_string_lossy());
    let run = runner(r, "sess1");
    assert_eq!((&run.meta["workspace_path"], &run.meta["domain"]), (&json!(card_dir.to_string_lossy()), &json!("personal")));
    assert_eq!((run.messages.len(), run.events.len()), (1, 1));
    let talk = chat(r, "s_fam00001");
    assert_eq!(talk.header["domain"], "personal");
    assert_eq!(talk.messages[0]["attachments"][0]["path"], "state/attachments/personal/abcd/manifest.json");
    assert_eq!(talk.messages[0]["attachments"][1]["path"], json!(r.join("inbox/personal/notes.md").to_string_lossy()));
    assert_eq!(util::read_json(&r.join("state/evolution/e_1.json"))["scope"], "personal");
    assert!(util::read_json(&r.join("state/notes_export.json"))["personal"].is_string());
    // Backup holds every touched original; a second run finds nothing to merge.
    let backup = r.join(&res.backup);
    for rel in ["files/todos/family.md", "files/config/sources.json", "files/config/domains.json", "files/inbox/house/notes.md", &format!("files/{}", mem_rel("family")), JOURNAL] {
        assert!(backup.join(rel).exists(), "{rel}");
    }
    assert_eq!(util::read_json(&backup.join("sessions/chat_sessions/s_fam00001.json"))["header"]["domain"], "family");
    assert_eq!(util::read_json(&backup.join("sessions/runner_sessions/sess1.json"))["meta"]["domain"], "family");
    assert_eq!(util::read_json(&backup.join(JOURNAL))["status"], "done");
    assert!(!r.join(format!("state/locks/todos-{FROM}.lock")).exists() && r.join("state/locks/todos-personal.lock").exists());
    assert_eq!(plan(r, &args(FROM)).unwrap_err().code, "invalid", "`family` is a spelling of the pool now");
}

#[test]
fn chat_rows_of_both_spaces_stay_readable_after_the_merge() {
    let row = |id: &str| format!("{{\"id\": \"slack:{id}\", \"chat_id\": \"C1\", \"create_time\": \"2026-12-20T10:00:00+08:00\"}}\n");
    let conn = |id: &str, ws: &str| json!({"id": id, "kind": "slack", "enabled": true, "workspace": ws, "config": {}});
    // Connections of the source / the target; a space without one still has the days of a removed connection.
    for (from, into) in [(true, true), (true, false), (false, true), (false, false)] {
        let root = fixture();
        let r = root.path();
        let mut conns = vec![];
        if from { conns.push(conn("fam-slack", "family")); }
        if into { conns.push(conn("me-slack", "personal")); }
        w(r, "config/sources.json", json!({"version": 2, "connections": conns}));
        t(r, "inbox/house/slack/2026-12-20.jsonl", &row("theirs"));
        t(r, "inbox/house/slack/old/2026-12-20.jsonl", &row("older"));
        w(r, "inbox/house/slack/latest.json", json!({"api_status": "ok"}));
        t(r, "inbox/personal/slack/2026-12-20.jsonl", &row("mine"));
        w(r, "inbox/personal/slack/latest.json", json!({"api_status": "ok"}));
        apply(r, &args("family")).unwrap_or_else(|e| panic!("{from} {into}: {e}"));
        for id in ["slack:theirs", "slack:older", "slack:mine"] { assert!(crate::chat_rows::find(r, "inbox/personal", id).is_some(), "{from} {into}: {id}"); }
        assert!(!r.join("inbox/house").exists());
    }
}

#[test]
fn strict_needs_confirmation_and_plan_lists_visibility_dry_run_writes_nothing() {
    let root = seeded();
    let r = root.path();
    let before = tree(r);
    let err = plan(r, &MergeArgs { from: "fam".into(), ..Default::default() }).unwrap_err();
    assert_eq!(err.code, "confirm_required");
    let vis = err.visibility.join("\n");
    for want in ["待办", "记忆", "收件快照", "repos.json", "隔离标识", "转入那个工作区的记忆"] { assert!(vis.contains(want), "{want}: {vis}"); }
    assert_eq!(apply(r, &MergeArgs { from: "fam".into(), ..Default::default() }).unwrap_err().code, "confirm_required");
    let p = plan(r, &args("家庭")).unwrap();
    assert!(p.strict && !p.visibility.is_empty() && p.actions.iter().any(|a| a.step == "todos"));
    assert_eq!(p.tag.as_deref(), Some("家庭"));
    assert_eq!(p.aliases, ["family", "fam", "家", "家庭", "house"]);
    assert_eq!(tree(r), before, "a dry run writes nothing");
    // --no-tag / an explicit tag.
    assert_eq!(plan(r, &MergeArgs { tag: TagChoice::None, ..args(FROM) }).unwrap().tag, None);
    assert_eq!(plan(r, &MergeArgs { tag: TagChoice::Label("#home-ops".into()), ..args(FROM) }).unwrap().tag.as_deref(), Some("home-ops"));
}

#[test]
fn normal_source_needs_no_confirmation_and_untaggable_labels_skip_tags() {
    let root = root_with_domains(json!([
        {"id": "personal", "label": "Personal", "is_default": true},
        {"id": "life", "label": "Life & Co"}
    ]));
    let r = root.path();
    t(r, "todos/life.md", "# Life\n\n## 🔴 Triage\n- [ ] call plumber\n");
    let p = plan(r, &MergeArgs { from: "life".into(), ..Default::default() }).unwrap();
    assert!(!p.strict && p.visibility.is_empty() && p.tag.is_none() && p.notices.iter().any(|n| n.contains("#")), "{p:?}");
    apply(r, &MergeArgs { from: "life".into(), ..Default::default() }).unwrap();
    let text = fs::read_to_string(r.join("todos/personal.md")).unwrap();
    assert!(text.contains("call plumber `id:") && !text.contains("call plumber #"), "{text}");
}

fn refused(r: &Path, a: &MergeArgs, code: &str) {
    let before = tree(r);
    let e = apply(r, a).unwrap_err();
    assert_eq!(e.code, code, "{e}");
    assert_eq!(tree(r), before, "refused merge must not write ({e})");
    assert_eq!(plan(r, a).unwrap_err().code, code);
}

#[test]
fn every_refusal_leaves_the_root_untouched() {
    let root = seeded();
    let r = root.path();
    refused(r, &args("nope"), "not_found");
    refused(r, &MergeArgs { into: Some("fam".into()), ..args(FROM) }, "invalid");
    refused(r, &args("personal"), "invalid");
    refused(r, &MergeArgs { into: Some("work".into()), ..args(FROM) }, "invalid");
    refused(r, &MergeArgs { tag: TagChoice::Label("#12".into()), ..args(FROM) }, "invalid");
    refused(r, &MergeArgs { into: Some("nope".into()), ..args(FROM) }, "not_found");
    let with = |f: &dyn Fn(&Path)| { let root = seeded(); f(root.path()); root };
    // A second feishu; colliding mail accounts; both have a vault; colliding todo id; same-named state record;
    // snapshot target taken; overlapping inbox dirs.
    let cases: Vec<(&str, tempfile::TempDir)> = vec![
        ("飞书",  with(&|r| { let mut d = util::read_json(&r.join("config/sources.json")); d["connections"].as_array_mut().unwrap().push(json!({"id": "pf", "kind": "feishu", "workspace": "personal", "config": {"profile": "me"}})); w(r, "config/sources.json", d); })),
        ("邮箱账号 id「mbox2」", with(&|r| { let mut d = util::read_json(&r.join("config/sources.json")); d["connections"][1]["config"]["accounts"].as_array_mut().unwrap().push(mail_acct("mbox2")); w(r, "config/sources.json", d); })),
        ("Obsidian", with(&|r| w(r, "config/notes.json", json!({"version": 1, "domains": {"family": {"vault_name": "a"}, "personal": {"vault_name": "b"}}})))),
        ("待办 id 冲突", with(&|r| t(r, "todos/personal.md", "# p\n\n## 🔴 待分拣\n- [ ] 别的事 `id:fixed-tap`\n"))),
        ("state/outbox", with(&|r| w(r, "state/outbox/personal/d1.json", json!({"id": "d1", "domain": "personal"})))),
        ("state/verifications", with(&|r| t(r, "state/verifications/personal/logs/p_aaaaaaaaaaaa-gate.log", "theirs\n"))),
        ("快照目录冲突", with(&|r| t(r, "inbox/personal/github/family-github/repos.json", "{}"))),
        ("队列文件冲突", with(&|r| w(r, "state/sessions/queues/todo__personal__abc123.json", json!({"items": []})))),
    ];
    for (what, root) in &cases {
        let e = plan(root.path(), &args(FROM)).unwrap_err();
        assert_eq!(e.code, "refused", "{what}: {e}");
        assert!(e.reasons.iter().any(|x| x.contains(what)), "{what}: {e}");
        refused(root.path(), &args(FROM), "refused");
    }
    let overlap = root_with_domains(json!([{"id": "personal", "is_default": true, "inbox_dir": "inbox/p"}, {"id": "x", "inbox_dir": "inbox/p/x"}]));
    refused(overlap.path(), &args("x"), "refused");
    assert!(plan(overlap.path(), &args("x")).unwrap_err().reasons[0].contains("inbox_dir"));
    // Another workspace's inbox nested in (or around) the source's: moving the source's tree would take it along.
    for (lab, studio) in [("inbox/lab", "inbox/lab/studio"), ("inbox/garden/lab", "inbox/garden")] {
        let nested = root_with_domains(json!([{"id": "personal", "is_default": true}, {"id": "lab", "inbox_dir": lab}, {"id": "studio", "inbox_dir": studio}]));
        t(nested.path(), &format!("{studio}/keep.md"), "studio\n");
        refused(nested.path(), &args("lab"), "refused");
        assert!(plan(nested.path(), &args("lab")).unwrap_err().reasons.iter().any(|r| r.contains("inbox_dir") && r.contains("studio")), "{lab}");
    }
}

#[test]
fn work_in_flight_is_refused() {
    let busy = |f: &dyn Fn(&Path) -> Option<Lock>| {
        let root = seeded();
        let held = f(root.path());
        refused(root.path(), &args(FROM), "busy");
        drop(held);
        root
    };
    busy(&|r| Lock::wait(&r.join("state/locks/sync.lock"), 0.0).unwrap());
    busy(&|r| Lock::wait(&r.join("state/locks/chat-s_fam00001.lock"), 0.0).unwrap());
    busy(&|r| { w(r, "state/chat_queue/s_x.json", json!({"items": [{"id": "q_0000000000000001", "text": "t", "domain": "fam", "created_at": "x"}]})); None });
    busy(&|r| { seed_runner(r, "sess2", json!({"state": "running", "domain": "family"}), vec![], vec![]); None });
    busy(&|r| { w(r, "state/sessions/queues/todo__family__abc123.json", json!({"items": [{"id": "qt_1"}]})); None });
    busy(&|r| { w(r, "state/sessions/queues/session__family__p_fam01.json", json!({"items": [{"id": "qt_1"}]})); None });
    busy(&|r| { seed_row(r, "dispatches", json!({"id": "d_fam02", "child_id": "c_fam01", "state": "waiting"})); None });
}

#[test]
fn interrupted_apply_resumes_from_the_journal() {
    for stop in [3, 12, STEPS.len() - 1] {
        let root = seeded();
        let r = root.path();
        let ids = todo_ids(r, FROM);
        let partial = apply_until(r, &args(FROM), Some(stop), &|| Ok(()), &|_| ()).unwrap();
        assert_eq!(partial.steps_done.len(), stop);
        // The plan of a resumed merge works from the journal even once `family` left domains.json.
        let p = plan(r, &args(FROM)).unwrap();
        assert!(p.resume, "stop {stop}");
        let done = apply(r, &args("fam")).unwrap();
        assert_eq!(done.backup, partial.backup, "stop {stop}");
        assert_eq!(done.steps_done.len(), STEPS.len() - stop);
        assert!(leftovers(r).is_empty(), "stop {stop}: {:#?}", leftovers(r));
        let after: HashSet<String> = todo_ids(r, "personal").into_iter().map(|(i, _, _)| i).collect();
        assert!(ids.iter().all(|(i, _, _)| after.contains(i)), "stop {stop}");
        let text = fs::read_to_string(r.join("todos/personal.md")).unwrap();
        assert_eq!(text.matches("订周末餐厅").count(), 1, "stop {stop}");
        assert_eq!(plan(r, &args(FROM)).unwrap_err().code, "invalid");
    }
}

#[test]
fn todo_step_rerun_after_target_write_does_not_duplicate() {
    let root = seeded();
    let r = root.path();
    let src = fs::read_to_string(r.join("todos/family.md")).unwrap();
    let dst = fs::read_to_string(r.join("todos/personal.md")).unwrap();
    let m = todos::merge_into("family", &src, "personal", &dst, Some("家庭"), Locale::ZhCn).unwrap();
    let again = todos::merge_into("family", &src, "personal", &m.text, Some("家庭"), Locale::ZhCn).unwrap();
    assert!(again.moved_ids.is_empty() && !again.already.is_empty());
    assert_eq!(again.text, m.text);
}

#[test]
fn merge_into_a_normal_non_default_space_appends_domain_memory() {
    let root = root_with_domains(json!([
        {"id": "personal", "is_default": true}, {"id": "side", "label": "Side", "reply_style": "客气一点"}, {"id": "hobby", "label": "Hobby", "reply_style": "随意"}
    ]));
    let r = root.path();
    t(r, &mem_rel("hobby"), "# hobby\n\n## 事实\n- 周末钓鱼\n");
    t(r, &mem_rel("side"), "# side\n\n## 事实\n- 已有一条\n");
    let res = apply(r, &MergeArgs { from: "hobby".into(), into: Some("side".into()), ..Default::default() }).unwrap();
    assert_eq!(res.plan.into, "side");
    let side = fs::read_to_string(r.join(mem_rel("side"))).unwrap();
    assert!(side.contains("- 周末钓鱼") && side.contains("- 已有一条"), "{side}");
    assert!(!r.join(mem_rel("hobby")).exists() && !r.join(mem_pages("hobby")).exists());
    assert_eq!(Todos::new(r).registry().unwrap().domains.iter().map(|d| d.reply_style.as_str()).collect::<Vec<_>>(), ["", "客气一点"], "the target keeps its own reply requirement");
}

#[test]
fn http_endpoint_dry_run_apply_conflict_and_confirmation() {
    let root = seeded();
    let r = root.path();
    let mut api = crate::api::Api::new(r);
    let (st, v) = api.post("/api/config/merge", &json!({"from": "family"})).unwrap();
    assert_eq!((st, s(&v["code"])), (400, "confirm_required".into()), "{v}");
    assert!(v["visibility"].as_array().is_some_and(|a| !a.is_empty()));
    let (st, v) = api.post("/api/config/merge", &json!({"from": "family", "allow_strict": true, "tag": null})).unwrap();
    assert_eq!(st, 200, "{v}");
    assert!(v["dry_run"] == true && v["plan"]["tag"].is_null() && v["versions"]["domains"].is_string() && v["notices"].is_array());
    let versions = v["versions"].clone();
    let (st, v) = api.post("/api/config/merge", &json!({"from": "family", "allow_strict": true, "dry_run": false})).unwrap();
    assert_eq!((st, s(&v["code"])), (400, "invalid".into()), "expected_versions required: {v}");
    let mut stale = versions.clone();
    stale["domains"] = json!("0000");
    let (st, v) = api.post("/api/config/merge", &json!({"from": "family", "allow_strict": true, "dry_run": false, "expected_versions": stale})).unwrap();
    assert_eq!((st, s(&v["code"])), (409, "conflict".into()), "{v}");
    assert!(r.join("todos/family.md").exists());
    let (st, v) = api.post("/api/config/merge", &json!({"from": "family", "allow_strict": true, "dry_run": false, "expected_versions": versions})).unwrap();
    assert_eq!(st, 200, "{v}");
    assert!(v["result"]["backup"].as_str().is_some_and(|b| b.starts_with("state/backups/domain-merge-family-")));
    assert_ne!(v["versions"]["domains"], versions["domains"]);
    let (st, v) = api.post("/api/config/merge", &json!({"from": "nope"})).unwrap();
    assert_eq!((st, s(&v["code"])), (404, "not_found".into()), "{v}");
}

#[test]
fn english_root_gets_english_plan_text() {
    let root = seeded();
    crate::runtime::set_locale(root.path(), "en").unwrap().unwrap();
    let p = plan(root.path(), &args(FROM)).unwrap();
    assert!(p.actions.iter().any(|a| a.summary.contains("todo(s) join")), "{:?}", p.actions);
}

#[test]
fn executing_cards_are_busy_and_resume_keeps_its_options() {
    let root = seeded();
    let r = root.path();
    let mut card = util::read_json(&r.join("state/proposals/family/p_aaaaaaaaaaaa.json"));
    card["status"] = json!("executing");
    w(r, "state/proposals/family/p_aaaaaaaaaaaa.json", card.clone());
    refused(r, &args(FROM), "busy");
    card["status"] = json!("pending_approval");
    w(r, "state/proposals/family/p_aaaaaaaaaaaa.json", card);
    apply_until(r, &args(FROM), Some(0), &|| Ok(()), &|_| ()).unwrap();
    // An unfinished merge resumes only with its own options.
    assert_eq!(apply(r, &MergeArgs { tag: TagChoice::None, ..args(FROM) }).unwrap_err().code, "invalid");
    assert_eq!(plan(r, &MergeArgs { into: Some("work".into()), ..args(FROM) }).unwrap_err().code, "invalid");
    // Nor does it overwrite sources.json edited since the plan.
    let mut d = util::read_json(&r.join("config/sources.json"));
    d["schedule_hint"] = json!("edited");
    w(r, "config/sources.json", d);
    let e = apply(r, &args(FROM)).unwrap_err();
    assert!(e.code == "write_failed" && e.message.contains("sources.json"), "{e}");
    assert!(r.join("todos/family.md").exists());
}

#[test]
fn registered_repositories_move_fold_or_refuse() {
    let mk = |repos: Value| {
        let root = root_with_domains(json!([{"id": "personal", "is_default": true}, {"id": "side", "aliases": ["gig"]}, {"id": "lab"}]));
        crate::testkit::write_repos(root.path(), repos);
        root
    };
    let repos = |r: &Path| util::read_json(&r.join("config/repos.json"))["repos"].clone();
    // A path the target already registers (here by omitting `workspace`) keeps the target's settings and unites the
    // keywords; the others only change workspace, in place, with every key kept.
    let verify = json!({"gates": [{"name": "unit", "cmd": ["make", "test"]}]});
    let root = mk(json!([
        {"workspace": "side", "name": "solo", "path": "/tmp/solo", "verify": verify, "mine": 1},
        {"path": "/tmp/shared", "name": "shared", "keywords": ["a"], "edit_mode": "worktree"},
        {"workspace": "gig", "path": "/tmp/shared", "name": "other", "keywords": ["A", "b"], "edit_mode": "direct", "cnb_repo": "o/r"},
        {"workspace": "lab", "path": "/tmp/shared"},
    ]));
    let p = plan(root.path(), &args("side")).unwrap();
    assert!(p.actions.iter().any(|a| a.step == "repos") && p.notices.iter().any(|n| n.contains("shared") && n.contains("关键词")), "{:?}", p.notices);
    apply(root.path(), &args("side")).unwrap();
    assert_eq!(repos(root.path()), json!([
        {"workspace": "personal", "name": "solo", "path": "/tmp/solo", "verify": verify, "mine": 1},
        {"path": "/tmp/shared", "name": "shared", "keywords": ["a", "b"], "edit_mode": "worktree"},
        {"workspace": "lab", "path": "/tmp/shared"},
    ]));
    // Nothing of the source registered: untouched.
    let root = mk(json!([{"workspace": "personal", "path": "/tmp/p"}]));
    let before = fs::read(root.path().join("config/repos.json")).unwrap();
    apply(root.path(), &args("side")).unwrap();
    assert_eq!(fs::read(root.path().join("config/repos.json")).unwrap(), before);
    // An unreadable list, or one never migrated: refused, nothing written.
    let root = mk(json!([{"workspace": "nope", "path": "/tmp/p"}]));
    refused(root.path(), &args("side"), "refused");
    let root = mk(json!([]));
    fs::remove_file(root.path().join("config/repos.json")).unwrap();
    t(root.path(), "config/projects.yaml", "side:\n");
    refused(root.path(), &args("side"), "refused");
    assert!(plan(root.path(), &args("side")).unwrap_err().reasons.iter().any(|x| x.contains("migrate-bindings")));
}

#[test]
fn shared_session_workspace_parent_keeps_other_roots_entries() {
    let root = seeded();
    let r = root.path();
    let base = crate::projects::workspace_root(r);
    // Another data root's card dir and a loose file in the shared legacy scratch dir: never touched.
    t(r, &rel_of(r, &base.join("family/p_ffffffffffff/notes.md")), "foreign\n");
    t(r, &rel_of(r, &base.join("family/scratch.txt")), "shared\n");
    // A directory only this root's runner session points into is moved too; a legacy-scratch card keeps its path.
    t(r, &rel_of(r, &base.join("family/run-dir/out.md")), "mine\n");
    let mut meta = runner(r, "sess1").meta;
    meta["inputs_dir"] = json!(base.join("family/run-dir/inputs").to_string_lossy());
    seed_runner(r, "sess1", meta, vec![], vec![]);
    let payload = crate::proposals::SessionProposalPayload { repo_path: base.join("family").to_string_lossy().into_owned(), ..Default::default() };
    w(r, "state/proposals/family/p_bbbbbbbbbbbb.json", json!({"id": "p_bbbbbbbbbbbb", "kind": "task_session", "domain": "family", "status": "executed",
        "content_hash": crate::proposals::compute_content_hash("family", &payload), "payload": payload}));
    let p = plan(r, &args(FROM)).unwrap();
    assert!(p.notices.iter().any(|n| n.contains("1 张卡片指向旧的共享临时目录")), "{:?}", p.notices);
    assert!(p.notices.iter().any(|n| n.contains("退出 Zeno")), "{:?}", p.notices);
    apply(r, &args(FROM)).unwrap();
    assert_eq!(fs::read_to_string(base.join("family/p_ffffffffffff/notes.md")).unwrap(), "foreign\n");
    assert_eq!(fs::read_to_string(base.join("family/scratch.txt")).unwrap(), "shared\n");
    assert!(base.join("personal/p_aaaaaaaaaaaa/DELIVERY.md").is_file() && base.join("personal/run-dir/out.md").is_file());
    assert!(!base.join("family/p_aaaaaaaaaaaa").exists() && !base.join("family/run-dir").exists());
    let meta = runner(r, "sess1").meta;
    assert_eq!(meta["inputs_dir"], json!(base.join("personal/run-dir/inputs").to_string_lossy()));
    assert_eq!(meta["workspace_path"], json!(base.join("personal/p_aaaaaaaaaaaa").to_string_lossy()));
    let legacy = util::read_json(&r.join("state/proposals/personal/p_bbbbbbbbbbbb.json"));
    assert_eq!(legacy["payload"]["repo_path"], json!(base.join("family").to_string_lossy()));
}

#[test]
fn emptied_shared_parent_is_removed_only_when_empty() {
    let root = seeded();
    let r = root.path();
    apply(r, &args(FROM)).unwrap();
    assert!(!crate::projects::workspace_root(r).join("family").exists());
}

#[test]
fn unknown_stores_named_after_the_source_are_reported() {
    let root = seeded();
    let r = root.path();
    let clean = plan(r, &args(FROM)).unwrap();
    assert!(!clean.notices.iter().any(|n| n.contains("未知存储")), "every seeded store is handled: {:?}", clean.notices);
    t(r, "state/mystery/family/x.json", "{}");
    t(r, "exports/house.csv", "a,b\n");
    let p = plan(r, &args(FROM)).unwrap();
    for want in ["未知存储，未迁移：state/mystery/family", "未知存储，未迁移：exports/house.csv"] { assert!(p.notices.iter().any(|n| n == want), "{want}: {:?}", p.notices); }
    let res = apply(r, &args(FROM)).unwrap();
    assert!(res.plan.notices.iter().any(|n| n == "未知存储，未迁移：state/mystery/family"));
    assert!(r.join("state/mystery/family/x.json").is_file());
}

#[test]
fn memory_guard_fails_closed() {
    let root = seeded();
    let r = root.path();
    let at = STEPS.iter().position(|s| s.id == "memory").unwrap();
    apply_until(r, &args(FROM), Some(at), &|| Ok(()), &|_| ()).unwrap();
    // The guard cannot load its markers (the registry is unreadable): no line may join the global layer unchecked.
    t(r, "config/domains.json", "{");
    let before = fs::read_to_string(r.join(global_rel())).unwrap();
    let e = plan(r, &args(FROM)).unwrap_err();
    assert!(e.message.contains("隔离检查"), "{e}");
    let e = apply(r, &args(FROM)).unwrap_err();
    assert!(e.code == "write_failed" && e.message.contains("隔离检查"), "{e}");
    assert_eq!(fs::read_to_string(r.join(global_rel())).unwrap(), before);
    assert!(r.join(mem_rel(FROM)).is_file());
}

/// Reads the journal of the (single) merge of `FROM` under `r`.
fn journal_of(r: &Path) -> Value {
    let dir = fs::read_dir(r.join("state/backups")).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("domain-merge-")).unwrap();
    util::read_json(&dir.join(JOURNAL))
}

#[test]
fn a_store_changed_after_the_plan_stops_its_step_and_the_rerun_stays_strict() {
    type Plant = fn(&Path);
    let cases: [(&str, &str, Plant, Plant); 3] = [
        ("notes", "Obsidian",
            |r| w(r, "config/notes.json", json!({"version": 1, "domains": {"family": {"vault_name": "a"}, "personal": {"vault_name": "b"}}})),
            |r| w(r, "config/notes.json", json!({"version": 1, "domains": {"family": {"vault_name": "a"}}}))),
        ("todos", "fixed-tap",
            |r| t(r, "todos/personal.md", "# p\n\n## 🔴 待分拣\n- [ ] 别的事 `id:fixed-tap`\n"),
            |r| t(r, "todos/personal.md", "# p\n\n## 🔴 待分拣\n- [ ] 别的事\n")),
        ("session_queues", "todo__personal__abc123.json",
            |r| w(r, "state/sessions/queues/todo__personal__abc123.json", json!({"items": []})),
            |r| fs::remove_file(r.join("state/sessions/queues/todo__personal__abc123.json")).unwrap()),
    ];
    for (step, what, plant, unplant) in cases {
        let root = seeded();
        let r = root.path();
        let e = apply_until(r, &args(FROM), None, &|| Ok(()), &|id| if id == step { plant(r) }).unwrap_err();
        assert_eq!(e.code, "write_failed", "{step}: {e}");
        assert!(e.message.contains(what) && e.message.contains("state/backups/domain-merge-family-"), "{step}: {e}");
        let j = journal_of(r);
        assert_eq!(j["status"], "in_progress", "{step}");
        assert!(!j["done"].as_array().unwrap().iter().any(|d| d == step), "{step}: {j}");
        assert!(Todos::new(r).registry().unwrap().domains.iter().any(|d| d.id == FROM), "{step}: the workspace stays");
        // Rerunning does not wave the conflict through: the step never started.
        assert_eq!(apply(r, &args(FROM)).unwrap_err().code, "refused", "{step}");
        assert_eq!(plan(r, &args(FROM)).unwrap_err().code, "refused", "{step}");
        unplant(r);
        let res = apply(r, &args(FROM)).unwrap();
        assert!(res.plan.resume && res.steps_done.contains(&step), "{step}");
        assert!(leftovers(r).is_empty(), "{step}: {:#?}", leftovers(r));
    }
}

#[test]
fn a_resumed_strict_merge_still_needs_confirmation() {
    let root = seeded();
    let r = root.path();
    apply_until(r, &args(FROM), Some(1), &|| Ok(()), &|_| ()).unwrap();
    let bare = MergeArgs { from: "fam".into(), ..Default::default() };
    assert_eq!(plan(r, &bare).unwrap_err().code, "confirm_required");
    assert_eq!(apply(r, &bare).unwrap_err().code, "confirm_required");
    assert_eq!(journal_of(r)["done"], json!(["sources"]));
    assert!(apply(r, &args(FROM)).unwrap().plan.resume);
}

#[test]
fn an_abandoned_merge_is_not_resumed() {
    let root = seeded();
    let r = root.path();
    let partial = apply_until(r, &args(FROM), Some(1), &|| Ok(()), &|_| ()).unwrap();
    assert_eq!(abandon(r, "nope").unwrap_err().code, "not_found");
    // The owner restores the backup instead of finishing, then gives the merge up.
    copy_tree(&r.join(&partial.backup).join("files/config/sources.json"), &r.join("config/sources.json")).unwrap();
    let a = abandon(r, "家庭").unwrap();
    assert_eq!((a.backup.as_str(), a.steps_done.clone()), (partial.backup.as_str(), vec!["sources".to_string()]));
    assert_eq!(util::read_json(&r.join(&partial.backup).join(JOURNAL))["status"], "abandoned");
    assert_eq!(abandon(r, FROM).unwrap_err().code, "not_found");
    assert!(!plan(r, &args(FROM)).unwrap().resume);
    // A fresh merge (even within the same second) gets its own backup folder and runs every step.
    let res = apply(r, &args(FROM)).unwrap();
    assert_ne!(res.backup, partial.backup);
    assert_eq!(res.steps_done.len(), STEPS.len());
    assert!(leftovers(r).is_empty(), "{:#?}", leftovers(r));
    assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"].as_array().unwrap().len(), 5);
}

#[test]
fn http_abandon() {
    let root = seeded();
    let r = root.path();
    let mut api = crate::api::Api::new(r);
    let (st, v) = api.post("/api/config/merge", &json!({"from": "family", "abandon": true})).unwrap();
    assert_eq!((st, s(&v["code"])), (404, "not_found".into()), "{v}");
    apply_until(r, &args(FROM), Some(2), &|| Ok(()), &|_| ()).unwrap();
    let (st, v) = api.post("/api/config/merge", &json!({"from": "family", "abandon": true})).unwrap();
    assert_eq!(st, 200, "{v}");
    assert!(v["abandoned"]["backup"].as_str().is_some_and(|b| b.starts_with("state/backups/domain-merge-family-")) && v["abandoned"]["steps_done"] == json!(["sources", "snapshots"]), "{v}");
    assert_eq!(journal_of(r)["status"], "abandoned");
}

#[test]
fn a_one_write_step_refuses_even_when_it_was_begun() {
    let root = seeded();
    let r = root.path();
    let at = STEPS.iter().position(|s| s.id == "notes").unwrap();
    apply_until(r, &args(FROM), Some(at), &|| Ok(()), &|_| ()).unwrap();
    // Interrupted as the step began (journal `current`), and the target gained a vault meanwhile: the step writes one
    // file at once, so there is no partial output to tolerate.
    let dir = fs::read_dir(r.join("state/backups")).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("domain-merge-")).unwrap();
    let mut j = util::read_json(&dir.join(JOURNAL));
    j["current"] = json!("notes");
    util::write_json(&dir.join(JOURNAL), &j).unwrap();
    w(r, "config/notes.json", json!({"version": 1, "domains": {"family": {"vault_name": "a"}, "personal": {"vault_name": "b"}}}));
    assert_eq!(plan(r, &args(FROM)).unwrap_err().code, "refused");
    let e = apply(r, &args(FROM)).unwrap_err();
    assert!(e.code == "refused" && e.to_string().contains("Obsidian"), "{e}");
    assert!(!journal_of(r)["done"].as_array().unwrap().iter().any(|d| d == "notes"));
    assert!(util::read_json(&r.join("config/notes.json"))["domains"]["family"].is_object());
}

/// The delete check's reference scan reuses this table: each store marked `reference`, seeded alone, keeps the workspace
/// referenced; a fresh workspace (todo template, empty inbox, memory skeleton, WeChat summary, cursors, views) is not.
#[test]
fn references_find_each_reference_store_and_ignore_runtime_leftovers() {
    let fresh = fixture();
    let r = fresh.path();
    t(r, &format!("todos/{FROM}.md"), &Todos::new(r).template(FROM).unwrap());
    t(r, &mem_rel(FROM), "# 家庭 记忆\n\n## 人物\n");
    w(r, "inbox/house/wechat_today.json", json!({"domain": FROM, "items": []}));
    w(r, "state/brain_state.json", json!({"last_run_by_domain": {FROM: "2026-12-20T00:00:00"}}));
    t(r, "state/views/family/run-1/marker", "x");
    // Bookkeeping every workspace may get: auto-triage indexes, OS junk, an empty per-domain state directory.
    t(r, "inbox/house/.DS_Store", "x");
    fs::create_dir_all(r.join("state/outbox/family")).unwrap();
    assert_eq!(references(r, FROM, "personal").unwrap(), Vec::<String>::new());
    // The default space itself can be probed (the save that drops it names another default).
    assert_eq!(references(r, "personal", "work").unwrap(), Vec::<String>::new());
    // The only space, probed against a stand-in target, is unreferenced too.
    let solo = root_with_domains(json!([{"id": "garden", "label": "Garden", "is_default": true}]));
    assert_eq!(references(solo.path(), "garden", "garden").unwrap(), Vec::<String>::new());
    for st in STEPS.iter().filter(|s| s.reference) {
        let root = fixture();
        seed(st.id, root.path());
        assert!(!references(root.path(), FROM, "personal").unwrap().is_empty(), "store of step `{}` not reported", st.id);
    }
}

/// An unreadable conversation database is neither "no reference" nor "nothing to merge".
#[test]
fn unreadable_conversations_stop_a_deletion_and_a_merge() {
    let root = seeded();
    let r = root.path();
    let db = store::db_path(r);
    for f in ["-wal", "-shm", ""] { let _ = fs::remove_file(format!("{}{f}", db.display())); }
    fs::write(&db, "not a database".repeat(400)).unwrap();
    assert!(references(r, FROM, "personal").is_err());
    assert!(plan(r, &args(FROM)).is_err() && apply(r, &args(FROM)).is_err());
    assert!(r.join(format!("todos/{FROM}.md")).is_file() && Todos::new(r).registry().unwrap().domains.iter().any(|d| d.id == FROM));
}

/// Main-session messages before the live window are history: like the archive files before, they stay as written.
#[test]
fn the_main_session_is_rewritten_from_its_live_window_on() {
    let root = seeded();
    let r = root.path();
    let msg = |at: &str| json!({"role": "assistant", "content": "x", "at": at, "spawns": [{"proposal_id": "p_1", "domain": "family", "title": "t"}]});
    let main = store::RawChat { id: "main".into(), header: json!({"id": "main", "domain": "all", "title": "", "created_at": "", "updated_at": "", "later": 1}), window_start: 2, messages: vec![msg("1"), msg("2")] };
    store::write(r, |c| store::put_chat(c, &main)).unwrap();
    assert!(references(r, FROM, "personal").unwrap().iter().any(|x| x.contains("状态记录")));
    apply(r, &args(FROM)).unwrap();
    let now = chat(r, "main");
    assert_eq!((&now.header, now.window_start), (&main.header, 2));
    assert_eq!((&now.messages[0], &now.messages[1]["spawns"][0]["domain"]), (&main.messages[0], &json!("personal")));
}

#[test]
fn target_side_files_rewritten_by_the_merge_are_backed_up() {
    let root = seeded();
    let r = root.path();
    // Target-side files that already point into moved source folders: the live run rewrites them, so the plan must
    // list them and the backup must hold their pre-merge content.
    let targets = [
        ("inbox/personal/hooks/refs.json", json!({"note": "inbox/house/notes.md"})),
        ("state/outbox/personal/d2.json", json!({"id": "d2", "domain": "personal", "attachment": "state/attachments/family/abcd/manifest.json"})),
    ];
    for (rel, v) in &targets { w(r, rel, v.clone()); }
    let before: Vec<Vec<u8>> = targets.iter().map(|(rel, _)| fs::read(r.join(rel)).unwrap()).collect();
    let res = apply(r, &args(FROM)).unwrap();
    for ((rel, _), old) in targets.iter().zip(&before) {
        let now = fs::read_to_string(r.join(rel)).unwrap();
        assert!(now.contains("inbox/personal/notes.md") || now.contains("state/attachments/personal/abcd/manifest.json"), "{rel} rewritten: {now}");
        let saved = fs::read(r.join(&res.backup).join("files").join(rel)).unwrap_or_default();
        assert_eq!(&saved, old, "{rel} backed up with its pre-merge content");
    }
}
