//! One-way migration of `config/sources.json` from the old `domains.<domain>.<kind>` layout to the `connections`
//! layout. This is the only code that understands the old layout; every reader refuses it
//! ([`sources::reject_legacy`]). Runs automatically at `zeno-server` start (`settings_migration::run`) and by hand as
//! `zeno-runtime migrate-sources [--apply]`.
//!
//! Identity is kept exactly: each `domains.<key>.<kind>` section becomes the primary connection `<domain>-<kind>` of
//! the resolved domain, so source keys, snapshot directories, sync cursors and default Keychain / env names stay
//! the same. Collector settings (including any in-file secret and mail `accounts`), `wechat` and every other
//! top-level key are copied verbatim.
use crate::{
    config::Domains,
    i18n::Locale,
    sources::{self, Connection},
    todos::Todos,
    util::{self, Lock, Result},
};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const FILE: &str = "config/sources.json";

/// `true` when `doc` is in the old layout (carries a top-level `domains` map).
pub fn needs_migration(doc: &Value) -> bool { doc.get("domains").is_some() }

/// Converts a parsed sources.json to the connections layout; `Ok(None)` when it has no `domains` key. Errors
/// (nothing to write) when the file also has `connections` (two layouts: which one is meant is the owner's call), a
/// `domains` key names no domain of `reg`, two keys name the same domain, or a section / collector is not an object
/// of known collector kinds. Connections get `label` = the default label of their kind in `locale`.
pub fn convert(doc: &Value, reg: &Domains, locale: Locale) -> Result<Option<Value>> {
    let obj = doc.as_object().ok_or_else(|| format!("{FILE}: top level must be an object"))?;
    if !needs_migration(doc) { return Ok(None); }
    if obj.contains_key("connections") {
        return Err(format!("{FILE}: has both `domains` (old layout) and `connections`; keep one by hand (drop `domains` if `connections` is current), then migrate again"));
    }
    let extras: Map<String, Value> = obj.iter().filter(|(k, _)| k.as_str() != "domains").map(|(k, v)| (k.clone(), v.clone())).collect();
    let domains = match &doc["domains"] {
        Value::Object(o) => o,
        Value::Null => &Map::new(),
        _ => return Err(format!("{FILE}: `domains` must be an object keyed by domain id or alias")),
    };
    let mut owners: Vec<(String, String)> = vec![];
    let mut conns = vec![];
    for (key, section) in domains {
        let dom = reg.resolve(key).ok_or_else(|| {
            let ids = reg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>().join(", ");
            format!("{FILE}: domains.{key}: unknown domain '{key}'; valid: {ids} (or an alias). Add it to config/domains.json or remove the section, then migrate again")
        })?;
        if let Some((_, prev)) = owners.iter().find(|(d, _)| *d == dom) {
            return Err(format!("{FILE}: domains.{key} and domains.{prev} both name domain '{dom}'; merge them by hand, then migrate again"));
        }
        owners.push((dom.clone(), key.clone()));
        let sec = section.as_object().ok_or_else(|| format!("{FILE}: domains.{key} must be an object of collectors"))?;
        for (kind, cfg) in sec {
            if !sources::TYPES.contains(&kind.as_str()) {
                return Err(format!("{FILE}: domains.{key}.{kind}: unknown collector type; valid: {}", sources::TYPES.join(", ")));
            }
            if !cfg.is_object() { return Err(format!("{FILE}: domains.{key}.{kind} must be an object")); }
            let enabled = cfg["enabled"] == true;
            let mut config = cfg.clone();
            config["enabled"] = json!(enabled);
            conns.push(Connection {
                id: format!("{dom}-{kind}"), kind: kind.clone(), label: sources::default_label(kind, locale), enabled,
                workspace: dom.clone(), primary: true, config,
            });
        }
    }
    Ok(Some(sources::to_doc(&conns, doc.get("wechat"), &extras)))
}

/// A pending migration of one data root.
pub struct Plan { before: Vec<u8>, converted: Value, warning: Option<String> }

fn dump(v: &Value) -> Vec<u8> { let mut b = serde_json::to_vec_pretty(v).unwrap(); b.push(b'\n'); b }

/// Reads the root's sources.json and plans its migration; `Ok(None)` when the file is missing, empty or already in
/// the connections layout. Invalid JSON is an error. Callers hold `config.lock`.
fn plan_locked(root: &Path) -> Result<Option<Plan>> {
    let before = util::read(&root.join(FILE))?;
    if before.is_empty() { return Ok(None); }
    let doc: Value = serde_json::from_slice(&before).map_err(|_| format!("{FILE} is not valid JSON; fix it by hand (nothing was written)"))?;
    if !doc.is_object() { return Err(format!("{FILE}: top level must be an object; fix it by hand (nothing was written)")); }
    if !needs_migration(&doc) { return Ok(None); }
    let reg = Todos::new(root).registry()?;
    let Some(converted) = convert(&doc, &reg, crate::runtime::locale(root))? else { return Ok(None) };
    // The result is what the loaders will see; a file they already refused before keeps its (now precise) error.
    let warning = sources::connections(&converted, &reg, FILE).and_then(|c| sources::collectors(&c, &reg, FILE)).err();
    Ok(Some(Plan { before, converted, warning }))
}

impl Plan {
    /// Summary lines: what changes and each connection's id / kind / workspace / enabled — never a config value.
    pub fn lines(&self) -> Vec<String> {
        let doc = &self.converted;
        let mut out = vec![format!("{FILE}: 旧版 domains 布局 → connections（{} 个连接；id、快照目录、同步游标与凭据名不变）", sources::raw_entries(doc).len())];
        for e in sources::raw_entries(doc) {
            out.push(format!("  {}  kind={}  workspace={}  enabled={}", e.id, e.kind, e.workspace, e.config["enabled"] == true));
        }
        let kept: Vec<&str> = doc.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).filter(|k| !matches!(*k, "version" | "connections")).collect();
        if !kept.is_empty() { out.push(format!("  原样保留的顶层键：{}", kept.join(", "))); }
        if let Some(w) = &self.warning { out.push(format!("  注意：迁移后的文件仍有错误，请在控制台修复：{w}")); }
        out
    }

    /// Backs the original up to `state/backups/sources-v2-<stamp>/sources.json`, then writes atomically.
    fn write(&self, root: &Path, stamp: &str) -> Result<PathBuf> {
        if util::read(&root.join(FILE))? != self.before { return Err(format!("{FILE} changed while migrating; nothing was written, try again")); }
        let base = root.join("state/backups").join(format!("sources-v2-{stamp}"));
        let dir = std::iter::once(base.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", base.display())))).find(|p| !p.exists()).unwrap();
        util::atomic_write(&dir.join("sources.json"), &self.before)?;
        util::atomic_write(&root.join(FILE), &dump(&self.converted))?;
        Ok(dir)
    }
}

fn stamp() -> String { chrono::Local::now().format("%Y%m%d-%H%M%S").to_string() }

/// Applies the migration under an already held `config.lock` (server start): log lines, empty when nothing to do.
pub fn migrate_locked(root: &Path) -> Result<Vec<String>> {
    let Some(plan) = plan_locked(root)? else { return Ok(vec![]) };
    let backup = plan.write(root, &stamp())?;
    let mut out = plan.lines();
    out.push(format!("  原文件已备份到 {}", backup.display()));
    Ok(out)
}

/// `zeno-runtime migrate-sources`: prints the plan (dry-run by default); writes only when `apply`.
pub fn run(root: &Path, apply: bool) -> Result<String> {
    let _lock = Lock::acquire(root, "config.lock")?;
    let Some(plan) = plan_locked(root)? else { return Ok(format!("{FILE}: 无需迁移\n")) };
    let mut out = plan.lines().join("\n") + "\n";
    if apply {
        let backup = plan.write(root, &stamp())?;
        out.push_str(&format!("已写入；原文件备份于 {}\n", backup.display()));
    } else {
        out.push_str("（预演：未写入任何文件；确认后加 --apply 执行）\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::root_with_domains;

    fn root() -> tempfile::TempDir {
        root_with_domains(json!([
            {"id": "work", "aliases": ["job"], "inbox_dir": "inbox/work"},
            {"id": "side", "inbox_dir": "inbox/sidebiz"},
            {"id": "personal", "is_default": true}
        ]))
    }

    fn v1() -> Value {
        json!({
            "_comment": "keep me", "schedule_hint": "hourly", "x_custom": {"a": 1},
            "domains": {
                "job": {
                    "feishu": {"enabled": true, "profile": "work", "app_secret": "fake-secret-value"},
                    "gitlab": {"enabled": true, "base_url": "https://gl.example.com", "private_token": "fake-token-value"},
                    "mail": {"enabled": true, "accounts": [
                        {"id": "main", "provider": "imap", "host": "imap.example.com", "username": "u@example.com", "keychain_service": "zeno-mail-work-main"},
                        {"id": "ex", "provider": "ews", "enabled": false}
                    ]}
                },
                "side": {"cnb": {"repos": ["a/b"]}, "github": {"enabled": true, "repos": ["c/d"], "keychain_service": "custom-svc"}},
                "personal": {"github": {"enabled": false}}
            },
            "wechat": {"enabled": true, "wxvault3": {"enabled": false, "config_file": "config/wxvault3.json"}}
        })
    }

    fn backups(r: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(r.join("state/backups")).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("sources-v2-")).collect()).unwrap_or_default()
    }

    #[test]
    fn old_layout_becomes_connections_with_identical_identity() {
        let dir = root();
        let r = dir.path();
        util::write_json(&r.join(FILE), &v1()).unwrap();
        let reg = Todos::new(r).registry().unwrap();
        assert!(sources::load(r, &reg).unwrap_err().contains("migrate-sources"));
        let dry = run(r, false).unwrap();
        assert!(dry.contains("work-gitlab") && dry.contains("预演") && !dry.contains("fake-") && !dry.contains("gl.example.com"), "{dry}");
        assert!(backups(r).is_empty() && util::read_json(&r.join(FILE)).get("domains").is_some(), "a dry run writes nothing");

        let applied = run(r, true).unwrap();
        assert!(applied.contains("已写入") && !applied.contains("fake-"), "{applied}");
        let doc = util::read_json(&r.join(FILE));
        assert_eq!(doc.as_object().unwrap().keys().collect::<Vec<_>>(), ["version", "_comment", "schedule_hint", "x_custom", "connections", "wechat"]);
        assert_eq!((&doc["_comment"], &doc["schedule_hint"], &doc["x_custom"], &doc["wechat"]), (&v1()["_comment"], &v1()["schedule_hint"], &v1()["x_custom"], &v1()["wechat"]));
        // Identity, as computed from the same v1 file by the last build that still read it.
        let (_, cols) = sources::load(r, &reg).unwrap();
        let rows: Vec<_> = cols.iter().map(|c| (c.connection.as_str(), c.domain.as_str(), c.kind.as_str(), c.primary, c.enabled(), c.source_key.as_str(),
            c.out_rel().to_string_lossy().replace('\\', "/"), c.default_keychain_service(), c.default_env_var())).collect();
        let some = |v: &str| Some(v.to_string());
        assert_eq!(rows, [
            ("work-feishu", "work", "feishu", true, true, "work_feishu", "inbox/work/feishu".into(), None, None),
            ("work-gitlab", "work", "gitlab", true, true, "work_gitlab", "inbox/work/gitlab".into(), some("zeno-work-gitlab-token"), some("ZENO_WORK_GITLAB_TOKEN")),
            ("work-mail", "work", "mail", true, true, "work_mail_main", "inbox/work/mail/main".into(), some("zeno-mail-work-main"), None),
            ("work-mail", "work", "mail", true, false, "work_mail_ex", "inbox/work/mail/ex".into(), some("zeno-mail-work-ex"), None),
            ("side-cnb", "side", "cnb", true, false, "sidebiz_cnb", "inbox/sidebiz/cnb".into(), some("zeno-side-cnb-token"), some("ZENO_SIDE_CNB_TOKEN")),
            ("side-github", "side", "github", true, true, "sidebiz_github", "inbox/sidebiz/github".into(), some("zeno-side-github-token"), some("ZENO_SIDE_GITHUB_TOKEN")),
            ("personal-github", "personal", "github", true, false, "personal_github", "inbox/personal/github".into(), some("zeno-personal-github-token"), some("ZENO_PERSONAL_GITHUB_TOKEN")),
        ]);
        // Every collector value is kept verbatim (secrets and explicit credential names included); labels are the
        // root locale's defaults; `workspace` is the canonical id even for an alias key.
        let conns = doc["connections"].as_array().unwrap();
        for c in conns {
            let (ws, kind) = (c["workspace"].as_str().unwrap(), c["kind"].as_str().unwrap());
            let key = if ws == "work" { "job" } else { ws };
            let mut want = v1()["domains"][key][kind].clone();
            want.as_object_mut().unwrap().remove("enabled");
            assert_eq!((&c["config"], &c["primary"], &c["label"]), (&want, &json!(true), &json!(sources::default_label(kind, Locale::ZhCn))), "{c}");
        }
        assert_eq!(conns[1]["config"]["private_token"], "fake-token-value");
        // Key order inside a collector is kept too (only `enabled` moves out).
        assert_eq!(conns[1]["config"].as_object().unwrap().keys().collect::<Vec<_>>(), ["base_url", "private_token"]);
        assert_eq!(conns[4]["config"]["keychain_service"], "custom-svc");
        assert_eq!(conns[2]["config"]["accounts"], v1()["domains"]["job"]["mail"]["accounts"]);
        // Backup holds the original bytes; a second run is a no-op without another backup.
        let b = backups(r);
        assert_eq!(b.len(), 1);
        assert_eq!(util::read_json(&b[0].join("sources.json")), v1());
        assert!(migrate_locked(r).unwrap().is_empty() && run(r, true).unwrap().contains("无需迁移") && backups(r).len() == 1);
    }

    #[test]
    fn english_root_gets_english_labels_and_empty_domains_migrate() {
        let dir = root();
        let r = dir.path();
        crate::runtime::set_locale(r, "en").unwrap().unwrap();
        util::write_json(&r.join(FILE), &json!({"domains": {"personal": {"dingtalk": {"client_id": "x"}}}})).unwrap();
        let log = migrate_locked(r).unwrap();
        assert!(log.iter().any(|l| l.contains("personal-dingtalk")), "{log:?}");
        assert_eq!(util::read_json(&r.join(FILE))["connections"][0]["label"], "DingTalk");
        util::write_json(&r.join(FILE), &json!({"domains": {}})).unwrap();
        migrate_locked(r).unwrap();
        assert_eq!(util::read_json(&r.join(FILE)), json!({"version": 2, "connections": []}));
    }

    #[test]
    fn a_file_with_both_layouts_is_refused_untouched() {
        let dir = root();
        let r = dir.path();
        let conns = json!([{"id": "gh", "kind": "github", "label": "Mine", "enabled": true, "workspace": "side", "primary": true, "config": {"repos": ["a/b"], "token": "fake"}}]);
        let doc = json!({"version": 2, "connections": conns, "domains": {"side": {"github": {"enabled": true}}}});
        util::write_json(&r.join(FILE), &doc).unwrap();
        let e = migrate_locked(r).unwrap_err();
        assert!(e.contains("both `domains`") && !e.contains("fake"), "{e}");
        assert!(run(r, true).is_err());
        assert_eq!(util::read_json(&r.join(FILE)), doc);
        assert!(backups(r).is_empty());
    }

    #[test]
    fn invalid_files_error_without_writing() {
        let dir = root();
        let r = dir.path();
        let reg = Todos::new(r).registry().unwrap();
        std::fs::write(r.join(FILE), b"{\"domains\": {").unwrap();
        assert!(run(r, true).unwrap_err().contains("not valid JSON"));
        assert_eq!(std::fs::read(r.join(FILE)).unwrap(), b"{\"domains\": {");
        for (doc, needle) in [
            (json!({"domains": {"nope": {}}}), "unknown domain 'nope'"),
            (json!({"domains": {"work": {}, "job": {}}}), "both name domain 'work'"),
            (json!({"domains": {"work": {"slack": {}}}}), "unknown collector type"),
            (json!({"domains": {"work": {"github": true}}}), "must be an object"),
            (json!({"domains": []}), "`domains` must be an object"),
        ] {
            util::write_json(&r.join(FILE), &doc).unwrap();
            assert!(migrate_locked(r).unwrap_err().contains(needle), "{doc}");
            assert!(convert(&doc, &reg, Locale::En).is_err());
            assert_eq!(util::read_json(&r.join(FILE)), doc);
        }
        assert!(backups(r).is_empty());
        // Missing / connections-only files are left alone.
        std::fs::remove_file(r.join(FILE)).unwrap();
        assert!(migrate_locked(r).unwrap().is_empty() && !r.join(FILE).exists());
        util::write_json(&r.join(FILE), &json!({"wechat": {"enabled": true}})).unwrap();
        assert!(migrate_locked(r).unwrap().is_empty() && backups(r).is_empty());
    }

    #[test]
    fn a_converted_file_the_loader_still_rejects_is_written_with_a_warning() {
        let dir = root();
        let r = dir.path();
        util::write_json(&r.join(FILE), &json!({"domains": {"work": {"gitlab": {"enabled": true}}}})).unwrap();
        let log = migrate_locked(r).unwrap();
        assert!(log.iter().any(|l| l.contains("base_url")), "{log:?}");
        assert_eq!(util::read_json(&r.join(FILE))["connections"][0]["id"], "work-gitlab");
    }
}
