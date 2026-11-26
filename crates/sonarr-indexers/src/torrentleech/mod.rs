//! TorrentLeech private tracker (RSS only), ported from upstream
//! `NzbDrone.Core/Indexers/Torrentleech`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::rss_util::settings::{
    null_as_default, validate_root_url, ValidationFailure, MINIMUM_SEEDERS,
};
use crate::rss_util::{
    IndexerContext, IndexerRequest, RequestChain, RequestGenerator, RssIndexerCore, RssParser,
    SeedCriteriaSettings, ValidationResult,
};
use crate::{DownloadProtocol, Indexer, IndexerError, ReleaseInfo, SearchCriteria};

/// Upstream `TorrentleechSettings` (stored JSON uses these camelCase
/// names).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TorrentleechSettings {
    #[serde(deserialize_with = "null_as_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_as_default")]
    pub api_key: String,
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

impl std::fmt::Debug for TorrentleechSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TorrentleechSettings")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .field("minimum_seeders", &self.minimum_seeders)
            .field("seed_criteria", &self.seed_criteria)
            .finish_non_exhaustive()
    }
}

impl Default for TorrentleechSettings {
    fn default() -> Self {
        Self {
            base_url: "http://rss.torrentleech.org".into(),
            api_key: String::new(),
            minimum_seeders: MINIMUM_SEEDERS,
            seed_criteria: SeedCriteriaSettings::default(),
            reject_blocklisted_torrent_hashes_while_grabbing: false,
            reject_torrent_files_with_blocked_extensions_while_grabbing: false,
            multi_languages: Vec::new(),
            fail_downloads: Vec::new(),
        }
    }
}

impl TorrentleechSettings {
    /// Upstream `TorrentleechSettingsValidator`.
    pub fn validate(&self) -> ValidationResult {
        let mut result = ValidationResult::default();
        validate_root_url("BaseUrl", &self.base_url, &mut result);
        if self.api_key.trim().is_empty() {
            result.push(ValidationFailure::error(
                "ApiKey",
                "'Api Key' must not be empty.",
            ));
        }
        result.extend(self.seed_criteria.validate());
        result
    }
}

/// Upstream `TorrentleechRequestGenerator`: `{BaseUrl}/{ApiKey}`.
#[derive(Debug, Clone)]
pub struct TorrentleechRequestGenerator {
    pub settings: TorrentleechSettings,
}

impl RequestGenerator for TorrentleechRequestGenerator {
    fn recent_requests(&self) -> RequestChain {
        let url = format!(
            "{}/{}",
            self.settings.base_url.trim().trim_end_matches('/'),
            self.settings.api_key
        );
        let mut chain = RequestChain::new();
        chain.add(vec![IndexerRequest::rss(url)]);
        chain
    }

    fn search_requests(&self, _criteria: &SearchCriteria) -> RequestChain {
        RequestChain::new()
    }
}

/// Upstream `Torrentleech` indexer ("TorrentLeech").
pub struct Torrentleech {
    settings: TorrentleechSettings,
    core: RssIndexerCore,
}

impl Torrentleech {
    pub const IMPLEMENTATION: &'static str = "Torrentleech";
    pub const DISPLAY_NAME: &'static str = "TorrentLeech";

    pub fn new(
        settings: TorrentleechSettings,
        context: IndexerContext,
    ) -> Result<Self, IndexerError> {
        Ok(Self {
            settings,
            core: RssIndexerCore::new(context)?,
        })
    }

    pub fn with_core(settings: TorrentleechSettings, core: RssIndexerCore) -> Self {
        Self { settings, core }
    }

    pub fn settings(&self) -> &TorrentleechSettings {
        &self.settings
    }

    pub fn request_generator(&self) -> TorrentleechRequestGenerator {
        TorrentleechRequestGenerator {
            settings: self.settings.clone(),
        }
    }

    /// Upstream `GetParser`.
    pub fn parser() -> RssParser {
        RssParser {
            use_guid_info_url: true,
            parse_seeders_in_description: true,
            ..RssParser::torrent()
        }
    }
}

#[async_trait]
impl Indexer for Torrentleech {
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
        self.core
            .fetch(
                &self.request_generator().recent_requests(),
                &Self::parser(),
                self.protocol(),
            )
            .await
    }

    async fn search(&self, _criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        Err(IndexerError::Unsupported(
            "TorrentLeech does not support searching".into(),
        ))
    }

    async fn test(&self) -> Result<(), IndexerError> {
        self.core
            .test(&self.request_generator().recent_requests(), &Self::parser())
            .await
    }
}
