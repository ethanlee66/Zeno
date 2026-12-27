//! Task runners installed from a plugin package (docs/design/coding-runners.md §5.4). The config entry says
//! `command: "plugin:<id>"`; which program that is stands in `state/plugins/runners/<id>/current.json` alone, so neither
//! an upgrade nor a console saving an older draft touches a path.
use super::{external::{ExternalRunner, ExternalRunnerConfig, external_entries}, registry};
use crate::{
    http::{Http, error},
    i18n,
    plugin_package::{self, CURRENT, ID_RX, Kind, Package, RUNNER_PROTOCOL, private_dir},
    runtime,
    util::{self, Lock, Result, s},
};
use serde_json::{Map, Value, json};
use std::{fs, io, path::{Path, PathBuf}};

const RUNNERS_DIR: &str = "state/plugins/runners";
const LOCK_FILE: &str = "state/plugins/runners.lock";
/// Longer than one installation may take.
const LOCK_SECS: f64 = 60.0;
const MANIFEST_SECS: f64 = 10.0;

/// The `<id>` of a `plugin:<id>` command, not validated yet.
pub(super) fn id_of(command: &str) -> Option<&str> { command.trim().strip_prefix("plugin:") }
fn command(id: &str) -> String { format!("plugin:{id}") }
/// `state/plugins/runners/<id>`; `None` for anything that is not an id.
fn folder(root: &Path, id: &str) -> Option<PathBuf> { util::is_match(ID_RX, id).then(|| root.join(RUNNERS_DIR).join(id)) }
fn files_missing(root: &Path, id: &str) -> String { i18n::t(root, "runner_plugin.files_missing", &[("id", id)]) }

pub(super) fn program(root: &Path, id: &str) -> Result<PathBuf> {
    folder(root, id).and_then(|app| plugin_package::current(&app)).map(|c| c.program).ok_or_else(|| files_missing(root, id))
}
/// The plugin's own data, kept across upgrades (`ZENO_PLUGIN_STATE_DIR`).
pub(super) fn data_dir(root: &Path, id: &str) -> Result<PathBuf> {
    let app = folder(root, id).ok_or_else(|| files_missing(root, id))?;
    let data = app.join("data");
    [&root.join(RUNNERS_DIR), &app, &data].into_iter().try_for_each(|d| private_dir(d))
        .map_err(|e| i18n::t(root, "runner_plugin.state_dir", &[("id", id), ("error", &e.to_string())]))?;
    Ok(data)
}
/// The `package` of a runner row; null for a command the owner wrote. Fields are empty when `current.json` is gone.
pub(super) fn view(root: &Path, name: &str, configured: &str) -> Value {
    let Some(app) = folder(root, name).filter(|_| id_of(configured) == Some(name)) else { return Value::Null; };
    let doc = util::read_json(&app.join(CURRENT));
    json!({"id": name, "version": s(&doc["version"]), "sha256": s(&doc["sha256"]), "installed_at": s(&doc["installed_at"])})
}
/// The entry a package with this id would replace.
fn installed_view(root: &Path, id: &str) -> Value {
    let Some(cfg) = external_entries(root).remove(id) else { return Value::Null; };
    let package = view(root, id, &cfg.command);
    json!({"id": id, "label": super::trim_opt(cfg.label.as_deref()).unwrap_or(id), "version": s(&package["version"]), "manual": package.is_null()})
}

fn lock(root: &Path) -> Result<Lock> { Lock::wait(&root.join(LOCK_FILE), LOCK_SECS)?.ok_or_else(|| i18n::t(root, "plugin.busy", &[])) }
/// `task_runner.external`, made an object when it is none.
fn externals(task_runner: &mut Map<String, Value>) -> &mut Map<String, Value> {
    let slot = task_runner.entry("external").or_insert_with(|| json!({}));
    if !slot.is_object() { *slot = json!({}); }
    slot.as_object_mut().unwrap()
}
/// The config entry after installing `pkg`: what the owner had set up stays.
fn entry(before: &Value, pkg: &Package) -> Value {
    let mut out = if before.is_object() { before.clone() } else { json!({}) };
    out["label"] = json!(pkg.label);
    out["command"] = json!(command(&pkg.id));
    out
}

/// The unpacked version speaks the protocol and answers to its id.
fn try_out(root: &Path, pkg: &Package, before: &Value, program: PathBuf) -> Result<()> {
    let cfg: ExternalRunnerConfig = serde_json::from_value(entry(before, pkg))
        .map_err(|e| i18n::t(root, "runner_plugin.bad_entry", &[("id", &pkg.id), ("error", &e.to_string())]))?;
    let m = ExternalRunner::candidate(&pkg.id, cfg, program).manifest(root, MANIFEST_SECS)?;
    let mismatch = |key: &str, want: &str| Err(plugin_package::manifest_mismatch(root, key, want, &s(&m[key])));
    if m["protocol"] != RUNNER_PROTOCOL { return mismatch("protocol", RUNNER_PROTOCOL); }
    if m["id"].as_str().is_some_and(|id| !id.is_empty() && id.strip_prefix("external:").unwrap_or(id) != pkg.id) { return mismatch("id", &pkg.id); }
    Ok(())
}

/// Makes the version in `dir` the one in use. When the config cannot be written, the previous one is again.
fn switch(root: &Path, pkg: &Package, app: &Path, dir: &str) -> Result<()> {
    let active = registry::implied_active(root);
    let (current, before) = (app.join(CURRENT), util::read(&app.join(CURRENT))?);
    plugin_package::activate(app, pkg, dir)?;
    registry::edit_task_runner(root, |tr| {
        if let Some(id) = active { tr.insert("active".into(), json!(id)); }
        let list = externals(tr);
        let new = entry(list.get(&pkg.id).unwrap_or(&Value::Null), pkg);
        list.insert(pkg.id.clone(), new);
        Ok(())
    }).inspect_err(|_| { let _ = if before.is_empty() { fs::remove_file(&current).map_err(|e| e.to_string()) } else { util::write_private(&current, &before) }; })
}

/// Installs or upgrades from the uploaded zip; `confirmed` is the SHA-256 the owner saw. Returns the plugin id. A
/// refused package leaves nothing behind and the version in use untouched.
fn install(root: &Path, bytes: &[u8], confirmed: &str) -> Result<String> {
    let _lock = lock(root)?;
    let pkg = Package::open(root, Kind::Runner, bytes)?;
    pkg.confirmed(root, confirmed)?;
    let app = root.join(RUNNERS_DIR).join(&pkg.id);
    let (old, had_app, had_data) = (plugin_package::current(&app), app.exists(), app.join("data").exists());
    let before = runtime::config(root)["task_runner"]["external"][&pkg.id].clone();
    let refused = |e: String| i18n::t(root, if before.is_null() { "plugin.install_refused" } else { "plugin.upgrade_refused" }, &[("error", &e)]);
    let write_failed = |e: String| i18n::t(root, "plugin.install_failed", &[("error", &e)]);
    let done = private_dir(&root.join(RUNNERS_DIR)).and_then(|()| plugin_package::stage(&app, &pkg)).map_err(|e| write_failed(e.to_string())).and_then(|dir| {
        try_out(root, &pkg, &before, app.join(&dir).join(&pkg.command)).map_err(refused)
            .and_then(|()| switch(root, &pkg, &app, &dir).map_err(write_failed))
            .inspect_err(|_| plugin_package::discard(&app, &dir))?;
        plugin_package::prune(&app, &dir, old.as_ref().map(|o| o.dir.as_str()));
        Ok(pkg.id.clone())
    });
    if done.is_err() {
        if !had_data { plugin_package::discard(&app, "data"); }
        if !had_app { let _ = fs::remove_dir_all(&app); }
    }
    done
}

/// Removes the config entry, then the program and its data.
fn uninstall(root: &Path, id: &str) -> Result<()> {
    let _lock = lock(root)?;
    let not_package = || i18n::t(root, "runner_plugin.not_package", &[("id", id)]);
    let failed = |e: String| i18n::t(root, "plugin.uninstall_failed", &[("error", &e)]);
    let app = folder(root, id).ok_or_else(not_package)?;
    let entry = registry::edit_task_runner(root, |tr| {
        if tr.get("external").and_then(|e| e[id]["command"].as_str()).and_then(id_of) != Some(id) { return Err(not_package()); }
        let runner = format!("external:{id}");
        if tr.get("active").is_some_and(|a| s(a).trim() == runner) || registry::active_id(root) == runner {
            return Err(i18n::t(root, "runner_plugin.uninstall_active", &[("id", id)]));
        }
        Ok(externals(tr).shift_remove(id))
    })?;
    match fs::remove_dir_all(&app) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            // Still listed, so it can be removed again.
            let back = registry::edit_task_runner(root, |tr| { if let Some(v) = entry { externals(tr).insert(id.into(), v); } Ok(()) });
            Err(failed(back.err().map_or_else(|| e.to_string(), |b| format!("{e}; {b}"))))
        }
        _ => Ok(()),
    }
}

/// `POST /api/runners/plugin/inspect` (body = the zip): what the owner is about to install. Stores and runs nothing.
pub fn inspect_api(root: &Path, bytes: &[u8]) -> Result<Http> {
    Ok(match Package::open(root, Kind::Runner, bytes) {
        Ok(pkg) => (200, json!({"ok": true, "package": pkg.view(), "installed": installed_view(root, &pkg.id)})),
        Err(e) => error(400, e),
    })
}
/// `POST /api/runners/plugin/install?sha256=…` (same body): the runner list plus `installed_id`.
pub fn install_api(root: &Path, bytes: &[u8], confirmed: &str) -> Result<Http> {
    let id = match install(root, bytes, confirmed) { Ok(id) => id, Err(e) => return Ok(error(400, e)) };
    let (status, mut doc) = registry::get_api(root)?;
    doc["installed_id"] = json!(format!("external:{id}"));
    Ok((status, doc))
}
/// `POST /api/runners/plugin/uninstall` `{id}`: the runner list.
pub fn uninstall_api(root: &Path, body: &Value) -> Result<Http> {
    match uninstall(root, s(&body["id"]).trim()) { Ok(()) => registry::get_api(root), Err(e) => Ok(error(400, e)) }
}

#[cfg(test)]
mod tests;
