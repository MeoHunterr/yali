use rusqlite::{Transaction, params};
use yali_core::{Conversation, ConversationId};

use crate::db::Database;
use crate::error::StorageError;

pub fn normalize_search_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for raw in input.chars() {
        for ch in raw.to_lowercase() {
            if is_combining_mark(ch) {
                continue;
            }
            out.push(fold_latin_char(ch));
        }
    }
    out
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

fn fold_latin_char(ch: char) -> char {
    match ch {
        'đ' | 'ð' => 'd',
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ạ' | 'ả' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ'
        | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể'
        | 'ễ' | 'ệ' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ỉ' | 'ị' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ọ' | 'ỏ' | 'ố' | 'ồ' | 'ổ'
        | 'ỗ' | 'ộ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ụ' | 'ủ' | 'ứ' | 'ừ'
        | 'ử' | 'ữ' | 'ự' => 'u',
        'ý' | 'ÿ' | 'ŷ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ź' | 'ż' | 'ž' => 'z',
        'ł' | 'ĺ' | 'ļ' | 'ľ' => 'l',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ť' | 'ţ' | 'ŧ' => 't',
        'ğ' | 'ĝ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ŵ' => 'w',
        other => other,
    }
}

fn strip_sentence_punctuation(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        let is_sep = ch.is_whitespace() || is_sentence_punctuation(ch);
        if is_sep {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_sentence_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '.' | ','
            | '?'
            | '!'
            | ';'
            | ':'
            | '"'
            | '\''
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '…'
            | '—'
            | '–'
            | '«'
            | '»'
            | '“'
            | '”'
            | '‘'
            | '’'
    )
}

fn build_fts_prefix_query(normalized: &str) -> Option<String> {
    if !normalized
        .chars()
        .all(|ch| ch.is_alphanumeric() || ch.is_whitespace())
    {
        return None;
    }
    let tokens: Vec<String> = normalized
        .split_whitespace()
        .map(|tok| format!("\"{tok}\"*"))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" AND "))
    }
}

impl Database {
    pub fn search_conversations(&self, query: &str) -> Result<Vec<Conversation>, StorageError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return self.list_conversations();
        }
        let normalized = normalize_search_text(trimmed);
        if normalized.is_empty() {
            return Ok(Vec::new());
        }

        let ids = self.search_conversation_ids(&normalized)?;
        let mut results = Vec::with_capacity(ids.len());
        for raw_id in ids {
            let conv_id = ConversationId::new(raw_id)?;
            if let Some(conv) = self.load_conversation(&conv_id)? {
                results.push(conv);
            }
        }
        Ok(results)
    }

    fn search_conversation_ids(&self, normalized: &str) -> Result<Vec<String>, StorageError> {
        if let Some(fts_query) = build_fts_prefix_query(normalized) {
            let matched = self.search_ids_fts(&fts_query)?;
            return if matched.is_empty() {
                self.search_ids_substring(normalized)
            } else {
                Ok(matched)
            };
        }

        let exact = self.search_ids_substring(normalized)?;
        if !exact.is_empty() {
            return Ok(exact);
        }

        let cleaned = strip_sentence_punctuation(normalized);
        if cleaned.is_empty() || cleaned == normalized {
            return Ok(Vec::new());
        }
        if let Some(fts_query) = build_fts_prefix_query(&cleaned) {
            let matched = self.search_ids_fts(&fts_query)?;
            if !matched.is_empty() {
                return Ok(matched);
            }
        }
        self.search_ids_substring(&cleaned)
    }

    fn search_ids_fts(&self, fts_query: &str) -> Result<Vec<String>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id
             FROM conversations c
             WHERE c.id IN (
                 SELECT conversation_id FROM conversations_fts WHERE conversations_fts MATCH ?1
                 UNION
                 SELECT conversation_id FROM messages_fts WHERE messages_fts MATCH ?1
             )
             ORDER BY c.updated_at DESC, c.created_at DESC, c.id ASC",
        )?;
        let rows = stmt.query_map(params![fts_query], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    fn search_ids_substring(&self, needle: &str) -> Result<Vec<String>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id
             FROM conversations c
             WHERE INSTR(c.title_search, ?1) > 0
                OR INSTR(c.system_prompt_search, ?1) > 0
                OR EXISTS (
                    SELECT 1 FROM messages m
                    WHERE m.conversation_id = c.id
                      AND (
                          INSTR(m.content_search, ?1) > 0
                          OR INSTR(m.reasoning_search, ?1) > 0
                      )
                )
             ORDER BY c.updated_at DESC, c.created_at DESC, c.id ASC",
        )?;
        let rows = stmt.query_map(params![needle], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}

pub(crate) fn backfill_normalized_search(tx: &Transaction<'_>) -> Result<(), StorageError> {
    let convs: Vec<(String, String, Option<String>)> = {
        let mut stmt = tx.prepare("SELECT id, title, system_prompt FROM conversations")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for (id, title, system_prompt) in convs {
        let title_search = normalize_search_text(&title);
        let prompt_search = system_prompt
            .as_deref()
            .map_or_else(String::new, normalize_search_text);
        tx.execute(
            "UPDATE conversations
             SET title_search = ?1, system_prompt_search = ?2
             WHERE id = ?3",
            params![title_search, prompt_search, id],
        )?;
    }

    let msgs: Vec<(String, String, Option<String>)> = {
        let mut stmt = tx.prepare("SELECT id, content, reasoning_content FROM messages")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for (id, content, reasoning) in msgs {
        let content_search = normalize_search_text(&content);
        let reasoning_search = reasoning
            .as_deref()
            .map_or_else(String::new, normalize_search_text);
        tx.execute(
            "UPDATE messages
             SET content_search = ?1, reasoning_search = ?2
             WHERE id = ?3",
            params![content_search, reasoning_search, id],
        )?;
    }
    Ok(())
}
