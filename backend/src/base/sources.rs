//! Per-domain collector configuration; credentials never appear in public collector summaries.
use crate::base::{config::{Domain, Domains}, locale::Locale, util::{self, Result, arr, s}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, sync::LazyLock};

pub const TYPES: [&str; 8] = ["feishu", "wecom", "github", "cnb", "gitlab", "dingtalk", "mail", "slack"];
/// Mail providers implemented today; `graph` / `local` are reserved for later phases.
pub const MAIL_PROVIDERS: [&str; 2] = ["imap", "ews"];
const MAIL_PROVIDERS_PLANNED: [&str; 2] = ["graph", "local"];
pub static SCHEMA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../../assets/collector-schema.json")).unwrap());
pub static WECHAT_SCHEMA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../../assets/wechat-schema.json")).unwrap());
pub fn labels() -> Value { labels_for(Locale::ZhCn) }
/// Collector type labels in `locale` (the defaults a new or migrated connection is labelled with).
pub fn labels_for(locale: Locale) -> Value {
    match locale {
        Locale::ZhCn => json!({"feishu":"飞书","wecom":"企业微信","gitlab":"GitLab","cnb":"CNB","github":"GitHub","dingtalk":"钉钉","mail":"邮件","slack":"Slack"}),
        Locale::En => json!({"feishu":"Feishu","wecom":"WeCom","gitlab":"GitLab","cnb":"CNB","github":"GitHub","dingtalk":"DingTalk","mail":"Mail","slack":"Slack"}),
    }
}
/// Default label of `kind` in `locale`.
pub fn default_label(kind: &str, locale: Locale) -> String { s(&labels_for(locale)[kind]) }
/// `true` when `label` is the default label of `kind` in any locale (i.e. not a custom name).
pub fn is_default_label(kind: &str, label: &str) -> bool {
    [Locale::ZhCn, Locale::En].iter().any(|l| default_label(kind, *l) == label.trim())
}

/// Kinds that may have extra (non-primary) connections in one workspace; feishu / wecom / mail stay one per workspace.
pub const MULTI_INSTANCE: [&str; 5] = ["github", "gitlab", "cnb", "dingtalk", "slack"];

/// One configured source connection (sources.json `connections[]`).
/// `primary` connections keep the pre-connection paths, source keys and credential names; extras (multi-instance
/// kinds only) are namespaced by their id. Mail is one connection per workspace carrying `accounts[]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub id: String, pub kind: String, pub label: String, pub enabled: bool,
    /// Canonical domain id.
    pub workspace: String,
    pub primary: bool,
    /// Collector settings as collectors read them: the stored `config` with `enabled` re-injected.
    pub config: Value,
}

/// One logical collector. A `mail` section expands to one collector per account (`account` = its slug).
#[derive(Clone, Debug)]
pub struct Collector {
    pub domain: String, pub kind: String, pub config: Value,
    pub source_key: String, pub inbox: String, pub inbox_key: String,
    pub account: Option<String>,
    /// Owning connection id; `primary == false` marks an extra instance (`<inbox>/<kind>/<connection>`).
    pub connection: String, pub primary: bool,
    /// The connection's label (shown for extra instances).
    pub label: String,
}
impl Collector {
    pub fn enabled(&self) -> bool { self.config["enabled"] == true }
    /// Snapshot directory relative to the repo root: `<inbox>/<kind>`, `<inbox>/mail/<account>`, or
    /// `<inbox>/<kind>/<connection>` for an extra instance.
    pub fn out_rel(&self) -> PathBuf {
        let base = Path::new(&self.inbox).join(&self.kind);
        match &self.account {
            Some(a) => base.join(a),
            None if self.primary => base,
            None => base.join(&self.connection),
        }
    }
    /// Per-domain key that stays unique across instances: `kind`, `mail:<account>`, or `kind:<connection>`.
    pub fn instance_key(&self) -> String {
        match &self.account {
            Some(a) => format!("{}:{a}", self.kind),
            None if self.primary => self.kind.clone(),
            None => format!("{}:{}", self.kind, self.connection),
        }
    }
    /// Keychain service the console / setup tools default to for this collector's secret.
    pub fn default_keychain_service(&self) -> Option<String> {
        match &self.account {
            Some(a) => Some(mail_keychain_service(&self.domain, a)),
            None => default_credentials(&self.domain, &self.kind, &self.connection, self.primary).0,
        }
    }
    /// Environment variable fallback the console / setup tools default to (none for mail).
    pub fn default_env_var(&self) -> Option<String> {
        match &self.account {
            Some(_) => None,
            None => default_credentials(&self.domain, &self.kind, &self.connection, self.primary).1,
        }
    }
    /// Human label: the collector type, plus the account label for mail or the connection label (else id) for an
    /// extra instance.
    pub fn display(&self) -> String {
        let base = s(&labels()[&self.kind]);
        match &self.account {
            Some(a) => format!("{base}({})", Some(s(&self.config["label"])).filter(|l| !l.trim().is_empty()).unwrap_or_else(|| a.clone())),
            None if self.primary => base,
            None => format!("{base}({})", Some(self.label.trim()).filter(|l| !l.is_empty() && !is_default_label(&self.kind, l)).unwrap_or(&self.connection)),
        }
    }
}

/// Connection ids: lowercase letters, digits and `-`, starting and ending with a letter or digit (so the env var and
/// Keychain forms stay injective: `gh-` would share `gh`'s names), ≤ 48 chars.
pub fn valid_connection_id(id: &str) -> bool {
    let edge = |b: Option<u8>| b.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    (1..=48).contains(&id.len()) && edge(id.bytes().next()) && edge(id.bytes().last())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Channel words `zeno-sync --only` (`sync::resolve_only`) resolves before connection ids.
pub const SYNC_KEYWORDS: [&str; 6] = ["all", "wechat", "feishu", "wecom", "mail", "slack"];

/// What a connection id would be shadowed by in `zeno-sync --only`, which resolves keywords and workspaces first.
#[derive(Debug, PartialEq)]
pub enum IdClash { Keyword, Workspace(String) }

/// `Some` when `id` equals a sync keyword or resolves to a workspace (its id, an alias or a label): such a connection
/// could never be synced alone.
pub fn connection_id_clash(id: &str, reg: &Domains) -> Option<IdClash> {
    let key = id.trim().to_lowercase();
    if SYNC_KEYWORDS.contains(&key.as_str()) { return Some(IdClash::Keyword); }
    reg.resolve(&key).map(IdClash::Workspace)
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
        "slack" => format!("zeno-{dom}-slack-token"),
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
        "slack" => format!("ZENO_{dom}_SLACK_TOKEN"),
        _ => return None,
    })
}

/// Keychain service for an extra connection: `zeno-<domain ≤ 24>-<kind>-<connection>-token|secret`. An id that does
/// not fit the 64-char limit is cut and suffixed with a short hash of the full id, so two long ids never share a name.
pub fn extra_keychain_service(domain: &str, kind: &str, connection: &str) -> Option<String> {
    let base = collector_keychain_service(domain, kind)?;
    let suffix = if base.ends_with("-secret") { "-secret" } else { "-token" };
    let head = &base[..base.len() - suffix.len()];
    let conn = connection.trim();
    let budget = 64 - head.len() - 1 - suffix.len();
    let part = if conn.len() <= budget { conn.to_string() } else {
        let cut: String = conn.chars().take(budget - 7).collect();
        format!("{}-{}", cut.trim_end_matches('-'), util::sha256(conn, 6))
    };
    Some(format!("{head}-{}{suffix}", part.trim_matches('-')))
}

/// Environment variable fallback for an extra connection: `ZENO_<DOMAIN>_<KIND>_<CONNECTION>_TOKEN|SECRET`.
pub fn extra_env_var(domain: &str, kind: &str, connection: &str) -> Option<String> {
    let base = collector_env_var(domain, kind)?;
    let suffix = if base.ends_with("_SECRET") { "_SECRET" } else { "_TOKEN" };
    let conn: String = connection.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    let conn = conn.trim_matches('_');
    if conn.is_empty() { return None; }
    Some(format!("{}_{conn}{suffix}", &base[..base.len() - suffix.len()]))
}

/// Default (Keychain service, env var) names of a non-mail connection: the pre-connection names for a primary, names
/// carrying the connection id for an extra. They depend on the workspace, so a moved connection pins its old ones.
pub fn default_credentials(workspace: &str, kind: &str, id: &str, primary: bool) -> (Option<String>, Option<String>) {
    if primary { (collector_keychain_service(workspace, kind), collector_env_var(workspace, kind)) }
    else { (extra_keychain_service(workspace, kind, id), extra_env_var(workspace, kind, id)) }
}

/// `true` when `cfg` names neither a Keychain service nor an env var (so the default names apply).
pub fn no_explicit_credential(cfg: &Value) -> bool {
    s(&cfg["keychain_service"]).trim().is_empty() && s(&cfg["env_var"]).trim().is_empty()
}

/// Keeps the stored credential of `prev` resolving after it becomes `next` (moved to another workspace, or primary ↔
/// extra): when `next` names no credential and its default names differ from what `prev` resolved to (`prev`'s
/// explicit names, else its old defaults), those are written into `next.config` (per mail account the same, by
/// account id). Explicit names are never touched. A connection that neither moved nor changed primary ↔ extra is left
/// as submitted (clearing an explicit name is allowed).
pub fn pin_default_credentials(prev: &Connection, next: &mut Connection) {
    if next.kind == "mail" {
        if prev.workspace == next.workspace { return; }
        let old_accts = prev.config["accounts"].as_array().cloned().unwrap_or_default();
        for acct in next.config.get_mut("accounts").and_then(Value::as_array_mut).into_iter().flatten() {
            let id = s(&acct["id"]);
            let Some(old) = old_accts.iter().find(|a| s(&a["id"]) == id) else { continue };
            if !no_explicit_credential(acct) { continue; }
            for k in ["keychain_service", "env_var"] {
                if !s(&old[k]).trim().is_empty() { acct[k] = old[k].clone(); }
            }
            if no_explicit_credential(acct) { acct["keychain_service"] = json!(mail_keychain_service(&prev.workspace, &id)); }
        }
        return;
    }
    // Not moved and still primary / extra: the default names are unchanged, and every client (console, chat setup
    // tools) submits the full config, so names missing from `next` were cleared on purpose and stay cleared.
    if prev.workspace == next.workspace && prev.primary == next.primary && prev.id == next.id { return; }
    if !no_explicit_credential(&next.config) || !next.config.is_object() { return; }
    // `prev` may carry explicit names of its own (then those are what resolved before), else its old defaults.
    let (old_svc, old_env) = if no_explicit_credential(&prev.config) {
        default_credentials(&prev.workspace, &prev.kind, &prev.id, prev.primary)
    } else {
        let name = |k: &str| Some(s(&prev.config[k]).trim().to_string()).filter(|v| !v.is_empty());
        (name("keychain_service"), name("env_var"))
    };
    if (old_svc.clone(), old_env.clone()) == default_credentials(&next.workspace, &next.kind, &next.id, next.primary) { return; }
    if let Some(v) = old_svc { next.config["keychain_service"] = json!(v); }
    if let Some(v) = old_env { next.config["env_var"] = json!(v); }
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

/// Identities a Feishu realtime stream can be consumed as (`auto` when unset).
pub const STREAM_AS: [&str; 3] = ["bot", "user", "auto"];

/// Lark event keys (`im.message.receive_v1`); the pattern shown in the collector schema.
pub fn valid_event_key(key: &str) -> bool { util::is_match(r"^[a-z][a-z0-9_.]{2,99}\z", key) }

/// Realtime streams of a Feishu connection's `config` (`streams[]`), as written.
pub fn feishu_streams(cfg: &Value) -> &[Value] { cfg["streams"].as_array().map(Vec::as_slice).unwrap_or(&[]) }

/// Validates the `streams` list of a `feishu` connection; `Err` is a human-readable message with the field path.
pub fn validate_streams(cfg: &Value) -> std::result::Result<(), (String, String)> {
    let Some(streams) = cfg.get("streams").filter(|v| !v.is_null()) else { return Ok(()) };
    let list = streams.as_array().ok_or_else(|| ("`streams` 必须是数组".to_string(), "streams".to_string()))?;
    let mut keys = HashSet::new();
    for (i, st) in list.iter().enumerate() {
        let at = |k: &str| format!("streams[{i}].{k}");
        if !st.is_object() { return Err(("实时事件必须是对象".into(), format!("streams[{i}]"))); }
        let key = st["event_key"].as_str().unwrap_or("");
        if !valid_event_key(key) { return Err((format!("事件类型「{key}」无效：以小写字母开头，仅限小写字母、数字、_ 和 .，3–100 位"), at("event_key"))); }
        if !keys.insert(key) { return Err((format!("事件类型「{key}」重复"), at("event_key"))); }
        if !st["as"].is_null() && !st["as"].as_str().is_some_and(|v| STREAM_AS.contains(&v)) { return Err((format!("事件「{key}」的 `as` 只能是 {}", STREAM_AS.join(" / ")), at("as"))); }
        if !st["enabled"].is_null() && !st["enabled"].is_boolean() { return Err((format!("事件「{key}」的 `enabled` 必须是 true 或 false"), at("enabled"))); }
        if !st["note"].is_null() && !st["note"].is_string() { return Err((format!("事件「{key}」的 `note` 必须是字符串"), at("note"))); }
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

/// sources.json still in the pre-connection layout (a top-level `domains` map, possibly next to `connections`). No
/// reader interprets it: every loader fails with this message (in `locale`) until `sources_migration` rewrote the
/// file, so a save can never mistake it for "no connections" and wipe it.
pub fn reject_legacy(doc: &Value, source: &str, locale: Locale) -> Result<()> {
    if doc.get("domains").is_none() { return Ok(()); }
    Err(crate::base::i18n::tr(locale, "sources.err.legacy", &[("source", source)]))
}

/// One collector entry exactly as written, before registry resolution. Never fails, so raw readers and lenient
/// views (console, setup tools) keep working on a document `parse` rejects.
#[derive(Clone, Debug)]
pub struct RawEntry<'a> {
    /// `workspace` as written (`""` = omitted, i.e. the default domain).
    pub workspace: &'a str,
    /// `kind` as written; may be unknown.
    pub kind: &'a str,
    pub id: &'a str,
    pub primary: bool,
    /// Collector settings as collectors read them (`config` plus `enabled`).
    pub config: Value,
}

fn v2_config(c: &Value) -> Value {
    let mut cfg = if c["config"].is_object() { c["config"].clone() } else { json!({}) };
    cfg["enabled"] = json!(c["enabled"] == true);
    cfg
}

/// Every `connections[]` entry, in file order (a document in the old layout yields none).
pub fn raw_entries(doc: &Value) -> Vec<RawEntry<'_>> {
    doc["connections"].as_array().into_iter().flatten().filter(|c| c.is_object()).map(|c| RawEntry {
        workspace: c["workspace"].as_str().unwrap_or("").trim(), kind: c["kind"].as_str().unwrap_or(""),
        id: c["id"].as_str().unwrap_or(""), primary: c["primary"] != false, config: v2_config(c),
    }).collect()
}

/// Domain spellings the document references, as written (non-empty `workspace` values).
pub fn workspace_keys(doc: &Value) -> Vec<&str> {
    let mut out = vec![];
    for e in raw_entries(doc) { if !e.workspace.is_empty() && !out.contains(&e.workspace) { out.push(e.workspace); } }
    out
}

fn domain_ids(reg: &Domains) -> String { reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>().join(", ") }

/// Per-kind settings checks; `pfx` names the entry in messages.
fn validate_collector(pfx: &str, kind: &str, cfg: &Value) -> Result<()> {
    if !cfg.is_object() { return Err(format!("{pfx} must be an object")); }
    if cfg.get("enabled").is_some_and(|v| !v.is_boolean()) { return Err(format!("{pfx}: `enabled` must be true or false")); }
    if cfg["enabled"] == true {
        if let Some(f) = match kind { "feishu" => Some("profile"), "gitlab" => Some("base_url"), "dingtalk" => Some("client_id"), _ => None } {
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
    if kind == "slack" {
        let base = s(&cfg["api_base"]);
        let base = base.trim();
        // The user token is sent there.
        let ok = base.is_empty() || url::Url::parse(base).is_ok_and(|u| {
            let loopback = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "::1"));
            (u.scheme() == "https" || (u.scheme() == "http" && loopback)) && u.username().is_empty() && u.password().is_none()
        });
        if !ok { return Err(format!("{pfx}.api_base: must be an https:// URL without embedded credentials")); }
    }
    if kind == "mail" { validate_mail(cfg).map_err(|(msg, field)| format!("{pfx}.{field}: {msg}"))?; }
    if kind == "feishu" { validate_streams(cfg).map_err(|(msg, field)| format!("{pfx}.{field}: {msg}"))?; }
    Ok(())
}

/// The one strict loader: the `connections` list is validated as written (`primary` defaults to true and is never
/// re-assigned; an unknown `workspace` is an error, an omitted one means the default domain). A document without
/// `connections` has none; one still in the old `domains` layout is an error ([`reject_legacy`]).
pub fn connections(doc: &Value, reg: &Domains, source: &str) -> Result<Vec<Connection>> {
    if !doc.is_object() { return Err(format!("{source}: top level must be an object")); }
    // Root-aware callers ([`read_doc`], the console API) already refused it in the root's language.
    reject_legacy(doc, source, Locale::ZhCn)?;
    if doc.get("version").is_some_and(|v| v != 2) { return Err(format!("{source}: `version` must be 2")); }
    if doc.get("connections").is_none() { return Ok(vec![]); }
    let list = doc["connections"].as_array().ok_or_else(|| format!("{source}: `connections` must be an array"))?;
    let (mut ids, mut primaries, mut out) = (HashSet::new(), HashMap::<(String, String), String>::new(), vec![]);
    for (i, c) in list.iter().enumerate() {
        let at = format!("{source}: connections[{i}]");
        let o = c.as_object().ok_or_else(|| format!("{at} must be an object"))?;
        let id = c["id"].as_str().unwrap_or("");
        if !valid_connection_id(id) {
            return Err(format!("{at}.id: invalid connection id '{id}'; use lowercase letters, digits and '-', starting and ending with a letter or digit, at most 48 chars"));
        }
        match connection_id_clash(id, reg) {
            Some(IdClash::Keyword) => return Err(format!("{at}.id: connection id '{id}' is a sync keyword, so `zeno-sync --only {id}` cannot select this connection; rename it")),
            Some(IdClash::Workspace(ws)) => return Err(format!("{at}.id: connection id '{id}' names workspace '{ws}' (id, alias or label), so `zeno-sync --only {id}` would sync the whole workspace; rename the connection")),
            None => {}
        }
        if !ids.insert(id.to_string()) { return Err(format!("{at}.id: duplicate connection id '{id}'")); }
        let kind = s(&c["kind"]);
        if !TYPES.contains(&kind.as_str()) { return Err(format!("{at}.kind: unknown collector type '{kind}'; valid: {}", TYPES.join(", "))); }
        let workspace = match c.get("workspace") {
            None | Some(Value::Null) => reg.default_domain().id.clone(),
            Some(Value::String(w)) if w.trim().is_empty() => reg.default_domain().id.clone(),
            Some(Value::String(w)) => reg.resolve(w).ok_or_else(|| format!("{at}.workspace: unknown workspace '{w}'; valid: {} (or an alias)", domain_ids(reg)))?,
            Some(_) => return Err(format!("{at}.workspace must be a string")),
        };
        for k in ["enabled", "primary"] {
            if o.get(k).is_some_and(|v| !v.is_boolean()) { return Err(format!("{at}.{k} must be true or false")); }
        }
        if o.get("label").is_some_and(|v| !v.is_string() && !v.is_null()) { return Err(format!("{at}.label must be a string")); }
        if o.get("config").is_some_and(|v| !v.is_object() && !v.is_null()) { return Err(format!("{at}.config must be an object")); }
        let primary = c["primary"] != false;
        let not_supported = || if kind == "mail" {
            format!("{at}: workspace '{workspace}' already has a mail connection; add more mailboxes to its `accounts`")
        } else {
            format!("{at}: a second {kind} connection in workspace '{workspace}' is not supported yet")
        };
        if !primary && !MULTI_INSTANCE.contains(&kind.as_str()) { return Err(not_supported()); }
        if primary && let Some(prev) = primaries.insert((workspace.clone(), kind.clone()), id.to_string()) {
            if !MULTI_INSTANCE.contains(&kind.as_str()) { return Err(not_supported()); }
            return Err(format!("{at}: connections '{prev}' and '{id}' are both the primary {kind} connection of workspace '{workspace}'; mark the extra one `\"primary\": false`"));
        }
        let config = v2_config(c);
        validate_collector(&format!("{at}.config"), &kind, &config)?;
        let label = Some(s(&c["label"])).filter(|l| !l.trim().is_empty()).unwrap_or_else(|| s(&labels()[&kind]));
        out.push(Connection { id: id.into(), kind, label, enabled: c["enabled"] == true, workspace, primary, config });
    }
    Ok(out)
}

fn expand(c: &Connection, d: &Domain) -> Vec<Collector> {
    let col = |config: Value, source_key: String, account: Option<String>| Collector {
        domain: d.id.clone(), kind: c.kind.clone(), config, source_key, inbox: d.inbox.clone(), inbox_key: d.inbox_key.clone(),
        account, connection: c.id.clone(), primary: c.primary, label: c.label.clone(),
    };
    if c.kind == "mail" {
        return mail_accounts(&c.config).into_iter().map(|(acct, config)| col(config, format!("{}_mail_{acct}", d.inbox_key), Some(acct))).collect();
    }
    let key = if c.primary { format!("{}_{}", d.inbox_key, c.kind) } else { format!("{}_{}_{}", d.inbox_key, c.kind, c.id) };
    vec![col(c.config.clone(), key, None)]
}

/// Expands validated connections into collectors (registry order, then file order) and rejects colliding source keys.
pub fn collectors(conns: &[Connection], reg: &Domains, source: &str) -> Result<Vec<Collector>> {
    let (mut keys, mut dups, mut out) = (HashSet::new(), vec![], vec![]);
    for d in &reg.domains {
        for col in conns.iter().filter(|c| c.workspace == d.id).flat_map(|c| expand(c, d)) {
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

pub fn parse(doc: &Value, reg: &Domains, source: &str) -> Result<Vec<Collector>> {
    collectors(&connections(doc, reg, source)?, reg, source)
}

/// `config/sources.json` as JSON (`{}` when absent or empty); the old `domains` layout is an error in the root's language.
pub fn read_doc(root: &Path) -> Result<Value> {
    let path = root.join("config/sources.json");
    let bytes = util::read(&path)?;
    if bytes.is_empty() { return Ok(json!({})); }
    let doc = serde_json::from_slice(&bytes).map_err(|_| format!("{}: cannot read JSON", path.display()))?;
    reject_legacy(&doc, &path.to_string_lossy(), crate::base::locale::locale(root))?;
    Ok(doc)
}

pub fn load(root: &Path, reg: &Domains) -> Result<(Value, Vec<Collector>)> {
    let doc = read_doc(root)?;
    let cols = parse(&doc, reg, &root.join("config/sources.json").to_string_lossy())?;
    Ok((doc, cols))
}

/// Like [`load`], returning the validated connections (the model saves and the console API build on).
pub fn load_connections(root: &Path, reg: &Domains) -> Result<(Value, Vec<Connection>)> {
    let doc = read_doc(root)?;
    let source = root.join("config/sources.json").to_string_lossy().into_owned();
    let conns = connections(&doc, reg, &source)?;
    collectors(&conns, reg, &source)?;
    Ok((doc, conns))
}


/// Source key and snapshot directory of a connection in domain `d`: a mail connection reports its account prefix
/// (`<inbox_key>_mail`, `<inbox>/mail`); each account adds `_<account>` / `/<account>`.
pub fn connection_location(c: &Connection, d: &Domain) -> (String, PathBuf) {
    let base = Path::new(&d.inbox).join(&c.kind);
    match (c.kind.as_str(), c.primary) {
        ("mail", _) => (format!("{}_mail", d.inbox_key), base),
        (_, true) => (format!("{}_{}", d.inbox_key, c.kind), base),
        _ => (format!("{}_{}_{}", d.inbox_key, c.kind, c.id), base.join(&c.id)),
    }
}

/// The v2 `connections[]` entry for `c` (`config` without `enabled`).
pub fn connection_json(c: &Connection) -> Value {
    let mut config = c.config.as_object().cloned().unwrap_or_default();
    // Keep the other keys in their order (a plain `remove` would move the last key into `enabled`'s slot).
    config.shift_remove("enabled");
    json!({"id": c.id, "kind": c.kind, "label": c.label, "enabled": c.enabled, "workspace": c.workspace, "primary": c.primary, "config": config})
}

/// A complete sources.json document: `version`, the untouched `extras` (`_comment`, `schedule_hint`, …),
/// `connections` and `wechat`. `workspace` is always written explicitly so a later default change never moves it.
pub fn to_doc(conns: &[Connection], wechat: Option<&Value>, extras: &Map<String, Value>) -> Value {
    let mut doc = Map::new();
    doc.insert("version".into(), json!(2));
    for (k, v) in extras {
        if !matches!(k.as_str(), "version" | "connections" | "wechat") { doc.insert(k.clone(), v.clone()); }
    }
    doc.insert("connections".into(), json!(conns.iter().map(connection_json).collect::<Vec<_>>()));
    if let Some(w) = wechat { doc.insert("wechat".into(), w.clone()); }
    Value::Object(doc)
}

/// Public per-domain metadata (no credentials); extra connections add `connection` / `primary: false`.
fn public_domains_from(cols: &[Collector], reg: &Domains) -> Vec<Value> {
    reg.domains.iter().map(|d| {
        let mut p = serde_json::to_value(d).unwrap();
        p.as_object_mut().unwrap().remove("inbox_dir");
        p["collectors"] = json!(cols.iter().filter(|c| c.domain == d.id && c.enabled()).map(|c| {
            let mut v = json!({"type": c.kind, "source_key": c.source_key, "account": c.account, "label": c.display()});
            if !c.primary {
                v["connection"] = json!(c.connection);
                v["primary"] = json!(false);
            }
            v
        }).collect::<Vec<_>>());
        p
    }).collect()
}

pub fn public_domains(root: &Path, reg: &Domains) -> Value {
    let (cols, err) = match load(root, reg) { Ok((_, c)) => (c, None), Err(e) => (vec![], Some(e)) };
    let mut val = json!({"ok": true, "domains": public_domains_from(&cols, reg), "default": reg.default_domain().id, "collector_labels": labels()});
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

pub fn roots(cfg: &Value) -> Vec<String> {
    let mut raw = if cfg["local_repo_roots"].is_string() { vec![cfg["local_repo_roots"].clone()] } else { arr(&cfg["local_repo_roots"]) };
    raw.push(cfg["local_repo_root"].clone());
    let mut out = vec![];
    for p in raw.iter().filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty())) {
        if !out.iter().any(|x| x == p) { out.push(p.into()); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_metadata_excludes_credentials_and_unknown_workspaces_are_rejected() {
        let reg = Domains::parse(&json!({"domains":[{"id":"work","aliases":["job"],"is_default":true}]})).unwrap();
        let doc = json!({"version": 2, "connections": [{"id": "f", "kind": "feishu", "workspace": "job", "enabled": true, "config": {"profile": "private", "token": "secret"}}]});
        let cols = parse(&doc, &reg, "test").unwrap();
        assert_eq!((cols[0].source_key.as_str(), cols[0].domain.as_str()), ("work_feishu", "work"));
        assert_eq!(mask(&doc)["connections"][0]["config"]["token"], "••••");
        assert!(parse(&json!({"connections": [{"id": "x", "kind": "github", "workspace": "unknown"}]}), &reg, "test").is_err());
        // No `connections` = no collectors; the old `domains` layout is refused, never read as empty.
        assert!(parse(&json!({"wechat": {"enabled": true}}), &reg, "test").unwrap().is_empty());
        for old in [json!({"domains": {}}), json!({"domains": {"work": {"github": {}}}}), json!({"version": 2, "connections": [], "domains": {}})] {
            assert!(parse(&old, &reg, "test").unwrap_err().contains("migrate-sources --apply"), "{old}");
        }
    }

    #[test]
    fn load_refuses_the_old_layout() {
        let dir = tempfile::tempdir().unwrap();
        let reg = Domains::parse(&json!({"domains":[{"id":"work","is_default":true}]})).unwrap();
        assert!(load_connections(dir.path(), &reg).unwrap().1.is_empty(), "a missing file has no connections");
        util::write_json(&dir.path().join("config/sources.json"), &json!({"domains": {"work": {"github": {"enabled": true}}}})).unwrap();
        for (locale, words) in [("zh-CN", "仍是旧的 `domains` 格式"), ("en", "still in the old `domains` layout")] {
            crate::base::runtime::set_locale(dir.path(), locale).unwrap().unwrap();
            for err in [load(dir.path(), &reg).map(|_| ()).unwrap_err(), load_connections(dir.path(), &reg).map(|_| ()).unwrap_err()] {
                assert!(err.contains("sources.json") && err.contains(words) && err.contains("zeno-runtime migrate-sources --apply"), "{err}");
            }
        }
        assert!(public_domains(dir.path(), &reg)["sources_error"].as_str().is_some_and(|e| e.contains("migrate-sources")));
    }

    #[test]
    fn example_templates_parse_including_the_mail_account() {
        let reg = Domains::parse(&serde_json::from_str(include_str!("../../../config/domains.example.json")).unwrap()).unwrap();
        let cols = parse(&serde_json::from_str(include_str!("../../../config/sources.example.json")).unwrap(), &reg, "example").unwrap();
        let mail = cols.iter().find(|c| c.kind == "mail").unwrap();
        assert_eq!((mail.source_key.as_str(), mail.enabled()), ("work_mail_main", false));
        assert!(cols.iter().all(|c| !c.enabled()), "a fresh copy of the example must not enable any collector");
        let mut on: Value = serde_json::from_str(include_str!("../../../config/sources.example.json")).unwrap();
        let mail = on["connections"].as_array_mut().unwrap().iter_mut().find(|c| c["kind"] == "mail").unwrap();
        mail["enabled"] = json!(true);
        mail["config"]["accounts"][0]["enabled"] = json!(true);
        assert!(parse(&on, &reg, "example").unwrap().iter().any(|c| c.kind == "mail" && c.enabled()));
    }

    fn acct(id: &str) -> Value {
        json!({"id": id, "label": "Work", "provider": "imap", "host": "imap.example.com", "port": 993, "tls": "implicit",
               "username": "you@example.com", "keychain_service": "zeno-mail-test", "auth": "password"})
    }

    #[test]
    fn mail_expands_per_account_and_validates_object_list() {
        let reg = Domains::parse(&json!({"domains":[{"id":"work","is_default":true}]})).unwrap();
        let mail = |enabled: bool, accounts: Value| json!({"connections": [{"id": "m", "kind": "mail", "enabled": enabled, "config": {"accounts": accounts}}]});
        let cols = parse(&mail(true, json!([acct("main"), {"id": "old", "enabled": false}])), &reg, "test").unwrap();
        assert_eq!(cols.iter().map(|c| (c.source_key.as_str(), c.enabled())).collect::<Vec<_>>(), [("work_mail_main", true), ("work_mail_old", false)]);
        assert_eq!(cols[0].out_rel(), Path::new("inbox/work/mail/main"));
        assert_eq!(cols[0].display(), "邮件(Work)");
        let bad = |accounts: Value| parse(&mail(true, accounts), &reg, "test").unwrap_err();
        assert!(bad(json!([acct("main"), acct("main")])).contains("重复"));
        for id in ["Main", "-x", "a b", "", &"x".repeat(33)] { assert!(bad(json!([acct(id)])).contains("无效"), "{id}"); }
        assert!(bad(json!([{"id": "g1", "provider": "graph"}])).contains("尚未支持"));
        // EWS: `ews_url` (https) or `host`; auth is ntlm / basic.
        let ews = |extra: Value| { let mut a = json!({"id": "ex", "provider": "ews", "username": "EXAMPLE\\jdoe", "env_var": "X"}); crate::channels::sync::merge_obj(&mut a, extra); a };
        let ok = |a: Value| parse(&mail(true, json!([a])), &reg, "test");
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
        assert!(parse(&mail(false, json!([{"id": "draft"}])), &reg, "test").is_ok());
    }

    #[test]
    fn mail_keychain_service_is_derived_and_always_valid() {
        assert_eq!(mail_keychain_service("work", "main"), "zeno-mail-work-main");
        let long = mail_keychain_service(&format!("a{}", "-b".repeat(20)), &"x".repeat(32));
        assert!(crate::engines::brain::fast::is_valid_keychain_service(&long) && long.len() <= 64, "{long}");
        assert!(!long.contains("--"), "{long}");
        for kind in ["github", "gitlab", "cnb", "dingtalk", "wecom", "slack"] {
            let svc = collector_keychain_service(&format!("a{}", "-b".repeat(20)), kind).unwrap();
            assert!(crate::engines::brain::fast::is_valid_keychain_service(&svc) && svc.len() <= 64, "{svc}");
        }
        assert_eq!(collector_env_var("my-work", "gitlab").as_deref(), Some("ZENO_MY_WORK_GITLAB_TOKEN"));
    }

    fn two_domains() -> Domains {
        Domains::parse(&json!({"domains":[{"id":"work","aliases":["job"],"is_default":true},{"id":"side"}]})).unwrap()
    }

    #[test]
    fn v2_connections_keep_primary_paths_and_namespace_extras() {
        let reg = two_domains();
        let doc = json!({"version": 2, "connections": [
            {"id": "gh", "kind": "github", "enabled": true, "config": {"repos": ["a/b"]}},
            {"id": "gh-oss", "kind": "github", "enabled": true, "primary": false, "workspace": "job", "config": {"repos": ["c/d"]}},
            {"id": "side-cnb", "kind": "cnb", "workspace": "side", "config": {}},
            {"id": "work-mail", "kind": "mail", "workspace": "work", "enabled": true, "config": {"accounts": [acct("main")]}},
        ]});
        let cols = parse(&doc, &reg, "t").unwrap();
        let rows: Vec<_> = cols.iter().map(|c| (c.source_key.as_str(), c.out_rel().to_string_lossy().into_owned(), c.instance_key(), c.enabled())).collect();
        assert_eq!(rows, [
            ("work_github", "inbox/work/github".into(), "github".into(), true),
            ("work_github_gh-oss", "inbox/work/github/gh-oss".into(), "github:gh-oss".into(), true),
            ("work_mail_main", "inbox/work/mail/main".into(), "mail:main".into(), true),
            ("side_cnb", "inbox/side/cnb".into(), "cnb".into(), false),
        ]);
        assert_eq!(cols[1].config, json!({"repos": ["c/d"], "enabled": true}));
        // Primaries keep today's credential defaults exactly; extras carry the connection id.
        assert_eq!((cols[0].default_keychain_service().as_deref(), cols[0].default_env_var().as_deref()), (Some("zeno-work-github-token"), Some("ZENO_WORK_GITHUB_TOKEN")));
        assert_eq!((cols[1].default_keychain_service().as_deref(), cols[1].default_env_var().as_deref()), (Some("zeno-work-github-gh-oss-token"), Some("ZENO_WORK_GITHUB_GH_OSS_TOKEN")));
        assert_eq!(cols[2].default_keychain_service().as_deref(), Some("zeno-mail-work-main"));
        assert_eq!((cols[0].display(), cols[1].display()), ("GitHub".to_string(), "GitHub(gh-oss)".to_string()));
        let public = public_domains_from(&cols, &reg);
        assert_eq!(public[0]["collectors"][0], json!({"type": "github", "source_key": "work_github", "account": null, "label": "GitHub"}));
        assert_eq!((&public[0]["collectors"][1]["connection"], &public[0]["collectors"][1]["primary"]), (&json!("gh-oss"), &json!(false)));
        // An extra without a primary is legal and stays namespaced (primary is never re-assigned).
        let lone = parse(&json!({"connections": [{"id": "dt2", "kind": "dingtalk", "primary": false}]}), &reg, "t").unwrap();
        assert_eq!(lone[0].out_rel(), Path::new("inbox/work/dingtalk/dt2"));
    }

    #[test]
    fn v2_rejects_unsupported_or_ambiguous_connections() {
        let reg = two_domains();
        let bad = |conns: Value| parse(&json!({"version": 2, "connections": conns}), &reg, "t").unwrap_err();
        assert!(bad(json!([{"id": "x", "kind": "github", "workspace": "nope"}])).contains("unknown workspace 'nope'"));
        assert!(bad(json!([{"id": "f1", "kind": "feishu"}, {"id": "f2", "kind": "feishu"}])).contains("not supported yet"));
        assert!(bad(json!([{"id": "w2", "kind": "wecom", "primary": false}])).contains("not supported yet"));
        assert!(bad(json!([{"id": "m2", "kind": "mail", "primary": false}])).contains("accounts"));
        assert!(bad(json!([{"id": "m1", "kind": "mail"}, {"id": "m2", "kind": "mail", "workspace": "job"}])).contains("accounts"));
        assert!(bad(json!([{"id": "g1", "kind": "github"}, {"id": "g2", "kind": "github"}])).contains("\"primary\": false"));
        assert!(bad(json!([{"id": "g1", "kind": "github"}, {"id": "g1", "kind": "cnb"}])).contains("duplicate"));
        for id in ["G1", "a_b", "", "-a", "gh-", &"x".repeat(49)] { assert!(bad(json!([{"id": id, "kind": "github"}])).contains("invalid connection id"), "{id}"); }
        // Ids `zeno-sync --only` would resolve as a keyword or a workspace (id, alias, label) first are refused.
        for id in ["all", "wechat", "feishu", "wecom", "mail", "slack", "work", "job", "side"] {
            assert!(bad(json!([{"id": id, "kind": "github"}])).contains("zeno-sync --only"), "{id}");
        }
        assert!(parse(&json!({"connections": [{"id": "work-github", "kind": "github"}, {"id": "mail-2", "kind": "mail"}]}), &reg, "t").is_ok());
        assert!(bad(json!([{"id": "g", "kind": "carrier-pigeon"}])).contains("unknown collector type"));
        assert!(bad(json!([{"id": "g", "kind": "github", "primary": "no"}])).contains("primary"));
        assert!(bad(json!([{"id": "g", "kind": "gitlab", "enabled": true}])).contains("connections[0].config: `base_url`"));
        assert!(bad(json!({"id": "g"})).contains("must be an array"));
        assert!(parse(&json!({"version": 3, "connections": []}), &reg, "t").unwrap_err().contains("version"));
        // Same kind in two workspaces is two primaries, not a conflict.
        assert_eq!(parse(&json!({"connections": [{"id": "f1", "kind": "feishu"}, {"id": "f2", "kind": "feishu", "workspace": "side"}]}), &reg, "t").unwrap().len(), 2);
    }

    #[test]
    fn extra_credential_names_are_valid_distinct_and_deterministic() {
        let dom = format!("a{}", "-b".repeat(20));
        let (l1, l2) = (format!("{}1", "c".repeat(47)), format!("{}2", "c".repeat(47)));
        for kind in MULTI_INSTANCE {
            let (a, b) = (extra_keychain_service(&dom, kind, &l1).unwrap(), extra_keychain_service(&dom, kind, &l2).unwrap());
            assert!(crate::engines::brain::fast::is_valid_keychain_service(&a) && a.len() <= 64 && !a.contains("--"), "{a}");
            assert_ne!(a, b);
            assert_eq!(a, extra_keychain_service(&dom, kind, &l1).unwrap());
            assert_ne!(Some(a), collector_keychain_service(&dom, kind));
        }
        assert_eq!(extra_keychain_service("work", "dingtalk", "dt-2").as_deref(), Some("zeno-work-dingtalk-dt-2-secret"));
        assert_eq!(extra_env_var("my-work", "dingtalk", "dt-2").as_deref(), Some("ZENO_MY_WORK_DINGTALK_DT_2_SECRET"));
        assert_eq!(extra_keychain_service("work", "feishu", "x"), None);
    }

    #[test]
    fn writer_keeps_extras_and_omits_enabled_from_config() {
        let reg = two_domains();
        let stored = json!({"_comment": "keep", "schedule_hint": "h", "version": 2, "connections": [
            {"id": "work-github", "kind": "github", "enabled": true, "workspace": "job", "config": {"repos": ["a/b"]}},
        ], "wechat": {"enabled": true}});
        let mut conns = connections(&stored, &reg, "t").unwrap();
        conns.push(Connection { id: "gh-oss".into(), kind: "github".into(), label: "OSS".into(), enabled: true, workspace: "work".into(), primary: false, config: json!({"repos": ["c/d"], "enabled": true}) });
        let doc = to_doc(&conns, stored.get("wechat"), stored.as_object().unwrap());
        assert_eq!(doc.as_object().unwrap().keys().collect::<Vec<_>>(), ["version", "_comment", "schedule_hint", "connections", "wechat"]);
        assert_eq!(doc["connections"][0], json!({"id": "work-github", "kind": "github", "label": "GitHub", "enabled": true, "workspace": "work", "primary": true, "config": {"repos": ["a/b"]}}));
        assert_eq!(doc["connections"][1], json!({"id": "gh-oss", "kind": "github", "label": "OSS", "enabled": true, "workspace": "work", "primary": false, "config": {"repos": ["c/d"]}}));
        assert_eq!(parse(&doc, &reg, "t").unwrap().iter().map(|c| c.source_key.as_str()).collect::<Vec<_>>(), ["work_github", "work_github_gh-oss"]);
        assert_eq!(workspace_keys(&stored), ["job"]);
        assert_eq!(raw_entries(&doc).len(), 2);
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
