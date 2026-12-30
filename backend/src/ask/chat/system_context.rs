//! The system context of a turn: repositories, the bound to-do and recent work.
use super::row_sections;
use crate::data::chat_log::text::{cap_lines, one_line};
use crate::{
    base::{
        config::{Domain, Domains}, context::Context, events::{array, date, message_domain}, i18n::Locale, prompts,
        util::{Result, s},
    },
    data::{artifacts, projects, records::chat::ChatPermissionMode, todos::Todos},
    channels::inbox_rows,
    engines::brain,
};
use serde_json::Value;
use std::path::Path;

const TODOS_MAX_LINES: usize = 20;
const WECHAT_MAX_LINES: usize = 12;

/// The permission line for a turn a plugin answers (`runners::is_external`).
pub(super) fn external_permission_rules(loc: Locale, mode: ChatPermissionMode) -> &'static str {
    prompts::text(loc, match mode {
        ChatPermissionMode::FullAccess => "chat.perm.external.full",
        ChatPermissionMode::Sandbox => "chat.perm.external.sandbox",
        ChatPermissionMode::Review => "chat.perm.external.read_only",
    })
}

pub(super) fn cli_permission_rules(loc: Locale, cfg: &brain::BrainConfig, interactive: bool) -> &'static str {
    prompts::text(loc, match cfg.chat_permission_mode {
        ChatPermissionMode::FullAccess => "chat.perm.full",
        ChatPermissionMode::Sandbox => "chat.perm.sandbox",
        ChatPermissionMode::Review if cfg.provider == "claude" && interactive => "chat.perm.review",
        ChatPermissionMode::Review => "chat.perm.background",
    })
}

pub(super) struct SystemContext { pub(super) stable: String, pub(super) dynamic: String }
#[cfg(test)]
impl SystemContext { pub(super) fn joined(&self) -> String { format!("{}\n\n{}", self.stable, self.dynamic) } }

fn compact_todo_line(loc: Locale, t: &crate::data::todos::Todo) -> String {
    let tags: Vec<&str> = t.priority.as_deref().filter(|p| !p.is_empty()).into_iter().chain(t.section_key).collect();
    let mut line = if tags.is_empty() { format!("- {}", one_line(&t.text, 160)) } else { format!("- [{}] {}", tags.join("·"), one_line(&t.text, 160)) };
    if let Some(due) = t.due.as_deref() { line.push_str(&prompts::tr(loc, "chat.todo.due", &[("due", due), ("overdue", if t.overdue { prompts::text(loc, "chat.todo.overdue") } else { "" })])); }
    line.push_str(&format!(" id:{}", t.id));
    let ids: Vec<&str> = t.source_ids.iter().filter(|id| !id.starts_with("id:")).take(2).map(String::as_str).collect();
    if !ids.is_empty() { line.push_str(&prompts::tr(loc, "chat.todo.sources", &[("ids", &ids.join(","))])); }
    line
}

fn repo_names_line(loc: Locale, label: &str, repos: &[projects::ProjectRepo], about: bool) -> String {
    let mut line = prompts::tr(loc, "chat.repos.line", &[("label", label)]);
    for (i, r) in repos.iter().enumerate() {
        let sep = if i == 0 { "" } else { prompts::text(loc, "chat.repos.sep") };
        let name = if about { projects::name_with_about(loc, r) } else { r.name.clone() };
        if line.chars().count() + sep.chars().count() + name.chars().count() > 1500 {
            line.push_str(&prompts::tr(loc, "chat.repos.more", &[("n", &repos.len().to_string())]));
            break;
        }
        line.push_str(&format!("{sep}{name}"));
    }
    line
}

fn repo_section(root: &Path, reg: &Domains, focus: Option<&Domain>) -> String {
    let loc = crate::base::runtime::locale(root);
    let t = |key: &str| prompts::text(loc, key);
    let by_domain = projects::list_by_domain(root).unwrap_or_default();
    let existing = |id: &str| -> Vec<projects::ProjectRepo> {
        by_domain.iter().find(|(d, _)| d == id).map(|(_, rs)| rs.iter().filter(|r| r.exists).cloned().collect()).unwrap_or_default()
    };
    let mut out = vec![];
    if let Some(dom) = focus {
        let repos = existing(&dom.id);
        out.push(prompts::tr(loc, "chat.repos.focus", &[("label", &dom.label), ("n", &repos.len().to_string())]));
        if repos.is_empty() { out.push(t("chat.repos.none").into()); }
        let (mut used, mut rest) = (0, vec![]);
        for r in repos {
            let line = format!("- {}", projects::compact_repo_line(loc, &r));
            let len = line.chars().count() + 1;
            if !rest.is_empty() || used + len > 2500 { rest.push(r); } else { used += len; out.push(line); }
        }
        if !rest.is_empty() { out.push(repo_names_line(loc, t("chat.repos.rest"), &rest, false)); }
    }
    let others: Vec<String> = reg.domains.iter().filter(|d| focus.is_none_or(|f| f.id != d.id))
        .filter_map(|d| { let rs = existing(&d.id); (!rs.is_empty()).then(|| repo_names_line(loc, &d.label, &rs, focus.is_none())) }).collect();
    if !others.is_empty() {
        out.push(t(if focus.is_some() { "chat.repos.others" } else { "chat.repos.all" }).into());
        out.extend(others);
    } else if focus.is_none() {
        out.push(t("chat.repos.none").into());
    }
    prompts::tr(loc, "chat.repos.head", &[("body", &out.join("\n"))])
}

/// For an agent without Zeno's tools: it needs paths, and the registered ones are all in one file it can read.
/// Listed here are only the focused domain's repositories and those the file does not have.
fn external_repo_section(root: &Path, focus: Option<&Domain>) -> String {
    let loc = crate::base::runtime::locale(root);
    let by_domain = projects::list_by_domain(root).unwrap_or_default();
    let repos: Vec<(bool, &projects::ProjectRepo)> = by_domain.iter()
        .flat_map(|(d, rs)| rs.iter().filter(|r| r.exists).map(move |r| (focus.is_some_and(|f| f.id == *d), r))).collect();
    let in_file = |r: &projects::ProjectRepo| r.source != "sources_scan";
    let mut out: Vec<String> = repos.iter().filter(|(focused, r)| *focused || !in_file(r)).map(|(_, r)| format!("- {}: `{}`", r.name, r.path)).collect();
    if !out.is_empty() { out = vec![cap_lines(loc, out, 30, 2000, "")]; }
    if repos.iter().any(|(_, r)| in_file(r)) {
        out.push(prompts::tr(loc, "chat.repos.file", &[("path", &root.join(projects::REPOS_FILE).to_string_lossy())]));
    }
    if out.is_empty() { return String::new(); }
    prompts::tr(loc, "chat.repos.head", &[("body", &out.join("\n"))])
}

pub(super) fn bound_todo_block(root: &Path, store: &Todos, dom: &Domain, todo_id: &str) -> Result<String> {
    let Some(t) = store.get(&dom.id, todo_id)? else { return Ok(String::new()) };
    let loc = crate::base::runtime::locale(root);
    let mut parts = vec![prompts::tr(loc, "chat.bound.head", &[("todo", &compact_todo_line(loc, &t))])];
    let details: Vec<String> = t.children.iter().chain(&t.details).map(|l| crate::base::untrusted::line_full(l)).filter(|l| !l.is_empty()).collect();
    if !details.is_empty() { parts.push(details.join("\n")); }
    if let Some(art) = artifacts::get(root, &dom.id, &t.id).ok().flatten() {
        let body = art.runs.iter().find(|r| art.active_run_id.as_deref() == Some(r.run_id.as_str())).or_else(|| art.runs.last())
            // Artifacts quote session-written text (final messages, DELIVERY.md, verification reports): fenced as data.
            .map(|r| prompts::tr(loc, "chat.bound.run", &[("title", &crate::base::untrusted::line_full(&r.title)), ("kind", &r.kind), ("body", &format!("{}\n{}\n{}",
                crate::base::untrusted::BEGIN, crate::base::untrusted::text(&r.markdown).trim_end(), crate::base::untrusted::END))])).unwrap_or_default();
        parts.push(prompts::tr(loc, "chat.bound.artifact", &[("status", &art.status), ("body", &body)]));
    }
    let (mut ctx, day) = (Context::new(root), date());
    let msg_ctx: Vec<Value> = t.source_ids.iter().filter(|id| !id.starts_with("id:"))
        .filter_map(|sid| ctx.query(day.clone(), &dom.id, sid).ok().and_then(|(c, v)| (c == 200).then_some(v))).collect();
    if !msg_ctx.is_empty() {
        parts.push(prompts::tr(loc, "chat.bound.context", &[("context", &serde_json::to_string(&msg_ctx).unwrap_or_else(|_| "[]".into()))]));
    }
    Ok(parts.join("\n\n"))
}

/// `external`: a plugin answers (`runners::is_external`). It has no Zeno tools, so nothing here may tell it to use one.
pub(super) fn build_system_context(root: &Path, domain: &str, todo_id: Option<&str>, mem: &crate::knowledge::memory::ChatMemory, external: bool) -> Result<SystemContext> {
    let (store, loc) = (Todos::new(root), crate::base::runtime::locale(root));
    let (t, tr) = (|key: &str| prompts::text(loc, key), |key: &str, args: &[(&str, &str)]| prompts::tr(loc, key, args));
    let reg = store.registry()?;
    let overview_lines: Vec<String> = reg.domains.iter().map(|d| {
        let open = store.list(&d.id, false).unwrap_or_default();
        tr("chat.overview_line", &[("label", &d.label), ("id", &d.id), ("open", &open.len().to_string()), ("overdue", &open.iter().filter(|t| t.overdue).count().to_string())])
    }).collect();
    let focus = (domain != "all").then(|| reg.domains.iter().find(|d| d.id == domain).ok_or_else(|| format!("unknown domain: {domain}"))).transpose()?;
    let (intro, domain_mem_section) = match focus {
        None => (t("chat.intro.all").to_string(), String::new()),
        Some(dom) => {
            let mem_sec = if mem.standing.is_empty() { String::new() } else { tr("chat.domain_memory", &[("memory", &mem.standing)]) };
            (tr("chat.intro.focus", &[("id", &dom.id), ("label", &dom.label)]), mem_sec)
        }
    };
    let stable = if external {
        [&intro, prompts::get("chat_rules_external", loc).trim_end(), prompts::get("chat_answer_style", loc).trim_end(),
            &format!("{}\n{}", t("chat.h.pinned"), mem.pinned), domain_mem_section.trim(), &external_repo_section(root, focus)]
            .into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n")
    } else { format!(
        "{intro}\n\n{}\n{}\n{}\n{}\n{}\n{domain_mem_section}\n{}\n\n{}\n{}\n",
        prompts::get("chat_rules", loc), prompts::get("chat_answer_style", loc), prompts::get("chat_choice", loc), t("chat.h.pinned"),
        mem.pinned, repo_section(root, &reg, focus), prompts::get("chat_capabilities", loc), crate::knowledge::memory::prompt_fragments(loc, crate::knowledge::memory::Scenario::Chat),
    ) };
    let hint = |key: &str| if external { "" } else { t(key) };
    let colon = t("chat.colon");
    let dynamic = match focus {
        Some(dom) => {
            let open_todos: Vec<String> = store.list(&dom.id, false)?.iter().map(|t| compact_todo_line(loc, t)).collect();
            let bound = match todo_id.map(str::trim).filter(|s| !s.is_empty()) { Some(tid) => bound_todo_block(root, &store, dom, tid)?, None => String::new() };
            let wechat: Vec<String> = inbox_rows::wechat_rows(root, 48, 200).into_iter()
                .filter(|r| message_domain(&reg, &r["domain"]).is_some_and(|id| id == dom.id)).rev()
                .map(|r| format!("- {} {} / {}{} `{}`{colon}{}", s(&r["timestamp"]), s(&r["chat_name"]), s(&r["sender"]), if r["direction"] == "out" { t("chat.owner_sent") } else { "" }, s(&r["id"]), one_line(&s(&r["content"]), 160)))
                .collect();
            let feishu_doc = inbox_rows::feishu(root, &dom.inbox, 1);
            let feishu: Vec<String> = array(&feishu_doc["window_messages"]).iter()
                .map(|r| format!("- {} {} / {} `{}`{colon}{}", s(&r["create_time"]), s(&r["chat_name"]), s(&r["sender"]), s(&r["id"]), one_line(&s(&r["content"]), 160)))
                .collect();
            tr("chat.dynamic.focus", &[
                ("overview", &overview_lines.join("\n")), ("bound", &if bound.is_empty() { String::new() } else { format!("{bound}\n\n") }),
                ("n", &open_todos.len().to_string()), ("todos", &cap_lines(loc, open_todos, TODOS_MAX_LINES, 3000, hint("chat.hint.todos"))),
                ("wechat", &cap_lines(loc, wechat, WECHAT_MAX_LINES, 2000, hint("chat.hint.messages"))),
                ("feishu", &cap_lines(loc, feishu, 10, 2000, hint("chat.hint.messages"))),
            ]) + &row_sections::focus(root, loc, &dom.inbox, hint("chat.hint.messages"))
        }
        _ => tr("chat.dynamic.all", &[("overview", &overview_lines.join("\n"))]),
    };
    Ok(SystemContext { stable, dynamic })
}
