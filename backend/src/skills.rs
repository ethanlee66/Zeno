//! Local on-demand Skills loader (`skills/*/SKILL.md` and `skills/local/*/SKILL.md`).
use crate::util::{self, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

const MAX_SKILL_INJECT_CHARS: usize = 2000;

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
                "mode" if matches!(val, "chat" | "triage" | "hook" | "all") => mode = val.into(),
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

pub fn skills_api(root: &Path) -> Result<crate::api::Http> {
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
}
