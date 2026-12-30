//! Local paths as an agent or the console writes them: `file://` links, `~/`, `<…>` and line positions.
use crate::base::util;
use std::path::{Path, PathBuf};

fn strip_line_suffix(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    for _ in 0..2 {
        let mut i = end;
        while i > 0 && bytes[i - 1].is_ascii_digit() { i -= 1; }
        if i < end && i > 0 && bytes[i - 1] == b':' {
            end = i - 1;
        } else {
            break;
        }
    }
    &s[..end]
}

/// Ignores case. `get`: a fixed length may end inside a character (`/tmp/截图.png`).
fn has_prefix(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// The path as text: `file://` and percent-encoding decoded, `~/` expanded, angle brackets taken off.
pub fn decode(raw: &str) -> std::result::Result<String, (u16, String)> {
    let mut text = raw.trim();
    if text.starts_with('<') && text.ends_with('>') && text.len() >= 2 {
        text = &text[1..text.len() - 1];
    }
    if text.is_empty() {
        return Err((400, "文件路径不能为空".into()));
    }
    if text.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err((400, "文件路径包含非法字符".into()));
    }
    Ok(if has_prefix(text, "file://") {
        let rest = &text[7..];
        let after_host = if has_prefix(rest, "localhost/") { &rest[9..] } else { rest };
        let dec = percent_encoding::percent_decode_str(after_host)
            .decode_utf8()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| after_host.to_string());
        if cfg!(windows) && dec.starts_with('/') && dec.as_bytes().get(2) == Some(&b':') {
            dec[1..].to_string()
        } else {
            dec
        }
    } else if let Some(rest) = text.strip_prefix("~/") {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
        if home.trim().is_empty() {
            return Err((400, "无法解析主目录 ~".into()));
        }
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else {
        text.to_string()
    })
}

/// The existing file or folder `raw` names, also with a `#L10` or `:42:7` position behind it. Errors carry an HTTP status:
/// 400 for what is no absolute path, 404 when nothing is there.
pub fn resolve(raw: &str) -> std::result::Result<PathBuf, (u16, String)> {
    let decoded = decode(raw)?;
    let mut candidates = vec![decoded.clone()];
    if let Some((before_hash, _)) = decoded.split_once('#') {
        if !before_hash.is_empty() {
            candidates.push(before_hash.to_string());
            let no_line = strip_line_suffix(before_hash);
            if no_line != before_hash && !no_line.is_empty() {
                candidates.push(no_line.to_string());
            }
        }
    } else {
        let no_line = strip_line_suffix(&decoded);
        if no_line != decoded && !no_line.is_empty() {
            candidates.push(no_line.to_string());
        }
    }

    let first = Path::new(&candidates[0]);
    if !first.is_absolute() {
        return Err((400, "仅支持打开本地绝对路径".into()));
    }
    for cand in &candidates {
        let p = Path::new(cand);
        if p.is_absolute() && std::fs::metadata(p).is_ok() {
            return Ok(util::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
        }
    }
    Err((404, format!("文件不存在：{}", candidates.last().unwrap_or(&decoded))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_unicode_and_line_suffixes_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("2026年佐证说明 调整前.docx");
        std::fs::write(&file, b"ok").unwrap();
        let expected = std::fs::canonicalize(&file).unwrap();

        assert_eq!(resolve(&file.to_string_lossy()).unwrap(), expected);
        assert_eq!(resolve(&format!("file://{}", file.to_string_lossy())).unwrap(), expected);
        let encoded = format!("file://{}/2026%E5%B9%B4%E4%BD%90%E8%AF%81%E8%AF%B4%E6%98%8E%20%E8%B0%83%E6%95%B4%E5%89%8D.docx#L10-L20", dir.path().to_string_lossy());
        assert_eq!(resolve(&encoded).unwrap(), expected);
        assert_eq!(resolve(&format!("{}:42:7", file.to_string_lossy())).unwrap(), expected);

        for path in ["/tmp/截图.png", "~/截图.png", "/图图图图.png"] {
            assert!(decode(path).unwrap().ends_with("图.png"), "{path}");
            assert!(decode(&format!("FILE://{path}")).unwrap().ends_with("图.png"), "{path}");
        }

        assert_eq!(resolve("relative/path.txt").unwrap_err().0, 400);
        assert_eq!(resolve("").unwrap_err().0, 400);
        assert_eq!(resolve(&format!("{}/missing.docx", dir.path().to_string_lossy())).unwrap_err().0, 404);
    }
}
