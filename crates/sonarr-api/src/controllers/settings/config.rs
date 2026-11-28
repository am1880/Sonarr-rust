//! `Config/*ConfigController.cs` over `IConfigService`: `config/ui`,
//! `config/mediamanagement`, `config/indexer`, `config/downloadclient`,
//! `config/importlist`. Each has `GET`, `GET /{id}` and `PUT /{id}`; the
//! resource id is always 1.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router};
use sonarr_core::disk::LocalDiskProvider;
use sonarr_core::services::settings::{Config, ConfigService, LIST_SYNC_KEEP_AND_TAG};
use sonarr_core::Language;

use super::{accepted, put_id, service_error, Validation};
use crate::controllers::frontend::context::Frontend;
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::{
    DownloadClientConfigResource, EpisodeTitleRequiredType, FileDateType, ImportListConfigResource,
    IndexerConfigResource, ListSyncLevelType, MediaManagementConfigResource, ProperDownloadTypes,
    RescanAfterRefreshType, SeasonPackUpgradeType, UiConfigResource,
};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/config/ui", get(get_ui))
        .route("/config/ui/{id}", get(get_ui_by_id).put(put_ui))
        .route("/config/mediamanagement", get(get_mm))
        .route(
            "/config/mediamanagement/{id}",
            get(get_mm_by_id).put(put_mm),
        )
        .route("/config/indexer", get(get_indexer))
        .route(
            "/config/indexer/{id}",
            get(get_indexer_by_id).put(put_indexer),
        )
        .route("/config/downloadclient", get(get_dc))
        .route("/config/downloadclient/{id}", get(get_dc_by_id).put(put_dc))
        .route("/config/importlist", get(get_il))
        .route("/config/importlist/{id}", get(get_il_by_id).put(put_il))
}

async fn load(state: &AppState) -> ApiResult<(ConfigService, Config)> {
    let svc = ConfigService::new(state.core()?);
    let config = svc.load().await.map_err(service_error)?;
    Ok((svc, config))
}

// ---- UI --------------------------------------------------------------------

fn ui_resource(state: &AppState, c: &Config) -> UiConfigResource {
    UiConfigResource {
        id: 1,
        first_day_of_week: c.first_day_of_week,
        calendar_week_column_header: Some(c.calendar_week_column_header.clone()),
        short_date_format: Some(c.short_date_format.clone()),
        long_date_format: Some(c.long_date_format.clone()),
        time_format: Some(c.time_format.clone()),
        time_zone: Some(c.time_zone.clone()),
        show_relative_dates: c.show_relative_dates,
        enable_color_impaired_mode: c.enable_color_impaired_mode,
        theme: Some(state.config().theme.clone()),
        ui_language: c.ui_language,
    }
}

async fn get_ui(State(state): State<AppState>) -> ApiResult<ApiJson<UiConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::ok(ui_resource(&state, &c)))
}

async fn get_ui_by_id(
    State(state): State<AppState>,
    IdPath(_): IdPath,
) -> ApiResult<ApiJson<UiConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::typed(ui_resource(&state, &c)))
}

/// `UiConfigController.SaveConfig`: database settings plus `Theme`, which
/// lives in `config.xml` and is written there before the response (a
/// real Sonarr 4.0.20 keeps a theme saved just before a host-config save;
/// we lost it when the host save reloaded `config.xml` first).
async fn put_ui(
    State(state): State<AppState>,
    frontend: Option<Extension<Arc<Frontend>>>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<UiConfigResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    if !Language::all().iter().any(|l| l.id == r.ui_language) {
        v.fail(
            "UILanguage",
            "Invalid UI Language value",
            "",
            serde_json::Value::Null,
        );
    }
    if r.ui_language < 1 {
        v.fail(
            "UILanguage",
            "The UI Language value cannot be less than 1",
            "GreaterThanOrEqualValidator",
            r.ui_language,
        );
    }
    v.finish()?;
    validate_id(id)?;

    let (svc, mut c) = load(&state).await?;
    c.first_day_of_week = r.first_day_of_week;
    set(
        &mut c.calendar_week_column_header,
        r.calendar_week_column_header,
    );
    set(&mut c.short_date_format, r.short_date_format);
    set(&mut c.long_date_format, r.long_date_format);
    set(&mut c.time_format, r.time_format);
    set(&mut c.time_zone, r.time_zone);
    c.show_relative_dates = r.show_relative_dates;
    c.enable_color_impaired_mode = r.enable_color_impaired_mode;
    c.ui_language = r.ui_language;
    svc.save(&c).await.map_err(service_error)?;

    if let Some(theme) = r.theme.filter(|t| !t.is_empty()) {
        let store = frontend.as_ref().and_then(|f| f.host_config().cloned());
        match store {
            Some(store) => {
                let saved = store
                    .save(BTreeMap::from([("Theme".to_string(), theme)]))
                    .await?;
                let mut config = (*state.config()).clone();
                if config.theme != saved.theme {
                    config.theme = saved.theme;
                    state.set_config(config);
                }
            }
            None => {
                let mut config = (*state.config()).clone();
                if config.theme != theme {
                    config.theme = theme;
                    state.set_config(config);
                }
            }
        }
    }
    let (_, c) = load(&state).await?;
    Ok(accepted("config/ui", r.id, ui_resource(&state, &c)))
}

/// `SaveConfigDictionary` skips null values.
fn set(target: &mut String, value: Option<String>) {
    if let Some(v) = value {
        *target = v;
    }
}

// ---- Media management ------------------------------------------------------

fn mm_resource(c: &Config) -> MediaManagementConfigResource {
    MediaManagementConfigResource {
        id: 1,
        auto_unmonitor_previously_downloaded_episodes: c
            .auto_unmonitor_previously_downloaded_episodes,
        recycle_bin: Some(c.recycle_bin.clone()),
        recycle_bin_cleanup_days: c.recycle_bin_cleanup_days,
        download_propers_and_repacks: ProperDownloadTypes::from_i32(c.download_propers_and_repacks)
            .unwrap_or_default(),
        create_empty_series_folders: c.create_empty_series_folders,
        delete_empty_folders: c.delete_empty_folders,
        file_date: FileDateType::from_i32(c.file_date).unwrap_or_default(),
        rescan_after_refresh: RescanAfterRefreshType::from_i32(c.rescan_after_refresh)
            .unwrap_or_default(),
        set_permissions_linux: c.set_permissions_linux,
        chmod_folder: Some(c.chmod_folder.clone()),
        chown_group: Some(c.chown_group.clone()),
        episode_title_required: EpisodeTitleRequiredType::from_i32(c.episode_title_required)
            .unwrap_or_default(),
        skip_free_space_check_when_grabbing: c.skip_free_space_check_when_grabbing,
        skip_free_space_check_when_importing: c.skip_free_space_check_when_importing,
        minimum_free_space_when_importing: c.minimum_free_space_when_importing,
        copy_using_hardlinks: c.copy_using_hardlinks,
        use_script_import: c.use_script_import,
        script_import_path: Some(c.script_import_path.clone()),
        import_extra_files: c.import_extra_files,
        extra_file_extensions: Some(c.extra_file_extensions.clone()),
        enable_media_info: c.enable_media_info,
        user_rejected_extensions: Some(c.user_rejected_extensions.clone()),
        season_pack_upgrade: SeasonPackUpgradeType::from_i32(c.season_pack_upgrade)
            .unwrap_or_default(),
        season_pack_upgrade_threshold: c.season_pack_upgrade_threshold,
    }
}

async fn get_mm(
    State(state): State<AppState>,
) -> ApiResult<ApiJson<MediaManagementConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::ok(mm_resource(&c)))
}

async fn get_mm_by_id(
    State(state): State<AppState>,
    IdPath(_): IdPath,
) -> ApiResult<ApiJson<MediaManagementConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::typed(mm_resource(&c)))
}

async fn put_mm(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<MediaManagementConfigResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    v.at_least(
        "RecycleBinCleanupDays",
        "Recycle Bin Cleanup Days",
        r.recycle_bin_cleanup_days.into(),
        0,
    );
    if let Some(chmod) = r.chmod_folder.as_deref().filter(|c| !c.is_empty()) {
        if cfg!(unix) && !LocalDiskProvider::new().is_valid_folder_permission_mask(chmod) {
            v.fail(
                "ChmodFolder",
                "Must contain a valid Unix permissions octal",
                "FolderChmodValidator",
                chmod,
            );
        }
    }
    if let Some(bin) = r.recycle_bin.as_deref().filter(|b| !b.trim().is_empty()) {
        if !is_valid_path(bin) {
            v.fail(
                "RecycleBin",
                format!("Invalid Path: '{bin}'"),
                "PathValidator",
                bin,
            );
        } else if !folder_exists(bin).await {
            v.fail(
                "RecycleBin",
                format!("Path '{bin}' does not exist"),
                "PathExistsValidator",
                bin,
            );
        }
    }
    if r.use_script_import {
        let path = r.script_import_path.as_deref().unwrap_or("");
        if !is_valid_path(path) {
            v.fail(
                "ScriptImportPath",
                format!("Invalid Path: '{path}'"),
                "PathValidator",
                path,
            );
        }
    }
    v.at_least(
        "MinimumFreeSpaceWhenImporting",
        "Minimum Free Space When Importing",
        r.minimum_free_space_when_importing.into(),
        100,
    );
    if !(0.0..=100.0).contains(&r.season_pack_upgrade_threshold) {
        v.fail(
            "SeasonPackUpgradeThreshold",
            format!(
                "'Season Pack Upgrade Threshold' must be between 0 and 100. You entered {}.",
                r.season_pack_upgrade_threshold
            ),
            "InclusiveBetweenValidator",
            r.season_pack_upgrade_threshold,
        );
    }
    v.finish()?;
    validate_id(id)?;

    let (svc, mut c) = load(&state).await?;
    c.auto_unmonitor_previously_downloaded_episodes =
        r.auto_unmonitor_previously_downloaded_episodes;
    set(&mut c.recycle_bin, r.recycle_bin);
    c.recycle_bin_cleanup_days = r.recycle_bin_cleanup_days;
    c.download_propers_and_repacks = r.download_propers_and_repacks.as_i32();
    c.create_empty_series_folders = r.create_empty_series_folders;
    c.delete_empty_folders = r.delete_empty_folders;
    c.file_date = r.file_date.as_i32();
    c.rescan_after_refresh = r.rescan_after_refresh.as_i32();
    c.set_permissions_linux = r.set_permissions_linux;
    set(&mut c.chmod_folder, r.chmod_folder);
    set(&mut c.chown_group, r.chown_group);
    c.episode_title_required = r.episode_title_required.as_i32();
    c.skip_free_space_check_when_grabbing = r.skip_free_space_check_when_grabbing;
    c.skip_free_space_check_when_importing = r.skip_free_space_check_when_importing;
    c.minimum_free_space_when_importing = r.minimum_free_space_when_importing;
    c.copy_using_hardlinks = r.copy_using_hardlinks;
    c.use_script_import = r.use_script_import;
    set(&mut c.script_import_path, r.script_import_path);
    c.import_extra_files = r.import_extra_files;
    set(&mut c.extra_file_extensions, r.extra_file_extensions);
    c.enable_media_info = r.enable_media_info;
    set(&mut c.user_rejected_extensions, r.user_rejected_extensions);
    c.season_pack_upgrade = r.season_pack_upgrade.as_i32();
    c.season_pack_upgrade_threshold = r.season_pack_upgrade_threshold;
    svc.save(&c).await.map_err(service_error)?;
    let (_, c) = load(&state).await?;
    Ok(accepted("config/mediamanagement", r.id, mm_resource(&c)))
}

fn is_valid_path(path: &str) -> bool {
    sonarr_core::disk::path_ext::is_path_valid(path, sonarr_core::disk::PathValidation::CurrentOs)
}

async fn folder_exists(path: &str) -> bool {
    tokio::fs::metadata(path).await.is_ok()
}

// ---- Indexer ---------------------------------------------------------------

fn indexer_resource(c: &Config) -> IndexerConfigResource {
    IndexerConfigResource {
        id: 1,
        minimum_age: c.minimum_age,
        retention: c.retention,
        maximum_size: c.maximum_size,
        rss_sync_interval: c.rss_sync_interval,
    }
}

async fn get_indexer(State(state): State<AppState>) -> ApiResult<ApiJson<IndexerConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::ok(indexer_resource(&c)))
}

async fn get_indexer_by_id(
    State(state): State<AppState>,
    IdPath(_): IdPath,
) -> ApiResult<ApiJson<IndexerConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::typed(indexer_resource(&c)))
}

async fn put_indexer(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<IndexerConfigResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    v.at_least("MinimumAge", "Minimum Age", r.minimum_age.into(), 0);
    v.at_least("Retention", "Retention", r.retention.into(), 0);
    if r.rss_sync_interval != 0 && !(10..=120).contains(&r.rss_sync_interval) {
        v.fail(
            "RssSyncInterval",
            "Must be between 10 and 120 or 0 to disable",
            "RssSyncIntervalValidator",
            r.rss_sync_interval,
        );
    }
    v.finish()?;
    validate_id(id)?;

    let (svc, mut c) = load(&state).await?;
    c.minimum_age = r.minimum_age;
    c.retention = r.retention;
    c.maximum_size = r.maximum_size;
    c.rss_sync_interval = r.rss_sync_interval;
    svc.save(&c).await.map_err(service_error)?;
    let (_, c) = load(&state).await?;
    Ok(accepted("config/indexer", r.id, indexer_resource(&c)))
}

// ---- Download client -------------------------------------------------------

fn dc_resource(c: &Config) -> DownloadClientConfigResource {
    DownloadClientConfigResource {
        id: 1,
        download_client_working_folders: Some(c.download_client_working_folders.clone()),
        enable_completed_download_handling: c.enable_completed_download_handling,
        auto_redownload_failed: c.auto_redownload_failed,
        auto_redownload_failed_from_interactive_search: c
            .auto_redownload_failed_from_interactive_search,
    }
}

async fn get_dc(State(state): State<AppState>) -> ApiResult<ApiJson<DownloadClientConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::ok(dc_resource(&c)))
}

async fn get_dc_by_id(
    State(state): State<AppState>,
    IdPath(_): IdPath,
) -> ApiResult<ApiJson<DownloadClientConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::typed(dc_resource(&c)))
}

async fn put_dc(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<DownloadClientConfigResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    v.finish()?;
    validate_id(id)?;

    let (svc, mut c) = load(&state).await?;
    set(
        &mut c.download_client_working_folders,
        r.download_client_working_folders,
    );
    c.enable_completed_download_handling = r.enable_completed_download_handling;
    c.auto_redownload_failed = r.auto_redownload_failed;
    c.auto_redownload_failed_from_interactive_search =
        r.auto_redownload_failed_from_interactive_search;
    svc.save(&c).await.map_err(service_error)?;
    let (_, c) = load(&state).await?;
    Ok(accepted("config/downloadclient", r.id, dc_resource(&c)))
}

// ---- Import lists ----------------------------------------------------------

fn il_resource(c: &Config) -> ImportListConfigResource {
    ImportListConfigResource {
        id: 1,
        list_sync_level: ListSyncLevelType::from_i32(c.list_sync_level).unwrap_or_default(),
        list_sync_tag: c.list_sync_tag,
    }
}

async fn get_il(State(state): State<AppState>) -> ApiResult<ApiJson<ImportListConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::ok(il_resource(&c)))
}

async fn get_il_by_id(
    State(state): State<AppState>,
    IdPath(_): IdPath,
) -> ApiResult<ApiJson<ImportListConfigResource>> {
    let (_, c) = load(&state).await?;
    Ok(ApiJson::typed(il_resource(&c)))
}

async fn put_il(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<ImportListConfigResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    if r.list_sync_level.as_i32() == LIST_SYNC_KEEP_AND_TAG && r.list_sync_tag <= 0 {
        v.fail(
            "ListSyncTag",
            "Tag must be specified",
            "GreaterThanValidator",
            r.list_sync_tag,
        );
    }
    v.finish()?;
    validate_id(id)?;

    let (svc, mut c) = load(&state).await?;
    c.list_sync_level = r.list_sync_level.as_i32();
    c.list_sync_tag = r.list_sync_tag;
    svc.save(&c).await.map_err(service_error)?;
    let (_, c) = load(&state).await?;
    Ok(accepted("config/importlist", r.id, il_resource(&c)))
}
