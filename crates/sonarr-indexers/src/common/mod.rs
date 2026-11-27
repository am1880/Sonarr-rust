//! Plumbing shared by every indexer implementation, ported from upstream
//! `NzbDrone.Core/Indexers`:
//!
//! - [`definition`]: the configured indexer (`IndexerDefinition`) and
//!   `IndexerBase.CleanupReleases`.
//! - [`request`]: `IndexerRequest`, `IndexerResponse`,
//!   `IndexerPageableRequestChain` and `IIndexerRequestGenerator`.
//! - [`download`]: fetching a release's `.nzb` / `.torrent` through the
//!   indexer (`GetDownloadRequest` and the download clients' fetch),
//!   redirect-to-magnet, rate-limit mapping and file validation.
//! - [`fetch`]: `HttpIndexerBase` (rate-limited execution, the paged fetch
//!   loop with RSS-sync early stop, `TestConnection`) and the HTTP error
//!   mapping of upstream's `HttpClient`.
//! - [`validation`]: FluentValidation's `ValidationFailure` /
//!   `ValidationResult` and the URL rules indexers use.
//! - [`seed`]: `SeedCriteriaSettings` and `IndexerDefaults.MINIMUM_SEEDERS`.
//! - [`rss`]: `RssParser`, `TorrentRssParser` and `EzrssTorrentRssParser` as
//!   one configurable parser, plus the item helpers the Newznab and Torznab
//!   parsers build on.
//! - [`xml`]: a namespace-aware XML tree with the `XElement` lookups upstream
//!   uses, plus `XmlCleaner`.
//! - [`dates`]: `XElementExtensions.ParseDate` and the Newtonsoft-style JSON
//!   date conversions.
//! - [`url`]: `HttpUri` URL combination and `Uri.EscapeDataString`.
//! - [`redact`]: credential redaction for log messages
//!   (`CleanseLogMessage`).
//! - [`json`]: lenient (Newtonsoft-like) JSON value conversions and the
//!   `null`-as-default settings deserialiser.

pub mod dates;
pub mod definition;
pub mod download;
mod entities;
pub mod fetch;
pub mod json;
pub mod redact;
pub mod request;
pub mod rss;
pub mod seed;
mod size;
pub mod url;
pub mod validation;
pub mod xml;

use std::time::Duration;

pub use dates::parse_date;
pub use definition::IndexerDefinition;
pub use download::{DownloadRetry, ReleaseDownload, ACCEPT_TORRENT};
pub use entities::html_decode;
pub use fetch::{
    execute, HttpIndexerBase, RateLimitService, DEFAULT_RATE_LIMIT, MAX_NUM_RESULTS_PER_QUERY,
};
pub use json::null_as_default;
pub use redact::redact;
pub use request::{
    HttpMethod, IndexerRequest, IndexerResponse, PageableRequest, PageableRequestChain,
    RequestChain, RequestGenerator, ACCEPT_JSON, ACCEPT_RSS,
};
pub use rss::{
    RssEnclosure, RssParser, RssParserKind, MAGNET_ENCLOSURE_MIME_TYPE, NZB_ENCLOSURE_MIME_TYPE,
    TORRENT_ENCLOSURE_MIME_TYPE,
};
pub use seed::{SeedCriteriaSettings, MINIMUM_SEEDERS};
pub use size::parse_size;
pub use url::{combine_url, escape_data_string};
pub use validation::{is_valid, ValidationFailure, ValidationResult};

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
