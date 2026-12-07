use std::fmt;

use serde::{Deserialize, Serialize};

use crate::chat::{ChatMessage, Conversation, ConversationId, Role};
use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Markdown,
    Json,
}

impl ExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Json => "json",
        }
    }
}

impl fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

/// Formats a conversation into a self-contained Markdown transcript.
pub fn export_conversation_markdown(conv: &Conversation) -> String {
    let mut out = String::new();
    let title = if conv.title.trim().is_empty() {
        "Untitled Conversation"
    } else {
        conv.title.trim()
    };
    out.push_str("# ");
    out.push_str(title);
    out.push_str("\n\n");

    let model_label = conv.model_id.as_deref().unwrap_or("unspecified");
    out.push_str(&format!(
        "- **Conversation ID:** `{}`\n- **Model:** `{}`\n- **Sampling:** `temp={:.2}, top_p={:.2}, min_p={:.2}, repeat_penalty={:.2}, ctx={}`\n",
        conv.id,
        model_label,
        conv.params.temperature,
        conv.params.top_p,
        conv.params.min_p,
        conv.params.repeat_penalty,
        conv.params.context_length,
    ));

    if let Some(sys) = conv.params.system_prompt.as_deref()
        && !sys.trim().is_empty()
    {
        out.push_str("\n## System Prompt\n\n");
        out.push_str(sys.trim());
        out.push('\n');
    }

    for msg in conv.active_branch() {
        append_message_markdown(&mut out, msg);
    }
    out
}

fn append_message_markdown(out: &mut String, msg: &ChatMessage) {
    let heading = match msg.role {
        Role::System => "System",
        Role::User => "User",
        Role::Assistant => "Assistant",
    };
    out.push_str("\n---\n\n### ");
    out.push_str(heading);
    if msg.role == Role::Assistant
        && let Some(label) = msg.model_label.as_deref()
        && !label.trim().is_empty()
    {
        out.push_str(" (");
        out.push_str(label.trim());
        out.push(')');
    }
    out.push_str("\n\n");

    if !msg.images.is_empty() {
        let names: Vec<&str> = msg.images.iter().map(|i| i.filename.as_str()).collect();
        out.push_str(&format!("*Attached images: {}*\n\n", names.join(", ")));
    }

    if let Some(reasoning) = msg.reasoning_content.as_deref()
        && !reasoning.trim().is_empty()
    {
        out.push_str("<details>\n<summary>Reasoning</summary>\n\n");
        out.push_str(reasoning.trim());
        out.push_str("\n\n</details>\n\n");
    }

    out.push_str(&msg.content);
    if !msg.content.ends_with('\n') {
        out.push('\n');
    }
}

/// Serializes a conversation to pretty-printed JSON.
pub fn export_conversation_json(conv: &Conversation) -> Result<String, CoreError> {
    serde_json::to_string_pretty(conv).map_err(|e| CoreError::Serialization(e.to_string()))
}

pub fn sanitize_export_filename(title: &str, id: &ConversationId, format: ExportFormat) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.chars().take(48) {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let base = if slug.is_empty() { "chat" } else { slug };
    let id_tail: String = id
        .as_str()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(24)
        .collect();
    let raw_stem = if id_tail.is_empty() {
        base.to_owned()
    } else {
        format!("{base}-{id_tail}")
    };
    let safe_stem = if is_windows_reserved_device_name(&raw_stem) {
        format!("chat-{raw_stem}")
    } else {
        raw_stem
    };
    format!("{safe_stem}.{}", format.extension())
}

fn is_windows_reserved_device_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}
