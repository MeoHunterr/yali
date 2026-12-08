use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;
use yali_core::{
    ApiRequestLog, ApiServerConfig, ApiServerStatus, BackendKind, BoxFuture, CancellationToken,
    CoreError, GenerationParams, MAX_CONTEXT_LENGTH, OffloadPlan, StorageRepository,
};

use crate::api_http_guard::write_openai_error;
use crate::api_routes::handle_connection;
use crate::llama_process::{LlamaLaunchSpec, LlamaServerManager, UpstreamLease, VramSaverConfig};

pub trait ApiUpstream: Send + Sync {
    fn resolve_model_endpoint<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>>;

    fn resolve_model_lease<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<UpstreamLease, CoreError>> {
        Box::pin(async move {
            let base_url = self.resolve_model_endpoint(spec, cancel).await?;
            Ok(UpstreamLease::unmanaged(base_url))
        })
    }
}

impl ApiUpstream for LlamaServerManager {
    fn resolve_model_endpoint<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>> {
        Box::pin(self.ensure_running(spec, cancel))
    }

    fn resolve_model_lease<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<UpstreamLease, CoreError>> {
        Box::pin(self.acquire_lease(spec, cancel))
    }
}

pub(crate) struct SwappableLlamaUpstream {
    pub slot: RwLock<Arc<LlamaServerManager>>,
}

impl ApiUpstream for SwappableLlamaUpstream {
    fn resolve_model_endpoint<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>> {
        let mgr = match self.slot.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        };
        Box::pin(async move { mgr.ensure_running(spec, cancel).await })
    }

    fn resolve_model_lease<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<UpstreamLease, CoreError>> {
        let mgr = match self.slot.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        };
        Box::pin(async move { mgr.acquire_lease(spec, cancel).await })
    }
}

const SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(50);
const MAX_CONCURRENT_CONNECTIONS: usize = 64;
const MAX_OVERLOAD_RESPONSES: usize = 16;

pub(crate) struct ServerContext {
    pub config: ApiServerConfig,
    pub http: reqwest::Client,
    pub storage: Arc<dyn StorageRepository>,
    pub upstream: Arc<dyn ApiUpstream>,
    pub offload_plans: Arc<RwLock<HashMap<String, OffloadPlan>>>,
    pub vram_saver: Arc<RwLock<VramSaverConfig>>,
    pub default_ctx_size: Arc<AtomicU32>,
    pub default_vision_enabled: Arc<AtomicBool>,
    pub log_tx: mpsc::Sender<ApiRequestLog>,
    pub cancel: CancellationToken,
}

pub struct LocalApiServer {
    bound_addr: SocketAddr,
    config: ApiServerConfig,
    llama_slot: Option<Arc<SwappableLlamaUpstream>>,
    vram_saver: Arc<RwLock<VramSaverConfig>>,
    default_ctx_size: Arc<AtomicU32>,
    default_vision_enabled: Arc<AtomicBool>,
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
        let vram_saver = Arc::new(RwLock::new(VramSaverConfig::default()));
        let default_ctx_size = Arc::new(AtomicU32::new(GenerationParams::default().context_length));
        let default_vision_enabled =
            Arc::new(AtomicBool::new(GenerationParams::default().vision_enabled));
        let ctx = Arc::new(ServerContext {
            config: config.clone(),
            http,
            storage,
            upstream,
            offload_plans,
            vram_saver: Arc::clone(&vram_saver),
            default_ctx_size: Arc::clone(&default_ctx_size),
            default_vision_enabled: Arc::clone(&default_vision_enabled),
            log_tx,
            cancel: cancel.clone(),
        });
        let accept_task = tokio::spawn(run_accept_loop(listener, ctx));
        Ok(Self {
            bound_addr,
            config,
            llama_slot: None,
            vram_saver,
            default_ctx_size,
            default_vision_enabled,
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

    pub fn set_vram_saver(&self, config: VramSaverConfig) {
        let mut guard = match self.vram_saver.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = VramSaverConfig::new(config.flash_attention, config.kv_cache_quant);
    }

    pub fn set_default_ctx_size(&self, ctx_size: u32) {
        let clamped = ctx_size.clamp(1, MAX_CONTEXT_LENGTH);
        self.default_ctx_size.store(clamped, Ordering::Release);
    }

    pub fn set_default_vision_enabled(&self, enabled: bool) {
        self.default_vision_enabled
            .store(enabled, Ordering::Release);
    }

    pub async fn stop(mut self) {
        self.cancel.cancel();
        let _ = tokio::time::timeout(SHUTDOWN_WAIT_TIMEOUT, &mut self.accept_task).await;
        self.accept_task.abort();
    }
}

async fn run_accept_loop(listener: TcpListener, ctx: Arc<ServerContext>) {
    let conn_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
    let overload_sem = Arc::new(Semaphore::new(MAX_OVERLOAD_RESPONSES));

    loop {
        let accepted = tokio::select! {
            biased;
            () = ctx.cancel.cancelled() => break,
            res = listener.accept() => res,
        };
        let Ok((mut socket, _)) = accepted else {
            // Back off on transient accept failures (e.g. EMFILE) to avoid a 100% CPU spin loop.
            tokio::select! {
                biased;
                () = ctx.cancel.cancelled() => break,
                () = tokio::time::sleep(ACCEPT_ERROR_BACKOFF) => continue,
            }
        };
        if let Ok(permit) = Arc::clone(&conn_sem).try_acquire_owned() {
            let conn_ctx = Arc::clone(&ctx);
            tokio::spawn(async move {
                let _permit = permit;
                handle_connection(socket, conn_ctx).await;
            });
        } else if let Ok(permit) = Arc::clone(&overload_sem).try_acquire_owned() {
            tokio::spawn(async move {
                let _permit = permit;
                let _ = write_openai_error(
                    &mut socket,
                    503,
                    "Service Unavailable",
                    "server_error",
                    "too many concurrent connections",
                    false,
                )
                .await;
                // Send FIN and drain buffered request bytes so close() does not emit TCP RST over the 503 reply.
                let _ = socket.shutdown().await;
                let mut drain = [0_u8; 4096];
                let _ =
                    tokio::time::timeout(Duration::from_millis(50), socket.read(&mut drain)).await;
            });
        }
    }
}
