//! The parts of upstream `Newznab` / `Torznab` shared by both indexer types:
//! capabilities lookup, capability-derived paging and the capability test,
//! on top of [`HttpIndexerBase`].

use std::sync::Arc;

use super::capabilities::{NewznabCapabilities, NewznabCapabilitiesProvider};
use super::request_generator::{NewznabRequestGenerator, DEFAULT_MAX_PAGES};
use super::settings::NewznabSettings;
use crate::common::fetch::map_test_error;
use crate::common::{HttpIndexerBase, IndexerResponse, PageableRequestChain};
use crate::{IndexerError, ReleaseInfo, SearchCriteria};

pub(crate) type ParseFn = dyn Fn(&IndexerResponse) -> Result<Vec<ReleaseInfo>, IndexerError> + Sync;

/// Upstream `IndexerValidationSearchParametersNotSupported`.
const SEARCH_PARAMETERS_NOT_SUPPORTED: &str = "Indexer does not support required search parameters";

#[derive(Debug)]
pub(crate) struct ProviderCore {
    pub base: HttpIndexerBase,
    pub capabilities: Arc<NewznabCapabilitiesProvider>,
    pub max_pages: usize,
}

impl ProviderCore {
    pub fn new(base: HttpIndexerBase, capabilities: Arc<NewznabCapabilitiesProvider>) -> Self {
        Self {
            base,
            capabilities,
            max_pages: DEFAULT_MAX_PAGES,
        }
    }

    /// Upstream `GetProviderPageSize` (100 when capabilities are
    /// unavailable).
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
            indexer_name: &self.base.definition().name,
            max_pages: self.max_pages,
            page_size: caps.page_size(),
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
        let page_size = usize::try_from(generator.page_size).unwrap_or(0);
        self.base
            .fetch_releases(&chain, page_size, is_recent, &|r: &IndexerResponse| {
                parse(r)
            })
            .await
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

    /// Upstream `HttpIndexerBase.TestConnection` (the request generator
    /// needs the capabilities first).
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
        let chain = self.generator(settings, &caps).recent_requests();
        self.base
            .test_connection(&chain, &|r: &IndexerResponse| parse(r))
            .await
    }

    /// Upstream `TestCapabilities`.
    pub async fn test_capabilities(&self, settings: &NewznabSettings) -> Result<(), IndexerError> {
        match self.capabilities.get_capabilities(settings).await {
            Ok(caps) if caps.supports_required_search_parameters() => Ok(()),
            Ok(_) => Err(IndexerError::Unsupported(
                SEARCH_PARAMETERS_NOT_SUPPORTED.into(),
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
