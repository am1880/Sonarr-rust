//! Torznab indexer (torrents over the Newznab protocol, e.g. Jackett and
//! Prowlarr), ported from upstream `NzbDrone.Core/Indexers/Torznab`.
//!
//! Capabilities, request generation and paging are shared with
//! [`crate::newznab`]; only settings and response parsing differ.

mod parser;
mod settings;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

pub use parser::parse_torznab_response;
pub use settings::{SeedCriteriaSettings, TorznabSettings, DEFAULT_MINIMUM_SEEDERS};

use crate::newznab::provider::ProviderCore;
use crate::newznab::{
    category_field_select_options, CategoryFieldSelectOption, IndexerDefinition,
    NewznabCapabilities, NewznabCapabilitiesProvider, ValidationFailure,
};
use crate::{DownloadProtocol, Indexer, IndexerError, ReleaseInfo, SearchCriteria};

/// Upstream `IndexerValidationJackettAllNotSupported`.
pub const JACKETT_ALL_WARNING: &str =
    "Jackett's all endpoint is not supported, please add indexers individually";

/// A Torznab indexer (upstream `Torznab`).
#[derive(Debug)]
pub struct Torznab {
    core: ProviderCore,
    settings: TorznabSettings,
}

impl Torznab {
    /// Upstream implementation name.
    pub const IMPLEMENTATION: &'static str = "Torznab";

    /// Creates an indexer. `capabilities` should be shared between all
    /// Newznab/Torznab indexers so `t=caps` results are cached.
    pub fn new(
        definition: IndexerDefinition,
        settings: TorznabSettings,
        client: reqwest::Client,
        capabilities: Arc<NewznabCapabilitiesProvider>,
    ) -> Self {
        Self {
            core: ProviderCore::new(definition, client, capabilities, DownloadProtocol::Torrent),
            settings,
        }
    }

    /// Creates an indexer with the default HTTP client and its own
    /// capabilities cache.
    pub fn with_defaults(
        definition: IndexerDefinition,
        settings: TorznabSettings,
    ) -> Result<Self, IndexerError> {
        let client = crate::common::http_client()?;
        let caps = Arc::new(NewznabCapabilitiesProvider::new(client.clone()));
        Ok(Self::new(definition, settings, client, caps))
    }

    pub fn settings(&self) -> &TorznabSettings {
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

    /// The newest release seen by the last RSS sync.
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
        self.core.page_size(&self.settings.newznab).await
    }

    /// The indexer's capabilities (cached).
    pub async fn capabilities(&self) -> Result<Arc<NewznabCapabilities>, IndexerError> {
        self.core
            .capabilities
            .get_capabilities(&self.settings.newznab)
            .await
    }

    /// Upstream `RequestAction("newznabCategories")`.
    pub async fn category_options(&self) -> Vec<CategoryFieldSelectOption> {
        let caps = self.capabilities().await.ok();
        category_field_select_options(caps.as_ref().map(|c| c.categories.as_slice()))
    }

    /// Settings validation (upstream `TorznabSettingsValidator`).
    pub fn validate(&self) -> Vec<ValidationFailure> {
        self.settings.validate()
    }

    /// Upstream `JackettAll`: a warning when the settings point at Jackett's
    /// aggregate endpoint.
    pub fn jackett_all_warning(&self) -> Option<ValidationFailure> {
        const MARKERS: &[&str] = &["/torznab/all", "/api/v2.0/indexers/all/results/torznab"];
        let s = &self.settings.newznab;
        let hit = MARKERS
            .iter()
            .any(|m| s.api_path.contains(m) || s.base_url.contains(m));
        hit.then(|| ValidationFailure::warning("ApiPath", JACKETT_ALL_WARNING))
    }

    /// Like [`Indexer::test`], but also returns warnings (such as the
    /// Jackett "all" endpoint warning) when the test passes.
    pub async fn test_with_warnings(&self) -> Result<Vec<ValidationFailure>, IndexerError> {
        self.core
            .test_connection(&self.settings.newznab, &parse_torznab_response)
            .await?;
        let warnings: Vec<ValidationFailure> = self.jackett_all_warning().into_iter().collect();
        self.core.test_capabilities(&self.settings.newznab).await?;
        Ok(warnings)
    }
}

#[async_trait]
impl Indexer for Torznab {
    fn name(&self) -> &str {
        Self::IMPLEMENTATION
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
        self.core
            .fetch_recent(&self.settings.newznab, &parse_torznab_response)
            .await
    }

    /// Searches the indexer. Criteria the indexer's capabilities cannot
    /// serve produce no requests and an empty result, as upstream.
    async fn search(&self, criteria: &SearchCriteria) -> Result<Vec<ReleaseInfo>, IndexerError> {
        self.core
            .search(&self.settings.newznab, &parse_torznab_response, criteria)
            .await
    }

    /// Tests connectivity and capabilities. The Jackett "all" endpoint is
    /// only a warning upstream, so it does not fail this; see
    /// [`Torznab::test_with_warnings`].
    async fn test(&self) -> Result<(), IndexerError> {
        self.test_with_warnings().await.map(|_| ())
    }
}
