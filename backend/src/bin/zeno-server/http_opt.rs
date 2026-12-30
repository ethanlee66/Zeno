//! Console HTTP optimizations: response gzip compression, in-memory static asset cache,
//! and file-stamp-validated `/api/overview` + `/api/overview/status` response + ETag cache.
use super::App;
use axum::{
    body::{Body, Bytes, HttpBody, to_bytes},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use flate2::{Compression, write::GzEncoder};
use std::{
    collections::HashMap,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use zeno::{base::{perf_cache::FileStamp, util}, data::api_context::Api, setup::overview::{self, Part}};

const GZIP_MIN_BYTES: usize = 512;
const GZIP_MAX_BYTES: usize = 16 * 1024 * 1024;
const OVERVIEW_MAX_AGE: Duration = Duration::from_secs(2);
const STATIC_CACHE_MAX_ENTRIES: usize = 256;

#[derive(Clone)]
pub struct HttpOpt {
    static_cache: Arc<Mutex<HashMap<PathBuf, CachedAsset>>>,
    /// One entry per [`Part`].
    overview_cache: Arc<Mutex<[Option<CachedOverview>; 2]>>,
    overview_gen: Arc<AtomicU64>,
}

impl Default for HttpOpt {
    fn default() -> Self {
        Self {
            static_cache: Arc::new(Mutex::new(HashMap::new())),
            overview_cache: Arc::new(Mutex::new([None, None])),
            overview_gen: Arc::new(AtomicU64::new(1)),
        }
    }
}

struct CachedAsset {
    len: u64,
    modified: Option<SystemTime>,
    ct: String,
    cache_control: Option<&'static str>,
    etag: String,
    raw: Bytes,
    gzip: Option<Bytes>,
}

struct CachedOverview {
    stamps: Vec<(PathBuf, Option<FileStamp>)>,
    built_at: Instant,
    gen_id: u64,
    etag: String,
    raw: Bytes,
    gzip: Option<Bytes>,
}

impl HttpOpt {
    /// Bumps the mutation generation so any subsequent `/api/overview` rebuilds immediately.
    pub fn invalidate_overview(&self) {
        self.overview_gen.fetch_add(1, Ordering::Release);
    }
}

pub fn accepts_gzip(headers: &HeaderMap) -> bool {
    let (mut explicit, mut wildcard) = (None, None);
    for raw in headers.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()) {
        for item in raw.split(',') {
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or("").trim();
            if coding.is_empty() { continue; }
            let q = parts.find_map(|p| {
                let (k, v) = p.split_once('=')?;
                k.trim().eq_ignore_ascii_case("q").then(|| v.trim().parse::<f32>().ok())?
            }).unwrap_or(1.0);
            if coding.eq_ignore_ascii_case("gzip") { explicit = Some(q > 0.0); }
            else if coding == "*" { wildcard = Some(q > 0.0); }
        }
    }
    explicit.or(wildcard).unwrap_or(false)
}

fn norm_etag(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix("W/").unwrap_or(t)
}

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    let target = norm_etag(etag);
    headers.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok()).any(|raw| {
        raw.split(',').any(|part| {
            let p = part.trim();
            p == "*" || norm_etag(p) == target
        })
    })
}

fn gzip_bytes(raw: &[u8]) -> Option<Bytes> {
    if !(GZIP_MIN_BYTES..=GZIP_MAX_BYTES).contains(&raw.len()) { return None; }
    let mut encoder = GzEncoder::new(Vec::with_capacity(raw.len() / 3), Compression::fast());
    encoder.write_all(raw).ok()?;
    let compressed = encoder.finish().ok()?;
    (compressed.len() < raw.len()).then(|| Bytes::from(compressed))
}

fn is_compressible_ct(ct: &str) -> bool {
    let mime = ct.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("application/json")
        || mime.eq_ignore_ascii_case("application/javascript")
        || mime.eq_ignore_ascii_case("text/javascript")
        || mime.eq_ignore_ascii_case("image/svg+xml")
        || (mime.len() >= 5 && mime[..5].eq_ignore_ascii_case("text/") && !mime.eq_ignore_ascii_case("text/event-stream"))
}

/// Gives a JSON answer an ETag, and answers `304` without the body when the client already has the same one. An answer
/// that comes with its own ETag, or whose size is not known, passes through.
pub async fn unchanged_or_whole(response: Response, req_headers: &HeaderMap) -> Response {
    let is_json = response.headers().get(header::CONTENT_TYPE).is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if response.status() != StatusCode::OK || !is_json || response.headers().contains_key(header::ETAG)
        || response.body().size_hint().exact().is_none_or(|n| n > GZIP_MAX_BYTES as u64)
    {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, GZIP_MAX_BYTES).await else { return super::error(500, "response failed"); };
    let etag = format!("W/\"{}\"", util::sha(&bytes, 32));
    parts.headers.insert(header::ETAG, HeaderValue::from_str(&etag).expect("hex digest"));
    if !etag_matches(req_headers, &etag) { return Response::from_parts(parts, Body::from(bytes)); }
    parts.status = StatusCode::NOT_MODIFIED;
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::CONTENT_TYPE);
    Response::from_parts(parts, Body::empty())
}

pub async fn maybe_gzip(response: Response, want_gzip: bool) -> Response {
    if !want_gzip { return response; }
    let status = response.status();
    if matches!(status, StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED)
        || response.headers().contains_key(header::CONTENT_ENCODING)
        || response.headers().contains_key(header::CONTENT_DISPOSITION)
        || !response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(is_compressible_ct)
    {
        return response;
    }
    // Too small, too large or of unknown length: sent as it is, never read here.
    if response.body().size_hint().exact().is_none_or(|n| !(GZIP_MIN_BYTES as u64..=GZIP_MAX_BYTES as u64).contains(&n)) { return response; }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, GZIP_MAX_BYTES).await else { return super::error(500, "response failed"); };
    if let Some(compressed) = gzip_bytes(&bytes) {
        parts.headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(compressed.len()));
        ensure_vary_accept_encoding(&mut parts.headers);
        return Response::from_parts(parts, Body::from(compressed));
    }
    Response::from_parts(parts, Body::from(bytes))
}

fn ensure_vary_accept_encoding(headers: &mut HeaderMap) {
    let has = headers.get_all(header::VARY).iter().filter_map(|v| v.to_str().ok())
        .any(|v| v.split(',').any(|p| p.trim().eq_ignore_ascii_case("accept-encoding")));
    if !has { headers.append(header::VARY, HeaderValue::from_static("Accept-Encoding")); }
}

fn build_overview_response(etag: &str, raw: &Bytes, gzip: Option<&Bytes>, req_headers: &HeaderMap) -> Response {
    if etag_matches(req_headers, etag) {
        let mut r = Response::builder().status(StatusCode::NOT_MODIFIED)
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::ETAG, etag)
            .body(Body::empty()).unwrap();
        ensure_vary_accept_encoding(r.headers_mut());
        return r;
    }
    let use_gz = accepts_gzip(req_headers) && gzip.is_some();
    let body = if use_gz { gzip.unwrap().clone() } else { raw.clone() };
    let mut b = Response::builder().status(200)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ETAG, etag)
        .header(header::CONTENT_LENGTH, body.len());
    if use_gz { b = b.header(header::CONTENT_ENCODING, "gzip"); }
    let mut r = b.body(Body::from(body)).unwrap();
    ensure_vary_accept_encoding(r.headers_mut());
    r
}

/// Serves one part of the overview using file-stamp-validated caching and weak ETag (`304 Not Modified`).
pub async fn serve_overview(app: &App, req_headers: &HeaderMap, part: Part) -> Response {
    let headers = req_headers.clone();
    let opt = app.http_opt.clone();
    let api: Api = app.api.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<(String, Bytes, Option<Bytes>), String> {
        let gen_before = opt.overview_gen.load(Ordering::Acquire);
        let stamps_before = overview::watched_stamps(&api.root, part);
        {
            let guard = opt.overview_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard[part as usize].as_ref()
                && cached.gen_id == gen_before
                && cached.built_at.elapsed() < OVERVIEW_MAX_AGE
                && cached.stamps == stamps_before
            {
                return Ok((cached.etag.clone(), cached.raw.clone(), cached.gzip.clone()));
            }
        }
        let raw = Bytes::from(serde_json::to_vec(&overview::build(&api, part)?).map_err(|e| e.to_string())?);
        let etag = format!("W/\"ov-{}\"", util::sha(&raw, 16));
        let gzip = gzip_bytes(&raw);
        let gen_after = opt.overview_gen.load(Ordering::Acquire);
        if gen_after == gen_before && overview::watched_stamps(&api.root, part) == stamps_before {
            let mut guard = opt.overview_cache.lock().unwrap_or_else(|e| e.into_inner());
            guard[part as usize] = Some(CachedOverview {
                stamps: stamps_before,
                built_at: Instant::now(),
                gen_id: gen_before,
                etag: etag.clone(),
                raw: raw.clone(),
                gzip: gzip.clone(),
            });
        }
        Ok((etag, raw, gzip))
    }).await;
    match res {
        Ok(Ok((etag, raw, gzip))) => build_overview_response(&etag, &raw, gzip.as_ref(), &headers),
        Ok(Err(err)) => super::error(500, &err),
        Err(_) => super::error(500, "native API operation failed; check state before retrying"),
    }
}

pub async fn static_file(app: &App, path: &str, req_headers: &HeaderMap) -> Response {
    let Ok(path) = percent_encoding::percent_decode_str(path).decode_utf8() else { return super::error(400, "invalid path encoding"); };
    let rel = match path.trim_start_matches('/') { "" => "index.html", r => r };
    if PathBuf::from(rel).components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return super::error(403, "forbidden");
    }
    let Ok(base) = tokio::fs::canonicalize(&app.web).await else {
        return super::error(503, "web/dist not built yet. Run: cd web && pnpm install && pnpm build");
    };
    let candidate = base.join(rel);
    let target = match tokio::fs::canonicalize(&candidate).await {
        Ok(t) if !t.starts_with(&base) => return super::error(403, "forbidden"),
        Ok(t) if t.is_file() => t,
        _ => {
            let ext = candidate.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            // Another page of the build is a file, not a place inside the console.
            if rel.starts_with("assets/") || (ext == "html" && rel != "index.html") || ["js", "mjs", "css", "map", "json", "png", "jpg", "jpeg", "gif", "svg", "ico", "webp", "woff", "woff2", "ttf"].contains(&ext.as_str()) {
                return super::json_response(404, serde_json::json!({"ok": false, "code": "not_found", "error": format!("asset not found: /{rel}")}));
            }
            match tokio::fs::canonicalize(base.join("index.html")).await {
                Ok(idx) if idx.starts_with(&base) => idx,
                Ok(_) => return super::error(403, "forbidden"),
                Err(_) => return super::error(503, "web index unavailable"),
            }
        }
    };
    let Ok(meta) = tokio::fs::metadata(&target).await else { return super::error(503, "asset unavailable"); };
    let (len, modified) = (meta.len(), meta.modified().ok());
    let want_gz = accepts_gzip(req_headers);

    if let Some(resp) = serve_cached_asset(&app.http_opt, &target, len, modified, req_headers, want_gz) {
        return resp;
    }

    let Ok(bytes) = tokio::fs::read(&target).await else { return super::error(503, "asset unavailable"); };
    let raw = Bytes::from(bytes);
    let mime = mime_guess::from_path(&target).first_or_octet_stream();
    let ct = if mime.type_() == "text" { format!("{mime}; charset=utf-8") } else { mime.to_string() };
    // Pages name the hashed assets of their build.
    let cache_control = if target.extension().is_some_and(|e| e.eq_ignore_ascii_case("html")) { Some("no-cache") }
        else if rel.starts_with("assets/") { Some("public, max-age=31536000, immutable") } else { None };
    let etag = format!("\"a-{}\"", util::sha(&raw, 16));
    let gzip = if is_compressible_ct(&ct) { gzip_bytes(&raw) } else { None };

    let resp = build_asset_response(&ct, cache_control, &etag, &raw, gzip.as_ref(), req_headers, want_gz);
    if let Ok(mut cache) = app.http_opt.static_cache.lock() {
        if cache.len() >= STATIC_CACHE_MAX_ENTRIES { cache.clear(); }
        cache.insert(target, CachedAsset { len, modified, ct, cache_control, etag, raw, gzip });
    }
    resp
}

fn serve_cached_asset(
    opt: &HttpOpt, target: &Path, len: u64, modified: Option<SystemTime>, req_headers: &HeaderMap, want_gz: bool,
) -> Option<Response> {
    let cache = opt.static_cache.lock().ok()?;
    let entry = cache.get(target)?;
    if entry.len != len || entry.modified != modified { return None; }
    Some(build_asset_response(&entry.ct, entry.cache_control, &entry.etag, &entry.raw, entry.gzip.as_ref(), req_headers, want_gz))
}

fn build_asset_response(
    ct: &str, cache_control: Option<&'static str>, etag: &str, raw: &Bytes, gzip: Option<&Bytes>, req_headers: &HeaderMap, want_gz: bool,
) -> Response {
    if etag_matches(req_headers, etag) {
        let mut b = Response::builder().status(StatusCode::NOT_MODIFIED).header(header::ETAG, etag);
        if let Some(cc) = cache_control { b = b.header(header::CACHE_CONTROL, cc); }
        let mut r = b.body(Body::empty()).unwrap();
        ensure_vary_accept_encoding(r.headers_mut());
        return r;
    }
    let use_gz = want_gz && gzip.is_some();
    let body = if use_gz { gzip.unwrap().clone() } else { raw.clone() };
    let mut b = Response::builder().status(200)
        .header(header::CONTENT_TYPE, ct)
        .header(header::ETAG, etag)
        .header(header::CONTENT_LENGTH, body.len());
    if let Some(cc) = cache_control { b = b.header(header::CACHE_CONTROL, cc); }
    if use_gz { b = b.header(header::CONTENT_ENCODING, "gzip"); }
    let mut r = b.body(Body::from(body)).unwrap();
    ensure_vary_accept_encoding(r.headers_mut());
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn headers(name: header::HeaderName, value: &str) -> HeaderMap { HeaderMap::from_iter([(name, HeaderValue::from_str(value).unwrap())]) }
    fn json(body: Body) -> Response { Response::builder().header(header::CONTENT_TYPE, "application/json").body(body).unwrap() }
    async fn body(r: Response) -> Bytes { to_bytes(r.into_body(), usize::MAX).await.unwrap() }

    #[test]
    fn gzip_is_used_only_when_asked_for() {
        for (value, want) in [("gzip", true), ("br, GZIP;q=0.5", true), ("*", true), ("gzip;q=0, *", false), ("br", false), ("", false)] {
            assert_eq!(accepts_gzip(&headers(header::ACCEPT_ENCODING, value)), want, "{value:?}");
        }
    }

    #[tokio::test]
    async fn responses_out_of_the_size_range_are_sent_as_they_are() {
        let text = "a".repeat(4096);
        let packed = maybe_gzip(json(Body::from(text.clone())), true).await;
        assert_eq!(packed.headers()[header::CONTENT_ENCODING], "gzip");
        let mut out = String::new();
        flate2::read::GzDecoder::new(&body(packed).await[..]).read_to_string(&mut out).unwrap();
        assert_eq!(out, text);
        for size in [10, GZIP_MAX_BYTES + 1] {
            let r = maybe_gzip(json(Body::from(vec![b'a'; size])), true).await;
            assert!(r.status() == 200 && !r.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(body(r).await.len(), size);
        }
        assert!(!maybe_gzip(json(Body::from(text)), false).await.headers().contains_key(header::CONTENT_ENCODING));
    }

    #[tokio::test]
    async fn only_whole_json_answers_get_an_etag() {
        let none = HeaderMap::new();
        let first = unchanged_or_whole(json(Body::from("{\"a\":1}")), &none).await;
        let etag = first.headers()[header::ETAG].to_str().unwrap().to_string();
        assert_eq!((first.status().as_u16(), &body(first).await[..]), (200, &b"{\"a\":1}"[..]));
        let again = unchanged_or_whole(json(Body::from("{\"a\":1}")), &headers(header::IF_NONE_MATCH, &etag)).await;
        assert_eq!((again.status().as_u16(), again.headers()[header::ETAG].to_str().unwrap()), (304, etag.as_str()));
        assert!(body(again).await.is_empty());
        let changed = unchanged_or_whole(json(Body::from("{\"a\":2}")), &headers(header::IF_NONE_MATCH, &etag)).await;
        assert_eq!((changed.status().as_u16(), &body(changed).await[..]), (200, &b"{\"a\":2}"[..]));
        // A failure is never "unchanged", not even for a client that accepts anything.
        let mut failed = json(Body::from("{}"));
        *failed.status_mut() = StatusCode::NOT_FOUND;
        let failed = unchanged_or_whole(failed, &headers(header::IF_NONE_MATCH, "*")).await;
        assert!(failed.status() == 404 && !failed.headers().contains_key(header::ETAG));
        let picture = Response::builder().header(header::CONTENT_TYPE, "image/png").body(Body::from("x")).unwrap();
        assert!(!unchanged_or_whole(picture, &none).await.headers().contains_key(header::ETAG));
    }

    #[test]
    fn an_unchanged_overview_is_answered_without_a_body() {
        let (raw, etag) = (Bytes::from("{}"), "W/\"ov-1\"");
        for (seen, status) in [("W/\"ov-1\"", 304), ("\"x\", \"ov-1\"", 304), ("W/\"ov-2\"", 200)] {
            assert_eq!(build_overview_response(etag, &raw, None, &headers(header::IF_NONE_MATCH, seen)).status(), status, "{seen}");
        }
    }
}
