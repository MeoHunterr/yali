mod api_chunked;
mod api_http;
mod api_http_guard;
mod api_proxy;
mod api_proxy_payload;
mod api_routes;
pub mod api_server;
pub mod http_client;
mod http_stream;
mod llama_child;
pub mod llama_process;
mod process_env;
pub mod provider;
pub mod sse;
mod sse_payload;
mod think;
mod wire;
mod wire_payload;

#[cfg(test)]
mod api_security_edge_tests;
#[cfg(test)]
mod api_security_tests;
#[cfg(test)]
mod api_server_tests;
#[cfg(test)]
mod cancel_tests;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod mock_server;
#[cfg(test)]
mod multimodal_tests;
#[cfg(test)]
mod process_tests;

pub use api_server::{ApiUpstream, LocalApiServer};
pub use http_client::{
    CancelSignal, EndpointConfig, HttpStreamClient, MpscEventSink, bounded_event_channel,
};
pub use llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
pub use process_env::resolve_llama_server_binary;
pub use provider::{BackendConfig, UnifiedInferenceProvider};
pub use sse::{ParsedSseItem, SseError, SseParser, TokenUsage};

pub const SUPPORTED_BACKENDS: [yali_core::BackendKind; 3] = [
    yali_core::BackendKind::LlamaServerLocal,
    yali_core::BackendKind::Ollama,
    yali_core::BackendKind::OpenAiCompatible,
];
