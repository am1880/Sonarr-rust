//! Indexer requests and responses (upstream `IndexerRequest`,
//! `IndexerResponse`, `IndexerPageableRequest(Chain)` and
//! `IIndexerRequestGenerator`).

use std::fmt;
use std::time::Duration;

use super::redact::redact;
use crate::SearchCriteria;

/// Upstream `HttpAccept.Rss`.
pub const ACCEPT_RSS: &str = "application/rss+xml, text/rss+xml, application/xml, text/xml";
/// Upstream `HttpAccept.Json`.
pub const ACCEPT_JSON: &str = "application/json";

/// HTTP method of an [`IndexerRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpMethod {
    #[default]
    Get,
    Post,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
        }
    }
}

/// One HTTP request to an indexer (upstream `IndexerRequest` wrapping an
/// `HttpRequest`). The URL is kept as the raw string the request generator
/// built, so it comes out exactly as upstream produces it.
///
/// URLs, bodies and cookies may carry API keys or passkeys: `Debug` only
/// shows the redacted URL and the content summary.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct IndexerRequest {
    pub method: HttpMethod,
    pub url: String,
    /// `Accept` header.
    pub accept: Option<String>,
    /// `Content-Type` header of the body.
    pub content_type: Option<String>,
    pub body: Option<String>,
    /// Upstream `HttpRequest.ContentSummary`: a short, credential-free
    /// description of the body for logs.
    pub content_summary: Option<String>,
    /// HTTP basic credentials (`user`, `password`).
    pub basic_auth: Option<(String, String)>,
    /// Cookies sent with the request (`name`, `value`).
    pub cookies: Vec<(String, String)>,
    /// Upstream `SuppressHttpError`: error statuses are handed to the parser
    /// instead of failing the request.
    pub suppress_http_error: bool,
}

impl IndexerRequest {
    /// A GET request without an `Accept` header.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }

    /// A POST request with `body`.
    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Post,
            url: url.into(),
            body: Some(body.into()),
            ..Self::default()
        }
    }

    /// A GET request accepting RSS (upstream `new IndexerRequest(url,
    /// HttpAccept.Rss)`).
    pub fn rss(url: impl Into<String>) -> Self {
        Self {
            accept: Some(ACCEPT_RSS.to_string()),
            ..Self::get(url)
        }
    }

    /// The `Accept` header value, `""` when none is set.
    pub fn accept(&self) -> &str {
        self.accept.as_deref().unwrap_or("")
    }

    /// Adds cookies parsed from a `name=value; name2=value2` string
    /// (upstream `HttpHeader.ParseCookies`); later names replace earlier
    /// ones.
    pub fn with_cookie_string(mut self, cookies: &str) -> Self {
        for part in cookies.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            let name = name.trim();
            self.cookies.retain(|(existing, _)| existing != name);
            self.cookies.push((name.to_string(), value.to_string()));
        }
        self
    }

    /// The URL's scheme (`"https"`), as used by BroadcasTheNet's parser.
    pub fn scheme(&self) -> &str {
        self.url
            .split_once(':')
            .map(|(scheme, _)| scheme)
            .unwrap_or("https")
    }

    /// The query string including the leading `?` (`""` when none).
    pub fn query(&self) -> &str {
        self.url.find('?').map(|i| &self.url[i..]).unwrap_or("")
    }

    /// The URL with credentials removed, for logs and error messages.
    pub fn redacted_url(&self) -> String {
        redact(&self.url)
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

/// A received response with the request that produced it (upstream
/// `IndexerResponse`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexerResponse {
    pub request: IndexerRequest,
    pub status: u16,
    pub content_type: Option<String>,
    /// Body text (a leading BOM is removed).
    pub content: String,
    /// Parsed `Retry-After` header.
    pub retry_after: Option<Duration>,
}

impl IndexerResponse {
    /// A `200 OK` response with `content` and no content type, e.g. for
    /// tests and offline parsing.
    pub fn ok(request: IndexerRequest, content: impl Into<String>) -> Self {
        Self {
            request,
            status: 200,
            content: content.into(),
            ..Self::default()
        }
    }

    /// The URL that was requested (may contain credentials: redact before
    /// logging).
    pub fn request_url(&self) -> &str {
        &self.request.url
    }

    /// Upstream `HttpResponse.HasHttpError` (status >= 400).
    pub fn has_http_error(&self) -> bool {
        self.status >= 400
    }

    /// Upstream `HttpResponse.HasHttpServerError` (status >= 500).
    pub fn has_http_server_error(&self) -> bool {
        self.status >= 500
    }
}

/// The page requests of one query (upstream `IndexerPageableRequest`).
pub type PageableRequest = Vec<IndexerRequest>;

/// Tiers of pageable requests (upstream `IndexerPageableRequestChain`). The
/// fetch loop runs the tiers in order and stops at the first one that
/// yields releases, so later tiers are fallbacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestChain {
    tiers: Vec<Vec<PageableRequest>>,
}

/// Upstream's name for [`RequestChain`].
pub type PageableRequestChain = RequestChain;

impl Default for RequestChain {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestChain {
    /// A chain with one empty tier.
    pub fn new() -> Self {
        Self {
            tiers: vec![Vec::new()],
        }
    }

    /// Number of tiers (upstream `Tiers`, always at least one).
    pub fn tiers(&self) -> usize {
        self.tiers.len()
    }

    /// The pageable requests of tier `index` (empty when out of range).
    pub fn tier(&self, index: usize) -> &[PageableRequest] {
        self.tiers.get(index).map(Vec::as_slice).unwrap_or(&[])
    }

    /// All pageable requests, tier by tier (upstream `GetAllTiers`).
    pub fn all_tiers(&self) -> impl Iterator<Item = &PageableRequest> {
        self.tiers.iter().flatten()
    }

    /// The first page of the first pageable request (what upstream's
    /// `TestConnection` fetches).
    pub fn first_request(&self) -> Option<&IndexerRequest> {
        self.all_tiers().find_map(|p| p.first())
    }

    /// True when the chain holds no request at all.
    pub fn is_empty(&self) -> bool {
        self.first_request().is_none()
    }

    /// Adds a pageable request to the last tier. Empty ones are skipped:
    /// upstream's lazy enumerables would yield no page for them either.
    pub fn add(&mut self, pageable: PageableRequest) {
        if pageable.is_empty() {
            return;
        }
        if let Some(last) = self.tiers.last_mut() {
            last.push(pageable);
        }
    }

    /// Starts a new tier (no-op while the last one is empty).
    pub fn add_tier(&mut self) {
        if self.tiers.last().is_some_and(|t| !t.is_empty()) {
            self.tiers.push(Vec::new());
        }
    }
}

/// Builds the requests for an indexer (upstream `IIndexerRequestGenerator`).
pub trait RequestGenerator {
    /// Requests for the recent-releases (RSS) feed.
    fn recent_requests(&self) -> RequestChain;

    /// Requests for a search; an empty chain when the indexer cannot serve
    /// this kind of search.
    fn search_requests(&self, criteria: &SearchCriteria) -> RequestChain;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cookies() {
        let r = IndexerRequest::rss("http://x").with_cookie_string("uid=1; pass=abc ;x=y=z;uid=2");
        assert_eq!(
            r.cookies,
            vec![
                ("pass".to_string(), "abc".to_string()),
                ("x".to_string(), "y=z".to_string()),
                ("uid".to_string(), "2".to_string()),
            ]
        );
    }

    #[test]
    fn chain_tiers() {
        let mut c = RequestChain::new();
        assert!(c.is_empty());
        c.add_tier();
        assert_eq!(c.tiers(), 1);
        c.add(Vec::new());
        c.add_tier();
        assert_eq!(c.tiers(), 1);
        c.add(vec![IndexerRequest::rss("http://a/?x=1")]);
        c.add_tier();
        c.add(vec![IndexerRequest::rss("http://b")]);
        assert_eq!(c.tiers(), 2);
        assert_eq!(c.all_tiers().count(), 2);
        let first = c.first_request().map(|r| r.url.as_str());
        assert_eq!(first, Some("http://a/?x=1"));
        assert_eq!(c.tier(0)[0][0].query(), "?x=1");
        assert!(c.tier(5).is_empty());
    }

    #[test]
    fn debug_hides_credentials() {
        let mut r = IndexerRequest::post("https://x/api?apikey=secret", "{\"key\":\"secret\"}");
        r.basic_auth = Some(("user".into(), "secret".into()));
        let shown = format!("{r:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert_eq!(r.scheme(), "https");
    }
}
