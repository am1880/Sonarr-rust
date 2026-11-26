//! Fanzub anime Usenet indexer, ported from upstream
//! `NzbDrone.Core/Indexers/Fanzub`.

use std::sync::LazyLock;

use async_trait::async_trait;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::common::validation::validate_root_url;
use crate::common::{
    null_as_default, HttpIndexerBase, IndexerRequest, IndexerResponse, RequestChain,
    RequestGenerator, RssParser, ValidationFailure, ValidationResult,
};
use crate::{
    delegate_to_base, DownloadProtocol, Indexer, IndexerDefinition, IndexerError, ReleaseInfo,
    SearchCriteria,
};

/// Upstream `FanzubRequestGenerator.PageSize` (the `max` sent per request;
/// upstream `Fanzub` itself does not page).
pub const PAGE_SIZE: usize = 100;

/// Upstream `FanzubSettings` (stored JSON uses these camelCase names).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FanzubSettings {
    #[serde(deserialize_with = "null_as_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_as_default")]
    pub anime_standard_format_search: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub multi_languages: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub fail_downloads: Vec<i32>,
}

impl Default for FanzubSettings {
    fn default() -> Self {
        Self {
            base_url: "http://fanzub.com/rss/".into(),
            anime_standard_format_search: false,
            multi_languages: Vec::new(),
            fail_downloads: Vec::new(),
        }
    }
}

impl FanzubSettings {
    /// Upstream `FanzubSettingsValidator`.
    pub fn validate(&self) -> ValidationResult {
        let mut result = ValidationResult::default();
        validate_root_url("BaseUrl", &self.base_url, &mut result);
        result
    }
}

static REMOVE_CHARACTERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[!?`]").unwrap_or_else(|_| unreachable!("static regex is valid")));

fn clean_title(title: &str) -> String {
    REMOVE_CHARACTERS.replace_all(title, "").into_owned()
}

fn season_search_strings(title: &str, season: i32) -> [String; 2] {
    let t = clean_title(title);
    [
        format!("\"{t}%20S{season:02}\""),
        format!("\"{t}%20-%20S{season:02}\""),
    ]
}

fn absolute_search_strings(title: &str, absolute: i32) -> [String; 2] {
    let t = clean_title(title);
    [
        format!("\"{t}%20{absolute:02}\""),
        format!("\"{t}%20-%20{absolute:02}\""),
    ]
}

fn episode_search_strings(title: &str, season: i32, episode: i32) -> [String; 2] {
    let t = clean_title(title);
    [
        format!("\"{t}%20S{season:02}E{episode:02}\""),
        format!("\"{t}%20-%20S{season:02}E{episode:02}\""),
    ]
}

/// Upstream `FanzubRequestGenerator`.
#[derive(Debug, Clone)]
pub struct FanzubRequestGenerator {
    pub settings: FanzubSettings,
    pub page_size: usize,
}

impl FanzubRequestGenerator {
    pub fn new(settings: FanzubSettings) -> Self {
        Self {
            settings,
            page_size: PAGE_SIZE,
        }
    }

    fn paged_requests(&self, query: Option<&str>) -> Vec<IndexerRequest> {
        let mut url = format!(
            "{}?cat=anime&max={}",
            self.settings.base_url, self.page_size
        );
        if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
            url.push_str("&q=");
            url.push_str(q);
        }
        vec![IndexerRequest::rss(url)]
    }
}

impl RequestGenerator for FanzubRequestGenerator {
    fn recent_requests(&self) -> RequestChain {
        let mut chain = RequestChain::new();
        chain.add(self.paged_requests(None));
        chain
    }

    fn search_requests(&self, criteria: &SearchCriteria) -> RequestChain {
        let mut chain = RequestChain::new();
        let standard = self.settings.anime_standard_format_search;
        let titles = criteria.base().clean_scene_titles();

        match criteria {
            SearchCriteria::Season(c) if standard && c.season_number > 0 => {
                let q: Vec<String> = titles
                    .iter()
                    .flat_map(|t| season_search_strings(t, c.season_number))
                    .collect();
                chain.add(self.paged_requests(Some(&q.join("|"))));
            }
            SearchCriteria::AnimeSeason(c) if standard && c.season_number > 0 => {
                let q: Vec<String> = titles
                    .iter()
                    .flat_map(|t| season_search_strings(t, c.season_number))
                    .collect();
                chain.add(self.paged_requests(Some(&q.join("|"))));
            }
            SearchCriteria::AnimeEpisode(c) => {
                let mut q: Vec<String> = titles
                    .iter()
                    .flat_map(|t| absolute_search_strings(t, c.absolute_episode_number))
                    .collect();
                if standard && c.season_number > 0 && c.episode_number > 0 {
                    q.extend(titles.iter().flat_map(|t| {
                        episode_search_strings(t, c.season_number, c.episode_number)
                    }));
                }
                chain.add(self.paged_requests(Some(&q.join("|"))));
            }
            _ => {}
        }

        chain
    }
}

/// Upstream `Fanzub` indexer.
pub struct Fanzub {
    base: HttpIndexerBase,
    settings: FanzubSettings,
}

impl Fanzub {
    pub const IMPLEMENTATION: &'static str = "Fanzub";
    pub const DISPLAY_NAME: &'static str = "Fanzub";

    pub fn new(
        definition: IndexerDefinition,
        settings: FanzubSettings,
        client: reqwest::Client,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Usenet),
            settings,
        )
    }

    pub fn from_base(base: HttpIndexerBase, settings: FanzubSettings) -> Self {
        Self { base, settings }
    }

    pub fn settings(&self) -> &FanzubSettings {
        &self.settings
    }

    pub fn request_generator(&self) -> FanzubRequestGenerator {
        FanzubRequestGenerator::new(self.settings.clone())
    }

    /// Upstream `GetParser`.
    pub fn parser() -> RssParser {
        RssParser {
            use_enclosure_url: true,
            use_enclosure_length: true,
            ..RssParser::new()
        }
    }
}

#[async_trait]
impl Indexer for Fanzub {
    delegate_to_base!(base);

    fn name(&self) -> &str {
        Self::DISPLAY_NAME
    }

    fn implementation(&self) -> &'static str {
        Self::IMPLEMENTATION
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Usenet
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
        let chain = self.request_generator().recent_requests();
        self.base.fetch_releases(&chain, 0, true, &parse).await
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
