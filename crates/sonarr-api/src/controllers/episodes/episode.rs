//! `Sonarr.Api.V3/Episodes/EpisodeController.cs`: `GET /episode`,
//! `GET /episode/{id}`, `PUT /episode/{id}`, `PUT /episode/monitor`.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::Router;
use sonarr_core::ids::{EpisodeFileId, EpisodeId, SeriesId};
use sonarr_core::services::episodes::EpisodeService;

use super::common::{episode_resource_with, episode_resources, publish_episodes, Includes};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::{EpisodeResource, EpisodesMonitoredResource};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/episode", get(list))
        .route("/episode/monitor", put(set_episodes_monitored))
        .route("/episode/{id}", get(get_by_id).put(set_episode_monitored))
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<EpisodeResource>>> {
    let ctx = state.core()?;
    let series_id: Option<i32> = q.parse_opt("seriesId")?;
    let season_number: Option<i32> = q.parse_opt("seasonNumber")?;
    let episode_ids: Vec<i32> = q.parse_all("episodeIds")?;
    let episode_file_id: Option<i32> = q.parse_opt("episodeFileId")?;
    let includes = Includes {
        series: q.bool("includeSeries", false)?,
        episode_file: q.bool("includeEpisodeFile", false)?,
        images: q.bool("includeImages", false)?,
    };
    let service = EpisodeService::new(ctx);

    let episodes = if let Some(series_id) = series_id {
        match season_number {
            Some(season) => service.by_season(SeriesId::new(series_id), season).await?,
            None => service.by_series(SeriesId::new(series_id)).await?,
        }
    } else if !episode_ids.is_empty() {
        let ids: Vec<EpisodeId> = episode_ids.into_iter().map(EpisodeId::new).collect();
        service.get_many(&ids).await?
    } else if let Some(file_id) = episode_file_id {
        service.by_file_id(EpisodeFileId::new(file_id)).await?
    } else {
        return Err(ApiError::BadRequest(
            "seriesId or episodeIds must be provided".into(),
        ));
    };

    let resources =
        episode_resources(ctx, &episodes, BTreeMap::new(), BTreeMap::new(), includes).await?;
    Ok(ApiJson::ok(resources))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<EpisodeResource>> {
    let ctx = state.core()?;
    let episode = EpisodeService::new(ctx).get(EpisodeId::new(id)).await?;
    Ok(ApiJson::ok(
        episode_resource_with(ctx, &episode, Includes::ALL).await?,
    ))
}

async fn set_episode_monitored(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(resource): ApiJsonBody<EpisodeResource>,
) -> ApiResult<ApiJson<EpisodeResource>> {
    let ctx = state.core()?;
    let episode = EpisodeService::new(ctx)
        .set_episode_monitored(EpisodeId::new(id), resource.monitored)
        .await?;
    publish_episodes(ctx, std::slice::from_ref(&episode)).await?;
    let resource = episode_resource_with(ctx, &episode, Includes::default()).await?;
    Ok(ApiJson::ok(resource).with_status(StatusCode::ACCEPTED))
}

async fn set_episodes_monitored(
    State(state): State<AppState>,
    q: QueryParams,
    ApiJsonBody(resource): ApiJsonBody<EpisodesMonitoredResource>,
) -> ApiResult<ApiJson<Vec<EpisodeResource>>> {
    let ctx = state.core()?;
    let include_images = q.bool("includeImages", false)?;
    let ids: Vec<EpisodeId> = resource
        .episode_ids
        .unwrap_or_default()
        .into_iter()
        .map(EpisodeId::new)
        .collect();
    let service = EpisodeService::new(ctx);
    if let [only] = ids.as_slice() {
        service
            .set_episode_monitored(*only, resource.monitored)
            .await?;
    } else {
        service.set_monitored(&ids, resource.monitored).await?;
    }

    let episodes = service.get_many(&ids).await?;
    publish_episodes(ctx, &episodes).await?;
    let includes = Includes {
        images: include_images,
        ..Includes::default()
    };
    let resources =
        episode_resources(ctx, &episodes, BTreeMap::new(), BTreeMap::new(), includes).await?;
    Ok(ApiJson::ok(resources).with_status(StatusCode::ACCEPTED))
}
