use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub filename: String,
    pub mime_type: String,
    pub data_base64: String,
}

impl ImageAttachment {
    /// Encodes raw `.png`, `.jpg`/`.jpeg`, or `.webp` image bytes into a base64 attachment.
    pub fn from_bytes(filename: impl Into<String>, bytes: &[u8]) -> Result<Self, CoreError> {
        let filename = filename.into();
        if filename.trim().is_empty() {
            return Err(CoreError::Validation(
                "image attachment filename must not be empty".to_owned(),
            ));
        }
        if bytes.is_empty() {
            return Err(CoreError::Validation(format!(
                "image attachment {} must not be empty",
                filename
            )));
        }
        let mime_type = infer_image_mime_type(&filename).ok_or_else(|| {
            CoreError::Validation(format!(
                "unsupported image format for {} (expected .png, .jpg, or .webp)",
                filename
            ))
        })?;
        Ok(Self {
            filename,
            mime_type: mime_type.to_owned(),
            data_base64: BASE64_STANDARD.encode(bytes),
        })
    }

    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime_type, self.data_base64)
    }

    pub fn estimated_decoded_bytes(&self) -> usize {
        self.data_base64.len().saturating_mul(3) / 4
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.filename.trim().is_empty() {
            return Err(CoreError::Validation(
                "image attachment filename must not be empty".to_owned(),
            ));
        }
        if !matches!(
            self.mime_type.as_str(),
            "image/png" | "image/jpeg" | "image/webp"
        ) {
            return Err(CoreError::Validation(format!(
                "unsupported image mime_type: {}",
                self.mime_type
            )));
        }
        if self.data_base64.trim().is_empty() {
            return Err(CoreError::Validation(
                "image attachment base64 payload must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextAttachment {
    pub filename: String,
    pub language: String,
    pub content: String,
}

impl TextAttachment {
    pub fn from_utf8(
        filename: impl Into<String>,
        content: impl Into<String>,
    ) -> Result<Self, CoreError> {
        let filename = filename.into();
        if filename.trim().is_empty() {
            return Err(CoreError::Validation(
                "text attachment filename must not be empty".to_owned(),
            ));
        }
        let content = content.into();
        let language = infer_fence_language(&filename).to_owned();
        Ok(Self {
            filename,
            language,
            content,
        })
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.filename.trim().is_empty() {
            return Err(CoreError::Validation(
                "text attachment filename must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingAttachment {
    Text(TextAttachment),
    Image(ImageAttachment),
}

impl PendingAttachment {
    pub fn filename(&self) -> &str {
        match self {
            Self::Text(t) => &t.filename,
            Self::Image(i) => &i.filename,
        }
    }

    pub const fn is_image(&self) -> bool {
        matches!(self, Self::Image(_))
    }
}

pub fn infer_image_mime_type(filename: &str) -> Option<&'static str> {
    let ext = filename.rsplit_once('.')?.1;
    if ext.eq_ignore_ascii_case("png") {
        Some("image/png")
    } else if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        Some("image/jpeg")
    } else if ext.eq_ignore_ascii_case("webp") {
        Some("image/webp")
    } else {
        None
    }
}

pub fn infer_fence_language(filename: &str) -> &'static str {
    let Some((_, ext)) = filename.rsplit_once('.') else {
        return "text";
    };
    match ext.to_ascii_lowercase().as_str() {
        "rs" => "rust",
        "py" => "python",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" => "javascript",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" => "cpp",
        "toml" => "toml",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "sh" | "bash" | "zsh" => "bash",
        "sql" => "sql",
        "html" => "html",
        "css" => "css",
        "xml" => "xml",
        _ => "text",
    }
}

/// Injects attached text/source-code files as fenced blocks ahead of the user's prompt.
pub fn format_prompt_with_attachments(prompt: &str, files: &[TextAttachment]) -> String {
    if files.is_empty() {
        return prompt.trim().to_owned();
    }
    let mut out = String::new();
    for (idx, file) in files.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n\n");
        }
        let fence = safe_backtick_fence(&file.content);
        out.push_str("### File: `");
        out.push_str(&file.filename);
        out.push_str("`\n");
        out.push_str(&fence);
        out.push_str(&file.language);
        out.push('\n');
        out.push_str(&file.content);
        if !file.content.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&fence);
    }
    let trimmed = prompt.trim();
    if !trimmed.is_empty() {
        out.push_str("\n\n");
        out.push_str(trimmed);
    }
    out
}

fn safe_backtick_fence(content: &str) -> String {
    let mut max_run = 0_usize;
    let mut cur_run = 0_usize;
    for byte in content.bytes() {
        if byte == b'`' {
            cur_run += 1;
            max_run = max_run.max(cur_run);
        } else {
            cur_run = 0;
        }
    }
    "`".repeat(max_run.saturating_add(1).max(3))
}
