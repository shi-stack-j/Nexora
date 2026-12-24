use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
use flate2::read::{DeflateDecoder, ZlibDecoder};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;

pub const MAX_DOCUMENT_BYTES: usize = 10 * 1024 * 1024; // 10 MiB raw file
pub const MAX_UNCOMPRESSED_ENTRY_BYTES: usize = 5 * 1024 * 1024; // 5 MiB per XML / PDF stream
pub const MAX_EXTRACTED_CHARS: usize = 250_000; // cap stored extracted text

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentFileType {
    Pdf,
    Docx,
    Txt,
}

impl DocumentFileType {
    pub fn as_ext(&self) -> &'static str {
        match self {
            DocumentFileType::Pdf => "pdf",
            DocumentFileType::Docx => "docx",
            DocumentFileType::Txt => "txt",
        }
    }

    pub fn from_file_name(file_name: &str) -> Result<Self, String> {
        let lower = file_name.trim().to_ascii_lowercase();
        if lower.ends_with(".pdf") {
            Ok(DocumentFileType::Pdf)
        } else if lower.ends_with(".docx") {
            Ok(DocumentFileType::Docx)
        } else if lower.ends_with(".txt") {
            Ok(DocumentFileType::Txt)
        } else {
            Err("Unsupported file type. Please upload a PDF, DOCX, or TXT file.".to_string())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractionStatus {
    Succeeded,
    Empty,
    NeedsOcr,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionOutcome {
    pub file_type: DocumentFileType,
    pub status: ExtractionStatus,
    pub text: String,
    pub char_count: usize,
    pub error: Option<String>,
    pub truncated: bool,
}

/// Validates extension, size, non-emptiness, and extracts plain text locally.
/// Never logs document content.
pub fn extract_document_text(file_name: &str, bytes: &[u8]) -> Result<ExtractionOutcome, String> {
    let file_type = DocumentFileType::from_file_name(file_name)?;
    if bytes.is_empty() {
        return Ok(ExtractionOutcome {
            file_type,
            status: ExtractionStatus::Empty,
            text: String::new(),
            char_count: 0,
            error: Some("The uploaded file is empty (0 bytes).".to_string()),
            truncated: false,
        });
    }
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(format!(
            "File exceeds the maximum allowed size of {} MB.",
            MAX_DOCUMENT_BYTES / (1024 * 1024)
        ));
    }

    let raw_outcome = match file_type {
        DocumentFileType::Txt => extract_txt(bytes),
        DocumentFileType::Docx => extract_docx(bytes),
        DocumentFileType::Pdf => extract_pdf(bytes),
    };

    match raw_outcome {
        Ok((text, had_images)) => {
            let normalized = normalize_extracted_text(&text);
            if normalized.is_empty() {
                if file_type == DocumentFileType::Pdf && had_images {
                    return Ok(ExtractionOutcome {
                        file_type,
                        status: ExtractionStatus::NeedsOcr,
                        text: String::new(),
                        char_count: 0,
                        error: Some(
                            "No extractable text found in this PDF. It appears to be a scanned or image-only document; OCR is not enabled in this version. Please paste the text manually or upload a text-based PDF, DOCX, or TXT file."
                                .to_string(),
                        ),
                        truncated: false,
                    });
                }
                return Ok(ExtractionOutcome {
                    file_type,
                    status: ExtractionStatus::Empty,
                    text: String::new(),
                    char_count: 0,
                    error: Some("No readable text could be extracted from this file.".to_string()),
                    truncated: false,
                });
            }

            let mut truncated = false;
            let final_text = if normalized.chars().count() > MAX_EXTRACTED_CHARS {
                truncated = true;
                normalized.chars().take(MAX_EXTRACTED_CHARS).collect()
            } else {
                normalized
            };
            let char_count = final_text.chars().count();
            Ok(ExtractionOutcome {
                file_type,
                status: ExtractionStatus::Succeeded,
                text: final_text,
                char_count,
                error: if truncated {
                    Some(format!(
                        "Extracted text was capped at {} characters.",
                        MAX_EXTRACTED_CHARS
                    ))
                } else {
                    None
                },
                truncated,
            })
        }
        Err(err) => Ok(ExtractionOutcome {
            file_type,
            status: ExtractionStatus::Failed,
            text: String::new(),
            char_count: 0,
            error: Some(err),
            truncated: false,
        }),
    }
}

pub fn normalize_extracted_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(65_536));
    let mut blank_run = 0u32;
    let normalized_nl = input.replace("\r\n", "\n").replace('\r', "\n");

    for raw_line in normalized_nl.split('\n') {
        let trimmed = raw_line
            .trim_matches(|c: char| c == ' ' || c == '\t' || c == '\u{00A0}' || c == '\u{FEFF}');
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run == 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
        }
    }
    out.trim().to_string()
}

// ---------------------------------------------------------------------------
// TXT extraction
// ---------------------------------------------------------------------------

fn extract_txt(bytes: &[u8]) -> Result<(String, bool), String> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (decoded, _, _) = UTF_16LE.decode(&bytes[2..]);
        return Ok((decoded.into_owned(), false));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (decoded, _, _) = UTF_16BE.decode(&bytes[2..]);
        return Ok((decoded.into_owned(), false));
    }

    // Reject obvious binary files disguised as .txt
    let sample = &bytes[..bytes.len().min(4096)];
    let nul_count = sample.iter().filter(|&&b| b == 0).count();
    if nul_count > 0 && nul_count * 10 > sample.len() {
        return Err("File appears to be binary rather than plain text.".to_string());
    }

    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(utf8) = std::str::from_utf8(stripped) {
        return Ok((utf8.to_string(), false));
    }

    let (decoded, _, _) = WINDOWS_1252.decode(stripped);
    Ok((decoded.into_owned(), false))
}

// ---------------------------------------------------------------------------
// DOCX extraction (safe bounded ZIP reader + quick-xml)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ZipEntry {
    name: String,
    compression_method: u16,
    flags: u16,
    compressed_size: u64,
    local_header_offset: u64,
}

fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    let b = data.get(off..off + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn parse_zip_central_directory(bytes: &[u8]) -> Result<Vec<ZipEntry>, String> {
    if bytes.len() < 22 || !bytes.starts_with(b"PK\x03\x04") {
        return Err("Invalid DOCX file (missing ZIP signature).".to_string());
    }

    // Find End of Central Directory (EOCD) record near end of archive.
    let search_start = bytes.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    let mut i = bytes.len().saturating_sub(22);
    loop {
        if read_u32_le(bytes, i) == Some(0x0605_4b50) {
            eocd_pos = Some(i);
            break;
        }
        if i == search_start {
            break;
        }
        i -= 1;
    }

    let eocd = eocd_pos.ok_or_else(|| "Invalid DOCX archive (missing directory).".to_string())?;
    let entry_count = read_u16_le(bytes, eocd + 10)
        .ok_or_else(|| "Invalid DOCX archive (truncated EOCD).".to_string())?
        as usize;
    let cd_offset = read_u32_le(bytes, eocd + 16)
        .ok_or_else(|| "Invalid DOCX archive (truncated EOCD).".to_string())?
        as usize;

    let mut entries = Vec::new();
    let mut pos = cd_offset;
    for _ in 0..entry_count.min(4096) {
        if read_u32_le(bytes, pos) != Some(0x0201_4b50) {
            break;
        }
        let flags = read_u16_le(bytes, pos + 8).ok_or("Corrupted DOCX central directory.")?;
        let compression_method =
            read_u16_le(bytes, pos + 10).ok_or("Corrupted DOCX central directory.")?;
        let compressed_size =
            read_u32_le(bytes, pos + 20).ok_or("Corrupted DOCX central directory.")? as u64;
        let name_len =
            read_u16_le(bytes, pos + 28).ok_or("Corrupted DOCX central directory.")? as usize;
        let extra_len =
            read_u16_le(bytes, pos + 30).ok_or("Corrupted DOCX central directory.")? as usize;
        let comment_len =
            read_u16_le(bytes, pos + 32).ok_or("Corrupted DOCX central directory.")? as usize;
        let local_header_offset =
            read_u32_le(bytes, pos + 42).ok_or("Corrupted DOCX central directory.")? as u64;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let name_bytes = bytes
            .get(name_start..name_end)
            .ok_or("Corrupted DOCX filename entry.")?;
        let name = String::from_utf8_lossy(name_bytes).to_string();

        entries.push(ZipEntry {
            name,
            compression_method,
            flags,
            compressed_size,
            local_header_offset,
        });

        pos = name_end
            .saturating_add(extra_len)
            .saturating_add(comment_len);
    }

    Ok(entries)
}

fn read_zip_entry(bytes: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, String> {
    if (entry.flags & 0x0001) != 0 {
        return Err("Encrypted DOCX files are not supported.".to_string());
    }
    let off = entry.local_header_offset as usize;
    if read_u32_le(bytes, off) != Some(0x0403_4b50) {
        return Err("Corrupted DOCX local file header.".to_string());
    }
    let name_len = read_u16_le(bytes, off + 26).ok_or("Truncated DOCX header.")? as usize;
    let extra_len = read_u16_le(bytes, off + 28).ok_or("Truncated DOCX header.")? as usize;
    let data_start = off
        .checked_add(30)
        .and_then(|v| v.checked_add(name_len))
        .and_then(|v| v.checked_add(extra_len))
        .ok_or("Invalid DOCX entry offset.")?;
    let comp_size = entry.compressed_size as usize;
    let data_end = data_start
        .checked_add(comp_size)
        .ok_or("Invalid DOCX entry size.")?;
    let compressed = bytes
        .get(data_start..data_end)
        .ok_or("Truncated DOCX entry payload.")?;

    match entry.compression_method {
        0 => {
            if compressed.len() > MAX_UNCOMPRESSED_ENTRY_BYTES {
                return Err("DOCX content exceeds safety limit.".to_string());
            }
            Ok(compressed.to_vec())
        }
        8 => {
            let mut decoder =
                DeflateDecoder::new(compressed).take((MAX_UNCOMPRESSED_ENTRY_BYTES + 1) as u64);
            let mut out = Vec::new();
            decoder
                .read_to_end(&mut out)
                .map_err(|e| format!("Failed to decompress DOCX content: {}", e))?;
            if out.len() > MAX_UNCOMPRESSED_ENTRY_BYTES {
                return Err("DOCX decompressed XML exceeds safety limit.".to_string());
            }
            Ok(out)
        }
        other => Err(format!("Unsupported DOCX compression method ({}).", other)),
    }
}

fn decode_xml_entity(raw: &str) -> Option<String> {
    match raw {
        "amp" => Some("&".to_string()),
        "lt" => Some("<".to_string()),
        "gt" => Some(">".to_string()),
        "quot" => Some("\"".to_string()),
        "apos" => Some("'".to_string()),
        other => {
            if let Some(hex) = other
                .strip_prefix("#x")
                .or_else(|| other.strip_prefix("#X"))
            {
                let code = u32::from_str_radix(hex, 16).ok()?;
                char::from_u32(code).map(|c| c.to_string())
            } else if let Some(dec) = other.strip_prefix('#') {
                let code = dec.parse::<u32>().ok()?;
                char::from_u32(code).map(|c| c.to_string())
            } else {
                None
            }
        }
    }
}

fn is_local_name(full: &[u8], expected: &[u8]) -> bool {
    if full == expected {
        return true;
    }
    if let Some(pos) = full.iter().rposition(|&b| b == b':') {
        return &full[pos + 1..] == expected;
    }
    false
}

fn extract_docx_xml_text(xml_bytes: &[u8]) -> Result<String, String> {
    let xml = String::from_utf8_lossy(xml_bytes);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(false);

    let mut out = String::new();
    let mut in_text_node = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name().as_ref().as_bytes().to_vec();
                if is_local_name(&name, b"t") {
                    in_text_node = true;
                } else if is_local_name(&name, b"tab") {
                    out.push('\t');
                } else if is_local_name(&name, b"br") || is_local_name(&name, b"cr") {
                    out.push('\n');
                }
            }
            Ok(Event::Empty(e)) => {
                let name = e.name().as_ref().as_bytes().to_vec();
                if is_local_name(&name, b"tab") {
                    out.push('\t');
                } else if is_local_name(&name, b"br") || is_local_name(&name, b"cr") {
                    out.push('\n');
                } else if is_local_name(&name, b"p") && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name().as_ref().as_bytes().to_vec();
                if is_local_name(&name, b"t") {
                    in_text_node = false;
                } else if is_local_name(&name, b"p")
                    || is_local_name(&name, b"tr")
                    || is_local_name(&name, b"li")
                {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                } else if is_local_name(&name, b"tc")
                    && !out.ends_with('\n')
                    && !out.ends_with(' ')
                    && !out.is_empty()
                {
                    out.push_str("  ");
                }
            }
            Ok(Event::Text(e)) if in_text_node => {
                out.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(e)) if in_text_node => {
                if let Some(decoded) = decode_xml_entity(e.as_ref()) {
                    out.push_str(&decoded);
                }
            }
            Ok(Event::CData(e)) if in_text_node => {
                out.push_str(e.as_ref());
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(format!("Failed to parse DOCX XML content: {}", err));
            }
            _ => {}
        }
        if out.len() > MAX_EXTRACTED_CHARS * 4 {
            break;
        }
    }

    Ok(out)
}

fn extract_docx(bytes: &[u8]) -> Result<(String, bool), String> {
    let entries = parse_zip_central_directory(bytes)?;
    let doc_entry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("word/document.xml"))
        .ok_or_else(|| "Invalid DOCX file (missing word/document.xml).".to_string())?;

    let mut sections = Vec::new();

    // Include header text if present (often holds candidate name/contact info in resumes).
    let mut headers: Vec<&ZipEntry> = entries
        .iter()
        .filter(|e| {
            let lower = e.name.to_ascii_lowercase();
            lower.starts_with("word/header") && lower.ends_with(".xml")
        })
        .collect();
    headers.sort_by(|a, b| a.name.cmp(&b.name));
    for header in headers {
        if let Ok(xml) = read_zip_entry(bytes, header) {
            if let Ok(text) = extract_docx_xml_text(&xml) {
                let t = text.trim();
                if !t.is_empty() {
                    sections.push(t.to_string());
                }
            }
        }
    }

    let doc_xml = read_zip_entry(bytes, doc_entry)?;
    let doc_text = extract_docx_xml_text(&doc_xml)?;
    if !doc_text.trim().is_empty() {
        sections.push(doc_text);
    }

    Ok((sections.join("\n\n"), false))
}

// ---------------------------------------------------------------------------
// PDF extraction (pure Rust + flate2, supports FlateDecode, ASCIIHex, ASCII85,
// ToUnicode CMaps, literal/hex strings, Tj/TJ/'/" text operators)
// ---------------------------------------------------------------------------

fn find_subslice(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() || needle.len() > haystack.len() - from {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle, 0).is_some()
}

fn parse_pdf_filters(dict: &[u8]) -> Vec<String> {
    let Some(pos) = find_subslice(dict, b"/Filter", 0) else {
        return Vec::new();
    };
    let mut i = pos + 7;
    while i < dict.len() && dict[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= dict.len() {
        return Vec::new();
    }
    let mut filters = Vec::new();
    if dict[i] == b'[' {
        i += 1;
        while i < dict.len() && dict[i] != b']' {
            if dict[i] == b'/' {
                let start = i + 1;
                let mut end = start;
                while end < dict.len()
                    && !dict[end].is_ascii_whitespace()
                    && !matches!(dict[end], b'/' | b']' | b'[' | b'>' | b'<')
                {
                    end += 1;
                }
                filters.push(String::from_utf8_lossy(&dict[start..end]).to_string());
                i = end;
            } else {
                i += 1;
            }
        }
    } else if dict[i] == b'/' {
        let start = i + 1;
        let mut end = start;
        while end < dict.len()
            && !dict[end].is_ascii_whitespace()
            && !matches!(dict[end], b'/' | b'>' | b'<' | b'[' | b']')
        {
            end += 1;
        }
        filters.push(String::from_utf8_lossy(&dict[start..end]).to_string());
    }
    filters
}

fn decode_ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut nibbles = Vec::with_capacity(data.len());
    for &b in data {
        if b == b'>' {
            break;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        if let Some(val) = (b as char).to_digit(16) {
            nibbles.push(val as u8);
        }
    }
    let mut out = Vec::with_capacity(nibbles.len().div_ceil(2));
    let mut idx = 0;
    while idx < nibbles.len() {
        let hi = nibbles[idx];
        let lo = nibbles.get(idx + 1).copied().unwrap_or(0);
        out.push((hi << 4) | lo);
        idx += 2;
    }
    out
}

fn decode_ascii85(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut group = Vec::with_capacity(5);
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        i += 1;
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'~' {
            break;
        }
        if b == b'z' && group.is_empty() {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&b) {
            continue;
        }
        group.push((b - b'!') as u32);
        if group.len() == 5 {
            let mut val: u64 = 0;
            for &g in &group {
                val = val * 85 + g as u64;
            }
            if val <= u32::MAX as u64 {
                out.extend_from_slice(&(val as u32).to_be_bytes());
            }
            group.clear();
        }
        if out.len() > MAX_UNCOMPRESSED_ENTRY_BYTES {
            return None;
        }
    }
    if !group.is_empty() {
        let orig_len = group.len();
        while group.len() < 5 {
            group.push(84);
        }
        let mut val: u64 = 0;
        for &g in &group {
            val = val * 85 + g as u64;
        }
        let bytes = (val.min(u32::MAX as u64) as u32).to_be_bytes();
        out.extend_from_slice(&bytes[..orig_len.saturating_sub(1)]);
    }
    Some(out)
}

fn decode_flate(data: &[u8]) -> Option<Vec<u8>> {
    let trimmed = {
        let mut end = data.len();
        while end > 0 && matches!(data[end - 1], b'\n' | b'\r') {
            end -= 1;
        }
        &data[..end]
    };

    let mut out = Vec::new();
    let mut zlib = ZlibDecoder::new(trimmed).take((MAX_UNCOMPRESSED_ENTRY_BYTES + 1) as u64);
    if zlib.read_to_end(&mut out).is_ok()
        && !out.is_empty()
        && out.len() <= MAX_UNCOMPRESSED_ENTRY_BYTES
    {
        return Some(out);
    }

    out.clear();
    let mut raw = DeflateDecoder::new(trimmed).take((MAX_UNCOMPRESSED_ENTRY_BYTES + 1) as u64);
    if raw.read_to_end(&mut out).is_ok()
        && !out.is_empty()
        && out.len() <= MAX_UNCOMPRESSED_ENTRY_BYTES
    {
        return Some(out);
    }
    None
}

fn decode_pdf_stream(dict: &[u8], raw: &[u8]) -> Option<Vec<u8>> {
    let filters = parse_pdf_filters(dict);
    if filters.is_empty() {
        return Some(raw.to_vec());
    }
    let mut current = raw.to_vec();
    for filter in filters {
        match filter.as_str() {
            "FlateDecode" | "Fl" => {
                current = decode_flate(&current)?;
            }
            "ASCIIHexDecode" | "AHx" => {
                current = decode_ascii_hex(&current);
            }
            "ASCII85Decode" | "A85" => {
                current = decode_ascii85(&current)?;
            }
            _ => return None,
        }
        if current.len() > MAX_UNCOMPRESSED_ENTRY_BYTES {
            return None;
        }
    }
    Some(current)
}

fn decode_hex_bytes(hex_str: &str) -> Vec<u8> {
    decode_ascii_hex(hex_str.as_bytes())
}

fn decode_utf16_be_lossy(bytes: &[u8]) -> String {
    let (decoded, _, _) = UTF_16BE.decode(bytes);
    decoded.into_owned()
}

fn parse_tounicode_cmap(data: &[u8], map: &mut HashMap<Vec<u8>, String>) {
    let text = String::from_utf8_lossy(data);
    let mut in_bfchar = false;
    let mut in_bfrange = false;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.ends_with("beginbfchar") {
            in_bfchar = true;
            continue;
        }
        if line.ends_with("endbfchar") {
            in_bfchar = false;
            continue;
        }
        if line.ends_with("beginbfrange") {
            in_bfrange = true;
            continue;
        }
        if line.ends_with("endbfrange") {
            in_bfrange = false;
            continue;
        }

        if in_bfchar {
            let tokens = extract_angle_hex_tokens(line);
            if tokens.len() >= 2 {
                let src = decode_hex_bytes(&tokens[0]);
                let dst_bytes = decode_hex_bytes(&tokens[1]);
                if !src.is_empty() && !dst_bytes.is_empty() {
                    map.insert(src, decode_utf16_be_lossy(&dst_bytes));
                }
            }
        } else if in_bfrange {
            let tokens = extract_angle_hex_tokens(line);
            if tokens.len() >= 3 && !line.contains('[') {
                let start = decode_hex_bytes(&tokens[0]);
                let end = decode_hex_bytes(&tokens[1]);
                let dst = decode_hex_bytes(&tokens[2]);
                if start.len() == end.len() && (start.len() == 1 || start.len() == 2) {
                    let s_val = if start.len() == 1 {
                        start[0] as u32
                    } else {
                        u16::from_be_bytes([start[0], start[1]]) as u32
                    };
                    let e_val = if end.len() == 1 {
                        end[0] as u32
                    } else {
                        u16::from_be_bytes([end[0], end[1]]) as u32
                    };
                    let mut d_val = if dst.len() == 2 {
                        u16::from_be_bytes([dst[0], dst[1]]) as u32
                    } else if dst.len() == 1 {
                        dst[0] as u32
                    } else {
                        continue;
                    };
                    if e_val >= s_val && (e_val - s_val) <= 512 {
                        for code in s_val..=e_val {
                            let key = if start.len() == 1 {
                                vec![code as u8]
                            } else {
                                (code as u16).to_be_bytes().to_vec()
                            };
                            if let Some(ch) = char::from_u32(d_val) {
                                map.insert(key, ch.to_string());
                            }
                            d_val = d_val.saturating_add(1);
                        }
                    }
                }
            }
        }
    }
}

fn extract_angle_hex_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let start = i + 1;
            if let Some(rel_end) = bytes[start..].iter().position(|&b| b == b'>') {
                tokens.push(line[start..start + rel_end].to_string());
                i = start + rel_end + 1;
                continue;
            }
        }
        i += 1;
    }
    tokens
}

fn decode_pdf_bytes_with_cmap(bytes: &[u8], cmap: &HashMap<Vec<u8>, String>) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16_be_lossy(&bytes[2..]);
    }
    if !cmap.is_empty() {
        let mut out = String::new();
        let mut i = 0;
        let mut matched_any = false;
        while i < bytes.len() {
            if i + 2 <= bytes.len() {
                if let Some(mapped) = cmap.get(&bytes[i..i + 2]) {
                    out.push_str(mapped);
                    i += 2;
                    matched_any = true;
                    continue;
                }
            }
            if let Some(mapped) = cmap.get(&bytes[i..i + 1]) {
                out.push_str(mapped);
                i += 1;
                matched_any = true;
                continue;
            }
            let b = bytes[i];
            if (0x20..=0x7E).contains(&b) {
                out.push(b as char);
            }
            i += 1;
        }
        if matched_any {
            return out;
        }
    }
    let (decoded, _, _) = WINDOWS_1252.decode(bytes);
    decoded.into_owned()
}

fn read_pdf_literal_string(stream: &[u8], start_paren: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut depth = 1usize;
    let mut i = start_paren + 1;

    while i < stream.len() && depth > 0 {
        let b = stream[i];
        i += 1;
        if b == b'\\' && i < stream.len() {
            let esc = stream[i];
            i += 1;
            match esc {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'b' => out.push(0x08),
                b'f' => out.push(0x0C),
                b'(' => out.push(b'('),
                b')' => out.push(b')'),
                b'\\' => out.push(b'\\'),
                b'\n' => {}
                b'\r' => {
                    if i < stream.len() && stream[i] == b'\n' {
                        i += 1;
                    }
                }
                b'0'..=b'7' => {
                    let mut val = (esc - b'0') as u16;
                    for _ in 0..2 {
                        if i < stream.len() && (b'0'..=b'7').contains(&stream[i]) {
                            val = val * 8 + (stream[i] - b'0') as u16;
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    out.push((val & 0xFF) as u8);
                }
                other => out.push(other),
            }
        } else if b == b'(' {
            depth += 1;
            out.push(b);
        } else if b == b')' {
            depth -= 1;
            if depth > 0 {
                out.push(b);
            }
        } else {
            out.push(b);
        }
    }
    (out, i)
}

fn extract_text_from_content_stream(stream: &[u8], cmap: &HashMap<Vec<u8>, String>) -> String {
    let mut out = String::new();
    let mut i = 0;
    let mut in_text = false;
    let mut pending_strings: Vec<Vec<u8>> = Vec::new();
    let mut pending_nums: Vec<f32> = Vec::new();

    while i < stream.len() {
        let b = stream[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < stream.len() && stream[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'(' {
            let (raw, next_i) = read_pdf_literal_string(stream, i);
            if in_text {
                pending_strings.push(raw);
            }
            i = next_i;
            continue;
        }
        if b == b'<' {
            if i + 1 < stream.len() && stream[i + 1] == b'<' {
                i += 2;
                continue;
            }
            if let Some(end) = find_subslice(stream, b">", i + 1) {
                if in_text {
                    pending_strings.push(decode_ascii_hex(&stream[i + 1..end]));
                }
                i = end + 1;
                continue;
            }
            i += 1;
            continue;
        }
        if b == b'[' && in_text {
            // Parse TJ array directly so negative kerning offsets insert spaces naturally.
            let mut j = i + 1;
            let mut chunk = String::new();
            while j < stream.len() && stream[j] != b']' {
                let cb = stream[j];
                if cb.is_ascii_whitespace() {
                    j += 1;
                } else if cb == b'(' {
                    let (raw, next_j) = read_pdf_literal_string(stream, j);
                    chunk.push_str(&decode_pdf_bytes_with_cmap(&raw, cmap));
                    j = next_j;
                } else if cb == b'<' {
                    if let Some(end) = find_subslice(stream, b">", j + 1) {
                        let raw = decode_ascii_hex(&stream[j + 1..end]);
                        chunk.push_str(&decode_pdf_bytes_with_cmap(&raw, cmap));
                        j = end + 1;
                    } else {
                        j += 1;
                    }
                } else if cb == b'-' || cb == b'+' || cb == b'.' || cb.is_ascii_digit() {
                    let start = j;
                    j += 1;
                    while j < stream.len() && (stream[j].is_ascii_digit() || stream[j] == b'.') {
                        j += 1;
                    }
                    if let Ok(num) = std::str::from_utf8(&stream[start..j])
                        .unwrap_or("0")
                        .parse::<f32>()
                    {
                        if num < -120.0 && !chunk.ends_with(' ') && !chunk.is_empty() {
                            chunk.push(' ');
                        }
                    }
                } else {
                    j += 1;
                }
            }
            pending_strings.push(chunk.into_bytes());
            i = (j + 1).min(stream.len());
            continue;
        }
        if b == b'\'' || b == b'"' {
            if in_text {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                for raw in pending_strings.drain(..) {
                    out.push_str(&decode_pdf_bytes_with_cmap(&raw, cmap));
                }
                pending_nums.clear();
            }
            i += 1;
            continue;
        }
        if b == b'-' || b == b'+' || b == b'.' || b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < stream.len() && (stream[i].is_ascii_digit() || stream[i] == b'.') {
                i += 1;
            }
            if in_text {
                if let Ok(val) = std::str::from_utf8(&stream[start..i])
                    .unwrap_or("0")
                    .parse::<f32>()
                {
                    pending_nums.push(val);
                    if pending_nums.len() > 8 {
                        pending_nums.remove(0);
                    }
                }
            }
            continue;
        }

        // Read operator / identifier token
        let start = i;
        while i < stream.len()
            && !stream[i].is_ascii_whitespace()
            && !matches!(
                stream[i],
                b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
            )
        {
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        let op = &stream[start..i];
        match op {
            b"BT" => {
                in_text = true;
                pending_strings.clear();
                pending_nums.clear();
            }
            b"ET" => {
                in_text = false;
                pending_strings.clear();
                pending_nums.clear();
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
            }
            b"Tj" if in_text => {
                for raw in pending_strings.drain(..) {
                    out.push_str(&decode_pdf_bytes_with_cmap(&raw, cmap));
                }
                pending_nums.clear();
            }
            b"TJ" if in_text => {
                for raw in pending_strings.drain(..) {
                    out.push_str(&String::from_utf8_lossy(&raw));
                }
                pending_nums.clear();
            }
            b"T*" if in_text => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                pending_nums.clear();
            }
            b"Td" | b"TD" | b"Tm" if in_text => {
                let ty = pending_nums.last().copied().unwrap_or(0.0);
                if ty.abs() > 1.0 && !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                } else if !out.ends_with(' ') && !out.ends_with('\n') && !out.is_empty() {
                    out.push(' ');
                }
                pending_nums.clear();
            }
            _ => {
                pending_nums.clear();
                pending_strings.clear();
            }
        }
    }

    out
}

fn extract_pdf(bytes: &[u8]) -> Result<(String, bool), String> {
    let header_window = &bytes[..bytes.len().min(1024)];
    if !contains_subslice(header_window, b"%PDF-") {
        return Err("Invalid PDF file (missing %PDF- header).".to_string());
    }
    if contains_subslice(bytes, b"/Encrypt") {
        return Err("Encrypted or password-protected PDFs are not supported.".to_string());
    }

    let had_images =
        contains_subslice(bytes, b"/Subtype /Image") || contains_subslice(bytes, b"/Subtype/Image");

    // First pass: decode all streams so we can build ToUnicode CMaps before reading content streams.
    let mut decoded_streams: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut cmap: HashMap<Vec<u8>, String> = HashMap::new();
    let mut pos = 0usize;

    while let Some(stream_kw) = find_subslice(bytes, b"stream", pos) {
        // Ensure keyword boundary (not part of another token like "endstream").
        let prev_ok = stream_kw == 0
            || bytes[stream_kw - 1].is_ascii_whitespace()
            || bytes[stream_kw - 1] == b'>';
        let after_kw = stream_kw + 6;
        let next_eol =
            if bytes.get(after_kw) == Some(&b'\r') && bytes.get(after_kw + 1) == Some(&b'\n') {
                Some(after_kw + 2)
            } else if bytes.get(after_kw) == Some(&b'\n') || bytes.get(after_kw) == Some(&b'\r') {
                Some(after_kw + 1)
            } else {
                None
            };

        if !prev_ok || next_eol.is_none() {
            pos = after_kw;
            continue;
        }

        let data_start = next_eol.unwrap();
        let Some(end_kw) = find_subslice(bytes, b"endstream", data_start) else {
            break;
        };

        let dict_start = bytes[..stream_kw]
            .iter()
            .rposition(|&b| b == b'<')
            .and_then(|_| {
                let mut k = stream_kw;
                while k >= 2 {
                    if bytes[k - 2] == b'<' && bytes[k - 1] == b'<' {
                        return Some(k - 2);
                    }
                    if stream_kw - k > 4096 {
                        break;
                    }
                    k -= 1;
                }
                None
            })
            .unwrap_or(stream_kw.saturating_sub(256));
        let dict = &bytes[dict_start..stream_kw];
        let raw = &bytes[data_start..end_kw];

        if !contains_subslice(dict, b"/Subtype /Image")
            && !contains_subslice(dict, b"/Subtype/Image")
        {
            if let Some(decoded) = decode_pdf_stream(dict, raw) {
                if contains_subslice(&decoded, b"beginbfchar")
                    || contains_subslice(&decoded, b"beginbfrange")
                {
                    parse_tounicode_cmap(&decoded, &mut cmap);
                } else {
                    decoded_streams.push((dict.to_vec(), decoded));
                }
            }
        }

        pos = end_kw + 9;
    }

    let mut sections = Vec::new();
    for (_dict, stream) in decoded_streams {
        if contains_subslice(&stream, b"BT") && contains_subslice(&stream, b"ET") {
            let chunk = extract_text_from_content_stream(&stream, &cmap);
            let trimmed = chunk.trim();
            if !trimmed.is_empty() {
                sections.push(trimmed.to_string());
            }
        }
    }

    Ok((sections.join("\n\n"), had_images))
}
