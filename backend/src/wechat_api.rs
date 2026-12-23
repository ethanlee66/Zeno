//! Console WeChat routing endpoints. The optional local snapshot (`wechat-vault` feature) only adds
//! recent-chat listing and contact-aware privacy flags; without it chats are judged by name.
use crate::{api::{Http, error}, config::Rules, rules, sync::plugin, todos::Todos, util::{self, Result, s}, wechat_policy::{Policy, policy_path}};
use serde_json::{Value, json};
use std::path::Path;

/// Whether this build includes the local WeChat snapshot reader.
pub const VAULT_ENABLED: bool = cfg!(feature = "wechat-vault");

/// Status reported wherever the vault would be when the build does not include it.
pub fn vault_unavailable() -> Value {
    json!({"ok": false, "enabled": false, "ready": false, "available": false, "state": "feature_disabled",
        "message": "当前构建未包含微信本地快照（仅支持队列投递）"})
}
/// Vault status for the collector's policy file (`doctor` runs the full self-check).
pub fn vault_status(root: &Path, doctor: bool) -> Value {
    #[cfg(feature = "wechat-vault")] { crate::vault::api::status(root, doctor) }
    #[cfg(not(feature = "wechat-vault"))] { let _ = (root, doctor); vault_unavailable() }
}
/// Vault status for the default vault config (overview / MCP status).
pub fn vault_default_status(root: &Path) -> Value {
    #[cfg(feature = "wechat-vault")] { crate::vault::api::default_status(root) }
    #[cfg(not(feature = "wechat-vault"))] { let _ = root; vault_unavailable() }
}

#[cfg(feature = "wechat-vault")]
type Flags = crate::vault::api::Flags;
#[cfg(not(feature = "wechat-vault"))]
struct Flags(Policy);
#[cfg(not(feature = "wechat-vault"))]
impl Flags {
    fn load(root: &Path) -> Result<Self> { Policy::load(&policy_path(root)).map(Self) }
    fn get(&self, name: &str, username: &str) -> (bool, bool) { self.0.compile().access(&[name, username]) }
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

fn recent_chats(root: &Path) -> Option<Vec<Value>> {
    #[cfg(feature = "wechat-vault")] { crate::vault::api::recent_chats(root) }
    #[cfg(not(feature = "wechat-vault"))] { let _ = root; None }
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
    let from_plugin = plugin::recent_chats(root, &util::read_json(&root.join("config/sources.json"))["wechat"], &policy);
    let listed_by = if from_plugin.is_some() { "plugin" } else { "wxvault3" };
    let source = if let Some(listed) = from_plugin.or_else(|| recent_chats(root)) {
        for ch in listed {
            let name = s(&ch["chat_name"]);
            let b = bucket(root, &name, "", &compiled)?;
            chats.push(json!({"chat_name": name, "chat_type": ch["chat_type"], "last_at": ch["last_at"], "denied": ch["denied"], "mention_only": ch["mention_only"], "bucket": b["bucket"], "domain": b["domain"], "ignored": b["ignored"]}));
        }
        listed_by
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
