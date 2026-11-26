//! Controllers for the `library` feature area:
//! `Episodes/RenameEpisodeController.cs` (`GET /rename`).

use axum::extract::State;
use axum::routing::get;
use axum::Router;
use sonarr_core::ids::SeriesId;
use sonarr_core::services::library::{rename_previews, RenamePreview};

use super::series::resource::api_error;
use crate::error::ApiResult;
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::RenameEpisodeResource;
use crate::state::AppState;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new().route("/rename", get(rename))
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}

/// `RenameEpisodeResourceMapper.ToResource`.
pub fn rename_resource(p: &RenamePreview) -> RenameEpisodeResource {
    RenameEpisodeResource {
        id: 0,
        series_id: p.series_id.get(),
        season_number: p.season_number,
        episode_numbers: Some(p.episode_numbers.clone()),
        episode_file_id: p.episode_file_id.get(),
        existing_path: Some(p.existing_path.clone()),
        new_path: Some(p.new_path.clone()),
    }
}

/// `GET /rename?seriesId=&seasonNumber=`.
async fn rename(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<RenameEpisodeResource>>> {
    let ctx = state.core()?;
    super::series::install_hooks(&state);
    let series_id = q.parse_opt::<i32>("seriesId")?.unwrap_or(0);
    let season = q.parse_opt::<i32>("seasonNumber")?;
    let previews = rename_previews(ctx, SeriesId::new(series_id), season)
        .await
        .map_err(api_error)?;
    Ok(ApiJson::ok(previews.iter().map(rename_resource).collect()))
}
