//! Errors of the activity services.

use sonarr_db::DbError;

/// An activity service failure; the API maps each variant to upstream's
/// response.
#[derive(Debug, thiserror::Error)]
pub enum ActivityError {
    #[error("database error: {0}")]
    Db(#[from] DbError),
    /// Upstream `ModelNotFoundException` / `NotFoundException`.
    #[error("{0}")]
    NotFound(String),
    /// Upstream `InvalidOperationException`.
    #[error("{0}")]
    InvalidOperation(String),
    /// Upstream `BadRequestException`.
    #[error("{0}")]
    BadRequest(String),
    /// A download client call failed.
    #[error("download client error: {0}")]
    DownloadClient(String),
    /// A lookup port (series, episodes, ...) failed.
    #[error("{0}")]
    Port(String),
    /// File-system failure.
    #[error("{0}")]
    Io(String),
    /// Outbound HTTP failure.
    #[error("{0}")]
    Http(String),
}

impl From<std::io::Error> for ActivityError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<Box<dyn std::error::Error + Send + Sync>> for ActivityError {
    fn from(e: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Self::Port(e.to_string())
    }
}

impl From<sonarr_download::DownloadClientError> for ActivityError {
    fn from(e: sonarr_download::DownloadClientError) -> Self {
        Self::DownloadClient(e.to_string())
    }
}

/// Result alias.
pub type ActivityResult<T> = Result<T, ActivityError>;
