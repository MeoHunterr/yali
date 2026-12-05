pub mod db;
pub mod error;
mod registry;
pub mod repository;
mod rows;
pub mod schema;
mod worker;

pub use db::Database;
pub use error::StorageError;
pub use repository::SqliteRepository;
pub use schema::{
    LATEST_SCHEMA_VERSION, MIGRATIONS, Migration, current_schema_version, run_migrations,
    run_migrations_with,
};

pub type StorageResult<T> = Result<T, yali_core::CoreError>;
