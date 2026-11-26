/// Errors returned by download clients (upstream `DownloadClientException`,
/// `DownloadClientAuthenticationException`,
/// `DownloadClientUnavailableException`, `ReleaseDownloadException`, ...).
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

    /// The client's response could not be parsed.
    #[error("failed to parse download client response: {0}")]
    Parse(String),

    /// Filesystem error (blackhole folders, file moves).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// Any other failure.
    #[error("{0}")]
    Other(String),
}
