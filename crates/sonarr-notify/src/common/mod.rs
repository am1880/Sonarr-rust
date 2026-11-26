//! Shared helpers for notification implementations.

use std::time::Duration;

/// The `User-Agent` sent by notifications, `Sonarr/<version>`.
pub fn user_agent() -> String {
    format!("Sonarr/{}", env!("CARGO_PKG_VERSION"))
}

/// A `reqwest::ClientBuilder` preconfigured for notification requests:
/// Sonarr user agent, gzip and a 100s timeout. Callers may adjust it before
/// `build()`.
pub fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .gzip(true)
        .timeout(Duration::from_secs(100))
}

/// Builds the default notification HTTP client.
pub fn http_client() -> Result<reqwest::Client, reqwest::Error> {
    client_builder().build()
}
