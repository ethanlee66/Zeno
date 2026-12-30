//! What a finished session leaves behind: status, artifacts, notices and follow-up work.
use super::{
    ActionProposal, CREATED_BY_TODO_ADE, KIND_TASK_SESSION, SESSION_LIVE_WINDOW_DAYS, SessionExecutionReceipt,
    design_plan_path, is_recent, model::ParsedSessionResult, prompt::{DESIGN_PLAN_MAX, write_session_summary},
    proposal_lock, read_domain_proposals, read_proposal, records::{non_empty_str, runner_opt},
    save_proposal,
};
use crate::{
    artifacts, card_store::with_locked_proposal, events, i18n::Locale, projects,
    records::runner::{self, SessionSnapshot, SessionState}, runners,
    task_session, todos::Todos, util::{self, Result, clip, iso_now},
};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}};
#[cfg(test)]
use super::FINISHED_NOTICES;

const MIN_IDLE_HARVEST_GRACE_SECS: i64 = 120;

/// Extracts a concise substantive conclusion from a multi-line Todo ADE reply (skipping polite conversational
/// preambles, raw headings, and code fences) so `todos/<domain>.md` and Ask Zeno global reviews see real conclusions.
pub(crate) fn summarize_ade_conclusion(raw: &str) -> String {
    let mut non_code_lines: Vec<String> = Vec::new();
    let mut code_lines: Vec<String> = Vec::new();
    let mut in_fence = false;
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            if !t.is_empty() { code_lines.push(t.to_string()); }
            continue;
        }
        if !t.is_empty() && t != "---" && t != "***" {
            non_code_lines.push(t.to_string());
        }
    }
    let source = if non_code_lines.is_empty() { &code_lines } else { &non_code_lines };
    if source.is_empty() {
        return String::new();
    }

    let is_conclusion_heading = |l: &str| {
        let Some(rest) = l.strip_prefix('#').map(|s| s.trim_start_matches('#').trim()) else { return false };
        let lower = rest.to_ascii_lowercase();
        ["结论", "总结", "小结", "执行结论", "排查结论", "conclusion", "summary", "tl;dr"]
            .iter()
            .any(|k| rest.starts_with(k) || lower.starts_with(k))
    };

    let clean_bullet = |l: &str| -> String {
        let mut s = l.trim();
        for p in ["- [x] ", "- [ ] ", "- ", "* ", "• "] {
            if let Some(r) = s.strip_prefix(p) { s = r.trim(); break; }
        }
        if let Some(dot) = s.find(". ").or_else(|| s.find("、"))
            && dot <= 3
            && s[..dot].chars().all(|c| c.is_ascii_digit())
        {
            s = s[dot + if s[dot..].starts_with("、") { "、".len() } else { 2 }..].trim();
        }
        util::clean(&s.replace("**", ""))
    };

    let is_preamble = |s: &str| -> bool {
        let trimmed = s.trim_end_matches(['：', ':']);
        if !(s.ends_with('：') || s.ends_with(':')) || trimmed.chars().count() > 42 {
            return false;
        }
        let lower = trimmed.to_ascii_lowercase();
        ["好的", "收到", "没问题", "已为你", "我已经", "我看了", "我查看了", "以下是", "梳理如下", "分析如下", "主要有以下"]
            .iter().any(|p| trimmed.starts_with(p) || trimmed.contains(p))
            || ["sure", "okay", "got it", "here is", "here's", "here are", "i have", "i've"]
                .iter().any(|p| lower.starts_with(p))
    };

    // 1. Explicit inline `结论：...` / `Summary: ...` bullet or paragraph.
    for line in source {
        if line.starts_with('#') { continue; }
        let plain = clean_bullet(line);
        for prefix in ["结论：", "总结：", "核心结论：", "排查结论：", "Conclusion:", "Summary:", "TL;DR:"] {
            if let Some(rest) = plain.strip_prefix(prefix).map(str::trim).filter(|r| !r.is_empty()) {
                return clip(rest, 180);
            }
        }
    }

    // 2. Lines under an explicit `## 结论` / `## Summary` heading, else the body as a whole.
    let start_idx = source.iter().position(|l| is_conclusion_heading(l)).map_or(0, |i| i + 1);
    let mut parts: Vec<String> = Vec::new();
    for line in &source[start_idx..] {
        if line.starts_with('#') {
            if !parts.is_empty() { break; }
            continue;
        }
        let plain = clean_bullet(line);
        if plain.is_empty() || plain == "（已停止）" || plain == "(Stopped)" {
            continue;
        }
        if parts.is_empty() && is_preamble(&plain) {
            continue;
        }
        parts.push(plain);
        if parts.len() >= 3 || parts.iter().map(|p| p.chars().count()).sum::<usize>() >= 160 {
            break;
        }
    }
    if parts.is_empty() {
        let fallback = clean_bullet(source[0].trim_start_matches('#'));
        if fallback == "（已停止）" || fallback == "(Stopped)" { return String::new(); }
        return clip(&fallback, 180);
    }
    clip(&parts.join("；"), 180)
}

pub(super) fn attach_session_artifact(root: &Path, doc: &ActionProposal, parsed: Option<&ParsedSessionResult>) {
    let (Some(tid), Some(r)) = (non_empty_str(doc.todo_id.as_deref()), doc.receipt.as_ref()) else { return };
    let runner_label = non_empty_str(Some(&r.runner_id)).unwrap_or("runner");
    let mut md = match parsed {
        Some(p) => format!("任务会话已结束（**{}**）。\n\n- **执行器**：`{runner_label}`\n- **仓库**：`{}` (`{}`)\n- **Session ID**：`{}`\n- **结束时间**：`{}`\n",
            session_status_label(&p.normalized_status), doc.payload.repo_name, r.repo_path, r.session_id, p.finished_at),
        None => format!("已启动任务会话。\n\n- **执行器**：`{runner_label}`\n- **仓库**：`{}` (`{}`)\n- **Session ID**：`{}`\n",
            doc.payload.repo_name, r.repo_path, r.session_id),
    };
    if let Some(ref m) = r.model {
        md.push_str(&format!("- **模型**：`{}{m}`\n", r.provider.as_deref().map(|p| format!("{p} / ")).unwrap_or_default()));
    }
    if let Some(ref b) = r.branch { md.push_str(&format!("- **Worktree 分支**：`{b}`\n")); }
    if let Some(ref l) = r.link { md.push_str(&format!("- **链接**：{l}\n")); }
    let (title, provider) = if let Some(p) = parsed {
        if !r.external_refs.is_empty() {
            md.push_str(&format!("- **关联外部事项**：{}\n", r.external_refs.iter().map(|e| format!("`{e}`")).collect::<Vec<_>>().join(" · ")));
        }
        let body = p.latest_text.as_deref().map(str::to_string).unwrap_or_else(|| "（会话未输出最终文本总结，请在任务执行器中查看详情）".into());
        md.push_str(&format!("\n### 执行结论\n\n{body}\n\n> 请核实代码变更 / 测试 / 合并或对外回复是否均已落实，再确认闭环该待办。\n"));
        (format!("会话执行结果：{}", r.title), "session-harvest")
    } else { (format!("任务会话：{}", r.title), "session-dispatch") };
    let _ = artifacts::attach(root, &doc.domain, tid, "code_analysis", &title, &md, provider);
}

/// `task_delivery` artifact for a harvested session-directory card, then (when `reply`) the optional reply draft
/// from `DELIVERY.md` (outbox draft only; the result is recorded on `receipt.delivery`).
pub(super) fn attach_delivery(root: &Path, doc: &mut ActionProposal, md: Option<&str>, last_message: Option<&str>, reply: bool) {
    let Some(d) = doc.receipt.as_ref().and_then(|r| r.delivery.clone()) else { return };
    if let Some(tid) = non_empty_str(doc.todo_id.as_deref()) {
        // A Todo chat is told not to write `DELIVERY.md` (also after it moved to a worktree), and a stopped turn could not.
        let asked = !(doc.created_by == CREATED_BY_TODO_ADE && doc.payload.acceptance.is_empty())
            && doc.receipt.as_ref().is_none_or(|r| r.session_status.as_deref() != Some("cancelled"));
        let body = task_session::delivery_markdown(root, &d, md, last_message, asked);
        let title = crate::i18n::t(root, "delivery.title", &[("title", &clip(&util::clean(&doc.payload.title), 60))]);
        let _ = artifacts::attach(root, &doc.domain, tid, "task_delivery", &title, &body, "session-harvest");
    }
    let Some(md) = md.filter(|_| reply) else { return };
    let (draft_id, draft_err) = task_session::draft_reply(root, &doc.domain, doc.todo_id.as_deref(), &doc.source_ids, md);
    if draft_id.is_none() && draft_err.is_none() { return; }
    if let Some(fresh) = with_locked_proposal(root, &doc.domain.clone(), &doc.id.clone(), false, |f| {
        let Some(del) = f.receipt.as_mut().and_then(|r| r.delivery.as_mut()) else { return false };
        (del.reply_draft_id, del.reply_draft_error) = (draft_id.clone(), draft_err.clone());
        true
    }) { *doc = fresh; }
}

/// Finished-session parse; when a follow-up nonce is pending, only a reply after that nonce counts.
fn finished_after(snap: &SessionSnapshot, executed_at: &str, nonce: Option<&str>, sent_at: Option<&str>) -> Option<ParsedSessionResult> {
    match nonce {
        Some(n) => runners::replied_after_nonce(snap, n, sent_at.unwrap_or("")).then(|| parse_finished_snapshot(snap, "1970-01-01T00:00:00+00:00")).flatten(),
        None => parse_finished_snapshot(snap, executed_at),
    }
}

fn session_status_label(st: &str) -> &'static str {
    match st { "completed" => "已完成", "failed" => "执行失败", "cancelled" => "已取消", _ => "已结束" }
}
fn backfill_receipt(r: &mut SessionExecutionReceipt, link: &Option<String>, provider: &Option<String>, model: &Option<String>, branch: &Option<String>, worktree_path: &Option<String>) -> bool {
    let mut changed = false;
    for (dst, src) in [
        (&mut r.link, link), (&mut r.provider, provider), (&mut r.model, model),
        (&mut r.branch, branch), (&mut r.worktree_path, worktree_path),
    ] {
        if dst.is_none() && src.is_some() { *dst = src.clone(); changed = true; }
    }
    changed
}

fn parse_finished_snapshot(snap: &SessionSnapshot, executed_at: &str) -> Option<ParsedSessionResult> {
    if runners::is_active(snap) { return None; }
    let assistant_text = runners::latest_assistant_text(snap);
    let terminal = snap.state.is_terminal();
    if !terminal && assistant_text.is_none()
        && chrono::DateTime::parse_from_rfc3339(executed_at).ok()
            .is_none_or(|dt| (chrono::Utc::now() - dt.with_timezone(&chrono::Utc)).num_seconds() < MIN_IDLE_HARVEST_GRACE_SECS)
    {
        return None;
    }
    let normalized_status = match snap.state {
        SessionState::Idle if assistant_text.is_some() => "completed",
        other => other.as_str(),
    }.to_string();
    let mut external_refs = assistant_text.as_deref().map(crate::todos::external_refs).unwrap_or_default();
    external_refs.truncate(10);
    let latest_text = assistant_text.or_else(|| {
        (snap.state == SessionState::Failed)
            .then(|| snap.error.as_deref().map(|e| util::redact_secrets(e).trim().to_string()).filter(|e| !e.is_empty()))
            .flatten()
    });
    Some(ParsedSessionResult {
        normalized_status,
        finished_at: snap.updated_at.clone().unwrap_or_else(iso_now),
        latest_text,
        link: snap.link.clone(),
        provider: snap.provider.clone(),
        model: snap.model.clone(),
        branch: snap.branch.clone(),
        worktree_path: snap.worktree_path.clone(),
        external_refs,
    })
}

/// Best-effort: pins the session branch tip (and its fork point when unknown: the commit the branch was created at,
/// see [`crate::git_tools::branch_fork_point`]); git failures are ignored. A base pinned at approval is corrected
/// by the first verification round (`verify::process`), never here.
fn pin_session_shas(root: &Path, r: &mut SessionExecutionReceipt) {
    let repo = PathBuf::from(&r.repo_path);
    if r.head_sha.is_none() && let Some(b) = non_empty_str(r.branch.as_deref()) {
        r.head_sha = crate::git_tools::rev_parse(root, &repo, &format!("refs/heads/{b}"));
    }
    if r.base_sha.is_none() && r.head_sha.is_some() && let Some(b) = non_empty_str(r.branch.as_deref()) {
        r.base_sha = crate::git_tools::branch_fork_point(root, &repo, b, non_empty_str(r.worktree.as_deref()));
    }
}

/// The receipt's session directory when it is really Zeno's own one of this card (older cards may record the owner's
/// folder they ran in, whose files are not deliverables).
fn archivable_dir(root: &Path, domain: &str, id: &str, r: &SessionExecutionReceipt) -> Option<PathBuf> {
    r.session_dir.as_deref().map(PathBuf::from).filter(|d| projects::is_session_workspace(root, domain, id, d))
}

/// Archives a finished turn's deliverables and sets `receipt.delivery`. Returns the `DELIVERY.md` text when a delivery
/// was stored; without an own session directory, or with `skip_empty` (Todo chats, stopped turns) when the session
/// wrote neither `DELIVERY.md` nor files, there is none and an earlier manifest is cleared with its archive.
pub(super) fn archive_delivery(root: &Path, domain: &str, id: &str, r: &mut SessionExecutionReceipt, skip_empty: bool) -> Option<Option<String>> {
    r.delivery = None;
    let (d, md) = task_session::archive(root, domain, id, &archivable_dir(root, domain, id, r)?);
    if skip_empty && !d.delivery_md && d.files.is_empty() {
        let _ = fs::remove_dir_all(task_session::archive_dir(root, domain, id));
        return None;
    }
    r.delivery = Some(d);
    Some(md)
}

/// `turn`: the turn the runner was asked about ([`SessionExecutionReceipt::turn`]); a newer one is left alone.
fn persist_harvest(root: &Path, domain: &str, id: &str, turn: u32, parsed: &ParsedSessionResult, notify_owner: bool) -> Result<Option<ActionProposal>> {
    let lock = proposal_lock(root, domain, id)?;
    let Some(mut doc) = read_proposal(root, domain, id)? else { return Ok(None); };
    let Some(r) = doc.receipt.as_mut().filter(|r| doc.status == "executed" && r.harvested_at.is_none() && r.turn == turn) else { return Ok(None); };
    backfill_receipt(r, &parsed.link, &parsed.provider, &parsed.model, &parsed.branch, &parsed.worktree_path);
    let now = iso_now();
    r.session_status = Some(parsed.normalized_status.clone());
    r.finished_at = Some(parsed.finished_at.clone());
    r.result_summary = parsed.latest_text.as_deref().map(|t| clip(t, 360));
    r.external_refs = parsed.external_refs.clone();
    r.harvested_at = Some(now.clone());
    r.pending_nonce = None;
    let in_design = r.design_phase.as_deref() == Some("design");
    let design_ready = in_design
        && parsed.normalized_status == "completed"
        && parsed.latest_text.as_deref().is_some_and(|t| !t.trim().is_empty());
    if design_ready {
        r.design_phase = Some("design_ready".into());
        let plan = parsed.latest_text.as_deref().map(|t| clip(&util::redact_secrets(t), DESIGN_PLAN_MAX)).unwrap_or_default();
        let _ = util::atomic_write(&design_plan_path(root, domain, id), plan.as_bytes());
    } else {
        write_session_summary(root, domain, id, parsed.latest_text.as_deref());
    }
    pin_session_shas(root, r);
    // Task-session directory: archive deliverables (+ DELIVERY.md) into the data root before releasing the card.
    let delivery_md = if in_design { None } else { archive_delivery(root, domain, id, r, doc.created_by == CREATED_BY_TODO_ADE) };
    doc.updated_at = now;
    save_proposal(root, &doc)?;
    drop(lock);

    match &delivery_md {
        Some(md) => attach_delivery(root, &mut doc, md.as_deref(), parsed.latest_text.as_deref(), true),
        None => attach_session_artifact(root, &doc, Some(parsed)),
    }
    if let Some(tid) = non_empty_str(doc.todo_id.as_deref()).filter(|_| !parsed.external_refs.is_empty()) {
        let _ = Todos::new(root).update(domain, tid, &json!({"add_external_refs": parsed.external_refs}));
    }
    if doc.created_by == CREATED_BY_TODO_ADE
        && parsed.normalized_status == "completed"
        && let Some(tid) = non_empty_str(doc.todo_id.as_deref())
        && let Some(raw_text) = parsed.latest_text.as_deref()
    {
        let conclusion = summarize_ade_conclusion(raw_text);
        if !conclusion.is_empty() {
            let branch_prefix = doc.receipt.as_ref().and_then(|r| r.branch.as_deref()).filter(|b| !b.is_empty()).map(|b| format!("`{b}` · ")).unwrap_or_default();
            let draft_suffix = crate::outbox::list_filtered(root, Some(domain), Some("draft"), Some(tid))
                .ok()
                .and_then(|l| l.into_iter().next())
                .map(|d| match crate::runtime::locale(root) {
                    Locale::En => format!(" (draft ready -> {})", d.to),
                    Locale::ZhCn => format!("（待发草稿 → {}）", d.to),
                })
                .unwrap_or_default();
            let _ = Todos::new(root).upsert_workbench_note(domain, tid, &format!("{branch_prefix}{conclusion}{draft_suffix}"));
        }
    }
    let receipt = doc.receipt.as_ref().unwrap();
    let log = if parsed.normalized_status == "completed" { events::log } else { events::log_warn };
    log(root, &format!("Task session harvested (domain={domain}, proposal_id={id}, session_id={}, status={})", receipt.session_id, parsed.normalized_status));

    // Design plans always notify ("方案待审"); otherwise the coding loop keeps the harvest silent (§8 decision 4).
    // Session-directory deliveries stay silent only while an automatic non-code review follows (the verdict notifies).
    // A turn Zeno dispatched is reported in the topic that dispatched it, never by a notice of its own.
    if notify_owner && !crate::dispatch::owns_turn(root, &doc) {
        notify_session_finished(root, &doc, parsed.latest_text.as_deref());
    }
    crate::sessions::on_proposal_harvested(root, &doc, &parsed.normalized_status, parsed.latest_text.as_deref());
    Ok(Some(doc))
}

/// Writes a finished session's chat notice where it was started ([`crate::chat_log::result_route`]); a chat that is busy or
/// gone falls back to the main session.
pub(super) fn post_finished_event(root: &Path, doc: &ActionProposal, input: crate::chat_log::MainEventInput) {
    match crate::chat_log::result_route(doc.session_id.as_deref(), doc.todo_id.as_deref()) {
        crate::chat_log::ResultRoute::Nowhere => {}
        crate::chat_log::ResultRoute::Session(sid) if crate::chat_log::session_exists(root, sid)
            && crate::chat_log::append_session_event(root, sid, input.clone()).unwrap_or(false) => {}
        _ => { let _ = crate::chat_log::append_main_event(root, input); }
    }
}

pub(super) fn finished_notice_meta(receipt: &SessionExecutionReceipt) -> (&'static str, &'static str) {
    if receipt.is_design_ready() {
        ("方案待审", "notify.session_design_ready.title")
    } else {
        (session_status_label(receipt.session_status.as_deref().unwrap_or("")), "notify.session_finished.title")
    }
}

/// Desktop + chat + Feishu notification for a finished task session (also the coding-loop fallback when a
/// verification could not be queued).
pub fn notify_session_finished(root: &Path, doc: &ActionProposal, full_summary: Option<&str>) {
    let (Some(receipt), domain) = (doc.receipt.as_ref(), doc.domain.as_str()) else { return };
    if !non_empty_str(doc.todo_id.as_deref()).is_none_or(|tid| Todos::new(root).get(domain, tid).ok().flatten().is_some_and(|t| !t.done && !t.rejected)) {
        return;
    }
    #[cfg(test)]
    { FINISHED_NOTICES.with(|n| n.borrow_mut().push(doc.id.clone())); }
    if cfg!(test) { return; }
    let (st_label, title_key) = finished_notice_meta(receipt);
    let label = Todos::new(root).registry().ok().and_then(|r| r.domains.into_iter().find(|d| d.id == domain).map(|d| d.short_label)).unwrap_or_else(|| domain.into());
    let final_summary = full_summary.or(receipt.result_summary.as_deref()).unwrap_or("");
    let snip = if final_summary.trim().is_empty() { String::new() } else { format!(" · {}", clip(&util::clean(final_summary), 80)) };
    events::notify(root, &format!("[{label}] {}（{st_label}）{snip}", clip(&util::clean(&receipt.title), 50)), &crate::i18n::t(root, title_key, &[]), &format!("{label} · {st_label}"));
    let body = if final_summary.trim().is_empty() { clip(&util::clean(&receipt.title), 140) }
        else { format!("{}\n{}", clip(&util::clean(&receipt.title), 100), clip(final_summary, 420)) };
    post_finished_event(root, doc, crate::chat_log::MainEventInput {
        kind: "session_finished".into(), domain: Some(domain.into()), ref_id: Some(doc.id.clone()),
        title: format!("任务会话已结束 · {}（{st_label}）", doc.payload.repo_name), body, proposal_ids: vec![doc.id.clone()],
    });
    crate::bot::push_session_finished(root, doc, &label, st_label, final_summary);
}

/// Polls recently executed, unharvested task sessions across all domains and persists completion metadata.
pub fn harvest_finished_sessions(root: &Path, dry: bool) -> Result<Value> {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(SESSION_LIVE_WINDOW_DAYS);
    let mut targets = vec![];
    for d in &Todos::new(root).registry()?.domains {
        for p in read_domain_proposals(root, &d.id) {
            if harvest_target(&p).is_some_and(|r| is_recent(&r.executed_at, &p.updated_at, cutoff)) { targets.push(p); }
        }
    }
    if targets.is_empty() { return Ok(json!({"ok": true, "checked": 0, "harvested": []})); }

    let probed: Vec<(usize, SessionSnapshot)> = std::thread::scope(|scope| {
        let handles: Vec<_> = targets.iter().enumerate()
            .map(|(idx, p)| scope.spawn(move || probe_session(root, p).map(|d| (idx, d))))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    let mut harvested = vec![];
    for (idx, snap) in probed {
        if let Some(row) = harvest_probed(root, &targets[idx], &snap, dry) { harvested.push(row); }
    }
    Ok(json!({"ok": true, "checked": targets.len(), "harvested": harvested}))
}

/// The receipt of a task-session card the harvest still has to look at (executed, not harvested, valid session).
pub(crate) fn harvest_target(p: &ActionProposal) -> Option<&SessionExecutionReceipt> {
    p.receipt.as_ref().filter(|r| p.kind == KIND_TASK_SESSION && p.status == "executed" && r.harvested_at.is_none() && runner::valid_session_id(&r.session_id))
}

/// Runner snapshot of a [`harvest_target`] card (`None`: not a target, or the runner could not be reached).
pub(crate) fn probe_session(root: &Path, p: &ActionProposal) -> Option<SessionSnapshot> {
    let r = harvest_target(p)?;
    runners::poll_status(root, runner_opt(&r.runner_id), &r.session_id, if r.pending_nonce.is_some() { 20 } else { 6 }, 6.0).ok()
}

/// One card of the harvest (`p` as read before probing, `snap` its runner snapshot): when the session finished,
/// persists the result (notifying the owner, see [`persist_harvest`]) and returns the harvest row `{domain,
/// proposal_id, todo_id, session_id, session_status, design_ready, session_failed, delivery_*}` that drives the
/// post-harvest hooks (`settle::after_harvest`). `None` when still running or already harvested by someone else.
pub(crate) fn harvest_probed(root: &Path, p: &ActionProposal, snap: &SessionSnapshot, dry: bool) -> Option<Value> {
    let r = harvest_target(p)?;
    // `snap` may predate `p`: a follow-up sent in between runs now, and the old answer is not its result.
    if runners::managed_cli::read_meta(root, &r.session_id).ok().flatten().is_some_and(|m| m.state == SessionState::Running) { return None; }
    let parsed = finished_after(snap, &r.executed_at, r.pending_nonce.as_deref(), r.nonce_sent_at.as_deref())?;
    let (domain, sid) = (p.domain.as_str(), r.session_id.clone());
    let row = |id: &str, todo: &Option<String>| json!({"domain": domain, "proposal_id": id, "todo_id": todo, "session_id": sid, "session_status": parsed.normalized_status});
    if dry { return Some(row(&p.id, &p.todo_id)); }
    let doc = persist_harvest(root, domain, &p.id, r.turn, &parsed, true).ok().flatten()?;
    let mut r = row(&doc.id, &doc.todo_id);
    let design_ready = doc.receipt.as_ref().is_some_and(SessionExecutionReceipt::is_design_ready);
    r["design_ready"] = json!(design_ready);
    let failed = doc.receipt.as_ref().is_some_and(SessionExecutionReceipt::session_failed);
    r["session_failed"] = json!(failed);
    if let Some(d) = doc.receipt.as_ref().and_then(|r| r.delivery.as_ref()) { r["delivery_files"] = json!(d.files.len()); r["delivery_md"] = json!(d.delivery_md); }
    Some(r)
}

pub(super) fn run_post_harvest_hooks(root: &Path, doc: &mut ActionProposal, row: &Value) {
    super::after_harvest(root, std::slice::from_ref(row));
    if let Ok(Some(fresh)) = read_proposal(root, &doc.domain, &doc.id) {
        *doc = fresh;
    }
    crate::chat_followup::in_background(root, |r| {
        // The report first: a start may take a minute (a new worktree).
        crate::chat_followup::poke(r);
        crate::dispatch::pump(r);
    });
}

/// Immediately harvests an executed task-session proposal when an SSE stream (`stream_session_events`) observes a
/// terminal/idle snapshot, settling `receipt.harvested_at`, `todos/<domain>.md` conclusion notes, `summary.md`, and
/// delivery manifests before the client receives `done`.
pub fn harvest_stream_completion(root: &Path, domain: &str, id: &str, snap: &SessionSnapshot) -> bool {
    let Ok(Some(mut doc)) = read_proposal(root, domain, id) else { return false };
    if harvest_target(&doc).is_none() { return false; }
    if let Some(row) = harvest_probed(root, &doc, snap, false) {
        run_post_harvest_hooks(root, &mut doc, &row);
        return true;
    }
    false
}
