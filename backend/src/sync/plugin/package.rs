//! A plugin package (docs/design/collector-plugins.md §6): the uploaded zip, verified completely before anything of it
//! is written or run.
use super::{super::arr, host::{CHANNEL, ID_RX, PROTOCOL, owner_text}};
use crate::{i18n, util::{self, Result}};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashSet}, env::consts::{ARCH, OS}, io::{Cursor, Read}, path::Path};

pub const MAX_ZIP_BYTES: usize = 64 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_DESCRIPTOR_BYTES: u64 = 64 * 1024;
const MAX_FILES: usize = 64;
pub(super) const MAX_OPTIONS: usize = 8;
pub(super) const OPTION_KEY_RX: &str = r"^[a-z][a-z0-9-]{0,31}\z";
const DESCRIPTOR: &str = "plugin.json";

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// A relative path inside the package: whitelisted characters, no part starts with `.` (so no `..` either).
pub(super) fn valid_path(p: &str) -> bool { p.len() <= 200 && util::is_match(r"^[A-Za-z0-9_-][A-Za-z0-9._-]*(?:/[A-Za-z0-9_-][A-Za-z0-9._-]*)*\z", p) }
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

pub(super) struct PackedFile { pub path: String, pub bytes: Vec<u8>, pub executable: bool }
/// Texts are already clipped for display; `files` holds `plugin.json` too.
pub(super) struct Package {
    pub id: String, pub label: String, pub version: String, pub size: usize, pub sha256: String,
    pub command: String, pub files: Vec<PackedFile>,
    /// `[{key, label, type, help}]`.
    pub options: Vec<Value>,
}
impl Package {
    pub(super) fn open(root: &Path, bytes: &[u8]) -> Result<Self> { Self::open_capped(root, bytes, MAX_UNPACKED_BYTES) }

    pub(super) fn open_capped(root: &Path, bytes: &[u8], max_unpacked: u64) -> Result<Self> {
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
        for (key, want) in [("protocol", PROTOCOL), ("channel", CHANNEL)] {
            if doc[key] != want { return Err(tr("plugin.incompatible", &[("key", key), ("want", want), ("got", &owner_text(&doc[key], 60))])); }
        }
        let one_of = |key: &str, allowed: &[&str]| doc[key].as_str().filter(|v| allowed.contains(v)).ok_or_else(|| bad(key));
        let (os, arch) = (one_of("os", &["macos", "windows", "linux"])?, one_of("arch", &["aarch64", "x86_64"])?);
        if (os, arch) != (OS, ARCH) { return Err(tr("plugin.wrong_system", &[("want", &system_name(os, arch)), ("have", &system_name(OS, ARCH))])); }
        let id = doc["id"].as_str().filter(|id| util::is_match(ID_RX, id)).ok_or_else(|| bad("id"))?.to_string();
        let version = Some(owner_text(&doc["version"], 40)).filter(|v| !v.is_empty()).ok_or_else(|| bad("version"))?;
        let label = Some(owner_text(&doc["label"], 80)).filter(|l| !l.is_empty()).ok_or_else(|| bad("label"))?;
        let options = Self::options(&doc["options"]).ok_or_else(|| bad("options"))?;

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
        Ok(Self { id, label, version, size: bytes.len(), sha256: util::sha256(bytes, 64), command, files, options })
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

    /// What the owner confirms before installing.
    pub(super) fn view(&self) -> Value { json!({"id": self.id, "label": self.label, "version": self.version, "size": self.size, "sha256": self.sha256}) }
}
