//! The parts of upstream's `HttpIndexerBase` + `Newznab`/`Torznab` shared by
//! both indexer types: capabilities lookup, paging, fetching and testing.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::capabilities::{NewznabCapabilities, NewznabCapabilitiesProvider};
use super::fetch::{FetchContext, IndexerDefinition, PageableRequestChain, RateLimiter};
use super::request_generator::{NewznabRequestGenerator, DEFAULT_MAX_PAGES};
use super::rss::IndexerResponse;
use super::settings::NewznabSettings;
use crate::{DownloadProtocol, IndexerError, ReleaseInfo, SearchCriteria};

/// Upstream `HttpIndexerBase.RateLimit`.
pub const DEFAULT_RATE_LIMIT: Duration = Duration::from_secs(2);

pub(crate) type ParseFn = dyn Fn(&IndexerResponse) -> Result<Vec<ReleaseInfo>, IndexerError> + Sync;

#[derive(Debug)]
pub(crate) struct ProviderCore {
    pub definition: IndexerDefinition,
    pub client: reqwest::Client,
    pub capabilities: Arc<NewznabCapabilitiesProvider>,
    pub rate_limiter: RateLimiter,
    pub last_rss_release: Mutex<Option<ReleaseInfo>>,
    pub protocol: DownloadProtocol,
    pub max_pages: usize,
}

impl ProviderCore {
    pub fn new(
        definition: IndexerDefinition,
        client: reqwest::Client,
        capabilities: Arc<NewznabCapabilitiesProvider>,
        protocol: DownloadProtocol,
    ) -> Self {
        Self {
            definition,
            client,
            capabilities,
            rate_limiter: RateLimiter::new(DEFAULT_RATE_LIMIT),
            last_rss_release: Mutex::new(None),
            protocol,
            max_pages: DEFAULT_MAX_PAGES,
        }
    }

    /// Upstream `GetProviderPageSize` (100 when capabilities are unavailable).
    pub async fn page_size(&self, settings: &NewznabSettings) -> i32 {
        match self.capabilities.get_capabilities(settings).await {
            Ok(caps) => caps.page_size(),
            Err(_) => 100,
        }
    }

    fn generator<'a>(
        &'a self,
        settings: &'a NewznabSettings,
        caps: &'a NewznabCapabilities,
    ) -> NewznabRequestGenerator<'a> {
        NewznabRequestGenerator {
            settings,
            capabilities: caps,
            indexer_name: &self.definition.name,
            max_pages: self.max_pages,
            page_size: caps.page_size(),
        }
    }

    fn context<'a>(&'a self, page_size: i32, parse: &'a ParseFn) -> FetchContext<'a> {
        FetchContext {
            client: &self.client,
            rate_limiter: &self.rate_limiter,
            definition: &self.definition,
            protocol: self.protocol,
            page_size,
            parse,
        }
    }

    async fn fetch(
        &self,
        settings: &NewznabSettings,
        parse: &ParseFn,
        is_recent: bool,
        build: impl FnOnce(&NewznabRequestGenerator<'_>) -> PageableRequestChain,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        let caps = self.capabilities.get_capabilities(settings).await?;
        let generator = self.generator(settings, &caps);
        let chain = build(&generator);
        let ctx = self.context(generator.page_size, parse);
        ctx.fetch_releases(&chain, is_recent.then_some(&self.last_rss_release))
            .await
            .inspect_err(|e| log_fetch_error(&self.definition.name, e))
    }

    pub async fn fetch_recent(
        &self,
        settings: &NewznabSettings,
        parse: &ParseFn,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        self.fetch(settings, parse, true, |g| g.recent_requests())
            .await
    }

    pub async fn search(
        &self,
        settings: &NewznabSettings,
        parse: &ParseFn,
        criteria: &SearchCriteria,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        self.fetch(settings, parse, false, |g| g.search_requests(criteria))
            .await
    }

    /// Upstream `HttpIndexerBase.TestConnection` followed by
    /// `TestCapabilities`.
    pub async fn test(
        &self,
        settings: &NewznabSettings,
        parse: &ParseFn,
    ) -> Result<(), IndexerError> {
        self.test_connection(settings, parse).await?;
        self.test_capabilities(settings).await
    }

    pub async fn test_connection(
        &self,
        settings: &NewznabSettings,
        parse: &ParseFn,
    ) -> Result<(), IndexerError> {
        let caps = self
            .capabilities
            .get_capabilities(settings)
            .await
            .map_err(map_test_error)?;
        let generator = self.generator(settings, &caps);
        let chain = generator.recent_requests();
        let Some(first) = chain.all_tiers().next().and_then(|p| p.first()) else {
            return Err(IndexerError::Other(
                "No RSS feed query available. This may be an issue with the indexer or your indexer category settings.".into(),
            ));
        };

        let releases = self
            .context(generator.page_size, parse)
            .fetch_page(first)
            .await
            .map_err(map_test_error)?;

        if releases.is_empty() {
            return Err(IndexerError::Other(
                "Query successful, but no results in the configured categories were returned from your indexer. This may be an issue with the indexer or your indexer category settings.".into(),
            ));
        }

        Ok(())
    }

    pub async fn test_capabilities(&self, settings: &NewznabSettings) -> Result<(), IndexerError> {
        match self.capabilities.get_capabilities(settings).await {
            Ok(caps) if caps.supports_required_search_parameters() => Ok(()),
            Ok(_) => Err(IndexerError::Unsupported(
                "Indexer does not support required search parameters".into(),
            )),
            Err(e) => {
                tracing::warn!("Unable to connect to indexer: {}", e);
                Err(IndexerError::Other(format!(
                    "Unable to connect to indexer: {e}. Check the log surrounding this error for details"
                )))
            }
        }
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
        _ => tracing::warn!("{}: {}", name, error),
    }
}

/// Maps errors of a test request to upstream's test messages.
fn map_test_error(error: IndexerError) -> IndexerError {
    match error {
        IndexerError::Auth(message) => {
            tracing::warn!(
                "Indexer returned result for RSS URL, API Key appears to be invalid: {}",
                message
            );
            IndexerError::Auth("Invalid API Key".into())
        }
        e @ IndexerError::RequestLimitReached { .. } => {
            tracing::warn!("Request limit reached");
            e
        }
        IndexerError::HttpStatus { status, message } if status >= 500 => IndexerError::HttpStatus {
            status,
            message: format!(
                "Unable to connect to indexer, indexer's server is unavailable. Try again later. {message}."
            ),
        },
        IndexerError::HttpStatus { status, message } if status == 401 || status == 403 => {
            IndexerError::Auth(format!(
                "Unable to connect to indexer, invalid credentials. {message}."
            ))
        }
        e @ (IndexerError::Http(_) | IndexerError::HttpStatus { .. }) => {
            tracing::warn!("Unable to connect to indexer: {}", e);
            e
        }
        e => {
            tracing::warn!("Unable to connect to indexer: {}", e);
            IndexerError::Other(format!(
                "Unable to connect to indexer: {e}. Check the log surrounding this error for details"
            ))
        }
    }
}
