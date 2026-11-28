//! HTTP plumbing of the import lists (upstream `HttpImportListBase`,
//! `ImportListRequest`, `ImportListPageableRequestChain`,
//! `ImportListResponse`).

use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, ACCEPT, CONTENT_TYPE, RETRY_AFTER};
use reqwest::{Method, Url};

use super::model::{ImportListError, ImportListItem, ImportListResult};
use crate::services::providers::ProviderFailure;

/// Upstream `MaxNumResultsPerQuery`.
pub(crate) const MAX_RESULTS_PER_QUERY: usize = 1000;

pub(crate) const ACCEPT_JSON: &str = "application/json";

/// One request of a list (upstream `ImportListRequest`).
#[derive(Debug, Clone)]
pub(crate) struct ListRequest {
    pub method: Method,
    pub url: Url,
    pub accept: &'static str,
    pub headers: Vec<(&'static str, String)>,
    /// Upstream `SuppressHttpError`: statuses >= 400 reach the parser.
    pub suppress_http_error: bool,
    /// A request body with its content type (AniList's GraphQL POST).
    pub body: Option<(&'static str, String)>,
}

impl ListRequest {
    pub fn get(url: Url, accept: &'static str) -> Self {
        Self {
            method: Method::GET,
            url,
            accept,
            headers: Vec::new(),
            suppress_http_error: false,
            body: None,
        }
    }

    /// A `POST` with a body of `content_type`.
    pub fn post(url: Url, accept: &'static str, content_type: &'static str, body: String) -> Self {
        Self {
            method: Method::POST,
            body: Some((content_type, body)),
            ..Self::get(url, accept)
        }
    }

    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    pub fn bearer(self, token: &str) -> Self {
        if token.trim().is_empty() {
            self
        } else {
            self.header("Authorization", format!("Bearer {token}"))
        }
    }
}

/// A response (upstream `ImportListResponse`).
#[derive(Debug, Clone)]
pub(crate) struct ListResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub accept: &'static str,
    pub content: String,
    /// Whether a redirect was followed.
    pub redirected: bool,
}

impl ListResponse {
    /// The shared `PreProcess` of the JSON parsers: 200 only, and no
    /// `text/json` answer to a request that did not ask for it.
    pub fn pre_process(&self, api: &str) -> ImportListResult<()> {
        if self.status != 200 {
            return Err(ImportListError::Response(format!(
                "{api} call resulted in an unexpected StatusCode [{}]",
                status_name(self.status)
            )));
        }
        if self
            .content_type
            .as_deref()
            .is_some_and(|c| c.contains("text/json"))
            && !self.accept.contains("text/json")
        {
            return Err(ImportListError::Response(format!(
                "{api} responded with html content. Site is likely blocked or unavailable."
            )));
        }
        Ok(())
    }
}

/// .NET's `HttpStatusCode` name for the statuses lists commonly return.
fn status_name(status: u16) -> String {
    match status {
        200 => "OK".into(),
        201 => "Created".into(),
        204 => "NoContent".into(),
        301 => "MovedPermanently".into(),
        302 => "Found".into(),
        400 => "BadRequest".into(),
        401 => "Unauthorized".into(),
        403 => "Forbidden".into(),
        404 => "NotFound".into(),
        429 => "TooManyRequests".into(),
        500 => "InternalServerError".into(),
        502 => "BadGateway".into(),
        503 => "ServiceUnavailable".into(),
        other => other.to_string(),
    }
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?;
    value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// Executes `request`; statuses >= 400 become errors unless suppressed.
/// Credentials are sent in headers / query strings and never logged.
pub(crate) async fn execute(
    client: &reqwest::Client,
    request: &ListRequest,
) -> ImportListResult<ListResponse> {
    let mut builder = client
        .request(request.method.clone(), request.url.clone())
        .header(ACCEPT, request.accept);
    for (name, value) in &request.headers {
        builder = builder.header(*name, value);
    }
    if let Some((content_type, body)) = &request.body {
        builder = builder
            .header(CONTENT_TYPE, *content_type)
            .body(body.clone());
    }
    tracing::debug!(
        "Downloading Feed {} {}://{}{}",
        request.method,
        request.url.scheme(),
        request.url.host_str().unwrap_or_default(),
        request.url.path()
    );
    let response = builder.send().await.map_err(transport_error)?;
    let status = response.status().as_u16();
    let redirected = response.url() != &request.url;
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let wait = retry_after(response.headers());
    let content = response.text().await.map_err(transport_error)?;
    if status == 429 && !request.suppress_http_error {
        return Err(ImportListError::TooManyRequests { retry_after: wait });
    }
    if status >= 400 && !request.suppress_http_error {
        return Err(ImportListError::Http {
            status,
            message: status_name(status),
        });
    }
    Ok(ListResponse {
        status,
        content_type,
        accept: request.accept,
        content,
        redirected,
    })
}

pub(crate) fn transport_error(e: reqwest::Error) -> ImportListError {
    if e.is_connect() {
        ImportListError::Connection(e.to_string())
    } else if e.is_timeout() {
        ImportListError::Other(format!("The operation has timed out: {e}"))
    } else {
        ImportListError::Other(e.to_string())
    }
}

pub(crate) fn json<T: serde::de::DeserializeOwned>(content: &str) -> ImportListResult<T> {
    serde_json::from_str(content)
        .map_err(|e| ImportListError::Response(format!("Unable to parse response: {e}")))
}

/// A list fetched over HTTP: request tiers of pageable requests and a
/// parser (upstream `HttpImportListBase` with its request generator and
/// parser).
#[async_trait]
pub(crate) trait HttpList: Send + Sync {
    fn client(&self) -> &reqwest::Client;

    /// Upstream `PageSize` (0: no paging).
    fn page_size(&self) -> usize {
        0
    }

    /// Upstream `GetListItems()`: tiers of pageable requests (each a list
    /// of pages).
    async fn requests(&self) -> ImportListResult<Vec<Vec<Vec<ListRequest>>>>;

    fn parse(&self, response: &ListResponse) -> ImportListResult<Vec<ImportListItem>>;

    /// Upstream `IsValidItem`.
    fn is_valid_item(&self, item: &ImportListItem) -> bool {
        !(item.title.trim().is_empty() && item.imdb().is_none() && item.tmdb_id == 0)
    }
}

async fn fetch_page<L: HttpList + ?Sized>(
    list: &L,
    request: &ListRequest,
) -> ImportListResult<Vec<ImportListItem>> {
    let response = execute(list.client(), request).await?;
    list.parse(&response)
}

/// Upstream `FetchItems`: every tier until one returns items, pages until
/// one is not full or the result cap is reached.
pub(crate) async fn fetch_items<L: HttpList + ?Sized>(
    list: &L,
) -> ImportListResult<Vec<ImportListItem>> {
    let mut items = Vec::new();
    let page_size = list.page_size();
    for tier in list.requests().await? {
        for pageable in tier {
            let mut paged = Vec::new();
            for request in pageable {
                let page = fetch_page(list, &request).await?;
                let full = page_size != 0 && page.len() >= page_size;
                paged.extend(page);
                if paged.len() >= MAX_RESULTS_PER_QUERY || !full {
                    break;
                }
            }
            items.extend(paged.into_iter().filter(|i| list.is_valid_item(i)));
        }
        if !items.is_empty() {
            break;
        }
    }
    Ok(items)
}

/// Upstream `TestConnection`: the first page of the first tier.
pub(crate) async fn test_connection<L: HttpList + ?Sized>(list: &L) -> Vec<ProviderFailure> {
    let first = match list.requests().await {
        Ok(tiers) => tiers
            .into_iter()
            .flatten()
            .next()
            .and_then(|pages| pages.into_iter().next()),
        Err(e) => return vec![unable_to_connect(&e)],
    };
    let Some(request) = first else {
        return Vec::new();
    };
    match fetch_page(list, &request).await {
        Ok(items) if items.is_empty() => vec![ProviderFailure::warning(
            "",
            "No results were returned from your import list, please check your settings and the log for details.",
        )],
        Ok(_) => Vec::new(),
        Err(e) => {
            tracing::warn!("Unable to connect to import list: {e}");
            vec![unable_to_connect(&e)]
        }
    }
}

/// `ImportListsValidationUnableToConnectException`.
pub(crate) fn unable_to_connect(e: &ImportListError) -> ProviderFailure {
    ProviderFailure::error(
        "",
        format!(
            "Unable to connect to import list: {e}. Check the log surrounding this error for details."
        ),
    )
}
