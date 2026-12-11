//! Pre-rename deployments keep working: the binaries still honor the legacy `JARVIS_ROOT` env var (docs/MIGRATING.md).
use std::process::Command;

fn domains_root(label: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    let cfg = format!(r##"{{"version":1,"domains":[{{"id":"personal","label":"{label}","is_default":true,"color":"#d97706"}}]}}"##);
    std::fs::write(root.path().join("config/domains.json"), cfg).unwrap();
    root
}

fn domains_json(envs: &[(&str, &std::path::Path)]) -> (String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zeno-domains"));
    cmd.arg("--json").env_remove("ZENO_ROOT").env_remove("JARVIS_ROOT");
    for (k, v) in envs { cmd.env(k, v); }
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn legacy_root_env_still_selects_the_data_root() {
    let (legacy, current) = (domains_root("LegacyRootDomain"), domains_root("CurrentRootDomain"));
    let (out, err) = domains_json(&[("JARVIS_ROOT", legacy.path())]);
    assert!(out.contains("LegacyRootDomain"), "{out}");
    assert!(err.contains("deprecated") && err.contains("ZENO_ROOT"), "{err}");
    let (out, err) = domains_json(&[("JARVIS_ROOT", legacy.path()), ("ZENO_ROOT", current.path())]);
    assert!(out.contains("CurrentRootDomain") && !err.contains("deprecated"), "{out}{err}");
}
