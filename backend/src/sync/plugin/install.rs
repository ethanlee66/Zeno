//! Installing, testing and removing the plugin program (docs/design/collector-plugins.md §6), and the console endpoints
//! around it. A version becomes active only after its own `manifest` and `check` answered.
use super::{super::arr, host::{CHECK_STATES, Failure, Host, STATE_DIR, diagnostic, owner_lines, owner_text, plugin_warnings}, intake::{CHATS_FILE, has_alias}, package::{Package, valid_path}};
use crate::{api::{Http, error}, i18n, platform, signals::Signals, util::{self, Lock, Result}, wechat_policy::{self, Policy}};
use chrono::Local;
use serde_json::{Value, json};
use std::{fs, io::{self, Write}, path::{Path, PathBuf}};

pub(super) const APP_DIR: &str = "state/plugins/wechat-app";
const CURRENT: &str = "current.json";
const LOCK_FILE: &str = "state/plugins/wechat-app.lock";
/// Longer than one installation may take (`manifest` + `check`).
const LOCK_SECS: f64 = 60.0;
const CHECK_SECS: f64 = 30.0;

/// The active version, as `current.json` names it.
pub(super) struct Installed { pub program: PathBuf, pub options: Vec<Value>, pub dir: String, pub view: Value }

/// `None` when nothing is installed or the program file is gone.
pub(super) fn installed(root: &Path) -> Option<Installed> {
    let app = root.join(APP_DIR);
    let doc = util::read_json(&app.join(CURRENT));
    let dir = doc["dir"].as_str().filter(|d| util::is_match(r"^[a-z0-9-]+\z", d))?;
    let program = app.join(dir).join(doc["command"].as_str().filter(|c| valid_path(c))?);
    if !program.is_file() { return None; }
    let view = json!({"id": doc["id"], "label": doc["label"], "version": doc["version"], "sha256": doc["sha256"], "installed_at": doc["installed_at"], "options": arr(&doc["options"])});
    Some(Installed { program, options: arr(&doc["options"]), dir: dir.into(), view })
}
pub fn is_installed(root: &Path) -> bool { installed(root).is_some() }
fn installed_view(root: &Path) -> Value { installed(root).map_or(Value::Null, |i| i.view) }

fn lock(root: &Path) -> Result<Lock> { Lock::wait(&root.join(LOCK_FILE), LOCK_SECS)?.ok_or_else(|| i18n::t(root, "plugin.busy", &[])) }
fn saved_plugin(root: &Path) -> Value { util::read_json(&root.join("config/sources.json"))["wechat"]["plugin"].clone() }
fn private_dir(dir: &Path) -> io::Result<()> { fs::create_dir_all(dir)?; platform::set_private_dir(dir); Ok(()) }

/// Mention-only chats are set up, but Zeno has no alias of the owner to look for. Not an error: a plugin may report
/// `at_me` itself.
fn mentions_need_alias(root: &Path) -> bool {
    let listed = Policy::load(&wechat_policy::policy_path(root)).is_ok_and(|p| p.patterns("mention_only_chats").iter().any(|c| !c.trim().is_empty()));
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

fn unpack(pkg: &Package, target: &Path) -> io::Result<()> {
    for f in &pkg.files {
        let path = target.join(&f.path);
        // Folder by folder, so every level is private.
        let mut dir = target.to_path_buf();
        for part in Path::new(&f.path).parent().into_iter().flat_map(Path::components) { dir.push(part); private_dir(&dir)?; }
        let mut file = platform::create_new_private(&path)?;
        file.write_all(&f.bytes)?;
        file.sync_all()?;
        drop(file);
        if f.executable { platform::set_executable(&path); }
    }
    Ok(())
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
    let pkg = Package::open(root, bytes)?;
    if !pkg.sha256.eq_ignore_ascii_case(confirmed.trim()) { return Err(i18n::t(root, "plugin.not_confirmed", &[])); }
    let (app, old) = (root.join(APP_DIR), installed(root));
    let write_failed = |e: String| i18n::t(root, "plugin.install_failed", &[("error", &e)]);
    let dir = format!("{}-{}", &pkg.sha256[..12], Local::now().timestamp_millis());
    let target = app.join(&dir);
    private_dir(&app).and_then(|()| fs::create_dir(&target)).map_err(|e| write_failed(e.to_string()))?;
    platform::set_private_dir(&target);
    let done = unpack(&pkg, &target).map_err(|e| write_failed(e.to_string())).and_then(|()| try_out(root, &pkg, &target, old.is_some())).and_then(|check| {
        let doc = json!({"dir": dir, "command": pkg.command, "id": pkg.id, "label": pkg.label, "version": pkg.version, "sha256": pkg.sha256, "installed_at": util::iso_now(), "options": pkg.options});
        util::write_private_json(&app.join(CURRENT), &doc).map_err(write_failed)?;
        Ok(check)
    });
    if done.is_err() { let _ = fs::remove_dir_all(&target); return done; }
    // The previous version stays until the next install: a running sync may still be using it.
    for e in fs::read_dir(&app).into_iter().flatten().flatten() {
        let name = e.file_name();
        if util::real_dir(&e.path()) && name != dir.as_str() && old.as_ref().is_none_or(|o| name != o.dir.as_str()) { let _ = fs::remove_dir_all(e.path()); }
    }
    done
}

/// Removes the program, its private data and the chat list it reported. The sync cursor stays.
pub(super) fn uninstall(root: &Path) -> Result<()> {
    let _lock = lock(root)?;
    if saved_plugin(root)["enabled"] == true { return Err(i18n::t(root, "plugin.uninstall_enabled", &[])); }
    // The program goes last: after a failure it still shows as installed and can be removed again.
    let gone = |res: io::Result<()>| match res { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(i18n::t(root, "plugin.uninstall_failed", &[("error", &e.to_string())])), _ => Ok(()) };
    gone(fs::remove_dir_all(root.join(STATE_DIR)))?;
    gone(fs::remove_file(root.join(CHATS_FILE)))?;
    gone(fs::remove_dir_all(root.join(APP_DIR)))
}

/// `GET /api/wechat/plugin`.
pub fn status_api(root: &Path) -> Result<Http> { Ok((200, json!({"ok": true, "installed": installed_view(root)}))) }
/// `POST /api/wechat/plugin/inspect` (body = the zip): what the owner is about to install. Stores and runs nothing.
pub fn inspect_api(root: &Path, bytes: &[u8]) -> Result<Http> {
    Ok(match Package::open(root, bytes) {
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
