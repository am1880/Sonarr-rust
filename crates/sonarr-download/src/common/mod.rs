//! Shared helpers for download client implementations: the HTTP client
//! builder and torrent magnet / info-hash utilities ([`torrent`]).

pub mod torrent;

use std::time::Duration;

/// The `User-Agent` sent to download clients, `Sonarr/<version>`.
pub fn user_agent() -> String {
    format!("Sonarr/{}", env!("CARGO_PKG_VERSION"))
}

/// A `reqwest::ClientBuilder` preconfigured for download-client requests:
/// Sonarr user agent, gzip, cookie store (several clients use session
/// cookies) and a 100s timeout. Callers may adjust it before `build()`.
pub fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .gzip(true)
        .cookie_store(true)
        .timeout(Duration::from_secs(100))
}

/// Builds the default download-client HTTP client.
pub fn http_client() -> Result<reqwest::Client, reqwest::Error> {
    client_builder().build()
}
