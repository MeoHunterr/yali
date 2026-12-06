use serde::Deserialize;

use crate::sse::{ParsedSseItem, TokenUsage};

#[derive(Debug, Deserialize)]
pub(crate) struct ChatCompletionChunk {
    #[serde(default)]
    pub choices: Vec<StreamChoice>,
    pub message: Option<ChoiceDelta>,
    pub done: Option<bool>,
    pub usage: Option<RawUsage>,
    pub timings: Option<LlamaTimings>,
    pub prompt_eval_count: Option<u32>,
    pub eval_count: Option<u32>,
    pub error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct StreamChoice {
    #[serde(default)]
    pub delta: ChoiceDelta,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ChoiceDelta {
    pub content: Option<String>,
    pub reasoning_content: Option<String>,
    pub reasoning: Option<String>,
    pub thinking: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawUsage {
    #[serde(default)]
    pub prompt_tokens: u32,
    #[serde(default)]
    pub completion_tokens: u32,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LlamaTimings {
    pub prompt_n: Option<u32>,
    pub predicted_n: Option<u32>,
}

pub(crate) fn is_complete_json_object(s: &str) -> bool {
    s.starts_with('{')
        && s.ends_with('}')
        && serde_json::from_str::<serde::de::IgnoredAny>(s).is_ok()
}

pub(crate) fn append_usage_items(
    usage: Option<RawUsage>,
    timings: Option<LlamaTimings>,
    prompt_eval_count: Option<u32>,
    eval_count: Option<u32>,
    items: &mut Vec<ParsedSseItem>,
) {
    if let Some(usage) = usage {
        items.push(ParsedSseItem::Usage(TokenUsage {
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
        }));
    } else if let Some(timings) = timings
        && (timings.prompt_n.is_some() || timings.predicted_n.is_some())
    {
        items.push(ParsedSseItem::Usage(TokenUsage {
            prompt_tokens: timings.prompt_n.unwrap_or(0),
            completion_tokens: timings.predicted_n.unwrap_or(0),
        }));
    } else if prompt_eval_count.is_some() || eval_count.is_some() {
        items.push(ParsedSseItem::Usage(TokenUsage {
            prompt_tokens: prompt_eval_count.unwrap_or(0),
            completion_tokens: eval_count.unwrap_or(0),
        }));
    }
}

pub(crate) fn extract_error_message(raw: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        let extracted = val
            .get("error")
            .and_then(|err| err.get("message").and_then(serde_json::Value::as_str))
            .or_else(|| val.get("error").and_then(serde_json::Value::as_str))
            .or_else(|| val.get("message").and_then(serde_json::Value::as_str));
        if let Some(msg) = extracted {
            return msg.to_owned();
        }
    }
    raw.trim().to_owned()
}
