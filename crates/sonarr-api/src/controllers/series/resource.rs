//! Building `SeriesResource`s the way upstream v4's `SeriesController`
//! does: `ToResource`, `MapCoversToLocal`, `LinkSeriesStatistics`,
//! `PopulateAlternateTitles` and `LinkRootFolderPath`.

use std::collections::HashMap;

use serde::Deserialize;
use sonarr_core::app::AppContext;
use sonarr_core::ids::SeriesId;
use sonarr_core::models::Series;
use sonarr_core::services::series::{
    media_covers, AlternateTitle, FieldFailure, RootFolder, SeriesError, SeriesService,
};
use sonarr_core::tv::stats::{SeasonStatistics, SeriesStatistics};

use crate::error::{ApiError, ValidationFailure};
use crate::resources::mappers;
use crate::resources::{
    AlternateTitleResource, ApplyTags, NewItemMonitorTypes, RootFolderResource,
    SeasonStatisticsResource, SeriesResource, SeriesStatisticsResource, SeriesTypes,
    UnmappedFolder,
};

/// `SeriesError` → upstream's error responses.
pub fn api_error(e: SeriesError) -> ApiError {
    match e {
        SeriesError::SeriesNotFound(id) => {
            ApiError::ModelNotFound(format!("Series with ID {id} does not exist"))
        }
        SeriesError::RootFolderNotFound(id) => {
            ApiError::ModelNotFound(format!("RootFolder with ID {id} does not exist"))
        }
        SeriesError::Validation(failures) => {
            ApiError::Validation(failures.into_iter().map(validation_failure).collect())
        }
        SeriesError::BadRequest(m) => ApiError::Client {
            status: axum::http::StatusCode::BAD_REQUEST,
            message: m,
        },
        SeriesError::MetadataUnavailable(m) => ApiError::Client {
            status: axum::http::StatusCode::SERVICE_UNAVAILABLE,
            message: m,
        },
        SeriesError::Db(e) => ApiError::Internal(e.to_string()),
        SeriesError::Other(m) => ApiError::Internal(m),
    }
}

/// `FieldFailure` → API `ValidationFailure`.
pub fn validation_failure(f: FieldFailure) -> ValidationFailure {
    let mut v = ValidationFailure::new(f.property, f.message);
    v.attempted_value = f.attempted_value;
    v.error_code = f.error_code;
    v
}

/// The per-request data `SeriesController` links into resources.
pub struct ResourceContext {
    pub url_base: String,
    pub statistics: HashMap<SeriesId, SeriesStatistics>,
    pub alternate_titles: HashMap<i32, Vec<AlternateTitle>>,
    pub root_folders: Vec<String>,
}

impl ResourceContext {
    /// Loads what resources of `series` need, once: statistics (of the one
    /// series when there is only one, as upstream's `GetResourceById` does,
    /// else of every series), the scene mappings of their TVDB ids and the
    /// root folders.
    pub async fn load(
        svc: &SeriesService,
        url_base: &str,
        series: &[Series],
    ) -> Result<Self, ApiError> {
        let statistics = async {
            Ok(match series {
                [] => HashMap::new(),
                [one] => std::iter::once((one.id, svc.statistics(one.id).await?)).collect(),
                _ => svc.statistics_all().await?,
            })
        };
        let mut tvdb_ids: Vec<i32> = series.iter().map(|s| s.tvdb_id).collect();
        tvdb_ids.sort_unstable();
        tvdb_ids.dedup();
        let root_folders = sonarr_core::services::series::RootFolderService::new(svc.context());
        // Independent reads: run them side by side on the pool.
        let (statistics, alternate_titles, root_folders) = tokio::try_join!(
            statistics,
            svc.alternate_titles_for(&tvdb_ids),
            root_folders.all(),
        )
        .map_err(api_error)?;
        let root_folders = root_folders.into_iter().map(|r| r.path).collect();
        Ok(Self {
            url_base: url_base.to_string(),
            statistics,
            alternate_titles,
            root_folders,
        })
    }
}

/// `SeasonStatisticsResourceMapper.ToResource`.
pub fn season_statistics_resource(s: &SeasonStatistics) -> SeasonStatisticsResource {
    SeasonStatisticsResource {
        next_airing: s.next_airing(),
        previous_airing: s.previous_airing(),
        episode_file_count: s.episode_file_count,
        episode_count: s.episode_count,
        total_episode_count: s.total_episode_count,
        size_on_disk: s.size_on_disk,
        release_groups: Some(s.release_groups()),
        percent_of_episodes: s.percent_of_episodes(),
    }
}

/// `SeriesStatisticsResourceMapper.ToResource(seasons)`.
pub fn series_statistics_resource(
    s: &SeriesStatistics,
    resource: &SeriesResource,
) -> SeriesStatisticsResource {
    let season_count = resource
        .seasons
        .iter()
        .flatten()
        .filter(|s| s.season_number > 0)
        .count();
    SeriesStatisticsResource {
        season_count: i32::try_from(season_count).unwrap_or(i32::MAX),
        episode_file_count: s.episode_file_count,
        episode_count: s.episode_count,
        total_episode_count: s.total_episode_count,
        size_on_disk: s.size_on_disk,
        release_groups: Some(s.release_groups.clone()),
        percent_of_episodes: s.percent_of_episodes(),
    }
}

/// `LinkSeriesStatistics`.
pub fn link_statistics(resource: &mut SeriesResource, stats: &SeriesStatistics) {
    if resource.last_aired.is_none() {
        resource.last_aired = stats.last_aired;
    }
    resource.previous_airing = stats.previous_airing;
    resource.next_airing = stats.next_airing;
    resource.statistics = Some(series_statistics_resource(stats, resource));
    for season in resource.seasons.iter_mut().flatten() {
        season.statistics = stats
            .season_statistics
            .iter()
            .find(|s| s.season_number == season.season_number)
            .map(season_statistics_resource);
    }
}

fn alternate_title_resource(t: &AlternateTitle) -> AlternateTitleResource {
    AlternateTitleResource {
        title: t.title.clone(),
        season_number: t.season_number,
        scene_season_number: t.scene_season_number,
        scene_origin: t.scene_origin.clone(),
        comment: t.comment.clone(),
    }
}

/// `MapCoversToLocal` on a model's images, then `ToResource`.
pub async fn base_resource(
    ctx: &AppContext,
    url_base: &str,
    series: &Series,
    include_season_images: bool,
) -> SeriesResource {
    let mut images = series.images.clone();
    media_covers::convert_to_local_urls(ctx, url_base, series.id.get(), &mut images).await;
    let mut resource = mappers::series_resource(series, include_season_images);
    resource.images = Some(images.iter().map(mappers::media_cover).collect());
    resource
}

/// The full library resource (`GetSeriesResource`).
pub async fn series_resource(
    ctx: &AppContext,
    rc: &ResourceContext,
    series: &Series,
    include_season_images: bool,
) -> SeriesResource {
    let mut resource = base_resource(ctx, &rc.url_base, series, include_season_images).await;
    if let Some(stats) = rc.statistics.get(&series.id) {
        link_statistics(&mut resource, stats);
    }
    resource.alternate_titles = Some(
        rc.alternate_titles
            .get(&series.tvdb_id)
            .map(|v| v.iter().map(alternate_title_resource).collect())
            .unwrap_or_default(),
    );
    resource.root_folder_path =
        sonarr_core::services::series::best_root_folder(&rc.root_folders, &series.path);
    resource
}

/// One library series as a resource, loading what it needs.
pub async fn load_series_resource(
    svc: &SeriesService,
    url_base: &str,
    series: &Series,
    include_season_images: bool,
) -> Result<SeriesResource, ApiError> {
    let rc = ResourceContext::load(svc, url_base, std::slice::from_ref(series)).await?;
    Ok(series_resource(svc.context(), &rc, series, include_season_images).await)
}

/// The lookup resource (`SeriesLookupController.MapToResource`).
pub async fn lookup_resource(
    svc: &SeriesService,
    url_base: &str,
    series: &Series,
) -> Result<SeriesResource, ApiError> {
    let mut resource = base_resource(svc.context(), url_base, series, false).await;
    resource.remote_poster = series
        .images
        .iter()
        .find(|c| c.cover_type == sonarr_core::models::MediaCoverType::Poster)
        .and_then(|c| c.remote_url.clone());
    resource.folder = Some(svc.series_folder(series).await.map_err(api_error)?);
    resource.statistics = Some(series_statistics_resource(
        &SeriesStatistics::default(),
        &resource,
    ));
    Ok(resource)
}

/// `RootFolderResourceMapper.ToResource`.
pub fn root_folder_resource(r: &RootFolder) -> RootFolderResource {
    RootFolderResource {
        id: r.id,
        // `RootFolderResource.ToResource`: `model.Path.GetCleanPath()`; the
        // stored path keeps the trailing slash it was added with.
        path: Some(
            sonarr_core::disk::path_ext::get_clean_path(&r.path).unwrap_or_else(|| r.path.clone()),
        ),
        accessible: r.accessible,
        free_space: r.free_space,
        total_space: r.total_space,
        unmapped_folders: Some(
            r.unmapped_folders
                .iter()
                .map(|u| UnmappedFolder {
                    name: Some(u.name.clone()),
                    path: Some(u.path.clone()),
                    relative_path: Some(u.relative_path.clone()),
                })
                .collect(),
        ),
    }
}

/// v4 `SeriesEditorResource` (nullable members are optional, unlike the
/// generated DTO).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SeriesEditorRequest {
    pub series_ids: Vec<i32>,
    pub monitored: Option<bool>,
    pub monitor_new_items: Option<NewItemMonitorTypes>,
    pub quality_profile_id: Option<i32>,
    pub series_type: Option<SeriesTypes>,
    pub season_folder: Option<bool>,
    pub root_folder_path: Option<String>,
    pub tags: Option<Vec<i32>>,
    pub apply_tags: ApplyTags,
    pub move_files: bool,
    pub delete_files: bool,
    pub add_import_list_exclusion: bool,
}
