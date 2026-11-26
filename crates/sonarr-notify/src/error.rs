/// Errors returned by notifications.
#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    /// Transport-level HTTP failure.
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// The service answered with an unexpected HTTP status.
    #[error("unexpected http status {status}: {message}")]
    HttpStatus { status: u16, message: String },

    /// Invalid credentials, token or API key.
    #[error("authentication failed: {0}")]
    Auth(String),

    /// The connection's settings are invalid.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// Filesystem or process error (custom scripts).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// Any other failure.
    #[error("{0}")]
    Other(String),
}
