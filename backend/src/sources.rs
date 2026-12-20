//! Per-domain collector configuration; credentials never appear in public collector summaries.
use crate::{config::{Domain, Domains}, util::{self, Result, s}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, sync::LazyLock};

pub const TYPES: [&str; 7] = ["feishu", "wecom", "gitlab", "cnb", "github", "dingtalk", "mail"];
/// Mail providers implemented today; `graph` / `local` are reserved for later phases.
pub const MAIL_PROVIDERS: [&str; 2] = ["imap", "ews"];
const MAIL_PROVIDERS_PLANNED: [&str; 2] = ["graph", "local"];
pub static SCHEMA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/collector-schema.json")).unwrap());
pub static WECHAT_SCHEMA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/wechat-schema.json")).unwrap());
pub fn labels() -> Value { json!({"feishu":"飞书","wecom":"企业微信","gitlab":"GitLab","cnb":"CNB","github":"GitHub","dingtalk":"钉钉","mail":"邮件"}) }

/// One logical collector. A `mail` section expands to one collector per account (`account` = its slug).
#[derive(Clone, Debug)]
pub struct Collector {
    pub domain: String, pub kind: String, pub config: Value,
    pub source_key: String, pub inbox: String, pub inbox_key: String,
    pub account: Option<String>,
}
impl Collector {
    pub fn enabled(&self) -> bool { self.config["enabled"] == true }
    /// Snapshot directory relative to the repo root: `<inbox>/<kind>` or `<inbox>/mail/<account>`.
    pub fn out_rel(&self) -> PathBuf {
        let base = Path::new(&self.inbox).join(&self.kind);
        match &self.account { Some(a) => base.join(a), None => base }
    }
    /// Human label: the collector type, plus the account label for mail.
    pub fn display(&self) -> String {
        let base = s(&labels()[&self.kind]);
        match &self.account {
            Some(a) => format!("{base}({})", Some(s(&self.config["label"])).filter(|l| !l.trim().is_empty()).unwrap_or_else(|| a.clone())),
            None => base,
        }
    }
}

/// Mail account ids are short slugs used in paths, source keys and seen namespaces.
pub fn valid_account_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Default Keychain service for a mail account's secret: `zeno-mail-<domain>-<account>`. The domain part is capped at
/// 20 chars so the name always passes `fast::is_valid_keychain_service` (≤ 64); the console derives the same name.
pub fn mail_keychain_service(domain: &str, account: &str) -> String {
    let dom: String = domain.trim().chars().take(20).collect();
    format!("zeno-mail-{}-{}", dom.trim_end_matches('-'), account.trim())
}

/// Canonical Keychain service name for single-secret domain collectors (`zeno-<domain ≤ 24>-<kind>-token|secret`).
pub fn collector_keychain_service(domain: &str, kind: &str) -> Option<String> {
    let dom: String = domain.trim().chars().take(24).collect();
    let dom = dom.trim_end_matches('-');
    if dom.is_empty() { return None; }
    Some(match kind {
        "github" => format!("zeno-{dom}-github-token"),
        "gitlab" => format!("zeno-{dom}-gitlab-token"),
        "cnb" => format!("zeno-{dom}-cnb-token"),
        "dingtalk" => format!("zeno-{dom}-dingtalk-secret"),
        "wecom" => format!("zeno-{dom}-wecom-secret"),
        _ => return None,
    })
}

/// Canonical environment variable fallback for single-secret domain collectors (`ZENO_<DOMAIN>_<KIND>_TOKEN|SECRET`).
pub fn collector_env_var(domain: &str, kind: &str) -> Option<String> {
    let dom: String = domain.trim().chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect();
    let dom = dom.trim_matches('_');
    if dom.is_empty() { return None; }
    Some(match kind {
        "github" => format!("ZENO_{dom}_GITHUB_TOKEN"),
        "gitlab" => format!("ZENO_{dom}_GITLAB_TOKEN"),
        "cnb" => format!("ZENO_{dom}_CNB_TOKEN"),
        "dingtalk" => format!("ZENO_{dom}_DINGTALK_SECRET"),
        "wecom" => format!("ZENO_{dom}_WECOM_SECRET"),
        _ => return None,
    })
}

/// Removes secret-like keys (`password`, `token`, …) from every mail account so a pasted password can never be
/// written to `sources.json`; returns the removed keys. Secrets live in the Keychain / environment only.
pub fn strip_mail_secrets(cfg: &mut Value) -> Vec<String> {
    let mut removed = vec![];
    for acct in cfg.get_mut("accounts").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(o) = acct.as_object_mut() {
            let keys: Vec<String> = o.keys().filter(|k| secret(k)).cloned().collect();
            for k in keys { o.remove(&k); if !removed.contains(&k) { removed.push(k); } }
        }
    }
    removed
}

/// Validates a `mail` section (`{enabled, accounts: [...]}`); `Err` is a human-readable message with the field path.
pub fn validate_mail(cfg: &Value) -> std::result::Result<(), (String, String)> {
    let Some(accounts) = cfg.get("accounts") else { return Ok(()) };
    let list = accounts.as_array().ok_or_else(|| ("`accounts` 必须是数组".to_string(), "accounts".to_string()))?;
    let section_on = cfg["enabled"] == true;
    let mut ids = HashSet::new();
    for (i, acct) in list.iter().enumerate() {
        let at = |k: &str| if k.is_empty() { format!("accounts[{i}]") } else { format!("accounts[{i}].{k}") };
        let o = acct.as_object().ok_or_else(|| ("邮箱账号必须是对象".to_string(), at("")))?;
        let id = s(&acct["id"]);
        if !valid_account_id(&id) { return Err((format!("账号 id「{id}」无效：仅限小写字母、数字、_、-，以字母或数字开头，最长 32 位"), at("id"))); }
        if !ids.insert(id.clone()) { return Err((format!("账号 id「{id}」重复"), at("id"))); }
        for (k, v) in o {
            let ok = match k.as_str() {
                "enabled" | "include_sent" => v.is_boolean(),
                "port" => v.as_u64().is_some_and(|n| (1..=65535).contains(&n)),
                "lookback_days_initial" => v.as_u64().is_some_and(|n| (1..=90).contains(&n)),
                "max_messages_per_sync" => v.as_u64().is_some_and(|n| (1..=1000).contains(&n)),
                "folders" | "self_aliases" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
                _ => v.is_string() || v.is_null(),
            };
            if !ok { return Err((format!("账号「{id}」字段 `{k}` 类型或取值无效"), at(k))); }
        }
        let provider = Some(s(&acct["provider"])).filter(|p| !p.is_empty()).unwrap_or_else(|| "imap".into());
        if !MAIL_PROVIDERS.contains(&provider.as_str()) {
            let why = if MAIL_PROVIDERS_PLANNED.contains(&provider.as_str()) { "尚未支持" } else { "未知" };
            return Err((format!("账号「{id}」的 provider「{provider}」{why}；当前可用：{}", MAIL_PROVIDERS.join(", ")), at("provider")));
        }
        let ews = provider == "ews";
        let auths: &[&str] = if ews { &["ntlm", "basic"] } else { &["password", "xoauth2"] };
        for (k, allowed) in [("tls", &["implicit", "starttls"][..]), ("auth", auths)] {
            let v = s(&acct[k]);
            if !v.is_empty() && !allowed.contains(&v.as_str()) { return Err((format!("账号「{id}」`{k}` 只能是 {}", allowed.join(" / ")), at(k))); }
        }
        let ews_url = s(&acct["ews_url"]);
        if !ews_url.trim().is_empty() {
            let ok = url::Url::parse(ews_url.trim()).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| !h.is_empty()) && u.username().is_empty() && u.password().is_none());
            if !ok { return Err((format!("账号「{id}」`ews_url` 必须是不含账号密码的 https:// 完整地址"), at("ews_url"))); }
        }
        if section_on && acct["enabled"] != false {
            // EWS derives `https://{host}/EWS/Exchange.asmx` when `ews_url` is empty.
            let need_host = !ews || ews_url.trim().is_empty();
            for k in ["host", "username"] {
                if (k == "username" || need_host) && s(&acct[k]).trim().is_empty() { return Err((format!("启用邮箱账号「{id}」时 `{k}` 必填"), at(k))); }
            }
            if s(&acct["keychain_service"]).trim().is_empty() && s(&acct["env_var"]).trim().is_empty() {
                return Err((format!("启用邮箱账号「{id}」时需填写 `keychain_service` 或 `env_var`"), at("keychain_service")));
            }
        }
    }
    Ok(())
}

/// Expands a validated mail section into per-account collector configs: `(account_id, config)`; a disabled section
/// or account yields `enabled: false`.
fn mail_accounts(cfg: &Value) -> Vec<(String, Value)> {
    let on = cfg["enabled"] == true;
    cfg["accounts"].as_array().into_iter().flatten().map(|a| {
        let mut c = a.clone();
        c["enabled"] = json!(on && a["enabled"] != false);
        (s(&a["id"]), c)
    }).collect()
}

pub fn sections(doc: &Value) -> Vec<(&str, &Value)> {
    doc["domains"].as_object().map(|o| o.iter().map(|(k, v)| (k.as_str(), v)).collect()).unwrap_or_default()
}

pub fn canonical(doc: &Value, reg: &Domains) -> Value {
    let mut found = Map::new();
    for (key, val) in sections(doc) {
        if let Some(dom) = reg.resolve(key).filter(|d| !found.contains_key(d)) && let Some(o) = val.as_object() {
            found.insert(dom, Value::Object(o.iter().filter(|(_, v)| v.is_object()).map(|(k, v)| (k.clone(), v.clone())).collect()));
        }
    }
    Value::Object(reg.domains.iter().filter_map(|d| found.remove(&d.id).map(|v| (d.id.clone(), v))).collect())
}

pub fn parse(doc: &Value, reg: &Domains, source: &str) -> Result<Vec<Collector>> {
    if !doc.is_object() { return Err(format!("{source}: top level must be an object")); }
    if doc.get("domains").is_some_and(|v| !v.is_object()) {
        return Err(format!("{source}: `domains` must be an object keyed by domain id or alias"));
    }
    let (mut owners, mut by_dom) = (HashMap::<String, String>::new(), HashMap::<String, Vec<Collector>>::new());
    for (key, section) in sections(doc) {
        let dom = reg.resolve(key).ok_or_else(|| format!(
            "{source}: domains.{key}: unknown domain '{key}'; valid: {} (or an alias)",
            reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>().join(", ")
        ))?;
        if let Some(prev) = owners.insert(dom.clone(), key.into()) {
            return Err(format!("{source}: domains.{key} and domains.{prev} both name domain '{dom}'"));
        }
        let sec = section.as_object().ok_or_else(|| format!("{source}: domains.{key} must be an object of collectors"))?;
        let d = reg.domains.iter().find(|d| d.id == dom).unwrap();
        let mut cols = vec![];
        for (kind, cfg) in sec {
            let pfx = format!("{source}: domains.{key}.{kind}");
            if !TYPES.contains(&kind.as_str()) { return Err(format!("{pfx}: unknown collector type; valid: {}", TYPES.join(", "))); }
            if !cfg.is_object() { return Err(format!("{pfx} must be an object")); }
            if cfg.get("enabled").is_some_and(|v| !v.is_boolean()) { return Err(format!("{pfx}: `enabled` must be true or false")); }
            if cfg["enabled"] == true {
                if let Some(f) = match kind.as_str() { "feishu" => Some("profile"), "gitlab" => Some("base_url"), "dingtalk" => Some("client_id"), _ => None } {
                    if cfg[f].as_str().is_none_or(|s| s.trim().is_empty()) { return Err(format!("{pfx}: `{f}` is required when enabled")); }
                }
                if kind == "wecom" && cfg["stream_enabled"] == true && cfg["bot_id"].as_str().is_none_or(|s| s.trim().is_empty()) {
                    return Err(format!("{pfx}: `bot_id` is required when `stream_enabled` is true"));
                }
            }
            if kind == "wecom" {
                let ws_url = s(&cfg["ws_url"]);
                let ws_url = ws_url.trim();
                if !ws_url.is_empty() {
                    let ok = url::Url::parse(ws_url).is_ok_and(|u| {
                        let loopback = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "::1"));
                        (u.scheme() == "wss" || (u.scheme() == "ws" && loopback))
                            && u.host_str().is_some_and(|h| !h.is_empty())
                            && u.username().is_empty()
                            && u.password().is_none()
                    });
                    if !ok { return Err(format!("{pfx}.ws_url: must be a wss:// URL without embedded credentials")); }
                }
            }
            if kind == "mail" {
                validate_mail(cfg).map_err(|(msg, field)| format!("{pfx}.{field}: {msg}"))?;
                for (acct, config) in mail_accounts(cfg) {
                    cols.push(Collector {
                        domain: dom.clone(), kind: kind.clone(), config, source_key: format!("{}_mail_{acct}", d.inbox_key),
                        inbox: d.inbox.clone(), inbox_key: d.inbox_key.clone(), account: Some(acct),
                    });
                }
                continue;
            }
            cols.push(Collector {
                domain: dom.clone(), kind: kind.clone(), config: cfg.clone(),
                source_key: format!("{}_{kind}", d.inbox_key), inbox: d.inbox.clone(), inbox_key: d.inbox_key.clone(), account: None,
            });
        }
        by_dom.insert(dom, cols);
    }
    let (mut keys, mut dups, mut out) = (HashSet::new(), vec![], vec![]);
    for d in &reg.domains {
        for col in by_dom.remove(&d.id).unwrap_or_default() {
            if !keys.insert(col.source_key.clone()) && !dups.contains(&col.source_key) { dups.push(col.source_key.clone()); }
            out.push(col);
        }
    }
    if !dups.is_empty() {
        dups.sort();
        return Err(format!("{source}: source keys collide ({}); give domains distinct inbox_dir basenames", dups.join(", ")));
    }
    Ok(out)
}

pub fn load(root: &Path, reg: &Domains) -> Result<(Value, Vec<Collector>)> {
    let path = root.join("config/sources.json");
    let bytes = util::read(&path)?;
    let doc = if bytes.is_empty() { json!({}) } else { serde_json::from_slice(&bytes).map_err(|_| format!("{}: cannot read JSON", path.display()))? };
    let cols = parse(&doc, reg, &path.to_string_lossy())?;
    Ok((doc, cols))
}

pub fn public_domains(root: &Path, reg: &Domains) -> Value {
    let (cols, err) = match load(root, reg) { Ok((_, c)) => (c, None), Err(e) => (vec![], Some(e)) };
    let domains: Vec<_> = reg.domains.iter().map(|d| {
        let mut p = serde_json::to_value(d).unwrap();
        p.as_object_mut().unwrap().remove("inbox_dir");
        p["collectors"] = json!(cols.iter().filter(|c| c.domain == d.id && c.enabled())
            .map(|c| json!({"type": c.kind, "source_key": c.source_key, "account": c.account, "label": c.display()})).collect::<Vec<_>>());
        p
    }).collect();
    let mut val = json!({"ok": true, "domains": domains, "default": reg.default_domain().id, "collector_labels": labels()});
    if let Some(e) = err { val["sources_error"] = json!(e); }
    val
}

pub fn secret(key: &str) -> bool { util::is_match(r"(?i)token|secret|password|cookie", key) }
pub fn mask(value: &Value) -> Value {
    match value {
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), if secret(k) && !v.is_null() && v != "" { json!("••••") } else { mask(v) })).collect()),
        Value::Array(a) => Value::Array(a.iter().map(mask).collect()),
        _ => value.clone(),
    }
}

pub fn spellings(domain: &Domain) -> Vec<String> {
    let mut out = vec![domain.id.clone()];
    for v in domain.aliases.iter().chain([&domain.brief_tag, &domain.short_label, &domain.label]) {
        if !v.is_empty() && !out.contains(v) { out.push(v.clone()); }
    }
    out
}

pub fn choices(reg: &Domains) -> String {
    let mut parts: Vec<_> = reg.domains.iter().map(|d| d.aliases.first().map_or_else(|| d.id.clone(), |a| format!("{}/{a}", d.id))).collect();
    if parts.len() < 2 { return parts.join(""); }
    let last = parts.pop().unwrap();
    format!("{} 或 {last}", parts.join("、"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_metadata_excludes_credentials_and_duplicates_are_rejected() {
        let reg = Domains::parse(&json!({"domains":[{"id":"work","aliases":["job"],"is_default":true}]})).unwrap();
        let doc = json!({"domains":{"job":{"feishu":{"enabled":true,"profile":"private","token":"secret"}}}});
        let cols = parse(&doc, &reg, "test").unwrap();
        assert_eq!((cols[0].source_key.as_str(), cols[0].domain.as_str()), ("work_feishu", "work"));
        assert_eq!(mask(&doc)["domains"]["job"]["feishu"]["token"], "••••");
        assert!(parse(&json!({"domains":{"work":{},"job":{}}}), &reg, "test").is_err());
        assert!(parse(&json!({"domains":{"unknown":{}}}), &reg, "test").is_err());
    }

    #[test]
    fn example_templates_parse_including_the_mail_account() {
        let reg = Domains::parse(&serde_json::from_str(include_str!("../../config/domains.example.json")).unwrap()).unwrap();
        let cols = parse(&serde_json::from_str(include_str!("../../config/sources.example.json")).unwrap(), &reg, "example").unwrap();
        let mail = cols.iter().find(|c| c.kind == "mail").unwrap();
        assert_eq!((mail.source_key.as_str(), mail.enabled()), ("work_mail_main", false));
        assert!(cols.iter().all(|c| !c.enabled()), "a fresh copy of the example must not enable any collector");
        let mut on: Value = serde_json::from_str(include_str!("../../config/sources.example.json")).unwrap();
        on["domains"]["work"]["mail"]["enabled"] = json!(true);
        on["domains"]["work"]["mail"]["accounts"][0]["enabled"] = json!(true);
        assert!(parse(&on, &reg, "example").unwrap().iter().any(|c| c.kind == "mail" && c.enabled()));
    }

    fn acct(id: &str) -> Value {
        json!({"id": id, "label": "Work", "provider": "imap", "host": "imap.example.com", "port": 993, "tls": "implicit",
               "username": "you@example.com", "keychain_service": "zeno-mail-test", "auth": "password"})
    }

    #[test]
    fn mail_expands_per_account_and_validates_object_list() {
        let reg = Domains::parse(&json!({"domains":[{"id":"work","is_default":true}]})).unwrap();
        let doc = json!({"domains":{"work":{"mail":{"enabled": true, "accounts": [acct("main"), {"id": "old", "enabled": false}]}}}});
        let cols = parse(&doc, &reg, "test").unwrap();
        assert_eq!(cols.iter().map(|c| (c.source_key.as_str(), c.enabled())).collect::<Vec<_>>(), [("work_mail_main", true), ("work_mail_old", false)]);
        assert_eq!(cols[0].out_rel(), Path::new("inbox/work/mail/main"));
        assert_eq!(cols[0].display(), "邮件(Work)");
        let bad = |accounts: Value| parse(&json!({"domains":{"work":{"mail":{"enabled": true, "accounts": accounts}}}}), &reg, "test").unwrap_err();
        assert!(bad(json!([acct("main"), acct("main")])).contains("重复"));
        for id in ["Main", "-x", "a b", "", &"x".repeat(33)] { assert!(bad(json!([acct(id)])).contains("无效"), "{id}"); }
        assert!(bad(json!([{"id": "g1", "provider": "graph"}])).contains("尚未支持"));
        // EWS: `ews_url` (https) or `host`; auth is ntlm / basic.
        let ews = |extra: Value| { let mut a = json!({"id": "ex", "provider": "ews", "username": "EXAMPLE\\jdoe", "env_var": "X"}); crate::sync::merge_obj(&mut a, extra); a };
        let ok = |a: Value| parse(&json!({"domains":{"work":{"mail":{"enabled": true, "accounts": [a]}}}}), &reg, "test");
        assert!(ok(ews(json!({"ews_url": "https://mail.example.com/EWS/Exchange.asmx"}))).is_ok());
        assert!(ok(ews(json!({"host": "mail.example.com", "auth": "basic"}))).is_ok());
        assert!(bad(json!([ews(json!({}))])).contains("host"));
        assert!(bad(json!([ews(json!({"ews_url": "http://mail.example.com/EWS/Exchange.asmx"}))])).contains("ews_url"));
        assert!(bad(json!([ews(json!({"host": "h", "auth": "password"}))])).contains("ntlm"));
        let mut a = acct("m"); a["auth"] = json!("ntlm");
        assert!(bad(json!([a])).contains("xoauth2"));
        assert!(bad(json!([{"id": "m", "provider": "imap"}])).contains("host"));
        assert!(bad(json!([{"id": "m", "host": "h", "username": "u"}])).contains("keychain_service"));
        let mut a = acct("m"); a["tls"] = json!("none");
        assert!(bad(json!([a])).contains("tls"));
        let mut a = acct("m"); a["port"] = json!("993");
        assert!(bad(json!([a])).contains("port"));
        assert!(bad(json!({"id": "m"})).contains("数组"));
        // A disabled section only checks shape, not required connection fields.
        assert!(parse(&json!({"domains":{"work":{"mail":{"enabled": false, "accounts": [{"id": "draft"}]}}}}), &reg, "test").is_ok());
    }

    #[test]
    fn mail_keychain_service_is_derived_and_always_valid() {
        assert_eq!(mail_keychain_service("work", "main"), "zeno-mail-work-main");
        let long = mail_keychain_service(&format!("a{}", "-b".repeat(20)), &"x".repeat(32));
        assert!(crate::brain::fast::is_valid_keychain_service(&long) && long.len() <= 64, "{long}");
        assert!(!long.contains("--"), "{long}");
        for kind in ["github", "gitlab", "cnb", "dingtalk", "wecom"] {
            let svc = collector_keychain_service(&format!("a{}", "-b".repeat(20)), kind).unwrap();
            assert!(crate::brain::fast::is_valid_keychain_service(&svc) && svc.len() <= 64, "{svc}");
        }
        assert_eq!(collector_env_var("my-work", "gitlab").as_deref(), Some("ZENO_MY_WORK_GITLAB_TOKEN"));
    }

    #[test]
    fn strip_mail_secrets_removes_password_like_keys_only() {
        let mut cfg = json!({"enabled": true, "accounts": [
            {"id": "a", "password": "p", "keychain_service": "zeno-mail-w-a", "env_var": "X"},
            {"id": "b", "access_token": "t", "auth": "xoauth2"},
        ]});
        assert_eq!(strip_mail_secrets(&mut cfg), ["password", "access_token"]);
        assert_eq!(cfg["accounts"][0], json!({"id": "a", "keychain_service": "zeno-mail-w-a", "env_var": "X"}));
        assert_eq!(cfg["accounts"][1], json!({"id": "b", "auth": "xoauth2"}));
    }
}
