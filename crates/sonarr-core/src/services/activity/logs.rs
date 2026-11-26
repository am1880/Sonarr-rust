//! Logs: the log database (upstream `Instrumentation/LogService.cs`) and the
//! log files of `<app_data>/logs` and `<app_data>/UpdateLogs` (upstream
//! `LogFileControllerBase`).

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use sonarr_db::repositories::providers::{LogRepository, LogRow, Page, PagingSpec};

use super::error::ActivityResult;
use crate::app::AppContext;

/// The log folder (`AppFolderInfo.GetLogFolder`).
pub fn log_folder(ctx: &AppContext) -> PathBuf {
    ctx.app_data().join("logs")
}

/// The update log folder (`GetUpdateLogFolder`).
pub fn update_log_folder(ctx: &AppContext) -> PathBuf {
    ctx.app_data().join("UpdateLogs")
}

/// Upstream's log file route constraint `[-.a-zA-Z0-9]+?\.txt`: only plain
/// names ending in `.txt`, so no separators or traversal.
pub fn is_valid_log_file_name(name: &str) -> bool {
    name.len() > 4
        && name.to_ascii_lowercase().ends_with(".txt")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

/// `ILogService`.
#[derive(Debug, Clone)]
pub struct LogService {
    repo: Option<LogRepository>,
}

impl LogService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            repo: ctx.log_db().map(|db| LogRepository::new(db.pool())),
        }
    }

    /// Whether the log database is enabled.
    pub fn enabled(&self) -> bool {
        self.repo.is_some()
    }

    /// `Paged` with the API's `level` filter; `None` when the log database
    /// is disabled.
    pub async fn paged(
        &self,
        spec: &PagingSpec,
        level: Option<&str>,
    ) -> ActivityResult<Option<Page<LogRow>>> {
        match &self.repo {
            Some(repo) => Ok(Some(repo.paged_with_level(spec, level).await?)),
            None => Ok(None),
        }
    }

    /// `ClearLogCommand`.
    pub async fn clear(&self) -> ActivityResult<()> {
        if let Some(repo) = &self.repo {
            repo.clear().await?;
        }
        Ok(())
    }
}

/// A log file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFile {
    pub filename: String,
    pub path: PathBuf,
    pub last_write_time: DateTime<Utc>,
}

/// The files of `folder` (`GetFiles(folder, false)`), newest first;
/// `only_log_names` keeps names matching the route constraint (update
/// logs). A missing folder lists nothing.
pub async fn list_log_files(folder: &Path, only_log_names: bool) -> ActivityResult<Vec<LogFile>> {
    let mut out = Vec::new();
    let mut dir = match tokio::fs::read_dir(folder).await {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    while let Some(entry) = dir.next_entry().await? {
        let meta = entry.metadata().await?;
        if !meta.is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().into_owned();
        if only_log_names && !is_valid_log_file_name(&filename) {
            continue;
        }
        let last_write_time = meta
            .modified()
            .map(DateTime::<Utc>::from)
            .unwrap_or_default();
        out.push(LogFile {
            filename,
            path: entry.path(),
            last_write_time,
        });
    }
    out.sort_by(|a, b| a.filename.cmp(&b.filename));
    Ok(out)
}

/// The path of a log file in `folder`, if the name is valid and the file
/// exists.
pub async fn log_file_path(folder: &Path, filename: &str) -> Option<PathBuf> {
    if !is_valid_log_file_name(filename) {
        return None;
    }
    let path = folder.join(filename);
    match tokio::fs::metadata(&path).await {
        Ok(m) if m.is_file() => Some(path),
        _ => None,
    }
}

/// Deletes every file in `folder` (`DeleteLogFilesCommand`).
pub async fn delete_log_files(folder: &Path) -> ActivityResult<()> {
    for file in list_log_files(folder, false).await? {
        tokio::fs::remove_file(&file.path).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names() {
        assert!(is_valid_log_file_name("sonarr.txt"));
        assert!(is_valid_log_file_name("sonarr.0.txt"));
        assert!(is_valid_log_file_name("sonarr.debug.TXT"));
        assert!(!is_valid_log_file_name("../config.xml"));
        assert!(!is_valid_log_file_name("..%2Fsonarr.txt"));
        assert!(!is_valid_log_file_name("a/b.txt"));
        assert!(!is_valid_log_file_name(".txt"));
    }
}
