use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;

use crate::api_http::{HttpReadError, MAX_BODY_BYTES, MAX_CHUNK_LINE_BYTES, MAX_WIRE_BODY_BYTES};

pub(crate) async fn read_chunked_body(
    socket: &mut TcpStream,
    mut raw: Vec<u8>,
) -> Result<Vec<u8>, HttpReadError> {
    let mut total_wire = raw.len();
    if total_wire > MAX_WIRE_BODY_BYTES {
        return Err(HttpReadError::PayloadTooLarge(
            "chunked body wire limit exceeded",
        ));
    }
    let mut out = Vec::new();
    loop {
        let chunk_len = read_chunk_size_line(socket, &mut raw, &mut total_wire).await?;
        if chunk_len == 0 {
            consume_chunk_trailer(socket, &mut raw, &mut total_wire).await?;
            return Ok(out);
        }
        if out.len().saturating_add(chunk_len) > MAX_BODY_BYTES {
            return Err(HttpReadError::PayloadTooLarge("chunked body too large"));
        }
        read_chunk_payload(socket, &mut raw, &mut out, chunk_len, &mut total_wire).await?;
    }
}

async fn read_chunk_size_line(
    socket: &mut TcpStream,
    raw: &mut Vec<u8>,
    total_wire: &mut usize,
) -> Result<usize, HttpReadError> {
    let mut scanned = 0_usize;
    let line_end = loop {
        let scan_start = scanned.saturating_sub(1);
        if let Some(rel) = raw[scan_start..].windows(2).position(|w| w == b"\r\n") {
            let end = scan_start + rel;
            if end > MAX_CHUNK_LINE_BYTES {
                return Err(HttpReadError::BadRequest("chunk header line too long"));
            }
            break end;
        }
        if raw.len() > MAX_CHUNK_LINE_BYTES + 1 {
            return Err(HttpReadError::BadRequest("chunk header line too long"));
        }
        scanned = raw.len();
        read_more_wire(socket, raw, total_wire).await?;
    };

    let line = std::str::from_utf8(&raw[..line_end])
        .map_err(|_| HttpReadError::BadRequest("invalid UTF-8 in chunk size"))?;
    if line.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7F) {
        return Err(HttpReadError::BadRequest(
            "invalid control character in chunk size",
        ));
    }
    let size_str = line
        .split(';')
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '\t']);
    if size_str.is_empty() || !size_str.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HttpReadError::BadRequest("invalid chunk hex size"));
    }
    let chunk_len = usize::from_str_radix(size_str, 16)
        .map_err(|_| HttpReadError::BadRequest("invalid chunk hex size"))?;
    raw.drain(..line_end + 2);
    Ok(chunk_len)
}

async fn read_chunk_payload(
    socket: &mut TcpStream,
    raw: &mut Vec<u8>,
    out: &mut Vec<u8>,
    chunk_len: usize,
    total_wire: &mut usize,
) -> Result<(), HttpReadError> {
    let from_raw = raw.len().min(chunk_len);
    out.extend_from_slice(&raw[..from_raw]);
    raw.drain(..from_raw);

    let mut remaining = chunk_len - from_raw;
    let mut scratch = [0_u8; 4096];
    while remaining > 0 {
        let want = remaining.min(scratch.len());
        let n = socket.read(&mut scratch[..want]).await?;
        if n == 0 {
            return Err(HttpReadError::Io);
        }
        *total_wire = total_wire.saturating_add(n);
        if *total_wire > MAX_WIRE_BODY_BYTES {
            return Err(HttpReadError::PayloadTooLarge(
                "chunked body wire limit exceeded",
            ));
        }
        out.extend_from_slice(&scratch[..n]);
        remaining -= n;
    }

    while raw.len() < 2 {
        read_more_wire(socket, raw, total_wire).await?;
    }
    if &raw[..2] != b"\r\n" {
        return Err(HttpReadError::BadRequest(
            "missing CRLF after chunk payload",
        ));
    }
    raw.drain(..2);
    Ok(())
}

async fn consume_chunk_trailer(
    socket: &mut TcpStream,
    raw: &mut Vec<u8>,
    total_wire: &mut usize,
) -> Result<(), HttpReadError> {
    let mut trailer_bytes = 0_usize;
    loop {
        let mut scanned = 0_usize;
        let line_end = loop {
            let scan_start = scanned.saturating_sub(1);
            if let Some(rel) = raw[scan_start..].windows(2).position(|w| w == b"\r\n") {
                break scan_start + rel;
            }
            if trailer_bytes.saturating_add(raw.len()) > MAX_CHUNK_LINE_BYTES + 1 {
                return Err(HttpReadError::BadRequest("chunk trailer exceeds limit"));
            }
            scanned = raw.len();
            read_more_wire(socket, raw, total_wire).await?;
        };
        trailer_bytes = trailer_bytes.saturating_add(line_end + 2);
        if trailer_bytes > MAX_CHUNK_LINE_BYTES + 2 {
            return Err(HttpReadError::BadRequest("chunk trailer exceeds limit"));
        }
        raw.drain(..line_end + 2);
        if line_end == 0 {
            return Ok(());
        }
    }
}

async fn read_more_wire(
    socket: &mut TcpStream,
    raw: &mut Vec<u8>,
    total_wire: &mut usize,
) -> Result<(), HttpReadError> {
    let mut scratch = [0_u8; 4096];
    let n = socket.read(&mut scratch).await?;
    if n == 0 {
        return Err(HttpReadError::Io);
    }
    *total_wire = total_wire.saturating_add(n);
    if *total_wire > MAX_WIRE_BODY_BYTES {
        return Err(HttpReadError::PayloadTooLarge(
            "chunked body wire limit exceeded",
        ));
    }
    raw.extend_from_slice(&scratch[..n]);
    Ok(())
}
