//! Error type shared by every client in this crate.

/// Errors returned by the metadata source and the cloud-service clients.
///
/// The variants line up with upstream's exceptions so the API layer can map
/// them to the same HTTP status codes:
///
/// | Variant            | Upstream exception            | API status |
/// |--------------------|-------------------------------|------------|
/// | `SeriesNotFound`   | `SeriesNotFoundException`     | 404        |
/// | `InvalidSearchTerm`| `InvalidSearchTermException`  | 400        |
/// | `Unavailable`      | `SkyHookException` / `HttpException` | 503 |
#[derive(Debug, thiserror::Error)]
pub enum MetadataError {
    /// Transport or HTTP status error from one of the cloud services
    /// (scene mappings, TheXEM).
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// The requested series does not exist on the metadata source (SkyHook
    /// answered 404).
    #[error("Series with tvdbid {tvdb_id} was not found, it may have been removed from TheTVDB.")]
    SeriesNotFound { tvdb_id: i32 },

    /// The search term was rejected before any request was made (for
    /// example it is a file-system path).
    #[error("Invalid search term '{0}'")]
    InvalidSearchTerm(String),

    /// The response could not be parsed.
    #[error("failed to parse metadata response: {0}")]
    Parse(String),

    /// The metadata source is unavailable or returned a server error.
    #[error("metadata source unavailable: {0}")]
    Unavailable(String),

    /// TheXEM returned `result: failure` with a message that is not one of
    /// the known, ignorable ones.
    #[error("Error response received from Xem: {0}")]
    Xem(String),
}

/// Convenience alias.
pub type Result<T, E = MetadataError> = std::result::Result<T, E>;
