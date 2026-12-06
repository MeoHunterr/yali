use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Command;
use yali_core::{
    BackendKind, BoxFuture, CancellationToken, CoreError, EventSink, InferenceProvider,
    InferenceRequest, ModelDescriptor, StreamEvent,
};

use crate::http_client::{CancelSignal, EndpointConfig, HttpStreamClient};
use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
use crate::process_env::{apply_companion_library_env, resolve_llama_server_binary};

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
        if let Some((_, base_url)) = self.llama.active_endpoint().await {
            return self
                .http
                .check_health(
                    BackendKind::LlamaServerLocal,
                    &EndpointConfig::new(base_url),
                )
                .await;
        }

        let resolved_bin =
            resolve_llama_server_binary(self.llama.binary_path()).ok_or_else(|| {
                CoreError::Backend {
                    kind: BackendKind::LlamaServerLocal,
                    message: format!(
                        "llama-server binary not found ({})",
                        self.llama.binary_path().display()
                    ),
                }
            })?;

        let mut cmd = Command::new(&resolved_bin);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        apply_companion_library_env(&mut cmd, &resolved_bin);

        let output_fut = cmd.output();
        let output = tokio::time::timeout(BINARY_PROBE_TIMEOUT, output_fut)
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
        let spec = match LlamaLaunchSpec::new(
            &request.model.location,
            request.params.context_length,
            request.offload_plan,
        )
        .and_then(|s| {
            s.with_mmproj_if_enabled(
                request.model.mmproj_path.as_deref(),
                request.params.vision_enabled,
            )
        }) {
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

        let base_url = match self.llama.ensure_running(spec, &cancel).await {
            Ok(url) => url,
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

        let endpoint = EndpointConfig::new(base_url);
        self.http
            .stream_chat(
                BackendKind::LlamaServerLocal,
                &endpoint,
                request,
                sink.as_ref(),
                CancelSignal::from_token(cancel),
            )
            .await
    }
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

fn resolve_endpoint(model_location: &str, fallback: &EndpointConfig) -> EndpointConfig {
    let trimmed = model_location.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        EndpointConfig {
            base_url: trimmed.to_owned(),
            api_key: fallback.api_key.clone(),
        }
    } else {
        fallback.clone()
    }
}

async fn scan_gguf_directory(dir: &Path) -> Result<Vec<ModelDescriptor>, CoreError> {
    let mut entries = tokio::fs::read_dir(dir)
        .await
        .map_err(|_| CoreError::NotFound {
            entity: "models_directory".to_owned(),
            id: dir.display().to_string(),
        })?;

    let mut models = Vec::new();
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|err| CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!("failed reading models directory {}: {err}", dir.display()),
        })?
    {
        let path = entry.path();
        let is_gguf = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"));
        if !is_gguf {
            continue;
        }
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("model")
            .to_owned();
        models.push(ModelDescriptor {
            id: stem.clone(),
            display_name: stem,
            backend: BackendKind::LlamaServerLocal,
            location: path.display().to_string(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        });
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}
