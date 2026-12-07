use std::collections::HashMap;

pub(crate) fn parse_tounicode_cmap(stream: &[u8], out: &mut HashMap<Vec<u8>, String>) {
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
