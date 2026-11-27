//! Backups (upstream `Backup/BackupService.cs`,
//! `Datastore/DatabaseRestorationService.cs`).
//!
//! # Creating
//!
//! [`BackupService::backup`] writes `<backup folder>/<type>/sonarr_backup_v
//! <version>_<yyyy.MM.dd_HH.mm.ss>.zip` (local time) holding `config.xml`,
//! a consistent snapshot of `sonarr.db` made with `VACUUM INTO` (it reads
//! through the open pool, WAL included, and is switched to a rollback
//! journal like upstream's copy) and an `INFO` file (version and time). The
//! backup folder is the `BackupFolder` setting (default `Backups`, relative
//! to the data folder); scheduled backups first delete scheduled backups
//! older than `BackupRetention` days (default 28). The schedule
//! (`BackupInterval`, 1–7 days) is the `Backup` scheduled task.
//!
//! Our backups hold a schema-241 database (upstream's develop schema):
//! upstream v4 cannot open them. Upstream v4 backups restore into us; the
//! database is upgraded on the next start, after a pre-migration copy.
//!
//! # Restoring
//!
//! [`BackupService::restore_file`] validates the archive before anything is
//! touched: every entry must be a plain relative name (absolute paths,
//! `..` or nested paths are refused: no zip-slip), it must contain
//! `sonarr.db` (or the old `nzbdrone.db`) and / or `config.xml`, the
//! database must be a SQLite file with Sonarr's `VersionInfo` table that
//! passes `PRAGMA quick_check`, and the config must be a `<Config>` XML
//! document. The files are extracted into a temporary folder and then
//! staged next to the live ones as `sonarr.restore` (upstream's name) and
//! `config.xml.restore`.
//!
//! Nothing live is replaced while the application runs. The staged files
//! are swapped in by [`apply_pending_restore`] when the databases are
//! closed: on shutdown and, should the process have been killed, before
//! the databases are opened at the next start. The files they replace are
//! moved to `<data>/Backups/restore_replaced_<timestamp>/`. The API answers
//! `{"restartRequired": true}`, as upstream, and the UI then offers the
//! restart.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Local, Utc};
use sonarr_db::repositories::profiles::ConfigRepository;

use crate::app::AppContext;
use crate::services::activity::backups::{backup_folder, list_backups, Backup, BackupType};

/// Staged database (upstream `AppFolderInfo.GetDatabaseRestore()`).
pub const DB_RESTORE: &str = "sonarr.restore";
/// Staged configuration.
pub const CONFIG_RESTORE: &str = "config.xml.restore";
const DB: &str = "sonarr.db";
const CONFIG: &str = "config.xml";

/// Errors of backup and restore.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    #[error("Backup folder {0} is not writable")]
    NotWritable(String),
    /// Upstream `RestoreBackupFailedException(NotFound, ...)` and unknown
    /// backup ids.
    #[error("{0}")]
    NotFound(String),
    /// The file is not a usable backup.
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Task(String),
}

pub type BackupResult<T> = Result<T, BackupError>;

/// What a restore staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RestoreOutcome {
    pub database: bool,
    pub config: bool,
}

/// Creates, lists and restores backups.
pub struct BackupService {
    ctx: AppContext,
    temp_root: PathBuf,
    version: String,
}

impl BackupService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            temp_root: std::env::temp_dir().join("sonarr"),
            version: super::host::identity(ctx).version,
        }
    }

    /// Uses another temporary folder (upstream `AppFolderInfo.TempFolder`).
    pub fn with_temp_folder(mut self, dir: impl Into<PathBuf>) -> Self {
        self.temp_root = dir.into();
        self
    }

    /// Uses another version in backup names.
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Upstream `GetBackupFolder(type)`.
    pub async fn folder(&self, backup_type: BackupType) -> PathBuf {
        backup_folder(&self.ctx).await.join(backup_type.folder())
    }

    /// Upstream `GetBackups()`, newest first.
    pub async fn list(&self) -> BackupResult<Vec<Backup>> {
        list_backups(&self.ctx)
            .await
            .map_err(|e| BackupError::Task(e.to_string()))
    }

    /// The backup with this id.
    pub async fn find(&self, id: i32) -> BackupResult<Backup> {
        self.list()
            .await?
            .into_iter()
            .find(|b| b.id == id)
            .ok_or_else(|| BackupError::NotFound(String::new()))
    }

    async fn retention_days(&self) -> i64 {
        ConfigRepository::new(self.ctx.main_db().pool())
            .get_value("backupretention")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(28)
    }

    /// Upstream `Backup(type)`; returns the written file.
    pub async fn backup(&self, backup_type: BackupType) -> BackupResult<PathBuf> {
        tracing::info!("Starting Backup");
        let folder = self.folder(backup_type).await;
        let temp = self
            .temp_root
            .join(format!("sonarr_backup_{}", uuid::Uuid::new_v4().simple()));
        tokio::fs::create_dir_all(&temp).await?;
        tokio::fs::create_dir_all(&folder).await?;
        if !folder_writable(&folder).await {
            return Err(BackupError::NotWritable(folder.display().to_string()));
        }
        let now = Local::now();
        let name = format!(
            "sonarr_backup_v{}_{}.zip",
            self.version,
            now.format("%Y.%m.%d_%H.%M.%S")
        );
        let target = folder.join(&name);

        empty_folder(&temp).await?;
        if backup_type != BackupType::Manual {
            self.cleanup_old_backups(backup_type).await;
        }

        tracing::debug!("Backing up config.xml");
        let config = self.ctx.app_data().join(CONFIG);
        if tokio::fs::try_exists(&config).await.unwrap_or(false) {
            tokio::fs::copy(&config, temp.join(CONFIG)).await?;
        }

        tracing::debug!("Backing up database");
        let db_copy = temp.join(DB);
        snapshot_database(&self.ctx, &db_copy).await?;

        let info = format!("v{}\n{}\n", self.version, now.format("%Y-%m-%d %H:%M:%S"));
        tokio::fs::write(temp.join("INFO"), info).await?;

        tracing::debug!("Creating backup zip");
        let partial = folder.join(format!("{name}.partial"));
        let temp_dir = temp.clone();
        let partial_path = partial.clone();
        tokio::task::spawn_blocking(move || create_zip(&partial_path, &temp_dir))
            .await
            .map_err(|e| BackupError::Task(e.to_string()))??;
        tokio::fs::rename(&partial, &target).await?;
        tokio::fs::remove_dir_all(&temp).await?;
        tracing::debug!("Backup zip created");
        tracing::info!("Backup written to {}", target.display());
        Ok(target)
    }

    /// Upstream `CleanupOldBackups(type)`.
    async fn cleanup_old_backups(&self, backup_type: BackupType) {
        let retention = self.retention_days().await;
        tracing::debug!("Cleaning up backup files older than {retention} days");
        let cutoff = Utc::now() - chrono::TimeDelta::days(retention);
        let backups = self.list().await.unwrap_or_default();
        for b in backups.into_iter().filter(|b| b.backup_type == backup_type) {
            if b.time < cutoff {
                tracing::debug!("Deleting old backup file: {}", b.path.display());
                if let Err(e) = tokio::fs::remove_file(&b.path).await {
                    tracing::warn!("Unable to delete old backup {}: {e}", b.path.display());
                }
            }
        }
        tracing::debug!("Finished cleaning up old backup files");
    }

    /// Upstream `DeleteBackup(id)`.
    pub async fn delete(&self, id: i32) -> BackupResult<()> {
        let backup = self.find(id).await?;
        if !tokio::fs::try_exists(&backup.path).await.unwrap_or(false) {
            return Err(BackupError::NotFound(String::new()));
        }
        tokio::fs::remove_file(&backup.path).await?;
        Ok(())
    }

    /// Restores the backup with this id (`POST /system/backup/restore/{id}`).
    pub async fn restore_id(&self, id: i32) -> BackupResult<RestoreOutcome> {
        let backup = self.find(id).await?;
        self.restore_file(&backup.path).await
    }

    /// Upstream `Restore(path)`: a `.zip` backup, or a bare `.db` / `.xml`
    /// file (upload). Stages the files; see the module documentation.
    pub async fn restore_file(&self, path: &Path) -> BackupResult<RestoreOutcome> {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        // One folder per restore, so concurrent restores cannot mix files.
        let work = self.temp_root.join(format!(
            "sonarr_backup_restore_{}",
            uuid::Uuid::new_v4().simple()
        ));
        if tokio::fs::try_exists(&work).await.unwrap_or(false) {
            tokio::fs::remove_dir_all(&work).await?;
        }
        tokio::fs::create_dir_all(&work).await?;
        let result = self.stage(path, &ext, &work).await;
        if let Err(e) = tokio::fs::remove_dir_all(&work).await {
            tracing::debug!("Unable to remove {}: {e}", work.display());
        }
        result
    }

    async fn stage(&self, path: &Path, ext: &str, work: &Path) -> BackupResult<RestoreOutcome> {
        let (db, config) = match ext {
            "zip" => {
                let source = path.to_path_buf();
                let target = work.to_path_buf();
                tokio::task::spawn_blocking(move || extract_backup(&source, &target))
                    .await
                    .map_err(|e| BackupError::Task(e.to_string()))??
            }
            "db" => {
                let copy = work.join(DB);
                tokio::fs::copy(path, &copy).await?;
                (Some(copy), None)
            }
            "xml" => {
                let copy = work.join(CONFIG);
                tokio::fs::copy(path, &copy).await?;
                (None, Some(copy))
            }
            _ => {
                return Err(BackupError::Invalid(
                    "Invalid extension, must be one of: .zip, .db, .xml".into(),
                ))
            }
        };
        if db.is_none() && config.is_none() {
            return Err(BackupError::NotFound(
                "Unable to restore database file from backup".into(),
            ));
        }
        if let Some(db) = &db {
            validate_database(db).await?;
        }
        if let Some(config) = &config {
            validate_config(config).await?;
        }
        let app_data = self.ctx.app_data();
        let mut outcome = RestoreOutcome::default();
        if let Some(db) = db {
            stage_file(&db, &app_data.join(DB_RESTORE)).await?;
            outcome.database = true;
        }
        if let Some(config) = config {
            stage_file(&config, &app_data.join(CONFIG_RESTORE)).await?;
            outcome.config = true;
        }
        tracing::info!(
            "Backup staged for restore (database: {}, config: {}); restart to apply",
            outcome.database,
            outcome.config
        );
        Ok(outcome)
    }
}

async fn folder_writable(folder: &Path) -> bool {
    let probe = folder.join(".sonarr_write_test");
    let ok = tokio::fs::write(&probe, b"test").await.is_ok();
    let _ = tokio::fs::remove_file(&probe).await;
    ok
}

async fn empty_folder(dir: &Path) -> BackupResult<()> {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return Ok(()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let p = entry.path();
        if entry.file_type().await?.is_dir() {
            tokio::fs::remove_dir_all(&p).await?;
        } else {
            tokio::fs::remove_file(&p).await?;
        }
    }
    Ok(())
}

/// `MakeDatabaseBackup.BackupDatabase`: a consistent copy of the main
/// database at `target`, in rollback-journal mode.
pub async fn snapshot_database(ctx: &AppContext, target: &Path) -> BackupResult<()> {
    if tokio::fs::try_exists(target).await.unwrap_or(false) {
        tokio::fs::remove_file(target).await?;
    }
    let target_str = target
        .to_str()
        .ok_or_else(|| BackupError::Invalid(format!("{} is not valid UTF-8", target.display())))?;
    sqlx::query("VACUUM INTO ?")
        .bind(target_str)
        .execute(ctx.main_db().pool())
        .await?;
    use sqlx::ConnectOptions;
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(target)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Truncate)
        .connect()
        .await?;
    sqlx::query("PRAGMA journal_mode=truncate")
        .execute(&mut conn)
        .await?;
    use sqlx::Connection;
    conn.close().await?;
    Ok(())
}

fn create_zip(target: &Path, source_dir: &Path) -> BackupResult<()> {
    let file = std::fs::File::create(target)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut names: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(source_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        // `sonarr.db-journal` left over by the snapshot is not wanted.
        if name.ends_with("-journal") {
            continue;
        }
        names.push((name, entry.path()));
    }
    names.sort();
    for (name, path) in names {
        zip.start_file(name, options)?;
        let mut f = std::fs::File::open(&path)?;
        std::io::copy(&mut f, &mut zip)?;
    }
    zip.finish()?.flush()?;
    Ok(())
}

/// Whether an archive entry name is a plain file name at the top level.
fn plain_name(name: &str) -> Option<&str> {
    if name.is_empty() || name.contains('\\') || name.contains('\0') {
        return None;
    }
    let path = Path::new(name);
    let mut components = path.components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Some(name),
        _ => None,
    }
}

/// Validates every entry name and extracts the database and config into
/// `target`. Upstream extracts the whole archive and picks the top-level
/// `config.xml`, `nzbdrone.db` or `sonarr.db` (case-insensitive).
fn extract_backup(
    zip_path: &Path,
    target: &Path,
) -> BackupResult<(Option<PathBuf>, Option<PathBuf>)> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    // Refuse the whole archive when any entry could escape the folder.
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let name = entry.name()?.to_string();
        let trimmed = name.trim_end_matches('/');
        let safe = entry.enclosed_name().is_some()
            && !name.starts_with('/')
            && !name.contains('\\')
            && Path::new(trimmed)
                .components()
                .all(|c| matches!(c, Component::Normal(_)));
        if !safe {
            return Err(BackupError::Invalid(format!(
                "Backup contains an unsafe path: {name}"
            )));
        }
    }
    let mut db = None;
    let mut config = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let entry_name = entry.name()?.to_string();
        let Some(name) = plain_name(&entry_name).map(str::to_ascii_lowercase) else {
            continue;
        };
        let out_name = match name.as_str() {
            "config.xml" => CONFIG,
            "sonarr.db" | "nzbdrone.db" => DB,
            _ => continue,
        };
        let out = target.join(out_name);
        let mut f = std::fs::File::create(&out)?;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n])?;
        }
        f.sync_all()?;
        if out_name == DB {
            db = Some(out);
        } else {
            config = Some(out);
        }
    }
    Ok((db, config))
}

/// The restored database must be a Sonarr SQLite database.
async fn validate_database(path: &Path) -> BackupResult<()> {
    let invalid =
        |m: &str| BackupError::Invalid(format!("The backup's database is not usable: {m}"));
    let mut header = [0u8; 16];
    {
        let mut f = tokio::fs::File::open(path).await?;
        use tokio::io::AsyncReadExt;
        f.read_exact(&mut header)
            .await
            .map_err(|_| invalid("file too short"))?;
    }
    if &header != b"SQLite format 3\0" {
        return Err(invalid("not a SQLite database"));
    }
    use sqlx::{ConnectOptions, Connection};
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .connect()
        .await
        .map_err(|e| invalid(&e.to_string()))?;
    let check: (String,) = sqlx::query_as("PRAGMA quick_check")
        .fetch_one(&mut conn)
        .await
        .map_err(|e| invalid(&e.to_string()))?;
    if !check.0.eq_ignore_ascii_case("ok") {
        let _ = conn.close().await;
        return Err(invalid(&check.0));
    }
    let version: Option<(i64,)> = sqlx::query_as("SELECT MAX(\"Version\") FROM \"VersionInfo\"")
        .fetch_optional(&mut conn)
        .await
        .map_err(|_| invalid("no VersionInfo table"))?;
    let _ = conn.close().await;
    match version {
        Some((v,)) if v > 0 => {
            tracing::info!("Restoring a database at schema version {v}");
            Ok(())
        }
        _ => Err(invalid("no schema version")),
    }
}

/// The restored config must be upstream's `<Config>` document.
async fn validate_config(path: &Path) -> BackupResult<()> {
    let text = tokio::fs::read_to_string(path)
        .await
        .map_err(|_| BackupError::Invalid("The backup's config.xml is not text".into()))?;
    let body = text.trim_start_matches('\u{feff}').trim_start();
    let body = match body.strip_prefix("<?xml") {
        Some(rest) => rest
            .split_once("?>")
            .map(|(_, r)| r.trim_start())
            .unwrap_or(""),
        None => body,
    };
    if body.starts_with("<Config>") || body.starts_with("<Config ") || body.starts_with("<Config/>")
    {
        Ok(())
    } else {
        Err(BackupError::Invalid(
            "The backup's config.xml is not a Sonarr configuration".into(),
        ))
    }
}

async fn stage_file(source: &Path, target: &Path) -> BackupResult<()> {
    let partial = target.with_extension("partial");
    tokio::fs::copy(source, &partial).await?;
    tokio::fs::rename(&partial, target).await?;
    Ok(())
}

/// Swaps staged restore files into place (upstream
/// `DatabaseRestorationService.Restore`, plus the staged `config.xml`).
/// Call only while no database connection is open. Replaced files are
/// kept in `<data>/Backups/restore_replaced_<timestamp>/`. Returns what was
/// restored. Blocking: call from a blocking context or at shutdown.
pub fn apply_pending_restore(app_data: &Path) -> std::io::Result<RestoreOutcome> {
    let db_restore = app_data.join(DB_RESTORE);
    let config_restore = app_data.join(CONFIG_RESTORE);
    let mut outcome = RestoreOutcome::default();
    if !db_restore.is_file() && !config_restore.is_file() {
        return Ok(outcome);
    }
    let stamp: DateTime<Local> = Local::now();
    let keep = app_data.join("Backups").join(format!(
        "restore_replaced_{}",
        stamp.format("%Y.%m.%d_%H.%M.%S")
    ));
    std::fs::create_dir_all(&keep)?;
    if db_restore.is_file() {
        tracing::info!("Restoring Database");
        let db = app_data.join(DB);
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let p = PathBuf::from(format!("{}{suffix}", db.display()));
            if p.exists() {
                let dest = keep.join(format!("{DB}{suffix}"));
                std::fs::rename(&p, &dest).or_else(|_| {
                    std::fs::copy(&p, &dest)?;
                    std::fs::remove_file(&p)
                })?;
            }
        }
        if let Err(e) = std::fs::rename(&db_restore, &db) {
            // Put the old database back rather than leave none.
            let _ = std::fs::rename(keep.join(DB), &db);
            return Err(e);
        }
        outcome.database = true;
    }
    if config_restore.is_file() {
        tracing::info!("Restoring config.xml");
        let config = app_data.join(CONFIG);
        if config.exists() {
            std::fs::copy(&config, keep.join(CONFIG))?;
        }
        std::fs::rename(&config_restore, &config)?;
        outcome.config = true;
    }
    tracing::info!("Restore applied; replaced files kept in {}", keep.display());
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names() {
        assert_eq!(plain_name("sonarr.db"), Some("sonarr.db"));
        assert_eq!(plain_name("../sonarr.db"), None);
        assert_eq!(plain_name("/etc/passwd"), None);
        assert_eq!(plain_name("a/b"), None);
        assert_eq!(plain_name("..\\x"), None);
    }
}
