//! HDBits indexer (JSON API), ported from upstream
//! `NzbDrone.Core/Indexers/HDBits`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::dates::{from_unix, parse_json_date};
use crate::common::json::{as_i32, as_i64, as_string, field};
use crate::common::url::build_url;
use crate::common::validation::{validate_not_empty, validate_root_url};
use crate::common::{
    null_as_default, HttpIndexerBase, IndexerRequest, IndexerResponse, PageableRequest,
    RequestChain, RequestGenerator, SeedCriteriaSettings, ValidationFailure, ValidationResult,
    ACCEPT_JSON, MINIMUM_SEEDERS,
};
use crate::{
    delegate_to_base, DownloadProtocol, Indexer, IndexerDefinition, IndexerError, IndexerFlags,
    ReleaseInfo, SearchCriteria,
};

/// Upstream `HDBits.PageSize`.
pub const PAGE_SIZE: usize = 100;

const DEFAULT_BASE_URL: &str = "https://hdbits.org";

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// Upstream `HdBitsCategory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum HdBitsCategory {
    Movie = 1,
    Tv = 2,
    Documentary = 3,
    Music = 4,
    Sport = 5,
    Audio = 6,
    Xxx = 7,
    MiscDemo = 8,
}

impl HdBitsCategory {
    /// `(value, label)` select options.
    pub const OPTIONS: [(i32, &'static str); 8] = [
        (1, "Movie"),
        (2, "TV"),
        (3, "Documentary"),
        (4, "Music"),
        (5, "Sport"),
        (6, "Audio Track"),
        (7, "XXX"),
        (8, "Misc/Demo"),
    ];
}

/// Upstream `HdBitsCodec`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum HdBitsCodec {
    H264 = 1,
    Mpeg2 = 2,
    Vc1 = 3,
    Xvid = 4,
    Hevc = 5,
}

impl HdBitsCodec {
    pub const OPTIONS: [(i32, &'static str); 5] = [
        (1, "H.264"),
        (2, "MPEG-2"),
        (3, "VC-1"),
        (4, "XviD"),
        (5, "HEVC"),
    ];
}

/// Upstream `HdBitsMedium`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum HdBitsMedium {
    Bluray = 1,
    Encode = 3,
    Capture = 4,
    Remux = 5,
    WebDl = 6,
}

impl HdBitsMedium {
    pub const OPTIONS: [(i32, &'static str); 5] = [
        (1, "Blu-ray/HD DVD"),
        (3, "Encode"),
        (4, "Capture"),
        (5, "Remux"),
        (6, "WEB-DL"),
    ];
}

/// Upstream `HDBitsSettings`, with the stored JSON field names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HdBitsSettings {
    #[serde(deserialize_with = "null_as_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_as_default")]
    pub username: String,
    #[serde(deserialize_with = "null_as_default")]
    pub api_key: String,
    #[serde(deserialize_with = "null_as_default")]
    pub categories: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub codecs: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub mediums: Vec<i32>,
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

impl Default for HdBitsSettings {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            username: String::new(),
            api_key: String::new(),
            categories: vec![
                HdBitsCategory::Tv as i32,
                HdBitsCategory::Documentary as i32,
            ],
            codecs: Vec::new(),
            mediums: Vec::new(),
            minimum_seeders: MINIMUM_SEEDERS,
            seed_criteria: SeedCriteriaSettings::default(),
            reject_blocklisted_torrent_hashes_while_grabbing: false,
            reject_torrent_files_with_blocked_extensions_while_grabbing: false,
            multi_languages: Vec::new(),
            fail_downloads: Vec::new(),
        }
    }
}

impl HdBitsSettings {
    /// Upstream `HDBitsSettingsValidator`.
    pub fn validate(&self) -> ValidationResult {
        let mut out = ValidationResult::new();
        validate_root_url("BaseUrl", &self.base_url, &mut out);
        validate_not_empty("ApiKey", &self.api_key, &mut out);
        out.extend_nested("SeedCriteria", self.seed_criteria.validate());
        out
    }
}

// ---------------------------------------------------------------------------
// Request generator
// ---------------------------------------------------------------------------

/// Upstream `TvdbInfo`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TvdbInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode: Option<i32>,
}

/// Upstream `ImdbInfo` (as sent in queries).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdbInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub english_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f32>,
}

/// Upstream `TorrentQuery`, serialised as upstream does (camelCase, nulls
/// omitted, property order preserved).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentQuery {
    pub username: String,
    pub passkey: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<Vec<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<Vec<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medium: Option<Vec<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<i32>,
    #[serde(rename = "imdb", skip_serializing_if = "Option::is_none")]
    pub imdb_info: Option<ImdbInfo>,
    #[serde(rename = "tvdb", skip_serializing_if = "Option::is_none")]
    pub tvdb_info: Option<TvdbInfo>,
    #[serde(rename = "file_in_torrent", skip_serializing_if = "Option::is_none")]
    pub file_in_torrent: Option<String>,
    #[serde(rename = "snatched_only", skip_serializing_if = "Option::is_none")]
    pub snatched_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<i32>,
}

/// Upstream `HDBitsRequestGenerator`.
#[derive(Debug, Clone)]
pub struct HdBitsRequestGenerator {
    pub settings: HdBitsSettings,
}

impl HdBitsRequestGenerator {
    pub fn new(settings: HdBitsSettings) -> Self {
        Self { settings }
    }
}

impl RequestGenerator for HdBitsRequestGenerator {
    /// Upstream `GetRecentRequests`.
    fn recent_requests(&self) -> RequestChain {
        let mut chain = RequestChain::new();
        chain.add(self.request(TorrentQuery::default()));
        chain
    }

    /// Upstream `GetSearchRequests` for every criteria type.
    fn search_requests(&self, criteria: &SearchCriteria) -> RequestChain {
        let mut chain = RequestChain::new();
        let series = criteria.series();
        if matches!(criteria, SearchCriteria::Special(_)) || series.tvdb_id == 0 {
            return chain;
        }
        let base_query = TorrentQuery {
            tvdb_info: Some(TvdbInfo {
                id: Some(series.tvdb_id),
                ..Default::default()
            }),
            ..Default::default()
        };
        let with_tvdb = |season: i32, episode: Option<i32>| {
            let mut q = base_query.clone();
            if let Some(tvdb) = q.tvdb_info.as_mut() {
                tvdb.season = Some(season);
                tvdb.episode = episode;
            }
            q
        };
        let episodes = &criteria.base().episodes;

        match criteria {
            // Upstream builds the per-episode queries for anime episode
            // searches but never adds them to the chain, so nothing is sent;
            // they are added here like single-episode searches.
            SearchCriteria::SingleEpisode(_) | SearchCriteria::AnimeEpisode(_) => {
                for ep in episodes {
                    chain.add(self.request(with_tvdb(ep.season_number, Some(ep.episode_number))));
                }
            }
            SearchCriteria::Season(_) | SearchCriteria::AnimeSeason(_) => {
                let mut seen = Vec::new();
                for ep in episodes {
                    if !seen.contains(&ep.season_number) {
                        seen.push(ep.season_number);
                        chain.add(self.request(with_tvdb(ep.season_number, None)));
                    }
                }
            }
            SearchCriteria::DailyEpisode(c) => {
                let mut q = base_query.clone();
                q.search = Some(c.air_date.format("%Y-%m-%d").to_string());
                chain.add(self.request(q));
            }
            SearchCriteria::DailySeason(c) => {
                let mut q = base_query.clone();
                q.search = Some(format!("{}-", c.year));
                chain.add(self.request(q));
            }
            SearchCriteria::Special(_) => {}
        }
        chain
    }
}

impl HdBitsRequestGenerator {
    /// Upstream `GetRequest`: POST `/api/torrents` with the JSON query.
    fn request(&self, mut query: TorrentQuery) -> PageableRequest {
        query.username = self.settings.username.clone();
        query.passkey = self.settings.api_key.clone();
        query.category = Some(self.settings.categories.clone());
        query.codec = Some(self.settings.codecs.clone());
        query.medium = Some(self.settings.mediums.clone());
        query.limit = Some(100);

        let Ok(body) = serde_json::to_string(&query) else {
            return Vec::new();
        };
        let summary = {
            let mut redacted = query.clone();
            redacted.passkey = "(removed)".to_string();
            serde_json::to_string(&redacted).ok()
        };
        let url = build_url(&self.settings.base_url, "/api/torrents", &[]);
        let mut req = IndexerRequest::post(url, body);
        req.accept = Some(ACCEPT_JSON.to_string());
        req.content_type = Some(ACCEPT_JSON.to_string());
        // Upstream's summary is the full query; the passkey is redacted here.
        req.content_summary = summary;
        vec![req]
    }
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

/// Upstream `StatusCode` names, for error messages.
fn status_name(code: i64) -> String {
    match code {
        0 => "Success".into(),
        1 => "Failure".into(),
        2 => "SslRequired".into(),
        3 => "JsonMalformed".into(),
        4 => "AuthDataMissing".into(),
        5 => "AuthFailed".into(),
        6 => "MissingRequiredParameters".into(),
        7 => "InvalidParameter".into(),
        8 => "ImdbImportFail".into(),
        9 => "ImdbTvNotAllowed".into(),
        other => other.to_string(),
    }
}

/// Upstream `HDBitsParser.ParseResponse`.
pub fn parse_response(
    settings: &HdBitsSettings,
    response: &IndexerResponse,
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

    let json: Value =
        serde_json::from_str(&response.content).map_err(|e| IndexerError::Parse(e.to_string()))?;
    let obj = json
        .as_object()
        .ok_or_else(|| IndexerError::Parse("expected a JSON object".to_string()))?;
    let status = as_i64(field(obj, "status"))
        .ok_or_else(|| IndexerError::Parse("required property 'status' not found".to_string()))?;

    if status != 0 {
        let message = format!(
            "HDBits API request returned status code {}: {}",
            status_name(status),
            as_string(field(obj, "message")).unwrap_or_default()
        );
        // AuthDataMissing / AuthFailed: surface as credential errors.
        return Err(if status == 4 || status == 5 {
            IndexerError::Auth(message)
        } else {
            IndexerError::Other(message)
        });
    }

    let Some(data) = field(obj, "data").and_then(Value::as_array) else {
        return Err(IndexerError::Other(
            "Indexer API call response missing result data".to_string(),
        ));
    };

    let mut out = Vec::with_capacity(data.len());
    for item in data {
        let Some(t) = item.as_object() else {
            return Err(IndexerError::Parse("expected a torrent object".to_string()));
        };
        let id = as_string(field(t, "id")).unwrap_or_default();
        let seeders = as_i32(field(t, "seeders")).unwrap_or(0);
        let leechers = as_i32(field(t, "leechers")).unwrap_or(0);

        let mut flags = IndexerFlags::NONE;
        if as_string(field(t, "freeleech")).as_deref() == Some("yes") {
            flags |= IndexerFlags::FREELEECH;
        }
        if as_i32(field(t, "type_origin")) == Some(1) {
            flags |= IndexerFlags::INTERNAL;
        }

        let publish_date = as_string(field(t, "added"))
            .and_then(|a| parse_json_date(&a))
            .or_else(|| as_i64(field(t, "utadded")).map(from_unix))
            .unwrap_or_default();

        let tvdb_id = field(t, "tvdb")
            .and_then(Value::as_object)
            .and_then(|tv| as_i32(field(tv, "id")))
            .unwrap_or(0);

        out.push(ReleaseInfo {
            guid: format!("HDBits-{id}"),
            title: as_string(field(t, "name")).unwrap_or_default(),
            size: as_i64(field(t, "size")).unwrap_or(0),
            info_hash: as_string(field(t, "hash")),
            download_url: build_url(
                &settings.base_url,
                "/download.php",
                &[("id", &id), ("passkey", &settings.api_key)],
            ),
            info_url: Some(build_url(
                &settings.base_url,
                "/details.php",
                &[("id", &id)],
            )),
            seeders: Some(seeders),
            peers: Some(leechers + seeders),
            publish_date,
            tvdb_id,
            indexer_flags: flags,
            ..Default::default()
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Indexer
// ---------------------------------------------------------------------------

/// The HDBits indexer (upstream `HDBits`).
pub struct HdBits {
    base: HttpIndexerBase,
    settings: HdBitsSettings,
}

impl HdBits {
    /// Upstream implementation name (`Indexers.Implementation`).
    pub const IMPLEMENTATION: &'static str = "HDBits";
    pub const DISPLAY_NAME: &'static str = "HDBits";

    pub fn new(
        definition: IndexerDefinition,
        settings: HdBitsSettings,
        client: reqwest::Client,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Torrent),
            settings,
        )
    }

    pub fn from_base(base: HttpIndexerBase, settings: HdBitsSettings) -> Self {
        Self { base, settings }
    }

    pub fn settings(&self) -> &HdBitsSettings {
        &self.settings
    }

    pub fn request_generator(&self) -> HdBitsRequestGenerator {
        HdBitsRequestGenerator::new(self.settings.clone())
    }

    async fn run(
        &self,
        chain: &RequestChain,
        recent: bool,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let settings = &self.settings;
        let parse = |r: &IndexerResponse| parse_response(settings, r);
        self.base
            .fetch_releases(chain, PAGE_SIZE, recent, &parse)
            .await
    }
}

#[async_trait]
impl Indexer for HdBits {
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
        let chain = self.request_generator().recent_requests();
        self.run(&chain, true).await
    }

    async fn search(&self, criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let chain = self.request_generator().search_requests(criteria);
        self.run(&chain, false).await
    }

    fn validate(&self) -> ValidationResult {
        self.settings.validate()
    }

    async fn test(&self) -> Result<Vec<ValidationFailure>, IndexerError> {
        let chain = self.request_generator().recent_requests();
        let settings = &self.settings;
        let parse = |r: &IndexerResponse| parse_response(settings, r);
        self.base.test_connection(&chain, &parse).await?;
        Ok(Vec::new())
    }
}
