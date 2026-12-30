//! Questions with options that an engine asks with a tool of its own, shown like Zeno's own (`zeno-choice`).
use crate::base::{i18n::Locale, prompts};
use serde_json::json;

/// Longest list the UI takes for a question with one answer.
const MAX_SINGLE_OPTIONS: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub options: Vec<String>,
    /// Several options can be picked.
    pub multi: bool,
}

/// A numbered list per question (the blocks are not kept in the history), then one `zeno-choice` block each.
/// `None` when the UI could not show one of them: the caller keeps the engine's own text.
pub fn choice_text(loc: Locale, questions: &[Question]) -> Option<String> {
    let (mut lists, mut blocks) = (vec![], vec![]);
    for q in questions {
        if q.options.is_empty() || (!q.multi && q.options.len() > MAX_SINGLE_OPTIONS) { return None; }
        let title = one_line(&q.title);
        let (mut list, mut options) = (vec![], vec![]);
        for (i, raw) in q.options.iter().enumerate() {
            let (id, raw) = ((i + 1).to_string(), one_line(raw));
            let best = raw.strip_prefix("(Recommended)").map(str::trim).filter(|l| !l.is_empty());
            let label = best.map_or_else(|| raw.clone(), |l| format!("{l}{}", prompts::text(loc, "chat.recommended")));
            if label.is_empty() { return None; }
            list.push(format!("{id}. {label}"));
            let mut option = json!({ "id": id, "label": label });
            if q.multi && best.is_some() { option["selected"] = json!(true); }
            options.push(option);
        }
        let mut spec = json!({ "question": title, "options": options });
        if q.multi { spec["multi"] = json!(true); }
        lists.push(format!("{title}\n\n{}", list.join("\n")).trim().to_string());
        blocks.push(format!("```zeno-choice\n{spec}\n```"));
    }
    if blocks.is_empty() || lists.iter().any(|l| l.contains("```")) { return None; }
    Some(format!("{}\n\n{}", lists.join("\n\n"), blocks.join("\n\n")))
}

fn one_line(text: &str) -> String { text.split_whitespace().collect::<Vec<_>>().join(" ") }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_the_panel_cannot_show_stay_text() {
        let ask = |options: &[&str], multi| choice_text(Locale::En, &[Question { title: "Q".into(), options: options.iter().map(|o| o.to_string()).collect(), multi }]);
        let seven = ["1", "2", "3", "4", "5", "6", "7"];
        assert!(ask(&["a", "b"], false).is_some() && ask(&seven, true).is_some());
        for options in [&[][..], &["a", " "], &["```", "b"], &seven] { assert_eq!(ask(options, false), None, "{options:?}"); }
        assert_eq!(choice_text(Locale::En, &[]), None);
    }
}
