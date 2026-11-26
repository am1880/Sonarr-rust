//! Services for the `settings` feature area: the `Config` key/value
//! settings, quality profiles and definitions, custom formats, delay and
//! release profiles, naming, tags, remote path mappings, auto tagging,
//! import list exclusions and custom filters.
//!
//! Every service is built per call from an [`AppContext`]
//! (`QualityProfileService::new(&ctx)`). [`on_startup`] seeds what upstream
//! seeds at application start.

use crate::app::{AppContext, ResourceAction, ResourceEvent};

mod auto_tagging;
mod config;
mod custom_filters;
mod custom_formats;
mod decision;
mod delay_profiles;
mod import_list_exclusions;
mod naming;
mod quality_definitions;
mod quality_profiles;
mod release_profiles;
mod remote_path_mappings;
mod tags;

pub use auto_tagging::{
    auto_tagging_implementations, AutoTag, AutoTagSpecification, AutoTaggingService,
    AutoTaggingSpecificationKind,
};
pub use config::{
    Config, ConfigService, EnumSetting, CERTIFICATE_VALIDATION_TYPES, EPISODE_TITLE_REQUIRED_TYPES,
    FILE_DATE_TYPES, LIST_SYNC_KEEP_AND_TAG, LIST_SYNC_LEVEL_TYPES, PROPER_DOWNLOAD_TYPES,
    PROXY_TYPES, RESCAN_AFTER_REFRESH_TYPES, SEASON_PACK_UPGRADE_TYPES,
};
pub use custom_filters::{CustomFilter, CustomFilterId, CustomFilterService};
pub use custom_formats::{CustomFormatService, DbCustomFormatCalculator};
pub use decision::decision_settings;
pub use delay_profiles::DelayProfileService;
pub use import_list_exclusions::{
    ExclusionSortKey, ImportListExclusion, ImportListExclusionId, ImportListExclusionService,
};
pub use naming::NamingConfigService;
pub use quality_definitions::QualityDefinitionService;
pub use quality_profiles::{
    compute_ranks, default_profile, QualityProfileService, QualityProfileSizeLimit,
};
pub use release_profiles::ReleaseProfileService;
pub use remote_path_mappings::RemotePathMappingService;
pub use tags::{Tag, TagDetails, TagService};

/// Errors from the settings services.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error(transparent)]
    Db(sonarr_db::DbError),
    /// Upstream `ModelNotFoundException`.
    #[error("{entity} with ID {id} does not exist")]
    NotFound { entity: &'static str, id: i64 },
    /// Upstream `QualityProfileInUseException` (a 400 client error).
    #[error("QualityProfile [{0}] is in use.")]
    QualityProfileInUse(String),
    /// Upstream `ModelConflictException` (409).
    #[error("{0}")]
    Conflict(String),
    /// Upstream `InvalidOperationException` (400).
    #[error("{0}")]
    InvalidOperation(String),
    /// Upstream `ArgumentException` / bad input (400 here).
    #[error("{0}")]
    Invalid(String),
}

impl From<sonarr_db::DbError> for SettingsError {
    fn from(e: sonarr_db::DbError) -> Self {
        match e {
            sonarr_db::DbError::NotFound { entity, id } => SettingsError::NotFound {
                entity: model_name(entity),
                id,
            },
            other => SettingsError::Db(other),
        }
    }
}

impl From<sqlx::Error> for SettingsError {
    fn from(e: sqlx::Error) -> Self {
        SettingsError::Db(sonarr_db::DbError::Sqlx(e))
    }
}

/// Upstream's model class name for a table (used in not-found messages).
fn model_name(table: &'static str) -> &'static str {
    match table {
        "QualityProfiles" => "QualityProfile",
        "QualityDefinitions" => "QualityDefinition",
        "CustomFormats" => "CustomFormat",
        "DelayProfiles" => "DelayProfile",
        "ReleaseProfiles" => "ReleaseProfile",
        "Tags" => "Tag",
        "RemotePathMappings" => "RemotePathMapping",
        "AutoTagging" => "AutoTag",
        "ImportListExclusions" => "ImportListExclusion",
        "CustomFilters" => "CustomFilter",
        "NamingConfig" => "NamingConfig",
        other => other,
    }
}

/// Result of a settings service call.
pub type SettingsResult<T> = Result<T, SettingsError>;

/// Publishes a resource change for connected clients (upstream SignalR).
pub(crate) fn publish(
    ctx: &AppContext,
    name: &str,
    action: ResourceAction,
    resource: Option<serde_json::Value>,
) {
    ctx.events().publish(ResourceEvent {
        name: name.to_owned(),
        action,
        resource,
    });
}

/// What upstream does for the settings area at application start
/// (`ApplicationStartedEvent` handlers): insert missing quality
/// definitions, seed the default quality profiles (or their ranks), make
/// sure the default delay profile and the naming config row exist.
pub async fn on_startup(ctx: &AppContext) -> SettingsResult<()> {
    QualityDefinitionService::new(ctx)
        .insert_missing_definitions()
        .await?;
    QualityProfileService::new(ctx).seed_defaults().await?;
    DelayProfileService::new(ctx).ensure_default().await?;
    NamingConfigService::new(ctx).get().await?;
    Ok(())
}
