//! OS system proxy detection (Windows WinINET registry) and parser helpers.
//! Go / Node CLIs spawned by Zeno (such as `agy.exe`) read `HTTP_PROXY` / `HTTPS_PROXY` env vars
//! rather than the Windows Registry system proxy; propagating an active WinINET proxy lets them
//! connect through Clash / v2rayN system-proxy mode out of the box.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemProxy {
    pub http: Option<String>,
    pub https: Option<String>,
    pub no_proxy: Vec<String>,
}

fn normalize_proxy_entry(raw: &str, default_scheme: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("{default_scheme}://{trimmed}")
    };
    let parsed = reqwest::Url::parse(&candidate).ok()?;
    let valid_scheme = matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h");
    (valid_scheme && parsed.host_str().is_some_and(|h| !h.is_empty())).then_some(candidate)
}

/// Parses WinINET `ProxyServer` strings into `(http_proxy, https_proxy)` URLs.
/// Supports both single-endpoint (`127.0.0.1:7897`, `http://127.0.0.1:7897`) and per-protocol
/// (`http=127.0.0.1:7897;https=127.0.0.1:7897;socks=127.0.0.1:7898`) forms.
/// Note: in WinINET syntax, `https=host:port` denotes an HTTP CONNECT proxy for HTTPS targets,
/// so its proxy URL scheme defaults to `http://` (not `https://`).
pub fn parse_windows_proxy_server(raw: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    if !trimmed.contains('=') {
        let single = normalize_proxy_entry(trimmed, "http");
        return (single.clone(), single);
    }
    let (mut http, mut https, mut socks) = (None, None, None);
    for part in trimmed.split(';') {
        let Some((proto, addr)) = part.split_once('=') else { continue };
        match proto.trim().to_ascii_lowercase().as_str() {
            "http" => {
                if http.is_none() {
                    http = normalize_proxy_entry(addr, "http");
                }
            }
            "https" => {
                if https.is_none() {
                    https = normalize_proxy_entry(addr, "http");
                }
            }
            "socks" | "socks5" => {
                if socks.is_none() {
                    socks = normalize_proxy_entry(addr, "socks5");
                }
            }
            _ => {}
        }
    }
    let eff_https = https.or_else(|| http.clone()).or_else(|| socks.clone());
    let eff_http = http.or_else(|| eff_https.clone());
    (eff_http, eff_https)
}

/// Converts WinINET `ProxyOverride` (`localhost;127.*;*.corp.local;<local>`) into `NO_PROXY` tokens.
pub fn parse_windows_proxy_override(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw.split([';', ',']) {
        let trimmed = item.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("<local>") {
            continue;
        }
        let normalized = trimmed.strip_prefix("*.").map_or(trimmed, |rest| rest);
        let entry = if trimmed.starts_with("*.") {
            format!(".{normalized}")
        } else {
            normalized.to_string()
        };
        if entry.contains('*') || entry.chars().any(|c| c.is_control() || c.is_whitespace()) {
            continue;
        }
        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&entry)) {
            out.push(entry);
        }
    }
    out
}

/// Detects an active OS-level system proxy when configured (currently Windows WinINET Registry).
pub fn system_proxy() -> Option<SystemProxy> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows_sys::Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW},
        };

        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        fn read_dword(subkey: &[u16], value: &[u16]) -> Option<u32> {
            let mut data: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            let rc = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    value.as_ptr(),
                    RRF_RT_REG_DWORD,
                    std::ptr::null_mut(),
                    (&raw mut data).cast::<c_void>(),
                    &raw mut size,
                )
            };
            (rc == ERROR_SUCCESS).then_some(data)
        }

        fn read_string(subkey: &[u16], value: &[u16]) -> Option<String> {
            let mut size: u32 = 0;
            let rc = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    value.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &raw mut size,
                )
            };
            if rc != ERROR_SUCCESS || size == 0 || size > 64 * 1024 {
                return None;
            }
            let mut buf = vec![0u16; (size as usize).div_ceil(2)];
            let rc = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    value.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    buf.as_mut_ptr().cast::<c_void>(),
                    &raw mut size,
                )
            };
            if rc != ERROR_SUCCESS {
                return None;
            }
            let units = (size as usize / 2).min(buf.len());
            let trimmed = match buf[..units].iter().position(|&c| c == 0) {
                Some(pos) => &buf[..pos],
                None => &buf[..units],
            };
            Some(String::from_utf16_lossy(trimmed))
        }

        let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
        let enable = read_dword(&subkey, &wide("ProxyEnable"))?;
        if enable == 0 {
            return None;
        }
        let server = read_string(&subkey, &wide("ProxyServer"))?;
        let (http, https) = parse_windows_proxy_server(&server);
        if http.is_none() && https.is_none() {
            return None;
        }
        let no_proxy = read_string(&subkey, &wide("ProxyOverride"))
            .map(|raw| parse_windows_proxy_override(&raw))
            .unwrap_or_default();
        Some(SystemProxy { http, https, no_proxy })
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_proxy_server_formats() {
        assert_eq!(
            parse_windows_proxy_server("127.0.0.1:7897"),
            (Some("http://127.0.0.1:7897".into()), Some("http://127.0.0.1:7897".into()))
        );
        assert_eq!(
            parse_windows_proxy_server("http://127.0.0.1:10809"),
            (Some("http://127.0.0.1:10809".into()), Some("http://127.0.0.1:10809".into()))
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:7897;https=127.0.0.1:7897;ftp=127.0.0.1:21"),
            (Some("http://127.0.0.1:7897".into()), Some("http://127.0.0.1:7897".into()))
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:8080;https=127.0.0.1:8443"),
            (Some("http://127.0.0.1:8080".into()), Some("http://127.0.0.1:8443".into()))
        );
        assert_eq!(
            parse_windows_proxy_server("socks=127.0.0.1:7898"),
            (Some("socks5://127.0.0.1:7898".into()), Some("socks5://127.0.0.1:7898".into()))
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:7897;socks=127.0.0.1:7898"),
            (Some("http://127.0.0.1:7897".into()), Some("http://127.0.0.1:7897".into()))
        );
        assert_eq!(parse_windows_proxy_server(""), (None, None));
        assert_eq!(parse_windows_proxy_server("not a proxy"), (None, None));
    }

    #[test]
    fn parses_windows_proxy_override_into_no_proxy_tokens() {
        assert_eq!(
            parse_windows_proxy_override("localhost;127.*;10.*;*.corp.local;intranet.example.com;<local>"),
            vec!["localhost", ".corp.local", "intranet.example.com"]
        );
    }
}
