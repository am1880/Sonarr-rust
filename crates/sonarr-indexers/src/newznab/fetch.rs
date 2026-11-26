//! Request chains and the paged fetch loop, ported from upstream
//! `IndexerPageableRequestChain.cs` and `HttpIndexerBase.FetchReleases`.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::header::{ACCEPT, CONTENT_TYPE, RETRY_AFTER};

use super::rss::{redact_url, IndexerResponse};
use crate::{DownloadProtocol, IndexerError, ReleaseInfo};

/// Upstream `HttpAccept.Rss`.
pub(crate) const ACCEPT_RSS: &str = "application/rss+xml, text/rss+xml, application/xml, text/xml";

/// Upstream `HttpIndexerBase.MaxNumResultsPerQuery`.
pub const MAX_NUM_RESULTS_PER_QUERY: usize = 1000;

/// A single indexer HTTP request (upstream `IndexerRequest`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerRequest {
    /// Full request URL, API key included: never log it unredacted.
    pub url: String,
}

impl IndexerRequest {
    pub fn new(url: impl Into<String>) -> Self {
        Self { url: url.into() }
    }

    /// The query string (everything after `?`, with the leading `?`).
    pub fn query(&self) -> &str {
        self.url.find('?').map(|i| &self.url[i..]).unwrap_or("")
    }
}

/// The pages of one query (upstream `IndexerPageableRequest`).
pub type PageableRequest = Vec<IndexerRequest>;

/// Tiers of pageable requests (upstream `IndexerPageableRequestChain`):
/// later tiers are only used when earlier ones returned nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageableRequestChain {
    tiers: Vec<Vec<PageableRequest>>,
}

impl Default for PageableRequestChain {
    fn default() -> Self {
        Self {
            tiers: vec![Vec::new()],
        }
    }
}

impl PageableRequestChain {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of tiers.
    pub fn tiers(&self) -> usize {
        self.tiers.len()
    }

    /// The pageable requests of tier `index` (empty when out of range).
    pub fn tier(&self, index: usize) -> &[PageableRequest] {
        self.tiers.get(index).map(Vec::as_slice).unwrap_or(&[])
    }

    /// All pageable requests, tier by tier.
    pub fn all_tiers(&self) -> impl Iterator<Item = &PageableRequest> {
        self.tiers.iter().flatten()
    }

    /// Adds a pageable request to the last tier.
    pub fn add(&mut self, request: PageableRequest) {
        if let Some(last) = self.tiers.last_mut() {
            last.push(request);
        }
    }

    /// Starts a new tier unless the current one is empty.
    pub fn add_tier(&mut self) {
        if self.tiers.last().is_some_and(|t| !t.is_empty()) {
            self.tiers.push(Vec::new());
        }
    }
}

/// Identity and priority of a configured indexer (the parts of upstream's
/// `IndexerDefinition` that end up on releases).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerDefinition {
    pub id: i32,
    pub name: String,
    /// Upstream default: 25.
    pub priority: i32,
    pub season_search_maximum_single_episode_age: i32,
}

impl Default for IndexerDefinition {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            priority: 25,
            season_search_maximum_single_episode_age: 0,
        }
    }
}

impl IndexerDefinition {
    pub fn new(id: i32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            ..Self::default()
        }
    }
}

/// Spaces out requests to one indexer (upstream's per-indexer `RateLimit`).
#[derive(Debug)]
pub(crate) struct RateLimiter {
    interval: Mutex<Duration>,
    next: tokio::sync::Mutex<Option<Instant>>,
}

impl RateLimiter {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval: Mutex::new(interval),
            next: tokio::sync::Mutex::new(None),
        }
    }

    pub fn set_interval(&self, interval: Duration) {
        if let Ok(mut i) = self.interval.lock() {
            *i = interval;
        }
    }

    fn interval(&self) -> Duration {
        self.interval.lock().map(|i| *i).unwrap_or_default()
    }

    async fn wait(&self) {
        let interval = self.interval();
        if interval.is_zero() {
            return;
        }
        let mut next = self.next.lock().await;
        if let Some(at) = *next {
            let now = Instant::now();
            if at > now {
                tokio::time::sleep(at - now).await;
            }
        }
        *next = Some(Instant::now() + interval);
    }
}

/// Performs a GET with the RSS accept header and maps HTTP errors like
/// upstream's `HttpClient`: 429 becomes [`IndexerError::RequestLimitReached`]
/// (honouring `Retry-After`), any other status >= 400 becomes
/// [`IndexerError::HttpStatus`].
pub(crate) async fn execute_request(
    client: &reqwest::Client,
    rate_limiter: &RateLimiter,
    url: &str,
) -> Result<IndexerResponse, IndexerError> {
    rate_limiter.wait().await;

    tracing::debug!("Downloading Feed {}", redact_url(url));

    let response = client
        .get(url)
        .header(ACCEPT, ACCEPT_RSS)
        .send()
        .await
        .map_err(|e| IndexerError::Http(e.without_url()))?;

    let status = response.status();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    if status.as_u16() == 429 {
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| parse_retry_after(v, Utc::now()));
        tracing::warn!("HTTP Error - 429 Too Many Requests: {}", redact_url(url));
        return Err(IndexerError::RequestLimitReached { retry_after });
    }

    if status.as_u16() >= 400 {
        tracing::warn!("HTTP Error - {}: {}", status, redact_url(url));
        return Err(IndexerError::HttpStatus {
            status: status.as_u16(),
            message: status
                .canonical_reason()
                .unwrap_or("HTTP error")
                .to_string(),
        });
    }

    let content = response
        .text()
        .await
        .map_err(|e| IndexerError::Http(e.without_url()))?;

    Ok(IndexerResponse {
        request_url: url.to_string(),
        status: status.as_u16(),
        content_type,
        content,
    })
}

/// Parses a `Retry-After` header: delay seconds or an HTTP date.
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

/// What the fetch loop needs from an indexer.
pub(crate) struct FetchContext<'a> {
    pub client: &'a reqwest::Client,
    pub rate_limiter: &'a RateLimiter,
    pub definition: &'a IndexerDefinition,
    pub protocol: DownloadProtocol,
    pub page_size: i32,
    pub parse: &'a (dyn Fn(&IndexerResponse) -> Result<Vec<ReleaseInfo>, IndexerError> + Sync),
}

impl FetchContext<'_> {
    /// Fetches and parses one page (upstream `FetchPage`).
    pub async fn fetch_page(
        &self,
        request: &IndexerRequest,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let response = execute_request(self.client, self.rate_limiter, &request.url).await?;
        (self.parse)(&response).inspect_err(|_| {
            tracing::trace!(
                "Unexpected Response content ({} bytes): {}",
                response.content.len(),
                redact_url(&response.content)
            );
        })
    }

    fn is_full_page(&self, page: &[ReleaseInfo]) -> bool {
        self.page_size != 0 && page.len() >= usize::try_from(self.page_size).unwrap_or(usize::MAX)
    }

    fn is_valid_release(&self, release: &ReleaseInfo) -> bool {
        if release.title.trim().is_empty() {
            tracing::trace!(
                "Invalid Release: '{}' from indexer: {}. No title provided.",
                release.info_url.as_deref().unwrap_or_default(),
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
    /// With `last_rss_release` (RSS sync), paging stops at the first page
    /// that reaches the newest release seen by the previous sync, and the
    /// state is updated with the newest release fetched. Errors are returned
    /// instead of being recorded, so the caller can update the indexer
    /// status (upstream backs off one hour when the indexer gives no
    /// `Retry-After`).
    pub async fn fetch_releases(
        &self,
        chain: &PageableRequestChain,
        last_rss_release: Option<&Mutex<Option<ReleaseInfo>>>,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let is_recent = last_rss_release.is_some();
        let last_release = last_rss_release.and_then(|m| m.lock().ok().and_then(|g| g.clone()));

        let mut releases: Vec<ReleaseInfo> = Vec::new();
        let mut fully_updated = false;

        for tier in 0..chain.tiers() {
            for pageable in chain.tier(tier) {
                let mut paged: Vec<ReleaseInfo> = Vec::new();

                for request in pageable {
                    let page = self.fetch_page(request).await?;
                    let full = self.is_full_page(&page);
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

                    if !full {
                        break;
                    }
                }

                releases.extend(paged.into_iter().filter(|r| self.is_valid_release(r)));
            }

            if !releases.is_empty() {
                break;
            }
        }

        if let (Some(state), false) = (last_rss_release, releases.is_empty()) {
            let newest = releases.iter().max_by_key(|r| r.publish_date).cloned();
            let oldest = releases.iter().map(|r| r.publish_date).min();
            if let (false, Some(last), Some(oldest)) =
                (fully_updated, last_release.as_ref(), oldest)
            {
                tracing::warn!(
                    "Indexer {} rss sync didn't cover the period between {} and {} UTC. Search may be required.",
                    self.definition.name,
                    last.publish_date,
                    oldest
                );
            }
            if let (Some(newest), Ok(mut guard)) = (newest, state.lock()) {
                *guard = Some(newest);
            }
        }

        Ok(self.cleanup_releases(releases))
    }

    /// Upstream `IndexerBase.CleanupReleases`: de-duplicates by GUID and
    /// stamps indexer identity and protocol.
    fn cleanup_releases(&self, releases: Vec<ReleaseInfo>) -> Vec<ReleaseInfo> {
        let mut seen = HashSet::new();
        releases
            .into_iter()
            .filter(|r| seen.insert(r.guid.clone()))
            .map(|mut r| {
                r.indexer_id = self.definition.id;
                r.indexer = self.definition.name.clone();
                r.download_protocol = self.protocol;
                r.indexer_priority = self.definition.priority;
                r.season_search_maximum_single_episode_age =
                    self.definition.season_search_maximum_single_episode_age;
                r
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_tiers() {
        let mut chain = PageableRequestChain::new();
        chain.add_tier();
        assert_eq!(chain.tiers(), 1);
        chain.add(vec![IndexerRequest::new("http://a/?x=1")]);
        chain.add_tier();
        assert_eq!(chain.tiers(), 2);
        chain.add_tier();
        assert_eq!(chain.tiers(), 2);
        assert_eq!(chain.all_tiers().count(), 1);
        assert_eq!(chain.tier(0)[0][0].query(), "?x=1");
    }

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
    }
}
