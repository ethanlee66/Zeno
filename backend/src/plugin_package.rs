//! Plugin packages (docs/design/collector-plugins.md §6), for collectors (`sync::plugin`) and task runners
//! (`runners::package`): the uploaded zip, verified completely before anything of it is written or run, the version
//! folders it is unpacked to, and the masking of what a plugin says.
use crate::{events, i18n, platform, runtime, sync::arr, util::{self, Result}, wechat_policy};
use chrono::Local;
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashSet}, env::consts::{ARCH, OS}, fs, io::{self, Cursor, Read, Write}, path::{Path, PathBuf}};

pub(crate) const COLLECTOR_PROTOCOL: &str = "zeno-collector-v1";
pub(crate) const COLLECTOR_CHANNEL: &str = "wechat";
pub(crate) const RUNNER_PROTOCOL: &str = "zeno-runner-v1";
/// A plugin id, in `plugin.json` and in the `manifest` answer.
pub(crate) const ID_RX: &str = r"^[a-z0-9][a-z0-9-]{0,47}\z";

pub const MAX_ZIP_BYTES: usize = 64 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_DESCRIPTOR_BYTES: u64 = 64 * 1024;
const MAX_FILES: usize = 64;
pub(crate) const MAX_OPTIONS: usize = 8;
pub(crate) const OPTION_KEY_RX: &str = r"^[a-z][a-z0-9-]{0,31}\z";
/// Prefixes a collector's message ids may get; the first one when the package names none.
pub(crate) const ID_PREFIXES: [&str; 2] = ["wx4", "wx3"];
/// Optional subcommands of a collector; a package may name others, which are ignored.
const CAPABILITIES: [&str; 2] = ["fetch", "search"];
const DESCRIPTOR: &str = "plugin.json";
/// Names the active version, next to the version folders.
pub(crate) const CURRENT: &str = "current.json";
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// What a package extends; each kind is installed in its own place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Collector, Runner }
impl Kind {
    fn protocol(self) -> &'static str { match self { Self::Collector => COLLECTOR_PROTOCOL, Self::Runner => RUNNER_PROTOCOL } }
    /// The other kind, and where the owner installs it.
    fn other(self) -> (Self, &'static str) { match self { Self::Collector => (Self::Runner, "plugin.is_runner"), Self::Runner => (Self::Collector, "plugin.is_collector") } }
}

/// Diagnostics written by the plugin (stderr, messages): secrets masked, one line, clipped.
pub(crate) fn diagnostic(raw: &str, limit: usize) -> String { events::redact(&wechat_policy::redact(raw, "standard"), limit) }
/// Text meant for the owner to read or copy: secret-looking values masked, links kept, control characters dropped.
pub(crate) fn owner_text(v: &Value, limit: usize) -> String {
    let raw: String = v.as_str().unwrap_or("").chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    util::clip(util::redact_secret_patterns(raw.trim()).trim(), limit)
}
/// The JSON object one subcommand printed, or why there is none. Stdout is never quoted: it may hold private content.
pub(crate) fn answer(root: &Path, step: &str, secs: f64, out: &runtime::Output, parse: fn(&str) -> Option<Value>) -> Result<Value> {
    let tr = |key: &str, args: &[(&str, &str)]| i18n::t(root, key, args);
    if out.code == 124 && out.stdout.is_empty() && out.stderr.starts_with("timeout after") {
        return Err(tr("plugin.timeout", &[("step", step), ("secs", &format!("{secs:.0}"))]));
    }
    if out.code != 0 {
        let detail = diagnostic(&out.stderr, 320);
        return Err(tr("plugin.exit", &[("step", step), ("code", &out.code.to_string()), ("detail", if detail.is_empty() { "-" } else { &detail })]));
    }
    if out.stdout.len() > MAX_OUTPUT_BYTES { return Err(tr("plugin.too_large", &[("step", step)])); }
    parse(&out.stdout).filter(Value::is_object).ok_or_else(|| tr("plugin.not_json", &[("step", step)]))
}
pub(crate) fn manifest_mismatch(root: &Path, key: &str, want: &str, got: &str) -> String {
    i18n::t(root, "plugin.manifest_mismatch", &[("key", key), ("want", want), ("got", &owner_text(&json!(got), 60))])
}

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// A relative path inside the package: whitelisted characters, no part starts with `.` (so no `..` either).
pub(crate) fn valid_path(p: &str) -> bool { p.len() <= 200 && util::is_match(r"^[A-Za-z0-9_-][A-Za-z0-9._-]*(?:/[A-Za-z0-9_-][A-Za-z0-9._-]*)*\z", p) }
/// What macOS adds when a folder is zipped again.
fn junk(name: &str) -> bool { name.split('/').any(|p| p == "__MACOSX" || p == ".DS_Store" || p.starts_with("._")) }
fn system_name(os: &str, arch: &str) -> String {
    let os_name = match os { "macos" => "macOS", "windows" => "Windows", "linux" => "Linux", other => other };
    let arch_name = match (os, arch) { ("macos", "aarch64") => "Apple silicon", ("macos", "x86_64") => "Intel", (_, "aarch64") => "ARM64", (_, "x86_64") => "x64", (_, other) => other };
    format!("{os_name} ({arch_name})")
}
/// One entry, read through `take`: the sizes a zip declares are not trusted. Errors are i18n keys.
fn read_entry(zip: &mut Archive, index: usize, cap: u64) -> std::result::Result<Vec<u8>, &'static str> {
    let mut out = vec![];
    zip.by_index(index).map_err(|_| "plugin.not_zip")?.take(cap + 1).read_to_end(&mut out).map_err(|_| "plugin.not_zip")?;
    if out.len() as u64 > cap { Err("plugin.unpacked_too_large") } else { Ok(out) }
}

pub(crate) struct PackedFile { pub path: String, pub bytes: Vec<u8>, pub executable: bool }
/// Texts are already clipped for display; `files` holds `plugin.json` too.
pub(crate) struct Package {
    kind: Kind,
    pub id: String, pub label: String, pub version: String, pub size: usize, pub sha256: String,
    pub command: String, pub files: Vec<PackedFile>,
    /// `[{key, label, type, help}]`; collectors only.
    pub options: Vec<Value>,
    /// One of [`ID_PREFIXES`], and the [`CAPABILITIES`] it declares; collectors only.
    pub id_prefix: &'static str, pub capabilities: Vec<&'static str>,
}
impl Package {
    pub(crate) fn open(root: &Path, kind: Kind, bytes: &[u8]) -> Result<Self> { Self::open_capped(root, kind, bytes, MAX_UNPACKED_BYTES) }

    pub(crate) fn open_capped(root: &Path, kind: Kind, bytes: &[u8], max_unpacked: u64) -> Result<Self> {
        let tr = |key: &str, args: &[(&str, &str)]| i18n::t(root, key, args);
        let bad = |field: &str| tr("plugin.bad_descriptor", &[("field", field)]);
        let about = |key: &str, path: &str| tr(key, &[("path", &owner_text(&json!(path), 120))]);
        if bytes.len() > MAX_ZIP_BYTES { return Err(tr("plugin.zip_too_large", &[])); }
        let mut zip = Archive::new(Cursor::new(bytes)).map_err(|_| tr("plugin.not_zip", &[]))?;
        let mut entries = BTreeMap::new();
        for i in 0..zip.len() {
            let name = zip.name_for_index(i).and_then(|n| n.ok()).ok_or_else(|| tr("plugin.not_zip", &[]))?.into_owned();
            if !name.ends_with('/') && !junk(&name) { entries.insert(name, i); }
        }
        // Unpacked and zipped again: everything sits in one top-level folder.
        if !entries.contains_key(DESCRIPTOR) {
            let top = entries.keys().next().and_then(|n| n.split_once('/')).map(|(top, _)| format!("{top}/")).unwrap_or_default();
            let total = entries.len();
            entries = entries.into_iter().filter_map(|(n, i)| Some((n.strip_prefix(&top)?.to_string(), i))).collect();
            if entries.len() != total || !entries.contains_key(DESCRIPTOR) { return Err(tr("plugin.no_descriptor", &[])); }
        }
        if entries.len() > MAX_FILES + 1 { return Err(tr("plugin.too_many_files", &[])); }

        let raw = read_entry(&mut zip, entries.remove(DESCRIPTOR).unwrap(), MAX_DESCRIPTOR_BYTES).map_err(|k| if k == "plugin.not_zip" { tr(k, &[]) } else { bad("> 64 KB") })?;
        let doc = serde_json::from_slice::<Value>(&raw).ok().filter(Value::is_object).ok_or_else(|| bad("JSON"))?;
        let (other, place) = kind.other();
        if doc["protocol"] == other.protocol() { return Err(tr(place, &[])); }
        for (key, want) in [("protocol", kind.protocol()), ("channel", COLLECTOR_CHANNEL)] {
            if (key != "channel" || kind == Kind::Collector) && doc[key] != want { return Err(tr("plugin.incompatible", &[("key", key), ("want", want), ("got", &owner_text(&doc[key], 60))])); }
        }
        let one_of = |key: &str, allowed: &[&str]| doc[key].as_str().filter(|v| allowed.contains(v)).ok_or_else(|| bad(key));
        let (os, arch) = (one_of("os", &["macos", "windows", "linux"])?, one_of("arch", &["aarch64", "x86_64"])?);
        if (os, arch) != (OS, ARCH) { return Err(tr("plugin.wrong_system", &[("want", &system_name(os, arch)), ("have", &system_name(OS, ARCH))])); }
        let id = doc["id"].as_str().filter(|id| util::is_match(ID_RX, id)).ok_or_else(|| bad("id"))?.to_string();
        let version = Some(owner_text(&doc["version"], 40)).filter(|v| !v.is_empty()).ok_or_else(|| bad("version"))?;
        let label = Some(owner_text(&doc["label"], 80)).filter(|l| !l.is_empty()).ok_or_else(|| bad("label"))?;
        let options = Self::options(&doc["options"]).filter(|o| kind == Kind::Collector || o.is_empty()).ok_or_else(|| bad("options"))?;
        let (mut id_prefix, mut capabilities) = (ID_PREFIXES[0], vec![]);
        if kind == Kind::Collector {
            if !doc["id_prefix"].is_null() { id_prefix = ID_PREFIXES.into_iter().find(|p| doc["id_prefix"] == *p).ok_or_else(|| bad("id_prefix"))?; }
            let named = arr(&doc["capabilities"]);
            if !(doc["capabilities"].is_null() || doc["capabilities"].is_array()) || !named.iter().all(Value::is_string) { return Err(bad("capabilities")); }
            capabilities = CAPABILITIES.into_iter().filter(|c| named.iter().any(|n| n == c)).collect();
        }

        let listed = doc["files"].as_array().filter(|f| (1..=MAX_FILES).contains(&f.len())).ok_or_else(|| bad("files"))?;
        // Names that differ only in case are one file on macOS and Windows.
        let mut taken = HashSet::from([DESCRIPTOR.to_string()]);
        let mut wanted = vec![];
        for f in listed {
            let path = f["path"].as_str().unwrap_or("");
            if !valid_path(path) || !taken.insert(path.to_ascii_lowercase()) { return Err(about("plugin.bad_path", path)); }
            let sha = f["sha256"].as_str().filter(|h| util::is_match(r"^[0-9A-Fa-f]{64}\z", h)).ok_or_else(|| bad("files.sha256"))?;
            if !f["executable"].is_null() && !f["executable"].is_boolean() { return Err(bad("files.executable")); }
            wanted.push((path, sha.to_ascii_lowercase(), f["executable"] == true));
        }
        let command = doc["command"].as_str().filter(|c| wanted.iter().any(|(p, _, exec)| p == c && *exec)).ok_or_else(|| bad("command"))?.to_string();
        // Before anything is decompressed.
        if let Some(extra) = entries.keys().find(|n| !wanted.iter().any(|(p, ..)| p == n)) {
            return Err(about(if valid_path(extra) { "plugin.unlisted_file" } else { "plugin.bad_path" }, extra));
        }
        let mut left = max_unpacked.saturating_sub(raw.len() as u64);
        let mut files = vec![PackedFile { path: DESCRIPTOR.into(), bytes: raw, executable: false }];
        for (path, sha, executable) in wanted {
            let index = *entries.get(path).ok_or_else(|| about("plugin.missing_file", path))?;
            let bytes = read_entry(&mut zip, index, left).map_err(|k| tr(k, &[]))?;
            left -= bytes.len() as u64;
            if util::sha256(&bytes, 64) != sha { return Err(about("plugin.changed_file", path)); }
            files.push(PackedFile { path: path.into(), bytes, executable });
        }
        Ok(Self { kind, id, label, version, size: bytes.len(), sha256: util::sha256(bytes, 64), command, files, options, id_prefix, capabilities })
    }

    fn options(v: &Value) -> Option<Vec<Value>> {
        if !v.is_null() && !v.is_array() { return None; }
        let (list, mut keys) = (arr(v), HashSet::new());
        if list.len() > MAX_OPTIONS { return None; }
        list.iter().map(|o| {
            let key = o["key"].as_str().filter(|k| util::is_match(OPTION_KEY_RX, k) && keys.insert(k.to_string()))?;
            let kind = o["type"].as_str().filter(|t| matches!(*t, "choice" | "text"))?;
            let label = Some(owner_text(&o["label"], 80)).filter(|l| !l.is_empty())?;
            Some(json!({"key": key, "label": label, "type": kind, "help": owner_text(&o["help"], 300)}))
        }).collect()
    }

    /// `sha256` is the value the owner saw and confirmed.
    pub(crate) fn confirmed(&self, root: &Path, sha256: &str) -> Result<()> {
        if self.sha256.eq_ignore_ascii_case(sha256.trim()) { Ok(()) } else { Err(i18n::t(root, "plugin.not_confirmed", &[])) }
    }

    /// What the owner confirms before installing.
    pub(crate) fn view(&self) -> Value { json!({"id": self.id, "label": self.label, "version": self.version, "size": self.size, "sha256": self.sha256}) }
}

pub(crate) fn private_dir(dir: &Path) -> io::Result<()> { fs::create_dir_all(dir)?; platform::set_private_dir(dir); Ok(()) }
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

/// The active version below `app`: its program, its folder's name and `current.json`.
pub(crate) struct Current { pub program: PathBuf, pub dir: String, pub doc: Value }
/// `None` when nothing is installed or the program file is gone.
pub(crate) fn current(app: &Path) -> Option<Current> {
    let doc = util::read_json(&app.join(CURRENT));
    let dir = doc["dir"].as_str().filter(|d| util::is_match(r"^[a-z0-9-]+\z", d))?.to_string();
    let program = app.join(&dir).join(doc["command"].as_str().filter(|c| valid_path(c))?);
    program.is_file().then_some(Current { program, dir, doc })
}
/// Unpacks to a new version folder below `app` and returns its name. Nothing uses it until [`activate`].
pub(crate) fn stage(app: &Path, pkg: &Package) -> io::Result<String> {
    let dir = format!("{}-{}", &pkg.sha256[..12], Local::now().timestamp_millis());
    let target = app.join(&dir);
    private_dir(app)?;
    fs::create_dir(&target)?;
    platform::set_private_dir(&target);
    unpack(pkg, &target).inspect_err(|_| discard(app, &dir))?;
    Ok(dir)
}
pub(crate) fn discard(app: &Path, dir: &str) { let _ = fs::remove_dir_all(app.join(dir)); }
pub(crate) fn activate(app: &Path, pkg: &Package, dir: &str) -> Result<()> {
    let mut doc = json!({"dir": dir, "command": pkg.command, "id": pkg.id, "label": pkg.label, "version": pkg.version, "sha256": pkg.sha256, "installed_at": util::iso_now()});
    if pkg.kind == Kind::Collector { (doc["options"], doc["id_prefix"], doc["capabilities"]) = (json!(pkg.options), json!(pkg.id_prefix), json!(pkg.capabilities)); }
    util::write_private_json(&app.join(CURRENT), &doc)
}
/// Drops every version folder but `dir` and the `previous` one, which a running process may still be using.
pub(crate) fn prune(app: &Path, dir: &str, previous: Option<&str>) {
    for e in fs::read_dir(app).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if util::real_dir(&e.path()) && util::is_match(r"^[0-9a-f]{12}-[0-9]+\z", &name) && name != dir && Some(name.as_str()) != previous { discard(app, &name); }
    }
}
