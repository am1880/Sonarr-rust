//! FileList.io indexer (JSON API), ported from upstream
//! `NzbDrone.Core/Indexers/FileList`.

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::broadcasthenet::support::{
    self, as_bool, as_i32, as_i64, as_string, build_url, escape_data_string, field, format_imdb,
    null_default, parse_date, validate_root_url, Fetcher,
};
use crate::{
    DownloadProtocol, Indexer, IndexerError, IndexerFlags, ReleaseInfo, SearchCriteria,
    SearchCriteriaBase, SearchMode,
};

pub use crate::broadcasthenet::support::{
    HttpMethod, HttpResponse, IndexerDefinition, IndexerRequest, PageableRequest, RequestChain,
    SeedCriteriaSettings, ValidationFailure, MINIMUM_SEEDERS,
};

const DEFAULT_BASE_URL: &str = "https://filelist.io";
const JSON: &str = "application/json";

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// Upstream `FileListCategories`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum FileListCategory {
    Anime = 24,
    Animation = 15,
    Tv4K = 27,
    TvHd = 21,
    TvSd = 23,
    Sport = 13,
    RoDubbed = 28,
}

impl FileListCategory {
    /// `(value, label)` select options, in upstream order.
    pub const OPTIONS: [(i32, &'static str); 7] = [
        (24, "Anime"),
        (15, "Animation"),
        (27, "TV 4K"),
        (21, "TV HD"),
        (23, "TV SD"),
        (13, "Sport"),
        (28, "RO Dubbed"),
    ];
}

/// Upstream `FileListSettings`, with the stored JSON field names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileListSettings {
    #[serde(deserialize_with = "null_default")]
    pub username: String,
    #[serde(deserialize_with = "null_default")]
    pub passkey: String,
    #[serde(deserialize_with = "null_default")]
    pub multi_languages: Vec<i32>,
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_default")]
    pub categories: Vec<i32>,
    #[serde(deserialize_with = "null_default")]
    pub anime_categories: Vec<i32>,
    pub minimum_seeders: i32,
    #[serde(deserialize_with = "null_default")]
    pub seed_criteria: SeedCriteriaSettings,
    pub reject_blocklisted_torrent_hashes_while_grabbing: bool,
    pub reject_torrent_files_with_blocked_extensions_while_grabbing: bool,
    #[serde(deserialize_with = "null_default")]
    pub fail_downloads: Vec<i32>,
}

impl Default for FileListSettings {
    fn default() -> Self {
        Self {
            username: String::new(),
            passkey: String::new(),
            multi_languages: Vec::new(),
            base_url: DEFAULT_BASE_URL.to_string(),
            categories: vec![
                FileListCategory::TvSd as i32,
                FileListCategory::TvHd as i32,
                FileListCategory::Tv4K as i32,
            ],
            anime_categories: Vec::new(),
            minimum_seeders: MINIMUM_SEEDERS,
            seed_criteria: SeedCriteriaSettings::default(),
            reject_blocklisted_torrent_hashes_while_grabbing: false,
            reject_torrent_files_with_blocked_extensions_while_grabbing: false,
            fail_downloads: Vec::new(),
        }
    }
}

impl FileListSettings {
    /// Upstream `FileListSettingsValidator`.
    pub fn validate(&self) -> Vec<ValidationFailure> {
        let mut out = validate_root_url("baseUrl", &self.base_url);
        if self.username.trim().is_empty() {
            out.push(ValidationFailure::error("username", "must not be empty"));
        }
        if self.passkey.trim().is_empty() {
            out.push(ValidationFailure::error("passkey", "must not be empty"));
        }
        if self.categories.is_empty() && self.anime_categories.is_empty() {
            out.push(ValidationFailure::error(
                "",
                "Either 'Categories' or 'Anime Categories' must be provided",
            ));
        }
        out.extend(self.seed_criteria.validate(0.0, 0, 0));
        out
    }
}

// ---------------------------------------------------------------------------
// Request generator
// ---------------------------------------------------------------------------

/// Upstream `FileListRequestGenerator`.
#[derive(Debug, Clone)]
pub struct FileListRequestGenerator {
    pub settings: FileListSettings,
}

impl FileListRequestGenerator {
    pub fn new(settings: FileListSettings) -> Self {
        Self { settings }
    }

    /// Upstream `GetRecentRequests`.
    pub fn recent_requests(&self) -> RequestChain {
        let mut chain = RequestChain::new();
        let categories: Vec<i32> = self
            .settings
            .categories
            .iter()
            .chain(&self.settings.anime_categories)
            .copied()
            .collect();
        chain.add(self.request("latest-torrents", &categories, ""));
        chain
    }

    /// Upstream `GetSearchRequests` for every criteria type.
    pub fn search_requests(&self, criteria: &SearchCriteria) -> RequestChain {
        let mut chain = RequestChain::new();
        let base = criteria.base();
        let cats = &self.settings.categories;
        let anime = &self.settings.anime_categories;

        match criteria {
            SearchCriteria::SingleEpisode(c) => {
                let params = format!("&season={}&episode={}", c.season_number, c.episode_number);
                self.standard_search(&mut chain, base, cats, &params);
            }
            SearchCriteria::Season(c) => {
                let params = format!("&season={}", c.season_number);
                self.standard_search(&mut chain, base, cats, &params);
            }
            SearchCriteria::AnimeEpisode(c) => {
                // FileList has absolute releases in E01 format but also releases in
                // S01E01 format, likely by imdb numbering, so those are tried as a
                // fallback to the absolute number.
                let absolute = format!("&season=0&episode={}", c.absolute_episode_number);
                self.add_imdb(&mut chain, base, anime, &absolute);
                chain.add_tier();
                for ep in &base.episodes {
                    let params =
                        format!("&season={}&episode={}", ep.season_number, ep.episode_number);
                    self.add_imdb(&mut chain, base, anime, &params);
                }
                chain.add_tier();
                self.add_names(&mut chain, base, anime, &absolute);
                chain.add_tier();
                for ep in &base.episodes {
                    let params =
                        format!("&season={}&episode={}", ep.season_number, ep.episode_number);
                    self.add_names(&mut chain, base, anime, &params);
                }
            }
            SearchCriteria::AnimeSeason(c) => {
                let params = format!("&season={}", c.season_number);
                self.add_imdb(&mut chain, base, anime, &params);
                chain.add_tier();
                self.add_names(&mut chain, base, anime, &params);
            }
            SearchCriteria::DailyEpisode(_)
            | SearchCriteria::DailySeason(_)
            | SearchCriteria::Special(_) => {}
        }
        chain
    }

    /// The single-episode / season pattern: ids first (unless title-only),
    /// titles in the same tier when title-only, else as a fallback tier.
    fn standard_search(
        &self,
        chain: &mut RequestChain,
        base: &SearchCriteriaBase,
        categories: &[i32],
        params: &str,
    ) {
        let mode = base.search_mode;
        // SearchMode is a flags enum upstream: Default = 0, SearchID = 1, SearchTitle = 2.
        if matches!(mode, SearchMode::SearchId | SearchMode::Default) {
            self.add_imdb(chain, base, categories, params);
        }
        if mode == SearchMode::SearchTitle {
            self.add_names(chain, base, categories, params);
        }
        chain.add_tier();
        if mode == SearchMode::Default {
            self.add_names(chain, base, categories, params);
        }
    }

    fn add_imdb(
        &self,
        chain: &mut RequestChain,
        base: &SearchCriteriaBase,
        categories: &[i32],
        params: &str,
    ) {
        if let Some(imdb) = base
            .series
            .imdb_id
            .as_deref()
            .filter(|i| !i.trim().is_empty())
        {
            chain.add(self.request(
                "search-torrents",
                categories,
                &format!("&type=imdb&query={imdb}{params}"),
            ));
        }
    }

    fn add_names(
        &self,
        chain: &mut RequestChain,
        base: &SearchCriteriaBase,
        categories: &[i32],
        params: &str,
    ) {
        for title in &base.scene_titles {
            chain.add(self.request(
                "search-torrents",
                categories,
                &format!(
                    "&type=name&query={}{params}",
                    escape_data_string(title.trim())
                ),
            ));
        }
    }

    /// Upstream `GetRequest`.
    fn request(&self, action: &str, categories: &[i32], params: &str) -> PageableRequest {
        if categories.is_empty() {
            return Vec::new();
        }
        let mut distinct: Vec<i32> = Vec::new();
        for c in categories {
            if !distinct.contains(c) {
                distinct.push(*c);
            }
        }
        let categories = distinct
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let url = format!(
            "{}/api.php?action={action}&category={categories}{params}",
            self.settings.base_url.trim_end_matches('/')
        );
        let mut req = IndexerRequest::get(url);
        req.accept = Some(JSON.to_string());
        req.basic_auth = Some((
            self.settings.username.trim().to_string(),
            self.settings.passkey.trim().to_string(),
        ));
        vec![req]
    }
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

/// Upstream `FileListParser.ParseResponse`.
pub fn parse_response(
    settings: &FileListSettings,
    response: &HttpResponse,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    if response.status != 200 {
        return Err(IndexerError::HttpStatus {
            status: response.status,
            message: format!(
                "Unexpected response status {} code from API request",
                response.status
            ),
        });
    }

    let content_type = response.content_type.as_deref().unwrap_or("");
    if !content_type.contains(JSON) {
        return Err(IndexerError::Other(format!(
            "Unexpected response header '{content_type}' from indexer request, expected '{JSON}'"
        )));
    }

    let json: Value =
        serde_json::from_str(&response.content).map_err(|e| IndexerError::Parse(e.to_string()))?;
    let items = match &json {
        Value::Array(items) => items.as_slice(),
        Value::Null => &[],
        _ => {
            return Err(IndexerError::Parse(
                "expected a JSON array of torrents".to_string(),
            ))
        }
    };

    let passkey = settings.passkey.trim();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(t) = item.as_object() else {
            return Err(IndexerError::Parse("expected a torrent object".to_string()));
        };
        let id = as_string(field(t, "id")).unwrap_or_default();
        let seeders = as_i32(field(t, "seeders")).unwrap_or(0);
        let leechers = as_i32(field(t, "leechers")).unwrap_or(0);

        let mut flags = IndexerFlags::NONE;
        if as_bool(field(t, "freeleech")) {
            flags |= IndexerFlags::FREELEECH;
        }
        if as_bool(field(t, "internal")) {
            flags |= IndexerFlags::INTERNAL;
        }

        let imdb_id = as_string(field(t, "imdb"))
            .filter(|i| i.chars().count() > 2)
            .and_then(|i| i.trim_start_matches('t').parse::<i64>().ok())
            .filter(|i| *i > 0)
            .map(format_imdb);

        out.push(ReleaseInfo {
            guid: format!("FileList-{id}"),
            title: as_string(field(t, "name")).unwrap_or_default(),
            size: as_i64(field(t, "size")).unwrap_or(0),
            download_url: build_url(
                &settings.base_url,
                "download.php",
                &[("id", &id), ("passkey", passkey)],
            ),
            info_url: Some(build_url(&settings.base_url, "details.php", &[("id", &id)])),
            seeders: Some(seeders),
            peers: Some(leechers + seeders),
            publish_date: as_string(field(t, "upload_date"))
                .and_then(|d| parse_date(&d))
                .unwrap_or_default(),
            indexer_flags: flags,
            imdb_id,
            ..Default::default()
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Indexer
// ---------------------------------------------------------------------------

/// The FileList indexer (upstream `FileList`).
pub struct FileList {
    definition: IndexerDefinition,
    settings: FileListSettings,
    fetcher: Fetcher,
}

impl FileList {
    pub fn new(
        definition: IndexerDefinition,
        settings: FileListSettings,
    ) -> Result<Self, IndexerError> {
        Ok(Self {
            definition,
            settings,
            fetcher: Fetcher::new(crate::common::http_client()?, support::DEFAULT_RATE_LIMIT),
        })
    }

    /// Replaces the HTTP client.
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.fetcher.set_client(client);
        self
    }

    /// Overrides the minimum delay between requests (default 2s).
    pub fn with_rate_limit(mut self, rate_limit: Duration) -> Self {
        self.fetcher.set_rate_limit(rate_limit);
        self
    }

    pub fn settings(&self) -> &FileListSettings {
        &self.settings
    }

    pub fn request_generator(&self) -> FileListRequestGenerator {
        FileListRequestGenerator::new(self.settings.clone())
    }

    async fn run(
        &self,
        chain: &RequestChain,
        recent: bool,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let settings = &self.settings;
        let parse = |_: &IndexerRequest, r: &HttpResponse| parse_response(settings, r);
        let state = recent.then_some(support::RecentState { last_release: None });
        // Upstream FileList has no paging (PageSize 0).
        let mut releases = support::fetch_releases(
            &self.fetcher,
            chain,
            0,
            state,
            &self.definition.name,
            &parse,
        )
        .await?;
        support::apply_definition(&mut releases, &self.definition, DownloadProtocol::Torrent);
        Ok(releases)
    }
}

#[async_trait]
impl Indexer for FileList {
    fn name(&self) -> &str {
        "FileList"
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
        let chain = self.request_generator().recent_requests();
        self.run(&chain, true).await
    }

    async fn search(&self, criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let chain = self.request_generator().search_requests(criteria);
        self.run(&chain, false).await
    }

    async fn test(&self) -> Result<(), IndexerError> {
        let chain = self.request_generator().recent_requests();
        let settings = &self.settings;
        let parse = |_: &IndexerRequest, r: &HttpResponse| parse_response(settings, r);
        support::test_connection(&self.fetcher, &chain, &parse).await
    }
}
