use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::sse::{ParsedSseItem, SseParser};
use crate::wire::StreamTimingTracker;

const ALLOWED_OPENAI_CHAT_FIELDS: &[&str] = &[
    "model",
    "messages",
    "temperature",
    "top_p",
    "max_tokens",
    "max_completion_tokens",
    "stream",
    "stream_options",
    "stop",
    "presence_penalty",
    "frequency_penalty",
    "n",
    "seed",
    "response_format",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "user",
    "logprobs",
    "top_logprobs",
    "logit_bias",
];

const MAX_ALLOWED_COMPLETION_TOKENS: u64 = 1_048_576;
const MAX_ALLOWED_CHOICES: u64 = 8;

pub(crate) fn sanitize_openai_chat_request(raw: Value) -> Value {
    let Some(obj) = raw.as_object() else {
        return Value::Object(Map::new());
    };
    let mut filtered = Map::with_capacity(obj.len().min(ALLOWED_OPENAI_CHAT_FIELDS.len()));
    for (key, val) in obj {
        if !ALLOWED_OPENAI_CHAT_FIELDS.contains(&key.as_str()) {
            continue;
        }
        match key.as_str() {
            "max_tokens" | "max_completion_tokens" => {
                if val
                    .as_u64()
                    .is_some_and(|n| (1..=MAX_ALLOWED_COMPLETION_TOKENS).contains(&n))
                {
                    filtered.insert(key.clone(), val.clone());
                }
            }
            "n" => {
                if val
                    .as_u64()
                    .is_some_and(|n| (1..=MAX_ALLOWED_CHOICES).contains(&n))
                {
                    filtered.insert(key.clone(), val.clone());
                }
            }
            "response_format" => {
                if let Some(clean_rf) = sanitize_response_format(val) {
                    filtered.insert(key.clone(), clean_rf);
                }
            }
            "stream_options" => {
                if let Some(include_usage) = val.get("include_usage").and_then(Value::as_bool) {
                    filtered.insert(key.clone(), json!({ "include_usage": include_usage }));
                }
            }
            _ => {
                filtered.insert(key.clone(), val.clone());
            }
        }
    }
    Value::Object(filtered)
}

fn sanitize_response_format(val: &Value) -> Option<Value> {
    let rf_type = val.get("type").and_then(Value::as_str)?;
    match rf_type {
        "text" | "json_object" => Some(json!({ "type": rf_type })),
        "json_schema" => {
            let schema = val.get("json_schema")?;
            if schema.is_object() {
                Some(json!({ "type": "json_schema", "json_schema": schema }))
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(crate) fn record_sse_metrics(
    items: &[ParsedSseItem],
    tracker: &mut StreamTimingTracker,
    measured_tps: &mut Option<f64>,
) {
    let now = Instant::now();
    for item in items {
        match item {
            ParsedSseItem::ReasoningDelta(_) | ParsedSseItem::ContentDelta(_) => {
                tracker.record_delta(now);
            }
            ParsedSseItem::Usage(u) => {
                let stats = tracker.build_stats(u.prompt_tokens, u.completion_tokens, now);
                if stats.tokens_per_second > 0.0 {
                    *measured_tps = Some(stats.tokens_per_second);
                }
            }
            ParsedSseItem::FinishReason(_) | ParsedSseItem::Done => {}
        }
    }
}

pub(crate) fn extract_json_tps(val: &Value, elapsed_secs: f64) -> Option<f64> {
    if let Some(native_tps) = val
        .get("timings")
        .and_then(|t| t.get("predicted_per_second"))
        .and_then(Value::as_f64)
        .filter(|&v| v.is_finite() && v > 0.0)
    {
        return Some(native_tps);
    }
    let completion_tokens = val
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64)?;
    if completion_tokens == 0 {
        return None;
    }
    let computed = (completion_tokens as f64) / elapsed_secs;
    computed.is_finite().then_some(computed)
}

pub(crate) fn synthesize_json_from_sse(
    raw_sse: &[u8],
    model_id: &str,
    started_at: Instant,
) -> (String, Option<f64>) {
    let (content, reasoning, finish_reason, prompt_tokens, completion_tokens, measured_tps) =
        collect_sse_completion(raw_sse, started_at);
    let mut message = json!({ "role": "assistant", "content": content });
    if !reasoning.is_empty()
        && let Some(obj) = message.as_object_mut()
    {
        obj.insert("reasoning_content".to_owned(), Value::String(reasoning));
    }
    let payload = json!({
        "id": "chatcmpl-yali",
        "object": "chat.completion",
        "model": model_id,
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": finish_reason,
        }],
        "usage": {
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens.saturating_add(completion_tokens),
        }
    });
    (payload.to_string(), measured_tps)
}

fn collect_sse_completion(
    raw_sse: &[u8],
    started_at: Instant,
) -> (String, String, String, u32, u32, Option<f64>) {
    let mut parser = SseParser::new();
    let mut tracker = StreamTimingTracker::new(started_at);
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut finish_reason = "stop".to_owned();
    let (mut prompt_tokens, mut completion_tokens, mut tps) = (0_u32, 0_u32, None);

    let mut items = parser.push_bytes(raw_sse).unwrap_or_default();
    if let Ok(mut tail) = parser.finish() {
        items.append(&mut tail);
    }
    let now = Instant::now();
    for item in items {
        match item {
            ParsedSseItem::ContentDelta(d) => {
                tracker.record_delta(now);
                content.push_str(&d);
            }
            ParsedSseItem::ReasoningDelta(d) => {
                tracker.record_delta(now);
                reasoning.push_str(&d);
            }
            ParsedSseItem::FinishReason(r) => finish_reason = r,
            ParsedSseItem::Usage(u) => {
                prompt_tokens = u.prompt_tokens;
                completion_tokens = u.completion_tokens;
                let st = tracker.build_stats(prompt_tokens, completion_tokens, now);
                tps = (st.tokens_per_second > 0.0).then_some(st.tokens_per_second);
            }
            ParsedSseItem::Done => {}
        }
    }
    if completion_tokens == 0 {
        completion_tokens = tracker.observed_deltas;
    }
    if tps.is_none() && completion_tokens > 0 {
        let st = tracker.build_stats(prompt_tokens, completion_tokens, now);
        tps = (st.tokens_per_second > 0.0).then_some(st.tokens_per_second);
    }
    (
        content,
        reasoning,
        finish_reason,
        prompt_tokens,
        completion_tokens,
        tps,
    )
}
