//! Console WeChat routing endpoints. Chats are listed by the collector plugin and judged by their names and ids.
use crate::{http::{Http, error}, config::{Domains, Rules}, rules, sync::plugin::{self, KnownChats}, util::{self, Result, s}, wechat_policy::{ChatRules, Policy}};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

/// Chats on the routing page, each with its routing result.
const RECENT_CHATS: usize = 200;

/// Files whose change means new WeChat messages (`wechat` = that section of sources.json); empty without a collector
/// plugin, which names its own files.
/// Measured on macOS: a directory watch reports nothing while WeChat keeps its database open, only watching the
/// individual files works.
pub fn watch_files(root: &Path, wechat: &Value) -> Vec<String> {
    if wechat["enabled"] == true && plugin::enabled(wechat) { plugin::watch_files(root) } else { vec![] }
}
/// Whether a collector plugin supplies this root's WeChat messages.
pub fn plugin_enabled(root: &Path) -> bool { plugin::enabled(&util::read_json(&root.join("config/sources.json"))["wechat"]) }
/// Collector plugin state of the last sync (overview / MCP status); `state` is null until the first sync with it on.
pub fn plugin_status(root: &Path) -> Value {
    if !plugin_enabled(root) { return json!({"enabled": false, "state": "disabled"}); }
    let wc = &util::read_json(&root.join("state/sync_status.json"))["sources"]["wechat"];
    let state = if wc["plugin_state"] == "disabled" { &Value::Null } else { &wc["plugin_state"] };
    json!({"enabled": true, "state": state, "message": wc["plugin_message"], "backlog": wc["plugin_backlog"] == true, "new_count": wc["plugin_new_count"]})
}

/// Chats newest first, and whether none is missing.
pub(crate) struct Listing { pub chats: Vec<Value>, pub complete: bool }
/// All chats of the collector plugin's last sync, while it is on; `None` without it.
fn known_chats(root: &Path, policy: &Policy) -> Option<Listing> { listing(root, &util::read_json(&root.join("config/sources.json"))["wechat"], policy) }
fn listing(root: &Path, wechat: &Value, policy: &Policy) -> Option<Listing> {
    plugin::chats(root, wechat, policy).map(|(chats, complete)| Listing { chats, complete })
}
/// [`known_chats`] for agent-facing flows such as routing suggestions: none in `--demo` or while WeChat is off.
pub(crate) fn active_chats(root: &Path, policy: &Policy) -> Option<Listing> {
    if crate::demo::is_demo(root) { return None; }
    let wechat = &util::read_json(&root.join("config/sources.json"))["wechat"];
    if wechat["enabled"] == false { return None; }
    listing(root, wechat, policy)
}

/// `(denied, mention_only)` of several verdicts together: mention-only needs every denying one to say so.
pub(crate) fn strictest(verdicts: &[(bool, bool)]) -> (bool, bool) {
    let denied = verdicts.iter().any(|(d, _)| *d);
    (denied, denied && verdicts.iter().all(|(d, m)| !d || *m))
}
/// Judges chats by one policy: by name and id, and by the other names the plugin reported. While the plugin is off, a
/// verdict on the bare name counts as well.
pub(crate) struct ChatJudge { policy: Value, rules: ChatRules, known: Arc<KnownChats>, plugin: bool }
impl ChatJudge {
    pub fn load(root: &Path, saved: &Policy) -> Result<Self> { Ok(Self { policy: saved.raw.clone(), rules: saved.compile(), known: Arc::new(KnownChats::load(root)), plugin: plugin_enabled(root) }) }
    /// The same chats judged by another policy.
    pub fn with_policy(&self, policy: &Policy) -> Self { Self { policy: policy.raw.clone(), rules: policy.compile(), known: self.known.clone(), plugin: self.plugin } }
    /// `(denied, mention_only)`; `kind` is the plugin's chat type, empty when unknown.
    pub fn access(&self, name: &str, username: &str, kind: &str) -> (bool, bool) {
        if plugin::chat_ignored(&self.policy, kind, username, name) { return (true, false); }
        let named = self.known.access(&self.rules, name, username);
        if self.plugin && self.known.has_aliases(username) { named } else { strictest(&[named, self.rules.access(&[name, username])]) }
    }
}

/// All chats sharing one name. Messages are looked up by name, so one blocked chat blocks the name.
#[derive(Clone, Debug)]
pub(crate) struct NamedChat {
    pub name: String, pub chat_type: Option<String>, pub last_at: Option<String>, pub username: String,
    /// At least one of them is denied (mention-only included).
    pub denied: bool,
    /// At least one of them has messages collected: not denied, or mention-only.
    pub collected: bool,
}
/// Listed chats by lowercased name (newest first), skipping unnamed / raw-id chats.
pub(crate) fn named_chats(listed: &[Value]) -> Vec<NamedChat> {
    let mut out: IndexMap<String, NamedChat> = IndexMap::new();
    for ch in listed {
        let (name, username) = (s(&ch["chat_name"]).trim().to_string(), s(&ch["chat_username"]));
        if name.is_empty() || name == username.trim() || username.starts_with("unknown_") { continue; }
        let denied = ch["denied"] == true;
        let collected = !denied || ch["mention_only"] == true;
        out.entry(name.to_lowercase()).and_modify(|c| { c.denied |= denied; c.collected |= collected; }).or_insert_with(|| NamedChat {
            name, username, denied, collected, chat_type: ch["chat_type"].as_str().map(str::to_string), last_at: ch["last_at"].as_str().map(str::to_string),
        });
    }
    out.into_values().collect()
}
/// Every chat a rule can name, for the console's chat picker. Denied chats are included, so this must never reach an
/// agent. Rules match on the name: one entry per name, chats without a real name are left out.
pub fn list_chats(root: &Path) -> Result<Http> {
    let listed = known_chats(root, &Policy::of_root(root)?);
    let source = listed.is_some().then_some("plugin");
    let chats: Vec<Value> = named_chats(&listed.map(|l| l.chats).unwrap_or_default()).into_iter()
        .map(|c| json!({"chat_name": c.name, "chat_type": c.chat_type, "last_at": c.last_at}))
        .collect();
    Ok((200, json!({"ok": true, "chats": chats, "source": source, "plugin": plugin_status(root)})))
}

fn bucket(reg: &Domains, name: &str, content: &str, compiled: &Rules) -> Result<Value> {
    let out = rules::classify_with(reg, &json!({"chat_name": name, "content": content}), compiled, false)?;
    let domain = (!out["domain"].is_null()).then(|| reg.resolve(&s(&out["domain"]))).flatten();
    Ok(json!({"bucket": out["bucket"], "domain": domain, "matched_keyword": out["matched_keyword"], "ignored": out["ignored"]}))
}
pub fn get_rules(root: &Path) -> Result<Http> {
    let (policy, raw) = (Policy::of_root(root)?, rules::load(root)?);
    let reg = crate::perf_cache::domains(root)?;
    let (compiled, buckets) = (rules::compile_with(&raw, &policy.path)?, rules::normalize(&raw, &reg, false)?);
    let mut chats = vec![];
    let source = if let Some(Listing { chats: listed, .. }) = known_chats(root, &policy) {
        for ch in listed.into_iter().take(RECENT_CHATS) {
            let name = s(&ch["chat_name"]);
            let b = bucket(&reg, &name, "", &compiled)?;
            chats.push(json!({"chat_name": name, "chat_type": ch["chat_type"], "last_at": ch["last_at"], "denied": ch["denied"], "mention_only": ch["mention_only"], "bucket": b["bucket"], "domain": b["domain"], "ignored": b["ignored"]}));
        }
        "plugin"
    } else {
        let chat_rules = policy.compile();
        for name in policy.patterns("deny_chats") {
            let (b, (_, mention)) = (bucket(&reg, &name, "", &compiled)?, chat_rules.access(&[&name]));
            chats.push(json!({"chat_name": name, "chat_type": null, "last_at": null, "denied": true, "mention_only": mention, "bucket": b["bucket"], "domain": b["domain"], "ignored": b["ignored"]}));
        }
        "deny_chats"
    };
    Ok((200, json!({"ok": true, "policy": policy.public(), "buckets": buckets, "buckets_version": rules::version(root)?, "recent_chats": chats, "recent_chats_source": source, "plugin": plugin_status(root)})))
}
pub fn classify(root: &Path, body: &Value) -> Result<Http> {
    let Some(name) = body["chat_name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(error(400, "chat_name is required"));
    };
    if !body["content"].is_null() && !body["content"].is_string() {
        return Ok(error(400, "content must be a string"));
    }
    let (policy, content) = (Policy::of_root(root)?, s(&body["content"]));
    let reg = crate::perf_cache::domains(root)?;
    let compiled = rules::compile_with(&rules::load(root)?, &policy.path)?;
    let mut out = bucket(&reg, name, &content, &compiled)?;
    // Other domains' buckets that also claim this chat: bucket order decides, so warn about them.
    out["also_matched"] = json!(rules::also_matched(&reg, &compiled, name, &content, out["domain"].as_str())?);
    let (denied, mention) = policy.compile().access(&[name, body["chat_username"].as_str().unwrap_or("")]);
    out.as_object_mut().unwrap().extend([("ok".into(), json!(true)), ("denied".into(), json!(denied)), ("mention_only".into(), json!(mention))]);
    Ok((200, out))
}
