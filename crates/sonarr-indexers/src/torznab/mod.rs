//! Torznab indexer (torrents over the Newznab protocol, e.g. Jackett and
//! Prowlarr), ported from upstream `NzbDrone.Core/Indexers/Torznab`.
//!
//! Capabilities, request generation and paging are shared with
//! [`crate::newznab`]; only settings and response parsing differ.

mod parser;
mod settings;

use std::sync::Arc;

use async_trait::async_trait;

pub use parser::parse_torznab_response;
pub use settings::TorznabSettings;

use crate::common::{HttpIndexerBase, ValidationFailure, ValidationResult};
use crate::newznab::provider::ProviderCore;
use crate::newznab::{
    category_field_select_options, CategoryFieldSelectOption, NewznabCapabilities,
    NewznabCapabilitiesProvider,
};
use crate::{
    delegate_to_base, DownloadProtocol, Indexer, IndexerDefinition, IndexerError, ReleaseInfo,
    SearchCriteria,
};

/// Upstream `IndexerValidationJackettAllNotSupported`.
pub const JACKETT_ALL_WARNING: &str =
    "Jackett's all endpoint is not supported, please add indexers individually";
/// Upstream `IndexerValidationJackettAllNotSupportedHelpText`.
pub const JACKETT_ALL_HELP_TEXT: &str =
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
    pub const DISPLAY_NAME: &'static str = "Torznab";

    /// Creates an indexer. `capabilities` should be shared between all
    /// Newznab/Torznab indexers so `t=caps` results are cached.
    pub fn new(
        definition: IndexerDefinition,
        settings: TorznabSettings,
        client: reqwest::Client,
        capabilities: Arc<NewznabCapabilitiesProvider>,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Torrent),
            settings,
            capabilities,
        )
    }

    /// Creates an indexer with its own capabilities cache.
    pub fn with_default_capabilities(
        definition: IndexerDefinition,
        settings: TorznabSettings,
        client: reqwest::Client,
    ) -> Self {
        let caps = Arc::new(NewznabCapabilitiesProvider::new(client.clone()));
        Self::new(definition, settings, client, caps)
    }

    pub fn from_base(
        base: HttpIndexerBase,
        settings: TorznabSettings,
        capabilities: Arc<NewznabCapabilitiesProvider>,
    ) -> Self {
        Self {
            core: ProviderCore::new(base, capabilities),
            settings,
        }
    }

    pub fn settings(&self) -> &TorznabSettings {
        &self.settings
    }

    /// Maximum pages fetched per query (default 30).
    pub fn set_max_pages(&mut self, max_pages: usize) {
        self.core.max_pages = max_pages;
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

    /// Upstream `JackettAll`: a warning when the settings point at Jackett's
    /// aggregate endpoint.
    pub fn jackett_all_warning(&self) -> Option<ValidationFailure> {
        const MARKERS: &[&str] = &["/torznab/all", "/api/v2.0/indexers/all/results/torznab"];
        let s = &self.settings.newznab;
        let hit = MARKERS
            .iter()
            .any(|m| s.api_path.contains(m) || s.base_url.contains(m));
        hit.then(|| {
            ValidationFailure::warning("ApiPath", JACKETT_ALL_WARNING)
                .with_detailed_description(JACKETT_ALL_HELP_TEXT)
        })
    }
}

#[async_trait]
impl Indexer for Torznab {
    delegate_to_base!(core.base);

    fn name(&self) -> &str {
        Self::DISPLAY_NAME
    }

    fn implementation(&self) -> &'static str {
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

    /// Upstream `TorznabSettingsValidator`.
    fn validate(&self) -> ValidationResult {
        self.settings.validate()
    }

    /// Upstream `Torznab.Test`: `TestConnection`, then the Jackett "all"
    /// endpoint warning, then `TestCapabilities`.
    async fn test(&self) -> Result<Vec<ValidationFailure>, IndexerError> {
        self.core
            .test_connection(&self.settings.newznab, &parse_torznab_response)
            .await?;
        let warnings: Vec<ValidationFailure> = self.jackett_all_warning().into_iter().collect();
        self.core.test_capabilities(&self.settings.newznab).await?;
        Ok(warnings)
    }
}
