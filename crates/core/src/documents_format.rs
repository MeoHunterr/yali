use crate::attachments::TextAttachment;
use crate::documents::{DocumentChunk, RetrievalSummary};

/// Formats small attached documents inline inside `<document name="...">` with escaped fences.
pub fn format_prompt_with_documents(prompt: &str, files: &[TextAttachment]) -> String {
    if files.is_empty() {
        return prompt.trim().to_owned();
    }
    let mut out = String::new();
    for (idx, file) in files.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n\n");
        }
        let fence = safe_doc_backtick_fence(&file.content);
        let safe_name = sanitize_doc_attr(&file.filename);
        let safe_lang = sanitize_doc_lang(&file.language);
        out.push_str("<document name=\"");
        out.push_str(&safe_name);
        out.push_str("\">\n");
        out.push_str(&fence);
        out.push_str(&safe_lang);
        out.push('\n');
        out.push_str(&file.content);
        if !file.content.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&fence);
        out.push_str("\n</document>");
    }
    append_user_prompt(&mut out, prompt);
    out
}

/// Formats BM25-retrieved chunks grouped by file inside structured `<document ...>` tags.
pub fn format_prompt_with_retrieved_chunks(
    prompt: &str,
    chunks: &[DocumentChunk],
    summaries: &[RetrievalSummary],
) -> String {
    if chunks.is_empty() {
        return prompt.trim().to_owned();
    }
    let mut out = String::new();
    let mut first_doc = true;
    for summary in summaries {
        let matching: Vec<&DocumentChunk> = chunks
            .iter()
            .filter(|c| c.filename == summary.filename)
            .collect();
        if matching.is_empty() {
            continue;
        }
        if !first_doc {
            out.push_str("\n\n");
        }
        first_doc = false;
        let safe_name = sanitize_doc_attr(&summary.filename);
        let lang = sanitize_doc_lang(&matching[0].language);
        let combined = join_chunks_body(&matching);
        let fence = safe_doc_backtick_fence(&combined);
        out.push_str(&format!(
            "<document name=\"{safe_name}\" retrieved=\"{}\" total_sections=\"{}\">\n",
            summary.retrieved_sections, summary.total_sections
        ));
        out.push_str(&fence);
        out.push_str(&lang);
        out.push('\n');
        out.push_str(&combined);
        if !combined.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&fence);
        out.push_str("\n</document>");
    }
    append_user_prompt(&mut out, prompt);
    out
}

fn join_chunks_body(chunks: &[&DocumentChunk]) -> String {
    let mut body = String::new();
    for (idx, chunk) in chunks.iter().enumerate() {
        if idx > 0 {
            body.push_str("\n\n---\n\n");
        }
        if !chunk.section_title.is_empty() {
            body.push_str("[Section ");
            body.push_str(&(chunk.chunk_index + 1).to_string());
            body.push_str(": ");
            body.push_str(&chunk.section_title);
            body.push_str("]\n");
        }
        body.push_str(&chunk.content);
    }
    body
}

fn append_user_prompt(out: &mut String, prompt: &str) {
    let trimmed = prompt.trim();
    if !trimmed.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(trimmed);
    }
}

/// Extracts UI badge labels (`"Retrieved N relevant sections from <filename>"`) from a message.
pub fn parse_retrieval_badges(content: &str) -> Vec<String> {
    let mut badges = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("<document name=\"") else {
            continue;
        };
        let Some((name, after_name)) = rest.split_once('"') else {
            continue;
        };
        let Some((_, after_ret)) = after_name.split_once("retrieved=\"") else {
            continue;
        };
        let Some((count_str, _)) = after_ret.split_once('"') else {
            continue;
        };
        if let Ok(count) = count_str.parse::<usize>()
            && count > 0
            && !name.is_empty()
        {
            let noun = if count == 1 { "section" } else { "sections" };
            badges.push(format!("Retrieved {count} relevant {noun} from {name}"));
        }
    }
    badges
}

fn safe_doc_backtick_fence(content: &str) -> String {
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

fn sanitize_doc_attr(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| match ch {
            '"' | '`' | '<' | '>' => '\'',
            c if c.is_control() => ' ',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "document".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn sanitize_doc_lang(raw: &str) -> String {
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
