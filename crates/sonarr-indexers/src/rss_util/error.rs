use std::time::Duration;

use crate::IndexerError;

/// Errors raised while fetching or parsing an RSS feed. Mirrors upstream's
/// exception types (`HttpException`, `TooManyRequestsException`,
/// `IndexerException`, `UnsupportedFeedException`, `XmlException`) so
/// callers can tell them apart; converts into [`IndexerError`].
#[derive(Debug, thiserror::Error)]
pub enum RssError {
    /// Transport-level HTTP failure (the URL is stripped from the error).
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// The request URL could not be used.
    #[error("invalid request url: {0}")]
    InvalidUrl(String),

    /// The server answered with an HTTP error status (upstream
    /// `HttpException`).
    #[error("{message}")]
    HttpStatus { status: u16, message: String },

    /// HTTP 429 (upstream `TooManyRequestsException`).
    #[error("too many requests")]
    TooManyRequests { retry_after: Option<Duration> },

    /// The indexer answered with something unusable (upstream
    /// `IndexerException`), e.g. an HTML page or an unexpected status.
    #[error("{0}")]
    Indexer(String),

    /// The feed cannot be handled (upstream `UnsupportedFeedException`).
    #[error("{0}")]
    UnsupportedFeed(String),

    /// The response is not well-formed XML.
    #[error("invalid xml: {0}")]
    Xml(String),
}

impl RssError {
    /// True for 5xx responses (upstream `HasHttpServerError`).
    pub fn is_server_error(&self) -> bool {
        matches!(self, RssError::HttpStatus { status, .. } if *status >= 500)
    }
}

impl From<RssError> for IndexerError {
    fn from(value: RssError) -> Self {
        match value {
            RssError::Http(e) => IndexerError::Http(e),
            RssError::InvalidUrl(m) => IndexerError::Other(format!("invalid request url: {m}")),
            RssError::HttpStatus { status, message } => {
                IndexerError::HttpStatus { status, message }
            }
            RssError::TooManyRequests { retry_after } => {
                IndexerError::RequestLimitReached { retry_after }
            }
            RssError::Indexer(m) => IndexerError::Other(m),
            RssError::UnsupportedFeed(m) => IndexerError::Parse(m),
            RssError::Xml(m) => IndexerError::Parse(m),
        }
    }
}
