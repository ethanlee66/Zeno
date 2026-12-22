//! Isolated composition of reply drafts (`zeno_draft_reply`).
//! Fresh tool-less sandboxed single shot (the configured brain's `Need::Text` engine, see `brain::oneshot::plan`) with
//! target-domain context only, guarded by [`crate::domain_guard`].
use crate::{
    brain::{self, BrainConfig, providers},
    domain_guard::{self, Hit},
    i18n::Locale, memory, outbox, personas, prompts, search,
    todos::Todos,
    util::{self, Result},
};
use std::path::Path;

pub const COMPOSE_TIMEOUT_SECONDS: u64 = 90;
const COMPOSE_EFFORT: &str = "low";
const MAX_SOURCES: usize = 6;
const RECENT_PER_CHAT: usize = 8;
const MAX_RECENT: usize = 10;
const MSG_CHARS: usize = 400;

fn clip_clean(text: &str, max: usize) -> String { util::clip(&util::clean(text), max) }
fn msg_line(m: &search::IndexedMessage) -> String {
    format!("- [{}] {} / {}: {}", m.ts, m.chat, m.sender, clip_clean(&providers::redact_secrets(&m.body), MSG_CHARS))
}

struct DomainContext {
    sources: Vec<search::IndexedMessage>,
    recent: Vec<search::IndexedMessage>,
    todo: Option<String>,
    persona: Option<String>,
    facts: Vec<String>,
}

fn resolve_sources(root: &Path, domain: &str, source_ids: &[String]) -> Result<Vec<search::IndexedMessage>> {
    let mut out = vec![];
    for sid in source_ids {
        let rows = search::lookup_source_id(root, sid)?;
        if let Some(own) = rows.iter().find(|r| r.domain == domain) {
            if out.len() < MAX_SOURCES { out.push(own.clone()); }
        } else if let Some(foreign) = rows.first() {
            domain_guard::log_refusal(root, "draft_source", domain, &[Hit { domain: foreign.domain.clone(), term: sid.clone(), kind: "source_id".into() }]);
            return Err(format!("已拦截（域隔离）：source_id {sid} 属于其他域，不能用于「{domain}」域的回复草稿。请只传本域消息的 ID，不要把其他域的信息带入本域。"));
        }
    }
    Ok(out)
}

fn gather(root: &Path, domain: &str, input: &outbox::NewDraft) -> Result<DomainContext> {
    let _ = search::sync_index(root);
    let sources = resolve_sources(root, domain, &input.source_ids)?;
    let mut seen: Vec<String> = sources.iter().map(|m| m.doc_id.clone()).collect();
    let mut recent = vec![];
    for chat in sources.iter().map(|m| m.chat.as_str()).chain([input.to.as_str()]).filter(|c| !c.trim().is_empty()) {
        for m in search::recent_in_chat(root, domain, chat, RECENT_PER_CHAT)? {
            if m.domain == domain && !seen.contains(&m.doc_id) { seen.push(m.doc_id.clone()); recent.push(m); }
        }
    }
    recent.sort_by(|a, b| a.ts.cmp(&b.ts));
    let recent = util::retained_tail(recent, MAX_RECENT);
    let todo = input.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty())
        .map(|tid| Todos::new(root).get(domain, tid)).transpose()?.flatten()
        .map(|t| clip_clean(&providers::redact_secrets(&t.text), 300));
    let persona = personas::load_config(root).personas.into_iter().find(|p| p.domains.iter().any(|d| d == domain))
        .map(|p| clip_clean(&p.prompt_fragment, 400)).filter(|p| !p.is_empty());
    let query = std::iter::once(input.intent.as_str()).chain(sources.iter().map(|m| m.body.as_str())).collect::<Vec<_>>().join("\n");
    let facts = memory::inject_draft(root, domain, &query).iter().map(|f| clip_clean(&providers::redact_secrets(f), 200)).collect();
    Ok(DomainContext { sources, recent, todo, persona, facts })
}

fn build_prompt(loc: Locale, domain_label: &str, input: &outbox::NewDraft, ctx: &DomainContext) -> String {
    let t = |key: &str| prompts::text(loc, key);
    let channel = match input.channel.as_str() { "wechat" => t("draft.channel.wechat"), "feishu" => t("draft.channel.feishu"), _ => "" };
    let mut p = prompts::tr(loc, "draft.head", &[
        ("to", &clip_clean(&input.to, 100)), ("channel", channel), ("domain_label", domain_label), ("intent", &providers::redact_secrets(&input.intent)),
    ]);
    if let Some(persona) = &ctx.persona { p.push_str(&prompts::tr(loc, "draft.tone", &[("persona", persona)])); }
    for (title, msgs) in [(t("draft.h.sources"), &ctx.sources), (t("draft.h.recent"), &ctx.recent)] {
        if !msgs.is_empty() {
            p.push_str(&format!("\n{title}\n"));
            for m in msgs { p.push_str(&msg_line(m)); p.push('\n'); }
        }
    }
    if let Some(todo) = &ctx.todo { p.push_str(&prompts::tr(loc, "draft.todo", &[("todo", todo)])); }
    if !ctx.facts.is_empty() {
        p.push_str(t("draft.h.memory"));
        for f in &ctx.facts { p.push_str(&format!("- {f}\n")); }
    }
    p
}

fn clean_output(raw: &str) -> String {
    let mut t = raw.trim();
    if let Some(inner) = t.strip_prefix("```") {
        let inner = inner.split_once('\n').map_or("", |(_, r)| r);
        t = inner.trim_end().strip_suffix("```").unwrap_or(inner).trim();
    }
    for (o, c) in [("“", "”"), ("\"", "\""), ("「", "」")] {
        if t.chars().count() > 2 && let Some(inner) = t.strip_prefix(o).and_then(|x| x.strip_suffix(c)) && !inner.contains(o) {
            t = inner.trim();
        }
    }
    t.to_string()
}

pub fn compose_isolated(root: &Path, input: outbox::NewDraft) -> Result<outbox::Draft> {
    let (_, cfg) = brain::load(root, &util::read_json(&root.join("config/events.json")))?;
    compose_with(root, input, &cfg)
}

pub(crate) fn compose_with(root: &Path, mut input: outbox::NewDraft, cfg: &BrainConfig) -> Result<outbox::Draft> {
    let domain = outbox::resolve_domain(root, &input.domain)?;
    input.domain = domain.clone();
    input.to = util::clean(&input.to);
    if input.to.is_empty() { return Err("to 不能为空".into()); }
    if input.to.chars().count() > outbox::MAX_TO_CHARS { return Err(format!("to 超过 {} 字", outbox::MAX_TO_CHARS)); }
    crate::api::choice(&input.channel, "channel", outbox::CHANNELS, "other")?;
    input.intent = input.intent.trim().to_string();
    if input.intent.is_empty() { return Err("intent 不能为空：请传回复要点".into()); }
    if input.intent.chars().count() > outbox::MAX_TEXT_CHARS { return Err(format!("intent 超过 {} 字", outbox::MAX_TEXT_CHARS)); }
    domain_guard::enforce(root, "draft_intent", &domain, &[&input.to, &input.intent])?;

    let ctx = gather(root, &domain, &input)?;
    let label = Todos::new(root).registry()?.domains.into_iter().find(|d| d.id == domain).map_or_else(|| domain.clone(), |d| d.label);
    let mut compose_cfg = cfg.clone();
    compose_cfg.timeout_seconds = COMPOSE_TIMEOUT_SECONDS;

    let res = crate::brain::oneshot::single(root, &compose_cfg, &build_prompt(crate::runtime::locale(root), &label, &input, &ctx), COMPOSE_EFFORT, None)
        .map_err(|e| format!("隔离拟稿失败（未存草稿）：{e}"))?;
    if !res.ok { return Err(format!("隔离拟稿失败（未存草稿）：{}", res.error.unwrap_or_else(|| format!("exit code {}", res.exit_code)))); }
    let text = clean_output(if res.full_text.trim().is_empty() { &res.summary } else { &res.full_text });
    if text.is_empty() { return Err("隔离拟稿失败（未存草稿）：模型未返回正文".into()); }
    domain_guard::enforce(root, "draft_output", &domain, &[&text])?;
    input.text = text;
    outbox::create(root, input)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testkit::write_exec_script;
    use serde_json::json;

    pub(crate) fn fake_agy(dir: &Path, reply: &str, fail: bool) -> BrainConfig {
        let body = if fail { "echo 'boom' >&2\nexit 3\n".to_string() } else {
            let res = json!({"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","num_turns":1,"response":reply,"usage":{"input_tokens":10,"output_tokens":5,"thinking_tokens":0,"cache_read_tokens":0}}});
            format!("echo '{{\"event\":\"init\",\"conversation_id\":\"c1\",\"init\":{{\"model\":\"m\"}}}}'\necho '{}'\n", res.to_string().replace('\'', "'\\''"))
        };
        let script = write_exec_script(dir, if fail { "fake-agy-fail.sh" } else { "fake-agy.sh" },
            &format!("#!/bin/sh\ncat >> '{}'\n{body}", dir.join("prompt.log").display()));
        BrainConfig { provider: "agy".into(), binary: script.to_string_lossy().into_owned(), ..BrainConfig::default() }
    }

    fn root_with_data() -> tempfile::TempDir {
        let root = domain_guard::tests::guard_root();
        let (r, now) = (root.path(), util::iso_now());
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-08.jsonl"), &[
            json!({"id":"wx3:w1","domain":"work","chat_name":"研发群","sender":"王大锤","timestamp":now,"content":"接口文档今天能给吗"}),
            json!({"id":"wx3:w0","domain":"work","chat_name":"研发群","sender":"赵六","timestamp":"2026-12-07T09:00:00+08:00","content":"上周的联调排期定了"}),
            json!({"id":"wx3:s1","domain":"side","chat_name":"侧群","sender":"钱七","timestamp":now,"content":"侧业务绝密底价"}),
        ]).unwrap();
        util::atomic_write(&r.join("memory/MEMORY.md"), "# M\n\n## 基本档案\n- 主人全局档案绝密行\n\n## 日常沉淀\n- [all] 全局事实接口偏好\n- [side] 侧业务接口事实\n- [work] 工作接口文档周五前交付\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/SOUL.md"), "# Soul\n灵魂绝密风格\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("memory/domains/side.md"), "- 侧业务文件接口事实\n".as_bytes()).unwrap();
        root
    }

    fn input(domain: &str, intent: &str, sources: &[&str]) -> outbox::NewDraft {
        outbox::NewDraft {
            domain: domain.into(), channel: "wechat".into(), to: "王大锤".into(), text: "主会话原文不应被存".into(),
            intent: intent.into(), todo_id: None, source_ids: sources.iter().map(|s| (*s).into()).collect(),
        }
    }

    #[test]
    fn claude_brain_composes_with_its_own_text_shot_not_agy() {
        let root = root_with_data();
        let r = root.path();
        let log = r.join("claude.log");
        let reply = json!({"type": "result", "is_error": false, "result": "好的，今天发你", "session_id": "s"}).to_string();
        let fake = write_exec_script(r, "fake-claude.sh", &format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> '{l}'; done\ncat >> '{l}'\ncat <<'EOF'\n{reply}\nEOF\n", l = log.display()));
        // Decoy agy: the old code forced the agy binary for non-agy brains; nothing may run it now.
        let agy_marker = r.join("agy-ran");
        write_exec_script(r, "bin/agy", &format!("#!/bin/sh\ntouch '{}'\n", agy_marker.display()));
        let cfg = BrainConfig { provider: "claude".into(), binary: fake.to_string_lossy().into(), model: "sonnet".into(), extra_args: vec!["--add-dir=/secret".into()], ..BrainConfig::default() };
        let d = compose_with(r, input("work", "接口文档今天给他", &["wx3:w1"]), &cfg).unwrap();
        assert_eq!(d.text, "好的，今天发你");
        let seen = util::read_text(&log).unwrap();
        assert!(seen.contains("--tools\n\n") && seen.contains("--model\nsonnet") && seen.contains("接口文档今天能给吗"), "{seen}");
        assert!(!seen.contains("/secret") && !seen.contains("stream-json") && !seen.contains("\"event\":\"user\""), "claude stdin is the raw prompt; extra args dropped");
        assert!(!agy_marker.exists());
        // A provider without a sandbox refuses instead of silently falling back to agy.
        let err = compose_with(r, input("work", "回复", &[]), &BrainConfig { provider: "opencode".into(), ..BrainConfig::default() }).unwrap_err();
        assert!(err.contains("未存草稿") && err.contains(crate::brain::oneshot::UNSUPPORTED) && !agy_marker.exists(), "{err}");
    }

    #[test]
    fn isolated_prompt_refusals_failures_and_cleanup() {
        let root = root_with_data();
        let r = root.path();
        let d = compose_with(r, input("work", "接口文档今天下班前给他", &["wx3:w1", "wx3:unknown"]), &fake_agy(r, "好的，接口文档今天下班前发你", false)).unwrap();
        assert_eq!((d.text.as_str(), d.intent.as_str(), d.domain.as_str()), ("好的，接口文档今天下班前发你", "接口文档今天下班前给他", "work"));
        let prompt = util::read_text(&r.join("prompt.log")).unwrap();
        for ok in ["接口文档今天能给吗", "上周的联调排期定了", "工作接口文档周五前交付"] { assert!(prompt.contains(ok)); }
        for leak in ["侧业务绝密底价", "侧业务接口事实", "侧业务文件接口事实", "全局事实接口偏好", "主人全局档案绝密行", "灵魂绝密风格", "主会话原文不应被存"] { assert!(!prompt.contains(leak)); }
        assert_eq!(outbox::list(r, Some("work"), None).unwrap().len(), 1);

        let root2 = root_with_data();
        let r2 = root2.path();
        let ok_cfg = fake_agy(r2, "好的", false);
        assert!(compose_with(r2, input("work", "回复一下", &["wx3:s1"]), &ok_cfg).unwrap_err().contains("wx3:s1"));
        assert!(compose_with(r2, input("work", "顺便提一下 Sidekick 的进展", &[]), &ok_cfg).unwrap_err().contains("Sidekick"));
        assert!(!r2.join("prompt.log").exists());
        assert!(compose_with(r2, input("work", "说好的", &[]), &fake_agy(r2, "好的，Sidekick 那边也一起处理", false)).unwrap_err().contains("Sidekick"));
        assert_eq!(util::jsonl(&r2.join("state/domain_guard.jsonl")).iter().map(|v| util::s(&v["artifact"])).collect::<Vec<_>>(), ["draft_source", "draft_intent", "draft_output"]);
        let fail = fake_agy(r2, "", true);
        assert!(compose_with(r2, input("work", "回复一下", &["wx3:w1"]), &fail).unwrap_err().contains("未存草稿"));
        for bad in [compose_with(r2, input("work", "回复", &[]), &fake_agy(r2, "   ", false)), compose_with(r2, input("work", "  ", &[]), &fail), compose_with(r2, input("all", "x", &[]), &fail)] { assert!(bad.is_err()); }
        assert!(outbox::list(r2, None, None).unwrap().is_empty());
        for (raw, exp) in [("```\n好的\n```", "好的"), ("```text\n好的\n```", "好的"), ("“好的，周五见”", "好的，周五见"), ("  好的  ", "好的"), ("“A”和“B”", "“A”和“B”")] { assert_eq!(clean_output(raw), exp); }
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        let msg = |body: &str| search::IndexedMessage { ts: "2026-12-05 10:00".into(), chat: "研发群".into(), sender: "王大锤".into(), body: body.into(), doc_id: String::new(), domain: "work".into(), channel: "wechat".into(), direction: "in".into(), chat_id: String::new() };
        let ctx = DomainContext { sources: vec![msg("接口文档今天能给吗")], recent: vec![msg("上周的联调排期定了")], todo: Some("整理接口文档".into()), persona: Some("先结论后建议".into()), facts: vec!["接口文档周五前交付".into()] };
        snap("draft_compose", &build_prompt(Locale::ZhCn, "工作", &input("work", "今天下班前给", &["wx3:w1"]), &ctx), Some(r));
        let mut feishu = input("work", "收到", &[]);
        feishu.channel = "feishu".into();
        snap("draft_compose_bare", &build_prompt(Locale::ZhCn, "工作", &feishu, &DomainContext { sources: vec![], recent: vec![], todo: None, persona: None, facts: vec![] }), Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::prompts::{assert_en as en, en_root};
        let tmp = en_root();
        let r = tmp.path();
        let msg = |body: &str| search::IndexedMessage { ts: "2026-12-05 10:00".into(), chat: "dev".into(), sender: "Bob".into(), body: body.into(), doc_id: String::new(), domain: "work".into(), channel: "wechat".into(), direction: "in".into(), chat_id: String::new() };
        let ctx = DomainContext { sources: vec![msg("docs today?")], recent: vec![msg("schedule set")], todo: Some("write docs".into()), persona: Some("brief".into()), facts: vec!["docs due Friday".into()] };
        let mut draft = input("work", "today before 6pm", &["wx3:w1"]);
        draft.to = "Bob".into();
        let p = build_prompt(Locale::En, "Work", &draft, &ctx);
        en("draft_compose", &p);
        assert!(p.contains("Write a WeChat message to \"Bob\"") && p.contains("## Original messages to reply to\n- [2026-12-05 10:00] dev / Bob: docs today?"), "{p}");
        let _ = r;
    }
}
