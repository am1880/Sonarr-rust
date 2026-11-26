//! Shared HTTP helpers for indexer implementations.

use std::time::Duration;

/// The `User-Agent` sent to indexers, `Sonarr/<version>` as upstream.
pub fn user_agent() -> String {
    format!("Sonarr/{}", env!("CARGO_PKG_VERSION"))
}

/// A `reqwest::ClientBuilder` preconfigured for indexer requests: Sonarr
/// user agent, gzip, cookie store and a 100s timeout (upstream's default
/// HTTP timeout). Callers may adjust it further before `build()`.
pub fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .gzip(true)
        .cookie_store(true)
        .timeout(Duration::from_secs(100))
}

/// Builds the default indexer HTTP client.
pub fn http_client() -> Result<reqwest::Client, reqwest::Error> {
    client_builder().build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_client() {
        assert!(user_agent().starts_with("Sonarr/"));
        assert!(http_client().is_ok());
    }
}
