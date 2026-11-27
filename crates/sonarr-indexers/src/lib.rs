//! Indexer integrations (Newznab, Torznab, RSS and private trackers), ported
//! from upstream `NzbDrone.Core/Indexers`.
//!
//! This crate is a leaf: it defines its own [`ReleaseInfo`] and
//! [`SearchCriteria`] types; `sonarr-core` maps domain types into them.
//!
//! - [`common`]: the plumbing every provider shares (definition, requests,
//!   the rate-limited paged fetch loop, validation, seed criteria, RSS/XML
//!   parsing, dates, URL helpers, credential redaction).
//! - [`registry`]: construction by upstream implementation name
//!   ([`create_indexer`]), the implementation catalogue
//!   ([`implementations`]) and default definitions.
//! - [`schema`]: settings field schemas as upstream's `SchemaBuilder` builds
//!   them from `[FieldDefinition]` attributes ([`settings_schema`]).
//! - One module per provider, each exposing a type implementing
//!   [`Indexer`].

pub mod common;
mod error;
pub mod registry;
mod release;
pub mod schema;
mod search;

pub mod broadcasthenet;
pub mod fanzub;
pub mod filelist;
pub mod hdbits;
pub mod iptorrents;
pub mod newznab;
pub mod nyaa;
pub mod torrent_rss;
pub mod torrentleech;
pub mod torznab;

use std::time::Duration;

pub use common::{
    HttpIndexerBase, IndexerDefinition, IndexerRequest, IndexerResponse, ReleaseDownload,
    RequestChain, RequestGenerator, ValidationFailure, ValidationResult,
};
pub use error::IndexerError;
pub use registry::{
    create_indexer, default_definition, default_settings, implementation, implementations, presets,
    ImplementationInfo, PresetDefinition, SharedState,
};
pub use release::{DownloadProtocol, IndexerFlags, ReleaseInfo};
pub use schema::{
    settings_fields, settings_schema, FieldSchema, FieldType, PrivacyLevel, SelectOption,
};
pub use search::{
    clean_scene_title, AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria,
    DailyEpisodeSearchCriteria, DailySeasonSearchCriteria, SearchCriteria, SearchCriteriaBase,
    SearchEpisodeInfo, SearchMode, SeasonSearchCriteria, SeriesSearchInfo, SeriesType,
    SingleEpisodeSearchCriteria, SpecialEpisodeSearchCriteria,
};

use async_trait::async_trait;

/// An indexer (upstream `IIndexer`): fetches the recent-releases feed and
/// answers searches.
///
/// Implementations are configured at construction (definition, settings,
/// HTTP client) and fill [`ReleaseInfo::indexer`],
/// [`ReleaseInfo::indexer_id`], [`ReleaseInfo::indexer_priority`] and
/// [`ReleaseInfo::download_protocol`] on every release they return.
///
/// Errors are returned rather than recorded: the caller records indexer
/// failures and backs off (see the crate README).
#[async_trait]
pub trait Indexer: Send + Sync {
    /// Upstream `IIndexer.Name`, the implementation's display name (e.g.
    /// `"Torrent RSS Feed"`).
    fn name(&self) -> &str;

    /// Implementation name, as stored in upstream's
    /// `Indexers.Implementation` column (e.g. `"TorrentRssIndexer"`).
    fn implementation(&self) -> &'static str;

    /// The configured indexer this instance serves.
    fn definition(&self) -> &IndexerDefinition;

    /// The protocol of the releases this indexer returns.
    fn protocol(&self) -> DownloadProtocol;

    /// Whether [`Indexer::fetch_recent`] is supported.
    fn supports_rss(&self) -> bool;

    /// Whether [`Indexer::search`] is supported.
    fn supports_search(&self) -> bool;

    /// Fetches the recent-releases (RSS) feed. Paging stops at the release
    /// recorded by the previous sync ([`Indexer::last_rss_sync_release`]),
    /// which is then updated to the newest release fetched.
    async fn fetch_recent(&self) -> Result<Vec<ReleaseInfo>, IndexerError>;

    /// Runs a search. Indexers without search support return
    /// [`IndexerError::Unsupported`]; criteria an indexer cannot serve
    /// produce no requests and an empty result, as upstream.
    async fn search(&self, criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError>;

    /// Validates the settings (upstream `IProviderConfig.Validate`). Warnings
    /// do not make the result invalid.
    fn validate(&self) -> ValidationResult;

    /// Checks connectivity, credentials and capabilities (upstream `Test`).
    /// `Ok` carries the warnings of a passing test (e.g. Torznab's Jackett
    /// "all" endpoint warning); the first error fails it. Use
    /// [`IndexerError::to_validation_failure`] to report an error the way
    /// upstream does.
    async fn test(&self) -> Result<Vec<ValidationFailure>, IndexerError>;

    /// The newest release seen by the last RSS sync (upstream
    /// `IndexerStatus.LastRssSyncReleaseInfo`), for the caller to persist.
    fn last_rss_sync_release(&self) -> Option<ReleaseInfo>;

    /// Restores the RSS-sync position, e.g. from the indexer status table.
    fn set_last_rss_sync_release(&self, release: Option<ReleaseInfo>);

    /// Minimum time between requests to this indexer (upstream
    /// `HttpIndexerBase.RateLimit`: 2s, 5s for BroadcasTheNet). Zero
    /// disables rate limiting.
    fn set_rate_limit(&self, interval: Duration);

    /// The shared HTTP plumbing, for the default [`Indexer::download`].
    /// Every provider in this crate has one.
    fn http_base(&self) -> Option<&common::HttpIndexerBase> {
        None
    }

    /// Upstream `IIndexer.GetDownloadRequest(link)`: the request that
    /// fetches a release's `.nzb` / `.torrent`. The default is a plain GET
    /// of the link (upstream `HttpIndexerBase`); providers whose downloads
    /// need more (Torrent RSS cookies) override it.
    fn download_request(&self, link: &str) -> IndexerRequest {
        IndexerRequest::get(link)
    }

    /// Fetches a release's `.nzb` / `.torrent` the way upstream's download
    /// clients do with the indexer's download request: see
    /// [`common::download`] (redirects, magnet links, 404 / 429 mapping,
    /// file validation). Core passes [`ReleaseDownload::File`] to the
    /// download client as `RemoteRelease::file_content`, and a
    /// [`ReleaseDownload::Magnet`] as the magnet link.
    async fn download(&self, link: &str) -> Result<ReleaseDownload, IndexerError> {
        match self.http_base() {
            Some(base) => base.download(&self.download_request(link)).await,
            None => Err(IndexerError::Unsupported(format!(
                "{} cannot download releases",
                self.name()
            ))),
        }
    }
}

/// Implements the [`Indexer`] methods that delegate to a provider's
/// [`common::HttpIndexerBase`] field.
macro_rules! delegate_to_base {
    ($($base:ident).+) => {
        fn definition(&self) -> &$crate::IndexerDefinition {
            self.$($base).+.definition()
        }

        fn last_rss_sync_release(&self) -> Option<$crate::ReleaseInfo> {
            self.$($base).+.last_rss_sync_release()
        }

        fn set_last_rss_sync_release(&self, release: Option<$crate::ReleaseInfo>) {
            self.$($base).+.set_last_rss_sync_release(release)
        }

        fn set_rate_limit(&self, interval: std::time::Duration) {
            self.$($base).+.set_rate_limit(interval)
        }

        fn http_base(&self) -> Option<&$crate::common::HttpIndexerBase> {
            Some(&self.$($base).+)
        }
    };
}
pub(crate) use delegate_to_base;
