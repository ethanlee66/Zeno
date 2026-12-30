//! Check commands of a repository, named in the closing self-check of code task sessions: the owner's list
//! (`config/repos.json` → `verify.gates`) first, else fixed safe presets found in the checkout. Zeno only names them;
//! the session runs them.
use crate::data::{git_tools, records::coding_loop};
use serde_json::Value;
use std::{fs, path::Path};

const MAX_AUTO_GATES: usize = 4;

fn read_package_scripts(dir: &Path) -> Option<serde_json::Map<String, Value>> {
    let raw = git_tools::read_small(dir, "package.json", 1_000_000)?;
    serde_json::from_slice::<Value>(&raw).ok()?["scripts"].as_object().cloned()
}
fn candidate_dirs(wt: &Path, marker: &str) -> Vec<String> {
    let mut out = vec![];
    if git_tools::safe_regular_file(wt, marker).is_some() { out.push(".".to_string()); }
    let mut subs: Vec<String> = fs::read_dir(wt).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| !n.starts_with('.') && !matches!(n.as_str(), "node_modules" | "target" | "dist" | "build" | "vendor"))
        .filter(|n| git_tools::safe_regular_file(&wt.join(n), marker).is_some())
        .collect();
    subs.sort();
    out.extend(subs);
    out
}

/// Fixed safe presets (design §3.2 #2): `scripts/check.sh`, cargo test, package.json `typecheck` / `test`.
/// `windows`: no `scripts/check.sh` preset — Windows cannot execute a shell script directly (os error 193).
fn auto_detect_commands(wt: &Path, windows: bool) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    if !windows && git_tools::safe_regular_file(wt, "scripts/check.sh").is_some() { out.push("./scripts/check.sh".into()); }
    for dir in candidate_dirs(wt, "Cargo.toml").into_iter().take(2) {
        out.push(if dir == "." { "cargo test --no-fail-fast".into() } else { format!("cargo test --no-fail-fast --manifest-path {dir}/Cargo.toml") });
    }
    for dir in candidate_dirs(wt, "package.json").into_iter().take(2) {
        let d = wt.join(&dir);
        let Some(scripts) = read_package_scripts(&d) else { continue };
        let has = |f: &str| d.join(f).is_file() || wt.join(f).is_file();
        let pm = if has("pnpm-lock.yaml") { "pnpm" } else if has("yarn.lock") { "yarn" } else { "npm" };
        for script in ["typecheck", "test"] {
            let Some(body) = scripts.get(script).and_then(Value::as_str) else { continue };
            if body.contains("no test specified") { continue; }
            let at = if dir == "." { String::new() } else { format!(" {} {dir}", match pm { "pnpm" => "--dir", "yarn" => "--cwd", _ => "--prefix" }) };
            out.push(format!("{pm}{at} run {script}"));
        }
    }
    out.truncate(MAX_AUTO_GATES);
    out
}

/// Check commands a code task session runs in its closing self-check (dispatch prompt, computed at approval): the
/// gates registered for the repository (`config/repos.json` → `verify.gates`), else the safe auto-detect presets
/// found in the checkout when auto-detect is allowed. None when the registry is unreadable (its policy may forbid auto-detect).
pub fn check_commands(root: &Path, repo_path: &str) -> Vec<String> {
    let Ok(repo) = crate::data::projects::verify_config_for(root, repo_path) else { return vec![] };
    let cfg = coding_loop::load(root);
    let configured: Vec<String> = repo.as_ref().map(|r| r.gates.iter().filter(|g| g.cmd.first().is_some_and(|c| !c.trim().is_empty()))
        .map(|g| g.cmd.join(" ")).collect()).unwrap_or_default();
    if !configured.is_empty() { return configured; }
    if !repo.and_then(|r| r.allow_auto_detect).unwrap_or(cfg.allow_auto_detect_gates) { return vec![]; }
    auto_detect_commands(Path::new(repo_path), cfg!(windows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_commands_prefer_registered_gates_then_auto_detect() {
        let tmp = crate::base::testkit::root_with_domains(serde_json::json!([{"id": "work", "label": "W", "is_default": true}]));
        let r = tmp.path();
        let repo = r.join("svc");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join("Cargo.toml"), "[package]\n").unwrap();
        let path = repo.to_string_lossy().into_owned();
        assert_eq!(check_commands(r, &path), ["cargo test --no-fail-fast"], "auto-detect when nothing is registered");
        crate::base::util::write_json(&r.join("config/events.json"), &serde_json::json!({"coding_loop": {"allow_auto_detect_gates": false}})).unwrap();
        assert!(check_commands(r, &path).is_empty(), "auto-detect disabled ⇒ no list");
        crate::base::testkit::write_repos(r, serde_json::json!([{"workspace": "work", "name": "svc", "path": repo.to_string_lossy(), "verify": {"gates": [{"name": "unit", "cmd": ["make", "test"]}]}}]));
        assert_eq!(check_commands(r, &path), ["make test"]);
    }

    #[test]
    fn auto_detect_names_subdirectories_and_skips_default_test_scripts() {
        let tmp = crate::base::util::test_root();
        let wt = tmp.path();
        fs::create_dir_all(wt.join("web")).unwrap();
        fs::create_dir_all(wt.join("backend")).unwrap();
        fs::write(wt.join("backend/Cargo.toml"), "[package]\n").unwrap();
        fs::write(wt.join("web/package.json"), r#"{"scripts":{"typecheck":"tsc -b","lint":"eslint .","test":"echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        fs::write(wt.join("web/pnpm-lock.yaml"), "").unwrap();
        assert_eq!(auto_detect_commands(wt, false), ["cargo test --no-fail-fast --manifest-path backend/Cargo.toml", "pnpm --dir web run typecheck"]);
        fs::create_dir_all(wt.join("scripts")).unwrap();
        fs::write(wt.join("scripts/check.sh"), "#!/bin/sh\n").unwrap();
        assert_eq!((auto_detect_commands(wt, false)[0].as_str(), auto_detect_commands(wt, true).len()), ("./scripts/check.sh", 2));
    }
}
