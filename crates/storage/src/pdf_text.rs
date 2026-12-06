use std::collections::HashMap;

use crate::pdf::parse_hex_bytes;

#[derive(Debug, Clone)]
enum PdfToken {
    Str(Vec<u8>),
    Array(Vec<PdfArrayItem>),
    Num(f64),
    Op(String),
}

#[derive(Debug, Clone)]
enum PdfArrayItem {
    Str(Vec<u8>),
    Num(f64),
}

pub(crate) fn extract_text_from_content_stream(
    stream: &[u8],
    cmap: &HashMap<Vec<u8>, String>,
) -> String {
    let tokens = tokenize_content_stream(stream);
    let mut out = String::new();
    let mut in_text = false;
    let mut operand_stack: Vec<PdfToken> = Vec::new();

    for tok in tokens {
        match tok {
            PdfToken::Op(op) => {
                apply_operator(&op, &mut in_text, &mut operand_stack, cmap, &mut out);
                operand_stack.clear();
            }
            other => {
                if operand_stack.len() < 32 {
                    operand_stack.push(other);
                }
            }
        }
    }
    out
}

fn apply_operator(
    op: &str,
    in_text: &mut bool,
    operands: &mut [PdfToken],
    cmap: &HashMap<Vec<u8>, String>,
    out: &mut String,
) {
    match op {
        "BT" => *in_text = true,
        "ET" => {
            if *in_text {
                *in_text = false;
                push_newline(out);
            }
        }
        "Tj" if *in_text => {
            if let Some(PdfToken::Str(bytes)) = operands.last() {
                out.push_str(&decode_pdf_bytes(bytes, cmap));
            }
        }
        "'" | "\"" if *in_text => {
            push_newline(out);
            if let Some(PdfToken::Str(bytes)) = operands.last() {
                out.push_str(&decode_pdf_bytes(bytes, cmap));
            }
        }
        "TJ" if *in_text => {
            if let Some(PdfToken::Array(items)) = operands.last() {
                for item in items {
                    match item {
                        PdfArrayItem::Str(bytes) => out.push_str(&decode_pdf_bytes(bytes, cmap)),
                        PdfArrayItem::Num(kern) if *kern <= -150.0 => push_space(out),
                        PdfArrayItem::Num(_) => {}
                    }
                }
            }
        }
        "T*" if *in_text => push_newline(out),
        "Td" | "TD" if *in_text => {
            let ty = match operands.last() {
                Some(PdfToken::Num(v)) => *v,
                _ => 0.0,
            };
            if ty.abs() > 0.5 {
                push_newline(out);
            } else {
                push_space(out);
            }
        }
        "Tm" if *in_text => push_newline(out),
        _ => {}
    }
}

fn push_newline(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn push_space(out: &mut String) {
    if !out.is_empty() && !out.ends_with([' ', '\n', '\t']) {
        out.push(' ');
    }
}

fn tokenize_content_stream(bytes: &[u8]) -> Vec<PdfToken> {
    let mut tokens = Vec::new();
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b == b'%' {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
        } else if b == b'(' {
            let (s, next) = read_literal_string(bytes, i + 1);
            tokens.push(PdfToken::Str(s));
            i = next;
        } else if b == b'<' && bytes.get(i + 1) != Some(&b'<') {
            let (s, next) = read_hex_string(bytes, i + 1);
            tokens.push(PdfToken::Str(s));
            i = next;
        } else if b == b'[' {
            let (arr, next) = read_array(bytes, i + 1);
            tokens.push(PdfToken::Array(arr));
            i = next;
        } else if (b == b'<' && bytes.get(i + 1) == Some(&b'<'))
            || (b == b'>' && bytes.get(i + 1) == Some(&b'>'))
        {
            i += 2;
        } else if b == b'/' {
            i = skip_name_token(bytes, i + 1);
        } else {
            let (word, next) = read_word(bytes, i);
            if !word.is_empty() {
                if let Ok(num) = word.parse::<f64>() {
                    tokens.push(PdfToken::Num(num));
                } else {
                    tokens.push(PdfToken::Op(word));
                }
            }
            i = next;
        }
    }
    tokens
}

fn read_literal_string(bytes: &[u8], mut i: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut depth = 1_u32;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i = read_escape(bytes, i + 1, &mut out);
        } else if b == b'(' {
            depth += 1;
            out.push(b);
            i += 1;
        } else if b == b')' {
            depth -= 1;
            i += 1;
            if depth == 0 {
                break;
            }
            out.push(b);
        } else {
            out.push(b);
            i += 1;
        }
    }
    (out, i)
}

fn read_escape(bytes: &[u8], i: usize, out: &mut Vec<u8>) -> usize {
    let Some(&esc) = bytes.get(i) else {
        return i;
    };
    match esc {
        b'n' => {
            out.push(b'\n');
            i + 1
        }
        b'r' => {
            out.push(b'\r');
            i + 1
        }
        b't' => {
            out.push(b'\t');
            i + 1
        }
        b'b' => {
            out.push(0x08);
            i + 1
        }
        b'f' => {
            out.push(0x0C);
            i + 1
        }
        b'\r' if bytes.get(i + 1) == Some(&b'\n') => i + 2,
        b'\n' | b'\r' => i + 1,
        b'0'..=b'7' => {
            let mut val = u16::from(esc - b'0');
            let mut consumed = 1_usize;
            while consumed < 3 {
                if let Some(&d) = bytes.get(i + consumed)
                    && (b'0'..=b'7').contains(&d)
                {
                    val = (val * 8) + u16::from(d - b'0');
                    consumed += 1;
                } else {
                    break;
                }
            }
            out.push((val & 0xFF) as u8);
            i + consumed
        }
        other => {
            out.push(other);
            i + 1
        }
    }
}

fn read_hex_string(bytes: &[u8], start: usize) -> (Vec<u8>, usize) {
    if let Some(rel) = bytes[start..].iter().position(|&b| b == b'>') {
        let decoded = parse_hex_bytes(&bytes[start..start + rel]).unwrap_or_default();
        (decoded, start + rel + 1)
    } else {
        (Vec::new(), bytes.len())
    }
}

fn read_array(bytes: &[u8], mut i: usize) -> (Vec<PdfArrayItem>, usize) {
    let mut items = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b == b']' {
            i += 1;
            break;
        } else if b == b'(' {
            let (s, next) = read_literal_string(bytes, i + 1);
            items.push(PdfArrayItem::Str(s));
            i = next;
        } else if b == b'<' && bytes.get(i + 1) != Some(&b'<') {
            let (s, next) = read_hex_string(bytes, i + 1);
            items.push(PdfArrayItem::Str(s));
            i = next;
        } else {
            let (word, next) = read_word(bytes, i);
            if let Ok(num) = word.parse::<f64>() {
                items.push(PdfArrayItem::Num(num));
            }
            i = next.max(i + 1);
        }
    }
    (items, i)
}

fn skip_name_token(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && !is_delimiter(bytes[i]) {
        i += 1;
    }
    i
}

fn read_word(bytes: &[u8], start: usize) -> (String, usize) {
    let mut end = start;
    while end < bytes.len() && !is_delimiter(bytes[end]) {
        end += 1;
    }
    if end == start {
        return (String::new(), start + 1);
    }
    let word = String::from_utf8_lossy(&bytes[start..end]).into_owned();
    (word, end)
}

const fn is_delimiter(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

fn decode_pdf_bytes(bytes: &[u8], cmap: &HashMap<Vec<u8>, String>) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 4 {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if !cmap.is_empty()
        && let Some(mapped) = decode_with_cmap(bytes, cmap)
    {
        return mapped;
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_owned();
    }
    bytes.iter().map(|&b| winansi_char(b)).collect()
}

fn decode_with_cmap(bytes: &[u8], cmap: &HashMap<Vec<u8>, String>) -> Option<String> {
    let mut out = String::new();
    let mut matched_any = false;
    let mut i = 0_usize;
    while i < bytes.len() {
        if i + 2 <= bytes.len()
            && let Some(s) = cmap.get(&bytes[i..i + 2])
        {
            out.push_str(s);
            matched_any = true;
            i += 2;
            continue;
        }
        if let Some(s) = cmap.get(&bytes[i..i + 1]) {
            out.push_str(s);
            matched_any = true;
            i += 1;
            continue;
        }
        out.push(winansi_char(bytes[i]));
        i += 1;
    }
    matched_any.then_some(out)
}

const fn winansi_char(b: u8) -> char {
    match b {
        0x80 => '€',
        0x85 => '…',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        other => other as char,
    }
}
