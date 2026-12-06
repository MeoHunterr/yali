use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, Notify};

pub(crate) use crate::mock_storage::MemoryStorage;

#[derive(Debug, Clone)]
pub(crate) struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
}

impl RecordedRequest {
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Clone)]
pub(crate) enum MockReply {
    Json {
        status: &'static str,
        body: String,
    },
    GzipJson {
        status: &'static str,
        body: String,
    },
    Text {
        status: &'static str,
        body: String,
    },
    RangeBlob {
        data: Arc<Vec<u8>>,
        chunk_size: usize,
        chunk_delay: Duration,
    },
    FullBlobIgnoreRange {
        data: Arc<Vec<u8>>,
    },
    HoldAfterPrefix {
        prefix: Vec<u8>,
        total_len: usize,
        prefix_flushed: Arc<Notify>,
    },
    Redirect {
        location: String,
    },
}

pub(crate) struct MockHfServer {
    pub base_url: String,
    requests: Arc<AsyncMutex<Vec<RecordedRequest>>>,
    task: tokio::task::JoinHandle<()>,
}

impl MockHfServer {
    pub async fn start_routed(
        routes: HashMap<String, VecDeque<MockReply>>,
    ) -> Result<Self, std::io::Error> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let requests = Arc::new(AsyncMutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);
        let table = Arc::new(AsyncMutex::new(routes));

        let task = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                let log = Arc::clone(&req_log);
                let routes_ref = Arc::clone(&table);
                tokio::spawn(async move {
                    let _ = serve_routed_conn(socket, log, routes_ref).await;
                });
            }
        });

        Ok(Self {
            base_url: format!("http://127.0.0.1:{port}"),
            requests,
            task,
        })
    }

    pub async fn recorded(&self) -> Vec<RecordedRequest> {
        self.requests.lock().await.clone()
    }
}

impl Drop for MockHfServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve_routed_conn(
    mut socket: TcpStream,
    log: Arc<AsyncMutex<Vec<RecordedRequest>>>,
    routes: Arc<AsyncMutex<HashMap<String, VecDeque<MockReply>>>>,
) -> Result<(), std::io::Error> {
    let _ = socket.set_nodelay(true);
    let req = read_request(&mut socket).await?;
    let route_key = req.path.split('?').next().unwrap_or(&req.path).to_owned();
    let reply = {
        let mut map = routes.lock().await;
        let key = if map.contains_key(&route_key) {
            route_key.as_str()
        } else {
            "*"
        };
        map.get_mut(key).and_then(|q| {
            if q.len() > 1 {
                q.pop_front()
            } else {
                q.front().cloned()
            }
        })
    };
    log.lock().await.push(req.clone());

    let Some(reply) = reply else {
        let not_found =
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found";
        socket.write_all(not_found).await?;
        return socket.flush().await;
    };
    write_reply(&mut socket, &req, reply).await
}

async fn write_simple_body(
    socket: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(), std::io::Error> {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(hdr.as_bytes()).await?;
    socket.write_all(body).await?;
    socket.flush().await
}

async fn write_reply(
    socket: &mut TcpStream,
    req: &RecordedRequest,
    reply: MockReply,
) -> Result<(), std::io::Error> {
    match reply {
        MockReply::Json { status, body } => {
            write_simple_body(socket, status, "application/json", body.as_bytes()).await
        }
        MockReply::GzipJson { status, body } => write_gzip_json(socket, status, &body).await,
        MockReply::Text { status, body } => {
            write_simple_body(
                socket,
                status,
                "text/markdown; charset=utf-8",
                body.as_bytes(),
            )
            .await
        }
        MockReply::RangeBlob {
            data,
            chunk_size,
            chunk_delay,
        } => write_range_blob(socket, req, &data, chunk_size.max(1), chunk_delay).await,
        MockReply::FullBlobIgnoreRange { data } => {
            write_simple_body(socket, "200 OK", "application/octet-stream", &data).await
        }
        MockReply::HoldAfterPrefix {
            prefix,
            total_len,
            prefix_flushed,
        } => {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\nContent-Length: {total_len}\r\nConnection: close\r\n\r\n"
            );
            socket.write_all(hdr.as_bytes()).await?;
            socket.write_all(&prefix).await?;
            socket.flush().await?;
            prefix_flushed.notify_waiters();
            let mut probe = [0_u8; 32];
            let _ = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut probe)).await;
            Ok(())
        }
        MockReply::Redirect { location } => {
            let hdr = format!(
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            socket.write_all(hdr.as_bytes()).await?;
            socket.flush().await
        }
    }
}

async fn write_gzip_json(
    socket: &mut TcpStream,
    status: &str,
    body: &str,
) -> Result<(), std::io::Error> {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(body.as_bytes())?;
    let compressed = enc.finish()?;
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        compressed.len()
    );
    socket.write_all(hdr.as_bytes()).await?;
    socket.write_all(&compressed).await?;
    socket.flush().await
}

async fn write_range_blob(
    socket: &mut TcpStream,
    req: &RecordedRequest,
    data: &[u8],
    chunk_size: usize,
    chunk_delay: Duration,
) -> Result<(), std::io::Error> {
    let range_offset = req
        .header("range")
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|&off| off < data.len());

    let slice = if let Some(off) = range_offset {
        let end = data.len().saturating_sub(1);
        let rem = data.len() - off;
        let hdr = format!(
            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {off}-{end}/{}\r\nContent-Length: {rem}\r\nConnection: close\r\n\r\n",
            data.len()
        );
        socket.write_all(hdr.as_bytes()).await?;
        &data[off..]
    } else {
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        );
        socket.write_all(hdr.as_bytes()).await?;
        data
    };
    socket.flush().await?;

    for part in slice.chunks(chunk_size) {
        if !chunk_delay.is_zero() {
            tokio::time::sleep(chunk_delay).await;
        }
        socket.write_all(part).await?;
        socket.flush().await?;
    }
    Ok(())
}

async fn read_request(socket: &mut TcpStream) -> Result<RecordedRequest, std::io::Error> {
    let mut buf = Vec::with_capacity(1024);
    let mut scratch = [0_u8; 512];
    let end = loop {
        let n = socket.read(&mut scratch).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "closed before headers",
            ));
        }
        buf.extend_from_slice(&scratch[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };
    let text = String::from_utf8_lossy(&buf[..end]);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    Ok(RecordedRequest {
        method,
        path,
        headers,
    })
}

pub(crate) fn build_valid_gguf_bytes(pad_to_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pad_to_bytes);
    out.extend_from_slice(b"GGUF");
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(&0_u64.to_le_bytes());
    out.extend_from_slice(&4_u64.to_le_bytes());
    push_kv_str(&mut out, "general.architecture", "qwen2");
    push_kv_u32(&mut out, "qwen2.block_count", 28);
    push_kv_u32(&mut out, "qwen2.context_length", 32768);
    push_kv_u32(&mut out, "general.file_type", 15);
    while out.len() < pad_to_bytes {
        let idx = u8::try_from(out.len() % 251).unwrap_or(0);
        out.push(idx);
    }
    out
}

pub(crate) fn build_secondary_gguf_bytes(pad_to_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pad_to_bytes);
    out.extend_from_slice(b"GGUF");
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(&2_u64.to_le_bytes());
    out.extend_from_slice(&0_u64.to_le_bytes());
    while out.len() < pad_to_bytes {
        let idx = u8::try_from((out.len() * 7) % 251).unwrap_or(0);
        out.push(idx);
    }
    out
}

fn push_kv_str(buf: &mut Vec<u8>, key: &str, val: &str) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&8_u32.to_le_bytes());
    buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
    buf.extend_from_slice(val.as_bytes());
}

fn push_kv_u32(buf: &mut Vec<u8>, key: &str, val: u32) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&4_u32.to_le_bytes());
    buf.extend_from_slice(&val.to_le_bytes());
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}
