use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

pub const MAX_ATTACHMENTS_PER_TURN: usize = 8;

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
        if !is_valid_standard_base64(&self.data_base64) {
            return Err(CoreError::Validation(
                "image attachment base64 payload must be valid standard base64".to_owned(),
            ));
        }
        Ok(())
    }
}

pub fn has_valid_image_magic_bytes(mime_type: &str, bytes: &[u8]) -> bool {
    match mime_type {
        "image/png" => bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "image/jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/webp" => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => false,
    }
}

fn is_valid_standard_base64(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return false;
    }
    let pad = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 {
        return false;
    }
    let data = &bytes[..bytes.len() - pad];
    !data.is_empty()
        && data
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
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
        if self.filename.trim().is_empty() || self.filename.bytes().any(|b| b < 0x20 || b == 0x7F) {
            return Err(CoreError::Validation(
                "text attachment filename must be non-empty without control characters".to_owned(),
            ));
        }
        if self
            .language
            .bytes()
            .any(|b| b == b'`' || b < 0x20 || b == 0x7F)
        {
            return Err(CoreError::Validation(
                "text attachment language must not contain backticks or control characters"
                    .to_owned(),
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
        let safe_name = sanitize_inline_filename(&file.filename);
        let safe_lang = sanitize_fence_language(&file.language);
        out.push_str("### File: `");
        out.push_str(&safe_name);
        out.push_str("`\n");
        out.push_str(&fence);
        out.push_str(&safe_lang);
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

fn sanitize_inline_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| match ch {
            '`' => '\'',
            c if c.is_control() => ' ',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "attachment".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn sanitize_fence_language(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '_' | '.'))
        .collect();
    if cleaned.is_empty() {
        "text".to_owned()
    } else {
        cleaned
    }
}
