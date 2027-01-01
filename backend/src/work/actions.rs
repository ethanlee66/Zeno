//! Explicit local actions. Native child processes keep timeouts and signal cleanup bounded.
use crate::{base::{http::Http, local_path, runtime, util::{self, Result, s}}, data::api_context::Api};
use serde_json::{Value, json};
use std::{fs::OpenOptions, path::Path, process::{Command, Stdio}, time::Instant};

pub fn sync(root: &Path, raw: &str) -> Result<Value> {
    let Some(only) = crate::channels::sync::resolve_only(root, raw)? else {
        return Ok(json!({"ok": false, "code": "invalid_only", "error": format!("unknown --only value: {}", raw.trim())}));
    };
    let exe = runtime::binary("zeno-sync")?;
    let start = Instant::now();
    let out = runtime::run(root, &runtime::strings(&[&exe.to_string_lossy(), "--only", &only, "--lock-wait", "0"]), crate::channels::sync::process_timeout(root, &only), None, None);
    if out.code == crate::channels::sync::EXIT_BUSY {
        return Ok(json!({"ok": false, "busy": true, "only": only, "error": "同步正在进行中，请稍候", "message": "另一个同步正在进行"}));
    }
    let result = json!({"ok": out.code == 0, "error": format!("rc={}: {}", out.code, runtime::tail(out.stderr.trim(), 160))});
    let _ = crate::engines::health::update(root, &util::read_json(&root.join("config/events.json")), None, None, Some(&result), false);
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
    let brain_cfg = crate::engines::brain::load(root, &util::read_json(&root.join("config/events.json"))).map(|(_, c)| c).unwrap_or_default();
    // Housekeeping makes no model call but may wait for a triage run's router lock: always detached.
    let housekeeping = mode == "housekeeping";
    if !dry_run && (housekeeping || (body["sync"] != true && matches!(mode, "prescreen" | "catchup") && brain_cfg.mode == "local_cli")) {
        if !housekeeping && crate::engines::brain::running_status(root)["running"] == true {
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
        runtime::strip_env(&mut env, crate::data::records::runner::RUNNER_STRIP_ENV);
        let mut cmd = Command::new(&args[0]);
        cmd.args(&args[1..]).current_dir(root).env_clear().envs(env)
            .stdin(Stdio::null()).stdout(Stdio::from(open("out")?)).stderr(Stdio::from(open("err")?));
        let child = crate::base::platform::spawn_detached(&mut cmd).map_err(|e| format!("failed to start router ({mode}): {e}"))?;
        let label = crate::engines::brain::runner_label(&brain_cfg);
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
    let lock_wait = if matches!(mode, "prescreen" | "catchup") { crate::base::events::LOCK_WAIT_SECS } else { 0.0 };
    let out = runtime::run(root, &args, lock_wait + if mode == "prescreen" { 150.0 } else { 120.0 }, None, None);
    let mut val = json!({
        "ok": out.code == 0,
        "stdout": runtime::tail(out.stdout.trim(), if mode == "prescreen" { 1200 } else { 800 }),
        "stderr": runtime::tail(out.stderr.trim(), 400),
    });
    if mode == "prescreen" { val["force"] = json!(body["force"] == true); val["dry_run"] = json!(dry_run); }
    Ok(val)
}

pub fn open_local_file(body: &Value) -> Http {
    let raw = s(&body["path"]);
    let reveal = body["reveal"] == true;
    let resolved = match local_path::resolve(&raw) {
        Ok(p) => p,
        Err((status, msg)) => return crate::base::http::error(status, msg),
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
                crate::base::http::error(500, if err.is_empty() { "打开文件失败".into() } else { format!("打开文件失败：{err}") })
            }
            Err(e) => crate::base::http::error(500, format!("调用系统打开命令失败：{e}")),
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        // explorer opens with the default app, without a shell (`&` / `^` stay literal) or a console window. It splits
        // its own command line on commas, so the path is always quoted by hand (Windows paths cannot contain `"`),
        // and forward slashes are normalized to backslashes so `/select,"..."` resolves reliably.
        let win_path = resolved.to_string_lossy().replace('/', "\\");
        let quoted = format!("\"{win_path}\"");
        let arg = if reveal { format!("/select,{quoted}") } else { quoted };
        let res = Command::new("explorer").raw_arg(arg).spawn();
        match res {
            Ok(_) => opened(),
            Err(e) => crate::base::http::error(500, format!("打开文件失败：{e}")),
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let target = if reveal && resolved.is_file() { resolved.parent().unwrap_or(&resolved) } else { resolved.as_path() };
        match Command::new("xdg-open").arg(target).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(_) => opened(),
            Err(e) => crate::base::http::error(500, format!("打开文件失败：{e}")),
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
                    crate::base::http::error(500, if err.is_empty() { "打开目录选择器失败".into() } else { format!("打开目录选择器失败：{err}") })
                }
            }
            Err(e) => crate::base::http::error(500, format!("调用系统目录选择器失败：{e}")),
        }
    }

    #[cfg(target_os = "windows")]
    {
        let start = default_dir.as_deref().map(|p| p.to_string_lossy().replace('/', "\\")).unwrap_or_default();
        let ps = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("WINDIR"))
            .map(|r| std::path::PathBuf::from(r).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe"))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from("powershell.exe"));
        let script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.FolderBrowserDialog
$dlg.Description = $env:ZENO_PICK_PROMPT
if ($env:ZENO_PICK_DEFAULT -and (Test-Path -LiteralPath $env:ZENO_PICK_DEFAULT)) {
  $dlg.SelectedPath = $env:ZENO_PICK_DEFAULT
}
$owner = New-Object System.Windows.Forms.Form
$owner.TopMost = $true
$res = $dlg.ShowDialog($owner)
$owner.Dispose()
if ($res -eq [System.Windows.Forms.DialogResult]::OK -and $dlg.SelectedPath) {
  [Console]::Out.Write($dlg.SelectedPath)
  exit 0
}
exit 1
"#;
        let mut cmd = Command::new(ps);
        cmd.args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script])
            .env("ZENO_PICK_PROMPT", &prompt)
            .env("ZENO_PICK_DEFAULT", &start)
            .stdin(Stdio::null());
        crate::base::platform::configure_child(&mut cmd);
        match cmd.output() {
            Ok(out) if out.status.success() => {
                let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let trimmed = if raw.len() > 3 { raw.trim_end_matches(['\\', '/']).to_string() } else { raw };
                if trimmed.is_empty() { (200, json!({"ok": true, "canceled": true})) }
                else { (200, json!({"ok": true, "canceled": false, "path": trimmed})) }
            }
            Ok(out) if out.status.code() == Some(1) => (200, json!({"ok": true, "canceled": true})),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                crate::base::http::error(500, if err.is_empty() { "打开目录选择器失败".into() } else { format!("打开目录选择器失败：{err}") })
            }
            Err(e) => crate::base::http::error(500, format!("调用系统目录选择器失败：{e}")),
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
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
                crate::base::http::error(500, if err.is_empty() { "打开目录选择器失败".into() } else { err })
            }
            Err(_) => crate::base::http::error(501, "当前环境缺少系统目录选择工具（需 zenity 或 kdialog），请手动输入路径"),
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
                return Ok(crate::base::http::error_tr(&api.root, 400, "rhythm_kind", &[]));
            }
            router(&api.root, &kind, body)?
        }
        "/api/daemons/restart" => return Ok(runtime::restart(&api.root, body)),
        "/api/files/open" => return Ok(open_local_file(body)),
        "/api/files/pick-dir" => return Ok(pick_local_dir(body)),
        _ => return Ok(crate::base::http::error(404, "not found")),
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
}
