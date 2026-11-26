//! Media info via ffprobe (upstream `MediaFiles/MediaInfo/VideoFileInfoReader.cs`).
//!
//! [`VideoFileInfoReader`] runs the binary; [`ffprobe`] parses its JSON and
//! builds [`crate::models::MediaInfo`]; [`hdr`] classifies HDR formats.

pub mod ffprobe;
pub mod hdr;
pub mod pix_fmt;
pub mod reader;

pub use ffprobe::{media_info_from_analysis, FfprobeOutput};
pub use hdr::get_hdr_format;
pub use pix_fmt::PixelFormats;
pub use reader::{MediaInfoError, VideoFileInfoReader};

/// Upstream `VideoFileInfoReader.MINIMUM_MEDIA_INFO_SCHEMA_REVISION`: stored
/// media info older than this is re-read.
pub const MINIMUM_MEDIA_INFO_SCHEMA_REVISION: i32 = 14;

/// Upstream `VideoFileInfoReader.CURRENT_MEDIA_INFO_SCHEMA_REVISION`.
pub const CURRENT_MEDIA_INFO_SCHEMA_REVISION: i32 = 14;
