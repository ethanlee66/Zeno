//! Agent-facing domain map. Only public configuration is rendered, never credentials or endpoints.
use crate::{
    config::Isolation, prompts, events::{array, default_domain, message_domain},
    sources, todos::Todos, util::{self, Result, s},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

const DAY: &str = "<YYYY-MM-DD>";

pub fn build(root: &Path) -> Result<Value> {
    let (reg, loc) = (Todos::new(root).registry()?, crate::runtime::locale(root));
    let p = |key: &str| prompts::text(loc, key);
    let mut errors = vec![];
    let (cfg, collectors) = sources::load(root, &reg).unwrap_or_else(|e| { errors.push(prompts::tr(loc, "map.err.sources", &[("error", &e)])); (json!({}), vec![]) });
    let (wc, wx_on) = (&cfg["wechat"], cfg["wechat"]["enabled"] == true);
    let buckets_rel = wc["buckets_file"].as_str().unwrap_or("inbox/wechat/buckets.json");
    let buckets = util::read_json_opt(&root.join(buckets_rel))?.unwrap_or_else(|| json!({}));
    let events = util::read_json_opt(&root.join("config/events.json"))?.unwrap_or_default();
    let streams: BTreeSet<_> = array(&events["feishu_streams"]).iter().filter(|x| x["enabled"] == true)
        .filter_map(|x| reg.resolve(x["domain"].as_str()?)).collect();
    let mut buckets_by_dom = json!({});
    for d in &reg.domains { buckets_by_dom[&d.id] = json!([]); }
    for (name, c) in buckets["buckets"].as_object().into_iter().flatten() {
        if let Some(dom) = message_domain(&reg, &c["domain"]) { buckets_by_dom[&dom].as_array_mut().unwrap().push(json!(name)); }
        else { errors.push(prompts::tr(loc, "map.err.bucket", &[("file", buckets_rel), ("name", &format!("{name:?}")), ("domain", &format!("{:?}", s(&c["domain"])))])); }
    }
    let domains: Vec<Value> = reg.domains.iter().map(|d| {
        let (mut snapshots, mut profile) = (vec![], String::new());
        for col in collectors.iter().filter(|c| c.domain == d.id && c.enabled()) {
            let mut files = match col.kind.as_str() {
                "feishu" => { profile = s(&col.config["profile"]); vec![("latest.json".into(), p("map.note.feishu_latest")), (format!("{DAY}.jsonl"), p("map.note.feishu_day"))] }
                "wecom" => vec![("wecom_api.json".into(), p("map.note.wecom_api"))],
                "gitlab" => vec![("gitlab_api.json".into(), p("map.note.gitlab_api")), ("local_repos.json".into(), p("map.note.local_repos"))],
                "cnb" => vec![("cnb_api.json".into(), p("map.note.cnb_api")), ("local_repos.json".into(), p("map.note.local_repos"))],
                "github" => vec![("github_api.json".into(), p("map.note.github_api")), ("local_repos.json".into(), p("map.note.local_repos"))],
                "dingtalk" => vec![("dingtalk_api.json".into(), p("map.note.dingtalk_api"))],
                "mail" => vec![("latest.json".into(), p("map.note.mail"))],
                _ => vec![],
            };
            if col.kind == "feishu" && streams.contains(&d.id) { files.push((format!("events-{DAY}.jsonl"), p("map.note.feishu_events"))); }
            if col.kind == "wecom" && col.config["stream_enabled"] == true { files.push((format!("events-{DAY}.jsonl"), p("map.note.wecom_events"))); }
            let files: Vec<_> = files.into_iter().map(|(f, note)| json!({"path": format!("{}/{f}", col.out_rel().to_string_lossy().trim_end_matches('/')), "note": note})).collect();
            let mut label = col.display();
            if matches!(col.kind.as_str(), "feishu" | "wecom" | "dingtalk" | "mail") {
                let zh = s(&sources::labels()[&col.kind]);
                if let Some(rest) = label.strip_prefix(zh.as_str()) { label = format!("{}{rest}", p(&format!("map.collector.{}", col.kind))); }
            }
            let mut snap = json!({"collector": col.kind, "account": col.account, "label": label, "source_key": col.source_key, "files": files});
            if !col.primary { snap["connection"] = json!(col.connection); }
            snapshots.push(snap);
        }
        json!({
            "id": d.id, "label": d.label, "short_label": d.short_label, "brief_tag": d.brief_tag, "aliases": d.aliases,
            "isolation": d.isolation, "work": d.work, "is_default": d.is_default, "description": d.description,
            "calendar": reg.calendar_allowed(&d.id),
            "strict": d.isolation == Isolation::Strict,
            "todo_file": format!("todos/{}.md", d.id), "inbox_dir": format!("{}/", d.inbox.trim_end_matches('/')),
            "snapshots": snapshots, "feishu_profile": profile,
            "wechat_today": if wx_on { format!("{}/wechat_today.json", d.inbox) } else { String::new() },
            "wechat_buckets": if wx_on { buckets_by_dom[&d.id].clone() } else { json!([]) },
        })
    }).collect();
    let shared_wx = if wx_on { json!({"latest": "inbox/wechat/latest.json", "processed": format!("inbox/wechat/processed-{DAY}.jsonl"), "buckets_file": buckets_rel, "default_bucket": s(&buckets["default_bucket"])}) } else { json!({}) };
    Ok(json!({
        "config": {"domains": "config/domains.json", "sources": if errors.iter().any(|e| e.starts_with("config/sources.json")) { "" } else { "config/sources.json" }, "buckets": if wx_on { buckets_rel } else { "" }},
        "default_domain": default_domain(&reg), "domains": domains, "shared": {"wechat": shared_wx}, "errors": errors,
    }))
}

pub fn render(root: &Path) -> Result<String> {
    let (doc, loc) = (build(root)?, crate::runtime::locale(root));
    let (p, tr) = (|key: &str| prompts::text(loc, key), |key: &str, args: &[(&str, &str)]| prompts::tr(loc, key, args));
    let domains = array(&doc["domains"]);
    let mut out = tr("map.head", &[("count", &domains.len().to_string()), ("default", &s(&doc["default_domain"]))]);
    for (i, d) in domains.iter().enumerate() {
        let aliases = array(&d["aliases"]).iter().map(|v| format!("`{}`", s(v))).collect::<Vec<_>>().join(p("map.list_sep"));
        out.push_str(&tr("map.domain", &[
            ("n", &(i + 1).to_string()), ("label", &s(&d["label"])), ("id", &s(&d["id"])), ("description", &s(&d["description"])),
            ("isolation", &s(&d["isolation"])),
            ("default", if d["is_default"] == true { p("map.default") } else { "" }), ("calendar", if d["calendar"] == true { p("map.calendar") } else { "" }),
            ("aliases", &aliases), ("todo_file", &s(&d["todo_file"])), ("inbox_dir", &s(&d["inbox_dir"])),
        ]));
        for snap in array(&d["snapshots"]) {
            let pfx = if snap["collector"] == "feishu" { tr("map.profile", &[("profile", &s(&d["feishu_profile"]))]) } else { String::new() };
            let files = array(&snap["files"]).iter().map(|f| tr("map.file", &[("path", &s(&f["path"])), ("note", &s(&f["note"]))])).collect::<Vec<_>>().join(p("map.list_sep"));
            out.push_str(&tr("map.snapshot", &[("label", &s(&snap["label"])), ("profile", &pfx), ("files", &files)]));
        }
        if !s(&d["wechat_today"]).is_empty() {
            let bks = array(&d["wechat_buckets"]).iter().map(s).collect::<Vec<_>>().join(" / ");
            out.push_str(&tr("map.wechat", &[("file", &s(&d["wechat_today"])), ("buckets", &bks)]));
        }
    }
    if let Some(latest) = doc["shared"]["wechat"].get("latest") {
        let wx = &doc["shared"]["wechat"];
        out.push_str(&tr("map.shared", &[("latest", &s(latest)), ("processed", &s(&wx["processed"])), ("buckets", &s(&wx["buckets_file"])), ("default", &s(&wx["default_bucket"]))]));
    }
    if !array(&doc["errors"]).is_empty() {
        out.push_str(p("map.warnings"));
        for e in array(&doc["errors"]) { out.push_str(&format!("- {}\n", s(e))); }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn map_has_no_collector_secrets() {
        let root = util::test_root();
        util::write_json(&root.path().join("config/sources.json"), &json!({"version":2,"connections":[{"id":"personal-gitlab","kind":"gitlab","workspace":"personal","enabled":true,"config":{"base_url":"https://secret.example","token_env":"SECRET_TOKEN","token_keychain_service":"secret-service"}}]})).unwrap();
        let doc = build(root.path()).unwrap().to_string();
        for secret in ["secret.example", "SECRET_TOKEN", "secret-service"] { assert!(!doc.contains(secret)); }
        assert!(render(root.path()).unwrap().contains("gitlab_api.json"));
    }

    #[test]
    fn zh_prompt_snapshots() {
        let tmp = crate::prompts::snapshot_root();
        let r = tmp.path();
        util::write_json(&r.join("config/sources.json"), &json!({"wechat": {"enabled": true}, "version": 2, "connections": [
            {"id": "work-feishu", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "corp"}},
            {"id": "work-cnb", "kind": "cnb", "workspace": "work", "enabled": true, "config": {"repos": ["a/b"]}},
            {"id": "work-gitlab", "kind": "gitlab", "workspace": "work", "enabled": true, "config": {"base_url": "https://g.example"}},
            {"id": "work-github", "kind": "github", "workspace": "work", "enabled": true, "config": {"repos": ["c/d"]}},
            {"id": "work-dingtalk", "kind": "dingtalk", "workspace": "work", "enabled": true, "config": {"client_id": "ding-app"}},
            {"id": "personal-mail", "kind": "mail", "workspace": "personal", "enabled": true, "config": {"accounts": [
                {"id": "main", "provider": "imap", "host": "imap.example", "username": "me@example.com", "keychain_service": "zeno-mail-personal-main"}]}}]})).unwrap();
        util::write_json(&r.join("inbox/wechat/buckets.json"), &json!({"default_bucket": "私聊", "buckets": {"研发": {"domain": "work"}, "坏桶": {"domain": "nope"}}})).unwrap();
        util::write_json(&r.join("config/events.json"), &json!({"feishu_streams": [{"enabled": true, "domain": "work"}]})).unwrap();
        crate::prompts::assert_zh_snapshot("domain_map", &render(r).unwrap(), Some(r));
    }

    #[test]
    fn en_prompts() {
        let tmp = crate::prompts::en_root();
        let r = tmp.path();
        util::write_json(&r.join("config/sources.json"), &json!({"wechat": {"enabled": true}, "version": 2, "connections": [
            {"id": "work-feishu", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "corp"}},
            {"id": "work-cnb", "kind": "cnb", "workspace": "work", "enabled": true, "config": {"repos": ["a/b"]}},
            {"id": "work-gitlab", "kind": "gitlab", "workspace": "work", "enabled": true, "config": {"base_url": "https://g.example"}},
            {"id": "work-github", "kind": "github", "workspace": "work", "enabled": true, "config": {"repos": ["c/d"]}},
            {"id": "work-dingtalk", "kind": "dingtalk", "workspace": "work", "enabled": true, "config": {"client_id": "ding-app"}},
            {"id": "personal-mail", "kind": "mail", "workspace": "personal", "enabled": true, "config": {"accounts": [
                {"id": "main", "provider": "imap", "host": "imap.example", "username": "me@example.com", "keychain_service": "zeno-mail-personal-main"}]}}]})).unwrap();
        util::write_json(&r.join("inbox/wechat/buckets.json"), &json!({"default_bucket": "dm", "buckets": {"dev": {"domain": "work"}, "bad": {"domain": "nope"}}})).unwrap();
        let map = render(r).unwrap();
        crate::prompts::assert_en("domain_map", &map);
        assert!(map.contains("## 1. Work · `work`") && !map.to_lowercase().contains("brief") && map.contains("## Configuration warnings"));
        for f in ["inbox/work/github/github_api.json", "inbox/work/github/local_repos.json", "inbox/work/dingtalk/dingtalk_api.json", "inbox/personal/mail/main/latest.json"] {
            assert!(map.contains(f), "{f} missing:\n{map}");
        }
        assert!(!map.contains("github/cnb_api.json") && !map.contains("dingtalk/local_repos.json"), "{map}");
    }
}
