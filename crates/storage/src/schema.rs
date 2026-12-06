use rusqlite::Connection;

use crate::error::StorageError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const LATEST_SCHEMA_VERSION: u32 = 4;

const MIGRATION_V1_SQL: &str = "
CREATE TABLE conversations (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    model_id TEXT,
    system_prompt TEXT,
    temperature REAL NOT NULL DEFAULT 0.7,
    top_p REAL NOT NULL DEFAULT 0.9,
    max_tokens INTEGER,
    context_length INTEGER NOT NULL DEFAULT 4096,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_conversations_updated_at
    ON conversations(updated_at DESC, created_at DESC);
CREATE INDEX idx_conversations_model_id
    ON conversations(model_id);

CREATE TABLE messages (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('system', 'user', 'assistant')),
    content TEXT NOT NULL,
    reasoning_content TEXT,
    tokens_per_sec REAL,
    prompt_tokens INTEGER,
    completion_tokens INTEGER,
    elapsed_ms INTEGER,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_messages_conversation_created
    ON messages(conversation_id, created_at ASC);

CREATE TABLE models (
    id TEXT PRIMARY KEY NOT NULL,
    display_name TEXT NOT NULL,
    backend TEXT NOT NULL CHECK (backend IN ('llama_server_local', 'ollama', 'openai_compatible')),
    location TEXT NOT NULL,
    gguf_path TEXT,
    gguf_metadata_json TEXT,
    remote_endpoint TEXT,
    supports_reasoning INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_models_backend
    ON models(backend);
CREATE INDEX idx_models_gguf_path
    ON models(gguf_path) WHERE gguf_path IS NOT NULL;
CREATE INDEX idx_models_remote_endpoint
    ON models(remote_endpoint) WHERE remote_endpoint IS NOT NULL;

CREATE TABLE settings (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE VIRTUAL TABLE conversations_fts USING fts5(
    conversation_id UNINDEXED,
    title,
    system_prompt
);

CREATE TRIGGER trg_conversations_ai AFTER INSERT ON conversations BEGIN
    INSERT INTO conversations_fts (conversation_id, title, system_prompt)
    VALUES (new.id, new.title, COALESCE(new.system_prompt, ''));
END;

CREATE TRIGGER trg_conversations_au AFTER UPDATE ON conversations BEGIN
    DELETE FROM conversations_fts WHERE conversation_id = old.id;
    INSERT INTO conversations_fts (conversation_id, title, system_prompt)
    VALUES (new.id, new.title, COALESCE(new.system_prompt, ''));
END;

CREATE TRIGGER trg_conversations_ad AFTER DELETE ON conversations BEGIN
    DELETE FROM conversations_fts WHERE conversation_id = old.id;
    DELETE FROM messages_fts WHERE conversation_id = old.id;
END;

CREATE VIRTUAL TABLE messages_fts USING fts5(
    message_id UNINDEXED,
    conversation_id UNINDEXED,
    content,
    reasoning_content
);

CREATE TRIGGER trg_messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts (message_id, conversation_id, content, reasoning_content)
    VALUES (new.id, new.conversation_id, new.content, COALESCE(new.reasoning_content, ''));
END;

CREATE TRIGGER trg_messages_au AFTER UPDATE ON messages BEGIN
    DELETE FROM messages_fts WHERE message_id = old.id;
    INSERT INTO messages_fts (message_id, conversation_id, content, reasoning_content)
    VALUES (new.id, new.conversation_id, new.content, COALESCE(new.reasoning_content, ''));
END;

CREATE TRIGGER trg_messages_ad AFTER DELETE ON messages BEGIN
    DELETE FROM messages_fts WHERE message_id = old.id;
END;
";

const MIGRATION_V2_SQL: &str = "
CREATE TABLE downloads (
    id TEXT PRIMARY KEY NOT NULL,
    repo_id TEXT NOT NULL,
    quant_label TEXT NOT NULL,
    target_dir TEXT NOT NULL,
    files_json TEXT NOT NULL,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    total_bytes INTEGER NOT NULL,
    speed_bps INTEGER NOT NULL DEFAULT 0,
    eta_secs INTEGER,
    state TEXT NOT NULL CHECK (state IN (
        'queued', 'downloading', 'paused', 'verifying', 'completed', 'failed', 'cancelled'
    )),
    error TEXT,
    supports_reasoning INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_downloads_state_updated
    ON downloads(state, updated_at DESC);
CREATE INDEX idx_downloads_repo_quant
    ON downloads(repo_id, quant_label);
";

const MIGRATION_V3_SQL: &str = "
ALTER TABLE conversations ADD COLUMN min_p REAL NOT NULL DEFAULT 0.05;
ALTER TABLE conversations ADD COLUMN repeat_penalty REAL NOT NULL DEFAULT 1.0;
ALTER TABLE conversations ADD COLUMN seed INTEGER;

ALTER TABLE messages ADD COLUMN attachments_json TEXT;

ALTER TABLE models ADD COLUMN mmproj_path TEXT;
ALTER TABLE models ADD COLUMN supports_vision INTEGER NOT NULL DEFAULT 0;

CREATE TABLE system_prompt_presets (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    content TEXT NOT NULL,
    is_builtin INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_system_prompt_presets_name
    ON system_prompt_presets(is_builtin DESC, name ASC);

INSERT INTO system_prompt_presets (id, name, content, is_builtin, updated_at) VALUES
    (
        'builtin-prompt-coding',
        'Systems & Code',
        'Write idiomatic, production-grade code with explicit error propagation and zero unnecessary commentary.',
        1,
        0
    ),
    (
        'builtin-prompt-reasoning',
        'Deep Reasoning',
        'Decompose complex problems into explicit invariants, verify edge cases step-by-step, and state conclusions concisely.',
        1,
        0
    ),
    (
        'builtin-prompt-creative',
        'Creative Studio',
        'Respond with vivid, original, well-structured prose tailored to the user''s tone and constraints.',
        1,
        0
    );

CREATE TABLE sampling_profiles (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    temperature REAL NOT NULL,
    top_p REAL NOT NULL,
    min_p REAL NOT NULL,
    repeat_penalty REAL NOT NULL,
    max_tokens INTEGER,
    ctx_size INTEGER NOT NULL,
    seed INTEGER,
    is_builtin INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_sampling_profiles_name
    ON sampling_profiles(is_builtin DESC, name ASC);

INSERT INTO sampling_profiles (
    id, name, temperature, top_p, min_p, repeat_penalty, max_tokens, ctx_size, seed, is_builtin, updated_at
) VALUES
    ('builtin-coding-precise', 'Coding - Precise', 0.15, 0.90, 0.05, 1.05, 4096, 8192, NULL, 1, 0),
    ('builtin-reasoning', 'Reasoning', 0.60, 0.95, 0.00, 1.00, 8192, 16384, NULL, 1, 0),
    ('builtin-creative', 'Creative', 0.95, 0.95, 0.05, 1.12, 2048, 8192, NULL, 1, 0);
";

const MIGRATION_V4_SQL: &str = "
ALTER TABLE conversations ADD COLUMN thinking_enabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversations ADD COLUMN vision_enabled INTEGER NOT NULL DEFAULT 1;
";

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial_schema",
        sql: MIGRATION_V1_SQL,
    },
    Migration {
        version: 2,
        name: "downloads_queue",
        sql: MIGRATION_V2_SQL,
    },
    Migration {
        version: 3,
        name: "studio_presets_and_multimodal",
        sql: MIGRATION_V3_SQL,
    },
    Migration {
        version: 4,
        name: "conversation_thinking_and_vision_flags",
        sql: MIGRATION_V4_SQL,
    },
];

pub fn current_schema_version(conn: &Connection) -> Result<u32, StorageError> {
    let version = conn.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))?;
    Ok(version)
}

pub fn run_migrations(conn: &mut Connection) -> Result<u32, StorageError> {
    run_migrations_with(conn, MIGRATIONS)
}

pub fn run_migrations_with(
    conn: &mut Connection,
    migrations: &[Migration],
) -> Result<u32, StorageError> {
    for (idx, migration) in migrations.iter().enumerate() {
        let expected =
            u32::try_from(idx + 1).map_err(|_| StorageError::InvalidMigrationSequence {
                expected: u32::MAX,
                found: migration.version,
            })?;
        if migration.version != expected {
            return Err(StorageError::InvalidMigrationSequence {
                expected,
                found: migration.version,
            });
        }
    }

    let max_supported = migrations.last().map_or(0, |m| m.version);
    let current = current_schema_version(conn)?;
    if current > max_supported {
        return Err(StorageError::UnsupportedSchemaVersion {
            found: current,
            max_supported,
        });
    }

    for migration in migrations.iter().filter(|m| m.version > current) {
        let tx = conn.transaction()?;
        tx.execute_batch(migration.sql)?;
        tx.pragma_update(None, "user_version", migration.version)?;
        tx.commit()?;
    }

    current_schema_version(conn)
}
