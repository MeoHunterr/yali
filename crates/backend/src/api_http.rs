use std::io;

use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;

use crate::api_chunked::read_chunked_body;
use crate::api_http_guard::{flush_timeout, write_all_timeout};

pub(crate) const MAX_HEADER_BYTES: usize = 64 * 1024;
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_CHUNK_LINE_BYTES: usize = 1024;
pub(crate) const MAX_WIRE_BODY_BYTES: usize = MAX_BODY_BYTES + 64 * 1024;

#[derive(Debug)]
pub(crate) enum HttpReadError {
    BadRequest(&'static str),
    PayloadTooLarge(&'static str),
    Io,
}

impl From<io::Error> for HttpReadError {
    fn from(_err: io::Error) -> Self {
        Self::Io
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyFraming {
    Fixed(usize),
    Chunked,
}

#[derive(Debug, Clone)]
pub(crate) struct RawHttpHeaders {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
}

impl RawHttpHeaders {
    pub fn header_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug)]
pub(crate) struct PendingHttpRequest {
    pub headers: RawHttpHeaders,
    pub framing: BodyFraming,
    pub expect_continue: bool,
    pub buffered_body: Vec<u8>,
}

pub(crate) async fn read_http_headers(
    socket: &mut TcpStream,
) -> Result<Option<PendingHttpRequest>, HttpReadError> {
    let mut buf = Vec::with_capacity(2048);
    let mut scratch = [0_u8; 2048];
    let mut scanned = 0_usize;

    let header_end = loop {
        let n = socket.read(&mut scratch).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            return Err(HttpReadError::Io);
        }
        buf.extend_from_slice(&scratch[..n]);
        let scan_start = scanned.saturating_sub(3);
        if let Some(rel) = buf[scan_start..].windows(4).position(|w| w == b"\r\n\r\n") {
            let end = scan_start + rel;
            if end > MAX_HEADER_BYTES {
                return Err(HttpReadError::BadRequest("HTTP header limit exceeded"));
            }
            break end;
        }
        if buf.len() > MAX_HEADER_BYTES + 4 {
            return Err(HttpReadError::BadRequest("HTTP header limit exceeded"));
        }
        scanned = buf.len();
    };

    let (headers, framing, expect_continue) = parse_header_block(&buf[..header_end])?;
    let buffered_body = buf[header_end + 4..].to_vec();
    Ok(Some(PendingHttpRequest {
        headers,
        framing,
        expect_continue,
        buffered_body,
    }))
}

pub(crate) async fn read_http_body(
    socket: &mut TcpStream,
    pending: PendingHttpRequest,
) -> Result<Vec<u8>, HttpReadError> {
    if pending.expect_continue {
        write_all_timeout(socket, b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        flush_timeout(socket).await?;
    }
    match pending.framing {
        BodyFraming::Fixed(len) => read_fixed_body(socket, &pending.buffered_body, len).await,
        BodyFraming::Chunked => read_chunked_body(socket, pending.buffered_body).await,
    }
}

fn parse_header_block(
    header_bytes: &[u8],
) -> Result<(RawHttpHeaders, BodyFraming, bool), HttpReadError> {
    let text = std::str::from_utf8(header_bytes)
        .map_err(|_| HttpReadError::BadRequest("invalid UTF-8 in HTTP headers"))?;
    let mut lines = text.split("\r\n");
    let req_line = lines
        .next()
        .ok_or(HttpReadError::BadRequest("missing request line"))?;
    if req_line.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err(HttpReadError::BadRequest(
            "invalid control character in request line",
        ));
    }
    let mut parts = req_line.split(' ');
    let method_raw = parts
        .next()
        .filter(|s| !s.is_empty() && is_http_token(s))
        .ok_or(HttpReadError::BadRequest("missing HTTP method"))?;
    let raw_target = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or(HttpReadError::BadRequest("missing request target"))?;
    let version = parts
        .next()
        .ok_or(HttpReadError::BadRequest("missing HTTP version"))?;
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") || parts.next().is_some() {
        return Err(HttpReadError::BadRequest("unsupported HTTP request line"));
    }
    let method = method_raw.to_ascii_uppercase();
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_owned();

    let parsed = parse_header_lines(lines)?;
    Ok((
        RawHttpHeaders {
            method,
            path,
            headers: parsed.headers,
        },
        parsed.framing,
        parsed.expect_continue,
    ))
}

fn is_http_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

struct ParsedHeaderLines {
    headers: Vec<(String, String)>,
    framing: BodyFraming,
    expect_continue: bool,
}

#[derive(Default)]
struct FramingState {
    content_len: Option<usize>,
    saw_transfer_encoding: bool,
    expect_continue: bool,
}

fn parse_header_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> Result<ParsedHeaderLines, HttpReadError> {
    let mut headers = Vec::new();
    let mut state = FramingState::default();

    for line in lines {
        if line.is_empty() {
            return Err(HttpReadError::BadRequest(
                "unexpected empty HTTP header line",
            ));
        }
        if line
            .bytes()
            .any(|b| b == b'\r' || b == b'\n' || (b < 0x20 && b != b'\t') || b == 0x7F)
        {
            return Err(HttpReadError::BadRequest(
                "invalid control character in HTTP header",
            ));
        }
        let Some((name, val)) = line.split_once(':') else {
            return Err(HttpReadError::BadRequest("malformed HTTP header"));
        };
        if !is_http_token(name) {
            return Err(HttpReadError::BadRequest("invalid HTTP header name"));
        }
        let k = name.to_owned();
        let v = val.trim_matches([' ', '\t']).to_owned();
        apply_framing_header(&k, &v, &mut state)?;
        headers.push((k, v));
    }

    if state.saw_transfer_encoding && state.content_len.is_some() {
        return Err(HttpReadError::BadRequest(
            "conflicting Content-Length and Transfer-Encoding headers",
        ));
    }
    let framing = if state.saw_transfer_encoding {
        BodyFraming::Chunked
    } else {
        BodyFraming::Fixed(state.content_len.unwrap_or(0))
    };
    Ok(ParsedHeaderLines {
        headers,
        framing,
        expect_continue: state.expect_continue,
    })
}

fn apply_framing_header(k: &str, v: &str, state: &mut FramingState) -> Result<(), HttpReadError> {
    if k.eq_ignore_ascii_case("content-length") {
        if state.content_len.is_some() {
            return Err(HttpReadError::BadRequest("duplicate Content-Length header"));
        }
        if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
            return Err(HttpReadError::BadRequest("invalid Content-Length"));
        }
        let parsed = v
            .parse::<usize>()
            .map_err(|_| HttpReadError::BadRequest("invalid Content-Length"))?;
        if parsed > MAX_BODY_BYTES {
            return Err(HttpReadError::PayloadTooLarge("request body exceeds limit"));
        }
        state.content_len = Some(parsed);
    } else if k.eq_ignore_ascii_case("transfer-encoding") {
        if state.saw_transfer_encoding {
            return Err(HttpReadError::BadRequest(
                "duplicate Transfer-Encoding header",
            ));
        }
        if !v.eq_ignore_ascii_case("chunked") {
            return Err(HttpReadError::BadRequest("unsupported Transfer-Encoding"));
        }
        state.saw_transfer_encoding = true;
    } else if k.eq_ignore_ascii_case("expect") {
        state.expect_continue = v.to_ascii_lowercase().contains("100-continue");
    }
    Ok(())
}

async fn read_fixed_body(
    socket: &mut TcpStream,
    already: &[u8],
    content_len: usize,
) -> Result<Vec<u8>, HttpReadError> {
    if content_len == 0 {
        return Ok(Vec::new());
    }
    let mut body = Vec::with_capacity(content_len.min(64 * 1024));
    let initial = already.len().min(content_len);
    body.extend_from_slice(&already[..initial]);
    let mut scratch = [0_u8; 4096];
    while body.len() < content_len {
        let want = (content_len - body.len()).min(scratch.len());
        let n = socket.read(&mut scratch[..want]).await?;
        if n == 0 {
            return Err(HttpReadError::Io);
        }
        body.extend_from_slice(&scratch[..n]);
    }
    Ok(body)
}
