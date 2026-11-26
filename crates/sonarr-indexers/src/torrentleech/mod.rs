//! TorrentLeech private tracker (RSS only), ported from upstream
//! `NzbDrone.Core/Indexers/Torrentleech`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::validation::{validate_not_empty, validate_root_url};
use crate::common::{
    null_as_default, HttpIndexerBase, IndexerRequest, IndexerResponse, RequestChain,
    RequestGenerator, RssParser, SeedCriteriaSettings, ValidationFailure, ValidationResult,
    MINIMUM_SEEDERS,
};
use crate::{
    delegate_to_base, DownloadProtocol, Indexer, IndexerDefinition, IndexerError, ReleaseInfo,
    SearchCriteria,
};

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
        validate_not_empty("ApiKey", &self.api_key, &mut result);
        result.extend_nested("SeedCriteria", self.seed_criteria.validate());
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
    base: HttpIndexerBase,
    settings: TorrentleechSettings,
}

impl Torrentleech {
    pub const IMPLEMENTATION: &'static str = "Torrentleech";
    pub const DISPLAY_NAME: &'static str = "TorrentLeech";

    pub fn new(
        definition: IndexerDefinition,
        settings: TorrentleechSettings,
        client: reqwest::Client,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Torrent),
            settings,
        )
    }

    pub fn from_base(base: HttpIndexerBase, settings: TorrentleechSettings) -> Self {
        Self { base, settings }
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

    async fn fetch_recent(&self) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let parser = Self::parser();
        let parse = |r: &IndexerResponse| parser.parse_response(r);
        self.base
            .fetch_releases(&self.request_generator().recent_requests(), 0, true, &parse)
            .await
    }

    async fn search(&self, _criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        Err(IndexerError::Unsupported(
            "TorrentLeech does not support searching".into(),
        ))
    }

    fn validate(&self) -> ValidationResult {
        self.settings.validate()
    }

    async fn test(&self) -> Result<Vec<ValidationFailure>, IndexerError> {
        let parser = Self::parser();
        let parse = |r: &IndexerResponse| parser.parse_response(r);
        self.base
            .test_connection(&self.request_generator().recent_requests(), &parse)
            .await?;
        Ok(Vec::new())
    }
}
