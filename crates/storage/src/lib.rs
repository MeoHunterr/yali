#![forbid(unsafe_code)]

mod branching;
pub mod db;
pub mod doc_rag;
mod downloads;
pub mod error;
mod fs_perms;
mod lifecycle;
pub mod pdf;
mod pdf_cmap;
mod pdf_text;
mod presets;
mod registry;
pub mod repository;
mod repository_ext;
mod rows;
pub mod schema;
mod schema_sql;
pub mod search;
mod worker;

pub use db::Database;
pub use doc_rag::{RetrievedDocumentContext, retrieve_relevant_document_context};
pub use downloads::{HF_TOKEN_SETTING_KEY, LLAMA_BINARY_SETTING_KEY, THEME_MODE_SETTING_KEY};
pub use error::StorageError;
pub use lifecycle::{
    AUTO_LOAD_LAST_MODEL_SETTING_KEY, EJECT_MODEL_ON_EXIT_SETTING_KEY,
    LAST_USED_MODEL_ID_SETTING_KEY,
};
pub use pdf::{extract_pdf_text, has_pdf_magic_header};
pub use repository::SqliteRepository;
pub use schema::{
    LATEST_SCHEMA_VERSION, MIGRATIONS, Migration, current_schema_version, run_migrations,
    run_migrations_with,
};
pub use search::normalize_search_text;

pub type StorageResult<T> = Result<T, StorageError>;
