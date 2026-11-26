//! Services for the `activity` feature area: history, blocklist, download
//! history, tracked downloads and the queue, logs, and the system utilities
//! the UI's activity and system pages use (file-system browsing, disk
//! space, backups, media covers, release-name parsing).
//!
//! | Upstream | Here |
//! |---|---|
//! | `History/HistoryService.cs` | [`history`] |
//! | `Blocklisting/BlocklistService.cs` | [`blocklist`] |
//! | `Download/History/DownloadHistoryService.cs` | [`download_history`] |
//! | `Download/FailedDownloadService.cs`, `IgnoredDownloadService.cs` | [`failed`] |
//! | `Download/TrackedDownloads/*` | [`tracked`] |
//! | `Queue/QueueService.cs`, `Download/Pending/PendingReleaseService.cs` (queue part) | [`queue`] |
//! | `Download/DownloadClientProvider.cs` (enabled clients) | [`download_clients`] |
//! | `Instrumentation/LogService.cs`, log file controllers | [`logs`] |
//! | `Disk/FileSystemLookupService.cs` | [`filesystem`] |
//! | `DiskSpace/DiskSpaceService.cs` | [`disk_space`] |
//! | `Backup/BackupService.cs` (listing) | [`backups`] |
//! | `MediaCover/MediaCoverService.cs` (cache) | [`media_cover`] |
//! | `ParseController` logic | [`parse`] |
//!
//! Series and episodes are read with a private row mapping ([`mapping`],
//! [`lookup`]) until the series and episode services are shared.

pub mod backups;
pub mod blocklist;
pub mod disk_space;
pub mod download_clients;
pub mod download_history;
pub mod error;
pub mod failed;
pub mod filesystem;
pub mod hash;
pub mod history;
pub mod logs;
pub mod lookup;
pub mod mapping;
pub mod media_cover;
pub mod parse;
pub mod queue;
pub mod tracked;

pub use error::{ActivityError, ActivityResult};
pub use sonarr_db::repositories::media::{Page, PagingSpec, SortDirection};

use crate::app::AppContext;

/// Startup work: nothing has to run before the first request (the tracked
/// download cache fills on the first [`tracked::refresh_tracked_downloads`]).
pub async fn on_startup(ctx: &AppContext) {
    let _ = ctx;
}

/// `RefreshMonitoredDownloadsCommand` (also `CheckForFinishedDownloadCommand`).
pub async fn refresh_monitored_downloads(ctx: &AppContext) -> ActivityResult<()> {
    tracked::refresh_tracked_downloads(ctx).await
}

/// `ClearBlocklistCommand`.
pub async fn clear_blocklist(ctx: &AppContext) -> ActivityResult<()> {
    blocklist::BlocklistService::new(ctx).clear().await
}

/// `ClearLogCommand`: empties the log database (no-op when it is disabled).
pub async fn clear_log(ctx: &AppContext) -> ActivityResult<()> {
    logs::LogService::new(ctx).clear().await
}

/// `DeleteLogFilesCommand`: deletes the files in `<app_data>/logs`.
pub async fn delete_log_files(ctx: &AppContext) -> ActivityResult<()> {
    logs::delete_log_files(&logs::log_folder(ctx)).await
}

/// `DeleteUpdateLogFilesCommand`: deletes the files in `<app_data>/UpdateLogs`.
pub async fn delete_update_log_files(ctx: &AppContext) -> ActivityResult<()> {
    logs::delete_log_files(&logs::update_log_folder(ctx)).await
}
