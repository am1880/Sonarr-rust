use std::time::Duration;

use crate::common::ValidationFailure;

/// Errors returned by indexers. They mirror upstream's exception types
/// (`HttpException`, `TooManyRequestsException` /
/// `RequestLimitReachedException`, `ApiKeyException`,
/// `UnsupportedFeedException`, `IndexerException`, `XmlException`).
#[derive(Debug, thiserror::Error)]
pub enum IndexerError {
    /// Transport-level HTTP failure (the URL is stripped from the error).
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// The indexer answered with an unexpected HTTP status (upstream
    /// `HttpException`). The message never contains credentials.
    #[error("unexpected http status {status}: {message}")]
    HttpStatus { status: u16, message: String },

    /// The response could not be parsed (e.g. malformed XML or JSON).
    #[error("failed to parse indexer response: {0}")]
    Parse(String),

    /// Invalid API key or credentials (upstream `ApiKeyException`).
    #[error("authentication failed: {0}")]
    Auth(String),

    /// The indexer's request/grab limit was reached (upstream
    /// `RequestLimitReachedException` / HTTP 429).
    #[error("request limit reached")]
    RequestLimitReached {
        /// How long to back off, when the indexer said so (upstream backs
        /// off one hour otherwise).
        retry_after: Option<Duration>,
    },

    /// The feed cannot be handled (upstream `UnsupportedFeedException`),
    /// e.g. items without a publish date.
    #[error("{0}")]
    UnsupportedFeed(String),

    /// The indexer does not support this operation or search type.
    #[error("unsupported: {0}")]
    Unsupported(String),

    /// The release file no longer exists (HTTP 404 / 410 when downloading
    /// it; upstream `ReleaseUnavailableException`).
    #[error("{0}")]
    ReleaseUnavailable(String),

    /// The downloaded file is not a valid torrent / NZB (upstream's
    /// "Invalid torrent file" / `InvalidNzbException` "Invalid NZB: ...").
    #[error("{0}")]
    InvalidRelease(String),

    /// Any other failure (upstream `IndexerException`, e.g. an
    /// indexer-reported API error).
    #[error("{0}")]
    Other(String),
}

impl IndexerError {
    /// The settings validation failure upstream's `Test` reports for this
    /// error: credential problems are attached to `ApiKey`, everything else
    /// to the whole settings object.
    pub fn to_validation_failure(&self) -> ValidationFailure {
        match self {
            // Upstream `ApiKeyException` -> `ApiKey`; HTTP 401/403 are
            // reported on the whole settings object.
            IndexerError::Auth(message) if !message.starts_with("Unable to connect") => {
                ValidationFailure::error("ApiKey", message.clone())
            }
            IndexerError::Auth(message) => ValidationFailure::error("", message.clone()),
            IndexerError::RequestLimitReached { .. } => ValidationFailure::error(
                "",
                format!("Request limit reached: {self}"),
            ),
            IndexerError::Http(e) if e.is_timeout() => ValidationFailure::error(
                "",
                format!("Unable to connect to indexer, possibly due to a timeout. Try again or check your network settings. {e}."),
            ),
            IndexerError::Http(e) => ValidationFailure::error(
                "",
                format!("Unable to connect to indexer, please check your DNS settings and ensure that IPv6 is working or disabled. {e}."),
            ),
            IndexerError::HttpStatus { message, .. } => ValidationFailure::error("", message.clone()),
            other => ValidationFailure::error("", other.to_string()),
        }
    }

    /// True for 5xx responses (upstream `HasHttpServerError`).
    pub fn is_server_error(&self) -> bool {
        matches!(self, IndexerError::HttpStatus { status, .. } if *status >= 500)
    }
}
