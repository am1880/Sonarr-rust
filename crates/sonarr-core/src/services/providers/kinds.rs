//! The five provider kinds: their rows, kind-specific definition fields,
//! catalogue, schema and test behaviour (upstream's per-type factories and
//! `SetProviderCharacteristics`).

use std::collections::BTreeSet;
use std::fmt::Debug;

use async_trait::async_trait;
use chrono::TimeDelta;
use serde_json::{json, Value};
use sonarr_db::repositories::providers::{
    DownloadClientRow, ImportListRow, IndexerRow, MetadataRow, NotificationRow, Table,
};

use super::catalog::{self, ImplementationInfo};
use super::fields::{self, ProviderField};
use super::service::ProviderEnvironment;
use super::status::ProviderStatusService;
use super::{instances, ProviderDefinition, ProviderError, ProviderFailure, ProviderResult};

/// One provider kind (indexers, download clients, ...).
#[async_trait]
pub trait ProviderKind: Send + Sync + Sized + 'static {
    /// The table row.
    type Row: Table + Clone + Send + Sync + 'static;
    /// The kind-specific definition columns.
    type Extra: Clone + Debug + Default + PartialEq + Send + Sync + 'static;

    /// Upstream resource name (`"indexer"`, `"downloadclient"`, ...).
    const RESOURCE: &'static str;
    /// Human name used in errors.
    const DISPLAY: &'static str;

    fn from_row(row: Self::Row) -> ProviderDefinition<Self::Extra>;
    fn to_row(definition: &ProviderDefinition<Self::Extra>) -> Self::Row;

    /// Upstream `ProviderDefinition.Enable`.
    fn enable(extra: &Self::Extra) -> bool;

    /// Every implementation of this kind.
    fn implementations() -> Vec<ImplementationInfo>;

    /// Settings fields with default values (empty for an unknown
    /// implementation).
    fn schema(implementation: &str) -> Vec<ProviderField>;

    /// Default settings document of a new provider.
    fn default_settings(implementation: &str) -> Option<Value>;

    /// Upstream `GetDefaultDefinitions` entry for an implementation.
    fn default_definition(info: &ImplementationInfo) -> ProviderDefinition<Self::Extra> {
        ProviderDefinition {
            id: 0,
            name: String::new(),
            implementation: info.implementation.clone(),
            config_contract: info.config_contract.clone(),
            settings: Self::default_settings(&info.implementation).unwrap_or(json!({})),
            tags: BTreeSet::new(),
            extra: Self::Extra::default(),
        }
    }

    /// Upstream `GetPresetDefinitions`.
    fn presets(_info: &ImplementationInfo) -> Vec<ProviderDefinition<Self::Extra>> {
        Vec::new()
    }

    /// Upstream `Settings.Validate()`.
    async fn validate_settings(
        _env: &ProviderEnvironment,
        _definition: &ProviderDefinition<Self::Extra>,
    ) -> Vec<ProviderFailure> {
        Vec::new()
    }

    /// Upstream `Test()`: every failure, warnings included.
    async fn test(
        _env: &ProviderEnvironment,
        _definition: &ProviderDefinition<Self::Extra>,
    ) -> ProviderResult<Vec<ProviderFailure>> {
        Ok(Vec::new())
    }

    /// Records a test result in the status table (upstream factories'
    /// `Test` override). No-op for kinds without status.
    async fn record_test_result(
        _env: &ProviderEnvironment,
        _id: i32,
        _passed: bool,
    ) -> ProviderResult<()> {
        Ok(())
    }

    /// Upstream `RequestAction`; `None` for an unknown action.
    async fn request_action(
        _env: &ProviderEnvironment,
        _definition: &ProviderDefinition<Self::Extra>,
        _action: &str,
        _query: &[(String, String)],
    ) -> ProviderResult<Option<Value>> {
        Ok(None)
    }

    /// Clean-up after a definition was deleted (status row, cached
    /// instance).
    async fn on_deleted(_env: &ProviderEnvironment, _id: i32) -> ProviderResult<()> {
        Ok(())
    }

    /// Drops the cached instance of a changed definition.
    fn invalidate(_env: &ProviderEnvironment, _id: i32) {}
}

fn find_info(infos: &[ImplementationInfo], implementation: &str) -> Option<ImplementationInfo> {
    infos
        .iter()
        .find(|i| i.implementation.eq_ignore_ascii_case(implementation))
        .cloned()
}

/// The implementation `implementation` of kind `K`.
pub fn implementation_info<K: ProviderKind>(implementation: &str) -> Option<ImplementationInfo> {
    find_info(&K::implementations(), implementation)
}

// ---------------------------------------------------------------------------
// Indexers
// ---------------------------------------------------------------------------

/// Marker for indexers.
#[derive(Debug, Clone, Copy, Default)]
pub struct IndexerKind;

/// Kind-specific columns of `Indexers`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerExtra {
    pub enable_rss: bool,
    pub enable_automatic_search: bool,
    pub enable_interactive_search: bool,
    pub priority: i32,
    pub download_client_id: i32,
    pub season_search_maximum_single_episode_age: i32,
}

impl Default for IndexerExtra {
    fn default() -> Self {
        Self {
            enable_rss: false,
            enable_automatic_search: false,
            enable_interactive_search: false,
            priority: 25,
            download_client_id: 0,
            season_search_maximum_single_episode_age: 0,
        }
    }
}

fn indexer_failure(f: &sonarr_indexers::ValidationFailure) -> ProviderFailure {
    ProviderFailure {
        property_name: f.property_name.clone(),
        error_message: f.error_message.clone(),
        is_warning: f.is_warning,
        detailed_description: f.detailed_description.clone(),
        info_link: None,
    }
}

#[async_trait]
impl ProviderKind for IndexerKind {
    type Row = IndexerRow;
    type Extra = IndexerExtra;
    const RESOURCE: &'static str = "indexer";
    const DISPLAY: &'static str = "Indexer";

    fn from_row(row: IndexerRow) -> ProviderDefinition<IndexerExtra> {
        ProviderDefinition {
            id: row.id,
            name: row.name,
            implementation: row.implementation,
            config_contract: row.config_contract.unwrap_or_default(),
            settings: row.settings,
            tags: row.tags,
            extra: IndexerExtra {
                enable_rss: row.enable_rss,
                enable_automatic_search: row.enable_automatic_search,
                enable_interactive_search: row.enable_interactive_search,
                priority: row.priority,
                download_client_id: row.download_client_id,
                season_search_maximum_single_episode_age: row
                    .season_search_maximum_single_episode_age,
            },
        }
    }

    fn to_row(d: &ProviderDefinition<IndexerExtra>) -> IndexerRow {
        IndexerRow {
            id: d.id,
            name: d.name.clone(),
            implementation: d.implementation.clone(),
            settings: fields::stored_settings(&d.settings),
            config_contract: Some(d.config_contract.clone()),
            enable_rss: d.extra.enable_rss,
            enable_automatic_search: d.extra.enable_automatic_search,
            enable_interactive_search: d.extra.enable_interactive_search,
            priority: d.extra.priority,
            tags: d.tags.clone(),
            download_client_id: d.extra.download_client_id,
            season_search_maximum_single_episode_age: d
                .extra
                .season_search_maximum_single_episode_age,
        }
    }

    fn enable(e: &IndexerExtra) -> bool {
        e.enable_rss || e.enable_automatic_search || e.enable_interactive_search
    }

    fn implementations() -> Vec<ImplementationInfo> {
        catalog::indexer_implementations()
    }

    fn schema(implementation: &str) -> Vec<ProviderField> {
        sonarr_indexers::settings_schema(implementation)
            .into_iter()
            .map(fields::from_indexer)
            .collect()
    }

    fn default_settings(implementation: &str) -> Option<Value> {
        sonarr_indexers::default_settings(implementation)
    }

    fn default_definition(info: &ImplementationInfo) -> ProviderDefinition<IndexerExtra> {
        let base = ProviderDefinition {
            implementation: info.implementation.clone(),
            config_contract: info.config_contract.clone(),
            settings: Self::default_settings(&info.implementation).unwrap_or(json!({})),
            ..Default::default()
        };
        match sonarr_indexers::default_definition(&info.implementation) {
            Some(p) => ProviderDefinition {
                name: p.name,
                settings: p.settings,
                extra: IndexerExtra {
                    enable_rss: p.enable_rss,
                    enable_automatic_search: p.enable_automatic_search,
                    enable_interactive_search: p.enable_interactive_search,
                    ..IndexerExtra::default()
                },
                ..base
            },
            None => base,
        }
    }

    fn presets(info: &ImplementationInfo) -> Vec<ProviderDefinition<IndexerExtra>> {
        sonarr_indexers::presets(&info.implementation)
            .into_iter()
            .map(|p| ProviderDefinition {
                name: p.name,
                implementation: info.implementation.clone(),
                config_contract: info.config_contract.clone(),
                settings: p.settings,
                extra: IndexerExtra {
                    enable_rss: p.enable_rss,
                    enable_automatic_search: p.enable_automatic_search,
                    enable_interactive_search: p.enable_interactive_search,
                    ..IndexerExtra::default()
                },
                ..Default::default()
            })
            .collect()
    }

    async fn validate_settings(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<IndexerExtra>,
    ) -> Vec<ProviderFailure> {
        match instances::build_indexer(env, d) {
            Ok(indexer) => indexer.validate().iter().map(indexer_failure).collect(),
            Err(e) => vec![ProviderFailure::error("", e.to_string())],
        }
    }

    async fn test(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<IndexerExtra>,
    ) -> ProviderResult<Vec<ProviderFailure>> {
        let indexer = instances::indexer_instance(env, d).await?;
        Ok(match indexer.test().await {
            Ok(warnings) => warnings.iter().map(indexer_failure).collect(),
            Err(e) => vec![indexer_failure(&e.to_validation_failure())],
        })
    }

    async fn record_test_result(
        env: &ProviderEnvironment,
        id: i32,
        passed: bool,
    ) -> ProviderResult<()> {
        let status = ProviderStatusService::indexers(&env.ctx);
        if passed {
            status.record_success(id).await
        } else {
            status.record_failure(id, None).await
        }
    }

    async fn request_action(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<IndexerExtra>,
        action: &str,
        _query: &[(String, String)],
    ) -> ProviderResult<Option<Value>> {
        // API paths arrive lower-cased; upstream routing is case-insensitive.
        if !action.eq_ignore_ascii_case("newznabCategories") {
            return Ok(None);
        }
        let options = instances::newznab_category_options(env, d).await?;
        Ok(options.map(|options| json!({ "options": options })))
    }

    async fn on_deleted(env: &ProviderEnvironment, id: i32) -> ProviderResult<()> {
        Self::invalidate(env, id);
        ProviderStatusService::indexers(&env.ctx)
            .delete_for_provider(id)
            .await
    }

    fn invalidate(env: &ProviderEnvironment, id: i32) {
        instances::indexer_cache(&env.ctx).remove(id);
    }
}

// ---------------------------------------------------------------------------
// Download clients
// ---------------------------------------------------------------------------

/// Marker for download clients.
#[derive(Debug, Clone, Copy, Default)]
pub struct DownloadClientKind;

/// Kind-specific columns of `DownloadClients`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadClientExtra {
    pub enable: bool,
    pub priority: i32,
    pub remove_completed_downloads: bool,
    pub remove_failed_downloads: bool,
}

impl Default for DownloadClientExtra {
    fn default() -> Self {
        Self {
            enable: false,
            priority: 1,
            remove_completed_downloads: true,
            remove_failed_downloads: true,
        }
    }
}

fn download_failure(f: &sonarr_download::ValidationFailure) -> ProviderFailure {
    ProviderFailure {
        property_name: f.property_name.clone(),
        error_message: f.message.clone(),
        is_warning: f.is_warning,
        detailed_description: f.detailed_description.clone(),
        info_link: f.info_link.clone(),
    }
}

/// Upstream's FluentValidation display name of a PascalCase property
/// (`"UrlBase"` -> `"Url Base"`).
fn display_name(property: &str) -> String {
    let mut out = String::new();
    for (i, c) in property.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

fn pascal(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The settings rules all network download clients share (`Host` not
/// empty, `Port` in range); the provider crate exposes no settings-only
/// validation of its own.
fn download_settings_failures(settings: &Value) -> Vec<ProviderFailure> {
    let mut failures = Vec::new();
    if let Some(host) = fields::get_path(settings, "host") {
        if host.as_str().is_none_or(|h| h.trim().is_empty()) {
            failures.push(ProviderFailure::error(
                "Host",
                format!("'{}' must not be empty.", display_name("Host")),
            ));
        }
    }
    if let Some(port) = fields::get_path(settings, "port") {
        let valid = port.as_i64().is_some_and(|p| (1..=65535).contains(&p));
        if !valid {
            failures.push(ProviderFailure::error(
                "Port",
                "'Port' must be between 1 and 65535.",
            ));
        }
    }
    for folder in ["torrentFolder", "watchFolder", "nzbFolder"] {
        if let Some(v) = fields::get_path(settings, folder) {
            if v.as_str().is_none_or(|p| p.trim().is_empty()) {
                let prop = pascal(folder);
                failures.push(ProviderFailure::error(
                    prop.clone(),
                    format!("'{}' must not be empty.", display_name(&prop)),
                ));
            }
        }
    }
    failures
}

#[async_trait]
impl ProviderKind for DownloadClientKind {
    type Row = DownloadClientRow;
    type Extra = DownloadClientExtra;
    const RESOURCE: &'static str = "downloadclient";
    const DISPLAY: &'static str = "Download client";

    fn from_row(row: DownloadClientRow) -> ProviderDefinition<DownloadClientExtra> {
        ProviderDefinition {
            id: row.id,
            name: row.name,
            implementation: row.implementation,
            config_contract: row.config_contract,
            settings: row.settings,
            tags: row.tags,
            extra: DownloadClientExtra {
                enable: row.enable,
                priority: row.priority,
                remove_completed_downloads: row.remove_completed_downloads,
                remove_failed_downloads: row.remove_failed_downloads,
            },
        }
    }

    fn to_row(d: &ProviderDefinition<DownloadClientExtra>) -> DownloadClientRow {
        DownloadClientRow {
            id: d.id,
            enable: d.extra.enable,
            name: d.name.clone(),
            implementation: d.implementation.clone(),
            settings: fields::stored_settings(&d.settings),
            config_contract: d.config_contract.clone(),
            priority: d.extra.priority,
            remove_completed_downloads: d.extra.remove_completed_downloads,
            remove_failed_downloads: d.extra.remove_failed_downloads,
            tags: d.tags.clone(),
        }
    }

    fn enable(e: &DownloadClientExtra) -> bool {
        e.enable
    }

    fn implementations() -> Vec<ImplementationInfo> {
        catalog::download_client_implementations()
    }

    fn schema(implementation: &str) -> Vec<ProviderField> {
        sonarr_download::settings_schema(implementation)
            .into_iter()
            .map(fields::from_download)
            .collect()
    }

    fn default_settings(implementation: &str) -> Option<Value> {
        sonarr_download::default_settings(implementation)
    }

    async fn validate_settings(
        _env: &ProviderEnvironment,
        d: &ProviderDefinition<DownloadClientExtra>,
    ) -> Vec<ProviderFailure> {
        download_settings_failures(&d.settings)
    }

    async fn test(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<DownloadClientExtra>,
    ) -> ProviderResult<Vec<ProviderFailure>> {
        let client = instances::download_client_instance(env, d).await?;
        Ok(client
            .validate()
            .await
            .iter()
            .map(download_failure)
            .collect())
    }

    async fn record_test_result(
        env: &ProviderEnvironment,
        id: i32,
        passed: bool,
    ) -> ProviderResult<()> {
        let status = ProviderStatusService::download_clients(&env.ctx);
        if passed {
            status.record_success(id).await
        } else {
            status.record_failure(id, None).await
        }
    }

    async fn on_deleted(env: &ProviderEnvironment, id: i32) -> ProviderResult<()> {
        Self::invalidate(env, id);
        ProviderStatusService::download_clients(&env.ctx)
            .delete_for_provider(id)
            .await
    }

    fn invalidate(env: &ProviderEnvironment, id: i32) {
        instances::download_client_cache(&env.ctx).remove(id);
    }
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

/// Marker for notifications (connections).
#[derive(Debug, Clone, Copy, Default)]
pub struct NotificationKind;

/// Kind-specific columns of `Notifications`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotificationExtra {
    pub on_grab: bool,
    pub on_download: bool,
    pub on_upgrade: bool,
    pub on_import_complete: bool,
    pub on_rename: bool,
    pub on_series_add: bool,
    pub on_series_delete: bool,
    pub on_episode_file_delete: bool,
    pub on_episode_file_delete_for_upgrade: bool,
    pub on_health_issue: bool,
    pub include_health_warnings: bool,
    pub on_health_restored: bool,
    pub on_application_update: bool,
    pub on_manual_interaction_required: bool,
}

impl NotificationExtra {
    /// Whether the definition is enabled for `event` (upstream
    /// `On*Enabled` filters).
    pub fn is_enabled_for(&self, event: sonarr_notify::NotificationEvent) -> bool {
        use sonarr_notify::NotificationEvent as E;
        match event {
            E::Grab => self.on_grab,
            E::Download => self.on_download,
            E::Upgrade => self.on_upgrade,
            E::ImportComplete => self.on_import_complete,
            E::Rename => self.on_rename,
            E::SeriesAdd => self.on_series_add,
            E::SeriesDelete => self.on_series_delete,
            E::EpisodeFileDelete => self.on_episode_file_delete,
            E::EpisodeFileDeleteForUpgrade => self.on_episode_file_delete_for_upgrade,
            E::HealthIssue => self.on_health_issue,
            E::HealthRestored => self.on_health_restored,
            E::ApplicationUpdate => self.on_application_update,
            E::ManualInteractionRequired => self.on_manual_interaction_required,
        }
    }
}

fn notify_failure(f: &sonarr_notify::ValidationFailure) -> ProviderFailure {
    ProviderFailure {
        property_name: f.property_name.clone(),
        error_message: f.error_message.clone(),
        is_warning: f.is_warning,
        ..Default::default()
    }
}

#[async_trait]
impl ProviderKind for NotificationKind {
    type Row = NotificationRow;
    type Extra = NotificationExtra;
    const RESOURCE: &'static str = "notification";
    const DISPLAY: &'static str = "Notification";

    fn from_row(row: NotificationRow) -> ProviderDefinition<NotificationExtra> {
        ProviderDefinition {
            id: row.id,
            name: row.name,
            implementation: row.implementation,
            config_contract: row.config_contract.unwrap_or_default(),
            settings: row.settings,
            tags: row.tags,
            extra: NotificationExtra {
                on_grab: row.on_grab,
                on_download: row.on_download,
                on_upgrade: row.on_upgrade,
                on_import_complete: row.on_import_complete,
                on_rename: row.on_rename,
                on_series_add: row.on_series_add,
                on_series_delete: row.on_series_delete,
                on_episode_file_delete: row.on_episode_file_delete,
                on_episode_file_delete_for_upgrade: row.on_episode_file_delete_for_upgrade,
                on_health_issue: row.on_health_issue,
                include_health_warnings: row.include_health_warnings,
                on_health_restored: row.on_health_restored,
                on_application_update: row.on_application_update,
                on_manual_interaction_required: row.on_manual_interaction_required,
            },
        }
    }

    fn to_row(d: &ProviderDefinition<NotificationExtra>) -> NotificationRow {
        let e = &d.extra;
        NotificationRow {
            id: d.id,
            name: d.name.clone(),
            on_grab: e.on_grab,
            on_download: e.on_download,
            settings: fields::stored_settings(&d.settings),
            implementation: d.implementation.clone(),
            config_contract: Some(d.config_contract.clone()),
            on_upgrade: e.on_upgrade,
            tags: d.tags.clone(),
            on_rename: e.on_rename,
            on_health_issue: e.on_health_issue,
            include_health_warnings: e.include_health_warnings,
            on_series_delete: e.on_series_delete,
            on_episode_file_delete: e.on_episode_file_delete,
            on_episode_file_delete_for_upgrade: e.on_episode_file_delete_for_upgrade,
            on_application_update: e.on_application_update,
            on_manual_interaction_required: e.on_manual_interaction_required,
            on_series_add: e.on_series_add,
            on_health_restored: e.on_health_restored,
            on_import_complete: e.on_import_complete,
        }
    }

    fn enable(e: &NotificationExtra) -> bool {
        e.on_grab
            || e.on_download
            || e.on_upgrade
            || e.on_import_complete
            || e.on_rename
            || e.on_series_add
            || e.on_series_delete
            || e.on_episode_file_delete
            || e.on_episode_file_delete_for_upgrade
            || e.on_health_issue
            || e.on_health_restored
            || e.on_application_update
            || e.on_manual_interaction_required
    }

    fn implementations() -> Vec<ImplementationInfo> {
        catalog::notification_implementations()
    }

    fn schema(implementation: &str) -> Vec<ProviderField> {
        sonarr_notify::settings_schema(implementation)
            .into_iter()
            .map(fields::from_notify)
            .collect()
    }

    fn default_settings(implementation: &str) -> Option<Value> {
        sonarr_notify::default_settings(implementation)
    }

    async fn validate_settings(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<NotificationExtra>,
    ) -> Vec<ProviderFailure> {
        match instances::build_notification(env, d).await {
            Ok(n) => match n.validate_settings() {
                Ok(()) => Vec::new(),
                Err(e) => e
                    .into_validation_failures()
                    .iter()
                    .map(notify_failure)
                    .collect(),
            },
            Err(e) => vec![ProviderFailure::error("", e.to_string())],
        }
    }

    async fn test(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<NotificationExtra>,
    ) -> ProviderResult<Vec<ProviderFailure>> {
        let n = instances::notification_instance(env, d).await?;
        Ok(n.test_failures().await.iter().map(notify_failure).collect())
    }

    /// Upstream `RequestAction` (Twitter's OAuth sign-in steps).
    async fn request_action(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<NotificationExtra>,
        action: &str,
        query: &[(String, String)],
    ) -> ProviderResult<Option<Value>> {
        let n = instances::build_notification(env, d).await?;
        let query: std::collections::HashMap<String, String> = query.iter().cloned().collect();
        n.request_action(action, &query)
            .await
            .map_err(|e| ProviderError::Invalid(e.to_string()))
    }

    async fn record_test_result(
        env: &ProviderEnvironment,
        id: i32,
        passed: bool,
    ) -> ProviderResult<()> {
        let status = ProviderStatusService::notifications(&env.ctx);
        if passed {
            status.record_success(id).await
        } else {
            status.record_failure(id, None).await
        }
    }

    async fn on_deleted(env: &ProviderEnvironment, id: i32) -> ProviderResult<()> {
        Self::invalidate(env, id);
        ProviderStatusService::notifications(&env.ctx)
            .delete_for_provider(id)
            .await
    }

    fn invalidate(env: &ProviderEnvironment, id: i32) {
        instances::notification_cache(&env.ctx).remove(id);
    }
}

// ---------------------------------------------------------------------------
// Import lists (implementations in `services::import_lists`)
// ---------------------------------------------------------------------------

/// Marker for import lists.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImportListKind;

/// Kind-specific columns of `ImportLists`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportListExtra {
    pub enable_automatic_add: bool,
    pub search_for_missing_episodes: bool,
    pub root_folder_path: String,
    /// `MonitorTypes` value.
    pub should_monitor: i32,
    /// `NewItemMonitorTypes` value.
    pub monitor_new_items: i32,
    pub quality_profile_id: i32,
    /// `SeriesTypes` value.
    pub series_type: i32,
    pub season_folder: bool,
    /// Language id.
    pub language: i32,
    /// `TagExistingType` value.
    pub tag_existing: i32,
}

impl Default for ImportListExtra {
    fn default() -> Self {
        Self {
            enable_automatic_add: false,
            search_for_missing_episodes: true,
            root_folder_path: String::new(),
            should_monitor: 1,
            monitor_new_items: 0,
            quality_profile_id: 0,
            series_type: 0,
            season_folder: true,
            language: 1,
            tag_existing: 0,
        }
    }
}

#[async_trait]
impl ProviderKind for ImportListKind {
    type Row = ImportListRow;
    type Extra = ImportListExtra;
    const RESOURCE: &'static str = "importlist";
    const DISPLAY: &'static str = "Import list";

    fn from_row(row: ImportListRow) -> ProviderDefinition<ImportListExtra> {
        ProviderDefinition {
            id: row.id,
            name: row.name,
            implementation: row.implementation,
            config_contract: row.config_contract.unwrap_or_default(),
            settings: row.settings,
            tags: row.tags,
            extra: ImportListExtra {
                enable_automatic_add: row.enable_automatic_add,
                search_for_missing_episodes: row.search_for_missing_episodes,
                root_folder_path: row.root_folder_path,
                should_monitor: row.should_monitor,
                monitor_new_items: row.monitor_new_items,
                quality_profile_id: row.quality_profile_id,
                series_type: row.series_type,
                season_folder: row.season_folder,
                language: row.language,
                tag_existing: row.tag_existing,
            },
        }
    }

    fn to_row(d: &ProviderDefinition<ImportListExtra>) -> ImportListRow {
        let e = &d.extra;
        ImportListRow {
            id: d.id,
            name: d.name.clone(),
            implementation: d.implementation.clone(),
            settings: fields::stored_settings(&d.settings),
            config_contract: Some(d.config_contract.clone()),
            enable_automatic_add: e.enable_automatic_add,
            root_folder_path: e.root_folder_path.clone(),
            should_monitor: e.should_monitor,
            quality_profile_id: e.quality_profile_id,
            tags: d.tags.clone(),
            series_type: e.series_type,
            season_folder: e.season_folder,
            search_for_missing_episodes: e.search_for_missing_episodes,
            monitor_new_items: e.monitor_new_items,
            language: e.language,
            tag_existing: e.tag_existing,
        }
    }

    fn enable(e: &ImportListExtra) -> bool {
        e.enable_automatic_add
    }

    fn implementations() -> Vec<ImplementationInfo> {
        catalog::import_list_implementations()
    }

    fn schema(implementation: &str) -> Vec<ProviderField> {
        let mut fields = crate::services::import_lists::provider::find(implementation)
            .map(|d| (d.fields)())
            .unwrap_or_default();
        // `SchemaBuilder.GetFieldMappings`: ordered by the attribute's
        // `Order` (stable), then renumbered 0..n, as a real Sonarr 4.0.20
        // reports them (`listId` is 0, an OAuth `signIn` is not 99).
        fields.sort_by_key(|f| f.order);
        for (i, f) in fields.iter_mut().enumerate() {
            f.order = i32::try_from(i).unwrap_or(i32::MAX);
        }
        fields
    }

    fn default_settings(implementation: &str) -> Option<Value> {
        crate::services::import_lists::provider::find(implementation)
            .map(|d| (d.default_settings)())
    }

    /// Upstream `ImportListBase.DefaultDefinitions`: a fresh
    /// `ImportListDefinition` (C# defaults) with automatic add on when the
    /// default settings are valid.
    fn default_definition(info: &ImplementationInfo) -> ProviderDefinition<ImportListExtra> {
        let mut d = ProviderDefinition {
            id: 0,
            name: String::new(),
            implementation: info.implementation.clone(),
            config_contract: info.config_contract.clone(),
            settings: Self::default_settings(&info.implementation).unwrap_or(json!({})),
            tags: BTreeSet::new(),
            extra: ImportListExtra {
                enable_automatic_add: false,
                search_for_missing_episodes: false,
                root_folder_path: String::new(),
                should_monitor: 0,
                monitor_new_items: 0,
                quality_profile_id: 0,
                series_type: 0,
                season_folder: false,
                ..ImportListExtra::default()
            },
        };
        d.extra.enable_automatic_add =
            crate::services::import_lists::factory::validate_settings(&d).is_empty();
        d
    }

    async fn validate_settings(
        _env: &ProviderEnvironment,
        d: &ProviderDefinition<ImportListExtra>,
    ) -> Vec<ProviderFailure> {
        crate::services::import_lists::factory::validate_settings(d)
    }

    async fn record_test_result(
        env: &ProviderEnvironment,
        id: i32,
        passed: bool,
    ) -> ProviderResult<()> {
        let status = ProviderStatusService::import_lists(&env.ctx);
        if passed {
            status.record_success(id).await
        } else {
            status.record_failure(id, None).await
        }
    }

    async fn test(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<ImportListExtra>,
    ) -> ProviderResult<Vec<ProviderFailure>> {
        let (_, list) = crate::services::import_lists::factory::instance(&env.ctx, d).await?;
        Ok(list.test().await)
    }

    async fn request_action(
        env: &ProviderEnvironment,
        d: &ProviderDefinition<ImportListExtra>,
        action: &str,
        query: &[(String, String)],
    ) -> ProviderResult<Option<Value>> {
        let (_, list) = crate::services::import_lists::factory::instance(&env.ctx, d).await?;
        let query: std::collections::HashMap<String, String> = query.iter().cloned().collect();
        list.request_action(action, &query)
            .await
            .map(Some)
            .map_err(crate::services::import_lists::factory::list_error)
    }

    async fn on_deleted(env: &ProviderEnvironment, id: i32) -> ProviderResult<()> {
        ProviderStatusService::import_lists(&env.ctx)
            .delete_for_provider(id)
            .await
    }
}

/// Upstream `ImportListType` and `MinRefreshInterval` of an import list
/// implementation (unknown implementations: `Program`, 0).
pub fn import_list_characteristics(implementation: &str) -> (i32, TimeDelta) {
    implementation_info::<ImportListKind>(implementation)
        .map(|i| (i.list_type, i.min_refresh_interval))
        .unwrap_or((0, TimeDelta::zero()))
}

// ---------------------------------------------------------------------------
// Metadata consumers (definitions only)
// ---------------------------------------------------------------------------

/// Marker for metadata consumers.
#[derive(Debug, Clone, Copy, Default)]
pub struct MetadataKind;

/// Kind-specific columns of `Metadata`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MetadataExtra {
    pub enable: bool,
}

#[async_trait]
impl ProviderKind for MetadataKind {
    type Row = MetadataRow;
    type Extra = MetadataExtra;
    const RESOURCE: &'static str = "metadata";
    const DISPLAY: &'static str = "Metadata";

    fn from_row(row: MetadataRow) -> ProviderDefinition<MetadataExtra> {
        ProviderDefinition {
            id: row.id,
            name: row.name,
            implementation: row.implementation,
            config_contract: row.config_contract,
            settings: row.settings,
            tags: BTreeSet::new(),
            extra: MetadataExtra { enable: row.enable },
        }
    }

    fn to_row(d: &ProviderDefinition<MetadataExtra>) -> MetadataRow {
        MetadataRow {
            id: d.id,
            enable: d.extra.enable,
            name: d.name.clone(),
            implementation: d.implementation.clone(),
            settings: fields::stored_settings(&d.settings),
            config_contract: d.config_contract.clone(),
        }
    }

    fn enable(e: &MetadataExtra) -> bool {
        e.enable
    }

    fn implementations() -> Vec<ImplementationInfo> {
        catalog::metadata_implementations()
    }

    fn schema(implementation: &str) -> Vec<ProviderField> {
        catalog::metadata_schema(implementation)
    }

    fn default_settings(implementation: &str) -> Option<Value> {
        catalog::metadata_default_settings(implementation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_settings_rules() {
        let f = download_settings_failures(&json!({"host": "", "port": 0, "urlBase": ""}));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].property_name, "Host");
        assert_eq!(f[0].error_message, "'Host' must not be empty.");
        assert!(download_settings_failures(&json!({"host": "x", "port": 8080})).is_empty());
        assert_eq!(display_name("TorrentFolder"), "Torrent Folder");
    }
}
