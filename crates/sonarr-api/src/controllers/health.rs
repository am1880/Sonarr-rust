//! `Sonarr.Api.V3/Health/HealthController.cs`: `GET /api/v3/health`
//! (`GetResourceById` is a `[NonAction]` upstream, so there is no
//! `/health/{id}`).

use axum::extract::State;
use axum::routing::get;
use axum::Router;

use crate::error::ApiResult;
use crate::json::ApiJson;
use crate::resources::HealthResource;
use crate::services::HealthCheck;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/health", get(health))
}

async fn health(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<HealthResource>>> {
    let checks = state.health.health_checks().await?;
    Ok(ApiJson::ok(checks.iter().map(health_resource).collect()))
}

/// `HealthResourceMapper.ToResource`.
pub fn health_resource(check: &HealthCheck) -> HealthResource {
    HealthResource {
        id: 0,
        source: Some(check.source.clone()),
        r#type: check.kind,
        message: Some(check.message.clone()),
        wiki_url: check.wiki_url.clone(),
    }
}
