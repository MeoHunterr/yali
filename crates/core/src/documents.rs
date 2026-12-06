use serde::{Deserialize, Serialize};

use crate::attachments::TextAttachment;
pub use crate::documents_format::{
    format_prompt_with_documents, format_prompt_with_retrieved_chunks, parse_retrieval_badges,
};
use crate::presets::estimate_text_tokens;

pub const DEFAULT_CHUNK_TARGET_TOKENS: u32 = 600;
pub const DEFAULT_CHUNK_OVERLAP_TOKENS: u32 = 80;
const BYTES_PER_TOKEN_EST: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentChunk {
    pub file_index: usize,
    pub filename: String,
    pub language: String,
    pub section_title: String,
    pub chunk_index: usize,
    pub content: String,
    pub estimated_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetrievalSummary {
    pub filename: String,
    pub retrieved_sections: usize,
    pub total_sections: usize,
}

impl RetrievalSummary {
    pub fn badge_label(&self) -> String {
        let noun = if self.retrieved_sections == 1 {
            "section"
        } else {
            "sections"
        };
        format!(
            "Retrieved {} relevant {noun} from {}",
            self.retrieved_sections, self.filename
        )
    }
}

/// Token threshold (`<= 25%` of `ctx_size`) under which attached documents are inlined verbatim.
pub const fn inline_doc_token_budget(ctx_size: u32) -> u32 {
    let quarter = ctx_size / 4;
    if quarter < 128 { 128 } else { quarter }
}

/// Token cap (`~45%` of `ctx_size`) for BM25-retrieved chunks so context never overflows.
pub const fn retrieval_doc_token_budget(ctx_size: u32) -> u32 {
    let pct = ctx_size.saturating_mul(45) / 100;
    if pct < 256 { 256 } else { pct }
}

pub fn attachments_exceed_inline_budget(files: &[TextAttachment], ctx_size: u32) -> bool {
    let total: u32 = files
        .iter()
        .map(|f| estimate_text_tokens(&f.content))
        .fold(0_u32, u32::saturating_add);
    total > inline_doc_token_budget(ctx_size)
}

/// Splits a document along heading, code-item, and paragraph boundaries with small tail overlap.
pub fn chunk_document(
    file_index: usize,
    file: &TextAttachment,
    target_tokens: u32,
    overlap_tokens: u32,
) -> Vec<DocumentChunk> {
    let target_bytes = (target_tokens.max(64) as usize).saturating_mul(BYTES_PER_TOKEN_EST);
    let overlap_bytes = (overlap_tokens as usize)
        .saturating_mul(BYTES_PER_TOKEN_EST)
        .min(target_bytes / 3);
    let blocks = split_logical_blocks(&file.content, target_bytes);
    if blocks.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_title = String::new();

    for (title, block) in blocks {
        if !current.is_empty() && current.len().saturating_add(block.len() + 2) > target_bytes {
            push_chunk(&mut chunks, file_index, file, &current_title, &current);
            current = tail_overlap(&current, overlap_bytes);
            if !title.is_empty() {
                current_title = title.clone();
            }
        }
        if current_title.is_empty() && !title.is_empty() {
            current_title = title;
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(&block);
    }
    if !current.trim().is_empty() {
        push_chunk(&mut chunks, file_index, file, &current_title, &current);
    }
    chunks
}

fn push_chunk(
    chunks: &mut Vec<DocumentChunk>,
    file_index: usize,
    file: &TextAttachment,
    title: &str,
    body: &str,
) {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return;
    }
    let chunk_index = chunks.len();
    chunks.push(DocumentChunk {
        file_index,
        filename: file.filename.clone(),
        language: file.language.clone(),
        section_title: title.to_owned(),
        chunk_index,
        content: trimmed.to_owned(),
        estimated_tokens: estimate_text_tokens(trimmed),
    });
}

fn split_logical_blocks(content: &str, max_block_bytes: usize) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut cur = String::new();
    let mut active_heading = String::new();
    let mut cur_heading = String::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if is_boundary_line(trimmed) {
            flush_block(&mut blocks, &mut cur, &cur_heading, max_block_bytes);
            active_heading = truncate_heading(trimmed);
            cur_heading.clone_from(&active_heading);
            cur.push_str(line);
            cur.push('\n');
        } else if trimmed.is_empty() {
            flush_block(&mut blocks, &mut cur, &cur_heading, max_block_bytes);
            cur_heading.clone_from(&active_heading);
        } else {
            if cur.is_empty() {
                cur_heading.clone_from(&active_heading);
            }
            cur.push_str(line);
            cur.push('\n');
        }
    }
    flush_block(&mut blocks, &mut cur, &cur_heading, max_block_bytes);
    blocks
}

fn flush_block(
    blocks: &mut Vec<(String, String)>,
    cur: &mut String,
    heading: &str,
    max_block_bytes: usize,
) {
    let trimmed = cur.trim();
    if trimmed.is_empty() {
        cur.clear();
        return;
    }
    if trimmed.len() <= max_block_bytes {
        blocks.push((heading.to_owned(), trimmed.to_owned()));
        cur.clear();
        return;
    }
    let mut part = String::new();
    for line in trimmed.lines() {
        if !part.is_empty() && part.len().saturating_add(line.len() + 1) > max_block_bytes {
            blocks.push((heading.to_owned(), part.trim().to_owned()));
            part.clear();
        }
        if line.len() > max_block_bytes {
            for slice in split_long_line(line, max_block_bytes) {
                blocks.push((heading.to_owned(), slice));
            }
        } else {
            if !part.is_empty() {
                part.push('\n');
            }
            part.push_str(line);
        }
    }
    if !part.trim().is_empty() {
        blocks.push((heading.to_owned(), part.trim().to_owned()));
    }
    cur.clear();
}

fn split_long_line(line: &str, max_bytes: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0_usize;
    while start < line.len() {
        let mut end = start.saturating_add(max_bytes).min(line.len());
        while end > start && !line.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            end = line[start..]
                .chars()
                .next()
                .map_or(line.len(), |c| start + c.len_utf8());
        }
        let segment = line[start..end].trim();
        if !segment.is_empty() {
            out.push(segment.to_owned());
        }
        start = end;
    }
    out
}

fn is_boundary_line(trimmed: &str) -> bool {
    if trimmed.starts_with('#') && trimmed.trim_start_matches('#').starts_with(' ') {
        return true;
    }
    const CODE_PREFIXES: [&str; 12] = [
        "fn ",
        "pub fn ",
        "async fn ",
        "pub async fn ",
        "struct ",
        "pub struct ",
        "enum ",
        "pub enum ",
        "impl ",
        "def ",
        "class ",
        "function ",
    ];
    CODE_PREFIXES.iter().any(|p| trimmed.starts_with(p))
}

fn truncate_heading(line: &str) -> String {
    let cleaned = line.trim_start_matches('#').trim();
    cleaned.chars().take(96).collect()
}

fn tail_overlap(text: &str, max_bytes: usize) -> String {
    if max_bytes == 0 || text.is_empty() {
        return String::new();
    }
    if text.len() <= max_bytes {
        return text.trim().to_owned();
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    let slice = &text[start..];
    if let Some(nl) = slice.find('\n') {
        slice[nl + 1..].trim().to_owned()
    } else if let Some(sp) = slice.find(' ') {
        slice[sp + 1..].trim().to_owned()
    } else {
        slice.trim().to_owned()
    }
}
