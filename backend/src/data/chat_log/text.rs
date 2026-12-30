//! Shortening text for a prompt.
use crate::base::{i18n::Locale, prompts};

const CHOICE_FENCE: &str = "```zeno-choice";

pub fn strip_choice_block(text: &str) -> String {
    if !text.contains(CHOICE_FENCE) { return text.into(); }
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.find(CHOICE_FENCE) {
        out.push_str(&rest[..i]);
        let after = &rest[i + CHOICE_FENCE.len()..];
        rest = after.find("```").map_or("", |j| &after[j + 3..]);
    }
    out.push_str(rest);
    out.trim_end().into()
}

pub(crate) fn clip(text: &str, max: usize, marker: &str) -> String {
    if text.chars().count() <= max { return text.into(); }
    let mut out: String = text.chars().take(max.saturating_sub(marker.chars().count())).collect();
    out.push_str(marker);
    out
}

pub(crate) fn one_line(text: &str, max: usize) -> String { clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), max, "…") }

/// `more_hint`: how to see the lines left out; empty when the reader has no tool for it.
pub(crate) fn cap_lines(loc: Locale, lines: Vec<String>, max_lines: usize, max_chars: usize, more_hint: &str) -> String {
    if lines.is_empty() { return prompts::text(loc, "chat.none").into(); }
    let (total, mut kept, mut used) = (lines.len(), vec![], 0);
    for line in lines {
        let len = line.chars().count() + 1;
        if kept.len() >= max_lines || used + len > max_chars { break; }
        used += len;
        kept.push(line);
    }
    if kept.len() < total {
        let key = if more_hint.is_empty() { "chat.more.plain" } else { "chat.more" };
        kept.push(prompts::tr(loc, key, &[("n", &(total - kept.len()).to_string()), ("hint", more_hint)]));
    }
    kept.join("\n")
}

pub(crate) fn compact_ts_short(iso: &str) -> String {
    if iso.len() >= 16 { format!("{} {}", &iso[5..10], &iso[11..16]) }
    else if iso.len() >= 10 { iso[..10].into() }
    else { iso.into() }
}
