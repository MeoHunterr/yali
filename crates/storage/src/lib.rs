mod branching;
pub mod db;
mod downloads;
pub mod error;
mod presets;
mod registry;
pub mod repository;
mod repository_ext;
mod rows;
pub mod schema;
mod worker;

pub use db::Database;
pub use downloads::{HF_TOKEN_SETTING_KEY, LLAMA_BINARY_SETTING_KEY, THEME_MODE_SETTING_KEY};
pub use error::StorageError;
pub use repository::SqliteRepository;
pub use schema::{
    LATEST_SCHEMA_VERSION, MIGRATIONS, Migration, current_schema_version, run_migrations,
    run_migrations_with,
};

pub type StorageResult<T> = Result<T, yali_core::CoreError>;
