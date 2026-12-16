//! System credential store: macOS Keychain (`security` CLI, preserving legacy entries) and
//! Windows Credential Manager (`keyring`).
use crate::util::Result;
use std::path::Path;

pub const fn credential_store_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

pub fn credential_get_exact(root: &Path, service: &str) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        let out = crate::runtime::run(
            root,
            &crate::runtime::strings(&["security", "find-generic-password", "-s", service, "-w"]),
            10.0,
            None,
            None,
        );
        if out.code == 0 {
            let secret = out.stdout.trim().to_string();
            if !secret.is_empty() {
                return Ok(secret);
            }
        }
        let err = out.stderr.trim();
        Err(if err.is_empty() { format!("keychain item {service} not found") } else { err.to_string() })
    }
    #[cfg(target_os = "windows")]
    {
        let _ = root;
        let entry = keyring::Entry::new(service, "zeno").map_err(|e| e.to_string())?;
        let secret = entry.get_password().map_err(|e| e.to_string())?;
        let trimmed = secret.trim().to_string();
        if trimmed.is_empty() {
            Err(format!("credential item {service} not found"))
        } else {
            Ok(trimmed)
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = root;
        Err(format!("credential store unsupported on this platform ({service})"))
    }
}

pub fn credential_set(root: &Path, service: &str, key: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let hex_key: String = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let script = format!("add-generic-password -U -a zeno -s {service} -X {hex_key}\n");
        let out = crate::runtime::run(root, &crate::runtime::strings(&["security", "-i"]), 5.0, None, Some(&script));
        if out.code != 0 {
            return Err(format!("写入钥匙串失败：{}", crate::events::redact(&out.stderr, 160)));
        }
        if crate::util::keychain_get(root, service).ok().as_deref() != Some(key) {
            return Err("写入钥匙串后校验失败，请检查系统钥匙串锁定状态".into());
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = root;
        let entry = keyring::Entry::new(service, "zeno").map_err(|e| format!("打开系统凭据库失败：{e}"))?;
        entry.set_password(key).map_err(|e| format!("写入系统凭据库失败：{e}"))?;
        if entry.get_password().ok().as_deref() != Some(key) {
            return Err("写入系统凭据库后校验失败".into());
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (root, service, key);
        Err("当前平台不支持系统凭据库；请通过环境变量配置密钥".into())
    }
}

pub fn credential_delete(root: &Path, service: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = crate::runtime::run(
            root,
            &crate::runtime::strings(&["security", "delete-generic-password", "-s", service]),
            5.0,
            None,
            None,
        );
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = root;
        if let Ok(entry) = keyring::Entry::new(service, "zeno") {
            let _ = entry.delete_credential();
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (root, service);
        Err("当前平台不支持系统凭据库；请通过环境变量配置密钥".into())
    }
}
