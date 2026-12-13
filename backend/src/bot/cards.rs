//! Feishu Interactive Card (Schema 2.0) builders for Zeno private assistant Bot.
use crate::{i18n::{Locale, tr}, proposals::{ActionProposal, SessionExecutionReceipt}, util};
use serde_json::{Value, json};

/// Feishu interactive card JSON is limited to ~30KB; long markdown is clipped by UTF-8 bytes
/// (CJK text is 3 bytes/char, so a char-count budget can overflow the limit).
pub const MAX_CARD_MARKDOWN_BYTES: usize = 24 * 1024;
const SESSION_PROMPT_DISPLAY_CHARS: usize = 700;
const EVOLUTION_CONTENT_DISPLAY_CHARS: usize = 900;

fn clip(text: &str, max_chars: usize) -> String { util::clip(text.trim(), max_chars) }
fn md(content: &str) -> Value { json!({"tag": "markdown", "content": content}) }
fn t(loc: Locale, key: &str) -> String { tr(loc, key, &[]) }
fn t1(loc: Locale, key: &str, name: &str, value: &str) -> String { tr(loc, key, &[(name, value)]) }

fn clip_md(text: &str, note: &str) -> String {
    let t = text.trim();
    if t.len() <= MAX_CARD_MARKDOWN_BYTES { return t.to_string(); }
    let mut end = MAX_CARD_MARKDOWN_BYTES;
    while end > 0 && !t.is_char_boundary(end) { end -= 1; }
    format!("{}\n\n<font color='grey'>{note}</font>", t[..end].trim_end())
}

fn push_footer(elements: &mut Vec<Value>, note: &str) {
    elements.push(json!({"tag": "hr"}));
    elements.push(md(&format!("<font color='grey'>{note}</font>")));
}

/// Inserts a highlighted notice (e.g. an action error) at the top of an existing card body.
pub fn with_notice(mut card: Value, notice: &str) -> Value {
    if let Some(arr) = card["body"]["elements"].as_array_mut() {
        arr.insert(0, md(&format!("<font color='red'>{}</font>", clip(notice, 600))));
    }
    card
}

fn card_shell(title: &str, subtitle: Option<&str>, template: &str, elements: Vec<Value>) -> Value {
    let mut header = json!({"template": template, "title": {"tag": "plain_text", "content": clip(title, 80)}});
    if let Some(sub) = subtitle.map(str::trim).filter(|s| !s.is_empty()) {
        header["subtitle"] = json!({"tag": "plain_text", "content": clip(sub, 80)});
    }
    json!({"schema": "2.0", "config": {"wide_screen_mode": true, "update_multi": true}, "header": header, "body": {"elements": elements}})
}

fn button(label: &str, btn_type: &str, value: Value) -> Value {
    json!({"tag": "button", "text": {"tag": "plain_text", "content": label}, "type": btn_type, "value": value})
}

fn button_row(buttons: Vec<Value>) -> Value {
    let columns: Vec<Value> = buttons.into_iter().map(|b| json!({"tag": "column", "width": "auto", "elements": [b]})).collect();
    json!({"tag": "column_set", "flex_mode": "none", "horizontal_spacing": "small", "columns": columns})
}

fn synced_card(loc: Locale, title: &str, sub: &str, template: &str, body_md: &str, footer: &str) -> Value {
    let mut elements = vec![md(&clip_md(body_md, &t(loc, "card.truncated")))];
    push_footer(&mut elements, footer);
    card_shell(title, Some(sub), template, elements)
}

fn push_receipt(loc: Locale, lines: &mut Vec<String>, r: &SessionExecutionReceipt, with_branch: bool) {
    if with_branch {
        if let Some(ref b) = r.branch { lines.push(t1(loc, "card.worktree_branch", "branch", b)); }
    }
    lines.push(t1(loc, "card.session_id", "id", &r.session_id));
    if let Some(ref l) = r.link { lines.push(t1(loc, "card.link", "link", l)); }
}

fn approval_card(loc: Locale, title_prefix: &str, sub: &str, template: &str, badge: &str, lines: Vec<String>, action_elems: Vec<Value>) -> Value {
    let mut elements = vec![md(&lines.join("\n"))];
    if action_elems.is_empty() { push_footer(&mut elements, &t1(loc, "card.status_footer", "badge", badge)); } else { elements.extend(action_elems); }
    card_shell(&format!("{title_prefix} · {badge}"), Some(sub), template, elements)
}

fn task_repo_lines(loc: Locale, proposal: &ActionProposal) -> Vec<String> {
    vec![
        t1(loc, "card.task", "text", &clip(&util::clean(&proposal.payload.title), 140)),
        t1(loc, "card.repo", "repo", &proposal.payload.repo_name),
    ]
}

pub fn thinking_card(loc: Locale, domain_label: &str) -> Value {
    card_shell(&t(loc, "card.thinking.title"), Some(domain_label), "wathet", vec![md(&t(loc, "card.thinking.body"))])
}

pub fn reply_card(loc: Locale, title: &str, subtitle: Option<&str>, answer_md: &str, footer: Option<&str>) -> Value {
    let mut elements = vec![md(&clip_md(answer_md, &t(loc, "card.reply_truncated")))];
    if let Some(f) = footer.map(str::trim).filter(|s| !s.is_empty()) { push_footer(&mut elements, &clip(f, 240)); }
    card_shell(title, subtitle, "blue", elements)
}

pub fn error_card(loc: Locale, message: &str) -> Value {
    card_shell(&t(loc, "card.error.title"), None, "red", vec![md(&clip(message, 1500))])
}

pub fn rhythm_card(loc: Locale, kind: &str, title: &str, body_md: &str) -> Value {
    let (template, sub) = match kind {
        "morning_brief" => ("blue", "card.rhythm.morning"),
        "evening_wrapup" => ("purple", "card.rhythm.evening"),
        "weekly_review" => ("turquoise", "card.rhythm.weekly"),
        _ => ("indigo", "card.rhythm.other"),
    };
    synced_card(loc, title, &t(loc, sub), template, body_md, &t(loc, "card.synced_footer"))
}

pub fn reminder_card(loc: Locale, domain: &str, domain_label: &str, todo_id: &str, kind: &str, message: &str, resolved_note: Option<&str>) -> Value {
    let (template, title) = match kind {
        "overdue" => ("red", "card.reminder.overdue"),
        "soon_15m" => ("orange", "card.reminder.soon_15m"),
        "soon_60m" => ("yellow", "card.reminder.soon_60m"),
        _ => ("blue", "card.reminder.due"),
    };
    let mut elements = vec![md(&format!("**{}**\n\n{}", clip(message, 400), domain_label))];
    if let Some(note) = resolved_note {
        push_footer(&mut elements, note);
    } else if !todo_id.trim().is_empty() {
        let act_btn = |label: &str, btype, act| button(&t(loc, label), btype, json!({
            "act": act, "domain": domain, "todo_id": todo_id, "kind": kind,
            "message": clip(message, 200), "domain_label": domain_label,
        }));
        elements.push(button_row(vec![act_btn("card.btn.done", "primary", "todo_done"), act_btn("card.btn.snooze_1h", "default", "todo_snooze_1h")]));
    }
    card_shell(&t(loc, title), Some(domain_label), template, elements)
}

pub fn session_proposal_card(loc: Locale, proposal: &ActionProposal, domain_label: &str, status_override: Option<&str>) -> Value {
    let status = status_override.unwrap_or(proposal.status.as_str());
    let (template, badge) = match status {
        "executed" => ("green", "card.session.executed"),
        "rejected" => ("grey", "card.rejected"),
        "failed" => ("red", "card.session.failed"),
        _ => ("indigo", "card.pending"),
    };
    let mut lines = task_repo_lines(loc, proposal);
    if let Some(branch) = proposal.payload.branch.as_deref().filter(|b| !b.is_empty()) {
        lines.push(t1(loc, "card.branch", "branch", branch));
    }
    if !proposal.payload.reason.trim().is_empty() {
        lines.push(t1(loc, "card.reason_drafted", "text", &clip(&proposal.payload.reason, 220)));
    }
    let clipped = proposal.payload.prompt.trim().chars().count() > SESSION_PROMPT_DISPLAY_CHARS;
    let note = if clipped { format!("\n<font color='orange'>{}</font>", t(loc, "card.prompt_clipped")) } else { String::new() };
    lines.push(t1(loc, "card.prompt_excerpt", "text", &format!("{}{note}", clip(&proposal.payload.prompt, SESSION_PROMPT_DISPLAY_CHARS))));
    if let Some(ref receipt) = proposal.receipt { push_receipt(loc, &mut lines, receipt, false); }
    if let Some(ref err) = proposal.last_error { lines.push(t1(loc, "card.error_line", "text", &clip(err, 220))); }
    let actions = if status == "pending_approval" {
        vec![button_row(vec![
            button(&t(loc, "card.btn.session_approve"), "primary", json!({"act": "session_approve", "domain": proposal.domain, "id": proposal.id, "hash": proposal.content_hash})),
            button(&t(loc, "card.btn.reject"), "danger", json!({"act": "session_reject", "domain": proposal.domain, "id": proposal.id})),
        ])]
    } else {
        vec![]
    };
    approval_card(loc, &t(loc, "card.session.title"), domain_label, template, &t(loc, badge), lines, actions)
}

/// Full-auto start notice (design task-sessions.md §15.2 step 5): what started, and a 「停止」 button that stops further
/// automatic actions for this card (`note` replaces the button once handled).
pub fn auto_started_card(loc: Locale, proposal: &ActionProposal, domain_label: &str, note: Option<&str>) -> Value {
    let mut lines = task_repo_lines(loc, proposal);
    if let Some(ref receipt) = proposal.receipt { push_receipt(loc, &mut lines, receipt, true); }
    let mut elements = vec![md(&lines.join("\n"))];
    match note {
        Some(n) => elements.push(md(&format!("<font color='grey'>{}</font>", clip(n, 300)))),
        None => elements.push(button_row(vec![button(&t(loc, "card.btn.auto_stop"), "danger", json!({"act": "auto_stop", "domain": proposal.domain, "id": proposal.id}))])),
    }
    push_footer(&mut elements, &t(loc, "card.auto.footer"));
    card_shell(&t(loc, "card.auto.title"), Some(domain_label), "violet", elements)
}

/// Full-auto card held for its attachments: what to open / pick; no buttons (the owner can start it in the console).
pub fn auto_waiting_card(loc: Locale, proposal: &ActionProposal, domain_label: &str, text: &str) -> Value {
    let lines = task_repo_lines(loc, proposal);
    let mut elements = vec![md(&lines.join("\n")), md(&clip(text, 600))];
    push_footer(&mut elements, &t(loc, "card.auto_waiting.footer"));
    card_shell(&t(loc, "card.auto_waiting.title"), Some(domain_label), "orange", elements)
}

pub fn session_finished_card(loc: Locale, proposal: &ActionProposal, domain_label: &str, status_label: &str, summary: &str) -> Value {
    let template = if status_label.contains("失败") || status_label.contains("异常") { "orange" } else { "green" };
    let mut lines = task_repo_lines(loc, proposal);
    lines.push(t1(loc, "card.status_line", "status", status_label));
    if let Some(ref r) = proposal.receipt { push_receipt(loc, &mut lines, r, true); }
    let body = if summary.trim().is_empty() { t(loc, "card.session.no_summary") } else { clip(summary, 2400) };
    lines.push(format!("\n{}", t1(loc, "card.session.conclusion", "text", &body)));
    let mut elements = vec![md(&lines.join("\n"))];
    push_footer(&mut elements, &t(loc, "card.session.finished_footer"));
    card_shell(&t1(loc, "card.session.finished_title", "status", status_label), Some(domain_label), template, elements)
}

/// Task group: goal, the children's titles and, once done, the summary. Never carries approval buttons — a group is
/// approved or rejected as a whole in the console.
pub fn task_group_card(loc: Locale, group: &crate::task_groups::TaskGroup, domain_label: &str, children: &[ActionProposal], summary: Option<&str>) -> Value {
    let done = summary.is_some();
    let mut lines = vec![t1(loc, "card.group.goal", "text", &clip(&util::clean(&group.goal), 300))];
    if !children.is_empty() {
        lines.push(tr(loc, "card.group.children", &[("n", &children.len().to_string())]));
        for c in children { lines.push(format!("- {}", clip(&util::clean(&c.payload.title), 120))); }
    }
    if let Some(r) = summary { lines.push(format!("\n{}", clip(r, 3000))); }
    let mut elements = vec![md(&clip_md(&lines.join("\n"), &t(loc, "card.truncated")))];
    push_footer(&mut elements, &t(loc, if done { "card.group.done_footer" } else { "card.group.pending_footer" }));
    let status = t(loc, if done { "card.group.done" } else { "card.group.pending" });
    card_shell(&t1(loc, "card.group.title", "status", &status), Some(domain_label), if done { "green" } else { "indigo" }, elements)
}

/// Concise coding-loop verdict: conclusion, risk tier, gates and blind spots first; details stay in the console.
pub fn session_verified_card(loc: Locale, proposal: &ActionProposal, domain_label: &str, conclusion: &str, body: &str) -> Value {
    let template = match conclusion { "通过" | "有提醒可放行" | "纯排查无代码改动" => "green", "阻塞需拍板" | "已升级需拍板" | "异常" => "orange", _ => "blue" };
    let mut lines = task_repo_lines(loc, proposal);
    lines.push(t1(loc, "card.verify.conclusion", "text", &clip(body, 1200)));
    let mut elements = vec![md(&lines.join("\n"))];
    push_footer(&mut elements, &t(loc, "card.verify.footer"));
    card_shell(&t1(loc, "card.verify.title", "conclusion", conclusion), Some(domain_label), template, elements)
}

/// Memory proposals with several ops are reviewed op by op in the console: the card offers only "全部驳回".
/// A single op (or a skill / legacy proposal) keeps one-click approval unless its content is clipped.
pub fn evolution_proposal_card(loc: Locale, proposal: &crate::evolution::EvolutionProposal, status_override: Option<&str>) -> Value {
    let status = status_override.unwrap_or(proposal.status.as_str());
    let kind_label = t(loc, if proposal.kind == crate::evolution::KIND_MEMORY_UPDATE { "card.evo.memory" } else { "card.evo.skill" });
    let (template, badge) = match status {
        "approved" => ("green", "card.evo.approved"),
        "partially_approved" => ("turquoise", "card.evo.partial"),
        "rejected" => ("grey", "card.rejected"),
        _ => ("purple", "card.pending"),
    };
    let mut lines = vec![
        t1(loc, "card.evo.proposal", "text", &clip(&proposal.title, 120)),
        tr(loc, "card.evo.scope", &[("scope", &proposal.scope), ("target", &proposal.target), ("section", &proposal.section_or_skill)]),
    ];
    if !proposal.reason.trim().is_empty() { lines.push(t1(loc, "card.evo.reason", "text", &clip(&proposal.reason, 220))); }
    // Never offer one-tap approval for content the owner could not fully see on the card.
    let clipped = proposal.content.trim().chars().count() > EVOLUTION_CONTENT_DISPLAY_CHARS;
    let multi = proposal.ops.len() > 1;
    let heading = if multi { t1(loc, "card.evo.content_n", "n", &proposal.ops.len().to_string()) } else { t(loc, "card.evo.content") };
    lines.push(format!("{heading}{}\n{}", if loc == Locale::En { ":" } else { "：" }, clip(&proposal.content, EVOLUTION_CONTENT_DISPLAY_CHARS)));
    if let Some(ref rel) = proposal.applied_path { lines.push(t1(loc, "card.evo.applied", "path", rel)); }
    let actions = if status == "pending_approval" {
        let reject = button(&t(loc, if multi { "card.btn.reject_all" } else { "card.btn.reject" }), "danger", json!({"act": "evo_reject", "id": proposal.id}));
        if multi {
            vec![md(&format!("<font color='orange'>{}</font>", t(loc, "card.evo.multi_hint"))), button_row(vec![reject])]
        } else if clipped {
            vec![md(&format!("<font color='orange'>{}</font>", t(loc, "card.evo.clipped_hint"))), button_row(vec![reject])]
        } else {
            let mut value = json!({"act": "evo_approve", "id": proposal.id, "hash": proposal.content_hash});
            if let Some(op) = proposal.ops.first() { value["op_ids"] = json!([op.id]); }
            vec![button_row(vec![button(&t(loc, "card.btn.approve_write"), "primary", value), reject])]
        }
    } else {
        vec![]
    };
    approval_card(loc, &kind_label, &proposal.scope, template, &t(loc, badge), lines, actions)
}

pub fn hook_event_card(loc: Locale, domain_label: &str, title: &str, body_md: &str) -> Value {
    synced_card(loc, title, &t1(loc, "card.hook.sub", "domain", domain_label), "carmine", body_md, &t(loc, "card.hook.footer"))
}

pub fn test_card(loc: Locale, profile: &str) -> Value {
    card_shell(&t(loc, "card.test.title"), Some(&format!("profile: {profile}")), "green", vec![md(&t(loc, "card.test.body"))])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::tests::{sample_evo, sample_session};

    #[test]
    fn session_card_includes_buttons_only_when_pending() {
        let mut p = sample_session("work", "prop_1234");
        p.payload.branch = Some("fix/crash".into());
        p.payload.reason = "Customer report".into();
        let pending = session_proposal_card(Locale::ZhCn, &p, "工作", None);
        assert_eq!(pending["schema"], "2.0");
        assert!(pending["body"]["elements"].as_array().unwrap().iter().any(|e| e["tag"] == "column_set"));
        assert!(!pending.to_string().contains("已截断"));
        let executed = session_proposal_card(Locale::ZhCn, &p, "工作", Some("executed"));
        assert!(!executed["body"]["elements"].as_array().unwrap().iter().any(|e| e["tag"] == "column_set"));
        p.payload.prompt = "很长的说明".repeat(400);
        let card = session_proposal_card(Locale::ZhCn, &p, "工作", None).to_string();
        assert!(card.contains("（已截断，完整说明见桌面端）") && card.contains("session_approve"));
    }

    #[test]
    fn evolution_card_hides_approve_when_content_is_clipped() {
        let mut p = sample_evo("global");
        p.content = "- 短内容".into();
        let short = evolution_proposal_card(Locale::ZhCn, &p, None).to_string();
        assert!(short.contains("evo_approve") && short.contains("evo_reject"));
        p.content = "长".repeat(901);
        let long = evolution_proposal_card(Locale::ZhCn, &p, None).to_string();
        assert!(!long.contains("evo_approve") && long.contains("evo_reject") && long.contains("请在桌面端「进化」面板审阅全文后批准"));
    }

    #[test]
    fn evolution_card_single_op_one_click_multi_op_console_only() {
        let mut p = sample_evo("personal");
        p.ops = vec![crate::evolution::registry::ProposalOp::new(json!({"op": {"op": "append", "text": "a"}}), "- a".into())];
        p.content = "- a".into();
        let single = evolution_proposal_card(Locale::ZhCn, &p, None);
        let approve = single.to_string();
        assert!(approve.contains("evo_approve") && approve.contains(&p.ops[0].id) && approve.contains("\"驳回\""));
        p.ops.push(crate::evolution::registry::ProposalOp::new(json!({"op": {"op": "append", "text": "b"}}), "- b".into()));
        p.content = "- a\n- b".into();
        let multi = evolution_proposal_card(Locale::ZhCn, &p, None).to_string();
        assert!(!multi.contains("evo_approve") && multi.contains("evo_reject") && multi.contains("全部驳回") && multi.contains("去控制台审阅") && multi.contains("2 条"));
        assert!(evolution_proposal_card(Locale::ZhCn, &p, Some("partially_approved")).to_string().contains("部分批准"));
    }

    #[test]
    fn reply_card_clips_by_utf8_bytes() {
        let card = reply_card(Locale::ZhCn, "Zeno", None, &"中".repeat(20_000), Some("footer"));
        let body = card["body"]["elements"][0]["content"].as_str().unwrap();
        assert!(body.len() <= MAX_CARD_MARKDOWN_BYTES + 200 && body.contains("完整内容请在桌面端"));
        assert!(serde_json::to_string(&card).unwrap().len() < 30 * 1024);
        assert_eq!(reply_card(Locale::ZhCn, "Zeno", None, "hello", None)["body"]["elements"][0]["content"], "hello");
    }

    #[test]
    fn cards_render_in_english() {
        let p = sample_session("work", "prop_en01");
        let card = session_proposal_card(Locale::En, &p, "Work", None).to_string();
        assert!(card.contains("Awaiting your approval") && card.contains("Approve & start") && card.contains("**Repo**"), "{card}");
        let rem = reminder_card(Locale::En, "work", "Work", "t1", "overdue", "Ship it", None).to_string();
        assert!(rem.contains("Zeno: overdue") && rem.contains("Mark done") && rem.contains("Snooze 1 hour") && rem.contains("todo_snooze_1h"));
        let zh = reminder_card(Locale::ZhCn, "work", "工作", "t1", "overdue", "发版", None).to_string();
        assert!(zh.contains("Zeno 逾期提醒") && zh.contains("标记完成"));
        let evo = evolution_proposal_card(Locale::En, &sample_evo("global"), None).to_string();
        assert!(evo.contains("**Content to write**:") && !evo.contains("待写入内容"), "{evo}");
    }
}
