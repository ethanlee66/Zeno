//! WeChat privacy policy (deny / allow / mention-only lists, redaction level) shared by every
//! WeChat source; the policy file lives at `wechat.wxvault3.config_file` (legacy key name).
use crate::{config::Pattern, util::{self, Result, s}};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const REDACTION_MODES: [&str; 3] = ["none", "standard", "strict"];
const LIST_KEYS: [&str; 3] = ["deny_chats", "allow_chats", "mention_only_chats"];
const BOOL_KEYS: [&str; 3] = ["ignore_official_accounts", "ignore_filehelper", "ignore_system_messages"];
/// Policy keys the console may read and edit; everything else in the policy file stays private.
pub const POLICY_KEYS: [&str; 7] = [
    "deny_chats", "mention_only_chats", "allow_chats", "redaction_mode",
    "ignore_official_accounts", "ignore_filehelper", "ignore_system_messages",
];

/// Built-in policy values used when the policy file omits a key.
pub fn policy_defaults() -> Value {
    json!({
        "redaction_mode": "standard",
        "ignore_official_accounts": true, "ignore_filehelper": false, "ignore_system_messages": true,
        "deny_chats": ["腾讯新闻", "微信团队", "微信支付", "服务通知", "折叠的群聊"],
        "allow_chats": [], "mention_only_chats": [],
    })
}
pub fn trim_list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|x| s(x).trim().to_string()).filter(|s| !s.is_empty()).collect()
}
/// Coerces the policy keys of a loaded document (defaults already applied) to their canonical types.
pub fn normalize(raw: &mut Value) {
    let mode = s(&raw["redaction_mode"]).to_lowercase();
    raw["redaction_mode"] = json!(if REDACTION_MODES.contains(&mode.as_str()) { mode.as_str() } else { "standard" });
    for key in BOOL_KEYS { raw[key] = json!(raw[key] == true); }
    for key in LIST_KEYS { raw[key] = json!(trim_list(&raw[key])); }
}
/// The policy file the collector reads: `wechat.wxvault3.config_file` from sources.json
/// (relative to the Zeno root, `~` expanded), else `config/wxvault3.json`.
pub fn policy_file(root: &Path, section: &Value) -> PathBuf {
    let raw = section["config_file"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("config/wxvault3.json");
    let path = util::expand(raw);
    if path.is_absolute() { path } else { root.join(path) }
}
/// [`policy_file`] for the current sources.json; an unreadable sources.json means the default path.
pub fn policy_path(root: &Path) -> PathBuf {
    policy_file(root, &util::read_json(&root.join("config/sources.json"))["wechat"]["wxvault3"])
}
/// Whitelisted policy values (defaults applied).
pub fn public_policy(raw: &Value) -> Value {
    POLICY_KEYS.into_iter().map(|k| (k.to_string(), raw[k].clone())).collect::<Map<_, _>>().into()
}

/// The privacy policy as loaded from one file, defaults applied.
pub struct Policy { pub path: PathBuf, pub raw: Value }
impl Policy {
    /// A corrupt policy is an error, never silently the defaults (that would drop the deny lists).
    pub fn load(path: &Path) -> Result<Self> {
        let mut raw = policy_defaults();
        match util::read_json_opt(path)? {
            None => {}
            Some(Value::Object(o)) => raw.as_object_mut().unwrap().extend(o),
            Some(_) => return Err(format!("{}: 顶层必须是 JSON 对象", path.display())),
        }
        normalize(&mut raw);
        Ok(Self { path: path.to_path_buf(), raw })
    }
    pub fn public(&self) -> Value { public_policy(&self.raw) }
    pub fn patterns(&self, key: &str) -> Vec<String> { self.raw[key].as_array().into_iter().flatten().map(s).collect() }
    /// `(denied, mention_only)` for a chat known only by name; an invalid rule fails closed (denied).
    pub fn name_access(&self, name: &str) -> (bool, bool) {
        let any = |key: &str| -> Option<bool> {
            for raw in self.patterns(key) {
                if let Some(p) = Pattern::compile(&raw).ok()? { if p.matches(name).ok()? { return Some(true); } }
            }
            Some(false)
        };
        let (Some(denied), Some(allowed)) = (any("deny_chats"), any("allow_chats")) else { return (true, false) };
        if !(denied || (!self.patterns("allow_chats").is_empty() && !allowed)) { return (false, false); }
        (true, any("mention_only_chats") == Some(true))
    }
}

/// Strictly validates a partial policy patch (whitelisted keys only) and merges it into the raw
/// policy document without materializing defaults. Errors are `(message, key)`.
pub fn merge_policy(current: &Value, patch: &Value) -> std::result::Result<Value, (String, String)> {
    let patch = patch.as_object().ok_or_else(|| ("policy 必须是对象".to_string(), String::new()))?;
    let mut out = if current.is_object() { current.clone() } else { json!({}) };
    for (k, v) in patch {
        let err = |msg: String| (msg, k.clone());
        match k.as_str() {
            "deny_chats" | "allow_chats" | "mention_only_chats" => {
                let items = v.as_array().filter(|a| a.iter().all(Value::is_string))
                    .ok_or_else(|| err(format!("{k} 必须是字符串数组")))?;
                let mut list = vec![];
                for (i, raw) in items.iter().enumerate() {
                    let item = s(raw).trim().to_string();
                    if item.is_empty() { continue; }
                    if item.chars().count() > 200 { return Err(err(format!("{k}[{i}] 过长（最多 200 字符）"))); }
                    if item.strip_prefix("re:").is_some_and(|r| r.trim().is_empty()) {
                        return Err(err(format!("{k}[{i}] re: 正则不能为空")));
                    }
                    Pattern::compile(&item).map_err(|e| err(format!("{k}[{i}] 正则无法编译: {}", e.code())))?;
                    if !list.contains(&item) { list.push(item); }
                }
                out[k] = json!(list);
            }
            "redaction_mode" => {
                if !REDACTION_MODES.contains(&s(v).as_str()) {
                    return Err(err("redaction_mode 必须是 none / standard / strict".into()));
                }
                out[k] = v.clone();
            }
            "ignore_official_accounts" | "ignore_filehelper" | "ignore_system_messages" => {
                if !v.is_boolean() { return Err(err(format!("{k} 必须是 true 或 false"))); }
                out[k] = v.clone();
            }
            _ => return Err(err(format!("不支持在此修改策略字段「{k}」"))),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_access_mirrors_deny_allow_and_mention_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("policy.json");
        util::write_json(&path, &json!({"deny_chats": ["noise", "boss"], "mention_only_chats": ["boss"], "redaction_mode": "LOUD"})).unwrap();
        let p = Policy::load(&path).unwrap();
        assert_eq!((p.raw["redaction_mode"].as_str(), p.raw["ignore_filehelper"].as_bool()), (Some("standard"), Some(false)));
        assert_eq!((p.name_access("noise group"), p.name_access("boss"), p.name_access("team")), ((true, false), (true, true), (false, false)));
        util::write_json(&path, &json!({"deny_chats": [], "allow_chats": ["team"]})).unwrap();
        let p = Policy::load(&path).unwrap();
        assert_eq!((p.name_access("team a"), p.name_access("other")), ((false, false), (true, false)));
        util::write_json(&path, &json!([])).unwrap();
        assert!(Policy::load(&path).is_err());
    }
}
