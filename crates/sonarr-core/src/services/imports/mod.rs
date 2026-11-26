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

use crate::services::commands::HandlerRegistry;

/// Registers this area's command handlers.
pub fn register_handlers(_registry: &mut HandlerRegistry) {}
