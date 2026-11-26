//! Shared RSS machinery used by the RSS-based indexers, ported from upstream
//! `NzbDrone.Core/Indexers`:
//!
//! - [`RssParser`]: `RssParser.cs`, `TorrentRssParser.cs` and
//!   `EzrssTorrentRssParser.cs` as one configurable parser.
//! - [`parse_date`]: `XElementExtensions.ParseDate` (RFC 822 variants, ISO
//!   dates, unknown named time zones treated as UTC).
//! - [`parse_size`]: `RssParser.ParseSize` ("1.3 GB", "398.62 MiB", ...).
//! - [`xml`]: a small namespace-aware XML tree with the `XElement` lookups
//!   upstream uses, plus `XmlCleaner`.
//! - [`http`]: the RSS-sync parts of `HttpIndexerBase` (request chains,
//!   single-page fetch, HTTP error / 429 mapping, connection test).
//! - [`settings`]: `SeedCriteriaSettings` and validation helpers.

mod date;
mod entities;
mod error;
pub mod http;
mod parser;
pub mod settings;
mod size;
mod url;
pub mod xml;

pub use date::parse_date;
pub use entities::html_decode;
pub use error::RssError;
pub use http::{
    execute, fetch_page, fetch_releases, test_connection, IndexerContext, IndexerRequest,
    IndexerResponse, RequestChain, RequestGenerator, RssIndexerCore, ACCEPT_RSS,
};
pub use parser::{
    RssEnclosure, RssParser, RssParserKind, MAGNET_ENCLOSURE_MIME_TYPE, NZB_ENCLOSURE_MIME_TYPE,
    TORRENT_ENCLOSURE_MIME_TYPE,
};
pub use settings::{SeedCriteriaSettings, ValidationFailure, ValidationResult};
pub use size::parse_size;
pub use url::combine_url;
