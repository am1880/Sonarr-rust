//! Pre-migration backups.
//!
//! Before we change an existing database for the first time (before
//! upgrading an upstream schema, or before applying a forward migration) we
//! write a consistent copy into `<config>/Backups/`. The copy is made with
//! `VACUUM INTO`, which reads through the open connection and therefore
//! includes anything still in the WAL file, and produces a standalone,
//! compacted SQLite file that upstream Sonarr (or `sqlite3`) can open directly.

use std::path::{Path, PathBuf};

use chrono::Utc;
use sqlx::SqlitePool;

use crate::error::{DbError, DbResult};

/// Name prefix shared by every backup taken before the same pending
/// migration, e.g. `sonarr_pre_migration_m1_`.
fn backup_prefix(stem: &str, tag: &str) -> String {
    format!("{stem}_pre_migration_{tag}_")
}

/// Name prefix of the copy taken before upgrading an upstream database from
/// schema version `from`, e.g. `sonarr_pre_upgrade_from_v217_`.
fn upgrade_prefix(stem: &str, from: i64) -> String {
    format!("{stem}_pre_upgrade_from_v{from}_")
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
    let prefix = backup_prefix(stem, tag);
    if let Some(existing) = existing_backups(dir, &prefix).await?.first() {
        tracing::debug!(backup = %existing.display(), "pre-migration backup already exists");
        return Ok(None);
    }
    write_backup(pool, dir, &prefix).await.map(Some)
}

/// Write the copy taken before upgrading an upstream database from schema
/// `from`: `<stem>_pre_upgrade_from_v<from>_<yyyy.MM.dd_HH.mm.ss>.db`.
///
/// Unlike [`backup_once`] this always takes a fresh copy, so the backup shows
/// the database as it is right before this upgrade attempt even if the user
/// kept running upstream Sonarr after an earlier, failed (rolled back)
/// attempt. Older copies with the same prefix are removed once the new one
/// is complete, so a restart loop does not fill the disk.
pub(crate) async fn backup_before_upgrade(
    pool: &SqlitePool,
    dir: &Path,
    stem: &str,
    from: i64,
) -> DbResult<PathBuf> {
    let prefix = upgrade_prefix(stem, from);
    let older = existing_backups(dir, &prefix).await?;
    let target = write_backup(pool, dir, &prefix).await?;
    for old in older {
        if old != target {
            tokio::fs::remove_file(&old).await?;
        }
    }
    Ok(target)
}

/// Complete backups in `dir` whose name starts with `prefix`.
async fn existing_backups(dir: &Path, prefix: &str) -> DbResult<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(e.into()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(prefix) && name.ends_with(".db") {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

async fn write_backup(pool: &SqlitePool, dir: &Path, prefix: &str) -> DbResult<PathBuf> {
    tokio::fs::create_dir_all(dir).await?;

    let timestamp = Utc::now().format("%Y.%m.%d_%H.%M.%S").to_string();
    let mut name = format!("{prefix}{timestamp}");
    let mut n = 1;
    while tokio::fs::try_exists(dir.join(format!("{name}.db"))).await? {
        name = format!("{prefix}{timestamp}_{n}");
        n += 1;
    }
    let target = dir.join(format!("{name}.db"));
    let partial = dir.join(format!("{name}.db.partial"));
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
    Ok(target)
}
