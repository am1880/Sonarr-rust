//! Newznab indexer (Usenet), ported from upstream
//! `NzbDrone.Core/Indexers/Newznab`: capabilities (`t=caps`), request
//! generation for every [`crate::SearchCriteria`] variant, and RSS/XML
//! response parsing (`newznab:attr` elements, API error codes).
//!
//! The protocol pieces (capabilities, request generator, provider core) are
//! shared with [`crate::torznab`]; the HTTP plumbing lives in
//! [`crate::common`].

mod capabilities;
mod category_options;
mod parser;
pub(crate) mod provider;
mod request_generator;
mod settings;

use std::sync::Arc;

use async_trait::async_trait;

pub use capabilities::{NewznabCapabilities, NewznabCapabilitiesProvider, NewznabCategory};
pub use category_options::{category_field_select_options, CategoryFieldSelectOption};
pub use parser::parse_newznab_response;
pub use request_generator::{NewznabRequestGenerator, DEFAULT_MAX_PAGES};
pub use settings::{fail_downloads, NewznabSettings};

pub(crate) use parser::pre_process_unless_xml;

use self::provider::ProviderCore;
use crate::common::{HttpIndexerBase, ValidationFailure, ValidationResult};
use crate::{
    delegate_to_base, DownloadProtocol, Indexer, IndexerDefinition, IndexerError, ReleaseInfo,
    SearchCriteria,
};

/// A Newznab indexer (upstream `Newznab`).
#[derive(Debug)]
pub struct Newznab {
    core: ProviderCore,
    settings: NewznabSettings,
}

impl Newznab {
    /// Upstream implementation name.
    pub const IMPLEMENTATION: &'static str = "Newznab";
    pub const DISPLAY_NAME: &'static str = "Newznab";

    /// Creates an indexer. `capabilities` should be shared between all
    /// Newznab/Torznab indexers so `t=caps` results are cached.
    pub fn new(
        definition: IndexerDefinition,
        settings: NewznabSettings,
        client: reqwest::Client,
        capabilities: Arc<NewznabCapabilitiesProvider>,
    ) -> Self {
        Self::from_base(
            HttpIndexerBase::new(definition, client, DownloadProtocol::Usenet),
            settings,
            capabilities,
        )
    }

    /// Creates an indexer with its own capabilities cache.
    pub fn with_default_capabilities(
        definition: IndexerDefinition,
        settings: NewznabSettings,
        client: reqwest::Client,
    ) -> Self {
        let caps = Arc::new(NewznabCapabilitiesProvider::new(client.clone()));
        Self::new(definition, settings, client, caps)
    }

    pub fn from_base(
        base: HttpIndexerBase,
        settings: NewznabSettings,
        capabilities: Arc<NewznabCapabilitiesProvider>,
    ) -> Self {
        Self {
            core: ProviderCore::new(base, capabilities),
            settings,
        }
    }

    pub fn settings(&self) -> &NewznabSettings {
        &self.settings
    }

    /// Maximum pages fetched per query (default 30).
    pub fn set_max_pages(&mut self, max_pages: usize) {
        self.core.max_pages = max_pages;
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
}

#[async_trait]
impl Indexer for Newznab {
    delegate_to_base!(core.base);

    fn name(&self) -> &str {
        Self::DISPLAY_NAME
    }

    fn implementation(&self) -> &'static str {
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

    /// Upstream `NewznabSettingsValidator`.
    fn validate(&self) -> ValidationResult {
        self.settings.validate()
    }

    /// Upstream `Newznab.Test`: `TestConnection`, then `TestCapabilities`.
    async fn test(&self) -> Result<Vec<ValidationFailure>, IndexerError> {
        self.core
            .test_connection(&self.settings, &parse_newznab_response)
            .await?;
        self.core.test_capabilities(&self.settings).await?;
        Ok(Vec::new())
    }
}
