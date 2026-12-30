//! The languages Zeno speaks and which of them a data root uses.
use crate::base::{runtime_config::{config, set_key}, util::Result};
use std::{
    collections::BTreeMap, io::Read, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Locale { ZhCn, En }

impl Locale {
    /// Accepts BCP-47 / POSIX spellings (`zh-CN`, `zh_CN.UTF-8`, `zh-Hans`, `en`, `en_US` …).
    pub fn parse(raw: &str) -> Option<Self> {
        let v = raw.trim().to_ascii_lowercase();
        if v == "zh" || v.starts_with("zh-") || v.starts_with("zh_") || v.starts_with("zh.") { Some(Self::ZhCn) }
        else if v == "en" || v.starts_with("en-") || v.starts_with("en_") || v.starts_with("en.") { Some(Self::En) }
        else { None }
    }
    pub fn as_str(self) -> &'static str { match self { Self::ZhCn => "zh-CN", Self::En => "en" } }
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
fn system_locale() -> Option<String> { crate::base::platform::system_locale() }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::util::{self, s};

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn locale_parse_accepts_common_spellings() {
        for raw in ["zh-CN", "zh_CN.UTF-8", "zh-Hans", "ZH", "zh_TW"] { assert_eq!(Locale::parse(raw), Some(Locale::ZhCn), "{raw}"); }
        for raw in ["en", "en-US", "en_GB.UTF-8"] { assert_eq!(Locale::parse(raw), Some(Locale::En), "{raw}"); }
        for raw in ["", "fr", "C", "english"] { assert_eq!(Locale::parse(raw), None, "{raw}"); }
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
        write(r, "todos/personal.md", "# 个人 待办\n\n> 仅存放\n\n## 🔴 待处理\n- [ ] `P1` Buy milk\n");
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
}
