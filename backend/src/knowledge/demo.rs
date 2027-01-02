//! `zeno-server --demo`: a throwaway data root outside the repository, seeded with fictional data so the console
//! can be explored without connecting anything. Collectors are disabled and the AI engine is paused, so nothing
//! leaves the machine or costs money until the user explicitly asks Zeno something.
mod crew;

use crate::{
    base::{i18n::Locale, util::{self, Result}},
    data::{outbox, todo_card::{self, Action, Card, Entry, Lead, Replied}, todos::Todos},
};
use chrono::{Duration, Local, NaiveDate};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Marker file at the root of a demo data root (`{"locale": ..., "seeded_at": ...}`).
pub const MARKER: &str = ".zeno-demo";

/// Whether `root` is a demo data root created by [`prepare`].
pub fn is_demo(root: &Path) -> bool { root.join(MARKER).is_file() }

/// Whether onboarding has not finished yet: no AI engine saved (`config/brain.json`) and no `config/domains.json`.
/// A root without domains.json still works (built-in `personal` pool, see [`crate::base::config::builtin_domains`]).
pub fn is_first_run(root: &Path) -> bool { !root.join("config/domains.json").is_file() && !root.join("config/brain.json").is_file() }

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
        return util::canonicalize(dir).map_err(|e| e.to_string());
    }
    if has_entries { std::fs::remove_dir_all(dir).map_err(|e| format!("reset {}: {e}", dir.display()))?; }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let root = util::canonicalize(dir).map_err(|e| e.to_string())?;
    seed(&root, locale, Local::now().date_naive())?;
    Ok(root)
}

fn day(today: NaiveDate, offset: i64) -> String { (today + Duration::days(offset)).format("%Y-%m-%d").to_string() }

/// Writes the full synthetic data set into `root` (config, todos, queue messages, memory).
pub fn seed(root: &Path, locale: Locale, today: NaiveDate) -> Result<()> {
    let en = locale == Locale::En;
    let p = |en_text: &'static str, zh_text: &'static str| if en { en_text } else { zh_text };
    let d = |offset: i64| day(today, offset);
    let w = |rel: &str, v: &Value| util::write_json(&root.join(rel), v);
    let t = |rel: &str, text: &str| util::atomic_write(&root.join(rel), text.as_bytes());

    w(MARKER, &json!({"locale": locale.as_str(), "seeded_at": util::iso_now()}))?;
    w("config/runtime.json", &json!({"locale": locale.as_str()}))?;
    crate::base::runtime::forget_locale(root);
    w("config/domains.json", &json!({"version": 1, "domains": [
        {"id": "work", "label": p("Work", "工作"), "short_label": p("Work", "工作"), "brief_tag": p("Work", "工作"),
         "aliases": ["job"], "color": "#2563eb", "inbox_dir": "inbox/work", "work": true, "is_default": false,
         "description": p("Day job at the fictional Lumenfield Labs.", "虚构公司「澄光实验室」的本职工作。")},
        {"id": "side", "label": p("Side project", "副业"), "short_label": p("Side", "副业"), "brief_tag": p("Side", "副业"),
         "aliases": ["startup"], "color": "#059669", "inbox_dir": "inbox/side", "work": true, "is_default": false,
         "description": p("Fictional side business: the Pebbleboard note app.", "虚构副业：卵石笔记 App。")},
        {"id": "personal", "label": p("Personal", "个人"), "short_label": p("Personal", "个人"), "brief_tag": p("Personal", "个人"),
         "aliases": ["private"], "color": "#d97706", "inbox_dir": "inbox/personal", "work": false, "is_default": true,
         "description": p("Personal life and private chats.", "个人生活与私聊。")}
    ]}))?;
    w("config/sources.json", &json!({
        "_comment": "Demo data root: every collector is disabled, nothing is fetched.",
        "version": 2,
        "connections": [
            {"id": "work-gitlab", "kind": "gitlab", "label": "GitLab", "enabled": false, "workspace": "work", "primary": true,
             "config": {"base_url": "https://gitlab.example.com", "keychain_service": "zeno-work-gitlab-token",
                "env_var": "ZENO_WORK_GITLAB_TOKEN", "local_repo_roots": [], "recent_commit_hours": 72}},
            {"id": "side-cnb", "kind": "cnb", "label": "CNB", "enabled": false, "workspace": "side", "primary": true,
             "config": {"host": "https://cnb.example.com", "keychain_service": "zeno-side-cnb-token",
                "env_var": "ZENO_SIDE_CNB_TOKEN", "repos": [], "local_repo_roots": [], "recent_commit_hours": 72}}
        ],
        "wechat": {"enabled": true, "queue_dir": "inbox/wechat/queue", "buckets_file": "inbox/wechat/buckets.json"}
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

    // Message cards of two to-dos: one with something to start, one with a ready reply the owner already gave.
    let card = |dom: &str, source: &str, card: Card| -> Result<()> {
        let Some(id) = store.list(dom, false)?.into_iter().find(|t| t.source_ids.iter().any(|i| i == source)).map(|t| t.id) else { return Ok(()) };
        let mut card = Card { todo_id: id.clone(), ..card };
        if let Some(text) = card.reply_points.clone() {
            card.draft_id = Some(outbox::create_unnoted(root, outbox::NewDraft {
                domain: dom.into(), channel: "wechat".into(), to: card.lead.sender.clone(), text, todo_id: Some(id.clone()), source_ids: vec![source.into()], ..Default::default()
            })?.id);
        }
        todo_card::update(root, dom, |doc| { doc.cards.insert(id, Entry { card: Some(Card { written_at: util::iso_now(), ..card }), ..Default::default() }); })
    };
    let lead = |sender: &str, chat: &str, time: &str, id: &str| Lead { sender: sender.into(), chat_name: chat.into(), chat_type: "group".into(), time: time.into(), message_id: id.into(), chat_url: None };
    let act = |id: &str, text: &str, prompt: &str| Action { id: id.into(), text: text.into(), prompt: prompt.into(), ..Default::default() };
    card("work", "om_demo0000000001", Card {
        lead: lead(p("Mira", "林晓"), p("Lumenfield roadmap", "澄光路线图群"), &format!("{} 16:20", d(-1)), "om_demo0000000001"),
        body: p("asks you to review the Q3 roadmap draft before tomorrow's meeting. The order of the two platform projects is still open. The capacity numbers are a good place to start.",
            "请你在明天开会前审阅三季度路线图草案。两个平台项目谁先做还没定，可以先从人力估算看起。").into(),
        actions: vec![
            act("a1", p("List the open questions in the roadmap draft", "列出路线图草案里的待定问题"),
                p("Mira wants the Q3 roadmap draft reviewed before tomorrow's meeting; the order of the two platform projects is still open. Read the draft and list every question that still needs a decision: what it is about, who decides, and what is missing for it. Put the ones that block the meeting first. Do not change the draft.",
                  "林晓请我在明天开会前审阅三季度路线图草案，两个平台项目谁先做还没定。请通读草案，列出所有还没定的问题：是什么、该谁定、还缺什么信息。会影响明天开会的排在前面。不要改动草案。")),
            act("a2", p("Compare the draft with the Q2 roadmap", "对比草案和二季度路线图"),
                p("Compare the Q3 roadmap draft with the Q2 roadmap: what was carried over, what is new, what was dropped, and where the capacity numbers differ. Give a short table and one conclusion on whether Q3 is realistic.",
                  "对比三季度路线图草案和二季度路线图：哪些是延续的、哪些是新增的、哪些被去掉了，人力估算差在哪里。给一张简短的表，并用一句话判断三季度排得实不实际。"))],
        ..Default::default()
    })?;
    card("side", "wx3:900000000000000201", Card {
        lead: lead(p("Ava", "王可"), p("Pebbleboard pilot", "卵石试点客户群"), &format!("{} 10:05", d(0)), "wx3:900000000000000201"),
        body: p("asks for the team plan pricing before Thursday. The price list is final, so you can answer right away.", "问周四前能不能给团队版报价。价目表已经定稿，可以直接答复。").into(),
        reply_points: Some(p("Sure, I'll send you the team plan pricing today.", "可以的，团队版报价我今天发你").into()),
        replied: Some(Replied { text: p("Will send it today!", "今天发你").into(), message_id: "wx3:900000000000000202".into(), at: format!("{} 10:32", d(0)) }),
        ..Default::default()
    })?;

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
    let (soul, memory) = (crate::knowledge::memory::target_rel(root, "soul", "global")?, crate::knowledge::memory::target_rel(root, "memory", "global")?);
    t(&soul, p(
        "# Zeno Persona & Rules\n\n> Demo data: everything here is fictional.\n\n## Role\nYou are the owner's personal agent Zeno.\n\n## Communication style\n- Conclusion first, then a recommendation.\n- Prioritize: say which item is most urgent.\n\n## Red lines\n1. Never mix content across strict domains.\n2. Every outbound message is a draft until the owner approves it.\n",
        "# Zeno 人设与规则\n\n> 演示数据：以下内容均为虚构。\n\n## 角色\n你是主人的个人 Agent Zeno。\n\n## 沟通风格\n- 先结论、再建议，不说废话。\n- 帮主人排优先级，明确哪件最急。\n\n## 红线\n1. 发给别人的内容，不带进和对方无关的客户或公司信息。\n2. 一切对外消息先拟稿，主人点头后再发。\n",
    ))?;
    t(&memory, p(
        "# Long-Term Memory\n\n> Demo data: everything here is fictional.\n\n## 基本档案\n- **Owner**: Alex Demo (laptop + phone; nickname `alex`)\n- **Work (`work`)**: Lumenfield Labs, platform team; manager Mira Chen\n- **Side project (`side`)**: Pebbleboard note app, co-founded with Priya\n\n## Preferences and habits\n- Prefers short updates with the conclusion first.\n- No meetings before 10:00.\n",
        "# 长期记忆\n\n> 演示数据：以下内容均为虚构。\n\n## 基本档案\n- **主人**：示例用户（笔记本 + 手机；昵称 `alex`）\n- **工作（`work`）**：澄光实验室平台组；直属上级林晓\n- **副业（`side`）**：卵石笔记 App，与合伙人许宁共同打理\n\n## 偏好与习惯\n- 汇报简短，先给结论。\n- 上午 10 点前不排会。\n",
    ))?;

    crew::seed(root, en)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::{config::Domains, files::Files};

    fn check(locale: Locale) {
        let dir = tempfile::tempdir().unwrap();
        let root = prepare(&dir.path().join("demo"), locale, false).unwrap();
        assert!(is_demo(&root) && !is_first_run(&root));
        assert_eq!(crate::base::runtime::locale(&root), locale);
        let reg = Domains::load(&root, &mut Files::default()).unwrap();
        assert_eq!(reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["work", "side", "personal"]);
        let (_, cols) = crate::base::sources::load(&root, &reg).unwrap();
        assert!(cols.iter().all(|c| !c.enabled()), "every collector is disabled");
        let (_, brain) = crate::engines::brain::load(&root, &json!({})).unwrap();
        assert_eq!(brain.mode, "disabled");
        let store = Todos::new(&root);
        for (dom, open) in [("work", 4), ("side", 3), ("personal", 3)] {
            let items = store.list(dom, true).unwrap();
            assert_eq!((items.len(), items.iter().filter(|t| !t.done).count()), (open + 1, open), "{dom}");
            assert!(items.iter().any(|t| t.is_new && !t.source_ids.is_empty()), "{dom}");
        }
        assert!(store.list("work", false).unwrap().iter().any(|t| t.snoozed), "snooze token parsed");
        let cards = |dom: &str| todo_card::load(&root, dom).unwrap().cards.into_values().filter_map(|e| e.card).collect::<Vec<_>>();
        let (work, side) = (cards("work"), cards("side"));
        assert_eq!((work.len(), work[0].actions.len(), side.len(), side[0].replied.is_some()), (1, 2, 1, true));
        assert_eq!(outbox::list_filtered(&root, Some("side"), None, Some(&side[0].todo_id)).unwrap()[0].id, *side[0].draft_id.as_ref().unwrap());
        assert!(!root.join("briefs").exists());
        let queued = util::read_text(&root.join("inbox/wechat/queue/demo.jsonl")).unwrap();
        assert_eq!(queued.lines().filter(|l| serde_json::from_str::<Value>(l).is_ok()).count(), 4);
        assert!(util::read_text(&root.join(crate::knowledge::memory::target_rel(&root, "memory", "global").unwrap())).unwrap().contains("## 基本档案"));
        let crew = crate::data::crews::list(&root).remove(0);
        assert!(crew.workspace == "side" && crew.members.iter().all(|m| !m.child_id.is_empty()), "{crew:?}");
        let talk = crate::data::session_store::chat::load(&root, &crew.chat_session).unwrap().unwrap();
        assert!(talk.messages.len() == 6 && talk.messages[1].spawns.len() == 3, "{}", talk.messages.len());
        assert!(crate::data::crews::handover::valid(&root, &crew.id, &talk).is_some());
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
        assert!(is_first_run(dir.path()) && !is_first_run(&foreign), "domains.json alone means onboarding is done");
    }

    #[test]
    fn fresh_root_is_a_single_personal_pool_until_onboarding_saves_an_engine() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let reg = Domains::load(r, &mut Files::default()).unwrap();
        assert_eq!(reg.domains.iter().map(|d| (d.id.as_str(), d.is_default)).collect::<Vec<_>>(), [("personal", true)]);
        assert!(is_first_run(r));
        util::write_json(&r.join("config/brain.json"), &json!({"mode": "disabled"})).unwrap();
        assert!(!is_first_run(r) && !r.join("config/domains.json").exists());
        // The built-in label follows the root's locale.
        util::write_json(&r.join("config/runtime.json"), &json!({"locale": "en"})).unwrap();
        crate::base::runtime::forget_locale(r);
        assert_eq!(Domains::load(r, &mut Files::default()).unwrap().domains[0].label, "Personal");
        crate::base::runtime::forget_locale(r);
    }
}
