//! IPTorrents private tracker (RSS only), ported from upstream
//! `NzbDrone.Core/Indexers/IPTorrents`.

use std::sync::LazyLock;

use async_trait::async_trait;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::common::validation::validate_root_url;
use crate::common::{
    null_as_default, HttpIndexerBase, IndexerRequest, IndexerResponse, RequestChain,
    RequestGenerator, RssParser, SeedCriteriaSettings, ValidationFailure, ValidationResult,
    MINIMUM_SEEDERS,
};
use crate::{
    delegate_to_base, DownloadProtocol, Indexer, IndexerDefinition, IndexerError, ReleaseInfo,
    SearchCriteria,
};

/// Upstream `IPTorrentsSettings` (stored JSON uses these camelCase names).
/// `base_url` is the full feed URL including the user's passkey.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IPTorrentsSettings {
    #[serde(deserialize_with = "null_as_default")]
    pub base_url: String,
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

impl Default for IPTorrentsSettings {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            minimum_seeders: MINIMUM_SEEDERS,
            seed_criteria: SeedCriteriaSettings::default(),
            reject_blocklisted_torrent_hashes_while_grabbing: false,
            reject_torrent_files_with_blocked_extensions_while_grabbing: false,
            multi_languages: Vec::new(),
            fail_downloads: Vec::new(),
        }
    }
}

static FEED_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:/|t\.)rss\?.+$").unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static DIRECT_DOWNLOAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:/|t\.)rss\?.+;download(?:;|$)")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

impl IPTorrentsSettings {
    /// Upstream `IPTorrentsSettingsValidator`.
    pub fn validate(&self) -> ValidationResult {
        let mut result = ValidationResult::default();
        validate_root_url("BaseUrl", &self.base_url, &mut result);

        if !FEED_URL.is_match(&self.base_url) {
            result.push(ValidationFailure::error(
                "BaseUrl",
                "'Base Url' is not in the correct format.",
            ));
        } else if !self.base_url.trim().is_empty() && !DIRECT_DOWNLOAD.is_match(&self.base_url) {
            result.push(ValidationFailure::error(
                "BaseUrl",
                "Use Direct Download Url (;download)",
            ));
        }

        result.extend_nested("SeedCriteria", self.seed_criteria.validate());
        result
    }
}

/// Upstream `IPTorrentsRequestGenerator`: the feed URL as configured.
#[derive(Debug, Clone)]
pub struct IPTorrentsRequestGenerator {
    pub settings: IPTorrentsSettings,
}

impl RequestGenerator for IPTorrentsRequestGenerator {
    fn recent_requests(&self) -> RequestChain {
        let mut chain = RequestChain::new();
        chain.add(vec![IndexerRequest::rss(self.settings.base_url.clone())]);
        chain
    }

    fn search_requests(&self, _criteria: &SearchCriteria) -> RequestChain {
        RequestChain::new()
    }
}

/// Upstream `IPTorrents` indexer ("IP Torrents").
pub struct IPTorrents {
    base: HttpIndexerBase,
    settings: IPTorrentsSettings,
}

impl IPTorrents {
    pub const IMPLEMENTATION: &'static str = "IPTorrents";
    pub const DISPLAY_NAME: &'static str = "IP Torrents";

    pub fn new(
        definition: IndexerDefinition,
        settings: IPTorrentsSettings,
        client: reqwest::Client,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Torrent),
            settings,
        )
    }

    pub fn from_base(base: HttpIndexerBase, settings: IPTorrentsSettings) -> Self {
        Self { base, settings }
    }

    pub fn settings(&self) -> &IPTorrentsSettings {
        &self.settings
    }

    pub fn request_generator(&self) -> IPTorrentsRequestGenerator {
        IPTorrentsRequestGenerator {
            settings: self.settings.clone(),
        }
    }

    /// Upstream `GetParser`.
    pub fn parser() -> RssParser {
        RssParser {
            parse_size_in_description: true,
            ..RssParser::torrent()
        }
    }
}

#[async_trait]
impl Indexer for IPTorrents {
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
            "IPTorrents does not support searching".into(),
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
