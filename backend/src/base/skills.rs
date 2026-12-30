//! Local on-demand Skills loader (`skills/*/SKILL.md` and `skills/local/*/SKILL.md`), the task-session selection
//! (`match_session_skills`, owner-approved `skills/local/` only) and the hint for document skills installed in the
//! session engine's own skill directory (`local_skill_hints`, `docs/design/task-sessions.md` §12).
use crate::base::util::{self, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

const MAX_SKILL_INJECT_CHARS: usize = 2000;
/// Task sessions: at most this many owner-approved skills, within `MAX_SKILL_INJECT_CHARS` together.
pub const MAX_SESSION_SKILLS: usize = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkillDoc {
    pub id: String, pub title: String, pub description: String, pub domains: Vec<String>,
    pub triggers: Vec<String>, pub mode: String, pub local: bool, pub path: String, pub body: String,
}

pub fn valid_skill_id(id: &str) -> bool {
    let t = id.trim();
    (2..=48).contains(&t.len()) && !matches!(t, "." | ".." | "local")
        && t.as_bytes()[0].is_ascii_alphanumeric()
        && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn unquote(s: &str) -> &str { s.trim().trim_matches(['"', '\'']).trim() }

fn parse_inline_list(raw: &str) -> Vec<String> {
    let t = raw.trim();
    t.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(t)
        .split(',').map(|p| unquote(p).to_string()).filter(|s| !s.is_empty()).collect()
}

pub fn parse_skill_markdown(fallback_id: &str, rel_path: &str, local: bool, raw: &str) -> Option<SkillDoc> {
    let text = raw.replace("\r\n", "\n");
    let trimmed = text.trim();
    if trimmed.is_empty() { return None; }
    let (mut id, mut title, mut description, mut mode) = (fallback_id.to_string(), String::new(), String::new(), "all".to_string());
    let (mut domains, mut triggers) = (vec![], vec![]);
    let body = if let Some((fm, rest)) = trimmed.strip_prefix("---\n").and_then(|r| r.split_once("\n---")) {
        let mut active: Option<&str> = None;
        for l in fm.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some(item) = l.strip_prefix("- ") {
                let v = unquote(item).to_string();
                if !v.is_empty() { match active { Some("domains") => domains.push(v), Some("triggers") => triggers.push(v), _ => {} } }
                continue;
            }
            active = None;
            let Some((k, v)) = l.split_once(':') else { continue };
            let val = unquote(v);
            match k.trim().to_lowercase().as_str() {
                "id" if valid_skill_id(val) => id = val.into(),
                "title" | "name" if !val.is_empty() => title = val.into(),
                "description" if !val.is_empty() => description = val.into(),
                "mode" if matches!(val, "chat" | "triage" | "hook" | "session" | "all") => mode = val.into(),
                "domains" => if val.is_empty() { active = Some("domains"); } else { domains = parse_inline_list(val); },
                "triggers" => if val.is_empty() { active = Some("triggers"); } else { triggers = parse_inline_list(val); },
                _ => {}
            }
        }
        rest.trim().to_string()
    } else { trimmed.to_string() };
    if body.is_empty() { return None; }
    if title.is_empty() { title = id.clone(); }
    if domains.is_empty() { domains.push("*".into()); }
    Some(SkillDoc { id, title, description, domains, triggers, mode, local, path: rel_path.into(), body })
}

fn scan_skills_dir(dir: &Path, prefix: &str, local: bool, out: &mut BTreeMap<String, SkillDoc>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for p in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Some(name) = p.file_name().and_then(|n| n.to_str()).filter(|n| valid_skill_id(n)) else { continue };
        let skill_file = p.join("SKILL.md");
        if skill_file.is_file() && let Ok(raw) = util::read_text(&skill_file) {
            if let Some(doc) = parse_skill_markdown(name, &format!("{prefix}/{name}/SKILL.md"), local, &raw) { out.insert(doc.id.clone(), doc); }
        }
    }
}

pub fn list_skills(root: &Path) -> Vec<SkillDoc> {
    let mut map = BTreeMap::new();
    scan_skills_dir(&root.join("skills"), "skills", false, &mut map);
    scan_skills_dir(&root.join("skills/local"), "skills/local", true, &mut map);
    map.into_values().collect()
}

pub fn match_skills(root: &Path, domain: &str, mode: &str, query: &str, max_skills: usize) -> Vec<SkillDoc> {
    if max_skills == 0 { return vec![]; }
    let q = query.to_lowercase();
    let mut scored: Vec<(usize, SkillDoc)> = list_skills(root).into_iter().filter_map(|skill| {
        if skill.mode != "all" && skill.mode != mode { return None; }
        let has_dom = skill.domains.iter().any(|d| d == domain);
        let dom_ok = if domain == "all" { skill.domains.iter().any(|d| d == "*") || !skill.triggers.is_empty() }
            else { has_dom || skill.domains.iter().any(|d| d == "*") };
        if !dom_ok { return None; }
        let mut score = skill.triggers.iter().filter(|t| { let t = t.trim().to_lowercase(); !t.is_empty() && q.contains(&t) }).count() * 2;
        if score == 0 && mode == "triage" && skill.triggers.is_empty() && domain != "all" && has_dom { score = 1; }
        if score == 0 { return None; }
        if domain != "all" && has_dom { score += 1; }
        Some((score, skill))
    }).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    scored.into_iter().take(max_skills).map(|(_, s)| s).collect()
}

/// Skills for a task session (§12): owner-approved `skills/local/` entries only, mode `session` | `all`, domain
/// `domain` or `*`; ranked by trigger hits in `text`, a trigger-less skill of exactly this domain counts as a weak
/// match (like triage). At most [`MAX_SESSION_SKILLS`]; bodies are clipped by [`session_skills_text`].
pub fn match_session_skills(root: &Path, domain: &str, text: &str) -> Vec<SkillDoc> {
    if domain.trim().is_empty() || domain == "all" { return vec![]; }
    let q = text.to_lowercase();
    let mut scored: Vec<(usize, SkillDoc)> = list_skills(root).into_iter().filter_map(|skill| {
        if !skill.local || !matches!(skill.mode.as_str(), "session" | "all") { return None; }
        let has_dom = skill.domains.iter().any(|d| d == domain);
        if !has_dom && !skill.domains.iter().any(|d| d == "*") { return None; }
        let mut score = skill.triggers.iter().filter(|t| { let t = t.trim().to_lowercase(); !t.is_empty() && q.contains(&t) }).count() * 2;
        if score == 0 && skill.triggers.is_empty() && has_dom { score = 1; }
        if score == 0 { return None; }
        if has_dom { score += 1; }
        Some((score, skill))
    }).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    scored.into_iter().take(MAX_SESSION_SKILLS).map(|(_, s)| s).collect()
}

/// `### <heading>` per matched skill (`#### title (`id`)` + body), ≤ `MAX_SKILL_INJECT_CHARS` in total; empty when
/// nothing matched.
pub fn session_skills_text(heading: &str, skills: &[SkillDoc]) -> String {
    if skills.is_empty() { return String::new(); }
    let mut out = format!("{heading}\n");
    let mut any = false;
    for s in skills {
        let header = format!("#### {} (`{}`)\n", s.title, s.id);
        let budget = MAX_SKILL_INJECT_CHARS.saturating_sub(out.chars().count() + header.chars().count() + 2);
        if budget < 80 { break; }
        let body = if s.body.chars().count() > budget { util::clip(&s.body, budget - 1) } else { s.body.clone() };
        out.push_str(&format!("{header}{body}\n\n"));
        any = true;
    }
    if any { out.trim_end().into() } else { String::new() }
}

/// A document skill commonly installed for Claude Code / Codex: the directory name, its (zh-CN, en) label, task-text
/// keywords (ASCII ones match whole words, case-insensitively; CJK ones as substrings) and input-file extensions.
pub struct LocalSkill { pub name: &'static str, pub label_zh: &'static str, pub label_en: &'static str, keywords: &'static [&'static str], exts: &'static [&'static str] }

const LOCAL_SKILLS: &[LocalSkill] = &[
    LocalSkill { name: "pptx", label_zh: "PPT 演示文稿", label_en: "PowerPoint presentations",
        keywords: &["ppt", "pptx", "powerpoint", "slides", "slide deck", "presentation", "keynote", "幻灯片", "演示文稿", "演示稿", "汇报稿"], exts: &["ppt", "pptx", "pptm", "key", "odp"] },
    LocalSkill { name: "docx", label_zh: "Word 文档", label_en: "Word documents",
        keywords: &["doc", "docx", "word doc", "word document", "word file", "ms word", "microsoft word", "文档", "word文档"], exts: &["doc", "docx", "docm", "rtf", "odt"] },
    LocalSkill { name: "xlsx", label_zh: "Excel 表格", label_en: "Excel spreadsheets",
        keywords: &["xls", "xlsx", "excel", "spreadsheet", "csv", "表格", "电子表格"], exts: &["xls", "xlsx", "xlsm", "csv", "tsv", "ods"] },
    LocalSkill { name: "pdf", label_zh: "PDF 文件", label_en: "PDF files", keywords: &["pdf"], exts: &["pdf"] },
];

fn word_hit(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| {
        let before = hay[..i].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric());
        let after = hay[i + needle.len()..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric());
        before && after
    })
}

fn wants(skill: &LocalSkill, text: &str, exts: &[String]) -> bool {
    exts.iter().any(|e| skill.exts.contains(&e.as_str()))
        || skill.keywords.iter().any(|k| if k.is_ascii() { word_hit(text, k) } else { text.contains(k) })
}

/// Skill directories of a runner provider instance under `home` (`claude` / `claudeAgent` → `.claude/skills`; `codex`
/// → `.codex/skills`, `.agents/skills`). Other providers (and the runner default, `None`) get none.
pub fn provider_skill_dirs(provider: Option<&str>, home: &Path) -> Vec<PathBuf> {
    match provider.map(str::trim) {
        Some("claude" | "claudeAgent") => vec![home.join(".claude/skills")],
        Some("codex") => vec![home.join(".codex/skills"), home.join(".agents/skills")],
        _ => vec![],
    }
}

/// Home directory whose skill folders are probed (tests override it per thread and never see the real home).
pub fn skills_home() -> PathBuf {
    #[cfg(test)]
    { TEST_HOME.with(|h| h.borrow().clone()).unwrap_or_else(|| PathBuf::from("/nonexistent/zeno-test-home")) }
    #[cfg(not(test))]
    { util::home_dir() }
}

#[cfg(test)]
thread_local! { pub static TEST_HOME: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) }; }

/// Document skills worth pointing the session at (§12): only for an explicit `claudeAgent` / `codex` provider, only
/// when the task text (keywords) or an input file (extension) asks for that document type, and only when
/// `<skill dir>/<name>/SKILL.md` exists there. Read-only: a metadata check, never a read of the skill.
pub fn local_skill_hints(provider: Option<&str>, text: &str, input_names: &[&str], home: &Path) -> Vec<&'static LocalSkill> {
    let dirs = provider_skill_dirs(provider, home);
    if dirs.is_empty() { return vec![]; }
    let text = text.to_lowercase();
    let exts: Vec<String> = input_names.iter().filter_map(|n| Path::new(n).extension()?.to_str().map(str::to_lowercase)).collect();
    LOCAL_SKILLS.iter().filter(|s| wants(s, &text, &exts))
        .filter(|s| dirs.iter().any(|d| fs::metadata(d.join(s.name).join("SKILL.md")).is_ok_and(|m| m.is_file())))
        .collect()
}

pub fn render_matched_skills_block(root: &Path, domain: &str, mode: &str, query: &str, max_skills: usize) -> String {
    let matched = match_skills(root, domain, mode, query, max_skills);
    if matched.is_empty() { return String::new(); }
    let mut out = String::from("## 命中的本地 Skills（优先遵循）\n");
    for s in matched {
        let header = format!("### {} (`{}`)\n", s.title, s.id);
        let budget = MAX_SKILL_INJECT_CHARS.saturating_sub(out.chars().count() + header.chars().count() + 8);
        if budget < 80 { break; }
        let body = if s.body.chars().count() > budget { util::clip(&s.body, budget - 1) } else { s.body };
        out.push_str(&format!("{header}{body}\n\n"));
    }
    out.trim_end().into()
}

pub fn skills_api(root: &Path) -> Result<crate::base::http::Http> {
    Ok((200, serde_json::json!({"ok": true, "skills": list_skills(root)})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_frontmatter_and_routes_by_domain_and_triggers() {
        let root = util::test_root();
        util::atomic_write(&root.path().join("skills/local/deploy-check/SKILL.md"),
            "---\nid: deploy-check\ntitle: 发布前检查\ndomains: [personal]\ntriggers: [发布, deploy]\nmode: chat\n---\n先检查回滚预案。\n".as_bytes()).unwrap();
        let all = list_skills(root.path());
        assert!(all.len() == 1 && all[0].id == "deploy-check" && all[0].local);
        assert_eq!(match_skills(root.path(), "personal", "chat", "准备发布新版本", 2).len(), 1);
        assert!(match_skills(root.path(), "personal", "triage", "准备发布新版本", 2).is_empty());
        assert!(match_skills(root.path(), "personal", "chat", "今天吃什么", 2).is_empty());
    }

    fn skill(root: &Path, rel: &str, fm: &str, body: &str) {
        util::atomic_write(&root.join(rel).join("SKILL.md"), format!("---\n{fm}\n---\n{body}\n").as_bytes()).unwrap();
    }

    #[test]
    fn session_skills_are_owner_approved_domain_scoped_and_capped() {
        let root = util::test_root();
        let r = root.path();
        skill(r, "skills/shared-report", "domains: [\"*\"]\ntriggers: [报告]\nmode: session", "非本地，不应注入");
        skill(r, "skills/local/report-style", "title: 报告格式\ndomains: [work]\ntriggers: [报告]\nmode: session", &"先结论后细节。".repeat(400));
        skill(r, "skills/local/any-report", "domains: [\"*\"]\ntriggers: [报告, 调研]\nmode: all", "附出处。");
        skill(r, "skills/local/work-default", "domains: [work]\nmode: session", "本域兜底。");
        skill(r, "skills/local/chat-only", "domains: [work]\ntriggers: [报告]\nmode: chat", "只用于聊天");
        skill(r, "skills/local/side-only", "domains: [side]\ntriggers: [报告]\nmode: session", "别的域");
        assert_eq!(list_skills(r).iter().find(|s| s.id == "report-style").unwrap().mode, "session");
        let ids = |d: &str, t: &str| match_session_skills(r, d, t).into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids("work", "写一份调研报告"), ["any-report", "report-style"], "two-trigger global skill ranks first; cap 2");
        assert_eq!(ids("work", "整理纪要"), ["work-default"], "trigger-less skill of this domain is the fallback");
        assert_eq!(ids("side", "写报告"), ["side-only", "any-report"]);
        assert!(ids("personal", "整理纪要").is_empty() && ids("all", "写报告").is_empty());
        let text = session_skills_text("### 技能", &match_session_skills(r, "work", "写一份调研报告"));
        assert!(text.starts_with("### 技能\n#### any-report (`any-report`)\n附出处。") && text.contains("#### 报告格式 (`report-style`)") && text.chars().count() <= MAX_SKILL_INJECT_CHARS, "{}", text.chars().count());
        assert!(!text.contains("非本地") && !text.contains("只用于聊天") && session_skills_text("### 技能", &[]).is_empty());
    }

    #[test]
    fn local_skill_hints_need_claude_or_codex_and_an_installed_skill() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        util::atomic_write(&h.join(".claude/skills/pptx/SKILL.md"), b"x").unwrap();
        util::atomic_write(&h.join(".claude/skills/xlsx/SKILL.md"), b"x").unwrap();
        fs::create_dir_all(h.join(".codex/skills/pptx")).unwrap();
        let names = |p: Option<&str>, t: &str, inputs: &[&str]| local_skill_hints(p, t, inputs, h).iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(Some("claudeAgent"), "把季度数据做成幻灯片", &[]), ["pptx"]);
        assert_eq!(names(Some("claude"), "把季度数据做成幻灯片", &[]), ["pptx"]);
        assert_eq!(names(Some("claudeAgent"), "Build a slide deck", &["q3.XLSX"]), ["pptx", "xlsx"], "input extensions count");
        assert!(names(None, "做成 PPT", &["a.pptx"]).is_empty(), "no provider ⇒ no hint");
        assert!(names(Some("antigravity"), "做成 PPT", &["a.pptx"]).is_empty());
        assert!(names(Some("codex"), "做成 PPT", &[]).is_empty(), "codex skill dir without SKILL.md");
        assert!(names(Some("claudeAgent"), "整理成 Word 文档", &[]).is_empty(), "docx not installed");
        assert!(names(Some("claudeAgent"), "support the docker setup and apply", &[]).is_empty(), "ASCII keywords match whole words only");
        util::atomic_write(&h.join(".agents/skills/docx/SKILL.md"), b"x").unwrap();
        assert_eq!(names(Some("codex"), "update report.docx", &[]), ["docx"]);
        assert!(skills_home().starts_with("/nonexistent"), "tests never probe the real home");
    }
}
