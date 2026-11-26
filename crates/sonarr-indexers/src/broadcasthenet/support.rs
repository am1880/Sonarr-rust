//! Plumbing shared by the BroadcasTheNet, HDBits and FileList indexers: the
//! parts of upstream `HttpIndexerBase`, `IndexerPageableRequestChain`,
//! `HttpUri` and `SeedCriteriaSettings` these JSON-API trackers need.
//!
//! Lives here (and is re-exported by `hdbits` and `filelist`) because the
//! three modules are maintained together; it can move to `common` later.

use std::collections::HashSet;
use std::fmt;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::{DownloadProtocol, IndexerError, ReleaseInfo};

/// Upstream `IndexerDefaults.MINIMUM_SEEDERS`.
pub const MINIMUM_SEEDERS: i32 = 1;

/// Upstream `HttpIndexerBase.MaxNumResultsPerQuery`.
const MAX_NUM_RESULTS_PER_QUERY: usize = 1000;

/// Upstream `HttpIndexerBase.RateLimit` default.
pub(crate) const DEFAULT_RATE_LIMIT: Duration = Duration::from_secs(2);

/// The definition-level fields copied onto every release (upstream
/// `IndexerDefinition` as used by `IndexerBase.CleanupReleases`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexerDefinition {
    pub id: i32,
    pub name: String,
    pub priority: i32,
    pub season_search_maximum_single_episode_age: i32,
}

/// A settings validation failure (FluentValidation `ValidationFailure`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationFailure {
    /// camelCase settings property name (`""` for object-level rules).
    pub property_name: String,
    pub message: String,
    /// Upstream `.AsWarning()` rules: reported, but do not block saving.
    pub is_warning: bool,
}

impl ValidationFailure {
    pub(crate) fn error(property: &str, message: impl Into<String>) -> Self {
        Self {
            property_name: property.to_string(),
            message: message.into(),
            is_warning: false,
        }
    }

    fn warning(property: &str, message: impl Into<String>) -> Self {
        Self {
            property_name: property.to_string(),
            message: message.into(),
            is_warning: true,
        }
    }
}

/// Upstream `SeedCriteriaSettings` (stored as the `seedCriteria` object).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeedCriteriaSettings {
    pub seed_ratio: Option<f64>,
    /// Minutes.
    pub seed_time: Option<i32>,
    pub season_pack_seed_goal: i32,
    pub season_pack_seed_ratio: Option<f64>,
    /// Minutes.
    pub season_pack_seed_time: Option<i32>,
}

impl SeedCriteriaSettings {
    /// Upstream `SeedCriteriaSettingsValidator` (all rules are warnings).
    pub fn validate(
        &self,
        seed_ratio_minimum: f64,
        seed_time_minimum: i32,
        season_pack_seed_time_minimum: i32,
    ) -> Vec<ValidationFailure> {
        let mut out = Vec::new();
        let gt_zero = "Should be greater than zero";
        if self.seed_ratio.is_some_and(|r| r <= 0.0) {
            out.push(ValidationFailure::warning(
                "seedCriteria.seedRatio",
                gt_zero,
            ));
        }
        if self.seed_time.is_some_and(|t| t <= 0) {
            out.push(ValidationFailure::warning("seedCriteria.seedTime", gt_zero));
        }
        if self.season_pack_seed_ratio.is_some_and(|r| r <= 0.0) {
            out.push(ValidationFailure::warning(
                "seedCriteria.seasonPackSeedRatio",
                gt_zero,
            ));
        }
        if self.season_pack_seed_time.is_some_and(|t| t <= 0) {
            out.push(ValidationFailure::warning(
                "seedCriteria.seasonPackSeedTime",
                gt_zero,
            ));
        }
        if seed_ratio_minimum != 0.0 {
            let msg = format!("Under {seed_ratio_minimum} leads to H&R");
            if self
                .seed_ratio
                .is_some_and(|r| r > 0.0 && r < seed_ratio_minimum)
            {
                out.push(ValidationFailure::warning("seedCriteria.seedRatio", &msg));
            }
            if self
                .season_pack_seed_ratio
                .is_some_and(|r| r > 0.0 && r < seed_ratio_minimum)
            {
                out.push(ValidationFailure::warning(
                    "seedCriteria.seasonPackSeedRatio",
                    msg,
                ));
            }
        }
        if seed_time_minimum != 0
            && self
                .seed_time
                .is_some_and(|t| t > 0 && t < seed_time_minimum)
        {
            out.push(ValidationFailure::warning(
                "seedCriteria.seedTime",
                format!("Under {seed_time_minimum} leads to H&R"),
            ));
        }
        if season_pack_seed_time_minimum != 0
            && self
                .season_pack_seed_time
                .is_some_and(|t| t > 0 && t < season_pack_seed_time_minimum)
        {
            out.push(ValidationFailure::warning(
                "seedCriteria.seasonPackSeedTime",
                format!("Under {season_pack_seed_time_minimum} leads to H&R"),
            ));
        }
        out
    }
}

/// Upstream `ValidRootUrl`: not empty, a valid absolute URL starting with http.
pub(crate) fn validate_root_url(property: &str, value: &str) -> Vec<ValidationFailure> {
    let mut out = Vec::new();
    if value.trim().is_empty() {
        out.push(ValidationFailure::error(property, "must not be empty"));
    }
    let valid = url::Url::parse(value).is_ok()
        && value
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("http"));
    if !valid {
        out.push(ValidationFailure::error(
            property,
            "must be valid URL that starts with http(s)://",
        ));
    }
    out
}

/// Deserializes `null` as the type's default (upstream settings may carry
/// explicit nulls).
pub(crate) fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

/// .NET `Uri.EscapeDataString`: percent-encodes everything except RFC 3986
/// unreserved characters.
pub fn escape_data_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Upstream `HttpUri.CombinePath(base, path).AddQueryParam(..)...`.
pub(crate) fn build_url(base_url: &str, path: &str, query: &[(&str, &str)]) -> String {
    let mut url = if path.trim().is_empty() {
        base_url.to_string()
    } else {
        format!(
            "{}/{}",
            base_url.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    };
    let mut sep = if url.contains('?') { '&' } else { '?' };
    for (k, v) in query {
        url.push(sep);
        url.push_str(&escape_data_string(k));
        url.push('=');
        url.push_str(&escape_data_string(v));
        sep = '&';
    }
    url
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// HTTP method of an [`IndexerRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
}

/// One HTTP request to an indexer (upstream `IndexerRequest`).
///
/// `Debug` hides the URL query, body and credentials, which can carry
/// passkeys or API keys.
#[derive(Clone, PartialEq, Eq)]
pub struct IndexerRequest {
    pub method: HttpMethod,
    pub url: String,
    pub accept: Option<String>,
    pub content_type: Option<String>,
    pub body: Option<String>,
    /// Upstream `HttpRequest.ContentSummary`: a short, credential-free
    /// description of the body.
    pub content_summary: Option<String>,
    pub basic_auth: Option<(String, String)>,
    /// Upstream `SuppressHttpError`: non-2xx responses are handed to the
    /// parser instead of failing the request.
    pub suppress_http_error: bool,
}

impl IndexerRequest {
    pub fn get(url: String) -> Self {
        Self {
            method: HttpMethod::Get,
            url,
            accept: None,
            content_type: None,
            body: None,
            content_summary: None,
            basic_auth: None,
            suppress_http_error: false,
        }
    }

    pub fn post(url: String, body: String) -> Self {
        Self {
            method: HttpMethod::Post,
            body: Some(body),
            ..Self::get(url)
        }
    }

    /// The URL's scheme (`"https"`), as used by BroadcasTheNet's parser.
    pub fn scheme(&self) -> &str {
        self.url.split(':').next().unwrap_or("https")
    }

    fn redacted_url(&self) -> &str {
        self.url.split('?').next().unwrap_or("")
    }
}

impl fmt::Debug for IndexerRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IndexerRequest")
            .field("method", &self.method)
            .field("url", &self.redacted_url())
            .field("content_summary", &self.content_summary)
            .finish_non_exhaustive()
    }
}

/// A series of page requests for one query (upstream
/// `IndexerPageableRequest`).
pub type PageableRequest = Vec<IndexerRequest>;

/// Tiers of pageable requests (upstream `IndexerPageableRequestChain`): the
/// next tier is only tried when the previous one returned nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestChain {
    tiers: Vec<Vec<PageableRequest>>,
}

impl Default for RequestChain {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestChain {
    pub fn new() -> Self {
        Self {
            tiers: vec![Vec::new()],
        }
    }

    /// Number of tiers (always at least one).
    pub fn tier_count(&self) -> usize {
        self.tiers.len()
    }

    /// The pageable requests in tier `index` (empty when out of range).
    pub fn tier(&self, index: usize) -> &[PageableRequest] {
        self.tiers.get(index).map(Vec::as_slice).unwrap_or(&[])
    }

    /// All pageable requests of every tier.
    pub fn all_tiers(&self) -> impl Iterator<Item = &PageableRequest> {
        self.tiers.iter().flatten()
    }

    pub fn tiers(&self) -> &[Vec<PageableRequest>] {
        &self.tiers
    }

    /// Adds a pageable request to the last tier (empty ones are skipped,
    /// like upstream's lazily empty enumerables they would yield nothing).
    pub(crate) fn add(&mut self, pageable: PageableRequest) {
        if pageable.is_empty() {
            return;
        }
        if let Some(last) = self.tiers.last_mut() {
            last.push(pageable);
        }
    }

    /// Starts a new tier unless the last one is still empty.
    pub(crate) fn add_tier(&mut self) {
        if self.tiers.last().is_some_and(|t| !t.is_empty()) {
            self.tiers.push(Vec::new());
        }
    }
}

// ---------------------------------------------------------------------------
// HTTP execution
// ---------------------------------------------------------------------------

/// A received HTTP response, as handed to the parsers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub content: String,
    pub retry_after: Option<Duration>,
}

/// Executes requests with a per-indexer rate limit (upstream
/// `HttpClient` + `RateLimitService`).
pub(crate) struct Fetcher {
    client: reqwest::Client,
    rate_limit: Duration,
    last_request: tokio::sync::Mutex<Option<Instant>>,
}

impl Fetcher {
    pub(crate) fn new(client: reqwest::Client, rate_limit: Duration) -> Self {
        Self {
            client,
            rate_limit,
            last_request: tokio::sync::Mutex::new(None),
        }
    }

    pub(crate) fn set_client(&mut self, client: reqwest::Client) {
        self.client = client;
    }

    pub(crate) fn set_rate_limit(&mut self, rate_limit: Duration) {
        self.rate_limit = rate_limit;
    }

    pub(crate) async fn execute(&self, req: &IndexerRequest) -> Result<HttpResponse, IndexerError> {
        {
            let mut last = self.last_request.lock().await;
            if let Some(prev) = *last {
                let next = prev + self.rate_limit;
                let now = Instant::now();
                if next > now {
                    tokio::time::sleep(next - now).await;
                }
            }
            *last = Some(Instant::now());
        }

        tracing::debug!(
            method = ?req.method,
            url = req.redacted_url(),
            "Downloading Feed"
        );

        let mut builder = match req.method {
            HttpMethod::Get => self.client.get(&req.url),
            HttpMethod::Post => self.client.post(&req.url),
        };
        if let Some(accept) = &req.accept {
            builder = builder.header(reqwest::header::ACCEPT, accept);
        }
        if let Some(ct) = &req.content_type {
            builder = builder.header(reqwest::header::CONTENT_TYPE, ct);
        }
        if let Some((user, pass)) = &req.basic_auth {
            builder = builder.basic_auth(user, Some(pass));
        }
        if let Some(body) = &req.body {
            builder = builder.body(body.clone());
        }

        let response = builder.send().await?;
        let status = response.status();
        let headers = response.headers().clone();
        let content_type = headers
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let retry_after = headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after);
        let bytes = response.bytes().await?;
        let content = String::from_utf8_lossy(&bytes)
            .trim_start_matches('\u{feff}')
            .to_string();

        if !req.suppress_http_error && status.as_u16() >= 400 {
            return Err(http_error(req, status.as_u16(), retry_after));
        }

        Ok(HttpResponse {
            status: status.as_u16(),
            content_type,
            content,
            retry_after,
        })
    }
}

/// Upstream `HttpClient` error mapping: 429 -> `TooManyRequestsException`
/// (request limit), any other error status -> `HttpException`.
pub(crate) fn http_error(
    req: &IndexerRequest,
    status: u16,
    retry_after: Option<Duration>,
) -> IndexerError {
    if status == 429 {
        return IndexerError::RequestLimitReached { retry_after };
    }
    let reason = reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .unwrap_or("");
    let method = match req.method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
    };
    IndexerError::HttpStatus {
        status,
        message: format!(
            "HTTP request failed: [{status}:{reason}] [{method}] at [{}]",
            req.redacted_url()
        ),
    }
}

/// Upstream `TooManyRequestsException`: seconds, or an HTTP date.
fn parse_retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if let Ok(secs) = value.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let date = DateTime::parse_from_rfc2822(value).ok()?;
    (date.with_timezone(&Utc) - Utc::now()).to_std().ok()
}

// ---------------------------------------------------------------------------
// Paging (upstream HttpIndexerBase.FetchReleases)
// ---------------------------------------------------------------------------

pub(crate) type ParseFn<'a> = dyn Fn(&IndexerRequest, &HttpResponse) -> Result<Vec<ReleaseInfo>, IndexerError>
    + Send
    + Sync
    + 'a;

/// What a recent-feed fetch knows about the previous RSS sync.
pub(crate) struct RecentState<'a> {
    pub last_release: Option<&'a ReleaseInfo>,
}

/// Runs a request chain like upstream `FetchReleases`: pages until a page
/// is short, the result cap is hit or (for RSS) the previous sync is
/// reached; stops at the first tier that yields releases. Returns valid,
/// guid-deduplicated releases.
pub(crate) async fn fetch_releases(
    fetcher: &Fetcher,
    chain: &RequestChain,
    page_size: usize,
    recent: Option<RecentState<'_>>,
    indexer_name: &str,
    parse: &ParseFn<'_>,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    let mut releases: Vec<ReleaseInfo> = Vec::new();
    let mut fully_updated = false;
    let last_release = recent.as_ref().and_then(|r| r.last_release);

    for tier in chain.tiers() {
        for pageable in tier {
            let mut paged: Vec<ReleaseInfo> = Vec::new();
            for request in pageable {
                let response = fetcher.execute(request).await?;
                let page = parse(request, &response).inspect_err(|_| {
                    tracing::trace!(
                        bytes = response.content.len(),
                        "Unexpected Response content"
                    );
                })?;
                let page_len = page.len();
                let oldest = page.iter().map(|r| r.publish_date).min();
                let hit_last = last_release
                    .is_some_and(|last| page.iter().any(|r| r.download_url == last.download_url));
                paged.extend(page);

                if recent.is_some() && page_len > 0 {
                    let Some(last) = last_release else {
                        fully_updated = true;
                        break;
                    };
                    let oldest = oldest.unwrap_or(last.publish_date);
                    if oldest < last.publish_date || hit_last {
                        fully_updated = true;
                        break;
                    }
                    if paged.len() >= MAX_NUM_RESULTS_PER_QUERY
                        && oldest < Utc::now() - chrono::Duration::hours(24)
                    {
                        fully_updated = false;
                        break;
                    }
                } else if paged.len() >= MAX_NUM_RESULTS_PER_QUERY {
                    break;
                }

                if !(page_size != 0 && page_len >= page_size) {
                    break;
                }
            }
            releases.extend(
                paged
                    .into_iter()
                    .filter(|r| is_valid_release(r, indexer_name)),
            );
        }
        if !releases.is_empty() {
            break;
        }
    }

    if recent.is_some() && !fully_updated && !releases.is_empty() {
        if let Some(last) = last_release {
            let gap_end = releases.iter().map(|r| r.publish_date).min();
            tracing::warn!(
                "Indexer {} rss sync didn't cover the period between {} and {} UTC. Search may be required.",
                indexer_name,
                last.publish_date,
                gap_end.unwrap_or(last.publish_date)
            );
        }
    }

    let mut seen = HashSet::new();
    releases.retain(|r| seen.insert(r.guid.clone()));
    Ok(releases)
}

fn is_valid_release(release: &ReleaseInfo, indexer_name: &str) -> bool {
    if release.title.trim().is_empty() {
        tracing::trace!(
            "Invalid Release: '{:?}' from indexer: {}. No title provided.",
            release.info_url,
            indexer_name
        );
        return false;
    }
    if release.download_url.trim().is_empty() {
        tracing::trace!(
            "Invalid Release: '{}' from indexer: {}. No Download URL provided.",
            release.title,
            indexer_name
        );
        return false;
    }
    true
}

/// Upstream `IndexerBase.CleanupReleases` (minus multi-language handling,
/// which needs the release parser and is left to the caller).
pub(crate) fn apply_definition(
    releases: &mut [ReleaseInfo],
    definition: &IndexerDefinition,
    protocol: DownloadProtocol,
) {
    for r in releases {
        r.indexer_id = definition.id;
        r.indexer = definition.name.clone();
        r.download_protocol = protocol;
        r.indexer_priority = definition.priority;
        r.season_search_maximum_single_episode_age =
            definition.season_search_maximum_single_episode_age;
    }
}

/// Newest release by publish date (upstream `UpdateRssSyncStatus` input).
pub(crate) fn newest_release(releases: &[ReleaseInfo]) -> Option<ReleaseInfo> {
    releases.iter().max_by_key(|r| r.publish_date).cloned()
}

/// Upstream `HttpIndexerBase.TestConnection`: fetch the first recent request
/// and require at least one release.
pub(crate) async fn test_connection(
    fetcher: &Fetcher,
    chain: &RequestChain,
    parse: &ParseFn<'_>,
) -> Result<(), IndexerError> {
    let Some(first) = chain.all_tiers().next().and_then(|p| p.first()) else {
        return Err(IndexerError::Other(
            "No RSS feed query available. This may be an issue with the indexer or your indexer category settings."
                .to_string(),
        ));
    };
    let response = fetcher.execute(first).await?;
    let releases = parse(first, &response)?;
    if releases.is_empty() {
        return Err(IndexerError::Other(
            "Query successful, but no results in the configured categories were returned from your indexer. This may be an issue with the indexer or your indexer category settings."
                .to_string(),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Lenient JSON (Newtonsoft-style conversions)
// ---------------------------------------------------------------------------

/// Case-insensitive property lookup (Newtonsoft matches names that way).
pub(crate) fn field<'a>(obj: &'a serde_json::Map<String, Value>, name: &str) -> Option<&'a Value> {
    obj.get(name).or_else(|| {
        obj.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

/// A number, or a string holding one; `None` for null/empty/invalid.
pub(crate) fn as_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => {
            let s = s.trim();
            s.parse::<i64>()
                .ok()
                .or_else(|| s.parse::<f64>().ok().map(|f| f as i64))
        }
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

pub(crate) fn as_i32(value: Option<&Value>) -> Option<i32> {
    as_i64(value).and_then(|v| i32::try_from(v).ok())
}

/// A string, or a number rendered as one; `None` for null.
pub(crate) fn as_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.to_string()),
        _ => None,
    }
}

/// A bool, or `0`/`1` / `"true"`/`"1"`.
pub(crate) fn as_bool(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => {
            let s = s.trim();
            s.eq_ignore_ascii_case("true") || s.parse::<i64>().is_ok_and(|v| v != 0)
        }
        _ => false,
    }
}

/// Parses a date the way Newtonsoft + `ToUniversalTime()` would: explicit
/// offsets are honoured, offset-less times are taken as host local time.
pub(crate) fn parse_date(value: &str) -> Option<DateTime<Utc>> {
    let value = value.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(value) {
        return Some(d.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%d %H:%M:%S%.f%z"] {
        if let Ok(d) = DateTime::parse_from_str(value, fmt) {
            return Some(d.with_timezone(&Utc));
        }
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d"] {
        let naive = NaiveDateTime::parse_from_str(value, fmt).ok().or_else(|| {
            chrono::NaiveDate::parse_from_str(value, fmt)
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        });
        if let Some(naive) = naive {
            return Some(local_to_utc(naive));
        }
    }
    None
}

/// .NET `DateTime.ToUniversalTime()` on an unspecified-kind value.
pub(crate) fn local_to_utc(naive: NaiveDateTime) -> DateTime<Utc> {
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&naive))
}

/// Unix seconds to UTC (0 when out of range).
pub(crate) fn from_unix(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap_or_default()
}

/// Upstream `$"tt{id:D7}"` for a numeric IMDb id.
pub(crate) fn format_imdb(id: i64) -> String {
    format!("tt{id:07}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_dotnet() {
        assert_eq!(escape_data_string("Series Title"), "Series%20Title");
        assert_eq!(escape_data_string("a&b=c/d~e"), "a%26b%3Dc%2Fd~e");
        assert_eq!(escape_data_string("é"), "%C3%A9");
    }

    #[test]
    fn builds_urls() {
        assert_eq!(
            build_url("https://hdbits.org/", "/details.php", &[("id", "1")]),
            "https://hdbits.org/details.php?id=1"
        );
        assert_eq!(
            build_url(
                "https://filelist.io",
                "download.php",
                &[("id", "1"), ("passkey", "a b")]
            ),
            "https://filelist.io/download.php?id=1&passkey=a%20b"
        );
    }

    #[test]
    fn add_tier_skips_when_last_is_empty() {
        let mut chain = RequestChain::new();
        chain.add_tier();
        assert_eq!(chain.tier_count(), 1);
        chain.add(vec![IndexerRequest::get("http://x".into())]);
        chain.add_tier();
        assert_eq!(chain.tier_count(), 2);
    }

    #[test]
    fn root_url_validation() {
        assert!(validate_root_url("baseUrl", "https://hdbits.org").is_empty());
        assert!(!validate_root_url("baseUrl", "ftp://hdbits.org").is_empty());
        assert!(!validate_root_url("baseUrl", "").is_empty());
    }

    #[test]
    fn seed_criteria_minimums() {
        let s = SeedCriteriaSettings {
            seed_ratio: Some(0.5),
            seed_time: Some(10),
            ..Default::default()
        };
        assert_eq!(s.validate(1.0, 24 * 60, 5 * 24 * 60).len(), 2);
        assert!(s.validate(0.0, 0, 0).is_empty());
        assert!(s.validate(0.0, 0, 0).iter().all(|f| f.is_warning));
    }

    #[test]
    fn lenient_values() {
        let v: Value = serde_json::json!({"A": "12", "b": 3, "c": "x"});
        let obj = v.as_object().unwrap();
        assert_eq!(as_i64(field(obj, "a")), Some(12));
        assert_eq!(as_string(field(obj, "B")).as_deref(), Some("3"));
        assert_eq!(as_i64(field(obj, "c")), None);
        assert!(as_bool(Some(&serde_json::json!(1))));
        assert!(!as_bool(Some(&serde_json::json!(0))));
    }

    #[test]
    fn parses_dates() {
        let d = parse_date("2015-04-04T20:30:46+0000").unwrap();
        assert_eq!(d.to_rfc3339(), "2015-04-04T20:30:46+00:00");
    }
}
