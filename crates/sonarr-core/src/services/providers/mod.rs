//! Provider definitions and live provider instances: indexers, download
//! clients, notifications, import lists and metadata consumers.
//!
//! Ported from upstream `ThingiProvider/ProviderFactory.cs`,
//! `ThingiProvider/Status/*`, `Indexers/IndexerFactory.cs`,
//! `Download/DownloadClientFactory.cs`, `Download/DownloadClientProvider.cs`,
//! `Notifications/NotificationFactory.cs`, `ImportLists/ImportListFactory.cs`
//! and `Extras/Metadata/MetadataFactory.cs`.
//!
//! - [`ProviderService<K>`] is the generic factory: definition CRUD over
//!   the provider table, schema templates and presets, settings validation,
//!   `test`, `test_all`, provider actions. `K` is one of the
//!   [`ProviderKind`] markers ([`IndexerKind`], [`DownloadClientKind`],
//!   [`NotificationKind`], [`ImportListKind`], [`MetadataKind`]).
//! - Type-specific selection lives in [`indexers`], [`download_clients`]
//!   and [`notifications`]; live instances are cached per definition id and
//!   configuration hash in the context's extensions, so clients keep their
//!   cookies and sessions; the cache entry is dropped on update / delete.
//! - [`status`] records failures with upstream's escalating back-off.
//! - [`ports`] implements the decision engine's `IndexerLookup` and the
//!   parser's `IndexerSettingsLookup`, and the download crate's
//!   `ClientPorts`.
//!
//! Provider settings hold credentials: they are never logged.

pub mod catalog;
pub mod download_clients;
pub mod fields;
pub mod indexers;
mod instances;
pub mod kinds;
pub mod notifications;
pub mod ports;
mod service;
pub mod status;

use std::collections::BTreeSet;

pub use catalog::{
    info_link, ImplementationInfo, NotificationSupports, ProviderMessageInfo, ProviderMessageKind,
};
pub use download_clients::{DownloadClientSelectionError, LiveDownloadClient};
pub use fields::{FieldSelectOption, ProviderField, SubmittedField, PRIVATE_VALUE};
pub use indexers::LiveIndexer;
pub use kinds::{
    DownloadClientExtra, DownloadClientKind, ImportListExtra, ImportListKind, IndexerExtra,
    IndexerKind, MetadataExtra, MetadataKind, NotificationExtra, NotificationKind, ProviderKind,
};
pub use notifications::LiveNotification;
pub use service::{DefaultDefinition, ProviderEnvironment, ProviderService, TestAllResult};
pub use status::{
    BackoffPolicy, DownloadClientStatusService, ImportListStatusService, IndexerStatusService,
    NotificationStatusService, ProviderStatusService, RuntimeStart,
};

use crate::app::AppContext;

/// Indexer definitions service (upstream `IndexerFactory`).
pub type IndexerService = ProviderService<IndexerKind>;
/// Download client definitions service (upstream `DownloadClientFactory`).
pub type DownloadClientService = ProviderService<DownloadClientKind>;
/// Notification definitions service (upstream `NotificationFactory`).
pub type NotificationService = ProviderService<NotificationKind>;
/// Import list definitions service (upstream `ImportListFactory`).
pub type ImportListService = ProviderService<ImportListKind>;
/// Metadata consumer definitions service (upstream `MetadataFactory`).
pub type MetadataService = ProviderService<MetadataKind>;

/// Errors of the provider services.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error(transparent)]
    Db(#[from] sonarr_db::DbError),
    /// The definition does not exist (upstream `ModelNotFoundException`).
    #[error("{kind} with id {id} not found")]
    NotFound { kind: &'static str, id: i32 },
    /// No implementation with that name is known.
    #[error("unknown {kind} implementation '{implementation}'")]
    UnknownImplementation {
        kind: &'static str,
        implementation: String,
    },
    /// Building the provider from its settings failed.
    #[error("{0}")]
    Invalid(String),
    /// Upstream `DownloadClientUnavailableException` /
    /// `ResolveDownloadClientException` / `ResolveIndexerException`.
    #[error("{0}")]
    Unavailable(String),
}

/// Result of the provider services.
pub type ProviderResult<T> = Result<T, ProviderError>;

/// A validation failure from settings validation or a provider test
/// (upstream `NzbDroneValidationFailure`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderFailure {
    /// Upstream property name (PascalCase, e.g. `"BaseUrl"`), empty for a
    /// failure of the whole provider.
    pub property_name: String,
    pub error_message: String,
    pub is_warning: bool,
    pub detailed_description: Option<String>,
    pub info_link: Option<String>,
}

impl ProviderFailure {
    pub fn error(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            property_name: property.into(),
            error_message: message.into(),
            ..Self::default()
        }
    }

    pub fn warning(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            is_warning: true,
            ..Self::error(property, message)
        }
    }
}

/// Whether `failures` contains an error (warnings do not count).
pub fn has_errors(failures: &[ProviderFailure]) -> bool {
    failures.iter().any(|f| !f.is_warning)
}

/// A stored provider definition (upstream `ProviderDefinition` plus the
/// kind-specific columns in `extra`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderDefinition<X> {
    pub id: i32,
    pub name: String,
    /// Upstream class name, e.g. `"Newznab"`.
    pub implementation: String,
    /// Settings class name, e.g. `"NewznabSettings"`.
    pub config_contract: String,
    /// The settings document (camelCase JSON, upstream's stored format).
    pub settings: serde_json::Value,
    pub tags: BTreeSet<i32>,
    pub extra: X,
}

/// Indexer definition.
pub type IndexerDefinition = ProviderDefinition<IndexerExtra>;
/// Download client definition.
pub type DownloadClientDefinition = ProviderDefinition<DownloadClientExtra>;
/// Notification definition.
pub type NotificationDefinition = ProviderDefinition<NotificationExtra>;
/// Import list definition.
pub type ImportListDefinition = ProviderDefinition<ImportListExtra>;
/// Metadata consumer definition.
pub type MetadataDefinition = ProviderDefinition<MetadataExtra>;

/// Upstream's tag rule for providers: a provider without tags applies to
/// everything, one with tags only where at least one tag matches.
pub fn tags_match(provider_tags: &BTreeSet<i32>, tags: &BTreeSet<i32>) -> bool {
    provider_tags.is_empty() || !provider_tags.is_disjoint(tags)
}

/// Start-up work: records the start time for the status grace period and
/// seeds the default `Metadata` rows (upstream
/// `MetadataFactory.InitializeProviders`).
///
/// Unlike upstream, definitions of implementations we do not know are not
/// deleted (`RemoveMissingImplementations`): a database can hold a provider
/// a newer (or older) upstream has and this version does not, and its
/// definition must survive a swap in both directions. Such rows are logged
/// here, hidden from the provider services (as upstream, which no longer has
/// them) and never modified.
pub async fn on_startup(ctx: &AppContext) -> ProviderResult<()> {
    let _ = status::runtime_start(ctx);
    warn_unknown(&IndexerService::new(ctx)).await?;
    warn_unknown(&DownloadClientService::new(ctx)).await?;
    warn_unknown(&NotificationService::new(ctx)).await?;
    warn_unknown(&ImportListService::new(ctx)).await?;
    warn_unknown(&MetadataService::new(ctx)).await?;
    MetadataService::new(ctx).initialize_defaults().await?;
    Ok(())
}

async fn warn_unknown<K: ProviderKind>(svc: &ProviderService<K>) -> ProviderResult<()> {
    for d in svc.unknown().await? {
        tracing::warn!(
            "Ignoring {} '{}': implementation '{}' is not available in this version; its stored definition is kept unchanged",
            K::DISPLAY,
            d.name,
            d.implementation
        );
    }
    Ok(())
}
