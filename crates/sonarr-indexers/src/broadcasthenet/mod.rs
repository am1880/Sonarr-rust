//! BroadcasTheNet indexer (JSON-RPC API), ported from upstream
//! `NzbDrone.Core/Indexers/BroadcastheNet`.

pub(crate) mod support;

use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use regex::Regex;
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::{
    clean_scene_title, DownloadProtocol, Indexer, IndexerError, IndexerFlags, ReleaseInfo,
    SearchCriteria, SearchCriteriaBase, SearchEpisodeInfo,
};

use support::{
    as_i32, as_i64, as_string, field, format_imdb, from_unix, null_default, validate_root_url,
    Fetcher, RecentState,
};
pub use support::{
    escape_data_string, HttpMethod, HttpResponse, IndexerDefinition, IndexerRequest,
    PageableRequest, RequestChain, SeedCriteriaSettings, ValidationFailure, MINIMUM_SEEDERS,
};

/// Upstream `BroadcastheNet.PageSize`.
pub const PAGE_SIZE: usize = 100;
/// Upstream `BroadcastheNetRequestGenerator.MaxPages`.
pub const MAX_PAGES: usize = 10;
/// Upstream `BroadcastheNet.RateLimit`.
pub const RATE_LIMIT: Duration = Duration::from_secs(5);

const DEFAULT_BASE_URL: &str = "https://api.broadcasthe.net/";

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// Upstream `BroadcastheNetSettings`, with the stored JSON field names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BroadcastheNetSettings {
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    pub minimum_seeders: i32,
    #[serde(deserialize_with = "null_default")]
    pub seed_criteria: SeedCriteriaSettings,
    pub reject_blocklisted_torrent_hashes_while_grabbing: bool,
    pub reject_torrent_files_with_blocked_extensions_while_grabbing: bool,
    #[serde(deserialize_with = "null_default")]
    pub multi_languages: Vec<i32>,
    #[serde(deserialize_with = "null_default")]
    pub fail_downloads: Vec<i32>,
}

impl Default for BroadcastheNetSettings {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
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

impl BroadcastheNetSettings {
    /// Upstream `BroadcastheNetSettingsValidator`.
    pub fn validate(&self) -> Vec<ValidationFailure> {
        let mut out = validate_root_url("baseUrl", &self.base_url);
        if self.api_key.trim().is_empty() {
            out.push(ValidationFailure::error("apiKey", "must not be empty"));
        }
        out.extend(self.seed_criteria.validate(1.0, 24 * 60, 5 * 24 * 60));
        out
    }
}

// ---------------------------------------------------------------------------
// Request generator
// ---------------------------------------------------------------------------

/// Upstream `BroadcastheNetTorrentQuery`. Unset fields are not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BroadcastheNetTorrentQuery {
    pub id: Option<String>,
    pub category: Option<String>,
    pub name: Option<String>,
    pub search: Option<String>,
    pub codec: Option<Vec<String>>,
    pub container: Option<Vec<String>>,
    pub source: Option<Vec<String>>,
    pub resolution: Option<Vec<String>>,
    pub origin: Option<Vec<String>>,
    pub hash: Option<String>,
    pub tvdb: Option<String>,
    pub tvrage: Option<String>,
    pub age: Option<String>,
}

impl BroadcastheNetTorrentQuery {
    fn fields(&self) -> Vec<(&'static str, Value)> {
        fn s(v: &Option<String>) -> Option<Value> {
            v.as_ref().map(|s| Value::String(s.clone()))
        }
        fn l(v: &Option<Vec<String>>) -> Option<Value> {
            v.as_ref()
                .map(|l| Value::Array(l.iter().cloned().map(Value::String).collect()))
        }
        [
            ("Id", s(&self.id)),
            ("Category", s(&self.category)),
            ("Name", s(&self.name)),
            ("Search", s(&self.search)),
            ("Codec", l(&self.codec)),
            ("Container", l(&self.container)),
            ("Source", l(&self.source)),
            ("Resolution", l(&self.resolution)),
            ("Origin", l(&self.origin)),
            ("Hash", s(&self.hash)),
            ("Tvdb", s(&self.tvdb)),
            ("Tvrage", s(&self.tvrage)),
            ("Age", s(&self.age)),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect()
    }

    /// JSON object with the given key casing, in upstream property order.
    fn to_json(&self, camel_case: bool) -> String {
        let parts: Vec<String> = self
            .fields()
            .into_iter()
            .map(|(k, v)| {
                let key = if camel_case {
                    let mut c = k.chars();
                    match c.next() {
                        Some(first) => first.to_lowercase().chain(c).collect(),
                        None => String::new(),
                    }
                } else {
                    k.to_string()
                };
                format!("{}:{}", Value::String(key), v)
            })
            .collect();
        format!("{{{}}}", parts.join(","))
    }
}

/// Upstream `BroadcastheNetRequestGenerator`.
#[derive(Debug, Clone)]
pub struct BroadcastheNetRequestGenerator {
    pub settings: BroadcastheNetSettings,
    pub max_pages: usize,
    pub page_size: usize,
    /// Torrent id of the newest release seen by the previous RSS sync.
    pub last_recent_torrent_id: Option<i32>,
}

impl BroadcastheNetRequestGenerator {
    pub fn new(settings: BroadcastheNetSettings) -> Self {
        Self {
            settings,
            max_pages: MAX_PAGES,
            page_size: PAGE_SIZE,
            last_recent_torrent_id: None,
        }
    }

    /// Upstream `GetRecentRequests`.
    pub fn recent_requests(&self) -> RequestChain {
        let mut chain = RequestChain::new();
        if let Some(last) = self.last_recent_torrent_id.filter(|id| *id > 0) {
            chain.add(self.paged_requests(&BroadcastheNetTorrentQuery {
                id: Some(format!(">={}", last - 100)),
                ..Default::default()
            }));
        }
        chain.add_tier();
        chain.add(self.paged_requests(&BroadcastheNetTorrentQuery {
            age: Some("<=86400".to_string()),
            ..Default::default()
        }));
        chain
    }

    /// Upstream `GetSearchRequests` for every criteria type.
    pub fn search_requests(&self, criteria: &SearchCriteria) -> RequestChain {
        let mut chain = RequestChain::new();
        let base = criteria.base();
        let Some(params) = series_parameters(base) else {
            // BTN is very neatly managed, so it's unlikely they map tvrage/tvdb wrongly.
            return chain;
        };
        let with = |category: &str, name: String| BroadcastheNetTorrentQuery {
            category: Some(category.to_string()),
            name: Some(name),
            ..params.clone()
        };

        match criteria {
            SearchCriteria::SingleEpisode(_) => {
                for ep in &base.episodes {
                    let name = if ep.episode_number > 0 && ep.episode_number < 100 {
                        format!("S{:02}%E%{:02}%", ep.season_number, ep.episode_number)
                    } else {
                        format!("S{:02}%E{:02}%", ep.season_number, ep.episode_number)
                    };
                    chain.add(self.paged_requests(&with("Episode", name)));
                }
            }
            SearchCriteria::Season(_) | SearchCriteria::AnimeSeason(_) => {
                for season in distinct_seasons(&base.episodes) {
                    chain.add(self.paged_requests(&with("Season", format!("Season {season}%"))));
                    chain.add(self.paged_requests(&with("Episode", format!("S{season:02}E%"))));
                }
            }
            SearchCriteria::DailyEpisode(c) => {
                chain.add(
                    self.paged_requests(&with(
                        "Episode",
                        c.air_date.format("%Y.%m.%d").to_string(),
                    )),
                );
                chain.add_tier();
                self.add_episode_fallbacks(&mut chain, &base.episodes, &with);
            }
            SearchCriteria::DailySeason(c) => {
                chain.add(self.paged_requests(&with("Episode", format!("{}%", c.year))));
                chain.add_tier();
                self.add_episode_fallbacks(&mut chain, &base.episodes, &with);
            }
            SearchCriteria::AnimeEpisode(_) => {
                for ep in &base.episodes {
                    let name = if ep.episode_number > 0 && ep.episode_number < 100 {
                        format!("S{:02}E%{:02}", ep.season_number, ep.episode_number)
                    } else {
                        format!("S{:02}E{:02}", ep.season_number, ep.episode_number)
                    };
                    chain.add(self.paged_requests(&with("Episode", name)));
                }
                for season in distinct_seasons(&base.episodes) {
                    chain.add(self.paged_requests(&with("Season", format!("Season {season}%"))));
                }
            }
            SearchCriteria::Special(_) => {
                let titles = base
                    .episodes
                    .iter()
                    .filter_map(|e| e.title.as_deref())
                    .filter(|t| !t.trim().is_empty())
                    .map(clean_scene_title);
                for title in titles {
                    chain.add(self.paged_requests(&with("Episode", format!("%{title}%"))));
                }
            }
        }
        chain
    }

    fn add_episode_fallbacks(
        &self,
        chain: &mut RequestChain,
        episodes: &[SearchEpisodeInfo],
        with: &dyn Fn(&str, String) -> BroadcastheNetTorrentQuery,
    ) {
        for ep in episodes {
            let name = format!("S{:02}E{:02}", ep.season_number, ep.episode_number);
            chain.add(self.paged_requests(&with("Episode", name)));
        }
    }

    /// Upstream `GetPagedRequests`: one JSON-RPC `getTorrents` call per page.
    fn paged_requests(&self, query: &BroadcastheNetTorrentQuery) -> PageableRequest {
        let api_key = Value::String(self.settings.api_key.clone());
        let body_query = query.to_json(true);
        let summary_query = query.to_json(false);
        (0..self.max_pages)
            .map(|page| {
                let offset = page * self.page_size;
                let body = format!(
                    r#"{{"jsonrpc":"2.0","method":"getTorrents","params":[{api_key},{body_query},{},{offset}],"id":"{}"}}"#,
                    self.page_size,
                    rpc_id()
                );
                let mut req = IndexerRequest::post(self.settings.base_url.clone(), body);
                req.content_type = Some("application/json".to_string());
                req.suppress_http_error = true;
                // Upstream's summary includes the API key; it is redacted here.
                req.content_summary = Some(format!(
                    r#"getTorrents("(removed)", {summary_query}, {}, {offset})"#,
                    self.page_size
                ));
                req
            })
            .collect()
    }
}

fn series_parameters(base: &SearchCriteriaBase) -> Option<BroadcastheNetTorrentQuery> {
    if base.series.tvdb_id != 0 {
        return Some(BroadcastheNetTorrentQuery {
            tvdb: Some(base.series.tvdb_id.to_string()),
            ..Default::default()
        });
    }
    if base.series.tv_rage_id != 0 {
        return Some(BroadcastheNetTorrentQuery {
            tvrage: Some(base.series.tv_rage_id.to_string()),
            ..Default::default()
        });
    }
    None
}

fn distinct_seasons(episodes: &[SearchEpisodeInfo]) -> Vec<i32> {
    let mut out = Vec::new();
    for e in episodes {
        if !out.contains(&e.season_number) {
            out.push(e.season_number);
        }
    }
    out
}

/// Upstream `JsonRpcRequestBuilder.CreateNextId`: 8 hex characters.
fn rpc_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default(),
    );
    format!("{:08x}", h.finish() as u32)
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

static PROTOCOL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("^https?:").unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// JSON object values in document order (upstream deserialises into a
/// `Dictionary`, which keeps insertion order). Also accepts an array, which
/// PHP emits for an empty map.
struct OrderedValues(Vec<Value>);

impl<'de> Deserialize<'de> for OrderedValues {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OrderedValues;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map or list of torrents")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some((_, v)) = map.next_entry::<serde::de::IgnoredAny, Value>()? {
                    out.push(v);
                }
                Ok(OrderedValues(out))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = seq.next_element::<Value>()? {
                    out.push(v);
                }
                Ok(OrderedValues(out))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Deserialize)]
struct RpcResponse {
    #[serde(default)]
    result: Option<RpcResult>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Deserialize)]
struct RpcResult {
    #[serde(default, alias = "Torrents")]
    torrents: Option<OrderedValues>,
    #[serde(default, alias = "Results")]
    results: Option<Value>,
}

const LIMIT_MESSAGE: &str = "Cannot do more than 150 API requests per hour.";

/// Upstream `BroadcastheNetParser.ParseResponse`.
pub fn parse_response(
    request: &IndexerRequest,
    response: &HttpResponse,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    match response.status {
        401 => {
            return Err(IndexerError::Auth(
                "API Key invalid or not authorized".to_string(),
            ))
        }
        404 => {
            return Err(IndexerError::Other(
                "Indexer API call returned NotFound, the Indexer API may have changed.".to_string(),
            ))
        }
        503 => return Err(IndexerError::RequestLimitReached { retry_after: None }),
        429 => {
            return Err(IndexerError::RequestLimitReached {
                retry_after: response.retry_after,
            })
        }
        200 => {}
        status => {
            return Err(IndexerError::HttpStatus {
                status,
                message: format!("Indexer API call returned an unexpected StatusCode [{status}]"),
            })
        }
    }

    if response
        .content_type
        .as_deref()
        .is_some_and(|ct| ct.contains("text/html"))
    {
        return Err(IndexerError::Other(
            "Indexer responded with html content. Site is likely blocked or unavailable."
                .to_string(),
        ));
    }

    if response
        .content
        .to_lowercase()
        .contains("call limit exceeded")
    {
        tracing::debug!("{LIMIT_MESSAGE}");
        return Err(IndexerError::RequestLimitReached { retry_after: None });
    }

    if response.content == "Query execution was interrupted" {
        return Err(IndexerError::Other(
            "Indexer API returned an internal server error".to_string(),
        ));
    }

    let rpc: RpcResponse =
        serde_json::from_str(&response.content).map_err(|e| IndexerError::Parse(e.to_string()))?;

    let result = match (rpc.error, rpc.result) {
        (None, Some(result)) => result,
        (error, _) => {
            return Err(IndexerError::Other(format!(
                "Indexer API call returned an error [{}]",
                error.map(|e| e.to_string()).unwrap_or_default()
            )))
        }
    };

    let Some(torrents) = result.torrents else {
        return Ok(Vec::new());
    };
    if as_i64(result.results.as_ref()) == Some(0) {
        return Ok(Vec::new());
    }

    let protocol = format!("{}:", request.scheme());
    let mut out = Vec::new();
    for torrent in torrents.0 {
        let Some(obj) = torrent.as_object() else {
            continue;
        };
        out.push(parse_torrent(obj, &protocol));
    }
    Ok(out)
}

fn parse_torrent(obj: &serde_json::Map<String, Value>, protocol: &str) -> ReleaseInfo {
    let s = |name: &str| as_string(field(obj, name));
    let torrent_id = s("TorrentID").unwrap_or_default();
    let group_id = s("GroupID").unwrap_or_default();
    let seeders = as_i32(field(obj, "Seeders"));
    let leechers = as_i32(field(obj, "Leechers"));
    let origin = s("Origin");
    let tags: Vec<String> = field(obj, "Tags")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|t| t.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let mut flags = IndexerFlags::FREELEECH;
    match origin.as_deref().map(str::to_uppercase).as_deref() {
        Some("INTERNAL") => flags |= IndexerFlags::INTERNAL,
        Some("SCENE") => flags |= IndexerFlags::SCENE,
        _ => {}
    }
    if tags.iter().any(|t| t == "Subtitles") {
        flags |= IndexerFlags::SUBTITLES;
    }

    let download_url = s("DownloadURL").unwrap_or_default();
    let imdb_id = s("ImdbID")
        .filter(|i| !i.trim().is_empty())
        .and_then(|i| i.trim().parse::<i64>().ok())
        .filter(|i| *i > 0)
        .map(format_imdb);

    ReleaseInfo {
        guid: format!("BTN-{torrent_id}"),
        info_url: Some(format!(
            "{protocol}//broadcasthe.net/torrents.php?id={group_id}&torrentid={torrent_id}"
        )),
        download_url: PROTOCOL.replace(&download_url, protocol).into_owned(),
        title: s("ReleaseName").unwrap_or_default().replace('\\', ""),
        info_hash: s("InfoHash"),
        size: as_i64(field(obj, "Size")).unwrap_or(0),
        seeders,
        peers: match (leechers, seeders) {
            (Some(l), Some(s)) => Some(l + s),
            _ => None,
        },
        publish_date: from_unix(as_i64(field(obj, "Time")).unwrap_or(0)),
        origin,
        source: s("Source"),
        container: s("Container"),
        codec: s("Codec"),
        resolution: s("Resolution"),
        indexer_flags: flags,
        tvdb_id: as_i32(field(obj, "TvdbID")).filter(|v| *v > 0).unwrap_or(0),
        tv_rage_id: as_i32(field(obj, "TvrageID"))
            .filter(|v| *v > 0)
            .unwrap_or(0),
        imdb_id,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// Indexer
// ---------------------------------------------------------------------------

/// The BroadcasTheNet indexer (upstream `BroadcastheNet`).
pub struct BroadcastheNet {
    definition: IndexerDefinition,
    settings: BroadcastheNetSettings,
    fetcher: Fetcher,
    last_rss_release: Mutex<Option<ReleaseInfo>>,
}

impl BroadcastheNet {
    pub fn new(
        definition: IndexerDefinition,
        settings: BroadcastheNetSettings,
    ) -> Result<Self, IndexerError> {
        Ok(Self {
            definition,
            settings,
            fetcher: Fetcher::new(crate::common::http_client()?, RATE_LIMIT),
            last_rss_release: Mutex::new(None),
        })
    }

    /// Replaces the HTTP client.
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.fetcher.set_client(client);
        self
    }

    /// Overrides the minimum delay between requests (default 5s).
    pub fn with_rate_limit(mut self, rate_limit: Duration) -> Self {
        self.fetcher.set_rate_limit(rate_limit);
        self
    }

    pub fn settings(&self) -> &BroadcastheNetSettings {
        &self.settings
    }

    /// Sets the newest release of the previous RSS sync (upstream
    /// `IndexerStatusService.GetLastRssSyncReleaseInfo`). Its `BTN-<id>`
    /// guid narrows the next recent-feed query.
    pub fn set_last_rss_sync_release(&self, release: Option<ReleaseInfo>) {
        if let Ok(mut guard) = self.last_rss_release.lock() {
            *guard = release;
        }
    }

    /// The newest release seen by the last RSS sync, for persisting
    /// (upstream `UpdateRssSyncStatus`).
    pub fn last_rss_sync_release(&self) -> Option<ReleaseInfo> {
        self.last_rss_release.lock().ok().and_then(|g| g.clone())
    }

    /// Upstream `GetRequestGenerator`.
    pub fn request_generator(&self) -> BroadcastheNetRequestGenerator {
        let mut generator = BroadcastheNetRequestGenerator::new(self.settings.clone());
        generator.last_recent_torrent_id = self
            .last_rss_sync_release()
            .and_then(|r| r.guid.replace("BTN-", "").parse::<i32>().ok());
        generator
    }

    async fn run(
        &self,
        chain: &RequestChain,
        recent: bool,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let last = if recent {
            self.last_rss_sync_release()
        } else {
            None
        };
        let state = recent.then_some(RecentState {
            last_release: last.as_ref(),
        });
        let mut releases = support::fetch_releases(
            &self.fetcher,
            chain,
            PAGE_SIZE,
            state,
            &self.definition.name,
            &parse_response,
        )
        .await?;
        support::apply_definition(&mut releases, &self.definition, DownloadProtocol::Torrent);
        if recent {
            if let Some(newest) = support::newest_release(&releases) {
                self.set_last_rss_sync_release(Some(newest));
            }
        }
        Ok(releases)
    }
}

#[async_trait]
impl Indexer for BroadcastheNet {
    fn name(&self) -> &str {
        "BroadcasTheNet"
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
        support::test_connection(&self.fetcher, &chain, &parse_response).await
    }
}
