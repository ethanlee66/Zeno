//! WeChat privacy policy (deny / allow / mention-only lists, redaction level) shared by every
//! WeChat source. It lives in `config/wechat_policy.json`; [`migration`] moves it there from its former place.
pub mod migration;

use crate::base::{chat_pattern::Pattern, util::{self, Result, s}};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const REDACTION_MODES: [&str; 3] = ["none", "standard", "strict"];
const REDACT_STANDARD: &[(&str, &str)] = &[
    (r"(?i)(Bearer\s+)[A-Za-z0-9._\-]{16,}", "${1}[REDACTED_TOKEN]"),
    (r"\b(sk-[A-Za-z0-9]{16,}|ghp_[A-Za-z0-9]{20,}|glpat-[A-Za-z0-9\-_]{16,}|xox[baprs]-[A-Za-z0-9\-]{16,})\b", "[REDACTED_SECRET]"),
    (r"\b[0-9a-fA-F]{64}\b", "[REDACTED_HEX64]"),
    (r"(?i)([?&](?:token|key|secret|password|auth|sig|signature)=)[^&\s]+", "${1}[REDACTED]"),
    (r#"(?i)((?:登录密码|初始密码|密码|password|passwd)\*?\*?\s*[：:]\s*`?)([^\s`"']{6,})(`?)"#, "${1}[REDACTED_PASSWORD]${3}"),
    (r"(?<!\d)([1-9]\d{5})(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?!\d)", "${1}**********XXXX"),
    (r"(?<!\d)(\d{4})\d{8,11}(\d{4})(?!\d)", "${1}********${2}"),
    (r"(?<!\d)(1[3-9]\d)\d{4}(\d{4})(?!\d)", "${1}****${2}"),
    (r"\b([A-Za-z0-9._%+-])[A-Za-z0-9._%+-]*@([A-Za-z0-9.-]+\.[A-Za-z]{2,})\b", "${1}***@${2}"),
];
const REDACT_STRICT: &[(&str, &str)] = &[
    (r"\b(?:\d{1,3}\.){3}\d{1,3}\b", "[REDACTED_IP]"),
    (r"(?<!\d)\d{6,}(?!\d)", "[REDACTED_NUM]"),
];

const LIST_KEYS: [&str; 3] = ["deny_chats", "allow_chats", "mention_only_chats"];
const BOOL_KEYS: [&str; 3] = ["ignore_official_accounts", "ignore_filehelper", "ignore_system_messages"];
/// Policy keys the console may read and edit; everything else in the policy file stays private.
pub const POLICY_KEYS: [&str; 7] = [
    "deny_chats", "mention_only_chats", "allow_chats", "redaction_mode",
    "ignore_official_accounts", "ignore_filehelper", "ignore_system_messages",
];

/// Message id prefixes of WeChat sources. They do not tell the source apart: rows of a collector plugin have
/// `source: "plugin"`.
const ID_PREFIXES: [&str; 2] = ["wx3:", "wx4:"];
/// Whether a source id names a WeChat message.
pub fn is_wechat_id(id: &str) -> bool { ID_PREFIXES.iter().any(|p| id.starts_with(p)) }
pub fn is_filehelper(id: &str, name: &str) -> bool { id.eq_ignore_ascii_case("filehelper") || name.contains("文件传输助手") }

/// Masks credentials, id numbers, phone numbers and mail addresses (`standard`), plus IPs and long numbers (`strict`).
pub fn redact(text: &str, mode: &str) -> String {
    if mode == "none" || text.is_empty() { return text.into(); }
    let mut out = REDACT_STANDARD.iter().fold(text.to_string(), |acc, (p, r)| util::replace(p, &acc, r));
    if mode == "strict" { out = REDACT_STRICT.iter().fold(out, |acc, (p, r)| util::replace(p, &acc, r)); }
    out
}
/// The mode that masks more; an unknown one counts as the strictest.
pub fn stricter_mode<'a>(a: &'a str, b: &'a str) -> &'a str {
    let rank = |m: &str| REDACTION_MODES.iter().position(|x| *x == m).unwrap_or(REDACTION_MODES.len());
    if rank(a) >= rank(b) { a } else { b }
}
/// `(at_me, at_all)` judged from the message text alone; `names` are the owner's names and aliases.
pub fn text_mentions(text: &str, names: &[String]) -> (bool, bool) {
    let lowered = text.to_lowercase();
    let me = names.iter().filter(|n| !n.trim().is_empty()).any(|name| {
        ["@", "＠"].iter().any(|at| {
            let needle = format!("{at}{}", name.trim().to_lowercase());
            lowered.match_indices(&needle).any(|(i, _)| {
                lowered[i + needle.len()..].chars().next().is_none_or(|c| {
                    c.is_whitespace() || "\u{2005}\u{2006}\u{a0},，.。:：;；!！?？、)）]】".contains(c)
                })
            })
        })
    });
    (me, text.contains("@所有人") || text.contains("＠所有人"))
}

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
/// Where the policy file is, whether or not it is in effect yet. Whoever applies the policy asks [`policy_path`].
pub fn path(root: &Path) -> PathBuf { root.join("config/wechat_policy.json") }
/// The policy file to apply; a missing one means the defaults. An error while a policy from an older version still waits
/// for [`migration`]: reading on would apply the defaults instead of the owner's blocklist.
pub fn policy_path(root: &Path) -> Result<PathBuf> { migration::check(root).map(|_| path(root)) }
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
    /// The policy in effect for this data root ([`policy_path`]).
    pub fn of_root(root: &Path) -> Result<Self> { Self::load(&policy_path(root)?) }
    pub fn public(&self) -> Value { public_policy(&self.raw) }
    pub fn patterns(&self, key: &str) -> Vec<String> { self.raw[key].as_array().into_iter().flatten().map(s).collect() }
    /// The chat lists compiled once, for judging many chats.
    pub fn compile(&self) -> ChatRules { ChatRules::of(&self.raw) }
    /// This policy with an unsaved patch applied; errors are those of [`merge_policy`].
    pub fn with_patch(&self, patch: &Value) -> std::result::Result<Self, (String, String)> {
        let mut raw = merge_policy(&self.raw, patch)?;
        normalize(&mut raw);
        Ok(Self { path: self.path.clone(), raw })
    }
}

/// Compiled deny / allow / mention-only lists; `None` marks a list holding an invalid pattern.
pub struct ChatRules { deny: Option<Vec<Pattern>>, allow: Option<Vec<Pattern>>, mention_only: Option<Vec<Pattern>> }
impl ChatRules {
    /// Rules of a normalized policy document.
    pub fn of(policy: &Value) -> Self {
        let list = |key: &str| policy[key].as_array().into_iter().flatten().map(|p| Pattern::compile(&s(p)).ok()).collect::<Option<Vec<_>>>()
            .map(|l| l.into_iter().flatten().collect());
        Self { deny: list("deny_chats"), allow: list("allow_chats"), mention_only: list("mention_only_chats") }
    }
    /// `(denied, mention_only)` for a chat known under several names (display name, chat id); an invalid rule fails
    /// closed (denied).
    pub fn access(&self, names: &[&str]) -> (bool, bool) {
        let any = |list: &Option<Vec<Pattern>>| -> Option<bool> {
            for p in list.as_ref()? {
                for n in names.iter().filter(|n| !n.is_empty()) { if p.matches(n).ok()? { return Some(true); } }
            }
            Some(false)
        };
        let (Some(denied), Some(allowed)) = (any(&self.deny), any(&self.allow)) else { return (true, false) };
        if !(denied || (self.allow.as_ref().is_some_and(|l| !l.is_empty()) && !allowed)) { return (false, false); }
        (true, any(&self.mention_only) == Some(true))
    }
    pub fn invalid(&self) -> bool { self.deny.is_none() || self.allow.is_none() || self.mention_only.is_none() }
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

/// `(denied, mention_only)` of several verdicts together: mention-only needs every denying one to say so.
pub(crate) fn strictest(verdicts: &[(bool, bool)]) -> (bool, bool) {
    let denied = verdicts.iter().any(|(d, _)| *d);
    (denied, denied && verdicts.iter().all(|(d, m)| !d || *m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_masks_credentials_and_personal_numbers() {
        let text = "Bearer abcdefghijklmnop1234 sk-abcdefghijklmnop1234 https://example.test/?token=abcdef Password: `hunter1234` 13812345678 abc@example.com 127.0.0.1";
        let out = redact(text, "strict");
        for p in ["abcdefghijklmnop1234", "hunter1234", "13812345678", "abc@example.com", "127.0.0.1"] { assert!(!out.contains(p), "{out}"); }
        assert!(out.contains("[REDACTED_PASSWORD]") && redact(text, "none") == text);
    }

    #[test]
    fn name_access_mirrors_deny_allow_and_mention_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("policy.json");
        util::write_json(&path, &json!({"deny_chats": ["noise", "boss"], "mention_only_chats": ["boss"], "redaction_mode": "LOUD"})).unwrap();
        let p = Policy::load(&path).unwrap();
        assert_eq!((p.raw["redaction_mode"].as_str(), p.raw["ignore_filehelper"].as_bool()), (Some("standard"), Some(false)));
        let access = |name: &str| p.compile().access(&[name]);
        assert_eq!((access("noise group"), access("boss"), access("team")), ((true, false), (true, true), (false, false)));
        util::write_json(&path, &json!({"deny_chats": [], "allow_chats": ["team"]})).unwrap();
        let p = Policy::load(&path).unwrap();
        let access = |name: &str| p.compile().access(&[name]);
        assert_eq!((access("team a"), access("other")), ((false, false), (true, false)));
        util::write_json(&path, &json!([])).unwrap();
        assert!(Policy::load(&path).is_err());
    }
}
