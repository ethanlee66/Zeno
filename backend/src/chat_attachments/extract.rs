//! Private re-exports and unit tests of [`crate::doc_extract`] for `chat_attachments`.
pub(super) use crate::doc_extract::{
    OLE_MAGIC, Ooxml, PdfText, ZIP_LIMITS, ZIP_MAGIC, decode_text, extract_ooxml, extract_pdf,
    validate_ooxml,
};
#[cfg(test)]
pub(super) use crate::doc_extract::{Zip, ZipLimits, column_index, test_zip};

#[cfg(test)]
mod tests {
    use super::*;
    use test_zip::build;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    const A: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

    #[cfg(unix)]
    #[test]
    fn pdftotext_fallback_maps_exit_codes() {
        use crate::doc_extract::extract_pdf_poppler;
        use std::os::unix::fs::PermissionsExt;
        use std::path::Path;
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
