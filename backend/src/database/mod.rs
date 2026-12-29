use sqlx::{SqlitePool, sqlite::{SqliteConnectOptions, SqlitePoolOptions}};
use anyhow::{anyhow, Result};
use std::path::Path;
use std::str::FromStr;

pub mod models;
pub mod queries;

pub use models::*;
pub use queries::*;

pub async fn create_pool(database_url: &str) -> Result<SqlitePool> {
    // Ensure the data directory exists before opening SQLite
    if database_url.starts_with("sqlite:") {
        let without_scheme = database_url.trim_start_matches("sqlite:");
        let without_slashes = without_scheme.trim_start_matches("//");
        let db_path = without_slashes.split('?').next().unwrap_or(without_slashes);
        if db_path != ":memory:" && !db_path.is_empty() {
            if let Some(parent) = Path::new(db_path).parent() {
                if !parent.as_os_str().is_empty() {
                    tokio::fs::create_dir_all(parent).await?;
                }
            }
        }
    }

    let connect_opts = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(20)
        .min_connections(2)
        .acquire_timeout(std::time::Duration::from_secs(30))
        .connect_with(connect_opts)
        .await?;

    // Enable WAL mode for better concurrency
    sqlx::query("PRAGMA journal_mode=WAL;")
        .execute(&pool)
        .await?;
    sqlx::query("PRAGMA synchronous=NORMAL;")
        .execute(&pool)
        .await?;
    sqlx::query("PRAGMA foreign_keys=ON;")
        .execute(&pool)
        .await?;
    sqlx::query("PRAGMA busy_timeout=5000;")
        .execute(&pool)
        .await?;
    sqlx::query("PRAGMA wal_autocheckpoint=1000;")
        .execute(&pool)
        .await?;

    Ok(pool)
}

/// Helper to parse a SQL script into individual executable statements,
/// properly ignoring `--` comments outside single-quoted string literals
/// and avoiding splits on semicolons inside quotes.
pub fn split_sql_statements(sql: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut in_single_quote = false;

    for line in sql.lines() {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let ch = chars[i];
            if in_single_quote {
                current.push(ch);
                if ch == '\'' {
                    if i + 1 < chars.len() && chars[i + 1] == '\'' {
                        current.push(chars[i + 1]);
                        i += 1;
                    } else {
                        in_single_quote = false;
                    }
                }
            } else if ch == '-' && i + 1 < chars.len() && chars[i + 1] == '-' {
                // Rest of line is a SQL comment
                break;
            } else if ch == '\'' {
                in_single_quote = true;
                current.push(ch);
            } else if ch == ';' {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    statements.push(trimmed.to_string());
                }
                current.clear();
            } else {
                current.push(ch);
            }
            i += 1;
        }
        current.push('\n');
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        statements.push(trimmed.to_string());
    }

    statements
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    // 1. Ensure the migration tracking table exists
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS _schema_migrations (
            version TEXT PRIMARY KEY NOT NULL,
            applied_at TEXT NOT NULL DEFAULT (datetime('now'))
        );"
    )
    .execute(pool)
    .await?;

    // 2. Define all embedded migrations in order
    let migrations: Vec<(&str, &str)> = vec![
        ("001_initial", include_str!("../../migrations/001_initial.sql")),
        ("002_ensure_schema", include_str!("../../migrations/002_ensure_schema.sql")),
        ("003_nvr_integration", include_str!("../../migrations/003_nvr_integration.sql")),
    ];

    for (version, sql) in migrations {
        // Check if migration has already been applied
        let applied: Option<(String,)> = sqlx::query_as(
            "SELECT version FROM _schema_migrations WHERE version = ?"
        )
        .bind(version)
        .fetch_optional(pool)
        .await?;

        if applied.is_none() {
            tracing::info!("Applying database migration: {}", version);
            let mut tx = pool.begin().await?;
            let statements = split_sql_statements(sql);
            for statement in statements {
                sqlx::query(&statement)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| anyhow!("Failed executing statement in migration {}: {}\nStatement: {}", version, e, statement))?;
            }

            sqlx::query(
                "INSERT INTO _schema_migrations (version, applied_at) VALUES (?, datetime('now'))"
            )
            .bind(version)
            .execute(&mut *tx)
            .await?;

            tx.commit().await?;
            tracing::info!("Successfully applied migration: {}", version);
        } else {
            tracing::debug!("Migration {} already applied, skipping", version);
        }
    }

    tracing::info!("Database migrations completed successfully");
    Ok(())
}

/// Validates that all required database tables and indexes exist.
/// Runs a live dashboard query to guarantee no missing-table errors occur at runtime.
pub async fn validate_schema(pool: &SqlitePool) -> Result<()> {
    tracing::info!("Validating database schema...");

    // Check required tables
    let required_tables = [
        "camera_groups",
        "cameras",
        "camera_status",
        "camera_settings",
        "grid_layouts",
        "nvrs",
        "nvr_channels",
    ];

    for table in &required_tables {
        let exists: Option<(String,)> = sqlx::query_as(
            "SELECT name FROM sqlite_master WHERE type='table' AND name=?"
        )
        .bind(table)
        .fetch_optional(pool)
        .await?;

        if exists.is_none() {
            return Err(anyhow!("Schema validation failed: required table '{}' is missing from the database", table));
        }
    }

    // Check required indexes and recreate if missing
    let required_indexes = [
        ("idx_cameras_group_id", "CREATE INDEX IF NOT EXISTS idx_cameras_group_id ON cameras(group_id)"),
        ("idx_cameras_enabled", "CREATE INDEX IF NOT EXISTS idx_cameras_enabled ON cameras(enabled)"),
        ("idx_camera_status_camera_id", "CREATE INDEX IF NOT EXISTS idx_camera_status_camera_id ON camera_status(camera_id)"),
        ("idx_camera_status_connection", "CREATE INDEX IF NOT EXISTS idx_camera_status_connection ON camera_status(connection_status)"),
        ("idx_camera_settings_camera_id", "CREATE INDEX IF NOT EXISTS idx_camera_settings_camera_id ON camera_settings(camera_id)"),
    ];

    for (index, ddl) in &required_indexes {
        let exists: Option<(String,)> = sqlx::query_as(
            "SELECT name FROM sqlite_master WHERE type='index' AND name=?"
        )
        .bind(index)
        .fetch_optional(pool)
        .await?;

        if exists.is_none() {
            tracing::warn!("Schema validation note: index '{}' not found, creating...", index);
            sqlx::query(ddl).execute(pool).await?;
        }
    }

    // Test dashboard stats query directly to verify all joins and aggregations work
    let stats = queries::get_dashboard_stats(pool).await
        .map_err(|e| anyhow!("Schema validation failed: dashboard stats test query failed: {}", e))?;

    tracing::info!(
        "Database schema validated successfully: {} tables checked, {} total cameras, {} groups",
        required_tables.len(),
        stats.total_cameras,
        stats.total_groups
    );

    Ok(())
}
