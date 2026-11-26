//! Port of upstream `NzbDrone.Core/MediaFiles/RecycleBinProvider.cs`.
//!
//! The recycle bin path and cleanup age come from configuration upstream;
//! here they are part of [`RecycleBinSettings`], passed per call so the
//! caller always uses the current configuration.

use std::sync::Arc;

use chrono::{DateTime, Duration as ChronoDuration, Utc};

use super::error::{DiskError, DiskResult};
use super::path_ext::{combine, get_extension, get_file_name, get_file_name_without_extension};
use super::provider::DiskProvider;
use super::transfer::{FileTransfer, TransferMode};
use super::OsPath;

/// Recycle bin configuration (`RecycleBin`, `RecycleBinCleanupDays`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecycleBinSettings {
    /// Recycle bin folder; empty or `None` means delete permanently.
    pub path: Option<String>,
    /// Remove items older than this many days; `0` disables cleanup.
    pub cleanup_days: u32,
}

impl RecycleBinSettings {
    fn bin(&self) -> Option<&str> {
        self.path.as_deref().filter(|p| !p.trim().is_empty())
    }
}

/// Upstream `RecycleBinProvider`.
#[derive(Clone)]
pub struct RecycleBinProvider {
    disk: Arc<dyn DiskProvider>,
    transfer: Arc<dyn FileTransfer>,
}

impl RecycleBinProvider {
    pub fn new(disk: Arc<dyn DiskProvider>, transfer: Arc<dyn FileTransfer>) -> Self {
        Self { disk, transfer }
    }

    /// Upstream `DeleteFolder`: moves the folder into the recycle bin (or
    /// deletes it when no bin is configured).
    pub fn delete_folder(&self, settings: &RecycleBinSettings, path: &str) -> DiskResult<()> {
        tracing::info!("Attempting to send '{path}' to recycling bin");

        let Some(bin) = settings.bin() else {
            tracing::info!("Recycling Bin has not been configured, deleting permanently. {path}");
            self.disk.delete_folder(path, true)?;
            tracing::debug!("Folder has been permanently deleted: {path}");
            return Ok(());
        };

        let name = OsPath::new(path).name();
        let destination = combine(bin, &name);

        tracing::debug!("Moving '{path}' to '{destination}'");
        self.transfer
            .transfer_folder(path, &destination, TransferMode::MOVE)?;

        let now = Utc::now();
        tracing::debug!("Setting last accessed: {path}");
        self.disk.folder_set_last_write_time(&destination, now)?;
        for file in self.disk.get_files(&destination, true)? {
            self.set_last_write_time(&file, now);
        }

        tracing::debug!("Folder has been moved to the recycling bin: {destination}");
        Ok(())
    }

    /// Upstream `DeleteFile`: moves the file into the recycle bin (in
    /// `subfolder`, when given), renaming it `name_2.ext`, `name_3.ext`, ...
    /// on collision. Returns the recycle bin path, or `None` when the file
    /// was deleted permanently.
    pub fn delete_file(
        &self,
        settings: &RecycleBinSettings,
        path: &str,
        subfolder: &str,
    ) -> DiskResult<Option<String>> {
        tracing::debug!("Attempting to send '{path}' to recycling bin");

        let Some(bin) = settings.bin() else {
            tracing::info!("Recycling Bin has not been configured, deleting permanently. {path}");
            self.disk.delete_file(path)?;
            tracing::debug!("File has been permanently deleted: {path}");
            return Ok(None);
        };

        let file_name = get_file_name(path);
        let extension = get_extension(path);
        let destination_folder = combine(bin, subfolder);
        let mut destination = combine(&destination_folder, file_name);

        tracing::debug!("Creating folder {destination_folder}");
        if let Err(e) = self.disk.create_folder(&destination_folder) {
            tracing::error!("Unable to create the folder '{destination_folder}' in the recycling bin for the file '{file_name}': {e}");
            return Err(DiskError::RecycleBin {
                message: format!("Unable to create the folder '{destination_folder}' in the recycling bin for the file '{file_name}'"),
                source: Box::new(e),
            });
        }

        let mut index = 1;
        while self.disk.file_exists(&destination) {
            index += 1;
            let candidate = if extension.trim().is_empty() {
                format!("{file_name}_{index}")
            } else {
                format!(
                    "{}_{index}{extension}",
                    get_file_name_without_extension(file_name)
                )
            };
            destination = combine(&destination_folder, &candidate);
        }

        tracing::debug!("Moving '{path}' to '{destination}'");
        if let Err(e) = self
            .transfer
            .transfer_file(path, &destination, TransferMode::MOVE, false)
        {
            tracing::error!("Unable to move '{path}' to the recycling bin: '{destination}': {e}");
            return Err(DiskError::RecycleBin {
                message: format!("Unable to move '{path}' to the recycling bin: '{destination}'"),
                source: Box::new(e),
            });
        }

        self.set_last_write_time(&destination, Utc::now());

        tracing::debug!("File has been moved to the recycling bin: {destination}");
        Ok(Some(destination))
    }

    /// Upstream `Empty`: removes everything from the recycle bin.
    pub fn empty(&self, settings: &RecycleBinSettings) -> DiskResult<()> {
        let Some(bin) = settings.bin() else {
            tracing::info!("Recycle Bin has not been configured, cannot empty.");
            return Ok(());
        };

        tracing::info!("Removing all items from the recycling bin");

        for folder in self.disk.get_directories(bin)? {
            self.disk.delete_folder(&folder, true)?;
        }

        for file in self.disk.get_files(bin, false)? {
            self.disk.delete_file(&file)?;
        }

        tracing::debug!("Recycling Bin has been emptied.");
        Ok(())
    }

    /// Upstream `Cleanup`: removes files older than the configured number
    /// of days, then any folders left empty.
    pub fn cleanup(&self, settings: &RecycleBinSettings) -> DiskResult<()> {
        self.cleanup_at(settings, Utc::now())
    }

    /// [`RecycleBinProvider::cleanup`] relative to an explicit "now".
    pub fn cleanup_at(&self, settings: &RecycleBinSettings, now: DateTime<Utc>) -> DiskResult<()> {
        let Some(bin) = settings.bin() else {
            tracing::info!("Recycle Bin has not been configured, cannot cleanup.");
            return Ok(());
        };

        if settings.cleanup_days == 0 {
            tracing::info!("Automatic cleanup of Recycle Bin is disabled");
            return Ok(());
        }

        tracing::info!(
            "Removing items older than {} days from the recycling bin",
            settings.cleanup_days
        );

        let max_age = ChronoDuration::days(i64::from(settings.cleanup_days));
        let mut removed = 0usize;
        let mut skipped = 0usize;

        for file in self.disk.get_files(bin, true)? {
            if self.disk.file_get_last_write(&file)? + max_age > now {
                tracing::debug!("File hasn't expired yet, skipping: {file}");
                skipped += 1;
                continue;
            }

            removed += 1;
            tracing::debug!("File expired, deleting: {file}");
            self.disk.delete_file(&file)?;
        }

        self.disk.remove_empty_subfolders(bin)?;

        tracing::debug!(
            "Recycling Bin has been cleaned up. Removed: {removed}. Skipped: {skipped}"
        );
        Ok(())
    }

    fn set_last_write_time(&self, file: &str, time: DateTime<Utc>) {
        // Swallow failures (e.g. "Invalid parameter" on some NAS shares).
        tracing::trace!("Setting last write time for file: {file}");
        if let Err(e) = self.disk.file_set_last_write_time(file, time) {
            tracing::warn!("Failed to set last write time for file: {file}: {e}");
        }
    }
}
