//! Services for the `imports` feature area: import decisions, importing
//! files into a series, disk scans, completed / failed download handling
//! and manual import.
//!
//! | Upstream | Here |
//! |---|---|
//! | `MediaFiles/EpisodeImport/ImportDecisionMaker.cs` | [`decision_maker`] |
//! | `MediaFiles/EpisodeImport/Aggregation/**` | [`aggregation`] |
//! | `MediaFiles/EpisodeImport/Specifications/**` | [`specifications`] |
//! | `ImportApprovedEpisodes.cs`, `UpgradeMediaFileService.cs`, `EpisodeFileMovingService.cs` | [`import_approved`] |
//! | event handlers of imports and file deletions | [`events`] |
//! | `MediaFiles/DiskScanService.cs`, `MediaFileTableCleanupService.cs`, `UpdateMediaInfoService.cs` | [`disk_scan`] |
//! | `MediaFiles/DownloadedEpisodesImportService.cs`, `DownloadedEpisodesCommandService.cs` | [`downloaded`] |
//! | `Download/CompletedDownloadService.cs`, `DownloadProcessingService.cs`, `DownloadEventHub.cs` | [`completed`] |
//! | `MediaFiles/EpisodeImport/Manual/ManualImportService.cs` | [`manual`] |
//!
//! Extra files (subtitles, metadata, `Extras/*`) and script imports are not
//! ported yet.

pub mod aggregation;
pub mod completed;
pub mod decision_maker;
pub mod disk_scan;
pub mod downloaded;
pub mod env;
pub mod error;
pub mod events;
pub mod import_approved;
pub mod manual;
pub mod script_import;
pub mod specifications;
pub mod types;

pub use env::{
    set_disk_provider, set_media_info_provider, ImportEnv, MediaInfoProvider, NoMediaInfo,
};
pub use error::{ImportError, ImportResultT};
pub use types::{
    ImportDecision, ImportRejection, ImportRejectionReason, ImportResult, ImportResultType,
    RejectionType,
};

use crate::app::AppContext;
use crate::services::commands::{CommandError, CommandModel, HandlerRegistry};

async fn env(ctx: &AppContext) -> Result<ImportEnv, CommandError> {
    ImportEnv::load(ctx).await.map_err(CommandError::from)
}

/// `RescanSeriesCommand`.
pub async fn rescan_series(ctx: AppContext, command: CommandModel) -> Result<(), CommandError> {
    disk_scan::rescan_series(&env(&ctx).await?, &command).await
}

/// `DownloadedEpisodesScanCommand`.
pub async fn downloaded_episodes_scan(
    ctx: AppContext,
    command: CommandModel,
) -> Result<(), CommandError> {
    completed::downloaded_episodes_scan(&env(&ctx).await?, &command).await
}

/// `ManualImportCommand`.
pub async fn manual_import(ctx: AppContext, command: CommandModel) -> Result<(), CommandError> {
    manual::manual_import(&env(&ctx).await?, &command).await
}

/// `ProcessMonitoredDownloadsCommand`.
pub async fn process_monitored_downloads(
    ctx: AppContext,
    _command: CommandModel,
) -> Result<(), CommandError> {
    completed::process_monitored_downloads(&ctx)
        .await
        .map_err(CommandError::from)
}

/// `RefreshMonitoredDownloadsCommand` / `CheckForFinishedDownloadCommand`.
pub async fn refresh_monitored_downloads(
    ctx: AppContext,
    _command: CommandModel,
) -> Result<(), CommandError> {
    crate::services::activity::refresh_monitored_downloads(&ctx)
        .await
        .map_err(|e| CommandError::Failed(e.to_string()))
}

/// Registers this area's command handlers: `RescanSeries`,
/// `DownloadedEpisodesScan`, `ManualImport`, `ProcessMonitoredDownloads`,
/// and (replacing the activity area's) `RefreshMonitoredDownloads` /
/// `CheckForFinishedDownload`, which now also run the completed-download
/// check and queue `ProcessMonitoredDownloads`.
pub fn register_handlers(registry: &mut HandlerRegistry) {
    registry.register_fn("RescanSeries", rescan_series);
    registry.register_fn("DownloadedEpisodesScan", downloaded_episodes_scan);
    registry.register_fn("ManualImport", manual_import);
    registry.register_fn("ProcessMonitoredDownloads", process_monitored_downloads);
    registry.register_fn("RefreshMonitoredDownloads", refresh_monitored_downloads);
    registry.register_fn("CheckForFinishedDownload", |ctx, command| async move {
        tracing::warn!("A third party app used the deprecated CheckForFinishedDownload command, it should be updated RefreshMonitoredDownloads instead");
        refresh_monitored_downloads(ctx, command).await
    });
}
