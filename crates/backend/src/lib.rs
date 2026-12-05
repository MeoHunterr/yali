pub mod http_client;
pub mod llama_process;
pub mod provider;
pub mod sse;
mod wire;

#[cfg(test)]
mod cancel_tests;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod mock_server;
#[cfg(test)]
mod process_tests;

pub use http_client::{
    CancelSignal, EndpointConfig, HttpStreamClient, MpscEventSink, bounded_event_channel,
};
pub use llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
pub use provider::{BackendConfig, UnifiedInferenceProvider};
pub use sse::{ParsedSseItem, SseError, SseParser, TokenUsage};

pub const SUPPORTED_BACKENDS: [yali_core::BackendKind; 3] = [
    yali_core::BackendKind::LlamaServerLocal,
    yali_core::BackendKind::Ollama,
    yali_core::BackendKind::OpenAiCompatible,
];
