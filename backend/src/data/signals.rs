//! Objective structural signals only; semantic triage remains the AI's responsibility.
use crate::base::{chat_rows::{self, TAG_P2P}, util::{read_json, s}, wechat_policy::text_mentions};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

/// Shared by the event scan and the triage batch. A quoted Feishu reply can
/// identify its to-do even when the chat is unnamed or has since been renamed.
#[derive(Default)]
pub struct OpenChats {
    text: String,
    feishu_sources: HashMap<String, Vec<String>>,
}

impl OpenChats {
    pub fn new(todos: &[crate::data::todos::Todo]) -> Self {
        let mut chats = Self::default();
        for todo in todos.iter().filter(|t| !t.done && !t.rejected) {
            for line in std::iter::once(&todo.text).chain(&todo.details) {
                chats.text.push_str(line);
                chats.text.push('\n');
            }
            if todo.snoozed { continue; }
            for id in todo.source_ids.iter().filter(|id| id.starts_with("om_")) {
                chats.feishu_sources.entry(id.clone()).or_default().push(todo.id.clone());
            }
        }
        chats
    }

    pub fn reply_todos(&self, msg: &Value, channel: &str) -> &[String] {
        if channel != "feishu" { return &[]; }
        msg["reply_to"].as_str().and_then(|id| self.feishu_sources.get(id)).map_or(&[], Vec::as_slice)
    }

    /// An earlier scan may have seen the owner's reply without its parent or before
    /// a to-do existed. Review that link once, keeping the real message ID as evidence.
    pub fn reply_review_key(&self, msg: &Value, channel: &str) -> Option<String> {
        if msg["direction"] != "out" || self.reply_todos(msg, channel).is_empty() { return None; }
        feishu_reply_key(msg)
    }

    pub fn has_open(&self, msg: &Value, channel: &str) -> bool {
        let chat = msg["chat_name"].as_str().unwrap_or("").trim();
        !self.reply_todos(msg, channel).is_empty() || (!chat.is_empty() && self.text.contains(chat))
    }
}

pub(crate) fn feishu_reply_key(msg: &Value) -> Option<String> {
    let id = msg["id"].as_str().filter(|id| id.starts_with("om_"))?;
    Some(format!("feishu-reply:{}:{id}", msg["reply_to"].as_str()?))
}

fn has_invites(msg: &Value) -> bool { msg["invites"].as_array().is_some_and(|a| !a.is_empty()) }

/// Mail records carry no `content`; bulk mail never reaches triage, direct mail / invites / own sends do.
pub fn mail_actionable(msg: &Value) -> bool {
    msg["is_bulk"] != true && (msg["is_direct"] == true || has_invites(msg) || msg["direction"] == "out")
}

const PURE_EMOJI_PLACEHOLDERS: &[&str] = &[
    "[表情]", "[动画表情]", "[表情包]", "[贴纸]", "[拍了拍]",
    "[撤回了一条消息]", "[系统消息]", "[sticker]", "[emoji]", "[system]",
];
const MEDIA_PLACEHOLDERS: &[&str] = &[
    "[图片]", "[语音]", "[视频]", "[位置]", "[名片]", "[小程序]", "[红包]", "[转账]",
    "[语音通话]", "[视频通话]", "[image]", "[photo]", "[audio]", "[voice]", "[video]",
];
const SHORT_ACKS: &[&str] = &[
    "好", "好的", "好滴", "好哒", "好嘞", "嗯", "嗯嗯", "收到", "ok", "okay", "可以", "可以的",
    "可以了", "好了", "行", "行的", "行吧", "没问题", "谢谢", "感谢", "谢啦", "多谢", "不客气",
    "没事", "哈哈", "哈哈哈", "哈哈哈哈", "嘻嘻", "呵呵", "哦", "哦哦", "噢", "是", "是的", "对",
    "对的", "嗯哼", "拜拜", "晚安", "早安", "早上好", "晚上好", "辛苦", "辛苦了", "加油", "666",
    "nb", "牛", "赞", "1", "+1", "明白", "了解", "知道了", "妥", "妥妥的", "好的谢谢", "好的收到",
    "收到好的", "收到谢谢", "嗯好", "已收到", "thx", "thanks", "ty", "roger", "copy", "nice", "cool", "wow", "haha", "lol",
];

fn all_bracket_tokens(text: &str) -> bool {
    let mut rest = text.trim();
    if !rest.starts_with('[') || !rest.ends_with(']') { return false; }
    let mut count = 0usize;
    while !rest.is_empty() {
        let Some((inner, tail)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) else { return false };
        if inner.is_empty() || inner.chars().count() > 12 || inner.contains('[') { return false; }
        count += 1;
        rest = tail.trim_start();
    }
    count > 0
}

fn is_unicode_emoji_or_punct_only(text: &str) -> bool {
    let t = text.trim();
    !t.contains(['?', '？']) && !t.chars().any(|c| c.is_ascii_alphanumeric() || ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c))
}

fn normalize_ack(text: &str) -> String {
    text.trim().to_lowercase().trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '!'|'！'|'.'|'。'|'~'|'～'|','|'，'|'啦'|'呀'|'啊'|'哈'|'哦'|'呢'|'吧'|'哒'|'滴'|'嘞')
    }).into()
}

#[derive(Default)]
pub struct Signals { pub aliases: Vec<String>, pub allow_filehelper: bool }

impl Signals {
    pub fn load(root: &Path) -> Self {
        let cfg = &read_json(&root.join("config/events.json"))["triage_prescreen"];
        Self {
            aliases: cfg["self_aliases"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default(),
            allow_filehelper: cfg["filehelper_todo_trigger"].as_bool().unwrap_or(false),
        }
    }

    /// Whether the owner sent this Feishu row. Sync stamps `direction` from the profile's own openId; name aliases cover
    /// rows synced before that.
    pub fn is_self(&self, msg: &Value) -> bool {
        let sender = s(&msg["sender"]).trim().to_lowercase();
        msg["direction"] == "out" || self.aliases.iter().any(|a| { let a = a.trim().to_lowercase(); !a.is_empty() && a == sender })
    }

    pub fn is_at_me(&self, msg: &Value, channel: &str) -> bool {
        if channel == "mail" { return msg["is_direct"] == true; }
        // Only the at-me search tags its rows; those of watched and followed chats are judged by their text.
        if channel == "feishu" { return s(&msg["source_tag"]) == "at_me" || (!self.is_self(msg) && text_mentions(&s(&msg["content"]), &self.aliases).0); }
        if channel == "wecom" { return s(&msg["source_tag"]) == "at_me" || msg["at_me"] == true; }
        // Judged at intake without the quoted message, which the stored text includes.
        if let Some(at_me) = msg["at_me"].as_bool() { return at_me; }
        if chat_rows::of_kind(channel).is_some() { return false; }
        text_mentions(&s(&msg["content"]), &self.aliases).0
    }

    pub fn actionable(&self, msg: &Value, channel: &str) -> bool {
        if channel == "mail" { return mail_actionable(msg); }
        if s(&msg["content"]).trim().is_empty() { return false; }
        if channel == "feishu" { return !["bot", "app"].contains(&s(&msg["sender_type"]).trim().to_lowercase().as_str()); }
        if channel == "wecom" { return s(&msg["source_tag"]) != "event"; }
        if chat_rows::of_kind(channel).is_some() { return !chat_rows::is_context(msg) && (msg["sender_type"] != "app" || self.is_at_me(msg, channel)); }
        self.allow_filehelper || !(s(&msg["chat_username"]).eq_ignore_ascii_case("filehelper") || s(&msg["chat_name"]).contains("文件传输助手"))
    }

    pub fn is_pure_emoji_noise(&self, msg: &Value, channel: &str) -> bool {
        if self.is_at_me(msg, channel) { return false; }
        let raw = s(&msg["content"]);
        let (t, lc) = (raw.trim(), raw.trim().to_lowercase());
        if PURE_EMOJI_PLACEHOLDERS.contains(&lc.as_str()) { return true; }
        if MEDIA_PLACEHOLDERS.contains(&lc.as_str()) { return false; }
        all_bracket_tokens(t) || is_unicode_emoji_or_punct_only(t) || (chat_rows::of_kind(channel).is_some() && msg["emoji_only"] == true)
    }

    pub fn is_low_signal_noise(&self, msg: &Value, channel: &str) -> bool {
        if self.is_at_me(msg, channel) { return false; }
        let raw = s(&msg["content"]);
        let t = raw.trim();
        if MEDIA_PLACEHOLDERS.contains(&t.to_lowercase().as_str()) { return true; }
        let norm = normalize_ack(t);
        norm.is_empty() || SHORT_ACKS.contains(&norm.as_str())
    }

    pub fn is_noise_for_chat(&self, msg: &Value, channel: &str, chat_has_open_todo: bool) -> bool {
        if channel == "mail" { return false; }
        self.is_pure_emoji_noise(msg, channel) || (!chat_has_open_todo && self.is_low_signal_noise(msg, channel))
    }

    pub fn classify(&self, msg: &Value, channel: &str) -> Option<&'static str> {
        if !self.actionable(msg, channel) { return None; }
        if channel == "mail" {
            return Some(if has_invites(msg) { "mail_invite" } else if msg["direction"] == "out" { "mail_out" } else { "mail_direct" });
        }
        if channel == "feishu" {
            return match s(&msg["source_tag"]).as_str() { "at_me" => Some("feishu_at_me"), "p2p" => Some("feishu_p2p"), _ => None };
        }
        if channel == "wecom" {
            return match s(&msg["source_tag"]).as_str() { "at_me" => Some("wecom_at_me"), "p2p" => Some("wecom_p2p"), _ => None };
        }
        if let Some(kind) = chat_rows::of_kind(channel) {
            return if self.is_at_me(msg, channel) { Some(kind.at_me_signal) } else { (msg["source_tag"] == TAG_P2P).then_some(kind.p2p_signal) };
        }
        if self.is_at_me(msg, channel) { return Some("wechat_at_me"); }
        let (dir, kind) = (s(&msg["direction"]), s(&msg["chat_type"]));
        ((dir.is_empty() || dir == "in") && (kind.is_empty() || kind == "p2p")).then_some("wechat_p2p_in")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn structural_signals_respect_channels_and_filters() {
        let cfg = Signals { aliases: vec!["alice".into()], allow_filehelper: false };
        assert_eq!(cfg.classify(&json!({"content":"@Alice check","chat_type":"group"}), "wechat"), Some("wechat_at_me"));
        assert!(cfg.classify(&json!({"content":"@Alice","chat_username":"filehelper"}), "wechat").is_none());
        assert!(cfg.classify(&json!({"content":"q","chat_type":"p2p","direction":"out"}), "wechat").is_none());
        assert!(cfg.classify(&json!({"content":"q","source_tag":"at_me","sender_type":"bot"}), "feishu").is_none());
        assert!(cfg.actionable(&json!({"content":"human outgoing","direction":"out"}), "wechat"));
        for (msg, open, exp) in [
            (json!({"content":"[表情]"}), true, true), (json!({"content":"[捂脸][破涕为笑]"}), true, true),
            (json!({"content":"👍👍"}), true, true), (json!({"content":"好的！"}), false, true),
            (json!({"content":"哈哈哈"}), false, true), (json!({"content":"好的收到！"}), false, true),
            (json!({"content":"可以了"}), false, true), (json!({"content":"[图片]"}), false, true),
            (json!({"content":"可以了"}), true, false), (json!({"content":"[图片]"}), true, false),
            (json!({"content":"？"}), false, false), (json!({"content":"[表情]","at_me":true}), false, false),
            (json!({"content":"明天把接口文档发你"}), false, false),
        ] { assert_eq!(cfg.is_noise_for_chat(&msg, "wechat", open), exp); }
    }

    #[test]
    fn chat_rows_are_judged_by_their_tags_not_by_aliases() {
        let cfg = Signals { aliases: vec!["alice".into()], allow_filehelper: false };
        for k in chat_rows::KINDS {
            let ch = k.kind;
            let row = |tag: &str, extra: Value| { let mut v = json!({"content": "please check", "source_tag": tag, "sender_type": "user"}); crate::channels::sync::merge_obj(&mut v, extra); v };
            assert_eq!(cfg.classify(&row("at_me", json!({"at_me": true})), ch), Some(k.at_me_signal));
            assert_eq!(cfg.classify(&row("p2p", json!({})), ch), Some(k.p2p_signal));
            for tag in ["watch", "thread", "own"] { assert!(cfg.actionable(&row(tag, json!({"content": "@alice hi"})), ch) && cfg.classify(&row(tag, json!({"content": "@alice hi"})), ch).is_none(), "{tag}"); }
            assert!(!cfg.actionable(&row("context", json!({})), ch) && !cfg.actionable(&row("p2p", json!({"content": " "})), ch));
            assert!(!cfg.actionable(&row("watch", json!({"sender_type": "app"})), ch) && cfg.actionable(&row("at_me", json!({"sender_type": "app", "at_me": true})), ch));
            for (text, noise) in [(":+1::skin-tone-2: :tada:", true), ("好的", true), (":tada: shipped", false), ("ready at 10:30:00", false), ("::", true)] {
                assert_eq!(cfg.is_noise_for_chat(&row("p2p", json!({"content": text, "emoji_only": text.ends_with("tada:")})), ch, false), noise, "{text}");
            }
            assert!(!cfg.is_noise_for_chat(&row("at_me", json!({"content": ":eyes:", "at_me": true})), ch, false));
        }
        assert!(!cfg.is_noise_for_chat(&json!({"content": ":tada:"}), "wechat", true), "other channels keep their rules");
    }

    #[test]
    fn mentions_of_other_people_are_not_mentions_of_the_owner() {
        let cfg = Signals { aliases: vec!["alice".into()], allow_filehelper: false };
        for (msg, channel, exp) in [
            // The verdict taken at intake wins over names the text holds, such as a quoted message.
            (json!({"content": "@Bob any news?\n> 引用 Carol: @Alice look", "at_me": false}), "wechat", false),
            (json!({"content": "please look", "at_me": true}), "wechat", true),
            // Without a verdict only the whole name counts.
            (json!({"content": "@Alice\u{2005}look"}), "wechat", true), (json!({"content": "@AliceWong look"}), "wechat", false),
            (json!({"content": "@Bob look"}), "wechat", false),
            // Followed and watched Feishu chats carry no at-me tag.
            (json!({"content": "PR is up, @Alice please review", "source_tag": "todo_followup:oc_1", "sender": "Bob"}), "feishu", true),
            (json!({"content": "@Bob please review", "source_tag": "todo_followup:oc_1", "sender": "Carol"}), "feishu", false),
            (json!({"content": "@Alice note to self", "source_tag": "watch:oc_1", "direction": "out"}), "feishu", false),
        ] { assert_eq!(cfg.is_at_me(&msg, channel), exp, "{channel} {msg}"); }
    }

    #[test]
    fn mail_signals_use_structural_flags() {
        let cfg = Signals::default();
        assert_eq!(cfg.classify(&json!({"is_direct": true}), "mail"), Some("mail_direct"));
        assert_eq!(cfg.classify(&json!({"cc_only": true, "invites": [{"summary": "x"}]}), "mail"), Some("mail_invite"));
        assert_eq!(cfg.classify(&json!({"direction": "out"}), "mail"), Some("mail_out"));
        assert!(cfg.classify(&json!({"is_direct": true, "is_bulk": true}), "mail").is_none());
        assert!(cfg.classify(&json!({"cc_only": true}), "mail").is_none());
        assert!(cfg.is_at_me(&json!({"is_direct": true}), "mail") && !cfg.is_noise_for_chat(&json!({}), "mail", false));
    }
}
