use std::time::Duration;

use crate::common::validation::ValidationFailure;

/// Errors returned by download clients (upstream `DownloadClientException`,
/// `DownloadClientAuthenticationException`,
/// `DownloadClientUnavailableException`, `ReleaseDownloadException`,
/// `ReleaseUnavailableException`, `ReleaseBlockedException`,
/// `NotSupportedException`, ...).
#[derive(Debug, thiserror::Error)]
pub enum DownloadClientError {
    /// Transport-level HTTP failure.
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// Wrong credentials or API key.
    #[error("authentication failed: {0}")]
    Auth(String),

    /// The client cannot be reached or is not responding.
    #[error("download client unavailable: {0}")]
    Unavailable(String),

    /// The client, or the release itself, rejected the download (e.g. an
    /// invalid NZB or torrent file).
    #[error("download rejected: {0}")]
    Rejected(String),

    /// The `.nzb` / `.torrent` could not be fetched from the indexer
    /// (upstream `ReleaseDownloadException`); core records an indexer
    /// failure.
    #[error("release download failed: {0}")]
    ReleaseDownload(String),

    /// The indexer answered `429 Too Many Requests` while fetching the
    /// release (upstream `ReleaseDownloadException` wrapping a
    /// `TooManyRequestsException`); core backs the indexer off.
    #[error("release download failed: {message}")]
    ReleaseRateLimited {
        message: String,
        /// The `Retry-After` delay, when the indexer sent one.
        retry_after: Option<Duration>,
    },

    /// The release no longer exists on the indexer (HTTP 404 / 410;
    /// upstream `ReleaseUnavailableException`).
    #[error("release unavailable: {0}")]
    ReleaseUnavailable(String),

    /// The release was refused before reaching the client, e.g. its info
    /// hash is blocklisted (upstream `ReleaseBlockedException`).
    #[error("release blocked: {0}")]
    ReleaseBlocked(String),

    /// The operation is not supported by this client or configuration
    /// (upstream `NotSupportedException`).
    #[error("not supported: {0}")]
    NotSupported(String),

    /// The client's response could not be parsed.
    #[error("failed to parse download client response: {0}")]
    Parse(String),

    /// Filesystem error (blackhole folders, file moves).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// `test()` found at least one (non-warning) validation failure. All
    /// failures, warnings included, are kept.
    #[error("{}", format_failures(.0))]
    Validation(Vec<ValidationFailure>),

    /// Any other failure.
    #[error("{0}")]
    Other(String),
}

impl DownloadClientError {
    /// The message as upstream's exception would carry it (`ex.Message`),
    /// without the error-kind prefix that `Display` adds, for messages shown
    /// to the user in test results.
    pub fn message(&self) -> String {
        match self {
            Self::Auth(m)
            | Self::Unavailable(m)
            | Self::Rejected(m)
            | Self::ReleaseDownload(m)
            | Self::ReleaseUnavailable(m)
            | Self::ReleaseBlocked(m)
            | Self::NotSupported(m)
            | Self::Other(m) => m.clone(),
            Self::ReleaseRateLimited { message, .. } => message.clone(),
            other => other.to_string(),
        }
    }
}

fn format_failures(failures: &[ValidationFailure]) -> String {
    failures
        .iter()
        .filter(|f| !f.is_warning)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}
