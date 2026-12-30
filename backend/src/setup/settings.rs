//! `/api/settings/*` views and edits of `config/runtime.json`, plus the environment summary and the text export.
use crate::{
    base::{
        platform,
        runtime::{ProxySource, config, effective_proxy, locale, locale_info, reachable, set_key, valid_proxy_url},
        util::{self, Result, s},
    },
    data::todos::Todos,
};
use serde_json::{Value, json};
use std::{env, path::Path};

/// A logo as the console writes it down (`encodeLogo` in `web/src/logo/logoStyle.ts`); the phone reads it again itself.
fn is_logo(text: &str) -> bool {
    text.len() <= 400
        && (text.starts_with("z2-") || text.starts_with("z3-"))
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'z' | b'-'))
}

/// The owner's Zeno, for paired phones; its background is their theme colour too. `null` until one was saved.
pub fn appearance_json(root: &Path) -> Value {
    let logo = s(&config(root)["logo"]);
    json!({"ok": true, "logo": is_logo(&logo).then_some(logo)})
}
pub fn save_appearance(root: &Path, body: &Value) -> Result<crate::base::http::Http> {
    let logo = s(&body["logo"]);
    if !is_logo(&logo) { return Ok(crate::base::http::error_tr(root, 400, "invalid_logo", &[])); }
    set_key(root, "logo", &logo)?;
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

/// A proxy URL fit for display: `user:password@` stays out of the page.
fn without_credentials(url: &str) -> String {
    let Ok(mut u) = reqwest::Url::parse(url) else { return url.rsplit('@').next().unwrap_or_default().to_string(); };
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.as_str().trim_end_matches('/').to_string()
}

/// `GET /api/settings/runtime`: exposes user-editable keys of `config/runtime.json` with resolved offset / reachability hints.
pub fn runtime_settings_json(root: &Path) -> Value {
    let doc = config(root);
    let http_proxy = s(&doc["http_proxy"]).trim().to_string();
    let home_timezone = s(&doc["home_timezone"]).trim().to_string();
    let display_timezone = s(&doc["display_timezone"]).trim().to_string();
    let extra_path = extra_path_list(&doc);
    let now_ts = chrono::Utc::now().timestamp();
    let eff_home = crate::base::tz::home_offset(root, now_ts).to_string();
    let eff_disp = crate::base::tz::display_offset(root, now_ts).to_string();
    let proxy_reachable = if http_proxy.is_empty() { None } else { Some(reachable(&http_proxy)) };
    let system = platform::refresh_system_proxy();
    let proxy = effective_proxy(root, system.as_ref()).map(|(source, raw)| {
        let url = if raw.contains("://") { raw } else { format!("http://{raw}") };
        let source = match source { ProxySource::Env => "env", ProxySource::Config => "config", ProxySource::System => "system" };
        json!({"source": source, "url": without_credentials(&url), "reachable": reachable(&url)})
    });
    let system_proxy = system.and_then(|sp| sp.https.or(sp.http)).map(|url| without_credentials(&url));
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
            "proxy": proxy,
            "proxy_reachable": proxy_reachable,
            "system_proxy": system_proxy,
        }
    })
}

/// `PUT/POST /api/settings/runtime`: validates and atomically persists proxy, timezone, and `extra_path` into `config/runtime.json`.
pub fn save_runtime_settings(root: &Path, body: &Value) -> Result<crate::base::http::Http> {
    let raw = if body["config"].is_object() { &body["config"] } else { body };
    if !raw.is_object() { return Ok(crate::base::http::error_tr(root, 400, "runtime_object", &[])); }
    let now_ts = chrono::Utc::now().timestamp();

    let next_proxy = match raw.get("http_proxy") {
        Some(v) => {
            let Some(text) = v.as_str() else { return Ok(crate::base::http::error_tr(root, 400, "invalid_http_proxy", &[("value", &v.to_string())])); };
            let t = text.trim();
            if !valid_proxy_url(t) { return Ok(crate::base::http::error_tr(root, 400, "invalid_http_proxy", &[("value", t)])); }
            Some(t.to_string())
        }
        None => None,
    };

    let parse_tz_field = |key: &str| -> std::result::Result<Option<String>, crate::base::http::Http> {
        match raw.get(key) {
            Some(v) => {
                let Some(text) = v.as_str() else { return Err(crate::base::http::error_tr(root, 400, "invalid_timezone", &[("value", &v.to_string())])); };
                let t = text.trim();
                if !t.is_empty() && crate::base::tz::parse_offset(t, now_ts).is_none() {
                    return Err(crate::base::http::error_tr(root, 400, "invalid_timezone", &[("value", t)]));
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
            let Some(arr) = v.as_array() else { return Ok(crate::base::http::error_tr(root, 400, "invalid_extra_path", &[])); };
            if arr.len() > 32 { return Ok(crate::base::http::error_tr(root, 400, "invalid_extra_path", &[])); }
            let mut cleaned = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(str_val) = item.as_str() else { return Ok(crate::base::http::error_tr(root, 400, "invalid_extra_path", &[])); };
                let t = str_val.trim();
                if t.is_empty() { continue; }
                if t.chars().any(char::is_control) { return Ok(crate::base::http::error_tr(root, 400, "invalid_extra_path", &[])); }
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
            Ok(_) => return Ok(crate::base::http::error_tr(root, 422, "runtime_config_malformed", &[("error", "root is not an object")])),
            Err(e) => return Ok(crate::base::http::error_tr(root, 422, "runtime_config_malformed", &[("error", &e.to_string())])),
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
    let (domains_count, todos_open, todos_done) = match crate::base::perf_cache::domains(root) {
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
        "platform": env::consts::OS,
        "arch": env::consts::ARCH,
        "data_root": root.display().to_string(),
        "demo": crate::knowledge::demo::is_demo(root),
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
            let mem_md = util::read_text(&root.join(&crate::knowledge::memory::domain_memory_rels(&d.id)[0])).unwrap_or_default();
            if !mem_md.trim().is_empty() {
                domain_memory_docs.push(json!({"domain": d.id, "label": d.label, "markdown": mem_md}));
            }
        }
    }
    let mut global_memory = serde_json::Map::new();
    for key in ["soul", "memory", "decisions"] {
        let text = util::read_text(&root.join(crate::knowledge::memory::target_rel(root, key, "global")?)).unwrap_or_default();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn shown_proxy_urls_carry_no_credentials() {
        for (raw, shown) in [
            ("http://user:pass@127.0.0.1:7897", "http://127.0.0.1:7897"), ("socks5://u:p@[::1]:1080", "socks5://[::1]:1080"),
            ("http://127.0.0.1:7897", "http://127.0.0.1:7897"), ("http://u:p@bad host", "bad host"),
        ] { assert_eq!(without_credentials(raw), shown); }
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
}
