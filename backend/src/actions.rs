//! Explicit local actions. Native child processes keep timeouts and signal cleanup bounded.
use crate::{
    api::{Api, Http},
    runtime,
    util::{self, Result, s},
};
use serde_json::{Value, json};
use std::{fs::OpenOptions, path::{Path, PathBuf}, process::{Command, Stdio}, time::Instant};

pub fn syncing(root: &Path) -> bool {
    util::Lock::wait(&root.join("state/locks/sync.lock"), 0.0).ok().is_some_and(|l| l.is_none())
}

pub fn sync(root: &Path, raw: &str) -> Result<Value> {
    let Some(only) = crate::sync::resolve_only(root, raw)? else {
        return Ok(json!({"ok": false, "code": "invalid_only", "error": format!("unknown --only value: {}", raw.trim())}));
    };
    let exe = runtime::binary("zeno-sync")?;
    let start = Instant::now();
    let out = runtime::run(root, &runtime::strings(&[&exe.to_string_lossy(), "--only", &only, "--lock-wait", "0"]), crate::sync::process_timeout(root, &only), None, None);
    if out.code == crate::sync::EXIT_BUSY {
        return Ok(json!({"ok": false, "busy": true, "only": only, "error": "同步正在进行中，请稍候", "message": "另一个同步正在进行"}));
    }
    Ok(json!({
        "ok": out.code == 0, "only": only,
        "duration_seconds": (start.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        "sync_status": util::read_json(&root.join("state/sync_status.json")),
        "stderr": if out.code == 0 { String::new() } else { runtime::tail(out.stderr.trim(), 300) },
    }))
}

pub fn router(root: &Path, mode: &str, body: &Value) -> Result<Value> {
    let exe = runtime::binary("zeno-event-router")?;
    let mut args = runtime::strings(&[&exe.to_string_lossy(), "--mode", mode]);
    let dry_run = body["dry_run"] == true;
    for (k, flag) in [("force", "--force"), ("dry_run", "--dry-run"), ("skip_sync", "--skip-sync")] {
        if body[k] == true { args.push(flag.into()); }
    }
    let brain_cfg = crate::brain::load(root, &util::read_json(&root.join("config/events.json"))).map(|(_, c)| c).unwrap_or_default();
    // Housekeeping makes no model call but may wait for a triage run's router lock: always detached.
    let housekeeping = mode == "housekeeping";
    if !dry_run && (housekeeping || (body["sync"] != true && matches!(mode, "prescreen" | "catchup") && brain_cfg.mode == "local_cli")) {
        if !housekeeping && crate::brain::running_status(root)["running"] == true {
            return Ok(json!({
                "ok": true, "async": true, "busy": true, "mode": brain_cfg.mode, "provider": brain_cfg.provider,
                "stdout": "本地 AI 任务已在后台运行中，请稍候刷新。", "stderr": "",
            }));
        }
        let stem = match mode { "catchup" => "launchd-catchup", "prescreen" => "launchd-prescreen", _ => "launchd-housekeeping" };
        let state_dir = root.join("state");
        let _ = std::fs::create_dir_all(&state_dir);
        let open = |ext| OpenOptions::new().create(true).append(true).open(state_dir.join(format!("{stem}.{ext}.log"))).map_err(|e| e.to_string());
        let mut env = runtime::environment(root);
        runtime::strip_env(&mut env, crate::runners::RUNNER_STRIP_ENV);
        let mut cmd = Command::new(&args[0]);
        cmd.args(&args[1..]).current_dir(root).env_clear().envs(env)
            .stdin(Stdio::null()).stdout(Stdio::from(open("out")?)).stderr(Stdio::from(open("err")?));
        let child = crate::platform::spawn_detached(&mut cmd).map_err(|e| format!("failed to start router ({mode}): {e}"))?;
        let label = crate::brain::runner_label(&brain_cfg);
        let stdout = if housekeeping { format!("已在后台启动每日整理（PID {}）。", child.id()) }
            else { format!("已在后台启动本地 AI 引擎（{label}，PID {}），完成后将自动更新待办。", child.id()) };
        return Ok(json!({
            "ok": true, "async": true, "pid": child.id(), "mode": brain_cfg.mode, "provider": brain_cfg.provider,
            "force": body["force"] == true, "dry_run": false,
            "stdout": stdout,
            "stderr": "",
        }));
    }
    // Both first wait for a running tick to release the router lock.
    let lock_wait = if matches!(mode, "prescreen" | "catchup") { crate::events::LOCK_WAIT_SECS } else { 0.0 };
    let out = runtime::run(root, &args, lock_wait + if mode == "prescreen" { 150.0 } else { 120.0 }, None, None);
    let mut val = json!({
        "ok": out.code == 0,
        "stdout": runtime::tail(out.stdout.trim(), if mode == "prescreen" { 1200 } else { 800 }),
        "stderr": runtime::tail(out.stderr.trim(), 400),
    });
    if mode == "prescreen" { val["force"] = json!(body["force"] == true); val["dry_run"] = json!(dry_run); }
    Ok(val)
}

fn strip_line_suffix(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    for _ in 0..2 {
        let mut i = end;
        while i > 0 && bytes[i - 1].is_ascii_digit() { i -= 1; }
        if i < end && i > 0 && bytes[i - 1] == b':' {
            end = i - 1;
        } else {
            break;
        }
    }
    &s[..end]
}

pub fn resolve_local_file_path(raw: &str) -> std::result::Result<PathBuf, (u16, String)> {
    let mut text = raw.trim();
    if text.starts_with('<') && text.ends_with('>') && text.len() >= 2 {
        text = &text[1..text.len() - 1];
    }
    if text.is_empty() {
        return Err((400, "文件路径不能为空".into()));
    }
    if text.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err((400, "文件路径包含非法字符".into()));
    }
    let decoded = if text.len() >= 7 && text[..7].eq_ignore_ascii_case("file://") {
        let rest = &text[7..];
        let after_host = if rest.len() >= 10 && rest[..10].eq_ignore_ascii_case("localhost/") {
            &rest[9..]
        } else {
            rest
        };
        let dec = percent_encoding::percent_decode_str(after_host)
            .decode_utf8()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| after_host.to_string());
        if cfg!(windows) && dec.starts_with('/') && dec.as_bytes().get(2) == Some(&b':') {
            dec[1..].to_string()
        } else {
            dec
        }
    } else if let Some(rest) = text.strip_prefix("~/") {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
        if home.trim().is_empty() {
            return Err((400, "无法解析主目录 ~".into()));
        }
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else {
        text.to_string()
    };

    let mut candidates = vec![decoded.clone()];
    if let Some((before_hash, _)) = decoded.split_once('#') {
        if !before_hash.is_empty() {
            candidates.push(before_hash.to_string());
            let no_line = strip_line_suffix(before_hash);
            if no_line != before_hash && !no_line.is_empty() {
                candidates.push(no_line.to_string());
            }
        }
    } else {
        let no_line = strip_line_suffix(&decoded);
        if no_line != decoded && !no_line.is_empty() {
            candidates.push(no_line.to_string());
        }
    }

    let first = Path::new(&candidates[0]);
    if !first.is_absolute() {
        return Err((400, "仅支持打开本地绝对路径".into()));
    }
    for cand in &candidates {
        let p = Path::new(cand);
        if p.is_absolute() && std::fs::metadata(p).is_ok() {
            return Ok(util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
        }
    }
    Err((404, format!("文件不存在：{}", candidates.last().unwrap_or(&decoded))))
}

pub fn open_local_file(body: &Value) -> Http {
    let raw = s(&body["path"]);
    let reveal = body["reveal"] == true;
    let resolved = match resolve_local_file_path(&raw) {
        Ok(p) => p,
        Err((status, msg)) => return crate::api::error(status, msg),
    };
    let opened = || (200, json!({"ok": true, "path": resolved.to_string_lossy(), "reveal": reveal}));

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("/usr/bin/open");
        if reveal { cmd.arg("-R"); }
        cmd.arg(&resolved);
        match cmd.output() {
            Ok(out) if out.status.success() => opened(),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                crate::api::error(500, if err.is_empty() { "打开文件失败".into() } else { format!("打开文件失败：{err}") })
            }
            Err(e) => crate::api::error(500, format!("调用系统打开命令失败：{e}")),
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        // explorer opens with the default app, without a shell (`&` / `^` stay literal) or a console window. It splits
        // its own command line on commas, so the path is always quoted by hand (Windows paths cannot contain `"`).
        let quoted = format!("\"{}\"", resolved.display());
        let arg = if reveal { format!("/select,{quoted}") } else { quoted };
        let res = Command::new("explorer").raw_arg(arg).spawn();
        match res {
            Ok(_) => opened(),
            Err(e) => crate::api::error(500, format!("打开文件失败：{e}")),
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let target = if reveal && resolved.is_file() { resolved.parent().unwrap_or(&resolved) } else { resolved.as_path() };
        match Command::new("xdg-open").arg(target).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(_) => opened(),
            Err(e) => crate::api::error(500, format!("打开文件失败：{e}")),
        }
    }
}

pub fn pick_local_dir(body: &Value) -> Http {
    let prompt_raw = util::clean(&s(&body["prompt"]));
    let prompt: String = if prompt_raw.is_empty() {
        "选择目录".into()
    } else {
        prompt_raw.chars().take(120).collect()
    };
    let default_dir = util::first_str(body, &["default_path"]).and_then(|raw| {
        if raw.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') { return None; }
        let p = util::expand_home(raw);
        if p.is_dir() { Some(p) } else { p.parent().filter(|par| par.is_dir()).map(Path::to_path_buf) }
    });

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("/usr/bin/osascript");
        cmd.args([
            "-e", "on run argv",
            "-e", "set p to item 1 of argv",
            "-e", "if (count of argv) > 1 then",
            "-e", "return POSIX path of (choose folder with prompt p default location POSIX file (item 2 of argv))",
            "-e", "else",
            "-e", "return POSIX path of (choose folder with prompt p)",
            "-e", "end if",
            "-e", "end run",
            "--",
            &prompt,
        ]);
        if let Some(dir) = &default_dir {
            cmd.arg(dir);
        }
        match cmd.output() {
            Ok(out) if out.status.success() => {
                let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let trimmed = if raw.len() > 1 { raw.trim_end_matches('/').to_string() } else { raw };
                if trimmed.is_empty() {
                    (200, json!({"ok": true, "canceled": true}))
                } else {
                    (200, json!({"ok": true, "canceled": false, "path": trimmed}))
                }
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if err.contains("-128") || err.to_ascii_lowercase().contains("cancel") {
                    (200, json!({"ok": true, "canceled": true}))
                } else {
                    crate::api::error(500, if err.is_empty() { "打开目录选择器失败".into() } else { format!("打开目录选择器失败：{err}") })
                }
            }
            Err(e) => crate::api::error(500, format!("调用系统目录选择器失败：{e}")),
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let start = default_dir.as_deref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let try_zenity = || {
            let mut c = Command::new("zenity");
            c.args(["--file-selection", "--directory", "--title", &prompt]);
            if !start.is_empty() { c.arg(format!("--filename={start}/")); }
            c.output()
        };
        let try_kdialog = || {
            let mut c = Command::new("kdialog");
            c.args(["--getexistingdirectory", if start.is_empty() { "." } else { &start }, "--title", &prompt]);
            c.output()
        };
        let res = try_zenity().or_else(|_| try_kdialog());
        match res {
            Ok(out) if out.status.success() => {
                let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let trimmed = if raw.len() > 1 { raw.trim_end_matches('/').to_string() } else { raw };
                if trimmed.is_empty() { (200, json!({"ok": true, "canceled": true})) }
                else { (200, json!({"ok": true, "canceled": false, "path": trimmed})) }
            }
            Ok(out) if out.status.code() == Some(1) => (200, json!({"ok": true, "canceled": true})),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                crate::api::error(500, if err.is_empty() { "打开目录选择器失败".into() } else { err })
            }
            Err(_) => crate::api::error(501, "当前环境缺少系统目录选择工具（需 zenity 或 kdialog），请手动输入路径"),
        }
    }
}

pub fn post(api: &Api, path: &str, body: &Value) -> Result<Http> {
    let result = match path {
        "/api/sync" => sync(&api.root, &s(&body["only"]))?,
        "/api/triage/run" => {
            let mut b = body.clone();
            if b.get("force").is_none() { b["force"] = json!(true); }
            router(&api.root, "prescreen", &b)?
        }
        "/api/catchup" => router(&api.root, "catchup", body)?,
        "/api/rhythm/run" => {
            let kind = s(&body["kind"]).trim().to_string();
            if !matches!(kind.as_str(), "reminders" | "housekeeping") {
                return Ok(crate::api::error_tr(&api.root, 400, "rhythm_kind", &[]));
            }
            router(&api.root, &kind, body)?
        }
        "/api/daemons/restart" => return Ok(runtime::restart(&api.root, body)),
        "/api/files/open" => return Ok(open_local_file(body)),
        "/api/files/pick-dir" => return Ok(pick_local_dir(body)),
        #[cfg(not(feature = "wechat-vault"))]
        "/api/wechat/vault/sync" => return Ok((501, crate::wechat_api::vault_unavailable())),
        #[cfg(feature = "wechat-vault")]
        "/api/wechat/vault/sync" => {
            use crate::vault::{config::Config, snapshot, status};
            let cfg = Config::load(&api.root, None)?;
            let snap = snapshot::sync(&cfg, body["force"] == true)?;
            json!({"ok": snap["ok"], "snapshot": snap, "zeno_sync": sync(&api.root, "wechat")?, "vault_status": status::get(&cfg, false)})
        }
        _ => return Ok(crate::api::error(404, "not found")),
    };
    let code = if result["code"] == "invalid_only" { 400 } else if path == "/api/triage/run" && result["ok"] != true { 500 } else { 200 };
    Ok((code, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_sync_target_is_a_client_error() {
        let root = util::test_root();
        let (code, out) = post(&Api::new(root.path()), "/api/sync", &json!({"only": "nope"})).unwrap();
        assert_eq!((code, out["code"].as_str()), (400, Some("invalid_only")));
    }

    #[test]
    fn resolve_local_file_path_handles_file_urls_unicode_and_line_suffixes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("2026年佐证说明 调整前.docx");
        std::fs::write(&file, b"ok").unwrap();
        let expected = std::fs::canonicalize(&file).unwrap();

        assert_eq!(resolve_local_file_path(&file.to_string_lossy()).unwrap(), expected);
        assert_eq!(resolve_local_file_path(&format!("file://{}", file.to_string_lossy())).unwrap(), expected);
        let encoded = format!("file://{}/2026%E5%B9%B4%E4%BD%90%E8%AF%81%E8%AF%B4%E6%98%8E%20%E8%B0%83%E6%95%B4%E5%89%8D.docx#L10-L20", dir.path().to_string_lossy());
        assert_eq!(resolve_local_file_path(&encoded).unwrap(), expected);
        assert_eq!(resolve_local_file_path(&format!("{}:42:7", file.to_string_lossy())).unwrap(), expected);

        assert_eq!(resolve_local_file_path("relative/path.txt").unwrap_err().0, 400);
        assert_eq!(resolve_local_file_path("").unwrap_err().0, 400);
        assert_eq!(resolve_local_file_path(&format!("{}/missing.docx", dir.path().to_string_lossy())).unwrap_err().0, 404);
    }
}
