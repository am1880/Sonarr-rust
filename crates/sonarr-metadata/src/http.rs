//! Shared HTTP client construction.

use std::time::Duration;

use crate::error::Result;

/// User agent sent to Sonarr's cloud services (upstream sends
/// `Sonarr/<version> (<os> <version>)`).
pub const USER_AGENT: &str = concat!("Sonarr/", env!("CARGO_PKG_VERSION"), " (rust)");

/// Upstream's `HttpClient` default request timeout.
const TIMEOUT: Duration = Duration::from_secs(100);

/// A `reqwest` client configured like upstream's (user agent, timeout,
/// redirects followed).
pub fn default_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(TIMEOUT)
        .build()?)
}
