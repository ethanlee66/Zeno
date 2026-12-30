//! A separate, tool-less decision for historical evidence. Only a completion
//! naming both the supplied to-do and its own reply index can be applied.
use super::*;
use crate::{base::untrusted, work::proposals::feishu_replies::pending};

/// The outcome, and after a valid answer the IDs to record as reviewed.
pub(super) fn review(
    root: &Path,
    cfg: &BrainConfig,
    engine: Engine,
    domain: &str,
    cols: &[&Collector],
    todos: &[Todo],
) -> Result<Option<(SingleShotOutcome, Vec<String>)>> {
    let reviewed = triage_ledger::reviewed_ids(root, domain);
    let converted = todos::converted_for_domain(root, domain)?;
    let evidence: Vec<_> = cols
        .iter()
        .filter(|c| c.kind == "feishu")
        .flat_map(|col| pending(root, col, todos))
        .filter(|c| !reviewed.contains(&c.key) && !converted.contains(&s(&c.row["id"])))
        .take(20)
        .collect();
    if evidence.is_empty() {
        return Ok(None);
    }

    let loc = crate::base::runtime::locale(root);
    let mut lines = Vec::new();
    for (i, c) in evidence.iter().enumerate() {
        let Some(todo) = todos.iter().find(|t| c.matches(t)) else { continue };
        lines.push(untrusted::line_full(
            &json!({
                "msg": i + 1, "id": todo.id, "todo": todo.text, "details": todo.details,
                "at": c.row["create_time"], "my_reply": c.row["content"], "later_reply": c.row["later_reply"]
            })
            .to_string(),
        ));
    }
    let prompt = untrusted::block(prompts::text(loc, "triage.feishu_history"), &lines);
    let isolated = BrainConfig { triage_reuse_session: false, ..cfg.clone() };
    let (mut outcome, actions) = invoke_with_session(root, &isolated, engine, domain, &TriageMemory::default(), |_, _| {
        let len = prompt.chars().count();
        (prompt.clone(), TriageAttempt { prompt_chars: len, message_chars: len, ..Default::default() })
    })?;
    let Some(actions) = actions else { return Ok(Some((outcome, vec![]))) };

    let store = Todos::new(root);
    let (mut closed, mut acknowledged) = (0, vec![]);
    for (i, c) in evidence.iter().enumerate() {
        let item = actions
            .completes
            .iter()
            .find(|a| a.id.trim() == c.todo_id && s(&a.msg).trim_start_matches('#').parse::<usize>() == Ok(i + 1));
        if let Some(action) = item {
            let version = store.version(domain)?;
            let Some(todo) = store.get(domain, &c.todo_id)? else { continue };
            if !c.matches(&todo) || proposals::active_session_for_todo(root, domain, &c.todo_id).is_some() {
                continue;
            }
            let note = format_note_line("闭环", &action.note, &s(&c.row["id"]));
            let res = store.update(
                domain,
                &c.todo_id,
                &json!({
                    "version":version, "done":true, "move_to_section":"done", "append_children":[note]
                }),
            )?;
            if res["ok"] != true {
                return Err(s(&res["error"]));
            }
            closed += 1;
        }
        acknowledged.push(c.key.clone());
        acknowledged.push(s(&c.row["id"]));
    }
    outcome.summary = prompts::tr(
        loc,
        "triage.feishu_history_result",
        &[("count", &evidence.len().to_string()), ("closed", &closed.to_string())],
    );
    Ok(Some((outcome, acknowledged)))
}
