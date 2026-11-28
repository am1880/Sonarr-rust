//! `Sonarr.Api.V3/EpisodeFiles/EpisodeFileController.cs`:
//! `GET /episodefile`, `GET|PUT|DELETE /episodefile/{id}`,
//! `PUT /episodefile/editor`, `DELETE|PUT /episodefile/bulk`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::Router;
use serde_json::Value;
use sonarr_core::app::{AppContext, ResourceAction};
use sonarr_core::ids::{EpisodeFileId, SeriesId};
use sonarr_core::models::{EpisodeFile, IndexerFlags, Language};
use sonarr_core::services::episodes::{
    is_scene_title, EpisodeFileCalculator, EpisodeFileService, EpisodeService,
};

use super::common::{
    file_resource, file_resources, publish, publish_deleted, publish_episodes, EPISODE_FILE,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers::{
    language_from_resource, quality_model_from_resource, release_type_from_api,
};
use crate::resources::{EpisodeFileListResource, EpisodeFileResource, Language as ApiLanguage};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/episodefile", get(list))
        .route("/episodefile/editor", put(editor))
        .route("/episodefile/bulk", put(bulk_update).delete(bulk_delete))
        .route(
            "/episodefile/{id}",
            get(get_by_id).put(set_quality).delete(delete_one),
        )
}

async fn resource_by_id(ctx: &AppContext, id: EpisodeFileId) -> ApiResult<EpisodeFileResource> {
    let service = EpisodeFileService::new(ctx);
    let file = service.get(id).await?;
    let series = service.series(file.series_id).await?;
    let calc = EpisodeFileCalculator::load(ctx).await?;
    Ok(file_resource(&file, &series, &calc))
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<EpisodeFileResource>>> {
    let ctx = state.core()?;
    let series_id: Option<i32> = q.parse_opt("seriesId")?;
    let ids: Vec<i32> = q.parse_all("episodeFileIds")?;
    let service = EpisodeFileService::new(ctx);

    let files = match series_id {
        Some(series_id) => {
            // `GetSeries` first: an unknown series is a 404.
            service.series(SeriesId::new(series_id)).await?;
            service.by_series(SeriesId::new(series_id)).await?
        }
        None if !ids.is_empty() => {
            let ids: Vec<EpisodeFileId> = ids.into_iter().map(EpisodeFileId::new).collect();
            let mut files = service.get_many(&ids).await?;
            // Grouped by series, as upstream's `GroupBy(e => e.SeriesId)`.
            files.sort_by_key(|f| f.series_id);
            files
        }
        None => {
            return Err(ApiError::BadRequest(
                "seriesId or episodeFileIds must be provided".into(),
            ))
        }
    };
    Ok(ApiJson::ok(file_resources(ctx, &files).await?))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<EpisodeFileResource>> {
    let ctx = state.core()?;
    Ok(ApiJson::ok(
        resource_by_id(ctx, EpisodeFileId::new(id)).await?,
    ))
}

fn apply_scene_name(file: &mut EpisodeFile, scene_name: Option<&str>) {
    if let Some(name) = scene_name {
        if is_scene_title(name) {
            file.scene_name = Some(name.to_string());
        }
    }
}

fn languages(list: &[ApiLanguage]) -> ApiResult<Vec<Language>> {
    list.iter().map(language_from_resource).collect()
}

async fn publish_files(ctx: &AppContext, resources: &[EpisodeFileResource]) {
    for r in resources {
        publish(ctx, EPISODE_FILE, ResourceAction::Updated, r);
    }
}

/// `PUT /episodefile/{id}` (`SetQuality`): quality, scene name and
/// release group; answers 202 with the resource.
async fn set_quality(
    State(state): State<AppState>,
    IdPath(path_id): IdPath,
    ApiJsonBody(resource): ApiJsonBody<EpisodeFileResource>,
) -> ApiResult<ApiJson<EpisodeFileResource>> {
    let ctx = state.core()?;
    let id = if resource.id != 0 {
        resource.id
    } else {
        path_id
    };
    let service = EpisodeFileService::new(ctx);
    let mut file = service.get(EpisodeFileId::new(id)).await?;
    if let Some(quality) = &resource.quality {
        file.quality = quality_model_from_resource(quality)?;
    }
    apply_scene_name(&mut file, resource.scene_name.as_deref());
    if let Some(group) = &resource.release_group {
        file.release_group = Some(group.clone());
    }
    service.update(&file).await?;

    let resource = resource_by_id(ctx, file.id).await?;
    publish_files(ctx, std::slice::from_ref(&resource)).await;
    Ok(ApiJson::ok(resource).with_status(StatusCode::ACCEPTED))
}

/// `PUT /episodefile/editor` (obsolete upstream, still used by tools).
async fn editor(
    State(state): State<AppState>,
    ApiJsonBody(resource): ApiJsonBody<EpisodeFileListResource>,
) -> ApiResult<ApiJson<Vec<EpisodeFileResource>>> {
    let ctx = state.core()?;
    let service = EpisodeFileService::new(ctx);
    let ids: Vec<EpisodeFileId> = resource
        .episode_file_ids
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(EpisodeFileId::new)
        .collect();
    let mut files = service.get_many(&ids).await?;
    let new_languages = resource.languages.as_deref().map(languages).transpose()?;
    let new_quality = resource
        .quality
        .as_ref()
        .map(quality_model_from_resource)
        .transpose()?;
    for file in &mut files {
        if let Some(langs) = &new_languages {
            file.languages = langs.clone();
        }
        if let Some(q) = new_quality {
            file.quality = q;
        }
        apply_scene_name(file, resource.scene_name.as_deref());
        if let Some(group) = &resource.release_group {
            file.release_group = Some(group.clone());
        }
    }
    if files.is_empty() {
        return Err(ApiError::InvalidOperation(
            "Sequence contains no elements".into(),
        ));
    }
    service.update_many(&files).await?;
    let resources = file_resources(ctx, &files).await?;
    publish_files(ctx, &resources).await;
    Ok(ApiJson::ok(resources).with_status(StatusCode::ACCEPTED))
}

/// `PUT /episodefile/bulk`: per-file changes. Only properties present in
/// the body are applied (upstream would reset an absent `releaseType` to
/// `unknown`, because the C# enum is never null).
async fn bulk_update(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<Vec<Value>>,
) -> ApiResult<ApiJson<Vec<EpisodeFileResource>>> {
    let ctx = state.core()?;
    let service = EpisodeFileService::new(ctx);

    let mut changes = Vec::with_capacity(body.len());
    for value in &body {
        let resource: EpisodeFileResource = serde_json::from_value(value.clone())
            .map_err(|e| ApiError::ModelBinding(vec![("$".into(), e.to_string())]))?;
        let has_release_type = value
            .as_object()
            .is_some_and(|o| o.get("releaseType").is_some_and(|v| !v.is_null()));
        changes.push((resource, has_release_type));
    }

    let ids: Vec<EpisodeFileId> = changes
        .iter()
        .map(|(r, _)| EpisodeFileId::new(r.id))
        .collect();
    let mut files = service.get_many(&ids).await?;
    for file in &mut files {
        let Some((resource, has_release_type)) =
            changes.iter().find(|(r, _)| r.id == file.id.get())
        else {
            continue;
        };
        if let Some(langs) = &resource.languages {
            // Don't allow user to set files with 'Original' language.
            file.languages = languages(langs)?
                .into_iter()
                .filter(|l| *l != Language::ORIGINAL)
                .collect();
        }
        if let Some(q) = &resource.quality {
            file.quality = quality_model_from_resource(q)?;
        }
        apply_scene_name(file, resource.scene_name.as_deref());
        if let Some(group) = &resource.release_group {
            file.release_group = Some(group.clone());
        }
        if let Some(flags) = resource.indexer_flags {
            file.indexer_flags = IndexerFlags(flags);
        }
        if *has_release_type {
            file.release_type = release_type_from_api(resource.release_type);
        }
    }
    if files.is_empty() {
        return Err(ApiError::InvalidOperation(
            "Sequence contains no elements".into(),
        ));
    }
    service.update_many(&files).await?;
    let resources = file_resources(ctx, &files).await?;
    publish_files(ctx, &resources).await;
    Ok(ApiJson::ok(resources).with_status(StatusCode::ACCEPTED))
}

async fn delete_file(ctx: &AppContext, file: &EpisodeFile) -> ApiResult<()> {
    let service = EpisodeFileService::new(ctx);
    let series = service.series(file.series_id).await?;
    let detached = service.delete(&series, file).await?;
    // Upstream broadcasts the detached episodes (`episodeFileId: 0`) before
    // the file's deletion. The other way round, an open episode modal sees
    // its file disappear while the episode still points at it, refetches
    // `GET /episodefile/{id}` and shows "Unable to load episode files".
    if !detached.is_empty() {
        let episodes = EpisodeService::new(ctx).get_many(&detached).await?;
        publish_episodes(ctx, &episodes).await?;
    }
    // The series' statistics changed too (upstream's `SeriesUpdatedEvent`).
    sonarr_core::services::imports::events::notify(
        ctx,
        sonarr_core::services::imports::events::ImportNotification::SeriesUpdated {
            series_id: file.series_id,
        },
    )
    .await;
    publish_deleted(ctx, EPISODE_FILE, file.id.get());
    Ok(())
}

/// `DELETE /episodefile/{id}`.
async fn delete_one(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<StatusCode> {
    let ctx = state.core()?;
    let file = EpisodeFileService::new(ctx)
        .find(EpisodeFileId::new(id))
        .await?
        .ok_or(ApiError::Client {
            status: StatusCode::NOT_FOUND,
            message: "Episode file not found".into(),
        })?;
    delete_file(ctx, &file).await?;
    Ok(StatusCode::OK)
}

/// `DELETE /episodefile/bulk`: answers `{}`.
async fn bulk_delete(
    State(state): State<AppState>,
    ApiJsonBody(resource): ApiJsonBody<EpisodeFileListResource>,
) -> ApiResult<ApiJson<Value>> {
    let ctx = state.core()?;
    let ids: Vec<EpisodeFileId> = resource
        .episode_file_ids
        .unwrap_or_default()
        .into_iter()
        .map(EpisodeFileId::new)
        .collect();
    let files = EpisodeFileService::new(ctx).get_many(&ids).await?;
    for file in &files {
        delete_file(ctx, file).await?;
    }
    Ok(ApiJson::ok(serde_json::json!({})))
}
