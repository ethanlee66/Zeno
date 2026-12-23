//! The owner's own words for reply drafts (docs/design/reply-voice.md): a few recent turns the owner really sent, read
//! live from `state/search.db`. Always one domain and one channel; nothing is stored.
use crate::{
    memory::facts::DupKey, outbox,
    search::{self, ChatRef, OwnMessage},
    util::{self, Result},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

const MAX_TURNS: usize = 20;
/// Fewer usable messages than this in the target chat: other chats fill up.
const MIN_USABLE: usize = 15;
const TURNS_PER_OTHER_CHAT: usize = 5;
const MAX_SAMPLE_CHARS: usize = 1600;
const TURN_GAP_MICROS: i64 = 120 * 1_000_000;
const MAX_MESSAGE_CHARS: usize = 80;
const MAX_MESSAGE_LINES: usize = 3;
const MIN_TURN_CHARS: usize = 6;
/// Fewer messages than this say nothing about habits.
const MIN_FACT_MESSAGES: usize = 5;
const SCAN_CHAT: usize = 400;
const SCAN_DOMAIN: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level { Person, Mixed, Workspace, #[default] None }

/// What a draft's tone was learnt from, stored with the draft for the console.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceInfo {
    pub level: Level,
    #[serde(default)] pub chat: String,
    #[serde(default)] pub turns: usize,
}

/// Habits measured over the sampled messages (percentages 0–100).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts { pub median_chars: usize, pub long_chars: usize, pub split_pct: usize, pub full_stop_pct: usize }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Voice {
    pub level: Level,
    pub chat: String,
    /// Newest first, the target chat's turns before those of other chats; each turn holds its bubbles oldest first.
    pub turns: Vec<Vec<String>>,
    /// How many of `turns` (the first ones) come from the target chat.
    pub own_turns: usize,
    pub facts: Option<Facts>,
}

impl Voice {
    pub fn info(&self) -> Option<VoiceInfo> {
        (self.level != Level::None).then(|| VoiceInfo { level: self.level, chat: self.chat.clone(), turns: self.turns.len() })
    }
}

fn chars(text: &str) -> usize { text.chars().count() }

/// What the owner typed in one message, or `None` when it shows no tone: long or structured text, a bare link, a
/// media placeholder.
fn spoken(raw: &str) -> Option<String> {
    let mut lines = vec![];
    for line in raw.lines() {
        let l = line.trim();
        // The quoted message of a reply is someone else's text.
        if l.starts_with("引用：") || l.starts_with("> 引用") { break; }
        if !l.is_empty() { lines.push(l); }
    }
    // Forwarded content, files, cards and money are not the owner's words.
    if lines.first().is_some_and(|l| util::is_match(r"^\[(语音|视频|文件|链接|位置|名片|小程序|红包|转账|引用|合并转发|应用消息|聊天记录|音乐|系统消息|撤回|转发|拍了拍|audio|voice|video|file|link)[^\]]*\]", l)) { return None; }
    if lines.len() > MAX_MESSAGE_LINES || lines.iter().any(|l| util::is_match(r"```|~~~|^#{1,6}\s|^[-*•]\s|^\d{1,2}[.．)）、](?!\d)|\|.*\|", l)) { return None; }
    let text = lines.join("\n");
    // Chat markup (`<at …>`, `<image …/>`), image placeholders and links carry no tone.
    let text = util::replace(r"https?://[^\s，。；、）】」]+", &text, "");
    let text = util::replace(r"</?[A-Za-z][^<>]*>|\[(图片|动画表情|表情包|表情|贴纸|image|photo|sticker|emoji)\]", &text, "");
    let text = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    let words = util::replace(r"\[[^\[\]]{1,12}\]", &text, "");
    (words.chars().any(char::is_alphanumeric) && chars(&text) <= MAX_MESSAGE_CHARS).then_some(text)
}

/// Drafts of this domain, whole and line by line: a message the owner copied from one is Zeno's wording, not theirs.
fn draft_keys(root: &Path, domain: &str) -> Vec<DupKey> {
    let mut out = vec![];
    for d in outbox::list(root, Some(domain), None).unwrap_or_default() {
        let lines: Vec<&str> = d.text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        if lines.len() > 1 { out.extend(lines.iter().map(|l| DupKey::new(l))); }
        out.push(DupKey::new(&d.text));
    }
    out
}

struct Turn<'a> { pos: usize, messages: Vec<&'a OwnMessage> }

/// Turns of one chat, newest first (`rows` newest first, `pos` = their position in the scan): consecutive own messages
/// at most two minutes apart.
fn turns_of<'a>(rows: &[(usize, &'a OwnMessage)]) -> Vec<Turn<'a>> {
    let mut out: Vec<Turn> = vec![];
    let mut next: Option<i64> = None;
    for (pos, m) in rows {
        let at = crate::timestamps::parse(&serde_json::json!(m.ts)).map(|t| t.micros);
        let joins = matches!((next, at), (Some(n), Some(a)) if n - a <= TURN_GAP_MICROS);
        match out.last_mut().filter(|_| joins) {
            Some(t) => t.messages.push(m),
            None => out.push(Turn { pos: *pos, messages: vec![m] }),
        }
        next = at;
    }
    for t in &mut out { t.messages.reverse(); }
    out
}

/// Usable bubbles of a turn.
fn bubbles(turn: &Turn, drafts: &[DupKey]) -> Vec<String> {
    turn.messages.iter().filter_map(|m| spoken(&m.text)).filter(|t| {
        let key = DupKey::new(t);
        !drafts.iter().any(|d| d.near(&key))
    }).collect()
}
fn shows_tone(turn: &[String]) -> bool { turn.iter().map(|b| chars(b)).sum::<usize>() >= MIN_TURN_CHARS }

fn same_chat(m: &OwnMessage, c: &ChatRef) -> bool {
    if c.id.is_empty() || m.chat_id.is_empty() { m.chat == c.title } else { m.chat_id == c.id }
}
/// WeChat group (`Some(true)`) or direct chat; unknown without a chat id.
fn is_group(chat_id: &str) -> Option<bool> { (!chat_id.is_empty()).then(|| chat_id.ends_with("@chatroom")) }

fn measure(turns: &[Vec<String>]) -> Option<Facts> {
    let mut lens: Vec<usize> = turns.iter().flatten().map(|b| chars(b)).collect();
    if lens.len() < MIN_FACT_MESSAGES { return None; }
    lens.sort_unstable();
    let pct = |n: usize, of: usize| (n * 100 + of / 2) / of;
    Some(Facts {
        median_chars: lens[lens.len() / 2], long_chars: lens[(lens.len() * 9).div_ceil(10) - 1],
        split_pct: pct(turns.iter().filter(|t| t.len() > 1).count(), turns.len()),
        full_stop_pct: pct(turns.iter().flatten().filter(|b| b.ends_with('。') || (b.ends_with('.') && !b.ends_with(".."))).count(), lens.len()),
    })
}

/// Keeps the first turns that fit [`MAX_SAMPLE_CHARS`]; a single oversized first turn keeps its first bubbles.
fn cap(turns: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let (mut out, mut total) = (vec![], 0);
    for turn in turns {
        let mut kept = vec![];
        for b in &turn {
            let n = chars(b) + 3;
            if total + n > MAX_SAMPLE_CHARS { break; }
            total += n;
            kept.push(b.clone());
        }
        let whole = kept.len() == turn.len();
        if whole || (out.is_empty() && !kept.is_empty()) { out.push(kept); }
        if !whole { break; }
    }
    out
}

/// The target chat's own turns, and how many usable messages they hold.
fn target_turns(root: &Path, domain: &str, channel: &str, chat: &ChatRef, drafts: &[DupKey]) -> Result<(Vec<Vec<String>>, usize)> {
    let rows = search::own_messages(root, domain, channel, Some(chat), SCAN_CHAT)?;
    let (mut turns, mut usable) = (vec![], 0);
    for turn in turns_of(&rows.iter().enumerate().collect::<Vec<_>>()) {
        let b = bubbles(&turn, drafts);
        usable += b.len();
        if shows_tone(&b) { turns.push(b); }
        if turns.len() == MAX_TURNS { break; }
    }
    Ok((turns, usable))
}

/// Up to `want` turns from the other chats of the domain: chats of the target's kind first, then the newest.
fn other_turns(root: &Path, domain: &str, channel: &str, target: Option<&ChatRef>, drafts: &[DupKey], want: usize) -> Result<Vec<Vec<String>>> {
    let rows = search::own_messages(root, domain, channel, None, SCAN_DOMAIN)?;
    let mut chats: HashMap<&str, Vec<(usize, &OwnMessage)>> = HashMap::new();
    for (pos, m) in rows.iter().enumerate() {
        // The owner's notes to themselves are not messages to anyone.
        if m.chat_id == "filehelper" || target.is_some_and(|c| same_chat(m, c)) { continue; }
        chats.entry(if m.chat_id.is_empty() { &m.chat } else { &m.chat_id }).or_default().push((pos, m));
    }
    let kind = target.and_then(|c| is_group(&c.id));
    let mut candidates: Vec<(bool, &str, Turn)> = chats.into_iter()
        .flat_map(|(key, rows)| turns_of(&rows).into_iter().map(move |t| (key, t)))
        .map(|(key, t)| (kind.is_some() && is_group(&t.messages[0].chat_id) != kind, key, t)).collect();
    candidates.sort_by_key(|(other_kind, _, t)| (*other_kind, t.pos));
    let (mut turns, mut taken): (Vec<_>, HashMap<&str, usize>) = (vec![], HashMap::new());
    for (_, key, turn) in &candidates {
        if turns.len() == want { break; }
        let n = taken.entry(key).or_default();
        if *n == TURNS_PER_OTHER_CHAT { continue; }
        let b = bubbles(turn, drafts);
        if shows_tone(&b) { *n += 1; turns.push(b); }
    }
    Ok(turns)
}

/// Samples for a reply in `domain` over `channel`. `sources`: the messages being answered; their chat is the target
/// chat, else the one titled `to`. Other channels than WeChat / Feishu have no samples.
pub fn sample(root: &Path, domain: &str, channel: &str, to: &str, sources: &[search::IndexedMessage]) -> Result<Voice> {
    if !matches!(channel, "wechat" | "feishu") { return Ok(Voice::default()); }
    let target = match sources.iter().find(|m| m.domain == domain && m.channel == channel && !(m.chat.is_empty() && m.chat_id.is_empty())) {
        Some(m) => Some(ChatRef { id: m.chat_id.clone(), title: m.chat.clone() }),
        None => search::find_chat(root, domain, channel, to)?,
    };
    let drafts = draft_keys(root, domain);
    let (mut turns, usable) = match &target {
        Some(chat) => target_turns(root, domain, channel, chat, &drafts)?,
        None => (vec![], 0),
    };
    let own = turns.len();
    if usable < MIN_USABLE && own < MAX_TURNS {
        turns.extend(other_turns(root, domain, channel, target.as_ref(), &drafts, MAX_TURNS - own)?);
    }
    let turns = cap(turns);
    let own_turns = own.min(turns.len());
    let level = match (own_turns, turns.len() - own_turns) { (0, 0) => Level::None, (_, 0) => Level::Person, (0, _) => Level::Workspace, _ => Level::Mixed };
    let chat = if own_turns > 0 { target.map(|c| c.title).unwrap_or_default() } else { String::new() };
    Ok(Voice { level, chat: util::clean(&chat), facts: measure(&turns), turns, own_turns })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::{Duration, Local};
    use serde_json::{Value, json};

    fn root() -> tempfile::TempDir {
        crate::testkit::root_with_domains(json!([
            {"id": "work", "label": "Work", "isolation": "strict"}, {"id": "side", "label": "Side", "isolation": "strict"},
            {"id": "personal", "label": "Personal", "is_default": true},
        ]))
    }

    /// One WeChat row; `ago` = seconds before now.
    pub(crate) fn wx(id: &str, domain: &str, chat: &str, chat_id: &str, ago: i64, out: bool, text: &str) -> Value {
        json!({"id": format!("wx3:{id}"), "domain": domain, "chat_name": chat, "chat_username": chat_id, "sender": if out { "我" } else { chat },
            "direction": if out { "out" } else { "in" }, "timestamp": (Local::now() - Duration::seconds(ago)).to_rfc3339(), "content": text})
    }
    pub(crate) fn seed(r: &Path, rows: &[Value]) {
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-01.jsonl"), rows).unwrap();
        search::sync_index(r).unwrap();
    }
    /// `n` single-message turns ten minutes apart.
    pub(crate) fn chatter(domain: &str, chat: &str, chat_id: &str, n: usize, text: &str) -> Vec<Value> {
        (0..n).map(|i| wx(&format!("{domain}-{chat_id}-{i}"), domain, chat, chat_id, 1000 + 600 * i as i64, true, &format!("{text}{}", char::from(b'a' + i as u8).to_string().repeat(4)))).collect()
    }
    fn texts(v: &Voice) -> String { v.turns.iter().map(|t| t.join(" / ")).collect::<Vec<_>>().join("\n") }

    #[test]
    fn levels_never_leave_the_domain() {
        let tmp = root(); let r = tmp.path();
        seed(r, &[chatter("work", "周小北", "wx_bei", 16, "我看看这个"), chatter("work", "吴小南", "wx_nan", 3, "晚点回你哈"), chatter("side", "周小北", "wx_side", 16, "副业这边的话")].concat());
        let person = sample(r, "work", "wechat", "周小北", &[]).unwrap();
        assert_eq!((person.level, person.turns.len(), person.own_turns, person.chat.as_str()), (Level::Person, 16, 16, "周小北"));
        let mixed = sample(r, "work", "wechat", "吴小南", &[]).unwrap();
        assert_eq!((mixed.level, mixed.turns.len(), mixed.own_turns), (Level::Mixed, 3 + TURNS_PER_OTHER_CHAT, 3));
        assert!(mixed.turns[0][0].starts_with("晚点回你哈") && mixed.turns[3][0].starts_with("我看看这个"), "the target chat comes first");
        let workspace = sample(r, "work", "wechat", "陌生人", &[]).unwrap();
        assert_eq!((workspace.level, workspace.turns.len(), workspace.chat.as_str()), (Level::Workspace, 8, ""));
        assert_eq!(workspace.info(), Some(VoiceInfo { level: Level::Workspace, chat: String::new(), turns: 8 }));
        for v in [&person, &mixed, &workspace] { assert!(!texts(v).contains("副业")); }
        for (domain, channel) in [("personal", "wechat"), ("work", "feishu"), ("work", "other")] {
            let v = sample(r, domain, channel, "周小北", &[]).unwrap();
            assert!(v == Voice::default() && v.info().is_none(), "{domain}/{channel}: {v:?}");
        }
    }

    #[test]
    fn unusable_messages_and_own_drafts_are_dropped() {
        assert_eq!(spoken("好的\n> 引用 小李: 这句是别人说的").as_deref(), Some("好的"));
        assert_eq!(spoken("可以\n引用：小李：这句也是").as_deref(), Some("可以"));
        assert_eq!(spoken("<at user_id=\"ou_1\">小李</at> 看下 https://a.example/x").as_deref(), Some("小李 看下"));
        assert_eq!(spoken("行\n明天\n见").as_deref(), Some("行\n明天\n见"));
        assert_eq!(spoken("打个3.5折吧[捂脸]").as_deref(), Some("打个3.5折吧[捂脸]"));
        for bad in ["", "[图片]", "[捂脸][破涕为笑]", "[文件] 报价.pdf", "[链接] 标题 — 描述", "https://a.example/x?y=1", "?!", "一\n二\n三\n四", "```\nls\n```", "# 结论", "- 第一", "1. 第一\n2. 第二", "2、第二",
            "| a | b |", &"长".repeat(81)] { assert_eq!(spoken(bad), None, "{bad}"); }

        let tmp = root(); let r = tmp.path();
        crate::outbox::create(r, crate::outbox::NewDraft { domain: "work".into(), channel: "wechat".into(), to: "周小北".into(), text: "接口已经改好了\n麻烦下午再测一遍".into(), ..Default::default() }).unwrap();
        seed(r, &[
            wx("1", "work", "周小北", "wx_bei", 9000, true, "接口已经改好了 麻烦下午再测一遍"), wx("2", "work", "周小北", "wx_bei", 6000, true, "麻烦下午再测一遍！"),
            wx("3", "work", "周小北", "wx_bei", 3000, true, "嗯嗯"), wx("4", "work", "周小北", "wx_bei", 1000, true, "我晚上到家看看"), wx("5", "work", "周小北", "wx_bei", 900, false, "别人说的话不要"),
        ]);
        let v = sample(r, "work", "wechat", "周小北", &[]).unwrap();
        assert_eq!(v.turns, [vec!["我晚上到家看看".to_string()]]);
    }

    #[test]
    fn consecutive_messages_form_turns_with_facts() {
        let tmp = root(); let r = tmp.path();
        seed(r, &[
            wx("1", "work", "周小北", "wx_bei", 5000, true, "在的"), wx("2", "work", "周小北", "wx_bei", 4900, true, "我先看一下。"), wx("3", "work", "周小北", "wx_bei", 4790, true, "晚点\n给你"),
            wx("4", "work", "周小北", "wx_bei", 4000, true, "这个可以直接上"), wx("5", "work", "周小北", "wx_bei", 3879, true, "没问题的哈"),
        ]);
        let v = sample(r, "work", "wechat", "周小北", &[]).unwrap();
        assert_eq!(v.turns.last().unwrap(), &["在的", "我先看一下。", "晚点\n给你"].map(String::from));
        assert_eq!(v.turns.len(), 2, "121 seconds apart is a new turn; one shorter than six characters is dropped");
        let turns = [vec!["一二".to_string(), "一二三四。".into()], vec!["一二三".into()], vec!["一二三四五六七八九十".into()], vec!["一二三四".into()]];
        assert_eq!(measure(&turns), Some(Facts { median_chars: 4, long_chars: 10, split_pct: 25, full_stop_pct: 20 }));
        assert_eq!(measure(&turns[..2]), None);
        assert!(cap(vec![vec!["长".repeat(80)]; 30]).iter().flatten().map(|b| chars(b)).sum::<usize>() <= MAX_SAMPLE_CHARS);
    }

    #[test]
    fn target_chat_is_matched_by_id_and_fill_prefers_the_same_kind() {
        let tmp = root(); let r = tmp.path();
        let mut rows = [
            chatter("work", "旧群名", "g1@chatroom", 2, "群里这样说话"), chatter("work", "另一个群", "g2@chatroom", 2, "另一群的口气"),
        ].concat();
        // Direct chats are more recent than the other group.
        rows.extend((0..4).map(|i| wx(&format!("d{i}"), "work", "周小北", "wx_bei", 10 + 300 * i, true, &format!("私聊的口气{}", "好".repeat(i as usize * 4 + 1)))));
        rows.push(wx("src", "work", "新群名", "g1@chatroom", 5, false, "什么时候能好"));
        seed(r, &rows);
        let src = search::lookup_source_id(r, "wx3:src").unwrap();
        for v in [sample(r, "work", "wechat", "某人", &src).unwrap(), sample(r, "work", "wechat", "新群名", &[]).unwrap()] {
            assert_eq!((v.level, v.own_turns, v.chat.as_str()), (Level::Mixed, 2, "新群名"));
            assert!(v.turns[0][0].starts_with("群里这样说话") && v.turns[2][0].starts_with("另一群的口气") && v.turns[4][0].starts_with("私聊的口气"), "{}", texts(&v));
        }
    }
}
