//! System credential store: macOS Keychain (`security` CLI, preserving legacy entries) and
//! Windows Credential Manager (`keyring`).
use crate::base::util::Result;
use std::{collections::HashMap, path::Path, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

const CRED_CACHE_TTL: Duration = Duration::from_secs(30);
type CredCacheMap = HashMap<String, (Instant, String)>;
static CRED_CACHE: LazyLock<Mutex<CredCacheMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn invalidate_cred(service: &str) {
    if let Ok(mut map) = CRED_CACHE.lock() {
        map.remove(service);
        if let Some(legacy) = crate::base::legacy::legacy_keychain_service(service) {
            map.remove(&legacy);
        }
    }
}

pub const fn credential_store_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

/// Reads a keychain item; a built-in `zeno-*` service that is missing falls back to its pre-rename name (crate::base::legacy).
pub fn keychain_get(root: &Path, service: &str) -> Result<String> {
    keychain_get_exact(root, service).or_else(|e| match crate::base::legacy::legacy_keychain_service(service) {
        Some(legacy) => keychain_get_exact(root, &legacy).map_err(|_| e),
        None => Err(e),
    })
}
fn keychain_get_exact(root: &Path, service: &str) -> Result<String> {
    credential_get_exact(root, service)
}
pub fn credential_get_exact(root: &Path, service: &str) -> Result<String> {
    cached(service, || credential_get_uncached(root, service))
}

/// Keeps a value that was read for [`CRED_CACHE_TTL`]. A failure is not kept: an item added or unlocked outside Zeno
/// works on the next read.
fn cached(service: &str, read: impl FnOnce() -> Result<String>) -> Result<String> {
    if let Ok(map) = CRED_CACHE.lock()
        && let Some((at, secret)) = map.get(service)
        && at.elapsed() < CRED_CACHE_TTL
    {
        return Ok(secret.clone());
    }
    let secret = read()?;
    if let Ok(mut map) = CRED_CACHE.lock() {
        if map.len() > 256 { map.clear(); }
        map.insert(service.to_string(), (Instant::now(), secret.clone()));
    }
    Ok(secret)
}

fn credential_get_uncached(root: &Path, service: &str) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        let out = crate::base::runtime::run(
            root,
            &crate::base::runtime::strings(&["security", "find-generic-password", "-s", service, "-w"]),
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
    let done = set_uncached(root, service, key);
    invalidate_cred(service);
    done
}

fn set_uncached(root: &Path, service: &str, key: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let hex_key: String = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let script = format!("add-generic-password -U -a zeno -s {service} -X {hex_key}\n");
        let out = crate::base::runtime::run(root, &crate::base::runtime::strings(&["security", "-i"]), 5.0, None, Some(&script));
        if out.code != 0 {
            return Err(format!("写入钥匙串失败：{}", crate::base::util::redact(&out.stderr, 160)));
        }
        invalidate_cred(service);
        if keychain_get(root, service).ok().as_deref() != Some(key) {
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
    let done = delete_uncached(root, service);
    invalidate_cred(service);
    done
}

fn delete_uncached(root: &Path, service: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = crate::base::runtime::run(
            root,
            &crate::base::runtime::strings(&["security", "delete-generic-password", "-s", service]),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_secret_is_kept_and_a_failure_is_not() {
        let service = "zeno-test-cred-cache";
        assert!(cached(service, || Err("locked".into())).is_err());
        assert_eq!(cached(service, || Ok("one".into())).unwrap(), "one", "unlocked: the next read works");
        assert_eq!(cached(service, || panic!("read again")).unwrap(), "one");
        invalidate_cred(service);
        assert_eq!(cached(service, || Ok("two".into())).unwrap(), "two");
    }
}
