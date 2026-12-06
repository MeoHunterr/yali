use std::collections::HashMap;
use std::io::Read;

use flate2::read::{DeflateDecoder, ZlibDecoder};
use yali_core::CoreError;

use crate::pdf_text::extract_text_from_content_stream;

const MAX_HEADER_SCAN_BYTES: usize = 1024;
const MAX_STREAM_DECOMPRESSED_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_STREAMS: usize = 4096;

pub fn has_pdf_magic_header(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(MAX_HEADER_SCAN_BYTES)];
    head.windows(5).any(|w| w == b"%PDF-")
}

/// Pure-Rust minimal PDF stream + FlateDecode text extractor with strict decompression caps.
pub fn extract_pdf_text(bytes: &[u8]) -> Result<String, CoreError> {
    if !has_pdf_magic_header(bytes) {
        return Err(CoreError::Validation(
            "file does not have a valid %PDF- header".to_owned(),
        ));
    }

    let decoded_streams = collect_candidate_streams(bytes);
    let mut cmap = HashMap::new();
    for stream in &decoded_streams {
        if contains_subslice(stream, b"begincmap") {
            parse_tounicode_cmap(stream, &mut cmap);
        }
    }

    let mut pages = Vec::new();
    for stream in &decoded_streams {
        if contains_subslice(stream, b"begincmap") {
            continue;
        }
        let page_text = extract_text_from_content_stream(stream, &cmap);
        let cleaned = normalize_extracted_page(&page_text);
        if !cleaned.is_empty() {
            pages.push(cleaned);
        }
    }

    let joined = pages.join("\n\n");
    if joined.trim().is_empty() {
        return Err(CoreError::Validation(
            "PDF contains no extractable text (scanned or image-only PDFs are not supported)"
                .to_owned(),
        ));
    }
    Ok(joined)
}

fn collect_candidate_streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut streams = Vec::new();
    let mut total_decoded = 0_usize;
    let mut cursor = 0_usize;

    while cursor < bytes.len() && streams.len() < MAX_STREAMS {
        let Some(rel_stream) = find_stream_keyword(&bytes[cursor..]) else {
            break;
        };
        let kw_pos = cursor + rel_stream;
        let Some(data_start) = skip_stream_eol(bytes, kw_pos + 6) else {
            cursor = kw_pos + 6;
            continue;
        };
        let Some(rel_end) = find_subslice(&bytes[data_start..], b"endstream") else {
            break;
        };
        let raw_end = trim_trailing_eol(bytes, data_start, data_start + rel_end);
        let dict = preceding_dictionary(bytes, kw_pos);
        cursor = data_start + rel_end + 9;

        if is_non_text_stream_dict(dict) {
            continue;
        }
        let raw = &bytes[data_start..raw_end];
        let remaining = MAX_TOTAL_DECOMPRESSED_BYTES.saturating_sub(total_decoded);
        if remaining == 0 {
            break;
        }
        let cap = (remaining as u64).min(MAX_STREAM_DECOMPRESSED_BYTES);
        let decoded = if is_flate_dict(dict) {
            decompress_flate_bounded(raw, cap)
        } else if has_unsupported_filter(dict) {
            None
        } else {
            let take_len = usize::try_from(cap).unwrap_or(raw.len()).min(raw.len());
            Some(raw[..take_len].to_vec())
        };
        if let Some(buf) = decoded
            && !buf.is_empty()
        {
            total_decoded = total_decoded.saturating_add(buf.len());
            streams.push(buf);
        }
    }
    streams
}

fn find_stream_keyword(haystack: &[u8]) -> Option<usize> {
    let mut offset = 0_usize;
    while let Some(pos) = find_subslice(&haystack[offset..], b"stream") {
        let abs = offset + pos;
        let prev_ok =
            abs == 0 || haystack[abs - 1].is_ascii_whitespace() || haystack[abs - 1] == b'>';
        let after = abs + 6;
        let next_ok =
            after < haystack.len() && (haystack[after] == b'\n' || haystack[after] == b'\r');
        if prev_ok && next_ok {
            return Some(abs);
        }
        offset = abs + 6;
    }
    None
}

fn skip_stream_eol(bytes: &[u8], pos: usize) -> Option<usize> {
    match bytes.get(pos) {
        Some(b'\n') => Some(pos + 1),
        Some(b'\r') if bytes.get(pos + 1) == Some(&b'\n') => Some(pos + 2),
        Some(b'\r') => Some(pos + 1),
        _ => None,
    }
}

fn trim_trailing_eol(bytes: &[u8], start: usize, mut end: usize) -> usize {
    if end > start && bytes[end - 1] == b'\n' {
        end -= 1;
    }
    if end > start && bytes[end - 1] == b'\r' {
        end -= 1;
    }
    end
}

fn preceding_dictionary(bytes: &[u8], stream_kw_pos: usize) -> &[u8] {
    let window_start = stream_kw_pos.saturating_sub(2048);
    let slice = &bytes[window_start..stream_kw_pos];
    if let Some(dict_rel) = rfind_subslice(slice, b"<<") {
        &slice[dict_rel..]
    } else {
        slice
    }
}

fn is_non_text_stream_dict(dict: &[u8]) -> bool {
    contains_subslice(dict, b"/Subtype /Image")
        || contains_subslice(dict, b"/Subtype/Image")
        || contains_subslice(dict, b"/DCTDecode")
        || contains_subslice(dict, b"/JPXDecode")
        || contains_subslice(dict, b"/CCITTFaxDecode")
        || contains_subslice(dict, b"/JBIG2Decode")
        || contains_subslice(dict, b"/FontFile")
        || contains_subslice(dict, b"/XRef")
        || contains_subslice(dict, b"/Metadata")
}

fn is_flate_dict(dict: &[u8]) -> bool {
    contains_subslice(dict, b"/FlateDecode") || contains_subslice(dict, b"/Fl")
}

fn has_unsupported_filter(dict: &[u8]) -> bool {
    contains_subslice(dict, b"/Filter") && !is_flate_dict(dict)
}

fn decompress_flate_bounded(raw: &[u8], cap: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let ok = ZlibDecoder::new(raw)
        .take(cap.saturating_add(1))
        .read_to_end(&mut out)
        .is_ok();
    if ok && !out.is_empty() && (out.len() as u64) <= cap {
        return Some(out);
    }
    out.clear();
    let ok_raw = DeflateDecoder::new(raw)
        .take(cap.saturating_add(1))
        .read_to_end(&mut out)
        .is_ok();
    (ok_raw && !out.is_empty() && (out.len() as u64) <= cap).then_some(out)
}

fn parse_tounicode_cmap(stream: &[u8], out: &mut HashMap<Vec<u8>, String>) {
    let text = String::from_utf8_lossy(stream);
    let mut mode = 0_u8;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.ends_with("beginbfchar") {
            mode = 1;
            continue;
        }
        if line.ends_with("beginbfrange") {
            mode = 2;
            continue;
        }
        if line == "endbfchar" || line == "endbfrange" {
            mode = 0;
            continue;
        }
        if mode == 1 {
            parse_bfchar_line(line, out);
        } else if mode == 2 {
            parse_bfrange_line(line, out);
        }
    }
}

fn parse_bfchar_line(line: &str, out: &mut HashMap<Vec<u8>, String>) {
    let hexes = extract_hex_tokens(line);
    if hexes.len() >= 2
        && let Some(decoded) = decode_utf16be_hex(&hexes[1])
    {
        out.insert(hexes[0].clone(), decoded);
    }
}

fn parse_bfrange_line(line: &str, out: &mut HashMap<Vec<u8>, String>) {
    let hexes = extract_hex_tokens(line);
    if hexes.len() < 3 {
        return;
    }
    let Some(start) = bytes_to_u32(&hexes[0]) else {
        return;
    };
    let Some(end) = bytes_to_u32(&hexes[1]) else {
        return;
    };
    let Some(dst_start) = bytes_to_u32(&hexes[2]) else {
        return;
    };
    let width = hexes[0].len();
    if end < start || end - start > 512 || (width != 1 && width != 2) {
        return;
    }
    for offset in 0..=(end - start) {
        let code = start + offset;
        let key = if width == 1 {
            vec![code as u8]
        } else {
            vec![(code >> 8) as u8, (code & 0xFF) as u8]
        };
        if let Some(ch) = char::from_u32(dst_start.saturating_add(offset)) {
            out.insert(key, ch.to_string());
        }
    }
}

fn extract_hex_tokens(line: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<'
            && bytes.get(i + 1) != Some(&b'<')
            && let Some(end_rel) = bytes[i + 1..].iter().position(|&b| b == b'>')
        {
            if let Some(decoded) = parse_hex_bytes(&bytes[i + 1..i + 1 + end_rel]) {
                out.push(decoded);
            }
            i += end_rel + 2;
        } else {
            i += 1;
        }
    }
    out
}

pub(crate) fn parse_hex_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    let mut nibbles = Vec::new();
    for &b in raw {
        if b.is_ascii_whitespace() {
            continue;
        }
        let val = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        nibbles.push(val);
    }
    if nibbles.len() % 2 == 1 {
        nibbles.push(0);
    }
    let mut out = Vec::with_capacity(nibbles.len() / 2);
    for [hi, lo] in nibbles.as_chunks::<2>().0 {
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn decode_utf16be_hex(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_be_bytes(pair))
        .collect();
    String::from_utf16(&units).ok()
}

fn bytes_to_u32(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || bytes.len() > 4 {
        return None;
    }
    let mut val = 0_u32;
    for &b in bytes {
        val = (val << 8) | u32::from(b);
    }
    Some(val)
}

fn normalize_extracted_page(raw: &str) -> String {
    let mut lines = Vec::new();
    let mut prev_blank = true;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !prev_blank {
                lines.push(String::new());
                prev_blank = true;
            }
        } else {
            lines.push(trimmed.to_owned());
            prev_blank = false;
        }
    }
    lines.join("\n").trim().to_owned()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}
