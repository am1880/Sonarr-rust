//! Indexer integrations (Newznab, Torznab, RSS and private trackers), ported
//! from upstream `NzbDrone.Core/Indexers`.
//!
//! This crate is a leaf: it defines its own [`ReleaseInfo`] and
//! [`SearchCriteria`] types; `sonarr-core` maps domain types into them.
//!
//! Shared definitions live in the crate root files (`release.rs`,
//! `search.rs`, `error.rs`) and in [`common`]. Each provider module is owned
//! by one implementer and exposes a type implementing [`Indexer`].

pub mod common;
mod error;
mod release;
mod search;

pub mod broadcasthenet;
pub mod fanzub;
pub mod filelist;
pub mod hdbits;
pub mod iptorrents;
pub mod newznab;
pub mod nyaa;
pub mod rss_util;
pub mod torrent_rss;
pub mod torrentleech;
pub mod torznab;

pub use error::IndexerError;
pub use release::{DownloadProtocol, IndexerFlags, ReleaseInfo};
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
/// Implementations are configured at construction (base URL, API key,
/// categories, ...) and should fill [`ReleaseInfo::indexer`],
/// [`ReleaseInfo::indexer_id`] and [`ReleaseInfo::download_protocol`] on
/// every release they return.
#[async_trait]
pub trait Indexer: Send + Sync {
    /// Implementation name, as upstream's provider name (e.g. `"Newznab"`).
    fn name(&self) -> &str;

    /// The protocol of the releases this indexer returns.
    fn protocol(&self) -> DownloadProtocol;

    /// Whether [`Indexer::fetch_recent`] is supported.
    fn supports_rss(&self) -> bool;

    /// Whether [`Indexer::search`] is supported.
    fn supports_search(&self) -> bool;

    /// Fetches the recent-releases (RSS) feed.
    async fn fetch_recent(&self) -> Result<Vec<ReleaseInfo>, IndexerError>;

    /// Runs a search. Returns [`IndexerError::Unsupported`] when the indexer
    /// cannot handle this kind of search.
    async fn search(&self, criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError>;

    /// Checks connectivity and credentials (upstream `Test`).
    async fn test(&self) -> Result<(), IndexerError>;
}
