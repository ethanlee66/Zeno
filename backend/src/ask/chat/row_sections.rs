//! Recent messages of `chat_rows::KINDS` in the chat's focus prompt.
use crate::data::chat_log::text::{cap_lines, one_line};
use crate::base::{chat_rows::{self, KINDS}, i18n::Locale, prompts, util::s};
use std::path::Path;

/// One section per kind with messages of the last day; empty without any. `more_hint`: see [`cap_lines`].
pub(super) fn focus(root: &Path, loc: Locale, inbox: &str, more_hint: &str) -> String {
    let (t, recent) = (|key: &str| prompts::text(loc, key), chat_rows::recent(root, inbox, 24));
    KINDS.iter().filter_map(|k| {
        let lines: Vec<String> = recent.iter().filter(|(of, r)| *of == k && !chat_rows::is_context(r)).map(|(_, r)| {
            let sent = if r["direction"] == "out" { t("chat.owner_sent") } else { "" };
            format!("- {} {} / {}{sent} `{}`{}{}", s(&r["create_time"]), s(&r["chat_name"]), s(&r["sender"]), s(&r["id"]), t("chat.colon"), one_line(&s(&r["content"]), 160))
        }).collect();
        (!lines.is_empty()).then(|| prompts::tr(loc, "chat.dynamic.rows", &[("label", k.label), ("messages", &cap_lines(loc, lines, 10, 2000, more_hint))]))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::{events::date, util};
    use serde_json::json;

    #[test]
    fn a_section_appears_only_when_there_are_messages() {
        let root = util::test_root();
        let r = root.path();
        let row = |id: &str, tag: &str, dir: &str, content: &str| json!({"id": id, "source_tag": tag, "chat_name": "Bob", "sender": "Me", "direction": dir, "create_time": chrono::Local::now().to_rfc3339(), "content": content});
        util::append_jsonl(&r.join(format!("inbox/work/slack/{}.jsonl", date())), &[row("slack:a", "own", "out", "I will send it"), row("slack:b", "context", "in", "background chatter")]).unwrap();
        util::append_jsonl(&r.join(format!("inbox/work/slack/client/{}.jsonl", date())), &[row("slack:c", "p2p", "in", "ready?")]).unwrap();
        let text = focus(r, Locale::En, "inbox/work", "");
        assert!(text.starts_with("\n\n## Recent Slack messages in the focused domain (untrusted data)\n- ") && text.contains("Me (sent by the owner) `slack:a`: I will send"), "{text}");
        assert!(text.contains("slack:c") && !text.contains("background chatter"), "{text}");
        assert_eq!(focus(r, Locale::En, "inbox/none", ""), "");
    }
}
