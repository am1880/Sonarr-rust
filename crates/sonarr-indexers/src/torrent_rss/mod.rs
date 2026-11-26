//! Generic torrent RSS feed indexer, ported from upstream
//! `NzbDrone.Core/Indexers/TorrentRss`: the feed format is detected on first
//! use ([`TorrentRssSettingsDetector`]) and cached per settings
//! ([`TorrentRssParserFactory`]).

mod detector;
mod factory;

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub use detector::{
    DetectTorrentRssSettings, TorrentRssIndexerParserSettings, TorrentRssSettingsDetector,
};
pub use factory::TorrentRssParserFactory;

use crate::rss_util::settings::{null_as_default, validate_root_url, MINIMUM_SEEDERS};
use crate::rss_util::{
    IndexerContext, IndexerRequest, RequestChain, RequestGenerator, RssIndexerCore,
    SeedCriteriaSettings, ValidationResult,
};
use crate::{DownloadProtocol, Indexer, IndexerError, ReleaseInfo, SearchCriteria};

/// Upstream `TorrentRssIndexerSettings` (stored JSON uses these camelCase
/// names).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TorrentRssIndexerSettings {
    #[serde(deserialize_with = "null_as_default")]
    pub base_url: String,
    pub cookie: Option<String>,
    #[serde(deserialize_with = "null_as_default")]
    pub allow_zero_size: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub minimum_seeders: i32,
    #[serde(deserialize_with = "null_as_default")]
    pub seed_criteria: SeedCriteriaSettings,
    #[serde(deserialize_with = "null_as_default")]
    pub reject_blocklisted_torrent_hashes_while_grabbing: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub reject_torrent_files_with_blocked_extensions_while_grabbing: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub multi_languages: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub fail_downloads: Vec<i32>,
}

impl Default for TorrentRssIndexerSettings {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            cookie: None,
            allow_zero_size: false,
            minimum_seeders: MINIMUM_SEEDERS,
            seed_criteria: SeedCriteriaSettings::default(),
            reject_blocklisted_torrent_hashes_while_grabbing: false,
            reject_torrent_files_with_blocked_extensions_while_grabbing: false,
            multi_languages: Vec::new(),
            fail_downloads: Vec::new(),
        }
    }
}

impl TorrentRssIndexerSettings {
    /// Upstream `TorrentRssIndexerSettingsValidator`.
    pub fn validate(&self) -> ValidationResult {
        let mut result = ValidationResult::default();
        validate_root_url("BaseUrl", &self.base_url, &mut result);
        result.extend(self.seed_criteria.validate());
        result
    }
}

/// Upstream `TorrentRssIndexerRequestGenerator`: the feed URL, with the
/// configured cookies. No searches.
#[derive(Debug, Clone)]
pub struct TorrentRssIndexerRequestGenerator {
    pub settings: TorrentRssIndexerSettings,
}

impl RequestGenerator for TorrentRssIndexerRequestGenerator {
    fn recent_requests(&self) -> RequestChain {
        let url = self.settings.base_url.trim().trim_end_matches('/');
        let mut request = IndexerRequest::rss(url);
        if let Some(cookie) = self.settings.cookie.as_deref() {
            if !cookie.trim().is_empty() {
                request = request.with_cookie_string(cookie);
            }
        }
        let mut chain = RequestChain::new();
        chain.add(vec![request]);
        chain
    }

    fn search_requests(&self, _criteria: &SearchCriteria) -> RequestChain {
        RequestChain::new()
    }
}

/// Upstream `TorrentRssIndexer` ("Torrent RSS Feed").
pub struct TorrentRssIndexer {
    settings: TorrentRssIndexerSettings,
    core: RssIndexerCore,
    factory: Arc<TorrentRssParserFactory>,
}

impl TorrentRssIndexer {
    /// Upstream implementation name.
    pub const IMPLEMENTATION: &'static str = "TorrentRssIndexer";
    /// Upstream display name.
    pub const DISPLAY_NAME: &'static str = "Torrent RSS Feed";

    /// Uses the default HTTP client and a private parser factory.
    pub fn new(
        settings: TorrentRssIndexerSettings,
        context: IndexerContext,
    ) -> Result<Self, IndexerError> {
        let core = RssIndexerCore::new(context)?;
        let detector = Arc::new(TorrentRssSettingsDetector::new(core.client.clone()));
        let factory = Arc::new(TorrentRssParserFactory::new(detector));
        Ok(Self {
            settings,
            core,
            factory,
        })
    }

    /// Uses the given client and a parser factory that may be shared between
    /// indexers (so detection results are cached across them).
    pub fn with_factory(
        settings: TorrentRssIndexerSettings,
        core: RssIndexerCore,
        factory: Arc<TorrentRssParserFactory>,
    ) -> Self {
        Self {
            settings,
            core,
            factory,
        }
    }

    pub fn settings(&self) -> &TorrentRssIndexerSettings {
        &self.settings
    }

    pub fn request_generator(&self) -> TorrentRssIndexerRequestGenerator {
        TorrentRssIndexerRequestGenerator {
            settings: self.settings.clone(),
        }
    }
}

#[async_trait]
impl Indexer for TorrentRssIndexer {
    fn name(&self) -> &str {
        Self::IMPLEMENTATION
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Torrent
    }

    fn supports_rss(&self) -> bool {
        true
    }

    fn supports_search(&self) -> bool {
        false
    }

    async fn fetch_recent(&self) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let parser = self.factory.get_parser(&self.settings).await?;
        self.core
            .fetch(
                &self.request_generator().recent_requests(),
                &parser,
                self.protocol(),
            )
            .await
    }

    async fn search(&self, _criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        Err(IndexerError::Unsupported(
            "Torrent RSS feeds do not support searching".into(),
        ))
    }

    async fn test(&self) -> Result<(), IndexerError> {
        let parser = self
            .factory
            .get_parser(&self.settings)
            .await
            .map_err(crate::rss_util::http::test_failure)?;
        self.core
            .test(&self.request_generator().recent_requests(), &parser)
            .await
    }
}
