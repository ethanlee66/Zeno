//! Text extraction for Ask Zeno document attachments: text decoding (BOM / UTF-8 / GB18030), OOXML (docx / pptx /
//! xlsx) via a size-capped zip reader, and PDF via macOS PDFKit in a bounded `osascript` child, falling back to
//! poppler's `pdftotext` (Linux, or when PDFKit fails) when it is on the CLI search path.
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::Path,
};

/// Zip-bomb fences, counted on bytes actually decompressed (declared sizes are attacker-controlled).
#[derive(Clone, Copy, Debug)]
pub(super) struct ZipLimits { pub entries: usize, pub per_entry: u64, pub total: u64 }
pub(super) const ZIP_LIMITS: ZipLimits = ZipLimits { entries: 2000, per_entry: 30 * 1024 * 1024, total: 100 * 1024 * 1024 };
const PDF_TIMEOUT_SECS: f64 = 20.0;
const PDF_OPEN_FAILED: &str = "ZENO_PDF_OPEN_FAILED";
/// JXA run via `osascript -l JavaScript -e <script> <pdf path>`; prints the document text (empty when there is none).
const PDF_SCRIPT: &str = "ObjC.import('PDFKit');\nfunction run(argv) {\n  const d = $.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(argv[0]));\n  if (!d || d.isNil()) throw new Error('ZENO_PDF_OPEN_FAILED');\n  const s = d.string;\n  return (!s || s.isNil()) ? '' : s.js;\n}";

pub(super) const OLE_MAGIC: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
pub(super) const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

/// Decodes a text file: BOM (UTF-8 / UTF-16LE / UTF-16BE), else strict UTF-8 without NULs, else GB18030 (a GBK
/// superset). `None` means it does not look like text.
pub(super) fn decode_text(b: &[u8]) -> Option<String> {
    let decode = |enc: &'static encoding_rs::Encoding, body: &[u8]| {
        let (text, had_errors) = enc.decode_without_bom_handling(body);
        (!had_errors).then(|| text.into_owned())
    };
    let text = if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) { String::from_utf8(rest.to_vec()).ok()? }
        else if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) { decode(encoding_rs::UTF_16LE, rest)? }
        else if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) { decode(encoding_rs::UTF_16BE, rest)? }
        else if b.contains(&0) { return None; }
        else if let Ok(t) = std::str::from_utf8(b) { t.to_string() }
        else {
            // GB18030 maps most byte pairs, so also refuse control characters a real text file would not contain.
            let t = decode(encoding_rs::GB18030, b)?;
            if t.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0c' | '\x1b')) { return None; }
            t
        };
    (!text.contains('\0')).then_some(text)
}

pub(super) enum Ooxml { Docx, Pptx, Xlsx }
impl Ooxml {
    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext { "docx" => Some(Self::Docx), "pptx" => Some(Self::Pptx), "xlsx" => Some(Self::Xlsx), _ => None }
    }
    fn part_prefix(&self) -> &'static str { match self { Self::Docx => "word/", Self::Pptx => "ppt/", Self::Xlsx => "xl/" } }
}

struct Zip<'a> { archive: zip::ZipArchive<Cursor<&'a [u8]>>, limits: ZipLimits, used: u64 }

impl<'a> Zip<'a> {
    fn open(bytes: &'a [u8], limits: ZipLimits) -> Result<Self, String> {
        let archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "文件已损坏或不是有效的 Office 文档".to_string())?;
        if archive.len() > limits.entries { return Err("文档内部条目过多，无法解析".into()); }
        Ok(Self { archive, limits, used: 0 })
    }
    fn names(&self) -> Vec<String> { self.archive.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect() }
    /// The entry's bytes, read through `take` so neither one entry nor the whole document can inflate past the caps.
    fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let mut entry = match self.archive.by_name(name) {
            Ok(e) => e,
            Err(zip::result::ZipError::FileNotFound) => return Ok(None),
            Err(_) => return Err("文档内容无法解压".into()),
        };
        let cap = self.limits.per_entry.min(self.limits.total.saturating_sub(self.used));
        let mut out = vec![];
        (&mut entry).take(cap + 1).read_to_end(&mut out).map_err(|_| "文档内容无法解压".to_string())?;
        if out.len() as u64 > cap { return Err("文档解压后体积过大，无法解析".into()); }
        self.used += out.len() as u64;
        Ok(Some(out))
    }
    fn read_xml(&mut self, name: &str) -> Result<Option<String>, String> {
        Ok(self.read(name)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }
}

/// OOXML sanity check (`[Content_Types].xml` plus the part folder that matches the extension).
pub(super) fn validate_ooxml(bytes: &[u8], kind: &Ooxml) -> Result<(), String> {
    let zip = Zip::open(bytes, ZIP_LIMITS)?;
    let names = zip.names();
    let prefix = kind.part_prefix();
    if !names.iter().any(|n| n == "[Content_Types].xml") || !names.iter().any(|n| n.starts_with(prefix)) {
        return Err("文件内容与扩展名不符（不是有效的 Office 文档）".into());
    }
    Ok(())
}

pub(super) fn extract_ooxml(bytes: &[u8], kind: &Ooxml, limits: ZipLimits) -> Result<String, String> {
    let mut zip = Zip::open(bytes, limits)?;
    match kind {
        Ooxml::Docx => {
            let xml = zip.read_xml("word/document.xml")?.ok_or("文档缺少正文（word/document.xml）")?;
            Ok(paragraph_text(&parse(&xml)?, "p", true))
        }
        Ooxml::Pptx => {
            let mut slides: Vec<(u32, String)> = zip.names().into_iter().filter_map(|n| {
                let num = n.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse::<u32>().ok()?;
                Some((num, n))
            }).collect();
            slides.sort();
            let mut out = vec![];
            for (i, (_, name)) in slides.iter().enumerate() {
                let Some(xml) = zip.read_xml(name)? else { continue };
                out.push(format!("## 第{}页\n{}", i + 1, paragraph_text(&parse(&xml)?, "p", false)).trim_end().to_string());
            }
            Ok(out.join("\n\n"))
        }
        Ooxml::Xlsx => extract_xlsx(&mut zip),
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
                    if keep_empty || !line.trim().is_empty() { lines.push(line.trim_end().to_string()); }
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
    if !stray.trim().is_empty() { lines.push(stray); }
    let text = lines.join("\n");
    // Collapse runs of blank paragraphs.
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for l in text.lines() {
        if l.trim().is_empty() { blank += 1; if blank > 1 { continue; } } else { blank = 0; }
        out.push_str(l.trim_end());
        out.push('\n');
    }
    out.trim().to_string()
}

fn text_of(node: roxmltree::Node) -> String {
    // Phonetic runs (`rPh`) repeat the reading of East Asian text; skip them.
    node.descendants().filter(|n| n.is_element() && n.tag_name().name() == "t" && !n.ancestors().any(|a| a.tag_name().name() == "rPh"))
        .filter_map(|n| n.text()).collect()
}

fn column_index(cell_ref: &str) -> Option<usize> {
    let letters: String = cell_ref.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() || letters.len() > 3 { return None; }
    Some(letters.bytes().fold(0usize, |acc, b| acc * 26 + (b.to_ascii_uppercase() - b'A' + 1) as usize) - 1)
}

fn extract_xlsx(zip: &mut Zip) -> Result<String, String> {
    let shared: Vec<String> = match zip.read_xml("xl/sharedStrings.xml")? {
        Some(xml) => parse(&xml)?.root().descendants().filter(|n| n.is_element() && n.tag_name().name() == "si").map(text_of).collect(),
        None => vec![],
    };
    let rels: HashMap<String, String> = match zip.read_xml("xl/_rels/workbook.xml.rels")? {
        Some(xml) => parse(&xml)?.root().descendants().filter(|n| n.tag_name().name() == "Relationship")
            .filter_map(|n| Some((n.attribute("Id")?.to_string(), n.attribute("Target")?.to_string()))).collect(),
        None => HashMap::new(),
    };
    let wb = zip.read_xml("xl/workbook.xml")?.ok_or("表格缺少 xl/workbook.xml")?;
    const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let sheets: Vec<(String, String)> = parse(&wb)?.root().descendants().filter(|n| n.is_element() && n.tag_name().name() == "sheet").enumerate()
        .map(|(i, n)| {
            let target = n.attribute((REL_NS, "id")).and_then(|id| rels.get(id)).map(|t| match t.strip_prefix('/') {
                Some(abs) => abs.to_string(),
                None => format!("xl/{}", t.trim_start_matches("./")),
            }).unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", i + 1));
            (n.attribute("name").unwrap_or("").to_string(), target)
        }).collect();
    let mut out = vec![];
    for (name, path) in sheets {
        if path.contains("..") { continue; }
        let Some(xml) = zip.read_xml(&path)? else { continue };
        let doc = parse(&xml)?;
        let mut rows = vec![];
        for row in doc.root().descendants().filter(|n| n.is_element() && n.tag_name().name() == "row") {
            let mut cells: Vec<String> = vec![];
            for c in row.children().filter(|n| n.is_element() && n.tag_name().name() == "c") {
                let v = c.children().find(|n| n.tag_name().name() == "v").and_then(|n| n.text()).unwrap_or("");
                let value = match c.attribute("t").unwrap_or("n") {
                    "s" => v.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
                    "inlineStr" => c.children().find(|n| n.tag_name().name() == "is").map(text_of).unwrap_or_default(),
                    "b" => match v.trim() { "1" => "TRUE".into(), "0" => "FALSE".into(), o => o.into() },
                    _ => v.to_string(),
                };
                let col = c.attribute("r").and_then(column_index).filter(|i| *i < 16_384).unwrap_or(cells.len());
                if col >= cells.len() { cells.resize(col + 1, String::new()); }
                cells[col] = value.replace(['\t', '\r', '\n'], " ");
            }
            while cells.last().is_some_and(|c| c.is_empty()) { cells.pop(); }
            if !cells.is_empty() { rows.push(cells.join("\t")); }
        }
        out.push(format!("## {name}\n{}", rows.join("\n")).trim_end().to_string());
    }
    Ok(out.join("\n\n"))
}

pub(super) enum PdfText { Text(String), OpenFailed, Unavailable }

/// PDF text via PDFKit (`osascript`), else `pdftotext`, else pure-Rust `lopdf` fallback.
/// `Unavailable` means no extractor could run; `OpenFailed` means the PDF is unreadable or encrypted.
pub(super) fn extract_pdf(root: &Path, path: &Path) -> PdfText {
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
    if !osascript.is_file() { return PdfText::Unavailable; }
    let args = vec![osascript.to_string_lossy().into_owned(), "-l".into(), "JavaScript".into(), "-e".into(), PDF_SCRIPT.into(), path.to_string_lossy().into_owned()];
    let out = crate::runtime::run(root, &args, PDF_TIMEOUT_SECS, None, None);
    if out.code == 0 { PdfText::Text(out.stdout.strip_suffix('\n').unwrap_or(&out.stdout).to_string()) }
    else if out.stderr.contains(PDF_OPEN_FAILED) { PdfText::OpenFailed }
    else { PdfText::Unavailable }
}

/// poppler `pdftotext -enc UTF-8 <pdf> -`: exit 1 = cannot open, 3 = permission (encrypted) → `OpenFailed`.
fn extract_pdf_poppler(root: &Path, path: &Path) -> PdfText {
    let dirs = crate::runtime::cli_search_paths(root);
    let Some(bin) = crate::platform::resolve_in_dirs("pdftotext", &dirs) else {
        return PdfText::Unavailable;
    };
    let args = vec![bin.to_string_lossy().into_owned(), "-q".into(), "-enc".into(), "UTF-8".into(), path.to_string_lossy().into_owned(), "-".into()];
    let out = crate::runtime::run(root, &args, PDF_TIMEOUT_SECS, None, None);
    match out.code {
        0 => PdfText::Text(out.stdout.trim_end_matches(['\n', '\u{c}']).to_string()),
        1 | 3 => PdfText::OpenFailed,
        _ => PdfText::Unavailable,
    }
}

/// Pure-Rust PDF text fallback (used on Windows and Linux environments without `pdftotext`).
/// Bounded by wall-clock deadline, page cap, char cap, and `catch_unwind` so malformed/huge PDFs cannot hang or crash.
fn extract_pdf_lopdf(path: &Path) -> PdfText {
    const MAX_PAGES: usize = 200;
    const MAX_CHARS: usize = super::TEXT_MAX_CHARS + 1024;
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
            if chars >= MAX_CHARS {
                break;
            }
        }
        if pages_read == 0 { PdfText::Text(String::new()) } else { PdfText::Text(out) }
    });
    res.unwrap_or(PdfText::Unavailable)
}

#[cfg(test)]
pub(super) mod test_zip {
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

#[cfg(test)]
mod tests {
    use super::*;
    use test_zip::build;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    const A: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

    #[cfg(unix)]
    #[test]
    fn pdftotext_fallback_maps_exit_codes() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let (r, bin) = (root.path(), root.path().join("bin"));
        std::fs::create_dir_all(&bin).unwrap();
        crate::util::write_json(&r.join("config/runtime.json"), &serde_json::json!({"extra_path": [bin.to_string_lossy()]})).unwrap();
        let tool = bin.join("pdftotext");
        let fake = |body: &str| {
            std::fs::write(&tool, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        fake(r#"[ "$1 $2 $3 $5" = "-q -enc UTF-8 -" ] && printf 'Hello Zeno\n\f'"#);
        assert!(matches!(extract_pdf_poppler(r, Path::new("/x.pdf")), PdfText::Text(t) if t == "Hello Zeno"));
        fake("exit 3");
        assert!(matches!(extract_pdf_poppler(r, Path::new("/x.pdf")), PdfText::OpenFailed));
        fake("exit 99");
        assert!(matches!(extract_pdf_poppler(r, Path::new("/x.pdf")), PdfText::Unavailable));
    }

    #[test]
    fn text_decoding_handles_boms_utf8_and_gbk() {
        assert_eq!(decode_text("名称,数量\n苹果,3\n".as_bytes()).unwrap(), "名称,数量\n苹果,3\n");
        assert_eq!(decode_text(b"\xEF\xBB\xBFhi").unwrap(), "hi");
        let (gbk, _, _) = encoding_rs::GBK.encode("名称,数量\n苹果,3\n");
        assert!(std::str::from_utf8(&gbk).is_err());
        assert_eq!(decode_text(&gbk).unwrap(), "名称,数量\n苹果,3\n");
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("中a".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain("中a".encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!((decode_text(&le).unwrap().as_str(), decode_text(&be).unwrap().as_str()), ("中a", "中a"));
        assert!(decode_text(b"abc\0def").is_none(), "NUL means binary");
        assert!(decode_text(&[0x89, 0x50, 0x4E, 0x47, 0x01, 0x02, 0xFF, 0xFE, 0x80]).is_none());
        assert!(decode_text(OLE_MAGIC).is_none());
    }

    #[test]
    fn docx_paragraphs_tabs_and_breaks() {
        let doc = format!(r#"<w:document {W}><w:body><w:p><w:r><w:t>标题</w:t></w:r></w:p><w:p><w:r><w:t>甲</w:t><w:tab/><w:t xml:space="preserve">乙 </w:t><w:br/><w:t>丙</w:t></w:r><w:r><w:delText>删掉</w:delText><w:instrText>PAGE</w:instrText></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>单元格</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#);
        let z = build(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", doc.as_bytes())], true);
        validate_ooxml(&z, &Ooxml::Docx).unwrap();
        assert!(validate_ooxml(&z, &Ooxml::Xlsx).is_err(), "extension must agree with the parts");
        assert!(validate_ooxml(&build(&[("word/document.xml", doc.as_bytes())], false), &Ooxml::Docx).is_err(), "needs [Content_Types].xml");
        assert_eq!(extract_ooxml(&z, &Ooxml::Docx, ZIP_LIMITS).unwrap(), "标题\n甲\t乙\n丙\n单元格");
    }

    #[test]
    fn pptx_slides_in_numeric_order() {
        let slide = |t: &str| format!(r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" {A}><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p><a:p><a:r><a:t>要点</a:t></a:r><a:br/><a:r><a:t>二</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#);
        let (s1, s2, s10) = (slide("一"), slide("二"), slide("十"));
        let z = build(&[("[Content_Types].xml", b"<Types/>"), ("ppt/slides/slide10.xml", s10.as_bytes()), ("ppt/slides/slide2.xml", s2.as_bytes()), ("ppt/slides/slide1.xml", s1.as_bytes()), ("ppt/slides/_rels/slide1.xml.rels", b"<x/>")], true);
        validate_ooxml(&z, &Ooxml::Pptx).unwrap();
        assert_eq!(extract_ooxml(&z, &Ooxml::Pptx, ZIP_LIMITS).unwrap(), "## 第1页\n一\n要点\n二\n\n## 第2页\n二\n要点\n二\n\n## 第3页\n十\n要点\n二");
    }

    #[test]
    fn xlsx_sheets_rows_and_cell_types() {
        let ns = r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
        let wb = format!(r#"<workbook {ns}><sheets><sheet name="销售" sheetId="1" r:id="rId1"/><sheet name="汇总" sheetId="2" r:id="rId2"/></sheets></workbook>"#);
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#;
        let sst = format!(r#"<sst {ns}><si><t>产品</t></si><si><r><t>数</t></r><r><t>量</t></r><rPh><t>すう</t></rPh></si></sst>"#);
        let s1 = format!(r#"<worksheet {ns}><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>苹果</t></is></c><c r="B2" s="3"><v>3.5</v></c><c r="D2" t="str"><f>B2*2</f><v>7</v></c></row><row r="3"/><row r="4"><c r="B4" t="b"><v>1</v></c></row></sheetData></worksheet>"#);
        let s2 = format!(r#"<worksheet {ns}><sheetData><row><c><v>42</v></c><c t="e"><v>#DIV/0!</v></c></row></sheetData></worksheet>"#);
        let z = build(&[("[Content_Types].xml", b"<Types/>"), ("xl/workbook.xml", wb.as_bytes()), ("xl/_rels/workbook.xml.rels", rels.as_bytes()), ("xl/sharedStrings.xml", sst.as_bytes()), ("xl/worksheets/sheet1.xml", s1.as_bytes()), ("xl/worksheets/sheet2.xml", s2.as_bytes()), ("xl/styles.xml", b"<styleSheet/>")], true);
        validate_ooxml(&z, &Ooxml::Xlsx).unwrap();
        assert_eq!(extract_ooxml(&z, &Ooxml::Xlsx, ZIP_LIMITS).unwrap(), "## 销售\n产品\t数量\n苹果\t3.5\t\t7\n\tTRUE\n\n## 汇总\n42\t#DIV/0!");
    }

    #[test]
    fn zip_bombs_hit_entry_and_byte_caps() {
        let zeros = vec![0u8; 2 * 1024 * 1024];
        let doc = [b"<w:document>".as_slice(), &zeros].concat();
        let z = build(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", &doc)], true);
        assert!(z.len() < 64 * 1024, "compresses well");
        let small = ZipLimits { entries: 2000, per_entry: 1024 * 1024, total: 100 * 1024 * 1024 };
        assert!(extract_ooxml(&z, &Ooxml::Docx, small).unwrap_err().contains("体积过大"));
        let tiny_total = ZipLimits { entries: 2000, per_entry: 30 * 1024 * 1024, total: 1024 };
        assert!(extract_ooxml(&z, &Ooxml::Docx, tiny_total).unwrap_err().contains("体积过大"));
        let few = ZipLimits { entries: 1, ..ZIP_LIMITS };
        assert!(extract_ooxml(&z, &Ooxml::Docx, few).unwrap_err().contains("条目过多"));
        assert!(Zip::open(b"PK\x03\x04garbage", ZIP_LIMITS).is_err());
    }

    #[test]
    fn column_letters() {
        assert_eq!([column_index("A1"), column_index("Z9"), column_index("AA3"), column_index("1")], [Some(0), Some(25), Some(26), None]);
    }
}
