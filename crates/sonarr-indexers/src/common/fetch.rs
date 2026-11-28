//! The HTTP side of upstream `HttpIndexerBase`: rate-limited request
//! execution with `HttpClient`'s error mapping, the paged fetch loop of
//! `FetchReleases` (paging limits, RSS-sync early stop, validity filter,
//! `CleanupReleases`) and `TestConnection`.
//!
//! Unlike upstream, failures are returned instead of being recorded in the
//! indexer status: the caller (core) records them and backs off (upstream
//! disables the indexer for the `Retry-After` time, or one hour, on
//! [`IndexerError::RequestLimitReached`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tokio::time::Instant;

use chrono::{DateTime, Utc};
use reqwest::header::{ACCEPT, CONTENT_TYPE, COOKIE, RETRY_AFTER};

use super::definition::IndexerDefinition;
use super::download::{DownloadRetry, ReleaseDownload};
use super::redact::redact;
use super::request::{HttpMethod, IndexerRequest, IndexerResponse, RequestChain};
use crate::{DownloadProtocol, IndexerError, ReleaseInfo};

/// Upstream `HttpIndexerBase.MaxNumResultsPerQuery`.
pub const MAX_NUM_RESULTS_PER_QUERY: usize = 1000;

/// Upstream `HttpIndexerBase.RateLimit` default: minimum time between two
/// requests to the same indexer.
pub const DEFAULT_RATE_LIMIT: Duration = Duration::from_secs(2);

/// Upstream `IndexerValidationNoRssFeedQueryAvailable`.
pub const NO_RSS_FEED_QUERY: &str = "No RSS feed query available. This may be an issue with the indexer or your indexer category settings.";
/// Upstream `IndexerValidationNoResultsInConfiguredCategories`.
pub const NO_RESULTS_IN_CATEGORIES: &str = "Query successful, but no results in the configured categories were returned from your indexer. This may be an issue with the indexer or your indexer category settings.";

/// Spaces out requests per key (upstream `RateLimitService`, keyed by the
/// indexer id). Share one instance between all indexers so the limit holds
/// even when indexer objects are recreated.
#[derive(Debug, Default)]
pub struct RateLimitService {
    next: Mutex<HashMap<String, Instant>>,
}

impl RateLimitService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Waits until `interval` has passed since the previous request with
    /// `key`, then records this one (upstream `WaitAndPulse`). A zero
    /// interval does not wait.
    pub async fn wait_and_pulse(&self, key: &str, interval: Duration) {
        if interval.is_zero() {
            return;
        }
        let wait = {
            let Ok(mut next) = self.next.lock() else {
                return;
            };
            let now = Instant::now();
            let at = next.get(key).copied().filter(|at| *at > now).unwrap_or(now);
            next.insert(key.to_string(), at + interval);
            at.saturating_duration_since(now)
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}

/// Parses a `Retry-After` header: delay seconds or an HTTP date (upstream
/// `TooManyRequestsException`).
pub(crate) fn parse_retry_after(value: &str, now: DateTime<Utc>) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<i64>() {
        return u64::try_from(seconds).ok().map(Duration::from_secs);
    }
    let date = DateTime::parse_from_rfc2822(value)
        .or_else(|_| DateTime::parse_from_rfc3339(value))
        .ok()?;
    (date.with_timezone(&Utc) - now).to_std().ok()
}

/// Upstream `HttpException` for an error status (429 becomes
/// [`IndexerError::RequestLimitReached`], upstream's
/// `TooManyRequestsException`). The URL in the message is redacted.
pub(crate) fn http_error(
    request: &IndexerRequest,
    status: u16,
    retry_after: Option<Duration>,
) -> IndexerError {
    if status == 429 {
        return IndexerError::RequestLimitReached { retry_after };
    }
    let reason = reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .unwrap_or("Unknown");
    IndexerError::HttpStatus {
        status,
        message: format!(
            "HTTP request failed: [{status}:{reason}] [{}] at [{}]",
            request.method.as_str(),
            request.redacted_url()
        ),
    }
}

/// Executes one request without rate limiting (upstream
/// `HttpClient.ExecuteAsync`). Error statuses fail with
/// [`IndexerError::HttpStatus`] / [`IndexerError::RequestLimitReached`]
/// unless the request suppresses HTTP errors. Transport errors never carry
/// the URL, which may hold credentials.
pub async fn execute(
    client: &reqwest::Client,
    request: &IndexerRequest,
) -> Result<IndexerResponse, IndexerError> {
    let mut builder = match request.method {
        HttpMethod::Get => client.get(&request.url),
        HttpMethod::Post => client.post(&request.url),
    };
    if let Some(accept) = &request.accept {
        builder = builder.header(ACCEPT, accept);
    }
    if let Some(content_type) = &request.content_type {
        builder = builder.header(CONTENT_TYPE, content_type);
    }
    if let Some((user, pass)) = &request.basic_auth {
        builder = builder.basic_auth(user, Some(pass));
    }
    if !request.cookies.is_empty() {
        let cookie = request
            .cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        builder = builder.header(COOKIE, cookie);
    }
    if let Some(body) = &request.body {
        builder = builder.body(body.clone());
    }

    let response = builder
        .send()
        .await
        .map_err(|e| IndexerError::Http(e.without_url()))?;
    let status = response.status().as_u16();
    let headers = response.headers();
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let retry_after = headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| parse_retry_after(v, Utc::now()));
    let bytes = response
        .bytes()
        .await
        .map_err(|e| IndexerError::Http(e.without_url()))?;
    let content = String::from_utf8_lossy(&bytes)
        .trim_start_matches('\u{feff}')
        .to_string();

    if !request.suppress_http_error && status >= 400 {
        tracing::warn!("HTTP Error - {}: {}", status, request.redacted_url());
        return Err(http_error(request, status, retry_after));
    }

    Ok(IndexerResponse {
        request: request.clone(),
        status,
        content_type,
        content,
        retry_after,
    })
}

/// The state and HTTP plumbing every indexer shares (upstream
/// `HttpIndexerBase` + `IndexerBase`): the definition, HTTP client, the
/// per-indexer rate limit and the RSS-sync position.
#[derive(Debug)]
pub struct HttpIndexerBase {
    definition: IndexerDefinition,
    client: reqwest::Client,
    protocol: DownloadProtocol,
    rate_limit: Mutex<Duration>,
    rate_limits: Arc<RateLimitService>,
    last_rss_release: Mutex<Option<ReleaseInfo>>,
    /// Release downloads handle redirects themselves (magnet detection).
    download_client: OnceLock<reqwest::Client>,
    download_retry: Mutex<DownloadRetry>,
}

impl HttpIndexerBase {
    /// A base with the default 2s rate limit and its own
    /// [`RateLimitService`].
    pub fn new(
        definition: IndexerDefinition,
        client: reqwest::Client,
        protocol: DownloadProtocol,
    ) -> Self {
        Self {
            definition,
            client,
            protocol,
            rate_limit: Mutex::new(DEFAULT_RATE_LIMIT),
            rate_limits: Arc::new(RateLimitService::new()),
            last_rss_release: Mutex::new(None),
            download_client: OnceLock::new(),
            download_retry: Mutex::new(DownloadRetry::default()),
        }
    }

    /// Retry timing of [`HttpIndexerBase::download`] (tests shorten it).
    pub fn set_download_retry(&self, retry: DownloadRetry) {
        if let Ok(mut r) = self.download_retry.lock() {
            *r = retry;
        }
    }

    /// Fetches a release file (upstream: the download client executing
    /// `GetDownloadRequest(link)`); see [`super::download`]. Not rate
    /// limited here: upstream's `DownloadService` spaces grabs per host,
    /// which is core's job.
    pub async fn download(
        &self,
        request: &IndexerRequest,
    ) -> Result<ReleaseDownload, IndexerError> {
        let client = match self.download_client.get() {
            Some(client) => client,
            None => {
                let built = super::client_builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|e| IndexerError::Http(e.without_url()))?;
                self.download_client.get_or_init(|| built)
            }
        };
        let retry = self.download_retry.lock().map(|r| *r).unwrap_or_default();
        super::download::download(client, retry, request, self.protocol).await
    }

    /// Uses `interval` as the minimum time between requests.
    pub fn with_rate_limit(self, interval: Duration) -> Self {
        self.set_rate_limit(interval);
        self
    }

    /// Shares request timings with other indexers (see
    /// [`RateLimitService`]).
    pub fn with_rate_limit_service(mut self, service: Arc<RateLimitService>) -> Self {
        self.rate_limits = service;
        self
    }

    pub fn definition(&self) -> &IndexerDefinition {
        &self.definition
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub fn protocol(&self) -> DownloadProtocol {
        self.protocol
    }

    /// Minimum time between two requests to this indexer (zero disables
    /// rate limiting, e.g. in tests).
    pub fn set_rate_limit(&self, interval: Duration) {
        if let Ok(mut r) = self.rate_limit.lock() {
            *r = interval;
        }
    }

    pub fn rate_limit(&self) -> Duration {
        self.rate_limit
            .lock()
            .map(|r| *r)
            .unwrap_or(DEFAULT_RATE_LIMIT)
    }

    /// The newest release seen by the last RSS sync (upstream
    /// `IndexerStatus.LastRssSyncReleaseInfo`).
    pub fn last_rss_sync_release(&self) -> Option<ReleaseInfo> {
        self.last_rss_release.lock().ok().and_then(|g| g.clone())
    }

    /// Restores the RSS-sync position (e.g. from the indexer status table).
    pub fn set_last_rss_sync_release(&self, release: Option<ReleaseInfo>) {
        if let Ok(mut g) = self.last_rss_release.lock() {
            *g = release;
        }
    }

    /// Upstream `FetchIndexerResponse`: waits for the rate limit, then
    /// executes the request.
    pub async fn execute(&self, request: &IndexerRequest) -> Result<IndexerResponse, IndexerError> {
        self.rate_limits
            .wait_and_pulse(&self.definition.id.to_string(), self.rate_limit())
            .await;
        match &request.content_summary {
            Some(summary) => tracing::debug!(
                "Downloading Feed {} {} ({})",
                request.method.as_str(),
                request.redacted_url(),
                redact(summary)
            ),
            None => tracing::debug!(
                "Downloading Feed {} {}",
                request.method.as_str(),
                request.redacted_url()
            ),
        }
        execute(&self.client, request).await
    }

    /// Upstream `FetchPage`: fetches and parses one page.
    pub async fn fetch_page<P>(
        &self,
        request: &IndexerRequest,
        parse: &P,
    ) -> Result<Vec<ReleaseInfo>, IndexerError>
    where
        P: Fn(&IndexerResponse) -> Result<Vec<ReleaseInfo>, IndexerError> + Sync,
    {
        let response = self.execute(request).await?;
        parse(&response).inspect_err(|_| {
            let sample: String = response.content.chars().take(1024).collect();
            tracing::trace!(
                "Unexpected Response content ({} bytes): {}",
                response.content.len(),
                redact(&sample)
            );
        })
    }

    fn is_valid_release(&self, release: &ReleaseInfo) -> bool {
        if release.title.trim().is_empty() {
            tracing::trace!(
                "Invalid Release: '{}' from indexer: {}. No title provided.",
                release.info_url.as_deref().map(redact).unwrap_or_default(),
                self.definition.name
            );
            return false;
        }
        if release.download_url.trim().is_empty() {
            tracing::trace!(
                "Invalid Release: '{}' from indexer: {}. No Download URL provided.",
                release.title,
                self.definition.name
            );
            return false;
        }
        true
    }

    /// Upstream `HttpIndexerBase.FetchReleases` + `CleanupReleases`.
    ///
    /// Tiers run in order until one yields releases. Pages of a query are
    /// fetched while they are full (`page_size` releases; 0 = no paging)
    /// and fewer than [`MAX_NUM_RESULTS_PER_QUERY`] were collected. For an
    /// RSS sync (`is_recent`), paging stops at the first page that reaches
    /// the release recorded by the previous sync, a gap is logged when it
    /// was not reached, and the newest release fetched becomes the new
    /// [`HttpIndexerBase::last_rss_sync_release`].
    pub async fn fetch_releases<P>(
        &self,
        chain: &RequestChain,
        page_size: usize,
        is_recent: bool,
        parse: &P,
    ) -> Result<Vec<ReleaseInfo>, IndexerError>
    where
        P: Fn(&IndexerResponse) -> Result<Vec<ReleaseInfo>, IndexerError> + Sync,
    {
        let result = self
            .fetch_releases_inner(chain, page_size, is_recent, parse)
            .await;
        match result {
            Ok(releases) => Ok(self.definition.cleanup_releases(releases, self.protocol)),
            Err(e) => {
                log_fetch_error(&self.definition.name, &e);
                Err(e)
            }
        }
    }

    async fn fetch_releases_inner<P>(
        &self,
        chain: &RequestChain,
        page_size: usize,
        is_recent: bool,
        parse: &P,
    ) -> Result<Vec<ReleaseInfo>, IndexerError>
    where
        P: Fn(&IndexerResponse) -> Result<Vec<ReleaseInfo>, IndexerError> + Sync,
    {
        let last_release = if is_recent {
            self.last_rss_sync_release()
        } else {
            None
        };
        let mut releases: Vec<ReleaseInfo> = Vec::new();
        let mut fully_updated = false;

        for tier in 0..chain.tiers() {
            for pageable in chain.tier(tier) {
                let mut paged: Vec<ReleaseInfo> = Vec::new();

                for request in pageable {
                    let page = self.fetch_page(request, parse).await?;
                    let page_len = page.len();
                    let oldest = page.iter().map(|r| r.publish_date).min();
                    let reached_last = last_release.as_ref().is_some_and(|last| {
                        page.iter().any(|r| r.download_url == last.download_url)
                    });
                    paged.extend(page);

                    if is_recent && page_len > 0 {
                        let Some(last) = last_release.as_ref() else {
                            fully_updated = true;
                            break;
                        };
                        let oldest = oldest.unwrap_or(last.publish_date);
                        if oldest < last.publish_date || reached_last {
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

                    let full_page = page_size != 0 && page_len >= page_size;
                    if !full_page {
                        break;
                    }
                }

                releases.extend(paged.into_iter().filter(|r| self.is_valid_release(r)));
            }

            if !releases.is_empty() {
                break;
            }
        }

        if is_recent && !releases.is_empty() {
            if let (false, Some(last)) = (fully_updated, last_release.as_ref()) {
                let gap_end = releases
                    .iter()
                    .map(|r| r.publish_date)
                    .min()
                    .unwrap_or(last.publish_date);
                tracing::warn!(
                    "Indexer {} rss sync didn't cover the period between {} and {} UTC. Search may be required.",
                    self.definition.name,
                    last.publish_date.format("%Y-%m-%d %H:%M:%S"),
                    gap_end.format("%Y-%m-%d %H:%M:%S")
                );
            }
            let newest = releases.iter().max_by_key(|r| r.publish_date).cloned();
            self.set_last_rss_sync_release(newest);
        }

        Ok(releases)
    }

    /// Upstream `HttpIndexerBase.TestConnection`: fetches the first page of
    /// the recent feed and requires at least one release. Errors carry
    /// upstream's validation messages (see [`map_test_error`]).
    pub async fn test_connection<P>(
        &self,
        recent: &RequestChain,
        parse: &P,
    ) -> Result<(), IndexerError>
    where
        P: Fn(&IndexerResponse) -> Result<Vec<ReleaseInfo>, IndexerError> + Sync,
    {
        let Some(first) = recent.first_request() else {
            return Err(IndexerError::Other(NO_RSS_FEED_QUERY.into()));
        };
        let releases = self
            .fetch_page(first, parse)
            .await
            .map_err(map_test_error)?;
        if releases.is_empty() {
            return Err(IndexerError::Other(NO_RESULTS_IN_CATEGORIES.into()));
        }
        Ok(())
    }
}

fn log_fetch_error(name: &str, error: &IndexerError) {
    match error {
        IndexerError::RequestLimitReached { retry_after } => tracing::warn!(
            "API Request Limit reached for {}. Retry after {:?}",
            name,
            retry_after
        ),
        IndexerError::Auth(_) => tracing::warn!("Invalid API Key for {}", name),
        IndexerError::HttpStatus { status, .. } if *status >= 500 => tracing::warn!(
            "Unable to connect to {}. Indexer's server is unavailable. Try again later. {}",
            name,
            error
        ),
        IndexerError::Http(e) if e.is_timeout() => tracing::warn!(
            "Unable to connect to indexer {}, possibly due to a timeout. {}",
            name,
            error
        ),
        _ => tracing::warn!("{}: {}", name, error),
    }
}

/// Maps a failure of a test request to the error `Indexer::test` reports,
/// with upstream's `TestConnection` validation messages.
pub fn map_test_error(error: IndexerError) -> IndexerError {
    match error {
        IndexerError::Auth(message) => {
            tracing::warn!(
                "Indexer returned result for RSS URL, API Key appears to be invalid: {}",
                message
            );
            IndexerError::Auth("Invalid API Key".into())
        }
        e @ IndexerError::RequestLimitReached { .. } => {
            tracing::warn!("Request limit reached: {}", e);
            e
        }
        IndexerError::UnsupportedFeed(message) => {
            tracing::warn!("Indexer feed is not supported: {}", message);
            IndexerError::UnsupportedFeed(format!("Indexer feed is not supported: {message}"))
        }
        IndexerError::HttpStatus { status, message } if status >= 500 => {
            tracing::warn!("Unable to connect to indexer: {}", message);
            IndexerError::HttpStatus {
                status,
                message: format!(
                    "Unable to connect to indexer, indexer's server is unavailable. Try again later. {message}."
                ),
            }
        }
        IndexerError::HttpStatus { status, message } if status == 401 || status == 403 => {
            tracing::warn!("Unable to connect to indexer: {}", message);
            IndexerError::Auth(format!(
                "Unable to connect to indexer, invalid credentials. {message}."
            ))
        }
        IndexerError::HttpStatus { status, message } => {
            tracing::warn!("Unable to connect to indexer: {}", message);
            IndexerError::HttpStatus {
                status,
                message: format!(
                    "Unable to connect to indexer: {message}. Check the log surrounding this error for details"
                ),
            }
        }
        e @ IndexerError::Http(_) => {
            tracing::warn!("Unable to connect to indexer: {}", e);
            e
        }
        e @ IndexerError::Unsupported(_) => e,
        e => {
            tracing::warn!("Unable to connect to indexer: {}", e);
            IndexerError::Other(format!(
                "Unable to connect to indexer: {e}. Check the log surrounding this error for details"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after() {
        let now = Utc::now();
        assert_eq!(
            parse_retry_after("300", now),
            Some(Duration::from_secs(300))
        );
        let later = (now + chrono::Duration::seconds(120)).to_rfc2822();
        let d = parse_retry_after(&later, now).unwrap();
        assert!(d.as_secs() >= 119 && d.as_secs() <= 120);
        assert_eq!(parse_retry_after("soon", now), None);
        assert_eq!(
            parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT", now),
            None
        );
    }

    #[test]
    fn http_errors_are_redacted() {
        let req = IndexerRequest::rss("http://x/api?t=search&apikey=secret");
        let e = http_error(&req, 500, None);
        assert!(matches!(e, IndexerError::HttpStatus { status: 500, .. }));
        assert!(!e.to_string().contains("secret"), "{e}");
        assert!(matches!(
            http_error(&req, 429, Some(Duration::from_secs(5))),
            IndexerError::RequestLimitReached {
                retry_after: Some(_)
            }
        ));
    }

    #[tokio::test]
    async fn rate_limit_spaces_requests_per_key() {
        let interval = Duration::from_millis(300);
        let service = RateLimitService::new();
        let start = Instant::now();
        service.wait_and_pulse("1", interval).await;
        service.wait_and_pulse("2", interval).await;
        assert!(start.elapsed() < Duration::from_millis(200));
        service.wait_and_pulse("1", interval).await;
        assert!(start.elapsed() >= interval);
        let before = Instant::now();
        service.wait_and_pulse("1", Duration::ZERO).await;
        assert!(before.elapsed() < Duration::from_millis(200));
    }
}
