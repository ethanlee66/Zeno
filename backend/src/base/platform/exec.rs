//! Cross-platform executable discovery, `PATH` / `PATHEXT` handling, and Windows-aware `Command` construction.
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;

pub fn has_path_sep(raw: &str) -> bool {
    raw.contains('/')
        || raw.contains('\\')
        || (cfg!(windows) && raw.as_bytes().get(1) == Some(&b':'))
}

pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        path.is_file()
            && path
                .metadata()
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(windows)]
fn windows_pathext() -> &'static [String] {
    static EXTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    EXTS.get_or_init(|| {
        let mut exts: Vec<String> = vec![".exe".into(), ".cmd".into(), ".bat".into(), ".com".into()];
        if let Ok(raw) = env::var("PATHEXT") {
            for part in raw.split(';') {
                let t = part.trim().to_ascii_lowercase();
                if t.starts_with('.') && !exts.contains(&t) {
                    exts.push(t);
                }
            }
        }
        exts
    })
}

/// Resolves an explicit binary path (already containing path separators or `~`).
pub fn resolve_explicit_binary(path: &Path) -> Option<PathBuf> {
    if is_executable(path) {
        return Some(path.to_path_buf());
    }
    #[cfg(windows)]
    if path.extension().is_none() {
        let base = path.as_os_str().to_string_lossy();
        for ext in windows_pathext() {
            let cand = PathBuf::from(format!("{base}{ext}"));
            if is_executable(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// Searches `dirs` for an executable named `name`, consulting cached `PATHEXT` on Windows.
pub fn resolve_in_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        dirs.iter().map(|d| d.join(name)).find(|c| is_executable(c))
    }
    #[cfg(windows)]
    {
        let has_ext = Path::new(name).extension().is_some();
        let exts = windows_pathext();
        for dir in dirs {
            if has_ext {
                let cand = dir.join(name);
                if is_executable(&cand) {
                    return Some(cand);
                }
            } else {
                for ext in exts {
                    let cand = dir.join(format!("{name}{ext}"));
                    if is_executable(&cand) {
                        return Some(cand);
                    }
                }
                let bare = dir.join(name);
                if is_executable(&bare) {
                    return Some(bare);
                }
            }
        }
        None
    }
    #[cfg(not(any(unix, windows)))]
    {
        dirs.iter().map(|d| d.join(name)).find(|c| is_executable(c))
    }
}

/// Extracts `(node_binary, prefix_args)` from a standard npm / pnpm Windows `.cmd` shim so we can invoke
/// `node <script> <args...>` directly via `CreateProcessW`, bypassing `cmd.exe` quoting and space-splitting bugs
/// on JSON / TOML arguments (e.g. `wecom-cli --json '{"begin_time":"..."}'`, `claude --settings '{...}'`).
#[cfg(any(windows, test))]
fn resolve_npm_cmd_shim(cmd_path: &Path, child_path_env: Option<&str>) -> Option<(PathBuf, Vec<std::ffi::OsString>)> {
    if !cmd_path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cmd")) {
        return None;
    }
    let meta = std::fs::metadata(cmd_path).ok()?;
    if !meta.is_file() || meta.len() > 8 * 1024 {
        return None;
    }
    let text = std::fs::read_to_string(cmd_path).ok()?;
    let dir = cmd_path.parent()?;
    let (node_flags, rel_script) = parse_npm_cmd_shim(&text)?;
    let mut script_path = dir.to_path_buf();
    for seg in rel_script.split(['\\', '/']).filter(|s| !s.is_empty() && *s != ".") {
        script_path.push(seg);
    }
    if !script_path.is_file() {
        return None;
    }
    let mut search_dirs = vec![dir.to_path_buf()];
    if let Some(raw_path) = child_path_env {
        search_dirs.extend(split_paths(raw_path));
    }
    if let Ok(sys_path) = env::var("PATH") {
        search_dirs.extend(split_paths(&sys_path));
    }
    let node_bin = resolve_in_dirs("node", &search_dirs)?;
    let mut prefix: Vec<std::ffi::OsString> = node_flags.into_iter().map(Into::into).collect();
    prefix.push(script_path.into_os_string());
    Some((node_bin, prefix))
}

#[cfg(any(windows, test))]
fn parse_npm_cmd_shim(content: &str) -> Option<(Vec<String>, String)> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        let Some(before_args) = line.strip_suffix("%*") else { continue };
        let Some(prog_pos) = before_args.find("\"%_prog%\"") else { continue };
        let rest = before_args[prog_pos + "\"%_prog%\"".len()..].trim();
        let quote_start = rest.find('"')?;
        let flags_raw = rest[..quote_start].trim();
        let quoted_tail = &rest[quote_start + 1..];
        let quote_end = quoted_tail.find('"')?;
        if !quoted_tail[quote_end + 1..].trim().is_empty() {
            continue;
        }
        let target = &quoted_tail[..quote_end];
        let rel = target
            .strip_prefix("%dp0%\\")
            .or_else(|| target.strip_prefix("%~dp0\\"))
            .or_else(|| target.strip_prefix("%dp0%/"))
            .or_else(|| target.strip_prefix("%~dp0/"))
            .or_else(|| target.strip_prefix("%dp0%"))
            .or_else(|| target.strip_prefix("%~dp0"))?;
        if rel.contains('%') || rel.contains('"') {
            continue;
        }
        let low = rel.to_ascii_lowercase();
        if !(low.ends_with(".js") || low.ends_with(".cjs") || low.ends_with(".mjs")) {
            continue;
        }
        let mut flags = Vec::new();
        let mut flags_ok = true;
        for tok in flags_raw.split_whitespace() {
            if tok.starts_with('-') && !tok.contains('%') && !tok.contains('"') {
                flags.push(tok.to_string());
            } else {
                flags_ok = false;
                break;
            }
        }
        if flags_ok {
            return Some((flags, rel.to_string()));
        }
    }
    None
}

/// Builds a `Command` for `program`. On Windows, `CreateProcessW` searches the *parent* `PATH` rather than
/// `cmd`'s child `PATH`, so bare program names are resolved against `child_path_env` (+ `PATHEXT`) first,
/// and standard npm / pnpm `.cmd` shims are unwrapped to direct `node <script>` invocations so JSON / quoted
/// arguments are never mangled by `cmd.exe`.
pub fn command(program: &str, child_path_env: Option<&str>) -> Command {
    #[cfg(windows)]
    {
        let trimmed = program.trim();
        let resolved = if !trimmed.is_empty() && !has_path_sep(trimmed) {
            child_path_env.and_then(|raw_path| resolve_in_dirs(trimmed, &split_paths(raw_path)))
        } else if !trimmed.is_empty() {
            resolve_explicit_binary(Path::new(trimmed))
        } else {
            None
        };
        if let Some(found) = resolved {
            if let Some((node, prefix)) = resolve_npm_cmd_shim(&found, child_path_env) {
                let mut cmd = Command::new(node);
                cmd.args(prefix);
                return cmd;
            }
            return Command::new(found);
        }
    }
    #[cfg(not(windows))]
    let _ = child_path_env;
    Command::new(program)
}

pub fn join_paths<I, S>(paths: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let items: Vec<PathBuf> = paths
        .into_iter()
        .map(|s| PathBuf::from(s.as_ref()))
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    env::join_paths(&items)
        .map(|os| os.to_string_lossy().into_owned())
        .unwrap_or_else(|_| {
            let sep = if cfg!(windows) { ";" } else { ":" };
            items
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(sep)
        })
}

pub fn split_paths(raw: &str) -> Vec<PathBuf> {
    env::split_paths(raw).filter(|p| !p.as_os_str().is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_npm_and_pnpm_cmd_shims_and_skips_plain_batches() {
        let npm = r#"@ECHO off
GOTO start
:find_dp0
SET dp0=%~dp0
EXIT /b
:start
SETLOCAL
CALL :find_dp0
IF EXIST "%dp0%\node.exe" (
  SET "_prog=%dp0%\node.exe"
) ELSE (
  SET "_prog=node"
)
endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\node_modules\@wecom\cli\dist\cli.js" %*
"#;
        assert_eq!(parse_npm_cmd_shim(npm), Some((vec![], r"node_modules\@wecom\cli\dist\cli.js".into())));

        let pnpm = "@\"%_prog%\" --no-deprecation \"%~dp0\\global\\5\\node_modules\\@anthropic-ai\\claude-code\\cli.mjs\" %*\r\n";
        assert_eq!(
            parse_npm_cmd_shim(pnpm),
            Some((vec!["--no-deprecation".into()], r"global\5\node_modules\@anthropic-ai\claude-code\cli.mjs".into()))
        );

        assert_eq!(parse_npm_cmd_shim("@echo off\r\necho hello %*\r\n"), None);
        assert_eq!(parse_npm_cmd_shim("\"%_prog%\" \"%dp0%\\script.exe\" %*\r\n"), None);
    }

    #[test]
    fn resolves_npm_cmd_shim_to_local_node_and_script() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("npm");
        let script = bin_dir.join("node_modules/@wecom/cli/dist/cli.js");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "console.log('ok')\n").unwrap();
        let fake_node = bin_dir.join(if cfg!(windows) { "node.exe" } else { "node" });
        std::fs::write(&fake_node, "#!/bin/sh\n").unwrap();
        crate::base::platform::set_executable(&fake_node);
        let shim = bin_dir.join("wecom-cli.cmd");
        std::fs::write(&shim, "\"%_prog%\" \"%dp0%\\node_modules\\@wecom\\cli\\dist\\cli.js\" %*\r\n").unwrap();

        let (node, prefix) = resolve_npm_cmd_shim(&shim, None).unwrap();
        assert_eq!(node, fake_node);
        assert_eq!(prefix, vec![script.into_os_string()]);

        // Non-.cmd files are untouched.
        assert!(resolve_npm_cmd_shim(&fake_node, None).is_none());
    }
}
