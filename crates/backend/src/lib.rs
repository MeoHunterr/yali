mod api_chunked;
mod api_http;
mod api_http_guard;
mod api_proxy;
mod api_proxy_payload;
mod api_routes;
pub mod api_server;
mod api_test_ping;
mod endpoint_guard;
pub mod http_client;
mod http_stream;
mod llama_auth;
mod llama_boot;
mod llama_child;
mod llama_cmd;
mod llama_idle;
mod llama_lease;
mod llama_pid;
pub mod llama_process;
mod llama_spec;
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
mod idle_ttl_tests;
#[cfg(test)]
mod lease_edge_tests;
#[cfg(test)]
mod lifecycle_edge_tests;
#[cfg(test)]
mod lifecycle_security_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod mock_server;
#[cfg(test)]
mod multimodal_tests;
#[cfg(test)]
mod process_test_harness;
#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod wire_and_sse_tests;

pub use api_server::{ApiUpstream, LocalApiServer};
pub use api_test_ping::{LoopbackPingResult, send_loopback_test_request};
pub use http_client::{
    CancelSignal, EndpointConfig, HttpStreamClient, MpscEventSink, bounded_event_channel,
};
pub use llama_auth::generate_server_api_key;
pub use llama_process::{
    LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager, UpstreamLease, VramSaverConfig,
};
pub use process_env::{resolve_llama_server_binary, resolve_llama_server_binary_async};
pub use provider::{BackendConfig, UnifiedInferenceProvider};
pub use sse::{ParsedSseItem, SseError, SseParser, TokenUsage};

pub const SUPPORTED_BACKENDS: [yali_core::BackendKind; 3] = [
    yali_core::BackendKind::LlamaServerLocal,
    yali_core::BackendKind::Ollama,
    yali_core::BackendKind::OpenAiCompatible,
];
