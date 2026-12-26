//! Idempotent startup migration of WeChat settings into one place:
//! legacy `ignore_chats` → policy `deny_chats`, redaction override → policy `redaction_mode`,
//! and buckets.json sorted by domain order when that changes no chat's domain. `run` first migrates sources.json to
//! the connections layout (`sources_migration`), then projects.yaml and `feishu_streams` (`bindings_migration`).
use crate::{
    config::{Domains, Rules}, rules, todos::Todos,
    util::{self, Lock, Result, s},
    wechat_policy::{policy_defaults, policy_file},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::{Path, PathBuf}};

#[derive(Default)]
pub struct Plan { pub writes: Vec<(&'static str, PathBuf, Vec<u8>)>, pub log: Vec<String>, pub warnings: Vec<String> }

fn dump(v: &Value) -> Vec<u8> { let mut b = serde_json::to_vec_pretty(v).unwrap(); b.push(b'\n'); b }
fn object(bytes: &[u8], name: &str) -> Result<Value> {
    if bytes.is_empty() { return Ok(json!({})); }
    match serde_json::from_slice::<Value>(bytes) { Ok(v) if v.is_object() => Ok(v), _ => Err(format!("{name} 不是合法 JSON 对象，跳过迁移")) }
}
fn strictness(m: &str) -> u8 { match m { "none" => 0, "strict" => 2, _ => 1 } }
fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|x| s(x).trim().to_string()).filter(|x| !x.is_empty()).collect()
}

pub fn known_chats(root: &Path, reg: &Domains, policy: &Path) -> (BTreeSet<String>, Option<String>) {
    #[cfg_attr(not(feature = "wechat-vault"), allow(unused_mut))]
    let (mut chats, mut note) = (BTreeSet::new(), None);
    #[cfg(feature = "wechat-vault")]
    match crate::vault::config::Config::load(root, Some(policy)).and_then(|c| crate::vault::query::chats(&c, "14d", 200)) {
        Ok(v) if v["ok"] == true => for c in v["chats"].as_array().into_iter().flatten() { chats.insert(s(&c["chat_name"])); },
        Ok(v) => note = Some(format!("vault chat list unavailable: {}", s(&v["error"]))),
        Err(e) => note = Some(format!("vault chat list unavailable: {e}")),
    }
    #[cfg(not(feature = "wechat-vault"))]
    let _ = policy;
    let mut files: Vec<_> = std::fs::read_dir(root.join("inbox/wechat")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("processed-") && n.ends_with(".jsonl"))).collect();
    files.sort();
    for p in files { for r in util::jsonl(&p) { chats.insert(s(&r["chat_name"])); } }
    for d in &reg.domains {
        for item in util::read_json(&root.join(&d.inbox).join("wechat_today.json"))["items"].as_array().into_iter().flatten() {
            chats.insert(s(&item["chat_name"]));
        }
    }
    chats.remove("");
    (chats, note)
}

fn resolved(reg: &Domains, sp: &str) -> Option<String> {
    if sp.trim().is_empty() { Some(reg.default_domain().id.clone()) } else { reg.resolve(sp) }
}

pub fn domain_changes(reg: &Domains, before: &Value, after: &Value, chats: &BTreeSet<String>) -> Result<Vec<String>> {
    let (old, new) = (Rules::parse(before).map_err(|e| e.to_string())?, Rules::parse(after).map_err(|e| e.to_string())?);
    let mut out = vec![];
    let chat_dom = |r: &Rules, c: &str| -> Result<Option<String>> { Ok(r.chat_bucket(c).map_err(|e| e.to_string())?.and_then(|(b, _)| resolved(reg, &b.domain))) };
    // Scoped rules also need the content to match, so the first chat-matching bucket is not enough: compare the
    // workspace sequence of every bucket whose scoped rules match the chat (consecutive repeats collapsed).
    let scoped_dom = |r: &Rules, c: &str| -> Result<Option<String>> {
        let mut seq: Vec<String> = vec![];
        for b in &r.buckets {
            let mut hit = false;
            for sr in &b.scoped { for p in &sr.chat { hit = hit || p.matches(c).map_err(|e| e.to_string())?; } }
            let d = resolved(reg, &b.domain).unwrap_or_default();
            if hit && seq.last() != Some(&d) { seq.push(d); }
        }
        Ok((!seq.is_empty()).then(|| seq.join(" / ")))
    };
    for chat in chats {
        let (a, b) = (chat_dom(&old, chat)?, chat_dom(&new, chat)?);
        if a != b {
            out.push(format!("{chat}: {} → {}", a.as_deref().unwrap_or("-"), b.as_deref().unwrap_or("-")));
        } else if a.is_none() {
            let (a, b) = (scoped_dom(&old, chat)?, scoped_dom(&new, chat)?);
            if a != b { out.push(format!("{chat}（组合规则）: {} → {}", a.as_deref().unwrap_or("-"), b.as_deref().unwrap_or("-"))); }
        }
    }
    let content_seq = |r: &Rules| {
        let mut seq = vec![];
        for b in r.buckets.iter().filter(|b| !b.content.is_empty()) {
            let d = resolved(reg, &b.domain).unwrap_or_default();
            if seq.last() != Some(&d) { seq.push(d); }
        }
        seq
    };
    if content_seq(&old) != content_seq(&new) { out.push("（正文关键词）跨域优先级会改变".into()); }
    Ok(out)
}

pub fn plan(root: &Path) -> Result<Plan> {
    let reg = Todos::new(root).registry()?;
    let mut plan = Plan::default();
    let sources_path = root.join("config/sources.json");
    let mut sources = object(&util::read(&sources_path)?, "config/sources.json")?;
    let policy_path = policy_file(root, &sources["wechat"]["wxvault3"]);
    let mut policy = object(&util::read(&policy_path)?, &policy_path.display().to_string())?;
    let bucket_path = rules::path(root);
    let mut buckets = object(&util::read(&bucket_path)?, "inbox/wechat/buckets.json")?;
    let (mut p_chg, mut b_chg, mut s_chg) = (false, false, false);

    if let Some(legacy) = buckets.as_object_mut().and_then(|o| o.remove("ignore_chats")) {
        b_chg = true;
        let mut deny = if policy.get("deny_chats").is_some_and(|v| !v.is_null()) { strings(&policy["deny_chats"]) } else { strings(&policy_defaults()["deny_chats"]) };
        let before_len = deny.len();
        for c in strings(&legacy) { if !deny.contains(&c) { deny.push(c); } }
        if deny.len() > before_len { policy["deny_chats"] = json!(deny); p_chg = true; }
        plan.log.push(format!("buckets.json ignore_chats 已并入隐私策略 deny_chats（新增 {} 条）", deny.len() - before_len));
    }
    if let Some(mode) = sources.get_mut("wechat").and_then(|w| w.get_mut("wxvault3")).and_then(Value::as_object_mut).and_then(|v| v.remove("redaction_mode")) {
        s_chg = true;
        let mode = s(&mode).trim().to_lowercase();
        let cur = s(&policy["redaction_mode"]).trim().to_lowercase();
        let cur = if ["none", "standard", "strict"].contains(&cur.as_str()) { cur } else { "standard".into() };
        if ["none", "standard", "strict"].contains(&mode.as_str()) && strictness(&mode) > strictness(&cur) {
            policy["redaction_mode"] = json!(mode); p_chg = true;
            plan.log.push(format!("隐私策略脱敏强度由 {cur} 提升为 {mode}（取原 sources.json 覆盖值中更严格者）"));
        }
        plan.log.push("已移除 sources.json 中重复的 wechat.wxvault3.redaction_mode".into());
    }
    if buckets["buckets"].is_object() {
        let sorted = rules::sort_by_domain(&buckets, &reg);
        let keys = |d: &Value| d["buckets"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
        if keys(&sorted) != keys(&buckets) {
            let (chats, note) = known_chats(root, &reg, &policy_path);
            if let Some(n) = note { plan.log.push(n); }
            let changes = domain_changes(&reg, &buckets, &sorted, &chats)?;
            if changes.is_empty() {
                buckets = sorted; b_chg = true;
                plan.log.push(format!("buckets.json 已按域顺序排序（检查了 {} 个会话，无归属变化）", chats.len()));
            } else {
                plan.warnings.push(format!("buckets.json 未按域顺序排序：以下会话的归属域会改变，请在「设置 → 数据源 → 微信 → 隔离工作区分流规则」中手动确认后保存：{}", changes.join("；")));
            }
        }
    }
    for (chg, name, path, doc) in [(p_chg, "wxvault3", policy_path, &policy), (b_chg, "buckets", bucket_path, &buckets), (s_chg, "sources", sources_path, &sources)] {
        if chg { plan.writes.push((name, path, dump(doc))); }
    }
    Ok(plan)
}

/// Drops the removed Ask Zeno engine allowlist (`chat_providers`) from `config/brain.json`; `false` ⇒ nothing to do.
fn drop_chat_providers(root: &Path) -> Result<bool> {
    let _lock = Lock::acquire(root, "brain-config.lock")?;
    let path = root.join("config/brain.json");
    let prev = util::read(&path)?;
    let mut doc = object(&prev, "config/brain.json")?;
    let Some(obj) = doc.as_object_mut() else { return Ok(false) };
    let found = ["chat_providers", "_chat_providers_comment"].map(|k| obj.shift_remove(k).is_some());
    if !found.contains(&true) { return Ok(false); }
    util::backup(root, "brain", &prev)?;
    util::atomic_write(&path, &dump(&doc))?;
    Ok(true)
}

/// Runs at `zeno-server` start: first migrates sources.json to the connections layout (`sources_migration`; a
/// failure is a warning and leaves the file untouched), then merges the default pool's legacy memory files into the
/// global layer (`memory::merge_pool_at_start`, plus pending proposals naming the pool's old domain memory; a
/// failure is a warning and writes nothing — no reader uses the legacy files), retires task cards, groups and
/// full-auto mode (`dispatch_migration`; a failure is a warning and the next start goes on), pins the pre-`#tag` ids of
/// referenced todos (`todo_ids_migration`; a failure is a warning), drops the Ask Zeno engine allowlist from brain.json (a failure
/// is a warning), then plans and writes the WeChat settings steps.
pub fn run(root: &Path) -> Result<Plan> {
    let (_c, _b) = (Lock::acquire(root, "config.lock")?, Lock::acquire(root, "buckets.lock")?);
    let (mut lines, mut warnings) = match crate::sources_migration::migrate_locked(root) {
        Ok(lines) => (lines, vec![]),
        Err(e) => (vec![], vec![format!("sources.json 未迁移：{e}")]),
    };
    let bindings = crate::bindings_migration::migrate_locked(root);
    lines.extend(bindings.lines);
    warnings.extend(bindings.warnings);
    match crate::memory::merge_pool_at_start(root) {
        Ok(l) => lines.extend(l.into_iter().map(|x| format!("memory: {x}"))),
        Err(e) => warnings.push(format!("主池旧记忆未合并（这些文件不会被读取；运行 zeno-runtime memory-merge-pool 查看）：{e}")),
    }
    match crate::evolution::retarget_pool_memory_proposals(root, true) {
        Ok(ids) if !ids.is_empty() => lines.push(format!("memory: {} 个待审批的主池旧记忆提案改为全局 memory 提案：{}", ids.len(), ids.join(", "))),
        Ok(_) => {}
        Err(e) => warnings.push(format!("主池旧记忆提案未迁移：{e}")),
    }
    // Before the ids are looked at: the retired `status:` token would count as part of a title.
    match crate::dispatch_migration::migrate(root) {
        Ok(l) => lines.extend(l.into_iter().map(|x| format!("dispatch: {x}"))),
        Err(e) => warnings.push(format!("旧任务卡片与全自动设置未迁移完（下次启动继续；运行 zeno-runtime dispatch-migrate 查看）：{e}")),
    }
    match crate::todo_ids_migration::migrate(root) {
        Ok(l) => lines.extend(l.into_iter().map(|x| format!("todo ids: {x}"))),
        Err(e) => warnings.push(format!("待办旧 id 未固定（运行 zeno-runtime todo-ids-pin 查看）：{e}")),
    }
    match drop_chat_providers(root) {
        Ok(true) => lines.push("brain.json 已移除 chat_providers（对话可用全部执行器）".into()),
        Ok(false) => {}
        Err(e) => warnings.push(format!("brain.json 的 chat_providers 未移除（该设置已不生效）：{e}")),
    }
    // The steps above are already on disk: a failing WeChat step must not hide their log lines.
    let mut plan = plan(root).unwrap_or_else(|e| Plan { warnings: vec![format!("微信设置迁移已跳过：{e}")], ..Plan::default() });
    plan.log.splice(0..0, lines);
    plan.warnings.splice(0..0, warnings);
    for (name, path, data) in &plan.writes {
        let prev = util::read(path)?;
        if !prev.is_empty() { util::backup(root, name, &prev)?; }
        util::atomic_write(path, data)?;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn setup() -> tempfile::TempDir { root_with_domains(json!([{"id":"home","label":"Home","is_default":true},{"id":"work"}])) }
    fn backups(root: &Path) -> usize { std::fs::read_dir(root.join("state/backups")).map(|d| d.count()).unwrap_or(0) }

    #[test]
    fn migrates_ignore_chats_redaction_and_bucket_order_idempotently() {
        let dir = setup();
        let r = dir.path();
        util::write_json(&r.join("config/sources.json"), &json!({"wechat":{"enabled":true,"wxvault3":{"enabled":true,"redaction_mode":"strict"}}})).unwrap();
        util::write_json(&r.join("config/wxvault3.json"), &json!({"deny_chats":["noise"],"redaction_mode":"standard","key_file":"/k"})).unwrap();
        util::write_json(&rules::path(r), &json!({"default_bucket":"inbox","ignore_chats":["noise","re:^spam"],"buckets":{"inbox":{"domain":"home"}}})).unwrap();
        assert_eq!(run(r).unwrap().writes.len(), 3);
        let pol = util::read_json(&r.join("config/wxvault3.json"));
        assert_eq!((&pol["deny_chats"], &pol["redaction_mode"], &pol["key_file"]), (&json!(["noise", "re:^spam"]), &json!("strict"), &json!("/k")));
        assert!(util::read_json(&rules::path(r)).get("ignore_chats").is_none());
        let src = util::read_json(&r.join("config/sources.json"));
        assert!(src["wechat"]["wxvault3"].get("redaction_mode").is_none() && src["wechat"]["wxvault3"]["enabled"] == true && backups(r) == 3);
        let second = run(r).unwrap();
        assert!(second.writes.is_empty() && second.log.is_empty() && backups(r) == 3);

        let dir2 = setup();
        let r2 = dir2.path();
        util::write_json(&r2.join("config/sources.json"), &json!({"wechat":{"wxvault3":{"redaction_mode":"none"}}})).unwrap();
        util::write_json(&r2.join("config/wxvault3.json"), &json!({"redaction_mode":"standard"})).unwrap();
        util::write_json(&rules::path(r2), &json!({"ignore_chats":["noise"]})).unwrap();
        run(r2).unwrap();
        let pol2 = util::read_json(&r2.join("config/wxvault3.json"));
        let deny2 = strings(&pol2["deny_chats"]);
        assert!(pol2["redaction_mode"] == "standard" && deny2.contains(&"noise".into()) && deny2.contains(&"微信团队".into()) && run(r2).unwrap().writes.is_empty());

        let dir3 = setup();
        let r3 = dir3.path();
        util::write_json(&rules::path(r3), &json!({"default_bucket":"inbox","buckets":{"w":{"domain":"work","chat_keywords":["team"]},"inbox":{"domain":"home","chat_keywords":["team chat"]}}})).unwrap();
        util::write_json(&r3.join("config/wxvault3.json"), &json!({"data_dir": r3.join("vault")})).unwrap();
        util::append_jsonl(&r3.join("inbox/wechat/processed-2026-12-01.jsonl"), &[json!({"id":"1","chat_name":"team chat"})]).unwrap();
        let p = run(r3).unwrap();
        assert!(p.writes.is_empty() && p.warnings[0].contains("team chat: work → home"));
        // Restarting on the same unsorted file keeps warning and never rewrites it.
        assert!(run(r3).unwrap().writes.is_empty() && util::read_json(&rules::path(r3))["buckets"].as_object().unwrap().keys().next().unwrap() == "w");
        std::fs::remove_file(r3.join("inbox/wechat/processed-2026-12-01.jsonl")).unwrap();
        assert_eq!(run(r3).unwrap().writes.len(), 1);
        let keys: Vec<_> = util::read_json(&rules::path(r3))["buckets"].as_object().unwrap().keys().cloned().collect();
        assert!(keys == ["inbox", "w"] && run(r3).unwrap().writes.is_empty());
    }

    #[test]
    fn run_migrates_old_sources_first_and_warns_when_it_cannot() {
        let dir = setup();
        let r = dir.path();
        util::write_json(&r.join("config/sources.json"), &json!({"domains": {"work": {"github": {"enabled": true}}}, "wechat": {"wxvault3": {"redaction_mode": "strict"}}})).unwrap();
        let p = run(r).unwrap();
        assert!(p.log[0].contains("connections") && p.log.iter().any(|l| l.contains("redaction_mode")), "{:?}", p.log);
        let src = util::read_json(&r.join("config/sources.json"));
        assert_eq!((&src["connections"][0]["id"], src.get("domains"), src["wechat"]["wxvault3"].get("redaction_mode")), (&json!("work-github"), None, None));
        assert!(run(r).unwrap().log.is_empty());
        util::write_json(&r.join("config/sources.json"), &json!({"domains": {"nope": {}}})).unwrap();
        let p = run(r).unwrap();
        assert!(p.warnings[0].contains("nope") && util::read_json(&r.join("config/sources.json")).get("domains").is_some(), "{:?}", p.warnings);
        // A broken WeChat file skips only the WeChat steps; the sources migration and its log lines stay.
        util::write_json(&r.join("config/sources.json"), &json!({"domains": {"work": {"cnb": {}}}})).unwrap();
        util::atomic_write(&rules::path(r), b"{not json").unwrap();
        let p = run(r).unwrap();
        assert!(p.log.first().is_some_and(|l| l.contains("connections")) && p.warnings.iter().any(|w| w.contains("跳过")), "{:?} {:?}", p.log, p.warnings);
        assert_eq!(util::read_json(&r.join("config/sources.json"))["connections"][0]["id"], "work-cnb");
    }

    #[test]
    fn run_merges_the_pools_legacy_memory_once() {
        let dir = setup();
        let r = dir.path();
        let backups_named = |prefix: &str| std::fs::read_dir(r.join("state/backups")).map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(prefix)).count()).unwrap_or(0);
        // Nothing to merge: no log line, no backup.
        let p = run(r).unwrap();
        assert!(p.log.is_empty() && p.warnings.is_empty() && backups_named("memory-merge-pool-") == 0, "{:?} {:?}", p.log, p.warnings);
        util::atomic_write(&r.join("memory/domains/home.md"), "# Home 记忆\n\n## 事实\n\n- 喜欢清晨散步\n".as_bytes()).unwrap();
        let p = run(r).unwrap();
        assert!(p.log.first().is_some_and(|l| l.starts_with("memory: ") && !l.contains("散步")) && p.warnings.is_empty(), "{:?} {:?}", p.log, p.warnings);
        assert!(!r.join("memory/domains/home.md").exists() && util::read_text(&r.join("memory/MEMORY.md")).unwrap().contains("- 喜欢清晨散步 `mem:"));
        let backup = std::fs::read_dir(r.join("state/backups")).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("memory-merge-pool-")).unwrap();
        assert!(backup.join("memory/domains/home.md").is_file());
        let p = run(r).unwrap();
        assert!(p.log.is_empty() && backups_named("memory-merge-pool-") == 1, "{:?}", p.log);
        // A registry that does not load: a warning (no memory text), nothing written, start goes on.
        let legacy = "# Home 记忆\n\n## 事实\n\n- 喜欢傍晚骑车\n";
        util::atomic_write(&r.join("memory/domains/home.md"), legacy.as_bytes()).unwrap();
        util::atomic_write(&r.join("config/domains.json"), b"{not json").unwrap();
        let p = run(r).unwrap();
        assert!(p.warnings.iter().any(|w| w.starts_with("主池旧记忆未合并") && !w.contains("骑车")), "{:?}", p.warnings);
        assert_eq!(util::read_text(&r.join("memory/domains/home.md")).unwrap(), legacy);
        assert_eq!(backups_named("memory-merge-pool-"), 1);
    }

    #[test]
    fn run_pins_pre_tag_todo_ids_once() {
        let dir = setup();
        let r = dir.path();
        util::atomic_write(&r.join("todos/home.md"), "# Home\n\n## 🔴 待确认\n- [ ] 改主题色 #fff\n".as_bytes()).unwrap();
        let old = util::sha("home|改主题色 #fff", 10);
        util::atomic_write(&r.join(format!("state/sessions/todos/home/{old}.json")), b"{}").unwrap();
        let p = run(r).unwrap();
        assert!(p.log.iter().any(|l| l.starts_with("todo ids: ") && l.contains("1 条")) && p.log.iter().all(|l| !l.contains("主题色")), "{:?}", p.log);
        assert_eq!(Todos::new(r).list("home", true).unwrap()[0].id, old);
        assert!(run(r).unwrap().log.is_empty());
        // Once done, later starts never rescan: a tagged todo whose old-hash id has state (impossible after the
        // upgrade, simulated here) stays as it is.
        util::atomic_write(&r.join("todos/home.md"), "# Home\n\n## 🔴 待确认\n- [ ] 换图标 #abc\n".as_bytes()).unwrap();
        let old2 = util::sha("home|换图标 #abc", 10);
        util::atomic_write(&r.join(format!("state/sessions/todos/home/{old2}.json")), b"{}").unwrap();
        assert!(run(r).unwrap().log.is_empty());
        assert_ne!(Todos::new(r).list("home", true).unwrap()[0].id, old2);
        assert!(crate::todo_ids_migration::run(r, false).unwrap().contains("1"), "manual command still plans");
    }

    #[test]
    fn run_drops_the_chat_engine_allowlist_once() {
        let dir = setup();
        let r = dir.path();
        let path = r.join("config/brain.json");
        util::write_json(&path, &json!({"provider": "agy", "chat_providers": ["agy"], "model": "m", "effort": "low"})).unwrap();
        let p = run(r).unwrap();
        assert!(p.log.len() == 1 && p.log[0].contains("chat_providers") && p.warnings.is_empty() && backups(r) == 1, "{:?} {:?}", p.log, p.warnings);
        assert_eq!(util::read_text(&path).unwrap(), "{\n  \"provider\": \"agy\",\n  \"model\": \"m\",\n  \"effort\": \"low\"\n}\n");
        let p = run(r).unwrap();
        assert!(p.log.is_empty() && backups(r) == 1);
        util::atomic_write(&path, b"{not json").unwrap();
        let p = run(r).unwrap();
        assert!(p.log.is_empty() && p.warnings.iter().any(|w| w.contains("chat_providers")) && util::read(&path).unwrap() == b"{not json");
    }

    #[test]
    fn scoped_rules_that_flip_only_for_later_buckets_are_flagged() {
        let dir = setup();
        let r = dir.path();
        // home(scoped t + x), work(scoped t + y), home(scoped t + y): content "y" in chat "t" goes to work today; the
        // domain sort (home, home, work) would send it home.
        let sc = |c: &str| json!([{"chat_keywords": ["t"], "content_keywords": [c]}]);
        util::write_json(&rules::path(r), &json!({"default_bucket": "a", "buckets": {"a": {"domain": "home", "scoped_rules": sc("x")},
            "w": {"domain": "work", "scoped_rules": sc("y")}, "b": {"domain": "home", "scoped_rules": sc("y")}}})).unwrap();
        util::write_json(&r.join("config/wxvault3.json"), &json!({"data_dir": r.join("vault")})).unwrap();
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-01.jsonl"), &[json!({"id":"1","chat_name":"t"})]).unwrap();
        let p = run(r).unwrap();
        assert!(p.writes.is_empty() && p.warnings.first().is_some_and(|w| w.contains("t（组合规则）")), "{:?}", p.warnings);
    }
}
