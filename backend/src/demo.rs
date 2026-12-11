//! `zeno-server --demo`: a throwaway data root outside the repository, seeded with fictional data so the console
//! can be explored without connecting anything. Collectors are disabled and the AI engine is paused, so nothing
//! leaves the machine or costs money until the user explicitly asks Zeno something.
use crate::{
    briefs, i18n::Locale, todos::Todos,
    util::{self, Result},
};
use chrono::{Duration, Local, NaiveDate};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Marker file at the root of a demo data root (`{"locale": ..., "seeded_at": ...}`).
pub const MARKER: &str = ".zeno-demo";

/// Whether `root` is a demo data root created by [`prepare`].
pub fn is_demo(root: &Path) -> bool { root.join(MARKER).is_file() }

/// Whether `root` has not been set up yet (no `config/domains.json`).
pub fn is_first_run(root: &Path) -> bool { !root.join("config/domains.json").is_file() }

/// Default demo root: `$TMPDIR/zeno-demo` (never the repository or the configured data root).
pub fn default_dir() -> PathBuf { std::env::temp_dir().join("zeno-demo") }

/// Creates (or reuses) the demo root at `dir` and returns its canonical path. Re-seeds when `reset` is set or the
/// existing seed was made in another locale. Refuses to touch a non-empty directory that is not a demo root.
pub fn prepare(dir: &Path, locale: Locale, reset: bool) -> Result<PathBuf> {
    let has_entries = std::fs::read_dir(dir).map(|mut d| d.next().is_some()).unwrap_or(false);
    if has_entries && !is_demo(dir) {
        return Err(format!("{} exists and is not a Zeno demo root (no {MARKER}); refusing to use it", dir.display()));
    }
    let seeded_locale = util::read_json(&dir.join(MARKER))["locale"].as_str().and_then(Locale::parse);
    if has_entries && !reset && seeded_locale == Some(locale) {
        return std::fs::canonicalize(dir).map_err(|e| e.to_string());
    }
    if has_entries { std::fs::remove_dir_all(dir).map_err(|e| format!("reset {}: {e}", dir.display()))?; }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let root = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    seed(&root, locale, Local::now().date_naive())?;
    Ok(root)
}

fn day(today: NaiveDate, offset: i64) -> String { (today + Duration::days(offset)).format("%Y-%m-%d").to_string() }

/// Writes the full synthetic data set into `root` (config, todos, today's brief, queue messages, memory).
pub fn seed(root: &Path, locale: Locale, today: NaiveDate) -> Result<()> {
    let en = locale == Locale::En;
    let p = |en_text: &'static str, zh_text: &'static str| if en { en_text } else { zh_text };
    let d = |offset: i64| day(today, offset);
    let w = |rel: &str, v: &Value| util::write_json(&root.join(rel), v);
    let t = |rel: &str, text: &str| util::atomic_write(&root.join(rel), text.as_bytes());

    w(MARKER, &json!({"locale": locale.as_str(), "seeded_at": util::iso_now()}))?;
    w("config/runtime.json", &json!({"locale": locale.as_str()}))?;
    crate::runtime::forget_locale(root);
    w("config/domains.json", &json!({"version": 1, "domains": [
        {"id": "work", "label": p("Work", "工作"), "short_label": p("Work", "工作"), "brief_tag": p("Work", "工作"),
         "aliases": ["job"], "color": "#2563eb", "inbox_dir": "inbox/work", "isolation": "strict", "work": true, "is_default": false,
         "description": p("Day job at the fictional Lumenfield Labs.", "虚构公司「澄光实验室」的本职工作。")},
        {"id": "side", "label": p("Side project", "副业"), "short_label": p("Side", "副业"), "brief_tag": p("Side", "副业"),
         "aliases": ["startup"], "color": "#059669", "inbox_dir": "inbox/side", "isolation": "strict", "work": true, "is_default": false,
         "description": p("Fictional side business: the Pebbleboard note app.", "虚构副业：卵石笔记 App。")},
        {"id": "personal", "label": p("Personal", "个人"), "short_label": p("Personal", "个人"), "brief_tag": p("Personal", "个人"),
         "aliases": ["private"], "color": "#d97706", "inbox_dir": "inbox/personal", "isolation": "strict", "work": false, "is_default": true,
         "description": p("Personal life and private chats.", "个人生活与私聊。")}
    ]}))?;
    w("config/sources.json", &json!({
        "_comment": "Demo data root: every collector is disabled, nothing is fetched.",
        "domains": {
            "work": {"gitlab": {"enabled": false, "base_url": "https://gitlab.example.com", "keychain_service": "zeno-work-gitlab-token",
                "env_var": "ZENO_WORK_GITLAB_TOKEN", "local_repo_roots": [], "recent_commit_hours": 72}},
            "side": {"cnb": {"enabled": false, "host": "https://cnb.example.com", "keychain_service": "zeno-side-cnb-token",
                "env_var": "ZENO_SIDE_CNB_TOKEN", "repos": [], "local_repo_roots": [], "recent_commit_hours": 72}}
        },
        "wechat": {"enabled": true, "queue_dir": "inbox/wechat/queue", "buckets_file": "inbox/wechat/buckets.json",
            "wxvault3": {"enabled": false, "config_file": "config/wxvault3.json"}}
    }))?;
    // Paused: only local sync and reminders run; the AI is never woken automatically.
    w("config/brain.json", &json!({"mode": "disabled", "provider": "claude", "effort": "medium"}))?;
    let private = p("Private", "私聊");
    w("inbox/wechat/buckets.json", &json!({"default_bucket": private, "buckets": {
        p("Work", "工作"): {"domain": "work", "chat_keywords": [p("Lumenfield", "澄光")], "content_keywords": []},
        p("Side", "副业"): {"domain": "side", "chat_keywords": [p("Pebbleboard", "卵石")], "content_keywords": []},
        private: {"domain": "personal", "chat_keywords": [], "content_keywords": []}
    }}))?;

    let store = Todos::new(root);
    let todo = |dom: &str, items: [&[String]; 4]| -> Result<()> {
        let mut out = vec![];
        let mut section = 0;
        for line in util::lines(&store.template(dom)?) {
            let is_heading = line.starts_with("## ");
            out.push(line);
            if is_heading && section < 4 { out.extend(items[section].iter().cloned()); section += 1; }
        }
        t(&format!("todos/{dom}.md"), &format!("{}\n", out.join("\n")))
    };
    let src = |label: &str, chat: &str, id: &str| format!("  - {} {label} · `{chat}` · `{id}`", p("Source:", "来源："));
    todo("work", [
        &[format!("- [ ] `[NEW][P1]` **{}** `due:{}T10:00`", p("Review the Q3 roadmap draft from Mira", "审阅林晓发来的三季度路线图草案"), d(1)),
          src(p("Feishu", "飞书"), p("Lumenfield roadmap", "澄光路线图群"), "om_demo0000000001")],
        &[format!("- [ ] `[P1]` **{}** `due:{}T17:00`", p("Fix the flaky login test in CI", "修复 CI 里时好时坏的登录测试"), d(0)),
          src(p("Feishu", "飞书"), p("Lumenfield platform", "澄光平台组"), "om_demo0000000002"),
          format!("- [ ] `[P2]` **{}** `due:{}`", p("Prepare 1:1 notes for Tomas", "准备和周远的一对一沟通要点"), d(2))],
        &[format!("- [ ] `[P3]` **{}** `snooze:{}T09:00`", p("Write the post-mortem for last week's cache outage", "撰写上周缓存故障复盘"), d(3))],
        &[format!("- [x] `[P2]` **{}**", p("Rotate the shared staging credentials", "轮换预发环境共享凭据"))],
    ])?;
    todo("side", [
        &[format!("- [ ] `[NEW][P1]` **{}** `due:{}`", p("Reply to the pilot customer about pricing tiers", "回复试点客户关于定价档位的问题"), d(2)),
          src(p("WeChat", "微信"), p("Pebbleboard pilot", "卵石试点客户群"), "wx3:900000000000000201")],
        &[format!("- [ ] `[P2]` **{}** `due:{}`", p("Finish the v0.4 landing page copy", "完成 v0.4 官网文案"), d(4))],
        &[format!("- [ ] `[P3]` **{}**", p("Compare hosted CI runners for the mobile build", "对比移动端构建的托管 CI 方案"))],
        &[format!("- [x] `[P2]` **{}**", p("Publish the v0.3 changelog", "发布 v0.3 更新日志"))],
    ])?;
    todo("personal", [
        &[format!("- [ ] `[NEW][P2]` **{}** `due:{}T15:30`", p("Confirm the dentist appointment", "确认牙医预约"), d(1)),
          src(p("WeChat", "微信"), p("Riverside Dental", "河畔口腔"), "wx3:900000000000000301")],
        &[format!("- [ ] `[P2]` **{}** `due:{}`", p("Renew passport", "续办护照"), d(10))],
        &[format!("- [ ] `[P3]` **{}** `snooze:{}T09:00`", p("Plan a weekend hike with Sam", "和陈一诺约周末徒步"), d(5))],
        &[format!("- [x] **{}**", p("Pay the electricity bill", "缴电费"))],
    ])?;

    let ts = |offset_min: i64| (Local::now() - Duration::minutes(offset_min)).to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let queue: Vec<Value> = vec![
        json!({"id": "demo_q1", "timestamp": ts(95), "chat_name": p("Pebbleboard pilot", "卵石试点客户群"), "chat_type": "group",
            "sender": p("Ava (pilot customer)", "王可（试点客户）"), "content": p("Could you share the team plan pricing before Thursday?", "周四前能发一下团队版报价吗？")}),
        json!({"id": "demo_q2", "timestamp": ts(60), "chat_name": p("Riverside Dental", "河畔口腔"), "chat_type": "p2p",
            "sender": p("Riverside Dental", "河畔口腔"), "content": p("Reminder: your check-up is tomorrow at 15:30. Reply Y to confirm.", "提醒：您明天 15:30 的复查，回复 Y 确认。")}),
        json!({"id": "demo_q3", "timestamp": ts(30), "chat_name": p("Lumenfield platform", "澄光平台组"), "chat_type": "group",
            "sender": p("Tomas", "周远"), "content": p("Staging deploy is green again, thanks everyone.", "预发部署恢复正常了，辛苦大家。")}),
        json!({"id": "demo_q4", "timestamp": ts(10), "chat_name": p("Book club", "读书会"), "chat_type": "group",
            "sender": p("Sam", "陈一诺"), "content": p("Who's bringing snacks on Saturday? 🍪", "周六谁带零食？🍪")}),
    ];
    t("inbox/wechat/queue/demo.jsonl", &queue.iter().map(|v| format!("{v}\n")).collect::<String>())?;

    // Memory paths come from the memory facade (they are private to `memory::files`).
    let (soul, memory) = (crate::memory::target_rel(root, "soul", "global")?, crate::memory::target_rel(root, "memory", "global")?);
    t(&soul, p(
        "# Zeno Persona & Rules\n\n> Demo data: everything here is fictional.\n\n## Role\nYou are the owner's personal AI assistant Zeno.\n\n## Communication style\n- Conclusion first, then a recommendation.\n- Prioritize: say which item is most urgent.\n\n## Red lines\n1. Never mix content across strict domains.\n2. Every outbound message is a draft until the owner approves it.\n",
        "# Zeno 人设与规则\n\n> 演示数据：以下内容均为虚构。\n\n## 角色\n你是主人的个人 AI 智核 Zeno。\n\n## 沟通风格\n- 先结论、再建议，不说废话。\n- 帮主人排优先级，明确哪件最急。\n\n## 红线\n1. 严格隔离的域之间绝不串内容。\n2. 一切对外消息先拟稿，主人点头后再发。\n",
    ))?;
    t(&memory, p(
        "# Long-Term Memory\n\n> Demo data: everything here is fictional.\n\n## 基本档案\n- **Owner**: Alex Demo (laptop + phone; nickname `alex`)\n- **Work (`work`)**: Lumenfield Labs, platform team; manager Mira Chen\n- **Side project (`side`)**: Pebbleboard note app, co-founded with Priya\n\n## Preferences and habits\n- Prefers short morning briefs with at most five decisions.\n- No meetings before 10:00.\n",
        "# 长期记忆\n\n> 演示数据：以下内容均为虚构。\n\n## 基本档案\n- **主人**：示例用户（笔记本 + 手机；昵称 `alex`）\n- **工作（`work`）**：澄光实验室平台组；直属上级林晓\n- **副业（`side`）**：卵石笔记 App，与合伙人许宁共同打理\n\n## 偏好与习惯\n- 晨报简短，待拍板事项不超过五条。\n- 上午 10 点前不排会。\n",
    ))?;

    let brief = json!({
        "kind": "daily", "lang": locale.as_str(),
        "headline": p("Three decisions today; the CI fix is the only thing due before tonight.", "今天 3 件事待拍板，只有 CI 修复今晚到期。"),
        "takeaways": [
            p("Roadmap review with Mira is due tomorrow 10:00.", "林晓的路线图审阅明早 10:00 到期。"),
            p("The pilot customer is waiting on pricing; a draft reply is ready to write.", "试点客户在等报价，可以先拟回复草稿。"),
        ],
        "sources": [
            {"domain": "work", "label": p("Feishu", "飞书"), "delta": p("+2 messages", "新增 2 条")},
            {"domain": "side", "label": p("WeChat", "微信"), "delta": p("+1 message", "新增 1 条")},
        ],
        "triage": [
            {"domain": "work", "priority": "P1", "title": p("Review the Q3 roadmap draft from Mira", "审阅林晓发来的三季度路线图草案"), "due": format!("{} 10:00", d(1)),
             "background": p("Mira asked for comments before the planning meeting.", "林晓希望在规划会前拿到意见。"),
             "suggestion": p("Block 30 minutes this afternoon to review.", "今天下午留 30 分钟审阅。"),
             "ai_preexec": p("Summarize the draft and list open questions.", "先总结草案并列出待澄清问题。"), "source_ids": ["om_demo0000000001"]},
            {"domain": "side", "priority": "P1", "title": p("Reply to the pilot customer about pricing tiers", "回复试点客户关于定价档位的问题"), "due": d(2),
             "background": p("Ava asked for team plan pricing before Thursday.", "王可希望周四前拿到团队版报价。"),
             "suggestion": p("Approve a draft with the current price sheet.", "同意按现行价目表拟稿回复。"),
             "ai_preexec": p("Draft the reply for review; nothing is sent.", "先写回复草稿供审阅，不会自动发送。"), "source_ids": ["wx3:900000000000000201"]},
            {"domain": "personal", "priority": "P2", "title": p("Confirm the dentist appointment", "确认牙医预约"), "due": format!("{} 15:30", d(1)),
             "background": p("The clinic asks for a Y reply to keep the slot.", "诊所要求回复 Y 保留时段。"),
             "suggestion": p("Confirm if tomorrow afternoon is still free.", "明天下午有空就确认。"), "source_ids": ["wx3:900000000000000301"]},
        ],
        "fyi": [
            {"domain": "work", "topic": p("Staging deploy recovered", "预发部署恢复"), "summary": p("Tomas reports staging is green again.", "周远反馈预发环境已恢复正常。"),
             "owner": p("Tomas", "周远"), "chat": p("Lumenfield platform", "澄光平台组")},
        ],
        "radar": [
            {"domain": "work", "kind": "overdue", "title": p("Cache outage post-mortem", "缓存故障复盘"), "detail": p("Snoozed; due back in three days.", "已延后，三天后再提醒。"), "badge": p("snoozed", "已延后")},
            {"domain": "side", "kind": "waiting_other", "title": p("Pricing reply", "报价回复"), "detail": p("Ball is in our court until Thursday.", "周四前球在我方。"), "counterpart": p("Ava", "王可")},
        ],
        "horizon": [
            {"date": d(1), "time": "10:00", "domain": "work", "title": p("Roadmap review", "路线图审阅"), "source_ids": ["om_demo0000000001"]},
            {"date": d(1), "time": "15:30", "domain": "personal", "title": p("Dentist check-up", "牙医复查"), "source_ids": ["wx3:900000000000000301"]},
            {"date": d(4), "domain": "side", "title": p("v0.4 landing page copy", "v0.4 官网文案")},
        ],
        "engineering": [
            {"domain": "work", "label": p("Lumenfield platform", "澄光平台"), "status": "warn", "summary": p("Login test flaky on main.", "主干登录测试不稳定。"),
             "metrics": [{"label": p("Open MRs", "待合并"), "value": "3", "tone": "neutral"}]},
            {"domain": "side", "label": "Pebbleboard", "status": "ok", "summary": p("v0.3 released; v0.4 in progress.", "v0.3 已发布，v0.4 开发中。")},
        ],
        "domains": [
            {"domain": "work", "status": "attention", "summary": p("One review due tomorrow, CI fix due today.", "一项审阅明天到期，CI 修复今天到期。"),
             "highlights": [{"kind": "new", "title": p("Roadmap review requested", "收到路线图审阅请求"), "chat": p("Lumenfield roadmap", "澄光路线图群"), "source_ids": ["om_demo0000000001"]}]},
            {"domain": "side", "status": "active", "summary": p("Pilot customer waiting on pricing.", "试点客户在等报价。")},
            {"domain": "personal", "status": "quiet", "summary": "",
             "filtered": {"count": 1, "groups": [{"chat": p("Book club", "读书会"), "count": 1, "reason": p("Small talk", "闲聊")}]}},
        ],
        "ai_ready": [
            {"domain": "side", "title": p("Draft the pricing reply", "拟写报价回复草稿"), "detail": p("Uses the current price sheet; you review before anything is sent.", "按现行价目表拟稿，发送前由你审阅。")},
        ],
    });
    briefs::write_structured(root, &d(0), &brief, None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{brief_schema, config::Domains, files::Files};

    fn check(locale: Locale) {
        let dir = tempfile::tempdir().unwrap();
        let root = prepare(&dir.path().join("demo"), locale, false).unwrap();
        assert!(is_demo(&root) && !is_first_run(&root));
        assert_eq!(crate::runtime::locale(&root), locale);
        let reg = Domains::load(&root, &mut Files::default()).unwrap();
        assert_eq!(reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["work", "side", "personal"]);
        let (_, cols) = crate::sources::load(&root, &reg).unwrap();
        assert!(cols.iter().all(|c| !c.enabled()), "every collector is disabled");
        let (_, brain) = crate::brain::load(&root, &json!({})).unwrap();
        assert_eq!(brain.mode, "disabled");
        let store = Todos::new(&root);
        for (dom, open) in [("work", 4), ("side", 3), ("personal", 3)] {
            let items = store.list(dom, true).unwrap();
            assert_eq!((items.len(), items.iter().filter(|t| !t.done).count()), (open + 1, open), "{dom}");
            assert!(items.iter().any(|t| t.is_new && !t.source_ids.is_empty()), "{dom}");
        }
        assert!(store.list("work", false).unwrap().iter().any(|t| t.snoozed), "snooze token parsed");
        let date = Local::now().format("%Y-%m-%d").to_string();
        let raw = util::read_text(&root.join(format!("briefs/{date}.md"))).unwrap();
        let triage = briefs::triage_items(&root, &raw, &date).unwrap();
        assert_eq!(triage.len(), 3, "{triage:?}");
        let doc = briefs::load_structured(&root, &raw, &date, &triage).unwrap();
        assert_eq!((doc.version, doc.lang.as_str(), doc.inferred, doc.triage.len()), (brief_schema::SCHEMA_VERSION, locale.as_str(), false, 3));
        assert!(doc.triage.iter().all(|t| !t.source_ids.is_empty() && t.domain.is_some()));
        let queued = util::read_text(&root.join("inbox/wechat/queue/demo.jsonl")).unwrap();
        assert_eq!(queued.lines().filter(|l| serde_json::from_str::<Value>(l).is_ok()).count(), 4);
        assert!(util::read_text(&root.join(crate::memory::target_rel(&root, "memory", "global").unwrap())).unwrap().contains("## 基本档案"));
        let zh_cjk = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        assert_eq!(zh_cjk(&util::read_text(&root.join("todos/side.md")).unwrap()), locale == Locale::ZhCn);
    }

    #[test]
    fn seeds_valid_demo_root_in_both_locales() { check(Locale::En); check(Locale::ZhCn); }

    #[test]
    fn reuses_resets_and_refuses_foreign_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let demo = dir.path().join("demo");
        let root = prepare(&demo, Locale::En, false).unwrap();
        std::fs::write(root.join("todos/scratch.md"), "x").unwrap();
        prepare(&demo, Locale::En, false).unwrap();
        assert!(root.join("todos/scratch.md").is_file(), "reused without reseeding");
        prepare(&demo, Locale::En, true).unwrap();
        assert!(!root.join("todos/scratch.md").exists(), "reset re-seeds");
        prepare(&demo, Locale::ZhCn, false).unwrap();
        assert_eq!(util::read_json(&root.join(MARKER))["locale"], "zh-CN", "locale change re-seeds");
        let foreign = dir.path().join("real");
        std::fs::create_dir_all(foreign.join("config")).unwrap();
        std::fs::write(foreign.join("config/domains.json"), "{}").unwrap();
        assert!(prepare(&foreign, Locale::En, true).is_err());
        assert!(foreign.join("config/domains.json").is_file());
        assert!(is_first_run(dir.path()));
    }
}
