//! Risk tiering (T0–T3), sensitive-path matching, gate planning and gate-poisoning defence (design §3.2).
//! Host config (`config/repos.json`) outranks the repo; auto-detect only maps to fixed safe presets and never
//! runs a script the current diff touched without the owner's explicit trust (bound to that exact diff).
use super::{config::CodingLoopConfig, git_snap::Snapshot};
use crate::projects::RepoVerifyConfig;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, path::Path};

pub const DEFAULT_SENSITIVE: &[&str] = &[
    "**/auth/**", "**/*permission*", "**/*policy*", "**/*guard*", "**/domain_guard*",
    "**/billing/**", "**/payment/**", "**/*pricing*", "**/*quota*",
    "**/migrations/**", "**/schema*", "**/*.sql",
    "**/contracts/**", "**/proto/**", "**/openapi*",
    ".github/**", ".gitlab-ci*", "**/deploy/**", "**/k8s/**", "Dockerfile*", "scripts/check*", "package.json", "Cargo.toml",
];
/// Build / test / CI definitions: touching any of them is tier-③ T3 (the gate itself may have changed).
pub const SCRIPT_PATTERNS: &[&str] = &[
    ".github/**", ".gitlab-ci*", "Makefile", "makefile", "GNUmakefile", "Justfile", "justfile", "build.rs", "scripts/**",
    "package.json", "Cargo.toml", ".cargo/**", "*.sh", "vite.config.*", "vitest.config.*", "jest.config.*",
    "tox.ini", "noxfile.py", "pytest.ini", "conftest.py", "setup.py", "pyproject.toml",
];
const T1_MAX_FILES: usize = 3;
const T1_MAX_LINES: u64 = 120;
const T3_MIN_FILES: usize = 15;
const T3_MIN_LINES: u64 = 600;
const MAX_AUTO_GATES: usize = 4;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GatePlan {
    pub name: String,
    pub cmd: Vec<String>,
    pub timeout_secs: u64,
    pub source: String,
    /// Set when the gate must not run automatically (script touched by this diff, not trusted).
    pub paused: Option<String>,
    /// Set when the gate cannot run meaningfully here (e.g. dependencies not installed): inconclusive, never a failure.
    pub skip: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Assessment { pub tier: String, pub reasons: Vec<String>, pub gates: Vec<GatePlan>, pub notes: Vec<String>, pub sensitive: Vec<String> }

fn seg_match(pat: &[u8], s: &[u8]) -> bool {
    match (pat.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => seg_match(&pat[1..], s) || (!s.is_empty() && seg_match(pat, &s[1..])),
        (Some(b'?'), Some(_)) => seg_match(&pat[1..], &s[1..]),
        (Some(p), Some(c)) if p.eq_ignore_ascii_case(c) => seg_match(&pat[1..], &s[1..]),
        _ => false,
    }
}
fn path_match(pat: &[&str], path: &[&str]) -> bool {
    match pat.first() {
        None => path.is_empty(),
        Some(&"**") => path_match(&pat[1..], path) || (!path.is_empty() && path_match(pat, &path[1..])),
        Some(p) => !path.is_empty() && seg_match(p.as_bytes(), path[0].as_bytes()) && path_match(&pat[1..], &path[1..]),
    }
}
/// gitignore-like glob: `**` spans directories, `*`/`?` stay within a segment; a pattern without `/` matches the
/// file name at any depth.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let (pat, p) = (pattern.trim().trim_start_matches("./").trim_start_matches('/'), path.trim().trim_start_matches("./"));
    if pat.is_empty() { return false; }
    let segs: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    if !pat.contains('/') { return segs.last().is_some_and(|n| seg_match(pat.as_bytes(), n.as_bytes())); }
    path_match(&pat.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>(), &segs)
}
fn first_hit<'a>(patterns: impl IntoIterator<Item = &'a str>, path: &str) -> Option<&'a str> { patterns.into_iter().find(|p| glob_match(p, path)) }

fn tier_rank(t: &str) -> u8 { match t.trim().to_ascii_uppercase().as_str() { "T0" => 0, "T1" => 1, "T2" => 2, "T3" => 3, _ => 0 } }
fn tier_name(r: u8) -> String { format!("T{r}") }

/// Why running `cmd` could execute code this diff modified (gate poisoning), or `None`.
pub fn gate_poison_reason(cmd: &[String], changed: &[String]) -> Option<String> {
    let base = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let changed_named = |names: &[&str]| changed.iter().find(|c| names.contains(&base(c).as_str())).cloned();
    for arg in cmd {
        let a = arg.trim_start_matches("./");
        if !a.is_empty() && !arg.starts_with('/') && !arg.starts_with('-') && changed.iter().any(|c| c == a || a.starts_with(&format!("{c}/"))) {
            return Some(format!("门禁调用的脚本 `{a}` 在本次改动中被修改"));
        }
    }
    let prog = base(cmd.first().map(String::as_str).unwrap_or(""));
    let hit = match prog.as_str() {
        "npm" | "pnpm" | "yarn" | "npx" | "bun" | "node" => changed_named(&["package.json"]),
        "make" | "gmake" => changed_named(&["Makefile", "makefile", "GNUmakefile"]),
        "just" => changed_named(&["Justfile", "justfile"]),
        "cargo" => changed_named(&["Cargo.toml", "build.rs"]).or_else(|| changed.iter().find(|c| c.starts_with(".cargo/") || c.contains("/.cargo/")).cloned()),
        "python" | "python3" | "pytest" | "tox" | "nox" | "uv" | "poetry" =>
            changed_named(&["pyproject.toml", "setup.py", "setup.cfg", "tox.ini", "noxfile.py", "pytest.ini", "conftest.py"]),
        _ => None,
    };
    hit.map(|f| format!("`{prog}` 会读取本次改动修改过的构建定义 `{f}`"))
}

fn read_package_scripts(dir: &Path) -> Option<serde_json::Map<String, Value>> {
    let raw = super::git_snap::read_small(dir, "package.json", 1_000_000)?;
    serde_json::from_slice::<Value>(&raw).ok()?["scripts"].as_object().cloned()
}
fn candidate_dirs(wt: &Path, marker: &str) -> Vec<String> {
    let mut out = vec![];
    if super::git_snap::safe_regular_file(wt, marker).is_some() { out.push(".".to_string()); }
    let mut subs: Vec<String> = fs::read_dir(wt).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| !n.starts_with('.') && !matches!(n.as_str(), "node_modules" | "target" | "dist" | "build" | "vendor"))
        .filter(|n| super::git_snap::safe_regular_file(&wt.join(n), marker).is_some())
        .collect();
    subs.sort();
    out.extend(subs);
    out
}

/// Fixed safe presets (design §3.2 #2): cargo test, package.json `typecheck` / `test`, unmodified `scripts/check.sh`.
pub fn auto_detect_gates(wt: &Path, timeout: u64) -> Vec<GatePlan> { auto_detect_gates_for(wt, timeout, cfg!(windows)) }

/// `windows`: no `scripts/check.sh` preset — Windows cannot execute a shell script directly (os error 193).
fn auto_detect_gates_for(wt: &Path, timeout: u64, windows: bool) -> Vec<GatePlan> {
    let mut out = vec![];
    let mk = |name: String, cmd: Vec<&str>| GatePlan { name, cmd: cmd.into_iter().map(str::to_string).collect(), timeout_secs: timeout, source: "auto".into(), ..Default::default() };
    if !windows && super::git_snap::safe_regular_file(wt, "scripts/check.sh").is_some() { out.push(mk("check".into(), vec!["./scripts/check.sh"])); }
    for dir in candidate_dirs(wt, "Cargo.toml").into_iter().take(2) {
        let manifest = format!("{dir}/Cargo.toml");
        let mut cmd = vec!["cargo", "test", "--no-fail-fast"];
        if dir != "." { cmd.extend(["--manifest-path", manifest.as_str()]); }
        out.push(mk(if dir == "." { "cargo-test".into() } else { format!("cargo-test:{dir}") }, cmd));
    }
    for dir in candidate_dirs(wt, "package.json").into_iter().take(2) {
        let d = wt.join(&dir);
        let Some(scripts) = read_package_scripts(&d) else { continue };
        let has = |f: &str| d.join(f).is_file() || wt.join(f).is_file();
        let pm = if has("pnpm-lock.yaml") { "pnpm" } else if has("yarn.lock") { "yarn" } else { "npm" };
        for script in ["typecheck", "test"] {
            let Some(body) = scripts.get(script).and_then(Value::as_str) else { continue };
            if body.contains("no test specified") { continue; }
            let mut cmd = vec![pm.to_string()];
            if dir != "." { cmd.extend([match pm { "pnpm" => "--dir", "yarn" => "--cwd", _ => "--prefix" }.to_string(), dir.clone()]); }
            cmd.extend(["run".to_string(), script.to_string()]);
            let skip = (!d.join("node_modules").is_dir()).then(|| format!("依赖未安装（{dir}/node_modules 缺失），未运行"));
            out.push(GatePlan { name: if dir == "." { script.to_string() } else { format!("{script}:{dir}") }, cmd, timeout_secs: timeout, source: "auto".into(), skip, ..Default::default() });
        }
    }
    out.truncate(MAX_AUTO_GATES);
    out
}

/// Check commands a code task session runs in its closing self-check (dispatch prompt, computed at approval): the
/// gates registered for the repository (`config/repos.json` → `verify.gates`), else the safe auto-detect presets
/// found in the checkout when auto-detect is allowed. Same plan the post-session gates use, so the session runs what
/// Zeno will run. None when the registry is unreadable (its policy may forbid auto-detect).
pub fn check_commands(root: &Path, repo_path: &str) -> Vec<String> {
    let Ok(repo) = crate::projects::verify_config_for(root, repo_path) else { return vec![] };
    let cfg = super::config::load(root);
    let configured: Vec<String> = repo.as_ref().map(|r| r.gates.iter().filter(|g| g.cmd.first().is_some_and(|c| !c.trim().is_empty()))
        .map(|g| g.cmd.join(" ")).collect()).unwrap_or_default();
    if !configured.is_empty() { return configured; }
    if !repo.and_then(|r| r.allow_auto_detect).unwrap_or(cfg.allow_auto_detect_gates) { return vec![]; }
    auto_detect_gates(Path::new(repo_path), cfg.gate_timeout_secs).into_iter().map(|g| g.cmd.join(" ")).collect()
}

/// Tier + reasons + gate plan for a non-empty snapshot. `trusted` = the owner trusted modified scripts for this
/// exact diff.
pub fn assess(snap: &Snapshot, repo: Option<&RepoVerifyConfig>, cfg: &CodingLoopConfig, trusted: bool) -> Assessment {
    let mut a = Assessment::default();
    if snap.is_empty() {
        a.tier = "T0".into();
        a.reasons.push("无代码改动（纯排查/调研会话）".into());
        return a;
    }
    let changed = snap.changed_paths();
    let (files, lines) = (changed.len(), snap.changed_lines());
    a.reasons.push(format!("改动 {files} 个文件（+{}/-{}）{}", snap.diff.insertions, snap.diff.deletions,
        if snap.dirty.is_empty() { String::new() } else { format!("，其中 {} 个未提交", snap.dirty.len()) }));
    let extra: Vec<&str> = repo.map(|r| r.sensitive_paths.iter().map(String::as_str).collect()).unwrap_or_default();
    let sensitive: Vec<String> = changed.iter()
        .filter_map(|p| first_hit(DEFAULT_SENSITIVE.iter().copied().chain(extra.iter().copied()), p).map(|pat| format!("{p}（{pat}）")))
        .collect();
    let scripts: Vec<&String> = changed.iter().filter(|p| first_hit(SCRIPT_PATTERNS.iter().copied(), p).is_some()).collect();
    a.sensitive = changed.iter().filter(|p| first_hit(DEFAULT_SENSITIVE.iter().copied().chain(extra.iter().copied()), p).is_some()).cloned().collect();

    // Gate plan: host config first, else safe auto-detect presets.
    let gate_timeout = cfg.gate_timeout_secs;
    let configured: Vec<GatePlan> = repo.map(|r| r.gates.iter().filter(|g| !g.cmd.is_empty() && !g.cmd[0].trim().is_empty()).enumerate().map(|(i, g)| GatePlan {
        name: if g.name.trim().is_empty() { format!("gate-{}", i + 1) } else { g.name.trim().into() },
        cmd: g.cmd.clone(), timeout_secs: g.timeout_secs.unwrap_or(gate_timeout).clamp(10, 1800), source: "config".into(), ..Default::default()
    }).collect()).unwrap_or_default();
    let auto_ok = repo.and_then(|r| r.allow_auto_detect).unwrap_or(cfg.allow_auto_detect_gates);
    a.gates = if !configured.is_empty() { configured } else if auto_ok { auto_detect_gates(&snap.worktree_path, gate_timeout) } else { vec![] };
    if a.gates.is_empty() { a.notes.push("未登记门禁命令且未探测到安全预设，本轮没有确定性门禁实测".into()); }
    let mut paused_any = false;
    for g in a.gates.iter_mut() {
        if let Some(reason) = gate_poison_reason(&g.cmd, &changed) {
            if trusted { a.notes.push(format!("门禁 `{}`：{reason}，主人已确认信任本次改动后运行", g.name)); }
            else { g.paused = Some(format!("{reason}，已暂停自动执行，请核对脚本 diff 后再信任运行")); paused_any = true; }
        }
    }

    let mut rank = if files <= T1_MAX_FILES && lines <= T1_MAX_LINES && sensitive.is_empty() { 1 } else { 2 };
    if !sensitive.is_empty() { rank = 3; a.reasons.push(format!("命中敏感路径：{}", sensitive.iter().take(5).cloned().collect::<Vec<_>>().join("、"))); }
    if files > T3_MIN_FILES || lines > T3_MIN_LINES { rank = 3; a.reasons.push(format!("改动规模超阈值（>{T3_MIN_FILES} 文件或 >{T3_MIN_LINES} 行）")); }
    if !scripts.is_empty() { rank = 3; a.reasons.push(format!("修改了构建/测试/CI 定义：{}", scripts.iter().take(5).map(|s| s.as_str()).collect::<Vec<_>>().join("、"))); }
    if paused_any { rank = 3; a.reasons.push("门禁脚本被本次改动修改，已暂停自动执行（防门禁投毒）".into()); }
    if let Some(min) = repo.and_then(|r| r.min_tier.as_deref()).filter(|m| tier_rank(m) > rank) {
        rank = tier_rank(min);
        a.reasons.push(format!("仓库策略强制 min_tier={}", tier_name(rank)));
    }
    a.tier = tier_name(rank);
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::git_snap::{DiffStats, DirtyFile, FileStat};

    fn snap(files: &[(&str, u64)], dirty: &[&str], wt: &Path) -> Snapshot {
        let files: Vec<FileStat> = files.iter().map(|(p, n)| FileStat { path: (*p).into(), insertions: Some(*n), deletions: Some(0) }).collect();
        let ins = files.iter().map(|f| f.insertions.unwrap()).sum();
        Snapshot {
            worktree_path: wt.into(), is_git: true, diff: DiffStats { total_files: files.len(), files, insertions: ins, deletions: 0 },
            dirty: dirty.iter().map(|p| DirtyFile { path: (*p).into(), code: " M".into() }).collect(), ..Default::default()
        }
    }
    fn cfg() -> CodingLoopConfig { super::super::config::from_value(&Value::Null) }

    #[test]
    fn glob_semantics() {
        for (pat, path, exp) in [
            ("**/auth/**", "src/auth/login.rs", true), ("**/auth/**", "auth/x.rs", true), ("**/auth/**", "src/oauth.rs", false),
            ("**/*permission*", "src/permissions.rs", true), ("package.json", "web/package.json", true), ("Cargo.toml", "Cargo.toml", true),
            (".github/**", ".github/workflows/ci.yml", true), ("scripts/check*", "scripts/check.sh", true), ("scripts/check*", "x/scripts/check.sh", false),
            ("Dockerfile*", "deploy/Dockerfile.prod", true), ("**/*.sql", "db/001.sql", true), ("src/auth/**", "src/authz/a.rs", false),
        ] { assert_eq!(glob_match(pat, path), exp, "{pat} vs {path}"); }
    }

    #[test]
    fn tiers_t0_to_t3() {
        let tmp = crate::util::test_root();
        let wt = tmp.path();
        let c = cfg();
        assert_eq!(assess(&snap(&[], &[], wt), None, &c, false).tier, "T0");
        assert_eq!(assess(&snap(&[("src/a.rs", 20), ("README.md", 5)], &[], wt), None, &c, false).tier, "T1");
        assert_eq!(assess(&snap(&[("src/a.rs", 200)], &[], wt), None, &c, false).tier, "T2");
        assert_eq!(assess(&snap(&[("a.rs", 1), ("b.rs", 1), ("c.rs", 1), ("d.rs", 1)], &[], wt), None, &c, false).tier, "T2");
        let t3 = assess(&snap(&[("src/auth/token.rs", 3)], &[], wt), None, &c, false);
        assert!(t3.tier == "T3" && t3.reasons.iter().any(|r| r.contains("敏感路径")));
        let many: Vec<(String, u64)> = (0..16).map(|i| (format!("f{i}.rs"), 1)).collect();
        let many_ref: Vec<(&str, u64)> = many.iter().map(|(p, n)| (p.as_str(), *n)).collect();
        assert_eq!(assess(&snap(&many_ref, &[], wt), None, &c, false).tier, "T3");
        assert_eq!(assess(&snap(&[("src/a.rs", 700)], &[], wt), None, &c, false).tier, "T3");
        assert_eq!(assess(&snap(&[("Makefile", 1)], &[], wt), None, &c, false).tier, "T3");
        let repo = RepoVerifyConfig { min_tier: Some("T2".into()), sensitive_paths: vec!["lib/money/**".into()], ..Default::default() };
        assert_eq!(assess(&snap(&[("src/a.rs", 2)], &[], wt), Some(&repo), &c, false).tier, "T2");
        assert_eq!(assess(&snap(&[("lib/money/x.rs", 2)], &[], wt), Some(&repo), &c, false).tier, "T3");
        // Dirty-only change still counts (not T0).
        assert_eq!(assess(&snap(&[], &["src/a.rs"], wt), None, &c, false).tier, "T1");
    }

    #[test]
    fn modified_gate_scripts_pause_and_force_t3_until_trusted() {
        let tmp = crate::util::test_root();
        let wt = tmp.path();
        fs::create_dir_all(wt.join("scripts")).unwrap();
        fs::write(wt.join("scripts/check.sh"), "#!/bin/sh\n").unwrap();
        fs::write(wt.join("Cargo.toml"), "[package]\n").unwrap();
        let c = cfg();
        let clean = assess(&snap(&[("src/lib.rs", 5)], &[], wt), None, &c, false);
        assert!(clean.tier == "T1" && clean.gates.iter().all(|g| g.paused.is_none()));
        assert_eq!(clean.gates.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["check", "cargo-test"]);
        let names = |windows| auto_detect_gates_for(wt, 60, windows).into_iter().map(|g| g.name).collect::<Vec<_>>();
        assert_eq!((names(false), names(true)), (vec!["check".to_string(), "cargo-test".into()], vec!["cargo-test".to_string()]));
        let poisoned = assess(&snap(&[("scripts/check.sh", 2)], &[], wt), None, &c, false);
        assert!(poisoned.tier == "T3" && poisoned.gates[0].paused.is_some() && poisoned.gates[1].paused.is_none());
        let build = assess(&snap(&[("build.rs", 2)], &[], wt), None, &c, false);
        assert!(build.tier == "T3" && build.gates[1].paused.as_deref().unwrap().contains("build.rs"));
        assert!(assess(&snap(&[("scripts/check.sh", 2)], &[], wt), None, &c, true).gates.iter().all(|g| g.paused.is_none()));
        let repo = RepoVerifyConfig { gates: vec![crate::projects::VerifyGate { name: "web".into(), cmd: vec!["pnpm".into(), "run".into(), "test".into()], timeout_secs: Some(5) }], ..Default::default() };
        let cfg_gate = assess(&snap(&[("web/package.json", 1)], &[], wt), Some(&repo), &c, false);
        assert!(cfg_gate.gates.len() == 1 && cfg_gate.gates[0].source == "config" && cfg_gate.gates[0].timeout_secs == 10 && cfg_gate.gates[0].paused.is_some());
        assert!(gate_poison_reason(&["bash".into(), "ci/run.sh".into()], &["ci/run.sh".into()]).is_some());
        assert!(gate_poison_reason(&["cargo".into(), "test".into()], &["src/lib.rs".into()]).is_none());
        assert!(gate_poison_reason(&["./scripts/check.sh".into()], &["scripts".into()]).is_some(), "replaced dir/symlink");
    }

    #[test]
    fn check_commands_prefer_registered_gates_then_auto_detect() {
        let tmp = crate::testkit::root_with_domains(serde_json::json!([{"id": "work", "label": "W", "is_default": true}]));
        let r = tmp.path();
        let repo = r.join("svc");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join("Cargo.toml"), "[package]\n").unwrap();
        let path = repo.to_string_lossy().into_owned();
        assert_eq!(check_commands(r, &path), ["cargo test --no-fail-fast"], "auto-detect when nothing is registered");
        crate::util::write_json(&r.join("config/events.json"), &serde_json::json!({"coding_loop": {"allow_auto_detect_gates": false}})).unwrap();
        assert!(check_commands(r, &path).is_empty(), "auto-detect disabled ⇒ no list");
        crate::testkit::write_repos(r, serde_json::json!([{"workspace": "work", "name": "svc", "path": repo.to_string_lossy(), "verify": {"gates": [{"name": "unit", "cmd": ["make", "test"]}]}}]));
        assert_eq!(check_commands(r, &path), ["make test"]);
    }

    #[test]
    fn auto_detect_skips_uninstalled_node_and_default_test_scripts() {
        let tmp = crate::util::test_root();
        let wt = tmp.path();
        fs::create_dir_all(wt.join("web")).unwrap();
        fs::create_dir_all(wt.join("backend")).unwrap();
        fs::write(wt.join("backend/Cargo.toml"), "[package]\n").unwrap();
        fs::write(wt.join("web/package.json"), r#"{"scripts":{"typecheck":"tsc -b","lint":"eslint .","test":"echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        fs::write(wt.join("web/pnpm-lock.yaml"), "").unwrap();
        let g = auto_detect_gates(wt, 60);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].cmd, ["cargo", "test", "--no-fail-fast", "--manifest-path", "backend/Cargo.toml"]);
        assert!(g[1].cmd == ["pnpm", "--dir", "web", "run", "typecheck"] && g[1].skip.as_deref().unwrap().contains("node_modules"));
        fs::create_dir_all(wt.join("web/node_modules")).unwrap();
        assert!(auto_detect_gates(wt, 60)[1].skip.is_none());
    }
}
