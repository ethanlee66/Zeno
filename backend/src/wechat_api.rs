//! Console WeChat routing endpoints. The optional local snapshot (`wechat-vault` feature) only adds
//! recent-chat listing and contact-aware privacy flags; without it chats are judged by name.
use crate::{api::{Http, error}, config::Rules, rules, sync::plugin, todos::Todos, util::{self, Result, s}, wechat_policy::{ChatRules, Policy, policy_path}};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::path::Path;

/// Chats on the routing page, each with its routing result.
const RECENT_CHATS: usize = 200;
/// Chats read from the local snapshot for the chat picker.
const PICKER_CHATS: usize = 2000;

/// Whether this build includes the local WeChat snapshot reader.
pub const VAULT_ENABLED: bool = cfg!(feature = "wechat-vault");

/// Status reported wherever the vault would be when the build does not include it.
pub fn vault_unavailable() -> Value {
    json!({"ok": false, "enabled": false, "ready": false, "available": false, "state": "feature_disabled",
        "message": "当前构建未包含微信本地快照（仅支持队列投递）"})
}
/// Vault status for the default vault config (overview / MCP status).
pub fn vault_default_status(root: &Path) -> Value {
    #[cfg(feature = "wechat-vault")] { crate::vault::api::default_status(root) }
    #[cfg(not(feature = "wechat-vault"))] { let _ = root; vault_unavailable() }
}

#[cfg(feature = "wechat-vault")]
type Flags = crate::vault::api::Flags;
#[cfg(not(feature = "wechat-vault"))]
struct Flags(ChatRules);
#[cfg(not(feature = "wechat-vault"))]
impl Flags {
    fn load(root: &Path) -> Result<Self> { Policy::load(&policy_path(root)).map(|p| Self(p.compile())) }
    fn with_policy(&self, policy: &Value) -> Self { Self(ChatRules::of(policy)) }
    fn get(&self, name: &str, username: &str) -> (bool, bool) { self.0.access(&[name, username]) }
}
/// Files whose change means new WeChat messages (`wechat` = that section of sources.json); empty without the vault.
/// Measured on macOS: a directory watch reports nothing while WeChat keeps its database open, only watching the
/// individual files works.
pub fn watch_files(root: &Path, wechat: &Value) -> Vec<String> {
    if wechat["enabled"] != true || wechat["wxvault3"]["enabled"] != true { return vec![]; }
    #[cfg(feature = "wechat-vault")] { crate::vault::api::watch_files(root) }
    #[cfg(not(feature = "wechat-vault"))] { let _ = root; vec![] }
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

fn vault_chats(root: &Path, since: &str, limit: usize) -> Option<Listing> {
    #[cfg(feature = "wechat-vault")] { crate::vault::api::chats(root, since, limit).map(|(chats, complete)| Listing { source: "wxvault3", chats, complete }) }
    #[cfg(not(feature = "wechat-vault"))] { let _ = (root, since, limit); None }
}
fn plugin_chats(root: &Path, wechat: &Value, policy: &Policy) -> Option<Listing> {
    plugin::chats(root, wechat, policy).map(|(chats, complete)| Listing { source: "plugin", chats, complete })
}
/// Chats newest first, who lists them, and whether none is missing.
pub(crate) struct Listing { pub source: &'static str, pub chats: Vec<Value>, pub complete: bool }
/// Known chats: from the collector plugin while it is on (all chats of its last sync), else from the local snapshot
/// (`since` and `limit` apply); `None` when neither can.
fn known_chats(root: &Path, policy: &Policy, since: &str, limit: usize) -> Option<Listing> {
    let sources = util::read_json(&root.join("config/sources.json"));
    plugin_chats(root, &sources["wechat"], policy).or_else(|| vault_chats(root, since, limit))
}
/// Chats from an actively enabled WeChat source in this root (never falls back to the host's local snapshot when
/// `wxvault3.enabled` is off or in `--demo`), for agent-facing flows such as routing suggestions.
pub(crate) fn active_chats(root: &Path, policy: &Policy, since: &str, limit: usize) -> Option<Listing> {
    if crate::demo::is_demo(root) { return None; }
    let sources = util::read_json(&root.join("config/sources.json"));
    let wc = &sources["wechat"];
    if wc["enabled"] == false { return None; }
    plugin_chats(root, wc, policy)
        .or_else(|| if wc["wxvault3"]["enabled"] == true { vault_chats(root, since, limit) } else { None })
}

/// `(denied, mention_only)` of several verdicts together: mention-only needs every denying one to say so.
pub(crate) fn strictest(verdicts: &[(bool, bool)]) -> (bool, bool) {
    let denied = verdicts.iter().any(|(d, _)| *d);
    (denied, denied && verdicts.iter().all(|(d, m)| !d || *m))
}
/// Judges chats by one policy. Asks the name rules as well as the contact-aware flags: for a chat missing from the contact
/// directory the flags judge its namesakes and ignore its own id.
pub(crate) struct ChatJudge { policy: Value, rules: ChatRules, flags: Flags }
impl ChatJudge {
    pub fn load(root: &Path, saved: &Policy) -> Result<Self> { Ok(Self { policy: saved.raw.clone(), rules: saved.compile(), flags: Flags::load(root)? }) }
    /// The same contacts judged by another policy.
    pub fn with_policy(&self, policy: &Policy) -> Self { Self { policy: policy.raw.clone(), rules: policy.compile(), flags: self.flags.with_policy(&policy.raw) } }
    /// `(denied, mention_only)`; `kind` is the plugin's chat type, empty when unknown.
    pub fn access(&self, name: &str, username: &str, kind: &str) -> (bool, bool) {
        if plugin::chat_ignored(&self.policy, kind, username, name) { return (true, false); }
        strictest(&[self.rules.access(&[name, username]), self.flags.get(name, username)])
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
    let (source, listed) = known_chats(root, &Policy::load(&policy_path(root))?, "all", PICKER_CHATS).map(|l| (l.source, l.chats)).unzip();
    let chats: Vec<Value> = named_chats(&listed.unwrap_or_default()).into_iter()
        .map(|c| json!({"chat_name": c.name, "chat_type": c.chat_type, "last_at": c.last_at}))
        .collect();
    Ok((200, json!({"ok": true, "chats": chats, "source": source, "plugin": plugin_status(root)})))
}

fn bucket(root: &Path, name: &str, content: &str, compiled: &Rules) -> Result<Value> {
    let out = rules::classify(root, &json!({"chat_name": name, "content": content}), compiled, false)?;
    let domain = (!out["domain"].is_null()).then(|| Todos::new(root).registry().map(|r| r.resolve(&s(&out["domain"])))).transpose()?.flatten();
    Ok(json!({"bucket": out["bucket"], "domain": domain, "matched_keyword": out["matched_keyword"], "ignored": out["ignored"]}))
}
pub fn get_rules(root: &Path) -> Result<Http> {
    let (policy, raw) = (Policy::load(&policy_path(root))?, rules::load(root)?);
    let reg = Todos::new(root).registry()?;
    let (compiled, buckets) = (rules::compile_with(&raw, &policy.path)?, rules::normalize(&raw, &reg, false)?);
    let mut chats = vec![];
    let source = if let Some(Listing { source, chats: listed, .. }) = known_chats(root, &policy, "14d", RECENT_CHATS) {
        for ch in listed.into_iter().take(RECENT_CHATS) {
            let name = s(&ch["chat_name"]);
            let b = bucket(root, &name, "", &compiled)?;
            chats.push(json!({"chat_name": name, "chat_type": ch["chat_type"], "last_at": ch["last_at"], "denied": ch["denied"], "mention_only": ch["mention_only"], "bucket": b["bucket"], "domain": b["domain"], "ignored": b["ignored"]}));
        }
        source
    } else {
        let flags = Flags::load(root)?;
        for name in policy.patterns("deny_chats") {
            let (b, (_, mention)) = (bucket(root, &name, "", &compiled)?, flags.get(&name, ""));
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
    let (policy_file, content) = (policy_path(root), s(&body["content"]));
    let flags = Flags::load(root)?;
    let compiled = rules::compile_with(&rules::load(root)?, &policy_file)?;
    let mut out = bucket(root, name, &content, &compiled)?;
    // Other domains' buckets that also claim this chat: bucket order decides, so warn about them.
    let reg = Todos::new(root).registry()?;
    out["also_matched"] = json!(rules::also_matched(&reg, &compiled, name, &content, out["domain"].as_str())?);
    let (denied, mention) = flags.get(name, body["chat_username"].as_str().unwrap_or(""));
    out.as_object_mut().unwrap().extend([("ok".into(), json!(true)), ("denied".into(), json!(denied)), ("mention_only".into(), json!(mention))]);
    Ok((200, out))
}
