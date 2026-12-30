//! The record behind the first message to a to-do: its text, details, source messages and last analysis.
use super::{
    ActionProposal, CREATED_BY_TODO_ADE, CreateSessionProposalInput, create_session_proposal, records::non_empty_str,
};
use crate::{
    base::{context::Context, events, i18n::Locale, prompts, untrusted, util::{self, Result, s}},
    data::{artifacts, records::task::InputRef, todos::Todos},
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

/// `[任务]` + `[背景材料]` of the first message to a to-do. Everything but the fixed task line is untrusted background.
pub(super) fn todo_brief(loc: Locale, title: &str, details: &[String], msg_snippets: &[String], analysis: Option<(&str, &str)>) -> (String, Vec<String>) {
    let t = |key: &str| prompts::text(loc, key);
    let mut bg = vec![];
    let task = prompts::tr(loc, "session.task.todo", &[("title", &untrusted::line_full(title))]);
    if !details.is_empty() {
        let mut chunk = t("session.bg.details").to_string();
        for line in details {
            let cleaned = untrusted::line_full(line.trim_start_matches("- "));
            if !cleaned.is_empty() { chunk.push_str(&format!("- {cleaned}\n")); }
        }
        bg.push(chunk);
    }
    if !msg_snippets.is_empty() {
        let mut chunk = t("session.bg.messages").to_string();
        for snippet in msg_snippets {
            let defused = untrusted::text(snippet.trim_start_matches("- ").trim());
            let mut lines = defused.lines();
            if let Some(first) = lines.next() {
                chunk.push_str(&format!("- {}\n", first.trim()));
                for rest in lines {
                    chunk.push_str(&format!("  {rest}\n"));
                }
            }
        }
        bg.push(chunk);
    }
    if let Some((a_title, markdown)) = analysis {
        bg.push(prompts::tr(loc, "session.bg.analysis", &[("title", &untrusted::line_full(a_title)), ("markdown", &untrusted::text(markdown))]));
    }
    (task, bg)
}

fn format_context_msg_line(m: &Value, cited: bool) -> Option<String> {
    let content = s(&m["content"]);
    if content.trim().is_empty() { return None; }
    let id = s(&m["id"]);
    let ts = s(&m["timestamp"]);
    let sender = if m["direction"] == "out" {
        let snd = s(&m["sender"]);
        if snd.trim().is_empty() { "我".into() } else { format!("{snd}(我)") }
    } else {
        let snd = s(&m["sender"]);
        if snd.trim().is_empty() { "对方".into() } else { snd }
    };
    let tag = if cited { " [当前引用]" } else { "" };
    let head = match (!ts.trim().is_empty(), !id.trim().is_empty()) {
        (true, true) => format!("[{ts} · {id}]{tag} {sender}: "),
        (true, false) => format!("[{ts}]{tag} {sender}: "),
        (false, true) => format!("[{id}]{tag} {sender}: "),
        (false, false) => format!("{sender}{tag}: "),
    };
    let mut lines = content.lines();
    let first = lines.next().unwrap_or("");
    let mut out = format!("{head}{first}");
    for rest in lines {
        out.push('\n');
        out.push_str("    ");
        out.push_str(rest);
    }
    Some(out)
}

fn artifact_before(run: &artifacts::ArtifactRun, from: &str) -> bool {
    let time = |raw: &str| chrono::DateTime::parse_from_rfc3339(raw).ok();
    matches!((time(&run.created_at), time(from)), (Some(made), Some(from)) if made < from)
}

/// The first message to a to-do, before its session is started.
#[derive(Clone, Debug, Default)]
pub(super) struct DraftInput {
    pub domain: String,
    pub todo_id: String,
    /// Added to the to-do's own details.
    pub details: Vec<String>,
    pub repo_hint: String,
    pub use_worktree: Option<bool>,
    pub base_ref: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: BTreeMap<String, String>,
    /// Set when the caller already resolved the model: provider / model / options are stored as given, with this source.
    pub model_source: Option<&'static str>,
    pub design_first: bool,
    pub inputs: Vec<InputRef>,
    pub workspace_kind: Option<String>,
    /// The to-do starts over: what its session wrote from this time on is left out.
    pub restart_from: Option<String>,
}

/// The session record of a to-do with everything known about it as background. `Err`: HTTP status and message.
pub(super) fn draft_proposal(root: &Path, input: DraftInput) -> Result<std::result::Result<ActionProposal, (u16, String)>> {
    let (domain, tid) = (input.domain, input.todo_id);
    let Some(todo) = Todos::new(root).get(&domain, &tid)? else { return Ok(Err((404, format!("todo_id {tid} 不属于域 {domain}")))) };
    let title = util::clean(&todo.text.replace("**", ""));
    let mut details = todo.details.clone();
    if input.restart_from.is_some() { details.retain(|line| !crate::data::todos::is_workbench_note(line)); }
    for d in input.details.iter().filter_map(|r| non_empty_str(Some(r))) { if !details.iter().any(|x| x == d) { details.push(d.into()); } }
    let source_ids = todo.source_ids.clone();
    let mut msg_snippets = vec![];
    if !source_ids.is_empty() {
        let (mut ctx, day) = (Context::new(root), events::date());
        let mut seen_msg_ids = std::collections::HashSet::new();
        for sid in source_ids.iter().filter(|id| !id.starts_with("id:")) {
            if let Ok((200, doc)) = ctx.query(day.clone(), &domain, sid) {
                let m = &doc["message"];
                let before = doc["before"].as_array().cloned().unwrap_or_default();
                let after = doc["after"].as_array().cloned().unwrap_or_default();
                let chat_name = s(&m["chat_name"]);
                let channel = s(&m["channel"]);
                if before.is_empty() && after.is_empty() {
                    let content = s(&m["content"]);
                    if !content.trim().is_empty() && seen_msg_ids.insert(sid.clone()) {
                        msg_snippets.push(format!("[{sid}] {} / {}: {content}", chat_name, s(&m["sender"])));
                    }
                } else {
                    let mut thread_lines = Vec::new();
                    for bm in &before {
                        let bid = s(&bm["id"]);
                        if (bid.is_empty() || seen_msg_ids.insert(bid))
                            && let Some(l) = format_context_msg_line(bm, false)
                        {
                            thread_lines.push(format!("  {l}"));
                        }
                    }
                    seen_msg_ids.insert(sid.clone());
                    if let Some(l) = format_context_msg_line(m, true) {
                        thread_lines.push(format!("  {l}"));
                    }
                    for am in &after {
                        let aid = s(&am["id"]);
                        if (aid.is_empty() || seen_msg_ids.insert(aid))
                            && let Some(l) = format_context_msg_line(am, false)
                        {
                            thread_lines.push(format!("  {l}"));
                        }
                    }
                    if !thread_lines.is_empty() {
                        let head_label = match (!channel.is_empty(), !chat_name.is_empty()) {
                            (true, true) => format!("[{sid}] {channel} · {chat_name}（含前后对话脉络）："),
                            (_, true) => format!("[{sid}] {chat_name}（含前后对话脉络）："),
                            (true, false) => format!("[{sid}] {channel}（含前后对话脉络）："),
                            (false, false) => format!("[{sid}] 对话上下文："),
                        };
                        msg_snippets.push(format!("{head_label}\n{}", thread_lines.join("\n")));
                    }
                }
            }
        }
    }
    let loc = crate::base::runtime::locale(root);
    let analysis = artifacts::get(root, &domain, &tid).ok().flatten().and_then(|d| {
        d.runs.into_iter().rfind(|run| input.restart_from.as_deref().is_none_or(|from| artifact_before(run, from)))
    });
    let (task, background) = todo_brief(loc, &title, &details, &msg_snippets, analysis.as_ref().map(|r| (r.title.as_str(), r.markdown.as_str())));
    create_session_proposal(root, CreateSessionProposalInput {
        domain, todo_id: Some(tid), created_by: CREATED_BY_TODO_ADE.into(), repo_hint: input.repo_hint,
        title, prompt: task, use_worktree: input.use_worktree, base_ref: input.base_ref, branch: input.branch,
        provider: input.provider, model: input.model, model_options: input.model_options, model_source: input.model_source,
        open_app: Some(false), move_todo_to_active: Some(true), source_ids, design_first: Some(input.design_first),
        background, inputs: input.inputs, workspace_kind: input.workspace_kind, ..Default::default()
    }).map(Ok)
}
