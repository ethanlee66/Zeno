//! Deployment settings and bounded child processes, shared by collectors, MCP and the desktop bridge.
use crate::{i18n::Locale, platform, sources, todos::Todos, util::{self, Result, s, expand}};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet}, env, io::{Read, Write}, net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf}, process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard}, time::{Duration, Instant},
};

pub const CANCELLED_EXIT_CODE: i32 = 130;
pub const STREAM_LINE_MAX_BYTES: usize = 1024 * 1024;
const STDOUT_MAX_BYTES: usize = 16 * 1024 * 1024;
// Standard tool locations prepended to child PATHs (launchd / desktop-spawned processes get a bare PATH).
#[cfg(target_os = "macos")]
const SYS_BINS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"];
#[cfg(all(unix, not(target_os = "macos")))]
const SYS_BINS: &[&str] = &["/usr/local/bin", "/usr/bin", "/bin"];
#[cfg(windows)]
const SYS_BINS: &[&str] = &[];
#[cfg(target_os = "macos")]
const USER_BINS: &[&str] = &["~/.volta/bin", "~/Library/pnpm", "~/.local/bin", "~/.opencode/bin", "~/.npm-global/bin", "~/.bun/bin", "~/.cargo/bin"];
#[cfg(all(unix, not(target_os = "macos")))]
const USER_BINS: &[&str] = &["~/.volta/bin", "~/.local/share/pnpm", "~/.local/bin", "~/.opencode/bin", "~/.npm-global/bin", "~/.bun/bin", "~/.cargo/bin"];
#[cfg(windows)]
const USER_BINS: &[&str] = &[
    "~/.volta/bin",
    "~/.local/bin",
    "~/.opencode/bin",
    "~/.bun/bin",
    "~/.cargo/bin",
    "~/scoop/shims",
    "~/AppData/Roaming/npm",
    "~/AppData/Local/pnpm",
    "~/AppData/Local/agy/bin",
    "~/AppData/Local/Microsoft/WinGet/Links",
];
const DAEMONS: [(&str, &str, &str); 6] = [
    ("feishu_events", "feishu-events", "飞书 WebSocket 事件流"),
    ("reminders", "reminders", "2分钟 到期提醒检查"),
    ("prescreen", "prescreen", "新消息分拣（每分钟检查）"),
    ("watch", "watch", "新消息分拣（微信/手动目录变化时）"),
    ("catchup", "catchup", "工作日 12:30/18:30 兜底预检"),
    ("housekeeping", "housekeeping", "每日整理：归档已完成待办 / 规则提示 / 每周记忆体检"),
];

pub use platform::{ChildGroup, cancelled, install_signal_cleanup, register_cleanup_file, unregister_cleanup_file};

pub fn config(root: &Path) -> Value { crate::perf_cache::runtime_config(root) }
pub fn prefix(root: &Path) -> String {
    let raw = crate::legacy::env_compat("LAUNCHD_PREFIX").unwrap_or_else(|| s(&config(root)["launchd_prefix"]));
    match raw.trim().trim_end_matches('.') { "" => "com.zeno".into(), v => v.into() }
}

/// Where the effective UI locale came from (see [`locale_info`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocaleSource { Config, Data, System, Default }
impl LocaleSource {
    pub fn as_str(self) -> &'static str {
        match self { Self::Config => "config", Self::Data => "data", Self::System => "system", Self::Default => "default" }
    }
}

type LocaleCacheEntry = (Option<(std::time::SystemTime, u64)>, Instant, (Locale, LocaleSource));
static LOCALE_CACHE: Mutex<Option<BTreeMap<PathBuf, LocaleCacheEntry>>> = Mutex::new(None);
/// Data / system detection is re-run at most this often; an explicit `locale` is re-read whenever runtime.json changes.
const LOCALE_DETECT_TTL: Duration = Duration::from_secs(60);

fn runtime_stamp(root: &Path) -> Option<(std::time::SystemTime, u64)> {
    std::fs::metadata(root.join("config/runtime.json")).ok().and_then(|m| m.modified().ok().map(|t| (t, m.len())))
}

/// Effective UI locale: `config/runtime.json` `locale` → existing owner data written in Chinese → system locale → en.
pub fn locale(root: &Path) -> Locale { locale_info(root).0 }

pub fn locale_info(root: &Path) -> (Locale, LocaleSource) {
    let stamp = runtime_stamp(root);
    let mut cache = LOCALE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((st, at, val)) = cache.get_or_insert_with(BTreeMap::new).get(root)
        && *st == stamp && (val.1 == LocaleSource::Config || at.elapsed() < LOCALE_DETECT_TTL)
    {
        return *val;
    }
    let val = resolve_locale(root, &system_locale);
    cache.get_or_insert_with(BTreeMap::new).insert(root.to_path_buf(), (stamp, Instant::now(), val));
    val
}

pub fn forget_locale(root: &Path) {
    if let Some(m) = LOCALE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { m.remove(root); }
}

pub(crate) fn resolve_locale(root: &Path, system: &dyn Fn() -> Option<String>) -> (Locale, LocaleSource) {
    if let Some(l) = config(root)["locale"].as_str().and_then(Locale::parse) { return (l, LocaleSource::Config); }
    if owner_data_is_chinese(root) { return (Locale::ZhCn, LocaleSource::Data); }
    from_system(system)
}

/// Locale from the OS alone (no data root involved): system locale → en.
pub fn system_default_locale() -> Locale { from_system(&system_locale).0 }

fn from_system(system: &dyn Fn() -> Option<String>) -> (Locale, LocaleSource) {
    match system().as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) if v.to_ascii_lowercase().starts_with("zh") => (Locale::ZhCn, LocaleSource::System),
        Some(v) if v.to_ascii_lowercase().starts_with("en") => (Locale::En, LocaleSource::System),
        _ => (Locale::En, LocaleSource::Default),
    }
}

fn has_cjk(text: &str) -> bool { text.chars().any(|c| matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}')) }

fn read_head(path: &Path, max: u64) -> String {
    let mut buf = vec![];
    if let Ok(f) = std::fs::File::open(path) { let _ = f.take(max).read_to_end(&mut buf); }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Todo item lines (not the generated headings / template notes) containing CJK.
fn owner_data_is_chinese(root: &Path) -> bool {
    let files = |dir: &str, ext: &str| -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == ext) && p.is_file() && !p.ends_with("README.md")).collect();
        out.sort();
        out
    };
    files("todos", "md").iter().any(|p| {
        read_head(p, 256 * 1024).lines().any(|l| { let t = l.trim_start(); (t.starts_with("- ") || t.starts_with("* ")) && has_cjk(t) })
    })
}

#[cfg(not(test))]
fn system_locale() -> Option<String> { platform::system_locale() }
/// Tests keep the pre-i18n (Chinese) behaviour unless they set `locale` explicitly; resolution order is tested
/// through [`resolve_locale`] with an injected system locale.
#[cfg(test)]
fn system_locale() -> Option<String> { Some("zh-CN".into()) }

/// `PUT /api/settings/locale`: validates and writes `locale` into config/runtime.json (backup + atomic, other keys kept).
pub fn set_locale(root: &Path, raw: &str) -> Result<std::result::Result<(Locale, LocaleSource), String>> {
    let Some(loc) = Locale::parse(raw).filter(|_| matches!(raw.trim(), "zh-CN" | "en")) else { return Ok(Err(raw.trim().into())); };
    set_key(root, "locale", loc.as_str())?;
    forget_locale(root);
    Ok(Ok(locale_info(root)))
}

/// Writes one string setting into config/runtime.json (backup + atomic, other keys kept).
fn set_key(root: &Path, key: &str, value: &str) -> Result<()> {
    let _lock = util::Lock::acquire(root, "config.lock")?;
    let path = root.join("config/runtime.json");
    let prev = util::read(&path)?;
    let mut doc = if prev.is_empty() { json!({}) } else {
        serde_json::from_slice::<Value>(&prev).map_err(|e| format!("config/runtime.json: {e}"))?
    };
    if !doc.is_object() { return Err("config/runtime.json must be a JSON object".into()); }
    doc[key] = json!(value);
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if bytes != prev {
        if !prev.is_empty() { util::backup(root, "runtime", &prev)?; }
        util::atomic_write(&path, &bytes)?;
    }
    Ok(())
}

/// The console's accent colours (`web/src/utils/appearance.ts`).
const ACCENTS: [&str; 4] = ["vermilion", "charcoal", "emerald", "cobalt"];

/// The accent last picked in the console, for paired phones; `null` until one was saved.
pub fn appearance_json(root: &Path) -> Value {
    let accent = s(&config(root)["accent"]);
    json!({"ok": true, "accent": ACCENTS.iter().find(|a| **a == accent)})
}
pub fn save_appearance(root: &Path, body: &Value) -> Result<crate::api::Http> {
    let raw = s(&body["accent"]);
    let Some(accent) = ACCENTS.iter().find(|a| **a == raw) else { return Ok(crate::api::error_tr(root, 400, "invalid_accent", &[("value", &raw)])); };
    set_key(root, "accent", accent)?;
    Ok((200, appearance_json(root)))
}

pub fn locale_json(root: &Path) -> Value {
    let (l, src) = locale_info(root);
    json!({"ok": true, "locale": l.as_str(), "source": src.as_str()})
}

fn extra_path_list(doc: &Value) -> Vec<String> {
    if let Some(one) = doc["extra_path"].as_str() {
        let t = one.trim();
        return if t.is_empty() { vec![] } else { vec![t.to_string()] };
    }
    doc["extra_path"].as_array().into_iter().flatten()
        .filter_map(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).collect()
}

fn valid_proxy_url(raw: &str) -> bool {
    if raw.is_empty() { return true; }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) { return false; }
    let Ok(u) = reqwest::Url::parse(raw) else { return false; };
    matches!(u.scheme(), "http" | "https" | "socks5" | "socks5h") && u.host_str().is_some_and(|h| !h.is_empty())
}

/// `GET /api/settings/runtime`: exposes user-editable keys of `config/runtime.json` with resolved offset / reachability hints.
pub fn runtime_settings_json(root: &Path) -> Value {
    let doc = config(root);
    let http_proxy = s(&doc["http_proxy"]).trim().to_string();
    let home_timezone = s(&doc["home_timezone"]).trim().to_string();
    let display_timezone = s(&doc["display_timezone"]).trim().to_string();
    let extra_path = extra_path_list(&doc);
    let now_ts = chrono::Utc::now().timestamp();
    let eff_home = crate::tz::home_offset(root, now_ts).to_string();
    let eff_disp = crate::tz::display_offset(root, now_ts).to_string();
    let proxy_reachable = if http_proxy.is_empty() { None } else { Some(reachable(&http_proxy)) };
    let system_proxy = platform::system_proxy().and_then(|sp| sp.https.or(sp.http));
    json!({
        "ok": true,
        "config": {
            "http_proxy": http_proxy,
            "home_timezone": home_timezone,
            "display_timezone": display_timezone,
            "extra_path": extra_path,
        },
        "effective": {
            "home_offset": eff_home,
            "display_offset": eff_disp,
            "proxy_reachable": proxy_reachable,
            "system_proxy": system_proxy,
        }
    })
}

/// `PUT/POST /api/settings/runtime`: validates and atomically persists proxy, timezone, and `extra_path` into `config/runtime.json`.
pub fn save_runtime_settings(root: &Path, body: &Value) -> Result<crate::api::Http> {
    let raw = if body["config"].is_object() { &body["config"] } else { body };
    if !raw.is_object() { return Ok(crate::api::error_tr(root, 400, "runtime_object", &[])); }
    let now_ts = chrono::Utc::now().timestamp();

    let next_proxy = match raw.get("http_proxy") {
        Some(v) => {
            let Some(text) = v.as_str() else { return Ok(crate::api::error_tr(root, 400, "invalid_http_proxy", &[("value", &v.to_string())])); };
            let t = text.trim();
            if !valid_proxy_url(t) { return Ok(crate::api::error_tr(root, 400, "invalid_http_proxy", &[("value", t)])); }
            Some(t.to_string())
        }
        None => None,
    };

    let parse_tz_field = |key: &str| -> std::result::Result<Option<String>, crate::api::Http> {
        match raw.get(key) {
            Some(v) => {
                let Some(text) = v.as_str() else { return Err(crate::api::error_tr(root, 400, "invalid_timezone", &[("value", &v.to_string())])); };
                let t = text.trim();
                if !t.is_empty() && crate::tz::parse_offset(t, now_ts).is_none() {
                    return Err(crate::api::error_tr(root, 400, "invalid_timezone", &[("value", t)]));
                }
                Ok(Some(t.to_string()))
            }
            None => Ok(None),
        }
    };
    let next_home_tz = match parse_tz_field("home_timezone") { Ok(v) => v, Err(resp) => return Ok(resp) };
    let next_disp_tz = match parse_tz_field("display_timezone") { Ok(v) => v, Err(resp) => return Ok(resp) };

    let next_extra_path = match raw.get("extra_path") {
        Some(v) => {
            let Some(arr) = v.as_array() else { return Ok(crate::api::error_tr(root, 400, "invalid_extra_path", &[])); };
            if arr.len() > 32 { return Ok(crate::api::error_tr(root, 400, "invalid_extra_path", &[])); }
            let mut cleaned = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(str_val) = item.as_str() else { return Ok(crate::api::error_tr(root, 400, "invalid_extra_path", &[])); };
                let t = str_val.trim();
                if t.is_empty() { continue; }
                if t.chars().any(char::is_control) { return Ok(crate::api::error_tr(root, 400, "invalid_extra_path", &[])); }
                if !cleaned.iter().any(|x| x == t) { cleaned.push(t.to_string()); }
            }
            Some(cleaned)
        }
        None => None,
    };

    let _lock = util::Lock::acquire(root, "config.lock")?;
    let path = root.join("config/runtime.json");
    let prev = util::read(&path)?;
    let mut doc = if prev.is_empty() { json!({}) } else {
        match serde_json::from_slice::<Value>(&prev) {
            Ok(v) if v.is_object() => v,
            Ok(_) => return Ok(crate::api::error_tr(root, 422, "runtime_config_malformed", &[("error", "root is not an object")])),
            Err(e) => return Ok(crate::api::error_tr(root, 422, "runtime_config_malformed", &[("error", &e.to_string())])),
        }
    };
    if let Some(p) = next_proxy { doc["http_proxy"] = json!(p); }
    if let Some(tz) = next_home_tz { doc["home_timezone"] = json!(tz); }
    if let Some(tz) = next_disp_tz { doc["display_timezone"] = json!(tz); }
    if let Some(paths) = next_extra_path { doc["extra_path"] = json!(paths); }
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if bytes != prev {
        if !prev.is_empty() { util::backup(root, "runtime", &prev)?; }
        util::atomic_write(&path, &bytes)?;
    }
    Ok((200, runtime_settings_json(root)))
}

/// `GET /api/settings/info`: safe environment & diagnostics summary (never includes secrets or credentials).
pub fn settings_info_json(root: &Path) -> Value {
    let store = Todos::new(root);
    let (domains_count, todos_open, todos_done) = match crate::perf_cache::domains(root) {
        Ok(reg) => {
            let (mut open, mut done) = (0usize, 0usize);
            for d in &reg.domains {
                for item in store.list(&d.id, true).unwrap_or_default() {
                    if item.done { done += 1; } else if !item.rejected { open += 1; }
                }
            }
            (reg.domains.len(), open, done)
        }
        Err(_) => (0, 0, 0),
    };
    json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "edition": if crate::wechat_api::VAULT_ENABLED { "private" } else { "public" },
        "platform": env::consts::OS,
        "arch": env::consts::ARCH,
        "data_root": root.display().to_string(),
        "demo": crate::demo::is_demo(root),
        "locale": locale(root).as_str(),
        "domains_count": domains_count,
        "todos_open": todos_open,
        "todos_done": todos_done,
    })
}

/// `GET /api/settings/export`: exports user todos and memory markdown files (never config secrets or credentials).
pub fn settings_export_json(root: &Path) -> Result<Value> {
    let exported_at = chrono::Utc::now().to_rfc3339();
    let mut todo_docs = vec![];
    let mut domain_memory_docs = vec![];
    if let Ok(reg) = Todos::new(root).registry() {
        for d in &reg.domains {
            let todo_md = util::read_text(&root.join("todos").join(format!("{}.md", d.id))).unwrap_or_default();
            todo_docs.push(json!({"domain": d.id, "label": d.label, "markdown": todo_md}));
            let mem_md = util::read_text(&root.join("memory/domains").join(format!("{}.md", d.id))).unwrap_or_default();
            if !mem_md.trim().is_empty() {
                domain_memory_docs.push(json!({"domain": d.id, "label": d.label, "markdown": mem_md}));
            }
        }
    }
    let mut global_memory = serde_json::Map::new();
    for (key, rel) in [("soul", "memory/SOUL.md"), ("memory", "memory/MEMORY.md"), ("decisions", "memory/DECISIONS.md")] {
        let text = util::read_text(&root.join(rel)).unwrap_or_default();
        if !text.trim().is_empty() { global_memory.insert(key.into(), json!(text)); }
    }

    let mut md = format!("# Zeno Backup\n\n- Exported: {exported_at}\n- Version: {}\n\n", env!("CARGO_PKG_VERSION"));
    md.push_str("## Todos\n\n");
    for d in &todo_docs {
        md.push_str(&format!("### {} (`{}`)\n\n", s(&d["label"]), s(&d["domain"])));
        let body = s(&d["markdown"]);
        if body.trim().is_empty() { md.push_str("_(empty)_\n\n"); } else { md.push_str(body.trim_end()); md.push_str("\n\n"); }
    }
    md.push_str("## Memory\n\n");
    for (k, v) in &global_memory {
        md.push_str(&format!("### {k}\n\n{}\n\n", s(v).trim_end()));
    }
    for d in &domain_memory_docs {
        md.push_str(&format!("### {} (`{}`)\n\n{}\n\n", s(&d["label"]), s(&d["domain"]), s(&d["markdown"]).trim_end()));
    }

    Ok(json!({
        "ok": true,
        "exported_at": exported_at,
        "version": env!("CARGO_PKG_VERSION"),
        "todos": todo_docs,
        "memory": { "global": global_memory, "domains": domain_memory_docs },
        "markdown": md,
    }))
}

fn push_unique_path(out: &mut Vec<PathBuf>, seen: &mut HashSet<String>, p: PathBuf) {
    if p.as_os_str().is_empty() { return; }
    let raw = p.to_string_lossy();
    let key = if cfg!(windows) { raw.to_ascii_lowercase() } else { raw.into_owned() };
    if seen.insert(key) { out.push(p); }
}

fn push_expanded(out: &mut Vec<PathBuf>, seen: &mut HashSet<String>, raw: &str) {
    let t = raw.trim();
    if !t.is_empty() { push_unique_path(out, seen, expand(t)); }
}

fn child_path_entries(root: &Path) -> Vec<PathBuf> {
    let raw = config(root);
    let extras: Vec<String> = if raw["extra_path"].is_string() { vec![s(&raw["extra_path"])] }
        else { raw["extra_path"].as_array().into_iter().flatten().map(s).collect() };
    let (mut out, mut seen) = (vec![], HashSet::new());
    for p in extras.iter().map(String::as_str).chain(SYS_BINS.iter().copied()) {
        push_expanded(&mut out, &mut seen, p);
    }
    out
}

pub fn child_path(root: &Path) -> String {
    platform::join_paths(child_path_entries(root))
}

pub fn cli_search_paths(root: &Path) -> Vec<PathBuf> {
    let (mut out, mut seen) = (vec![], HashSet::new());
    for p in child_path_entries(root) { push_unique_path(&mut out, &mut seen, p); }
    for p in USER_BINS.iter().copied().chain(SYS_BINS.iter().copied()) {
        push_expanded(&mut out, &mut seen, p);
    }
    #[cfg(windows)]
    {
        for (key, suffix) in [
            ("APPDATA", Some("npm")),
            ("LOCALAPPDATA", Some("pnpm")),
            ("LOCALAPPDATA", Some("agy\\bin")),
            ("LOCALAPPDATA", Some("Microsoft\\WinGet\\Links")),
            ("NVM_SYMLINK", None),
            ("ProgramFiles", Some("nodejs")),
            ("ProgramData", Some("chocolatey\\bin")),
        ] {
            if let Ok(base) = env::var(key) && !base.trim().is_empty() {
                let p = match suffix {
                    Some(sub) => PathBuf::from(base).join(sub),
                    None => PathBuf::from(base),
                };
                push_unique_path(&mut out, &mut seen, p);
            }
        }
    }
    for p in platform::split_paths(&env::var("PATH").unwrap_or_default()) {
        push_unique_path(&mut out, &mut seen, p);
    }
    out
}

pub fn no_proxy(root: &Path) -> String {
    crate::perf_cache::no_proxy_cached(root, || {
        let mut hosts: Vec<String> = vec!["localhost".into(), "127.0.0.1".into(), "::1".into()];
        if let Ok(reg) = crate::perf_cache::domains(root) && let Ok((_, cols)) = sources::load(root, &reg) {
            for col in cols.iter().filter(|c| c.enabled() && c.config["no_proxy"] == true) {
                for key in ["base_url", "api_base_url", "host", "api_base"] {
                    if let Some(h) = reqwest::Url::parse(&s(&col.config[key])).ok().and_then(|u| u.host_str().map(str::to_string)) {
                        if !hosts.contains(&h) { hosts.push(h); }
                    }
                }
            }
        }
        hosts.join(",")
    })
}

fn reachable(url: &str) -> bool {
    crate::perf_cache::reachable_cached(url, |u_str| {
        let Ok(u) = reqwest::Url::parse(u_str) else { return false; };
        let Some(host) = u.host_str() else { return false; };
        (host, u.port_or_known_default().unwrap_or(80)).to_socket_addrs().ok()
            .is_some_and(|mut a| a.any(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()))
    })
}

fn env_set_with_case(map: &mut BTreeMap<String, String>, key: impl Into<String>, value: String, case_insensitive: bool) {
    let key = key.into();
    if case_insensitive {
        map.retain(|k, _| !k.eq_ignore_ascii_case(&key));
    }
    map.insert(key, value);
}

fn env_get_with_case<'a>(map: &'a BTreeMap<String, String>, key: &str, case_insensitive: bool) -> Option<&'a str> {
    if !case_insensitive {
        return map.get(key).map(String::as_str);
    }
    map.get(key)
        .or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))
        .map(String::as_str)
}

fn strip_env_with_case(map: &mut BTreeMap<String, String>, patterns: &[&str], case_insensitive: bool) {
    for pat in patterns {
        if let Some(prefix) = pat.strip_suffix('*') {
            if case_insensitive {
                let p_low = prefix.to_ascii_lowercase();
                map.retain(|k, _| !k.to_ascii_lowercase().starts_with(&p_low));
            } else {
                map.retain(|k, _| !k.starts_with(prefix));
            }
        } else if case_insensitive {
            map.retain(|k, _| !k.eq_ignore_ascii_case(pat));
        } else {
            map.remove(*pat);
        }
    }
}

/// Inserts an environment variable, removing any case-colliding key on Windows so a trailing
/// mixed-case entry (such as `Path` or `https_proxy`) can never overwrite our canonical key.
pub fn env_set(map: &mut BTreeMap<String, String>, key: impl Into<String>, value: String) {
    env_set_with_case(map, key, value, cfg!(windows));
}

/// Looks up an environment variable (case-insensitively on Windows).
pub fn env_get<'a>(map: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    env_get_with_case(map, key, cfg!(windows))
}

/// Removes environment variables matching exact names or `PREFIX*` globs (case-insensitively on Windows).
pub fn strip_env(map: &mut BTreeMap<String, String>, patterns: &[&str]) {
    strip_env_with_case(map, patterns, cfg!(windows));
}

fn merge_no_proxy(existing: Option<&str>, base: &str, extra: &[String]) -> String {
    let mut hosts: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        for part in raw.split(',') {
            let t = part.trim();
            if !t.is_empty() && !hosts.iter().any(|h| h.eq_ignore_ascii_case(t)) {
                hosts.push(t.to_string());
            }
        }
    };
    if let Some(ex) = existing { push(ex); }
    push(base);
    for item in extra { push(item); }
    hosts.join(",")
}

fn apply_proxy_env(
    out: &mut BTreeMap<String, String>,
    configured_proxy: &str,
    system: Option<&platform::SystemProxy>,
    base_no_proxy: &str,
    is_reachable: &dyn Fn(&str) -> bool,
    case_insensitive: bool,
) {
    let env_nonempty = |map: &BTreeMap<String, String>, upper: &str, lower: &str| -> Option<String> {
        env_get_with_case(map, upper, case_insensitive)
            .filter(|v| !v.trim().is_empty())
            .or_else(|| (!case_insensitive).then(|| map.get(lower).map(String::as_str)).flatten().filter(|v| !v.trim().is_empty()))
            .map(|v| v.trim().to_string())
    };
    if env_nonempty(out, "HTTPS_PROXY", "https_proxy").is_some() {
        return;
    }
    let existing_no_proxy = env_nonempty(out, "NO_PROXY", "no_proxy");
    let set_proxy = |out: &mut BTreeMap<String, String>, http_url: String, https_url: String, extra_no_proxy: &[String]| {
        env_set_with_case(out, "HTTP_PROXY", http_url, case_insensitive);
        env_set_with_case(out, "HTTPS_PROXY", https_url, case_insensitive);
        env_set_with_case(out, "NO_PROXY", merge_no_proxy(existing_no_proxy.as_deref(), base_no_proxy, extra_no_proxy), case_insensitive);
    };

    let cfg_proxy = configured_proxy.trim();
    if !cfg_proxy.is_empty() && valid_proxy_url(cfg_proxy) && is_reachable(cfg_proxy) {
        set_proxy(out, cfg_proxy.to_string(), cfg_proxy.to_string(), &[]);
        return;
    }
    if let Some(all) = env_nonempty(out, "ALL_PROXY", "all_proxy")
        && valid_proxy_url(&all)
        && is_reachable(&all)
    {
        let http_url = env_nonempty(out, "HTTP_PROXY", "http_proxy")
            .filter(|h| valid_proxy_url(h) && is_reachable(h))
            .unwrap_or_else(|| all.clone());
        set_proxy(out, http_url, all, &[]);
        return;
    }
    if let Some(sp) = system
        && let Some(https_p) = sp.https.as_deref().or(sp.http.as_deref())
        && valid_proxy_url(https_p)
        && is_reachable(https_p)
    {
        let http_p = sp.http.as_deref()
            .filter(|h| valid_proxy_url(h) && is_reachable(h))
            .unwrap_or(https_p);
        set_proxy(out, http_p.to_string(), https_p.to_string(), &sp.no_proxy);
    }
}

pub fn environment(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in env::vars() {
        env_set(&mut out, k, v);
    }
    env_set(&mut out, "ZENO_ROOT", root.to_string_lossy().into_owned());
    env_set(&mut out, "LARK_CLI_NO_PROXY_WARN", "1".into());
    let (mut path_entries, mut seen) = (vec![], HashSet::new());
    if let Some(dir) = exe_dir() { push_unique_path(&mut path_entries, &mut seen, dir); }
    for p in cli_search_paths(root) { push_unique_path(&mut path_entries, &mut seen, p); }
    env_set(&mut out, "PATH", platform::join_paths(&path_entries));
    let configured_proxy = s(&config(root)["http_proxy"]).trim().to_string();
    let sys_proxy = platform::system_proxy();
    apply_proxy_env(&mut out, &configured_proxy, sys_proxy.as_ref(), &no_proxy(root), &reachable, cfg!(windows));
    out
}

pub struct Output { pub code: i32, pub stdout: String, pub stderr: String }

type LineCb = Arc<dyn Fn(&str) -> bool + Send + Sync>;

#[derive(Default)]
pub struct RunControl<'a> {
    pub cancel: Option<&'a (dyn Fn() -> bool + Sync)>,
    pub on_stdout_line: Option<LineCb>,
    /// Keeps the child's stdin open after `input` so the caller can write more later (see [`LiveStdin`]). The caller
    /// must close it (directly or from `tick`) or the child only ends at the timeout / cancel.
    pub live_stdin: Option<LiveStdin>,
    /// Called about every 20ms while the child runs (e.g. to close a live stdin once the child went idle).
    pub tick: Option<&'a (dyn Fn() + Sync)>,
}

/// A child's stdin that stays open after the initial payload. Writes made before the payload is fully written are
/// buffered and flushed right after it, so they always follow it. Closing is final; anything already handed to
/// `write` is still delivered first.
#[derive(Clone, Default)]
pub struct LiveStdin(Arc<Mutex<LiveStdinState>>);

#[derive(Default)]
pub struct LiveStdinState { pipe: Option<ChildStdin>, queued: Vec<u8>, attached: bool, closed: bool }

impl LiveStdinState {
    pub fn is_closed(&self) -> bool { self.closed }
    /// false = closed (or the pipe broke, which closes it); nothing was written.
    pub fn write(&mut self, data: &str) -> bool {
        if self.closed { return false; }
        if !self.attached { self.queued.extend_from_slice(data.as_bytes()); return true; }
        let ok = self.pipe.as_mut().is_some_and(|p| p.write_all(data.as_bytes()).and_then(|()| p.flush()).is_ok());
        if !ok { self.close(); }
        ok
    }
    pub fn close(&mut self) { self.closed = true; if self.attached { self.pipe = None; } }
    fn attach(&mut self, mut pipe: ChildStdin) {
        self.attached = true;
        let queued = std::mem::take(&mut self.queued);
        if queued.is_empty() || pipe.write_all(&queued).and_then(|()| pipe.flush()).is_ok() {
            if !self.closed { self.pipe = Some(pipe); }
        } else { self.closed = true; }
    }
}

impl LiveStdin {
    /// One lock for "decide + write / close", so callers can make both atomic with their own bookkeeping.
    pub fn lock(&self) -> MutexGuard<'_, LiveStdinState> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }
}

fn drain(mut pipe: impl Read, on_line: Option<LineCb>) -> String {
    let (mut out, mut line, mut buf) = (vec![], vec![], [0u8; 8192]);
    let flush = |line: &mut Vec<u8>, nl: bool, out: &mut Vec<u8>, cb: &dyn Fn(&str) -> bool| {
        if cb(String::from_utf8_lossy(line).trim_end_matches('\r')) {
            if nl { line.push(b'\n'); }
            let keep = line.len().min(STDOUT_MAX_BYTES.saturating_sub(out.len()));
            out.extend_from_slice(&line[..keep]);
        }
        line.clear();
    };
    while let Ok(n) = pipe.read(&mut buf) {
        if n == 0 { break; }
        if let Some(cb) = &on_line {
            let mut chunk = &buf[..n];
            while let Some(pos) = chunk.iter().position(|b| *b == b'\n') {
                let room = STREAM_LINE_MAX_BYTES.saturating_sub(line.len());
                line.extend_from_slice(&chunk[..pos.min(room)]);
                flush(&mut line, true, &mut out, cb.as_ref());
                chunk = &chunk[pos + 1..];
            }
            let room = STREAM_LINE_MAX_BYTES.saturating_sub(line.len());
            line.extend_from_slice(&chunk[..chunk.len().min(room)]);
        } else {
            let keep = n.min(STDOUT_MAX_BYTES.saturating_sub(out.len()));
            out.extend_from_slice(&buf[..keep]);
        }
    }
    if let Some(cb) = &on_line && !line.is_empty() { flush(&mut line, false, &mut out, cb.as_ref()); }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn run(root: &Path, args: &[String], seconds: f64, cwd: Option<&Path>, input: Option<&str>) -> Output {
    run_controlled(root, args, seconds, cwd, input, &BTreeMap::new(), &[], &RunControl::default())
}

pub fn run_with_env(
    root: &Path, args: &[String], seconds: f64, cwd: Option<&Path>, input: Option<&str>,
    extra_env: &BTreeMap<String, String>, remove_env: &[&str],
) -> Output {
    run_controlled(root, args, seconds, cwd, input, extra_env, remove_env, &RunControl::default())
}

/// Spawns a program that may just have been written (an unpacked plugin). Linux refuses it as busy while a process another
/// thread forked meanwhile still holds the file open for writing, which lasts until that process runs its own program.
fn spawn_written(cmd: &mut Command) -> std::io::Result<Child> {
    for _ in 0..20 {
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(50)),
            result => return result,
        }
    }
    cmd.spawn()
}

#[allow(clippy::too_many_arguments)]
pub fn run_controlled(
    root: &Path, args: &[String], seconds: f64, cwd: Option<&Path>, input: Option<&str>,
    extra_env: &BTreeMap<String, String>, remove_env: &[&str], ctl: &RunControl,
) -> Output {
    let fail = |code, msg| Output { code, stdout: String::new(), stderr: msg };
    if args.is_empty() { return fail(1, "empty command".into()); }
    let mut env_map = environment(root);
    for (k, v) in extra_env { env_set(&mut env_map, k.clone(), v.clone()); }
    strip_env(&mut env_map, remove_env);
    let mut cmd = platform::command(&args[0], env_get(&env_map, "PATH"));
    let live = ctl.live_stdin.clone();
    cmd.args(&args[1..]).env_clear().envs(env_map)
        .stdin(if input.is_some() || live.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    platform::configure_child(&mut cmd);
    if let Some(cwd) = cwd { cmd.current_dir(cwd); }
    let mut child = match spawn_written(&mut cmd) {
        Ok(c) => c,
        Err(e) => return fail(if e.kind() == std::io::ErrorKind::NotFound { 127 } else { 1 }, format!("command {}: {e}", args[0])),
    };
    let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (mut group, on_line) = (ChildGroup::track_child(&child), ctl.on_stdout_line.clone());
    let (out, err) = (std::thread::spawn(move || drain(stdout, on_line)), std::thread::spawn(move || drain(stderr, None)));
    let writer = child.stdin.take().map(|mut stdin| {
        let (bytes, live) = (input.unwrap_or("").as_bytes().to_vec(), live.clone());
        // Without a live channel the pipe drops (EOF) right after the payload; with one it is handed over instead.
        std::thread::spawn(move || {
            let ok = stdin.write_all(&bytes).is_ok();
            if let Some(live) = live { if ok { live.lock().attach(stdin); } else { live.lock().close(); } }
        })
    });
    let (start, timeout) = (
        Instant::now(),
        (seconds > 0.0 && seconds.is_finite()).then(|| Duration::from_secs_f64(seconds)),
    );
    let (mut timed_out, mut user_cancelled, mut poll_ms) = (false, false, if ctl.tick.is_some() { 20u64 } else { 1u64 });
    while !platform::child_has_exited(&child) {
        let cancel_req = ctl.cancel.is_some_and(|c| c());
        let deadline_hit = timeout.is_some_and(|t| start.elapsed() >= t);
        if deadline_hit || cancelled() || cancel_req {
            group.terminate_graceful();
            let grace = Instant::now();
            while grace.elapsed() < Duration::from_secs(3) && !platform::child_has_exited(&child) {
                std::thread::sleep(Duration::from_millis(10));
            }
            if cancel_req { user_cancelled = true; } else { timed_out = true; }
            break;
        }
        if let Some(tick) = ctl.tick { tick(); }
        std::thread::sleep(Duration::from_millis(poll_ms));
        poll_ms = (poll_ms * 2).min(20);
    }
    group.kill_force();
    let status = child.wait();
    group.disarm();
    if let Some(live) = &live { live.lock().close(); }
    if let Some(w) = writer { let _ = w.join(); }
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let code = if timed_out { 124 } else if user_cancelled { CANCELLED_EXIT_CODE } else {
        status.map_or(1, platform::exit_code)
    };
    Output {
        code,
        stdout: if timed_out { String::new() } else { stdout },
        stderr: if timed_out { format!("timeout after {seconds}s") } else if user_cancelled { "cancelled".into() } else { stderr },
    }
}

pub fn strings(args: &[&str]) -> Vec<String> { args.iter().map(|s| s.to_string()).collect() }

/// Directory of the running executable (where the sibling `zeno-*` binaries live).
pub fn exe_dir() -> Option<PathBuf> { env::current_exe().ok()?.parent().map(Path::to_path_buf) }

/// The checkout this binary was compiled from (`CARGO_MANIFEST_DIR/..`).
pub fn build_code_dir() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap_or(manifest).to_path_buf()
}

/// Code directory (web/dist, desktop helpers, sibling builds): `ZENO_CODE_DIR` → nearest ancestor of the running
/// executable holding `backend/Cargo.toml` or a bundled `web/dist/index.html` → the checkout this binary was built from.
pub fn code_dir() -> PathBuf { code_dir_with(crate::legacy::env_compat("CODE_DIR"), env::current_exe().ok(), &build_code_dir()) }

pub(crate) fn code_dir_with(env_dir: Option<String>, exe: Option<PathBuf>, build: &Path) -> PathBuf {
    if let Some(dir) = env_dir { return PathBuf::from(dir); }
    exe.as_deref().and_then(Path::parent).into_iter().flat_map(Path::ancestors)
        .find(|d| d.join("backend/Cargo.toml").is_file() || d.join("web/dist/index.html").is_file())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| build.to_path_buf())
}

/// `PATH` for agents and helpers: the running executable's directory first, so bare `zeno-sync` / `zeno-status` /
/// `zeno-domains` resolve to the sibling binaries, then `rest`.
pub fn with_exe_dir(rest: &str) -> String {
    match exe_dir() {
        Some(dir) => {
            let mut entries = vec![dir];
            entries.extend(platform::split_paths(rest));
            platform::join_paths(&entries)
        }
        None => rest.to_string(),
    }
}

pub fn binary(name: &str) -> Result<PathBuf> {
    let file_name = format!("{name}{}", env::consts::EXE_SUFFIX);
    let path = env::current_exe().map_err(|e| e.to_string())?.parent().ok_or("executable parent unavailable")?.join(&file_name);
    if path.is_file() { Ok(path) } else { Err(format!("missing Rust binary {}: build the backend binaries together", path.display())) }
}

pub fn supervisor(method: &str, path: &str, payload: Option<&Value>, seconds: u64) -> Option<Result<(u16, Value)>> {
    let base = crate::legacy::env_compat("SUPERVISOR_URL")?;
    let token = crate::legacy::env_compat("SUPERVISOR_TOKEN").unwrap_or_default();
    let req = (|| -> Result<(u16, Value)> {
        let mut r = crate::perf_cache::SUPERVISOR_HTTP
            .request(method.parse().map_err(|_| "invalid method")?, format!("{}{path}", base.trim().trim_end_matches('/')))
            .timeout(Duration::from_secs(seconds)).bearer_auth(token);
        if let Some(p) = payload { r = r.json(p); }
        let resp = r.send().map_err(|e| e.to_string())?;
        let (status, text) = (resp.status().as_u16(), resp.text().map_err(|e| e.to_string())?);
        let val = if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or_else(|_| json!({"ok":false,"error":text})) };
        Ok((status, val))
    })();
    Some(req.map_err(|e| format!("桌面端托管服务不可用：{e}")))
}

pub fn daemons(root: &Path) -> Result<Vec<Value>> {
    crate::perf_cache::daemons_cached(root, || match supervisor("GET", "/daemons", None, 2) {
        None => Ok(launchd_daemons(root)),
        Some(Ok((200, Value::Array(rows)))) => Ok(rows),
        Some(Ok((st, v))) => Err(format!("桌面端托管服务返回 HTTP {st}：{}", if v["error"].is_string() { s(&v["error"]) } else { tail(&v.to_string(), 200) })),
        Some(Err(e)) => Err(e),
    })
}

fn launchd_daemons(root: &Path) -> Vec<Value> {
    let (prefix, mut loaded) = (prefix(root), BTreeMap::new());
    if cfg!(target_os = "macos") {
        let out = run(root, &strings(&["launchctl", "list"]), 5.0, None, None);
        if out.code == 0 {
            for c in out.stdout.lines().map(|l| l.split('\t').collect::<Vec<_>>()) {
                if c.len() == 3 && c[2].starts_with(&format!("{prefix}.")) {
                    loaded.insert(c[2].to_string(), (c[0].to_string(), c[1].to_string()));
                }
            }
        }
    }
    DAEMONS.iter().map(|(key, suffix, title)| {
        let label = format!("{prefix}.{suffix}");
        let info = loaded.get(&label);
        json!({"key": key, "label": label, "title": title, "loaded": info.is_some(),
            "running": info.is_some_and(|(p, _)| p != "-"), "pid": info.and_then(|(p, _)| (p != "-").then_some(p)), "last_exit": info.map(|(_, c)| c)})
    }).collect()
}

pub fn restart(root: &Path, body: &Value) -> (u16, Value) {
    crate::perf_cache::invalidate_daemons(root);
    let name = s(&body["name"]).trim().to_string();
    if !matches!(name.as_str(), "feishu-events" | "wecom-events") {
        return crate::api::error(400, "只能重启：feishu-events / wecom-events");
    }
    match supervisor("POST", "/daemons/restart", Some(&json!({"name": name})), 15) {
        Some(Ok((st, v))) => return (st, if v.is_object() { v } else { json!({"ok": false, "error": "invalid supervisor response"}) }),
        Some(Err(e)) => return crate::api::error(503, e),
        None => {}
    }
    #[cfg(target_os = "macos")]
    {
        let (label, uid) = (format!("{}.{name}", prefix(root)), unsafe { libc::getuid() });
        let out = run(root, &strings(&["launchctl", "kickstart", "-k", &format!("gui/{uid}/{label}")]), 15.0, None, None);
        if out.code != 0 {
            let err = if out.stderr.trim().is_empty() { &out.stdout } else { &out.stderr };
            return (500, json!({"ok": false, "label": label, "error": format!("重启失败（launchctl 退出码 {}）：{}", out.code, tail(err, 400))}));
        }
        (200, json!({"ok": true, "label": label}))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (root, name);
        crate::api::error(501, "当前平台未使用 launchd，也未连接桌面端托管服务")
    }
}

pub fn tail(text: &str, len: usize) -> String {
    text.trim().chars().rev().take(len).collect::<String>().chars().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn code_dir_order_env_then_exe_ancestor_then_build_dir() {
        let (code, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        write(code.path(), "backend/Cargo.toml", "[package]\n");
        let exe = code.path().join("backend/target/release/zeno-server");
        let build = Path::new("/build/checkout");
        assert_eq!(code_dir_with(Some("/env/code".into()), Some(exe.clone()), build), PathBuf::from("/env/code"));
        assert_eq!(code_dir_with(None, Some(exe), build), code.path());
        assert_eq!(code_dir_with(None, Some(other.path().join("bin/zeno-server")), build), build);
        // Standalone release bundle layout: `<bundle>/bin/zeno-server` + `<bundle>/web/dist/index.html` without Cargo.toml.
        write(other.path(), "web/dist/index.html", "<!doctype html>\n");
        assert_eq!(code_dir_with(None, Some(other.path().join("bin/zeno-server")), build), other.path());
        assert_eq!(code_dir_with(None, None, build), build);
        assert!(build_code_dir().join("backend/Cargo.toml").is_file());
        // With the default target dir this test binary lives under backend/target, so the walk finds this checkout
        // (scripts/verify_export.sh builds with a separate CARGO_TARGET_DIR, where the walk cannot apply).
        let me = env::current_exe().unwrap();
        if me.starts_with(build_code_dir()) { assert_eq!(code_dir_with(None, Some(me), build), build_code_dir()); }
    }

    #[test]
    fn agent_path_starts_with_the_executable_dir() {
        let root = tempfile::tempdir().unwrap();
        let exe = exe_dir().unwrap();
        let env_paths = platform::split_paths(&environment(root.path())["PATH"]);
        assert_eq!(env_paths.first(), Some(&exe));
        let joined = platform::split_paths(&with_exe_dir("/usr/bin"));
        assert_eq!(joined, vec![exe, PathBuf::from("/usr/bin")]);
    }

    #[test]
    fn locale_resolution_order_config_data_system_default() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let (zh_sys, en_sys, none) = (|| Some("zh_CN.UTF-8".to_string()), || Some("en_US.UTF-8".to_string()), || None);
        assert_eq!(resolve_locale(r, &none), (Locale::En, LocaleSource::Default));
        assert_eq!(resolve_locale(r, &|| Some("C".into())), (Locale::En, LocaleSource::Default));
        assert_eq!(resolve_locale(r, &zh_sys), (Locale::ZhCn, LocaleSource::System));
        assert_eq!(resolve_locale(r, &en_sys), (Locale::En, LocaleSource::System));
        // A freshly generated todo template (CJK only in headings / notes) is not "owner data".
        write(r, "todos/personal.md", "# 个人 待办\n\n> 域隔离：仅存放\n\n## 🔴 待处理\n- [ ] `P1` Buy milk\n");
        assert_eq!(resolve_locale(r, &en_sys), (Locale::En, LocaleSource::System));
        write(r, "todos/personal.md", "# Personal\n- [ ] `P1` 买牛奶\n");
        assert_eq!(resolve_locale(r, &en_sys), (Locale::ZhCn, LocaleSource::Data));
        assert_eq!(resolve_locale(r, &none), (Locale::ZhCn, LocaleSource::Data));
        write(r, "config/runtime.json", r#"{"locale": "en"}"#);
        assert_eq!(resolve_locale(r, &zh_sys), (Locale::En, LocaleSource::Config));
        // Invalid explicit values are ignored rather than trusted.
        write(r, "config/runtime.json", r#"{"locale": "fr"}"#);
        assert_eq!(resolve_locale(r, &none), (Locale::ZhCn, LocaleSource::Data));
    }

    #[test]
    fn set_locale_preserves_other_keys_backs_up_and_invalidates_cache() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, "config/runtime.json", "{\n  \"http_proxy\": \"http://127.0.0.1:1\",\n  \"extra_path\": [\"~/bin\"]\n}\n");
        assert_eq!(locale_info(r), (Locale::ZhCn, LocaleSource::System)); // test system locale is zh-CN; now cached
        assert_eq!(set_locale(r, "en").unwrap(), Ok((Locale::En, LocaleSource::Config)));
        assert_eq!(locale(r), Locale::En);
        let doc = util::read_json(&r.join("config/runtime.json"));
        assert_eq!((s(&doc["http_proxy"]).as_str(), s(&doc["extra_path"][0]).as_str(), s(&doc["locale"]).as_str()), ("http://127.0.0.1:1", "~/bin", "en"));
        assert_eq!(doc.as_object().unwrap().keys().next().unwrap(), "http_proxy");
        assert!(std::fs::read_dir(r.join("state/backups")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("runtime-")));
        assert_eq!(set_locale(r, "fr").unwrap(), Err("fr".into()));
        assert_eq!(set_locale(r, "zh_CN").unwrap(), Err("zh_CN".into()));
        assert_eq!(locale(r), Locale::En);
        assert_eq!(set_locale(r, "zh-CN").unwrap(), Ok((Locale::ZhCn, LocaleSource::Config)));
        // An unparsable runtime.json is never clobbered.
        write(r, "config/runtime.json", "{not json");
        assert!(set_locale(r, "en").is_err());
        assert_eq!(std::fs::read_to_string(r.join("config/runtime.json")).unwrap(), "{not json");
        // A missing file is created.
        let d2 = tempfile::tempdir().unwrap();
        assert_eq!(set_locale(d2.path(), "en").unwrap(), Ok((Locale::En, LocaleSource::Config)));
    }

    #[test]
    fn runtime_settings_validation_persistence_and_export_work() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, "config/runtime.json", "{\n  \"locale\": \"zh-CN\",\n  \"launchd_prefix\": \"com.custom\"\n}\n");
        // Validation rejects bad proxy / timezone / extra_path
        assert_eq!(save_runtime_settings(r, &json!({"http_proxy": "not-a-url"})).unwrap().0, 400);
        assert_eq!(save_runtime_settings(r, &json!({"http_proxy": "ftp://127.0.0.1:21"})).unwrap().0, 400);
        assert_eq!(save_runtime_settings(r, &json!({"home_timezone": "../etc/passwd"})).unwrap().0, 400);
        assert_eq!(save_runtime_settings(r, &json!({"extra_path": "bad"})).unwrap().0, 400);
        // Valid save persists and preserves unrelated keys
        let (code, body) = save_runtime_settings(r, &json!({
            "http_proxy": "http://127.0.0.1:8080",
            "home_timezone": "+08:00",
            "display_timezone": "+09:00",
            "extra_path": ["~/.volta/bin", " ~/.local/bin ", "~/.volta/bin"]
        })).unwrap();
        assert_eq!(code, 200);
        assert_eq!(body["config"]["http_proxy"], "http://127.0.0.1:8080");
        assert_eq!(body["config"]["home_timezone"], "+08:00");
        assert_eq!(body["config"]["display_timezone"], "+09:00");
        assert_eq!(body["config"]["extra_path"], json!(["~/.volta/bin", "~/.local/bin"]));
        let raw_doc = util::read_json(&r.join("config/runtime.json"));
        assert_eq!((raw_doc["locale"].as_str(), raw_doc["launchd_prefix"].as_str()), (Some("zh-CN"), Some("com.custom")));
        // Export reads todos and memory only
        let root = util::test_root();
        write(root.path(), "todos/personal.md", "# Personal\n- [ ] `P1` export check\n");
        write(root.path(), "memory/MEMORY.md", "# Memory\n- prefers concise replies\n");
        let exp = settings_export_json(root.path()).unwrap();
        assert_eq!(exp["ok"], true);
        assert!(s(&exp["markdown"]).contains("export check"));
        assert!(s(&exp["markdown"]).contains("prefers concise replies"));
        let info = settings_info_json(root.path());
        assert_eq!((info["ok"].as_bool(), info["todos_open"].as_u64()), (Some(true), Some(1)));
    }

    #[cfg(unix)]
    #[test]
    fn commands_capture_both_pipes_and_timeout_their_own_group() {
        let root = tempfile::tempdir().unwrap();
        let out = run(root.path(), &strings(&["/bin/sh", "-c", "cat; echo problem >&2"]), 2.0, None, Some("hello"));
        assert_eq!((out.code, out.stdout.as_str(), out.stderr.trim()), (0, "hello", "problem"));
        let start = Instant::now();
        let out = run(root.path(), &strings(&["/bin/sh", "-c", "sleep 10"]), 0.05, None, None);
        assert!(out.code == 124 && start.elapsed() < Duration::from_secs(2));
        let extra = BTreeMap::from([("ANTIGRAVITY_FAKE".into(), "1".into()), ("AGY_FAKE".into(), "1".into()), ("KEEP_ME".into(), "ok".into())]);
        let out = run_with_env(root.path(), &strings(&["/bin/sh", "-c", "printf '%s|%s|%s' \"$ANTIGRAVITY_FAKE\" \"$AGY_FAKE\" \"$KEEP_ME\""]),
            2.0, None, None, &extra, &["ANTIGRAVITY_*", "AGY_*"]);
        assert_eq!((out.code, out.stdout.as_str()), (0, "||ok"));
    }

    #[cfg(unix)]
    #[test]
    fn run_controlled_cancel_kills_group_and_keeps_partial_stdout() {
        let root = tempfile::tempdir().unwrap();
        let pidfile = root.path().join("gc.pid");
        let script = format!("echo partial; sleep 30 & echo $! > '{}'; wait", pidfile.display());
        let started = Instant::now();
        let cancel = || started.elapsed() >= Duration::from_millis(300);
        let out = run_controlled(root.path(), &strings(&["/bin/sh", "-c", &script]), 60.0, None, None, &BTreeMap::new(), &[], &RunControl { cancel: Some(&cancel), ..Default::default() });
        assert!(out.code == CANCELLED_EXIT_CODE && out.stderr == "cancelled" && out.stdout.trim() == "partial" && started.elapsed() < Duration::from_secs(5));
        let gc: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        let wait = Instant::now();
        while unsafe { libc::kill(gc, 0) } == 0 && wait.elapsed() < Duration::from_secs(3) { std::thread::sleep(Duration::from_millis(20)); }
        assert_ne!(unsafe { libc::kill(gc, 0) }, 0, "grandchild survived");
    }

    #[cfg(unix)]
    #[test]
    fn live_stdin_takes_later_writes_in_order_and_closes_cleanly() {
        let root = tempfile::tempdir().unwrap();
        let args = strings(&["/bin/sh", "-c", "cat"]);
        // Written before the child even starts: queued, then flushed right after the initial payload.
        let live = LiveStdin::default();
        assert!(live.lock().write("queued\n"));
        let (writer, seen) = (live.clone(), Arc::new(Mutex::new(Vec::<String>::new())));
        let sink = seen.clone();
        let ctl = RunControl {
            live_stdin: Some(live.clone()),
            on_stdout_line: Some(Arc::new(move |l: &str| {
                sink.lock().unwrap().push(l.into());
                let mut io = writer.lock();
                match l { "queued" => assert!(io.write("later\n")), "later" => io.close(), _ => {} }
                true
            })),
            ..Default::default()
        };
        let started = Instant::now();
        let out = run_controlled(root.path(), &args, 10.0, None, Some("first\n"), &BTreeMap::new(), &[], &ctl);
        assert_eq!((out.code, out.stdout.as_str()), (0, "first\nqueued\nlater\n"));
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(live.lock().is_closed() && !live.lock().write("too late\n"), "closed is final");
    }

    #[cfg(unix)]
    #[test]
    fn live_stdin_left_open_ends_by_tick_or_timeout() {
        let root = tempfile::tempdir().unwrap();
        let args = strings(&["/bin/sh", "-c", "cat"]);
        // A tick that closes the pipe after a moment ends the run (cat sees EOF)...
        let live = LiveStdin::default();
        let (closer, started) = (live.clone(), Instant::now());
        let tick = move || if started.elapsed() >= Duration::from_millis(300) { closer.lock().close(); };
        let ctl = RunControl { live_stdin: Some(live), tick: Some(&tick), ..Default::default() };
        let out = run_controlled(root.path(), &args, 10.0, None, Some("x\n"), &BTreeMap::new(), &[], &ctl);
        assert!(out.code == 0 && out.stdout == "x\n" && started.elapsed() < Duration::from_secs(3));
        // ...and without one the wall-clock timeout still applies.
        let started = Instant::now();
        let ctl = RunControl { live_stdin: Some(LiveStdin::default()), ..Default::default() };
        let out = run_controlled(root.path(), &args, 0.3, None, Some("x\n"), &BTreeMap::new(), &[], &ctl);
        assert!(out.code == 124 && started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn zero_timeout_disables_wall_clock_limit_while_keeping_cancel() {
        let root = tempfile::tempdir().unwrap();
        let out = run_controlled(
            root.path(),
            &strings(&["/bin/sh", "-c", "sleep 0.1; printf ok"]),
            0.0,
            None,
            None,
            &BTreeMap::new(),
            &[],
            &RunControl::default(),
        );
        assert_eq!((out.code, out.stdout.as_str()), (0, "ok"));

        let started = Instant::now();
        let cancel = || started.elapsed() >= Duration::from_millis(120);
        let ctl = RunControl { cancel: Some(&cancel), ..Default::default() };
        let cancelled_out = run_controlled(
            root.path(),
            &strings(&["/bin/sh", "-c", "sleep 30"]),
            0.0,
            None,
            None,
            &BTreeMap::new(),
            &[],
            &ctl,
        );
        assert_eq!(cancelled_out.code, CANCELLED_EXIT_CODE);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn run_controlled_streams_stdout_lines() {
        let root = tempfile::tempdir().unwrap();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = seen.clone();
        let ctl = RunControl { on_stdout_line: Some(Arc::new(move |l: &str| { sink.lock().unwrap().push(l.into()); l != "drop" })), ..Default::default() };
        let out = run_controlled(root.path(), &strings(&["/bin/sh", "-c", "printf 'a\\ndrop\\nb\\r\\nc'"]), 5.0, None, None, &BTreeMap::new(), &[], &ctl);
        assert!(out.code == 0 && out.stdout == "a\nb\r\nc" && *seen.lock().unwrap() == vec!["a", "drop", "b", "c"]);
        seen.lock().unwrap().clear();
        let script = format!("head -c {} /dev/zero | tr '\\0' x; printf '\\nend\\n'", STREAM_LINE_MAX_BYTES * 3);
        let out = run_controlled(root.path(), &strings(&["/bin/sh", "-c", &script]), 10.0, None, None, &BTreeMap::new(), &[], &ctl);
        let lines = seen.lock().unwrap().clone();
        assert_eq!((out.code, lines.len(), lines[0].len(), lines[1].as_str(), out.stdout.len()), (0, 2, STREAM_LINE_MAX_BYTES, "end", STREAM_LINE_MAX_BYTES + "\nend\n".len()));
    }

    #[test]
    fn windows_case_insensitive_env_replaces_mixed_case_keys_and_falls_back_to_system_proxy() {
        let mut env = BTreeMap::from([
            ("Path".into(), r"C:\Windows\System32".into()),
            ("https_proxy".into(), String::new()),
            ("Agy_Session".into(), "stale".into()),
        ]);
        env_set_with_case(&mut env, "PATH", r"C:\Zeno;C:\Windows\System32".into(), true);
        assert!(!env.contains_key("Path") && env.get("PATH").map(String::as_str) == Some(r"C:\Zeno;C:\Windows\System32"));
        strip_env_with_case(&mut env, &["AGY_*"], true);
        assert!(!env.contains_key("Agy_Session"));

        let sys = platform::SystemProxy {
            http: Some("http://127.0.0.1:7897".into()),
            https: Some("http://127.0.0.1:7897".into()),
            no_proxy: vec![".corp.local".into()],
        };
        apply_proxy_env(&mut env, "", Some(&sys), "localhost,127.0.0.1", &|_| true, true);
        assert!(!env.contains_key("https_proxy"), "empty lowercase key must not remain to clobber HTTPS_PROXY");
        assert_eq!(env.get("HTTP_PROXY").map(String::as_str), Some("http://127.0.0.1:7897"));
        assert_eq!(env.get("HTTPS_PROXY").map(String::as_str), Some("http://127.0.0.1:7897"));
        assert_eq!(env.get("NO_PROXY").map(String::as_str), Some("localhost,127.0.0.1,.corp.local"));

        // Explicit config http_proxy takes precedence over Windows system proxy.
        let mut env2 = BTreeMap::new();
        apply_proxy_env(&mut env2, "http://127.0.0.1:8080", Some(&sys), "localhost", &|_| true, true);
        assert_eq!(env2.get("HTTPS_PROXY").map(String::as_str), Some("http://127.0.0.1:8080"));

        // Existing non-empty mixed-case Https_Proxy in env wins over config and system proxy.
        let mut env3 = BTreeMap::from([("Https_Proxy".into(), "http://127.0.0.1:9999".into())]);
        apply_proxy_env(&mut env3, "http://127.0.0.1:8080", Some(&sys), "localhost", &|_| true, true);
        assert_eq!(env_get_with_case(&env3, "HTTPS_PROXY", true), Some("http://127.0.0.1:9999"));
        assert!(!env3.contains_key("HTTP_PROXY"));

        // ALL_PROXY propagates to HTTPS_PROXY for Go CLIs when HTTPS_PROXY is unset.
        let mut env4 = BTreeMap::from([("ALL_PROXY".into(), "socks5://127.0.0.1:7898".into())]);
        apply_proxy_env(&mut env4, "", Some(&sys), "localhost", &|_| true, true);
        assert_eq!(env4.get("HTTPS_PROXY").map(String::as_str), Some("socks5://127.0.0.1:7898"));
    }
}
