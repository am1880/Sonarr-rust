//! Controllers for the `imports` feature area: `ManualImport/ManualImportController.cs`
//! (`GET` / `POST /manualimport`), and the SignalR resources of import
//! events (`episodefile`, `episode`, `series`), rendered for the core's
//! import services.

use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::State;
use axum::routing::get;
use axum::Router;
use sonarr_core::app::{AppContext, ResourceAction, ResourceEvent};
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::models::Language;
use sonarr_core::services::episodes::{EpisodeFileService, EpisodeService};
use sonarr_core::services::imports::events::{
    fallback_events, install_renderer, ImportNotification, NotificationRenderer,
};
use sonarr_core::services::imports::manual::{
    media_files, media_files_for_series, quality_weight, reprocess_item, ManualImportItem,
    ReprocessRequest,
};
use sonarr_core::services::imports::{ImportEnv, ImportError, ImportRejection, RejectionType};
use sonarr_core::services::series::SeriesService;

use crate::controllers::episodes::common::{file_resources, publish_episodes};
use crate::controllers::series::resource::load_series_resource;
use crate::error::{ApiError, ApiResult};
use crate::extract::ApiJsonBody;
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers;
use crate::resources::{
    self as api, CustomFormatResource, ImportRejectionResource, ManualImportReprocessResource,
    ManualImportResource,
};
use crate::state::AppState;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    install_renderer(Arc::new(ApiRenderer));
    Router::new().route("/manualimport", get(get_media_files).post(reprocess_items))
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}

fn import_error(e: ImportError) -> ApiError {
    match e {
        ImportError::NotFound(m) => ApiError::ModelNotFound(m),
        ImportError::BadRequest(m) => ApiError::BadRequest(m),
        other => ApiError::Internal(other.to_string()),
    }
}

fn rejection_resource(r: &ImportRejection) -> ImportRejectionResource {
    ImportRejectionResource {
        reason: Some(r.message.clone()),
        r#type: match r.kind {
            RejectionType::Permanent => api::RejectionType::Permanent,
            RejectionType::Temporary => api::RejectionType::Temporary,
        },
    }
}

fn custom_format_resources(item: &ManualImportItem) -> Vec<CustomFormatResource> {
    item.custom_formats
        .iter()
        .map(|cf| CustomFormatResource {
            id: cf.id.get(),
            name: Some(cf.name.clone()),
            include_custom_format_when_renaming: None,
            specifications: None,
        })
        .collect()
}

/// `ManualImportResourceMapper.ToResource` + `AddQualityWeight`.
fn resource(item: &ManualImportItem) -> ManualImportResource {
    ManualImportResource {
        id: sonarr_core::services::activity::hash::hash_int31(&item.path),
        path: Some(item.path.clone()),
        relative_path: Some(item.relative_path.clone()),
        folder_name: item.folder_name.clone(),
        name: item.name.clone(),
        size: item.size,
        series: item
            .series
            .as_ref()
            .map(|s| mappers::series_resource(s, false)),
        season_number: item.season_number,
        episodes: Some(
            item.episodes
                .iter()
                .map(mappers::episode_resource)
                .collect(),
        ),
        episode_file_id: item.episode_file_id.map(|id| id.get()),
        release_group: item.release_group.clone(),
        quality: item.quality.as_ref().map(mappers::quality_model_resource),
        languages: item
            .languages
            .as_ref()
            .map(|l| l.iter().map(mappers::language).collect()),
        quality_weight: item.quality.as_ref().map(quality_weight).unwrap_or(0),
        download_id: item.download_id.clone(),
        custom_formats: Some(custom_format_resources(item)),
        custom_format_score: item.custom_format_score,
        indexer_flags: item.indexer_flags,
        release_type: mappers::release_type_to_api(item.release_type),
        rejections: Some(item.rejections.iter().map(rejection_resource).collect()),
    }
}

async fn env(state: &AppState) -> ApiResult<ImportEnv> {
    ImportEnv::load(state.core()?).await.map_err(import_error)
}

/// `GET /manualimport?folder=&downloadId=&seriesId=&seasonNumber=&filterExistingFiles=`.
async fn get_media_files(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<ManualImportResource>>> {
    let series_id = q.parse_opt::<i32>("seriesId")?;
    let season_number = q.parse_opt::<i32>("seasonNumber")?;
    let filter_existing = q.bool("filterExistingFiles", true)?;
    let folder = q.get("folder").filter(|f| !f.trim().is_empty());
    let download_id = q.get("downloadId").filter(|d| !d.trim().is_empty());
    if series_id.is_none() && folder.is_none() && download_id.is_none() {
        return Ok(ApiJson::ok(Vec::new()));
    }
    let env = env(&state).await?;
    let items = match series_id {
        Some(id) => media_files_for_series(&env, SeriesId::new(id), season_number).await,
        None => media_files(&env, folder, download_id, None, filter_existing).await,
    }
    .map_err(import_error)?;
    Ok(ApiJson::ok(items.iter().map(resource).collect()))
}

/// `POST /manualimport`: re-evaluates edited items.
async fn reprocess_items(
    State(state): State<AppState>,
    ApiJsonBody(mut items): ApiJsonBody<Vec<ManualImportReprocessResource>>,
) -> ApiResult<ApiJson<Vec<ManualImportReprocessResource>>> {
    let env = env(&state).await?;
    for item in &mut items {
        let quality = match &item.quality {
            Some(q) => mappers::quality_model_from_resource(q)?,
            None => sonarr_core::QualityModel::new(
                sonarr_core::Quality::UNKNOWN,
                sonarr_core::Revision::default(),
            ),
        };
        let languages: Option<Vec<Language>> = match &item.languages {
            Some(l) => Some(
                l.iter()
                    .map(mappers::language_from_resource)
                    .collect::<Result<_, _>>()?,
            ),
            None => None,
        };
        let request = ReprocessRequest {
            path: item.path.clone().unwrap_or_default(),
            download_id: item.download_id.clone(),
            series_id: SeriesId::new(item.series_id),
            season_number: item.season_number,
            episode_ids: item
                .episode_ids
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(EpisodeId::new)
                .collect(),
            release_group: item.release_group.clone(),
            quality,
            languages: languages.clone(),
            indexer_flags: item.indexer_flags,
            release_type: mappers::release_type_from_api(item.release_type),
        };
        let processed = reprocess_item(&env, &request).await.map_err(import_error)?;

        item.season_number = processed.season_number;
        item.episodes = Some(
            processed
                .episodes
                .iter()
                .map(mappers::episode_resource)
                .collect(),
        );
        item.release_type = mappers::release_type_to_api(processed.release_type);
        item.indexer_flags = processed.indexer_flags;
        item.rejections = Some(
            processed
                .rejections
                .iter()
                .map(rejection_resource)
                .collect(),
        );
        item.custom_formats = Some(custom_format_resources(&processed));
        item.custom_format_score = processed.custom_format_score;

        // Only set the language/quality if they're unknown and languages were returned.
        // Languages won't be returned when reprocessing if the season/episode isn't filled in yet and we don't want to return no languages to the client.
        let unknown_languages = languages.as_ref().is_none_or(|l| {
            l.len() <= 1 && l.first().copied().unwrap_or(Language::UNKNOWN) == Language::UNKNOWN
        });
        if let Some(processed_languages) = processed.languages.as_ref().filter(|l| !l.is_empty()) {
            if unknown_languages {
                item.languages = Some(processed_languages.iter().map(mappers::language).collect());
            }
        }
        if quality.quality == sonarr_core::Quality::UNKNOWN {
            if let Some(q) = &processed.quality {
                item.quality = Some(mappers::quality_model_resource(q));
            }
        }
        if item
            .release_group
            .as_deref()
            .is_some_and(|g| !g.trim().is_empty())
        {
            item.release_group = processed.release_group.clone();
        }

        // Clear episode IDs in favour of the full episode
        item.episode_ids = None;
    }
    Ok(ApiJson::ok(items))
}

/// Renders import notifications as upstream's SignalR resources.
struct ApiRenderer;

#[async_trait]
impl NotificationRenderer for ApiRenderer {
    async fn render(&self, ctx: &AppContext, n: &ImportNotification) -> Vec<ResourceEvent> {
        match render(ctx, n).await {
            Ok(events) => events,
            Err(e) => {
                tracing::debug!("Unable to render {n:?}: {e}");
                fallback_events(n)
            }
        }
    }
}

fn event<T: serde::Serialize>(name: &str, resource: &T) -> ResourceEvent {
    ResourceEvent {
        name: name.to_string(),
        action: ResourceAction::Updated,
        resource: serde_json::to_value(resource).ok(),
    }
}

async fn render(ctx: &AppContext, n: &ImportNotification) -> ApiResult<Vec<ResourceEvent>> {
    match n {
        ImportNotification::EpisodeFileUpdated { file_id, .. } => {
            let file = EpisodeFileService::new(ctx).get(*file_id).await?;
            Ok(file_resources(ctx, std::slice::from_ref(&file))
                .await?
                .iter()
                .map(|r| event("episodefile", r))
                .collect())
        }
        ImportNotification::EpisodeFileDeleted { .. } => Ok(fallback_events(n)),
        ImportNotification::EpisodesUpdated { episode_ids } => {
            let episodes = EpisodeService::new(ctx).get_many(episode_ids).await?;
            // `publish_episodes` broadcasts them itself.
            publish_episodes(ctx, &episodes).await?;
            Ok(Vec::new())
        }
        ImportNotification::SeriesUpdated { series_id } => {
            let svc = SeriesService::new(ctx);
            let series = svc
                .get(*series_id)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;
            let mut resource = load_series_resource(&svc, "", &series, false).await?;
            // Image URLs need the URL base, which is not known here; the
            // UI merges updates, so omitting them keeps the current ones.
            resource.images = None;
            Ok(vec![event("series", &resource)])
        }
    }
}
