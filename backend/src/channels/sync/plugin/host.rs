//! Running a collector plugin: one subcommand per process, JSON in and out, every text it returns masked and clipped.
use super::{enabled, install::{self, Installed}};
use crate::{
    base::{
        i18n, legacy, plugin_package::{self, ID_PREFIXES, ID_RX, MAX_OPTIONS, OPTION_KEY_RX}, runtime,
        util::{self, arr, s},
    },
    data::records::runner::RUNNER_STRIP_ENV,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

pub(super) use crate::base::plugin_package::{COLLECTOR_CHANNEL as CHANNEL, COLLECTOR_PROTOCOL as PROTOCOL, diagnostic, owner_text};
pub(super) const STATE_DIR: &str = "state/plugins/wechat";
const MANIFEST_SECS: f64 = 10.0;
pub(super) const CHECK_STATES: [&str; 4] = ["ready", "setup_required", "tool_missing", "error"];

/// An option value the plugin gets as an argument (empty = not set).
fn valid_value(v: &str) -> bool { v.chars().count() <= 1000 && !v.contains(char::is_control) }
/// `wechat.plugin.options` as saved: a few text values. Whether the package declares them is not checked here.
pub fn valid_options(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.len() <= MAX_OPTIONS && o.iter().all(|(k, v)| util::is_match(OPTION_KEY_RX, k) && v.as_str().is_some_and(valid_value)))
}

/// Why the plugin delivered nothing (more). Texts are already redacted and clipped.
#[derive(Debug)]
pub(super) struct Failure { pub state: String, pub message: String, pub hint: String, pub commands: Vec<String>, pub choices: Box<Value> }
impl Failure {
    pub(super) fn new(message: String) -> Self { Self { state: "plugin_error".into(), message, hint: String::new(), commands: vec![], choices: Box::new(json!({})) } }
    pub(super) fn text(&self) -> String { if self.hint.is_empty() { self.message.clone() } else { format!("{} — {}", self.message, self.hint) } }
}

pub(super) fn owner_lines(v: &Value) -> Vec<String> { arr(v).iter().map(|x| owner_text(x, 500)).filter(|x| !x.is_empty()).take(10).collect() }
pub(super) fn plugin_warnings(v: &Value) -> Vec<String> { arr(v).iter().filter_map(Value::as_str).map(|w| diagnostic(w, 200)).filter(|w| !w.is_empty()).take(10).collect() }

pub(super) struct Host<'a> { root: &'a Path, argv: Vec<String>, state_dir: PathBuf, keys: Vec<String>, pub id_prefix: &'static str }
impl<'a> Host<'a> {
    /// The installed plugin; `options` are the saved or draft values.
    pub(super) fn installed(root: &'a Path, options: &Value) -> std::result::Result<Self, Failure> {
        let app = install::installed(root).ok_or_else(|| Failure::new(i18n::t(root, "plugin.not_installed", &[])))?;
        Self::of(root, &app, options)
    }
    fn of(root: &'a Path, app: &Installed, options: &Value) -> std::result::Result<Self, Failure> {
        Self::new(root, &app.program, &app.options, options).map(|host| Self { id_prefix: app.id_prefix, ..host })
    }
    /// The plugin with its saved options, for an optional subcommand; `None` unless WeChat and the plugin are switched on
    /// and the package declares it.
    pub(super) fn capable(root: &'a Path, capability: &str) -> Option<std::result::Result<Self, Failure>> {
        let wechat = &util::read_json(&root.join("config/sources.json"))["wechat"];
        if wechat["enabled"] != true || !enabled(wechat) { return None; }
        let app = install::installed(root)?;
        app.capabilities.iter().any(|c| c == capability).then(|| Self::of(root, &app, &wechat["plugin"]["options"]))
    }

    /// `declared` are the package's options; values for anything else are ignored.
    pub(super) fn new(root: &'a Path, program: &Path, declared: &[Value], options: &Value) -> std::result::Result<Self, Failure> {
        let state_dir = root.join(STATE_DIR);
        plugin_package::private_dir(&state_dir).map_err(|e| Failure::new(i18n::t(root, "plugin.state_dir", &[("error", &e.to_string())])))?;
        let keys: Vec<String> = declared.iter().map(|o| s(&o["key"])).collect();
        let args = keys.iter().filter_map(|k| options[k.as_str()].as_str().filter(|v| !v.is_empty() && valid_value(v)).map(|v| format!("--{k}={v}")));
        let argv = std::iter::once(program.to_string_lossy().into_owned()).chain(args).collect();
        Ok(Self { root, argv, state_dir, keys, id_prefix: ID_PREFIXES[0] })
    }

    /// The values a plugin offers for its declared options. Not masked: the chosen one is handed back to the plugin.
    pub(super) fn choices(&self, v: &Value) -> Value {
        let usable = |x: &Value| x.as_str().is_some_and(|x| !x.is_empty() && x.chars().count() <= 200 && !x.contains(char::is_control));
        self.keys.iter().filter(|k| v[k.as_str()].is_array()).map(|k| (k.clone(), json!(arr(&v[k.as_str()]).into_iter().filter(usable).take(20).collect::<Vec<_>>()))).collect::<serde_json::Map<_, _>>().into()
    }

    pub(super) fn tr(&self, key: &str, args: &[(&str, &str)]) -> Failure { Failure::new(i18n::t(self.root, key, args)) }

    /// Runs one subcommand and returns its JSON answer; a structured `error` becomes a [`Failure`]. Output is never
    /// echoed: it may hold messages the privacy policy denies.
    pub(super) fn call(&self, step: &str, secs: f64, input: Option<&str>) -> std::result::Result<Value, Failure> { self.call_in(&self.state_dir, step, secs, input) }
    /// [`Self::call`] with another working directory.
    pub(super) fn call_in(&self, cwd: &Path, step: &str, secs: f64, input: Option<&str>) -> std::result::Result<Value, Failure> {
        let mut argv = self.argv.clone();
        argv.push(step.into());
        let env = BTreeMap::from([
            ("ZENO_COLLECTOR_PROTOCOL".to_string(), "1".to_string()),
            ("ZENO_PLUGIN_STATE_DIR".to_string(), self.state_dir.to_string_lossy().into_owned()),
        ]);
        let strip: Vec<&str> = RUNNER_STRIP_ENV.iter().copied().chain(legacy::ROOT_ENV_NAMES).collect();
        let out = runtime::run_with_env(self.root, &argv, secs, Some(cwd), input, &env, &strip);
        let doc = plugin_package::answer(self.root, step, secs, &out, |raw| serde_json::from_str(raw.trim()).ok()).map_err(Failure::new)?;
        if doc["error"].is_object() {
            let e = &doc["error"];
            let state = e["state"].as_str().filter(|v| CHECK_STATES[1..].contains(v)).unwrap_or("error");
            let mut message = diagnostic(e["message"].as_str().unwrap_or(""), 320);
            if message.is_empty() { message = i18n::t(self.root, "plugin.unnamed_error", &[("step", step)]); }
            return Err(Failure { state: state.into(), message, hint: owner_text(&e["hint"], 500), commands: owner_lines(&e["commands"]),
                choices: Box::new(self.choices(if e["choices"].is_object() { &e["choices"] } else { &doc["choices"] })) });
        }
        Ok(doc)
    }

    /// `{id, label, version}` of a plugin that speaks this protocol for this channel.
    pub(super) fn manifest(&self) -> std::result::Result<Value, Failure> {
        let doc = self.call("manifest", MANIFEST_SECS, None)?;
        for (key, want) in [("protocol", PROTOCOL), ("channel", CHANNEL)] {
            if doc[key] != want { return Err(Failure::new(plugin_package::manifest_mismatch(self.root, key, want, &s(&doc[key])))); }
        }
        let id = doc["id"].as_str().filter(|id| util::is_match(ID_RX, id)).ok_or_else(|| self.tr("plugin.bad_id", &[]))?;
        let label = Some(owner_text(&doc["label"], 80)).filter(|l| !l.is_empty()).unwrap_or_else(|| id.into());
        Ok(json!({"id": id, "label": label, "version": owner_text(&doc["version"], 40)}))
    }
}
