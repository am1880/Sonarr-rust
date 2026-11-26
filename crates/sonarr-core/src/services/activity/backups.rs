//! Backup listing and deletion (upstream `Backup/BackupService.GetBackups`
//! and `BackupController`). Creating and restoring backups is not done yet.

use std::path::PathBuf;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use sonarr_db::repositories::profiles::ConfigRepository;

use super::error::{ActivityError, ActivityResult};
use super::hash::hash_int31;
use crate::app::AppContext;

/// `BackupType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupType {
    Scheduled,
    Manual,
    Update,
}

impl BackupType {
    pub const ALL: [BackupType; 3] = [Self::Scheduled, Self::Manual, Self::Update];

    /// The C# enum name (`ToString()`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Scheduled => "Scheduled",
            Self::Manual => "Manual",
            Self::Update => "Update",
        }
    }

    /// The folder name (`ToString().ToLower()`).
    pub fn folder(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Manual => "manual",
            Self::Update => "update",
        }
    }
}

/// A backup file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    /// `GetHashInt31("backup-{Type}-{Name}")`.
    pub id: i32,
    pub name: String,
    pub backup_type: BackupType,
    pub size: i64,
    pub time: DateTime<Utc>,
    pub path: PathBuf,
}

fn backup_file_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(nzbdrone|sonarr)_backup_(v[0-9.]+_)?[._0-9]+\.zip").ok())
        .as_ref()
}

/// `GetBackupFolder()`: the `BackupFolder` setting (default `Backups`),
/// relative to the app data folder unless rooted.
pub async fn backup_folder(ctx: &AppContext) -> PathBuf {
    let configured = ConfigRepository::new(ctx.main_db().pool())
        .get_value("backupfolder")
        .await
        .ok()
        .flatten()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "Backups".to_string());
    let path = PathBuf::from(&configured);
    if path.is_absolute() {
        path
    } else {
        ctx.app_data().join(path)
    }
}

/// `GetBackups()`, newest first.
pub async fn list_backups(ctx: &AppContext) -> ActivityResult<Vec<Backup>> {
    let root = backup_folder(ctx).await;
    let mut out = Vec::new();
    for backup_type in BackupType::ALL {
        let folder = root.join(backup_type.folder());
        let mut dir = match tokio::fs::read_dir(&folder).await {
            Ok(d) => d,
            Err(_) => continue,
        };
        while let Some(entry) = dir.next_entry().await? {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !backup_file_regex().is_some_and(|re| re.is_match(&name)) {
                continue;
            }
            let meta = entry.metadata().await?;
            if !meta.is_file() {
                continue;
            }
            out.push(Backup {
                id: hash_int31(&format!("backup-{}-{}", backup_type.name(), name)),
                name,
                backup_type,
                size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
                time: meta
                    .modified()
                    .map(DateTime::<Utc>::from)
                    .unwrap_or_default(),
                path: entry.path(),
            });
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.time));
    Ok(out)
}

/// `DeleteBackup(id)`: 404 when unknown.
pub async fn delete_backup(ctx: &AppContext, id: i32) -> ActivityResult<()> {
    let backup = list_backups(ctx)
        .await?
        .into_iter()
        .find(|b| b.id == id)
        .ok_or_else(|| ActivityError::NotFound(String::new()))?;
    tokio::fs::remove_file(&backup.path).await?;
    Ok(())
}
