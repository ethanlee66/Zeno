//! Opens a folder in an editor, a terminal or the file manager of this computer. Only apps of the fixed list are launched.
use crate::{base::util, work::actions};
use serde::Serialize;
use serde_json::json;
use std::{path::{Path, PathBuf}, process::Command};

#[derive(Clone, Debug, Serialize)]
pub struct App {
    pub id: &'static str,
    pub name: &'static str,
    /// `editor` | `terminal` | `folder`.
    pub kind: &'static str,
    /// `None`: the file manager.
    #[serde(skip)] bundle: Option<PathBuf>,
}

const KNOWN: [(&str, &str, &str, &[&str]); 16] = [
    ("cursor", "Cursor", "editor", &["Cursor"]),
    ("vscode", "VS Code", "editor", &["Visual Studio Code"]),
    ("zed", "Zed", "editor", &["Zed"]),
    ("windsurf", "Windsurf", "editor", &["Windsurf"]),
    ("antigravity", "Antigravity", "editor", &["Antigravity"]),
    ("sublime", "Sublime Text", "editor", &["Sublime Text"]),
    ("xcode", "Xcode", "editor", &["Xcode"]),
    ("idea", "IntelliJ IDEA", "editor", &["IntelliJ IDEA", "IntelliJ IDEA CE"]),
    ("webstorm", "WebStorm", "editor", &["WebStorm"]),
    ("pycharm", "PyCharm", "editor", &["PyCharm", "PyCharm CE"]),
    ("rustrover", "RustRover", "editor", &["RustRover"]),
    ("goland", "GoLand", "editor", &["GoLand"]),
    ("ghostty", "Ghostty", "terminal", &["Ghostty"]),
    ("iterm", "iTerm", "terminal", &["iTerm"]),
    ("warp", "Warp", "terminal", &["Warp"]),
    ("terminal", "Terminal", "terminal", &["Terminal"]),
];

/// The installed apps, editors first; the file manager is always there and comes last.
pub fn installed() -> Vec<App> {
    if !cfg!(target_os = "macos") { return apps_in(&[]); }
    apps_in(&["/Applications".into(), util::home_dir().join("Applications"), "/System/Applications".into(), "/System/Applications/Utilities".into()])
}
fn apps_in(dirs: &[PathBuf]) -> Vec<App> {
    let mut out: Vec<App> = KNOWN.iter().filter_map(|(id, name, kind, bundles)| {
        let bundle = bundles.iter().flat_map(|b| dirs.iter().map(move |d| d.join(format!("{b}.app")))).find(|p| p.is_dir())?;
        Some(App { id, name, kind, bundle: Some(bundle) })
    }).collect();
    let folder = if cfg!(target_os = "macos") { "Finder" } else if cfg!(target_os = "windows") { "Explorer" } else { "Files" };
    out.push(App { id: "folder", name: folder, kind: "folder", bundle: None });
    out
}

pub fn open(app: &App, dir: &Path) -> bool {
    match &app.bundle {
        Some(bundle) => Command::new("/usr/bin/open").arg("-a").arg(bundle).arg(dir).output().is_ok_and(|o| o.status.success()),
        None => actions::open_local_file(&json!({"path": dir.to_string_lossy()})).0 == 200,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_apps_are_offered_and_the_folder_comes_last() {
        let tmp = util::test_root();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        for d in [a.join("Terminal.app"), b.join("IntelliJ IDEA CE.app"), b.join("Visual Studio Code.app"), b.join("Notes.app")] { std::fs::create_dir_all(d).unwrap(); }
        let ids = |dirs: &[PathBuf]| apps_in(dirs).iter().map(|a| (a.id, a.kind)).collect::<Vec<_>>();
        assert_eq!(ids(&[a, b]), [("vscode", "editor"), ("idea", "editor"), ("terminal", "terminal"), ("folder", "folder")]);
        assert_eq!(ids(&[]), [("folder", "folder")]);
    }
}
