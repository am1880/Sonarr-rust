//! Controllers for the `releases` feature area: upstream
//! `Sonarr.Api.V3/Indexers/ReleaseController.cs` (`GET`/`POST /release`),
//! `ReleasePushController.cs` (`POST /release/push`) and the grab actions of
//! `Queue/QueueActionController.cs` (`POST /queue/grab/{id}`,
//! `POST /queue/grab/bulk`).

mod resource;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::Router;
use serde_json::Value;
use sonarr_core::app::AppContext;
use sonarr_core::decision::DownloadDecision;
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::services::episodes::EpisodeError;
use sonarr_core::services::releases::interactive::{
    cache_remote_episode, grab_pending, grab_release, interactive_episode_search,
    interactive_season_search, push_release, rss_releases, GrabRequest,
};
use sonarr_core::services::releases::ReleaseError;
use sonarr_core::services::settings::QualityProfileService;

use crate::error::{ApiError, ApiResult, ValidationFailure};
use crate::extract::{ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers;
use crate::resources::{QueueBulkResource, ReleaseResource};
use crate::state::AppState;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .route("/release", get(list).post(grab))
        .route("/release/push", post(push))
        .route("/queue/grab/bulk", post(queue_grab_bulk))
        .route("/queue/grab/{id}", post(queue_grab))
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}

fn client(status: StatusCode, message: impl Into<String>) -> ApiError {
    ApiError::Client {
        status,
        message: message.into(),
    }
}

/// Maps a release service error to upstream's response.
fn api_error(e: ReleaseError) -> ApiError {
    match e {
        ReleaseError::NotFound(m) if m.is_empty() => client(StatusCode::NOT_FOUND, "NotFound"),
        ReleaseError::NotFound(m) => client(StatusCode::NOT_FOUND, m),
        ReleaseError::SearchFailed(m) => client(StatusCode::BAD_REQUEST, m),
        ReleaseError::Episodes(e @ EpisodeError::NotFound { .. }) => {
            ApiError::ModelNotFound(e.to_string())
        }
        other => client(StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
    }
}

/// `ReleaseControllerBase.MapDecisions` (+ the release controller's
/// caching of each remote episode).
async fn map_decisions(
    ctx: &AppContext,
    decisions: &[DownloadDecision],
    cache: bool,
) -> ApiResult<Vec<ReleaseResource>> {
    let profile = QualityProfileService::new(ctx)
        .default_profile("", None, &[])
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let now = chrono::Utc::now();
    Ok(decisions
        .iter()
        .enumerate()
        .map(|(weight, d)| {
            if cache {
                cache_remote_episode(ctx, &d.remote_episode);
            }
            resource::release_resource(d, &profile, i32::try_from(weight).unwrap_or(i32::MAX), now)
        })
        .collect())
}

/// `GET /release?episodeId=` / `?seriesId=&seasonNumber=` / no parameters
/// (RSS).
async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<ReleaseResource>>> {
    let ctx = state.core()?;
    let series_id: Option<i32> = q.parse_opt("seriesId")?;
    let episode_id: Option<i32> = q.parse_opt("episodeId")?;
    let season_number: Option<i32> = q.parse_opt("seasonNumber")?;

    let decisions = if let Some(episode_id) = episode_id {
        interactive_episode_search(ctx, EpisodeId::new(episode_id))
            .await
            .map_err(|e| {
                tracing::error!("Episode search failed: {e}");
                api_error(e)
            })?
    } else if let (Some(series_id), Some(season_number)) = (series_id, season_number) {
        interactive_season_search(ctx, SeriesId::new(series_id), season_number)
            .await
            .map_err(|e| {
                tracing::error!("Season search failed: {e}");
                api_error(e)
            })?
    } else {
        rss_releases(ctx).await.map_err(api_error)?
    };

    Ok(ApiJson::ok(map_decisions(ctx, &decisions, true).await?))
}

/// `POST /release`: grabs a cached release.
async fn grab(
    State(state): State<AppState>,
    ApiJsonBody(release): ApiJsonBody<ReleaseResource>,
) -> ApiResult<ApiJson<ReleaseResource>> {
    let ctx = state.core()?;

    let mut failures = Vec::new();
    if release.indexer_id <= 0 {
        failures.push(
            ValidationFailure::new("IndexerId", "'Indexer Id' must be greater than '0'.")
                .with_attempted_value(Value::from(release.indexer_id)),
        );
    }
    if release.guid.as_deref().is_none_or(|g| g.trim().is_empty()) {
        failures.push(ValidationFailure::new("Guid", "'Guid' must not be empty."));
    }
    if !failures.is_empty() {
        return Err(ApiError::Validation(failures));
    }

    let quality = release
        .quality
        .as_ref()
        .map(mappers::quality_model_from_resource)
        .transpose()?;
    let languages = release
        .languages
        .as_ref()
        .map(|ls| {
            ls.iter()
                .map(mappers::language_from_resource)
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?;

    let request = GrabRequest {
        indexer_id: release.indexer_id,
        guid: release.guid.clone().unwrap_or_default(),
        series_id: release.series_id.map(SeriesId::new),
        episode_id: release.episode_id.map(EpisodeId::new),
        episode_ids: release
            .episode_ids
            .as_ref()
            .map(|ids| ids.iter().copied().map(EpisodeId::new).collect()),
        quality,
        languages,
        download_client_id: release.download_client_id,
        should_override: release.should_override == Some(true),
    };

    match grab_release(ctx, &request).await {
        Ok(()) => Ok(ApiJson::ok(release)),
        Err(ReleaseError::ReleaseDownload(m)) => {
            tracing::error!("{m}");
            Err(client(
                StatusCode::CONFLICT,
                "Getting release from indexer failed",
            ))
        }
        Err(e) => Err(api_error(e)),
    }
}

/// Upstream `ReleasePushController` validators.
fn validate_push(r: &ReleaseResource) -> ApiResult<()> {
    let empty = |v: &Option<String>| v.as_deref().is_none_or(|s| s.trim().is_empty());
    let mut failures = Vec::new();
    if empty(&r.title) {
        failures.push(ValidationFailure::new(
            "Title",
            "'Title' must not be empty.",
        ));
    }
    if empty(&r.download_url) && empty(&r.magnet_url) {
        failures.push(ValidationFailure::new(
            "DownloadUrl",
            "'Download Url' must not be empty.",
        ));
        failures.push(ValidationFailure::new(
            "MagnetUrl",
            "'Magnet Url' must not be empty.",
        ));
    }
    if r.protocol.as_i32() == 0 {
        failures.push(ValidationFailure::new(
            "Protocol",
            "'Protocol' must not be empty.",
        ));
    }
    if r.publish_date == chrono::DateTime::<chrono::Utc>::default() {
        failures.push(ValidationFailure::new(
            "PublishDate",
            "'Publish Date' must not be empty.",
        ));
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(ApiError::Validation(failures))
    }
}

/// `POST /release/push`.
async fn push(
    State(state): State<AppState>,
    ApiJsonBody(release): ApiJsonBody<ReleaseResource>,
) -> ApiResult<ApiJson<Vec<ReleaseResource>>> {
    let ctx = state.core()?;
    tracing::info!(
        "Release pushed: {}",
        release.title.as_deref().unwrap_or_default()
    );
    validate_push(&release)?;

    let info = resource::release_info_from_resource(&release);
    let decision = push_release(
        ctx,
        info,
        release.download_client_id,
        release.download_client.as_deref(),
    )
    .await
    .map_err(api_error)?;

    let Some(decision) = decision else {
        return Err(ApiError::Validation(vec![ValidationFailure::new(
            "Title",
            "Unable to parse",
        )
        .with_attempted_value(Value::from(
            release.title.clone().unwrap_or_default(),
        ))]));
    };

    Ok(ApiJson::ok(
        map_decisions(ctx, std::slice::from_ref(&decision), false).await?,
    ))
}

/// `POST /queue/grab/{id}`.
async fn queue_grab(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<Value>> {
    let ctx = state.core()?;
    grab_pending(ctx, id).await.map_err(api_error)?;
    Ok(ApiJson::ok(serde_json::json!({})))
}

/// `POST /queue/grab/bulk`.
async fn queue_grab_bulk(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<QueueBulkResource>,
) -> ApiResult<ApiJson<Value>> {
    let ctx = state.core()?;
    for id in body.ids.unwrap_or_default() {
        grab_pending(ctx, id).await.map_err(api_error)?;
    }
    Ok(ApiJson::ok(serde_json::json!({})))
}
