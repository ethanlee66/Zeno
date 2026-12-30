//! Shared bounded document & spreadsheet extraction primitives for chat attachments and file preview:
//! text decoding (BOM / UTF-8 / GB18030), OOXML (docx / pptx / xlsx) via a size-capped zip reader, and PDF via
//! macOS PDFKit in a bounded `osascript` child, falling back to `pdftotext` or pure-Rust `lopdf`.
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::Path,
};

/// Zip-bomb fences, counted on bytes actually decompressed (declared sizes are attacker-controlled).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ZipLimits {
    pub entries: usize,
    pub per_entry: u64,
    pub total: u64,
}

pub(crate) const ZIP_LIMITS: ZipLimits = ZipLimits {
    entries: 2000,
    per_entry: 30 * 1024 * 1024,
    total: 100 * 1024 * 1024,
};

const PDF_TIMEOUT_SECS: f64 = 20.0;
const PDF_OPEN_FAILED: &str = "ZENO_PDF_OPEN_FAILED";
const PDF_LOPDF_MAX_CHARS: usize = 201_024;
/// Cap sparse tab padding in plain-text XLSX export so a single far-right cell (`XFD1`) cannot pad 16K tabs per row.
const XLSX_TEXT_MAX_COLS: usize = 512;
/// JXA run via `osascript -l JavaScript -e <script> <pdf path>`; prints the document text (empty when there is none).
const PDF_SCRIPT: &str = "ObjC.import('PDFKit');\nfunction run(argv) {\n  const d = $.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(argv[0]));\n  if (!d || d.isNil()) throw new Error('ZENO_PDF_OPEN_FAILED');\n  const s = d.string;\n  return (!s || s.isNil()) ? '' : s.js;\n}";

pub(crate) const OLE_MAGIC: &[u8] = &[0xD0, 0xCF, 17, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
pub(crate) const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BoundedSheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub total_cols: usize,
    pub truncated: bool,
}

/// Decodes a text file: BOM (UTF-8 / UTF-16LE / UTF-16BE), else strict UTF-8 without NULs, else GB18030 (a GBK
/// superset). `None` means it does not look like text.
pub(crate) fn decode_text(b: &[u8]) -> Option<String> {
    let decode = |enc: &'static encoding_rs::Encoding, body: &[u8]| {
        let (text, had_errors) = enc.decode_without_bom_handling(body);
        (!had_errors).then(|| text.into_owned())
    };
    let text = if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8(rest.to_vec()).ok()?
    } else if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        decode(encoding_rs::UTF_16LE, rest)?
    } else if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        decode(encoding_rs::UTF_16BE, rest)?
    } else if b.contains(&0) {
        return None;
    } else if let Ok(t) = std::str::from_utf8(b) {
        t.to_string()
    } else {
        // GB18030 maps most byte pairs, so also refuse control characters a real text file would not contain.
        let t = decode(encoding_rs::GB18030, b)?;
        if t.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0c' | '\x1b')) {
            return None;
        }
        t
    };
    (!text.contains('\0')).then_some(text)
}

pub(crate) enum Ooxml {
    Docx,
    Pptx,
    Xlsx,
}

impl Ooxml {
    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext {
            "docx" => Some(Self::Docx),
            "pptx" => Some(Self::Pptx),
            "xlsx" => Some(Self::Xlsx),
            _ => None,
        }
    }
    fn part_prefix(&self) -> &'static str {
        match self {
            Self::Docx => "word/",
            Self::Pptx => "ppt/",
            Self::Xlsx => "xl/",
        }
    }
}

pub(crate) struct Zip<'a> {
    archive: zip::ZipArchive<Cursor<&'a [u8]>>,
    limits: ZipLimits,
    used: u64,
}

impl<'a> Zip<'a> {
    pub(crate) fn open(bytes: &'a [u8], limits: ZipLimits) -> Result<Self, String> {
        let archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| "文件已损坏或不是有效的 Office 文档".to_string())?;
        if archive.len() > limits.entries {
            return Err("文档内部条目过多，无法解析".into());
        }
        Ok(Self { archive, limits, used: 0 })
    }
    fn names(&self) -> Vec<String> {
        self.archive
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect()
    }
    /// The entry's bytes, read through `take` so neither one entry nor the whole document can inflate past the caps.
    fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let mut entry = match self.archive.by_name(name) {
            Ok(e) => e,
            Err(zip::result::ZipError::FileNotFound) => return Ok(None),
            Err(_) => return Err("文档内容无法解压".into()),
        };
        let cap = self.limits.per_entry.min(self.limits.total.saturating_sub(self.used));
        let mut out = vec![];
        (&mut entry)
            .take(cap + 1)
            .read_to_end(&mut out)
            .map_err(|_| "文档内容无法解压".to_string())?;
        if out.len() as u64 > cap {
            return Err("文档解压后体积过大，无法解析".into());
        }
        self.used += out.len() as u64;
        Ok(Some(out))
    }
    fn read_xml(&mut self, name: &str) -> Result<Option<String>, String> {
        Ok(self.read(name)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }
}

/// OOXML sanity check (`[Content_Types].xml` plus the part folder that matches the extension).
pub(crate) fn validate_ooxml(bytes: &[u8], kind: &Ooxml) -> Result<(), String> {
    let zip = Zip::open(bytes, ZIP_LIMITS)?;
    let names = zip.names();
    let prefix = kind.part_prefix();
    if !names.iter().any(|n| n == "[Content_Types].xml") || !names.iter().any(|n| n.starts_with(prefix)) {
        return Err("文件内容与扩展名不符（不是有效的 Office 文档）".into());
    }
    Ok(())
}

pub(crate) fn extract_ooxml(bytes: &[u8], kind: &Ooxml, limits: ZipLimits) -> Result<String, String> {
    let mut zip = Zip::open(bytes, limits)?;
    match kind {
        Ooxml::Docx => {
            let xml = zip
                .read_xml("word/document.xml")?
                .ok_or("文档缺少正文（word/document.xml）")?;
            Ok(paragraph_text(&parse(&xml)?, "p", true))
        }
        Ooxml::Pptx => {
            let mut slides: Vec<(u32, String)> = zip
                .names()
                .into_iter()
                .filter_map(|n| {
                    let num = n
                        .strip_prefix("ppt/slides/slide")?
                        .strip_suffix(".xml")?
                        .parse::<u32>()
                        .ok()?;
                    Some((num, n))
                })
                .collect();
            slides.sort();
            let mut out = vec![];
            for (i, (_, name)) in slides.iter().enumerate() {
                let Some(xml) = zip.read_xml(name)? else { continue };
                out.push(format!("## 第{}页\n{}", i + 1, paragraph_text(&parse(&xml)?, "p", false)).trim_end().to_string());
            }
            Ok(out.join("\n\n"))
        }
        Ooxml::Xlsx => extract_xlsx_text(&mut zip),
    }
}

fn parse(xml: &str) -> Result<roxmltree::Document<'_>, String> {
    roxmltree::Document::parse(xml).map_err(|_| "文档 XML 无法解析".to_string())
}

/// One line per paragraph element (`para` local name): `t` text runs, `tab` → tab, `br` / `cr` → newline.
fn paragraph_text(doc: &roxmltree::Document, para: &str, keep_empty: bool) -> String {
    fn walk(node: roxmltree::Node, para: &str, cur: &mut String, lines: &mut Vec<String>, keep_empty: bool) {
        for child in node.children().filter(|c| c.is_element()) {
            match child.tag_name().name() {
                n if n == para => {
                    let mut line = String::new();
                    walk(child, para, &mut line, lines, keep_empty);
                    if keep_empty || !line.trim().is_empty() {
                        lines.push(line.trim_end().to_string());
                    }
                }
                "t" => cur.push_str(child.text().unwrap_or("")),
                "tab" => cur.push('\t'),
                "br" | "cr" => cur.push('\n'),
                _ => walk(child, para, cur, lines, keep_empty),
            }
        }
    }
    let (mut stray, mut lines) = (String::new(), vec![]);
    walk(doc.root(), para, &mut stray, &mut lines, keep_empty);
    if !stray.trim().is_empty() {
        lines.push(stray);
    }
    let text = lines.join("\n");
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for l in text.lines() {
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(l.trim_end());
        out.push('\n');
    }
    out.trim().to_string()
}

fn text_of(node: roxmltree::Node) -> String {
    node.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "t" && !n.ancestors().any(|a| a.tag_name().name() == "rPh"))
        .filter_map(|n| n.text())
        .collect()
}

pub(crate) fn column_index(cell_ref: &str) -> Option<usize> {
    let letters: String = cell_ref.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    Some(letters.bytes().fold(0usize, |acc, b| acc * 26 + (b.to_ascii_uppercase() - b'A' + 1) as usize) - 1)
}

type XlsxWorkbookParts = (Vec<String>, Vec<(String, String)>);

fn xlsx_workbook_parts(zip: &mut Zip) -> Result<XlsxWorkbookParts, String> {
    let shared: Vec<String> = match zip.read_xml("xl/sharedStrings.xml")? {
        Some(xml) => parse(&xml)?
            .root()
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "si")
            .map(text_of)
            .collect(),
        None => vec![],
    };
    let rels: HashMap<String, String> = match zip.read_xml("xl/_rels/workbook.xml.rels")? {
        Some(xml) => parse(&xml)?
            .root()
            .descendants()
            .filter(|n| n.tag_name().name() == "Relationship")
            .filter_map(|n| Some((n.attribute("Id")?.to_string(), n.attribute("Target")?.to_string())))
            .collect(),
        None => HashMap::new(),
    };
    let wb = zip.read_xml("xl/workbook.xml")?.ok_or("表格缺少 xl/workbook.xml")?;
    const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let sheets: Vec<(String, String)> = parse(&wb)?
        .root()
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "sheet")
        .enumerate()
        .map(|(i, n)| {
            let target = n
                .attribute((REL_NS, "id"))
                .and_then(|id| rels.get(id))
                .map(|t| match t.strip_prefix('/') {
                    Some(abs) => abs.to_string(),
                    None => format!("xl/{}", t.trim_start_matches("./")),
                })
                .unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", i + 1));
            (n.attribute("name").unwrap_or("").to_string(), target)
        })
        .collect();
    Ok((shared, sheets))
}

fn cell_text(c: roxmltree::Node<'_, '_>, shared: &[String]) -> String {
    let v = c
        .children()
        .find(|n| n.tag_name().name() == "v")
        .and_then(|n| n.text())
        .unwrap_or("");
    let raw = match c.attribute("t").unwrap_or("n") {
        "s" => v.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
        "inlineStr" => c.children().find(|n| n.tag_name().name() == "is").map(text_of).unwrap_or_default(),
        "b" => match v.trim() {
            "1" => "TRUE".into(),
            "0" => "FALSE".into(),
            o => o.into(),
        },
        _ => v.to_string(),
    };
    raw.replace(['\t', '\r', '\n'], " ")
}

/// Row-by-row TSV text extractor for LLM context (drops per-row `Vec<String>` immediately after joining).
fn extract_xlsx_text(zip: &mut Zip) -> Result<String, String> {
    let (shared, sheets) = xlsx_workbook_parts(zip)?;
    let mut out = vec![];
    for (name, path) in sheets {
        if path.contains("..") {
            continue;
        }
        let Some(xml) = zip.read_xml(&path)? else { continue };
        let doc = parse(&xml)?;
        let mut rows = vec![];
        for row in doc.root().descendants().filter(|n| n.is_element() && n.tag_name().name() == "row") {
            let mut cells: Vec<String> = vec![];
            for c in row.children().filter(|n| n.is_element() && n.tag_name().name() == "c") {
                let value = cell_text(c, &shared);
                let raw_col = c.attribute("r").and_then(column_index).filter(|i| *i < 16_384).unwrap_or(cells.len());
                if value.is_empty() && raw_col >= cells.len() {
                    continue;
                }
                let col = raw_col.min(XLSX_TEXT_MAX_COLS.saturating_sub(1).max(cells.len()));
                if col >= cells.len() {
                    cells.resize(col + 1, String::new());
                }
                cells[col] = value;
            }
            while cells.last().is_some_and(|c| c.is_empty()) {
                cells.pop();
            }
            if !cells.is_empty() {
                rows.push(cells.join("\t"));
            }
        }
        out.push(format!("## {name}\n{}", rows.join("\n")).trim_end().to_string());
    }
    Ok(out.join("\n\n"))
}

/// Bounded 2D grid extractor for spreadsheet preview: never allocates beyond `max_rows × max_cols` even on
/// sparse `XFD` columns (`col = 16383`) or 100K-row sheets, while accurately counting `total_rows` and `total_cols`.
pub(crate) fn extract_xlsx_bounded(
    bytes: &[u8],
    limits: ZipLimits,
    max_rows: usize,
    max_cols: usize,
) -> Result<Vec<BoundedSheet>, String> {
    validate_ooxml(bytes, &Ooxml::Xlsx)?;
    let mut zip = Zip::open(bytes, limits)?;
    let (shared, sheets) = xlsx_workbook_parts(&mut zip)?;
    let mut out = Vec::with_capacity(sheets.len());
    for (idx, (raw_name, path)) in sheets.into_iter().enumerate() {
        if path.contains("..") {
            continue;
        }
        let Some(xml) = zip.read_xml(&path)? else { continue };
        let doc = parse(&xml)?;
        let label = if raw_name.trim().is_empty() {
            format!("Sheet{}", idx + 1)
        } else {
            raw_name
        };
        let mut kept_rows: Vec<Vec<String>> = Vec::new();
        let mut total_rows = 0usize;
        let mut total_cols = 0usize;

        for row in doc.root().descendants().filter(|n| n.is_element() && n.tag_name().name() == "row") {
            let keep_row = total_rows < max_rows;
            let mut cells: Vec<String> = Vec::new();
            let mut next_col = 0usize;
            let mut row_max_non_empty_col: Option<usize> = None;

            for c in row.children().filter(|n| n.is_element() && n.tag_name().name() == "c") {
                let col = c
                    .attribute("r")
                    .and_then(column_index)
                    .filter(|i| *i < 16_384)
                    .unwrap_or(next_col);
                next_col = col + 1;
                let val = cell_text(c, &shared);
                if !val.is_empty() {
                    row_max_non_empty_col = Some(row_max_non_empty_col.map_or(col, |m| m.max(col)));
                }
                if keep_row && col < max_cols && (!val.is_empty() || col < cells.len()) {
                    if col >= cells.len() {
                        cells.resize(col + 1, String::new());
                    }
                    cells[col] = val;
                }
            }

            let Some(last_non_empty_col) = row_max_non_empty_col else {
                continue;
            };
            total_rows += 1;
            total_cols = total_cols.max(last_non_empty_col + 1);
            if keep_row {
                while cells.last().is_some_and(|c| c.is_empty()) {
                    cells.pop();
                }
                kept_rows.push(cells);
            }
        }

        let truncated = total_rows > max_rows || total_cols > max_cols;
        out.push(BoundedSheet {
            name: label,
            rows: kept_rows,
            total_rows,
            total_cols,
            truncated,
        });
    }
    Ok(out)
}

pub(crate) enum PdfText {
    Text(String),
    OpenFailed,
    Unavailable,
}

/// PDF text via PDFKit (`osascript`), else `pdftotext`, else pure-Rust `lopdf` fallback.
pub(crate) fn extract_pdf(root: &Path, path: &Path) -> PdfText {
    match extract_pdf_pdfkit(root, path) {
        PdfText::Unavailable => match extract_pdf_poppler(root, path) {
            PdfText::Unavailable => extract_pdf_lopdf(path),
            done => done,
        },
        done => done,
    }
}

fn extract_pdf_pdfkit(root: &Path, path: &Path) -> PdfText {
    let osascript = Path::new("/usr/bin/osascript");
    if !osascript.is_file() {
        return PdfText::Unavailable;
    }
    let args = vec![
        osascript.to_string_lossy().into_owned(),
        "-l".into(),
        "JavaScript".into(),
        "-e".into(),
        PDF_SCRIPT.into(),
        path.to_string_lossy().into_owned(),
    ];
    let out = crate::base::runtime::run(root, &args, PDF_TIMEOUT_SECS, None, None);
    if out.code == 0 {
        PdfText::Text(out.stdout.strip_suffix('\n').unwrap_or(&out.stdout).to_string())
    } else if out.stderr.contains(PDF_OPEN_FAILED) {
        PdfText::OpenFailed
    } else {
        PdfText::Unavailable
    }
}

pub(crate) fn extract_pdf_poppler(root: &Path, path: &Path) -> PdfText {
    let dirs = crate::base::runtime::cli_search_paths(root);
    let Some(bin) = crate::base::platform::resolve_in_dirs("pdftotext", &dirs) else {
        return PdfText::Unavailable;
    };
    let args = vec![
        bin.to_string_lossy().into_owned(),
        "-q".into(),
        "-enc".into(),
        "UTF-8".into(),
        path.to_string_lossy().into_owned(),
        "-".into(),
    ];
    let out = crate::base::runtime::run(root, &args, PDF_TIMEOUT_SECS, None, None);
    match out.code {
        0 => PdfText::Text(out.stdout.trim_end_matches(['\n', '\u{c}']).to_string()),
        1 | 3 => PdfText::OpenFailed,
        _ => PdfText::Unavailable,
    }
}

fn extract_pdf_lopdf(path: &Path) -> PdfText {
    const MAX_PAGES: usize = 200;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let path = path.to_path_buf();
    let res = std::panic::catch_unwind(move || {
        let Ok(doc) = lopdf::Document::load(&path) else {
            return PdfText::OpenFailed;
        };
        if doc.is_encrypted() {
            return PdfText::OpenFailed;
        }
        let mut out = String::new();
        let mut chars = 0usize;
        let mut pages_read = 0usize;
        for page_num in doc.get_pages().keys().copied().take(MAX_PAGES) {
            if std::time::Instant::now() >= deadline {
                return if out.is_empty() { PdfText::Unavailable } else { PdfText::Text(out) };
            }
            if let Ok(text) = doc.extract_text(&[page_num]) {
                let chunk = text.trim_end_matches(['\n', '\u{c}']);
                if !chunk.is_empty() {
                    if !out.is_empty() {
                        out.push('\n');
                        chars += 1;
                    }
                    out.push_str(chunk);
                    chars += chunk.chars().count();
                }
            }
            pages_read += 1;
            if chars >= PDF_LOPDF_MAX_CHARS {
                break;
            }
        }
        if pages_read == 0 {
            PdfText::Text(String::new())
        } else {
            PdfText::Text(out)
        }
    });
    res.unwrap_or(PdfText::Unavailable)
}

#[cfg(test)]
pub(crate) mod test_zip {
    use std::io::Write;
    /// A stored/deflated zip built in-test from `(name, bytes)` entries.
    pub fn build(entries: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let method = if deflate { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
        let opts = zip::write::SimpleFileOptions::default().compression_method(method);
        for (name, bytes) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap().into_inner()
    }
}
