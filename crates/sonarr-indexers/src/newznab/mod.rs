//! Newznab indexer (Usenet), ported from upstream
//! `NzbDrone.Core/Indexers/Newznab`: capabilities (`t=caps`), request
//! generation for every [`crate::SearchCriteria`] variant, and RSS/XML
//! response parsing (`newznab:attr` elements, API error codes).
//!
//! The protocol pieces (capabilities, request generator, paging, XML) are
//! shared with [`crate::torznab`].

mod capabilities;
mod category_options;
mod fetch;
mod parser;
pub(crate) mod provider;
mod request_generator;
pub(crate) mod rss;
mod settings;
pub(crate) mod xml;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

pub use capabilities::{NewznabCapabilities, NewznabCapabilitiesProvider, NewznabCategory};
pub use category_options::{category_field_select_options, CategoryFieldSelectOption};
pub use fetch::{
    IndexerDefinition, IndexerRequest, PageableRequest, PageableRequestChain,
    MAX_NUM_RESULTS_PER_QUERY,
};
pub use parser::parse_newznab_response;
pub use request_generator::{NewznabRequestGenerator, DEFAULT_MAX_PAGES};
pub use rss::IndexerResponse;
pub use settings::{fail_downloads, is_valid, NewznabSettings, ValidationFailure};

pub(crate) use parser::post_process;

use self::provider::ProviderCore;
use crate::{DownloadProtocol, Indexer, IndexerError, ReleaseInfo, SearchCriteria};

/// A Newznab indexer (upstream `Newznab`).
#[derive(Debug)]
pub struct Newznab {
    core: ProviderCore,
    settings: NewznabSettings,
}

impl Newznab {
    /// Upstream implementation name.
    pub const IMPLEMENTATION: &'static str = "Newznab";

    /// Creates an indexer. `capabilities` should be shared between all
    /// Newznab/Torznab indexers so `t=caps` results are cached.
    pub fn new(
        definition: IndexerDefinition,
        settings: NewznabSettings,
        client: reqwest::Client,
        capabilities: Arc<NewznabCapabilitiesProvider>,
    ) -> Self {
        Self {
            core: ProviderCore::new(definition, client, capabilities, DownloadProtocol::Usenet),
            settings,
        }
    }

    /// Creates an indexer with the default HTTP client and its own
    /// capabilities cache.
    pub fn with_defaults(
        definition: IndexerDefinition,
        settings: NewznabSettings,
    ) -> Result<Self, IndexerError> {
        let client = crate::common::http_client()?;
        let caps = Arc::new(NewznabCapabilitiesProvider::new(client.clone()));
        Ok(Self::new(definition, settings, client, caps))
    }

    pub fn settings(&self) -> &NewznabSettings {
        &self.settings
    }

    pub fn definition(&self) -> &IndexerDefinition {
        &self.core.definition
    }

    /// Minimum interval between requests to this indexer (default 2s).
    pub fn set_rate_limit(&self, interval: Duration) {
        self.core.rate_limiter.set_interval(interval);
    }

    /// Maximum pages fetched per query (default 30).
    pub fn set_max_pages(&mut self, max_pages: usize) {
        self.core.max_pages = max_pages;
    }

    /// The newest release seen by the last RSS sync (upstream
    /// `IndexerStatus.LastRssSyncReleaseInfo`), used to stop paging.
    pub fn last_rss_release(&self) -> Option<ReleaseInfo> {
        self.core
            .last_rss_release
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    /// Restores the RSS sync state (e.g. from the indexer status table).
    pub fn set_last_rss_release(&self, release: Option<ReleaseInfo>) {
        if let Ok(mut g) = self.core.last_rss_release.lock() {
            *g = release;
        }
    }

    /// Page size from the indexer's capabilities (upstream `PageSize`).
    pub async fn page_size(&self) -> i32 {
        self.core.page_size(&self.settings).await
    }

    /// The indexer's capabilities (cached).
    pub async fn capabilities(&self) -> Result<Arc<NewznabCapabilities>, IndexerError> {
        self.core
            .capabilities
            .get_capabilities(&self.settings)
            .await
    }

    /// Upstream `RequestAction("newznabCategories")`: category options for
    /// the settings UI, falling back to the default TV categories.
    pub async fn category_options(&self) -> Vec<CategoryFieldSelectOption> {
        let categories = if self.settings.base_url.trim().is_empty()
            || self.settings.api_path.trim().is_empty()
        {
            None
        } else {
            self.capabilities().await.ok()
        };
        category_field_select_options(categories.as_ref().map(|c| c.categories.as_slice()))
    }

    /// Settings validation (upstream `NewznabSettingsValidator`).
    pub fn validate(&self) -> Vec<ValidationFailure> {
        self.settings.validate()
    }
}

#[async_trait]
impl Indexer for Newznab {
    fn name(&self) -> &str {
        Self::IMPLEMENTATION
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Usenet
    }

    fn supports_rss(&self) -> bool {
        true
    }

    fn supports_search(&self) -> bool {
        true
    }

    async fn fetch_recent(&self) -> Result<Vec<ReleaseInfo>, IndexerError> {
        self.core
            .fetch_recent(&self.settings, &parse_newznab_response)
            .await
    }

    /// Searches the indexer. Criteria the indexer's capabilities cannot
    /// serve produce no requests and an empty result, as upstream.
    async fn search(&self, criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        self.core
            .search(&self.settings, &parse_newznab_response, criteria)
            .await
    }

    async fn test(&self) -> Result<(), IndexerError> {
        self.core
            .test(&self.settings, &parse_newznab_response)
            .await
    }
}
