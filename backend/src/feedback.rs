//! 30-day feedback aggregation (`state/filter_feedback.jsonl` + `state/decisions.json`).
use crate::{
    evolution::{self, EvolutionProposal, ProposeSkillInput},
    todos::Todos,
    util::{self, Result, s},
};
use chrono::{Duration, Local, NaiveDate};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const LOOKBACK_DAYS: i64 = 30;
const NOISE_CANDIDATE_THRESHOLD: usize = 3;

fn parse_day(raw: &str) -> Option<NaiveDate> { raw.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) }

#[derive(Default)]
struct DomainStats { irrelevant: BTreeMap<String, usize>, important: BTreeMap<String, usize>, rejected: Vec<String> }

fn collect_domain_stats(root: &Path, domain: &str) -> DomainStats {
    let (mut stats, cutoff, mut latest) = (DomainStats::default(), Local::now().date_naive() - Duration::days(LOOKBACK_DAYS), BTreeMap::new());
    for row in util::jsonl(&root.join("state/filter_feedback.jsonl")) {
        let id = s(&row["id"]);
        if !id.is_empty() && s(&row["domain"]) == domain && parse_day(&s(&row["at"])).is_none_or(|d| d >= cutoff) { latest.insert(id, row); }
    }
    for row in latest.values() {
        let chat = s(&row["chat_name"]).trim().to_string();
        if chat.is_empty() { continue; }
        match s(&row["verdict"]).as_str() {
            "irrelevant" => *stats.irrelevant.entry(chat).or_insert(0) += 1,
            "important" => *stats.important.entry(chat).or_insert(0) += 1,
            _ => {}
        }
    }
    let decisions = util::read_json(&root.join("state/decisions.json"));
    if let Some(by_date) = decisions.as_object() {
        let mut days: Vec<_> = by_date.keys().collect();
        days.sort();
        for day_key in days.into_iter().rev().filter(|k| parse_day(k).is_none_or(|d| d >= cutoff)) {
            for val in by_date[day_key].as_object().into_iter().flat_map(|o| o.values()) {
                if s(&val["domain"]) == domain && s(&val["decision"]) == "rejected" {
                    let title = util::clean(&s(&val["title"]));
                    if !title.is_empty() && !stats.rejected.contains(&title) && stats.rejected.len() < 8 { stats.rejected.push(title); }
                }
            }
        }
    }
    stats
}

fn top_chats(map: &BTreeMap<String, usize>, min: usize) -> Vec<Value> {
    let mut out: Vec<_> = map.iter().filter(|(_, n)| **n >= min).map(|(c, n)| json!({"chat": c, "count": n})).collect();
    out.sort_by(|a, b| b["count"].as_u64().cmp(&a["count"].as_u64()));
    out.truncate(6);
    out
}

pub fn domain_feedback_hints(root: &Path, domain: &str) -> Value {
    let stats = collect_domain_stats(root, domain);
    let (noisy, important) = (top_chats(&stats.irrelevant, 2), top_chats(&stats.important, 1));
    let mut parts = vec![];
    if !noisy.is_empty() {
        let list = noisy.iter().map(|v| format!("{}（{}次标无关）", s(&v["chat"]), v["count"])).collect::<Vec<_>>().join("、");
        parts.push(format!("近期高频误报会话：{list}（非明确 @主人 或本人未闭环承诺请从严过滤）"));
    }
    if !important.is_empty() {
        let list = important.iter().map(|v| format!("{}（{}次补录重要）", s(&v["chat"]), v["count"])).collect::<Vec<_>>().join("、");
        parts.push(format!("近期漏检补录会话：{list}（请重点留意避免漏提）"));
    }
    if !stats.rejected.is_empty() {
        parts.push(format!("近期已驳回同类事项：{}", stats.rejected.iter().take(4).cloned().collect::<Vec<_>>().join("；")));
    }
    json!({"has_hints": !parts.is_empty(), "summary": parts.join("；"), "irrelevant_chats": noisy, "important_chats": important, "recent_rejections": stats.rejected})
}

pub fn propose_recurring_rule_hints(root: &Path) -> Result<Vec<EvolutionProposal>> {
    let mut created = vec![];
    for dom in &Todos::new(root).registry()?.domains {
        let mut cands: Vec<_> = collect_domain_stats(root, &dom.id).irrelevant.into_iter().filter(|(_, n)| *n >= NOISE_CANDIDATE_THRESHOLD).collect();
        if cands.is_empty() { continue; }
        cands.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let lines = cands.iter().take(5).map(|(chat, n)| {
            format!("- 会话「{chat}」近 30 天内有 {n} 次被标为无关：非明确 @主人 或本人直接承诺时默认降噪折叠；如长期无关，建议在控制台将其加入 `mention_only_chats`。")
        }).collect::<Vec<_>>().join("\n");
        let skill_id = format!("triage-tuning-{}", dom.id);
        let content = format!("---\nid: {skill_id}\ntitle: {} 分拣降噪偏好\ndomains: [{}]\nmode: triage\n---\n\n### 高频噪音会话降噪规则\n{lines}\n", dom.label, dom.id);
        let (prop, dup) = evolution::propose_skill(root, ProposeSkillInput {
            scope: dom.id.clone(), action: "rule_hint".into(), skill_id,
            title: format!("{} 降噪规则优化（{} 个高频无关会话）", dom.short_label, cands.len()), content,
            reason: "近 30 天纠偏反馈中多次将该会话标为无关，沉淀为单域分拣 Skill 可减少后续误报。".into(),
            evidence_ids: cands.iter().map(|(c, _)| c.clone()).collect(), created_by: "feedback_loop".into(),
        })?;
        if !dup { created.push(prop); }
    }
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aggregates_feedback_hints_and_proposes_rule_hint_at_threshold() {
        let (root, now) = (util::test_root(), util::iso_now());
        util::append_jsonl(&root.path().join("state/filter_feedback.jsonl"), &[
            json!({"at": now, "domain": "personal", "id": "wx3:1", "chat_name": "水群A", "verdict": "irrelevant"}),
            json!({"at": now, "domain": "personal", "id": "wx3:2", "chat_name": "水群A", "verdict": "irrelevant"}),
            json!({"at": now, "domain": "personal", "id": "wx3:3", "chat_name": "水群A", "verdict": "irrelevant"}),
            json!({"at": now, "domain": "personal", "id": "wx3:4", "chat_name": "家人私聊", "verdict": "important"}),
        ]).unwrap();
        let hints = domain_feedback_hints(root.path(), "personal");
        assert!(hints["has_hints"] == true && s(&hints["summary"]).contains("水群A") && s(&hints["summary"]).contains("家人私聊"));
        let created = propose_recurring_rule_hints(root.path()).unwrap();
        assert!(created.len() == 1 && created[0].section_or_skill == "triage-tuning-personal");
        assert!(propose_recurring_rule_hints(root.path()).unwrap().is_empty());
    }
}
