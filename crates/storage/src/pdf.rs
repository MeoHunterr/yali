use std::collections::HashMap;
use std::io::Read;

use flate2::read::{DeflateDecoder, ZlibDecoder};
use yali_core::CoreError;

pub(crate) use crate::pdf_cmap::parse_hex_bytes;
use crate::pdf_cmap::parse_tounicode_cmap;
use crate::pdf_text::extract_text_from_content_stream;

const MAX_HEADER_SCAN_BYTES: usize = 1024;
const MAX_STREAM_DECOMPRESSED_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_STREAMS: usize = 4096;

pub fn has_pdf_magic_header(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(MAX_HEADER_SCAN_BYTES)];
    head.windows(5).any(|w| w == b"%PDF-")
}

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
    let mut scanned_streams = 0_usize;
    let mut total_decoded = 0_usize;
    let mut cursor = 0_usize;

    while cursor < bytes.len()
        && scanned_streams < MAX_STREAMS
        && total_decoded < MAX_TOTAL_DECOMPRESSED_BYTES
    {
        let Some(rel_stream) = find_stream_keyword(&bytes[cursor..]) else {
            break;
        };
        scanned_streams = scanned_streams.saturating_add(1);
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
        let (decoded, attempted_bytes) = decode_stream_bounded(dict, raw, cap);
        total_decoded = total_decoded.saturating_add(attempted_bytes);
        if let Some(buf) = decoded
            && !buf.is_empty()
        {
            streams.push(buf);
        }
    }
    streams
}

fn decode_stream_bounded(dict: &[u8], raw: &[u8], cap: u64) -> (Option<Vec<u8>>, usize) {
    if is_flate_dict(dict) {
        decompress_flate_bounded(raw, cap)
    } else if has_unsupported_filter(dict) {
        (None, 0)
    } else {
        let take_len = usize::try_from(cap).unwrap_or(raw.len()).min(raw.len());
        (Some(raw[..take_len].to_vec()), take_len)
    }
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
    if let Some(outer_start) = find_outer_dict_start(slice) {
        return &slice[outer_start..];
    }
    if let Some(dict_rel) = rfind_subslice(slice, b"<<") {
        &slice[dict_rel..]
    } else {
        slice
    }
}

fn find_outer_dict_start(slice: &[u8]) -> Option<usize> {
    let mut i = slice.len();
    let mut depth = 0_usize;
    let mut saw_close = false;
    while i >= 2 {
        if slice[i - 2] == b'>' && slice[i - 1] == b'>' {
            depth = depth.saturating_add(1);
            saw_close = true;
            i -= 2;
        } else if slice[i - 2] == b'<' && slice[i - 1] == b'<' {
            i -= 2;
            if saw_close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
        } else {
            i -= 1;
        }
    }
    None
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
    contains_pdf_name_token(dict, b"/FlateDecode") || contains_pdf_name_token(dict, b"/Fl")
}

fn contains_pdf_name_token(haystack: &[u8], token: &[u8]) -> bool {
    let mut offset = 0_usize;
    while offset < haystack.len() {
        let Some(rel) = find_subslice(&haystack[offset..], token) else {
            return false;
        };
        let end = offset + rel + token.len();
        if end == haystack.len() || is_pdf_token_delimiter(haystack[end]) {
            return true;
        }
        offset += rel + 1;
    }
    false
}

const fn is_pdf_token_delimiter(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'/' | b'[' | b']' | b'>' | b'<' | b'(' | b')')
}

fn has_unsupported_filter(dict: &[u8]) -> bool {
    contains_subslice(dict, b"/Filter") && !is_flate_dict(dict)
}

fn decompress_flate_bounded(raw: &[u8], cap: u64) -> (Option<Vec<u8>>, usize) {
    let probe_limit = cap.saturating_add(1);
    let (zlib_buf, zlib_attempted) = read_decoder_bounded(ZlibDecoder::new(raw), cap, probe_limit);
    if zlib_buf.is_some() || (zlib_attempted as u64) > cap {
        return (zlib_buf, zlib_attempted);
    }
    let deflate_limit = probe_limit.saturating_sub(zlib_attempted as u64);
    let (deflate_buf, deflate_attempted) =
        read_decoder_bounded(DeflateDecoder::new(raw), cap, deflate_limit);
    (
        deflate_buf,
        zlib_attempted.saturating_add(deflate_attempted),
    )
}

fn read_decoder_bounded<R: Read>(
    mut reader: R,
    cap: u64,
    probe_limit: u64,
) -> (Option<Vec<u8>>, usize) {
    let mut out = Vec::new();
    let mut chunk = [0_u8; 64 * 1024];
    let mut total = 0_usize;
    loop {
        let remaining = probe_limit.saturating_sub(total as u64);
        if remaining == 0 {
            break;
        }
        let max_read = usize::try_from(remaining)
            .unwrap_or(chunk.len())
            .min(chunk.len());
        match reader.read(&mut chunk[..max_read]) {
            Ok(0) => break,
            Ok(n) => {
                total = total.saturating_add(n);
                if (total as u64) > cap {
                    return (None, total);
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(_) => return (None, total),
        }
    }
    let accepted = (!out.is_empty() && (total as u64) <= cap).then_some(out);
    (accepted, total)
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
