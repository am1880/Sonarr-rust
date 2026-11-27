//! The five provider controllers (upstream `IndexerController`,
//! `DownloadClientController`, `NotificationController`,
//! `ImportListController`, `MetadataController`) and their resource
//! mappers.

use async_trait::async_trait;
use sonarr_core::services::providers::{
    DownloadClientExtra, DownloadClientKind, DownloadClientService, ImplementationInfo,
    ImportListExtra, ImportListKind, IndexerExtra, IndexerKind, MetadataExtra, MetadataKind,
    NotificationExtra, NotificationKind, ProviderDefinition,
};
use sonarr_db::repositories::profiles::{QualityProfileRepository, RootFolderRepository};

use super::common::{provider_error, valid_id, CommonBulk, CommonResource, NoBulk, ProviderApi};
use crate::error::{ApiError, ApiResult, ValidationFailure};
use crate::json::TimeSpan;
use crate::resources::{
    DownloadClientBulkResource, DownloadClientResource, DownloadProtocol, ImportListBulkResource,
    ImportListResource, ImportListType, IndexerBulkResource, IndexerResource, Language,
    MetadataResource, MonitorTypes, NewItemMonitorTypes, NotificationResource, SeriesTypes,
    TagExistingType,
};
use crate::state::AppState;

fn protocol(info: Option<&ImplementationInfo>) -> DownloadProtocol {
    info.and_then(|i| DownloadProtocol::from_i32(i.protocol.as_i32()))
        .unwrap_or_default()
}

macro_rules! common_of {
    ($r:expr) => {
        CommonResource {
            id: $r.id,
            name: $r.name.clone(),
            fields: $r.fields.clone(),
            implementation_name: $r.implementation_name.clone(),
            implementation: $r.implementation.clone(),
            config_contract: $r.config_contract.clone(),
            info_link: $r.info_link.clone(),
            message: $r.message.clone(),
            tags: $r.tags.clone(),
        }
    };
}

macro_rules! base_resource {
    ($ty:ident, $c:expr) => {
        $ty {
            id: $c.id,
            name: $c.name,
            fields: $c.fields,
            implementation_name: $c.implementation_name,
            implementation: $c.implementation,
            config_contract: $c.config_contract,
            info_link: $c.info_link,
            message: $c.message,
            tags: $c.tags,
            ..Default::default()
        }
    };
}

macro_rules! bulk_of {
    ($b:expr) => {
        CommonBulk {
            ids: $b.ids.clone().unwrap_or_default(),
            tags: $b.tags.clone(),
            apply_tags: $b.apply_tags,
        }
    };
}

// ---------------------------------------------------------------------------

/// `/api/v3/indexer`.
pub struct IndexerApi;

#[async_trait]
impl ProviderApi for IndexerApi {
    type Kind = IndexerKind;
    type Resource = IndexerResource;
    type Bulk = IndexerBulkResource;
    const HAS_BULK: bool = true;

    fn common(r: &IndexerResource) -> CommonResource {
        common_of!(r)
    }

    fn to_resource(
        c: CommonResource,
        d: &ProviderDefinition<IndexerExtra>,
        info: Option<&ImplementationInfo>,
    ) -> IndexerResource {
        IndexerResource {
            enable_rss: d.extra.enable_rss,
            enable_automatic_search: d.extra.enable_automatic_search,
            enable_interactive_search: d.extra.enable_interactive_search,
            supports_rss: info.is_some_and(|i| i.supports_rss),
            supports_search: info.is_some_and(|i| i.supports_search),
            protocol: protocol(info),
            priority: d.extra.priority,
            season_search_maximum_single_episode_age: d
                .extra
                .season_search_maximum_single_episode_age,
            download_client_id: d.extra.download_client_id,
            ..base_resource!(IndexerResource, c)
        }
    }

    fn set_presets(r: &mut IndexerResource, presets: Vec<IndexerResource>) {
        r.presets = Some(presets);
    }

    fn extra(r: &IndexerResource, _existing: Option<&IndexerExtra>) -> IndexerExtra {
        IndexerExtra {
            enable_rss: r.enable_rss,
            enable_automatic_search: r.enable_automatic_search,
            enable_interactive_search: r.enable_interactive_search,
            priority: r.priority,
            download_client_id: r.download_client_id,
            season_search_maximum_single_episode_age: r.season_search_maximum_single_episode_age,
        }
    }

    async fn validate_resource(
        state: &AppState,
        r: &IndexerResource,
    ) -> ApiResult<Vec<ValidationFailure>> {
        // `DownloadClientExistsValidator`.
        if r.download_client_id == 0 {
            return Ok(Vec::new());
        }
        let exists = DownloadClientService::new(state.core()?)
            .exists(r.download_client_id)
            .await
            .map_err(provider_error)?;
        Ok(if exists {
            Vec::new()
        } else {
            vec![
                ValidationFailure::new("DownloadClientId", "Download Client does not exist")
                    .with_attempted_value(r.download_client_id)
                    .with_error_code("DownloadClientExistsValidator"),
            ]
        })
    }

    fn bulk_common(b: &IndexerBulkResource) -> CommonBulk {
        bulk_of!(b)
    }

    fn apply_bulk(b: &IndexerBulkResource, e: &mut IndexerExtra) {
        e.enable_rss = b.enable_rss.unwrap_or(e.enable_rss);
        e.enable_automatic_search = b
            .enable_automatic_search
            .unwrap_or(e.enable_automatic_search);
        e.enable_interactive_search = b
            .enable_interactive_search
            .unwrap_or(e.enable_interactive_search);
        e.priority = b.priority.unwrap_or(e.priority);
        e.season_search_maximum_single_episode_age = b
            .season_search_maximum_single_episode_age
            .unwrap_or(e.season_search_maximum_single_episode_age);
    }
}

// ---------------------------------------------------------------------------

/// `/api/v3/downloadclient`.
pub struct DownloadClientApi;

#[async_trait]
impl ProviderApi for DownloadClientApi {
    type Kind = DownloadClientKind;
    type Resource = DownloadClientResource;
    type Bulk = DownloadClientBulkResource;
    const HAS_BULK: bool = true;

    fn common(r: &DownloadClientResource) -> CommonResource {
        common_of!(r)
    }

    fn to_resource(
        c: CommonResource,
        d: &ProviderDefinition<DownloadClientExtra>,
        info: Option<&ImplementationInfo>,
    ) -> DownloadClientResource {
        DownloadClientResource {
            enable: d.extra.enable,
            protocol: protocol(info),
            priority: d.extra.priority,
            remove_completed_downloads: d.extra.remove_completed_downloads,
            remove_failed_downloads: d.extra.remove_failed_downloads,
            ..base_resource!(DownloadClientResource, c)
        }
    }

    fn set_presets(r: &mut DownloadClientResource, presets: Vec<DownloadClientResource>) {
        r.presets = Some(presets);
    }

    fn extra(
        r: &DownloadClientResource,
        _existing: Option<&DownloadClientExtra>,
    ) -> DownloadClientExtra {
        DownloadClientExtra {
            enable: r.enable,
            priority: r.priority,
            remove_completed_downloads: r.remove_completed_downloads,
            remove_failed_downloads: r.remove_failed_downloads,
        }
    }

    fn bulk_common(b: &DownloadClientBulkResource) -> CommonBulk {
        bulk_of!(b)
    }

    fn apply_bulk(b: &DownloadClientBulkResource, e: &mut DownloadClientExtra) {
        e.enable = b.enable.unwrap_or(e.enable);
        e.priority = b.priority.unwrap_or(e.priority);
        e.remove_completed_downloads = b
            .remove_completed_downloads
            .unwrap_or(e.remove_completed_downloads);
        e.remove_failed_downloads = b
            .remove_failed_downloads
            .unwrap_or(e.remove_failed_downloads);
    }
}

// ---------------------------------------------------------------------------

/// `/api/v3/notification`.
pub struct NotificationApi;

#[async_trait]
impl ProviderApi for NotificationApi {
    type Kind = NotificationKind;
    type Resource = NotificationResource;
    type Bulk = NoBulk;
    const HAS_BULK: bool = false;

    fn common(r: &NotificationResource) -> CommonResource {
        common_of!(r)
    }

    fn to_resource(
        c: CommonResource,
        d: &ProviderDefinition<NotificationExtra>,
        info: Option<&ImplementationInfo>,
    ) -> NotificationResource {
        let e = &d.extra;
        let s = info.map(|i| i.notification).unwrap_or_default();
        NotificationResource {
            link: info.and_then(|i| i.link.clone()),
            on_grab: e.on_grab,
            on_download: e.on_download,
            on_upgrade: e.on_upgrade,
            on_import_complete: e.on_import_complete,
            on_rename: e.on_rename,
            on_series_add: e.on_series_add,
            on_series_delete: e.on_series_delete,
            on_episode_file_delete: e.on_episode_file_delete,
            on_episode_file_delete_for_upgrade: e.on_episode_file_delete_for_upgrade,
            on_health_issue: e.on_health_issue,
            include_health_warnings: e.include_health_warnings,
            on_health_restored: e.on_health_restored,
            on_application_update: e.on_application_update,
            on_manual_interaction_required: e.on_manual_interaction_required,
            supports_on_grab: s.on_grab,
            supports_on_download: s.on_download,
            supports_on_upgrade: s.on_upgrade,
            supports_on_import_complete: s.on_import_complete,
            supports_on_rename: s.on_rename,
            supports_on_series_add: s.on_series_add,
            supports_on_series_delete: s.on_series_delete,
            supports_on_episode_file_delete: s.on_episode_file_delete,
            supports_on_episode_file_delete_for_upgrade: s.on_episode_file_delete_for_upgrade,
            supports_on_health_issue: s.on_health_issue,
            supports_on_health_restored: s.on_health_restored,
            supports_on_application_update: s.on_application_update,
            supports_on_manual_interaction_required: s.on_manual_interaction_required,
            ..base_resource!(NotificationResource, c)
        }
    }

    fn set_presets(r: &mut NotificationResource, presets: Vec<NotificationResource>) {
        r.presets = Some(presets);
    }

    fn extra(r: &NotificationResource, _existing: Option<&NotificationExtra>) -> NotificationExtra {
        NotificationExtra {
            on_grab: r.on_grab,
            on_download: r.on_download,
            on_upgrade: r.on_upgrade,
            on_import_complete: r.on_import_complete,
            on_rename: r.on_rename,
            on_series_add: r.on_series_add,
            on_series_delete: r.on_series_delete,
            on_episode_file_delete: r.on_episode_file_delete,
            on_episode_file_delete_for_upgrade: r.on_episode_file_delete_for_upgrade,
            on_health_issue: r.on_health_issue,
            include_health_warnings: r.include_health_warnings,
            on_health_restored: r.on_health_restored,
            on_application_update: r.on_application_update,
            on_manual_interaction_required: r.on_manual_interaction_required,
        }
    }
}

// ---------------------------------------------------------------------------

/// `/api/v3/importlist`.
pub struct ImportListApi;

fn enum_or<T>(value: i32, f: fn(i32) -> Option<T>, default: T) -> T {
    f(value).unwrap_or(default)
}

/// Upstream `PathEquals` for root folders: trailing separators ignored,
/// case-sensitive (Linux).
fn same_path(a: &str, b: &str) -> bool {
    let trim = |p: &str| {
        let t = p.trim_end_matches(['/', '\\']);
        if t.is_empty() {
            p.to_string()
        } else {
            t.to_string()
        }
    };
    trim(a) == trim(b)
}

/// Upstream `PathValidator` (`IsPathValid(PathValidationType.CurrentOs)`).
fn is_valid_path(path: &str) -> bool {
    let p = path.trim();
    !p.is_empty() && (p.starts_with('/') || p.chars().nth(1) == Some(':') || p.starts_with("\\\\"))
}

#[async_trait]
impl ProviderApi for ImportListApi {
    type Kind = ImportListKind;
    type Resource = ImportListResource;
    type Bulk = ImportListBulkResource;
    const HAS_BULK: bool = true;

    fn common(r: &ImportListResource) -> CommonResource {
        common_of!(r)
    }

    fn to_resource(
        c: CommonResource,
        d: &ProviderDefinition<ImportListExtra>,
        info: Option<&ImplementationInfo>,
    ) -> ImportListResource {
        let e = &d.extra;
        let list_type = info.map(|i| i.list_type).unwrap_or(0);
        let refresh = info
            .and_then(|i| i.min_refresh_interval.to_std().ok())
            .unwrap_or_default();
        let language = sonarr_core::Language::find_by_id(e.language).map(|l| Language {
            id: l.id,
            name: Some(l.name.to_string()),
        });
        ImportListResource {
            enable_automatic_add: e.enable_automatic_add,
            search_for_missing_episodes: e.search_for_missing_episodes,
            should_monitor: enum_or(
                e.should_monitor,
                MonitorTypes::from_i32,
                MonitorTypes::Unknown,
            ),
            monitor_new_items: enum_or(
                e.monitor_new_items,
                NewItemMonitorTypes::from_i32,
                NewItemMonitorTypes::All,
            ),
            root_folder_path: Some(e.root_folder_path.clone()),
            quality_profile_id: e.quality_profile_id,
            series_type: enum_or(e.series_type, SeriesTypes::from_i32, SeriesTypes::Standard),
            language,
            season_folder: e.season_folder,
            // v4's `ImportListType` has no `Tmdb` member: 4 is Other, 5
            // Advanced (the generated enum follows a newer schema).
            list_type: match list_type {
                1 => ImportListType::Plex,
                2 => ImportListType::Trakt,
                3 => ImportListType::Simkl,
                4 => ImportListType::Other,
                5 => ImportListType::Advanced,
                _ => ImportListType::Program,
            },
            list_order: list_type,
            min_refresh_interval: TimeSpan(refresh),
            tag_existing: enum_or(
                e.tag_existing,
                TagExistingType::from_i32,
                TagExistingType::None,
            ),
            ..base_resource!(ImportListResource, c)
        }
    }

    fn set_presets(r: &mut ImportListResource, presets: Vec<ImportListResource>) {
        r.presets = Some(presets);
    }

    fn extra(r: &ImportListResource, existing: Option<&ImportListExtra>) -> ImportListExtra {
        ImportListExtra {
            enable_automatic_add: r.enable_automatic_add,
            search_for_missing_episodes: r.search_for_missing_episodes,
            root_folder_path: r.root_folder_path.clone().unwrap_or_default(),
            should_monitor: r.should_monitor.as_i32(),
            monitor_new_items: r.monitor_new_items.as_i32(),
            quality_profile_id: r.quality_profile_id,
            series_type: r.series_type.as_i32(),
            season_folder: r.season_folder,
            language: r
                .language
                .as_ref()
                .map(|l| l.id)
                .or(existing.map(|e| e.language))
                .unwrap_or(1),
            tag_existing: r.tag_existing.as_i32(),
        }
    }

    async fn validate_resource(
        state: &AppState,
        r: &ImportListResource,
    ) -> ApiResult<Vec<ValidationFailure>> {
        let pool = state.core()?.main_db().pool();
        let db = |e: sonarr_db::DbError| ApiError::Internal(e.to_string());
        let mut failures = Vec::new();
        let path = r.root_folder_path.as_deref().unwrap_or("");
        if !is_valid_path(path) {
            failures.push(
                ValidationFailure::new("RootFolderPath", format!("Invalid Path: '{path}'"))
                    .with_attempted_value(path)
                    .with_error_code("PathValidator"),
            );
        } else {
            let folders = RootFolderRepository::new(pool).all().await.map_err(db)?;
            if !folders.iter().any(|f| same_path(&f.path, path)) {
                failures.push(
                    ValidationFailure::new(
                        "RootFolderPath",
                        format!("Root folder '{path}' does not exist"),
                    )
                    .with_attempted_value(path)
                    .with_error_code("RootFolderExistsValidator"),
                );
            }
        }
        if let Some(f) = valid_id("QualityProfileId", r.quality_profile_id) {
            failures.push(f);
        } else if !QualityProfileRepository::new(pool)
            .exists(r.quality_profile_id)
            .await
            .map_err(db)?
        {
            failures.push(
                ValidationFailure::new("QualityProfileId", "Quality Profile does not exist")
                    .with_attempted_value(r.quality_profile_id)
                    .with_error_code("QualityProfileExistsValidator"),
            );
        }
        Ok(failures)
    }

    fn bulk_common(b: &ImportListBulkResource) -> CommonBulk {
        bulk_of!(b)
    }

    fn apply_bulk(b: &ImportListBulkResource, e: &mut ImportListExtra) {
        e.enable_automatic_add = b.enable_automatic_add.unwrap_or(e.enable_automatic_add);
        if let Some(p) = &b.root_folder_path {
            e.root_folder_path = p.clone();
        }
        e.quality_profile_id = b.quality_profile_id.unwrap_or(e.quality_profile_id);
    }
}

// ---------------------------------------------------------------------------

/// `/api/v3/metadata`.
pub struct MetadataApi;

#[async_trait]
impl ProviderApi for MetadataApi {
    type Kind = MetadataKind;
    type Resource = MetadataResource;
    type Bulk = NoBulk;
    const HAS_BULK: bool = false;

    fn common(r: &MetadataResource) -> CommonResource {
        common_of!(r)
    }

    fn to_resource(
        c: CommonResource,
        d: &ProviderDefinition<MetadataExtra>,
        _info: Option<&ImplementationInfo>,
    ) -> MetadataResource {
        MetadataResource {
            enable: d.extra.enable,
            ..base_resource!(MetadataResource, c)
        }
    }

    fn set_presets(r: &mut MetadataResource, presets: Vec<MetadataResource>) {
        r.presets = Some(presets);
    }

    fn extra(r: &MetadataResource, _existing: Option<&MetadataExtra>) -> MetadataExtra {
        MetadataExtra { enable: r.enable }
    }
}
