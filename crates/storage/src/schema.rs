use rusqlite::Connection;

use crate::branching::backfill_message_tree_parents;
use crate::error::StorageError;
use crate::schema_sql::{
    MIGRATION_V1_SQL, MIGRATION_V2_SQL, MIGRATION_V3_SQL, MIGRATION_V4_SQL, MIGRATION_V5_SQL,
    MIGRATION_V6_SQL, MIGRATION_V7_SQL,
};
use crate::search::backfill_normalized_search;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const LATEST_SCHEMA_VERSION: u32 = 7;

const VIETNAMESE_SEARCH_MIGRATION_NAME: &str = "vietnamese_search_normalization";
const TREE_BRANCHING_MIGRATION_NAME: &str = "message_tree_branching_and_attribution";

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
    Migration {
        version: 5,
        name: VIETNAMESE_SEARCH_MIGRATION_NAME,
        sql: MIGRATION_V5_SQL,
    },
    Migration {
        version: 6,
        name: "vram_saver_kv_cache_and_flash_attention",
        sql: MIGRATION_V6_SQL,
    },
    Migration {
        version: 7,
        name: TREE_BRANCHING_MIGRATION_NAME,
        sql: MIGRATION_V7_SQL,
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
        if migration.version == 5 && migration.name == VIETNAMESE_SEARCH_MIGRATION_NAME {
            backfill_normalized_search(&tx)?;
        }
        if migration.version == 7 && migration.name == TREE_BRANCHING_MIGRATION_NAME {
            backfill_message_tree_parents(&tx)?;
        }
        tx.pragma_update(None, "user_version", migration.version)?;
        tx.commit()?;
    }

    current_schema_version(conn)
}
