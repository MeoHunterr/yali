use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Command;
use yali_core::{
    BackendKind, BoxFuture, CancellationToken, CoreError, EventSink, InferenceProvider,
    InferenceRequest, ModelDescriptor, StreamEvent,
};

use crate::endpoint_guard::{resolve_endpoint, scan_gguf_directory};
use crate::http_client::{CancelSignal, EndpointConfig, HttpStreamClient};
use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
use crate::process_env::{
    resolve_companion_library_env_async, resolve_llama_server_binary_async, scrub_sensitive_env,
};

const BINARY_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct BackendConfig {
    pub default_kind: BackendKind,
    pub llama_server: LlamaServerConfig,
    pub local_models_dir: Option<PathBuf>,
    pub ollama: EndpointConfig,
    pub openai_compatible: EndpointConfig,
}

impl Default for BackendConfig {
    fn default() -> Self {
        Self {
            default_kind: BackendKind::LlamaServerLocal,
            llama_server: LlamaServerConfig::default(),
            local_models_dir: None,
            ollama: EndpointConfig::new("http://127.0.0.1:11434"),
            openai_compatible: EndpointConfig::new("https://api.openai.com/v1"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct UnifiedInferenceProvider {
    default_kind: BackendKind,
    http: HttpStreamClient,
    llama: Arc<LlamaServerManager>,
    local_models_dir: Option<PathBuf>,
    ollama: EndpointConfig,
    openai_compatible: EndpointConfig,
}

impl UnifiedInferenceProvider {
    pub fn new(config: BackendConfig) -> Result<Self, CoreError> {
        let http = HttpStreamClient::new()?;
        let llama = Arc::new(LlamaServerManager::with_client(
            config.llama_server,
            http.reqwest_client().clone(),
        ));
        Ok(Self {
            default_kind: config.default_kind,
            http,
            llama,
            local_models_dir: config.local_models_dir,
            ollama: config.ollama,
            openai_compatible: config.openai_compatible,
        })
    }

    pub fn with_default_kind(&self, kind: BackendKind) -> Self {
        let mut cloned = self.clone();
        cloned.default_kind = kind;
        cloned
    }

    pub fn with_remote_endpoints(
        &self,
        ollama: EndpointConfig,
        openai_compatible: EndpointConfig,
    ) -> Self {
        let mut cloned = self.clone();
        cloned.ollama = ollama;
        cloned.openai_compatible = openai_compatible;
        cloned
    }

    pub fn llama_manager(&self) -> &Arc<LlamaServerManager> {
        &self.llama
    }

    pub fn http_client(&self) -> &HttpStreamClient {
        &self.http
    }

    pub async fn shutdown(&self) -> Result<(), CoreError> {
        self.llama.shutdown().await
    }

    pub async fn health_check_for(&self, kind: BackendKind) -> Result<(), CoreError> {
        match kind {
            BackendKind::LlamaServerLocal => self.check_llama_health().await,
            BackendKind::Ollama => self.http.check_health(kind, &self.ollama).await,
            BackendKind::OpenAiCompatible => {
                self.http.check_health(kind, &self.openai_compatible).await
            }
        }
    }

    pub async fn list_models_for(
        &self,
        kind: BackendKind,
    ) -> Result<Vec<ModelDescriptor>, CoreError> {
        match kind {
            BackendKind::LlamaServerLocal => self.list_local_gguf_models().await,
            BackendKind::Ollama => self.http.list_models(kind, &self.ollama).await,
            BackendKind::OpenAiCompatible => {
                self.http.list_models(kind, &self.openai_compatible).await
            }
        }
    }

    async fn check_llama_health(&self) -> Result<(), CoreError> {
        if let Some((_, base_url, api_key)) = self.llama.active_endpoint_with_key().await {
            return self
                .http
                .check_health(
                    BackendKind::LlamaServerLocal,
                    &EndpointConfig::new(base_url).with_api_key(api_key),
                )
                .await;
        }

        let configured_bin = self.llama.binary_path();
        let resolved_bin = resolve_llama_server_binary_async(configured_bin.clone())
            .await
            .ok_or_else(|| CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!(
                    "llama-server binary not found ({})",
                    configured_bin.display()
                ),
            })?;
        probe_llama_binary_version(resolved_bin).await
    }

    async fn list_local_gguf_models(&self) -> Result<Vec<ModelDescriptor>, CoreError> {
        if let Some(dir) = &self.local_models_dir {
            return scan_gguf_directory(dir).await;
        }
        if let Some((spec, _)) = self.llama.active_endpoint().await {
            let file_stem = spec
                .model_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("local-model");
            let mmproj_path = spec.mmproj_path.as_ref().map(|p| p.display().to_string());
            return Ok(vec![ModelDescriptor {
                id: file_stem.to_owned(),
                display_name: file_stem.to_owned(),
                backend: BackendKind::LlamaServerLocal,
                location: spec.model_path.display().to_string(),
                gguf: None,
                supports_vision: mmproj_path.is_some(),
                mmproj_path,
                supports_reasoning: false,
            }]);
        }
        Ok(Vec::new())
    }

    async fn route_stream(
        &self,
        request: InferenceRequest,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> Result<(), CoreError> {
        let request_id = request.request_id;
        if let Err(err) = request.validate() {
            let _ = sink
                .send(StreamEvent::Failed {
                    request_id,
                    error: err.clone(),
                })
                .await;
            return Err(err);
        }

        if request.params.vision_enabled
            && request.messages.iter().any(|m| !m.images.is_empty())
            && !request.model.is_vision_capable()
        {
            let err = CoreError::Validation(
                "Image attachments are not supported by this model (requires Vision support and a companion vision mmproj)."
                    .to_owned(),
            );
            let _ = sink
                .send(StreamEvent::Failed {
                    request_id,
                    error: err.clone(),
                })
                .await;
            return Err(err);
        }

        match request.model.backend {
            BackendKind::LlamaServerLocal => self.stream_local_llama(request, sink, cancel).await,
            BackendKind::Ollama => {
                let endpoint = resolve_endpoint(&request.model.location, &self.ollama);
                self.http
                    .stream_chat(
                        BackendKind::Ollama,
                        &endpoint,
                        request,
                        sink.as_ref(),
                        CancelSignal::from_token(cancel),
                    )
                    .await
            }
            BackendKind::OpenAiCompatible => {
                let endpoint = resolve_endpoint(&request.model.location, &self.openai_compatible);
                self.http
                    .stream_chat(
                        BackendKind::OpenAiCompatible,
                        &endpoint,
                        request,
                        sink.as_ref(),
                        CancelSignal::from_token(cancel),
                    )
                    .await
            }
        }
    }

    async fn stream_local_llama(
        &self,
        request: InferenceRequest,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> Result<(), CoreError> {
        let request_id = request.request_id;
        let spec = match build_local_launch_spec(&request) {
            Ok(spec) => spec,
            Err(err) => {
                let _ = sink
                    .send(StreamEvent::Failed {
                        request_id,
                        error: err.clone(),
                    })
                    .await;
                return Err(err);
            }
        };

        let lease = match self.llama.acquire_lease(spec, &cancel).await {
            Ok(lease) => lease,
            Err(CoreError::Cancelled) => {
                let _ = sink.send(StreamEvent::Cancelled { request_id }).await;
                return Err(CoreError::Cancelled);
            }
            Err(err) => {
                let _ = sink
                    .send(StreamEvent::Failed {
                        request_id,
                        error: err.clone(),
                    })
                    .await;
                return Err(err);
            }
        };

        let mut endpoint = EndpointConfig::new(&lease.base_url);
        if let Some(key) = &lease.api_key {
            endpoint = endpoint.with_api_key(key);
        }
        let res = self
            .http
            .stream_chat(
                BackendKind::LlamaServerLocal,
                &endpoint,
                request,
                sink.as_ref(),
                CancelSignal::from_token(cancel),
            )
            .await;
        drop(lease);
        res
    }
}

pub(crate) fn build_local_launch_spec(
    request: &InferenceRequest,
) -> Result<LlamaLaunchSpec, CoreError> {
    let ctx_size = request
        .model
        .gguf
        .as_ref()
        .map_or(request.params.context_length, |g| {
            request.params.context_length.min(g.context_length.max(1))
        });
    let attach_mmproj = request.params.vision_enabled && request.model.is_vision_capable();
    LlamaLaunchSpec::new(&request.model.location, ctx_size, request.offload_plan)?
        .with_mmproj_if_enabled(request.model.mmproj_path.as_deref(), attach_mmproj)
}

async fn probe_llama_binary_version(resolved_bin: PathBuf) -> Result<(), CoreError> {
    let lib_env = resolve_companion_library_env_async(resolved_bin.clone()).await;
    let mut cmd = Command::new(&resolved_bin);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    scrub_sensitive_env(&mut cmd);
    cmd.env_remove("LLAMA_API_KEY");
    if let Some((env_key, joined)) = lib_env {
        cmd.env(env_key, joined);
    }

    let output = tokio::time::timeout(BINARY_PROBE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| {
            CoreError::Timeout(format!(
                "timed out probing llama-server binary: {}",
                resolved_bin.display()
            ))
        })?
        .map_err(|err| CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!(
                "llama-server binary unavailable ({}): {err}",
                resolved_bin.display()
            ),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!(
                "llama-server binary check failed ({}): {stderr}",
                output.status
            ),
        });
    }
    Ok(())
}

impl InferenceProvider for UnifiedInferenceProvider {
    fn kind(&self) -> BackendKind {
        self.default_kind
    }

    fn health_check(&self) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(self.health_check_for(self.default_kind))
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelDescriptor>, CoreError>> {
        Box::pin(self.list_models_for(self.default_kind))
    }

    fn stream_chat(
        &self,
        request: InferenceRequest,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(self.route_stream(request, sink, cancel))
    }
}
