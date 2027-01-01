//! Shared local persistence and text helpers. Writes never bypass the caller's domain lock.
use fancy_regex::Regex;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, RwLock},
};

pub type Result<T> = std::result::Result<T, String>;

pub fn sha(data: impl AsRef<[u8]>, n: usize) -> String {
    format!("{:x}", Sha1::digest(data.as_ref()))[..n].into()
}
/// Windows `ERROR_SHARING_VIOLATION` (32) / `ERROR_LOCK_VIOLATION` (33): another process holds the file (e.g. an
/// `append_jsonl` writer's mandatory `LockFileEx` lock) for a moment, so the read is worth retrying.
fn transient_lock_error(e: &std::io::Error, windows: bool) -> bool { windows && matches!(e.raw_os_error(), Some(32 | 33)) }
pub fn read(path: &Path) -> Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        match fs::read(path) {
            Ok(b) => return Ok(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) if attempt < 5 && transient_lock_error(&e, cfg!(windows)) => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}
pub fn read_text(path: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&read(path)?).into_owned())
}
pub fn read_json(path: &Path) -> Value {
    read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(json!({}))
}
/// Missing file → `Ok(None)`; unreadable or malformed → `Err`, so callers never mistake corruption for "empty".
pub fn read_json_opt(path: &Path) -> Result<Option<Value>> {
    match fs::read(path) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| format!("{}: JSON 解析失败: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}
/// Unreadable → empty; callers that rewrite or publish derived state read via `read_text` + [`parse_jsonl`] instead.
pub fn jsonl(path: &Path) -> Vec<Value> {
    read_text(path).map(|text| parse_jsonl(&text)).unwrap_or_default()
}
/// The rows of a JSONL file whose text contains `needle` (an id): only those are parsed. An id JSON may write with an
/// escape is not looked for in the raw text; every row is parsed then.
pub fn jsonl_with(path: &Path, needle: &str) -> Vec<Value> {
    if !needle.bytes().all(|b| b.is_ascii_alphanumeric() || b"@_-.:".contains(&b)) { return jsonl(path); }
    let Ok(raw) = std::fs::read(path) else { return vec![] };
    String::from_utf8_lossy(&raw).lines().filter(|l| l.contains(needle)).filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(Value::is_object).collect()
}
pub fn parse_jsonl(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(Value::is_object)
        .collect()
}
/// Reads only the trailing `limit` valid JSON object lines from a JSONL file using reverse chunked seeking.
pub fn jsonl_tail(path: &Path, limit: usize) -> Vec<Value> {
    use std::io::{Seek, SeekFrom};
    if limit == 0 { return vec![]; }
    let Ok(mut file) = File::open(path) else { return vec![]; };
    let Ok(len) = file.seek(SeekFrom::End(0)) else { return vec![]; };
    if len == 0 { return vec![]; }
    if len <= 128 * 1024 {
        let mut buf = Vec::with_capacity(len as usize);
        if file.seek(SeekFrom::Start(0)).is_err() || file.read_to_end(&mut buf).is_err() { return vec![]; }
        let text = String::from_utf8_lossy(&buf);
        let mut out = Vec::with_capacity(limit.min(256));
        for line in text.lines().rev() {
            if line.trim().is_empty() { continue; }
            if let Ok(v) = serde_json::from_str::<Value>(line) && v.is_object() {
                out.push(v);
                if out.len() >= limit { break; }
            }
        }
        out.reverse();
        return out;
    }
    let mut window: u64 = (limit as u64).saturating_mul(512).clamp(64 * 1024, 512 * 1024);
    loop {
        let start = len.saturating_sub(window);
        if file.seek(SeekFrom::Start(start)).is_err() { return vec![]; }
        let mut buf = Vec::with_capacity((len - start) as usize);
        if file.read_to_end(&mut buf).is_err() { return vec![]; }
        let slice = if start > 0 {
            match buf.iter().position(|&b| b == b'\n') {
                Some(nl) => &buf[nl + 1..],
                None => &[][..],
            }
        } else {
            &buf[..]
        };
        let text = String::from_utf8_lossy(slice);
        let mut out = Vec::with_capacity(limit.min(512));
        for line in text.lines().rev() {
            if line.trim().is_empty() { continue; }
            if let Ok(v) = serde_json::from_str::<Value>(line) && v.is_object() {
                out.push(v);
                if out.len() >= limit { break; }
            }
        }
        if out.len() >= limit || start == 0 {
            out.reverse();
            return out;
        }
        window = window.saturating_mul(2);
    }
}
pub fn append_jsonl(path: &Path, rows: &[Value]) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let parent = path.parent().ok_or("missing parent")?;
    fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    // `.read(true)` is required on Windows: `.append(true)` alone only grants `FILE_APPEND_DATA`,
    // which causes `LockFileEx` (`fs2::lock_exclusive`) to fail with `ERROR_ACCESS_DENIED` (os error 5).
    let mut file = OpenOptions::new()
        .read(true)
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    fs2::FileExt::lock_exclusive(&file).map_err(|e| format!("lock {}: {e}", path.display()))?;
    for row in rows {
        writeln!(file, "{row}").map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    file.sync_all().map_err(|e| format!("sync {}: {e}", path.display()))
}
pub fn sha256(data: impl AsRef<[u8]>, len: usize) -> String {
    use sha2::Sha256;
    format!("{:x}", Sha256::digest(data.as_ref()))[..len].into()
}
/// RFC 4122 v4 layout for 32 hex digits.
pub fn uuid_v4(hex: &str) -> String {
    let mut hex: Vec<char> = hex.chars().take(32).collect();
    hex[12] = '4';
    hex[16] = ['8', '9', 'a', 'b'][hex[16].to_digit(16).unwrap_or(0) as usize % 4];
    let h: String = hex.into_iter().collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}
/// Preserve pre-migration derived IDs: Python's default JSON separators include spaces.
pub fn spaced_json(value: &Value, sort: bool) -> String {
    match value {
        Value::Array(a) => format!(
            "[{}]",
            a.iter()
                .map(|v| spaced_json(v, sort))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(o) => {
            let mut pairs: Vec<_> = o.iter().collect();
            if sort {
                pairs.sort_by_key(|(k, _)| *k);
            }
            format!(
                "{{{}}}",
                pairs
                    .into_iter()
                    .map(|(k, v)| format!("{}: {}", json!(k), spaced_json(v, sort)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        _ => value.to_string(),
    }
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("missing parent directory")?;
    fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    let mut file = tempfile::Builder::new()
        .prefix(".zeno-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|e| format!("create temp file in {}: {e}", parent.display()))?;
    file.write_all(bytes)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    crate::base::platform::copy_mode_or_default(path, file.as_file()).map_err(|e| format!("chmod {}: {e}", path.display()))?;
    persist_replace(file, path)?;
    crate::base::platform::sync_dir(parent).map_err(|e| format!("sync dir {}: {e}", parent.display()))
}
fn persist_replace(mut file: tempfile::NamedTempFile, path: &Path) -> Result<()> {
    let mut last_err = None;
    for attempt in 0..5 {
        match file.persist(path) {
            Ok(_) => return Ok(()),
            Err(e) if cfg!(windows) && attempt < 4 && e.error.kind() == std::io::ErrorKind::PermissionDenied => {
                // Clearing the read-only attribute is correct on Windows; the lint targets Unix world-writable perms.
                #[cfg(windows)]
                #[allow(clippy::permissions_set_readonly_false)]
                if let Ok(mut perms) = fs::metadata(path).map(|m| m.permissions())
                    && perms.readonly()
                {
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(path, perms);
                }
                file = e.file;
                last_err = Some(e.error.to_string());
                std::thread::sleep(std::time::Duration::from_millis(20 * (attempt as u64 + 1)));
            }
            Err(e) => return Err(format!("persist {}: {e}", path.display())),
        }
    }
    Err(format!("persist {}: {}", path.display(), last_err.unwrap_or_else(|| "persist failed".into())))
}
pub fn write_json(path: &Path, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    atomic_write(path, &bytes)
}
fn is_lock_contended(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::WouldBlock
        || err.raw_os_error().is_some_and(|code| Some(code) == fs2::lock_contended_error().raw_os_error())
}

pub struct Lock(File);
impl Lock {
    pub fn wait(path: &Path, seconds: f64) -> Result<Option<Self>> {
        use std::time::{Duration, Instant};
        let parent = path.parent().ok_or("missing lock parent")?;
        fs::create_dir_all(parent).map_err(|e| format!("create lock dir {}: {e}", parent.display()))?;
        // Open with read+write (not append-only): Windows `LockFileEx` rejects `FILE_APPEND_DATA`-only
        // handles with `ERROR_ACCESS_DENIED` (os error 5).
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|e| format!("open lock {}: {e}", path.display()))?;
        let timeout = Duration::try_from_secs_f64(seconds)
            .map_err(|_| format!("invalid lock wait: {seconds}"))?;
        let start = Instant::now();
        loop {
            match fs2::FileExt::try_lock_exclusive(&file) {
                Ok(()) => return Ok(Some(Self(file))),
                Err(e) if is_lock_contended(&e) => {}
                Err(e) => return Err(format!("lock {}: {e}", path.display())),
            }
            if start.elapsed() >= timeout {
                return Ok(None);
            }
            std::thread::sleep(
                Duration::from_millis(100).min(timeout.saturating_sub(start.elapsed())),
            );
        }
    }
    fn open_lock(root: &Path, name: &str) -> Result<File> {
        let dir = root.join("state/locks");
        fs::create_dir_all(&dir).map_err(|e| format!("create lock dir {}: {e}", dir.display()))?;
        let path = dir.join(name);
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| format!("open lock {}: {e}", path.display()))
    }
    pub fn acquire(root: &Path, name: &str) -> Result<Self> {
        let file = Self::open_lock(root, name)?;
        fs2::FileExt::lock_exclusive(&file).map_err(|e| format!("lock {name}: {e}"))?;
        Ok(Self(file))
    }
    /// Non-blocking variant: `None` when another holder (thread or live process) owns the lock.
    pub fn try_acquire(root: &Path, name: &str) -> Option<Self> {
        let file = Self::open_lock(root, name).ok()?;
        fs2::FileExt::try_lock_exclusive(&file).ok()?;
        Some(Self(file))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.0);
    }
}

static PATTERNS: LazyLock<RwLock<HashMap<&'static str, Arc<Regex>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
pub fn rx(pattern: &'static str) -> Arc<Regex> {
    if let Some(re) = PATTERNS.read().unwrap().get(pattern) {
        return Arc::clone(re);
    }
    PATTERNS
        .write()
        .unwrap()
        .entry(pattern)
        .or_insert_with(|| Arc::new(Regex::new(pattern).expect("internal regular expression")))
        .clone()
}
pub fn replace(pattern: &'static str, text: &str, replacement: &str) -> String {
    rx(pattern).replace_all(text, replacement).into_owned()
}
#[derive(Debug)]
pub struct Hit {
    pub start: usize,
    pub end: usize,
    pub groups: Vec<String>,
}
pub fn matches(pattern: &'static str, text: &str) -> Vec<Hit> {
    rx(pattern)
        .captures_iter(text)
        .filter_map(|c| c.ok())
        .map(|c| {
            let m = c.get(0).unwrap();
            Hit {
                start: m.start(),
                end: m.end(),
                groups: (0..c.len())
                    .map(|i| c.get(i).map_or("", |m| m.as_str()).into())
                    .collect(),
            }
        })
        .collect()
}
pub fn is_match(pattern: &'static str, text: &str) -> bool {
    rx(pattern).is_match(text).unwrap_or(false)
}
pub fn first(pattern: &'static str, text: &str) -> Option<Hit> {
    let c = rx(pattern).captures(text).ok()??;
    let m = c.get(0)?;
    Some(Hit {
        start: m.start(),
        end: m.end(),
        groups: (0..c.len())
            .map(|i| c.get(i).map_or("", |m| m.as_str()).into())
            .collect(),
    })
}
fn contains_ascii_ci(haystack: &str, needle_lower: &[u8]) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.len();
    if n == 0 || h.len() < n { return false; }
    h.windows(n).any(|w| w.iter().zip(needle_lower).all(|(&a, &b)| a.to_ascii_lowercase() == b))
}
static SECRET_PATTERNS: LazyLock<[(Regex, &'static str); 11]> = LazyLock::new(|| {
    let raw: [(&str, &str); 11] = [
        (r#"hooks/[^\s\"'<>?#]+"#, "hooks/<redacted>"),
        (r#"(://)[^\s/@:\"'<>]*:[^\s/\"'<>]+@"#, "$1<redacted>@"),
        (r#"(?i)(cookie\\*[\"']?\s*[=:]\s*\\*[\"']?)[A-Za-z0-9_.$-]+=(?:\"[^\s\",:]+\"|[^\s;\"'\\]*)(?:;\s*(?:expires=[^;\"'\\\r\n]*|[A-Za-z0-9_.$-]+(?:=(?:\"[^\s\",:]+\"|[^\s;\"'\\]*))?))*"#, "$1<redacted>"),
        (r"(?i)\b(bearer|token|basic)\s+[A-Za-z0-9._~+/=-]{8,}", "$1 <redacted>"),
        (r#"(?i)(authorization\\*[\"']?\s*[=:]\s*\\*[\"']?)(?:(?:digest|oauth|hawk|aws4-hmac-sha256)\s+[a-z_]+=[^\r\n]+|(?:ntlm|negotiate|apikey|digest)\s+[A-Za-z0-9._~+/=:-]{8,}|(?:[A-Za-z][A-Za-z0-9_-]*\s+)?(?:[A-Za-z._~/-]*[0-9=+][A-Za-z0-9._~+/=:-]{5,}|[A-Za-z0-9._~+/=:-]{20,}))"#, "$1<redacted>"),
        (r#"(?i)((?:token|key|secret|sig|signature|password|passwd|auth|authorization)[\"']?\s*[=:]\s*\")(?:[^\"\\\r\n]|\\.)+"#, "$1<redacted>"),
        (r#"(?i)((?:token|key|secret|sig|signature|password|passwd|auth|authorization)[\"']?\s*[=:]\s*')(?:[^'\\\r\n]|\\.)+"#, "$1<redacted>"),
        (r#"(?i)((?:token|key|secret|sig|signature|password|passwd|auth|authorization)\\+[\"']\s*[=:]\s*\\+\")(?:[^\"\\\r\n]|\\\\\\\"|\\[^\"\\])+"#, "$1<redacted>"),
        (r#"(?i)((?:access_|api_|refresh_)?(?:token|key|secret|sig|signature|password|passwd|auth)[\"']?\s*[=:]\s*[\"']?)[^\s&\"',}]+"#, "$1<redacted>"),
        (r"\b(?:sk-[A-Za-z0-9_-]{16,}|glpat-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{16,}|xox[baprs]-[A-Za-z0-9-]{12,}|AIza[0-9A-Za-z_-]{20,})\b", "<redacted>"),
        (r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*", "<redacted>"),
    ];
    raw.map(|(p, r)| (Regex::new(p).expect("internal secret regex"), r))
});
/// Masks token/key/secret-like patterns in place; surrounding text and whitespace are kept as-is. The only secret
/// pattern table ([`redact`] and `logs.rs` build on it). It also runs over chat, notes and memory text, so a
/// pattern must not match ordinary prose. Every pattern stays free of look-around: those run in linear time.
pub fn redact_secret_patterns(raw: &str) -> String {
    let pats = &*SECRET_PATTERNS;
    let mut out = Cow::Borrowed(raw);
    let apply = |out: &mut Cow<'_, str>, idx: usize| {
        if let Cow::Owned(next) = pats[idx].0.replace_all(out.as_ref(), pats[idx].1) {
            *out = Cow::Owned(next);
        }
    };
    if out.contains("hooks/") { apply(&mut out, 0); }
    if out.contains("://") && out.contains('@') { apply(&mut out, 1); }
    if contains_ascii_ci(&out, b"cookie") { apply(&mut out, 2); }
    if contains_ascii_ci(&out, b"bearer") || contains_ascii_ci(&out, b"token") || contains_ascii_ci(&out, b"basic") {
        apply(&mut out, 3);
    }
    if contains_ascii_ci(&out, b"authorization") { apply(&mut out, 4); }
    if (out.contains('=') || out.contains(':'))
        && (contains_ascii_ci(&out, b"token")
            || contains_ascii_ci(&out, b"key")
            || contains_ascii_ci(&out, b"secret")
            || contains_ascii_ci(&out, b"sig")
            || contains_ascii_ci(&out, b"password")
            || contains_ascii_ci(&out, b"passwd")
            || contains_ascii_ci(&out, b"auth"))
    {
        if out.contains('"') { apply(&mut out, 5); }
        if out.contains('\'') { apply(&mut out, 6); }
        if out.contains('\\') { apply(&mut out, 7); }
        apply(&mut out, 8);
    }
    if out.contains("sk-")
        || out.contains("glpat-")
        || out.contains("gh")
        || out.contains("github_pat_")
        || out.contains("xox")
        || out.contains("AIza")
    {
        apply(&mut out, 9);
    }
    if out.contains("eyJ") { apply(&mut out, 10); }
    out.into_owned()
}
fn redact_long_tokens(s: &str) -> String {
    let bytes = s.as_bytes();
    let is_tok = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    let mut i = 0;
    let mut out: Option<String> = None;
    let mut last_copied = 0;
    while i < bytes.len() {
        if is_tok(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_tok(bytes[i]) { i += 1; }
            if i - start >= 32 {
                let buf = out.get_or_insert_with(|| String::with_capacity(s.len()));
                buf.push_str(&s[last_copied..start]);
                buf.push_str("<redacted>");
                last_copied = i;
            }
        } else {
            i += 1;
        }
    }
    match out {
        Some(mut buf) => { buf.push_str(&s[last_copied..]); buf }
        None => s.to_string(),
    }
}
/// The masking of [`redact`] alone: line breaks and length are kept.
pub(crate) fn mask(raw: &str) -> String {
    // URL paths first: the shared table's userinfo mask changes the host part.
    let step1 = if raw.contains("://") {
        replace(r#"(https?://(?:<redacted>@)?[^/\s\"'<>]+)/(?!<redacted>)[^\s\"'<>]*"#, raw, "$1/<redacted>")
    } else {
        raw.to_string()
    };
    let step2 = redact_secret_patterns(&step1);
    redact_long_tokens(&step2)
}
pub fn redact(raw: &str, limit: usize) -> String {
    let out = clean(&mask(raw));
    if out.chars().count() > limit { format!("{}...", out.chars().take(limit.saturating_sub(3)).collect::<String>()) } else { out }
}
/// The first JSON object in model output: the raw text, a fenced ```json block, or the outermost `{…}` span.
pub fn extract_json_object(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return None; }
    let parse_obj = |s: &str| serde_json::from_str::<Value>(s).ok().filter(Value::is_object);
    if let Some(v) = parse_obj(trimmed) { return Some(v); }
    for part in trimmed.split("```") {
        let p = part.trim();
        let cand = p.strip_prefix("json").or_else(|| p.strip_prefix("JSON")).unwrap_or(p).trim();
        if cand.starts_with('{') && cand.ends_with('}') {
            if let Some(v) = parse_obj(cand) { return Some(v); }
        }
    }
    let (start, end) = (trimmed.find('{')?, trimmed.rfind('}')?);
    (end > start).then(|| parse_obj(&trimmed[start..=end])).flatten()
}
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, word) in text.split_whitespace().enumerate() {
        if i > 0 { out.push(' '); }
        out.push_str(word);
    }
    out
}
/// Display text of a JSON value: strings as-is, `null` as empty, anything else as JSON text.
pub fn s(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => value.to_string(),
    }
}
/// A JSON value with content: not `null`, `false`, `""`, `[]` or `{}`.
pub fn present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(_) => true,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}
pub fn iso_now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}
/// Local RFC 3339 time of Unix seconds; empty for zero, negative or unrepresentable values.
pub fn unix_iso(ts: i64) -> String {
    if !(1..=253_402_214_400).contains(&ts) { return String::new(); }
    chrono::DateTime::from_timestamp(ts, 0).map(|d| d.with_timezone(&chrono::Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)).unwrap_or_default()
}
pub fn clip(text: &str, max_chars: usize) -> String {
    let mut it = text.chars();
    let head: String = it.by_ref().take(max_chars).collect();
    if it.next().is_some() { format!("{head}…") } else { head }
}
/// Like [`clip`] but keeps the end too: about the first 1/5 and the last 4/5 of `max_chars`, joined by `"\n…\n"`,
/// falling back to head clipping when `max_chars < 32`. Always returns at most `max_chars` characters.
pub fn clip_middle(text: &str, max_chars: usize) -> String {
    let n = text.chars().count();
    if n <= max_chars { return text.to_string(); }
    if max_chars == 0 { return String::new(); }
    if max_chars < 32 { return clip(text, max_chars - 1); }
    let avail = max_chars - 3;
    let tail_n = avail * 4 / 5;
    let head_n = avail - tail_n;
    let head: String = text.chars().take(head_n).collect();
    let tail: String = text.chars().skip(n - tail_n).collect();
    format!("{}\n…\n{}", head.trim_end(), tail.trim_start())
}
pub fn first_str<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
}
/// Like [`first_str`] with the text as it is: a streamed piece may begin or end with a space or a line break, or be one.
pub fn first_text<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))
}
pub fn default_true() -> bool { true }
pub fn home_dir() -> PathBuf { crate::base::platform::home_dir() }
pub fn canonicalize<P: AsRef<Path>>(path: P) -> std::io::Result<PathBuf> { crate::base::platform::canonicalize(path.as_ref()) }
pub(crate) fn expand_home_for(home: &Path, raw: &str, windows: bool) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        if windows {
            let base = home.to_string_lossy();
            let base = base.trim_end_matches(['\\', '/']);
            let tail = rest.replace('/', "\\");
            let tail = tail.trim_start_matches('\\');
            return if tail.is_empty() {
                PathBuf::from(home)
            } else if base.is_empty() {
                PathBuf::from(tail)
            } else {
                PathBuf::from(format!("{base}\\{tail}"))
            };
        }
        return home.join(rest);
    }
    PathBuf::from(raw)
}
pub fn expand_home(raw: &str) -> PathBuf {
    expand_home_for(&home_dir(), raw, cfg!(windows))
}
/// [`expand_home`] that also maps a bare `~` to the home directory.
pub fn expand(path: &str) -> PathBuf {
    if path == "~" { home_dir() } else { expand_home(path) }
}
/// Moves the item at `at` to index `to`, clamped to the list.
pub fn move_item<T>(items: &mut Vec<T>, at: usize, to: i64) {
    let item = items.remove(at);
    items.insert(usize::try_from(to).unwrap_or(0).min(items.len()), item);
}
pub fn retained_tail<T>(mut v: Vec<T>, max: usize) -> Vec<T> {
    if v.len() > max { v.drain(..v.len() - max); }
    v
}
pub fn read_typed<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}
pub fn write_typed<T: Serialize>(path: &Path, val: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(val).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    atomic_write(path, &bytes)
}
pub fn write_private_json(path: &Path, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    write_private(path, &bytes)
}
/// Atomic write of a 0600 file; the parent directory is created 0700.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("missing parent directory")?;
    fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    crate::base::platform::set_private_dir(parent);
    let mut f = tempfile::Builder::new()
        .prefix(".zeno-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|e| format!("create temp file in {}: {e}", parent.display()))?;
    crate::base::platform::set_file_private(f.as_file()).map_err(|e| format!("chmod {}: {e}", path.display()))?;
    f.write_all(bytes)
        .and_then(|_| f.as_file().sync_all())
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    persist_replace(f, path)?;
    Ok(())
}
/// A real directory (a symlink to one does not count).
pub fn real_dir(p: &Path) -> bool { fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) }
pub fn write_temp_json(prefix: &str, value: &Value) -> Result<tempfile::NamedTempFile> {
    let mut f = tempfile::Builder::new().prefix(prefix).suffix(".json").tempfile()
        .map_err(|e| format!("create temp json ({prefix}): {e}"))?;
    let _ = crate::base::platform::set_file_private(f.as_file());
    serde_json::to_writer_pretty(f.as_file_mut(), value).map_err(|e| format!("write temp json ({prefix}): {e}"))?;
    f.as_file().sync_all().map_err(|e| format!("sync temp json ({prefix}): {e}"))?;
    Ok(f)
}
pub fn valid_store_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 96 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
pub fn load_json_dir<T: DeserializeOwned>(dir: &Path) -> Vec<T> {
    let Ok(rd) = fs::read_dir(dir) else { return vec![]; };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .filter_map(|p| fs::read(&p).ok().and_then(|b| serde_json::from_slice::<T>(&b).ok()))
        .collect()
}
pub fn config_version(path: &Path) -> String {
    sha(read(path).unwrap_or_default(), 16)
}
/// Copy `data` to `state/backups/<name>-<timestamp>.json`, keeping the newest 20 per name.
/// Failing to write the backup is an error; failing to prune an old one is not.
pub fn backup(root: &Path, name: &str, data: &[u8]) -> Result<()> {
    let dir = root.join("state/backups");
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%6f");
    atomic_write(&dir.join(format!("{name}-{stamp}.json")), data)?;
    let prefix = format!("{name}-");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".json"))
        })
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(20);
    for old in files.into_iter().take(excess) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}
pub fn tail(path: &Path, max_lines: usize) -> Vec<String> {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = File::open(path) else {
        return vec![];
    };
    let Ok(len) = file.seek(SeekFrom::End(0)) else {
        return vec![];
    };
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(256 * 1024)));
    let mut buf = vec![];
    let _ = file.read_to_end(&mut buf);
    let rows = lines(&String::from_utf8_lossy(&buf));
    rows[rows.len().saturating_sub(max_lines)..].to_vec()
}
/// A temporary data root with an explicit config/domains.json holding a single default `personal` domain (a root
/// without the file runs on the built-in `personal` pool, see `config::builtin_domains`).
#[cfg(test)]
pub fn test_root() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    write_json(
        &root.path().join("config/domains.json"),
        &json!({"version":1,"domains":[{"id":"personal","label":"Personal","is_default":true,"color":"#d97706"}]}),
    )
    .unwrap();
    root
}

pub fn redact_secrets(raw: &str) -> String {
    let out = redact_secret_patterns(raw);
    let trimmed = out.trim();
    if trimmed.chars().count() > 64_000 {
        format!("{}…", trimmed.chars().take(63_999).collect::<String>())
    } else {
        trimmed.into()
    }
}

pub(crate) fn arr(v: &Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }

/// Case-insensitive enum argument: empty means `default`, anything else must be listed.
pub fn choice(raw: &str, key: &str, allowed: &[&'static str], default: &'static str) -> Result<&'static str> {
    let raw = raw.trim();
    if raw.is_empty() { return Ok(default); }
    allowed.iter().find(|a| a.eq_ignore_ascii_case(raw)).copied()
        .ok_or_else(|| format!("{key} 无效：{raw}（可选 {}）", allowed.join(" / ")))
}

pub fn sniff_mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") { Some("image/png") }
    else if b.starts_with(&[0xFF, 0xD8, 0xFF]) { Some("image/jpeg") }
    else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") { Some("image/gif") }
    else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { Some("image/webp") }
    else { None }
}

pub(crate) fn check_token(raw: &str, min: usize, max: usize, ok: impl Fn(u8) -> bool) -> bool {
    let t = raw.trim();
    t.len() >= min && t.len() <= max && !t.starts_with('-') && t.bytes().all(ok)
}

pub(crate) fn trim_or(v: &Value, default: &str) -> String {
    let t = s(v);
    let t = t.trim();
    if t.is_empty() { default.into() } else { t.into() }
}

pub fn trim_opt(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_retries_only_windows_lock_errors() {
        let os = std::io::Error::from_raw_os_error;
        assert!(transient_lock_error(&os(32), true) && transient_lock_error(&os(33), true));
        assert!(!transient_lock_error(&os(32), false) && !transient_lock_error(&os(33), false));
        assert!(!transient_lock_error(&os(5), true) && !transient_lock_error(&std::io::Error::other("x"), true));
    }

    #[test]
    fn clip_middle_keeps_head_and_end() {
        assert_eq!(clip_middle("short", 10), "short");
        let text = format!("HEAD{}\n- ✅ item one\n- ❌ item two", "x".repeat(20_000));
        let c = clip_middle(&text, 8000);
        assert!(c.starts_with("HEADxx") && c.ends_with("- ❌ item two") && c.contains("\n…\n"), "{}", &c[..40]);
        assert!(c.chars().count() <= 8000 && c.chars().count() > 7800, "{}", c.chars().count());
        let pr = clip_middle(&text, 3000);
        assert!(pr.ends_with("item two") && pr.chars().count() <= 3000);
    }
    #[test]
    fn lock_wait_rejects_invalid_timeouts_and_reports_busy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        assert!(Lock::wait(&path, -1.0).is_err());
        assert!(Lock::wait(&path, f64::NAN).is_err());
        let held = Lock::wait(&path, 0.0).unwrap();
        assert!(held.is_some());
        assert!(Lock::wait(&path, 0.0).unwrap().is_none());
        let log = dir.path().join("events.jsonl");
        append_jsonl(&log, &[json!({"n": 1}), json!({"n": 2})]).unwrap();
        assert_eq!(jsonl(&log).len(), 2);
    }
    #[test]
    fn redact_secret_patterns_masks_each_credential_form() {
        for (raw, want) in [
            ("Authorization: NTLM TlRMTVNTUAABAAAA/w==", "Authorization: <redacted>"),
            ("authorization: Negotiate YIIabcdefgh rest", "authorization: <redacted> rest"),
            ("Authorization: Custom k9x81a2b3", "Authorization: <redacted>"),
            ("Authorization: Digest username=\"bob\", response=\"6629fae4\"", "Authorization: <redacted>"),
            ("Authorization: Bearer secret_tok_1 done", "Authorization: Bearer <redacted> done"),
            (r#"{"Authorization": "Custom my cred"}"#, r#"{"Authorization": "<redacted>"}"#),
            ("Cookie: sid=abc; theme=dark; _t=x.y failed", "Cookie: <redacted> failed"),
            ("Set-Cookie: sid=abc; Expires=Wed, 21 Oct 2026 07:28:00 GMT; Path=/; HttpOnly", "Set-Cookie: <redacted>"),
            (r#"{"cookie":"a=1; b=2","n":1}"#, r#"{"cookie":"<redacted>","n":1}"#),
            ("git clone https://bob:p@ss@git.example/x.git", "git clone https://<redacted>@git.example/x.git"),
            ("redis://:hunter2@cache:6379", "redis://<redacted>@cache:6379"),
            ("github_pat_11ABCDEFG0123456789_abcdef", "<redacted>"),
            ("gho_abcdefghij0123456789", "<redacted>"),
            ("ghs_abcdefghij0123456789", "<redacted>"),
            ("ghu_abcdefghij0123456789", "<redacted>"),
            ("ghr_abcdefghij0123456789", "<redacted>"),
            ("jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abc-DEF_1 end", "jwt <redacted> end"),
            (r#"{"password": "my secret pass", "n": 1}"#, r#"{"password": "<redacted>", "n": 1}"#),
            (r#"{"password": "a \"b\" c", "n": 1}"#, r#"{"password": "<redacted>", "n": 1}"#),
            (r#"{"body":"{\"password\": \"my secret pass\", \"n\": 1}"}"#, r#"{"body":"{\"password\": \"<redacted>\", \"n\": 1}"}"#),
            ("password='my secret pass' ok", "password='<redacted>' ok"),
            ("app_secret=abc client_token=def bot_key=ghi webhook_secret=jkl", "app_secret=<redacted> client_token=<redacted> bot_key=<redacted> webhook_secret=<redacted>"),
        ] {
            let out = redact_secret_patterns(raw);
            assert_eq!(out, want);
            assert_eq!(redact_secret_patterns(&out), want, "stable when run again");
        }
        for prose in [
            "cookie: 说明", "Cookie: we store none", "Authorization: ask the owner first", "Authorization: 需要主人批准",
            "authorization is required before 2026-12-22", "see https://example.com/a:b and mail bob@example.com",
            "https://example.com:8080/x@y", "the password was changed", "eyJ is a JWT prefix", "password: \"\"",
        ] {
            assert_eq!(redact_secret_patterns(prose), prose);
        }
        // A huge quoted value must neither hang nor panic.
        assert_eq!(redact_secret_patterns(&format!("\"key\": \"{}\"", "a b".repeat(700_000))), "\"key\": \"<redacted>\"");
    }
    #[test]
    fn text_helpers_are_plain_json() {
        assert_eq!(s(&json!(0)), "0");
        assert_eq!(s(&json!(false)), "false");
        assert_eq!(s(&Value::Null), "");
        assert!(!present(&json!("")) && present(&json!(0)) && !present(&json!(false)));
        assert_eq!(lines("a\r\n\nb\n"), ["a", "", "b"]);
    }

    #[test]
    fn clip_middle_preserves_head_and_tail_and_handles_small_caps() {
        assert_eq!(clip_middle("short", 10), "short");
        assert_eq!(clip_middle("abcdef", 0), "");
        assert_eq!(clip_middle("abcdef", 1), "…");
        assert_eq!(clip_middle("abcdefghij", 5), "abcd…");
        let small = clip_middle("0123456789abcdefghijklmnopqrstuvwxyz", 31);
        assert!(small.chars().count() <= 31 && small.starts_with("01234"));
        let long = format!("HEAD-START {} TAIL-END", "middle ".repeat(800));
        let out = clip_middle(&long, 4_000);
        assert!(out.chars().count() <= 4_000 && out.contains("HEAD-START") && out.contains("TAIL-END") && out.contains("\n…\n"));
    }

    #[test]
    fn expand_home_normalizes_separators_on_windows() {
        let win_home = Path::new(r"C:\ZenoHome");
        assert_eq!(
            expand_home_for(win_home, "~/AppData/Local/agy/bin", true),
            PathBuf::from(r"C:\ZenoHome\AppData\Local\agy\bin")
        );
        assert_eq!(
            expand_home_for(win_home, r"~\.config\wecom-profiles\work", true),
            PathBuf::from(r"C:\ZenoHome\.config\wecom-profiles\work")
        );
        assert_eq!(
            expand_home_for(Path::new("/srv/zeno-home"), "~/AppData/Local/agy/bin", false),
            PathBuf::from("/srv/zeno-home/AppData/Local/agy/bin")
        );
    }
}
