use std::collections::HashSet;

use rusqlite::{Connection, params};
use yali_core::{
    DEFAULT_CHUNK_OVERLAP_TOKENS, DEFAULT_CHUNK_TARGET_TOKENS, DocumentChunk, RetrievalSummary,
    TextAttachment, attachments_exceed_inline_budget, chunk_document, format_prompt_with_documents,
    format_prompt_with_retrieved_chunks, retrieval_doc_token_budget,
};

use crate::error::StorageError;
use crate::search::normalize_search_text;

const MAX_QUERY_TERMS: usize = 24;
const MAX_RETRIEVED_CHUNKS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrievedDocumentContext {
    pub formatted_prompt: String,
    pub summaries: Vec<RetrievalSummary>,
    pub used_retrieval: bool,
}

/// Formats small attachments inline (`<= 25%` of `ctx_size`) or ranks large documents via
/// an ephemeral in-memory SQLite FTS5 `bm25()` index with Vietnamese/Unicode normalization.
pub fn retrieve_relevant_document_context(
    prompt: &str,
    files: &[TextAttachment],
    ctx_size: u32,
) -> Result<RetrievedDocumentContext, StorageError> {
    if files.is_empty() {
        return Ok(RetrievedDocumentContext {
            formatted_prompt: prompt.trim().to_owned(),
            summaries: Vec::new(),
            used_retrieval: false,
        });
    }
    if !attachments_exceed_inline_budget(files, ctx_size) {
        return Ok(RetrievedDocumentContext {
            formatted_prompt: format_prompt_with_documents(prompt, files),
            summaries: Vec::new(),
            used_retrieval: false,
        });
    }

    let mut all_chunks = Vec::new();
    let mut totals_by_file = vec![0_usize; files.len()];
    for (file_idx, file) in files.iter().enumerate() {
        let chunks = chunk_document(
            file_idx,
            file,
            DEFAULT_CHUNK_TARGET_TOKENS,
            DEFAULT_CHUNK_OVERLAP_TOKENS,
        );
        totals_by_file[file_idx] = chunks.len();
        all_chunks.extend(chunks);
    }
    if all_chunks.is_empty() {
        return Ok(RetrievedDocumentContext {
            formatted_prompt: format_prompt_with_documents(prompt, files),
            summaries: Vec::new(),
            used_retrieval: false,
        });
    }

    let ranked_indices = rank_chunks_bm25(prompt, &all_chunks)?;
    let selected = select_chunks_within_budget(&all_chunks, &ranked_indices, ctx_size);
    let summaries = build_summaries(files, &totals_by_file, &selected);
    let formatted_prompt = format_prompt_with_retrieved_chunks(prompt, &selected, &summaries);

    Ok(RetrievedDocumentContext {
        formatted_prompt,
        summaries,
        used_retrieval: true,
    })
}

fn rank_chunks_bm25(prompt: &str, chunks: &[DocumentChunk]) -> Result<Vec<usize>, StorageError> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(
        "CREATE VIRTUAL TABLE doc_chunks_fts USING fts5(
            chunk_id UNINDEXED,
            section_title,
            body_search,
            tokenize = 'unicode61 remove_diacritics 2'
        );",
    )?;
    {
        let mut insert = conn.prepare(
            "INSERT INTO doc_chunks_fts (chunk_id, section_title, body_search)
             VALUES (?1, ?2, ?3)",
        )?;
        for (idx, chunk) in chunks.iter().enumerate() {
            insert.execute(params![
                idx as i64,
                normalize_search_text(&chunk.section_title),
                normalize_search_text(&chunk.content),
            ])?;
        }
    }

    let terms = extract_query_terms(prompt);
    if let Some(fts_query) = build_bm25_or_query(&terms) {
        let mut stmt = conn.prepare(
            "SELECT CAST(chunk_id AS INTEGER)
             FROM doc_chunks_fts
             WHERE doc_chunks_fts MATCH ?1
             ORDER BY bm25(doc_chunks_fts, 2.0, 1.0) ASC, CAST(chunk_id AS INTEGER) ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![fts_query, (MAX_RETRIEVED_CHUNKS * 3) as i64], |r| {
            r.get::<_, i64>(0)
        })?;
        let mut ranked = Vec::new();
        for row in rows {
            if let Ok(idx) = usize::try_from(row?)
                && idx < chunks.len()
            {
                ranked.push(idx);
            }
        }
        if !ranked.is_empty() {
            return Ok(ranked);
        }
    }

    Ok(fallback_chunk_order(&terms, chunks))
}

fn extract_query_terms(prompt: &str) -> Vec<String> {
    let normalized = normalize_search_text(prompt);
    let mut raw_tokens = Vec::new();
    let mut cur = String::new();
    for ch in normalized.chars() {
        if ch.is_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            raw_tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        raw_tokens.push(cur);
    }

    let has_multi_char = raw_tokens.iter().any(|t| t.chars().count() >= 2);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tok in raw_tokens {
        if has_multi_char && tok.chars().count() < 2 {
            continue;
        }
        if seen.insert(tok.clone()) {
            out.push(tok);
            if out.len() >= MAX_QUERY_TERMS {
                break;
            }
        }
    }
    out
}

fn build_bm25_or_query(terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    let clauses: Vec<String> = terms
        .iter()
        .filter(|t| t.chars().all(char::is_alphanumeric))
        .map(|tok| format!("\"{tok}\"*"))
        .collect();
    if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" OR "))
    }
}

fn fallback_chunk_order(terms: &[String], chunks: &[DocumentChunk]) -> Vec<usize> {
    if !terms.is_empty() {
        let mut scored: Vec<(usize, usize)> = chunks
            .iter()
            .enumerate()
            .filter_map(|(idx, c)| {
                let hay = normalize_search_text(&c.content);
                let hits = terms.iter().filter(|t| hay.contains(t.as_str())).count();
                (hits > 0).then_some((idx, hits))
            })
            .collect();
        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if !scored.is_empty() {
            return scored.into_iter().map(|(idx, _)| idx).collect();
        }
    }
    (0..chunks.len()).collect()
}

fn select_chunks_within_budget(
    all_chunks: &[DocumentChunk],
    ranked_indices: &[usize],
    ctx_size: u32,
) -> Vec<DocumentChunk> {
    let budget = retrieval_doc_token_budget(ctx_size);
    let mut used_tokens = 0_u32;
    let mut chosen_indices = Vec::new();
    let mut seen = HashSet::new();

    for &idx in ranked_indices {
        if chosen_indices.len() >= MAX_RETRIEVED_CHUNKS || !seen.insert(idx) {
            continue;
        }
        let chunk_toks = all_chunks[idx].estimated_tokens.saturating_add(16);
        if !chosen_indices.is_empty() && used_tokens.saturating_add(chunk_toks) > budget {
            continue;
        }
        used_tokens = used_tokens.saturating_add(chunk_toks);
        chosen_indices.push(idx);
    }
    if chosen_indices.is_empty() && !all_chunks.is_empty() {
        chosen_indices.push(0);
    }

    chosen_indices.sort_by_key(|&i| (all_chunks[i].file_index, all_chunks[i].chunk_index));
    chosen_indices
        .into_iter()
        .map(|i| all_chunks[i].clone())
        .collect()
}

fn build_summaries(
    files: &[TextAttachment],
    totals: &[usize],
    selected: &[DocumentChunk],
) -> Vec<RetrievalSummary> {
    files
        .iter()
        .enumerate()
        .filter_map(|(idx, file)| {
            let count = selected.iter().filter(|c| c.file_index == idx).count();
            (count > 0).then(|| RetrievalSummary {
                filename: file.filename.clone(),
                retrieved_sections: count,
                total_sections: totals[idx],
            })
        })
        .collect()
}
