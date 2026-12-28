//! OS system proxy detection (Windows WinINET registry and macOS `scutil --proxy`) and parser helpers.
//! Go / Node CLIs and Rust HTTP clients spawned by Zeno read `HTTP_PROXY` / `HTTPS_PROXY` env vars
//! rather than OS-level proxy settings; propagating an active system proxy lets them connect through
//! Clash / Surge / Mihomo / v2ray system-proxy mode out of the box.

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

/// `10.*`, `192.168.*.*` and the macOS default `169.254/16` as full CIDR, the only network form `NO_PROXY` readers know.
fn ipv4_network(entry: &str) -> Option<String> {
    let (addr, bits) = match entry.split_once('/') {
        Some((addr, bits)) => (addr, Some(bits.parse::<usize>().ok().filter(|b| *b <= 32)?)),
        None => (entry, None),
    };
    let prefix = addr.trim_end_matches(".*");
    let mut octets = prefix.split('.').map(|o| o.parse::<u8>().ok()).collect::<Option<Vec<_>>>()?;
    let bits = match (bits, prefix.len() < addr.len()) {
        (Some(bits), false) => bits,
        (None, true) => octets.len() * 8,
        _ => return None,
    };
    if octets.len() > 3 {
        return None;
    }
    octets.resize(4, 0);
    Some(format!("{}.{}.{}.{}/{bits}", octets[0], octets[1], octets[2], octets[3]))
}

fn normalize_no_proxy_entry(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("<local>") {
        return None;
    }
    let entry = if let Some(network) = ipv4_network(trimmed) {
        network
    } else if let Some(rest) = trimmed.strip_prefix("*.") {
        if rest.is_empty() { return None; }
        format!(".{rest}")
    } else {
        // `*mail.corp.example` also means `webmail.corp.example`, which `NO_PROXY` cannot say; the host and its
        // subdomains are the part it can.
        trimmed.strip_prefix('*').filter(|rest| rest.contains('.')).unwrap_or(trimmed).to_string()
    };
    if entry.contains('*') || entry.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    Some(entry)
}

fn push_unique_no_proxy(out: &mut Vec<String>, raw: &str) {
    if let Some(entry) = normalize_no_proxy_entry(raw)
        && !out.iter().any(|x| x.eq_ignore_ascii_case(&entry))
    {
        out.push(entry);
    }
}

fn build_proxy_url(scheme: &str, host: &str, port: &str) -> Option<String> {
    let host = host.trim();
    let port_num: u16 = port.trim().parse().ok().filter(|&p| p > 0)?;
    if host.is_empty() || host.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let formatted_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    normalize_proxy_entry(&format!("{scheme}://{formatted_host}:{port_num}"), scheme)
}

/// Converts WinINET `ProxyOverride` (`localhost;127.*;*.corp.local;<local>`) into `NO_PROXY` tokens.
pub fn parse_windows_proxy_override(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw.split([';', ',']) {
        push_unique_no_proxy(&mut out, item);
    }
    out
}

/// Parses `scutil --proxy` output on macOS into a [`SystemProxy`].
/// Prefers HTTP/HTTPS proxy endpoints over SOCKS (for broad CLI / Node `undici` compatibility) and
/// falls back to `socks5://` when only a SOCKS proxy is enabled.
pub fn parse_macos_scutil_proxy(raw: &str) -> Option<SystemProxy> {
    let (mut http_enable, mut http_host, mut http_port) = (false, "", "");
    let (mut https_enable, mut https_host, mut https_port) = (false, "", "");
    let (mut socks_enable, mut socks_host, mut socks_port) = (false, "", "");
    let mut no_proxy = Vec::new();
    let mut in_exceptions = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if in_exceptions {
            if trimmed == "}" {
                in_exceptions = false;
                continue;
            }
            if let Some((_, val)) = trimmed.split_once(':') {
                push_unique_no_proxy(&mut no_proxy, val);
            }
            continue;
        }
        let Some((key, val)) = trimmed.split_once(':') else { continue };
        let key = key.trim();
        let val = val.trim();
        match key {
            "ExceptionsList" if val.contains('{') => in_exceptions = true,
            "HTTPEnable" => http_enable = val == "1",
            "HTTPProxy" => http_host = val,
            "HTTPPort" => http_port = val,
            "HTTPSEnable" => https_enable = val == "1",
            "HTTPSProxy" => https_host = val,
            "HTTPSPort" => https_port = val,
            "SOCKSEnable" => socks_enable = val == "1",
            "SOCKSProxy" => socks_host = val,
            "SOCKSPort" => socks_port = val,
            _ => {}
        }
    }

    // Like WinINET, macOS HTTPSProxy is an HTTP CONNECT proxy for HTTPS targets, so its scheme is `http://`.
    let http = http_enable.then(|| build_proxy_url("http", http_host, http_port)).flatten();
    let https = https_enable.then(|| build_proxy_url("http", https_host, https_port)).flatten();
    let socks = socks_enable.then(|| build_proxy_url("socks5", socks_host, socks_port)).flatten();
    let eff_https = https.or_else(|| http.clone()).or(socks);
    let eff_http = http.or_else(|| eff_https.clone());
    if eff_http.is_none() && eff_https.is_none() {
        return None;
    }
    Some(SystemProxy { http: eff_http, https: eff_https, no_proxy })
}

#[cfg(target_os = "macos")]
mod macos_cache {
    use super::{SystemProxy, parse_macos_scutil_proxy};
    use std::{
        process::{Command, Stdio},
        sync::{LazyLock, Mutex},
        time::{Duration, Instant},
    };

    type CacheEntry = (Instant, Option<SystemProxy>);
    const TTL: Duration = Duration::from_secs(10);
    static CACHE: LazyLock<Mutex<Option<CacheEntry>>> = LazyLock::new(|| Mutex::new(None));

    fn query() -> Option<SystemProxy> {
        let out = Command::new("/usr/sbin/scutil")
            .arg("--proxy")
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_macos_scutil_proxy(&String::from_utf8_lossy(&out.stdout))
    }

    pub(super) fn get(force_refresh: bool) -> Option<SystemProxy> {
        if !force_refresh
            && let Ok(guard) = CACHE.lock()
            && let Some((at, val)) = guard.as_ref()
            && at.elapsed() < TTL
        {
            return val.clone();
        }
        let fresh = query();
        if let Ok(mut guard) = CACHE.lock() {
            *guard = Some((Instant::now(), fresh.clone()));
        }
        fresh
    }
}

/// Detects an active OS-level system proxy when configured (Windows WinINET Registry or macOS `scutil --proxy`).
/// Cached briefly on macOS to avoid spawning `scutil` repeatedly; call [`refresh_system_proxy`] to bypass the cache.
pub fn system_proxy() -> Option<SystemProxy> {
    #[cfg(target_os = "macos")]
    {
        macos_cache::get(false)
    }
    #[cfg(windows)]
    {
        detect_windows_system_proxy()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

/// Like [`system_proxy`], but forces a fresh OS lookup and refreshes any cache (used by `/api/settings/runtime`).
pub fn refresh_system_proxy() -> Option<SystemProxy> {
    #[cfg(target_os = "macos")]
    {
        macos_cache::get(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        system_proxy()
    }
}

#[cfg(windows)]
fn detect_windows_system_proxy() -> Option<SystemProxy> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_macos_scutil_proxy_output() {
        let mixed = "\
<dictionary> {
  ExceptionsList : <array> {
    0 : 127.0.0.1
    1 : 192.168.0.0/16
    2 : localhost
    3 : *.local
    4 : <local>
    5 : *.corp.example
    6 : *mail.other.example
    7 : *.corp.example
    8 : *.internal.example:8443
    9 : 169.254/16
    10 : 10.*
    11 : bad*.corp.example
  }
  HTTPEnable : 1
  HTTPPort : 7897
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7897
  HTTPSProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7897
  SOCKSProxy : 127.0.0.1
}";
        assert_eq!(
            parse_macos_scutil_proxy(mixed),
            Some(SystemProxy {
                http: Some("http://127.0.0.1:7897".into()),
                https: Some("http://127.0.0.1:7897".into()),
                no_proxy: vec![
                    "127.0.0.1".into(),
                    "192.168.0.0/16".into(),
                    "localhost".into(),
                    ".local".into(),
                    ".corp.example".into(),
                    "mail.other.example".into(),
                    ".internal.example:8443".into(),
                    "169.254.0.0/16".into(),
                    "10.0.0.0/8".into(),
                ],
            })
        );

        let split = "\
<dictionary> {
  HTTPEnable : 1
  HTTPProxy : 127.0.0.1
  HTTPPort : 8080
  HTTPSEnable : 1
  HTTPSProxy : 127.0.0.1
  HTTPSPort : 8443
}";
        assert_eq!(
            parse_macos_scutil_proxy(split),
            Some(SystemProxy {
                http: Some("http://127.0.0.1:8080".into()),
                https: Some("http://127.0.0.1:8443".into()),
                no_proxy: vec![],
            })
        );

        let socks_only = "\
<dictionary> {
  HTTPEnable : 0
  HTTPSEnable : 0
  SOCKSEnable : 1
  SOCKSProxy : 127.0.0.1
  SOCKSPort : 1080
}";
        assert_eq!(
            parse_macos_scutil_proxy(socks_only),
            Some(SystemProxy {
                http: Some("socks5://127.0.0.1:1080".into()),
                https: Some("socks5://127.0.0.1:1080".into()),
                no_proxy: vec![],
            })
        );

        let ipv6 = "\
<dictionary> {
  HTTPSEnable : 1
  HTTPSProxy : ::1
  HTTPSPort : 7897
}";
        assert_eq!(
            parse_macos_scutil_proxy(ipv6),
            Some(SystemProxy {
                http: Some("http://[::1]:7897".into()),
                https: Some("http://[::1]:7897".into()),
                no_proxy: vec![],
            })
        );

        let disabled = "\
<dictionary> {
  HTTPEnable : 0
  HTTPProxy : 127.0.0.1
  HTTPPort : 7897
  HTTPSEnable : 1
  HTTPSProxy : 127.0.0.1
  HTTPSPort : 0
}";
        assert_eq!(parse_macos_scutil_proxy(disabled), None);
        assert_eq!(parse_macos_scutil_proxy(""), None);
    }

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
            vec!["localhost", "127.0.0.0/8", "10.0.0.0/8", ".corp.local", "intranet.example.com"]
        );
    }

    #[test]
    fn ipv4_shorthand_becomes_a_full_network() {
        for (raw, want) in [("192.168.*", "192.168.0.0/16"), ("172.16.5.*", "172.16.5.0/24"), ("10.*.*.*", "10.0.0.0/8"), ("10/8", "10.0.0.0/8")] {
            assert_eq!(ipv4_network(raw).as_deref(), Some(want), "{raw}");
        }
        for raw in ["192.168.0.0/16", "10.0.0.1", "10.*.1.*", "10.*/8", "1.2.3.4.*", "300.*", "10/40", "*", "", "corp.*"] {
            assert_eq!(ipv4_network(raw), None, "{raw}");
        }
    }
}
