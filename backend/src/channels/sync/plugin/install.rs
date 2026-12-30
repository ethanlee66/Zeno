//! Installing, testing and removing the plugin program (docs/design/collector-plugins.md §6), and the console endpoints
//! around it. A version becomes active only after its own `manifest` and `check` answered.
use super::{host::{CHECK_STATES, Failure, Host, STATE_DIR, diagnostic, owner_lines, owner_text, plugin_warnings}, intake::{CHATS_FILE, WATCH_FILE, has_alias}};
use crate::{
    base::{
        http::{Http, error}, i18n, plugin_package::{self, ID_PREFIXES, Kind, Package},
        util::{self, Lock, Result, arr}, wechat_policy::Policy,
    },
    data::signals::Signals,
};
use serde_json::{Value, json};
use std::{fs, io, path::{Path, PathBuf}};

pub(super) const APP_DIR: &str = "state/plugins/wechat-app";
const LOCK_FILE: &str = "state/plugins/wechat-app.lock";
/// Longer than one installation may take (`manifest` + `check`).
const LOCK_SECS: f64 = 60.0;
const CHECK_SECS: f64 = 30.0;

/// The active version, as `current.json` names it.
pub(super) struct Installed {
    pub program: PathBuf, pub options: Vec<Value>, pub dir: String, pub view: Value,
    /// Prefix of its message ids, and the optional subcommands it has. A version installed before they existed names neither.
    pub id_prefix: &'static str, pub capabilities: Vec<String>,
}

/// `None` when nothing is installed or the program file is gone.
pub(super) fn installed(root: &Path) -> Option<Installed> {
    let plugin_package::Current { program, dir, doc } = plugin_package::current(&root.join(APP_DIR))?;
    let view = json!({"id": doc["id"], "label": doc["label"], "version": doc["version"], "sha256": doc["sha256"], "installed_at": doc["installed_at"], "options": arr(&doc["options"])});
    let id_prefix = ID_PREFIXES.into_iter().find(|p| doc["id_prefix"] == *p).unwrap_or(ID_PREFIXES[0]);
    Some(Installed { program, options: arr(&doc["options"]), dir, view, id_prefix, capabilities: arr(&doc["capabilities"]).iter().map(util::s).collect() })
}
pub fn is_installed(root: &Path) -> bool { installed(root).is_some() }
fn installed_view(root: &Path) -> Value { installed(root).map_or(Value::Null, |i| i.view) }

fn lock(root: &Path) -> Result<Lock> { Lock::wait(&root.join(LOCK_FILE), LOCK_SECS)?.ok_or_else(|| i18n::t(root, "plugin.busy", &[])) }
fn saved_plugin(root: &Path) -> Value { util::read_json(&root.join("config/sources.json"))["wechat"]["plugin"].clone() }

/// Mention-only chats are set up, but Zeno has no alias of the owner to look for. Not an error: a plugin may report
/// `at_me` itself.
fn mentions_need_alias(root: &Path) -> bool {
    let listed = Policy::of_root(root).is_ok_and(|p| p.patterns("mention_only_chats").iter().any(|c| !c.trim().is_empty()));
    listed && !has_alias(&Signals::load(root).aliases)
}

/// `(Check, error)` as the console shows them: a structured failure has both, a plugin that gave no valid answer only
/// the error.
type Report = (Option<Value>, Option<String>);
fn failed(f: Failure) -> Report {
    let text = f.text();
    let check = (f.state != "plugin_error").then(|| json!({"state": f.state, "message": f.message, "hint": f.hint, "commands": f.commands, "warnings": [], "choices": f.choices}));
    (check, Some(text))
}
fn check(root: &Path, host: &Host) -> Report {
    let c = match host.call("check", CHECK_SECS, None) { Ok(c) => c, Err(f) => return failed(f) };
    let Some(state) = c["state"].as_str().filter(|v| CHECK_STATES.contains(v)) else { return failed(host.tr("plugin.bad_state", &[])); };
    let mut warnings = plugin_warnings(&c["warnings"]);
    if mentions_need_alias(root) { warnings.push(i18n::t(root, "plugin.no_alias", &[])); }
    (Some(json!({"state": state, "message": diagnostic(c["message"].as_str().unwrap_or(""), 320), "hint": owner_text(&c["hint"], 500),
        "commands": owner_lines(&c["commands"]), "warnings": warnings, "choices": host.choices(&c["choices"])})), None)
}

/// Runs the unpacked version: its `Check`, or why it is not installed.
fn try_out(root: &Path, pkg: &Package, target: &Path, upgrade: bool) -> Result<Value> {
    let refused = |why: &str| i18n::t(root, if upgrade { "plugin.upgrade_refused" } else { "plugin.install_refused" }, &[("error", why)]);
    let host = Host::new(root, &target.join(&pkg.command), &pkg.options, &saved_plugin(root)["options"]).map_err(|f| refused(&f.text()))?;
    let m = host.manifest().map_err(|f| refused(&f.text()))?;
    if m["id"] != pkg.id.as_str() || m["version"] != pkg.version.as_str() { return Err(refused(&i18n::t(root, "plugin.package_mismatch", &[]))); }
    let (check, error) = check(root, &host);
    let check = check.ok_or_else(|| refused(&error.unwrap_or_default()))?;
    // The version in use may well work without the missing tool.
    if upgrade && check["state"] == "tool_missing" {
        let why: Vec<_> = ["message", "hint"].iter().filter_map(|k| check[*k].as_str()).filter(|t| !t.is_empty()).collect();
        return Err(refused(&if why.is_empty() { "tool_missing".into() } else { why.join(" — ") }));
    }
    Ok(check)
}

/// Installs or upgrades from the uploaded zip; `confirmed` is the SHA-256 the owner saw. Returns the `Check`. A refused
/// package leaves nothing behind and the version in use untouched.
pub(super) fn install(root: &Path, bytes: &[u8], confirmed: &str) -> Result<Value> {
    let _lock = lock(root)?;
    let pkg = Package::open(root, Kind::Collector, bytes)?;
    pkg.confirmed(root, confirmed)?;
    let (app, old) = (root.join(APP_DIR), installed(root));
    // The same message would get a second id: collected again, and no longer the one its to-do names.
    if let Some(o) = old.as_ref().filter(|o| o.view["id"] == pkg.id.as_str() && o.id_prefix != pkg.id_prefix) {
        return Err(i18n::t(root, "plugin.prefix_changed", &[("old", o.id_prefix), ("new", pkg.id_prefix)]));
    }
    let write_failed = |e: String| i18n::t(root, "plugin.install_failed", &[("error", &e)]);
    let dir = plugin_package::stage(&app, &pkg).map_err(|e| write_failed(e.to_string()))?;
    let done = try_out(root, &pkg, &app.join(&dir), old.is_some()).and_then(|check| plugin_package::activate(&app, &pkg, &dir).map(|()| check).map_err(write_failed));
    match done {
        Err(_) => plugin_package::discard(&app, &dir),
        Ok(_) => plugin_package::prune(&app, &dir, old.as_ref().map(|o| o.dir.as_str())),
    }
    done
}

/// Removes the program, its private data and the lists of chats and files to watch it reported. The sync cursor stays.
pub(super) fn uninstall(root: &Path) -> Result<()> {
    let _lock = lock(root)?;
    if saved_plugin(root)["enabled"] == true { return Err(i18n::t(root, "plugin.uninstall_enabled", &[])); }
    // The program goes last: after a failure it still shows as installed and can be removed again.
    let gone = |res: io::Result<()>| match res { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(i18n::t(root, "plugin.uninstall_failed", &[("error", &e.to_string())])), _ => Ok(()) };
    gone(fs::remove_dir_all(root.join(STATE_DIR)))?;
    for list in [CHATS_FILE, WATCH_FILE] { gone(fs::remove_file(root.join(list)))?; }
    gone(fs::remove_dir_all(root.join(APP_DIR)))
}

/// `GET /api/wechat/plugin`.
pub fn status_api(root: &Path) -> Result<Http> { Ok((200, json!({"ok": true, "installed": installed_view(root)}))) }
/// `POST /api/wechat/plugin/inspect` (body = the zip): what the owner is about to install. Stores and runs nothing.
pub fn inspect_api(root: &Path, bytes: &[u8]) -> Result<Http> {
    Ok(match Package::open(root, Kind::Collector, bytes) {
        Ok(pkg) => (200, json!({"ok": true, "package": pkg.view(), "installed": installed_view(root)})),
        Err(e) => error(400, e),
    })
}
/// `POST /api/wechat/plugin/install?sha256=…` (same body).
pub fn install_api(root: &Path, bytes: &[u8], confirmed: &str) -> Result<Http> {
    Ok(match install(root, bytes, confirmed) {
        Ok(check) => (200, json!({"ok": true, "installed": installed_view(root), "check": check})),
        Err(e) => error(400, e),
    })
}
/// `POST /api/wechat/plugin/test` `{options}`: runs `manifest` and `check` of the installed plugin with draft options.
/// Touches neither the sync state nor the cursor.
pub fn test_api(root: &Path, body: &Value) -> Result<Http> {
    let (check, error) = match Host::installed(root, &body["options"]).and_then(|h| h.manifest().map(|_| h)) { Ok(h) => check(root, &h), Err(f) => failed(f) };
    Ok((200, json!({"ok": check.as_ref().is_some_and(|c| c["state"] == "ready"), "check": check, "error": error})))
}
/// `POST /api/wechat/plugin/uninstall`.
pub fn uninstall_api(root: &Path) -> Result<Http> {
    Ok(match uninstall(root) { Ok(()) => (200, json!({"ok": true, "installed": null})), Err(e) => error(400, e) })
}
