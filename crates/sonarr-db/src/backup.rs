//! Pre-migration backups.
//!
//! Before we change an existing database for the first time (i.e. before
//! applying a forward migration to it) we write a consistent copy into
//! `<config>/Backups/`. The copy is made with `VACUUM INTO`, which reads
//! through the open connection and therefore includes anything still in the
//! WAL file, and produces a standalone, compacted SQLite file that upstream
//! Sonarr (or `sqlite3`) can open directly.

use std::path::{Path, PathBuf};

use chrono::Utc;
use sqlx::SqlitePool;

use crate::error::{DbError, DbResult};

/// Name prefix shared by every backup taken before the same pending
/// migration, e.g. `sonarr_pre_migration_m1_`.
fn backup_prefix(stem: &str, tag: &str) -> String {
    format!("{stem}_pre_migration_{tag}_")
}

/// Write a backup of the database behind `pool` into `dir`, unless one
/// tagged with `tag` already exists there.
///
/// `stem` is the database's file stem (`sonarr`, `logs`) and `tag`
/// identifies the change about to be made (we use the first pending forward
/// migration version). The file is named
/// `<stem>_pre_migration_<tag>_<yyyy.MM.dd_HH.mm.ss>.db`. Returns the path of
/// the new backup, or `None` when a matching backup was already present, which
/// makes this safe to call on every start-up (e.g. after a failed migration).
pub async fn backup_once(
    pool: &SqlitePool,
    dir: &Path,
    stem: &str,
    tag: &str,
) -> DbResult<Option<PathBuf>> {
    tokio::fs::create_dir_all(dir).await?;

    let prefix = backup_prefix(stem, tag);
    let mut entries = tokio::fs::read_dir(dir).await?;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&prefix) && name.ends_with(".db") {
            tracing::debug!(backup = %name, "pre-migration backup already exists");
            return Ok(None);
        }
    }

    let timestamp = Utc::now().format("%Y.%m.%d_%H.%M.%S");
    let target = dir.join(format!("{prefix}{timestamp}.db"));
    let partial = dir.join(format!("{prefix}{timestamp}.db.partial"));
    if tokio::fs::try_exists(&partial).await? {
        tokio::fs::remove_file(&partial).await?;
    }

    let partial_str = partial.to_str().ok_or_else(|| DbError::InvalidValue {
        column: "backup path",
        message: format!("{} is not valid UTF-8", partial.display()),
    })?;

    sqlx::query("VACUUM INTO ?")
        .bind(partial_str)
        .execute(pool)
        .await?;
    tokio::fs::rename(&partial, &target).await?;

    tracing::info!(backup = %target.display(), "wrote database backup before migrating");
    Ok(Some(target))
}
