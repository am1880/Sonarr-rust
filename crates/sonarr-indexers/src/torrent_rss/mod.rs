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

use crate::common::fetch::map_test_error;
use crate::common::validation::validate_root_url;
use crate::common::{
    null_as_default, HttpIndexerBase, IndexerRequest, IndexerResponse, RequestChain,
    RequestGenerator, SeedCriteriaSettings, ValidationFailure, ValidationResult, MINIMUM_SEEDERS,
};
use crate::{
    delegate_to_base, DownloadProtocol, Indexer, IndexerDefinition, IndexerError, ReleaseInfo,
    SearchCriteria,
};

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
        result.extend_nested("SeedCriteria", self.seed_criteria.validate());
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

/// Whether `a` and `b` are URLs on the same host and port.
fn same_host(a: &str, b: &str) -> bool {
    match (url::Url::parse(a.trim()), url::Url::parse(b.trim())) {
        (Ok(a), Ok(b)) => {
            a.host_str().is_some()
                && a.host_str() == b.host_str()
                && a.port_or_known_default() == b.port_or_known_default()
        }
        _ => false,
    }
}

/// Upstream `TorrentRssIndexer` ("Torrent RSS Feed").
pub struct TorrentRssIndexer {
    base: HttpIndexerBase,
    settings: TorrentRssIndexerSettings,
    factory: Arc<TorrentRssParserFactory>,
}

impl TorrentRssIndexer {
    /// Upstream implementation name.
    pub const IMPLEMENTATION: &'static str = "TorrentRssIndexer";
    /// Upstream display name.
    pub const DISPLAY_NAME: &'static str = "Torrent RSS Feed";

    /// `factory` may be shared between indexers so detection results are
    /// cached across them.
    pub fn new(
        definition: IndexerDefinition,
        settings: TorrentRssIndexerSettings,
        client: reqwest::Client,
        factory: Arc<TorrentRssParserFactory>,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Torrent),
            settings,
            factory,
        )
    }

    /// Uses a private parser factory detecting with `client`.
    pub fn with_default_factory(
        definition: IndexerDefinition,
        settings: TorrentRssIndexerSettings,
        client: reqwest::Client,
    ) -> Self {
        let factory = Arc::new(TorrentRssParserFactory::with_client(client.clone()));
        Self::new(definition, settings, client, factory)
    }

    pub fn from_base(
        base: HttpIndexerBase,
        settings: TorrentRssIndexerSettings,
        factory: Arc<TorrentRssParserFactory>,
    ) -> Self {
        Self {
            base,
            settings,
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
    delegate_to_base!(base);

    fn name(&self) -> &str {
        Self::DISPLAY_NAME
    }

    fn implementation(&self) -> &'static str {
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

    /// Upstream sends the feed's `Cookie` setting with feed requests only;
    /// feeds whose `.torrent` links need the same session cookie are common
    /// (private trackers without an API), so it is sent with downloads from
    /// the feed's host too.
    fn download_request(&self, link: &str) -> IndexerRequest {
        let request = IndexerRequest::get(link);
        let cookie = self.settings.cookie.as_deref().unwrap_or("").trim();
        if cookie.is_empty() || !same_host(link, &self.settings.base_url) {
            return request;
        }
        request.with_cookie_string(cookie)
    }

    async fn fetch_recent(&self) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let parser = self.factory.get_parser(&self.settings).await?;
        let parse = |r: &IndexerResponse| parser.parse_response(r);
        self.base
            .fetch_releases(&self.request_generator().recent_requests(), 0, true, &parse)
            .await
    }

    async fn search(&self, _criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        Err(IndexerError::Unsupported(
            "Torrent RSS feeds do not support searching".into(),
        ))
    }

    fn validate(&self) -> ValidationResult {
        self.settings.validate()
    }

    async fn test(&self) -> Result<Vec<ValidationFailure>, IndexerError> {
        let parser = self
            .factory
            .get_parser(&self.settings)
            .await
            .map_err(map_test_error)?;
        let parse = |r: &IndexerResponse| parser.parse_response(r);
        self.base
            .test_connection(&self.request_generator().recent_requests(), &parse)
            .await?;
        Ok(Vec::new())
    }
}
