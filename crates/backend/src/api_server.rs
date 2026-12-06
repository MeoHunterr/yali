use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use yali_core::{
    ApiRequestLog, ApiServerConfig, ApiServerStatus, BackendKind, CancellationToken, CoreError,
    OffloadPlan, StorageRepository,
};

use crate::api_http::{
    RawHttpRequest, build_gguf_launch_spec, check_bearer_auth, format_gguf_models_json,
    parse_chat_body, read_http_request, status_reason, write_cors_preflight, write_json_response,
    write_openai_error,
};
pub use crate::api_proxy::ApiUpstream;
use crate::api_proxy::{SwappableLlamaUpstream, proxy_chat_completions};
use crate::llama_process::LlamaServerManager;

const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(2);

struct ServerContext {
    config: ApiServerConfig,
    http: reqwest::Client,
    storage: Arc<dyn StorageRepository>,
    upstream: Arc<dyn ApiUpstream>,
    offload_plans: Arc<RwLock<HashMap<String, OffloadPlan>>>,
    log_tx: mpsc::Sender<ApiRequestLog>,
    cancel: CancellationToken,
}

pub struct LocalApiServer {
    bound_addr: SocketAddr,
    config: ApiServerConfig,
    llama_slot: Option<Arc<SwappableLlamaUpstream>>,
    cancel: CancellationToken,
    accept_task: JoinHandle<()>,
}

impl Drop for LocalApiServer {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.accept_task.abort();
    }
}

impl LocalApiServer {
    pub async fn start(
        config: ApiServerConfig,
        storage: Arc<dyn StorageRepository>,
        llama: Arc<LlamaServerManager>,
        offload_plans: Arc<RwLock<HashMap<String, OffloadPlan>>>,
        log_tx: mpsc::Sender<ApiRequestLog>,
    ) -> Result<Self, CoreError> {
        let slot = Arc::new(SwappableLlamaUpstream {
            slot: RwLock::new(llama),
        });
        let upstream: Arc<dyn ApiUpstream> = Arc::clone(&slot) as _;
        let mut srv =
            Self::start_with_upstream(config, storage, upstream, offload_plans, log_tx).await?;
        srv.llama_slot = Some(slot);
        Ok(srv)
    }

    pub async fn start_with_upstream(
        config: ApiServerConfig,
        storage: Arc<dyn StorageRepository>,
        upstream: Arc<dyn ApiUpstream>,
        offload_plans: Arc<RwLock<HashMap<String, OffloadPlan>>>,
        log_tx: mpsc::Sender<ApiRequestLog>,
    ) -> Result<Self, CoreError> {
        config.validate()?;
        let listener = TcpListener::bind(("127.0.0.1", config.port))
            .await
            .map_err(|err| CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!("failed to bind 127.0.0.1:{}: {err}", config.port),
            })?;
        let bound_addr = listener.local_addr().map_err(|err| CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!("failed reading bound socket address: {err}"),
        })?;
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .tcp_nodelay(true)
            .build()
            .map_err(|err| CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!("failed building API proxy HTTP client: {err}"),
            })?;

        let cancel = CancellationToken::new();
        let ctx = Arc::new(ServerContext {
            config: config.clone(),
            http,
            storage,
            upstream,
            offload_plans,
            log_tx,
            cancel: cancel.clone(),
        });
        let accept_task = tokio::spawn(run_accept_loop(listener, ctx));
        Ok(Self {
            bound_addr,
            config,
            llama_slot: None,
            cancel,
            accept_task,
        })
    }

    pub const fn bound_addr(&self) -> SocketAddr {
        self.bound_addr
    }

    pub const fn port(&self) -> u16 {
        self.bound_addr.port()
    }

    pub fn endpoint_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.bound_addr.port())
    }

    pub fn status(&self) -> ApiServerStatus {
        ApiServerStatus {
            running: true,
            bind_addr: Some(self.bound_addr.to_string()),
            port: self.bound_addr.port(),
            enable_cors: self.config.enable_cors,
            require_api_key: self.config.normalized_api_key().is_some(),
        }
    }

    pub fn set_llama_manager(&self, manager: Arc<LlamaServerManager>) {
        if let Some(swappable) = &self.llama_slot {
            let mut guard = match swappable.slot.write() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            *guard = manager;
        }
    }

    pub async fn stop(mut self) {
        self.cancel.cancel();
        let _ = tokio::time::timeout(SHUTDOWN_WAIT_TIMEOUT, &mut self.accept_task).await;
        self.accept_task.abort();
    }
}

async fn run_accept_loop(listener: TcpListener, ctx: Arc<ServerContext>) {
    loop {
        let accepted = tokio::select! {
            biased;
            () = ctx.cancel.cancelled() => break,
            res = listener.accept() => res,
        };
        let Ok((socket, _)) = accepted else {
            continue;
        };
        let conn_ctx = Arc::clone(&ctx);
        tokio::spawn(async move {
            handle_connection(socket, conn_ctx).await;
        });
    }
}

async fn handle_connection(mut socket: TcpStream, ctx: Arc<ServerContext>) {
    let _ = socket.set_nodelay(true);
    let Ok(Ok(Some(req))) =
        tokio::time::timeout(HEADER_READ_TIMEOUT, read_http_request(&mut socket)).await
    else {
        return;
    };

    if req.method == "OPTIONS" && ctx.config.enable_cors {
        let _ = write_cors_preflight(&mut socket).await;
        return;
    }

    let started_at = Instant::now();
    let timestamp_unix_ms = now_unix_ms();
    let method = req.method.clone();
    let path = req.path.clone();

    let (status, model, tokens_per_second) = dispatch_request(&mut socket, &ctx, req).await;
    let latency_ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
    let _ = ctx.log_tx.try_send(ApiRequestLog {
        timestamp_unix_ms,
        method,
        path,
        model,
        status,
        latency_ms,
        tokens_per_second,
    });
}

async fn dispatch_request(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    req: RawHttpRequest,
) -> (u16, Option<String>, Option<f64>) {
    let cors = ctx.config.enable_cors;
    if req.path == "/health" {
        if req.method != "GET" {
            let st = write_openai_error(
                socket,
                405,
                "Method Not Allowed",
                "invalid_request_error",
                "GET required",
                cors,
            )
            .await
            .unwrap_or(405);
            return (st, None, None);
        }
        let _ = write_json_response(socket, 200, "OK", "{\"status\":\"ok\"}", cors).await;
        return (200, None, None);
    }

    if let Some(expected_key) = ctx.config.normalized_api_key()
        && !check_bearer_auth(&req, expected_key)
    {
        let st = write_openai_error(
            socket,
            401,
            "Unauthorized",
            "authentication_error",
            "invalid or missing bearer token",
            cors,
        )
        .await
        .unwrap_or(401);
        return (st, None, None);
    }

    dispatch_v1_route(socket, ctx, req).await
}

async fn dispatch_v1_route(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    req: RawHttpRequest,
) -> (u16, Option<String>, Option<f64>) {
    let cors = ctx.config.enable_cors;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1/models") => (handle_list_models(socket, ctx).await, None, None),
        ("POST", "/v1/chat/completions") => handle_chat_completions(socket, ctx, &req.body).await,
        (_, "/v1/models" | "/v1/chat/completions") => {
            let st = write_openai_error(
                socket,
                405,
                "Method Not Allowed",
                "invalid_request_error",
                "method not allowed",
                cors,
            )
            .await
            .unwrap_or(405);
            (st, None, None)
        }
        _ => {
            let st = write_openai_error(
                socket,
                404,
                "Not Found",
                "invalid_request_error",
                "route not found",
                cors,
            )
            .await
            .unwrap_or(404);
            (st, None, None)
        }
    }
}

async fn handle_list_models(socket: &mut TcpStream, ctx: &ServerContext) -> u16 {
    let storage = Arc::clone(&ctx.storage);
    let Ok(Ok(models)) = tokio::task::spawn_blocking(move || storage.list_models()).await else {
        return write_openai_error(
            socket,
            500,
            "Internal Server Error",
            "server_error",
            "failed to query registered models",
            ctx.config.enable_cors,
        )
        .await
        .unwrap_or(500);
    };
    let payload = format_gguf_models_json(models);
    let _ = write_json_response(socket, 200, "OK", &payload, ctx.config.enable_cors).await;
    200
}

async fn handle_chat_completions(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    raw_body: &[u8],
) -> (u16, Option<String>, Option<f64>) {
    let cors = ctx.config.enable_cors;
    let (body_json, req_model, _stream) = match parse_chat_body(raw_body) {
        Ok(parsed) => parsed,
        Err((maybe_model, msg)) => {
            let st = write_openai_error(
                socket,
                400,
                "Bad Request",
                "invalid_request_error",
                msg,
                cors,
            )
            .await
            .unwrap_or(400);
            return (st, maybe_model, None);
        }
    };
    let upstream_url = match ensure_gguf_upstream(ctx, &req_model).await {
        Ok(url) => url,
        Err((code, msg)) => {
            let st =
                write_openai_error(socket, code, status_reason(code), "model_error", &msg, cors)
                    .await
                    .unwrap_or(code);
            return (st, Some(req_model), None);
        }
    };
    let (status, tps) = proxy_chat_completions(
        &ctx.http,
        &upstream_url,
        body_json,
        cors,
        &ctx.cancel,
        socket,
    )
    .await
    .unwrap_or((502, None));
    (status, Some(req_model), tps)
}

async fn ensure_gguf_upstream(
    ctx: &ServerContext,
    model_key: &str,
) -> Result<String, (u16, String)> {
    let storage = Arc::clone(&ctx.storage);
    let models = tokio::task::spawn_blocking(move || storage.list_models())
        .await
        .map_err(|e| (500_u16, format!("storage join error: {e}")))?
        .map_err(|e| (500_u16, e.to_string()))?;
    let spec = {
        let guard = match ctx.offload_plans.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        build_gguf_launch_spec(models, model_key, &guard)?
    };
    ctx.upstream
        .resolve_model_endpoint(spec, &ctx.cancel)
        .await
        .map_err(|err| match err {
            CoreError::Timeout(msg) => (504_u16, msg),
            CoreError::NotFound { .. } => (404_u16, err.to_string()),
            other => (502_u16, other.to_string()),
        })
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_i64, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
