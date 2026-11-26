//! The RSS-sync parts of upstream `HttpIndexerBase`: request chains,
//! single-page fetches, HTTP error / 429 mapping, release cleanup and the
//! connection test.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::header::{ACCEPT, CONTENT_TYPE, COOKIE, RETRY_AFTER};

use super::{RssError, RssParser};
use crate::{DownloadProtocol, IndexerError, ReleaseInfo, SearchCriteria};

/// Upstream `HttpAccept.Rss`.
pub const ACCEPT_RSS: &str = "application/rss+xml, text/rss+xml, application/xml, text/xml";

/// Upstream `MaxNumResultsPerQuery`.
const MAX_RESULTS_PER_QUERY: usize = 1000;

/// One HTTP request to an indexer (upstream `IndexerRequest`). The URL is
/// kept as the raw string the request generator built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerRequest {
    pub url: String,
    pub accept: String,
    /// Cookies sent with the request (`name`, `value`).
    pub cookies: Vec<(String, String)>,
}

impl IndexerRequest {
    /// A GET request accepting RSS (upstream `HttpAccept.Rss`).
    pub fn rss(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            accept: ACCEPT_RSS.to_string(),
            cookies: Vec::new(),
        }
    }

    /// Adds cookies parsed from a `name=value; name2=value2` string
    /// (upstream `HttpHeader.ParseCookies`).
    pub fn with_cookie_string(mut self, cookies: &str) -> Self {
        for part in cookies.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            self.cookies
                .retain(|(existing, _)| existing.as_str() != name.trim());
            self.cookies
                .push((name.trim().to_string(), value.to_string()));
        }
        self
    }
}

/// An indexer response (upstream `IndexerResponse`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerResponse {
    pub request: IndexerRequest,
    pub status: u16,
    pub content_type: Option<String>,
    pub content: String,
}

impl IndexerResponse {
    /// A 200 response with `content` and no content type, e.g. for tests.
    pub fn ok(request: IndexerRequest, content: impl Into<String>) -> Self {
        Self {
            request,
            status: 200,
            content_type: None,
            content: content.into(),
        }
    }
}

/// Tiers of pageable requests (upstream `IndexerPageableRequestChain`).
/// Each pageable request is a list of page requests. Tiers are tried in
/// order until one yields releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestChain {
    tiers: Vec<Vec<Vec<IndexerRequest>>>,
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

    /// Number of tiers.
    pub fn tiers(&self) -> usize {
        self.tiers.len()
    }

    /// The pageable requests of tier `index` (empty when out of range).
    pub fn tier(&self, index: usize) -> &[Vec<IndexerRequest>] {
        self.tiers.get(index).map(Vec::as_slice).unwrap_or(&[])
    }

    /// All pageable requests, across tiers.
    pub fn all_tiers(&self) -> impl Iterator<Item = &Vec<IndexerRequest>> {
        self.tiers.iter().flatten()
    }

    /// Adds a pageable request to the last tier.
    pub fn add(&mut self, pages: Vec<IndexerRequest>) {
        if let Some(last) = self.tiers.last_mut() {
            last.push(pages);
        }
    }

    /// Starts a new tier (no-op while the last one is empty).
    pub fn add_tier(&mut self) {
        if self.tiers.last().is_some_and(|t| !t.is_empty()) {
            self.tiers.push(Vec::new());
        }
    }

    /// The first page of the first pageable request.
    pub fn first_request(&self) -> Option<&IndexerRequest> {
        self.all_tiers().next().and_then(|p| p.first())
    }
}

/// Builds the requests for an indexer (upstream `IIndexerRequestGenerator`).
pub trait RequestGenerator {
    /// Requests for the recent-releases feed.
    fn recent_requests(&self) -> RequestChain;

    /// Requests for a search; an empty chain when unsupported.
    fn search_requests(&self, criteria: &SearchCriteria) -> RequestChain;
}

/// The definition fields copied onto every release (upstream
/// `IndexerDefinition` as used by `CleanupReleases`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerContext {
    pub id: i32,
    pub name: String,
    pub priority: i32,
    pub season_search_maximum_single_episode_age: i32,
}

impl Default for IndexerContext {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            priority: 25,
            season_search_maximum_single_episode_age: 0,
        }
    }
}

impl IndexerContext {
    pub fn new(id: i32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            ..Self::default()
        }
    }
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let date = DateTime::parse_from_rfc2822(value)
        .ok()?
        .with_timezone(&Utc);
    (date - Utc::now()).to_std().ok()
}

fn reason(status: reqwest::StatusCode) -> &'static str {
    status.canonical_reason().unwrap_or("Unknown")
}

/// Executes one request (upstream `HttpClient.ExecuteAsync`): HTTP 429
/// becomes [`RssError::TooManyRequests`], other statuses >= 400
/// [`RssError::HttpStatus`]. Error messages never include the URL, which
/// may carry credentials.
pub async fn execute(
    client: &reqwest::Client,
    request: &IndexerRequest,
) -> Result<IndexerResponse, RssError> {
    let url = reqwest::Url::parse(&request.url).map_err(|e| RssError::InvalidUrl(e.to_string()))?;

    let mut builder = client.get(url).header(ACCEPT, request.accept.as_str());
    if !request.cookies.is_empty() {
        let cookie = request
            .cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        builder = builder.header(COOKIE, cookie);
    }

    let response = builder
        .send()
        .await
        .map_err(|e| RssError::Http(e.without_url()))?;
    let status = response.status();

    if status.as_u16() == 429 {
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after);
        return Err(RssError::TooManyRequests { retry_after });
    }

    if status.as_u16() >= 400 {
        return Err(RssError::HttpStatus {
            status: status.as_u16(),
            message: format!(
                "HTTP request failed: [{}:{}] [GET]",
                status.as_u16(),
                reason(status)
            ),
        });
    }

    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let content = response
        .text()
        .await
        .map_err(|e| RssError::Http(e.without_url()))?;

    Ok(IndexerResponse {
        request: request.clone(),
        status: status.as_u16(),
        content_type,
        content,
    })
}

/// Fetches and parses one page (upstream `FetchPage`).
pub async fn fetch_page(
    client: &reqwest::Client,
    request: &IndexerRequest,
    parser: &RssParser,
) -> Result<Vec<ReleaseInfo>, RssError> {
    let response = execute(client, request).await?;
    parser.parse_response(&response)
}

fn is_valid_release(release: &ReleaseInfo, indexer: &str) -> bool {
    if release.title.trim().is_empty() {
        tracing::trace!(
            "Invalid Release from indexer {}. No title provided.",
            indexer
        );
        return false;
    }
    if release.download_url.trim().is_empty() {
        tracing::trace!(
            "Invalid Release: '{}' from indexer: {}. No Download URL provided.",
            release.title,
            indexer
        );
        return false;
    }
    true
}

/// Upstream `CleanupReleases`: de-duplicates by guid and stamps the
/// indexer fields. (Applying the indexer's multi-language setting needs the
/// release-name parser and is left to the caller.)
fn cleanup_releases(
    releases: Vec<ReleaseInfo>,
    context: &IndexerContext,
    protocol: DownloadProtocol,
) -> Vec<ReleaseInfo> {
    let mut seen = HashSet::new();
    releases
        .into_iter()
        .filter(|r| seen.insert(r.guid.clone()))
        .map(|mut r| {
            r.indexer_id = context.id;
            r.indexer = context.name.clone();
            r.download_protocol = protocol;
            r.indexer_priority = context.priority;
            r.season_search_maximum_single_episode_age =
                context.season_search_maximum_single_episode_age;
            r
        })
        .collect()
}

/// Runs a request chain (upstream `FetchReleases`): tiers in order until one
/// yields releases, pages until a short page (`page_size` 0 = no paging).
pub async fn fetch_releases(
    client: &reqwest::Client,
    chain: &RequestChain,
    parser: &RssParser,
    context: &IndexerContext,
    protocol: DownloadProtocol,
    page_size: usize,
) -> Result<Vec<ReleaseInfo>, RssError> {
    let mut releases = Vec::new();

    for tier in 0..chain.tiers() {
        for pageable in chain.tier(tier) {
            let mut paged = Vec::new();
            for request in pageable {
                let page = fetch_page(client, request, parser).await?;
                let page_len = page.len();
                paged.extend(page);

                if paged.len() >= MAX_RESULTS_PER_QUERY {
                    break;
                }
                if page_size == 0 || page_len < page_size {
                    break;
                }
            }
            releases.extend(
                paged
                    .into_iter()
                    .filter(|r| is_valid_release(r, &context.name)),
            );
        }
        if !releases.is_empty() {
            break;
        }
    }

    Ok(cleanup_releases(releases, context, protocol))
}

/// Upstream `TestConnection`: fetches the first recent-feed page and
/// requires at least one release. Errors carry upstream's validation
/// messages.
pub async fn test_connection(
    client: &reqwest::Client,
    chain: &RequestChain,
    parser: &RssParser,
) -> Result<(), IndexerError> {
    let Some(request) = chain.first_request() else {
        return Err(IndexerError::Other(
            "No RSS feed query available. This may be an issue with the indexer or your indexer category settings.".into(),
        ));
    };

    match fetch_page(client, request, parser).await {
        Ok(releases) if releases.is_empty() => Err(IndexerError::Other(
            "Query successful, but no results in the configured categories were returned from your indexer. This may be an issue with the indexer or your indexer category settings.".into(),
        )),
        Ok(_) => Ok(()),
        Err(e) => Err(test_failure(e)),
    }
}

/// Maps a fetch error to the error `test()` reports, with upstream's
/// validation messages.
pub(crate) fn test_failure(e: RssError) -> IndexerError {
    tracing::warn!("Unable to connect to indexer: {}", e);
    match e {
        RssError::TooManyRequests { retry_after } => {
            IndexerError::RequestLimitReached { retry_after }
        }
        RssError::UnsupportedFeed(m) => {
            IndexerError::Parse(format!("Indexer feed is not supported: {m}"))
        }
        RssError::HttpStatus { status, message } => {
            if status >= 500 {
                IndexerError::HttpStatus {
                    status,
                    message: format!("Unable to connect to indexer, indexer's server is unavailable. Try again later. {message}."),
                }
            } else if status == 401 || status == 403 {
                IndexerError::Auth(format!(
                    "Unable to connect to indexer, invalid credentials. {message}."
                ))
            } else {
                IndexerError::HttpStatus {
                    status,
                    message: format!("Unable to connect to indexer: {message}. Check the log surrounding this error for details"),
                }
            }
        }
        RssError::Http(err) if err.is_timeout() => IndexerError::Other(format!(
            "Unable to connect to indexer, possibly due to a timeout. Try again or check your network settings. {err}."
        )),
        RssError::Http(err) => IndexerError::Other(format!(
            "Unable to connect to indexer, please check your DNS settings and ensure that IPv6 is working or disabled. {err}."
        )),
        other => IndexerError::Other(format!(
            "Unable to connect to indexer: {other}. Check the log surrounding this error for details"
        )),
    }
}

/// The HTTP client and definition an RSS-based indexer runs with.
#[derive(Debug, Clone)]
pub struct RssIndexerCore {
    pub client: reqwest::Client,
    pub context: IndexerContext,
}

impl RssIndexerCore {
    /// Uses the default indexer HTTP client ([`crate::common::http_client`]).
    pub fn new(context: IndexerContext) -> Result<Self, IndexerError> {
        Ok(Self {
            client: crate::common::http_client()?,
            context,
        })
    }

    pub fn with_client(client: reqwest::Client, context: IndexerContext) -> Self {
        Self { client, context }
    }

    /// [`fetch_releases`] without paging, mapped to [`IndexerError`].
    pub async fn fetch(
        &self,
        chain: &RequestChain,
        parser: &RssParser,
        protocol: DownloadProtocol,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        tracing::debug!("Fetching releases from indexer {}", self.context.name);
        fetch_releases(&self.client, chain, parser, &self.context, protocol, 0)
            .await
            .map_err(|e| {
                tracing::warn!("Indexer {} request failed: {}", self.context.name, e);
                IndexerError::from(e)
            })
    }

    /// [`test_connection`].
    pub async fn test(&self, chain: &RequestChain, parser: &RssParser) -> Result<(), IndexerError> {
        test_connection(&self.client, chain, parser).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cookies() {
        let r = IndexerRequest::rss("http://x").with_cookie_string("uid=1; pass=abc ;x=y=z");
        assert_eq!(
            r.cookies,
            vec![
                ("uid".to_string(), "1".to_string()),
                ("pass".to_string(), "abc".to_string()),
                ("x".to_string(), "y=z".to_string()),
            ]
        );
    }

    #[test]
    fn chain_tiers() {
        let mut c = RequestChain::new();
        assert_eq!(c.all_tiers().count(), 0);
        c.add_tier();
        assert_eq!(c.tiers(), 1);
        c.add(vec![IndexerRequest::rss("http://a")]);
        c.add_tier();
        c.add(vec![IndexerRequest::rss("http://b")]);
        assert_eq!(c.tiers(), 2);
        assert_eq!(c.first_request().map(|r| r.url.as_str()), Some("http://a"));
    }

    #[test]
    fn parses_retry_after() {
        assert_eq!(parse_retry_after("120"), Some(Duration::from_secs(120)));
        assert_eq!(parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT"), None);
    }
}
