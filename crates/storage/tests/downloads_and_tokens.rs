use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use yali_core::{DownloadId, DownloadJob, DownloadState, QuantFile, StorageRepository, ThemeMode};
use yali_storage::{
    Database, HF_TOKEN_SETTING_KEY, LATEST_SCHEMA_VERSION, LLAMA_BINARY_SETTING_KEY, MIGRATIONS,
    SqliteRepository, THEME_MODE_SETTING_KEY, run_migrations, run_migrations_with,
};

fn sample_download(
    id: &str,
    state: DownloadState,
    created_at: i64,
) -> Result<DownloadJob, Box<dyn Error>> {
    Ok(DownloadJob {
        id: DownloadId::new(id)?,
        repo_id: "google/gemma-3-12b-it-gguf".to_owned(),
        quant_label: "Q4_K_M".to_owned(),
        target_dir: PathBuf::from("/var/tmp/models/gemma-3"),
        files: vec![
            QuantFile {
                filename: "gemma-3-12b-it-Q4_K_M.gguf".to_owned(),
                size_bytes: 7_500_000_000,
                sha256: Some(
                    "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789".to_owned(),
                ),
            },
            QuantFile {
                filename: "mmproj-gemma-3-12b-f16.gguf".to_owned(),
                size_bytes: 600_000_000,
                sha256: None,
            },
        ],
        downloaded_bytes: 2_500_000_000,
        total_bytes: 8_100_000_000,
        speed_bps: 42_000_000,
        eta_secs: Some(134),
        state,
        error: None,
        supports_reasoning: false,
        created_at_unix_ms: created_at,
        updated_at_unix_ms: created_at + 500,
    })
}

#[test]
fn v1_database_upgrades_cleanly_to_v2_downloads_schema() -> Result<(), Box<dyn Error>> {
    let mut conn = Connection::open_in_memory()?;
    assert_eq!(run_migrations_with(&mut conn, &MIGRATIONS[..1])?, 1);
    conn.execute(
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('theme', '\"dark\"', 100)",
        [],
    )?;

    assert_eq!(run_migrations(&mut conn)?, LATEST_SCHEMA_VERSION);
    let preserved: String = conn.query_row(
        "SELECT value_json FROM settings WHERE key = 'theme'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(preserved, "\"dark\"");

    let count: i64 = conn.query_row("SELECT COUNT(*) FROM downloads", [], |r| r.get(0))?;
    assert_eq!(count, 0);
    Ok(())
}

async fn seed_persisted_downloads(db_path: &Path) -> Result<(), Box<dyn Error>> {
    let repo = SqliteRepository::connect(db_path).await?;
    repo.save_hf_token(Some("  hf_gemma_gated_999  ")).await?;
    repo.upsert_download(&sample_download("dl-queued", DownloadState::Queued, 1_000)?)
        .await?;
    repo.upsert_download(&sample_download(
        "dl-inflight",
        DownloadState::Downloading,
        2_000,
    )?)
    .await?;
    repo.upsert_download(&sample_download("dl-paused", DownloadState::Paused, 3_000)?)
        .await?;
    Ok(())
}

#[tokio::test]
async fn downloads_and_hf_token_survive_sqlite_reopen_and_recover_inflight()
-> Result<(), Box<dyn Error>> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let db_path =
        std::env::temp_dir().join(format!("yali_dl_persist_{}_{stamp}.db", std::process::id()));
    seed_persisted_downloads(&db_path).await?;

    {
        let mut reopened = Database::open(&db_path)?;
        assert_eq!(
            reopened.load_hf_token()?.as_deref(),
            Some("hf_gemma_gated_999")
        );
        let raw_setting: Option<String> = reopened.load_setting(HF_TOKEN_SETTING_KEY)?;
        assert_eq!(raw_setting.as_deref(), Some("hf_gemma_gated_999"));

        assert_eq!(reopened.recover_interrupted_downloads()?.len(), 3);
        let recovered_active = reopened
            .get_download(&DownloadId::new("dl-inflight")?)?
            .ok_or("missing recovered inflight job")?;
        assert_eq!(recovered_active.state, DownloadState::Paused);
        assert_eq!(
            (recovered_active.speed_bps, recovered_active.eta_secs),
            (0, None)
        );
        assert_eq!(recovered_active.downloaded_bytes, 2_500_000_000);

        let recovered_queued = reopened
            .get_download(&DownloadId::new("dl-queued")?)?
            .ok_or("missing queued job")?;
        assert_eq!(recovered_queued.state, DownloadState::Paused);

        reopened.save_hf_token(Some("   "))?;
        assert_eq!(reopened.load_hf_token()?, None);
        reopened.delete_download(&DownloadId::new("dl-paused")?)?;
        assert_eq!(reopened.list_downloads()?.len(), 2);
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    Ok(())
}

#[test]
fn dyn_storage_repository_supports_downloads_and_hf_token() -> Result<(), Box<dyn Error>> {
    let repo: Arc<dyn StorageRepository> = Arc::new(SqliteRepository::open_in_memory()?);
    repo.save_hf_token(Some("hf_llama_gate"))?;
    assert_eq!(repo.load_hf_token()?.as_deref(), Some("hf_llama_gate"));
    repo.save_hf_token(None)?;
    assert_eq!(repo.load_hf_token()?, None);

    let job = sample_download("dl-dyn", DownloadState::Paused, 5_000)?;
    repo.upsert_download(&job)?;
    assert_eq!(repo.get_download(&job.id)?, Some(job.clone()));
    assert_eq!(repo.list_downloads()?.len(), 1);
    repo.delete_download(&job.id)?;
    assert!(repo.get_download(&job.id)?.is_none());

    repo.save_llama_binary_path(Some(" /opt/yali/engine/llama-server "))?;
    assert_eq!(
        repo.load_llama_binary_path()?.as_deref(),
        Some("/opt/yali/engine/llama-server")
    );
    assert_eq!(LLAMA_BINARY_SETTING_KEY, "engine.llama_binary_path");
    repo.save_llama_binary_path(None)?;
    assert_eq!(repo.load_llama_binary_path()?, None);

    assert_eq!(repo.load_theme_mode()?, ThemeMode::Dark);
    repo.save_theme_mode(ThemeMode::Light)?;
    assert_eq!(repo.load_theme_mode()?, ThemeMode::Light);
    repo.save_theme_mode(ThemeMode::Light.toggle())?;
    assert_eq!(repo.load_theme_mode()?, ThemeMode::Dark);
    Ok(())
}

#[tokio::test]
async fn theme_mode_defaults_to_dark_when_unset_and_persists_across_reopen()
-> Result<(), Box<dyn Error>> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let db_path =
        std::env::temp_dir().join(format!("yali_theme_mode_{}_{stamp}.db", std::process::id()));

    {
        let repo = SqliteRepository::connect(&db_path).await?;
        assert_eq!(repo.load_theme_mode().await?, ThemeMode::Dark);
        assert_eq!(
            repo.load_setting::<ThemeMode>(THEME_MODE_SETTING_KEY)
                .await?,
            None
        );
        repo.save_theme_mode(ThemeMode::Light).await?;
        assert_eq!(repo.load_theme_mode().await?, ThemeMode::Light);
    }

    {
        let mut reopened = Database::open(&db_path)?;
        assert_eq!(reopened.load_theme_mode()?, ThemeMode::Light);
        reopened.delete_setting(THEME_MODE_SETTING_KEY)?;
        assert_eq!(reopened.load_theme_mode()?, ThemeMode::Dark);
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    Ok(())
}

#[test]
fn recover_interrupted_downloads_transitions_queued_to_paused() -> Result<(), Box<dyn Error>> {
    let mut db = Database::open_in_memory()?;
    let queued = sample_download("dl-queued-recover", DownloadState::Queued, 1_000)?;
    db.upsert_download(&queued)?;

    let recovered = db.recover_interrupted_downloads()?;
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, queued.id);
    assert_eq!(recovered[0].state, DownloadState::Paused);
    assert_eq!(recovered[0].speed_bps, 0);
    assert_eq!(recovered[0].eta_secs, None);
    Ok(())
}
