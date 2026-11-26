//! Errors of the release services.

use crate::services::activity::ActivityError;
use crate::services::episodes::EpisodeError;
use crate::services::providers::ProviderError;
use crate::services::settings::SettingsError;

/// Why fetching, searching, deciding or grabbing failed. The variants named
/// after upstream exceptions decide how a grab failure is handled
/// (`ProcessDownloadDecisions.ProcessDecisionInternal`).
#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error(transparent)]
    Db(#[from] sonarr_db::DbError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Episodes(#[from] EpisodeError),
    #[error(transparent)]
    Activity(#[from] ActivityError),
    /// A port (lookup) failed.
    #[error("{0}")]
    Port(String),
    /// A requested entity does not exist.
    #[error("{0}")]
    NotFound(String),
    /// Upstream `SearchFailedException`.
    #[error("{0}")]
    SearchFailed(String),
    /// Upstream `DownloadClientUnavailableException`.
    #[error("{0}")]
    DownloadClientUnavailable(String),
    /// Upstream `DownloadClientAuthenticationException`.
    #[error("{0}")]
    DownloadClientAuthentication(String),
    /// Upstream `ReleaseUnavailableException`.
    #[error("{0}")]
    ReleaseUnavailable(String),
    /// Upstream `ReleaseBlockedException`.
    #[error("{0}")]
    ReleaseBlocked(String),
    /// Upstream `ReleaseDownloadException`.
    #[error("{0}")]
    ReleaseDownload(String),
    /// Upstream `DownloadClientRejectedReleaseException`.
    #[error("{0}")]
    Rejected(String),
    /// Any other failure.
    #[error("{0}")]
    Other(String),
}

impl ReleaseError {
    pub(crate) fn port(e: impl std::fmt::Display) -> Self {
        Self::Port(e.to_string())
    }
}

/// Result of the release services.
pub type ReleaseResult<T> = Result<T, ReleaseError>;
