use std::time::Duration;

/// Errors returned by indexers.
#[derive(Debug, thiserror::Error)]
pub enum IndexerError {
    /// Transport-level HTTP failure.
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// The indexer answered with an unexpected HTTP status.
    #[error("unexpected http status {status}: {message}")]
    HttpStatus { status: u16, message: String },

    /// The response could not be parsed.
    #[error("failed to parse indexer response: {0}")]
    Parse(String),

    /// Invalid API key or credentials.
    #[error("authentication failed: {0}")]
    Auth(String),

    /// The indexer's request/grab limit was reached.
    #[error("request limit reached")]
    RequestLimitReached {
        /// How long to back off, when the indexer said so.
        retry_after: Option<Duration>,
    },

    /// The indexer does not support this operation or search type.
    #[error("unsupported: {0}")]
    Unsupported(String),

    /// Any other failure (e.g. an indexer-reported API error).
    #[error("{0}")]
    Other(String),
}
