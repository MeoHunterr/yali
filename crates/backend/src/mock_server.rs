use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify};
use yali_core::{
    BoxFuture, CancellationToken, ChatMessage, Conversation, ConversationId, CoreError, DownloadId,
    DownloadJob, ModelDescriptor, StorageRepository,
};

use crate::api_server::ApiUpstream;
use crate::llama_process::LlamaLaunchSpec;

#[derive(Debug, Clone)]
pub(crate) struct RecordedHttpRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl RecordedHttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Clone)]
pub(crate) enum MockReply {
    Json {
        status: &'static str,
        body: String,
    },
    SseChunks {
        chunks: Vec<Vec<u8>>,
        chunk_delay: Duration,
    },
    HoldAfterFirstChunk {
        first_chunk: Vec<u8>,
        first_sent: Arc<Notify>,
        client_disconnected: Arc<Notify>,
    },
}

pub(crate) struct MockHttpServer {
    pub base_url: String,
    requests: Arc<Mutex<Vec<RecordedHttpRequest>>>,
    task: tokio::task::JoinHandle<()>,
}

impl MockHttpServer {
    pub async fn start(replies: Vec<MockReply>) -> Result<Self, std::io::Error> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let req_store = Arc::clone(&requests);
        let queue = Arc::new(Mutex::new(std::collections::VecDeque::from(replies)));

        let task = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                let next_reply = {
                    let mut guard = queue.lock().await;
                    guard.pop_front()
                };
                let Some(reply) = next_reply else {
                    break;
                };
                let store = Arc::clone(&req_store);
                tokio::spawn(async move {
                    let _ = handle_connection(socket, reply, store).await;
                });
            }
        });

        Ok(Self {
            base_url: format!("http://127.0.0.1:{port}"),
            requests,
            task,
        })
    }

    pub async fn recorded_requests(&self) -> Vec<RecordedHttpRequest> {
        self.requests.lock().await.clone()
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle_connection(
    mut socket: TcpStream,
    reply: MockReply,
    store: Arc<Mutex<Vec<RecordedHttpRequest>>>,
) -> Result<(), std::io::Error> {
    let _ = socket.set_nodelay(true);
    let recorded = read_http_request(&mut socket).await?;
    store.lock().await.push(recorded);

    match reply {
        MockReply::Json { status, body } => {
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await?;
            socket.write_all(body.as_bytes()).await?;
            socket.flush().await?;
        }
        MockReply::SseChunks {
            chunks,
            chunk_delay,
        } => {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
            socket.write_all(head.as_bytes()).await?;
            socket.flush().await?;
            for chunk in chunks {
                if !chunk_delay.is_zero() {
                    tokio::time::sleep(chunk_delay).await;
                }
                socket.write_all(&chunk).await?;
                socket.flush().await?;
            }
        }
        MockReply::HoldAfterFirstChunk {
            first_chunk,
            first_sent,
            client_disconnected,
        } => {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
            socket.write_all(head.as_bytes()).await?;
            socket.write_all(&first_chunk).await?;
            socket.flush().await?;
            first_sent.notify_waiters();

            let mut probe = [0_u8; 64];
            let _ = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut probe)).await;
            client_disconnected.notify_waiters();
        }
    }
    Ok(())
}

pub(crate) async fn read_http_request(
    socket: &mut TcpStream,
) -> Result<RecordedHttpRequest, std::io::Error> {
    let mut buf = Vec::with_capacity(2048);
    let mut temp = [0_u8; 1024];
    let header_end = loop {
        let n = socket.read(&mut temp).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "connection closed before HTTP headers completed",
            ));
        }
        buf.extend_from_slice(&temp[..n]);
        if let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos;
        }
    };

    let header_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_str.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();

    let mut headers = Vec::new();
    let mut content_length = 0_usize;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let trimmed = val.trim().to_owned();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = trimmed.parse::<usize>().unwrap_or(0);
            }
            headers.push((name.trim().to_owned(), trimmed));
        }
    }

    let body_start = header_end + 4;
    while buf.len() < body_start.saturating_add(content_length) {
        let n = socket.read(&mut temp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&temp[..n]);
    }
    let body_end = body_start.saturating_add(content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[body_start..body_end]).into_owned();

    Ok(RecordedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

#[derive(Default)]
pub(crate) struct MockModelStorage {
    models: StdMutex<Vec<ModelDescriptor>>,
}

impl MockModelStorage {
    pub fn with_models(models: Vec<ModelDescriptor>) -> Arc<dyn StorageRepository> {
        Arc::new(Self {
            models: StdMutex::new(models),
        })
    }
}

impl StorageRepository for MockModelStorage {
    fn save_conversation(&self, _: &Conversation) -> Result<(), CoreError> {
        Ok(())
    }
    fn load_conversation(&self, _: &ConversationId) -> Result<Option<Conversation>, CoreError> {
        Ok(None)
    }
    fn list_conversations(&self) -> Result<Vec<Conversation>, CoreError> {
        Ok(Vec::new())
    }
    fn delete_conversation(&self, _: &ConversationId) -> Result<(), CoreError> {
        Ok(())
    }
    fn append_message(&self, _: &ChatMessage) -> Result<(), CoreError> {
        Ok(())
    }
    fn upsert_model(&self, m: &ModelDescriptor) -> Result<(), CoreError> {
        self.models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(m.clone());
        Ok(())
    }
    fn list_models(&self) -> Result<Vec<ModelDescriptor>, CoreError> {
        Ok(self
            .models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone())
    }
    fn upsert_download(&self, _: &DownloadJob) -> Result<(), CoreError> {
        Ok(())
    }
    fn get_download(&self, _: &DownloadId) -> Result<Option<DownloadJob>, CoreError> {
        Ok(None)
    }
    fn list_downloads(&self) -> Result<Vec<DownloadJob>, CoreError> {
        Ok(Vec::new())
    }
    fn delete_download(&self, _: &DownloadId) -> Result<(), CoreError> {
        Ok(())
    }
    fn save_hf_token(&self, _: Option<&str>) -> Result<(), CoreError> {
        Ok(())
    }
    fn load_hf_token(&self) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn save_llama_binary_path(&self, _: Option<&str>) -> Result<(), CoreError> {
        Ok(())
    }
    fn load_llama_binary_path(&self) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn save_theme_mode(&self, _: yali_core::ThemeMode) -> Result<(), CoreError> {
        Ok(())
    }
    fn load_theme_mode(&self) -> Result<yali_core::ThemeMode, CoreError> {
        Ok(yali_core::ThemeMode::default())
    }
}

pub(crate) struct StaticUpstream(pub String);

impl ApiUpstream for StaticUpstream {
    fn resolve_model_endpoint<'a>(
        &'a self,
        _spec: LlamaLaunchSpec,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>> {
        let url = self.0.clone();
        Box::pin(async move { Ok(url) })
    }
}
