//! Slack message → shared chat row (`crate::base::chat_rows`).
use super::state::Ts;
use crate::base::util::{self, arr, s};
use serde_json::{Value, json};

const MAX_CONTENT_CHARS: usize = 8000;
const MAX_FILES: usize = 20;
const NO_PREVIEW: &str = "[no preview available]";

pub struct Ctx {
    pub team: String,
    pub me: String,
    /// `https://<workspace>.slack.com/`
    pub url: String,
    pub channel: String,
    pub chat_name: String,
    pub p2p: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Person { pub name: String, pub app: bool }

/// Names for the ids found in a message; [`people`] says which ones a message needs.
pub trait Names {
    fn person(&self, id: &str) -> Person;
    fn channel(&self, id: &str) -> String;
}

/// A message somebody wrote, as opposed to a service line (joins, topic changes, pins …) or an empty one.
pub fn keep(msg: &Value) -> bool {
    let kind = s(&msg["type"]);
    (kind.is_empty() || kind == "message") && msg["hidden"] != true
        && matches!(s(&msg["subtype"]).as_str(), "" | "bot_message" | "me_message" | "file_share" | "thread_broadcast")
        && (!files(msg).is_empty() || !raw_text(msg).trim().is_empty())
}

pub fn human(msg: &Value) -> bool { util::present(&msg["user"]) && !util::present(&msg["bot_id"]) && msg["subtype"] != "bot_message" && msg["user"] != "USLACKBOT" }

fn files(msg: &Value) -> Vec<Value> {
    arr(&msg["files"]).iter().filter(|f| f["mode"] != "tombstone").take(MAX_FILES).map(|f| {
        let name = util::first_str(f, &["name", "title", "id"]).unwrap_or("file");
        json!({"id": s(&f["id"]), "name": util::clip(&util::clean(name), 200), "size": f["size"], "mime": s(&f["mimetype"])})
    }).collect()
}

/// The message in Slack's own markup. Apps often leave `text` empty and fill blocks or attachments instead.
pub fn raw_text(msg: &Value) -> String {
    let text = s(&msg["text"]);
    if !text.trim().is_empty() { return text; }
    let mut parts = vec![blocks_text(&msg["blocks"])];
    for a in arr(&msg["attachments"]) {
        let mut own: Vec<String> = ["pretext", "title", "text"].iter().map(|k| s(&a[*k])).filter(|t| !t.trim().is_empty()).collect();
        if own.is_empty() { own.push(blocks_text(&a["blocks"])); }
        if own.iter().all(|t| t.trim().is_empty()) { own = vec![Some(s(&a["fallback"])).filter(|t| t != NO_PREVIEW).unwrap_or_default()]; }
        parts.extend(own);
    }
    parts.retain(|t| !t.trim().is_empty());
    parts.join("\n")
}

fn blocks_text(blocks: &Value) -> String {
    arr(blocks).iter().map(|b| {
        let mut out = String::new();
        block_text(b, &mut out);
        out.trim().to_string()
    }).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
}

fn block_text(node: &Value, out: &mut String) {
    match s(&node["type"]).as_str() {
        "actions" | "input" | "button" | "image" => {}
        // Rich text comes unescaped, unlike everything else.
        "text" => out.push_str(&s(&node["text"]).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")),
        "mrkdwn" | "plain_text" => out.push_str(&s(&node["text"])),
        "link" => out.push_str(&match (s(&node["url"]), s(&node["text"])) { (u, t) if t.is_empty() => format!("<{u}>"), (u, t) => format!("<{u}|{t}>") }),
        "user" => out.push_str(&format!("<@{}>", s(&node["user_id"]))),
        "channel" => out.push_str(&format!("<#{}>", s(&node["channel_id"]))),
        "broadcast" => out.push_str(&format!("<!{}>", s(&node["range"]))),
        "emoji" => out.push_str(&format!(":{}:", s(&node["name"]))),
        kind => {
            if node["text"].is_object() { block_text(&node["text"], out); }
            // Only the pieces of one rich-text line belong together; everything else is a line of its own.
            let inline = matches!(kind, "rich_text_section" | "rich_text_preformatted" | "rich_text_quote");
            for child in arr(&node["fields"]).iter().chain(&arr(&node["elements"])) {
                if !inline && !out.is_empty() && !out.ends_with('\n') { out.push('\n'); }
                block_text(child, out);
            }
        }
    }
}

/// The people whose names [`row`] shows: who wrote the message and whom it mentions without saying their name.
pub fn people(msg: &Value) -> Vec<String> {
    let raw = raw_text(msg);
    let mentions = raw.split("<@").skip(1).filter_map(|t| t.split_once('>')).map(|(m, _)| m.split_once('|').unwrap_or((m, ""))).filter(|(_, label)| label.trim().is_empty()).map(|(id, _)| id.to_string());
    std::iter::once(s(&msg["user"])).chain(mentions).filter(|id| !id.is_empty()).collect()
}

/// Only `:emoji_code:` tokens (`:+1::skin-tone-2: :tada:`).
pub fn only_emoji_codes(text: &str) -> bool {
    let mut rest = text.trim();
    if rest.is_empty() { return false; }
    while !rest.is_empty() {
        let Some((code, tail)) = rest.strip_prefix(':').and_then(|r| r.split_once(':')) else { return false };
        if code.is_empty() || !code.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '+' | '\'')) { return false; }
        rest = tail.trim_start();
    }
    true
}

pub fn names_user(raw: &str, user: &str) -> bool { !user.is_empty() && (raw.contains(&format!("<@{user}>")) || raw.contains(&format!("<@{user}|"))) }

/// Slack markup → plain text. Slack escapes `<`, `>` and `&` people type, so every `<…>` is markup, and the escapes are
/// undone only after it is gone.
pub fn plain(raw: &str, names: &dyn Names) -> String {
    let (mut out, mut rest) = (String::with_capacity(raw.len()), raw);
    while let Some(i) = rest.find('<') {
        let Some(len) = rest[i..].find('>') else { break };
        out.push_str(&rest[..i]);
        out.push_str(&link(&rest[i + 1..i + len], names));
        rest = &rest[i + len + 1..];
    }
    out.push_str(rest);
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn link(inner: &str, names: &dyn Names) -> String {
    let (target, label) = inner.split_once('|').map_or((inner, ""), |(t, l)| (t, l.trim()));
    if let Some(id) = target.strip_prefix('@') { return format!("@{}", if label.is_empty() { names.person(id).name } else { label.trim_start_matches('@').into() }); }
    if let Some(id) = target.strip_prefix('#') { return format!("#{}", if label.is_empty() { names.channel(id) } else { label.into() }); }
    if let Some(cmd) = target.strip_prefix('!') {
        if cmd.starts_with("date^") { return label.into(); }
        if !label.is_empty() { return if label.starts_with('@') { label.into() } else { format!("@{label}") }; }
        return format!("@{}", cmd.strip_prefix("subteam^").unwrap_or(cmd));
    }
    let bare = target.strip_prefix("mailto:").or_else(|| target.strip_prefix("tel:")).unwrap_or(target);
    if label.is_empty() || label == bare { return bare.into(); }
    // `example.com` typed by hand arrives as `<http://example.com|example.com>`.
    let short = bare.split_once("://").map_or(bare, |(_, r)| r).trim_end_matches('/');
    if label == target || label.trim_end_matches('/') == short { target.into() } else { format!("{label} ({bare})") }
}

/// The thread a message replies to; `None` for a message of its own, also when it has replies.
pub fn parent(msg: &Value) -> Option<Ts> { Ts::parse(&s(&msg["thread_ts"])).filter(|p| p.raw() != s(&msg["ts"])) }

pub fn message_id(team: &str, channel: &str, ts: Ts) -> String { format!("slack:{team}-{channel}-{}", ts.raw().replace('.', "-")) }

fn sender(msg: &Value, me: &str, names: &dyn Names) -> (String, String, bool) {
    let (user, bot) = (s(&msg["user"]), s(&msg["bot_id"]));
    let label = [&msg["username"], &msg["bot_profile"]["name"]].into_iter().map(s).find(|n| !n.trim().is_empty());
    if user.is_empty() { return (label.unwrap_or_else(|| if bot.is_empty() { "app".into() } else { bot.clone() }), bot, true); }
    let who = names.person(&user);
    // A person who posts through an app has a `bot_id` too.
    let app = user != me && (who.app || user == "USLACKBOT" || msg["subtype"] == "bot_message");
    (label.filter(|_| app).unwrap_or(who.name), user, app)
}

pub fn row(ctx: &Ctx, ts: Ts, msg: &Value, tag: &str, names: &dyn Names) -> Value {
    let raw = raw_text(msg);
    let files = files(msg);
    let mut content = util::clip(plain(&raw, names).trim(), MAX_CONTENT_CHARS);
    for f in &files { content.push_str(&format!("{}📎 {}", if content.is_empty() { "" } else { "\n" }, s(&f["name"]))); }
    let (name, id, app) = sender(msg, &ctx.me, names);
    let own = id == ctx.me;
    let mut out = json!({
        "id": message_id(&ctx.team, &ctx.channel, ts), "source_tag": tag, "chat_id": ctx.channel, "chat_name": ctx.chat_name,
        "chat_type": if ctx.p2p { "p2p" } else { "group" }, "sender": name, "sender_id": id, "sender_type": if app { "app" } else { "user" },
        "direction": if own { "out" } else { "in" }, "at_me": !own && names_user(&raw, &ctx.me),
        "create_time": util::unix_iso(ts.0), "content": &content,
    });
    let mut url = format!("{}/archives/{}/p{}", ctx.url.trim_end_matches('/'), ctx.channel, ts.raw().replace('.', ""));
    if let Some(p) = parent(msg) {
        out["thread_id"] = json!(message_id(&ctx.team, &ctx.channel, p));
        url.push_str(&format!("?thread_ts={}&cid={}", p.raw(), ctx.channel));
    }
    if ctx.url.starts_with("http") { out["url"] = json!(url); }
    if !files.is_empty() { out["files"] = json!(files); }
    if only_emoji_codes(&content) { out["emoji_only"] = json!(true); }
    out
}
