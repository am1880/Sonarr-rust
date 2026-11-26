//! Media file handling ported from upstream `NzbDrone.Core/MediaFiles`:
//! the filesystem-facing, database-independent parts.
//!
//! - [`extensions`]: video / archive extension tables (`MediaFileExtensions`,
//!   `FileExtensions`).
//! - [`disk_scan`]: file discovery and exclusion filters (`DiskScanService`).
//! - [`detect_sample`]: sample detection (`DetectSample`).
//! - [`moving`]: folder creation and transfer for imports
//!   (`EpisodeFileMovingService`).
//! - [`file_date`]: air-date mtimes (`UpdateEpisodeFileService`).
//! - [`attributes`]: permissions (`MediaFileAttributeService`).
//! - [`media_info`]: ffprobe reader (`VideoFileInfoReader`).
//!
//! Owner: the media-files module.

pub mod attributes;
pub mod detect_sample;
pub mod disk_scan;
pub mod extensions;
pub mod file_date;
pub mod media_info;
pub mod moving;

pub use attributes::PermissionSettings;
pub use detect_sample::DetectSampleResult;
pub use file_date::FileDateType;
pub use media_info::{VideoFileInfoReader, CURRENT_MEDIA_INFO_SCHEMA_REVISION};
pub use moving::{EpisodeFolderCreated, MoveEpisodeFileError};
