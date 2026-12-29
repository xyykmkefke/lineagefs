use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use thiserror::Error;

use crate::model::{ContainerKind, UnpackedContent};
use crate::util::{extension_lower, is_office_extension, is_pdf_extension, is_text_extension, truncate_chars};

pub const MAX_UNPACKED_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_ENTRY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ZIP_ENTRIES: usize = 4096;
pub const MAX_TEXT_CHARS: usize = 64 * 1024;

#[derive(Debug, Error)]
pub enum ContainerError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip error: {0}")]
    Zip(String),
    #[error("pdf error: {0}")]
    Pdf(String),
}

/// Unpack a file's semantic payload in memory. Never touches the original file.
pub fn unpack_file(path: &Path) -> Result<UnpackedContent, ContainerError> {
    let ext = extension_lower(path);
    let bytes = std::fs::read(path)?;
    Ok(unpack_bytes(&ext, &bytes))
}

/// Unpack bytes according to extension. For Office/EPUB/PDF the compressed
/// container is decoded first; FastCDC must never run on raw ZIP/PDF bytes.
pub fn unpack_bytes(ext: &str, bytes: &[u8]) -> UnpackedContent {
    let ext = ext.to_ascii_lowercase();
    if is_office_extension(&ext) {
        match unpack_zip_container(&ext, bytes) {
            Ok(c) => return c,
            Err(_) => {
                return UnpackedContent {
                    payload: bytes.to_vec(),
                    text: String::new(),
                    kind: ContainerKind::Plain,
                    page_count: 0,
                    sheet_count: 0,
                    payload_kind: "raw_fallback".to_string(),
                };
            }
        }
    }
    if is_pdf_extension(&ext) {
        return unpack_pdf(bytes);
    }
    let text = if is_text_extension(&ext) || looks_like_text(bytes) {
        truncate_chars(&String::from_utf8_lossy(bytes), MAX_TEXT_CHARS)
    } else {
        String::new()
    };
    UnpackedContent {
        payload: bytes.to_vec(),
        text,
        kind: ContainerKind::Plain,
        page_count: 0,
        sheet_count: 0,
        payload_kind: "raw".to_string(),
    }
}

fn looks_like_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let sample = &bytes[..bytes.len().min(4096)];
    if sample.contains(&0) {
        return false;
    }
    let printable = sample
        .iter()
        .filter(|b| **b == b'\n' || **b == b'\r' || **b == b'\t' || (**b >= 0x20 && **b < 0x7f) || **b >= 0x80)
        .count();
    printable * 100 / sample.len() > 92
}

fn unpack_zip_container(ext: &str, bytes: &[u8]) -> Result<UnpackedContent, ContainerError> {
    let cursor = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).map_err(|e| ContainerError::Zip(e.to_string()))?;
    let len = archive.len().min(MAX_ZIP_ENTRIES);
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total = 0usize;
    for i in 0..len {
        let mut file = match archive.by_index(i) {
            Ok(f) => f,
            Err(_) => continue,
        };
        let name = file.name().replace('\\', "/");
        if file.size() as usize > MAX_ENTRY_BYTES {
            continue;
        }
        let mut buf = Vec::new();
        let mut limited = (&mut file).take(MAX_ENTRY_BYTES as u64);
        if limited.read_to_end(&mut buf).is_err() {
            continue;
        }
        total += buf.len();
        entries.push((name, buf));
        if total >= MAX_UNPACKED_BYTES {
            break;
        }
    }

    let mut payload: Vec<u8> = Vec::new();
    let mut text = String::new();
    let mut page_count = 0u32;
    let mut sheet_count = 0u32;
    let mut payload_kind = String::new();
    let mut kind = ContainerKind::Plain;

    match ext {
        "docx" => {
            kind = ContainerKind::Docx;
            payload_kind = "docx_xml".to_string();
            let mut selected: Vec<&(String, Vec<u8>)> = entries
                .iter()
                .filter(|(n, _)| {
                    n == "word/document.xml"
                        || n.starts_with("word/header")
                        || n.starts_with("word/footer")
                        || n == "word/footnotes.xml"
                        || n == "word/endnotes.xml"
                        || n == "word/comments.xml"
                })
                .collect();
            selected.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, data) in selected {
                append_payload(&mut payload, name.as_bytes(), data);
                let xml = String::from_utf8_lossy(data);
                let t = extract_docx_text(&xml);
                if !t.trim().is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&t);
                }
            }
        }
        "xlsx" => {
            kind = ContainerKind::Xlsx;
            payload_kind = "xlsx_xml".to_string();
            let shared = entries
                .iter()
                .find(|(n, _)| n == "xl/sharedStrings.xml")
                .map(|(_, d)| parse_shared_strings(&String::from_utf8_lossy(d)))
                .unwrap_or_default();
            let mut sheets: Vec<&(String, Vec<u8>)> = entries
                .iter()
                .filter(|(n, _)| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
                .collect();
            sheets.sort_by(|a, b| a.0.cmp(&b.0));
            sheet_count = sheets.len() as u32;
            for (name, data) in entries.iter().filter(|(n, _)| {
                n == "xl/workbook.xml" || n == "xl/sharedStrings.xml" || n.starts_with("xl/worksheets/sheet")
            }) {
                append_payload(&mut payload, name.as_bytes(), data);
            }
            for (name, data) in sheets {
                let xml = String::from_utf8_lossy(data);
                let rows = extract_xlsx_rows(&xml, &shared, 200);
                if !rows.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&format!("## {}\n", name));
                    text.push_str(&rows.join("\n"));
                }
            }
        }
        "pptx" => {
            kind = ContainerKind::Pptx;
            payload_kind = "pptx_xml".to_string();
            let mut slides: Vec<&(String, Vec<u8>)> = entries
                .iter()
                .filter(|(n, _)| {
                    (n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
                        || (n.starts_with("ppt/notesSlides/") && n.ends_with(".xml"))
                })
                .collect();
            slides.sort_by(|a, b| a.0.cmp(&b.0));
            page_count = entries
                .iter()
                .filter(|(n, _)| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
                .count() as u32;
            for (name, data) in slides {
                append_payload(&mut payload, name.as_bytes(), data);
                let xml = String::from_utf8_lossy(data);
                let t = extract_xml_text(&xml, &["a:t"]);
                if !t.trim().is_empty() {
                    if !text.is_empty() {
                        text.push_str("\n\x0c\n");
                    }
                    text.push_str(&t);
                }
            }
        }
        "epub" => {
            kind = ContainerKind::Epub;
            payload_kind = "epub_xml".to_string();
            let mut docs: Vec<&(String, Vec<u8>)> = entries
                .iter()
                .filter(|(n, _)| {
                    let l = n.to_ascii_lowercase();
                    l.ends_with(".xhtml")
                        || l.ends_with(".html")
                        || l.ends_with(".htm")
                        || l.ends_with(".xml")
                        || l.ends_with(".opf")
                        || l.ends_with(".ncx")
                })
                .collect();
            docs.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, data) in docs {
                append_payload(&mut payload, name.as_bytes(), data);
                let xml = String::from_utf8_lossy(data);
                let t = extract_xml_text(&xml, &[]);
                if !t.trim().is_empty() {
                    if !text.is_empty() {
                        text.push_str("\n\x0c\n");
                    }
                    text.push_str(&t);
                }
            }
            page_count = text.matches('\x0c').count() as u32 + 1;
        }
        _ => {}
    }

    if payload.is_empty() {
        // Container had no recognizable semantic entries; fall back to raw bytes.
        payload = bytes.to_vec();
        payload_kind = "raw_fallback".to_string();
    }
    text = truncate_chars(&text, MAX_TEXT_CHARS);
    Ok(UnpackedContent {
        payload,
        text,
        kind,
        page_count,
        sheet_count,
        payload_kind,
    })
}

fn append_payload(payload: &mut Vec<u8>, name: &[u8], data: &[u8]) {
    if payload.len() >= MAX_UNPACKED_BYTES {
        return;
    }
    payload.extend_from_slice(b"\n<!-- ");
    payload.extend_from_slice(name);
    payload.extend_from_slice(b" -->\n");
    let remaining = MAX_UNPACKED_BYTES.saturating_sub(payload.len());
    payload.extend_from_slice(&data[..data.len().min(remaining)]);
}

fn unpack_pdf(bytes: &[u8]) -> UnpackedContent {
    let mut payload: Vec<u8> = Vec::new();
    let mut text = String::new();
    let mut page_count = 0u32;
    let mut payload_kind = "pdf_streams".to_string();

    match lopdf::Document::load_mem(bytes) {
        Ok(doc) => {
            let pages = doc.get_pages();
            page_count = pages.len() as u32;
            let mut page_numbers: Vec<u32> = pages.keys().copied().collect();
            page_numbers.sort_unstable();
            let mut page_texts: Vec<String> = Vec::new();
            for p in &page_numbers {
                let t = doc.extract_text(&[*p]).unwrap_or_default();
                page_texts.push(t.trim().to_string());
            }
            text = page_texts.join("\n\x0c\n");

            // Decompressed content streams are the semantic payload for FastCDC.
            let mut stream_count = 0usize;
            for (_id, obj) in doc.objects.iter() {
                if let lopdf::Object::Stream(stream) = obj {
                    if let Ok(data) = stream.decompressed_content_with_limit(MAX_ENTRY_BYTES) {
                        if payload.len() + data.len() > MAX_UNPACKED_BYTES {
                            break;
                        }
                        payload.extend_from_slice(b"\n<!-- stream -->\n");
                        payload.extend_from_slice(&data);
                        stream_count += 1;
                    }
                }
            }
            if payload.is_empty() {
                payload = bytes.to_vec();
                payload_kind = "pdf_raw_fallback".to_string();
            } else {
                payload_kind = format!("pdf_streams:{stream_count}");
            }
            if text.trim().is_empty() {
                text = extract_pdf_literal_strings(&payload);
            }
        }
        Err(_) => {
            payload = bytes.to_vec();
            payload_kind = "pdf_raw_fallback".to_string();
            text = extract_pdf_literal_strings(bytes);
        }
    }

    UnpackedContent {
        payload,
        text: truncate_chars(&text, MAX_TEXT_CHARS),
        kind: ContainerKind::Pdf,
        page_count,
        sheet_count: 0,
        payload_kind,
    }
}

fn extract_pdf_literal_strings(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\((?:\\.|[^\\()])*\)").unwrap());
    let mut out = String::new();
    for m in re.find_iter(&s) {
        let raw = &m.as_str()[1..m.as_str().len() - 1];
        let decoded = raw
            .replace("\\(", "(")
            .replace("\\)", ")")
            .replace("\\\\", "\\")
            .replace("\\n", "\n")
            .replace("\\r", "\r")
            .replace("\\t", "\t");
        if decoded.chars().any(|c| c.is_alphanumeric()) {
            out.push_str(&decoded);
            out.push(' ');
        }
        if out.len() > MAX_TEXT_CHARS * 2 {
            break;
        }
    }
    out
}

fn decode_xml_entities(s: &str) -> String {
    let mut out = s
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    if out.contains("&#") {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"&#(x[0-9a-fA-F]+|[0-9]+);").unwrap());
        out = re
            .replace_all(&out, |caps: &regex::Captures| {
                let v = &caps[1];
                let code = if let Some(hex) = v.strip_prefix('x') {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    v.parse::<u32>().ok()
                };
                code.and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_default()
            })
            .into_owned();
    }
    out
}

fn extract_docx_text(xml: &str) -> String {
    let mut s = xml.to_string();
    for (from, to) in [
        ("</w:p>", "\n"),
        ("</w:tr>", "\n"),
        ("</w:tc>", "\t"),
        ("<w:tab/>", "\t"),
        ("<w:br/>", "\n"),
        ("<w:cr/>", "\n"),
    ] {
        s = s.replace(from, to);
    }
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let re = TAG_RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    let stripped = re.replace_all(&s, "");
    let decoded = decode_xml_entities(&stripped);
    collapse_lines(&decoded)
}

fn extract_xml_text(xml: &str, _tags: &[&str]) -> String {
    let mut s = xml.to_string();
    for (from, to) in [
        ("</w:p>", "\n"),
        ("</a:p>", "\n"),
        ("</p>", "\n"),
        ("</div>", "\n"),
        ("</h1>", "\n"),
        ("</h2>", "\n"),
        ("</h3>", "\n"),
        ("</li>", "\n"),
        ("</tr>", "\n"),
        ("</td>", "\t"),
        ("</th>", "\t"),
        ("<br/>", "\n"),
        ("<br />", "\n"),
    ] {
        s = s.replace(from, to);
    }
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let re = TAG_RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    let stripped = re.replace_all(&s, "");
    let decoded = decode_xml_entities(&stripped);
    collapse_lines(&decoded)
}

fn collapse_lines(s: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in s.lines() {
        let line = line.trim();
        if line.is_empty() {
            blank += 1;
            if blank <= 1 && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        blank = 0;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
    }
    out.trim().to_string()
}

fn parse_shared_strings(xml: &str) -> Vec<String> {
    static SI_RE: OnceLock<Regex> = OnceLock::new();
    static T_RE: OnceLock<Regex> = OnceLock::new();
    let si_re = SI_RE.get_or_init(|| Regex::new(r"(?s)<si[^>]*>(.*?)</si>").unwrap());
    let t_re = T_RE.get_or_init(|| Regex::new(r"(?s)<t[^>]*>(.*?)</t>").unwrap());
    let mut out = Vec::new();
    for caps in si_re.captures_iter(xml) {
        let inner = &caps[1];
        let mut s = String::new();
        for t in t_re.captures_iter(inner) {
            s.push_str(&decode_xml_entities(&t[1]));
        }
        out.push(s);
    }
    out
}

fn extract_xlsx_rows(xml: &str, shared: &[String], max_rows: usize) -> Vec<String> {
    static ROW_RE: OnceLock<Regex> = OnceLock::new();
    static CELL_RE: OnceLock<Regex> = OnceLock::new();
    static V_RE: OnceLock<Regex> = OnceLock::new();
    static T_RE: OnceLock<Regex> = OnceLock::new();
    static R_RE: OnceLock<Regex> = OnceLock::new();
    static TYPE_RE: OnceLock<Regex> = OnceLock::new();
    let row_re = ROW_RE.get_or_init(|| Regex::new(r"(?s)<row[^>]*>(.*?)</row>").unwrap());
    let cell_re = CELL_RE.get_or_init(|| Regex::new(r#"(?s)<c([^>]*)>(.*?)</c>"#).unwrap());
    let v_re = V_RE.get_or_init(|| Regex::new(r"(?s)<v[^>]*>(.*?)</v>").unwrap());
    let t_re = T_RE.get_or_init(|| Regex::new(r"(?s)<t[^>]*>(.*?)</t>").unwrap());
    let r_re = R_RE.get_or_init(|| Regex::new(r#"r="([A-Z]+)[0-9]+""#).unwrap());
    let type_re = TYPE_RE.get_or_init(|| Regex::new(r#"t="([^"]+)""#).unwrap());

    let mut rows = Vec::new();
    for rc in row_re.captures_iter(xml).take(max_rows) {
        let row_inner = &rc[1];
        let mut cells: Vec<(usize, String)> = Vec::new();
        for cc in cell_re.captures_iter(row_inner) {
            let attrs = &cc[1];
            let inner = &cc[2];
            let col = r_re
                .captures(attrs)
                .and_then(|c| col_index(&c[1]))
                .unwrap_or(cells.len());
            let ty = type_re.captures(attrs).map(|c| c[1].to_string()).unwrap_or_default();
            let value = if ty == "s" {
                v_re
                    .captures(inner)
                    .and_then(|c| c[1].trim().parse::<usize>().ok())
                    .and_then(|i| shared.get(i).cloned())
                    .unwrap_or_default()
            } else if ty == "inlineStr" {
                t_re
                    .captures(inner)
                    .map(|c| decode_xml_entities(&c[1]))
                    .unwrap_or_default()
            } else {
                v_re
                    .captures(inner)
                    .map(|c| decode_xml_entities(c[1].trim()))
                    .unwrap_or_default()
            };
            cells.push((col, value));
        }
        if cells.is_empty() {
            continue;
        }
        let max_col = cells.iter().map(|(c, _)| *c).max().unwrap_or(0);
        let mut row = vec![String::new(); max_col + 1];
        for (c, v) in cells {
            if c < row.len() {
                row[c] = v;
            }
        }
        rows.push(row.join("\t"));
    }
    rows
}

fn col_index(letters: &str) -> Option<usize> {
    let mut n = 0usize;
    for ch in letters.chars() {
        if !ch.is_ascii_uppercase() {
            return None;
        }
        n = n * 26 + (ch as usize - 'A' as usize + 1);
    }
    n.checked_sub(1)
}

/// Parse a CSV/TSV text into at most `max_rows` rows for QuickLook.
pub fn parse_delimited_rows(text: &str, delimiter: char, max_rows: usize) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for line in text.lines().take(max_rows) {
        let mut row = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if in_quotes && chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = !in_quotes;
                }
            } else if c == delimiter && !in_quotes {
                row.push(std::mem::take(&mut cur));
            } else {
                cur.push(c);
            }
        }
        row.push(cur);
        rows.push(row);
    }
    rows
}

/// Build a minimal valid PDF with a FlateDecode content stream. Used by tests
/// and the benchmark corpus generator.
pub fn build_minimal_pdf(text: &str) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    let escaped = text
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)");
    let content = format!("BT /F1 18 Tf 72 720 Td ({escaped}) Tj ET");
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(content.as_bytes()).unwrap();
    let compressed = encoder.finish().unwrap();

    let mut pdf: Vec<u8> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut push_obj = |pdf: &mut Vec<u8>, body: &[u8]| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(body);
    };
    push_obj(&mut pdf, b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    push_obj(&mut pdf, b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
    push_obj(
        &mut pdf,
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n",
    );
    push_obj(
        &mut pdf,
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
    );
    offsets.push(pdf.len());
    pdf.extend_from_slice(
        format!(
            "5 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n",
            compressed.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&compressed);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            offsets.len() + 1,
            xref_pos
        )
        .as_bytes(),
    );
    pdf
}

/// Build a minimal DOCX archive with the given plain text.
pub fn build_minimal_docx(text: &str) -> Vec<u8> {
    let mut paragraphs = String::new();
    for line in text.lines() {
        paragraphs.push_str(&format!(
            "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
            xml_escape(line)
        ));
    }
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{paragraphs}</w:body></w:document>"#
    );
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    build_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("word/document.xml", document.as_bytes()),
    ])
}

/// Build a minimal XLSX archive with rows of strings.
pub fn build_minimal_xlsx(rows: &[Vec<String>]) -> Vec<u8> {
    let mut sheet_rows = String::new();
    for (r, row) in rows.iter().enumerate() {
        sheet_rows.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, val) in row.iter().enumerate() {
            let cell = format!("{}{}", col_letters(c), r + 1);
            sheet_rows.push_str(&format!(
                "<c r=\"{cell}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                xml_escape(val)
            ));
        }
        sheet_rows.push_str("</row>");
    }
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_rows}</sheetData></worksheet>"#
    );
    let workbook = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let wb_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    build_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

/// Build a minimal PPTX archive with one slide.
pub fn build_minimal_pptx(text: &str) -> Vec<u8> {
    let slide = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:bodyPr/><a:p><a:r><a:t>{}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
        xml_escape(text)
    );
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#;
    let pres = r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#;
    let pres_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    build_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("ppt/presentation.xml", pres.as_bytes()),
        ("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()),
        ("ppt/slides/slide1.xml", slide.as_bytes()),
    ])
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn col_letters(mut idx: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    out.iter().rev().collect()
}

pub fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod;
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, opts).unwrap();
            use std::io::Write;
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docx_unpacks_xml_not_zip_bytes() {
        let docx = build_minimal_docx("Hello LineageFS 血缘");
        let out = unpack_bytes("docx", &docx);
        assert_eq!(out.kind, ContainerKind::Docx);
        assert!(out.payload.starts_with(b"\n<!-- word/document.xml -->"));
        assert!(out.text.contains("Hello LineageFS 血缘"));
        assert_ne!(out.payload, docx);
    }

    #[test]
    fn xlsx_unpacks_rows() {
        let xlsx = build_minimal_xlsx(&[
            vec!["name".into(), "value".into()],
            vec!["alpha".into(), "42".into()],
        ]);
        let out = unpack_bytes("xlsx", &xlsx);
        assert_eq!(out.kind, ContainerKind::Xlsx);
        assert_eq!(out.sheet_count, 1);
        assert!(out.text.contains("name\tvalue"));
        assert!(out.text.contains("alpha\t42"));
    }

    #[test]
    fn pdf_unpacks_flate_stream_text() {
        let pdf = build_minimal_pdf("LineageFS PDF payload");
        let out = unpack_bytes("pdf", &pdf);
        assert_eq!(out.kind, ContainerKind::Pdf);
        assert_eq!(out.page_count, 1);
        assert!(out.text.contains("LineageFS PDF payload"));
        assert!(out.payload_kind.starts_with("pdf_streams"));
    }

    #[test]
    fn single_punctuation_change_keeps_high_chunk_overlap() {
        use crate::chunking::{chunk_hashes, content_overlap};
        let a = build_minimal_docx(&"The quick brown fox jumps over the lazy dog. ".repeat(80));
        let b = build_minimal_docx(&format!(
            "{}!",
            "The quick brown fox jumps over the lazy dog. ".repeat(80)
        ));
        let ua = unpack_bytes("docx", &a);
        let ub = unpack_bytes("docx", &b);
        let ha = chunk_hashes(&ua.payload);
        let hb = chunk_hashes(&ub.payload);
        let overlap = content_overlap(&ha, &hb);
        assert!(overlap > 0.6, "overlap was {overlap}");
    }
}
