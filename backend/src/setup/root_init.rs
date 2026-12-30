//! Data-root bootstrap: the skeleton directories, starter files seeded once, and the Zeno-managed agent manuals
//! (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`) kept in sync with the templates embedded in this binary.
//!
//! A managed file starts with [`MARKER`]. Zeno rewrites it (backing up the previous copy) whenever the embedded
//! template changes; deleting the marker line hands the file over to the owner, after which it is never touched.
use crate::base::{i18n::Locale, runtime, util::{self, Result}};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

/// First line of every managed file.
pub const MARKER: &str = "<!-- zeno:managed — edits are overwritten; delete this line to take ownership -->";
/// Directories every data root needs.
pub const SKELETON_DIRS: &[&str] = &["config", "state", "inbox/wechat/queue", "todos", "memory"];
/// Managed file names, in write order.
pub const MANAGED: &[&str] = &["CLAUDE.md", "AGENTS.md", "GEMINI.md"];

const CLAUDE_EN: &str = include_str!("../../../templates/root/en/CLAUDE.md");
const CLAUDE_ZH: &str = include_str!("../../../templates/root/zh-CN/CLAUDE.md");
const POINTER_EN: &str = "# Zeno agent instructions\n\nRead `CLAUDE.md` and `CLAUDE.local.md` in this directory and follow them.\n";
const POINTER_ZH: &str = "# Zeno Agent 指引\n\n请阅读并遵守本目录下的 `CLAUDE.md` 与 `CLAUDE.local.md`。\n";
/// Starter files written by `init-root` only when absent (never updated afterwards).
/// Memory starters come from [`crate::knowledge::memory::starter_files`].
const SEEDS: &[(&str, &str)] = &[
    ("CLAUDE.local.md", include_str!("../../../CLAUDE.local.example.md")),
    ("todos/README.md", include_str!("../../../todos/README.md")),
];

static WARNED: LazyLock<Mutex<BTreeSet<PathBuf>>> = LazyLock::new(|| Mutex::new(BTreeSet::new()));

/// Full content (marker line included) of managed file `name` in `locale`.
pub fn managed_content(name: &str, locale: Locale) -> Option<String> {
    let body = match (name, locale) {
        ("CLAUDE.md", Locale::En) => CLAUDE_EN,
        ("CLAUDE.md", Locale::ZhCn) => CLAUDE_ZH,
        ("AGENTS.md" | "GEMINI.md", Locale::En) => POINTER_EN,
        ("AGENTS.md" | "GEMINI.md", Locale::ZhCn) => POINTER_ZH,
        _ => return None,
    };
    Some(format!("{MARKER}\n{body}"))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (crate::base::util::canonicalize(a), crate::base::util::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Writes or refreshes the managed files in `root` (see the module docs). Skipped entirely when `root` is the code
/// directory (legacy single-dir setup), where `CLAUDE.md` is a tracked contributor file. Returns `{name: outcome}`
/// with outcomes `created` / `updated` / `unchanged` / `unmanaged` / `skipped_code_dir`.
pub fn ensure_managed_files(root: &Path, locale: Locale) -> Result<Value> { ensure_managed_files_in(root, locale, &runtime::code_dir()) }

pub(crate) fn ensure_managed_files_in(root: &Path, locale: Locale, code_dir: &Path) -> Result<Value> {
    let mut out = serde_json::Map::new();
    let skip = same_dir(root, code_dir);
    for name in MANAGED {
        let outcome = if skip { "skipped_code_dir" } else { ensure_one(root, name, locale)? };
        out.insert((*name).into(), json!(outcome));
    }
    Ok(Value::Object(out))
}

fn ensure_one(root: &Path, name: &str, locale: Locale) -> Result<&'static str> {
    let want = managed_content(name, locale).ok_or_else(|| format!("unknown managed file {name}"))?;
    let path = root.join(name);
    let current = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            util::atomic_write(&path, want.as_bytes())?;
            return Ok("created");
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let first = current.split(|b| *b == b'\n').next().unwrap_or_default();
    if String::from_utf8_lossy(first).trim_end() != MARKER {
        if WARNED.lock().map(|mut w| w.insert(path.clone())).unwrap_or(false) {
            eprintln!("zeno: {} has no zeno:managed marker; leaving it as the owner's file", path.display());
        }
        return Ok("unmanaged");
    }
    if current == want.as_bytes() { return Ok("unchanged"); }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%6f");
    util::atomic_write(&root.join(format!("state/backups/{name}.{stamp}")), &current)?;
    util::atomic_write(&path, want.as_bytes())?;
    Ok("updated")
}

/// [`ensure_managed_files`] in the root's effective locale (server startup, locale change); errors are logged only.
pub fn refresh_managed_files(root: &Path) -> Option<Value> {
    ensure_managed_files(root, runtime::locale(root)).map_err(|e| eprintln!("zeno: managed files in {}: {e}", root.display())).ok()
}

/// Creates `root` and the skeleton directories; returns the ones that did not exist (relative, `.` for the root).
pub fn ensure_skeleton(root: &Path) -> Result<Vec<String>> {
    let mut created = vec![];
    for rel in std::iter::once(".").chain(SKELETON_DIRS.iter().copied()) {
        let dir = if rel == "." { root.to_path_buf() } else { root.join(rel) };
        if !dir.is_dir() {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            created.push(rel.to_string());
        }
    }
    Ok(created)
}

/// `zeno-runtime init-root`: idempotent data-root setup. Creates the skeleton, persists `locale` when given, seeds
/// the starter files that are absent and refreshes the managed files. Never creates `config/domains.json` (the root
/// runs on the built-in `personal` pool) or `config/brain.json`, so the console still opens on its first-run welcome.
pub fn init_root(root: &Path, locale: Option<Locale>) -> Result<Value> {
    let mut created = ensure_skeleton(root)?;
    let root = crate::base::util::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if let Some(l) = locale {
        runtime::set_locale(&root, l.as_str())?.map_err(|bad| format!("invalid locale {bad}"))?;
    }
    for (rel, text) in SEEDS.iter().copied().chain(crate::knowledge::memory::starter_files()) {
        let path = root.join(rel);
        if !path.exists() {
            util::atomic_write(&path, text.as_bytes())?;
            created.push(rel.into());
        }
    }
    let locale = runtime::locale(&root);
    let managed = ensure_managed_files(&root, locale)?;
    Ok(json!({"ok": true, "root": root.to_string_lossy(), "locale": locale.as_str(), "created": created, "managed": managed}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backups(root: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(root.join("state/backups")).into_iter().flatten().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn managed_files_follow_marker_rules() {
        let (dir, code) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let r = dir.path();
        // Absent → written, with the marker first and the locale's manual.
        let out = ensure_managed_files_in(r, Locale::En, code.path()).unwrap();
        assert_eq!(out, json!({"CLAUDE.md": "created", "AGENTS.md": "created", "GEMINI.md": "created"}));
        let claude = std::fs::read_to_string(r.join("CLAUDE.md")).unwrap();
        assert!(claude.starts_with(&format!("{MARKER}\n# Zeno Agent Operating Manual")) && claude.contains("zeno-sync"), "{claude}");
        assert!(!claude.contains("backend/target/release"));
        assert!(std::fs::read_to_string(r.join("AGENTS.md")).unwrap().contains("Read `CLAUDE.md` and `CLAUDE.local.md` in this directory"));
        // Identical → no write (mtime and backups untouched).
        let before = std::fs::metadata(r.join("CLAUDE.md")).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(ensure_managed_files_in(r, Locale::En, code.path()).unwrap()["CLAUDE.md"], "unchanged");
        assert_eq!(std::fs::metadata(r.join("CLAUDE.md")).unwrap().modified().unwrap(), before);
        assert!(backups(r).is_empty());
        // Marker + differs (owner edit, or a locale switch) → one backup of the old copy, then rewritten.
        std::fs::write(r.join("AGENTS.md"), format!("{MARKER}\nlocal edit\n")).unwrap();
        let out = ensure_managed_files_in(r, Locale::ZhCn, code.path()).unwrap();
        assert_eq!(out, json!({"CLAUDE.md": "updated", "AGENTS.md": "updated", "GEMINI.md": "updated"}));
        assert!(std::fs::read_to_string(r.join("CLAUDE.md")).unwrap().contains("数据目录"));
        let saved = backups(r);
        assert_eq!(saved.len(), 3, "{saved:?}");
        let agents_backup = saved.iter().find(|n| n.starts_with("AGENTS.md.")).unwrap();
        assert_eq!(std::fs::read_to_string(r.join("state/backups").join(agents_backup)).unwrap(), format!("{MARKER}\nlocal edit\n"));
        // No marker → owner's file, never touched.
        std::fs::write(r.join("GEMINI.md"), "my own rules\n").unwrap();
        assert_eq!(ensure_managed_files_in(r, Locale::En, code.path()).unwrap()["GEMINI.md"], "unmanaged");
        assert_eq!(std::fs::read_to_string(r.join("GEMINI.md")).unwrap(), "my own rules\n");
        assert_eq!(backups(r).len(), 5, "CLAUDE.md and AGENTS.md switched back to en");
    }

    #[test]
    fn managed_files_skip_the_code_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "# contributor guide\n").unwrap();
        let out = ensure_managed_files_in(dir.path(), Locale::En, dir.path()).unwrap();
        assert_eq!(out, json!({"CLAUDE.md": "skipped_code_dir", "AGENTS.md": "skipped_code_dir", "GEMINI.md": "skipped_code_dir"}));
        assert_eq!(std::fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap(), "# contributor guide\n");
        assert!(!dir.path().join("AGENTS.md").exists());
    }

    #[test]
    fn init_root_is_idempotent_and_keeps_first_run() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path().join("ZenoData");
        let first = init_root(&r, Some(Locale::En)).unwrap();
        let created: Vec<&str> = first["created"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for want in [".", "config", "state", "inbox/wechat/queue", "todos", "memory", "CLAUDE.local.md", "todos/README.md"] {
            assert!(created.contains(&want), "{want} in {created:?}");
        }
        assert!(!r.join("briefs").exists());
        assert_eq!((&first["locale"], &first["managed"]["CLAUDE.md"]), (&json!("en"), &json!("created")));
        assert!(crate::knowledge::demo::is_first_run(&r) && !r.join("config/domains.json").exists() && !r.join(".gitignore").exists());
        assert!(crate::knowledge::memory::starter_files().iter().all(|(rel, _)| created.contains(rel) && r.join(rel).is_file()));
        std::fs::write(r.join("CLAUDE.local.md"), "mine\n").unwrap();
        let second = init_root(&r, None).unwrap();
        assert_eq!(second["created"], json!([]));
        assert_eq!(second["managed"], json!({"CLAUDE.md": "unchanged", "AGENTS.md": "unchanged", "GEMINI.md": "unchanged"}));
        assert_eq!(std::fs::read_to_string(r.join("CLAUDE.local.md")).unwrap(), "mine\n");
        assert!(crate::knowledge::demo::is_first_run(&r));
        let cfg = crate::setup::config_api::get(&r).unwrap();
        assert_eq!((&cfg["domains_source"], &cfg["domains"][0]["id"], &cfg["domains"][0]["label"]), (&json!("builtin"), &json!("personal"), &json!("Personal")));
        assert!(!r.join("config/brain.json").exists());
        // Without --locale nothing is persisted, and the seeded README (which quotes `来源：`) is not owner data.
        let bare = dir.path().join("bare");
        init_root(&bare, None).unwrap();
        assert!(!bare.join("config/runtime.json").exists());
        assert_eq!(crate::base::locale::resolve_locale(&bare, &|| None), (Locale::En, runtime::LocaleSource::Default));
    }
}
