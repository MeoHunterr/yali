use serde::{Deserialize, Serialize};
use yali_core::{BackendKind, ChatMessage, InferenceRequest, ModelDescriptor, Role};

#[derive(Debug, Serialize)]
pub(crate) struct WireChatRequest<'a> {
    pub model: &'a str,
    pub messages: Vec<WireMessage<'a>>,
    pub temperature: f32,
    pub top_p: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_options: Option<WireStreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_template_kwargs: Option<WireChatTemplateKwargs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub think: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<WireOllamaOptions>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireChatTemplateKwargs {
    pub enable_thinking: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireMessage<'a> {
    pub role: &'static str,
    pub content: WireMessageContent<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<&'a str>>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum WireMessageContent<'a> {
    Text(&'a str),
    Parts(Vec<WireContentPart<'a>>),
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum WireContentPart<'a> {
    Text { text: &'a str },
    ImageUrl { image_url: WireImageUrl },
}

#[derive(Debug, Serialize)]
pub(crate) struct WireImageUrl {
    pub url: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireStreamOptions {
    pub include_usage: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireOllamaOptions {
    pub num_ctx: u32,
    pub temperature: f32,
    pub top_p: f32,
    pub min_p: f32,
    pub repeat_penalty: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_predict: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
}

impl<'a> WireChatRequest<'a> {
    pub(crate) fn from_request(kind: BackendKind, req: &'a InferenceRequest) -> Self {
        let messages = collect_wire_messages(kind, req);
        let ollama_think = (kind == BackendKind::Ollama
            && (req.model.supports_reasoning || req.params.thinking_enabled))
            .then_some(req.params.thinking_enabled);
        let is_llama = kind == BackendKind::LlamaServerLocal;
        let is_ollama = kind == BackendKind::Ollama;

        Self {
            model: &req.model.id,
            messages,
            temperature: req.params.temperature,
            top_p: req.params.top_p,
            min_p: is_llama.then_some(req.params.min_p),
            repeat_penalty: is_llama.then_some(req.params.repeat_penalty),
            max_tokens: (!is_ollama).then_some(req.params.max_tokens).flatten(),
            seed: req.params.seed,
            stream: true,
            stream_options: (!is_ollama).then_some(WireStreamOptions {
                include_usage: true,
            }),
            chat_template_kwargs: is_llama.then_some(WireChatTemplateKwargs {
                enable_thinking: req.params.thinking_enabled,
            }),
            think: ollama_think,
            options: is_ollama.then_some(WireOllamaOptions {
                num_ctx: req.params.context_length,
                temperature: req.params.temperature,
                top_p: req.params.top_p,
                min_p: req.params.min_p,
                repeat_penalty: req.params.repeat_penalty,
                num_predict: req.params.max_tokens,
                seed: req.params.seed,
            }),
        }
    }
}

fn collect_wire_messages(kind: BackendKind, req: &InferenceRequest) -> Vec<WireMessage<'_>> {
    let mut messages = Vec::with_capacity(req.messages.len() + 1);
    if let Some(sys) = req.params.system_prompt.as_deref()
        && !sys.trim().is_empty()
    {
        let already_prefixed = req
            .messages
            .first()
            .is_some_and(|m| m.role == Role::System && m.content == sys);
        if !already_prefixed {
            messages.push(WireMessage {
                role: "system",
                content: WireMessageContent::Text(sys),
                images: None,
            });
        }
    }
    for msg in &req.messages {
        messages.push(WireMessage::from_chat_message(
            kind,
            msg,
            req.params.vision_enabled,
        ));
    }
    messages
}

impl<'a> WireMessage<'a> {
    fn from_chat_message(kind: BackendKind, msg: &'a ChatMessage, vision_enabled: bool) -> Self {
        let role = match msg.role {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        if !vision_enabled || msg.images.is_empty() {
            return Self {
                role,
                content: WireMessageContent::Text(&msg.content),
                images: None,
            };
        }
        if kind == BackendKind::Ollama {
            let encoded = msg
                .images
                .iter()
                .map(|img| img.data_base64.as_str())
                .collect();
            return Self {
                role,
                content: WireMessageContent::Text(&msg.content),
                images: Some(encoded),
            };
        }
        let mut parts = Vec::with_capacity(msg.images.len() + 1);
        if !msg.content.is_empty() {
            parts.push(WireContentPart::Text { text: &msg.content });
        }
        for img in &msg.images {
            parts.push(WireContentPart::ImageUrl {
                image_url: WireImageUrl {
                    url: img.data_url(),
                },
            });
        }
        Self {
            role,
            content: WireMessageContent::Parts(parts),
            images: None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireModelsPayload {
    #[serde(default)]
    pub data: Vec<WireOpenAiModel>,
    #[serde(default)]
    pub models: Vec<WireOllamaModel>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireOpenAiModel {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireOllamaModel {
    pub name: String,
}

impl WireModelsPayload {
    pub(crate) fn into_descriptors(
        self,
        kind: BackendKind,
        base_url: &str,
    ) -> Vec<ModelDescriptor> {
        let mut out = Vec::new();
        for item in self.models {
            if !item.name.trim().is_empty() {
                let reasoning = looks_like_reasoning_model(&item.name);
                let vision = looks_like_vision_model(&item.name);
                out.push(ModelDescriptor {
                    id: item.name.clone(),
                    display_name: item.name,
                    backend: kind,
                    location: base_url.to_owned(),
                    gguf: None,
                    mmproj_path: None,
                    supports_reasoning: reasoning,
                    supports_vision: vision,
                });
            }
        }
        for item in self.data {
            if !item.id.trim().is_empty() {
                let reasoning = looks_like_reasoning_model(&item.id);
                let vision = looks_like_vision_model(&item.id);
                out.push(ModelDescriptor {
                    id: item.id.clone(),
                    display_name: item.id,
                    backend: kind,
                    location: base_url.to_owned(),
                    gguf: None,
                    mmproj_path: None,
                    supports_reasoning: reasoning,
                    supports_vision: vision,
                });
            }
        }
        out
    }
}

fn is_non_chat_model_id(lower: &str) -> bool {
    lower.contains("-asr")
        || lower.contains("_asr")
        || lower.contains("whisper")
        || lower.contains("embed")
        || lower.contains("rerank")
        || lower.contains("bge-")
}

fn looks_like_reasoning_model(model_id: &str) -> bool {
    let lower = model_id.to_ascii_lowercase();
    if is_non_chat_model_id(&lower) {
        return false;
    }
    lower.contains("deepseek-r1")
        || lower.contains("qwq")
        || lower.contains("qwen3")
        || lower.contains("glm-z1")
        || lower.contains("thinking")
        || lower.contains("reasoner")
}

pub(crate) fn looks_like_vision_model(model_id: &str) -> bool {
    let lower = model_id.to_ascii_lowercase();
    if is_non_chat_model_id(&lower) {
        return false;
    }
    lower.contains("gpt-4o")
        || lower.contains("gpt-4.1")
        || lower.contains("gpt-4-turbo")
        || lower.contains("claude-3")
        || lower.contains("claude-sonnet")
        || lower.contains("claude-opus")
        || lower.contains("gemini")
        || lower.contains("llava")
        || lower.contains("-vl")
        || lower.contains("vision")
        || lower.contains("pixtral")
        || lower.contains("minicpm-v")
        || lower.contains("internvl")
        || lower.contains("moondream")
        || is_gemma3_vision_variant(&lower)
}

fn is_gemma3_vision_variant(lower: &str) -> bool {
    if !(lower.contains("gemma-3") || lower.contains("gemma3")) {
        return false;
    }
    if lower.contains("1b") || lower.contains("270m") {
        return false;
    }
    lower.contains("4b")
        || lower.contains("12b")
        || lower.contains("27b")
        || lower == "gemma3"
        || lower == "gemma3:latest"
}
