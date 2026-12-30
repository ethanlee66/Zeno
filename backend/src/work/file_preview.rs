//! Unified read-only file preview and safe raw binary serving for Todo source/uploaded attachments,
//! Ask Zeno chat attachments, and harvested task-session deliverables.
//!
//! Security invariants:
//! - Targets resolve only through [`attachments::lookup`],
//!   [`chat_attachments::lookup`], or [`task_session::serve`], never arbitrary filesystem paths.
//! - Regular-file + content-hash checks on every read.
//! - Inline HTTP serving (`inline=1`) is permitted **only** when magic bytes match a raster image
//!   (`PNG` / `JPEG` / `GIF` / `WebP`) or `%PDF-`. Every other file (including `.html`, `.svg`, `.xml`,
//!   `.js`, Office archives, and plain text) forces `application/octet-stream` + `attachment` +
//!   `Content-Security-Policy: sandbox` + `X-Content-Type-Options: nosniff`.

use crate::{
    base::{
        http::{self, Http},
        doc_extract::{BoundedSheet, OLE_MAGIC, Ooxml, PdfText, ZIP_LIMITS, ZIP_MAGIC, decode_text, extract_ooxml, extract_pdf, extract_xlsx_bounded, validate_ooxml},
        util,
    },
    data::{chat_attachments, todos::Todos},
    channels::attachments,
    engines::task_session,
};
use serde_json::json;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub const PREVIEW_MAX_CHARS: usize = 200_000;
pub const PREVIEW_MAX_ROWS: usize = 500;
pub const PREVIEW_MAX_COLS: usize = 60;

pub type SheetPreview = BoundedSheet;

#[derive(Debug, PartialEq, Eq)]
pub struct RawServed {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
    pub name: String,
    /// True only when `inline=1` was requested AND magic bytes proved raster image or `%PDF-`.
    pub inline: bool,
}

struct ResolvedTarget {
    name: String,
    ext: String,
    size: u64,
    expected_sha256: Option<String>,
    max_bytes: u64,
    path: PathBuf,
    cached_text: Option<PathBuf>,
}

struct LoadedFile {
    name: String,
    bytes: Vec<u8>,
    path: PathBuf,
    cached_text: Option<PathBuf>,
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> &'a str {
    params
        .iter()
        .find(|(k, v)| k == key && !v.trim().is_empty())
        .map(|(_, v)| v.trim())
        .unwrap_or("")
}

fn flag(params: &[(String, String)], key: &str) -> bool {
    matches!(param(params, key), "1" | "true" | "yes")
}

fn clean_ext(raw: &str) -> Option<String> {
    let e = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    ((1..=12).contains(&e.len())
        && e != "bin"
        && e.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
    .then_some(e)
}

fn ext_from_name_or_fallback(name: &str, fallback: &str) -> String {
    name.rsplit_once('.')
        .and_then(|(_, e)| clean_ext(e))
        .or_else(|| clean_ext(fallback))
        .unwrap_or_default()
}

fn domain_exists(root: &Path, domain: &str) -> bool {
    !domain.is_empty()
        && domain != "all"
        && !domain.starts_with('_')
        && util::valid_store_id(domain)
        && Todos::new(root)
            .registry()
            .is_ok_and(|r| r.domains.iter().any(|d| d.id == domain))
}

fn resolve_target_meta(root: &Path, params: &[(String, String)]) -> std::result::Result<ResolvedTarget, (u16, &'static str)> {
    match param(params, "kind") {
        "source_attachment" => {
            let domain = param(params, "domain");
            let source_id = param(params, "source_id");
            let attachment_id = param(params, "attachment_id");
            if domain.is_empty() || source_id.is_empty() || !attachments::valid_attachment_id(attachment_id) {
                return Err((400, "invalid source_attachment parameters"));
            }
            if !domain_exists(root, domain) {
                return Err((404, "attachment not found"));
            }
            let (meta, path) = attachments::lookup(root, domain, source_id, attachment_id)
                .ok_or((404u16, "attachment not found"))?;
            let md = fs::symlink_metadata(&path).map_err(|_| (404u16, "attachment not found"))?;
            if !md.is_file() || md.len() != meta.size {
                return Err((404, "attachment not found"));
            }
            let name = if meta.original_name.trim().is_empty() {
                format!("{}.{}", &meta.sha256[..12], meta.ext)
            } else {
                meta.original_name
            };
            let ext = ext_from_name_or_fallback(&name, &meta.ext);
            Ok(ResolvedTarget {
                name,
                ext,
                size: meta.size,
                expected_sha256: Some(meta.sha256),
                max_bytes: meta.size.max(attachments::MAX_FILE_BYTES),
                path,
                cached_text: None,
            })
        }
        "chat_attachment" => {
            let session = param(params, "session");
            let id = param(params, "id");
            if !crate::data::records::chat::valid_session_id(session) || !chat_attachments::valid_id(id) {
                return Err((400, "invalid chat_attachment parameters"));
            }
            let stored = chat_attachments::lookup(root, session, id)
                .ok_or((404u16, "attachment not found"))?;
            let max_bytes = chat_attachments::MAX_FILE_BYTES as u64;
            let md = fs::symlink_metadata(&stored.path).map_err(|_| (404u16, "attachment not found"))?;
            if !md.is_file() || md.len() > max_bytes {
                return Err((404, "attachment not found"));
            }
            let id_ext = id.split_once('.').map_or("", |(_, e)| e);
            let ext = ext_from_name_or_fallback(&stored.meta.name, id_ext);
            let name = if stored.meta.name.trim().is_empty() {
                id.to_string()
            } else {
                stored.meta.name
            };
            Ok(ResolvedTarget {
                name,
                ext,
                size: md.len(),
                expected_sha256: None,
                max_bytes,
                path: stored.path,
                cached_text: stored.text,
            })
        }
        "deliverable" => {
            let domain = param(params, "domain");
            let proposal_id = param(params, "proposal_id");
            let index = param(params, "index");
            if domain.is_empty() || proposal_id.is_empty() || index.is_empty() {
                return Err((400, "invalid deliverable parameters"));
            }
            let (name, size, sha256, path) = task_session::inspect_deliverable(root, domain, proposal_id, index)
                .map_err(|code| (code, "deliverable not found"))?;
            let ext = ext_from_name_or_fallback(&name, "");
            Ok(ResolvedTarget {
                name,
                ext,
                size,
                expected_sha256: Some(sha256),
                max_bytes: size.max(attachments::MAX_FILE_BYTES),
                path,
                cached_text: None,
            })
        }
        _ => Err((400, "unknown or missing file preview kind")),
    }
}

fn read_magic_head(path: &Path) -> std::result::Result<Vec<u8>, (u16, &'static str)> {
    let mut f = crate::base::platform::open_regular_nofollow(path).map_err(|_| (404u16, "file not found"))?;
    let mut buf = Vec::with_capacity(32);
    (&mut f).take(32).read_to_end(&mut buf).map_err(|_| (404u16, "file not found"))?;
    Ok(buf)
}

fn load_target_from_meta(meta: ResolvedTarget) -> std::result::Result<LoadedFile, (u16, &'static str)> {
    let bytes = crate::data::attachment_store::read_regular(&meta.path, Some(meta.max_bytes))
        .map_err(|_| (404u16, "file not found"))?;
    if bytes.len() as u64 != meta.size {
        return Err((404, "attachment content mismatch"));
    }
    if let Some(exp) = meta.expected_sha256.as_deref()
        && util::sha256(&bytes, 64) != exp
    {
        return Err((404, "attachment content mismatch"));
    }
    Ok(LoadedFile {
        name: meta.name,
        bytes,
        path: meta.path,
        cached_text: meta.cached_text,
    })
}

fn load_target(root: &Path, params: &[(String, String)]) -> std::result::Result<LoadedFile, (u16, &'static str)> {
    load_target_from_meta(resolve_target_meta(root, params)?)
}

/// Safe binary serving for `GET /api/files/raw`.
pub fn serve_raw(root: &Path, params: &[(String, String)]) -> std::result::Result<RawServed, (u16, &'static str)> {
    let loaded = load_target(root, params)?;
    let want_inline = flag(params, "inline");
    if let Some(img_mime) = util::sniff_mime(&loaded.bytes) {
        return Ok(RawServed {
            mime: img_mime,
            bytes: loaded.bytes,
            name: loaded.name,
            inline: want_inline,
        });
    }
    if loaded.bytes.starts_with(b"%PDF-") {
        return Ok(RawServed {
            mime: if want_inline { "application/pdf" } else { "application/octet-stream" },
            bytes: loaded.bytes,
            name: loaded.name,
            inline: want_inline,
        });
    }
    Ok(RawServed {
        mime: "application/octet-stream",
        bytes: loaded.bytes,
        name: loaded.name,
        inline: false,
    })
}

fn clip_chars(text: &str, max_chars: usize) -> (String, bool) {
    if let Some((idx, _)) = text.char_indices().nth(max_chars) {
        return (text[..idx].to_string(), true);
    }
    (text.to_string(), false)
}

/// Streaming bounded RFC-4180 CSV / TSV parser: allocates cell strings only within `max_rows × max_cols`
/// while still counting exact `total_rows` and `total_cols` across multi-megabyte tables.
fn parse_delimited_sheet_bounded(
    sheet_name: &str,
    text: &str,
    delim: char,
    max_rows: usize,
    max_cols: usize,
) -> SheetPreview {
    let mut kept_rows: Vec<Vec<String>> = Vec::new();
    let mut total_rows = 0usize;
    let mut total_cols = 0usize;

    let mut cur_row: Vec<String> = Vec::new();
    let mut col_idx = 0usize;
    let mut cell = String::new();
    let mut cell_non_empty = false;
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    let finish_row = |kept_rows: &mut Vec<Vec<String>>,
                      total_rows: &mut usize,
                      total_cols: &mut usize,
                      cur_row: &mut Vec<String>,
                      col_idx: &mut usize,
                      cell: &mut String,
                      cell_non_empty: &mut bool| {
        let keep_row = *total_rows < max_rows;
        let is_blank_single = *col_idx == 0 && !*cell_non_empty;
        if keep_row && *col_idx < max_cols {
            cur_row.push(std::mem::take(cell));
        } else {
            cell.clear();
        }
        let cols_in_row = *col_idx + 1;
        *col_idx = 0;
        *cell_non_empty = false;
        if is_blank_single {
            cur_row.clear();
            return;
        }
        *total_rows += 1;
        *total_cols = (*total_cols).max(cols_in_row);
        if keep_row {
            kept_rows.push(std::mem::take(cur_row));
        } else {
            cur_row.clear();
        }
    };

    while let Some(ch) = chars.next() {
        let keep_cell = total_rows < max_rows && col_idx < max_cols;
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell_non_empty = true;
                    if keep_cell {
                        cell.push('"');
                    }
                } else {
                    in_quotes = false;
                }
            } else {
                cell_non_empty = true;
                if keep_cell {
                    cell.push(ch);
                }
            }
        } else if ch == '"' && !cell_non_empty {
            in_quotes = true;
        } else if ch == delim {
            if keep_cell {
                cur_row.push(std::mem::take(&mut cell));
            } else {
                cell.clear();
            }
            col_idx += 1;
            cell_non_empty = false;
        } else if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            finish_row(
                &mut kept_rows,
                &mut total_rows,
                &mut total_cols,
                &mut cur_row,
                &mut col_idx,
                &mut cell,
                &mut cell_non_empty,
            );
        } else if ch == '\n' {
            finish_row(
                &mut kept_rows,
                &mut total_rows,
                &mut total_cols,
                &mut cur_row,
                &mut col_idx,
                &mut cell,
                &mut cell_non_empty,
            );
        } else {
            cell_non_empty = true;
            if keep_cell {
                cell.push(ch);
            }
        }
    }
    if cell_non_empty || col_idx > 0 {
        finish_row(
            &mut kept_rows,
            &mut total_rows,
            &mut total_cols,
            &mut cur_row,
            &mut col_idx,
            &mut cell,
            &mut cell_non_empty,
        );
    }

    SheetPreview {
        name: sheet_name.to_string(),
        rows: kept_rows,
        total_rows,
        total_cols,
        truncated: total_rows > max_rows || total_cols > max_cols,
    }
}

/// Structured JSON preview for `GET /api/files/preview`.
pub fn preview_api(root: &Path, params: &[(String, String)]) -> util::Result<Http> {
    let meta = match resolve_target_meta(root, params) {
        Ok(m) => m,
        Err((status, msg)) => return Ok(http::error(status, msg)),
    };
    let head = match read_magic_head(&meta.path) {
        Ok(h) => h,
        Err((status, msg)) => return Ok(http::error(status, msg)),
    };
    let size = meta.size;
    let ext = meta.ext.clone();

    // 1. Magic-byte raster image: O(1) 32-byte header inspection (avoids reading & hashing 20 MB twice!).
    if let Some(img_mime) = util::sniff_mime(&head) {
        return Ok((
            200,
            json!({
                "ok": true,
                "name": meta.name,
                "ext": ext,
                "size": size,
                "mime": img_mime,
                "viewer": "image",
            }),
        ));
    }

    // 2. Magic-byte PDF: instant O(1) metadata response when `extract_text=0` (default original iframe view).
    if head.starts_with(b"%PDF-") && !flag(params, "extract_text") {
        return Ok((
            200,
            json!({
                "ok": true,
                "name": meta.name,
                "ext": if ext.is_empty() { "pdf".into() } else { ext },
                "size": size,
                "mime": "application/pdf",
                "viewer": "pdf",
                "can_extract_text": true,
            }),
        ));
    }

    // 3. Legacy binary Office (.doc / .xls / .ppt / OLE compound document): O(1) header short-circuit.
    if head.starts_with(OLE_MAGIC) || (matches!(ext.as_str(), "doc" | "xls" | "ppt") && !head.starts_with(ZIP_MAGIC)) {
        return Ok((
            200,
            json!({
                "ok": true,
                "name": meta.name,
                "ext": ext,
                "size": size,
                "viewer": "unsupported",
                "reason": "legacy_office",
            }),
        ));
    }

    // 3b. Non-OOXML archives & media binaries: O(1) short-circuit so large zips/videos never load into RAM just to show unsupported.
    if Ooxml::from_ext(&ext).is_none()
        && (head.starts_with(ZIP_MAGIC)
            || matches!(
                ext.as_str(),
                "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "dmg" | "pkg" | "iso"
                    | "mp4" | "mov" | "avi" | "mkv" | "mp3" | "wav" | "exe" | "dylib" | "so"
            ))
    {
        return Ok((
            200,
            json!({
                "ok": true,
                "name": meta.name,
                "ext": ext,
                "size": size,
                "viewer": "unsupported",
                "reason": "binary",
            }),
        ));
    }

    let loaded = match load_target_from_meta(meta) {
        Ok(f) => f,
        Err((status, msg)) => return Ok(http::error(status, msg)),
    };

    // 2b. PDF with `extract_text=1` (after content-hash verification on `loaded`).
    if loaded.bytes.starts_with(b"%PDF-") {
        if let Some(cached) = loaded.cached_text.as_ref().and_then(|p| fs::read_to_string(p).ok()) {
            let (text, truncated) = clip_chars(cached.trim(), PREVIEW_MAX_CHARS);
            let reason = if text.is_empty() { "pdf_no_text" } else { "" };
            return Ok((
                200,
                json!({
                    "ok": true,
                    "name": loaded.name,
                    "ext": "pdf",
                    "size": size,
                    "mime": "application/pdf",
                    "viewer": "pdf",
                    "can_extract_text": true,
                    "text": text,
                    "truncated": truncated,
                    "reason": reason,
                }),
            ));
        }
        let (text, truncated, reason) = match extract_pdf(root, &loaded.path) {
            PdfText::Text(raw) => {
                let (clipped, trunc) = clip_chars(raw.trim(), PREVIEW_MAX_CHARS);
                let r = if clipped.is_empty() { "pdf_no_text" } else { "" };
                (clipped, trunc, r)
            }
            PdfText::OpenFailed => (String::new(), false, "pdf_open_failed"),
            PdfText::Unavailable => (String::new(), false, "pdf_unavailable"),
        };
        return Ok((
            200,
            json!({
                "ok": true,
                "name": loaded.name,
                "ext": "pdf",
                "size": size,
                "mime": "application/pdf",
                "viewer": "pdf",
                "can_extract_text": true,
                "text": text,
                "truncated": truncated,
                "reason": reason,
            }),
        ));
    }

    // 4. OOXML (.docx / .pptx / .xlsx)
    if let Some(ooxml_kind) = Ooxml::from_ext(&ext) {
        if !loaded.bytes.starts_with(ZIP_MAGIC) || validate_ooxml(&loaded.bytes, &ooxml_kind).is_err() {
            return Ok((
                200,
                json!({
                    "ok": true,
                    "name": loaded.name,
                    "ext": ext,
                    "size": size,
                    "viewer": "unsupported",
                    "reason": "corrupt_office",
                }),
            ));
        }
        return match ooxml_kind {
            Ooxml::Xlsx => match extract_xlsx_bounded(&loaded.bytes, ZIP_LIMITS, PREVIEW_MAX_ROWS, PREVIEW_MAX_COLS) {
                Ok(sheets) => Ok((
                    200,
                    json!({
                        "ok": true,
                        "name": loaded.name,
                        "ext": ext,
                        "size": size,
                        "viewer": "spreadsheet",
                        "subkind": "xlsx",
                        "sheets": sheets,
                    }),
                )),
                Err(_) => Ok((
                    200,
                    json!({
                        "ok": true,
                        "name": loaded.name,
                        "ext": ext,
                        "size": size,
                        "viewer": "unsupported",
                        "reason": "corrupt_office",
                    }),
                )),
            },
            Ooxml::Pptx => match extract_ooxml(&loaded.bytes, &Ooxml::Pptx, ZIP_LIMITS) {
                Ok(raw) => {
                    let (text, truncated) = clip_chars(&raw, PREVIEW_MAX_CHARS);
                    Ok((
                        200,
                        json!({
                            "ok": true,
                            "name": loaded.name,
                            "ext": ext,
                            "size": size,
                            "viewer": "markdown",
                            "subkind": "pptx",
                            "text": text,
                            "truncated": truncated,
                        }),
                    ))
                }
                Err(_) => Ok((
                    200,
                    json!({
                        "ok": true,
                        "name": loaded.name,
                        "ext": ext,
                        "size": size,
                        "viewer": "unsupported",
                        "reason": "corrupt_office",
                    }),
                )),
            },
            Ooxml::Docx => match extract_ooxml(&loaded.bytes, &Ooxml::Docx, ZIP_LIMITS) {
                Ok(raw) => {
                    let (text, truncated) = clip_chars(&raw, PREVIEW_MAX_CHARS);
                    Ok((
                        200,
                        json!({
                            "ok": true,
                            "name": loaded.name,
                            "ext": ext,
                            "size": size,
                            "viewer": "document",
                            "subkind": "docx",
                            "text": text,
                            "truncated": truncated,
                        }),
                    ))
                }
                Err(_) => Ok((
                    200,
                    json!({
                        "ok": true,
                        "name": loaded.name,
                        "ext": ext,
                        "size": size,
                        "viewer": "unsupported",
                        "reason": "corrupt_office",
                    }),
                )),
            },
        };
    }

    // 5. Decodable text files (CSV/TSV, Markdown, JSON, YAML, code, HTML/SVG source, logs)
    if let Some(decoded) = decode_text(&loaded.bytes) {
        if matches!(ext.as_str(), "csv" | "tsv") {
            let delim = if ext == "tsv" { '\t' } else { ',' };
            let stem = loaded
                .name
                .rsplit_once('.')
                .map_or(loaded.name.as_str(), |(s, _)| s);
            let sheet = parse_delimited_sheet_bounded(
                if stem.is_empty() { "Sheet1" } else { stem },
                &decoded,
                delim,
                PREVIEW_MAX_ROWS,
                PREVIEW_MAX_COLS,
            );
            let (text, text_truncated) = clip_chars(&decoded, PREVIEW_MAX_CHARS);
            return Ok((
                200,
                json!({
                    "ok": true,
                    "name": loaded.name,
                    "ext": ext,
                    "size": size,
                    "viewer": "spreadsheet",
                    "subkind": ext,
                    "sheets": [sheet],
                    "text": text,
                    "truncated": text_truncated,
                }),
            ));
        }

        if matches!(ext.as_str(), "md" | "markdown") {
            let (text, truncated) = clip_chars(&decoded, PREVIEW_MAX_CHARS);
            return Ok((
                200,
                json!({
                    "ok": true,
                    "name": loaded.name,
                    "ext": ext,
                    "size": size,
                    "viewer": "markdown",
                    "subkind": "markdown",
                    "text": text,
                    "truncated": truncated,
                }),
            ));
        }

        let formatted = if ext == "json" && loaded.bytes.len() <= 2 * 1024 * 1024 {
            serde_json::from_str::<serde_json::Value>(&decoded)
                .ok()
                .and_then(|v| serde_json::to_string_pretty(&v).ok())
                .unwrap_or(decoded)
        } else {
            decoded
        };
        let (text, truncated) = clip_chars(&formatted, PREVIEW_MAX_CHARS);
        return Ok((
            200,
            json!({
                "ok": true,
                "name": loaded.name,
                "ext": ext,
                "size": size,
                "viewer": "code",
                "language": ext,
                "text": text,
                "truncated": truncated,
            }),
        ));
    }

    // 6. Fallback binary / archive
    Ok((
        200,
        json!({
            "ok": true,
            "name": loaded.name,
            "ext": ext,
            "size": size,
            "viewer": "unsupported",
            "reason": "binary",
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{base::{doc_extract::test_zip, testkit::root_with_domains}, channels::attachments::Match};

    const PNG_1PX: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
        0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
        0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
        0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn q(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
    }

    #[test]
    fn preview_and_raw_enforce_domain_isolation_and_refuse_inline_html_or_svg() {
        let root = root_with_domains(json!([
            {"id": "work", "inbox_dir": "inbox/work"},
            {"id": "side", "inbox_dir": "inbox/side", "is_default": true}
        ]));
        let r = root.path();

        // Real PNG gets inline image serving when inline=1.
        let img = attachments::store_bytes(r, "work", "om_msg1", "feishu", "screen.png", PNG_1PX, Match::exact()).unwrap();
        let params = q(&[
            ("kind", "source_attachment"),
            ("domain", "work"),
            ("source_id", "om_msg1"),
            ("attachment_id", &img.sha256),
            ("inline", "1"),
        ]);
        let raw_img = serve_raw(r, &params).unwrap();
        assert_eq!((raw_img.mime, raw_img.inline), ("image/png", true));

        let (st, pv) = preview_api(r, &params).unwrap();
        assert_eq!((st, pv["viewer"].as_str()), (200, Some("image")));

        // Cross-domain query is rejected with 404.
        let cross = q(&[
            ("kind", "source_attachment"),
            ("domain", "side"),
            ("source_id", "om_msg1"),
            ("attachment_id", &img.sha256),
        ]);
        assert!(serve_raw(r, &cross).is_err());
        assert_eq!(preview_api(r, &cross).unwrap().0, 404);

        // HTML / SVG disguised with `.png` extension NEVER gets inline=true; preview treats it as safe source code.
        let spoof = attachments::store_bytes(
            r,
            "work",
            "om_msg2",
            "feishu",
            "trap.png",
            b"<svg onload=alert(1)></svg>",
            Match::exact(),
        )
        .unwrap();
        let spoof_q = q(&[
            ("kind", "source_attachment"),
            ("domain", "work"),
            ("source_id", "om_msg2"),
            ("attachment_id", &spoof.sha256),
            ("inline", "1"),
        ]);
        let raw_spoof = serve_raw(r, &spoof_q).unwrap();
        assert_eq!((raw_spoof.mime, raw_spoof.inline), ("application/octet-stream", false));
        let (_, spoof_pv) = preview_api(r, &spoof_q).unwrap();
        assert_eq!(spoof_pv["viewer"].as_str(), Some("code"));
    }

    #[test]
    fn preview_parses_docx_xlsx_csv_markdown_and_legacy_office() {
        let root = root_with_domains(json!([{"id": "work", "inbox_dir": "inbox/work", "is_default": true}]));
        let r = root.path();

        // DOCX
        let docx_bytes = test_zip::build(
            &[
                ("[Content_Types].xml", b"<Types/>"),
                (
                    "word/document.xml",
                    "<?xml version=\"1.0\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>准入评估结论：通过</w:t></w:r></w:p></w:body></w:document>".as_bytes(),
                ),
            ],
            true,
        );
        let docx = attachments::store_bytes(r, "work", "om_doc", "feishu", "准入评估报告.docx", &docx_bytes, Match::exact()).unwrap();
        let (_, pv_docx) = preview_api(
            r,
            &q(&[("kind", "source_attachment"), ("domain", "work"), ("source_id", "om_doc"), ("attachment_id", &docx.sha256)]),
        )
        .unwrap();
        assert_eq!(pv_docx["viewer"].as_str(), Some("document"));
        assert!(pv_docx["text"].as_str().unwrap_or("").contains("准入评估结论：通过"));

        // XLSX structured sheets
        let xlsx_bytes = test_zip::build(
            &[
                ("[Content_Types].xml", b"<Types/>"),
                (
                    "xl/workbook.xml",
                    b"<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Summary\" r:id=\"rId1\"/></sheets></workbook>",
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    b"<Relationships><Relationship Id=\"rId1\" Target=\"worksheets/sheet1.xml\"/></Relationships>",
                ),
                ("xl/sharedStrings.xml", "<sst><si><t>指标</t></si><si><t>得分</t></si></sst>".as_bytes()),
                (
                    "xl/worksheets/sheet1.xml",
                    b"<worksheet><sheetData><row><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c></row><row><c r=\"A2\" t=\"inlineStr\"><is><t>SLA</t></is></c><c r=\"B2\"><v>99.9</v></c></row></sheetData></worksheet>",
                ),
            ],
            true,
        );
        let xlsx = attachments::store_bytes(r, "work", "om_xls", "feishu", "metrics.xlsx", &xlsx_bytes, Match::exact()).unwrap();
        let (_, pv_xlsx) = preview_api(
            r,
            &q(&[("kind", "source_attachment"), ("domain", "work"), ("source_id", "om_xls"), ("attachment_id", &xlsx.sha256)]),
        )
        .unwrap();
        assert_eq!(pv_xlsx["viewer"].as_str(), Some("spreadsheet"));
        assert_eq!(pv_xlsx["sheets"][0]["name"].as_str(), Some("Summary"));
        assert_eq!(pv_xlsx["sheets"][0]["rows"][0][0].as_str(), Some("指标"));
        assert_eq!(pv_xlsx["sheets"][0]["rows"][1][1].as_str(), Some("99.9"));

        // Quoted CSV
        let csv = attachments::store_bytes(
            r,
            "work",
            "om_csv",
            "feishu",
            "items.csv",
            "名称,备注\n\"供应商A,华南\",\"通过\"\"复核\"\"\"\n".as_bytes(),
            Match::exact(),
        )
        .unwrap();
        let (_, pv_csv) = preview_api(
            r,
            &q(&[("kind", "source_attachment"), ("domain", "work"), ("source_id", "om_csv"), ("attachment_id", &csv.sha256)]),
        )
        .unwrap();
        assert_eq!(pv_csv["viewer"].as_str(), Some("spreadsheet"));
        assert_eq!(pv_csv["sheets"][0]["rows"][1][0].as_str(), Some("供应商A,华南"));
        assert_eq!(pv_csv["sheets"][0]["rows"][1][1].as_str(), Some("通过\"复核\""));

        // Legacy OLE .doc
        let mut ole = OLE_MAGIC.to_vec();
        ole.extend_from_slice(&[0u8; 32]);
        let doc = attachments::store_bytes(r, "work", "om_old", "feishu", "legacy.doc", &ole, Match::exact()).unwrap();
        let (_, pv_doc) = preview_api(
            r,
            &q(&[("kind", "source_attachment"), ("domain", "work"), ("source_id", "om_old"), ("attachment_id", &doc.sha256)]),
        )
        .unwrap();
        assert_eq!((pv_doc["viewer"].as_str(), pv_doc["reason"].as_str()), (Some("unsupported"), Some("legacy_office")));
    }

    #[test]
    fn preview_xlsx_and_csv_stay_bounded_on_sparse_columns_and_large_rows_and_pdf_skips_eager_extract() {
        let root = root_with_domains(json!([{"id": "work", "inbox_dir": "inbox/work", "is_default": true}]));
        let r = root.path();

        // Adversarial sparse XLSX: cells at `A1`, `BH1` (col 60), `CA1` (col 79), and `XFD1` (col 16384) + 600 rows
        // must cap preview matrix strictly to 500 x 60 while reporting true `total_rows` and `total_cols`.
        let mut sheet_xml = String::from("<worksheet><sheetData>");
        sheet_xml.push_str("<row><c r=\"A1\" t=\"inlineStr\"><is><t>head</t></is></c><c r=\"BH1\" t=\"inlineStr\"><is><t>c60</t></is></c><c r=\"CA1\" t=\"inlineStr\"><is><t>c79</t></is></c><c r=\"XFD1\" t=\"inlineStr\"><is><t>far</t></is></c></row>");
        for row_idx in 2..=600 {
            sheet_xml.push_str(&format!(
                "<row><c r=\"A{row_idx}\"><v>{row_idx}</v></c></row>"
            ));
        }
        sheet_xml.push_str("</sheetData></worksheet>");
        let sparse_xlsx = test_zip::build(
            &[
                ("[Content_Types].xml", b"<Types/>"),
                (
                    "xl/workbook.xml",
                    b"<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sparse\" r:id=\"rId1\"/></sheets></workbook>",
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    b"<Relationships><Relationship Id=\"rId1\" Target=\"worksheets/sheet1.xml\"/></Relationships>",
                ),
                ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
            ],
            true,
        );
        let xlsx = attachments::store_bytes(r, "work", "om_sparse", "feishu", "sparse.xlsx", &sparse_xlsx, Match::exact()).unwrap();
        let (_, pv_xlsx) = preview_api(
            r,
            &q(&[("kind", "source_attachment"), ("domain", "work"), ("source_id", "om_sparse"), ("attachment_id", &xlsx.sha256)]),
        )
        .unwrap();
        let s0 = &pv_xlsx["sheets"][0];
        assert_eq!(s0["rows"].as_array().map(Vec::len), Some(PREVIEW_MAX_ROWS));
        assert_eq!(s0["rows"][0].as_array().map(Vec::len), Some(PREVIEW_MAX_COLS));
        assert_eq!(s0["total_rows"].as_u64(), Some(600));
        assert_eq!(s0["total_cols"].as_u64(), Some(16384));
        assert_eq!(s0["truncated"].as_bool(), Some(true));

        // Large CSV: 75 columns x 620 rows stays bounded at 500 x 60.
        let row_line = (0..75).map(|c| format!("c{c}")).collect::<Vec<_>>().join(",");
        let big_csv = std::iter::repeat_n(row_line.as_str(), 620).collect::<Vec<_>>().join("\n");
        let csv = attachments::store_bytes(r, "work", "om_bigcsv", "feishu", "big.csv", big_csv.as_bytes(), Match::exact()).unwrap();
        let (_, pv_csv) = preview_api(
            r,
            &q(&[("kind", "source_attachment"), ("domain", "work"), ("source_id", "om_bigcsv"), ("attachment_id", &csv.sha256)]),
        )
        .unwrap();
        let cs0 = &pv_csv["sheets"][0];
        assert_eq!(cs0["rows"].as_array().map(Vec::len), Some(PREVIEW_MAX_ROWS));
        assert_eq!(cs0["rows"][0].as_array().map(Vec::len), Some(PREVIEW_MAX_COLS));
        assert_eq!(cs0["total_rows"].as_u64(), Some(620));
        assert_eq!(cs0["total_cols"].as_u64(), Some(75));
        assert_eq!(cs0["truncated"].as_bool(), Some(true));

        // Default PDF preview returns O(1) metadata without eager text extraction.
        let pdf = attachments::store_bytes(r, "work", "om_pdf", "feishu", "spec.pdf", b"%PDF-1.7\nfake-body", Match::exact()).unwrap();
        let (_, pv_pdf) = preview_api(
            r,
            &q(&[("kind", "source_attachment"), ("domain", "work"), ("source_id", "om_pdf"), ("attachment_id", &pdf.sha256)]),
        )
        .unwrap();
        assert_eq!(pv_pdf["viewer"].as_str(), Some("pdf"));
        assert!(pv_pdf.get("text").is_none());
    }
}
