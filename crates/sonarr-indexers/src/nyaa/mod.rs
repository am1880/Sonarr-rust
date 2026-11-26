//! Nyaa anime torrent indexer, ported from upstream
//! `NzbDrone.Core/Indexers/Nyaa`.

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

/// Upstream `NyaaSettings` (stored JSON uses these camelCase names).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NyaaSettings {
    #[serde(deserialize_with = "null_as_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_as_default")]
    pub anime_standard_format_search: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub additional_parameters: String,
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

impl Default for NyaaSettings {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            anime_standard_format_search: false,
            additional_parameters: "&cats=1_0&filter=1".into(),
            minimum_seeders: MINIMUM_SEEDERS,
            seed_criteria: SeedCriteriaSettings::default(),
            reject_blocklisted_torrent_hashes_while_grabbing: false,
            reject_torrent_files_with_blocked_extensions_while_grabbing: false,
            multi_languages: Vec::new(),
            fail_downloads: Vec::new(),
        }
    }
}

static ADDITIONAL_PARAMETERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)(&[a-z]+=[a-z0-9_]+)*")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

impl NyaaSettings {
    /// Upstream `NyaaSettingsValidator`.
    pub fn validate(&self) -> ValidationResult {
        let mut result = ValidationResult::default();
        validate_root_url("BaseUrl", &self.base_url, &mut result);
        // Upstream's (unanchored) pattern; kept for parity.
        if !ADDITIONAL_PARAMETERS.is_match(&self.additional_parameters) {
            result.push(ValidationFailure::error(
                "AdditionalParameters",
                "'Additional Parameters' is not in the correct format.",
            ));
        }
        result.extend_nested("SeedCriteria", self.seed_criteria.validate());
        result
    }
}

/// Upstream `NyaaRequestGenerator`.
#[derive(Debug, Clone)]
pub struct NyaaRequestGenerator {
    pub settings: NyaaSettings,
}

fn prepare_query(query: &str) -> String {
    query.replace(' ', "+")
}

impl NyaaRequestGenerator {
    fn paged_requests(&self, term: Option<&str>) -> Vec<IndexerRequest> {
        let mut url = format!(
            "{}/?page=rss{}",
            self.settings.base_url.trim_end_matches('/'),
            self.settings.additional_parameters
        );
        if let Some(term) = term {
            url.push_str("&term=");
            url.push_str(term);
        }
        vec![IndexerRequest::rss(url)]
    }
}

impl RequestGenerator for NyaaRequestGenerator {
    fn recent_requests(&self) -> RequestChain {
        let mut chain = RequestChain::new();
        chain.add(self.paged_requests(None));
        chain
    }

    fn search_requests(&self, criteria: &SearchCriteria) -> RequestChain {
        let mut chain = RequestChain::new();
        let standard = self.settings.anime_standard_format_search;
        let titles = || {
            criteria
                .base()
                .scene_titles
                .iter()
                .map(|t| prepare_query(t))
        };

        match criteria {
            SearchCriteria::SingleEpisode(c) => {
                if standard && c.season_number > 0 && c.episode_number > 0 {
                    for title in titles() {
                        chain.add(self.paged_requests(Some(&format!(
                            "{title}+s{:02}e{:02}",
                            c.season_number, c.episode_number
                        ))));
                    }
                }
            }
            SearchCriteria::Season(c) => {
                if standard && c.season_number > 0 {
                    for title in titles() {
                        chain.add(
                            self.paged_requests(Some(&format!("{title}+s{:02}", c.season_number))),
                        );
                    }
                }
            }
            SearchCriteria::AnimeEpisode(c) => {
                for title in titles() {
                    if c.absolute_episode_number > 0 {
                        chain.add(self.paged_requests(Some(&format!(
                            "{title}+{}",
                            c.absolute_episode_number
                        ))));
                        if c.absolute_episode_number < 10 {
                            chain.add(self.paged_requests(Some(&format!(
                                "{title}+{:02}",
                                c.absolute_episode_number
                            ))));
                        }
                    }
                    if standard && c.season_number > 0 && c.episode_number > 0 {
                        chain.add(self.paged_requests(Some(&format!(
                            "{title}+s{:02}e{:02}",
                            c.season_number, c.episode_number
                        ))));
                    }
                }
            }
            SearchCriteria::AnimeSeason(c) => {
                for scene_title in &c.base.scene_titles {
                    let title = prepare_query(scene_title);
                    let is_season_title = c
                        .season_scene_titles
                        .iter()
                        .any(|s| s.to_lowercase() == scene_title.to_lowercase());
                    if is_season_title {
                        // A season title alias already identifies the season.
                        chain.add(self.paged_requests(Some(&title)));
                    } else if standard && c.season_number > 0 {
                        chain.add(
                            self.paged_requests(Some(&format!("{title}+s{:02}", c.season_number))),
                        );
                    }
                }
            }
            SearchCriteria::Special(c) => {
                for query in &c.episode_query_titles {
                    chain.add(self.paged_requests(Some(&prepare_query(query))));
                }
            }
            SearchCriteria::DailyEpisode(_) | SearchCriteria::DailySeason(_) => {}
        }

        chain
    }
}

/// Upstream `Nyaa` indexer.
pub struct Nyaa {
    base: HttpIndexerBase,
    settings: NyaaSettings,
}

impl Nyaa {
    pub const IMPLEMENTATION: &'static str = "Nyaa";
    pub const DISPLAY_NAME: &'static str = "Nyaa";

    pub fn new(
        definition: IndexerDefinition,
        settings: NyaaSettings,
        client: reqwest::Client,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Torrent),
            settings,
        )
    }

    pub fn from_base(base: HttpIndexerBase, settings: NyaaSettings) -> Self {
        Self { base, settings }
    }

    pub fn settings(&self) -> &NyaaSettings {
        &self.settings
    }

    pub fn request_generator(&self) -> NyaaRequestGenerator {
        NyaaRequestGenerator {
            settings: self.settings.clone(),
        }
    }

    /// Upstream `GetParser`.
    pub fn parser() -> RssParser {
        RssParser {
            use_guid_info_url: true,
            size_element_name: Some("size".into()),
            info_hash_element_name: Some("infoHash".into()),
            peers_element_name: Some("leechers".into()),
            calculate_peers_as_sum: true,
            seeds_element_name: Some("seeders".into()),
            ..RssParser::torrent()
        }
    }
}

#[async_trait]
impl Indexer for Nyaa {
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
        true
    }

    async fn fetch_recent(&self) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let parser = Self::parser();
        let parse = |r: &IndexerResponse| parser.parse_response(r);
        self.base
            .fetch_releases(&self.request_generator().recent_requests(), 0, true, &parse)
            .await
    }

    async fn search(&self, criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let parser = Self::parser();
        let parse = |r: &IndexerResponse| parser.parse_response(r);
        let chain = self.request_generator().search_requests(criteria);
        self.base.fetch_releases(&chain, 0, false, &parse).await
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
