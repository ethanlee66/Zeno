//! What Zeno keeps of a plugin's page: validation, privacy policy, mentions, redaction and routing of each message, and
//! the recent-chat list.
use super::{super::arr, enabled};
use crate::{config::{Domains, Rules}, rules, util::{self, Result, s}, wechat_policy::{self, ChatRules, Policy}};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};
use std::path::Path;

/// Chats for the routing page and its chat picker. Names of denied chats are listed there too, so this stays out of
/// `inbox/wechat/latest.json`, which agents read.
pub const CHATS_FILE: &str = "state/wechat_plugin_chats.json";
pub(super) const MAX_CHATS: usize = 1000;
const MAX_CONTENT_CHARS: usize = 3000;

fn group(chat_type: &str) -> &'static str { if chat_type == "group" { "group" } else { "p2p" } }
/// Whether the policy ignores this kind of chat altogether (official accounts, system chats, the file-transfer chat).
pub fn chat_ignored(policy: &Value, chat_type: &str, id: &str, name: &str) -> bool {
    if wechat_policy::is_filehelper(id, name) { return policy["ignore_filehelper"] == true; }
    let official = policy["ignore_official_accounts"] == true;
    match chat_type {
        "system" => official || policy["ignore_system_messages"] == true,
        "official" => official,
        _ => official && id.starts_with("gh_"),
    }
}

/// `Unjudged`: from a mention-only group, but nothing tells whether it mentions the owner.
pub(super) enum Row { Bad, Dropped, Unjudged, Kept(Value) }
pub(super) fn has_alias(aliases: &[String]) -> bool { aliases.iter().any(|a| !a.trim().is_empty()) }

pub(super) struct Intake<'a> { pub policy: &'a Policy, pub chats: ChatRules, pub aliases: Vec<String>, pub reg: &'a Domains, pub rules: &'a Rules }
impl Intake<'_> {
    pub(super) fn row(&self, m: &Value, known: &IndexSet<String>) -> Result<Row> {
        let (text, trimmed) = (|k: &str| m[k].as_str().unwrap_or(""), |k: &str| m[k].as_str().unwrap_or("").trim());
        let (id, name, chat_id, direction) = (text("id"), trimmed("chat_name"), trimmed("chat_id"), text("direction"));
        let stamp = m["timestamp"].as_i64().map(util::unix_iso).unwrap_or_default();
        if !(1..=20).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit()) || stamp.is_empty() || name.is_empty()
            || !matches!(direction, "in" | "out") || !(m["content"].is_string() || m["content"].is_null()) { return Ok(Row::Bad); }
        let id = format!("wx4:{id}");
        if known.contains(&id) { return Ok(Row::Dropped); }
        let (raw, chat_type, incoming) = (&self.policy.raw, group(text("chat_type")), direction == "in");
        let msg_type = Some(s(&m["msg_type"])).filter(|t| !t.is_empty()).unwrap_or_else(|| "text".into());
        if chat_ignored(raw, text("chat_type"), chat_id, name) || (msg_type == "system" && raw["ignore_system_messages"] == true) { return Ok(Row::Dropped); }
        let (denied, mention_only) = self.chats.access(&[name, chat_id]);
        if denied && !mention_only { return Ok(Row::Dropped); }
        let (content, quoted) = (trimmed("content"), trimmed("quoted"));
        // Only the sender's own words mention somebody; the quoted message may repeat an older mention.
        let (me, all) = if incoming && chat_type == "group" { wechat_policy::text_mentions(content, &self.aliases) } else { (false, false) };
        // The owner's own messages never mention the owner.
        let at_me = incoming && m["at_me"].as_bool().unwrap_or(me);
        let at_all = incoming && m["at_all"].as_bool().unwrap_or(all);
        if content.is_empty() && quoted.is_empty() { return Ok(Row::Dropped); }
        if mention_only && !at_me {
            let unjudged = incoming && chat_type == "group" && !m["at_me"].is_boolean() && !has_alias(&self.aliases);
            return Ok(if unjudged { Row::Unjudged } else { Row::Dropped });
        }
        let content = if quoted.is_empty() { content.to_string() } else { format!("{content}\n引用：{quoted}").trim().to_string() };
        let content: String = wechat_policy::redact(&content, raw["redaction_mode"].as_str().unwrap_or("standard")).chars().take(MAX_CONTENT_CHARS).collect();
        let sender = Some(util::clip(trimmed("sender"), 200)).filter(|v| !v.is_empty()).unwrap_or_else(|| if incoming { name.into() } else { "我".into() });
        let mut item = json!({
            "id": id, "timestamp": stamp, "chat_name": name, "chat_username": chat_id, "chat_type": chat_type, "sender": sender,
            "direction": direction, "msg_type": util::clip(&msg_type, 40), "content": content, "at_me": at_me, "at_all": at_all,
        });
        let cls = rules::classify_with(self.reg, &item, self.rules, false)?;
        if cls["ignored"] == true { return Ok(Row::Dropped); }
        (item["bucket"], item["domain"], item["source"]) = (cls["bucket"].clone(), cls["domain"].clone(), json!("plugin"));
        if mention_only { item["mention_only"] = json!(true); }
        Ok(Row::Kept(item))
    }
}

/// Adds one page's chats by id (name without one). Pages usually repeat the same list, so what is held stays bounded by
/// the number of chats, and the later report of a chat wins.
pub(super) fn merge_chats(known: &mut IndexMap<String, Value>, page: &Value) {
    for c in arr(&page["chats"]).into_iter().take(MAX_CHATS) {
        let key = ["chat_id", "chat_name"].iter().map(|k| c[*k].as_str().unwrap_or("").trim()).find(|v| !v.is_empty());
        if let Some(key) = key.map(str::to_string) { known.insert(key, c); }
    }
}
/// The plugin's chats with ignored kinds filtered out, newest first.
pub(super) fn recent<'a>(policy: &Value, chats: impl Iterator<Item = &'a Value>) -> Vec<Value> {
    let mut out: Vec<(i64, Value)> = chats.filter_map(|c| {
        let get = |k: &str| c[k].as_str().unwrap_or("").trim();
        let (name, id, kind) = (get("chat_name"), get("chat_id"), get("chat_type"));
        if name.is_empty() || chat_ignored(policy, kind, id, name) { return None; }
        let at = c["last_at"].as_i64().unwrap_or(0);
        Some((at, json!({"chat_name": util::clip(name, 200), "chat_id": util::clip(id, 200), "chat_type": util::clip(kind, 20), "last_at": util::unix_iso(at)})))
    }).collect();
    out.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    out.into_iter().take(MAX_CHATS).map(|(_, c)| c).collect()
}

/// Chats of the last sync with the current policy applied, newest first, and whether that is all of them; `None` while the
/// plugin is off. `kind` is the plugin's own chat type, for [`chat_ignored`].
pub fn chats(root: &Path, wechat: &Value, policy: &Policy) -> Option<(Vec<Value>, bool)> {
    if !enabled(wechat) { return None; }
    let (rules, doc) = (policy.compile(), util::read_json(&root.join(CHATS_FILE)));
    let all = arr(&doc["chats"]);
    let complete = doc["complete"] != false && all.len() < MAX_CHATS;
    let listed = all.iter().filter_map(|c| {
        let (name, id, kind) = (s(&c["chat_name"]), s(&c["chat_id"]), s(&c["chat_type"]));
        if chat_ignored(&policy.raw, &kind, &id, &name) { return None; }
        let (denied, mention_only) = rules.access(&[&name, &id]);
        Some(json!({"chat_name": name, "chat_username": id, "chat_type": group(&kind), "kind": kind, "last_at": c["last_at"], "denied": denied, "mention_only": mention_only}))
    }).collect();
    Some((listed, complete))
}
