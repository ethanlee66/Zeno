//! Pages an agent shows inline in a conversation (`zeno_show_html`): option mockups, charts, diagrams.
//!
//! The MCP process stores each page under the session it runs for (`state/html_views/<session>/<epoch ms>-<id>.json`); the
//! console finds it from the tool call in that reply (same title, same moment), so it works for every engine, also the
//! ones that do not report tool results. The time is in the file name because a page can be megabytes: a lookup reads
//! only the pages of that moment. Pages are deleted with their conversation.
//!
//! Pages are untrusted: this module only hands them out as a JSON string. The console renders them in a sandboxed frame
//! with an opaque origin and no network (`web/src/components/html-view/htmlViewDocument.ts`).
use crate::{base::{http::Http, tool_args, util::{self, Result, s, sniff_mime}}, data::records::runner};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const DIR: &str = "state/html_views";
const MAX_HTML_BYTES: usize = 512 * 1024;
const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TITLE_CHARS: usize = 200;
const HEIGHT: (i64, i64, i64) = (80, 480, 2000);
/// Slack around a tool call when matching its page: call times are whole seconds, stamped by another process, and some
/// engines report a call only when it ends (duration 0).
const MATCH_SLACK_MS: i64 = 10_000;
/// Window for a call whose duration was not recorded.
const MATCH_OPEN_MS: i64 = 120_000;

#[derive(Serialize, Deserialize)]
struct HtmlView {
    id: String,
    title: String,
    height: i64,
    html: String,
}

fn session_dir(root: &Path, session: &str) -> Option<PathBuf> {
    let session = session.trim();
    // `:` is valid in a runner session id but not in a Windows directory name.
    runner::valid_session_id(session).then(|| root.join(DIR).join(session.replace(':', "_")))
}

/// Titles as a recorded tool call shows them (`tool_args`), so a title with something like `Key: …` in it still matches.
fn recorded_title(title: &str) -> String { tool_args::compact(title, MAX_TITLE_CHARS) }

/// `zeno_show_html`: stores the page for `session` and tells the agent what will not load.
pub fn show(root: &Path, session: &str, args: &Value) -> Value {
    match store(root, session, args) {
        Ok((id, blocked)) => {
            let mut out = json!({"ok": true, "id": id, "note": "The owner now sees this page in the conversation. Do not repeat its content in your reply."});
            if !blocked.is_empty() {
                out["warning"] = json!(format!("Not loaded (put styles and scripts inline, and use existing local image files; nothing loads from the network): {}", blocked.join(", ")));
            }
            out
        }
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn store(root: &Path, session: &str, args: &Value) -> Result<(String, Vec<String>)> {
    let dir = session_dir(root, session).ok_or("this run has no conversation to show a page in")?;
    let title = util::clean(&s(&args["title"]));
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("title is required (at most {MAX_TITLE_CHARS} characters)"));
    }
    let (path, inline) = (s(&args["path"]), s(&args["html"]));
    let (source, base) = match (path.trim().is_empty(), inline.trim().is_empty()) {
        (false, true) => read_page(path.trim())?,
        (true, false) => (inline, None),
        _ => return Err("pass exactly one of path or html".into()),
    };
    if source.len() > MAX_HTML_BYTES {
        return Err(format!("the page is larger than {} KB; reference images as local files instead of embedding them", MAX_HTML_BYTES / 1024));
    }
    let (html, blocked) = embed_images(&source, base.as_deref())?;
    let mut raw = [0u8; 8];
    crate::base::platform::random_bytes(&mut raw)?;
    let id = format!("hv_{}", raw.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let (min, default, max) = HEIGHT;
    let height = args["height"].as_f64().map_or(default, |h| h as i64).clamp(min, max);
    let view = HtmlView { id: id.clone(), title, height, html };
    util::write_typed(&dir.join(format!("{}-{id}.json", Utc::now().timestamp_millis())), &view)?;
    Ok((id, blocked))
}

fn read_page(raw: &str) -> Result<(String, Option<PathBuf>)> {
    let path = PathBuf::from(raw);
    let is_html = path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "html" | "htm"));
    if !path.is_absolute() || !is_html {
        return Err("path must be the absolute path of an .html file".into());
    }
    let meta = fs::metadata(&path).map_err(|e| format!("cannot read {raw}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{raw} is not a file"));
    }
    if meta.len() > MAX_HTML_BYTES as u64 {
        return Err(format!("the page is larger than {} KB; reference images as local files instead of embedding them", MAX_HTML_BYTES / 1024));
    }
    let bytes = fs::read(&path).map_err(|e| format!("cannot read {raw}: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{raw} is not UTF-8"))?;
    Ok((text, path.parent().map(Path::to_path_buf)))
}

/// Image references: `src` / `poster` attributes and CSS `url(…)`.
const IMAGE_REF: &str = r#"(?i)\b(?:src|poster)\s*=\s*("[^"]*"|'[^']*')|\burl\(\s*("[^"]*"|'[^']*'|[^\s"')]+)"#;
/// References a page can never load: style sheets and responsive image sets.
const OTHER_REF: &str = r#"(?i)<link\b[^>]*\brel\s*=\s*["']?stylesheet\b[^>]*>|@import\s+["'][^"']+|\bsrcset\s*=\s*["'][^"']+"#;
const REF_TARGET: &str = r#"(?i)(?:\bhref\s*=\s*["']?|@import\s+["']|\bsrcset\s*=\s*["']\s*)([^\s"'>,]+)"#;
const MAX_REPORTED: usize = 5;

/// Embeds local images as data URIs; returns what the page still points to and cannot load.
fn embed_images(html: &str, base: Option<&Path>) -> Result<(String, Vec<String>)> {
    let mut loaded: HashMap<String, Option<String>> = HashMap::new();
    let mut blocked: Vec<String> = vec![];
    let mut report = |target: &str| {
        let shown = util::clip(target, 120);
        if blocked.len() < MAX_REPORTED && !blocked.contains(&shown) { blocked.push(shown); }
    };
    let mut out = String::with_capacity(html.len());
    let mut copied = 0;
    for found in util::rx(IMAGE_REF).captures_iter(html).flatten() {
        let Some(value) = found.get(1).or_else(|| found.get(2)) else { continue };
        let target = value.as_str().trim_matches(['"', '\'']).trim();
        if is_embedded_or_computed(target) { continue; }
        let Some(uri) = loaded.entry(target.into()).or_insert_with(|| local_image(target, base)) else {
            report(target);
            continue;
        };
        // The value may sit inside an attribute (`style="…url(a.png)"`), so its own quotes stay as they are.
        let quote = value.as_str().get(..1).filter(|q| matches!(*q, "\"" | "'")).unwrap_or("");
        out.push_str(&html[copied..value.start()]);
        out.push_str(&format!("{quote}{uri}{quote}"));
        copied = value.end();
        if out.len() > MAX_PAGE_BYTES {
            return Err(format!("the page with its images is larger than {} MB; use smaller images", MAX_PAGE_BYTES / 1024 / 1024));
        }
    }
    out.push_str(&html[copied..]);
    for found in util::rx(OTHER_REF).find_iter(html).flatten() {
        let target = util::rx(REF_TARGET).captures(found.as_str()).ok().flatten().map_or(String::new(), |c| c[1].to_string());
        if !is_embedded_or_computed(&target) { report(&target); }
    }
    Ok((out, blocked))
}

/// Nothing to load: embedded data, an anchor inside the page, or a value a script fills in.
fn is_embedded_or_computed(target: &str) -> bool {
    let lower = target.get(..5).unwrap_or(target).to_ascii_lowercase();
    target.is_empty() || target.starts_with('#') || lower == "data:" || lower == "blob:" || ["${", "{{", "&quot;"].iter().any(|m| target.contains(m))
}

fn local_image(target: &str, base: Option<&Path>) -> Option<String> {
    let raw = target.strip_prefix("file://").unwrap_or(target);
    if raw.len() > 1024 || raw.starts_with("//") || raw.contains("://") {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(raw).decode_utf8().ok()?;
    let path = PathBuf::from(decoded.as_ref());
    let path = if path.is_absolute() { path } else { base?.join(path) };
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES { return None; }
    let bytes = fs::read(&path).ok()?;
    let is_svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) && std::str::from_utf8(&bytes).is_ok_and(|t| t.contains("<svg"));
    let mime = if is_svg { "image/svg+xml" } else { sniff_mime(&bytes).filter(|m| m.starts_with("image/"))? };
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// `GET /api/html_view?session&title&at&duration_ms`: the page a tool call stored, or `page: null`. `at` is the call's recorded time
/// (its start, or its end when only that was seen); the closest page with the same title in that window wins.
pub fn find_api(root: &Path, session: &str, title: &str, at: &str, duration_ms: Option<i64>) -> Result<Http> {
    let title = recorded_title(title);
    let at = DateTime::parse_from_rfc3339(at.trim()).ok().map(|t| t.timestamp_millis());
    let window = duration_ms.map_or(MATCH_OPEN_MS, |d| d.max(0).saturating_add(MATCH_SLACK_MS));
    let created = |path: &Path| path.file_name()?.to_str()?.split_once('-')?.0.parse::<i64>().ok();
    let mut candidates: Vec<(i64, PathBuf)> = session_dir(root, session)
        .and_then(|dir| fs::read_dir(dir).ok())
        .into_iter().flatten().flatten()
        .filter_map(|e| Some((created(&e.path())?, e.path())))
        .filter(|(created, _)| at.is_none_or(|t| (created - t).abs() <= window))
        .collect();
    // Without a time, the latest page wins.
    candidates.sort_by_key(|(created, _)| (at.map_or(0, |t| (created - t).abs()), std::cmp::Reverse(*created)));
    let page = candidates.iter()
        .filter_map(|(_, path)| util::read_typed::<HtmlView>(path).ok().flatten())
        .find(|v| recorded_title(&v.title) == title);
    Ok((200, json!({"ok": true, "page": page})))
}

pub fn delete_session(root: &Path, session: &str) {
    if let Some(dir) = session_dir(root, session) { let _ = fs::remove_dir_all(dir); }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";

    fn shown(root: &Path, args: Value) -> Value { show(root, "ses_1", &args) }

    #[test]
    fn a_page_is_found_by_its_call_and_only_in_its_session() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        let out = shown(r, json!({"title": " Three  options ", "html": "<b>A</b>", "height": 9000}));
        assert_eq!(out["ok"], true, "{out}");
        let now = Utc::now().to_rfc3339();
        let find = |ses: &str, title: &str, at: &str, dur: Option<i64>| find_api(r, ses, title, at, dur).unwrap().1["page"].clone();
        let doc = find("ses_1", "Three options", &now, Some(10));
        assert_eq!((&doc["html"], &doc["height"], &doc["id"]), (&json!("<b>A</b>"), &json!(2000), &out["id"]));
        let earlier = (Utc::now() - chrono::Duration::seconds(30)).to_rfc3339();
        assert_eq!(find("ses_1", "Three options", &earlier, None), doc, "no duration: wide window");
        assert_eq!(find("ses_1", "Three options", &earlier, Some(100)), Value::Null, "a failed call does not borrow its retry's page");
        assert_eq!(find("ses_2", "Three options", &now, None), Value::Null);
        assert_eq!(find("ses_1", "Other", &now, None), Value::Null);
        assert_eq!(find("../ses_1", "Three options", &now, None), Value::Null);
        delete_session(r, "ses_1");
        assert_eq!(find("ses_1", "Three options", &now, None), Value::Null);
    }

    #[test]
    fn local_images_are_embedded_and_remote_ones_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        fs::write(r.join("a b.png"), PNG).unwrap();
        fs::write(r.join("notes.txt"), "secret").unwrap();
        let abs = r.join("a b.png");
        let html = format!("<img src=\"a%20b.png\"><img src='{}'><i style=\"background:url(a%20b.png)\"></i><img src=\"notes.txt\"><img src=\"https://x.test/i.png\">", abs.display());
        fs::write(r.join("p.html"), &html).unwrap();
        let out = shown(r, json!({"title": "t", "path": r.join("p.html")}));
        assert!(s(&out["warning"]).contains("https://x.test/i.png"), "{out}");
        let doc = find_api(r, "ses_1", "t", "", None).unwrap().1;
        let page = s(&doc["page"]["html"]);
        assert_eq!(page.matches("data:image/png;base64,").count(), 3, "{page}");
        assert!(page.contains("src=\"notes.txt\"") && page.contains("src=\"https://x.test/i.png\""), "{page}");
    }

    #[test]
    fn the_agent_hears_about_everything_that_will_not_load() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
        let embed = |html: &str| embed_images(html, Some(tmp.path())).unwrap();
        for (html, missing) in [
            ("<link href='https://c.test/a.css' rel=\"stylesheet\">", "https://c.test/a.css"),
            ("<style>@import \"https://c.test/b.css\";</style>", "https://c.test/b.css"),
            ("<style>@import url(https://c.test/c.css);</style>", "https://c.test/c.css"),
            ("<img srcset=\"https://c.test/1.png 1x, https://c.test/2.png 2x\">", "https://c.test/1.png"),
            ("<img src=\"gone.png\">", "gone.png"),
            ("<script src='./app.js'></script>", "./app.js"),
        ] {
            assert_eq!(embed(html), (html.to_string(), vec![missing.to_string()]), "{html}");
        }
        for fine in ["<link rel=\"icon\" href=\"x.ico\">", "<i style=\"fill:url(#g)\">", "<img src=\"data:image/gif;base64,AA\">", "`<img src=\"${u}\">`", "<a href=\"https://c.test\">x</a>"] {
            assert_eq!(embed(fine), (fine.to_string(), vec![]), "{fine}");
        }
        let (svg, missing) = embed("<img src='a.svg'>");
        assert!(svg.starts_with("<img src='data:image/svg+xml;base64,") && svg.ends_with("'>") && missing.is_empty(), "{svg}");
        let (style, _) = embed("<i style=\"background:url(a.svg)\">");
        assert_eq!((style.matches('"').count(), style.ends_with(")\">")), (2, true), "{style}");
    }

    #[test]
    fn a_repeated_image_counts_towards_the_page_size() {
        let tmp = tempfile::tempdir().unwrap();
        let mut big = PNG.to_vec();
        big.resize(4 * 1024 * 1024, 0);
        fs::write(tmp.path().join("a.png"), big).unwrap();
        assert!(embed_images(&"<img src=\"a.png\">".repeat(2), Some(tmp.path())).is_ok());
        assert!(embed_images(&"<img src=\"a.png\">".repeat(500), Some(tmp.path())).unwrap_err().contains("16 MB"));
    }

    #[test]
    fn a_title_that_the_call_record_redacts_still_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        shown(r, json!({"title": "Palette Key: warm or cold", "html": "<b>A</b>"}));
        let recorded = recorded_title("Palette Key: warm or cold");
        assert!(recorded.contains("<redacted>"), "{recorded}");
        for title in [recorded.as_str(), "Palette Key: warm or cold"] {
            assert_eq!(find_api(r, "ses_1", title, "", None).unwrap().1["page"]["html"], "<b>A</b>", "{title}");
        }
        assert_eq!(find_api(r, "ses_1", "Palette", "", None).unwrap().1["page"], Value::Null);
    }

    #[test]
    fn unusable_input_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        fs::write(r.join("key.pem"), "k").unwrap();
        for args in [
            json!({"html": "<b>x</b>"}), json!({"title": "t"}), json!({"title": "t", "html": "x", "path": r.join("p.html")}),
            json!({"title": "t", "path": "p.html"}), json!({"title": "t", "path": r.join("key.pem")}), json!({"title": "t", "path": r.join("gone.html")}),
            json!({"title": "t", "html": "x".repeat(MAX_HTML_BYTES + 1)}),
        ] {
            assert_eq!(shown(r, args.clone())["ok"], false, "{args}");
        }
        assert_eq!(show(r, "", &json!({"title": "t", "html": "x"}))["ok"], false);
        assert!(!r.join(DIR).exists());
    }

    #[test]
    fn the_tool_needs_a_conversation_and_stores_the_page_there() {
        use crate::{data::{api_context::Api, mcp_binding::{McpActor, McpBinding, PERM_TODO_ADE}}, tools::mcp};
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work", "label": "Work", "is_default": true}]));
        let mut api = Api::new(root.path());
        let rpc = |api: &mut Api, method: &str, params: Value| mcp::handle(api, &json!({"id": 1, "method": method, "params": params})).unwrap()["result"].clone();
        let listed = |api: &mut Api| rpc(api, "tools/list", json!({}))["tools"].as_array().unwrap().iter().any(|t| t["name"] == "zeno_show_html");
        let shows = |api: &mut Api| rpc(api, "tools/call", json!({"name": "zeno_show_html", "arguments": {"title": "Options", "html": "<b>A</b>"}}))["isError"] == false;
        assert_eq!((listed(&mut api), shows(&mut api)), (false, false), "an unbound client has no conversation");
        api.mcp_actor.triage_event = "e1".into();
        assert_eq!((listed(&mut api), shows(&mut api)), (false, false), "background triage has none either");
        api.mcp_actor = McpActor::default();
        api.mcp_binding = McpBinding::explicit("work", PERM_TODO_ADE).with_session(Some("rs-agy-1"), Some("p_1"));
        assert_eq!((listed(&mut api), shows(&mut api)), (true, true));
        api.mcp_binding = McpBinding::default();
        api.mcp_actor = McpActor { session: "s_chat01".into(), chat_env: true, ..Default::default() };
        assert_eq!((listed(&mut api), shows(&mut api)), (true, true));
        let pages = |session: &str| fs::read_dir(session_dir(root.path(), session).unwrap()).unwrap().count();
        assert_eq!((pages("rs-agy-1"), pages("s_chat01")), (1, 1));
    }
}
