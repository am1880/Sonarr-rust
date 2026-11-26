//! Series metadata source: SkyHook (Sonarr's TVDB proxy at
//! `skyhook.sonarr.tv`), ported from upstream `NzbDrone.Core/MetadataSource`.
//!
//! Owner: the metadata module (this whole crate). This crate is a leaf: it
//! defines its own resource types and `sonarr-core` maps them to domain
//! types.

/// Errors returned by the metadata source.
#[derive(Debug, thiserror::Error)]
pub enum MetadataError {
    /// Transport or HTTP status error.
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// The requested series does not exist on the metadata source.
    #[error("series {tvdb_id} not found")]
    SeriesNotFound { tvdb_id: i32 },

    /// The response could not be parsed.
    #[error("failed to parse metadata response: {0}")]
    Parse(String),

    /// The metadata source is unavailable or returned a server error.
    #[error("metadata source unavailable: {0}")]
    Unavailable(String),
}
